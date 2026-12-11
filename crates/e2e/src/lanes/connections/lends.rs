//! Connected-account lends to owned private apps (FIN-1101):
//!
//! Valid:
//! - Owner lends a connected account (single-account `e2e-oauth` and exact
//!   account of multi-account `e2e-several`) to an owned private (`only_you`)
//!   app as a placeholder (`{{API_KEY}}`).
//! - `GET /api/connections/lends` lists lends (filtered by `app` / `provider`)
//!   with no token values.
//! - `job.fetch` fills `Authorization: Bearer {{API_KEY}}` with a live Pipes
//!   token toward an authorized provider host, and redacts any echoed token
//!   back to `{{API_KEY}}` in run output and logs.
//! - Owner's own agent acting for the owner can run the app's job.
//! - CLI `fragment connection lend | lends | unlend` works end-to-end.
//! - Restart preserves lends; deleting & recreating an app under the same name
//!   (new `life`) does NOT inherit the old grant.
//!
//! Invalid / boundary / revocation:
//! - Non-owner, agent caller, non-app fragment, unconfigured/non-connection
//!   provider, and omitted/bogus account on a multi-account provider are refused.
//! - Shared-by-link or guest-member app is refused (`unshare_first`) at both
//!   grant and use; restoring `only_you` (with no external writes) restores use.
//! - `OthersWrote` (another editor wrote code) refuses both grant and use even
//!   after that editor is removed.
//! - Mutual exclusion with Vault secret lends on `(app, key)` returns 409 both
//!   ways.
//! - Egress to an unauthorized host or disallowed placement (URL query smuggling)
//!   is refused without sending any upstream request.
//! - Direct revocation (`DELETE /api/connections/{provider}/apps/{app}/{key}`)
//!   is immediate and idempotent on replay.
//! - Disconnecting one account on a multi-account provider revokes only lends
//!   targeting that exact account while keeping other accounts' lends intact.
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

fn make_private(api: &Api, keys: &Keys, app: &str) -> Result<()> {
    let r = api.signed(keys, "PUT", &format!("/api/f/{app}/visibility"), Some(&json!({ "visibility": "members" })))?;
    anyhow::ensure!(r.status == 200, "{app} members only: {r}");
    Ok(())
}

fn connect_one(api: &Api, session: &str, provider: &str, account: &str, access: &str, add: bool) -> Result<()> {
    let body = match add {
        true => json!({ "access": access, "add": true }),
        false => json!({ "access": access }),
    };
    let r = shell_with(api, session, "POST", &format!("/api/connections/{provider}/authorize"), Some(&body))?;
    anyhow::ensure!(r.status == 200, "authorize {provider}: {r}");
    let cookie = r.cookies().into_iter().find(|c| c.starts_with("fragment_connection=")).context("connection cookie")?;
    let mut to = reqwest::Url::parse(r.body["url"].as_str().context("authorize URL")?)?;
    to.query_pairs_mut().append_pair("account", account);
    let consent = api.external(to.as_str())?;
    anyhow::ensure!(consent.status == 302, "fake consent {provider}: {consent}");
    let done = back(api, &consent.header("location"), Some(session), Some(&cookie))?;
    anyhow::ensure!(done.status == 200, "finish {provider} ({account}): {done}");
    Ok(())
}

fn spell(api: &Api, keys: &Keys, app: &str, id: &str, url: &str) -> Result<Value> {
    let r = api.op(keys, app, "spell", id, json!({ "url": url }))?;
    anyhow::ensure!(r.status == 200, "start spell {id} on {app}: {r}");
    Ok(settle(api, keys, app, started(&r), &["succeeded", "held"], Duration::from_secs(40)))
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

    // Connect Ada to single-account `e2e-oauth` and two accounts on multi-account `e2e-several`.
    let (url, cookie, _) = granting_at(api, &ada_session, PROVIDER, "ada-cal", None, "read")?;
    let r = back(api, &url, Some(&ada_session), Some(&cookie))?;
    anyhow::ensure!(r.status == 200, "connect {PROVIDER}: {r}");
    connect_one(api, &ada_session, SEVERAL, "work-cal", "write", false)?;
    connect_one(api, &ada_session, SEVERAL, "home-cal", "write", true)?;

    let several_row = row(api, &ada_session, SEVERAL)?;
    let accounts = several_row["accounts"].as_array().cloned().unwrap_or_default();
    let work_id = accounts.iter().find(|a| a["account"] == "work-cal@oauth.test").and_then(|a| a["id"].as_str()).context("work account id")?.to_string();
    let home_id = accounts.iter().find(|a| a["account"] == "home-cal@oauth.test").and_then(|a| a["id"].as_str()).context("home account id")?.to_string();

    // Create Ada's private app running the jobs fixture.
    let (cal, _) = jobs_fragment(s, api, &ada, "cal-lend", |_| {})?;
    make_private(api, &ada, &cal)?;

    // Before lending, the app's job fails saying it needs API_KEY.
    let before = spell(api, &ada, &cal, "cl-before", "https://oauth.test/v1/me")?;
    s.ok(
        "before lending a connected account, the app's fetch fails saying it needs API_KEY",
        before["status"] == "held" && before["error"].as_str().is_some_and(|e| e.contains("This app needs API_KEY")),
        &before,
    );

    let stale = api.signed(&ada, "PUT", &format!("/api/connections/{PROVIDER}/apps/{cal}"), Some(&json!({ "key": "API_KEY", "life": ada_id })))?;
    s.ok("an approval for a different app life is refused", stale.status == 409, &stale);

    let shown = row(api, &ada_session, PROVIDER)?;
    let stale_account = api.signed(&ada, "PUT", &format!("/api/connections/{PROVIDER}/apps/{cal}"), Some(&json!({ "key": "API_KEY", "approval": "another account" })))?;
    s.ok("an approval for a different connection is refused", stale_account.status == 409, &stale_account);

    // Valid grant: single-account provider -> owned private app.
    let grant = api.signed(&ada, "PUT", &format!("/api/connections/{PROVIDER}/apps/{cal}"), Some(&json!({ "key": "API_KEY", "approval": shown["approval"] })))?;
    let listed = api.signed(&ada, "GET", &format!("/api/connections/lends?app={cal}&provider={PROVIDER}"), None)?;
    s.ok(
        "owner lends a connected account to an owned private app; grant and list return metadata with no token",
        grant.status == 200
            && grant.body["app"] == cal
            && grant.body["key"] == "API_KEY"
            && grant.body["provider"] == PROVIDER
            && grant.body["account"].is_null()
            && grant.body["accountLabel"] == "ada-cal@oauth.test"
            && grant.body["grantedAt"].as_i64().is_some_and(|t| t > 0)
            && !grant.text.contains("pipes_")
            && listed.status == 200
            && listed.body["lends"].as_array().is_some_and(|l| l.len() == 1 && l[0]["app"] == cal && l[0]["key"] == "API_KEY")
            && !listed.text.contains("pipes_"),
        format!("{grant}; {listed}"),
    );

    // Live job.fetch through the lent connected account: token sent to authorized host AND redacted in app response.
    let seen_before = s.upstream.seen().len();
    let ran = spell(api, &ada, &cal, "cl-valid", "https://oauth.test/v1/me")?;
    let minted_oauth = s.workos.tokens(PROVIDER).last().cloned().unwrap_or_default();
    let seen = s.upstream.seen();
    let last_seen = seen.last().cloned().unwrap_or_default();
    let out_text = ran["output"]["text"].as_str().unwrap_or("");
    s.ok(
        "job.fetch fills the lent connected account token to its authorized host and redacts the echoed token back to {{API_KEY}}",
        ran["status"] == "succeeded"
            && seen.len() == seen_before + 1
            && !minted_oauth.is_empty()
            && last_seen["host"] == "oauth.test"
            && last_seen["auth"]["authorization"] == format!("Bearer {minted_oauth}")
            && out_text.contains("Bearer {{API_KEY}}")
            && !out_text.contains(&minted_oauth)
            && !ran.to_string().contains(&minted_oauth),
        json!({ "run": ran, "seen": last_seen }),
    );

    // Owner's own agent acting for the owner can run the app's job too.
    let agent_start = api.signed(&ada_agent, "POST", &format!("/api/f/{cal}/ops/spell?for={ada_id}"), Some(&json!({ "id": "cl-agent", "input": { "url": "https://oauth.test/v1/me" } })))?;
    anyhow::ensure!(agent_start.status == 200, "agent start spell: {agent_start}");
    let agent_ran = settle(api, &ada, &cal, started(&agent_start), &["succeeded", "held"], Duration::from_secs(40));
    s.ok(
        "the owner's own agent acting for the owner can run the lent app's job",
        agent_ran["status"] == "succeeded" && s.upstream.seen().len() == seen_before + 2,
        &agent_ran,
    );

    // Egress and placement checks: wrong host & URL query smuggling refused without hitting upstream.
    let seen_now = s.upstream.seen().len();
    let bad_host = spell(api, &ada, &cal, "cl-bad-host", "https://evil.example.com/v1/me")?;
    let bad_place = spell(api, &ada, &cal, "cl-bad-place", "https://oauth.test/v1/me?leak={{API_KEY}}")?;
    s.ok(
        "unauthorized host and disallowed URL placement are refused without sending any upstream call",
        bad_host["status"] == "held"
            && bad_host["error"].as_str().is_some_and(|e| e.contains("authorized host"))
            && bad_place["status"] == "held"
            && bad_place["error"].as_str().is_some_and(|e| e.contains("cannot be placed"))
            && s.upstream.seen().len() == seen_now,
        json!({ "badHost": bad_host, "badPlace": bad_place }),
    );

    // Access control refusals: non-owner, agent caller, non-connection provider, non-app fragment.
    let by_bob = api.signed(&bob, "PUT", &format!("/api/connections/{PROVIDER}/apps/{cal}"), Some(&json!({ "key": "API_KEY" })))?;
    let by_agent_list = api.signed(&ada_agent, "GET", "/api/connections/lends", None)?;
    let by_agent_put = api.signed(&ada_agent, "PUT", &format!("/api/connections/{PROVIDER}/apps/{cal}"), Some(&json!({ "key": "API_KEY" })))?;
    let operator_prov = api.signed(&ada, "PUT", &format!("/api/connections/perplexity/apps/{cal}"), Some(&json!({ "key": "API_KEY" })))?;
    let chat_name = s.named(api, &ada, "cal-chat")?;
    let made_chat = api.create_with(&ada, json!({ "name": chat_name, "template": "chat" }))?;
    anyhow::ensure!(made_chat.status == 200, "create chat fragment: {made_chat}");
    s.owned(&made_chat.body, &ada);
    let to_chat = api.signed(&ada, "PUT", &format!("/api/connections/{PROVIDER}/apps/{chat_name}"), Some(&json!({ "key": "API_KEY" })))?;
    s.ok(
        "non-owner, agent, non-connection provider, and non-app fragment are refused",
        by_bob.status == 403
            && by_agent_list.status == 403
            && by_agent_put.status == 403
            && operator_prov.status == 400
            && to_chat.status == 403,
        format!("bob={by_bob}; agent_list={by_agent_list}; agent_put={by_agent_put}; op={operator_prov}; chat={to_chat}"),
    );

    // Sharing boundary: link visibility blocks both use and new grant (`unshare_first`); restoring members restores use.
    anyhow::ensure!(api.signed(&ada, "PUT", &format!("/api/f/{cal}/visibility"), Some(&json!({ "visibility": "link" })))?.status == 200);
    let shared_run = spell(api, &ada, &cal, "cl-link", "https://oauth.test/v1/me")?;
    let shared_grant = api.signed(&ada, "PUT", &format!("/api/connections/{PROVIDER}/apps/{cal}"), Some(&json!({ "key": "OTHER_KEY" })))?;
    make_private(api, &ada, &cal)?;
    let unshared_run = spell(api, &ada, &cal, "cl-unshared", "https://oauth.test/v1/me")?;
    s.ok(
        "sharing by link blocks both lend use and new grants (unshare_first); making it private again restores use",
        shared_run["status"] == "held"
            && shared_grant.status == 403
            && shared_grant.body["reason"] == "unshare_first"
            && unshared_run["status"] == "succeeded",
        json!({ "sharedRun": shared_run, "sharedGrant": shared_grant.body, "unsharedRun": unshared_run }),
    );

    // Guest viewer member blocks use and grant; removing a viewer who wrote nothing restores use.
    anyhow::ensure!(api.share(&cal, &bob_id, "viewer")?.status == 200);
    let member_run = spell(api, &ada, &cal, "cl-member", "https://oauth.test/v1/me")?;
    let member_grant = api.signed(&ada, "PUT", &format!("/api/connections/{PROVIDER}/apps/{cal}"), Some(&json!({ "key": "OTHER_KEY" })))?;
    anyhow::ensure!(api.signed(&ada, "DELETE", &format!("/api/f/{cal}/members/{bob_id}"), None)?.status == 200);
    let viewer_gone_run = spell(api, &ada, &cal, "cl-viewer-gone", "https://oauth.test/v1/me")?;
    s.ok(
        "adding a guest viewer blocks lend use and grant; removing them restores use",
        member_run["status"] == "held"
            && member_grant.status == 403
            && member_grant.body["reason"] == "unshare_first"
            && viewer_gone_run["status"] == "succeeded",
        json!({ "memberRun": member_run, "memberGrant": member_grant.body, "after": viewer_gone_run }),
    );

    // `OthersWrote`: once another editor writes a file, both use AND grant stay refused even after removing them.
    anyhow::ensure!(api.share(&cal, &bob_id, "editor")?.status == 200);
    let bob_wrote = api.signed(&bob, "POST", &format!("/api/f/{cal}/files"), Some(&json!({ "files": [{ "path": "site/bob.txt", "text": "bob\n" }] })))?;
    anyhow::ensure!(bob_wrote.status == 200, "bob wrote file: {bob_wrote}");
    anyhow::ensure!(api.signed(&ada, "DELETE", &format!("/api/f/{cal}/members/{bob_id}"), None)?.status == 200);
    let wrote_run = spell(api, &ada, &cal, "cl-others-wrote", "https://oauth.test/v1/me")?;
    let wrote_grant = api.signed(&ada, "PUT", &format!("/api/connections/{PROVIDER}/apps/{cal}"), Some(&json!({ "key": "OTHER_KEY" })))?;
    s.ok(
        "once someone else edited the app (OthersWrote), both lend use and new grants are refused even after they leave",
        wrote_run["status"] == "held"
            && wrote_run["error"].as_str().is_some_and(|e| e.contains("someone else"))
            && wrote_grant.status == 403
            && wrote_grant.body["message"].as_str().is_some_and(|e| e.contains("someone else")),
        json!({ "run": wrote_run, "grant": wrote_grant.body }),
    );

    // Mutual exclusion with Vault secret lends (both directions -> 409).
    let (excl, _) = jobs_fragment(s, api, &ada, "cal-excl", |_| {})?;
    make_private(api, &ada, &excl)?;
    let vault_set = api.signed(
        &ada,
        "PUT",
        "/api/vault/lends-clash",
        Some(&json!({ "value": "sk-vault-clash", "hosts": ["oauth.test"], "agents": [], "apps": [{ "app": excl, "key": "API_KEY" }] })),
    )?;
    let conn_clash = api.signed(&ada, "PUT", &format!("/api/connections/{PROVIDER}/apps/{excl}"), Some(&json!({ "key": "API_KEY" })))?;
    let (excl2, _) = jobs_fragment(s, api, &ada, "cal-excl2", |_| {})?;
    make_private(api, &ada, &excl2)?;
    let conn_first = api.signed(&ada, "PUT", &format!("/api/connections/{PROVIDER}/apps/{excl2}"), Some(&json!({ "key": "API_KEY" })))?;
    let vault_clash = api.signed(
        &ada,
        "PUT",
        "/api/vault/lends-clash2",
        Some(&json!({ "value": "sk-vault-clash2", "hosts": ["oauth.test"], "agents": [], "apps": [{ "app": excl2, "key": "API_KEY" }] })),
    )?;
    s.ok(
        "Vault secret lends and connected-account lends are mutually exclusive on (app, key) with 409 in both directions",
        vault_set.status == 200 && conn_clash.status == 409 && conn_first.status == 200 && vault_clash.status == 409,
        format!("vault={vault_set}; conn_clash={conn_clash}; conn_first={conn_first}; vault_clash={vault_clash}"),
    );

    // Direct revocation & idempotent replay.
    let del1 = api.signed(&ada, "DELETE", &format!("/api/connections/{PROVIDER}/apps/{excl2}/API_KEY"), None)?;
    let del2 = api.signed(&ada, "DELETE", &format!("/api/connections/{PROVIDER}/apps/{excl2}/API_KEY"), None)?;
    let after_del = spell(api, &ada, &excl2, "cl-after-del", "https://oauth.test/v1/me")?;
    s.ok(
        "revoking a lend takes effect immediately and replaying DELETE is idempotent",
        del1.status == 200 && del1.body["removed"] == true && del2.status == 200 && del2.body["removed"] == false && after_del["status"] == "held",
        format!("del1={del1}; del2={del2}; run={after_del}"),
    );

    // Multi-account (`e2e-several`): exact account selection + disconnecting one keeps the other's lend alive.
    let (multi_app, _) = jobs_fragment(s, api, &ada, "cal-multi", |_| {})?;
    make_private(api, &ada, &multi_app)?;
    let no_acc = api.signed(&ada, "PUT", &format!("/api/connections/{SEVERAL}/apps/{multi_app}"), Some(&json!({ "key": "API_KEY" })))?;
    let bad_acc = api.signed(&ada, "PUT", &format!("/api/connections/{SEVERAL}/apps/{multi_app}"), Some(&json!({ "key": "API_KEY", "account": "data_installation_nope" })))?;
    let work_grant = api.signed(&ada, "PUT", &format!("/api/connections/{SEVERAL}/apps/{multi_app}"), Some(&json!({ "key": "API_KEY", "account": work_id })))?;
    let work_run = spell(api, &ada, &multi_app, "cl-work", &format!("https://{SEVERAL_HOST}/v1/events"))?;
    let work_tok = s.workos.tokens(SEVERAL).last().cloned().unwrap_or_default();
    s.ok(
        "multi-account provider requires an exact owned account id and vends that account's token alone",
        no_acc.status == 400
            && bad_acc.status == 404
            && work_grant.status == 200
            && work_grant.body["account"] == work_id
            && work_grant.body["accountLabel"] == "work-cal@oauth.test"
            && work_run["status"] == "succeeded"
            && !work_tok.is_empty()
            && s.workos.token_account(&work_tok).as_deref() == Some(work_id.as_str()),
        json!({ "noAcc": no_acc.status, "badAcc": bad_acc.status, "grant": work_grant.body, "run": work_run }),
    );
    // Disconnect home_id -> work_id's lend stays alive!
    let off_home = shell_with(api, &ada_session, "DELETE", &format!("/api/connections/{SEVERAL}?account={home_id}"), None)?;
    let still_work = spell(api, &ada, &multi_app, "cl-still-work", &format!("https://{SEVERAL_HOST}/v1/events"))?;
    // Disconnect work_id -> work_id's lend is immediately revoked!
    let off_work = shell_with(api, &ada_session, "DELETE", &format!("/api/connections/{SEVERAL}?account={work_id}"), None)?;
    let after_off = spell(api, &ada, &multi_app, "cl-after-off", &format!("https://{SEVERAL_HOST}/v1/events"))?;
    let lends_after_off = api.signed(&ada, "GET", &format!("/api/connections/lends?app={multi_app}"), None)?;
    s.ok(
        "disconnecting another account leaves the lent account working; disconnecting the lent account revokes its lend immediately",
        off_home.status == 200
            && still_work["status"] == "succeeded"
            && off_work.status == 200
            && after_off["status"] == "held"
            && lends_after_off.body["lends"] == json!([]),
        json!({ "offHome": off_home.status, "stillWork": still_work["status"], "offWork": off_work.status, "afterOff": after_off, "lends": lends_after_off.body }),
    );

    // CLI: `fragment connection lend | lends | unlend`
    let cli_home = s.dir("conn-lends-cli");
    login_cli_as(s, api, &cli_home, &ada_session)?;
    let cli_lend = s.cli_json(api, &cli_home, &["connection", "lend", PROVIDER, &excl2, "API_KEY", "--json"])?;
    let cli_list = s.cli(api, &cli_home, &["connection", "lends", "--app", &excl2]);
    let cli_list_text = String::from_utf8_lossy(&cli_list.stdout).into_owned();
    let cli_unlend = s.cli_json(api, &cli_home, &["connection", "unlend", PROVIDER, &excl2, "API_KEY", "--json"])?;
    s.ok(
        "CLI lends, lists, and unlends connected accounts cleanly without printing tokens",
        cli_lend["app"] == excl2
            && cli_lend["key"] == "API_KEY"
            && cli_list.status.success()
            && cli_list_text.contains(&excl2)
            && cli_list_text.contains("API_KEY")
            && !cli_list_text.contains("pipes_")
            && cli_unlend["removed"] == true,
        json!({ "lend": cli_lend, "list": cli_list_text, "unlend": cli_unlend }),
    );

    // Restart persistence + replacement app (new `life`) must NOT inherit old grant.
    let (life_app, first_life) = jobs_fragment(s, api, &ada, "cal-life", |_| {})?;
    make_private(api, &ada, &life_app)?;
    let life_grant = api.signed(&ada, "PUT", &format!("/api/connections/{PROVIDER}/apps/{life_app}"), Some(&json!({ "key": "API_KEY" })))?;
    anyhow::ensure!(life_grant.status == 200, "grant on life_app: {life_grant}");

    s.stop()?;
    let api = s.start(false)?;
    let after_restart = spell(&api, &ada, &life_app, "cl-restart", "https://oauth.test/v1/me")?;
    let listed_restart = api.signed(&ada, "GET", &format!("/api/connections/lends?app={life_app}"), None)?;
    s.ok(
        "connected-account lends survive a restart and continue filling fetches",
        after_restart["status"] == "succeeded" && listed_restart.body["lends"].as_array().is_some_and(|l| l.len() == 1),
        json!({ "run": after_restart, "listed": listed_restart.body }),
    );

    // Delete `life_app` and recreate with the exact same name -> new `npub` (life) must NOT inherit the old lend!
    let deleted = api.signed(&ada, "DELETE", &format!("/api/f/{life_app}"), None)?;
    let remade = s.create(&api, &ada, &life_app)?;
    ship(s, &remade, JOBS_APP, JOBS_JSON);
    make_private(&api, &ada, &life_app)?;
    let remade_run = spell(&api, &ada, &life_app, "cl-remade", "https://oauth.test/v1/me")?;
    let fresh_grant = api.signed(&ada, "PUT", &format!("/api/connections/{PROVIDER}/apps/{life_app}"), Some(&json!({ "key": "API_KEY" })))?;
    let fresh_run = spell(&api, &ada, &life_app, "cl-fresh", "https://oauth.test/v1/me")?;
    s.ok(
        "deleting and recreating an app under the same name (new life) does not inherit the old lend; a fresh grant works",
        deleted.status == 200
            && remade["npub"] != first_life["npub"]
            && remade_run["status"] == "held"
            && fresh_grant.status == 200
            && fresh_run["status"] == "succeeded",
        json!({ "deleted": deleted.status, "remadeRun": remade_run, "freshRun": fresh_run }),
    );

    // Two accounts on the multi-account provider again, for its lend picker in Chrome.
    connect_one(&api, &ada_session, SEVERAL, "work-cal", "write", false)?;
    connect_one(&api, &ada_session, SEVERAL, "home-cal", "write", true)?;

    // Real Chrome check of Settings -> Connections -> provider sheet -> Apps lend/revoke UI.
    if let Some(mut b) = s.browser()? {
        let wait = Duration::from_secs(30);
        b.set_cookie(&api.base, "fragment_session", &ada_session)?;
        let page = b.open(&format!("{}/settings", api.base))?;
        let card = format!("#settings-connections [data-provider={PROVIDER:?}]");
        let ready = b.until(&page, &format!("document.querySelector('{card}')?.dataset.state === 'connected'"), wait);
        if ready {
            b.eval(&page, &format!("document.querySelector('{card} [data-action=open]')?.click()"))?;
            let opened = b.until(&page, &format!("document.querySelector('{card} dialog.provider-sheet')?.open && !!document.querySelector('{card} .provider-app-lends')"), wait);
            let before_ui = b.eval(
                &page,
                &format!(
                    "(() => {{ const root = document.querySelector('{card} .provider-app-lends'); if (!root) return null; return {{ lends: [...root.querySelectorAll('.provider-app-lend')].map((r) => r.textContent), apps: [...root.querySelectorAll('.provider-lend-pick option')].map((o) => o.value), note: root.querySelector('p.muted')?.textContent ?? '' }}; }})()"
                ),
            )?;
            if let Ok(dir) = std::env::var("FRAGMENT_FIN1101_SHOTS") {
                let dir = std::path::PathBuf::from(dir);
                std::fs::create_dir_all(&dir)?;
                for (name, w, h, mobile, scheme) in [
                    ("settings-lends-1280-light.png", 1280, 900, false, "light"),
                    ("settings-lends-1280-dark.png", 1280, 900, false, "dark"),
                    ("settings-lends-390-light.png", 390, 844, true, "light"),
                    ("settings-lends-390-dark.png", 390, 844, true, "dark"),
                ] {
                    b.viewport(&page, w, h, mobile)?;
                    b.color_scheme(&page, scheme)?;
                    let _ = b.eval(&page, "new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))");
                    b.screenshot(&page, &dir.join(name))?;
                }
                b.viewport(&page, 1280, 900, false)?;
                b.color_scheme(&page, "light")?;
            }
            // No app is chosen for the person, Lend waits for one, and the
            // key's default name is whole at a desktop's and a phone's width.
            let form_js = format!("document.querySelector('{card} .provider-lend-form')");
            let unchosen_js = format!("(() => {{ const f = {form_js}; const k = f.querySelector('.provider-lend-key'); return {{ app: f.querySelector('.provider-lend-pick').value, lendDisabled: f.querySelector('[data-action=lend]').disabled, key: k.value, keyWhole: k.scrollWidth <= k.clientWidth, formFits: f.scrollWidth <= f.clientWidth }}; }})()");
            let unchosen = b.eval(&page, &unchosen_js)?;
            b.viewport(&page, 390, 844, true)?;
            let _ = b.eval(&page, "new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))");
            let unchosen_phone = b.eval(&page, &unchosen_js)?;
            b.viewport(&page, 1280, 900, false)?;
            s.ok(
                "the lend form chooses no app for the person (Lend waits), and the key's default name is whole at 1280 and 390",
                unchosen["app"] == "" && unchosen["lendDisabled"] == true && unchosen["keyWhole"] == true && unchosen_phone["keyWhole"] == true && unchosen_phone["formFits"] == true,
                json!({ "desktop": unchosen, "phone": unchosen_phone }),
            );
            // Grant a lend to `excl2` as `CAL_TOKEN` directly from Settings UI.
            b.eval(
                &page,
                &format!(
                    "(() => {{ window.__lendHold = new Promise((r) => {{ window.__lendRelease = r; }}); const real = window.fetch; window.fetch = async (u, o) => {{ if ((o?.method ?? 'GET') === 'PUT' && String(u).includes('/apps/')) await window.__lendHold; return real(u, o); }}; const f = {form_js}; const pick = f.querySelector('.provider-lend-pick'); pick.value = {excl2:?}; pick.dispatchEvent(new Event('change')); const k = f.querySelector('.provider-lend-key'); k.value = 'CAL_TOKEN'; k.dispatchEvent(new Event('input')); f.querySelector('[data-action=lend]').click(); }})()"
                ),
            )?;
            // the lend held in flight: editing the form does not open a second one
            let in_flight = b.eval(
                &page,
                &format!("(() => {{ const f = {form_js}; const k = f.querySelector('.provider-lend-key'); k.value = 'CAL_TOKEN_2'; k.dispatchEvent(new Event('input')); f.querySelector('.provider-lend-pick').dispatchEvent(new Event('change')); return {{ lendDisabled: f.querySelector('[data-action=lend]').disabled }}; }})()"),
            )?;
            b.eval(&page, "(window.__lendRelease?.(), true)")?;
            s.ok("a lend in flight cannot be sent again by editing the form", in_flight["lendDisabled"] == true, &in_flight);
            let lent_ui = b.until(&page, &format!("!!document.querySelector('{card} [data-action=unlend][data-app={excl2:?}][data-key=CAL_TOKEN]')"), wait);
            // Revoke `CAL_TOKEN` directly from Settings UI.
            b.eval(&page, &format!("document.querySelector('{card} [data-action=unlend][data-app={excl2:?}][data-key=CAL_TOKEN]')?.click()"))?;
            let revoked_ui = b.until(&page, &format!("document.querySelector('{card} dialog.provider-sheet')?.open && !document.querySelector('{card} [data-action=unlend][data-app={excl2:?}][data-key=CAL_TOKEN]')"), wait);
            let after_api = api.signed(&ada, "GET", &format!("/api/connections/lends?app={excl2}"), None)?;
            let life_label = life_app.split("--").next().unwrap_or(&life_app);
            let note_ok = before_ui["note"]
                .as_str()
                .is_some_and(|n| n.contains("E2e Oauth") && !n.contains("undefined"));
            s.ok(
                "Settings -> Connections sheet shows active app lends, lends to an owned private app, and revokes it in real Chrome",
                opened
                    && note_ok
                    && before_ui["lends"].as_array().is_some_and(|l| l.iter().any(|x| x.as_str().is_some_and(|t| t.contains(life_label) && t.contains("{{API_KEY}}"))))
                    && before_ui["apps"].as_array().is_some_and(|a| a.iter().any(|x| x == &excl2))
                    && lent_ui
                    && revoked_ui
                    && after_api.body["lends"] == json!([]),
                json!({ "opened": opened, "before": before_ui, "lentUi": lent_ui, "revokedUi": revoked_ui, "afterApi": after_api.body }),
            );
        } else {
            s.ok("Settings -> Connections shows connected provider in real Chrome", false, "card never reached connected state");
        }

        // The multi-account provider's lend picker at a phone's width: both
        // accounts offered, nothing chosen for the person, nothing off the edge.
        let several_card = format!("#settings-connections [data-provider={SEVERAL:?}]");
        b.reload(&page)?;
        let several_ready = b.until(&page, &format!("document.querySelector('{several_card}')?.dataset.state === 'connected'"), wait);
        b.eval(&page, &format!("document.querySelector('{several_card} [data-action=open]')?.click()"))?;
        let several_open = b.until(&page, &format!("document.querySelector('{several_card} dialog.provider-sheet')?.open && !!document.querySelector('{several_card} .provider-lend-form')"), wait);
        let shots = s.dir("conn-lends");
        let extra = std::env::var("FRAGMENT_FIN1101_SHOTS").ok().map(std::path::PathBuf::from);
        let picker_js = format!("(() => {{ const f = document.querySelector('{several_card} .provider-lend-form'); if (!f) return null; f.scrollIntoView({{ block: 'center' }}); const picks = [...f.querySelectorAll('.provider-lend-pick')]; const acc = picks.find((p) => p.getAttribute('aria-label') === 'Connected account'); const k = f.querySelector('.provider-lend-key'); return {{ app: picks[0]?.value, selected: acc?.value, accounts: acc ? [...acc.options].map((o) => o.textContent) : [], keyWhole: k.scrollWidth <= k.clientWidth, formFits: f.scrollWidth <= f.clientWidth && f.getBoundingClientRect().right <= innerWidth }}; }})()");
        let mut picker = json!(null);
        for (name, w, h, mobile, scheme) in [
            ("settings-lends-several-1280-light.png", 1280, 900, false, "light"),
            ("settings-lends-several-1280-dark.png", 1280, 900, false, "dark"),
            ("settings-lends-several-390-light.png", 390, 844, true, "light"),
            ("settings-lends-several-390-dark.png", 390, 844, true, "dark"),
        ] {
            b.viewport(&page, w, h, mobile)?;
            b.color_scheme(&page, scheme)?;
            let _ = b.eval(&page, "new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))");
            picker = b.eval(&page, &picker_js)?;
            b.screenshot(&page, &shots.join(name))?;
            if let Some(dir) = &extra {
                std::fs::create_dir_all(dir)?;
                std::fs::copy(shots.join(name), dir.join(name))?;
            }
        }
        b.viewport(&page, 1280, 900, false)?;
        b.color_scheme(&page, "light")?;
        let accounts = picker["accounts"].as_array().cloned().unwrap_or_default();
        s.ok(
            "a multi-account provider's lend form offers each connected account and fits a phone's width, no app chosen for the person",
            several_ready
                && several_open
                && picker["app"] == ""
                && picker["selected"] == ""
                && accounts.iter().any(|a| a == "work-cal@oauth.test")
                && accounts.iter().any(|a| a == "home-cal@oauth.test")
                && picker["keyWhole"] == true
                && picker["formFits"] == true,
            &picker,
        );
        b.close(page)?;
    }

    // Replacing a single account through sign-in needs no DELETE.
    let old = row(&api, &ada_session, PROVIDER)?;
    let (url, cookie, _) = granting_at(&api, &ada_session, PROVIDER, "replacement", None, "read")?;
    let switched = back(&api, &url, Some(&ada_session), Some(&cookie))?;
    let previous = spell(&api, &ada, &life_app, "cl-replaced", "https://oauth.test/v1/me")?;
    let stale = api.signed(&ada, "PUT", &format!("/api/connections/{PROVIDER}/apps/{life_app}"), Some(&json!({ "key": "API_KEY", "approval": old["approval"] })))?;
    s.ok("replacing a single account invalidates both its prior lend and a pending approval",
        switched.status == 200 && previous["status"] == "held" && stale.status == 409, json!([switched.status, previous, stale.status]));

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
