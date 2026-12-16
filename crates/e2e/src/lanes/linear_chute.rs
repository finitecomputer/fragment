//! Linear Board Chute end-to-end tests (FIN-1122):
//! - Creates a members-only `linear-chute` template fragment.
//! - Connects Linear with Read-only access (`access: "read"`) and lends it
//!   through Vault (`PUT /api/vault/{name}`) as `LINEAR_TOKEN` (FIN-1101).
//! - Grants the chute `ingest` on a Brain (FIN-1121).
//! - Runs read-only `discover` and `sync` jobs against fake Linear GraphQL
//!   (`api.linear.app` through `Upstream`), proving narrow team filtering,
//!   issue + comment + document capture into `<wiki>/raw/linear/`, mutable issue
//!   snapshot update with search eviction of the superseded snapshot, browser
//!   UI rendering, and immediate refusal without cursor advance when either the
//!   Brain grant or the Linear Vault lend is revoked.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{ensure, Context, Result};
use fragment_nip98::Keys;
use serde_json::{json, Value};

use super::jobs;
use super::site_cookie;
use crate::api::{url_enc, Api, Call};
use crate::Suite;

const WAIT: Duration = Duration::from_secs(60);

fn connect_linear_read_only(api: &Api, session: &str, account: &str) -> Result<()> {
    let auth = api.call(Call {
        method: "POST",
        url: format!("{}/api/connections/linear/authorize", api.base),
        cookie: Some(format!("fragment_session={session}")),
        body: Some(json!({ "access": "read" }).to_string().into_bytes()),
        content_type: Some("application/json"),
        extra: vec![
            ("x-fragment-shell", "1".into()),
            ("sec-fetch-site", "same-origin".into()),
            ("origin", api.base.clone()),
        ],
        ..Call::default()
    })?;
    ensure!(auth.status == 200, "authorize linear: {auth}");
    let cookie = auth
        .cookies()
        .into_iter()
        .find(|c| c.starts_with("fragment_connection="))
        .context("linear connection cookie")?;
    let mut to = reqwest::Url::parse(auth.body["url"].as_str().context("linear authorize URL")?)?;
    to.query_pairs_mut().append_pair("account", account);
    let consent = api.external(to.as_str())?;
    ensure!(consent.status == 302, "linear fake consent: {consent}");
    let done = api.call(Call {
        method: "GET",
        url: consent.header("location"),
        cookie: Some(format!("fragment_session={session}; {cookie}")),
        ..Call::default()
    })?;
    ensure!(done.status == 200, "linear finish callback: {done}");
    Ok(())
}

fn run_job(api: &Api, owner: &Keys, app: &str, op: &str, id: &str, input: Value) -> Result<Value> {
    let r = api.op(owner, app, op, id, input)?;
    ensure!(r.status == 200, "start {op} ({id}) on {app}: {r}");
    let run_id = r.body["result"]["run"].as_i64().unwrap_or(0);
    Ok(jobs::settle(api, owner, app, run_id, &["succeeded", "held", "blocked"], WAIT))
}

pub(super) fn run(s: &mut Suite, api: &Api) -> Result<()> {
    let email = "linear-chute@e2e.test";
    let session = api.sign_in(email)?;
    let owner = Keys::generate();
    api.approve(&session, &owner)?;

    // 1. Connect Linear with Read-only access (Linear's literal `read` scope only).
    connect_linear_read_only(api, &session, "ada-linear")?;
    let conns = api.call(Call {
        method: "GET",
        url: format!("{}/api/connections", api.base),
        cookie: Some(format!("fragment_session={session}")),
        extra: vec![
            ("x-fragment-shell", "1".into()),
            ("sec-fetch-site", "same-origin".into()),
            ("origin", api.base.clone()),
        ],
        ..Call::default()
    })?;
    let lin_row = conns.body["providers"]
        .as_array()
        .and_then(|arr| arr.iter().find(|p| p["provider"] == "linear"))
        .cloned()
        .unwrap_or(Value::Null);
    s.ok(
        "Linear connection connects with read-only access (granted=['read'], access='read')",
        conns.status == 200
            && lin_row["state"] == "connected"
            && lin_row["access"] == "read"
            && lin_row["granted"] == json!(["read"]),
        &lin_row,
    );

    // 2. Create target Brain with `support/` wiki and private `linear-chute`.
    let brain = s.named(api, &owner, "sup-brain")?;
    let made_brain = api.signed(&owner, "POST", "/api/fragments", Some(&json!({ "name": brain, "template": "brain", "visibility": "members", "title": "Support Brain" })))?;
    ensure!(made_brain.status == 200, "create brain {brain}: {made_brain}");
    let seed = api.signed(
        &owner,
        "POST",
        &format!("/api/f/{brain}/files"),
        Some(&json!({ "files": [{ "path": "support/index.md", "text": "# Support\n" }] })),
    )?;
    ensure!(seed.status == 200, "seed support wiki on {brain}: {seed}");

    let chute = s.named(api, &owner, "lin-chute")?;
    let made_chute = api.signed(&owner, "POST", "/api/fragments", Some(&json!({ "name": chute, "template": "linear-chute", "title": "Linear Support Chute" })))?;
    ensure!(made_chute.status == 200, "create linear-chute {chute}: {made_chute}");
    s.owned(&made_chute.body, &owner);

    // Also verify `fragment init --template linear-chute` creates private (members) by default.
    let cli_home = s.dir("lin-chute-cli");
    let cfg_dir = cli_home.join(if cfg!(target_os = "macos") { "Library/Application Support" } else { ".config" }).join("fragment");
    std::fs::create_dir_all(&cfg_dir)?;
    std::fs::write(cfg_dir.join("config.json"), json!({ "secret_key": owner.secret_hex() }).to_string())?;
    let init_dir = s.dir("lin-chute-init");
    let init_label = s.name("lin-init");
    let init_out = std::process::Command::new(&s.cli)
        .args(["init", &init_label, "--template", "linear-chute", "--json"])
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
        "both create and `fragment init` with --template linear-chute create members-only by default",
        made_chute.body["visibility"] == "members"
            && init_out.status.success()
            && !init_name.is_empty()
            && init_data["shareLink"].is_null()
            && init_st["visibility"] == "members",
        json!({ "create": made_chute.body["visibility"], "initOk": init_out.status.success(), "initName": init_name, "initVisibility": init_st["visibility"], "initStderr": String::from_utf8_lossy(&init_out.stderr) }),
    );

    // 3. Lend Linear (`LINEAR_TOKEN`) through Vault and grant Brain `ingest`.
    let vault_name = "linear-chute";
    let lent = api.signed(
        &owner,
        "PUT",
        &format!("/api/vault/{vault_name}"),
        Some(&json!({
            "connection": { "provider": "linear" },
            "apps": [{ "app": chute, "key": "LINEAR_TOKEN" }],
            "held": "none"
        })),
    )?;
    let vault_list = api.signed(&owner, "GET", "/api/vault", None)?;
    let vault_entry = vault_list.body["secrets"]
        .as_array()
        .and_then(|arr| arr.iter().find(|e| e["name"] == vault_name))
        .cloned()
        .unwrap_or(Value::Null);
    let granted = api.signed(&owner, "PUT", &format!("/api/f/{chute}/grants"), Some(&json!({ "target": brain, "op": "ingest" })))?;
    s.ok(
        "owner lends read-only Linear connection through Vault as LINEAR_TOKEN and grants Brain ingest to linear-chute",
        lent.status == 200
            && lent.body["connection"]["provider"] == "linear"
            && lent.body["connection"].get("account").is_none()
            && lent.body["connectionState"] == "active"
            && vault_list.status == 200
            && vault_entry["connection"]["provider"] == "linear"
            && vault_entry["connectionState"] == "active"
            && vault_entry["apps"] == json!([{ "app": chute, "key": "LINEAR_TOKEN" }])
            && granted.status == 200,
        json!({ "lent": lent.body, "vaultEntry": vault_entry, "granted": granted.body }),
    );

    // 4. Discover Linear teams & projects via read-only GraphQL query.
    let disc = run_job(api, &owner, &chute, "discover", "lc-disc-1", json!({}))?;
    let st_after_disc = api.op(&owner, &chute, "status", "lc-st-1", json!({}))?;
    s.ok(
        "discover reads Linear teams and projects via lent LINEAR_TOKEN and caches picker labels",
        disc["status"] == "succeeded"
            && disc["output"]["readOnly"] == true
            && disc["output"]["teams"].as_array().is_some_and(|t| t.iter().any(|x| x["key"] == "BIZ"))
            && st_after_disc.status == 200
            && st_after_disc.body["result"]["readOnly"] == true
            && st_after_disc.body["result"]["targets"]["organization"]["name"] == "Finite",
        json!({ "discover": disc, "status": st_after_disc.body }),
    );

    // 5. Configure narrow funnel for team `BIZ` (issues + project docs) -> support brain.
    let cfg = api.op(
        &owner,
        &chute,
        "configure",
        "lc-cfg-1",
        json!({
            "scopeType": "team",
            "scopeId": "team-biz",
            "scopeLabel": "BIZ · Finite Support",
            "includeIssues": true,
            "includeDocs": true,
            "brain": brain,
            "wiki": "support",
            "enabled": true
        }),
    )?;
    ensure!(cfg.status == 200, "configure linear-chute: {cfg}");

    // 6. Run initial sync -> captures BIZ-72, BIZ-73, and doc-biz-runbook (excluding OPS-1 and ops doc!).
    let sync1 = run_job(api, &owner, &chute, "sync", "lc-sync-1", json!({ "force": true }))?;
    let pending1 = api.op(&owner, &brain, "pending_captures", "lc-pc-1", json!({ "wiki": "support", "source": "linear" }))?;
    let captures1 = pending1.body["result"]["captures"].as_array().cloned().unwrap_or_default();
    let biz72_v1 = captures1.iter().find(|c| c["externalId"] == "BIZ-72").cloned().unwrap_or(Value::Null);
    let biz72_v1_path = biz72_v1["path"].as_str().unwrap_or("").to_string();
    let doc_cap = captures1.iter().find(|c| c["externalId"] == "doc:doc-biz-runbook").cloned().unwrap_or(Value::Null);
    let biz72_file = if !biz72_v1_path.is_empty() {
        api.signed(&owner, "GET", &format!("/api/f/{brain}/file?path={}", url_enc(&biz72_v1_path)), None)?
    } else {
        api.signed(&owner, "GET", &format!("/api/f/{brain}/file?path=missing"), None)?
    };
    let searchable_v1 = s.eventually(WAIT, || {
        let q_issue = api.op(&owner, &brain, "search", "lc-q-v1", json!({ "q": "amber_linear_v1_stale" })).ok();
        let q_doc = api.op(&owner, &brain, "search", "lc-q-doc", json!({ "q": "cobalt_runbook_doc" })).ok();
        let q_ops = api.op(&owner, &brain, "search", "lc-q-ops", json!({ "q": "ops_excluded_token" })).ok();
        q_issue.is_some_and(|r| r.body["result"]["results"].as_array().is_some_and(|h| h.iter().any(|x| x["path"] == biz72_v1_path)))
            && q_doc.is_some_and(|r| r.body["result"]["results"].as_array().is_some_and(|h| h.iter().any(|x| x["path"] == doc_cap["path"])))
            && q_ops.is_some_and(|r| {
                r.body["result"]["results"].as_array().is_some_and(|h| {
                    h.iter().all(|x| {
                        let p = x["path"].as_str().unwrap_or("");
                        let snippet = x["snippet"].as_str().unwrap_or("");
                        !p.contains("ops") && !snippet.contains("ops_excluded_token")
                    })
                })
            })
    });
    s.ok(
        "sync captures selected team issues (with comments) and project docs into <wiki>/raw/linear/ while excluding other teams",
        sync1["status"] == "succeeded"
            && sync1["output"]["created"] == 3
            && sync1["output"]["commit"].as_str().is_some()
            && captures1.len() == 3
            && captures1.iter().all(|c| c["path"].as_str().is_some_and(|p| p.starts_with("support/raw/linear/")))
            && captures1.iter().all(|c| c["externalId"] != "OPS-1" && c["externalId"] != "doc:doc-ops-secret")
            && biz72_file.status == 200
            && biz72_file.text.contains("amber_linear_v1_stale")
            && biz72_file.text.contains("Reproduced on Stripe receipt link.")
            && searchable_v1,
        json!({ "sync1": sync1, "captures": captures1, "searchable_v1": searchable_v1 }),
    );

    // 7. Mutable issue update -> newer snapshot written, old v1 stays immutable in git AND is evicted from search.
    s.linear.update_issue(
        "BIZ-72",
        "Resolved v2: token emerald_linear_v2_fresh confirms billing PDF fix.",
        Some("Verified by customer in production."),
        "2026-12-07T14:00:00.000Z",
    );
    let sync2 = run_job(api, &owner, &chute, "sync", "lc-sync-2", json!({ "force": true }))?;
    let pending2 = api.op(&owner, &brain, "pending_captures", "lc-pc-2", json!({ "wiki": "support", "source": "linear" }))?;
    let captures2 = pending2.body["result"]["captures"].as_array().cloned().unwrap_or_default();
    let biz72_v2 = captures2
        .iter()
        .find(|c| c["externalId"] == "BIZ-72" && c["latest"] == true)
        .cloned()
        .unwrap_or(Value::Null);
    let biz72_v2_path = biz72_v2["path"].as_str().unwrap_or("").to_string();
    let latest_only = s.eventually(WAIT, || {
        let st = api.op(&owner, &brain, "index_status", "lc-idx-2", json!({})).ok();
        let settled = st.as_ref().is_some_and(|r| r.body["result"]["pending"] == 0);
        let q_old = api.op(&owner, &brain, "search", "lc-q-old", json!({ "q": "amber_linear_v1_stale" })).ok();
        let q_new = api.op(&owner, &brain, "search", "lc-q-new", json!({ "q": "emerald_linear_v2_fresh" })).ok();
        settled
            && q_old.is_some_and(|r| r.body["result"]["results"].as_array().is_some_and(|h| h.iter().all(|x| x["path"] != biz72_v1_path)))
            && q_new.is_some_and(|r| r.body["result"]["results"].as_array().is_some_and(|h| h.iter().any(|x| x["path"] == biz72_v2_path)))
    });
    let v1_still_in_git = api.signed(&owner, "GET", &format!("/api/f/{brain}/file?path={}", url_enc(&biz72_v1_path)), None)?;
    let v2_file = api.signed(&owner, "GET", &format!("/api/f/{brain}/file?path={}", url_enc(&biz72_v2_path)), None)?;
    s.ok(
        "updating a Linear issue writes a newer immutable snapshot, keeps v1 in git raw/, and evicts v1 from Brain search",
        sync2["status"] == "succeeded"
            && sync2["output"]["created"] == 1
            && !biz72_v2_path.is_empty()
            && biz72_v2_path != biz72_v1_path
            && latest_only
            && v1_still_in_git.status == 200
            && v1_still_in_git.text.contains("amber_linear_v1_stale")
            && v2_file.status == 200
            && v2_file.text.contains("emerald_linear_v2_fresh")
            && v2_file.text.contains("Verified by customer in production."),
        json!({ "sync2": sync2, "v1": biz72_v1_path, "v2": biz72_v2_path, "latest_only": latest_only }),
    );

    // 8. Real Chrome check of the Linear Chute browser UI (plus optional screenshots at 1280 & 390, light & dark).
    if let Some(mut b) = s.browser()? {
        let origin = api.site_origin(&chute);
        let cookie = site_cookie(api, &session, &chute)?;
        b.set_cookie(&origin, "fragment_site", &cookie)?;
        let page = b.open(&format!("{origin}/"))?;
        let rendered = b.until(
            &page,
            "document.getElementById('state-badge')?.textContent === 'Active' && document.getElementById('workspace-label')?.textContent?.includes('Finite')",
            Duration::from_secs(30),
        );
        let ui_state = b.eval(
            &page,
            "(() => ({ posture: document.getElementById('posture-badge')?.textContent, state: document.getElementById('state-badge')?.textContent, workspace: document.getElementById('workspace-label')?.textContent, scopeId: document.getElementById('scope-id')?.value, brain: document.getElementById('brain')?.value, wiki: document.getElementById('wiki')?.value, counts: document.getElementById('stat-counts')?.textContent, syncDisabled: document.getElementById('sync-btn')?.disabled }))()",
        )?;
        if let Ok(dir) = std::env::var("FRAGMENT_FIN1122_SHOTS") {
            let dir = PathBuf::from(dir);
            std::fs::create_dir_all(&dir)?;
            for (name, w, h, mobile, scheme) in [
                ("linear-chute-1280-light.png", 1280, 900, false, "light"),
                ("linear-chute-1280-dark.png", 1280, 900, false, "dark"),
                ("linear-chute-390-light.png", 390, 844, true, "light"),
                ("linear-chute-390-dark.png", 390, 844, true, "dark"),
            ] {
                b.viewport(&page, w, h, mobile)?;
                b.color_scheme(&page, scheme)?;
                let _ = b.eval(&page, "new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))");
                b.screenshot(&page, &dir.join(name))?;
            }
            b.viewport(&page, 1280, 900, false)?;
            b.color_scheme(&page, "light")?;
        }
        b.close(page)?;
        s.ok(
            "Linear Chute browser UI displays read-only posture, active status, selected team, target brain/wiki, and sync counts in Chrome",
            rendered
                && ui_state["posture"] == "Read-only queries"
                && ui_state["state"] == "Active"
                && ui_state["scopeId"] == "team-biz"
                && ui_state["brain"] == brain
                && ui_state["wiki"] == "support"
                && ui_state["syncDisabled"] == false,
            &ui_state,
        );
    }

    // 9. Revocation stops writes cleanly WITHOUT advancing the cursor.
    let cursor_before_revoke = api.op(&owner, &chute, "status", "lc-st-pre-rev", json!({}))?.body["result"]["streams"]["issues"]["since"].clone();
    s.linear.add_issue(json!({
        "id": "iss-biz-74",
        "identifier": "BIZ-74",
        "title": "Post-revoke issue should not land",
        "url": "https://linear.app/finite/issue/BIZ-74",
        "description": "Must stay blocked while grant or lend is revoked.",
        "priority": 3,
        "priorityLabel": "Medium",
        "createdAt": "2026-12-07T15:00:00.000Z",
        "updatedAt": "2026-12-07T15:00:00.000Z",
        "state": { "name": "Todo", "type": "unstarted" },
        "team": { "id": "team-biz", "key": "BIZ", "name": "Finite Support" },
        "project": { "id": "proj-sup", "name": "Support Queue", "slugId": "support-queue" },
        "assignee": null,
        "labels": { "nodes": [] },
        "comments": { "nodes": [] }
    }));

    // 9a. Revoke Brain ingest grant -> sync fails cleanly and cursor does NOT advance.
    let del_grant = api.signed(&owner, "DELETE", &format!("/api/f/{chute}/grants/{brain}/ingest"), None)?;
    let after_grant_revoke = run_job(api, &owner, &chute, "sync", "lc-sync-rev-grant", json!({ "force": true }))?;
    let cursor_after_grant_revoke = api.op(&owner, &chute, "status", "lc-st-rev-grant", json!({}))?.body["result"]["streams"]["issues"]["since"].clone();

    // 9b. Re-grant ingest, then revoke Linear Vault lend -> sync fails cleanly and cursor still does NOT advance.
    let regrant = api.signed(&owner, "PUT", &format!("/api/f/{chute}/grants"), Some(&json!({ "target": brain, "op": "ingest" })))?;
    let del_lend = api.signed(&owner, "DELETE", &format!("/api/vault/{vault_name}"), None)?;
    let after_lend_revoke = run_job(api, &owner, &chute, "sync", "lc-sync-rev-lend", json!({ "force": true }))?;
    let st_after_lend_revoke = api.op(&owner, &chute, "status", "lc-st-rev-lend", json!({}))?.body["result"].clone();
    let pending_after_revoke = api.op(&owner, &brain, "pending_captures", "lc-pc-rev", json!({ "wiki": "support", "source": "linear" }))?;
    let has_biz74 = pending_after_revoke.body["result"]["captures"]
        .as_array()
        .is_some_and(|arr| arr.iter().any(|c| c["externalId"] == "BIZ-74"));

    s.ok(
        "revoking either Brain ingest grant or Linear Vault lend stops writes immediately without advancing the cursor",
        del_grant.status == 200
            && after_grant_revoke["status"] == "held"
            && after_grant_revoke["error"].as_str().is_some_and(|e| e.contains("not granted"))
            && cursor_after_grant_revoke == cursor_before_revoke
            && regrant.status == 200
            && del_lend.status == 200
            && del_lend.body["removed"] == true
            && after_lend_revoke["status"] == "held"
            && after_lend_revoke["error"].as_str().is_some_and(|e| e.contains("LINEAR_TOKEN"))
            && st_after_lend_revoke["streams"]["issues"]["since"] == cursor_before_revoke
            && !has_biz74,
        json!({
            "afterGrantRevoke": after_grant_revoke,
            "afterLendRevoke": after_lend_revoke,
            "cursorBefore": cursor_before_revoke,
            "cursorAfter": st_after_lend_revoke["streams"]["issues"]["since"],
            "hasBiz74": has_biz74
        }),
    );

    // 10. Read-only GraphQL guarantee + zero token leaks.
    let queries = s.linear.seen_queries();
    let mutations = s.linear.mutation_count();
    let linear_tokens = s.workos.tokens("linear");
    let st_text = st_after_lend_revoke.to_string();
    s.ok(
        "every Linear API call was a read-only GraphQL query (0 mutations) and no Linear token leaked into chute status",
        !queries.is_empty()
            && mutations == 0
            && !linear_tokens.is_empty()
            && linear_tokens.iter().all(|t| !st_text.contains(t)),
        json!({ "queryCount": queries.len(), "mutationCount": mutations, "tokenCount": linear_tokens.len() }),
    );

    Ok(())
}
