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
        s.skip("revoked keys don't count toward the live keys; a person with no room is told why", "it adds hundreds of keys, each mailed to its person");
        return Ok(());
    }
    room(s, api, &client)?;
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

/// Room for a key (registry object.rs `key_room`; Paul, 2026-12-16): a
/// person holds at most `KEYS_PER_IDENTITY_MAX` live keys, revoked ones
/// not counted, and keeps at most `KEYS_KEPT_PER_IDENTITY_MAX` in all.
/// Valid: with one revoked, a full person connects again; device keys
/// added and revoked up to the kept bound are all taken; past it, the
/// oldest revoked key, of any kind, is let go, so a key is always added
/// and Connect always works while one is free. Invalid: at the live
/// bound, Connect is refused on its page, saying why and how to make
/// room, as are the CLI's approval and the API, and the advice holds at
/// both bounds. Replay: a revoked key kept stays revoked (409); one let go
/// of is added again only as a new key, and its old site session stays
/// ended.
fn room(s: &mut Suite, api: &Api, client: &str) -> Result<()> {
    use fragment_proto::limits::{KEYS_KEPT_PER_IDENTITY_MAX as KEPT, KEYS_PER_IDENTITY_MAX as LIVE};
    let keys = fragment_nip98::Keys::generate();
    let session = api.sign_in(&Api::email_of(&keys))?;
    api.approve(&session, &keys)?;
    let path = "/api/identities/me/keys";
    let add = |k: &fragment_nip98::Keys| api.signed(&keys, "POST", path, Some(&json!({ "proof": api.proof(k, "POST", path, &keys) })));
    let revoke = |npub: &str| api.signed(&keys, "DELETE", &format!("{path}/{npub}"), None);
    let held = |view: &Value| view["keys"].as_array().cloned().unwrap_or_default();
    let live = |view: &Value| held(view).iter().filter(|k| k["revokedAt"].is_null()).count() as u64;
    let npub_of = |k: &fragment_nip98::Keys| fragment_core::npub::encode(k.pubkey_hex());
    // a consent's yes, pressed once its button arms
    let connect = |state: &str| -> Result<(String, Reply)> {
        let (verifier, challenged) = pkce();
        let query = authorize_query(client, &challenged, state);
        let shown = page(api, &query, Some(&session))?;
        let form = form_token(&shown.text).context("a consent page's form token")?;
        std::thread::sleep(Duration::from_millis(fragment_core::form::DELAY_MS as u64 + 200));
        Ok((verifier, consent(api, &query, &session, &form, "yes", false, None)?))
    };

    // filled to the live bound with devices' keys
    let mut devices = vec![];
    let mut added = 0;
    for _ in live(&api.who(&session)?)..LIVE {
        let k = fragment_nip98::Keys::generate();
        added += u64::from(add(&k)?.status == 200);
        devices.push(k);
    }
    let view = api.who(&session)?;
    s.ok(&format!("(a person holds {LIVE} live keys)"), live(&view) == LIVE && added == devices.len() as u64, format!("{} live, {added} added", live(&view)));
    let r = add(&fragment_nip98::Keys::generate())?;
    let says = |text: &str| text.contains(&format!("holds {LIVE} keys")) && text.contains("Revoke one it no longer uses");
    s.ok("at the live bound, another key is refused (400), saying to revoke one first", r.status == 400 && says(r.message()), &r);
    let (_, r) = connect("s-full")?;
    s.ok(
        "Connect at the live bound is refused on its page, saying why and how to make room, and nothing goes back to the client",
        r.status == 400 && says(&r.text) && r.header("location").is_empty(),
        &r,
    );
    shots(s, api, client, &session)?;
    let late = fragment_nip98::Keys::generate();
    let begun = api.cli_begin(&late)?;
    let code = begun.body["code"].as_str().unwrap_or_default().to_string();
    let typed = api.type_code(&session, &code)?;
    let r = api.add_code(&session, &code)?;
    s.ok("a CLI's (or a phone's) code approved at the live bound is refused on its page, saying why", typed.status == 200 && r.status == 400 && says(&r.text), &r);

    // a connection made: the consent's yes, then its code spent; with
    // the live connection's key
    let join = |state: &str| -> Result<(Reply, Reply, String)> {
        let (verifier, r) = connect(state)?;
        let code = field(&r.header("location"), "code").unwrap_or_default();
        let t = token(api, &[("grant_type", "authorization_code"), ("code", &code), ("code_verifier", &verifier), ("redirect_uri", REDIRECT), ("client_id", client)])?;
        let kept = held(&api.who(&session)?);
        let npub = kept.iter().find(|k| k["label"].is_string() && k["revokedAt"].is_null()).and_then(|k| k["npub"].as_str()).unwrap_or_default().to_string();
        Ok((r, t, npub))
    };
    // the first device's key signs in to a fragment of theirs, as a
    // native app's web view does
    let fragment = s.named(api, &keys, "room")?;
    let made = api.create_with(&keys, json!({ "name": fragment, "template": "brain", "visibility": "members" }))?;
    let site = super::native::key_site_cookie(api, &devices[0], &fragment)?;
    let r = api.page(&fragment, "__files", Some(&site))?;
    s.ok("(the first device's key signs in to a fragment of theirs)", made.status == 200 && r.status == 200, format!("{made} / {}", r.status));

    // revoked keys don't count
    let r = revoke(&npub_of(&devices[0]))?;
    let page = api.page(&fragment, "__files", Some(&site))?;
    s.ok("(one device's key revoked, and its site session with it)", r.status == 200 && page.status == 401, format!("{r} / {}", page.status));
    let (r, t, first) = join("s-room")?;
    s.ok(
        "with a key revoked, the same person connects: revoked keys don't count toward the live bound",
        r.status == 303 && t.status == 200 && t.body["access_token"].is_string() && !first.is_empty(),
        format!("{r} / {t}"),
    );
    let r = revoke(&first)?;
    s.ok("(the connection revoked)", r.status == 200, &r);
    // revoked later than the first device's key, by more than a clock tick
    std::thread::sleep(Duration::from_millis(20));

    // up to the kept bound, every device's key added and revoked is taken
    let view = api.who(&session)?;
    let (mut churned, mut refused, mut last) = (0, vec![], None);
    for _ in held(&view).len() as u64..KEPT {
        let k = fragment_nip98::Keys::generate();
        let (a, r) = (add(&k)?, revoke(&npub_of(&k))?);
        churned += 1;
        if a.status != 200 || r.status != 200 {
            refused.push(format!("{a} / {r}"));
        }
        last = Some(k);
    }
    let last = last.context("a key churned")?;
    let view = api.who(&session)?;
    s.ok(
        &format!("{churned} devices' keys added and revoked are all taken, and the view lists all {KEPT} kept"),
        refused.is_empty() && held(&view).len() as u64 == KEPT && live(&view) == LIVE - 1,
        format!("refused {refused:?}; {} kept, {} live", held(&view).len(), live(&view)),
    );

    // past it: the oldest revoked key is let go, of whatever kind
    let next = fragment_nip98::Keys::generate();
    let r = add(&next)?;
    let listed = |view: &Value, npub: &str| held(view).iter().any(|k| k["npub"] == npub);
    s.ok(
        "past the kept bound, a key is added by letting go of the oldest revoked key (a device's), and the next oldest (a connection's) stays",
        r.status == 200 && !listed(&r.body, &npub_of(&devices[0])) && listed(&r.body, &first) && listed(&r.body, &npub_of(&next)) && held(&r.body).len() as u64 == KEPT,
        format!("{} {} kept", r.status, held(&r.body).len()),
    );
    // at both bounds at once, the refusal asks for a revoke, and it makes room
    let r = add(&fragment_nip98::Keys::generate())?;
    s.ok("at both bounds, another key is refused (400), saying to revoke one first", r.status == 400 && says(r.message()), &r);
    let r = revoke(&npub_of(&next))?;
    let later = fragment_nip98::Keys::generate();
    let r2 = add(&later)?;
    s.ok(
        "and the advice holds: with one revoked, a key is added, letting go of the oldest revoked (the connection's)",
        r.status == 200 && r2.status == 200 && !listed(&r2.body, &first) && listed(&r2.body, &npub_of(&later)) && held(&r2.body).len() as u64 == KEPT,
        format!("{r} / {} {} kept", r2.status, held(&r2.body).len()),
    );
    let r = revoke(&npub_of(&later))?;
    s.ok("(that key revoked)", r.status == 200, &r);
    let (r, t, kept) = join("s-kept")?;
    let view = api.who(&session)?;
    s.ok(
        "at the kept bound, Connect works too, letting go of the oldest revoked key",
        r.status == 303 && t.status == 200 && t.body["access_token"].is_string() && held(&view).len() as u64 == KEPT,
        format!("{r} / {t} / {} kept", held(&view).len()),
    );

    // a revoked key kept stays revoked; one let go of comes back only as
    // a new key does, added by its person, with nothing of it before
    let r = add(&last)?;
    s.ok("a revoked key, kept, still never comes back (409)", r.status == 409, &r);
    let r = revoke(&kept)?;
    s.ok("(that connection revoked)", r.status == 200, &r);
    let r = add(&devices[0])?;
    let page = api.page(&fragment, "__files", Some(&site))?;
    s.ok(
        "a revoked key let go of is added again only as a new key, by its person, and its old site session stays ended (401)",
        r.status == 200 && listed(&r.body, &npub_of(&devices[0])) && page.status == 401,
        format!("{} / page {}", r.status, page.status),
    );

    // an identity is named by its first key (registry object.rs `make`):
    // that key, revoked, is never let go of, so it never names anyone
    // else (Codex's re-check)
    let (founding, agent) = api.own_agent(&keys)?;
    let apath = format!("/api/identities/{agent}/keys");
    let aadd = |k: &fragment_nip98::Keys| api.signed(&keys, "POST", &apath, Some(&json!({ "proof": api.proof(k, "POST", &apath, &keys) })));
    let arevoke = |npub: &str| api.signed(&keys, "DELETE", &format!("{apath}/{npub}"), None);
    let aview = || api.signed(&keys, "GET", &format!("/api/identities/{agent}"), None).map(|r| r.body);
    let second = fragment_nip98::Keys::generate();
    let (a, r) = (aadd(&second)?, arevoke(&npub_of(&founding))?);
    s.ok("(an agent's key added, and the key it is named by revoked)", a.status == 200 && r.status == 200, format!("{a} / {r}"));
    std::thread::sleep(Duration::from_millis(20));
    let mut refused = 0;
    for _ in held(&aview()?).len() as u64..=KEPT {
        let k = fragment_nip98::Keys::generate();
        let (a, r) = (aadd(&k)?, arevoke(&npub_of(&k))?);
        refused += usize::from(a.status != 200 || r.status != 200);
    }
    let view = aview()?;
    let r = add(&founding)?;
    s.ok(
        "past the kept bound, the key an identity is named by is never let go of, even revoked and the oldest, so it never joins anyone else (409)",
        refused == 0 && listed(&view, &npub_of(&founding)) && held(&view).len() as u64 == KEPT && r.status == 409,
        format!("{refused} refused; {} kept; {r}", held(&view).len()),
    );
    Ok(())
}

/// Connect pressed in a browser by a person at the live bound: the page it
/// lands on says why, whole at 1280 and 390, light and dark (kept in the
/// run's scratch, `mcp-connect-room`).
fn shots(s: &mut Suite, api: &Api, client: &str, session: &str) -> Result<()> {
    let Some(mut b) = s.browser()? else {
        s.skip("in a browser, Connect at the live bound lands on a page saying why", "no Chrome found (set CHROME_BIN)");
        return Ok(());
    };
    let dir = s.dir("mcp-connect-room");
    b.set_cookie(&format!("{}/", api.base), "fragment_session", session)?;
    let (_, challenged) = pkce();
    let page = b.open(&format!("{}/oauth/authorize?{}", api.base, authorize_query(client, &challenged, "s-browser")))?;
    b.viewport(&page, 1280, 800, false)?;
    let armed = b.until(&page, "!!document.querySelector('button[value=yes]') && !document.querySelector('button[value=yes]').disabled", Duration::from_secs(10));
    b.eval(&page, "document.querySelector('button[value=yes]').click(), true")?;
    let told = b.until(&page, "document.body.innerText.includes('Revoke one it no longer uses')", Duration::from_secs(10));
    let mut fits = true;
    for (w, h, mobile) in [(1280, 800, false), (390, 844, true)] {
        b.viewport(&page, w, h, mobile)?;
        fits &= b.until(&page, &format!("innerWidth === {w} && document.documentElement.scrollWidth <= innerWidth"), Duration::from_secs(5));
        for scheme in ["light", "dark"] {
            b.color_scheme(&page, scheme)?;
            b.until(&page, &format!("matchMedia('(prefers-color-scheme: {scheme})').matches"), Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(300));
            let _ = b.screenshot(&page, &dir.join(format!("connect-refused-{w}-{scheme}.png")));
        }
    }
    let text = b.eval(&page, "document.body.innerText")?;
    s.ok("in a browser, Connect at the live bound lands on a page saying why and how to make room, whole at 1280 and 390", armed && told && fits, text);
    b.close(page)?;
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
