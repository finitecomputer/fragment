//! `cargo xtask box pack --celld <path> --computer-image <ref@sha256:…> [--out <dir>] [--version <id>]`: a
//! self-hosted box's release (crates/box, release.rs), made from this
//! checkout: the directory `<out>/<version>/` and its tarball,
//! `<out>/fragment-box-<version>-linux-<arch>.tar.gz`, with its SHA-256
//! beside it (`.sha256`, as `sha256sum -c` reads it). A box unpacks the
//! tarball and runs it with no cargo, Node or checkout of its own.
//!
//! It holds:
//! - `bin/fragment-box`, built here (`--release`);
//! - `bin/celld`, the one `--celld` names: a celld built from
//!   github.com/finitecomputer/celld's default branch (`selfhost`) for
//!   this machine's architecture, whose `--version` it records, and which
//!   must open a box's own services beside public-only egress
//!   (`CELLD_EGRESS_SERVICES`);
//! - `bin/esbuild`, the one devstack's celld bundles with here
//!   (`devstack::celld::esbuild`), and `bin/openbao`, the pinned one;
//! - `cell/`: the release's build of the cell (`cargo xtask build`, its
//!   Wasm held to the budget), staged as the e2e stages it
//!   (`devstack::stage_project`), with the npm packages its entry imports
//!   and its computers' images left to the box (it names its own);
//! - `release.json`: its manifest (version, commit, architecture, schema,
//!   celld, the agents' computer image, and every file's SHA-256).
//!
//! The agents' image is not built here, nor on the box: `--computer-image`
//! names it, as CI built and published it for every architecture, by its
//! registry reference pinned to the digest of its multi-architecture index.
//! The box's engine pulls it once, at its first start.
//!
//! The version is the commit's (12 hex digits), `-dirty` after it when
//! the tree has changes, then 8 hex digits of what the release holds (its
//! files' SHA-256s), unless `--version` names one: two packs of one commit
//! with another celld are two releases, never one directory unpacked over
//! the other on a box.
//!
//! Pack on the box's own distribution (Debian 13 for a Mac's Lima box) or
//! one with an older glibc, on its architecture: the binaries it builds
//! and copies link the glibc of the machine they were built on, and a box
//! with an older one refuses to run them ("GLIBC_2.x not found").

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};
use fragment_box::release::{self, Manifest, MANIFEST};
use fragment_devstack as devstack;

/// What `box pack` is asked for.
struct Args {
    celld: PathBuf,
    computer_image: String,
    out: PathBuf,
    version: Option<String>,
}

fn args(args: &[String]) -> Result<Args> {
    let usage = "usage: cargo xtask box pack --celld <path> --computer-image <ref@sha256:…> [--out <dir>] [--version <id>]";
    let Some(("pack", rest)) = args.split_first().map(|(c, r)| (c.as_str(), r)) else { bail!("{usage}") };
    let (mut celld, mut image, mut out, mut version) = (None, None, None, None);
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        let mut value = || it.next().cloned().context(usage);
        match a.as_str() {
            "--celld" => celld = Some(PathBuf::from(value()?)),
            "--computer-image" => image = Some(value()?),
            "--out" => out = Some(PathBuf::from(value()?)),
            "--version" => version = Some(value()?),
            _ => bail!("{usage}"),
        }
    }
    let computer_image = image.context(usage)?;
    anyhow::ensure!(
        fragment_box::config::pinned_reference(&computer_image),
        "--computer-image is a registry reference pinned by its digest (`<name>@sha256:<64 hex>`), or an image the box's engine holds (`celld-image:<64 hex>`), not {computer_image:?}: a box builds no image"
    );
    Ok(Args { celld: celld.context(usage)?, computer_image, out: out.unwrap_or_else(|| devstack::repo_root().join("target/box")), version })
}

pub fn run(argv: &[String]) -> Result<()> {
    let a = args(argv)?;
    let root = devstack::repo_root();
    anyhow::ensure!(cfg!(target_os = "linux"), "a box's release is Linux's: pack it on the Linux machine of its architecture");
    let arch = std::env::consts::ARCH;
    let commit = git(&root, &["rev-parse", "HEAD"])?;
    let dirty = !git(&root, &["status", "--porcelain", "--untracked-files=no"])?.is_empty();
    if let Some(v) = &a.version {
        anyhow::ensure!(release::valid_version(v), "--version is a release id that starts with a letter or digit: 1 to {} of letters, digits, `.`, `_` and `-`, not {v:?}", fragment_core::release::ID_MAX_BYTES);
    }
    let celld_version = celld_version(&a.celld)?;
    // the box runs it with public-only egress and its own services opened
    // (fragment_box::stack::egress_settings): a celld from before that is
    // refused here, not at the box's first start
    let sample = [(fragment_box::stack::PUBLIC_ONLY_VAR.to_string(), "1".to_string()), (fragment_box::stack::SERVICES_VAR.to_string(), "127.0.0.1:8792".to_string())];
    fragment_box::stack::takes_egress_services(&a.celld, &sample)?;
    // the release's cell, its Wasm held to the budget, and the box's binary
    crate::build::cell()?;
    crate::run(devstack::outside_cargo("cargo").args(["build", "--release", "--locked", "-p", "fragment-box", "--manifest-path"]).arg(root.join("Cargo.toml")))?;
    // staged under a name of this run's, then named for what it holds
    fs::create_dir_all(&a.out)?;
    let dir = a.out.join(format!(".staging-{}", devstack::random_hex(6)));
    fs::create_dir_all(dir.join("bin"))?;
    install(&root.join("target/release/fragment-box"), &dir.join("bin/fragment-box"))?;
    install(&a.celld, &dir.join("bin/celld"))?;
    install(&devstack::celld::esbuild()?, &dir.join("bin/esbuild"))?;
    let openbao = devstack::openbao::locate(&root.join(devstack::TOOLS_DIR)).map_err(|e| anyhow::anyhow!("OpenBao: {e}"))?;
    install(&openbao, &dir.join("bin/openbao"))?;
    stage_cell(&root, &dir.join("cell"))?;
    let schema = crate::deploy::schema_id(&devstack::read_config(&root.join("cell"))?)?;
    let mut files = BTreeMap::new();
    release::walk(&dir, &dir, &mut files)?;
    let version = match a.version {
        Some(v) => v,
        None => format!("{}{}-{}", &commit[..12], if dirty { "-dirty" } else { "" }, &contents_key(&files)[..8]),
    };
    let manifest = Manifest { version: version.clone(), commit, arch: arch.into(), schema, celld: celld_version, computer_image: Some(a.computer_image), files };
    fs::write(dir.join(MANIFEST), serde_json::to_string_pretty(&manifest)?)?;
    // named for its version: a pack of the same contents again replaces
    // its own copy here, under --out, and nothing else
    let staged = dir;
    let dir = a.out.join(&version);
    if dir.exists() {
        fs::remove_dir_all(&dir).with_context(|| format!("clear {}", dir.display()))?;
    }
    fs::rename(&staged, &dir).with_context(|| format!("move {} to {}", staged.display(), dir.display()))?;
    // read back as a box reads it
    release::Release::at(&dir)?.verify()?;
    let tarball = a.out.join(format!("fragment-box-{version}-linux-{arch}.tar.gz"));
    let sum = write_tarball(&dir, &version, &tarball)?;
    let name = tarball.file_name().and_then(|n| n.to_str()).context("the tarball's name")?;
    fs::write(a.out.join(format!("{name}.sha256")), format!("{sum}  {name}\n"))?;
    println!("box release {version} ({arch}, schema {}, {}): {} files; computers on {}", manifest.schema, manifest.celld, manifest.files.len(), manifest.computer_image.as_deref().unwrap_or_default());
    println!("  directory: {}", dir.display());
    println!("  cell:      {}", dir.join("cell").display());
    println!("  tarball:   {} (sha256 {sum})", tarball.display());
    Ok(())
}

/// The SHA-256 of a release's files as its manifest lists them (each path
/// and its SHA-256, in order): what it holds, in hex.
fn contents_key(files: &BTreeMap<String, String>) -> String {
    use sha2::Digest as _;
    let mut hasher = sha2::Sha256::new();
    for (path, sum) in files {
        hasher.update(path.as_bytes());
        hasher.update(b"\0");
        hasher.update(sum.as_bytes());
        hasher.update(b"\n");
    }
    format!("{:x}", hasher.finalize())
}

/// `git <args>` in the repo, its output trimmed.
fn git(root: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git").args(args).current_dir(root).output().context("run git")?;
    anyhow::ensure!(out.status.success(), "git {} failed: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    Ok(String::from_utf8(out.stdout)?.trim().to_string())
}

/// What a celld says of itself: `celld <version> (V8 <version>)`.
fn celld_version(celld: &Path) -> Result<String> {
    let out = Command::new(celld).arg("--version").output().with_context(|| format!("run {} --version", celld.display()))?;
    let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
    anyhow::ensure!(out.status.success() && said.starts_with("celld "), "{} is no celld: --version said {said:?}", celld.display());
    Ok(said)
}

/// `from`, copied to `to`, executable.
fn install(from: &Path, to: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::copy(from, to).with_context(|| format!("copy {} to {}", from.display(), to.display()))?;
    fs::set_permissions(to, fs::Permissions::from_mode(0o755))?;
    Ok(())
}

/// The cell, staged at `to` as the e2e stages it (its release build, its
/// configs less `build`, its shim), less what the box names itself: the
/// computers' images (the release's pinned one, `Manifest::computer_image`) and
/// the SimpleX doors' class, which a box runs none of. Beside it, the npm
/// packages its entry imports (`npm_closure`), which celld's esbuild finds
/// above the entry.
fn stage_cell(root: &Path, to: &Path) -> Result<PathBuf> {
    let cell = devstack::stage_project(to)?;
    let path = cell.join("wrangler.jsonc");
    let mut config: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path)?)?;
    let containers = config["containers"].as_array_mut().context("the cell's config names its containers")?;
    containers.retain(|c| c["class_name"] != devstack::DOOR_CLASS);
    let computer = containers.iter_mut().find(|c| c["class_name"] == devstack::COMPUTER_CLASS).context("the cell's config has the computers' class")?;
    computer["images"] = serde_json::json!({});
    fs::write(&path, serde_json::to_string_pretty(&config)?)?;
    for package in npm_closure(root)? {
        copy_dir(&root.join("node_modules").join(&package), &cell.join("node_modules").join(&package))?;
    }
    Ok(cell)
}

/// The npm packages the cell's entry imports, and theirs: package.json's
/// `dependencies` (its devDependencies build, and stay out), each read
/// from node_modules (the pinned Node's `npm ci`), and each of theirs.
fn npm_closure(root: &Path) -> Result<Vec<String>> {
    let deps = |dir: &Path| -> Result<Vec<String>> {
        let path = dir.join("package.json");
        let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).with_context(|| format!("read {} (the pinned Node's npm ci installs it: cargo xtask check)", path.display()))?)?;
        Ok(v["dependencies"].as_object().map(|d| d.keys().cloned().collect()).unwrap_or_default())
    };
    let mut found: Vec<String> = vec![];
    let mut next = deps(root)?;
    // bounded: each package is taken once, and node_modules is finite
    while let Some(p) = next.pop() {
        if found.contains(&p) {
            continue;
        }
        anyhow::ensure!(!p.contains("..") && !p.starts_with('/'), "an npm package's name: {p:?}");
        next.extend(deps(&root.join("node_modules").join(&p))?);
        found.push(p);
    }
    found.sort();
    Ok(found)
}

/// A directory copied whole; a link in it is refused (a release holds
/// files and directories alone: release.rs `walk`).
fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from).with_context(|| format!("read {}", from.display()))? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), &target)?;
        } else {
            bail!("{} is neither a file nor a directory", entry.path().display());
        }
    }
    Ok(())
}

/// `dir`, as `<version>/…`, into a gzipped tarball at `to`: its SHA-256.
fn write_tarball(dir: &Path, version: &str, to: &Path) -> Result<String> {
    use sha2::Digest as _;
    {
        let file = fs::File::create(to).with_context(|| format!("create {}", to.display()))?;
        let gz = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        let mut tar = tar::Builder::new(gz);
        tar.follow_symlinks(false);
        tar.append_dir_all(version, dir)?;
        tar.into_inner()?.finish()?.sync_all()?;
    }
    let mut hasher = sha2::Sha256::new();
    std::io::copy(&mut fs::File::open(to)?, &mut hasher)?;
    Ok(format!("{:x}", hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: a release names its agents' image pinned by its digest, or is
    /// not packed: a box builds nothing and trusts no moving tag.
    #[test]
    fn a_release_names_a_pinned_image() {
        let argv = |image: &str| -> Vec<String> { ["pack", "--celld", "/x/celld", "--computer-image", image].iter().map(|s| s.to_string()).collect() };
        let pinned = format!("ghcr.io/finitecomputer/fragment-hermes@sha256:{}", "a".repeat(64));
        assert_eq!(args(&argv(&pinned)).unwrap().computer_image, pinned);
        for bad in ["ghcr.io/finitecomputer/fragment-hermes:latest", "ghcr.io/finitecomputer/fragment-hermes@sha256:abc", ""] {
            assert!(args(&argv(bad)).is_err(), "taken: {bad:?}");
        }
        let without: Vec<String> = ["pack", "--celld", "/x/celld"].iter().map(|s| s.to_string()).collect();
        assert!(args(&without).err().expect("refused").to_string().contains("--computer-image"));
    }

    /// Goal: a release's name follows what it holds: a file changed (a
    /// celld swapped) is another release; the same files, the same name.
    #[test]
    fn a_release_is_named_for_what_it_holds() {
        let files: BTreeMap<String, String> = [("bin/celld".to_string(), "a".repeat(64)), ("cell/entry.mjs".to_string(), "b".repeat(64))].into();
        let mut other = files.clone();
        other.insert("bin/celld".into(), "c".repeat(64));
        assert_eq!(contents_key(&files), contents_key(&files.clone()));
        assert_ne!(contents_key(&files), contents_key(&other));
        assert_eq!(contents_key(&files).len(), 64);
    }

    /// Goal: the npm packages a release carries are the cell's
    /// dependencies and theirs, never its devDependencies (wrangler,
    /// esbuild).
    #[test]
    fn the_cell_carries_its_dependencies_alone() {
        let root = devstack::repo_root();
        assert!(root.join("node_modules/@cloudflare/sandbox").is_dir(), "no node_modules: the pinned Node's npm ci installs it (cargo xtask check)");
        let found = npm_closure(&root).unwrap();
        assert!(found.contains(&"@cloudflare/sandbox".to_string()), "{found:?}");
        assert!(!found.iter().any(|p| p == "wrangler" || p == "esbuild"), "{found:?}");
    }
}
