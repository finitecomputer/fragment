//! `fragment session rollup` (FIN-1116, Phase 2): bundles quiet Fragment chats
//! into personal `kind = "sessions"` Archive shards (`session-archive/1`),
//! splitting to a fresh shard when an existing shard reaches `split_at` chunks
//! (default `CHUNKS_SPLIT = 25_000`), and indexes them into the shard's
//! `SearchIndex` DO through `session::search::sync`.
//!
//! Email-style snapshot rule: each member's roll-up reads only chats they
//! currently belong to and snapshots them into their own private Archive shard;
//! leaving a shared chat stops future roll-ups without deleting what they
//! already saw. Agents run this acting for their owner (`FRAGMENT_FOR`).

use std::collections::{BTreeMap, BTreeSet};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use fragment_core::chat_rollup::{self, ChatRecord, ShardChoice, ShardState, Speaker};
use fragment_core::session::{self, Kind};
use fragment_proto::{Author, ChannelPage, CreateFragment, Created, FragmentKind, FragmentList, IdentityKind, MemberList, Role};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{search, usage, Spool};
use crate::api::Client;

/// Maximum channel pages fetched per chat during roll-up (bounded loop).
const CHANNEL_PAGES_MAX: usize = 500;
/// Maximum chats rolled up in a single invocation (bounded loop).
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

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn shard_chunks(c: &Client, archive: &str) -> u64 {
    let Ok(req) = c.get(&format!("/api/f/{archive}/search/status")) else { return 0 };
    c.call_as::<IndexStatus>(req).map_or(0, |s| s.chunks)
}

fn read_chat_records(c: &Client, chat: &str) -> Result<Vec<ChatRecord>> {
    let mut after: i64 = 0;
    let mut out: Vec<ChatRecord> = Vec::new();
    for _ in 0..CHANNEL_PAGES_MAX {
        let page: ChannelPage = c.call_as(c.get(&format!("/api/f/{chat}/channels/chat?after={after}"))?)?;
        let count = page.records.len();
        for rec in page.records {
            let body: Value = serde_json::from_str(rec.body.get()).unwrap_or(Value::Null);
            let author = match rec.author {
                Some(Author::Code) => Some("code".to_string()),
                _ => None,
            };
            out.push(ChatRecord { seq: rec.seq, at: rec.at, principal: rec.principal, author, body });
        }
        if !page.more || count == 0 || page.next <= after {
            break;
        }
        after = page.next;
    }
    Ok(out)
}

fn read_speakers(c: &Client, chat: &str) -> BTreeMap<String, Speaker> {
    let mut out = BTreeMap::new();
    let Ok(req) = c.get(&format!("/api/f/{chat}/members")) else { return out };
    let Ok(list) = c.call_as::<MemberList>(req) else { return out };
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
    out
}

fn create_shard(c: &Client, label: &str, title: &str) -> Result<String> {
    let body = CreateFragment {
        name: String::new(),
        label: Some(label.to_string()),
        visibility: None,
        template: Some(session::TEMPLATE.to_string()),
        title: Some(title.to_string()),
        agent: None,
    };
    let made: Created = c.call_as(c.post_json("/api/fragments", &body)?)?;
    Ok(made.name)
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
    let list: FragmentList = c.call_as(c.get("/api/fragments")?)?;
    let mut picked = chat_rollup::select_quiet_chats(&list.fragments, now_ms(), idle_days, &resolved_only);
    picked.truncate(CHATS_PER_RUN_MAX);

    let mut owned_archives: Vec<String> = list
        .fragments
        .iter()
        .filter(|f| f.kind == FragmentKind::Sessions && (f.role == Role::Owner || f.owned) && !f.archived)
        .map(|f| f.name.clone())
        .collect();
    owned_archives.sort();
    let shards: Vec<ShardState> = owned_archives.iter().map(|name| ShardState { name: name.clone(), chunks: shard_chunks(c, name) }).collect();
    let choice = chat_rollup::pick_archive_shard(&shards, None, split_at);

    let mut kinds = BTreeSet::new();
    kinds.insert(Kind::Chat);
    let mut spool = Spool::new(kinds)?;
    let mut chats_converted = 0usize;
    let mut skipped_empty = 0usize;
    let mut problems = Vec::new();

    for chat in &picked {
        let records = match read_chat_records(c, &chat.name) {
            Ok(r) => r,
            Err(e) => {
                problems.push(format!("{}: could not read chat records ({e:#})", chat.name));
                continue;
            }
        };
        let speakers = read_speakers(c, &chat.name);
        let Some(sess) = chat_rollup::chat_to_session(&chat.name, chat.title.as_deref(), &records, &speakers) else {
            skipped_empty += 1;
            continue;
        };
        if spool.add(sess).with_context(|| format!("spooling {}", chat.name))? {
            chats_converted += 1;
        }
    }

    if dry_run || chats_converted == 0 {
        let (archive, made) = match &choice {
            ShardChoice::Existing(name) => (name.clone(), false),
            ShardChoice::CreateNew { label, .. } => (format!("(would create {label})"), true),
        };
        let refused = std::mem::take(&mut spool.refused);
        return Ok(RolledUp {
            dry_run,
            idle_days,
            split_at,
            chats_considered: picked.len(),
            chats_converted,
            skipped_empty,
            archive,
            made,
            shards,
            added: 0,
            updated: 0,
            unchanged: 0,
            refused,
            problems,
            search: search::Searched::Skipped { why: if dry_run { "dry run".into() } else { "no quiet chats to roll up".into() } },
        });
    }

    let (archive, made) = match choice {
        ShardChoice::Existing(name) => (name, false),
        ShardChoice::CreateNew { label, title } => (create_shard(c, &label, &title)?, true),
    };
    let written = super::write(c, &archive, &spool)?;
    let search = search::sync(c, &archive, &spool);
    let refused = std::mem::take(&mut spool.refused);
    let mut updated_shards = shards;
    let after_chunks = shard_chunks(c, &archive);
    if let Some(s) = updated_shards.iter_mut().find(|s| s.name == archive) {
        s.chunks = after_chunks;
    } else {
        updated_shards.push(ShardState { name: archive.clone(), chunks: after_chunks });
    }
    Ok(RolledUp {
        dry_run: false,
        idle_days,
        split_at,
        chats_considered: picked.len(),
        chats_converted,
        skipped_empty,
        archive,
        made,
        shards: updated_shards,
        added: written.added,
        updated: written.updated,
        unchanged: written.unchanged,
        refused,
        problems,
        search,
    })
}

pub fn print(r: &RolledUp) {
    if r.dry_run {
        println!(
            "dry-run: {} quiet chats found ({} indexable, {} empty) -> {} (split-at {} chunks)",
            r.chats_considered, r.chats_converted, r.skipped_empty, r.archive, r.split_at
        );
        return;
    }
    let verb = if r.made { "created" } else { "updated" };
    println!(
        "{verb} {}: {} added, {} updated, {} unchanged ({} quiet chats considered, {} empty)",
        r.archive, r.added, r.updated, r.unchanged, r.chats_considered, r.skipped_empty
    );
    match &r.search {
        search::Searched::Skipped { why } => eprintln!("search: skipped ({why})"),
        search::Searched::Written { written, unchanged, unresolved, left_out, refused_count, .. } => {
            println!("search: {written} indexed, {unchanged} unchanged, {unresolved} unresolved, {left_out} left out, {refused_count} refused");
        }
    }
    for p in &r.problems {
        eprintln!("warning: {p}");
    }
}
