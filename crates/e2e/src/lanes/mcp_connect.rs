//! A remote MCP client connects (docs/api.md, "Connecting an MCP client";
//! cell/src/oauth.rs, cell/src/mcp.rs), as claude.ai or ChatGPT does: it
//! finds the platform from `/mcp`'s 401, registers, sends its person to
//! say yes, trades its code with its PKCE verifier, and calls the
//! platform's tools as a key of that person's: read-only unless they let
//! it change things. Its code is spent once, its refresh token replaced at
//! each use, an expired token refreshed; revoking its key (Settings) ends
//! it, and its token reaches nothing but `/mcp`.

use std::time::Duration;

use anyhow::{Context, Result};
use base64::Engine;
use reqwest::Url;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::api::{url_enc, Api, Call, Reply};
use crate::Suite;

/// Where the test's client says it listens: this computer, never visited
/// (the redirect's Location is read).
const REDIRECT: &str = "http://127.0.0.1:9/callback";
const CLIENT: &str = "E2E MCP client";

pub fn mcp_connect(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("mcp-connect", &[crate::Need::Levers]) {
        return Ok(());
    }
    let base = api.base.clone();
    let keys = fragment_nip98::Keys::generate();
    let session = api.sign_in(&Api::email_of(&keys))?;
    let me = api.approve(&session, &keys)?;
    let identity = me.body["id"].as_str().context("the person's identity")?.to_string();

    // found from /mcp's 401, as a client finds it
    let r = mcp(api, None, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }))?;
    let challenge = r.header("www-authenticate");
    s.ok(
        "/mcp with no token is 401, naming its resource's metadata",
        r.status == 401 && challenge.contains(&format!("resource_metadata=\"{base}/.well-known/oauth-protected-resource/mcp\"")),
        &r,
    );
    let prm = api.unsigned("GET", "/.well-known/oauth-protected-resource/mcp", None)?;
    s.ok(
        "its metadata names /mcp and the platform as its one authorization server, readable from any page",
        prm.status == 200 && prm.body["resource"] == format!("{base}/mcp") && prm.body["authorization_servers"] == json!([base]) && prm.header("access-control-allow-origin") == "*",
        &prm,
    );
    let asm = api.unsigned("GET", "/.well-known/oauth-authorization-server", None)?;
    s.ok(
        "the server's metadata: codes with S256 alone, public clients, iss in answers",
        asm.status == 200 && asm.body["issuer"] == base && asm.body["code_challenge_methods_supported"] == json!(["S256"]) && asm.body["token_endpoint_auth_methods_supported"] == json!(["none"]) && asm.body["authorization_response_iss_parameter_supported"] == true,
        &asm,
    );

    // registered (RFC 7591)
    let r = post_json(api, "/oauth/register", &json!({ "client_name": CLIENT, "redirect_uris": ["http://evil.example/cb"] }))?;
    s.ok("a client sent back over plain http to another host is refused", r.status == 400 && r.body["error"] == "invalid_redirect_uri", &r);
    let r = post_json(api, "/oauth/register", &json!({ "client_name": CLIENT, "redirect_uris": [REDIRECT], "token_endpoint_auth_method": "none", "grant_types": ["authorization_code", "refresh_token"] }))?;
    let client = r.body["client_id"].as_str().unwrap_or_default().to_string();
    s.ok("a client registers, public", r.status == 201 && client.len() == 64 && r.body["token_endpoint_auth_method"] == "none", &r);

    // its person says yes, read-only
    let (verifier, challenged) = pkce();
    let query = authorize_query(&client, &challenged, "s-read");
    let r = page(api, &query, None)?;
    s.ok("signed out, the consent page sends its person to sign in first, and back", r.status == 302 && r.header("location").contains("/auth/login?return=%2Foauth%2Fauthorize"), &r);
    let long = format!("{query}&scope={}", "a".repeat(fragment_core::site::RETURN_PATH_MAX_BYTES));
    let r = page(api, &long, None)?;
    s.ok("signed out, a link too long to come back through sign-in says so, rather than losing it there", r.status == 400 && r.text.contains("too long"), &r);
    let shown = page(api, &query, Some(&session))?;
    s.ok(
        "signed in, it names the client, the host it goes back to, and asks; unframed",
        shown.status == 200 && shown.text.contains(CLIENT) && shown.text.contains("127.0.0.1") && shown.text.contains("name=\"write\"") && shown.header("x-frame-options") == "DENY",
        &shown,
    );
    let form = form_token(&shown.text).context("the consent page's form token")?;
    let r = consent(api, &query, &session, &form, "no", false, None)?;
    s.ok("Cancel, pressed at once, goes back to the client as access_denied", r.status == 303 && field(&r.header("location"), "error").as_deref() == Some("access_denied"), &r);
    // its Connect arms after a moment (`form::DELAY_MS`)
    std::thread::sleep(Duration::from_millis(fragment_core::form::DELAY_MS as u64 + 200));
    let r = consent(api, &query, &session, &form, "yes", false, Some("https://evil.example"))?;
    s.ok("a yes posted from another page is refused", r.status == 403, &r);
    let r = consent(api, &query, &session, &form, "no", false, None)?;
    let back = r.header("location");
    s.ok("a no goes back to the client as access_denied, with its state and the issuer", r.status == 303 && back.starts_with(REDIRECT) && field(&back, "error").as_deref() == Some("access_denied") && field(&back, "state").as_deref() == Some("s-read") && field(&back, "iss").as_deref() == Some(base.as_str()), &r);
    let r = consent(api, &query, &session, &form, "yes", false, None)?;
    let back = r.header("location");
    let code = field(&back, "code").unwrap_or_default();
    s.ok("a yes goes back with a code, its state and the issuer", r.status == 303 && code.len() == 64 && field(&back, "iss").as_deref() == Some(base.as_str()), &r);

    // the code, for tokens: once, with its verifier
    let r = token(api, &[("grant_type", "authorization_code"), ("code", &code), ("code_verifier", &verifier), ("redirect_uri", REDIRECT), ("client_id", &client), ("resource", &format!("{base}/mcp"))])?;
    let (access, refresh) = (r.body["access_token"].as_str().unwrap_or_default().to_string(), r.body["refresh_token"].as_str().unwrap_or_default().to_string());
    s.ok("the code is traded for tokens, not cached", r.status == 200 && access.len() == 64 && refresh.len() == 64 && r.body["token_type"] == "Bearer" && r.header("cache-control") == "no-store", &r);
    let r = token(api, &[("grant_type", "authorization_code"), ("code", &code), ("code_verifier", &verifier), ("redirect_uri", REDIRECT), ("client_id", &client)])?;
    s.ok("a code spent is no good again", r.status == 400 && r.body["error"] == "invalid_grant", &r);

    // a code tried with the wrong verifier is spent too
    let (_, pkce2) = pkce();
    let q2 = authorize_query(&client, &pkce2, "s2");
    let shown2 = page(api, &q2, Some(&session))?;
    let form2 = form_token(&shown2.text).context("the second consent page's form token")?;
    std::thread::sleep(Duration::from_millis(fragment_core::form::DELAY_MS as u64 + 200));
    let r = consent(api, &q2, &session, &form2, "yes", false, None)?;
    let code2 = field(&r.header("location"), "code").unwrap_or_default();
    let r = token(api, &[("grant_type", "authorization_code"), ("code", &code2), ("code_verifier", &verifier), ("redirect_uri", REDIRECT), ("client_id", &client)])?;
    s.ok("another code's verifier is refused (PKCE)", r.status == 400 && r.body["error"] == "invalid_grant", &r);

    // the read-only connection's tools
    let r = mcp(api, Some(&access), &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "e2e", "version": "1" } } }))?;
    s.ok("initialize answers a server of tools", r.status == 200 && r.body["result"]["protocolVersion"] == "2025-06-18" && r.body["result"]["capabilities"]["tools"].is_object(), &r);
    let r = mcp(api, Some(&access), &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))?;
    s.ok("a notification is taken, with nothing to say", r.status == 202, &r);
    let r = mcp(api, Some(&access), &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))?;
    let names = tool_names(&r.body);
    s.ok("read-only, it lists the platform's reading tools alone", r.status == 200 && names.contains(&"fragment-list".to_string()) && !names.iter().any(|n| n == "fragment-call" || n == "fragment-create"), format!("{names:?}"));
    let r = call(api, &access, "fragment-create", json!({ "template": "todo" }))?;
    s.ok("a tool that changes things is no tool of a read-only connection", r.body["error"]["code"] == -32602 && r.body["error"]["message"].as_str().is_some_and(|m| m.contains("only reads")), &r);

    let view = api.who(&session)?;
    let connected = view["keys"].as_array().and_then(|k| k.iter().find(|k| k["label"].is_string())).cloned().unwrap_or(Value::Null);
    s.ok(
        "Settings lists it: a key of its person's, named by its client and the host it goes back to, read-only",
        connected["label"] == format!("{CLIENT} (127.0.0.1)") && connected["writes"] == false && connected["addedBy"] == identity.as_str(),
        &connected,
    );

    // a writing connection makes a fragment and changes it; the reading one sees it
    let (wverifier, wpkce) = pkce();
    let wq = authorize_query(&client, &wpkce, "s-write");
    let wshown = page(api, &wq, Some(&session))?;
    let wform = form_token(&wshown.text).context("the writing consent page's form token")?;
    std::thread::sleep(Duration::from_millis(fragment_core::form::DELAY_MS as u64 + 200));
    let r = consent(api, &wq, &session, &wform, "yes", true, None)?;
    let wcode = field(&r.header("location"), "code").unwrap_or_default();
    let r = token(api, &[("grant_type", "authorization_code"), ("code", &wcode), ("code_verifier", &wverifier), ("redirect_uri", REDIRECT), ("client_id", &client)])?;
    let (waccess, wrefresh) = (r.body["access_token"].as_str().unwrap_or_default().to_string(), r.body["refresh_token"].as_str().unwrap_or_default().to_string());
    let r = mcp(api, Some(&waccess), &json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }))?;
    let wnames = tool_names(&r.body);
    s.ok("writing, it lists the tools that change things too", wnames.contains(&"fragment-call".to_string()) && wnames.contains(&"fragment-create".to_string()), format!("{wnames:?}"));
    let r = call(api, &waccess, "fragment-create", json!({ "template": "todo", "title": "From an MCP client" }))?;
    let made = text(&r.body);
    let name = made.split_whitespace().nth(1).map(|n| n.trim_end_matches(',')).unwrap_or_default().to_string();
    s.ok("it makes a fragment from a template, its person's", r.body["result"]["isError"] == false && made.starts_with("Made todo--"), &r);
    let r = call(api, &waccess, "fragment-call", json!({ "fragment": name, "operation": "add", "input": { "text": "milk" } }))?;
    s.ok("it calls an operation that changes it", r.body["result"]["isError"] == false, &r);
    let r = call(api, &access, "fragment-query", json!({ "fragment": name, "operation": "list" }))?;
    s.ok("the read-only connection reads what the writing one wrote", r.body["result"]["isError"] == false && text(&r.body).contains("milk"), &r);
    let status = api.signed(&keys, "GET", &format!("/api/f/{name}/status"), None)?;
    s.ok("the fragment it made is its person's", status.status == 200 && status.body["role"] == "owner", &status);
    // answers the platform makes itself (a refusal, here), read as an object's
    let missing = format!("nothing-here--{}", name.rsplit_once("--").map(|(_, suffix)| suffix).unwrap_or_default());
    let r = call(api, &access, "fragment-describe", json!({ "fragment": missing }))?;
    s.ok("a fragment it can't reach is the tool's error, in words", r.status == 200 && r.body["result"]["isError"] == true && !text(&r.body).is_empty(), &r);
    let r = call(api, &access, "fragment-quote", json!({ "items": [] }))?;
    s.ok("a quote with no items is answered (the platform's own answer, read whole)", r.status == 200 && r.body["result"]["isError"].is_boolean() && !text(&r.body).is_empty(), &r);

    // the token reaches /mcp alone; GET has no stream
    let r = api.call(Call { method: "GET", url: format!("{base}/api/fragments"), extra: vec![("authorization", format!("Bearer {access}"))], ..Call::default() })?;
    s.ok("its token reaches nothing but /mcp", r.status == 401, &r);
    let r = api.call(Call { method: "GET", url: format!("{base}/mcp"), extra: vec![("authorization", format!("Bearer {access}"))], ..Call::default() })?;
    s.ok("GET /mcp is 405: no stream", r.status == 405, &r);

    // refreshed, replaced; expired, refreshed again
    let r = token(api, &[("grant_type", "refresh_token"), ("refresh_token", &refresh), ("client_id", &client)])?;
    let (access2, refresh2) = (r.body["access_token"].as_str().unwrap_or_default().to_string(), r.body["refresh_token"].as_str().unwrap_or_default().to_string());
    s.ok("a refresh token is traded for new ones", r.status == 200 && access2.len() == 64 && refresh2 != refresh, &r);
    let r = token(api, &[("grant_type", "refresh_token"), ("refresh_token", &refresh), ("client_id", &client)])?;
    s.ok("a refresh token replaced is no good again", r.status == 400 && r.body["error"] == "invalid_grant", &r);
    if s.hosted() {
        s.skip("an expired token is 401 invalid_token, which a client refreshes on", "a preview's registry levers are scoped (an hour's wait otherwise)");
    } else {
        let r = api.unsigned("POST", "/api/test/registry", Some(&json!({ "signins": { "expireToken": access2 } })))?;
        s.ok("(the lever expires its access token)", r.status == 200, &r);
        let r = mcp(api, Some(&access2), &json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/list" }))?;
        s.ok("an expired token is 401 invalid_token, which a client refreshes on", r.status == 401 && r.header("www-authenticate").contains("error=\"invalid_token\""), &r);
    }
    let r = token(api, &[("grant_type", "refresh_token"), ("refresh_token", &refresh2), ("client_id", &client)])?;
    let access3 = r.body["access_token"].as_str().unwrap_or_default().to_string();
    let refresh3 = r.body["refresh_token"].as_str().unwrap_or_default().to_string();
    let r2 = mcp(api, Some(&access3), &json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/list" }))?;
    s.ok("refreshed after it expired, it works again", r.status == 200 && r2.status == 200, &r2);

    // revoked in Settings: ended
    let npub = connected["npub"].as_str().unwrap_or_default();
    let r = api.call(Call {
        method: "DELETE",
        url: format!("{base}/api/identities/me/keys/{npub}"),
        cookie: Some(format!("fragment_session={session}")),
        extra: vec![("x-fragment-shell", "1".into()), ("sec-fetch-site", "same-origin".into()), ("origin", base.clone())],
        ..Call::default()
    })?;
    s.ok("its person revokes it from Settings", r.status == 200, &r);
    let r = mcp(api, Some(&access3), &json!({ "jsonrpc": "2.0", "id": 6, "method": "tools/list" }))?;
    s.ok("revoked, its token is 401", r.status == 401, &r);
    let r = token(api, &[("grant_type", "refresh_token"), ("refresh_token", &refresh3), ("client_id", &client)])?;
    s.ok("revoked, its refresh token is no good", r.status == 400 && r.body["error"] == "invalid_grant", &r);
    let r = mcp(api, Some(&waccess), &json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/list" }))?;
    s.ok("the other connection, its own key, goes on", r.status == 200, &r);
    let view = api.who(&session)?;
    let after = view["keys"].as_array().and_then(|k| k.iter().find(|k| k["npub"] == npub)).cloned().unwrap_or(Value::Null);
    s.ok("Settings' view says it was revoked", after["revokedAt"].is_i64() && after["writes"].is_null(), &after);

    // unused for its refresh token's life: ended, as a revoke ends it,
    // whether its client tries it again or the sweep finds it first
    if s.hosted() {
        s.skip("a connection unused for its refresh token's life is ended, and Settings says so", "a preview's registry levers are scoped");
        return Ok(());
    }
    let key_of = |view: &Value, not: &[&str]| view["keys"].as_array().and_then(|k| k.iter().find(|k| k["label"].is_string() && !not.contains(&k["npub"].as_str().unwrap_or_default()))).cloned().unwrap_or(Value::Null);
    let wnpub = key_of(&api.who(&session)?, &[npub])["npub"].as_str().unwrap_or_default().to_string();
    let r = api.unsigned("POST", "/api/test/registry", Some(&json!({ "signins": { "expireToken": wrefresh } })))?;
    s.ok("(the lever expires the writing connection's refresh token)", r.status == 200, &r);
    let r = token(api, &[("grant_type", "refresh_token"), ("refresh_token", &wrefresh), ("client_id", &client)])?;
    let after = key_of(&api.who(&session)?, &[npub]);
    let r2 = mcp(api, Some(&waccess), &json!({ "jsonrpc": "2.0", "id": 8, "method": "tools/list" }))?;
    s.ok(
        "its client trying it after it expired ends the connection: invalid_grant, its key revoked, its access token 401",
        r.status == 400 && r.body["error"] == "invalid_grant" && after["npub"] == wnpub.as_str() && after["revokedAt"].is_i64() && r2.status == 401,
        format!("{r} / {after} / {r2}"),
    );
    // a third, idle: the sweep ends it
    let (iverifier, ipkce) = pkce();
    let iq = authorize_query(&client, &ipkce, "s-idle");
    let ishown = page(api, &iq, Some(&session))?;
    let iform = form_token(&ishown.text).context("the idle connection's consent page's form token")?;
    std::thread::sleep(Duration::from_millis(fragment_core::form::DELAY_MS as u64 + 200));
    let r = consent(api, &iq, &session, &iform, "yes", false, None)?;
    let icode = field(&r.header("location"), "code").unwrap_or_default();
    let r = token(api, &[("grant_type", "authorization_code"), ("code", &icode), ("code_verifier", &iverifier), ("redirect_uri", REDIRECT), ("client_id", &client)])?;
    let (iaccess, irefresh) = (r.body["access_token"].as_str().unwrap_or_default().to_string(), r.body["refresh_token"].as_str().unwrap_or_default().to_string());
    s.ok("(a third connection, left idle)", r.status == 200 && iaccess.len() == 64, &r);
    let r = api.unsigned("POST", "/api/test/registry", Some(&json!({ "signins": { "expireToken": irefresh } })))?;
    let r2 = api.unsigned("POST", "/api/test/registry", Some(&json!({ "signins": "sweep" })))?;
    s.ok("(its refresh token expires, and the sweep runs)", r.status == 200 && r2.status == 200, format!("{r} / {r2}"));
    let mut last = Value::Null;
    let ended = s.eventually(Duration::from_secs(10), || {
        last = api.who(&session).map(|v| key_of(&v, &[npub, wnpub.as_str()])).unwrap_or(Value::Null);
        last["revokedAt"].is_i64()
    });
    let r = mcp(api, Some(&iaccess), &json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/list" }))?;
    s.ok("one unused for its refresh token's life is ended by the sweep, and Settings says so", ended && r.status == 401, format!("{last} then {r}"));
    Ok(())
}

/// A PKCE verifier and its S256 challenge.
fn pkce() -> (String, String) {
    let verifier = fragment_nip98::Keys::generate().pubkey_hex().to_string();
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    (verifier, challenge)
}

fn authorize_query(client: &str, challenge: &str, state: &str) -> String {
    format!("response_type=code&client_id={client}&redirect_uri={}&code_challenge={challenge}&code_challenge_method=S256&state={state}", url_enc(REDIRECT))
}

fn page(api: &Api, query: &str, session: Option<&str>) -> Result<Reply> {
    api.call(Call { method: "GET", url: format!("{}/oauth/authorize?{query}", api.base), cookie: session.map(|s| format!("fragment_session={s}")), ..Call::default() })
}

/// The consent form's press, posted from `origin` (the platform's own page
/// when `None`).
fn consent(api: &Api, query: &str, session: &str, form: &str, answer: &str, write: bool, origin: Option<&str>) -> Result<Reply> {
    let mut body = format!("form={}&answer={answer}", url_enc(form));
    if write {
        body.push_str("&write=1");
    }
    api.call(Call {
        method: "POST",
        url: format!("{}/oauth/authorize?{query}", api.base),
        body: Some(body.into_bytes()),
        content_type: Some("application/x-www-form-urlencoded"),
        cookie: Some(format!("fragment_session={session}")),
        extra: vec![("origin", origin.unwrap_or(&api.base).to_string())],
        ..Call::default()
    })
}

fn token(api: &Api, fields: &[(&str, &str)]) -> Result<Reply> {
    let body = fields.iter().map(|(k, v)| format!("{k}={}", url_enc(v))).collect::<Vec<_>>().join("&");
    api.call(Call { method: "POST", url: format!("{}/oauth/token", api.base), body: Some(body.into_bytes()), content_type: Some("application/x-www-form-urlencoded"), ..Call::default() })
}

fn post_json(api: &Api, path: &str, body: &Value) -> Result<Reply> {
    api.call(Call { method: "POST", url: format!("{}{path}", api.base), body: Some(serde_json::to_vec(body)?), content_type: Some("application/json"), ..Call::default() })
}

fn mcp(api: &Api, token: Option<&str>, message: &Value) -> Result<Reply> {
    let mut extra = vec![("accept", "application/json, text/event-stream".to_string())];
    if let Some(t) = token {
        extra.push(("authorization", format!("Bearer {t}")));
    }
    api.call(Call { method: "POST", url: format!("{}/mcp", api.base), body: Some(serde_json::to_vec(message)?), content_type: Some("application/json"), extra, ..Call::default() })
}

fn call(api: &Api, token: &str, tool: &str, arguments: Value) -> Result<Reply> {
    mcp(api, Some(token), &json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": { "name": tool, "arguments": arguments } }))
}

fn tool_names(answer: &Value) -> Vec<String> {
    answer["result"]["tools"].as_array().map(|t| t.iter().filter_map(|t| t["name"].as_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn text(answer: &Value) -> String {
    answer["result"]["content"][0]["text"].as_str().unwrap_or_default().to_string()
}

/// The hidden form token a consent page holds.
fn form_token(html: &str) -> Option<String> {
    let at = html.find("name=\"form\" value=\"")? + "name=\"form\" value=\"".len();
    Some(html[at..].split('"').next()?.replace("&amp;", "&"))
}

/// A query field of a URL.
fn field(url: &str, name: &str) -> Option<String> {
    Url::parse(url).ok()?.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned())
}
