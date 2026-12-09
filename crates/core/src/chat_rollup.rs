//! Quiet-chat roll-up into personal Session Archive shards (FIN-1116, Phase 2).
//!
//! Pure logic with zero I/O:
//! - Converts a Fragment chat fragment's `chat` channel records into the
//!   existing `session-archive/1` `Session` shape (`origin = "fragment"`),
//!   skipping `interim: true` agent chatter, non-message control records
//!   (`stop`, `steer`, prompt answers), and empty bodies so rolled-up chats
//!   reuse `session_search` Q+A turn indexing and the Session Archive reader
//!   with zero format duplication.
//! - Preserves archived prefix messages when a chat channel's retention cap
//!   has pruned older records (`merge_retained_prefix`).
//! - Selects quiet chats (`preview_at` older than `idle_days`, or explicitly
//!   named).
//! - Picks an owned Archive shard below `split_at` (default `CHUNKS_SPLIT =
//!   25_000`), creating `"Session Archive"`, `"Session Archive 2"`, … when
//!   existing shards reach the split threshold.

use std::collections::{BTreeMap, BTreeSet};

use fragment_proto::{FragmentKind, ListedFragment};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::embed;
use crate::searchable;
use crate::session::{self, FileLeft, Kind, Message, Session};
use crate::session_search;

/// Origin name for Fragment live chats rolled into a person's Session Archive.
pub const ORIGIN: &str = "fragment";
/// Reader generation for Fragment chat roll-ups.
pub const READER: u32 = 1;
/// Advisory split threshold per Archive shard (`cell/src/search_index.rs` `CHUNKS_SPLIT`).
pub const CHUNKS_SPLIT_DEFAULT: u64 = 25_000;
/// Hard chunk ceiling per Archive shard (`cell/src/search_index.rs` `CHUNKS_MAX`).
pub const CHUNKS_MAX: u64 = 50_000;
/// Default inactivity window (in days) before a chat is considered quiet.
pub const IDLE_DAYS_DEFAULT: u64 = 14;
const MS_PER_DAY: i64 = 86_400_000;
/// Default token window used when a host omits `max_input_tokens` from
/// `/search/status` (matches `embed::MAX_INPUT_TOKENS_DEFAULT`).
const ESTIMATE_WINDOW_TOKENS: u32 = embed::MAX_INPUT_TOKENS_DEFAULT;

/// One record from `GET /api/f/{chat}/channels/chat`.
#[derive(Debug, Clone, Deserialize)]
pub struct ChatRecord {
    pub seq: i64,
    pub at: i64,
    #[serde(default)]
    pub principal: String,
    #[serde(default)]
    pub author: Option<String>,
    pub body: Value,
}

/// Resolved role and display name for one chat participant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Speaker {
    pub is_agent: bool,
    pub name: String,
}

/// One owned private `kind = "sessions"` archive shard and its current capacity usage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShardState {
    pub name: String,
    pub chunks: u64,
    #[serde(default)]
    pub sessions: usize,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub media_files: usize,
}

fn is_zero_usize(n: &usize) -> bool {
    *n == 0
}

impl ShardState {
    /// Total files the archive holds (sessions + media + known kind indexes + manifest),
    /// matching `cli/src/session/mod.rs`'s `FILES_MAX` check.
    pub fn files_held(&self) -> usize {
        self.sessions
            .saturating_add(self.media_files)
            .saturating_add(Kind::KNOWN.len())
            .saturating_add(1)
    }

    /// Whether this shard still has capacity for at least one new conversation.
    pub fn has_new_slot(&self, split_at: u64) -> bool {
        self.chunks < split_at
            && self.sessions < session::SESSIONS_MAX
            && self.bytes < session::ARCHIVE_MAX_BYTES
            && self.files_held() < session::FILES_MAX
    }

    /// Whether a new conversation requiring `est_chunks` search chunks and
    /// `sess_bytes` serialized + media bytes fits on this shard without exceeding
    /// `split_at` (when non-empty), `CHUNKS_MAX`, `SESSIONS_MAX`,
    /// `ARCHIVE_MAX_BYTES`, or `FILES_MAX`.
    pub fn can_fit_new(&self, est_chunks: u64, sess_bytes: u64, split_at: u64) -> bool {
        let Some(next_sessions) = self.sessions.checked_add(1).filter(|&n| n <= session::SESSIONS_MAX) else {
            return false;
        };
        if self.bytes.checked_add(sess_bytes).is_none_or(|b| b > session::ARCHIVE_MAX_BYTES) {
            return false;
        }
        let next_files = next_sessions
            .saturating_add(self.media_files)
            .saturating_add(Kind::KNOWN.len())
            .saturating_add(1);
        if next_files > session::FILES_MAX {
            return false;
        }
        let next_chunks = self.chunks.saturating_add(est_chunks);
        let is_empty = self.chunks == 0 && self.sessions == 0;
        if is_empty {
            next_chunks <= CHUNKS_MAX
        } else {
            self.chunks < split_at && next_chunks < split_at && next_chunks <= CHUNKS_MAX
        }
    }

    /// Whether updating an existing conversation in place on this shard
    /// (replacing `old_bytes` with `new_bytes`, resulting in `next_chunks`)
    /// stays within the shard's hard ceilings.
    pub fn can_fit_update(&self, next_chunks: u64, old_bytes: u64, new_bytes: u64) -> bool {
        let next_bytes = self.bytes.saturating_sub(old_bytes).saturating_add(new_bytes);
        next_chunks <= CHUNKS_MAX
            && self.sessions <= session::SESSIONS_MAX
            && next_bytes <= session::ARCHIVE_MAX_BYTES
            && self.files_held() <= session::FILES_MAX
    }
}

/// Returns the `(label, title)` pair for the next shard when `total_existing`
/// private archive shards already exist (including archived/planned ones).
pub fn next_shard_identity(total_existing: usize) -> (String, String) {
    if total_existing == 0 {
        (session::LABEL.to_string(), session::TITLE.to_string())
    } else {
        let next = total_existing + 1;
        (format!("{}-{next}", session::LABEL), format!("{} {next}", session::TITLE))
    }
}

/// Which Archive shard a roll-up batch writes into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShardChoice {
    Existing(String),
    CreateNew { label: String, title: String },
}

/// Selects quiet Fragment chats eligible for roll-up into a person's personal
/// Archive shards.
///
/// - When `only` is non-empty, returns the `FragmentKind::Chat` fragments whose
///   `name` is listed in `only` (oldest activity first, then name).
/// - Otherwise returns blessed chat-template (`chat_release`) `FragmentKind::Chat`
///   fragments with `preview_at` at or before `now_ms - idle_days * 86_400_000`
///   (oldest activity first), skipping connector chats whose relayed records
///   have different speaker semantics.
pub fn select_quiet_chats(fragments: &[ListedFragment], now_ms: i64, idle_days: u64, only: &[String]) -> Vec<ListedFragment> {
    let cutoff = now_ms.saturating_sub(i64::try_from(idle_days).unwrap_or(i64::MAX / MS_PER_DAY).saturating_mul(MS_PER_DAY));
    let filter: BTreeSet<&str> = only.iter().map(String::as_str).collect();
    let mut picked: Vec<ListedFragment> = fragments
        .iter()
        .filter(|f| f.kind == FragmentKind::Chat)
        .filter(|f| {
            if !filter.is_empty() {
                filter.contains(f.name.as_str())
            } else {
                f.chat_release && f.preview_at.is_some_and(|at| at <= cutoff)
            }
        })
        .cloned()
        .collect();
    picked.sort_by(|a, b| a.preview_at.unwrap_or(0).cmp(&b.preview_at.unwrap_or(0)).then_with(|| a.name.cmp(&b.name)));
    picked
}

/// Picks the Archive shard for a chat or batch:
/// 1. If `existing_shard` is named and still within hard ceilings, update it
///    in place (even if past `split_at`, so an already-archived chat is never
///    duplicated into a second shard).
/// 2. Otherwise pick the newest (last by name) existing shard that still has
///    capacity (`chunks < split_at`, `sessions < SESSIONS_MAX`,
///    `bytes < ARCHIVE_MAX_BYTES`, `files_held() < FILES_MAX`).
/// 3. Otherwise create a fresh personal Archive shard (`Session Archive`,
///    `Session Archive 2`, `Session Archive 3`, …).
pub fn pick_archive_shard(shards: &[ShardState], existing_shard: Option<&str>, split_at: u64) -> ShardChoice {
    if let Some(name) = existing_shard {
        if shards.iter().any(|s| {
            s.name == name
                && s.chunks < CHUNKS_MAX
                && s.sessions <= session::SESSIONS_MAX
                && s.bytes <= session::ARCHIVE_MAX_BYTES
                && s.files_held() <= session::FILES_MAX
        }) {
            return ShardChoice::Existing(name.to_string());
        }
    }
    if let Some(open) = shards.iter().rev().find(|s| s.has_new_slot(split_at)) {
        return ShardChoice::Existing(open.name.clone());
    }
    let (label, title) = next_shard_identity(shards.len());
    ShardChoice::CreateNew { label, title }
}

/// Picks an open Archive shard that can fit a new conversation of
/// `(est_chunks, sess_bytes)` without exceeding chunk, session-count, byte, or
/// file limits (accounting for sessions already stored or planned on each
/// shard), or proposes a new shard numbered from `total_existing`.
pub fn pick_archive_shard_for_new(
    shards: &[ShardState],
    est_chunks: u64,
    sess_bytes: u64,
    split_at: u64,
    total_existing: usize,
) -> ShardChoice {
    if let Some(open) = shards.iter().rev().find(|s| s.can_fit_new(est_chunks, sess_bytes, split_at)) {
        return ShardChoice::Existing(open.name.clone());
    }
    let (label, title) = next_shard_identity(total_existing);
    ShardChoice::CreateNew { label, title }
}

fn is_agent_record(rec: &ChatRecord, speakers: &BTreeMap<String, Speaker>) -> bool {
    // Platform-stamped author always takes precedence over body heuristics.
    match rec.author.as_deref() {
        Some("code" | "platform" | "person") => return false,
        Some("agent") => return true,
        _ => {}
    }
    if rec.body.get("turn").and_then(Value::as_str).is_some() {
        return true;
    }
    speakers.get(&rec.principal).is_some_and(|s| s.is_agent)
}

/// Returns true when a raw `chat` channel record body produces indexable
/// conversation content (not `interim: true`, not a control record, not empty).
pub fn is_indexable_body(body: &Value) -> bool {
    extract_body(body).is_some()
}

/// Converts a Fragment chat's `chat` channel records into a `session-archive/1`
/// `Session`, or `None` when the chat has no indexable messages.
///
/// - Skips `interim: true` agent narration, non-message control records
///   (`stop`, `steer`, prompt answers), and empty bodies.
/// - Uses the platform-stamped `Author::Agent` (falling back to body `turn`
///   and current membership for unstamped legacy records) so removed agents
///   and failed member lookups never misattribute agent replies as user text.
/// - Preserves attachment names via `files_left` (`not-moved`).
/// - In multi-person rooms (2+ distinct human speakers), prefixes human
///   messages with `<Speaker>: ` so attribution survives in search snippets.
pub fn chat_to_session(chat_name: &str, title: Option<&str>, records: &[ChatRecord], speakers: &BTreeMap<String, Speaker>) -> Option<Session> {
    let mut ordered: Vec<&ChatRecord> = records.iter().collect();
    ordered.sort_by_key(|r| r.seq);

    let human_principals: BTreeSet<&str> = ordered
        .iter()
        .filter(|r| extract_body(&r.body).is_some())
        .filter(|r| r.author.as_deref() != Some("code") && r.author.as_deref() != Some("platform"))
        .filter(|r| !is_agent_record(r, speakers))
        .filter(|r| !r.principal.is_empty())
        .map(|r| r.principal.as_str())
        .collect();
    let multi_person = human_principals.len() > 1;

    let mut messages: Vec<Message> = Vec::new();
    let mut primary_agent: Option<String> = None;
    let mut started_ms: Option<i64> = None;
    let mut ended_ms: Option<i64> = None;

    for rec in ordered {
        let Some((raw_text, files_left)) = extract_body(&rec.body) else {
            continue;
        };
        let speaker = speakers.get(&rec.principal);
        let is_code = rec.author.as_deref() == Some("code") || rec.author.as_deref() == Some("platform");
        let is_agent = is_agent_record(rec, speakers);
        let role = if is_agent { "assistant" } else { "user" };
        if is_agent && primary_agent.is_none() {
            primary_agent = speaker.map(|s| s.name.clone()).filter(|n| !n.trim().is_empty());
        }
        let text = match (raw_text, multi_person && !is_agent, is_code) {
            (Some(t), _, true) => Some(format!("App: {t}")),
            (Some(t), true, false) => {
                let who = speaker.map(|s| s.name.as_str()).filter(|n| !n.trim().is_empty()).unwrap_or("Person");
                Some(format!("{who}: {t}"))
            }
            (other, _, _) => other,
        };
        if text.is_none() && files_left.is_empty() {
            continue;
        }
        started_ms = Some(started_ms.map_or(rec.at, |cur| cur.min(rec.at)));
        ended_ms = Some(ended_ms.map_or(rec.at, |cur| cur.max(rec.at)));
        messages.push(Message {
            role: role.to_string(),
            at: session::iso(rec.at as f64 / 1000.0),
            text,
            files_left,
            seq: Some(rec.seq),
            ..Message::default()
        });
    }

    if messages.is_empty() {
        return None;
    }

    let raw = Session {
        format: session::FORMAT.to_string(),
        id: chat_name.to_string(),
        origin: ORIGIN.to_string(),
        reader: READER,
        kind: Kind::Chat,
        agent: primary_agent,
        title: title.unwrap_or("").trim().to_string(),
        source: Some("fragment".to_string()),
        with: None,
        model: None,
        started_at: started_ms.and_then(|ms| session::iso(ms as f64 / 1000.0)),
        ended_at: ended_ms.and_then(|ms| session::iso(ms as f64 / 1000.0)),
        parts: Vec::new(),
        messages,
    };
    Some(raw.normalized())
}

fn same_message(a: &Message, b: &Message) -> bool {
    a.role == b.role && a.at == b.at && a.text == b.text && a.files_left == b.files_left
}

/// Preserves earlier archived messages when a chat channel's retention cap
/// has aged out the beginning of the conversation:
/// - When messages carry monotonic channel `seq` numbers, keeps every archived
///   message strictly before `fresh`'s first `seq` (exact even across identical
///   text/timestamps or speaker re-labelling).
/// - For legacy snapshots without `seq`, matches the longest exact overlap
///   suffix of `existing` against a prefix of `fresh`, falling back to messages
///   strictly earlier than `fresh`'s first timestamp so re-labelled messages are
///   never duplicated.
pub fn merge_retained_prefix(existing: &Session, mut fresh: Session) -> Session {
    if fresh.messages.is_empty() {
        return existing.clone().normalized();
    }
    if existing.messages.is_empty() {
        return fresh.normalized();
    }
    let fresh_first_at = fresh.messages.iter().find_map(|m| m.at.as_deref()).or(fresh.started_at.as_deref());
    let prefix: Vec<Message> = if let Some(fresh_first_seq) = fresh
        .messages
        .first()
        .and_then(|m| m.seq)
        .filter(|_| existing.messages.iter().any(|m| m.seq.is_some()))
    {
        if let Some(exact_cut) = existing.messages.iter().position(|m| m.seq == Some(fresh_first_seq)) {
            // Exact sequence match in `existing`: every preceding message (including
            // any legacy `seq: None` prefix sharing the same timestamp) strictly
            // predates `fresh_first_seq`.
            existing.messages[..exact_cut].to_vec()
        } else if existing.messages.iter().any(|m| m.seq.is_some_and(|s| s < fresh_first_seq)) {
            // At least one sequenced message in `existing` strictly predates
            // `fresh_first_seq`, so every preceding message (including any
            // legacy `seq: None` prefix sharing the same timestamp) predates it too.
            let cut = existing
                .messages
                .iter()
                .position(|m| m.seq.is_some_and(|s| s >= fresh_first_seq))
                .unwrap_or(existing.messages.len());
            existing.messages[..cut].to_vec()
        } else {
            existing
                .messages
                .iter()
                .take_while(|m| m.seq.is_none() && fresh_first_at.is_some_and(|first| m.at.as_deref().is_some_and(|at| at < first)))
                .cloned()
                .collect()
        }
    } else {
        // Legacy fallback for snapshots written before `Message::seq`.
        let max_k = existing.messages.len().min(fresh.messages.len());
        let mut overlap = 0usize;
        for k in (1..=max_k).rev() {
            let ex_tail = &existing.messages[existing.messages.len() - k..];
            let fr_head = &fresh.messages[..k];
            if ex_tail.iter().zip(fr_head.iter()).all(|(a, b)| same_message(a, b)) {
                overlap = k;
                break;
            }
        }
        if overlap > 0 {
            existing.messages[..existing.messages.len() - overlap].to_vec()
        } else if let Some(fresh_first) = fresh_first_at {
            existing
                .messages
                .iter()
                .filter(|m| m.at.as_deref().is_some_and(|at| at < fresh_first))
                .cloned()
                .collect()
        } else {
            Vec::new()
        }
    };
    if prefix.is_empty() {
        return fresh.normalized();
    }
    let mut combined = prefix;
    combined.extend(fresh.messages);
    fresh.messages = combined;
    if let (Some(old_start), Some(new_start)) = (&existing.started_at, &fresh.started_at) {
        if old_start < new_start {
            fresh.started_at = Some(old_start.clone());
        }
    } else if fresh.started_at.is_none() {
        fresh.started_at = existing.started_at.clone();
    }
    if fresh.agent.is_none() {
        fresh.agent = existing.agent.clone();
    }
    fresh.normalized()
}

/// Estimates how many `SearchIndex` chunks `session` will produce using the
/// default deployment chunking window (512 tokens, no document prefix).
pub fn estimate_session_chunks(session: &Session) -> u64 {
    estimate_session_chunks_with(session, ESTIMATE_WINDOW_TOKENS, None)
}

/// Estimates how many `SearchIndex` chunks `session` will produce using the
/// same `session_search` section builder and chunker the server runs for the
/// deployment's configured `max_input_tokens` window and optional
/// `document_prefix`.
pub fn estimate_session_chunks_with(session: &Session, max_input_tokens: u32, document_prefix: Option<&str>) -> u64 {
    let Ok(key) = session::key(&session.origin, &session.id) else {
        return 1;
    };
    let window = max_input_tokens.clamp(embed::MAX_INPUT_TOKENS_MIN, embed::MAX_INPUT_TOKENS_MAX);
    let indexed = session_search::upsert_of(&session::session_path(&key), "estimate", session);
    let count = searchable::chunked(&indexed.upsert, window, document_prefix).len() as u64;
    count.max(1)
}

fn extract_body(body: &Value) -> Option<(Option<String>, Vec<FileLeft>)> {
    if let Some(s) = body.as_str() {
        let trimmed = s.trim();
        return (!trimmed.is_empty()).then(|| (Some(trimmed.to_string()), Vec::new()));
    }
    let obj = body.as_object()?;
    if let Some(kind) = obj.get("kind").and_then(Value::as_str) {
        if kind != "message" {
            return None;
        }
    }
    if obj.get("interim").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let text = obj.get("text").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let files_left: Vec<FileLeft> = obj
        .get("attachments")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|a| a.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()))
        .map(|name| FileLeft { name: name.to_string(), why: FileLeft::NOT_MOVED.to_string() })
        .collect();
    if text.is_none() && files_left.is_empty() {
        return None;
    }
    Some((text, files_left))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_search;
    use fragment_proto::Role;
    use serde_json::json;

    #[test]
    fn chat_to_session_skips_interim_and_controls_and_indexes_via_session_search() {
        let mut speakers = BTreeMap::new();
        speakers.insert("npub1maya".into(), Speaker { is_agent: false, name: "Maya".into() });
        speakers.insert("npub1juniper".into(), Speaker { is_agent: true, name: "Juniper".into() });
        let records = vec![
            ChatRecord { seq: 1, at: 1_700_000_000_000, principal: "npub1maya".into(), author: Some("person".into()), body: json!({ "text": "Can we ship Thursday?", "attachments": [{ "name": "plan.pdf" }] }) },
            ChatRecord { seq: 2, at: 1_700_000_001_000, principal: "npub1juniper".into(), author: Some("agent".into()), body: json!({ "text": "Checking...", "turn": "t1", "interim": true }) },
            ChatRecord { seq: 3, at: 1_700_000_002_000, principal: "npub1maya".into(), author: Some("person".into()), body: json!({ "kind": "stop", "turn": "t1" }) },
            ChatRecord { seq: 4, at: 1_700_000_003_000, principal: "npub1juniper".into(), author: Some("agent".into()), body: json!({ "text": "Friday — translation arrives Thursday night.", "turn": "t1" }) },
        ];
        let s = chat_to_session("launch--a1b2", Some("Launch plan"), &records, &speakers).expect("produces a session");
        assert_eq!(s.origin, "fragment");
        assert_eq!(s.id, "launch--a1b2");
        assert_eq!(s.agent.as_deref(), Some("Juniper"));
        assert_eq!(s.messages.len(), 2);
        assert_eq!(s.messages[0].role, "user");
        assert_eq!(s.messages[0].files_left.len(), 1);
        assert_eq!(s.messages[1].role, "assistant");

        let (entry, bytes) = s.filed().expect("files into session-archive/1");
        assert_eq!(entry.key, "fragment-launch--a1b2");
        let indexed = session_search::upsert_of(&session::session_path(&entry.key), &entry.sha256, &s);
        assert_eq!(indexed.upsert.sections.len(), 1);
        assert!(indexed.upsert.sections[0].text.contains("Can we ship Thursday?"));
        assert!(indexed.upsert.sections[0].text.contains("translation arrives Thursday night"));
        assert!(!indexed.upsert.sections[0].text.contains("Checking..."));
        assert!(!bytes.is_empty());
        assert!(estimate_session_chunks(&s) >= 1);
    }

    #[test]
    fn chat_to_session_preserves_removed_agent_role_from_author_stamp_and_turn() {
        let speakers = BTreeMap::new(); // simulates removed agent or failed members read
        let records = vec![
            ChatRecord { seq: 1, at: 1_700_000_000_000, principal: "npub1maya".into(), author: Some("person".into()), body: json!({ "text": "Deploy status?", "turn": "spoof" }) },
            ChatRecord { seq: 2, at: 1_700_000_001_000, principal: "npub1gone_agent".into(), author: Some("agent".into()), body: json!({ "text": "Green on preview." }) },
            ChatRecord { seq: 3, at: 1_700_000_002_000, principal: "npub1legacy_agent".into(), author: None, body: json!({ "text": "Legacy turn reply.", "turn": "t2" }) },
        ];
        let s = chat_to_session("ops--a1b2", None, &records, &speakers).expect("produces a session");
        assert_eq!(s.messages.len(), 3);
        assert_eq!(s.messages[0].role, "user");
        assert_eq!(s.messages[1].role, "assistant");
        assert_eq!(s.messages[2].role, "assistant");
    }

    #[test]
    fn merge_retained_prefix_keeps_archived_head_when_channel_pruned() {
        let speakers = BTreeMap::new();
        let full = vec![
            ChatRecord { seq: 1, at: 1_700_000_000_000, principal: "npub1maya".into(), author: Some("person".into()), body: json!({ "text": "First ancient question" }) },
            ChatRecord { seq: 2, at: 1_700_000_010_000, principal: "npub1agent".into(), author: Some("agent".into()), body: json!({ "text": "First answer" }) },
        ];
        let existing = chat_to_session("long--a1b2", Some("Long"), &full, &speakers).unwrap();

        let pruned_tail = vec![
            ChatRecord { seq: 2, at: 1_700_000_010_000, principal: "npub1agent".into(), author: Some("agent".into()), body: json!({ "text": "First answer" }) },
            ChatRecord { seq: 3, at: 1_700_000_020_000, principal: "npub1maya".into(), author: Some("person".into()), body: json!({ "text": "Later follow-up" }) },
        ];
        let fresh = chat_to_session("long--a1b2", Some("Long"), &pruned_tail, &speakers).unwrap();
        let merged = merge_retained_prefix(&existing, fresh);
        assert_eq!(merged.messages.len(), 3);
        assert_eq!(merged.messages[0].text.as_deref(), Some("First ancient question"));
        assert_eq!(merged.messages[1].text.as_deref(), Some("First answer"));
        assert_eq!(merged.messages[2].text.as_deref(), Some("Later follow-up"));
        assert_eq!(merged.started_at, existing.started_at);

        // Same-millisecond seq 1 & seq 2 must still preserve seq 1 when seq 1 is pruned!
        let same_ms_existing = chat_to_session(
            "same--a1b2",
            None,
            &[
                ChatRecord { seq: 1, at: 1_700_000_000_000, principal: "npub1maya".into(), author: Some("person".into()), body: json!({ "text": "Msg 1" }) },
                ChatRecord { seq: 2, at: 1_700_000_000_000, principal: "npub1agent".into(), author: Some("agent".into()), body: json!({ "text": "Msg 2" }) },
            ],
            &speakers,
        )
        .unwrap();
        let same_ms_tail = chat_to_session(
            "same--a1b2",
            None,
            &[
                ChatRecord { seq: 2, at: 1_700_000_000_000, principal: "npub1agent".into(), author: Some("agent".into()), body: json!({ "text": "Msg 2" }) },
                ChatRecord { seq: 3, at: 1_700_000_001_000, principal: "npub1maya".into(), author: Some("person".into()), body: json!({ "text": "Msg 3" }) },
            ],
            &speakers,
        )
        .unwrap();
        let same_ms_merged = merge_retained_prefix(&same_ms_existing, same_ms_tail);
        assert_eq!(
            same_ms_merged.messages.iter().filter_map(|m| m.text.as_deref()).collect::<Vec<_>>(),
            vec!["Msg 1", "Msg 2", "Msg 3"]
        );

        // Identical text and identical millisecond timestamp across seqs 1..=4 (A11):
        // seq identity preserves all 4 without collapsing adjacent duplicates.
        let dup_existing = chat_to_session(
            "dup--a1b2",
            None,
            &[
                ChatRecord { seq: 1, at: 1_700_000_000_000, principal: "npub1maya".into(), author: Some("person".into()), body: json!({ "text": "ping" }) },
                ChatRecord { seq: 2, at: 1_700_000_000_000, principal: "npub1maya".into(), author: Some("person".into()), body: json!({ "text": "ping" }) },
                ChatRecord { seq: 3, at: 1_700_000_000_000, principal: "npub1maya".into(), author: Some("person".into()), body: json!({ "text": "ping" }) },
            ],
            &speakers,
        )
        .unwrap();
        let dup_fresh = chat_to_session(
            "dup--a1b2",
            None,
            &[
                ChatRecord { seq: 2, at: 1_700_000_000_000, principal: "npub1maya".into(), author: Some("person".into()), body: json!({ "text": "ping" }) },
                ChatRecord { seq: 3, at: 1_700_000_000_000, principal: "npub1maya".into(), author: Some("person".into()), body: json!({ "text": "ping" }) },
                ChatRecord { seq: 4, at: 1_700_000_000_000, principal: "npub1maya".into(), author: Some("person".into()), body: json!({ "text": "ping" }) },
            ],
            &speakers,
        )
        .unwrap();
        let dup_merged = merge_retained_prefix(&dup_existing, dup_fresh);
        assert_eq!(dup_merged.messages.len(), 4);
        assert_eq!(dup_merged.messages.iter().map(|m| m.seq).collect::<Vec<_>>(), vec![Some(1), Some(2), Some(3), Some(4)]);

        // Speaker re-labelling when a second person joins (F21 / A11): must never duplicate seq 1.
        let mut two_speakers = speakers.clone();
        two_speakers.insert("npub1maya".into(), Speaker { is_agent: false, name: "Maya".into() });
        two_speakers.insert("npub1bob".into(), Speaker { is_agent: false, name: "Bob".into() });
        let relabel_existing = chat_to_session(
            "relabel--a1b2",
            None,
            &[
                ChatRecord { seq: 1, at: 1_700_000_000_000, principal: "npub1maya".into(), author: Some("person".into()), body: json!({ "text": "Can we ship Thursday?" }) },
                ChatRecord { seq: 2, at: 1_700_000_001_000, principal: "npub1agent".into(), author: Some("agent".into()), body: json!({ "text": "Yes." }) },
            ],
            &speakers,
        )
        .unwrap();
        let relabel_fresh = chat_to_session(
            "relabel--a1b2",
            None,
            &[
                ChatRecord { seq: 1, at: 1_700_000_000_000, principal: "npub1maya".into(), author: Some("person".into()), body: json!({ "text": "Can we ship Thursday?" }) },
                ChatRecord { seq: 2, at: 1_700_000_001_000, principal: "npub1agent".into(), author: Some("agent".into()), body: json!({ "text": "Yes." }) },
                ChatRecord { seq: 3, at: 1_700_000_002_000, principal: "npub1bob".into(), author: Some("person".into()), body: json!({ "text": "Agreed." }) },
            ],
            &two_speakers,
        )
        .unwrap();
        let relabel_merged = merge_retained_prefix(&relabel_existing, relabel_fresh.clone());
        assert_eq!(relabel_merged.messages.len(), 3);
        assert_eq!(relabel_merged.messages[0].text.as_deref(), Some("Maya: Can we ship Thursday?"));

        // Legacy snapshot without `seq` also never duplicates re-labelled first message.
        let mut legacy_existing = relabel_existing.clone();
        for m in &mut legacy_existing.messages {
            m.seq = None;
        }
        let legacy_merged = merge_retained_prefix(&legacy_existing, relabel_fresh);
        assert_eq!(legacy_merged.messages.len(), 3);

        // Mixed legacy (seq: None) + sequenced messages sharing the same timestamp (A41):
        // when msg 2 (seq=2) proves msg 1 predates fresh_first_seq=3, preserve BOTH 1 and 2.
        let mut mixed_existing = chat_to_session(
            "mixed--a1b2",
            None,
            &[
                ChatRecord { seq: 1, at: 1_700_000_000_000, principal: "npub1maya".into(), author: Some("person".into()), body: json!({ "text": "Legacy 1" }) },
                ChatRecord { seq: 2, at: 1_700_000_000_000, principal: "npub1agent".into(), author: Some("agent".into()), body: json!({ "text": "Seq 2" }) },
                ChatRecord { seq: 3, at: 1_700_000_000_000, principal: "npub1maya".into(), author: Some("person".into()), body: json!({ "text": "Seq 3" }) },
            ],
            &speakers,
        )
        .unwrap();
        mixed_existing.messages[0].seq = None;
        let mixed_fresh = chat_to_session(
            "mixed--a1b2",
            None,
            &[
                ChatRecord { seq: 3, at: 1_700_000_000_000, principal: "npub1maya".into(), author: Some("person".into()), body: json!({ "text": "Seq 3" }) },
                ChatRecord { seq: 4, at: 1_700_000_000_000, principal: "npub1agent".into(), author: Some("agent".into()), body: json!({ "text": "Seq 4" }) },
            ],
            &speakers,
        )
        .unwrap();
        let mixed_merged = merge_retained_prefix(&mixed_existing, mixed_fresh);
        assert_eq!(
            mixed_merged.messages.iter().filter_map(|m| m.text.as_deref()).collect::<Vec<_>>(),
            vec!["Legacy 1", "Seq 2", "Seq 3", "Seq 4"]
        );

        // Exact-match case (A41): [legacy, 2, 3] + fresh [2, 3, 4] at identical timestamp keeps legacy.
        let mixed_exact_fresh = chat_to_session(
            "mixed--a1b2",
            None,
            &[
                ChatRecord { seq: 2, at: 1_700_000_000_000, principal: "npub1agent".into(), author: Some("agent".into()), body: json!({ "text": "Seq 2" }) },
                ChatRecord { seq: 3, at: 1_700_000_000_000, principal: "npub1maya".into(), author: Some("person".into()), body: json!({ "text": "Seq 3" }) },
                ChatRecord { seq: 4, at: 1_700_000_000_000, principal: "npub1agent".into(), author: Some("agent".into()), body: json!({ "text": "Seq 4" }) },
            ],
            &speakers,
        )
        .unwrap();
        let mixed_exact_merged = merge_retained_prefix(&mixed_existing, mixed_exact_fresh);
        assert_eq!(
            mixed_exact_merged.messages.iter().filter_map(|m| m.text.as_deref()).collect::<Vec<_>>(),
            vec!["Legacy 1", "Seq 2", "Seq 3", "Seq 4"]
        );
    }

    #[test]
    fn chat_to_session_prefixes_speakers_in_multi_person_rooms() {
        let mut speakers = BTreeMap::new();
        speakers.insert("npub1maya".into(), Speaker { is_agent: false, name: "Maya".into() });
        speakers.insert("npub1bob".into(), Speaker { is_agent: false, name: "Bob".into() });
        speakers.insert("npub1juniper".into(), Speaker { is_agent: true, name: "Juniper".into() });
        let records = vec![
            ChatRecord { seq: 1, at: 1_700_000_000_000, principal: "npub1maya".into(), author: Some("person".into()), body: json!({ "text": "Are we ready?" }) },
            ChatRecord { seq: 2, at: 1_700_000_001_000, principal: "npub1bob".into(), author: Some("person".into()), body: json!({ "text": "Waiting on translation." }) },
            ChatRecord { seq: 3, at: 1_700_000_002_000, principal: "npub1juniper".into(), author: Some("agent".into()), body: json!({ "text": "Arrives Thursday.", "turn": "t1" }) },
        ];
        let s = chat_to_session("team--a1b2", None, &records, &speakers).expect("produces a session");
        assert_eq!(s.messages[0].text.as_deref(), Some("Maya: Are we ready?"));
        assert_eq!(s.messages[1].text.as_deref(), Some("Bob: Waiting on translation."));
        assert_eq!(s.messages[2].text.as_deref(), Some("Arrives Thursday."));
    }

    #[test]
    fn pick_archive_shard_updates_in_place_below_hard_cap_and_splits_new_chats() {
        let shard = |name: &str, chunks: u64, sessions: usize, bytes: u64| ShardState {
            name: name.into(),
            chunks,
            sessions,
            bytes,
            media_files: 0,
        };
        assert_eq!(
            pick_archive_shard(&[], None, 25_000),
            ShardChoice::CreateNew { label: "sessions".into(), title: "Session Archive".into() }
        );
        let one = vec![shard("sessions--a1b2", 12_000, 100, 100_000)];
        assert_eq!(pick_archive_shard(&one, None, 25_000), ShardChoice::Existing("sessions--a1b2".into()));

        // Existing chat past split_at still updates in place while below CHUNKS_MAX (no cross-shard dupes)
        let full = vec![shard("sessions--a1b2", 25_000, 100, 100_000)];
        assert_eq!(pick_archive_shard(&full, Some("sessions--a1b2"), 25_000), ShardChoice::Existing("sessions--a1b2".into()));
        // A NEW chat (existing_shard = None) splits to shard 2
        assert_eq!(
            pick_archive_shard(&full, None, 25_000),
            ShardChoice::CreateNew { label: "sessions-2".into(), title: "Session Archive 2".into() }
        );
        // Existing chat on a shard at CHUNKS_MAX moves to an open/new shard
        let maxed = vec![shard("sessions--a1b2", CHUNKS_MAX, 100, 100_000)];
        assert_eq!(
            pick_archive_shard(&maxed, Some("sessions--a1b2"), 25_000),
            ShardChoice::CreateNew { label: "sessions-2".into(), title: "Session Archive 2".into() }
        );

        let two = vec![
            shard("sessions--a1b2", 25_000, 100, 100_000),
            shard("sessions-2--c3d4", 4_000, 50, 50_000),
        ];
        assert_eq!(pick_archive_shard(&two, None, 25_000), ShardChoice::Existing("sessions-2--c3d4".into()));
    }

    #[test]
    fn pick_archive_shard_for_new_enforces_session_count_byte_and_file_limits() {
        // 18,000 one-chunk conversations: below 25,000-chunk split threshold,
        // but already at SESSIONS_MAX -> must create a new shard.
        let at_sessions_max = vec![ShardState {
            name: "sessions--a1b2".into(),
            chunks: session::SESSIONS_MAX as u64,
            sessions: session::SESSIONS_MAX,
            bytes: (session::SESSIONS_MAX as u64) * 512,
            media_files: 0,
        }];
        assert_eq!(
            pick_archive_shard(&at_sessions_max, None, CHUNKS_SPLIT_DEFAULT),
            ShardChoice::CreateNew { label: "sessions-2".into(), title: "Session Archive 2".into() }
        );
        assert_eq!(
            pick_archive_shard_for_new(&at_sessions_max, 1, 512, CHUNKS_SPLIT_DEFAULT, 1),
            ShardChoice::CreateNew { label: "sessions-2".into(), title: "Session Archive 2".into() }
        );

        // Near ARCHIVE_MAX_BYTES: a chat whose bytes exceed remaining room splits to a new shard.
        let near_bytes_max = vec![ShardState {
            name: "sessions--a1b2".into(),
            chunks: 500,
            sessions: 500,
            bytes: session::ARCHIVE_MAX_BYTES - 1_000,
            media_files: 0,
        }];
        assert_eq!(
            pick_archive_shard_for_new(&near_bytes_max, 1, 1_000, CHUNKS_SPLIT_DEFAULT, 1),
            ShardChoice::Existing("sessions--a1b2".into())
        );
        assert_eq!(
            pick_archive_shard_for_new(&near_bytes_max, 1, 1_001, CHUNKS_SPLIT_DEFAULT, 1),
            ShardChoice::CreateNew { label: "sessions-2".into(), title: "Session Archive 2".into() }
        );

        // Near FILES_MAX due to media files: splits before exceeding export file cap.
        let at_files_max = vec![ShardState {
            name: "sessions--a1b2".into(),
            chunks: 1_000,
            sessions: 10_000,
            bytes: 10_000_000,
            media_files: session::FILES_MAX - 10_000 - Kind::KNOWN.len() - 1,
        }];
        assert_eq!(
            pick_archive_shard_for_new(&at_files_max, 1, 512, CHUNKS_SPLIT_DEFAULT, 1),
            ShardChoice::CreateNew { label: "sessions-2".into(), title: "Session Archive 2".into() }
        );

        // Brand-new empty shard still accepts a first conversation when split_at == 1.
        let empty = vec![ShardState { name: "sessions--a1b2".into(), chunks: 0, sessions: 0, bytes: 0, media_files: 0 }];
        assert_eq!(
            pick_archive_shard_for_new(&empty, 1, 512, 1, 1),
            ShardChoice::Existing("sessions--a1b2".into())
        );
    }

    #[test]
    fn select_quiet_chats_filters_by_idle_window_chat_release_or_explicit_names() {
        let row = |name: &str, kind: FragmentKind, chat_release: bool, preview_at: Option<i64>| {
            let mut f: ListedFragment = serde_json::from_value(json!({ "name": name, "role": "owner" })).unwrap();
            f.kind = kind;
            f.role = Role::Owner;
            f.chat_release = chat_release;
            f.preview_at = preview_at;
            f
        };
        let now = 20 * MS_PER_DAY;
        let list = vec![
            row("quiet--a1b2", FragmentKind::Chat, true, Some(2 * MS_PER_DAY)),
            row("connector--b2c3", FragmentKind::Chat, false, Some(2 * MS_PER_DAY)),
            row("active--c3d4", FragmentKind::Chat, true, Some(18 * MS_PER_DAY)),
            row("empty--e5f6", FragmentKind::Chat, true, None),
            row("brain--g7h8", FragmentKind::Brain, false, Some(MS_PER_DAY)),
        ];
        let quiet = select_quiet_chats(&list, now, 14, &[]);
        assert_eq!(quiet.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), vec!["quiet--a1b2"]);

        let explicit = select_quiet_chats(&list, now, 14, &["active--c3d4".into()]);
        assert_eq!(explicit.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), vec!["active--c3d4"]);
    }
}
