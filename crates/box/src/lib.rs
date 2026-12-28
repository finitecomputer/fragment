//! A self-hosted box (docs/self-host.md, "The box"): its config
//! (config.rs), its release (release.rs: what `cargo xtask box pack` writes
//! and `fragment-box` runs from), its stack (stack.rs), and the box mover
//! its IT run where Finite delivers their people's old agents (mover.rs).
//! The binary is main.rs; xtask's pack writes a release's manifest with
//! release.rs.

pub mod config;
pub mod mover;
pub mod release;
pub mod stack;
