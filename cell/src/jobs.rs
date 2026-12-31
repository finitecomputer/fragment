//! Jobs, triggers, and the inbox (docs/api.md, Jobs and triggers).
//!
//! A **run** is one execution of an operation outside a request: a job
//! someone called, or a mutation or job a trigger started. Each run is a
//! Workflow instance (`Job` in entry.mjs) that drives it one step at
//! a time by calling back into this supervisor (fragment/calls.rs):
//!
//!   `JobAdvance` {run, attempt, count, failed?}   re-run the job's body
//!        in the app facet over the answers of its first `count` steps, up
//!        to its next step
//!   `JobEffect`  {run, attempt, index, kind, args}   perform that step
//!        (call an operation, fetch with secrets added here, publish, …)
//!        and keep its answer
//!   `JobFinish`  {run, attempt, error}     the Workflow gave up
//!
//! Every callback names the fragment's incarnation, checked with its run
//! (`current_run`); a step's kind and args decode into
//! `fragment_core::steps::Step`, and a run's row into `RunRow`.
//!
//! Each step's answer is kept here (`steps`, by run, attempt, and index)
//! before the Workflow hears that the step is done, and the job's body
//! reads the answers back from there, so an advance carries a count, not
//! every answer so far. A step the Workflow tries again because its reply
//! was lost (a timeout, a crash) is answered from what was kept, not
//! performed again. One that was cut short before its answer was kept is
//! performed again, so a step runs at least once, as a Workflow step does:
//! each effect is keyed by its run and step (a call's operation id, a
//! publish's record, a commit, a push, an `Idempotency-Key` on a fetch that
//! may change something), so a repeat changes nothing twice where its
//! receiver honours the key. Only an answer the
//! cell never gave comes from the Workflow: a step that ran out of its
//! retries, whose error the next advance carries (`failed`). The Workflow
//! records each callback, so a crash resumes at the step it was on, and a
//! step that fails for a reason that may pass (an upstream 5xx, a network
//! error) is retried with backoff. A run that fails for good is **held**:
//! kept with its input until someone replays it; its kept answers go when
//! it finishes, and a replay takes every step afresh. An attempt runs on
//! the app's code installed at its first advance (`runs.code`): its kept
//! answers are that code's steps', so an advance on other code starts it over.
//!
//! **Triggers** start runs as the fragment itself, with an editor's reach:
//! cron schedules (on this object's alarm), records appended to a channel
//! (the inbox is one), and moves of `main` that touch matching files. An
//! operation's triggers pause themselves after repeated held runs or too
//! many runs in an hour, and a chain of triggered runs deeper than the hop
//! budget is blocked as a loop. Calls are never paused or rate-ceilinged.
//! Past its owner's overdraft (decision 27) a trigger's run is blocked,
//! saying why, until a top-up: the fragment is read-only, and its own
//! schedule writes no more than its members may (Paul, 2026-10-03).

use std::collections::BTreeMap;
use std::time::Duration;

use sha2::{Digest, Sha256};

use fragment_core::inbox::Answer;
use fragment_core::manifest::{InboxCheck, InboxDecl};
use fragment_core::secrets::placeholders;
use fragment_core::steps::{Fetch, NextStep, Step, StepOutcome, StepResult};
use fragment_core::{cron::Cron, egress, glob, npub, permit, run_retention};
use fragment_proto::ledger::Why;
use fragment_proto::{
    limits, valid_secret_name, Author, CallGrant, CallGrantList, CallGrantRemoved, ChannelRecord, ErrorCode, Identity, IdentityKind, OpKind, PutCallGrant, Replay, Role, Run, RunList, RunStatus,
    SetPaused, TriggerDecl, TriggerOn, Via,
};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use worker::wasm_bindgen::JsValue;
use worker::*;

use crate::error::{CellError, CellResult};
use crate::fragment::calls::{JobAdvance, JobEffect, JobFinish};
use crate::fragment::{json_response, missing, Caller, FragmentCell, MetaKey};
use crate::ops::{Invocation, JOB_ID_PREFIX};
use crate::{js, keys};

use fragment_core::gather::Gathered;

/// How far a fetch carries the chain it is part of (another fragment's inbox reads it).
pub const HOPS_HEADER: &str = "x-fragment-hops";
/// Internal header set by `job.invoke` naming the target life (`npub`) bound at grant time.
pub const EXPECTED_LIFE_HEADER: &str = "x-fragment-expected-life";
/// Internal response header set by `api_op` for `job.invoke` callers (`query`, `mutation`, `job`).
pub const OP_KIND_HEADER: &str = "x-fragment-op-kind";
/// What a fetch that is not a GET or a HEAD names its step by (`step_fetch`).
const IDEMPOTENCY_HEADER: &str = "idempotency-key";
/// A run whose Workflow could not be started is tried again this soon.
const QUEUED_RETRY_MS: i64 = 10_000;

/// The bridge's bound on a turn that says nothing (images/bridge/src/
/// limits.rs, its own workspace): a copy, held to it by xtask's guards, as
/// the shell's is. Past it, a turn's last record says no one is at work.
const TURN_IDLE_MS_MAX: i64 = 15 * 60 * 1000;

/// A launch under way (`launch_queued`), ended however it returns.
struct Launching<'a>(&'a std::cell::Cell<bool>);

impl Drop for Launching<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}
/// The attempt (replays count) at which a change of the app's code under
/// a run holds it rather than starting it over, so code that keeps
/// changing cannot spin it.
const CODE_CHANGED_ATTEMPTS_MAX: u32 = 8;

/// Test fleets: the longest an advance is held (`hold-advances`), and how
/// often a held one looks again.
pub(crate) const TEST_HOLD_MAX_MS: u64 = 20_000;
pub(crate) const TEST_HOLD_POLL_MS: u64 = 50;
/// Queued runs started a pass, in one `createBatch` (which takes at most 100).
const LAUNCH_BATCH: usize = 100;
/// Running runs checked against their Workflow per alarm, once they are this old.
const RECONCILE_BATCH: i64 = 25;
const RECONCILE_AFTER_MS: i64 = 60_000;
const FETCH_HEADERS_MAX: usize = 64;
/// Paths a file trigger passes its run (the rest are counted).
const FILES_INPUT_MAX: usize = 200;
const ERROR_MAX_CHARS: usize = 2000;

pub(crate) struct NewRun<'a> {
    pub op: &'a str,
    pub via: Via,
    pub trigger: Option<String>,
    pub principal: &'a str,
    /// Whose ask it is when that is someone else than its agent's owner
    /// (`Invocation::other`): its own replays, and its paid steps capped
    /// (ai.rs `paying`). App code's runs have none.
    pub asker: Option<&'a str>,
    /// Whom an agent's run acts for, its owner too (`Invocation::asker`):
    /// whom its app is told it runs for (`ops::told`), and its calls'. No
    /// key nor charge reads it. App code's runs have none.
    pub acting_for: Option<&'a str>,
    pub role: Role,
    pub depth: u32,
    /// (operation id, input hash) when a caller named the run: calling
    /// again with that id answers the same run.
    pub call: Option<(&'a str, &'a str)>,
    pub input: Value,
    /// Why the owner's fragments are read-only, when they are (meter.rs
    /// `read_only`, asked before the trigger fired): a triggered run is
    /// then blocked. A call's is `None`: its caller's write was refused
    /// already.
    pub owner_read_only: Option<Why>,
}

pub(crate) struct Started {
    pub id: i64,
    pub status: RunStatus,
    pub replayed: bool,
}

/// Why a step did not produce a value: for good (the job sees an error it
/// may catch), for now (the Workflow retries the step), or waiting on a target
/// job to finish (the Workflow sleeps without holding a DO and polls that run
/// directly).
pub(crate) enum StepFail {
    Permanent(String),
    Retry(String),
    Wait { ms: u64, run: i64 },
}

pub(crate) fn permanent(m: impl Into<String>) -> StepFail {
    StepFail::Permanent(m.into())
}

/// A file step's write key: the same on every try and replay, so it lands
/// once.
fn write_key(run: &RunRow, index: u32) -> String {
    format!("{JOB_ID_PREFIX}{}:{index}", run.id)
}

/// A file step's failure: `main` or code.storage not answering passes;
/// anything else (a bad path, a file too large) is for good.
fn settle_files(e: CellError) -> StepFail {
    match e.code {
        ErrorCode::HostFailed | ErrorCode::UpstreamFailed => StepFail::Retry(e.public_message()),
        _ => permanent(e.message),
    }
}

fn clip(s: &str) -> String {
    s.chars().take(ERROR_MAX_CHARS).collect()
}

/// What `kept_answers` found for a run's first steps.
enum Kept {
    All(Vec<StepResult>),
    /// The first step with no kept answer.
    Missing(usize),
    /// Together they are over `JOB_RESULTS_MAX_BYTES`.
    TooLarge,
}

/// A `runs` row as the cell wrote it (`RUN_COLUMNS`), decoded once. Its
/// input and output are read where they are needed.
pub(crate) struct RunRow {
    pub id: i64,
    pub op: String,
    pub via: Via,
    /// The cron schedule, channel, file pattern, or parent run.
    pub trigger: Option<String>,
    /// Who it acts as: an identity, an anonymous visitor, or the fragment's own key.
    pub principal: String,
    /// Whose ask it is, when that is someone else than its agent's owner
    /// (`NewRun::asker`; Fragment step 15).
    pub asker: Option<String>,
    /// Whom an agent's run acts for (`NewRun::acting_for`): read through
    /// `RunRow::acting_for`.
    acting_for: Option<String>,
    pub role: Role,
    pub depth: u32,
    pub status: RunStatus,
    pub attempt: u32,
    pub created_at: i64,
    pub finished_at: Option<i64>,
    pub error: Option<String>,
    /// The app's code (its loader id) this attempt took its first step on.
    pub code: Option<String>,
}

impl RunRow {
    /// Whom it acts for, as its app is told (`ops::told`) and its calls
    /// ask: whom its agent acted for, its owner too; one from before the
    /// column has its other asker alone, if any (no evidence of more).
    pub fn acting_for(&self) -> Option<&str> {
        self.acting_for.as_deref().or(self.asker.as_deref())
    }
}

const RUN_COLUMNS: &str = "id, op, via, trigger, principal, asker, acting_for, role, depth, status, attempt, created_at, finished_at, error, code";
/// What a run's paid steps were charged (`charges`, ai.rs).
const RUN_COST: &str = "(SELECT SUM(micros) FROM charges WHERE charges.run = runs.id) AS cost_micros";

/// Only the cell writes `runs`: a NOT NULL column that is missing, or a
/// stored state that does not parse, is corruption, never a default.
fn run_row(r: &Value) -> RunRow {
    let text = |k: &str| r[k].as_str().unwrap_or_else(|| panic!("runs.{k} is TEXT NOT NULL: {r}"));
    let int = |k: &str| r[k].as_i64().unwrap_or_else(|| panic!("runs.{k} is INTEGER NOT NULL: {r}"));
    let count = |k: &str| u32::try_from(int(k)).unwrap_or_else(|_| panic!("runs.{k} is a small count: {r}"));
    let row = RunRow {
        id: int("id"),
        op: text("op").to_string(),
        // a via a later release writes reads as written (Via::Unknown)
        via: Via::from(text("via").to_string()),
        trigger: r["trigger"].as_str().map(str::to_string),
        principal: text("principal").to_string(),
        asker: r["asker"].as_str().map(str::to_string),
        acting_for: r["acting_for"].as_str().map(str::to_string),
        role: Role::parse(text("role")).unwrap_or_else(|| panic!("runs.role is a role: {r}")),
        depth: count("depth"),
        status: RunStatus::parse(text("status")).unwrap_or_else(|| panic!("runs.status is a run status: {r}")),
        attempt: count("attempt"),
        created_at: int("created_at"),
        finished_at: r["finished_at"].as_i64(),
        error: r["error"].as_str().map(str::to_string),
        code: r["code"].as_str().map(str::to_string),
    };
    assert!(row.attempt >= 1, "a run's attempts count from 1: {r}");
    row
}

/// A JSON column the cell wrote from a value.
fn stored_json(r: &Value, column: &str) -> Value {
    let text = r[column].as_str().unwrap_or_else(|| panic!("runs.{column} is TEXT: {r}"));
    crate::json_text(text).unwrap_or_else(|e| panic!("runs.{column} is the JSON the cell wrote: {e}"))
}

/// A secret's row: its sealed value, and the hosts it may go to (none for
/// one set before secrets named hosts, which fills nowhere).
pub(crate) struct StoredSecret {
    sealed: String,
    pub(crate) hosts: Vec<String>,
}

/// What a job fetch's `{{NAME}}` placeholder resolved to.
enum FillItem {
    /// A local app secret or pasted Vault secret, ready to substitute directly.
    Secret { value: String, lent: bool },
    /// A connected account lent through its owner's Vault: planned through
    /// `swap::AppPlan`, its token asked as it goes (`connections::lent_token`).
    Connection { owner: String, conn: fragment_proto::vault::ConnectionRef },
}

/// A run as `GET runs` shows it to a reader; `detail` is its input and
/// output, when one run is read; `shown`, whether the reader sees what may
/// hold the record that started it (`input_shown`): its input and error.
fn run_view(row: RunRow, cost_micros: Option<i64>, detail: Option<(Value, Option<Value>)>, shown: bool) -> Run {
    let (input, output) = detail.map_or((None, None), |(input, output)| (shown.then_some(input), output));
    let error = if shown { row.error } else { None };
    Run {
        id: row.id,
        op: row.op,
        via: row.via,
        trigger: row.trigger,
        principal: npub::display(&row.principal),
        status: row.status,
        attempt: row.attempt,
        depth: row.depth,
        created_at: row.created_at,
        finished_at: row.finished_at,
        error,
        input,
        output,
        cost_micros,
        withheld: !shown,
    }
}

/// A `steps` row: one step's answer as the cell kept it.
#[derive(Deserialize)]
struct StepRow {
    idx: i64,
    kind: String,
    /// The value's JSON text, or none when the step failed.
    value: Option<String>,
    error: Option<String>,
}

impl StepRow {
    fn size(&self) -> usize {
        self.kind.len() + self.value.as_ref().map_or(0, String::len) + self.error.as_ref().map_or(0, String::len)
    }

    /// Only the cell writes `steps`, and its CHECK keeps exactly one of
    /// value and error: anything else is corruption.
    fn answer(self) -> StepResult {
        let outcome = match (self.value, self.error) {
            (Some(v), None) => StepOutcome::Value(crate::json_text(&v).unwrap_or_else(|e| panic!("steps.value is the JSON the cell wrote: {e}"))),
            (None, Some(e)) => StepOutcome::Error(e),
            _ => panic!("a steps row holds a value or an error, not both or neither"),
        };
        StepResult { kind: self.kind, outcome }
    }
}

/// What admits a delivery to a fragment's inbox: its inbox token, or, when
/// its code names an inbox (`InboxSecret`), its secret, by the delivery's
/// headers.
pub(crate) enum Admits {
    Token(String),
    Code { inbox: InboxDecl, headers: Headers },
}

/// What app code is handed of a record (a trigger's run, an inbox's
/// answer query): `{channel, record}`, the record as it was before the
/// platform stamped who wrote it and whose ask it was (FIN-615), so an
/// app's own input schema reads it as it always has.
fn app_input(record: &ChannelRecord) -> Value {
    let unstamped = ChannelRecord { author: None, asker: None, schedule: None, mandate: None, ..record.clone() };
    json!({ "channel": record.channel, "record": unstamped })
}

impl FragmentCell {
    /// The fragment's own key: who triggered runs act as.
    pub(crate) fn own_key(&self) -> CellResult<String> {
        npub::parse(&self.must(MetaKey::Npub)?).ok_or_else(|| CellError::host("the stored npub does not parse"))
    }

    /// The operations whose triggers are paused, in the order they were.
    pub(crate) fn paused_ops(&self) -> CellResult<Vec<String>> {
        let rows = self.rows("SELECT op FROM paused_ops ORDER BY at, op", vec![])?;
        Ok(rows.iter().map(|r| r["op"].as_str().expect("paused_ops.op is TEXT").to_string()).collect())
    }

    fn is_paused(&self, op: &str) -> CellResult<bool> {
        Ok(!self.rows("SELECT op FROM paused_ops WHERE op = ?", vec![op.into()])?.is_empty())
    }

    /// Where an operation's auto-pause count starts: held runs finished
    /// before its last unpause do not count.
    fn breaker_reset_at(&self, op: &str) -> CellResult<i64> {
        let rows = self.rows("SELECT reset_at FROM op_breakers WHERE op = ?", vec![op.into()])?;
        Ok(rows.first().map_or(0, |r| r["reset_at"].as_i64().expect("op_breakers.reset_at is INTEGER")))
    }

    /// Pauses or unpauses an operation's triggers; `by` is an npub or `auto`.
    /// Answers whether that changed anything.
    fn set_paused(&self, op: &str, paused: bool, by: &str, why: &str) -> CellResult<bool> {
        let now = SqlStorageValue::Integer(js::now_ms());
        let changed = if paused {
            self.rows("INSERT INTO paused_ops (op, by, at) VALUES (?, ?, ?) ON CONFLICT (op) DO NOTHING RETURNING op", vec![op.into(), by.into(), now])?
        } else {
            let gone = self.rows("DELETE FROM paused_ops WHERE op = ? RETURNING op", vec![op.into()])?;
            if !gone.is_empty() {
                // held runs from before the unpause no longer count toward the next auto-pause
                self.exec(
                    "INSERT INTO op_breakers (op, reset_at) VALUES (?, ?) ON CONFLICT (op) DO UPDATE SET reset_at = excluded.reset_at",
                    vec![op.into(), now],
                )?;
            }
            gone
        };
        if changed.is_empty() {
            return Ok(false);
        }
        assert_eq!(self.is_paused(op)?, paused, "the pause of {op} was written");
        let kind = match (paused, by) {
            (true, "auto") => "op.auto-paused",
            (true, _) => "op.paused",
            (false, _) => "op.unpaused",
        };
        let summary = if why.is_empty() { format!("{op} by {by}") } else { format!("{op} by {by}: {why}") };
        self.event(kind, &summary, json!({ "op": op, "by": by }));
        Ok(true)
    }

    /// Records a run: queued to start, or blocked. The alarm starts queued
    /// runs (`launch_queued`), armed once the caller is done writing.
    pub(crate) fn start_run(&self, r: NewRun<'_>) -> CellResult<Started> {
        if let Some((id, sha)) = r.call {
            // keyed by its caller, and the asker they act for if another
            let prior = self.rows(
                "SELECT id, status, input_sha FROM runs WHERE principal = ? AND call_id = ? AND asker IS ?",
                vec![r.principal.into(), id.into(), r.asker.map_or(SqlStorageValue::Null, Into::into)],
            )?;
            if let Some(p) = prior.first() {
                if p["input_sha"].as_str() != Some(sha) {
                    return Err(CellError::new(ErrorCode::ConflictingBody, "this operation id was already used with a different input"));
                }
                let status = p["status"].as_str().and_then(RunStatus::parse).expect("runs.status is a run status");
                return Ok(Started { id: p["id"].as_i64().expect("runs.id is INTEGER"), status, replayed: true });
            }
        }
        let triggered = r.via.triggered();
        let now = js::now_ms();
        let blocked = if r.depth > limits::HOP_DEPTH_MAX {
            let why = format!("{} hops deep: triggered runs chained past the budget of {} (a loop?)", r.depth, limits::HOP_DEPTH_MAX);
            self.event("cycle.detected", &format!("{}: {why}", r.op), json!({ "op": r.op, "depth": r.depth }));
            Some(why)
        } else if triggered && self.is_paused(r.op)? {
            Some(format!("{} is paused (`fragment unpause`)", r.op))
        } else if let Some(why) = r.owner_read_only.filter(|_| triggered) {
            Some(format!("{}: its triggers start no runs until then", crate::meter::read_only_refusal(why).message))
        } else if triggered
            && fragment_core::connectors::trips_hourly_breaker(
                self.count_of(
                    "SELECT COUNT(*) AS n FROM runs WHERE op = ? AND via NOT IN ('call', 'job') AND status != 'blocked' AND created_at > ?",
                    vec![r.op.into(), SqlStorageValue::Integer(now - 3_600_000)],
                )?,
                self.runs_connector()?,
            )
        {
            let why = format!("{} triggered runs in the last hour", limits::TRIGGERED_RUNS_PER_HOUR);
            self.set_paused(r.op, true, "auto", &why)?;
            Some(format!("{} was paused: {why}", r.op))
        } else {
            None
        };
        let status = if blocked.is_some() { RunStatus::Blocked } else { RunStatus::Queued };
        let (call_id, sha) = match r.call {
            Some((id, sha)) => (SqlStorageValue::from(id), SqlStorageValue::from(sha)),
            None => (SqlStorageValue::Null, SqlStorageValue::Null),
        };
        let opt = |s: Option<&str>| s.map_or(SqlStorageValue::Null, SqlStorageValue::from);
        let finished = if blocked.is_some() { SqlStorageValue::Integer(now) } else { SqlStorageValue::Null };
        let rows = self.rows(
            "INSERT INTO runs (op, via, trigger, principal, asker, acting_for, role, depth, call_id, input_sha, input, status, attempt, error, created_at, finished_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?) RETURNING id",
            vec![
                r.op.into(),
                r.via.as_str().into(),
                opt(r.trigger.as_deref()),
                r.principal.into(),
                opt(r.asker),
                opt(r.acting_for),
                r.role.as_str().into(),
                SqlStorageValue::Integer(r.depth.into()),
                call_id,
                sha,
                r.input.to_string().into(),
                status.as_str().into(),
                opt(blocked.as_deref()),
                SqlStorageValue::Integer(now),
                finished,
            ],
        )?;
        // A blocked run is its own record (no event each: a paused inbox would flood the log).
        let id = rows.first().and_then(|r| r["id"].as_i64()).ok_or_else(|| CellError::host("a run insert returned no id"))?;
        Ok(Started { id, status, replayed: false })
    }

    pub(crate) fn count_of(&self, q: &str, binds: Vec<SqlStorageValue>) -> CellResult<u64> {
        Ok(self.rows(q, binds)?.first().and_then(|r| r["n"].as_u64()).expect("COUNT(*) answers one integer"))
    }

    /// A run's name beyond this fragment: unique across the fleet (the
    /// Workflow binding is shared by every fragment, and a vendor scopes
    /// idempotency keys by account) and across a deleted fragment's
    /// reincarnations.
    fn run_key(&self, run: i64) -> CellResult<String> {
        let [npub, created_at] = self.metas([MetaKey::Npub, MetaKey::CreatedAt])?;
        let (npub, created_at) = (npub.ok_or_else(|| missing(MetaKey::Npub))?, created_at.ok_or_else(|| missing(MetaKey::CreatedAt))?);
        Ok(format!("{}-{}-r{run}", &npub[5..25], created_at))
    }

    /// A Workflow instance id: one per attempt of a run.
    fn instance_id(&self, run: i64, attempt: u32) -> CellResult<String> {
        Ok(format!("{}-a{attempt}", self.run_key(run)?))
    }

    /// Starts the Workflows of queued runs (at most `LAUNCH_BATCH`), from
    /// the alarm alone and as its first call out (`alarm`), all in one
    /// `createBatch`, with nothing awaited before it. A Workflow keeps the
    /// subrequest budget of the call that made it, and on Cloudflare a call
    /// a busy object makes after an await may take another request's deeper
    /// budget: started behind other calls, runs lost 2 hops a generation
    /// until a job's next call into an object failed ("Subrequest depth
    /// limit exceeded") or `createBatch` made nothing (the D2b depth spike;
    /// xtask/src/guards.rs holds the order). A request arms the alarm
    /// (`arm_launch`). A failure leaves them queued, tried again
    /// `QUEUED_RETRY_MS` later. Answers how many it started.
    pub(crate) async fn launch_queued(&self) -> usize {
        // a release that may not read this storage starts nothing, and an
        // ended life has nothing to start
        if self.schema.refused() || !matches!(self.meta(MetaKey::CreatedAt), Ok(Some(_))) {
            return 0;
        }
        // one launcher at a time, held with no await
        if self.launching.replace(true) {
            return 0;
        }
        let _one = Launching(&self.launching);
        // a start that cannot be made is tried again later, never at once
        let later = || {
            let _ = self.set_meta(MetaKey::LaunchRetryAt, &(js::now_ms() + QUEUED_RETRY_MS).to_string());
        };
        let retry: i64 = self.meta(MetaKey::LaunchRetryAt).ok().flatten().and_then(|s| s.parse().ok()).unwrap_or(0);
        if retry > js::now_ms() {
            return 0;
        }
        let Ok(rows) =
            self.rows(&format!("SELECT {RUN_COLUMNS} FROM runs WHERE status = 'queued' ORDER BY id LIMIT ?"), vec![SqlStorageValue::Integer(LAUNCH_BATCH as i64)])
        else {
            later();
            return 0;
        };
        // most passes queue nothing: they read no more than this
        if rows.is_empty() {
            return 0;
        }
        let (Ok(name), Ok(incarnation)) = (self.name(), self.must(MetaKey::CreatedAt)) else {
            later();
            return 0;
        };
        let mut runs = Vec::with_capacity(rows.len());
        for run in rows.iter().map(run_row) {
            let Ok(instance) = self.instance_id(run.id, run.attempt) else {
                later();
                return 0;
            };
            let params = json!({ "fragment": name, "incarnation": incarnation, "run": run.id, "attempt": run.attempt });
            runs.push((instance, params, run));
        }
        let items: Vec<(&str, &Value)> = runs.iter().map(|(instance, params, _)| (instance.as_str(), params)).collect();
        let made = js::jobs_create_batch(self.env.as_ref(), &items).await;
        if self.cfg.test_hooks {
            self.held_launch().await;
        }
        // a life ended, or made again, while the batch was asked: nothing is
        // written into the next (its runs' ids start again from 1, ended.rs),
        // and its Workflows stop at their first call (`current_run`)
        if self.meta(MetaKey::CreatedAt).ok().flatten().as_deref() != Some(incarnation.as_str()) {
            return 0;
        }
        if let Err(e) = made {
            let ids: Vec<i64> = runs.iter().map(|(_, _, run)| run.id).collect();
            self.event("run.launch-failed", &format!("{} queued runs: their Workflows did not start: {}", ids.len(), e.message), json!({ "runs": ids }));
            later();
            return 0;
        }
        for (_, _, run) in &runs {
            let (id, attempt) = (run.id, run.attempt);
            let _ = self.exec(
                "UPDATE runs SET status = 'running', launched_at = ? WHERE id = ? AND attempt = ? AND status = 'queued'",
                vec![SqlStorageValue::Integer(js::now_ms()), SqlStorageValue::Integer(id), SqlStorageValue::Integer(attempt.into())],
            );
            self.event("run.started", &format!("{} run #{id} (attempt {attempt}, via {})", run.op, run.via.as_str()), json!({ "run": id, "attempt": attempt }));
        }
        runs.len()
    }

    /// The run a Workflow callback is for, if it is of this fragment's
    /// life (a Workflow from a deleted fragment's earlier life stops), and
    /// still that attempt and unfinished (a replay or a finish makes older
    /// instances stop).
    fn current_run(&self, incarnation: &str, run: i64, attempt: u32) -> CellResult<Option<RunRow>> {
        if self.meta(MetaKey::CreatedAt)?.as_deref() != Some(incarnation) {
            return Ok(None);
        }
        let rows = self.rows(
            &format!("SELECT {RUN_COLUMNS} FROM runs WHERE id = ? AND attempt = ? AND status IN ('queued', 'running')"),
            vec![SqlStorageValue::Integer(run), SqlStorageValue::Integer(attempt.into())],
        )?;
        let Some(mut current) = rows.first().map(run_row) else { return Ok(None) };
        if current.status == RunStatus::Queued {
            // its Workflow called before the launch that created it returned
            self.exec(
                "UPDATE runs SET status = 'running', launched_at = ? WHERE id = ? AND status = 'queued'",
                vec![SqlStorageValue::Integer(js::now_ms()), SqlStorageValue::Integer(run)],
            )?;
            current.status = RunStatus::Running;
        }
        Ok(Some(current))
    }

    /// Records a run's outcome (once: a second report is ignored).
    fn finish_run(&self, run: &RunRow, outcome: Result<Value, String>) -> CellResult<()> {
        let (id, attempt, op) = (run.id, run.attempt, run.op.as_str());
        let (status, output, error) = match &outcome {
            Ok(v) => (RunStatus::Succeeded, SqlStorageValue::from(v.to_string()), SqlStorageValue::Null),
            Err(e) => (RunStatus::Held, SqlStorageValue::Null, SqlStorageValue::from(clip(e))),
        };
        let now = js::now_ms();
        let changed = self.rows(
            "UPDATE runs SET status = ?, output = ?, error = ?, finished_at = ? WHERE id = ? AND attempt = ? AND status IN ('queued', 'running') RETURNING id",
            vec![status.as_str().into(), output, error, SqlStorageValue::Integer(now), SqlStorageValue::Integer(id), SqlStorageValue::Integer(attempt.into())],
        )?;
        if changed.is_empty() {
            return Ok(());
        }
        // No callback of this attempt is answered from here on, and a
        // replay takes its steps afresh: the kept answers go.
        self.exec("DELETE FROM steps WHERE run = ?", vec![SqlStorageValue::Integer(id)])?;
        match outcome {
            Ok(_) => {
                // what its paid steps bought is kept for a replay, which a run that succeeded has none of
                self.exec("DELETE FROM paid WHERE run = ?", vec![SqlStorageValue::Integer(id)])?;
                self.event("run.succeeded", &format!("{op} run #{id}"), json!({ "op": op, "run": id }))
            }
            Err(e) => {
                // the event log and a pause's reason are every viewer's: a
                // run's error goes there only when a viewer may see it
                let said = match self.input_shown(Role::Viewer, run)? {
                    true => clip(&e),
                    false => "its error is withheld (it may hold a record of a channel viewers do not read)".to_string(),
                };
                self.event("run.held", &format!("{op} run #{id}: {said}"), json!({ "op": op, "run": id, "attempt": attempt }));
                let since = self.breaker_reset_at(op)?;
                let held = self.count_of(
                    "SELECT COUNT(*) AS n FROM runs WHERE op = ? AND status = 'held' AND finished_at > ?",
                    vec![op.into(), SqlStorageValue::Integer((now - limits::AUTO_PAUSE_WINDOW_MS).max(since))],
                )?;
                // only installed code says an operation is gone, and one it
                // no longer has is paused no more (`forget_undeclared_pauses`):
                // a run of it held after the install pauses nothing
                let gone = matches!(self.declared(op), Err(e) if e.code == ErrorCode::UnknownOperation);
                if held >= limits::AUTO_PAUSE_HELD && !gone {
                    let why = format!("{held} held runs in {} minutes; last: {said}", limits::AUTO_PAUSE_WINDOW_MS / 60_000);
                    self.set_paused(op, true, "auto", &why)?;
                }
            }
        }
        Ok(())
    }

    /// The Workflow gave up (`JobFinish`): the run is held with its error.
    pub(crate) fn job_finish(&self, call: JobFinish) -> CellResult<()> {
        if let Some(run) = self.current_run(&call.incarnation, call.run, call.attempt)? {
            self.finish_run(&run, Err(call.error))?;
        }
        Ok(())
    }

    /// The Workflow's advance (`JobAdvance`).
    pub(crate) async fn job_advance(&self, call: JobAdvance) -> CellResult<Value> {
        let (run_id, attempt, count) = (call.run, call.attempt, call.count);
        let Some(run) = self.current_run(&call.incarnation, run_id, attempt)? else { return Ok(json!({ "stop": true })) };
        let fail = |why: String| -> CellResult<Value> {
            self.finish_run(&run, Err(why.clone()))?;
            Ok(json!({ "failed": why }))
        };
        if count as usize > limits::JOB_STEPS_MAX {
            return Err(CellError::invalid(format!("an advance after {count} steps; a job takes at most {}", limits::JOB_STEPS_MAX)));
        }
        if let Some(f) = call.failed {
            if f.index.checked_add(1) != Some(count) {
                return Err(CellError::invalid(format!("step {} ran out of retries, but the advance is after {count} steps", f.index)));
            }
            self.keep_step(run_id, attempt, f.index, &StepResult { kind: f.kind, outcome: StepOutcome::Error(clip(&f.error)) })?;
        }
        // Test fleets: an advance after the first step waits while the
        // `hold-advances` lever is on, so a test acts on a run it knows is
        // between steps (a latch, not a clock)
        if self.cfg.test_hooks && count > 0 {
            self.held_advance(run_id).await?;
        }
        // An attempt runs on the code installed at its first advance: its
        // kept answers fit that code's steps alone, so an advance on other
        // code starts the run over, as the next attempt on the code then.
        let code = self.installed_code()?;
        if count == 0 {
            self.exec("UPDATE runs SET code = ? WHERE id = ?", vec![code.as_deref().map_or(SqlStorageValue::Null, SqlStorageValue::from), SqlStorageValue::Integer(run_id)])?;
        } else if code != run.code {
            if attempt >= CODE_CHANGED_ATTEMPTS_MAX {
                return fail(format!("the app's code changed under attempt {attempt} too: replay it to run on the code installed now"));
            }
            return self.start_over(&run).await;
        }
        let results = match self.kept_answers(run_id, attempt, count)? {
            Kept::All(results) => results,
            Kept::Missing(index) => return fail(format!("step {index} has no kept answer: replay it")),
            Kept::TooLarge => return fail(format!("its step results are over {} bytes together", limits::JOB_RESULTS_MAX_BYTES)),
        };
        let op = run.op.clone();
        let input = self.run_input(run_id)?;
        let decl = match self.declared(&op) {
            Ok(d) => d,
            Err(e) => return fail(format!("{op}: {}", e.message)),
        };
        match decl.kind {
            // A triggered mutation is a run of one step: the call.
            OpKind::Mutation => match results.into_iter().next() {
                None => Ok(json!({ "step": NextStep { index: 0, step: Step::Call { op, input } } })),
                Some(result) => {
                    match result.outcome {
                        StepOutcome::Error(e) => fail(e),
                        StepOutcome::Value(v) => {
                            self.finish_run(&run, Ok(v))?;
                            Ok(json!({ "done": true }))
                        }
                    }
                }
            },
            OpKind::Job => {
                let facet = self.facet()?;
                self.sweep(&facet).await?;
                // told whose ask it runs, as an op is (`ops::told`): its
                // asker, beside its agent; its signer stays the ledger's
                let (told, agent) = crate::ops::told(&run.principal, run.acting_for());
                let meta = json!({
                    "principal": told,
                    "agent": agent,
                    "role": run.role,
                    "run": run_id,
                    "attempt": attempt,
                    "via": run.via.as_str(),
                    "fragment": self.name()?,
                    "channels": self.declared_channel_names()?,
                    // a connector's binding, its door's (doors.rs), or null
                    "door": self.job_door()?,
                    // where outside senders reach its inbox (a webhook's
                    // URL): the public inbox's origin, else the platform's,
                    // as a page's hello says (live.rs), never a home's
                    "inbox": format!("{}/api/f/{}/inbox", self.cfg.inbox().unwrap_or_else(|| self.cfg.platform()), self.name()?),
                });
                let results: Vec<Value> = results.iter().map(|r| serde_json::to_value(r).expect("a step result serializes")).collect();
                let answer = facet.call("__job", &[op.as_str().into(), input, meta, Value::Array(results)]).await.map_err(|e| match e.code {
                    ErrorCode::NodeFull => e,
                    _ => CellError::host(format!("the app facet: {}", e.message)),
                })?;
                if let Some(next) = answer.get("next") {
                    let index = next["index"].as_u64().unwrap_or(u64::MAX);
                    if index >= limits::JOB_STEPS_MAX as u64 {
                        return fail(format!("a job takes at most {} steps", limits::JOB_STEPS_MAX));
                    }
                    // the platform code asks for the first step it has no answer for
                    if index != u64::from(count) {
                        return fail(format!("the job asked for step {index} after {count} steps: the app broke its platform code"));
                    }
                    // A sleep is the Workflow's own step: its answer (nothing)
                    // is kept as it is handed out, and read once it is over.
                    if next["kind"] == "sleep" {
                        self.keep_step(run_id, attempt, count, &StepResult { kind: "sleep".into(), outcome: StepOutcome::Value(Value::Null) })?;
                    }
                    return Ok(json!({ "step": next }));
                }
                if answer["done"] == true {
                    self.finish_run(&run, Ok(answer["output"].clone()))?;
                    return Ok(json!({ "done": true }));
                }
                if let Some(why) = answer["failed"].as_str() {
                    // the platform code catches the job's throw: a runtime
                    // limit on the facet stops it here, as a thrown one does
                    facet.stop_at_limit(why);
                    return fail(why.to_string());
                }
                if answer["error"] == "unknown_operation" {
                    return fail(format!("the app has no method {op:?}"));
                }
                Err(CellError::host(format!("the facet's platform code answered {answer}")))
            }
            OpKind::Query => fail(format!("{op} is a query; queries do not run as jobs")),
        }
    }

    /// A run whose app code changed under its attempt (`advance`) starts
    /// over as the next one, on the code installed now, as a replay does
    /// (its steps afresh; a call step's operation id is the same in every
    /// attempt), with no one to ask: a template's release moves under its
    /// fragments' triggered runs. Its Workflow is told to stop.
    async fn start_over(&self, run: &RunRow) -> CellResult<Value> {
        let (id, attempt) = (run.id, run.attempt);
        let moved = self.rows(
            "UPDATE runs SET status = 'queued', attempt = attempt + 1, code = NULL, launched_at = NULL
             WHERE id = ? AND attempt = ? AND status IN ('queued', 'running') RETURNING attempt",
            vec![SqlStorageValue::Integer(id), SqlStorageValue::Integer(attempt.into())],
        )?;
        if !moved.is_empty() {
            self.exec("DELETE FROM steps WHERE run = ?", vec![SqlStorageValue::Integer(id)])?;
            let summary = format!("{} run #{id}: the app's code changed under attempt {attempt}; attempt {} starts on the new code", run.op, attempt + 1);
            self.event("run.restarted", &summary, json!({ "run": id, "attempt": attempt + 1 }));
            self.later();
        }
        Ok(json!({ "stop": true }))
    }

    /// Whether queued runs wait to start now (`launch_due_at`, no failed
    /// start's retry pending): the alarm's pass then leaves its card's shot
    /// for the next pass, which starts them first.
    pub(crate) fn launch_waiting(&self) -> CellResult<bool> {
        Ok(self.launch_due_at()?.is_some_and(|at| at <= js::now_ms()))
    }

    /// Test fleets: waits while `hold-card` is on, at most
    /// `TEST_HOLD_MAX_MS`, the alarm's pass where it chooses its card's shot.
    pub(crate) async fn held_card(&self) {
        for _ in 0..TEST_HOLD_MAX_MS / TEST_HOLD_POLL_MS {
            if !self.test_hold_card.get().0 {
                break;
            }
            self.test_hold_card.set((true, true));
            Delay::from(Duration::from_millis(TEST_HOLD_POLL_MS)).await;
        }
        self.test_hold_card.set((self.test_hold_card.get().0, false));
    }

    /// Test fleets: waits while `hold-launch` is on, at most
    /// `TEST_HOLD_MAX_MS`, a batch made and not yet written (`waiting`).
    async fn held_launch(&self) {
        for _ in 0..TEST_HOLD_MAX_MS / TEST_HOLD_POLL_MS {
            if !self.test_hold_launch.get().0 {
                break;
            }
            self.test_hold_launch.set((true, true));
            Delay::from(Duration::from_millis(TEST_HOLD_POLL_MS)).await;
        }
        self.test_hold_launch.set((self.test_hold_launch.get().0, false));
    }

    /// Test fleets: waits while `hold-advances` is on, at most
    /// `TEST_HOLD_MAX_MS`, naming the held run (`advance-held`).
    async fn held_advance(&self, run: i64) -> CellResult<()> {
        assert!(self.cfg.test_hooks, "only a test fleet holds an advance");
        for _ in 0..TEST_HOLD_MAX_MS / TEST_HOLD_POLL_MS {
            if self.meta(MetaKey::TestHoldAdvances)?.is_none() {
                return Ok(());
            }
            self.set_meta(MetaKey::TestAdvanceHeld, &run.to_string())?;
            Delay::from(Duration::from_millis(TEST_HOLD_POLL_MS)).await;
        }
        Ok(())
    }

    /// The kept answers of a run's first `count` steps, in order, or why the
    /// run cannot go on: the first step without one, or answers that are
    /// over their limit together.
    fn kept_answers(&self, run: i64, attempt: u32, count: u32) -> CellResult<Kept> {
        let rows: Vec<StepRow> = self.typed(
            "SELECT idx, kind, value, error FROM steps WHERE run = ? AND attempt = ? AND idx < ? ORDER BY idx",
            vec![SqlStorageValue::Integer(run), SqlStorageValue::Integer(attempt.into()), SqlStorageValue::Integer(count.into())],
        )?;
        let mut answers = Vec::with_capacity(rows.len());
        let mut bytes = 0;
        for row in rows {
            if row.idx != answers.len() as i64 {
                break;
            }
            bytes += row.size();
            if bytes > limits::JOB_RESULTS_MAX_BYTES {
                return Ok(Kept::TooLarge);
            }
            answers.push(row.answer());
        }
        if answers.len() != count as usize {
            return Ok(Kept::Missing(answers.len()));
        }
        Ok(Kept::All(answers))
    }

    /// Keeps a step's answer, once: a second answer for the same step (a
    /// retry that raced the first) leaves the first.
    fn keep_step(&self, run: i64, attempt: u32, index: u32, answer: &StepResult) -> CellResult<()> {
        let (value, error) = match &answer.outcome {
            StepOutcome::Value(v) => (SqlStorageValue::from(v.to_string()), SqlStorageValue::Null),
            StepOutcome::Error(e) => (SqlStorageValue::Null, SqlStorageValue::from(e.as_str())),
        };
        self.exec(
            "INSERT INTO steps (run, attempt, idx, kind, value, error) VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT DO NOTHING",
            vec![
                SqlStorageValue::Integer(run),
                SqlStorageValue::Integer(attempt.into()),
                SqlStorageValue::Integer(index.into()),
                answer.kind.as_str().into(),
                value,
                error,
            ],
        )
    }

    /// Whether a step has a kept answer.
    fn is_kept(&self, run: i64, attempt: u32, index: u32) -> CellResult<bool> {
        let rows = self.rows(
            "SELECT idx FROM steps WHERE run = ? AND attempt = ? AND idx = ?",
            vec![SqlStorageValue::Integer(run), SqlStorageValue::Integer(attempt.into()), SqlStorageValue::Integer(index.into())],
        )?;
        Ok(!rows.is_empty())
    }

    /// A run's input, as the call or trigger that started it gave it.
    fn run_input(&self, run: i64) -> CellResult<Value> {
        let rows = self.rows("SELECT input FROM runs WHERE id = ?", vec![SqlStorageValue::Integer(run)])?;
        let row = rows.first().ok_or_else(|| CellError::host(format!("run #{run} went while it ran")))?;
        Ok(stored_json(row, "input"))
    }

    /// The Workflow's effect (`JobEffect`): one step, performed and its
    /// answer kept (a value, or a lasting failure the job sees) before the
    /// reply; a passing failure is a 502, which the Workflow retries. A
    /// step that already has a kept answer (its reply was lost) is not
    /// performed again; one kept as another kind (a job that did not reach
    /// its steps in the same order) is the next advance's to refuse, in the
    /// app's platform code.
    pub(crate) async fn job_effect(&self, call: JobEffect) -> CellResult<Value> {
        let Some(run) = self.current_run(&call.incarnation, call.run, call.attempt)? else { return Ok(json!({ "stop": true })) };
        let index = call.index;
        if index as usize >= limits::JOB_STEPS_MAX {
            return Err(CellError::invalid(format!("step {index}: a job takes at most {} steps", limits::JOB_STEPS_MAX)));
        }
        if !self.is_kept(run.id, run.attempt, index)? {
            let out = match Step::from_parts(&call.kind, call.args) {
                Ok(step) => self.perform(&run, index, step, call.tried, call.waited, call.wait_run).await,
                // the args come from the app's realm: the job sees why, and may catch it
                Err(why) => Err(permanent(format!("step {index} ({}): {why}", call.kind))),
            };
            // its life ended while it ran (the name deleted, maybe made
            // again): nothing of it is kept in another's (FIN-678)
            if self.meta(MetaKey::CreatedAt)?.as_deref() != Some(call.incarnation.as_str()) {
                return Ok(json!({ "stop": true }));
            }
            let outcome = match out {
                Ok(v) => StepOutcome::Value(v),
                Err(StepFail::Permanent(m)) => StepOutcome::Error(clip(&m)),
                Err(StepFail::Retry(m)) => return Err(CellError::new(ErrorCode::UpstreamFailed, m)),
                Err(StepFail::Wait { ms, run }) => return Ok(json!({ "wait_ms": ms, "wait_run": run })),
            };
            let mut answer = StepResult { kind: call.kind, outcome };
            // the job's body reads every answer back at each later step
            let size = serde_json::to_string(&answer).expect("a step result serializes").len();
            if size > limits::RESULT_MAX_BYTES {
                answer.outcome = StepOutcome::Error(format!("the step's result is over {} bytes", limits::RESULT_MAX_BYTES));
            }
            self.keep_step(run.id, run.attempt, index, &answer)?;
            // lost after the step ran and its answer was kept: the Workflow tries it again
            self.test_countdown(MetaKey::TestDropEffects, "the step's answer was lost on its way back")?;
        }
        self.later();
        Ok(json!({ "kept": index }))
    }

    /// Performs one step of `run`, on the Workflow's try `tried` of it.
    async fn perform(&self, run: &RunRow, index: u32, step: Step, tried: Option<u32>, waited: u32, wait_run: Option<i64>) -> Result<Value, StepFail> {
        match step {
            Step::Call { op, input } => self.step_call(run, index, &op, input).await,
            Step::Fetch(f) => self.step_fetch(run, index, f).await,
            Step::Publish { channel, kind, body } => self.step_publish(run, index, &channel, &kind, body).await,
            Step::Push { who, payload } => {
                let key = format!("{JOB_ID_PREFIX}{}:{index}", run.id);
                match self.send_push(&key, &who, &payload) {
                    Ok(n) => Ok(json!({ "queued": n })),
                    Err(e) if e.code == ErrorCode::HostFailed => Err(StepFail::Retry(e.public_message())),
                    Err(e) => Err(permanent(e.message)),
                }
            }
            Step::Sleep { .. } => Err(permanent("a sleep is the Workflow's own step; the platform performs none")),
            Step::FilesRead { path } => self.read_main(&path).await.map_err(settle_files).map(|f| f.map_or(Value::Null, crate::files::content_json)),
            Step::FilesList { prefix } => self.list_main(&prefix).map(Value::Array).map_err(settle_files),
            Step::FilesStat { path } => Ok(self.stat_main(&path).await.map_err(settle_files)?.unwrap_or(Value::Null)),
            Step::FilesWrite(w) => {
                let bytes = w.content.into_bytes().map_err(permanent)?;
                if fragment_core::blob::parse(&bytes).is_some() {
                    return Err(permanent(format!("{}: an app does not write blob pointers", w.path)));
                }
                if bytes.len() > limits::FILE_WRITE_MAX_BYTES {
                    return Err(settle_files(CellError::too_large("the files written", bytes.len(), limits::FILE_WRITE_MAX_BYTES)));
                }
                self.step_write(run, index, &w.path, Some(bytes), w.expect).await
            }
            Step::FilesWriteBlob(w) => {
                // a replay's, written before: the upload may be collected by now
                if let Some(commit) = self.committed(&write_key(run, index)).map_err(settle_files)? {
                    return Ok(json!({ "commit": commit }));
                }
                // under a blob's size, or a pointer: past what an app's own
                // bytes may be, as a drawing's are (`store_media`)
                let bytes = self.blob_file(&w.sha256).await?;
                self.step_write(run, index, &w.path, Some(bytes), w.expect).await
            }
            Step::FilesWriteBatch { writes } => self.step_write_batch(run, index, writes).await,
            Step::FilesRemove { path, expect } => self.step_write(run, index, &path, None, expect).await,
            ai @ (Step::AiText(_) | Step::AiDecide(_) | Step::AiImage(_) | Step::AiVideo(_)) => {
                self.step_ai(run, index, &ai, tried).await
            }
            // what the fragment's own page reads, read for its code: who is
            // in it, their names, and who is here
            Step::Members {} => self.member_list().map(|l| json!(l)).map_err(|e| StepFail::Retry(e.public_message())),
            Step::Read { fragment, op, input } => self.step_read(run, index, &fragment, &op, input).await,
            Step::Invoke { fragment, op, input, wait } => self.step_invoke(run, index, &fragment, &op, input, wait, waited, wait_run).await,
            Step::People { ids } => {
                if ids.len() > fragment_core::steps::PEOPLE_MAX {
                    return Err(permanent(format!("job.people names at most {} identities at once", fragment_core::steps::PEOPLE_MAX)));
                }
                // the fragment's own code shows its members' emails, as its
                // members see them, and its agents as its page does
                let emails_of = self.members_among(&ids).map_err(|e| StepFail::Retry(e.public_message()))?;
                match self.people(ids, emails_of).await {
                    Ok(answer) => Ok(json!(answer)),
                    Err(e) if e.code == ErrorCode::InvalidRequest => Err(permanent(e.message)),
                    Err(e) => Err(StepFail::Retry(e.public_message())),
                }
            }
            Step::Presence {} => Ok(json!({ "here": self.present() })),
        }
    }

    /// `job.call(op, input)`: as the run's principal, with the step as its
    /// operation id, so a retried or replayed step is a replay.
    async fn step_call(&self, run: &RunRow, index: u32, op: &str, input: Value) -> Result<Value, StepFail> {
        let decl = self.declared(op).map_err(|e| permanent(e.message))?;
        if run.role < decl.role {
            return Err(permanent(format!("{op} needs the {} role; this run acts as {}", decl.role.as_str(), run.role.as_str())));
        }
        let child = decl.kind == OpKind::Job;
        // whom the run acts for is its call's too; its asker, if another
        // than its agent's owner, keys and caps the call as it does the run
        let inv = Invocation {
            principal: &run.principal,
            asker: run.acting_for(),
            other: run.asker.as_deref(),
            role: run.role,
            op,
            decl,
            id: format!("{JOB_ID_PREFIX}{}:{index}", run.id),
            input,
            depth: if child { run.depth + 1 } else { run.depth },
            via: Via::Job,
            trigger: Some(format!("run {}", run.id)),
        };
        match self.invoke(inv).await {
            // a step's value is a tree (its answers are stored as JSON with the run's)
            Ok(r) => crate::json_text(r.result.get()).map_err(|e| permanent(format!("{op}: its result does not read as JSON: {e}"))),
            Err(e) => match e.code {
                ErrorCode::HostFailed | ErrorCode::UpstreamFailed => Err(StepFail::Retry(e.public_message())),
                _ => Err(permanent(format!("{op}: {}", e.message))),
            },
        }
    }

    /// `job.fetch(url, init)`: the fragment's one way out. Header values,
    /// and the URL's path and query, may name secrets as `{{NAME}}`; they
    /// are opened here, at the egress point, and never reach the app (a
    /// failure's message names a URL's secrets as their placeholders). A step is performed at least once (a
    /// crash after the request, before its answer is kept, sends it again),
    /// so a request that may change something names its step in an
    /// `Idempotency-Key`, the same on every try and replay, unless the job
    /// named its own: a vendor that honours the header acts on it once.
    /// Resolves one `{{NAME}}` placeholder for a fetch to `url`: the app's own
    /// secret first (local precedence: a host refusal never falls through to
    /// Vault), else one lent by its owner's Vault (`lent`), which may be a
    /// pasted secret or a connected-account reference.
    async fn fill(&self, name: &str, url: &url::Url) -> Result<FillItem, StepFail> {
        if !valid_secret_name(name) {
            return Err(permanent(format!("{{{{{name}}}}} is not a secret name (^[A-Z][A-Z0-9_]*$)")));
        }
        // its hosts and its sealed value read in one statement, so the value
        // opened is the one those hosts were set with
        let Some(stored) = self.stored_secret(name).map_err(|e| StepFail::Retry(e.public_message()))? else {
            return self.lent(name, url).await;
        };
        fragment_core::secrets::may_fill(&stored.hosts, url, self.cfg.egress_local).map_err(|why| permanent(why.message(name)))?;
        let secret = self.open_secret(name, &stored.sealed).await.map_err(|e| StepFail::Retry(e.public_message()))?;
        Ok(FillItem::Secret {
            value: String::from_utf8(secret).map_err(|_| permanent(format!("secret {name} is not UTF-8 text")))?,
            lent: false,
        })
    }

    /// Secret or connected account `name` lent by its owner's Vault (FIN-615,
    /// FIN-1101; docs/secrets.md, "A person's Vault"), for a fetch to `url`,
    /// where the app holds none of its own by that name. An owner who is no
    /// person (an org's app) has no Vault; whether a lend goes at all is
    /// `permit::may_use`'s, for whoever's run this is.
    async fn lent(&self, name: &str, url: &url::Url) -> Result<FillItem, StepFail> {
        let retry = |e: CellError| StepFail::Retry(e.public_message());
        let needs = || permanent(format!("This app needs {name}. Its owner can lend it from their Vault, or an editor can set the app's own."));
        let (owner, app) = self.app_hand().map_err(retry)?;
        let Some(owner) = owner else {
            return Err(needs());
        };
        permit::may_use(permit::Hand::App(app), permit::What::Lent).map_err(|why| permanent(format!("{name}: {}", why.message())))?;
        let host = url.host_str().unwrap_or_default().trim_end_matches('.');
        // its life's alone: the life its owner lent it to (FIN-678)
        match crate::vault::lent(&self.env, &owner, &self.name().map_err(retry)?, &self.life_key().map_err(retry)?, name, host).await {
            Ok(crate::vault::Lent::Secret(value, hosts)) => {
                fragment_core::secrets::may_fill(&hosts, url, self.cfg.egress_local).map_err(|why| permanent(why.message(name)))?;
                Ok(FillItem::Secret { value, lent: true })
            }
            Ok(crate::vault::Lent::Connection(conn)) => Ok(FillItem::Connection { owner, conn }),
            Err(e) if e.code == ErrorCode::NotConnected => Err(needs()),
            Err(e) if matches!(e.code, ErrorCode::Forbidden | ErrorCode::InvalidRequest) => Err(permanent(e.message)),
            Err(e) => Err(retry(e)),
        }
    }

    /// This app as `permit::may_use` reads it (FIN-1277), and its owner
    /// when that is a person: read before what its owner lent it is used,
    /// and again as a fetch is sent, so a change meanwhile sends none.
    fn app_hand(&self) -> CellResult<(Option<String>, permit::App)> {
        let owner = self.meta(MetaKey::Owner)?.filter(|o| npub::is_identity(o));
        let app = permit::App { person_owned: owner.is_some(), visibility: self.visibility()?, unmade: self.meta(MetaKey::Unmade)?.is_some() };
        Ok((owner, app))
    }

    /// `job.read(fragment, op, input)` (FIN-615, PR 16b): `fragment`'s query
    /// `op`, asked as this app's viewer, and only where that is its owner in
    /// person (whose own call started the run: an agent's is capped where
    /// it reads, so it reads as itself) while the app is theirs alone: no
    /// one else in it (`Sharing::only_you`), and its code never written at
    /// anyone else's ask (`MetaKey::OthersWrote`). So no one else's code
    /// reads their things, and no one else sees what it read while it stays
    /// so (SHIP IT, 2026-11-26; anyone else's view waits on the one ask, PR
    /// 10). Their reach is lent to nothing, so it is `permit::may_use`'s
    /// with what they lend (FIN-1277): never while its link opens it, nor
    /// once it was a connector that runs other code. The fragment read
    /// decides what its owner may read there, and answers a query alone
    /// (`api_op`'s `reads`). Its `result`; a refusal fails the step.
    async fn step_read(&self, run: &RunRow, index: u32, fragment: &str, op: &str, input: Value) -> Result<Value, StepFail> {
        let retry = |e: CellError| StepFail::Retry(e.public_message());
        if !fragment_proto::valid_fragment_name(fragment) || !fragment_proto::valid_op_name(op) {
            return Err(permanent("job.read names a fragment (label--suffix) and one of its queries"));
        }
        let (owner, app) = self.app_hand().map_err(retry)?;
        let owner = owner.ok_or_else(|| permanent(permit::NotUsable::NoPerson.message()))?;
        let in_person = run.acting_for().is_none() && npub::display(&run.principal) == npub::display(&owner);
        let alone = self.meta(MetaKey::OthersWrote).map_err(retry)?.is_none() && self.sharing_counts().map_err(retry)?.only_you();
        permit::may_use(permit::Hand::App(app), permit::What::Reach { in_person, alone }).map_err(|why| permanent(why.message()))?;
        let cfg = &self.cfg;
        let identity = Identity { id: owner, kind: IdentityKind::Person, owner: None, held: None, admin_of: None };
        let url = Url::parse(&format!("{}/api/f/{fragment}/reads/{op}", cfg.platform())).map_err(|e| permanent(e.to_string()))?;
        let routed = crate::routed::Routed { name: fragment.to_string(), url, signed: Some(crate::routed::Signed::new(identity, None)), credential: None };
        let body = json!({ "id": format!("read:{}:{index}", run.id), "input": input }).to_string();
        let mut resp = routed.ask(&self.env, Method::Post, &format!("/api/reads/{op}"), Some(&body), None).await.map_err(retry)?;
        let status = resp.status_code();
        let text = resp.text().await.map_err(|e| retry(CellError::from(e)))?;
        let answer: Value = crate::json_text(&text).unwrap_or(Value::Null);
        match status {
            200..=299 => Ok(answer["result"].clone()),
            429 | 500.. => Err(StepFail::Retry(format!("{fragment} answered {status}"))),
            _ => Err(permanent(format!("{fragment}: {}", answer["message"].as_str().unwrap_or("refused")))),
        }
    }

    /// `job.invoke(fragment, op, input, { wait? })` (FIN-1121): invokes `op` on
    /// `fragment` directly inside the cell as this fragment's owner, under an
    /// explicit per-target grant (`call_grants`): what its owner lent it,
    /// for whoever's run this is, its triggers' too, while it may hold a
    /// lend (`permit::may_use`, FIN-1277). What is lent is the call as its
    /// owner: whatever the target's own op does as them comes with it, a
    /// `job.read` there too while the target is theirs alone (their code).
    /// Live membership, role, and target life (`target_life`) are enforced on
    /// the target fragment on every call. When waiting on a target job, polls
    /// the originally started `wait_run` directly rather than re-invoking `op`.
    #[allow(clippy::too_many_arguments)]
    async fn step_invoke(&self, run: &RunRow, index: u32, fragment: &str, op: &str, input: Value, wait: bool, waited: u32, wait_run: Option<i64>) -> Result<Value, StepFail> {
        let retry = |e: CellError| StepFail::Retry(e.public_message());
        let name = self.name().map_err(retry)?;
        fragment_core::call_grants::check_grant_target(&name, fragment, op).map_err(permanent)?;
        if run.depth >= limits::HOP_DEPTH_MAX {
            return Err(permanent(format!("{} hops deep: cross-fragment invokes reached the hop budget of {}", run.depth + 1, limits::HOP_DEPTH_MAX)));
        }
        let (owner, app) = self.app_hand().map_err(retry)?;
        permit::may_use(permit::Hand::App(app), permit::What::Lent).map_err(|why| permanent(why.message()))?;
        let owner = owner.ok_or_else(|| permanent(permit::NotUsable::NoPerson.message()))?;
        let rows = self
            .rows("SELECT target_life FROM call_grants WHERE target = ? AND op = ?", vec![fragment.into(), op.into()])
            .map_err(retry)?;
        let Some(target_life) = rows.first().and_then(|r| r["target_life"].as_str()).map(str::to_string) else {
            return Err(permanent(format!("This app is not granted permission to invoke {fragment}/{op}.")));
        };
        let cfg = &self.cfg;
        let identity = Identity { id: owner, kind: IdentityKind::Person, owner: None, held: None, admin_of: None };
        let target_run = match wait_run {
            Some(recorded) if wait => recorded,
            _ => {
                let url = Url::parse(&format!("{}/api/f/{fragment}/ops/{op}", cfg.platform())).map_err(|e| permanent(e.to_string()))?;
                let routed = crate::routed::Routed { name: fragment.to_string(), url, signed: Some(crate::routed::Signed::new(identity.clone(), None)), credential: None };
                let call_id = format!("inv:{}:{index}", self.run_key(run.id).map_err(retry)?);
                let body = json!({ "id": call_id, "input": input }).to_string();
                let hops = (run.depth + 1).to_string();
                let extra = [(HOPS_HEADER, hops.as_str()), (EXPECTED_LIFE_HEADER, target_life.as_str())];
                let mut resp = routed.ask_with(&self.env, Method::Post, &format!("/api/ops/{op}"), Some(&body), None, &extra).await.map_err(retry)?;
                let status = resp.status_code();
                let op_kind = resp.headers().get(OP_KIND_HEADER).ok().flatten();
                let text = resp.text().await.map_err(|e| retry(CellError::from(e)))?;
                let answer: Value = crate::json_text(&text).unwrap_or(Value::Null);
                match status {
                    200..=299 => {}
                    429 | 500.. => return Err(StepFail::Retry(format!("{fragment} answered {status}"))),
                    _ => return Err(permanent(format!("{fragment}: {}", answer["message"].as_str().unwrap_or("refused")))),
                }
                let result = answer["result"].clone();
                if !wait || op_kind.as_deref() != Some("job") {
                    return Ok(result);
                }
                let Some(started_run) = result["run"].as_i64() else {
                    return Err(permanent(format!("{fragment}/{op} returned no run id")));
                };
                if matches!(result["status"].as_str().unwrap_or(""), "queued" | "running") {
                    return match fragment_core::call_grants::invoke_wait_ms(waited) {
                        Some(ms) => Err(StepFail::Wait { ms, run: started_run }),
                        None => Err(permanent(format!("{fragment}/{op} run #{started_run} did not finish in time"))),
                    };
                }
                started_run
            }
        };
        let run_url = Url::parse(&format!("{}/api/f/{fragment}/runs/{target_run}", cfg.platform())).map_err(|e| permanent(e.to_string()))?;
        let run_routed = crate::routed::Routed { name: fragment.to_string(), url: run_url, signed: Some(crate::routed::Signed::new(identity, None)), credential: None };
        let run_extra = [(EXPECTED_LIFE_HEADER, target_life.as_str())];
        let mut run_resp = run_routed.ask_with(&self.env, Method::Get, &format!("/api/runs/{target_run}"), None, None, &run_extra).await.map_err(retry)?;
        let run_code = run_resp.status_code();
        let run_text = run_resp.text().await.map_err(|e| retry(CellError::from(e)))?;
        let detail: Value = crate::json_text(&run_text).unwrap_or(Value::Null);
        match run_code {
            200..=299 => {}
            429 | 500.. => return Err(StepFail::Retry(format!("{fragment} answered {run_code}"))),
            _ => return Err(permanent(format!("{fragment}: {}", detail["message"].as_str().unwrap_or("refused")))),
        }
        match detail["status"].as_str() {
            Some("succeeded") => Ok(detail["output"].clone()),
            Some("queued" | "running") => match fragment_core::call_grants::invoke_wait_ms(waited) {
                Some(ms) => Err(StepFail::Wait { ms, run: target_run }),
                None => Err(permanent(format!("{fragment}/{op} run #{target_run} did not finish in time"))),
            },
            Some(other) => {
                let err = detail["error"].as_str().unwrap_or("failed");
                Err(permanent(format!("{fragment}/{op} run #{target_run} {other}: {err}")))
            }
            None => Err(permanent(format!("{fragment}/{op} run #{target_run} returned no status"))),
        }
    }

    async fn step_fetch(&self, run: &RunRow, index: u32, f: Fetch) -> Result<Value, StepFail> {
        // a SimpleX connector's call to its own door (cell/door.mjs), never
        // the internet's; any other fragment's fetch of the door's host is refused
        let blessed = self.blessed().map_err(|e| StepFail::Retry(e.public_message()))?;
        let door = fragment_core::door::door_route(&f.url, blessed.as_deref()).map_err(permanent)?;
        let to_door = door.is_some();
        // One rule moves a file, out (one of its blobs: `blob`, as the body
        // or a form's file) or in (its answer kept as one: `keep`): a
        // connector's, between its owner and their agent. To or from its
        // own door (a SimpleX connector's), or with the internet while it is
        // an open hosted door (Telegram's: a file its owner sent, its
        // agent's reply's file). Never another app's: an open door's code is
        // the platform's template, unforked, and only its owner edits it
        // (doors.rs), so which of its files go where is the platform's
        // code's choice, toward the hosts its owner's secrets name. The
        // open door's agent is read again in the turn it is sent (below).
        let moves = (f.blob.is_some() || f.keep) && !to_door;
        let opened = match moves {
            true => match self.hosted_door().map_err(|e| StepFail::Retry(e.public_message()))? {
                Some(open) => Some(open.agent),
                None => return Err(permanent("a fetch moves one of its blobs (sends it, or keeps its answer as one) to or from its own door, or as an open connector's, and no other way")),
            },
            false => None,
        };
        // its shapes: a kept answer from elsewhere is asked for twice
        // (`keep_sent`), so a GET's alone; a body is one thing
        if f.keep && !to_door && !f.method.eq_ignore_ascii_case("GET") {
            return Err(permanent("a fetch keeps a file from elsewhere than its own door with a GET alone: it is asked for twice"));
        }
        if f.blob.is_some() && f.body.is_some() {
            return Err(permanent("a fetch's body is its text or one of its blobs, not both"));
        }
        if f.form.is_some() && f.blob.is_none() {
            return Err(permanent("a form's file is one of its blobs: it sends text as its body"));
        }
        let kept_from_vendor = f.keep && !to_door;
        // a form's text and its file's headers, written before anything is
        // asked, around a random boundary (`multipart::around`)
        let form = match &f.form {
            Some(form) => {
                let boundary = format!("fragment-{}", js::random_hex::<16>());
                let (before, after) = form.around(&boundary).map_err(permanent)?;
                Some((format!("multipart/form-data; boundary={boundary}"), before, after))
            }
            None => None,
        };
        let url = match door {
            Some(url) => url,
            None => egress::check(&f.url, self.cfg.egress_local, &self.cfg.egress_allow).map_err(permanent)?,
        };
        // a connector bound as a door that is shut sends nothing (doors.rs)
        if let Some(why) = self.door_shut().map_err(|e| StepFail::Retry(e.public_message()))? {
            return Err(permanent(why));
        }
        let method = match f.method.to_ascii_uppercase().as_str() {
            "GET" => Method::Get,
            "POST" => Method::Post,
            "PUT" => Method::Put,
            "PATCH" => Method::Patch,
            "DELETE" => Method::Delete,
            "HEAD" => Method::Head,
            other => return Err(permanent(format!("method {other} is not supported"))),
        };
        if f.headers.len() > FETCH_HEADERS_MAX {
            return Err(permanent(format!("at most {FETCH_HEADERS_MAX} headers")));
        }
        let in_url = fragment_core::secrets::url_placeholders(&url);
        let in_basic = fragment_core::swap::basic_placeholders(&f.headers);
        // a request carrying a secret goes to its URL's host, the one its
        // secrets' hosts are checked against, and to no host a header names
        if !in_url.is_empty() || !in_basic.is_empty() || f.headers.values().any(|v| !placeholders(v).is_empty()) {
            if let Some(h) = fragment_core::secrets::routing_header(f.headers.keys().map(String::as_str)) {
                return Err(permanent(format!("a fetch that carries a secret goes to its URL's host alone: it sets no {h} header")));
            }
        }
        let headers = Headers::new();
        // each secret it names, its headers' (including Basic auth halves) then
        // its URL's, opened once: the value it carries is the one named back as
        // its placeholder in what goes back to the job (`redact`, below),
        // whatever is set meanwhile
        let mut filled: BTreeMap<String, String> = BTreeMap::new();
        let mut conn_refs: BTreeMap<String, (String, fragment_proto::vault::ConnectionRef)> = BTreeMap::new();
        let mut lent = false;
        let names: Vec<String> = f
            .headers
            .values()
            .flat_map(|v| placeholders(v))
            .map(str::to_string)
            .chain(in_basic)
            .chain(in_url.iter().cloned())
            .collect();
        // the life its run was let in as (`current_run`): each fill asks as
        // it, and a name deleted and made again meanwhile is asked nothing
        // for it, nor sent anything (FIN-678: what was lent the new life is
        // the new life's)
        let life = self.life().map_err(|e| StepFail::Retry(e.message))?;
        let same_life = |when: &str| self.same_life(life, when).map_err(|e| StepFail::Retry(e.message));
        for name in names {
            if filled.contains_key(&name) || conn_refs.contains_key(&name) {
                continue;
            }
            same_life("while its secrets were filled")?;
            match self.fill(&name, &url).await? {
                FillItem::Secret { value, lent: was_lent } => {
                    lent |= was_lent;
                    filled.insert(name, value);
                }
                FillItem::Connection { owner, conn } => {
                    lent = true;
                    conn_refs.insert(name, (owner, conn));
                }
            }
        }
        let mut extra_hidden: Vec<(String, String)> = Vec::new();
        let url = if conn_refs.is_empty() {
            for (k, given) in &f.headers {
                let mut value = given.clone();
                for name in placeholders(given) {
                    value = value.replace(&format!("{{{{{name}}}}}"), &filled[name]);
                }
                headers.set(k, &value).map_err(|e| permanent(format!("header {k}: {e}")))?;
            }
            // a URL that names no secret goes as the job wrote it
            if in_url.is_empty() {
                url
            } else {
                fragment_core::secrets::fill_url(&url, |name| filled.get(name).cloned().ok_or_else(|| format!("{{{{{name}}}}} unopened"))).map_err(|why| match why {
                    fragment_core::secrets::UrlUnfilled::Value(why) => permanent(why),
                    fragment_core::secrets::UrlUnfilled::Moved => permanent("a secret's value would change where this fetch goes (its host, or its path's segments or query's parameters): it is not sent"),
                })?
            }
        } else {
            // Lent connected accounts go over HTTPS alone (or local fakes in
            // dev/e2e) and share the catalog placement planner (`swap::AppPlan`).
            if url.scheme() != "https" && !(self.cfg.egress_local && egress::local(&url)) {
                return Err(permanent("a lent connected account is sent over https alone"));
            }
            let host = url.host_str().unwrap_or_default().trim_end_matches('.').to_string();
            // Substitute non-connection secrets first so `AppPlan::of` plans
            // lent connection placeholders against the real request layout.
            let mut header_pairs: Vec<(String, String)> = Vec::with_capacity(f.headers.len());
            for (k, given) in &f.headers {
                let mut value = given.clone();
                for name in placeholders(given) {
                    if let Some(secret) = filled.get(name) {
                        value = value.replace(&format!("{{{{{name}}}}}"), secret);
                    }
                }
                header_pairs.push((k.clone(), value));
            }
            let mut url = if in_url.iter().any(|n| filled.contains_key(n)) {
                fragment_core::secrets::fill_url(&url, |name| match filled.get(name) {
                    Some(secret) => Ok(secret.clone()),
                    None => Ok(format!("{{{{{name}}}}}")),
                })
                .map_err(|why| match why {
                    fragment_core::secrets::UrlUnfilled::Value(why) => permanent(why),
                    fragment_core::secrets::UrlUnfilled::Moved => permanent("a secret's value would change where this fetch goes (its host, or its path's segments or query's parameters): it is not sent"),
                })?
            } else {
                url
            };
            let conn_providers: BTreeMap<String, String> = conn_refs.iter().map(|(k, (_, c))| (k.clone(), c.provider.clone())).collect();
            let app_plan = fragment_core::swap::AppPlan::of(
                method.as_ref(),
                &header_pairs,
                url.query(),
                url.path(),
                &self.cfg.providers,
                &host,
                &conn_providers,
            )
            .map_err(|e| permanent(e.to_string()))?;
            // Vend each planned connected account after placement passed.
            let mut vended: BTreeMap<String, String> = BTreeMap::new();
            for (key, (owner, conn)) in &conn_refs {
                same_life("while its connections were filled")?;
                let token = crate::connections::lent_token(&self.env, self.cfg, owner, conn, &host)
                    .await
                    .map_err(|e| match e.code {
                        ErrorCode::Forbidden | ErrorCode::InvalidRequest | ErrorCode::NotConnected => permanent(e.message),
                        _ => StepFail::Retry(e.public_message()),
                    })?;
                vended.insert(key.clone(), token);
            }
            let (outgoing, hidden) = app_plan.apply(&self.cfg.providers, &vended);
            for (k, v) in outgoing.headers {
                headers.set(&k, &v).map_err(|e| permanent(format!("header {k}: {e}")))?;
            }
            if outgoing.query.is_some() {
                url.set_query(outgoing.query.as_deref());
            }
            extra_hidden = hidden;
            url
        };
        // what goes back to the job names each secret it filled as the job
        // wrote it, however the vendor spelled it: a failure's message, and
        // an answer that echoes the request (a redirect's `location`, an
        // error page, a debug echo of its headers)
        let redact = |text: String| {
            let text = if extra_hidden.is_empty() {
                text
            } else {
                fragment_core::secrets::redact_passes(text, std::slice::from_ref(&extra_hidden))
            };
            fragment_core::secrets::redact(text, &filled)
        };
        if !matches!(method, Method::Get | Method::Head) && !f.headers.keys().any(|k| k.eq_ignore_ascii_case(IDEMPOTENCY_HEADER)) {
            let key = format!("{}-s{index}", self.run_key(run.id).map_err(|e| StepFail::Retry(e.public_message()))?);
            headers.set(IDEMPOTENCY_HEADER, &key).map_err(|e| permanent(e.to_string()))?;
        }
        headers.set(HOPS_HEADER, &(run.depth + 1).to_string()).map_err(|e| permanent(e.to_string()))?;
        // its door is its own life's (`door_id`: a name made again reaches
        // another), told so by the platform alone (whatever headers the job
        // set), and asked only its jobs' routes (`/job/…`), never its
        // runner's or its levers'
        let door = match to_door {
            true => {
                let retry = |e: CellError| StepFail::Retry(e.public_message());
                let (name, life) = (self.name().map_err(retry)?, self.must(MetaKey::Npub).map_err(retry)?);
                let id = fragment_core::door::door_id(&name, &life).ok_or_else(|| permanent(format!("{name} names no door")))?;
                headers.set(fragment_core::door::CONNECTOR_HEADER, &name).map_err(|e| permanent(e.to_string()))?;
                headers.set(fragment_core::door::DOOR_NAME_HEADER, &id).map_err(|e| permanent(e.to_string()))?;
                Some(id)
            }
            false => None,
        };
        // one of its blobs, streamed as the body with its length, or as its
        // form's file, between the form's halves, with the whole's (its
        // type the form's own, whatever the job set: the boundary is ours)
        let blob: Option<JsValue> = match &f.blob {
            Some(sha) => {
                let found = match fragment_core::blob::valid_sha(sha) {
                    true => js::blob_get(&self.env, js::BLOBS, &self.blob_key(sha).map_err(|e| StepFail::Retry(e.public_message()))?, None).await.map_err(|e| StepFail::Retry(e.public_message()))?,
                    false => None,
                };
                let found = found.ok_or_else(|| permanent(format!("{} is none of its blobs", sha.chars().take(64).collect::<String>())))?;
                // test fleets: its owner unlinks it while its blob was read
                if self.test_countdown(MetaKey::TestUnlinkWhileRead, "unlinked while its blob was read").is_err() {
                    self.unbind_door("unlinked while its blob was read (a test hook)").map_err(|e| StepFail::Retry(e.public_message()))?;
                }
                match form {
                    Some((kind, before, after)) => {
                        headers.set("content-type", &kind).map_err(|e| permanent(e.to_string()))?;
                        Some(js::between(before, found.body, found.size, after))
                    }
                    None => {
                        headers.set("content-length", &found.size.to_string()).map_err(|e| permanent(e.to_string()))?;
                        Some(found.body.into())
                    }
                }
            }
            None => None,
        };
        let to = if door.is_some() {
            format!("https://{}/job{}", fragment_core::door::DOOR_HOST, url.path())
        } else if !conn_refs.is_empty() {
            match &self.cfg.swap_upstream {
                Some(upstream) => {
                    headers.set("x-fragment-upstream-host", url.host_str().unwrap_or_default()).map_err(|e| permanent(e.to_string()))?;
                    let query = url.query().map(|q| format!("?{q}")).unwrap_or_default();
                    format!("{upstream}{}{query}", url.path())
                }
                None => url.as_str().to_string(),
            }
        } else {
            url.as_str().to_string()
        };
        let mut init = RequestInit::new();
        // A redirect comes back to the job as its 3xx: following it here
        // would skip the egress check for where it points.
        init.with_method(method).with_headers(headers).with_redirect(RequestRedirect::Manual);
        if let Some(body) = f.body {
            if body.len() > limits::FETCH_BODY_MAX_BYTES {
                return Err(permanent(format!("a fetch body is at most {} bytes", limits::FETCH_BODY_MAX_BYTES)));
            }
            init.with_body(Some(JsValue::from_str(&body)));
        }
        if let Some(body) = blob {
            // to its door, another object, through a stream of its own
            // (`js::passed_on`, Cloudflare's reorder)
            let body = match door {
                Some(_) => js::passed_on(body),
                None => body,
            };
            init.with_body(Some(body));
        }
        same_life("before its fetch was sent")?;
        // its door, as it was when this step began, read again in the turn
        // it is sent: its secrets were filled and its blob read meanwhile,
        // each a wait, and a connector shut, unlinked or linked to another
        // agent since sends nothing (its owner's unlink is the last word)
        if let Some(why) = self.door_shut().map_err(|e| StepFail::Retry(e.public_message()))? {
            return Err(permanent(why));
        }
        if moves && self.hosted_door().map_err(|e| StepFail::Retry(e.public_message()))?.map(|open| open.agent) != opened {
            return Err(permanent("its connector was unlinked, or linked to another agent, while this fetch was made: nothing was sent"));
        }
        // a lent key goes only while it may (`permit::may_use`), decided in
        // the turn it is sent: its owner's Vault was asked meanwhile
        if lent {
            let (_, app) = self.app_hand().map_err(|e| StepFail::Retry(e.public_message()))?;
            permit::may_use(permit::Hand::App(app), permit::What::Lent).map_err(|why| permanent(why.message()))?;
        }
        let req = Request::new_with_init(&to, &init).map_err(|e| permanent(redact(e.to_string())))?;
        let host = url.host_str().unwrap_or("").to_string();
        let max = limits::FETCH_RESPONSE_MAX_BYTES;
        let deadline = Duration::from_millis(limits::FETCH_TIMEOUT_MS);
        let kept_type = f.kept_type.as_deref().and_then(fragment_core::blob::served_type);
        if kept_from_vendor {
            return self.keep_sent(req, deadline, &host, (life, kept_type), &redact).await;
        }
        let answer = match &door {
            Some(name) if f.keep => return self.keep_file(crate::routed::send(&self.env, "SIMPLEX_DOOR", name, req), deadline, &host, (life, kept_type), &redact).await,
            Some(name) => crate::cs::answer_all(crate::routed::send(&self.env, "SIMPLEX_DOOR", name, req), deadline, max).await,
            None => crate::cs::fetch_all(req, deadline, max).await,
        };
        let answer = answer.map_err(|e| StepFail::Retry(redact(format!("{host}: {}", e.message))))?;
        let status = answer.status;
        if status == 429 || status >= 500 {
            return Err(StepFail::Retry(format!("{host} answered {status}")));
        }
        if answer.cut {
            return Err(permanent(format!("{host} answered more than {max} bytes; a fetch reads at most that")));
        }
        let out_headers: Map<String, Value> = answer.headers.entries().map(|(k, v)| (k.to_ascii_lowercase(), Value::String(redact(v)))).gathered();
        Ok(json!({ "status": status, "headers": out_headers, "body": redact(String::from_utf8_lossy(&answer.body).into_owned()) }))
    }

    /// A door's answer to a fetch that keeps it (`keep`): a 2xx's body, the
    /// file its `FILE_SHA_HEADER` names, stored as that blob of this
    /// fragment's, its bytes checked against the name as they stream in
    /// (stored and recorded already, nothing is read), typed as its job
    /// named it, else as the door said, when that is passive media;
    /// answered `{status, headers, blob: {sha256, size, type}}`. Any other
    /// answer, as a fetch's.
    async fn keep_file(&self, send: impl std::future::Future<Output = CellResult<Response>>, deadline: Duration, host: &str, (life, kept_type): (i64, Option<&str>), redact: &dyn Fn(String) -> String) -> Result<Value, StepFail> {
        let retry = |e: CellError| StepFail::Retry(redact(format!("{host}: {}", e.message)));
        // its run's life still the fragment's after each await, before it
        // names a key under its npub or records a row (FIN-678: a name
        // deleted and made again keeps nothing of the life before)
        let same_life = |when: &str| self.same_life(life, when).map_err(|e| StepFail::Retry(e.message));
        let kept = async {
            let mut resp = send.await.map_err(retry)?;
            let status = resp.status_code();
            if status == 429 || status >= 500 {
                return Err(StepFail::Retry(format!("{host} answered {status}")));
            }
            let headers: Map<String, Value> = resp.headers().entries().map(|(k, v)| (k.to_ascii_lowercase(), Value::String(redact(v)))).gathered();
            if !(200..300).contains(&status) {
                let (body, _) = crate::cs::read_answer(&mut resp, limits::FETCH_RESPONSE_MAX_BYTES).await.map_err(retry)?;
                return Ok(json!({ "status": status, "headers": headers, "body": redact(String::from_utf8_lossy(&body).into_owned()) }));
            }
            let sha = headers.get(fragment_core::door::FILE_SHA_HEADER).and_then(Value::as_str).filter(|s| fragment_core::blob::valid_sha(s)).ok_or_else(|| permanent(format!("{host} named no file ({})", fragment_core::door::FILE_SHA_HEADER)))?.to_string();
            let size = headers.get("content-length").and_then(Value::as_str).and_then(|l| l.parse::<u64>().ok()).filter(|n| (1..=limits::BLOB_MAX_BYTES).contains(n)).ok_or_else(|| permanent(format!("{host} answered a file of no length it said, or past {} bytes", limits::BLOB_MAX_BYTES)))?;
            let mime = kept_type.or_else(|| headers.get("content-type").and_then(Value::as_str).and_then(fragment_core::blob::served_type));
            same_life("while its file was asked for")?;
            let key = self.blob_key(&sha).map_err(retry)?;
            // stored already only where a verified write recorded it (its
            // row): bytes at the key with none are hashed again here
            let recorded = !self.rows("SELECT 1 FROM blobs WHERE sha = ?", vec![sha.as_str().into()]).map_err(retry)?.is_empty();
            if !recorded || js::blob_head(&self.env, &key).await.map_err(retry)?.is_none() {
                let ResponseBody::Stream(body) = resp.body() else { return Err(permanent(format!("{host} answered no bytes"))) };
                let body = body.clone();
                let digest = js::blob_put(&self.env, &key, body, size, &sha).await.map_err(retry)?;
                // a copy damaged on its way (FIN-775): never kept (R2 checks
                // the name as it stores it, so a copy stored meanwhile
                // stays), and asked for again, its door's own whole (it
                // named it as it holds it)
                if digest != sha {
                    return Err(StepFail::Retry(format!("{host}'s file came damaged on its way: it hashes to {digest}, not {sha}")));
                }
            }
            same_life("while its file was stored")?;
            self.record_blob(&sha, size, mime).map_err(retry)?;
            Ok(json!({ "status": status, "headers": headers, "body": "", "blob": { "sha256": sha, "size": size, "type": mime } }))
        };
        let timer = Delay::from(deadline);
        futures_util::pin_mut!(kept, timer);
        match futures_util::future::select(kept, timer).await {
            futures_util::future::Either::Left((kept, _)) => kept,
            futures_util::future::Either::Right(_) => Err(StepFail::Retry(format!("{host}: no whole file within {deadline:?}"))),
        }
    }

    /// An open hosted door's GET that keeps a file its owner sent through
    /// it, asked of its vendor (`keep`, not to its own door: Telegram's
    /// file link), whose answer names no SHA-256: a 2xx's body hashed as it
    /// streams (`js::digest_within`), at most what its owner may attach in
    /// the chat (`uploads`: a person's file, as one attached there is),
    /// then, unless that blob is stored and recorded already, asked again
    /// and stored under that name as an upload is (`js::blob_put`: R2
    /// checks the bytes against it, so a second answer unlike the first is
    /// never kept, and the step is asked again). Read twice rather than
    /// held, so no file up to the upload limit sits in the isolate's
    /// memory. Typed as its job named it, else as the vendor said, when
    /// that is passive media. Answered as `keep_file` answers; a file past
    /// the limit fails the step for good, saying so.
    async fn keep_sent(&self, req: Request, deadline: Duration, host: &str, (life, kept_type): (i64, Option<&str>), redact: &dyn Fn(String) -> String) -> Result<Value, StepFail> {
        let retry = |e: CellError| StepFail::Retry(redact(format!("{host}: {}", e.message)));
        // as `keep_file`: its run's life still the fragment's after each await
        let same_life = |when: &str| self.same_life(life, when).map_err(|e| StepFail::Retry(e.message));
        let unsent = |e: crate::cs::FetchFailed| StepFail::Retry(redact(format!("{host}: {}", e.0)));
        let max = self.cfg.uploads.upload_max_bytes;
        let past = || permanent(format!("{host} answered a file past the {max} bytes a person's file may be here"));
        let again = req.clone().map_err(|e| permanent(redact(e.to_string())))?;
        let kept = async {
            let mut resp = crate::cs::fetch(req, deadline).await.map_err(unsent)?;
            let status = resp.status_code();
            if status == 429 || status >= 500 {
                return Err(StepFail::Retry(format!("{host} answered {status}")));
            }
            let headers: Map<String, Value> = resp.headers().entries().map(|(k, v)| (k.to_ascii_lowercase(), Value::String(redact(v)))).gathered();
            if !(200..300).contains(&status) {
                let (body, _) = crate::cs::read_answer(&mut resp, limits::FETCH_RESPONSE_MAX_BYTES).await.map_err(retry)?;
                return Ok(json!({ "status": status, "headers": headers, "body": redact(String::from_utf8_lossy(&body).into_owned()) }));
            }
            if headers.get("content-length").and_then(Value::as_str).and_then(|l| l.parse::<u64>().ok()).is_some_and(|n| n > max) {
                return Err(past());
            }
            let ResponseBody::Stream(body) = resp.body() else { return Err(permanent(format!("{host} answered no bytes"))) };
            let (sha, size) = js::digest_within(body.clone(), max).await.map_err(retry)?.ok_or_else(past)?;
            if size == 0 {
                return Err(permanent(format!("{host} answered an empty file")));
            }
            let mime = kept_type.or_else(|| headers.get("content-type").and_then(Value::as_str).and_then(fragment_core::blob::served_type));
            same_life("while its file was read")?;
            let key = self.blob_key(&sha).map_err(retry)?;
            // stored already only where a verified write recorded it (its
            // row): bytes at the key with none are stored again here
            let recorded = !self.rows("SELECT 1 FROM blobs WHERE sha = ?", vec![sha.as_str().into()]).map_err(retry)?.is_empty();
            if !recorded || js::blob_head(&self.env, &key).await.map_err(retry)?.is_none() {
                let resp = crate::cs::fetch(again, deadline).await.map_err(unsent)?;
                let second = resp.status_code();
                let ResponseBody::Stream(body) = resp.body() else { return Err(StepFail::Retry(format!("{host} answered no bytes the second time"))) };
                if !(200..300).contains(&second) {
                    return Err(StepFail::Retry(format!("{host} answered {second} the second time")));
                }
                let digest = js::blob_put(&self.env, &key, body.clone(), size, &sha).await.map_err(retry)?;
                if digest != sha {
                    return Err(StepFail::Retry(format!("{host} answered other bytes the second time: they hash to {digest}, not {sha}")));
                }
            }
            same_life("while its file was stored")?;
            self.record_blob(&sha, size, mime).map_err(retry)?;
            Ok(json!({ "status": status, "headers": headers, "body": "", "blob": { "sha256": sha, "size": size, "type": mime } }))
        };
        let timer = Delay::from(deadline);
        futures_util::pin_mut!(kept, timer);
        match futures_util::future::select(kept, timer).await {
            futures_util::future::Either::Left((kept, _)) => kept,
            futures_util::future::Either::Right(_) => Err(StepFail::Retry(format!("{host}: no whole file within {deadline:?}"))),
        }
    }

    /// `job.publish(channel, body, kind)`: keyed by (run, step), so a
    /// retried step appends nothing twice, and starts what its record's
    /// triggers did not start before.
    async fn step_publish(&self, run: &RunRow, index: u32, channel: &str, kind: &str, body: Value) -> Result<Value, StepFail> {
        let retry = |e: CellError| StepFail::Retry(e.public_message());
        // the one check a mutation's records meet too, on its channel's
        // declaration alone
        let decl = self.declared_channel(channel).map_err(retry)?;
        let hosted = self.hosted_door().map_err(retry)?;
        fragment_core::effects::check_record(channel, kind, &body, decl.as_ref(), hosted.as_ref()).map_err(permanent)?;
        let author = self.code_author(run.code.as_deref(), hosted.is_some()).map_err(retry)?;
        let key = format!("{JOB_ID_PREFIX}{}", run.id);
        let (record, appended) = self.append_once(channel, (&run.principal, author, None), kind, &body, (&key, i64::from(index))).map_err(retry)?;
        self.published(&record, appended, run.depth + 1, &mut js::Laps::start()).await.map_err(retry)?;
        Ok(json!({ "seq": record.seq }))
    }

    /// What a file that is one of the fragment's own blobs holds in git
    /// (`job.files.write(path, {sha256})`): its bytes, or its pointer from
    /// a blob's size.
    async fn blob_file(&self, sha: &str) -> Result<Vec<u8>, StepFail> {
        let found = match fragment_core::blob::valid_sha(sha) {
            true => self.blob(sha).await?,
            false => None,
        };
        let found = found.ok_or_else(|| permanent(format!("{sha:?} is no blob of this fragment's: name one by its sha256, as fragment.blob(file) answers")))?;
        if found.size >= fragment_core::blob::BLOB_MIN_BYTES as u64 {
            return Ok(fragment_core::blob::pointer(sha, found.size).into_bytes());
        }
        let bytes = crate::ai::read_blob(found).await?;
        if fragment_core::blob::parse(&bytes).is_some() {
            return Err(permanent("an app does not write blob pointers"));
        }
        Ok(bytes)
    }

    /// `job.files.write` and `remove` (`bytes: None`): one commit per step,
    /// compare-and-swapped when the step names what it expects. Its caller
    /// bounds the bytes.
    async fn step_write(&self, run: &RunRow, index: u32, path: &str, bytes: Option<Vec<u8>>, expect: Option<Option<String>>) -> Result<Value, StepFail> {
        let path = fragment_proto::RepoPath::parse(path).map_err(|not| permanent(not.to_string()))?;
        let mut expected = BTreeMap::new();
        if let Some(e) = expect {
            expected.insert(path.to_string(), e);
        }
        let key = write_key(run, index);
        let message = format!("{} run {}: {} {path}", run.op, run.id, if bytes.is_some() { "write" } else { "remove" });
        let writes = [crate::files::FileWrite { path, bytes }];
        match self.commit(&key, &writes, &expected, &message, &run.principal, run.acting_for(), run.depth).await.map_err(settle_files)? {
            crate::files::Wrote::Commit(sha) => Ok(json!({ "commit": sha })),
            crate::files::Wrote::Conflict(why) => Err(permanent(format!("conflict: {why}"))),
        }
    }

    /// `job.files.writeBatch(writes)`: up to `FILE_WRITES_MAX` files in one git
    /// commit, checking each file's optional `expect` before committing.
    async fn step_write_batch(&self, run: &RunRow, index: u32, writes: Vec<fragment_core::steps::FileWrite>) -> Result<Value, StepFail> {
        if writes.is_empty() {
            return Err(permanent("writeBatch requires at least one file"));
        }
        if writes.len() > limits::FILE_WRITES_MAX {
            return Err(permanent(format!("at most {} files per write", limits::FILE_WRITES_MAX)));
        }
        let mut seen = std::collections::BTreeSet::new();
        let mut expected = BTreeMap::new();
        let mut file_writes = Vec::with_capacity(writes.len());
        let mut total = 0usize;
        for w in writes {
            let path = fragment_proto::RepoPath::parse(&w.path).map_err(|not| permanent(not.to_string()))?;
            if !seen.insert(path.to_string()) {
                return Err(permanent(format!("duplicate path in writeBatch: {path}")));
            }
            let bytes = w.content.into_bytes().map_err(permanent)?;
            if fragment_core::blob::parse(&bytes).is_some() {
                return Err(permanent(format!("{path}: an app does not write blob pointers")));
            }
            total = total.saturating_add(bytes.len());
            if total > limits::FILE_WRITE_MAX_BYTES {
                return Err(permanent(format!("a job step writes at most {} bytes", limits::FILE_WRITE_MAX_BYTES)));
            }
            if let Some(e) = w.expect {
                expected.insert(path.to_string(), e);
            }
            file_writes.push(crate::files::FileWrite { path, bytes: Some(bytes) });
        }
        // Include a content digest of the batch in the idempotency key so an
        // explicit replay attempt whose batch changed after an earlier partial
        // commit never reuses a prior commit's receipt for different files.
        let mut hasher = Sha256::new();
        for w in &file_writes {
            hasher.update(w.path.as_str().as_bytes());
            hasher.update(b"\0");
            if let Some(b) = &w.bytes {
                hasher.update(Sha256::digest(b));
            }
            hasher.update(b"\n");
        }
        let digest = hex::encode(hasher.finalize());
        let key = format!("{JOB_ID_PREFIX}{}:{index}:{}", run.id, &digest[..16]);
        let message = format!("{} run {}: write {} file{}", run.op, run.id, file_writes.len(), if file_writes.len() == 1 { "" } else { "s" });
        match self.commit_files(&key, &file_writes, &expected, &message, &run.principal, run.acting_for(), run.depth).await.map_err(settle_files)? {
            crate::files::Wrote::Commit(sha) => Ok(json!({ "commit": sha })),
            crate::files::Wrote::Conflict(why) => Err(permanent(format!("conflict: {why}"))),
        }
    }

    /// `GET /api/f/<name>/grants` (viewer): lists cross-fragment call grants.
    pub(crate) fn grants_api(&self, caller: &Caller) -> CellResult<Response> {
        self.require(caller, false, Role::Viewer)?;
        #[derive(Deserialize)]
        struct Row {
            target: String,
            op: String,
            granted_by: String,
            granted_at: i64,
        }
        let rows: Vec<Row> = self.typed("SELECT target, op, granted_by, granted_at FROM call_grants ORDER BY target, op", vec![])?;
        let grants = rows
            .into_iter()
            .map(|r| CallGrant { target: r.target, op: r.op, granted_by: npub::display(&r.granted_by), granted_at: r.granted_at })
            .collect();
        json_response(&CallGrantList { grants })
    }

    /// `PUT /api/f/<name>/grants` (owner, in person): grants this fragment
    /// permission to invoke `body.op` on `body.target`, bound to the target's
    /// current life (`npub`).
    pub(crate) async fn put_grant_api(&self, caller: &Caller, body: PutCallGrant) -> CellResult<Response> {
        self.require(caller, false, Role::Owner)?;
        let Some(me) = caller.signed.as_ref().filter(|s| s.kind == IdentityKind::Person && s.acting_for.is_none()) else {
            return Err(CellError::new(ErrorCode::Forbidden, "cross-fragment grants are its owner's to set, in person"));
        };
        let name = self.name()?;
        fragment_core::call_grants::check_grant_target(&name, &body.target, &body.op).map_err(CellError::invalid)?;
        // a grant is a lend: given only where it may be used (`permit::may_use`)
        let (_, app) = self.app_hand()?;
        permit::may_use(permit::Hand::App(app), permit::What::Lent).map_err(|why| CellError::new(ErrorCode::Forbidden, why.message()))?;
        self.writable().await?;
        let exists = !self.rows("SELECT 1 FROM call_grants WHERE target = ? AND op = ?", vec![body.target.as_str().into(), body.op.as_str().into()])?.is_empty();
        if !exists && self.count_of("SELECT COUNT(*) AS n FROM call_grants", vec![])? >= limits::CALL_GRANTS_MAX as u64 {
            return Err(CellError::invalid(format!("at most {} cross-fragment grants per fragment", limits::CALL_GRANTS_MAX)));
        }
        let life = self.life()?;
        let check = crate::fragment::calls::TargetCheck { principal: me.id.clone(), op: body.op.clone(), query_only: false, identity: None, acting_for: None };
        let target_life = crate::fragment::call(&self.env, &body.target, &check)
            .await?
            .ok_or_else(|| CellError::new(ErrorCode::Forbidden, format!("cannot grant call to {}/{}: target fragment not found or you lack access to that operation", body.target, body.op)))?;
        // Re-check source incarnation, owner identity, and eligibility after
        // the await so a concurrent delete/recreate, a link, or an unmaking
        // cannot land a grant on a different life or a linked fragment.
        self.same_life(life, "while checking the target grant")?;
        let owner_now = self.meta(MetaKey::Owner)?.filter(|o| npub::is_identity(o));
        if owner_now.as_deref().map(npub::display) != Some(npub::display(&me.id)) {
            return Err(CellError::new(ErrorCode::Forbidden, "cross-fragment grants are its owner's to set, in person"));
        }
        let (_, app) = self.app_hand()?;
        permit::may_use(permit::Hand::App(app), permit::What::Lent).map_err(|why| CellError::new(ErrorCode::Forbidden, why.message()))?;
        let now = js::now_ms();
        self.exec(
            "INSERT INTO call_grants (target, op, target_life, granted_by, granted_at) VALUES (?, ?, ?, ?, ?)
             ON CONFLICT (target, op) DO UPDATE SET target_life = excluded.target_life, granted_by = excluded.granted_by, granted_at = excluded.granted_at",
            vec![body.target.as_str().into(), body.op.as_str().into(), target_life.into(), me.id.as_str().into(), SqlStorageValue::Integer(now)],
        )?;
        self.event("grant.added", &format!("granted {}/{} by {}", body.target, body.op, npub::display(&me.id)), json!({ "target": body.target, "op": body.op }));
        json_response(&CallGrant { target: body.target, op: body.op, granted_by: npub::display(&me.id), granted_at: now })
    }

    /// `DELETE /api/f/<name>/grants/<target>/<op>` (owner, in person): revokes
    /// a cross-fragment call grant. Always allowed even if read-only.
    pub(crate) fn delete_grant_api(&self, caller: &Caller, target: &str, op: &str) -> CellResult<Response> {
        self.require(caller, false, Role::Owner)?;
        let Some(me) = caller.signed.as_ref().filter(|s| s.kind == IdentityKind::Person && s.acting_for.is_none()) else {
            return Err(CellError::new(ErrorCode::Forbidden, "cross-fragment grants are its owner's to revoke, in person"));
        };
        if !fragment_proto::valid_fragment_name(target) || !fragment_proto::valid_op_name(op) {
            return Err(CellError::invalid("a grant names a fragment (<label>--<suffix>) and an operation"));
        }
        let gone = self.rows("DELETE FROM call_grants WHERE target = ? AND op = ? RETURNING target", vec![target.into(), op.into()])?;
        if gone.is_empty() {
            return Err(CellError::new(ErrorCode::NotFound, format!("no grant for {target}/{op}")));
        }
        self.event("grant.removed", &format!("revoked {target}/{op} by {}", npub::display(&me.id)), json!({ "target": target, "op": op }));
        json_response(&CallGrantRemoved { ok: true, target: target.to_string(), op: op.to_string() })
    }

    /// `calls::TargetCheck`: whether `req.principal` (a person in person) can
    /// currently invoke `req.op` on this fragment; if so, returns this
    /// fragment's life (`npub`), else `None` (uniform, no existence oracle).
    pub(crate) async fn target_check(&self, req: crate::fragment::calls::TargetCheck) -> CellResult<Option<String>> {
        if self.meta(MetaKey::CreatedAt)?.is_none() {
            return Ok(None);
        }
        let _ = self.blessed_current().await;
        let Ok(facts) = self.facts() else { return Ok(None) };
        let Ok(url) = Url::parse(&format!("{}/api/f/{}/ops/{}", self.cfg.platform(), facts.name, req.op)) else {
            return Ok(None);
        };
        let identity = req.identity.unwrap_or(Identity { id: req.principal, kind: IdentityKind::Person, owner: None, held: None, admin_of: None });
        let mut signed = crate::routed::Signed::new(identity, None);
        signed.acting_for = req.acting_for;
        let Ok(signed) = self.as_whom(Some(signed)).await else { return Ok(None) };
        let caller = Caller { signed, unresolved: None, url, site: false };
        let Ok(standing) = self.standing(&caller, false) else { return Ok(None) };
        if crate::fragment::decide(facts.visibility, standing, permit::Action::Read(Role::Public)).is_err() {
            return Ok(None);
        }
        let Ok(decl) = self.declared(&req.op) else { return Ok(None) };
        if req.query_only && decl.kind != OpKind::Query {
            return Ok(None);
        }
        let action = if decl.kind == OpKind::Query { permit::Action::Read(decl.role) } else { permit::Action::Act(decl.role) };
        if crate::fragment::decide(facts.visibility, standing, action).is_err() {
            return Ok(None);
        }
        self.meta(MetaKey::Npub)
    }

    /// Starts the runs a record on a channel triggers, one for each
    /// operation its triggers run (a trigger that names its posters' kind,
    /// only for a member of that kind's record: a record that starts none
    /// is no run, so it counts toward no breaker). Each is the fragment's own call, its id
    /// the record's (`record:<channel>:<seq>:<op>`), so this again for the
    /// same record answers the runs it started: a try after a failure part
    /// way starts only the rest, never one twice.
    ///
    /// The owner's standing is read first, and only when the channel has
    /// triggers. A post and an inbox delivery asked it a moment before
    /// (their write's check), so it waits on nothing and their record and
    /// its runs are written in one turn; a mutation's record or a job's
    /// publish may wait on the ledger here, and a crash while it does is a
    /// failed try, which their retries finish by the record's key.
    pub(crate) async fn fire_channel(&self, record: &ChannelRecord, depth: u32) -> CellResult<Vec<i64>> {
        if self.channel_triggers(record)?.is_empty() {
            return Ok(vec![]);
        }
        let read_only = self.read_only().await?;
        // read after the wait, so the runs start from the code installed now
        let ops = self.channel_triggers(record)?;
        let own = self.own_key()?;
        let input = app_input(record);
        let mut started = vec![];
        for (i, op) in ops.iter().enumerate() {
            if i + 1 == ops.len() {
                // after the record, its deliveries, and the runs before this one are written
                self.test_countdown(MetaKey::TestFailTriggers, "the trigger step failed before its last run started")?;
            }
            let call_id = format!("record:{}:{}:{op}", record.channel, record.seq);
            let sha = crate::ops::input_sha(op, &fragment_proto::canonical_json(&input));
            let s = self.start_run(NewRun {
                op,
                via: Via::Channel,
                trigger: Some(record.channel.clone()),
                principal: &own,
                asker: None,
                acting_for: None,
                role: Role::Editor,
                depth,
                call: Some((&call_id, &sha)),
                input: input.clone(),
                owner_read_only: read_only,
            })?;
            started.push(s.id);
        }
        Ok(started)
    }

    /// Starts the runs a move of `main` triggers, blocked when `read_only`
    /// (the owner's standing, read before the move was: plane.rs).
    pub(crate) fn fire_files(&self, commit: Option<&str>, paths: &[String], depth: u32, read_only: Option<Why>) -> CellResult<()> {
        for t in self.triggers()? {
            let TriggerOn::Files(pattern) = &t.on else { continue };
            let matched: Vec<&String> = paths.iter().filter(|p| glob::matches_path(pattern, p)).collect();
            if matched.is_empty() {
                continue;
            }
            self.start_run(NewRun {
                op: &t.run,
                via: Via::Files,
                trigger: Some(pattern.clone()),
                principal: &self.own_key()?,
                asker: None,
                acting_for: None,
                role: Role::Editor,
                depth,
                call: None,
                input: json!({
                    "ref": "main",
                    "commit": commit,
                    "paths": matched.iter().take(FILES_INPUT_MAX).collect::<Vec<_>>(),
                    "more": matched.len().saturating_sub(FILES_INPUT_MAX),
                }),
                owner_read_only: read_only,
            })?;
            // a woke trigger of the same operation has this move covered
            self.cover_woke(&t.run, commit)?;
        }
        Ok(())
    }

    /// Starts the runs an install of new code triggers, in the step that
    /// installs it (plane.rs `install_code`): one install, one run each,
    /// however often what installs it is asked again. Blocked when
    /// `read_only` (the owner's standing, read before the install).
    pub(crate) fn fire_installed(&self, triggers: &[TriggerDecl], sha: &str, code: &str, read_only: Option<Why>) -> CellResult<()> {
        for t in triggers.iter().filter(|t| matches!(t.on, TriggerOn::Installed(_))) {
            self.start_run(NewRun {
                op: &t.run,
                via: Via::Installed,
                trigger: Some(code.to_string()),
                principal: &self.own_key()?,
                asker: None,
                acting_for: None,
                role: Role::Editor,
                depth: self.commit_depth(Some(sha))?,
                call: None,
                input: json!({ "ref": "live", "commit": sha, "code": code }),
                owner_read_only: read_only,
            })?;
        }
        Ok(())
    }

    /// A woke trigger (`{"woke": true, "run": op}`, FIN-372) starts its run
    /// at most once per activation of this object, for the first request
    /// of it that a person or an agent made whom the fragment answers (a
    /// member, or anyone on a public fragment: `permit::wakes`): one the
    /// router signed for them, or a page's whose credential resolves to
    /// one. A stranger's request to a members-only fragment, refused by
    /// its route, starts nothing (FIN-660). Never for an
    /// alarm (it makes no request), the platform's own routes (answered
    /// before the router's), or an anonymous visitor (a share link's
    /// reader, or the card's browser, which opens the page as one), so a
    /// wake no one caused starts nothing. Whether it is someone, and the
    /// run, are found after the answer: the request waits on neither.
    pub(crate) fn woke_chance(&self, caller: &Caller, name: &str) {
        if self.woke.get() || (caller.signed.is_none() && caller.unresolved.is_none()) {
            return;
        }
        let declared = self.triggers().is_ok_and(|t| t.iter().any(|t| matches!(t.on, TriggerOn::Woke(_))));
        if !declared {
            // the chance is spent: code installed later this activation waits for the next
            self.woke.set(true);
            return;
        }
        let (caller, name) = (caller.clone(), name.to_string());
        // SAFETY: as `later`'s: `waitUntil` holds the object while this runs.
        let cell: &'static FragmentCell = unsafe { &*(self as *const FragmentCell) };
        self.state.wait_until(async move { cell.woke_run(&caller, &name).await });
    }

    async fn woke_run(&self, caller: &Caller, name: &str) {
        // someone signed whom the fragment answers: a request its route
        // refuses starts nothing (`permit::wakes`, FIN-660)
        let someone = match self.identified(caller, name).await {
            Ok(c) => c.signed.is_some() && self.facts().and_then(|f| Ok(permit::wakes(f.visibility, self.standing(&c, false)?))).unwrap_or(false),
            Err(_) => false,
        };
        // two first requests at once: the first to get here starts it
        if !someone || self.woke.replace(true) {
            return;
        }
        let started = async {
            // nothing to catch up is decided here, before any await: no
            // ledger read, no run
            if self.woke_due()?.is_empty() {
                return Ok(0);
            }
            if self.cfg.test_hooks {
                self.held_woke().await?;
            }
            let read_only = self.read_only().await?;
            // and decided again after the ledger's answer, with no await
            // before the runs it starts: a files trigger's run, or a pause,
            // may have come while it was asked
            let fired = self.fire_woke(read_only);
            if self.cfg.test_hooks {
                // a held wake has decided (`woke-held` reads false again)
                self.del_meta(MetaKey::TestWokeHeld)?;
            }
            fired
        };
        match started.await {
            Ok(0) => {}
            Ok(_) => {
                self.arm_launch().await;
            }
            Err(e) => self.event("woke.failed", &e.message, json!({ "code": e.code })),
        }
    }

    /// The woke triggers' operations with something to catch up: main moved
    /// since the operation's last triggered run started (`WokeCovered`),
    /// or its latest run ended without succeeding (failed, held, blocked).
    /// One queued or running is on it already; a paused one would only be
    /// blocked, so it waits for its unpause. Each wake used to start one
    /// whatever was left, a job of 1.3 to 1.8 s on a brain whose index was
    /// current, and a brain's object sleeps after about 10 s idle (bench,
    /// 2026-11-02): a person met one nearly every time they came back.
    fn woke_due(&self) -> CellResult<Vec<String>> {
        let ops: Vec<String> = self.triggers()?.iter().filter(|t| matches!(t.on, TriggerOn::Woke(_))).map(|t| t.run.clone()).collect();
        if ops.is_empty() {
            return Ok(vec![]);
        }
        let main = self.pin("main")?;
        let covered = self.woke_covered()?;
        let mut due = vec![];
        for op in ops {
            if self.is_paused(&op)? {
                continue;
            }
            // any run on it, however old: a newer one's end says nothing of it
            let active = self.rows("SELECT 1 FROM runs WHERE status IN ('queued', 'running') AND op = ? LIMIT 1", vec![op.as_str().into()])?;
            if !active.is_empty() {
                continue;
            }
            let latest = self.rows("SELECT status FROM runs WHERE op = ? ORDER BY id DESC LIMIT 1", vec![op.as_str().into()])?;
            let status = latest.first().and_then(|r| r["status"].as_str().and_then(RunStatus::parse));
            let caught_up = status == Some(RunStatus::Succeeded) && covered.get(&op) == Some(&main);
            if !caught_up && !due.contains(&op) {
                due.push(op);
            }
        }
        Ok(due)
    }

    /// `WokeCovered`: per woke trigger's operation, the main commit its
    /// last triggered run started at.
    fn woke_covered(&self) -> CellResult<BTreeMap<String, Option<String>>> {
        match self.meta(MetaKey::WokeCovered)? {
            Some(text) => crate::json_text(&text).map_err(|e| CellError::host(format!("the stored woke commits do not decode: {e}"))),
            None => Ok(Default::default()),
        }
    }

    /// A triggered run of `op` started with main at `main`: a woke trigger
    /// of `op` has that much covered. Kept for woke triggers' operations
    /// alone (at most the triggers a manifest declares).
    fn cover_woke(&self, op: &str, main: Option<&str>) -> CellResult<()> {
        let woke: Vec<String> = self.triggers()?.iter().filter(|t| matches!(t.on, TriggerOn::Woke(_))).map(|t| t.run.clone()).collect();
        if !woke.iter().any(|w| w == op) {
            return Ok(());
        }
        let mut covered = self.woke_covered()?;
        covered.retain(|o, _| woke.contains(o));
        covered.insert(op.to_string(), main.map(str::to_string));
        self.set_meta(MetaKey::WokeCovered, &serde_json::to_string(&covered).expect("commits serialize"))
    }

    /// Test fleets: while `hold-woke` is on, a wake with something due
    /// waits here, before the ledger is read, at most `TEST_HOLD_MAX_MS`.
    async fn held_woke(&self) -> CellResult<()> {
        assert!(self.cfg.test_hooks, "only a test fleet holds a wake");
        for _ in 0..TEST_HOLD_MAX_MS / TEST_HOLD_POLL_MS {
            if self.meta(MetaKey::TestHoldWoke)?.is_none() {
                return Ok(());
            }
            self.set_meta(MetaKey::TestWokeHeld, "1")?;
            Delay::from(Duration::from_millis(TEST_HOLD_POLL_MS)).await;
        }
        Ok(())
    }

    /// The runs a woke trigger starts (`woke_chance`) for the operations
    /// with something to catch up (`woke_due`, decided here again: no await
    /// comes between it and the runs it starts), as the fragment, from the
    /// code installed now: how many.
    fn fire_woke(&self, read_only: Option<Why>) -> CellResult<usize> {
        let due = self.woke_due()?;
        let mut started = 0;
        let main = self.pin("main")?;
        for t in self.triggers()?.iter().filter(|t| matches!(t.on, TriggerOn::Woke(_)) && due.contains(&t.run)) {
            self.cover_woke(&t.run, main.as_deref())?;
            self.start_run(NewRun {
                op: &t.run,
                via: Via::Woke,
                trigger: None,
                principal: &self.own_key()?,
                asker: None,
                acting_for: None,
                role: Role::Editor,
                depth: 0,
                call: None,
                input: json!({}),
                owner_read_only: read_only,
            })?;
            started += 1;
        }
        Ok(started)
    }

    /// After code is installed: an operation it does not have loses its
    /// pause and its breaker (one of that name later starts clean). Only
    /// installed code says an operation is gone; a live commit with no app
    /// says nothing about the next one, so it keeps them (plane.rs).
    pub(crate) fn forget_undeclared_pauses(&self) -> CellResult<()> {
        assert!(!self.rows("SELECT id FROM code WHERE id = 1", vec![])?.is_empty(), "pauses are forgotten only against installed code");
        let declared = self.operations()?;
        for table in ["paused_ops", "op_breakers"] {
            for row in self.rows(&format!("SELECT op FROM {table}"), vec![])? {
                let op = row["op"].as_str().expect("op is TEXT");
                if !declared.contains_key(op) {
                    self.exec(&format!("DELETE FROM {table} WHERE op = ?"), vec![op.into()])?;
                }
            }
        }
        Ok(())
    }

    /// Rebuilds the cron schedules from newly installed triggers (none,
    /// when the live commit has no app). A schedule that did not change
    /// keeps its next time, so a redeploy neither skips nor repeats a tick.
    /// The fragment's scheduled records are its data, not its code's, and
    /// no install touches them (schedules.rs).
    pub(crate) fn sync_schedules(&self, triggers: &[TriggerDecl]) -> CellResult<()> {
        let prior: BTreeMap<(String, String), i64> = self
            .rows("SELECT op, cron, next_at FROM schedules", vec![])?
            .iter()
            .map(|r| ((r["op"].as_str().unwrap_or("").to_string(), r["cron"].as_str().unwrap_or("").to_string()), r["next_at"].as_i64().unwrap_or(0)))
            .gathered();
        self.exec("DELETE FROM schedules", vec![])?;
        let now = js::now_ms();
        for (i, t) in triggers.iter().enumerate() {
            let TriggerOn::Cron(expr) = &t.on else { continue };
            let next = prior.get(&(t.run.clone(), expr.clone())).copied().or_else(|| Cron::parse(expr).ok()?.next_after(now));
            if let Some(at) = next {
                self.exec(
                    "INSERT INTO schedules (idx, op, cron, next_at) VALUES (?, ?, ?, ?)",
                    vec![SqlStorageValue::Integer(i as i64), t.run.as_str().into(), expr.as_str().into(), SqlStorageValue::Integer(at)],
                )?;
            }
        }
        Ok(())
    }

    /// From the alarm: the cron schedules due, both kinds, in one pass: the
    /// installed code's triggers start their runs, and the fragment's
    /// scheduled records append theirs (schedules.rs `fire_records`), each
    /// moving on by the one rule (`Cron::next_fire`). A trigger whose
    /// previous run is still going skips this tick; past the owner's
    /// overdraft, each due tick is a blocked run that says why, and no
    /// scheduled record appends (one event says so). The standing is read
    /// first, and only when a schedule is due; the due schedules are read
    /// after it, so what fires and what moves them on is one turn (a deploy
    /// that replaced the code's meanwhile is seen).
    pub(crate) async fn fire_cron(&self) -> CellResult<()> {
        let at = js::now_ms();
        let due = self.count_of(
            "SELECT (SELECT COUNT(*) FROM schedules WHERE next_at <= ?) + (SELECT COUNT(*) FROM record_schedules WHERE next_at <= ?) AS n",
            vec![SqlStorageValue::Integer(at), SqlStorageValue::Integer(at)],
        )?;
        if due == 0 {
            return Ok(());
        }
        let read_only = self.read_only().await?;
        let now = js::now_ms();
        let due = self.rows("SELECT idx, op, cron, next_at FROM schedules WHERE next_at <= ?", vec![SqlStorageValue::Integer(now)])?;
        // bounded: one row per declared cron trigger
        for row in due {
            let (op, expr) = (row["op"].as_str().expect("schedules.op is TEXT NOT NULL"), row["cron"].as_str().expect("schedules.cron is TEXT NOT NULL"));
            let (idx, at) = (row["idx"].as_i64().expect("schedules.idx is INTEGER"), row["next_at"].as_i64().expect("schedules.next_at is INTEGER NOT NULL"));
            let busy = self.count_of(
                "SELECT COUNT(*) AS n FROM runs WHERE op = ? AND via = 'cron' AND status IN ('queued', 'running')",
                vec![op.into()],
            )? > 0;
            if busy {
                self.event("cron.skipped", &format!("{op} ({expr}): the previous run is still going"), json!({ "op": op }));
            } else if !self.is_paused(op)? {
                self.start_run(NewRun {
                    op,
                    via: Via::Cron,
                    trigger: Some(expr.to_string()),
                    principal: &self.own_key()?,
                    asker: None,
                    acting_for: None,
                    role: Role::Editor,
                    depth: 0,
                    call: None,
                    input: json!({ "cron": expr, "at": at }),
                    owner_read_only: read_only,
                })?;
            }
            match Cron::parse(expr).ok().and_then(|c| c.next_fire(at, now)) {
                Some(next) => self.exec("UPDATE schedules SET next_at = ? WHERE idx = ?", vec![SqlStorageValue::Integer(next), SqlStorageValue::Integer(idx)])?,
                None => self.exec("DELETE FROM schedules WHERE idx = ?", vec![SqlStorageValue::Integer(idx)])?,
            }
        }
        self.fire_records(read_only, now).await
    }

    /// When the alarm must next wake for runs and records: a due schedule
    /// of either kind, or queued runs whose Workflows did not start.
    pub(crate) fn runs_due_at(&self) -> CellResult<Option<i64>> {
        let cron = self
            .rows("SELECT MIN(at) AS at FROM (SELECT MIN(next_at) AS at FROM schedules UNION ALL SELECT MIN(next_at) AS at FROM record_schedules)", vec![])?
            .first()
            .and_then(|r| r["at"].as_i64());
        Ok([cron, self.launch_due_at()?].into_iter().flatten().min())
    }

    /// When queued runs' Workflows are due to start: now (the alarm starts
    /// them, `launch_queued`), or once a start that failed may be tried
    /// again; none queued, never.
    fn launch_due_at(&self) -> CellResult<Option<i64>> {
        if self.count_of("SELECT COUNT(*) AS n FROM runs WHERE status = 'queued'", vec![])? == 0 {
            return Ok(None);
        }
        let retry: i64 = self.meta(MetaKey::LaunchRetryAt)?.and_then(|s| s.parse().ok()).unwrap_or(0);
        Ok(Some(retry.max(js::now_ms())))
    }

    /// After a request that may have queued runs: the alarm armed to start
    /// them, soon (`launch_queued`), never their Workflows here. Answers
    /// whether it armed it.
    pub(crate) async fn arm_launch(&self) -> bool {
        let due = match self.launch_due_at() {
            Ok(Some(at)) => at,
            Ok(None) => return false,
            Err(e) => {
                console_error!("{}", json!({ "event": "launch.arm-failed", "code": e.code }));
                return false;
            }
        };
        if let Err(e) = self.schedule_by(due).await {
            console_error!("{}", json!({ "event": "launch.arm-failed", "code": e.code }));
            return false;
        }
        true
    }

    /// From the alarm: a running run whose Workflow ended without reporting
    /// (it errored outside a step, or it is gone) is held.
    pub(crate) async fn reconcile_runs(&self) {
        let Ok(rows) = self.rows(
            &format!("SELECT {RUN_COLUMNS} FROM runs WHERE status = 'running' AND launched_at < ? ORDER BY launched_at LIMIT ?"),
            vec![SqlStorageValue::Integer(js::now_ms() - RECONCILE_AFTER_MS), SqlStorageValue::Integer(RECONCILE_BATCH)],
        ) else {
            return;
        };
        for run in rows.iter().map(run_row) {
            let Ok(instance) = self.instance_id(run.id, run.attempt) else { return };
            let why = match js::jobs_status(self.env.as_ref(), &instance).await {
                Ok(Some(st)) => match st["status"].as_str() {
                    Some(s @ ("errored" | "terminated" | "complete")) => format!("its Workflow ended ({s}) without reporting: {}", st["error"]),
                    _ => continue,
                },
                Ok(None) => "its Workflow is gone".to_string(),
                // the binding did not answer: ask again on the next pass
                Err(_) => continue,
            };
            let _ = self.finish_run(&run, Err(why));
        }
    }

    /// From the alarm: finished runs past their retention go, and past the
    /// count kept, all but those that guard a call that ran, which a retry
    /// may still repeat (`run_retention`): they stay until their window
    /// ends, a succeeded one shed to its guard, so a retry never starts a
    /// run that ran twice.
    pub(crate) fn trim_runs(&self) -> CellResult<()> {
        let now = js::now_ms();
        let window_start = now - crate::channels::retry_horizon_ms();
        self.exec(
            run_retention::RUNS_TRIM_SQL,
            vec![
                SqlStorageValue::Integer(now - limits::RUN_RETENTION_MS),
                SqlStorageValue::Integer(limits::RUNS_KEPT),
                SqlStorageValue::Integer(window_start),
                SqlStorageValue::Integer(limits::HELD_RUNS_GUARDED),
            ],
        )?;
        self.exec(run_retention::RUNS_SHED_SQL, vec![SqlStorageValue::Integer(window_start), SqlStorageValue::Integer(limits::RUNS_KEPT)])?;
        // a run's charges, what its steps bought and asked for go with it (the ledger keeps the month's usage)
        self.exec("DELETE FROM charges WHERE run NOT IN (SELECT id FROM runs)", vec![])?;
        self.exec("DELETE FROM paid WHERE run NOT IN (SELECT id FROM runs)", vec![])?;
        self.exec("DELETE FROM making WHERE run NOT IN (SELECT id FROM runs)", vec![])

    }

    /// `GET /api/f/<name>/runs?status=&op=&limit=`
    pub(crate) fn runs_api(&self, caller: &Caller, status: Option<String>, op: Option<String>, limit: usize) -> CellResult<Response> {
        let role = self.require(caller, false, Role::Viewer)?;
        let mut q = format!("SELECT {RUN_COLUMNS}, {RUN_COST} FROM runs WHERE 1 = 1");
        let mut binds: Vec<SqlStorageValue> = vec![];
        if let Some(s) = status {
            let s = RunStatus::parse(&s).ok_or_else(|| CellError::invalid("status is queued, running, succeeded, held, or blocked"))?;
            q.push_str(" AND status = ?");
            binds.push(s.as_str().into());
        }
        if let Some(op) = &op {
            q.push_str(" AND op = ?");
            binds.push(op.as_str().into());
        }
        q.push_str(" ORDER BY id DESC LIMIT ?");
        binds.push(SqlStorageValue::Integer(limit.clamp(1, 200) as i64));
        let mut runs: Vec<Run> = Vec::new();
        // at most the page's 200
        for r in self.rows(&q, binds)? {
            let run = run_row(&r);
            let shown = self.input_shown(role, &run)?;
            runs.push(run_view(run, r["cost_micros"].as_i64(), None, shown));
        }
        // every row's, not the page's: of `op`'s runs alone when it names
        // one (the SimpleX move's way back asks whether any intake run is
        // unfinished, cell/src/simplex_move.rs)
        let (q, binds) = match op {
            Some(op) => ("SELECT status, COUNT(*) AS n FROM runs WHERE op = ? GROUP BY status", vec![op.into()]),
            None => ("SELECT status, COUNT(*) AS n FROM runs GROUP BY status", vec![]),
        };
        let mut counts = BTreeMap::new();
        for r in self.rows(q, binds)? {
            let status = r["status"].as_str().expect("runs.status is TEXT NOT NULL").to_string();
            counts.insert(status, r["n"].as_u64().expect("COUNT answers a count"));
        }
        json_response(&RunList { runs, counts, paused: self.paused_ops()? })
    }

    /// `GET /api/f/<name>/runs/<id>`: the run, its output, and its input
    /// and error when the reader's role may see them (`input_shown`).
    pub(crate) fn run_api(&self, caller: &Caller, id: &str) -> CellResult<Response> {
        let role = self.require(caller, false, Role::Viewer)?;
        let id: i64 = id.parse().map_err(|_| CellError::invalid("a run id is a number"))?;
        let rows = self.rows(&format!("SELECT {RUN_COLUMNS}, {RUN_COST}, input, output FROM runs WHERE id = ?"), vec![SqlStorageValue::Integer(id)])?;
        let r = rows.first().ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("no run #{id}")))?;
        let run = run_row(r);
        let shown = self.input_shown(role, &run)?;
        // a run has its output once it succeeded
        let output = r["output"].is_string().then(|| stored_json(r, "output"));
        json_response(&run_view(run, r["cost_micros"].as_i64(), Some((stored_json(r, "input"), output)), shown))
    }

    /// Whether `role` sees a run's input, and its error (a job's thrown
    /// message may quote its input). A channel's run holds the record that
    /// started it (`fire_channel`), kept whole for the job's steps and
    /// replays, so it is shown as the record is: to a role that may read
    /// its channel, asked of `channel_read_role` as every read of a record
    /// asks. A channel no longer declared has no reader, so its runs'
    /// records show to no one. Every other run's input is what its caller
    /// or trigger handed it, a viewer's to see. Its output is the app's
    /// own answer, a viewer's to see whatever it copied (docs/api.md).
    fn input_shown(&self, role: Role, run: &RunRow) -> CellResult<bool> {
        if run.via != Via::Channel {
            return Ok(true);
        }
        let channel = run.trigger.as_deref().ok_or_else(|| CellError::host(format!("channel run #{} names no channel", run.id)))?;
        match self.channel_read_role(channel) {
            Ok(read) => Ok(role >= read),
            Err(gone) if gone.code == ErrorCode::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// `POST /api/f/<name>/replay` (editor): a held or blocked run again, as
    /// a new attempt with its original input. Steps that already applied a
    /// mutation replay it rather than apply it twice. A replay writes as
    /// the call it repeats does: past the owner's overdraft it is refused.
    pub(crate) async fn replay(&self, caller: &Caller, body: Replay) -> CellResult<Response> {
        self.require(caller, false, Role::Editor)?;
        self.writable().await?;
        let rows = self.rows(run_retention::RUN_REPLAY_SQL, vec![SqlStorageValue::Integer(body.run)])?;
        let Some(row) = rows.first() else {
            let exists = !self.rows("SELECT id FROM runs WHERE id = ?", vec![SqlStorageValue::Integer(body.run)])?.is_empty();
            return Err(match exists {
                true => CellError::invalid(format!("run #{} is not held or blocked", body.run)),
                false => CellError::new(ErrorCode::NotFound, format!("no run #{}", body.run)),
            });
        };
        let by = npub::display(self.caller_id(caller)?);
        let op = row["op"].as_str().expect("runs.op is TEXT NOT NULL");
        self.event("run.replayed", &format!("{op} run #{} by {by}", body.run), json!({ "run": body.run }));
        self.later();
        json_response(&json!({ "ok": true, "run": body.run, "attempt": row["attempt"] }))
    }

    /// `POST /api/f/<name>/pause` (editor)
    pub(crate) fn pause(&self, caller: &Caller, body: SetPaused) -> CellResult<Response> {
        self.require(caller, false, Role::Editor)?;
        self.declared(&body.op)?;
        let by = npub::display(self.caller_id(caller)?);
        self.set_paused(&body.op, body.paused, &by, "")?;
        json_response(&json!({ "ok": true, "op": body.op, "paused": body.paused }))
    }

    /// `GET /api/f/<name>/triggers`
    pub(crate) fn triggers_api(&self, caller: &Caller) -> CellResult<Response> {
        self.require(caller, false, Role::Viewer)?;
        // keyed as sync_schedules keys them, not by position: triggers()
        // leaves out a kind this release does not know
        let next: BTreeMap<(String, String), i64> = self
            .rows("SELECT op, cron, next_at FROM schedules", vec![])?
            .iter()
            .filter_map(|r| Some(((r["op"].as_str()?.to_string(), r["cron"].as_str()?.to_string()), r["next_at"].as_i64()?)))
            .gathered();
        let paused = self.paused_ops()?;
        let triggers: Vec<Value> = self
            .triggers()?
            .into_iter()
            .map(|t| {
                let mut v = serde_json::to_value(&t).expect("a trigger serializes");
                v["paused"] = json!(paused.contains(&t.run));
                if let TriggerOn::Cron(expr) = &t.on {
                    v["said"] = json!(fragment_core::schedule::said(expr));
                    if let Some(at) = next.get(&(t.run.clone(), expr.clone())) {
                        v["nextAt"] = json!(at);
                    }
                }
                v
            })
            .collect();
        json_response(&json!({ "triggers": triggers, "paused": paused }))
    }

    /// `POST /api/f/<name>/inbox` (the inbox token): a webhook's delivery,
    /// appended to the `inbox` channel; the operations it triggers run with
    /// the record. Records whose runs have not succeeded are pending; past
    /// the cap a post is refused, so overload is a 429, not memory.
    pub(crate) async fn inbox(&self, given: Admits, hops: u32, body: &[u8]) -> CellResult<Response> {
        let answer = self.admitted(given, body).await?;
        // a delivery to the inbox is a write
        self.writable().await?;

        let pending = self.count_of(
            "SELECT COUNT(*) AS n FROM runs WHERE via = 'channel' AND trigger = 'inbox' AND status IN ('queued', 'running', 'held', 'blocked')",
            vec![],
        )?;
        if pending >= limits::INBOX_PENDING_MAX {
            self.event("inbox.rejected", &format!("the inbox is full ({pending} pending)"), json!({ "pending": pending }));
            return Err(CellError::new(
                ErrorCode::RateLimited,
                format!("the inbox has {pending} records waiting on their runs; replay or fix the held ones, then retry"),
            ));
        }
        if body.len() > limits::RECORD_BODY_MAX_BYTES {
            return Err(CellError::too_large("an inbox delivery", body.len(), limits::RECORD_BODY_MAX_BYTES));
        }
        let parsed: Value = serde_json::from_slice(body).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(body).into_owned()));
        let record_body = match parsed.get("payload") {
            Some(payload) => json!({ "source": parsed["source"].as_str().unwrap_or("external"), "payload": payload }),
            None => json!({ "source": "external", "payload": parsed }),
        };
        // unkeyed: a sender's retry is a new record, so a failure of its
        // triggers is the sender's error to see, never a silent 200
        let record = self.append("inbox", "inbox", Author::Door, "message", &record_body, None)?.ok_or_else(|| CellError::host("an inbox append returned nothing"))?;
        let runs = self.published(&record, true, hops, &mut js::Laps::start()).await?;
        let answered = match answer {
            Some(op) => self.inbox_answer(&op, &record, hops).await?,
            None => Answer::Platform,
        };
        match answered {
            Answer::Platform => json_response(&json!({ "ok": true, "seq": record.seq, "runs": runs })),
            Answer::Json(text) => crate::json_response::json_bytes(text.into_bytes()),
            Answer::Text(text) => {
                let h = Headers::new();
                h.set("content-type", "text/plain; charset=utf-8")?;
                h.set("cache-control", "no-store")?;
                h.set("x-content-type-options", "nosniff")?;
                Ok(Response::ok(text)?.with_headers(h))
            }
        }
    }

    /// `POST /api/f/<name>/inbox/quiet`, admitted as a delivery is: whether
    /// anything is on its way through this fragment's inbox and its
    /// answers, asked by a door before it stops (cell/door.mjs, a way back):
    /// a run its triggers started (a message in, a reply or a question
    /// out) not done, or a member at work in it (its newest turn record on
    /// `work`, as its list row says it: started, a step, or a card answered,
    /// at most the bridge's `TURN_IDLE_MS_MAX` ago). `{busy}`: why, or null.
    pub(crate) async fn inbox_quiet(&self, given: Admits, body: &[u8]) -> CellResult<Response> {
        // its door's question alone: a connector's (its template a door's),
        // under its code's inbox secret, never a webhook's token (what runs
        // here is its members' to read: Codex's check of 5038d9523)
        if matches!(given, Admits::Token(_)) || self.meta(MetaKey::DoorTemplate)?.is_none() {
            return Err(CellError::new(ErrorCode::NotFound, "no route POST /api/inbox/quiet"));
        }
        self.admitted(given, body).await?;
        let run = self.rows("SELECT op, status FROM runs WHERE via = 'channel' AND status IN ('queued', 'running', 'held', 'blocked') ORDER BY id LIMIT 1", vec![])?;
        let at_work = "SELECT 1 FROM listed_refs WHERE channel = 'work' AND at > ? AND (kind IN ('turn.start', 'turn.step') OR (kind = 'turn.prompt.closed' AND json_extract(fields, '$.outcome') = 'answered')) LIMIT 1";
        let busy = match run.first() {
            Some(r) => Some(format!("has a {} run {}", r["op"].as_str().unwrap_or(""), r["status"].as_str().unwrap_or(""))),
            None => (!self.rows(at_work, vec![SqlStorageValue::Integer(js::now_ms() - TURN_IDLE_MS_MAX)])?.is_empty()).then(|| "has its agent at work in it".to_string()),
        };
        json_response(&json!({ "busy": busy }))
    }

    /// Whether `body` is let in, as its inbox lets a delivery in (its code's
    /// secret, else its inbox token): the operation that answers it, if any.
    async fn admitted(&self, given: Admits, body: &[u8]) -> CellResult<Option<String>> {
        self.name()?;
        Ok(match given {
            Admits::Token(token) => {
                if !crate::serve::eq_ct(&token, &self.must(MetaKey::InboxToken)?) {
                    return Err(CellError::new(ErrorCode::Forbidden, "bad inbox token (x-fragment-inbox-token, or ?t=)"));
                }
                None
            }
            Admits::Code { inbox, headers } => {
                let name = inbox.check.secret();
                // nothing is taken before its secret is set
                let key = match self.stored_secret(name)? {
                    Some(stored) => Some(self.open_secret(name, &stored.sealed).await?),
                    None => None,
                };
                let read = |h: &str| headers.get(h).ok().flatten();
                match &inbox.check {
                    InboxCheck::Header { header, .. } => {
                        let refused = || CellError::new(ErrorCode::Forbidden, format!("bad inbox secret ({header}): this inbox takes a delivery only with its secret there"));
                        let key = key.ok_or_else(refused)?;
                        let given = read(header).unwrap_or_default();
                        if given.is_empty() || !crate::serve::eq_ct(&given, &String::from_utf8_lossy(&key)) {
                            return Err(refused());
                        }
                    }
                    InboxCheck::Hmac(h) => {
                        let refused = |why: &str| CellError::new(ErrorCode::Forbidden, format!("bad inbox signature ({}): this inbox takes a delivery only signed by its secret{why}", h.header));
                        let key = key.ok_or_else(|| refused(""))?;
                        h.check(&key, &read, body, js::now_ms() / 1000).map_err(|why| refused(&format!(": {}", why.message())))?;
                    }
                }
                inbox.answer
            }
        })
    }

    /// Its `answer` query, asked with a delivery it stored as its triggers
    /// are (as the fragment, an editor), its result bounded as any query's
    /// (`RESULT_MAX_BYTES`): what it says back.
    async fn inbox_answer(&self, op: &str, record: &ChannelRecord, depth: u32) -> CellResult<Answer> {
        let decl = self.declared(op)?;
        // its install checked it, and stored both in one step
        assert!(decl.kind == OpKind::Query, "an inbox's answer is a query (manifest::parse)");
        let own = self.own_key()?;
        let input = app_input(record);
        let inv = Invocation { principal: &own, asker: None, other: None, role: Role::Editor, op, decl, id: format!("record:inbox:{}:{op}", record.seq), input, depth, via: Via::Channel, trigger: Some("inbox".into()) };
        let result: Value = crate::json_text(self.invoke(inv).await?.result.get()).map_err(|e| CellError::host(format!("{op}'s result is not JSON: {e}")))?;
        fragment_core::inbox::answer(&result).map_err(|why| CellError::new(ErrorCode::AppFailed, format!("{op}: {why}")))
    }

    /// A secret as it is stored: sealed, and the hosts it may go to.
    pub(crate) fn stored_secret(&self, name: &str) -> CellResult<Option<StoredSecret>> {
        let rows = self.rows("SELECT s.sealed, h.host FROM secrets s LEFT JOIN secret_hosts h ON h.name = s.name WHERE s.name = ? ORDER BY h.host", vec![name.into()])?;
        let Some(sealed) = rows.first().and_then(|r| r["sealed"].as_str()).map(str::to_string) else { return Ok(None) };
        let hosts: Vec<String> = rows.iter().filter_map(|r| r["host"].as_str().map(str::to_string)).collect();
        assert!(hosts.len() <= limits::SECRET_HOSTS_MAX, "a secret's hosts are bounded at its put");
        Ok(Some(StoredSecret { sealed, hosts }))
    }

    /// A secret's value, for the egress point only (it opens in this cell
    /// alone). A value sealed under a previous host secret is stored
    /// resealed.
    pub(crate) async fn open_secret(&self, name: &str, sealed: &str) -> CellResult<Vec<u8>> {
        let opened = keys::open(&self.env, &self.scope(), sealed).await.map_err(|e| CellError::host(format!("secret {name}: {}", e.message)))?;
        if let Some(fresh) = opened.resealed {
            self.exec("UPDATE secrets SET sealed = ? WHERE name = ? AND sealed = ?", vec![fresh.into(), name.into(), sealed.into()])?;
            self.event("secret.resealed", &format!("secret {name} resealed under the current host secret"), json!({ "name": name }));
        }
        Ok(opened.plaintext)
    }
}
