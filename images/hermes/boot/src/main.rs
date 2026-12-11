//! `hermes-boot`: everything the Hermes image does around Hermes itself
//! (docs/computers.md, the guest's contract; spike S3b's boot list):
//!
//! ```text
//! hermes-boot pre-init     the ENTRYPOINT: preload the gateway, wait for the
//!                          restore gate (or mount /data from its disk), then
//!                          exec s6's /init with `main`
//! hermes-boot main         /init's main program: config, profiles from the
//!                          computer's agents and their repos, the bridge,
//!                          the gateway, its answer to the hold; then, until
//!                          SIGTERM, the agents followed as they change
//!                          (agents.rs)
//! hermes-boot readahead    warm the page cache with the gateway's files
//! hermes-boot claude-warm  (main's, on a disk, for a Claude agent) read
//!                          the person's Claude Code once
//! hermes-boot screen-start <agent>
//!                          (the bridge's, when a viewer finds an agent's
//!                          screen down) that agent's desktop
//! hermes-boot build-info   (at image build) the lean plugin list, the
//!                          image's Chromium, the platform skill
//! ```

mod agents;
mod bots;
mod desktop;
mod dirty;
mod held;
mod hermes;
mod python;
mod skills;
mod skill_references;
mod sync;

use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use fragment_bridge::api::Api;
use fragment_bridge::driver::{with_runtimes, RuntimeNames};
use fragment_bridge::ev;
use fragment_bridge::runtime::relay::wire;
use fragment_bridge::runtime::Agent;

/// Where the image keeps its own files.
const OPT: &str = "/opt/fragment";
/// The fragment CLI the agents' terminals run (its skill is the platform
/// skill's: skills.rs).
const FRAGMENT_CLI: &str = "/usr/local/bin/fragment";
/// This boot's runtime files (the relay secret, the gateway's go): emptied
/// at every start, since a container started from a snapshot carries the
/// last boot's (S3b).
const RUN: &str = "/var/lib/fragment-run";
/// The SimpleX core the image carries (images/hermes/Dockerfile): the
/// bridge's alone, root's and on no PATH of the agents'.
const SIMPLEX_CHAT: &str = "/opt/fragment/bin/simplex-chat";
/// The relay's port, on loopback only: Hermes dials it, nothing else can.
const RELAY_LISTEN: &str = "127.0.0.1:8650";
/// The gateway id both sides name.
const GATEWAY_ID: &str = "fragment-computer";
/// The restore gate is given this long before the boot gives up.
const GATE_MS_MAX: u64 = 15 * 60 * 1000;
/// The CA for HTTPS interception appears shortly after boot (S3); it is
/// waited for this long, off the boot's path.
const CA_WAIT_MS: u64 = 15_000;
const CA: &str = "/etc/cloudflare/certs/cloudflare-containers-ca.crt";
const CA_BUNDLE: &str = "/etc/ssl/certs/ca-certificates.crt";
/// The agents' repos sync this often while awake.
const SYNC_EVERY_MS: u64 = 60_000;
/// Each agent's `agent.json` is read again this often while awake: a model
/// its owner picks in settings is its next turn's within about this
/// (`write_config`). One small file read per agent.
const MODEL_EVERY_MS: u64 = 10_000;
/// The managed skills (skills.rs) are read again this often while awake: a
/// platform release changes them, and an install fetches only what changed.
/// While the owner has none, every `skills::ABSENT_EVERY_MS`.
const SKILLS_EVERY_MS: u64 = 10 * 60_000;
const _: () = assert!(skills::ABSENT_EVERY_MS < SKILLS_EVERY_MS && skills::ABSENT_EVERY_MS >= 10_000, "no skills fragment is looked for sooner, never in a loop");
/// SIGTERM: children are told, then the boot is gone within this.
const STOP_MS_MAX: u64 = 2_500;
/// Ending the previous start (`end_previous_life`: its leases cleared, its
/// cut turns closed), then the stored prompts' refresh when their inputs
/// changed (`refresh_stored_prompts`), are each waited for at most this
/// long before the gateway starts; each takes about half a second.
const END_PREVIOUS_LIFE_MS_MAX: u64 = 30_000;
/// Bot Mode's hook in a profile, as images before route A linked it (to
/// `/opt/fragment/hooks/fragment-bot-chat`, which this image does not hold).
const OLD_HOOK: &str = "hooks/fragment-bot-chat";
/// The bridge is restarted at most this many times before the boot fails.
const BRIDGE_RESTARTS_MAX: u32 = 10;
/// Readahead reads at most this many files.
const READAHEAD_FILES_MAX: usize = 5_000;
/// `claude-warm` reads at most this much of Claude Code's program (one
/// version: about 230–300 MB), in this many parts at once: each a
/// sequential read the disk's daemon follows on its own, as many as it
/// fetches ahead at once (FPAC v0.1.4's AHEAD_WINDOWS_MAX).
const CLAUDE_WARM_BYTES_MAX: u64 = 1 << 30;
const CLAUDE_WARM_PARTS: u64 = 4;
/// The computer's agents are read again this often while awake: one
/// assigned meanwhile has its profile, and is run, within about this
/// (docs/computers.md). One `GET /api/computer`, answered by the Computer
/// DO itself.
const AGENTS_EVERY_MS: u64 = 3_000;
/// The gateway's answer to a control verb is waited for this long (its
/// rescan waits up to 5 s on its own loop before answering `pending`).
const CONTROL_WAIT_MS: u64 = 8_000;
/// Under `RUN`: the bridge's ready file (the agents whose profiles are
/// written: its `ready.rs`), and its screens file (each of those agents'
/// own desktop: its `screens.rs`).
const READY_FILE: &str = "agents.json";
const SCREENS_FILE: &str = "screens.json";

const _: () = assert!(AGENTS_EVERY_MS >= 1_000 && AGENTS_EVERY_MS < SYNC_EVERY_MS, "agents are read often, and at most once a tick");

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

fn home() -> PathBuf {
    PathBuf::from(env("HERMES_HOME").unwrap_or_else(|| "/data/hermes".into()))
}

/// Claude Code's link in Hermes' home, naming the version it runs
/// (docs/computers.md, "Claude Code in our Hermes image").
fn claude_bin() -> PathBuf {
    home().join(".local/bin/claude")
}

fn fail(why: &str) -> ! {
    ev!("boot.failed", { "why": why });
    std::process::exit(1);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("pre-init") => pre_init(),
        Some("main") => tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("a runtime").block_on(boot_main()),
        Some("readahead") => readahead(),
        Some("claude-warm") => claude_warm(),
        Some("screen-start") => screen_start(args.get(2).map(String::as_str)),
        Some("build-info") => build_info(),
        Some("copy") => copy(&args[2..]),
        Some("check-restore") => check_restore(),
        Some("quick-check") => quick_check(&args[2..]),
        Some("sqlite-report") => sqlite_report(&args[2..]),
        Some("move") => move_step(&args[2..]),
        _ => fail("hermes-boot pre-init | main | readahead | claude-warm | screen-start | build-info | copy | check-restore | quick-check | sqlite-report | move"),
    }
}

// ---- the hold's copies (held.rs) ----

/// The exit that says what a start restored is unusable (the platform's
/// check, docs/computers.md: it then starts from the save before).
const UNUSABLE: i32 = 3;

/// `copy <staging> <db>…`, as the hermes user, under a hold: each database
/// copied by SQLite's online backup, then the manifest. Prints what it
/// copied (`{copies, bytes}`).
fn copy(args: &[String]) -> ! {
    let Some((staging, dbs)) = args.split_first() else { fail("copy <staging> <db>…") };
    let dbs: Vec<PathBuf> = dbs.iter().map(PathBuf::from).collect();
    match held::copy_all(&dbs, Path::new(staging)) {
        Ok(m) => {
            println!("{}", serde_json::json!({ "copies": m.copies.len(), "bytes": m.copies.iter().map(|c| c.bytes).sum::<u64>() }));
            std::process::exit(0);
        }
        Err(e) => {
            println!("{e}");
            std::process::exit(1);
        }
    }
}

/// `move copy|check --ms <bound>`, the image's `/usr/local/bin/computer-move`
/// (fragment_bridge::moving): run by the platform as root at a sleep that
/// moves the computer onto a disk. The last hold's copies of its databases
/// go where `check-restore` would put them back (each live file and its
/// sidecars, which the save left out, never copied), and the staging
/// itself never moves: the disk starts as a restore of that save would.
fn move_step(args: &[String]) -> ! {
    match held::move_puts(Path::new(held::DATA), Path::new(held::STAGING)) {
        Ok((puts, skip)) => fragment_bridge::moving::main(args, &skip, &puts),
        // a database kept live this hold: a later sleep's hold copies it
        Err(e @ held::HeldError::Copy { .. }) if args.first().is_some_and(|a| a == "copy") => fragment_bridge::moving::waits(&e.to_string()),
        Err(e) => {
            println!("{}", serde_json::json!({ "move": "failed", "why": format!("the held copies: {e}") }));
            std::process::exit(1);
        }
    }
}

/// `check-restore`, the image's `/usr/local/bin/computer-check`: run by the
/// platform as root after it restores `/data`, before the gate opens. The
/// last hold's copies go back in place, then every database is checked as
/// the hermes user. Exits 0 when all is whole, `UNUSABLE` when the save is
/// not, 1 when the check itself failed.
fn check_restore() -> ! {
    let t = Instant::now();
    let put = match held::put_back(Path::new(held::DATA), Path::new(held::STAGING)) {
        Ok(put) => put,
        Err(e @ held::HeldError::Manifest(_)) => {
            println!("{e}");
            std::process::exit(UNUSABLE);
        }
        Err(e) => {
            println!("{e}");
            std::process::exit(1);
        }
    };
    let dbs = held::databases(Path::new(held::DATA), &[Path::new(held::STAGING), Path::new(hermes::WORK), Path::new(held::SIMPLEX)]).unwrap_or_else(|e| {
        println!("{e}");
        std::process::exit(1)
    });
    let code = if dbs.is_empty() {
        0
    } else {
        // as the hermes user: opening a database makes its -wal and -shm as the opener's
        let status = Command::new("/command/s6-setuidgid").args(["hermes", &format!("{OPT}/bin/hermes-boot"), "quick-check"]).args(&dbs).status();
        match status {
            Ok(s) => s.code().unwrap_or(1),
            Err(e) => {
                println!("quick-check: {e}");
                1
            }
        }
    };
    ev!("restore.checked", { "putBack": put.len(), "databases": dbs.len(), "code": code, "ms": t.elapsed().as_millis() as u64 });
    std::process::exit(code);
}

/// `quick-check <db>…`: `PRAGMA quick_check` on each; `UNUSABLE` and why
/// for the first that fails.
fn quick_check(args: &[String]) -> ! {
    let dbs: Vec<PathBuf> = args.iter().map(PathBuf::from).collect();
    match held::quick_check(&dbs) {
        Ok(()) => std::process::exit(0),
        Err(e) => {
            println!("{e}");
            std::process::exit(UNUSABLE);
        }
    }
}

/// `sqlite-report <root>`: every SQLite file under `root` (by its first
/// bytes), each with its `quick_check`, one JSON line each (the Docker
/// rung's measure of what a save tore).
fn sqlite_report(args: &[String]) -> ! {
    let Some(root) = args.first() else { fail("sqlite-report <root>") };
    let files = held::sqlite_files(Path::new(root)).unwrap_or_else(|e| fail(&e.to_string()));
    for f in files {
        let checked = held::quick_check(std::slice::from_ref(&f));
        println!("{}", serde_json::json!({ "path": f.display().to_string(), "ok": checked.is_ok(), "why": checked.err().map(|e| e.to_string()) }));
    }
    std::process::exit(0);
}

/// What pauses while the platform holds the computer: no new round of the
/// repo sync, the skills install or the agents' reads starts (`paused`),
/// and the hold's answer waits, a bounded while, for those under way
/// (`busy`).
#[derive(Default)]
struct Quiet {
    paused: std::sync::atomic::AtomicBool,
    busy: std::sync::atomic::AtomicUsize,
    /// The holds begun, counted at each one's start: a round that writes
    /// what a hold copies tells by it whether one began while it ran.
    holds: std::sync::atomic::AtomicU64,
}

impl Quiet {
    fn paused(&self) -> bool {
        self.paused.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn holds(&self) -> u64 {
        self.holds.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Paused for a hold (each poll of it says so again): a hold begun.
    fn pause(&self) {
        if !self.paused.swap(true, std::sync::atomic::Ordering::SeqCst) {
            self.holds.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }
}

/// One round under way, counted while it lives.
struct Busy(std::sync::Arc<Quiet>);

impl Busy {
    fn new(quiet: &std::sync::Arc<Quiet>) -> Busy {
        quiet.busy.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Busy(quiet.clone())
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        let before = self.0.busy.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        assert!(before > 0, "a round is counted once");
    }
}

/// The hold is looked at this often.
const HOLD_POLL_MS: u64 = 100;
/// Rounds under way are waited for this long at most: none writes a
/// database once the hold is asked (a skills round's prompt refresh,
/// which does, is skipped under a hold: `spawn_skills`), so the copy goes
/// on after it.
const QUIET_WAIT_MS: u64 = 8_000;
/// A copy is given this long (the platform waits 20 s for the answer).
const COPY_MS_MAX: u64 = 15_000;
/// A copy that failed is tried again no sooner (within the same hold).
const COPY_RETRY_MS: u64 = 5_000;

/// The image's answer to the platform's hold (held.rs): once its bridge
/// claims nothing (`BRIDGE_HELD`) and the rounds under way are done, each
/// database under `/data` is copied by SQLite's online backup into the
/// staging, as the hermes user, and `held` names the live files as what
/// the save leaves out. A copy that fails answers nothing: the platform
/// then saves the guest whole, not held. Until it answers, `unheld` says
/// what it waits on or why its copy failed, which the platform logs with
/// a hold that goes unanswered (docs/computers.md, "The hold"). Once the
/// hold goes (the save is done, or the sleep called off) the copies go
/// too. Looked at every `HOLD_POLL_MS`, for the boot's life.
async fn answer_holds(quiet: std::sync::Arc<Quiet>, ids: Option<(u32, u32)>) {
    let mut since: Option<Instant> = None;
    let mut failed_at: Option<Instant> = None;
    let mut said = Unheld::default();
    // bounded by the boot's life: one look per HOLD_POLL_MS
    loop {
        tokio::time::sleep(Duration::from_millis(HOLD_POLL_MS)).await;
        // to its end, as the bridge reads it: one whose removal was lost
        // holds no longer
        if !fragment_bridge::marker::held(Path::new(held::HOLD)) {
            if since.take().is_some() {
                quiet.paused.store(false, std::sync::atomic::Ordering::SeqCst);
                failed_at = None;
                said.say(None);
                if let Err(e) = held::clear_staging(Path::new(held::STAGING)) {
                    ev!("held.staging_failed", { "error": e.to_string() });
                }
            }
            continue;
        }
        let first = *since.get_or_insert_with(Instant::now);
        quiet.pause();
        // answered: the platform clears the answer before it holds again
        if Path::new(held::HELD).exists() || failed_at.is_some_and(|t| t.elapsed() < Duration::from_millis(COPY_RETRY_MS)) {
            continue;
        }
        if !Path::new(held::BRIDGE_HELD).exists() {
            said.say(Some("waiting for the bridge's answer: a claim of a turn is in flight".into()));
            continue;
        }
        let busy = quiet.busy.load(std::sync::atomic::Ordering::SeqCst);
        if busy > 0 && first.elapsed() <= Duration::from_millis(QUIET_WAIT_MS) {
            said.say(Some(format!("waiting for {busy} rounds under way (the repo sync, the skills install, the agents' read), at most {QUIET_WAIT_MS} ms")));
            continue;
        }
        said.say(Some("copying the databases".into()));
        let t = Instant::now();
        match copy_databases(ids).await {
            Ok(Copies { manifest, unnamed, locked }) => {
                said.say(None);
                match write_answer(&manifest) {
                    Ok(()) => ev!("held", {
                        "copied": manifest.copies.len(),
                        "bytes": manifest.copies.iter().map(|c| c.bytes).sum::<u64>(),
                        "unnamed": unnamed,
                        "locked": locked,
                        "ms": t.elapsed().as_millis() as u64,
                        "sinceHoldMs": first.elapsed().as_millis() as u64
                    }),
                    Err(e) => {
                        failed_at = Some(Instant::now());
                        said.say(Some(format!("its answer was not written: {e}")));
                        ev!("held.failed", { "error": e.to_string() });
                    }
                }
            }
            Err(why) => {
                failed_at = Some(Instant::now());
                said.say(Some(format!("the copy failed, so no answer (tried again in {COPY_RETRY_MS} ms): {why}")));
                ev!("held.refused", { "why": why, "ms": t.elapsed().as_millis() as u64 });
            }
        }
    }
}

/// What `unheld` says now (held.rs `UNHELD`): written whole when it
/// changes, at most `held::UNHELD_MAX_BYTES`, removed when there is
/// nothing to say.
#[derive(Default)]
struct Unheld(Option<String>);

impl Unheld {
    fn say(&mut self, why: Option<String>) {
        let why = why.map(|w| held::cut(&w, held::UNHELD_MAX_BYTES).to_string());
        // said already, unless a new hold's mark cleared it meanwhile
        if why == self.0 && (why.is_none() || Path::new(held::UNHELD).exists()) {
            return;
        }
        let tmp = format!("{}.tmp", held::UNHELD);
        let done = match &why {
            Some(w) => std::fs::write(&tmp, w).and_then(|()| std::fs::rename(&tmp, held::UNHELD)),
            None => std::fs::remove_file(held::UNHELD).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }),
        };
        if let Err(e) = done {
            ev!("held.unheld_failed", { "error": e.to_string() });
        }
        self.0 = why;
    }
}

/// What one hold copied: the manifest, and the databases it kept hot, as
/// the save keeps any other file (`unnamed`: named by no pattern the
/// platform takes; `locked`: held locked by their owner through the copy).
struct Copies {
    manifest: held::Manifest,
    unnamed: Vec<String>,
    locked: Vec<String>,
}

/// Every database under `/data` the answer can name, copied into a
/// staging made anew, as the hermes user.
async fn copy_databases(ids: Option<(u32, u32)>) -> Result<Copies, String> {
    let (data, staging) = (Path::new(held::DATA), Path::new(held::STAGING));
    let found = held::databases(data, &[staging, Path::new(hermes::WORK), Path::new(held::SIMPLEX)]).map_err(|e| e.to_string())?;
    let (dbs, unnamed): (Vec<PathBuf>, Vec<PathBuf>) = found.into_iter().partition(|db| held::nameable(data, db));
    held::make_staging(staging, ids).map_err(|e| e.to_string())?;
    let run = tokio::process::Command::new("/command/s6-setuidgid").args(["hermes", &format!("{OPT}/bin/hermes-boot"), "copy"]).arg(staging).args(&dbs).kill_on_drop(true).output();
    let out = tokio::time::timeout(Duration::from_millis(COPY_MS_MAX), run).await.map_err(|_| format!("no copy within {COPY_MS_MAX} ms"))?.map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stdout).trim().chars().take(300).collect());
    }
    let manifest = held::read_manifest(data, staging).map_err(|e| e.to_string())?.ok_or("the copy wrote no manifest")?;
    let copied: std::collections::BTreeSet<&str> = manifest.copies.iter().map(|c| c.path.as_str()).collect();
    assert!(copied.len() == manifest.copies.len() && manifest.copies.iter().all(|c| dbs.iter().any(|d| d.as_os_str() == c.path.as_str())), "a manifest names each database it was asked for at most once");
    let locked = dbs.iter().map(|d| d.display().to_string()).filter(|d| !copied.contains(d.as_str())).collect();
    Ok(Copies { manifest, unnamed: unnamed.iter().map(|p| p.display().to_string()).collect(), locked })
}

/// `held`, whole: exactly what was copied, which the save leaves out.
fn write_answer(manifest: &held::Manifest) -> std::io::Result<()> {
    let tmp = format!("{}.tmp", held::HELD);
    std::fs::write(&tmp, held::answer_with_caches(Path::new(held::DATA), &manifest.copies))?;
    std::fs::rename(&tmp, held::HELD)
}

// ---- pre-init: before s6, before the restore ----

fn pre_init() -> ! {
    let t0 = Instant::now();
    ev!("boot.pre_init");
    // The platform's names pinned first, with no lookup (FIN-1065): before
    // the disk's daemon, the restore and Hermes look one up; then checked
    // against the runtime's own answer beside the boot, past its exec of s6
    if fragment_bridge::hosts::pin_from_env().is_some() {
        let _ = Command::new(format!("{OPT}/bin/fragment-bridge")).arg("pin-check").spawn();
    }
    let _ = std::fs::remove_dir_all(RUN);
    std::fs::create_dir_all(RUN).unwrap_or_else(|e| fail(&format!("{RUN}: {e}")));
    // A disk's mount first, beside everything else here (docs/computers.md,
    // "A disk"): nothing reads /data before it is waited for, below
    let disk = fragment_bridge::disk::wanted().then(|| fragment_bridge::disk::start().unwrap_or_else(|e| fail(&format!("its disk: {e}"))));
    // What Hermes would guess from whether it sees a container, the same
    // on every runtime (hermes::RUNTIME_ENV); s6 hands it on to `main`.
    for (name, value) in hermes::RUNTIME_ENV {
        std::env::set_var(name, value);
    }
    // Warm the gateway's files on the second CPU, and start its imports, while
    // the platform restores /data (S3b: -0.2 s and -0.9 s).
    let _ = Command::new(format!("{OPT}/bin/hermes-boot")).arg("readahead").spawn();
    let home = home();
    // Hermes' imports check its home: it exists, and is Hermes', before them
    // (a restore pending replaces it; stage2 settles its ownership after).
    let _ = std::fs::create_dir_all(&home);
    chown(&home, hermes_ids());
    let preload = Command::new("/command/s6-setuidgid")
        .args(["hermes", "/opt/hermes/.venv/bin/python", &format!("{OPT}/preload.py")])
        .env("HOME", &home)
        .env("HERMES_HOME", &home)
        .env("FRAGMENT_RUN", RUN)
        .current_dir("/")
        .spawn();
    match preload {
        Ok(child) => {
            let _ = std::fs::write(format!("{RUN}/preload.pid"), child.id().to_string());
        }
        Err(e) => ev!("boot.preload_failed", { "error": e.to_string() }),
    }
    // The relay's secret: fresh each boot, shared by the bridge and Hermes only.
    let secret = random_hex(32);
    write_private(&format!("{RUN}/relay.secret"), &secret);
    if env("RESTORE_PENDING").as_deref() == Some("1") {
        let gate = Instant::now();
        // bounded by GATE_MS_MAX
        while !Path::new("/run/computer/restored").exists() {
            if gate.elapsed() > Duration::from_millis(GATE_MS_MAX) {
                fail("the restore marker never came");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        ev!("boot.gate_open", { "waitedMs": gate.elapsed().as_millis() as u64 });
    }
    if let Some(mounting) = disk {
        mount_disk(mounting, &home);
    }
    // What the last hold copied goes back before anything opens a database
    // (the gateway waits for go): after a restore the platform's check has
    // done it already; from a snapshot it is done here, so both wakes leave
    // the same /data.
    // on a disk, its live databases are never older than a copy: none goes back
    match held::put_back_on(fragment_bridge::disk::wanted(), Path::new(held::DATA), Path::new(held::STAGING)) {
        Ok(put) if put.is_empty() => {}
        Ok(put) => ev!("boot.put_back", { "databases": put.len() }),
        Err(e) => ev!("boot.put_back_failed", { "error": e.to_string() }),
    }
    ev!("boot.init", { "ms": t0.elapsed().as_millis() as u64 });
    let err = Command::new("/init").args(["/command/with-contenv", &format!("{OPT}/bin/hermes-boot"), "main"]).exec();
    fail(&format!("exec /init: {err}"));
}

/// Waits for its disk's mount (`fragment_bridge::disk`), then makes its
/// home on it, Hermes' (the one made above is the image's, under the
/// mount). A head that will not open is said to the platform, which
/// destroys this start and starts again from the head before it; any other
/// failure fails the boot.
fn mount_disk(mounting: fragment_bridge::disk::Mounting, home: &Path) {
    use fragment_bridge::disk::Unmounted;
    match mounting.wait() {
        Ok(m) => ev!("boot.disk_mounted", { "ms": m.ms, "misses": m.misses }),
        Err(e @ (Unmounted::Unusable(_) | Unmounted::Blank(_) | Unmounted::Unmountable(_))) => {
            let (why, blank, unmountable) = match e {
                Unmounted::Blank(why) => (why, true, false),
                Unmounted::Unmountable(why) => (why, false, true),
                Unmounted::Unusable(why) | Unmounted::Failed(why) => (why, false, false),
            };
            ev!("boot.disk_unusable", { "why": why, "blank": blank, "unmountable": unmountable });
            let told = Api::new(fragment_bridge::disk::ROUTE).map_err(|e| e.to_string()).and_then(|api| {
                let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
                rt.block_on(api.disk_unusable(&why, blank, unmountable)).map_err(|e| e.to_string())
            });
            match told {
                // its start destroys it (`disk::TOLD_WAIT_MS`)
                Ok(true) => std::thread::sleep(Duration::from_millis(fragment_bridge::disk::TOLD_WAIT_MS)),
                Ok(false) => ev!("boot.disk_unusable_untold", { "error": "not taken: this life is not the one running" }),
                Err(e) => ev!("boot.disk_unusable_untold", { "error": e }),
            }
            std::process::exit(UNUSABLE);
        }
        Err(Unmounted::Failed(why)) => fail(&format!("its disk: {why}")),
    }
    let _ = std::fs::create_dir_all(home);
    chown(home, hermes_ids());
}

fn random_hex(bytes: usize) -> String {
    use std::io::Read;
    let mut buf = vec![0u8; bytes];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut buf)).unwrap_or_else(|e| fail(&format!("/dev/urandom: {e}")));
    fragment_bridge::records::hex(&buf)
}

fn write_private(path: &str, text: &str) {
    std::fs::write(path, text).unwrap_or_else(|e| fail(&format!("{path}: {e}")));
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}

fn readahead() -> ! {
    let Ok(list) = std::fs::read_to_string(format!("{OPT}/readahead.list")) else { std::process::exit(0) };
    let mut buf = vec![0u8; 1 << 16];
    for path in list.lines().take(READAHEAD_FILES_MAX) {
        use std::io::Read;
        if let Ok(mut f) = std::fs::File::open(path) {
            // bounded by the file
            while matches!(f.read(&mut buf), Ok(n) if n > 0) {}
        }
    }
    std::process::exit(0);
}

/// Claude Code's program, the version its link names, read once as the
/// bridge starts (`boot_main`, on a disk, for a Claude agent), as Hermes'
/// user. Its first start after a wake otherwise reads it off the disk a
/// miss at a time (4–8 s on preview). Read in order, in parts at once, the
/// disk's daemon fetches it ahead on many connections into its cache, on
/// this container's own disk, and the agent's first turn waits only for
/// what has not come yet. It starts with the bridge, which runs a Claude
/// agent beside Hermes' own steps (`boot_main`), and no sooner: the reads
/// the bridge waits on would wait on it. Nothing installed, nothing read; a
/// version it updates to while awake was written here, so it is local too.
fn claude_warm() -> ! {
    match warm(&claude_bin(), CLAUDE_WARM_BYTES_MAX, CLAUDE_WARM_PARTS) {
        Ok(None) => {}
        Ok(Some(w)) => ev!("claude.warmed", { "version": w.version, "bytes": w.bytes, "ms": w.ms }),
        Err(e) => ev!("claude.warm_failed", { "error": e }),
    }
    std::process::exit(0);
}

/// What `warm` read: the version its link names (its file's name), how
/// much, and how long it took.
#[derive(Debug)]
struct Warmed {
    version: Option<String>,
    bytes: u64,
    ms: u64,
}

/// Reads the regular file `link` names, at most its first `max` bytes, in
/// `parts` (at least one) contiguous parts at once, and keeps none of it.
/// None when there is no such file.
fn warm(link: &Path, max: u64, parts: u64) -> Result<Option<Warmed>, String> {
    use std::os::unix::fs::{FileExt, OpenOptionsExt};
    let t = Instant::now();
    let said = |e: std::io::Error| format!("{}: {e}", link.display());
    // opened without waiting (a pipe's open would wait for a writer), then
    // looked at: what is read is what was looked at, whatever the link
    // names by then
    let f = match std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(link) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        r => r.map_err(said)?,
    };
    let m = f.metadata().map_err(said)?;
    if !m.is_file() {
        return Err(format!("{}: not a file", link.display()));
    }
    let version = std::fs::read_link(link).ok().and_then(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_string));
    let len = m.len().min(max);
    let each = len.div_ceil(parts.max(1)).max(1);
    let read = std::thread::scope(|s| {
        let readers: Vec<_> = (0..len)
            .step_by(each as usize)
            .map(|from| {
                let f = &f;
                s.spawn(move || -> std::io::Result<u64> {
                    let (mut at, to) = (from, (from + each).min(len));
                    let mut buf = vec![0u8; 1 << 20];
                    // bounded by `to`
                    while at < to {
                        let want = ((to - at) as usize).min(buf.len());
                        match f.read_at(&mut buf[..want], at) {
                            Ok(0) => break,
                            Ok(n) => at += n as u64,
                            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                            Err(e) => return Err(e),
                        }
                    }
                    Ok(at - from)
                })
            })
            .collect();
        readers.into_iter().map(|r| r.join().unwrap_or_else(|_| Err(std::io::Error::other("a reader panicked")))).sum::<std::io::Result<u64>>()
    });
    let bytes = read.map_err(said)?;
    Ok(Some(Warmed { version, bytes, ms: t.elapsed().as_millis() as u64 }))
}

/// Starts `claude-warm` as Hermes' user, waited for off the boot's path.
fn spawn_claude_warm() {
    let warm = tokio::process::Command::new("/command/s6-setuidgid").args(["hermes", &format!("{OPT}/bin/hermes-boot"), "claude-warm"]).spawn();
    match warm {
        Ok(mut child) => {
            tokio::spawn(async move { child.wait().await });
        }
        Err(e) => ev!("claude.warm_failed", { "error": e.to_string() }),
    }
}

/// An agent's desktop, as a viewer that finds its screen down asks for it
/// (the bridge runs this, the agent's fragment last, at most once a minute
/// while it stays down): only an agent the ready file names, whose profile
/// is whole.
fn screen_start(agent: Option<&str>) -> ! {
    let Some(agent) = agent else { fail("screen-start <agent fragment>") };
    let ready = std::fs::read(format!("{RUN}/{READY_FILE}")).map_err(|e| e.to_string()).and_then(|b| fragment_bridge::ready::parse(&b));
    match ready {
        Ok(ready) if ready.agents.contains(agent) => {}
        Ok(_) => fail(&format!("no desktop to start: {agent} is no agent of this computer's")),
        Err(e) => fail(&format!("no desktop to start: the ready file does not read: {e}")),
    }
    let home = home();
    let profile = wire::profile(agent);
    ev!("screen.start", { "agent": agent, "profile": profile });
    let err = Command::new("/command/s6-setuidgid")
        .args(["hermes", "/opt/hermes/.venv/bin/hermes", "-p", &profile, "computer-use", "screen", "start"])
        .env("HOME", &home)
        .env("HERMES_HOME", &home)
        .exec();
    fail(&format!("exec hermes computer-use: {err}"));
}

/// At image build: what the boot reads instead of finding it each time, and
/// the platform skill (skills.rs), from the image's own `fragment` CLI.
fn build_info() -> ! {
    desktop::front_tabs(Path::new("/opt/hermes")).unwrap_or_else(|e| fail(&e));
    let plugins = hermes::lean_plugins(Path::new("/opt/hermes/plugins"));
    std::fs::write(format!("{OPT}/lean-plugins.txt"), plugins.join("\n")).unwrap_or_else(|e| fail(&e.to_string()));
    // The desktop image already contains regular distro Chromium. Its PM
    // marker names Chrome for Testing, which is not our desktop default.
    let full = PathBuf::from(hermes::SYSTEM_CHROMIUM);
    let runs = std::fs::metadata(&full).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if !full.is_absolute() || !runs {
        fail(&format!("the image has no regular Chromium that runs: {full:?}"));
    }
    std::fs::write(hermes::CHROMIUM, hermes::chromium_script(&full)).unwrap_or_else(|e| fail(&format!("{}: {e}", hermes::CHROMIUM)));
    std::fs::set_permissions(hermes::CHROMIUM, std::fs::Permissions::from_mode(0o755)).unwrap_or_else(|e| fail(&format!("{}: {e}", hermes::CHROMIUM)));
    // every distro Chromium's headless throwaway profile in /tmp, however started
    let launcher = std::fs::read_to_string(&full).unwrap_or_else(|e| fail(&format!("{full:?}: {e}")));
    if !hermes::launcher_sources_hooks(&launcher) {
        fail(&format!("{full:?} no longer sources /etc/chromium.d: {} would not run", hermes::CHROMIUM_HOOK));
    }
    std::fs::write(hermes::CHROMIUM_HOOK, hermes::chromium_hook()).unwrap_or_else(|e| fail(&format!("{}: {e}", hermes::CHROMIUM_HOOK)));
    std::fs::set_permissions(hermes::CHROMIUM_HOOK, std::fs::Permissions::from_mode(0o644)).unwrap_or_else(|e| fail(&format!("{}: {e}", hermes::CHROMIUM_HOOK)));
    let cli = Command::new(FRAGMENT_CLI).arg("skill").output().unwrap_or_else(|e| fail(&format!("{FRAGMENT_CLI} skill: {e}")));
    if !cli.status.success() {
        fail(&format!("{FRAGMENT_CLI} skill: {}", String::from_utf8_lossy(&cli.stderr)));
    }
    let skill = skills::platform_skill(&String::from_utf8_lossy(&cli.stdout)).unwrap_or_else(|e| fail(&e));
    skills::write_platform_skill(Path::new(skills::PLATFORM_DIR), &skill).unwrap_or_else(|e| fail(&format!("{}: {e}", skills::PLATFORM_DIR)));
    for dir in [skills::PLATFORM_DIR, skills::BUNDLED_DIR] {
        skills::check_references(Path::new(dir)).unwrap_or_else(|e| fail(&format!("{dir}: {e}")));
    }
    println!("{} plugins disabled; Chromium {full:?} as {}; the platform skill, {} bytes", plugins.len(), hermes::CHROMIUM, skill.len());
    std::process::exit(0);
}

// ---- main: under s6, after its setup ----

/// The hermes user's uid and gid (the image's stage2 may have remapped them).
fn hermes_ids() -> Option<(u32, u32)> {
    let passwd = std::fs::read_to_string("/etc/passwd").ok()?;
    let line = passwd.lines().find(|l| l.starts_with("hermes:"))?;
    let f: Vec<&str> = line.split(':').collect();
    Some((f.get(2)?.parse().ok()?, f.get(3)?.parse().ok()?))
}

fn chown(path: &Path, ids: Option<(u32, u32)>) {
    let Some((uid, gid)) = ids else { return };
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()) else { return };
    // SAFETY: a valid NUL-terminated path; lchown never follows a link.
    unsafe {
        libc::lchown(c.as_ptr(), uid, gid);
    }
}

fn signal(pid: u32, sig: libc::c_int) {
    // SAFETY: kill(2) on a pid this boot started (or read from its own file).
    unsafe {
        libc::kill(pid as libc::pid_t, sig);
    }
}

fn alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists() && !std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| s.split_whitespace().nth(2) == Some("Z"))
}

/// Appends the interception CA to the system bundle once it appears, never
/// rebuilding the store (S3b: `update-ca-certificates` is 0.7 s), and never
/// twice (a snapshot carries the last boot's bundle); and names it in the
/// browser's policy (`hermes::CHROMIUM_CA_POLICY`), written each boot, as
/// a container's CA is its own.
fn trust_ca() {
    std::thread::spawn(|| {
        let t = Instant::now();
        // bounded by CA_WAIT_MS
        while t.elapsed() < Duration::from_millis(CA_WAIT_MS) {
            if let Ok(pem) = std::fs::read_to_string(CA) {
                let policy = Path::new(hermes::CHROMIUM_CA_POLICY);
                let browser = hermes::chromium_ca_policy(&pem).is_some_and(|p| policy.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) && std::fs::write(policy, p).is_ok());
                let bundle = std::fs::read_to_string(CA_BUNDLE).unwrap_or_default();
                if !bundle.contains(pem.trim()) {
                    use std::io::Write;
                    let appended = std::fs::OpenOptions::new().append(true).open(CA_BUNDLE).and_then(|mut f| writeln!(f, "\n{}", pem.trim()));
                    ev!("boot.ca", { "appended": appended.is_ok(), "browser": browser, "ms": t.elapsed().as_millis() as u64 });
                } else {
                    ev!("boot.ca", { "appended": false, "already": true, "browser": browser });
                }
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        ev!("boot.ca", { "appended": false, "why": "no CA appeared" });
    });
}

/// Writes `text` to `path` whole, Hermes' (a temporary file renamed over
/// it): a gateway that reads it as it changes (a profile written while
/// Hermes runs) never sees half.
fn write_whole_checked(path: &Path, text: &str, ids: Option<(u32, u32)>) -> std::io::Result<()> {
    let tmp = path.with_extension("fragment-tmp");
    std::fs::write(&tmp, text)?;
    chown(&tmp, ids);
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

fn write_whole(path: &Path, text: &str, ids: Option<(u32, u32)>) {
    let _ = write_whole_checked(path, text, ids);
}

fn ready_path_in(run_dir: &Path) -> PathBuf {
    run_dir.join(READY_FILE)
}

/// Best-effort invalidation of a stale connections catalog when replacement
/// failed: unlinks it first, and if unlink also fails (e.g. a read-only
/// directory) truncates it in place so readers cannot resolve stale nicknames.
fn invalidate_connections_file(path: &Path) {
    if std::fs::remove_file(path).is_err() && path.exists() {
        let _ = std::fs::OpenOptions::new().write(true).truncate(true).open(path);
    }
}

/// An agent's credentials (docs/computers.md, "Connections and operator
/// keys"): its `.env`, which Hermes reads again at every turn, and its
/// terminal's credentials file, each written whole. Placeholders only: the
/// computer's swap fills them on the way to their providers.
///
/// Returns `true` when the connections catalog, `.env`, and `credentials.sh`
/// all refreshed cleanly. If refreshing `connections.json` fails, invalidates
/// any stale catalog file (unlink, else truncate) and clears
/// `FRAGMENT_CONNECTIONS_FILE` from `.env` and `credentials.sh`; callers also
/// drop the agent from `ready.json` (`FRAGMENT_READY_FILE`) so both new turns
/// and existing shells refuse explicit selection even if the profile filesystem
/// is completely read-only and the stale catalog remains readable.
fn write_credentials_in(a: &Agent, home: &Path, run_dir: &Path, ids: Option<(u32, u32)>) -> bool {
    let dir = hermes::profile_dir(home, &a.fragment);
    let connections = dir.join(hermes::CONNECTIONS_FILE);
    let ready = ready_path_in(run_dir);
    let (conn_ref, mut ok) = match write_whole_checked(&connections, &fragment_bridge::runtime::connections_json(a), ids) {
        Ok(()) => (Some(connections.as_path()), true),
        Err(e) => {
            ev!("profile.connections_failed", { "agent": a.fragment, "error": e.to_string() });
            invalidate_connections_file(&connections);
            (None, false)
        }
    };
    if let Err(e) = write_whole_checked(&dir.join(hermes::CREDENTIALS_FILE), &hermes::credentials_sh_at(a, conn_ref, Some(&ready)), ids) {
        ev!("profile.credentials_failed", { "agent": a.fragment, "file": hermes::CREDENTIALS_FILE, "error": e.to_string() });
        ok = false;
    }
    if let Err(e) = write_whole_checked(&dir.join(".env"), &hermes::profile_env_at(a, conn_ref, Some(&ready)), ids) {
        ev!("profile.credentials_failed", { "agent": a.fragment, "file": ".env", "error": e.to_string() });
        ok = false;
    }
    ok
}

fn write_credentials(a: &Agent, home: &Path, ids: Option<(u32, u32)>) -> bool {
    write_credentials_in(a, home, Path::new(RUN), ids)
}

/// An agent's work directory (`/data/work/<profile>`, the hermes user's:
/// its terminal's cwd), and its home, its temp files and its desktop
/// browser's profile in it, each linked from where Hermes keeps one in the
/// profile, so what its tools write is the work the computer saves on its
/// own (docs/computers.md, "Data and the restore gate"). A `home` or scratch that had
/// something in it is set aside, unmoved (`hermes::link_into_work`); a
/// browser profile that is a directory already stays where it is.
fn work_dirs(profile: &Path, a: &Agent, ids: Option<(u32, u32)>) {
    let work = hermes::work_dir(&a.fragment);
    let browser = hermes::browser_dir(&a.fragment);
    if let Err(e) = std::fs::create_dir_all(&browser) {
        ev!("profile.work_failed", { "agent": a.fragment, "error": e.to_string() });
        return;
    }
    chown(&work, ids);
    chown(&browser, ids);
    for (at, to) in [(hermes::PROFILE_HOME, hermes::home_dir(&a.fragment)), (hermes::PROFILE_SCRATCH, hermes::tmp_dir(&a.fragment))] {
        match hermes::link_into_work(profile, at, &to) {
            Ok(found) => {
                let link = profile.join(at);
                for p in [Some(to.as_path()), link.parent(), Some(link.as_path())].into_iter().flatten() {
                    chown(p, ids);
                }
                if let hermes::WorkLink::SetAside(aside) = found {
                    ev!("profile.set_aside", { "agent": a.fragment, "what": at, "to": aside.display().to_string() });
                }
            }
            Err(e) => ev!("profile.work_failed", { "agent": a.fragment, "error": format!("its {at}: {e}") }),
        }
    }
    let link = profile.join(hermes::BROWSER_PROFILE);
    if let Some(parent) = link.parent() {
        let _ = std::fs::create_dir_all(parent);
        chown(parent, ids);
    }
    match std::fs::symlink_metadata(&link) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => match std::os::unix::fs::symlink(&browser, &link) {
            Ok(()) => chown(&link, ids),
            Err(e) => ev!("profile.work_failed", { "agent": a.fragment, "error": e.to_string() }),
        },
        Ok(m) if m.file_type().is_symlink() => {}
        Ok(_) => ev!("profile.browser_kept", { "agent": a.fragment, "why": "its browser profile is a directory of the profile's already" }),
        Err(e) => ev!("profile.work_failed", { "agent": a.fragment, "error": e.to_string() }),
    }
}

/// One agent's profile: its directories, its config, its repo pulled. At a
/// boot for each agent, and while awake for each one assigned since
/// (`follow_agents`); Hermes reads it at the agent's first turn either way.
/// The config is written before `.env`, so the directory is a profile to
/// Hermes (an identity file) only once its config is whole.
#[allow(clippy::too_many_arguments)]
async fn write_profile(api: &Api, a: &Agent, home: &Path, ids: Option<(u32, u32)>, route: &hermes::Route, credential_env: &[String], team: &[hermes::Teammate], unsynced: &[dirty::DirtyCheckout]) -> bool {
    let t = Instant::now();
    let own = move |p: &Path| chown(p, ids);
    let dir = hermes::profile_dir(home, &a.fragment);
    let fresh = !dir.exists();
    // its `home` is a link into its work (work_dirs)
    for sub in hermes::PROFILE_DIRS.iter().filter(|s| **s != hermes::PROFILE_HOME) {
        let _ = std::fs::create_dir_all(dir.join(sub));
        chown(&dir.join(sub), ids);
    }
    chown(&dir, ids);
    work_dirs(&dir, a, ids);
    // Which agent this profile is: what retiring it later reads.
    let _ = std::fs::write(dir.join(".fragment-agent"), &a.fragment);
    let face = read_face(api, a).await;
    let main = write_config(api, a, &dir, ids, route, credential_env, &face, team, unsynced).await;
    // who the agent is and its credentials, for Hermes and its terminal (the
    // fragment CLI, the skills' helpers, any SDK): written whole each time,
    // after the config
    let credentials_ok = write_credentials(a, home, ids);
    let synced = sync::round(api, a, &[sync::Place::hermes(&dir)], &own).await;
    // its identity (its title, its role else its job's first line: bots.rs)
    write_identity(a, &dir, ids, &face);
    // Bot Mode's hook, linked by images before route A, links to nothing now
    if std::fs::symlink_metadata(dir.join(OLD_HOOK)).is_ok_and(|m| m.file_type().is_symlink()) {
        let _ = std::fs::remove_file(dir.join(OLD_HOOK));
    }
    match synced {
        Ok(d) => ev!("profile.written", { "agent": a.fragment, "profile": wire::profile(&a.fragment), "fresh": fresh, "model": main.map(|m| m.name()), "pulled": d.pulled, "pushed": d.pushed, "conflicts": d.conflicts, "ms": t.elapsed().as_millis() as u64 }),
        Err(e) => ev!("profile.written", { "agent": a.fragment, "fresh": fresh, "syncError": e.to_string(), "ms": t.elapsed().as_millis() as u64 }),
    }
    credentials_ok
}

/// A Hermes agent whose profile was written while the gateway runs (one
/// assigned, or switched back to Hermes) is ready for Hermes once the
/// running gateway serves it: a turn relayed before is refused
/// (`profile_mismatch`) and acknowledged, so lost. The gateway's answer to
/// `rescan-profiles` (the one `follow_agents` asks as it writes the
/// profile, and those asked here) lists, pending or not, the profiles it
/// serves now, never a past launch's. Here it is asked again only while
/// one waits, one ask at a time, at most every `SERVE_ASK_EVERY_MS` (a
/// pending rescan runs on in the gateway, which rescans as often on its
/// own). A start's profiles, written before it starts, are ready at once.
fn serve_check(home: &Path, agents: &[Agent], restoring: &Restoring) {
    let mut r = restoring.lock().expect("the restores are never poisoned");
    let waiting: Vec<Agent> = agents::hermes(agents).into_iter().filter(|a| !r.done.contains(&agents::restored_key(a))).collect();
    if r.serving || waiting.is_empty() || r.asked.is_some_and(|t| t.elapsed() < Duration::from_millis(SERVE_ASK_EVERY_MS)) {
        return;
    }
    (r.serving, r.asked) = (true, Some(Instant::now()));
    let (home, restoring) = (home.to_path_buf(), restoring.clone());
    tokio::spawn(async move {
        let answer = ask_gateway(&home, "rescan-profiles").await;
        restoring.lock().expect("the restores are never poisoned").serving = false;
        if let Ok(answer) = answer {
            served(&answer, &waiting, &restoring);
        }
    });
}

/// How often the gateway is asked again for the profiles it serves while a
/// Hermes agent waits for its own (`serve_check`): Hermes' own rescan's.
const SERVE_ASK_EVERY_MS: u64 = 30_000;

/// Each of `agents` whose profile the gateway's `rescan-profiles` answer
/// lists as served: ready for Hermes.
fn served(answer: &serde_json::Value, agents: &[Agent], restoring: &Restoring) {
    let served: Vec<&str> = answer["served_profiles"].as_array().map(|l| l.iter().filter_map(|p| p.as_str()).collect()).unwrap_or_default();
    let mut r = restoring.lock().expect("the restores are never poisoned");
    for a in agents.iter().filter(|a| agents::of_hermes(a) && served.contains(&wire::profile(&a.fragment).as_str())) {
        if r.done.insert(agents::restored_key(a)) {
            ev!("profile.served", { "agent": a.fragment });
        }
    }
}

/// One sync of an agent's own files with its agent fragment, where its
/// runtime keeps them (agents.rs, `places`): said when it did something.
/// None: it failed, and said so.
async fn sync_own(api: &Api, a: &Agent, home: &Path, own: &(dyn Fn(&Path) + Sync)) -> Option<sync::Done> {
    let places = agents::places(a, home);
    if places.is_empty() {
        return Some(sync::Done::default());
    }
    match sync::round(api, a, &places, own).await {
        Ok(d) => {
            if d != sync::Done::default() {
                ev!("sync.round", { "agent": a.fragment, "pulled": d.pulled, "pushed": d.pushed, "conflicts": d.conflicts, "deleted": d.deleted });
            }
            Some(d)
        }
        Err(e) => {
            ev!("sync.failed", { "agent": a.fragment, "error": e.to_string() });
            None
        }
    }
}

/// The restores of agents' own files (`restore`): those done, by (fragment,
/// runtime), and the one under way for each agent, by its fragment.
#[derive(Default)]
struct Restores {
    done: agents::Restored,
    running: BTreeMap<String, Running>,
    /// An ask of the gateway for the profiles it serves under way
    /// (`serve_check`), and when the last was asked.
    serving: bool,
    asked: Option<Instant>,
}

/// A restore under way: for which runtime, and whether its assignment
/// changed since it began (it then makes the agent ready for none).
struct Running {
    runtime: String,
    stale: bool,
}

type Restoring = std::sync::Arc<std::sync::Mutex<Restores>>;

/// A restore started for each agent of another runtime than Hermes' whose
/// own files are not restored for the runtime it names now (FIN-542): done
/// once its sync succeeds. One that failed is not, so it is ready for no
/// runtime (agents.rs, `ready_file`), and is tried again at the next read
/// of the computer's agents. An agent that left, or names another runtime,
/// is forgotten, and its restore under way makes it ready for none: back,
/// it is restored again once that one ended (one sync of an agent's files
/// at a time; none is cut short, so each ends with what it agreed saved).
/// Each runs on its own, a round under way for a hold (`Busy`; none starts
/// while held), so a slow one keeps no other agent waiting; a start waits
/// for them.
fn restore(api: &Api, agents: &[Agent], home: &Path, ids: Option<(u32, u32)>, quiet: &std::sync::Arc<Quiet>, restoring: &Restoring) -> Vec<tokio::task::JoinHandle<()>> {
    let mut r = restoring.lock().expect("the restores are never poisoned");
    let here = |(f, rt): &(String, String)| agents.iter().any(|a| &a.fragment == f && agents::runtime_of(a) == rt);
    r.done.retain(here);
    for (f, run) in r.running.iter_mut() {
        run.stale |= !here(&(f.clone(), run.runtime.clone()));
    }
    let mut started = Vec::new();
    for a in agents.iter().filter(|a| !agents::of_hermes(a)) {
        let key = agents::restored_key(a);
        if r.done.contains(&key) || r.running.contains_key(&a.fragment) {
            continue;
        }
        // counted before the hold is looked at: a hold begun since waits for it
        let busy = Busy::new(quiet);
        if quiet.paused() {
            break;
        }
        r.running.insert(a.fragment.clone(), Running { runtime: key.1.clone(), stale: false });
        let (api, a, home, restoring) = (api.clone(), a.clone(), home.to_path_buf(), restoring.clone());
        started.push(tokio::spawn(async move {
            let _busy = busy;
            let restored = sync_own(&api, &a, &home, &move |p: &Path| chown(p, ids)).await.is_some();
            let mut r = restoring.lock().expect("the restores are never poisoned");
            if r.running.remove(&a.fragment).is_some_and(|run| !run.stale) && restored {
                r.done.insert(key);
            }
        }));
    }
    started
}

/// An agent's agent fragment's title and role, its name and what it does
/// (docs/api.md, "An agent's name and picture"), as its status says them
/// now (none: it has none): read once for both files written from them,
/// its config (`write_config`) and its identity (`write_identity`).
/// Unread, it is said, and each file stays as it was, or, with none yet,
/// names the agent by its name on the computer.
async fn read_face(api: &Api, a: &Agent) -> Result<fragment_bridge::api::Face, ()> {
    api.face(&a.fragment, &a.fragment).await.map_err(|e| ev!("profile.title_unread", { "agent": a.fragment, "error": e.to_string() }))
}

/// An agent's profile config (`hermes::profile_config`), from its
/// `agent.json` as the platform answers for it now (the route it picked,
/// its own model where its credentials hold that provider's, and its
/// reasoning, `high` unless it names `low`, and its owner's home) and its
/// name (its `title`, which the config tells it at every turn, beside its
/// home), written only when it changed: Hermes reads it again at the
/// agent's next turn (a running turn keeps the prompt it started with) and
/// rebuilds the agent on a new model. A route the platform did not answer
/// for is said, and the config last written stays, its model with it:
/// never one the agent did not choose, but for a profile with no config
/// yet; a title unread keeps it the same way, and so does a view that
/// lists no routes (a cell older than the list, only after a rollback past
/// it: said, and a profile with no config yet gets none, so it has no model
/// until a view lists them). A route picked that the view
/// does not list runs on its default, said to the operator
/// (`profile.route_unknown`) and never to the agent. Answers the model it
/// names, or none if it was left as it was.
#[allow(clippy::too_many_arguments)]
async fn write_config(api: &Api, a: &Agent, dir: &Path, ids: Option<(u32, u32)>, route: &hermes::Route, credential_env: &[String], face: &Result<fragment_bridge::api::Face, ()>, team: &[hermes::Teammate], unsynced: &[dirty::DirtyCheckout]) -> Option<hermes::MainModel> {
    let config = dir.join("config.yaml");
    let answer = api.file(&a.fragment, &a.fragment, "agent.json", fragment_bridge::api::AGENT_JSON_MAX_BYTES).await;
    let picked = hermes::Picked::read(&answer).or_else(|| {
        ev!("profile.tier_unread", { "agent": a.fragment, "error": answer.as_ref().err().map(ToString::to_string), "configKept": config.exists() });
        (!config.exists()).then(hermes::Picked::default)
    })?;
    let Some(on) = route.on(&picked) else {
        ev!("profile.routes_unlisted", { "agent": a.fragment, "configKept": config.exists() });
        return None;
    };
    let (name, role) = match face {
        Ok(f) => (bots::name(a, f.title.as_deref()), f.role.as_deref().map(str::trim).filter(|r| !r.is_empty())),
        Err(()) if config.exists() => return None,
        Err(()) => (bots::name(a, None), None),
    };
    let own = answer.as_ref().ok().and_then(|b| hermes::OwnModel::of(b));
    let (main, unused) = hermes::MainModel::of(a, on, own.as_ref());
    let (main, deep_unused) = main.with_deep(a, answer.as_ref().ok().and_then(|b| hermes::OwnModel::deep_of(b)));
    let reasoning = main.reasoning(hermes::Reasoning::of(answer.as_ref().ok().map(|b| b.as_ref())));
    let home = fragment_bridge::api::Home::of(answer.as_ref().ok().map(|b| b.as_ref()));
    let text = hermes::profile_config_with_unsynced(a, name, role, home, team, unsynced, &main, reasoning, route, credential_env, &dir.join(hermes::CREDENTIALS_FILE));
    if std::fs::read_to_string(&config).ok().as_deref() != Some(text.as_str()) {
        write_whole(&config, &text, ids);
        if let (Some(own), Some(why)) = (&own, &unused) {
            ev!("profile.model_unused", { "agent": a.fragment, "provider": own.provider, "id": own.id, "why": why, "model": main.name() });
        }
        if let Some(why) = &deep_unused { ev!("profile.deep_unused", { "agent": a.fragment, "why": why, "fallback": "Fast" }); }
        if let Some(named) = picked.0.as_ref().filter(|n| **n != on.name) {
            ev!("profile.route_unknown", { "agent": a.fragment, "picked": named, "runs": on.name });
        }
        ev!("profile.model", { "agent": a.fragment, "model": main.name(), "reasoning": reasoning.name(), "home": format!("{home:?}").to_lowercase() });
    }
    Some(main)
}

/// An agent's identity (bots.rs, `profile_yaml`): its agent
/// fragment's title, its name everywhere (docs/api.md, "An agent's name and
/// picture"), as `read_face` read it, and its role there, else its job's
/// first line from its SOUL.md as the sync left it. Written when it changed: at its boot, as
/// a sync pulls its job, and as its owner or the agent renames it (read
/// again with its model, every `HERMES_BOOT_MODEL_MS`), nothing restarted:
/// Hermes reads `profile.yaml` again as it uses it. A title unread leaves
/// the file as it was, or, with none yet, names it by its name on the
/// computer.
fn write_identity(a: &Agent, dir: &Path, ids: Option<(u32, u32)>, face: &Result<fragment_bridge::api::Face, ()>) {
    let path = dir.join("profile.yaml");
    let (title, role) = match face {
        Ok(f) => (f.title.as_deref(), f.role.as_deref()),
        Err(()) if path.exists() => return,
        Err(()) => (None, None),
    };
    let soul = std::fs::read_to_string(dir.join("SOUL.md")).ok();
    let yaml = bots::profile_yaml(a, title, role, soul.as_deref());
    if std::fs::read_to_string(&path).ok().as_deref() != Some(yaml.as_str()) {
        write_whole(&path, &yaml, ids);
        ev!("profile.identity", { "agent": a.fragment, "title": title });
    }
}

/// The computer's agents as each other's teammates (hermes.rs,
/// `told_team`), with the faces read for it: each one's name (its title
/// as read now, else its name on the computer) and what it does (bots.rs,
/// `about`: its role, else its job's first line, from its SOUL.md as the
/// sync left it). Read again with each agent's model, every
/// `HERMES_BOOT_MODEL_MS`, so a rename, a new role or a new job reaches its
/// teammates' next turns.
async fn team_of(api: &Api, agents: &[Agent], home: &Path) -> (Vec<Result<fragment_bridge::api::Face, ()>>, Vec<hermes::Teammate>) {
    let faces = futures_util::future::join_all(agents.iter().map(|a| read_face(api, a))).await;
    let team = agents
        .iter()
        .zip(&faces)
        .map(|(a, f)| {
            let soul = std::fs::read_to_string(hermes::profile_dir(home, &a.fragment).join("SOUL.md")).ok();
            let f = f.as_ref().ok();
            let name = bots::name(a, f.and_then(|f| f.title.as_deref())).to_string();
            hermes::Teammate { name, fragment: a.fragment.clone(), role: bots::about(f.and_then(|f| f.role.as_deref()), soul.as_deref()) }
        })
        .collect();
    (faces, team)
}

/// Each agent's profile at a boot, all at once (each is a directory of its
/// own, and its reads are its own), and the profiles of agents that left
/// this computer retired: moved aside, never deleted. Only a boot retires
/// one: no Hermes runs yet that could be winding down a turn in it.
async fn profiles(api: &Api, agents: &[Agent], home: &Path, ids: Option<(u32, u32)>, route: &hermes::Route, credential_env: &[String], team: &[hermes::Teammate]) -> BTreeSet<String> {
    let profiles_root = home.join("profiles");
    let _ = std::fs::create_dir_all(&profiles_root);
    chown(&profiles_root, ids);
    let results = futures_util::future::join_all(agents.iter().map(|a| write_profile(api, a, home, ids, route, credential_env, team, &[]))).await;
    let failed: BTreeSet<String> = agents.iter().zip(results).filter(|(_, ok)| !*ok).map(|(a, _)| a.fragment.clone()).collect();
    if let Ok(entries) = std::fs::read_dir(&profiles_root) {
        for e in entries.filter_map(Result::ok) {
            let marker = std::fs::read_to_string(e.path().join(".fragment-agent")).unwrap_or_default();
            if !marker.is_empty() && !agents.iter().any(|a| a.fragment == marker) {
                let to = PathBuf::from("/data/hermes-retired").join(format!("{}-{}", e.file_name().to_string_lossy(), fragment_bridge::log::now_ms()));
                let _ = std::fs::create_dir_all("/data/hermes-retired");
                let moved = std::fs::rename(e.path(), &to);
                ev!("boot.profile_retired", { "agent": marker, "to": to.display().to_string(), "ok": moved.is_ok() });
            }
        }
    }
    failed
}

/// The bridge, which runs the agents the ready file names (its `ready.rs`)
/// and shows the screen's socket, whichever agents come and go: nothing
/// it is started with changes with them.
fn spawn_bridge(card_timeout_s: u64) -> Option<Child> {
    let mut c = Command::new(format!("{OPT}/bin/fragment-bridge"));
    c.arg("run")
        .env("BRIDGE_RUNTIME", "relay")
        .env("BRIDGE_RELAY_LISTEN", RELAY_LISTEN)
        .env("BRIDGE_RELAY_SECRET_FILE", format!("{RUN}/relay.secret"))
        .env("GATEWAY_RELAY_ID", GATEWAY_ID)
        .env("BRIDGE_STATE_DIR", "/data/bridge")
        // each agent's profile is its memory of its chats, where the bridge
        // keeps what it last handed it in each (the bridge's seen.rs)
        .env("BRIDGE_RELAY_HOME", home())
        // its answer to a hold is this image's to wait for: the platform's
        // `held` comes once Hermes' databases are copied too (held.rs)
        .env("BRIDGE_HELD", held::BRIDGE_HELD)
        // a card lives as long as Hermes waits on it
        .env("BRIDGE_PROMPT_TTL_MS", (card_timeout_s * 1000).to_string())
        .env("BRIDGE_AGENTS_FILE", format!("{RUN}/{READY_FILE}"))
        .env("BRIDGE_SCREEN_LISTEN", "0.0.0.0:6080")
        .env("BRIDGE_SCREEN_DIR", format!("{OPT}/screen"))
        // Each agent's screen is its own desktop (the screens file), started
        // for its first viewer (the agent's fragment is the start's last word).
        .env("BRIDGE_SCREENS_FILE", format!("{RUN}/{SCREENS_FILE}"))
        .env("BRIDGE_SCREEN_START", format!("{OPT}/bin/hermes-boot screen-start"))
        // SimpleX, for the agents their owners link (the bridge's
        // simplex/run.rs): the core the image carries. It runs only while
        // the computer is always on, and only for a linked agent.
        .env("BRIDGE_SIMPLEX_BIN", SIMPLEX_CHAT)
        // Claude Code, for the agents that name it, is the person's own
        // (docs/computers.md, "Claude Code"): installed in a terminal of an
        // agent's desktop, whose home is Hermes' (its gateway's), so it lands
        // in /data, on the image's PATH; run as Hermes' user, signed in as
        // the person signed in there. Until they install it, a turn says how.
        .env("BRIDGE_CLAUDE_BIN", claude_bin())
        .env("BRIDGE_CLAUDE_HOME", home())
        // The restore already happened: the bridge reads /data at once.
        .env_remove("RESTORE_PENDING");
    if let Some((uid, gid)) = hermes_ids() {
        c.env("BRIDGE_CLAUDE_USER", format!("{uid}:{gid}"));
    }
    match c.spawn() {
        Ok(child) => Some(child),
        Err(e) => {
            ev!("boot.bridge_failed", { "error": e.to_string() });
            None
        }
    }
}

/// The ready file's contents, excluding any Hermes agent whose credentials or
/// connections catalog failed to refresh so the bridge holds new turns and
/// existing shells (`FRAGMENT_READY_FILE`) refuse explicit selection until a
/// retry succeeds.
fn ready_file_for(agents: &[Agent], restored: &agents::Restored, failed_connections: &BTreeSet<String>) -> String {
    let mut effective = restored.clone();
    for fragment in failed_connections {
        effective.remove(&(fragment.clone(), fragment_bridge::runtime::DEFAULT.to_string()));
    }
    agents::ready_file(agents, &effective)
}

fn ready_needs_publish(agents: &[Agent], restored: &agents::Restored, failed_connections: &BTreeSet<String>, published_ready: Option<&str>) -> bool {
    published_ready != Some(ready_file_for(agents, restored, failed_connections).as_str())
}

/// The bridge's screens file (each of Hermes' agents' own desktop), then its
/// ready file (every agent it may run: agents.rs, `ready_file`): a screen is
/// named before its agent runs, and goes with it. Returns `Some(ready)` only
/// when the ready file was actually written to disk, so a failed publish is
/// retried on the next poll even when nothing else changed.
fn write_ready_in(run_dir: &Path, agents: &[Agent], restored: &agents::Restored, failed_connections: &BTreeSet<String>, home: &Path) -> Option<String> {
    write_whole(&run_dir.join(SCREENS_FILE), &desktop::screens_file(&agents::hermes(agents), home), None);
    publish_ready(run_dir, agents, restored, failed_connections)
}

/// The bridge's ready file alone, written whole: its text when it was.
fn publish_ready(run_dir: &Path, agents: &[Agent], restored: &agents::Restored, failed_connections: &BTreeSet<String>) -> Option<String> {
    let ready = ready_file_for(agents, restored, failed_connections);
    match write_whole_checked(&ready_path_in(run_dir), &ready, None) {
        Ok(()) => Some(ready),
        Err(e) => {
            ev!("agents.ready_failed", { "error": e.to_string() });
            None
        }
    }
}

fn write_ready(agents: &[Agent], restored: &agents::Restored, failed_connections: &BTreeSet<String>, home: &Path) -> Option<String> {
    write_ready_in(Path::new(RUN), agents, restored, failed_connections, home)
}

/// The chat each agent's route names (bots.rs, `profile_routes`): a chat
/// it is in (`route_chat`, from its own list, as the bridge lists what it
/// follows). Bounded: one list an agent, at most `AGENTS_MAX` of them,
/// asked all at once.
async fn route_chats(api: &Api, agents: &[Agent]) -> BTreeMap<String, String> {
    let lists = futures_util::future::join_all(agents.iter().map(|a| api.fragments(&a.fragment))).await;
    let mut routed = BTreeMap::new();
    for (a, list) in agents.iter().zip(lists) {
        match list {
            Ok(list) => {
                if let Some(chat) = bots::route_chat(&a.fragment, &list) {
                    routed.insert(a.fragment.clone(), chat);
                }
            }
            Err(e) => ev!("boot.route_unread", { "agent": a.fragment, "error": e.to_string() }),
        }
    }
    routed
}

/// Hermes' own stop of `agent`'s desktop, which refuses while a person
/// holds its lease, as the hermes user: its exit code and what it said.
async fn stop_desktop(agent: &str, home: &Path) -> Result<(i32, String), String> {
    let profile = wire::profile(agent);
    let run = tokio::process::Command::new("/command/s6-setuidgid")
        .args(["hermes", "/opt/hermes/.venv/bin/hermes", "-p", &profile, "computer-use", "screen", "stop"])
        .env("HOME", home)
        .env("HERMES_HOME", home)
        .current_dir("/")
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(Duration::from_millis(desktop::STOP_MS_MAX), run).await.map_err(|_| format!("no stop within {} ms", desktop::STOP_MS_MAX))?.map_err(|e| e.to_string())?;
    let said = String::from_utf8_lossy(&out.stdout).trim().chars().take(300).collect();
    Ok((out.status.code().unwrap_or(-1), said))
}

/// The agents whose desktop's stop is under way.
type Stopping = std::sync::Arc<std::sync::Mutex<std::collections::BTreeSet<String>>>;

/// Each running agent's desktop up and unused for `idle_ms` (desktop.rs)
/// stopped, one stop at a time per agent (`stopping`), off the boot's path.
fn stop_idle_desktops(agents: &[Agent], home: &Path, idle_ms: u64, stopping: &Stopping) {
    let now = std::time::SystemTime::now();
    for a in agents {
        let profile = hermes::profile_dir(home, &a.fragment);
        let (published, activity) = (desktop::mtime(&profile, desktop::PUBLISHED), desktop::mtime(&profile, desktop::ACTIVITY));
        if !desktop::due(published, activity, now, idle_ms) || !stopping.lock().expect("stopping").insert(a.fragment.clone()) {
            continue;
        }
        let idle = activity.or(published).and_then(|t| now.duration_since(t).ok()).map_or(0, |d| d.as_millis() as u64);
        let (agent, home, stopping) = (a.fragment.clone(), home.to_path_buf(), stopping.clone());
        tokio::spawn(async move {
            let t = Instant::now();
            // Its browser closes first, as a person closes it (its cookies
            // written), unless a person holds the desktop: Hermes' stop then
            // refuses, and the browser is theirs.
            if !desktop::held_by_a_person(&profile) {
                if let Some(closed) = desktop::close_browser(&profile, &hermes::browser_dir(&agent), Path::new("/proc")).await {
                    ev!("screen.browser_closed", { "agent": agent, "closed": closed, "ms": t.elapsed().as_millis() as u64 });
                }
            }
            match stop_desktop(&agent, &home).await {
                Ok((code, said)) => ev!("screen.idle_stopped", { "agent": agent, "idleMs": idle, "code": code, "said": said, "ms": t.elapsed().as_millis() as u64 }),
                Err(e) => ev!("screen.idle_stop_failed", { "agent": agent, "idleMs": idle, "error": e }),
            }
            stopping.lock().expect("stopping").remove(&agent);
        });
    }
}

/// The control socket of the gateway serving `home`, if it has one.
fn control_socket(home: &Path) -> Option<PathBuf> {
    let direct = home.join(hermes::CONTROL_SOCKET);
    if direct.exists() {
        return Some(direct);
    }
    let pointed = std::fs::read_to_string(home.join(hermes::CONTROL_POINTER)).ok().map(|p| PathBuf::from(p.trim()))?;
    pointed.exists().then_some(pointed)
}

/// Asks the gateway one control verb (Hermes' `gateway/control_socket.py`):
/// its result, within `CONTROL_WAIT_MS`.
async fn ask_gateway(home: &Path, verb: &str) -> Result<serde_json::Value, String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let path = control_socket(home).ok_or_else(|| "the gateway has no control socket yet".to_string())?;
    let ask = async {
        let mut s = tokio::net::UnixStream::connect(&path).await.map_err(|e| format!("{}: {e}", path.display()))?;
        s.write_all(hermes::control_request(verb).as_bytes()).await.map_err(|e| e.to_string())?;
        let mut answer = Vec::new();
        let mut chunk = [0u8; 8192];
        // bounded by CONTROL_ANSWER_MAX_BYTES (and the timeout around it)
        while !answer.contains(&b'\n') && answer.len() <= hermes::CONTROL_ANSWER_MAX_BYTES {
            let n = s.read(&mut chunk).await.map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            answer.extend_from_slice(&chunk[..n]);
        }
        hermes::control_answer(answer.split(|b| *b == b'\n').next().unwrap_or_default())
    };
    tokio::time::timeout(Duration::from_millis(CONTROL_WAIT_MS), ask).await.map_err(|_| format!("no answer to {verb} within {CONTROL_WAIT_MS} ms"))?
}

/// A change of the computer's agents while it is awake (agents.rs), carried
/// out with nothing restarted. `change` is of the agents Hermes runs: each
/// new one's profile is written, the gateway is asked to serve it
/// (`rescan-profiles`, as Hermes' own `profile create` asks), and then the
/// ready file names it, so the bridge hands it no turn before its profile is
/// whole. One Hermes no longer runs (it left, or names another runtime)
/// loses its screen; its profile waits for the next boot. The ready file
/// names `now`, every agent the bridge may run: one that left leaves it, so
/// the bridge stops at once.
/// Tracks which Hermes agents still need their credentials/connections files
/// rewritten after a prior write failed, and adds them into `change.credentials`
/// so the next poll retries them automatically.
fn retry_failed_connections(change: &mut agents::Change, now: &[Agent], failed: &mut BTreeSet<String>) {
    let hermes_now = agents::hermes(now);
    failed.retain(|f| hermes_now.iter().any(|a| a.fragment == *f));
    for a in hermes_now {
        if failed.contains(&a.fragment)
            && !change.added.iter().any(|x| x.fragment == a.fragment)
            && !change.credentials.iter().any(|x| x.fragment == a.fragment)
        {
            change.credentials.push(a);
        }
    }
}

fn record_credentials_result(failed: &mut BTreeSet<String>, fragment: &str, ok: bool) {
    if ok {
        failed.remove(fragment);
    } else {
        failed.insert(fragment.to_string());
    }
}

#[allow(clippy::too_many_arguments)]
async fn follow_agents(api: &Api, change: &agents::Change, now: &[Agent], restoring: &Restoring, failed_connections: &mut BTreeSet<String>, home: &Path, ids: Option<(u32, u32)>, route: &hermes::Route, credential_env: &[String], team: &[hermes::Teammate], dirty_state: &DirtyState) -> (Option<String>, agents::Restored) {
    let t = Instant::now();
    let names = |l: &[Agent]| l.iter().map(|a| a.fragment.clone()).collect::<Vec<_>>();
    ev!("agents.changed", { "added": names(&change.added), "removed": names(&change.removed), "credentials": names(&change.credentials), "agents": now.len() });
    for a in &change.added {
        let ok = write_profile(api, a, home, ids, route, credential_env, team, &[]).await;
        record_credentials_result(failed_connections, &a.fragment, ok);
    }
    // an agent's credentials changed: its next turn reads them (its `.env`),
    // and its terminal's next session (its credentials file); and its model,
    // which is its owner's only while it holds that provider's
    for a in &change.credentials {
        let ok = write_credentials(a, home, ids);
        record_credentials_result(failed_connections, &a.fragment, ok);
        if !ok {
            // Lock out new turns and existing shells immediately before waiting
            // on any platform reads below.
            let restored = restoring.lock().expect("the restores are never poisoned").done.clone();
            write_ready(now, &restored, failed_connections, home);
        }
        let face = read_face(api, a).await;
        let unsynced = dirty_for(dirty_state, &a.fragment);
        write_config(api, a, &hermes::profile_dir(home, &a.fragment), ids, route, credential_env, &face, team, &unsynced).await;
        ev!("profile.credentials", { "agent": a.fragment, "providers": a.credentials.iter().map(|c| c.provider.clone()).collect::<Vec<_>>(), "ok": ok });
    }
    if !change.added.is_empty() {
        let asked = Instant::now();
        restoring.lock().expect("the restores are never poisoned").asked = Some(Instant::now());
        match ask_gateway(home, "rescan-profiles").await {
            // the profiles it serves now ready for Hermes, every agent's
            // it lists, not only the added ones' (`serve_check`)
            Ok(answer) => {
                served(&answer, now, restoring);
                ev!("agents.served", { "added": answer["added"], "pending": answer["pending"], "unserved": agents::unserved(&change.added, &answer), "ms": asked.elapsed().as_millis() as u64 })
            }
            // every relayed turn resolves its profile as it arrives, and Hermes
            // rescans every 30 s: the agent is run either way
            Err(e) => ev!("agents.serve_unasked", { "error": e, "ms": asked.elapsed().as_millis() as u64 }),
        }
    }
    let restored = restoring.lock().expect("the restores are never poisoned").done.clone();
    let ready = write_ready(now, &restored, failed_connections, home);
    ev!("agents.ready", { "agents": now.len(), "ms": t.elapsed().as_millis() as u64 });
    (ready, restored)
}

/// The managed skills' directory (skills.rs), made if it is missing: the
/// boot's, readable by all, writable by none of the agents. And the
/// platform skill's view, as the last install left the managed set.
fn managed_dir() {
    use std::os::unix::fs::PermissionsExt;
    let dir = skills::managed_dir();
    if let Err(e) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755))) {
        ev!("skills.dir_failed", { "dir": dir.display().to_string(), "error": e.to_string() });
    }
    settle_platform();
}

/// The platform skill shown to the profiles unless a managed skill takes
/// its name (skills.rs, `settle_platform`); and beside it, Hermes' bundled
/// skills and the optional ones the owner switched on.
fn settle_platform() -> Option<bool> {
    if let Err(e) = skills::settle_bundled(&skills::managed_dir(), Path::new(skills::MANIFEST), Path::new(skills::BUNDLED_DIR), Path::new(skills::PLATFORM_VIEW)) {
        ev!("skills.bundled_failed", { "error": e.to_string() });
    }
    let (bundled, optional, chosen, shown, view) = (Path::new(skills::BUNDLED_DIR), Path::new(skills::OPTIONAL_DIR), Path::new(skills::OPTIONAL_CHOSEN), Path::new(skills::OPTIONAL_SHOWN), Path::new(skills::PLATFORM_VIEW));
    match skills::settle_optional(&skills::managed_dir(), Path::new(skills::MANIFEST), bundled, optional, chosen, shown, view) {
        Ok(o) => ev!("skills.optional", { "shown": o.shown.len(), "missing": o.missing, "withheld": o.withheld, "failed": o.failed }),
        Err(e) => ev!("skills.optional_failed", { "error": e.to_string() }),
    }
    let shown = skills::settle_platform(&skills::managed_dir(), Path::new(skills::MANIFEST), Path::new(skills::PLATFORM_DIR), Path::new(skills::PLATFORM_VIEW));
    if let Err(e) = &shown {
        ev!("skills.platform_failed", { "view": skills::PLATFORM_VIEW, "error": e.to_string() });
    }
    shown.ok()
}

/// Cached unsynced `fragment sync` checkouts per agent, populated off the boot
/// and first-reply path by `spawn_dirty` only for agents with a checkout registry.
type DirtyState = std::sync::Arc<std::sync::Mutex<BTreeMap<String, Vec<dirty::DirtyCheckout>>>>;

fn dirty_for(state: &DirtyState, fragment: &str) -> Vec<dirty::DirtyCheckout> {
    state.lock().expect("dirty state is never poisoned").get(fragment).cloned().unwrap_or_default()
}

/// Checks registered `fragment sync` checkouts for `candidates` off the boot
/// and reply path (FIN-1117). Never runs while the platform holds the computer
/// (`quiet`), never spawns if no agent has a checkout registry, and updates
/// `state` in memory so `write_config` surfaces any dirty folders on the next
/// turn.
fn spawn_dirty(agents: &[Agent], state: &DirtyState, quiet: &std::sync::Arc<Quiet>) -> Option<tokio::task::JoinHandle<()>> {
    if quiet.paused() {
        return None;
    }
    let mut candidates = Vec::new();
    let mut active_with_registry = BTreeSet::new();
    for a in agents {
        if dirty::has_registry(&hermes::home_dir(&a.fragment)) {
            active_with_registry.insert(a.fragment.clone());
            candidates.push(a.fragment.clone());
        }
    }
    // Clear cached notices for agents that left or removed their checkout registry.
    {
        let mut map = state.lock().expect("dirty state is never poisoned");
        map.retain(|frag, _| active_with_registry.contains(frag));
    }
    if candidates.is_empty() {
        return None;
    }
    // Counted before the hold is checked (as `restore` does): a hold begun
    // after this line waits for this task, and one already active starts none.
    let busy = Busy::new(quiet);
    if quiet.paused() {
        return None;
    }
    let (state, held) = (state.clone(), quiet.clone());
    Some(tokio::spawn(async move {
        let _busy = busy;
        for fragment in candidates {
            if held.paused() {
                break;
            }
            let work_dir = hermes::work_dir(&fragment);
            let agent_home = hermes::home_dir(&fragment);
            match tokio::task::spawn_blocking(move || dirty::scan_agent_work_bounded(&work_dir, &agent_home, dirty::SCAN_TIMEOUT)).await {
                Ok(Some(found)) => {
                    let mut map = state.lock().expect("dirty state is never poisoned");
                    if found.is_empty() {
                        map.remove(&fragment);
                    } else {
                        map.insert(fragment, found);
                    }
                }
                Ok(None) => ev!("profile.dirty_scan_abandoned", { "agent": fragment, "timeoutMs": dirty::SCAN_TIMEOUT.as_millis() as u64 }),
                Err(e) => ev!("profile.dirty_scan_failed", { "agent": fragment, "error": e.to_string() }),
            }
        }
    }))
}

/// What the last install of the managed skills found: the owner's skills
/// fragment, none, or no answer (skills.rs, `next_install_ms`).
type SkillsFound = std::sync::Arc<std::sync::Mutex<Option<bool>>>;

/// One install of the managed skills, in the background (skills.rs), as the
/// computer's first agent of its owner: none while it has no such agent,
/// or while the platform holds the computer (`quiet`).
fn spawn_skills(api: &Api, agents: &[Agent], owner: &str, found: &SkillsFound, quiet: &std::sync::Arc<Quiet>) -> Option<tokio::task::JoinHandle<()>> {
    if quiet.paused() {
        return None;
    }
    let reader = skills::reader(agents, owner)?.clone();
    let (api, owner, found, held) = (api.clone(), owner.to_string(), found.clone(), quiet.clone());
    let busy = Busy::new(quiet);
    Some(tokio::spawn(async move {
        let _busy = busy;
        let t = Instant::now();
        let done = skills::install(&api, &reader, &owner, &skills::managed_dir(), Path::new(skills::MANIFEST), Path::new(skills::OPTIONAL_CHOSEN)).await;
        *found.lock().expect("the skills' state is never poisoned") = done.as_ref().ok().map(|d| d.fragment.is_some());
        match done {
            Ok(d) => {
                let platform = settle_platform();
                ev!("skills.installed", { "fragment": d.fragment, "fetched": d.fetched, "removed": d.removed, "refused": d.refused, "skills": d.skills, "optional": d.optional, "platform": platform, "ms": t.elapsed().as_millis() as u64 });
                // a skill added, changed or gone: the open chats list it at
                // their next turn (nothing asked when the set is the same).
                // Never under a hold: its databases are being copied, and a
                // request after their copy, with its stamp kept, would be
                // lost at the restore; the stamp left, the next round or
                // the boot asks.
                if held.paused() {
                    ev!("prompts.refresh_deferred", { "why": "skills", "because": "held" });
                } else {
                    // a hold begun while it ran (one slower than the hold's
                    // wait for rounds under way, a database long locked)
                    // may have copied its databases before the request: its
                    // stamp is left then, and the next round asks again
                    let since = held.holds();
                    let overlapped = move || held.paused() || held.holds() != since;
                    let refreshing = tokio::task::spawn_blocking(move || refresh_stored_prompts(&home(), "skills", &overlapped));
                    match tokio::time::timeout(Duration::from_millis(END_PREVIOUS_LIFE_MS_MAX), refreshing).await {
                        Ok(Ok(())) => {}
                        Ok(Err(e)) => ev!("prompts.refresh_failed", { "why": "skills", "error": e.to_string() }),
                        Err(_) => ev!("prompts.refresh_failed", { "why": "skills", "error": "still running", "ms": END_PREVIOUS_LIFE_MS_MAX }),
                    }
                }
            }
            Err(e) => ev!("skills.failed", { "error": e.to_string(), "ms": t.elapsed().as_millis() as u64 }),
        }
    }))
}

/// The gateway: the preloaded one is told to go; without one, it is
/// started now.
fn start_gateway(home: &Path) -> Option<u32> {
    let secret = std::fs::read_to_string(format!("{RUN}/relay.secret")).unwrap_or_else(|e| fail(&format!("the relay secret: {e}")));
    let env_text = hermes::gateway_env(RELAY_LISTEN, GATEWAY_ID, secret.trim());
    write_private(&format!("{RUN}/gateway.env"), &env_text);
    chown(Path::new(&format!("{RUN}/gateway.env")), hermes_ids());
    let preload = std::fs::read_to_string(format!("{RUN}/preload.pid")).ok().and_then(|p| p.trim().parse::<u32>().ok()).filter(|p| alive(*p));
    if let Some(pid) = preload {
        let _ = std::fs::write(format!("{RUN}/go"), "");
        ev!("boot.gateway", { "preloaded": true, "pid": pid });
        return Some(pid);
    }
    let mut c = Command::new("/command/s6-setuidgid");
    c.args(["hermes", "/opt/hermes/.venv/bin/hermes", "gateway", "run"]).env("HOME", home).env("HERMES_HOME", home).current_dir(home);
    for line in env_text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            c.env(k, v);
        }
    }
    match c.spawn() {
        Ok(child) => {
            ev!("boot.gateway", { "preloaded": false, "pid": child.id() });
            Some(child.id())
        }
        Err(e) => {
            ev!("boot.gateway_failed", { "error": e.to_string() });
            None
        }
    }
}

/// What the previous start left behind, ended before the gateway takes a
/// turn. A container start is a fresh process tree, and the bridge has
/// already ended every turn a restart cut short (docs/chat-records.md), so:
///
/// - Hermes' clean-exit receipt (`.clean_shutdown`) is written: `/data` is
///   saved before the guest is signalled, so a restored one always reads
///   as an unclean exit, and Hermes would resume its in-flight turns under
///   their old message ids, folding the person's next message into them.
///   With the receipt it discards their markers instead.
/// - The cross-process leases Hermes keeps in its databases (a session's
///   turn, a compression) are cleared: their holder's PID names a live
///   process of this start (PIDs repeat in a fresh namespace: the gateway
///   is PID 7 each time), so Hermes would wait out its five-minute TTL.
/// - Each turn a restart cut is settled in its session as Hermes' own
///   `/discard` settles it, with its failed-turn boundary
///   (`hermes::SETTLE_CUT_TURNS`, docs/computers.md, Durability, P5): left
///   alone, Hermes would pause the chat until its sender sent `/discard`,
///   or, before its admissions, join the next message to the cut request.
///
/// As the `hermes` user, so the files keep their owner.
fn end_previous_life(agents: &[Agent], home: &Path) {
    let receipt = home.join(".clean_shutdown");
    if let Err(e) = std::fs::write(&receipt, "") {
        ev!("boot.receipt_failed", { "error": e.to_string() });
    }
    chown(&receipt, hermes_ids());
    let mut dbs: Vec<PathBuf> = vec![home.join("state.db")];
    dbs.extend(agents.iter().map(|a| hermes::profile_dir(home, &a.fragment).join("state.db")));
    dbs.retain(|p| p.exists());
    if dbs.is_empty() {
        return;
    }
    let t = Instant::now();
    let script = r#"import sqlite3, sys
for p in sys.argv[1:]:
    c = sqlite3.connect(p, timeout=5)
    names = {r[0] for r in c.execute("SELECT name FROM sqlite_master WHERE type = 'table'")}
    for t in ('session_turn_leases', 'compression_locks'):
        if t in names:
            c.execute('DELETE FROM ' + t)
    c.commit()
    c.close()
"#;
    let out = Command::new("/command/s6-setuidgid").args(["hermes", "/opt/hermes/.venv/bin/python", "-c", script]).args(&dbs).output();
    match out {
        Ok(o) if o.status.success() => ev!("boot.leases_cleared", { "dbs": dbs.len(), "ms": t.elapsed().as_millis() as u64 }),
        Ok(o) => ev!("boot.leases_failed", { "status": o.status.code(), "error": String::from_utf8_lossy(&o.stderr).chars().take(300).collect::<String>() }),
        Err(e) => ev!("boot.leases_failed", { "error": e.to_string() }),
    }
    // after the leases: a write Hermes guards with them
    let t = Instant::now();
    let out = Command::new("/command/s6-setuidgid").args(["hermes", "/opt/hermes/.venv/bin/python", "-c", hermes::SETTLE_CUT_TURNS]).args(&dbs).env("HOME", home).env("HERMES_HOME", home).current_dir("/").output();
    let ms = t.elapsed().as_millis() as u64;
    match out {
        Ok(o) if o.status.success() => match hermes::cut_turns_settled(&String::from_utf8_lossy(&o.stdout)) {
            Ok((lost, dropped, closed)) => ev!("boot.cut_turns_settled", { "dbs": dbs.len(), "lost": lost, "dropped": dropped, "closed": closed, "ms": ms }),
            Err(why) => ev!("boot.cut_turns_failed", { "error": why, "ms": ms }),
        },
        // a chat would stay paused behind its cut turn: said loudly
        Ok(o) => ev!("boot.cut_turns_failed", { "status": o.status.code(), "error": String::from_utf8_lossy(&o.stderr).lines().rev().take(4).collect::<Vec<_>>().join(" | ").chars().take(600).collect::<String>(), "ms": ms }),
        Err(e) => ev!("boot.cut_turns_failed", { "error": e.to_string(), "ms": ms }),
    }
}

/// When what the sessions' system prompts are built from (the relay hint
/// and the skill files Hermes indexes: `hermes::prompt_inputs`) is not what
/// this home last stamped (`hermes::PROMPT_STAMP`), every session in its
/// databases (the gateway's, each profile's) is asked to rebuild its stored
/// prompt on its next turn (`hermes::REFRESH_PROMPTS`), then the inputs are
/// stamped. `why` says which moment asks: the boot, its skills settled,
/// before the gateway takes a turn, or an install of the managed skills
/// while it runs (`spawn_skills`). A failure is said and leaves the stamp,
/// so the next one asks again; the chats keep the prompts they had; so does
/// a hold that may have copied the databases before the request
/// (`overlapped`, asked before the stamp is written).
fn refresh_stored_prompts(home: &Path, why: &str, overlapped: &dyn Fn() -> bool) {
    let stamp = home.join(hermes::PROMPT_STAMP);
    let (indexed, cut) = skills::indexed(&[&skills::managed_dir(), Path::new(skills::PLATFORM_VIEW)]);
    if cut {
        ev!("prompts.inputs_cut", { "why": why, "skill_files": indexed.len(), "per_dir_max": skills::FILES_MAX });
    }
    let inputs = hermes::prompt_inputs(&hermes::relay_hint(), &indexed);
    if !hermes::inputs_changed(read_stamp(&stamp).as_deref(), &inputs) {
        return;
    }
    let mut dbs: Vec<PathBuf> = vec![home.join("state.db")];
    if let Ok(profiles) = std::fs::read_dir(home.join("profiles")) {
        let mut found: Vec<PathBuf> = profiles.filter_map(|e| e.ok().map(|e| e.path().join("state.db"))).collect();
        found.sort();
        dbs.extend(found);
    }
    dbs.retain(|p| p.is_file());
    if !dbs.is_empty() {
        let t = Instant::now();
        let out = Command::new("/command/s6-setuidgid").args(["hermes", "/opt/hermes/.venv/bin/python", "-c", hermes::REFRESH_PROMPTS]).args(&dbs).env("HOME", home).env("HERMES_HOME", home).current_dir("/").output();
        let ms = t.elapsed().as_millis() as u64;
        match out {
            Ok(o) if o.status.success() => match hermes::prompts_refreshed(&String::from_utf8_lossy(&o.stdout)) {
                Ok(asked) => ev!("prompts.refreshed", { "why": why, "dbs": asked, "skill_files": indexed.len(), "ms": ms }),
                Err(error) => return ev!("prompts.refresh_failed", { "why": why, "error": error, "ms": ms }),
            },
            Ok(o) => return ev!("prompts.refresh_failed", { "why": why, "status": o.status.code(), "error": String::from_utf8_lossy(&o.stderr).lines().rev().take(4).collect::<Vec<_>>().join(" | ").chars().take(600).collect::<String>(), "ms": ms }),
            Err(e) => return ev!("prompts.refresh_failed", { "why": why, "error": e.to_string(), "ms": ms }),
        }
    }
    if overlapped() {
        return ev!("prompts.stamp_deferred", { "why": why, "because": "held" });
    }
    match write_stamp(&stamp, &inputs) {
        Ok(()) => ev!("prompts.stamped", { "why": why }),
        Err(e) => ev!("prompts.stamp_failed", { "why": why, "error": e.to_string() }),
    }
}

/// The stamp (`hermes::PROMPT_STAMP`) as the last refresh left it: a
/// regular file's first bytes alone, never a link, a fifo or a directory
/// followed or waited on (its home is the hermes user's to write), which
/// read as no stamp: opened without following a link or waiting on a fifo,
/// then known a regular file by what was opened, never by its name.
fn read_stamp(stamp: &Path) -> Option<String> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(stamp).ok()?;
    if !f.metadata().ok()?.file_type().is_file() {
        return None;
    }
    let mut text = String::new();
    f.take(256).read_to_string(&mut text).ok()?;
    Some(text)
}

/// The stamp written whole and never through a link: a fresh file beside
/// it (made new: whatever stood at its name, removed first, is not
/// followed), then renamed over it, which replaces a link rather than
/// writing where it points. The hermes user's, as its home is.
fn write_stamp(stamp: &Path, inputs: &str) -> std::io::Result<()> {
    use std::io::Write;
    let fresh = stamp.with_extension("new");
    match std::fs::remove_file(&fresh) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&fresh)?;
    f.write_all(inputs.as_bytes())?;
    drop(f);
    chown(&fresh, hermes_ids());
    std::fs::rename(&fresh, stamp)
}

/// The computer's Python environment (`python.rs`), made or mended off the
/// boot's path, which never waits for it (a first start's takes about a
/// tenth of a second). Offline: uv makes it on the image's Python, and its
/// pip comes from the wheel that Python bundles (ensurepip's); every start
/// names the image's own packages in it (`python::IMAGE_PACKAGES`). As the
/// hermes user, so what its agents install is theirs to change.
fn python_env(ids: Option<(u32, u32)>) {
    let t = Instant::now();
    let dir = Path::new(python::DIR);
    let as_hermes = |args: &[&str]| {
        Command::new("/command/s6-setuidgid").arg("hermes").args(args).env("UV_NO_CACHE", "1").env("UV_NO_CONFIG", "1").current_dir("/").output()
    };
    let failed = |what: &str, why: String| ev!("python.failed", { "what": what, "error": why.chars().take(600).collect::<String>(), "ms": t.elapsed().as_millis() as u64 });
    let ran = |what: &str, out: std::io::Result<std::process::Output>| match out {
        Ok(o) if o.status.success() => Some(String::from_utf8_lossy(&o.stdout).into_owned()),
        Ok(o) => {
            failed(what, String::from_utf8_lossy(&o.stderr).into_owned());
            None
        }
        Err(e) => {
            failed(what, e.to_string());
            None
        }
    };
    // its Python's version, and where that Python keeps pip's wheel
    let Some(said) = ran("the image's Python", as_hermes(&[python::PYTHON, "-c", "import ensurepip, os, sys; print('%d.%d' % sys.version_info[:2]); print(os.path.join(os.path.dirname(ensurepip.__file__), '_bundled'))"])) else { return };
    let (Some(image), Some(wheels)) = (said.lines().next().and_then(python::minor), said.lines().nth(1).map(str::to_string)) else {
        return failed("the image's Python", format!("said {said:?}"));
    };
    // on the stable name before it plans (a kept environment's Python is
    // the one the image links, whatever made it)
    match python::rebind(dir, &image) {
        Ok(true) => {
            for p in [dir.join("bin/python"), dir.join("pyvenv.cfg")] {
                chown(&p, ids);
            }
            ev!("python.rebound", { "to": python::PYTHON });
        }
        Ok(false) => {}
        Err(e) => return failed("rebind", e.to_string()),
    }
    let plan = python::plan(dir, &image);
    let mut set_aside = None;
    if let python::Plan::SetAside(made) = &plan {
        let Some(to) = python::aside(dir, made.as_deref()) else { return failed("set aside", "no name left".into()) };
        if let Err(e) = std::fs::rename(dir, &to) {
            return failed("set aside", e.to_string());
        }
        // what it held, for `pip install -r` (its packages were built for another Python)
        let list = to.join("requirements.txt");
        if to.is_dir() && std::fs::write(&list, python::requirements(&to)).is_ok() {
            chown(&list, ids);
        }
        set_aside = Some(to.display().to_string());
    }
    if matches!(plan, python::Plan::Make | python::Plan::SetAside(_)) {
        if let Err(e) = std::fs::create_dir_all(dir) {
            return failed("make", e.to_string());
        }
        chown(dir, ids);
        if ran("make", as_hermes(&[python::UV, "venv", "--quiet", "--allow-existing", "--python", python::PYTHON, python::DIR])).is_none() {
            return;
        }
    }
    if plan != python::Plan::Keep && ran("pip", as_hermes(&[python::UV, "pip", "install", "--quiet", "--python", &format!("{}/bin/python", python::DIR), "--offline", "--no-index", "--find-links", &wheels, "pip"])).is_none() {
        return;
    }
    // the image's own packages, named in it at every start
    let pth = python::image_pth(dir, &image);
    let line = format!("{}\n", python::IMAGE_PACKAGES);
    if std::fs::read_to_string(&pth).ok().as_deref() != Some(line.as_str()) {
        if let Err(e) = std::fs::write(&pth, &line) {
            return failed("image packages", e.to_string());
        }
        chown(&pth, ids);
    }
    ev!("python.env", { "plan": format!("{plan:?}"), "python": image, "set_aside": set_aside, "ms": t.elapsed().as_millis() as u64 });
}

async fn boot_main() {
    let t0 = Instant::now();
    ev!("boot.main");
    trust_ca();
    let home = home();
    let ids = hermes_ids();
    // The browser locks the last life left in the saved profiles go before
    // anything here can start a browser (desktop.rs, `unlock_saved`).
    for (profile, unlocked) in desktop::unlock_saved(Path::new("/data"), &desktop::saved_browsers(), Path::new("/proc")) {
        match unlocked {
            Ok(lock) => ev!("boot.browser_unlocked", { "profile": profile, "lock": lock }),
            Err(e) => ev!("boot.browser_unlock_failed", { "profile": profile, "error": e }),
        }
    }
    // and the throwaway browser profiles the lives before left, which no
    // save keeps and no hold copies (held.rs, `THROWAWAY`), go too
    let t = Instant::now();
    let mut removed = 0;
    for (dir, gone) in desktop::remove_throwaway(Path::new(held::DATA), &held::THROWAWAY) {
        match gone {
            Ok(n) => removed += n,
            Err(e) => ev!("boot.throwaway_failed", { "dir": dir, "error": e }),
        }
    }
    if removed > 0 {
        ev!("boot.throwaway_removed", { "profiles": removed, "ms": t.elapsed().as_millis() as u64 });
    }
    // the agents' Python environment, made or mended beside the start
    tokio::task::spawn_blocking(move || python_env(ids));
    let api = Api::new(&env("FRAGMENT_API").unwrap_or_else(|| "http://api.fragment.internal".into())).unwrap_or_else(|e| fail(&e));
    let model = env("FRAGMENT_MODEL").unwrap_or_else(|| "http://model.fragment.internal".into());

    // The agents to run (GET /api/computer), asked until the platform answers.
    // The bridge's own reads say the image does SimpleX; the boot's never do.
    let mut backoff = fragment_bridge::net::Backoff::default();
    let started = Instant::now();
    let computer = loop {
        match api.computer(false).await {
            Ok(c) => break c,
            Err(e) if started.elapsed() < Duration::from_secs(120) => {
                ev!("boot.computer_unread", { "error": e.to_string() });
                tokio::time::sleep(Duration::from_millis(backoff.next_ms())).await;
            }
            Err(e) => fail(&format!("GET /api/computer: {e}")),
        }
    };
    // What the boot runs: the agents read at its start, then as they change,
    // each with its runtime as its agent.json names it (read as the bridge
    // reads it): a Hermes profile only for an agent of Hermes'
    // (agents.rs, `hermes`). At start every agent's is read before anything
    // is done with the profiles, asked again as the computer is: one not
    // read is no agent of another runtime, and its profile, its session in
    // it, is never retired for it (Alex on #887). And the route's models'
    // ids, as the deployment names them.
    let runtime_names = RuntimeNames::default();
    let started = Instant::now();
    let mut backoff = fragment_bridge::net::Backoff::default();
    let mut agents = loop {
        let (agents, unread) = with_runtimes(&api, computer.agents.clone(), &runtime_names, false).await;
        if unread == 0 {
            break agents;
        }
        if started.elapsed() >= Duration::from_secs(120) {
            fail(&format!("{unread} agents' agent.json unread"));
        }
        ev!("boot.runtimes_unread", { "agents": unread });
        tokio::time::sleep(Duration::from_millis(backoff.next_ms())).await;
    };
    let hermes_agents = agents::hermes(&agents);
    let mut credential_env = computer.credential_env.clone();
    let mut route = hermes::Route::new(&model, computer.models.as_ref());
    ev!("boot.model_ids", { "given": computer.models.is_some(), "ids": route.ids });
    // The previous start's leftovers, ended off the boot's path (its Hermes
    // Python takes about half a second), beside the profiles' writes, which
    // touch no database; waited for before the gateway starts.
    let ending = {
        let (agents, home) = (hermes_agents.clone(), home.clone());
        tokio::task::spawn_blocking(move || end_previous_life(&agents, &home))
    };

    let lean: Vec<String> = std::fs::read_to_string(format!("{OPT}/lean-plugins.txt")).unwrap_or_default().lines().filter(|l| !l.trim().is_empty()).map(str::to_string).collect();
    let _ = std::fs::create_dir_all("/etc/hermes");
    // HERMES_BOOT_CARD_TIMEOUT_S: a test's shorter card (and Hermes' wait on it)
    let card_timeout_s = hermes::card_timeout_s(env("HERMES_BOOT_CARD_TIMEOUT_S").as_deref());
    // HERMES_BOOT_SCREEN_IDLE_MS: a test's shorter idle bound for desktops
    let (screen_idle_ms, screen_idle_every_ms) = desktop::idle_bounds(env("HERMES_BOOT_SCREEN_IDLE_MS").as_deref());
    // what a hold waits for, for its whole life (answered from the
    // gateway's start, below): the restores are rounds of it
    let quiet = std::sync::Arc::new(Quiet::default());
    let restoring = Restoring::default();
    // A stop asked for while the boot's steps still run, the bridge maybe
    // running its agents (below), stops at once, never held by a step: the
    // bridge told first, as `stop` tells it, then the disk's final flush,
    // which ends whatever else runs (the steps' Hermes Python, each its own
    // process) before its daemon's signal. Once the steps are done, the
    // loop's (`booted`).
    let booting = std::sync::Arc::new(std::sync::Mutex::new(Booting::default()));
    let (booted, boot_done) = tokio::sync::oneshot::channel::<()>();
    let stop_booting = {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("a SIGTERM handler");
        let booting = booting.clone();
        tokio::spawn(async move {
            let signalled = tokio::select! {
                biased;
                _ = term.recv() => true,
                _ = boot_done => false,
            };
            if !signalled {
                return term;
            }
            let bridge = {
                let mut b = booting.lock().expect("the boot's state is never poisoned");
                b.stopping = true;
                b.bridge
            };
            let t = Instant::now();
            if let Some(pid) = bridge {
                signal(pid, libc::SIGTERM);
            }
            // bounded by STOP_MS_MAX
            while bridge.is_some_and(alive) && t.elapsed() < Duration::from_millis(STOP_MS_MAX) {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            ev!("boot.stopped", { "ms": t.elapsed().as_millis() as u64, "booting": true, "bridgeLeft": bridge.is_some_and(alive) });
            flush_and_exit().await
        })
    };
    // The other runtimes' agents wait for none of Hermes' steps below (its
    // profiles, its databases' leases and cut turns, its stored prompts):
    // once their own files are back, the bridge starts and runs them beside
    // those steps. Its ready file names every agent from the first, Hermes'
    // ready for no runtime yet, so their turns wait (the bridge's
    // `unready`), never dropped as an agent's that left, and their SimpleX
    // links are read at its start; no screen is named before its profile.
    let early_bridge = {
        let others = agents.iter().any(|a| !agents::of_hermes(a));
        let (api, agents, home, quiet, restoring, booting) = (api.clone(), agents.clone(), home.clone(), quiet.clone(), restoring.clone(), booting.clone());
        tokio::spawn(async move {
            if !others {
                return None;
            }
            futures_util::future::join_all(restore(&api, &agents, &home, ids, &quiet, &restoring)).await;
            let done = restoring.lock().expect("the restores are never poisoned").done.clone();
            // its ready file unwritten, none starts here: one would read the
            // last life's file, or none, and drop the turns of an agent it
            // does not name; it starts below, as at any start
            publish_ready(Path::new(RUN), &agents, &done, &BTreeSet::new())?;
            // none once stopping (above), which tells the one started
            let bridge = {
                let mut b = booting.lock().expect("the boot's state is never poisoned");
                if b.stopping {
                    return None;
                }
                let bridge = spawn_bridge(card_timeout_s);
                b.bridge = bridge.as_ref().map(Child::id);
                bridge
            };
            // On a disk, Claude Code's program comes off it as the bridge
            // starts, for a Claude agent's first turn (`claude_warm`)
            if fragment_bridge::disk::wanted() && agents::any_of_claude(&agents) {
                spawn_claude_warm();
            }
            Some(bridge)
        })
    };
    // each agent's route, in the gateway's config (bots.rs, `profile_routes`),
    // and every agent as its teammates' (whatever runs it), read together
    let (routed, (_, mut team)) = tokio::join!(route_chats(&api, &hermes_agents), team_of(&api, &agents, &home));
    let routes = bots::profile_routes(&hermes_agents, &routed);
    let managed = hermes::managed_config(&lean, card_timeout_s) + &routes;
    std::fs::write("/etc/hermes/config.yaml", managed).unwrap_or_else(|e| fail(&format!("/etc/hermes/config.yaml: {e}")));
    let default_cfg = home.join("config.yaml");
    let ours = std::fs::read_to_string(&default_cfg).is_ok_and(|t| t.starts_with("# Written by hermes-boot"));
    if !ours {
        // Written once (over the template stage2 seeds): stage2's config
        // migration, at every boot, stamps its version once, then finds
        // nothing to do.
        let _ = std::fs::write(&default_cfg, hermes::default_config(&route.base));
        chown(&default_cfg, ids);
    }
    // The managed skills' directory exists before any profile names it:
    // Hermes skips an external dir it does not find, until the profile's
    // config changes. What it holds is installed off the boot's path.
    managed_dir();
    let mut failed_connections = profiles(&api, &hermes_agents, &home, ids, &route, &credential_env, &team).await;
    ev!("boot.configured", { "agents": agents.len(), "ms": t0.elapsed().as_millis() as u64 });

    match tokio::time::timeout(Duration::from_millis(END_PREVIOUS_LIFE_MS_MAX), ending).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => ev!("boot.end_previous_life_failed", { "error": e.to_string() }),
        // SQLite's own waits make this a wedged database: the gateway starts
        // anyway, as it would find it
        Err(_) => ev!("boot.end_previous_life_failed", { "error": "still running", "ms": END_PREVIOUS_LIFE_MS_MAX }),
    }
    // the skills settled (`managed_dir`, above) and the cut turns too: a
    // chat's stored prompt rebuilt from today's inputs at its next turn
    // One that outlives its wait runs on beside the gateway and the hold's
    // answer, which may copy a database before its request lands there: it
    // leaves the stamp then, and the next start asks again.
    let late = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let refreshing = {
        let (home, late) = (home.clone(), late.clone());
        tokio::task::spawn_blocking(move || refresh_stored_prompts(&home, "boot", &|| late.load(std::sync::atomic::Ordering::SeqCst)))
    };
    // HERMES_BOOT_REFRESH_MS: a test's shorter wait for it
    let refresh_wait = env("HERMES_BOOT_REFRESH_MS").and_then(|v| v.parse::<u64>().ok()).map_or(END_PREVIOUS_LIFE_MS_MAX, |v| v.min(END_PREVIOUS_LIFE_MS_MAX));
    match tokio::time::timeout(Duration::from_millis(refresh_wait), refreshing).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => ev!("prompts.refresh_failed", { "why": "boot", "error": e.to_string() }),
        Err(_) => {
            late.store(true, std::sync::atomic::Ordering::SeqCst);
            ev!("prompts.refresh_failed", { "why": "boot", "error": "still running", "ms": refresh_wait });
        }
    }
    // the other runtimes' agents' own files, as each Hermes agent's came
    // with its profile: back before the ready file names them
    let own = move |p: &Path| chown(p, ids);
    // the bridge started above, if it was, its restores done (one that
    // failed is tried again with the agents' next read, below); or, that
    // task lost, the restores here, as at any start
    let early_bridge = match early_bridge.await {
        Ok(bridge) => bridge,
        Err(e) => {
            ev!("boot.bridge_failed", { "error": e.to_string() });
            futures_util::future::join_all(restore(&api, &agents, &home, ids, &quiet, &restoring)).await;
            None
        }
    };
    // the loop's stop from here on; or, one taken already, this waits for
    // its exit
    let _ = booted.send(());
    let mut term = stop_booting.await.unwrap_or_else(|e| {
        ev!("boot.stop_lost", { "error": e.to_string() });
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("a SIGTERM handler")
    });
    // each Hermes agent's profile is written before the gateway starts,
    // which serves every profile it finds then
    let mut published = {
        let mut r = restoring.lock().expect("the restores are never poisoned");
        r.done.extend(agents::hermes(&agents).iter().map(agents::restored_key));
        r.done.clone()
    };
    let mut ready_now = write_ready(&agents, &published, &failed_connections, &home);
    let mut bridge = early_bridge.unwrap_or_else(|| spawn_bridge(card_timeout_s));
    let Some(gateway) = start_gateway(&home) else { fail("no gateway") };
    tokio::spawn(answer_holds(quiet.clone(), ids));
    ev!("boot.ready", { "ms": t0.elapsed().as_millis() as u64 });

    let mut restarts = 0u32;
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut last_sync = Instant::now();
    let mut last_agents = Instant::now();
    let mut last_models = Instant::now();
    // every agent's runtime is read again on its model's cadence
    let mut last_runtimes = Instant::now();
    // HERMES_BOOT_MODEL_MS: a test's cadence for reading agent.json again, at least 1 s.
    let models_every = env("HERMES_BOOT_MODEL_MS").and_then(|v| v.parse::<u64>().ok()).map_or(MODEL_EVERY_MS, |v| v.max(1_000));
    let mut agents_unread = false;
    // HERMES_BOOT_SYNC_MS: the operator's (a test's) cadence, at least 1 s.
    let sync_every = env("HERMES_BOOT_SYNC_MS").and_then(|v| v.parse::<u64>().ok()).map_or(SYNC_EVERY_MS, |v| v.max(1_000));
    // the managed skills: installed now, off the boot's path, then again
    // every SKILLS_EVERY_MS (HERMES_BOOT_SKILLS_MS: a test's, at least 1 s),
    // or every minute while the owner has no skills fragment; one install at
    // a time, and none until the computer has an agent
    let skills_every = env("HERMES_BOOT_SKILLS_MS").and_then(|v| v.parse::<u64>().ok()).map_or(SKILLS_EVERY_MS, |v| v.max(1_000));
    let owner = computer.owner.clone();
    let skills_found = SkillsFound::default();
    let mut skills_task = spawn_skills(&api, &hermes_agents, &owner, &skills_found, &quiet);
    let mut last_skills = Instant::now();
    // idle desktops: looked at on their cadence, never while held
    let mut last_idle_look = Instant::now();
    let stopping = Stopping::default();
    // Unsynced `fragment sync` checkouts (FIN-1117): never checked on the boot
    // or first-reply path. Checked in the background after `dirty_every`
    // (default `SYNC_EVERY_MS`), only for agents that have a checkout registry,
    // so `write_config` surfaces them on the next turn.
    let dirty_every = env("HERMES_BOOT_DIRTY_MS").and_then(|v| v.parse::<u64>().ok()).map_or(SYNC_EVERY_MS, |v| v.max(1_000));
    let dirty_state = DirtyState::default();
    let mut dirty_task: Option<tokio::task::JoinHandle<()>> = None;
    let mut last_dirty = Instant::now();
    // bounded by the computer's life: one tick or one signal per pass
    loop {
        // SIGTERM first: it means stop now (docs/computers.md)
        tokio::select! {
            biased;
            _ = term.recv() => break,
            _ = tick.tick() => {}
        }
        if !alive(gateway) {
            ev!("boot.gateway_exited");
            stop(gateway, bridge.as_mut()).await;
            std::process::exit(1);
        }
        if let Some(b) = bridge.as_mut() {
            if let Ok(Some(status)) = b.try_wait() {
                restarts += 1;
                ev!("boot.bridge_exited", { "status": status.code(), "restarts": restarts });
                if restarts > BRIDGE_RESTARTS_MAX {
                    stop(gateway, None).await;
                    fail("the bridge keeps exiting");
                }
                bridge = spawn_bridge(card_timeout_s);
            }
        }
        // the managed skills again: the first as soon as there is an agent to
        // read them as, then on their cadence (sooner while the owner has no
        // skills fragment: the shell makes one), never two at once
        let skills_due = match &skills_task {
            None => !agents::hermes(&agents).is_empty(),
            Some(t) => {
                let found = *skills_found.lock().expect("the skills' state is never poisoned");
                t.is_finished() && last_skills.elapsed() >= Duration::from_millis(skills::next_install_ms(found, skills_every))
            }
        };
        if skills_due {
            skills_task = spawn_skills(&api, &agents::hermes(&agents), &owner, &skills_found, &quiet);
            last_skills = Instant::now();
        }
        // a desktop no one uses is stopped (desktop.rs); not while held, so
        // nothing under /data moves under a hold for it
        if !quiet.paused() && last_idle_look.elapsed() >= Duration::from_millis(screen_idle_every_ms) {
            last_idle_look = Instant::now();
            stop_idle_desktops(&agents::hermes(&agents), &home, screen_idle_ms, &stopping);
        }
        // Unsynced `fragment sync` checkouts (FIN-1117): checked off the wake
        // and first-reply path, only for agents with a checkout registry.
        let dirty_idle = dirty_task.as_ref().is_none_or(tokio::task::JoinHandle::is_finished);
        if dirty_idle && !quiet.paused() && last_dirty.elapsed() >= Duration::from_millis(dirty_every) {
            last_dirty = Instant::now();
            dirty_task = spawn_dirty(&agents::hermes(&agents), &dirty_state, &quiet);
        }
        // What waits on the platform (each call up to its 15 s), cut short by
        // SIGTERM: a slow platform never holds the stop. Cut, it is done
        // again at the next boot (a profile written whole again, a sync
        // whose commits are keyed by their content).
        let slow = async {
            // held, nothing new starts: the next tick after the hold goes does it
            if quiet.paused() {
                return;
            }
            let _busy = Busy::new(&quiet);
            // The computer's agents may change while it runs (docs/computers.md).
            if last_agents.elapsed() >= Duration::from_millis(AGENTS_EVERY_MS) {
                last_agents = Instant::now();
                match api.computer(false).await {
                    Ok(c) => {
                        agents_unread = false;
                        // the deployment's credential names changed (a release):
                        // every profile's config names them, which Hermes reads
                        // at its next start
                        if c.credential_env != credential_env {
                            credential_env = c.credential_env.clone();
                            // none whose files a restore is syncing (`restore`)
                            let running = restoring.lock().expect("the restores are never poisoned").running.keys().cloned().collect::<BTreeSet<String>>();
                            for a in agents::hermes(&agents).iter().filter(|a| c.agents.iter().any(|n| n.fragment == a.fragment) && !running.contains(&a.fragment)) {
                                let unsynced = dirty_for(&dirty_state, &a.fragment);
                                let ok = write_profile(&api, a, &home, ids, &route, &credential_env, &team, &unsynced).await;
                                record_credentials_result(&mut failed_connections, &a.fragment, ok);
                            }
                        }
                        // the deployment's models changed (a release): every
                        // profile names them, which Hermes reads at its next turn
                        if c.models.is_some() && c.models != Some(route.ids.clone()) {
                            route = hermes::Route::new(&model, c.models.as_ref());
                            ev!("profile.model_ids", { "ids": route.ids });
                            for a in agents::hermes(&agents).iter().filter(|a| c.agents.iter().any(|n| n.fragment == a.fragment)) {
                                let face = read_face(&api, a).await;
                                let unsynced = dirty_for(&dirty_state, &a.fragment);
                                write_config(&api, a, &hermes::profile_dir(&home, &a.fragment), ids, &route, &credential_env, &face, &team, &unsynced).await;
                            }
                        }
                        // each new agent's runtime, and every agent's again on
                        // its model's cadence: one that names another runtime
                        // now leaves Hermes as a removed agent does, and one
                        // that names Hermes again is added
                        let again = last_runtimes.elapsed() >= Duration::from_millis(models_every);
                        if again {
                            last_runtimes = Instant::now();
                        }
                        let (read, _) = with_runtimes(&api, c.agents, &runtime_names, again).await;
                        // another runtime's agent new here, switched to it, or
                        // whose last try failed: its own files restored on
                        // their own, and it ready for that runtime once they
                        // are (meanwhile in the roster, its turns held)
                        restore(&api, &read, &home, ids, &quiet, &restoring);
                        let running = restoring.lock().expect("the restores are never poisoned").running.keys().cloned().collect::<BTreeSet<String>>();
                        // one switched back to Hermes while a restore of its
                        // files runs waits alone (agents.rs, `until_restored`)
                        let now = agents::until_restored(&agents, read, &running);
                        let restored = restoring.lock().expect("the restores are never poisoned").done.clone();
                        let mut change = agents::diff(&agents::hermes(&agents), &agents::hermes(&now));
                        retry_failed_connections(&mut change, &now, &mut failed_connections);
                        if !change.is_empty() || ready_needs_publish(&now, &restored, &failed_connections, ready_now.as_deref()) {
                            (ready_now, published) = follow_agents(&api, &change, &now, &restoring, &mut failed_connections, &home, ids, &route, &credential_env, &team, &dirty_state).await;
                        } else {
                            published = restored;
                        }
                        serve_check(&home, &now, &restoring);
                        agents = now;
                    }
                    // once per outage: the next read that answers ends it
                    Err(e) if !agents_unread => {
                        agents_unread = true;
                        ev!("agents.unread", { "error": e.to_string() });
                    }
                    Err(_) => {}
                }
            }
            // each agent's model, as its owner last picked it (agent.json),
            // and its name, as it or its owner last named it
            if last_models.elapsed() >= Duration::from_millis(models_every) {
                last_models = Instant::now();
                // and its teammates, as they are named and doing now
                let faces;
                (faces, team) = team_of(&api, &agents, &home).await;
                for (a, face) in agents.iter().zip(&faces).filter(|(a, _)| agents::of_hermes(a)) {
                    let dir = hermes::profile_dir(&home, &a.fragment);
                    let unsynced = dirty_for(&dirty_state, &a.fragment);
                    write_config(&api, a, &dir, ids, &route, &credential_env, face, &team, &unsynced).await;
                    write_identity(a, &dir, ids, face);
                }
            }
            if last_sync.elapsed() > Duration::from_millis(sync_every) {
                last_sync = Instant::now();
                // another runtime's agent only once the bridge was told it
                // is ready (the ready file written), and no agent whose
                // files a restore is syncing: the restore is the one sync
                // of its files while it runs
                let running = restoring.lock().expect("the restores are never poisoned").running.keys().cloned().collect::<BTreeSet<String>>();
                for a in agents.iter().filter(|a| (agents::of_hermes(a) || published.contains(&agents::restored_key(a))) && !running.contains(&a.fragment)) {
                    // a Hermes agent's job may have changed: its role with it
                    if sync_own(&api, a, &home, &own).await.is_some_and(|d| d.pulled > 0) && agents::of_hermes(a) {
                        write_identity(a, &hermes::profile_dir(&home, &a.fragment), ids, &read_face(&api, a).await);
                    }
                }
            }
        };
        let stopped = tokio::select! {
            biased;
            _ = term.recv() => true,
            () = slow => false,
        };
        if stopped {
            break;
        }
    }
    ev!("boot.signal");
    stop(gateway, bridge.as_mut()).await;
    flush_and_exit().await
}

/// A stop's own state while the boot's steps run (`boot_main`): asked for,
/// and the bridge started meanwhile, if one was.
#[derive(Default)]
struct Booting {
    stopping: bool,
    bridge: Option<u32>,
}

/// Its disk's final flush, then the exit: whatever else runs (a browser in
/// its own session, a terminal's job) ended first, so its daemon unmounts
/// /data (FIN-1175).
async fn flush_and_exit() -> ! {
    if let Some(f) = tokio::task::spawn_blocking(fragment_bridge::disk::flush).await.ok().flatten() {
        ev!("boot.disk_flushed", { "flushed": f.flushed, "unmounted": f.unmounted, "ms": f.ms, "termed": f.ended.termed, "killed": f.ended.killed, "left": f.ended.left });
    }
    std::process::exit(0);
}

/// SIGTERM to the gateway and the bridge, then wait for them, at most
/// `STOP_MS_MAX`.
async fn stop(gateway: u32, mut bridge: Option<&mut Child>) {
    let t = Instant::now();
    signal(gateway, libc::SIGTERM);
    if let Some(c) = bridge.as_deref_mut() {
        signal(c.id(), libc::SIGTERM);
    }
    // bounded by STOP_MS_MAX
    while t.elapsed() < Duration::from_millis(STOP_MS_MAX) {
        let waiting = alive(gateway) || bridge.as_deref_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)));
        if !waiting {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    ev!("boot.stopped", { "ms": t.elapsed().as_millis() as u64, "gatewayLeft": alive(gateway) });
}

#[cfg(test)]
mod tests {
    use super::*;
    use fragment_bridge::runtime::{ClaudeSettings, Credential};

    fn multi_agent(work_is_b: bool) -> Agent {
        let tag_a = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let tag_b = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        Agent {
            fragment: "juniper--k3x9".into(),
            identity: "npub1juniper".into(),
            name: "Juniper".into(),
            owner: "npub1paul".into(),
            credentials: vec![
                Credential {
                    provider: "google".into(),
                    kind: "connection".into(),
                    env: vec!["GOOGLE_OAUTH_ACCESS_TOKEN".into()],
                    placeholder: format!("fcx_google_{tag_a}"),
                    hosts: vec!["www.googleapis.com".into()],
                    model_base: None,
                    account_id: Some("data_a".into()),
                    account: Some("a@acme.com".into()),
                    nickname: Some(if work_is_b { "Archive" } else { "Work" }.into()),
                    default: true,
                    access: Some("write".into()),
                    granted: vec!["gmail".into()],
                },
                Credential {
                    provider: "google".into(),
                    kind: "connection".into(),
                    env: vec![],
                    placeholder: format!("fcx_google_{tag_b}"),
                    hosts: vec!["www.googleapis.com".into()],
                    model_base: None,
                    account_id: Some("data_b".into()),
                    account: Some("b@acme.com".into()),
                    nickname: Some(if work_is_b { "Work" } else { "Personal" }.into()),
                    default: false,
                    access: Some("write".into()),
                    granted: vec!["gmail".into()],
                },
            ],
            key: None,
            runtime: None,
            claude: ClaudeSettings::default(),
        }
    }

    #[test]
    fn failed_connections_refresh_clears_stale_catalog_and_retries_cleanly() {
        let home = std::env::temp_dir().join(format!("hermes-boot-conn-refresh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let a1 = multi_agent(false);
        let dir = hermes::profile_dir(&home, &a1.fragment);
        std::fs::create_dir_all(&dir).expect("profile dir");

        // Initial write succeeds: Work -> A and FRAGMENT_CONNECTIONS_FILE is exported.
        assert!(write_credentials(&a1, &home, None));
        let conn_path = dir.join(hermes::CONNECTIONS_FILE);
        let env_path = dir.join(".env");
        let sh_path = dir.join(hermes::CREDENTIALS_FILE);
        let cat1: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&conn_path).expect("cat1")).expect("json");
        assert_eq!(cat1["providers"]["google"][0]["nickname"], "Work");
        assert!(std::fs::read_to_string(&env_path).expect("env1").contains("FRAGMENT_CONNECTIONS_FILE="));
        assert!(std::fs::read_to_string(&sh_path).expect("sh1").contains("export FRAGMENT_CONNECTIONS_FILE="));

        // Move Work from A to B while blocking connections.json replacement via a
        // directory at its temp path (fails std::fs::write with EISDIR even as root).
        let a2 = multi_agent(true);
        let blocker = conn_path.with_extension("fragment-tmp");
        std::fs::create_dir(&blocker).expect("blocker dir");

        let mut failed = BTreeSet::new();
        let ok = write_credentials(&a2, &home, None);
        assert!(!ok, "failed replacement must report false");
        record_credentials_result(&mut failed, &a2.fragment, ok);
        assert!(failed.contains(&a2.fragment));
        assert!(!conn_path.exists(), "stale connections.json must be removed on refresh failure");
        assert!(!std::fs::read_to_string(&env_path).expect("env2").contains("FRAGMENT_CONNECTIONS_FILE="), ".env omits stale catalog path");
        assert!(std::fs::read_to_string(&sh_path).expect("sh2").contains("unset FRAGMENT_CONNECTIONS_FILE\n"), "credentials.sh unsets stale catalog path");

        // Next poll with unchanged agent list still schedules a retry via failed_connections.
        let mut change = agents::diff(std::slice::from_ref(&a2), std::slice::from_ref(&a2));
        assert!(change.is_empty());
        retry_failed_connections(&mut change, std::slice::from_ref(&a2), &mut failed);
        assert_eq!(change.credentials.len(), 1);
        assert_eq!(change.credentials[0].fragment, a2.fragment);

        // Clear the failure and retry: fresh Work -> B catalog is written and env restored.
        std::fs::remove_dir(&blocker).expect("removed blocker");
        let ok = write_credentials(&a2, &home, None);
        assert!(ok, "retry must succeed");
        record_credentials_result(&mut failed, &a2.fragment, ok);
        assert!(failed.is_empty());
        let cat2: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&conn_path).expect("cat2")).expect("json");
        assert_eq!(cat2["providers"]["google"][0]["nickname"], "Archive");
        assert_eq!(cat2["providers"]["google"][1]["nickname"], "Work");
        assert_eq!(cat2["providers"]["google"][1]["placeholder"], "fcx_google_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
        assert!(std::fs::read_to_string(&env_path).expect("env3").contains("FRAGMENT_CONNECTIONS_FILE="));
        assert!(std::fs::read_to_string(&sh_path).expect("sh3").contains("export FRAGMENT_CONNECTIONS_FILE="));

        let _ = std::fs::remove_dir_all(&home);
    }

    /// Goal: when the profile directory becomes read-only so BOTH replacement
    /// AND unlink of `connections.json` fail (leaving the stale `Work -> A`
    /// catalog readable on disk), `write_credentials_in` reports failure,
    /// `write_ready_in` drops the agent from `ready.json["runtimes"]` (blocking
    /// new turns AND existing shells via `FRAGMENT_READY_FILE`), and once
    /// writable again a retry updates `connections.json` to `Work -> B` and
    /// restores readiness so existing shells resolve `Work` to B.
    #[test]
    fn readonly_profile_replacement_and_unlink_failure_blocks_selection_until_retry() {
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!("hermes-boot-ro-conn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        let run_dir = root.join("run");
        std::fs::create_dir_all(&run_dir).expect("run dir");

        let a1 = multi_agent(false);
        let a2 = multi_agent(true);
        let dir = hermes::profile_dir(&home, &a1.fragment);
        std::fs::create_dir_all(&dir).expect("profile dir");
        let conn_path = dir.join(hermes::CONNECTIONS_FILE);
        let env_path = dir.join(".env");
        let sh_path = dir.join(hermes::CREDENTIALS_FILE);
        let ready_path = ready_path_in(&run_dir);

        // Initial write succeeds: Work -> A, FRAGMENT_READY_FILE exported, agent ready.
        assert!(write_credentials_in(&a1, &home, &run_dir, None));
        let restored: agents::Restored = [agents::restored_key(&a1)].into_iter().collect();
        let mut failed = BTreeSet::new();
        write_ready_in(&run_dir, std::slice::from_ref(&a1), &restored, &failed, &home);
        assert!(std::fs::read_to_string(&env_path).expect("env1").contains(&format!("FRAGMENT_READY_FILE={}", ready_path.display())));
        assert!(std::fs::read_to_string(&sh_path).expect("sh1").contains(&format!("export FRAGMENT_READY_FILE='{}'", ready_path.display())));
        let ready1: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&ready_path).expect("ready1")).expect("json");
        assert_eq!(ready1["runtimes"][&a1.fragment], "hermes");

        // Extract the real `/usr/local/bin/gws` wrapper from the Hermes Dockerfile
        // so we verify existing-shell behavior end-to-end when python3 is available.
        let dockerfile = include_str!("../../Dockerfile");
        let marker = "COPY --chmod=0755 <<'EOF' /usr/local/bin/gws\n";
        let start = dockerfile.find(marker).expect("gws marker") + marker.len();
        let end = start + dockerfile[start..].find("\nEOF\n").expect("gws EOF");
        let gws_script = dockerfile[start..end].replace("exec /opt/gws/gws \"$@\"", "printf '%s' \"${GOOGLE_WORKSPACE_CLI_TOKEN:-}\"");
        let gws_path = root.join("gws");
        std::fs::write(&gws_path, gws_script).expect("gws script");
        std::fs::set_permissions(&gws_path, std::fs::Permissions::from_mode(0o755)).expect("chmod gws");
        let has_python = Command::new("python3").arg("--version").output().is_ok_and(|o| o.status.success());
        let run_gws = || {
            Command::new(&gws_path)
                .env("FRAGMENT_AS_AGENT", &a1.fragment)
                .env("FRAGMENT_CONNECTIONS_FILE", &conn_path)
                .env("FRAGMENT_READY_FILE", &ready_path)
                .env("GOOGLE_ACCOUNT", "Work")
                .output()
                .expect("run gws")
        };
        if has_python {
            let out = run_gws();
            assert!(out.status.success(), "initial gws failed: {}", String::from_utf8_lossy(&out.stderr));
            assert_eq!(String::from_utf8_lossy(&out.stdout), "fcx_google_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        }

        // Simulate read-only profile filesystem: make files 0444 and dir 0555 so
        // replacement, unlink, truncate, and .env/credentials.sh writes ALL fail.
        for f in [&conn_path, &env_path, &sh_path] {
            std::fs::set_permissions(f, std::fs::Permissions::from_mode(0o444)).expect("ro file");
        }
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).expect("ro dir");

        // SAFETY: geteuid has no preconditions.
        let is_root = unsafe { libc::geteuid() } == 0;
        let ok = if is_root {
            // Root bypasses 0555/0444 DAC checks; exercise the exact failure state
            // directly so the ready-file refusal + retry recovery still run as root.
            false
        } else {
            write_credentials_in(&a2, &home, &run_dir, None)
        };
        assert!(!ok, "read-only profile dir must fail refresh");
        // Stale catalog STILL exists and STILL maps Work -> A (replace + unlink + truncate all failed).
        let stale: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&conn_path).expect("stale cat readable")).expect("json");
        assert_eq!(stale["providers"]["google"][0]["nickname"], "Work");
        assert_eq!(stale["providers"]["google"][0]["placeholder"], "fcx_google_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");

        record_credentials_result(&mut failed, &a2.fragment, ok);
        write_ready_in(&run_dir, std::slice::from_ref(&a2), &restored, &failed, &home);
        let ready_failed: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&ready_path).expect("ready failed")).expect("json");
        assert!(ready_failed["runtimes"].get(&a2.fragment).is_none(), "failed agent must be removed from ready.json runtimes: {ready_failed}");

        // Existing shell with stale FRAGMENT_CONNECTIONS_FILE still readable MUST refuse Work -> A!
        if has_python {
            let out = run_gws();
            assert!(!out.status.success(), "existing shell must refuse while catalog refresh is failed");
            assert!(out.stdout.is_empty(), "must never emit stale placeholder A: {}", String::from_utf8_lossy(&out.stdout));
            assert!(String::from_utf8_lossy(&out.stderr).contains("refreshing"), "stderr: {}", String::from_utf8_lossy(&out.stderr));
        }

        // Recovery: restore permissions, retry via retry_failed_connections, verify Work -> B!
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("rw dir");
        for f in [&conn_path, &env_path, &sh_path] {
            std::fs::set_permissions(f, std::fs::Permissions::from_mode(0o644)).expect("rw file");
        }
        let mut change = agents::diff(std::slice::from_ref(&a2), std::slice::from_ref(&a2));
        retry_failed_connections(&mut change, std::slice::from_ref(&a2), &mut failed);
        assert_eq!(change.credentials.len(), 1);

        let ok = write_credentials_in(&a2, &home, &run_dir, None);
        assert!(ok, "retry must succeed after recovery");
        record_credentials_result(&mut failed, &a2.fragment, ok);
        assert!(failed.is_empty());
        write_ready_in(&run_dir, std::slice::from_ref(&a2), &restored, &failed, &home);
        let ready_ok: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&ready_path).expect("ready ok")).expect("json");
        assert_eq!(ready_ok["runtimes"][&a2.fragment], "hermes");

        if has_python {
            let out = run_gws();
            assert!(out.status.success(), "recovered gws failed: {}", String::from_utf8_lossy(&out.stderr));
            assert_eq!(String::from_utf8_lossy(&out.stdout), "fcx_google_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    /// Goal: if a failed catalog refresh removed an agent from the ready file,
    /// a subsequent retry repairs the catalog and clears `failed_connections`,
    /// and publishing the ready file then fails once (e.g. full runtime fs),
    /// `write_ready_in` returns `None` so the very next unchanged poll still
    /// sees `ready_needs_publish == true` and restores the agent once the write
    /// succeeds.
    #[test]
    fn failed_ready_publish_after_catalog_recovery_retries_on_unchanged_poll() {
        let root = std::env::temp_dir().join(format!("hermes-boot-ready-retry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        let run_dir = root.join("run");
        std::fs::create_dir_all(&run_dir).expect("run dir");

        let a1 = multi_agent(false);
        let a2 = multi_agent(true);
        let dir = hermes::profile_dir(&home, &a1.fragment);
        std::fs::create_dir_all(&dir).expect("profile dir");
        let ready_path = ready_path_in(&run_dir);
        let restored: agents::Restored = [agents::restored_key(&a1)].into_iter().collect();
        let mut failed = BTreeSet::new();

        // 1. Healthy initial state: agent is ready.
        assert!(write_credentials_in(&a1, &home, &run_dir, None));
        let mut ready_now = write_ready_in(&run_dir, std::slice::from_ref(&a1), &restored, &failed, &home);
        assert!(ready_now.is_some());
        assert!(!ready_needs_publish(std::slice::from_ref(&a1), &restored, &failed, ready_now.as_deref()));

        // 2. Catalog refresh fails and drops agent from readiness on disk.
        record_credentials_result(&mut failed, &a2.fragment, false);
        ready_now = write_ready_in(&run_dir, std::slice::from_ref(&a2), &restored, &failed, &home);
        assert!(ready_now.is_some());
        let dropped: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&ready_path).expect("dropped")).expect("json");
        assert!(dropped["runtimes"].get(&a2.fragment).is_none());

        // 3. Catalog repair succeeds and clears `failed`, but publishing ready file fails once.
        assert!(write_credentials_in(&a2, &home, &run_dir, None));
        record_credentials_result(&mut failed, &a2.fragment, true);
        assert!(failed.is_empty());
        let ready_blocker = ready_path.with_extension("fragment-tmp");
        std::fs::create_dir(&ready_blocker).expect("ready blocker");
        ready_now = write_ready_in(&run_dir, std::slice::from_ref(&a2), &restored, &failed, &home);
        assert!(ready_now.is_none(), "failed ready publish must return None");
        // Disk still holds the excluded state while failed_connections is empty.
        let still_dropped: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&ready_path).expect("still dropped")).expect("json");
        assert!(still_dropped["runtimes"].get(&a2.fragment).is_none());

        // 4. An unchanged poll (empty diff, empty failed_connections) MUST still retry publish.
        let mut change = agents::diff(std::slice::from_ref(&a2), std::slice::from_ref(&a2));
        retry_failed_connections(&mut change, std::slice::from_ref(&a2), &mut failed);
        assert!(change.is_empty());
        assert!(ready_needs_publish(std::slice::from_ref(&a2), &restored, &failed, ready_now.as_deref()));

        // 5. Once runtime fs is writable again, retry restores the agent in the ready file.
        std::fs::remove_dir(&ready_blocker).expect("removed ready blocker");
        ready_now = write_ready_in(&run_dir, std::slice::from_ref(&a2), &restored, &failed, &home);
        assert!(ready_now.is_some());
        assert!(!ready_needs_publish(std::slice::from_ref(&a2), &restored, &failed, ready_now.as_deref()));
        let restored_json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&ready_path).expect("restored")).expect("json");
        assert_eq!(restored_json["runtimes"][&a2.fragment], "hermes");

        let _ = std::fs::remove_dir_all(&root);
    }

    /// Goal: Claude Code's program, as its link names it, is read whole once
    /// (`claude-warm`). Valid: the version the link names, every byte once
    /// whatever the parts; a file in place of the link is read too.
    /// Invalid: no install reads nothing; a link to what is no file is
    /// refused. Bound: no more than `max` is read.
    #[test]
    fn claude_warm_reads_the_version_its_link_names() {
        let root = std::env::temp_dir().join(format!("hermes-boot-claude-warm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let versions = root.join(".local/share/claude/versions");
        std::fs::create_dir_all(&versions).unwrap();
        std::fs::create_dir_all(root.join(".local/bin")).unwrap();
        let link = root.join(".local/bin/claude");
        assert!(warm(&link, CLAUDE_WARM_BYTES_MAX, CLAUDE_WARM_PARTS).unwrap().is_none(), "nothing installed, nothing read");

        std::fs::write(versions.join("2.1.316"), vec![7u8; (3 << 20) + 1]).unwrap();
        std::fs::write(versions.join("2.1.317"), vec![7u8; 5]).unwrap();
        std::os::unix::fs::symlink(versions.join("2.1.316"), &link).unwrap();
        let w = warm(&link, CLAUDE_WARM_BYTES_MAX, CLAUDE_WARM_PARTS).unwrap().unwrap();
        assert_eq!((w.version.as_deref(), w.bytes), (Some("2.1.316"), (3 << 20) + 1), "every byte once, in parts");
        for parts in [0, 1, 3, 64] {
            assert_eq!(warm(&link, CLAUDE_WARM_BYTES_MAX, parts).unwrap().unwrap().bytes, (3 << 20) + 1, "in {parts} parts");
        }
        assert_eq!(warm(&link, 1 << 20, CLAUDE_WARM_PARTS).unwrap().unwrap().bytes, 1 << 20, "at most max");

        // updated while awake: the next start reads the version it names now
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(versions.join("2.1.317"), &link).unwrap();
        let w = warm(&link, CLAUDE_WARM_BYTES_MAX, CLAUDE_WARM_PARTS).unwrap().unwrap();
        assert_eq!((w.version.as_deref(), w.bytes), (Some("2.1.317"), 5));

        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(&versions, &link).unwrap();
        assert!(warm(&link, CLAUDE_WARM_BYTES_MAX, CLAUDE_WARM_PARTS).unwrap_err().ends_with("not a file"));
        // a pipe no one writes: refused at once, never waited on
        let pipe = versions.join("pipe");
        let c = std::ffi::CString::new(pipe.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: a valid C string, for this call alone.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(&pipe, &link).unwrap();
        assert!(warm(&link, CLAUDE_WARM_BYTES_MAX, CLAUDE_WARM_PARTS).unwrap_err().ends_with("not a file"));

        std::fs::remove_file(&link).unwrap();
        std::fs::write(&link, b"#!/bin/sh\n").unwrap();
        let w = warm(&link, CLAUDE_WARM_BYTES_MAX, CLAUDE_WARM_PARTS).unwrap().unwrap();
        assert_eq!((w.version, w.bytes), (None, 10));

        let _ = std::fs::remove_dir_all(&root);
    }
}
