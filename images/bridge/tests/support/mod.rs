//! What the bridge's integration tests share: the fake fragment API, the
//! scripted Hermes, and a bridge run in process (stopped and started again
//! over the same state, as a restart does; or killed, as a crash does).
//!
//! The tools of the failure cases (docs/computers.md, Durability):
//!
//! - `Running::kill`: an abrupt stop. A bridge from `start_killable` runs on
//!   a tokio runtime of its own, and a kill shuts that runtime down: every
//!   task it spawned ends at its next await, with no SIGTERM path, and the
//!   state file is as the last step wrote it, which is what a crash leaves;
//! - `save_state`, `restore_state`, `lose_state`: a save of the bridge's
//!   state directory, put back (a rollback), or removed (a lost `/data`);
//! - `counting`: a runtime that records each turn it is given
//!   (`Command::Start`). A second run of a turn leaves the records as they
//!   were (its posts are replays of the first's, or 409s), so a test counts
//!   runs, not records.

#![allow(dead_code)]

pub mod display;
pub mod fake;
pub mod hermes;
pub mod model;
pub mod rfb;
pub mod simplex;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::{mpsc, watch};

use fragment_bridge::driver::{self, BridgeError, Config};
use fragment_bridge::engine::Settings;
use fragment_bridge::runtime::script::{Script, ScriptConfig};
use fragment_bridge::runtime::{Command, Runtime, RuntimeFuture, RuntimeIo};

/// The platform the Docker lane builds and runs the images for:
/// `FRAGMENT_DOCKER_PLATFORM`, or Cloudflare's, linux/amd64. The lane's
/// arm64 jobs (images.yml) set linux/arm64, a self-hosted box's on Apple
/// silicon, on an arm64 runner: native, never emulated.
pub fn platform() -> &'static str {
    match std::env::var("FRAGMENT_DOCKER_PLATFORM").as_deref() {
        Err(_) | Ok("linux/amd64") => "linux/amd64",
        Ok("linux/arm64") => "linux/arm64",
        Ok(other) => panic!("FRAGMENT_DOCKER_PLATFORM is linux/amd64 or linux/arm64, not {other:?}"),
    }
}

/// A fresh directory under the target dir, for one test's state.
pub fn dir(name: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("a test dir");
    d
}

/// A large file's length: past Hermes' own 25 MiB, and past the 32 MiB a
/// whole-body read took before (the egress, `/relay/media`).
pub const BIG_BYTES: usize = 40 * 1024 * 1024;

/// `n` bytes no two runs differ in, none repeating within a page.
pub fn big(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i as u32).wrapping_mul(2_654_435_761).rotate_right(13) as u8).collect()
}

pub fn settings() -> Settings {
    Settings { prompt_ttl_ms: 60_000, turn_idle_ms: 60_000 }
}

pub fn script() -> Box<dyn Runtime> {
    script_paced(Duration::from_millis(15))
}

/// The scripted agent with drafts `pace` apart (`slow` is twenty of them).
pub fn script_paced(pace: Duration) -> Box<dyn Runtime> {
    Box::new(Script { config: ScriptConfig { pace, scratch: std::env::temp_dir().join("bridge-test-script"), data: std::env::temp_dir().join("bridge-test-data"), memory: None } })
}

/// The scripted agent (drafts `pace` apart) keeping its memory of each
/// agent's chats under `dir` (`memory_dir`), as Hermes keeps a profile on
/// `/data`: a rollback (`restore_state`) takes it back, and a loss
/// (`lose_state`, `lose_memory`) takes it, and its turns are told the chat
/// then.
pub fn script_remembering(dir: &Path, pace: Duration) -> Box<dyn Runtime> {
    Box::new(Script { config: ScriptConfig { pace, scratch: std::env::temp_dir().join("bridge-test-script"), data: std::env::temp_dir().join("bridge-test-data"), memory: Some(memory_dir(dir)) } })
}

fn memory_dir(dir: &Path) -> PathBuf {
    dir.join("memory")
}

/// The runtime's memory lost alone, the bridge's state kept (a profile
/// gone: FIN-543).
pub fn lose_memory(dir: &Path) {
    let _ = std::fs::remove_dir_all(memory_dir(dir));
}

/// `from` copied whole into `to` (made fresh), when it is there.
fn copy_tree(from: &Path, to: &Path) {
    let _ = std::fs::remove_dir_all(to);
    let Ok(entries) = std::fs::read_dir(from) else { return };
    std::fs::create_dir_all(to).expect("a copy's directory");
    for e in entries {
        let e = e.expect("an entry");
        if e.file_type().expect("its type").is_dir() {
            copy_tree(&e.path(), &to.join(e.file_name()));
        } else {
            std::fs::copy(e.path(), to.join(e.file_name())).expect("a copy");
        }
    }
}

/// A bridge running in this process: on the test's own runtime (`start`),
/// or on a runtime of its own, so a kill can end it (`start_killable`).
pub struct Running {
    stop: watch::Sender<bool>,
    handle: Option<tokio::task::JoinHandle<Result<(), BridgeError>>>,
    runtime: Option<tokio::runtime::Runtime>,
}

pub fn config(api: &str, state: &Path, settings: Settings) -> Config {
    Config { api: api.to_string(), state_dir: state.join("bridge"), media_dir: state.join("media"), media_max_bytes: fragment_bridge::limits::SCRATCH_MAX_BYTES, restore_pending: false, restored: state.join("restored"), hold: hold_path(state), held: held_path(state), saving: state.join("saving"), left_out: vec![], settings, agents_file: None, screen: None, keepalive_ping: Duration::from_millis(fragment_bridge::limits::KEEPALIVE_PING_MS), computer_every: Duration::from_millis(fragment_bridge::limits::COMPUTER_EVERY_MS), follows_max: fragment_bridge::limits::FOLLOWS_PER_AGENT_MAX, discover_max: fragment_bridge::limits::DISCOVER_FRAGMENTS_MAX, simplex: None }
}

/// A bridge on the test's runtime, beside the fakes, as the tests have run
/// it from the start (its posts and its runtime's frames interleave with
/// the fakes' work on one thread); stopped with `stop`.
pub fn start(cfg: Config, runtime: Box<dyn Runtime>) -> Running {
    start_runtimes(cfg, runtime.into())
}

/// `start`, running several runtimes, each for the agents that name it.
pub fn start_runtimes(cfg: Config, runtimes: fragment_bridge::runtime::Runtimes) -> Running {
    fragment_bridge::log::set_quiet(std::env::var("BRIDGE_TEST_LOG").is_err());
    let (stop, rx) = watch::channel(false);
    let handle = tokio::spawn(driver::run(cfg, runtimes, rx));
    Running { stop, handle: Some(handle), runtime: None }
}

/// A bridge on a runtime of its own, which `kill` shuts down whole.
pub fn start_killable(cfg: Config, runtime: Box<dyn Runtime>) -> Running {
    start_killable_runtimes(cfg, runtime.into())
}

/// `start_killable`, running several runtimes.
pub fn start_killable_runtimes(cfg: Config, runtimes: fragment_bridge::runtime::Runtimes) -> Running {
    fragment_bridge::log::set_quiet(std::env::var("BRIDGE_TEST_LOG").is_err());
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("bridge").enable_all().build().expect("a runtime for the bridge");
    let (stop, rx) = watch::channel(false);
    let handle = rt.spawn(driver::run(cfg, runtimes, rx));
    Running { stop, handle: Some(handle), runtime: Some(rt) }
}

impl Running {
    /// Stops it, as SIGTERM does: how long it took to be gone.
    pub async fn stop(mut self) -> Duration {
        let t = Instant::now();
        let _ = self.stop.send(true);
        let handle = self.handle.take().expect("a bridge stops once");
        let r = tokio::time::timeout(Duration::from_secs(5), handle).await.expect("the bridge stops within 5 s").expect("it did not panic");
        assert!(r.is_ok(), "it stopped cleanly: {r:?}");
        let took = t.elapsed();
        self.shut_down().await;
        took
    }

    /// Kills it, as a crash does: every task ends where it is (its sockets
    /// close; a port the test holds stays the test's), nothing is flushed, and the
    /// state file is as its last step wrote it (written whole and renamed,
    /// so a crash leaves the old state or the new). Only a bridge started
    /// with `start_killable`: one on the test's runtime leaves its tasks
    /// running when its own is aborted.
    pub async fn kill(mut self) {
        assert!(self.runtime.is_some(), "a killed bridge was started with start_killable");
        self.handle.take();
        self.shut_down().await;
    }

    async fn shut_down(&mut self) {
        let Some(rt) = self.runtime.take() else { return };
        // Shutting a runtime down blocks until its workers are gone, which
        // an async context may not do; a blocking thread may.
        tokio::task::spawn_blocking(move || rt.shutdown_timeout(Duration::from_secs(2))).await.expect("the bridge's runtime shut down");
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // A test that failed before it stopped its bridge: let it go without
        // blocking the test's own runtime.
        if let Some(rt) = self.runtime.take() {
            rt.shutdown_background();
        }
    }
}

// ---- the state directory: a save, a restore, a loss ----

/// A copy of the bridge's state directory (`<dir>/bridge`), as a save of
/// `/data` holds it (none, when the bridge had written none yet).
pub struct Saved {
    copy: PathBuf,
}

fn state_dir(dir: &Path) -> PathBuf {
    dir.join("bridge")
}

/// Copies the state of the directory `from` into `to` (made fresh): its
/// snapshot and its log (store.rs), each if there is one. Their temporary
/// twins are left behind: the bridge renames them into place whole and
/// never reads them, so a save that caught one would hold nothing a
/// restore uses.
fn copy_state(from: &Path, to: &Path) {
    let _ = std::fs::remove_dir_all(to);
    std::fs::create_dir_all(to).expect("a copy's directory");
    for name in [fragment_bridge::store::SNAPSHOT, fragment_bridge::store::LOG] {
        match std::fs::copy(from.join(name), to.join(name)) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => panic!("{}: {e}", from.display()),
        }
    }
}

/// The steps the state's log in `state` (`<dir>/bridge`) holds past its
/// snapshot (its lines but the first), and its bytes.
pub fn logged(state: &Path) -> (usize, usize) {
    let log = std::fs::read(state.join(fragment_bridge::store::LOG)).expect("a log");
    (log.iter().filter(|b| **b == b'\n').count().saturating_sub(1), log.len())
}

/// The save: the state directory as it is now, and the runtime's memory
/// (`script_remembering`) beside it.
pub fn save_state(dir: &Path) -> Saved {
    static N: AtomicU64 = AtomicU64::new(0);
    let copy = dir.join(format!("saved-{}", N.fetch_add(1, Ordering::Relaxed)));
    copy_state(&state_dir(dir), &copy);
    copy_tree(&memory_dir(dir), &copy.join("memory"));
    Saved { copy }
}

/// The restore: the state directory, and the runtime's memory, go back to
/// the save (a rollback).
pub fn restore_state(dir: &Path, saved: &Saved) {
    copy_state(&saved.copy, &state_dir(dir));
    copy_tree(&saved.copy.join("memory"), &memory_dir(dir));
}

/// The loss: no state directory at all, and no memory of the runtime's (a
/// `/data` gone).
pub fn lose_state(dir: &Path) {
    let _ = std::fs::remove_dir_all(state_dir(dir));
    lose_memory(dir);
}

// ---- the hold (docs/computers.md: a sleep's mark before its save) ----

/// Where the tests' bridges look for the hold.
pub fn hold_path(dir: &Path) -> PathBuf {
    dir.join("hold")
}

/// Waits until `done` (looked at every 50 ms), for at most `ms`.
pub async fn until(ms: u64, what: &str, done: impl Fn() -> bool) {
    let started = Instant::now();
    // bounded by `ms`
    while !done() {
        assert!(started.elapsed() < Duration::from_millis(ms), "waited {ms} ms for {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Where the tests' bridges answer the hold.
pub fn held_path(dir: &Path) -> PathBuf {
    dir.join("held")
}

/// The platform holds the computer, as a save does (a sleep's included),
/// clearing any answer to an earlier hold first.
pub fn hold(dir: &Path) {
    let _ = std::fs::remove_file(held_path(dir));
    std::fs::write(hold_path(dir), b"").expect("the hold touched");
}

/// Whether the bridge answered the hold (`held`).
pub fn held(dir: &Path) -> bool {
    held_path(dir).exists()
}

/// The hold is gone (the save done, the sleep called off, or a new
/// container), and its answer with it.
pub fn unhold(dir: &Path) {
    let _ = std::fs::remove_file(hold_path(dir));
    let _ = std::fs::remove_file(held_path(dir));
}

// ---- runs ----

/// Each turn a runtime was given (`Command::Start`), in order, across every
/// life of a test.
#[derive(Clone, Default)]
pub struct Runs(Arc<Mutex<Vec<String>>>);

impl Runs {
    pub fn all(&self) -> Vec<String> {
        self.0.lock().expect("runs").clone()
    }

    /// How many times `turn` was run.
    pub fn of(&self, turn: &str) -> usize {
        self.0.lock().expect("runs").iter().filter(|t| *t == turn).count()
    }
}

/// `inner`, recording each turn it is given in `runs`.
pub fn counting(inner: Box<dyn Runtime>, runs: &Runs) -> Box<dyn Runtime> {
    Box::new(Counting { inner, runs: runs.clone() })
}

struct Counting {
    inner: Box<dyn Runtime>,
    runs: Runs,
}

impl Runtime for Counting {
    fn name(&self) -> &'static str {
        self.inner.name()
    }

    fn memory(&self) -> Option<fragment_bridge::runtime::Memory> {
        self.inner.memory()
    }

    fn run(self: Box<Self>, io: RuntimeIo) -> RuntimeFuture {
        let RuntimeIo { mut commands, events, shutdown, held, unquiet } = io;
        let (to_inner, inner_commands) = mpsc::channel::<Command>(256);
        let runs = self.runs;
        let inner = self.inner.run(RuntimeIo { commands: inner_commands, events, shutdown, held, unquiet });
        Box::pin(async move {
            // On the bridge's runtime, so a kill ends it with the bridge.
            tokio::spawn(async move {
                // bounded by the bridge: ends when it drops its sender
                while let Some(c) = commands.recv().await {
                    if let Command::Start(ts) = &c {
                        runs.0.lock().expect("runs").push(ts.turn.clone());
                    }
                    if to_inner.send(c).await.is_err() {
                        return;
                    }
                }
            });
            inner.await
        })
    }
}

/// `inner`, but a turn whose message says `refuse` ends at once, as a
/// runtime that could not take it (Claude Code stopped while it signs in):
/// an error, never `Event::Taken`.
pub fn refusing(inner: Box<dyn Runtime>) -> Box<dyn Runtime> {
    Box::new(Refusing { inner })
}

struct Refusing {
    inner: Box<dyn Runtime>,
}

impl Runtime for Refusing {
    fn name(&self) -> &'static str {
        self.inner.name()
    }

    fn memory(&self) -> Option<fragment_bridge::runtime::Memory> {
        self.inner.memory()
    }

    fn run(self: Box<Self>, io: RuntimeIo) -> RuntimeFuture {
        let RuntimeIo { mut commands, events, shutdown, held, unquiet } = io;
        let (to_inner, inner_commands) = mpsc::channel::<Command>(256);
        let refused = events.clone();
        let inner = self.inner.run(RuntimeIo { commands: inner_commands, events, shutdown, held, unquiet });
        Box::pin(async move {
            // On the bridge's runtime, so a kill ends it with the bridge.
            tokio::spawn(async move {
                // bounded by the bridge: ends when it drops its sender
                while let Some(c) = commands.recv().await {
                    if let Command::Start(ts) = &c {
                        if ts.text.contains("refuse") {
                            let outcome = fragment_bridge::records::Outcome::Error("it could not take it".into());
                            let _ = refused.send(fragment_bridge::runtime::Event::End { turn: ts.turn.clone(), outcome }).await;
                            continue;
                        }
                    }
                    if to_inner.send(c).await.is_err() {
                        return;
                    }
                }
            });
            inner.await
        })
    }
}

/// One HTTP/1.1 request to the screen port, read to its end: its status
/// and body.
pub async fn http(base: &fragment_bridge::net::Base, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> (u16, String) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = tokio::net::TcpStream::connect(base.authority()).await.expect("the screen answers");
    let mut req = format!("{method} {path} HTTP/1.1\r\nhost: {}\r\nconnection: close\r\ncontent-length: {}\r\n", base.authority(), body.len());
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes()).await.unwrap();
    s.write_all(body).await.unwrap();
    let mut got = Vec::new();
    s.read_to_end(&mut got).await.unwrap();
    let got = String::from_utf8_lossy(&got).into_owned();
    let status = got.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let body = got.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default();
    (status, body)
}
