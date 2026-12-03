//! `POST /api/admin/computers/restart-running`: every running computer
//! restarted as its owner restarts it (docs/api.md, Operators), so what it
//! did since its last save is saved before something stops them all: a
//! self-hosted box's stop (`fragment-box stop`, before celld goes down).
//! Each is its owner's own restart (`POST /api/computers/{id}/restart`,
//! asked as its owner): it saves if it can, stops whether or not it did,
//! and owes its start to its alarm, so it starts again from that save when
//! its deployment runs again. A computer asleep, or that won't wake, is
//! left as it is.

use fragment_proto::computer::{ComputerPhase, ComputerView};
use futures_util::future::{join_all, select, Either};
use serde_json::{json, Value};
use worker::{Delay, Env, Method};

use fragment_proto::ErrorCode;

use crate::ask_registry;
use crate::error::{CellError, CellResult};
use crate::registry::admin;

/// How long the restarts are waited for, together: a computer's restart
/// answers within its sleep's steps (the Computer's `SLEEP_STEPS_MS`, 14
/// minutes at most: docs/api.md, `POST /api/computers/{id}/sleep`). One
/// past it is said to have timed out, its restart left running; a box's
/// stop (`TimeoutStopSec`, 15 minutes) then goes on without it.
const WAIT_MS: u64 = 14 * 60_000;
/// How often a computer that was going to sleep is looked at again until
/// its sleep (now its restart's) ended.
const LOOK_EVERY_MS: u64 = 2_000;
/// People whose computers are looked at, at once.
const LOOKS_AT_ONCE: usize = 32;
/// People read at most: every person of the deployment, a page at a time
/// (`reads::people`, 100 a page); past it, refused, not cut short.
const PEOPLE_MAX: usize = 100_000;

/// Every running computer restarted, and what became of each.
pub(crate) async fn restart_running(env: &Env, by: &str) -> CellResult<Value> {
    let t0 = crate::js::now_ms();
    let mut people = vec![];
    let mut after = None;
    // bounded: PEOPLE_MAX, each page at least one person or the last
    loop {
        let page = super::reads::people(env, None, after).await?;
        people.extend(page.people.into_iter().map(|p| p.npub));
        if people.len() > PEOPLE_MAX {
            return Err(CellError::invalid(format!("past {PEOPLE_MAX} people: restart their computers one by one")));
        }
        match page.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    let deadline = t0 + WAIT_MS as i64;
    let mut computers = vec![];
    for chunk in people.chunks(LOOKS_AT_ONCE) {
        computers.extend(join_all(chunk.iter().map(|p| restart_one(env, p, deadline))).await.into_iter().flatten());
    }
    let counted = |o: &str| computers.iter().filter(|c| c["outcome"] == o).count();
    let detail = format!("{} running: {} saved, {} not saved, {} timed out, {} failed", computers.len(), counted("saved"), counted("not_saved"), counted("timed_out"), counted("failed"));
    ask_registry(env, &admin::Note { by: by.to_string(), action: "restart-running".into(), target: "computers".into(), detail, request: None }).await?;
    Ok(json!({ "computers": computers, "ms": crate::js::now_ms() - t0 }))
}

/// `person`'s computer restarted if it runs: what became of it, or
/// nothing when it has none or runs nothing.
async fn restart_one(env: &Env, person: &str, deadline: i64) -> Option<Value> {
    let id = fragment_core::computer::default_computer_of(person);
    let before = match view(env, person, &id).await {
        Ok(v) => v,
        Err(e) if e.code == ErrorCode::NotFound => return None,
        Err(e) => return Some(json!({ "person": person, "computer": id, "outcome": "failed", "why": e.message })),
    };
    if !matches!(before.phase, ComputerPhase::Starting | ComputerPhase::Awake | ComputerPhase::Sleeping) {
        return None;
    }
    let newest = |v: &ComputerView| v.saves.iter().map(|s| s.number).max().unwrap_or(0);
    let asked = async {
        let body = serde_json::to_vec(&json!({ "generation": before.generation })).map_err(|e| CellError::host(e.to_string()))?;
        let mut answered: ComputerView = decode(crate::computer::api_as(env, person, Method::Post, &id, &[&id, "restart"], &body).await?).await?;
        // a sleep under way, now the restart's, answers at once: its end is
        // waited for here, as the owner's page follows it
        while answered.phase == ComputerPhase::Sleeping {
            Delay::from(std::time::Duration::from_millis(LOOK_EVERY_MS)).await;
            answered = view(env, person, &id).await?;
        }
        Ok::<_, CellError>(answered)
    };
    let left = u64::try_from(deadline - crate::js::now_ms()).unwrap_or(0);
    let timer = Delay::from(std::time::Duration::from_millis(left));
    let mut out = json!({ "person": person, "computer": id, "generation": before.generation, "phase": before.phase });
    match select(std::pin::pin!(asked), timer).await {
        Either::Left((Ok(after), _)) => {
            let saved = newest(&after) > newest(&before);
            out["outcome"] = json!(if saved { "saved" } else { "not_saved" });
            if saved {
                out["save"] = json!(newest(&after));
            }
            if let Some(why) = after.why.filter(|_| !saved) {
                out["why"] = json!(why);
            }
        }
        Either::Left((Err(e), _)) => {
            out["outcome"] = json!("failed");
            out["why"] = json!(e.message);
        }
        Either::Right(_) => out["outcome"] = json!("timed_out"),
    }
    worker::console_log!("{}", json!({ "restart_running": out }));
    Some(out)
}

/// `person`'s computer `id`, as its owner reads it.
async fn view(env: &Env, person: &str, id: &str) -> CellResult<ComputerView> {
    decode(crate::computer::api_as(env, person, Method::Get, id, &[id], &[]).await?).await
}

async fn decode(mut res: worker::Response) -> CellResult<ComputerView> {
    let status = res.status_code();
    let bytes = res.bytes().await?;
    if !(200..300).contains(&status) {
        let why = format!("{status}: {}", String::from_utf8_lossy(&bytes).chars().take(300).collect::<String>());
        return Err(if status == 404 { CellError::new(ErrorCode::NotFound, why) } else { CellError::host(why) });
    }
    serde_json::from_slice(&bytes).map_err(|e| CellError::host(format!("a computer's view: {e}")))
}
