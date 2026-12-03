//! A self-hosted box (docs/self-host.md, "The box"): its config
//! (config.rs), its release (release.rs: what `cargo xtask box pack` writes
//! and `fragment-box` runs from) and its stack (stack.rs). The binary is
//! main.rs; xtask's pack writes a release's manifest with release.rs.

pub mod config;
pub mod release;
pub mod stack;
