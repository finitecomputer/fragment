//! The Hermes image's answer to the platform's hold (docs/computers.md,
//! "The hold"). Before a save the
//! platform touches `/run/computer/hold` and waits for `held`. This image
//! answers once its bridge claims nothing (the bridge's own answer,
//! `BRIDGE_HELD`) and once it has copied every SQLite database under
//! `/data` with SQLite's online backup, each whole and as of one moment,
//! into a staging directory the save keeps. Its answer names exactly what
//! it copied (each database and its `-wal`, `-shm`, `-journal`) as what the
//! save leaves out, so a hot copy of a database Hermes is writing, which
//! could tear, is never what a wake
//! restores; a database made after the copy is named by none, and is kept
//! hot rather than lost. A restore puts the copies back before Hermes
//! starts, and `PRAGMA quick_check` proves each before the guest takes a
//! turn.
//!
//! Why SQLite's backup API from Rust (rusqlite), not Hermes' own: `hermes
//! backup --quick` copies a fixed list of files under one home, missing a
//! database a plugin or a profile keeps elsewhere; its `_safe_copy_db` is
//! per file, but copies 256 pages a step with 0.1 s between, so a busy
//! database restarts its copy and a large one takes seconds the hold does
//! not have. One `step(-1)` copies a database in one read transaction: a
//! consistent copy whatever writes beside it, never restarted.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The platform's hold, and this image's answer to it.
pub const HOLD: &str = "/run/computer/hold";
pub const HELD: &str = "/run/computer/held";
/// What this image says of a hold it has not answered yet: what it waits
/// on, or why its copy failed (the platform logs it, docs/computers.md),
/// at most this long.
pub const UNHELD: &str = "/run/computer/unheld";
pub const UNHELD_MAX_BYTES: usize = 1024;
/// The bridge's own answer (its `BRIDGE_HELD`): no claim in flight.
pub const BRIDGE_HELD: &str = "/var/lib/fragment-run/bridge-held";
/// What a computer keeps, and where the copies wait, under names the save
/// keeps (`<n>.sqlite`), with the manifest that names them written last.
pub const DATA: &str = "/data";
pub const STAGING: &str = "/data/held-copies";
/// Each linked agent's SimpleX core (the bridge's simplex/run.rs): never
/// copied under a hold, since the bridge answers a hold only once every
/// core has stopped, so the save takes its databases whole as they are.
/// A copy would need the core's databases readable as the hermes user,
/// and in WAL mode a reader that cannot write their directory cannot open
/// them.
pub const SIMPLEX: &str = "/data/simplex";
const MANIFEST: &str = "manifest.json";
/// The live files beside a database that are its, never a copy's.
const SIDECARS: [&str; 3] = ["-wal", "-shm", "-journal"];
/// Directory entries one walk of `/data` reads at most.
const WALK_ENTRIES_MAX: usize = 200_000;
/// Databases one hold copies at most (the platform's answer bound: four
/// lines each).
pub const DATABASES_MAX: usize = 128;
/// A line the answer names is at most this long (the platform's bound).
const LINE_MAX_BYTES: usize = 256;
/// A copy's tries while its database is locked (a checkpoint, a recovery),
/// and the pause between. One locked longer is held by its owner (SQLite's
/// exclusive locking mode, in which a running Chromium keeps its own
/// databases): no copy of one moment can be had while it runs, so it is
/// kept hot, as one made after the copy is.
const COPY_TRIES_MAX: u32 = 20;
const COPY_RETRY_MS: u64 = 50;
/// The 16 bytes every SQLite database begins with.
const SQLITE_HEADER: &[u8; 16] = b"SQLite format 3\0";

/// Why a hold could not be answered, or a copy put back or checked.
#[derive(Debug)]
pub enum HeldError {
    /// A directory could not be read.
    Walk { path: PathBuf, why: String },
    /// More entries or databases than a hold reads.
    TooMany { what: &'static str, max: usize },
    Copy { path: PathBuf, why: String },
    Staging(String),
    /// The manifest does not read, or names what is no copy of ours.
    Manifest(String),
    /// A database's check failed: the save that restored it is unusable.
    Check { path: PathBuf, why: String },
}

impl std::fmt::Display for HeldError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HeldError::Walk { path, why } => write!(f, "{}: {why}", path.display()),
            HeldError::TooMany { what, max } => write!(f, "more than {max} {what}"),
            HeldError::Copy { path, why } => write!(f, "copying {}: {why}", path.display()),
            HeldError::Staging(why) => write!(f, "the staging: {why}"),
            HeldError::Manifest(why) => write!(f, "the manifest: {why}"),
            HeldError::Check { path, why } => write!(f, "{} failed its check: {why}", path.display()),
        }
    }
}

/// One copy: its name in the staging, the live path it is of, its size,
/// and the owner and mode the live file had.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Copied {
    pub file: String,
    pub path: String,
    pub bytes: u64,
    pub uid: u32,
    pub gid: u32,
    pub mode: u32,
}

/// The staging's manifest, written once every copy is whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub copies: Vec<Copied>,
}

/// `text`, at most `max` bytes, cut at a character.
pub fn cut(text: &str, max: usize) -> &str {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn named_db(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "db")
}

/// Whether the file at `path` begins as every SQLite database does (its
/// first 16 bytes). One that does not, whatever its name, is no database:
/// an empty file, or another program's own format (Mesa's shader cache is
/// `mesa_cache.db`).
fn is_sqlite(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 16];
    std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)).is_ok() && &head == SQLITE_HEADER
}

/// Every SQLite database the answer leaves out: each regular file named
/// `*.db` under `root`, outside `skip` (the staging, and what the save
/// keeps whole) and outside what the save leaves out whole
/// (`left_out_whole`: throwaway browser profiles and caches, never copied,
/// never checked), that begins with SQLite's header. Whatever else is so
/// named (a directory, which is walked; a link, which is not followed; a
/// file of another format, such as the agent's desktop's Mesa shader
/// cache) is no database to copy: the answer names it not, so the save
/// keeps it as it is.
pub fn databases(root: &Path, skip: &[&Path]) -> Result<Vec<PathBuf>, HeldError> {
    let gone = whole_matcher(root)?;
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    let mut seen = 0usize;
    // bounded by WALK_ENTRIES_MAX
    while let Some(dir) = stack.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && dir != root => continue,
            Err(e) => return Err(HeldError::Walk { path: dir, why: e.to_string() }),
        };
        for entry in entries {
            let entry = entry.map_err(|e| HeldError::Walk { path: dir.clone(), why: e.to_string() })?;
            seen += 1;
            if seen > WALK_ENTRIES_MAX {
                return Err(HeldError::TooMany { what: "entries under /data", max: WALK_ENTRIES_MAX });
            }
            let path = entry.path();
            if skip.iter().any(|s| path == *s) {
                continue;
            }
            // a file that went as it was read is no database to keep
            let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
            let file_type = meta.file_type();
            if file_type.is_dir() {
                // the save leaves it out whole: nothing in it is copied
                if !gone.matched(&path, true).is_ignore() {
                    stack.push(path);
                }
            } else if file_type.is_file() && named_db(&path) && is_sqlite(&path) {
                found.push(path);
            }
        }
    }
    if found.len() > DATABASES_MAX {
        return Err(HeldError::TooMany { what: "databases", max: DATABASES_MAX });
    }
    found.sort();
    Ok(found)
}

/// Why one database was not copied.
#[derive(Debug)]
enum Uncopied {
    /// Locked through every try: its owner's, kept hot.
    Locked,
    Failed(String),
}

/// Copies `src` whole into `dst` (a new file), by SQLite's online backup
/// in one step: one read transaction, so the copy is of one moment
/// whatever writes beside it. A locked source is tried again, bounded.
fn copy_one(src: &Path, dst: &Path) -> Result<(), Uncopied> {
    use rusqlite::backup::{Backup, StepResult};
    let failed = |e: rusqlite::Error| Uncopied::Failed(e.to_string());
    let from = rusqlite::Connection::open_with_flags(src, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(failed)?;
    // the tries below are the only wait (rusqlite's own is 5 s a step)
    from.busy_timeout(std::time::Duration::ZERO).map_err(failed)?;
    let mut to = rusqlite::Connection::open(dst).map_err(failed)?;
    {
        let backup = Backup::new(&from, &mut to).map_err(failed)?;
        let mut tries = 0;
        // bounded by COPY_TRIES_MAX
        loop {
            tries += 1;
            match backup.step(-1).map_err(failed)? {
                StepResult::Done => break,
                StepResult::More => {}
                StepResult::Busy | StepResult::Locked if tries < COPY_TRIES_MAX => std::thread::sleep(std::time::Duration::from_millis(COPY_RETRY_MS)),
                StepResult::Busy | StepResult::Locked => return Err(Uncopied::Locked),
                other => return Err(Uncopied::Failed(format!("{other:?} after {tries} tries"))),
            }
            if tries >= COPY_TRIES_MAX {
                return Err(Uncopied::Failed(format!("not done after {tries} steps")));
            }
        }
    }
    // the copy stands alone: no journal of its own beside it
    to.execute_batch("PRAGMA journal_mode = DELETE").map_err(failed)?;
    drop(to);
    std::fs::File::open(dst).and_then(|f| f.sync_all()).map_err(|e| Uncopied::Failed(e.to_string()))
}

/// Copies each of `dbs` into `staging`, then writes the manifest, so a
/// manifest is only ever of copies that are whole. One its owner holds
/// locked through every try is not copied (it is kept hot: the manifest,
/// and so the answer, names it not); any other failure fails the whole. The staging is made,
/// empty and the caller's, by `make_staging` (as root: `/data` is root's);
/// the caller is the user who owns the databases (opening one creates its
/// `-wal` and `-shm` as the opener's).
pub fn copy_all(dbs: &[PathBuf], staging: &Path) -> Result<Manifest, HeldError> {
    use std::os::unix::fs::MetadataExt;
    assert!(dbs.len() <= DATABASES_MAX, "the walk bounds the databases");
    let empty = std::fs::read_dir(staging).map_err(|e| HeldError::Staging(e.to_string()))?.next().is_none();
    if !empty {
        return Err(HeldError::Staging(format!("{} is not empty", staging.display())));
    }
    let mut copies = Vec::with_capacity(dbs.len());
    for (i, db) in dbs.iter().enumerate() {
        let file = format!("{i}.sqlite");
        let dst = staging.join(&file);
        let meta = std::fs::metadata(db).map_err(|e| HeldError::Copy { path: db.clone(), why: e.to_string() })?;
        match copy_one(db, &dst) {
            Ok(()) => {}
            Err(Uncopied::Locked) => {
                // nothing of it stays in the staging
                for suffix in ["", "-journal"] {
                    let _ = std::fs::remove_file(staging.join(format!("{file}{suffix}")));
                }
                continue;
            }
            Err(Uncopied::Failed(why)) => return Err(HeldError::Copy { path: db.clone(), why }),
        }
        let bytes = std::fs::metadata(&dst).map_err(|e| HeldError::Copy { path: db.clone(), why: e.to_string() })?.len();
        assert!(bytes > 0, "a copy holds at least its header");
        copies.push(Copied { file, path: db.display().to_string(), bytes, uid: meta.uid(), gid: meta.gid(), mode: meta.mode() & 0o7777 });
    }
    let manifest = Manifest { copies };
    let text = serde_json::to_vec(&manifest).map_err(|e| HeldError::Manifest(e.to_string()))?;
    let tmp = staging.join("manifest.json.tmp");
    let written = std::fs::write(&tmp, &text).and_then(|()| std::fs::File::open(&tmp)?.sync_all()).and_then(|()| std::fs::rename(&tmp, staging.join(MANIFEST)));
    written.map_err(|e| HeldError::Manifest(e.to_string()))?;
    Ok(manifest)
}

/// Makes the staging anew, empty, owned by `owner` (the user who copies).
pub fn make_staging(staging: &Path, owner: Option<(u32, u32)>) -> Result<(), HeldError> {
    clear_staging(staging)?;
    std::fs::create_dir_all(staging).map_err(|e| HeldError::Staging(e.to_string()))?;
    if let Some((uid, gid)) = owner {
        let path = std::ffi::CString::new(staging.as_os_str().as_encoded_bytes()).map_err(|e| HeldError::Staging(e.to_string()))?;
        // SAFETY: a valid NUL-terminated path of the directory just made.
        if unsafe { libc::chown(path.as_ptr(), uid, gid) } != 0 {
            return Err(HeldError::Staging(format!("chown: {}", std::io::Error::last_os_error())));
        }
    }
    Ok(())
}

/// Removes the staging, whatever it holds.
pub fn clear_staging(staging: &Path) -> Result<(), HeldError> {
    match std::fs::remove_dir_all(staging) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(HeldError::Staging(e.to_string())),
    }
}

/// The manifest in `staging`, when one is there and every copy it names is
/// whole (each a file of its size, of a database under `/data`).
pub fn read_manifest(data: &Path, staging: &Path) -> Result<Option<Manifest>, HeldError> {
    let text = match std::fs::read(staging.join(MANIFEST)) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(HeldError::Manifest(e.to_string())),
    };
    let manifest: Manifest = serde_json::from_slice(&text).map_err(|e| HeldError::Manifest(e.to_string()))?;
    if manifest.copies.len() > DATABASES_MAX {
        return Err(HeldError::Manifest(format!("{} copies", manifest.copies.len())));
    }
    for c in &manifest.copies {
        let path = Path::new(&c.path);
        let under_data = path.is_absolute() && path.starts_with(data) && !path.starts_with(staging) && path.components().all(|p| matches!(p, std::path::Component::RootDir | std::path::Component::Normal(_)));
        let file_ok = !c.file.contains('/') && c.file.ends_with(".sqlite");
        if !under_data || !named_db(path) || !file_ok {
            return Err(HeldError::Manifest(format!("{} is no copy of a database under {}", c.path, data.display())));
        }
        let bytes = std::fs::metadata(staging.join(&c.file)).map(|m| m.len()).map_err(|e| HeldError::Manifest(format!("{}: {e}", c.file)))?;
        if bytes != c.bytes {
            return Err(HeldError::Manifest(format!("{} is {bytes} bytes, not {}", c.file, c.bytes)));
        }
    }
    Ok(Some(manifest))
}

/// At a start, before Hermes: on a disk (docs/computers.md, "A disk"),
/// nothing goes back, as its live databases are as its disk kept them,
/// never older than a hold's copy (an export's save's, that save's alone),
/// and the copies go; otherwise `put_back`.
pub fn put_back_on(disk: bool, data: &Path, staging: &Path) -> Result<Vec<PathBuf>, HeldError> {
    if disk {
        clear_staging(staging)?;
        return Ok(vec![]);
    }
    put_back(data, staging)
}

/// At a start, before Hermes: puts back what the staging's manifest names,
/// each copy over its live path, the live file's `-wal`, `-shm` and
/// `-journal` removed (they are of the file the save left out, never of the
/// copy), its owner and mode as they were; then removes the staging. No
/// manifest (no copy, or one cut short) puts nothing back. Idempotent: a
/// second call finds no staging. Answers what it put back.
pub fn put_back(data: &Path, staging: &Path) -> Result<Vec<PathBuf>, HeldError> {
    let Some(manifest) = read_manifest(data, staging)? else {
        clear_staging(staging)?;
        return Ok(vec![]);
    };
    let mut put = Vec::with_capacity(manifest.copies.len());
    for c in &manifest.copies {
        let path = PathBuf::from(&c.path);
        for sidecar in SIDECARS {
            let mut side = path.clone().into_os_string();
            side.push(sidecar);
            match std::fs::remove_file(&side) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(HeldError::Copy { path: PathBuf::from(side), why: e.to_string() }),
            }
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| HeldError::Copy { path: path.clone(), why: e.to_string() })?;
        }
        std::fs::rename(staging.join(&c.file), &path).map_err(|e| HeldError::Copy { path: path.clone(), why: e.to_string() })?;
        let owned = std::ffi::CString::new(c.path.as_bytes()).map_err(|e| HeldError::Copy { path: path.clone(), why: e.to_string() })?;
        // SAFETY: a valid NUL-terminated path of a file this put in place.
        unsafe {
            libc::chown(owned.as_ptr(), c.uid, c.gid);
            libc::chmod(owned.as_ptr(), c.mode as libc::mode_t);
        }
        put.push(path);
    }
    clear_staging(staging)?;
    Ok(put)
}

/// What a move onto a disk puts where `put_back` would (docs/computers.md,
/// "A move onto a disk"): each copy the staging's manifest names, at its
/// live path under `data`, its live file's sidecars never moved (the save
/// left them out, as it did the live file); and the staging, which never
/// moves. Refused while a database a restore's check reads (`databases`,
/// as `check-restore` finds them) has no copy this hold: kept live, as its
/// owner held it locked, it could be torn, and a move has no check that
/// falls back past it (Codex on FIN-851); a later sleep's hold copies it.
pub fn move_puts(data: &Path, staging: &Path) -> Result<(Vec<fragment_bridge::moving::Put>, Vec<String>), HeldError> {
    let skip = staging.strip_prefix(data).ok().and_then(Path::to_str).map(str::to_string).into_iter().collect();
    let manifest = read_manifest(data, staging)?.unwrap_or(Manifest { copies: vec![] });
    for db in databases(data, &[staging, &data.join("work"), &data.join("simplex")])? {
        if !manifest.copies.iter().any(|c| Path::new(&c.path) == db) {
            return Err(HeldError::Copy { path: db, why: "kept live by this hold (no copy of it): a move waits for a hold that copies it".into() });
        }
    }
    let mut puts = Vec::with_capacity(manifest.copies.len());
    for c in &manifest.copies {
        let to = Path::new(&c.path).strip_prefix(data).ok().and_then(Path::to_str).ok_or_else(|| HeldError::Manifest(format!("{} is not under {}", c.path, data.display())))?.to_string();
        let replaces = SIDECARS.iter().map(|s| format!("{to}{s}")).collect();
        puts.push(fragment_bridge::moving::Put { from: staging.join(&c.file), to, replaces, uid: c.uid, gid: c.gid, mode: c.mode });
    }
    Ok((puts, skip))
}

/// `PRAGMA quick_check` on each of `dbs`: the first that fails, and why. A
/// database that will not open fails it too. The caller is the user who
/// owns them (opening one creates its `-wal` and `-shm` as the opener's).
pub fn quick_check(dbs: &[PathBuf]) -> Result<(), HeldError> {
    for db in dbs {
        let check = || -> Result<String, String> {
            let c = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(|e| e.to_string())?;
            c.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())
        };
        match check() {
            Ok(answer) if answer == "ok" => {}
            Ok(answer) => return Err(HeldError::Check { path: db.clone(), why: answer }),
            Err(why) => return Err(HeldError::Check { path: db.clone(), why }),
        }
    }
    Ok(())
}

/// Every file under `root` that is a SQLite database by its first bytes,
/// whatever its name (a browser's cookies are one): what the Docker rung
/// checks after a restore.
pub fn sqlite_files(root: &Path) -> Result<Vec<PathBuf>, HeldError> {
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    let mut seen = 0usize;
    // bounded by WALK_ENTRIES_MAX
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.filter_map(Result::ok) {
            seen += 1;
            if seen > WALK_ENTRIES_MAX {
                return Err(HeldError::TooMany { what: "entries", max: WALK_ENTRIES_MAX });
            }
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() && meta.len() >= 100 && is_sqlite(&path) {
                found.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

/// Whether the answer can name `db` exactly: its path under `data` as an
/// anchored gitignore pattern, of letters, digits and `._-/` only (no
/// character a pattern reads as more), within the platform's bound. One it
/// cannot name is not copied: the save keeps it hot, never leaves it out.
pub fn nameable(data: &Path, db: &Path) -> bool {
    let Ok(rel) = db.strip_prefix(data) else { return false };
    let Some(rel) = rel.to_str() else { return false };
    !rel.is_empty() && rel.len() + 1 + "-journal".len() <= LINE_MAX_BYTES && rel.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
}

/// The patterns an answer holds at most: the platform refuses one past
/// this and saves the guest whole (fragment_core::computer::LEFT_OUT_MAX).
pub const ANSWER_LINES_MAX: usize = 512;

/// What a save leaves out beside the databases it copied: caches a tool
/// fetches or rebuilds again (a package manager's downloads, a browser's
/// caches), so a save keeps the person's work and state, not gigabytes the
/// computer fetches again: a computer's saves grew past its disk
/// (2026-11-03). Only exact, known places: a cache directory of a home
/// (Hermes', the desktop's terminal's; each agent's, its terminal's `~` in
/// its work), and the caches inside a browser's own profile directory
/// (Chromium's or Chrome's under such a home, each agent's own browser
/// profile), at its top or one profile down, never deeper and never `**`:
/// a folder of a person's that happens to be called `Cache` is theirs, and
/// when in doubt a save keeps it (a cache missed costs disk; a folder
/// wrongly left out loses work). Anchored to `/data` (the platform applies
/// those under `/work/` to the work's own save), a trailing `/` a
/// directory, `*` one name, a space as `?` (the platform's patterns take
/// no space). Named, never all of `.cache`: some of it is state (a Hugging
/// Face token is `.cache/huggingface/token`).
pub const HOMES: [&str; 2] = ["/hermes/", "/work/*/home/"];
pub const HOME_CACHES: [&str; 13] = [
    ".cache/pip/",
    ".cache/uv/",
    ".cache/ms-playwright/",
    ".cache/puppeteer/",
    ".cache/node-gyp/",
    ".cache/huggingface/hub/",
    ".cache/torch/",
    ".cache/go-build/",
    ".cache/yarn/",
    ".cache/pnpm/",
    ".cache/typescript/",
    ".npm/_cacache/",
    ".npm/_npx/",
];
/// A browser's own profile directories (its user data directory): under
/// each home, Chromium's and Chrome's; each agent's own (`browser-profile`
/// in its work: boot/src/main.rs, `work_dirs`).
pub const BROWSERS: [&str; 5] = ["/hermes/.config/chromium/", "/hermes/.config/google-chrome/", "/work/*/browser-profile/", "/work/*/home/.config/chromium/", "/work/*/home/.config/google-chrome/"];
/// What in one is a cache: a profile's (`Default`, `Profile 1`: one name
/// down), or the whole directory's (`GPUPersistentCache` holds a SQLite
/// `cache.db` since Chromium 154).
pub const BROWSER_CACHES: [&str; 11] = ["*/Cache/", "*/Code?Cache/", "*/GPUCache/", "*/DawnGraphiteCache/", "*/DawnWebGPUCache/", "*/Service?Worker/CacheStorage/", "GrShaderCache/", "ShaderCache/", "GraphiteDawnCache/", "GPUPersistentCache/", "component_crx_cache/"];

/// Every cache pattern a save leaves out: each home's tools', then each
/// browser profile's.
pub fn caches() -> Vec<String> {
    let homes = HOMES.iter().flat_map(|h| HOME_CACHES.iter().map(move |c| format!("{h}{c}")));
    let browsers = BROWSERS.iter().flat_map(|b| BROWSER_CACHES.iter().map(move |c| format!("{b}{c}")));
    homes.chain(browsers).collect()
}

/// Throwaway browser profiles: each one browser's for its life alone,
/// of no use once it is gone, never a person's. A save leaves them out
/// whole, a hold copies nothing in them (four lines of the answer a
/// database: a teammate's computer's 33 leaked profiles and Hermes' 9 made
/// 104 of the 128 databases a hold copies at most, and from 2026-12-08
/// every hold failed), and each start removes those of the lives before
/// (desktop.rs, `remove_throwaway`), before anything can start a browser.
///
/// - Distro Chromium started headless with no profile named: its profile
///   in `chromium-headless/scoped_dir*` under the caller's config home,
///   its cache beside it under its cache home (each home `HOMES` names),
///   the profile removed only when Chromium exits cleanly, the cache
///   never. The image keeps both in `/tmp` (hermes.rs, `CHROMIUM_HOOK`);
///   these are what a Chromium killed before it did left.
/// - Hermes' own (`browser_exec`'s launcher), each in its home's
///   `cache/browser/chromium` (Hermes' default home, each profile's, and
///   each retired profile's, `main.rs`'s `profiles`), which Hermes keeps
///   for throwaway profiles alone (its `_ephemeral_root`) and whose reaper
///   removes only its own PID namespace's: every container is a namespace
///   of its own, so each life's stayed for good.
pub const THROWAWAY: [&str; 7] = [
    "/hermes/.config/chromium-headless/scoped_dir*/",
    "/hermes/.cache/chromium-headless/scoped_dir*/",
    "/work/*/home/.config/chromium-headless/scoped_dir*/",
    "/work/*/home/.cache/chromium-headless/scoped_dir*/",
    "/hermes/cache/browser/chromium/*/",
    "/hermes/profiles/*/cache/browser/chromium/*/",
    "/hermes-retired/*/cache/browser/chromium/*/",
];

/// What a save leaves out whole, so nothing in it is copied: the
/// throwaway browser profiles, then the caches.
pub fn left_out_whole() -> Vec<String> {
    THROWAWAY.iter().map(|t| t.to_string()).chain(caches()).collect()
}

/// `left_out_whole` as gitignore reads it, anchored at `root` (`/data`), as
/// the platform's save reads the answer.
fn whole_matcher(root: &Path) -> Result<ignore::gitignore::Gitignore, HeldError> {
    let mut g = ignore::gitignore::GitignoreBuilder::new(root);
    for p in left_out_whole() {
        g.add_line(None, &p).map_err(|e| HeldError::Walk { path: root.to_path_buf(), why: format!("{p}: {e}") })?;
    }
    g.build().map_err(|e| HeldError::Walk { path: root.to_path_buf(), why: e.to_string() })
}

/// Claude Code's installs under Hermes' home (docs/computers.md, "Claude
/// Code in our Hermes image"): each version a directory of its own, and
/// the one it runs named by its link.
pub const CLAUDE_VERSIONS: &str = "hermes/.local/share/claude/versions";
pub const CLAUDE_BIN: &str = "hermes/.local/bin/claude";

/// Claude Code's versions but the one it runs, which its self-update keeps
/// beside the new one (about 200 MB each): left out, as the next update
/// would remove them. None unless the link names a version that is there,
/// so the one it runs is never left out.
pub fn old_claude_versions(data: &Path) -> Vec<String> {
    let Ok(link) = std::fs::read_link(data.join(CLAUDE_BIN)) else { return vec![] };
    let Some(current) = link.file_name().and_then(|n| n.to_str()) else { return vec![] };
    let Ok(entries) = std::fs::read_dir(data.join(CLAUDE_VERSIONS)) else { return vec![] };
    let names: Vec<String> = entries.filter_map(|e| e.ok()?.file_name().into_string().ok()).collect();
    if !names.iter().any(|n| n == current) {
        return vec![];
    }
    let mut out: Vec<String> = names.into_iter().filter(|n| n != current && !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))).map(|n| format!("/{CLAUDE_VERSIONS}/{n}")).collect();
    out.sort();
    out
}

/// The whole answer to a hold: what was copied (`answer`), then what a
/// save leaves out beside it (`left_out_whole`: the throwaway browser
/// profiles, then the caches; then `old_claude_versions`), as many as fit
/// in `ANSWER_LINES_MAX`: the copies' lines always, which the restore
/// needs whole. One cut is saved hot, never copied nor checked.
pub fn answer_with_caches(data: &Path, copies: &[Copied]) -> String {
    let mut out = answer(data, copies);
    let lines = out.lines().count();
    assert!(lines <= ANSWER_LINES_MAX, "the copies' lines fit: {lines}");
    for p in left_out_whole().into_iter().chain(old_claude_versions(data)).take(ANSWER_LINES_MAX - lines) {
        out.push_str(&p);
        out.push('\n');
    }
    out
}

/// The answer to a hold: exactly what was copied, each database and its
/// journal files, one anchored pattern a line, relative to `data`. A
/// database Hermes makes after the copy is named by none, so the save
/// keeps it hot rather than leaving it out.
pub fn answer(data: &Path, copies: &[Copied]) -> String {
    let mut out = String::new();
    for c in copies {
        let path = Path::new(&c.path);
        assert!(nameable(data, path), "only a nameable database is copied: {}", c.path);
        let rel = path.strip_prefix(data).expect("under the data").display().to_string();
        for suffix in ["", "-wal", "-shm", "-journal"] {
            out.push_str(&format!("/{rel}{suffix}\n"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The patterns as the platform's save reads them (gitignore, relative to
    /// `/data`, a `?` a space): whether `path` (under `/data`, a file) is
    /// left out.
    fn left_out_by(patterns: &[String], path: &str) -> bool {
        let mut g = ignore::gitignore::GitignoreBuilder::new("/data");
        for p in patterns {
            g.add_line(None, p).expect("a gitignore line");
        }
        let g = g.build().expect("the matcher");
        g.matched_path_or_any_parents(Path::new("/data").join(path.trim_start_matches('/')), false).is_ignore()
    }

    /// Goal (Codex on #1010: a pattern under a whole home left out a
    /// person's project folder named `Cache`): the caches a save leaves out
    /// are only known caches in exact places, and the throwaway browser
    /// profiles only Chromium's and Hermes' own. When in doubt a save keeps it.
    /// Valid (each kind of cache, in each home and browser profile, goes)
    /// and invalid (a person's own `Cache` or `Code Cache` anywhere, an
    /// app's state under `.config`, a token in `.cache`, a browser's cookies
    /// and databases, the work's own folders stay), matched as gitignore does.
    #[test]
    fn a_save_leaves_out_known_caches_and_nothing_of_a_persons() {
        let patterns = left_out_whole();
        for gone in [
            // throwaway browser profiles (THROWAWAY), as a teammate's computer had them
            "hermes/.config/chromium-headless/scoped_dirAb3xYz/Default/declarative_performance_observer.db",
            "hermes/.config/chromium-headless/scoped_dirAb3xYz/GPUPersistentCache/GPUCache/H4SH/cache.db-wal",
            "hermes/.cache/chromium-headless/scoped_dirQ1w2E3/Cache/Cache_Data/index",
            "hermes/profiles/maple--k3x9/cache/browser/chromium/0a1b2c3d4e5f6a7b-41-90210-n0123456789ab/Default/heavy_ad_intervention_opt_out.db",
            "hermes/cache/browser/chromium/1b2c3d4e5f6a7b8c-7-123456-nba9876543210/Local State",
            "hermes-retired/maple--k3x9-1765000000000/cache/browser/chromium/0a1b2c3d4e5f6a7b-41-90210-n0123456789ab/Default/x.db",
            "work/juniper--k3x9/home/.config/chromium-headless/scoped_dirZz9/Default/x",
            "work/juniper--k3x9/home/.cache/chromium-headless/scoped_dirZz9/x",
            "work/juniper--k3x9/browser-profile/GPUPersistentCache/GPUCache/H/cache.db",
            "hermes/.cache/pip/http/a",
            "hermes/.cache/huggingface/hub/models--x/blob",
            "hermes/.npm/_cacache/content-v2/x",
            "hermes/.config/chromium/Default/Cache/Cache_Data/data_0",
            "hermes/.config/chromium/Profile 1/Code Cache/js/x",
            "hermes/.config/chromium/GrShaderCache/data_1",
            "hermes/.config/google-chrome/Default/Service Worker/CacheStorage/x",
            "work/juniper--k3x9/home/.cache/uv/archive/x",
            "work/juniper--k3x9/browser-profile/Default/Cache/Cache_Data/x",
            "work/juniper--k3x9/browser-profile/Default/GPUCache/x",
            "work/juniper--k3x9/browser-profile/component_crx_cache/x",
            "work/juniper--k3x9/home/.config/chromium/Default/Code Cache/wasm/x",
        ] {
            assert!(left_out_by(&patterns, gone), "a cache: {gone}");
        }
        for kept in [
            "hermes/projects/demo/Cache/report.csv",
            "hermes/projects/demo/Code Cache/notes.md",
            "hermes/Cache/x",
            "hermes/.config/someapp/Cache/state.json",
            "hermes/.config/someapp/Default/Cache/state.json",
            "hermes/.config/chromium/Default/Cookies",
            "hermes/.config/chromium/Default/Service Worker/Database/x",
            "hermes/.config/chromium/Default/Extensions/x/Cache/y",
            "hermes/.cache/huggingface/token",
            "hermes/state.db",
            "work/juniper--k3x9/project/Cache/mine.txt",
            "work/juniper--k3x9/project/Code Cache/mine.txt",
            "work/juniper--k3x9/project/node_modules/pkg/index.js",
            "work/juniper--k3x9/home/.config/someapp/Cache/state.json",
            "work/juniper--k3x9/home/projects/Cache/x",
            "work/juniper--k3x9/browser-profile/Default/Cookies",
            "work/juniper--k3x9/tmp/scratch.bin",
            // a browser profile a person names, and Hermes' records beside its throwaway profiles
            "hermes/.config/chromium-headless/Default/Cookies",
            "hermes/.config/chromium-headless/mine/Default/Cookies",
            "hermes/projects/scoped_dir1/notes.db",
            "hermes/profiles/maple--k3x9/cache/browser/chromium-records/x.json",
            "hermes-retired/maple--k3x9-1765000000000/state.db",
            "hermes-retired/maple--k3x9-1765000000000/cache/browser/chromium-records/x.json",
            "hermes/profiles/maple--k3x9/bot-desktop/browser-profile/Default/Cookies",
            "work/juniper--k3x9/project/.config/chromium-headless/scoped_dir1/x",
        ] {
            assert!(!left_out_by(&patterns, kept), "a person's, or state, kept: {kept}");
        }
    }

    /// Goal (2026-11-03: saves grew past a computer's disk): a hold's answer
    /// names its copies, then the caches a save leaves out, then Claude
    /// Code's versions but the one it runs; never the one it runs, nor any
    /// when its link names none that is there; within the platform's
    /// patterns (letters it takes, at most 256 bytes, at most
    /// `ANSWER_LINES_MAX` lines, the copies' always whole).
    #[test]
    fn an_answer_leaves_out_caches_and_old_claude_versions() {
        let root = dir("caches");
        let versions = root.join(CLAUDE_VERSIONS);
        for v in ["2.0.30", "2.0.31", "2.0.29"] {
            std::fs::create_dir_all(versions.join(v)).unwrap();
        }
        std::fs::create_dir_all(root.join(CLAUDE_BIN).parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(versions.join("2.0.31"), root.join(CLAUDE_BIN)).unwrap();
        assert_eq!(old_claude_versions(&root), [format!("/{CLAUDE_VERSIONS}/2.0.29"), format!("/{CLAUDE_VERSIONS}/2.0.30")]);
        let copy = |p: String| Copied { file: "0.sqlite".into(), path: p, bytes: 1, uid: 0, gid: 0, mode: 0o600 };
        let copies = [copy(root.join("hermes/state.db").display().to_string())];
        let said = answer_with_caches(&root, &copies);
        let lines: Vec<&str> = said.lines().collect();
        assert_eq!(lines[..4], ["/hermes/state.db", "/hermes/state.db-wal", "/hermes/state.db-shm", "/hermes/state.db-journal"]);
        let caches = caches();
        assert_eq!(caches.len(), HOMES.len() * HOME_CACHES.len() + BROWSERS.len() * BROWSER_CACHES.len());
        let whole = left_out_whole();
        assert!(whole.iter().all(|c| !c.contains("**")), "no pattern reaches any depth");
        assert_eq!(whole[..THROWAWAY.len()], THROWAWAY, "the throwaway profiles first, then the caches");
        assert_eq!(lines[4..4 + whole.len()], whole);
        assert_eq!(lines[4 + whole.len()..], [format!("/{CLAUDE_VERSIONS}/2.0.29"), format!("/{CLAUDE_VERSIONS}/2.0.30")]);
        assert!(!said.contains("2.0.31"), "never the version it runs");
        for l in &lines {
            assert!(l.len() <= 256 && l.starts_with('/') && l.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-/*?[]".contains(&b)), "a pattern the platform takes: {l}");
        }
        // a link to a version that is not there: none left out
        std::fs::remove_file(root.join(CLAUDE_BIN)).unwrap();
        std::os::unix::fs::symlink(versions.join("9.9.9"), root.join(CLAUDE_BIN)).unwrap();
        assert!(old_claude_versions(&root).is_empty());
        // no install at all: none
        assert!(old_claude_versions(&dir("no-claude")).is_empty());
        // the copies' lines fill the answer: no cache line past the bound
        let many: Vec<Copied> = (0..ANSWER_LINES_MAX / 4).map(|i| copy(root.join(format!("hermes/p{i}/state.db")).display().to_string())).collect();
        let full = answer_with_caches(&root, &many);
        assert_eq!(full.lines().count(), ANSWER_LINES_MAX);
        assert!(!full.contains(".cache"), "the copies first, whole");
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("held-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn db(path: &Path, rows: u32) {
        let c = rusqlite::Connection::open(path).unwrap();
        c.execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE IF NOT EXISTS t (n INTEGER, s TEXT);").unwrap();
        for n in 0..rows {
            c.execute("INSERT INTO t VALUES (?1, ?2)", rusqlite::params![n, "x".repeat(200)]).unwrap();
        }
    }

    fn count(path: &Path) -> u32 {
        rusqlite::Connection::open(path).unwrap().query_row("SELECT count(*) FROM t", [], |r| r.get(0)).unwrap()
    }

    /// Valid: every SQLite database named `*.db` under the root is found
    /// but those it skips; a directory so named is walked (a database in it
    /// found), a link so named is not followed, and neither is an error.
    #[test]
    fn the_walk_finds_every_database_and_only_databases() {
        let root = dir("walk");
        std::fs::create_dir_all(root.join("hermes/profiles/a")).unwrap();
        std::fs::create_dir_all(root.join("work")).unwrap();
        db(&root.join("hermes/state.db"), 1);
        db(&root.join("hermes/profiles/a/state.db"), 1);
        db(&root.join("work/app.db"), 1);
        std::fs::write(root.join("hermes/notes.txt"), "x").unwrap();
        let found = databases(&root, &[&root.join("work")]).unwrap();
        assert_eq!(found, vec![root.join("hermes/profiles/a/state.db"), root.join("hermes/state.db")]);
        std::fs::create_dir_all(root.join("hermes/odd.db")).unwrap();
        db(&root.join("hermes/odd.db/inner.db"), 1);
        std::os::unix::fs::symlink(root.join("hermes/state.db"), root.join("hermes/link.db")).unwrap();
        let found = databases(&root, &[&root.join("work")]).unwrap();
        assert_eq!(found, vec![root.join("hermes/odd.db/inner.db"), root.join("hermes/profiles/a/state.db"), root.join("hermes/state.db")]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Goal (a teammate's computer, 2026-12-08: every hold failed, "more than
    /// 128 databases", each save then unheld): throwaway browser profiles
    /// and browser caches never fail a hold, nor are copied or checked; a
    /// database a person keeps beside them is. Method: /data as that
    /// computer had it (headless Chromium's leaked `scoped_dir*` profiles,
    /// three databases each, Hermes' own throwaway profiles of past lives,
    /// a retired agent's, a saved browser profile's `GPUPersistentCache`),
    /// past the bound
    /// with them, well within it without.
    #[test]
    fn throwaway_browser_profiles_and_caches_are_never_copied() {
        let root = dir("throwaway");
        let headless = root.join("hermes/.config/chromium-headless");
        for i in 0..40 {
            let profile = headless.join(format!("scoped_dir{i:06}"));
            for db_at in ["Default/declarative_performance_observer.db", "Default/heavy_ad_intervention_opt_out.db", "GPUPersistentCache/GPUCache/H4SH/cache.db"] {
                std::fs::create_dir_all(profile.join(db_at).parent().unwrap()).unwrap();
                db(&profile.join(db_at), 0);
            }
        }
        for i in 0..9 {
            let profile = root.join(format!("hermes/profiles/maple--k3x9/cache/browser/chromium/0a1b2c3d4e5f6a7{i}-41-90210-n0123456789ab"));
            std::fs::create_dir_all(profile.join("Default")).unwrap();
            db(&profile.join("Default/heavy_ad_intervention_opt_out.db"), 0);
        }
        // a retired agent's profile, its throwaway one of its last life with it
        let retired = root.join("hermes-retired/maple--k3x9-1765000000000/cache/browser/chromium/0a1b2c3d4e5f6a7b-41-90210-n0123456789ab/Default");
        std::fs::create_dir_all(&retired).unwrap();
        db(&retired.join("heavy_ad_intervention_opt_out.db"), 0);
        let cache = root.join("hermes/.cache/chromium-headless/scoped_dirQ1w2E3/Default");
        std::fs::create_dir_all(&cache).unwrap();
        db(&cache.join("x.db"), 0);
        let saved = root.join("hermes/.config/chromium");
        std::fs::create_dir_all(saved.join("Default")).unwrap();
        std::fs::create_dir_all(saved.join("GPUPersistentCache/GPUCache/H4SH")).unwrap();
        db(&saved.join("GPUPersistentCache/GPUCache/H4SH/cache.db"), 0);
        // what a person keeps, beside them
        let kept = [
            root.join("hermes/state.db"),
            root.join("hermes/profiles/maple--k3x9/state.db"),
            root.join("hermes-retired/maple--k3x9-1765000000000/state.db"),
            root.join("hermes/.config/chromium/Default/declarative_performance_observer.db"),
            root.join("hermes/.config/chromium-headless/mine/notes.db"),
            root.join("hermes/projects/scoped_dir1/notes.db"),
        ];
        for k in &kept {
            std::fs::create_dir_all(k.parent().unwrap()).unwrap();
            db(k, 1);
        }
        let mut want = kept.to_vec();
        want.sort();
        assert_eq!(databases(&root, &[]).unwrap(), want, "only what a person keeps");
        // the walk stays within the bound: the throwaway ones alone are past it
        let all = sqlite_files(&root).unwrap().into_iter().filter(|p| named_db(p)).count();
        assert!(all > DATABASES_MAX, "{all} databases in all");
        // and the answer leaves each throwaway profile out, as the save reads it
        let staging = root.join("held-copies");
        make_staging(&staging, None).unwrap();
        let manifest = copy_all(&want, &staging).unwrap();
        assert_eq!(manifest.copies.len(), kept.len());
        let said: Vec<String> = answer_with_caches(&root, &manifest.copies).lines().map(str::to_string).collect();
        for gone in ["hermes/.config/chromium-headless/scoped_dir000007/Default/heavy_ad_intervention_opt_out.db", "hermes/profiles/maple--k3x9/cache/browser/chromium/0a1b2c3d4e5f6a73-41-90210-n0123456789ab/Default/x", "hermes/.config/chromium/GPUPersistentCache/GPUCache/H4SH/cache.db", "hermes-retired/maple--k3x9-1765000000000/cache/browser/chromium/0a1b2c3d4e5f6a7b-41-90210-n0123456789ab/Default/heavy_ad_intervention_opt_out.db"] {
            assert!(left_out_by(&said, gone), "{gone}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Goal (FIN-851): a move onto a disk puts each held copy where a
    /// restore's check puts it back: the disk's database is the copy (the
    /// rows it had, not the live file's since), the staging never moved;
    /// the move's own check reads it all back, and the database passes
    /// its check there.
    #[test]
    fn a_move_puts_the_held_copies_where_a_restore_would() {
        use std::time::{Duration, Instant};
        let root = dir("move");
        let (data, disk) = (root.join("data"), root.join("disk"));
        let staging = data.join("held-copies");
        std::fs::create_dir_all(data.join("hermes")).unwrap();
        std::fs::create_dir_all(&disk).unwrap();
        db(&data.join("hermes/state.db"), 5);
        make_staging(&staging, None).unwrap();
        let manifest = copy_all(&[data.join("hermes/state.db")], &staging).unwrap();
        // the live database moves on after its hold's copy
        db(&data.join("hermes/state.db"), 3);
        let (puts, skip) = move_puts(&data, &staging).unwrap();
        assert_eq!((puts.len(), skip.as_slice()), (1, ["held-copies".to_string()].as_slice()));
        let out = fragment_bridge::moving::left_out(&data, &answer(&data, &manifest.copies)).unwrap();
        let far = Instant::now() + Duration::from_secs(60);
        let mut listed = vec![];
        let (copied, put) = fragment_bridge::moving::copy_tree(&data, &disk, &out, &skip, &puts, &mut listed, far).unwrap();
        assert_eq!(copied.puts, 1);
        assert!(!disk.join("held-copies").exists(), "the staging never moves");
        fragment_bridge::moving::check_tree(&disk, &mut &listed[..], &put, far).unwrap();
        assert_eq!(count(&disk.join("hermes/state.db")), 5, "the hold's copy, not the live file");
        quick_check(&[disk.join("hermes/state.db")]).unwrap();
        // a database its hold did not copy (kept live, its copy locked, or
        // made after it): no move until a hold copies it
        let e = move_puts(&data, &data.join("no-staging")).unwrap_err().to_string();
        assert!(e.contains("state.db") && e.contains("kept live"), "{e}");
        db(&data.join("hermes/later.db"), 1);
        assert!(move_puts(&data, &staging).unwrap_err().to_string().contains("later.db"));
        // none to copy, none put
        let empty = dir("move-empty");
        assert_eq!(move_puts(&empty, &empty.join("held-copies")).unwrap().0, vec![]);
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&empty);
    }

    /// Valid: a SimpleX core's databases are passed over as the hold's copy
    /// looks for databases (main.rs skips `SIMPLEX`): the bridge answers a
    /// hold only once its cores have stopped, so the save takes them whole.
    #[test]
    fn a_simplex_cores_databases_are_not_copied() {
        let root = dir("simplex");
        std::fs::create_dir_all(root.join("hermes")).unwrap();
        std::fs::create_dir_all(root.join("simplex/juniper--k3x9")).unwrap();
        db(&root.join("hermes/state.db"), 1);
        db(&root.join("simplex/juniper--k3x9/sx_chat.db"), 1);
        db(&root.join("simplex/juniper--k3x9/sx_agent.db"), 1);
        assert_eq!(databases(&root, &[&root.join("simplex")]).unwrap(), vec![root.join("hermes/state.db")]);
        assert_eq!(databases(&root, &[]).unwrap().len(), 3, "found but for the skip");
        assert!(SIMPLEX.starts_with(DATA) && SIMPLEX != STAGING);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Valid: a copy taken while another connection writes is whole and of
    /// one moment; put back over a live database (its WAL with it gone), it
    /// opens with every row the copy had and passes its check; a second put
    /// back finds nothing. Invalid: a manifest cut short puts nothing back.
    #[test]
    fn a_copy_taken_while_written_is_whole_and_put_back_before_a_start() {
        let root = dir("copy");
        let live = root.join("hermes/state.db");
        std::fs::create_dir_all(live.parent().unwrap()).unwrap();
        db(&live, 50);
        let writer = rusqlite::Connection::open(&live).unwrap();
        writer.execute_batch("BEGIN; INSERT INTO t VALUES (999, 'uncommitted');").unwrap();
        let staging = root.join("held-copies");
        make_staging(&staging, None).unwrap();
        let manifest = copy_all(std::slice::from_ref(&live), &staging).unwrap();
        writer.execute_batch("ROLLBACK;").unwrap();
        drop(writer);
        assert_eq!(manifest.copies.len(), 1);
        let copy = staging.join(&manifest.copies[0].file);
        assert_eq!(count(&copy), 50, "the copy has what was committed, not what was in flight");
        assert!(!Path::new(&format!("{}-wal", copy.display())).exists(), "the copy stands alone");
        // the live database moves on, a WAL of its own beside it, as the save leaves it out
        db(&live, 10);
        assert_eq!(count(&live), 60);
        let live_conn = rusqlite::Connection::open(&live).unwrap();
        live_conn.execute_batch("PRAGMA wal_autocheckpoint = 0; INSERT INTO t VALUES (7, 'only in the wal');").unwrap();
        assert!(Path::new(&format!("{}-wal", live.display())).exists());
        drop(live_conn);
        // a copy of a path outside the data root is refused, and puts nothing back
        assert!(matches!(read_manifest(&root.join("elsewhere"), &staging), Err(HeldError::Manifest(_))));
        // put back: the copy over the live file, the live WAL gone, as of the copy
        let put = put_back(&root, &staging).unwrap();
        assert_eq!(put, vec![live.clone()]);
        assert!(!staging.exists(), "the staging goes");
        assert!(!Path::new(&format!("{}-wal", live.display())).exists(), "the live file's WAL went with it");
        quick_check(std::slice::from_ref(&live)).unwrap();
        assert_eq!(count(&live), 50, "as of the copy");
        // again: nothing to put back
        assert_eq!(put_back(&root, &staging).unwrap(), Vec::<PathBuf>::new());
        // a manifest cut short (a copy missing) refuses; no manifest puts nothing back
        make_staging(&staging, None).unwrap();
        assert!(copy_all(std::slice::from_ref(&live), &staging).is_ok());
        assert!(matches!(copy_all(std::slice::from_ref(&live), &staging), Err(HeldError::Staging(_))), "a staging that is not empty is refused");
        make_staging(&staging, None).unwrap();
        let manifest = copy_all(std::slice::from_ref(&live), &staging).unwrap();
        std::fs::remove_file(staging.join(&manifest.copies[0].file)).unwrap();
        assert!(matches!(put_back(&root, &staging), Err(HeldError::Manifest(_))));
        std::fs::remove_file(staging.join(MANIFEST)).unwrap();
        assert_eq!(put_back(&root, &staging).unwrap(), Vec::<PathBuf>::new());
        assert!(!staging.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Goal: on a disk, a hold's copies (its export's save's) never go back
    /// over the live databases, which its disk kept as they were, newer than
    /// any copy; they go. Method: a copy taken, the live database moving on
    /// (its WAL beside it), then a start on a disk and one not.
    #[test]
    fn on_a_disk_the_live_databases_stay_and_a_holds_copies_go() {
        let root = dir("on-disk");
        let live = root.join("hermes/state.db");
        std::fs::create_dir_all(live.parent().unwrap()).unwrap();
        db(&live, 50);
        let staging = root.join("held-copies");
        make_staging(&staging, None).unwrap();
        copy_all(std::slice::from_ref(&live), &staging).unwrap();
        // shipped since the hold: rows its copy never had
        db(&live, 10);
        let conn = rusqlite::Connection::open(&live).unwrap();
        conn.execute_batch("INSERT INTO t VALUES (7, 'after the hold');").unwrap();
        drop(conn);
        let before = count(&live);
        assert_eq!(before, 61);
        assert_eq!(put_back_on(true, &root, &staging).unwrap(), Vec::<PathBuf>::new(), "nothing put back on a disk");
        assert_eq!(count(&live), before, "the live database as its disk kept it, never the hold's 50");
        assert!(!staging.exists(), "the copies go");
        // not on a disk: as before, the copy goes back
        make_staging(&staging, None).unwrap();
        copy_all(std::slice::from_ref(&live), &staging).unwrap();
        db(&live, 5);
        assert_eq!(put_back_on(false, &root, &staging).unwrap(), vec![live.clone()]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Mesa's shader cache: its own format (`MESA_DB`, a version and a
    /// UUID, 20 bytes before any entry), in a file named `mesa_cache.db`,
    /// which the agent's desktop keeps under its profile once it has drawn
    /// (seen on the e2e preview, 2026-10-06: every hold after it unanswered).
    fn mesa_cache(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut bytes = b"MESA_DB\0".to_vec();
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&0x5eed_u64.to_le_bytes());
        std::fs::write(path, bytes).unwrap();
    }

    /// Valid: a file named `*.db` that is no SQLite database (Mesa's shader
    /// cache, an empty file) is not one to copy, so the hold is answered:
    /// the walk finds only the databases, each copies whole, and the check
    /// a restore runs passes; the save keeps the others as they are. Before
    /// (the hosted hold, 2026-10-06) the walk named Mesa's cache, its copy
    /// failed, and so every hold was refused and every restore unusable.
    #[test]
    fn a_db_that_is_no_sqlite_database_is_kept_as_it_is_and_the_hold_answered() {
        let root = dir("mesa");
        let live = root.join("hermes/state.db");
        std::fs::create_dir_all(live.parent().unwrap()).unwrap();
        db(&live, 3);
        let desktop = root.join("hermes/profiles/a/bot-desktop/xdg/.cache/mesa_shader_cache_db");
        mesa_cache(&desktop.join("part0/mesa_cache.db"));
        mesa_cache(&desktop.join("part1/mesa_cache.db"));
        std::fs::write(root.join("hermes/empty.db"), b"").unwrap();
        let found = databases(&root, &[]).unwrap();
        assert_eq!(found, vec![live.clone()], "only the SQLite database");
        let staging = root.join("held-copies");
        make_staging(&staging, None).unwrap();
        let manifest = copy_all(&found, &staging).unwrap();
        assert_eq!(answer(&root, &manifest.copies), "/hermes/state.db\n/hermes/state.db-wal\n/hermes/state.db-shm\n/hermes/state.db-journal\n");
        quick_check(&found).unwrap();
        // what naming it did: its copy fails, so the hold went unanswered,
        // and its check fails, so a restore of it was unusable
        make_staging(&staging, None).unwrap();
        let mesa = desktop.join("part0/mesa_cache.db");
        let copied = copy_all(std::slice::from_ref(&mesa), &staging);
        assert!(matches!(&copied, Err(HeldError::Copy { why, .. }) if why.contains("not a database")), "{copied:?}");
        assert!(matches!(quick_check(std::slice::from_ref(&mesa)), Err(HeldError::Check { .. })));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Valid: a database its owner holds in SQLite's exclusive locking mode
    /// (as a running Chromium keeps its own, the second thing seen on the e2e
    /// preview, 2026-10-06: `declarative_performance_observer.db`, still
    /// busy) is kept hot, and the rest is copied and answered: before, its
    /// copy failed the whole, so the hold went unanswered while Chromium ran.
    #[test]
    fn a_database_its_owner_holds_locked_is_kept_hot_and_the_rest_copied() {
        let root = dir("locked");
        let live = root.join("hermes/state.db");
        let chromium = root.join("hermes/.config/chromium/Default/declarative_performance_observer.db");
        std::fs::create_dir_all(live.parent().unwrap()).unwrap();
        std::fs::create_dir_all(chromium.parent().unwrap()).unwrap();
        db(&live, 3);
        let owner = rusqlite::Connection::open(&chromium).unwrap();
        owner.execute_batch("PRAGMA locking_mode = EXCLUSIVE; PRAGMA journal_mode = TRUNCATE; CREATE TABLE t (n INTEGER); INSERT INTO t VALUES (1);").unwrap();
        let found = databases(&root, &[]).unwrap();
        assert_eq!(found, vec![chromium.clone(), live.clone()]);
        let staging = root.join("held-copies");
        make_staging(&staging, None).unwrap();
        let manifest = copy_all(&found, &staging).unwrap();
        assert_eq!(manifest.copies.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(), vec![live.display().to_string()], "only what could be copied");
        assert_eq!(answer(&root, &manifest.copies), "/hermes/state.db\n/hermes/state.db-wal\n/hermes/state.db-shm\n/hermes/state.db-journal\n");
        let staged: Vec<String> = std::fs::read_dir(&staging).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        assert_eq!(staged, vec![manifest.copies[0].file.clone(), MANIFEST.to_string()], "nothing of the locked one is staged");
        // put back at a start, the copy goes over its live path and the hot one is as it was
        drop(owner);
        assert_eq!(put_back(&root, &staging).unwrap(), vec![live.clone()]);
        quick_check(&[chromium, live]).unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Invalid: a check of a database torn as a hot copy can tear it (its
    /// pages from two moments) fails, as does one that is not a database.
    #[test]
    fn a_torn_database_fails_its_check() {
        let root = dir("torn");
        let live = root.join("state.db");
        db(&live, 400);
        let c = rusqlite::Connection::open(&live).unwrap();
        c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
        drop(c);
        let mut bytes = std::fs::read(&live).unwrap();
        // a page of the table's b-tree overwritten, as a copy read across a write would leave it
        let page = 4096 * 3;
        assert!(bytes.len() > page + 4096, "{} bytes", bytes.len());
        for b in &mut bytes[page..page + 4096] {
            *b = 0xA5;
        }
        let torn = root.join("torn.db");
        std::fs::write(&torn, &bytes).unwrap();
        assert!(matches!(quick_check(std::slice::from_ref(&torn)), Err(HeldError::Check { .. })));
        std::fs::write(root.join("not.db"), b"no database at all, only words, more than a hundred bytes of them, so it is read as a file").unwrap();
        assert!(quick_check(&[root.join("not.db")]).is_err());
        assert_eq!(sqlite_files(&root).unwrap(), vec![live, torn], "found by their first bytes");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The answer names exactly what was copied, anchored under the data
    /// root; a database it cannot name is never copied.
    #[test]
    fn the_answer_names_exactly_what_was_copied() {
        let data = Path::new("/data");
        let copy = |p: &str| Copied { file: "0.sqlite".into(), path: p.into(), bytes: 4096, uid: 0, gid: 0, mode: 0o600 };
        assert_eq!(
            answer(data, &[copy("/data/hermes/state.db"), copy("/data/hermes/profiles/juniper--k3x9/state.db")]),
            "/hermes/state.db\n/hermes/state.db-wal\n/hermes/state.db-shm\n/hermes/state.db-journal\n/hermes/profiles/juniper--k3x9/state.db\n/hermes/profiles/juniper--k3x9/state.db-wal\n/hermes/profiles/juniper--k3x9/state.db-shm\n/hermes/profiles/juniper--k3x9/state.db-journal\n"
        );
        for bad in ["/data/a b.db", "/data/a*.db", "/data/[x].db", "/elsewhere/a.db", "/data/é.db"] {
            assert!(!nameable(data, Path::new(bad)), "{bad}");
        }
        assert!(!nameable(data, &data.join("x".repeat(LINE_MAX_BYTES))));
        assert!(nameable(data, Path::new("/data/hermes/kanban.db")));
    }
}
