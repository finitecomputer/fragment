//! `fragment-bridge`: the process a computer image runs to connect its agent
//! runtime to the fragment API (docs/computers.md).
//!
//! ```text
//! fragment-bridge run      the bridge (BRIDGE_RUNTIME=relay|script, run for
//!                          every agent that names no other runtime), and
//!                          its screens on BRIDGE_SCREEN_LISTEN
//! fragment-bridge version
//! fragment-bridge move copy|check --ms <bound>
//!                          a move onto a disk's steps (moving.rs), the
//!                          stub's `computer-move`
//! ```
//!
//! Its settings are environment variables (docs/bridge.md, "Settings");
//! secrets are files named by path, never values.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use fragment_bridge::driver::{self, Config};
use fragment_bridge::engine::Settings;
use fragment_bridge::runtime::relay::{Relay, RelayConfig};
use fragment_bridge::runtime::script::{Script, ScriptConfig};
use fragment_bridge::runtime::antigravity::{self, Antigravity};
use fragment_bridge::runtime::claude::{self, Claude};
use fragment_bridge::runtime::cli::{self, CliConfig};
use fragment_bridge::runtime::codex::{self, Codex};
use fragment_bridge::runtime::{Runtime, Runtimes};
use fragment_bridge::{ev, limits, screen};

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

fn env_or(name: &str, default: &str) -> String {
    env(name).unwrap_or_else(|| default.to_string())
}

fn fail(why: &str) -> ! {
    ev!("bridge.misconfigured", { "why": why });
    std::process::exit(2);
}

fn parse_ms(name: &str, default: u64) -> u64 {
    match env(name) {
        Some(v) => v.parse().unwrap_or_else(|_| fail(&format!("{name} is not a number of ms"))),
        None => default,
    }
}

/// The runtimes the bridge runs: the default (`runtime()`), and each coding
/// agent's CLI (Claude Code, Codex, Antigravity) for agents whose
/// `agent.json` names it, only where the image sets its `BRIDGE_<NAME>_BIN`
/// (docs/bridge.md, "The coding agents' runtimes").
fn runtimes() -> Runtimes {
    let mut r = Runtimes::from(runtime());
    if let Some(config) = cli_config("CLAUDE", claude::config_dir, claude::INSTALLER) {
        r = r.with(claude::NAME, Box::new(Claude { config }));
    }
    if let Some(config) = cli_config("CODEX", codex::config_dir, codex::INSTALLER) {
        r = r.with(codex::NAME, Box::new(Codex { config }));
    }
    if let Some(config) = cli_config("ANTIGRAVITY", antigravity::config_dir, antigravity::INSTALLER) {
        r = r.with(antigravity::NAME, Box::new(Antigravity { config }));
    }
    r
}

/// A coding agent's CLI runtime, from its `BRIDGE_<NAME>_*` settings: none
/// unless the image sets its `BIN`. Its `HOME` is the person's, where they
/// installed it and signed in (its own folder, `config_dir`, in it): the
/// agent runs that same CLI. Its person installs it from a turn's card
/// (Paul, FIN-233), with its maker's installer, or the stand-in a test
/// image names.
fn cli_config(name: &str, config_dir: fn(&std::path::Path) -> PathBuf, installer: &str) -> Option<CliConfig> {
    let var = |k: &str| format!("BRIDGE_{name}_{k}");
    let bin = env(&var("BIN"))?;
    let run_as = env(&var("USER")).map(|u| {
        let (uid, gid) = u.split_once(':').unwrap_or_else(|| fail(&format!("{} is uid:gid", var("USER"))));
        (uid.parse().unwrap_or_else(|_| fail(&format!("{}'s uid is a number", var("USER")))), gid.parse().unwrap_or_else(|_| fail(&format!("{}'s gid is a number", var("USER")))))
    });
    let home = PathBuf::from(env_or(&var("HOME"), &format!("/data/{}", name.to_lowercase())));
    Some(CliConfig {
        bin: PathBuf::from(bin),
        config_dir: config_dir(&home),
        home,
        work_dir: PathBuf::from(env_or(&var("WORK_DIR"), "/data/work")),
        state_dir: PathBuf::from(env_or(&var("STATE_DIR"), &format!("/data/bridge/{}", name.to_lowercase()))),
        model: env(&var("MODEL")),
        idle: Duration::from_millis(parse_ms(&var("IDLE_MS"), 300_000)),
        drain: Duration::from_millis(cli::DRAIN_MS_DEFAULT),
        run_as,
        installer: Some(env_or(&var("INSTALLER"), installer)),
    })
}

/// The runtime agents that name none run (`runtime::DEFAULT`): Hermes'
/// Relay, or the stub's scripted agent standing in for it.
fn runtime() -> Box<dyn Runtime> {
    match env_or("BRIDGE_RUNTIME", "relay").as_str() {
        "relay" => {
            let listen: SocketAddr = env_or("BRIDGE_RELAY_LISTEN", "127.0.0.1:8650").parse().unwrap_or_else(|_| fail("BRIDGE_RELAY_LISTEN is not host:port"));
            let secret_file = env("BRIDGE_RELAY_SECRET_FILE").unwrap_or_else(|| fail("BRIDGE_RELAY_SECRET_FILE names the Relay secret's file"));
            let secret = std::fs::read_to_string(&secret_file).unwrap_or_else(|e| fail(&format!("{secret_file}: {e}"))).trim().to_string();
            if secret.len() < 32 {
                fail("the Relay secret is at least 32 characters");
            }
            let config = RelayConfig {
                listen,
                gateway_id: env_or("GATEWAY_RELAY_ID", "fragment-computer"),
                secret,
                media_dir: PathBuf::from(env_or("BRIDGE_RELAY_MEDIA_DIR", "/tmp/bridge-relay-media")),
                media_max_bytes: limits::SCRATCH_MAX_BYTES,
                // a test's fake servers, local and plain http (runtime/relay/fetch.rs)
                media_local: match env("BRIDGE_MEDIA_LOCAL").as_deref() {
                    None | Some("") => false,
                    Some("allow") => true,
                    Some(_) => fail("BRIDGE_MEDIA_LOCAL is `allow`, or unset"),
                },
                home: Some(PathBuf::from(env_or("BRIDGE_RELAY_HOME", "/data/hermes"))),
            };
            // bound here, at the start: a port in use says so at once
            let listener = std::net::TcpListener::bind(listen).unwrap_or_else(|e| fail(&format!("listen {listen}: {e}")));
            Box::new(Relay { config, listener })
        }
        "script" => Box::new(Script { config: ScriptConfig { pace: Duration::from_millis(parse_ms("BRIDGE_SCRIPT_PACE_MS", 40)), scratch: PathBuf::from(env_or("BRIDGE_SCRIPT_SCRATCH", "/tmp/bridge-script")), data: PathBuf::from(env_or("BRIDGE_SCRIPT_DATA", "/data")), memory: Some(PathBuf::from(env_or("BRIDGE_SCRIPT_MEMORY", "/data/script"))) } }),
        other => fail(&format!("BRIDGE_RUNTIME {other:?} is neither relay nor script")),
    }
}

/// `BRIDGE_HELD_LEAVE_OUT`: what the save may leave out (whitespace
/// between), each a pattern the platform takes.
fn left_out() -> Vec<String> {
    let patterns: Vec<String> = env("BRIDGE_HELD_LEAVE_OUT").map(|v| v.split_whitespace().map(str::to_string).collect()).unwrap_or_default();
    if patterns.len() > limits::HELD_PATTERNS_MAX || !patterns.iter().all(|p| driver::left_out_ok(p)) {
        fail(&format!("BRIDGE_HELD_LEAVE_OUT is at most {} patterns of letters, digits and ._-/*?[]", limits::HELD_PATTERNS_MAX));
    }
    patterns
}

fn screen_config() -> Option<screen::ScreenConfig> {
    let listen: SocketAddr = env("BRIDGE_SCREEN_LISTEN")?.parse().unwrap_or_else(|_| fail("BRIDGE_SCREEN_LISTEN is not host:port"));
    // one display for every agent was the cut model: each agent's is its own now
    if env("BRIDGE_SCREEN_RFB").is_some() {
        fail("BRIDGE_SCREEN_RFB is gone: name each agent's display in BRIDGE_SCREENS_FILE");
    }
    let screens_file = env("BRIDGE_SCREENS_FILE").map(PathBuf::from);
    let start = env("BRIDGE_SCREEN_START").map(|s| s.split_whitespace().map(str::to_string).collect());
    // bound here, at the start; a port in use leaves the bridge without a
    // screen, as a screen that fails does (driver.rs), not without agents
    let listener = match std::net::TcpListener::bind(listen) {
        Ok(l) => Arc::new(l),
        Err(e) => {
            ev!("screen.failed", { "error": format!("screen listen {listen}: {e}") });
            return None;
        }
    };
    Some(screen::ScreenConfig { listener, dir: PathBuf::from(env_or("BRIDGE_SCREEN_DIR", "/opt/fragment/screen")), screens_file, start })
}

/// `BRIDGE_SIMPLEX_BIN` and the rest: SimpleX, when the image names its
/// core (simplex/run.rs); unset, none, and nothing of it runs.
fn simplex_config() -> Option<fragment_bridge::simplex::run::Config> {
    let bin = PathBuf::from(env("BRIDGE_SIMPLEX_BIN")?);
    if !bin.is_absolute() {
        fail("BRIDGE_SIMPLEX_BIN is the core's absolute path");
    }
    let dir = PathBuf::from(env_or("BRIDGE_SIMPLEX_DIR", "/data/simplex"));
    if !dir.is_absolute() {
        fail("BRIDGE_SIMPLEX_DIR is an absolute path");
    }
    Some(fragment_bridge::simplex::run::Config { bin, dir, smp: env("BRIDGE_SIMPLEX_SMP"), xftp: env("BRIDGE_SIMPLEX_XFTP") })
}

/// SIGTERM (or SIGINT) turns `stop` true; the process is gone within
/// `SHUTDOWN_MS_MAX` of it, whatever is left (docs/computers.md).
fn on_signal(stop: tokio::sync::watch::Sender<bool>, disk: bool) {
    tokio::spawn(async move {
        use tokio::signal::unix::{signal, SignalKind};
        let mut term = signal(SignalKind::terminate()).expect("a SIGTERM handler");
        let mut int = signal(SignalKind::interrupt()).expect("a SIGINT handler");
        tokio::select! {
            _ = term.recv() => {}
            _ = int.recv() => {}
        }
        ev!("bridge.signal", { "graceMs": limits::SHUTDOWN_MS_MAX });
        let _ = stop.send(true);
        tokio::time::sleep(Duration::from_millis(limits::SHUTDOWN_MS_MAX)).await;
        ev!("bridge.forced_exit");
        // no SimpleX core outlives the bridge, even now
        fragment_bridge::simplex::run::kill_cores();
        // nor is its disk's final flush cut short (`flush_disk`), nor the
        // stub's script's `linger-at-stop` past it
        if disk {
            flush_disk().await;
            fragment_bridge::runtime::script::linger().await;
        }
        std::process::exit(0);
    });
}

/// Its disk mounted on /data before anything reads it (the stub's:
/// fragment_bridge::disk). A head that will not open is said to the
/// platform, which destroys this start and starts again from the head
/// before it; any other failure to mount, the bridge exits.
async fn mount_disk() {
    use fragment_bridge::disk::{self, Unmounted};
    let mounted = tokio::task::spawn_blocking(|| disk::start().map_err(Unmounted::Failed).and_then(disk::Mounting::wait)).await.unwrap_or_else(|e| Err(Unmounted::Failed(e.to_string())));
    match mounted {
        Ok(m) => ev!("bridge.disk_mounted", { "ms": m.ms, "misses": m.misses }),
        Err(e @ (Unmounted::Unusable(_) | Unmounted::Blank(_) | Unmounted::Unmountable(_))) => {
            let (why, blank, unmountable) = match e {
                Unmounted::Blank(why) => (why, true, false),
                Unmounted::Unmountable(why) => (why, false, true),
                Unmounted::Unusable(why) | Unmounted::Failed(why) => (why, false, false),
            };
            ev!("bridge.disk_unusable", { "why": why, "blank": blank, "unmountable": unmountable });
            match fragment_bridge::api::Api::new(disk::ROUTE) {
                Ok(a) => match a.disk_unusable(&why, blank, unmountable).await {
                    // its start destroys it (`disk::TOLD_WAIT_MS`)
                    Ok(true) => tokio::time::sleep(Duration::from_millis(disk::TOLD_WAIT_MS)).await,
                    Ok(false) => ev!("bridge.disk_unusable_untold", { "error": "not taken: this life is not the one running" }),
                    Err(e) => ev!("bridge.disk_unusable_untold", { "error": e.to_string() }),
                },
                Err(e) => ev!("bridge.disk_unusable_untold", { "error": e }),
            }
            std::process::exit(3);
        }
        Err(Unmounted::Failed(why)) => fail(&format!("its disk: {why}")),
    }
}

/// Its disk's final flush, waited for (fragment_bridge::disk::flush).
async fn flush_disk() {
    if let Some(f) = tokio::task::spawn_blocking(fragment_bridge::disk::flush).await.ok().flatten() {
        ev!("bridge.disk_flushed", { "flushed": f.flushed, "unmounted": f.unmounted, "ms": f.ms, "termed": f.ended.termed, "killed": f.ended.killed, "left": f.ended.left });
    }
}

#[tokio::main]
async fn main() {
    let cmd = std::env::args().nth(1).unwrap_or_else(|| "run".into());
    let (stop_tx, stop) = tokio::sync::watch::channel(false);
    match cmd.as_str() {
        "version" => {
            println!("fragment-bridge {}", env!("CARGO_PKG_VERSION"));
        }
        // the stub copies no database under its hold: nothing held to put
        "move" => fragment_bridge::moving::main(&std::env::args().skip(2).collect::<Vec<_>>(), &[], &[]),
        // the start's pin, checked against the runtime's own answer in the
        // background (fragment_bridge::hosts): an image whose boot pins the
        // names itself (Hermes') runs it beside, past its exec of s6
        "pin-check" => {
            if let Some(pin) = env(fragment_bridge::hosts::PIN_ENV).and_then(|v| fragment_bridge::hosts::address(&v).ok()) {
                fragment_bridge::hosts::check(pin).await;
            }
        }
        "run" => {
            // the stub's PID 1 pins the platform's names first, before
            // anything looks one up (fragment_bridge::hosts); an image whose
            // boot does (Hermes') runs its bridge without
            if env("BRIDGE_PINS_HOSTS").is_some_and(|v| v == "1") {
                if let Some(pin) = fragment_bridge::hosts::pin_from_env() {
                    tokio::spawn(fragment_bridge::hosts::check(pin));
                }
            }
            // the stub's PID 1 owns its disk (fragment_bridge::disk); an image
            // whose boot does (Hermes') runs its bridge without
            let disk = env("BRIDGE_MOUNTS_DISK").is_some_and(|v| v == "1") && fragment_bridge::disk::wanted();
            on_signal(stop_tx, disk);
            let api = env("FRAGMENT_API").unwrap_or_else(|| fail("FRAGMENT_API is the fragment API's address"));
            if disk {
                mount_disk().await;
            }
            let cfg = Config {
                api,
                state_dir: PathBuf::from(env_or("BRIDGE_STATE_DIR", "/data/bridge")),
                media_dir: PathBuf::from(env_or("BRIDGE_MEDIA_DIR", "/tmp/bridge-media")),
                media_max_bytes: limits::SCRATCH_MAX_BYTES,
                restore_pending: env("RESTORE_PENDING").is_some_and(|v| v == "1"),
                restored: PathBuf::from(env_or("BRIDGE_RESTORED", "/run/computer/restored")),
                hold: PathBuf::from(env_or("BRIDGE_HOLD", "/run/computer/hold")),
                held: PathBuf::from(env_or("BRIDGE_HELD", "/run/computer/held")),
                saving: PathBuf::from(env_or("BRIDGE_SAVING", "/run/computer/saving")),
                left_out: left_out(),
                settings: Settings { prompt_ttl_ms: parse_ms("BRIDGE_PROMPT_TTL_MS", limits::PROMPT_TTL_MS_DEFAULT), turn_idle_ms: parse_ms("BRIDGE_TURN_IDLE_MS", limits::TURN_IDLE_MS_MAX) },
                agents_file: env("BRIDGE_AGENTS_FILE").map(PathBuf::from),
                screen: screen_config(),
                keepalive_ping: Duration::from_millis(match parse_ms("BRIDGE_KEEPALIVE_PING_MS", limits::KEEPALIVE_PING_MS) {
                    0 => fail("BRIDGE_KEEPALIVE_PING_MS is more than 0"),
                    ms => ms,
                }),
                list_every: Duration::from_millis(match parse_ms("BRIDGE_LIST_EVERY_MS", limits::DISCOVER_EVERY_MS) {
                    0 => fail("BRIDGE_LIST_EVERY_MS is more than 0"),
                    ms => ms,
                }),
                simplex: simplex_config(),
            };
            ev!("bridge.boot", { "computer": env("FRAGMENT_COMPUTER"), "image": env("FRAGMENT_IMAGE"), "restorePending": cfg.restore_pending, "agentsFile": cfg.agents_file.as_ref().map(|p| p.display().to_string()), "simplex": cfg.simplex.is_some() });
            let ran = driver::run(cfg, runtimes(), stop).await;
            // its SimpleX cores stopped and reaped first, within the shutdown's bound
            fragment_bridge::simplex::run::stop_cores(Duration::from_millis(limits::SHUTDOWN_MS_MAX / 2)).await;
            if disk {
                // the stub's script's `at-stop` writes, which only this
                // flush ships (none on any other runtime)
                fragment_bridge::runtime::script::write_at_stop().await;
                flush_disk().await;
                // and its `linger-at-stop`, a guest that stays up past its
                // flush (FIN-1194's lane)
                fragment_bridge::runtime::script::linger().await;
            }
            match ran {
                Ok(()) => std::process::exit(0),
                Err(e) => {
                    ev!("bridge.failed", { "error": e.to_string() });
                    std::process::exit(1);
                }
            }
        }
        other => fail(&format!("{other:?}: run, version or move")),
    }
}
