//! A person's places (FIN-1266; docs/api.md, "Places";
//! `fragment_core::places`): the router's side. Which places are a
//! person's is the deployment's list (`orgs::private_home`); the
//! registry keeps each place's key and its one-use tickets
//! (`registry/places.rs`). A place's key acts here as its person, as the
//! CLI's does: what it may do is decided where every caller's is
//! (`fragment_core::permit`), by whom it is.

use fragment_core::places::{self, Cors, HomeOf};
use fragment_core::npub;
use fragment_nip98::Payload;
use fragment_proto::{ErrorCode, IdentityView, PlaceView};
use worker::*;

use crate::config::Config;
use crate::error::{CellError, CellResult};
use crate::registry::calls;
use crate::registry::places::{PairBegin, PairPlace, PlaceKeyOf, PlaceKeyPaired, WatchTicketMint};
use fragment_proto::PlacePaired;
use crate::{ask_registry, auth, authenticate, json_response::json_answer, names_for, read_body, FOR_HONORED};

/// A pairing's body, and a live list's ticket's: a ticket, or nothing.
const BODY_MAX_BYTES: usize = 256;

/// The places a person's own view names (`me.places`): each private home
/// the deployment lists for them, once by its origin (a door may be
/// listed under two of their keys), with the key it acts here with once
/// paired (its newest, while live). None listed, none.
pub(crate) fn places_of(cfg: &Config, view: &IdentityView) -> Vec<PlaceView> {
    let mut places: Vec<PlaceView> = vec![];
    for home in crate::orgs::private_homes(cfg, view) {
        let origin = home.origin();
        if places.iter().any(|p| p.origin == origin) {
            continue;
        }
        let key = view.keys.iter().rev().find(|k| k.revoked_at.is_none() && k.place.as_deref() == Some(origin.as_str())).map(|k| k.npub.clone());
        places.push(PlaceView { origin, key });
    }
    places
}

/// `GET /places/pair?for=&key=&state=`: a place of the signed-in
/// person's pairs its key, with no page between. Their place's page sent
/// the browser here; a one-use ticket for that key goes back to that
/// place's own page alone (`places::paired_url`), which the place redeems
/// signed by the key (`pair`). Signed out, they sign in first and come
/// back. A place that is not theirs is told so, and is sent nothing.
pub(crate) async fn pair_page(req: &Request, env: &Env, cfg: &Config, url: &Url) -> CellResult<Response> {
    let asked = (auth::query(url, "for"), auth::query(url, "key").as_deref().and_then(npub::parse), auth::query(url, "state"));
    let (Some(origin), Some(key), Some(state)) = asked else {
        return refused(400, "This link pairs a place of yours: it names the place, its key and its state.");
    };
    if !places::state_ok(&state) {
        return refused(400, "This link's state is not one a place makes.");
    }
    let back = crate::path_and_query(url);
    let Some(token) = auth::platform_session_token(req, url)? else { return auth::to_login(&cfg.platform(), &back) };
    let view = match ask_registry(env, &calls::View { identity: None, by: calls::By::Session(token.clone()) }).await {
        Ok(view) => view,
        Err(e) if e.code == ErrorCode::Unauthenticated => return auth::to_login(&cfg.platform(), &back),
        Err(e) => return Err(e),
    };
    // the ticket goes to a place of theirs the deployment lists, or nowhere
    if !places_of(cfg, &view).iter().any(|p| p.origin == origin) {
        return refused(403, "This place is not one of yours here, so nothing was sent to it.");
    }
    let begun = match ask_registry(env, &PairBegin { token, origin: origin.clone(), key }).await {
        Ok(begun) => begun,
        // a key someone holds, or revoked (409); no room for another key of theirs (400)
        Err(e) if e.code == ErrorCode::Conflict || e.code == ErrorCode::Forbidden || e.code == ErrorCode::InvalidRequest => return refused(e.code.status(), &auth::esc(&e.message)),
        Err(e) => return Err(e),
    };
    let mut resp = auth::redirect(&places::paired_url(&origin, &begun.ticket, &state), &[])?;
    // the ticket rides in the URL's fragment, which no `Referer` carries;
    // this page names none either
    resp.headers_mut().set("referrer-policy", "no-referrer")?;
    auth::unframed(resp.headers())?;
    Ok(resp)
}

/// Why a pairing went nowhere, as a page: its link is a browser's.
fn refused(status: u16, why: &str) -> CellResult<Response> {
    auth::page(status, "Not paired", &format!("<p>{why}</p>"))
}

/// `POST /api/places/pair` `{ticket}`: a place redeems its pairing's
/// ticket, signed by the key it names (`PlacePaired`). A key added is
/// mailed to its person, as every key added to them is.
pub(crate) async fn pair(mut req: Request, env: &Env, ctx: &Context, url: &Url) -> CellResult<Response> {
    if names_for(&req, url)? {
        return Err(CellError::invalid(FOR_HONORED));
    }
    let body = read_body(&mut req, BODY_MAX_BYTES).await?;
    let key = authenticate(&req, url, Payload::Read(&body))?;
    let asked: fragment_proto::PairPlace = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
    if !places::ticket_ok(&asked.ticket) {
        return Err(CellError::invalid("a ticket is what this deployment sent the place: 64 lower-case hex"));
    }
    let paired = ask_registry(env, &PairPlace { key: key.clone(), ticket: asked.ticket }).await?;
    if paired.added {
        auth::mail_key_added(ctx, env, paired.email.as_deref(), &key, fragment_core::mail::KeyHow::Place(&paired.origin));
    }
    json_answer(&PlacePaired { identity: paired.identity, origin: paired.origin })
}

/// `POST /api/fragments/watch/ticket`: a place's key asks for a ticket
/// that opens its person's live list from its page
/// (`GET /api/fragments/watch?ticket=`), which a browser's socket cannot
/// sign. A key that is no place's is 403: it signs the socket itself.
pub(crate) async fn watch_ticket(mut req: Request, env: &Env, url: &Url) -> CellResult<Response> {
    if names_for(&req, url)? {
        return Err(CellError::invalid(FOR_HONORED));
    }
    let body = read_body(&mut req, BODY_MAX_BYTES).await?;
    let key = authenticate(&req, url, Payload::Read(&body))?;
    json_answer(&ask_registry(env, &WatchTicketMint { key }).await?)
}

/// What the API says across origins to `req` on the platform's host
/// (`places::cors`): a listed place's page reads a signed call's answer,
/// and nothing a cookie made.
pub(crate) fn cors_of(req: &Request, cfg: &Config, path: &str) -> CellResult<Cors> {
    let h = req.headers();
    let origin = h.get("origin")?;
    let signed = h.has("authorization")?;
    let preflight = h.has("access-control-request-method")?;
    Ok(places::cors(path, req.method().as_ref(), origin.as_deref(), signed, preflight, &cfg.private_homes))
}

/// A preflight's answer: what a place's page may send, and nothing done.
pub(crate) fn preflight(origin: &str) -> CellResult<Response> {
    let h = Headers::new();
    h.set("access-control-allow-origin", origin)?;
    h.set("access-control-allow-methods", places::ALLOW_METHODS)?;
    h.set("access-control-allow-headers", places::ALLOW_HEADERS)?;
    h.set("access-control-max-age", &places::PREFLIGHT_MAX_AGE_S.to_string())?;
    h.set("vary", "origin")?;
    Ok(Response::empty()?.with_status(204).with_headers(h))
}

/// A signed call's answer, readable at the place that asked (`origin`).
pub(crate) fn readable_at(resp: Response, origin: &str) -> CellResult<Response> {
    let h = resp.headers().clone();
    h.set("access-control-allow-origin", origin)?;
    h.set("access-control-expose-headers", places::EXPOSE_HEADERS)?;
    h.append("vary", "origin")?;
    Ok(resp.with_headers(h))
}

// ---- a private home's side: the key it keeps for its owner at its
// platform (`HomeOf`), which its shell signs that platform's calls with.

/// What the home's platform answers it, read at most: a ticket's pairing,
/// or a frame's link.
const PLATFORM_ANSWER_MAX_BYTES: usize = 8 * 1024;

/// The home this cell is, for the session `token`'s person when they are
/// its owner (`permit::home_owner`, by their email). No home, 404; a
/// session not live, 401; anyone else the home lets in, 403.
async fn home_for_owner<'a>(env: &Env, cfg: &'a Config, token: String) -> CellResult<&'a HomeOf> {
    let home = cfg.home_of.as_ref().ok_or_else(|| CellError::new(ErrorCode::NotFound, "this is no private home: it keeps no key for another place"))?;
    let live = ask_registry(env, &calls::Session { token, fragment: None, frame: false }).await?;
    if !fragment_core::permit::home_owner(Some(&home.email), live.email.as_deref()) {
        return Err(CellError::new(ErrorCode::Forbidden, "this home's key for its platform is its owner's alone"));
    }
    Ok(home)
}

/// `GET`, `POST` and `DELETE /api/places/key` (docs/api.md, "Places"): at
/// a private home, the key it keeps for its owner at its platform, to the
/// owner's shell alone (its session on this origin: a signature, an
/// agent's or the CLI's, is refused). `GET` answers it, made the first
/// time. `POST {ticket}` redeems the ticket the platform sent this page,
/// signed by the key, and keeps that the key is paired. `DELETE ?key=<npub>`
/// forgets that key, as one the platform revoked, and answers the next.
pub(crate) async fn key(mut req: Request, env: &Env, cfg: &Config, url: &Url) -> CellResult<Response> {
    let Some(token) = crate::shell_session(cfg, &req, url)? else {
        return Err(CellError::new(ErrorCode::Unauthenticated, "sign in to your home on its own page: its key is its owner's shell's"));
    };
    let home = home_for_owner(env, cfg, token).await?;
    let method = req.method();
    let forget = match method {
        Method::Delete => {
            let named = url.query_pairs().find(|(k, _)| k == "key").map(|(_, v)| v.into_owned()).unwrap_or_default();
            Some(npub::parse(&named).ok_or_else(|| CellError::invalid("name the key the platform revoked: ?key=<npub>"))?)
        }
        _ => None,
    };
    let ticket = match method {
        Method::Post => {
            let body = read_body(&mut req, BODY_MAX_BYTES).await?;
            let pair: fragment_proto::PairPlace = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            if !places::ticket_ok(&pair.ticket) {
                return Err(CellError::invalid("a pairing's ticket is 64 hex, as the platform sent it"));
            }
            Some(pair.ticket)
        }
        Method::Get | Method::Delete => None,
        _ => return Err(CellError::new(ErrorCode::NotFound, "GET, POST or DELETE a home's key")),
    };
    let mut held = ask_registry(env, &PlaceKeyOf { place: home.platform.clone(), forget }).await?;
    if let Some(ticket) = ticket {
        let body = serde_json::to_vec(&fragment_proto::PairPlace { ticket }).map_err(|e| CellError::host(format!("a pairing's body: {e}")))?;
        let (status, answer) = ask_platform(home, &held.secret, Method::Post, places::PAIR_API_PATH, Some(&body)).await?;
        if status != 200 {
            return Err(refused_there(status, &answer));
        }
        held.paired = ask_registry(env, &PlaceKeyPaired { place: home.platform.clone(), pubkey: held.pubkey.clone() }).await?.kept;
    }
    json_answer(&fragment_proto::PlaceKey {
        platform: home.platform.clone(),
        fragments: home.fragments.clone(),
        email: home.email.clone(),
        key: npub::encode(&held.pubkey),
        paired: held.paired,
    })
}

/// A call to sign, at most: its method, its URL and its body's hash.
const SIGN_MAX_BYTES: usize = 4 * 1024;

/// `POST /api/places/sign` (docs/api.md, "Places"): at a private home, one
/// call of its owner's shell to the home's platform, signed by the home's
/// key, which never leaves the home. Only a call there (a URL on the
/// platform's origin, under `/api/`, written as a URL writes itself), by a
/// method its API takes, with its body's SHA-256 when it sends one; and
/// only while the key is paired (409: the shell pairs it first).
pub(crate) async fn sign(mut req: Request, env: &Env, cfg: &Config, url: &Url) -> CellResult<Response> {
    let Some(token) = crate::shell_session(cfg, &req, url)? else {
        return Err(CellError::new(ErrorCode::Unauthenticated, "sign in to your home on its own page: its key signs its owner's shell's calls alone"));
    };
    let home = home_for_owner(env, cfg, token).await?;
    let body = read_body(&mut req, SIGN_MAX_BYTES).await?;
    let ask: fragment_proto::PlaceSign = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
    if !places::sign_ok(&home.platform, &ask.method, &ask.url, ask.payload.as_deref()) {
        return Err(CellError::invalid("a home signs a call to its own platform's API alone: GET, POST, PUT or DELETE, its URL in full, and its body's SHA-256 in 64 hex"));
    }
    let held = ask_registry(env, &PlaceKeyOf { place: home.platform.clone(), forget: None }).await?;
    if !held.paired {
        return Err(CellError::new(ErrorCode::Conflict, "this home's key is not paired with its platform yet: pair it first"));
    }
    let keys = fragment_nip98::Keys::from_secret_hex(&held.secret).ok_or_else(|| CellError::host("a home's key is no nostr key"))?;
    json_answer(&fragment_proto::PlaceSigned { authorization: keys.header_for_payload(&ask.method, &ask.url, ask.payload.as_deref(), crate::js::now_ms() / 1000) })
}

/// The home's platform asked `method path`, signed by the home's key
/// (`secret`), with `body` as JSON: its status and answer, read whole (at
/// most `PLATFORM_ANSWER_MAX_BYTES`; a longer one, none). Never followed
/// anywhere it redirects, and nothing of it logged.
async fn ask_platform(home: &HomeOf, secret: &str, method: Method, path: &str, body: Option<&[u8]>) -> CellResult<(u16, Vec<u8>)> {
    let keys = fragment_nip98::Keys::from_secret_hex(secret).ok_or_else(|| CellError::host("a home's key is no nostr key"))?;
    let url = format!("{}{path}", home.platform);
    let headers = Headers::new();
    headers.set("accept", "application/json")?;
    headers.set("authorization", &keys.header(method.as_ref(), &url, body.unwrap_or_default(), crate::js::now_ms() / 1000))?;
    if body.is_some() {
        headers.set("content-type", "application/json")?;
    }
    let mut init = RequestInit::new();
    init.with_method(method).with_headers(headers).with_redirect(RequestRedirect::Manual);
    if let Some(body) = body {
        init.with_body(Some(js_sys::Uint8Array::from(body).into()));
    }
    let a = crate::cs::fetch_all(Request::new_with_init(&url, &init)?, crate::keys::VENDOR_TIMEOUT, PLATFORM_ANSWER_MAX_BYTES)
        .await
        .map_err(|_| CellError::new(ErrorCode::UpstreamFailed, "your platform did not answer your home: try again"))?;
    Ok((a.status, if a.cut { Vec::new() } else { a.body }))
}

/// The platform's refusal, said by the home: what it said when it said
/// it in its own words (a key it revoked is 409 there and here), and
/// 502 for an answer that is no refusal of its.
fn refused_there(status: u16, answer: &[u8]) -> CellError {
    #[derive(serde::Deserialize)]
    struct Said {
        message: String,
    }
    let said = serde_json::from_slice::<Said>(answer).map(|s| s.message.chars().take(200).collect::<String>());
    match (status, said) {
        (409, Ok(why)) => CellError::new(ErrorCode::Conflict, why),
        (400..=499, Ok(why)) => CellError::new(ErrorCode::InvalidRequest, why),
        _ => CellError::new(ErrorCode::UpstreamFailed, format!("your platform answered your home {status}: try again")),
    }
}

/// What a frame of the home's page gets for one of its platform's
/// fragments (`frame_at`).
pub(crate) enum MintedThere {
    /// The fragment's one-use sign-in, on its origin there.
    To(String),
    /// The fragment asks the person first: a page no frame shows.
    Consent,
    /// The home's key is not paired, or the platform refused it.
    SignedOut,
}

/// `GET /auth/frame?at=<platform>&name=&return=` at a private home: a
/// frame of its shell's page signed in to its platform's fragment `name`
/// at `back`, for the owner (`token`, their session here) by the home's
/// key: `POST /api/f/{name}/session` there, with this home's page as the
/// embedder, so its answers show in this page's frames alone. `at` is the
/// home's platform, or none is minted.
pub(crate) async fn frame_at(env: &Env, cfg: &Config, token: String, at: &str, name: &str, back: &str) -> CellResult<MintedThere> {
    let home = home_for_owner(env, cfg, token).await?;
    if home.platform != at {
        return Err(CellError::new(ErrorCode::NotFound, "a home frames its own platform's pages alone"));
    }
    let held = ask_registry(env, &PlaceKeyOf { place: home.platform.clone(), forget: None }).await?;
    if !held.paired {
        return Ok(MintedThere::SignedOut);
    }
    let body = serde_json::to_vec(&serde_json::json!({ "returnTo": back, "embedder": cfg.platform() })).map_err(|e| CellError::host(format!("a frame's ask: {e}")))?;
    let (status, answer) = ask_platform(home, &held.secret, Method::Post, &format!("/api/f/{name}/session"), Some(&body)).await?;
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Minted {
        consent_required: bool,
        url: Option<String>,
    }
    match (status, serde_json::from_slice::<Minted>(&answer)) {
        (200, Ok(Minted { consent_required: true, .. })) => Ok(MintedThere::Consent),
        (200, Ok(Minted { url: Some(to), .. })) if signin_of(home, name, &to) => Ok(MintedThere::To(to)),
        (200, _) => Err(CellError::new(ErrorCode::UpstreamFailed, "your platform answered your home a frame's link that is none")),
        (401 | 403, _) => Ok(MintedThere::SignedOut),
        (status, _) => Err(refused_there(status, &answer)),
    }
}

/// Whether `to` is `name`'s sign-in on its own origin at the home's
/// platform, as its fragments' origin names it: the one place a frame of
/// the home's page goes for it.
fn signin_of(home: &HomeOf, name: &str, to: &str) -> bool {
    to.starts_with(&format!("{}/__signin?token=", home.fragments.replace(places::NAME_MARK, name)))
}
