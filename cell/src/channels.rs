//! Channels (docs/MODEL.md): append-only, ordered, per-fragment logs. The
//! platform writes `events` (the audit trail) and `ops` (one record per
//! applied mutation); mutations publish to the app channels their
//! fragment.json declares. Clients read: a page at a time over the API, or
//! live from a cursor over the fragment's `__live` socket.
//!
//! A channel fragment.json declares with a `post` role takes posts (decision
//! R18): the platform appends a member's record for them, with no
//! app code (a chat needs no worker). A post is checked as a call is (the
//! role, the public call budget, the id), bounded as a record is, keyed by
//! its poster and id as a mutation is, and reaches sockets, subscriptions,
//! and triggers as a mutation's record does (`post`). Such a channel keeps
//! its newest `limits::POSTED_KEPT` records, as `events` and `ops` keep
//! theirs (`append`): the oldest go, with their posts' keys.
//!
//! A mutation's effects are applied after the facet commits it. Before it
//! calls the facet, the supervisor records the mutation as pending: its
//! ledger id, operation, principal, and depth are the supervisor's own
//! facts, never read back from the app's tables (which the app can write).
//! The row's `seq` is the run: the facet stores it beside its ledger row,
//! and it keys the run's effects (`<ledger id>#<run>`, index), so applying
//! them again (a retry after a passing failure, or the sweep after a crash
//! between the facet's commit and the supervisor's) appends nothing twice,
//! while the same id run again after the ledger forgot it is a new run
//! with keys of its own. The `ops` record is written last, in the same
//! step that drops the pending row.
//!
//! The effects are decoded and checked here before any is applied
//! (`fragment_core::effects`). A refusal is for good: all of the
//! mutation's effects are dropped, `events` says why, and the mutation
//! still counts as applied, so one bad effect never blocks the app. A
//! passing failure (code.storage, the delivery queue) leaves the row
//! pending, and the alarm tries it again later. A try again appends no
//! record twice, and for a record an earlier try appended it writes no
//! delivery twice but starts whatever of its triggered runs did not start
//! (`published`).

use std::collections::BTreeMap;
use std::sync::Arc;

/// Both channel doors use the same cursors. Backwards reads never accept
/// `after` too: silently choosing one could skip a page of history.
pub(crate) fn page_query(url: &url::Url) -> CellResult<(i64, Option<i64>, usize)> {
    let get = |key: &str| url.query_pairs().find(|(k, _)| k == key).map(|(_, v)| v.into_owned());
    let after = get("after");
    let before = get("before");
    if after.is_some() && before.is_some() {
        return Err(CellError::invalid("choose after or before, not both"));
    }
    let cursor = |value: String| -> CellResult<i64> {
        value.parse::<i64>().ok().filter(|n| *n >= 0).ok_or_else(|| CellError::invalid("a channel cursor must be a nonnegative integer"))
    };
    let after = after.map(cursor).transpose()?.unwrap_or(0);
    let before = before.map(cursor).transpose()?;
    let limit = get("limit").map(|v| v.parse::<usize>().map_err(|_| CellError::invalid("limit must be an integer"))).transpose()?.unwrap_or(limits::CHANNEL_PAGE);
    Ok((after, before, limit))
}

use fragment_core::permit::{self, Action, Standing};
use fragment_core::effects::{self, Effect};
use fragment_core::mandate::{self, Mandate};
use fragment_core::{door, npub};
use fragment_proto::{
    limits, unkept_raw, valid_channel_name, valid_op_id, Author, ChannelDecl, ChannelNewest, ChannelPage, ChannelRecord, ErrorCode, IdentityKind, PostRecord, Posted, PostsHeld, PostsHeldAsk, PutDraft,
    Role, BUILTIN_CHANNELS, POST_KIND,
};
use futures_util::lock::{Mutex, OwnedMutexGuard};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{json, Value};
use worker::*;

use crate::error::{CellError, CellResult};
use crate::fragment::calls::DoorCheck;
use crate::fragment::{decide, json_response, Caller, Facts, FragmentCell, MetaKey};
use crate::js;

/// The `meta` row of a postable channel's running total of body bytes
/// (`posted_bytes`).
fn posted_key(channel: &str) -> String {
    format!("{}:{channel}", MetaKey::PostedBytes.key())
}

/// Records one read of a page takes from storage at a time (at most
/// 6.4 MiB of bodies), so a page cut by its bytes reads little past them.
const PAGE_READ_BATCH: usize = 100;
/// Due pending mutations one sweep settles.
const SWEEP_ROWS: i64 = 64;
/// Mutations waiting for their effects; past this, new mutations are
/// refused until they drain.
const PENDING_MAX: u64 = 10_000;
/// A passing failure tries again after 10 s, the wait doubling up to an
/// hour, at most 60 times: about two days in all.
const RETRY_FIRST_MS: i64 = 10_000;
const RETRY_WAIT_MAX_MS: i64 = 3_600_000;
const TRIES_MAX: i64 = 60;

/// The wait before try number `tries` (from 1).
const fn retry_after_ms(tries: i64) -> i64 {
    let mut wait = RETRY_FIRST_MS;
    let mut i = 1;
    while i < tries && wait < RETRY_WAIT_MAX_MS {
        wait *= 2;
        i += 1;
    }
    if wait > RETRY_WAIT_MAX_MS {
        RETRY_WAIT_MAX_MS
    } else {
        wait
    }
}

/// How long a passing failure is tried again, in all: a retry of a post,
/// a mutation's effects or a publish comes within it.
pub(crate) const fn retry_horizon_ms() -> i64 {
    let mut total = 0;
    let mut tries = 1;
    while tries <= TRIES_MAX {
        total += retry_after_ms(tries);
        tries += 1;
    }
    total
}

// A late try must still find what its first try left: the keys that make
// a commit or a push happen once, and the facet's ledger row.
const _: () = assert!(retry_horizon_ms() < crate::files::WRITES_KEPT_MS);
const _: () = assert!(retry_horizon_ms() < crate::ops::LEDGER_KEPT_MS);

/// A post's record is the one effect of its key (`post_key`).
const POST_INDEX: i64 = 0;
/// A post is a call from outside, as a mutation called from outside is
/// (depth 0): the runs its record triggers are one hop deeper, as that
/// mutation's records' are.
const POST_TRIGGERS_DEPTH: u32 = 1;

// A post's retry within the horizon finds the runs its first try started.
const _: () = assert!(retry_horizon_ms() < limits::RUN_RETENTION_MS);

/// What keys a post: its poster and their id (`ops::callers_id`: with the
/// asker an agent posts for), for as long as its record is kept. A
/// mutation's effects are keyed `<ledger id>#<run>`, so the two never meet.
fn post_key(principal: &str, other: Option<&str>, id: &str) -> String {
    format!("post:{}", crate::ops::callers_id(principal, other, id))
}

/// A mutation the supervisor recorded before the facet ran it, not yet settled.
#[derive(Debug, Clone)]
pub(crate) struct Pending {
    /// The run: new for each run of the ledger id, stored by the facet with its row.
    pub seq: i64,
    /// `<principal>/<the caller's operation id>`: the facet's ledger key.
    pub ledger_id: String,
    pub op: String,
    pub principal: String,
    /// How deep in a chain of triggered runs the mutation ran.
    pub depth: u32,
    /// Passing failures so far.
    pub tries: i64,
    /// The app code that ran it (its loader id), as installed when it began:
    /// what its records are stamped by (`code_author`). `None` on a row
    /// from before the stamp.
    pub code: Option<String>,
}

impl Pending {
    /// What keys this run's effects: its records, its commit, its pushes, its `ops` record.
    pub fn key(&self) -> String {
        format!("{}#{}", self.ledger_id, self.seq)
    }

    /// The caller's operation id.
    fn id(&self) -> &str {
        self.ledger_id.split_once('/').map_or(self.ledger_id.as_str(), |(_, id)| id)
    }
}

const PENDING_COLUMNS: &str = "seq, ledger_id, op, principal, depth, tries, code";

fn pending_of(r: &Value) -> Pending {
    Pending {
        seq: r["seq"].as_i64().expect("pending.seq is INTEGER"),
        ledger_id: r["ledger_id"].as_str().expect("pending.ledger_id is TEXT").to_string(),
        op: r["op"].as_str().expect("pending.op is TEXT").to_string(),
        principal: r["principal"].as_str().expect("pending.principal is TEXT").to_string(),
        depth: r["depth"].as_u64().and_then(|d| u32::try_from(d).ok()).expect("pending.depth is a small INTEGER"),
        tries: r["tries"].as_i64().expect("pending.tries is INTEGER"),
        code: r["code"].as_str().map(str::to_string),
    }
}

/// How a committed run settled.
pub(crate) enum Settled {
    Applied,
    /// The platform refused its effects, all of them, for good.
    Refused(String),
}

/// One ledger id held: while it is, no other call or sweep settles it.
pub(crate) struct Held<'a> {
    cell: &'a FragmentCell,
    ledger_id: String,
    guard: Option<OwnedMutexGuard<()>>,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        drop(self.guard.take());
        // The last holder, with no one waiting, takes the entry out, so the
        // map holds only ids in flight.
        let mut settling = self.cell.settling.borrow_mut();
        if settling.get(&self.ledger_id).is_some_and(|lock| Arc::strong_count(lock) == 1) {
            settling.remove(&self.ledger_id);
        }
    }
}

/// A failure that trying again cannot change: the effect's or the input's.
fn is_refusal(code: ErrorCode) -> bool {
    matches!(code, ErrorCode::InvalidRequest | ErrorCode::TooLarge)
}

/// A stored record as its row holds it.
#[derive(Deserialize)]
struct RecordRow {
    channel: String,
    seq: i64,
    at: i64,
    principal: String,
    /// `None` on a record stored before the stamp (Fragment step 11).
    author: Option<String>,
    /// Whose ask the platform wrote it for (a schedule's fire: Fragment
    /// step 15); `None` on any other.
    asker: Option<String>,
    kind: String,
    body: String,
    #[serde(default)]
    op: Option<String>,
}

impl RecordRow {
    /// The body stays the text the cell stored: checked to be JSON (a scan,
    /// no tree built), never parsed into a value only to be written again.
    fn record(self) -> CellResult<ChannelRecord> {
        let body = RawValue::from_string(self.body).map_err(|e| CellError::host(format!("record {}#{}: its stored body is not JSON: {e}", self.channel, self.seq)))?;
        // only `append` writes it, and only a name `Author::parse` reads
        let author = match self.author.as_deref() {
            None => None,
            Some(name) => Some(Author::parse(name).ok_or_else(|| CellError::host(format!("record {}#{}: its stored author {name:?} does not decode", self.channel, self.seq)))?),
        };
        let (schedule, due_at) = if matches!(author, Some(Author::Platform) | None) {
            let op = self.op.as_deref();
            (op.and_then(fragment_core::schedule::id_of_fire_key), op.and_then(fragment_core::schedule::fired_from).map(|(_, due)| due))
        } else {
            (None, None)
        };
        Ok(ChannelRecord { principal: npub::display(&self.principal), author, channel: self.channel, seq: self.seq, at: self.at, kind: self.kind, body, asker: self.asker, schedule, mandate: None, due_at })
    }
}

impl FragmentCell {
    /// Appends a record, as `principal`, written by `author` (the
    /// platform's stamp: what wrote its words, never the caller's say);
    /// `op` = (ledger id, index) makes it idempotent. Answers the record,
    /// or `None` when that (op, index) already exists. The record answered
    /// is the body given, as it was stored: nothing is read back but its
    /// place.
    pub(crate) fn append(&self, channel: &str, principal: &str, author: Author, kind: &str, body: &Value, op: Option<(&str, i64)>) -> CellResult<Option<ChannelRecord>> {
        self.append_asked(channel, (principal, author, None), kind, body, op)
    }

    /// `append`, written by the platform for `asker` (a schedule's fire:
    /// its maker, FIN-720), whose ask the record then names.
    pub(crate) fn append_asked(&self, channel: &str, by: (&str, Author, Option<&str>), kind: &str, body: &Value, op: Option<(&str, i64)>) -> CellResult<Option<ChannelRecord>> {
        self.append_with(channel, by, (None, None), kind, body, op)
    }

    /// `append`, its words said on the ask `carried` names (an agent's post
    /// on someone's proven ask: `records.carried`), kept in the same step,
    /// so the asks it hands (asks.rs) and an agent of the same owner's it
    /// asks here (`mandated`) carry it on (FIN-615, PR 16a).
    fn append_with(&self, channel: &str, (principal, author, asker): (&str, Author, Option<&str>), (carried, subject): (Option<&str>, Option<&str>), kind: &str, body: &Value, op: Option<(&str, i64)>) -> CellResult<Option<ChannelRecord>> {
        assert!(author != Author::Other, "the platform stamps an author it knows");
        assert!(asker.is_none() || author == Author::Platform, "only the platform writes a record for someone's ask");
        let now = js::now_ms();
        let (op_id, idx) = match op {
            Some((id, i)) => (SqlStorageValue::from(id), SqlStorageValue::Integer(i)),
            None => (SqlStorageValue::Null, SqlStorageValue::Null),
        };
        // a body serde_json will not keep as raw JSON (fragment_proto::RESERVED_KEY)
        // is refused, whoever wrote it, before anything is written
        let raw = serde_json::value::to_raw_value(body).map_err(|e| CellError::invalid(format!("a record's body: {}", unkept_raw(&e))))?;
        // retention: the built-in channels keep their newest records; those
        // people may post to, their newest by count and by bytes (a post's
        // key goes with its record). Its declaration is read once, here, in
        // the append's own step, and is all it reads of it: an install may
        // land at any await before (a post's, or between a mutation's
        // records), and what a record does follows what is installed as it
        // is appended.
        let declared = if BUILTIN_CHANNELS.contains(&channel) { None } else { self.declared_channel(channel)? };
        let (kept, posted) = match &declared {
            None if BUILTIN_CHANNELS.contains(&channel) => (Some(limits::AUDIT_KEPT), false),
            None => (None, false),
            Some(d) if d.post.is_some() => (Some(self.posted_kept()?), true),
            Some(_) => (None, false),
        };
        let size = i64::try_from(raw.get().len()).expect("a body's length fits i64");
        // its place, taken before any room is made: a channel emptied to fit
        // it (one record near the byte bound) never numbers from 1 again
        let next = self.rows("SELECT COALESCE(MAX(seq), 0) + 1 AS n FROM records WHERE channel = ?", vec![channel.into()])?[0]["n"].as_i64().expect("a seq is an integer");
        // room made before the insert, in its turn, so an append past a bound
        // frees space first; a replay appends nothing, and frees nothing
        let room = match (posted, op) {
            (true, Some((id, i))) if !self.rows("SELECT 1 AS x FROM records WHERE op = ? AND idx = ?", vec![id.into(), SqlStorageValue::Integer(i)])?.is_empty() => None,
            (true, _) => Some(self.make_room(channel, kept.expect("a postable channel keeps a count"), size)?),
            (false, _) => None,
        };
        let rows = self.rows(
            "INSERT INTO records (channel, seq, at, principal, author, asker, carried, kind, body, op, idx, outboxed)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0)
             ON CONFLICT DO NOTHING RETURNING seq",
            vec![
                channel.into(),
                SqlStorageValue::Integer(next),
                SqlStorageValue::Integer(now),
                principal.into(),
                author.as_str().into(),
                asker.map_or(SqlStorageValue::Null, Into::into),
                carried.map_or(SqlStorageValue::Null, Into::into),
                kind.into(),
                raw.get().into(),
                op_id,
                idx,
            ],
        )?;
        let Some(row) = rows.first() else { return Ok(None) };
        let seq = row["seq"].as_i64().expect("records.seq is INTEGER");
        assert!(seq > 0 && seq == next, "a channel's records number from 1, each the next");
        if let Some(bytes) = room {
            let first = self.channel_first(channel)?.expect("the record just appended is kept");
            self.exec(
                "INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                vec![posted_key(channel).into(), format!("{} {first} {seq}", bytes + size).into()],
            )?;
        }
        if let Some(d) = &declared {
            // a message on an app channel goes to its people's search, in
            // this turn, as its read role says (`channel_read_role`'s rule)
            self.log_search(d.read, channel, seq, now, body, subject)?;
            // and, of a kind it lists, to its members' lists (listed.rs)
            self.list_record(channel, d, principal, seq, now, body)?;
            // and, of a kind it keeps the newest of, as its poster's newest
            self.keep_newest(channel, &d.newest, principal, seq, body)?;
        }
        if let Some(kept) = kept.filter(|_| !posted) {
            assert!(kept >= 1, "a channel keeps the record just appended");
            self.exec(
                "DELETE FROM records WHERE channel = ? AND seq <= (SELECT MAX(seq) FROM records WHERE channel = ?) - ?",
                vec![channel.into(), channel.into(), SqlStorageValue::Integer(kept)],
            )?;
        }
        let (schedule, due_at) = if author == Author::Platform {
            let key = op.map(|(id, _)| id);
            (key.and_then(fragment_core::schedule::id_of_fire_key), key.and_then(fragment_core::schedule::fired_from).map(|(_, due)| due))
        } else {
            (None, None)
        };
        let record = ChannelRecord { channel: channel.to_string(), seq, at: now, principal: npub::display(principal), author: Some(author), kind: kind.to_string(), body: raw, asker: asker.map(str::to_string), schedule, mandate: None, due_at };
        // the asks it hands its agents, in this step: someone else's waits
        // for its agent fragment to hold it (asks.rs), told in `published`
        let gated = self.asks_noted(&record)?;
        self.hold_live(&gated);
        self.broadcast_record(&record);
        Ok(Some(record))
    }

    /// A post that answers a question (`permit::answers`) is taken only
    /// from whom the question asks, as themselves (`permit::may_answer`;
    /// docs/api.md, "Questions and answers"), and only of a question its
    /// poster may read (`channel_read_role`, decided as a read of it is,
    /// over the standing the post read): one they may not, one not here
    /// and one asking someone else are one refusal, which tells nothing of
    /// a channel they cannot read. The same post again is the record it
    /// appended (`posted`), whatever became of its question since. Read
    /// with no await before its append. An answer to the platform's own
    /// card (owner_ask.rs) is one it takes while open, in its one shape: that
    /// card and the answer, for `ask_answered` (a retry's too, to finish it).
    #[allow(clippy::too_many_arguments)]
    fn answer_admitted(&self, caller: &Caller, facts: &Facts, standing: Standing, principal: &str, author: Author, key: &str, body: &Value) -> CellResult<Option<(crate::owner_ask::Asked, permit::Answer)>> {
        let Some(question) = permit::answers(body) else { return Ok(None) };
        let question = question.map_err(|why| CellError::invalid(format!("an answer's `answers` {why}")))?;
        if !self.rows("SELECT 1 AS x FROM records WHERE op = ? AND idx = ?", vec![key.into(), SqlStorageValue::Integer(POST_INDEX)])?.is_empty() {
            let ask = self.platform_ask(&question.channel, question.seq)?;
            return Ok(ask.and_then(|a| permit::ask_answer(body, a.what()).ok().filter(|ans| a.answered_as(*ans)).map(|ans| (a, ans))));
        }
        let readable = match self.channel_read_role(&question.channel) {
            Ok(read) => decide(facts.visibility, standing, Action::Read(read)).is_ok(),
            Err(e) if e.code == ErrorCode::NotFound => false,
            Err(e) => return Err(e),
        };
        let asks = if readable { self.asks(&question)? } else { None };
        let acts_for = caller.signed.as_ref().and_then(|s| s.acting_for.as_deref());
        if !permit::may_answer(asks.as_deref(), principal, author, acts_for) {
            return Err(CellError::new(ErrorCode::Forbidden, "a question is answered only by whom it asks, in their own post"));
        }
        match self.platform_ask(&question.channel, question.seq)? {
            Some(ask) => Ok(Some((self.ask_open(&ask, body)?, ask)).map(|(answer, ask)| (ask, answer))),
            None => Ok(None),
        }
    }

    /// Whom the record `question` names asks (its body's `asks`, when a
    /// string): `None` when it asks no one, or is not here (never written,
    /// or no longer kept).
    fn asks(&self, question: &permit::Answers) -> CellResult<Option<String>> {
        #[derive(Deserialize)]
        struct Row {
            asks: Option<String>,
        }
        let rows: Vec<Row> = self.typed(
            "SELECT CASE WHEN json_type(body, '$.asks') = 'text' THEN json_extract(body, '$.asks') END AS asks FROM records WHERE channel = ? AND seq = ?",
            vec![question.channel.as_str().into(), SqlStorageValue::Integer(question.seq)],
        )?;
        Ok(rows.into_iter().next().and_then(|r| r.asks))
    }

    /// A record just appended to `channel`, which keeps each poster's newest
    /// of `kinds` (`ChannelDecl::newest`), in its append's turn: of such a
    /// kind (its body's `kind`), it is its poster's newest of it now, and
    /// past `NEWEST_KEPT_MAX` the channel's newest posted longest ago goes.
    /// One row written, and a delete of at most one: no list fan-out, and
    /// nothing read back of the channel's history.
    fn keep_newest(&self, channel: &str, kinds: &[String], principal: &str, seq: i64, body: &Value) -> CellResult<()> {
        let Some(kind) = body.get("kind").and_then(Value::as_str).filter(|k| kinds.iter().any(|d| d == k)) else { return Ok(()) };
        self.exec(
            "INSERT INTO newest (channel, principal, kind, seq) VALUES (?, ?, ?, ?) ON CONFLICT (channel, principal, kind) DO UPDATE SET seq = excluded.seq",
            vec![channel.into(), principal.into(), kind.into(), SqlStorageValue::Integer(seq)],
        )?;
        self.exec(
            "DELETE FROM newest WHERE channel = ? AND seq NOT IN (SELECT seq FROM newest WHERE channel = ? ORDER BY seq DESC LIMIT ?)",
            vec![channel.into(), channel.into(), SqlStorageValue::Integer(limits::NEWEST_KEPT_MAX as i64)],
        )?;
        Ok(())
    }

    /// Each poster's newest record of each kind `channel` keeps the newest
    /// of (`keep_newest`), the newest first: at most `NEWEST_KEPT_MAX`
    /// rows and records read, each by its key. A record the channel no
    /// longer keeps is none. The caller checked the channel's read role.
    pub(crate) fn channel_newest(&self, channel: &str) -> CellResult<ChannelNewest> {
        let rows: Vec<RecordRow> = self.typed(
            "SELECT r.channel, r.seq, r.at, r.principal, r.author, r.asker, r.kind, r.body, r.op FROM newest n JOIN records r ON r.channel = n.channel AND r.seq = n.seq
             WHERE n.channel = ? ORDER BY n.seq DESC LIMIT ?",
            vec![channel.into(), SqlStorageValue::Integer(limits::NEWEST_KEPT_MAX as i64)],
        )?;
        let records = rows.into_iter().map(RecordRow::record).collect::<CellResult<Vec<_>>>()?;
        assert!(records.len() <= limits::NEWEST_KEPT_MAX, "a channel's newest are bounded");
        Ok(ChannelNewest { channel: channel.to_string(), records })
    }

    /// Makes room in a postable channel for a record of `size` bytes: its
    /// oldest go until, with it, the channel holds at most `kept` records and
    /// `posted_bytes_max` bytes of bodies. Answers the bytes left. The count
    /// is one indexed range delete; the bytes, the oldest one at a time (one
    /// a record appended, once the channel is full), bounded by `kept`.
    fn make_room(&self, channel: &str, kept: i64, size: i64) -> CellResult<i64> {
        assert!(kept >= 1, "a channel keeps the record about to be appended");
        let max = self.posted_bytes_max()?;
        let mut bytes = self.posted_bytes(channel)?;
        let gone = self.rows(
            "DELETE FROM records WHERE channel = ? AND seq <= (SELECT MAX(seq) FROM records WHERE channel = ?) + 1 - ? RETURNING length(CAST(body AS BLOB)) AS n",
            vec![channel.into(), channel.into(), SqlStorageValue::Integer(kept)],
        )?;
        bytes -= gone.iter().filter_map(|r| r["n"].as_i64()).sum::<i64>();
        for _ in 0..kept {
            if bytes + size <= max {
                break;
            }
            let gone = self.rows(
                "DELETE FROM records WHERE channel = ? AND seq = (SELECT MIN(seq) FROM records WHERE channel = ?) RETURNING length(CAST(body AS BLOB)) AS n",
                vec![channel.into(), channel.into()],
            )?;
            // (empty: a record larger than the bound alone is kept alone)
            let Some(n) = gone.first().and_then(|r| r["n"].as_i64()) else { break };
            bytes -= n;
        }
        assert!(bytes >= 0, "a channel's bytes never go below none: {bytes}");
        Ok(bytes)
    }

    /// The bytes of bodies a postable channel holds: its running total
    /// (`posted_key`: "bytes first last"), while it covers the channel's
    /// first and last record as they are; else counted again, once (a total
    /// never kept, or one an older release left behind as it appended and
    /// trimmed).
    fn posted_bytes(&self, channel: &str) -> CellResult<i64> {
        let span = self.rows(fragment_core::retention::POSTED_SPAN_SQL, vec![channel.into(), channel.into(), posted_key(channel).into()])?;
        let (lo, hi) = (span[0]["lo"].as_i64(), span[0]["hi"].as_i64());
        let kept: Vec<i64> = span[0]["kept"].as_str().unwrap_or("").split(' ').filter_map(|n| n.parse().ok()).collect();
        if let ([bytes, first, last], Some(lo), Some(hi)) = (kept.as_slice(), lo, hi) {
            if (*first, *last) == (lo, hi) {
                return Ok(*bytes);
            }
        }
        let n = self.rows("SELECT COALESCE(SUM(length(CAST(body AS BLOB))), 0) AS n FROM records WHERE channel = ?", vec![channel.into()])?;
        Ok(n[0]["n"].as_i64().expect("a sum of lengths is an integer"))
    }

    fn channel_first(&self, channel: &str) -> CellResult<Option<i64>> {
        let rows = self.rows("SELECT MIN(seq) AS n FROM records WHERE channel = ?", vec![channel.into()])?;
        Ok(rows.first().and_then(|r| r["n"].as_i64()))
    }

    /// Bytes of bodies a channel people may post to keeps:
    /// `limits::POSTED_BYTES_MAX`, or fewer a test set (`posted-bytes`, on
    /// fleets with test hooks only).
    pub(crate) fn posted_bytes_max(&self) -> CellResult<i64> {
        if !self.cfg.test_hooks {
            return Ok(limits::POSTED_BYTES_MAX);
        }
        Ok(self.meta(MetaKey::TestPostedBytes)?.and_then(|v| v.parse().ok()).unwrap_or(limits::POSTED_BYTES_MAX))
    }

    /// Records a channel people may post to keeps: `limits::POSTED_KEPT`,
    /// or fewer a test set (`posted-kept`, on fleets with test hooks only).
    pub(crate) fn posted_kept(&self) -> CellResult<i64> {
        if !self.cfg.test_hooks {
            return Ok(limits::POSTED_KEPT);
        }
        Ok(self.meta(MetaKey::TestPostedKept)?.and_then(|v| v.parse().ok()).unwrap_or(limits::POSTED_KEPT))
    }

    /// Who wrote what this fragment's code publishes (an operation's
    /// effect, a job's step), as its record says, from the code that `ran`
    /// it (its loader id): its author's own code speaks for no one
    /// (`Author::Code`). A release's code, unforked and still the code
    /// installed, is the platform's, or, while it is an open door
    /// (`hosted`), that door's. Code that is not known, or that an install
    /// has replaced since it ran, is its author's: the stamp never lends
    /// a release's word to code that may not be the release's.
    pub(crate) fn code_author(&self, ran: Option<&str>, hosted: bool) -> CellResult<Author> {
        let installed = self.installed_code()?;
        let release = ran.is_some_and(|r| door::blessed_template(r).is_some()) && ran == installed.as_deref();
        Ok(match (release, hosted) {
            (true, true) => Author::Door,
            (true, false) => Author::Platform,
            (false, _) => Author::Code,
        })
    }

    /// Appends a keyed record, or finds the one an earlier try of the same
    /// `(key, index)` appended. Answers the record and whether this call
    /// appended it.
    pub(crate) fn append_once(&self, channel: &str, by: (&str, Author, Option<&str>), kind: &str, body: &Value, (key, index): (&str, i64)) -> CellResult<(ChannelRecord, bool)> {
        if let Some(record) = self.append_asked(channel, by, kind, body, Some((key, index)))? {
            return Ok((record, true));
        }
        let rows: Vec<RecordRow> = self.typed(
            "SELECT channel, seq, at, principal, author, asker, kind, body, op FROM records WHERE op = ? AND idx = ?",
            vec![key.into(), SqlStorageValue::Integer(index)],
        )?;
        // the insert conflicted on (op, idx), so a row holds them, and one effect names one channel
        let row = rows.into_iter().next().ok_or_else(|| CellError::host(format!("record ({key}, {index}) conflicted, and no record holds it")))?;
        let record = row.record()?;
        if record.channel != channel {
            return Err(CellError::host(format!("record ({key}, {index}) is on {:?}, not {channel:?}", record.channel)));
        }
        Ok((record, false))
    }

    /// What follows a record, in order. Its deliveries are written to the
    /// outbox in the same step as its append, before anything that can
    /// fail (a record found already appended has them). Then the runs its
    /// channel's triggers start, each once per record (`fire_channel`), so
    /// a try after a failure here starts only what did not start. Sending
    /// the deliveries and starting the runs' Workflows come after the
    /// answer, whatever the triggers did (`later`): a message logged for
    /// search is sent from the alarm, armed then too, so a post waits on
    /// no person's list. Answers the runs.
    pub(crate) async fn published(&self, record: &ChannelRecord, appended: bool, depth: u32, laps: &mut js::Laps) -> CellResult<Vec<i64>> {
        // the asks it handed its agents told first: someone else's reaches
        // its agent only then (asks.rs)
        self.tell_asks().await;
        laps.lap("asks");
        // A retry finds the record appended; its deliveries are written
        // then only if the try that appended it never wrote them (the mark
        // goes with them), so none is lost and none is sent twice.
        if appended || !self.outboxed(record)? {
            self.outbox_record(record)?;
        }
        laps.lap("outbox");
        let fired = self.fire_channel(record, depth).await;
        laps.lap("fire");
        self.later();
        fired
    }

    /// Drops audit records older than their retention (from the alarm).
    pub(crate) fn trim_audit(&self) -> CellResult<()> {
        self.exec(
            "DELETE FROM records WHERE channel IN ('events', 'ops') AND at < ?",
            vec![SqlStorageValue::Integer(js::now_ms() - limits::AUDIT_RETENTION_MS)],
        )
    }

    /// Who may read a channel, or 404 when there is no such channel: the
    /// one source of that rule. Every path that shows a channel's records
    /// asks here, and compares the caller's role to the answer: the channel
    /// API, `__channel`, live sockets, subscriptions (a person's and an
    /// agent's), search's fence, a run's input (`input_shown`), and the
    /// listed records each list row carries (listed.rs). A path that holds
    /// the declaration already reads its `read`, which is this answer.
    pub(crate) fn channel_read_role(&self, channel: &str) -> CellResult<Role> {
        if BUILTIN_CHANNELS.contains(&channel) {
            return Ok(Role::Viewer);
        }
        self.declared_channel(channel)?.map(|d| d.read).ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("no channel named {channel:?}")))
    }

    /// A post to a channel its fragment.json declares postable: the
    /// platform appends the record as the poster, and no app code runs.
    /// `principal` is who the record names (an identity, or an anonymous
    /// visitor's id, whom a `signedIn` channel refuses, as a `from` channel
    /// refuses all but its kind's members: `admit_poster`); `link` says the
    /// caller holds the share link. The
    /// caller's standing is read once and decided twice, as a call's is
    /// (ops.rs `call_op`), and a caller holding the public floor alone
    /// spends a public call. The same caller and id again (`post_key`)
    /// answers the record it appended and appends nothing; a retry that finds it also
    /// finishes what the first try left undone (its deliveries, its
    /// triggers' runs). Another body under that id is 409. Answers the
    /// record, and whether it was a replay.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn post(&self, caller: &Caller, facts: &Facts, principal: &str, link: bool, channel: &str, id: &str, body: &Value) -> CellResult<(ChannelRecord, bool)> {
        let standing = self.standing(caller, link)?;
        // whether the caller can see the fragment at all comes first
        decide(facts.visibility, standing, Action::Read(Role::Public))?;
        if !valid_channel_name(channel) {
            return Err(CellError::invalid("a channel name must match ^[a-z][a-z0-9_-]{0,63}$"));
        }
        let role = self.admit_poster(caller, facts, standing, channel)?;
        if role == Role::Public && !self.rate.borrow_mut().allow(principal, js::now_ms()) {
            return Err(CellError::new(ErrorCode::RateLimited, "too many public calls this minute; retry shortly"));
        }
        if !valid_op_id(id) {
            return Err(CellError::invalid("a post's id must match ^[A-Za-z0-9._:-]{1,128}$"));
        }
        let size = body.to_string().len();
        if size > limits::RECORD_BODY_MAX_BYTES {
            return Err(CellError::too_large("a record's body", size, limits::RECORD_BODY_MAX_BYTES));
        }
        self.door_checked(caller, &facts.name, channel, id, body).await?;
        // where the post waited, step by step: one line a post
        let mut laps = js::Laps::start();
        // a post is a write: past its owner's overdraft the fragment takes none
        self.writable().await?;
        laps.lap("writable");
        let key = post_key(principal, caller.signed.as_ref().and_then(|s| s.other_asker()), id);
        let subject = self.chat_subject(caller, facts, channel, &key, body).await?;
        // after the last await: the life it is appended to is the one read
        self.relayed_into_owners(caller, body)?;
        self.check_private_reply(caller, channel)?;
        // its poster wrote it: a person (an anonymous visitor too), an
        // agent, or a door it relays for (`door_checked` passed it)
        let author = match (door::relays(body), caller.kind()) {
            (true, _) => Author::Door,
            (false, Some(IdentityKind::Agent)) => Author::Agent,
            (false, Some(IdentityKind::Person) | None) => Author::Person,
        };
        let asked = self.answer_admitted(caller, facts, standing, principal, author, &key, body)?;
        // an agent's words on someone's proven ask keep that ask, in the
        // append's own step (`append_with`)
        let carried = caller.signed.as_ref().filter(|s| author == Author::Agent && s.mandated).and_then(|s| s.mandate.as_deref());
        // the append and the look for an earlier one are one step (no await between)
        let (record, appended) = match self.append_with(channel, (principal, author, None), (carried, subject.as_deref()), POST_KIND, body, Some((&key, POST_INDEX)))? {
            Some(record) => (record, true),
            None => (self.posted(&key, channel, body)?, false),
        };
        laps.lap("append");
        // a person's words: the first of theirs since an Allow once here is
        // its one request, bound in this step (owner_ask.rs `bind_lent_once`)
        if appended && channel == "chat" && author == Author::Person {
            self.bind_lent_once(principal, record.seq)?;
        }
        // the platform's card answered: taken in this step too, so a second
        // answer finds it answered, then written where its fact lives
        if let Some((ask, answer)) = asked {
            self.ask_answered(&ask, answer, principal).await?;
        }
        // an agent's claim of a record here, taken, opens its ask again, and
        // is answered once its agent fragment holds it (asks.rs): until then
        // 502, and its retry finds the claim and asks again
        if let Some(agent) = caller.signed.as_ref().filter(|s| s.kind == IdentityKind::Agent && s.acting_for.is_none()) {
            self.claim_noted(&agent.id, channel, body).await?;
            laps.lap("claim");
        }
        // A retry finishes what the first try left undone for as long as a
        // mutation's effects are tried again; later, the runs it started may
        // be forgotten, and it would start them twice.
        if appended || js::now_ms() - record.at < retry_horizon_ms() {
            self.published(&record, appended, POST_TRIGGERS_DEPTH, &mut laps).await?;
        }
        laps.log("post", json!({ "fragment": facts.name, "channel": channel, "seq": record.seq, "replayed": !appended }));
        Ok((record, !appended))
    }

    /// Only a person's explicit link on the platform API can identify
    /// a subject. App code, site credentials and pasted IDs cannot. Check
    /// the target as that person, once, before the message is appended.
    async fn chat_subject(&self, caller: &Caller, facts: &Facts, channel: &str, key: &str, body: &Value) -> CellResult<Option<String>> {
        let Some(link) = body.get("fragmentSubject") else { return Ok(None) };
        if channel != "chat" || !self.face_now()?.chat_release || fragment_core::search::record_text(body).is_none() {
            return Ok(None);
        }
        // An existing post keeps its original decision, even after a
        // revocation. No await on this path before posted checks the body.
        if !self.rows("SELECT 1 AS x FROM records WHERE op = ? AND idx = ?", vec![key.into(), SqlStorageValue::Integer(POST_INDEX)])?.is_empty() {
            return Ok(None);
        }
        let refused = || CellError::new(ErrorCode::Forbidden, "link a fragment you may read at its current life");
        let who = caller.signed.as_ref().filter(|s| !caller.site && s.life.is_none() && s.kind == IdentityKind::Person).ok_or_else(refused)?;
        let name = link["name"].as_str().filter(|s| fragment_proto::valid_fragment_name(s)).ok_or_else(refused)?;
        let expected = link["npub"].as_str().filter(|s| npub::is_identity(s)).ok_or_else(refused)?;
        let life = if name == facts.name {
            self.require(caller, false, Role::Viewer)?;
            self.life_key()?
        } else {
            match crate::share::ask::<crate::auth::Known>(&self.env, &caller.url, name, who, Method::Get, "/signin/known", None).await {
                Ok(known) => known.life,
                Err(e) if matches!(e.code, ErrorCode::NotFound | ErrorCode::Forbidden | ErrorCode::Unauthenticated) => return Err(refused()),
                Err(e) => return Err(e),
            }
        };
        if life != expected {
            return Err(refused());
        }
        Ok(Some(life))
    }

    /// A post that says it relays its agent's owner (`relayed`: docs/api.md,
    /// "An agent's doors"): taken only from that agent, acting as itself,
    /// for its owner, signed lately by the door its owner opened, which its
    /// agent fragment checks. The agent's own key signs no such record: a
    /// post without its door's signature is refused, never its owner's.
    async fn door_checked(&self, caller: &Caller, fragment: &str, channel: &str, id: &str, body: &Value) -> CellResult<()> {
        let Some(read) = door::relayed(body) else { return Ok(()) };
        let refused = |why: &str| CellError::new(ErrorCode::Forbidden, format!("a relayed record {why}"));
        // one that is not a door's (unsigned, say) speaks for no one
        let r = read.map_err(|why| refused(&format!("`relayed` {why}")))?;
        let Some(signed) = caller.signed.as_ref().filter(|s| s.kind == IdentityKind::Agent && s.acting_for.is_none()) else {
            return Err(refused("is posted by an agent, as itself"));
        };
        if !signed.owner.as_deref().is_some_and(|o| fragment_core::permit::owner_is(&r.for_, o)) {
            return Err(refused("speaks for its agent's owner alone"));
        }
        if r.at.abs_diff(js::now_ms()) > door::SKEW_MS.unsigned_abs() {
            return Err(refused("is posted as its door signs it, and this one was signed long ago"));
        }
        let digest = hex::encode(door::record_digest(&r.via, fragment, channel, id, body));
        let check = DoorCheck { identity: signed.id.clone(), door: r.via, digest, sig: r.sig };
        match crate::fragment::call(&self.env, &r.agent, &check).await {
            Err(e) if e.code == ErrorCode::NotFound => Err(refused("names an agent fragment there is not")),
            other => other,
        }
    }

    /// A relayed record (`door_checked` took its door's signature) is
    /// appended only to a fragment its agent's owner owns
    /// (`door::lands_in_owners`): a door signs a name, and a name its owner
    /// deleted may be a stranger's public fragment now. Read with no await
    /// before its append: a name's lives share this object, so a life made
    /// again while the door was asked is the one whose owner is read.
    fn relayed_into_owners(&self, caller: &Caller, body: &Value) -> CellResult<()> {
        if !door::relays(body) {
            return Ok(());
        }
        let owner = self.must(MetaKey::Owner)?;
        let agent_owner = caller.signed.as_ref().and_then(|s| s.owner.as_deref()).unwrap_or_default();
        if !door::lands_in_owners(&owner, agent_owner) {
            return Err(CellError::new(ErrorCode::Forbidden, "a relayed record is posted only into a fragment its agent's owner owns"));
        }
        Ok(())
    }

    /// Whether the caller may write to `channel`, for both of its writers:
    /// a post, and a draft (a post in progress: whoever may post there may
    /// draft there). In order: a built-in channel is the platform's, an
    /// undeclared one is 404, one with no post role takes nothing; then
    /// the caller acts with the post role (as a mutation does: an agent's
    /// owner reads through its membership and never posts through it), a
    /// `signedIn` channel's poster is signed in, and a `from` channel's is
    /// a member of that kind posting as itself (`check_poster_kind`).
    /// `standing` is the one the request read. Answers the caller's role.
    fn admit_poster(&self, caller: &Caller, facts: &Facts, standing: Standing, channel: &str) -> CellResult<Role> {
        if BUILTIN_CHANNELS.contains(&channel) {
            return Err(CellError::new(ErrorCode::Forbidden, format!("channel {channel} is the platform's: posts go to a channel fragment.json declares with a post role")));
        }
        let decl = self.declared_channel(channel)?.ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("no channel named {channel:?}")))?;
        let Some(needs) = decl.post else {
            return Err(CellError::new(ErrorCode::Forbidden, format!("channel {channel} takes no posts: its fragment.json names no post role")));
        };
        let role = decide(facts.visibility, standing, Action::Act(needs))?;
        assert!(role >= decl.read, "whoever may post to a channel may read it (checked at deploy)");
        if decl.signed_in && caller.principal().is_none() {
            return Err(CellError::new(ErrorCode::Unauthenticated, format!("channel {channel} takes posts from people signed in: sign in to post")));
        }
        if let Some(from) = decl.from {
            self.check_poster_kind(caller, channel, from)?;
        }
        Ok(role)
    }

    /// A `from` channel's poster: a member of this fragment whose member
    /// row is of that kind, posting as itself. The row's kind is the fact
    /// a channel trigger's `from` reads (plane.rs `channel_triggers`), so
    /// the two agree on who may have posted a record. A role says what a
    /// poster may do, not what it is: an editor person holds the role an
    /// agent's channel asks for, and only this check keeps their records
    /// from reading as the agent's.
    fn check_poster_kind(&self, caller: &Caller, channel: &str, from: IdentityKind) -> CellResult<()> {
        let refused = || CellError::new(ErrorCode::Forbidden, format!("channel {channel} takes posts from this fragment's {} members only", from.as_str()));
        // no principal: an anonymous visitor is no member of any kind
        let Some(signed) = &caller.signed else { return Err(refused()) };
        // An agent acting for someone acts with its asker's standing
        // (`standing`): its post would be the asker's say under the
        // agent's name, so it is no post of the agent's own.
        if signed.acting_for.is_some() {
            return Err(refused());
        }
        #[derive(Deserialize)]
        struct Row {
            kind: Option<String>,
        }
        let rows: Vec<Row> = self.typed("SELECT kind FROM members WHERE principal = ?", vec![signed.id.as_str().into()])?;
        // no member row: the caller reads by the share link, the
        // visibility, or an agent of theirs that is a member, none of
        // which makes them this fragment's member of any kind
        let Some(row) = rows.into_iter().next() else { return Err(refused()) };
        // The registry's identity, as the router resolved it: who asks, and
        // what kind they are (an identity's kind never changes).
        let Some(asker) = caller.kind() else { return Err(refused()) };
        // `members.kind` is nullable: it came (2026-09-24) by a migration
        // that left the rows before it NULL, and the owner's row is still
        // written from an Option (fragment.rs `create`). A row without one
        // takes its identity's now, from the registry's word, so a chat whose
        // agent joined before then still takes its agent's posts (and its
        // triggers' `from`, which read the row, agree from here on).
        let kind = match row.kind {
            Some(text) => IdentityKind::parse(&text).ok_or_else(|| CellError::host(format!("member {}'s stored kind {text:?} does not decode", signed.id)))?,
            None => {
                self.exec(
                    "UPDATE members SET kind = ? WHERE principal = ? AND kind IS NULL",
                    vec![asker.as_str().into(), signed.id.as_str().into()],
                )?;
                asker
            }
        };
        // the row is written from the registry's identity (members.rs
        // `put_member`): a row naming another kind is corrupt, and refuses
        // (never a panic: the object serves everyone else meanwhile)
        if kind != asker {
            return Err(CellError::host(format!("member {}'s row says {} and its identity {}: the row is corrupt", signed.id, kind.as_str(), asker.as_str())));
        }
        if kind != from {
            return Err(refused());
        }
        Ok(())
    }

    /// A record the platform appends for the fragment itself (as its own
    /// key, as a trigger's run acts), once by `key` while the record is
    /// kept: it reaches sockets, subscriptions and triggers as a post's
    /// does. It is the platform's own write, so it waits on no standing
    /// (the debt ledger: the platform's own writes go on past the
    /// overdraft). Written for `asker` (a schedule's fire: its maker), the
    /// record names whose ask it is (FIN-720). Answers the record, and
    /// whether this call appended it.
    pub(crate) async fn append_own(&self, channel: &str, body: &Value, key: &str, asker: Option<&str>) -> CellResult<(ChannelRecord, bool)> {
        let decl = self.declared_channel(channel)?.ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("no channel named {channel:?}")))?;
        // a postable channel keeps its newest records (`append`): the
        // platform's own never grow one without bound
        if decl.post.is_none() {
            return Err(CellError::new(ErrorCode::Forbidden, format!("channel {channel} takes no posts, nor the platform's own records")));
        }
        // No record the platform makes relays anyone: a computer's bridge
        // takes a relayed record from a key that is no member (as the own
        // key is not) as its agent's owner's words. A hosted door's records
        // are its app's (job steps and mutations, `effects::check_record`),
        // never appended here. Each caller checks first (`schedule::fires`);
        // this is the floor beneath them.
        if door::relays(body) {
            return Err(CellError::new(ErrorCode::Forbidden, "a record the platform appends as the fragment's own relays no one (`relayed`)"));
        }
        // nor answers a question: the fragment's own key is asked nothing
        // (`schedule::fires` checks first; docs/api.md, Questions and answers)
        if permit::answers(body).is_some() {
            return Err(CellError::new(ErrorCode::Forbidden, "a record the platform appends as the fragment's own answers no question (`answers`)"));
        }
        let own = self.own_key()?;
        let (record, appended) = self.append_once(channel, (&own, Author::Platform, asker), POST_KIND, body, (key, POST_INDEX))?;
        self.published(&record, appended, POST_TRIGGERS_DEPTH, &mut js::Laps::start()).await?;
        Ok((record, appended))
    }

    /// Posts filled in as `principal`, a member, made them (`records`, a
    /// test lever: on fleets with test hooks only), at most
    /// `limits::RECORDS_FILL_MAX` a call: each appended under its post's key and
    /// published as a post is (`post`), without the poster's checks. A
    /// lane's fixture of thousands of records would otherwise take one call
    /// a record (FIN-452: 11,100 took about two minutes). An id filled
    /// before is refused, as no fixture posts one twice. Answers the newest
    /// record's seq.
    pub(crate) async fn fill_records(&self, channel: &str, principal: &str, posts: &[Value]) -> CellResult<Option<i64>> {
        if posts.len() > limits::RECORDS_FILL_MAX {
            return Err(CellError::invalid(format!("records: at most {} a call", limits::RECORDS_FILL_MAX)));
        }
        let decl = self.declared_channel(channel)?.ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("no channel named {channel:?}")))?;
        if decl.post.is_none() {
            return Err(CellError::new(ErrorCode::Forbidden, format!("channel {channel} takes no posts")));
        }
        let rows = self.rows("SELECT kind FROM members WHERE principal = ?", vec![principal.into()])?;
        let Some(member) = rows.first() else {
            return Err(CellError::invalid(format!("{principal} is no member of this fragment")));
        };
        // written as its member would post them
        let author = if member["kind"].as_str() == Some(IdentityKind::Agent.as_str()) { Author::Agent } else { Author::Person };
        let mut newest = None;
        for post in posts {
            let id = post["id"].as_str().filter(|id| valid_op_id(id)).ok_or_else(|| CellError::invalid("each record has an id matching ^[A-Za-z0-9._:-]{1,128}$"))?;
            let body = &post["body"];
            let size = body.to_string().len();
            if size > limits::RECORD_BODY_MAX_BYTES {
                return Err(CellError::too_large("a record's body", size, limits::RECORD_BODY_MAX_BYTES));
            }
            let record = self
                .append(channel, principal, author, POST_KIND, body, Some((&post_key(principal, None, id), POST_INDEX)))?
                .ok_or_else(|| CellError::invalid(format!("post {id} was filled before")))?;
            self.published(&record, true, POST_TRIGGERS_DEPTH, &mut js::Laps::start()).await?;
            newest = Some(record.seq);
        }
        Ok(newest)
    }

    /// The record an earlier post under `key` appended, when it is this
    /// post again: the same channel and the same body. Anything else is
    /// the poster reusing an id (409), as a call with another input is.
    fn posted(&self, key: &str, channel: &str, body: &Value) -> CellResult<ChannelRecord> {
        let rows: Vec<RecordRow> =
            self.typed("SELECT channel, seq, at, principal, author, asker, kind, body, op FROM records WHERE op = ? AND idx = ?", vec![key.into(), SqlStorageValue::Integer(POST_INDEX)])?;
        // the append conflicted on (op, idx), so a row holds them
        let record = rows.into_iter().next().ok_or_else(|| CellError::host(format!("post {key} conflicted, and no record holds it")))?.record()?;
        let stored: Value = crate::json_text(record.body.get()).map_err(|e| CellError::host(format!("post {key}: its stored body is not JSON: {e}")))?;
        if record.channel != channel || stored != *body {
            return Err(CellError::new(ErrorCode::ConflictingBody, "this post id was already used with a different body (or on another channel)"));
        }
        assert_eq!(record.kind, POST_KIND, "a post's key names a posted record");
        Ok(record)
    }

    /// `PUT /api/f/<name>/channels/<channel>/draft` `{turn, text}`: a record
    /// its poster is writing, to the channel's readers live (`draft`
    /// frames), never stored. Whoever may post there may draft there; a
    /// draft past the fragment's pace is refused (429), and the poster's
    /// next one carries the whole text anyway.
    pub(crate) fn draft_api(&self, caller: &Caller, channel: &str, draft: PutDraft) -> CellResult<Response> {
        let who = self.caller_id(caller)?.to_string();
        let facts = self.facts()?;
        let standing = self.standing(caller, false)?;
        decide(facts.visibility, standing, Action::Read(Role::Public))?;
        // a draft says a built-in channel is no place for it before the
        // shared checks would (`admit_poster`), as it always has: 400
        if !valid_channel_name(channel) || BUILTIN_CHANNELS.contains(&channel) {
            return Err(CellError::invalid("drafts go to a channel fragment.json declares with a post role"));
        }
        self.admit_poster(caller, &facts, standing, channel)?;
        if !valid_op_id(&draft.turn) {
            return Err(CellError::invalid("a draft's turn must match ^[A-Za-z0-9._:-]{1,128}$"));
        }
        if let Some(size) = draft.text.as_ref().map(String::len).filter(|n| *n > limits::RECORD_BODY_MAX_BYTES) {
            return Err(CellError::too_large("a draft's text", size, limits::RECORD_BODY_MAX_BYTES));
        }
        self.check_private_reply(caller, channel)?;
        if !self.broadcast_draft(channel, &who, &draft.turn, draft.text.as_deref(), None) {
            return Err(CellError::new(ErrorCode::RateLimited, format!("drafts past {} a second are dropped", limits::PRESENCE_PER_S)));
        }
        json_response(&json!({ "ok": true }))
    }

    /// Check the live audience both at lookup and in the same synchronous
    /// step as publishing each private draft or answer. A model may have
    /// been running for minutes when someone opens the chat.
    pub(crate) fn require_private_chat(&self, agent: &str, owner: &str) -> CellResult<()> {
        let members = self.member_list()?;
        let principals: Vec<_> = members.members.iter().map(|m| m.principal.as_str()).collect();
        let me = fragment_core::npub::display(agent);
        let owner = fragment_core::npub::display(owner);
        let chat_owner = fragment_core::npub::display(&self.must(MetaKey::Owner)?);
        if !principals.contains(&me.as_str()) || !fragment_core::heard::owner_alone(&me, &owner, &chat_owner, self.visibility()?.as_str(), &principals) {
            return Err(CellError::new(ErrorCode::Forbidden, "the chat is no longer private to this agent and its owner"));
        }
        Ok(())
    }

    fn check_private_reply(&self, caller: &Caller, channel: &str) -> CellResult<()> {
        if channel == "chat" && caller.url.query_pairs().any(|(k, v)| k == "privateReply" && v == "1") {
            let owner = caller.owner().ok_or_else(|| CellError::new(ErrorCode::Forbidden, "only an agent replies privately"))?;
            self.require_private_chat(self.caller_id(caller)?, owner)?;
        }
        Ok(())
    }

    /// `POST /api/f/<name>/channels/<channel>`: a signed poster.
    pub(crate) async fn post_api(&self, caller: &Caller, channel: &str, post: PostRecord) -> CellResult<Response> {
        let who = self.caller_id(caller)?.to_string();
        let facts = self.facts()?;
        let (record, replayed) = self.post(caller, &facts, &who, false, channel, &post.id, &post.body).await?;
        json_response(&Posted { record, replayed })
    }

    /// `POST /api/f/<name>/channels/<channel>/held`, its reader's: which of
    /// `ids` it holds as the asker's own posts (each by its post's key,
    /// `post_key`), in the order asked, never another poster's. A SimpleX
    /// link's move asks it, so its door never relays again a message its
    /// computer's chat holds: the chat's own word, not the bridge's copy.
    pub(crate) fn held_api(&self, caller: &Caller, channel: &str, ask: PostsHeldAsk) -> CellResult<Response> {
        self.channel_reader(caller, channel)?;
        if ask.ids.len() > limits::HELD_IDS_MAX {
            return Err(CellError::new(ErrorCode::TooLarge, format!("an ask names {} post ids; the limit is {}", ask.ids.len(), limits::HELD_IDS_MAX)));
        }
        if let Some(id) = ask.ids.iter().find(|id| !valid_op_id(id)) {
            return Err(CellError::invalid(format!("{id:?} is no post's id (^[A-Za-z0-9._:-]{{1,128}}$)")));
        }
        // each id keyed as a post of this caller's is (`post_key`)
        let (who, other) = (self.caller_id(caller)?, caller.signed.as_ref().and_then(|s| s.other_asker()));
        let mut held = vec![];
        for id in ask.ids {
            if !self.rows("SELECT 1 FROM records WHERE channel = ? AND op = ? LIMIT 1", vec![channel.into(), post_key(who, other, &id).into()])?.is_empty() {
                held.push(id);
            }
        }
        json_response(&PostsHeld { held })
    }

    /// A page of records after `after`.
    pub(crate) fn read_channel(&self, channel: &str, after: i64, limit: usize) -> CellResult<Vec<ChannelRecord>> {
        let rows: Vec<RecordRow> = self.typed(
            "SELECT channel, seq, at, principal, author, asker, kind, body, op FROM records WHERE channel = ? AND seq > ? ORDER BY seq LIMIT ?",
            vec![channel.into(), SqlStorageValue::Integer(after), SqlStorageValue::Integer(limit.clamp(1, limits::CHANNEL_PAGE) as i64)],
        )?;
        rows.into_iter().map(RecordRow::record).collect()
    }

    /// `GET /api/f/<name>/channels`
    pub(crate) fn channels(&self, caller: &Caller, joined: Option<&str>) -> CellResult<Response> {
        let role = self.require(caller, false, Role::Viewer)?;
        let mut out: Vec<Value> = vec![];
        let mut add = |name: &str, decl: &ChannelDecl| -> CellResult<()> {
            let last = self.rows("SELECT MAX(seq) AS n FROM records WHERE channel = ?", vec![name.into()])?;
            let seq = last.first().and_then(|r| r["n"].as_i64()).unwrap_or(0);
            out.push(json!({ "name": name, "read": decl.read, "post": decl.post, "signedIn": decl.signed_in, "from": decl.from, "listed": decl.listed, "seq": seq }));
            Ok(())
        };
        let builtin = ChannelDecl { read: Role::Viewer, post: None, signed_in: false, from: None, listed: None, newest: vec![] };
        for b in BUILTIN_CHANNELS {
            add(b, &builtin)?;
        }
        let declared = self.declared_channels()?;
        for (name, decl) in &declared {
            add(name, decl)?;
        }
        let mut body = json!({ "channels": out });
        if let Some(channel) = joined.filter(|c| declared.get(*c).is_some_and(|d| d.read <= Role::Viewer)) {
            if let Some(join) = self.channel_join(caller, channel, role)? {
                body["join"] = join;
            }
        }
        json_response(&body)
    }

    /// Only a person's own direct membership. An absent channel has no
    /// known boundary, except for the creator who joined an empty fragment
    /// before its app was installed. The caller checks today's declaration.
    fn channel_join(&self, caller: &Caller, channel: &str, role: Role) -> CellResult<Option<Value>> {
        let Some(person) = caller.signed.as_ref().filter(|p| p.kind == IdentityKind::Person && p.acting_for.is_none()) else { return Ok(None) };
        let Some((version, Some(after))) = self.join_boundary(&person.id, channel)? else { return Ok(None) };
        Ok(Some(json!({ "fragment": self.must(MetaKey::Npub)?, "principal": npub::display(&person.id),
            "role": role, "version": version, "channel": channel, "after": after })))
    }

    /// Both the channel reader and background search use the same membership snapshot.
    pub(crate) fn join_boundary(&self, principal: &str, channel: &str) -> CellResult<Option<(i64, Option<i64>)>> {
        let rows = self.rows(
            "SELECT j.version, m.role, h.value AS head FROM channel_joins j JOIN members m USING (principal)
             LEFT JOIN json_each(j.heads) h ON h.key = ? WHERE j.principal = ?",
            vec![channel.into(), principal.into()],
        )?;
        let Some(row) = rows.first() else { return Ok(None) };
        let after = row["head"].as_i64().or_else(|| (row["role"] == "owner").then_some(0));
        Ok(row["version"].as_i64().map(|version| (version, after)))
    }

    /// `GET /api/f/<name>/channels/<channel>?after=|before=&limit=`
    pub(crate) async fn channel(&self, caller: &Caller, channel: &str, after: i64, before: Option<i64>, limit: usize) -> CellResult<Response> {
        self.channel_reader(caller, channel)?;
        let mut page = self.channel_page(channel, after, before, limit)?;
        // a page an agent reads forward hands it what it holds, and it is
        // read only once its turns here are open (asks.rs)
        if let Some(agent) = caller.signed.as_ref().filter(|s| s.kind == IdentityKind::Agent && s.acting_for.is_none()) {
            if before.is_none() {
                self.asks_handed(&agent.id, &page.records, after)?;
            }
            self.asks_settled(&agent.id).await?;
        }
        self.mandated(caller, &mut page).await?;
        json_response(&page)
    }

    /// A page read by an agent member as itself: each record whose words
    /// are a person's own here (`mandate::asker_of`), to this agent
    /// (`mandate::addressed`) and within a mandate's life, carries their
    /// mandate for it (docs/api.md, "Who asked: mandates"): the proof that
    /// they asked it, which its calls carry in place of `for`. And beside
    /// each an agent of the same owner's said to it on their owner's own
    /// proven ask (a `fragment ask`, a hand-off: `carried_to`), that ask
    /// carried on (`Mandate::carried`): the same asker, place, record and
    /// day. Anyone else's ask is carried to no one (it is lent and capped
    /// per agent: the agent asked goes on as itself). Whose words each is
    /// and the membership are read before the await, as the page was.
    async fn mandated(&self, caller: &Caller, page: &mut ChannelPage) -> CellResult<()> {
        let Some(agent) = caller.signed.as_ref().filter(|s| s.kind == IdentityKind::Agent && s.acting_for.is_none()) else { return Ok(()) };
        if self.member_role(&agent.id)?.is_none() {
            return Ok(());
        }
        let (place, now) = (self.must(MetaKey::Npub)?, js::now_ms());
        let firsts: Vec<Option<Mandate>> = page
            .records
            .iter()
            .map(|r| {
                let asker = mandate::asker_of(&r.principal, r.author, r.asker.as_deref(), r.body.get()).filter(|_| mandate::addressed(r.body.get(), &agent.id))?;
                Mandate::of_record(&asker, &agent.id, &place, &r.channel, r.seq, r.at).filter(|m| m.until >= now)
            })
            .collect();
        let carried = self.carried_to(page, agent)?;
        if firsts.iter().all(Option::is_none) && carried.iter().all(Option::is_none) {
            return Ok(());
        }
        let keys = crate::keys::mandate_keys(&self.env).await?;
        for ((record, first), carried) in page.records.iter_mut().zip(firsts).zip(carried) {
            // an ask carried on is its poster's own, unexpired, and their
            // owner's own words (its owner this agent's too: `carried_to`)
            let owners = |m: &Mandate| agent.owner.as_deref().is_some_and(|o| npub::display(o) == npub::display(&m.asker));
            let carried_on = || -> Option<Mandate> {
                let m = mandate::open(&keys, carried.as_deref()?, now).ok().filter(|m| npub::display(&m.agent) == record.principal && owners(m))?;
                m.carried(&agent.id)
            };
            record.mandate = first.or_else(carried_on).map(|m| m.text(&keys[0]));
        }
        Ok(())
    }

    /// For each record of `page`, the ask its poster's words were said on
    /// (`records.carried`), where `reader` may carry it on: an agent's own
    /// words to it here (`addressed`), the poster an agent of the same
    /// owner's as `reader` (their member rows say so; another owner's agent
    /// carries nothing on, and goes on as itself, SHIP IT 2026-11-26). One
    /// query, over the page's span.
    fn carried_to(&self, page: &ChannelPage, reader: &crate::routed::Signed) -> CellResult<Vec<Option<String>>> {
        let mut out = vec![None; page.records.len()];
        let asked = |r: &ChannelRecord| r.author == Some(Author::Agent) && mandate::addressed(r.body.get(), &reader.id);
        let (Some(owner), Some(first), Some(last)) = (reader.owner.as_deref(), page.records.iter().filter(|r| asked(r)).map(|r| r.seq).min(), page.records.iter().filter(|r| asked(r)).map(|r| r.seq).max()) else {
            return Ok(out);
        };
        let channel = page.records[0].channel.as_str();
        #[derive(Deserialize)]
        struct Row {
            seq: i64,
            carried: String,
        }
        let rows: Vec<Row> = self.typed(
            "SELECT r.seq, r.carried FROM records r JOIN members m ON m.principal = r.principal
             WHERE r.channel = ? AND r.seq BETWEEN ? AND ? AND r.carried IS NOT NULL AND m.owner = ?",
            vec![channel.into(), SqlStorageValue::Integer(first), SqlStorageValue::Integer(last), owner.into()],
        )?;
        for row in rows {
            if let Some(i) = page.records.iter().position(|r| r.seq == row.seq && asked(r)) {
                out[i] = Some(row.carried);
            }
        }
        Ok(out)
    }

    /// `GET /api/f/<name>/channels/<channel>/newest` (`channel_newest`):
    /// read as the channel is.
    pub(crate) fn newest_api(&self, caller: &Caller, channel: &str) -> CellResult<Response> {
        self.channel_reader(caller, channel)?;
        json_response(&self.channel_newest(channel)?)
    }

    /// Whether the caller reads `channel` over the API: the fragment first,
    /// then the channel's read role, decided over one standing.
    fn channel_reader(&self, caller: &Caller, channel: &str) -> CellResult<()> {
        let (facts, standing) = (self.facts()?, self.standing(caller, false)?);
        decide(facts.visibility, standing, Action::Read(Role::Public))?;
        if !valid_channel_name(channel) {
            return Err(CellError::invalid("a channel name must match ^[a-z][a-z0-9_-]{0,63}$"));
        }
        decide(facts.visibility, standing, Action::Read(self.channel_read_role(channel)?))?;
        Ok(())
    }

    /// A page of `channel` (`GET …/channels/{c}`, `__channel/{c}`): at most
    /// `limit` records (1 to `CHANNEL_PAGE`) and, past the first, about
    /// `CHANNEL_HTTP_PAGE_MAX_BYTES` of their bodies; read in batches, so
    /// a page holds no more than one batch past its bound in memory.
    /// `more` says whether records remain past it in the direction read.
    pub(crate) fn channel_page(&self, channel: &str, after: i64, before: Option<i64>, limit: usize) -> CellResult<ChannelPage> {
        self.channel_page_with_budget(channel, after, before, limit, limits::CHANNEL_HTTP_PAGE_MAX_BYTES)
    }

    /// A document carries smaller pages than a standalone channel read.
    /// Both advance past at least one record and report an unfinished page.
    pub(crate) fn channel_page_with_budget(&self, channel: &str, after: i64, before: Option<i64>, limit: usize, budget: usize) -> CellResult<ChannelPage> {
        let limit = limit.clamp(1, limits::CHANNEL_PAGE);
        let (mut records, mut bytes, mut more) = (Vec::<ChannelRecord>::new(), 0usize, false);
        let mut cursor = before.unwrap_or(after);
        // bounded: each full batch adds PAGE_READ_BATCH records toward `limit`
        'page: for _ in 0..=limits::CHANNEL_PAGE.div_ceil(PAGE_READ_BATCH) {
            let want = (limit - records.len()).min(PAGE_READ_BATCH);
            let batch = self.read_batch(channel, cursor, before.is_some(), want)?;
            let end = batch.len() < want;
            for r in batch {
                let size = r.body.get().len();
                if !records.is_empty() && bytes + size > budget {
                    more = true;
                    break 'page;
                }
                bytes += size;
                cursor = r.seq;
                records.push(r);
            }
            if end {
                break;
            }
            if records.len() == limit {
                more = !self.read_batch(channel, cursor, before.is_some(), 1)?.is_empty();
                break;
            }
        }
        assert!(!records.is_empty() || !more, "a page cut short holds a record");
        if before.is_some() {
            records.reverse();
        }
        let next = match before {
            Some(b) => records.first().map_or(b, |r| r.seq),
            None => records.last().map_or(after, |r| r.seq),
        };
        Ok(ChannelPage { channel: channel.to_string(), records, next, more })
    }

    /// Up to `n` records of `channel` past `cursor`: after it, ascending,
    /// or before it, descending (`back`).
    fn read_batch(&self, channel: &str, cursor: i64, back: bool, n: usize) -> CellResult<Vec<ChannelRecord>> {
        let q = if back {
            "SELECT channel, seq, at, principal, author, asker, kind, body, op FROM records WHERE channel = ? AND seq < ? ORDER BY seq DESC LIMIT ?"
        } else {
            "SELECT channel, seq, at, principal, author, asker, kind, body, op FROM records WHERE channel = ? AND seq > ? ORDER BY seq LIMIT ?"
        };
        let rows: Vec<RecordRow> = self.typed(q, vec![channel.into(), SqlStorageValue::Integer(cursor), SqlStorageValue::Integer(n as i64)])?;
        rows.into_iter().map(RecordRow::record).collect()
    }

    /// Waits for, then holds, one ledger id.
    pub(crate) async fn hold(&self, ledger_id: &str) -> Held<'_> {
        let lock: Arc<Mutex<()>> = self.settling.borrow_mut().entry(ledger_id.to_string()).or_default().clone();
        let guard = lock.lock_owned().await;
        Held { cell: self, ledger_id: ledger_id.to_string(), guard: Some(guard) }
    }

    /// Holds one ledger id if no one else does.
    fn try_hold(&self, ledger_id: &str) -> Option<Held<'_>> {
        let lock: Arc<Mutex<()>> = self.settling.borrow_mut().entry(ledger_id.to_string()).or_default().clone();
        let guard = lock.try_lock_owned()?;
        Some(Held { cell: self, ledger_id: ledger_id.to_string(), guard: Some(guard) })
    }

    fn pending(&self, ledger_id: &str) -> CellResult<Option<Pending>> {
        let rows = self.rows(&format!("SELECT {PENDING_COLUMNS} FROM pending WHERE ledger_id = ?"), vec![ledger_id.into()])?;
        Ok(rows.first().map(pending_of))
    }

    /// Records a mutation as pending before the facet runs it (the caller
    /// holds its ledger id). Answers the row, and whether this call made
    /// it: a row already there is an earlier attempt's, not yet settled.
    ///
    /// The facet call that follows is an outgoing message, which the
    /// runtime's output gate holds until this write is stored, so a run the
    /// facet commits always has its pending row.
    pub(crate) fn begin(&self, ledger_id: &str, op: &str, principal: &str, depth: u32, code: Option<&str>) -> CellResult<(Pending, bool)> {
        if let Some(p) = self.pending(ledger_id)? {
            return Ok((p, false));
        }
        if self.count("SELECT COUNT(*) AS n FROM pending")? >= PENDING_MAX {
            return Err(CellError::new(ErrorCode::RateLimited, format!("{PENDING_MAX} mutations are waiting for their effects to apply; retry shortly")));
        }
        let now = SqlStorageValue::Integer(js::now_ms());
        let code = code.map_or(SqlStorageValue::Null, SqlStorageValue::from);
        let rows = self.rows(
            &format!("INSERT INTO pending (ledger_id, op, principal, depth, tries, next_at, at, code) VALUES (?, ?, ?, ?, 0, ?, ?, ?) RETURNING {PENDING_COLUMNS}"),
            vec![ledger_id.into(), op.into(), principal.into(), SqlStorageValue::Integer(depth.into()), now.clone(), now, code],
        )?;
        let p = pending_of(rows.first().expect("an insert answers its row"));
        assert!(p.ledger_id == ledger_id && p.tries == 0, "the new row is this mutation's");
        Ok((p, true))
    }

    /// A run that committed under a row an earlier attempt left: the row
    /// now describes this call.
    pub(crate) fn restate(&self, p: &mut Pending, op: &str, depth: u32, code: Option<String>) -> CellResult<()> {
        // run again, by the code this call ran (read before it ran)
        let stored = code.clone().map_or(SqlStorageValue::Null, SqlStorageValue::from);
        self.exec("UPDATE pending SET op = ?, depth = ?, code = ? WHERE seq = ?", vec![op.into(), SqlStorageValue::Integer(depth.into()), stored, SqlStorageValue::Integer(p.seq)])?;
        p.op = op.to_string();
        p.depth = depth;
        p.code = code;
        Ok(())
    }

    /// Records the code that wrote a pending row's run (`Pending::code`):
    /// `None` while it is not known.
    pub(crate) fn pending_code(&self, p: &mut Pending, code: Option<String>) -> CellResult<()> {
        let stored = code.clone().map_or(SqlStorageValue::Null, SqlStorageValue::from);
        self.exec("UPDATE pending SET code = ? WHERE seq = ?", vec![stored, SqlStorageValue::Integer(p.seq)])?;
        p.code = code;
        Ok(())
    }

    /// Drops a pending row: its run settled, or never committed.
    pub(crate) fn forget(&self, p: &Pending) -> CellResult<()> {
        self.exec("DELETE FROM pending WHERE seq = ?", vec![SqlStorageValue::Integer(p.seq)])
    }

    /// When the next try after a passing failure is due (for the alarm). A
    /// row a call is settling now is that call's: counting it would re-arm
    /// the alarm every 50 ms until the call ends. At most as many rows as
    /// there are ids in flight are passed over, so one more is enough.
    pub(crate) fn pending_due_at(&self) -> CellResult<Option<i64>> {
        let settling = self.settling.borrow();
        let limit = i64::try_from(settling.len() + 1).expect("ids in flight are few");
        let rows = self.rows("SELECT ledger_id, next_at FROM pending WHERE tries > 0 ORDER BY next_at LIMIT ?", vec![SqlStorageValue::Integer(limit)])?;
        Ok(rows
            .iter()
            .find(|r| !settling.contains_key(r["ledger_id"].as_str().expect("pending.ledger_id is TEXT")))
            .map(|r| r["next_at"].as_i64().expect("pending.next_at is INTEGER")))
    }

    /// Settles a run the facet committed: applies its effects, or refuses
    /// them all, then writes its `ops` record and drops its pending row.
    /// A passing failure leaves the row for a later try (and answers the
    /// failure). Each new record starts the runs its channel triggers, one
    /// hop deeper than the mutation.
    pub(crate) async fn apply(&self, p: &Pending, effects: &Value) -> CellResult<Settled> {
        let (declared, hosted, author) = match self.declared_channels().and_then(|d| {
            let hosted = self.hosted_door()?;
            let author = self.code_author(p.code.as_deref(), hosted.is_some())?;
            Ok((d, hosted, author))
        }) {
            Ok(all) => all,
            Err(e) => return self.after_failure(p, e).await,
        };
        let list = match effects::decode(effects, &declared, hosted.as_ref()) {
            Ok(list) => list,
            Err(why) => return self.refuse(p, &why),
        };
        let key = p.key();
        let mut writes = vec![];
        for (i, effect) in list.into_iter().enumerate() {
            let index = i64::try_from(i).expect("a mutation has at most EFFECTS_MAX effects");
            let done = match effect {
                Effect::Record { channel, kind, body } => self.apply_record(p, author, (&key, index), &channel, &kind, &body).await,
                Effect::File { path, bytes } => {
                    writes.push(crate::files::FileWrite { path, bytes });
                    Ok(())
                }
                Effect::Push { who, payload } => self.send_push(&format!("{key}:{i}"), &who, &payload).map(|_| ()),
            };
            if let Err(e) = done {
                return self.after_failure(p, e).await;
            }
        }
        if !writes.is_empty() {
            let message = format!("{} {}", p.op, p.id());
            match self.commit_files(&key, &writes, &BTreeMap::new(), &message, &p.principal, None, p.depth).await {
                Ok(crate::files::Wrote::Commit(_)) => {}
                Ok(crate::files::Wrote::Conflict(why)) => unreachable!("a mutation's commit expects nothing, so nothing conflicts: {why}"),
                Err(e) => return self.after_failure(p, e).await,
            }
        }
        self.mark_applied(p)?;
        Ok(Settled::Applied)
    }

    async fn apply_record(&self, p: &Pending, author: Author, op: (&str, i64), channel: &str, kind: &str, body: &Value) -> CellResult<()> {
        let (record, appended) = self.append_once(channel, (&p.principal, author, None), kind, body, op)?;
        self.published(&record, appended, p.depth + 1, &mut js::Laps::start()).await?;
        Ok(())
    }

    async fn after_failure(&self, p: &Pending, e: CellError) -> CellResult<Settled> {
        if is_refusal(e.code) {
            return self.refuse(p, &e.message);
        }
        self.retry_later(p, &e.message).await?;
        Err(e)
    }

    /// Drops every effect of a run for good, says why in `events`, and
    /// settles it: the app goes on.
    fn refuse(&self, p: &Pending, why: &str) -> CellResult<Settled> {
        let data = json!({ "op": p.op, "id": p.id(), "principal": npub::display(&p.principal), "why": why });
        self.event("effects.refused", &format!("{} {}: {why}", p.op, p.id()), data);
        self.mark_applied(p)?;
        Ok(Settled::Refused(why.to_string()))
    }

    /// Marks a run applied: its `ops` record and its pending row's removal
    /// are one step (no await between them), so they are stored together.
    fn mark_applied(&self, p: &Pending) -> CellResult<()> {
        if self.append("ops", &p.principal, Author::Platform, "mutation", &json!({ "op": p.op, "id": p.id() }), Some((&p.key(), -1)))?.is_some() {
            self.broadcast_changed(&p.op);
        }
        self.forget(p)
    }

    /// A passing failure: the run stays pending, and the alarm tries it
    /// again, later each time, until it gives up (said in `events`).
    pub(crate) async fn retry_later(&self, p: &Pending, why: &str) -> CellResult<()> {
        let tries = p.tries + 1;
        let data = |wait: Option<i64>| json!({ "op": p.op, "id": p.id(), "why": why, "tries": tries, "retryInMs": wait });
        if tries > TRIES_MAX {
            self.event("effects.abandoned", &format!("{} {}: gave up after {TRIES_MAX} tries: {why}", p.op, p.id()), data(None));
            return self.forget(p);
        }
        let wait = retry_after_ms(tries);
        let next_at = js::now_ms() + wait;
        self.exec(
            "UPDATE pending SET tries = ?, next_at = ? WHERE seq = ?",
            vec![SqlStorageValue::Integer(tries), SqlStorageValue::Integer(next_at), SqlStorageValue::Integer(p.seq)],
        )?;
        if tries == 1 {
            self.event("effects.delayed", &format!("{} {}: {why}; trying again", p.op, p.id()), data(Some(wait)));
        }
        // By this row's own time: while its caller still holds it, the
        // alarm's own reckoning passes it over.
        self.schedule_by(next_at).await
    }

    /// Settles one pending run from the facet's ledger: its effects when
    /// the facet committed this run, nothing (the row goes) when it never
    /// did. Answers whether it applied or refused effects; a passing
    /// failure is scheduled again, not answered.
    pub(crate) async fn settle_from_ledger(&self, facet: &js::Facet, p: &Pending) -> CellResult<bool> {
        let row = match facet.ledger(&p.ledger_id).await {
            Ok(row) => row,
            Err(e) => {
                self.retry_later(p, &format!("the app did not answer: {}", e.message)).await?;
                return Ok(false);
            }
        };
        // Only this run's row: an older run of the same id holds its own number.
        match row {
            Some(row) if row.run == p.seq => Ok(self.apply(p, &row.effects).await.is_ok()),
            _ => {
                self.forget(p)?;
                Ok(false)
            }
        }
    }

    /// Pending runs no call is settling: those a call left behind (a crash,
    /// a lost answer) and those whose next try is due.
    fn due_pending(&self) -> CellResult<Vec<Pending>> {
        let rows = self.rows(
            &format!("SELECT {PENDING_COLUMNS} FROM pending WHERE tries = 0 OR next_at <= ? ORDER BY next_at LIMIT ?"),
            vec![SqlStorageValue::Integer(js::now_ms()), SqlStorageValue::Integer(SWEEP_ROWS)],
        )?;
        let settling = self.settling.borrow();
        Ok(rows.iter().map(pending_of).filter(|p| !settling.contains_key(&p.ledger_id)).collect())
    }

    /// The first call of an activation settles what earlier activations
    /// left pending.
    pub(crate) async fn sweep(&self, facet: &js::Facet) -> CellResult<()> {
        if self.swept.replace(true) {
            return Ok(());
        }
        let due = self.due_pending()?;
        self.settle_listed(facet, due).await
    }

    /// From the alarm: settles what is due, loading the app only when
    /// something is.
    pub(crate) async fn sweep_due(&self) -> CellResult<()> {
        let due = self.due_pending()?;
        if due.is_empty() {
            return Ok(());
        }
        let facet = match self.facet() {
            Ok(f) => f,
            Err(e) => {
                for p in &due {
                    self.retry_later(p, &e.message).await?;
                }
                return Ok(());
            }
        };
        self.swept.set(true);
        self.settle_listed(&facet, due).await
    }

    /// Settles each listed run on its own: one that fails waits for its
    /// next try and never fails the call or the alarm that swept it.
    async fn settle_listed(&self, facet: &js::Facet, due: Vec<Pending>) -> CellResult<()> {
        assert!(due.len() <= SWEEP_ROWS as usize, "a sweep is bounded");
        let mut settled = 0;
        for listed in due {
            // A call that started meanwhile settles its own; one that
            // finished meanwhile may have settled this run already.
            let Some(_held) = self.try_hold(&listed.ledger_id) else { continue };
            let Some(p) = self.pending(&listed.ledger_id)?.filter(|p| p.seq == listed.seq) else { continue };
            if self.settle_from_ledger(facet, &p).await? {
                settled += 1;
            }
        }
        if settled > 0 {
            self.event("effects.swept", &format!("{settled} mutation(s) committed earlier settled now"), json!({ "settled": settled }));
        }
        Ok(())
    }
}
