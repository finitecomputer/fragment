//! The platform host (docs/cloudflare-v1.md, decision 15: "The platform
//! has one runtime of its own, as it has one model route. Images bring the
//! others."). An agent whose host is the platform (`fragment_core::host`)
//! runs in its **runtime object**: a `FiniteAgent` Durable Object of its
//! own for each agent life, named by its identity, called only by its
//! agent fragment (runs_on.rs), as a search index is called only by its
//! fragment. Its code is a Wasm module of its own in the cell's Worker
//! (`--features finite_agent`; lib.rs, "One Worker, several Wasm
//! modules"), so an isolate that hosts no agent never loads it. Here are
//! its calls, the egress its requests go through, and the operators' route
//! that puts an agent on it.
//!
//! - **A record for its agent** (`Wake`, from its agent fragment, which a
//!   wake subscription's record reaches: deliveries.rs) is written as a
//!   turn keyed by its cause, so a record delivered twice is one turn. It
//!   is answered at once and run from the object's own alarm, never inside
//!   another object's request.
//! - **Its requests** go through the cell's egress in-process
//!   (`PlatformEgress`, entry.mjs's `FiniteAgent`), as a computer's
//!   guest's do: signed by its agent fragment, which signs for the
//!   platform only while that is its host. Its model calls go through the
//!   agent's model route, metered there.
//! - **What it keeps** is derived: its turns and a memory index over what
//!   its agent has read. Its agent's leaving (unassigned, deleted, or its
//!   person wiped) deletes all of it (`Forget`).
//! - **Who puts an agent on it**: an operator, of their own agent, while
//!   the deployment's switch is on (`FRAGMENT_PLATFORM_AGENTS`), by
//!   `PUT /api/platform/agents/{fragment}`; `DELETE` takes it off, and
//!   `GET` says whether it is there (the shell lists their agents so).

use fragment_core::host;
use fragment_proto::{valid_fragment_name, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::json;
#[cfg(feature = "cell")]
use worker::wasm_bindgen::prelude::wasm_bindgen;
use worker::*;

use crate::config::Config;
use crate::error::{CellError, CellResult};
use crate::routed::{Call, Signed};

#[cfg(feature = "finite_agent")]
mod object;
#[cfg(feature = "finite_agent")]
pub use object::FiniteAgentCell;

/// The channel a platform-hosted agent follows in a place, and answers in.
pub(crate) const CHAT: &str = "chat";

/// Record `seq` of `channel` in `fragment`, said at `at` (ms; none known,
/// 0), for agent `identity` (the object's own), whose agent fragment is
/// `agent`, whose owner is `owner` and whose name (its face's title, else
/// none) is `name`: a turn to run, unless it is one already. A wake past the
/// turns that may wait is `rate_limited`, for its outbox to try again.
#[derive(Serialize, Deserialize)]
pub(crate) struct Wake {
    pub agent: String,
    pub identity: String,
    pub owner: String,
    pub name: String,
    pub fragment: String,
    pub channel: String,
    pub seq: i64,
    pub at: i64,
}

impl Call for Wake {
    const PATH: &'static str = "/finite/wake";
    type Answer = Heard;
}

/// A wake's answer: the bytes the object keeps (its SQLite), which its agent
/// fragment counts with its own storage (meter.rs `sample_storage`).
#[derive(Serialize, Deserialize)]
pub(crate) struct Heard {
    pub bytes: u64,
}

/// Its agent left the platform, or ended: all it kept goes.
#[derive(Serialize, Deserialize)]
pub(crate) struct Forget {}

impl Call for Forget {
    const PATH: &'static str = "/finite/forget";
    type Answer = bool;
}

/// A runtime object's calls are its `/finite/…` routes.
const fn finite_call<C: Call>() {
    const { assert!(crate::routed::routed_under(C::PATH, "/finite/"), "a FiniteAgent's calls are its /finite/… routes") };
}

/// Asks the runtime object of agent `identity` `call`.
pub(crate) fn call<'a, C: Call>(env: &'a Env, identity: &'a str, call: &C) -> impl std::future::Future<Output = CellResult<C::Answer>> + 'a
where
    C::Answer: serde::de::DeserializeOwned + 'a,
{
    finite_call::<C>();
    crate::routed::call(env, "FINITE_AGENT", identity, call)
}

/// `call`, its answer unread.
pub(crate) fn tell<'a, C: Call>(env: &'a Env, identity: &'a str, call: &C) -> impl std::future::Future<Output = CellResult<()>> + 'a {
    use futures_util::FutureExt;
    finite_call::<C>();
    crate::routed::call_bytes(env, "FINITE_AGENT", identity, call).map(|answered| answered.map(drop))
}

/// A runtime object's request as its agent (entry.mjs's `FiniteAgent`):
/// `api`, the platform's API or a fragment's routes, and `model`, the model
/// route, each as a computer's guest's is (computer/egress.rs `as_agent`),
/// from the platform; `vendor`, an operator key's host, its key placed by
/// the platform (`egress_vendor`); and `tools`, what its owner's skills
/// declare (`declared_tools`). A class with a static method, as
/// `ComputerEgress` is.
// exported by the cell's build alone (lib.rs, "One Worker, several Wasm modules")
#[cfg_attr(feature = "cell", wasm_bindgen(wasm_bindgen = worker::wasm_bindgen))]
pub struct PlatformEgress;

#[cfg_attr(feature = "cell", wasm_bindgen)]
impl PlatformEgress {
    pub async fn handle(request: worker_sys::web_sys::Request, env: Env, ctx: worker_sys::Context, route: String) -> worker_sys::web_sys::Response {
        let (req, ctx) = (Request::from(request), Context::new(ctx));
        let answered = match route.as_str() {
            "api" => crate::computer::egress::as_agent(req, &env, &ctx, host::PLATFORM, false).await,
            "model" => crate::computer::egress::egress_model(req, &env, &ctx, host::PLATFORM).await,
            "vendor" => crate::computer::egress::egress_vendor(req, &env, &ctx).await,
            "tools" => declared_tools(&req, &env).await,
            "messages" => personal_messages(req, &env).await,
            r => Err(CellError::new(ErrorCode::NotFound, format!("no egress route {r}"))),
        };
        // a refusal keeps its words for the runtime that asked, as a
        // computer's guest's does
        let resp = answered.or_else(|e| e.unmarked_response().map_err(CellError::from)).unwrap_or_else(|_| Response::error("egress failed", 500).expect("a plain response"));
        resp.into()
    }
}

/// The agent fragment a runtime object's request names (`x-fragment-agent`).
pub(crate) fn calling_agent(req: &Request) -> CellResult<String> {
    req.headers().get(crate::computer::AGENT_HEADER)?.filter(|a| valid_fragment_name(a)).ok_or_else(|| CellError::invalid("name the agent that calls (x-fragment-agent)"))
}

/// Whose `agent` is, in its fragment's word while the platform is its
/// host: its identity, and its owner (as their ledger and list are named).
pub(crate) async fn whose(env: &Env, agent: &str) -> CellResult<(String, String)> {
    let who = crate::fragment::ask(env, agent, "computer/identity", &json!({ "host": host::PLATFORM })).await?;
    match (who["identity"].as_str(), who["owner"].as_str()) {
        (Some(identity), Some(owner)) => Ok((identity.to_string(), fragment_core::npub::display(owner))),
        _ => Err(CellError::host(format!("{agent} named no identity and owner"))),
    }
}

/// Runtime-only egress, never an agent's delegated HTTP search. The host
/// supplies the chat and the cause. The agent fragment names the owner and
/// the chat verifies that person's own post and its current readers.
async fn personal_messages(mut req: Request, env: &Env) -> CellResult<Response> {
    let agent = calling_agent(&req)?;
    let (identity, owner) = whose(env, &agent).await?;
    let body: serde_json::Value = req.json().await?;
    let chat = body["chat"].as_str().filter(|s| valid_fragment_name(s)).ok_or_else(|| CellError::invalid("missing chat"))?;
    let q = body["q"].as_str().ok_or_else(|| CellError::invalid("missing query"))?;
    if body["identity"] != identity {
        return Err(CellError::new(ErrorCode::Forbidden, "the agent changed"));
    }
    let cause = json!({"identity":identity, "owner":owner, "seq":body["seq"], "at":body["at"]});
    let post = crate::fragment::ask(env, chat, "computer/private-chat", &cause).await?;
    let seq = body["seq"].as_i64().ok_or_else(|| CellError::invalid("missing sequence"))?;
    let search = crate::principal::calls::PrivateMessages { q: q.to_string(), chat: chat.to_string(), seq,
        context: body["context"] == true, subject: post["subject"].as_str().map(str::to_string) };
    let quotes = crate::principal::ask(env, &owner, &search).await?;
    crate::json_answer(&quotes)
}

/// `tools`: what its agent's owner's skills declare
/// (fragment_core::tools::declared), as its host reads it for it, as
/// Hermes' boot installs a computer's skills: their skills fragment, picked
/// from their own list as Hermes picks it, and the release's index of the
/// blessed skills' (none without one). Whoever asks the agent, it has the
/// same tools, as a computer's agent has its skills; what a call spends is
/// its owner's lend's to say (`egress_vendor`).
async fn declared_tools(req: &Request, env: &Env) -> CellResult<Response> {
    use fragment_core::tools::declared;
    let agent = calling_agent(req)?;
    let (_, owner) = whose(env, &agent).await?;
    let theirs: fragment_proto::FragmentList = crate::principal::ask(env, &owner, &crate::principal::calls::List::default()).await?;
    if declared::pick(&theirs.fragments).is_none() {
        return crate::json_answer(&declared::Index::default());
    }
    let bytes = crate::assets::read(env, &fragment_templates::TOOLS_INDEX).await?;
    let headers = Headers::new();
    headers.set("content-type", "application/json")?;
    Ok(Response::from_bytes(bytes)?.with_headers(headers))
}

/// `GET|PUT|DELETE /api/platform/agents/{fragment}` (the router resolved
/// the signer `who`): whether its agent runs on the platform, and its
/// identity when it does; its agent put there, or taken off, by its owner,
/// who is one of the deployment's operators, while the deployment runs
/// agents there. A deployment that does not is 404, as if the route were
/// none.
pub(crate) async fn route(env: &Env, who: &Signed, method: Method, rest: &[&str]) -> CellResult<Response> {
    let cfg = Config::from_env(env);
    let fragment = match rest {
        ["agents", fragment] if cfg.platform_agents => *fragment,
        _ => return Err(CellError::new(ErrorCode::NotFound, "no such route")),
    };
    // an operator however they ask (decision 59): signed, or through the
    // shell's session, which names no key
    let view = crate::ask_registry(env, &crate::registry::calls::View { identity: None, by: crate::registry::calls::By::Identity(who.identity.id.clone()) }).await?;
    if !crate::orgs::is_operator(cfg, &view)? {
        return Err(CellError::new(ErrorCode::Forbidden, "only the deployment's operators run an agent on the platform"));
    }
    if !valid_fragment_name(fragment) {
        return Err(CellError::invalid("name an agent fragment (<label>--<suffix>)"));
    }
    // its owner's alone, as their computer's routes are (runs_on.rs `assign`)
    let asked = json!({ "host": host::PLATFORM, "owner": who.identity.id });
    match method {
        Method::Put => {
            let took = crate::fragment::ask(env, fragment, "computer/assign", &asked).await?;
            let identity = took["identity"].as_str().ok_or_else(|| CellError::host("the agent fragment named no identity"))?;
            // it comes in where its person is (decision 64), as an agent
            // their computer takes does
            crate::members::agent_made(env, &who.identity.id, identity).await;
            crate::fragment::json_response(&json!({ "agent": fragment, "host": host::PLATFORM, "identity": fragment_core::npub::display(identity) }))
        }
        Method::Delete => {
            crate::fragment::ask(env, fragment, "computer/unassign", &asked).await?;
            crate::fragment::json_response(&json!({ "agent": fragment, "host": null }))
        }
        Method::Get => {
            let hosted = crate::fragment::ask(env, fragment, "computer/hosted", &asked).await?;
            let answer = match hosted["identity"].as_str() {
                Some(identity) => json!({ "agent": fragment, "host": host::PLATFORM, "identity": fragment_core::npub::display(identity) }),
                None => json!({ "agent": fragment, "host": null }),
            };
            crate::fragment::json_response(&answer)
        }
        _ => Err(CellError::invalid("GET says whether an agent runs on the platform; PUT puts it there; DELETE takes it off")),
    }
}
