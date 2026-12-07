//! Brain Ingest v1 end-to-end tests (FIN-1121): Chutes + Gardener over
//! `job.invoke`, per-target grants, batched `job.files.writeBatch`,
//! 121-item backfill without tripping the 120/hr trigger breaker,
//! duplicate/retry idempotency, mutable snapshot latest-only search indexing,
//! `pending_captures` / `ack_captures`, background `own_key` trigger runs,
//! and live revocation when ungranting, leaving a shared brain, or sharing the
//! chute.

use std::time::Duration;

use anyhow::{ensure, Result};
use fragment_core::npub;
use fragment_nip98::Keys;
use serde_json::{json, Value};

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

pub(super) fn run(s: &mut Suite, api: &Api, owner: &Keys) -> Result<()> {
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
    Ok(())
}
