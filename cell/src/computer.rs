//! The `Computer` cell: one Durable Object per computer (docs/computers.md).
//! It is the only thing that talks to its container: it starts and stops
//! it, saves and restores its `/data`, arms its egress intercepts, proxies
//! its ports, and wakes it. What it does next is decided by its lifecycle,
//! a pure state machine (`fragment_core::computer`); this file performs its
//! actions through the container calls entry.mjs's `ContainerHost` makes
//! (`ctx.computerHost`), and feeds back what happened. It knows nothing of
//! what the image runs.
//!
//! - **Its owner** (`/api/computers…`, the router: `route`) makes it, wakes
//!   it, puts it to sleep, restarts it, assigns agent fragments to it, and
//!   mints the one-time tickets that sign a browser in to its ports. Its
//!   view tells them what they should know of it (`notices`: it won't
//!   start, its saves are failing and when that stops it, a start went
//!   back to an older save, an update is ready), and when that changes the
//!   computer tells their open pages (`principal::calls::Changed`), so the
//!   shell shows it while there is still time.
//! - **Its origin** (`<24 hex>--computer.<suffix>`: `serve_host`) serves
//!   its ports to its owner, cross-site from the platform, so a page the
//!   guest serves can act as no one; in a tab of its own, or in a frame of
//!   the platform's page (the shell's), the only page that may frame it.
//! - **Its guest** reaches the platform only through the intercepts
//!   (`ComputerEgress`): the API as its agents (each request signed by the
//!   agent fragment it names, which checks it runs here), its own view,
//!   and the keepalive socket that holds it awake. Its own view lists, per
//!   agent, the credentials the agent may use, each a placeholder that
//!   names the agent (`swap::TagKey`). A request to a provider's host has
//!   its placeholders swapped for the credentials (`egress_swap`,
//!   decisions 22 and 37), which this cell resolves: for the agent the tag
//!   names, among those that run here now, as its fragment says at each
//!   request what it may use (any of its owner's providers, unless they
//!   narrowed them: decision 44; `fragment_core::grants`, which this
//!   computer keeps no copy of); a connection's token
//!   from WorkOS Pipes, asked for each request; an operator
//!   key, metered; an own key its owner gave, sealed here. Each call a
//!   provider answered is counted by agent and month in its owner's
//!   ledger (`fragment_core::ledger::uses`), sent after the answer. The
//!   months it counted itself before (its step 7) it owes that ledger,
//!   handed over as its owner reads its view (`uses_later`).
//! - **Its agents' new fragments**: the fragment an agent of its was added
//!   to tells the agent's own fragment, which posts `joined` on its `tasks`
//!   and names this computer, and then wakes it (`Wake::Joined`; runs_on.rs).
//! - **A wipe of its owner** (docs/api.md, Operators: `computer/wipe`)
//!   marks it wiped before anything else, destroys its container, deletes
//!   every save from R2 (each record, then whatever else is under its saves'
//!   prefix) and empties its record, the snapshot's id with it (Cloudflare
//!   deletes no snapshot: forgotten, it is never restored, and expires in
//!   30 days). From the mark on it starts, saves and writes nothing, and
//!   answers as a computer never made: an event already under way (a save,
//!   a start) fails at its next write.

use fragment_proto::computer::{valid_computer_id, valid_port_path, MakeComputer};
use fragment_proto::{ErrorCode, IdentityKind};
use serde_json::Value;
use worker::wasm_bindgen::prelude::*;
use worker::*;

use crate::config::Config;

pub(crate) mod calls;
pub(crate) mod egress;
#[cfg(feature = "computer")]
mod object;
pub use egress::ComputerEgress;
#[cfg(feature = "computer")]
pub use object::ComputerCell;
use crate::error::{CellError, CellResult};
use calls::Call;

/// The marker an internal route's caller carries (routed.rs `marker`): the
/// router never passes it.
pub const INTERNAL_HEADER: &str = "x-fragment-computer-internal";
/// What an egress or a port request asks the cell (set by Rust inside the
/// Worker only: the router drops every client `x-fragment-*`).
const KIND_HEADER: &str = "x-fragment-computer";
/// A SimpleX move record's set refused as another `go` moved it on: the
/// one failure the operators' move never goes back from (simplex_move.rs).
pub(crate) const MOVED_ON: &str = "another `go` moved it on";
const PORT_HEADER: &str = "x-fragment-computer-port";
const SESSION_HEADER: &str = "x-fragment-computer-session";
const SIGNER_HEADER: &str = "x-fragment-computer-signer";
/// The header the guest names the agent it acts as with (docs/computers.md).
pub(crate) const AGENT_HEADER: &str = "x-fragment-agent";
/// The cookies that sign a browser in to a computer's origin: a top-level
/// visit's (SameSite=Lax), and a frame's in the platform's page (the
/// shell's tab onto a port: SameSite=None, partitioned). Each is
/// `__Host-` over https (`auth::set_cookie`): a fragment's page may set a
/// cookie for the whole suffix, never one of those.
const SESSION_COOKIE: &str = "fragment_computer";
const FRAME_COOKIE: &str = "fragment_computer_frame";

/// Asks computer `id` `call` (calls.rs): its answer, read as the call's
/// type, or its refusal as it named it (`routed::call`).
pub(crate) fn call<'a, C: Call>(env: &'a Env, id: &'a str, call: &C) -> impl std::future::Future<Output = CellResult<C::Answer>> + 'a
where
    C::Answer: serde::de::DeserializeOwned + 'a,
{
    computer_call::<C>();
    crate::routed::call(env, "COMPUTER", id, call)
}

/// A computer's calls are its `/computer/…` routes: a call of another
/// object's does not build against its askers.
const fn computer_call<C: Call>() {
    const { assert!(crate::routed::routed_under(C::PATH, "/computer/"), "a computer's calls are its /computer/… routes") };
}

/// `call`, its answer unread: for a caller that needs only that it was
/// done (a wake, an unassign), so no decoder of a computer's view comes
/// into the cell for it.
pub(crate) fn tell<'a, C: Call>(env: &'a Env, id: &'a str, call: &C) -> impl std::future::Future<Output = CellResult<()>> + 'a {
    use futures_util::FutureExt;
    bytes(env, id, call).map(|answered| answered.map(drop))
}

/// Tells `computer` what its guest reads changed where it is not kept
/// (`calls::ViewChanged`): `from` says where, in its line. Logged, never
/// failed: a computer not made has no guest, and a guest that missed it
/// reads its view at its next start or socket opening.
pub(crate) async fn view_changed(env: &Env, computer: &str, from: &str) {
    told_changed(env, computer, from, false).await;
}

/// `view_changed`, its owner's connections changed where they are kept (a
/// sign-in): the states `computer` kept of them are forgotten, so its
/// guest's next read takes them from there, never a copy older than it.
pub(crate) async fn connections_changed(env: &Env, computer: &str) {
    told_changed(env, computer, "connections", true).await;
}

async fn told_changed(env: &Env, computer: &str, from: &str, connections: bool) {
    match tell(env, computer, &calls::ViewChanged { connections }).await {
        Ok(()) => {}
        Err(e) if e.code == ErrorCode::NotFound => {}
        Err(e) => console_log!("{}", serde_json::json!({ "view-changed": from, "computer": computer, "error": e.code })),
    }
}

/// `call`'s answer as its bytes, unread (`routed::call_bytes`): a view
/// passed on to its guest as the computer wrote it, a lever's answer passed
/// on to its test.
pub(crate) fn bytes<'a, C: Call>(env: &'a Env, id: &'a str, call: &C) -> impl std::future::Future<Output = CellResult<Vec<u8>>> + 'a {
    computer_call::<C>();
    crate::routed::call_bytes(env, "COMPUTER", id, call)
}

/// `call`, its answer passed on as the computer made it (`routed::pass`):
/// a save's bytes, read by its export.
pub(crate) fn pass<'a, C: Call>(env: &'a Env, id: &'a str, call: &C) -> impl std::future::Future<Output = CellResult<Response>> + 'a {
    computer_call::<C>();
    crate::routed::pass(env, "COMPUTER", id, call)
}

/// `call`, its answer read as `A` (`routed::call_as`): a few fields of a
/// computer's view, or a whole answer kept as it came.
pub(crate) fn call_as<'a, C: Call, A: serde::de::DeserializeOwned + 'a>(env: &'a Env, id: &'a str, call: &C) -> impl std::future::Future<Output = CellResult<A>> + 'a {
    computer_call::<C>();
    crate::routed::call_as(env, "COMPUTER", id, call)
}

/// The own-key sign-in `nonce` names, begun on `computer` (its person's)
/// before the move, back from `provider`: taken from it (once, and gone
/// whatever comes of it), its verifier. Only a person's sign-in their Vault
/// holds none of is asked here (vault.rs `signed_in`).
pub(crate) async fn signed_in(env: &Env, computer: &str, provider: &str, nonce: &str) -> CellResult<String> {
    Ok(call(env, computer, &calls::SignedIn { provider: provider.to_string(), nonce: nonce.to_string() }).await?.verifier)
}

/// `{save}` from a body: a save's number.
pub(crate) fn save_named(body: &[u8]) -> CellResult<u64> {
    crate::json_body::<calls::StartFrom>(body).map(|b| b.save)
}

/// `{image}` from a body.
pub(crate) fn image_named(body: &[u8]) -> CellResult<String> {
    let v: Value = serde_json::from_slice(body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
    v["image"].as_str().filter(|i| fragment_core::price::printable(i, 64)).map(str::to_string).ok_or_else(|| CellError::invalid("name an image"))
}

/// `/api/computers…` (the router has resolved the signer `who`): found
/// and forwarded. The list asks each of the person's computers (`theirs`);
/// a making names the agent fragment whose own computer it is, which says
/// whose it is and what its agent will be (its key), or none, for the
/// person's own.
pub(crate) async fn route(env: &Env, who: &str, kind: IdentityKind, method: Method, rest: &[&str], body: &[u8]) -> CellResult<Response> {
    if kind != IdentityKind::Person {
        return Err(CellError::new(ErrorCode::Forbidden, "computers are people's: an agent runs on its owner's"));
    }
    match (&method, rest) {
        (Method::Get, []) => listed(env, who).await,
        (Method::Post, []) => {
            let asked: MakeComputer = if body.iter().all(u8::is_ascii_whitespace) { MakeComputer::default() } else { crate::json_body(body)? };
            let Some(fragment) = asked.agent else { return forward(env, who, method, &fragment_core::computer::default_computer_of(who), rest, &[]).await };
            if !fragment_proto::valid_fragment_name(&fragment) {
                return Err(CellError::invalid("agent: an agent fragment of yours, by its name"));
            }
            // its fragment says it is theirs, and the key its agent will be:
            // the computer's id is that key's, never a body's word
            let own: OwnComputer = crate::routed::ask_object(env, "FRAGMENT", &fragment, "computer/own", &serde_json::json!({ "owner": who })).await?;
            let id = fragment_core::computer::default_computer_of(&own.identity);
            send_api(env, who, Method::Post, &id, format!("https://computer.internal/api/computers?agent={}", own.identity), &[]).await
        }
        (_, []) => forward(env, who, method, &fragment_core::computer::default_computer_of(who), rest, body).await,
        (_, [id, ..]) => forward(env, who, method, id, rest, body).await,
    }
}

/// An agent fragment's answer to its own computer's making: the key its
/// agent is named by.
#[derive(serde::Deserialize)]
struct OwnComputer {
    identity: String,
}

/// The person's computers, the order their list shows them: their own
/// (when made), then each of their agents' own that runs on no computer of
/// theirs, in their agents' order (the registry's: the first made first).
/// Stored nowhere (docs/computers.md, "What a computer is"): read from the
/// registry and their own computer at once. An agent's own computer not
/// made yet answers none where asked.
pub(crate) async fn theirs(env: &Env, who: &str) -> CellResult<Vec<String>> {
    let own = fragment_core::computer::default_computer_of(who);
    let (agents, on_own) = futures_util::future::join(
        crate::ask_registry(env, &crate::registry::calls::AgentsOf { person: who.to_string() }),
        call(env, &own, &calls::AgentsRun { owner: who.to_string() }),
    )
    .await;
    let on_own = match on_own {
        Ok(r) => Some(r.agents),
        Err(e) if e.code == ErrorCode::NotFound => None,
        Err(e) => return Err(e),
    };
    let agents = agents?.agents;
    assert!(agents.len() as u64 <= fragment_proto::limits::AGENTS_PER_OWNER_MAX, "a person's agents are bounded");
    let elsewhere: Vec<String> = agents.into_iter().filter(|a| on_own.as_ref().is_none_or(|on| !on.contains(a))).collect();
    let mut ids = fragment_core::computer::computers_of(who, &elsewhere);
    if on_own.is_none() {
        ids.remove(0);
    }
    Ok(ids)
}

/// Each of `who`'s computers' answer to a read of `path(id)` (`theirs`, in
/// their order): their own is asked at once, beside the reads of which
/// computers are theirs, so a person whose agents all run on it waits no
/// longer than one read; each agent's own after those.
async fn each_read(env: &Env, who: &str, path: impl Fn(&str) -> String) -> CellResult<Vec<Response>> {
    let own = fragment_core::computer::default_computer_of(who);
    let (ids, first) = futures_util::future::join(theirs(env, who), send_api(env, who, Method::Get, &own, path(&own), &[])).await;
    let ids = ids?;
    let rest = futures_util::future::join_all(ids.iter().filter(|id| **id != own).map(|id| send_api(env, who, Method::Get, id, path(id), &[]))).await;
    let mut out = Vec::with_capacity(ids.len());
    if ids.first() == Some(&own) {
        out.push(first?);
    }
    for answer in rest {
        out.push(answer?);
    }
    Ok(out)
}

/// `GET /api/computers`: each of the person's computers' own view as its
/// owner reads it (`GET /api/computers/{id}`), passed on as it answered
/// (`fragment_core::computer::views_joined`), with where they get help.
/// One not made is left out; a refusal (a deploy under way) is the list's
/// answer, as it came.
async fn listed(env: &Env, who: &str) -> CellResult<Response> {
    let asked = each_read(env, who, |id| format!("https://computer.internal/api/computers/{id}")).await?;
    let mut views = Vec::with_capacity(asked.len());
    for mut resp in asked {
        match resp.status_code() {
            200 => views.push(resp.bytes().await?),
            404 => {}
            _ => return Ok(resp),
        }
    }
    let views: Vec<&[u8]> = views.iter().map(Vec::as_slice).collect();
    let joined = fragment_core::computer::views_joined(&views, crate::config::support_url(env).as_deref());
    Ok(Response::builder().with_header("content-type", "application/json")?.fixed(joined))
}

/// `GET /api/notices`, the computers' part (`notices::route`): each of the
/// person's computers' notices in its own words, in their order; or a
/// refusal (a deploy under way), as it came. One not made, or ended (an
/// agent's own while its delete wipes it), tells nothing, as the list
/// leaves it out (`listed`).
pub(crate) async fn notices_for(env: &Env, who: &str) -> CellResult<Result<Vec<Vec<u8>>, Response>> {
    let asked = each_read(env, who, |_| "https://computer.internal/api/notices".into()).await?;
    let mut lists = Vec::with_capacity(asked.len());
    for mut resp in asked {
        match resp.status_code() {
            200 => lists.push(resp.bytes().await?),
            404 => {}
            _ => return Ok(Err(resp)),
        }
    }
    Ok(Ok(lists))
}

/// Tells each of `person`'s computers what its guest reads changed where it
/// is not kept (`view_changed`), all at once. Logged, never failed; a
/// failed read of which computers they are tells their own alone.
pub(crate) async fn each_view_changed(env: &Env, person: &str, from: &str) {
    let ids = match theirs(env, person).await {
        Ok(ids) => ids,
        Err(e) => {
            console_log!("{}", serde_json::json!({ "view-changed": from, "person": person, "computers-unread": e.code }));
            vec![fragment_core::computer::default_computer_of(person)]
        }
    };
    futures_util::future::join_all(ids.iter().map(|id| view_changed(env, id, from))).await;
}

/// `connections_changed`, for each of `person`'s computers.
pub(crate) async fn each_connections_changed(env: &Env, person: &str) {
    let ids = match theirs(env, person).await {
        Ok(ids) => ids,
        Err(e) => {
            console_log!("{}", serde_json::json!({ "view-changed": "connections", "person": person, "computers-unread": e.code }));
            vec![fragment_core::computer::default_computer_of(person)]
        }
    };
    futures_util::future::join_all(ids.iter().map(|id| connections_changed(env, id))).await;
}

/// Hands `/api/computers/{rest}` to computer `id`, as `/api/f/{name}/…` is
/// handed to its fragment: the computer checks who is asking
/// (`ComputerCell::api`). Asked again while it refuses this release (it
/// did nothing), as any call into it is.
async fn forward(env: &Env, who: &str, method: Method, id: &str, rest: &[&str], body: &[u8]) -> CellResult<Response> {
    if !valid_computer_id(id) {
        return Err(CellError::new(ErrorCode::NotFound, "no such computer"));
    }
    let url = format!("https://computer.internal/{}", ["api", "computers"].iter().chain(rest).copied().collect::<Vec<_>>().join("/"));
    send_api(env, who, method, id, url, body).await
}

/// `url` asked of computer `id` as `who` (its `api`), with `body`.
async fn send_api(env: &Env, who: &str, method: Method, id: &str, url: String, body: &[u8]) -> CellResult<Response> {
    crate::routed::send_again(env, "COMPUTER", id, || {
        let headers = Headers::new();
        headers.set(KIND_HEADER, "api")?;
        headers.set(SIGNER_HEADER, who)?;
        let mut init = RequestInit::new();
        init.with_method(method.clone()).with_headers(headers);
        if !body.is_empty() {
            init.with_body(Some(js_sys::Uint8Array::from(body).into()));
        }
        Ok(Request::new_with_init(&url, &init)?)
    })
    .await
}

/// A request to a computer's own origin: `/__ticket` signs a browser in
/// (a ticket its owner minted becomes this origin's session cookie), and
/// `/p/<port>/…` is that port, for its owner. Its answers may be framed by
/// the platform's page alone (the shell's tab onto a port: decisions 11
/// and 41), never by a fragment's, which is one site with this origin.
pub(crate) async fn serve_host(req: Request, env: &Env, url: &Url, id: &str, signer: Option<String>) -> CellResult<Response> {
    let shown = Config::from_env(env).shown();
    let reference = crate::error::reference_of(&req)?;
    let answered = match host_answer(req, env, url, id, signer).await {
        // the computer object's own refusal (its sessions' storage, its
        // port's runtime), said as the edge says one; the image's answer
        // carries no mark and passes as it is (`error::PLATFORM_REFUSAL`)
        Ok(resp) => crate::error::public_answer(resp, &reference).await?,
        Err(e) => e.public_response(&reference)?,
    };
    framed_by(answered, &shown)
}

/// `resp` with `frame-ancestors <platform>` added (wherever the
/// platform's pages show: `Shown`; an image's own policy
/// stays: a second one only narrows it), and without the headers that
/// would widen a service worker's scope here
/// (`fragment_core::computer::origin`). A socket's upgrade shows nothing,
/// and keeps the answer it had.
pub(crate) fn framed_by(resp: Response, shown: &fragment_core::frames::Shown) -> CellResult<Response> {
    if resp.status_code() == 101 {
        return Ok(resp);
    }
    let h = resp.headers().clone();
    for k in fragment_core::computer::origin::DROPPED_ANSWER_HEADERS {
        h.delete(k)?;
    }
    h.append("content-security-policy", &format!("frame-ancestors {}", shown.elsewhere()))?;
    Ok(resp.with_headers(h))
}

/// Which of a browser's cookies name its session on a computer's origin,
/// from the Fetch Metadata it sends, as on a fragment's (`crate::fetched`):
/// every fragment's page is one site with this origin, so a SameSite=Lax
/// cookie rides along on its images, fetches and frames, and the frame
/// cookie, partitioned under the platform's page, on those of any page
/// framed there. The session counts only on this origin's own page's
/// requests, a top-level navigation (the site cookie), and a frame's
/// navigation (the frame cookie, its answer shown only in the platform's
/// page: `framed_by`); a socket only from this origin's own page.
fn session_of(req: &Request, url: &Url) -> CellResult<Option<String>> {
    let fetched = crate::fetched(req)?;
    let socket = req.headers().get("upgrade")?.is_some_and(|u| u.eq_ignore_ascii_case("websocket"));
    // a socket has no CORS: one from any other page is refused before its cookies are read
    if socket && req.headers().get("origin")?.is_some_and(|o| o != url.origin().ascii_serialization()) {
        return Err(CellError::new(ErrorCode::Forbidden, "a computer's socket opens from its own page"));
    }
    let secure = url.scheme() == "https";
    let site = if fetched.site { crate::auth::cookie_of(req, SESSION_COOKIE, secure, "/")? } else { None };
    let frame = if fetched.frame { crate::auth::cookie_of(req, FRAME_COOKIE, secure, "/")? } else { None };
    Ok(if fetched.framed { frame.or(site) } else { site.or(frame) })
}

async fn host_answer(req: Request, env: &Env, url: &Url, id: &str, signer: Option<String>) -> CellResult<Response> {
    // A computer's origin is its owner's for good, and a service worker
    // registered there would outlive the computer's restarts, restores and
    // agents, seeing every later navigation on its scope (`/__ticket`'s
    // among them). The platform serves none here, so none registers: a
    // worker's script is asked for with `Service-Worker: script` (no
    // page's code sets it), as on a fragment's origin (serve.rs).
    if fragment_core::computer::origin::refused(req.headers().get("service-worker")?.as_deref()) {
        return Err(CellError::new(ErrorCode::NotFound, "no service worker is served on a computer's origin"));
    }
    let path = url.path().to_string();
    let secure = url.scheme() == "https";
    if path == "/__ticket" {
        let q = |k: &str| url.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned());
        let ticket = q("t").ok_or_else(|| CellError::invalid("this link names no ticket"))?;
        // `/p/<port>` and a path on it, as the ticket's minting checked it
        let landing = |n: &str| n.strip_prefix("/p/").and_then(|r| r.split_once('/')).is_some_and(|(port, rest)| port.parse::<u16>().is_ok() && valid_port_path(&format!("/{rest}")));
        let next = q("next").filter(|n| landing(n)).unwrap_or_else(|| "/p/6080/".into());
        let calls::Redeemed { session, max_age_s, .. } = call(env, id, &calls::Redeem { ticket }).await?;
        // In a frame (the platform's tab onto the port), the session is the
        // frame's: a partitioned cookie for the page around it, which a
        // browser that blocks third-party cookies keeps (CHIPS). The site
        // cookie is SameSite=Lax, which a cross-site frame never sends.
        let cookie = match crate::fetched(&req)?.framed {
            true => crate::auth::frame_cookie(FRAME_COOKIE, &session, "/", max_age_s, secure),
            false => crate::auth::set_cookie(SESSION_COOKIE, &session, "/", max_age_s, secure),
        };
        let headers = Headers::new();
        headers.set("location", &next)?;
        headers.set("set-cookie", &cookie)?;
        headers.set("cache-control", "no-store")?;
        return Ok(Response::empty()?.with_status(303).with_headers(headers));
    }
    let Some(rest) = path.strip_prefix("/p/") else {
        return Err(CellError::new(ErrorCode::NotFound, "a computer serves its ports at /p/<port>/"));
    };
    let (port, tail) = rest.split_once('/').unwrap_or((rest, ""));
    let port: u16 = port.parse().map_err(|_| CellError::invalid("a port is a number"))?;
    let session = session_of(&req, url)?;
    let headers = Headers::new();
    for k in ["accept", "content-type", "range", "if-none-match", "upgrade", "sec-websocket-key", "sec-websocket-version", "sec-websocket-protocol", "sec-websocket-extensions"] {
        if let Some(v) = req.headers().get(k)? {
            headers.set(k, &v)?;
        }
    }
    if headers.has("upgrade")? {
        headers.set("connection", "Upgrade")?;
    }
    headers.set(KIND_HEADER, "port")?;
    headers.set(PORT_HEADER, &port.to_string())?;
    if let Some(s) = session {
        headers.set(SESSION_HEADER, &s)?;
    }
    if let Some(s) = signer {
        headers.set(SIGNER_HEADER, &s)?;
    }
    let query = url.query().map(|q| format!("?{q}")).unwrap_or_default();
    let mut init = RequestInit::new();
    init.with_method(req.method()).with_headers(headers);
    if !matches!(req.method(), Method::Get | Method::Head) {
        init.with_body(req.inner().body().map(JsValue::from));
    }
    let inner = Request::new_with_init(&format!("http://container/{tail}{query}"), &init)?;
    crate::routed::send(env, "COMPUTER", id, inner).await
}
