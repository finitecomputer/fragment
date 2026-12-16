//! `cargo xtask dev` under a supervisor, as a self-hosted box runs it (a
//! systemd unit with `Restart=on-failure`, `KillMode=control-group` and
//! `KillSignal=SIGINT`): it exits non-zero when its node ends with no stop
//! asked, whatever the node's own status, saying which process ended and
//! the end of its log; and 0 on a stop asked for: Ctrl-C to its process
//! group (a terminal's, or the unit's stop), or SIGTERM to it alone.
//!
//! The node is a stand-in `celld dev`: it says it is ready on the port it
//! is given, then ends as each case asks. Invalid: it fences (exit 3, as a
//! node whose lease could not be renewed) or exits 0 by itself. Valid: it
//! runs until a Ctrl-C to the group stops it, or xtask is sent SIGTERM.
//!
//! It builds the cell and runs dev's fakes on dev's ports (8790 and up, so
//! no other dev stack may run), so it runs only by name:
//! `cargo test -p xtask --test dev_supervision -- --ignored --nocapture`.

use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// How long a run may take to say it is ready: its first build of the cell.
const READY_WAIT: Duration = Duration::from_secs(15 * 60);
/// How long a run may take to end once its node has, or a stop is asked.
const END_WAIT: Duration = Duration::from_secs(120);

/// The stand-in node: ready on `--port`, then `FAKE_CELLD_END`: `fence`
/// exits 3 after a moment, `clean` exits 0, `run` runs until SIGINT, on
/// which it stops cleanly, as `celld dev` does.
const STAND_IN: &str = r#"#!/bin/sh
port=
while [ $# -gt 0 ]; do [ "$1" = --port ] && port=$2; shift; done
trap 'echo "stand-in celld: stopped on SIGINT"; exit 0' INT
echo "ready  http://127.0.0.1:$port"
case "$FAKE_CELLD_END" in
  fence) sleep 3; echo "SELF-FENCE: node lease not renewed within TTL"; exit 3 ;;
  clean) sleep 3; echo "stand-in celld: exiting by itself"; exit 0 ;;
  run) while :; do sleep 1; done ;;
  *) echo "no FAKE_CELLD_END"; exit 2 ;;
esac
"#;

/// The stand-in, written under `dir`.
fn stand_in(dir: &Path) -> PathBuf {
    fs::create_dir_all(dir).expect("the stand-in's directory");
    let path = dir.join("celld");
    fs::write(&path, STAND_IN).expect("write the stand-in");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("the stand-in runs");
    path
}

/// How a case asks its run to stop, once the run is ready.
#[derive(Clone, Copy, Debug)]
enum Stop {
    /// Nothing: the node ends by itself.
    None,
    /// SIGINT to the run's whole process group: a terminal's Ctrl-C, or
    /// the unit's stop.
    CtrlC,
    /// SIGTERM to xtask alone.
    Term,
}

fn kill(signal: &str, target: &str) {
    let status = Command::new("kill").args([signal, "--", target]).status().expect("run kill");
    assert!(status.success(), "kill {signal} {target}");
}

/// The run's exit, within `wait`, polled every 100 ms.
fn exit_within(child: &mut Child, wait: Duration) -> Option<ExitStatus> {
    let t0 = Instant::now();
    // bounded: `wait`
    while t0.elapsed() < wait {
        if let Some(status) = child.try_wait().expect("the run's status") {
            return Some(status);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    None
}

/// `xtask dev --runtime celld` on the stand-in ending as `end`, stopped as
/// `stop` asks once ready: its exit and everything it printed.
fn run(celld: &Path, out_dir: &Path, end: &str, stop: Stop) -> (ExitStatus, String) {
    let out_path = out_dir.join(format!("{end}-{stop:?}.log"));
    let out = fs::File::create(&out_path).expect("the run's output file");
    // as the test runs, never compiled in (xtask/src/built_paths.rs)
    let mut cmd = Command::new(std::env::var_os("CARGO_BIN_EXE_xtask").expect("cargo names the xtask binary for its tests"));
    cmd.args(["dev", "--runtime", "celld"])
        .current_dir(fragment_devstack::repo_root())
        .env("CELLD_BIN", celld)
        .env("FAKE_CELLD_END", end)
        // its secrets from the node's file: no OpenBao to start
        .env("FRAGMENT_SECRETS_BACKEND", "vars")
        .env_remove("CELLD_CONTAINER_ENGINE")
        .env_remove("FRAGMENT_MODELS_FILE")
        .env_remove("WORKOS_CLIENT_ID_FILE")
        .env_remove("WORKOS_API_KEY_FILE")
        .stdin(Stdio::null())
        .stdout(out.try_clone().expect("its output"))
        .stderr(out)
        // a group of its own, as a terminal's job or a unit's cgroup
        .process_group(0);
    let mut child = cmd.spawn().expect("start xtask dev");
    let printed = || fs::read_to_string(&out_path).unwrap_or_default();
    let t0 = Instant::now();
    // bounded: READY_WAIT
    while !printed().contains("fragment dev: ") {
        if let Some(status) = child.try_wait().expect("the run's status") {
            panic!("xtask dev ended ({status}) before it was ready:\n{}", printed());
        }
        assert!(t0.elapsed() < READY_WAIT, "xtask dev was not ready within {READY_WAIT:?}:\n{}", printed());
        std::thread::sleep(Duration::from_millis(200));
    }
    match stop {
        Stop::None => {}
        Stop::CtrlC => kill("-INT", &format!("-{}", child.id())),
        Stop::Term => kill("-TERM", &child.id().to_string()),
    }
    let Some(status) = exit_within(&mut child, END_WAIT) else {
        kill("-KILL", &format!("-{}", child.id()));
        let _ = child.wait();
        panic!("xtask dev did not end within {END_WAIT:?} ({end}, {stop:?}):\n{}", printed());
    };
    let mut text = String::new();
    fs::File::open(&out_path).expect("the run's output").read_to_string(&mut text).expect("read it");
    println!("== {end}, {stop:?}: {status}\n{text}");
    (status, text)
}

#[test]
#[ignore = "builds the cell and runs the dev stack on dev's ports"]
fn dev_fails_when_its_node_ends_by_itself_and_not_on_a_stop_asked_for() {
    let dir = fragment_devstack::repo_root().join(format!("target/tmp/dev-supervision-{}", std::process::id()));
    let celld = stand_in(&dir);

    // invalid: the node fences, as a node whose lease was not renewed
    let (status, text) = run(&celld, &dir, "fence", Stop::None);
    assert!(!status.success(), "a fenced node fails the run, so a supervisor restarts it: {status}");
    assert!(text.contains("the node (celld dev) exited by itself (exit status: 3)"), "it says which process ended, and how");
    assert!(text.contains("SELF-FENCE"), "and the end of its log says why");

    // invalid: the node exits 0, with no stop asked
    let (status, text) = run(&celld, &dir, "clean", Stop::None);
    assert!(!status.success(), "a node that ends by itself fails the run, whatever its status: {status}");
    assert!(text.contains("the node (celld dev) exited by itself (exit status: 0)"), "it says which process ended");

    // valid: Ctrl-C to the group stops the node, and the run ends cleanly
    let (status, text) = run(&celld, &dir, "run", Stop::CtrlC);
    assert!(status.success(), "a Ctrl-C is a stop asked for: {status}");
    let log = text.lines().find_map(|l| l.trim().strip_prefix("node log:")).expect("the run names its node's log").trim();
    let node = fs::read_to_string(log).expect("the node's log");
    assert!(node.contains("stand-in celld: stopped on SIGINT"), "the node itself stopped on it:\n{node}");

    // valid: SIGTERM to xtask alone ends the run cleanly too
    let (status, _) = run(&celld, &dir, "run", Stop::Term);
    assert!(status.success(), "SIGTERM is a stop asked for: {status}");

    fs::remove_dir_all(&dir).expect("remove the stand-in");
}
