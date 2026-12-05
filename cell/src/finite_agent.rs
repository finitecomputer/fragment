//! A Finite Agent's own Durable Object (`FiniteAgent` in `cell/entry.mjs`,
//! compiled into its own split Wasm module under `--features finite_agent`).
//!
//! Callers in the `cell` build see only the wire types, SSRF helper, and
//! `/api/finite-agents/…` owner routes below (0 KB of `oi-kit` in
//! `cell/build/index_bg.wasm`); the object implementation lives in
//! `object.rs` and `browser.rs`, compiled exclusively into `build/finite-agent`.

use fragment_proto::{valid_fragment_name, ErrorCode, IdentityKind};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use worker::wasm_bindgen;
use worker::wasm_bindgen::prelude::*;
use worker::*;

use crate::config::Config;
use crate::error::{CellError, CellResult};
use crate::fragment::calls::Whose;
use crate::routed::Call;

#[cfg(feature = "finite_agent")]
mod browser;
#[cfg(feature = "finite_agent")]
mod object;
#[cfg(feature = "finite_agent")]
pub use object::FiniteAgentCell;

/// Prefix of a Finite Agent's wake/assignment identifier (`finite:<agent>`),
/// parallel to `computer:<id>` in `runs_on.rs` and `deliveries.rs`.
pub(crate) const WAKE_PREFIX: &str = "finite:";

/// Stable DO name and `MetaKey::Computer` assignment id for an agent fragment.
pub(crate) fn id_for(agent: &str) -> String {
    format!("{WAKE_PREFIX}{agent}")
}

/// Every call to `FiniteAgent` is routed under `/finite/…`.
const fn finite_call<C: Call>() {
    const { assert!(crate::routed::routed_under(C::PATH, "/finite/"), "a FiniteAgent call is a /finite/… route") };
}

pub(crate) fn call<'a, C: Call>(env: &'a Env, id: &'a str, body: &C) -> impl std::future::Future<Output = CellResult<C::Answer>> + 'a
where
    C::Answer: serde::de::DeserializeOwned + 'a,
{
    finite_call::<C>();
    crate::routed::call(env, "FINITE_AGENT", id, body)
}

pub(crate) fn bytes<'a, C: Call>(env: &'a Env, id: &'a str, body: &C) -> impl std::future::Future<Output = CellResult<Vec<u8>>> + 'a {
    finite_call::<C>();
    crate::routed::call_bytes(env, "FINITE_AGENT", id, body)
}

pub(crate) fn tell<'a, C: Call>(env: &'a Env, id: &'a str, body: &C) -> impl std::future::Future<Output = CellResult<()>> + 'a {
    use futures_util::FutureExt;
    bytes(env, id, body).map(|answered| answered.map(drop))
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Assign {
    pub agent: String,
    pub owner: String,
    pub identity: String,
    #[serde(default)]
    pub model: Option<String>,
}

impl Call for Assign {
    const PATH: &'static str = "/finite/assign";
    type Answer = Value;
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Unassign {
    #[serde(default)]
    pub identity: Option<String>,
}

impl Call for Unassign {
    const PATH: &'static str = "/finite/unassign";
    type Answer = Value;
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WakeRecord {
    pub fragment: String,
    pub channel: String,
    pub seq: i64,
    #[serde(default)]
    pub at: Option<i64>,
}

impl Call for WakeRecord {
    const PATH: &'static str = "/finite/wake-record";
    type Answer = Value;
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WakeJoined {
    pub fragment: String,
    #[serde(default)]
    pub at: Option<i64>,
}

impl Call for WakeJoined {
    const PATH: &'static str = "/finite/wake-joined";
    type Answer = Value;
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Status {}

impl Call for Status {
    const PATH: &'static str = "/finite/status";
    type Answer = Value;
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AppendReq {
    pub chat_id: String,
    pub chat_title: String,
    #[serde(default = "default_scope")]
    pub scope: String,
    pub kind: String,
    pub text: String,
    pub at_ms: i64,
}

impl Call for AppendReq {
    const PATH: &'static str = "/finite/append";
    type Answer = Value;
}

fn default_scope() -> String {
    "private".to_owned()
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SearchReq {
    pub query: String,
    #[serde(default)]
    pub chat_id: Option<String>,
    /// When set, enforces shared-chat isolation (`AccessScope::SingleChat`).
    #[serde(default)]
    pub shared_chat_only: Option<String>,
    #[serde(default = "default_limit")]
    pub limit: usize,
}

impl Call for SearchReq {
    const PATH: &'static str = "/finite/search";
    type Answer = Value;
}

fn default_limit() -> usize {
    8
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TurnReq {
    pub chat_id: String,
    pub chat_title: String,
    /// When set, restricts memory access strictly to this shared chat.
    #[serde(default)]
    pub shared_chat_only: Option<String>,
    pub now_iso: String,
    pub user_message: String,
    #[serde(default)]
    pub model_id: Option<String>,
    #[serde(default)]
    pub max_model_calls: Option<usize>,
}

impl Call for TurnReq {
    const PATH: &'static str = "/finite/turn";
    type Answer = Value;
}

/// SSRF validation helper exported by the `cell` Wasm module so `finite-sandbox.mjs`
/// checks every `web.fetch` / `web.search` URL against `fragment_core::egress::check`
/// using the deployment's `FRAGMENT_EGRESS_LOCAL` and `FRAGMENT_EGRESS_ALLOW`.
#[cfg_attr(feature = "cell", wasm_bindgen(wasm_bindgen = worker::wasm_bindgen))]
pub struct FiniteEgress;

#[cfg_attr(feature = "cell", wasm_bindgen)]
impl FiniteEgress {
    /// Returns `None` when `url` is allowed, or `Some(reason)` when refused.
    pub fn check_url(env: &Env, url: String) -> Option<String> {
        let cfg = Config::from_env(env);
        fragment_core::egress::check(&url, cfg.egress_local, &cfg.egress_allow)
            .err()
            .map(|e| format!("url refused: {e}"))
    }
}

async fn require_owner(env: &Env, agent: &str, who: &str) -> CellResult<()> {
    if !valid_fragment_name(agent) {
        return Err(CellError::invalid("an agent fragment's name is <label>--<suffix>"));
    }
    let owned = crate::fragment::call(env, agent, &Whose { principal: who.to_string() }).await?;
    if owned.owner != who {
        return Err(CellError::new(ErrorCode::Forbidden, "only the agent fragment's owner may manage its Finite Agent"));
    }
    Ok(())
}

/// Owner routes under `/api/finite-agents/…`:
/// - `POST   /api/finite-agents/<agent>/assign`   — assign `<agent>` to its isolated `FiniteAgent` DO
/// - `DELETE /api/finite-agents/<agent>/assign`   — unassign `<agent>`
/// - `GET    /api/finite-agents/<agent>/status`   — read memory/chat status
/// - `POST   /api/finite-agents/<agent>/turn`     — run a direct turn (with streaming/codemode)
/// - `POST   /api/finite-agents/<agent>/append`   — append a log entry (testing/seeding)
/// - `POST   /api/finite-agents/<agent>/search`   — query memory search
pub(crate) async fn route(env: &Env, who: &str, kind: IdentityKind, method: Method, rest: &[&str], body: &[u8]) -> CellResult<Response> {
    if kind != IdentityKind::Person {
        return Err(CellError::new(ErrorCode::Forbidden, "only a person manages their Finite Agents"));
    }
    match (method, rest) {
        (Method::Post, [agent, "assign"]) => {
            require_owner(env, agent, who).await?;
            let finite_id = id_for(agent);
            let model = if body.is_empty() {
                None
            } else {
                let v: Value = crate::json_body(body)?;
                v["model"].as_str().map(str::to_string)
            };
            let took = crate::fragment::ask(env, agent, "computer/assign", &json!({ "computer": finite_id, "owner": who })).await?;
            let identity = took["identity"]
                .as_str()
                .ok_or_else(|| CellError::host("computer/assign named no agent identity"))?
                .to_string();
            let ans = call(
                env,
                &finite_id,
                &Assign {
                    agent: (*agent).to_string(),
                    owner: who.to_string(),
                    identity: identity.clone(),
                    model,
                },
            )
            .await?;
            crate::fragment::json_response(&json!({
                "ok": true,
                "agent": agent,
                "finite": finite_id,
                "identity": identity,
                "status": ans,
            }))
        }
        (Method::Delete, [agent, "assign"]) => {
            require_owner(env, agent, who).await?;
            let finite_id = id_for(agent);
            let _ = crate::fragment::ask(env, agent, "computer/unassign", &json!({ "computer": finite_id, "owner": who })).await?;
            tell(env, &finite_id, &Unassign { identity: None }).await?;
            crate::fragment::json_response(&json!({ "ok": true, "agent": agent, "unassigned": true }))
        }
        (Method::Get, [agent, "status"]) => {
            require_owner(env, agent, who).await?;
            let bytes = bytes(env, &id_for(agent), &Status {}).await?;
            crate::json_response::json_bytes(bytes)
        }
        (Method::Post, [agent, "turn"]) => {
            require_owner(env, agent, who).await?;
            let req: TurnReq = crate::json_body(body)?;
            let bytes = bytes(env, &id_for(agent), &req).await?;
            crate::json_response::json_bytes(bytes)
        }
        (Method::Post, [agent, "append"]) => {
            require_owner(env, agent, who).await?;
            let req: AppendReq = crate::json_body(body)?;
            let bytes = bytes(env, &id_for(agent), &req).await?;
            crate::json_response::json_bytes(bytes)
        }
        (Method::Post, [agent, "search"]) => {
            require_owner(env, agent, who).await?;
            let req: SearchReq = crate::json_body(body)?;
            let bytes = bytes(env, &id_for(agent), &req).await?;
            crate::json_response::json_bytes(bytes)
        }
        _ => Err(CellError::new(ErrorCode::NotFound, "no such finite-agents route")),
    }
}
