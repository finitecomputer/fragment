//! pnpm, which installs node_modules from pnpm-lock.yaml
//! (`ensure_modules`), named explicitly as the Node is (node.rs): never a
//! `pnpm` on PATH.
//!
//! The pin (pnpm_release.rs) is pnpm's standalone binary, fetched once from
//! the npm registry into `target/tools/pnpm-<version>-<platform>/pnpm`. Its
//! tarball is checked against the pinned integrity before anything is read
//! from it, and its binary is written beside that directory first: the
//! directory takes its name only once the binary answers with the pinned
//! version, so a directory under that name is always whole.
//!
//! node_modules is its `pnpm install --frozen-lockfile`, from the store pnpm
//! keeps for the machine's user (its default: `~/Library/pnpm/store` on
//! macOS, `~/.local/share/pnpm/store` on Linux, or one on the checkout's own
//! disk when that is another; `PNPM_CONFIG_STORE_DIR` names another). Each
//! package's files are there once, and every checkout's node_modules links
//! them (a clone on APFS, a hard link elsewhere), so a worktree's install
//! fetches and copies nothing the machine already holds (FIN-924). pnpm's
//! cache of the registry's metadata, which it checks the lockfile against,
//! is per user too (its default, not the checkout's `XDG_CACHE_HOME`), so a
//! new worktree fetches none of it again either. It runs again, into an
//! emptied node_modules, whenever package.json, pnpm-lock.yaml,
//! pnpm-workspace.yaml (pnpm's settings), the Node or pnpm differ from what
//! its stamp (`node_modules/.fragment-pnpm-install`) records.

use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use base64::Engine;
use sha2::{Digest, Sha512};

use crate::node::{self, Fetched, Node, NodeError, NODE_VERSION};
pub use crate::pnpm_release::{Tarball, PNPM_VERSION, TARBALLS};

/// Where the binaries' packages come from.
pub const REGISTRY_URL: &str = "https://registry.npmjs.org";
/// A tarball larger than this is refused unread (12.22's: 26 to 31 MB).
pub const TARBALL_BYTES_MAX: u64 = 128 << 20;
/// Its binary larger than this is refused (12.22's: 51 to 70 MB).
pub const BINARY_BYTES_MAX: u64 = 192 << 20;
/// The binary's path in its package's tarball.
const BINARY_ENTRY: &str = "package/pnpm";
const BINARY: &str = "pnpm";
/// What node_modules was installed from (`ensure_modules`).
const STAMP: &str = ".fragment-pnpm-install";
/// What node_modules is installed from, each beside package.json.
const INPUTS: [&str; 3] = ["package.json", "pnpm-lock.yaml", "pnpm-workspace.yaml"];
/// `pnpm install`'s arguments: the lockfile as it is (a lockfile that no
/// longer matches package.json fails the install, never is rewritten), and
/// no check for a newer pnpm.
pub const INSTALL_ARGS: [&str; 3] = ["install", "--frozen-lockfile", "--config.update-notifier=false"];

/// Why there is no pnpm to run, or no node_modules from it.
#[derive(Debug)]
pub enum PnpmError {
    /// No binary is pinned for this machine.
    UnsupportedPlatform { os: &'static str, arch: &'static str },
    Fetch { url: String, detail: String },
    TooLarge { url: String },
    /// The tarball is not the one pinned; nothing of it was read.
    IntegrityMismatch { file: String, expected: String, actual: String },
    Unpack { file: String, detail: String },
    /// `target/tools`' copy of the pin does not answer as the pin.
    Corrupt { dir: PathBuf, detail: String },
    Io { what: String, source: io::Error },
    Node(NodeError),
    Install { detail: String },
}

impl fmt::Display for PnpmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PnpmError::UnsupportedPlatform { os, arch } => write!(f, "no pnpm binary is pinned for {os}/{arch} (crates/devstack/src/pnpm_release.rs)"),
            PnpmError::Fetch { url, detail } => write!(f, "fetching {url}: {detail}"),
            PnpmError::TooLarge { url } => write!(f, "{url} is larger than {TARBALL_BYTES_MAX} bytes; refused"),
            PnpmError::IntegrityMismatch { file, expected, actual } => {
                write!(f, "{file} has integrity {actual}, not the pinned {expected}: refused, nothing read from it")
            }
            PnpmError::Unpack { file, detail } => write!(f, "unpacking {file}: {detail}"),
            PnpmError::Corrupt { dir, detail } => write!(f, "{} is not the pinned pnpm {PNPM_VERSION} ({detail}): remove it, and the next run fetches it again", dir.display()),
            PnpmError::Io { what, source } => write!(f, "{what}: {source}"),
            PnpmError::Node(e) => write!(f, "{e}"),
            PnpmError::Install { detail } => write!(f, "pnpm install: {detail}"),
        }
    }
}

/// Each message carries its cause's text, so it names no `source`.
impl std::error::Error for PnpmError {}

impl From<NodeError> for PnpmError {
    fn from(e: NodeError) -> Self {
        PnpmError::Node(e)
    }
}

fn io_error(what: impl Into<String>) -> impl FnOnce(io::Error) -> PnpmError {
    let what = what.into();
    move |source| PnpmError::Io { what, source }
}

impl Tarball {
    /// Its npm package: `@pnpm/exe.<platform>`.
    pub fn package(&self) -> String {
        format!("@pnpm/exe.{}", self.platform)
    }

    pub fn file_name(&self) -> String {
        format!("exe.{}-{PNPM_VERSION}.tgz", self.platform)
    }

    pub fn url(&self) -> String {
        format!("{REGISTRY_URL}/{}/-/{}", self.package(), self.file_name())
    }

    /// Its name under `target/tools`: the pin's version in it.
    pub fn dir_name(&self) -> String {
        format!("pnpm-{PNPM_VERSION}-{}", self.platform)
    }
}

/// The pinned binary for a machine (`std::env::consts`' OS and ARCH).
pub fn tarball_for(os: &str, arch: &str) -> Option<&'static Tarball> {
    let platform = match (os, arch) {
        ("macos", "aarch64") => "darwin-arm64",
        ("macos", "x86_64") => "darwin-x64",
        ("linux", "aarch64") => "linux-arm64",
        ("linux", "x86_64") => "linux-x64",
        _ => return None,
    };
    let tarball = TARBALLS.iter().find(|t| t.platform == platform);
    assert!(tarball.is_some(), "pnpm_release.rs pins a binary for {platform}");
    tarball
}

/// The pinned pnpm.
#[derive(Debug, Clone)]
pub struct Pnpm {
    pub bin: PathBuf,
}

/// The pin, from `tools` (`target/tools`), fetched there first if it is
/// not. Never a `pnpm` from PATH.
pub fn locate(tools: &Path) -> Result<Pnpm, PnpmError> {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let tarball = tarball_for(os, arch).ok_or(PnpmError::UnsupportedPlatform { os, arch })?;
    let home = tools.join(tarball.dir_name());
    if !home.is_dir() {
        let _lock = lock(tools)?;
        // another run may have fetched it while this one waited
        if !home.is_dir() {
            eprintln!("fetching pnpm {PNPM_VERSION} for {} from {} into {}", tarball.platform, tarball.url(), tools.display());
            let bytes = node::fetch_capped(&tarball.url(), TARBALL_BYTES_MAX).map_err(|e| match e {
                Fetched::TooLarge => PnpmError::TooLarge { url: tarball.url() },
                Fetched::Failed(detail) => PnpmError::Fetch { url: tarball.url(), detail },
            })?;
            install(&bytes, tarball, tools)?;
        }
    }
    installed(&home)
}

fn lock(tools: &Path) -> Result<fs::File, PnpmError> {
    node::lock_tools(tools, "pnpm").map_err(|(what, source)| PnpmError::Io { what, source })
}

/// Whether `pnpm --version`, run with no environment, answers as the pin,
/// and what it answered.
fn answers_as_pin(bin: &Path) -> Result<(bool, String), io::Error> {
    let mut cmd = Command::new(bin);
    cmd.arg("--version").env_clear().stdin(Stdio::null());
    if let Some(dir) = bin.parent() {
        cmd.current_dir(dir);
    }
    // just written, its first run may meet another thread's fork (ETXTBSY)
    let out = node::output_of_fresh(&mut cmd)?;
    let answer = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok((out.status.success() && answer == PNPM_VERSION, answer))
}

/// The pin's directory as a pnpm, once it answers as the pin.
fn installed(home: &Path) -> Result<Pnpm, PnpmError> {
    let corrupt = |detail: String| PnpmError::Corrupt { dir: home.to_path_buf(), detail };
    let bin = home.join(BINARY);
    let (pinned, answer) = answers_as_pin(&bin).map_err(|e| corrupt(format!("its pnpm does not run: {e}")))?;
    if !pinned {
        return Err(corrupt(format!("its pnpm answers {answer:?}")));
    }
    Ok(Pnpm { bin })
}

/// npm's form of a tarball's integrity: `sha512-<base64>`.
pub fn integrity_of(bytes: &[u8]) -> String {
    format!("sha512-{}", base64::engine::general_purpose::STANDARD.encode(Sha512::digest(bytes)))
}

/// A fetched tarball into `tools/<its directory>/pnpm`: verified, its one
/// binary read out beside it (`tools/.partial-pnpm`, a crashed run's
/// cleared first), asked its version, and only then given its directory's
/// name. The caller holds the lock.
fn install(bytes: &[u8], tarball: &Tarball, tools: &Path) -> Result<PathBuf, PnpmError> {
    let file = tarball.file_name();
    let actual = integrity_of(bytes);
    if actual != tarball.integrity {
        return Err(PnpmError::IntegrityMismatch { file, expected: tarball.integrity.to_string(), actual });
    }
    let binary = binary_from(bytes, &file)?;
    let partial = tools.join(".partial-pnpm");
    remove_dir_if_present(&partial)?;
    fs::create_dir_all(&partial).map_err(io_error(format!("create {}", partial.display())))?;
    let bin = partial.join(BINARY);
    let mut out = fs::OpenOptions::new().write(true).create_new(true).mode(0o755).open(&bin).map_err(io_error(format!("create {}", bin.display())))?;
    out.write_all(&binary).map_err(io_error(format!("write {}", bin.display())))?;
    drop(out);
    let (pinned, answer) = answers_as_pin(&bin).map_err(|e| PnpmError::Unpack { file: file.clone(), detail: format!("its pnpm does not run: {e}") })?;
    if !pinned {
        return Err(PnpmError::Unpack { file, detail: format!("its pnpm answers {answer:?}, not {PNPM_VERSION}") });
    }
    let home = tools.join(tarball.dir_name());
    fs::rename(&partial, &home).map_err(io_error(format!("move {} to {}", partial.display(), home.display())))?;
    eprintln!("pnpm {PNPM_VERSION}: {file} verified ({}), its binary in {}", tarball.integrity, home.display());
    Ok(home)
}

/// The binary a package's tarball holds (`package/pnpm`): a regular file,
/// at most `BINARY_BYTES_MAX`.
fn binary_from(tarball: &[u8], file: &str) -> Result<Vec<u8>, PnpmError> {
    let bad = |detail: String| PnpmError::Unpack { file: file.to_string(), detail };
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(tarball));
    // bounded: the tarball's entries, read until the binary
    for entry in archive.entries().map_err(|e| bad(e.to_string()))? {
        let entry = entry.map_err(|e| bad(e.to_string()))?;
        if entry.path().map_err(|e| bad(e.to_string()))?.to_str() != Some(BINARY_ENTRY) {
            continue;
        }
        if entry.header().entry_type() != tar::EntryType::Regular {
            return Err(bad(format!("its {BINARY_ENTRY} is not a regular file")));
        }
        let mut binary = Vec::new();
        entry.take(BINARY_BYTES_MAX + 1).read_to_end(&mut binary).map_err(|e| bad(e.to_string()))?;
        if binary.len() as u64 > BINARY_BYTES_MAX {
            return Err(bad(format!("its {BINARY_ENTRY} is over {BINARY_BYTES_MAX} bytes")));
        }
        return Ok(binary);
    }
    Err(bad(format!("it holds no {BINARY_ENTRY}")))
}

fn remove_dir_if_present(dir: &Path) -> Result<(), PnpmError> {
    match fs::remove_dir_all(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io_error(format!("remove {}", dir.display()))(e)),
    }
}

/// What node_modules is installed from: the pins, and `INPUTS`.
fn stamp(root: &Path) -> Result<String, PnpmError> {
    let mut text = format!("node v{NODE_VERSION}\npnpm {PNPM_VERSION}\n");
    for file in INPUTS {
        let path = root.join(file);
        let bytes = fs::read(&path).map_err(io_error(format!("read {}", path.display())))?;
        text.push_str(&format!("{file} sha256 {}\n", node::sha256_hex(&bytes)));
    }
    Ok(text)
}

/// node_modules at `root` from the pinned pnpm (fetched on first use),
/// when it is missing or its stamp records other inputs. Its lifecycle
/// scripts run on `node`, first on their PATH. pnpm never writes the
/// lockfile; that it did not is checked.
pub fn ensure_modules(node: &Node, root: &Path, tools: &Path, cache: &Path) -> Result<(), PnpmError> {
    if current_stamp(root).as_deref() == Some(stamp(root)?.as_str()) {
        return Ok(());
    }
    // before the lock, which fetching it takes too
    let pnpm = locate(tools)?;
    install_modules(node, &pnpm, root, tools, cache)
}

fn current_stamp(root: &Path) -> Option<String> {
    fs::read_to_string(root.join("node_modules").join(STAMP)).ok()
}

/// `ensure_modules` with its pnpm: under the lock, node_modules emptied
/// (what another lockfile or npm left is no package of this one's, and
/// pnpm would keep it) and installed whole.
fn install_modules(node: &Node, pnpm: &Pnpm, root: &Path, tools: &Path, cache: &Path) -> Result<(), PnpmError> {
    let wanted = stamp(root)?;
    let _lock = lock(tools)?;
    // another run may have installed it while this one waited
    if current_stamp(root).as_deref() == Some(wanted.as_str()) {
        return Ok(());
    }
    eprintln!("pnpm install with pnpm {PNPM_VERSION} and Node v{NODE_VERSION}: node_modules is missing or was installed from other inputs");
    let modules = root.join("node_modules");
    remove_dir_if_present(&modules)?;
    let lockfile = root.join("pnpm-lock.yaml");
    let before = fs::read(&lockfile).map_err(io_error(format!("read {}", lockfile.display())))?;
    let status = node
        .running(&pnpm.bin, cache)?
        .args(INSTALL_ARGS)
        // pnpm's metadata cache at its per-user default, as its store is
        .env_remove("XDG_CACHE_HOME")
        .current_dir(root)
        .stdin(Stdio::null())
        .status()
        .map_err(io_error(format!("run {} install", pnpm.bin.display())))?;
    if !status.success() {
        return Err(PnpmError::Install { detail: format!("failed: {status}") });
    }
    let after = fs::read(&lockfile).map_err(io_error(format!("read {}", lockfile.display())))?;
    if before != after {
        return Err(PnpmError::Install { detail: "it rewrote pnpm-lock.yaml (git diff shows how); nothing should".into() });
    }
    // written last: an install that fails or is cut short leaves no stamp
    let stamp_path = modules.join(STAMP);
    fs::write(&stamp_path, &wanted).map_err(io_error(format!("write {}", stamp_path.display())))?;
    assert_eq!(current_stamp(root).as_deref(), Some(wanted.as_str()), "node_modules' stamp reads back as written");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("devstack-pnpm-{name}-{}", crate::random_hex(6)));
        fs::create_dir_all(&dir).expect("make the test's directory");
        dir
    }

    /// A gzipped tarball of `files` (path, mode, contents).
    fn tarball(files: &[(&str, u32, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
        for (path, mode, contents) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(contents.len() as u64);
            header.set_mode(*mode);
            header.set_cksum();
            builder.append_data(&mut header, path, *contents).unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap()
    }

    fn executable(path: &Path, text: &str) {
        fs::write(path, text).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// Each machine the repo runs on gets its own binary and the integrity
    /// pinned for it, from the registry's package for that platform; any
    /// other machine gets none. Method: the table, read through
    /// `tarball_for`, and the integrities' shape.
    #[test]
    fn each_platform_gets_its_binary_and_integrity() {
        let darwin = tarball_for("macos", "aarch64").expect("Apple silicon");
        assert_eq!(darwin.url(), format!("https://registry.npmjs.org/@pnpm/exe.darwin-arm64/-/exe.darwin-arm64-{PNPM_VERSION}.tgz"));
        assert_eq!(darwin.dir_name(), format!("pnpm-{PNPM_VERSION}-darwin-arm64"));
        assert_eq!(tarball_for("macos", "x86_64").unwrap().platform, "darwin-x64");
        assert_eq!(tarball_for("linux", "aarch64").unwrap().platform, "linux-arm64");
        assert_eq!(tarball_for("linux", "x86_64").unwrap().package(), "@pnpm/exe.linux-x64");
        for (os, arch) in [("windows", "x86_64"), ("freebsd", "x86_64"), ("linux", "riscv64")] {
            assert!(tarball_for(os, arch).is_none(), "{os}/{arch}");
        }
        for (i, t) in TARBALLS.iter().enumerate() {
            let digest = t.integrity.strip_prefix("sha512-").and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok());
            assert_eq!(digest.map(|d| d.len()), Some(64), "{}'s integrity is a SHA-512", t.platform);
            assert!(TARBALLS[..i].iter().all(|o| o.platform != t.platform && o.integrity != t.integrity), "{} is pinned once", t.platform);
        }
        // the registry's own form, as `npm view <package> dist.integrity` prints it
        assert_eq!(integrity_of(b""), "sha512-z4PhNX7vuL3xVChQ1m2AB9Yg5AULVxXcg/SpIdNs6c5H0NE8XYXysP+DGNKHfuwvY7kxvUdBeoGlODJ6+SfaPg==");
    }

    /// A tarball that is not the pinned one is refused before its binary is
    /// read; the one pinned is unpacked and takes its name only once its
    /// binary answers as the pin. Method: a small tarball shaped as the
    /// registry's, pinned under a test platform, installed with its own
    /// integrity and with another; then its binary swapped.
    #[test]
    fn a_tarball_whose_integrity_differs_is_refused_unread() {
        let tools = scratch("integrity");
        let pnpm = format!("#!/bin/sh\necho {PNPM_VERSION}\n");
        let bytes = tarball(&[("package/package.json", 0o644, b"{}"), (BINARY_ENTRY, 0o755, pnpm.as_bytes())]);
        let other = integrity_of(b"another tarball");
        let wrong = Tarball { platform: "test-x64", integrity: Box::leak(other.clone().into_boxed_str()) };
        match install(&bytes, &wrong, &tools) {
            Err(PnpmError::IntegrityMismatch { expected, actual, .. }) => assert_eq!((expected, actual), (other, integrity_of(&bytes))),
            got => panic!("a mismatch is refused, got {got:?}"),
        }
        assert!(!tools.join(wrong.dir_name()).exists() && !tools.join(".partial-pnpm").exists(), "nothing was written");

        let right = Tarball { platform: "test-x64", integrity: Box::leak(integrity_of(&bytes).into_boxed_str()) };
        let home = install(&bytes, &right, &tools).expect("the pinned tarball installs");
        assert_eq!(home, tools.join(format!("pnpm-{PNPM_VERSION}-test-x64")));
        assert!(!tools.join(".partial-pnpm").exists(), "the staging directory is gone");
        assert_eq!(installed(&home).expect("it answers as the pin").bin, home.join("pnpm"));
        // a binary that answers otherwise (a pnpm of the machine's own) is not the pin
        executable(&home.join("pnpm"), "#!/bin/sh\necho 10.0.0\n");
        assert!(matches!(installed(&home), Err(PnpmError::Corrupt { .. })));
        fs::remove_dir_all(&tools).unwrap();
    }

    /// A tarball of the pinned integrity whose binary is missing, or no
    /// file, or answers another version, never takes the directory's name.
    #[test]
    fn a_tarball_without_its_binary_is_refused() {
        let tools = scratch("no-binary");
        let pinned = |bytes: &[u8]| Tarball { platform: "test-x64", integrity: Box::leak(integrity_of(bytes).into_boxed_str()) };
        let missing = tarball(&[("package/package.json", 0o644, b"{}")]);
        let other = tarball(&[(BINARY_ENTRY, 0o755, b"#!/bin/sh\necho 11.0.0\n")]);
        for bytes in [missing, other] {
            let t = pinned(&bytes);
            assert!(matches!(install(&bytes, &t, &tools), Err(PnpmError::Unpack { .. })));
            assert!(!tools.join(t.dir_name()).exists());
        }
        fs::remove_dir_all(&tools).unwrap();
    }

    /// A checkout, a Node whose directory leads PATH, and a pnpm that
    /// records each install (its arguments, the PATH it ran with, and its
    /// XDG_CACHE_HOME) and does what `act` says: `ok`, `fail`, or `rewrite`
    /// (the lockfile).
    struct Bench {
        dir: PathBuf,
        root: PathBuf,
        tools: PathBuf,
        node: Node,
        pnpm: Pnpm,
    }

    impl Bench {
        fn new(name: &str) -> Bench {
            let dir = scratch(name);
            let root = dir.join("repo");
            fs::create_dir_all(&root).unwrap();
            for (file, text) in [("package.json", "{}"), ("pnpm-lock.yaml", "lockfileVersion: '9.0'\n"), ("pnpm-workspace.yaml", "allowBuilds: {}\n")] {
                fs::write(root.join(file), text).unwrap();
            }
            let bin = dir.join("node/bin");
            fs::create_dir_all(&bin).unwrap();
            let node = Node { node: bin.join("node"), bin, npm_cli: dir.join("npm-cli.js") };
            let pnpm = Pnpm { bin: dir.join("pnpm") };
            let log = dir.join("log");
            let act = dir.join("act");
            fs::write(&act, "ok").unwrap();
            executable(
                &pnpm.bin,
                &format!(
                    "#!/bin/sh\necho \"$* | ${{PATH%%:*}} | ${{XDG_CACHE_HOME-per user}}\" >> {log}\nmkdir -p node_modules/.pnpm\ncase $(cat {act}) in\n  fail) exit 3 ;;\n  rewrite) echo changed >> pnpm-lock.yaml ;;\nesac\n",
                    log = log.display(),
                    act = act.display()
                ),
            );
            Bench { tools: dir.join("tools"), dir, root, node, pnpm }
        }

        fn act(&self, what: &str) {
            fs::write(self.dir.join("act"), what).unwrap();
        }

        fn installs(&self) -> Vec<String> {
            fs::read_to_string(self.dir.join("log")).unwrap_or_default().lines().map(String::from).collect()
        }

        fn ensure(&self) -> Result<(), PnpmError> {
            install_modules(&self.node, &self.pnpm, &self.root, &self.tools, &self.dir.join("cache"))
        }
    }

    /// Valid: a checkout with no node_modules is installed once, by the
    /// pinned pnpm with the lockfile frozen, the pinned Node first on its
    /// PATH, and pnpm's caches its own per user, not the checkout's; a
    /// replay finds the stamp and installs nothing. Restart: a
    /// node_modules npm made (its flat packages) is emptied and installed
    /// whole, and a changed input (pnpm's settings) installs again. Method:
    /// a pnpm that logs each run.
    #[test]
    fn node_modules_is_installed_once_per_inputs_and_whole() {
        let b = Bench::new("install");
        let npm_left = b.root.join("node_modules/undici");
        fs::create_dir_all(&npm_left).unwrap();
        fs::write(b.root.join("node_modules/.fragment-npm-ci"), "node v24\n").unwrap();
        b.ensure().expect("it installs");
        let ran = format!("{} | {} | per user", INSTALL_ARGS.join(" "), b.node.bin.display());
        assert_eq!(b.installs(), std::slice::from_ref(&ran));
        assert!(!npm_left.exists(), "npm's packages are gone");
        assert_eq!(current_stamp(&b.root), Some(stamp(&b.root).unwrap()));
        assert!(b.root.join("node_modules/.pnpm").is_dir());

        b.ensure().expect("replayed");
        assert_eq!(b.installs().len(), 1, "a stamp that matches installs nothing");

        fs::write(b.root.join("pnpm-workspace.yaml"), "allowBuilds:\n  esbuild: true\n").unwrap();
        b.ensure().expect("installs again");
        assert_eq!(b.installs(), [ran.clone(), ran]);
        fs::remove_dir_all(&b.dir).unwrap();
    }

    /// Invalid: a pnpm that fails, or that rewrites the lockfile, leaves no
    /// stamp, so the next run installs again. Method: the logging pnpm,
    /// told to fail, then to rewrite.
    #[test]
    fn a_failed_or_rewriting_install_leaves_no_stamp() {
        let b = Bench::new("refused");
        b.act("fail");
        assert!(matches!(b.ensure(), Err(PnpmError::Install { detail }) if detail.contains("failed")));
        assert_eq!(current_stamp(&b.root), None);
        b.act("rewrite");
        assert!(matches!(b.ensure(), Err(PnpmError::Install { detail }) if detail.contains("rewrote pnpm-lock.yaml")));
        assert_eq!(current_stamp(&b.root), None);
        assert_eq!(b.installs().len(), 2, "each run installed");
        fs::remove_dir_all(&b.dir).unwrap();
    }
}
