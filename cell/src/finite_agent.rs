//! A Finite Agent's own Durable Object (`FiniteAgent` in `cell/entry.mjs`,
//! compiled into its own split Wasm module under `--features finite_agent`).
//!
//! Callers in the `cell` build see only the wire types below (0 KB of `oi-kit`
//! in `cell/build/index_bg.wasm`); the object implementation lives in
//! `object.rs`, compiled exclusively into `build/finite-agent`.

// Wire types are wired into `cell`'s wake/router paths in Milestone 2.
#![cfg_attr(not(feature = "finite_agent"), allow(dead_code))]

use serde::{Deserialize, Serialize};

#[cfg(feature = "finite_agent")]
mod object;
#[cfg(feature = "finite_agent")]
pub use object::FiniteAgentCell;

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
