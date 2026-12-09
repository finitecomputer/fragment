//! A box keeps its agents' computers across its runs (FIN-1077): a run's
//! cleanup never destroys one. Its celld keeps them across its processes
//! (`stack::KEEP_VAR`), and each agent's computer object takes its own back
//! at the next start. A run removes nothing on the engine: a box builds no
//! image, so its node never starts celld's image builder, and a builder
//! some other celld left is that celld's to reap (FIN-1176).
//!
//! It runs `stack::run` as a child of its own, as tests/run_lock.rs does,
//! in a test binary of its own.

mod support;

use std::fs;
use std::path::PathBuf;

use support::{child, computer_on, engine, release, root, run_box};

const CHILD: &str = "FRAGMENT_BOX_KEEPS_COMPUTERS_CHILD";
const TEST: &str = "a_failed_start_destroys_nothing_on_the_engine";

/// Goal: a run whose start fails (here at its identity door's port, taken)
/// leaves the node's computers on the engine, for its next start, and asks
/// the engine for its health alone: nothing of celld's is looked up or
/// destroyed by its name. Method: the engine a stand-in holding one
/// computer of the node's and an image builder whose celld is gone, and
/// recording what it is asked, the run this test again as a child. Before
/// FIN-1077, the failed start's cleanup listed the engine's containers and
/// destroyed the node's computer, with what it had not saved; before
/// FIN-1176, it destroyed that builder by celld's name for it, with dev's
/// cleanup (`devstack::celld::Engine::remove_orphan_builder`).
#[test]
fn a_failed_start_destroys_nothing_on_the_engine() {
    if let Some(root) = std::env::var_os(CHILD) {
        run_box(&PathBuf::from(root));
        return;
    }
    let root = root("box-keeps-computers");
    // the door's port, taken: the start fails there, after the cleanup is armed
    let door = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    fs::write(root.join("door-port"), door.local_addr().unwrap().port().to_string()).unwrap();
    let state = fragment_box::stack::State { root: root.join("state") };
    state.prepare(&release(&root)).unwrap();
    let computer = computer_on(&state.node());
    let asked = engine(&root.join("engine.sock"), computer.clone());
    let out = child(TEST, CHILD, &root);
    let asked = asked.lock().unwrap().clone();
    assert!(out.contains("run: refused") && out.contains("the identity door"), "the start failed at its door: {out}");
    assert!(!asked.iter().any(|a| a.ends_with("/destroy")), "something was destroyed: {asked:?}\n{out}");
    assert!(asked.iter().all(|a| a == "GET /v1/health"), "asked for more than its health: {asked:?}\n{out}");
    assert!(out.contains("its computers stay on the engine"), "{out}");
    drop(door);
    fs::remove_dir_all(&root).unwrap();
}
