//! Slack Channels Chute end-to-end tests (FIN-1126):
//!
//! Proves the full private (`members`) Slack Chute flow on workerd with fakes:
//! 1. Connect read-only Slack-shaped OAuth (`e2e-slack`) and lend it to a
//!    `slack-chute` template fragment as `SLACK_USER_TOKEN` through Vault
//!    (`PUT /api/vault/{name}`, FIN-1101).
//! 2. Grant the chute `ingest` on a Brain fragment (FIN-1121).
//! 3. Browse accessible channels (`list_channels`) and watch ONLY
//!    picked channels (`#acme-finite`, `#beta-finite`), leaving `#random-unpicked`
//!    unwatched.
//! 4. Run bounded `sync`: proves multi-page backfill checkpointing
//!    across ticks (`cursorTs` stays null until the sweep finishes), thread reply
//!    capture, user resolution, `customers/raw/slack/` file delivery, Brain FTS5
//!    searchability, and zero reads of unpicked channels.
//! 5. Revoke Brain `ingest` grant -> writes stop cleanly with surfaced error and
//!    no cursor advancement; re-grant recovers cleanly.
//! 6. Remove `SLACK_USER_TOKEN` Vault entry (`DELETE /api/vault/{name}`) -> Slack
//!    reads stop cleanly with surfaced error and no cursor advancement.
//! 7. Verify the browser UI renders cleanly at 1280px and 390px (light/dark) and
//!    no minted Pipes token appears anywhere in run outputs, state, or node logs.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{ensure, Context, Result};
use fragment_fakes::http::{Request, Response};
use fragment_nip98::Keys;
use serde_json::{json, Value};

use super::connections::{back, granting_at};
use super::jobs;
use crate::api::Api;
use crate::{Need, Suite, SLACK_SHAPED, SLACK_SHAPED_HOST};

const WAIT: Duration = Duration::from_secs(60);

const CH_ACME: &str = "C01ACMEFIN";
const CH_BETA: &str = "C02BETAFIN";
const CH_UNPICKED: &str = "C03RANDOM9";

#[derive(Default)]
struct FakeSlackWorld {
    acme_messages: Vec<Value>,
}

fn slack_ok(mut body: Value) -> Response {
    body["ok"] = json!(true);
    Response::json(200, &body)
}

fn slack_err(code: &str) -> Response {
    Response::json(200, &json!({ "ok": false, "error": code }))
}

fn compare_ts(a: &str, b: &str) -> std::cmp::Ordering {
    let split = |s: &str| {
        let mut it = s.splitn(2, '.');
        let sec = it.next().unwrap_or("0").parse::<u64>().unwrap_or(0);
        let frac = it.next().unwrap_or("");
        (sec, frac.to_string())
    };
    let (as_, af) = split(a);
    let (bs_, bf) = split(b);
    as_.cmp(&bs_).then_with(|| {
        let len = af.len().max(bf.len());
        let ap = format!("{af:0<len$}");
        let bp = format!("{bf:0<len$}");
        ap.cmp(&bp)
    })
}

fn install_slack_api(s: &Suite, world: Arc<Mutex<FakeSlackWorld>>) {
    let handler = Arc::new(move |req: &Request| -> Option<Response> {
        let method = req.path.strip_prefix("/api/")?;
        let auth = req.header("authorization").unwrap_or_default();
        if !auth.starts_with("Bearer ") || auth.contains("{{") || auth.len() < 12 {
            return Some(slack_err("invalid_auth"));
        }
        let param = |k: &str| req.query.get(k).cloned().unwrap_or_default();
        match method {
            "auth.test" => Some(slack_ok(json!({
                "team_id": "T0E2ESLACK",
                "team": "Finite Support",
                "url": "https://finite-support.slack.com/",
                "user_id": "U01OWNER",
                "user": "ada"
            }))),
            "users.conversations" => Some(slack_ok(json!({
                "channels": [
                    { "id": CH_ACME, "name": "acme-finite", "is_private": true, "is_archived": false, "num_members": 4, "purpose": { "value": "Acme customer support" } },
                    { "id": CH_BETA, "name": "beta-finite", "is_private": false, "is_archived": false, "num_members": 5, "purpose": { "value": "Beta customer support" } },
                    { "id": CH_UNPICKED, "name": "random-unpicked", "is_private": false, "is_archived": false, "num_members": 50, "purpose": { "value": "Noise channel" } }
                ],
                "response_metadata": { "next_cursor": "" }
            }))),
            "users.info" => match param("user").as_str() {
                "U01ALICE" => Some(slack_ok(json!({ "user": { "id": "U01ALICE", "profile": { "real_name": "Alice Rivera" } } }))),
                "U02BOB" => Some(slack_ok(json!({ "user": { "id": "U02BOB", "profile": { "real_name": "Bob Chen" } } }))),
                _ => Some(slack_err("user_not_found")),
            },
            "conversations.history" => {
                let channel = param("channel");
                let oldest = param("oldest");
                let cursor = param("cursor");
                let filter_oldest = |msgs: Vec<Value>| -> Vec<Value> {
                    if oldest.is_empty() {
                        msgs
                    } else {
                        msgs.into_iter()
                            .filter(|m| m["ts"].as_str().is_some_and(|t| compare_ts(t, &oldest).is_gt()))
                            .collect()
                    }
                };
                match channel.as_str() {
                    CH_ACME => {
                        let msgs = world.lock().expect("slack world").acme_messages.clone();
                        Some(slack_ok(json!({ "messages": filter_oldest(msgs), "has_more": false })))
                    }
                    CH_BETA => {
                        if cursor.is_empty() {
                            let page1 = filter_oldest(vec![json!({
                                "ts": "1796656000.000100",
                                "user": "U02BOB",
                                "text": "Beta billing webhook retry confirmed."
                            })]);
                            Some(slack_ok(json!({
                                "messages": page1,
                                "has_more": true,
                                "response_metadata": { "next_cursor": "beta_page_2" }
                            })))
                        } else if cursor == "beta_page_2" {
                            let page2 = filter_oldest(vec![json!({
                                "ts": "1796560000.000100",
                                "user": "U01ALICE",
                                "text": "Beta initial sandbox provisioned with token orbit_beta_p2."
                            })]);
                            Some(slack_ok(json!({ "messages": page2, "has_more": false })))
                        } else {
                            Some(slack_err("invalid_cursor"))
                        }
                    }
                    CH_UNPICKED => Some(slack_ok(json!({
                        "messages": [{ "ts": "1796655500.000100", "user": "U02BOB", "text": "SECRET_UNPICKED_CANARY should never be read" }],
                        "has_more": false
                    }))),
                    _ => Some(slack_err("channel_not_found")),
                }
            }
            "conversations.replies" => {
                let channel = param("channel");
                let ts = param("ts");
                if channel == CH_ACME && ts == "1796655000.000100" {
                    Some(slack_ok(json!({
                        "messages": [
                            { "ts": "1796655000.000100", "thread_ts": "1796655000.000100", "user": "U01ALICE", "text": "Acme SSO timeout on SAML metadata refresh." },
                            { "ts": "1796655120.000200", "thread_ts": "1796655000.000100", "user": "U02BOB", "text": "Confirmed root cause <@U01ALICE>: zephyr_saml_resolution_42 fixed the cert cache." }
                        ],
                        "has_more": false
                    })))
                } else {
                    Some(slack_err("thread_not_found"))
                }
            }
            _ => Some(slack_err("unknown_method")),
        }
    });
    s.upstream.set_host_handler(SLACK_SHAPED_HOST, Some(handler));
}

fn run_job(api: &Api, owner: &Keys, app: &str, op: &str, id: &str, input: Value) -> Result<Value> {
    let r = api.op(owner, app, op, id, input)?;
    ensure!(r.status == 200, "start {op} ({id}) on {app}: {r}");
    let run_id = r.body["result"]["run"].as_i64().context("job run id")?;
    Ok(jobs::settle(api, owner, app, run_id, &["succeeded", "held", "blocked"], WAIT))
}

pub fn slack_chute(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("slack-chute", &[Need::Fakes, Need::Node, Need::Levers]) {
        return Ok(());
    }
    let res = slack_chute_inner(s, api);
    s.upstream.set_host_handler(SLACK_SHAPED_HOST, None);
    res
}

fn slack_chute_inner(s: &mut Suite, api: &Api) -> Result<()> {
    let email = "slack-chute@e2e.test";
    let session = api.sign_in(email)?;
    let owner = Keys::generate();
    api.approve(&session, &owner)?;

    // Connect read-only Slack-shaped OAuth (`e2e-slack`, host `slack.test`).
    let (auth_url, cookie, _) = granting_at(api, &session, SLACK_SHAPED, "chute-ada", None, "read")?;
    let connected = back(api, &auth_url, Some(&session), Some(&cookie))?;
    ensure!(connected.status == 200, "connect {SLACK_SHAPED}: {connected}");

    // Seed fake Slack Web API world behind `slack.test/api/*`.
    let world = Arc::new(Mutex::new(FakeSlackWorld {
        acme_messages: vec![
            json!({
                "ts": "1796655000.000100",
                "thread_ts": "1796655000.000100",
                "reply_count": 1,
                "user": "U01ALICE",
                "text": "Acme SSO timeout on SAML metadata refresh."
            }),
            json!({
                "ts": "1796654000.000100",
                "user": "U02BOB",
                "text": "Acme onboarding call completed for Q4 rollout."
            }),
        ],
    }));
    install_slack_api(s, Arc::clone(&world));

    // 1. Create target Brain (private, with `customers` wiki) and Slack Chute (private `members`).
    let brain = s.named(api, &owner, "scbrain")?;
    let rb = api.signed(&owner, "POST", "/api/fragments", Some(&json!({ "name": brain, "template": "brain", "title": "Customer Support Brain" })))?;
    ensure!(rb.status == 200, "create brain: {rb}");
    ensure!(api.signed(&owner, "PUT", &format!("/api/f/{brain}/visibility"), Some(&json!({ "visibility": "members" })))?.status == 200);
    ensure!(api.signed(&owner, "POST", &format!("/api/f/{brain}/files"), Some(&json!({ "files": [{ "path": "customers/index.md", "text": "# Customers\n" }] })))?.status == 200);

    let chute = s.named(api, &owner, "scchute")?;
    let rc = api.signed(&owner, "POST", "/api/fragments", Some(&json!({ "name": chute, "template": "slack-chute" })))?;
    ensure!(rc.status == 200, "create slack-chute: {rc}");
    let manifest = api.signed(&owner, "GET", &format!("/api/f/{chute}/manifest"), None)?;
    let has_cron = manifest.body["triggers"]
        .as_array()
        .is_some_and(|t| t.iter().any(|x| x["cron"] == "*/15 * * * *" && x["run"] == "sync"));

    // Also verify `fragment init --template slack-chute` creates private (members) by default.
    let cli_home = s.dir("slack-chute-cli");
    let cfg_dir = cli_home.join(if cfg!(target_os = "macos") { "Library/Application Support" } else { ".config" }).join("fragment");
    std::fs::create_dir_all(&cfg_dir)?;
    std::fs::write(cfg_dir.join("config.json"), json!({ "secret_key": owner.secret_hex() }).to_string())?;
    let init_dir = s.dir("slack-chute-init");
    let init_label = s.name("sc-init");
    let init_out = std::process::Command::new(&s.cli)
        .args(["init", &init_label, "--template", "slack-chute", "--json"])
        .current_dir(&init_dir)
        .env("FRAGMENT_HOST", &api.base)
        .env("HOME", &cli_home)
        .env("XDG_CONFIG_HOME", cli_home.join(".config"))
        .output()?;
    let init_json: Value = serde_json::from_slice(&init_out.stdout).unwrap_or(Value::Null);
    let init_data = &init_json["data"];
    let init_name = init_data["status"]["name"].as_str().unwrap_or("");
    let init_st = if !init_name.is_empty() {
        api.signed(&owner, "GET", &format!("/api/f/{init_name}/status"), None)?.body
    } else {
        Value::Null
    };
    s.ok(
        "slack-chute create and `fragment init` default to private (members) with sync/list_channels jobs and 15m cron trigger",
        rc.body["visibility"] == "members"
            && init_out.status.success()
            && !init_name.is_empty()
            && init_data["shareLink"].is_null()
            && init_st["visibility"] == "members"
            && manifest.body["operations"]["sync"]["kind"] == "job"
            && manifest.body["operations"]["list_channels"]["kind"] == "job"
            && manifest.body["operations"]["sync"].get("ephemeral") != Some(&json!(true))
            && manifest.body["operations"]["list_channels"].get("ephemeral") != Some(&json!(true))
            && has_cron,
        json!({ "visibility": rc.body["visibility"], "initOk": init_out.status.success(), "initName": init_name, "initVisibility": init_st["visibility"], "initStderr": String::from_utf8_lossy(&init_out.stderr), "manifest": manifest.body }),
    );

    // 2. Lend `e2e-slack` as `SLACK_USER_TOKEN` through Vault + grant `ingest` on the Brain.
    let vault_name = "slack-chute-conn";
    let lent = api.signed(
        &owner,
        "PUT",
        &format!("/api/vault/{vault_name}"),
        Some(&json!({
            "connection": { "provider": SLACK_SHAPED },
            "apps": [{ "app": chute, "key": "SLACK_USER_TOKEN" }],
            "held": "none"
        })),
    )?;
    let granted = api.signed(&owner, "PUT", &format!("/api/f/{chute}/grants"), Some(&json!({ "target": brain, "op": "ingest" })))?;
    ensure!(lent.status == 200 && lent.body["connectionState"] == "active" && granted.status == 200, "lend/grant: {lent} | {granted}");

    let cfg = api.op(
        &owner,
        &chute,
        "configure",
        "cfg-1",
        json!({ "brain": brain, "wiki": "customers", "lookbackDays": 0, "apiBase": format!("https://{SLACK_SHAPED_HOST}") }),
    )?;
    ensure!(cfg.status == 200, "configure chute: {cfg}");

    // 3. Browse channels via `list_channels` and pick ONLY `#acme-finite` and `#beta-finite`.
    let listed = run_job(api, &owner, &chute, "list_channels", "lc-1", json!({ "query": "-finite", "attempt": "dir-1" }))?;
    let st_after_list = api.op(&owner, &chute, "status", "st-1", json!({}))?;
    s.ok(
        "list_channels fetches accessible Slack channels via lent token and updates picker directory",
        listed["status"] == "succeeded"
            && listed["output"]["channels"].as_array().is_some_and(|c| c.len() == 2)
            && st_after_list.body["result"]["directory"]["channels"].as_array().is_some_and(|c| c.len() == 3)
            && st_after_list.body["result"]["directory"]["attempt"] == "dir-1",
        json!({ "listed": listed, "dir": st_after_list.body["result"]["directory"] }),
    );

    ensure!(api.op(&owner, &chute, "watch_channel", "w-acme", json!({ "channelId": CH_ACME, "name": "acme-finite", "isPrivate": true }))?.status == 200);
    ensure!(api.op(&owner, &chute, "watch_channel", "w-beta", json!({ "channelId": CH_BETA, "name": "beta-finite", "isPrivate": false }))?.status == 200);

    // 4. Tick 1 (`maxPagesPerChannel: 1`): finishes `#acme-finite`, checkpoints `#beta-finite` mid-backfill!
    let seen_before = s.upstream.seen().len();
    let tick1 = run_job(api, &owner, &chute, "sync", "sync-1", json!({ "maxPagesPerChannel": 1, "attempt": "sync-a1" }))?;
    let st1 = api.op(&owner, &chute, "status", "st-2", json!({}))?.body["result"].clone();
    let acme1 = st1["channels"].as_array().and_then(|a| a.iter().find(|c| c["channelId"] == CH_ACME)).cloned().unwrap_or_default();
    let beta1 = st1["channels"].as_array().and_then(|a| a.iter().find(|c| c["channelId"] == CH_BETA)).cloned().unwrap_or_default();
    s.ok(
        "sync tick 1 delivers #acme-finite (thread + message) and checkpoints #beta-finite page 1 without prematurely advancing cursor",
        tick1["status"] == "succeeded"
            && tick1["output"]["created"] == 3
            && tick1["output"]["backfilling"] == true
            && acme1["cursorTs"] == "1796655000.000100"
            && acme1["backfilling"] == false
            && beta1["cursorTs"].is_null()
            && beta1["backfilling"] == true
            && beta1["sweepCursorPresent"] == true,
        json!({ "tick1": tick1, "acme": acme1, "beta": beta1 }),
    );

    // Tick 2: resumes `#beta-finite` page 2, finishes backfill, advances `#beta-finite` cursor!
    let tick2 = run_job(api, &owner, &chute, "sync", "sync-2", json!({ "maxPagesPerChannel": 1, "attempt": "sync-a2" }))?;
    let st2 = api.op(&owner, &chute, "status", "st-3", json!({}))?.body["result"].clone();
    let beta2 = st2["channels"].as_array().and_then(|a| a.iter().find(|c| c["channelId"] == CH_BETA)).cloned().unwrap_or_default();
    s.ok(
        "sync tick 2 resumes #beta-finite from checkpoint, finishes backfill, and advances cursor to sweep high-water mark",
        tick2["status"] == "succeeded"
            && tick2["output"]["created"] == 1
            && tick2["output"]["backfilling"] == false
            && beta2["cursorTs"] == "1796656000.000100"
            && beta2["backfilling"] == false,
        json!({ "tick2": tick2, "beta": beta2 }),
    );

    // Verify files landed under `customers/raw/slack/`, became searchable, and unpicked channel was NEVER touched.
    let brain_files = api.signed(&owner, "GET", &format!("/api/f/{brain}/files"), None)?;
    let slack_paths: Vec<String> = brain_files.body["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| f["path"].as_str())
        .filter(|p| p.starts_with("customers/raw/slack/"))
        .map(str::to_string)
        .collect();
    let searchable = s.eventually(WAIT, || {
        let q1 = api.op(&owner, &brain, "search", "q-thread", json!({ "q": "zephyr_saml_resolution_42", "wiki": "customers" })).ok();
        let q2 = api.op(&owner, &brain, "search", "q-beta", json!({ "q": "orbit_beta_p2", "wiki": "customers" })).ok();
        q1.is_some_and(|r| {
            r.body["result"]["results"]
                .as_array()
                .is_some_and(|h| h.iter().any(|x| x["path"].as_str().is_some_and(|p| p.contains("thread-c01acmefin")) && x["snippet"].as_str().is_some_and(|sn| sn.contains("zephyr_saml_resolution_42"))))
        }) && q2.is_some_and(|r| {
            r.body["result"]["results"]
                .as_array()
                .is_some_and(|h| h.iter().any(|x| x["path"].as_str().is_some_and(|p| p.contains("c02betafin")) && x["snippet"].as_str().is_some_and(|sn| sn.contains("orbit_beta_p2"))))
        })
    });
    let pending_caps = api.op(&owner, &brain, "pending_captures", "pc-slack", json!({ "wiki": "customers", "source": "slack", "limit": 50 }))?;
    let unpicked_captured = slack_paths.iter().any(|p| p.contains("c03random9"))
        || pending_caps.text.contains(CH_UNPICKED)
        || pending_caps.text.contains("SECRET_UNPICKED_CANARY");
    let upstream_seen = s.upstream.seen();
    let unpicked_fetched = upstream_seen[seen_before..].iter().any(|req| req.to_string().contains(CH_UNPICKED));
    s.ok(
        "picked channels land under customers/raw/slack/ and become searchable; unpicked channel is never fetched or ingested",
        slack_paths.len() == 4 && searchable && !unpicked_fetched && !unpicked_captured,
        json!({ "paths": slack_paths, "searchable": searchable, "unpickedFetched": unpicked_fetched, "unpickedCaptured": unpicked_captured }),
    );

    // 5. Revoking Brain `ingest` grant stops writes cleanly without advancing cursor; re-granting recovers!
    world.lock().expect("slack world").acme_messages.insert(
        0,
        json!({ "ts": "1796659000.000100", "user": "U01ALICE", "text": "Followup prism_delta_99 after grant test." }),
    );
    let ungranted = api.signed(&owner, "DELETE", &format!("/api/f/{chute}/grants/{brain}/ingest"), None)?;
    ensure!(ungranted.status == 200, "revoke grant: {ungranted}");
    let blocked_grant = run_job(api, &owner, &chute, "sync", "sync-nogrant", json!({ "channelId": CH_ACME }))?;
    let st_nogrant = api.op(&owner, &chute, "status", "st-nogrant", json!({}))?.body["result"].clone();
    let acme_nogrant = st_nogrant["channels"].as_array().and_then(|a| a.iter().find(|c| c["channelId"] == CH_ACME)).cloned().unwrap_or_default();
    let regranted = api.signed(&owner, "PUT", &format!("/api/f/{chute}/grants"), Some(&json!({ "target": brain, "op": "ingest" })))?;
    ensure!(regranted.status == 200, "regrant: {regranted}");
    let recovered = run_job(api, &owner, &chute, "sync", "sync-regrant", json!({ "channelId": CH_ACME }))?;
    let st_regrant = api.op(&owner, &chute, "status", "st-regrant", json!({}))?.body["result"].clone();
    let acme_regrant = st_regrant["channels"].as_array().and_then(|a| a.iter().find(|c| c["channelId"] == CH_ACME)).cloned().unwrap_or_default();
    let prism_found = s.eventually(WAIT, || {
        api.op(&owner, &brain, "search", "q-prism", json!({ "q": "prism_delta_99", "wiki": "customers" }))
            .is_ok_and(|r| r.body["result"]["results"].as_array().is_some_and(|h| !h.is_empty()))
    });
    s.ok(
        "revoking Brain ingest grant stops writes cleanly without advancing cursor; re-granting recovers and delivers the held message",
        blocked_grant["status"] == "held"
            && acme_nogrant["cursorTs"] == "1796655000.000100"
            && acme_nogrant["lastError"].as_str().is_some_and(|e| e.contains("fragment grant add"))
            && recovered["status"] == "succeeded"
            && recovered["output"]["created"] == 1
            && acme_regrant["cursorTs"] == "1796659000.000100"
            && prism_found,
        json!({ "blocked": blocked_grant, "acmeNoGrant": acme_nogrant, "recovered": recovered, "acmeRegrant": acme_regrant, "prismFound": prism_found }),
    );

    // 6. Removing the `SLACK_USER_TOKEN` Vault entry stops Slack fetches cleanly without advancing cursor.
    world.lock().expect("slack world").acme_messages.insert(
        0,
        json!({ "ts": "1796660000.000100", "user": "U02BOB", "text": "Should not read lend_canary_77." }),
    );
    let unlent = api.signed(&owner, "DELETE", &format!("/api/vault/{vault_name}"), None)?;
    ensure!(unlent.status == 200 && unlent.body["removed"] == true, "revoke lend: {unlent}");
    let blocked_lend = run_job(api, &owner, &chute, "sync", "sync-nolend", json!({ "channelId": CH_ACME }))?;
    let st_nolend = api.op(&owner, &chute, "status", "st-nolend", json!({}))?.body["result"].clone();
    let acme_nolend = st_nolend["channels"].as_array().and_then(|a| a.iter().find(|c| c["channelId"] == CH_ACME)).cloned().unwrap_or_default();
    s.ok(
        "removing SLACK_USER_TOKEN Vault entry stops reads cleanly with surfaced error and unchanged cursor",
        blocked_lend["status"] == "held"
            && acme_nolend["cursorTs"] == "1796659000.000100"
            && st_nolend["sync"]["lastSyncError"].as_str().is_some_and(|e| e.contains("SLACK_USER_TOKEN")),
        json!({ "blocked": blocked_lend, "status": st_nolend["sync"] }),
    );

    // 7. Real browser check of the Slack Chute UI (1280 & 390, light & dark).
    if let Some(mut b) = s.browser()? {
        let wait = Duration::from_secs(30);
        b.set_cookie(&format!("{}/", api.base), "fragment_session", &session)?;
        let tab = b.open(&api.site_url(&chute, "__signin?return=/"))?;
        b.viewport(&tab, 1280, 960, false)?;
        let rendered = b.until(&tab, "document.querySelector('#watched-count')?.textContent === '2' && document.querySelector('#stat-workspace')?.textContent.includes('Finite Support')", wait);
        let _ = b.eval(&tab, "new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))");
        let layout_desktop = b.eval(&tab, "({ fits: document.documentElement.scrollWidth <= window.innerWidth, brain: document.getElementById('cfg-brain')?.value, wiki: document.getElementById('cfg-wiki')?.value, total: document.getElementById('stat-total')?.textContent })")?;
        if let Ok(dir) = std::env::var("FRAGMENT_FIN1126_SHOTS") {
            let dir = std::path::PathBuf::from(dir);
            std::fs::create_dir_all(&dir)?;
            for (name, w, h, mobile, scheme) in [
                ("slack-chute-1280-light.png", 1280, 960, false, "light"),
                ("slack-chute-1280-dark.png", 1280, 960, false, "dark"),
                ("slack-chute-390-light.png", 390, 844, true, "light"),
                ("slack-chute-390-dark.png", 390, 844, true, "dark"),
            ] {
                b.viewport(&tab, w, h, mobile)?;
                b.color_scheme(&tab, scheme)?;
                let _ = b.eval(&tab, "new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))");
                b.screenshot(&tab, &dir.join(name))?;
            }
        }
        b.viewport(&tab, 390, 844, true)?;
        let _ = b.eval(&tab, "new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))");
        let fits_phone = b.eval(&tab, "document.documentElement.scrollWidth <= window.innerWidth")?;
        b.close(tab)?;
        s.ok(
            "Slack Chute browser UI renders watched channels, destination, status, and fits 1280px and 390px viewports",
            rendered
                && layout_desktop["fits"] == true
                && layout_desktop["brain"] == brain
                && layout_desktop["wiki"] == "customers"
                && fits_phone == true,
            json!({ "rendered": rendered, "desktop": layout_desktop, "fitsPhone": fits_phone }),
        );
    }

    // 8. Token hygiene: no minted Pipes token ever leaks into chute status or node logs.
    let tokens = s.workos.tokens(SLACK_SHAPED);
    let logs = super::vault::logs(s);
    let status_text = st_nolend.to_string();
    s.ok(
        "no minted Slack connection token appears in chute status or node logs",
        !tokens.is_empty() && tokens.iter().all(|t| !status_text.contains(t) && !logs.contains(t)),
        format!("{} token(s) verified", tokens.len()),
    );

    Ok(())
}
