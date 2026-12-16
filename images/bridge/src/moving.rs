//! A computer's move onto a disk (docs/computers.md, "A move onto a
//! disk"): at a sleep of a computer with saves, after its save and under
//! its hold, `/data` is copied onto a new disk beside it and read back from
//! the disk's storage before the platform switches it. Two steps, each one
//! run of the image's `computer-move` by the platform:
//!
//! - `copy`: a second FPAC daemon mounts the new disk at `DEST`, with its
//!   own state and cache. `/data` is copied onto it, but what the hold's
//!   answer named as left out of the save (gitignore patterns, as the save
//!   reads them). Each file is hashed as it is read: the manifest holds the
//!   copier's SHA-256s, so the check compares with what was read, never
//!   with a second read of `/data`. An image's held copies (`Put`: Hermes'
//!   databases, copied whole under the hold) go where a restore's check
//!   would put them back. The daemon's SIGTERM then ships everything and
//!   posts a clean head.
//! - `check`: a read-only FPAC mount of that head (FPAC v0.1.2 on, its own
//!   state and cache, so every byte comes from storage), read back against
//!   the manifest: every entry, its kind, size, mode, owner, times and
//!   SHA-256 (a link: its target). Anything else fails the move.
//!
//! Nothing here writes to `/data`. Each step prints one JSON line, which
//! the platform logs, and exits 0 only when it did all it says, or when
//! it waits for a later sleep for a reason that passes (`waits`: an entry
//! gone as the copy walked, which a rename makes too; an image's own; too
//! little room on its container's disk, which says so: `room`).

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// The daemon, as the images put it (`disk::FPAC`).
use crate::disk::FPAC;

/// Where a move runs: the image's paths, or a test's.
#[derive(Debug, Clone)]
pub struct Places {
    /// What moves.
    pub data: PathBuf,
    /// The hold's answer: what the save left out.
    pub held: PathBuf,
    /// The new disk, mounted for the copy.
    pub dest: PathBuf,
    /// The same disk, mounted read-only for the check.
    pub check: PathBuf,
    /// Each daemon's state and log, and the manifest, on `/run`.
    pub root: PathBuf,
    /// Each daemon's cache, on the container's disk.
    pub caches: PathBuf,
}

impl Places {
    pub fn image() -> Places {
        Places {
            data: PathBuf::from("/data"),
            held: PathBuf::from("/run/computer/held"),
            dest: PathBuf::from("/run/fpac-move/disk"),
            check: PathBuf::from("/run/fpac-move/check"),
            root: PathBuf::from("/run/fpac-move"),
            caches: PathBuf::from("/var/lib/fpac-move"),
        }
    }

    fn manifest(&self) -> PathBuf {
        self.root.join("manifest.jsonl")
    }

    fn puts(&self) -> PathBuf {
        self.root.join("puts.json")
    }
}

/// Entries one move copies at most: past it, the move fails and the
/// computer stays on its saves.
pub const ENTRIES_MAX: u64 = 2_000_000;
/// What one read or write of a file moves at most.
const CHUNK_BYTES: usize = 1 << 20;
/// A mount is waited for this long at most (`disk::MOUNT_MS_MAX`).
const MOUNT_MS_MAX: u64 = 100_000;
/// The unshipped budget the move's daemons are run with (`fpac mount
/// --unshipped-max`, FPAC v0.1.4 on): FPAC's least, one cut
/// (`UNSHIPPED_BYTES_MIN`). A copy streams, so it needs no room for a
/// burst: past one cut unshipped, its writes wait for shipping. With
/// FPAC's own 4 GiB, a container whose restored `/data` was past about 10
/// GB never had the room for a move's disk, and so never moved
/// (FIN-1204). A read-only mount writes nothing, and asks no more.
const UNSHIPPED_BYTES: u64 = 256 << 20;
/// What FPAC keeps free on its cache's disk for everything else on it.
const FPAC_HEADROOM_BYTES: u64 = 2 << 30;
/// A move's daemon's cache, given (`--cache-max`) so FPAC's own floor of
/// three budgets free is not asked: at most `CACHE_MAX_BYTES`, at least
/// `CACHE_MIN_BYTES`, with `ROOM_SLACK_BYTES` more left free.
const CACHE_MAX_BYTES: u64 = 2 << 30;
const CACHE_MIN_BYTES: u64 = 256 << 20;
const ROOM_SLACK_BYTES: u64 = 512 << 20;
/// What a copy needs free on its container's disk: past it, it waits.
pub const COPY_ROOM_BYTES: u64 = UNSHIPPED_BYTES + FPAC_HEADROOM_BYTES + ROOM_SLACK_BYTES + CACHE_MIN_BYTES;
/// Where the platform tells a computer's owner its disk is filling: at
/// most `ROOM_TOLD_MAX` of room, what is free less the restore's floor
/// (`fragment_core::computer::{ROOM_TOLD_MAX, RESTORE_FLOOR_MAX}`, which
/// this workspace cannot name). A copy that waits for room is told at
/// once (the platform reads its disk then): it needs less than that.
const TOLD_FREE_BYTES: u64 = 3_000_000_000 + (1 << 28);
const _: () = assert!(COPY_ROOM_BYTES < TOLD_FREE_BYTES, "a copy that waits for room leaves its owner told their disk is filling");
/// The new disk's root holds this from its format; never moved or checked.
const LOST_FOUND: &str = "lost+found";
/// What a hold's answer is (the cell's `fragment_core::computer::left_out`).
const ANSWER_MAX_BYTES: usize = 64 * 1024;
const PATTERNS_MAX: usize = 512;
const PATTERN_MAX_BYTES: usize = 256;

/// One entry the copy made, as the check must find it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Its path under the root, `/` between names; `""` the root.
    pub p: String,
    /// `d` a folder, `f` a file, `l` a link.
    pub k: char,
    /// Its mode's permission bits, its owner and group.
    pub m: u32,
    pub u: u32,
    pub g: u32,
    /// A file's bytes and their SHA-256.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub s: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h: Option<String>,
    /// A link's target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t: Option<String>,
    /// A file's or a folder's modification time (s, ns).
    #[serde(default)]
    pub ts: i64,
    #[serde(default)]
    pub tn: i64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// A file an image put in place of what the save left out (Hermes' held
/// copy of a database): copied from `from` to `to` (under the root) with
/// its owner and mode, and `replaces` (the live file and its sidecars)
/// never copied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Put {
    pub from: PathBuf,
    pub to: String,
    pub replaces: Vec<String>,
    pub uid: u32,
    pub gid: u32,
    pub mode: u32,
}

/// What a copy did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Copied {
    pub entries: u64,
    pub files: u64,
    pub bytes: u64,
    pub links: u64,
    /// Sockets, pipes and devices: never moved.
    pub specials: u64,
    /// Entries gone as the copy walked (a tool's, under the hold).
    pub gone: u64,
    pub puts: u64,
}

/// What the hold's answer leaves out of the save, read as the save reads
/// it (the cell's `save`, `fragment_core::computer::{SAVED_DIRS,
/// work_left_out}`): `/data` but its work is one record, which leaves out
/// every pattern (gitignore, anchored at `/data`); its work is another,
/// which leaves out only the patterns under `/work/` (that prefix cut),
/// never one at its top that could reach all of it (`**`), nor the work
/// itself (Codex on FIN-851: `/work/` in an answer leaves no work out).
pub struct LeftOut {
    home: ignore::gitignore::Gitignore,
    work: ignore::gitignore::Gitignore,
    work_root: PathBuf,
}

impl LeftOut {
    /// Whether the save leaves `path` (under `/data`, a folder when `dir`) out.
    pub fn leaves_out(&self, path: &Path, dir: bool) -> bool {
        if path == self.work_root {
            return false;
        }
        let rules = if path.starts_with(&self.work_root) { &self.work } else { &self.home };
        rules.matched(path, dir).is_ignore()
    }

    pub fn is_empty(&self) -> bool {
        self.home.is_empty()
    }
}

/// The hold's `answer` read (`LeftOut`); one the platform would refuse fails
/// the move (the save then kept everything, which no copy matches).
pub fn left_out(data: &Path, answer: &str) -> Result<LeftOut, String> {
    if answer.len() > ANSWER_MAX_BYTES {
        return Err(format!("the hold's answer is {} bytes, past {ANSWER_MAX_BYTES}", answer.len()));
    }
    let work_root = data.join("work");
    let (mut home, mut work) = (ignore::gitignore::GitignoreBuilder::new(data), ignore::gitignore::GitignoreBuilder::new(&work_root));
    let mut n = 0;
    for line in answer.lines().map(str::trim).filter(|l| !l.is_empty()) {
        n += 1;
        let ok = line.len() <= PATTERN_MAX_BYTES && line.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-/*?[]".contains(&c));
        if !ok || n > PATTERNS_MAX {
            return Err(format!("the hold's answer names {line:?}, which the save refuses"));
        }
        home.add_line(None, line).map_err(|e| format!("the hold's answer: {e}"))?;
        if let Some(p) = line.strip_prefix("/work/").filter(|p| !p.is_empty() && !p.starts_with("**")) {
            work.add_line(None, &format!("/{p}")).map_err(|e| format!("the hold's answer: {e}"))?;
        }
    }
    let built = |b: ignore::gitignore::GitignoreBuilder| b.build().map_err(|e| format!("the hold's answer: {e}"));
    Ok(LeftOut { home: built(home)?, work: built(work)?, work_root })
}

/// Its path under `root` as the manifest names it.
fn rel(root: &Path, path: &Path) -> Result<String, String> {
    let r = path.strip_prefix(root).map_err(|_| format!("{} is outside {}", path.display(), root.display()))?;
    r.to_str().map(str::to_string).ok_or_else(|| format!("{} has a name that is not UTF-8", path.display()))
}

fn time_of(meta: &std::fs::Metadata) -> (i64, i64) {
    (meta.mtime(), meta.mtime_nsec())
}

/// Copies `from` to `to` (made here, never followed), hashing what it
/// reads: its bytes and SHA-256; `None` when `from` was gone as it opened
/// (a tool's file, deleted as the copy walked). Owner, mode and times are
/// set after.
fn copy_file(from: &Path, to: &Path) -> Result<Option<(u64, String)>, String> {
    let mut src = match File::open(from) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", from.display())),
    };
    let mut dst = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC).open(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; CHUNK_BYTES];
    let mut bytes = 0u64;
    // bounded by the file's bytes as it is read
    loop {
        let n = src.read(&mut buf).map_err(|e| format!("{}: {e}", from.display()))?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        dst.write_all(&buf[..n]).map_err(|e| format!("{}: {e}", to.display()))?;
        bytes += n as u64;
    }
    Ok(Some((bytes, hex(&hash.finalize()))))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The SHA-256 of `path`'s bytes, and how many.
fn hash_file(path: &Path) -> Result<(u64, String), String> {
    let mut f = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; CHUNK_BYTES];
    let mut bytes = 0u64;
    // bounded by the file's bytes
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("{}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        bytes += n as u64;
    }
    Ok((bytes, hex(&hash.finalize())))
}

fn c_path(p: &Path) -> Result<std::ffi::CString, String> {
    std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(|e| format!("{}: {e}", p.display()))
}

/// Sets `path`'s owner, then its mode (an owner's change clears set-id
/// bits), then its times; a link's owner alone.
fn set_meta(path: &Path, link: bool, (uid, gid, mode): (u32, u32, u32), (ts, tn): (i64, i64)) -> Result<(), String> {
    let c = c_path(path)?;
    let err = |what: &str| format!("{what} {}: {}", path.display(), std::io::Error::last_os_error());
    // SAFETY: a valid NUL-terminated path; plain syscalls.
    unsafe {
        if libc::lchown(c.as_ptr(), uid, gid) != 0 {
            return Err(err("chown"));
        }
        if link {
            return Ok(());
        }
        if libc::chmod(c.as_ptr(), mode as libc::mode_t) != 0 {
            return Err(err("chmod"));
        }
        let t = libc::timespec { tv_sec: ts as libc::time_t, tv_nsec: tn as libc::c_long };
        if libc::utimensat(libc::AT_FDCWD, c.as_ptr(), [t, t].as_ptr(), libc::AT_SYMLINK_NOFOLLOW) != 0 {
            return Err(err("utimensat"));
        }
    }
    Ok(())
}

fn walker(root: &Path) -> walkdir::WalkDir {
    walkdir::WalkDir::new(root).follow_links(false).sort_by_file_name()
}

/// Whether the entry at `p` (under the root, depth `depth`) is one the
/// new disk's format made (`lost+found` at its root).
fn formats(p: &str, depth: usize) -> bool {
    depth == 1 && p == LOST_FOUND
}

/// Copies `src` onto `dest` (empty but its format's `lost+found`), leaving
/// out what `out` matches and what `skip` names (and what each put
/// replaces), each entry written to `manifest` in the walk's order (names
/// sorted), then each of `puts`, written to `puts_out`. Folders get their
/// owner, mode and times last, deepest first. By `deadline`, or it fails.
pub fn copy_tree(src: &Path, dest: &Path, out: &LeftOut, skip: &[String], puts: &[Put], manifest: &mut dyn Write, deadline: Instant) -> Result<(Copied, Vec<Entry>), String> {
    // never a silent hole: the new disk's root holds its format's own
    if src.join(LOST_FOUND).symlink_metadata().is_ok() {
        return Err(format!("{} holds {LOST_FOUND}, which a new disk's format holds itself", src.display()));
    }
    let left = std::fs::read_dir(dest).map_err(|e| format!("{}: {e}", dest.display()))?.filter_map(Result::ok).filter(|e| e.file_name() != LOST_FOUND).count();
    if left > 0 {
        return Err(format!("the new disk at {} is not empty", dest.display()));
    }
    let replaced: std::collections::BTreeSet<&str> = puts.iter().flat_map(|p| p.replaces.iter().map(String::as_str).chain([p.to.as_str()])).collect();
    let device = src.symlink_metadata().map_err(|e| format!("{}: {e}", src.display()))?.dev();
    let mut copied = Copied::default();
    // each folder, its owner and mode, and its times, set last
    type Folder = (PathBuf, (u32, u32, u32), (i64, i64));
    let mut folders: Vec<Folder> = vec![];
    let walk = walker(src).into_iter().filter_entry(|e| {
        let Ok(p) = rel(src, e.path()) else { return true };
        let dir = e.file_type().is_dir();
        !(skip.contains(&p) || replaced.contains(p.as_str()) || (e.depth() > 0 && out.leaves_out(e.path(), dir)))
    });
    // bounded by ENTRIES_MAX and the deadline
    for e in walk {
        let e = e.map_err(|e| format!("reading {}: {e}", src.display()))?;
        copied.entries += 1;
        if copied.entries > ENTRIES_MAX {
            return Err(format!("more than {ENTRIES_MAX} entries"));
        }
        if Instant::now() > deadline {
            return Err(format!("its time ran out after {} entries", copied.entries));
        }
        let p = rel(src, e.path())?;
        let meta = match e.path().symlink_metadata() {
            Ok(m) => m,
            // gone as the copy walked: what it would have held is no one's now
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                copied.gone += 1;
                continue;
            }
            Err(err) => return Err(format!("{}: {err}", e.path().display())),
        };
        // never a silent hole: what the save keeps on another filesystem
        // under it, this copy cannot say
        if meta.dev() != device {
            return Err(format!("{p} is another filesystem's"));
        }
        let to = if p.is_empty() { dest.to_path_buf() } else { dest.join(&p) };
        let owner = (meta.uid(), meta.gid(), meta.mode() & 0o7777);
        let mut entry = Entry { p: p.clone(), k: 'd', m: owner.2, u: owner.0, g: owner.1, s: 0, h: None, t: None, ts: 0, tn: 0 };
        let ft = meta.file_type();
        if ft.is_dir() {
            if !p.is_empty() {
                std::fs::create_dir(&to).map_err(|err| format!("{}: {err}", to.display()))?;
            }
            (entry.ts, entry.tn) = time_of(&meta);
            folders.push((to, owner, (entry.ts, entry.tn)));
        } else if ft.is_file() {
            let Some((bytes, sha)) = copy_file(e.path(), &to)? else {
                copied.gone += 1;
                continue;
            };
            entry.k = 'f';
            (entry.s, entry.h) = (bytes, Some(sha));
            (entry.ts, entry.tn) = time_of(&meta);
            set_meta(&to, false, owner, (entry.ts, entry.tn))?;
            copied.files += 1;
            copied.bytes += bytes;
        } else if ft.is_symlink() {
            let target = std::fs::read_link(e.path()).map_err(|err| format!("{}: {err}", e.path().display()))?;
            let target = target.to_str().ok_or_else(|| format!("{} links to a name that is not UTF-8", e.path().display()))?.to_string();
            std::os::unix::fs::symlink(&target, &to).map_err(|err| format!("{}: {err}", to.display()))?;
            set_meta(&to, true, owner, (0, 0))?;
            entry.k = 'l';
            entry.t = Some(target);
            copied.links += 1;
        } else {
            // a socket, a pipe, a device: nothing of it moves
            copied.specials += 1;
            continue;
        }
        serde_json::to_writer(&mut *manifest, &entry).map_err(|err| err.to_string())?;
        manifest.write_all(b"\n").map_err(|err| err.to_string())?;
    }
    let mut put_entries = Vec::with_capacity(puts.len());
    for put in puts {
        let to = dest.join(&put.to);
        if !to.parent().is_some_and(Path::is_dir) {
            return Err(format!("a held copy's folder for {} was left out", put.to));
        }
        let meta = put.from.symlink_metadata().map_err(|e| format!("{}: {e}", put.from.display()))?;
        let (bytes, sha) = copy_file(&put.from, &to)?.ok_or_else(|| format!("the held copy {} is gone", put.from.display()))?;
        let times = time_of(&meta);
        set_meta(&to, false, (put.uid, put.gid, put.mode & 0o7777), times)?;
        put_entries.push(Entry { p: put.to.clone(), k: 'f', m: put.mode & 0o7777, u: put.uid, g: put.gid, s: bytes, h: Some(sha), t: None, ts: times.0, tn: times.1 });
        copied.puts += 1;
        copied.bytes += bytes;
    }
    // deepest first: a folder's times are set once nothing more goes in it
    for (dir, owner, times) in folders.iter().rev() {
        set_meta(dir, false, *owner, *times)?;
    }
    Ok((copied, put_entries))
}

/// What a check read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Checked {
    pub entries: u64,
    pub files: u64,
    pub bytes: u64,
}

/// Reads `root` back against `manifest` (the copy's, in its walk's order)
/// and `puts`: every entry found as the copy made it, none more, none
/// fewer. The first difference fails it.
pub fn check_tree(root: &Path, manifest: &mut dyn BufRead, puts: &[Entry], deadline: Instant) -> Result<Checked, String> {
    let mut want_puts: BTreeMap<&str, &Entry> = puts.iter().map(|e| (e.p.as_str(), e)).collect();
    let mut lines = manifest.lines();
    let mut checked = Checked::default();
    let walk = walker(root).into_iter().filter_entry(|e| !rel(root, e.path()).is_ok_and(|p| formats(&p, e.depth())));
    // bounded by ENTRIES_MAX and the deadline
    for e in walk {
        let e = e.map_err(|e| format!("reading {}: {e}", root.display()))?;
        checked.entries += 1;
        if checked.entries > ENTRIES_MAX + puts.len() as u64 {
            return Err(format!("more than {ENTRIES_MAX} entries"));
        }
        if Instant::now() > deadline {
            return Err(format!("its time ran out after {} entries", checked.entries));
        }
        let p = rel(root, e.path())?;
        let meta = e.path().symlink_metadata().map_err(|err| format!("{}: {err}", e.path().display()))?;
        let mut found = Entry { p: p.clone(), k: 'd', m: meta.mode() & 0o7777, u: meta.uid(), g: meta.gid(), s: 0, h: None, t: None, ts: 0, tn: 0 };
        let ft = meta.file_type();
        if ft.is_dir() {
            (found.ts, found.tn) = time_of(&meta);
        } else if ft.is_file() {
            let (bytes, sha) = hash_file(e.path())?;
            found.k = 'f';
            (found.s, found.h) = (bytes, Some(sha));
            (found.ts, found.tn) = time_of(&meta);
            checked.files += 1;
            checked.bytes += bytes;
        } else if ft.is_symlink() {
            let target = std::fs::read_link(e.path()).map_err(|err| format!("{}: {err}", e.path().display()))?;
            found.k = 'l';
            found.t = Some(target.to_str().ok_or_else(|| format!("{p}: a link to a name that is not UTF-8"))?.to_string());
            // a link's times are its making's: never compared
        } else {
            return Err(format!("{p}: a special file the copy never makes"));
        }
        let want: Entry = match want_puts.remove(p.as_str()) {
            Some(put) => put.clone(),
            None => {
                let line = lines.next().ok_or_else(|| format!("{p}: found, but the copy made nothing more"))?.map_err(|err| format!("the manifest: {err}"))?;
                serde_json::from_str(&line).map_err(|err| format!("the manifest: {err}"))?
            }
        };
        if want != found {
            return Err(format!("{p}: found {}, the copy made {}", json!(found), json!(want)));
        }
    }
    if let Some(line) = lines.next() {
        let line = line.map_err(|err| format!("the manifest: {err}"))?;
        return Err(format!("the copy made {line}, which was not found"));
    }
    if let Some(p) = want_puts.keys().next() {
        return Err(format!("the copy put {p}, which was not found"));
    }
    Ok(checked)
}

/// The cache a move's daemon is given for `free` bytes free on its disk,
/// its unshipped budget `unshipped` (FPAC keeps that and its headroom free
/// beside the cache) and `slack` more: none when that leaves less than
/// `CACHE_MIN_BYTES`. The copy leaves `ROOM_SLACK_BYTES` for what it
/// writes beside its disk (its manifest, its daemon's state), which its
/// check, after it, may use (Codex on FIN-851).
pub fn cache_for(free: u64, unshipped: u64, slack: u64) -> Option<u64> {
    let room = free.checked_sub(unshipped + FPAC_HEADROOM_BYTES + slack)?;
    (room >= CACHE_MIN_BYTES).then(|| room.min(CACHE_MAX_BYTES) / (64 << 10) * (64 << 10))
}

/// What a filesystem holding `dir` has free (statvfs: what an unprivileged
/// writer may take, as FPAC reads it).
fn free_bytes(dir: &Path) -> Result<u64, String> {
    let c = c_path(dir)?;
    // SAFETY: statvfs fills the struct it is given, for a NUL-ended path.
    let mut v: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut v) } != 0 {
        return Err(format!("statvfs {}: {}", dir.display(), std::io::Error::last_os_error()));
    }
    Ok((v.f_bavail as u64).saturating_mul(v.f_frsize as u64))
}

/// Why a move's daemon did not mount.
enum Unmounted {
    /// Its cache's disk has `free` bytes free, under the `needs` its cache
    /// asks: a later sleep, no try spent.
    Room { free: u64, needs: u64 },
    Failed(String),
}

impl Unmounted {
    /// A step's answer for a mount refused for room: it waits, saying so
    /// (`room`: the platform reads its disk then, so its owner is told).
    fn waits(free: u64, needs: u64) -> Value {
        json!({ "move": "waits", "why": format!("the container's disk has {free} bytes free, and a move's disk needs {needs}"), "room": { "free": free, "needs": needs } })
    }
}

impl From<String> for Unmounted {
    fn from(why: String) -> Unmounted {
        Unmounted::Failed(why)
    }
}

/// A daemon of the move's, its log.
struct Daemon {
    child: Child,
    log: PathBuf,
}

fn events(log: &Path) -> Vec<Value> {
    let Ok(f) = File::open(log) else { return vec![] };
    BufReader::new(f).lines().map_while(Result::ok).take(10_000).filter_map(|l| serde_json::from_str::<Value>(&l).ok()).collect()
}

/// Starts FPAC on `dir` with its own state (`<root>/<name>-state`) and
/// cache (`<caches>/<name>-cache`, sized to the room there, `cache_for`),
/// read-only for the check, and waits for its mount: a copy's disk must be
/// new.
fn mount(places: &Places, name: &str, dir: &Path, read_only: bool, deadline: Instant) -> Result<Daemon, Unmounted> {
    let state = places.root.join(format!("{name}-state"));
    let cache = places.caches.join(format!("{name}-cache"));
    let log = places.root.join(format!("{name}-log"));
    for d in [&state, &places.caches, dir] {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let slack = if read_only { 0 } else { ROOM_SLACK_BYTES };
    let free = free_bytes(&places.caches)?;
    let Some(cache_max) = cache_for(free, UNSHIPPED_BYTES, slack) else {
        return Err(Unmounted::Room { free, needs: UNSHIPPED_BYTES + FPAC_HEADROOM_BYTES + slack + CACHE_MIN_BYTES });
    };
    let out = File::create(&log).map_err(|e| format!("{}: {e}", log.display()))?;
    let mut cmd = Command::new(FPAC);
    cmd.args(["mount", "--dir"]).arg(dir).arg("--state").arg(&state).arg("--cache").arg(&cache).arg("--cache-max").arg(cache_max.to_string());
    cmd.arg("--unshipped-max").arg(UNSHIPPED_BYTES.to_string());
    if read_only {
        cmd.arg("--read-only");
    }
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(out).spawn().map_err(|e| Unmounted::Failed(format!("{FPAC}: {e}")))?;
    let t0 = Instant::now();
    // bounded by MOUNT_MS_MAX and the deadline
    loop {
        let ev = events(&log);
        if ev.iter().any(|e| e["fpac"] == "mounted") {
            if !read_only && !ev.iter().any(|e| e["fpac"] == "opened" && e["new"] == true) {
                let _ = child.kill();
                return Err(Unmounted::Failed("the move's disk is not new".into()));
            }
            return Ok(Daemon { child, log });
        }
        if let Ok(Some(status)) = child.try_wait() {
            let why = ev.iter().rev().find(|e| e["fpac"] == "error").and_then(|e| e["why"].as_str()).unwrap_or("it said nothing").to_string();
            return Err(Unmounted::Failed(format!("fpac exited ({status}): {why}")));
        }
        if t0.elapsed() > Duration::from_millis(MOUNT_MS_MAX) || Instant::now() > deadline {
            let _ = child.kill();
            return Err(Unmounted::Failed("no mount in time".into()));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

impl Daemon {
    /// SIGTERM, and its exit waited for by `deadline`: a writer's final
    /// flush must say it landed. Its log's last events.
    fn stop(mut self, read_only: bool, deadline: Instant) -> Result<Value, String> {
        // SAFETY: a signal to a child this process started.
        unsafe { libc::kill(self.child.id() as libc::pid_t, libc::SIGTERM) };
        // bounded by the deadline
        let status = loop {
            if let Ok(Some(status)) = self.child.try_wait() {
                break status;
            }
            if Instant::now() > deadline {
                let _ = self.child.kill();
                return Err("its daemon did not exit in time".into());
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let ev = events(&self.log);
        let flushed = ev.iter().rev().find(|e| e["fpac"] == "flushed").cloned();
        if !status.success() {
            let why = ev.iter().rev().find(|e| e["fpac"] == "error").and_then(|e| e["why"].as_str()).unwrap_or("it said nothing").to_string();
            return Err(format!("its daemon exited ({status}): {why}"));
        }
        match (read_only, flushed) {
            (true, _) => Ok(Value::Null),
            (false, Some(f)) if f["error"].is_null() => Ok(f),
            (false, f) => Err(format!("its final flush did not land: {}", f.unwrap_or(Value::Null))),
        }
    }
}

/// `copy`: the new disk mounted, `/data` copied onto it (`copy_tree`),
/// synced and unmounted: its final flush posts its clean head.
pub fn copy(places: &Places, skip: &[String], puts: &[Put], deadline: Instant) -> Result<Value, String> {
    let t0 = Instant::now();
    let answer = std::fs::read_to_string(&places.held).map_err(|e| format!("the hold's answer ({}): {e}", places.held.display()))?;
    let out = left_out(&places.data, &answer)?;
    std::fs::create_dir_all(&places.root).map_err(|e| format!("{}: {e}", places.root.display()))?;
    let daemon = match mount(places, "copy", &places.dest, false, deadline) {
        Ok(d) => d,
        // too little room for its disk's cache: a later sleep, no try spent
        Err(Unmounted::Room { free, needs }) => return Ok(Unmounted::waits(free, needs)),
        Err(Unmounted::Failed(why)) => return Err(why),
    };
    let mount_ms = t0.elapsed().as_millis() as u64;
    let made = (|| {
        let mut manifest = BufWriter::new(File::create(places.manifest()).map_err(|e| format!("the manifest: {e}"))?);
        let (copied, put_entries) = copy_tree(&places.data, &places.dest, &out, skip, puts, &mut manifest, deadline)?;
        manifest.flush().map_err(|e| format!("the manifest: {e}"))?;
        std::fs::write(places.puts(), serde_json::to_vec(&put_entries).map_err(|e| e.to_string())?).map_err(|e| format!("the puts: {e}"))?;
        Ok::<_, String>(copied)
    })();
    let copy_ms = t0.elapsed().as_millis() as u64 - mount_ms;
    // stopped whether or not the copy worked: what it holds goes with it
    let flushed = daemon.stop(false, deadline);
    let copied = made?;
    // an entry gone as it walked may have been renamed to a path it had
    // passed (Codex on FIN-851): a later sleep's copy, no try spent
    if copied.gone > 0 {
        return Ok(json!({ "move": "waits", "why": format!("{} entries were gone as the copy reached them (moved or deleted as it ran)", copied.gone) }));
    }
    let flushed = flushed?;
    Ok(json!({ "move": "copied", "entries": copied.entries, "files": copied.files, "bytes": copied.bytes, "links": copied.links, "specials": copied.specials, "gone": copied.gone, "puts": copied.puts, "mountMs": mount_ms, "copyMs": copy_ms, "flushMs": t0.elapsed().as_millis() as u64 - mount_ms - copy_ms, "flushed": flushed }))
}

/// `check`: the new disk's head mounted read-only, read back against the
/// copy's manifest (`check_tree`).
pub fn check(places: &Places, deadline: Instant) -> Result<Value, String> {
    let t0 = Instant::now();
    let puts: Vec<Entry> = serde_json::from_slice(&std::fs::read(places.puts()).map_err(|e| format!("the puts: {e}"))?).map_err(|e| format!("the puts: {e}"))?;
    let mut manifest = BufReader::new(File::open(places.manifest()).map_err(|e| format!("the manifest: {e}"))?);
    // the copy's cache goes first: the check's reads all come from storage,
    // and its room is the check's
    for f in ["copy-cache", "copy-cache.shadow"] {
        let _ = std::fs::remove_file(places.caches.join(f));
    }
    let daemon = match mount(places, "check", &places.check, true, deadline) {
        Ok(d) => d,
        // too little room even with the copy's slack: a later sleep, no try
        Err(Unmounted::Room { free, needs }) => return Ok(Unmounted::waits(free, needs)),
        Err(Unmounted::Failed(why)) => return Err(why),
    };
    let mount_ms = t0.elapsed().as_millis() as u64;
    let read = check_tree(&places.check, &mut manifest, &puts, deadline);
    let stopped = daemon.stop(true, deadline);
    let checked = read?;
    stopped?;
    Ok(json!({ "move": "checked", "entries": checked.entries, "files": checked.files, "bytes": checked.bytes, "mountMs": mount_ms, "ms": t0.elapsed().as_millis() as u64 }))
}

/// A copy that cannot be taken at this sleep for a reason that passes (an
/// image's: Hermes' database kept live by its hold): its one line,
/// `{"move": "waits"}`, exit 0. The platform spends no try on it.
pub fn waits(why: &str) -> ! {
    println!("{}", json!({ "move": "waits", "why": why }));
    std::process::exit(0);
}

/// `computer-move copy|check --ms <bound>`: the step, its one line, and
/// its exit (0 only when it did all it says). `skip` and `puts`: the
/// image's (Hermes' held copies; none for the stub).
pub fn main(args: &[String], skip: &[String], puts: &[Put]) -> ! {
    let ms = args.iter().position(|a| a == "--ms").and_then(|i| args.get(i + 1)).and_then(|v| v.parse::<u64>().ok());
    let (Some(step), Some(ms)) = (args.first().map(String::as_str), ms) else {
        println!("{}", json!({ "move": "failed", "why": "computer-move copy|check --ms <bound>" }));
        std::process::exit(2);
    };
    let deadline = Instant::now() + Duration::from_millis(ms);
    let places = Places::image();
    let done = match step {
        "copy" => copy(&places, skip, puts, deadline),
        "check" => check(&places, deadline),
        other => Err(format!("{other:?}: copy or check")),
    };
    match done {
        Ok(line) => {
            println!("{line}");
            std::process::exit(0);
        }
        Err(why) => {
            println!("{}", json!({ "move": "failed", "step": step, "why": why }));
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn tmp(name: &str) -> Tmp {
        let d = std::env::temp_dir().join(format!("move-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }

    fn far() -> Instant {
        Instant::now() + Duration::from_secs(60)
    }

    /// A `/data` of folders, files, a link, a database left out with its
    /// held copy, and caches left out.
    fn data(root: &Path) {
        for d in ["hermes", "work/agent/home/.cache/pip", "work/agent/repo", "held-copies", "empty"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::write(root.join("hermes/state.db"), b"live, hot").unwrap();
        std::fs::write(root.join("hermes/state.db-wal"), b"live wal").unwrap();
        std::fs::write(root.join("hermes/config.yaml"), b"model: x\n").unwrap();
        std::fs::write(root.join("held-copies/0.sqlite"), b"the held copy").unwrap();
        std::fs::write(root.join("work/agent/home/.cache/pip/wheel"), vec![7u8; 3000]).unwrap();
        std::fs::write(root.join("work/agent/repo/a.txt"), b"a").unwrap();
        std::fs::write(root.join("work/agent/repo/big"), vec![1u8; 3 * CHUNK_BYTES + 5]).unwrap();
        std::os::unix::fs::symlink("a.txt", root.join("work/agent/repo/link")).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(root.join("work/agent/repo/a.txt"), std::fs::Permissions::from_mode(0o640)).unwrap();
    }

    fn held_put(root: &Path) -> Put {
        Put { from: root.join("held-copies/0.sqlite"), to: "hermes/state.db".into(), replaces: vec!["hermes/state.db-wal".into(), "hermes/state.db-shm".into(), "hermes/state.db-journal".into()], uid: unsafe { libc::getuid() }, gid: unsafe { libc::getgid() }, mode: 0o600 }
    }

    const ANSWER: &str = "/hermes/state.db\n/hermes/state.db-wal\n/hermes/state.db-shm\n/hermes/state.db-journal\n/work/*/home/.cache/pip/\n";

    fn copied(t: &Tmp) -> (PathBuf, Vec<u8>, Vec<Entry>, Copied) {
        let (src, dest) = (t.0.join("data"), t.0.join("disk"));
        data(&src);
        std::fs::create_dir_all(dest.join(LOST_FOUND)).unwrap();
        let out = left_out(&src, ANSWER).unwrap();
        let mut manifest = vec![];
        let (c, puts) = copy_tree(&src, &dest, &out, &["held-copies".into()], &[held_put(&src)], &mut manifest, far()).unwrap();
        (dest, manifest, puts, c)
    }

    /// Goal: the disk holds `/data` as a restore would make it: what the
    /// save left out is not there, the held copy is where the restore's
    /// check puts it (its live file's sidecars gone, the staging never
    /// moved), and every other entry is there with its bytes, mode and
    /// times; the check reads it all back and passes.
    #[test]
    fn a_copy_is_what_a_restore_makes_and_its_check_passes() {
        let t = tmp("copy");
        let (dest, manifest, puts, c) = copied(&t);
        assert_eq!(std::fs::read(dest.join("hermes/state.db")).unwrap(), b"the held copy");
        for gone in ["hermes/state.db-wal", "held-copies", "work/agent/home/.cache/pip"] {
            assert!(!dest.join(gone).exists(), "{gone} is left out");
        }
        assert!(dest.join("work/agent/home/.cache").is_dir(), "only what the pattern names is left out");
        assert_eq!(std::fs::read(dest.join("work/agent/repo/big")).unwrap().len(), 3 * CHUNK_BYTES + 5);
        assert_eq!(std::fs::read_link(dest.join("work/agent/repo/link")).unwrap(), Path::new("a.txt"));
        assert_eq!(std::fs::metadata(dest.join("work/agent/repo/a.txt")).unwrap().mode() & 0o7777, 0o640);
        assert!(dest.join("empty").is_dir());
        assert_eq!((c.files, c.links, c.puts), (3, 1, 1), "{c:?}");
        let checked = check_tree(&dest, &mut &manifest[..], &puts, far()).unwrap();
        assert_eq!(checked.files, 4, "every file, the held copy among them");
    }

    /// Goal (Rule A): anything that differs from what the copy read fails
    /// the check: a byte, a file's mode, an entry more or fewer, a held
    /// copy missing, a link's target.
    #[test]
    fn the_check_fails_at_any_difference() {
        type Damage = fn(&Path);
        let cases: [(&str, Damage); 7] = [
            ("a byte", |d| {
                let mut b = std::fs::read(d.join("work/agent/repo/big")).unwrap();
                b[CHUNK_BYTES + 1] ^= 1;
                std::fs::write(d.join("work/agent/repo/big"), b).unwrap();
            }),
            ("a mode", |d| {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(d.join("hermes/config.yaml"), std::fs::Permissions::from_mode(0o777)).unwrap();
            }),
            ("a file more", |d| std::fs::write(d.join("work/extra"), b"x").unwrap()),
            ("a file fewer", |d| std::fs::remove_file(d.join("work/agent/repo/a.txt")).unwrap()),
            ("a held copy gone", |d| std::fs::remove_file(d.join("hermes/state.db")).unwrap()),
            ("a link's target", |d| {
                std::fs::remove_file(d.join("work/agent/repo/link")).unwrap();
                std::os::unix::fs::symlink("big", d.join("work/agent/repo/link")).unwrap();
            }),
            ("a time", |d| {
                let c = c_path(&d.join("hermes/config.yaml")).unwrap();
                let t = libc::timespec { tv_sec: 1, tv_nsec: 0 };
                // SAFETY: a valid path.
                assert_eq!(unsafe { libc::utimensat(libc::AT_FDCWD, c.as_ptr(), [t, t].as_ptr(), 0) }, 0);
            }),
        ];
        for (what, damage) in cases {
            let t = tmp(&format!("damage-{}", what.replace(' ', "-")));
            let (dest, manifest, puts, _) = copied(&t);
            check_tree(&dest, &mut &manifest[..], &puts, far()).unwrap_or_else(|e| panic!("{what}: whole, it passes: {e}"));
            damage(&dest);
            let e = check_tree(&dest, &mut &manifest[..], &puts, far()).expect_err(what);
            assert!(!e.is_empty(), "{what}");
        }
    }

    /// Goal: a hold's answer the save refuses fails the move (the save
    /// kept everything then), as one past its bounds does; a good one
    /// leaves out as gitignore reads it.
    #[test]
    fn the_hold_answer_is_read_as_the_save_reads_it() {
        let root = Path::new("/data");
        let out = left_out(root, ANSWER).unwrap();
        let leaves = |p: &str, dir: bool| out.leaves_out(Path::new(p), dir);
        assert!(leaves("/data/hermes/state.db", false));
        assert!(leaves("/data/work/a/home/.cache/pip", true));
        assert!(!leaves("/data/work/a/home/.cache", true));
        assert!(!leaves("/data/hermes/config.yaml", false));
        // the work's record leaves out only what is named under `/work/`,
        // never the work itself, nor a pattern that could reach all of it
        let wide = left_out(root, "/work/\n/work/**/x\n**/x\n/work/a/cache/\n").unwrap();
        let leaves = |p: &str, dir: bool| wide.leaves_out(Path::new(p), dir);
        assert!(!leaves("/data/work", true) && !leaves("/data/work/b/x", false), "the work kept as its save keeps it");
        assert!(leaves("/data/work/a/cache", true), "a pattern under /work/ applies");
        assert!(leaves("/data/hermes/x", false), "a pattern of /data's own applies there");
        for bad in ["$(rm -rf /)\n", "a b\n", "!keep\n"] {
            assert!(left_out(root, bad).is_err(), "{bad:?}");
        }
        assert!(left_out(root, &"a\n".repeat(PATTERNS_MAX + 1)).is_err());
        assert!(left_out(root, "").unwrap().is_empty());
    }

    /// Goal: a move's daemon's cache fits what its disk has free: FPAC's
    /// budget and headroom and some slack left, at most 2 GiB, at least
    /// 256 MiB, or none (the copy waits for a later sleep, saying how much
    /// it found and needs).
    #[test]
    fn a_moves_cache_fits_the_room_its_disk_has() {
        let gib = 1u64 << 30;
        let (budget, slack) = (UNSHIPPED_BYTES, ROOM_SLACK_BYTES);
        assert_eq!(cache_for(20 * gib, budget, slack), Some(CACHE_MAX_BYTES), "room to spare: the most");
        assert_eq!(cache_for(COPY_ROOM_BYTES, budget, slack), Some(CACHE_MIN_BYTES), "just enough: the least");
        assert_eq!(cache_for(COPY_ROOM_BYTES - 1, budget, slack), None, "less: none");
        assert_eq!(cache_for(0, budget, slack), None);
        // the check after a copy admitted at its least, its manifest and
        // state written meanwhile (under the slack), still mounts
        assert_eq!(cache_for(COPY_ROOM_BYTES - (slack / 2), budget, 0), Some(CACHE_MIN_BYTES + slack / 2));
        let waits = Unmounted::waits(5, COPY_ROOM_BYTES);
        assert_eq!((&waits["move"], &waits["room"]), (&json!("waits"), &json!({ "free": 5, "needs": COPY_ROOM_BYTES })), "{waits}");
    }

    /// Goal (FIN-1204): a computer whose restored `/data` was past about 10
    /// GB moves. Under Hermes' image a container has about 17.4 GB free
    /// before `/data` (docs/computers.md, "Room to restore"); FPAC's own
    /// 4 GiB budget left a copy room for about 10 GB of it, and one cut's
    /// for about 14 GB. Past that, it is within about 3 GB of a full
    /// disk, and its owner is told so (`TOLD_FREE_BYTES`).
    #[test]
    fn a_data_past_ten_gb_moves() {
        let before = (4u64 << 30) + FPAC_HEADROOM_BYTES + ROOM_SLACK_BYTES + CACHE_MIN_BYTES;
        let free_with = |data: u64| 17_400_000_000u64 - data;
        assert!(cache_for(free_with(12_000_000_000), 4 << 30, ROOM_SLACK_BYTES).is_none(), "FPAC's own budget: a 12 GB /data waited");
        assert!(cache_for(free_with(12_000_000_000), UNSHIPPED_BYTES, ROOM_SLACK_BYTES).is_some(), "one cut's: it moves");
        let largest = |needs: u64| 17_400_000_000u64 - needs;
        assert!((10_000_000_000..10_200_000_000).contains(&largest(before)), "{}", largest(before));
        assert!((14_000_000_000..14_200_000_000).contains(&largest(COPY_ROOM_BYTES)), "{}", largest(COPY_ROOM_BYTES));
    }

    /// Goal (Codex on FIN-851): a `/data` that holds `lost+found` is never
    /// copied without it: the move fails, saying so.
    #[test]
    fn a_data_with_lost_found_is_refused() {
        let t = tmp("lost-found");
        let (src, dest) = (t.0.join("data"), t.0.join("disk"));
        data(&src);
        std::fs::create_dir_all(src.join(LOST_FOUND)).unwrap();
        std::fs::write(src.join(LOST_FOUND).join("mine"), b"x").unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        let none = left_out(&src, "").unwrap();
        assert!(copy_tree(&src, &dest, &none, &[], &[], &mut vec![], far()).unwrap_err().contains(LOST_FOUND));
    }

    /// Goal: a file gone as the copy reaches it (a tool's, deleted or moved
    /// under the hold) is passed over, nothing made for it, and counted:
    /// the copy then waits for a later sleep (`copy`); any other failure
    /// to read is the copy's failure.
    #[test]
    fn a_file_gone_as_the_copy_reaches_it_is_passed_over() {
        let t = tmp("gone");
        assert_eq!(copy_file(&t.0.join("gone"), &t.0.join("to")), Ok(None));
        assert!(!t.0.join("to").exists(), "nothing made for it");
        std::fs::create_dir_all(t.0.join("a-folder")).unwrap();
        assert!(copy_file(&t.0.join("a-folder"), &t.0.join("to2")).is_err(), "a read that fails otherwise fails the copy");
    }

    /// Goal: a copy onto a disk that holds anything (but its format's
    /// `lost+found`) is refused, as one past its deadline is.
    #[test]
    fn a_copy_needs_an_empty_disk_and_its_time() {
        let t = tmp("refused");
        let (src, dest) = (t.0.join("data"), t.0.join("disk"));
        data(&src);
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("old"), b"x").unwrap();
        let none = left_out(&src, "").unwrap();
        assert!(copy_tree(&src, &dest, &none, &[], &[], &mut vec![], far()).unwrap_err().contains("not empty"));
        std::fs::remove_file(dest.join("old")).unwrap();
        assert!(copy_tree(&src, &dest, &none, &[], &[], &mut vec![], Instant::now()).unwrap_err().contains("time ran out"));
    }
}
