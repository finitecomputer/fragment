//! Offline detection of unsynced local `fragment sync` folders under an agent's
//! work directory (FIN-1117).
//!
//! `fragment sync` writes `.fragment/state.json` (schemaVersion 3) into every
//! synced folder with each synced file's `sha256`, `size`, and `mtime_ns`.
//! If an agent edits files inside a local synced folder (such as
//! `~/brains/<brain>`) without running `fragment sync` again, those edits stay
//! on local disk and never reach `main` or the Brain's search index.
//!
//! This module scans an agent's work directory cheaply (no network, bounded
//! depth/files/hash bytes, never following symlinks, skipping folders actively
//! held by `fragment sync --watch`) and reports any folders with unsynced local
//! changes so `hermes-boot` can surface them in the agent's live system prompt.

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use fragment_bridge::records::hex;

/// Maximum folder nesting under `work_dir` to search for `.fragment/state.json`
/// (depth 3 covers `<work>/<dir>`, `<work>/home/<dir>`, and `<work>/home/brains/<dir>`).
const MAX_DISCOVERY_DEPTH: usize = 3;
/// Maximum candidate directories visited per agent scan.
const MAX_DISCOVERY_DIRS: usize = 256;
/// Maximum `.fragment/state.json` size we will parse.
const MAX_STATE_BYTES: u64 = 4 * 1024 * 1024;
/// Maximum files scanned inside one synced folder.
const MAX_FOLDER_FILES: usize = 4_000;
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

/// One local synced folder whose files differ from its `.fragment/state.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirtyCheckout {
    /// Path as the agent sees it from its terminal (`~/brains/foo` or `./foo`).
    pub display_path: String,
    /// Fragment name from `.fragment/state.json`.
    pub fragment: String,
    /// Total unsynced local changes (modified + added + deleted).
    pub changed: usize,
    /// Up to `MAX_SAMPLES` changed relative paths, sorted.
    pub sample: Vec<String>,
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

/// Scans `work_dir` (which contains the agent's `home/` subdirectory) for
/// `fragment sync` checkouts with unsynced local changes. Sorted by
/// `display_path` so repeated scans produce stable system prompts.
pub fn scan_agent_work(work_dir: &Path) -> Vec<DirtyCheckout> {
    let Ok(meta) = fs::symlink_metadata(work_dir) else {
        return Vec::new();
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Vec::new();
    }

    let mut out = Vec::new();
    let mut visited_dirs = 0usize;
    let mut hash_budget = MAX_HASH_BYTES;
    let mut stack: Vec<(PathBuf, usize)> = vec![(work_dir.to_path_buf(), 0)];

    while let Some((dir, depth)) = stack.pop() {
        if visited_dirs >= MAX_DISCOVERY_DIRS {
            break;
        }
        visited_dirs += 1;

        if depth > 0 && has_journal(&dir) {
            if let Some(dirty) = inspect_checkout(&dir, work_dir, &mut hash_budget) {
                out.push(dirty);
            }
            continue;
        }
        if depth >= MAX_DISCOVERY_DEPTH {
            continue;
        }

        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<PathBuf> = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if skip_discovery_dir(name) {
                continue;
            }
            let Ok(md) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !md.file_type().is_symlink() && md.is_dir() {
                children.push(path);
            }
        }
        // Push in reverse sorted order so LIFO pops in ascending path order.
        children.sort();
        for child in children.into_iter().rev() {
            stack.push((child, depth + 1));
        }
    }

    out.sort_by(|a, b| a.display_path.cmp(&b.display_path));
    out
}

fn skip_discovery_dir(name: &str) -> bool {
    name.starts_with('.')
        || matches!(name, "tmp" | "browser" | "node_modules" | "target" | "__pycache__")
        || name.starts_with("python.")
}

fn has_journal(dir: &Path) -> bool {
    let state_path = dir.join(".fragment").join("state.json");
    fs::symlink_metadata(state_path)
        .map(|md| !md.file_type().is_symlink() && md.is_file())
        .unwrap_or(false)
}

/// Returns `true` when `.fragment/sync.lock` exists and is currently exclusively
/// locked by an active `fragment sync` or `fragment sync --watch` process.
fn is_sync_locked(dir: &Path) -> bool {
    let lock_path = dir.join(".fragment").join("sync.lock");
    let Ok(md) = fs::symlink_metadata(&lock_path) else {
        return false;
    };
    if md.file_type().is_symlink() || !md.is_file() {
        return false;
    }
    let Ok(file) = File::open(&lock_path) else {
        return false;
    };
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

fn inspect_checkout(dir: &Path, work_dir: &Path, hash_budget: &mut u64) -> Option<DirtyCheckout> {
    if is_sync_locked(dir) {
        return None;
    }
    let state_path = dir.join(".fragment").join("state.json");
    let state_md = fs::symlink_metadata(&state_path).ok()?;
    if state_md.file_type().is_symlink() || !state_md.is_file() || state_md.len() > MAX_STATE_BYTES {
        return None;
    }
    let bytes = fs::read(&state_path).ok()?;
    let state: JournalState = serde_json::from_slice(&bytes).ok()?;
    if state.schema_version != 3 || !valid_fragment_name(&state.name) {
        return None;
    }

    // When a synced folder is also a git repository, `fragment sync` honors
    // `.gitignore` rules. Still check all tracked files for modifications and
    // deletions, and only flag untracked new files when there is no `.git`
    // directory so gitignored build artifacts never cause false warnings.
    let has_git = fs::symlink_metadata(dir.join(".git")).is_ok();

    let mut seen: HashSet<String> = HashSet::new();
    let mut changed_paths: Vec<String> = Vec::new();
    let mut scanned_files = 0usize;
    let mut stack: Vec<PathBuf> = vec![dir.to_path_buf()];

    while let Some(cur) = stack.pop() {
        let Ok(entries) = fs::read_dir(&cur) else {
            continue;
        };
        let mut entries: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        entries.sort();
        for path in entries {
            let Ok(rel_os) = path.strip_prefix(dir) else {
                continue;
            };
            let Some(rel) = rel_os.to_str() else {
                continue;
            };
            let rel = rel.replace('\\', "/");
            if !syncable(&rel) {
                continue;
            }
            let Ok(md) = fs::symlink_metadata(&path) else {
                continue;
            };
            if md.file_type().is_symlink() {
                continue;
            }
            if md.is_dir() {
                stack.push(path);
                continue;
            }
            if !md.is_file() {
                continue;
            }
            scanned_files += 1;
            if scanned_files > MAX_FOLDER_FILES {
                break;
            }

            if let Some(tracked) = state.files.get(&rel) {
                seen.insert(rel.clone());
                let size = md.len();
                let mtime_ns = md
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos() as i128)
                    .unwrap_or(0);
                if size != tracked.size {
                    changed_paths.push(rel);
                } else if mtime_ns != tracked.mtime_ns && size <= *hash_budget {
                    *hash_budget -= size;
                    if let Ok(actual_sha) = stream_sha256(&path) {
                        if actual_sha != tracked.sha256 {
                            changed_paths.push(rel);
                        }
                    }
                }
            } else if !has_git {
                changed_paths.push(rel);
            }
        }
        if scanned_files > MAX_FOLDER_FILES {
            break;
        }
    }

    // Check tracked files that were deleted locally (verify NotFound so a file
    // cap never produces false deletion warnings).
    for tracked_path in state.files.keys() {
        if !syncable(tracked_path) || seen.contains(tracked_path) {
            continue;
        }
        let full = dir.join(tracked_path);
        if matches!(fs::symlink_metadata(full), Err(e) if e.kind() == ErrorKind::NotFound) {
            changed_paths.push(tracked_path.clone());
        }
    }

    if changed_paths.is_empty() {
        return None;
    }

    changed_paths.sort();
    let changed = changed_paths.len();
    let sample: Vec<String> = changed_paths
        .into_iter()
        .take(MAX_SAMPLES)
        .map(|p| sanitize_snippet(&p, MAX_SAMPLE_CHARS))
        .collect();

    Some(DirtyCheckout {
        display_path: format_display_path(dir, work_dir),
        fragment: state.name,
        changed,
        sample,
    })
}

fn stream_sha256(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

fn format_display_path(dir: &Path, work_dir: &Path) -> String {
    let home = work_dir.join("home");
    let raw = if let Ok(rel) = dir.strip_prefix(&home) {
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

fn shell_arg(s: &str) -> String {
    if !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-' | b'~'))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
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
            let detail = if d.sample.is_empty() {
                String::new()
            } else {
                format!(" ({})", d.sample.join(", "))
            };
            let arg = shell_arg(&d.display_path);
            format!(
                "{} [{}: {} {}{} — run `fragment sync {} --dir {}` to publish]",
                d.display_path, d.fragment, d.changed, noun, detail, d.fragment, arg
            )
        })
        .collect();
    if dirty.len() > MAX_REPORTED {
        items.push(format!("+{} more", dirty.len() - MAX_REPORTED));
    }
    let text = format!(
        "Unsynced local fragment folders on disk (edits here are NOT on main or in search yet): {}. Never report a brain or fragment as updated until `fragment write` or `fragment sync` succeeds.",
        items.join("; ")
    );
    text.replace("${", "$ {")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn tmp_work(label: &str) -> PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("fragment-dirty-{label}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(dir.join("home/brains")).unwrap();
        dir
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
    }

    #[test]
    fn clean_checkout_produces_no_warning() {
        let work = tmp_work("clean");
        let brain = work.join("home/brains/exec-meta-brain");
        write_tracked(&brain, "exec-meta-brain--99br", &[("executive/wiki/commercial-summary.md", b"15% discount")]);
        assert!(scan_agent_work(&work).is_empty());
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
        let found = scan_agent_work(&work);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].display_path, "~/brains/exec-meta-brain");
        assert_eq!(found[0].fragment, "exec-meta-brain--99br");
        assert_eq!(found[0].changed, 1);
        assert_eq!(found[0].sample, vec!["executive/wiki/commercial-summary.md"]);

        let notice = told_unsynced(&found);
        assert!(
            notice.contains("NOT on main or in search yet")
                && notice.contains("~/brains/exec-meta-brain")
                && notice.contains("fragment sync exec-meta-brain--99br --dir ~/brains/exec-meta-brain")
                && notice.contains("executive/wiki/commercial-summary.md"),
            "{notice}"
        );

        // Added + deleted files also counted; hidden/conflict files ignored
        fs::write(brain.join("executive/wiki/new-note.md"), b"new").unwrap();
        fs::remove_file(brain.join("executive/wiki/old.md")).unwrap();
        fs::write(brain.join(".DS_Store"), b"ignored").unwrap();
        fs::write(brain.join("executive/wiki/a.conflict-123.md"), b"ignored").unwrap();

        let found = scan_agent_work(&work);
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
        assert!(scan_agent_work(&work).is_empty(), "same bytes with different mtime is clean");

        // Rewrite different bytes of the exact same length -> dirty!
        fs::write(brain.join("a.md"), b"22% off").unwrap();
        let found = scan_agent_work(&work);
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

        assert!(scan_agent_work(&work).is_empty(), "actively watched folder is skipped");

        drop(lock_file);
        assert_eq!(scan_agent_work(&work).len(), 1, "once unlocked, dirty edit is surfaced");
        fs::remove_dir_all(&work).ok();
    }

    #[test]
    fn git_repo_ignores_untracked_build_files_but_catches_tracked_edits() {
        let work = tmp_work("git");
        let app = work.join("home/my-app");
        write_tracked(&app, "my-app--cd34", &[("app.mjs", b"export class App {}")]);
        fs::create_dir_all(app.join(".git")).unwrap();
        fs::write(app.join("dist-ignored.js"), b"build output").unwrap();
        assert!(scan_agent_work(&work).is_empty(), "untracked files in .git checkout do not false-positive");

        fs::write(app.join("app.mjs"), b"export class App { hi() {} }").unwrap();
        assert_eq!(scan_agent_work(&work).len(), 1, "tracked file edits are still caught");
        fs::remove_dir_all(&work).ok();
    }

    #[test]
    fn escapes_template_sequences_and_quotes_spaced_paths() {
        let dirty = vec![DirtyCheckout {
            display_path: "~/my brains/exec ${bad}".into(),
            fragment: "exec-meta-brain--99br".into(),
            changed: 2,
            sample: vec!["wiki/${x}.md".into()],
        }];
        let notice = told_unsynced(&dirty);
        assert!(!notice.contains("${"), "template syntax escaped: {notice}");
        assert!(notice.contains("--dir '~/my brains/exec $ {bad}'"), "spaced path quoted: {notice}");
    }
}
