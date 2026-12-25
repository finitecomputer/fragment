//! The builds `build`, `dev`, `deploy` and `e2e` share: the cell for
//! wasm32 (worker-build), and the computer images `wrangler dev` builds at
//! boot, built ahead beside the Rust so its build finds every layer cached.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use anyhow::{bail, Context, Result};
use fragment_devstack as devstack;

use crate::{run, shown};

pub const WORKER_BUILD_VERSION: &str = "0.8.5";

/// The most the cell's Wasm may be, raw: every isolate copies its data
/// into its memory, and every deploy uploads it. The files it serves are
/// the release's Static Assets, not its data (cell/src/assets.rs); what
/// grows it past this is a choice, made by moving this number (its history
/// and when it comes down: the debt ledger's "The cell's Wasm budget raised
/// to 8 MB").
pub const CELL_WASM_MAX_BYTES: u64 = 8_000_000;

/// The most the operators' admin Worker's Wasm may be, raw: the same
/// crate's other build (cell/src/lib.rs, "Two Workers, one crate"), which
/// holds only what the admin's routes reach of it: 0.70 MB with its first
/// route, most of it what every caller carries (the deployment's settings,
/// NIP-98, serde), and 1.09 MB with all of the admin's (2026-11-20), 1.2 MB
/// by 2026-11-27. Generous since then (Paul, 2026-11-27: one Worker for
/// operators, not one per fragment, so it isn't squeezed), yet still far
/// under the cell's: a route that reaches an object's own code, not only
/// its calls, carries that object into the admin, which this refuses.
pub const ADMIN_WASM_MAX_BYTES: u64 = 2_000_000;

/// The most SearchIndex's own Wasm module may be, raw (cell/src/lib.rs,
/// "One Worker, several Wasm modules"): every isolate's start compiles it,
/// and one that hosts an index instantiates it beside the cell's. 0.57 MB
/// on 2026-12-02, the object and what it reaches; the cell's whole
/// `Config` would bring it to 0.81 MB, which this refuses.
pub const SEARCH_INDEX_WASM_MAX_BYTES: u64 = 700_000;

/// The most the Computer's own Wasm module may be, raw (cell/src/lib.rs,
/// "One Worker, several Wasm modules"): every isolate's start compiles it,
/// and one that hosts a computer instantiates it beside the cell's. 1.81 MB
/// on 2026-12-03, the object and what it reaches. The cell's whole `Config`
/// would add only 20 KB here (the object reads the catalog, the models and
/// the price book itself), so a guard holds it to `config::Computer`
/// (guards.rs, `objects_read_their_own_settings`), not this budget.
/// 1.90 MB on 2026-12-08, once its lines went through `diagnose` (FIN-1108,
/// #1793) and serde_json became 1.0.157 (#1783): each fit alone, together
/// 1,977 bytes past 1.9 MB.
/// 2.5 MB on 2026-12-09: master's module reached 1,951,106 bytes, and an
/// awake hold (FIN-1198) adds about 23 KB more. Its size is negligible next
/// to a computer's other startup costs (the image pull, the container's
/// boot), so the budget leaves room for a long while, and no clarity is
/// traded for its bytes.
pub const COMPUTER_WASM_MAX_BYTES: u64 = 2_500_000;

/// The most the Registry's own Wasm module may be, raw (cell/src/lib.rs,
/// "One Worker, several Wasm modules"): every isolate's start compiles it,
/// and the one that hosts the fleet's Registry instantiates it beside the
/// cell's. 1.71 MB on 2026-12-03, the object and what it reaches; 1.80 MB
/// on 2026-12-14, with master's own Registry code since (announcements,
/// the Vaults' binds, notices) and none of the cell's. The cell's whole
/// `Config` would add 142 KB here (a helper that read it,
/// `keys::connection_exchange`, brought it in), and this refuses that; a
/// guard holds the object's own files to `config::Registry` (guards.rs,
/// `objects_read_their_own_settings`).
/// 3 MB on 2026-12-16: MCP connections' sign-in (FIN-949, #1907) brought
/// the module to 1,914,161 bytes. The Registry is one long-lived object for
/// the whole fleet, not a cell per fragment, so it needs no tight budget
/// (Paul, 2026-12-16); this one leaves room for a long while.
pub const REGISTRY_WASM_MAX_BYTES: u64 = 3_000_000;

/// The most FiniteAgent's own Wasm module may be, raw (cell/src/lib.rs,
/// "One Worker, several Wasm modules"): every isolate's start compiles it,
/// and one that hosts an agent on the platform instantiates it beside the
/// cell's. It holds the platform's runtime (crates/finite-agent: oi-kit's
/// turn, the memory engine) and reads its deployment through
/// `config::Release`, never `Config` (guards.rs,
/// `the_platform_runtime_stays_its_own`).
pub const FINITE_AGENT_WASM_MAX_BYTES: u64 = 3_200_000;

/// The variable that says what a release build does with a Wasm over its
/// budget (`OverBudget`).
pub const WASM_BUDGET_VAR: &str = "FRAGMENT_WASM_BUDGET";

/// What a release build does with a Wasm over its budget, any of the four
/// above. Unset (`WASM_BUDGET_VAR`), it refuses the build, as a developer's
/// `cargo xtask build` and `cargo xtask e2e` do, so the overage shows at
/// once. `FRAGMENT_WASM_BUDGET=warn`, which CI's build sets
/// (.github/actions/e2e-build), prints the same refusal as a GitHub
/// warning annotation, and the build goes on: a size overage never holds a
/// fix back from preview or production (new gates don't block shipping,
/// 2026-12-08: two merges, each within the Computer's budget alone, held a
/// fix back from preview for an hour). Any other value is refused.
///
/// Every budget above is our own choice, made by moving its number, and
/// none stands for a platform's limit, so each one warns in CI. Cloudflare's
/// one limit on a Worker's size is its uncompressed upload, 64 MiB on every
/// plan since 2026-09-04 (developers.cloudflare.com/workers/platform/limits),
/// which Cloudflare itself refuses at deploy. A budget that stood for a
/// platform's limit would refuse in CI too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverBudget {
    Refuse,
    Warn,
}

impl OverBudget {
    /// This process's, from `WASM_BUDGET_VAR`.
    fn from_env() -> Result<OverBudget> {
        OverBudget::from_value(std::env::var(WASM_BUDGET_VAR).ok().as_deref())
    }

    /// `WASM_BUDGET_VAR`'s value: unset refuses, `warn` warns, and nothing
    /// else is a value.
    fn from_value(value: Option<&str>) -> Result<OverBudget> {
        match value {
            None => Ok(OverBudget::Refuse),
            Some("warn") => Ok(OverBudget::Warn),
            Some(other) => bail!("{WASM_BUDGET_VAR} is warn or unset (refuse), not {other:?}"),
        }
    }
}

/// `refusal` as a GitHub Actions warning annotation, on a line of its own:
/// the run's page lists it, and the build goes on. A workflow command's
/// message escapes `%`, carriage returns and newlines.
fn warning_annotation(refusal: &str) -> String {
    let message = refusal.replace('%', "%25").replace('\r', "%0D").replace('\n', "%0A");
    format!("::warning title=Wasm over its budget::{message}")
}

/// The admin Worker's build, in the cell's `build/` (so a build's lock,
/// mark and the e2e's staged copy hold both: devstack's built.rs), beside
/// the cell's Static Assets in `build/assets`.
pub const ADMIN_BUILD: &str = "build/admin";

/// SearchIndex's module's build, in the cell's `build/` as the admin's is:
/// cell/entry.mjs imports it from there.
pub const SEARCH_INDEX_BUILD: &str = "build/search-index";

/// The Computer's module's build, in the cell's `build/` as SearchIndex's
/// is: cell/entry.mjs imports it from there.
pub const COMPUTER_BUILD: &str = "build/computer";

/// The Registry's module's build, in the cell's `build/` as the Computer's
/// is: cell/entry.mjs imports it from there.
pub const REGISTRY_BUILD: &str = "build/registry";

/// FiniteAgent's module's build, in the cell's `build/` as SearchIndex's
/// is: cell/entry.mjs imports it from there.
pub const FINITE_AGENT_BUILD: &str = "build/finite-agent";

/// The most the disks' cleaner Worker's Wasm may be, raw: the crate's build
/// with its `cleaner` feature alone (cell/src/cleaner.rs), which reaches R2, FPAC's
/// format and own store (its deletes' plan, and its compaction run in
/// rounds) and none of the cell's objects (FIN-783): 0.36 MB when it came
/// (2026-12-01), 0.5 MB once it compacted (2026-12-02, FPAC's store about
/// 125 KB of it). Raised for compaction with the coordinator's word: its own
/// Worker, run at most once a day per sleeping disk, so paid only when used.
pub const CLEANER_WASM_MAX_BYTES: u64 = 650_000;

/// The cleaner Worker's build, in the cell's `build/`, as the admin's.
pub const CLEANER_BUILD: &str = "build/cleaner";

/// The cell's code generation for wasm32, beside the paths it remaps: Wasm
/// SIMD (`simd128`, which V8 and workerd run), for the search index's int8
/// dot product (fragment_core::search_index `dot`). It shrank the release
/// too, by 121 KB of 6.44 MB (FIN-327). Its wasm clippy builds with the
/// same (main.rs `check`).
pub const CELL_TARGET_FLAGS: [&str; 1] = ["-Ctarget-feature=+simd128"];

/// Deploy and e2e always use Release. Local development and managed branch
/// previews use the same source and assets with incremental codegen, no fat
/// LTO and no wasm-opt. Both profiles mark the entire shared build directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    Release,
    Dev,
}

/// `Profile::Dev`'s cargo profile, in cell/Cargo.toml.
const DEV_PROFILE: &str = "devstack";

impl Profile {
    /// Its cargo profile (cell/Cargo.toml), as its build marks it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Profile::Release => devstack::built::RELEASE,
            Profile::Dev => DEV_PROFILE,
        }
    }

    fn worker_build_args(self) -> &'static [&'static str] {
        match self {
            Profile::Release => &["--release"],
            Profile::Dev => &["--profile", DEV_PROFILE, "--no-opt"],
        }
    }
}

// Include host build scripts as well as the Wasm target. cc and pkg-config
// accept both target spellings and host/target overrides. Keep raw OS bytes
// in the digest only, never in the receipt or build log.
fn build_environment(vars: impl IntoIterator<Item = (std::ffi::OsString, std::ffi::OsString)>) -> String {
    use sha2::{Digest, Sha256};
    let settings: std::collections::BTreeMap<_, _> = vars.into_iter().filter(|(key, _)| {
        let name = key.to_string_lossy();
        [
            "CARGO", "RUST", "CC", "AR", "CFLAGS", "CXX", "CPP", "LD", "RANLIB", "HOST_", "TARGET_",
            "ZSTD_", "ICU4X_", "PKG_CONFIG", "CLANG", "LLVM", "WASM", "BINDGEN", "BINARYEN",
            "LIBC_", "LIBSQLITE3_", "SQLITE_", "RING_", "RC_", "MACOSX_", "WORKER_",
        ].iter().any(|prefix| name.starts_with(prefix))
            || name.ends_with("_INCLUDE_PATH") || name.ends_with("_PKG_CONFIG")
            || matches!(&*name, "PATH" | "HOME" | "CPATH" | "COMPILER_PATH" | "LIBRARY_PATH" | "CRATE_CC_NO_DEFAULTS"
                | "DEVELOPER_DIR" | "SDKROOT" | "TOOLCHAINS" | "SOURCE_DATE_EPOCH" | "OPT_LEVEL" | "DEBUG" | "OUT_DIR")
    }).collect();
    let mut hash = Sha256::new();
    for (key, value) in settings {
        for part in [key, value] {
            hash.update((part.len() as u64).to_le_bytes());
            hash.update(part.as_encoded_bytes());
        }
    }
    format!("{:x}", hash.finalize())
}

fn verify_resolved_packages(canonical_root: &Path, packages: &[serde_json::Value]) -> Result<String> {
    use sha2::{Digest, Sha256};
    anyhow::ensure!(!packages.is_empty(), "cargo metadata returned no packages");
    let mut entries: Vec<(String, String, String)> = Vec::with_capacity(packages.len());
    for pkg in packages {
        let id = pkg["id"].as_str().context("package missing id")?.to_owned();
        let manifest_str = pkg["manifest_path"].as_str().context("package missing manifest_path")?;
        let source = match pkg.get("source") {
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(serde_json::Value::Null) | None => {
                let manifest = Path::new(manifest_str).canonicalize().with_context(|| format!("canonicalize {manifest_str}"))?;
                anyhow::ensure!(
                    manifest.starts_with(canonical_root),
                    "external path dependency outside checkout: {}",
                    manifest.display()
                );
                String::new()
            }
            Some(other) => bail!("unexpected package source {other}"),
        };
        entries.push((id, source, manifest_str.to_owned()));
    }
    entries.sort();
    let mut hash = Sha256::new();
    for (id, source, manifest) in entries {
        for part in [id, source, manifest] {
            hash.update((part.len() as u64).to_le_bytes());
            hash.update(part.as_bytes());
        }
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn resolved_dependencies(root: &Path) -> Result<String> {
    let canonical_root = root.canonicalize().context("canonicalize repo root")?;
    let manifest = canonical_root.join("cell/Cargo.toml");
    anyhow::ensure!(manifest.is_file(), "missing cell manifest at {}", manifest.display());
    let out = crate::devstack::outside_cargo("cargo")
        .args([
            "metadata",
            "--manifest-path",
        ])
        .arg(&manifest)
        .args([
            "--locked",
            "--offline",
            "--all-features",
            "--filter-platform",
            "wasm32-unknown-unknown",
            "--format-version",
            "1",
        ])
        .current_dir(canonical_root.join("cell"))
        .output()?;
    anyhow::ensure!(out.status.success(), "cargo metadata failed for auxiliary module reuse");
    let meta: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    let packages = meta["packages"].as_array().context("cargo metadata missing packages")?;
    verify_resolved_packages(&canonical_root, packages)
}

/// The cell and admin both read the shell index. Of the other four
/// modules only FiniteAgent reads a generated asset, TOOLS_INDEX. Default
/// to invalidation for *every* other path, including new and dirty inputs.
/// Never use a commit or mtimes as a proxy for a developer's working bytes.
fn auxiliary_inputs(root: &Path, flags: &str, tools: &str) -> Result<String> {
    let paths = Command::new("git")
        .args(["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", ":!cell/shell", ":!templates"])
        .current_dir(root).output()?;
    anyhow::ensure!(paths.status.success() && !paths.stdout.is_empty(), "cannot list development build inputs");
    let compiler = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let version = Command::new(compiler).arg("-vV").current_dir(root.join("cell")).output()?;
    anyhow::ensure!(version.status.success(), "cannot identify the Wasm compiler");
    let deps = resolved_dependencies(root)?;
    let settings = build_environment(std::env::vars_os());
    let base = format!("{WORKER_BUILD_VERSION} {flags:?} {tools} {deps} {settings:?} {}", String::from_utf8(version.stdout)?);
    crate::inputs::working_key(root, &base, &paths.stdout)
}

fn reuse_modules(receipt: &Path, key: Option<&str>, previous: Option<&devstack::built::Mark>) -> bool {
    key.zip(previous).is_some_and(|(key, mark)| {
        mark.profile == DEV_PROFILE && std::fs::read_to_string(receipt).is_ok_and(|saved| saved == format!("{key} {}", mark.files_sha256))
    })
}

/// The release's cell (`Profile::Release`).
pub fn cell() -> Result<()> {
    cell_as(Profile::Release)
}

/// cell/ for wasm32, into its `build/`, and the release's files beside it
/// in `build/assets`, the Worker's Static Assets (cell/wrangler.jsonc): what
/// a deploy uploads, `wrangler dev` serves and the e2e's staged copy holds.
pub fn cell_as(profile: Profile) -> Result<()> {
    cell_mark(profile).map(|_| ())
}

/// Capture the exact files while the writer still holds the lock. A preview
/// must detect even another dev build between this build and upload.
pub fn cell_mark(profile: Profile) -> Result<devstack::built::Mark> {
    worker_build_installed()?;
    let over = OverBudget::from_env()?;
    let t0 = Instant::now();
    let dir = devstack::cell_dir();
    let out = dir.join("build");
    // what `build/` holds is no finished build until this one is, and this
    // build alone writes it, and no reader reads it, until its mark
    let building = devstack::built::building(&out, profile.name())?;
    // the commit it is made from, as the mark names it (built.rs)
    let made_from = checkout_commit();
    let local = LocalPaths::here(&dir)?;
    let given = (std::env::var("CARGO_ENCODED_RUSTFLAGS").ok(), std::env::var("RUSTFLAGS").ok());
    let ours: Vec<String> = local.remapped().into_iter().chain(CELL_TARGET_FLAGS.map(String::from)).collect();
    let flags = encoded_rustflags(given, &ours);
    // A receipt outside build/ binds the inputs to the entire verified
    // build. Missing, stale or corrupt receipts cost a full development
    // build. Release never consults or writes this cache.
    let root = devstack::repo_root();
    let receipt = dir.join("target/preview-modules");
    let inputs = || auxiliary_inputs(&root, &flags, fragment_templates::TOOLS_INDEX.sha256).ok();
    let key = if profile == Profile::Dev { inputs() } else { None };
    let reuse = reuse_modules(&receipt, key.as_deref(), building.previous.as_ref());
    run(crate::devstack::outside_cargo("worker-build").args(profile.worker_build_args()).env("CARGO_ENCODED_RUSTFLAGS", &flags).current_dir(&dir))?;
    let size = wasm_built(&out, &local, profile, over, &Wasm::CELL)?;
    // the admin Worker, SearchIndex's module, the Computer's, the
    // Registry's, FiniteAgent's and the disks' cleaner Worker: the same
    // crate and flags, each its own feature alone. Check again after
    // worker-build wrote the cell in the parent directory, in case it
    // cleared a child.
    let other = |out_dir: &str, feature: &str| -> Result<()> {
        let module = dir.join(out_dir);
        if reuse && matches!(out_dir, SEARCH_INDEX_BUILD | COMPUTER_BUILD | REGISTRY_BUILD | FINITE_AGENT_BUILD | CLEANER_BUILD)
            && module.join("index.js").is_file() && module.join(devstack::built::WASM).is_file() {
            println!("reusing verified {feature} module");
            return Ok(());
        }
        let built = crate::devstack::outside_cargo("worker-build")
            .args(profile.worker_build_args())
            .args(["--out-dir", out_dir, "--", "--no-default-features", "--features", feature])
            .env("CARGO_ENCODED_RUSTFLAGS", &flags)
            .current_dir(&dir)
            .status();
        anyhow::ensure!(built.with_context(|| format!("run worker-build for {out_dir}"))?.success(), "worker-build for {out_dir} (--features {feature}) failed");
        Ok(())
    };
    other(ADMIN_BUILD, "admin")?;
    let admin_size = wasm_built(&dir.join(ADMIN_BUILD), &local, profile, over, &Wasm::ADMIN)?;
    other(SEARCH_INDEX_BUILD, "search_index")?;
    let search_size = wasm_built(&dir.join(SEARCH_INDEX_BUILD), &local, profile, over, &Wasm::SEARCH_INDEX)?;
    other(COMPUTER_BUILD, "computer")?;
    let computer_size = wasm_built(&dir.join(COMPUTER_BUILD), &local, profile, over, &Wasm::COMPUTER)?;
    other(REGISTRY_BUILD, "registry")?;
    let registry_size = wasm_built(&dir.join(REGISTRY_BUILD), &local, profile, over, &Wasm::REGISTRY)?;
    other(FINITE_AGENT_BUILD, "finite_agent")?;
    let finite_size = wasm_built(&dir.join(FINITE_AGENT_BUILD), &local, profile, over, &Wasm::FINITE_AGENT)?;
    other(CLEANER_BUILD, "cleaner")?;
    let cleaner_size = wasm_built(&dir.join(CLEANER_BUILD), &local, profile, over, &Wasm::CLEANER)?;
    let (files, bytes) = fragment_templates::write_assets(&out.join("assets")).context("writing the release's files into cell/build/assets")?;
    // a commit's build only if its tree held that commit throughout
    let made_from = made_from.filter(|c| checkout_commit().as_ref() == Some(c));
    // Never seed a later build from inputs that moved while compiling.
    // The managed deployer independently refuses to publish a moving tree.
    let key = key.filter(|before| inputs().as_ref() == Some(before));
    let mark = building.finish(made_from.as_deref())?;
    if let Some(key) = key {
        let _ = std::fs::write(receipt, format!("{key} {}", mark.files_sha256));
    }
    println!(
        "built the cell ({}) for wasm32 in {:.1?}: {size}; the admin Worker: {admin_size}; SearchIndex's module: {search_size}; the Computer's module: {computer_size}; the Registry's module: {registry_size}; FiniteAgent's module: {finite_size}; the cleaner Worker: {cleaner_size}; and {files} files of the release, {:.2} MB, in its Static Assets; from {}",
        profile.name(),
        t0.elapsed(),
        bytes as f64 / 1e6,
        made_from.as_deref().unwrap_or("no commit (the tree has changes)")
    );
    Ok(mark)
}

/// The commit the checkout holds, in full, when its tree is that commit's
/// and nothing else (`git status` lists nothing): what a build of it is
/// made from, and a deploy that builds nothing ships (deploy.rs,
/// `--no-build`). None otherwise, or outside a git checkout.
pub fn checkout_commit() -> Option<String> {
    checkout_commit_at(&devstack::repo_root())
}

/// `checkout_commit` of the checkout at `root`.
pub fn checkout_commit_at(root: &Path) -> Option<String> {
    let git = |args: &[&str]| Command::new("git").args(args).current_dir(root).stderr(Stdio::null()).output().ok().filter(|o| o.status.success()).map(|o| o.stdout);
    let head = String::from_utf8(git(&["rev-parse", "--verify", "HEAD"])?).ok()?.trim().to_string();
    git(&["status", "--porcelain"])?.is_empty().then_some(head)
}

/// A Worker this crate builds (cell/src/lib.rs, "Two Workers, one crate"),
/// and the most its Wasm may be.
pub struct Wasm {
    /// Its Wasm, from the repo's root.
    file: &'static str,
    max_bytes: u64,
    /// That limit's name, here.
    limit: &'static str,
    /// Why a build over it is refused.
    why: &'static str,
}

impl Wasm {
    const CELL: Wasm = Wasm {
        file: "cell/build/index_bg.wasm",
        max_bytes: CELL_WASM_MAX_BYTES,
        limit: "CELL_WASM_MAX_BYTES",
        why: "every isolate copies the Wasm's data into its memory. A file the cell serves belongs in its Static Assets (crates/templates, cell/src/assets.rs), not in an include_bytes!; anything else that grows it this far is a choice to make, and this number with it",
    };
    const ADMIN: Wasm = Wasm {
        file: "cell/build/admin/index_bg.wasm",
        max_bytes: ADMIN_WASM_MAX_BYTES,
        limit: "ADMIN_WASM_MAX_BYTES",
        why: "the admin Worker's Wasm is what its routes reach of the crate: one that reaches an object's own code, not only its calls, carries that object into it",
    };
    const SEARCH_INDEX: Wasm = Wasm {
        file: "cell/build/search-index/index_bg.wasm",
        max_bytes: SEARCH_INDEX_WASM_MAX_BYTES,
        limit: "SEARCH_INDEX_WASM_MAX_BYTES",
        why: "every isolate's start compiles SearchIndex's module, and one that hosts an index instantiates it beside the cell's: it holds the object and what the object reaches, and reads its deployment through `config::Release`, not the cell's `Config`",
    };
    const COMPUTER: Wasm = Wasm {
        file: "cell/build/computer/index_bg.wasm",
        max_bytes: COMPUTER_WASM_MAX_BYTES,
        limit: "COMPUTER_WASM_MAX_BYTES",
        why: "every isolate's start compiles the Computer's module, and one that hosts a computer instantiates it beside the cell's: it holds the object and what the object reaches (not its egress, the cell's), and reads its deployment through `config::Computer`, not the cell's `Config`",
    };
    const REGISTRY: Wasm = Wasm {
        file: "cell/build/registry/index_bg.wasm",
        max_bytes: REGISTRY_WASM_MAX_BYTES,
        limit: "REGISTRY_WASM_MAX_BYTES",
        why: "every isolate's start compiles the Registry's module, and the one that hosts the fleet's Registry instantiates it beside the cell's: it holds the object and what the object reaches, and reads its deployment through `config::Registry`, not the cell's `Config`",
    };
    const FINITE_AGENT: Wasm = Wasm {
        file: "cell/build/finite-agent/index_bg.wasm",
        max_bytes: FINITE_AGENT_WASM_MAX_BYTES,
        limit: "FINITE_AGENT_WASM_MAX_BYTES",
        why: "every isolate's start compiles FiniteAgent's module, and one that hosts an agent on the platform instantiates it beside the cell's: it holds the platform's runtime and what its object reaches (not its egress, the cell's), and reads its deployment through `config::Release`, not the cell's `Config`",
    };
    const CLEANER: Wasm = Wasm {
        file: "cell/build/cleaner/index_bg.wasm",
        max_bytes: CLEANER_WASM_MAX_BYTES,
        limit: "CLEANER_WASM_MAX_BYTES",
        why: "the cleaner Worker reaches the bucket and FPAC's format alone: one past this reaches more of the crate than its pass needs",
    };
}

/// The Wasm worker-build wrote into `dir`, less its names (`without_names`),
/// written back, checked for this machine's paths, and its size within its
/// budget (the release's alone: dev's is held to none), as `over` says.
fn wasm_built(dir: &Path, local: &LocalPaths, profile: Profile, over: OverBudget, w: &Wasm) -> Result<String> {
    let wasm = dir.join(devstack::built::WASM);
    let built = std::fs::read(&wasm).with_context(|| format!("{} after worker-build", wasm.display()))?;
    let stripped = without_names(&built).with_context(|| format!("{} after worker-build", wasm.display()))?;
    std::fs::write(&wasm, &stripped).with_context(|| format!("write {}", wasm.display()))?;
    local.named_in(&stripped, w.file)?;
    match profile {
        Profile::Release => within_budget(w, stripped.len() as u64, over),
        Profile::Dev => Ok(format!("{} bytes of Wasm ({:.2} MB), dev's: no budget holds it (the release's is {} bytes)", stripped.len(), stripped.len() as f64 / 1e6, w.max_bytes)),
    }
}

/// This machine's paths a build would write into the cell's Wasm (a
/// panic's location names its file): the repo, cargo's home (the
/// registry's sources and git checkouts), and the toolchain's sysroot.
struct LocalPaths {
    repo: String,
    cargo_home: String,
    sysroot: String,
}

impl LocalPaths {
    /// The paths the cell's build in `cell` reads from: its toolchain is
    /// the one `rustc` names there (`RUSTC`, else rustup's choice).
    fn here(cell: &Path) -> Result<LocalPaths> {
        let utf8 = |p: PathBuf, what: &str| p.into_os_string().into_string().map_err(|p| anyhow::anyhow!("{what} {p:?} is not UTF-8: the cell's build cannot remap it"));
        let cargo_home = match std::env::var_os("CARGO_HOME") {
            Some(home) => PathBuf::from(home),
            None => PathBuf::from(std::env::var_os("HOME").context("neither CARGO_HOME nor HOME is set")?).join(".cargo"),
        };
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let out = Command::new(&rustc).args(["--print", "sysroot"]).current_dir(cell).output().context("rustc --print sysroot")?;
        anyhow::ensure!(out.status.success(), "rustc --print sysroot: {}", String::from_utf8_lossy(&out.stderr));
        let sysroot = String::from_utf8(out.stdout).context("rustc's sysroot is not UTF-8")?.trim().to_string();
        let repo = cell.parent().context("cell/ is in the repo")?.to_path_buf();
        Ok(LocalPaths { repo: utf8(repo, "the repo")?, cargo_home: utf8(cargo_home, "CARGO_HOME")?, sysroot })
    }

    /// The flags that keep these paths out of the Wasm: a panic's location
    /// reads relative to the repo (`crates/core/src/…`; the cell's own,
    /// which cargo names relative to cell/, `src/…`, as `cell/src/…`), a
    /// dependency's under `/cargo` (`/cargo/registry/src/…`, `/cargo/git/checkouts/…`)
    /// and the toolchain's under `/rustc/sysroot`, so the Wasm's size, and
    /// its headroom under `CELL_WASM_MAX_BYTES`, are the same wherever the
    /// repo is checked out, on any machine. Only what the object holds is
    /// remapped (`--remap-path-scope=object`): the compiler's messages keep
    /// the paths an editor opens. rustc takes the last prefix that matches,
    /// so the repo's comes first, and a cargo home inside it is still
    /// cargo's. What still moves with the checkout is a few bytes: cargo
    /// hashes a path dependency outside cell/'s workspace (crates/*) by its
    /// absolute path, which reorders a few of the Wasm's imports.
    fn remapped(&self) -> Vec<String> {
        vec![
            format!("--remap-path-prefix={}=", self.repo),
            "--remap-path-prefix=src=cell/src".into(),
            format!("--remap-path-prefix={}=/cargo", self.cargo_home),
            format!("--remap-path-prefix={}=/rustc/sysroot", self.sysroot),
            "--remap-path-scope=object".into(),
        ]
    }

    /// Refuses a Wasm that names a source under any of these paths: one the
    /// flags missed (a new kind of dependency, a crate that bakes in its own
    /// directory) fails the build here, before its size moves with the
    /// checkout's. A path that already reads as its remap (a cargo home at
    /// `/cargo`, a Docker image's) is what the flags write, not a leak.
    fn named_in(&self, wasm: &[u8], file: &str) -> Result<()> {
        let (repo, home, sysroot) = (&self.repo, &self.cargo_home, &self.sysroot);
        let mut paths = vec![format!("{repo}/crates/"), format!("{repo}/cell/")];
        if home != "/cargo" {
            paths.extend([format!("{home}/registry/"), format!("{home}/git/")]);
        }
        if sysroot != "/rustc/sysroot" {
            paths.push(format!("{sysroot}/lib/"));
        }
        for path in paths {
            if wasm.windows(path.len()).any(|w| w == path.as_bytes()) {
                bail!("{file} names {path}…: its build remaps that path (xtask/src/build.rs, LocalPaths::remapped), and something wrote it in unmapped");
            }
        }
        Ok(())
    }
}

/// `CARGO_ENCODED_RUSTFLAGS` for the cell's build: the flags the
/// environment gives (`given`: its `CARGO_ENCODED_RUSTFLAGS`, else its
/// `RUSTFLAGS`, as cargo reads them), then `ours`. Set, it is all cargo
/// reads: no config file's `rustflags` (the repo has none).
fn encoded_rustflags(given: (Option<String>, Option<String>), ours: &[String]) -> String {
    let given: Vec<String> = match given {
        (Some(encoded), _) => encoded.split('\x1f').filter(|f| !f.is_empty()).map(String::from).collect(),
        (None, Some(plain)) => plain.split_whitespace().map(String::from).collect(),
        (None, None) => vec![],
    };
    assert!(ours.iter().all(|f| !f.contains('\x1f')), "a flag holds no separator");
    given.into_iter().chain(ours.iter().cloned()).collect::<Vec<_>>().join("\x1f")
}

/// A Wasm module's custom section of function names (the Wasm spec's
/// `name` section).
const NAMES: &[u8] = b"name";

/// `wasm` less its `name` section: the function names worker-build keeps
/// (its wasm-opt runs with `--debuginfo`, which no setting turns off), 15%
/// of the cell's Wasm, about 970 KB counted against `CELL_WASM_MAX_BYTES`
/// and copied into every isolate. They name a stack's frames and nothing
/// else; without them a frame reads `wasm-function[<index>]`. A panic's
/// message, its file, line and column, is the Wasm's data, and stays. Every
/// other section is copied as it was (no section refers to another's offset).
fn without_names(wasm: &[u8]) -> Result<Vec<u8>> {
    const HEADER: &[u8] = b"\0asm\x01\0\0\0";
    anyhow::ensure!(wasm.starts_with(HEADER), "not a Wasm module (version 1)");
    let mut out = Vec::with_capacity(wasm.len());
    out.extend_from_slice(HEADER);
    let mut at = HEADER.len();
    // bounded: each turn moves past one section, and a section is at least two bytes
    while at < wasm.len() {
        let start = at;
        let id = wasm[at];
        at += 1;
        let size = leb_u32(wasm, &mut at)? as usize;
        let end = at.checked_add(size).filter(|&end| end <= wasm.len()).context("a section runs past the module's end")?;
        let names = id == 0 && {
            let mut name_at = at;
            let len = leb_u32(wasm, &mut name_at)? as usize;
            wasm.get(name_at..name_at + len) == Some(NAMES)
        };
        if !names {
            out.extend_from_slice(&wasm[start..end]);
        }
        at = end;
    }
    Ok(out)
}

/// A LEB128 u32 at `*at`, which it moves past it.
fn leb_u32(wasm: &[u8], at: &mut usize) -> Result<u32> {
    let mut value = 0u32;
    for shift in (0..35).step_by(7) {
        let byte = *wasm.get(*at).context("a number runs past the module's end")?;
        *at += 1;
        value |= u32::from(byte & 0x7f).checked_shl(shift).context("a number over 32 bits")?;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    bail!("a number over five bytes")
}

/// The checked size and exact headroom within `w`'s budget. Over it, the
/// exact overage and why: the build refused (`OverBudget::Refuse`), or
/// (`Warn`) that refusal printed as a warning annotation, at once and on a
/// line of its own, and the size and overage, for the build's line.
fn within_budget(w: &Wasm, size: u64, over: OverBudget) -> Result<String> {
    let (file, max, limit, why) = (w.file, w.max_bytes, w.limit, w.why);
    if size > max {
        let excess = size - max;
        let refusal = format!("{file} is {size} bytes, over its budget of {max} bytes (excess bytes: {excess}; xtask/src/build.rs, {limit}): {why}");
        match over {
            OverBudget::Refuse => bail!("{refusal}"),
            OverBudget::Warn => {
                println!("{}", warning_annotation(&refusal));
                return Ok(format!("{size} bytes of Wasm ({:.2} MB; OVER its budget of {max} bytes by {excess} bytes: warned, not refused, {WASM_BUDGET_VAR}=warn)", size as f64 / 1e6));
            }
        }
    }
    let remaining = max - size;
    Ok(format!("{size} bytes of Wasm ({:.2} MB; budget {max} bytes; remaining bytes: {remaining})", size as f64 / 1e6))
}

fn worker_build_installed() -> Result<()> {
    let out = crate::devstack::outside_cargo("worker-build")
        .arg("--version")
        .output()
        .context("worker-build is not installed: cargo install worker-build --version 0.8.5 --locked")?;
    let version = String::from_utf8_lossy(&out.stdout);
    if !version.contains(WORKER_BUILD_VERSION) {
        bail!("worker-build {WORKER_BUILD_VERSION} is required, found {}", version.trim());
    }
    Ok(())
}

/// The images the cell's config names (`containers[].images`) that the
/// run's node builds (`ahead`: those of the container classes it runs,
/// `classes`), each built as `wrangler dev` builds it at boot (wrangler's
/// `constructBuildCommand`: `docker build --load --platform linux/amd64
/// --provenance=false [--build-arg …] -f - <context>`, the Dockerfile on
/// stdin), so the boot's build finds every layer cached. A cold build of
/// the stub compiles its bridge in Docker: minutes that pass beside the
/// Rust and Wasm builds instead of after them. In CI the build reads its
/// layers from the Actions cache (`image_cache_args`); a build beside it
/// that read them for itself warmed nothing here (BuildKit takes a remote
/// cache's hits without fetching them, and a build that exports nothing
/// keeps nothing), so the stub compiled its bridge on every shard.
pub fn images(classes: &[String]) -> Result<()> {
    let cell = devstack::cell_dir();
    let env = |k: &str| std::env::var(k).ok();
    for (name, image, cache) in ahead(devstack::read_config(&cell)?, &cell, classes, env)? {
        let t0 = Instant::now();
        let built = docker_build(&image, None, &[ahead_output(&cache).as_ref()], &cache).with_context(|| format!("building the {name} image ahead of the node"))?;
        let (cached, steps) = cached_steps(&built);
        println!("image {name} built ahead of the node in {:.1?} ({cached} of {steps} steps cached)", t0.elapsed());
    }
    Ok(())
}

/// The images `images` builds ahead of the node, by name, each with its
/// cache flags: those of `config` (the cell's, from `cell`) that the run's
/// node builds as it boots, its container classes' (`classes`: the stub's
/// for a run that makes computers, the door's for a run of its lane).
/// The Actions cache (`image_cache_args`) is one scope, the first image's
/// (the stub's): the first writes it, and an image from the same
/// Dockerfile (the stub's next build) reads it. An image from another
/// Dockerfile (the door's) builds with no cache flags: none of its layers
/// are there, and its write would replace the stub's (a scope holds one
/// build's). No CI run names the door's lane, so CI never builds it.
fn ahead(mut config: serde_json::Value, cell: &Path, classes: &[String], env: impl Fn(&str) -> Option<String>) -> Result<Vec<(String, serde_json::Value, Vec<String>)>> {
    devstack::absolute_images(&mut config, cell)?;
    let containers = config["containers"].as_array().cloned().unwrap_or_default();
    let all = || containers.iter().flat_map(|c| c["images"].as_object().into_iter().flatten());
    // the cache's Dockerfile: the config's first image's (the stub's), whichever classes run
    let cached = all().next().map(|(_, image)| image["dockerfile"].clone());
    let runs = |c: &&serde_json::Value| classes.iter().any(|class| c["class_name"] == class.as_str());
    // bounded: the images one config names
    let images: Vec<_> = containers.iter().filter(runs).flat_map(|c| c["images"].as_object().into_iter().flatten()).collect();
    let cache = |n: usize, image: &serde_json::Value| match Some(&image["dockerfile"]) == cached.as_ref() {
        true => image_cache_args(&env, n == 0),
        false => Vec::new(),
    };
    Ok(images.iter().enumerate().map(|(n, (name, image))| (name.to_string(), (*image).clone(), cache(n, image))).collect())
}

/// Where a build ahead of the node puts its result, given its cache flags
/// (`ahead`). Its layers, in the builder's cache, are all the node's build
/// needs; an image loaded into Docker's store is one no one tags (each
/// node builds its own, labeled for its project: devstack's
/// `scope_images`), and a box kept every one (1,087 untagged stubs, 11.5 GB
/// on 2026-11-23). So nothing (`type=cacheonly`), but for a build that
/// reads a remote cache (CI's): BuildKit takes a remote cache's hits
/// without fetching them, and only an exported result fetches them into
/// the builder for the node's build to find (`--load`; a runner's store
/// goes with it).
fn ahead_output(cache: &[String]) -> &'static str {
    match cache.iter().any(|flag| flag == "--cache-from") {
        true => "--load",
        false => "--output=type=cacheonly",
    }
}

/// The Actions cache an image built ahead of the node reads, and writes
/// when asked (.github/actions/e2e-build, which hands the build the
/// Actions runtime BuildKit's `type=gha` cache needs): `FRAGMENT_IMAGE_CACHE`
/// names it (`type=gha,scope=…`), and `FRAGMENT_IMAGE_CACHE_SAVE=true`
/// (master's pushes alone) writes it, every stage's layers. Only the
/// config's `first` image writes: the others share its layers, and one
/// writer keeps the scope one build's. It also writes them, whoever's run
/// it is, to the directory `FRAGMENT_IMAGE_LAYERS` names, which the run's
/// shards read as their cache (`type=local,src=…`): a run by hand saves
/// nothing to the Actions cache, and each of its shards built every layer
/// its branch changed over again. None set (a local run, any run outside
/// Actions), an image builds with no cache flags, from the builder's own
/// layers.
fn image_cache_args(env: impl Fn(&str) -> Option<String>, first: bool) -> Vec<String> {
    let set = |name: &str| env(name).filter(|value| !value.is_empty());
    let mut args = Vec::new();
    if let Some(cache) = set("FRAGMENT_IMAGE_CACHE") {
        args.extend(["--cache-from".to_string(), cache.clone()]);
        if first && set("FRAGMENT_IMAGE_CACHE_SAVE").as_deref() == Some("true") {
            args.extend(["--cache-to".to_string(), format!("{cache},mode=max,ignore-error=true")]);
        }
    }
    if let Some(dir) = set("FRAGMENT_IMAGE_LAYERS").filter(|_| first) {
        args.extend(["--cache-to".to_string(), format!("type=local,dest={dir},mode=max,ignore-error=true")]);
    }
    args
}

/// How many of a build's steps BuildKit took from its cache, of all it
/// ran (its plain progress: `#N [stage k/n] …`, then `#N CACHED`).
fn cached_steps(progress: &str) -> (usize, usize) {
    let mut steps = std::collections::BTreeSet::new();
    let mut cached = std::collections::BTreeSet::new();
    for line in progress.lines() {
        let Some((id, rest)) = line.strip_prefix('#').and_then(|l| l.split_once(' ')) else { continue };
        if id.parse::<u32>().is_err() {
            continue;
        }
        if rest.starts_with('[') && !rest.starts_with("[internal]") && !rest.starts_with("[auth]") {
            steps.insert(id.to_string());
        } else if rest == "CACHED" {
            cached.insert(id.to_string());
        }
    }
    (cached.intersection(&steps).count(), steps.len())
}

/// One image built and pushed as `tag` straight from BuildKit's builder:
/// never loaded into Docker's own store, which would hold it a second time
/// and send it there as a tarball first (the Hermes image: 5.9 GB more of
/// a runner's disk, a 72 GB runner's filled so, and 44 s; FIN-360).
/// BuildKit writes what it pushed to `metadata` (its digest,
/// `containerimage.digest`).
pub fn image_push(image: &serde_json::Value, tag: &str, metadata: &Path) -> Result<()> {
    docker_build(image, Some(tag), &["--push".as_ref(), "--metadata-file".as_ref(), metadata.as_os_str()], &[]).map(drop)
}

/// `docker build` of `image` as wrangler builds it, `how` its output
/// (`--load`, none: `ahead_output`; or `--push`), `cache` its cache flags. Untagged (ahead of the
/// node), its output is kept, shown only when it fails, and answered (its
/// progress); a push's (`tag`: image.rs) is shown as it runs.
fn docker_build(image: &serde_json::Value, tag: Option<&str>, how: &[&std::ffi::OsStr], cache: &[String]) -> Result<String> {
    let dockerfile = image["dockerfile"].as_str().context("an image names its dockerfile")?;
    let context = image["build_context"].as_str().context("an image names its build context")?;
    let text = std::fs::read(dockerfile).with_context(|| format!("read {dockerfile}"))?;
    let mut cmd = Command::new("docker");
    cmd.arg("build").args(how).args(["--platform", "linux/amd64", "--provenance=false"]).args(cache);
    if let Some(tag) = tag {
        cmd.args(["-t", tag]);
    }
    for (k, v) in image["build_vars"].as_object().into_iter().flatten() {
        let v = v.as_str().with_context(|| format!("build var {k} is a string"))?;
        cmd.arg("--build-arg").arg(format!("{k}={v}"));
    }
    cmd.args(["-f", "-", context]).stdin(Stdio::piped());
    if tag.is_none() {
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    }
    let shown = shown(&cmd);
    let mut child = cmd.spawn().with_context(|| format!("could not start {shown} (is Docker running?)"))?;
    child.stdin.take().context("docker's stdin")?.write_all(&text)?;
    let out = child.wait_with_output()?;
    if !out.status.success() {
        bail!("{shown} failed: {}\n{}{}", out.status, String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    }
    Ok(String::from_utf8_lossy(&out.stderr).into_owned())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    #[test]
    fn module_identity_tracks_compiler_and_build_script_environment() {
        for name in [
            "CFLAGS_wasm32_unknown_unknown", "CC_wasm32-unknown-unknown", "TARGET_CFLAGS", "HOST_ARFLAGS",
            "ZSTD_SYS_USE_PKG_CONFIG", "ICU4X_DATA_DIR", "CXXFLAGS", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS",
            "PKG_CONFIG_PATH", "C_INCLUDE_PATH", "CRATE_CC_NO_DEFAULTS", "SDKROOT", "SOURCE_DATE_EPOCH",
        ] {
            let key = |v: &str| super::build_environment([(name.into(), v.into())]);
            assert_ne!(key("one"), key("two"), "{name}");
            assert_ne!(key(""), super::build_environment([]), "{name}");
        }
    }

    #[test]
    fn shell_edits_keep_only_verified_modules_with_the_same_rust_and_tools() -> anyhow::Result<()> {
        use fragment_devstack::built;
        use std::fs;
        let root = fragment_devstack::repo_root().join("target/xtask-tests").join(fragment_devstack::random_hex(8));
        fs::create_dir_all(root.join("cell/shell"))?;
        fs::create_dir_all(root.join("cell/src"))?;
        fs::create_dir_all(root.join("templates/chat"))?;
        assert!(std::process::Command::new("git").args(["init", "-q"]).current_dir(&root).status()?.success());
        fs::write(root.join("cell/Cargo.toml"), "[workspace]\n[package]\nname = \"sample\"\nversion = \"0.1.0\"\nedition = \"2021\"\n")?;
        fs::write(root.join("cell/src/lib.rs"), "")?;
        fs::write(root.join("cell/Cargo.lock"), "version = 4\n\n[[package]]\nname = \"sample\"\nversion = \"0.1.0\"\n")?;
        fs::write(root.join("cell/dep.txt"), "one")?;
        let key = |flags, tools| super::auxiliary_inputs(&root, flags, tools).unwrap();
        let before = key("flags", "tools");
        fs::write(root.join("cell/shell/shell.js"), "one")?;
        fs::write(root.join("templates/chat/site.css"), "two")?;
        assert_eq!(key("flags", "tools"), before);
        assert_ne!(key("other", "tools"), before);
        assert_ne!(key("flags", "changed tools.json"), before);
        fs::write(root.join("cell/dep.txt"), "two")?;
        assert_ne!(key("flags", "tools"), before);
        fs::write(root.join("cell/dep.txt"), "one")?;
        fs::write(root.join("cell/new.rs"), "new")?;
        assert_ne!(key("flags", "tools"), before);
        fs::remove_file(root.join("cell/new.rs"))?;
        assert_eq!(key("flags", "tools"), before);

        // The target is in a tree otherwise excluded from module identity.
        let link = root.join("cell/linked.rs");
        std::os::unix::fs::symlink("shell/shell.js", &link)?;
        let linked = key("flags", "tools");
        fs::write(root.join("cell/shell/shell.js"), "changed")?;
        assert_ne!(key("flags", "tools"), linked);
        fs::remove_file(root.join("cell/shell/shell.js"))?;
        assert!(super::auxiliary_inputs(&root, "flags", "tools").is_err());
        fs::remove_file(&link)?;
        std::os::unix::fs::symlink(fragment_devstack::repo_root().join("Cargo.toml"), &link)?;
        assert!(super::auxiliary_inputs(&root, "flags", "tools").is_err());
        fs::remove_file(link)?;

        let out = root.join("build");
        let receipt = root.join("receipt");
        let start = || built::building(&out, super::DEV_PROFILE).unwrap();
        let writer = start();
        fs::write(out.join(built::WASM), "verified")?;
        let mark = writer.finish(None)?;
        fs::write(&receipt, format!("{before} {}", mark.files_sha256))?;
        let writer = start();
        let matches = |key| super::reuse_modules(&receipt, Some(key), writer.previous.as_ref());
        assert!(matches(&before));
        assert!(!matches("changed"));
        assert!(built::mark_of(&out).is_err(), "old mark cleared under lock");
        writer.finish(None)?;
        fs::write(out.join(built::WASM), "tampered")?;
        assert!(start().previous.is_none());
        assert!(start().previous.is_none(), "interrupted build");
        built::building(&out, built::RELEASE)?.finish(None)?;
        assert!(start().previous.is_none(), "a release is never a dev cache");
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn only_dev_uses_the_incremental_profile_and_skips_wasm_opt() {
        use super::Profile;
        assert_eq!(Profile::Dev.worker_build_args(), ["--profile", "devstack", "--no-opt"]);
        assert_eq!(Profile::Dev.name(), "devstack");
        assert_eq!(Profile::Release.worker_build_args(), ["--release"]);
        assert_eq!(Profile::Release.name(), fragment_devstack::built::RELEASE);
    }

    /// Goal: an image built ahead of the node reads the Actions cache only
    /// when CI names one, and writes it only when asked, from the config's
    /// first image; and hands its layers to the run's shards from there too,
    /// saved or not. Valid: outside Actions (nothing set, or an empty name),
    /// no cache flags at all, as a local `cargo xtask e2e` builds; a cache
    /// named, `--cache-from` it; asked to save, `--cache-to` it (every
    /// stage's layers), from the first image alone. Invalid: a save asked
    /// with no cache named writes nothing; a save other than `true`, none.
    #[test]
    fn an_image_reads_the_actions_cache_only_where_one_is_named() {
        let env = |pairs: &[(&str, &str)]| {
            let m: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
            move |k: &str| m.get(k).cloned()
        };
        let gha = "type=gha,scope=e2e-stub";
        assert!(super::image_cache_args(env(&[]), true).is_empty(), "outside Actions: no cache flags");
        assert!(super::image_cache_args(env(&[("FRAGMENT_IMAGE_CACHE", "")]), true).is_empty());
        assert!(super::image_cache_args(env(&[("FRAGMENT_IMAGE_CACHE_SAVE", "true")]), true).is_empty(), "nothing to write to");
        assert_eq!(super::image_cache_args(env(&[("FRAGMENT_IMAGE_CACHE", gha)]), true), ["--cache-from", gha]);
        assert_eq!(super::image_cache_args(env(&[("FRAGMENT_IMAGE_CACHE", gha), ("FRAGMENT_IMAGE_CACHE_SAVE", "false")]), true), ["--cache-from", gha]);
        let saving = env(&[("FRAGMENT_IMAGE_CACHE", gha), ("FRAGMENT_IMAGE_CACHE_SAVE", "true")]);
        assert_eq!(super::image_cache_args(&saving, true), ["--cache-from", gha, "--cache-to", "type=gha,scope=e2e-stub,mode=max,ignore-error=true"]);
        assert_eq!(super::image_cache_args(&saving, false), ["--cache-from", gha], "only the first image writes");
        let handing = env(&[("FRAGMENT_IMAGE_CACHE", gha), ("FRAGMENT_IMAGE_CACHE_SAVE", "false"), ("FRAGMENT_IMAGE_LAYERS", "/tmp/layers")]);
        assert_eq!(super::image_cache_args(&handing, true), ["--cache-from", gha, "--cache-to", "type=local,dest=/tmp/layers,mode=max,ignore-error=true"], "a run that saves nothing hands its shards what it built");
        assert_eq!(super::image_cache_args(&handing, false), ["--cache-from", gha]);
        let both = env(&[("FRAGMENT_IMAGE_CACHE", gha), ("FRAGMENT_IMAGE_CACHE_SAVE", "true"), ("FRAGMENT_IMAGE_LAYERS", "/tmp/layers")]);
        assert_eq!(super::image_cache_args(&both, true).iter().filter(|flag| *flag == "--cache-to").count(), 2);
    }

    /// Goal: a run builds ahead of the node the images its node builds,
    /// and reads and writes the Actions cache for the stub's alone. Valid:
    /// a run of the door's lane builds the door's image too; a run that
    /// makes computers, the stub's two alone; a run that makes none (its
    /// node runs no container: the suite's `node_classes`), none. In CI the
    /// stub writes the cache and its next build reads it. Invalid: the
    /// door's image reads the stub's cache, where none of its layers are,
    /// or writes it, which would replace the stub's there (a run of the
    /// door's lane alone too, its door the first image it builds).
    #[test]
    fn a_run_builds_ahead_only_the_images_its_node_builds() {
        let cell = fragment_devstack::cell_dir();
        let config = fragment_devstack::read_config(&cell).unwrap();
        let gha = "type=gha,scope=e2e-stub";
        let saving = |k: &str| match k {
            "FRAGMENT_IMAGE_CACHE" => Some(gha.to_string()),
            "FRAGMENT_IMAGE_CACHE_SAVE" => Some("true".to_string()),
            _ => None,
        };
        let (computers, doors) = (fragment_devstack::COMPUTER_CLASS.to_string(), fragment_devstack::DOOR_CLASS.to_string());
        let shown = |classes: &[String]| super::ahead(config.clone(), &cell, classes, saving).unwrap().into_iter().map(|(name, _, cache)| (name, cache.join(" "))).collect::<Vec<_>>();
        let (reads, writes) = (format!("--cache-from {gha}"), format!("--cache-from {gha} --cache-to {gha},mode=max,ignore-error=true"));
        let stubs = [("stub".to_string(), writes), ("stub-next".to_string(), reads)];
        assert_eq!(shown(std::slice::from_ref(&computers)), stubs, "no door's image for a run without its lane");
        let with_door: Vec<_> = stubs.iter().cloned().chain([("door".to_string(), String::new())]).collect();
        assert_eq!(shown(&[computers.clone(), doors.clone()]), with_door, "the door's image for its lane's run, with no cache flags");
        assert!(shown(&[]).is_empty(), "no image for a run that makes no computer");
        assert_eq!(shown(std::slice::from_ref(&doors)), [("door".to_string(), String::new())], "a door's run alone writes no stub's cache");
        for (_, image, _) in super::ahead(config.clone(), &cell, &[computers, doors], saving).unwrap() {
            assert!(std::path::Path::new(image["dockerfile"].as_str().unwrap()).is_absolute(), "its Dockerfile's path works from anywhere");
        }
    }

    /// Goal: a build ahead of the node leaves no image in Docker's store,
    /// unless it reads a remote cache, whose hits only an exported result
    /// fetches into the builder. Valid: a local build (no cache flags)
    /// exports nothing; CI's (`--cache-from`, and `--cache-to` when it
    /// saves) loads its image. Invalid: a local build that loads an
    /// untagged image no one removes.
    #[test]
    fn a_build_ahead_loads_an_image_only_to_fetch_a_remote_cache() {
        assert_eq!(super::ahead_output(&[]), "--output=type=cacheonly");
        let gha = "type=gha,scope=e2e-stub".to_string();
        assert_eq!(super::ahead_output(&["--cache-from".into(), gha.clone()]), "--load");
        assert_eq!(super::ahead_output(&["--cache-from".into(), gha.clone(), "--cache-to".into(), format!("{gha},mode=max")]), "--load");
    }

    /// Goal: a build's cached steps are counted from BuildKit's plain
    /// progress: a stage's step, then its `CACHED`, once each however often
    /// a step is printed; its internal and auth steps are no stage's.
    #[test]
    fn a_builds_cached_steps_are_counted_from_its_progress() {
        let progress = "#1 [internal] load build definition from Dockerfile\n#1 DONE 0.0s\n#2 [auth] library/rust:pull token\n\
            #8 [stage-2  1/10] FROM docker.io/library/busybox\n#8 CACHED\n#14 [cli  2/25] WORKDIR /src\n#14 CACHED\n\
            #28 [build 6/6] RUN cargo build --release\n#28 0.512 Compiling fragment-bridge\n#28 [build 6/6] RUN cargo build --release\n#28 DONE 93.1s\n#3 CACHED\n";
        assert_eq!(super::cached_steps(progress), (2, 3), "FROM and WORKDIR cached, the bridge compiled; #3 is no stage's step");
        assert_eq!(super::cached_steps(""), (0, 0));
    }
    /// The budget is inclusive, and a one-byte difference stays visible
    /// even when the rounded MB is identical. Extreme sizes never wrap.
    #[test]
    fn the_cell_is_held_to_its_budget() {
        assert_eq!(super::CELL_WASM_MAX_BYTES, 8_000_000);
        for (size, expected) in [
            (0, "0 bytes of Wasm (0.00 MB; budget 8000000 bytes; remaining bytes: 8000000)"),
            (7_999_999, "7999999 bytes of Wasm (8.00 MB; budget 8000000 bytes; remaining bytes: 1)"),
            (8_000_000, "8000000 bytes of Wasm (8.00 MB; budget 8000000 bytes; remaining bytes: 0)"),
        ] {
            assert_eq!(super::within_budget(&super::Wasm::CELL, size, super::OverBudget::Refuse).unwrap(), expected);
        }
        let refused = super::within_budget(&super::Wasm::CELL, super::CELL_WASM_MAX_BYTES + 1, super::OverBudget::Refuse).unwrap_err().to_string();
        assert!(refused.starts_with("cell/build/index_bg.wasm is 8000001 bytes, over its budget of 8000000 bytes (excess bytes: 1;"), "{refused}");
        assert!(refused.contains("CELL_WASM_MAX_BYTES") && refused.contains("Static Assets"), "{refused}");
        let refused = super::within_budget(&super::Wasm::CELL, u64::MAX, super::OverBudget::Refuse).unwrap_err().to_string();
        assert!(refused.starts_with("cell/build/index_bg.wasm is 18446744073709551615 bytes, over its budget of 8000000 bytes (excess bytes: 18446744073701551615;"), "{refused}");
    }

    /// The admin Worker is held to its own budget, far under the cell's,
    /// and its refusal names its own file and limit.
    #[test]
    fn the_admin_is_held_to_its_own_budget() {
        const _: () = assert!(super::ADMIN_WASM_MAX_BYTES * 3 < super::CELL_WASM_MAX_BYTES, "the admin is a small Worker");
        let max = super::ADMIN_WASM_MAX_BYTES;
        assert!(super::within_budget(&super::Wasm::ADMIN, max, super::OverBudget::Refuse).unwrap().ends_with("remaining bytes: 0)"));
        let refused = super::within_budget(&super::Wasm::ADMIN, max + 1, super::OverBudget::Refuse).unwrap_err().to_string();
        assert!(refused.starts_with(&format!("cell/build/admin/index_bg.wasm is {} bytes, over its budget of {max} bytes (excess bytes: 1; xtask/src/build.rs, ADMIN_WASM_MAX_BYTES)", max + 1)), "{refused}");
        assert!(super::Wasm::ADMIN.file.starts_with("cell/") && super::Wasm::ADMIN.file.ends_with(&format!("{}/{}", super::ADMIN_BUILD, super::devstack::built::WASM)), "its file is the one the build writes");
    }

    /// SearchIndex's module is held to its own budget, under the admin's,
    /// and its refusal names its own file and limit.
    #[test]
    fn the_search_index_module_is_held_to_its_own_budget() {
        const _: () = assert!(super::SEARCH_INDEX_WASM_MAX_BYTES < super::ADMIN_WASM_MAX_BYTES, "an object's module is the smallest build");
        let max = super::SEARCH_INDEX_WASM_MAX_BYTES;
        assert!(super::within_budget(&super::Wasm::SEARCH_INDEX, max, super::OverBudget::Refuse).unwrap().ends_with("remaining bytes: 0)"));
        let refused = super::within_budget(&super::Wasm::SEARCH_INDEX, max + 1, super::OverBudget::Refuse).unwrap_err().to_string();
        assert!(refused.starts_with(&format!("cell/build/search-index/index_bg.wasm is {} bytes, over its budget of {max} bytes (excess bytes: 1; xtask/src/build.rs, SEARCH_INDEX_WASM_MAX_BYTES)", max + 1)), "{refused}");
        assert!(super::Wasm::SEARCH_INDEX.file.starts_with("cell/") && super::Wasm::SEARCH_INDEX.file.ends_with(&format!("{}/{}", super::SEARCH_INDEX_BUILD, super::devstack::built::WASM)), "its file is the one the build writes");
    }

    /// The Computer's module is held to its own budget, under the cell's,
    /// and its refusal names its own file and limit.
    #[test]
    fn the_computer_module_is_held_to_its_own_budget() {
        const _: () = assert!(super::COMPUTER_WASM_MAX_BYTES < super::CELL_WASM_MAX_BYTES, "an object's module is smaller than the cell");
        let max = super::COMPUTER_WASM_MAX_BYTES;
        assert!(super::within_budget(&super::Wasm::COMPUTER, max, super::OverBudget::Refuse).unwrap().ends_with("remaining bytes: 0)"));
        let refused = super::within_budget(&super::Wasm::COMPUTER, max + 1, super::OverBudget::Refuse).unwrap_err().to_string();
        assert!(refused.starts_with(&format!("cell/build/computer/index_bg.wasm is {} bytes, over its budget of {max} bytes (excess bytes: 1; xtask/src/build.rs, COMPUTER_WASM_MAX_BYTES)", max + 1)), "{refused}");
        assert!(super::Wasm::COMPUTER.file.starts_with("cell/") && super::Wasm::COMPUTER.file.ends_with(&format!("{}/{}", super::COMPUTER_BUILD, super::devstack::built::WASM)), "its file is the one the build writes");
    }

    /// The Registry's module is held to its own budget, under the cell's,
    /// and its refusal names its own file and limit.
    #[test]
    fn the_registry_module_is_held_to_its_own_budget() {
        const _: () = assert!(super::REGISTRY_WASM_MAX_BYTES < super::CELL_WASM_MAX_BYTES, "an object's module is smaller than the cell");
        let max = super::REGISTRY_WASM_MAX_BYTES;
        assert!(super::within_budget(&super::Wasm::REGISTRY, max, super::OverBudget::Refuse).unwrap().ends_with("remaining bytes: 0)"));
        let refused = super::within_budget(&super::Wasm::REGISTRY, max + 1, super::OverBudget::Refuse).unwrap_err().to_string();
        assert!(refused.starts_with(&format!("cell/build/registry/index_bg.wasm is {} bytes, over its budget of {max} bytes (excess bytes: 1; xtask/src/build.rs, REGISTRY_WASM_MAX_BYTES)", max + 1)), "{refused}");
        assert!(super::Wasm::REGISTRY.file.starts_with("cell/") && super::Wasm::REGISTRY.file.ends_with(&format!("{}/{}", super::REGISTRY_BUILD, super::devstack::built::WASM)), "its file is the one the build writes");
    }

    /// FiniteAgent's module is held to its own budget, under the cell's,
    /// and its refusal names its own file and limit.
    #[test]
    fn the_finite_agent_module_is_held_to_its_own_budget() {
        const _: () = assert!(super::FINITE_AGENT_WASM_MAX_BYTES < super::CELL_WASM_MAX_BYTES, "an object's module is smaller than the cell");
        let max = super::FINITE_AGENT_WASM_MAX_BYTES;
        assert!(super::within_budget(&super::Wasm::FINITE_AGENT, max, super::OverBudget::Refuse).unwrap().ends_with("remaining bytes: 0)"));
        let refused = super::within_budget(&super::Wasm::FINITE_AGENT, max + 1, super::OverBudget::Refuse).unwrap_err().to_string();
        assert!(refused.starts_with(&format!("cell/build/finite-agent/index_bg.wasm is {} bytes, over its budget of {max} bytes (excess bytes: 1; xtask/src/build.rs, FINITE_AGENT_WASM_MAX_BYTES)", max + 1)), "{refused}");
        assert!(super::Wasm::FINITE_AGENT.file.starts_with("cell/") && super::Wasm::FINITE_AGENT.file.ends_with(&format!("{}/{}", super::FINITE_AGENT_BUILD, super::devstack::built::WASM)), "its file is the one the build writes");
    }

    /// The cleaner Worker is held to its own budget, under the admin's: it
    /// reaches the bucket and FPAC's format alone (FIN-783).
    #[test]
    fn the_cleaner_is_held_to_its_own_budget() {
        const _: () = assert!(super::CLEANER_WASM_MAX_BYTES < super::ADMIN_WASM_MAX_BYTES, "the cleaner is smaller than the admin");
        let max = super::CLEANER_WASM_MAX_BYTES;
        assert!(super::within_budget(&super::Wasm::CLEANER, max, super::OverBudget::Refuse).unwrap().ends_with("remaining bytes: 0)"));
        let refused = super::within_budget(&super::Wasm::CLEANER, max + 1, super::OverBudget::Refuse).unwrap_err().to_string();
        assert!(refused.starts_with(&format!("cell/build/cleaner/index_bg.wasm is {} bytes, over its budget of {max} bytes (excess bytes: 1; xtask/src/build.rs, CLEANER_WASM_MAX_BYTES)", max + 1)), "{refused}");
        assert!(super::Wasm::CLEANER.file.starts_with("cell/") && super::Wasm::CLEANER.file.ends_with(&format!("{}/{}", super::CLEANER_BUILD, super::devstack::built::WASM)), "its file is the one the build writes");
    }

    /// Goal: CI's build (`FRAGMENT_WASM_BUDGET=warn`) goes on past every
    /// budget, and says so loudly; a developer's (unset) refuses. Valid: a
    /// size within its budget reads the same either way; one over it warns,
    /// its size and overage in the build's line. Invalid: any other value
    /// of the variable, refused, so a typo never turns a refusal off.
    #[test]
    fn ci_warns_past_a_wasm_budget_where_a_developer_is_refused() {
        use super::OverBudget::{Refuse, Warn};
        assert_eq!(super::OverBudget::from_value(None).unwrap(), Refuse);
        assert_eq!(super::OverBudget::from_value(Some("warn")).unwrap(), Warn);
        for typo in ["", "Warn", "warning", "refuse", "1", "true"] {
            let said = super::OverBudget::from_value(Some(typo)).unwrap_err().to_string();
            assert_eq!(said, format!("FRAGMENT_WASM_BUDGET is warn or unset (refuse), not {typo:?}"));
        }
        for w in [&super::Wasm::CELL, &super::Wasm::ADMIN, &super::Wasm::SEARCH_INDEX, &super::Wasm::COMPUTER, &super::Wasm::REGISTRY, &super::Wasm::CLEANER] {
            let max = w.max_bytes;
            assert_eq!(super::within_budget(w, max, Warn).unwrap(), super::within_budget(w, max, Refuse).unwrap(), "{}", w.file);
            let refused = super::within_budget(w, max + 1, Refuse).unwrap_err().to_string();
            let warned = super::within_budget(w, max + 1, Warn).unwrap();
            assert_eq!(warned, format!("{} bytes of Wasm ({:.2} MB; OVER its budget of {max} bytes by 1 bytes: warned, not refused, FRAGMENT_WASM_BUDGET=warn)", max + 1, (max + 1) as f64 / 1e6));
            assert_eq!(super::warning_annotation(&refused), format!("::warning title=Wasm over its budget::{refused}"), "the refusal's text, whole");
        }
        let warned = super::within_budget(&super::Wasm::CELL, u64::MAX, Warn).unwrap();
        assert!(warned.contains("by 18446744073701551615 bytes"), "{warned}");
        assert_eq!(super::warning_annotation("50% over\r\nnext"), "::warning title=Wasm over its budget::50%25 over%0D%0Anext", "one line, its escapes GitHub's");
    }

    /// Goal: the cell's Wasm holds no path of the machine that built it.
    /// Method: the flags for a checkout's paths, in rustc's order (the last
    /// match wins), after the flags the environment gives, as cargo reads
    /// them; and a Wasm naming a path refused, one without allowed.
    #[test]
    fn the_cell_names_no_local_path() {
        let local = super::LocalPaths { repo: "/w t/fragment".into(), cargo_home: "/home/me/.cargo".into(), sysroot: "/home/me/.rustup/toolchains/stable".into() };
        let ours = local.remapped();
        assert_eq!(
            ours,
            [
                "--remap-path-prefix=/w t/fragment=",
                "--remap-path-prefix=src=cell/src",
                "--remap-path-prefix=/home/me/.cargo=/cargo",
                "--remap-path-prefix=/home/me/.rustup/toolchains/stable=/rustc/sysroot",
                "--remap-path-scope=object"
            ]
        );
        let encoded = |given| super::encoded_rustflags(given, &ours[..1]);
        assert_eq!(encoded((None, None)), "--remap-path-prefix=/w t/fragment=", "a path with a space stays one flag");
        assert_eq!(encoded((None, Some(" -C  target-cpu=mvp ".into()))), "-C\x1ftarget-cpu=mvp\x1f--remap-path-prefix=/w t/fragment=");
        assert_eq!(encoded((Some("-Cdebuginfo=0".into()), Some("ignored".into()))), "-Cdebuginfo=0\x1f--remap-path-prefix=/w t/fragment=", "cargo reads the encoded flags first");
        assert_eq!(encoded((Some(String::new()), None)), "--remap-path-prefix=/w t/fragment=");
        assert!(local.named_in(b"\0asm panicked at crates/core/src/oidc.rs:7:5 /cargo/registry/src/x /w t/fragment", "cell/build/index_bg.wasm").is_ok());
        for named in [&b"at /w t/fragment/crates/core/src/oidc.rs"[..], b"/w t/fragment/cell/src/lib.rs", b"/home/me/.cargo/registry/src/x", b"/home/me/.cargo/git/checkouts/x", b"/home/me/.rustup/toolchains/stable/lib/rustlib"] {
            let refused = local.named_in(named, "cell/build/admin/index_bg.wasm").unwrap_err().to_string();
            assert!(refused.contains("LocalPaths::remapped") && refused.starts_with("cell/build/admin/index_bg.wasm names "), "{refused}");
        }
        // a cargo home at /cargo already reads as its remap: allowed, while
        // the repo's paths are still refused
        let docker = super::LocalPaths { cargo_home: "/cargo".into(), ..local };
        assert!(docker.named_in(b"/cargo/registry/src/x /cargo/git/checkouts/x", "cell/build/index_bg.wasm").is_ok());
        assert!(docker.named_in(b"/w t/fragment/crates/core/src/oidc.rs", "cell/build/index_bg.wasm").is_err());
    }

    /// Goal: the cell's Wasm drops its function names and keeps everything
    /// else, byte for byte. Method: a module of a type section, a custom
    /// section that is not `name`, the `name` section (its size over one
    /// LEB128 byte), and the code section; then modules that are not Wasm,
    /// or end inside a section, refused.
    #[test]
    fn the_cell_keeps_no_function_names() {
        let section = |id: u8, payload: &[u8]| -> Vec<u8> {
            let mut s = vec![id];
            let mut n = payload.len();
            loop {
                let byte = (n & 0x7f) as u8;
                n >>= 7;
                s.push(if n == 0 { byte } else { byte | 0x80 });
                if n == 0 {
                    break s.into_iter().chain(payload.iter().copied()).collect();
                }
            }
        };
        let custom = |name: &[u8], body: &[u8]| section(0, &[&[name.len() as u8][..], name, body].concat());
        let header = b"\0asm\x01\0\0\0".to_vec();
        let types = section(1, &[1, 0x60, 0, 0]);
        let producers = custom(b"producers", b"\x00");
        let names = custom(b"name", &[7u8; 300]);
        let code = section(10, &[1, 2, 0, 0x0b]);
        let module = [&header[..], &types, &producers, &names, &code].concat();
        assert_eq!(super::without_names(&module).unwrap(), [&header[..], &types, &producers, &code].concat());
        let kept = [&header[..], &types, &custom(b"names", b"x"), &code].concat();
        assert_eq!(super::without_names(&kept).unwrap(), kept, "a custom section named otherwise stays");
        assert!(super::without_names(b"\0asm\x02\0\0\0").is_err());
        assert!(super::without_names(&module[..module.len() - 1]).is_err(), "a module cut short");
        assert!(super::without_names(&[&header[..], &[1, 0xff, 0xff, 0xff, 0xff, 0x7f]].concat()).is_err(), "a size over 32 bits");
    }

    /// Goal: the Hermes image's inputs are what it runs (docs/computers.md,
    /// "Preview and production": what changes a version), so a change to the
    /// cell, the shell, a blessed template, the e2e, xtask or the docs
    /// builds the same image. Method: its CLI stage
    /// (images/hermes/Dockerfile), and the stub's, the same, against
    /// cargo's own account of the workspace. It copies, whole, the CLI and each workspace crate it
    /// builds from (its normal and build dependencies by path, and theirs);
    /// each other member's manifest alone, and stubs exactly those; the
    /// root manifest and lock; and each template but the platform's own,
    /// which the CLI builds without. Invalid: a new dependency of the CLI's,
    /// a new member or a new template fails here, naming what the stage
    /// lacks, before it fails the image's build or silently leaves it out.
    #[test]
    fn the_cli_stage_copies_what_the_cli_builds_from() {
        use std::collections::{BTreeMap, BTreeSet};
        use std::path::{Path, PathBuf};

        let root = super::devstack::repo_root().canonicalize().expect("the repo");
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let out = super::Command::new(cargo).args(["metadata", "--format-version", "1", "--no-deps", "--offline"]).current_dir(&root).output().expect("cargo metadata");
        assert!(out.status.success(), "cargo metadata: {}", String::from_utf8_lossy(&out.stderr));
        let meta: serde_json::Value = serde_json::from_slice(&out.stdout).expect("its JSON");
        let rel = |p: &str| -> String { Path::new(p).strip_prefix(&root).unwrap_or_else(|_| panic!("{p} is in the repo")).to_string_lossy().into_owned() };
        // each member's directory, by name, and the members it builds from
        let mut dirs = BTreeMap::new();
        let mut needs: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for p in meta["packages"].as_array().expect("its packages") {
            let name = p["name"].as_str().expect("a name").to_string();
            let manifest = PathBuf::from(p["manifest_path"].as_str().expect("its manifest"));
            dirs.insert(name.clone(), rel(manifest.parent().expect("its directory").to_str().expect("a path")));
            let deps = p["dependencies"].as_array().into_iter().flatten();
            // an optional one is built only by a feature that turns it on,
            // which the CLI's do not (crates/templates' `bundle`: its
            // manifest, copied with the members', is all cargo reads)
            let built = deps.filter(|d| d["kind"].is_null() || d["kind"] == "build").filter(|d| d["path"].is_string() && d["optional"] != true);
            needs.insert(name, built.map(|d| d["name"].as_str().expect("a name").to_string()).collect());
        }
        let mut closure = BTreeSet::from(["fragment-cli".to_string()]);
        let mut next = vec!["fragment-cli".to_string()];
        // bounded: each member enters once
        while let Some(n) = next.pop() {
            for d in needs.get(&n).into_iter().flatten() {
                if closure.insert(d.clone()) {
                    next.push(d.clone());
                }
            }
        }
        let whole: BTreeSet<String> = closure.iter().map(|n| dirs[n].clone()).collect();
        let stubbed: BTreeSet<String> = dirs.iter().filter(|(n, _)| !closure.contains(*n)).map(|(_, d)| d.clone()).collect();
        assert!(whole.contains("cli") && whole.contains("crates/templates") && stubbed.contains("crates/e2e"), "{whole:?} {stubbed:?}");

        let mut templates: BTreeSet<String> = BTreeSet::new();
        for entry in std::fs::read_dir(root.join("templates")).expect("templates/").flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.path().is_dir() && !fragment_templates::blessed::BLESSED.contains(&name.as_str()) {
                templates.insert(format!("templates/{name}"));
            }
        }
        // both images carry the CLI. Hermes' stage builds it whole, its other
        // members' manifests and empty sources beside it; the stub's builds
        // its dependencies first, from every member's manifest and empty
        // sources (the CLI's a `main`), then the CLI's crates whole
        let every: BTreeSet<String> = whole.union(&stubbed).cloned().collect();
        let emptied: BTreeSet<String> = every.iter().filter(|d| *d != "cli").cloned().collect();
        for (file, manifests, empties) in [("images/hermes/Dockerfile", &stubbed, &stubbed), ("images/stub/Dockerfile", &every, &emptied)] {
            let dockerfile = std::fs::read_to_string(root.join(file)).expect("the Dockerfile");
            let stage: Vec<&str> = dockerfile.lines().skip_while(|l| !l.starts_with("FROM rust:") || !l.ends_with(" AS cli")).skip(1).take_while(|l| !l.starts_with("FROM ")).collect();
            assert!(!stage.is_empty(), "{file} has its CLI stage (`FROM rust:… AS cli`)");
            let copies: Vec<Vec<&str>> = stage.iter().filter_map(|l| l.strip_prefix("COPY ")).map(|l| l.split_whitespace().collect()).collect();
            let lock = ["Cargo.toml", "Cargo.lock", "./"];
            assert!(copies.iter().any(|c| c.as_slice() == lock), "{file}: the root manifest and lock: {copies:?}");
            let paths: Vec<&str> = copies.iter().filter(|c| c.as_slice() != lock).map(|c| {
                assert!(c.len() == 2 && c[0] == c[1] && !c[0].starts_with("--"), "each copy keeps its path: {c:?}");
                c[0]
            }).collect();
            let copied_whole: BTreeSet<String> = paths.iter().filter(|p| !p.ends_with("/Cargo.toml") && !p.starts_with("templates/")).map(|p| p.to_string()).collect();
            let copied_manifests: BTreeSet<String> = paths.iter().filter_map(|p| p.strip_suffix("/Cargo.toml")).map(str::to_string).collect();
            assert_eq!(copied_whole, whole, "{file}'s stage copies the CLI and each crate it builds from, whole");
            assert_eq!(&copied_manifests, manifests, "{file}: and the members' manifests its stage copies alone");
            let stubs = stage.iter().find_map(|l| l.trim().strip_prefix("for m in ").and_then(|l| l.split_once(';'))).map(|(list, _)| list.split_whitespace().map(str::to_string).collect::<BTreeSet<_>>());
            assert_eq!(stubs.as_ref(), Some(empties), "{file}: and empties exactly those members' sources (`for m in …;`)");

            let copied_templates: BTreeSet<String> = paths.iter().filter(|p| p.starts_with("templates/")).map(|p| p.to_string()).collect();
            assert_eq!(copied_templates, templates, "{file}: and each template the CLI scaffolds: every one but the platform's own");
        }
    }

    #[test]
    fn auxiliary_reuse_fails_closed_on_external_path_dependencies() -> anyhow::Result<()> {
        let base = std::env::temp_dir().join(super::devstack::random_hex(12));
        let repo = base.join("repo");
        let outside = base.join("outside");
        std::fs::create_dir_all(repo.join("crates/local"))?;
        std::fs::create_dir_all(&outside)?;
        let local_manifest = repo.join("crates/local/Cargo.toml");
        let outside_manifest = outside.join("Cargo.toml");
        std::fs::write(&local_manifest, "[package]\nname=\"local\"\n")?;
        std::fs::write(&outside_manifest, "[package]\nname=\"outside\"\n")?;
        let canonical_repo = repo.canonicalize()?;

        let ok = serde_json::json!([
            { "id": "local", "source": null, "manifest_path": local_manifest },
            { "id": "serde", "source": "registry+https://github.com/rust-lang/crates.io-index", "manifest_path": "/cargo/serde/Cargo.toml" }
        ]);
        let key1 = super::verify_resolved_packages(&canonical_repo, ok.as_array().unwrap())?;
        assert!(!key1.is_empty());

        let external = serde_json::json!([
            { "id": "local", "source": null, "manifest_path": local_manifest },
            { "id": "patched", "source": null, "manifest_path": outside_manifest }
        ]);
        assert!(super::verify_resolved_packages(&canonical_repo, external.as_array().unwrap()).is_err());

        std::fs::remove_dir_all(base)?;
        Ok(())
    }
}
