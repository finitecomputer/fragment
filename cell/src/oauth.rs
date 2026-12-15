//! The platform as an OAuth 2.1 authorization server for MCP clients
//! (docs/api.md, "Connecting an MCP client"; the rules are
//! `fragment_core::oauth`'s, the rows the Registry's: registry/object/
//! oauth.rs). A client (claude.ai, ChatGPT, MCP Inspector) finds the
//! platform from `/mcp`'s 401, registers, sends its person here to say
//! yes, and trades the code it is sent back for tokens that reach `/mcp`
//! (mcp.rs) as a key of that person's own.
//!
//!   GET  /.well-known/oauth-protected-resource[/mcp]   the resource's metadata (RFC 9728)
//!   GET  /.well-known/oauth-authorization-server       the server's (RFC 8414)
//!   POST /oauth/register                               a client registers (RFC 7591)
//!   GET  /oauth/authorize                              the consent page (signed in)
//!   POST /oauth/authorize                              its yes or no, back to the client
//!   POST /oauth/token                                  a code or a refresh token, for tokens
//!
//! The consent page is a sharing page's (share.rs): unframed, a form token,
//! a button that arms after a moment, and an Origin check on its POST. What
//! the client is called is its own word; the host it sends its person back
//! to is shown beside it, and names its key in Settings with it.

use fragment_core::{form, oauth};
use fragment_core::oauth::{Authorize, AuthorizeRefused, Refused};
use worker::*;

use crate::auth::{self, esc};
use crate::config::Config;
use crate::error::{CellError, CellResult};
use crate::registry::calls::{self, OAuthIssued};
use crate::{ask_registry, share};

/// The consent form's body, at most: its token, its choice, and its yes.
const CONSENT_FORM_MAX_BYTES: usize = 1024;

pub(crate) async fn route(mut req: Request, env: &Env, ctx: &Context, cfg: &Config, url: &Url, segments: &[&str]) -> CellResult<Response> {
    let platform = cfg.platform();
    let method = req.method();
    match (method, segments) {
        (Method::Options, _) => crate::mcp::preflight(),
        (Method::Get | Method::Head, [".well-known", "oauth-protected-resource"] | [".well-known", "oauth-protected-resource", "mcp"]) => {
            open(crate::json_answer(&oauth::metadata(&platform).0)?)
        }
        (Method::Get | Method::Head, [".well-known", "oauth-authorization-server"]) => open(crate::json_answer(&oauth::metadata(&platform).1)?),
        (Method::Post, ["oauth", "register"]) => {
            let body = crate::read_body(&mut req, oauth::REGISTRATION_MAX_BYTES).await?;
            let r = match oauth::registration(&body) {
                Ok(r) => r,
                Err(refused) => return refusal(400, &refused),
            };
            let made = ask_registry(env, &calls::OAuthRegister { name: r.name.clone(), redirect_uris: r.redirect_uris.clone(), from: auth::client_address(&req)? }).await?;
            let answer = Registered {
                client_id: &made.client_id,
                client_id_issued_at: made.created_at / 1000,
                client_name: &r.name,
                redirect_uris: &r.redirect_uris,
                grant_types: ["authorization_code", "refresh_token"],
                response_types: ["code"],
                token_endpoint_auth_method: "none",
            };
            Ok(open(crate::json_answer(&answer)?)?.with_status(201))
        }
        (Method::Get, ["oauth", "authorize"]) => authorize(&req, env, &platform, url).await,
        (Method::Post, ["oauth", "authorize"]) => answered(&mut req, env, &platform, url).await,
        (Method::Post, ["oauth", "token"]) => {
            let form = crate::read_body(&mut req, oauth::TOKEN_ASK_MAX_BYTES).await?;
            let ask = match oauth::token_ask(&form, &resource(&platform)) {
                Ok(ask) => ask,
                Err(refused) => return refusal(400, &refused),
            };
            match ask_registry(env, &calls::OAuthTokens(ask)).await? {
                OAuthIssued::Tokens { access, refresh, added } => {
                    if let Some(added) = added {
                        auth::mail_key_added(ctx, env, added.email.as_deref(), &added.key, fragment_core::mail::KeyHow::Connection { label: &added.label, write: added.write });
                    }
                    let mut resp = open(crate::json_answer(&oauth::Tokens::bearer(access, refresh))?)?;
                    resp.headers_mut().set("cache-control", "no-store")?;
                    Ok(resp)
                }
                OAuthIssued::InvalidGrant { why } => refusal(400, &Refused::new("invalid_grant", why)),
                OAuthIssued::InvalidClient { why } => refusal(401, &Refused::new("invalid_client", why)),
            }
        }
        (m, _) => Err(CellError::new(fragment_proto::ErrorCode::NotFound, format!("no route {} {}", m.as_ref(), url.path()))),
    }
}

/// A registration's answer (RFC 7591, 3.2.1): the client as it is kept.
#[derive(serde::Serialize)]
struct Registered<'a> {
    client_id: &'a str,
    /// Seconds.
    client_id_issued_at: i64,
    client_name: &'a str,
    redirect_uris: &'a [String],
    grant_types: [&'static str; 2],
    response_types: [&'static str; 1],
    token_endpoint_auth_method: &'static str,
}

/// The one resource a token reaches.
pub(crate) fn resource(platform: &str) -> String {
    format!("{platform}{}", oauth::MCP_PATH)
}

/// An answer any page may read (a browser's client, as MCP Inspector is,
/// registers and trades its code from its own origin): it carries no
/// cookie's say, only what its request brought.
pub(crate) fn open(mut resp: Response) -> CellResult<Response> {
    let h = resp.headers_mut();
    h.set("access-control-allow-origin", "*")?;
    h.set("access-control-expose-headers", "www-authenticate")?;
    Ok(resp)
}

/// An OAuth refusal, as RFC 6749 (5.2) answers one.
fn refusal(status: u16, refused: &Refused) -> CellResult<Response> {
    let mut resp = open(crate::json_answer(refused)?)?.with_status(status);
    resp.headers_mut().set("cache-control", "no-store")?;
    Ok(resp)
}

/// A refusal no client may be told: a page, for the person.
fn notice(why: &str) -> CellResult<Response> {
    share::sheet_page(400, "This connect didn't work", &format!("<p>{}</p>", esc(why)), true)
}

/// An authorization request, read: its client's registration, and where a
/// refusal goes.
async fn asked(env: &Env, platform: &str, url: &Url) -> CellResult<Result<(Authorize, calls::OAuthClientAnswer), Response>> {
    let a = Authorize::of(url.query_pairs());
    let page = |r: AuthorizeRefused| match r {
        AuthorizeRefused::Page(why) => notice(&why),
        AuthorizeRefused::Client(_) => Err(CellError::host("a client's refusal before its redirect URI was checked")),
    };
    if let Err(r) = a.named() {
        return page(r).map(Err);
    }
    let client = match ask_registry(env, &calls::OAuthClient { client_id: a.client_id.clone() }).await {
        Ok(client) => client,
        Err(e) if e.code == fragment_proto::ErrorCode::NotFound => return notice(&e.message).map(Err),
        Err(e) => return Err(e),
    };
    if !oauth::redirect_matches(&client.redirect_uris, &a.redirect_uri) {
        return notice("This link would send you somewhere its app never said it would. Connect again from the app that sent you.").map(Err);
    }
    match a.checked(&resource(platform)) {
        Ok(()) => Ok(Ok((a, client))),
        Err(AuthorizeRefused::Client(refused)) => auth::redirect(&a.back(platform, Err(&refused)), &[]).map(Err),
        Err(r) => page(r).map(Err),
    }
}

/// What the consent form's token is for: this client, this challenge.
fn purpose(a: &Authorize) -> String {
    format!("mcp:{}:{}", a.client_id.get(..16).unwrap_or(&a.client_id), a.challenge)
}

/// The host a client sends its person back to.
fn host_of(redirect_uri: &str) -> String {
    Url::parse(redirect_uri).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default()
}

/// Signed out: to sign-in, and back to this request. One sign-in can't
/// bring back (`site::return_path`: too long, say), which it would trade
/// for its home, is a page that says what to do instead.
fn sign_in_first(platform: &str, url: &Url) -> CellResult<Response> {
    let back = format!("/oauth/authorize?{}", url.query().unwrap_or_default());
    if fragment_core::site::return_path(Some(&back)) != back {
        return notice("This app's link is too long to bring you back after you sign in. Sign in here first, then connect again from the app.");
    }
    auth::to_login(platform, &back)
}

/// `GET /oauth/authorize`: the person, signed in, asked whether this client
/// may use their fragments, and whether it may change them.
async fn authorize(req: &Request, env: &Env, platform: &str, url: &Url) -> CellResult<Response> {
    let (a, client) = match asked(env, platform, url).await? {
        Ok(asked) => asked,
        Err(page) => return Ok(page),
    };
    let Some((session, live)) = auth::platform_session(req, env, url).await? else { return sign_in_first(platform, url) };
    let you = match &live.email {
        Some(e) => esc(e),
        None => format!("<code>{}</code>", esc(&live.identity.id)),
    };
    let body = format!(
        "<p><b>{name}</b> wants to use your fragments as <b>{you}</b>. Saying yes sends you back to <code>{host}</code>.</p>\
         <p>It can list your fragments, read them, and call their queries.</p>\
         <form method=\"post\" action=\"/oauth/authorize?{q}\"><input type=\"hidden\" name=\"form\" value=\"{f}\">\
         <p><label><input type=\"checkbox\" name=\"write\" value=\"1\"> Let it change them too: call their operations, and make new fragments</label></p>\
         <footer class=\"answer\"><button class=\"quiet\" name=\"answer\" value=\"no\">Cancel</button><button data-arm disabled name=\"answer\" value=\"yes\">Connect</button></footer></form>\
         <p class=\"hint\">It shows in Settings as a key of yours, named <b>{label}</b>; revoke it there at any time. Didn't connect an app just now? Cancel.</p>",
        name = esc(&client.name),
        host = esc(&host_of(&a.redirect_uri)),
        label = esc(&format!("{} ({})", client.name, host_of(&a.redirect_uri))),
        q = esc(url.query().unwrap_or_default()),
        f = esc(&form::issue(&session, &purpose(&a), crate::js::now_ms())),
    );
    // its form's yes redirects to the client's origin, which `form-action 'self'` would refuse
    share::sheet_page(200, &format!("Connect {} to your fragments?", client.name), &body, false)
}

/// `POST /oauth/authorize`: the person's answer, sent back to the client:
/// a code, or `access_denied`.
async fn answered(req: &mut Request, env: &Env, platform: &str, url: &Url) -> CellResult<Response> {
    auth::same_origin(req, platform)?;
    let bytes = crate::read_body(req, CONSENT_FORM_MAX_BYTES).await?;
    let (a, _) = match asked(env, platform, url).await? {
        Ok(asked) => asked,
        Err(page) => return Ok(page),
    };
    let field = |name: &str| url::form_urlencoded::parse(&bytes).find(|(k, _)| k == name).map(|(_, v)| v.into_owned());
    // a no needs no session or form token, whenever it is pressed: it
    // gives nothing, and a page of another origin can't send it
    if field("answer").as_deref() != Some("yes") {
        return auth::redirect(&a.back(platform, Err(&Refused::new("access_denied", "the person said no"))), &[]).map(|r| r.with_status(303));
    }
    let Some(session) = auth::platform_session_token(req, url)? else { return sign_in_first(platform, url) };
    if let Err(refused) = form::check(&session, &purpose(&a), field("form").as_deref().unwrap_or_default(), crate::js::now_ms()) {
        return auth::page(403, "Not sent", &format!("<p>{}</p><p>Connect again from the app that sent you.</p>", esc(refused.message())));
    }
    let grant = calls::OAuthGrant { token: session, client_id: a.client_id.clone(), redirect_uri: a.redirect_uri.clone(), challenge: a.challenge.clone(), write: field("write").as_deref() == Some("1") };
    match ask_registry(env, &grant).await {
        Ok(granted) => Ok(auth::redirect(&a.back(platform, Ok(&granted.code)), &[])?.with_status(303)),
        Err(e) if e.code == fragment_proto::ErrorCode::Unauthenticated => sign_in_first(platform, url),
        Err(e) if e.code == fragment_proto::ErrorCode::InvalidRequest || e.code == fragment_proto::ErrorCode::Forbidden => notice(&e.message),
        Err(e) => Err(e),
    }
}
