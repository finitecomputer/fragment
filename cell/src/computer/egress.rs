//! A computer's egress (docs/computers.md, "Egress"): every request its
//! guest sends to the platform's API, to a model, or to a host whose
//! placeholders the swap fills (entry.mjs's `ComputerEgress`), answered
//! in-process for the computer its props name. Moved out of computer.rs
//! as it was (FIN-986).

use std::collections::BTreeMap;

use fragment_core::catalog::{self, Kind};
use fragment_core::ledger::payer::{self as paying, Cause, Spender};
use fragment_core::ledger::uses::{self, Used};
use fragment_core::price::Usage;
use fragment_core::swap::{self, Placeholder, Plan};
use fragment_core::permit::{self, Lent};
use fragment_proto::ErrorCode;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use worker::wasm_bindgen;

use crate::ReadJson;
use crate::config::Config;
use crate::error::{CellError, CellResult};
use crate::fragment::json_response;
use crate::js;
use fragment_core::gather::Gathered;
use fragment_core::host::Host;

use super::*;

/// The largest request body the egress signs and hands on (it is hashed
/// for NIP-98 first, so it is read whole). A blob's upload is not read: it
/// streams through (`egress_api`), at most the router's
/// `limits::BLOB_MAX_BYTES`.
const EGRESS_BODY_MAX_BYTES: usize = 32 * 1024 * 1024;

/// Every request a computer's guest sends to `api.fragment.internal`,
/// `model.fragment.internal`, or a host the swap catches (entry.mjs's
/// `ComputerEgress`, whose props name the computer and the route). A class with a static method, as
/// `InternalRoute` is: worker-build exports classes by name.
// exported by the cell's build alone (lib.rs, "Two Workers, one crate")
#[cfg_attr(feature = "cell", wasm_bindgen(wasm_bindgen = worker::wasm_bindgen))]
pub struct ComputerEgress;

/// `resp` with no header of the relay's family (`fragment_core::relay::
/// is_relay_header`): an answer the relay route did not make, which may be
/// another's passed through (a fragment's, an app's). Headers are copied
/// whole into a new set, since a fetched answer's own cannot be changed.
fn unrelayed(resp: Response, computer: &str, route: &str) -> Response {
    let forged: Vec<String> = resp.headers().keys().filter(|k| fragment_core::relay::is_relay_header(k)).collect();
    if forged.is_empty() {
        return resp;
    }
    // how many, never their names (an answer's, which may hold anything)
    // nor its path (what its agent reached: FIN-1108)
    console_log!("{}", json!({ "egress": route, "computer": computer, "dropped": forged.len() }));
    let headers = Headers::new();
    for (k, v) in resp.headers().entries() {
        if !fragment_core::relay::is_relay_header(&k) {
            let _ = headers.append(&k, &v);
        }
    }
    resp.with_headers(headers)
}

#[cfg_attr(feature = "cell", wasm_bindgen)]
impl ComputerEgress {
    /// An XFTP relay of `computer`'s ended, having carried `bytes`: its
    /// place freed and its bytes counted (fragment_core::relay). Logged on
    /// failure, never failed: its lease lapses on its own.
    pub async fn relay_closed(env: Env, computer: String, lease: String, bytes: f64) {
        let bytes = if bytes.is_finite() && bytes > 0.0 { bytes as u64 } else { 0 };
        if let Err(e) = tell(&env, &computer, &calls::RelayClose { lease, bytes }).await {
            console_error!("{}", json!({ "computer": computer, "relay": "close unheard", "error": e.code }));
        }
    }

    /// A head the life `epoch` of `computer`'s disk posts (cell/fpac.mjs,
    /// `POST /head`): the DO moves its head only by the head's rules
    /// (`fragment_core::computer::fpac::decide`). Answers `{answer}`
    /// (`taken`, `same`) or `{refused, status}`; a DO unheard is `503`,
    /// which the guest's daemon tries again.
    pub async fn disk_head(env: Env, computer: String, epoch: f64, line: String) -> JsValue {
        let epoch = if epoch.is_finite() && epoch >= 1.0 { epoch as u64 } else { 0 };
        match call(&env, &computer, &calls::DiskHead { epoch, line }).await {
            Ok(answer) => js::to_js(&answer),
            Err(e) => {
                console_error!("{}", json!({ "computer": computer, "disk": "head unheard", "error": e.code }));
                js::to_js(&json!({ "refused": "the platform did not answer", "status": 503 }))
            }
        }
    }

    /// Its boot's word, through its disk's route (cell/fpac.mjs, `POST
    /// /unusable`), that the head start `epoch` handed it (`head`, none on
    /// a new disk) will not open: to the Computer DO, which takes it only
    /// from the life that runs (`computer/disk-unusable`). Answers
    /// `{taken}`; a DO unheard, `{taken: false}`, and the start's wait for
    /// its guest ends it as a dead start.
    pub async fn disk_unusable(env: Env, computer: String, epoch: f64, head: Option<String>, why: String, blank: bool, unmountable: bool) -> JsValue {
        let epoch = if epoch.is_finite() && epoch >= 1.0 { epoch as u64 } else { 0 };
        match call(&env, &computer, &calls::DiskUnusable { epoch, head, why, blank, unmountable }).await {
            Ok(answer) => js::to_js(&answer),
            Err(e) => {
                console_error!("{}", json!({ "computer": computer, "disk": "unusable unheard", "error": e.code }));
                js::to_js(&json!({ "taken": false }))
            }
        }
    }

    /// The disk route's rules (cell/fpac.mjs), one source each: an object
    /// name's epoch, by its grammar (none: outside it); a body's bound; a
    /// head line's bound. Epochs are start generations, far under 2^53.
    pub fn fpac_name_epoch(name: String) -> Option<f64> {
        fragment_core::computer::fpac::object_epoch(&name).map(|e| e as f64)
    }

    pub fn fpac_object_bytes_max() -> f64 {
        fragment_core::computer::fpac::OBJECT_BYTES_MAX as f64
    }

    pub fn fpac_head_line_max() -> f64 {
        fragment_core::computer::fpac::HEAD_LINE_MAX_BYTES as f64
    }

    pub async fn handle(request: worker_sys::web_sys::Request, env: Env, ctx: worker_sys::Context, computer: String, route: String, epoch: Option<f64>, diagnose: Option<f64>) -> worker_sys::web_sys::Response {
        let req = Request::from(request);
        let ctx = Context::new(ctx);
        let (method, path) = (req.method().to_string(), req.path());
        // the life a disk start's route names (its props': entry.mjs)
        let epoch = epoch.filter(|e| e.is_finite() && *e >= 1.0).map(|e| e as u64);
        // until when its owner lets Finite diagnose it (its props': FIN-1108)
        let diagnose = diagnose.filter(|d| d.is_finite() && *d >= 1.0).map(|d| d as i64);
        // a model call's agent, for its line
        let agent = (route == "model").then(|| fragment_core::models::agent_named(req.headers().get(AGENT_HEADER).ok().flatten().as_deref(), req.headers().get("authorization").ok().flatten().as_deref()).ok()).flatten();
        let t0 = js::now_ms();
        let answered = match route.as_str() {
            "api" => egress_api(req, &env, &ctx, &computer, epoch, false).await,
            "model" => egress_model(req, &env, &ctx, &computer).await,
            "swap" => egress_swap(req, &env, &ctx, &computer, diagnose).await,
            "codestorage" => egress_codestorage(req, &env).await,
            r => Err(CellError::new(ErrorCode::NotFound, format!("no egress route {r}"))),
        };
        // one line per refusal (lesson 14): the guest's requests never reach
        // wrangler's request log, being answered in-process. A refusal is its
        // computer's health, named by it with its code or status; its path,
        // its words, and a model call's agent and time are what its agents
        // did, only while its owner lets Finite diagnose it (FIN-1108)
        let failed = match &answered {
            Ok(r) if r.status_code() < 400 => None,
            Ok(r) => Some(json!({ "egress": route, "computer": computer, "method": method, "status": r.status_code() })),
            Err(e) => Some(json!({ "egress": route, "computer": computer, "method": method, "error": e.code })),
        };
        let now = js::now_ms();
        let message = answered.as_ref().err().map(|e| e.message.clone());
        let did = match route.as_str() {
            "model" => json!({ "egress": "model", "computer": computer, "agent": agent, "path": path, "status": answered.as_ref().map(|r| r.status_code()).ok(), "message": message, "ms": now - t0 }),
            _ if failed.is_some() => json!({ "path": path, "message": message }),
            _ => Value::Null,
        };
        crate::diagnose::line(diagnose, now, failed.unwrap_or(Value::Null), did);
        // the egress's own refusal keeps its message, for this computer's
        // agent alone (docs/security/error-responses.md), never the
        // platform's mark; nor does any answer it passes on (`error::foreign`)
        let resp = answered.or_else(|e| e.unmarked_response().map_err(CellError::from)).and_then(|r| Ok(crate::error::foreign(r)?)).unwrap_or_else(|_| Response::error("egress failed", 500).expect("a plain response"));
        // only the relay route's own answer may tell the shim to pipe
        // (fragment_core::relay::HEADER): any other, a fragment's or an
        // app's passed through among them, is stripped of the family
        let relay_route = route == "api" && path == fragment_core::relay::ROUTE;
        let resp = if relay_route { resp } else { unrelayed(resp, &computer, &route) };
        resp.into()
    }
}

/// The guest's request to the platform's API (`/api/…`) or a fragment's
/// own routes (`/f/<fragment>/…`), as the agent its `x-fragment-agent`
/// names: the agent fragment signs it (NIP-98) only when it runs on this
/// computer, and the router answers it as it would from the internet.
/// Without the header, only the computer's own routes answer. A storage
/// token names the code.storage the guest can reach: its egress's, on a
/// local fleet (`egress_codestorage`).
async fn egress_api(mut req: Request, env: &Env, ctx: &Context, computer: &str, epoch: Option<u64>, model_call: bool) -> CellResult<Response> {
    let url = req.url()?;
    let path = url.path().to_string();
    match path.as_str() {
        "/api/computer" => {
            // its bridge says whether its image does SimpleX (docs/bridge.md, "SimpleX")
            let simplex = url.query_pairs().any(|(k, v)| k == "simplex" && v == "1");
            // a disk's boot says what its mount did (docs/computers.md, "The
            // start line"): each a number, or left out
            let number = |key: &str| url.query_pairs().find(|(k, _)| k == key).and_then(|(_, v)| v.parse::<u64>().ok());
            let disk = calls::GuestDisk { mount_ms: number("diskMountMs"), misses: number("diskMisses"), refetches: number("diskRefetches") };
            // what its guest says of reaching what its agents need (FIN-1065,
            // FIN-1108): its names' pin and its DNS check, as changed, and its
            // calls that got no answer since its last read. Its owner is told
            // (its Computer's notice); the line, its health, names its computer
            // (FIN-1108: health lines name it, what its agents did doesn't)
            let word = |key: &str, words: &[&'static str]| url.query_pairs().find(|(k, _)| k == key).and_then(|(_, v)| words.iter().copied().find(|w| *w == v));
            let time = |key: &str| url.query_pairs().find(|(k, _)| k == key).and_then(|(_, v)| v.parse::<i64>().ok());
            let (pin, dns) = (word("pin", &["pinned", "theirs", "unpinned"]), word("dns", &["ok", "repinned", "failing"]));
            let (failed, lookups) = (number("failed"), number("lookups"));
            if pin.is_some() || dns.is_some() || failed.is_some() {
                console_log!("{}", json!({ "guest": "reach", "computer": computer, "pin": pin, "dns": dns, "failed": failed, "lookups": lookups }));
            }
            let reach = fragment_core::computer::reach::Heard { dns: dns.map(str::to_string), dns_since: time("dnsSince"), failed_since: failed.filter(|n| *n > 0).and(time("failedSince")) };
            // its view, passed on to its guest as the computer wrote it
            return crate::json_response::json_bytes(bytes(env, computer, &calls::Guest { simplex, disk, epoch, reach }).await?);
        }
        // a bridge from before FIN-615 PR 8 tells its turns here, and takes
        // a 404 as nothing to tell (its `unknown_ok`): answered so, never
        // signed for it, which on someone else's ask could refuse and hold
        // its turn (the debt ledger, "An old bridge's turns route")
        "/api/computer/turns" => return Err(CellError::new(ErrorCode::NotFound, "no route tells an agent's turns: its places open them")),
        // a link's ticket redeemed with its door's public key, at the agent
        // fragment it names, for this computer alone (fragment_core::door)
        "/api/computer/door" if req.method() == Method::Post => {
            let v: Value = serde_json::from_slice(&crate::read_body(&mut req, 4_096).await?).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            let agent = v["agent"].as_str().filter(|a| fragment_proto::valid_fragment_name(a)).ok_or_else(|| CellError::invalid("name the agent fragment (agent)"))?;
            let asked = json!({ "computer": computer, "door": v["door"], "nonce": v["nonce"], "key": v["key"] });
            return json_response(&crate::fragment::ask(env, agent, "computer/door-key", &asked).await?);
        }
        // an XFTP relay (fragment_core::relay): its host and port allowed and
        // a place held at its computer, the shim's `ComputerEgress` pipes it
        // (entry.mjs `relay`), told how by these headers, which it alone reads
        p if p == fragment_core::relay::ROUTE => {
            let q: BTreeMap<String, String> = url.query_pairs().into_owned().gathered();
            let (host, port) = fragment_core::relay::target(&Config::from_env(env).connectors, q.get("host").map_or("", String::as_str), q.get("port").map_or("", String::as_str)).map_err(|r| CellError::new(ErrorCode::Forbidden, r.message()))?;
            if !req.headers().get("upgrade")?.is_some_and(|u| u.eq_ignore_ascii_case("websocket")) {
                return Err(CellError::invalid("a relay is a WebSocket"));
            }
            let held = call(env, computer, &calls::RelayOpen { host: host.to_string(), port }).await?;
            let lease = Some(held.lease.as_str()).filter(|l| l.len() == 32).ok_or_else(|| CellError::host("a relay's lease"))?;
            let allowance = Some(held.bytes_max).filter(|b| (fragment_core::relay::ALLOWANCE_MIN..=fragment_core::relay::BYTES_MAX).contains(b)).ok_or_else(|| CellError::host("a relay's allowance"))?;
            let headers = Headers::new();
            headers.set(fragment_core::relay::HEADER, lease)?;
            headers.set("x-fragment-relay-host", host)?;
            headers.set("x-fragment-relay-port", &port.to_string())?;
            headers.set("x-fragment-relay-bytes", &allowance.to_string())?;
            headers.set("x-fragment-relay-ms", &fragment_core::relay::MS_MAX.to_string())?;
            return Ok(Response::empty()?.with_headers(headers));
        }
        // one of its agents keeps it awake for a job its turns leave running,
        // or ends that (FIN-1198; docs/computers.md, "Awake holds"): asked
        // from a turn, as the agent its header names, its computer's own
        "/api/computer/awake" => {
            let agent = req.headers().get(AGENT_HEADER)?.filter(|a| fragment_proto::valid_fragment_name(a)).ok_or_else(|| CellError::invalid("name the agent that asks (x-fragment-agent)"))?;
            let held = match req.method() {
                Method::Post => {
                    let ask: fragment_proto::computer::AwakeAsk = serde_json::from_slice(&crate::read_body(&mut req, 1_024).await?).map_err(|e| CellError::invalid(format!("body: {e}")))?;
                    if let Some(why) = fragment_core::computer::awake_ask_refused(&ask.reason, ask.for_ms) {
                        return Err(CellError::invalid(why));
                    }
                    call(env, computer, &calls::Awake { agent, reason: ask.reason, for_ms: ask.for_ms }).await?
                }
                Method::Delete => call(env, computer, &fragment_proto::computer::AwakeStop { agent, since: None }).await?,
                _ => return Err(CellError::invalid("POST keeps it awake, DELETE ends that")),
            };
            return json_response(&held);
        }
        // the keepalive, and the notices socket (told which chat has news,
        // keeping nothing awake): each the computer object's own WebSocket
        "/api/computer/keepalive" | "/api/computer/notices" => {
            let kind = path.trim_start_matches("/api/computer/");
            // a page in the guest's browser could open it too (a browser
            // names its page's origin on every WebSocket); the guest's own
            // client names none
            if kind == "notices" && req.headers().get("origin")?.is_some() {
                return Err(CellError::new(ErrorCode::Forbidden, "the notices socket is the guest's own, not a page's"));
            }
            let headers = Headers::new();
            headers.set(KIND_HEADER, kind)?;
            for k in ["upgrade", "sec-websocket-key", "sec-websocket-version", "sec-websocket-protocol", "sec-websocket-extensions"] {
                if let Some(v) = req.headers().get(k)? {
                    headers.set(k, &v)?;
                }
            }
            headers.set("connection", "Upgrade")?;
            let mut init = RequestInit::new();
            init.with_method(Method::Get).with_headers(headers);
            let inner = Request::new_with_init(&format!("https://computer.internal/{kind}"), &init)?;
            // the computer object's refusal, said to its guest as the edge says one
            let reference = crate::error::reference_of(&req)?;
            let answered = crate::routed::send(env, "COMPUTER", computer, inner).await?;
            return Ok(crate::error::public_answer(answered, &reference).await?);
        }
        _ => {}
    }
    as_agent(req, env, ctx, computer, model_call).await
}

/// A request as the agent its `x-fragment-agent` names, from `host` (the
/// text of a computer whose guest sent it, or of the platform, whose
/// runtime object did: `PlatformEgress`): the agent fragment signs it
/// (NIP-98) only while that is its host (runs_on.rs `hosted_on`), and the
/// router answers it as it would from the internet.
pub(crate) async fn as_agent(mut req: Request, env: &Env, ctx: &Context, host: &str, model_call: bool) -> CellResult<Response> {
    let cfg = Config::from_env(env);
    let url = req.url()?;
    let path = url.path().to_string();
    let computer = match Host::parse(host) {
        Some(Host::Computer(computer)) => Some(computer),
        Some(Host::Platform) => None,
        None => return Err(CellError::host(format!("{host:?} is no host"))),
    };
    let agent = req.headers().get(AGENT_HEADER)?.ok_or_else(|| CellError::new(ErrorCode::Unauthenticated, "name the agent this acts as (x-fragment-agent)"))?;
    if !fragment_proto::valid_fragment_name(&agent) {
        return Err(CellError::invalid("x-fragment-agent names an agent fragment (<label>--<suffix>)"));
    }
    let platform = cfg.platform();
    let arrived = Url::parse(&platform).map_err(|e| CellError::host(format!("FRAGMENT_PLATFORM_URL: {e}")))?;
    let query = url.query().map(|q| format!("?{q}")).unwrap_or_default();
    let target = match path.strip_prefix("/f/") {
        Some(rest) => {
            let (name, tail) = rest.split_once('/').unwrap_or((rest, ""));
            if !fragment_proto::valid_fragment_name(name) {
                return Err(CellError::invalid("/f/<fragment>/… names a fragment"));
            }
            format!("{}/{tail}{query}", cfg.origin(&arrived, name))
        }
        None if path.starts_with("/api/") => format!("{platform}{path}{query}"),
        None => return Err(CellError::new(ErrorCode::NotFound, "the API is /api/… and a fragment's routes /f/<fragment>/…")),
    };
    let method = req.method();
    // Only the platform's token endpoint: a channel or app route with
    // this suffix keeps its own body. Decode as the fragment router does.
    let segments: Vec<&str> = path.split('/').collect();
    let storage_token = method == Method::Get
        && matches!(segments.as_slice(), ["", "api", "f", _, endpoint] if crate::fragment::decode_segment(endpoint) == "storage-token");
    let socket = req.headers().get("upgrade")?.is_some_and(|u| u.eq_ignore_ascii_case("websocket"));
    // A blob's bytes stream through, as the router takes them from the
    // internet: their length declared, no payload hash. The signature binds
    // the URL, which names their hash; the fragment checks it as they come.
    let blob_put = method == Method::Put && matches!(segments.as_slice(), ["", "api", "f", _, "blobs", sha] if fragment_core::blob::valid_sha(sha));
    let body = match method {
        Method::Get | Method::Head => vec![],
        _ if blob_put => vec![],
        _ => crate::read_body(&mut req, EGRESS_BODY_MAX_BYTES).await?,
    };
    // a wake subscription is its host's to ask for, for an agent it runs:
    // the agent fragment that signs for it names its identity, and each
    // record wakes that agent (runs_on.rs)
    if method == Method::Post && path.ends_with("/subscriptions") {
        if let Ok(v) = serde_json::from_slice::<Value>(&body) {
            if v["wake"] == true {
                let fragment = target_fragment(&path).ok_or_else(|| CellError::invalid("a wake subscription is on a fragment"))?;
                let channel = v["channel"].as_str().ok_or_else(|| CellError::invalid("name a channel"))?;
                let who = crate::fragment::ask(env, &agent, "computer/identity", &json!({ "host": host })).await?;
                let identity = who["identity"].as_str().ok_or_else(|| CellError::host("the agent fragment named no identity"))?;
                let body = json!({ "agent": agent, "identity": identity, "channel": channel });
                return json_response(&crate::fragment::ask(env, &fragment, "computer/subscribe", &body).await?);
            }
        }
    }
    let payload = (!body.is_empty()).then(|| hex::encode(Sha256::digest(&body)));
    let signed = match crate::fragment::ask(
        env,
        &agent,
        "computer/sign",
        &json!({ "host": host, "method": method.as_ref(), "url": target, "payload": payload, "fragment": target_fragment(&path) }),
    )
    .await {
        // Only the model's signing preflight, before route() can dispatch
        // to any provider. A nested deploying answer has no provenance.
        Err(e) if model_call && fragment_core::release::model_not_dispatched(e.code, e.release_refused.as_deref()) => {
            let mut response = e.response()?;
            response.headers_mut().set(fragment_core::release::MODEL_NOT_DISPATCHED, "deploying")?;
            response.headers_mut().set(fragment_core::release::REFUSED, e.release_refused.as_deref().expect("a direct guard refusal"))?;
            return Ok(response);
        }
        other => other?,
    };
    let authorization = signed["header"].as_str().ok_or_else(|| CellError::host("the agent fragment signed nothing"))?;
    // what it signed: for its owner, the proof of whose ask this is in
    // place of `for` (runs_on.rs `asked`), which no guest's header names
    let target = signed["url"].as_str().map_or(target, str::to_string);
    let headers = Headers::new();
    if let Some(m) = signed["mandate"].as_str() {
        headers.set(fragment_core::mandate::HEADER, m)?;
    }
    // the caller's tier, which the model route reads (`Models::named`), and no other of ours
    for k in ["content-type", "accept", "if-none-match", "range", fragment_core::models::TIER_HEADER] {
        if let Some(v) = req.headers().get(k)? {
            headers.set(k, &v)?;
        }
    }
    if socket {
        headers.set("upgrade", "websocket")?;
        headers.set("connection", "Upgrade")?;
        for k in ["sec-websocket-key", "sec-websocket-version", "sec-websocket-protocol", "sec-websocket-extensions"] {
            if let Some(v) = req.headers().get(k)? {
                headers.set(k, &v)?;
            }
        }
    }
    headers.set("authorization", authorization)?;
    if blob_put {
        // the length it declared, which the router holds it to
        let length = req.headers().get("content-length")?.ok_or_else(|| CellError::invalid("a blob upload declares its content-length"))?;
        headers.set("content-length", &length)?;
    } else if !body.is_empty() {
        // a body made from bytes names no length
        headers.set("content-length", &body.len().to_string())?;
    }
    let mut init = RequestInit::new();
    init.with_method(method).with_headers(headers);
    if blob_put {
        init.with_body(req.inner().body().map(JsValue::from));
    } else if !body.is_empty() {
        init.with_body(Some(js_sys::Uint8Array::from(body.as_slice()).into()));
    }
    let out = Request::new_with_init(&target, &init)?;
    let mut answered = crate::route(out, env, ctx).await?;
    // a read of its move's stage that was its import's word, a minute apart
    // at most (the platform's own route says so; no app's can): its
    // computer held while it runs (`Event::Worked`), so a copy left running
    // after its agent's turn ended isn't cut by a sleep (FIN-868;
    // docs/migrations.md). Each said in a line: a stalled move's computer
    // shows whether it was held. A hold that fails costs the read nothing:
    // the import's next word holds it.
    if let Some(computer) = computer.as_deref().filter(|_| path.starts_with("/api/migrations/stages/")).filter(|_| answered.headers().has(crate::migrations::HEARD).unwrap_or(false)) {
        match tell(env, computer, &calls::Worked {}).await {
            Ok(_) => console_log!("{}", json!({ "computer": computer, "import": "held" })),
            Err(e) => console_error!("{}", json!({ "computer": computer, "import": "hold failed", "error": e.code })),
        }
    }
    // a computer's guest, which reaches code.storage on a local fleet through it
    if let Some(api) = fragment_core::codestorage::guest_api(&cfg.codestorage().api).filter(|_| computer.is_some() && storage_token && answered.status_code() == 200) {
        let mut token: fragment_proto::StorageToken = answered.read_json().await?;
        token.api = api;
        return json_response(&token);
    }
    Ok(answered)
}

/// The guest's call to code.storage on a local fleet, whose code.storage
/// is at a loopback address the guest's container cannot reach (the
/// machine's, not the container's): at `GUEST_HOST`, which a storage token
/// minted through its egress names (`egress_api`), sent on as it came, its
/// token with it, to `CODESTORAGE_API_URL`. On a deployment the guest
/// reaches code.storage itself, and this is 404.
async fn egress_codestorage(mut req: Request, env: &Env) -> CellResult<Response> {
    let cfg = Config::from_env(env);
    if fragment_core::codestorage::guest_api(&cfg.codestorage().api).is_none() {
        return Err(CellError::new(ErrorCode::NotFound, "code.storage is reached directly here"));
    }
    let url = req.url()?;
    let query = url.query().map(|q| format!("?{q}")).unwrap_or_default();
    let target = format!("{}{}{query}", cfg.codestorage().api, url.path());
    let method = req.method();
    let body = match method {
        Method::Get | Method::Head => vec![],
        _ => crate::read_body(&mut req, EGRESS_BODY_MAX_BYTES).await?,
    };
    let headers = Headers::new();
    for k in ["authorization", "content-type", "accept"] {
        if let Some(v) = req.headers().get(k)? {
            headers.set(k, &v)?;
        }
    }
    if !body.is_empty() {
        headers.set("content-length", &body.len().to_string())?;
    }
    let mut init = RequestInit::new();
    init.with_method(method).with_headers(headers);
    if !body.is_empty() {
        init.with_body(Some(js_sys::Uint8Array::from(body.as_slice()).into()));
    }
    // code.storage's answer, passed to the guest as it came but the mark
    Ok(crate::error::foreign(Fetch::Request(Request::new_with_init(&target, &init)?).send().await?)?)
}

/// The guest's model call (docs/computers.md, Models): `POST
/// /v1/chat/completions`, OpenAI's shape, with `model` one of the route's
/// names or a model's id, `POST /v1/audio/transcriptions`, OpenAI's
/// multipart shape, with `model` `whisper`, `POST /v1/decide`, a typed
/// decision on the Clef family, or `POST /v1/embeddings`, OpenAI's shape,
/// on the embeddings slot; each names its agent
/// (`models::agent_named`: the `x-fragment-agent` header, or the key
/// `agent:<name>` from a client that sends no header of its own). It is the
/// platform's model route as that agent (`models::route`,
/// `models::transcription_route`, `models::decide_route`, signed as
/// egress_api signs, only for an agent that runs on this computer), which
/// bounds it, meters it to the agent's owner, and refuses at zero credit.
/// The guest's auth headers, its key among them, go nowhere: only the
/// agent's name, its tier (`x-fragment-tier`, when it says one), the
/// content type and `accept` are sent on. `GET /v1/models` is answered
/// here, naming no agent (Hermes' `/model` asks it with no key and no
/// header of ours): the ids every agent here may name
/// (`Models::listed`), unmetered. Any other path is 404, unmetered.
pub(crate) async fn egress_model(mut req: Request, env: &Env, ctx: &Context, host: &str) -> CellResult<Response> {
    let (route, max) = match (req.method(), req.path().as_str()) {
        (Method::Post, "/v1/chat/completions") => ("/api/models/v1/chat/completions", crate::models::MODEL_BODY_MAX_BYTES),
        (Method::Post, "/v1/audio/transcriptions") => ("/api/models/v1/audio/transcriptions", fragment_core::transcribe::BODY_MAX_BYTES),
        (Method::Post, "/v1/decide") => ("/api/models/v1/decide", crate::models::MODEL_BODY_MAX_BYTES),
        (Method::Post, "/v1/embeddings") => ("/api/models/v1/embeddings", fragment_core::embed::BODY_MAX_BYTES),
        (Method::Get, "/v1/models") => return json_response(&Config::from_env(env).models.listed()),
        _ => return Err(CellError::new(ErrorCode::NotFound, "the model intercept answers GET /v1/models, POST /v1/chat/completions, /v1/audio/transcriptions, /v1/decide and /v1/embeddings")),
    };
    let named = fragment_core::models::agent_named(req.headers().get(AGENT_HEADER)?.as_deref(), req.headers().get("authorization")?.as_deref());
    let agent = named.map_err(|why| CellError::new(ErrorCode::Unauthenticated, why.message()))?;
    let headers = Headers::new();
    headers.set(AGENT_HEADER, &agent)?;
    for k in ["content-type", "accept", fragment_core::models::TIER_HEADER] {
        if let Some(v) = req.headers().get(k)? {
            headers.set(k, &v)?;
        }
    }
    // its query goes on: `fragment`, the place the call is spent in (its cap)
    let query = req.url()?.query().map(|q| format!("?{q}")).unwrap_or_default();
    let body = crate::read_body(&mut req, max).await?;
    let mut init = RequestInit::new();
    init.with_method(Method::Post).with_headers(headers).with_body(Some(js_sys::Uint8Array::from(body.as_slice()).into()));
    let api = Request::new_with_init(&format!("http://api.fragment.internal{route}{query}"), &init)?;
    as_agent(api, env, ctx, host, true).await
}

/// Whether `p` is its agent's person's Vault's: a key's placeholder whose
/// name no catalog key has (a Vault's secret is a key, and may share a
/// connection's name: `Catalog::named`).
fn vault_s(cfg: &Config, p: &Placeholder) -> bool {
    !p.connection && cfg.providers.named(&p.provider, false).is_none()
}

/// Headers a hop answers for itself, never sent on.
const HOP_HEADERS: [&str; 9] = ["connection", "keep-alive", "proxy-authorization", "proxy-connection", "te", "trailer", "transfer-encoding", "upgrade", "host"];

/// A guest's request to a provider's host (decisions 22 and 37; Paul,
/// 2026-10-04): each placeholder it carries, in a header, the query or
/// basic auth (`swap::Plan`), is swapped for its credential when the
/// request goes to one of its provider's own hosts, in a place its catalog
/// row names, for the agent its tag names, and never an operator key on a
/// call its row denies (`catalog::Deny`), and the request goes on over
/// HTTPS. A request with no placeholder goes on as it is (decision 43).
/// A body is sent as it came. The platform's own headers (`x-fragment-…`)
/// go to no provider. An operator key's call goes through the pipe
/// (crate::pipe): gated beside it, as the agent's model calls are (a
/// person out of credit is refused, once this isolate has heard so), its
/// answer passed through the pipe's one pass (nothing it put on the
/// request comes back), and each operator key's call charged to the owner
/// what its vendor's answer said it used (`Provider::charged`), once the
/// answer is read. Every call the
/// provider answered is counted as the agent's in its owner's ledger
/// (`uses::Used`; a shared key's charge in its hour here too,
/// `computer/used`), in `wait_until`, never in the answer's way: a count
/// lost is no call slowed (Paul, 2026-11-18).
async fn egress_swap(mut req: Request, env: &Env, ctx: &Context, computer: &str, diagnose: Option<i64>) -> CellResult<Response> {
    let cfg = Config::from_env(env);
    let url = req.url()?;
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    let headers_in: Vec<(String, String)> = req.headers().entries().filter(|(name, _)| !HOP_HEADERS.contains(&name.as_str()) && !name.starts_with("x-fragment-")).collect();
    let refused = |e: swap::SwapError| CellError::new(e.code(), e.to_string());
    let found = swap::found(&headers_in, url.query(), url.path()).map_err(refused)?;
    // a key's name no catalog key has is its agent's person's Vault's (FIN-466):
    // its row is known once the Vault answers, and the request is planned then
    let vaulted = found.iter().any(|p| vault_s(cfg, p));
    let method = req.method();
    if !vaulted {
        Plan::of(method.as_ref(), &headers_in, url.query(), url.path(), &cfg.providers, &host).map_err(refused)?;
    }
    let body = match method {
        Method::Get | Method::Head => vec![],
        _ => crate::read_body(&mut req, EGRESS_BODY_MAX_BYTES).await?,
    };
    let query = url.query().map(|q| format!("?{q}")).unwrap_or_default();
    // each placeholder's secret, by its provider and tag
    let mut answered: Vec<(Placeholder, String)> = vec![];
    let mut vault_rows = vec![];
    // what a Vault filled (never a signature), by name: named so in the
    // answer, after the operator's keys (`pipe::answer`)
    let mut filled: Vec<(String, String)> = vec![];
    // a Vault's secret that goes as a half of basic auth, if one does
    let mut basic: Option<String> = None;
    let mut signed = false;
    // whose ledger a key's call goes on, and as which agent
    let mut payer: Option<(String, String, String)> = None;
    // how long the computer waited on the agent's fragment for what it may
    // use, and on its person's Vault for their own keys, from one start
    let (mut grants_ms, mut own_ms) = (None, None);
    if !found.is_empty() {
        let placeholders = found.iter().map(|p| calls::Asked { provider: p.provider.clone(), tag: p.tag.clone(), connection: p.connection }).collect();
        let answer = call(env, computer, &calls::Credentials { host: host.to_string(), placeholders }).await?;
        (grants_ms, own_ms) = (answer.grants_ms, answer.own_ms);
        for s in answer.secrets {
            // its kind: a connection's and a Vault secret's may share a name and a tag
            let p = Placeholder { connection: s.connection, provider: s.provider, tag: s.tag };
            answered.push((p, s.secret));
        }
        let calls::Found { agent, owner, identity, accounts, org, .. } = answer;
        // a Vault's secrets, asked of the agent's person's Vault, and of
        // their org's beside it (FIN-1299): each bound to this agent or its
        // person, toward this host, their own first (`vault::pick`); a
        // signature over the request as it goes, over https
        let vaulted: Vec<&Placeholder> = found.iter().filter(|p| vault_s(cfg, p)).collect();
        // `accounts`: `permit::may_use`'s, asked by the computer as it swapped
        if !vaulted.is_empty() && !accounts {
            let unasked = format!("{agent}: {}", permit::NotUsable::Unlent(Lent::Accounts).message());
            return Err(crate::owner_ask::refused(env, &agent, None, (&owner, true), crate::owner_ask::lend_card(permit::Ask::Lend(Lent::Accounts)), &unasked).await);
        }
        if !vaulted.is_empty() {
            let ask = crate::vault::FillAsk {
                agent: agent.clone(),
                life: identity.clone(),
                person: owner.clone(),
                host: host.clone(),
                names: vaulted.iter().map(|p| p.provider.clone()).collect(),
                method: method.as_ref().to_string(),
                url: format!("https://{host}{}{query}", url.path()),
                body_sha256: (!body.is_empty()).then(|| hex::encode(Sha256::digest(&body))),
            };
            let of_org = async {
                match &org {
                    Some(org) => Some(crate::vault::fill(env, &fragment_core::vault::org_vault(org), &ask).await),
                    None => None,
                }
            };
            let (mine, of_org) = futures_util::future::join(crate::vault::fill(env, &owner, &ask), of_org).await;
            let mut of_org = of_org.map(|o| o.map(Vec::into_iter));
            for (p, mine) in vaulted.iter().zip(mine?) {
                let theirs = match &mut of_org {
                    None => None,
                    Some(Ok(org)) => org.next(),
                    // an org's Vault that did not answer fails a secret their own grants not
                    Some(Err(e)) if matches!(mine, fragment_core::vault::Fill::Refused { granted: false, .. }) => return Err(CellError::new(e.code, e.message.clone())),
                    Some(Err(_)) => None,
                };
                let crate::vault::Filled(secret, place, is_signed) = fragment_core::vault::pick(mine, theirs)?;
                let (placing, _) = fragment_core::vault::placing(&place).map_err(|e| CellError::host(format!("a Vault secret's place: {e}")))?;
                let placement = placing.placement();
                if matches!(placement, fragment_core::catalog::Placement::Basic { .. }) {
                    basic = Some(p.provider.clone());
                }
                match is_signed {
                    true => signed = true,
                    false => filled.push((p.provider.clone(), secret.clone())),
                }
                answered.push(((*p).clone(), secret));
                // the Vault checked this host is one of its own
                vault_rows.push(fragment_core::vault::row(&p.provider, vec![host.clone()], placement));
            }
        }
        payer = Some((agent, owner, identity));
    }
    let swapped = Swapped {
        method,
        host,
        path: url.path().to_string(),
        query: url.query().map(str::to_string),
        headers_in,
        body,
        answered,
        vault_rows,
        filled,
        basic,
        signed,
        payer,
        computer: Some(computer.to_string()),
        waited: (grants_ms, own_ms),
    };
    send_swapped(swapped, cfg, env, ctx, diagnose).await
}

/// `PlatformEgress`'s `vendor` route: the platform's own agent's call to
/// an operator key's host (a tool a skill declares, FiniteAgent's), as a
/// computer's guest's swap is (`egress_swap`), but holding no placeholder:
/// the platform places the key of the one catalog row that takes the host
/// (`swap::platform_call`), so a row's deny and charges read it as a
/// guest's. What the agent may use is its fragment's to grant, asked for
/// the platform at each call (`computer/grants`), and someone else's open
/// ask spends its owner's credit only as lent. It is charged to its owner
/// through the one pipe (`send_swapped`). Only a computer counts a key's
/// calls an hour, so a row that has them is refused here.
pub(crate) async fn egress_vendor(mut req: Request, env: &Env, ctx: &Context) -> CellResult<Response> {
    let cfg = Config::from_env(env);
    let url = req.url()?;
    if url.scheme() != "https" {
        return Err(CellError::invalid("a vendor is called over https"));
    }
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    let agent = crate::finite_agent::calling_agent(&req)?;
    let (row, placeholder, placed) = swap::platform_call(&cfg.providers, &host).map_err(|e| CellError::new(ErrorCode::Forbidden, e))?;
    if row.calls_an_hour.is_some() {
        return Err(CellError::new(ErrorCode::Forbidden, format!("{}'s calls are counted an hour on a computer: a platform agent doesn't call it", row.name)));
    }
    // what it asks in, and the key's place: nothing else it sent goes on
    let mut headers_in: Vec<(String, String)> = req.headers().entries().filter(|(name, _)| name == "content-type" || name == "accept").collect();
    headers_in.push(placed);
    let method = req.method();
    let body = match method {
        Method::Get | Method::Head => vec![],
        _ => crate::read_body(&mut req, EGRESS_BODY_MAX_BYTES).await?,
    };
    let (identity, owner) = crate::finite_agent::whose(env, &agent).await?;
    let asked_at = js::now_ms();
    let ask = json!({ "computer": fragment_core::host::PLATFORM, "identity": identity });
    let grants: fragment_core::grants::Grants = crate::routed::ask_object(env, "FRAGMENT", &agent, "computer/grants", &ask).await?;
    if !grants.valid() {
        return Err(CellError::host(format!("{agent} answered grants no agent may hold")));
    }
    let grants_ms = Some(js::now_ms() - asked_at);
    // its owner's credit, on someone else's ask only as its place lends it
    // (else asked of them on a card), and never narrowed away: `permit::may_use`
    let hand = permit::Hand::Agent(permit::Agent { lend: grants.lend, takes: Lent::Spend, narrowed: !grants.may_use(&row.name) });
    match permit::may_use(hand, permit::What::Lent) {
        Ok(()) => {}
        Err(why @ permit::NotUsable::Unlent(lent)) => {
            let unasked = format!("{agent}: {}", why.message());
            return Err(crate::owner_ask::refused(env, &agent, None, (&owner, true), crate::owner_ask::lend_card(permit::Ask::Lend(lent)), &unasked).await);
        }
        Err(why) => return Err(CellError::new(ErrorCode::Forbidden, format!("{agent} may not use {}: {}", row.name, why.message()))),
    }
    let key = crate::keys::operator_key(env, &row.name).await?;
    if key.is_empty() || !key.bytes().all(|b| (0x21..=0x7e).contains(&b)) {
        return Err(CellError::new(ErrorCode::UpstreamFailed, format!("{}'s credential is not a printable token", row.name)));
    }
    let swapped = Swapped {
        method,
        host,
        path: url.path().to_string(),
        query: url.query().map(str::to_string),
        headers_in,
        body,
        answered: vec![(placeholder, key)],
        vault_rows: vec![],
        filled: vec![],
        basic: None,
        signed: false,
        payer: Some((agent, owner, identity)),
        computer: None,
        waited: (grants_ms, None),
    };
    send_swapped(swapped, cfg, env, ctx, None).await
}

/// Who pays for an operator key's call (fragment_core::ledger::payer): the
/// agent's owner, in no fragment.
fn key_bill(owner: &str, identity: &str) -> paying::Bill {
    paying::payer(&Cause::Call { by: Spender::Agent { id: identity, owner, other: None }, within: None })
}

/// A swap, planned from its request's parts as they came: the credentials
/// resolved for its placeholders (`answered`, a Vault's `vault_rows` and
/// what it `filled`), whose ledger its keys' calls go on (`payer`: agent
/// fragment, owner, identity), and where it came from (`computer`: the
/// computer whose guest sent it; none, the platform's own agent,
/// `egress_vendor`).
struct Swapped {
    method: Method,
    host: String,
    path: String,
    query: Option<String>,
    headers_in: Vec<(String, String)>,
    body: Vec<u8>,
    answered: Vec<(Placeholder, String)>,
    vault_rows: Vec<catalog::Provider>,
    filled: Vec<(String, String)>,
    /// A Vault's secret that goes as a half of basic auth, if one does.
    basic: Option<String>,
    signed: bool,
    payer: Option<(String, String, String)>,
    computer: Option<String>,
    /// How long it waited on the agent's fragment's grants, and on its
    /// person's Vault, from one start.
    waited: (Option<i64>, Option<i64>),
}

/// `swapped`, sent: each credential in its place (`Plan::apply`), gated
/// on its payer's standing, its answer's echoes of what it carried hidden,
/// and each operator key's call charged to its payer and counted as its
/// agent's, after the answer (`egress_swap`'s account). One pipe for a
/// computer's guest and the platform's own agent.
async fn send_swapped(swapped: Swapped, cfg: &'static Config, env: &Env, ctx: &Context, diagnose: Option<i64>) -> CellResult<Response> {
    let Swapped { method, host, path, query: query_in, headers_in, body, answered, vault_rows, mut filled, basic, signed, payer, computer, waited: (grants_ms, own_ms) } = swapped;
    let query = query_in.as_ref().map(|q| format!("?{q}")).unwrap_or_default();
    let refused = |e: swap::SwapError| CellError::new(e.code(), e.to_string());
    let catalog = cfg.providers.with(vault_rows);
    let plan = Plan::of(method.as_ref(), &headers_in, query_in.as_deref(), &path, &catalog, &host).map_err(refused)?;
    if signed && plan.wanted.len() > 1 {
        return Err(CellError::invalid("a request a Vault signs carries no other placeholder: its signature covers the request as it is sent"));
    }
    let secrets = swap::resolved(&plan.wanted, &answered);
    if secrets.len() != plan.wanted.len() {
        return Err(CellError::host("the computer resolved fewer credentials than were asked for"));
    }
    let out_parts = plan.apply(&headers_in, query_in.as_deref(), &catalog, &secrets);
    // a Vault's half of basic auth goes as the header's base64, which a
    // short password's own spellings would not name: named whole too
    if let Some(name) = &basic {
        let header = out_parts.headers.iter().find(|(h, _)| h == "authorization").and_then(|(_, v)| v.strip_prefix("Basic "));
        filled.extend(header.map(|b| (name.clone(), b.to_string())));
    }
    // each operator key, the platform's own at its vendor, named so too:
    // a vendor that echoes what it was sent never shows the guest the key
    let operator = plan.operator_keys(&cfg.providers, &secrets, &out_parts);
    let headers = Headers::new();
    for (name, value) in &out_parts.headers {
        headers.set(name, value)?;
    }
    if !body.is_empty() {
        headers.set("content-length", &body.len().to_string())?;
    }
    // a signed request goes with the query its signature covers, byte for
    // byte (it carries no other placeholder, so nothing in it was swapped)
    let query = match signed {
        true => query,
        false => out_parts.query.map(|q| format!("?{q}")).unwrap_or_default(),
    };
    let target = match &cfg.swap_upstream {
        Some(upstream) => {
            headers.set("x-fragment-upstream-host", &host)?;
            format!("{upstream}{path}{query}")
        }
        None => format!("https://{host}{path}{query}"),
    };
    let mut init = RequestInit::new();
    // a redirect is the guest's to follow: followed here, it would carry
    // the swapped credential to wherever it points
    init.with_method(method.clone()).with_headers(headers).with_redirect(RequestRedirect::Manual);
    if !body.is_empty() {
        init.with_body(Some(js_sys::Uint8Array::from(body.as_slice()).into()));
    }
    let out = Request::new_with_init(&target, &init)?;
    // the operator's keys among them, and the gate asked for them last
    let keys: Vec<&Placeholder> = plan.wanted.iter().filter(|p| cfg.providers.named(&p.provider, p.connection).is_some_and(|row| row.kind == Kind::Operator)).collect();
    if let (Some((_, owner, identity)), Some(first)) = (&payer, keys.first()) {
        crate::pipe::gate(env, &key_bill(owner, identity), ctx).await.map_err(|e| CellError::new(e.code, format!("{}'s call is not made: {}", first.provider, e.message)))?;
    }
    // a key whose row has calls an hour counts this call as it goes, beside
    // it (`Computer::called`): no wait added, the vendor's being the longer
    let mut limited: Vec<String> = keys.iter().filter_map(|p| cfg.providers.named(&p.provider, p.connection)).filter(|row| row.calls_an_hour.is_some()).map(|row| row.name.clone()).collect();
    limited.sort_unstable();
    limited.dedup();
    let out = Fetch::Request(out);
    let fetch = out.send();
    let sent = match (limited.is_empty(), &computer) {
        // the platform's own agent calls no key its row counts an hour
        // (`egress_vendor` refuses one)
        (true, _) | (false, None) => fetch.await,
        (false, Some(computer)) => {
            let called = calls::Called { providers: limited };
            let (sent, counted) = futures_util::future::join(fetch, tell(env, computer, &called)).await;
            if let Err(e) = counted {
                // which providers only while it is diagnosed: what its agents called
                crate::diagnose::failed(diagnose, js::now_ms(), json!({ "event": "pipe.uncounted", "computer": computer, "error": e.code }), json!({ "providers": called.providers }));
            }
            sent
        }
    };
    let sent = sent.map_err(|e| CellError::new(ErrorCode::UpstreamFailed, format!("{host} did not answer: {e}")));
    let status = sent.as_ref().ok().map(Response::status_code);
    // one line per swap (lesson 14), never a tag or a value: what it
    // reached and with which credentials is what its agent did, only while
    // its owner lets Finite diagnose it, its computer named always only
    // when it failed (its health: FIN-1108)
    if !plan.is_empty() {
        let names: Vec<String> = plan.wanted.iter().map(Placeholder::named).collect();
        let failed = !status.is_some_and(|s| s < 400);
        let health = failed.then(|| json!({ "egress": "swap", "computer": computer, "method": method.as_ref(), "status": status }));
        crate::diagnose::line(diagnose, js::now_ms(), health.unwrap_or(Value::Null), json!({ "egress": "swap", "computer": computer, "host": host, "method": method.as_ref(), "credentials": names, "status": status, "grantsMs": grants_ms, "ownMs": own_ms }));
    }
    // what each key's charges read (FIN-616): a header as its vendor sent
    // it, and a JSON pointer in the answer's one pass (`pipe::answer`)
    let rows: Vec<&'static catalog::Provider> = keys.iter().filter_map(|p| cfg.providers.named(&p.provider, p.connection)).collect();
    // a path no charge can read plainly (a row with no charges or deny
    // takes one) is for no charge, and its row's own price a call
    let (methods, segments) = swap::call_of(method.as_ref(), &headers_in, &path).unwrap_or_else(|| (vec![method.as_ref()], vec![]));
    let for_call = |c: &&catalog::Charge| c.calls.iter().any(|d| methods.iter().any(|m| d.matches(m, &segments)));
    let mut pointers: Vec<String> = vec![];
    // only the charges for this call: a header's charge waits on no body
    for json in rows.iter().flat_map(|row| &row.charges).filter(for_call).filter_map(|c| c.json.clone()) {
        if !pointers.contains(&json) {
            pointers.push(json);
        }
    }
    // the answer's header names, never their values: an uncharged call's
    // line says where its vendor may name a number no charge reads
    let answer_headers: Vec<String> = sent.as_ref().map(|r| r.headers().keys().collect()).unwrap_or_default();
    let headers_said: Vec<(String, Option<u64>)> = match &sent {
        Ok(resp) => rows.iter().flat_map(|row| &row.charges).filter_map(|c| c.header.clone()).map(|h| (h.clone(), resp.headers().get(&h).ok().flatten().and_then(|v| fragment_core::price::number(&v)))).collect(),
        Err(_) => vec![],
    };
    // an answer the pass could not read is still charged what its headers
    // or a row's price say
    let unread = || -> crate::pipe::Said { Box::pin(futures_util::future::ready(vec![None; pointers.len()])) };
    let (answer, said): (CellResult<Response>, crate::pipe::Said) = match sent {
        Ok(resp) if !(operator.is_empty() && filled.is_empty()) => match crate::pipe::answer(resp, &[operator, filled], &pointers).await {
            Ok((resp, said)) => (Ok(resp), said),
            Err(e) => (Err(e), unread()),
        },
        sent => (sent, unread()),
    };
    // after the answer, never in its way: each key's call charged what its
    // vendor said it used (`Provider::charged`), once the answer is read
    if let (Some((agent, owner, identity)), Some(answered)) = (payer, status.filter(|s| *s < 500)) {
        let call: (Vec<String>, Vec<Vec<u8>>) = (methods.into_iter().map(str::to_string).collect(), segments);
        // each call the provider answered is the agent's (decision 37), a key's at its charge
        // a Vault's secret is no catalog row to count (its own uses are Later: FIN-466)
        let named: Vec<Placeholder> = plan.wanted.iter().filter(|p| cfg.providers.named(&p.provider, p.connection).is_some()).cloned().collect();
        let keys: Vec<Placeholder> = keys.into_iter().cloned().collect();
        let (env, method) = (env.clone(), method.as_ref().to_string());
        ctx.wait_until(async move {
            let numbers = said.await;
            let said = |c: &catalog::Charge| match (&c.header, &c.json) {
                (Some(h), _) => headers_said.iter().find(|(n, _)| n == h).and_then(|(_, v)| *v),
                (_, Some(p)) => pointers.iter().position(|q| q == p).and_then(|i| numbers[i]),
                (None, None) => None,
            };
            let charged = |p: &Placeholder| {
                let (row, (methods, segments)) = (cfg.providers.named(&p.provider, p.connection)?, &call);
                row.charged(&methods.iter().map(String::as_str).collect::<Vec<_>>(), segments, answered, said)
            };
            let used: Vec<(Placeholder, Option<Usage>)> = keys.into_iter().map(|p| (p.clone(), charged(&p))).collect();
            for (p, _) in used.iter().filter(|(_, usage)| usage.is_none()) {
                // none of its charges priced it: charged nothing, said so
                // where it went, and its answer's header names, only while its
                // owner lets Finite diagnose it (FIN-1108)
                crate::diagnose::line(diagnose, js::now_ms(), json!({ "event": "pipe.uncharged", "provider": p.provider, "method": method, "status": answered }), json!({ "computer": computer, "host": host, "headers": answer_headers }));
            }
            let at = js::now_ms();
            let uses: Vec<uses::Use> = named
                .iter()
                .map(|p| {
                    let usage = used.iter().find(|(k, _)| k == p).and_then(|(_, u)| u.as_ref());
                    let micros = usage.map_or(0, |u| cfg.book.price(u).map_or(0, |priced| priced.charge));
                    uses::Use { provider: p.provider.clone(), micros }
                })
                .collect();
            let bill = |usage| (crate::pipe::Bill::of(key_bill(&owner, &identity), format!("key:{}:{}", computer.as_deref().unwrap_or("platform"), js::random_hex::<12>()), computer.clone()), Some(usage));
            crate::pipe::settle(&env, used.into_iter().filter_map(|(_, usage)| usage.map(bill)).collect()).await;
            if uses.is_empty() {
                return;
            }
            // counted in its owner's ledger, where a spend past a rate is
            // told as a notice (`uses::count`)
            let counted = Used { agent, at_ms: at, uses };
            if let Err(e) = crate::ledger::ask(&env, &owner, &counted).await {
                console_error!("{}", json!({ "egress": "swap", "computer": computer, "used": "failed", "error": e.code }));
            }
        });
    }
    answer
}

/// The fragment a guest's `/f/<fragment>/…` or `/api/f/<fragment>/…` path names.
fn target_fragment(path: &str) -> Option<String> {
    let rest = path.strip_prefix("/f/").or_else(|| path.strip_prefix("/api/f/"))?;
    let name = rest.split('/').next()?;
    fragment_proto::valid_fragment_name(name).then(|| name.to_string())
}
