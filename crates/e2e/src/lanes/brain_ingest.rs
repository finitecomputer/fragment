//! Brain Ingest v1 end-to-end tests (FIN-1121): Chutes + Gardener over
//! `job.invoke`, per-target grants, batched `job.files.writeBatch`,
//! 121-item backfill without tripping the 120/hr trigger breaker,
//! duplicate/retry idempotency, mutable snapshot latest-only search indexing,
//! `pending_captures` / `ack_captures`, background `own_key` trigger runs,
//! and live revocation when ungranting, leaving a shared brain, or sharing the
//! chute.

use std::path::Path;
use std::time::Duration;

use anyhow::{ensure, Result};
use fragment_core::npub;
use fragment_nip98::Keys;
use serde_json::{json, Value};

use super::super::computers::cron_now;
use super::jobs;
use crate::api::{url_enc, Api};
use crate::Suite;

const WAIT: Duration = Duration::from_secs(60);

const CHUTE_APP: &str = r#"import { DurableObject } from "cloudflare:workers";

export class App extends DurableObject {
  enqueue({ brain, items }, call) {
    call.publish("queue", { brain, items }, "batch");
    return { queued: items.length };
  }

  async push({ brain, items }, job) {
    return await job.invoke(brain, "ingest", { items }, { wait: true });
  }

  async on_queue({ record }, job) {
    const { brain, items } = record.body;
    return await job.invoke(brain, "ingest", { items }, { wait: true });
  }
}
"#;

const CHUTE_JSON: &str = r#"{
  "operations": {
    "enqueue": { "kind": "mutation", "role": "editor" },
    "push": { "kind": "job", "role": "editor" },
    "on_queue": { "kind": "job", "role": "editor" }
  },
  "channels": {
    "queue": { "read": "viewer" }
  },
  "triggers": [
    { "channel": "queue", "run": "on_queue" }
  ]
}
"#;

fn make_brain(s: &mut Suite, api: &Api, owner: &Keys, label_prefix: &str, wiki: &str) -> Result<String> {
    let name = s.named(api, owner, label_prefix)?;
    let r = api.signed(owner, "POST", "/api/fragments", Some(&json!({ "name": name, "template": "brain", "title": "Ingest Brain" })))?;
    ensure!(r.status == 200, "create brain {name}: {r}");
    let vis = api.signed(owner, "PUT", &format!("/api/f/{name}/visibility"), Some(&json!({ "visibility": "members" })))?;
    ensure!(vis.status == 200, "brain {name} members only: {vis}");
    let seed = api.signed(
        owner,
        "POST",
        &format!("/api/f/{name}/files"),
        Some(&json!({ "files": [{ "path": format!("{wiki}/index.md"), "text": format!("# {wiki}\n") }] })),
    )?;
    ensure!(seed.status == 200, "seed wiki {wiki} on {name}: {seed}");
    Ok(name)
}

fn make_chute(s: &mut Suite, api: &Api, owner: &Keys, label_prefix: &str) -> Result<String> {
    let name = s.named(api, owner, label_prefix)?;
    let _c = s.create(api, owner, &name)?;
    let vis = api.signed(owner, "PUT", &format!("/api/f/{name}/visibility"), Some(&json!({ "visibility": "members" })))?;
    ensure!(vis.status == 200, "chute {name} members only: {vis}");
    let wrote = api.signed(
        owner,
        "POST",
        &format!("/api/f/{name}/files"),
        Some(&json!({ "files": [{ "path": "app.mjs", "text": CHUTE_APP }, { "path": "fragment.json", "text": CHUTE_JSON }] })),
    )?;
    ensure!(wrote.status == 200, "write chute files: {wrote}");
    let dep = api.signed(owner, "POST", &format!("/api/f/{name}/deploy"), Some(&json!({})))?;
    ensure!(dep.status == 200, "deploy chute {name}: {dep}");
    Ok(name)
}

fn run_push(api: &Api, owner: &Keys, chute: &str, id: &str, brain: &str, items: Value) -> Result<Value> {
    let r = api.op(owner, chute, "push", id, json!({ "brain": brain, "items": items }))?;
    ensure!(r.status == 200, "start chute push {id}: {r}");
    let run_id = r.body["result"]["run"].as_i64().unwrap_or(0);
    Ok(jobs::settle(api, owner, chute, run_id, &["succeeded", "held", "blocked"], WAIT))
}

fn run_via_trigger(s: &Suite, api: &Api, owner: &Keys, chute: &str, id: &str, brain: &str, items: Value) -> Result<Value> {
    let before: Vec<i64> = jobs::runs(api, owner, chute, "&op=on_queue").iter().filter_map(|r| r["id"].as_i64()).collect();
    let enq = api.op(owner, chute, "enqueue", id, json!({ "brain": brain, "items": items }))?;
    ensure!(enq.status == 200, "enqueue chute trigger {id}: {enq}");
    let mut found_id = None;
    let found = s.eventually(WAIT, || {
        for r in jobs::runs(api, owner, chute, "&op=on_queue") {
            if let Some(rid) = r["id"].as_i64() {
                if !before.contains(&rid) {
                    found_id = Some(rid);
                    return true;
                }
            }
        }
        false
    });
    ensure!(found, "triggered on_queue run did not appear for {id}");
    Ok(jobs::settle(api, owner, chute, found_id.unwrap(), &["succeeded", "held", "blocked"], WAIT))
}

pub(super) fn run(s: &mut Suite, api: &Api, owner: &Keys, home: &Path) -> Result<()> {
    let teammate = api.person()?;
    let owner_id = api.identity(owner)?;
    let teammate_id = api.identity(&teammate)?;

    let solo_brain = make_brain(s, api, owner, "ingest-solo", "eng")?;
    let team_brain = make_brain(s, api, &teammate, "ingest-team", "team")?;
    ensure!(api.share(&team_brain, &owner_id, "editor")?.status == 200, "add owner as editor on team_brain");
    let chute = make_chute(s, api, owner, "chute")?;

    // 1. Ungranted chute is refused immediately.
    let ungranted = run_push(
        api,
        owner,
        &chute,
        "ungranted-1",
        &solo_brain,
        json!([{ "source": "linear", "externalId": "FIN-0", "wiki": "eng", "title": "Blocked", "occurredAt": "2026-12-07", "markdown": "should not land" }]),
    )?;
    s.ok(
        "ungranted chute cannot invoke brain ingest",
        ungranted["status"] == "held" && ungranted["error"].as_str().is_some_and(|e| e.contains("not granted")),
        &ungranted,
    );

    // Agents cannot add cross-fragment grants; only the owner in person may.
    let (agent, _) = api.own_agent(owner)?;
    let agent_grant = api.signed(
        &agent,
        "PUT",
        &format!("/api/f/{chute}/grants?for={owner_id}"),
        Some(&json!({ "target": solo_brain, "op": "ingest" })),
    )?;
    s.ok("an agent cannot grant cross-fragment invoke access (owner in person only)", agent_grant.status == 403, &agent_grant);

    // Owner grants chute -> solo_brain/ingest.
    let granted = api.signed(owner, "PUT", &format!("/api/f/{chute}/grants"), Some(&json!({ "target": solo_brain, "op": "ingest" })))?;
    let listed = api.signed(owner, "GET", &format!("/api/f/{chute}/grants"), None)?;
    s.ok(
        "owner in person grants chute -> brain ingest and lists it",
        granted.status == 200
            && listed.status == 200
            && listed.body["grants"].as_array().is_some_and(|g| g.len() == 1 && g[0]["target"] == solo_brain && g[0]["op"] == "ingest"),
        json!({ "granted": granted.body, "listed": listed.body }),
    );

    // 2. 121-item batched backfill (8 batches: 7x16 + 1x9) without tripping 120/hr breaker.
    // Batch 0 runs through the `on_queue` channel trigger (as `own_key`, proving background cron/trigger execution).
    let mut batch0_items = Vec::new();
    let mut batch0_paths = Vec::new();
    let mut batch0_commit = String::new();
    let mut total_created = 0u64;
    let mut all_ok = true;
    for b in 0..8usize {
        let count = if b < 7 { 16 } else { 9 };
        let items: Vec<Value> = (0..count)
            .map(|j| {
                let n = b * 16 + j;
                json!({
                    "source": "email",
                    "externalId": format!("msg-{n:03}"),
                    "wiki": "eng",
                    "title": format!("Backfill item {n}"),
                    "url": format!("https://mail.example/m/{n}"),
                    "occurredAt": "2026-12-07T08:00:00Z",
                    "markdown": format!("# Backfill {n}\n\nCaptured note number {n}."),
                    "origin": chute,
                })
            })
            .collect();
        if b == 0 {
            batch0_items = items.clone();
        }
        let run = if b == 0 {
            run_via_trigger(s, api, owner, &chute, "backfill-0", &solo_brain, Value::Array(items))?
        } else {
            run_push(api, owner, &chute, &format!("backfill-{b}"), &solo_brain, Value::Array(items))?
        };
        if run["status"] != "succeeded" || run["output"]["created"].as_u64() != Some(count as u64) || run["output"]["commit"].as_str().is_none() {
            all_ok = false;
            s.ok("121-item batched backfill succeeded across 8 batches (including background own_key trigger)", false, json!({ "batch": b, "run": run }));
            break;
        }
        total_created += run["output"]["created"].as_u64().unwrap_or(0);
        if b == 0 {
            batch0_commit = run["output"]["commit"].as_str().unwrap_or("").to_string();
            batch0_paths = run["output"]["items"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|x| x["path"].as_str().map(str::to_string))
                .collect();
        }
    }
    let brain_runs = api.signed(owner, "GET", &format!("/api/f/{solo_brain}/runs?op=changed&limit=200"), None)?;
    let paused = brain_runs.body["paused"].as_array().cloned().unwrap_or_default();
    let changed_count = brain_runs.body["runs"].as_array().map_or(0, Vec::len);
    let pending_after_backfill = api.op(owner, &solo_brain, "pending_captures", "pc-1", json!({ "limit": 200 }))?;
    if all_ok {
        s.ok(
            "121-item batched backfill lands in 8 commits (including background own_key trigger) without tripping the 120/hr breaker",
            total_created == 121
                && paused.is_empty()
                && changed_count <= 20
                && pending_after_backfill.status == 200
                && pending_after_backfill.body["result"]["pending"] == 121,
            json!({ "total_created": total_created, "changed_runs": changed_count, "paused": paused, "pending": pending_after_backfill.body["result"]["pending"] }),
        );
    }

    // 3. Duplicate/retry idempotency: re-sending batch 0 writes 0 commits and returns skipped_duplicate.
    let replay = run_push(api, owner, &chute, "backfill-0-retry", &solo_brain, Value::Array(batch0_items))?;
    let replay_paths: Vec<String> = replay["output"]["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x["path"].as_str().map(str::to_string))
        .collect();
    let replay_all_dup = replay["output"]["items"]
        .as_array()
        .is_some_and(|a| a.len() == 16 && a.iter().all(|x| x["status"] == "skipped_duplicate" && x["commit"] == batch0_commit));
    s.ok(
        "re-sending an already-captured batch is idempotent (skipped_duplicate, 0 new commits, original paths and commit)",
        replay["status"] == "succeeded"
            && replay["output"]["created"] == 0
            && replay["output"]["skipped_duplicate"] == 16
            && replay["output"]["commit"].is_null()
            && replay_paths == batch0_paths
            && replay_all_dup,
        &replay,
    );

    // 4. Mutable snapshot latest-only search indexing + raw/ immutability.
    let v1 = run_push(
        api,
        owner,
        &chute,
        "mut-v1",
        &solo_brain,
        json!([{
            "source": "linear",
            "externalId": "FIN-1121",
            "wiki": "eng",
            "title": "Brain Ingest Spec v1",
            "occurredAt": "2026-12-06T12:00:00Z",
            "markdown": "# Spec v1\n\nStale token quasar_v1_stale lives only in version one."
        }]),
    )?;
    let p1 = v1["output"]["items"][0]["path"].as_str().unwrap_or("").to_string();
    ensure!(v1["status"] == "succeeded" && !p1.is_empty(), "mutable v1 ingested: {v1}");
    let v1_searchable = s.eventually(WAIT, || {
        api.op(owner, &solo_brain, "search", "sq-v1", json!({ "q": "quasar_v1_stale" }))
            .is_ok_and(|r| r.body["result"]["results"].as_array().is_some_and(|h| h.iter().any(|x| x["path"] == p1)))
    });
    let v2 = run_push(
        api,
        owner,
        &chute,
        "mut-v2",
        &solo_brain,
        json!([{
            "source": "linear",
            "externalId": "FIN-1121",
            "wiki": "eng",
            "title": "Brain Ingest Spec v2",
            "occurredAt": "2026-12-07T12:00:00Z",
            "markdown": "# Spec v2\n\nFresh token nebula_v2_fresh replaces version one."
        }]),
    )?;
    let p2 = v2["output"]["items"][0]["path"].as_str().unwrap_or("").to_string();
    ensure!(v2["status"] == "succeeded" && !p2.is_empty(), "mutable v2 ingested: {v2}");
    let latest_only = s.eventually(WAIT, || {
        let st = api.op(owner, &solo_brain, "index_status", "st-mut", json!({})).ok();
        let settled = st.as_ref().is_some_and(|r| {
            r.body["result"]["pending"] == 0
                && r.body["result"]["skipped"]
                    .as_array()
                    .is_some_and(|l| l.iter().any(|x| x["path"] == p1 && x["why"].as_str().is_some_and(|w| w.contains("superseded"))))
        });
        let q1 = api.op(owner, &solo_brain, "search", "sq-stale", json!({ "q": "quasar_v1_stale" })).ok();
        let q2 = api.op(owner, &solo_brain, "search", "sq-fresh", json!({ "q": "nebula_v2_fresh" })).ok();
        settled
            && q1.is_some_and(|r| r.body["result"]["results"].as_array().is_some_and(|h| h.iter().all(|x| x["path"] != p1)))
            && q2.is_some_and(|r| r.body["result"]["results"].as_array().is_some_and(|h| h.iter().any(|x| x["path"] == p2)))
    });
    let v1_still_in_git = api.signed(owner, "GET", &format!("/api/f/{solo_brain}/file?path={}", url_enc(&p1)), None)?;
    s.ok(
        "mutable updates write a new immutable snapshot, keep v1 in git raw/, and index only latest v2 in search",
        v1_searchable
            && p1 != p2
            && v2["output"]["items"][0]["superseded"] == p1
            && latest_only
            && v1_still_in_git.status == 200
            && v1_still_in_git.text.contains("quasar_v1_stale"),
        json!({ "p1": p1, "p2": p2, "v1_searchable": v1_searchable, "latest_only": latest_only, "v1_status": v1_still_in_git.status }),
    );

    // 5. Gardener pending_captures + ack_captures (including reverse state).
    let linear_pending = api.op(owner, &solo_brain, "pending_captures", "pc-lin", json!({ "wiki": "eng", "source": "linear" }))?;
    let ids: Vec<i64> = linear_pending.body["result"]["captures"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["id"].as_i64())
        .collect();
    let acked = api.op(owner, &solo_brain, "ack_captures", "ack-1", json!({ "ids": ids }))?;
    let after_ack = api.op(owner, &solo_brain, "pending_captures", "pc-lin-after", json!({ "wiki": "eng", "source": "linear" }))?;
    let unacked = api.op(owner, &solo_brain, "ack_captures", "ack-rev", json!({ "ids": [ids[1]], "synthesized": false }))?;
    s.ok(
        "Gardener pending_captures and ack_captures track synthesis and support un-acking",
        ids.len() == 2
            && acked.body["result"]["updated"] == 2
            && after_ack.body["result"]["pending"] == 0
            && unacked.body["result"]["updated"] == 1,
        json!({ "ids": ids, "acked": acked.body, "after_ack": after_ack.body, "unacked": unacked.body }),
    );

    // 6. Shared team brain + live revocation (leaving shared brain, revoking grant, sharing chute).
    let team_grant = api.signed(owner, "PUT", &format!("/api/f/{chute}/grants"), Some(&json!({ "target": team_brain, "op": "ingest" })))?;
    ensure!(team_grant.status == 200, "grant chute -> team_brain/ingest: {team_grant}");
    let team_ok = run_via_trigger(
        s,
        api,
        owner,
        &chute,
        "team-1",
        &team_brain,
        json!([{ "source": "slack", "externalId": "C1:1", "wiki": "team", "title": "Team Note", "occurredAt": "2026-12-07", "markdown": "shared team capture" }]),
    )?;
    // Teammate removes owner from shared team brain: next chute invoke must fail immediately!
    let removed = api.signed(&teammate, "DELETE", &format!("/api/f/{team_brain}/members/{owner_id}"), None)?;
    ensure!(removed.status == 200, "remove owner from team_brain: {removed}");
    let team_after_leave = run_via_trigger(
        s,
        api,
        owner,
        &chute,
        "team-2",
        &team_brain,
        json!([{ "source": "slack", "externalId": "C1:2", "wiki": "team", "title": "After Leave", "occurredAt": "2026-12-07", "markdown": "should be refused" }]),
    )?;
    s.ok(
        "chute delivers into a shared team brain via background trigger, and stops immediately once its owner leaves the brain",
        team_ok["status"] == "succeeded"
            && team_ok["output"]["created"] == 1
            && team_after_leave["status"] == "held"
            && team_after_leave["error"].as_str().is_some_and(|e| e.contains(&team_brain)),
        json!({ "team_ok": team_ok, "team_after_leave": team_after_leave }),
    );

    // Revoking the grant stops solo_brain writes immediately.
    let revoked = api.signed(owner, "DELETE", &format!("/api/f/{chute}/grants/{solo_brain}/ingest"), None)?;
    let after_revoke = run_push(
        api,
        owner,
        &chute,
        "after-revoke",
        &solo_brain,
        json!([{ "source": "linear", "externalId": "FIN-9999", "wiki": "eng", "title": "Revoked", "occurredAt": "2026-12-07", "markdown": "should not land" }]),
    )?;
    s.ok(
        "revoking a grant stops cross-fragment invokes immediately",
        revoked.status == 200
            && after_revoke["status"] == "held"
            && after_revoke["error"].as_str().is_some_and(|e| e.contains("not granted")),
        json!({ "revoked": revoked.body, "after_revoke": after_revoke }),
    );

    // Re-grant solo_brain, then share the chute: sharing breaks `only_you` and stops invokes immediately.
    ensure!(api.signed(owner, "PUT", &format!("/api/f/{chute}/grants"), Some(&json!({ "target": solo_brain, "op": "ingest" })))?.status == 200, "re-grant");
    ensure!(api.share(&chute, &teammate_id, "viewer")?.status == 200, "share chute with teammate");
    let after_share = run_push(
        api,
        owner,
        &chute,
        "after-share",
        &solo_brain,
        json!([{ "source": "linear", "externalId": "FIN-9998", "wiki": "eng", "title": "Shared Chute", "occurredAt": "2026-12-07", "markdown": "should not land" }]),
    )?;
    s.ok(
        "sharing a chute breaks only_you and stops cross-fragment invokes immediately",
        after_share["status"] == "held" && after_share["error"].as_str().is_some_and(|e| e.contains("yours alone")),
        &after_share,
    );

    let _ = npub::display(&owner_id);
    run_gardening(s, api, owner, home, &teammate, &owner_id)?;
    Ok(())
}

fn make_agent_fragment(s: &mut Suite, api: &Api, owner: &Keys, label_prefix: &str) -> Result<String> {
    let name = s.named(api, owner, label_prefix)?;
    let r = api.signed(owner, "POST", "/api/fragments", Some(&json!({ "name": name, "template": "agent", "title": label_prefix })))?;
    ensure!(r.status == 200, "create agent fragment {name}: {r}");
    Ok(name)
}

fn make_chat_fragment(s: &mut Suite, api: &Api, owner: &Keys, label_prefix: &str) -> Result<String> {
    let name = s.named(api, owner, label_prefix)?;
    let r = api.signed(owner, "POST", "/api/fragments", Some(&json!({ "name": name, "template": "chat", "title": label_prefix })))?;
    ensure!(r.status == 200, "create chat fragment {name}: {r}");
    Ok(name)
}

fn events(api: &Api, keys: &Keys, fragment: &str) -> Vec<Value> {
    api.signed(keys, "GET", &format!("/api/f/{fragment}/events?tail=50"), None)
        .ok()
        .and_then(|r| r.body["events"].as_array().cloned())
        .unwrap_or_default()
}

/// Default Brain Gardening end-to-end tests:
/// - empty brain starts with Gardener off (no schedule, $0)
/// - CLI `fragment grant add <chute> <brain> ingest` auto-enables default daily quiet Gardener
/// - `pending == 0` skips firing cleanly (`schedule.skipped`, 0 agent wakeups)
/// - ingesting captures causes the next tick to fire and append a quiet routine to the Gardener's `tasks`
/// - `ack_captures` with `summary` updates `lastGardenedAt` / `lastSummary` and makes the next tick skip again
/// - changing cadence, setting `digestChat`, reassigning Gardener (old agent's schedule never collides), and `"Garden now"` (`POST .../fire`)
/// - `FIN-720` live membership safety: demoting or removing the Gardener's owner from a shared brain stops gardening immediately (even on `force: true`)
fn run_gardening(s: &mut Suite, api: &Api, owner: &Keys, home: &Path, teammate: &Keys, owner_id: &str) -> Result<()> {
    let brain = make_brain(s, api, owner, "garden-brain", "eng")?;
    let chute = make_chute(s, api, owner, "garden-chute")?;
    let agent1 = make_agent_fragment(s, api, owner, "gardener-a")?;
    let agent2 = make_agent_fragment(s, api, owner, "gardener-b")?;
    let digest_chat = make_chat_fragment(s, api, owner, "digest-chat")?;

    // 1. Empty brain starts with Gardener off and no active schedule.
    let initial = api.op(owner, &brain, "gardener_status", "gs-init", json!({ "brain": brain }))?;
    let initial_check = api.op(owner, &brain, "gardener_check", "gc-init", json!({ "agent": agent1 }))?;
    s.ok(
        "empty brain has Gardener off by default with no schedule and due=false",
        initial.status == 200
            && initial.body["result"]["cadence"] == "off"
            && initial.body["result"]["agent"].is_null()
            && initial.body["result"]["pending"] == 0
            && initial.body["result"]["schedule"].is_null()
            && initial_check.body["result"]["due"] == false,
        json!({ "status": initial.body, "check": initial_check.body }),
    );

    // 2. Granting the first chute via CLI (`fragment grant add`) auto-enables default daily quiet Gardener!
    let grant_out = s.cli(api, home, &["grant", "add", &chute, &brain, "ingest"]);
    let after_grant = api.op(owner, &brain, "gardener_status", "gs-auto", json!({ "brain": brain }))?;
    let auto_agent = after_grant.body["result"]["agent"].as_str().unwrap_or("").to_string();
    let auto_sid = after_grant.body["result"]["scheduleId"].as_i64().unwrap_or(0);
    let auto_scheds = if !auto_agent.is_empty() {
        api.signed(owner, "GET", &format!("/api/f/{auto_agent}/schedules"), None)?.body["schedules"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    } else {
        vec![]
    };
    let has_when = auto_scheds.iter().any(|sc| {
        sc["id"] == auto_sid
            && sc["when"]["fragment"] == brain
            && sc["when"]["op"] == "gardener_check"
            && sc["when"]["field"] == "due"
            && sc["record"]["kind"] == "routine"
            && sc["record"]["chat"].is_null()
    });
    s.ok(
        "granting a brain's first chute via CLI auto-enables default daily quiet Gardener with a pre-fire guard",
        grant_out.status.success()
            && after_grant.body["result"]["cadence"] == "daily"
            && after_grant.body["result"]["autoEnabled"] == true
            && after_grant.body["result"]["digestChat"].is_null()
            && auto_sid > 0
            && has_when,
        json!({
            "stdout": String::from_utf8_lossy(&grant_out.stdout),
            "stderr": String::from_utf8_lossy(&grant_out.stderr),
            "status": after_grant.body,
            "schedules": auto_scheds,
        }),
    );

    // Explicitly assign `agent1` as the designated Gardener (quiet, daily) so we control exact agent fragment.
    let set_a1 = s.cli_json(api, home, &["gardener", "set", &brain, "--cadence", "daily", "--agent", &agent1, "--quiet", "--json"])?;
    let sid1 = set_a1["scheduleId"].as_i64().unwrap_or(0);
    ensure!(sid1 > 0, "gardener set agent1 returned scheduleId: {set_a1}");

    // 3. With pending == 0, triggering a tick skips cleanly (ZERO records appended to agent1's tasks!).
    let tasks1 = || jobs::records(api, owner, &agent1, "tasks");
    let before_quiet = tasks1().len();
    let skipped_before = events(api, owner, &agent1).iter().filter(|e| e["kind"] == "schedule.skipped").count();
    cron_now(api, &agent1)?;
    let saw_skip = s.eventually(WAIT, || {
        events(api, owner, &agent1).iter().filter(|e| e["kind"] == "schedule.skipped").count() > skipped_before
    });
    s.ok(
        "Gardener schedule skips firing at $0 (zero agent wakeup) when pending == 0",
        saw_skip && tasks1().len() == before_quiet,
        json!({ "tasks_len": tasks1().len(), "before": before_quiet, "saw_skip": saw_skip }),
    );

    // 4. Ingesting captures causes the next tick to fire and wake the designated Gardener quietly!
    let ingested = run_push(
        api,
        owner,
        &chute,
        "garden-cap-1",
        &brain,
        json!([{
            "source": "email",
            "externalId": "g-1",
            "wiki": "eng",
            "title": "Design note",
            "occurredAt": "2026-12-07T09:00:00Z",
            "markdown": "# Design note\n\nDefault gardening skips quiet days."
        }]),
    )?;
    ensure!(ingested["status"] == "succeeded" && ingested["output"]["created"] == 1, "ingest capture: {ingested}");
    cron_now(api, &agent1)?;
    let woke = s.eventually(WAIT, || tasks1().len() == before_quiet + 1);
    let routine_rec = tasks1().last().cloned().unwrap_or_default();
    s.ok(
        "after ingest adds pending captures, the next tick wakes the designated Gardener with a quiet routine",
        woke
            && routine_rec["author"] == "platform"
            && routine_rec["asker"] == owner_id
            && routine_rec["body"]["kind"] == "routine"
            && routine_rec["body"]["chat"].is_null()
            && routine_rec["body"]["text"].as_str().is_some_and(|t| t.contains("[SILENT]") && t.contains(&brain)),
        &routine_rec,
    );

    // 5. ack_captures resets pending to 0, records lastGardenedAt & lastSummary, and makes the next tick skip again!
    let pend = api.op(owner, &brain, "pending_captures", "g-pend-1", json!({}))?;
    let cap_id = pend.body["result"]["captures"][0]["id"].as_i64().unwrap_or(0);
    let acked = api.op(owner, &brain, "ack_captures", "g-ack-1", json!({ "ids": [cap_id], "summary": "Synthesized Design note into eng/wiki" }))?;
    let st_after_ack = api.op(owner, &brain, "gardener_status", "gs-ack", json!({ "brain": brain }))?;
    let skipped_before2 = events(api, owner, &agent1).iter().filter(|e| e["kind"] == "schedule.skipped").count();
    cron_now(api, &agent1)?;
    let saw_skip2 = s.eventually(WAIT, || {
        events(api, owner, &agent1).iter().filter(|e| e["kind"] == "schedule.skipped").count() > skipped_before2
    });
    s.ok(
        "ack_captures updates lastGardenedAt/lastSummary and resets pending to 0 so the next tick skips again",
        acked.body["result"]["remaining"] == 0
            && st_after_ack.body["result"]["pending"] == 0
            && st_after_ack.body["result"]["lastGardenedAt"].as_i64().is_some()
            && st_after_ack.body["result"]["lastSummary"] == "Synthesized Design note into eng/wiki"
            && saw_skip2
            && tasks1().len() == before_quiet + 1,
        json!({ "status": st_after_ack.body, "tasks_len": tasks1().len(), "saw_skip2": saw_skip2 }),
    );

    // 6. Changing cadence, setting digestChat, reassigning Gardener (old agent never collides), and "Garden now"!
    // Also verify CLI rejects wrong-kind fragments for --agent and --digest-chat.
    let bad_agent = s.cli(api, home, &["gardener", "set", &brain, "--agent", &digest_chat]);
    let bad_chat = s.cli(api, home, &["gardener", "set", &brain, "--digest-chat", &agent1]);
    s.ok(
        "CLI gardener set rejects non-agent for --agent and non-chat for --digest-chat",
        !bad_agent.status.success() && !bad_chat.status.success(),
        json!({
            "bad_agent_err": String::from_utf8_lossy(&bad_agent.stderr),
            "bad_chat_err": String::from_utf8_lossy(&bad_chat.stderr),
        }),
    );

    // Keep a stray schedule on agent1 bound to the current revision before reassigning to agent2.
    let cur_rev = set_a1["revision"].as_u64().unwrap_or(1);
    let stray = api.signed(
        owner,
        "POST",
        &format!("/api/f/{agent1}/schedules"),
        Some(&json!({
            "cron": "0 8 * * *",
            "channel": "tasks",
            "record": { "kind": "routine", "text": "Stale agent1 gardener" },
            "when": { "fragment": brain, "op": "gardener_check", "input": { "agent": agent1, "revision": cur_rev }, "field": "due" }
        })),
    )?;
    ensure!(stray.status == 200, "add stray schedule on agent1: {stray}");
    let stray_sid = stray.body["schedule"]["id"].as_i64().unwrap_or(0);

    let set_a2 = s.cli_json(
        api,
        home,
        &["gardener", "set", &brain, "--cadence", "hourly", "--agent", &agent2, "--digest-chat", &digest_chat, "--json"],
    )?;
    let sid2 = set_a2["scheduleId"].as_i64().unwrap_or(0);
    ensure!(sid2 > 0, "gardener set agent2 returned scheduleId: {set_a2}");

    // "Garden now" with pending == 0 and force=false skips cleanly; with force=true fires immediately!
    let tasks2 = || jobs::records(api, owner, &agent2, "tasks");
    let before_a2 = tasks2().len();
    let run_skip = s.cli_json(api, home, &["gardener", "run", &brain, "--json"])?;
    let run_force = s.cli_json(api, home, &["gardener", "run", &brain, "--force", "--json"])?;
    let forced_rec = tasks2().last().cloned().unwrap_or_default();
    s.ok(
        "Garden now skips when pending == 0 (unless --force) and delivers digestChat routine immediately when forced",
        run_skip["fired"] == false
            && run_skip["skipped"] == true
            && run_force["fired"] == true
            && tasks2().len() == before_a2 + 1
            && forced_rec["body"]["chat"] == digest_chat
            && forced_rec["body"]["text"].as_str().is_some_and(|t| t.contains("concise digest")),
        json!({ "run_skip": run_skip, "run_force": run_force, "record": forced_rec }),
    );

    // Add a new capture: stray schedule on agent1 must NOT fire (non-designated!), while agent2 fires on Garden now (force=false)!
    let ingested2 = run_push(
        api,
        owner,
        &chute,
        "garden-cap-2",
        &brain,
        json!([{
            "source": "linear",
            "externalId": "FIN-2",
            "wiki": "eng",
            "title": "Follow-up",
            "occurredAt": "2026-12-07T10:00:00Z",
            "markdown": "# Follow-up\n\nReassignment prevents collisions."
        }]),
    )?;
    ensure!(ingested2["status"] == "succeeded", "ingest cap 2: {ingested2}");
    let a1_before_stray = tasks1().len();
    let a1_unfired_before = events(api, owner, &agent1).iter().filter(|e| e["kind"] == "schedule.unfired").count();
    cron_now(api, &agent1)?;
    let a1_refused = s.eventually(WAIT, || {
        events(api, owner, &agent1).iter().filter(|e| e["kind"] == "schedule.unfired").count() > a1_unfired_before
    });
    let run_now = s.cli_json(api, home, &["gardener", "run", &brain, "--json"])?;
    s.ok(
        "reassigning Gardener stops the old agent from colliding even with pending captures, while the new Gardener runs immediately",
        a1_refused && tasks1().len() == a1_before_stray && run_now["fired"] == true && tasks2().len() == before_a2 + 2,
        json!({ "a1_refused": a1_refused, "a1_tasks": tasks1().len(), "run_now": run_now, "a2_tasks": tasks2().len() }),
    );

    // A fire appends the record as its asker's, with their authority: another editor of the
    // agent, who did not ask for the schedule, may not fire it early, even on force: true.
    let teammate_id = api.identity(teammate)?;
    ensure!(api.share(&agent2, &teammate_id, "editor")?.status == 200, "add teammate as editor on agent2");
    let a2_before_teammate = tasks2().len();
    let teammate_fire = api.signed(teammate, "POST", &format!("/api/f/{agent2}/schedules/{sid2}/fire"), Some(&json!({ "force": true })))?;
    let a2_after_teammate = tasks2().len();
    ensure!(api.signed(owner, "DELETE", &format!("/api/f/{agent2}/members/{teammate_id}"), None)?.status == 200, "remove teammate from agent2");
    s.ok(
        "an editor who did not ask for a schedule cannot fire it early, even on force: true, and it appends nothing",
        teammate_fire.status == 403 && a2_after_teammate == a2_before_teammate,
        json!({ "status": teammate_fire.status, "body": teammate_fire.body, "before": a2_before_teammate, "after": a2_after_teammate }),
    );

    // Even if the brain is later reassigned back to agent1, the old-revision stray schedule NEVER revives (even on force: true)!
    let back_a1 = s.cli_json(api, home, &["gardener", "set", &brain, "--agent", &agent1, "--quiet", "--json"])?;
    ensure!(back_a1["scheduleId"].as_i64().is_some(), "reassign back to agent1: {back_a1}");
    let stale_fire = api.signed(owner, "POST", &format!("/api/f/{agent1}/schedules/{stray_sid}/fire"), Some(&json!({ "force": true })))?;
    s.ok(
        "stale schedule bound to an earlier revision is refused even on force: true after reassigning back to the same agent",
        stale_fire.status == 403,
        &stale_fire.body,
    );

    // 7. FIN-720 live membership safety on a shared team brain:
    // Teammate owns `shared_brain`, adds `owner` as editor, and `owner`'s `agent2` is designated Gardener.
    let shared_brain = make_brain(s, api, teammate, "garden-shared", "team")?;
    ensure!(api.share(&shared_brain, owner_id, "editor")?.status == 200, "add owner as editor on shared_brain");
    let shared_grant = api.signed(owner, "PUT", &format!("/api/f/{chute}/grants"), Some(&json!({ "target": shared_brain, "op": "ingest" })))?;
    ensure!(shared_grant.status == 200, "grant chute -> shared_brain/ingest: {shared_grant}");
    let shared_cap = run_push(
        api,
        owner,
        &chute,
        "shared-garden-1",
        &shared_brain,
        json!([{
            "source": "slack",
            "externalId": "S1:1",
            "wiki": "team",
            "title": "Shared item",
            "occurredAt": "2026-12-07T11:00:00Z",
            "markdown": "team capture"
        }]),
    )?;
    ensure!(shared_cap["status"] == "succeeded", "ingest into shared_brain: {shared_cap}");

    let shared_agent = make_agent_fragment(s, api, owner, "gardener-shared")?;
    let set_shared = s.cli_json(api, home, &["gardener", "set", &shared_brain, "--cadence", "daily", "--agent", &shared_agent, "--quiet", "--json"])?;
    let shared_sid = set_shared["scheduleId"].as_i64().unwrap_or(0);
    ensure!(shared_sid > 0, "set shared_brain gardener: {set_shared}");

    // While owner is editor, tick fires cleanly.
    let shared_tasks = || jobs::records(api, owner, &shared_agent, "tasks");
    let shared_before = shared_tasks().len();
    cron_now(api, &shared_agent)?;
    let shared_fired = s.eventually(WAIT, || shared_tasks().len() == shared_before + 1);
    ensure!(shared_fired, "shared brain gardener fired while owner was editor");

    // Teammate demotes owner to viewer: gardener_check requires editor, so tick MUST NOT fire, force fire MUST 403, and CLI status flags needsGardener!
    let demoted = api.signed(teammate, "PUT", &format!("/api/f/{shared_brain}/members/{owner_id}"), Some(&json!({ "role": "viewer" })))?;
    ensure!(demoted.status == 200, "demote owner to viewer: {demoted}");
    let unfired_before = events(api, owner, &shared_agent).iter().filter(|e| e["kind"] == "schedule.unfired").count();
    cron_now(api, &shared_agent)?;
    let saw_unfired_viewer = s.eventually(WAIT, || {
        events(api, owner, &shared_agent).iter().filter(|e| e["kind"] == "schedule.unfired").count() > unfired_before
    });
    let force_after_demote = api.signed(owner, "POST", &format!("/api/f/{shared_agent}/schedules/{shared_sid}/fire"), Some(&json!({ "force": true })))?;
    let status_demoted = s.cli_json(api, home, &["gardener", "status", &shared_brain, "--json"])?;

    // Teammate removes owner completely: still never fires (`schedule.unfired`).
    let removed = api.signed(teammate, "DELETE", &format!("/api/f/{shared_brain}/members/{owner_id}"), None)?;
    ensure!(removed.status == 200, "remove owner from shared_brain: {removed}");
    let unfired_before2 = events(api, owner, &shared_agent).iter().filter(|e| e["kind"] == "schedule.unfired").count();
    cron_now(api, &shared_agent)?;
    let saw_unfired_removed = s.eventually(WAIT, || {
        events(api, owner, &shared_agent).iter().filter(|e| e["kind"] == "schedule.unfired").count() > unfired_before2
    });
    s.ok(
        "FIN-720: demoting or removing the Gardener's owner from a shared brain stops gardening immediately (even on force fire) and flags needsGardener",
        shared_fired
            && saw_unfired_viewer
            && force_after_demote.status == 403
            && status_demoted["needsGardener"] == true
            && saw_unfired_removed
            && shared_tasks().len() == shared_before + 1,
        json!({
            "shared_fired": shared_fired,
            "saw_unfired_viewer": saw_unfired_viewer,
            "force_status": force_after_demote.status,
            "status_demoted": status_demoted,
            "saw_unfired_removed": saw_unfired_removed,
            "tasks_len": shared_tasks().len(),
        }),
    );
    Ok(())
}
