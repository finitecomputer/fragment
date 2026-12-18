//! Two independent browser cookie jars and two people, against real workerd
//! and only local OAuth/Pipes fakes. No provider grants or tokens are real.
use anyhow::{Context, Result};
use fragment_nip98::Keys;
use serde_json::json;
use crate::{Suite, Need, api::{Api, Call, Reply}};

mod lends;
mod several;

const PROVIDER: &str = "e2e-oauth";

/// A connect begun as the person picks it read only.
fn begin(api: &Api, session: &str, provider: &str) -> Result<Reply> {
    begin_as(api, session, provider, json!({ "access": "read" }))
}

/// A connect begun with `body` (the access picked, and what else it asks).
pub(super) fn begin_as(api: &Api, session: &str, provider: &str, body: serde_json::Value) -> Result<Reply> {
    shell_with(api, session, "POST", &format!("/api/connections/{provider}/authorize"), Some(&body))
}

/// A call from the shell, signed in by its session.
fn shell(api: &Api, session: &str, method: &'static str, path: &str) -> Result<Reply> {
    shell_with(api, session, method, path, None)
}

/// `shell`'s, with a JSON body.
pub(super) fn shell_with(api: &Api, session: &str, method: &'static str, path: &str, body: Option<&serde_json::Value>) -> Result<Reply> {
    api.call(Call { method, url: format!("{}{path}", api.base), cookie: Some(format!("fragment_session={session}")),
        body: body.map(|b| b.to_string().into_bytes()), content_type: body.map(|_| "application/json"),
        extra: vec![("x-fragment-shell", "1".into()), ("sec-fetch-site", "same-origin".into()), ("origin", api.base.clone())], ..Call::default() })
}

/// `provider`'s row in the person's `GET /api/connections`.
pub(super) fn row(api: &Api, session: &str, provider: &str) -> Result<serde_json::Value> {
    let r = shell(api, session, "GET", "/api/connections")?;
    anyhow::ensure!(r.status == 200, "list connections: {r}");
    Ok(r.body["providers"].as_array().and_then(|l| l.iter().find(|p| p["provider"] == provider)).cloned().unwrap_or_default())
}

/// `provider`'s state in the person's `GET /api/connections`.
fn listed(api: &Api, session: &str, provider: &str) -> Result<serde_json::Value> {
    Ok(row(api, session, provider)?["state"].clone())
}

fn pending(api: &Api, session: &str, account: &str) -> Result<(String, String, String)> {
    granting(api, session, account, None)
}

/// An attempt through the provider's consent, as `pending`, where the
/// person leaves only `grant`'s boxes ticked (of the scopes asked for).
fn granting(api: &Api, session: &str, account: &str, grant: Option<&str>) -> Result<(String, String, String)> {
    granting_as(api, session, account, grant, "read")
}

/// `granting`'s, the person picking `access` (`read` or `write`).
fn granting_as(api: &Api, session: &str, account: &str, grant: Option<&str>, access: &str) -> Result<(String, String, String)> {
    granting_at(api, session, PROVIDER, account, grant, access)
}

/// `granting_as`'s, at `provider`.
pub(super) fn granting_at(api: &Api, session: &str, provider: &str, account: &str, grant: Option<&str>, access: &str) -> Result<(String, String, String)> {
    let r = begin_as(api, session, provider, json!({ "access": access }))?;
    anyhow::ensure!(r.status == 200, "begin connection: {r}");
    let cookie = r.cookies().into_iter().find(|c| c.starts_with("fragment_connection=")).context("connection cookie")?;
    let mut to = reqwest::Url::parse(r.body["url"].as_str().context("authorize URL")?)?;
    let state = to.query_pairs().find(|(k, _)| k == "state").context("state")?.1.into_owned();
    to.query_pairs_mut().append_pair("account", account);
    if let Some(grant) = grant {
        to.query_pairs_mut().append_pair("grant", grant);
    }
    let consent = api.external(to.as_str())?;
    anyhow::ensure!(consent.status == 302, "fake consent: {consent}");
    Ok((consent.header("location"), cookie, state))
}

pub(super) fn back(api: &Api, url: &str, session: Option<&str>, cookie: Option<&str>) -> Result<Reply> {
    let mut cookies = vec![];
    if let Some(s) = session { cookies.push(format!("fragment_session={s}")); }
    if let Some(c) = cookie { cookies.push(c.to_string()); }
    api.call(Call { method: "GET", url: url.into(), cookie: Some(cookies.join("; ")), ..Call::default() })
}

/// The access a person picks as they connect (docs/pipes-browser-binding.md,
/// Access): never assumed; read and write asks the provider for its own
/// scopes, and the list says it; a grant of read and write with every
/// write scope unticked is said read only, as the grant holds it. The
/// person's account is left connected read only, all of it granted.
fn access_picked(s: &mut Suite, api: &Api, a: &str) -> Result<()> {
    let counts = s.workos.connection_counts();
    let mut refusals = vec![];
    for body in [json!({}), json!({ "add": true }), json!({ "access": "admin" }), json!({ "access": "Write" }), json!({ "access": null })] {
        let r = begin_as(api, a, PROVIDER, body.clone())?;
        refusals.push((body, r.status, r.body["message"].clone()));
    }
    let none = shell(api, a, "POST", &format!("/api/connections/{PROVIDER}/authorize"))?;
    refusals.push((json!(null), none.status, none.body["message"].clone()));
    s.ok("a connect names the access its person picked: none, or one not offered, is refused (400) before any provider is asked",
        refusals.iter().all(|(_, status, _)| *status == 400) && s.workos.connection_counts() == counts, json!(refusals));
    let r = begin_as(api, a, PROVIDER, json!({ "access": "write" }))?;
    let asked = reqwest::Url::parse(r.body["url"].as_str().unwrap_or("http://none.invalid/"))?.query_pairs().find(|(k, _)| k == "scope").map(|(_, v)| v.into_owned()).unwrap_or_default();
    s.ok("read and write asks the provider for its own scopes: read only's and the write one", r.status == 200 && asked == "mail.read files.read mail.send openid", &asked);
    let (wrote, cookie, _) = granting_as(api, a, "partial-a", None, "write")?;
    let r = back(api, &wrote, Some(a), Some(&cookie))?;
    let listed = row(api, a, PROVIDER)?;
    s.ok("connected read and write, Pipes holds its scopes and the list says read and write, nothing missing",
        r.status == 200 && s.workos.scopes("connection-a@e2e.test", PROVIDER) == ["mail.read", "files.read", "mail.send", "openid"] && listed["access"] == "write" && listed["missing"] == json!([]), &listed);
    let (unticked, cookie, _) = granting_as(api, a, "partial-a", Some("mail.read files.read openid"), "write")?;
    let r = back(api, &unticked, Some(a), Some(&cookie))?;
    let listed = row(api, a, PROVIDER)?;
    s.ok("read and write with its write scope unticked is said read only, as the grant holds it, with nothing missing of read only",
        r.status == 200 && listed["access"] == "read" && listed["missing"] == json!([]) && listed["granted"] == json!(["mail.read", "files.read", "openid"]), &listed);
    // the callback checks the grant against the access picked, kept by its
    // pending row: a grant of read and write's own scope alone is no grant
    // of read only's (which would refuse it as no-scopes)
    let (only_write, cookie, _) = granting_as(api, a, "partial-a", Some("mail.send"), "write")?;
    let r = back(api, &only_write, Some(a), Some(&cookie))?;
    let listed = row(api, a, PROVIDER)?;
    s.ok("a grant of read and write's write scope alone connects as asked: read and write, read only's scopes missing",
        r.status == 200 && listed["access"] == "write" && listed["granted"] == json!(["mail.send"]) && listed["missing"] == json!(["mail.read", "files.read"]), &listed);
    let (all, cookie, _) = granting(api, a, "partial-a", None)?;
    let r = back(api, &all, Some(a), Some(&cookie))?;
    anyhow::ensure!(r.status == 200, "connected read only again for the checks after: {r}");
    Ok(())
}

fn refused(r: &Reply, word: &str) -> bool { r.status == 303 && r.header("location").ends_with(&format!("?refused={word}")) }

/// A row whose client authenticates with HTTP Basic (`client_auth`: RFC
/// 6749 §2.3.1, as Zoom's, Airtable's, Xero's and Notion's token endpoints
/// ask), through the stand-in provider's client that takes its header
/// alone (`fragment_fakes::workos::BASIC_CLIENT`: it refuses a secret in
/// the body, and a revocation its client does not authenticate). A person
/// connects and disconnects there as at any other connection.
fn basic_client(s: &mut Suite, api: &Api) -> Result<()> {
    let provider = crate::BASIC_CONNECTION;
    let email = "connection-basic@e2e.test";
    let session = api.sign_in(email)?;
    let counts = s.workos.connection_counts();
    let (url, cookie, _) = granting_at(api, &session, provider, "basic-a", None, "read")?;
    let r = back(api, &url, Some(&session), Some(&cookie))?;
    let listed = row(api, &session, provider)?;
    s.ok("a connection whose client authenticates with HTTP Basic connects: its code exchanged with the header alone, its grant imported as any other's",
        r.status == 200 && listed["state"] == "connected" && listed["account"] == "basic-a@oauth.test" && listed["access"] == "read"
            && s.workos.connection_counts() == (counts.0 + 1, counts.1 + 1, counts.2) && s.workos.scopes(email, provider) == fragment_fakes::workos::CONNECTION_SCOPES,
        format!("callback {r}; listed {listed}"));
    let (revoked, deleted) = (s.workos.revoked().len(), s.workos.deleted().len());
    let off = shell(api, &session, "DELETE", &format!("/api/connections/{provider}"))?;
    let minted = s.workos.tokens(provider).last().cloned().unwrap_or_default();
    s.ok("and its disconnect revokes the grant with the same header, then deletes the account at Pipes",
        off.status == 200 && off.body["revoked"] == true && off.body["state"] == "not_connected" && !minted.is_empty()
            && s.workos.revoked().len() == revoked + 1 && s.workos.revoked().last() == Some(&minted)
            && s.workos.deleted().len() == deleted + 1 && !s.workos.holds(email, provider),
        &off);
    Ok(())
}

/// A row whose provider asks for its person's scopes and answers their
/// grant as Slack does for a user token (`format`: `user_scope`,
/// comma-joined; the grant under `authed_user`, beside its app and team),
/// offering read only alone, through the stand-in provider's Slack-shaped
/// client (`fragment_fakes::workos::SLACK_CLIENT`: it refuses a `scope`,
/// its bot's, and answers its refusals 200, `ok: false`). Valid: read only
/// connects, imported with the read scopes it granted and no label (no ID
/// token); a disconnect deletes the account at Pipes and revokes nothing
/// (the row names no revocation). Invalid: read and write is refused (400)
/// before asking the provider, and a code Slack refuses (`ok: false`, HTTP
/// 200) imports nothing.
fn slack_shaped(s: &mut Suite, api: &Api) -> Result<()> {
    let provider = crate::SLACK_SHAPED;
    let email = "connection-slack@e2e.test";
    let session = api.sign_in(email)?;
    let counts = s.workos.connection_counts();
    let refused_write = begin_as(api, &session, provider, json!({ "access": "write" }))?;
    let listed = row(api, &session, provider)?;
    s.ok("a read-only connection refuses read and write (400) before asking the provider, and lists read alone",
        refused_write.status == 400 && listed["accesses"] == json!(["read"]) && s.workos.connection_counts() == counts,
        format!("write {refused_write}; listed {listed}"));
    let (url, cookie, _) = granting_at(api, &session, provider, "slack-a", None, "read")?;
    let spoiled = url.replacen("code=", "code=x", 1);
    let r = back(api, &spoiled, Some(&session), Some(&cookie))?;
    s.ok("a code Slack refuses (its 200, `ok: false`) imports nothing, and says the provider gave nothing back",
        refused(&r, "no-key") && s.workos.connection_counts() == (counts.0 + 1, counts.1, counts.2) && !s.workos.holds(email, provider), &r);
    let (url, cookie, _) = granting_at(api, &session, provider, "slack-a", None, "read")?;
    let r = back(api, &url, Some(&session), Some(&cookie))?;
    let listed = row(api, &session, provider)?;
    s.ok("a connection whose provider asks and answers as Slack's user token connects read only: its scopes asked as `user_scope`, its grant read from `authed_user`",
        r.status == 200 && listed["state"] == "connected" && listed["access"] == "read" && listed["accesses"] == json!(["read"]) && listed["account"].is_null()
            && s.workos.connection_counts() == (counts.0 + 2, counts.1 + 1, counts.2) && s.workos.scopes(email, provider) == fragment_fakes::workos::CONNECTION_SCOPES,
        format!("callback {r}; listed {listed}"));
    let (revoked, deleted) = (s.workos.revoked().len(), s.workos.deleted().len());
    let off = shell(api, &session, "DELETE", &format!("/api/connections/{provider}"))?;
    s.ok("its disconnect deletes the account at Pipes and revokes nothing at the provider, whose row names no revocation",
        off.status == 200 && off.body["revoked"] == false && off.body["state"] == "not_connected"
            && s.workos.revoked().len() == revoked && s.workos.deleted().len() == deleted + 1 && !s.workos.holds(email, provider),
        &off);
    Ok(())
}

pub fn connections(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("connections", &[Need::Fakes, Need::Node, Need::Levers]) { return Ok(()); }
    let a = api.sign_in("connection-a@e2e.test")?;
    let b = api.sign_in("connection-b@e2e.test")?;
    let another_a = api.sign_in("connection-a@e2e.test")?;
    let key = Keys::generate();
    api.approve(&a, &key)?;
    let before = s.workos.connection_counts();
    let signed = api.signed(&key, "POST", &format!("/api/connections/{PROVIDER}/authorize"), None)?;
    let disabled = begin(api, &a, "google")?;
    s.ok("keys and unconfigured connections cannot use the old Pipes authorize bypass", signed.status == 403 && disabled.status >= 400 && s.workos.connection_counts() == before, format!("key {}, unconfigured {}", signed.status, disabled.status));
    // each provider named for people by the server, the one source of every
    // client's words for it (FIN-458: no copy in the shell)
    let listed_all = shell(api, &a, "GET", "/api/connections")?;
    let rows = listed_all.body["providers"].as_array().cloned().unwrap_or_default();
    s.ok(
        "each provider listed is named for people by the platform: its name, the one source every client says",
        listed_all.status == 200 && !rows.is_empty() && rows.iter().all(|p| p["name"].as_str().is_some_and(|n| !n.is_empty() && *n == fragment_core::notice::provider_name(p["provider"].as_str().unwrap_or_default()))),
        json!(rows.iter().map(|p| json!({ "provider": p["provider"], "name": p["name"] })).collect::<Vec<_>>()),
    );

    let (url, cookie, _) = pending(api, &a, "provider-account-a")?;
    for (label, session, held, why) in [
        ("a copied consent/callback URL in another user's browser", Some(b.as_str()), None, "elsewhere"),
        ("the initiating session without its browser cookie", Some(a.as_str()), None, "elsewhere"),
        ("the cookie without a platform session", None, Some(cookie.as_str()), "signed-out"),
        ("another user even with the copied binding cookie", Some(b.as_str()), Some(cookie.as_str()), "not-under-way"),
        ("the same user in another session", Some(another_a.as_str()), Some(cookie.as_str()), "not-under-way"),
    ] {
        let r = back(api, &url, session, held)?;
        s.ok(label, refused(&r, why) && s.workos.connection_counts() == before, &r);
    }
    let cross = cookie.replace("fragment_connection=", "fragment_own_key=");
    let r = back(api, &url, Some(&a), Some(&cross))?;
    s.ok("an own-key cookie cannot finish a Pipes connection", refused(&r, "elsewhere") && s.workos.connection_counts() == before, &r);
    let forged = url.replace("e2e-oauth/callback", "google/callback");
    let r = back(api, &forged, Some(&a), Some(&cookie))?;
    s.ok("another provider cannot exchange this code", r.status == 400 && s.workos.connection_counts() == before, &r);

    let r = back(api, &url, Some(&a), Some(&cookie))?;
    let user_a = s.workos.user("connection-a@e2e.test").id;
    let counts = s.workos.connection_counts();
    s.ok("only the original browser and live session imports the account into its own WorkOS user", r.status == 200 && counts == (before.0 + 1, before.1 + 1, before.2)
        && s.workos.imported_accounts().last() == Some(&(user_a.clone(), PROVIDER.into(), "provider-account-a".into())), &r);
    let listed_a = row(api, &a, PROVIDER)?;
    s.ok("the connection names its account as the provider's ID token did (its email), which may be no sign-in of the person's here", listed_a["state"] == "connected" && listed_a["account"] == "provider-account-a@oauth.test", &listed_a);
    s.ok("granted all it asked for, the connection names those scopes, as Pipes holds them, and nothing missing", listed_a["granted"] == json!(["mail.read", "files.read", "openid"]) && listed_a["missing"] == json!([]), &listed_a);
    let r = back(api, &url, Some(&a), Some(&cookie))?;
    s.ok("replaying the callback performs no exchange or import", refused(&r, "not-under-way") && s.workos.connection_counts() == counts, &r);

    let (expired, held, state) = pending(api, &a, "expired")?;
    let hook = api.unsigned("POST", "/api/test/registry", Some(&json!({ "signins": { "expireConnection": state } })))?;
    anyhow::ensure!(hook.status == 200, "expire local transaction: {hook}");
    let r = back(api, &expired, Some(&a), Some(&held))?;
    s.ok("expired transaction exchanges nothing", refused(&r, "not-under-way") && s.workos.connection_counts() == counts, &r);

    let (old, _, _) = pending(api, &a, "superseded")?;
    let (new, newest, _) = pending(api, &a, "newest")?;
    let r = back(api, &old, Some(&a), Some(&newest))?;
    s.ok("a later start replaces the browser's binding", refused(&r, "elsewhere") && s.workos.connection_counts() == counts, &r);
    let mut injected = reqwest::Url::parse(&new)?;
    let old_code = reqwest::Url::parse(&old)?.query_pairs().find(|(k, _)| k == "code").context("old code")?.1.into_owned();
    let new_state = injected.query_pairs().find(|(k, _)| k == "state").context("new state")?.1.into_owned();
    injected.set_query(None);
    injected.query_pairs_mut().append_pair("state", &new_state).append_pair("code", &old_code);
    let r = back(api, injected.as_str(), Some(&a), Some(&newest))?;
    let failed_counts = s.workos.connection_counts();
    s.ok("a code from another attempt fails PKCE and imports nothing", refused(&r, "code-refused") && failed_counts == (counts.0 + 1, counts.1, counts.2), &r);
    let r = back(api, &new, Some(&a), Some(&newest))?;
    s.ok("a failed exchange still consumes its transaction", refused(&r, "not-under-way") && s.workos.connection_counts() == failed_counts, &r);

    let (url_b, cookie_b, _) = pending(api, &b, "provider-account-b")?;
    s.stop()?;
    let api = s.start(false)?;
    let r = back(&api, &url_b, Some(&b), Some(&cookie_b))?;
    s.ok("pending binding survives restart and imports only for the second user", r.status == 200 && s.workos.imported_accounts().last() == Some(&(s.workos.user("connection-b@e2e.test").id, PROVIDER.into(), "provider-account-b".into())), &r);
    let counts = s.workos.connection_counts();
    let r = back(&api, &url, Some(&a), Some(&cookie))?;
    s.ok("a consumed transaction stays consumed after restart", refused(&r, "not-under-way") && s.workos.connection_counts() == counts, &r);

    let (replace, cookie, _) = pending(&api, &a, "replacement-a")?;
    let r = back(&api, &replace, Some(&a), Some(&cookie))?;
    s.ok("reauthorization uses documented update after an explicit import conflict", r.status == 200 && s.workos.imported_accounts().last() == Some(&(user_a, PROVIDER.into(), "replacement-a".into())), &r);
    let listed_a = row(&api, &a, PROVIDER)?;
    s.ok("connected again as another account, the connection names that account", listed_a["account"] == "replacement-a@oauth.test", &listed_a);
    s.workos.omit_next_id_token();
    let (unnamed, cookie, _) = pending(&api, &a, "unnamed-a")?;
    let r = back(&api, &unnamed, Some(&a), Some(&cookie))?;
    let listed_a = row(&api, &a, PROVIDER)?;
    s.ok("connected again with no ID token, it names no account: an earlier account's name is cleared, never kept for another", r.status == 200 && listed_a["state"] == "connected" && listed_a.get("account").is_none(), &listed_a);

    // the person unticks boxes on the provider's consent (Google's granular
    // consent): what they allowed is connected, and what they left out said
    let (partial, cookie, _) = granting(&api, &a, "partial-a", Some("mail.read openid"))?;
    let r = back(&api, &partial, Some(&a), Some(&cookie))?;
    let listed_a = row(&api, &a, PROVIDER)?;
    s.ok("a partial grant connects with exactly what the person allowed: Pipes holds those scopes, and the list names them granted and the one left out missing",
        r.status == 200 && listed_a["state"] == "connected" && s.workos.scopes("connection-a@e2e.test", PROVIDER) == ["mail.read", "openid"]
            && listed_a["granted"] == json!(["mail.read", "openid"]) && listed_a["missing"] == json!(["files.read"]), &listed_a);
    let counts = s.workos.connection_counts();
    let (signing_in, cookie, _) = granting(&api, &a, "identity-a", Some("openid"))?;
    let r = back(&api, &signing_in, Some(&a), Some(&cookie))?;
    let said = back(&api, &r.header("location"), Some(&a), None)?;
    let listed_a = row(&api, &a, PROVIDER)?;
    s.ok("a grant of who the person is alone imports nothing: refused as no-scopes, a page that says to leave a permission ticked, and the connection as it was",
        refused(&r, "no-scopes") && said.status == 400 && said.text.contains("leave at least one permission ticked")
            && s.workos.connection_counts() == (counts.0 + 1, counts.1, counts.2) && listed_a["granted"] == json!(["mail.read", "openid"]),
        format!("{r}; {said}; {listed_a}"));
    let (all, cookie, _) = pending(&api, &a, "partial-a")?;
    let r = back(&api, &all, Some(&a), Some(&cookie))?;
    let listed_a = row(&api, &a, PROVIDER)?;
    s.ok("connected again allowing what was left out, the update records the new grant: nothing is missing, and it is read only, as picked",
        r.status == 200 && s.workos.scopes("connection-a@e2e.test", PROVIDER) == ["mail.read", "files.read", "openid"]
            && listed_a["granted"] == json!(["mail.read", "files.read", "openid"]) && listed_a["missing"] == json!([]) && listed_a["access"] == "read", &listed_a);
    // the access picked (its connects before the one of no lifetime, which
    // the disconnect's revocation below reads as the latest)
    access_picked(s, &api, &a)?;
    // a token endpoint that names no lifetime (Salesforce's never does)
    s.workos.omit_next_expires_in();
    let refreshes = s.workos.refreshes();
    let (unknown, cookie, _) = pending(&api, &a, "partial-a")?;
    let r = back(&api, &unknown, Some(&a), Some(&cookie))?;
    let listed_a = row(&api, &a, PROVIDER)?;
    s.ok("a grant naming no lifetime connects all the same, imported as expired: Pipes refreshes it at the first token asked for, not before",
        r.status == 200 && listed_a["state"] == "connected" && listed_a["missing"] == json!([]) && s.workos.refreshes() == refreshes, format!("{r}; {listed_a}"));

    let (concurrent, cookie, _) = pending(&api, &b, "concurrent-b")?;
    let counts = s.workos.connection_counts();
    let (one, two) = std::thread::scope(|scope| {
        let one = scope.spawn(|| back(&api, &concurrent, Some(&b), Some(&cookie)));
        let two = back(&api, &concurrent, Some(&b), Some(&cookie));
        (one.join().expect("callback thread"), two)
    });
    let (one, two) = (one?, two?);
    s.ok("concurrent callbacks exchange and import once", ((one.status == 200 && refused(&two, "not-under-way")) || (two.status == 200 && refused(&one, "not-under-way")))
        && s.workos.connection_counts() == (counts.0 + 1, counts.1 + 1, counts.2), format!("{} / {}", one.status, two.status));

    let (declined, cookie, _) = pending(&api, &b, "declined")?;
    let mut declined = reqwest::Url::parse(&declined)?;
    declined.query_pairs_mut().append_pair("error", "access_denied");
    let counts = s.workos.connection_counts();
    let r = back(&api, declined.as_str(), Some(&b), Some(&cookie))?;
    s.ok("a provider error consumes the attempt without exchanging even if a code is present", refused(&r, "declined") && s.workos.connection_counts() == counts, &r);

    let ended = api.sign_in("connection-ended@e2e.test")?;
    let (ended_url, cookie, _) = pending(&api, &ended, "ended")?;
    let hook = api.unsigned("POST", "/api/test/registry", Some(&json!({ "signins": { "expireSession": ended } })))?;
    anyhow::ensure!(hook.status == 200, "expire local session: {hook}");
    let r = back(&api, &ended_url, Some(&ended), Some(&cookie))?;
    s.ok("an ended platform session exchanges and imports nothing", refused(&r, "signed-out") && s.workos.connection_counts() == counts, &r);

    let (failing, cookie, _) = pending(&api, &b, "failed-import")?;
    s.workos.fail_next_import();
    let attempts = s.workos.import_attempts();
    let r = back(&api, &failing, Some(&b), Some(&cookie))?;
    let replay = back(&api, &failing, Some(&b), Some(&cookie))?;
    s.ok("failed import is not retried and callback replay cannot import", refused(&r, "no-key") && refused(&replay, "not-under-way")
        && s.workos.import_attempts() == attempts + 1 && s.workos.connection_counts() == (counts.0 + 1, counts.1, counts.2), format!("{} / {}", r.status, replay.status));

    // disconnecting: the grant revoked with a token Pipes mints, then the account deleted
    let path = format!("/api/connections/{PROVIDER}");
    let user_a = s.workos.user("connection-a@e2e.test").id;
    let (revoked, deleted) = (s.workos.revoked().len(), s.workos.deleted().len());
    let was = listed(&api, &a, PROVIDER)?;
    let refreshes = s.workos.refreshes();
    let r = shell(&api, &a, "DELETE", &path)?;
    let minted = s.workos.tokens(PROVIDER).last().cloned().unwrap_or_default();
    s.ok("the first token Pipes mints for a grant that named no lifetime (the revocation's) is a refreshed one", s.workos.refreshes() == refreshes + 1, s.workos.refreshes());
    s.ok("disconnecting revokes the grant at the provider with a token Pipes mints for it, then deletes the account at Pipes: not connected, the token in no answer",
        was == "connected" && r.status == 200 && r.body["revoked"] == true && r.body["state"] == "not_connected"
            && !minted.is_empty() && !r.body.to_string().contains(&minted)
            && s.workos.revoked().len() == revoked + 1 && s.workos.revoked().last() == Some(&minted)
            && s.workos.deleted().last() == Some(&(user_a, PROVIDER.into())) && s.workos.deleted().len() == deleted + 1
            && listed(&api, &a, PROVIDER)? == "not_connected", format!("was {was}, {r}"));
    let listed_a = row(&api, &a, PROVIDER)?;
    s.ok("disconnected, the connection names no account", listed_a["state"] == "not_connected" && listed_a.get("account").is_none(), &listed_a);
    let r = api.signed(&key, "DELETE", &path, None)?;
    s.ok("disconnecting again, with the person's key, asks the provider nothing: no account is left to revoke or delete", r.status == 200 && r.body["revoked"] == false
        && s.workos.revoked().len() == revoked + 1 && s.workos.deleted().len() == deleted + 1, &r);
    let was = listed(&api, &b, PROVIDER)?;
    s.workos.fail_next_revoke();
    let r = shell(&api, &b, "DELETE", &path)?;
    s.ok("a provider that does not revoke still disconnects, and the answer says it did not", was == "connected" && r.status == 200 && r.body["revoked"] == false
        && !s.workos.holds("connection-b@e2e.test", PROVIDER) && s.workos.revoked().len() == revoked + 1 && listed(&api, &b, PROVIDER)? == "not_connected", format!("was {was}, {r}"));
    let operator = shell(&api, &a, "DELETE", "/api/connections/perplexity")?;
    let unknown = shell(&api, &a, "DELETE", "/api/connections/no-such-provider")?;
    s.ok("only a connection is disconnected so: an operator's key is 400, a provider not offered 404", operator.status == 400 && unknown.status == 404
        && s.workos.deleted().len() == deleted + 2, format!("{} / {}", operator.status, unknown.status));

    // a disconnect fences every connect begun before it (registry/object/connection_signin.rs)
    use fragment_fakes::workos::Gate;
    let fenced = "connection-fence@e2e.test";
    let c = api.sign_in(fenced)?;
    let wait = std::time::Duration::from_secs(20);
    let connect = |account: &str| -> Result<Reply> {
        let (url, cookie, _) = pending(&api, &c, account)?;
        back(&api, &url, Some(&c), Some(&cookie))
    };
    let r = connect("fence-c")?;
    anyhow::ensure!(r.status == 200, "connect the person whose disconnects are fenced: {r}");
    let revoked = s.workos.revoked().len();
    let (paused, cookie, _) = pending(&api, &c, "exchanging-c")?;
    s.workos.pause(Gate::Exchange);
    let (exchanging, off, came_back) = std::thread::scope(|scope| {
        let callback = scope.spawn(|| back(&api, &paused, Some(&c), Some(&cookie)));
        let exchanging = s.eventually(wait, || s.workos.paused(Gate::Exchange) == 1);
        let off = shell(&api, &c, "DELETE", &path);
        s.workos.resume(Gate::Exchange);
        (exchanging, off, callback.join().expect("callback thread"))
    });
    let (off, came_back) = (off?, came_back?);
    let revoked_now = s.workos.revoked();
    s.ok("a callback exchanging its code as its account is disconnected imports nothing after, and revokes nothing: only the disconnect's own token was revoked",
        exchanging && off.status == 200 && refused(&came_back, "not-under-way") && !s.workos.holds(fenced, PROVIDER) && listed(&api, &c, PROVIDER)? == "not_connected"
            && revoked_now.len() == revoked + 1 && revoked_now.last().is_some_and(|t| t.starts_with("pipes_")),
        format!("exchanging {exchanging}; disconnect {off}; callback {came_back}"));

    let r = connect("fence-c-again")?;
    anyhow::ensure!(r.status == 200, "connect the fenced person again: {r}");
    let (waiting, cookie, _) = pending(&api, &c, "pending-c")?;
    let (others, others_cookie, _) = pending(&api, &b, "pending-b")?;
    let counts = s.workos.connection_counts();
    s.workos.fail_next_revoke();
    let off = shell(&api, &c, "DELETE", &path)?;
    let r = back(&api, &waiting, Some(&c), Some(&cookie))?;
    s.ok("an attempt still pending as its account is disconnected (its revocation failing) is ended: its callback exchanges and imports nothing",
        off.status == 200 && off.body["revoked"] == false && refused(&r, "not-under-way") && s.workos.connection_counts() == counts && !s.workos.holds(fenced, PROVIDER),
        format!("disconnect {off}; callback {r}"));
    let r = back(&api, &others, Some(&b), Some(&others_cookie))?;
    s.ok("another person's attempt at the same provider, pending meanwhile, still connects", r.status == 200 && s.workos.holds("connection-b@e2e.test", PROVIDER), &r);

    let (importing_url, cookie, _) = pending(&api, &c, "importing-c")?;
    s.workos.pause(Gate::Import);
    let (importing, early, came_back) = std::thread::scope(|scope| {
        let callback = scope.spawn(|| back(&api, &importing_url, Some(&c), Some(&cookie)));
        let importing = s.eventually(wait, || s.workos.paused(Gate::Import) == 1);
        let early = shell(&api, &c, "DELETE", &path);
        s.workos.resume(Gate::Import);
        (importing, early, callback.join().expect("callback thread"))
    });
    let (early, came_back) = (early?, came_back?);
    let off = shell(&api, &c, "DELETE", &path)?;
    s.ok("a disconnect while a callback imports is refused (429) and changes nothing; that callback connects, and the disconnect asked again takes it away",
        importing && early.status == 429 && came_back.status == 200 && off.status == 200 && !s.workos.holds(fenced, PROVIDER),
        format!("importing {importing}; early {early}; callback {came_back}; again {off}"));

    // an import whose outcome is unknown (Pipes answered 504) that lands
    // after a disconnect: the disconnect still holds
    let (late, cookie, _) = pending(&api, &c, "late-c")?;
    s.workos.defer_next_import();
    let r = back(&api, &late, Some(&c), Some(&cookie))?;
    let off = shell(&api, &c, "DELETE", &path)?;
    let landed = s.workos.land_deferred_import();
    let listed_c = row(&api, &c, PROVIDER)?;
    s.ok("an import whose outcome was unknown, landing at Pipes after a disconnect, is not taken for a connection: read as not connected, its account named nowhere",
        refused(&r, "no-key") && off.status == 200 && landed && s.workos.holds(fenced, PROVIDER) && listed_c["state"] == "not_connected" && listed_c.get("account").is_none(),
        format!("callback {r}; disconnect {off}; landed {landed}; listed {listed_c}"));
    let r = connect("after-late-c")?;
    let listed_c = row(&api, &c, PROVIDER)?;
    s.ok("a connect known to import after it lifts the fence: connected, as that account", r.status == 200 && listed_c["state"] == "connected" && listed_c["account"] == "after-late-c@oauth.test", &listed_c);

    // a callback a disconnect cancelled never revokes: the provider's
    // revocation ends the account's whole grant, a newer connect's with it
    let (old, cookie, _) = pending(&api, &c, "shared-c")?;
    let code = reqwest::Url::parse(&old)?.query_pairs().find(|(k, _)| k == "code").context("the old callback's code")?.1.into_owned();
    let held_old = || Gate::ExchangeOf(code.clone());
    let revoked = s.workos.revoked().len();
    s.workos.pause(held_old());
    let (held, off, newer, came_back) = std::thread::scope(|scope| {
        let callback = scope.spawn(|| back(&api, &old, Some(&c), Some(&cookie)));
        let held = s.eventually(wait, || s.workos.paused(held_old()) == 1);
        s.workos.fail_next_revoke();
        let off = shell(&api, &c, "DELETE", &path);
        let newer = connect("shared-c");
        s.workos.resume(held_old());
        (held, off, newer, callback.join().expect("callback thread"))
    });
    let (off, newer, came_back) = (off?, newer?, came_back?);
    let listed_c = row(&api, &c, PROVIDER)?;
    s.ok("a callback cancelled by a disconnect revokes nothing, so a newer connect of the same provider account made meanwhile stays connected",
        held && off.status == 200 && off.body["revoked"] == false && newer.status == 200 && refused(&came_back, "not-under-way") && s.workos.revoked().len() == revoked && listed_c["state"] == "connected",
        format!("held {held}; disconnect {off}; newer {newer}; old callback {came_back}; listed {listed_c}"));

    let capped = api.sign_in("connection-cap@e2e.test")?;
    let counts = s.workos.connection_counts();
    let statuses: Vec<u16> = (0..=fragment_core::connection_signin::PENDING_PER_SESSION_MAX).map(|_| begin(&api, &capped, PROVIDER).map(|r| r.status)).collect::<Result<_>>()?;
    s.ok("pending attempts are bounded without exchanging or importing", statuses[..8] == [200; 8] && statuses[8] == 429 && s.workos.connection_counts() == counts, format!("{statuses:?}"));
    basic_client(s, &api)?;
    slack_shaped(s, &api)?;
    several::several(s, &api)?;
    lends::lends(s, &api)
}
