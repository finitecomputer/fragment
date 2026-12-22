//! Connected-account lends through a person's Vault (FIN-1101 / FIN-1277):
//!
//! Proves the One Right Way rebuild on top of `permit::may_use` (#1908):
//! - Single-account (`e2e-oauth`) and multi-account (`e2e-several`) connected
//!   accounts lent as Vault entries (`PUT /api/vault/{name}` with `connection`),
//!   with zero stored tokens and live derived `connectionState` on `GET /api/vault`.
//! - Shared `swap::AppPlan` placement enforcement (authorized host, header,
//!   query/path refusal, local secret precedence) and response redaction.
//! - `#1908` sharing rules: owner, owner's agent, and shared members may run
//!   the app's operations; link/public visibility is refused; deleting and
//!   recreating an app revokes access until explicitly renewed (`renew`).
//! - Lifecycle (Bug 2): narrowed same-account reauthorization stays `active`;
//!   expanded scopes fail closed to `review` until re-approved; explicit
//!   disconnect permanently invalidates prior consent (`review`) even after
//!   reconnecting, while sibling accounts stay `active`.
//! - Real CLI `fragment vault set --connection ...`, `vault list`, `vault rm`.
use std::time::Duration;

use anyhow::{Context, Result};
use fragment_nip98::Keys;
use serde_json::{json, Value};

use super::{back, granting_at, row, shell_with, PROVIDER};
use crate::api::Api;
use crate::lanes::app::ship;
use crate::lanes::jobs::{jobs_fragment, settle, started};
use crate::{Suite, SEVERAL, SEVERAL_HOST};

const JOBS_APP: &[u8] = include_bytes!("../../../fixtures/jobs.mjs");
const JOBS_JSON: &[u8] = include_bytes!("../../../fixtures/jobs.json");

fn make_members_only(api: &Api, keys: &Keys, app: &str) -> Result<()> {
    let r = api.signed(keys, "PUT", &format!("/api/f/{app}/visibility"), Some(&json!({ "visibility": "members" })))?;
    anyhow::ensure!(r.status == 200, "{app} members only: {r}");
    Ok(())
}

fn connect_several(api: &Api, session: &str, account: &str, grant: Option<&str>, body: Value) -> Result<()> {
    let r = shell_with(api, session, "POST", &format!("/api/connections/{SEVERAL}/authorize"), Some(&body))?;
    anyhow::ensure!(r.status == 200, "authorize {SEVERAL}: {r}");
    let cookie = r.cookies().into_iter().find(|c| c.starts_with("fragment_connection=")).context("connection cookie")?;
    let mut to = reqwest::Url::parse(r.body["url"].as_str().context("authorize URL")?)?;
    to.query_pairs_mut().append_pair("account", account);
    if let Some(g) = grant {
        to.query_pairs_mut().append_pair("grant", g);
    }
    let consent = api.external(to.as_str())?;
    anyhow::ensure!(consent.status == 302, "fake consent {SEVERAL}: {consent}");
    let done = back(api, &consent.header("location"), Some(session), Some(&cookie))?;
    anyhow::ensure!(done.status == 200, "finish {SEVERAL} ({account}): {done}");
    Ok(())
}

fn spell(api: &Api, keys: &Keys, app: &str, id: &str, url: &str) -> Result<Value> {
    let r = api.op(keys, app, "spell", id, json!({ "url": url }))?;
    anyhow::ensure!(r.status == 200, "start spell {id} on {app}: {r}");
    Ok(settle(api, keys, app, started(&r), &["succeeded", "held"], Duration::from_secs(40)))
}

fn vault_entry(api: &Api, keys: &Keys, name: &str) -> Result<Option<Value>> {
    let r = api.signed(keys, "GET", "/api/vault", None)?;
    anyhow::ensure!(r.status == 200, "GET /api/vault: {r}");
    Ok(r.body["secrets"].as_array().and_then(|l| l.iter().find(|s| s["name"] == name).cloned()))
}

fn login_cli_as(s: &Suite, api: &Api, home: &std::path::Path, session: &str) -> Result<()> {
    let pending = s.cli_json(api, home, &["login", "--no-wait", "--json"])?;
    if pending["pending"] == true {
        let code = pending["code"].as_str().context("pending login code")?;
        let typed = api.type_code(session, code)?;
        anyhow::ensure!(typed.status == 200, "type code: {typed}");
        let added = api.add_code(session, code)?;
        anyhow::ensure!(added.status == 200, "add code: {added}");
    }
    let finish = s.cli(api, home, &["login", "--no-browser"]);
    anyhow::ensure!(finish.status.success(), "finish cli login: {}", String::from_utf8_lossy(&finish.stderr));
    Ok(())
}

pub(super) fn lends(s: &mut Suite, api: &Api) -> Result<()> {
    let ada_email = "lends-ada@e2e.test";
    let ada_session = api.sign_in(ada_email)?;
    let ada = Keys::generate();
    api.approve(&ada_session, &ada)?;
    let ada_id = api.identity(&ada)?;

    let bob = api.person()?;
    let bob_id = api.identity(&bob)?;
    let (ada_agent, _) = api.own_agent(&ada)?;

    // Connect Ada to single-account `e2e-oauth` (read) and two accounts on multi-account `e2e-several`.
    let (url, cookie, _) = granting_at(api, &ada_session, PROVIDER, "ada-cal", None, "read")?;
    let r = back(api, &url, Some(&ada_session), Some(&cookie))?;
    anyhow::ensure!(r.status == 200, "connect {PROVIDER}: {r}");
    connect_several(api, &ada_session, "work-cal", Some("mail.read openid"), json!({ "access": "write" }))?;
    connect_several(api, &ada_session, "home-cal", None, json!({ "access": "write", "add": true }))?;

    let several_row = row(api, &ada_session, SEVERAL)?;
    let accounts = several_row["accounts"].as_array().cloned().unwrap_or_default();
    let work_id = accounts.iter().find(|a| a["account"] == "work-cal@oauth.test").and_then(|a| a["id"].as_str()).context("work account id")?.to_string();
    let home_id = accounts.iter().find(|a| a["account"] == "home-cal@oauth.test").and_then(|a| a["id"].as_str()).context("home account id")?.to_string();

    // Create Ada's members-only app running the jobs fixture.
    let (cal, _) = jobs_fragment(s, api, &ada, "cal-lend", |_| {})?;
    make_members_only(api, &ada, &cal)?;

    // Before lending, the app's job fails saying it needs API_KEY.
    let before = spell(api, &ada, &cal, "cl-before", "https://oauth.test/v1/me")?;
    s.ok(
        "before lending a connected account through Vault, the app's fetch fails saying it needs API_KEY",
        before["status"] == "held" && before["error"].as_str().is_some_and(|e| e.contains("This app needs API_KEY")),
        &before,
    );

    // Invalid Vault connection shapes refused before storing anything.
    let bad_multi = api.signed(&ada, "PUT", "/api/vault/bad-multi", Some(&json!({ "connection": { "provider": SEVERAL }, "apps": [{ "app": cal, "key": "API_KEY" }] })))?;
    let bad_single = api.signed(&ada, "PUT", "/api/vault/bad-single", Some(&json!({ "connection": { "provider": PROVIDER, "account": work_id }, "apps": [{ "app": cal, "key": "API_KEY" }] })))?;
    let bad_value = api.signed(&ada, "PUT", "/api/vault/bad-val", Some(&json!({ "value": "tok", "connection": { "provider": PROVIDER }, "apps": [{ "app": cal, "key": "API_KEY" }] })))?;
    let bad_agent = api.signed(&ada_agent, "PUT", "/api/vault/bad-agent", Some(&json!({ "connection": { "provider": PROVIDER }, "apps": [{ "app": cal, "key": "API_KEY" }] })))?;
    s.ok(
        "Vault refuses omitted multi-account id, extra single-account id, pasted value alongside connection, and agent writes",
        bad_multi.status == 400 && bad_single.status == 400 && bad_value.status == 400 && bad_agent.status == 403,
        format!("{bad_multi}; {bad_single}; {bad_value}; {bad_agent}"),
    );

    // Valid grant: single-account provider -> app via Vault (`PUT /api/vault/oauth-cal`).
    let grant = api.signed(
        &ada,
        "PUT",
        "/api/vault/oauth-cal",
        Some(&json!({
            "connection": { "provider": PROVIDER },
            "apps": [{ "app": cal, "key": "API_KEY" }],
            "held": "none"
        })),
    )?;
    let listed = vault_entry(api, &ada, "oauth-cal")?;
    s.ok(
        "owner lends a connected account through Vault; PUT and GET return connection ref and active status with no token",
        grant.status == 200
            && grant.body["connection"]["provider"] == PROVIDER
            && grant.body["connection"].get("account").is_none()
            && grant.body["connectionState"] == "active"
            && !grant.text.contains("pipes_")
            && listed.as_ref().is_some_and(|e| e["connection"]["provider"] == PROVIDER && e["connectionState"] == "active" && e["hosts"] == json!([]) && e["agents"] == json!([])),
        format!("{grant}; {listed:?}"),
    );

    // Live job.fetch: single custody vend, authorized host, echoed token redacted back to {{API_KEY}}.
    let vends_before = s.workos.tokens(PROVIDER).len();
    let seen_before = s.upstream.seen().len();
    let ran = spell(api, &ada, &cal, "cl-valid", "https://oauth.test/v1/me")?;
    let vends_after = s.workos.tokens(PROVIDER).len();
    let minted_oauth = s.workos.tokens(PROVIDER).last().cloned().unwrap_or_default();
    let last_seen = s.upstream.seen().last().cloned().unwrap_or_default();
    let out_text = ran["output"]["text"].as_str().unwrap_or("");
    s.ok(
        "job.fetch vends once, sends the token to its catalog host, and redacts echoed tokens back to {{API_KEY}}",
        ran["status"] == "succeeded"
            && vends_after == vends_before + 1
            && s.upstream.seen().len() == seen_before + 1
            && !minted_oauth.is_empty()
            && last_seen["host"] == "oauth.test"
            && last_seen["auth"]["authorization"] == format!("Bearer {minted_oauth}")
            && !out_text.contains(&minted_oauth)
            && out_text.contains("{{API_KEY}}"),
        format!("{ran}; vends {vends_before}->{vends_after}; seen {last_seen:?}"),
    );

    // A lend is a grant from the connected account to the app: connecting
    // the same account again (a person's Reconnect) leaves it working, as it
    // leaves their agents working.
    let (again_url, again_cookie, _) = granting_at(api, &ada_session, PROVIDER, "ada-cal", None, "read")?;
    let again = back(api, &again_url, Some(&ada_session), Some(&again_cookie))?;
    anyhow::ensure!(again.status == 200, "reconnect {PROVIDER}: {again}");
    let reconnected = spell(api, &ada, &cal, "cl-reconnected", "https://oauth.test/v1/me")?;
    s.ok("reconnect the same account; the lent app still reads", reconnected["status"] == "succeeded", &reconnected);

    // Unauthorized host and query/path placement refused without hitting upstream.
    let seen_pre = s.upstream.seen().len();
    let wrong_host = spell(api, &ada, &cal, "cl-wrong-host", "https://other.test/v1/me")?;
    let wrong_query = api.op(&ada, &cal, "fetch_raw", "cl-wrong-query", json!({ "url": "https://oauth.test/v1/me?token={{API_KEY}}", "headers": {} }))?;
    let wrong_query_done = if wrong_query.status == 200 {
        settle(api, &ada, &cal, started(&wrong_query), &["succeeded", "held"], Duration::from_secs(20))
    } else {
        wrong_query.body.clone()
    };
    s.ok(
        "wrong host is refused by shared placement planner without sending any upstream request",
        wrong_host["status"] == "held" && s.upstream.seen().len() == seen_pre,
        format!("{wrong_host}; {wrong_query_done}"),
    );

    // Local app secret precedence: a local secret toward another host does NOT fall through to Vault connection.
    let set_local = api.signed(&ada, "PUT", &format!("/api/f/{cal}/secrets/API_KEY"), Some(&json!({ "value": "local-only", "hosts": ["other.test"] })))?;
    anyhow::ensure!(set_local.status == 200, "set local secret: {set_local}");
    let shadowed = spell(api, &ada, &cal, "cl-shadowed", "https://oauth.test/v1/me")?;
    let rm_local = api.signed(&ada, "DELETE", &format!("/api/f/{cal}/secrets/API_KEY"), None)?;
    anyhow::ensure!(rm_local.status == 200, "rm local secret: {rm_local}");
    s.ok(
        "local app secret takes precedence and refuses unauthorized host without falling through to Vault connection",
        shadowed["status"] == "held",
        &shadowed,
    );

    // FIN-1277 (#1908) sharing rules: shared member and owner's agent may run the app; link visibility refuses.
    let add_bob = api.share(&cal, &bob_id, "editor")?;
    anyhow::ensure!(add_bob.status == 200, "add bob: {add_bob}");
    let bob_ran = spell(api, &bob, &cal, "cl-bob-shared", "https://oauth.test/v1/me")?;
    let agent_start = api.signed(&ada_agent, "POST", &format!("/api/f/{cal}/ops/spell?for={ada_id}"), Some(&json!({ "id": "cl-ada-agent", "input": { "url": "https://oauth.test/v1/me" } })))?;
    anyhow::ensure!(agent_start.status == 200, "agent start spell: {agent_start}");
    let agent_ran = settle(api, &ada, &cal, started(&agent_start), &["succeeded", "held"], Duration::from_secs(40));
    s.ok(
        "shared member and owner's agent can run a members-only app's lent connection operation (#1908)",
        bob_ran["status"] == "succeeded" && agent_ran["status"] == "succeeded",
        format!("bob: {bob_ran}; agent: {agent_ran}"),
    );

    let to_link = api.signed(&ada, "PUT", &format!("/api/f/{cal}/visibility"), Some(&json!({ "visibility": "link" })))?;
    anyhow::ensure!(to_link.status == 200, "link vis: {to_link}");
    let linked_run = spell(api, &ada, &cal, "cl-linked", "https://oauth.test/v1/me")?;
    make_members_only(api, &ada, &cal)?;
    s.ok(
        "an app opened by link is refused lent connected-account access by permit::may_use",
        linked_run["status"] == "held" && linked_run["error"].as_str().is_some_and(|e| e.contains("members only")),
        &linked_run,
    );

    // Explicit disconnect of single-account provider -> Vault shows `review` immediately, fetch fails closed,
    // and reconnecting does NOT silently revive prior consent until explicitly re-approved.
    let off = shell_with(api, &ada_session, "DELETE", &format!("/api/connections/{PROVIDER}"), None)?;
    anyhow::ensure!(off.status == 200, "disconnect {PROVIDER}: {off}");
    let after_off = vault_entry(api, &ada, "oauth-cal")?;
    let run_off = spell(api, &ada, &cal, "cl-after-off", "https://oauth.test/v1/me")?;
    let (url2, cookie2, _) = granting_at(api, &ada_session, PROVIDER, "ada-cal", None, "read")?;
    let reconnected = back(api, &url2, Some(&ada_session), Some(&cookie2))?;
    anyhow::ensure!(reconnected.status == 200, "reconnect {PROVIDER}: {reconnected}");
    let after_reconn = vault_entry(api, &ada, "oauth-cal")?;
    let run_reconn = spell(api, &ada, &cal, "cl-after-reconn", "https://oauth.test/v1/me")?;
    s.ok(
        "disconnect invalidates consent (Vault shows review, fetch fails closed) and reconnect does not silently revive it",
        after_off.as_ref().is_some_and(|e| e["connectionState"] == "review")
            && run_off["status"] == "held"
            && after_reconn.as_ref().is_some_and(|e| e["connectionState"] == "review")
            && run_reconn["status"] == "held",
        format!("off: {after_off:?} / {run_off}; reconn: {after_reconn:?} / {run_reconn}"),
    );

    // Explicit re-approval restores active status and fetch succeeds again.
    let rev = after_reconn.as_ref().and_then(|e| e["revision"].as_str()).context("revision")?.to_string();
    let reapprove = api.signed(
        &ada,
        "PUT",
        "/api/vault/oauth-cal",
        Some(&json!({
            "connection": { "provider": PROVIDER },
            "apps": [{ "app": cal, "key": "API_KEY" }],
            "held": rev
        })),
    )?;
    let run_reapproved = spell(api, &ada, &cal, "cl-reapproved", "https://oauth.test/v1/me")?;
    s.ok(
        "explicit re-approval restores active state and live fetches succeed again",
        reapprove.status == 200 && reapprove.body["connectionState"] == "active" && run_reapproved["status"] == "succeeded",
        format!("{reapprove}; {run_reapproved}"),
    );

    // Replacing a single account directly via sign-in (without DELETE) invalidates prior consent immediately.
    let (url_rep, cookie_rep, _) = granting_at(api, &ada_session, PROVIDER, "replacement-ada", None, "read")?;
    let switched = back(api, &url_rep, Some(&ada_session), Some(&cookie_rep))?;
    let after_switch = vault_entry(api, &ada, "oauth-cal")?;
    let run_switched = spell(api, &ada, &cal, "cl-switched", "https://oauth.test/v1/me")?;
    s.ok(
        "replacing a single-account connection directly through sign-in moves Vault to review and blocks fetches",
        switched.status == 200
            && after_switch.as_ref().is_some_and(|e| e["connectionState"] == "review")
            && run_switched["status"] == "held",
        format!("{switched}; {after_switch:?}; {run_switched}"),
    );
    let rev2 = after_switch.as_ref().and_then(|e| e["revision"].as_str()).context("revision2")?.to_string();
    let reapprove2 = api.signed(
        &ada,
        "PUT",
        "/api/vault/oauth-cal",
        Some(&json!({
            "connection": { "provider": PROVIDER },
            "apps": [{ "app": cal, "key": "API_KEY" }],
            "held": rev2
        })),
    )?;
    anyhow::ensure!(reapprove2.status == 200, "reapprove2: {reapprove2}");

    // Multi-account lifecycle: lend `work_id` (read) to `work_app` and `home_id` (write) to `home_app`.
    let (work_app, _) = jobs_fragment(s, api, &ada, "work-cal", |_| {})?;
    let (home_app, _) = jobs_fragment(s, api, &ada, "home-cal", |_| {})?;
    make_members_only(api, &ada, &work_app)?;
    make_members_only(api, &ada, &home_app)?;
    let gw = api.signed(&ada, "PUT", "/api/vault/several-work", Some(&json!({ "connection": { "provider": SEVERAL, "account": work_id }, "apps": [{ "app": work_app, "key": "API_KEY" }], "held": "none" })))?;
    let gh = api.signed(&ada, "PUT", "/api/vault/several-home", Some(&json!({ "connection": { "provider": SEVERAL, "account": home_id }, "apps": [{ "app": home_app, "key": "API_KEY" }], "held": "none" })))?;
    anyhow::ensure!(gw.status == 200 && gh.status == 200, "multi grants: {gw}; {gh}");

    let url_several = format!("https://{SEVERAL_HOST}/v1/me");
    let w_ok = spell(api, &ada, &work_app, "cl-work-1", &url_several)?;
    let h_ok = spell(api, &ada, &home_app, "cl-home-1", &url_several)?;
    s.ok(
        "multi-account lends target their exact chosen accounts independently",
        w_ok["status"] == "succeeded" && h_ok["status"] == "succeeded",
        format!("work: {w_ok}; home: {h_ok}"),
    );

    // Same-account reauthorization with EXPANDED scopes (mail.read -> mail.read + files.read) fails closed to `review`!
    connect_several(api, &ada_session, "work-cal", None, json!({ "access": "write", "account": work_id }))?;
    let work_expanded = vault_entry(api, &ada, "several-work")?;
    let work_run_exp = spell(api, &ada, &work_app, "cl-work-exp", &url_several)?;
    s.ok(
        "expanding OAuth scopes on a lent account requires fresh approval (connectionState: review, fetch refused)",
        work_expanded.as_ref().is_some_and(|e| e["connectionState"] == "review") && work_run_exp["status"] == "held",
        format!("{work_expanded:?}; {work_run_exp}"),
    );

    // Approve expanded scopes, then narrow back to mail.read -> stays active!
    let w_rev = work_expanded.as_ref().and_then(|e| e["revision"].as_str()).context("work rev")?.to_string();
    let w_reapp = api.signed(&ada, "PUT", "/api/vault/several-work", Some(&json!({ "connection": { "provider": SEVERAL, "account": work_id }, "apps": [{ "app": work_app, "key": "API_KEY" }], "held": w_rev })))?;
    anyhow::ensure!(w_reapp.status == 200, "reapprove work: {w_reapp}");
    connect_several(api, &ada_session, "work-cal", Some("mail.read openid"), json!({ "access": "write", "account": work_id }))?;
    let work_narrowed = vault_entry(api, &ada, "several-work")?;
    let work_run_narrow = spell(api, &ada, &work_app, "cl-work-narrow", &url_several)?;
    s.ok(
        "narrowing OAuth scopes on the same verified account keeps the grant active",
        work_narrowed.as_ref().is_some_and(|e| e["connectionState"] == "active") && work_run_narrow["status"] == "succeeded",
        format!("{work_narrowed:?}; {work_run_narrow}"),
    );

    // Disconnecting `work_id` invalidates `several-work` (`review`) while `several-home` stays `active` and working!
    let off_work = shell_with(api, &ada_session, "DELETE", &format!("/api/connections/{SEVERAL}?account={work_id}"), None)?;
    anyhow::ensure!(off_work.status == 200, "disconnect work: {off_work}");
    let w_after = vault_entry(api, &ada, "several-work")?;
    let h_after = vault_entry(api, &ada, "several-home")?;
    let h_still = spell(api, &ada, &home_app, "cl-home-still", &url_several)?;
    s.ok(
        "disconnecting one multi-account invalidates only its Vault grant while sibling accounts stay active",
        w_after.as_ref().is_some_and(|e| e["connectionState"] == "review")
            && h_after.as_ref().is_some_and(|e| e["connectionState"] == "active")
            && h_still["status"] == "succeeded",
        format!("work: {w_after:?}; home: {h_after:?}; fetch: {h_still}"),
    );

    // CLI end-to-end: `fragment vault set --connection ...`, `fragment vault list`, `fragment vault rm`.
    let cli_home = s.dir("conn-lends-cli");
    login_cli_as(s, api, &cli_home, &ada_session)?;
    let (cli_app, _) = jobs_fragment(s, api, &ada, "cli-lend", |_| {})?;
    make_members_only(api, &ada, &cli_app)?;
    let cli_set = s.cli_json(
        api,
        &cli_home,
        &["vault", "set", "cli-several", "--connection", SEVERAL, "--account", &home_id, "--app", &format!("{cli_app}=API_KEY"), "--json"],
    )?;
    let cli_list_out = s.cli(api, &cli_home, &["vault", "list"]);
    let cli_list_text = String::from_utf8_lossy(&cli_list_out.stdout).into_owned();
    let cli_ran = spell(api, &ada, &cli_app, "cl-cli-fetch", &url_several)?;
    let cli_rm = s.cli_json(api, &cli_home, &["vault", "rm", "cli-several", "--json"])?;
    s.ok(
        "CLI `fragment vault set --connection`, `vault list`, and `vault rm` work end-to-end without reading stdin",
        cli_set["connection"]["provider"] == SEVERAL
            && cli_set["connection"]["account"] == home_id
            && cli_list_out.status.success()
            && cli_list_text.contains(&format!("connection:{SEVERAL}/{home_id} (active)"))
            && cli_ran["status"] == "succeeded"
            && cli_rm["removed"] == true,
        format!("set: {cli_set}; list: {cli_list_text}; fetch: {cli_ran}; rm: {cli_rm}"),
    );

    // Cosmetic account label change (like profile rename / ordinary refresh) preserves consent.
    s.workos.label(ada_email, PROVIDER, "renamed-ada@oauth.test");
    let o_renamed = vault_entry(api, &ada, "oauth-cal")?;
    let o_run_renamed = spell(api, &ada, &cal, "cl-oauth-renamed", "https://oauth.test/v1/me")?;
    s.ok(
        "cosmetic account label changes do not invalidate consent; Vault stays active and fetches succeed",
        o_renamed.as_ref().is_some_and(|e| e["connectionState"] == "active") && o_run_renamed["status"] == "succeeded",
        format!("{o_renamed:?}; {o_run_renamed}"),
    );

    // Deleting and recreating an app under the same name (new life) revokes access until explicitly renewed (`renew`).
    let (life_app, first_life) = jobs_fragment(s, api, &ada, "life-lend", |_| {})?;
    make_members_only(api, &ada, &life_app)?;
    let life_grant = api.signed(
        &ada,
        "PUT",
        "/api/vault/life-oauth",
        Some(&json!({ "connection": { "provider": PROVIDER }, "apps": [{ "app": life_app, "key": "API_KEY" }], "held": "none" })),
    )?;
    anyhow::ensure!(life_grant.status == 200, "life grant: {life_grant}");
    let del_app = api.signed(&ada, "DELETE", &format!("/api/f/{life_app}"), None)?;
    let remade = s.create(api, &ada, &life_app)?;
    ship(s, &remade, JOBS_APP, JOBS_JSON);
    make_members_only(api, &ada, &life_app)?;
    let remade_run = spell(api, &ada, &life_app, "cl-remade", "https://oauth.test/v1/me")?;
    let life_rev = vault_entry(api, &ada, "life-oauth")?.and_then(|e| e["revision"].as_str().map(str::to_string)).context("life rev")?;
    let renewed = api.signed(
        &ada,
        "PUT",
        "/api/vault/life-oauth",
        Some(&json!({
            "connection": { "provider": PROVIDER },
            "apps": [{ "app": life_app, "key": "API_KEY" }],
            "held": life_rev,
            "renew": [life_app]
        })),
    )?;
    let renewed_run = spell(api, &ada, &life_app, "cl-renewed", "https://oauth.test/v1/me")?;
    s.ok(
        "deleting and recreating an app under the same name (new life) revokes lent connection access until renewed",
        del_app.status == 200
            && remade["npub"] != first_life["npub"]
            && remade_run["status"] == "held"
            && renewed.status == 200
            && renewed_run["status"] == "succeeded",
        format!("del={}; remade={remade_run}; renewed={renewed}; run={renewed_run}", del_app.status),
    );

    // Real browser check of Settings -> Secrets: connected account cards, Review/Approve again, and Lend dialog.
    if let Some(mut b) = s.browser()? {
        let wait = Duration::from_secs(30);
        b.set_cookie(&api.base, "fragment_session", &ada_session)?;
        let page = b.open(&format!("{}/settings", api.base))?;
        let ready = b.until(&page, "!!document.querySelector('#settings-secrets [data-secret=\"several-home\"]')", wait);
        if ready {
            let cards = b.eval(
                &page,
                "(() => ({ oauth: document.querySelector('#settings-secrets [data-secret=\"oauth-cal\"]')?.textContent ?? '', home: document.querySelector('#settings-secrets [data-secret=\"several-home\"]')?.textContent ?? '', work: document.querySelector('#settings-secrets [data-secret=\"several-work\"]')?.textContent ?? '', hasAddConn: !!document.querySelector('#settings-secrets [data-action=\"add-connection\"]') }))()",
            )?;
            // Open Lend connected account dialog: no app preselected, submit disabled until chosen, fits 390px and 1280px.
            b.viewport(&page, 1280, 900, false)?;
            b.color_scheme(&page, "light")?;
            b.eval(&page, "document.querySelector('#settings-secrets [data-action=\"add-connection\"]')?.click()")?;
            let dialog_open = b.until(&page, "document.querySelector('#settings-secrets dialog[data-add-connection=\"1\"]')?.open === true", wait);
            let _ = b.eval(&page, "new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))");
            let dialog_check_js = "(() => { const d = document.querySelector('#settings-secrets dialog[data-add-connection=\"1\"]'); if (!d) return null; const f = d.querySelector('.secret-add-form'); const app = d.querySelector('[data-field=\"app\"]'); const btn = d.querySelector('button[type=\"submit\"]'); return { app: app?.value ?? null, disabled: btn?.disabled ?? null, formSw: f?.scrollWidth, formCw: f?.clientWidth, fits: !!f && f.scrollWidth <= f.clientWidth && d.getBoundingClientRect().right <= innerWidth + 1 }; })()";
            let dialog_desktop = b.eval(&page, dialog_check_js)?;
            if let Ok(dir) = std::env::var("FRAGMENT_FIN1101_SHOTS") {
                let dir = std::path::PathBuf::from(dir);
                std::fs::create_dir_all(&dir)?;
                for (name, w, h, mobile, scheme) in [
                    ("vault-lend-dialog-1280-light.png", 1280, 900, false, "light"),
                    ("vault-lend-dialog-1280-dark.png", 1280, 900, false, "dark"),
                    ("vault-lend-dialog-390-light.png", 390, 844, true, "light"),
                    ("vault-lend-dialog-390-dark.png", 390, 844, true, "dark"),
                ] {
                    b.viewport(&page, w, h, mobile)?;
                    b.color_scheme(&page, scheme)?;
                    let _ = b.eval(&page, "new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))");
                    b.screenshot(&page, &dir.join(name))?;
                }
                b.viewport(&page, 1280, 900, false)?;
                b.color_scheme(&page, "light")?;
            }
            b.viewport(&page, 390, 844, true)?;
            let _ = b.eval(&page, "new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))");
            let dialog_mobile = b.eval(&page, dialog_check_js)?;
            b.viewport(&page, 1280, 900, false)?;
            b.eval(&page, "document.querySelector('#settings-secrets dialog[data-add-connection=\"1\"]')?.close()")?;
            // Also open the `several-work` detail sheet and confirm it shows Review state and Approve again.
            b.eval(&page, "document.querySelector('#settings-secrets [data-secret=\"several-work\"] [data-action=\"open\"]')?.click()")?;
            let review_open = b.until(&page, "document.querySelector('#settings-secrets [data-secret-sheet=\"several-work\"]')?.open === true", wait);
            let review_sheet = b.eval(
                &page,
                "(() => { const d = document.querySelector('#settings-secrets [data-secret-sheet=\"several-work\"]'); return d ? { hasApprove: !!d.querySelector('[data-action=\"approve-connection\"]'), text: d.textContent } : null; })()",
            )?;
            if let Ok(dir) = std::env::var("FRAGMENT_FIN1101_SHOTS") {
                let dir = std::path::PathBuf::from(dir);
                std::fs::create_dir_all(&dir)?;
                b.viewport(&page, 1280, 900, false)?;
                b.color_scheme(&page, "light")?;
                let _ = b.eval(&page, "new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))");
                b.screenshot(&page, &dir.join("vault-review-sheet-1280-light.png"))?;
            }
            s.ok(
                "Settings -> Secrets renders connected account cards, Review state, and Lend connected account dialog with no preselected app at desktop and mobile widths",
                dialog_open
                    && review_open
                    && cards["hasAddConn"] == true
                    && cards["oauth"].as_str().is_some_and(|t| t.contains("renamed-ada@oauth.test") && !t.contains("undefined"))
                    && cards["home"].as_str().is_some_and(|t| t.contains("home-cal@oauth.test") && !t.contains("undefined"))
                    && cards["work"].as_str().is_some_and(|t| t.contains("Review account access") && !t.contains("undefined"))
                    && review_sheet["hasApprove"] == true
                    && dialog_desktop["app"] == ""
                    && dialog_desktop["disabled"] == true
                    && dialog_desktop["fits"] == true
                    && dialog_mobile["fits"] == true,
                json!({ "cards": cards, "desktop": dialog_desktop, "mobile": dialog_mobile, "review": review_sheet }),
            );
        } else {
            s.ok("Settings -> Secrets shows connected account cards in real browser", false, "card never rendered");
        }
        b.close(page)?;
    }

    // Two-app stale-consent isolation: adding or renewing one app while the entry
    // awaits review is refused (409) so existing apps are never silently approved,
    // while removing an app stays allowed and returns its kept `review` status.
    let oa_rev = vault_entry(api, &ada, "oauth-cal")?.and_then(|e| e["revision"].as_str().map(str::to_string)).context("oa rev")?;
    let _ = api.signed(&ada, "DELETE", "/api/vault/life-oauth", None)?;
    let bind_two = api.signed(
        &ada,
        "PUT",
        "/api/vault/oauth-cal",
        Some(&json!({
            "connection": { "provider": PROVIDER },
            "apps": [{ "app": cal, "key": "API_KEY" }, { "app": life_app, "key": "API_KEY" }],
            "held": oa_rev
        })),
    )?;
    anyhow::ensure!(bind_two.status == 200, "bind two apps: {bind_two}");
    // Recreate `life_app` (new life) and replace PROVIDER -> entry enters `review`.
    let del_life2 = api.signed(&ada, "DELETE", &format!("/api/f/{life_app}"), None)?;
    anyhow::ensure!(del_life2.status == 200, "del life2: {del_life2}");
    let remade2 = s.create(api, &ada, &life_app)?;
    ship(s, &remade2, JOBS_APP, JOBS_JSON);
    make_members_only(api, &ada, &life_app)?;
    let (url_rep2, cookie_rep2, _) = granting_at(api, &ada_session, PROVIDER, "review-two-apps", None, "read")?;
    let switched2 = back(api, &url_rep2, Some(&ada_session), Some(&cookie_rep2))?;
    anyhow::ensure!(switched2.status == 200, "switch2: {switched2}");
    let stale_entry = vault_entry(api, &ada, "oauth-cal")?.context("stale oauth-cal")?;
    let stale_rev = stale_entry["revision"].as_str().context("stale rev")?.to_string();
    // 1) Adding a third app while awaiting review -> 409 Conflict, `cal` still refused.
    let add_while_stale = api.signed(
        &ada,
        "PUT",
        "/api/vault/oauth-cal",
        Some(&json!({
            "connection": { "provider": PROVIDER },
            "apps": [
                { "app": cal, "key": "API_KEY" },
                { "app": life_app, "key": "API_KEY" },
                { "app": cli_app, "key": "API_KEY" }
            ],
            "held": stale_rev
        })),
    )?;
    // 2) Renewing `life_app` while awaiting review -> 409 Conflict, `cal` still refused.
    let renew_while_stale = api.signed(
        &ada,
        "PUT",
        "/api/vault/oauth-cal",
        Some(&json!({
            "connection": { "provider": PROVIDER },
            "apps": [{ "app": cal, "key": "API_KEY" }, { "app": life_app, "key": "API_KEY" }],
            "renew": [life_app],
            "held": stale_rev
        })),
    )?;
    let cal_still_blocked = spell(api, &ada, &cal, "cl-two-blocked", "https://oauth.test/v1/me")?;
    // 3) Pure removal of `life_app` while awaiting review -> 200, returns `review` (not `active`), `cal` still refused.
    let rm_one_stale = api.signed(
        &ada,
        "PUT",
        "/api/vault/oauth-cal",
        Some(&json!({
            "connection": { "provider": PROVIDER },
            "apps": [{ "app": cal, "key": "API_KEY" }],
            "held": stale_rev
        })),
    )?;
    let cal_after_rm_one = spell(api, &ada, &cal, "cl-two-after-rm", "https://oauth.test/v1/me")?;
    // 4) Explicit re-approval of remaining `[cal]` -> 200 `active` and `cal` succeeds again.
    let after_rm_rev = rm_one_stale.body["revision"].as_str().context("after rm rev")?.to_string();
    let explicit_approve = api.signed(
        &ada,
        "PUT",
        "/api/vault/oauth-cal",
        Some(&json!({
            "connection": { "provider": PROVIDER },
            "apps": [{ "app": cal, "key": "API_KEY" }],
            "held": after_rm_rev
        })),
    )?;
    let cal_after_approve = spell(api, &ada, &cal, "cl-two-approved", "https://oauth.test/v1/me")?;
    s.ok(
        "adding or renewing an app while awaiting review is refused (409); pure removal succeeds returning kept review status without approving remaining apps",
        stale_entry["connectionState"] == "review"
            && add_while_stale.status == 409
            && renew_while_stale.status == 409
            && cal_still_blocked["status"] == "held"
            && rm_one_stale.status == 200
            && rm_one_stale.body["connectionState"] == "review"
            && cal_after_rm_one["status"] == "held"
            && explicit_approve.status == 200
            && explicit_approve.body["connectionState"] == "active"
            && cal_after_approve["status"] == "succeeded",
        json!({
            "add": [add_while_stale.status, add_while_stale.body],
            "renew": [renew_while_stale.status, renew_while_stale.body],
            "blocked": cal_still_blocked,
            "rmOne": [rm_one_stale.status, rm_one_stale.body],
            "afterRmOne": cal_after_rm_one,
            "approve": [explicit_approve.status, explicit_approve.body],
            "afterApprove": cal_after_approve
        }),
    );

    // Lost import reply + Registry restart + expired IMPORT_HELD hold on BOTH
    // single-account replacement AND unverified multi-account reauthorization:
    // durable pre-import invalidation keeps old grants in `review` and blocked.
    let (lost_single_url, lost_single_cookie, _) = granting_at(api, &ada_session, PROVIDER, "lost-reply-single", None, "read")?;
    s.workos.defer_next_import();
    let lost_single_cb = back(api, &lost_single_url, Some(&ada_session), Some(&lost_single_cookie))?;
    let landed_single = s.workos.land_deferred_import();
    // Restart node (drops all in-memory Registry state) and expire `connection_imports`.
    s.stop()?;
    let api = s.start(false)?;
    let forget1 = api.unsigned("POST", "/api/test/registry", Some(&json!({ "signins": "forgetUncertainImports" })))?;
    anyhow::ensure!(forget1.status == 200, "forget uncertain 1: {forget1}");
    let after_lost_single = vault_entry(&api, &ada, "oauth-cal")?;
    let run_lost_single = spell(&api, &ada, &cal, "cl-lost-single", "https://oauth.test/v1/me")?;
    s.ok(
        "single-account replacement whose import reply is lost stays in review and refuses fetches after restart and hold expiry",
        lost_single_cb.status != 200
            && landed_single
            && after_lost_single.as_ref().is_some_and(|e| e["connectionState"] == "review")
            && run_lost_single["status"] == "held",
        json!({ "cb": lost_single_cb.status, "landed": landed_single, "vault": after_lost_single, "run": run_lost_single }),
    );

    // Unverified multi-account reauthorization (no ID token / missing sub) whose
    // import reply is lost: pre-import invalidation survives hold expiry.
    s.workos.omit_next_id_token();
    let auth_unverified = shell_with(&api, &ada_session, "POST", &format!("/api/connections/{SEVERAL}/authorize"), Some(&json!({ "access": "write", "account": home_id })))?;
    anyhow::ensure!(auth_unverified.status == 200, "authorize unverified {SEVERAL}: {auth_unverified}");
    let unv_cookie = auth_unverified.cookies().into_iter().find(|c| c.starts_with("fragment_connection=")).context("unv cookie")?;
    let mut unv_to = reqwest::Url::parse(auth_unverified.body["url"].as_str().context("unv authorize url")?)?;
    unv_to.query_pairs_mut().append_pair("account", "home-unverified");
    let unv_consent = api.external(unv_to.as_str())?;
    anyhow::ensure!(unv_consent.status == 302, "unv consent: {unv_consent}");
    s.workos.defer_next_import();
    let unv_cb = back(&api, &unv_consent.header("location"), Some(&ada_session), Some(&unv_cookie))?;
    let landed_unv = s.workos.land_deferred_import();
    let forget2 = api.unsigned("POST", "/api/test/registry", Some(&json!({ "signins": "forgetUncertainImports" })))?;
    anyhow::ensure!(forget2.status == 200, "forget uncertain 2: {forget2}");
    let after_lost_unv = vault_entry(&api, &ada, "several-home")?;
    let run_lost_unv = spell(&api, &ada, &home_app, "cl-lost-unv", &url_several)?;
    s.ok(
        "unverified multi-account reauthorization whose import reply is lost stays in review and refuses fetches after hold expiry",
        unv_cb.status != 200
            && landed_unv
            && after_lost_unv.as_ref().is_some_and(|e| e["connectionState"] == "review")
            && run_lost_unv["status"] == "held",
        json!({ "cb": unv_cb.status, "landed": landed_unv, "vault": after_lost_unv, "run": run_lost_unv }),
    );

    // Cleanup remaining Vault entries cleanly.
    let rm = api.signed(&ada, "DELETE", "/api/vault/oauth-cal", None)?;
    let after_rm = spell(&api, &ada, &cal, "cl-after-rm", "https://oauth.test/v1/me")?;
    s.ok(
        "removing the Vault connection entry stops app access immediately",
        rm.status == 200 && rm.body["removed"] == true && after_rm["status"] == "held",
        format!("{rm}; {after_rm}"),
    );

    // No minted Pipes token ever appears in node logs.
    let logs = crate::lanes::vault::logs(s);
    let all_tokens: Vec<String> = s.workos.tokens(PROVIDER).into_iter().chain(s.workos.tokens(SEVERAL)).collect();
    s.ok(
        "no minted connected-account token appears in any node log",
        !logs.is_empty() && !all_tokens.is_empty() && all_tokens.iter().all(|t| !logs.contains(t)),
        format!("{} tokens checked against {} bytes of logs", all_tokens.len(), logs.len()),
    );
    Ok(())
}
