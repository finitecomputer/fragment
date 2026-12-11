//! Offline detection of unsynced local `fragment sync` folders under an agent's
//! work directory (FIN-1117).
//!
//! `fragment sync` writes `.fragment/state.json` (schemaVersion 3) into every
//! synced folder and records writable checkout paths in
//! `<agent_home>/.fragment/sync-checkouts.json`. If an agent edits files inside
//! a local synced folder (such as `~/brains/<brain>`) without running
//! `fragment sync` again, those edits stay on local disk and never reach `main`
//! or the Brain's search index.
//!
//! `hermes-boot` never runs this scan on the boot/wake path. Off the reply path
//! (on the awake background cadence), agents without a `sync-checkouts.json`
//! registry pay zero filesystem scans; agents with registered checkouts have
//! only those registered paths inspected (no recursive walk of `/data/work`,
//! bounded files/hash bytes/wall-clock deadline, never following symlinks,
//! non-blocking reads so FIFOs never stall, resolving global Git excludes
//! strictly against the agent's home, skipping folders actively held by
//! `fragment sync --watch`). Any dirty folders are surfaced in the agent's live
//! system prompt on its next turn.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use ignore::gitignore::{Gitignore, GitignoreBuilder};
use ignore::Match;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use fragment_bridge::records::hex;

/// Schema version for `<agent_home>/.fragment/sync-checkouts.json` written by
/// `fragment sync`.
const CHECKOUT_REGISTRY_VERSION: u32 = 1;
/// Maximum registered checkout paths read from `sync-checkouts.json`.
const MAX_REGISTERED_DIRS: usize = 64;
/// Maximum `sync-checkouts.json` size we will parse.
const MAX_REGISTRY_BYTES: u64 = 64 * 1024;
/// Maximum `.fragment/state.json` size we will parse.
const MAX_STATE_BYTES: u64 = 4 * 1024 * 1024;
/// Maximum size of any ignore or gitconfig file we will read.
const MAX_IGNORE_BYTES: u64 = 1024 * 1024;
/// Maximum files scanned inside one synced folder.
const MAX_FOLDER_FILES: usize = 4_000;
/// Maximum directories scanned inside one synced folder.
const MAX_FOLDER_DIRS: usize = 4_000;
/// Maximum directory nesting walked inside one synced folder.
const MAX_WALK_DEPTH: usize = 64;
/// Maximum total bytes read for SHA-256 verification across one agent scan
/// (only used when a tracked file's `size` matches its journal entry while its
/// `mtime_ns` changed).
const MAX_HASH_BYTES: u64 = 8 * 1024 * 1024;
/// Maximum sample changed paths kept per dirty checkout.
const MAX_SAMPLES: usize = 2;
/// Maximum length of a sanitized sample path shown in the prompt.
const MAX_SAMPLE_CHARS: usize = 80;
/// Maximum dirty checkouts named individually in the system prompt.
pub const MAX_REPORTED: usize = 6;
/// Wall-clock deadline for one agent's optional unsynced-folder scan before
/// boot or config refresh abandons it and moves on without blocking the gateway.
pub const SCAN_TIMEOUT: Duration = Duration::from_millis(2_000);
/// Hard cap on concurrent scan worker threads so a wedged kernel filesystem
/// call cannot leak threads across repeated refresh ticks.
const MAX_IN_FLIGHT_SCANS: usize = 16;

/// One local synced folder whose files differ from its `.fragment/state.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirtyCheckout {
    /// Full filesystem path to the synced checkout (used to build the exact `--dir` shell arg).
    pub path: PathBuf,
    /// Shortened, sanitized path as the agent sees it (`~/brains/foo` or `./foo`).
    pub display_path: String,
    /// Fragment name from `.fragment/state.json`.
    pub fragment: String,
    /// Total unsynced local changes (modified + added + deleted).
    pub changed: usize,
    /// Up to `MAX_SAMPLES` changed relative paths, sorted.
    pub sample: Vec<String>,
}

#[derive(Deserialize)]
struct CheckoutRegistry {
    #[serde(rename = "schemaVersion")]
    schema_version: u32,
    #[serde(default)]
    dirs: Vec<String>,
}

#[derive(Deserialize)]
struct JournalState {
    #[serde(rename = "schemaVersion")]
    schema_version: u32,
    name: String,
    #[serde(default)]
    files: BTreeMap<String, JournalFile>,
}

#[derive(Deserialize)]
struct JournalFile {
    sha256: String,
    size: u64,
    mtime_ns: i128,
}

struct ScanSlots {
    active: usize,
    abandoned: usize,
}

struct ScanPool {
    state: Mutex<ScanSlots>,
    ready: Condvar,
}

fn scan_pool() -> &'static ScanPool {
    static POOL: OnceLock<ScanPool> = OnceLock::new();
    POOL.get_or_init(|| ScanPool {
        state: Mutex::new(ScanSlots { active: 0, abandoned: 0 }),
        ready: Condvar::new(),
    })
}

struct SlotFlags {
    abandoned: bool,
    finished: bool,
}

struct InFlightGuard {
    flags: Arc<Mutex<SlotFlags>>,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        let pool = scan_pool();
        let mut slots = pool.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut flags = self.flags.lock().unwrap_or_else(|e| e.into_inner());
        flags.finished = true;
        slots.active = slots.active.saturating_sub(1);
        if flags.abandoned {
            slots.abandoned = slots.abandoned.saturating_sub(1);
        }
        pool.ready.notify_all();
    }
}

fn acquire_scan_slot(deadline: Instant) -> Option<InFlightGuard> {
    let pool = scan_pool();
    let mut slots = pool.state.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if slots.active < MAX_IN_FLIGHT_SCANS {
            slots.active += 1;
            return Some(InFlightGuard {
                flags: Arc::new(Mutex::new(SlotFlags {
                    abandoned: false,
                    finished: false,
                })),
            });
        }
        // If every slot is already held by an abandoned worker, fail fast instead of waiting.
        if slots.abandoned >= MAX_IN_FLIGHT_SCANS {
            return None;
        }
        let remaining = deadline.checked_duration_since(Instant::now())?;
        if remaining.is_zero() {
            return None;
        }
        let (next, _) = pool
            .ready
            .wait_timeout(slots, remaining)
            .unwrap_or_else(|e| e.into_inner());
        slots = next;
    }
}

fn mark_slot_abandoned(flags: &Arc<Mutex<SlotFlags>>) {
    let pool = scan_pool();
    let mut slots = pool.state.lock().unwrap_or_else(|e| e.into_inner());
    let mut f = flags.lock().unwrap_or_else(|e| e.into_inner());
    if !f.finished && !f.abandoned {
        f.abandoned = true;
        slots.abandoned += 1;
        pool.ready.notify_all();
    }
}

fn run_with_deadline<T, F>(timeout: Duration, f: F) -> Option<T>
where
    T: Send + 'static,
    F: FnOnce(Arc<AtomicBool>, Instant) -> T + Send + 'static,
{
    let deadline = Instant::now() + timeout;
    let slot = acquire_scan_slot(deadline)?;
    let slot_flags = Arc::clone(&slot.flags);
    let cancelled = Arc::new(AtomicBool::new(false));
    let worker_cancelled = Arc::clone(&cancelled);
    let (tx, rx) = mpsc::sync_channel(1);
    let spawned = thread::Builder::new().name("dirty-scan".into()).spawn(move || {
        let _slot = slot;
        let value = f(worker_cancelled, deadline);
        let _ = tx.send(value);
    });
    if spawned.is_err() {
        return None;
    }
    let remaining = deadline.saturating_duration_since(Instant::now());
    match rx.recv_timeout(remaining) {
        Ok(value) => Some(value),
        Err(mpsc::RecvTimeoutError::Timeout) => {
            cancelled.store(true, Ordering::Release);
            mark_slot_abandoned(&slot_flags);
            None
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => None,
    }
}

fn deadline_exceeded(cancelled: &AtomicBool, deadline: Instant) -> bool {
    cancelled.load(Ordering::Acquire) || Instant::now() >= deadline
}

/// Fast symlink-safe check for whether `agent_home` has a `fragment sync`
/// checkout registry marker. Agents that never run `fragment sync` return
/// `false` and skip scanning completely.
pub fn has_registry(agent_home: &Path) -> bool {
    let frag_dir = agent_home.join(".fragment");
    let Ok(frag_md) = fs::symlink_metadata(&frag_dir) else {
        return false;
    };
    if frag_md.file_type().is_symlink() || !frag_md.is_dir() {
        return false;
    }
    let reg = frag_dir.join("sync-checkouts.json");
    fs::symlink_metadata(&reg).is_ok_and(|md| !md.file_type().is_symlink() && md.is_file())
}

/// Scans registered `fragment sync` checkouts under `work_dir` for unsynced
/// local changes, resolving global Git excludes strictly against `agent_home`
/// (never the boot process's `$HOME`) and abandoning the scan if it exceeds
/// `timeout`.
///
/// Returns `Some(vec![])` immediately if `agent_home` has no checkout registry.
/// Returns `None` if the scan could not complete within `timeout` (or if the
/// in-flight worker cap is saturated). Sorted by `display_path` so repeated
/// scans produce stable system prompts.
pub fn scan_agent_work_bounded(work_dir: &Path, agent_home: &Path, timeout: Duration) -> Option<Vec<DirtyCheckout>> {
    if !has_registry(agent_home) {
        return Some(Vec::new());
    }
    let work = work_dir.to_path_buf();
    let home = agent_home.to_path_buf();
    run_with_deadline(timeout, move |cancelled, deadline| {
        scan_agent_work_inner(&work, &home, &cancelled, deadline)
    })
    .flatten()
}

fn scan_agent_work_inner(
    work_dir: &Path,
    agent_home: &Path,
    cancelled: &AtomicBool,
    deadline: Instant,
) -> Option<Vec<DirtyCheckout>> {
    let Ok(meta) = fs::symlink_metadata(work_dir) else {
        return Some(Vec::new());
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Some(Vec::new());
    }

    let registered = read_registered_checkouts(work_dir, agent_home);
    if registered.is_empty() {
        return Some(Vec::new());
    }

    // Match `ignore::WalkBuilder::new(dir)` as invoked by `fragment sync --dir <path>`
    // from the agent's working directory (`work_dir`): `WalkBuilder` anchors global
    // Git excludes at the process working directory (`GitignoreBuilder::new(cwd)`),
    // not at the checkout's Git root.
    let global_excludes_path = resolve_global_excludes_path(agent_home, work_dir);
    let global_git = match read_regular_file_nonblocking(&global_excludes_path, MAX_IGNORE_BYTES, false) {
        Some(bytes) => build_gitignore_from_bytes(work_dir, &global_excludes_path, &bytes),
        None => Gitignore::empty(),
    };

    let mut out = Vec::new();
    let mut hash_budget = MAX_HASH_BYTES;

    for dir in registered {
        if deadline_exceeded(cancelled, deadline) {
            return None;
        }
        if !has_journal(&dir) {
            continue;
        }
        match inspect_checkout(
            &dir,
            work_dir,
            agent_home,
            &global_git,
            &mut hash_budget,
            cancelled,
            deadline,
        ) {
            CheckoutOutcome::Dirty(dirty) => out.push(dirty),
            CheckoutOutcome::Clean => {}
            CheckoutOutcome::Aborted => return None,
        }
    }

    out.sort_by(|a, b| a.display_path.cmp(&b.display_path).then_with(|| a.path.cmp(&b.path)));
    Some(out)
}

fn read_registered_checkouts(work_dir: &Path, agent_home: &Path) -> Vec<PathBuf> {
    let frag_dir = agent_home.join(".fragment");
    let Ok(frag_md) = fs::symlink_metadata(&frag_dir) else {
        return Vec::new();
    };
    if frag_md.file_type().is_symlink() || !frag_md.is_dir() {
        return Vec::new();
    }
    let reg_path = frag_dir.join("sync-checkouts.json");
    let Some(bytes) = read_regular_file_nonblocking(&reg_path, MAX_REGISTRY_BYTES, true) else {
        return Vec::new();
    };
    let Ok(reg) = serde_json::from_slice::<CheckoutRegistry>(&bytes) else {
        return Vec::new();
    };
    if reg.schema_version != CHECKOUT_REGISTRY_VERSION {
        return Vec::new();
    }
    let canon_work = fs::canonicalize(work_dir).ok();
    let mut out = BTreeSet::new();
    for raw in reg.dirs.into_iter().take(MAX_REGISTERED_DIRS) {
        if let Some(resolved) = resolve_registered_dir(work_dir, canon_work.as_deref(), Path::new(&raw)) {
            out.insert(resolved);
        }
    }
    out.into_iter().collect()
}

/// Resolves a registered checkout path strictly under `work_dir`, rejecting
/// paths outside `work_dir`, `..` traversal, and any symlink component below
/// `work_dir`.
fn resolve_registered_dir(work_dir: &Path, canon_work: Option<&Path>, raw: &Path) -> Option<PathBuf> {
    if !raw.is_absolute() {
        return None;
    }
    let rel = raw
        .strip_prefix(work_dir)
        .ok()
        .or_else(|| canon_work.and_then(|c| raw.strip_prefix(c).ok()))?;
    let mut cur = work_dir.to_path_buf();
    let mut depth = 0usize;
    for comp in rel.components() {
        match comp {
            Component::Normal(part) => {
                cur.push(part);
                let md = fs::symlink_metadata(&cur).ok()?;
                if md.file_type().is_symlink() || !md.is_dir() {
                    return None;
                }
                depth += 1;
            }
            _ => return None,
        }
    }
    (depth > 0).then_some(cur)
}

fn has_journal(dir: &Path) -> bool {
    let frag_dir = dir.join(".fragment");
    let Ok(frag_md) = fs::symlink_metadata(&frag_dir) else {
        return false;
    };
    if frag_md.file_type().is_symlink() || !frag_md.is_dir() {
        return false;
    }
    let state_path = frag_dir.join("state.json");
    fs::symlink_metadata(state_path)
        .map(|md| !md.file_type().is_symlink() && md.is_file())
        .unwrap_or(false)
}

/// Opens `path` with `O_NONBLOCK` (and optionally `O_NOFOLLOW`) so a FIFO or
/// device node can never stall the open, verifies `fstat` reports a regular
/// file within `max_bytes`, and reads its contents.
fn read_regular_file_nonblocking(path: &Path, max_bytes: u64, no_follow: bool) -> Option<Vec<u8>> {
    let mut flags = libc::O_NONBLOCK;
    if no_follow {
        flags |= libc::O_NOFOLLOW;
    }
    let file = OpenOptions::new().read(true).custom_flags(flags).open(path).ok()?;
    let md = file.metadata().ok()?;
    if !md.file_type().is_file() || md.len() > max_bytes {
        return None;
    }
    let mut buf = Vec::with_capacity(md.len().min(64 * 1024) as usize);
    let n = file.take(max_bytes + 1).read_to_end(&mut buf).ok()?;
    if (n as u64) > max_bytes {
        return None;
    }
    Some(buf)
}

/// Returns `true` when `.fragment/sync.lock` exists and is currently exclusively
/// locked by an active `fragment sync` or `fragment sync --watch` process.
fn is_sync_locked(dir: &Path) -> bool {
    let lock_path = dir.join(".fragment").join("sync.lock");
    let Ok(file) = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&lock_path)
    else {
        return false;
    };
    if !file.metadata().is_ok_and(|md| md.file_type().is_file()) {
        return false;
    }
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        unsafe {
            libc::flock(file.as_raw_fd(), libc::LOCK_UN);
        }
        false
    } else {
        std::io::Error::last_os_error().raw_os_error() == Some(libc::EWOULDBLOCK)
    }
}

/// Same syncability rule as `cli/src/sync/scan.rs::syncable`: ignores hidden
/// files/dirs (`.fragment/`, `.git/`, `.DS_Store`, `.obsidian/`), top-level
/// `node_modules/`, editor backups/swaps, and sync's own `.conflict-` /
/// `.fragment-partial` files.
pub fn syncable(rel: &str) -> bool {
    for (depth, seg) in rel.split('/').enumerate() {
        let hidden = seg.starts_with('.');
        let modules = depth == 0 && seg == "node_modules";
        let dropping = seg.ends_with('~') || seg.starts_with("~$") || seg.ends_with(".swp");
        let ours = seg.contains(".conflict-") || seg.contains(".fragment-partial");
        if hidden || modules || dropping || ours {
            return false;
        }
    }
    true
}

fn valid_fragment_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn relative(root: &Path, path: &Path) -> String {
    let Ok(rel) = path.strip_prefix(root) else {
        return String::new();
    };
    let segments: Vec<std::borrow::Cow<'_, str>> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect();
    segments.join("/")
}

/// Resolves the agent's global Git excludes file strictly from `agent_home`
/// (and `/etc/gitconfig` as system fallback), never reading the boot process's
/// `$HOME`, `$XDG_CONFIG_HOME`, or `$GIT_CONFIG_GLOBAL`.
///
/// Order matches Git and `ignore` 0.4.34 (`gitconfig_excludes_path`):
/// 1. `<agent_home>/.gitconfig` (`core.excludesFile`)
/// 2. `<agent_home>/.config/git/config` (`core.excludesFile`)
/// 3. `/etc/gitconfig` (`core.excludesFile`)
/// 4. Fallback: `<agent_home>/.config/git/ignore`
fn resolve_global_excludes_path(agent_home: &Path, work_dir: &Path) -> PathBuf {
    resolve_global_excludes_path_with_system(agent_home, work_dir, Some(Path::new("/etc/gitconfig")))
}

fn resolve_global_excludes_path_with_system(
    agent_home: &Path,
    work_dir: &Path,
    system_gitconfig: Option<&Path>,
) -> PathBuf {
    let user_candidates = [
        agent_home.join(".gitconfig"),
        agent_home.join(".config").join("git").join("config"),
    ];
    for cfg in user_candidates.iter().map(PathBuf::as_path).chain(system_gitconfig) {
        if let Some(bytes) = read_regular_file_nonblocking(cfg, MAX_IGNORE_BYTES, false) {
            if let Some(path) = parse_excludes_file(&bytes, agent_home) {
                return if path.is_absolute() { path } else { work_dir.join(path) };
            }
        }
    }
    agent_home.join(".config").join("git").join("ignore")
}

/// Extracts Git's `[core] excludesFile` value, expanding `~` / `~/` against
/// `agent_home`. Last valid entry in `[core]` wins, matching Git.
fn parse_excludes_file(data: &[u8], agent_home: &Path) -> Option<PathBuf> {
    let text = std::str::from_utf8(data).ok()?;
    let mut in_core = false;
    let mut found: Option<PathBuf> = None;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            if let Some(end) = rest.find(']') {
                let header = rest[..end].trim();
                in_core = header.eq_ignore_ascii_case("core");
            }
            continue;
        }
        if !in_core {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("excludesfile") {
            continue;
        }
        if let Some(parsed) = parse_gitconfig_value(val) {
            if !parsed.is_empty() {
                found = Some(expand_tilde(&parsed, agent_home));
            }
        }
    }
    found
}

fn parse_gitconfig_value(raw: &str) -> Option<String> {
    let mut out = String::new();
    let mut in_quotes = false;
    let mut escaped = false;
    let mut trailing_ws = String::new();

    for ch in raw.trim_start().chars() {
        if escaped {
            match ch {
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                't' => out.push('\t'),
                'n' => out.push('\n'),
                other => {
                    out.push('\\');
                    out.push(other);
                }
            }
            escaped = false;
            continue;
        }
        if ch == '\\' {
            if !trailing_ws.is_empty() {
                out.push_str(&trailing_ws);
                trailing_ws.clear();
            }
            escaped = true;
            continue;
        }
        if ch == '"' {
            if !trailing_ws.is_empty() {
                out.push_str(&trailing_ws);
                trailing_ws.clear();
            }
            in_quotes = !in_quotes;
            continue;
        }
        if !in_quotes && (ch == '#' || ch == ';') {
            break;
        }
        if !in_quotes && ch.is_whitespace() {
            trailing_ws.push(ch);
        } else {
            if !trailing_ws.is_empty() {
                out.push_str(&trailing_ws);
                trailing_ws.clear();
            }
            out.push(ch);
        }
    }
    if in_quotes || escaped {
        return None;
    }
    Some(out)
}

fn expand_tilde(raw: &str, agent_home: &Path) -> PathBuf {
    if raw == "~" {
        agent_home.to_path_buf()
    } else if let Some(rest) = raw.strip_prefix("~/") {
        agent_home.join(rest)
    } else {
        PathBuf::from(raw)
    }
}

struct IgnoreLevel {
    has_git: bool,
    ignore: Gitignore,
    git_ignore: Gitignore,
    git_exclude: Gitignore,
}

fn build_gitignore_from_bytes(root: &Path, source_path: &Path, bytes: &[u8]) -> Gitignore {
    let text = String::from_utf8_lossy(bytes);
    let mut builder = GitignoreBuilder::new(root);
    for (i, line) in text.lines().enumerate() {
        let line = if i == 0 {
            line.trim_start_matches('\u{feff}')
        } else {
            line
        };
        let _ = builder.add_line(Some(source_path.to_path_buf()), line);
    }
    builder.build().unwrap_or_else(|_| Gitignore::empty())
}

fn load_gitignore_file(root: &Path, path: &Path) -> Gitignore {
    match read_regular_file_nonblocking(path, MAX_IGNORE_BYTES, false) {
        Some(bytes) => build_gitignore_from_bytes(root, path, &bytes),
        None => Gitignore::empty(),
    }
}

fn resolve_git_commondir(dir: &Path, git_meta: Option<&fs::Metadata>) -> Option<PathBuf> {
    let meta = git_meta?;
    let git_path = dir.join(".git");
    if meta.is_dir() {
        return Some(git_path);
    }
    if !meta.is_file() {
        return None;
    }
    let bytes = read_regular_file_nonblocking(&git_path, MAX_IGNORE_BYTES, false)?;
    let text = String::from_utf8_lossy(&bytes);
    let first_line = text.lines().next()?;
    let raw = first_line.strip_prefix("gitdir: ")?.trim();
    if raw.is_empty() {
        return None;
    }
    let real_git_dir = {
        let p = PathBuf::from(raw);
        if p.is_absolute() { p } else { dir.join(p) }
    };
    let commondir_path = real_git_dir.join("commondir");
    if let Some(cd_bytes) = read_regular_file_nonblocking(&commondir_path, MAX_IGNORE_BYTES, false) {
        let cd_text = String::from_utf8_lossy(&cd_bytes);
        if let Some(line) = cd_text.lines().next().map(str::trim).filter(|l| !l.is_empty()) {
            let p = PathBuf::from(line);
            return Some(if p.is_absolute() { p } else { real_git_dir.join(p) });
        }
    }
    Some(real_git_dir)
}

fn load_ignore_level(dir: &Path) -> IgnoreLevel {
    let git_meta = fs::metadata(dir.join(".git")).ok();
    let has_git_dir_or_file = git_meta.as_ref().is_some_and(|m| m.is_dir() || m.is_file());
    let has_jj = fs::symlink_metadata(dir.join(".jj")).is_ok();
    let has_git = has_git_dir_or_file || has_jj;

    let ignore = load_gitignore_file(dir, &dir.join(".ignore"));
    let git_ignore = load_gitignore_file(dir, &dir.join(".gitignore"));
    let git_exclude = if has_git_dir_or_file {
        resolve_git_commondir(dir, git_meta.as_ref())
            .map(|gd| load_gitignore_file(dir, &gd.join("info/exclude")))
            .unwrap_or_else(Gitignore::empty)
    } else {
        Gitignore::empty()
    };

    IgnoreLevel {
        has_git,
        ignore,
        git_ignore,
        git_exclude,
    }
}

/// Same ignore precedence as `cli/src/sync/scan.rs::walk` (`ignore` 0.4.34 with
/// `require_git(true)`): `.ignore` > `.gitignore` (up to VCS root) >
/// `.git/info/exclude` (at VCS root) > agent's global Git excludes (only when
/// inside a Git/JJ repository).
fn is_ignored(levels: &[IgnoreLevel], global_git: &Gitignore, path: &Path, is_dir: bool) -> bool {
    let any_git = levels.iter().any(|l| l.has_git);
    let mut m_ignore = Match::None;
    let mut m_gi = Match::None;
    let mut m_gi_exclude = Match::None;
    let mut saw_git = false;

    for level in levels.iter().rev() {
        if m_ignore.is_none() {
            m_ignore = level.ignore.matched(path, is_dir);
        }
        if any_git && !saw_git && m_gi.is_none() {
            m_gi = level.git_ignore.matched(path, is_dir);
        }
        if any_git && !saw_git && m_gi_exclude.is_none() {
            m_gi_exclude = level.git_exclude.matched(path, is_dir);
        }
        saw_git = saw_git || level.has_git;
    }

    let m_global = if any_git {
        global_git.matched(path, is_dir)
    } else {
        Match::None
    };

    m_ignore.or(m_gi).or(m_gi_exclude).or(m_global).is_ignore()
}

enum CheckoutOutcome {
    Dirty(DirtyCheckout),
    Clean,
    Aborted,
}

struct WalkState<'a> {
    root: &'a Path,
    state: &'a JournalState,
    global_git: &'a Gitignore,
    levels: Vec<IgnoreLevel>,
    seen: HashSet<String>,
    changed_paths: Vec<String>,
    scanned_files: usize,
    scanned_dirs: usize,
    hash_budget: &'a mut u64,
    cancelled: &'a AtomicBool,
    deadline: Instant,
    aborted: bool,
}

fn walk_dir(ws: &mut WalkState<'_>, current: &Path, depth: usize) {
    if ws.aborted
        || ws.scanned_files >= MAX_FOLDER_FILES
        || ws.scanned_dirs >= MAX_FOLDER_DIRS
        || depth >= MAX_WALK_DEPTH
    {
        return;
    }
    if deadline_exceeded(ws.cancelled, ws.deadline) {
        ws.aborted = true;
        return;
    }
    ws.scanned_dirs += 1;

    let Ok(read) = fs::read_dir(current) else {
        return;
    };
    let mut entries: Vec<PathBuf> = read.flatten().map(|e| e.path()).collect();
    entries.sort();

    for path in entries {
        if ws.aborted || ws.scanned_files >= MAX_FOLDER_FILES {
            return;
        }
        if deadline_exceeded(ws.cancelled, ws.deadline) {
            ws.aborted = true;
            return;
        }
        let Ok(md) = fs::symlink_metadata(&path) else {
            continue;
        };
        if md.file_type().is_symlink() {
            continue;
        }
        let is_dir = md.is_dir();
        let is_file = md.is_file();
        if !is_dir && !is_file {
            continue;
        }
        let rel = relative(ws.root, &path);
        if rel.is_empty() || !syncable(&rel) {
            continue;
        }
        if is_ignored(&ws.levels, ws.global_git, &path, is_dir) {
            continue;
        }
        if is_dir {
            let level = load_ignore_level(&path);
            ws.levels.push(level);
            walk_dir(ws, &path, depth + 1);
            ws.levels.pop();
            continue;
        }
        if path.to_str().is_none() {
            continue;
        }
        ws.scanned_files += 1;

        if let Some(tracked) = ws.state.files.get(&rel) {
            ws.seen.insert(rel.clone());
            let size = md.len();
            let mtime_ns = md
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos() as i128)
                .unwrap_or(0);
            if size != tracked.size {
                ws.changed_paths.push(rel);
            } else if mtime_ns != tracked.mtime_ns && size <= *ws.hash_budget {
                *ws.hash_budget -= size;
                if let Ok(actual_sha) = stream_sha256(&path, size) {
                    if actual_sha != tracked.sha256 {
                        ws.changed_paths.push(rel);
                    }
                }
            }
        } else {
            ws.changed_paths.push(rel);
        }
    }
}

fn inspect_checkout(
    dir: &Path,
    work_dir: &Path,
    agent_home: &Path,
    global_git: &Gitignore,
    hash_budget: &mut u64,
    cancelled: &AtomicBool,
    deadline: Instant,
) -> CheckoutOutcome {
    if deadline_exceeded(cancelled, deadline) {
        return CheckoutOutcome::Aborted;
    }
    if is_sync_locked(dir) {
        return CheckoutOutcome::Clean;
    }
    let state_path = dir.join(".fragment").join("state.json");
    let Some(bytes) = read_regular_file_nonblocking(&state_path, MAX_STATE_BYTES, true) else {
        return CheckoutOutcome::Clean;
    };
    let Ok(state) = serde_json::from_slice::<JournalState>(&bytes) else {
        return CheckoutOutcome::Clean;
    };
    if state.schema_version != 3 || !valid_fragment_name(&state.name) {
        return CheckoutOutcome::Clean;
    }

    // Load ignore files for every ancestor from filesystem root down to `dir`.
    let mut ancestors: Vec<&Path> = dir.ancestors().collect();
    ancestors.reverse();
    let mut levels = Vec::with_capacity(ancestors.len());
    for anc in ancestors {
        if deadline_exceeded(cancelled, deadline) {
            return CheckoutOutcome::Aborted;
        }
        levels.push(load_ignore_level(anc));
    }

    let mut ws = WalkState {
        root: dir,
        state: &state,
        global_git,
        levels,
        seen: HashSet::new(),
        changed_paths: Vec::new(),
        scanned_files: 0,
        scanned_dirs: 0,
        hash_budget,
        cancelled,
        deadline,
        aborted: false,
    };
    walk_dir(&mut ws, dir, 0);
    if ws.aborted {
        return CheckoutOutcome::Aborted;
    }

    // Check tracked files that were deleted locally (verify NotFound so a file
    // cap never produces false deletion warnings).
    for tracked_path in state.files.keys() {
        if deadline_exceeded(cancelled, deadline) {
            return CheckoutOutcome::Aborted;
        }
        if !syncable(tracked_path) || ws.seen.contains(tracked_path) {
            continue;
        }
        let full = dir.join(tracked_path);
        if matches!(fs::symlink_metadata(full), Err(e) if e.kind() == ErrorKind::NotFound) {
            ws.changed_paths.push(tracked_path.clone());
        }
    }

    if ws.changed_paths.is_empty() {
        return CheckoutOutcome::Clean;
    }

    ws.changed_paths.sort();
    let changed = ws.changed_paths.len();
    let sample: Vec<String> = ws
        .changed_paths
        .into_iter()
        .take(MAX_SAMPLES)
        .map(|p| sanitize_snippet(&p, MAX_SAMPLE_CHARS))
        .collect();

    CheckoutOutcome::Dirty(DirtyCheckout {
        path: dir.to_path_buf(),
        display_path: format_display_path(dir, work_dir, agent_home),
        fragment: state.name,
        changed,
        sample,
    })
}

fn stream_sha256(path: &Path, expected_size: u64) -> std::io::Result<String> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !f.metadata()?.file_type().is_file() {
        return Err(std::io::Error::new(ErrorKind::InvalidInput, "not a regular file"));
    }
    let mut reader = f.take(expected_size.saturating_add(1));
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

fn format_display_path(dir: &Path, work_dir: &Path, agent_home: &Path) -> String {
    let raw = if let Ok(rel) = dir.strip_prefix(agent_home) {
        format!("~/{}", rel.to_string_lossy().replace('\\', "/"))
    } else if let Ok(rel) = dir.strip_prefix(work_dir) {
        format!("./{}", rel.to_string_lossy().replace('\\', "/"))
    } else {
        dir.display().to_string()
    };
    sanitize_snippet(&raw, 160)
}

fn sanitize_snippet(s: &str, max_chars: usize) -> String {
    let cleaned: String = s
        .chars()
        .filter(|c| !c.is_control())
        .take(max_chars)
        .collect();
    cleaned.replace("${", "$ {")
}

/// Quotes a literal shell argument so Bash evaluates it to the exact input string,
/// while never emitting `${` (split across adjacent single-quoted strings as `$''{`
/// so prompt template interpolation cannot touch it) or raw control characters.
fn shell_literal(s: &str) -> String {
    if !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-'))
    {
        return s.to_string();
    }
    if s.chars().any(|c| c.is_control()) {
        // ANSI-C quoting ($'...') keeps control characters printable while remaining exact in Bash.
        let mut out = String::from("$'");
        for ch in s.chars() {
            match ch {
                '\\' => out.push_str("\\\\"),
                '\'' => out.push_str("\\'"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                '$' => out.push_str("\\x24"),
                c if c.is_control() => {
                    for b in c.to_string().as_bytes() {
                        out.push_str(&format!("\\x{b:02x}"));
                    }
                }
                c => out.push(c),
            }
        }
        out.push('\'');
        return out;
    }
    // Single-quote the literal; escape `'` as `'\''` and split `${` as `$''{` so Bash
    // reconstructs the exact original bytes without the prompt ever containing `${`.
    let escaped = s.replace('\'', "'\\''").replace("${", "$''{");
    format!("'{escaped}'")
}

/// Formats a filesystem path as a Bash `--dir` argument. Never wraps a leading `~/`
/// inside quotes (which would disable tilde expansion in Bash).
fn shell_path_arg(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if raw == "~" {
        "~".to_string()
    } else if let Some(rest) = raw.strip_prefix("~/") {
        format!("~/{}", shell_literal(rest))
    } else {
        shell_literal(&raw)
    }
}

/// Formats the unsynced-checkout prompt notice for `hermes::told`.
/// Empty when no synced folders have local edits (zero prompt overhead).
pub fn told_unsynced(dirty: &[DirtyCheckout]) -> String {
    if dirty.is_empty() {
        return String::new();
    }
    let mut items: Vec<String> = dirty
        .iter()
        .take(MAX_REPORTED)
        .map(|d| {
            let noun = if d.changed == 1 { "local change" } else { "local changes" };
            let disp = sanitize_snippet(&d.display_path, 160);
            let detail = if d.sample.is_empty() {
                String::new()
            } else {
                let cleaned: Vec<String> = d
                    .sample
                    .iter()
                    .map(|s| sanitize_snippet(s, MAX_SAMPLE_CHARS))
                    .collect();
                format!(" ({})", cleaned.join(", "))
            };
            let arg = shell_path_arg(&d.path);
            format!(
                "{} [{}: {} {}{} — run `fragment sync {} --dir {}` to publish]",
                disp, d.fragment, d.changed, noun, detail, d.fragment, arg
            )
        })
        .collect();
    if dirty.len() > MAX_REPORTED {
        items.push(format!("+{} more", dirty.len() - MAX_REPORTED));
    }
    format!(
        "Unsynced local fragment folders on disk (edits here are NOT on main or in search yet): {}. Never report a brain or fragment as updated until `fragment write` or `fragment sync` succeeds.",
        items.join("; ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::{CString, OsString};
    use std::fs::File;
    use std::sync::Mutex;
    use std::time::{SystemTime, UNIX_EPOCH};

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn tmp_work(label: &str) -> PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("fragment-dirty-{label}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(dir.join("home/brains")).unwrap();
        dir
    }

    fn scan(work: &Path) -> Vec<DirtyCheckout> {
        scan_agent_work_bounded(work, &work.join("home"), SCAN_TIMEOUT).expect("test scan must finish before deadline")
    }

    fn mkfifo(path: &Path) {
        let c = CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
        let rc = unsafe { libc::mkfifo(c.as_ptr(), 0o600) };
        assert_eq!(rc, 0, "mkfifo({}) failed: {}", path.display(), std::io::Error::last_os_error());
    }

    struct EnvGuard {
        saved: Vec<(&'static str, Option<OsString>)>,
    }

    impl EnvGuard {
        fn set(vars: &[(&'static str, Option<&Path>)]) -> Self {
            let mut saved = Vec::with_capacity(vars.len());
            for (k, v) in vars {
                saved.push((*k, std::env::var_os(k)));
                match v {
                    Some(p) => std::env::set_var(k, p),
                    None => std::env::remove_var(k),
                }
            }
            Self { saved }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            for (k, v) in self.saved.drain(..).rev() {
                match v {
                    Some(val) => std::env::set_var(k, val),
                    None => std::env::remove_var(k),
                }
            }
        }
    }

    fn register_in(home: &Path, dirs: &[&Path]) {
        let meta = home.join(".fragment");
        fs::create_dir_all(&meta).unwrap();
        let reg_path = meta.join("sync-checkouts.json");
        let mut list: Vec<String> = fs::read(&reg_path)
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .and_then(|v| v["dirs"].as_array().cloned())
            .map(|a| a.into_iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        for d in dirs {
            let p = fs::canonicalize(d).unwrap_or_else(|_| d.to_path_buf()).to_str().unwrap().to_string();
            if !list.contains(&p) {
                list.push(p);
            }
        }
        let body = serde_json::json!({ "schemaVersion": 1, "dirs": list });
        fs::write(&reg_path, serde_json::to_vec(&body).unwrap()).unwrap();
    }

    fn write_tracked(checkout: &Path, name: &str, files: &[(&str, &[u8])]) {
        let mut entries = serde_json::Map::new();
        for (rel, bytes) in files {
            let full = checkout.join(rel);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(&full, bytes).unwrap();
            let md = fs::metadata(&full).unwrap();
            let mtime_ns = md
                .modified()
                .unwrap()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos() as i128;
            entries.insert(
                (*rel).to_string(),
                serde_json::json!({
                    "sha256": hex(&Sha256::digest(bytes)),
                    "size": md.len(),
                    "mtime_ns": mtime_ns,
                    "commit": "abc123",
                }),
            );
        }
        let state_dir = checkout.join(".fragment");
        fs::create_dir_all(&state_dir).unwrap();
        let state = serde_json::json!({
            "schemaVersion": 3,
            "name": name,
            "files": entries,
        });
        fs::write(state_dir.join("state.json"), serde_json::to_vec(&state).unwrap()).unwrap();
        // Register the checkout under `<work>/home/.fragment/sync-checkouts.json` matching `fragment sync`.
        if let Some(work_root) = checkout.ancestors().find(|a| {
            a.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("fragment-dirty-"))
        }) {
            register_in(&work_root.join("home"), &[checkout]);
        }
    }

    #[test]
    fn clean_checkout_produces_no_warning() {
        let work = tmp_work("clean");
        let brain = work.join("home/brains/exec-meta-brain");
        write_tracked(&brain, "exec-meta-brain--99br", &[("executive/wiki/commercial-summary.md", b"15% discount")]);
        assert!(scan(&work).is_empty());
        assert!(told_unsynced(&[]).is_empty());
        fs::remove_dir_all(&work).ok();
    }

    #[test]
    fn detects_modified_added_and_deleted_files() {
        let work = tmp_work("dirty");
        let brain = work.join("home/brains/exec-meta-brain");
        write_tracked(
            &brain,
            "exec-meta-brain--99br",
            &[
                ("executive/wiki/commercial-summary.md", b"15% discount"),
                ("executive/wiki/old.md", b"old"),
            ],
        );

        // Modified file (different size)
        fs::write(brain.join("executive/wiki/commercial-summary.md"), b"22% discount signed off by Maya Lin").unwrap();
        let found = scan(&work);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].display_path, "~/brains/exec-meta-brain");
        assert_eq!(found[0].fragment, "exec-meta-brain--99br");
        assert_eq!(found[0].changed, 1);
        assert_eq!(found[0].sample, vec!["executive/wiki/commercial-summary.md"]);

        let notice = told_unsynced(&found);
        let expected_dir = shell_path_arg(&brain);
        assert!(
            notice.contains("NOT on main or in search yet")
                && notice.contains("~/brains/exec-meta-brain")
                && notice.contains(&format!("fragment sync exec-meta-brain--99br --dir {expected_dir}"))
                && notice.contains("executive/wiki/commercial-summary.md"),
            "{notice}"
        );

        // Added + deleted files also counted; hidden/conflict files ignored
        fs::write(brain.join("executive/wiki/new-note.md"), b"new").unwrap();
        fs::remove_file(brain.join("executive/wiki/old.md")).unwrap();
        fs::write(brain.join(".DS_Store"), b"ignored").unwrap();
        fs::write(brain.join("executive/wiki/a.conflict-123.md"), b"ignored").unwrap();

        let found = scan(&work);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].changed, 3);
        fs::remove_dir_all(&work).ok();
    }

    #[test]
    fn same_size_edit_detected_and_touch_without_change_ignored() {
        let work = tmp_work("same-size");
        let brain = work.join("exec-meta-brain");
        write_tracked(&brain, "exec-meta-brain--99br", &[("a.md", b"15% off")]);

        // Rewrite identical bytes with a forced stale mtime_ns in state.json -> clean!
        let state_path = brain.join(".fragment/state.json");
        let mut v: serde_json::Value = serde_json::from_slice(&fs::read(&state_path).unwrap()).unwrap();
        v["files"]["a.md"]["mtime_ns"] = serde_json::json!(1);
        fs::write(&state_path, serde_json::to_vec(&v).unwrap()).unwrap();
        assert!(scan(&work).is_empty(), "same bytes with different mtime is clean");

        // Rewrite different bytes of the exact same length -> dirty!
        fs::write(brain.join("a.md"), b"22% off").unwrap();
        let found = scan(&work);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].display_path, "./exec-meta-brain");
        assert_eq!(found[0].changed, 1);
        fs::remove_dir_all(&work).ok();
    }

    #[test]
    fn skips_active_sync_watch_lock() {
        let work = tmp_work("locked");
        let brain = work.join("home/brains/watched");
        write_tracked(&brain, "watched--ab12", &[("a.md", b"before")]);
        fs::write(brain.join("a.md"), b"after edit").unwrap();

        let lock_file = File::create(brain.join(".fragment/sync.lock")).unwrap();
        let rc = unsafe { libc::flock(lock_file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        assert_eq!(rc, 0);

        assert!(scan(&work).is_empty(), "actively watched folder is skipped");

        drop(lock_file);
        assert_eq!(scan(&work).len(), 1, "once unlocked, dirty edit is surfaced");
        fs::remove_dir_all(&work).ok();
    }

    #[test]
    fn git_root_detects_publishable_new_page_while_ignoring_gitignored_artifacts() {
        let work = tmp_work("git-root");
        let app = work.join("home/my-brain");
        write_tracked(&app, "my-brain--cd34", &[("wiki/index.md", b"# Index\n")]);
        fs::create_dir_all(app.join(".git")).unwrap();
        fs::write(app.join(".gitignore"), b"dist/\n*.log\n").unwrap();

        // Ignored artifacts alone stay clean.
        fs::create_dir_all(app.join("dist")).unwrap();
        fs::write(app.join("dist/bundle.js"), b"build output").unwrap();
        fs::write(app.join("debug.log"), b"trace").unwrap();
        assert!(scan(&work).is_empty(), "gitignored artifacts at git root stay clean");

        // A publishable new page alongside those ignored artifacts IS caught!
        fs::write(app.join("wiki/new-page.md"), b"# New Page\n").unwrap();
        let found = scan(&work);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].changed, 1);
        assert_eq!(found[0].sample, vec!["wiki/new-page.md"]);

        fs::remove_dir_all(&work).ok();
    }

    #[test]
    fn nested_checkout_below_git_root_honors_parent_gitignore_and_catches_new_page() {
        let work = tmp_work("git-nested");
        let repo = work.join("home/monorepo");
        let brain = repo.join("ops-brain");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::write(repo.join(".gitignore"), b"build/\n*.tmp\n").unwrap();
        write_tracked(&brain, "ops-brain--ef56", &[("wiki/index.md", b"# Ops\n")]);

        // Artifacts excluded by the parent repository's .gitignore stay clean.
        fs::create_dir_all(brain.join("build")).unwrap();
        fs::write(brain.join("build/out.js"), b"generated").unwrap();
        fs::write(brain.join("scratch.tmp"), b"temp").unwrap();
        assert!(
            scan(&work).is_empty(),
            "parent .gitignore exclusions must apply to nested checkouts"
        );

        // A publishable new page inside the nested checkout IS caught!
        fs::write(brain.join("wiki/runbook.md"), b"# Runbook\n").unwrap();
        let found = scan(&work);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].changed, 1);
        assert_eq!(found[0].sample, vec!["wiki/runbook.md"]);

        fs::remove_dir_all(&work).ok();
    }

    #[test]
    fn global_gitignore_resolves_against_agent_home_not_boot_home() {
        let _lock = ENV_LOCK.lock().unwrap();
        let boot_home = tmp_work("boot-home");
        let work = tmp_work("agent-global");
        let agent_home = work.join("home");

        // Boot's home ignores `*.bootonly`, NOT `*.log`.
        fs::create_dir_all(boot_home.join(".config/git")).unwrap();
        fs::write(boot_home.join(".config/git/ignore"), b"*.bootonly\n").unwrap();
        let _env = EnvGuard::set(&[
            ("HOME", Some(&boot_home)),
            ("XDG_CONFIG_HOME", Some(&boot_home.join(".config"))),
            ("GIT_CONFIG_GLOBAL", Some(&boot_home.join(".gitconfig"))),
        ]);

        // Agent's home ignores `*.log` via default `~/.config/git/ignore`.
        fs::create_dir_all(agent_home.join(".config/git")).unwrap();
        fs::write(agent_home.join(".config/git/ignore"), b"*.log\n").unwrap();

        // Git-backed brain checkout under the agent's home.
        let brain = agent_home.join("brains/ops");
        fs::create_dir_all(brain.join(".git")).unwrap();
        write_tracked(&brain, "ops--12ab", &[("wiki/index.md", b"# Ops\n")]);

        // `*.log` is excluded by the agent's global ignore -> stays clean even though boot's HOME lacks it.
        fs::write(brain.join("debug.log"), b"trace line\n").unwrap();
        assert!(
            scan(&work).is_empty(),
            "agent's ~/.config/git/ignore must exclude *.log in Git-backed checkouts"
        );

        // `*.bootonly` is only in boot's HOME, NOT the agent's -> must still be reported as unsynced!
        fs::write(brain.join("note.bootonly"), b"unsynced\n").unwrap();
        let found = scan(&work);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].sample, vec!["note.bootonly"]);

        // Clean up `note.bootonly` and verify a non-Git checkout does NOT apply global Git excludes
        // (matching `fragment sync`'s `require_git(true)` behavior).
        fs::remove_file(brain.join("note.bootonly")).unwrap();
        let plain = agent_home.join("brains/plain-no-git");
        write_tracked(&plain, "plain--34cd", &[("wiki/index.md", b"# Plain\n")]);
        fs::write(plain.join("plain.log"), b"syncable outside git\n").unwrap();
        let found = scan(&work);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].fragment, "plain--34cd");
        assert_eq!(found[0].sample, vec!["plain.log"]);

        fs::remove_dir_all(&work).ok();
        fs::remove_dir_all(&boot_home).ok();
    }

    #[test]
    fn agent_gitconfig_core_excludesfile_and_tilde_expansion() {
        let work = tmp_work("agent-gitconfig");
        let agent_home = work.join("home");

        // 1. `<agent_home>/.config/git/config` sets core.excludesFile with `~/...`
        fs::create_dir_all(agent_home.join(".config/git")).unwrap();
        fs::write(
            agent_home.join(".config/git/config"),
            b"[core]\n\texcludesFile = \"~/custom ignores/xdg.ignore\"\n",
        )
        .unwrap();
        fs::create_dir_all(agent_home.join("custom ignores")).unwrap();
        fs::write(agent_home.join("custom ignores/xdg.ignore"), b"*.xdg\n").unwrap();

        let brain = agent_home.join("brains/wiki");
        fs::create_dir_all(brain.join(".git")).unwrap();
        write_tracked(&brain, "wiki--56ef", &[("index.md", b"# Wiki\n")]);
        fs::write(brain.join("scratch.xdg"), b"ignored by xdg config\n").unwrap();
        assert!(scan(&work).is_empty(), "~/.config/git/config core.excludesFile must apply");

        // 2. `<agent_home>/.gitconfig` takes precedence over `<agent_home>/.config/git/config`
        fs::write(
            agent_home.join(".gitconfig"),
            b"[other]\n\texcludesFile = ~/wrong\n[Core]\n\texcludesfile = ~/.global-ignore # comment\n",
        )
        .unwrap();
        fs::write(agent_home.join(".global-ignore"), b"*.glob\n").unwrap();
        fs::write(brain.join("scratch.glob"), b"ignored by .gitconfig\n").unwrap();

        // `.gitconfig` overrides `.config/git/config`, so `*.glob` is ignored while `scratch.xdg` is now dirty!
        let found = scan(&work);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].sample, vec!["scratch.xdg"]);

        // 3. Repo `.gitignore` whitelist overrides global exclude.
        fs::remove_file(brain.join("scratch.xdg")).unwrap();
        fs::write(brain.join(".gitignore"), b"!keep.glob\n").unwrap();
        fs::write(brain.join("keep.glob"), b"explicitly unignored\n").unwrap();
        let found = scan(&work);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].sample, vec!["keep.glob"]);

        fs::remove_dir_all(&work).ok();
    }

    /// Walks `dir` with the exact `ignore::WalkBuilder` configuration used by
    /// `cli/src/sync/scan.rs::walk` when invoked via `fragment sync --dir <dir>`
    /// from `cwd` (the agent's work directory).
    fn cli_walk_files(dir: &Path, cwd: &Path) -> Vec<String> {
        let root = dir.to_path_buf();
        let mut w = ignore::WalkBuilder::new(dir);
        // `cli/src/sync/scan.rs::walk` leaves `current_dir` unset so `WalkBuilder`
        // resolves `global_gitignores_relative_to` from `std::env::current_dir()`.
        // Setting `.current_dir(cwd)` populates the exact same field without
        // mutating process-wide cwd across parallel test threads.
        w.hidden(false)
            .git_ignore(true)
            .git_global(true)
            .git_exclude(true)
            .parents(true)
            .current_dir(cwd);
        w.filter_entry(move |e| e.depth() == 0 || syncable(&relative(&root, e.path())));
        let mut files: Vec<String> = w
            .build()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
            .map(|e| relative(dir, e.path()))
            .filter(|rel| !rel.is_empty())
            .collect();
        files.sort();
        files
    }

    #[test]
    fn global_gitignore_anchored_patterns_match_cli_walker_from_work_dir() {
        let _lock = ENV_LOCK.lock().unwrap();
        let work = tmp_work("global-anchor-parity");
        let agent_home = work.join("home");
        let brain = agent_home.join("brains/ops");
        fs::create_dir_all(brain.join(".git")).unwrap();
        fs::create_dir_all(agent_home.join(".config/git")).unwrap();

        let no_sys_gitconfig = work.join("no-system-gitconfig");
        let _env = EnvGuard::set(&[
            ("HOME", Some(&agent_home)),
            ("XDG_CONFIG_HOME", None),
            ("GIT_CONFIG_GLOBAL", None),
            ("GIT_CONFIG_SYSTEM", Some(&no_sys_gitconfig)),
        ]);

        write_tracked(&brain, "ops--12ab", &[("wiki/index.md", b"# Ops\n")]);

        // 1. `/draft.md` in the agent's global ignore is anchored at `work_dir` (the cwd
        //    where `fragment sync --dir <checkout>` runs), NOT at the checkout's Git root.
        //    A new `draft.md` in `home/brains/ops` must therefore be included by both the
        //    CLI walker and the boot detector, while unanchored `*.log` is excluded by both.
        fs::write(agent_home.join(".config/git/ignore"), b"/draft.md\n*.log\n").unwrap();
        fs::write(brain.join("draft.md"), b"# Draft\n").unwrap();
        fs::write(brain.join("debug.log"), b"trace\n").unwrap();

        assert_eq!(
            cli_walk_files(&brain, &work),
            vec!["draft.md", "wiki/index.md"],
            "CLI walker from work_dir must include draft.md and ignore *.log"
        );
        let found = scan(&work);
        assert_eq!(found.len(), 1, "boot detector must warn about draft.md");
        assert_eq!(found[0].changed, 1);
        assert_eq!(found[0].sample, vec!["draft.md"]);

        // 2. A work-dir-anchored pattern (`/home/brains/ops/draft.md`) matches the
        //    checkout's `draft.md` from `work_dir`, so both the CLI walker and the
        //    boot detector must exclude it.
        fs::write(
            agent_home.join(".config/git/ignore"),
            b"/home/brains/ops/draft.md\n*.log\n",
        )
        .unwrap();

        assert_eq!(
            cli_walk_files(&brain, &work),
            vec!["wiki/index.md"],
            "CLI walker from work_dir must ignore /home/brains/ops/draft.md and *.log"
        );
        assert!(
            scan(&work).is_empty(),
            "boot detector must match CLI walker and ignore /home/brains/ops/draft.md"
        );

        fs::remove_dir_all(&work).ok();
    }

    #[test]
    fn fifo_ignore_and_gitconfig_files_never_stall_scan() {
        let work = tmp_work("fifo-ignore");
        let agent_home = work.join("home");
        let brain = agent_home.join("brains/fifo-brain");
        fs::create_dir_all(brain.join(".git/info")).unwrap();
        fs::create_dir_all(agent_home.join(".config/git")).unwrap();
        write_tracked(&brain, "fifo-brain--78ab", &[("wiki/index.md", b"# FIFO\n")]);

        // Named pipes with NO writer at every ignore/config location:
        mkfifo(&brain.join(".gitignore"));
        mkfifo(&brain.join(".ignore"));
        mkfifo(&brain.join(".git/info/exclude"));
        mkfifo(&agent_home.join(".gitconfig"));
        mkfifo(&agent_home.join(".config/git/ignore"));

        fs::write(brain.join("wiki/edited.md"), b"new page\n").unwrap();

        let started = Instant::now();
        let found = scan_agent_work_bounded(&work, &agent_home, Duration::from_millis(500))
            .expect("non-regular ignore FIFOs must be skipped promptly without timing out");
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "scan with FIFO ignore files took {:?}",
            started.elapsed()
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].sample, vec!["wiki/edited.md"]);

        fs::remove_dir_all(&work).ok();
    }

    #[test]
    fn deadline_abandons_blocking_fifo_promptly() {
        let work = tmp_work("fifo-deadline");
        let stall_fifo = work.join("stall.fifo");
        mkfifo(&stall_fifo);

        let worker_fifo = stall_fifo.clone();
        let started = Instant::now();
        let res = run_with_deadline(Duration::from_millis(120), move |_cancelled, _deadline| {
            // Blocking open on a FIFO with no writer simulates an uninterruptible metadata/open stall.
            let _ = File::open(&worker_fifo);
            42usize
        });
        let elapsed = started.elapsed();

        // Unblock the worker thread cleanly by opening the write end now that the deadline fired.
        let _unblock = OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(&stall_fifo);

        assert_eq!(res, None, "stalled scan must be abandoned at the deadline");
        assert!(
            elapsed < Duration::from_secs(1),
            "deadline abandonment took too long: {elapsed:?}"
        );

        fs::remove_dir_all(&work).ok();
    }

    fn extract_dir_arg(notice: &str) -> &str {
        let after = notice.split("--dir ").nth(1).expect("missing --dir in notice");
        after.split("` to publish").next().expect("missing closing backtick")
    }

    fn eval_bash_arg(arg: &str, home: &Path) -> PathBuf {
        let out = std::process::Command::new("bash")
            .args(["-c", &format!("printf '%s' {arg}")])
            .env("HOME", home)
            .output()
            .expect("bash must run");
        assert!(out.status.success(), "bash failed: {}", String::from_utf8_lossy(&out.stderr));
        PathBuf::from(String::from_utf8(out.stdout).expect("utf-8 path"))
    }

    #[test]
    fn command_dir_arg_resolves_spaced_home_relative_template_and_long_paths_in_bash() {
        let work = tmp_work("paths");
        let home = work.join("home");

        // 1. Spaced path with `${bad}` and single quote under home:
        let spaced = home.join("my brains").join("o'connor ${bad}");
        write_tracked(&spaced, "exec-meta-brain--99br", &[("wiki/${x}.md", b"v1")]);
        fs::write(spaced.join("wiki/${x}.md"), b"v2 edited").unwrap();

        // 2. >160-character path under home (display_path truncates, command arg stays full!):
        let long_name = format!("very-long-brain-dir-{}", "a".repeat(165));
        let long_dir = home.join("brains").join(&long_name);
        write_tracked(&long_dir, "long-brain--12ab", &[("a.md", b"v1")]);
        fs::write(long_dir.join("a.md"), b"v2 edited").unwrap();

        let found = scan(&work);
        assert_eq!(found.len(), 2);

        for item in &found {
            let notice = told_unsynced(std::slice::from_ref(item));
            assert!(!notice.contains("${"), "template syntax must be escaped: {notice}");
            let dir_arg = extract_dir_arg(&notice);
            let resolved = eval_bash_arg(dir_arg, &home);
            assert_eq!(
                resolved, item.path,
                "bash arg {dir_arg} must resolve to original checkout (display={})",
                item.display_path
            );
            assert!(resolved.join(".fragment/state.json").is_file());
        }

        // Verify display_path IS shortened for the >160-char path while the command arg is NOT.
        let long_item = found.iter().find(|d| d.path == long_dir).unwrap();
        assert!(long_item.display_path.chars().count() <= 160);
        assert!(long_item.path.to_string_lossy().len() > 160);

        // 3. Also verify a synthetic `~/...` home-relative path expands `~` in Bash rather than
        //    passing a literal `'~/...'`!
        let synthetic = vec![DirtyCheckout {
            path: PathBuf::from("~/my brains/exec-meta-brain"),
            display_path: "~/my brains/exec-meta-brain".into(),
            fragment: "exec-meta-brain--99br".into(),
            changed: 1,
            sample: vec!["a.md".into()],
        }];
        let syn_notice = told_unsynced(&synthetic);
        let syn_arg = extract_dir_arg(&syn_notice);
        assert!(!syn_arg.starts_with("'~"), "tilde must stay unquoted for Bash expansion: {syn_arg}");
        assert_eq!(eval_bash_arg(syn_arg, &home), home.join("my brains/exec-meta-brain"));

        fs::remove_dir_all(&work).ok();
    }

    #[test]
    fn no_registry_marker_skips_scan_entirely() {
        let work = tmp_work("no-registry");
        let brain = work.join("home/brains/unregistered");
        write_tracked(&brain, "unregistered--aa11", &[("wiki/a.md", b"v1")]);
        fs::write(brain.join("wiki/a.md"), b"v2 dirty").unwrap();

        // Remove the registry file: agents without `fragment sync` checkouts pay zero scan.
        fs::remove_file(work.join("home/.fragment/sync-checkouts.json")).unwrap();
        assert!(!has_registry(&work.join("home")));
        assert!(scan(&work).is_empty(), "without registry marker, no scan runs");

        fs::remove_dir_all(&work).ok();
    }

    #[test]
    fn registry_ignores_outside_paths_symlinks_and_fifo() {
        let work = tmp_work("registry-guard");
        let outside = tmp_work("outside-dir");
        let outside_brain = outside.join("home/brains/ext");
        write_tracked(&outside_brain, "ext--bb22", &[("a.md", b"v1")]);
        fs::write(outside_brain.join("a.md"), b"v2 dirty").unwrap();

        let real_brain = work.join("home/brains/real");
        write_tracked(&real_brain, "real--cc33", &[("a.md", b"v1")]);
        fs::write(real_brain.join("a.md"), b"v2 dirty").unwrap();

        let sym_brain = work.join("home/brains/link-brain");
        std::os::unix::fs::symlink(&real_brain, &sym_brain).unwrap();

        // Write a registry containing an outside path, a symlinked path, a relative path, and the real checkout.
        let reg_path = work.join("home/.fragment/sync-checkouts.json");
        let body = serde_json::json!({
            "schemaVersion": 1,
            "dirs": [
                outside_brain.to_str().unwrap(),
                sym_brain.to_str().unwrap(),
                "home/brains/real",
                work.to_str().unwrap(),
                real_brain.to_str().unwrap(),
            ]
        });
        fs::write(&reg_path, serde_json::to_vec(&body).unwrap()).unwrap();

        let found = scan(&work);
        assert_eq!(found.len(), 1, "only real registered checkout inside work_dir is scanned: {found:?}");
        assert_eq!(found[0].fragment, "real--cc33");

        // Replacing the registry with a FIFO never blocks and produces empty.
        fs::remove_file(&reg_path).unwrap();
        mkfifo(&reg_path);
        assert!(!has_registry(&work.join("home")));
        assert!(scan(&work).is_empty());

        fs::remove_dir_all(&work).ok();
        fs::remove_dir_all(&outside).ok();
    }
}
