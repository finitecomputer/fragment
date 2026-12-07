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
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use fragment_core::chat_rollup::{self, ChatRecord, ShardChoice, ShardState, Speaker, CHUNKS_MAX};
use fragment_core::session::{self, Entry, Kind, Session};
use fragment_proto::{
    Author, ChannelPage, CreateFragment, Created, FragmentKind, FragmentList, FragmentStatus, IdentityKind, InviteList, ListedFragment, MemberList, Role, Visibility,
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
    chunks: u64,
}

fn shard_source_chunks(c: &Client, archive: &str) -> Result<BTreeMap<String, u64>> {
    let mut out = BTreeMap::new();
    let mut after: Option<String> = None;
    let page_max = fragment_proto::search::SOURCES_PAGE_MAX;
    let pages_max = session::SESSIONS_MAX / page_max + 4;
    for _ in 0..pages_max {
        let from = after.as_deref().map(|a| format!("&after={}", encode_q(a))).unwrap_or_default();
        let page: SourcesPage = c.call_as(c.get(&format!("/api/f/{archive}/search/sources?limit={page_max}{from}"))?)?;
        for s in page.sources {
            out.insert(s.source, s.chunks);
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

fn shard_chunks(c: &Client, archive: &str) -> Result<u64> {
    let req = c.get(&format!("/api/f/{archive}/search/status"))?;
    let status: IndexStatus = c.call_as(req)?;
    Ok(status.chunks)
}

/// Verifies authoritatively that `f` is a private ("Only you") Session Archive
/// owned by the caller (or their owner when acting as an agent).
/// Returns `Ok(true)` if strictly private, `Ok(false)` if shared, and `Err`
/// if inspection failed so the caller fails closed instead of treating a
/// transiently unreachable shard as absent.
fn is_private_archive_by_name(c: &Client, archive: &str) -> Result<bool> {
    let status: FragmentStatus = c
        .call_as(c.get(&format!("/api/f/{archive}/status"))?)
        .with_context(|| format!("reading status of archive {archive}"))?;
    if status.visibility != Visibility::Members {
        return Ok(false);
    }
    let members: MemberList = c
        .call_as(c.get(&format!("/api/f/{archive}/members"))?)
        .with_context(|| format!("reading members of archive {archive}"))?;
    let owner_only = members
        .members
        .iter()
        .all(|m| m.principal == status.owner || (m.kind == Some(IdentityKind::Agent) && m.owner.as_deref() == Some(status.owner.as_str())));
    if !owner_only {
        return Ok(false);
    }
    let invites: InviteList = c
        .call_as(c.get(&format!("/api/f/{archive}/invites"))?)
        .with_context(|| format!("reading invites of archive {archive}"))?;
    Ok(invites.invites.is_empty())
}

fn is_private_archive(c: &Client, f: &ListedFragment) -> Result<bool> {
    if f.sharing.is_some() && !f.only_you {
        return Ok(false);
    }
    is_private_archive_by_name(c, &f.name)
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
        out.insert(m.principal, Speaker { is_agent, name });
    }
    Ok(out)
}

fn create_shard(c: &Client, label: &str, title: &str) -> Result<String> {
    let body = CreateFragment {
        name: String::new(),
        label: Some(label.to_string()),
        visibility: Some(Visibility::Members),
        template: Some(session::TEMPLATE.to_string()),
        title: Some(title.to_string()),
        agent: None,
    };
    let made: Created = c.call_as(c.post_json("/api/fragments", &body)?)?;
    Ok(made.name)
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

pub fn run(c: &Client, idle_days: u64, chats: Vec<String>, split_at: u64, dry_run: bool) -> Result<RolledUp> {
    if split_at == 0 {
        return Err(usage("--split-at must be at least 1".to_string()));
    }
    if let Some(mode) = c.agent() {
        if mode.acting_for.is_none() {
            return Err(usage(format!("a session archive is a person's: {} rolls up into its owner's, acting for them (FRAGMENT_FOR)", mode.agent)));
        }
    }
    let resolved_only: Vec<String> = chats.iter().map(|n| c.fragment(n)).collect::<Result<_>>()?;
    let mut list: FragmentList = c.call_as(c.get("/api/fragments")?)?;
    let mut problems = Vec::new();

    // When acting as an agent for an owner, `GET /api/fragments?for=...` strips
    // `preview_at`. Fill missing activity timestamps (and last indexable seqs)
    // from the chat channel so automatic quiet-chat selection works for agents
    // and breaks same-millisecond timestamp ties.
    let mut newest_seq_by_chat: BTreeMap<String, i64> = BTreeMap::new();
    if resolved_only.is_empty() {
        for f in &mut list.fragments {
            if f.kind == FragmentKind::Chat && f.chat_release && f.preview_at.is_none() {
                match newest_chat_activity(c, &f.name) {
                    Ok(Some((at, seq))) => {
                        f.preview_at = Some(at);
                        if let Some(seq) = seq {
                            newest_seq_by_chat.insert(f.name.clone(), seq);
                        }
                    }
                    Ok(None) => f.preview_at = None,
                    Err(e) => problems.push(format!("{}: could not read last activity ({e:#})", f.name)),
                }
            }
        }
    } else {
        let known: BTreeSet<&str> = list.fragments.iter().filter(|f| f.kind == FragmentKind::Chat).map(|f| f.name.as_str()).collect();
        for name in &resolved_only {
            if !known.contains(name.as_str()) {
                problems.push(format!("{name}: not found as an accessible chat fragment"));
            }
        }
    }

    // Inspect EVERY owned Session Archive shard fail-closed:
    // - Any inspection or index read error aborts before writing so a transient
    //   outage can never create cross-shard duplicates or skip retained-prefix merge.
    // - `existing_by_key` covers all owned shards (even shared or archived ones).
    // - Only strictly private (`only_you`) shards can receive writes; archived
    //   private shards accept in-place updates only, never new chats (O18).
    let mut owned_archive_rows: Vec<ListedFragment> = list
        .fragments
        .iter()
        .filter(|f| f.kind == FragmentKind::Sessions && (f.role == Role::Owner || f.owned))
        .cloned()
        .collect();
    owned_archive_rows.sort_by(|a, b| a.name.cmp(&b.name));

    let mut row_by_name: BTreeMap<String, ListedFragment> = BTreeMap::new();
    let mut private_shards: BTreeSet<String> = BTreeSet::new();
    let mut open_for_new_shards: Vec<ShardState> = Vec::new();
    let mut all_private_shards: Vec<ShardState> = Vec::new();
    let mut existing_by_key: BTreeMap<String, (String, Entry)> = BTreeMap::new();
    let mut inspected_storage: BTreeMap<String, (CodeStorage, Option<String>)> = BTreeMap::new();
    let mut needs_index_repair: BTreeSet<String> = BTreeSet::new();

    for row in owned_archive_rows {
        let is_priv = is_private_archive(c, &row)?;
        let inspected = inspect_shard(c, &row.name)?;
        for entry in inspected.entries.values() {
            let replace = existing_by_key
                .get(&entry.key)
                .is_none_or(|(_, prev)| entry.newer(prev) || (!prev.newer(entry) && entry.ended_at >= prev.ended_at));
            if replace {
                existing_by_key.insert(entry.key.clone(), (row.name.clone(), entry.clone()));
            }
        }
        if !is_priv {
            problems.push(format!("{}: skipped as roll-up destination (archive is shared)", row.name));
            continue;
        }
        let chunks = shard_chunks(c, &row.name)
            .with_context(|| format!("reading search index status of archive {}", row.name))?;
        let state = ShardState {
            name: row.name.clone(),
            chunks,
            sessions: inspected.entries.len(),
            bytes: inspected.entries.values().map(|e| e.bytes + e.media).sum(),
            media_files: inspected.media_files,
        };
        private_shards.insert(row.name.clone());
        all_private_shards.push(state.clone());
        if !row.archived {
            open_for_new_shards.push(state);
        }
        if inspected.needs_index_repair {
            needs_index_repair.insert(row.name.clone());
        }
        inspected_storage.insert(row.name.clone(), (inspected.storage, inspected.head));
        row_by_name.insert(row.name.clone(), row);
    }

    let mut picked = chat_rollup::select_quiet_chats(&list.fragments, now_ms(), idle_days, &resolved_only);

    // For automatic runs:
    // 1. Skip chats whose existing archived copy already covers `preview_at`.
    // 2. Prioritize never-archived chats before already-archived ones (so
    //    trailing non-message records on old chats never starve new chats).
    let mut unchanged = 0usize;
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
                unchanged += 1;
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

    // Plan sessions and route each one to either its existing private shard
    // (update in place, preserving retained prefix and checking hard limits) or
    // an open unarchived private/new shard respecting `split_at`, `CHUNKS_MAX`,
    // `SESSIONS_MAX`, `ARCHIVE_MAX_BYTES`, and `FILES_MAX` across all stored
    // and planned sessions.
    // In automatic mode, `CHATS_PER_RUN_MAX` bounds actionable (converted) chats
    // so empty/interim-only chats never stall forward progress past chat 256.
    let mut kinds = BTreeSet::new();
    kinds.insert(Kind::Chat);
    let mut plan: BTreeMap<String, Vec<Session>> = BTreeMap::new();
    let mut new_shards_planned: Vec<(String, String, String)> = Vec::new();
    let mut simulated_open = open_for_new_shards.clone();
    let mut simulated_all: BTreeMap<String, ShardState> = all_private_shards.iter().map(|s| (s.name.clone(), s.clone())).collect();
    let mut indexed_source_chunks: BTreeMap<String, BTreeMap<String, u64>> = BTreeMap::new();
    let mut uncredited_replacements: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut chats_considered = 0usize;
    let mut chats_converted = 0usize;
    let mut skipped_empty = 0usize;
    let mut refused = Vec::new();
    let auto_mode = resolved_only.is_empty();

    for (idx, chat) in picked.iter().enumerate() {
        if auto_mode && chats_converted >= CHATS_PER_RUN_MAX {
            let deferred = picked.len() - idx;
            problems.push(format!("{deferred} additional quiet chats deferred past the {CHATS_PER_RUN_MAX}-chat per-run cap; re-run rollup to continue"));
            break;
        }
        chats_considered += 1;
        let records = match read_chat_records(c, &chat.name) {
            Ok(r) => r,
            Err(e) => {
                problems.push(format!("{}: could not read chat records ({e:#})", chat.name));
                continue;
            }
        };
        let speakers = match read_speakers(c, &chat.name) {
            Ok(s) => s,
            Err(e) => {
                problems.push(format!("{}: could not read members ({e:#}); using author stamps alone", chat.name));
                BTreeMap::new()
            }
        };
        let Some(mut sess) = chat_rollup::chat_to_session(&chat.name, chat.title.as_deref(), &records, &speakers) else {
            skipped_empty += 1;
            continue;
        };
        let Ok(key) = session::key(&sess.origin, &sess.id) else {
            problems.push(format!("{}: invalid session archive key", chat.name));
            continue;
        };

        let existing_info = existing_by_key.get(&key);
        if let Some((orig_shard, _)) = existing_info {
            if !private_shards.contains(orig_shard) {
                problems.push(format!("{}: existing snapshot lives in non-private archive {orig_shard}; skipping to avoid cross-shard duplicate", chat.name));
                continue;
            }
            let Some((storage, Some(head))) = inspected_storage.get(orig_shard) else {
                problems.push(format!("{}: inspected revision for {orig_shard} is missing; skipping to avoid prefix loss", chat.name));
                continue;
            };
            match read_stored_session(c, orig_shard, storage, head, &key) {
                Ok(prev_sess) => {
                    sess = chat_rollup::merge_retained_prefix(&prev_sess, sess);
                }
                Err(e) => {
                    problems.push(format!("{}: could not read existing snapshot from {orig_shard} ({e:#}); skipping to avoid prefix loss", chat.name));
                    continue;
                }
            }
        }

        let new_entry = match sess.filed() {
            Ok((entry, _)) => entry,
            Err(why) => {
                refused.push(super::RefusedOne { id: super::said_id(&sess.id), why: why.to_string() });
                continue;
            }
        };
        if let Some((_, orig_entry)) = existing_info {
            if new_entry.sha256 == orig_entry.sha256 || !new_entry.newer(orig_entry) {
                unchanged += 1;
                continue;
            }
        }
        let sess_bytes = new_entry.bytes + new_entry.media;

        let est_chunks = chat_rollup::estimate_session_chunks(&sess);
        let target_key = if let Some((orig_shard, orig_entry)) = existing_info {
            let mut cur_state = simulated_all.get(orig_shard).cloned().unwrap_or(ShardState {
                name: orig_shard.clone(),
                chunks: CHUNKS_MAX,
                sessions: session::SESSIONS_MAX,
                bytes: session::ARCHIVE_MAX_BYTES,
                media_files: 0,
            });
            let source_path = session::session_path(&key);
            // If adding the full replacement estimate would exceed `CHUNKS_MAX` (or
            // `/search/sources` was already loaded for this shard), subtract the
            // verified indexed chunk count of every planned replacement on this
            // shard (`0` when absent), so multi-replacement batches fit cleanly up
            // to 50,000 while missing sources never overshoot.
            let prev_indexed = if indexed_source_chunks.contains_key(orig_shard) || cur_state.chunks.saturating_add(est_chunks) > CHUNKS_MAX {
                let by_source = indexed_source_chunks
                    .entry(orig_shard.clone())
                    .or_insert_with(|| shard_source_chunks(c, orig_shard).unwrap_or_default());
                if let Some(earlier) = uncredited_replacements.remove(orig_shard) {
                    let earlier_credit: u64 = earlier.iter().filter_map(|p| by_source.get(p).copied()).sum();
                    cur_state.chunks = cur_state.chunks.saturating_sub(earlier_credit);
                    if let Some(slot) = simulated_all.get_mut(orig_shard) {
                        slot.chunks = cur_state.chunks;
                    }
                    if let Some(st) = simulated_open.iter_mut().find(|s| s.name == *orig_shard) {
                        st.chunks = cur_state.chunks;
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
                problems.push(format!(
                    "{}: updating in place on {orig_shard} would exceed archive capacity limits; skipping to avoid cross-shard duplicate",
                    chat.name
                ));
                continue;
            }
            let next_bytes = cur_state.bytes.saturating_sub(old_bytes).saturating_add(sess_bytes);
            if let Some(slot) = simulated_all.get_mut(orig_shard) {
                slot.chunks = next_chunks;
                slot.bytes = next_bytes;
            }
            if let Some(st) = simulated_open.iter_mut().find(|s| s.name == *orig_shard) {
                st.chunks = next_chunks;
                st.bytes = next_bytes;
            }
            orig_shard.clone()
        } else {
            let choice = chat_rollup::pick_archive_shard_for_new(
                &simulated_open,
                est_chunks,
                sess_bytes,
                split_at,
                all_private_shards.len() + new_shards_planned.len(),
            );
            match choice {
                ShardChoice::Existing(name) => {
                    if let Some(st) = simulated_open.iter_mut().find(|s| s.name == name) {
                        st.chunks = st.chunks.saturating_add(est_chunks);
                        st.sessions = st.sessions.saturating_add(1);
                        st.bytes = st.bytes.saturating_add(sess_bytes);
                    }
                    if let Some(slot) = simulated_all.get_mut(&name) {
                        slot.chunks = slot.chunks.saturating_add(est_chunks);
                        slot.sessions = slot.sessions.saturating_add(1);
                        slot.bytes = slot.bytes.saturating_add(sess_bytes);
                    }
                    name
                }
                ShardChoice::CreateNew { label, title } => {
                    let placeholder = format!("(would create {label})");
                    let fresh_state = ShardState {
                        name: placeholder.clone(),
                        chunks: est_chunks,
                        sessions: 1,
                        bytes: sess_bytes,
                        media_files: 0,
                    };
                    simulated_open.push(fresh_state.clone());
                    simulated_all.insert(placeholder.clone(), fresh_state);
                    new_shards_planned.push((placeholder.clone(), label, title));
                    placeholder
                }
            }
        };

        plan.entry(target_key).or_default().push(sess);
        chats_converted += 1;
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
            chats_considered,
            chats_converted,
            skipped_empty,
            archive,
            made: false,
            shards: all_private_shards,
            added: 0,
            updated: 0,
            unchanged,
            refused,
            problems,
            search: search::Searched::Skipped { why: "dry run".into() },
        });
    }

    // Materialize any newly planned shards, then write + index each touched shard.
    let mut created_map: BTreeMap<String, String> = BTreeMap::new();
    let mut made = false;
    for (placeholder, label, title) in new_shards_planned {
        let real = create_shard(c, &label, &title)?;
        created_map.insert(placeholder, real);
        made = true;
    }

    let mut updated_shards = all_private_shards;
    let mut written_shards: BTreeSet<String> = BTreeSet::new();
    let mut synced_shards: BTreeSet<String> = BTreeSet::new();
    let mut rejected_shards: BTreeSet<String> = BTreeSet::new();
    let mut total_added = 0usize;
    let mut total_updated = 0usize;
    let mut total_unchanged = unchanged;
    let mut merged_search = search::Searched::Skipped { why: "no shards synced".into() };
    let mut primary_archive = String::new();

    for (target_key, sessions) in plan {
        let archive = created_map.get(&target_key).cloned().unwrap_or(target_key);
        if primary_archive.is_empty() {
            primary_archive = archive.clone();
        }
        // Re-verify privacy right before writing to an existing archive (closes TOCTOU window).
        if let Some(row) = row_by_name.get(&archive) {
            if !is_private_archive(c, row)? {
                rejected_shards.insert(archive.clone());
                problems.push(format!("{archive}: sharing changed before write; aborted writing {} chat(s)", sessions.len()));
                continue;
            }
        }
        let mut spool = Spool::new(kinds.clone())?;
        let mut spooled = 0usize;
        for sess in sessions {
            if spool.add(sess).context("spooling chat for roll-up")? {
                spooled += 1;
            }
        }
        refused.extend(std::mem::take(&mut spool.refused));
        if spooled == 0 {
            continue;
        }
        let written = super::write(c, &archive, &spool)?;
        written_shards.insert(archive.clone());
        total_added += written.added;
        total_updated += written.updated;
        total_unchanged += written.unchanged;
        let after_sessions = written.entries.len();
        let after_bytes: u64 = written.entries.values().map(|e| e.bytes + e.media).sum();
        // Re-verify privacy right before indexing (covers both existing and newly created shards).
        if !is_private_archive_by_name(c, &archive)? {
            rejected_shards.insert(archive.clone());
            problems.push(format!("{archive}: sharing changed before search sync; skipped indexing"));
            continue;
        }
        let synced = search::sync(c, &archive, &spool);
        synced_shards.insert(archive.clone());
        merged_search = merge_search(merged_search, synced, &archive, &mut problems);

        let after_chunks = shard_chunks(c, &archive).unwrap_or_else(|_| {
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

    // Repair missing/stale indexes on private shards that had unindexed
    // committed files from an interrupted run even when no new chats landed.
    let repair_shards: Vec<String> = needs_index_repair
        .into_iter()
        .filter(|name| !written_shards.contains(name) && !rejected_shards.contains(name))
        .collect();
    if !repair_shards.is_empty() {
        let empty_spool = Spool::new(kinds.clone())?;
        for archive in repair_shards {
            if let Some(row) = row_by_name.get(&archive) {
                if !is_private_archive(c, row)? {
                    rejected_shards.insert(archive.clone());
                    problems.push(format!("{archive}: sharing changed before index repair; skipped"));
                    continue;
                }
            }
            super::write(c, &archive, &empty_spool)?;
        }
    }

    // Reconcile search indexes on existing private shards even when no files
    // changed, so a retry always repairs a previously failed search write.
    // Never reconcile shards that failed the pre-write privacy re-check.
    let existing_to_sync: Vec<String> = updated_shards
        .iter()
        .map(|s| s.name.clone())
        .filter(|name| !synced_shards.contains(name) && !rejected_shards.contains(name))
        .collect();
    if !existing_to_sync.is_empty() {
        let empty_spool = Spool::new(kinds)?;
        for archive in existing_to_sync {
            if let Some(row) = row_by_name.get(&archive) {
                if !is_private_archive(c, row)? {
                    problems.push(format!("{archive}: sharing changed before search sync; skipped"));
                    continue;
                }
            }
            if primary_archive.is_empty() {
                primary_archive = archive.clone();
            }
            let synced = search::sync(c, &archive, &empty_spool);
            merged_search = merge_search(merged_search, synced, &archive, &mut problems);
            if let Ok(after_chunks) = shard_chunks(c, &archive) {
                if let Some(s) = updated_shards.iter_mut().find(|s| s.name == archive) {
                    s.chunks = after_chunks;
                }
            }
        }
    }

    if primary_archive.is_empty() {
        let preview_choice = chat_rollup::pick_archive_shard(&open_for_new_shards, None, split_at);
        primary_archive = match preview_choice {
            ShardChoice::Existing(name) => name,
            ShardChoice::CreateNew { .. } => {
                let (label, _) = chat_rollup::next_shard_identity(updated_shards.len());
                format!("(none; would create {label})")
            }
        };
    }

    Ok(RolledUp {
        dry_run: false,
        idle_days,
        split_at,
        chats_considered,
        chats_converted,
        skipped_empty,
        archive: primary_archive,
        made,
        shards: updated_shards,
        added: total_added,
        updated: total_updated,
        unchanged: total_unchanged,
        refused,
        problems,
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
    use fragment_core::session::Index;
    use fragment_fakes::codestorage::{CodeStorage as FakeCs, Options as CsOptions};
    use fragment_fakes::http::{Request, Response, Server};
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    const OWNER: &str = "npub1owner";

    struct HostState {
        cs: Arc<FakeCs>,
        fragments: Vec<Value>,
        chats: BTreeMap<String, Vec<Value>>,
        search_chunks: BTreeMap<String, u64>,
        created_seq: usize,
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
                created_seq: 0,
            }));
            let st = Arc::clone(&state);
            let http = reqwest::blocking::Client::new();
            let server = Server::start(0, Arc::new(move |req: &Request| handle(&st, &http, req))).expect("start mock rollup host");
            let url = server.url.clone();
            Self { _server: server, url, cs, state }
        }

        fn add_archive(&self, name: &str, title: &str, chunks: u64) {
            self.cs.seed_repo(name, &[("fragment.json", br#"{"template":"sessions"}"#)]);
            self.cs.enable_search(name);
            let mut s = self.state.lock().unwrap();
            s.fragments.push(json!({
                "name": name,
                "role": "owner",
                "owned": true,
                "kind": "sessions",
                "title": title,
                "onlyYou": true
            }));
            s.search_chunks.insert(name.to_string(), chunks);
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
            let s = state.lock().unwrap();
            return Response::json(200, &json!({ "fragments": s.fragments }));
        }
        if req.method == "POST" && req.path == "/api/fragments" {
            let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
            let label = body["label"].as_str().unwrap_or("sessions");
            let title = body["title"].as_str().unwrap_or("Session Archive");
            let mut s = state.lock().unwrap();
            s.created_seq += 1;
            let suffix = format!("s{:03}", s.created_seq);
            let name = format!("{label}--{suffix}");
            s.cs.seed_repo(&name, &[("fragment.json", br#"{"template":"sessions"}"#)]);
            s.cs.enable_search(&name);
            s.fragments.push(json!({
                "name": name,
                "role": "owner",
                "owned": true,
                "kind": "sessions",
                "title": title,
                "onlyYou": true
            }));
            s.search_chunks.insert(name.clone(), 0);
            return Response::json(
                200,
                &json!({
                    "name": name,
                    "npub": "npub1frag",
                    "owner": OWNER,
                    "visibility": "members",
                    "viewToken": "vt",
                    "inboxToken": "it",
                    "repo": format!("repo-{name}"),
                    "canonical": format!("http://127.0.0.1/{name}")
                }),
            );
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
                    return Response::json(
                        200,
                        &json!({
                            "members": [{
                                "principal": OWNER,
                                "role": "owner",
                                "addedBy": OWNER,
                                "addedAt": 1_700_000_000_000i64,
                                "kind": "person",
                                "email": "maya@example.com"
                            }]
                        }),
                    );
                }
                if req.method == "GET" && tail == "invites" {
                    return Response::json(200, &json!({ "invites": [] }));
                }
                if req.method == "GET" && tail == "search/status" {
                    let s = state.lock().unwrap();
                    let live = s.cs.search_index(name, |ix| ix.sources.values().map(|h| h.sections.len() as u64).sum::<u64>()).unwrap_or(0);
                    let override_chunks = s.search_chunks.get(name).copied().unwrap_or(0);
                    return Response::json(200, &json!({ "chunks": override_chunks.max(live) }));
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
}
