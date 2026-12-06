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
use fragment_core::session::{self, Entry, Index, Kind, Session};
use fragment_proto::{
    Author, ChannelPage, CreateFragment, Created, FragmentKind, FragmentList, FragmentStatus, IdentityKind, InviteList, ListedFragment, MemberList, Role, Visibility,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{search, usage, Spool};
use crate::api::{encode_q, Client};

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

/// Reads a JSON file from a fragment, returning `Ok(None)` on 404.
fn read_archive_json<T: serde::de::DeserializeOwned>(c: &Client, archive: &str, path: &str) -> Result<Option<T>> {
    let resp = c.get(&format!("/api/f/{archive}/file?path={}", encode_q(path)))?;
    if resp.status == 404 {
        return Ok(None);
    }
    Ok(Some(c.call_as(resp)?))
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

fn next_shard_identity(total_existing: usize) -> (String, String) {
    if total_existing == 0 {
        (session::LABEL.to_string(), session::TITLE.to_string())
    } else {
        let next = total_existing + 1;
        (format!("{}-{next}", session::LABEL), format!("{} {next}", session::TITLE))
    }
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

    for row in owned_archive_rows {
        let is_priv = is_private_archive(c, &row)?;
        if let Some(idx) = read_archive_json::<Index>(c, &row.name, &session::index_path(&Kind::Chat))
            .with_context(|| format!("reading index/chat.json of archive {}", row.name))?
        {
            for entry in idx.sessions {
                let replace = existing_by_key
                    .get(&entry.key)
                    .is_none_or(|(_, prev)| entry.ended_at >= prev.ended_at);
                if replace {
                    existing_by_key.insert(entry.key.clone(), (row.name.clone(), entry));
                }
            }
        }
        if !is_priv {
            problems.push(format!("{}: skipped as roll-up destination (archive is shared)", row.name));
            continue;
        }
        let chunks = shard_chunks(c, &row.name)
            .with_context(|| format!("reading search index status of archive {}", row.name))?;
        let state = ShardState { name: row.name.clone(), chunks };
        private_shards.insert(row.name.clone());
        all_private_shards.push(state.clone());
        if !row.archived {
            open_for_new_shards.push(state);
        }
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
    // (update in place, preserving retained prefix and checking CHUNKS_MAX) or
    // an open unarchived private/new shard respecting `split_at` and `CHUNKS_MAX`.
    // In automatic mode, `CHATS_PER_RUN_MAX` bounds actionable (converted) chats
    // so empty/interim-only chats never stall forward progress past chat 256.
    let mut kinds = BTreeSet::new();
    kinds.insert(Kind::Chat);
    let mut plan: BTreeMap<String, Vec<Session>> = BTreeMap::new();
    let mut new_shards_planned: Vec<(String, String, String)> = Vec::new();
    let mut simulated_open = open_for_new_shards.clone();
    let mut simulated_all: BTreeMap<String, u64> = all_private_shards.iter().map(|s| (s.name.clone(), s.chunks)).collect();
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
        if let Some((orig_shard, orig_entry)) = existing_info {
            if !private_shards.contains(orig_shard) {
                problems.push(format!("{}: existing snapshot lives in non-private archive {orig_shard}; skipping to avoid cross-shard duplicate", chat.name));
                continue;
            }
            match read_archive_json::<Session>(c, orig_shard, &session::session_path(&key)) {
                Ok(Some(prev_sess)) => {
                    sess = chat_rollup::merge_retained_prefix(&prev_sess, sess);
                }
                Ok(None) => {}
                Err(e) => {
                    problems.push(format!("{}: could not read existing snapshot from {orig_shard} ({e:#}); skipping to avoid prefix loss", chat.name));
                    continue;
                }
            }
            if let Ok((new_entry, _)) = sess.filed() {
                if new_entry.sha256 == orig_entry.sha256 {
                    unchanged += 1;
                    continue;
                }
            }
        }

        let est_chunks = chat_rollup::estimate_session_chunks(&sess);
        let target_key = if let Some((orig_shard, _)) = existing_info {
            let mut cur_chunks = simulated_all.get(orig_shard).copied().unwrap_or(CHUNKS_MAX);
            let source_path = session::session_path(&key);
            // If adding the full replacement estimate would exceed `CHUNKS_MAX` (or
            // `/search/sources` was already loaded for this shard), subtract the
            // verified indexed chunk count of every planned replacement on this
            // shard (`0` when absent), so multi-replacement batches fit cleanly up
            // to 50,000 while missing sources never overshoot.
            let prev_indexed = if indexed_source_chunks.contains_key(orig_shard) || cur_chunks.saturating_add(est_chunks) > CHUNKS_MAX {
                let by_source = indexed_source_chunks
                    .entry(orig_shard.clone())
                    .or_insert_with(|| shard_source_chunks(c, orig_shard).unwrap_or_default());
                if let Some(earlier) = uncredited_replacements.remove(orig_shard) {
                    let earlier_credit: u64 = earlier.iter().filter_map(|p| by_source.get(p).copied()).sum();
                    cur_chunks = cur_chunks.saturating_sub(earlier_credit);
                    if let Some(slot) = simulated_all.get_mut(orig_shard) {
                        *slot = cur_chunks;
                    }
                    if let Some(st) = simulated_open.iter_mut().find(|s| s.name == *orig_shard) {
                        st.chunks = cur_chunks;
                    }
                }
                by_source.get(&source_path).copied().unwrap_or(0)
            } else {
                uncredited_replacements.entry(orig_shard.clone()).or_default().push(source_path);
                0
            };
            let next_chunks = cur_chunks.saturating_sub(prev_indexed).saturating_add(est_chunks);
            if next_chunks > CHUNKS_MAX {
                problems.push(format!(
                    "{}: updating in place on {orig_shard} would exceed the {CHUNKS_MAX}-chunk hard ceiling; skipping to avoid cross-shard duplicate",
                    chat.name
                ));
                continue;
            }
            if let Some(slot) = simulated_all.get_mut(orig_shard) {
                *slot = next_chunks;
            }
            if let Some(st) = simulated_open.iter_mut().find(|s| s.name == *orig_shard) {
                st.chunks = next_chunks;
            }
            orig_shard.clone()
        } else {
            let mut choice = chat_rollup::pick_archive_shard(&simulated_open, None, split_at);
            if let ShardChoice::Existing(ref cur_name) = choice {
                if let Some(st) = simulated_open.iter().find(|s| s.name == *cur_name) {
                    if st.chunks > 0 && (st.chunks.saturating_add(est_chunks) >= split_at || st.chunks.saturating_add(est_chunks) > CHUNKS_MAX) {
                        let (label, title) = next_shard_identity(all_private_shards.len() + new_shards_planned.len());
                        choice = ShardChoice::CreateNew { label, title };
                    }
                }
            } else {
                // Number new shards across ALL private shards (including archived ones)
                // so a fresh shard never reuses an existing shard's title.
                let (label, title) = next_shard_identity(all_private_shards.len() + new_shards_planned.len());
                choice = ShardChoice::CreateNew { label, title };
            }
            match choice {
                ShardChoice::Existing(name) => {
                    if let Some(st) = simulated_open.iter_mut().find(|s| s.name == name) {
                        st.chunks = st.chunks.saturating_add(est_chunks);
                    }
                    if let Some(slot) = simulated_all.get_mut(&name) {
                        *slot = slot.saturating_add(est_chunks);
                    }
                    name
                }
                ShardChoice::CreateNew { label, title } => {
                    let placeholder = format!("(would create {label})");
                    simulated_open.push(ShardState { name: placeholder.clone(), chunks: est_chunks });
                    simulated_all.insert(placeholder.clone(), est_chunks);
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
                let (label, _) = next_shard_identity(all_private_shards.len());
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
        total_added += written.added;
        total_updated += written.updated;
        total_unchanged += written.unchanged;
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
        } else {
            updated_shards.push(ShardState { name: archive, chunks: after_chunks });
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
                let (label, _) = next_shard_identity(updated_shards.len());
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
