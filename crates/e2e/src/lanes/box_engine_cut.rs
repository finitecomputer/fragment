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
//! (celld's `container_wait_broke`, then `container_wait_resumed`, each of
//! its own object) and held still. A cut that found no wait on the wire
//! (its start answered, its intercepts still being sent) is made again. It
//! then sleeps and wakes on a new start. Before, celld read the cut as its run's end, its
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
/// How long after a cut its wait may take to be held again: the engine is
/// asked each second whether its container still runs.
const RESUMED: Duration = Duration::from_secs(60);
/// How long after that the computer is watched for a start that should not
/// come: a run read as ended is started again within seconds.
const SETTLED: Duration = Duration::from_secs(15);
/// How long its wait is then watched for breaking again (held again each
/// second if it did), and its view asked for.
const STILL: Duration = Duration::from_secs(5);
/// How long after a cut the node may take to say its wait broke, or the
/// computer to show its run ended.
const BROKE: Duration = Duration::from_secs(10);
/// Cuts at most: one that found no wait on the wire (its start answered
/// but its intercepts still being sent) is made again.
const CUTS_MAX: usize = 3;

const CHECKS: [&str; 2] = [
    "an awake computer's engine socket cut (the placer restarted) and back: the same container runs, started when it was, its wait held again and still, its computer awake on the same start, never told it won't wake",
    "it then sleeps, and wakes again on a new start",
];

/// How many of the node's log lines say `event` of object `scope`.
fn events(s: &Suite, scope: &str, event: &str) -> usize {
    super::vault::logs(s).lines().filter(|l| l.contains(event) && l.contains(scope)).count()
}

/// The objects the node's logs name, each a scope (`Computer:` and its 64
/// hex digits), and its container's name there.
fn named_scopes(s: &Suite) -> Vec<(String, String)> {
    let logs = super::vault::logs(s);
    let mut scopes: Vec<String> = logs
        .match_indices("Computer:")
        .filter_map(|(at, _)| logs.get(at..at + "Computer:".len() + 64))
        .filter(|scope| scope["Computer:".len()..].bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_string)
        .collect();
    scopes.sort();
    scopes.dedup();
    scopes.into_iter().filter_map(|scope| Some((s.engine_container_name(&scope).ok()?, scope))).collect()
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
    let life = before["generation"].clone();
    // each of those containers' object, by its name: whose waits the node
    // logs (`container_wait_broke`, `container_wait_resumed`)
    let named = named_scopes(s);
    let mine: Vec<String> = ours.iter().filter_map(|c| named.iter().find(|(name, _)| c["name"] == name.as_str()).map(|(_, scope)| scope.clone())).collect();
    anyhow::ensure!(mine.len() == ours.len(), "each container's object in the node's logs: {ours:?} {mine:?}");
    let count = |s: &Suite, event: &str| mine.iter().map(|scope| events(s, scope, event)).collect::<Vec<_>>();
    let grew = |now: &[usize], then: &[usize]| now.iter().zip(then).all(|(n, t)| n > t);
    let (broke_before, held) = (count(s, "container_wait_broke"), count(s, "container_wait_resumed"));

    // cut, and again while no wait was on the wire to cut: nothing broke,
    // and the computer runs on the same start (an old celld ends its run)
    let mut cuts = 0;
    loop {
        cuts += 1;
        let ran = std::process::Command::new("sh").arg("-c").arg(&cut).status()?;
        anyhow::ensure!(ran.success(), "{CUT} ({cut}): {ran}");
        let felt = s.eventually(BROKE, || {
            let v = view();
            grew(&count(s, "container_wait_broke"), &broke_before) || (v["phase"].is_string() && (v["generation"] != life || v["phase"] != "awake"))
        });
        if felt || cuts == CUTS_MAX {
            break;
        }
    }
    s.eventually(RESUMED, || grew(&count(s, "container_wait_resumed"), &held));
    // watched on: a run read as ended is started again within seconds, and
    // a wait that keeps breaking is held again each second
    std::thread::sleep(SETTLED);
    let settled = count(s, "container_wait_resumed");
    std::thread::sleep(STILL);
    let resumed = count(s, "container_wait_resumed");
    let mut after = Value::Null;
    s.eventually(STILL, || {
        after = view();
        after["phase"].is_string()
    });
    let now = s.engine_containers().unwrap_or_default();
    let same = ours.iter().all(|c| now.iter().any(|n| n["name"] == c["name"] && n["state"] == "running" && n["startedAtMs"].is_number() && n["startedAtMs"] == c["startedAtMs"]));
    s.ok(
        CHECKS[0],
        same && grew(&count(s, "container_wait_broke"), &broke_before) && grew(&resumed, &held) && resumed == settled && after["phase"] == "awake" && after["generation"] == life && notice(&after, "wont_wake").is_null(),
        json!({ "before": before, "after": after, "containers": { "before": ours, "after": now }, "cuts": cuts, "broke": { "before": broke_before, "after": count(s, "container_wait_broke") }, "resumed": { "before": held, "settled": settled, "after": resumed } }),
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
