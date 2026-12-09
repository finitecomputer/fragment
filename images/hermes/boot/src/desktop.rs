//! Each agent's desktop (docs/computers.md, "Our images"). Hermes v0.21.5
//! gives every profile a desktop of its own, its Bot Desktop, under
//! `<profile>/bot-desktop/` (`tools/bot_desktop/runtime.py`): its own Xvnc
//! (`rfb.sock`), its own browser profile, the lease of who drives it
//! (`lease.json`), and the file whose time says when it was last used
//! (`activity`: stamped by each `computer_use` action, each browser command
//! on it, and by the screen while a person watches it or takes over).
//!
//! The screen (the bridge's) shows each agent's own desktop, named in the
//! screens file (`screens_file`). And a desktop no one uses is stopped: its
//! Xvnc and Xfce hold about 220 MiB, a browser left open far more. The boot
//! does that alone (Hermes' own watchers are off: hermes.rs,
//! `managed_config`): a desktop up and unused for `IDLE_STOP_MS` has its
//! browser closed first, as a person would close it (`close_browser`), then
//! is stopped with Hermes' own `hermes computer-use screen stop`, which
//! refuses while a person holds its lease. The next use starts it again
//! (an agent's call, `bot_desktop.auto_start`; a viewer, `screen-start`),
//! and what it kept (its browser's profile, in the agent's work) is there.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use fragment_bridge::runtime::Agent;
use serde_json::json;

use crate::hermes;

/// Where Hermes' browser_exec decides whether the agent's tabs come to the
/// front (relative to Hermes' root), and the one line of it the image
/// changes: on the agent's own Bot Desktop browser (`local_engine` is
/// `local`), they do, as on a cloud browser. Upstream leaves every local
/// tab in the background, so as not to switch the tab a person looks at in
/// their own Chrome; on the Bot Desktop that hid the page the agent worked
/// on from the person watching its screen, and a file input clicked there
/// opened no file dialog (2026-11-17). An exact match: an upstream change
/// fails the image's build, never skips this (docs/technical-debt-ledger.md,
/// "The image brings the agent's browser tab to the front").
pub const FRONT_TAB_FILE: &str = "tools/browser_use_cli.py";
const FRONT_TAB_FROM: &str = "    from tools.browser_use_shot import ACTIVATE_NEVER, harness_command
    cmd = harness_command(cmd, activate=env.pop(_CLOUD_BROWSER_SENTINEL, None) or ACTIVATE_NEVER)
";
const FRONT_TAB_TO: &str = "    from tools.browser_use_shot import ACTIVATE_ALWAYS, ACTIVATE_NEVER, harness_command
    # Fragment's image (images/hermes/boot/src/desktop.rs): the Bot Desktop's tab in front.
    cmd = harness_command(cmd, activate=env.pop(_CLOUD_BROWSER_SENTINEL, None) or (ACTIVATE_ALWAYS if local_engine == \"local\" else ACTIVATE_NEVER))
";

/// Makes `FRONT_TAB_FILE` under `root` bring the Bot Desktop's tab to the
/// front, once, and drops its stale bytecode (the base's is unchecked-hash:
/// editing a source does not invalidate it; the image's build compiles it
/// again).
pub fn front_tabs(root: &Path) -> Result<(), String> {
    let path = root.join(FRONT_TAB_FILE);
    let source = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if source.matches(FRONT_TAB_FROM).count() != 1 || !source.contains("local_engine = env.pop(_BOT_DESKTOP_BROWSER_SENTINEL, None)") {
        return Err(format!("{}: Hermes' tab activation changed; check the Bot Desktop's tabs come to the front", path.display()));
    }
    std::fs::write(&path, source.replacen(FRONT_TAB_FROM, FRONT_TAB_TO, 1)).map_err(|e| format!("{}: {e}", path.display()))?;
    let cache = path.parent().expect("a source's directory").join("__pycache__");
    if cache.exists() {
        let prefix = format!("{}.", path.file_stem().expect("a Python module").to_string_lossy());
        for file in std::fs::read_dir(&cache).map_err(|e| e.to_string())? {
            let file = file.map_err(|e| e.to_string())?;
            if file.file_name().to_string_lossy().starts_with(&prefix) {
                std::fs::remove_file(file.path()).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

/// How long a desktop's browser is given to close before its desktop stops
/// all the same.
pub const CLOSE_MS_MAX: u64 = 10_000;

/// The browser on `profile`'s desktop, the agent's own: its browser
/// profile (`hermes::BROWSER_PROFILE`) must resolve to exactly `own`, the
/// agent's work's (`hermes::browser_dir`, as the boot links it), or be that
/// path itself, unlinked (an older profile's own directory). The agents
/// share one user, so one could point its link at another's profile; the
/// boot, as root, never acts on that. Then Chromium's own `SingletonLock`
/// there (`<host>-<pid>`) names it, as `proc` (`/proc`) has it: a live
/// browser on that profile (`live_browser`). A pid the lock names that is
/// now another process's is none.
pub fn browser_pid(profile: &Path, own: &Path, proc: &Path) -> Option<u32> {
    let link = profile.join(hermes::BROWSER_PROFILE);
    let real = std::fs::canonicalize(&link).ok()?;
    if real != own && real != link {
        return None;
    }
    let lock = std::fs::read_link(real.join(SINGLETON[0])).ok()?;
    let pid = lock_pid(&lock.to_string_lossy())?;
    live_browser(proc, pid, &[link.as_path(), real.as_path()]).then_some(pid)
}

/// Chromium's singleton in a browser profile (its
/// `chrome/browser/process_singleton_posix.cc`), each a link: the lock to
/// `<host>-<pid>`, the browser that holds the profile; the socket and the
/// cookie into that browser's own directory in `/tmp`. The lock first: it
/// is what the next browser reads.
pub const SINGLETON: [&str; 3] = ["SingletonLock", "SingletonSocket", "SingletonCookie"];

/// The pid a `SingletonLock` names (`<host>-<pid>`; a host may hold `-`).
fn lock_pid(lock: &str) -> Option<u32> {
    lock.rsplit_once('-')?.1.parse().ok()
}

/// The arguments of `pid`, as `proc` (`/proc`) has it, when it is a live
/// browser: no zombie, and not one of its helpers (`--type=`).
fn browser_args(proc: &Path, pid: u32) -> Option<Vec<String>> {
    let at = proc.join(pid.to_string());
    let stat = std::fs::read_to_string(at.join("stat")).ok()?;
    if stat.rsplit_once(") ").is_none_or(|(_, rest)| rest.starts_with('Z')) {
        return None;
    }
    let cmdline = std::fs::read(at.join("cmdline")).ok()?;
    let mut args: Vec<String> = cmdline.split(|b| *b == 0).filter(|a| !a.is_empty()).map(|a| String::from_utf8_lossy(a).into_owned()).collect();
    // Chromium rewrites its process title: its arguments then read as one,
    // joined by spaces (as psutil, Hermes' reader, splits them again)
    if let [title] = args.as_slice() {
        args = title.split(' ').map(str::to_string).collect();
    }
    (!args.iter().any(|a| a.starts_with("--type="))).then_some(args)
}

/// Whether `pid` is a live browser whose command line names one of `dirs`
/// as its browser profile: as given, never by resolving a path the agent
/// can link (what `browser_pid` finds is closed).
fn live_browser(proc: &Path, pid: u32, dirs: &[&Path]) -> bool {
    browser_args(proc, pid).is_some_and(|args| args.iter().any(|a| a.strip_prefix("--user-data-dir=").is_some_and(|dir| dirs.contains(&Path::new(dir)))))
}

/// Whether `pid` is a live browser whose browser profile is the directory
/// `dir` (its device and inode) however its command line spells it: a
/// link, or a path relative to its own working directory. Wider than
/// `live_browser` on purpose: what it finds is kept, never acted on.
fn live_on(proc: &Path, pid: u32, dir: (u64, u64)) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Some(args) = browser_args(proc, pid) else { return false };
    args.iter().filter_map(|a| a.strip_prefix("--user-data-dir=")).any(|d| {
        let named = Path::new(d);
        let path = if named.is_absolute() { named.to_path_buf() } else { proc.join(pid.to_string()).join("cwd").join(named) };
        std::fs::metadata(path).is_ok_and(|m| (m.dev(), m.ino()) == dir)
    })
}

/// The browser profiles a save keeps, under `/data`: each one
/// `held::BROWSERS` names (each agent's, in its work), and each Hermes
/// profile's own, an older profile's (`hermes::BROWSER_PROFILE` a directory
/// of its own: main.rs, `work_dirs`).
pub fn saved_browsers() -> Vec<String> {
    let mut all: Vec<String> = crate::held::BROWSERS.iter().map(|b| b.to_string()).collect();
    all.push(format!("/hermes/profiles/*/{}/", hermes::BROWSER_PROFILE));
    all
}

/// The most entries one `*` of `saved_browsers` is looked through for: a
/// computer's agents, far fewer.
const UNLOCK_ENTRIES_MAX: usize = 1_000;

/// Removes Chromium's singleton (`SINGLETON`) from every browser profile
/// `patterns` names under `data` (`saved_browsers` under `/data`) whose
/// lock no live browser holds (FIN-1054): what each lock named, by its
/// profile (relative to `data`), and each profile it could not read.
///
/// A save keeps a profile as it was, its lock with it: a computer saved or
/// stopped with its browser up (a sleep within its desktop's idle bound, a
/// stop cut short) starts with a lock naming its last life's host and pid,
/// which kept the browser from starting in every life after it. Chromium
/// takes a lock of another host for a browser on another computer (a
/// dialog no one answers), Hermes' launcher for one in another
/// environment, and one whose pid is now another Chromium's for that one.
///
/// Called at a start, before the gateway and the bridge: no browser of
/// this life runs or starts then (the boot is `/init`'s main program,
/// never restarted within a life), so none can take a profile's lock
/// between the look and the removal. A lock still stays while its pid is a
/// live browser on that very directory (`live_on`). Each directory is
/// reached from `/` one name at a time, never through a link (an agent can
/// make one: the boot, as root, never acts through it), and only links are
/// removed, as Chromium makes them.
pub fn unlock_saved(data: &Path, patterns: &[String], proc: &Path) -> Vec<(String, Result<String, String>)> {
    let mut found = vec![];
    let root = match open_no_links(data) {
        Ok(root) => root,
        Err(e) => return vec![(data.display().to_string(), Err(e.to_string()))],
    };
    for pattern in patterns {
        let parts: Vec<&str> = pattern.split('/').filter(|p| !p.is_empty()).collect();
        profiles_at(&root, String::new(), &parts, &mut found);
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found.dedup_by(|a, b| a.0 == b.0);
    let mut done = vec![];
    for (rel, dir) in found {
        match dir.and_then(|d| unlock_stale(&d, proc).map_err(|e| e.to_string())) {
            Ok(Some(lock)) => done.push((rel, Ok(lock))),
            Ok(None) => {}
            Err(e) => done.push((rel, Err(e))),
        }
    }
    done
}

/// The most entries one directory of throwaway browser profiles is looked
/// through for in one start: a leaky computer's weeks (33 on 2026-12-08),
/// far fewer; any past it go at the next start.
const THROWAWAY_ENTRIES_MAX: usize = 10_000;

/// Removes the throwaway browser profiles `patterns` (`held::THROWAWAY`)
/// name under `data`: each pattern's last name a prefix and `*`, the names
/// before it plain or `*` (any one). Answers, by each directory it found
/// them in (relative to `data`), how many went, or why it could not.
///
/// Each is a directory a browser of a past life made for its life alone
/// (Chromium's headless `scoped_dir*`, which only its clean exit removes;
/// Hermes' launcher's, whose reaper keeps another PID namespace's, so every
/// container's stayed). Called at a start, before the gateway and the
/// bridge, as `unlock_saved` is: no browser of this life runs then. Each
/// directory is reached from `/` one name at a time, never through a link,
/// and only directories of their own go, each by its name in that opened
/// directory (an agent can make links: the boot, as root, never acts
/// through one).
pub fn remove_throwaway(data: &Path, patterns: &[&str]) -> Vec<(String, Result<usize, String>)> {
    let root = match open_no_links(data) {
        Ok(root) => root,
        Err(e) => return vec![(data.display().to_string(), Err(e.to_string()))],
    };
    let mut done = vec![];
    for pattern in patterns {
        let parts: Vec<&str> = pattern.split('/').filter(|p| !p.is_empty()).collect();
        let glob = |p: &str| p.contains(['*', '?', '[']);
        let shaped = parts.split_last().and_then(|(last, before)| {
            let prefix = last.strip_suffix('*').filter(|p| !glob(p))?;
            before.iter().all(|p| *p == "*" || !glob(p)).then_some((prefix, before))
        });
        let Some((prefix, before)) = shaped else {
            done.push((pattern.to_string(), Err("not a pattern of plain names, `*`s, and a prefix and `*` last".into())));
            continue;
        };
        let mut dirs = vec![];
        profiles_at(&root, String::new(), before, &mut dirs);
        for (rel, dir) in dirs {
            match dir.and_then(|d| remove_entries(&d, prefix).map_err(|e| e.to_string())) {
                Ok(0) => {}
                removed => done.push((rel, removed)),
            }
        }
    }
    done
}

/// Removes each directory of its own in `dir` (opened as itself) whose
/// name begins with `prefix`, by its name there, never following a link
/// (std's `remove_dir_all` neither follows one it finds nor one it is
/// given): how many went.
fn remove_entries(dir: &std::fs::File, prefix: &str) -> std::io::Result<usize> {
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    // the very directory `dir` is, by its descriptor
    let at = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
    let mut removed = 0;
    for entry in std::fs::read_dir(&at)?.take(THROWAWAY_ENTRIES_MAX) {
        let entry = entry?;
        let name = entry.file_name();
        // file_type is the entry's own (lstat's): a link is never a directory
        if !name.as_bytes().starts_with(prefix.as_bytes()) || !entry.file_type()?.is_dir() {
            continue;
        }
        match std::fs::remove_dir_all(at.join(&name)) {
            Ok(()) => removed += 1,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(removed)
}

/// The directories under `at` (at `rel`) that `parts` names, `*` any one
/// name, each opened without following a link; one missing, or not a
/// directory of its own, is none.
fn profiles_at(at: &std::fs::File, rel: String, parts: &[&str], out: &mut Vec<(String, Result<std::fs::File, String>)>) {
    use std::os::fd::AsRawFd;
    let Some((first, rest)) = parts.split_first() else { return };
    let names: Vec<std::ffi::OsString> = if *first == "*" {
        // the very directory `at` is, by its descriptor
        match std::fs::read_dir(format!("/proc/self/fd/{}", at.as_raw_fd())) {
            Ok(entries) => entries.filter_map(|e| Some(e.ok()?.file_name())).take(UNLOCK_ENTRIES_MAX).collect(),
            Err(e) => return out.push((rel, Err(e.to_string()))),
        }
    } else {
        vec![first.into()]
    };
    for name in names {
        let here = format!("{rel}/{}", name.to_string_lossy());
        match open_dir_at(Some(at), &name) {
            Ok(dir) if rest.is_empty() => out.push((here, Ok(dir))),
            Ok(dir) => profiles_at(&dir, here, rest, out),
            Err(e) if matches!(e.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP)) => {}
            Err(e) => out.push((here, Err(e.to_string()))),
        }
    }
}

/// The absolute directory `path`, opened from `/` one name at a time,
/// never through a link.
fn open_no_links(path: &Path) -> std::io::Result<std::fs::File> {
    use std::path::Component;
    let mut dir = open_dir_at(None, std::ffi::OsStr::new("/"))?;
    for c in path.components() {
        match c {
            Component::RootDir => {}
            Component::Normal(name) => dir = open_dir_at(Some(&dir), name)?,
            _ => return Err(std::io::Error::other(format!("{}: not an absolute path of names", path.display()))),
        }
    }
    Ok(dir)
}

/// The directory `name` in `at` (or `name` itself, with none), opened
/// only when it is a directory and not a link.
fn open_dir_at(at: Option<&std::fs::File>, name: &std::ffi::OsStr) -> std::io::Result<std::fs::File> {
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(name.as_bytes()).map_err(std::io::Error::other)?;
    // SAFETY: a NUL-terminated name and, when given, an open directory's fd.
    let fd = unsafe { libc::openat(at.map_or(libc::AT_FDCWD, |d| d.as_raw_fd()), c.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: a descriptor openat just returned, owned by nothing else.
    Ok(unsafe { std::fs::File::from_raw_fd(fd) })
}

/// Removes the singleton in the browser profile `dir` (opened as itself)
/// unless its lock's pid is a live browser on it (`live_on`): what the
/// lock named, when it went.
fn unlock_stale(dir: &std::fs::File, proc: &Path) -> std::io::Result<Option<String>> {
    use std::os::unix::fs::MetadataExt;
    let Some(lock) = link_at(dir, SINGLETON[0])? else { return Ok(None) };
    let meta = dir.metadata()?;
    if lock_pid(&lock).is_some_and(|pid| live_on(proc, pid, (meta.dev(), meta.ino()))) {
        return Ok(None);
    }
    for name in SINGLETON {
        if link_at(dir, name)?.is_some() {
            unlink_at(dir, name)?;
        }
    }
    Ok(Some(lock))
}

/// What the link `name` in the directory `dir` points to; None when there
/// is none, or it is not a link.
fn link_at(dir: &std::fs::File, name: &str) -> std::io::Result<Option<String>> {
    use std::os::fd::AsRawFd;
    let name = std::ffi::CString::new(name).map_err(std::io::Error::other)?;
    let mut to = vec![0u8; libc::PATH_MAX as usize];
    // SAFETY: an open directory's fd, a NUL-terminated name, and a buffer of
    // the length given; readlinkat never writes past it.
    let n = unsafe { libc::readlinkat(dir.as_raw_fd(), name.as_ptr(), to.as_mut_ptr().cast(), to.len()) };
    if n < 0 {
        let e = std::io::Error::last_os_error();
        return match e.raw_os_error() {
            Some(libc::ENOENT | libc::EINVAL) => Ok(None),
            _ => Err(e),
        };
    }
    to.truncate(n as usize);
    Ok(Some(String::from_utf8_lossy(&to).into_owned()))
}

/// Removes the entry `name` (not a directory) from the directory `dir`; one
/// already gone is no error.
fn unlink_at(dir: &std::fs::File, name: &str) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    let name = std::ffi::CString::new(name).map_err(std::io::Error::other)?;
    // SAFETY: an open directory's fd and a NUL-terminated name; unlinkat
    // never follows the name, a link itself is what goes.
    if unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0) } < 0 {
        let e = std::io::Error::last_os_error();
        if e.raw_os_error() != Some(libc::ENOENT) {
            return Err(e);
        }
    }
    Ok(())
}

/// Closes `profile`'s desktop browser, if it has one, as a person closing
/// it would: CDP's `Browser.close` over its own DevTools socket, Chromium's
/// normal shutdown, which writes its cookies. Hermes' stop ends the
/// desktop's process group, or its display, under the browser, and a
/// SIGTERM is Chromium's end-of-session exit: either way the cookies a page
/// set in Chromium's last 30 s (it writes them that often) were lost, and a
/// site that rotates its sign-in cookie signed the agent out. The socket
/// is the one its `DevToolsActivePort` names, which the agent can write,
/// so it is used only once CDP itself names this browser's process; else
/// a SIGTERM. Waits at most `CLOSE_MS_MAX`. Whether a browser was there,
/// and whether it had gone.
pub async fn close_browser(profile: &Path, own: &Path, proc: &Path) -> Option<bool> {
    let pid = browser_pid(profile, own, proc)?;
    if ask_to_close(own, pid).await.is_err() {
        // SAFETY: kill(2) with a pid read and checked just now; no memory is shared.
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
    }
    let t = std::time::Instant::now();
    // bounded by CLOSE_MS_MAX
    while t.elapsed() < Duration::from_millis(CLOSE_MS_MAX) {
        if browser_pid(profile, own, proc) != Some(pid) {
            return Some(true);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Some(false)
}

/// The most a DevTools answer is read, and how many it reads for its own.
const CDP_REPLY_BYTES: usize = 64 * 1024;
const CDP_REPLIES_MAX: usize = 16;

/// Sends `Browser.close` to the browser `pid` on the browser profile
/// `browser`, once CDP's `SystemInfo.getProcessInfo` names `pid` as the
/// browser behind the socket its `DevToolsActivePort` names (a port reused,
/// or a file written to point elsewhere, closes nothing).
async fn ask_to_close(browser: &Path, pid: u32) -> Result<(), String> {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    let file = std::fs::read_to_string(browser.join("DevToolsActivePort")).map_err(|e| e.to_string())?;
    let mut lines = file.lines();
    let port: u16 = lines.next().and_then(|p| p.trim().parse().ok()).filter(|p| *p > 0).ok_or("no DevTools port")?;
    let path = lines.next().map(str::trim).filter(|p| p.strip_prefix("/devtools/browser/").is_some_and(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))).ok_or("no DevTools browser path")?;
    let base = fragment_bridge::net::Base::parse(&format!("http://127.0.0.1:{port}"))?;
    let mut ws = fragment_bridge::net::connect_ws(&base, path, &[]).await?;
    let send = |id: u32, method: &str| Message::text(serde_json::json!({ "id": id, "method": method }).to_string());
    ws.send(send(1, "SystemInfo.getProcessInfo")).await.map_err(|e| e.to_string())?;
    let read = async {
        // bounded: CDP_REPLIES_MAX messages
        for _ in 0..CDP_REPLIES_MAX {
            let Some(Ok(Message::Text(text))) = ws.next().await else { return Err("the DevTools socket closed".to_string()) };
            if text.len() > CDP_REPLY_BYTES {
                return Err("a DevTools answer too large".into());
            }
            let answer: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            if answer["id"] == 1 {
                let ours = answer["result"]["processInfo"].as_array().is_some_and(|ps| ps.iter().any(|p| p["type"] == "browser" && p["id"] == pid));
                return if ours { Ok(()) } else { Err("the DevTools socket is another process's".into()) };
            }
        }
        Err("no answer from DevTools".into())
    };
    tokio::time::timeout(Duration::from_secs(2), read).await.map_err(|_| "no answer from DevTools in 2 s".to_string())??;
    ws.send(send(2, "Browser.close")).await.map_err(|e| e.to_string())
}

/// Whether a person holds `profile`'s desktop (its lease, as the bridge
/// writes it and Hermes reads it, failing closed: one that does not read is
/// a person's). None written is the agent's.
pub fn held_by_a_person(profile: &Path) -> bool {
    match std::fs::read(profile.join(LEASE)) {
        Ok(bytes) => !matches!(fragment_bridge::lease::parse(&bytes).holder, fragment_bridge::lease::Holder::Agent),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// A desktop up and unused this long is stopped. Hermes' own default is
/// 30 minutes; ten keeps a computer whose agents each opened a browser once
/// from holding gigabytes for half an hour, and a person's pause while
/// reading never stops the desktop they watch (the screen touches it every
/// `ACTIVITY_EVERY_MS` while they do).
pub const IDLE_STOP_MS: u64 = 10 * 60_000;
/// Desktops are looked at this often (or a quarter of a shorter idle
/// bound, a test's).
pub const IDLE_EVERY_MS: u64 = 60_000;
/// Hermes' own stop is given this long (its launcher's group gets 5 s to go).
pub const STOP_MS_MAX: u64 = 30_000;

const _: () = assert!(IDLE_STOP_MS >= 6 * fragment_bridge::screen::ACTIVITY_EVERY_MS, "a watched desktop is touched many times within its idle bound");
const _: () = assert!(IDLE_EVERY_MS <= IDLE_STOP_MS / 4, "an idle desktop is stopped within a quarter of its bound more");

/// Under a profile: the files of its desktop the image names or reads.
pub const RFB: &str = "bot-desktop/rfb.sock";
pub const LEASE: &str = "bot-desktop/lease.json";
pub const ACTIVITY: &str = "bot-desktop/activity";
/// What its launcher publishes once the desktop is up (DISPLAY and the
/// rest), and Hermes' stop removes.
pub const PUBLISHED: &str = "bot-desktop/env";

/// The idle bound a boot uses: `setting` (`HERMES_BOOT_SCREEN_IDLE_MS`, a
/// test's) of at least 2 s, else `IDLE_STOP_MS`; and how often desktops are
/// looked at for it.
pub fn idle_bounds(setting: Option<&str>) -> (u64, u64) {
    let idle = setting.and_then(|v| v.trim().parse::<u64>().ok()).map_or(IDLE_STOP_MS, |ms| ms.max(2_000));
    let every = IDLE_EVERY_MS.min(idle / 4).max(500);
    assert!(every <= idle / 4 && every >= 500, "looked at a few times within the bound, never in a loop");
    (idle, every)
}

/// Whether a desktop is due its stop: up (published), and its last use
/// (its activity's time, or its publish's when it has none, as Hermes'
/// `idle_seconds` reads it) at least `idle_ms` before `now`. A last use
/// after `now` (a clock set back) is no idle time.
pub fn due(published: Option<SystemTime>, activity: Option<SystemTime>, now: SystemTime, idle_ms: u64) -> bool {
    let Some(published) = published else { return false };
    let last = activity.unwrap_or(published);
    now.duration_since(last).is_ok_and(|idle| idle >= Duration::from_millis(idle_ms))
}

/// When a file under `profile` was last changed, if it is there.
pub fn mtime(profile: &Path, rel: &str) -> Option<SystemTime> {
    std::fs::metadata(profile.join(rel)).and_then(|m| m.modified()).ok()
}

/// The bridge's screens file (its `screens.rs`): each agent's own desktop,
/// its lease and its activity, in its own profile.
pub fn screens_file(agents: &[Agent], home: &Path) -> String {
    let at = |a: &Agent, rel: &str| -> PathBuf { hermes::profile_dir(home, &a.fragment).join(rel) };
    let screens: Vec<serde_json::Value> = agents
        .iter()
        .map(|a| {
            json!({
                "agent": a.fragment,
                "rfb": format!("unix:{}", at(a, RFB).display()),
                "lease": at(a, LEASE).display().to_string(),
                "activity": at(a, ACTIVITY).display().to_string(),
            })
        })
        .collect();
    json!({ "screens": screens }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: the desktop's browser is the live process Chromium's lock
    /// names, on that browser profile; never a helper, another profile's
    /// browser, a zombie, or a pid recycled since. Then it is closed by a
    /// signal to it alone, and the close is waited for.
    #[tokio::test]
    async fn the_desktops_browser_is_closed_alone_and_waited_for() {
        let root = std::env::temp_dir().join(format!("close-browser-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let profile = root.join("profile");
        let own = root.join("work/browser-profile");
        let browser = profile.join(hermes::BROWSER_PROFILE);
        std::fs::create_dir_all(&own).unwrap();
        std::fs::create_dir_all(browser.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&own, &browser).unwrap();
        let fake = root.join("proc");
        let process = |pid: u32, state: char, args: &[&str]| {
            let at = fake.join(pid.to_string());
            std::fs::create_dir_all(&at).unwrap();
            std::fs::write(at.join("stat"), format!("{pid} (chromium) {state} 1 1")).unwrap();
            std::fs::write(at.join("cmdline"), args.iter().map(|a| format!("{a}\0")).collect::<String>()).unwrap();
        };
        let ours = format!("--user-data-dir={}", browser.display());
        let lock = |pid: u32| {
            let _ = std::fs::remove_file(own.join("SingletonLock"));
            std::os::unix::fs::symlink(format!("box-{pid}"), own.join("SingletonLock")).unwrap();
        };
        assert_eq!(browser_pid(&profile, &own, &fake), None, "no lock, no browser");
        process(41, 'S', &["/usr/lib/chromium/chromium", "--no-sandbox", &ours]);
        lock(41);
        assert_eq!(browser_pid(&profile, &own, &fake), Some(41));
        // Chromium's own process title: its arguments in one, by spaces
        process(40, 'S', &[&format!("/usr/lib/chromium/chromium --no-sandbox {ours} about:blank")]);
        lock(40);
        assert_eq!(browser_pid(&profile, &own, &fake), Some(40), "a rewritten title");
        process(39, 'S', &[&format!("/usr/lib/chromium/chromium --type=renderer {ours}")]);
        lock(39);
        assert_eq!(browser_pid(&profile, &own, &fake), None, "a helper's rewritten title");
        process(42, 'S', &["/usr/lib/chromium/chromium", "--type=renderer", &ours]);
        lock(42);
        assert_eq!(browser_pid(&profile, &own, &fake), None, "a helper");
        process(43, 'S', &["/usr/lib/chromium/chromium", "--user-data-dir=/data/work/fred--k3x9/browser-profile"]);
        lock(43);
        assert_eq!(browser_pid(&profile, &own, &fake), None, "another profile's");
        process(44, 'Z', &[]);
        lock(44);
        assert_eq!(browser_pid(&profile, &own, &fake), None, "a zombie");
        lock(45);
        assert_eq!(browser_pid(&profile, &own, &fake), None, "a pid no process has");
        // its link pointed at another agent's browser profile: never acted on
        let other = root.join("other/browser-profile");
        std::fs::create_dir_all(&other).unwrap();
        std::os::unix::fs::symlink("box-41", other.join("SingletonLock")).unwrap();
        process(41, 'S', &["/usr/lib/chromium/chromium", &format!("--user-data-dir={}", other.display())]);
        std::fs::remove_file(&browser).unwrap();
        std::os::unix::fs::symlink(&other, &browser).unwrap();
        assert_eq!(browser_pid(&profile, &own, &fake), None, "a link to another agent's profile");
        process(41, 'S', &["/usr/lib/chromium/chromium", &ours]);
        assert_eq!(browser_pid(&profile, &own, &fake), None, "nor its browser named through that link");
        std::fs::remove_file(&browser).unwrap();
        std::os::unix::fs::symlink(&own, &browser).unwrap();
        // a real process holding the profile (its argv names it), closed
        let mut child = std::process::Command::new("sh").args(["-c", "sleep 30; :", &ours]).spawn().unwrap();
        lock(child.id());
        let proc = Path::new("/proc");
        // bounded: 2 s for the child's exec to show its arguments
        let t = std::time::Instant::now();
        while browser_pid(&profile, &own, proc).is_none() && t.elapsed() < Duration::from_secs(2) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(browser_pid(&profile, &own, proc), Some(child.id()));
        let waited = tokio::spawn(async move { child.wait().unwrap() });
        assert_eq!(close_browser(&profile, &own, proc).await, Some(true), "with no DevTools socket of its own: closed by its signal, and waited for");
        assert_eq!(std::os::unix::process::ExitStatusExt::signal(&waited.await.unwrap()), Some(libc::SIGTERM));
        assert_eq!(close_browser(&profile, &own, proc).await, None, "replay: none left to close");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Goal (FIN-1054): a lock that a browser of an earlier life left in a
    /// saved profile never keeps the next life's browser from starting.
    /// Valid: in every saved profile (an agent's work's, its home's
    /// Chromium, Hermes' home's, an older profile's own), a lock naming no
    /// live browser on that directory (another host's with a pid no process
    /// has, a zombie, a pid now another profile's browser or a helper,
    /// another program, no pid at all) goes with its socket and cookie, and
    /// says what it named. Invalid: a live browser's own lock stays, however
    /// its command line spells the directory (as launched, through a link,
    /// relative to its working directory); a profile reached through a link
    /// anywhere on its path (the agent's: a link for its work's profile, or
    /// for a directory above it) is never acted on; a lock that is not a
    /// link is not Chromium's, and stays. Replay: nothing left, nothing done.
    #[test]
    fn a_lock_no_live_browser_holds_goes_before_a_browser_starts() {
        let root = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("unlock-browser-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("data");
        let own = data.join("work/juniper--k3x9/browser-profile");
        let home = data.join("work/juniper--k3x9/home/.config/chromium");
        let hermes = data.join("hermes/.config/chromium");
        let older = data.join("hermes/profiles/fred--k3x9").join(hermes::BROWSER_PROFILE);
        // outside every saved profile, each reached only through a link
        let elsewhere = root.join("elsewhere/browser-profile");
        let above = root.join("above/browser-profile");
        for d in [&own, &home, &hermes, &older, &elsewhere, &above] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::create_dir_all(data.join("work/rowan--k3x9")).unwrap();
        std::os::unix::fs::symlink(&elsewhere, data.join("work/rowan--k3x9/browser-profile")).unwrap();
        std::os::unix::fs::symlink(root.join("above"), data.join("work/ash--k3x9")).unwrap();
        // its profile's link to its work's, as the boot makes it
        let link = data.join("hermes/profiles/juniper--k3x9").join(hermes::BROWSER_PROFILE);
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&own, &link).unwrap();
        let fake = root.join("proc");
        let process = |pid: u32, state: char, args: &[&str]| {
            let at = fake.join(pid.to_string());
            std::fs::create_dir_all(&at).unwrap();
            std::fs::write(at.join("stat"), format!("{pid} (chromium) {state} 1 1")).unwrap();
            std::fs::write(at.join("cmdline"), args.iter().map(|a| format!("{a}\0")).collect::<String>()).unwrap();
        };
        let left = |dir: &Path| SINGLETON.iter().filter(|n| std::fs::symlink_metadata(dir.join(n)).is_ok()).count();
        // as Chromium leaves them: the lock to its host and pid, the socket
        // and cookie into its own directory in /tmp
        let locked = |dir: &Path, lock: &str| {
            for (name, to) in SINGLETON.iter().zip([lock, "/tmp/.org.chromium.Chromium.Xa1b2c/SingletonSocket", "/tmp/.org.chromium.Chromium.Xa1b2c/SingletonCookie"]) {
                let _ = std::fs::remove_file(dir.join(name));
                std::os::unix::fs::symlink(to, dir.join(name)).unwrap();
            }
        };
        let saved = saved_browsers();
        let unlock = || unlock_saved(&data, &saved, &fake);
        let at = |rel: &str| format!("/{rel}");
        assert_eq!(unlock(), vec![], "no lock anywhere");

        // the last life's, of another host, in every saved profile: gone
        for dir in [&own, &home, &hermes, &older, &elsewhere, &above] {
            locked(dir, "celld-f91c93a0-412");
        }
        let gone = unlock();
        assert_eq!(
            gone,
            ["hermes/.config/chromium", "hermes/profiles/fred--k3x9/bot-desktop/browser-profile", "work/juniper--k3x9/browser-profile", "work/juniper--k3x9/home/.config/chromium"].map(|p| (at(p), Ok("celld-f91c93a0-412".to_string()))).to_vec()
        );
        for dir in [&own, &home, &hermes, &older] {
            assert_eq!(left(dir), 0, "{}: its socket and cookie go with it", dir.display());
        }
        assert_eq!((left(&elsewhere), left(&above)), (3, 3), "nothing through a link, its own or a directory's above it");
        assert_eq!(unlock(), vec![], "replay: nothing left");

        // a live browser's own, however it names the directory: kept
        let id = |pid: u32| format!("box-{pid}");
        process(41, 'S', &["/usr/lib/chromium/chromium", "--no-sandbox", &format!("--user-data-dir={}", own.display())]);
        process(46, 'S', &[&format!("/usr/lib/chromium/chromium --user-data-dir={} about:blank", link.display())]);
        process(47, 'S', &["/usr/lib/chromium/chromium", "--user-data-dir=.config/chromium"]);
        std::os::unix::fs::symlink(data.join("work/juniper--k3x9/home"), fake.join("47/cwd")).unwrap();
        for (pid, dir, how) in [(41, &own, "as launched"), (46, &own, "a rewritten title, through the profile's link"), (47, &home, "relative to its working directory")] {
            locked(dir, &id(pid));
            assert_eq!(unlock(), vec![], "{how}");
            assert_eq!(left(dir), 3, "{how}: a live browser's lock stays");
        }
        // a pid of this life that is not that directory's browser: stale
        for (pid, state, args, what) in [
            (42, 'S', vec![format!("--user-data-dir={}", home.display())], "another profile's browser"),
            (43, 'S', vec!["--type=renderer".to_string(), format!("--user-data-dir={}", own.display())], "a helper"),
            (44, 'Z', vec![], "a zombie"),
            (45, 'S', vec!["/usr/bin/python3".to_string()], "another program"),
        ] {
            process(pid, state, &std::iter::once("/usr/lib/chromium/chromium").chain(args.iter().map(String::as_str)).collect::<Vec<_>>());
            locked(&own, &id(pid));
            assert_eq!(unlock(), vec![(at("work/juniper--k3x9/browser-profile"), Ok(id(pid)))], "{what}");
            assert_eq!(left(&own), 0, "{what}");
        }
        locked(&own, "box");
        assert_eq!(unlock(), vec![(at("work/juniper--k3x9/browser-profile"), Ok("box".to_string()))], "a lock of no pid, as no Chromium writes it");
        // and by this machine's own /proc: a pid whose process has ended
        for name in SINGLETON {
            std::fs::remove_file(home.join(name)).unwrap();
        }
        let mut done = std::process::Command::new("true").spawn().unwrap();
        let pid = done.id();
        done.wait().unwrap();
        locked(&own, &id(pid));
        assert_eq!(unlock_saved(&data, &saved, Path::new("/proc")), vec![(at("work/juniper--k3x9/browser-profile"), Ok(id(pid)))]);

        // a lock that is not a link is no lock of Chromium's, and stays
        locked(&own, "old-412");
        let _ = std::fs::remove_file(own.join(SINGLETON[0]));
        std::fs::write(own.join(SINGLETON[0]), "not a link").unwrap();
        assert_eq!(unlock(), vec![]);
        assert_eq!(left(&own), 3);
        // a data directory reached through a link is refused whole
        let linked = root.join("linked-data");
        std::os::unix::fs::symlink(&data, &linked).unwrap();
        assert!(matches!(unlock_saved(&linked, &saved, &fake).as_slice(), [(_, Err(_))]), "a link for /data itself");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Goal (a teammate's computer, 2026-12-08: 33 headless Chromium
    /// profiles and 9 of Hermes' own left by past lives, and every hold
    /// failed): a start removes every throwaway browser profile
    /// `held::THROWAWAY` names, in Hermes' home, each Hermes profile's (a
    /// retired one's too) and each agent's home. Invalid: a directory beside them that is no
    /// throwaway profile (another name, a file, Hermes' records), and
    /// anything reached through a link (one for the profile itself, or for
    /// a directory above it), stay. Replay: nothing left, nothing done.
    #[test]
    fn a_start_removes_the_throwaway_browser_profiles_past_lives_left() {
        let root = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("throwaway-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("data");
        let profile = |dir: &Path| {
            std::fs::create_dir_all(dir.join("Default")).unwrap();
            std::fs::write(dir.join("Default/heavy_ad_intervention_opt_out.db"), b"SQLite format 3\0").unwrap();
            std::os::unix::fs::symlink("box-412", dir.join("SingletonLock")).unwrap();
        };
        let headless = data.join("hermes/.config/chromium-headless");
        for i in 0..33 {
            profile(&headless.join(format!("scoped_dir{i:06}")));
        }
        profile(&data.join("hermes/.cache/chromium-headless/scoped_dirQ1w2E3"));
        let hermes = data.join("hermes/profiles/maple--k3x9/cache/browser/chromium");
        for i in 0..9 {
            profile(&hermes.join(format!("0a1b2c3d4e5f6a7{i}-41-90210-n0123456789ab")));
        }
        profile(&data.join("hermes/cache/browser/chromium/1b2c3d4e5f6a7b8c-7-123456-nba9876543210"));
        profile(&data.join("work/juniper--k3x9/home/.config/chromium-headless/scoped_dirZz9"));
        profile(&data.join("hermes-retired/maple--k3x9-1765000000000/cache/browser/chromium/0a1b2c3d4e5f6a7b-41-90210-n0123456789ab"));
        // beside them, what stays
        let kept = [
            headless.join("mine/Default"),
            data.join("hermes/profiles/maple--k3x9/cache/browser/chromium-records"),
            data.join("hermes/.config/chromium/Default"),
            data.join("hermes/projects/scoped_dir1"),
            data.join("hermes-retired/maple--k3x9-1765000000000/sessions"),
        ];
        for k in &kept {
            std::fs::create_dir_all(k).unwrap();
        }
        std::fs::write(headless.join("scoped_dir-a-file"), b"x").unwrap();
        // what a link reaches: the profile's own, and an agent's home's above it
        let elsewhere = root.join("elsewhere");
        profile(&elsewhere.join("scoped_dirLink"));
        profile(&elsewhere.join(".config/chromium-headless/scoped_dirAbove"));
        std::os::unix::fs::symlink(elsewhere.join("scoped_dirLink"), headless.join("scoped_dirLinked")).unwrap();
        std::fs::create_dir_all(data.join("work/ash--k3x9")).unwrap();
        std::os::unix::fs::symlink(&elsewhere, data.join("work/ash--k3x9/home")).unwrap();

        let mut done = remove_throwaway(&data, &crate::held::THROWAWAY);
        done.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            done,
            [
                ("/hermes-retired/maple--k3x9-1765000000000/cache/browser/chromium", 1),
                ("/hermes/.cache/chromium-headless", 1),
                ("/hermes/.config/chromium-headless", 33),
                ("/hermes/cache/browser/chromium", 1),
                ("/hermes/profiles/maple--k3x9/cache/browser/chromium", 9),
                ("/work/juniper--k3x9/home/.config/chromium-headless", 1),
            ]
            .map(|(d, n)| (d.to_string(), Ok(n)))
        );
        let left = |dir: &Path| std::fs::read_dir(dir).map(|e| e.filter_map(|e| Some(e.ok()?.file_name().to_string_lossy().into_owned())).collect::<std::collections::BTreeSet<_>>()).unwrap_or_default();
        assert_eq!(left(&headless), ["mine", "scoped_dir-a-file", "scoped_dirLinked"].map(String::from).into(), "another name, a file and a link stay");
        assert!(left(&hermes).is_empty());
        for k in &kept {
            assert!(k.is_dir(), "{}", k.display());
        }
        assert!(elsewhere.join("scoped_dirLink/Default").is_dir() && elsewhere.join(".config/chromium-headless/scoped_dirAbove/Default").is_dir(), "nothing through a link");
        assert_eq!(remove_throwaway(&data, &crate::held::THROWAWAY), vec![], "replay: nothing left");
        // a pattern of another shape is refused, never guessed at
        assert!(matches!(remove_throwaway(&data, &["/hermes/.config/chromium-headless/*/Default/"]).as_slice(), [(_, Err(_))]));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Goal: a person holding the desktop is never interrupted by its idle
    /// stop; a lease that does not read is a person's (fail closed); none is
    /// the agent's.
    #[test]
    fn a_desktop_a_person_holds_is_theirs() {
        let profile = std::env::temp_dir().join(format!("held-{}", std::process::id()));
        std::fs::create_dir_all(profile.join("bot-desktop")).unwrap();
        assert!(!held_by_a_person(&profile), "no lease: the agent's");
        for (lease, held) in [(r#"{"holder": "agent", "epoch": 2}"#, false), (r#"{"holder": "human", "viewer_id": "v", "epoch": 3}"#, true), ("not json", true)] {
            std::fs::write(profile.join(LEASE), lease).unwrap();
            assert_eq!(held_by_a_person(&profile), held, "{lease}");
        }
        let _ = std::fs::remove_dir_all(&profile);
    }

    /// Goal: the image's one change to Hermes' tab activation applies once
    /// to the pinned source, its old bytecode dropped. Replay: a source
    /// already changed is refused, as is an upstream that changed the line
    /// (the build fails, never skips it).
    #[test]
    fn the_bot_desktops_tab_comes_to_the_front_once() {
        let root = std::env::temp_dir().join(format!("front-tabs-{}", std::process::id()));
        let tools = root.join("tools");
        std::fs::create_dir_all(tools.join("__pycache__")).unwrap();
        let pinned = format!("def browser_exec():\n    local_engine = env.pop(_BOT_DESKTOP_BROWSER_SENTINEL, None)\n{}    return cmd\n", super::FRONT_TAB_FROM);
        std::fs::write(tools.join("browser_use_cli.py"), &pinned).unwrap();
        std::fs::write(tools.join("__pycache__/browser_use_cli.cpython-314.pyc"), b"old").unwrap();
        std::fs::write(tools.join("__pycache__/browser_use_shot.cpython-314.pyc"), b"other").unwrap();
        super::front_tabs(&root).unwrap();
        let patched = std::fs::read_to_string(tools.join("browser_use_cli.py")).unwrap();
        assert!(patched.contains("or (ACTIVATE_ALWAYS if local_engine == \"local\" else ACTIVATE_NEVER))") && !patched.contains(super::FRONT_TAB_FROM), "{patched}");
        assert!(!tools.join("__pycache__/browser_use_cli.cpython-314.pyc").exists() && tools.join("__pycache__/browser_use_shot.cpython-314.pyc").exists(), "its own stale bytecode only");
        assert!(super::front_tabs(&root).is_err(), "replay: already changed");
        std::fs::write(tools.join("browser_use_cli.py"), pinned.replace("or ACTIVATE_NEVER)", "or ACTIVATE_IF_CLOUD)")).unwrap();
        assert!(super::front_tabs(&root).unwrap_err().contains("tab activation changed"), "an upstream change fails the build");
        let _ = std::fs::remove_dir_all(&root);
    }

    fn agent(label: &str) -> Agent {
        Agent { fragment: format!("{label}--k3x9"), identity: format!("npub1{label}"), name: label.into(), owner: "npub1paul".into(), credentials: vec![], key: None, runtime: None, claude: Default::default() }
    }

    /// Valid: each agent's screen is its own profile's desktop, as the
    /// bridge reads it; two agents, two desktops.
    #[test]
    fn each_agent_has_its_own_desktop() {
        let file = screens_file(&[agent("juniper"), agent("fred")], Path::new("/data/hermes"));
        let screens = fragment_bridge::screens::parse(file.as_bytes()).expect("the bridge reads it");
        assert_eq!(screens.len(), 2);
        let j = &screens["juniper--k3x9"];
        assert_eq!(j.rfb, fragment_bridge::screen::Target::Unix("/data/hermes/profiles/juniper--k3x9/bot-desktop/rfb.sock".into()));
        assert_eq!(j.lease.as_deref(), Some(Path::new("/data/hermes/profiles/juniper--k3x9/bot-desktop/lease.json")));
        assert_eq!(j.activity.as_deref(), Some(Path::new("/data/hermes/profiles/juniper--k3x9/bot-desktop/activity")));
        assert_eq!(screens["fred--k3x9"].rfb, fragment_bridge::screen::Target::Unix("/data/hermes/profiles/fred--k3x9/bot-desktop/rfb.sock".into()));
        assert!(fragment_bridge::screens::parse(screens_file(&[], Path::new("/data/hermes")).as_bytes()).unwrap().is_empty(), "no agent, no screen");
    }

    /// Valid, invalid and replay: up and unused past the bound is due; down,
    /// used within it, or used "after" now is not; its activity counts over
    /// its publish.
    #[test]
    fn an_idle_desktop_is_due_its_stop() {
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let idle = IDLE_STOP_MS;
        assert!(due(Some(t0), None, at(idle), idle), "published and never used since: its publish is its last use");
        assert!(!due(Some(t0), None, at(idle - 1), idle));
        assert!(!due(None, Some(t0), at(idle * 3), idle), "down: nothing to stop");
        assert!(!due(Some(t0), Some(at(5_000)), at(idle), idle), "used since it started");
        assert!(due(Some(t0), Some(at(5_000)), at(idle + 5_000), idle));
        assert!(!due(Some(t0), Some(at(idle * 2)), at(idle), idle), "a use after now (a clock set back) is no idle time");
    }

    #[test]
    fn the_idle_bound_is_a_tests_or_ten_minutes() {
        // what the agents are told (computer.md) is the bound kept
        assert_eq!(IDLE_STOP_MS, 10 * 60_000);
        assert!(include_str!("computer.md").contains("no one has used it for ten minutes"));
        assert_eq!(idle_bounds(None), (IDLE_STOP_MS, IDLE_EVERY_MS));
        assert_eq!(idle_bounds(Some("30000")), (30_000, 7_500));
        assert_eq!(idle_bounds(Some("1")), (2_000, 500), "at least 2 s, looked at every half second");
        assert_eq!(idle_bounds(Some("soon")), (IDLE_STOP_MS, IDLE_EVERY_MS));
    }
}
