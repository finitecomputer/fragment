//! What the router hands a fragment's supervisor, and how it travels. The
//! router decides a request's fragment, the URL it arrived on, and who is
//! asking; `Routed` carries that in headers
//! only the router sets (`fragment_proto::routed`; a client's are dropped),
//! written once by `to_headers` and read once by `from_headers`, side by
//! side here so the two cannot drift.
//!
//! Who is asking arrives resolved (`Signed`) on the control API, and
//! unresolved (`Credential`) on a site request: most of a site's requests
//! answer alike for everyone who may see the fragment, so the fragment asks
//! the registry only when its answer depends on who is asking.
//!
//! Calls from inside the platform (the typed calls of fragment/calls.rs,
//! a run's Workflow's and the app's capabilities' among them, and a
//! computer's routes) are not routed requests: they carry no caller and
//! no URL, and the supervisor answers them before it decodes a `Routed`.
//! `internal_request` builds them, for Rust and for `entry.mjs`.
//!
//! Every call into a platform object goes out through `send` (or
//! `send_again`), here alone (xtask's guard), stamped with this release,
//! and every object's `fetch` checks it first (`refused`): a call from
//! another release is refused before anything is done, so a change to a
//! call's shape ships safely across the seconds a deploy takes
//! (fragment_core::release; docs/MODEL.md, "Calls between releases").

use std::ops::Deref;

use fragment_core::ledger::payer::{Hand, Spender};
use fragment_core::{npub, permit, public_error, release};
use fragment_proto::{routed, valid_fragment_name, ErrorBody, ErrorCode, Identity, IdentityKind};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
// the macro's generated code names `wasm_bindgen`: worker's re-export
use worker::wasm_bindgen::{self, prelude::*, JsCast};
use worker::{console_log, Delay, Env, Headers, Method, Request, RequestInit, Response, Url};

use crate::ReadJson;
use crate::config::Config;
use crate::error::{CellError, CellResult};
use crate::registry::calls;

/// Who is asking: an identity the registry vouched for, and the key it
/// signed with (none for a browser's session). It reads as its identity.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Signed {
    #[serde(flatten)]
    pub identity: Identity,
    /// 64 hex.
    pub key: Option<String>,
    /// An agent acting for someone (decision R17): the identity its
    /// signed URL named in `for`, which the router honors on an agent's
    /// request to a fragment only (`crate::acting_for`). The fragment acts
    /// with the lower of that identity's role and the agent's cap
    /// (`fragment_core::permit`), or, where that identity is not in and the
    /// agent is, as the agent itself (`FragmentCell::as_whom`).
    #[serde(default, rename = "for", skip_serializing_if = "Option::is_none")]
    pub acting_for: Option<String>,
    /// A mandate proves `acting_for` asked the agent
    /// (`fragment_core::mandate`, checked by the router): then it may be
    /// anyone, not only the agent's owner.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mandated: bool,
    /// That mandate's text, as it came: what a post it makes keeps, so an
    /// agent of the same owner's it asks there carries the same ask
    /// (FIN-615, PR 16a; channels.rs `mandated`). None from a router
    /// before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mandate: Option<String>,
    /// A fragment's site session's: the life it was signed in to (its
    /// npub, registry/calls.rs `LiveSession::life`). The fragment takes it
    /// only as its own life's (`fragment_core::site_signin::its_life`): a
    /// name made again since knows no one. None for every other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub life: Option<String>,
    /// A frame session's: the origin of the page it was made for (its
    /// embedder, `calls::LiveSession::embedder`), whose page it speaks to
    /// when this deployment shows its pages there (`Config::frame_page`).
    /// None for every other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedder: Option<String>,
}

impl Signed {
    /// Who signed, acting as themselves.
    pub fn new(identity: Identity, key: Option<String>) -> Signed {
        Signed { identity, key, acting_for: None, mandated: false, mandate: None, life: None, embedder: None }
    }

    /// Who a fragment's site session names, signed in to the life it
    /// names, and a frame session's page.
    pub fn of_site(live: calls::LiveSession) -> Signed {
        Signed { life: live.life, embedder: live.embedder, ..Signed::new(live.identity, None) }
    }

    /// Whom an agent's request acts for when that is not its owner, proven
    /// by a mandate: another person, as themselves (FIN-720).
    pub fn other_asker(&self) -> Option<&str> {
        self.acting_for.as_deref().filter(|a| !self.owner.as_deref().is_some_and(|o| permit::owner_is(a, o)))
    }

    /// Who spends when this signer does (fragment_core::ledger::payer): a
    /// person, or an agent with its owner and whom else it acts for. An
    /// agent has an owner from its making on.
    pub fn spender(&self) -> CellResult<Spender<'_>> {
        match self.kind {
            IdentityKind::Person => Ok(Spender::Person(&self.id)),
            IdentityKind::Agent => {
                let owner = self.owner.as_deref().ok_or_else(|| CellError::host("an agent without an owner"))?;
                Ok(Spender::Agent { id: &self.id, owner, other: self.other_asker() })
            }
        }
    }

    /// A person signing as themselves (no `for`): never an agent.
    pub fn in_person(&self) -> bool {
        self.kind == IdentityKind::Person && self.acting_for.is_none()
    }

    /// `owner` (`permit::owner_is`), in person (`in_person`).
    pub fn owner_in_person(&self, owner: &str) -> bool {
        self.in_person() && permit::owner_is(&self.id, owner)
    }
}

/// Whose hand a caller's spend in a fragment is in (fragment_core::ledger::payer):
/// a signer's, or no one's.
pub fn hand(signed: Option<&Signed>) -> CellResult<Hand<'_>> {
    match signed {
        Some(s) => Ok(Hand::Spender(s.spender()?)),
        None => Ok(Hand::Anyone),
    }
}

impl Deref for Signed {
    type Target = Identity;
    fn deref(&self) -> &Identity {
        &self.identity
    }
}

/// Who is asking a site request, as the router found them: not yet
/// resolved, since most of a site's requests answer alike for everyone who
/// may see the fragment (a page, a file). The fragment resolves it when its
/// answer depends on who is asking (`FragmentCell::identified`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Credential {
    /// The key a NIP-98 signature over the request was verified for (64
    /// hex): checking a signature needs no registry, so the router did.
    Key(String),
    /// The token of the fragment origin's session cookie (64 hex).
    Session(String),
    /// The token of its frame cookie (64 hex): a session made in a frame
    /// of a page that framed it through `__frame`.
    Frame(String),
}

impl Credential {
    fn well_formed(&self) -> bool {
        match self {
            Credential::Key(key) => npub::is_hex_key(key),
            Credential::Session(token) | Credential::Frame(token) => token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()),
        }
    }

    /// Who the credential names on `fragment`, asked of the registry: a key
    /// no one holds, or a revoked one, is 401; a session that is not live
    /// is nobody (a stale cookie leaves the request anonymous); a registry
    /// that cannot answer is 503, never anonymous (R15, rule 7).
    pub async fn resolve(self, env: &Env, fragment: &str) -> CellResult<Option<Signed>> {
        match self {
            Credential::Key(key) => {
                let identity = crate::ask_registry(env, &calls::Resolve { key: key.clone() }).await?;
                Ok(Some(Signed::new(identity, Some(key))))
            }
            Credential::Session(token) => Ok(site_session(env, token, fragment, false).await?.map(Signed::of_site)),
            Credential::Frame(token) => Ok(site_session(env, token, fragment, true).await?.map(Signed::of_site)),
        }
    }
}

/// The live session a fragment origin's cookie names (a frame's when
/// `frame`), or `None`: not live is nobody.
pub(crate) async fn site_session(env: &Env, token: String, fragment: &str, frame: bool) -> CellResult<Option<calls::LiveSession>> {
    match crate::ask_registry(env, &calls::Session { token, fragment: Some(fragment.to_string()), frame }).await {
        Ok(live) => Ok(Some(live)),
        Err(e) if e.code == ErrorCode::Unauthenticated => Ok(None),
        Err(e) => Err(e),
    }
}

/// A request the router hands a fragment's supervisor.
pub struct Routed {
    /// The fragment's name (`<label>--<suffix>`).
    pub name: String,
    /// The URL it arrived on: canonical URLs, cookies, and the query string
    /// all come from here.
    pub url: Url,
    /// Who is asking, resolved (the control API). `None` with no
    /// `credential`: anonymous.
    pub signed: Option<Signed>,
    /// Who is asking a site request, unresolved. Never beside `signed`.
    pub credential: Option<Credential>,
}

impl Routed {
    /// Writes the route into `headers` (the router's side).
    pub fn to_headers(&self, headers: &Headers) -> CellResult<()> {
        assert!(valid_fragment_name(&self.name), "the router routes to a valid name");
        assert!(self.signed.is_none() || self.credential.is_none(), "who is asking is resolved or not, never both");
        assert!(self.credential.as_ref().is_none_or(Credential::well_formed), "the router forwards a credential it checked");
        assert!(self.signed.as_ref().is_none_or(|s| s.acting_for.is_none() || s.kind == IdentityKind::Agent), "only an agent acts for someone");
        headers.set(routed::NAME, &self.name)?;
        headers.set(routed::URL, self.url.as_str())?;
        if let Some(signed) = &self.signed {
            let json = serde_json::to_string(signed).map_err(|e| CellError::host(format!("the signer: {e}")))?;
            headers.set(routed::SIGNED, &json)?;
        }
        if let Some(credential) = &self.credential {
            let json = serde_json::to_string(credential).map_err(|e| CellError::host(format!("the credential: {e}")))?;
            headers.set(routed::CREDENTIAL, &json)?;
        }
        Ok(())
    }

    /// Reads the route back (the supervisor's side). Only the router sets
    /// these headers, so a missing or malformed one is a host fault.
    pub fn from_headers(headers: &Headers) -> CellResult<Routed> {
        let name = headers.get(routed::NAME)?.filter(|n| valid_fragment_name(n)).ok_or_else(|| CellError::host("no fragment name from the router"))?;
        let url = headers.get(routed::URL)?.and_then(|u| Url::parse(&u).ok()).ok_or_else(|| CellError::host("no URL from the router"))?;
        let signed = match headers.get(routed::SIGNED)? {
            Some(json) => {
                let signed: Signed = crate::json_text(&json).map_err(|e| CellError::host(format!("the router's signer: {e}")))?;
                if !npub::is_identity(&signed.id) || signed.key.as_deref().is_some_and(|k| !npub::is_hex_key(k)) {
                    return Err(CellError::host("the router named a malformed signer"));
                }
                // the router honors `for` for an agent only, naming its
                // owner, and a mandate's asker for the agent it names
                let unproven = |f: &str| !signed.mandated && fragment_core::permit::may_act_for(signed.kind, signed.owner.as_deref(), f).is_err();
                if signed.acting_for.as_deref().is_some_and(|f| !npub::is_identity(f) || unproven(f)) || (signed.mandated && (signed.acting_for.is_none() || signed.kind != IdentityKind::Agent)) {
                    return Err(CellError::host("the router named a malformed `for`"));
                }
                Some(signed)
            }
            None => None,
        };
        let credential = match headers.get(routed::CREDENTIAL)? {
            Some(json) => {
                let credential: Credential = crate::json_text(&json).map_err(|e| CellError::host(format!("the router's credential: {e}")))?;
                if !credential.well_formed() || signed.is_some() {
                    return Err(CellError::host("the router named a malformed credential"));
                }
                Some(credential)
            }
            None => None,
        };
        Ok(Routed { name, url, signed, credential })
    }

    /// A request to the fragment as the router would hand it, made by the
    /// platform for a person: the share sheet's, their export's reads, a
    /// search across fragments, a sign-in's look. `inner` is its route
    /// there (`/api/…`, `/serve/…`, or the platform's own `/search/asked`
    /// and `/signin/known`, which the router maps no outside path to);
    /// `body` is JSON, and `range` a byte range of the answer. Asked again
    /// while the fragment refuses this release (it did nothing); its answer
    /// as the fragment made it. The router's own forward (lib.rs) is not
    /// one: it passes a client's headers, and its body may stream through.
    pub(crate) async fn ask(&self, env: &Env, method: Method, inner: &str, body: Option<&str>, range: Option<&str>) -> CellResult<Response> {
        self.ask_with(env, method, inner, body, range, &[]).await
    }

    /// [`Self::ask`] with internal platform headers (never forwarded from
    /// external requests by the router), such as `x-fragment-hops` and
    /// `x-fragment-expected-life` for `job.invoke`.
    pub(crate) async fn ask_with(&self, env: &Env, method: Method, inner: &str, body: Option<&str>, range: Option<&str>, extra: &[(&str, &str)]) -> CellResult<Response> {
        let make = || {
            let headers = Headers::new();
            self.to_headers(&headers)?;
            if body.is_some() {
                headers.set("content-type", "application/json")?;
            }
            if let Some(r) = range {
                headers.set("range", r)?;
            }
            for (k, v) in extra {
                headers.set(k, v)?;
            }
            let mut init = RequestInit::new();
            init.with_method(method.clone()).with_headers(headers);
            if let Some(b) = body {
                init.with_body(Some(b.into()));
            }
            Ok(Request::new_with_init(&format!("https://fragment.internal{inner}"), &init)?)
        };
        send_again(env, "FRAGMENT", &self.name, make).await
    }
}

/// The marker an internal route's caller carries, and its value: the router
/// never passes these headers, so a request with one came from inside.
/// `None`: the route needs none. A fragment's typed calls carry their own
/// (fragment/calls.rs).
fn marker(path: &str) -> CellResult<Option<(&'static str, &'static str)>> {
    if path.starts_with("call/") {
        Ok(Some((crate::fragment::calls::HEADER, "1")))
    } else if path.starts_with("computer/") {
        Ok(Some((crate::computer::INTERNAL_HEADER, "1")))
    } else if path.starts_with("wipe/") {
        Ok(Some((crate::wipe::WIPE_HEADER, "1")))
    } else if path.starts_with("vault/") {
        Ok(Some((crate::vault::VAULT_HEADER, "1")))
    } else if path.starts_with("index/") || path.starts_with("migrations/") || path.starts_with("door/") || path.starts_with("finite/") {
        // a search index is called by its fragment's supervisor alone:
        // the router never names one; the move's object is the router's
        // alone (its routes check who asks before they call it); a SimpleX
        // door is called by the platform alone (cell/door.mjs); an agent's
        // runtime object by its agent fragment alone (runs_on.rs, ended.rs)
        Ok(None)
    } else {
        Err(CellError::host(format!("{path} is not an internal route")))
    }
}

/// A call into a platform object from inside the platform: `path`
/// (`call/job/advance`, `computer/view`, `index/search`), with a JSON
/// body, marked as that route expects.
pub(crate) fn internal_request(path: &str, body: &str) -> CellResult<Request> {
    let headers = Headers::new();
    headers.set("content-type", "application/json")?;
    if let Some((header, value)) = marker(path)? {
        headers.set(header, value)?;
    }
    let mut init = RequestInit::new();
    init.with_method(Method::Post).with_headers(headers).with_body(Some(body.into()));
    Ok(Request::new_with_init(&format!("https://fragment.internal/{path}"), &init)?)
}

/// `internal_request`, its body a stream (or none) and its `headers` the
/// caller's: a SimpleX door's import, a computer's handover answer passed
/// on (simplex_move.rs), always through a stream of its own
/// (`js::passed_on`, Cloudflare's reorder).
pub(crate) fn internal_stream(path: &str, method: Method, headers: &[(&str, &str)], body: Option<worker::wasm_bindgen::JsValue>) -> CellResult<Request> {
    let body = body.map(crate::js::passed_on);
    let h = Headers::new();
    for (k, v) in headers {
        h.set(k, v)?;
    }
    if let Some((header, value)) = marker(path)? {
        h.set(header, value)?;
    }
    let mut init = RequestInit::new();
    init.with_method(method).with_headers(h).with_body(body);
    Ok(Request::new_with_init(&format!("https://fragment.internal/{path}"), &init)?)
}

/// Stamps a call into a platform object with this release
/// (`release::HEADER`).
fn stamp(req: &Request, env: &Env) -> CellResult<()> {
    // its release alone (`config::Release`), not the cell's whole `Config`:
    // an object's own module calls out too, and carries no `Config`
    let ours = crate::config::Release::from_env(env);
    req.headers().set(release::HEADER, &ours.deploy_id)?;
    Ok(())
}

/// The object's side, the first thing every platform object's `fetch`
/// does: a call from a release other than `own` (its deployment's
/// `FRAGMENT_DEPLOY_ID`, or the Registry's test stand-in, `skewFor`), or
/// naming none, is answered here, 503 `deploying` marked as this refusal
/// (`release::REFUSED`), before anything is read or done; `None` admits it.
pub(crate) fn refused(req: &Request, own: &str) -> worker::Result<Option<Response>> {
    let caller = req.headers().get(release::HEADER)?;
    let Err(skew) = release::admit(caller.as_deref(), own) else { return Ok(None) };
    // its route's first segment, never its path (a site's file is a
    // person's: FIN-1108)
    let path = req.path();
    let route = path.trim_start_matches('/').split('/').next().unwrap_or_default();
    console_log!("{}", serde_json::json!({ "event": "release.refused", "caller": skew.caller, "callee": skew.callee, "route": route }));
    let mut resp = CellError::new(ErrorCode::Deploying, skew.message()).response()?;
    resp.headers_mut().set(release::REFUSED, own)?;
    Ok(Some(resp))
}

/// What one call into an object came to: its answer, or its refusal of
/// this release (which did nothing), and the release it runs.
enum Sent {
    Answered(Response),
    Refused(CellError, String),
}

async fn sent(env: &Env, binding: &str, name: &str, req: Request) -> CellResult<Sent> {
    let stub = namespace(env, binding)?.get_by_name(name)?;
    sent_to(env, binding, name, stub, req).await
}

/// The objects of `binding`, reached here alone (xtask guards.rs).
fn namespace(env: &Env, binding: &str) -> CellResult<worker::ObjectNamespace> {
    Ok(env.durable_object(binding)?)
}

/// `sent`, to the object `stub` is (`name` says which, in a refusal's words).
async fn sent_to(env: &Env, binding: &str, name: &str, stub: worker::Stub, req: Request) -> CellResult<Sent> {
    stamp(&req, env)?;
    // a runtime that would not run the object now (Cloudflare's overload, a
    // self-hosted box with no room left for it) ran nothing: its caller
    // hears a busy server, to try again shortly, never a failure of ours
    // (FIN-1237)
    let mut resp = stub.fetch_with_request(req).await.map_err(|e| {
        let thrown = e.to_string();
        match public_error::thrown(&thrown) {
            ErrorCode::NodeFull => {
                console_log!("{}", serde_json::json!({ "event": "object.overloaded", "binding": binding, "thrown": thrown }));
                CellError::new(ErrorCode::NodeFull, public_error::BUSY)
            }
            _ => CellError::host(thrown),
        }
    })?;
    // an app's answer passed through with the mark would only be its own
    // request's refusal, as `serve::REFUSAL`'s would
    let Some(theirs) = resp.headers().get(release::REFUSED)?.filter(|_| resp.status_code() == 503) else {
        return Ok(Sent::Answered(resp));
    };
    let message = match resp.read_json::<ErrorBody>().await {
        Ok(b) if b.error == ErrorCode::Deploying => b.message,
        _ => format!("{binding} {name} runs another release: a deploy is going out; try again in a few seconds"),
    };
    let mut error = CellError::new(ErrorCode::Deploying, message);
    error.release_refused = Some(theirs.clone());
    Ok(Sent::Refused(error, theirs))
}

/// One call into the Durable Object `name` of `binding` (the only way the
/// cell calls one), stamped with this release: its answer, whatever it
/// is, or `deploying` when the object runs another release and refused it.
/// Asked once: for a request that cannot be made again (a body streamed
/// through, a socket's upgrade), or whose caller retries on its own.
pub(crate) async fn send(env: &Env, binding: &str, name: &str, req: Request) -> CellResult<Response> {
    match sent(env, binding, name, req).await? {
        Sent::Answered(resp) => Ok(resp),
        Sent::Refused(e, _) => Err(e),
    }
}

/// `send`, asked again while the object refuses this release (it did
/// nothing, so asking again is safe, however the call acts), after
/// `release::again_after_ms`'s waits: at most `release::ASKS` asks, then
/// `deploying`. `make` makes each ask's request. Only the object's own
/// refusal is asked again: a `deploying` it answers from a call of its
/// own is its answer, as it may have acted before that call.
pub(crate) async fn send_again(env: &Env, binding: &str, name: &str, make: impl Fn() -> CellResult<Request>) -> CellResult<Response> {
    // bounded: `again_after_ms` is `None` past `release::ASKS` refusals
    for refused in 1.. {
        let e = match sent(env, binding, name, make()?).await? {
            Sent::Answered(resp) => return Ok(resp),
            Sent::Refused(e, _) => e,
        };
        match release::again_after_ms(refused) {
            Some(ms) => Delay::from(std::time::Duration::from_millis(ms)).await,
            None => return Err(e),
        }
    }
    unreachable!("the asks are bounded")
}

/// A call into a platform object from inside the platform, as a type:
/// `PATH` names its route (as the object reads it: `/call/…`,
/// `/computer/…`, `/index`), the implementing type is its body, and
/// `Answer` is what a 200 carries. Each object's calls are defined once,
/// beside it (fragment/calls.rs, principal/calls.rs): its callers ask
/// with them (`call`, or `pass` for an answer passed on unread), and the
/// object decodes the same body (`decode`) and answers the same type
/// (`reply`), so the two ends agree at compile time. The Registry's and the
/// ledger's calls are the same idea, each still a trait of its own.
pub(crate) trait Call: Serialize {
    const PATH: &'static str;
    type Answer;
}

/// Whether `path` begins with `prefix`, at compile time: each object's
/// asker holds its calls to that object's own routes (`fragment::call`
/// to `/call/…`), so a call of another object's cannot compile against it.
pub(crate) const fn routed_under(path: &str, prefix: &str) -> bool {
    let (path, prefix) = (path.as_bytes(), prefix.as_bytes());
    if path.len() < prefix.len() {
        return false;
    }
    let mut i = 0;
    while i < prefix.len() {
        if path[i] != prefix[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Asks the object `name` of `binding` `call`: its answer, read as the
/// call's type, or its refusal as it named it. Asked again while it refuses
/// this release (`send_again`). Not an `async fn`: one future type
/// (`answered`'s) is the round trip of every call, and only writing the
/// body and reading the answer are the call's own, so a call type costs the
/// Wasm its encoder and its answer's decoder, never a state machine of its
/// own (an `async fn` per call type cost about 400 B each).
pub(crate) fn call<'a, C: Call>(env: &'a Env, binding: &'a str, name: &'a str, call: &C) -> impl std::future::Future<Output = CellResult<C::Answer>> + 'a
where
    C::Answer: DeserializeOwned + 'a,
{
    call_as::<C, C::Answer>(env, binding, name, call)
}

/// `call`, its answer read as `A`: the few fields of it a caller reads
/// (so no decoder of a whole answer it never reads, a computer's view,
/// comes into the cell), or, as a `Value`, a whole answer kept as it came.
pub(crate) fn call_as<'a, C: Call, A: DeserializeOwned + 'a>(env: &'a Env, binding: &'a str, name: &'a str, call: &C) -> impl std::future::Future<Output = CellResult<A>> + 'a {
    use futures_util::FutureExt;
    let path = C::PATH;
    answered(env, binding, name, path, call_body(call)).map(move |bytes| decoded(bytes, binding, name, path))
}

/// `call`'s answer as its bytes, unread: for a caller that passes it on
/// as it came (a computer's view, to its guest), or reads nothing of it.
pub(crate) fn call_bytes<'a, C: Call>(env: &'a Env, binding: &'a str, name: &'a str, call: &C) -> impl std::future::Future<Output = CellResult<Vec<u8>>> + 'a {
    answered(env, binding, name, C::PATH, call_body(call))
}

/// Every typed call's round trip: its 200's bytes, or its refusal.
async fn answered(env: &Env, binding: &str, name: &str, path: &'static str, body: CellResult<String>) -> CellResult<Vec<u8>> {
    object_answer(env, binding, name, path.trim_start_matches('/'), body?).await
}

/// An answer's bytes read as `A`: one that does not read is a host fault.
fn decoded<A: DeserializeOwned>(bytes: CellResult<Vec<u8>>, binding: &str, name: &str, path: &str) -> CellResult<A> {
    serde_json::from_slice(&bytes?).map_err(|e| CellError::host(format!("{binding} {name}'s answer to {path}: {e}")))
}

/// `call`, its answer passed on as the object made it, unread: its status,
/// headers and body. Not an `async fn`: one future type (`passed`'s)
/// serves every call.
pub(crate) fn pass<'a, C: Call>(env: &'a Env, binding: &'a str, name: &'a str, call: &C) -> impl std::future::Future<Output = CellResult<Response>> + 'a {
    passed(env, binding, name, C::PATH, call_body(call))
}

async fn passed(env: &Env, binding: &str, name: &str, path: &'static str, body: CellResult<String>) -> CellResult<Response> {
    let body = body?;
    send_again(env, binding, name, || internal_request(path.trim_start_matches('/'), &body)).await
}

fn call_body<C: Call>(call: &C) -> CellResult<String> {
    serde_json::to_string(call).map_err(|e| CellError::host(format!("{}'s body: {e}", C::PATH)))
}

/// A call's body as the object decodes it: one it cannot is the caller's fault.
pub(crate) fn decode<C: Call + DeserializeOwned>(body: &[u8]) -> CellResult<C> {
    serde_json::from_slice(body).map_err(|e| CellError::invalid(format!("{}: {e}", C::PATH)))
}

/// A call's answer, as its type says: a route cannot answer what its
/// callers do not decode.
pub(crate) fn reply<C: Call>(answer: CellResult<C::Answer>) -> CellResult<Response>
where
    C::Answer: Serialize,
{
    crate::json_answer(&answer?)
}

/// The internal call `path` with a JSON `body` on the Durable Object
/// `name` of `binding`: its answer, read from its bytes once as `T`, or its
/// refusal as it named it (`refusal`).
pub(crate) async fn ask_object<T: DeserializeOwned>(env: &Env, binding: &str, name: &str, path: &str, body: &impl Serialize) -> CellResult<T> {
    let bytes = ask_bytes(env, binding, name, path, body).await?;
    serde_json::from_slice(&bytes).map_err(|e| CellError::host(format!("{binding} {name}'s answer to {path}: {e}")))
}

/// `ask_object`'s answer as its bytes, unread: for a caller that passes it
/// on as it came (the router, a person's Vault's answer to them).
pub(crate) async fn ask_bytes(env: &Env, binding: &str, name: &str, path: &str, body: &impl Serialize) -> CellResult<Vec<u8>> {
    let body = serde_json::to_string(body).map_err(|e| CellError::host(format!("{path}'s body: {e}")))?;
    object_answer(env, binding, name, path, body).await
}

/// `ask_object`'s round trip, one copy for every answer's type: its 200's
/// bytes, or its refusal. The move's router (migrations.rs) asks with a
/// body already text, and passes its answers on unread.
pub(crate) async fn object_answer(env: &Env, binding: &str, name: &str, path: &str, body: String) -> CellResult<Vec<u8>> {
    let mut resp = send_again(env, binding, name, || internal_request(path, &body)).await?;
    let status = resp.status_code();
    let bytes = resp.bytes().await?;
    if status == 200 {
        return Ok(bytes);
    }
    Err(refusal(&bytes, || format!("{binding} {name} answered {status} to {path}")))
}

/// A refusal another object (or a fragment's handler) answered, read from
/// its bytes as `CellError::response` wrote it: its code, message, reason
/// (FIN-352's, through a computer's door ticket) and wait (a paused shared
/// key's: FIN-448); or, not one, a host failure saying who answered what.
pub(crate) fn refusal(bytes: &[u8], what: impl FnOnce() -> String) -> CellError {
    match serde_json::from_slice::<ErrorBody>(bytes) {
        Ok(e) => CellError { reason: e.reason, retry_after_ms: e.retry_after_ms, ..CellError::new(e.error, e.message) },
        Err(_) => CellError::host(what()),
    }
}

/// The path a deploy's probe of an object asks (`probed`, `objects`), with
/// `PROBE_HEADER`: the router passes no client's header of that name
/// (lib.rs `PASSED_HEADERS`), so only the Worker's own `/healthz/objects`
/// meets an object's answer to it.
const PROBE_PATH: &str = "/__probe";
const PROBE_HEADER: &str = "x-fragment-probe";

/// The probe object of each class `/healthz/objects` asks: the Registry,
/// the deployment's one (the busiest object, held on its old code longest
/// at a deploy), and an object of each other class named for the probe, a
/// name no fragment, person or computer has (`__`). One that never existed
/// is made by the probe, its schema's steps run and nothing more.
const PROBED: [(&str, &str, &str); 10] = [
    ("Registry", "REGISTRY", crate::registry::NAME),
    ("Principal", "PRINCIPAL", "__probe"),
    ("Ledger", "LEDGER", "__probe"),
    ("Fragment", "FRAGMENT", "__probe"),
    ("Computer", "COMPUTER", "__probe"),
    ("SearchIndex", "SEARCH_INDEX", "__probe"),
    ("Vault", "VAULT", "__probe"),
    // one object, the move's (migrations.rs): its own name, as the registry's
    ("Migrations", "MIGRATIONS", crate::migrations::NAME),
    // a SimpleX door's (cell/door.mjs): JavaScript, its own release check
    ("SimplexDoor", "SIMPLEX_DOOR", "__probe"),
    // an agent's runtime object on the platform (finite_agent.rs)
    ("FiniteAgent", "FINITE_AGENT", "__probe"),
];

/// An object's answer to a deploy's probe, the second thing its `fetch`
/// does, right after its release check (`refused`): its schema ready
/// (200), or the refusal every call of its gets (`schema_refused`).
/// `None` for any other call, which goes on as before.
pub(crate) fn probed(req: &Request, schema: &crate::schema::Schema) -> worker::Result<Option<Response>> {
    if req.path() != PROBE_PATH || !req.headers().has(PROBE_HEADER)? {
        return Ok(None);
    }
    match schema.ready() {
        Ok(()) => Response::from_json(&serde_json::json!({ "ready": true })).map(Some),
        Err(e) => e.response().map(Some),
    }
}

/// The request a deploy's probe of an object asks (`probed`).
fn probe_request() -> CellResult<Request> {
    let headers = Headers::new();
    headers.set(PROBE_HEADER, "1")?;
    let mut init = RequestInit::new();
    init.with_method(Method::Get).with_headers(headers);
    Ok(Request::new_with_init(&format!("https://probe.internal{PROBE_PATH}"), &init)?)
}

/// The object an operator wakes (`wake`), by the id Cloudflare lists it
/// under: 64 lowercase hex digits.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Wake {
    id: String,
}

/// An operator's wake of one platform object (`POST /api/admin/objects/
/// {class}/wake`; docs/api.md, Operators): it starts as any call starts
/// it, its schema made current (an object made before versions adopted at
/// step 1, or refused), and answers as a deploy's probe does (`probed`):
/// `{class, id, ready: true}`, or its refusal (`schema_refused`, naming
/// it and why; `deploying` from another release). Asked again, it answers the
/// same and runs nothing. It exists for the objects no call has started
/// since versions came (docs/technical-debt-ledger.md), and goes with them.
pub(crate) async fn wake(env: &Env, class: &str, Wake { id }: Wake) -> CellResult<serde_json::Value> {
    let Some((class, binding, _)) = PROBED.iter().find(|(c, _, _)| c.eq_ignore_ascii_case(class)).copied() else {
        let classes: Vec<&str> = PROBED.iter().map(|(c, _, _)| *c).collect();
        return Err(CellError::invalid(format!("no class {class:?}: one of {}", classes.join(", "))));
    };
    if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Err(CellError::invalid("an object's id is 64 lowercase hex digits"));
    }
    // Cloudflare refuses an id of another namespace (another class, another
    // account's) here, before any object is made
    let ns = namespace(env, binding)?;
    let id = ns.id_from_string(&id).map_err(|_| CellError::invalid(format!("{id} is no {class} object's id")))?;
    let named = id.to_string();
    match sent_to(env, binding, &named, id.get_stub()?, probe_request()?).await? {
        Sent::Answered(resp) if resp.status_code() == 200 => Ok(serde_json::json!({ "class": class, "id": named, "ready": true })),
        Sent::Answered(mut resp) => {
            let status = resp.status_code();
            match resp.read_json::<ErrorBody>().await {
                Ok(b) => Err(CellError::new(b.error, b.message)),
                Err(_) => Err(CellError::host(format!("{class} {named} answered its wake {status}"))),
            }
        }
        Sent::Refused(e, _) => Err(e),
    }
}

/// `GET /healthz/objects` (docs/api.md, Health): this Worker's release,
/// and what each class's probe object (`PROBED`) answered it, asked once
/// each, at once: `{"release", "objects": {<class>: {"release"} |
/// {"refusedBy"} | {"error"}}}`, 200 when every one admitted this release
/// with its schema ready, else 503. A deploy asks it until it is 200
/// (xtask/src/deploy.rs). Anyone may: each answer is a release, which
/// every answer of the platform names already (`x-fragment-deploy`), and
/// each ask is answered before anything else an object does, as cheaply as
/// the refusal any call of another release gets.
pub(crate) async fn objects(env: &Env, cfg: &Config) -> CellResult<Response> {
    let ask = |binding: &'static str, name: &'static str| async move { sent(env, binding, name, probe_request()?).await };
    let answers = futures_util::future::join_all(PROBED.iter().map(|(_, binding, name)| ask(binding, name))).await;
    let mut objects = serde_json::Map::new();
    let mut all = true;
    for ((class, _, _), answer) in PROBED.iter().zip(answers) {
        let said = match answer {
            Ok(Sent::Answered(resp)) if resp.status_code() == 200 => serde_json::json!({ "release": cfg.deploy_id }),
            Ok(Sent::Answered(mut resp)) => {
                let status = resp.status_code();
                let v: serde_json::Value = resp.read_json().await.unwrap_or(serde_json::Value::Null);
                serde_json::json!({ "error": format!("{status} {}: {}", v["error"].as_str().unwrap_or("?"), v["message"].as_str().unwrap_or("")) })
            }
            Ok(Sent::Refused(_, theirs)) => serde_json::json!({ "refusedBy": theirs }),
            Err(e) => serde_json::json!({ "error": e.message }),
        };
        all &= said.get("release").is_some();
        objects.insert(class.to_string(), said);
    }
    let body = serde_json::json!({ "release": cfg.deploy_id, "objects": objects });
    Ok(Response::from_json(&body)?.with_status(if all { 200 } else { 503 }))
}

/// `internal_request` for `entry.mjs` (the job driver's and the `Files`
/// and `Search` capabilities' calls, and a computer's reports to itself),
/// stamped with the release of `env` (the caller's), so the JavaScript
/// names no header. A class with a static method, because worker-build
/// exports classes by name and a free function only as a method of the
/// Worker's entrypoint.
// exported by the cell's build alone (lib.rs, "Two Workers, one crate")
#[cfg_attr(feature = "cell", wasm_bindgen(wasm_bindgen = worker::wasm_bindgen))]
pub struct InternalRoute;

#[cfg_attr(feature = "cell", wasm_bindgen)]
impl InternalRoute {
    pub fn request(env: JsValue, path: &str, body: &str) -> Result<worker::web_sys::Request, JsValue> {
        let env: Env = env.unchecked_into();
        let req = internal_request(path, body).map_err(|e| JsValue::from_str(&e.message))?;
        stamp(&req, &env).map_err(|e| JsValue::from_str(&e.message))?;
        // the handle, not JavaScript's `Request.clone()` (which tees the body)
        Ok(Clone::clone(req.inner()))
    }

    /// What a refusal the fragment answered (`headers`, `body`) says to
    /// the app's own code, for its `Files` and `Search` capabilities
    /// (`error::app_said`): the platform's own failure as a fixed sentence
    /// and a reference, else nothing, and the app reads its body's own.
    /// The JavaScript names no header here either.
    pub fn refused(headers: JsValue, body: &str) -> Option<String> {
        let headers: worker::web_sys::Headers = headers.unchecked_into();
        let mark = headers.get(crate::error::PLATFORM_REFUSAL).ok().flatten();
        crate::error::app_said(mark.as_deref(), body)
    }
}
