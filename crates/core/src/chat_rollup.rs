//! Quiet-chat roll-up into personal Session Archive shards (FIN-1116, Phase 2).
//!
//! Pure logic with zero I/O:
//! - Converts a Fragment chat fragment's `chat` channel records into the
//!   existing `session-archive/1` `Session` shape (`origin = "fragment"`),
//!   skipping `interim: true` agent chatter, non-message control records
//!   (`stop`, `steer`, prompt answers), and empty bodies so rolled-up chats
//!   reuse `session_search` Q+A turn indexing and the Session Archive reader
//!   with zero format duplication.
//! - Selects quiet chats (`preview_at` older than `idle_days`, or explicitly
//!   named).
//! - Picks an owned Archive shard below `split_at` (default `CHUNKS_SPLIT =
//!   25_000`), creating `"Session Archive"`, `"Session Archive 2"`, … when
//!   existing shards reach the split threshold.

use std::collections::{BTreeMap, BTreeSet};

use fragment_proto::{FragmentKind, ListedFragment};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::session::{self, FileLeft, Kind, Message, Session};

/// Origin name for Fragment live chats rolled into a person's Session Archive.
pub const ORIGIN: &str = "fragment";
/// Reader generation for Fragment chat roll-ups.
pub const READER: u32 = 1;
/// Advisory split threshold per Archive shard (`cell/src/search_index.rs` `CHUNKS_SPLIT`).
pub const CHUNKS_SPLIT_DEFAULT: u64 = 25_000;
/// Default inactivity window (in days) before a chat is considered quiet.
pub const IDLE_DAYS_DEFAULT: u64 = 14;
const MS_PER_DAY: i64 = 86_400_000;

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

/// One owned `kind = "sessions"` archive shard and its current `SearchIndex` chunk count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShardState {
    pub name: String,
    pub chunks: u64,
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
///   `name` is listed in `only` (preserving deterministic name order).
/// - Otherwise returns `FragmentKind::Chat` fragments with `preview_at` at or
///   before `now_ms - idle_days * 86_400_000` (oldest activity first).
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
                f.preview_at.is_some_and(|at| at <= cutoff)
            }
        })
        .cloned()
        .collect();
    picked.sort_by(|a, b| a.preview_at.unwrap_or(0).cmp(&b.preview_at.unwrap_or(0)).then_with(|| a.name.cmp(&b.name)));
    picked
}

/// Picks the Archive shard for a roll-up batch:
/// 1. If `existing_shard` is named and still below `split_at`, update it in place.
/// 2. Otherwise pick the newest (last by name) existing shard below `split_at`.
/// 3. Otherwise create a fresh personal Archive shard (`Session Archive`,
///    `Session Archive 2`, `Session Archive 3`, …).
pub fn pick_archive_shard(shards: &[ShardState], existing_shard: Option<&str>, split_at: u64) -> ShardChoice {
    if let Some(name) = existing_shard {
        if shards.iter().any(|s| s.name == name && s.chunks < split_at) {
            return ShardChoice::Existing(name.to_string());
        }
    }
    if let Some(open) = shards.iter().rev().find(|s| s.chunks < split_at) {
        return ShardChoice::Existing(open.name.clone());
    }
    if shards.is_empty() {
        ShardChoice::CreateNew { label: session::LABEL.to_string(), title: session::TITLE.to_string() }
    } else {
        let next = shards.len() + 1;
        ShardChoice::CreateNew { label: format!("{}-{next}", session::LABEL), title: format!("{} {next}", session::TITLE) }
    }
}

/// Converts a Fragment chat's `chat` channel records into a `session-archive/1`
/// `Session`, or `None` when the chat has no indexable messages.
///
/// - Skips `interim: true` agent narration, non-message control records
///   (`stop`, `steer`, prompt answers), and empty bodies.
/// - Preserves attachment names via `files_left` (`not-moved`).
/// - In multi-person rooms (2+ distinct human speakers), prefixes human
///   messages with `<Speaker>: ` so attribution survives in search snippets.
pub fn chat_to_session(chat_name: &str, title: Option<&str>, records: &[ChatRecord], speakers: &BTreeMap<String, Speaker>) -> Option<Session> {
    let mut ordered: Vec<&ChatRecord> = records.iter().collect();
    ordered.sort_by_key(|r| r.seq);

    let human_principals: BTreeSet<&str> = ordered
        .iter()
        .filter(|r| r.author.as_deref() != Some("code"))
        .filter(|r| !speakers.get(&r.principal).is_some_and(|s| s.is_agent))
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
        let is_code = rec.author.as_deref() == Some("code");
        let is_agent = !is_code && speaker.is_some_and(|s| s.is_agent);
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
            ChatRecord { seq: 1, at: 1_700_000_000_000, principal: "npub1maya".into(), author: None, body: json!({ "text": "Can we ship Thursday?", "attachments": [{ "name": "plan.pdf" }] }) },
            ChatRecord { seq: 2, at: 1_700_000_001_000, principal: "npub1juniper".into(), author: None, body: json!({ "text": "Checking...", "turn": "t1", "interim": true }) },
            ChatRecord { seq: 3, at: 1_700_000_002_000, principal: "npub1maya".into(), author: None, body: json!({ "kind": "stop", "turn": "t1" }) },
            ChatRecord { seq: 4, at: 1_700_000_003_000, principal: "npub1juniper".into(), author: None, body: json!({ "text": "Friday — translation arrives Thursday night.", "turn": "t1" }) },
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
    }

    #[test]
    fn chat_to_session_prefixes_speakers_in_multi_person_rooms() {
        let mut speakers = BTreeMap::new();
        speakers.insert("npub1maya".into(), Speaker { is_agent: false, name: "Maya".into() });
        speakers.insert("npub1bob".into(), Speaker { is_agent: false, name: "Bob".into() });
        speakers.insert("npub1juniper".into(), Speaker { is_agent: true, name: "Juniper".into() });
        let records = vec![
            ChatRecord { seq: 1, at: 1_700_000_000_000, principal: "npub1maya".into(), author: None, body: json!({ "text": "Are we ready?" }) },
            ChatRecord { seq: 2, at: 1_700_000_001_000, principal: "npub1bob".into(), author: None, body: json!({ "text": "Waiting on translation." }) },
            ChatRecord { seq: 3, at: 1_700_000_002_000, principal: "npub1juniper".into(), author: None, body: json!({ "text": "Arrives Thursday.", "turn": "t1" }) },
        ];
        let s = chat_to_session("team--a1b2", None, &records, &speakers).expect("produces a session");
        assert_eq!(s.messages[0].text.as_deref(), Some("Maya: Are we ready?"));
        assert_eq!(s.messages[1].text.as_deref(), Some("Bob: Waiting on translation."));
        assert_eq!(s.messages[2].text.as_deref(), Some("Arrives Thursday."));
    }

    #[test]
    fn pick_archive_shard_splits_cleanly_at_threshold() {
        assert_eq!(
            pick_archive_shard(&[], None, 25_000),
            ShardChoice::CreateNew { label: "sessions".into(), title: "Session Archive".into() }
        );
        let one = vec![ShardState { name: "sessions--a1b2".into(), chunks: 12_000 }];
        assert_eq!(pick_archive_shard(&one, None, 25_000), ShardChoice::Existing("sessions--a1b2".into()));

        let full = vec![ShardState { name: "sessions--a1b2".into(), chunks: 25_000 }];
        assert_eq!(
            pick_archive_shard(&full, Some("sessions--a1b2"), 25_000),
            ShardChoice::CreateNew { label: "sessions-2".into(), title: "Session Archive 2".into() }
        );

        let two = vec![
            ShardState { name: "sessions--a1b2".into(), chunks: 25_000 },
            ShardState { name: "sessions-2--c3d4".into(), chunks: 4_000 },
        ];
        assert_eq!(pick_archive_shard(&two, None, 25_000), ShardChoice::Existing("sessions-2--c3d4".into()));
    }

    #[test]
    fn select_quiet_chats_filters_by_idle_window_or_explicit_names() {
        let row = |name: &str, kind: FragmentKind, preview_at: Option<i64>| {
            let mut f: ListedFragment = serde_json::from_value(json!({ "name": name, "role": "owner" })).unwrap();
            f.kind = kind;
            f.role = Role::Owner;
            f.preview_at = preview_at;
            f
        };
        let now = 20 * MS_PER_DAY;
        let list = vec![
            row("quiet--a1b2", FragmentKind::Chat, Some(2 * MS_PER_DAY)),
            row("active--c3d4", FragmentKind::Chat, Some(18 * MS_PER_DAY)),
            row("empty--e5f6", FragmentKind::Chat, None),
            row("brain--g7h8", FragmentKind::Brain, Some(MS_PER_DAY)),
        ];
        let quiet = select_quiet_chats(&list, now, 14, &[]);
        assert_eq!(quiet.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), vec!["quiet--a1b2"]);

        let explicit = select_quiet_chats(&list, now, 14, &["active--c3d4".into()]);
        assert_eq!(explicit.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), vec!["active--c3d4"]);
    }
}
