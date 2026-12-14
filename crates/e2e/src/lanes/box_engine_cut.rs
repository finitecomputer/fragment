//! An awake computer through its engine's restart, on a self-hosted box
//! (the `box-engine-cut` section). A box's celld holds each running
//! computer's `wait` on its container engine: on a box with more Macs, the
//! placer's socket (sandcastle's docs/placer.md). The placer's restart cuts
//! those connections, and its socket is refused for the seconds it takes to
//! come back, while the computers' VMs run on.
//!
//! Goal: a computer awake, its container ready (its start answered, its
//! wait held), as its engine's socket is cut (the command
//! `FRAGMENT_E2E_ENGINE_CUT` names, which returns once the socket serves
//! again: the placer's restart, or a proxy's cut standing in for one) runs
//! on: the same container, started at the same time, the same start of
//! its computer, awake and never told it won't wake, its wait held again
//! (celld's `container_wait_resumed`) and held still. It then sleeps and
//! wakes on a new start. Before, celld read the cut as its run's end, its
//! object started it again, and the engine refused (409, already running).
//! The section skips with no command: only a node on celld, in front of an
//! engine that command restarts, has the seam.

use std::time::Duration;

use anyhow::Result;
use serde_json::{json, Value};

use super::computers::{notice, phase, put_to_sleep};
use crate::api::Api;
use crate::{Need, Suite};

const SECTION: &str = "box-engine-cut";

/// The command that cuts the node's engine socket and returns once it
/// serves again, run by `sh -c`.
const CUT: &str = "FRAGMENT_E2E_ENGINE_CUT";

/// A stub's start, a sleep's save and stop: each well within this.
const WAKE: Duration = Duration::from_secs(120);
/// How long after the cut its wait may take to be held again: the engine
/// is asked each second whether its container still runs.
const RESUMED: Duration = Duration::from_secs(60);
/// How long after that the computer is watched for a start that should not
/// come: a run read as ended is started again within seconds.
const SETTLED: Duration = Duration::from_secs(15);
/// How long its wait is then watched for breaking again (held again each
/// second if it did), and its view asked for.
const STILL: Duration = Duration::from_secs(5);
/// From its engine's ready to its start answered and its wait sent.
const HANDED: Duration = Duration::from_secs(2);

const CHECKS: [&str; 2] = [
    "an awake computer's engine socket cut (the placer restarted) and back: the same container runs, started when it was, its wait held again and still, its computer awake on the same start, never told it won't wake",
    "it then sleeps, and wakes again on a new start",
];

/// How many times the node's logs say a container's wait was held again.
fn resumed(s: &Suite) -> usize {
    super::vault::logs(s).matches("container_wait_resumed").count()
}

pub fn box_engine_cut(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section(SECTION, &[Need::Computers]) {
        return Ok(());
    }
    let Some(cut) = std::env::var(CUT).ok().filter(|c| !c.trim().is_empty()) else {
        for check in CHECKS {
            s.skip(check, &format!("{CUT} names no command that cuts the node's engine socket"));
        }
        return Ok(());
    };
    let owner = api.person()?;
    let made = api.signed(&owner, "POST", "/api/computers", Some(&json!({})))?;
    let id = made.body["computer"].as_str().unwrap_or("").to_string();
    anyhow::ensure!(made.status == 200, "a computer: {made}");
    let view = || api.signed(&owner, "GET", &format!("/api/computers/{id}"), None).map(|r| r.body).unwrap_or(Value::Null);
    let earlier: Vec<Value> = s.engine_containers()?.into_iter().map(|c| c["name"].clone()).collect();
    let _ = api.patient(WAKE).signed(&owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})));
    // its container: the one its wake started (and any other started
    // meanwhile), each ready as its engine says (`running`: its start's
    // `?wait=ready` answered), so the cut finds a wait, not a start
    let mut before = Value::Null;
    let mut ours: Vec<Value> = vec![];
    let ready = s.eventually(WAKE, || {
        before = view();
        ours = s.engine_containers().unwrap_or_default().into_iter().filter(|c| !earlier.contains(&c["name"])).collect();
        before["phase"] == "awake" && !ours.is_empty() && ours.iter().all(|c| c["state"] == "running")
    });
    anyhow::ensure!(ready, "its computer awake and its container ready before the cut: {before} {ours:?}");
    // the start's answer reaches celld, and its wait is sent, a moment on
    std::thread::sleep(HANDED);
    let life = before["generation"].clone();

    let held = resumed(s);
    let ran = std::process::Command::new("sh").arg("-c").arg(&cut).status()?;
    anyhow::ensure!(ran.success(), "{CUT} ({cut}): {ran}");
    s.eventually(RESUMED, || resumed(s) > held);
    // watched on: a run read as ended is started again within seconds, and
    // a wait that keeps breaking is held again each second
    std::thread::sleep(SETTLED);
    let settled = resumed(s);
    std::thread::sleep(STILL);
    let resumes = resumed(s) - held;
    let mut after = Value::Null;
    s.eventually(STILL, || {
        after = view();
        !after.is_null()
    });
    let now = s.engine_containers().unwrap_or_default();
    let same = ours.iter().all(|c| now.iter().any(|n| n["name"] == c["name"] && n["state"] == "running" && n["startedAtMs"].is_number() && n["startedAtMs"] == c["startedAtMs"]));
    s.ok(
        CHECKS[0],
        same && resumes > 0 && resumed(s) == settled && after["phase"] == "awake" && after["generation"] == life && notice(&after, "wont_wake").is_null(),
        json!({ "before": before, "after": after, "containers": { "before": ours, "after": now }, "resumed": resumes, "still": resumed(s) == settled }),
    );

    let (slept, last) = put_to_sleep(s, api, &owner, &id);
    let woke = api.patient(WAKE).signed(&owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})))?;
    let mut again = Value::Null;
    let up = s.eventually(WAKE, || {
        again = view();
        again["phase"] == "awake" || again["phase"] == "wont_wake"
    });
    s.ok(
        CHECKS[1],
        slept && woke.status == 200 && up && again["phase"] == "awake" && again["generation"].as_u64().zip(life.as_u64()).is_some_and(|(now, then)| now > then) && phase(api, &owner, &id) == "awake",
        json!({ "slept": last, "woke": woke.body, "view": again }),
    );
    Ok(())
}
