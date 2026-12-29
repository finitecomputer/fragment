//! The Blood compiler the stranger client (clients/desktop-blood, the e2e's
//! `stranger` section) is built with, named explicitly: never a `blood` on
//! PATH, and never one Blood's own toolchain manager downloads.
//!
//! The pin (blood_release.rs) is fetched once from the release on GitHub
//! into `target/tools/blood-<version>-<platform>/`, as the Node is
//! (node.rs): the tarball checked against the pinned SHA-256 before
//! anything is unpacked, unpacked beside that directory first, and named
//! only once its `blood` answers with the pinned version. Blood's own
//! packages (`http`, `tls`) are fetched by `blood pkg fetch` against the
//! client's `package.lock`, whose hashes Blood checks itself.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

pub use crate::blood_release::{Tarball, BLOOD_VERSION, TARBALLS};
use crate::node::{fetch_capped, lock_tools, output_of_fresh, sha256_hex, Fetched};

/// Where the release tarballs come from.
pub const RELEASES_URL: &str = "https://github.com/anomalyco/blood/releases/download";
/// A tarball larger than this is refused unread (0.0.25's: 140 MB).
pub const TARBALL_BYTES_MAX: u64 = 192 << 20;
/// What one tarball may unpack to (0.0.25's: 88 entries, 270 MB).
pub const UNPACK_ENTRIES_MAX: u32 = 1_000;
pub const UNPACK_BYTES_MAX: u64 = 512 << 20;
/// Where a crashed install's half-unpacked tarball lies, cleared first.
const PARTIAL: &str = ".partial-blood";

/// Why there is no Blood to build with.
#[derive(Debug)]
pub enum BloodError {
    /// No tarball is pinned for this machine.
    UnsupportedPlatform { os: &'static str, arch: &'static str },
    Fetch { url: String, detail: String },
    TooLarge { url: String },
    /// The tarball is not the one pinned; nothing of it was unpacked.
    HashMismatch { file: String, expected: String, actual: String },
    Unpack { file: String, detail: String },
    Io { what: String, source: io::Error },
    /// `target/tools`' copy of the pin does not answer as the pin.
    Corrupt { dir: PathBuf, detail: String },
}

impl fmt::Display for BloodError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BloodError::UnsupportedPlatform { os, arch } => write!(f, "no Blood tarball is pinned for {os}/{arch} (crates/devstack/src/blood_release.rs)"),
            BloodError::Fetch { url, detail } => write!(f, "fetching {url}: {detail}"),
            BloodError::TooLarge { url } => write!(f, "{url} is larger than {TARBALL_BYTES_MAX} bytes; refused"),
            BloodError::HashMismatch { file, expected, actual } => {
                write!(f, "{file} has SHA-256 {actual}, not the pinned {expected}: refused, nothing unpacked")
            }
            BloodError::Unpack { file, detail } => write!(f, "unpacking {file}: {detail}"),
            BloodError::Io { what, source } => write!(f, "{what}: {source}"),
            BloodError::Corrupt { dir, detail } => write!(f, "{} is not the pinned Blood {BLOOD_VERSION} ({detail}): remove it, and the next run fetches it again", dir.display()),
        }
    }
}

/// Each message carries its cause's text, so it names no `source`.
impl std::error::Error for BloodError {}

fn io_error(what: impl Into<String>) -> impl FnOnce(io::Error) -> BloodError {
    let what = what.into();
    move |source| BloodError::Io { what, source }
}

impl Tarball {
    /// Its file name less `.tar.gz`, and its directory's name under `target/tools`.
    pub fn dir_name(&self) -> String {
        format!("blood-{BLOOD_VERSION}-{}", self.platform)
    }

    pub fn url(&self) -> String {
        format!("{RELEASES_URL}/v{BLOOD_VERSION}/{}.tar.gz", self.dir_name())
    }
}

/// The pinned tarball for a machine (`std::env::consts`' OS and ARCH).
pub fn tarball_for(os: &str, arch: &str) -> Option<&'static Tarball> {
    let platform = match (os, arch) {
        ("macos", "aarch64") => "macos-arm64",
        ("linux", "aarch64") => "linux-arm64",
        ("linux", "x86_64") => "linux-x86_64",
        _ => return None,
    };
    let tarball = TARBALLS.iter().find(|t| t.platform == platform);
    assert!(tarball.is_some(), "blood_release.rs pins a tarball for {platform}");
    tarball
}

/// A Blood to build with.
#[derive(Debug, Clone)]
pub struct Blood {
    pub blood: PathBuf,
}

impl Blood {
    /// `blood`, with no arguments yet, for the workspace in `checkout`:
    /// its stores and caches under `state` (`state_home`), the client's pin
    /// the only compiler it runs (`BLOOD_TOOLCHAIN` unset, so the
    /// workspace's `toolchain` must name this one, and no other is ever
    /// downloaded), and nothing of this process's own cargo package.
    /// Blood's packages and objects are content-addressed, so every checkout
    /// shares them; each checkout keeps a store of its own, named by a
    /// digest of its path.
    pub fn command(&self, state: &Path, checkout: &Path) -> Command {
        assert!(state.is_absolute() && checkout.is_absolute(), "Blood's directories are named absolutely: its processes run elsewhere");
        assert!(!state.starts_with(checkout), "Blood refuses a store inside the checkout");
        let store = format!("db-{}", &sha256_hex(checkout.as_os_str().as_encoded_bytes())[..12]);
        let mut cmd = crate::outside_cargo(&self.blood);
        cmd.env("BLOOD_TOOLCHAIN_AUTO", "0")
            .env_remove("BLOOD_TOOLCHAIN")
            .env("BLOOD_DB", state.join(store))
            .env("BLOOD_PKG_CACHE", state.join("pkgs"))
            .env("BLOOD_CACHE_DIR", state.join("objs"));
        cmd
    }
}

/// Where Blood keeps its stores and caches for `checkout`: outside it, as
/// Blood refuses them inside one ("cache directory … is inside checkout"),
/// so not in `target/cache` as the Node's are: `$XDG_CACHE_HOME/fragment-blood`
/// (when that is not inside the checkout: a dev stack's processes have it
/// at `target/cache`), else `~/.cache/fragment-blood`.
pub fn state_home(checkout: &Path) -> Result<PathBuf, BloodError> {
    let from = |var: &str| std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from).filter(|p| p.is_absolute());
    let xdg = from("XDG_CACHE_HOME").filter(|p| !p.starts_with(checkout));
    let base = xdg.or_else(|| from("HOME").map(|h| h.join(".cache"))).filter(|p| !p.starts_with(checkout));
    base.map(|b| b.join("fragment-blood")).ok_or_else(|| BloodError::Io { what: "find a cache directory for Blood outside the checkout (XDG_CACHE_HOME or HOME)".into(), source: io::Error::from(io::ErrorKind::NotFound) })
}

/// The pin, from `tools` (`target/tools`), fetched there first if it is not.
pub fn locate(tools: &Path) -> Result<Blood, BloodError> {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let tarball = tarball_for(os, arch).ok_or(BloodError::UnsupportedPlatform { os, arch })?;
    let home = tools.join(tarball.dir_name());
    if !home.is_dir() {
        let _lock = lock_tools(tools, "Blood").map_err(|(what, source)| BloodError::Io { what, source })?;
        // another run may have fetched it while this one waited
        if !home.is_dir() {
            eprintln!("fetching Blood {BLOOD_VERSION} for {} from {} into {}", tarball.platform, tarball.url(), tools.display());
            let bytes = match fetch_capped(&tarball.url(), TARBALL_BYTES_MAX) {
                Ok(bytes) => bytes,
                Err(Fetched::TooLarge) => return Err(BloodError::TooLarge { url: tarball.url() }),
                Err(Fetched::Failed(detail)) => return Err(BloodError::Fetch { url: tarball.url(), detail }),
            };
            install(&bytes, tarball, tools)?;
        }
    }
    installed(&home)
}

/// Whether `blood --version` answers as the pin (`blood 0.0.25 (…)`), and what it answered.
fn answers_as_pin(blood: &Path) -> Result<(bool, String), io::Error> {
    let mut cmd = Command::new(blood);
    cmd.arg("--version").stdin(Stdio::null());
    let out = output_of_fresh(&mut cmd)?;
    let answer = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let pinned = answer.split_whitespace().take(2).eq(["blood", BLOOD_VERSION]);
    Ok((out.status.success() && pinned, answer))
}

fn installed(home: &Path) -> Result<Blood, BloodError> {
    let corrupt = |detail: String| BloodError::Corrupt { dir: home.to_path_buf(), detail };
    let blood = home.join("blood");
    let (pinned, answer) = answers_as_pin(&blood).map_err(|e| corrupt(format!("its blood does not run: {e}")))?;
    if !pinned {
        return Err(corrupt(format!("its blood answers {answer:?}")));
    }
    Ok(Blood { blood })
}

/// Whether `bytes` are the tarball pinned as `sha256`.
pub fn verify(bytes: &[u8], file: &str, sha256: &str) -> Result<(), BloodError> {
    let actual = sha256_hex(bytes);
    if actual == sha256 {
        Ok(())
    } else {
        Err(BloodError::HashMismatch { file: file.to_string(), expected: sha256.to_string(), actual })
    }
}

/// A fetched tarball into `tools/<its directory>`: verified, unpacked
/// beside it, its `blood` asked its version, and only then given its name.
/// The caller holds the lock.
fn install(bytes: &[u8], tarball: &Tarball, tools: &Path) -> Result<PathBuf, BloodError> {
    let name = tarball.dir_name();
    let file = format!("{name}.tar.gz");
    verify(bytes, &file, tarball.sha256)?;
    let partial = tools.join(PARTIAL);
    remove_dir_if_present(&partial)?;
    let unpacked = partial.join(&name);
    let entries = unpack(bytes, &file, &unpacked)?;
    let (pinned, answer) = answers_as_pin(&unpacked.join("blood")).map_err(|e| BloodError::Unpack { file: file.clone(), detail: format!("its blood does not run: {e}") })?;
    if !pinned {
        return Err(BloodError::Unpack { file, detail: format!("its blood answers {answer:?}, not {BLOOD_VERSION}") });
    }
    let home = tools.join(&name);
    fs::rename(&unpacked, &home).map_err(io_error(format!("move {} to {}", unpacked.display(), home.display())))?;
    remove_dir_if_present(&partial)?;
    eprintln!("Blood {BLOOD_VERSION}: {file} verified (sha256 {}), {entries} entries unpacked into {}", tarball.sha256, home.display());
    Ok(home)
}

fn remove_dir_if_present(dir: &Path) -> Result<(), BloodError> {
    match fs::remove_dir_all(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io_error(format!("remove {}", dir.display()))(e)),
    }
}

/// Whether a tarball entry's path is a plain relative one: Blood's
/// tarballs hold their files at the top, in no directory of their own.
fn plain(path: &Path) -> bool {
    path.components().next().is_some() && path.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// Unpacks a verified tarball into `into`: only files and directories, each
/// on a plain relative path. Returns how many entries it held.
fn unpack(bytes: &[u8], file: &str, into: &Path) -> Result<u32, BloodError> {
    let failed = |detail: String| BloodError::Unpack { file: file.to_string(), detail };
    fs::create_dir_all(into).map_err(io_error(format!("create {}", into.display())))?;
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
    archive.set_preserve_permissions(false);
    archive.set_overwrite(false);
    let (mut count, mut size) = (0u32, 0u64);
    // bounded: UNPACK_ENTRIES_MAX entries and UNPACK_BYTES_MAX bytes
    for entry in archive.entries().map_err(|e| failed(e.to_string()))? {
        let mut entry = entry.map_err(|e| failed(e.to_string()))?;
        count += 1;
        if count > UNPACK_ENTRIES_MAX {
            return Err(failed(format!("more than {UNPACK_ENTRIES_MAX} entries")));
        }
        size = size.saturating_add(entry.header().size().map_err(|e| failed(e.to_string()))?);
        if size > UNPACK_BYTES_MAX {
            return Err(failed(format!("more than {UNPACK_BYTES_MAX} bytes")));
        }
        let kind = entry.header().entry_type();
        if kind == tar::EntryType::XGlobalHeader {
            continue;
        }
        let path = entry.path().map_err(|e| failed(e.to_string()))?.into_owned();
        if !(kind.is_file() || kind.is_dir()) {
            return Err(failed(format!("{} is neither a file nor a directory", path.display())));
        }
        if !plain(&path) {
            return Err(failed(format!("an entry off its directory: {}", path.display())));
        }
        let placed = entry.unpack_in(into).map_err(|e| failed(format!("{}: {e}", path.display())))?;
        if !placed {
            return Err(failed(format!("tar would not place {}", path.display())));
        }
    }
    if count == 0 {
        return Err(failed("no entries".into()));
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("devstack-blood-{name}-{}", crate::random_hex(6)));
        fs::create_dir_all(&dir).expect("make the test's directory");
        dir
    }

    /// A gzipped tarball of `files` (path, mode, contents), and of a
    /// symlink when `link` names one.
    fn tarball(files: &[(&str, u32, &[u8])], link: Option<&str>) -> Vec<u8> {
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
        for (path, mode, contents) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(contents.len() as u64);
            header.set_mode(*mode);
            header.set_cksum();
            builder.append_data(&mut header, path, *contents).unwrap();
        }
        if let Some(path) = link {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_size(0);
            builder.append_link(&mut header, path, "/etc/passwd").unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap()
    }

    /// Each machine the client builds on gets its own tarball and the hash
    /// pinned for it; any other gets none.
    #[test]
    fn each_platform_gets_its_tarball_and_hash() {
        let linux = tarball_for("linux", "x86_64").expect("CI's runners");
        assert_eq!((linux.platform, linux.sha256), ("linux-x86_64", "0c5e90877eda2a174500dbe02f37b35b0c5e771a7e60919b3eb42cb517fd7e84"));
        assert_eq!(linux.url(), format!("https://github.com/anomalyco/blood/releases/download/v{BLOOD_VERSION}/blood-{BLOOD_VERSION}-linux-x86_64.tar.gz"));
        assert_eq!(tarball_for("linux", "aarch64").unwrap().platform, "linux-arm64");
        assert_eq!(tarball_for("macos", "aarch64").unwrap().platform, "macos-arm64");
        for (os, arch) in [("macos", "x86_64"), ("windows", "x86_64"), ("linux", "riscv64")] {
            assert!(tarball_for(os, arch).is_none(), "{os}/{arch}");
        }
        for (i, t) in TARBALLS.iter().enumerate() {
            assert!(t.sha256.len() == 64 && t.sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)), "{}'s hash is SHA-256 hex", t.platform);
            assert!(TARBALLS[..i].iter().all(|o| o.platform != t.platform && o.sha256 != t.sha256), "{} is pinned once", t.platform);
        }
    }

    /// A tarball that is not the pinned one is refused before anything of
    /// it is unpacked; the pinned one takes its name only once its blood
    /// answers as the pin, and a blood that answers otherwise is refused.
    #[test]
    fn a_tarball_whose_hash_differs_is_refused_unpacked() {
        let tools = scratch("hash");
        let blood = format!("#!/bin/sh\necho 'blood {BLOOD_VERSION} (store vintage #test)'\n");
        let bytes = tarball(&[("blood", 0o755, blood.as_bytes()), ("std-store/x", 0o644, b"x")], None);
        let other = sha256_hex(b"another tarball");
        let wrong = Tarball { platform: "test-x86_64", sha256: Box::leak(other.clone().into_boxed_str()) };
        match install(&bytes, &wrong, &tools) {
            Err(BloodError::HashMismatch { expected, actual, .. }) => assert_eq!((expected, actual), (other, sha256_hex(&bytes))),
            got => panic!("a mismatch is refused, got {got:?}"),
        }
        assert!(!tools.join(wrong.dir_name()).exists() && !tools.join(PARTIAL).exists(), "nothing was unpacked");

        let right = Tarball { platform: "test-x86_64", sha256: Box::leak(sha256_hex(&bytes).into_boxed_str()) };
        let home = install(&bytes, &right, &tools).expect("the pinned tarball installs");
        assert_eq!(home, tools.join(right.dir_name()));
        assert!(home.join("std-store/x").is_file() && !tools.join(PARTIAL).exists());
        assert_eq!(installed(&home).expect("it answers as the pin").blood, home.join("blood"));
        fs::write(home.join("blood"), "#!/bin/sh\necho 'blood 0.0.26 (store vintage #x)'\n").unwrap();
        assert!(matches!(installed(&home), Err(BloodError::Corrupt { .. })));
        fs::remove_dir_all(&tools).unwrap();
    }

    /// An entry off a plain relative path, or one that is a link, is refused.
    #[test]
    fn a_tarball_entry_that_escapes_is_refused() {
        let into = scratch("escape");
        let linked = tarball(&[("blood", 0o755, b"x")], Some("std-store"));
        assert!(matches!(unpack(&linked, "t.tar.gz", &into), Err(BloodError::Unpack { .. })));
        assert!(plain(Path::new("std-store/k2-std/x")) && plain(Path::new("./blood")));
        assert!(!plain(Path::new("../x")) && !plain(Path::new("/blood")) && !plain(Path::new("a/../../b")));
        fs::remove_dir_all(&into).unwrap();
    }

    /// Every store and cache is under the state named, a store a checkout's
    /// own, and Blood fetches no other compiler.
    #[test]
    fn blood_keeps_its_stores_outside_the_checkout() {
        let blood = Blood { blood: "/r/target/tools/b/blood".into() };
        let (state, checkout) = (Path::new("/home/me/.cache/fragment-blood"), Path::new("/r"));
        let cmd = blood.command(state, checkout);
        assert_eq!(cmd.get_program(), "/r/target/tools/b/blood");
        let envs: Vec<(&std::ffi::OsStr, Option<&std::ffi::OsStr>)> = cmd.get_envs().collect();
        let store = format!("db-{}", &sha256_hex(b"/r")[..12]);
        for (k, v) in [("BLOOD_DB", store.as_str()), ("BLOOD_PKG_CACHE", "pkgs"), ("BLOOD_CACHE_DIR", "objs")] {
            let want = state.join(v);
            assert!(envs.contains(&(std::ffi::OsStr::new(k), Some(want.as_os_str()))), "{k}");
        }
        let other = blood.command(state, Path::new("/r2"));
        let db = |c: &Command| c.get_envs().find(|(k, _)| *k == "BLOOD_DB").and_then(|(_, v)| v.map(|v| v.to_owned()));
        assert_ne!(db(&cmd), db(&other), "two checkouts keep two stores");
        assert!(envs.contains(&(std::ffi::OsStr::new("BLOOD_TOOLCHAIN_AUTO"), Some(std::ffi::OsStr::new("0")))));
        assert!(envs.contains(&(std::ffi::OsStr::new("BLOOD_TOOLCHAIN"), None)));
        let inside = std::panic::catch_unwind(|| blood.command(Path::new("/r/target/cache/blood"), checkout));
        assert!(inside.is_err(), "a store inside the checkout is refused before Blood refuses it");
    }
}
