//! `fragment session rollup` (FIN-1116, Phase 2): bundles quiet Fragment chats
//! into personal `kind = "sessions"` Archive shards (`session-archive/1`),
//! splitting to a fresh shard when an existing shard reaches `split_at` chunks
//! (default `CHUNKS_SPLIT = 25_000`), and indexes them into the shard's
//! `SearchIndex` DO through `session::search::sync`.
//!
//! Email-style snapshot rule: each member's roll-up reads only chats they
//! currently belong to and snapshots them into their own strictly private
//! (`only_you`) Archive shard; leaving a shared chat stops future roll-ups
//! without deleting what they already saw. Agents run this acting for their
//! owner (`FRAGMENT_FOR`).

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use fragment_core::chat_rollup::{self, ChatRecord, ShardChoice, ShardState, Speaker, CHUNKS_MAX};
use fragment_core::session::{self, Entry, Kind, Session};
use fragment_proto::{
    limits, Author, ChannelPage, ConfirmedSessionPlacement, ErrorBody, ErrorCode, FragmentKind, FragmentList, IdentityKind, MemberList,
    PendingSessionPlacement, Role, SessionCreatePlacement, SessionCreateShard, SessionExistingPlacement, SessionPlacementApplied, SessionPlacementConfirm, SessionPlacementRequest,
    SessionPlacementState,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{search, usage, Spool};
use crate::api::{encode_q, Client};
use crate::blobs::Blobs;
use crate::codestorage::{CodeStorage, Wants};

/// Maximum channel pages fetched per chat during roll-up (bounded loop).
const CHANNEL_PAGES_MAX: usize = 500;
/// Maximum actionable chats rolled up in a single automatic invocation.
const CHATS_PER_RUN_MAX: usize = 256;
/// Maximum placement convergence retries when a concurrent roll-up updates
/// session archive placement between inspection and commit (`409 Conflict`).
const PLACEMENT_TRIES: usize = 8;

/// Server batch caps enforced on each `POST /api/sessions/placement` wave.
#[derive(Clone, Copy)]
struct PlacementLimits {
    create_max: usize,
    batch_max: usize,
}

impl PlacementLimits {
    const SERVER: Self = Self {
        create_max: limits::SESSION_PLACEMENT_CREATE_MAX,
        batch_max: limits::SESSION_PLACEMENT_BATCH_MAX,
    };
}

struct PlannedItem {
    chat_name: String,
    key: String,
    session: Session,
    is_new: bool,
    bytes: u64,
    chunks: u64,
    files: u64,
    replace_from: Option<String>,
}

/// Summary returned by `fragment session rollup`.
#[derive(Debug, Serialize)]
pub struct RolledUp {
    pub dry_run: bool,
    pub idle_days: u64,
    pub split_at: u64,
    pub chats_considered: usize,
    pub chats_converted: usize,
    pub skipped_empty: usize,
    pub archive: String,
    pub made: bool,
    pub shards: Vec<ShardState>,
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub refused: Vec<super::RefusedOne>,
    pub problems: Vec<String>,
    pub search: search::Searched,
}

#[derive(Deserialize)]
struct IndexStatus {
    #[serde(default)]
    chunks: u64,
    #[serde(default)]
    max_input_tokens: Option<u32>,
    #[serde(default)]
    document_prefix: Option<String>,
    #[serde(default)]
    space: Option<IndexSpace>,
}

#[derive(Deserialize)]
struct IndexSpace {
    #[serde(default)]
    document_prefix: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ChunkingParams {
    max_input_tokens: u32,
    document_prefix: Option<String>,
}

impl Default for ChunkingParams {
    fn default() -> Self {
        Self {
            max_input_tokens: fragment_core::embed::MAX_INPUT_TOKENS_DEFAULT,
            document_prefix: None,
        }
    }
}

impl IndexStatus {
    fn chunking(&self) -> ChunkingParams {
        let max_input_tokens = self
            .max_input_tokens
            .filter(|&n| (fragment_core::embed::MAX_INPUT_TOKENS_MIN..=fragment_core::embed::MAX_INPUT_TOKENS_MAX).contains(&n))
            .unwrap_or(fragment_core::embed::MAX_INPUT_TOKENS_DEFAULT);
        let document_prefix = self
            .document_prefix
            .clone()
            .or_else(|| self.space.as_ref().and_then(|s| s.document_prefix.clone()));
        ChunkingParams { max_input_tokens, document_prefix }
    }
}

#[derive(Deserialize)]
struct SourcesPage {
    #[serde(default)]
    sources: Vec<ListedSource>,
    next: Option<String>,
}

#[derive(Deserialize)]
struct ListedSource {
    source: String,
    #[serde(default)]
    revision: String,
    #[serde(default)]
    chunks: u64,
}

fn shard_indexed_sources(c: &Client, archive: &str) -> Result<BTreeMap<String, (String, u64)>> {
    let mut out = BTreeMap::new();
    let mut after: Option<String> = None;
    let page_max = fragment_proto::search::SOURCES_PAGE_MAX;
    let pages_max = session::SESSIONS_MAX / page_max + 4;
    for _ in 0..pages_max {
        let from = after.as_deref().map(|a| format!("&after={}", encode_q(a))).unwrap_or_default();
        let resp = c.get(&format!("/api/f/{archive}/search/sources?limit={page_max}{from}"))?;
        if resp.status == 404 {
            return Ok(out);
        }
        let page: SourcesPage = c.call_as(resp)?;
        for s in page.sources {
            out.insert(s.source, (s.revision, s.chunks));
        }
        match page.next {
            Some(next) if after.as_deref() != Some(next.as_str()) => after = Some(next),
            _ => break,
        }
    }
    Ok(out)
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn shard_search_status(c: &Client, archive: &str) -> Result<(u64, ChunkingParams)> {
    let req = c.get(&format!("/api/f/{archive}/search/status"))?;
    let status: IndexStatus = c.call_as(req)?;
    let chunking = status.chunking();
    Ok((status.chunks, chunking))
}

/// Checks authoritatively whether `archive` is an owned, strictly private
/// ("Only you") Session Archive shard via `GET /api/sessions/placement`, which
/// computes `Sharing::only_you()` live on the shard's `Fragment` DO without
/// calling sharing routes (`/invites`) or exposing invite/member details.
/// Works for both the owner and an editor-held agent acting `for=<owner>`.
/// Returns `Ok(true)` if strictly private, `Ok(false)` if shared or absent,
/// and `Err` on transport/server failure so callers fail closed.
fn is_private_shard(c: &Client, archive: &str) -> Result<bool> {
    let state: SessionPlacementState = c
        .call_as(c.get("/api/sessions/placement")?)
        .with_context(|| format!("checking privacy of archive {archive}"))?;
    Ok(state.shards.iter().any(|s| s.name == archive && s.private))
}

struct InspectedShard {
    storage: CodeStorage,
    head: Option<String>,
    entries: BTreeMap<String, Entry>,
    media_files: usize,
    needs_index_repair: bool,
}

/// Inspects an existing archive shard using the writer's own `held` + `found`
/// file-discovery logic so committed `sessions/<key>.json` files are always
/// discovered even when `index/<kind>.json` is missing or stale after an
/// interrupted write, and so shard capacity (`sessions`, `bytes`, `media_files`)
/// matches `session::merge` and `session::write`.
fn inspect_shard(c: &Client, archive: &str) -> Result<InspectedShard> {
    let storage = CodeStorage::connect(c, archive, Wants::Read)
        .with_context(|| format!("connecting to storage of archive {archive}"))?;
    let blobs = Blobs::new(c, archive);
    let h = super::held(&storage, &blobs)
        .with_context(|| format!("reading indexes and files of archive {archive}"))?;
    let unindexed = super::found(c, archive, &storage, &h)
        .with_context(|| format!("reading unindexed sessions of archive {archive}"))?;
    let needs_index_repair = !unindexed.is_empty();
    let mut entries: BTreeMap<String, Entry> = h
        .indexed
        .into_iter()
        .filter(|(k, _)| h.stored.contains_key(k))
        .collect();
    for entry in unindexed {
        if h.stored.contains_key(&entry.key) {
            entries.insert(entry.key.clone(), entry);
        }
    }
    Ok(InspectedShard {
        storage,
        head: h.head,
        entries,
        media_files: h.media.len(),
        needs_index_repair,
    })
}

/// Loads a previously committed conversation snapshot directly from the
/// shard's inspected `CodeStorage` revision (resolving blob pointers at or
/// above 1 MiB) so `merge_retained_prefix` never misses an unindexed or
/// unpinned commit.
fn read_stored_session(c: &Client, archive: &str, storage: &CodeStorage, head: &str, key: &str) -> Result<Session> {
    let blobs = Blobs::new(c, archive);
    let path = session::session_path(key);
    let bytes = blobs
        .resolve(storage.read_file(&path, head)?)
        .with_context(|| format!("resolving {path} from {archive}"))?;
    serde_json::from_slice(&bytes).with_context(|| format!("parsing {path} from {archive}"))
}

/// Reads the newest *indexable* message timestamp and channel sequence on a
/// chat's `chat` channel (paginating backward past trailing `interim: true`
/// and control records) so agents acting via `?for=...` accurately detect
/// quiet/unchanged chats and break same-millisecond timestamp ties.
fn newest_chat_activity(c: &Client, chat: &str) -> Result<Option<(i64, Option<i64>)>> {
    let mut before: i64 = i64::MAX;
    let mut newest_any: Option<i64> = None;
    for _ in 0..CHANNEL_PAGES_MAX {
        let page: ChannelPage = c.call_as(c.get(&format!("/api/f/{chat}/channels/chat?before={before}&limit=200"))?)?;
        if page.records.is_empty() {
            return Ok(None);
        }
        if newest_any.is_none() {
            newest_any = page.records.last().map(|r| r.at);
        }
        for rec in page.records.iter().rev() {
            let body: Value = serde_json::from_str(rec.body.get()).unwrap_or(Value::Null);
            if chat_rollup::is_indexable_body(&body) {
                return Ok(Some((rec.at, Some(rec.seq))));
            }
        }
        if !page.more || page.next >= before {
            return Ok(None);
        }
        before = page.next;
    }
    Ok(newest_any.map(|at| (at, None)))
}

fn read_chat_records(c: &Client, chat: &str) -> Result<Vec<ChatRecord>> {
    let mut after: i64 = 0;
    let mut out: Vec<ChatRecord> = Vec::new();
    for _ in 0..CHANNEL_PAGES_MAX {
        let page: ChannelPage = c.call_as(c.get(&format!("/api/f/{chat}/channels/chat?after={after}"))?)?;
        let count = page.records.len();
        for rec in page.records {
            let body: Value = serde_json::from_str(rec.body.get()).unwrap_or(Value::Null);
            let author = rec.author.map(|a| match a {
                Author::Person => "person".to_string(),
                Author::Agent => "agent".to_string(),
                Author::Code => "code".to_string(),
                Author::Platform => "platform".to_string(),
                Author::Door => "door".to_string(),
                Author::Other => "other".to_string(),
            });
            out.push(ChatRecord { seq: rec.seq, at: rec.at, principal: rec.principal, author, body });
        }
        if !page.more || count == 0 || page.next <= after {
            break;
        }
        after = page.next;
    }
    Ok(out)
}

fn read_speakers(c: &Client, chat: &str) -> Result<BTreeMap<String, Speaker>> {
    let mut out = BTreeMap::new();
    let list: MemberList = c.call_as(c.get(&format!("/api/f/{chat}/members"))?)?;
    for m in list.members {
        let is_agent = m.kind == Some(IdentityKind::Agent);
        let name = m
            .email
            .as_deref()
            .and_then(|e| e.split('@').next())
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| if is_agent { "Agent".to_string() } else { "Person".to_string() });
        out.insert(m.principal, Speaker { is_agent, name, owner: m.owner });
    }
    Ok(out)
}

enum PlacementCommit {
    Applied(SessionPlacementApplied),
    Conflict(String),
}

fn commit_placement(c: &Client, req: &SessionPlacementRequest) -> Result<PlacementCommit> {
    let resp = c.post_json("/api/sessions/placement", req)?;
    if resp.status == 409 {
        if let Ok(err) = serde_json::from_slice::<ErrorBody>(&resp.body) {
            if err.error == ErrorCode::Conflict {
                return Ok(PlacementCommit::Conflict(err.message));
            }
        }
    }
    let applied: SessionPlacementApplied = c.call_as(resp)?;
    Ok(PlacementCommit::Applied(applied))
}

fn confirm_placement(c: &Client, confirmed: Vec<ConfirmedSessionPlacement>) {
    for chunk in confirmed.chunks(limits::SESSION_PLACEMENT_BATCH_MAX) {
        if chunk.is_empty() {
            continue;
        }
        let body = SessionPlacementConfirm { confirmed: chunk.to_vec() };
        if let Ok(resp) = c.post_json("/api/sessions/placement/confirm", &body) {
            let _: Result<fragment_proto::SessionPlacementConfirmed> = c.call_as(resp);
        }
    }
}

fn merge_search(acc: search::Searched, next: search::Searched, archive: &str, problems: &mut Vec<String>) -> search::Searched {
    if let search::Searched::Skipped { ref why } = next {
        problems.push(format!("{archive}: search sync skipped ({why})"));
    }
    match (acc, next) {
        (search::Searched::Skipped { .. }, other) => other,
        (other, search::Searched::Skipped { .. }) => other,
        (
            search::Searched::Written { written: w1, unchanged: u1, unresolved: ur1, left_out: l1, mut refused, refused_count: rc1 },
            search::Searched::Written { written: w2, unchanged: u2, unresolved: ur2, left_out: l2, refused: r2, refused_count: rc2 },
        ) => {
            refused.extend(r2);
            search::Searched::Written {
                written: w1 + w2,
                unchanged: u1 + u2,
                unresolved: ur1 + ur2,
                left_out: l1 + l2,
                refused,
                refused_count: rc1 + rc2,
            }
        }
    }
}

fn release_pending_from_shard(state: &mut ShardState, placed: &PendingSessionPlacement) {
    let extra_files = usize::try_from(placed.files).unwrap_or(usize::MAX).saturating_sub(1);
    state.sessions = state.sessions.saturating_sub(1);
    state.bytes = state.bytes.saturating_sub(placed.bytes);
    state.chunks = state.chunks.saturating_sub(placed.chunks);
    state.media_files = state.media_files.saturating_sub(extra_files);
}

struct RollupHooks<'a> {
    before_commit: &'a mut dyn FnMut(),
    after_commit: &'a mut dyn FnMut(),
    max_batch_files: usize,
    max_batch_bytes: usize,
    before_batch: Option<&'a mut dyn FnMut(usize)>,
    before_search_sync: Option<&'a mut dyn FnMut(&str)>,
}

pub fn run(c: &Client, idle_days: u64, chats: Vec<String>, split_at: u64, dry_run: bool) -> Result<RolledUp> {
    let mut noop1 = || {};
    let mut noop2 = || {};
    run_with_options(
        c,
        idle_days,
        chats,
        split_at,
        dry_run,
        PlacementLimits::SERVER,
        RollupHooks {
            before_commit: &mut noop1,
            after_commit: &mut noop2,
            max_batch_files: limits::SESSION_COMMIT_FILES_MAX,
            max_batch_bytes: 1024 * 1024,
            before_batch: None,
            before_search_sync: None,
        },
    )
}

#[cfg(test)]
fn run_with_hook<F: FnMut()>(
    c: &Client,
    idle_days: u64,
    chats: Vec<String>,
    split_at: u64,
    dry_run: bool,
    on_before_commit: &mut F,
) -> Result<RolledUp> {
    let mut noop = || {};
    run_with_options(
        c,
        idle_days,
        chats,
        split_at,
        dry_run,
        PlacementLimits::SERVER,
        RollupHooks {
            before_commit: on_before_commit,
            after_commit: &mut noop,
            max_batch_files: limits::SESSION_COMMIT_FILES_MAX,
            max_batch_bytes: 1024 * 1024,
            before_batch: None,
            before_search_sync: None,
        },
    )
}

#[cfg(test)]
fn run_with_hooks<F: FnMut(), G: FnMut()>(
    c: &Client,
    idle_days: u64,
    chats: Vec<String>,
    split_at: u64,
    dry_run: bool,
    on_before_commit: &mut F,
    on_after_commit: &mut G,
) -> Result<RolledUp> {
    run_with_options(
        c,
        idle_days,
        chats,
        split_at,
        dry_run,
        PlacementLimits::SERVER,
        RollupHooks {
            before_commit: on_before_commit,
            after_commit: on_after_commit,
            max_batch_files: limits::SESSION_COMMIT_FILES_MAX,
            max_batch_bytes: 1024 * 1024,
            before_batch: None,
            before_search_sync: None,
        },
    )
}

fn run_with_options(
    c: &Client,
    idle_days: u64,
    chats: Vec<String>,
    split_at: u64,
    dry_run: bool,
    placement_limits: PlacementLimits,
    mut hooks: RollupHooks<'_>,
) -> Result<RolledUp> {
    if split_at == 0 {
        return Err(usage("--split-at must be at least 1".to_string()));
    }
    if let Some(mode) = c.agent() {
        if mode.acting_for.is_none() {
            return Err(usage(format!("a session archive is a person's: {} rolls up into its owner's, acting for them (FRAGMENT_FOR)", mode.agent)));
        }
    }
    let resolved_only: Vec<String> = chats.iter().map(|n| c.fragment(n)).collect::<Result<_>>()?;
    let auto_mode = resolved_only.is_empty();
    let mut kinds = BTreeSet::new();
    kinds.insert(Kind::Chat);

    // Cross-wave accumulators so large runs (creating >16 shards or placing
    // >1,024 keys) commit bounded placement waves and reload fresh placement
    // state between waves without losing progress or double-counting.
    let mut handled_chats: BTreeSet<String> = BTreeSet::new();
    let mut reported_shared_shards: BTreeSet<String> = BTreeSet::new();
    let mut written_shards: BTreeSet<String> = BTreeSet::new();
    let mut synced_shards: BTreeSet<String> = BTreeSet::new();
    let mut rejected_shards: BTreeSet<String> = BTreeSet::new();
    let mut total_chats_considered = 0usize;
    let mut total_chats_converted = 0usize;
    let mut total_skipped_empty = 0usize;
    let mut total_added = 0usize;
    let mut total_updated = 0usize;
    let mut total_unchanged = 0usize;
    let mut total_made = false;
    let mut total_refused: Vec<super::RefusedOne> = Vec::new();
    let mut total_problems: Vec<String> = Vec::new();
    let mut merged_search = search::Searched::Skipped { why: "no shards synced".into() };
    let mut primary_archive = String::new();

    let (mut final_shards, final_open_for_new, final_needs_index_repair) = 'waves: loop {
        let mut attempt = 0usize;
        let (wave_more, updated_shards, open_for_new_shards, needs_index_repair) = 'placement: loop {
            attempt += 1;
            let mut list: FragmentList = c.call_as(c.get("/api/fragments")?)?;
            // Authoritative owned Session Archive eligibility (`active = !archived`),
            // monotonic placement version, and pending `(key -> reservation)` placements
            // from the owner's Principal DO. Strictly scoped to owned `kind = "sessions"`
            // shards so unrelated fragments' archived flags stay private.
            let placement_state: SessionPlacementState = c
                .call_as(c.get("/api/sessions/placement")?)
                .context("reading session archive placement state")?;
            let active_archive_names: BTreeSet<String> = placement_state
                .shards
                .iter()
                .filter(|s| s.active)
                .map(|s| s.name.clone())
                .collect();
            let placement_shard_privacy: BTreeMap<String, bool> = placement_state
                .shards
                .iter()
                .map(|s| (s.name.clone(), s.private))
                .collect();
            let pending_placements = placement_state.placements;
            let mut wave_problems = Vec::new();
            let mut wave_shared_reported: BTreeSet<String> = BTreeSet::new();
            let mut wave_handled: BTreeSet<String> = BTreeSet::new();

            // When acting as an agent for an owner, `GET /api/fragments?for=...` strips
            // `preview_at`. Fill missing activity timestamps (and last indexable seqs)
            // from the chat channel so automatic quiet-chat selection works for agents
            // and breaks same-millisecond timestamp ties.
            let mut newest_seq_by_chat: BTreeMap<String, i64> = BTreeMap::new();
            if resolved_only.is_empty() {
                for f in &mut list.fragments {
                    if f.kind == FragmentKind::Chat && f.chat_release && f.preview_at.is_none() && !handled_chats.contains(&f.name) {
                        match newest_chat_activity(c, &f.name) {
                            Ok(Some((at, seq))) => {
                                f.preview_at = Some(at);
                                if let Some(seq) = seq {
                                    newest_seq_by_chat.insert(f.name.clone(), seq);
                                }
                            }
                            Ok(None) => f.preview_at = None,
                            Err(e) => wave_problems.push(format!("{}: could not read last activity ({e:#})", f.name)),
                        }
                    }
                }
            } else {
                let known: BTreeSet<&str> = list.fragments.iter().filter(|f| f.kind == FragmentKind::Chat).map(|f| f.name.as_str()).collect();
                for name in &resolved_only {
                    if !handled_chats.contains(name) && !known.contains(name.as_str()) {
                        wave_problems.push(format!("{name}: not found as an accessible chat fragment"));
                        wave_handled.insert(name.clone());
                    }
                }
            }

            // Inspect EVERY owned Session Archive shard fail-closed:
            // - Any inspection or index read error aborts before writing so a transient
            //   outage can never create cross-shard duplicates or skip retained-prefix merge.
            // - `existing_by_key` covers all owned shards (even shared or archived ones).
            // - Only strictly private (`only_you`) shards can receive writes; archived
            //   private shards accept in-place updates (and already-placed pending keys)
            //   only, never brand-new chats (O18).
            let mut owned_shard_names: BTreeSet<String> = list
                .fragments
                .iter()
                .filter(|f| f.kind == FragmentKind::Sessions && (f.role == Role::Owner || f.owned))
                .map(|f| f.name.clone())
                .collect();
            for s in &placement_state.shards {
                owned_shard_names.insert(s.name.clone());
            }

            let mut private_shards: BTreeSet<String> = BTreeSet::new();
            let mut open_for_new_shards: Vec<ShardState> = Vec::new();
            let mut all_private_shards: Vec<ShardState> = Vec::new();
            let mut existing_by_key: BTreeMap<String, (String, Entry)> = BTreeMap::new();
            let mut inspected_storage: BTreeMap<String, (CodeStorage, Option<String>)> = BTreeMap::new();
            let mut needs_index_repair: BTreeSet<String> = BTreeSet::new();
            let mut indexed_source_chunks: BTreeMap<String, BTreeMap<String, u64>> = BTreeMap::new();
            let mut shard_chunking: BTreeMap<String, ChunkingParams> = BTreeMap::new();
            let mut deployment_chunking: Option<ChunkingParams> = None;
            let mut pending_update_growth: BTreeMap<(String, String), (u64, u64, usize)> = BTreeMap::new();

            for shard_name in owned_shard_names {
                let is_priv = match placement_shard_privacy.get(&shard_name) {
                    Some(&priv_flag) => priv_flag,
                    None => is_private_shard(c, &shard_name)?,
                };
                // Read search sources and total chunks BEFORE inspecting CodeStorage
                // so a search revision is never newer than the archive head read
                // afterward, and committed-but-unindexed growth is always counted
                // (even after `EndSessionCommit` clears the pending placement or an
                // earlier search sync was interrupted).
                let pre_search = if is_priv {
                    let sources = shard_indexed_sources(c, &shard_name)
                        .with_context(|| format!("reading search sources of archive {shard_name}"))?;
                    let (chunks, chunking) = shard_search_status(c, &shard_name)
                        .with_context(|| format!("reading search index status of archive {shard_name}"))?;
                    Some((sources, chunks, chunking))
                } else {
                    None
                };
                let inspected = inspect_shard(c, &shard_name)?;
                for entry in inspected.entries.values() {
                    let replace = existing_by_key
                        .get(&entry.key)
                        .is_none_or(|(_, prev)| entry.newer(prev) || (!prev.newer(entry) && entry.ended_at >= prev.ended_at));
                    if replace {
                        existing_by_key.insert(entry.key.clone(), (shard_name.clone(), entry.clone()));
                    }
                }
                let Some((indexed_sources, chunks, chunking)) = pre_search else {
                    if !reported_shared_shards.contains(&shard_name) {
                        wave_problems.push(format!("{shard_name}: skipped as roll-up destination (archive is shared)"));
                        wave_shared_reported.insert(shard_name.clone());
                    }
                    continue;
                };
                if deployment_chunking.is_none() {
                    deployment_chunking = Some(chunking.clone());
                }
                // Account for committed-but-unindexed conversations (either newly
                // committed or updated to a newer sha256 not yet reflected in
                // `/search/sources`) using the index's configured chunking window
                // and document prefix so chunk capacity stays reserved until the
                // matching search revision lands.
                let mut effective_source_chunks: BTreeMap<String, u64> = indexed_sources
                    .iter()
                    .map(|(src, (_, n))| (src.clone(), *n))
                    .collect();
                let mut unindexed_chunks = 0u64;
                if let Some(head) = inspected.head.as_deref() {
                    for (k, entry) in &inspected.entries {
                        let source_path = session::session_path(k);
                        let (indexed_rev, indexed_chunks) = indexed_sources
                            .get(&source_path)
                            .map(|(rev, n)| (Some(rev.as_str()), *n))
                            .unwrap_or((None, 0));
                        if indexed_rev != Some(entry.sha256.as_str()) {
                            let sess = read_stored_session(c, &shard_name, &inspected.storage, head, k).with_context(|| {
                                format!("reading unindexed conversation {k} in archive {shard_name} to compute chunk budget")
                            })?;
                            let committed_chunks = chat_rollup::estimate_session_chunks_with(
                                &sess,
                                chunking.max_input_tokens,
                                chunking.document_prefix.as_deref(),
                            );
                            let growth = committed_chunks.saturating_sub(indexed_chunks);
                            unindexed_chunks = unindexed_chunks.saturating_add(growth);
                            effective_source_chunks.insert(source_path, indexed_chunks.saturating_add(growth));
                        }
                    }
                }
                shard_chunking.insert(shard_name.clone(), chunking);
                // Account for pending placements targeting this shard across
                // sessions, bytes, chunks, and extra files:
                // - Unmaterialized new keys reserve a full session slot plus their
                //   bytes, chunks, and extra files.
                // - Pending in-place updates of already-committed keys reserve any
                //   positive byte, chunk (above `effective_source_chunks`), and
                //   extra-file growth so concurrent runs placing other chats cannot
                //   steal capacity needed for the update.
                let mut reserved_sessions = 0usize;
                let mut reserved_bytes = 0u64;
                let mut reserved_chunks = 0u64;
                let mut reserved_media_files = 0usize;
                for (k, p) in &pending_placements {
                    if p.shard != shard_name {
                        continue;
                    }
                    let extra_files = usize::try_from(p.files).unwrap_or(usize::MAX).saturating_sub(1);
                    if let Some(existing) = inspected.entries.get(k.as_str()) {
                        let old_bytes = existing.bytes + existing.media;
                        let bytes_growth = p.bytes.saturating_sub(old_bytes);
                        let old_chunks = effective_source_chunks
                            .get(&session::session_path(k))
                            .copied()
                            .unwrap_or(0);
                        let chunks_growth = p.chunks.saturating_sub(old_chunks);
                        let media_growth = extra_files;
                        reserved_bytes = reserved_bytes.saturating_add(bytes_growth);
                        reserved_chunks = reserved_chunks.saturating_add(chunks_growth);
                        reserved_media_files = reserved_media_files.saturating_add(media_growth);
                        pending_update_growth.insert((shard_name.clone(), k.clone()), (bytes_growth, chunks_growth, media_growth));
                    } else {
                        reserved_sessions = reserved_sessions.saturating_add(1);
                        reserved_bytes = reserved_bytes.saturating_add(p.bytes);
                        reserved_chunks = reserved_chunks.saturating_add(p.chunks);
                        reserved_media_files = reserved_media_files.saturating_add(extra_files);
                    }
                }
                indexed_source_chunks.insert(shard_name.clone(), effective_source_chunks);
                let committed_bytes: u64 = inspected.entries.values().map(|e| e.bytes + e.media).sum();
                let state = ShardState {
                    name: shard_name.clone(),
                    chunks: chunks.saturating_add(unindexed_chunks).saturating_add(reserved_chunks),
                    sessions: inspected.entries.len().saturating_add(reserved_sessions),
                    bytes: committed_bytes.saturating_add(reserved_bytes),
                    media_files: inspected.media_files.saturating_add(reserved_media_files),
                };
                private_shards.insert(shard_name.clone());
                all_private_shards.push(state.clone());
                if active_archive_names.contains(&shard_name) {
                    open_for_new_shards.push(state);
                }
                if inspected.needs_index_repair {
                    needs_index_repair.insert(shard_name.clone());
                }
                inspected_storage.insert(shard_name, (inspected.storage, inspected.head));
            }

            let mut picked = chat_rollup::select_quiet_chats(&list.fragments, now_ms(), idle_days, &resolved_only);
            picked.retain(|chat| !handled_chats.contains(&chat.name));

            // For automatic runs:
            // 1. Skip chats whose existing archived copy already covers `preview_at`.
            // 2. Prioritize never-archived chats before already-archived ones (so
            //    trailing non-message records on old chats never starve new chats).
            let mut wave_unchanged = 0usize;
            if resolved_only.is_empty() {
                picked.retain(|chat| {
                    let Ok(key) = session::key(chat_rollup::ORIGIN, &chat.name) else {
                        return true;
                    };
                    let Some((_, entry)) = existing_by_key.get(&key) else {
                        return true;
                    };
                    let Some(last_iso) = chat.preview_at.and_then(|ms| session::iso(ms as f64 / 1000.0)) else {
                        return true;
                    };
                    let same_or_older_time = entry.ended_at.as_deref().is_some_and(|archived_end| archived_end >= last_iso.as_str());
                    let mut newer_seq_at_same_ms = false;
                    if entry.ended_at.as_deref() == Some(last_iso.as_str()) {
                        if !newest_seq_by_chat.contains_key(&chat.name) && entry.last_seq.is_some() {
                            if let Ok(Some((_, Some(seq)))) = newest_chat_activity(c, &chat.name) {
                                newest_seq_by_chat.insert(chat.name.clone(), seq);
                            }
                        }
                        newer_seq_at_same_ms = newest_seq_by_chat
                            .get(&chat.name)
                            .is_some_and(|&seq| entry.last_seq.is_some_and(|archived_seq| seq > archived_seq));
                    }
                    if same_or_older_time && !newer_seq_at_same_ms {
                        wave_unchanged += 1;
                        wave_handled.insert(chat.name.clone());
                        false
                    } else {
                        true
                    }
                });
                picked.sort_by(|a, b| {
                    let a_seen = session::key(chat_rollup::ORIGIN, &a.name).ok().is_some_and(|k| existing_by_key.contains_key(&k));
                    let b_seen = session::key(chat_rollup::ORIGIN, &b.name).ok().is_some_and(|k| existing_by_key.contains_key(&k));
                    a_seen
                        .cmp(&b_seen)
                        .then_with(|| a.preview_at.unwrap_or(0).cmp(&b.preview_at.unwrap_or(0)))
                        .then_with(|| a.name.cmp(&b.name))
                });
            }

            // Plan one bounded wave of sessions:
            // - Each conversation routes to its existing private shard (update in place),
            //   its unmaterialized pending shard (or safely moves off it if that shard
            //   became full or non-private), or an open/new private shard respecting
            //   `split_at`, `CHUNKS_MAX`, `SESSIONS_MAX`, `ARCHIVE_MAX_BYTES`, and `FILES_MAX`.
            // - Non-dry-run waves respect server placement caps (`create_max = 16`,
            //   `batch_max = 1024`), committing and reloading state between waves.
            // - In automatic mode, `CHATS_PER_RUN_MAX` bounds actionable chats across
            //   all waves of the run.
            let mut plan: BTreeMap<String, Vec<PlannedItem>> = BTreeMap::new();
            let mut new_shards_planned: Vec<(String, String, String)> = Vec::new();
            let mut simulated_open = open_for_new_shards.clone();
            let mut simulated_all: BTreeMap<String, ShardState> = all_private_shards.iter().map(|s| (s.name.clone(), s.clone())).collect();
            let mut uncredited_replacements: BTreeMap<String, Vec<String>> = BTreeMap::new();
            let mut wave_chats_considered = 0usize;
            let mut wave_chats_converted = 0usize;
            let mut wave_skipped_empty = 0usize;
            let mut wave_planned_keys = 0usize;
            let mut wave_refused = Vec::new();
            let mut wave_more = false;

            let default_chunking = deployment_chunking
                .or_else(|| picked.first().and_then(|chat| shard_search_status(c, &chat.name).ok().map(|(_, ch)| ch)))
                .unwrap_or_default();

            for (idx, chat) in picked.iter().enumerate() {
                if !dry_run && wave_planned_keys >= placement_limits.batch_max {
                    wave_more = true;
                    break;
                }
                if auto_mode && total_chats_converted + wave_chats_converted >= CHATS_PER_RUN_MAX {
                    let deferred = picked.len() - idx;
                    wave_problems.push(format!("{deferred} additional quiet chats deferred past the {CHATS_PER_RUN_MAX}-chat per-run cap; re-run rollup to continue"));
                    break;
                }
                let records = match read_chat_records(c, &chat.name) {
                    Ok(r) => r,
                    Err(e) => {
                        wave_chats_considered += 1;
                        wave_handled.insert(chat.name.clone());
                        wave_problems.push(format!("{}: could not read chat records ({e:#})", chat.name));
                        continue;
                    }
                };
                let speakers = match read_speakers(c, &chat.name) {
                    Ok(s) => s,
                    Err(e) => {
                        wave_problems.push(format!("{}: could not read members ({e:#}); using author stamps alone", chat.name));
                        BTreeMap::new()
                    }
                };
                let Some(mut sess) = chat_rollup::chat_to_session(&chat.name, chat.title.as_deref(), &records, &speakers) else {
                    wave_chats_considered += 1;
                    wave_skipped_empty += 1;
                    wave_handled.insert(chat.name.clone());
                    continue;
                };
                let Ok(key) = session::key(&sess.origin, &sess.id) else {
                    wave_chats_considered += 1;
                    wave_handled.insert(chat.name.clone());
                    wave_problems.push(format!("{}: invalid session archive key", chat.name));
                    continue;
                };

                let existing_info = existing_by_key.get(&key);
                if let Some((orig_shard, _)) = existing_info {
                    if !private_shards.contains(orig_shard) {
                        wave_chats_considered += 1;
                        wave_handled.insert(chat.name.clone());
                        wave_problems.push(format!("{}: existing snapshot lives in non-private archive {orig_shard}; skipping to avoid cross-shard duplicate", chat.name));
                        continue;
                    }
                    let Some((storage, Some(head))) = inspected_storage.get(orig_shard) else {
                        wave_chats_considered += 1;
                        wave_handled.insert(chat.name.clone());
                        wave_problems.push(format!("{}: inspected revision for {orig_shard} is missing; skipping to avoid prefix loss", chat.name));
                        continue;
                    };
                    match read_stored_session(c, orig_shard, storage, head, &key) {
                        Ok(prev_sess) => {
                            sess = chat_rollup::merge_retained_prefix(&prev_sess, sess);
                        }
                        Err(e) => {
                            wave_chats_considered += 1;
                            wave_handled.insert(chat.name.clone());
                            wave_problems.push(format!("{}: could not read existing snapshot from {orig_shard} ({e:#}); skipping to avoid prefix loss", chat.name));
                            continue;
                        }
                    }
                }

                let new_entry = match sess.filed() {
                    Ok((entry, _)) => entry,
                    Err(why) => {
                        wave_chats_considered += 1;
                        wave_handled.insert(chat.name.clone());
                        wave_refused.push(super::RefusedOne { id: super::said_id(&sess.id), why: why.to_string() });
                        continue;
                    }
                };
                if let Some((_, orig_entry)) = existing_info {
                    if new_entry.sha256 == orig_entry.sha256 || !new_entry.newer(orig_entry) {
                        wave_chats_considered += 1;
                        wave_unchanged += 1;
                        wave_handled.insert(chat.name.clone());
                        continue;
                    }
                }
                let sess_bytes = new_entry.bytes + new_entry.media;
                let chunking = existing_info
                    .and_then(|(orig_shard, _)| shard_chunking.get(orig_shard))
                    .unwrap_or(&default_chunking);
                let est_chunks = chat_rollup::estimate_session_chunks_with(
                    &sess,
                    chunking.max_input_tokens,
                    chunking.document_prefix.as_deref(),
                );
                let sess_media_files = 0usize;
                let sess_files = 1u64 + sess_media_files as u64;

                let (target_key, is_new_placement, replace_from) = if let Some((orig_shard, orig_entry)) = existing_info {
                    let mut cur_state = simulated_all.get(orig_shard).cloned().unwrap_or(ShardState {
                        name: orig_shard.clone(),
                        chunks: CHUNKS_MAX,
                        sessions: session::SESSIONS_MAX,
                        bytes: session::ARCHIVE_MAX_BYTES,
                        media_files: 0,
                    });
                    // Subtract any positive growth already reserved for this same
                    // conversation's pending update so replanning it never
                    // double-counts its own bytes, chunks, or extra files.
                    let (prev_bytes_growth, prev_chunks_growth, prev_media_growth) = pending_update_growth
                        .get(&(orig_shard.clone(), key.clone()))
                        .copied()
                        .unwrap_or((0, 0, 0));
                    cur_state.bytes = cur_state.bytes.saturating_sub(prev_bytes_growth);
                    cur_state.chunks = cur_state.chunks.saturating_sub(prev_chunks_growth);
                    cur_state.media_files = cur_state.media_files.saturating_sub(prev_media_growth);
                    let source_path = session::session_path(&key);
                    // If adding the full replacement estimate would exceed `CHUNKS_MAX` (or
                    // `/search/sources` was already loaded for this shard), subtract the
                    // verified indexed chunk count of every planned replacement on this
                    // shard (`0` when absent), so multi-replacement batches fit cleanly up
                    // to 50,000 while missing sources never overshoot.
                    let prev_indexed = if indexed_source_chunks.contains_key(orig_shard) || cur_state.chunks.saturating_add(est_chunks) > CHUNKS_MAX {
                        let by_source = indexed_source_chunks.entry(orig_shard.clone()).or_insert_with(|| {
                            shard_indexed_sources(c, orig_shard)
                                .unwrap_or_default()
                                .into_iter()
                                .map(|(src, (_, n))| (src, n))
                                .collect()
                        });
                        if let Some(earlier) = uncredited_replacements.remove(orig_shard) {
                            let earlier_credit: u64 = earlier.iter().filter_map(|p| by_source.get(p).copied()).sum();
                            cur_state.chunks = cur_state.chunks.saturating_sub(earlier_credit);
                            if let Some(slot) = simulated_all.get_mut(orig_shard) {
                                slot.chunks = slot.chunks.saturating_sub(earlier_credit);
                            }
                            if let Some(st) = simulated_open.iter_mut().find(|s| s.name == *orig_shard) {
                                st.chunks = st.chunks.saturating_sub(earlier_credit);
                            }
                        }
                        by_source.get(&source_path).copied().unwrap_or(0)
                    } else {
                        uncredited_replacements.entry(orig_shard.clone()).or_default().push(source_path);
                        0
                    };
                    let next_chunks = cur_state.chunks.saturating_sub(prev_indexed).saturating_add(est_chunks);
                    let old_bytes = orig_entry.bytes + orig_entry.media;
                    if !cur_state.can_fit_update(next_chunks, old_bytes, sess_bytes) {
                        wave_chats_considered += 1;
                        wave_handled.insert(chat.name.clone());
                        wave_problems.push(format!(
                            "{}: updating in place on {orig_shard} would exceed archive capacity limits; skipping to avoid cross-shard duplicate",
                            chat.name
                        ));
                        continue;
                    }
                    pending_update_growth.remove(&(orig_shard.clone(), key.clone()));
                    let next_bytes = cur_state.bytes.saturating_sub(old_bytes).saturating_add(sess_bytes);
                    let next_media = cur_state.media_files.saturating_add(sess_media_files);
                    if let Some(slot) = simulated_all.get_mut(orig_shard) {
                        slot.chunks = next_chunks;
                        slot.bytes = next_bytes;
                        slot.media_files = next_media;
                    }
                    if let Some(st) = simulated_open.iter_mut().find(|s| s.name == *orig_shard) {
                        st.chunks = next_chunks;
                        st.bytes = next_bytes;
                        st.media_files = next_media;
                    }
                    (orig_shard.clone(), false, None)
                } else if let Some(placed) = pending_placements.get(&key) {
                    let placed_extra_files = usize::try_from(placed.files).unwrap_or(usize::MAX).saturating_sub(1);
                    let fits_on_placed = private_shards.contains(&placed.shard)
                        && simulated_all.get(&placed.shard).is_some_and(|cur| {
                            let next_chunks = cur.chunks.saturating_sub(placed.chunks).saturating_add(est_chunks);
                            let mut adj = cur.clone();
                            adj.media_files = adj.media_files.saturating_sub(placed_extra_files).saturating_add(sess_media_files);
                            adj.can_fit_update(next_chunks, placed.bytes, sess_bytes)
                        });
                    if fits_on_placed {
                        // This conversation's slot, bytes, chunks, and files were already
                        // counted from `pending_placements` on `placed.shard`; replace its
                        // reserved estimate with the freshly computed size without double-counting.
                        if let Some(cur) = simulated_all.get(&placed.shard).cloned() {
                            let next_chunks = cur.chunks.saturating_sub(placed.chunks).saturating_add(est_chunks);
                            let next_bytes = cur.bytes.saturating_sub(placed.bytes).saturating_add(sess_bytes);
                            let next_media = cur.media_files.saturating_sub(placed_extra_files).saturating_add(sess_media_files);
                            if let Some(slot) = simulated_all.get_mut(&placed.shard) {
                                slot.chunks = next_chunks;
                                slot.bytes = next_bytes;
                                slot.media_files = next_media;
                            }
                            if let Some(st) = simulated_open.iter_mut().find(|s| s.name == placed.shard) {
                                st.chunks = next_chunks;
                                st.bytes = next_bytes;
                                st.media_files = next_media;
                            }
                        }
                        (placed.shard.clone(), false, None)
                    } else {
                        // Unmaterialized pending reservation whose pinned shard is now
                        // full or non-private: safely move the reservation via CAS
                        // (`replace_from`) onto an open or freshly created private shard.
                        let candidate_open: Vec<ShardState> = simulated_open
                            .iter()
                            .filter(|s| s.name != placed.shard)
                            .cloned()
                            .collect();
                        let choice = chat_rollup::pick_archive_shard_for_new(
                            &candidate_open,
                            est_chunks,
                            sess_bytes,
                            split_at,
                            all_private_shards.len() + new_shards_planned.len(),
                        );
                        if matches!(choice, ShardChoice::CreateNew { .. })
                            && !dry_run
                            && new_shards_planned.len() >= placement_limits.create_max
                        {
                            wave_more = true;
                            break;
                        }
                        if let Some(slot) = simulated_all.get_mut(&placed.shard) {
                            release_pending_from_shard(slot, placed);
                        }
                        if let Some(st) = simulated_open.iter_mut().find(|s| s.name == placed.shard) {
                            release_pending_from_shard(st, placed);
                        }
                        match choice {
                            ShardChoice::Existing(name) => {
                                if let Some(st) = simulated_open.iter_mut().find(|s| s.name == name) {
                                    st.chunks = st.chunks.saturating_add(est_chunks);
                                    st.sessions = st.sessions.saturating_add(1);
                                    st.bytes = st.bytes.saturating_add(sess_bytes);
                                    st.media_files = st.media_files.saturating_add(sess_media_files);
                                }
                                if let Some(slot) = simulated_all.get_mut(&name) {
                                    slot.chunks = slot.chunks.saturating_add(est_chunks);
                                    slot.sessions = slot.sessions.saturating_add(1);
                                    slot.bytes = slot.bytes.saturating_add(sess_bytes);
                                    slot.media_files = slot.media_files.saturating_add(sess_media_files);
                                }
                                (name, true, Some(placed.shard.clone()))
                            }
                            ShardChoice::CreateNew { label, title } => {
                                let placeholder = format!("(would create {label})");
                                let fresh_state = ShardState {
                                    name: placeholder.clone(),
                                    chunks: est_chunks,
                                    sessions: 1,
                                    bytes: sess_bytes,
                                    media_files: sess_media_files,
                                };
                                simulated_open.push(fresh_state.clone());
                                simulated_all.insert(placeholder.clone(), fresh_state);
                                new_shards_planned.push((placeholder.clone(), label, title));
                                (placeholder, true, Some(placed.shard.clone()))
                            }
                        }
                    }
                } else {
                    let choice = chat_rollup::pick_archive_shard_for_new(
                        &simulated_open,
                        est_chunks,
                        sess_bytes,
                        split_at,
                        all_private_shards.len() + new_shards_planned.len(),
                    );
                    if matches!(choice, ShardChoice::CreateNew { .. })
                        && !dry_run
                        && new_shards_planned.len() >= placement_limits.create_max
                    {
                        wave_more = true;
                        break;
                    }
                    match choice {
                        ShardChoice::Existing(name) => {
                            if let Some(st) = simulated_open.iter_mut().find(|s| s.name == name) {
                                st.chunks = st.chunks.saturating_add(est_chunks);
                                st.sessions = st.sessions.saturating_add(1);
                                st.bytes = st.bytes.saturating_add(sess_bytes);
                                st.media_files = st.media_files.saturating_add(sess_media_files);
                            }
                            if let Some(slot) = simulated_all.get_mut(&name) {
                                slot.chunks = slot.chunks.saturating_add(est_chunks);
                                slot.sessions = slot.sessions.saturating_add(1);
                                slot.bytes = slot.bytes.saturating_add(sess_bytes);
                                slot.media_files = slot.media_files.saturating_add(sess_media_files);
                            }
                            (name, true, None)
                        }
                        ShardChoice::CreateNew { label, title } => {
                            let placeholder = format!("(would create {label})");
                            let fresh_state = ShardState {
                                name: placeholder.clone(),
                                chunks: est_chunks,
                                sessions: 1,
                                bytes: sess_bytes,
                                media_files: sess_media_files,
                            };
                            simulated_open.push(fresh_state.clone());
                            simulated_all.insert(placeholder.clone(), fresh_state);
                            new_shards_planned.push((placeholder.clone(), label, title));
                            (placeholder, true, None)
                        }
                    }
                };

                plan.entry(target_key).or_default().push(PlannedItem {
                    chat_name: chat.name.clone(),
                    key,
                    session: sess,
                    is_new: is_new_placement,
                    bytes: sess_bytes,
                    chunks: est_chunks,
                    files: sess_files,
                    replace_from,
                });
                wave_chats_converted += 1;
                wave_planned_keys += 1;
            }

            if dry_run {
                let preview_choice = chat_rollup::pick_archive_shard(&open_for_new_shards, None, split_at);
                let archive = plan.keys().next().cloned().unwrap_or_else(|| match &preview_choice {
                    ShardChoice::Existing(name) => name.clone(),
                    ShardChoice::CreateNew { .. } => {
                        let (label, _) = chat_rollup::next_shard_identity(all_private_shards.len());
                        format!("(would create {label})")
                    }
                });
                return Ok(RolledUp {
                    dry_run: true,
                    idle_days,
                    split_at,
                    chats_considered: wave_chats_considered + wave_planned_keys,
                    chats_converted: wave_chats_converted,
                    skipped_empty: wave_skipped_empty,
                    archive,
                    made: false,
                    shards: all_private_shards,
                    added: 0,
                    updated: 0,
                    unchanged: wave_unchanged,
                    refused: wave_refused,
                    problems: wave_problems,
                    search: search::Searched::Skipped { why: "dry run".into() },
                });
            }

            // Atomically commit this wave's planned conversation destinations (both
            // existing shards and newly created shards) through the owner's Principal
            // DO (`POST /api/sessions/placement`) conditioned on `placement_state.version`.
            let mut created_map: BTreeMap<String, String> = BTreeMap::new();
            let mut wave_lease: Option<String> = None;
            let mut wave_made = false;
            if !plan.is_empty() {
                (hooks.before_commit)();
                let planned_placeholders: BTreeSet<&str> = new_shards_planned.iter().map(|(p, _, _)| p.as_str()).collect();
                let mut existing_req: Vec<SessionExistingPlacement> = Vec::new();
                for (target_key, items) in &plan {
                    if !planned_placeholders.contains(target_key.as_str()) {
                        for item in items {
                            existing_req.push(SessionExistingPlacement {
                                key: item.key.clone(),
                                shard: target_key.clone(),
                                is_new: item.is_new,
                                bytes: item.bytes,
                                chunks: item.chunks,
                                files: item.files,
                                replace_from: item.replace_from.clone(),
                            });
                        }
                    }
                }
                let mut create_req: Vec<SessionCreateShard> = Vec::new();
                let mut create_placeholders: Vec<String> = Vec::new();
                for (placeholder, label, title) in &new_shards_planned {
                    if let Some(items) = plan.get(placeholder) {
                        let keys: Vec<SessionCreatePlacement> = items
                            .iter()
                            .map(|item| SessionCreatePlacement {
                                key: item.key.clone(),
                                bytes: item.bytes,
                                chunks: item.chunks,
                                files: item.files,
                                replace_from: item.replace_from.clone(),
                            })
                            .collect();
                        if !keys.is_empty() {
                            create_req.push(SessionCreateShard {
                                label: label.clone(),
                                title: title.clone(),
                                keys,
                            });
                            create_placeholders.push(placeholder.clone());
                        }
                    }
                }
                assert!(create_req.len() <= placement_limits.create_max, "placement wave exceeds shard creation cap");
                assert!(
                    existing_req.len() + create_req.iter().map(|c| c.keys.len()).sum::<usize>() <= placement_limits.batch_max,
                    "placement wave exceeds key batch cap"
                );
                let req = SessionPlacementRequest {
                    if_version: placement_state.version,
                    existing: existing_req,
                    create: create_req,
                };
                match commit_placement(c, &req)? {
                    PlacementCommit::Applied(applied) => {
                        anyhow::ensure!(
                            applied.created.len() == create_placeholders.len(),
                            "placement response returned {} created shard(s) for {} requested",
                            applied.created.len(),
                            create_placeholders.len()
                        );
                        wave_lease = Some(applied.lease);
                        for (placeholder, created) in create_placeholders.into_iter().zip(applied.created) {
                            created_map.insert(placeholder, created.name);
                            wave_made = true;
                        }
                        (hooks.after_commit)();
                    }
                    PlacementCommit::Conflict(why) => {
                        if attempt < PLACEMENT_TRIES {
                            std::thread::sleep(Duration::from_millis(50 * attempt as u64));
                            continue 'placement;
                        }
                        anyhow::bail!(crate::api::CodedError {
                            code: crate::api::Code::Conflict,
                            msg: format!("session archive placement conflicted after {PLACEMENT_TRIES} attempts: {why}"),
                        });
                    }
                }
            }

            let mut updated_shards = all_private_shards;
            for (target_key, items) in plan {
                let archive = created_map.get(&target_key).cloned().unwrap_or(target_key);
                if primary_archive.is_empty() {
                    primary_archive = archive.clone();
                }
                let shard_chat_count = items.len();
                let key_to_chat: BTreeMap<String, String> = items.iter().map(|it| (it.key.clone(), it.chat_name.clone())).collect();
                let all_shard_chats: Vec<String> = items.iter().map(|it| it.chat_name.clone()).collect();
                // Fast pre-write privacy check via `/api/sessions/placement`;
                // the server also enforces strict `only_you` atomically across
                // every commit batch in `FragmentCell`.
                if !is_private_shard(c, &archive)? {
                    rejected_shards.insert(archive.clone());
                    handled_chats.extend(all_shard_chats);
                    total_chats_considered += shard_chat_count;
                    total_chats_converted += shard_chat_count;
                    wave_problems.push(format!("{archive}: sharing changed before write; aborted writing {shard_chat_count} chat(s)"));
                    continue;
                }
                let mut spool = Spool::new(kinds.clone())?;
                let mut spooled_keys = Vec::with_capacity(items.len());
                for item in items {
                    if spool.add(item.session).context("spooling chat for roll-up")? {
                        spooled_keys.push(item.key);
                    }
                }
                wave_refused.extend(std::mem::take(&mut spool.refused));
                if spooled_keys.is_empty() {
                    handled_chats.extend(all_shard_chats);
                    total_chats_considered += shard_chat_count;
                    total_chats_converted += shard_chat_count;
                    continue;
                }
                let write_opts = super::PrivateWriteOptions {
                    max_batch_files: hooks.max_batch_files,
                    max_batch_bytes: hooks.max_batch_bytes,
                    before_batch: match hooks.before_batch.as_mut() {
                        Some(f) => Some(&mut **f),
                        None => None,
                    },
                };
                let written = match super::write_private(c, &archive, &spool, wave_lease.as_deref(), write_opts) {
                    Ok(w) => w,
                    Err(super::PrivateWriteError::NotPrivate { why, partial }) => {
                        rejected_shards.insert(archive.clone());
                        handled_chats.extend(all_shard_chats);
                        total_chats_considered += shard_chat_count;
                        total_chats_converted += shard_chat_count;
                        total_added += partial.added;
                        total_updated += partial.updated;
                        total_unchanged += partial.unchanged;
                        wave_problems.push(format!(
                            "{archive}: sharing changed before write ({why}); aborted writing {shard_chat_count} chat(s)"
                        ));
                        continue;
                    }
                    Err(super::PrivateWriteError::PlacementStale { why, partial }) => {
                        let mut committed_chats = 0usize;
                        for key in partial.committed_keys {
                            if let Some(chat_name) = key_to_chat.get(&key) {
                                if handled_chats.insert(chat_name.clone()) {
                                    committed_chats += 1;
                                }
                            }
                        }
                        total_chats_considered += committed_chats;
                        total_chats_converted += committed_chats;
                        total_added += partial.added;
                        total_updated += partial.updated;
                        total_unchanged += partial.unchanged;
                        total_made |= wave_made;
                        if attempt < PLACEMENT_TRIES {
                            std::thread::sleep(Duration::from_millis(50 * attempt as u64));
                            continue 'placement;
                        }
                        anyhow::bail!(crate::api::CodedError {
                            code: crate::api::Code::Conflict,
                            msg: format!("session archive placement lease invalidated after {PLACEMENT_TRIES} attempts: {why}"),
                        });
                    }
                    Err(super::PrivateWriteError::Other(e)) => return Err(e),
                };
                let confirmed: Vec<ConfirmedSessionPlacement> = spooled_keys
                    .into_iter()
                    .map(|key| ConfirmedSessionPlacement {
                        key,
                        shard: archive.clone(),
                        lease: wave_lease.clone(),
                    })
                    .collect();
                confirm_placement(c, confirmed);
                handled_chats.extend(all_shard_chats);
                total_chats_considered += shard_chat_count;
                total_chats_converted += shard_chat_count;
                written_shards.insert(archive.clone());
                total_added += written.added;
                total_updated += written.updated;
                total_unchanged += written.unchanged;
                let after_sessions = written.entries.len();
                let after_bytes: u64 = written.entries.values().map(|e| e.bytes + e.media).sum();
                // Re-verify privacy right before indexing, and enforce `?onlyYou=1`
                // atomically on every search upsert as well.
                if let Some(ref mut on_before_search) = hooks.before_search_sync {
                    on_before_search(&archive);
                }
                if !is_private_shard(c, &archive)? {
                    rejected_shards.insert(archive.clone());
                    wave_problems.push(format!("{archive}: sharing changed before search sync; skipped indexing"));
                    continue;
                }
                let synced = search::sync_private(c, &archive, &spool);
                synced_shards.insert(archive.clone());
                merged_search = merge_search(merged_search, synced, &archive, &mut wave_problems);

                let after_chunks = shard_search_status(c, &archive).map(|(n, _)| n).unwrap_or_else(|_| {
                    updated_shards.iter().find(|s| s.name == archive).map_or(0, |s| s.chunks)
                });
                if let Some(s) = updated_shards.iter_mut().find(|s| s.name == archive) {
                    s.chunks = after_chunks;
                    s.sessions = after_sessions;
                    s.bytes = after_bytes;
                } else {
                    updated_shards.push(ShardState {
                        name: archive,
                        chunks: after_chunks,
                        sessions: after_sessions,
                        bytes: after_bytes,
                        media_files: 0,
                    });
                }
            }

            handled_chats.extend(wave_handled);
            reported_shared_shards.extend(wave_shared_reported);
            total_chats_considered += wave_chats_considered;
            total_skipped_empty += wave_skipped_empty;
            total_unchanged += wave_unchanged;
            total_made |= wave_made;
            total_refused.extend(wave_refused);
            total_problems.extend(wave_problems);
            break 'placement (wave_more, updated_shards, open_for_new_shards, needs_index_repair);
        };

        if !wave_more {
            break 'waves (updated_shards, open_for_new_shards, needs_index_repair);
        }
    };

    // Repair missing/stale indexes on private shards that had unindexed
    // committed files from an interrupted run even when no new chats landed.
    let repair_shards: Vec<String> = final_needs_index_repair
        .into_iter()
        .filter(|name| !written_shards.contains(name) && !rejected_shards.contains(name))
        .collect();
    if !repair_shards.is_empty() {
        let empty_spool = Spool::new(kinds.clone())?;
        for archive in repair_shards {
            if !is_private_shard(c, &archive)? {
                rejected_shards.insert(archive.clone());
                total_problems.push(format!("{archive}: sharing changed before index repair; skipped"));
                continue;
            }
            match super::write_private(c, &archive, &empty_spool, None, super::PrivateWriteOptions::default()) {
                Ok(_) => {}
                Err(super::PrivateWriteError::NotPrivate { why, .. }) => {
                    rejected_shards.insert(archive.clone());
                    total_problems.push(format!("{archive}: sharing changed before index repair ({why}); skipped"));
                }
                Err(super::PrivateWriteError::PlacementStale { why, .. }) => {
                    total_problems.push(format!("{archive}: index repair skipped ({why})"));
                }
                Err(super::PrivateWriteError::Other(e)) => return Err(e),
            }
        }
    }

    // Reconcile search indexes on existing private shards even when no files
    // changed, so a retry always repairs a previously failed search write.
    // Never reconcile shards that failed the pre-write privacy re-check.
    let existing_to_sync: Vec<String> = final_shards
        .iter()
        .map(|s| s.name.clone())
        .filter(|name| !synced_shards.contains(name) && !rejected_shards.contains(name))
        .collect();
    if !existing_to_sync.is_empty() {
        let empty_spool = Spool::new(kinds)?;
        for archive in existing_to_sync {
            if !is_private_shard(c, &archive)? {
                total_problems.push(format!("{archive}: sharing changed before search sync; skipped"));
                continue;
            }
            if primary_archive.is_empty() {
                primary_archive = archive.clone();
            }
            let synced = search::sync_private(c, &archive, &empty_spool);
            merged_search = merge_search(merged_search, synced, &archive, &mut total_problems);
            if let Ok((after_chunks, _)) = shard_search_status(c, &archive) {
                if let Some(s) = final_shards.iter_mut().find(|s| s.name == archive) {
                    s.chunks = after_chunks;
                }
            }
        }
    }

    if primary_archive.is_empty() {
        let preview_choice = chat_rollup::pick_archive_shard(&final_open_for_new, None, split_at);
        primary_archive = match preview_choice {
            ShardChoice::Existing(name) => name,
            ShardChoice::CreateNew { .. } => {
                let (label, _) = chat_rollup::next_shard_identity(final_shards.len());
                format!("(none; would create {label})")
            }
        };
    }

    Ok(RolledUp {
        dry_run: false,
        idle_days,
        split_at,
        chats_considered: total_chats_considered,
        chats_converted: total_chats_converted,
        skipped_empty: total_skipped_empty,
        archive: primary_archive,
        made: total_made,
        shards: final_shards,
        added: total_added,
        updated: total_updated,
        unchanged: total_unchanged,
        refused: total_refused,
        problems: total_problems,
        search: merged_search,
    })
}

pub fn print(r: &RolledUp) {
    if r.dry_run {
        println!(
            "dry-run: {} quiet chats found ({} indexable, {} empty) -> {} (split-at {} chunks)",
            r.chats_considered, r.chats_converted, r.skipped_empty, r.archive, r.split_at
        );
    } else if r.chats_converted == 0 {
        println!(
            "Session Archive {}: no quiet chats older than {}d to roll up ({} considered, {} empty, {} already up to date)",
            r.archive, r.idle_days, r.chats_considered, r.skipped_empty, r.unchanged
        );
    } else {
        let made = if r.made { " (made now)" } else { "" };
        println!(
            "Session Archive {}{made}: {} added, {} updated, {} already there ({} chats rolled up across {} shard(s))",
            r.archive,
            r.added,
            r.updated,
            r.unchanged,
            r.chats_converted,
            r.shards.len()
        );
    }
    for one in &r.refused {
        println!("  not rolled up: {} ({})", one.id, one.why);
    }
    for p in &r.problems {
        println!("  problem: {p}");
    }
    match &r.search {
        search::Searched::Skipped { why } => eprintln!("search: skipped ({why})"),
        search::Searched::Written { written, unchanged, unresolved, left_out, refused_count, .. } => {
            println!("search: {written} indexed, {unchanged} unchanged, {unresolved} unresolved, {left_out} left out, {refused_count} refused");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{AgentMode, Signer};
    use fragment_core::session::Index;
    use fragment_fakes::codestorage::{CodeStorage as FakeCs, Options as CsOptions};
    use fragment_fakes::http::{Request, Response, Server};
    use serde_json::json;
    use std::sync::{Arc, Barrier, Mutex};

    const OWNER: &str = "npub1owner";
    const AGENT: &str = "agent--a1b2";

    type PauseHook = Arc<dyn Fn(&str, &[String]) + Send + Sync>;

    struct HostState {
        cs: Arc<FakeCs>,
        fragments: Vec<Value>,
        chats: BTreeMap<String, Vec<Value>>,
        search_chunks: BTreeMap<String, u64>,
        max_input_tokens: u32,
        document_prefix: Option<String>,
        shared_shards: BTreeSet<String>,
        created_seq: usize,
        lease_seq: u64,
        placement_version: i64,
        placements: BTreeMap<String, PendingSessionPlacement>,
        placement_leases: BTreeMap<String, String>,
        committing: BTreeSet<String>,
        placement_posts: Vec<(usize, usize)>,
        in_flight_placement: bool,
        create_delay_ms: u64,
        /// When set for a shard name, shares that shard right AFTER the N-th
        /// `GET /api/sessions/placement` response is built (so the client sees
        /// `private: true` right before calling `POST .../sessions/commit`).
        share_after_placement_get: BTreeMap<String, usize>,
        placement_get_calls: usize,
        /// When true, `GET /api/f/{name}/invites` returns 403 Forbidden,
        /// mirroring `permit::agent_may_ask` for an editor-held agent.
        held_editor_agent: bool,
        invites_calls: usize,
        /// Optional hook invoked right AFTER `BeginSessionCommit` and BEFORE
        /// `CodeStorage::commit` (outside the `HostState` mutex) so a test can
        /// pause an admitted writer, expire/reset Principal's in-memory guard,
        /// and run a concurrent `replaceFrom` move.
        pause_after_begin_commit: Option<PauseHook>,
        /// One-shot lever: skips clearing `placements` after `CodeStorage::commit`
        /// succeeds, simulating a lost `EndSessionCommit` / crash.
        drop_end_commit_once: bool,
        fence_seq: u64,
        write_tokens_minted: usize,
        stale_lease_rejections: usize,
        head_moved_commit_rejections: usize,
        fence_already_present_rejections: usize,
        not_private_commit_rejections: usize,
    }

    struct MockHost {
        _server: Server,
        url: String,
        cs: Arc<FakeCs>,
        state: Arc<Mutex<HostState>>,
    }

    impl MockHost {
        fn start() -> Self {
            let cs = Arc::new(
                FakeCs::start(CsOptions {
                    page_size: 1000,
                    host_routes: true,
                    ..CsOptions::default()
                })
                .expect("start fake code.storage"),
            );
            let state = Arc::new(Mutex::new(HostState {
                cs: Arc::clone(&cs),
                fragments: Vec::new(),
                chats: BTreeMap::new(),
                search_chunks: BTreeMap::new(),
                max_input_tokens: fragment_core::embed::MAX_INPUT_TOKENS_DEFAULT,
                document_prefix: None,
                shared_shards: BTreeSet::new(),
                created_seq: 0,
                lease_seq: 0,
                placement_version: 0,
                placements: BTreeMap::new(),
                placement_leases: BTreeMap::new(),
                committing: BTreeSet::new(),
                placement_posts: Vec::new(),
                in_flight_placement: false,
                create_delay_ms: 0,
                share_after_placement_get: BTreeMap::new(),
                placement_get_calls: 0,
                held_editor_agent: false,
                invites_calls: 0,
                pause_after_begin_commit: None,
                drop_end_commit_once: false,
                fence_seq: 0,
                write_tokens_minted: 0,
                stale_lease_rejections: 0,
                head_moved_commit_rejections: 0,
                fence_already_present_rejections: 0,
                not_private_commit_rejections: 0,
            }));
            let st = Arc::clone(&state);
            let http = reqwest::blocking::Client::new();
            let server = Server::start(0, Arc::new(move |req: &Request| handle(&st, &http, req))).expect("start mock rollup host");
            let url = server.url.clone();
            Self { _server: server, url, cs, state }
        }

        fn add_archive(&self, name: &str, title: &str, chunks: u64) {
            self.add_archive_with_archived(name, title, chunks, false);
        }

        fn add_archive_with_archived(&self, name: &str, title: &str, chunks: u64, archived: bool) {
            self.cs.seed_repo(name, &[("fragment.json", br#"{"template":"sessions"}"#)]);
            self.cs.enable_search(name);
            let mut s = self.state.lock().unwrap();
            s.fragments.push(json!({
                "name": name,
                "role": "owner",
                "owned": true,
                "kind": "sessions",
                "title": title,
                "onlyYou": true,
                "archived": archived
            }));
            s.search_chunks.insert(name.to_string(), chunks);
        }

        fn add_brain_with_archived(&self, name: &str, title: &str, archived: bool) {
            let mut s = self.state.lock().unwrap();
            s.fragments.push(json!({
                "name": name,
                "role": "owner",
                "owned": true,
                "kind": "brain",
                "title": title,
                "onlyYou": true,
                "archived": archived
            }));
        }

        fn set_archived(&self, name: &str, archived: bool) {
            let mut s = self.state.lock().unwrap();
            let mut bumped = false;
            for f in &mut s.fragments {
                if f["name"] == name {
                    f["archived"] = json!(archived);
                    if f["kind"] == "sessions" && f["role"] == "owner" {
                        bumped = true;
                    }
                }
            }
            if bumped {
                s.placement_version += 1;
            }
        }

        fn share_archive(&self, name: &str) {
            let mut s = self.state.lock().unwrap();
            s.shared_shards.insert(name.to_string());
            for f in &mut s.fragments {
                if f["name"] == name {
                    f["onlyYou"] = json!(false);
                    f["sharing"] = json!({ "visibility": "members", "members": 2, "guests": 0 });
                }
            }
        }

        fn share_after_placement_get(&self, name: &str, call_number: usize) {
            let mut s = self.state.lock().unwrap();
            s.share_after_placement_get.insert(name.to_string(), call_number);
        }

        fn reset_principal_gate(&self) {
            let mut s = self.state.lock().unwrap();
            s.committing.clear();
            s.in_flight_placement = false;
        }

        fn set_held_editor_agent(&self, on: bool) {
            self.state.lock().unwrap().held_editor_agent = on;
        }

        fn set_pause_after_begin_commit<F>(&self, hook: F)
        where
            F: Fn(&str, &[String]) + Send + Sync + 'static,
        {
            self.state.lock().unwrap().pause_after_begin_commit = Some(Arc::new(hook));
        }

        fn clear_pause_after_begin_commit(&self) {
            self.state.lock().unwrap().pause_after_begin_commit = None;
        }

        fn drop_next_end_commit(&self) {
            self.state.lock().unwrap().drop_end_commit_once = true;
        }

        fn set_chat(&self, name: &str, title: &str, preview_at: i64, records: Vec<Value>) {
            let mut s = self.state.lock().unwrap();
            if !s.fragments.iter().any(|f| f["name"] == name) {
                s.fragments.push(json!({
                    "name": name,
                    "role": "owner",
                    "owned": true,
                    "kind": "chat",
                    "title": title,
                    "chatRelease": true,
                    "previewAt": preview_at
                }));
            }
            s.chats.insert(name.to_string(), records);
        }

        fn client(&self) -> Client {
            Client::new(&self.url, crate::auth::fixed(7))
        }

        fn agent_client(&self) -> Client {
            Client::new(
                &self.url,
                Signer::Agent(AgentMode {
                    agent: AGENT.to_string(),
                    acting_for: Some(OWNER.to_string()),
                }),
            )
        }

        fn owned_session_shards(&self) -> Vec<String> {
            let s = self.state.lock().unwrap();
            let mut names: Vec<String> = s
                .fragments
                .iter()
                .filter(|f| f["kind"] == "sessions")
                .filter_map(|f| f["name"].as_str().map(str::to_string))
                .collect();
            names.sort();
            names
        }
    }

    fn forward_to_cs(cs_url: &str, http: &reqwest::blocking::Client, req: &Request) -> Response {
        let url = format!("{cs_url}{}", req.target);
        let builder = match req.method.as_str() {
            "GET" => http.get(&url),
            "POST" => http.post(&url).body(req.body.clone()),
            "PUT" => http.put(&url).body(req.body.clone()),
            "HEAD" => http.head(&url),
            _ => return Response::json(405, &json!({ "error": "method_not_allowed" })),
        };
        let resp = builder.send().expect("forward to fake code.storage");
        let status = resp.status().as_u16();
        let body = resp.bytes().expect("read forwarded body").to_vec();
        Response { status, headers: vec![("content-type".into(), "application/json".into())], body, unanswered: false, upgrade: None }
    }

    fn handle(state: &Arc<Mutex<HostState>>, http: &reqwest::blocking::Client, req: &Request) -> Response {
        if req.method == "GET" && req.path == "/api/fragments" {
            let acting_for_owner = req.query.get("for").map(String::as_str) == Some(OWNER);
            let s = state.lock().unwrap();
            let fragments: Vec<Value> = s
                .fragments
                .iter()
                .map(|f| {
                    if acting_for_owner {
                        // Mirror `cell/src/lib.rs::reachable`: personal list flags
                        // are stripped (`archived: false`, `previewAt: null`, etc.),
                        // and `?archived=` is never supported or honored.
                        let mut row = f.clone();
                        let obj = row.as_object_mut().unwrap();
                        obj.insert("role".into(), json!("editor"));
                        obj.insert("owned".into(), json!(true));
                        obj.insert("archived".into(), json!(false));
                        obj.insert("onlyYou".into(), json!(false));
                        obj.remove("sharing");
                        obj.remove("previewAt");
                        row
                    } else {
                        f.clone()
                    }
                })
                .collect();
            return Response::json(200, &json!({ "fragments": fragments }));
        }
        if req.method == "GET" && req.path == "/api/sessions/placement" {
            let mut s = state.lock().unwrap();
            s.placement_get_calls += 1;
            let call_n = s.placement_get_calls;
            let mut shards: Vec<Value> = s
                .fragments
                .iter()
                .filter(|f| f["kind"] == "sessions" && f["role"] == "owner")
                .map(|f| {
                    let name = f["name"].as_str().unwrap_or("");
                    json!({
                        "name": name,
                        "active": !f["archived"].as_bool().unwrap_or(false),
                        "private": !s.shared_shards.contains(name),
                    })
                })
                .collect();
            shards.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
            let resp = Response::json(
                200,
                &json!({
                    "version": s.placement_version,
                    "shards": shards,
                    "placements": s.placements,
                }),
            );
            // Simulate a shard becoming shared RIGHT AFTER this `GET /api/sessions/placement`
            // snapshot is built and BEFORE the client's `POST .../sessions/commit`.
            let to_share: Vec<String> = s
                .share_after_placement_get
                .iter()
                .filter(|&(_, &n)| n == call_n)
                .map(|(name, _)| name.clone())
                .collect();
            for name in to_share {
                s.shared_shards.insert(name.clone());
                for f in &mut s.fragments {
                    if f["name"] == name {
                        f["onlyYou"] = json!(false);
                        f["sharing"] = json!({ "visibility": "members", "members": 2, "guests": 0 });
                    }
                }
            }
            return resp;
        }
        if req.method == "POST" && req.path == "/api/sessions/placement" {
            let ask: SessionPlacementRequest = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(e) => return Response::json(400, &json!({ "error": "invalid_request", "message": e.to_string() })),
            };
            if ask.existing.is_empty() && ask.create.is_empty() {
                return Response::json(400, &json!({ "error": "invalid_request", "message": "placement request must include at least one placement" }));
            }
            if ask.create.len() > limits::SESSION_PLACEMENT_CREATE_MAX {
                return Response::json(
                    400,
                    &json!({ "error": "invalid_request", "message": format!("placement request may create at most {} archive shards at once", limits::SESSION_PLACEMENT_CREATE_MAX) }),
                );
            }
            let total_keys = ask.existing.len() + ask.create.iter().map(|c| c.keys.len()).sum::<usize>();
            if total_keys == 0 || total_keys > limits::SESSION_PLACEMENT_BATCH_MAX {
                return Response::json(
                    400,
                    &json!({ "error": "invalid_request", "message": format!("placement request must name between 1 and {} conversation keys", limits::SESSION_PLACEMENT_BATCH_MAX) }),
                );
            }
            let has_moves = ask.existing.iter().any(|e| e.replace_from.is_some())
                || ask.create.iter().any(|c| c.keys.iter().any(|k| k.replace_from.is_some()));
            let (delay_ms, cs_url, moves_by_shard) = {
                let mut s = state.lock().unwrap();
                if s.in_flight_placement {
                    return Response::json(
                        409,
                        &json!({ "error": "conflict", "message": "another session archive placement is already in flight for this owner; reload and retry" }),
                    );
                }
                if ask.if_version != s.placement_version {
                    return Response::json(
                        409,
                        &json!({ "error": "conflict", "message": "session archive placement changed since inspection; reload and retry" }),
                    );
                }
                let owned: BTreeMap<String, bool> = s
                    .fragments
                    .iter()
                    .filter(|f| f["kind"] == "sessions" && f["role"] == "owner")
                    .filter_map(|f| Some((f["name"].as_str()?.to_string(), !f["archived"].as_bool().unwrap_or(false))))
                    .collect();
                for e in &ask.existing {
                    if s.committing.contains(&e.key) {
                        return Response::json(
                            409,
                            &json!({ "error": "conflict", "reason": "placement_stale", "message": "a commit for this conversation is in flight" }),
                        );
                    }
                    let Some(&active) = owned.get(&e.shard) else {
                        return Response::json(409, &json!({ "error": "conflict", "message": "target shard not owned" }));
                    };
                    if let Some(prev) = s.placements.get(&e.key) {
                        if prev.shard != e.shard {
                            if e.replace_from.as_deref() != Some(prev.shard.as_str()) {
                                return Response::json(409, &json!({ "error": "conflict", "message": "conversation already placed on another shard" }));
                            }
                            if !active {
                                return Response::json(409, &json!({ "error": "conflict", "message": "target shard is archived" }));
                            }
                        }
                    } else {
                        if e.replace_from.is_some() {
                            return Response::json(409, &json!({ "error": "conflict", "message": "pending placement to move no longer exists" }));
                        }
                        if e.is_new && !active {
                            return Response::json(409, &json!({ "error": "conflict", "message": "target shard is archived" }));
                        }
                    }
                }
                for c in &ask.create {
                    for item in &c.keys {
                        if s.committing.contains(&item.key) {
                            return Response::json(
                                409,
                                &json!({ "error": "conflict", "reason": "placement_stale", "message": "a commit for this conversation is in flight" }),
                            );
                        }
                        if let Some(prev) = s.placements.get(&item.key) {
                            if item.replace_from.as_deref() != Some(prev.shard.as_str()) {
                                return Response::json(409, &json!({ "error": "conflict", "message": "conversation already placed on a shard" }));
                            }
                        } else if item.replace_from.is_some() {
                            return Response::json(409, &json!({ "error": "conflict", "message": "pending placement to move no longer exists" }));
                        }
                    }
                }
                if ask.create.is_empty() && !has_moves {
                    s.lease_seq += 1;
                    let lease = format!("lease-{}", s.lease_seq);
                    for e in &ask.existing {
                        s.placements.insert(
                            e.key.clone(),
                            PendingSessionPlacement {
                                shard: e.shard.clone(),
                                bytes: e.bytes,
                                chunks: e.chunks,
                                files: e.files,
                            },
                        );
                        s.placement_leases.insert(e.key.clone(), lease.clone());
                    }
                    s.placement_posts.push((0, total_keys));
                    s.placement_version += 1;
                    return Response::json(
                        200,
                        &json!({ "version": s.placement_version, "lease": lease, "created": [] }),
                    );
                }
                // Phase 1: revoke old lease on moving keys before releasing control.
                let mut moves: BTreeMap<String, Vec<String>> = BTreeMap::new();
                for e in &ask.existing {
                    if let Some(from) = &e.replace_from {
                        s.placement_leases.insert(e.key.clone(), String::new());
                        moves.entry(from.clone()).or_default().push(e.key.clone());
                    }
                }
                for c in &ask.create {
                    for item in &c.keys {
                        if let Some(from) = &item.replace_from {
                            s.placement_leases.insert(item.key.clone(), String::new());
                            moves.entry(from.clone()).or_default().push(item.key.clone());
                        }
                    }
                }
                s.in_flight_placement = true;
                (s.create_delay_ms, s.cs.url.clone(), moves)
            };
            // Phase 2a: fence every `replaceFrom` source shard directly in CodeStorage!
            for (from_shard, keys) in moves_by_shard {
                let mut fenced = false;
                for _ in 0..8 {
                    let (head, present, nonce) = {
                        let mut s = state.lock().unwrap();
                        let head = s.cs.branch(&from_shard, "main");
                        let present: Vec<String> = keys
                            .iter()
                            .filter(|k| s.cs.file_at(&from_shard, "main", &session::session_path(k)).is_some())
                            .cloned()
                            .collect();
                        s.fence_seq += 1;
                        (head, present, s.fence_seq)
                    };
                    if !present.is_empty() {
                        let mut s = state.lock().unwrap();
                        s.fence_already_present_rejections += 1;
                        for k in &present {
                            if s.placements.get(k).is_some_and(|p| p.shard == from_shard) {
                                s.placements.remove(k);
                                s.placement_leases.remove(k);
                            }
                        }
                        s.placement_version += 1;
                        s.in_flight_placement = false;
                        return Response::json(
                            409,
                            &json!({
                                "error": "conflict",
                                "reason": "placement_stale",
                                "message": "conversation already committed on source archive shard; reload and retry"
                            }),
                        );
                    }
                    let fence_bytes = format!("{{\"fence\":\"{nonce}\"}}\n").into_bytes();
                    let expected = head.as_deref().unwrap_or("0000000000000000000000000000000000000000");
                    let changes = [fragment_core::codestorage::FileChange::Upsert { path: ".rollup-fence.json", bytes: &fence_bytes }];
                    let pack = fragment_core::codestorage::commit_pack(
                        "main",
                        Some(expected),
                        "session placement move fence",
                        ("fragment", "fragment@fragment.internal"),
                        &changes,
                    );
                    let resp = http
                        .post(format!("{cs_url}/api/repos/{from_shard}/commit-pack"))
                        .header("content-type", "application/x-ndjson")
                        .body(pack)
                        .send()
                        .expect("fence commit-pack to fake code.storage");
                    match resp.status().as_u16() {
                        200 | 201 => {
                            fenced = true;
                            break;
                        }
                        409 | 412 => continue,
                        other => {
                            state.lock().unwrap().in_flight_placement = false;
                            return Response::json(502, &json!({ "error": "upstream_failed", "message": format!("fence {other}") }));
                        }
                    }
                }
                if !fenced {
                    state.lock().unwrap().in_flight_placement = false;
                    return Response::json(
                        409,
                        &json!({ "error": "conflict", "reason": "placement_stale", "message": "source archive main kept moving while fencing" }),
                    );
                }
            }
            if delay_ms > 0 {
                std::thread::sleep(Duration::from_millis(delay_ms));
            }
            let mut s = state.lock().unwrap();
            let mut created = Vec::new();
            let created_count = ask.create.len();
            s.lease_seq += 1;
            let lease = format!("lease-{}", s.lease_seq);
            for spec in ask.create {
                s.created_seq += 1;
                let suffix = format!("s{:03}", s.created_seq);
                let name = format!("{}--{suffix}", spec.label);
                s.cs.seed_repo(&name, &[("fragment.json", br#"{"template":"sessions"}"#)]);
                s.cs.enable_search(&name);
                s.fragments.push(json!({
                    "name": name,
                    "role": "owner",
                    "owned": true,
                    "kind": "sessions",
                    "title": spec.title,
                    "onlyYou": true,
                    "archived": false
                }));
                s.search_chunks.insert(name.clone(), 0);
                for item in spec.keys {
                    s.placement_leases.insert(item.key.clone(), lease.clone());
                    s.placements.insert(
                        item.key,
                        PendingSessionPlacement {
                            shard: name.clone(),
                            bytes: item.bytes,
                            chunks: item.chunks,
                            files: item.files,
                        },
                    );
                }
                created.push(json!({ "label": spec.label, "name": name }));
            }
            for e in ask.existing {
                s.placement_leases.insert(e.key.clone(), lease.clone());
                s.placements.insert(
                    e.key,
                    PendingSessionPlacement {
                        shard: e.shard,
                        bytes: e.bytes,
                        chunks: e.chunks,
                        files: e.files,
                    },
                );
            }
            s.placement_posts.push((created_count, total_keys));
            s.placement_version += 1;
            s.in_flight_placement = false;
            return Response::json(
                200,
                &json!({ "version": s.placement_version, "lease": lease, "created": created }),
            );
        }
        if req.method == "POST" && req.path == "/api/sessions/placement/confirm" {
            let ask: SessionPlacementConfirm = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(e) => return Response::json(400, &json!({ "error": "invalid_request", "message": e.to_string() })),
            };
            if ask.confirmed.len() > limits::SESSION_PLACEMENT_BATCH_MAX {
                return Response::json(
                    400,
                    &json!({ "error": "invalid_request", "message": format!("confirmation request may name at most {} conversations", limits::SESSION_PLACEMENT_BATCH_MAX) }),
                );
            }
            let mut s = state.lock().unwrap();
            let mut cleared = 0u64;
            for item in ask.confirmed {
                let lease_ok = match item.lease.as_deref() {
                    Some(l) if !l.is_empty() => s.placement_leases.get(&item.key).map(String::as_str) == Some(l),
                    _ => true,
                };
                if lease_ok && s.placements.get(&item.key).is_some_and(|p| p.shard == item.shard) {
                    s.placements.remove(&item.key);
                    s.placement_leases.remove(&item.key);
                    cleared += 1;
                }
            }
            if cleared > 0 {
                s.placement_version += 1;
            }
            return Response::json(200, &json!({ "cleared": cleared }));
        }
        if let Some(rest) = req.path.strip_prefix("/api/f/") {
            if let Some((name, tail)) = rest.split_once('/') {
                if req.method == "GET" && tail == "status" {
                    return Response::json(
                        200,
                        &json!({
                            "name": name,
                            "kind": "sessions",
                            "npub": "npub1frag",
                            "owner": OWNER,
                            "role": "owner",
                            "visibility": "members",
                            "repo": format!("repo-{name}"),
                            "pins": { "main": null, "live": null },
                            "counts": { "files": 1, "events": 0, "members": 1 },
                            "code": { "sha": null, "id": null, "operations": {}, "error": null },
                            "viewToken": null,
                            "inboxToken": null,
                            "urls": { "canonical": "http://127.0.0.1" }
                        }),
                    );
                }
                if req.method == "GET" && tail == "members" {
                    let s = state.lock().unwrap();
                    let is_shared = s.shared_shards.contains(name);
                    let mut members = vec![json!({
                        "principal": OWNER,
                        "role": "owner",
                        "addedBy": OWNER,
                        "addedAt": 1_700_000_000_000i64,
                        "kind": "person",
                        "email": "maya@example.com"
                    })];
                    if is_shared {
                        members.push(json!({
                            "principal": "npub1other",
                            "role": "editor",
                            "addedBy": OWNER,
                            "addedAt": 1_700_000_000_001i64,
                            "kind": "person",
                            "email": "other@example.com"
                        }));
                    }
                    return Response::json(200, &json!({ "members": members }));
                }
                if req.method == "GET" && tail == "invites" {
                    let mut s = state.lock().unwrap();
                    s.invites_calls += 1;
                    if s.held_editor_agent {
                        return Response::json(
                            403,
                            &json!({ "error": "forbidden", "message": "an agent its owner holds below them shares nothing" }),
                        );
                    }
                    return Response::json(200, &json!({ "invites": [] }));
                }
                if req.method == "POST" && tail == "sessions/commit" {
                    use base64::Engine as _;
                    let ask: fragment_proto::SessionCommitRequest = match serde_json::from_slice(&req.body) {
                        Ok(v) => v,
                        Err(e) => return Response::json(400, &json!({ "error": "invalid_request", "message": e.to_string() })),
                    };
                    let mut decoded: Vec<(String, Vec<u8>)> = Vec::with_capacity(ask.files.len());
                    let mut keys: Vec<String> = Vec::new();
                    for f in &ask.files {
                        let bytes = match base64::engine::general_purpose::STANDARD.decode(f.base64.as_bytes()) {
                            Ok(b) => b,
                            Err(e) => return Response::json(400, &json!({ "error": "invalid_request", "message": e.to_string() })),
                        };
                        if let Some(k) = session::key_of_path(&f.path) {
                            keys.push(k.to_string());
                        }
                        decoded.push((f.path.clone(), bytes));
                    }
                    let (cs_url, cas_head, pause_hook) = {
                        let mut s = state.lock().unwrap();
                        if s.shared_shards.contains(name) {
                            s.not_private_commit_rejections += 1;
                            return Response::json(
                                403,
                                &json!({
                                    "error": "forbidden",
                                    "reason": "not_private",
                                    "message": "session archive shard is no longer private (only you); refusing private archive write"
                                }),
                            );
                        }
                        let cas_head = ask
                            .expected_head
                            .clone()
                            .or_else(|| s.cs.branch(name, "main"))
                            .unwrap_or_else(|| "0000000000000000000000000000000000000000".to_string());
                        if !keys.is_empty() {
                            let lease = ask.lease.as_deref().unwrap_or("");
                            let valid = !lease.is_empty()
                                && keys.iter().all(|k| {
                                    !s.committing.contains(k)
                                        && s.placements.get(k).is_some_and(|p| p.shard == name)
                                        && s.placement_leases.get(k).map(String::as_str) == Some(lease)
                                });
                            if !valid {
                                s.stale_lease_rejections += 1;
                                return Response::json(
                                    409,
                                    &json!({
                                        "error": "conflict",
                                        "reason": "placement_stale",
                                        "message": "session archive placement lease is stale or moved to another shard; reload and retry"
                                    }),
                                );
                            }
                            for k in &keys {
                                s.committing.insert(k.clone());
                            }
                        }
                        let hook = if !keys.is_empty() { s.pause_after_begin_commit.clone() } else { None };
                        (s.cs.url.clone(), cas_head, hook)
                    };
                    if let Some(hook) = pause_hook {
                        hook(name, &keys);
                    }
                    let changes: Vec<fragment_core::codestorage::FileChange<'_>> = decoded
                        .iter()
                        .map(|(p, b)| fragment_core::codestorage::FileChange::Upsert { path: p.as_str(), bytes: b })
                        .collect();
                    let pack = fragment_core::codestorage::commit_pack(
                        "main",
                        Some(cas_head.as_str()),
                        &ask.message,
                        (OWNER, "owner@fragment.invalid"),
                        &changes,
                    );
                    let resp = http
                        .post(format!("{cs_url}/api/repos/{name}/commit-pack"))
                        .header("content-type", "application/x-ndjson")
                        .body(pack)
                        .send()
                        .expect("commit-pack to fake code.storage");
                    let status = resp.status().as_u16();
                    let body = resp.bytes().expect("read commit-pack body").to_vec();
                    let mut s = state.lock().unwrap();
                    for k in &keys {
                        s.committing.remove(k);
                    }
                    let answer = match status {
                        200 | 201 => {
                            let v: Value = serde_json::from_slice(&body).unwrap_or_default();
                            let tip = fragment_core::codestorage::committed(&v).unwrap_or_default();
                            (true, Response::json(200, &json!({ "commit": tip, "unchanged": false })))
                        }
                        412 => {
                            let head = s.cs.branch(name, "main").unwrap_or_default();
                            (true, Response::json(200, &json!({ "commit": head, "unchanged": true })))
                        }
                        409 => {
                            s.head_moved_commit_rejections += 1;
                            (
                                false,
                                Response::json(
                                    409,
                                    &json!({
                                        "error": "conflict",
                                        "reason": "head_moved",
                                        "message": "archive main moved before this batch committed; rebase and retry"
                                    }),
                                ),
                            )
                        }
                        _ => (
                            false,
                            Response::json(502, &json!({ "error": "upstream_failed", "message": format!("code.storage {status}") })),
                        ),
                    };
                    let drop_end = answer.0 && !keys.is_empty() && std::mem::replace(&mut s.drop_end_commit_once, false);
                    if answer.0 && !keys.is_empty() && !drop_end {
                        let lease = ask.lease.as_deref().unwrap_or("");
                        let mut cleared = 0usize;
                        for k in &keys {
                            if s.placements.get(k).is_some_and(|p| p.shard == name)
                                && s.placement_leases.get(k).map(String::as_str) == Some(lease)
                            {
                                s.placements.remove(k);
                                s.placement_leases.remove(k);
                                cleared += 1;
                            }
                        }
                        if cleared > 0 {
                            s.placement_version += 1;
                        }
                    }
                    return answer.1;
                }
                if req.method == "POST" && tail == "search/upsert" {
                    let only_you = req.query.get("onlyYou").is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
                    let (is_shared, max_input_tokens, document_prefix, cur_total, prev_chunks) = {
                        let s = state.lock().unwrap();
                        let is_shared = s.shared_shards.contains(name);
                        let live = s.cs.search_index(name, |ix| ix.sources.values().map(|h| h.sections.len() as u64).sum::<u64>()).unwrap_or(0);
                        let override_chunks = s.search_chunks.get(name).copied().unwrap_or(0);
                        let up_source = serde_json::from_slice::<fragment_proto::search::Upsert>(&req.body).ok();
                        let prev = up_source
                            .as_ref()
                            .and_then(|u| s.cs.search_index(name, |ix| ix.sources.get(&u.source).map(|h| h.sections.len() as u64)).flatten())
                            .unwrap_or(0);
                        (is_shared, s.max_input_tokens, s.document_prefix.clone(), override_chunks.max(live), prev)
                    };
                    if only_you && is_shared {
                        return Response::json(
                            403,
                            &json!({
                                "error": "forbidden",
                                "reason": "not_private",
                                "message": "session archive shard is no longer private (only you); refusing private archive write"
                            }),
                        );
                    }
                    if let Ok(up) = serde_json::from_slice::<fragment_proto::search::Upsert>(&req.body) {
                        let real_chunks = fragment_core::searchable::chunked(&up, max_input_tokens, document_prefix.as_deref()).len() as u64;
                        let projected = cur_total.saturating_sub(prev_chunks).saturating_add(real_chunks);
                        if projected > chat_rollup::CHUNKS_MAX {
                            return Response::json(
                                507,
                                &json!({
                                    "error": "storage_full",
                                    "message": format!("this fragment's index holds {cur_total} chunks, at most {}: split its sources across fragments", chat_rollup::CHUNKS_MAX)
                                }),
                            );
                        }
                    }
                }
                if req.method == "GET" && tail == "storage-token" && req.query.get("access").map(String::as_str) != Some("read") {
                    state.lock().unwrap().write_tokens_minted += 1;
                }
                if req.method == "GET" && tail == "search/status" {
                    let s = state.lock().unwrap();
                    let live = s.cs.search_index(name, |ix| ix.sources.values().map(|h| h.sections.len() as u64).sum::<u64>()).unwrap_or(0);
                    let override_chunks = s.search_chunks.get(name).copied().unwrap_or(0);
                    let mut body = json!({
                        "chunks": override_chunks.max(live),
                        "max_input_tokens": s.max_input_tokens,
                    });
                    if let Some(prefix) = &s.document_prefix {
                        body["document_prefix"] = json!(prefix);
                    }
                    return Response::json(200, &body);
                }
                if req.method == "GET" && tail == "channels/chat" {
                    let s = state.lock().unwrap();
                    let all = s.chats.get(name).cloned().unwrap_or_default();
                    let after = req.query.get("after").and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
                    let records: Vec<Value> = all.into_iter().filter(|r| r["seq"].as_i64().unwrap_or(0) > after).collect();
                    let next = records.last().and_then(|r| r["seq"].as_i64()).unwrap_or(after);
                    return Response::json(200, &json!({ "channel": "chat", "records": records, "next": next, "more": false }));
                }
                let cs_url = state.lock().unwrap().cs.url.clone();
                return forward_to_cs(&cs_url, http, req);
            }
        }
        Response::json(404, &json!({ "error": "not_found", "message": req.path }))
    }

    fn chat_rec(seq: i64, at: i64, author: &str, text: &str) -> Value {
        json!({
            "channel": "chat",
            "seq": seq,
            "at": at,
            "principal": if author == "agent" { "npub1agent" } else { OWNER },
            "author": author,
            "kind": "message",
            "body": { "text": text }
        })
    }

    /// Blocker 1: an interrupted roll-up that committed `sessions/<key>.json`
    /// but stopped before committing `index/chat.json` must still discover the
    /// committed snapshot via file discovery, preserve its pruned live prefix
    /// through `merge_retained_prefix`, repair `index/chat.json`, and never
    /// duplicate the conversation onto a second shard (even when the existing
    /// shard is at `split_at`).
    #[test]
    fn interrupted_rollup_missing_index_preserves_pruned_prefix_without_duplicating() {
        for shard_chunks in [1u64, chat_rollup::CHUNKS_SPLIT_DEFAULT] {
            let host = MockHost::start();
            let shard1 = "sessions--a1b2";
            let chat = "quiet--c3d4";
            host.add_archive(shard1, "Session Archive", shard_chunks);

            // Simulate Run 1 committing `sessions/fragment-quiet--c3d4.json`
            // (seq 1..=3) and stopping BEFORE committing `index/chat.json`.
            let initial_records = vec![
                ChatRecord { seq: 1, at: 1_700_000_000_000, principal: OWNER.into(), author: Some("person".into()), body: json!({ "text": "Ancient pruned question" }) },
                ChatRecord { seq: 2, at: 1_700_000_010_000, principal: "npub1agent".into(), author: Some("agent".into()), body: json!({ "text": "Ancient answer" }) },
                ChatRecord { seq: 3, at: 1_700_000_020_000, principal: OWNER.into(), author: Some("person".into()), body: json!({ "text": "Retained middle message" }) },
            ];
            let prior = chat_rollup::chat_to_session(chat, Some("Quiet chat"), &initial_records, &BTreeMap::new()).unwrap();
            let (prior_entry, prior_bytes) = prior.filed().unwrap();
            let sess_path = session::session_path(&prior_entry.key);
            host.cs.external_commit(shard1, "main", &[(sess_path.as_str(), Some(&prior_bytes))], "interrupted rollup: session committed without index");
            assert!(host.cs.file_at(shard1, "main", &session::index_path(&Kind::Chat)).is_none(), "index/chat.json absent before retry");

            // Channel retention now prunes seq 1 and a new message seq 4 arrives.
            host.set_chat(
                chat,
                "Quiet chat",
                1_700_000_030_000,
                vec![
                    chat_rec(2, 1_700_000_010_000, "agent", "Ancient answer"),
                    chat_rec(3, 1_700_000_020_000, "person", "Retained middle message"),
                    chat_rec(4, 1_700_000_030_000, "agent", "Fresh reply after prune"),
                ],
            );

            let res = run(&host.client(), 0, vec![chat.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, false).expect("retry rollup succeeds");
            assert!(!res.made, "must update existing shard in place, never create a duplicate shard (chunks={shard_chunks})");
            assert_eq!((res.added, res.updated), (0, 1), "must recognize existing file as an update (chunks={shard_chunks})");
            assert!(res.problems.is_empty(), "no problems expected: {:?}", res.problems);
            assert_eq!(res.shards.len(), 1);

            let merged_bytes = host.cs.file_at(shard1, "main", &sess_path).expect("merged session committed");
            let merged: Session = serde_json::from_slice(&merged_bytes).unwrap();
            assert_eq!(
                merged.messages.iter().filter_map(|m| m.text.as_deref()).collect::<Vec<_>>(),
                vec!["Ancient pruned question", "Ancient answer", "Retained middle message", "Fresh reply after prune"],
                "pruned prefix seq 1 must be preserved on retry (chunks={shard_chunks})"
            );

            let idx_bytes = host.cs.file_at(shard1, "main", &session::index_path(&Kind::Chat)).expect("index/chat.json repaired");
            let idx: Index = serde_json::from_slice(&idx_bytes).unwrap();
            assert_eq!(idx.sessions.len(), 1);
            assert_eq!(idx.sessions[0].key, prior_entry.key);
            assert_eq!(idx.sessions[0].sha256, fragment_core::blob::sha256_hex(&merged_bytes));
        }
    }

    fn seed_indexed_sessions(cs: &FakeCs, shard: &str, count: usize, media_per_entry: u64) {
        let dummy = b"{}";
        let paths: Vec<String> = (0..count).map(|i| session::session_path(&format!("hermes-s{i:05}"))).collect();
        let file_changes: Vec<(&str, Option<&[u8]>)> = paths.iter().map(|p| (p.as_str(), Some(&dummy[..]))).collect();
        let commit_sha = cs.external_commit(shard, "main", &file_changes, "seed sessions");
        let sha = fragment_core::blob::sha256_hex(dummy);
        let entries: BTreeMap<String, Entry> = (0..count)
            .map(|i| {
                let key = format!("hermes-s{i:05}");
                let entry = Entry {
                    key: key.clone(),
                    id: format!("s{i:05}"),
                    origin: "hermes".into(),
                    reader: 20,
                    kind: Kind::Chat,
                    title: format!("Seed {i}"),
                    agent: None,
                    source: None,
                    with: None,
                    started_at: Some("2026-01-01T00:00:00.000Z".into()),
                    ended_at: Some("2026-01-01T00:00:00.000Z".into()),
                    messages: 1,
                    preview: String::new(),
                    sha256: sha.clone(),
                    bytes: dummy.len() as u64,
                    media: media_per_entry,
                    last_seq: None,
                    commit: Some(commit_sha.clone()),
                };
                (key, entry)
            })
            .collect();
        let idx_bytes = Index::of(Kind::Chat, &entries).file();
        cs.external_commit(shard, "main", &[(session::index_path(&Kind::Chat).as_str(), Some(&idx_bytes))], "seed index");
        cs.search_index(shard, |ix| {
            for p in &paths {
                ix.sources.insert(
                    p.clone(),
                    fragment_fakes::search::Held {
                        revision: sha.clone(),
                        title: None,
                        at: None,
                        fields: BTreeMap::new(),
                        sections: Vec::new(),
                    },
                );
            }
        });
    }

    fn seed_indexed_sessions_preserving(cs: &FakeCs, shard: &str, count: usize, media_per_entry: u64) {
        let idx_path = session::index_path(&Kind::Chat);
        let mut entries: BTreeMap<String, Entry> = cs
            .file_at(shard, "main", &idx_path)
            .and_then(|b| serde_json::from_slice::<Index>(&b).ok())
            .map(|ix| ix.sessions.into_iter().map(|e| (e.key.clone(), e)).collect())
            .unwrap_or_default();
        let dummy = b"{}";
        let paths: Vec<String> = (0..count).map(|i| session::session_path(&format!("hermes-pad-{i:05}"))).collect();
        let file_changes: Vec<(&str, Option<&[u8]>)> = paths.iter().map(|p| (p.as_str(), Some(&dummy[..]))).collect();
        let commit_sha = cs.external_commit(shard, "main", &file_changes, "seed padding sessions");
        let sha = fragment_core::blob::sha256_hex(dummy);
        for i in 0..count {
            let key = format!("hermes-pad-{i:05}");
            entries.insert(
                key.clone(),
                Entry {
                    key,
                    id: format!("pad-{i:05}"),
                    origin: "hermes".into(),
                    reader: 20,
                    kind: Kind::Chat,
                    title: format!("Pad {i}"),
                    agent: None,
                    source: None,
                    with: None,
                    started_at: Some("2026-01-01T00:00:00.000Z".into()),
                    ended_at: Some("2026-01-01T00:00:00.000Z".into()),
                    messages: 1,
                    preview: String::new(),
                    sha256: sha.clone(),
                    bytes: dummy.len() as u64,
                    media: media_per_entry,
                    last_seq: None,
                    commit: Some(commit_sha.clone()),
                },
            );
        }
        let idx_bytes = Index::of(Kind::Chat, &entries).file();
        cs.external_commit(shard, "main", &[(idx_path.as_str(), Some(&idx_bytes))], "seed padding index");
        cs.search_index(shard, |ix| {
            for p in &paths {
                ix.sources.insert(
                    p.clone(),
                    fragment_fakes::search::Held {
                        revision: sha.clone(),
                        title: None,
                        at: None,
                        fields: BTreeMap::new(),
                        sections: Vec::new(),
                    },
                );
            }
        });
    }

    /// Blocker 2: an archive holding `SESSIONS_MAX` (18,000) one-chunk
    /// conversations is below the 25,000-chunk split threshold, so roll-up
    /// must still account for `SESSIONS_MAX` and create a fresh shard cleanly.
    #[test]
    fn rollup_creates_new_shard_when_existing_is_at_sessions_max() {
        let host = MockHost::start();
        let shard1 = "sessions--a1b2";
        host.add_archive(shard1, "Session Archive", session::SESSIONS_MAX as u64);
        seed_indexed_sessions(&host.cs, shard1, session::SESSIONS_MAX, 0);

        let chat = "next--e5f6";
        host.set_chat(
            chat,
            "Next chat",
            1_700_000_000_000,
            vec![chat_rec(1, 1_700_000_000_000, "person", "Hello from chat 18001")],
        );

        let res = run(&host.client(), 0, vec![chat.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, false).expect("rollup creates new shard");
        assert!(res.made, "must create a new shard when shard1 is at SESSIONS_MAX");
        assert_eq!(res.added, 1);
        assert!(res.problems.is_empty(), "{:?}", res.problems);
        assert_ne!(res.archive, shard1);
        assert_eq!(res.shards.len(), 2);
        let new_key = session::key(chat_rollup::ORIGIN, chat).unwrap();
        assert!(host.cs.file_at(shard1, "main", &session::session_path(&new_key)).is_none(), "must not write onto full shard1");
        assert!(host.cs.file_at(&res.archive, "main", &session::session_path(&new_key)).is_some(), "must write onto newly created shard2");
    }

    /// Blocker 2: planned sessions in the same roll-up batch count toward the
    /// shard's `SESSIONS_MAX` limit, splitting mid-batch onto a new shard.
    #[test]
    fn rollup_splits_mid_batch_when_planned_sessions_reach_sessions_max() {
        let host = MockHost::start();
        let shard1 = "sessions--a1b2";
        host.add_archive(shard1, "Session Archive", (session::SESSIONS_MAX - 1) as u64);
        seed_indexed_sessions(&host.cs, shard1, session::SESSIONS_MAX - 1, 0);

        let chat_a = "batch-a--1111";
        let chat_b = "batch-b--2222";
        host.set_chat(chat_a, "Batch A", 1_700_000_000_000, vec![chat_rec(1, 1_700_000_000_000, "person", "Fits on shard1")]);
        host.set_chat(chat_b, "Batch B", 1_700_000_010_000, vec![chat_rec(1, 1_700_000_010_000, "person", "Spills to shard2")]);

        let res = run(&host.client(), 0, vec![chat_a.into(), chat_b.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, false).expect("mid-batch split succeeds");
        assert!(res.made, "must create shard2 for the second chat");
        assert_eq!(res.added, 2);
        assert!(res.problems.is_empty(), "{:?}", res.problems);
        assert_eq!(res.shards.len(), 2);

        let shard2 = res.shards.iter().find(|s| s.name != shard1).expect("shard2 exists").name.as_str();
        let key_a = session::key(chat_rollup::ORIGIN, chat_a).unwrap();
        let key_b = session::key(chat_rollup::ORIGIN, chat_b).unwrap();
        assert!(host.cs.file_at(shard1, "main", &session::session_path(&key_a)).is_some(), "chat A fills the last slot on shard1");
        assert!(host.cs.file_at(shard2, "main", &session::session_path(&key_b)).is_some(), "chat B routes to new shard2");
    }

    /// Blocker 2: an archive near `ARCHIVE_MAX_BYTES` (even with 1 chunk and
    /// 1 session) creates a new shard instead of failing `session::merge`.
    #[test]
    fn rollup_creates_new_shard_when_byte_limit_would_be_exceeded() {
        let host = MockHost::start();
        let shard1 = "sessions--a1b2";
        host.add_archive(shard1, "Session Archive", 1);
        seed_indexed_sessions(&host.cs, shard1, 1, session::ARCHIVE_MAX_BYTES - 100);

        let chat = "bytes--3333";
        host.set_chat(
            chat,
            "Byte overflow test",
            1_700_000_000_000,
            vec![chat_rec(1, 1_700_000_000_000, "person", "This session JSON is well over 100 bytes")],
        );

        let res = run(&host.client(), 0, vec![chat.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, false).expect("rollup creates new shard on byte cap");
        assert!(res.made, "must create shard2 when adding session would exceed ARCHIVE_MAX_BYTES");
        assert_eq!(res.added, 1);
        assert!(res.problems.is_empty(), "{:?}", res.problems);
        assert_ne!(res.archive, shard1);
        let key = session::key(chat_rollup::ORIGIN, chat).unwrap();
        assert!(host.cs.file_at(&res.archive, "main", &session::session_path(&key)).is_some());
    }

    /// Two overlapping roll-ups (a person and their agent acting `for=<owner>`)
    /// that BOTH finish inspection with 0 existing shards before EITHER calls
    /// `create_shard` must serialize through `ifOwnedOfKind` and converge on
    /// exactly one destination shard holding the conversation.
    #[test]
    fn concurrent_rollup_first_shard_converges_to_one_shard() {
        let host = MockHost::start();
        host.state.lock().unwrap().create_delay_ms = 40;
        let chat = "race-first--1111";
        host.set_chat(
            chat,
            "Concurrent first shard chat",
            1_700_000_000_000,
            vec![
                chat_rec(1, 1_700_000_000_000, "person", "Did we ship the race fix?"),
                chat_rec(2, 1_700_000_010_000, "agent", "Yes, single destination shard."),
            ],
        );

        let barrier = Arc::new(Barrier::new(2));
        let b1 = Arc::clone(&barrier);
        let b2 = Arc::clone(&barrier);
        let person = host.client();
        let agent = host.agent_client();

        let (r_person, r_agent) = std::thread::scope(|s| {
            let t1 = s.spawn(move || {
                let mut waited = false;
                run_with_hook(&person, 0, vec![chat.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, false, &mut || {
                    if !waited {
                        waited = true;
                        b1.wait();
                    }
                })
            });
            let t2 = s.spawn(move || {
                let mut waited = false;
                run_with_hook(&agent, 0, vec![chat.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, false, &mut || {
                    if !waited {
                        waited = true;
                        b2.wait();
                    }
                })
            });
            (t1.join().expect("person thread"), t2.join().expect("agent thread"))
        });

        let r_person = r_person.expect("person rollup succeeds");
        let r_agent = r_agent.expect("agent rollup succeeds");
        assert!(r_person.problems.is_empty(), "person problems: {:?}", r_person.problems);
        assert!(r_agent.problems.is_empty(), "agent problems: {:?}", r_agent.problems);
        assert_ne!(r_person.made, r_agent.made, "exactly one run should create the shard (person={}, agent={})", r_person.made, r_agent.made);
        assert_eq!(r_person.added + r_agent.added, 1, "conversation must be added exactly once across both runs");

        let shards = host.owned_session_shards();
        assert_eq!(shards.len(), 1, "must create exactly one shard, got {:?}", shards);
        let key = session::key(chat_rollup::ORIGIN, chat).unwrap();
        let path = session::session_path(&key);
        let holders: Vec<&String> = shards.iter().filter(|sh| host.cs.file_at(sh, "main", &path).is_some()).collect();
        assert_eq!(holders.len(), 1, "exactly one shard must hold the conversation, got {:?}", holders);
    }

    /// Two overlapping roll-ups that BOTH finish inspection when the existing
    /// shard is full (at `split_at`) before EITHER creates the replacement
    /// shard must converge on exactly one new shard holding the conversation.
    #[test]
    fn concurrent_rollup_full_shard_converges_to_one_new_shard() {
        let host = MockHost::start();
        host.state.lock().unwrap().create_delay_ms = 40;
        let shard1 = "sessions--a1b2";
        host.add_archive(shard1, "Session Archive", chat_rollup::CHUNKS_SPLIT_DEFAULT);
        seed_indexed_sessions(&host.cs, shard1, 2, 0);

        let chat = "race-split--2222";
        host.set_chat(
            chat,
            "Concurrent split shard chat",
            1_700_000_000_000,
            vec![
                chat_rec(1, 1_700_000_000_000, "person", "Shard one is full."),
                chat_rec(2, 1_700_000_010_000, "agent", "Spilling cleanly into one shard two."),
            ],
        );

        let barrier = Arc::new(Barrier::new(2));
        let b1 = Arc::clone(&barrier);
        let b2 = Arc::clone(&barrier);
        let person = host.client();
        let agent = host.agent_client();

        let (r_person, r_agent) = std::thread::scope(|s| {
            let t1 = s.spawn(move || {
                let mut waited = false;
                run_with_hook(&person, 0, vec![chat.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, false, &mut || {
                    if !waited {
                        waited = true;
                        b1.wait();
                    }
                })
            });
            let t2 = s.spawn(move || {
                let mut waited = false;
                run_with_hook(&agent, 0, vec![chat.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, false, &mut || {
                    if !waited {
                        waited = true;
                        b2.wait();
                    }
                })
            });
            (t1.join().expect("person thread"), t2.join().expect("agent thread"))
        });

        let r_person = r_person.expect("person rollup succeeds");
        let r_agent = r_agent.expect("agent rollup succeeds");
        assert!(r_person.problems.is_empty(), "person problems: {:?}", r_person.problems);
        assert!(r_agent.problems.is_empty(), "agent problems: {:?}", r_agent.problems);
        assert_ne!(r_person.made, r_agent.made, "exactly one run should create shard2 (person={}, agent={})", r_person.made, r_agent.made);
        assert_eq!(r_person.added + r_agent.added, 1, "conversation must be added exactly once across both runs");

        let shards = host.owned_session_shards();
        assert_eq!(shards.len(), 2, "must have shard1 plus exactly one new shard2, got {:?}", shards);
        let key = session::key(chat_rollup::ORIGIN, chat).unwrap();
        let path = session::session_path(&key);
        let holders: Vec<&String> = shards.iter().filter(|sh| host.cs.file_at(sh, "main", &path).is_some()).collect();
        assert_eq!(holders.len(), 1, "exactly one shard must hold the conversation, got {:?}", holders);
        assert_ne!(holders[0], shard1, "conversation must live on the single new shard, not full shard1");
    }

    /// An agent acting `for=<owner>` sees `archived: false` on every row of
    /// `GET /api/fragments?for=<owner>`. Placement must check eligibility
    /// authoritatively via `?archived=false` so:
    /// 1. A NEW chat never lands in an owner-archived shard even when it has room.
    /// 2. An UPDATE to a chat already stored in that archived shard still updates
    ///    it in place (preserving pruned prefix messages) with zero duplication.
    #[test]
    fn agent_rollup_skips_owner_archived_shard_for_new_chat_and_updates_existing_in_place() {
        let host = MockHost::start();
        let archived_shard = "sessions--a1b2";
        // Owner archived their only shard, even though it only has 1 chunk of room used.
        host.add_archive_with_archived(archived_shard, "Session Archive", 1, true);

        let existing_chat = "stored--4444";
        let prior_records = vec![
            ChatRecord { seq: 1, at: 1_700_000_000_000, principal: OWNER.into(), author: Some("person".into()), body: json!({ "text": "Pruned opening turn" }) },
            ChatRecord { seq: 2, at: 1_700_000_010_000, principal: AGENT.into(), author: Some("agent".into()), body: json!({ "text": "Initial archived answer" }) },
        ];
        let prior = chat_rollup::chat_to_session(existing_chat, Some("Stored chat"), &prior_records, &BTreeMap::new()).unwrap();
        let (prior_entry, prior_bytes) = prior.filed().unwrap();
        let existing_path = session::session_path(&prior_entry.key);
        let commit_sha = host.cs.external_commit(archived_shard, "main", &[(existing_path.as_str(), Some(&prior_bytes))], "seed stored chat");
        let mut idx_entries = BTreeMap::new();
        idx_entries.insert(prior_entry.key.clone(), Entry { commit: Some(commit_sha), ..prior_entry.clone() });
        let idx_bytes = Index::of(Kind::Chat, &idx_entries).file();
        host.cs.external_commit(archived_shard, "main", &[(session::index_path(&Kind::Chat).as_str(), Some(&idx_bytes))], "seed index");

        // 1) Agent rolls up a brand-new chat while the only existing shard is archived.
        let new_chat = "brandnew--5555";
        host.set_chat(
            new_chat,
            "Brand new chat",
            1_700_000_020_000,
            vec![chat_rec(1, 1_700_000_020_000, "person", "Do not place me in an archived shard")],
        );
        let r_new = run(&host.agent_client(), 0, vec![new_chat.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, false).expect("agent rollup for new chat succeeds");
        assert!(r_new.made, "agent must create a fresh active shard instead of writing into archived shard");
        assert_eq!(r_new.added, 1);
        assert!(r_new.problems.is_empty(), "{:?}", r_new.problems);
        assert_ne!(r_new.archive, archived_shard);
        let new_key = session::key(chat_rollup::ORIGIN, new_chat).unwrap();
        let new_path = session::session_path(&new_key);
        assert!(host.cs.file_at(archived_shard, "main", &new_path).is_none(), "archived shard must not receive new chat");
        assert!(host.cs.file_at(&r_new.archive, "main", &new_path).is_some(), "new active shard must hold new chat");

        // 2) Agent rolls up an update to the chat ALREADY stored in the archived shard
        //    (with seq 1 pruned from live channel and seq 3 added).
        host.set_chat(
            existing_chat,
            "Stored chat",
            1_700_000_030_000,
            vec![
                chat_rec(2, 1_700_000_010_000, "agent", "Initial archived answer"),
                chat_rec(3, 1_700_000_030_000, "person", "Follow-up after shard was archived"),
            ],
        );
        let r_upd = run(&host.agent_client(), 0, vec![existing_chat.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, false).expect("agent rollup for existing chat succeeds");
        assert!(!r_upd.made, "updating existing chat in archived shard must not create a new shard");
        assert_eq!((r_upd.added, r_upd.updated), (0, 1));
        assert_eq!(r_upd.archive, archived_shard);
        assert!(r_upd.problems.is_empty(), "{:?}", r_upd.problems);
        assert!(host.cs.file_at(&r_new.archive, "main", &existing_path).is_none(), "existing chat must not be duplicated into shard2");

        let merged_bytes = host.cs.file_at(archived_shard, "main", &existing_path).expect("updated session on archived shard");
        let merged: Session = serde_json::from_slice(&merged_bytes).unwrap();
        assert_eq!(
            merged.messages.iter().filter_map(|m| m.text.as_deref()).collect::<Vec<_>>(),
            vec!["Pruned opening turn", "Initial archived answer", "Follow-up after shard was archived"],
            "in-place update on archived shard must preserve pruned prefix"
        );
    }

    /// A single agent roll-up run containing BOTH an update to a chat stored
    /// in an archived shard AND a brand-new chat routes the update in place
    /// and creates a fresh active shard for the new chat.
    #[test]
    fn agent_rollup_combined_batch_routes_update_to_archived_shard_and_new_chat_to_new_shard() {
        let host = MockHost::start();
        let archived_shard = "sessions--a1b2";
        host.add_archive_with_archived(archived_shard, "Session Archive", 1, true);

        let existing_chat = "combo-old--6666";
        let prior_records = vec![
            ChatRecord { seq: 1, at: 1_700_000_000_000, principal: OWNER.into(), author: Some("person".into()), body: json!({ "text": "Old turn 1" }) },
        ];
        let prior = chat_rollup::chat_to_session(existing_chat, Some("Combo old"), &prior_records, &BTreeMap::new()).unwrap();
        let (prior_entry, prior_bytes) = prior.filed().unwrap();
        let existing_path = session::session_path(&prior_entry.key);
        host.cs.external_commit(archived_shard, "main", &[(existing_path.as_str(), Some(&prior_bytes))], "seed combo old");

        host.set_chat(
            existing_chat,
            "Combo old",
            1_700_000_010_000,
            vec![
                chat_rec(1, 1_700_000_000_000, "person", "Old turn 1"),
                chat_rec(2, 1_700_000_010_000, "agent", "Old turn 2"),
            ],
        );
        let new_chat = "combo-new--7777";
        host.set_chat(
            new_chat,
            "Combo new",
            1_700_000_020_000,
            vec![chat_rec(1, 1_700_000_020_000, "person", "Fresh chat in combined batch")],
        );

        let res = run(&host.agent_client(), 0, vec![existing_chat.into(), new_chat.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, false).expect("combined agent rollup succeeds");
        assert!(res.made);
        assert_eq!((res.added, res.updated), (1, 1));
        assert!(res.problems.is_empty(), "{:?}", res.problems);
        let shards = host.owned_session_shards();
        assert_eq!(shards.len(), 2);
        let new_shard = shards.iter().find(|s| s.as_str() != archived_shard).expect("new active shard");
        let new_key = session::key(chat_rollup::ORIGIN, new_chat).unwrap();
        let new_path = session::session_path(&new_key);

        assert!(host.cs.file_at(archived_shard, "main", &existing_path).is_some());
        assert!(host.cs.file_at(new_shard, "main", &existing_path).is_none());
        assert!(host.cs.file_at(archived_shard, "main", &new_path).is_none());
        assert!(host.cs.file_at(new_shard, "main", &new_path).is_some());
    }

    /// Blocker 1 regression (Alex's exact mixed-batch repro):
    /// With room for 1 more chat in `shard1` (`SESSIONS_MAX - 1`), Run 1 covering
    /// `[A, B]` plans `A -> shard1` and `B -> new shard2`. Right before Run 1's
    /// placement commit, Run 2 covering `[B]` writes `B` into `shard1`.
    /// Both runs must succeed and agree on ONE destination per chat:
    /// exactly 1 shard holds B (`shard1`) and exactly 1 shard holds A (`shard2`).
    #[test]
    fn concurrent_rollup_mixed_batch_vs_existing_shard_converges_without_duplicates() {
        let host = MockHost::start();
        let shard1 = "sessions--a1b2";
        host.add_archive(shard1, "Session Archive", (session::SESSIONS_MAX - 1) as u64);
        seed_indexed_sessions(&host.cs, shard1, session::SESSIONS_MAX - 1, 0);

        let chat_a = "mix-a--1111";
        let chat_b = "mix-b--2222";
        host.set_chat(chat_a, "Mix A", 1_700_000_000_000, vec![chat_rec(1, 1_700_000_000_000, "person", "Chat A body")]);
        host.set_chat(chat_b, "Mix B", 1_700_000_010_000, vec![chat_rec(1, 1_700_000_010_000, "person", "Chat B body")]);

        let run1_client = host.client();
        let run2_client = host.agent_client();
        let mut ran_run2 = false;
        let mut r2_result: Option<RolledUp> = None;

        let r1 = run_with_hook(
            &run1_client,
            0,
            vec![chat_a.into(), chat_b.into()],
            chat_rollup::CHUNKS_SPLIT_DEFAULT,
            false,
            &mut || {
                if !ran_run2 {
                    ran_run2 = true;
                    let r2 = run(&run2_client, 0, vec![chat_b.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, false)
                        .expect("overlapping single-chat run succeeds");
                    r2_result = Some(r2);
                }
            },
        )
        .expect("mixed-batch run succeeds after placement conflict retry");

        let r2 = r2_result.expect("run2 executed inside hook");
        assert!(ran_run2);
        assert!(r1.problems.is_empty(), "r1 problems: {:?}", r1.problems);
        assert!(r2.problems.is_empty(), "r2 problems: {:?}", r2.problems);
        assert!(!r2.made, "run2 writes B into existing shard1");
        assert!(r1.made, "run1 creates shard2 for A after reloading");

        let shards = host.owned_session_shards();
        assert_eq!(shards.len(), 2, "must have shard1 + exactly one shard2, got {:?}", shards);
        let shard2 = shards.iter().find(|s| s.as_str() != shard1).expect("shard2 exists");

        let path_a = session::session_path(&session::key(chat_rollup::ORIGIN, chat_a).unwrap());
        let path_b = session::session_path(&session::key(chat_rollup::ORIGIN, chat_b).unwrap());
        let holders_a: Vec<&String> = shards.iter().filter(|sh| host.cs.file_at(sh, "main", &path_a).is_some()).collect();
        let holders_b: Vec<&String> = shards.iter().filter(|sh| host.cs.file_at(sh, "main", &path_b).is_some()).collect();
        assert_eq!(holders_a, vec![shard2], "exactly one shard (shard2) must hold A, got {:?}", holders_a);
        assert_eq!(holders_b, vec![&shard1.to_string()], "exactly one shard (shard1) must hold B, got {:?}", holders_b);
    }

    /// Blocker 1 reverse mixed-batch race:
    /// Run 2 (`[B]`) inspects `shard1` (room for 1 chat) and plans `B -> shard1`,
    /// pausing right before placement commit. Meanwhile Run 1 (`[A, B]`) commits
    /// `A -> shard1` and `B -> new shard2` and writes both. When Run 2 resumes,
    /// its placement commit conflicts and retries, discovering `B` already on
    /// `shard2` instead of writing a duplicate `B` onto `shard1`.
    #[test]
    fn concurrent_rollup_existing_writer_vs_mixed_batch_converges_without_duplicates() {
        let host = MockHost::start();
        let shard1 = "sessions--a1b2";
        host.add_archive(shard1, "Session Archive", (session::SESSIONS_MAX - 1) as u64);
        seed_indexed_sessions(&host.cs, shard1, session::SESSIONS_MAX - 1, 0);

        let chat_a = "rev-a--1111";
        let chat_b = "rev-b--2222";
        host.set_chat(chat_a, "Rev A", 1_700_000_000_000, vec![chat_rec(1, 1_700_000_000_000, "person", "Reverse A")]);
        host.set_chat(chat_b, "Rev B", 1_700_000_010_000, vec![chat_rec(1, 1_700_000_010_000, "person", "Reverse B")]);

        let run1_client = host.client();
        let run2_client = host.agent_client();
        let mut ran_run1 = false;
        let mut r1_result: Option<RolledUp> = None;

        let r2 = run_with_hook(
            &run2_client,
            0,
            vec![chat_b.into()],
            chat_rollup::CHUNKS_SPLIT_DEFAULT,
            false,
            &mut || {
                if !ran_run1 {
                    ran_run1 = true;
                    let r1 = run(&run1_client, 0, vec![chat_a.into(), chat_b.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, false)
                        .expect("mixed-batch run succeeds");
                    r1_result = Some(r1);
                }
            },
        )
        .expect("single-chat run succeeds after conflict retry");

        let r1 = r1_result.expect("run1 executed inside hook");
        assert!(r1.problems.is_empty(), "r1 problems: {:?}", r1.problems);
        assert!(r2.problems.is_empty(), "r2 problems: {:?}", r2.problems);
        assert!(r1.made);
        assert!(!r2.made);

        let shards = host.owned_session_shards();
        assert_eq!(shards.len(), 2, "must have shard1 + exactly one shard2, got {:?}", shards);
        let shard2 = shards.iter().find(|s| s.as_str() != shard1).expect("shard2 exists");

        let path_a = session::session_path(&session::key(chat_rollup::ORIGIN, chat_a).unwrap());
        let path_b = session::session_path(&session::key(chat_rollup::ORIGIN, chat_b).unwrap());
        let holders_a: Vec<&String> = shards.iter().filter(|sh| host.cs.file_at(sh, "main", &path_a).is_some()).collect();
        let holders_b: Vec<&String> = shards.iter().filter(|sh| host.cs.file_at(sh, "main", &path_b).is_some()).collect();
        assert_eq!(holders_a, vec![&shard1.to_string()], "exactly one shard (shard1) must hold A, got {:?}", holders_a);
        assert_eq!(holders_b, vec![shard2], "exactly one shard (shard2) must hold B, got {:?}", holders_b);
    }

    /// Mid-write overlap: Run 2 commits placement `B -> shard1` (`SESSIONS_MAX - 1`),
    /// then PAUSES BEFORE writing `B` to `CodeStorage`. While `B` is still only a
    /// pending placement (not yet in git), Run 1 (`[A, B]`) inspects, honors the
    /// pending placement (`B -> shard1`) and its reserved session slot (`shard1` full),
    /// routes `A -> new shard2`, and both runs complete with zero duplicates.
    #[test]
    fn concurrent_rollup_mid_write_pending_placement_prevents_duplication() {
        let host = MockHost::start();
        let shard1 = "sessions--a1b2";
        host.add_archive(shard1, "Session Archive", (session::SESSIONS_MAX - 1) as u64);
        seed_indexed_sessions(&host.cs, shard1, session::SESSIONS_MAX - 1, 0);

        let chat_a = "mid-a--1111";
        let chat_b = "mid-b--2222";
        host.set_chat(chat_a, "Mid A", 1_700_000_000_000, vec![chat_rec(1, 1_700_000_000_000, "person", "Mid write A")]);
        host.set_chat(chat_b, "Mid B", 1_700_000_010_000, vec![chat_rec(1, 1_700_000_010_000, "person", "Mid write B")]);

        let run1_client = host.client();
        let run2_client = host.agent_client();
        let mut ran_run1 = false;
        let mut r1_result: Option<RolledUp> = None;

        // Run 2 commits placement `B -> shard1`, then before Run 2 writes `B`
        // to CodeStorage, Run 1 runs end-to-end covering `[A, B]`.
        let r2 = run_with_hooks(
            &run2_client,
            0,
            vec![chat_b.into()],
            chat_rollup::CHUNKS_SPLIT_DEFAULT,
            false,
            &mut || {},
            &mut || {
                if !ran_run1 {
                    ran_run1 = true;
                    let r1 = run(&run1_client, 0, vec![chat_a.into(), chat_b.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, false)
                        .expect("overlapping mixed-batch run succeeds while B write is in flight");
                    r1_result = Some(r1);
                }
            },
        )
        .expect("paused single-chat run finishes cleanly via CodeStorage CAS");

        let r1 = r1_result.expect("run1 executed while run2 write was pending");
        assert!(r1.problems.is_empty(), "r1 problems: {:?}", r1.problems);
        assert!(r2.problems.is_empty(), "r2 problems: {:?}", r2.problems);

        let shards = host.owned_session_shards();
        assert_eq!(shards.len(), 2, "must have shard1 + exactly one shard2, got {:?}", shards);
        let shard2 = shards.iter().find(|s| s.as_str() != shard1).expect("shard2 exists");

        let path_a = session::session_path(&session::key(chat_rollup::ORIGIN, chat_a).unwrap());
        let path_b = session::session_path(&session::key(chat_rollup::ORIGIN, chat_b).unwrap());
        let holders_a: Vec<&String> = shards.iter().filter(|sh| host.cs.file_at(sh, "main", &path_a).is_some()).collect();
        let holders_b: Vec<&String> = shards.iter().filter(|sh| host.cs.file_at(sh, "main", &path_b).is_some()).collect();
        assert_eq!(holders_a, vec![shard2], "exactly one shard (shard2) must hold A, got {:?}", holders_a);
        assert_eq!(holders_b, vec![&shard1.to_string()], "exactly one shard (shard1) must hold B, got {:?}", holders_b);
    }

    /// Blocker 2 regression: archiving unrelated fragments (chats, brains) must
    /// remain completely invisible to an agent acting `for=<owner>` across both
    /// `GET /api/fragments` and `GET /api/sessions/placement` (even `version`
    /// stays unchanged).
    #[test]
    fn archiving_unrelated_fragments_remains_invisible_to_agent() {
        let host = MockHost::start();
        let shard1 = "sessions--a1b2";
        let chat = "private-chat--8888";
        let brain = "notes-brain--9999";
        host.add_archive(shard1, "Session Archive", 1);
        host.set_chat(chat, "Private chat", 1_700_000_000_000, vec![chat_rec(1, 1_700_000_000_000, "person", "Secret")]);
        host.add_brain_with_archived(brain, "My Brain", false);

        let agent = host.agent_client();
        let frags_before: Value = agent.call_as(agent.get("/api/fragments").unwrap()).unwrap();
        let place_before: SessionPlacementState = agent.call_as(agent.get("/api/sessions/placement").unwrap()).unwrap();

        // Owner archives both the unrelated chat and the unrelated brain.
        host.set_archived(chat, true);
        host.set_archived(brain, true);

        let frags_after: Value = agent.call_as(agent.get("/api/fragments").unwrap()).unwrap();
        let place_after: SessionPlacementState = agent.call_as(agent.get("/api/sessions/placement").unwrap()).unwrap();

        assert_eq!(frags_before, frags_after, "agent's GET /api/fragments must not change when owner archives unrelated fragments");
        assert_eq!(place_before, place_after, "agent's GET /api/sessions/placement must not change when owner archives unrelated fragments");
        assert_eq!(place_after.shards.len(), 1);
        assert_eq!(place_after.shards[0].name, shard1);
        assert!(place_after.shards[0].active);
    }

    /// Review Blocker 1 regression (mid-write byte ceiling overlap):
    /// `shard1` has enough remaining capacity below `ARCHIVE_MAX_BYTES` for
    /// EITHER `chat_a` OR `chat_b` individually, NOT both together.
    /// Run 2 commits placement `B -> shard1` (reserving its byte/chunk/file
    /// budget) and pauses BEFORE writing `B` to `CodeStorage`. While `B` is
    /// still unmaterialized, Run 1 (`[A, B]`) runs end-to-end: it accounts for
    /// `B`'s reserved bytes on `shard1`, routes `A -> new shard2` instead of
    /// over-committing `shard1`, keeps `B -> shard1`, and writes both. Then
    /// Run 2 finishes cleanly. Both chats must be archived exactly once with
    /// zero skips, zero problems, and zero cross-shard duplicates.
    #[test]
    fn concurrent_rollup_mid_write_pending_bytes_prevents_byte_ceiling_skip() {
        let host = MockHost::start();
        let shard1 = "sessions--a1b2";
        host.add_archive(shard1, "Session Archive", 1);

        let chat_a = "bytes-mid-a--1111";
        let chat_b = "bytes-mid-b--2222";
        let payload_a = "A".repeat(4_000);
        let payload_b = "B".repeat(4_000);
        let rec_a = vec![chat_rec(1, 1_700_000_000_000, "person", &payload_a)];
        let rec_b = vec![chat_rec(1, 1_700_000_010_000, "person", &payload_b)];
        host.set_chat(chat_a, "Bytes Mid A", 1_700_000_000_000, rec_a);
        host.set_chat(chat_b, "Bytes Mid B", 1_700_000_010_000, rec_b);

        // Compute exact serialized byte size of chat_a and chat_b so shard1
        // has room for either individually (~6 KiB free), never both (~9 KiB).
        let sess_a = chat_rollup::chat_to_session(
            chat_a,
            Some("Bytes Mid A"),
            &[ChatRecord { seq: 1, at: 1_700_000_000_000, principal: OWNER.into(), author: Some("person".into()), body: json!({ "text": payload_a }) }],
            &BTreeMap::new(),
        )
        .unwrap();
        let sess_b = chat_rollup::chat_to_session(
            chat_b,
            Some("Bytes Mid B"),
            &[ChatRecord { seq: 1, at: 1_700_000_010_000, principal: OWNER.into(), author: Some("person".into()), body: json!({ "text": payload_b }) }],
            &BTreeMap::new(),
        )
        .unwrap();
        let bytes_a = sess_a.filed().unwrap().0.bytes;
        let bytes_b = sess_b.filed().unwrap().0.bytes;
        let room = bytes_a.max(bytes_b) + 1_000;
        assert!(room < bytes_a + bytes_b, "room ({room}) must fit one chat ({bytes_a}/{bytes_b}), not both");
        // Seed 1 existing session whose `bytes + media` leaves exactly `room` bytes free.
        let dummy_len = b"{}".len() as u64;
        seed_indexed_sessions(&host.cs, shard1, 1, session::ARCHIVE_MAX_BYTES - room - dummy_len);

        let run1_client = host.client();
        let run2_client = host.agent_client();
        let mut ran_run1 = false;
        let mut r1_result: Option<RolledUp> = None;

        let r2 = run_with_hooks(
            &run2_client,
            0,
            vec![chat_b.into()],
            chat_rollup::CHUNKS_SPLIT_DEFAULT,
            false,
            &mut || {},
            &mut || {
                if !ran_run1 {
                    ran_run1 = true;
                    let r1 = run(&run1_client, 0, vec![chat_a.into(), chat_b.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, false)
                        .expect("overlapping run succeeds while B write is pending");
                    r1_result = Some(r1);
                }
            },
        )
        .expect("paused run finishes cleanly via CAS");

        let r1 = r1_result.expect("run1 executed while run2 write was pending");
        assert!(r1.problems.is_empty(), "r1 problems: {:?}", r1.problems);
        assert!(r2.problems.is_empty(), "r2 problems: {:?}", r2.problems);
        assert!(r1.made, "run1 must create shard2 for chat A because B's pending bytes fill shard1");
        assert!(!r2.made);

        let shards = host.owned_session_shards();
        assert_eq!(shards.len(), 2, "must have shard1 + exactly one shard2, got {:?}", shards);
        let shard2 = shards.iter().find(|s| s.as_str() != shard1).expect("shard2 exists");

        let path_a = session::session_path(&session::key(chat_rollup::ORIGIN, chat_a).unwrap());
        let path_b = session::session_path(&session::key(chat_rollup::ORIGIN, chat_b).unwrap());
        let holders_a: Vec<&String> = shards.iter().filter(|sh| host.cs.file_at(sh, "main", &path_a).is_some()).collect();
        let holders_b: Vec<&String> = shards.iter().filter(|sh| host.cs.file_at(sh, "main", &path_b).is_some()).collect();
        assert_eq!(holders_a, vec![shard2], "chat A must live once on shard2, got {:?}", holders_a);
        assert_eq!(holders_b, vec![&shard1.to_string()], "chat B must live once on shard1, got {:?}", holders_b);
        assert!(host.state.lock().unwrap().placements.is_empty(), "all pending placements must be confirmed and cleared");
    }

    /// Review Blocker 1 (belt + suspenders): if an unmaterialized pending
    /// placement is pinned to a shard that later fills past `ARCHIVE_MAX_BYTES`
    /// (e.g. an external write or legacy zero-byte reservation), retry safely
    /// moves the unwritten reservation via `replace_from` onto a fresh shard
    /// instead of skipping the conversation forever.
    #[test]
    fn unmaterialized_pending_placement_moves_safely_when_pinned_shard_exceeds_byte_limit() {
        let host = MockHost::start();
        let shard1 = "sessions--a1b2";
        host.add_archive(shard1, "Session Archive", 1);
        seed_indexed_sessions(&host.cs, shard1, 1, session::ARCHIVE_MAX_BYTES - 100);

        let chat = "stuck-pending--3333";
        host.set_chat(
            chat,
            "Stuck pending chat",
            1_700_000_000_000,
            vec![chat_rec(1, 1_700_000_000_000, "person", "Well over 100 bytes so it cannot fit on full shard1")],
        );
        let key = session::key(chat_rollup::ORIGIN, chat).unwrap();
        // Inject an unmaterialized pending placement pinning `chat` to full `shard1`.
        host.state.lock().unwrap().placements.insert(
            key.clone(),
            PendingSessionPlacement { shard: shard1.into(), bytes: 0, chunks: 0, files: 0 },
        );

        let res = run(&host.client(), 0, vec![chat.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, false)
            .expect("rollup safely moves unmaterialized pending placement to fresh shard");
        assert!(res.made, "must create fresh shard2 for moved reservation");
        assert_eq!(res.added, 1);
        assert!(res.problems.is_empty(), "must not skip chat: {:?}", res.problems);
        assert_ne!(res.archive, shard1);
        let path = session::session_path(&key);
        assert!(host.cs.file_at(shard1, "main", &path).is_none(), "full shard1 must not receive file");
        assert!(host.cs.file_at(&res.archive, "main", &path).is_some(), "fresh shard2 must hold moved chat");
        assert!(host.state.lock().unwrap().placements.is_empty(), "moved placement must be confirmed and cleared");
    }

    /// Review Blocker 2 regression: 17 quiet, nonempty chats with zero existing
    /// archives and `--split-at 1` must create 17 shards cleanly across bounded
    /// placement waves (`<= 16` creates per POST), reloading state between waves,
    /// and land + confirm the 17th chat without server rejection.
    #[test]
    fn rollup_batches_seventeen_shard_creations_across_placement_waves() {
        let host = MockHost::start();
        let mut chat_names = Vec::new();
        for i in 1..=17usize {
            let name = format!("quiet-{i:02}--{:04}", 1000 + i);
            host.set_chat(
                &name,
                &format!("Quiet chat {i}"),
                1_700_000_000_000 + (i as i64) * 1_000,
                vec![chat_rec(1, 1_700_000_000_000 + (i as i64) * 1_000, "person", &format!("Unique message for chat {i}"))],
            );
            chat_names.push(name);
        }

        let res = run(&host.client(), 0, Vec::new(), 1, false).expect("17-shard rollup succeeds across waves");
        assert!(res.made);
        assert_eq!(res.chats_considered, 17);
        assert_eq!(res.chats_converted, 17);
        assert_eq!(res.added, 17);
        assert!(res.problems.is_empty(), "no problems expected: {:?}", res.problems);

        let shards = host.owned_session_shards();
        assert_eq!(shards.len(), 17, "must create all 17 shards, got {}", shards.len());
        let posts = host.state.lock().unwrap().placement_posts.clone();
        assert_eq!(posts, vec![(16, 16), (1, 1)], "must split into 16+1 shard-creation POST waves, got {:?}", posts);
        assert!(host.state.lock().unwrap().placements.is_empty(), "all 17 pending placements must be confirmed");

        // Verify every single chat, including the 17th, landed on exactly one shard.
        for name in &chat_names {
            let path = session::session_path(&session::key(chat_rollup::ORIGIN, name).unwrap());
            let holders: Vec<&String> = shards.iter().filter(|sh| host.cs.file_at(sh, "main", &path).is_some()).collect();
            assert_eq!(holders.len(), 1, "chat {name} must land on exactly one shard, got {:?}", holders);
        }
    }

    /// Review Blocker 2 regression (key batch limit): explicit `--chat` selections
    /// exceeding the per-POST key limit must commit in bounded waves, reloading
    /// placement state between waves, and never send a POST exceeding server caps.
    #[test]
    fn rollup_batches_explicit_chat_keys_across_waves_and_reloads_state() {
        let host = MockHost::start();
        let shard1 = "sessions--a1b2";
        host.add_archive(shard1, "Session Archive", 0);

        let mut chat_names = Vec::new();
        for i in 1..=7usize {
            let name = format!("keywave-{i:02}--{:04}", 2000 + i);
            host.set_chat(
                &name,
                &format!("Key wave {i}"),
                1_700_000_000_000 + (i as i64) * 1_000,
                vec![chat_rec(1, 1_700_000_000_000 + (i as i64) * 1_000, "person", &format!("Key wave body {i}"))],
            );
            chat_names.push(name);
        }

        let mut noop1 = || {};
        let mut noop2 = || {};
        let res = run_with_options(
            &host.client(),
            0,
            chat_names.clone(),
            chat_rollup::CHUNKS_SPLIT_DEFAULT,
            false,
            PlacementLimits { create_max: limits::SESSION_PLACEMENT_CREATE_MAX, batch_max: 3 },
            RollupHooks {
                before_commit: &mut noop1,
                after_commit: &mut noop2,
                max_batch_files: limits::SESSION_COMMIT_FILES_MAX,
                max_batch_bytes: 1024 * 1024,
                before_batch: None,
                before_search_sync: None,
            },
        )
        .expect("wave-batched key rollup succeeds");
        assert!(!res.made);
        assert_eq!(res.chats_considered, 7);
        assert_eq!(res.chats_converted, 7);
        assert_eq!(res.added, 7);
        assert!(res.problems.is_empty(), "{:?}", res.problems);

        let posts = host.state.lock().unwrap().placement_posts.clone();
        assert_eq!(posts, vec![(0, 3), (0, 3), (0, 1)], "must batch keys 3+3+1 across waves, got {:?}", posts);
        assert!(host.state.lock().unwrap().placements.is_empty(), "all pending placements confirmed");
        for name in &chat_names {
            let path = session::session_path(&session::key(chat_rollup::ORIGIN, name).unwrap());
            assert!(host.cs.file_at(shard1, "main", &path).is_some(), "chat {name} must land in {shard1}");
        }
    }

    /// Review Blocker 3 regression: if the owner shares a NEWLY CREATED archive
    /// shard between `POST /api/sessions/placement` and `super::write`, the
    /// live pre-write privacy check must abort before writing so ZERO
    /// conversation files land in the shared shard. A subsequent retry then
    /// safely moves the unwritten pending placement onto a fresh private shard.
    #[test]
    fn newly_created_shard_shared_between_placement_and_write_receives_no_files() {
        let host = MockHost::start();
        let chat = "private-secret--9001";
        host.set_chat(
            chat,
            "Strictly private chat",
            1_700_000_000_000,
            vec![chat_rec(1, 1_700_000_000_000, "person", "Top-secret message that must never land in a shared shard")],
        );

        let key = session::key(chat_rollup::ORIGIN, chat).unwrap();
        let path = session::session_path(&key);
        let mut shared_shard_name = String::new();

        let r1 = run_with_hooks(
            &host.client(),
            0,
            vec![chat.into()],
            chat_rollup::CHUNKS_SPLIT_DEFAULT,
            false,
            &mut || {},
            &mut || {
                // Simulate the owner sharing the brand-new shard right after
                // placement creates it and before `super::write` executes.
                let shards = host.owned_session_shards();
                assert_eq!(shards.len(), 1, "placement must have created the new shard");
                shared_shard_name = shards[0].clone();
                host.share_archive(&shared_shard_name);
            },
        )
        .expect("rollup completes without panicking when new shard is shared");

        assert!(!shared_shard_name.is_empty());
        assert_eq!(r1.added, 0, "must not write to newly created shard after it was shared");
        assert!(
            r1.problems.iter().any(|p| p.contains(&shared_shard_name) && p.contains("sharing changed before write")),
            "expected pre-write sharing-changed problem, got {:?}",
            r1.problems
        );
        assert!(
            host.cs.file_at(&shared_shard_name, "main", &path).is_none(),
            "ZERO conversation files may land in the newly shared shard"
        );
        assert!(
            host.cs.file_at(&shared_shard_name, "main", &session::index_path(&Kind::Chat)).is_none(),
            "no chat index may land in the newly shared shard"
        );

        // Retrying roll-up now sees the unmaterialized pending placement on the
        // shared shard, safely moves it to a fresh private shard, and archives it.
        let r2 = run(&host.client(), 0, vec![chat.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, false)
            .expect("retry moves unwritten reservation off shared shard");
        assert!(r2.made);
        assert_eq!(r2.added, 1);
        assert_ne!(r2.archive, shared_shard_name);
        assert!(
            host.cs.file_at(&shared_shard_name, "main", &path).is_none(),
            "shared shard must still hold zero conversation files after retry"
        );
        assert!(
            host.cs.file_at(&r2.archive, "main", &path).is_some(),
            "fresh private shard must hold the conversation after retry"
        );
        assert!(host.state.lock().unwrap().placements.is_empty(), "pending placement cleared after retry commit");
    }

    /// Blocking #1 regression: moving a pending reservation via `replaceFrom`
    /// must invalidate the paused original writer's lease at commit time so
    /// ZERO duplicate files land in the old shard.
    ///
    /// Exact repro:
    /// 1. Writer 1 reserves space for a short chat on `sessions--a1b2`, then pauses.
    /// 2. The chat receives a new large message so it no longer fits `sessions--a1b2`.
    /// 3. Writer 2 sees the pending reservation, moves it via `replaceFrom` onto a
    ///    fresh shard `sessions-2--s001`, and commits the larger snapshot there.
    /// 4. Writer 1 resumes and attempts to commit its smaller snapshot to
    ///    `sessions--a1b2` -> server rejects its superseded lease (`409 PlacementStale`),
    ///    Writer 1 reloads placement/shards, sees the chat already in `sessions-2--s001`,
    ///    and finishes cleanly with EXACTLY ONE shard holding the conversation!
    #[test]
    fn moving_pending_reservation_invalidates_paused_writer_at_commit_time() {
        let host = MockHost::start();
        let shard1 = "sessions--a1b2";
        let chat = "growing-chat--7777";
        host.add_archive(shard1, "Session Archive", 10);

        // Short chat initially fits comfortably in remaining room on shard1.
        let short_records = vec![chat_rec(1, 1_700_000_000_000, "person", "Short opening note")];
        let short_sess = chat_rollup::chat_to_session(
            chat,
            Some("Growing chat"),
            &[ChatRecord {
                seq: 1,
                at: 1_700_000_000_000,
                principal: OWNER.into(),
                author: Some("person".into()),
                body: json!({ "text": "Short opening note" }),
            }],
            &BTreeMap::new(),
        )
        .unwrap();
        let (short_entry, _) = short_sess.filed().unwrap();
        let room = short_entry.bytes + 256;
        let dummy_len = b"{}".len() as u64;
        seed_indexed_sessions(&host.cs, shard1, 1, session::ARCHIVE_MAX_BYTES - room - dummy_len);

        host.set_chat(chat, "Growing chat", 1_700_000_000_000, short_records);

        let key = session::key(chat_rollup::ORIGIN, chat).unwrap();
        let path = session::session_path(&key);
        let run1_client = host.client();
        let run2_client = host.client();
        let mut paused_once = false;
        let mut r2_result: Option<RolledUp> = None;

        // Writer 1 reserves `chat -> shard1`, then pauses in `after_commit`
        // BEFORE committing its smaller snapshot to `shard1`.
        let r1 = run_with_hooks(
            &run1_client,
            0,
            vec![chat.into()],
            chat_rollup::CHUNKS_SPLIT_DEFAULT,
            false,
            &mut || {},
            &mut || {
                if !paused_once {
                    paused_once = true;
                    // While Writer 1 is paused after placement, a large new message
                    // arrives so the chat no longer fits `shard1`.
                    let big_text = "x".repeat(4096);
                    host.set_chat(
                        chat,
                        "Growing chat",
                        1_700_000_050_000,
                        vec![
                            chat_rec(1, 1_700_000_000_000, "person", "Short opening note"),
                            chat_rec(2, 1_700_000_050_000, "agent", &big_text),
                        ],
                    );
                    // Writer 2 runs end-to-end: moves the pending reservation off
                    // `shard1` with `replaceFrom` onto a fresh shard and writes it.
                    let r2 = run(&run2_client, 0, vec![chat.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, false)
                        .expect("writer 2 moves reservation and commits to fresh shard");
                    r2_result = Some(r2);
                }
            },
        )
        .expect("paused writer 1 recovers cleanly after lease invalidation");

        let r2 = r2_result.expect("writer 2 ran while writer 1 was paused");
        assert!(r2.made, "writer 2 must create a fresh shard when growing chat no longer fits shard1");
        assert_eq!(r2.added, 1);
        assert_ne!(r2.archive, shard1);
        assert!(r2.problems.is_empty(), "{:?}", r2.problems);
        assert!(r1.problems.is_empty(), "{:?}", r1.problems);
        assert_eq!(r1.added, 0, "writer 1 must not re-add after its lease was superseded");

        let st = host.state.lock().unwrap();
        assert!(st.stale_lease_rejections >= 1, "writer 1's superseded lease must be rejected at commit time");
        assert_eq!(st.write_tokens_minted, 0, "private rollup must never mint direct git:write storage tokens");
        assert!(st.placements.is_empty(), "all pending placements cleared");
        drop(st);

        // Exactly ONE shard holds the conversation file: the new shard, NOT shard1!
        let shards_holding: Vec<String> = host
            .owned_session_shards()
            .into_iter()
            .filter(|s| host.cs.file_at(s, "main", &path).is_some())
            .collect();
        assert_eq!(
            shards_holding,
            vec![r2.archive.clone()],
            "exactly one shard ({}) must hold {path}; shard1 must have zero copies",
            r2.archive
        );
        let stored_bytes = host.cs.file_at(&r2.archive, "main", &path).unwrap();
        let stored: Session = serde_json::from_slice(&stored_bytes).unwrap();
        assert_eq!(stored.messages.len(), 2, "surviving copy must be writer 2's full 2-message snapshot");
    }

    /// Blocking #2a regression: adding a member right AFTER `GET /api/sessions/placement`
    /// returns `private: true` (racing the pre-write privacy check) must still
    /// fail atomically at commit time with ZERO private files landing, for BOTH
    /// an existing destination shard and a newly created destination shard.
    #[test]
    fn membership_added_mid_privacy_check_lands_zero_files_on_existing_and_new_shards() {
        // Case 1: Existing shard gains a member right after its pre-write
        // `GET /api/sessions/placement` check (1st GET is discovery, 2nd GET is
        // the pre-write privacy re-check right before `write_private`).
        {
            let host = MockHost::start();
            let shard1 = "sessions--a1b2";
            let chat = "secret-existing--1001";
            host.add_archive(shard1, "Session Archive", 1);
            host.set_chat(
                chat,
                "Existing shard secret",
                1_700_000_000_000,
                vec![chat_rec(1, 1_700_000_000_000, "person", "Never leak to shared existing shard")],
            );
            // Share shard1 right after the 2nd GET /api/sessions/placement (pre-write check).
            host.share_after_placement_get(shard1, 2);

            let key = session::key(chat_rollup::ORIGIN, chat).unwrap();
            let path = session::session_path(&key);
            let res = run(&host.client(), 0, vec![chat.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, false)
                .expect("rollup finishes cleanly when commit rejects shared existing shard");

            assert_eq!(res.added, 0, "no private conversation may land on shared existing shard");
            assert!(
                res.problems.iter().any(|p| p.contains(shard1) && p.contains("sharing changed")),
                "expected sharing-changed problem, got {:?}",
                res.problems
            );
            assert!(
                host.cs.file_at(shard1, "main", &path).is_none(),
                "ZERO private files may land in {shard1} after mid-check member add"
            );
            assert!(
                host.cs.file_at(shard1, "main", &session::index_path(&Kind::Chat)).is_none(),
                "no chat index may land in {shard1}"
            );
            let st = host.state.lock().unwrap();
            assert!(
                st.not_private_commit_rejections >= 1,
                "server-side sessions/commit must have enforced only_you after raced pre-check"
            );
            assert_eq!(st.write_tokens_minted, 0);
            assert_eq!(st.invites_calls, 0, "rollup must never call GET /invites");
        }

        // Case 2: Newly created shard gains a member right after its pre-write
        // `GET /api/sessions/placement` check (2nd GET overall).
        {
            let host = MockHost::start();
            let chat = "secret-new--1002";
            host.set_chat(
                chat,
                "New shard secret",
                1_700_000_000_000,
                vec![chat_rec(1, 1_700_000_000_000, "person", "Never leak to shared new shard")],
            );
            let key = session::key(chat_rollup::ORIGIN, chat).unwrap();
            let path = session::session_path(&key);
            let mut created_shard = String::new();

            let res = run_with_hooks(
                &host.client(),
                0,
                vec![chat.into()],
                chat_rollup::CHUNKS_SPLIT_DEFAULT,
                false,
                &mut || {},
                &mut || {
                    let shards = host.owned_session_shards();
                    assert_eq!(shards.len(), 1);
                    created_shard = shards[0].clone();
                    // Race the very next GET /api/sessions/placement (pre-write check).
                    let next_get = host.state.lock().unwrap().placement_get_calls + 1;
                    host.share_after_placement_get(&created_shard, next_get);
                },
            )
            .expect("rollup finishes cleanly when commit rejects shared new shard");

            assert!(!created_shard.is_empty());
            assert_eq!(res.added, 0, "no private conversation may land on newly created shard shared mid-check");
            assert!(
                host.cs.file_at(&created_shard, "main", &path).is_none(),
                "ZERO private files may land in newly created shard {created_shard}"
            );
            assert!(
                host.cs.file_at(&created_shard, "main", &session::index_path(&Kind::Chat)).is_none(),
                "no chat index may land in newly created shard {created_shard}"
            );
            let st = host.state.lock().unwrap();
            assert!(
                st.not_private_commit_rejections >= 1,
                "server-side sessions/commit must reject the newly created shard"
            );
            assert_eq!(st.write_tokens_minted, 0);
            assert_eq!(st.invites_calls, 0, "rollup must never call GET /invites");
        }
    }

    /// Blocking #2b regression: if a shard gains a member BETWEEN batch 1 and
    /// batch 2 of a multi-batch commit, the server-side `only_you` gate must
    /// reject batch 2 (and prevent index/search writes) so ZERO files from
    /// batch 2 land in the newly shared shard.
    #[test]
    fn membership_added_between_batches_blocks_later_batch_and_index() {
        let host = MockHost::start();
        let shard1 = "sessions--a1b2";
        let chat1 = "batch-one--2001";
        let chat2 = "batch-two--2002";
        host.add_archive(shard1, "Session Archive", 1);
        host.set_chat(chat1, "Batch One", 1_700_000_000_000, vec![chat_rec(1, 1_700_000_000_000, "person", "First batch message")]);
        host.set_chat(chat2, "Batch Two", 1_700_000_010_000, vec![chat_rec(1, 1_700_000_010_000, "person", "Second batch private message")]);

        let key1 = session::key(chat_rollup::ORIGIN, chat1).unwrap();
        let key2 = session::key(chat_rollup::ORIGIN, chat2).unwrap();
        let path1 = session::session_path(&key1);
        let path2 = session::session_path(&key2);

        let mut noop1 = || {};
        let mut noop2 = || {};
        let mut on_batch = |batch_idx: usize| {
            if batch_idx == 1 {
                // Batch 0 succeeded while strictly private; now add a member
                // right before batch 1 commits.
                host.share_archive(shard1);
            }
        };

        let res = run_with_options(
            &host.client(),
            0,
            vec![chat1.into(), chat2.into()],
            chat_rollup::CHUNKS_SPLIT_DEFAULT,
            false,
            PlacementLimits::SERVER,
            RollupHooks {
                before_commit: &mut noop1,
                after_commit: &mut noop2,
                max_batch_files: 1,
                max_batch_bytes: 1024 * 1024,
                before_batch: Some(&mut on_batch),
                before_search_sync: None,
            },
        )
        .expect("rollup aborts cleanly when shard is shared between batches");

        assert_eq!(res.added, 1, "only batch 0 (committed while still private) should count as added");
        assert!(
            res.problems.iter().any(|p| p.contains(shard1) && p.contains("sharing changed")),
            "expected sharing-changed problem on batch 1, got {:?}",
            res.problems
        );
        // Note: BTreeMap orders keys lexicographically (`fragment-batch-one--2001` < `fragment-batch-two--2002`).
        assert!(host.cs.file_at(shard1, "main", &path1).is_some(), "batch 0 landed while shard was still private");
        assert!(host.cs.file_at(shard1, "main", &path2).is_none(), "batch 1 must NEVER land after shard gained a member");
        assert!(
            host.cs.file_at(shard1, "main", &session::index_path(&Kind::Chat)).is_none(),
            "index commit must NOT run after shard became shared"
        );
        assert!(host.state.lock().unwrap().not_private_commit_rejections >= 1);
    }

    /// Final Blocking #1a regression: an admitted writer paused *after*
    /// `BeginSessionCommit` and *before* `CodeStorage::commit` whose in-memory
    /// Principal guard expires (or whose Principal DO restarts) MUST still be
    /// mutually exclusive with a `replaceFrom` move through the CodeStorage
    /// Git-ref CAS fence.
    ///
    /// Exact repro:
    /// 1. Writer 1 reserves `chat -> shard1` and enters `sessions/commit`,
    ///    passing `BeginSessionCommit`, then pauses BEFORE `CodeStorage::commit`.
    /// 2. Principal's in-memory `committing` guard expires / Principal restarts
    ///    (`reset_principal_gate`).
    /// 3. The chat grows past `shard1`'s remaining capacity; Writer 2 runs
    ///    end-to-end, moving the reservation off `shard1` via `replaceFrom`
    ///    (which revokes `shard1`'s lease and advances `shard1`'s `main` ref
    ///    via `.rollup-fence.json` CAS) onto a fresh shard `S_new` and writing
    ///    the full 2-message snapshot there.
    /// 4. Writer 1 resumes its paused `CodeStorage::commit` against `shard1` ->
    ///    `CodeStorage` atomically rejects it (`409 head_moved`), Writer 1's
    ///    retry hits `409 placement_stale`, reloads, discovers the chat on
    ///    `S_new`, and finishes with EXACTLY ONE shard holding the conversation!
    #[test]
    fn admitted_writer_paused_after_begin_commit_past_expiry_and_principal_restart_is_fenced_by_storage_cas() {
        let host = Arc::new(MockHost::start());
        let shard1 = "sessions--a1b2";
        let chat = "growing-after-begin--7778";
        host.add_archive(shard1, "Session Archive", 10);

        let short_records = vec![chat_rec(1, 1_700_000_000_000, "person", "Short opening note")];
        let short_sess = chat_rollup::chat_to_session(
            chat,
            Some("Growing after begin"),
            &[ChatRecord {
                seq: 1,
                at: 1_700_000_000_000,
                principal: OWNER.into(),
                author: Some("person".into()),
                body: json!({ "text": "Short opening note" }),
            }],
            &BTreeMap::new(),
        )
        .unwrap();
        let (short_entry, _) = short_sess.filed().unwrap();
        let room = short_entry.bytes + 256;
        let dummy_len = b"{}".len() as u64;
        seed_indexed_sessions(&host.cs, shard1, 1, session::ARCHIVE_MAX_BYTES - room - dummy_len);

        host.set_chat(chat, "Growing after begin", 1_700_000_000_000, short_records);

        let key = session::key(chat_rollup::ORIGIN, chat).unwrap();
        let path = session::session_path(&key);

        let paused_once = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let r2_result: Arc<Mutex<Option<RolledUp>>> = Arc::new(Mutex::new(None));
        let host_hook = Arc::clone(&host);
        let paused_flag = Arc::clone(&paused_once);
        let r2_slot = Arc::clone(&r2_result);
        let chat_owned = chat.to_string();
        host.set_pause_after_begin_commit(move |shard, _keys| {
            if shard == shard1 && !paused_flag.swap(true, std::sync::atomic::Ordering::SeqCst) {
                // Writer 1 is now ADMITTED past `BeginSessionCommit`, paused
                // right before `CodeStorage::commit`!
                // Simulate 60s expiry / Principal DO restart clearing `committing`.
                host_hook.reset_principal_gate();

                // Grow the chat so it no longer fits `shard1`.
                let big_text = "y".repeat(4096);
                host_hook.set_chat(
                    &chat_owned,
                    "Growing after begin",
                    1_700_000_050_000,
                    vec![
                        chat_rec(1, 1_700_000_000_000, "person", "Short opening note"),
                        chat_rec(2, 1_700_000_050_000, "agent", &big_text),
                    ],
                );
                // Run Writer 2 end-to-end while Writer 1 is still paused!
                let r2 = run(
                    &host_hook.client(),
                    0,
                    vec![chat_owned.clone()],
                    chat_rollup::CHUNKS_SPLIT_DEFAULT,
                    false,
                )
                .expect("writer 2 fences shard1, moves growing chat to fresh shard, and writes it");
                *r2_slot.lock().unwrap() = Some(r2);
            }
        });

        let r1 = run(&host.client(), 0, vec![chat.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, false)
            .expect("paused writer 1 recovers cleanly after storage CAS fence");
        host.clear_pause_after_begin_commit();

        let r2 = r2_result.lock().unwrap().take().expect("writer 2 ran while writer 1 was paused after BeginSessionCommit");
        assert!(r2.made, "writer 2 must create a fresh shard");
        assert_eq!(r2.added, 1);
        assert_ne!(r2.archive, shard1);
        assert!(r2.problems.is_empty(), "{:?}", r2.problems);
        assert!(r1.problems.is_empty(), "{:?}", r1.problems);
        assert_eq!(r1.added, 0, "writer 1 must not add after storage CAS fence rejected it");

        let st = host.state.lock().unwrap();
        assert!(
            st.head_moved_commit_rejections >= 1,
            "writer 1's paused CodeStorage commit must be rejected by Git-ref CAS fence (409 head_moved)"
        );
        assert!(
            st.stale_lease_rejections >= 1,
            "writer 1's retry after head_moved must be rejected with 409 placement_stale"
        );
        assert!(st.placements.is_empty(), "all pending placements cleared");
        drop(st);

        // Exactly ONE shard holds the conversation: r2.archive, NOT shard1!
        let shards_holding: Vec<String> = host
            .owned_session_shards()
            .into_iter()
            .filter(|s| host.cs.file_at(s, "main", &path).is_some())
            .collect();
        assert_eq!(
            shards_holding,
            vec![r2.archive.clone()],
            "exactly one shard ({}) must hold {path}; shard1 must have zero copies",
            r2.archive
        );
        let stored: Session = serde_json::from_slice(&host.cs.file_at(&r2.archive, "main", &path).unwrap()).unwrap();
        assert_eq!(stored.messages.len(), 2, "surviving copy must be writer 2's full 2-message snapshot");
    }

    /// Final Blocking #1b regression (reverse ordering / lost response):
    /// if Writer 1's `CodeStorage::commit` lands on `shard1` BEFORE Writer 2's
    /// fence commit, but Writer 1's `EndSessionCommit` is lost (leaving the
    /// pending row in `Principal`), Writer 2's `replaceFrom` move MUST detect
    /// `sessions/<key>.json` already present on `shard1`, refuse `replaceFrom`
    /// (`409 placement_stale`), clear the stale pending row, and NEVER duplicate
    /// the conversation onto a second shard.
    #[test]
    fn replace_from_refused_when_writer_landed_with_lost_end_commit_response() {
        let host = MockHost::start();
        let shard1 = "sessions--a1b2";
        let chat = "lost-end-commit--7779";
        host.add_archive(shard1, "Session Archive", 10);

        let short_records = vec![chat_rec(1, 1_700_000_000_000, "person", "Landed before lost response")];
        let short_sess = chat_rollup::chat_to_session(
            chat,
            Some("Lost end commit"),
            &[ChatRecord {
                seq: 1,
                at: 1_700_000_000_000,
                principal: OWNER.into(),
                author: Some("person".into()),
                body: json!({ "text": "Landed before lost response" }),
            }],
            &BTreeMap::new(),
        )
        .unwrap();
        let (short_entry, _) = short_sess.filed().unwrap();
        let room = short_entry.bytes + 256;
        let dummy_len = b"{}".len() as u64;
        seed_indexed_sessions(&host.cs, shard1, 1, session::ARCHIVE_MAX_BYTES - room - dummy_len);

        host.set_chat(chat, "Lost end commit", 1_700_000_000_000, short_records);
        let key = session::key(chat_rollup::ORIGIN, chat).unwrap();
        let path = session::session_path(&key);

        // Writer 1 commits `chat` to `shard1`, but its `EndSessionCommit` is dropped,
        // and we also simulate Writer 2 having inspected `shard1` *before* Writer 1's
        // commit landed by running Writer 1 inside Writer 2's `before_commit` hook!
        let mut fired = false;
        let r2 = run_with_hook(
            &host.client(),
            0,
            vec![chat.into()],
            chat_rollup::CHUNKS_SPLIT_DEFAULT,
            false,
            &mut || {
                if !fired {
                    fired = true;
                    // Writer 1 lands `chat` on `shard1` with dropped `EndSessionCommit`!
                    host.drop_next_end_commit();
                    // Note: confirm_placement would clear the row unless we also simulate
                    // the client crashing right after commit; seed the stale pending row
                    // directly after Writer 1 commits to `shard1` (exact crash-before-confirm state).
                    let r1 = run(&host.client(), 0, vec![chat.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, false)
                        .expect("writer 1 commits to shard1");
                    assert_eq!(r1.added, 1);
                    // Simulate lost EndSessionCommit + lost confirm: stale pending row still points to shard1.
                    {
                        let mut s = host.state.lock().unwrap();
                        s.placements.insert(
                            key.clone(),
                            PendingSessionPlacement {
                                shard: shard1.to_string(),
                                bytes: short_entry.bytes,
                                chunks: 1,
                                files: 1,
                            },
                        );
                        s.placement_leases.insert(key.clone(), "lost-lease".to_string());
                        s.placement_version += 1;
                    }
                    // Now grow the chat so Writer 2's retry would want `replaceFrom: shard1` if it hadn't seen the file!
                    let big_text = "z".repeat(4096);
                    host.set_chat(
                        chat,
                        "Lost end commit",
                        1_700_000_050_000,
                        vec![
                            chat_rec(1, 1_700_000_000_000, "person", "Landed before lost response"),
                            chat_rec(2, 1_700_000_050_000, "agent", &big_text),
                        ],
                    );
                }
            },
        )
        .expect("writer 2 recovers cleanly");

        // Now explicitly send a direct `POST /api/sessions/placement` with `replaceFrom: shard1`
        // while the stale pending row is still present -> MUST be refused by the storage fence!
        let v_now = host.state.lock().unwrap().placement_version;
        let move_req = SessionPlacementRequest {
            if_version: v_now,
            existing: vec![],
            create: vec![SessionCreateShard {
                label: "sessions-2".into(),
                title: "Session Archive 2".into(),
                keys: vec![SessionCreatePlacement {
                    key: key.clone(),
                    bytes: 4096,
                    chunks: 2,
                    files: 1,
                    replace_from: Some(shard1.into()),
                }],
            }],
        };
        let resp = host.client().post_json("/api/sessions/placement", &move_req).unwrap();
        assert_eq!(resp.status, 409, "replaceFrom MUST be refused when sessions/<key>.json already landed on shard1");
        let err: ErrorBody = serde_json::from_slice(&resp.body).unwrap();
        assert_eq!(err.reason, Some(fragment_proto::Reason::PlacementStale));
        let st = host.state.lock().unwrap();
        assert!(st.fence_already_present_rejections >= 1);
        assert!(!st.placements.contains_key(&key), "fence refusal must clear the stale pending placement");
        drop(st);

        // Exactly ONE shard exists and holds the conversation: shard1, NEVER a duplicate!
        assert!(!r2.made);
        let shards_holding: Vec<String> = host
            .owned_session_shards()
            .into_iter()
            .filter(|s| host.cs.file_at(s, "main", &path).is_some())
            .collect();
        assert_eq!(shards_holding, vec![shard1.to_string()]);
    }

    /// Final Blocking #2 regression: an agent held at `Role::Editor` acting
    /// `for=<owner>` cannot call `GET /api/f/{archive}/invites` (`403 Forbidden`),
    /// yet MUST complete owner roll-up cleanly using `GET /api/sessions/placement`'s
    /// `private` flag while keeping the atomic server-side `only_you` commit gate.
    #[test]
    fn editor_held_agent_completes_owner_rollup_without_calling_invites() {
        let host = MockHost::start();
        host.set_held_editor_agent(true);

        let private_shard = "sessions--p001";
        let shared_shard = "sessions--s002";
        host.add_archive(private_shard, "Session Archive", 5);
        host.add_archive(shared_shard, "Shared Archive", 1);
        host.share_archive(shared_shard);

        let chat1 = "editor-held-one--3001";
        let chat2 = "editor-held-two--3002";
        host.set_chat(
            chat1,
            "Editor held chat 1",
            1_700_000_000_000,
            vec![chat_rec(1, 1_700_000_000_000, "person", "Rolled up by editor-held agent into existing private shard")],
        );
        host.set_chat(
            chat2,
            "Editor held chat 2",
            1_700_000_010_000,
            vec![chat_rec(1, 1_700_000_010_000, "person", "Rolled up by editor-held agent into fresh private shard")],
        );

        let agent = host.agent_client();
        // Verify `/invites` really returns 403 for this editor-held agent.
        let invites_resp = agent.get(&format!("/api/f/{private_shard}/invites")).unwrap();
        assert_eq!(invites_resp.status, 403, "editor-held agent must be forbidden from GET /invites");
        host.state.lock().unwrap().invites_calls = 0;

        // 1. Roll up chat1 into the owner's existing private shard (skipping shared_shard cleanly).
        let r1 = run(&agent, 0, vec![chat1.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, false)
            .expect("editor-held agent must complete roll-up to existing private shard");
        assert!(!r1.made);
        assert_eq!(r1.archive, private_shard);
        assert_eq!(r1.added, 1);
        assert!(
            r1.problems.iter().any(|p| p.contains(shared_shard) && p.contains("archive is shared")),
            "expected shared shard skip notice, got {:?}",
            r1.problems
        );

        // 2. Roll up chat2 with `--split-at 1` so editor-held agent creates a fresh private shard.
        let r2 = run(&agent, 0, vec![chat2.into()], 1, false)
            .expect("editor-held agent must complete roll-up creating a fresh private shard");
        assert!(r2.made);
        assert_eq!(r2.added, 1);
        assert_ne!(r2.archive, private_shard);
        assert_ne!(r2.archive, shared_shard);

        let key1 = session::key(chat_rollup::ORIGIN, chat1).unwrap();
        let key2 = session::key(chat_rollup::ORIGIN, chat2).unwrap();
        assert!(host.cs.file_at(private_shard, "main", &session::session_path(&key1)).is_some());
        assert!(host.cs.file_at(&r2.archive, "main", &session::session_path(&key2)).is_some());
        assert!(host.cs.file_at(shared_shard, "main", &session::session_path(&key1)).is_none());
        assert!(host.cs.file_at(shared_shard, "main", &session::session_path(&key2)).is_none());

        let st = host.state.lock().unwrap();
        assert_eq!(st.invites_calls, 0, "rollup must make ZERO calls to GET /invites");
        assert_eq!(st.write_tokens_minted, 0, "private rollup must never mint git:write storage tokens");
    }

    /// Pending update byte-growth regression:
    /// Chat A is already archived in shard1 (small). Shard1 has room for either
    /// a ~4 KB update to A OR a new ~4 KB chat B, not both.
    /// Pause Run 1 after reserving placement for A's 4 KB update; Run 2 (owner's
    /// agent) rolls up B -> must count A's positive pending byte growth and spill
    /// B onto a fresh shard2, while replanning A itself counts A's reservation
    /// only once so A updates in place on shard1 cleanly.
    #[test]
    fn concurrent_rollup_pending_update_byte_growth_spills_new_chat_and_preserves_update() {
        let host = MockHost::start();
        let shard1 = "sessions--a1b2";
        host.add_archive(shard1, "Session Archive", 1);

        let chat_a = "grow-update-a--4101";
        let chat_b = "grow-update-b--4102";
        host.set_chat(
            chat_a,
            "Growing A",
            1_700_000_000_000,
            vec![chat_rec(1, 1_700_000_000_000, "person", "short initial turn")],
        );
        // Archive chat A initially on shard1.
        let init = run(&host.client(), 0, vec![chat_a.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, false)
            .expect("initial archive of chat A succeeds");
        assert_eq!(init.archive, shard1);
        assert_eq!(init.added, 1);

        // Now grow chat A by ~4 KB and introduce a new ~4 KB chat B.
        let payload_a = "A".repeat(4_000);
        let payload_b = "B".repeat(4_000);
        host.set_chat(
            chat_a,
            "Growing A",
            1_700_000_020_000,
            vec![
                chat_rec(1, 1_700_000_000_000, "person", "short initial turn"),
                chat_rec(2, 1_700_000_020_000, "person", &payload_a),
            ],
        );
        host.set_chat(
            chat_b,
            "New B",
            1_700_000_030_000,
            vec![chat_rec(1, 1_700_000_030_000, "person", &payload_b)],
        );

        // Compute exact byte growth of A and size of B, then pad shard1 so it
        // has room for either A's growth OR B individually, NEVER both.
        let key_a = session::key(chat_rollup::ORIGIN, chat_a).unwrap();
        let path_a = session::session_path(&key_a);
        let old_a_bytes = host.cs.file_at(shard1, "main", &path_a).unwrap().len() as u64;
        let updated_a_sess = chat_rollup::chat_to_session(
            chat_a,
            Some("Growing A"),
            &[
                ChatRecord { seq: 1, at: 1_700_000_000_000, principal: OWNER.into(), author: Some("person".into()), body: json!({ "text": "short initial turn" }) },
                ChatRecord { seq: 2, at: 1_700_000_020_000, principal: OWNER.into(), author: Some("person".into()), body: json!({ "text": payload_a }) },
            ],
            &BTreeMap::new(),
        )
        .unwrap();
        let new_a_bytes = updated_a_sess.filed().unwrap().0.bytes;
        let delta_a = new_a_bytes.saturating_sub(old_a_bytes);
        let sess_b = chat_rollup::chat_to_session(
            chat_b,
            Some("New B"),
            &[ChatRecord { seq: 1, at: 1_700_000_030_000, principal: OWNER.into(), author: Some("person".into()), body: json!({ "text": payload_b }) }],
            &BTreeMap::new(),
        )
        .unwrap();
        let bytes_b = sess_b.filed().unwrap().0.bytes;
        let room = delta_a.max(bytes_b) + 500;
        assert!(room < delta_a + bytes_b, "room ({room}) must fit delta_a ({delta_a}) or bytes_b ({bytes_b}), not both");

        // Pad shard1's existing index bytes with one dummy session so free bytes == `room`.
        let pad_media = session::ARCHIVE_MAX_BYTES - old_a_bytes - room - (b"{}".len() as u64);
        seed_indexed_sessions_preserving(&host.cs, shard1, 1, pad_media);

        let owner_client = host.client();
        let agent_client = host.agent_client();
        let mut ran_overlapping = false;
        let mut r_b: Option<RolledUp> = None;
        let mut r_replan_a: Option<RolledUp> = None;

        // Pause Run 1 (updating A) right after placement reserves A's 4 KB update.
        let r_a = run_with_hooks(
            &owner_client,
            0,
            vec![chat_a.into()],
            chat_rollup::CHUNKS_SPLIT_DEFAULT,
            false,
            &mut || {},
            &mut || {
                if !ran_overlapping {
                    ran_overlapping = true;
                    // Replanning A itself while A's update is pending MUST NOT double-count
                    // A's own growth (room < 2 * delta_a, so double-counting would reject A!).
                    assert!(room < delta_a.saturating_mul(2), "room must catch double-counting of A");
                    r_replan_a = Some(
                        run(&owner_client, 0, vec![chat_a.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, true)
                            .expect("dry-run replan of A succeeds without double-counting"),
                    );
                    // Agent rolling up new chat B MUST count A's positive pending byte growth
                    // and spill B onto a fresh shard2 instead of filling shard1.
                    r_b = Some(
                        run(&agent_client, 0, vec![chat_b.into()], chat_rollup::CHUNKS_SPLIT_DEFAULT, false)
                            .expect("agent roll-up of B succeeds by spilling to a new shard"),
                    );
                }
            },
        )
        .expect("paused update of A finishes cleanly in place on shard1");

        let replan_a = r_replan_a.expect("dry-run replan of A ran");
        assert!(replan_a.problems.is_empty(), "replanning A must not double-count A's growth: {:?}", replan_a.problems);

        let r_b = r_b.expect("agent roll-up of B ran while A was pending");
        assert!(r_b.problems.is_empty(), "r_b problems: {:?}", r_b.problems);
        assert!(r_b.made, "B must spill to a newly created shard2");
        assert_ne!(r_b.archive, shard1);

        assert!(r_a.problems.is_empty(), "r_a problems: {:?}", r_a.problems);
        assert!(!r_a.made, "A must update in place on shard1");
        assert_eq!(r_a.archive, shard1);
        assert_eq!(r_a.updated, 1);

        // Verify updated A (with 4 KB payload) lives ONLY on shard1 and B lives ONLY on shard2.
        let shards = host.owned_session_shards();
        assert_eq!(shards.len(), 2, "expected shard1 + shard2, got {:?}", shards);
        let shard2 = &r_b.archive;
        let path_b = session::session_path(&session::key(chat_rollup::ORIGIN, chat_b).unwrap());
        let stored_a_bytes = host.cs.file_at(shard1, "main", &path_a).expect("A present on shard1");
        let stored_a: Session = serde_json::from_slice(&stored_a_bytes).unwrap();
        assert_eq!(stored_a.messages.len(), 2, "A on shard1 must hold the new 4 KB message");
        assert!(host.cs.file_at(shard2, "main", &path_a).is_none(), "A must not duplicate onto shard2");
        assert!(host.cs.file_at(shard1, "main", &path_b).is_none(), "B must not land on shard1");
        assert!(host.cs.file_at(shard2, "main", &path_b).is_some(), "B must land on shard2");
        assert!(host.state.lock().unwrap().placements.is_empty(), "all placements cleared");
    }

    /// Pending update chunk-growth regression:
    /// Chat A is already indexed on shard1 (1 chunk). A grows to 4 chunks (+3
    /// pending chunk growth). With `split_at = 6`, new chat B (2 chunks) must see
    /// `1 + 3 + 2 = 6 >= split_at` and spill to shard2, while replanning A itself
    /// near `CHUNKS_MAX` counts A's pending chunk growth only once.
    #[test]
    fn concurrent_rollup_pending_update_chunk_growth_spills_new_chat_without_double_counting_self() {
        let host = MockHost::start();
        let shard1 = "sessions--c101";
        host.add_archive(shard1, "Session Archive", 0);

        let chat_a = "chunk-grow-a--4201";
        let chat_b = "chunk-grow-b--4202";
        host.set_chat(
            chat_a,
            "Chunk A",
            1_700_000_000_000,
            vec![chat_rec(1, 1_700_000_000_000, "person", "short initial turn")],
        );
        let init = run(&host.client(), 0, vec![chat_a.into()], 6, false).expect("initial archive of A succeeds");
        assert_eq!(init.archive, shard1);
        // After initial run, search index has 1 chunk for chat A.
        let live_a_chunks = host.cs.search_index(shard1, |ix| ix.sources.values().map(|h| h.sections.len() as u64).sum::<u64>()).unwrap();
        assert_eq!(live_a_chunks, 1);

        // Grow chat A with enough words across turns so `estimate_session_chunks` >= 4 (+3 growth).
        let big_turn = "alpha ".repeat(1_200);
        host.set_chat(
            chat_a,
            "Chunk A",
            1_700_000_020_000,
            vec![
                chat_rec(1, 1_700_000_000_000, "person", "short initial turn"),
                chat_rec(2, 1_700_000_020_000, "person", &big_turn),
            ],
        );
        let med_turn = "beta ".repeat(500);
        host.set_chat(
            chat_b,
            "Chunk B",
            1_700_000_030_000,
            vec![chat_rec(1, 1_700_000_030_000, "person", &med_turn)],
        );

        let est_a = chat_rollup::estimate_session_chunks(
            &chat_rollup::chat_to_session(
                chat_a,
                Some("Chunk A"),
                &[
                    ChatRecord { seq: 1, at: 1_700_000_000_000, principal: OWNER.into(), author: Some("person".into()), body: json!({ "text": "short initial turn" }) },
                    ChatRecord { seq: 2, at: 1_700_000_020_000, principal: OWNER.into(), author: Some("person".into()), body: json!({ "text": big_turn }) },
                ],
                &BTreeMap::new(),
            )
            .unwrap(),
        );
        let est_b = chat_rollup::estimate_session_chunks(
            &chat_rollup::chat_to_session(
                chat_b,
                Some("Chunk B"),
                &[ChatRecord { seq: 1, at: 1_700_000_030_000, principal: OWNER.into(), author: Some("person".into()), body: json!({ "text": med_turn }) }],
                &BTreeMap::new(),
            )
            .unwrap(),
        );
        assert!(est_a >= 3 && est_b >= 2, "expected est_a ({est_a}) >= 3 and est_b ({est_b}) >= 2");
        // Choose split_at so without A's pending growth (1 + est_b < split_at), B
        // would stay on shard1, but WITH A's growth (est_a + est_b >= split_at), B spills.
        let split_at = est_a + est_b;
        assert!(1 + est_b < split_at, "1 + est_b must be below split_at ({split_at})");

        let owner_client = host.client();
        let agent_client = host.agent_client();
        let mut ran_overlapping = false;
        let mut r_b: Option<RolledUp> = None;
        let mut r_replan_a_near_max: Option<RolledUp> = None;

        let r_a = run_with_hooks(
            &owner_client,
            0,
            vec![chat_a.into()],
            split_at,
            false,
            &mut || {},
            &mut || {
                if !ran_overlapping {
                    ran_overlapping = true;
                    // First verify replanning A near CHUNKS_MAX fits when room exists for A's
                    // growth ONCE (not twice).
                    let growth = est_a - 1;
                    host.state.lock().unwrap().search_chunks.insert(shard1.into(), chat_rollup::CHUNKS_MAX - growth);
                    r_replan_a_near_max = Some(
                        run(&owner_client, 0, vec![chat_a.into()], split_at, true)
                            .expect("dry-run replan of A near CHUNKS_MAX succeeds without double-counting"),
                    );
                    host.state.lock().unwrap().search_chunks.insert(shard1.into(), 0);

                    // Now run agent rolling up B at `split_at`: must see A's pending chunk
                    // growth and spill B onto shard2.
                    r_b = Some(
                        run(&agent_client, 0, vec![chat_b.into()], split_at, false)
                            .expect("agent roll-up of B spills to shard2"),
                    );
                }
            },
        )
        .expect("paused update of A finishes cleanly on shard1");

        let replan = r_replan_a_near_max.expect("near-max replan ran");
        assert!(replan.problems.is_empty(), "replanning A must not double-count pending chunks: {:?}", replan.problems);

        let r_b = r_b.expect("agent roll-up of B ran");
        assert!(r_b.problems.is_empty(), "r_b problems: {:?}", r_b.problems);
        assert!(r_b.made, "B must spill to shard2 because A reserved pending chunk growth");
        assert_ne!(r_b.archive, shard1);

        assert!(r_a.problems.is_empty(), "r_a problems: {:?}", r_a.problems);
        assert!(!r_a.made);
        assert_eq!(r_a.archive, shard1);
        assert_eq!(r_a.updated, 1);

        let path_a = session::session_path(&session::key(chat_rollup::ORIGIN, chat_a).unwrap());
        let path_b = session::session_path(&session::key(chat_rollup::ORIGIN, chat_b).unwrap());
        assert!(host.cs.file_at(shard1, "main", &path_a).is_some());
        assert!(host.cs.file_at(&r_b.archive, "main", &path_a).is_none());
        assert!(host.cs.file_at(shard1, "main", &path_b).is_none());
        assert!(host.cs.file_at(&r_b.archive, "main", &path_b).is_some());
    }

    /// Committed-but-unindexed chunk growth regression:
    /// Shard1 has `49,995` indexed chunks (`--split-at 50000`) including chat A
    /// (1 indexed chunk). Chat A updates with +4 chunks (total 49,999 <= 50,000),
    /// commits its file to `CodeStorage`, and clears its pending placement, then
    /// pauses BEFORE `search::sync_private` runs (also modeling an interrupted
    /// sync). While A's new revision is committed but unindexed, a second run
    /// rolls up a new 2-chunk chat B (`49,999 + 2 = 50,001 > 50,000`). Run 2 must
    /// count A's committed-but-unindexed +4 growth, spill B to shard2, and leave
    /// BOTH A's updated revision (on shard1) and B (on shard2) searchable.
    #[test]
    fn concurrent_rollup_committed_unindexed_chunk_growth_spills_new_chat_and_both_searchable() {
        let host = MockHost::start();
        let shard1 = "sessions--u500";
        host.add_archive(shard1, "Session Archive", 0);

        let chat_a = "unindexed-grow-a--4301";
        let chat_b = "unindexed-grow-b--4302";
        host.set_chat(
            chat_a,
            "Unindexed Grow A",
            1_700_000_000_000,
            vec![chat_rec(1, 1_700_000_000_000, "person", "initial short message")],
        );
        let init = run(&host.client(), 0, vec![chat_a.into()], chat_rollup::CHUNKS_MAX, false)
            .expect("initial archive + search index of chat A succeeds");
        assert_eq!(init.archive, shard1);
        let key_a = session::key(chat_rollup::ORIGIN, chat_a).unwrap();
        let path_a = session::session_path(&key_a);
        let old_a_rev = host
            .cs
            .search_index(shard1, |ix| ix.sources.get(&path_a).map(|h| h.revision.clone()))
            .flatten()
            .expect("chat A initially indexed");
        let old_a_chunks = host
            .cs
            .search_index(shard1, |ix| ix.sources.get(&path_a).map(|h| h.sections.len() as u64))
            .flatten()
            .expect("chat A initial chunks");
        assert_eq!(old_a_chunks, 1);

        // Grow chat A so its committed revision needs +4 more chunks (5 total),
        // and create new chat B needing 2 chunks.
        let grow_turn = "delta ".repeat(1_600);
        host.set_chat(
            chat_a,
            "Unindexed Grow A",
            1_700_000_020_000,
            vec![
                chat_rec(1, 1_700_000_000_000, "person", "initial short message"),
                chat_rec(2, 1_700_000_020_000, "person", &grow_turn),
            ],
        );
        let b_turn = "epsilon ".repeat(600);
        host.set_chat(
            chat_b,
            "Unindexed Grow B",
            1_700_000_030_000,
            vec![chat_rec(1, 1_700_000_030_000, "person", &b_turn)],
        );

        let updated_a_sess = chat_rollup::chat_to_session(
            chat_a,
            Some("Unindexed Grow A"),
            &[
                ChatRecord { seq: 1, at: 1_700_000_000_000, principal: OWNER.into(), author: Some("person".into()), body: json!({ "text": "initial short message" }) },
                ChatRecord { seq: 2, at: 1_700_000_020_000, principal: OWNER.into(), author: Some("person".into()), body: json!({ "text": grow_turn }) },
            ],
            &BTreeMap::new(),
        )
        .unwrap();
        let est_a = chat_rollup::estimate_session_chunks(&updated_a_sess);
        let growth_a = est_a.saturating_sub(old_a_chunks);
        let sess_b = chat_rollup::chat_to_session(
            chat_b,
            Some("Unindexed Grow B"),
            &[ChatRecord { seq: 1, at: 1_700_000_030_000, principal: OWNER.into(), author: Some("person".into()), body: json!({ "text": b_turn }) }],
            &BTreeMap::new(),
        )
        .unwrap();
        let est_b = chat_rollup::estimate_session_chunks(&sess_b);
        assert!(growth_a >= 3 && est_b >= 2, "expected growth_a ({growth_a}) >= 3 and est_b ({est_b}) >= 2");

        // Set shard1 indexed chunks to `CHUNKS_MAX - growth_a - 1` (e.g. 49,995 for +4 growth):
        // - Without A's unindexed growth: `base + est_b <= CHUNKS_MAX` (B would wrongly fit shard1!).
        // - With A's unindexed growth: `base + growth_a = CHUNKS_MAX - 1`, so `base + growth_a + est_b > CHUNKS_MAX` (B MUST spill!).
        let base_indexed = chat_rollup::CHUNKS_MAX - growth_a - 1;
        assert!(base_indexed + est_b < chat_rollup::CHUNKS_MAX, "base ({base_indexed}) + est_b ({est_b}) must look open without unindexed growth");
        assert!(base_indexed + growth_a + est_b > chat_rollup::CHUNKS_MAX, "base + growth_a + est_b must exceed CHUNKS_MAX");
        host.state.lock().unwrap().search_chunks.insert(shard1.into(), base_indexed);

        let owner_client = host.client();
        let agent_client = host.agent_client();
        let mut ran_run2 = false;
        let mut r_b: Option<RolledUp> = None;
        let mut noop1 = || {};
        let mut noop2 = || {};
        let mut on_before_search = |archive: &str| {
            if !ran_run2 && archive == shard1 {
                ran_run2 = true;
                // Confirm A's file commit landed AND its pending placement was already
                // cleared, while SearchIndex still holds A's OLD revision!
                assert!(host.state.lock().unwrap().placements.is_empty(), "pending placement already cleared after file commit");
                let rev_now = host
                    .cs
                    .search_index(shard1, |ix| ix.sources.get(&path_a).map(|h| h.revision.clone()))
                    .flatten();
                assert_eq!(rev_now.as_deref(), Some(old_a_rev.as_str()), "SearchIndex still holds A's old revision before sync");

                // 1. Inject a one-time read failure for A's committed-but-unindexed file:
                //    Run 2 MUST fail closed before placement rather than under-counting
                //    shard1's chunk usage and placing B on the over-capacity shard.
                host.cs.fail_file_read(Some(&path_a));
                let failed_b = run(&agent_client, 0, vec![chat_b.into()], chat_rollup::CHUNKS_MAX, false);
                host.cs.fail_file_read(None);
                assert!(failed_b.is_err(), "run 2 must fail closed when A's unindexed file cannot be read");
                let path_b_check = session::session_path(&session::key(chat_rollup::ORIGIN, chat_b).unwrap());
                assert!(host.cs.file_at(shard1, "main", &path_b_check).is_none(), "B must never land on over-capacity shard1 after read failure");
                assert_eq!(host.owned_session_shards(), vec![shard1.to_string()], "no shard created on failed inspection");
                assert!(host.state.lock().unwrap().placements.is_empty(), "no placement committed on failed inspection");

                // 2. Retry Run 2 now that A's file is readable: still before search sync,
                //    so Run 2 counts A's committed-but-unindexed growth and spills B to shard2.
                r_b = Some(
                    run(&agent_client, 0, vec![chat_b.into()], chat_rollup::CHUNKS_MAX, false)
                        .expect("second run retry rolls up B cleanly while A is unindexed"),
                );
            }
        };

        let r_a = run_with_options(
            &owner_client,
            0,
            vec![chat_a.into()],
            chat_rollup::CHUNKS_MAX,
            false,
            PlacementLimits::SERVER,
            RollupHooks {
                before_commit: &mut noop1,
                after_commit: &mut noop2,
                max_batch_files: limits::SESSION_COMMIT_FILES_MAX,
                max_batch_bytes: 1024 * 1024,
                before_batch: None,
                before_search_sync: Some(&mut on_before_search),
            },
        )
        .expect("paused run 1 finishes cleanly");

        let r_b = r_b.expect("run 2 executed between file commit and search sync");
        assert!(r_b.problems.is_empty(), "r_b problems: {:?}", r_b.problems);
        assert!(r_a.problems.is_empty(), "r_a problems: {:?}", r_a.problems);
        assert!(r_b.made, "B MUST spill to a fresh shard2 because A's committed-but-unindexed growth consumes shard1's remaining chunks");
        assert_ne!(r_b.archive, shard1);
        assert_eq!(r_a.archive, shard1);
        assert_eq!(r_a.updated, 1);

        // Verify BOTH conversations landed in separate shards and BOTH latest revisions
        // are indexed and searchable in their respective SearchIndexes.
        let key_b = session::key(chat_rollup::ORIGIN, chat_b).unwrap();
        let path_b = session::session_path(&key_b);
        let stored_a = host.cs.file_at(shard1, "main", &path_a).expect("A file on shard1");
        let stored_b = host.cs.file_at(&r_b.archive, "main", &path_b).expect("B file on shard2");
        assert!(host.cs.file_at(shard1, "main", &path_b).is_none(), "B must not be on shard1");
        assert!(host.cs.file_at(&r_b.archive, "main", &path_a).is_none(), "A must not be on shard2");

        let want_rev_a = fragment_core::blob::sha256_hex(&stored_a);
        let want_rev_b = fragment_core::blob::sha256_hex(&stored_b);
        assert_ne!(want_rev_a, old_a_rev, "A's revision must have advanced");
        let got_rev_a = host
            .cs
            .search_index(shard1, |ix| ix.sources.get(&path_a).map(|h| h.revision.clone()))
            .flatten();
        let got_rev_b = host
            .cs
            .search_index(&r_b.archive, |ix| ix.sources.get(&path_b).map(|h| h.revision.clone()))
            .flatten();
        assert_eq!(got_rev_a.as_deref(), Some(want_rev_a.as_str()), "A's updated revision must be searchable on shard1");
        assert_eq!(got_rev_b.as_deref(), Some(want_rev_b.as_str()), "B's revision must be searchable on shard2");
    }

    /// Regression: roll-up must estimate chunk budgets using the deployment/index's
    /// configured `max_input_tokens` window and `document_prefix` (not a hardcoded
    /// 512-token window without prefix) for new conversations, in-place updates,
    /// and committed-but-unindexed conversations.
    #[test]
    fn rollup_uses_index_chunking_params_for_near_full_shard_spill() {
        let host = MockHost::start();
        let prefix = "search_document: ";
        {
            let mut s = host.state.lock().unwrap();
            s.max_input_tokens = 128;
            s.document_prefix = Some(prefix.to_string());
        }
        let shard1 = "sessions--a1b2";
        // Near-full shard with 10 chunks free and `--split-at 50000` (`CHUNKS_MAX`).
        host.add_archive(shard1, "Session Archive", chat_rollup::CHUNKS_MAX - 10);

        // ~1,200-char message: ~3 chunks under 512/no-prefix, >= 12 chunks under 128 + prefix.
        let body_1200 = "abcd ".repeat(240);
        let chat_new = "chat-small-win--c3d4";
        let sample_sess = chat_rollup::chat_to_session(
            chat_new,
            Some("Small window chat"),
            &[ChatRecord {
                seq: 1,
                at: 1_700_000_010_000,
                principal: OWNER.into(),
                author: Some("person".into()),
                body: json!({ "text": body_1200 }),
            }],
            &BTreeMap::new(),
        )
        .unwrap();
        let default_est = chat_rollup::estimate_session_chunks(&sample_sess);
        let configured_est = chat_rollup::estimate_session_chunks_with(&sample_sess, 128, Some(prefix));
        assert!(default_est <= 10, "default 512-token estimate ({default_est}) would falsely fit 10 free chunks");
        assert!(configured_est > 10, "128-token + prefix estimate ({configured_est}) must exceed 10 free chunks");

        host.set_chat(chat_new, "Small window chat", 1_700_000_010_000, vec![chat_rec(1, 1_700_000_010_000, "person", &body_1200)]);

        // 1. New conversation: must spill to a fresh second shard and index cleanly (zero 507 refusals).
        let res = run(&host.client(), 0, vec![chat_new.into()], chat_rollup::CHUNKS_MAX, false).expect("rollup succeeds");
        assert!(res.problems.is_empty(), "unexpected problems: {:?}", res.problems);
        assert!(res.made, "new chat must spill to a fresh shard to remain searchable");
        assert_ne!(res.archive, shard1);
        assert_eq!(res.added, 1);
        match &res.search {
            search::Searched::Written { written, refused_count, .. } => {
                assert_eq!(*written, 1);
                assert_eq!(*refused_count, 0, "fresh shard search upsert must not fail with 507");
            }
            other => panic!("expected Searched::Written, got {other:?}"),
        }
        let key_new = session::key(chat_rollup::ORIGIN, chat_new).unwrap();
        let path_new = session::session_path(&key_new);
        assert!(host.cs.file_at(shard1, "main", &path_new).is_none(), "must not commit unindexable chat onto shard1");
        assert!(host.cs.file_at(&res.archive, "main", &path_new).is_some(), "must commit chat onto fresh shard2");

        // 2. Committed-but-unindexed conversation on shard3 under 128 + prefix:
        //    commit a 1,200-char conversation directly into shard3 (leaving search unindexed),
        //    set shard3's indexed chunks so `base + default_est + 2 <= CHUNKS_MAX` while
        //    `base + configured_est + 2 > CHUNKS_MAX`, then roll up a small new chat.
        //    Shard3's unindexed chunk budget MUST use 128 + prefix and spill the new chat.
        let host2 = MockHost::start();
        {
            let mut s = host2.state.lock().unwrap();
            s.max_input_tokens = 128;
            s.document_prefix = Some(prefix.to_string());
        }
        let shard3 = "sessions--d5e6";
        let unindexed_chat = "unindexed-small-win--f7g8";
        let unindexed_sess = chat_rollup::chat_to_session(
            unindexed_chat,
            Some("Unindexed small window"),
            &[ChatRecord {
                seq: 1,
                at: 1_700_000_010_000,
                principal: OWNER.into(),
                author: Some("person".into()),
                body: json!({ "text": body_1200 }),
            }],
            &BTreeMap::new(),
        )
        .unwrap();
        let (unindexed_entry, unindexed_bytes) = unindexed_sess.filed().unwrap();
        let unindexed_path = session::session_path(&unindexed_entry.key);
        let idx_bytes = serde_json::to_vec(&Index {
            format: session::FORMAT.into(),
            kind: Kind::Chat,
            sessions: vec![unindexed_entry.clone()],
        })
        .unwrap();
        let base_chunks = chat_rollup::CHUNKS_MAX - configured_est;
        assert!(base_chunks + default_est + 2 <= chat_rollup::CHUNKS_MAX, "default estimate would wrongly leave room");
        assert!(base_chunks + configured_est + 2 > chat_rollup::CHUNKS_MAX, "configured estimate fills shard3");
        host2.add_archive(shard3, "Session Archive", base_chunks);
        host2.cs.external_commit(
            shard3,
            "main",
            &[
                (unindexed_path.as_str(), Some(&unindexed_bytes)),
                (session::index_path(&Kind::Chat).as_str(), Some(&idx_bytes)),
            ],
            "commit unindexed conversation",
        );

        let small_chat = "small-after-unindexed--h9i0";
        host2.set_chat(
            small_chat,
            "Small follow-up",
            1_700_000_020_000,
            vec![chat_rec(1, 1_700_000_020_000, "person", "short follow-up message")],
        );
        let res2 = run(&host2.client(), 0, vec![small_chat.into()], chat_rollup::CHUNKS_MAX, false).expect("rollup2 succeeds");
        assert!(res2.problems.is_empty(), "unexpected problems: {:?}", res2.problems);
        assert!(res2.made, "small chat must spill because unindexed conversation's 128-token chunks fill shard3");
        assert_ne!(res2.archive, shard3);

        // 3. In-place update on a near-full shard under 128 + prefix:
        //    growing an existing 1-chunk chat to 1,200 chars must be blocked when
        //    only 10 chunks are free (even though default 512/no-prefix would allow it).
        let host3 = MockHost::start();
        {
            let mut s = host3.state.lock().unwrap();
            s.max_input_tokens = 128;
            s.document_prefix = Some(prefix.to_string());
        }
        let shard4 = "sessions--j1k2";
        let grow_chat = "grow-small-win--m3n4";
        host3.add_archive(shard4, "Session Archive", 0);
        host3.set_chat(grow_chat, "Grow small window", 1_700_000_000_000, vec![chat_rec(1, 1_700_000_000_000, "person", "hi")]);
        let init3 = run(&host3.client(), 0, vec![grow_chat.into()], chat_rollup::CHUNKS_MAX, false).expect("init3 succeeds");
        assert_eq!(init3.archive, shard4);
        // Leave 10 chunks free above the 1 indexed chunk.
        host3.state.lock().unwrap().search_chunks.insert(shard4.into(), chat_rollup::CHUNKS_MAX - 10);
        host3.set_chat(
            grow_chat,
            "Grow small window",
            1_700_000_020_000,
            vec![
                chat_rec(1, 1_700_000_000_000, "person", "hi"),
                chat_rec(2, 1_700_000_020_000, "person", &body_1200),
            ],
        );
        let grow_res = run(&host3.client(), 0, vec![grow_chat.into()], chat_rollup::CHUNKS_MAX, false).expect("grow_res succeeds");
        assert_eq!(grow_res.updated, 0, "update exceeding CHUNKS_MAX under 128-token + prefix must not commit");
        assert!(
            grow_res.problems.iter().any(|p| p.contains("exceed archive capacity limits")),
            "expected capacity refusal problem, got: {:?}",
            grow_res.problems
        );
    }
}
