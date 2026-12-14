//! The platform's own agent runtime (docs/cloudflare-v1.md, decision 15:
//! "The platform has one runtime of its own, as it has one model route"):
//! a turn on `oi-kit`'s state machine, a memory index over what the agent
//! has read, and a streaming model client. It has no Fragment or Workers
//! dependency, so it runs in host tests, and the cell's `FiniteAgent`
//! object (cell/src/finite_agent/object.rs) wires it to the platform. Its
//! tables are that object's (crates/core/migrations/finiteagent/
//! 0001_baseline.sql), which its tests make too.

#![cfg_attr(target_arch = "wasm32", allow(clippy::arc_with_non_send_sync))]

pub mod memory;
pub mod prompt;
pub mod provider;
pub mod sql;
pub mod tools;
pub mod turn;

pub use anyhow;
pub use async_trait::async_trait;
pub use tokio_util::sync::CancellationToken;
