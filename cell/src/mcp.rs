//! The platform's MCP server, `POST /mcp` (docs/api.md, "Connecting an
//! MCP client"): `fragment mcp` with no fragment named, run by the
//! platform for a client that cannot run the CLI (claude.ai, ChatGPT, any
//! remote MCP client). Its bearer token (oauth.rs) names a connection: a
//! key on its person's identity, whose secret the Registry keeps sealed.
//! Its tools are the platform's (`fragment_core::tools::agent`, the one
//! mapping), read-only unless its person let it change things, and each
//! call asks the platform's API as the CLI's does: signed with the
//! connection's key (NIP-98), and answered here, in this request, by the
//! same routes. So every check the API makes, it makes, a fragment's role
//! decides what the key may do there (`permit`), and what it does is that
//! key's, as a CLI's is.
//!
//! Streamable HTTP, stateless: each POST a JSON-RPC message, answered with
//! JSON; no session, and no stream (GET is 405). Any origin may call it:
//! the token is its one credential, and it reads no cookie.

use fragment_core::mcp::{self as envelope, Incoming, RpcError, PARSE_ERROR};
use fragment_core::oauth;
use fragment_core::tools::agent::{self as tools, Ask, Call, Served};
use fragment_nip98::Keys;
use fragment_proto::{limits, ErrorCode};
use serde::Deserialize;
use worker::*;

use crate::ask_registry;
use crate::config::Config;
use crate::error::{CellError, CellResult};
use crate::registry::calls::{self, Connection};

/// What a read-only connection's caller is told of the tools that change
/// things.
const ONLY_READS: &str = "this connection only reads: connect it again, and let it change your fragments, for those";

/// A refusal's body, as the API answers one: its code and words.
#[derive(Deserialize)]
struct Said {
    error: String,
    message: String,
}

pub(crate) async fn route(mut req: Request, env: &Env, ctx: &Context, cfg: &'static Config) -> CellResult<Response> {
    let platform = cfg.platform();
    match req.method() {
        Method::Options => return preflight(),
        Method::Post => {}
        _ => {
            let mut resp = Response::error("POST a JSON-RPC message here: this server keeps no stream", 405)?;
            resp.headers_mut().set("allow", "POST, OPTIONS")?;
            return crate::oauth::open(resp);
        }
    }
    let Some(token) = bearer(&req)? else { return unauthorized(&platform, false) };
    let connection = match ask_registry(env, &calls::Connected { token }).await {
        Ok(c) => c,
        Err(e) if e.code == ErrorCode::Unauthenticated => return unauthorized(&platform, true),
        Err(e) => return Err(e),
    };
    let body = crate::read_body(&mut req, limits::BODY_MAX_BYTES).await?;
    let message = match serde_json::from_slice(&body) {
        Ok(m) => m,
        Err(e) => return rpc(400, &envelope::failure(serde_json::Value::Null, RpcError::new(PARSE_ERROR, format!("a message is JSON: {e}")))),
    };
    let (id, method, params) = match envelope::read(message) {
        Incoming::Request { id, method, params } => (id, method, params),
        // a notification, or a client's answer: taken, and nothing to say
        Incoming::Quiet => return crate::oauth::open(Response::empty()?.with_status(202)),
        Incoming::Refused(answer) => return rpc(400, &answer),
    };
    let result = match tools::serve(&method, &params, connection.write, env!("CARGO_PKG_VERSION"), ONLY_READS) {
        Served::Answered(answer) => answer,
        Served::Run(call) => Ok(match run(env, ctx, cfg, &platform, &connection, &call).await {
            Ok(text) => envelope::said(text),
            Err(text) => envelope::refused(text),
        }),
    };
    rpc(200, &envelope::answer(id, result))
}

/// A browser's preflight, of `/mcp` and the OAuth endpoints it finds: any
/// origin, with the headers MCP's clients send.
pub(crate) fn preflight() -> CellResult<Response> {
    let mut resp = Response::empty()?.with_status(204);
    let h = resp.headers_mut();
    h.set("access-control-allow-origin", "*")?;
    h.set("access-control-allow-methods", "GET, POST, OPTIONS")?;
    h.set("access-control-allow-headers", "authorization, content-type, accept, mcp-protocol-version, mcp-session-id, mcp-method, mcp-name, last-event-id")?;
    h.set("access-control-expose-headers", "www-authenticate, mcp-session-id")?;
    h.set("access-control-max-age", "86400")?;
    Ok(resp)
}

/// The bearer token a request carries (RFC 6750, 2.1), if any.
fn bearer(req: &Request) -> CellResult<Option<String>> {
    let Some(header) = req.headers().get("authorization")? else { return Ok(None) };
    Ok(header.split_once(' ').filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer")).map(|(_, token)| token.trim().to_string()))
}

/// A 401 that says where a client finds how to connect (RFC 9728, 5.1):
/// `invalid` when a token came and is no good (expired: the client
/// refreshes it).
fn unauthorized(platform: &str, invalid: bool) -> CellResult<Response> {
    let e = CellError::new(ErrorCode::Unauthenticated, "connect first: this server's tokens come from its OAuth (see WWW-Authenticate)");
    let mut resp = e.public_response("")?;
    resp.headers_mut().set("www-authenticate", &oauth::challenge(platform, invalid))?;
    crate::oauth::open(resp)
}

fn rpc(status: u16, answer: &serde_json::Value) -> CellResult<Response> {
    crate::oauth::open(crate::json_answer(answer)?.with_status(status))
}

/// A tool's call, run as the connection's key: its words, or why it did
/// not do what it asked (the tool's error, which the model can act on).
async fn run(env: &Env, ctx: &Context, cfg: &'static Config, platform: &str, c: &Connection, call: &Call) -> Result<String, String> {
    let keys = Keys::from_secret_hex(&c.secret).filter(|k| k.pubkey_hex() == c.key).ok_or_else(|| {
        console_error!("{}", serde_json::json!({ "mcp": c.key, "failed": "its sealed secret is not its key's" }));
        "this connection's key could not be read: connect again".to_string()
    })?;
    let first = ask(env, ctx, cfg, platform, &keys, &call.ask()).await.map_err(|(code, message)| format!("{code}: {message}"))?;
    // a fresh id: each call is an action of its own
    let id = format!("mcp-{}", crate::js::random_hex::<8>());
    let Some(then) = call.then(&first, &id)? else { return call.said(&first) };
    let last = ask(env, ctx, cfg, platform, &keys, &then).await.map_err(|(code, message)| tools::failed_then(&then, Some(&code), &message))?;
    // it ran: an answer this tool can't read still names its id
    call.said(&last).map_err(|why| tools::failed_then(&then, None, &why))
}

/// One ask of the platform's API, signed with `keys` and answered by the
/// platform's own routes in this request: a success's bytes, or the
/// refusal's code and words, as any client of the API is told them.
async fn ask(env: &Env, ctx: &Context, cfg: &'static Config, platform: &str, keys: &Keys, ask: &Ask) -> Result<Vec<u8>, (String, String)> {
    let failed = |e: CellError| (code_of(e.code), e.public_message());
    let (status, bytes) = asked(env, ctx, cfg, platform, keys, ask).await.map_err(failed)?;
    if (200..300).contains(&status) {
        return Ok(bytes);
    }
    match serde_json::from_slice::<Said>(&bytes) {
        Ok(said) => Err((said.error, said.message)),
        Err(_) => Err((String::from("upstream_failed"), format!("the platform answered {status}"))),
    }
}

/// An error code as the API's answers name it.
fn code_of(code: ErrorCode) -> String {
    serde_json::to_string(&code).map(|c| c.trim_matches('"').to_string()).unwrap_or_default()
}

async fn asked(env: &Env, ctx: &Context, cfg: &'static Config, platform: &str, keys: &Keys, ask: &Ask) -> CellResult<(u16, Vec<u8>)> {
    let url = Url::parse(&format!("{platform}{}", ask.path)).map_err(|e| CellError::host(format!("an ask's URL: {e}")))?;
    let body = match &ask.body {
        Some(b) => serde_json::to_string(b).map_err(|e| CellError::host(format!("an ask's body: {e}")))?,
        None => String::new(),
    };
    let method = match ask.method {
        "GET" => Method::Get,
        "POST" => Method::Post,
        other => return Err(CellError::host(format!("an ask's method {other}"))),
    };
    let headers = Headers::new();
    headers.set("authorization", &keys.header(ask.method, url.as_str(), body.as_bytes(), crate::js::now_ms() / 1000))?;
    let mut init = RequestInit::new();
    if !body.is_empty() {
        headers.set("content-type", "application/json")?;
        init.with_body(Some(body.into()));
    }
    init.with_method(method).with_headers(headers);
    let req = Request::new_with_init(url.as_str(), &init)?;
    let reference = crate::error::reference_of(&req)?;
    // the platform's own routes, as any request of the API meets them
    let answered = match Box::pin(crate::platform_answer(req, env, ctx, cfg, url)).await {
        Ok(resp) => resp,
        Err(e) => e.public_response(&reference)?,
    };
    let mut resp = crate::error::public_answer(answered, &reference).await?;
    let status = resp.status_code();
    let (bytes, cut) = crate::cs::read_answer(&mut resp, limits::BODY_MAX_BYTES).await?;
    if cut {
        return Err(CellError::too_large("an answer", limits::BODY_MAX_BYTES + 1, limits::BODY_MAX_BYTES));
    }
    Ok((status, bytes))
}
