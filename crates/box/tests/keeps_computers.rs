//! A box keeps its agents' computers across its runs (FIN-1077): a run's
//! cleanup never destroys one. Its celld keeps them across its processes
//! (`stack::KEEP_VAR`), and each agent's computer object takes its own back
//! at the next start; what a run removes is an image build its node left.
//!
//! It runs `stack::run` as a child of its own, as tests/run_lock.rs does,
//! in a test binary of its own.

mod support;

use std::fs;
use std::path::PathBuf;

use support::{child, computer_on, engine, release, root, run_box};

const CHILD: &str = "FRAGMENT_BOX_KEEPS_COMPUTERS_CHILD";
const TEST: &str = "a_failed_start_destroys_no_computer";

/// Goal: a run whose start fails (here at its identity door's port, taken)
/// leaves the node's computers on the engine, for its next start; it asks
/// the engine only for an image build its node left. Method: the engine a
/// stand-in holding one computer of the node's and recording what it is
/// asked, the run this test again as a child. Before, the failed start's
/// cleanup listed the engine's containers and destroyed the node's
/// computer, with what it had not saved.
#[test]
fn a_failed_start_destroys_no_computer() {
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
    assert!(!asked.iter().any(|a| a.ends_with("/destroy")), "a computer was destroyed: {asked:?}\n{out}");
    assert!(
        asked.iter().all(|a| ["GET /v1/health", "GET /v1/containers/celld-builder"].contains(&a.as_str())),
        "asked for more than its health and an image build it left: {asked:?}\n{out}"
    );
    assert!(out.contains("its computers stay on the engine"), "{out}");
    drop(door);
    fs::remove_dir_all(&root).unwrap();
}
