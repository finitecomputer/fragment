//! A second `fragment-box run` on a running box's state (FIN-1069): it is
//! refused before it touches anything, so it never reaches the running
//! box's computers on the engine.
//!
//! It runs `stack::run` itself, which arms process-wide signal handlers and
//! starts processes, so the run is this test again as a child of its own
//! (as devstack's signals tests do), in a test binary of its own
//! (tests/egress.rs says why: a lock another test holds).

mod support;

use std::fs;
use std::path::PathBuf;

use support::{child, computer_on, engine, release, root, run_box};

/// The child's work: the root to run the box from.
const CHILD: &str = "FRAGMENT_BOX_RUN_LOCK_CHILD";
const TEST: &str = "a_second_run_on_a_running_box_touches_nothing";

/// Goal: a second `run` beside a running box is refused before it does
/// anything, its reason said, and the engine is never asked, so the
/// running box's computers stay. Method: the running box stood in for by
/// what it holds (its run's lock, and its identity door's port), the
/// second run this test again as a child, the engine a stand-in recording
/// what it is asked. Before the lock, the second run failed at the door's
/// port and its cleanup destroyed the running box's computer.
#[test]
fn a_second_run_on_a_running_box_touches_nothing() {
    if let Some(root) = std::env::var_os(CHILD) {
        // the second run: the running box holds its door's port
        run_box(&PathBuf::from(root));
        return;
    }
    let root = root("box-run-lock");
    // the running box: its state, its computer on the engine, its door's
    // port and its run's lock
    let door = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    fs::write(root.join("door-port"), door.local_addr().unwrap().port().to_string()).unwrap();
    let running = fragment_box::stack::State { root: root.join("state") };
    running.prepare(&release(&root)).unwrap();
    let asked = engine(&root.join("engine.sock"), computer_on(&running.node()));
    let _held = running.hold_run().unwrap();
    // the second run
    let out = child(TEST, CHILD, &root);
    let asked = asked.lock().unwrap().clone();
    assert!(!asked.iter().any(|a| a.ends_with("/destroy")), "the running box's computer was destroyed: {asked:?}\n{out}");
    assert!(asked.is_empty(), "the engine was asked: {asked:?}\n{out}");
    assert!(out.contains("run: refused") && out.contains("another fragment-box runs"), "{out}");
    // the running box's stop lets a run go on again
    drop(_held);
    let again = running.hold_run();
    assert!(again.is_ok(), "{:?}", again.err());
    drop(again);
    fs::remove_dir_all(&root).unwrap();
}
