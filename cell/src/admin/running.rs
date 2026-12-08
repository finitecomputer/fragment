//! A deployment's stop and its start again, for its running computers
//! (docs/api.md, Operators), as a self-hosted box's unit makes them
//! (`fragment-box stop`, before its runtime goes down; `fragment-box run`,
//! once it is up again):
//!
//! - `POST /api/admin/computers/sleep-running`: every running computer put
//!   to sleep as its owner puts it (`POST /api/computers/{id}/sleep`, asked
//!   as its owner): what it did since its last save is saved, and it stops.
//!   Nothing is asked to start: a start the stop raced would be cut short
//!   by it. One that starts again by itself (always on) or is woken (its
//!   owner's tab) while the rest sleep is put to sleep again, once all
//!   have, so what the stop can still cut short is a moment's work.
//!   Answers which ran, and what became of each.
//! - `POST /api/admin/computers/wake` `{people}`: each one's computer woken
//!   as its owner wakes it (`POST /api/computers/{id}/wake`), from that
//!   save: the ones the stop put to sleep, once the deployment runs again.
//!   One whose own start the stop raced (always on, wanted again at once)
//!   starts again, as after any start whose isolate went.
//!
//! A computer asleep, or that won't wake, is left as it is.

use std::collections::BTreeMap;

use fragment_proto::computer::ComputerPhase;
use fragment_proto::ErrorCode;
use futures_util::future::{select, Either};
use futures_util::StreamExt as _;
use serde_json::{json, Value};
use worker::{Delay, Env, Method};

use crate::ask_registry;
use crate::error::{CellError, CellResult};
use crate::registry::admin;

/// How long the sleeps are waited for, together: a computer's sleep
/// answers within its steps (the Computer's `SLEEP_STEPS_MS`, 14 minutes
/// at most: docs/api.md, `POST /api/computers/{id}/sleep`). One past it is
/// said to have timed out, its sleep left running; a box's stop
/// (`TimeoutStopSec`, 15 minutes) goes on without it.
const SLEEP_WAIT_MS: u64 = 14 * 60_000;
/// How long the wakes are waited for, together: a start's deadline
/// (`fragment_core::computer::START_DEADLINE_MS`, 15 minutes).
const WAKE_WAIT_MS: u64 = fragment_core::computer::START_DEADLINE_MS as u64;
/// How often a computer that was going to sleep is looked at again until
/// its sleep ended.
const LOOK_EVERY_MS: u64 = 2_000;
/// Computers asked at once: as one ends, the next is asked.
const AT_ONCE: usize = 32;
/// Times every computer is looked at: once, then again for any that
/// started again meanwhile.
const PASSES: usize = 2;
/// People read, or named to wake, at most.
const PEOPLE_MAX: usize = 100_000;

/// Every running computer put to sleep, and what became of each.
pub(crate) async fn sleep_running(env: &Env, by: &str) -> CellResult<Value> {
    let t0 = crate::js::now_ms();
    let mut people = vec![];
    let mut after = None;
    // bounded: PEOPLE_MAX, each page at least one person or the last
    loop {
        let page = super::reads::people(env, None, after).await?;
        people.extend(page.people.into_iter().map(|p| p.npub));
        if people.len() > PEOPLE_MAX {
            return Err(CellError::invalid(format!("past {PEOPLE_MAX} people: put their computers to sleep one by one")));
        }
        match page.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    let deadline = t0 + SLEEP_WAIT_MS as i64;
    // each computer's newest outcome: a second pass's, for one that ran
    // again after its first
    let mut outcomes: BTreeMap<String, Value> = BTreeMap::new();
    for pass in 0..PASSES {
        if pass > 0 && crate::js::now_ms() >= deadline {
            break;
        }
        let again = pass > 0;
        let ended: Vec<Option<Value>> = futures_util::stream::iter(people.iter()).map(|p| sleep_one(env, p, deadline, again)).buffer_unordered(AT_ONCE).collect().await;
        for out in ended.into_iter().flatten() {
            let computer = out["computer"].as_str().unwrap_or_default().to_string();
            // a later pass never hides what an earlier one found lost
            if outcomes.get(&computer).is_none_or(|was| was["outcome"] == "saved") {
                outcomes.insert(computer, out);
            }
        }
    }
    let computers: Vec<Value> = outcomes.values().cloned().collect();
    let counted = |o: &str| computers.iter().filter(|c| c["outcome"] == o).count();
    let detail = format!("{} running: {} saved, {} not saved, {} timed out, {} failed", computers.len(), counted("saved"), counted("not_saved"), counted("timed_out"), counted("failed"));
    ask_registry(env, &admin::Note { by: by.to_string(), action: "sleep-running".into(), target: "computers".into(), detail, request: None }).await?;
    Ok(json!({ "computers": computers, "ms": crate::js::now_ms() - t0 }))
}

/// `person`'s computer put to sleep if it runs: what became of it, or
/// nothing when it has none or runs nothing. `saved` when its sleep ended
/// and the life it slept from lost nothing, by the platform's own account
/// of each life (a `went_back` notice for it, past its last save: its sleep
/// saved nothing, or its final flush did not finish); its newest save's
/// number beside it, when it has one.
async fn sleep_one(env: &Env, person: &str, deadline: i64, again: bool) -> Option<Value> {
    let id = fragment_core::computer::default_computer_of(person);
    let before = match within(view(env, person, &id), deadline).await {
        Some(Ok(v)) => v,
        Some(Err(e)) if e.code == ErrorCode::NotFound => return None,
        Some(Err(e)) => return Some(json!({ "person": person, "computer": id, "outcome": "failed", "why": e.message })),
        None => return Some(json!({ "person": person, "computer": id, "outcome": "timed_out" })),
    };
    if !matches!(before.phase, ComputerPhase::Starting | ComputerPhase::Awake | ComputerPhase::Sleeping) {
        return None;
    }
    let newest = |v: &View| v.saves.iter().map(|s| s.number).max();
    let lost = |v: &View| v.notices.iter().any(|n| n.kind == "went_back" && n.life == Some(before.generation) && !n.unchanged);
    let asked = async {
        let mut answered: View = decode(crate::computer::api_as(env, person, Method::Post, &id, &[&id, "sleep"], &[]).await?).await?;
        // a sleep under way (its own, or one before this ask) answers as it
        // is: its end is waited for here, as the owner's page follows it
        while answered.phase == ComputerPhase::Sleeping {
            Delay::from(std::time::Duration::from_millis(LOOK_EVERY_MS)).await;
            answered = view(env, person, &id).await?;
        }
        Ok::<_, CellError>(answered)
    };
    let mut out = json!({ "person": person, "computer": id, "generation": before.generation, "phase": before.phase });
    if again {
        out["again"] = json!(true);
    }
    match within(asked, deadline).await {
        Some(Ok(after)) => {
            // ended: asleep, or another start since (always on, or woken)
            let ended = after.phase != ComputerPhase::Awake || after.generation > before.generation;
            let saved = ended && !lost(&after);
            out["outcome"] = json!(if saved { "saved" } else { "not_saved" });
            if let Some(n) = newest(&after).filter(|_| saved) {
                out["save"] = json!(n);
            }
            if let Some(why) = after.why.filter(|_| !saved) {
                out["why"] = json!(why);
            }
        }
        Some(Err(e)) => {
            out["outcome"] = json!("failed");
            out["why"] = json!(e.message);
        }
        None => out["outcome"] = json!("timed_out"),
    }
    worker::console_log!("{}", json!({ "sleep_running": unworded(&out) }));
    Some(out)
}

/// `{people}`: each one's computer woken as its owner wakes it, and what
/// became of each.
pub(crate) async fn wake(env: &Env, by: &str, bytes: &[u8]) -> CellResult<Value> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Wake {
        people: Vec<String>,
    }
    let asked: Wake = serde_json::from_slice(bytes).map_err(|e| CellError::invalid(format!("body: {e}")))?;
    if asked.people.len() > PEOPLE_MAX {
        return Err(CellError::invalid(format!("past {PEOPLE_MAX} people")));
    }
    if let Some(p) = asked.people.iter().find(|p| !fragment_core::npub::is_identity(p)) {
        return Err(CellError::invalid(format!("{p:?} is no person's npub")));
    }
    let t0 = crate::js::now_ms();
    let deadline = t0 + WAKE_WAIT_MS as i64;
    let computers: Vec<Value> = futures_util::stream::iter(asked.people.iter()).map(|p| wake_one(env, p, deadline)).buffer_unordered(AT_ONCE).collect().await;
    let awake = computers.iter().filter(|c| c["outcome"] == "awake").count();
    ask_registry(env, &admin::Note { by: by.to_string(), action: "wake".into(), target: "computers".into(), detail: format!("{} asked: {awake} awake", computers.len()), request: None }).await?;
    Ok(json!({ "computers": computers, "ms": crate::js::now_ms() - t0 }))
}

/// `person`'s computer woken: what became of it.
async fn wake_one(env: &Env, person: &str, deadline: i64) -> Value {
    let id = fragment_core::computer::default_computer_of(person);
    let asked = async { decode(crate::computer::api_as(env, person, Method::Post, &id, &[&id, "wake"], &[]).await?).await };
    let mut out = json!({ "person": person, "computer": id });
    match within(asked, deadline).await {
        Some(Ok(v)) => {
            out["outcome"] = json!(if v.phase == ComputerPhase::Awake { "awake" } else { "not_awake" });
            out["phase"] = json!(v.phase);
            out["generation"] = json!(v.generation);
        }
        Some(Err(e)) => {
            out["outcome"] = json!("failed");
            out["why"] = json!(e.message);
        }
        None => out["outcome"] = json!("timed_out"),
    }
    worker::console_log!("{}", json!({ "wake": unworded(&out) }));
    out
}

/// `f` until `deadline` (ms): its answer, or nothing once it passed.
async fn within<T>(f: impl std::future::Future<Output = T>, deadline: i64) -> Option<T> {
    let left = u64::try_from(deadline - crate::js::now_ms()).unwrap_or(0);
    match select(std::pin::pin!(f), Delay::from(std::time::Duration::from_millis(left))).await {
        Either::Left((v, _)) => Some(v),
        Either::Right(_) => None,
    }
}

/// What this reads of a computer's view (`ComputerView`, as its owner reads
/// it): these fields alone, so the admin Worker carries no decoder for the
/// rest of it.
#[derive(serde::Deserialize)]
struct View {
    phase: ComputerPhase,
    generation: u64,
    #[serde(default)]
    why: Option<String>,
    #[serde(default)]
    saves: Vec<Save>,
    #[serde(default)]
    notices: Vec<Notice>,
}

#[derive(serde::Deserialize)]
struct Save {
    number: u64,
}

/// A `ComputerNotice`: its `kind`, and a `went_back`'s life and whether it
/// changed since the save it went back to.
#[derive(serde::Deserialize)]
struct Notice {
    kind: String,
    #[serde(default)]
    life: Option<u64>,
    #[serde(default)]
    unchanged: bool,
}

/// `person`'s computer `id`, as its owner reads it.
async fn view(env: &Env, person: &str, id: &str) -> CellResult<View> {
    decode(crate::computer::api_as(env, person, Method::Get, id, &[id], &[]).await?).await
}

async fn decode(mut res: worker::Response) -> CellResult<View> {
    let status = res.status_code();
    let bytes = res.bytes().await?;
    if !(200..300).contains(&status) {
        let why = format!("{status}: {}", String::from_utf8_lossy(&bytes).chars().take(300).collect::<String>());
        return Err(if status == 404 { CellError::new(ErrorCode::NotFound, why) } else { CellError::host(why) });
    }
    serde_json::from_slice(&bytes).map_err(|e| CellError::host(format!("a computer's view: {e}")))
}

/// What an operator's sleep or wake logs: its outcome, never its `why`
/// (a computer's or an error's words: FIN-1108); the operator's answer
/// holds it.
fn unworded(out: &Value) -> Value {
    let mut logged = out.clone();
    if let Some(o) = logged.as_object_mut() {
        o.remove("why");
    }
    logged
}
