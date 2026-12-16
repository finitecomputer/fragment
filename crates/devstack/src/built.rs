//! Which build of the cell `cell/build/` holds: the release's, which a
//! deploy uploads and the e2e stages, or the development build for local
//! use and managed branch previews (xtask/src/build.rs, `Profile`). Each
//! build removes the mark before it starts and writes it when it is done,
//! naming its profile, the commit it was made from, and the list of every
//! file it wrote with its SHA-256 (`FILES`, beside it, in `sha256sum`'s
//! form): both Workers' Wasm and code and every Static Asset. So a build
//! that failed, is under way, was overwritten by another, or lost, gained
//! or changed a file since leaves no mark that passes, and a deploy that
//! builds nothing ships only its own commit's, whole (`release_from`: CI's,
//! the build its e2e ran).
//!
//! `cargo xtask dev`'s rebuild, the e2e and a deploy share one `build/`,
//! so a lock beside it (`build.lock`, outside it: no copy or upload holds
//! it) keeps them apart: a build holds it alone from clearing the mark to
//! writing it (`building`), and a reader holds it shared while it uses the
//! files (`reading`): the e2e's staging while it copies them, a deploy
//! through its every wrangler try. Each waits for the other, so no build
//! writes among another's, its mark names the bytes it built, and nothing
//! replaces the files a reader checked before it is done with them.

use std::fmt;
use std::fs::{self, File, TryLockError};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// The mark, in the build's directory.
pub const MARK: &str = "built";
/// The list of the build's every file but these two, with its SHA-256,
/// beside the mark, which names the list's own SHA-256.
pub const FILES: &str = "built-files";
/// The cell's Wasm, in the build's directory.
pub const WASM: &str = "index_bg.wasm";
/// The profile of the build a deploy and the e2e take, and no other.
pub const RELEASE: &str = "release";
/// The commit a mark names when its build was made from none: the tree
/// had changes, or was no git checkout.
pub const NO_COMMIT: &str = "-";
/// The most a mark may hold: a profile's name, a hash and a commit.
const MARK_MAX_BYTES: u64 = 256;
/// The most files a build may hold (the release's are about 200), and
/// so the most its list may: a hash, two spaces, a path, a newline each.
const FILES_MAX: usize = 10_000;
const FILES_MAX_BYTES: u64 = FILES_MAX as u64 * 400;
/// The most any one file of a build may be: far over any build's (the
/// release's Wasm is held to 8 MB, dev's is about 7.7 MB).
const FILE_MAX_BYTES: u64 = 64 << 20;

#[derive(Debug)]
pub enum BuiltError {
    /// No mark: no build, or one that failed or is under way.
    Unmarked { dir: PathBuf },
    /// A mark that is not `<profile> <sha256> <commit>`, or a list that
    /// is not `<sha256>  <path>` lines.
    Malformed { file: PathBuf },
    /// A build of another profile: `cargo xtask dev`'s, most likely.
    NotRelease { dir: PathBuf, profile: String },
    /// The release's build, made from another commit than the one asked
    /// for, or from none (`None`: a tree with changes).
    OtherCommit { dir: PathBuf, made_from: Option<String>, wanted: String },
    /// A file the build wrote is missing or changed, or one it did not
    /// write is there (another build wrote over it, or something since).
    Changed { dir: PathBuf, path: String, how: Change },
    TooLarge { file: PathBuf, max: u64 },
    Io { what: String, source: io::Error },
}

impl fmt::Display for BuiltError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const BUILD: &str = "run `cargo xtask build`, with no `cargo xtask dev` rebuilding the cell meanwhile";
        match self {
            BuiltError::Unmarked { dir } => write!(f, "{} holds no finished build of the cell: {BUILD}", dir.display()),
            BuiltError::Malformed { file } => write!(f, "{} is not a build's mark (`<profile> <sha256> <commit>`): {BUILD}", file.display()),
            BuiltError::NotRelease { dir, profile } => {
                write!(f, "{} holds the cell's {profile} build (`cargo xtask dev`'s), not the release's: only the release's is deployed or staged; {BUILD}", dir.display())
            }
            BuiltError::OtherCommit { dir, made_from, wanted } => {
                let made_from = made_from.as_deref().unwrap_or("no commit (its tree had changes)");
                write!(f, "{} holds the release's build of {made_from}, not of {wanted}: a deploy that builds nothing ships its own commit's build alone", dir.display())
            }
            BuiltError::Changed { dir, path, how } => {
                let how = match how {
                    Change::Missing => "is missing",
                    Change::Altered => "is not as its build wrote it",
                    Change::Added => "is not a file its build wrote",
                };
                write!(f, "{}/{path} {how} (another build wrote over it, or something changed it since): {BUILD}", dir.display())
            }
            BuiltError::TooLarge { file, max } => write!(f, "{} is over {max} bytes", file.display()),
            BuiltError::Io { what, source } => write!(f, "{what}: {source}"),
        }
    }
}

/// Each message carries its cause's text, so it names no `source`.
impl std::error::Error for BuiltError {}

/// How a build's files differ from its list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Missing,
    Altered,
    Added,
}

fn read_bounded(file: &Path, max: u64) -> Result<Vec<u8>, BuiltError> {
    let f = fs::File::open(file).map_err(|source| BuiltError::Io { what: format!("open {}", file.display()), source })?;
    let mut bytes = Vec::new();
    f.take(max + 1).read_to_end(&mut bytes).map_err(|source| BuiltError::Io { what: format!("read {}", file.display()), source })?;
    if bytes.len() as u64 > max {
        return Err(BuiltError::TooLarge { file: file.to_path_buf(), max });
    }
    Ok(bytes)
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Every file under `dir` but the mark and its list, by its path there
/// (`/` between names), with its SHA-256. A symlink is read as its file;
/// one to a directory fails as one.
fn files_of(dir: &Path) -> Result<std::collections::BTreeMap<String, String>, BuiltError> {
    let io = |what: String| move |source| BuiltError::Io { what, source };
    let mut files = std::collections::BTreeMap::new();
    let mut dirs = vec![String::new()];
    while let Some(rel) = dirs.pop() {
        let at = dir.join(&rel);
        for entry in fs::read_dir(&at).map_err(io(format!("list {}", at.display())))? {
            let entry = entry.map_err(io(format!("list {}", at.display())))?;
            let name = entry.file_name().into_string().ok().filter(|n| !n.contains('\n')).ok_or_else(|| BuiltError::Malformed { file: entry.path() })?;
            if rel.is_empty() && (name == MARK || name == FILES) {
                continue;
            }
            let path = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            if entry.file_type().map_err(io(format!("read {}", entry.path().display())))?.is_dir() {
                dirs.push(path);
                continue;
            }
            if files.len() == FILES_MAX {
                return Err(BuiltError::TooLarge { file: dir.to_path_buf(), max: FILES_MAX as u64 });
            }
            files.insert(path, sha256_hex(&read_bounded(&entry.path(), FILE_MAX_BYTES)?));
        }
    }
    Ok(files)
}

/// `files` as their list: `<sha256>  <path>` a line, by path, as
/// `sha256sum` writes it (`sha256sum -c built-files` checks it by hand).
fn list(files: &std::collections::BTreeMap<String, String>) -> String {
    files.iter().map(|(path, sha)| format!("{sha}  {path}\n")).collect()
}

/// The lock of `dir`, beside it: `cell/build.lock` for `cell/build`.
fn lock_path(dir: &Path) -> PathBuf {
    dir.with_extension("lock")
}

/// How a lock is held: by a build, alone, or by a reader, with others.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hold {
    Alone,
    Shared,
}

/// `dir`'s lock, held as `hold` asks; one held otherwise is waited for,
/// saying so.
fn lock(dir: &Path, hold: Hold) -> Result<File, BuiltError> {
    let shared = hold == Hold::Shared;
    let path = lock_path(dir);
    let io = |what: &str, source| BuiltError::Io { what: format!("{what} {}", path.display()), source };
    let file = fs::OpenOptions::new().write(true).create(true).truncate(false).open(&path).map_err(|e| io("open", e))?;
    match if shared { file.try_lock_shared() } else { file.try_lock() } {
        Ok(()) => return Ok(file),
        Err(TryLockError::Error(e)) => return Err(io("lock", e)),
        Err(TryLockError::WouldBlock) => eprintln!("waiting for {}: a build of the cell, or the e2e or a deploy reading it, holds it", path.display()),
    }
    if shared { file.lock_shared() } else { file.lock() }.map_err(|e| io("lock", e))?;
    Ok(file)
}

/// A build of `dir` under way (`building`): it holds `dir`'s lock alone
/// until it is dropped. Dropped before `finish` (the build failed, or
/// stopped), it leaves no mark; its process's end, however it comes,
/// releases the lock.
#[must_use = "the build holds its directory until it is dropped"]
pub struct Building {
    dir: PathBuf,
    profile: &'static str,
    /// A development rebuild may retain files only from a whole build of
    /// the same profile, verified under this writer's exclusive lock.
    pub previous: Option<Mark>,
    _lock: File,
}

/// Before a build of `profile` writes into `dir`: it waits for any other
/// build and every reader, then clears the mark, so whatever `dir` holds
/// is no finished build until `finish`.
pub fn building(dir: &Path, profile: &'static str) -> Result<Building, BuiltError> {
    fs::create_dir_all(dir).map_err(|source| BuiltError::Io { what: format!("create {}", dir.display()), source })?;
    let lock = lock(dir, Hold::Alone)?;
    let previous = if profile == RELEASE { None } else { mark_of(dir).ok().filter(|m| m.profile == profile) };
    clear(dir)?;
    Ok(Building { dir: dir.to_path_buf(), profile, previous, _lock: lock })
}

impl Building {
    /// The build is done writing: its mark names the Wasm it wrote, which
    /// no other build could replace meanwhile, and the commit it was made
    /// from (`None`: none, its tree had changes); then it lets `dir` go.
    pub fn finish(self, made_from: Option<&str>) -> Result<Mark, BuiltError> {
        mark(&self.dir, self.profile, made_from)
    }
}

/// A reader's hold on `dir` (`reading`): no build writes it until this is
/// dropped.
#[must_use = "the reader holds the directory until it is dropped"]
pub struct Reading {
    _lock: File,
}

/// Before the files in `dir` are read and used (staged, uploaded): it
/// waits for a build under way to finish, then keeps any other from
/// starting until it is dropped.
pub fn reading(dir: &Path) -> Result<Reading, BuiltError> {
    Ok(Reading { _lock: lock(dir, Hold::Shared)? })
}

/// Before a build writes into `dir`: whatever it held is no finished build.
fn clear(dir: &Path) -> Result<(), BuiltError> {
    for file in [MARK, FILES] {
        match fs::remove_file(dir.join(file)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(BuiltError::Io { what: format!("remove {}", dir.join(file).display()), source: e }),
            _ => {}
        }
    }
    Ok(())
}

/// A commit's name as git gives it: 40 hex digits (SHA-1), or 64 (SHA-256).
fn is_commit(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// After a build of `profile` from `made_from` finished writing `dir`:
/// its list, then the mark that names it.
fn mark(dir: &Path, profile: &str, made_from: Option<&str>) -> Result<Mark, BuiltError> {
    assert!(!profile.is_empty() && !profile.contains(char::is_whitespace), "a profile is one word");
    assert!(made_from.is_none_or(is_commit), "a build is made from a commit, named in full, or from none");
    let write = |file: &str, text: &str| fs::write(dir.join(file), text).map_err(|source| BuiltError::Io { what: format!("write {}", dir.join(file).display()), source });
    let files = files_of(dir)?;
    let list = list(&files);
    let files_sha256 = sha256_hex(list.as_bytes());
    write(FILES, &list)?;
    write(MARK, &format!("{profile} {files_sha256} {}\n", made_from.unwrap_or(NO_COMMIT)))?;
    Ok(Mark { profile: profile.to_owned(), files_sha256, files: files.len(), made_from: made_from.map(str::to_owned) })
}

/// The finished build in `dir`, as its mark names it.
#[derive(Debug, PartialEq, Eq)]
pub struct Mark {
    pub profile: String,
    /// Its list's SHA-256: every file it wrote, each as it wrote it, as
    /// `dir` holds them still.
    pub files_sha256: String,
    /// How many files that is.
    pub files: usize,
    /// The commit it was made from; `None` when its tree had changes.
    pub made_from: Option<String>,
}

/// The finished build in `dir`, every file it wrote there as it wrote
/// it, and no other.
pub fn mark_of(dir: &Path) -> Result<Mark, BuiltError> {
    let file = dir.join(MARK);
    let text = match read_bounded(&file, MARK_MAX_BYTES) {
        Err(BuiltError::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => return Err(BuiltError::Unmarked { dir: dir.to_path_buf() }),
        r => r?,
    };
    let text = String::from_utf8(text).map_err(|_| BuiltError::Malformed { file: file.clone() })?;
    let mut words = text.split_whitespace();
    let (Some(profile), Some(marked), Some(made_from), None) = (words.next(), words.next(), words.next(), words.next()) else {
        return Err(BuiltError::Malformed { file });
    };
    if marked.len() != 64 || !marked.bytes().all(|b| b.is_ascii_hexdigit()) || !(made_from == NO_COMMIT || is_commit(made_from)) {
        return Err(BuiltError::Malformed { file });
    }
    let changed = |path: &str, how| BuiltError::Changed { dir: dir.to_path_buf(), path: path.to_string(), how };
    let listed = match read_bounded(&dir.join(FILES), FILES_MAX_BYTES) {
        Err(BuiltError::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => return Err(changed(FILES, Change::Missing)),
        r => r?,
    };
    if sha256_hex(&listed) != marked {
        return Err(changed(FILES, Change::Altered));
    }
    let listed = String::from_utf8(listed).map_err(|_| BuiltError::Malformed { file: dir.join(FILES) })?;
    let mut written = std::collections::BTreeMap::new();
    for line in listed.lines() {
        let (sha, path) = line.split_once("  ").filter(|(sha, path)| sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit()) && !path.is_empty()).ok_or_else(|| BuiltError::Malformed { file: dir.join(FILES) })?;
        written.insert(path.to_string(), sha.to_string());
    }
    let now = files_of(dir)?;
    for (path, sha) in &written {
        match now.get(path) {
            None => return Err(changed(path, Change::Missing)),
            Some(actual) if actual != sha => return Err(changed(path, Change::Altered)),
            Some(_) => {}
        }
    }
    if let Some(path) = now.keys().find(|p| !written.contains_key(*p)) {
        return Err(changed(path, Change::Added));
    }
    Ok(Mark { profile: profile.to_string(), files_sha256: marked.to_string(), files: written.len(), made_from: (made_from != NO_COMMIT).then(|| made_from.to_string()) })
}

/// That `dir` holds the release's finished build: what a deploy uploads
/// and the e2e stages, never `cargo xtask dev`'s.
pub fn release(dir: &Path) -> Result<Mark, BuiltError> {
    let mark = mark_of(dir)?;
    match mark.profile == RELEASE {
        true => Ok(mark),
        false => Err(BuiltError::NotRelease { dir: dir.to_path_buf(), profile: mark.profile }),
    }
}

/// That `dir` holds the release's finished build made from `commit`, and
/// no other: what a deploy that builds nothing ships (CI's deploy, of the
/// build its e2e ran).
pub fn release_from(dir: &Path, commit: &str) -> Result<Mark, BuiltError> {
    let mark = release(dir)?;
    match mark.made_from.as_deref() == Some(commit) {
        true => Ok(mark),
        false => Err(BuiltError::OtherCommit { dir: dir.to_path_buf(), made_from: mark.made_from, wanted: commit.to_string() }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fragment-built-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Goal: a deploy and the e2e take the release's finished build alone.
    /// Valid: the release's, marked, then checked again unchanged (a replay).
    /// Invalid: no mark, dev's build, a Wasm another build wrote over, a
    /// mark that is not one. Restart: a build that starts clears the mark,
    /// so one that fails or is under way passes as none.
    #[test]
    fn only_the_release_build_passes() {
        let dir = scratch("release");
        fs::write(dir.join(WASM), b"\0asm release").unwrap();
        assert!(matches!(release(&dir), Err(BuiltError::Unmarked { .. })));
        mark(&dir, RELEASE, Some(&"a".repeat(40))).unwrap();
        release(&dir).unwrap();
        release(&dir).unwrap();

        fs::write(dir.join(WASM), b"\0asm dev's, over it").unwrap();
        let moved = release(&dir).unwrap_err();
        assert!(matches!(&moved, BuiltError::Changed { path, how: Change::Altered, .. } if path == WASM), "{moved}");
        assert!(moved.to_string().contains("cargo xtask build"), "{moved}");

        mark(&dir, "devstack", None).unwrap();
        assert_eq!(mark_of(&dir).unwrap().profile, "devstack");
        let dev = release(&dir).unwrap_err();
        assert!(matches!(&dev, BuiltError::NotRelease { profile, .. } if profile == "devstack"), "{dev}");
        assert!(dev.to_string().contains("not the release's"), "{dev}");

        clear(&dir).unwrap();
        clear(&dir).unwrap();
        assert!(matches!(release(&dir), Err(BuiltError::Unmarked { .. })));

        let sha = "a".repeat(64);
        for bad in [
            "",
            "release",
            "release abc -",
            &format!("release {sha}"),
            &format!("release {sha} - extra"),
            &format!("release {} -", "g".repeat(64)),
            &format!("release {sha} {}", "a".repeat(12)),
            &format!("release {sha} {}", "g".repeat(40)),
        ] {
            fs::write(dir.join(MARK), bad).unwrap();
            assert!(matches!(release(&dir), Err(BuiltError::Malformed { .. })), "{bad:?}");
        }
        fs::write(dir.join(MARK), "x".repeat(MARK_MAX_BYTES as usize + 1)).unwrap();
        assert!(matches!(release(&dir), Err(BuiltError::TooLarge { .. })));
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Goal: a deploy that builds nothing (CI's, of the build its e2e ran)
    /// ships its own commit's build, never another's. Valid: the release's
    /// build of this commit, named in full, as SHA-1 or SHA-256, checked
    /// again unchanged (a replay). Invalid: another commit's, a build of
    /// a tree with changes (no commit), this commit's under dev's profile,
    /// and a build of it that another overwrote (unmarked). Restart: a
    /// rebuild of the same commit passes again.
    #[test]
    fn a_build_that_ships_unbuilt_is_its_own_commits() {
        let dir = scratch("commit");
        let (this, other, sha256) = ("c".repeat(40), "d".repeat(40), "e".repeat(64));
        fs::write(dir.join(WASM), b"\0asm release").unwrap();
        mark(&dir, RELEASE, Some(&this)).unwrap();
        let shipped = release_from(&dir, &this).unwrap();
        assert_eq!(shipped, release_from(&dir, &this).unwrap());
        assert_eq!(shipped.made_from.as_deref(), Some(this.as_str()));
        assert_eq!(shipped.files_sha256, sha256_hex(&fs::read(dir.join(FILES)).unwrap()));
        assert_eq!(shipped.files, 1);
        mark(&dir, RELEASE, Some(&sha256)).unwrap();
        release_from(&dir, &sha256).unwrap();

        mark(&dir, RELEASE, Some(&other)).unwrap();
        release(&dir).unwrap();
        let wrong = release_from(&dir, &this).unwrap_err();
        assert!(matches!(&wrong, BuiltError::OtherCommit { made_from: Some(m), wanted, .. } if *m == other && *wanted == this), "{wrong}");
        assert!(wrong.to_string().contains(&format!("of {other}, not of {this}")), "{wrong}");

        mark(&dir, RELEASE, None).unwrap();
        assert_eq!(fs::read_to_string(dir.join(MARK)).unwrap().split_whitespace().nth(2), Some(NO_COMMIT));
        let changed = release_from(&dir, &this).unwrap_err();
        assert!(matches!(&changed, BuiltError::OtherCommit { made_from: None, .. }), "{changed}");
        assert!(changed.to_string().contains("no commit (its tree had changes)"), "{changed}");

        mark(&dir, "devstack", Some(&this)).unwrap();
        assert!(matches!(release_from(&dir, &this), Err(BuiltError::NotRelease { .. })));
        clear(&dir).unwrap();
        assert!(matches!(release_from(&dir, &this), Err(BuiltError::Unmarked { .. })));

        mark(&dir, RELEASE, Some(&this)).unwrap();
        release_from(&dir, &this).unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Goal: a build passes only whole: every file it wrote (both Workers'
    /// Wasm and code, every Static Asset), each as it wrote it, and no other
    /// (Codex review of #1640: a missing content-addressed shell asset
    /// passed). Valid: the build as marked, checked again (a replay).
    /// Invalid: a file missing, one changed, one added, the list changed or
    /// gone. Restart: marked again, the build as it stands passes.
    #[test]
    fn a_build_passes_only_whole() {
        let dir = scratch("whole");
        let this = "c".repeat(40);
        fs::create_dir_all(dir.join("assets")).unwrap();
        fs::create_dir_all(dir.join("admin")).unwrap();
        fs::write(dir.join(WASM), b"\0asm release").unwrap();
        fs::write(dir.join("index.js"), b"import wasm").unwrap();
        fs::write(dir.join("admin").join(WASM), b"\0asm admin").unwrap();
        fs::write(dir.join("assets/shell.3f9a2c1b4d5e.js"), b"shell").unwrap();
        mark(&dir, RELEASE, Some(&this)).unwrap();
        release_from(&dir, &this).unwrap();
        release_from(&dir, &this).unwrap();

        let listed = fs::read_to_string(dir.join(FILES)).unwrap();
        assert_eq!(listed.lines().map(|l| l.split_once("  ").unwrap().1).collect::<Vec<_>>(), ["admin/index_bg.wasm", "assets/shell.3f9a2c1b4d5e.js", "index.js", WASM]);
        assert_eq!(release(&dir).unwrap().files, 4);
        let refused = |how: Change, at: &str| {
            let e = release(&dir).unwrap_err();
            assert!(matches!(&e, BuiltError::Changed { path, how: h, .. } if path == at && *h == how), "{at}: {e}");
            e.to_string()
        };

        fs::remove_file(dir.join("assets/shell.3f9a2c1b4d5e.js")).unwrap();
        assert!(refused(Change::Missing, "assets/shell.3f9a2c1b4d5e.js").contains("assets/shell.3f9a2c1b4d5e.js is missing"));
        fs::write(dir.join("assets/shell.3f9a2c1b4d5e.js"), b"shell").unwrap();
        release(&dir).unwrap();

        fs::write(dir.join("admin").join(WASM), b"\0asm another admin").unwrap();
        refused(Change::Altered, "admin/index_bg.wasm");
        fs::write(dir.join("admin").join(WASM), b"\0asm admin").unwrap();
        fs::write(dir.join("assets/extra.js"), b"not built").unwrap();
        assert!(refused(Change::Added, "assets/extra.js").contains("is not a file its build wrote"));
        fs::remove_file(dir.join("assets/extra.js")).unwrap();
        release(&dir).unwrap();

        // the list itself: one line dropped (so a file seems added), or gone
        let dropped: String = listed.lines().filter(|l| !l.ends_with("index.js")).map(|l| format!("{l}\n")).collect();
        fs::write(dir.join(FILES), &dropped).unwrap();
        refused(Change::Altered, FILES);
        fs::remove_file(dir.join(FILES)).unwrap();
        refused(Change::Missing, FILES);
        fs::write(dir.join(FILES), &listed).unwrap();
        release(&dir).unwrap();

        mark(&dir, RELEASE, Some(&this)).unwrap();
        release_from(&dir, &this).unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }
}
