//! What the cell's crate builds beside the cell (cell/src/lib.rs, "Two
//! Workers, one crate"): the admin Worker, the disks' cleaner Worker, and
//! SearchIndex's, the Computer's, the Registry's and FiniteAgent's own Wasm
//! modules, each a build of the same crate with its feature alone.
//!
//! Each release build is one rustc that links the whole crate into one
//! codegen unit (cell/Cargo.toml, `lto`, `codegen-units`), so on one core,
//! and cargo builds one at a time in a target directory. In turn, the seven
//! took 6 to 12 minutes of a CI run with three cores idle. So a release
//! builds the modules in two lanes beside the cell, each lane with a target
//! directory of its own (`cell/target/lane-<n>`): three builds at once,
//! which four cores and 16 GB hold, for two more copies of the
//! dependencies' builds, not six. `cargo xtask dev` keeps to one directory
//! and builds in turn: its modules are mostly reused (build.rs,
//! `reuse_modules`), and a developer's disk holds many checkouts.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::{Context, Result};
use fragment_devstack as devstack;

use crate::build::{self, Wasm};

/// A Worker or a module the crate builds beside the cell.
pub struct Module {
    /// Its build's directory, in `cell/`.
    pub out_dir: &'static str,
    /// Its feature, the build's only one.
    pub feature: &'static str,
    /// What it is, in the build's last line.
    pub named: &'static str,
    pub wasm: Wasm,
}

/// Every one of them, once, in the lanes a release builds them in: each
/// lane about as long as the other (2026-12-23: 223 and 204 seconds in
/// turn), and neither longer than the cell's own build beside them.
pub const LANES: [[Module; 3]; 2] = [
    [
        Module { out_dir: build::COMPUTER_BUILD, feature: "computer", named: "the Computer's module", wasm: Wasm::COMPUTER },
        Module { out_dir: build::ADMIN_BUILD, feature: "admin", named: "the admin Worker", wasm: Wasm::ADMIN },
        Module { out_dir: build::CLEANER_BUILD, feature: "cleaner", named: "the cleaner Worker", wasm: Wasm::CLEANER },
    ],
    [
        Module { out_dir: build::REGISTRY_BUILD, feature: "registry", named: "the Registry's module", wasm: Wasm::REGISTRY },
        Module { out_dir: build::FINITE_AGENT_BUILD, feature: "finite_agent", named: "FiniteAgent's module", wasm: Wasm::FINITE_AGENT },
        Module { out_dir: build::SEARCH_INDEX_BUILD, feature: "search_index", named: "SearchIndex's module", wasm: Wasm::SEARCH_INDEX },
    ],
];

/// A lane's target directory, in `cell/`.
pub fn lane_target(cell: &Path, lane: usize) -> PathBuf {
    cell.join(format!("target/lane-{}", lane + 1))
}

/// worker-build for `module`, its cargo building in `target` (the cell's
/// own when None). `aside` holds what it says until it is done, then says
/// it whole: builds under way at once would mix their lines.
pub fn build(cell: &Path, args: &[&str], flags: &str, module: &Module, target: Option<&Path>, aside: bool) -> Result<()> {
    let Module { out_dir, feature, .. } = module;
    let mut cmd = devstack::outside_cargo("worker-build");
    cmd.args(args)
        .args(["--out-dir", out_dir, "--", "--no-default-features", "--features", feature])
        .env("CARGO_ENCODED_RUSTFLAGS", flags)
        .current_dir(cell);
    if let Some(target) = target {
        // worker-build reads it too, to find the Wasm cargo wrote
        cmd.arg("--target-dir").arg(target);
    }
    let started = || format!("run worker-build for {out_dir}");
    let status = if aside {
        let out = cmd.stdin(Stdio::null()).output().with_context(started)?;
        eprintln!("worker-build for {out_dir}:\n{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        out.status
    } else {
        cmd.status().with_context(started)?
    };
    anyhow::ensure!(status.success(), "worker-build for {out_dir} (--features {feature}) failed");
    Ok(())
}

/// The versions worker-build 0.8.5 fetches of wasm-opt and esbuild (its
/// src/versions.rs); wasm-bindgen's is cell/Cargo.lock's. One that is wrong
/// here costs a release its lanes' head start and nothing else.
const WASM_OPT_VERSION: &str = "130";
const ESBUILD_VERSION: &str = "0.28.1";

/// Whether every tool a release's worker-build runs after cargo is in its
/// cache already. It fetches one that is not there at first use, in place,
/// its other versions deleted first: two builds that fetch at once would
/// write over each other's, and one could run what another has half
/// written. So a release builds at once only when there is none to fetch.
pub fn tools_fetched(cell: &Path) -> Result<bool> {
    let lock = std::fs::read_to_string(cell.join("Cargo.lock")).context("read cell/Cargo.lock")?;
    let bindgen = locked_version(&lock, "wasm-bindgen").context("cell/Cargo.lock names no wasm-bindgen")?;
    let cache = worker_build_cache(std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from), std::env::var_os("HOME").map(PathBuf::from), cfg!(target_os = "macos"));
    let machine = tools_machine(std::env::consts::OS, std::env::consts::ARCH);
    Ok(cache.zip(machine).is_some_and(|(dir, machine)| holds_tools(&dir, &machine, &bindgen)))
}

/// What each tool's directory calls this machine (worker-build 0.8.5's
/// src/binary.rs, `target`): wasm-bindgen's, wasm-opt's and esbuild's. None
/// for a machine no release is built on, whose cell then builds first.
fn tools_machine(os: &str, arch: &str) -> Option<[&'static str; 3]> {
    match (os, arch) {
        ("linux", "x86_64") => Some(["x86_64-unknown-linux-musl", "x86_64-linux", "linux-x64"]),
        ("linux", "aarch64") => Some(["aarch64-unknown-linux-musl", "aarch64-linux", "linux-arm64"]),
        ("macos", "aarch64") => Some(["aarch64-apple-darwin", "arm64-macos", "darwin-arm64"]),
        ("macos", "x86_64") => Some(["x86_64-apple-darwin", "x86_64-macos", "darwin-x64"]),
        _ => None,
    }
}

/// `tools_fetched` of the cache at `dir`, for the lockfile's `bindgen`.
/// Each tool's directory is `<name>-<machine>-<version>`; another machine's
/// (an Intel worker-build's, on a Mac that now runs its own) is no use here.
fn holds_tools(dir: &Path, [bindgen_on, wasm_opt_on, esbuild_on]: &[&str; 3], bindgen: &str) -> bool {
    [
        format!("wasm-bindgen-{bindgen_on}-{bindgen}/wasm-bindgen"),
        format!("wasm-opt-{wasm_opt_on}-{WASM_OPT_VERSION}/bin/wasm-opt"),
        format!("esbuild-{esbuild_on}-{ESBUILD_VERSION}/bin/esbuild"),
    ]
    .iter()
    .all(|tool| dir.join(tool).is_file())
}

/// worker-build 0.8.5's cache (its src/binary.rs: `dirs_next::cache_dir()`,
/// then `worker-build`). None when it can't be told.
fn worker_build_cache(xdg: Option<PathBuf>, home: Option<PathBuf>, macos: bool) -> Option<PathBuf> {
    let caches = match macos {
        true => home?.join("Library/Caches"),
        false => xdg.filter(|dir| dir.is_absolute()).or_else(|| home.map(|h| h.join(".cache")))?,
    };
    Some(caches.join("worker-build"))
}

/// The version a Cargo.lock holds of `package`.
fn locked_version(lock: &str, package: &str) -> Option<String> {
    let named = format!("name = \"{package}\"");
    let mut lines = lock.lines().skip_while(|l| *l != named);
    lines.next()?;
    Some(lines.next()?.strip_prefix("version = \"")?.strip_suffix('"')?.to_string())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    use super::*;

    /// Every feature of the crate but the cell's own is built, once, into a
    /// directory of its own, and its budget reads the Wasm that build writes.
    #[test]
    fn the_lanes_build_each_of_the_crates_features_once() {
        let manifest = std::fs::read_to_string(devstack::cell_dir().join("Cargo.toml")).unwrap();
        let features: BTreeSet<&str> = manifest.lines().skip_while(|l| *l != "[features]").skip(1).take_while(|l| !l.starts_with('['))
            .filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once(" = ")).map(|(name, _)| name).filter(|f| !["default", "cell"].contains(f)).collect();
        let modules: Vec<&Module> = LANES.iter().flatten().collect();
        assert_eq!(modules.iter().map(|m| m.feature).collect::<BTreeSet<_>>(), features);
        assert_eq!(modules.len(), features.len(), "each once");
        assert_eq!(modules.iter().map(|m| m.out_dir).collect::<BTreeSet<_>>().len(), modules.len(), "each its own directory");
        for m in modules {
            assert_eq!(m.wasm.file, format!("cell/{}/{}", m.out_dir, devstack::built::WASM), "{}", m.feature);
        }
    }

    /// Two lanes never share a target directory, nor the cell's, where
    /// cargo would hold one back for the other.
    #[test]
    fn a_lane_builds_in_a_directory_of_its_own() {
        let cell = Path::new("/repo/cell");
        let targets: BTreeSet<PathBuf> = (0..LANES.len()).map(|lane| lane_target(cell, lane)).collect();
        assert_eq!(targets.len(), LANES.len());
        assert!(targets.iter().all(|t| t.starts_with(cell.join("target")) && *t != cell.join("target")), "in cell/target, which git ignores and CI keeps");
    }

    #[test]
    fn the_tools_cache_is_where_worker_build_keeps_it() {
        let path = |s: &str| Some(PathBuf::from(s));
        assert_eq!(worker_build_cache(None, path("/home/a"), false), path("/home/a/.cache/worker-build"));
        assert_eq!(worker_build_cache(path("/cache"), path("/home/a"), false), path("/cache/worker-build"));
        assert_eq!(worker_build_cache(path("relative"), path("/home/a"), false), path("/home/a/.cache/worker-build"), "a relative one counts for nothing (the XDG spec)");
        assert_eq!(worker_build_cache(path("/cache"), path("/Users/a"), true), path("/Users/a/Library/Caches/worker-build"));
        assert_eq!(worker_build_cache(None, None, false), None);
    }

    /// A tool that is missing, half there or of another version is one to
    /// fetch, whatever a build before this left: a dev build runs no
    /// wasm-opt, and a build of another wasm-bindgen deletes this one's.
    #[test]
    fn a_release_waits_for_a_tool_that_is_not_there() {
        let lock = "[[package]]\nname = \"wasm-bindgen\"\nversion = \"0.2.128\"\n\n[[package]]\nname = \"wasm-bindgen-macro\"\nversion = \"0.2.9\"\n";
        assert_eq!(locked_version(lock, "wasm-bindgen").as_deref(), Some("0.2.128"));
        assert_eq!(locked_version(lock, "wasm-opt"), None);
        let dir = devstack::repo_root().join("target/xtask-tests").join(devstack::random_hex(8));
        let put = |tool: &str, binary: &str| {
            let at = dir.join(tool).join(binary);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, "").unwrap();
        };
        let linux = tools_machine("linux", "x86_64").unwrap();
        assert!(!holds_tools(&dir, &linux, "0.2.128"), "no cache yet");
        put("wasm-bindgen-x86_64-unknown-linux-musl-0.2.128", "wasm-bindgen");
        put(&format!("esbuild-linux-x64-{ESBUILD_VERSION}"), "bin/esbuild");
        assert!(!holds_tools(&dir, &linux, "0.2.128"), "as a dev build leaves it: no wasm-opt");
        std::fs::create_dir_all(dir.join(format!("wasm-opt-x86_64-linux-{WASM_OPT_VERSION}"))).unwrap();
        assert!(!holds_tools(&dir, &linux, "0.2.128"), "its directory alone");
        put(&format!("wasm-opt-x86_64-linux-{WASM_OPT_VERSION}"), "bin/wasm-opt");
        assert!(holds_tools(&dir, &linux, "0.2.128"));
        assert!(!holds_tools(&dir, &linux, "0.2.129"), "another wasm-bindgen");
        for (os, arch) in [("linux", "aarch64"), ("macos", "aarch64"), ("macos", "x86_64")] {
            assert!(!holds_tools(&dir, &tools_machine(os, arch).unwrap(), "0.2.128"), "another machine's tools: {os} {arch}");
        }
        assert_eq!(tools_machine("windows", "x86_64"), None);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
