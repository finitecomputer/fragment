//! The fragment platform on Cloudflare Workers, in Rust.
//!
//! The router (this file's `fetch`) verifies NIP-98, bounds request
//! bodies, decides which fragment a request is for, and hands it to that
//! fragment's supervisor (`fragment.rs`). On the control API it asks the
//! registry (`registry.rs`) which identity the signing key belongs to first,
//! and hands on the identity and the key; a signed request the registry
//! cannot answer for is refused (503), never let through. A site request's
//! signer or session goes on unresolved (`routed::Credential`): the
//! fragment asks the registry only when its answer depends on who is
//! asking, so a page anyone who may see it gets alike costs no hop. The
//! public routes are docs/api.md's.
//!
//! A browser on a fragment's origin is its person through that origin's own
//! session cookie (`__signin`), looked up live like a key when it matters.
//! Which of a browser's cookies count is decided here, from the Fetch
//! Metadata it sends (`Fetched`): another fragment's page is one site with
//! this one, so only those headers say whose page asked. A socket, which
//! has no CORS, is taken only from the fragment's own page
//! (`own_page_socket`), and its cookies count only when it names one.
//!
//! `/f/<name>/…` on the platform's host redirects to the fragment's own
//! host: fragments sharing one origin could act as each other's visitors.
//! `__watch` and `__live` stay reachable there for the CLI and the
//! bridge, served as on the fragment's host.
//!
//! The suffix's own name, when the platform is elsewhere, sends a browser
//! to the platform.

// the admin Worker's build and an object's own module's reach a part of
// the crate by design (and leave the macros' imports unused), and the
// cell's build lints the rest ("Two Workers, one crate", below)
#![cfg_attr(not(feature = "cell"), allow(dead_code, unused_imports))]

// public: only the admin Worker's build calls its router (`fetch` below)
pub mod admin;
// public: only the cleaner Worker's build calls its route (`fetch` below)
pub mod cleaner;
mod across;
mod ai;
mod address;
mod alone;
mod asks;
mod owner_ask;
mod assets;
mod auth;
mod billing;
mod blobs;
mod card;
mod config;
mod connections;
mod custody;
mod channels;
mod computer;
mod deliveries;
mod diagnose;
mod doors;
mod reach;
mod ended;
mod cs;
mod error;
mod export;
mod files;
mod finite_agent;
mod fragment;
mod glance;
mod icon;
mod jobs;
mod json_response;
mod js;
mod keys;
mod ledger;
mod levers;
mod listed;
mod live;
mod mail;
mod members;
mod meter;
mod migrations;
mod models;
mod pipe;
mod notices;
mod ops;
mod orgs;
mod plane;
mod principal;
mod publish;
mod push;
mod registry;
mod routed;
mod schedules;
mod schema;
mod search;
mod searchable;
mod search_index;
mod vault;
mod runs_on;
mod serve;
mod share;
mod shell;
mod simplex_move;
mod stripe;
mod subscriptions;
mod updating;
mod wipe;

use fragment_core::permit;
use fragment_core::body::{LimitedBody, TooLarge};
use fragment_core::frames::{self, Framed};
use fragment_core::npub;
use fragment_nip98::Payload;
use fragment_proto::{limits, valid_fragment_name, CreateFragment, ErrorBody, ErrorCode, FragmentList, IdentityKind, ListedFragment, Register, Role};
use futures_util::TryStreamExt;
use std::collections::HashMap;
use serde::Deserialize;
use serde_json::{json, Value};
use worker::*;

use config::Config;
use error::{CellError, CellResult};
use principal::calls::{Own, SetOwn};
use registry::calls::{self, Call};
use routed::{Credential, Routed, Signed};

#[cfg(feature = "computer")]
pub use computer::ComputerCell;
pub use computer::ComputerEgress;
#[cfg(feature = "finite_agent")]
pub use finite_agent::FiniteAgentCell;
pub use finite_agent::PlatformEgress;
pub use fragment::FragmentCell;
pub use principal::PrincipalCell;
pub use ledger::LedgerCell;
pub use registry::RegistryCell;

/// Client headers a fragment's supervisor sees; everything else, and any
/// `x-fragment-*` a client sends, stays at the router. `sec-fetch-mode`
/// says a page's navigation (where a share link's token leaves the URL),
/// and `service-worker` a worker's script (only the platform's is served:
/// serve.rs); a page's code sets neither.
const PASSED_HEADERS: [&str; 9] =
    ["content-type", "cookie", "origin", "accept", "if-none-match", "upgrade", "range", "sec-fetch-mode", "service-worker"];

/// A WebSocket upgrade's own handshake, passed too, so the fragment's
/// Durable Object accepts the upgrade the client asked for.
pub(crate) const WEBSOCKET_HEADERS: [&str; 4] = ["sec-websocket-key", "sec-websocket-version", "sec-websocket-protocol", "sec-websocket-extensions"];

/// `PUT /api/fragments/{name}/archived`'s body, `{archived}`, `…/dock`'s,
/// `{dock}`, and `…/pinned`'s, `{pinned}`, are a few bytes.
const OWN_VIEW_BODY_MAX_BYTES: usize = 1024;
/// `PUT /api/fragments/{name}/seen` takes no body: what is read of one, to
/// refuse it.
const SEEN_BODY_MAX_BYTES: usize = 1024;

/// The agent docs on the platform's origin, for an agent with no CLI yet
/// (llmstxt.org): `fragment skill`'s text and `fragment guide`'s, the same
/// files (cli/SKILL.md, cli/GUIDE.md), so they cannot drift: the release's,
/// read from its Static Assets, their blanks filled with this deployment's
/// platform and fragments (assets.rs).
const LLMS_TXT: &fragment_templates::File = &fragment_templates::SKILL_MD;
const LLMS_FULL_TXT: &fragment_templates::File = &fragment_templates::GUIDE_MD;

// Two Workers, one crate (M19, FIN-475: the platform split by who uses
// it). The cell is this crate's default build: its router (`fetch`,
// `queue`) and every object class. The operators' admin is the same crate
// built with the `admin` feature, a Worker of its own (admin.rs): its
// `fetch` is the admin's router, and it exports no class, reaching the
// cell's objects through bindings to the cell's script. The disks' cleaner
// is a third (`cleaner`, cleaner.rs: FIN-783), which binds the bucket
// alone and exports no class either. Only the exports
// differ, each cfg'd here or at its class (its export and its object
// impl: "exported by the cell's build alone"), never the code they call:
// link-time optimization keeps in each Wasm only what its exports reach,
// so code only the admin reaches costs no fragment's isolate, and the
// objects cost the admin nothing. The one
// crate shares the cell's own callers' code (its config, errors, calls
// and sessions) without moving it into another; what it costs is the
// crate compiled twice per build (xtask/src/build.rs). In the admin's
// build most of the crate is code it never reaches by design: the cell's
// build lints all of it, the admin's router included (public above).
//
// One Worker, several Wasm modules (FIN-983): an object no other object's
// isolate needs is a Wasm module of its own in the cell's Worker, the
// crate built with its feature alone (`search_index`: SearchIndex;
// `computer`: the Computer, its egress staying the cell's; `finite_agent`:
// the platform's runtime objects, their egress the cell's too), which
// entry.mjs imports at its object's first start. An isolate that hosts
// none of its objects never instantiates it, and it deploys with the cell
// in one upload, its class and storage where they were, so a deploy stays
// atomic and a rollback is any other release. Its object's code compiles
// into its module alone (`#[cfg(feature = "search_index")]`), its callers'
// into the cell's. A build is one of these, never two at once.
#[cfg(any(
    all(feature = "cell", any(feature = "admin", feature = "search_index", feature = "computer", feature = "cleaner", feature = "finite_agent")),
    all(feature = "admin", any(feature = "search_index", feature = "computer", feature = "cleaner", feature = "finite_agent")),
    all(feature = "search_index", any(feature = "computer", feature = "cleaner", feature = "finite_agent")),
    all(feature = "computer", any(feature = "cleaner", feature = "finite_agent")),
    all(feature = "cleaner", feature = "finite_agent"),
))]
compile_error!("one build at a time: the cell's (the default feature), or `--no-default-features` with `admin`, `search_index`, `computer`, `cleaner` or `finite_agent` (xtask/src/build.rs)");

#[cfg(feature = "cell")]
#[event(queue)]
async fn queue(batch: MessageBatch<Value>, env: Env, _ctx: Context) -> Result<()> {
    // a branch deployment's queue is named for its branch after this
    if batch.queue().starts_with(meter::QUEUE) {
        return meter::consume(batch, env).await;
    }
    deliveries::consume(batch, env).await
}

#[cfg(feature = "cell")]
#[event(fetch)]
async fn fetch(req: Request, env: Env, ctx: Context) -> Result<Response> {
    let url = fragment_nip98::arrived_url(req.url()?, req.headers().get("x-forwarded-proto")?.as_deref());
    let reference = error::reference_of(&req)?;
    let resp = match route(req, &env, &ctx).await {
        // The one door every answer of the cell's leaves by: a refusal
        // still marked as an object's (`CellError::response`), on any host,
        // an early return's among them, is said here as at the edges
        // within, and the mark leaves no answer (`error::public_answer`).
        Ok(resp) => error::public_answer(resp, &reference).await?,
        Err(e) => e.public_response(&reference)?,
    };
    strict_transport(resp, url.scheme())
}

/// Every answer reached over HTTPS, on every host the cell answers (the
/// platform's, each fragment's, each computer's, an error's), tells the
/// browser to come back only over HTTPS (`answer_headers::hsts`), set
/// over any value an app or image sent. Over plain HTTP the answer is
/// left as it came, an app's own header included: a browser ignores HSTS
/// there. Cloned,
/// as `platform_origin` does, which keeps a socket's 101 and its WebSocket.
fn strict_transport(resp: Response, scheme: &str) -> Result<Response> {
    let Some(hsts) = fragment_core::answer_headers::hsts(scheme) else { return Ok(resp) };
    let h = resp.headers().clone();
    h.set("strict-transport-security", hsts)?;
    Ok(resp.with_headers(h))
}

/// The admin Worker's `fetch` (admin.rs): the requests the cell hands it.
#[cfg(feature = "admin")]
#[event(fetch)]
async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    match admin::route(req, &env).await {
        Ok(resp) => Ok(resp),
        Err(e) => e.response(),
    }
}

/// The cleaner Worker's `fetch` (cleaner.rs): a sleeping computer's pass.
#[cfg(feature = "cleaner")]
#[event(fetch)]
async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    match cleaner::route(req, &env).await {
        Ok(resp) => Ok(resp),
        Err(e) => e.response(),
    }
}

/// A request body of at most `max` bytes, read as it arrives: a declared
/// length over `max` is refused unread, and a body without one (chunked)
/// is refused at the chunk that crosses `max`, so an upload never fills
/// the router's memory before it is measured.
pub(crate) async fn read_body(req: &mut Request, max: usize) -> CellResult<Vec<u8>> {
    let too_large = |e: TooLarge| CellError::too_large("request body", e.bytes, e.max);
    let declared: Option<usize> = req.headers().get("content-length")?.and_then(|l| l.parse().ok());
    let mut body = LimitedBody::new(max, declared).map_err(too_large)?;
    if req.inner().body().is_none() {
        return Ok(body.finish());
    }
    let mut stream = req.stream()?;
    // bounded: LimitedBody refuses the chunk that would cross `max`, and the read stops
    while let Some(chunk) = stream.try_next().await? {
        body.push(&chunk).map_err(too_large)?;
    }
    Ok(body.finish())
}

/// The header the shell's own requests carry: a request from another
/// origin cannot send it without a preflight the platform never answers.
pub const SHELL_HEADER: &str = "x-fragment-shell";

/// Who asks an API request, unresolved: the key that signed it (NIP-98),
/// or, from the platform's own page (the shell), the person's platform
/// session.
pub(crate) enum Caller {
    Key(String),
    Session(String),
}

/// A request's caller: its signature when it has one; else the platform
/// session, only for the shell's own requests (`shell_session`); else the
/// unsigned request's 401.
pub(crate) fn caller(env: &Env, req: &Request, url: &Url, payload: Payload<'_>) -> CellResult<Caller> {
    if req.headers().get("authorization")?.is_none() {
        if let Some(token) = shell_session(Config::from_env(env), req, url)? {
            return Ok(Caller::Session(token));
        }
    }
    authenticate(req, url, payload).map(Caller::Key)
}

/// The platform session of a request from the shell: on the platform's
/// host, `Sec-Fetch-Site: same-origin` (a fragment's page is one site with
/// the platform where they share a zone, and its fetch carries the Lax
/// cookie; only the fetch metadata tells them apart), the shell's header,
/// and for a write the platform's exact Origin.
fn shell_session(cfg: &Config, req: &Request, url: &Url) -> CellResult<Option<String>> {
    let host = url.host_str().unwrap_or_default();
    if !cfg.is_platform_host(host) || req.headers().get(SHELL_HEADER)?.as_deref() != Some("1") {
        return Ok(None);
    }
    if req.headers().get("sec-fetch-site")?.as_deref() != Some("same-origin") {
        return Ok(None);
    }
    if !matches!(req.method(), Method::Get | Method::Head) {
        let platform = cfg.platform();
        if req.headers().get("origin")?.is_none_or(|o| o.trim_end_matches('/') != platform) {
            return Ok(None);
        }
    }
    auth::platform_session_token(req, url)
}

/// The key that signed the request (NIP-98), not yet resolved.
pub(crate) fn authenticate(req: &Request, url: &Url, payload: Payload<'_>) -> CellResult<String> {
    let header = req.headers().get("authorization")?;
    let now_s = js::now_ms() / 1000;
    fragment_nip98::verify_request(header.as_deref(), req.method().as_ref(), url, payload, now_s, limits::AUTH_WINDOW_S)
        .map_err(|e| CellError::new(ErrorCode::Unauthenticated, e.to_string()))
}

/// Asks the registry cell one of its calls (`registry/calls.rs`: the path,
/// the body, and the answer are one definition both ends compile against).
/// Its refusals pass through; not reaching it, a failure inside it, or an
/// answer that does not decode is `registry_unavailable`: nothing signed
/// is decided without it (docs/cloudflare-v1.md, R15, rule 7). A registry
/// of another release refuses the call before it reads it, and is asked
/// again a few times, then is `deploying` (routed.rs, `send_again`): a
/// deploy going out never has one release act and the other read its
/// answer (2026-10-20: an old Registry exchanged a WorkOS code and answered
/// a shape the new Worker could not read).
pub(crate) async fn ask_registry<C: Call>(env: &Env, call: &C) -> CellResult<C::Answer> {
    C::checked(ask_registry_as(env, call).await?)
}

/// `ask_registry`, its answer read as `A`: for a call whose answer is each
/// of its kinds' own (a test hook's: `calls::TestHook`), read once as the
/// one its caller asked.
pub(crate) async fn ask_registry_as<C: Call, A: serde::de::DeserializeOwned>(env: &Env, call: &C) -> CellResult<A> {
    let body = serde_json::to_string(call).map_err(|e| CellError::host(format!("a registry call: {e}")))?;
    // the one generic step is reading the answer: every call type costs
    // the cell's Wasm a parse, not a copy of the round trip
    let bytes = registry_round_trip(env, C::PATH, body).await?;
    serde_json::from_slice::<A>(&bytes).map_err(|e| registry_unavailable(format!("its answer: {e}")))
}

fn registry_unavailable(why: String) -> CellError {
    CellError::new(ErrorCode::RegistryUnavailable, format!("the identity registry did not answer ({why}); try again shortly"))
}

/// One call to the registry at `path`: its 200's body, or its refusal.
pub(crate) async fn registry_round_trip(env: &Env, path: &str, body: String) -> CellResult<Vec<u8>> {
    let make = || {
        let headers = Headers::new();
        headers.set("content-type", "application/json")?;
        let mut init = RequestInit::new();
        init.with_method(Method::Post).with_headers(headers).with_body(Some(body.as_str().into()));
        Ok(Request::new_with_init(&format!("https://registry.internal{path}"), &init)?)
    };
    // Asked once: a throw may come after the registry acted (a failure
    // inside it, a connection dropped mid-answer), and its calls are not
    // idempotent (a second Mint is a second redemption, a second
    // RegisterAgent may answer as a replay what the first one made). Its
    // refusal of this release alone is asked again: that one acted on nothing.
    let mut resp = match routed::send_again(env, "REGISTRY", registry::NAME, make).await {
        Ok(resp) => resp,
        Err(e) if e.code == ErrorCode::Deploying => return Err(e),
        Err(e) => return Err(registry_unavailable(e.message)),
    };
    let status = resp.status_code();
    let bytes = resp.bytes().await.map_err(|e| registry_unavailable(e.to_string()))?;
    if status == 200 {
        return Ok(bytes);
    }
    match serde_json::from_slice::<ErrorBody>(&bytes) {
        Ok(e) if status < 500 => Err(CellError { reason: e.reason, ..CellError::new(e.error, e.message) }),
        Ok(e) => Err(registry_unavailable(e.message)),
        Err(_) => Err(registry_unavailable(format!("status {status}"))),
    }
}

/// The identity a request's signed URL names in `for` (decision R17). Today
/// only the agent's owner (`permit::may_act_for`, checked in `signer_of`): a
/// bare claim naming anyone else is refused, since nothing proves they asked;
/// acting for another member will come with that proof (such as their own
/// signed chat record). At most one, an identity.
pub(crate) fn acting_for(url: &Url) -> CellResult<Option<String>> {
    let mut named = url.query_pairs().filter(|(k, _)| k == "for").map(|(_, v)| v.into_owned());
    let first = named.next();
    if named.next().is_some() {
        return Err(CellError::invalid("`for` is named once"));
    }
    match first {
        Some(id) if !npub::is_identity(&id) => Err(CellError::invalid(format!("`for` names an identity (an npub), not {id:?}"))),
        first => Ok(first),
    }
}

/// Whether a request names whom it acts for, by `for` or by a mandate (its
/// proof: `fragment_core::mandate`): what a route that takes neither
/// refuses (400, `FOR_HONORED`), so neither is ever silently dropped.
pub(crate) fn names_for(req: &Request, url: &Url) -> CellResult<bool> {
    Ok(acting_for(url)?.is_some() || req.headers().get(fragment_core::mandate::HEADER)?.is_some())
}

/// Where `for` is honored (`signer_for`: docs/api.md, Principals and
/// access), as a refusal elsewhere says it.
pub(crate) const FOR_HONORED: &str = "`for` is honored on a fragment's routes (/api/f/…), a search across fragments (POST /api/search), /api/fragments, the model routes (/api/models/…) and a move's copy (POST /api/migrations/stages/…/copy) only";

/// The signer of a request that must be signed, resolved, with the body
/// the router read. It acts as itself: a `for` is refused here
/// (`FOR_HONORED`), and the routes that honor one call `signer_for`.
pub(crate) async fn signer(env: &Env, req: &Request, url: &Url, body: &[u8]) -> CellResult<Signed> {
    let who = signer_of(env, req, url, Payload::Read(body), Mandates::Refused).await?;
    if who.acting_for.is_some() {
        return Err(CellError::invalid(FOR_HONORED));
    }
    Ok(who)
}

/// `signer`, honoring `for`: an agent's request acts for the identity it
/// names, capped (the fragment decides: `fragment_core::permit`).
pub(crate) async fn signer_for(env: &Env, req: &Request, url: &Url, body: &[u8]) -> CellResult<Signed> {
    signer_of(env, req, url, Payload::Read(body), Mandates::Honored).await
}

/// Whether a route takes whom an agent acts for (`for`, or a mandate: its
/// proof, docs/api.md "Who asked: mandates"): where `for` is honored
/// (`FOR_HONORED`), and nowhere else, where a mandate is 400 as `for` is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mandates {
    Honored,
    Refused,
}

/// The signer for any payload: a body the router read, or one it streams
/// through unread (a blob, whose URL names its hash). `for` is inside the
/// signed URL, and only an agent may name it, and only its own owner
/// (`permit::may_act_for`): a person acts as themselves. A mandate
/// (`fragment_core::mandate`) names whom an agent acts for with proof that
/// their own words asked it: its owner, or anyone else, who then acts as
/// themselves through it. It is checked here, beside the signature, with no
/// call but the signer's own lookup.
async fn signer_of(env: &Env, req: &Request, url: &Url, payload: Payload<'_>, mandates: Mandates) -> CellResult<Signed> {
    let acting_for = acting_for(url)?;
    let mandate = req.headers().get(fragment_core::mandate::HEADER)?;
    match (&mandate, mandates, &acting_for) {
        (None, ..) => {}
        (Some(_), Mandates::Refused, _) => return Err(CellError::invalid(FOR_HONORED)),
        (Some(_), Mandates::Honored, Some(_)) => return Err(CellError::invalid("a request names whom it acts for once: by `for`, or by a mandate")),
        (Some(_), Mandates::Honored, None) => {}
    }
    let (identity, key) = match caller(env, req, url, payload)? {
        Caller::Key(key) => (ask_registry(env, &calls::Resolve { key: key.clone() }).await?, Some(key)),
        // the shell's: a person, signed in on the platform
        Caller::Session(token) => (ask_registry(env, &calls::Session { token, fragment: None, frame: false }).await?.identity, None),
    };
    let refused = |why: &str| CellError::new(ErrorCode::Forbidden, why.to_string());
    let Some(text) = mandate else {
        if let Some(named) = &acting_for {
            permit::may_act_for(identity.kind, identity.owner.as_deref(), named).map_err(|r| refused(r.message()))?;
        }
        return Ok(Signed { identity, key, acting_for, mandated: false, mandate: None, life: None });
    };
    let m = fragment_core::mandate::open(&keys::mandate_keys(env).await?, &text, js::now_ms()).map_err(|r| refused(r.message()))?;
    if identity.kind != IdentityKind::Agent || m.agent != identity.id {
        return Err(refused("a mandate is carried only by the agent it names"));
    }
    Ok(Signed { identity, key, acting_for: Some(m.asker), mandated: true, mandate: Some(text), life: None })
}

/// Who is asking a site request, unresolved: a signature names its key
/// (verified here, which needs no registry: a bad one is still 401); a
/// browser, its session on this origin, as far as its cookies count
/// (`Fetched`), a frame's navigation by its frame cookie first. `payload`
/// is the body a signature covers (a blob upload's, streamed: its hash).
fn site_credential(req: &Request, url: &Url, payload: Payload<'_>, fetched: Fetched) -> CellResult<Option<Credential>> {
    if req.headers().get("authorization")?.is_some() {
        return Ok(Some(Credential::Key(authenticate(req, url, payload)?)));
    }
    let site = if fetched.site { auth::site_token(req, url)?.map(Credential::Session) } else { None };
    let frame = if fetched.frame { auth::frame_token(req, url)?.map(Credential::Frame) } else { None };
    Ok(if fetched.framed { frame.or(site) } else { site.or(frame) })
}

fn is_socket(req: &Request) -> CellResult<bool> {
    Ok(req.headers().get("upgrade")?.is_some_and(|u| u.eq_ignore_ascii_case("websocket")))
}

/// A WebSocket has no CORS: a browser opens one from any page to any host,
/// and every fragment's origin is one site with the others, so a page on
/// another fragment's origin (its author's code, or an agent's) would bring
/// this origin's cookies along (its session, its share link, its visitor)
/// and read the fragment as them. A browser names the page on every
/// upgrade (`Origin`), so a socket is taken only from the fragment's own
/// page: another origin, `null` included, is refused before anything of
/// the visitor's is read.
fn own_page_socket(req: &Request, cfg: &Config, url: &Url, name: &str) -> CellResult<()> {
    if !is_socket(req)? {
        return Ok(());
    }
    match req.headers().get("origin")? {
        Some(o) if o != cfg.origin(url, name) => Err(CellError::new(ErrorCode::Forbidden, "a fragment's socket opens from its own page")),
        _ => Ok(()),
    }
}

/// Which of a browser's cookies count on a fragment's origin, from the
/// Fetch Metadata it sends (`Sec-Fetch-*`, which no page's script sets;
/// docs/api.md, Which cookies count). Every fragment is one site with
/// the others, so a SameSite=Lax cookie rides along on another fragment's
/// images, scripts, fetches, and forms; these headers say whose page asked:
///
/// - the fragment's own page (`same-origin`): all of them;
/// - a top-level navigation (GET or HEAD, from anywhere): the origin's own
///   (`fragment_site`, `fragview`, `fragment_anon`, each `__Host-` over https), as Lax means them;
/// - a frame's navigation (an `iframe`, or an `object` or `embed`, which
///   show a page too): the frame cookie (`/auth/frame`'s), and the answer
///   shows only in the page that framed it (`bound`);
/// - anything else from another page (an image, a script, a fetch, a form
///   or a POST navigation): none, so it is served as to a stranger;
/// - no Fetch Metadata (a browser from before 2023, or not a browser): the
///   origin's own, as before;
/// - a socket: those of a page that names itself (`own_page_socket` took
///   it only from this one's); an upgrade that names no page is no
///   browser's, so its cookies are no one's (the CLI signs instead).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Fetched {
    /// The origin's own cookies count.
    pub site: bool,
    /// The frame cookie counts.
    pub frame: bool,
    /// A frame's navigation.
    pub framed: bool,
    /// A navigation: a top-level one or a frame's, or one without Fetch Metadata.
    pub navigation: bool,
}

pub(crate) fn fetched(req: &Request) -> CellResult<Fetched> {
    if is_socket(req)? {
        let named = req.headers().get("origin")?.is_some();
        return Ok(Fetched { site: named, frame: named, framed: false, navigation: false });
    }
    let header = |k: &str| req.headers().get(k).map(Option::unwrap_or_default);
    let site = header("sec-fetch-site")?;
    if site.is_empty() {
        return Ok(Fetched { site: true, frame: false, framed: false, navigation: true });
    }
    let get = matches!(req.method(), Method::Get | Method::Head);
    let dest = header("sec-fetch-dest")?;
    let framed = get && matches!(dest.as_str(), "iframe" | "frame" | "object" | "embed");
    let top = get && dest == "document" && header("sec-fetch-mode")? == "navigate";
    let own = site == "same-origin";
    Ok(Fetched { site: own || top, frame: own || framed, framed, navigation: top || framed })
}

/// A navigation's answer: it differs by the kind of navigation (`Vary`),
/// and a frame's (`ancestors`: `fragment_core::frames::ancestors`) shows
/// only in the pages that names: this origin's own, and, for a frame
/// session its mint made (`/auth/frame`) or a stranger's answer, the
/// platform's. It is never reused from a cache without that. An app's own
/// policy stays: a second one only narrows it.
fn bound(resp: Response, ancestors: Option<&str>) -> CellResult<Response> {
    let h = resp.headers().clone();
    h.append("vary", "sec-fetch-dest")?;
    if let Some(ancestors) = ancestors {
        h.append("content-security-policy", &format!("frame-ancestors {ancestors}"))?;
        h.set("cache-control", "private, no-cache")?;
    }
    Ok(resp.with_headers(h))
}

/// The identity a path names: `None` for `me`, whoever signed.
fn named_identity(who: &str) -> CellResult<Option<String>> {
    if who == "me" {
        return Ok(None);
    }
    if npub::is_identity(who) {
        return Ok(Some(who.to_string()));
    }
    Err(CellError::invalid(format!("{who:?} is not an identity (an npub) or `me`")))
}

/// Names drawn for one create from a label, at most: a draw taken (2^20
/// names a label) is drawn again.
const NAME_DRAWS: usize = 3;

/// Makes a fragment for a person: the API's create (the shell's catalog
/// calls it), the one door every fragment is made through (an agent's or a
/// template's included). It is named in full by its caller, or from a
/// label with a random suffix (decision 47). An agent makes one for its
/// owner: the owner's (billed to them, in their list), with the agent an
/// editor of it. Its maker's ledger is asked first: a guest makes none
/// (Paul, 2026-10-03), nor does someone whose fragments are read-only past
/// the overdraft.
pub(crate) async fn create_fragment(env: &Env, cfg: &Config, url: &Url, mut create: CreateFragment, principal: Signed) -> CellResult<Response> {
    let (maker, agent) = match principal.kind {
        IdentityKind::Person => (principal, None),
        IdentityKind::Agent => {
            let owner = principal.owner.clone().ok_or_else(|| CellError::host(format!("{} {} has no owner", principal.kind.as_str(), principal.id)))?;
            let identity = fragment_proto::Identity { id: owner, kind: IdentityKind::Person, owner: None, held: None };
            (Signed::new(identity, None), Some(principal.identity.id))
        }
    };
    assert_eq!(maker.kind, IdentityKind::Person, "a fragment is a person's: an agent's maker is its owner");
    // the names to try, in turn: the one asked for, or draws from a label
    let names: Vec<String> = match (create.name.is_empty(), create.label.take()) {
        (false, None) if valid_fragment_name(&create.name) => vec![create.name.clone()],
        (true, Some(label)) if fragment_proto::valid_label(&label) => (0..NAME_DRAWS).map(|_| fragment_proto::fragment_name(&label, js::random_bytes::<3>())).collect(),
        (false, None) => return Err(CellError::invalid(format!("{:?} is no fragment's name: a name is <label>--<suffix> (todo--k3x9); to have one made, send its label", create.name))),
        (true, Some(_)) => {
            let room = fragment_proto::label_room(cfg.host_label_suffix());
            return Err(CellError::invalid(format!("a label is lowercase letters, digits, and single dashes, not starting or ending with one, at most {room} bytes here (docs/api.md, Names)")));
        }
        _ => return Err(CellError::invalid("a create names a label (the platform adds its suffix) or a name in full, one of the two")),
    };
    // its host is one DNS label, its mark included: refused, never cut
    fragment_core::names::host_fits(&names[0], cfg.host_label_suffix()).map_err(CellError::invalid)?;
    // what it waited on, for its client (`Server-Timing`): the router's
    // here, the object's (fragment.rs `create`) after them
    let mut laps = js::Laps::start();
    may_create(env, &maker.id).await?;
    laps.lap("ledger");
    let drawn = names.len() > 1;
    let mut made = None;
    // bounded: at most NAME_DRAWS names
    for name in names {
        create.name = name;
        let body = serde_json::to_vec(&create).map_err(|e| CellError::host(e.to_string()))?;
        // a fresh request: nothing of the caller's but what the router decided
        let bare = Request::new(url.as_str(), Method::Post)?;
        let routed = Routed { name: create.name.clone(), url: url.clone(), signed: Some(maker.clone()), credential: None };
        let answer = forward(env, &bare, bytes_body(body), Forward { routed, inner: "/create".into(), extra: vec![] }).await?;
        laps.lap("object");
        // a drawn name someone holds already: draw again
        if drawn && answer.status_code() == ErrorCode::AlreadyExists.status() {
            continue;
        }
        made = Some(answer);
        break;
    }
    let made = made.ok_or_else(|| CellError::new(ErrorCode::AlreadyExists, format!("{NAME_DRAWS} names drawn for this label were all taken: try again")))?;
    if let (Some(agent), 200) = (agent, made.status_code()) {
        let put = Request::new(url.as_str(), Method::Put)?;
        // a connector has no editor but its owner: its maker's agent views it (doors.rs)
        let connector = create.template.as_deref().is_some_and(|t| fragment_templates::blessed::CONNECTORS.contains(&t));
        let role = serde_json::to_vec(&json!({ "role": if connector { "viewer" } else { "editor" } })).map_err(|e| CellError::host(e.to_string()))?;
        let routed = Routed { name: create.name.clone(), url: url.clone(), signed: Some(maker), credential: None };
        let mut added = forward(env, &put, bytes_body(role), Forward { routed, inner: format!("/api/members/{agent}"), extra: vec![] }).await?;
        if added.status_code() != 200 {
            return Err(CellError::host(format!("{} was made, but its agent was not made a member: {}", create.name, added.text().await.unwrap_or_default())));
        }
        laps.lap("agent");
    }
    Ok(laps.stamp(made)?)
}

/// `GET /api/fragments/watch`: a socket on which the caller's list says
/// it changed (principal.rs, Watching). A key signs it (the CLI's); the
/// shell opens it with the platform session, which a socket carries
/// without the shell's header (a browser sets none on an upgrade), so it
/// counts only on the platform's host from the platform's own page: a
/// socket has no CORS, and a browser names its page on every upgrade
/// (`Origin`). One from any other page, a fragment's (one site with the
/// platform, so its cookie rides along) or none, is no one's.
async fn watch_list(req: &Request, env: &Env, cfg: &Config, url: &Url) -> CellResult<Response> {
    if !is_socket(req)? {
        return Err(CellError::invalid("/api/fragments/watch is a WebSocket; send Upgrade: websocket"));
    }
    let identity = match req.headers().get("authorization")? {
        Some(_) => signer(env, req, url, &[]).await?.identity.id,
        None => {
            let platform = cfg.platform();
            let own_page = cfg.is_platform_host(url.host_str().unwrap_or_default())
                && req.headers().get("origin")?.is_some_and(|o| o.trim_end_matches('/') == platform);
            let token = if own_page { auth::platform_session_token(req, url)? } else { None };
            let token = token.ok_or_else(|| CellError::new(ErrorCode::Unauthenticated, "sign in: a list is watched from the platform's own page, or signed"))?;
            ask_registry(env, &calls::Session { token, fragment: None, frame: false }).await?.identity.id
        }
    };
    principal::watch(env, &identity, req).await
}

/// Whether `maker`'s ledger lets them make a fragment (`Spend::Create`):
/// its refusal is theirs to read, 403 for a guest and 402 past the
/// overdraft. A ledger that does not answer refuses nothing, as a write's
/// does (meter.rs `writable`): making a fragment is the product, and an
/// outage lets at most a guest's fragment through, billed nothing.
async fn may_create(env: &Env, maker: &str) -> CellResult<()> {
    let may = ledger::MaySpend { spend: fragment_core::ledger::Spend::Create, fragment: None, by_owner: true };
    match ledger::ask(env, maker, &may).await {
        Ok(_) => Ok(()),
        Err(e) if e.refused.is_some() => Err(CellError::new(e.code, e.message)),
        Err(e) => {
            console_error!("{}", json!({ "event": "create.standing-unknown", "maker": maker, "error": e.code }));
            Ok(())
        }
    }
}

/// A picture refused (`fragment_core::face`): one too large is 413, one
/// that is no picture 400.
pub(crate) fn picture_refused(r: fragment_core::face::Refused, what: &str) -> CellError {
    let code = match r {
        fragment_core::face::Refused::TooLarge(_) => ErrorCode::TooLarge,
        fragment_core::face::Refused::NotAnImage => ErrorCode::InvalidRequest,
    };
    CellError::new(code, r.message(what))
}

/// `GET /api/identities/<npub>/picture`: anyone may see an identity's
/// picture (a page shows it beside their name). A person's is the
/// registry's; an agent's is its agent fragment's `avatar.png` at live,
/// which that fragment answers (docs/api.md, "An agent's name and picture").
async fn picture(env: &Env, identity: &str) -> CellResult<Response> {
    if !npub::is_identity(identity) {
        return Err(CellError::new(ErrorCode::NotFound, format!("{identity:?} is no identity")));
    }
    let none = || CellError::new(ErrorCode::NotFound, format!("{identity} has no picture"));
    let Some(picture) = ask_registry(env, &calls::PictureOf { identity: identity.to_string() }).await? else {
        let named = ask_registry(env, &calls::Profiles { ids: vec![identity.to_string()], emails_of: vec![] }).await?;
        let agent = named.profiles.get(identity).filter(|p| p.kind == IdentityKind::Agent);
        let fragment = agent.and_then(|p| p.fragment.clone()).ok_or_else(none)?;
        return fragment::pass(env, &fragment, &fragment::calls::Picture {}).await;
    };
    let blob = js::blob_get(env, js::BLOBS, &format!("pictures/{}", picture.sha), None).await?.ok_or_else(|| CellError::host("a picture's bytes are missing"))?;
    let headers = Headers::new();
    headers.set("content-type", &picture.mime)?;
    headers.set("cache-control", "public, max-age=300")?;
    headers.set("x-content-type-options", "nosniff")?;
    Ok(Response::from_body(ResponseBody::Stream(blob.body))?.with_headers(headers))
}

fn key_in_path(k: &str) -> CellResult<String> {
    npub::parse(k).ok_or_else(|| CellError::invalid(format!("{k:?} is not an npub or a 64-hex key")))
}

/// The key a key proof in a body proves, for this request and its signer.
fn proven_key(proof: &str, req: &Request, url: &Url, signer_key: &str) -> CellResult<String> {
    let now_s = js::now_ms() / 1000;
    let key = fragment_nip98::verify_proof(proof, req.method().as_ref(), url.as_str(), signer_key, now_s, limits::AUTH_WINDOW_S)
        .map_err(|e| CellError::invalid(format!("proof: {e}")))?;
    if key == signer_key {
        return Err(CellError::invalid("proof: the new key must not be the key that signs the request"));
    }
    Ok(key)
}

pub(crate) use json_response::{json_answer, json_passed};

/// Resolves the owner whose Session Archive placement is addressed by
/// `/api/sessions/placement*`. Only the owner themselves or their own agent
/// acting explicitly `for=<owner>` (and at editor role or above for mutations)
/// may access it.
fn session_placement_owner(principal: &Signed, mutating: bool) -> CellResult<String> {
    if principal.other_asker().is_some() {
        return Err(CellError::new(
            ErrorCode::Forbidden,
            "an agent manages session archive placement only for its owner, never for someone else who asked it",
        ));
    }
    match principal.kind {
        IdentityKind::Person => Ok(principal.id.clone()),
        IdentityKind::Agent => {
            let owner = principal.owner.clone().ok_or_else(|| CellError::host(format!("agent {} has no owner", principal.id)))?;
            if principal.acting_for.as_deref() != Some(owner.as_str()) {
                return Err(CellError::new(
                    ErrorCode::Forbidden,
                    "an agent must act for its owner (?for=<owner>) to manage session archive placement",
                ));
            }
            if mutating && principal.held.is_some_and(|r| r < Role::Editor) {
                return Err(CellError::new(
                    ErrorCode::Forbidden,
                    "an agent held below editor cannot change session archive placement",
                ));
            }
            Ok(owner)
        }
    }
}

async fn sessions_placement_get(env: &Env, owner: &str) -> CellResult<fragment_proto::SessionPlacementState> {
    let mut state = principal::ask(env, owner, &principal::calls::GetSessionPlacement {}).await?;
    let checks = futures_util::future::join_all(state.shards.iter().map(|sh| {
        let req = fragment::calls::SessionArchivePrivacy { owner: owner.to_string() };
        async move { fragment::call(env, &sh.name, &req).await }
    }))
    .await;
    for (sh, result) in state.shards.iter_mut().zip(checks) {
        match result {
            Ok(is_private) => sh.private = is_private,
            Err(e) if e.code == ErrorCode::NotFound => sh.private = false,
            Err(e) => return Err(e),
        }
    }
    Ok(state)
}

async fn sessions_placement_commit(
    env: &Env,
    cfg: &Config,
    url: &Url,
    principal: Signed,
    ask: fragment_proto::SessionPlacementRequest,
) -> CellResult<Response> {
    let owner = session_placement_owner(&principal, true)?;
    if ask.existing.is_empty() && ask.create.is_empty() {
        return Err(CellError::invalid("placement request must include at least one existing or created shard placement"));
    }
    if ask.create.len() > limits::SESSION_PLACEMENT_CREATE_MAX {
        return Err(CellError::invalid(format!("placement request may create at most {} archive shards at once", limits::SESSION_PLACEMENT_CREATE_MAX)));
    }
    let total_keys = ask.existing.len() + ask.create.iter().map(|c| c.keys.len()).sum::<usize>();
    if total_keys == 0 || total_keys > limits::SESSION_PLACEMENT_BATCH_MAX {
        return Err(CellError::invalid(format!("placement request must name between 1 and {} conversation keys", limits::SESSION_PLACEMENT_BATCH_MAX)));
    }
    let mut seen_keys = std::collections::HashSet::with_capacity(total_keys);
    for e in &ask.existing {
        if !fragment_core::session::valid_key(&e.key) {
            return Err(CellError::invalid(format!("{:?} is not a valid session archive key", e.key)));
        }
        if !valid_fragment_name(&e.shard) {
            return Err(CellError::invalid(format!("{:?} is not a fragment's name (<label>--<suffix>)", e.shard)));
        }
        if let Some(from) = &e.replace_from {
            if !valid_fragment_name(from) {
                return Err(CellError::invalid(format!("{from:?} is not a fragment's name (<label>--<suffix>)")));
            }
        }
        if i64::try_from(e.bytes).is_err() || i64::try_from(e.chunks).is_err() || i64::try_from(e.files).is_err() {
            return Err(CellError::invalid(format!("placement budget for {:?} exceeds supported integer range", e.key)));
        }
        if !seen_keys.insert(e.key.as_str()) {
            return Err(CellError::invalid(format!("duplicate session key {:?} in placement request", e.key)));
        }
    }
    let mut create_items = Vec::new();
    for c in &ask.create {
        if c.keys.is_empty() {
            return Err(CellError::invalid("each new archive shard in a placement request must name at least one conversation key"));
        }
        if !fragment_proto::valid_label(&c.label) {
            let room = fragment_proto::label_room(cfg.host_label_suffix());
            return Err(CellError::invalid(format!("a label is lowercase letters, digits, and single dashes, not starting or ending with one, at most {room} bytes here (docs/api.md, Names)")));
        }
        let probe = fragment_proto::fragment_name(&c.label, [0u8; 3]);
        fragment_core::names::host_fits(&probe, cfg.host_label_suffix()).map_err(CellError::invalid)?;
        if c.title.trim().is_empty() || c.title.chars().count() > limits::TITLE_MAX_CHARS {
            return Err(CellError::invalid(format!("a title is 1 to {} characters", limits::TITLE_MAX_CHARS)));
        }
        for item in &c.keys {
            if !fragment_core::session::valid_key(&item.key) {
                return Err(CellError::invalid(format!("{:?} is not a valid session archive key", item.key)));
            }
            if let Some(from) = &item.replace_from {
                if !valid_fragment_name(from) {
                    return Err(CellError::invalid(format!("{from:?} is not a fragment's name (<label>--<suffix>)")));
                }
            }
            if i64::try_from(item.bytes).is_err() || i64::try_from(item.chunks).is_err() || i64::try_from(item.files).is_err() {
                return Err(CellError::invalid(format!("placement budget for {:?} exceeds supported integer range", item.key)));
            }
            if !seen_keys.insert(item.key.as_str()) {
                return Err(CellError::invalid(format!("duplicate session key {:?} in placement request", item.key)));
            }
            create_items.push(item.clone());
        }
    }
    if !ask.create.is_empty() {
        may_create(env, &owner).await?;
    }
    let token = js::random_hex::<16>();
    match principal::ask(
        env,
        &owner,
        &principal::calls::ClaimSessionPlacement {
            if_version: ask.if_version,
            existing: ask.existing.clone(),
            create_items,
            token: token.clone(),
        },
    )
    .await?
    {
        principal::calls::ClaimSessionPlacementAnswer::Committed { version, lease } => {
            json_answer(&fragment_proto::SessionPlacementApplied { version, lease, created: vec![] })
        }
        principal::calls::ClaimSessionPlacementAnswer::Reserved => {
            // Phase 2a (BEFORE creating any new shards or issuing the new lease):
            // fence every `replace_from` source shard directly in `CodeStorage`
            // so any already-admitted writer paused past expiry or across a
            // `Principal` DO restart is atomically rejected by Git-ref CAS, and
            // any conversation that ALREADY landed on the source shard (e.g.
            // lost `EndSessionCommit` response) refuses the move instead of
            // duplicating onto a second shard.
            let mut moves_by_shard: std::collections::BTreeMap<String, Vec<String>> = std::collections::BTreeMap::new();
            for e in &ask.existing {
                if let Some(from) = &e.replace_from {
                    moves_by_shard.entry(from.clone()).or_default().push(e.key.clone());
                }
            }
            for c in &ask.create {
                for item in &c.keys {
                    if let Some(from) = &item.replace_from {
                        moves_by_shard.entry(from.clone()).or_default().push(item.key.clone());
                    }
                }
            }
            for (from_shard, keys) in moves_by_shard {
                let fenced = fragment::call(
                    env,
                    &from_shard,
                    &fragment::calls::FenceSessionMove { owner: owner.clone(), keys },
                )
                .await;
                match fenced {
                    Ok(fragment::calls::FenceSessionMoveAnswer::Fenced) => {}
                    Ok(fragment::calls::FenceSessionMoveAnswer::AlreadyPresent { keys: present }) => {
                        let materialized = present.into_iter().map(|k| (k, from_shard.clone())).collect();
                        let _ = principal::ask(
                            env,
                            &owner,
                            &principal::calls::AbortSessionPlacement { token, created: vec![], materialized },
                        )
                        .await;
                        return Err(CellError::new(
                            ErrorCode::Conflict,
                            "conversation already committed on source archive shard; reload and retry",
                        )
                        .because(fragment_proto::Reason::PlacementStale));
                    }
                    Err(err) => {
                        let _ = principal::ask(
                            env,
                            &owner,
                            &principal::calls::AbortSessionPlacement { token, created: vec![], materialized: vec![] },
                        )
                        .await;
                        return Err(err);
                    }
                }
            }

            // Phase 2b: create any requested new shards.
            let mut created_pairs: Vec<(String, Vec<fragment_proto::SessionCreatePlacement>)> = Vec::with_capacity(ask.create.len());
            let mut created_summary: Vec<fragment_proto::CreatedSessionShard> = Vec::with_capacity(ask.create.len());
            let made: CellResult<()> = async {
                for spec in ask.create {
                    let cf = CreateFragment {
                        name: String::new(),
                        label: Some(spec.label.clone()),
                        visibility: Some(fragment_proto::Visibility::Members),
                        template: Some("sessions".to_string()),
                        title: Some(spec.title),
                        agent: None,
                    };
                    let mut resp = create_fragment(env, cfg, url, cf, principal.clone()).await?;
                    let status = resp.status_code();
                    let bytes = resp.bytes().await?;
                    if status != 200 {
                        return Err(crate::routed::refusal(&bytes, || format!("creating session archive shard answered {status}")));
                    }
                    let done: fragment_proto::Created = serde_json::from_slice(&bytes)
                        .map_err(|e| CellError::host(format!("session shard create answer: {e}")))?;
                    created_summary.push(fragment_proto::CreatedSessionShard { label: spec.label, name: done.name.clone() });
                    created_pairs.push((done.name, spec.keys));
                }
                Ok(())
            }
            .await;
            if let Err(err) = made {
                let created_names: Vec<String> = created_pairs.into_iter().map(|(n, _)| n).collect();
                let _ = principal::ask(
                    env,
                    &owner,
                    &principal::calls::AbortSessionPlacement { token, created: created_names, materialized: vec![] },
                )
                .await;
                return Err(err);
            }
            let version = principal::ask(
                env,
                &owner,
                &principal::calls::CommitSessionPlacement {
                    token: token.clone(),
                    existing: ask.existing,
                    created: created_pairs,
                },
            )
            .await?;
            json_answer(&fragment_proto::SessionPlacementApplied { version, lease: token, created: created_summary })
        }
    }
}

/// `GET /api/fragments?for=<asker>`, signed by an agent: the fragments it
/// reaches for whom it names (docs/cloudflare-v1.md, R17; today only its
/// owner, see `acting_for`): the asker's, where the
/// agent or its owner is in too, each with the role the agent acts with
/// there (`permit::listed_role`). A call decides again, live.
async fn reachable(env: &Env, agent: &Signed, asker: &str) -> CellResult<FragmentList> {
    let owner = agent.owner.as_deref().ok_or_else(|| CellError::host("an agent without an owner"))?;
    let list = principal::calls::List::default();
    let lists = futures_util::future::join3(principal::ask(env, asker, &list), principal::ask(env, &agent.id, &list), principal::ask(env, owner, &list));
    let (askers, own, owners) = lists.await;
    let (askers, own_list, owners_list) = (askers?, own?, owners?);
    let own: HashMap<&str, Role> = own_list.fragments.iter().map(|f| (f.name.as_str(), f.role)).collect();
    let owners: HashMap<&str, Role> = owners_list.fragments.iter().map(|f| (f.name.as_str(), f.role)).collect();
    let fragments = askers
        .fragments
        .into_iter()
        .filter_map(|f| {
            let cap = permit::Cap { agent: own.get(f.name.as_str()).copied(), owner: owners.get(f.name.as_str()).copied() };
            // the asker's own view (their search's preview and unread, their
            // archiving and their dock) stays theirs, as do the listed
            // records their role reads: the agent's capped role may read less
            let owned = f.role == Role::Owner;
            permit::listed_role(Some(f.role), cap).map(|role| ListedFragment { role, sharing: None, preview: None, preview_at: None, unread: 0, archived: false, dock: true, pinned: false, microphone: false, only_you: false, owned, listed: vec![], ..f })
        })
        .collect();
    Ok(FragmentList { fragments, limits: Some(Config::from_env(env).uploads_for(agent.identity.kind)) })
}

/// Whose ledger a signer reads: a person's own; an agent's owner's.
fn payer_of(who: &Signed) -> CellResult<String> {
    match who.kind {
        IdentityKind::Person => Ok(who.id.clone()),
        IdentityKind::Agent => who.owner.clone().ok_or_else(|| CellError::host("an agent without an owner")),
    }
}

/// An operator's command id, kept apart from every other kind's on the
/// person's ledger (`<kind>:<id>`): a grant's `g1` is not a plan's.
pub(crate) fn commanded(kind: &str, id: &str) -> CellResult<String> {
    if !fragment_core::price::printable(id, LEDGER_ID_MAX_BYTES) {
        return Err(CellError::invalid(format!("a command's id is 1-{LEDGER_ID_MAX_BYTES} printable ASCII characters, no spaces")));
    }
    Ok(format!("{kind}:{id}"))
}

/// A command's id as an operator names it (`commanded` prefixes it).
const LEDGER_ID_MAX_BYTES: usize = 128;

/// An operator command's body, as proto's type for it (unknown fields refused).
fn command_body<T: serde::de::DeserializeOwned>(body: &[u8], what: &str) -> CellResult<T> {
    serde_json::from_slice(body).map_err(|e| CellError::invalid(format!("{what}: {e}")))
}

/// `/api/ledger…` (docs/ledger.md; docs/api.md, Ledger): `GET` reads the
/// signer's (an agent's: its owner's), and `GET uses` its agents' uses; the
/// deployment's operators grant
/// credit and set a person's plan and overdraft, the person named by email
/// or identity, and grant an org's own credit and set its budget, named
/// `org:<org id>` (orgs pay out of band: Paul, 2026-10-30). A seat's state
/// has one writer, the registry (docs/billing.md): an operator comps or
/// ends a seat through it.
async fn ledger_route(mut req: Request, env: &Env, cfg: &Config, url: &Url, rest: &[&str]) -> CellResult<Response> {
    let body = read_body(&mut req, limits::BODY_MAX_BYTES).await?;
    if let (Method::Get, []) = (req.method(), rest) {
        let who = signer(env, &req, url, &body).await?;
        return json_answer(&ledger::ask(env, &payer_of(&who)?, &ledger::Status {}).await?);
    }
    // what the signer's agents (an agent's: its owner's) used of each
    // provider, this month or `YYYY-MM`'s (docs/ledger.md, "Usage"),
    // passed on as its ledger answered it
    if let (Method::Get, ["uses", month @ ..]) = (req.method(), rest) {
        let who = signer(env, &req, url, &body).await?;
        let month = match month {
            [] => None,
            [m] => Some(fragment_core::ledger::Month::parse(m).ok_or_else(|| CellError::invalid("a month is YYYY-MM"))?),
            _ => return Err(CellError::new(ErrorCode::NotFound, format!("no route GET {}", url.path()))),
        };
        let q = serde_json::to_string(&ledger::UsesOf { month }).expect("a month serializes");
        return crate::json_response::json_bytes(ledger::asked(env, &payer_of(&who)?, <ledger::UsesOf as ledger::Route>::PATH, q).await?);
    }
    // a quote (FIN-448): a planned job priced with this release's book, as
    // its payer's ledger would charge it, beside that ledger; it reads and
    // keeps nothing
    if let (Method::Post, ["quote"]) = (req.method(), rest) {
        let who = signer(env, &req, url, &body).await?;
        let ask: fragment_proto::ledger::QuoteAsk = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("a quote is {{items}}, each {{key, units?, calls?}}, {{model, input?, cachedInput?, cacheWrite?, output?, calls?}} or {{usage, calls?}}: {e}")))?;
        fragment_core::ledger::quote::check(&ask.items).map_err(|f| CellError::invalid(f.to_string()))?;
        let ledger = ledger::ask(env, &payer_of(&who)?, &ledger::Status {}).await?;
        let (items, total_micros) = fragment_core::ledger::quote::quote(&ask.items, &cfg.book, &cfg.models, ledger.plan, &cfg.providers.counted());
        return json_answer(&fragment_proto::ledger::Quote { items, total_micros, left_micros: ledger.balance_micros.max(0), ledger });
    }
    let (Method::Post, [person, command]) = (req.method(), rest) else {
        return Err(CellError::new(ErrorCode::NotFound, format!("no route {} {}", req.method().as_ref(), url.path())));
    };
    // the operator, as the admin's routes take one (its name: a grant's `by`)
    let op = orgs::operator(env, cfg, &req, url, &body).await?;
    let person = match *person {
        "me" => op.clone(),
        id if npub::is_identity(id) => id.to_string(),
        // an org's own credit and budget (decisions 66 and 68), an org that is
        // there (its ledger refuses a plan or an overdraft)
        id if id.starts_with(fragment_core::ledger::org::ORG_LEDGER_PREFIX) => match fragment_core::ledger::org::Payer::parse(id) {
            Some(fragment_core::ledger::org::Payer::Org(org)) => {
                ask_registry(env, &crate::registry::orgs::OrgOf { by: None, org: Some(org) }).await?;
                id.to_string()
            }
            _ => return Err(CellError::invalid(format!("{id:?} names no org: org:org-<16 hex>"))),
        },
        email if fragment_core::mail::valid_address(email) => ask_registry(env, &calls::Lookup { who: email.to_string() }).await?.id,
        other => return Err(CellError::invalid(format!("{other:?} is not an email, an identity (an npub), `org:<org id>`, or `me`"))),
    };
    // each command is the operators' log's too (docs/api.md, Operators);
    // an org's, its governance log's, written before its ledger takes it
    // (`registry::content::org_noted`), its body checked as its ledger will
    let note = |id: &str, detail: String| registry::admin::Note { by: op.clone(), action: format!("ledger-{command}"), target: person.clone(), detail, request: Some(id.to_string()) };
    let org = person.starts_with(fragment_core::ledger::org::ORG_LEDGER_PREFIX);
    let refused = |why: fragment_core::ledger::Refused| CellError::from(ledger::LedgerError::from(why));
    match *command {
        "grant" => {
            let mut g: fragment_proto::ledger::GrantCredit = command_body(&body, "grant")?;
            // who granted it is who signs
            if g.by != op {
                return Err(CellError::invalid(format!("a grant's `by` is the operator who signs it ({op})")));
            }
            g.id = commanded("grant", &g.id)?;
            let noted = note(&g.id, format!("{} micros: {}", g.micros, g.why));
            if org {
                if let Some(why) = fragment_core::ledger::grant_invalid(&g) {
                    return Err(refused(why));
                }
                ask_registry(env, &noted).await?;
            }
            let answer = ledger::ask(env, &person, &g).await?;
            if !org {
                ask_registry(env, &noted).await?;
            }
            json_answer(&answer)
        }
        "plan" => {
            let mut c: fragment_proto::ledger::SetPlan = command_body(&body, "plan")?;
            c.id = commanded("plan", &c.id)?;
            let answer = ledger::ask(env, &person, &c).await?;
            ask_registry(env, &note(&c.id, format!("{:?}", c.plan))).await?;
            json_answer(&answer)
        }
        "overdraft" => {
            let mut c: fragment_proto::ledger::SetOverdraft = command_body(&body, "overdraft")?;
            c.id = commanded("overdraft", &c.id)?;
            let answer = ledger::ask(env, &person, &c).await?;
            ask_registry(env, &note(&c.id, format!("{} micros", c.micros))).await?;
            json_answer(&answer)
        }
        // an org's monthly budget (decision 68), an operator's while orgs
        // pay out of band (a person's ledger refuses it: 403)
        "budget" => {
            let mut c: fragment_proto::ledger::OrgBudget = command_body(&body, "budget")?;
            c.id = commanded("budget", &c.id)?;
            if !org {
                return Err(refused(fragment_core::ledger::Refused::OrgsOnly));
            }
            if let Some(why) = fragment_core::ledger::org::budget_invalid(&c) {
                return Err(refused(why));
            }
            ask_registry(env, &note(&c.id, format!("{} micros", c.micros))).await?;
            json_answer(&ledger::ask(env, &person, &c).await?)
        }
        // a seat is the registry's alone: an operator comps or ends one there (`/api/admin/seats`)
        other => Err(CellError::new(ErrorCode::NotFound, format!("no ledger command {other:?}: grant, plan, overdraft, or an org's budget (a seat is comped or ended at /api/admin/seats)"))),
    }
}

/// `/api/identities…`: the registry's public face. The signer's key is
/// checked here and resolved by the registry in the same turn as what it
/// asks (`calls::By`): one round trip a call, and a key revoked a moment
/// before cannot act.
async fn identities(mut req: Request, env: &Env, ctx: &Context, url: &Url, rest: &[&str]) -> CellResult<Response> {
    if names_for(&req, url)? {
        return Err(CellError::invalid(FOR_HONORED));
    }
    let body = read_body(&mut req, limits::BODY_MAX_BYTES).await?;
    let method = req.method();
    if let (Method::Post, []) = (&method, rest) {
        let reg: Register = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
        return match reg.kind {
            IdentityKind::Person => Err(CellError::invalid("people sign in: `fragment login` adds a key to you")),
            // FIN-11's trusted initial registration: the owner signs, and the
            // agent's key proves itself inside
            IdentityKind::Agent => {
                let owner_key = authenticate(&req, url, Payload::Read(&body))?;
                let proof = reg.proof.ok_or_else(|| CellError::invalid("registering an agent needs a proof by its key"))?;
                let key = proven_key(&proof, &req, url, &owner_key)?;
                let agent = ask_registry(env, &calls::RegisterAgent { owner: calls::By::Key(owner_key), key, fragment: None }).await?;
                // it comes in where its person is (decision 64)
                if let Some(person) = &agent.owner {
                    members::agent_made(env, person, &agent.id).await;
                }
                json_answer(&agent)
            }
        };
    }
    let caller = caller(env, &req, url, Payload::Read(&body))?;
    let by = || match &caller {
        Caller::Key(k) => calls::By::Key(k.clone()),
        Caller::Session(t) => calls::By::Session(t.clone()),
    };
    // a key's proof names the key that signed the request: the shell signs none
    let signer_key = || match &caller {
        Caller::Key(k) => Ok(k.clone()),
        Caller::Session(_) => Err(CellError::new(ErrorCode::Unauthenticated, "adding a key is signed by a key you hold (`fragment login`)")),
    };
    match (method, rest) {
        (Method::Put, ["me", "picture"]) => {
            let mime = fragment_core::face::check_picture(&body).map_err(|r| picture_refused(r, "the picture"))?;
            // Two round trips, on purpose: the bytes land in BLOBS before the
            // registry names them, so no one it does not know stores any.
            ask_registry(env, &calls::View { identity: None, by: by() }).await?;
            let sha = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(&body));
            js::blob_put_bytes(env, js::BLOBS, &format!("pictures/{sha}"), &body).await?;
            json_answer(&ask_registry(env, &calls::SetPicture { by: by(), sha, mime: mime.to_string() }).await?)
        }
        (Method::Get, [id]) => {
            let identity = named_identity(id)?;
            let mut view = ask_registry(env, &calls::View { identity, by: by() }).await?;
            // whether they may put an agent on the platform: an operator,
            // while the deployment runs agents there (finite_agent.rs)
            let cfg = Config::from_env(env);
            if *id == "me" && cfg.platform_agents && orgs::is_operator(cfg, &view)? {
                view.platform_agents = Some(true);
            }
            json_answer(&view)
        }
        (Method::Post, [id, "keys"]) => {
            let identity = named_identity(id)?;
            let add: fragment_proto::AddKey = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            let signing = signer_key()?;
            let key = proven_key(&add.proof, &req, url, &signing)?;
            let view = ask_registry(env, &calls::AddKey(calls::KeyChange { identity, key: key.clone(), by: by() })).await?;
            // every key added to a person is mailed to them, saying by which key (auth.rs)
            if view.kind == IdentityKind::Person && view.created == Some(true) {
                auth::mail_key_added(ctx, env, view.email.as_deref(), &key, fragment_core::mail::KeyHow::ByKey(&npub::encode(&signing)));
            }
            json_answer(&view)
        }
        (Method::Put, [id, "held"]) => {
            /// `PUT /api/identities/{agent}/held`'s body.
            #[derive(Deserialize)]
            struct Held {
                held: Option<fragment_proto::Role>,
            }
            let agent = named_identity(id)?.ok_or_else(|| CellError::invalid("name the agent"))?;
            let b: Held = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            json_answer(&ask_registry(env, &calls::Hold { agent, held: b.held, by: by() }).await?)
        }
        (Method::Delete, [id, "keys", k]) => {
            let identity = named_identity(id)?;
            let key = key_in_path(k)?;
            json_answer(&ask_registry(env, &calls::RevokeKey(calls::KeyChange { identity, key, by: by() })).await?)
        }
        (Method::Get, [id, "keys", k]) => {
            let identity = named_identity(id)?;
            let key = key_in_path(k)?;
            json_answer(&ask_registry(env, &calls::CheckKey(calls::KeyChange { identity, key, by: by() })).await?)
        }
        (m, _) => Err(CellError::new(ErrorCode::NotFound, format!("no route {} {}", m.as_ref(), url.path()))),
    }
}

/// A fragment named in an API path: its name in full (`todo--k3x9`). A
/// bare label names nothing here: the CLI finds one among the caller's
/// fragments (`GET /api/fragments`).
pub(crate) fn named_fragment(name: &str) -> CellResult<String> {
    check_name(name)?;
    Ok(name.to_string())
}

fn check_name(name: &str) -> CellResult<()> {
    match (valid_fragment_name(name), fragment_proto::valid_label(name)) {
        (true, _) => Ok(()),
        (false, true) => Err(CellError::new(ErrorCode::NotFound, format!("no fragment {name}: a fragment is named in full, <label>--<suffix> (todo--k3x9)"))),
        (false, false) => Err(CellError::invalid("a fragment's name is <label>--<suffix> (todo--k3x9)")),
    }
}

/// Headers an inbox delivery passes on at most, besides the inbox's token
/// and hop count (`manifest::inbox_header_ok`): read in name order, so
/// high enough that Cloudflare's own (`cf-…`, a few dozen at most) never
/// crowd out a webhook's `x-…`; their bytes are Cloudflare's to bound.
const INBOX_HEADERS_MAX: usize = 100;

/// A request for a fragment's supervisor: what the router decided, and
/// where it goes inside.
pub(crate) struct Forward {
    pub(crate) routed: Routed,
    /// The inner path; the query string travels only in `routed.url`.
    pub(crate) inner: String,
    /// Headers this route passes on purpose (the inbox's token, hop count,
    /// and the headers an inbox may read its secret from).
    pub(crate) extra: Vec<(String, String)>,
}

/// A blob upload declares its length, at most `most`: past that it is
/// refused unread (the API's upload, and a page's at `__blob/<sha256>`).
/// A person's bound is the deployment's (`Config::uploads`, which clients
/// are told); an agent's, through its computer's egress, a blob's.
fn blob_length(req: &Request, most: u64) -> CellResult<()> {
    let declared: Option<u64> = req.headers().get("content-length")?.and_then(|l| l.parse().ok());
    match declared {
        None => Err(CellError::invalid("a blob upload declares its content-length")),
        Some(n) if n > most => Err(CellError::too_large("a blob", n as usize, most as usize)),
        Some(_) => Ok(()),
    }
}

/// Bytes the router read, as a body to forward.
pub(crate) fn bytes_body(body: Vec<u8>) -> Option<worker::wasm_bindgen::JsValue> {
    (!body.is_empty()).then(|| worker::js_sys::Uint8Array::from(body.as_slice()).into())
}

/// Hands a request to the fragment's supervisor.
pub(crate) async fn forward(env: &Env, req: &Request, body: Option<worker::wasm_bindgen::JsValue>, f: Forward) -> CellResult<Response> {
    let headers = Headers::new();
    let cookies = fetched(req)?.site;
    for k in PASSED_HEADERS {
        if k == "cookie" && !cookies {
            continue;
        }
        if let Some(v) = req.headers().get(k)? {
            headers.set(k, &v)?;
        }
    }
    if is_socket(req)? {
        headers.set("connection", "Upgrade")?;
        for k in WEBSOCKET_HEADERS {
            if let Some(v) = req.headers().get(k)? {
                headers.set(k, &v)?;
            }
        }
    }
    f.routed.to_headers(&headers)?;
    for (k, v) in &f.extra {
        headers.set(k, v)?;
    }
    let mut init = RequestInit::new();
    // a fragment's redirect (an app's) is the browser's to follow: followed
    // here, it came back to the fragment at its Location, outside its routes
    init.with_method(req.method()).with_headers(headers).with_redirect(RequestRedirect::Manual);
    if body.is_some() {
        init.with_body(body);
    }
    let inner = Request::new_with_init(&format!("https://fragment.internal{}", f.inner), &init)?;
    routed::send(env, "FRAGMENT", &f.routed.name, inner).await
}

/// `len` bytes the platform holds (a move's stage, read from R2) streamed
/// to a fragment's route (`inner`), as `routed` says who asks: a copy's
/// blob upload, which the fragment checks as its client's.
pub(crate) async fn stream_to(env: &Env, routed: Routed, method: Method, inner: &str, body: worker::web_sys::ReadableStream, len: u64) -> CellResult<Response> {
    let headers = Headers::new();
    routed.to_headers(&headers)?;
    headers.set("content-length", &len.to_string())?;
    let mut init = RequestInit::new();
    init.with_method(method).with_headers(headers).with_body(Some(body.into()));
    let req = Request::new_with_init(&format!("https://fragment.internal{inner}"), &init)?;
    routed::send(env, "FRAGMENT", &routed.name, req).await
}

/// Whether a request is a browser's navigation to a page (its `Accept`
/// names HTML): a refusal answers it as one (`auth::refused`), and an API
/// call, a fetch, or a request that asks for no HTML keeps the JSON.
fn shows_page(req: &Request, fetched: Fetched) -> CellResult<bool> {
    Ok(fetched.navigation && req.headers().get("accept")?.is_some_and(|a| a.contains("text/html")))
}

/// The answer without the fragment's mark on its refusal (`serve::REFUSAL`).
fn unmarked(resp: Response) -> CellResult<Response> {
    let h = resp.headers().clone();
    h.delete(serve::REFUSAL)?;
    Ok(resp.with_headers(h))
}

/// A request on a fragment's site, whatever answers it (a page, a file, the
/// app, a socket's upgrade, a refusal, an error), with the origin's own
/// headers (`fragment_origin`). An error is answered here, not at `fetch`,
/// so its JSON carries them too.
async fn serve(req: Request, env: &Env, cfg: &Config, url: &Url, name: &str, rest: &str, identity: Option<&str>) -> CellResult<Response> {
    let reference = error::reference_of(&req)?;
    let resp = match served(req, env, cfg, url, name, rest, identity).await {
        Ok(resp) => resp,
        Err(e) => e.public_response(&reference)?,
    };
    fragment_origin(resp)
}

/// The headers every answer on a fragment's origin carries, set over any
/// the fragment's app sent so it cannot weaken them: no type sniffing (a
/// browser takes bytes as the type they name, never a page or a script
/// guessed from them), and no referrer beyond the origin (a page's URL may
/// hold its share link, `?view=`, and every fragment is another origin;
/// a page's own `<meta name="referrer">` still governs its own links).
/// No other policy here: a fragment's scripts and styles are its app's to
/// decide (its framing floor is `route`'s, `framing_floor`).
/// Scriptable media (an SVG, the XML types: `site::opened_as`) is sandboxed
/// besides, so opened directly it runs no script and has an opaque origin,
/// while a page's `<img>` of it is unaffected (a subresource's policy is
/// ignored); appended, so an app's own policy still applies beside it. A
/// Durable Object's or a fetch's answer has immutable headers: cloned, as
/// `bound` does, which keeps a socket's 101 and its WebSocket.
fn fragment_origin(resp: Response) -> CellResult<Response> {
    let h = resp.headers().clone();
    h.set("x-content-type-options", "nosniff")?;
    h.set("referrer-policy", "same-origin")?;
    let content_type = h.get("content-type")?.unwrap_or_default();
    if fragment_core::site::opened_as(&content_type) == fragment_core::site::Opened::ScriptableMedia {
        h.append("content-security-policy", "sandbox")?;
    }
    Ok(resp.with_headers(h))
}

/// `serve`'s answer: a refusal a browser navigated to is answered as a
/// page, the router's own here, the fragment's in `site`.
async fn served(req: Request, env: &Env, cfg: &Config, url: &Url, name: &str, rest: &str, identity: Option<&str>) -> CellResult<Response> {
    check_name(name)?;
    let fetched = fetched(&req)?;
    let page = shows_page(&req, fetched)?;
    match site(req, env, cfg, url, name, rest, fetched, page, identity).await {
        // the router's own refusals; the fragment's are answered in `site`,
        // which looks for an invite waiting (`auth::refused_by_fragment`)
        Err(e) if page && auth::is_refusal(e.code) => auth::refused(cfg, url, name, rest, fetched.framed, false, &e),
        answered => answered,
    }
}

#[allow(clippy::too_many_arguments)]
async fn site(mut req: Request, env: &Env, cfg: &Config, url: &Url, name: &str, rest: &str, fetched: Fetched, page: bool, identity: Option<&str>) -> CellResult<Response> {
    // the platform's notices on this origin link their look from it
    // (share.rs `sheet_html`): the release's, whoever asks
    if shell::is_fragment_sheet(rest) && matches!(req.method(), Method::Get | Method::Head) {
        return shell::fragment_sheet_asset(&req, env).await;
    }
    // and the platform's type, which its pages load from it (shell.rs `fragment_font`)
    if let Some(font) = shell::fragment_font(rest).filter(|_| matches!(req.method(), Method::Get | Method::Head)) {
        return shell::fragment_font_asset(&req, env, font).await;
    }
    if auth::is_fragment_route(rest) {
        return auth::fragment(&req, env, cfg, url, name, rest, fetched).await;
    }
    own_page_socket(&req, cfg, url, name)?;
    // a page's blob upload streams through, as the API's does: the router
    // never holds its bytes (the fragment checks who uploads, and the hash)
    let upload = match (req.method(), rest.strip_prefix("__blob/")) {
        (Method::Put, Some(sha)) => {
            blob_length(&req, cfg.uploads.upload_max_bytes)?;
            Some(sha)
        }
        _ => None,
    };
    // a GET or HEAD has no body to wait for
    let body = match req.method() {
        Method::Get | Method::Head => Vec::new(),
        _ if upload.is_some() => Vec::new(),
        _ => read_body(&mut req, limits::BODY_MAX_BYTES).await?,
    };
    let payload = match upload {
        Some(sha) => Payload::Streamed { sha256_hex: sha },
        None => Payload::Read(&body),
    };
    // a site takes no one's word but its signer's: a mandate here is
    // refused, never dropped (`FOR_HONORED`)
    if req.headers().get(fragment_core::mandate::HEADER)?.is_some() {
        return Err(CellError::invalid(FOR_HONORED));
    }
    let mut credential = site_credential(&req, url, payload, fetched)?;
    // a frame's page shows only in the page its session was made for (and
    // in its own frames there): that session is asked for here, for the
    // page's origin (`bound`). Only the platform's page has one (its mint
    // names it): a session for any other is no one's, so no answer names
    // another page.
    // Its identity goes with the life it was signed in to, which the
    // fragment holds it to (`Signed::life`). One from before lives were
    // kept names none, and is passed on unresolved for the fragment to ask
    // for within its own life (docs/technical-debt-ledger.md, "Sign-in
    // rows from before lives were kept").
    let platform = cfg.platform();
    let (mut signed, mut framed) = (None, Framed::Stranger);
    if let (true, Some(Credential::Frame(token))) = (fetched.framed, &credential) {
        let mut unbound = false;
        if let Some(live) = routed::site_session(env, token.clone(), name, true).await? {
            if live.embedder.as_deref() == Some(platform.as_str()) {
                framed = Framed::Session;
                match live.life {
                    Some(_) => signed = Some(Signed::of_site(live)),
                    None => unbound = true,
                }
            }
        }
        if !unbound {
            credential = None;
        }
    }
    // an upload from no one is refused here, its bytes never forwarded
    if upload.is_some() && signed.is_none() && credential.is_none() {
        return Err(CellError::new(ErrorCode::Unauthenticated, "sign in on this fragment's page to upload a blob"));
    }
    // a frame whose navigation this origin's own cookies count in is one
    // of its own page's (`fetched`: same-origin), as whoever they name
    if framed == Framed::Stranger && fetched.site {
        framed = Framed::OwnPage;
    }
    let routed = Routed { name: name.to_string(), url: url.clone(), signed, credential };
    let body = match upload {
        Some(_) => req.inner().body().map(worker::wasm_bindgen::JsValue::from),
        None => bytes_body(body),
    };
    let extra = identity.map(|id| vec![(address::IDENTITY_HEADER.to_string(), id.to_string())]).unwrap_or_default();
    let mut resp = forward(env, &req, body, Forward { routed, inner: format!("/serve/{rest}"), extra }).await?;
    // the fragment's own refusal, never its app's answer
    if resp.headers().has(serve::REFUSAL)? {
        resp = match page {
            true => {
                let e: ErrorBody = resp.read_json().await?;
                auth::refused_by_fragment(&req, env, cfg, url, name, rest, fetched.framed, &CellError::new(e.error, e.message)).await?
            }
            false => unmarked(resp)?,
        };
    }
    // any other failure of the fragment's own (its facts' storage, say),
    // said as the edge says one; its app's answer carries no mark and
    // passes as it is (`error::PLATFORM_REFUSAL`)
    let resp = error::public_answer(resp, &error::reference_of(&req)?).await?;
    match fetched.navigation {
        true => bound(resp, fetched.framed.then(|| frames::ancestors(framed, &platform)).as_deref()),
        false => Ok(resp),
    }
}

/// A URL's path and query, as a redirect to another host keeps them.
fn path_and_query(url: &Url) -> String {
    match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_string(),
    }
}

/// The router's own 404, for a path it has no route for: the levers to a
/// request without the fleet's secret, and `/admin` to anyone but an
/// operator, answer it word for word, so a scan cannot tell them from a
/// path that is not there.
pub(crate) fn no_route(path: &str) -> CellError {
    CellError::new(ErrorCode::NotFound, format!("no route {path}"))
}

/// `/cli/fragment-<uname -s>-<uname -m>.tar.gz`, the CLI's one-line
/// install (cli/SKILL.md): a `302`, never cached, to that file of the CLI
/// release this deployment names (`FRAGMENT_CLI_VERSION`, the version
/// `x-fragment-cli` names), so every install fetches an exact release and
/// none depends on GitHub's `latest`. A deployment that names none
/// answers 404, as it does a file no release holds.
fn cli_download(cfg: &Config, file: &str) -> CellResult<Response> {
    let Some(version) = cfg.cli_version.as_deref() else {
        return Err(CellError::new(ErrorCode::NotFound, "this platform names no published fragment CLI: see https://github.com/finitecomputer/fragment/releases"));
    };
    let to = fragment_core::release::cli_download(version, file)
        .ok_or_else(|| CellError::new(ErrorCode::NotFound, "no fragment CLI is built as that file: one is for macOS or Linux, x86_64 or arm64 (on Windows, in WSL)"))?;
    auth::redirect(&to, &[])
}

/// The suffix's own name's redirect to the platform. No cache keeps it, so
/// the platform can still move: a browser caches a bare `308` for good.
fn moved(to: &str) -> CellResult<Response> {
    let mut resp = Response::empty()?.with_status(308);
    resp.headers_mut().set("location", to)?;
    resp.headers_mut().set("cache-control", "no-store")?;
    Ok(resp)
}

pub(crate) async fn route(req: Request, env: &Env, ctx: &Context) -> CellResult<Response> {
    let navigation = updating::navigation(&req)?;
    let cfg = Config::from_env(env);
    let host = req.url()?.host_str().unwrap_or_default().to_string();
    let platform = cfg.is_platform_host(&host);
    let reference = error::reference_of(&req)?;
    let resp = match route_inner(req, env, ctx).await {
        Ok(resp) => resp,
        Err(e) => e.public_response(&reference)?,
    };
    let resp = if navigation { updating::answer(resp, env, platform).await? } else { resp };
    framing_floor(resp, cfg, &host)
}

/// Who may frame an answer that names no one itself
/// (`answer_headers::floor`), by the host it answers on, told apart as
/// `route_inner` tells them, and on a fragment's (its own host, a claimed
/// address's) by who made it: the platform's answer there may be framed by
/// the fragment's own pages and the platform's (the shell shows every
/// fragment in a frame); an app's own answer, as the fragment marked it
/// (`serve::APP_ANSWER`), is the app's to frame, so a published page stays
/// embeddable as it was. A computer's
/// gets nothing here (`computer::framed_by` frames its every answer). The
/// platform's, and any other host's, may be framed by the platform's own
/// pages, with `X-Frame-Options` where the answer sent none. Last, after
/// the updating notice (`updating::answer`) has its own policy, so each
/// answer carries one: the floor joins the answer's policy, and an answer
/// whose policy names `frame-ancestors` (a frame's `bound`, a page any page
/// may frame, an app's own) keeps it as it came
/// (`answer_headers::with_frame_floor`). Cloned, as `platform_origin`
/// does, which keeps a socket's 101 and its WebSocket.
fn framing_floor(resp: Response, cfg: &Config, host: &str) -> CellResult<Response> {
    use fragment_core::answer_headers::{floor, with_frame_floor, Answered};
    let h = resp.headers().clone();
    let app = h.has(serve::APP_ANSWER)?;
    h.delete(serve::APP_ANSWER)?;
    let own = Some(host).filter(|h| !cfg.is_platform_host(h));
    let fragment = |app: bool| if app { Answered::FragmentApp } else { Answered::FragmentPlatform };
    let answered = if own.is_some_and(|h| cfg.fragment_of_host(h).is_some()) {
        fragment(app)
    } else if own.is_some_and(|h| cfg.computer_of_host(h).is_some()) {
        Answered::Computer
    } else if own.is_some_and(|h| cfg.address_of_host(h).is_some()) {
        fragment(app)
    } else {
        Answered::Platform
    };
    if let Some((ancestors, options)) = floor(answered, &cfg.platform()) {
        if let Some(policy) = with_frame_floor(h.get("content-security-policy")?.as_deref(), &ancestors) {
            h.set("content-security-policy", &policy)?;
        }
        match options {
            Some(options) if !h.has("x-frame-options")? => h.set("x-frame-options", options)?,
            _ => {}
        }
    }
    Ok(resp.with_headers(h))
}

async fn route_inner(req: Request, env: &Env, ctx: &Context) -> CellResult<Response> {
    let cfg = Config::from_env(env);
    // as its client named it: signatures, links, and cookies name the https URL
    let url = fragment_nip98::arrived_url(req.url()?, req.headers().get("x-forwarded-proto")?.as_deref());
    let path = url.path().to_string();
    // the platform's own host first: it may sit under the suffix
    let host = url.host_str().filter(|h| !cfg.is_platform_host(h));
    // A fragment's own host is all its own (`/api/…` included: apps have
    // routes there); the platform API answers on the platform's host.
    if let Some(name) = host.and_then(|h| cfg.fragment_of_host(h)) {
        let rest = path.trim_start_matches('/').to_string();
        return serve(req, env, cfg, &url, &name, &rest, None).await;
    }
    // a computer's own origin: its ports, for its owner (computer.rs)
    if let Some(id) = host.and_then(|h| cfg.computer_of_host(h)) {
        let signer = match req.headers().get("authorization")? {
            // a refused signature is still this origin's answer, framed as its others are
            Some(_) => match signer(env, &req, &url, &[]).await {
                Ok(signed) => Some(signed.identity.id),
                Err(e) => return computer::framed_by(e.response()?, &cfg.platform()),
            },
            None => None,
        };
        return computer::serve_host(req, env, &url, &id, signer).await;
    }
    if let Some(label) = host.and_then(|h| cfg.address_of_host(h)) {
        let looked_up = ask_registry(env, &crate::registry::calls::AddressOf::Label { label }).await
            .and_then(|a| a.ok_or_else(|| CellError::new(ErrorCode::NotFound, "no fragment here: no app has claimed this address")));
        let address = match looked_up {
            Ok(address) => address,
            // an unclaimed address, or a registry that did not answer, is
            // still a fragment's host: its answer gets the headers `serve`
            // gives every other one there
            Err(e) => return fragment_origin(e.response()?),
        };
        let rest = path.trim_start_matches('/').to_string();
        return serve(req, env, cfg, &url, &address.fragment, &rest, Some(&address.npub)).await;
    }
    // everything else is the platform's own answer, an error's included,
    // with the platform's headers (`platform_origin`)
    let release = levers::answered_release(cfg, &req);
    let reference = error::reference_of(&req)?;
    let answered = match platform_answer(req, env, ctx, cfg, url).await {
        Ok(resp) => resp,
        Err(e) => e.public_response(&reference)?,
    };
    // an object's refusal the platform's routes passed on as it came
    let answered = error::public_answer(answered, &reference).await?;
    platform_origin(answered, &release, cfg.cli_version.as_deref())
}

/// The header the platform's own host names the release that answered in
/// (`FRAGMENT_DEPLOY_ID`, or a local fleet's test cookie's: levers.rs
/// `answered_release`), on every answer there, `/healthz`'s among them.
const DEPLOY_HEADER: &str = "x-fragment-deploy";

/// The headers every answer of the platform's own host carries (a page,
/// sign-in's and `/cli`'s, a callback's, the API's JSON, a refusal): no
/// type sniffing, no referrer beyond the origin unless the answer chose
/// its own (sign-in's hand-offs send none; the shell's pages say theirs),
/// and the release that answered (`DEPLOY_HEADER`: the shell compares it
/// with its page's, to reload once the platform under it changed;
/// docs/api.md, The shell). `x-fragment-cli`, when set, names a published
/// CLI for this deployment's inputs, independent of its platform commit.
/// A computer's origin is left as its guest
/// answers: its pages are the image's own.
fn platform_origin(resp: Response, release: &str, cli_version: Option<&str>) -> CellResult<Response> {
    let h = resp.headers().clone();
    h.set("x-content-type-options", "nosniff")?;
    h.set(DEPLOY_HEADER, release)?;
    if let Some(version) = cli_version {
        h.set("x-fragment-cli", version)?;
    }
    if !h.has("referrer-policy")? {
        h.set("referrer-policy", "same-origin")?;
    }
    Ok(resp.with_headers(h))
}

/// The platform's own routes, on its host (and a name under the suffix
/// that is no fragment's).
async fn platform_answer(mut req: Request, env: &Env, ctx: &Context, cfg: &'static Config, url: Url) -> CellResult<Response> {
    let path = url.path().to_string();
    let host = url.host_str().filter(|h| !cfg.is_platform_host(h));
    // the suffix's own (its name, its www), with the platform elsewhere, is the platform's
    if host.is_some_and(|h| cfg.is_suffix(h)) {
        return moved(&format!("{}{}", cfg.platform(), path_and_query(&url)));
    }
    // any other name under the suffix is no one's: the platform answers on its own host only
    if host.and_then(|h| cfg.subdomain(h)).is_some() {
        return Err(CellError::new(ErrorCode::NotFound, "no fragment here: a fragment's host is <name>.<suffix>"));
    }
    let segments: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    if let ["api", "test", lever @ ..] = segments.as_slice() {
        // The levers exist only on a fleet with a test secret, for a
        // request that carries it: to anyone else they are the 404 any
        // missing route is, so a scan cannot tell a preview's from production.
        let carried = req.headers().get(fragment_core::levers::SECRET_HEADER)?;
        if !cfg.test_secret.as_ref().is_some_and(|secret| secret.admits(carried.as_deref())) {
            return Err(no_route(&path));
        }
        let lever = lever.to_vec();
        return levers::route(req, env, cfg, &lever).await;
    }
    match (req.method(), segments.as_slice()) {
        (Method::Get | Method::Head, ["__shell", file @ ..]) => match shell::asset(&req, env, &file.join("/")).await? {
            Some(resp) => Ok(resp),
            None => Err(CellError::new(ErrorCode::NotFound, format!("no shell file {}", file.join("/")))),
        },
        // the shell, for everyone: signed out it asks them to sign in;
        // `/settings` opens its settings, `/apps` the person's apps, `/brains`
        // their brains, `/history` every chat they have had, `/schedules` every scheduled job of theirs,
        // `/skills` what their agents know and the optional skills to turn on, `/welcome` a new person's welcome
        (Method::Get, [""] | ["settings"] | ["apps"] | ["brains"] | ["history"] | ["schedules"] | ["skills"] | ["welcome"] | ["move"]) => shell::page(&req, env, cfg, &url).await,
        (Method::Get, ["vault", "ask", id]) if fragment_core::vault::ask_id_ok(id) => shell::page(&req, env, cfg, &url).await,
        // the operators' admin, its page and API, and its probe of every
        // object class: the admin Worker's (admin.rs), handed to it as they
        // came. It answers anyone else the 404 below, word for word.
        (Method::Get, ["admin"] | ["healthz", "admin"]) | (_, ["api", "admin", ..]) => admin::forward(req, env).await,
        // Finite's about page, privacy policy and terms, for anyone (signed out too)
        (Method::Get | Method::Head, ["about"]) => shell::legal_page(&req, env, "about.html").await,
        (Method::Get | Method::Head, ["privacy"]) => shell::legal_page(&req, env, "privacy.html").await,
        (Method::Get | Method::Head, ["terms"]) => shell::legal_page(&req, env, "terms.html").await,
        (_, ["auth", ..] | ["cli"] | ["cli", "begin" | "approve"]) => {
            let segs = segments.clone();
            auth::platform(req, env, ctx, cfg, &url, &segs).await
        }
        (_, ["share", _]) => {
            let segs = segments.clone();
            share::route(req, env, cfg, &url, &segs).await
        }
        (Method::Get | Method::Head, ["llms.txt"]) => assets::agent_doc(&req, env, cfg, LLMS_TXT).await,
        (Method::Get | Method::Head, ["llms-full.txt"]) => assets::agent_doc(&req, env, cfg, LLMS_FULL_TXT).await,
        (Method::Get | Method::Head, ["cli", file]) => cli_download(cfg, file),
        // its release in `DEPLOY_HEADER`, as every answer here names it (`platform_origin`)
        (Method::Get | Method::Head, ["healthz"]) => Ok(Response::ok("ok")?),
        // each object class answering this release, which a deploy waits for
        (Method::Get, ["healthz", "objects"]) => routed::objects(env, cfg).await,
        (Method::Post, ["api", "fragments"]) => {
            let body = read_body(&mut req, limits::BODY_MAX_BYTES).await?;
            let create: CreateFragment = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            let principal = signer_for(env, &req, &url, &body).await?;
            // what an agent makes is its owner's: `for` names no one else
            // (`signer_of`), and someone else's ask makes nothing
            if principal.other_asker().is_some() {
                return Err(CellError::new(ErrorCode::Forbidden, "an agent makes fragments only for its owner, never for someone else who asked it"));
            }
            create_fragment(env, cfg, &url, create, principal).await
        }
        (Method::Get, ["api", "fragments", "watch"]) => watch_list(&req, env, cfg, &url).await,
        // who has access to each fragment the signer owns (share.rs)
        (Method::Get, ["api", "access"]) => {
            let who = signer(env, &req, &url, &[]).await?;
            json_answer(&share::access(env, &url, &who).await?)
        }
        // what the signer is told now, each owner's in its own words (notices.rs)
        (Method::Get, ["api", "notices"]) => notices::route(&req, env, cfg, &url).await,
        (Method::Post, ["api", "notices", "read"]) => notices::mark_read(req, env, &url).await,
        (Method::Post, ["api", "notices", "dismiss"]) => notices::dismiss(req, env, &url).await,
        // the invites waiting on the signer's emails, theirs to answer (share.rs)
        (_, ["api", "invites", rest @ ..]) => {
            let rest = rest.to_vec();
            share::invites(req, env, &url, &rest).await
        }
        // a request for access to the signer's fragment, theirs to dismiss (share.rs)
        (_, ["api", "access-requests", rest @ ..]) => {
            let rest = rest.to_vec();
            share::dismiss_request(req, env, &url, &rest).await
        }
        (Method::Get, ["api", "fragments"]) => {
            let principal = signer_for(env, &req, &url, &[]).await?;
            if let Some(asker) = &principal.acting_for {
                return json_answer(&reachable(env, &principal, asker).await?);
            }
            // the list says what this signer's messages carry (`uploads_for`)
            let list = crate::principal::calls::List { agent: principal.identity.kind == IdentityKind::Agent };
            crate::principal::pass(env, &principal.id, &list).await
        }
        (Method::Get, ["api", "sessions", "placement"]) => {
            let principal = signer_for(env, &req, &url, &[]).await?;
            let owner = session_placement_owner(&principal, false)?;
            json_answer(&sessions_placement_get(env, &owner).await?)
        }
        (Method::Post, ["api", "sessions", "placement"]) => {
            let body = read_body(&mut req, limits::BODY_MAX_BYTES).await?;
            let ask: fragment_proto::SessionPlacementRequest = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            let principal = signer_for(env, &req, &url, &body).await?;
            sessions_placement_commit(env, cfg, &url, principal, ask).await
        }
        (Method::Post, ["api", "sessions", "placement", "confirm"]) => {
            let body = read_body(&mut req, limits::BODY_MAX_BYTES).await?;
            let ask: fragment_proto::SessionPlacementConfirm = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            let principal = signer_for(env, &req, &url, &body).await?;
            let owner = session_placement_owner(&principal, true)?;
            if ask.confirmed.len() > limits::SESSION_PLACEMENT_BATCH_MAX {
                return Err(CellError::invalid(format!("confirmation request may name at most {} conversations", limits::SESSION_PLACEMENT_BATCH_MAX)));
            }
            for item in &ask.confirmed {
                if !fragment_core::session::valid_key(&item.key) {
                    return Err(CellError::invalid(format!("{:?} is not a valid session archive key", item.key)));
                }
                if !valid_fragment_name(&item.shard) {
                    return Err(CellError::invalid(format!("{:?} is not a fragment's name (<label>--<suffix>)", item.shard)));
                }
            }
            let cleared = principal::ask(env, &owner, &principal::calls::ConfirmSessionPlacement { confirmed: ask.confirmed }).await?;
            json_answer(&fragment_proto::SessionPlacementConfirmed { cleared })
        }
        // the signer's own view of a fragment of theirs (principal.rs): it
        // changes nothing of the fragment's, nor anyone else's list
        (Method::Put, ["api", "fragments", name, "archived"]) => {
            let body = read_body(&mut req, OWN_VIEW_BODY_MAX_BYTES).await?;
            let set: fragment_proto::SetArchived = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            let who = signer(env, &req, &url, &body).await?;
            let name = named_fragment(name)?;
            principal::ask(env, &who.identity.id, &SetOwn { fragment: name.clone(), own: Own::Archived, on: set.archived }).await?;
            json_answer(&fragment_proto::Archived { name, archived: set.archived })
        }
        // whether the signer's dock shows a fragment of theirs (principal.rs):
        // their own view again, as archiving is
        (Method::Put, ["api", "fragments", name, "dock"]) => {
            let body = read_body(&mut req, OWN_VIEW_BODY_MAX_BYTES).await?;
            let set: fragment_proto::SetDock = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            let who = signer(env, &req, &url, &body).await?;
            let name = named_fragment(name)?;
            principal::ask(env, &who.identity.id, &SetOwn { fragment: name.clone(), own: Own::Dock, on: set.dock }).await?;
            json_answer(&fragment_proto::Docked { name, dock: set.dock })
        }
        // whether the signer lets a fragment's page use their microphone
        // (principal.rs): their own yes, the shell's to ask (one ask)
        (Method::Put, ["api", "fragments", name, "microphone"]) => {
            let body = read_body(&mut req, OWN_VIEW_BODY_MAX_BYTES).await?;
            let set: fragment_proto::SetMicrophone = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            let who = signer(env, &req, &url, &body).await?;
            let name = named_fragment(name)?;
            principal::ask(env, &who.identity.id, &SetOwn { fragment: name.clone(), own: Own::Microphone, on: set.microphone }).await?;
            json_answer(&fragment_proto::Microphone { name, microphone: set.microphone })
        }
        // whether the signer pinned a fragment of theirs (principal.rs):
        // their own view again, as archiving is
        (Method::Put, ["api", "fragments", name, "pinned"]) => {
            let body = read_body(&mut req, OWN_VIEW_BODY_MAX_BYTES).await?;
            let set: fragment_proto::SetPinned = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            let who = signer(env, &req, &url, &body).await?;
            let name = named_fragment(name)?;
            principal::ask(env, &who.identity.id, &SetOwn { fragment: name.clone(), own: Own::Pinned, on: set.pinned }).await?;
            json_answer(&fragment_proto::Pinned { name, pinned: set.pinned })
        }
        // the signer has seen a chat's messages (principal.rs): their own
        // view again, so their row counts none of them unread
        (Method::Put, ["api", "fragments", name, "seen"]) => {
            let body = read_body(&mut req, SEEN_BODY_MAX_BYTES).await?;
            let who = signer(env, &req, &url, &body).await?;
            if !body.is_empty() {
                return Err(CellError::invalid("PUT …/seen takes no body: it marks what the list holds now"));
            }
            let name = named_fragment(name)?;
            principal::pass(env, &who.identity.id, &principal::calls::MarkSeen { fragment: name }).await
        }
        // search over the signer's own list (principal.rs): agents need none,
        // and acting for someone (`for`) is not honored here
        (Method::Get, ["api", "search"]) => {
            let who = signer(env, &req, &url, &[]).await?;
            let mut asked = url.query_pairs().filter(|(k, _)| k == "q").map(|(_, v)| v.into_owned());
            let (Some(q), None) = (asked.next(), asked.next()) else {
                return Err(CellError::invalid("name what to look for, once: ?q="));
            };
            principal::pass(env, &who.identity.id, &principal::calls::Search { q }).await
        }
        // one question asked of several fragments' indexes, as the signer
        // (across.rs): the meta-brain's search
        (Method::Post, ["api", "search"]) => across::route(req, env, cfg, &url, ctx).await,
        // a person's export of everything that is theirs (export.rs)
        (_, ["api", "export", rest @ ..]) => {
            let rest = rest.to_vec();
            export::route(req, env, cfg, &url, &rest).await
        }
        (Method::Post, ["api", "stripe", "webhook"]) => billing::webhook(req, env, cfg).await,
        (_, ["api", "billing", rest @ ..]) => {
            let rest = rest.to_vec();
            billing::route(req, env, cfg, &url, &rest).await
        }
        (_, ["api", "seat", rest @ ..]) => {
            let rest = rest.to_vec();
            orgs::seat(req, env, cfg, &url, &rest).await
        }
        (_, ["api", "org", rest @ ..]) => {
            let rest = rest.to_vec();
            orgs::org(req, env, cfg, &url, &rest).await
        }
        (_, ["api", "orgs", org, rest @ ..]) => {
            let (org, rest) = (org.to_string(), rest.to_vec());
            orgs::named(req, env, &url, &org, &rest).await
        }
        // the finite.computer move's mover (migrations.rs)
        (_, ["api", "migrations", rest @ ..]) => {
            let rest = rest.to_vec();
            migrations::route(req, env, cfg, &url, &rest).await
        }
        (_, ["api", "ledger", rest @ ..]) => {
            let rest = rest.to_vec();
            ledger_route(req, env, cfg, &url, &rest).await
        }
        (Method::Post, ["api", "models", "v1", "chat", "completions"]) => models::route(req, env, &url, ctx).await,
        (Method::Get, ["api", "models", "v1", "models"]) => models::list_route(req, env, &url).await,
        (Method::Post, ["api", "models", "v1", "audio", "transcriptions"]) => models::transcription_route(req, env, &url, ctx).await,
        (Method::Post, ["api", "models", "v1", "decide"]) => models::decide_route(req, env, &url, ctx).await,
        (Method::Post, ["api", "models", "v1", "embeddings"]) => models::embeddings_route(req, env, &url, ctx).await,
        (Method::Get, ["api", "identities", id, "picture"]) => picture(env, id).await,
        // an operator's wipe of a person (wipe.rs): GET its dry run, POST it
        (Method::Get | Method::Post, ["api", "people", person, "wipe"]) => {
            let person = person.to_string();
            wipe::route(req, env, cfg, &url, &person).await
        }
        // the person's browser, back from an own key's sign-in: no signature,
        // but the state cookie of the browser that began it and its session
        // (connections.rs)
        (Method::Get, ["api", "connections", provider, "callback"]) => {
            let provider = provider.to_string();
            connections::callback(&req, env, &url, &provider).await
        }
        // a signer's own connections, computers and Vault (vault.rs: theirs
        // alone, never an agent's): one body read and one signature checked
        // for the three, each its module's to answer
        (method, ["api", area @ ("connections" | "computers" | "vault" | "platform"), rest @ ..]) => {
            let area = *area;
            let body = read_body(&mut req, limits::BODY_MAX_BYTES).await?;
            let who = signer(env, &req, &url, &body).await?;
            let rest = rest.to_vec();
            match area {
                "connections" => connections::route(&req, env, &url, &who, method, &rest, &body).await,
                "computers" => computer::route(env, &who.identity.id, who.identity.kind, method, &rest, &body).await,
                "platform" => finite_agent::route(env, &who, method, &rest).await,
                _ => vault::route(env, &url, &who, method, &rest, &body).await,
            }
        }
        (_, ["api", "identities", rest @ ..]) => {
            let rest = rest.to_vec();
            identities(req, env, ctx, &url, &rest).await
        }
        // a person's approved key opens a fragment's pages (auth.rs): the
        // platform's sign-in, not the fragment's, which has no such route
        (Method::Post, ["api", "f", name, "session"]) => auth::key_session(req, env, cfg, &url, name).await,
        // A blob's bytes stream through: the router never holds them. The
        // signature covers the URL, which names the bytes' hash; the
        // fragment checks the hash as they arrive. A payload tag may name
        // that hash too (older CLIs sign one), or be absent.
        (Method::Put, ["api", "f", name, "blobs", sha]) => {
            let principal = signer_of(env, &req, &url, Payload::Streamed { sha256_hex: sha }, Mandates::Honored).await?;
            blob_length(&req, cfg.uploads_for(principal.identity.kind).upload_max_bytes)?;
            let name = named_fragment(name)?;
            let body = req.inner().body().map(worker::wasm_bindgen::JsValue::from);
            let routed = Routed { name, url: url.clone(), signed: Some(principal), credential: None };
            forward(env, &req, body, Forward { routed, inner: format!("/api/blobs/{sha}"), extra: vec![] }).await
        }
        (method, ["api", "f", name, rest @ ..]) => {
            if !valid_fragment_name(name) && !fragment_proto::valid_label(name) {
                return Err(CellError::invalid("a fragment's name is <label>--<suffix>"));
            }
            let reserved = permit::reserved(method.as_ref(), rest);
            let inner = match (method, rest) {
                (Method::Delete, [] | [""]) => "/delete".to_string(),
                (_, [] | [""]) => return Err(CellError::new(ErrorCode::NotFound, format!("no route {path}"))),
                _ => format!("/api/{}", rest.join("/")),
            };
            // a search source or private session archive batch carries larger payloads
            let max = if rest == ["search", "upsert"] {
                fragment_proto::search::UPSERT_MAX_BYTES
            } else if rest == ["sessions", "commit"] {
                limits::SESSION_COMMIT_MAX_BYTES
            } else {
                limits::BODY_MAX_BYTES
            };
            let body = read_body(&mut req, max).await?;
            // the inbox takes its token instead of a signature
            let mut extra = vec![];
            let principal = match inner.as_str() {
                "/api/inbox" | "/api/inbox/quiet" => {
                    for k in ["x-fragment-inbox-token", jobs::HOPS_HEADER] {
                        if let Some(v) = req.headers().get(k)? {
                            extra.push((k.to_string(), v));
                        }
                    }
                    // a webhook's own secret header, whichever its code names
                    // (`inbox`): none the platform's objects trust
                    for (k, v) in req.headers().entries().filter(|(k, _)| fragment_core::manifest::inbox_header_ok(k)).take(INBOX_HEADERS_MAX) {
                        extra.push((k, v));
                    }
                    None
                }
                _ => Some(signer_for(env, &req, &url, &body).await?),
            };
            // An agent on a reserved route: deleting and the cap are never
            // its, and it shares only for its own owner, unheld (Paul,
            // 2026-10-04). Who it is decides that much here; the fragment
            // decides the rest from its owner's share there, and decides
            // again on its own (`permit::agent_shares`).
            if let (Some(reserved), Some(agent)) = (reserved, principal.as_ref().filter(|p| p.kind != IdentityKind::Person)) {
                let sharer = permit::Sharer::of(agent.owner.as_deref(), agent.acting_for.as_deref(), agent.held);
                if let Err(refusal) = permit::agent_may_ask(reserved, sharer) {
                    return Err(CellError::new(ErrorCode::Forbidden, refusal.message()));
                }
            }
            let name = named_fragment(name)?;
            let routed = Routed { name, url: url.clone(), signed: principal, credential: None };
            forward(env, &req, bytes_body(body), Forward { routed, inner, extra }).await
        }
        // `/f/<name>` too: its root
        (method, ["f", name, rest @ ..]) => {
            check_name(name)?;
            let rest = rest.join("/");
            if rest == "__watch" || rest == "__live" {
                return serve(req, env, cfg, &url, name, &rest, None).await;
            }
            if !matches!(method, Method::Get | Method::Head) {
                return Err(CellError::new(ErrorCode::NotFound, "fragments are served from their own origin"));
            }
            let mut to = Url::parse(&cfg.canonical(&url, name)).map_err(|e| CellError::host(e.to_string()))?;
            to.set_path(&format!("/{rest}"));
            to.set_query(url.query());
            Ok(Response::redirect_with_status(to, 308)?)
        }
        _ => Err(no_route(&path)),
    }
}

/// `serde_json::from_str`, read as `serde_json::from_slice` of its bytes: the
/// same answer for any `&str`, through the one decoder (`SliceRead`) every
/// type the cell reads from bytes already has, not a second (`StrRead`) copy
/// of each type's decoder in the Wasm.
pub(crate) fn json_text<'a, T: serde::Deserialize<'a>>(text: &'a str) -> serde_json::Result<T> {
    serde_json::from_slice(text.as_bytes())
}

/// A call's body, read from its bytes once as `T`: one that does not fit is
/// the caller's (400). A dispatcher hands each route the bytes, and the
/// route reads its own type, never a `Value` read again as one.
pub(crate) fn json_body<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> CellResult<T> {
    serde_json::from_slice(bytes).map_err(|e| CellError::invalid(format!("body: {e}")))
}

/// `worker::Response::json`, its text read through `json_text`: the same
/// answer, without the `StrRead` decoders `json` would add for each type.
pub(crate) trait ReadJson {
    async fn read_json<T: serde::de::DeserializeOwned>(&mut self) -> Result<T>;
}

impl ReadJson for Response {
    async fn read_json<T: serde::de::DeserializeOwned>(&mut self) -> Result<T> {
        json_text(&self.text().await?).map_err(Error::from)
    }
}
