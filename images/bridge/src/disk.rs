//! A computer's disk (docs/computers.md, "A disk"): `/data` mounted from
//! FPAC when its start says so (`FRAGMENT_DISK=fpac`), by whichever boot
//! owns the container's life: the stub's bridge as its PID 1
//! (`BRIDGE_MOUNTS_DISK`), the Hermes boot's pre-init. The daemon (`fpac`,
//! each image's Dockerfile pins its release by its SHA-256) runs from the
//! mount to the stop, and makes its final flush on SIGTERM, which the boot
//! waits for before it exits (`flush`), once every other process in the
//! container has ended (`end_others`). Its state, its log and status, is
//! on a tmpfs of its own at `/run/fpac`, never on the disk its cache fills
//! (FPAC's docs/release.md).
//!
//! What the mount did, the boot says with its first read of its view
//! (`query`): the start line's numbers (cell `computer/guest`).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// What the disk is mounted on.
pub const DATA: &str = "/data";
/// Its disk's route (the platform's, by FPAC's contract and its own
/// `POST /unusable`): what the daemon reaches, and where a boot says its
/// head will not open (`Api::disk_unusable`).
pub const ROUTE: &str = "http://fpac.fragment.internal";
/// The daemon, as the images put it.
pub const FPAC: &str = "/usr/local/bin/fpac";
/// Its state (the daemon's default `--state`): a tmpfs of `STATE_BYTES`.
pub const STATE: &str = "/run/fpac";
const STATE_BYTES: u64 = 16 << 20;
/// Its log (its stderr: one JSON event a line), its pid, and what its
/// mount did, as the boot that started it saw.
const LOG: &str = "/run/fpac/log";
const PID: &str = "/run/fpac/daemon.pid";
const MOUNTED: &str = "/run/fpac/mounted.json";
/// The daemon's own status, as its flusher writes it each pass.
const STATUS: &str = "/run/fpac/status.json";
/// What a read of its log takes at most: a mount says a few lines.
const LOG_BYTES_MAX: usize = 1 << 20;
/// A mount is waited for this long: inside the cell's wait for the guest's
/// first read (`DISK_ALIVE_MS`, 120 s), which its boot makes after.
pub const MOUNT_MS_MAX: u64 = 100_000;
/// Its final flush is waited for this long when the platform names no
/// bound (one from before `FRAGMENT_DISK_FLUSH_MS`): inside that platform's
/// wait for the container's exit (`DISK_EXIT_WAIT_MS`, 150 s), less the
/// boot's own stop.
pub const FLUSH_MS_MAX: u64 = 140_000;
/// The most a platform's `FRAGMENT_DISK_FLUSH_MS` asks it to wait: a flush
/// that cannot land (R2 unreachable: FPAC tries again) keeps the container
/// that long at most (`fragment_core::computer::fpac::guest_flush_ms`, the
/// deployment's unsaved bound and its stop's waits; FIN-783).
pub const FLUSH_MS_CAP: u64 = 6 * 3_600_000;

/// How long its final flush is waited for: the platform's bound
/// (`FRAGMENT_DISK_FLUSH_MS`), within `FLUSH_MS_MAX..=FLUSH_MS_CAP`; none
/// named, or not a number, `FLUSH_MS_MAX`.
pub fn flush_ms(named: Option<&str>) -> u64 {
    named.and_then(|v| v.trim().parse::<u64>().ok()).map_or(FLUSH_MS_MAX, |ms| ms.clamp(FLUSH_MS_MAX, FLUSH_MS_CAP))
}
/// A boot that told the platform its head is unusable waits this long to
/// be destroyed by that start, rather than exit: an exit heard first would
/// be a failed start of its own, a strike, and the same head again.
pub const TOLD_WAIT_MS: u64 = 30_000;
/// How an open that found the disk's head unusable begins its error (FPAC
/// v0.1.3, `open_store`): a head that will never mount, told from a remote
/// that did not answer.
const UNUSABLE: &str = "the disk does not open";
/// How a mount of the device's ext4 that failed begins its error (FPAC
/// v0.1.3, `linux::mount_ext4`).
const EXT4_MOUNT: &str = "mount ext4 at";

/// Its start says it is on a disk.
pub fn wanted() -> bool {
    std::env::var("FRAGMENT_DISK").is_ok_and(|v| v == "fpac")
}

/// Its daemon, started, its mount not yet seen.
pub struct Mounting {
    child: Child,
    t0: Instant,
}

/// What its mount did: how long the boot waited for it (from the daemon's
/// start), and the extents a read fetched meanwhile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mounted {
    pub ms: u64,
    pub misses: u64,
}

/// Why it did not mount.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unmounted {
    /// Its head will not open (FPAC's words): its start falls back past it
    /// (`Api::disk_unusable`).
    Unusable(String),
    /// Its device is blank: its head a claim, nothing of it replayed or
    /// mapped (a new disk's first life ended before anything shipped), so
    /// no retry mounts it and nothing of it was kept: its start goes again
    /// as a new disk.
    Blank(String),
    /// Its device opened, what shipped replayed, but its filesystem would
    /// not mount: a format cut short (FPAC ships each second from before
    /// its `mke2fs`). A disk none of whose lives came up holds nothing of
    /// anyone's, and starts again as a new disk; the platform decides
    /// (`fragment_core::computer::fpac::fallback`).
    Unmountable(String),
    /// Anything else: the remote, the device, the time.
    Failed(String),
}

/// Starts its daemon on `DATA`, its state on a fresh tmpfs. Nothing runs
/// yet that reads `/data`.
pub fn start() -> Result<Mounting, String> {
    std::fs::create_dir_all(STATE).map_err(|e| format!("{STATE}: {e}"))?;
    tmpfs(STATE)?;
    let log = std::fs::File::create(LOG).map_err(|e| format!("{LOG}: {e}"))?;
    let t0 = Instant::now();
    let child = Command::new(FPAC).args(["mount", "--dir", DATA]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(log).spawn().map_err(|e| format!("{FPAC}: {e}"))?;
    std::fs::write(PID, child.id().to_string()).map_err(|e| format!("{PID}: {e}"))?;
    Ok(Mounting { child, t0 })
}

impl Mounting {
    /// The daemon's pid.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Waits, at most `MOUNT_MS_MAX`, for its mount, and keeps what it did
    /// for its first read (`query`). The daemon goes on as the child of
    /// whatever its starter becomes (an exec keeps the pid); one past its
    /// bound is killed.
    pub fn wait(mut self) -> Result<Mounted, Unmounted> {
        // bounded by MOUNT_MS_MAX
        loop {
            let events = log_events();
            if let Some(m) = events.iter().find(|e| e["fpac"] == "mounted") {
                // a new disk's format is in the bucket before anything runs
                // on it: a life that came up never leaves one cut short
                // (Codex on #1552)
                if events.iter().any(|e| e["fpac"] == "opened" && e["new"] == true) {
                    self.wait_shipped()?;
                }
                let mounted = Mounted { ms: self.t0.elapsed().as_millis() as u64, misses: m["misses"].as_u64().unwrap_or(0) };
                let _ = std::fs::write(MOUNTED, json!({ "mountMs": mounted.ms, "misses": mounted.misses }).to_string());
                return Ok(mounted);
            }
            if let Ok(Some(status)) = self.child.try_wait() {
                return Err(unmounted(&log_events(), &status.to_string()));
            }
            if self.t0.elapsed() > Duration::from_millis(MOUNT_MS_MAX) {
                let _ = self.child.kill();
                return Err(Unmounted::Failed(format!("no mount within {} s", MOUNT_MS_MAX / 1000)));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Waits, within `MOUNT_MS_MAX` of its daemon's start, until a segment
    /// landed and nothing written is unshipped (`shipped`).
    fn wait_shipped(&mut self) -> Result<(), Unmounted> {
        // bounded by MOUNT_MS_MAX
        loop {
            let status: Value = std::fs::read_to_string(STATUS).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
            if shipped(&status) {
                return Ok(());
            }
            if let Ok(Some(status)) = self.child.try_wait() {
                return Err(unmounted(&log_events(), &status.to_string()));
            }
            if self.t0.elapsed() > Duration::from_millis(MOUNT_MS_MAX) {
                let _ = self.child.kill();
                return Err(Unmounted::Failed(format!("its new disk's format did not ship within {} s", MOUNT_MS_MAX / 1000)));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// A daemon's status (`STATUS`) that says what it was written has landed:
/// a segment shipped, nothing unshipped.
fn shipped(status: &Value) -> bool {
    status["segments"].as_u64().is_some_and(|n| n >= 1) && status["unshipped_extents"].as_u64() == Some(0)
}

/// Why a daemon that exited (`status`) did not mount, from its log's
/// `events`: its error, if it said one. A disk it opened as not new with
/// nothing mapped or replayed is a blank device (a new disk's first life
/// ended before its filesystem shipped: its head a claim alone), which no
/// retry mounts: unusable, so the platform starts it as a new disk again.
fn unmounted(events: &[Value], status: &str) -> Unmounted {
    let why = events.iter().rev().find(|e| e["fpac"] == "error").and_then(|e| e["why"].as_str().map(str::to_string));
    let blank = events.iter().rev().find(|e| e["fpac"] == "opened").is_some_and(|o| o["new"] == false && o["extents_mapped"] == 0 && o["replayed"] == 0);
    let opened = events.iter().rev().find(|e| e["fpac"] == "opened").is_some_and(|o| o["new"] == false);
    match why {
        Some(why) if why.starts_with(UNUSABLE) => Unmounted::Unusable(why),
        Some(why) if blank => Unmounted::Blank(format!("a blank disk (nothing of it shipped): {why}")),
        Some(why) if opened && why.starts_with(EXT4_MOUNT) => Unmounted::Unmountable(format!("its filesystem would not mount: {why}")),
        Some(why) => Unmounted::Failed(why),
        None => Unmounted::Failed(format!("fpac exited ({status}) saying nothing")),
    }
}

/// What a life's final flush did (`flush`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flushed {
    /// Its daemon is gone, and said its last flush landed.
    pub flushed: bool,
    /// Its ext4 was unmounted, not frozen: nothing held `/data` when its
    /// daemon was signalled.
    pub unmounted: bool,
    /// From its daemon's signal until it was gone, or its bound.
    pub ms: u64,
    /// What was ended before that signal.
    pub ended: Ended,
}

/// Ends its life's disk: every other process in its container first
/// (`end_others`), then SIGTERM to its daemon, which unmounts `/data`,
/// ships what is left and posts a clean head; then waits for it to be
/// gone, at most `flush_ms`. A computer on no disk, or one whose daemon is
/// gone already, `None`. Its own child or not: a daemon that exited is gone
/// once it is a zombie.
pub fn flush() -> Option<Flushed> {
    let pid: libc::pid_t = std::fs::read_to_string(PID).ok()?.trim().parse().ok()?;
    if !alive(pid) {
        return None;
    }
    let ended = end_others(pid);
    let t0 = Instant::now();
    let bound = flush_ms(std::env::var("FRAGMENT_DISK_FLUSH_MS").ok().as_deref());
    // SAFETY: a signal to a pid this boot started.
    unsafe { libc::kill(pid, libc::SIGTERM) };
    // bounded by `bound`, at most FLUSH_MS_CAP
    while alive(pid) && t0.elapsed() < Duration::from_millis(bound) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let events = events_of(LOG);
    let flushed = events.iter().any(|e| e["fpac"] == "flushed" && e["error"].is_null());
    let unmounted = events.iter().any(|e| e["fpac"] == "ext4-unmounted" && e["ok"] == true);
    Some(Flushed { flushed: !alive(pid) && flushed, unmounted, ms: t0.elapsed().as_millis() as u64, ended })
}

/// What `end_others` gives each process to stop on SIGTERM before SIGKILL:
/// the grace s6 gave each in the Hermes image (`S6_KILL_GRACETIME`), whose
/// kill now comes after the flush.
pub const END_GRACE_MS: u64 = 1_000;
/// The most `end_others` waits for them all to be gone. Past it the daemon
/// is signalled anyway, its own guard meeting whatever is left.
pub const END_MS_MAX: u64 = 3_000;
const _: () = assert!(END_GRACE_MS < END_MS_MAX && FLUSH_MS_MAX + END_MS_MAX <= 145_000, "within the platform's exit wait (150 s), with the boot's own stop");

/// What `end_others` did: how many processes it sent SIGTERM and SIGKILL,
/// and any still there past `END_MS_MAX` (`<pid> <program>` each).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ended {
    pub termed: usize,
    pub killed: usize,
    pub left: Vec<String>,
}

/// Before its daemon's signal, every other process in the container ends
/// (FIN-1175): SIGTERM, then SIGKILL past `END_GRACE_MS`, each pass
/// looking again for any started meanwhile, at most `END_MS_MAX`. Only
/// `flush`'s, in the container whose daemon it found: anywhere else it
/// would end a host's processes. Which ones is `to_end`'s: whatever the
/// computer runs, however it started. A process can leave its starter's
/// group and session (Hermes starts its browser in a session of its own),
/// outlive its parent, or be started as root from an agent's terminal, and
/// still hold `/data`. One that held it
/// at the daemon's unmount made FPAC freeze the file system instead (its
/// guard). That process's next write then waited uninterruptibly, so no
/// signal ended it, and the container never exited (an init waits for
/// every process in its namespace). Its stop was kept until the unsaved
/// bound (30 minutes on preview).
fn end_others(daemon: libc::pid_t) -> Ended {
    let me = std::process::id() as libc::pid_t;
    let t0 = Instant::now();
    let (mut termed, mut killed) = (BTreeSet::new(), BTreeSet::new());
    // bounded by END_MS_MAX
    loop {
        let procs = processes();
        let rest = to_end(&procs, me, daemon);
        let past = t0.elapsed();
        if rest.is_empty() || past >= Duration::from_millis(END_MS_MAX) {
            let left = procs.iter().filter(|p| rest.contains(&p.pid)).map(|p| format!("{} {}", p.pid, p.name)).collect();
            return Ended { termed: termed.len(), killed: killed.len(), left };
        }
        let (signal, sent) = if past < Duration::from_millis(END_GRACE_MS) { (libc::SIGTERM, &mut termed) } else { (libc::SIGKILL, &mut killed) };
        for pid in rest {
            // each once; a pid read this pass still names its process:
            // the kernel hands pids out in turn, so one freed is not
            // handed out again within it
            if sent.insert(pid) {
                // SAFETY: a signal to a process of this container.
                unsafe { libc::kill(pid, signal) };
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// One process of the container, as `/proc/<pid>/stat` says.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Proc {
    pid: libc::pid_t,
    ppid: libc::pid_t,
    name: String,
    /// Exited, every thread of it, and not yet reaped: it holds nothing.
    /// A leader whose own thread exited while others still run says `Z`
    /// too, with its threads counted (Codex on FIN-1175): not one.
    zombie: bool,
    /// The kernel's own thread (`PF_KTHREAD`): seen where the container's
    /// init is its machine's.
    kernel: bool,
    /// A supervisor of the init's own services: a child of PID 1 running
    /// `s6-supervise` from PID 1's own directory (s6's, in the Hermes image).
    supervisor: bool,
}

/// `PF_KTHREAD`, in `/proc/<pid>/stat`'s flags.
const PF_KTHREAD: u64 = 0x0020_0000;

/// Which of `procs` `end_others` ends: all but PID 1 (the init), `me` and
/// the processes it runs under, `daemon`, the init's supervisors and
/// whatever they run (the image's own services: s6's own processes, a
/// placeholder and an unused dashboard in the Hermes image, none on
/// `/data`), the daemon's own children (FPAC's `mke2fs` while it mounts),
/// kernel threads and zombies.
fn to_end(procs: &[Proc], me: libc::pid_t, daemon: libc::pid_t) -> Vec<libc::pid_t> {
    let by_pid: HashMap<libc::pid_t, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
    // a process and those above it: at most one step per process, so a
    // cycle in a snapshot taken while processes come and go ends it
    let line = |pid: libc::pid_t| -> Vec<&Proc> {
        let mut up = vec![];
        let mut at = by_pid.get(&pid);
        while let Some(p) = at.filter(|_| up.len() < procs.len()) {
            up.push(*p);
            at = by_pid.get(&p.ppid);
        }
        up
    };
    let mine: HashSet<libc::pid_t> = line(me).iter().map(|p| p.pid).chain([me]).collect();
    procs.iter().filter(|p| p.pid != 1 && !mine.contains(&p.pid) && !p.zombie && !p.kernel && !line(p.pid).iter().any(|a| a.supervisor || a.pid == daemon)).map(|p| p.pid).collect()
}

/// The container's processes now; one gone while they are read is left out.
fn processes() -> Vec<Proc> {
    let supervise: Option<PathBuf> = std::fs::read_link("/proc/1/exe").ok().and_then(|init| init.parent().map(|d| d.join("s6-supervise")));
    let Ok(dir) = std::fs::read_dir("/proc") else { return vec![] };
    // bounded by the container's processes
    dir.filter_map(Result::ok)
        .filter_map(|e| e.file_name().to_str()?.parse::<libc::pid_t>().ok())
        .filter_map(|pid| {
            // bytes: a name cut at 15 bytes may end mid-character, and one
            // unread would be a process unended
            let mut p = parse_stat(&String::from_utf8_lossy(&std::fs::read(format!("/proc/{pid}/stat")).ok()?))?;
            p.supervisor = p.ppid == 1 && supervise.as_ref().is_some_and(|s| std::fs::read_link(format!("/proc/{pid}/exe")).is_ok_and(|exe| &exe == s));
            Some(p)
        })
        .collect()
}

/// A process from its `/proc/<pid>/stat`: `<pid> (<name>) <state> <ppid>`
/// and on, its flags the ninth field and its threads the twentieth. The
/// name may hold spaces and `)`.
fn parse_stat(stat: &str) -> Option<Proc> {
    let (head, rest) = stat.rsplit_once(')')?;
    let (pid, name) = head.split_once(" (")?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let flags: u64 = fields.get(6)?.parse().ok()?;
    let threads: u64 = fields.get(17)?.parse().ok()?;
    let exited = matches!(*fields.first()?, "Z" | "X");
    Some(Proc { pid: pid.trim().parse().ok()?, ppid: fields.get(1)?.parse().ok()?, name: name.to_string(), zombie: exited && threads <= 1, kernel: flags & PF_KTHREAD != 0, supervisor: false })
}

fn alive(pid: libc::pid_t) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| s.rsplit(')').next().and_then(|rest| rest.split_whitespace().next()) != Some("Z"))
}

static SAID: AtomicBool = AtomicBool::new(false);

/// What its mount did, for its view's read to say (`?diskMountMs=…`):
/// empty on no disk, and once a read said it (`said`). Misses and the
/// fetches made again are the daemon's as it says them now.
pub fn query() -> String {
    if SAID.load(Ordering::Relaxed) {
        return String::new();
    }
    let Some(mounted) = std::fs::read_to_string(MOUNTED).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) else { return String::new() };
    let status = std::fs::read_to_string(Path::new(STATE).join("status.json")).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).unwrap_or(Value::Null);
    numbers_query(&mounted, &status)
}

/// A read said what `query` gave it.
pub fn said() {
    SAID.store(true, Ordering::Relaxed);
}

fn numbers_query(mounted: &Value, status: &Value) -> String {
    let mut q = String::new();
    let misses = status["misses"].as_u64().or(mounted["misses"].as_u64());
    for (key, value) in [("diskMountMs", mounted["mountMs"].as_u64()), ("diskMisses", misses), ("diskRefetches", status["fetch_retries"].as_u64())] {
        if let Some(v) = value {
            q.push_str(&format!("{}{key}={v}", if q.is_empty() { "" } else { "&" }));
        }
    }
    q
}

/// Its log's events, each a JSON line, the first `LOG_BYTES_MAX` of it.
fn log_events() -> Vec<Value> {
    events_of(LOG)
}

fn events_of(path: &str) -> Vec<Value> {
    let Ok(f) = std::fs::File::open(path) else { return vec![] };
    let mut read = 0usize;
    let mut events = vec![];
    // bounded by LOG_BYTES_MAX
    for line in BufReader::new(f).lines().map_while(Result::ok) {
        read += line.len() + 1;
        if read > LOG_BYTES_MAX {
            break;
        }
        if let Ok(v) = serde_json::from_str::<Value>(&line) {
            events.push(v);
        }
    }
    events
}

/// A tmpfs of `STATE_BYTES` at `dir`, root's alone.
fn tmpfs(dir: &str) -> Result<(), String> {
    let c = |s: &str| std::ffi::CString::new(s).expect("no NUL in a mount's names");
    let (source, target, fstype, data) = (c("tmpfs"), c(dir), c("tmpfs"), c(&format!("size={STATE_BYTES},mode=0700")));
    // SAFETY: mount with valid C strings.
    let r = unsafe { libc::mount(source.as_ptr(), target.as_ptr(), fstype.as_ptr(), libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC, data.as_ptr().cast()) };
    if r == 0 {
        Ok(())
    } else {
        Err(format!("a tmpfs at {dir}: {}", std::io::Error::last_os_error()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_final_flush_waits_as_long_as_the_platform_names_within_its_cap() {
        assert_eq!(flush_ms(None), FLUSH_MS_MAX, "a platform from before names none: the old bound");
        assert_eq!(flush_ms(Some("2400000")), 2_400_000, "valid: the platform's");
        assert_eq!(flush_ms(Some(" 2400000\n")), 2_400_000);
        assert_eq!(flush_ms(Some("1000")), FLUSH_MS_MAX, "never under the old bound");
        assert_eq!(flush_ms(Some("999999999999")), FLUSH_MS_CAP, "never past its cap");
        assert_eq!(flush_ms(Some("soon")), FLUSH_MS_MAX, "not a number: the old bound");
        assert_eq!(flush_ms(Some("-5")), FLUSH_MS_MAX);
    }

    #[test]
    fn a_read_says_what_the_mount_did_and_what_the_daemon_counts_now() {
        let mounted = json!({ "mountMs": 412, "misses": 3 });
        assert_eq!(numbers_query(&mounted, &json!({ "misses": 9, "fetch_retries": 1, "unshipped_extents": 0 })), "diskMountMs=412&diskMisses=9&diskRefetches=1");
        assert_eq!(numbers_query(&mounted, &Value::Null), "diskMountMs=412&diskMisses=3", "no status yet: the mount's own");
        assert_eq!(numbers_query(&Value::Null, &Value::Null), "", "nothing known, nothing said");
    }

    #[test]
    fn an_unusable_head_is_told_from_every_other_failure_by_fpacs_words() {
        // FPAC v0.1.3's two errors at an open (daemon.rs, `open_store`)
        assert!("the disk does not open: a head that names a checkpoint not found".starts_with(UNUSABLE));
        assert!(!"the remote is unavailable: connection refused".starts_with(UNUSABLE));
    }

    /// Goal: a new disk's format counts as shipped only once a segment
    /// landed and nothing written is unshipped: a status from before its
    /// first flush (none landed), one still shipping, or none, is not.
    #[test]
    fn a_new_disks_format_is_shipped_once_a_segment_landed_and_nothing_is_left() {
        assert!(shipped(&json!({ "segments": 1, "unshipped_extents": 0 })));
        assert!(shipped(&json!({ "segments": 3, "unshipped_extents": 0, "dirty_extents": 0 })));
        assert!(!shipped(&json!({ "segments": 0, "unshipped_extents": 0 })), "before its first flush landed");
        assert!(!shipped(&json!({ "segments": 1, "unshipped_extents": 7 })), "still shipping");
        assert!(!shipped(&Value::Null), "no status yet");
        assert!(!shipped(&json!({ "segments": "1", "unshipped_extents": 0 })), "another release's");
    }

    #[test]
    fn a_disk_whose_first_life_ended_before_its_filesystem_shipped_is_unusable() {
        let error = |why: &str| json!({ "fpac": "error", "why": why });
        let opened = |new: bool, mapped: u64, replayed: u64| json!({ "fpac": "opened", "new": new, "extents_mapped": mapped, "replayed": replayed });
        let mount = "mount ext4 at /data: Invalid argument (os error 22)";
        // its head a claim and nothing replayed: a blank device, which no
        // retry mounts; the platform starts it again as a new disk
        assert!(matches!(unmounted(&[opened(false, 0, 0), error(mount)], "exit status: 1"), Unmounted::Blank(why) if why.contains("blank")));
        // an open that refused a corrupt segment is unusable, never blank:
        // what shipped is kept, never started over
        assert!(matches!(unmounted(&[error("the disk does not open: a segment's header is corrupt")], "exit status: 1"), Unmounted::Unusable(_)));
        // anything mapped or replayed: its files are there, and a mount that
        // fails may pass (a failed start, retried)
        // what shipped replayed, its filesystem would not mount: a format cut short
        assert!(matches!(unmounted(&[opened(false, 12, 0), error(mount)], "exit status: 1"), Unmounted::Unmountable(why) if why.contains(mount)));
        assert!(matches!(unmounted(&[opened(false, 0, 3), error(mount)], "exit status: 1"), Unmounted::Unmountable(why) if why.contains(mount)));
        // any other failure after it opened is no word of its device
        assert_eq!(unmounted(&[opened(false, 12, 0), error("the remote: timed out")], "exit status: 1"), Unmounted::Failed("the remote: timed out".into()));
        // a new disk it made itself, failing: a failed start too
        assert_eq!(unmounted(&[opened(true, 0, 0), error(mount)], "exit status: 1"), Unmounted::Failed(mount.into()));
        // an open that refused its head, as before; and one that said nothing
        assert!(matches!(unmounted(&[error("the disk does not open: no such checkpoint")], "exit status: 1"), Unmounted::Unusable(_)));
        assert!(matches!(unmounted(&[], "exit status: 9"), Unmounted::Failed(why) if why.contains("saying nothing")));
    }

    fn proc(pid: libc::pid_t, ppid: libc::pid_t) -> Proc {
        Proc { pid, ppid, name: format!("p{pid}"), zombie: false, kernel: false, supervisor: false }
    }

    /// Goal (FIN-1175): before its daemon's signal, everything the computer
    /// runs ends, however it started (its own session, orphaned to PID 1,
    /// under the gateway the pre-init started), and nothing of the init's,
    /// the boot's own line, or its daemon's (itself and what it runs) does.
    /// Method: the Hermes image's tree as `ps` showed it, with the browser
    /// that kept a computer's container from exiting.
    #[test]
    fn a_flush_ends_everything_but_the_init_the_boot_and_its_daemon() {
        let supervisor = |pid, ppid| Proc { supervisor: true, ..proc(pid, ppid) };
        let procs = [
            proc(1, 0),         // s6-svscan, the pre-init's exec
            proc(8, 1),         // the gateway, preloaded by the pre-init
            proc(9, 1),         // the disk's daemon, started by the pre-init
            proc(10, 9),        // its `mke2fs` (Codex on FIN-1175: a stop while it mounts)
            supervisor(35, 1),  // s6-supervise s6-linux-init-shutdownd
            proc(37, 35),       // s6-linux-init-shutdownd
            supervisor(48, 1),  // s6-supervise main-hermes
            proc(143, 48),      // its `sleep infinity`
            proc(144, 143),     // and anything under it
            proc(34, 1),        // rc.init, running the boot
            proc(166, 34),      // the boot
            proc(200, 166),     // the bridge, the boot's own child
            proc(72, 1),        // the agent's browser: its own session, orphaned
            proc(73, 72),       // one of its helpers
            proc(80, 8),        // a terminal's background job
            Proc { zombie: true, ..proc(33, 8) },
            Proc { kernel: true, ..proc(2, 0) },
            Proc { kernel: true, ..proc(3, 2) },
        ];
        assert_eq!(to_end(&procs, 166, 9), vec![8, 200, 72, 73, 80]);
        // the stub's bridge is PID 1 itself, with its daemon beside it
        assert_eq!(to_end(&[proc(1, 0), proc(9, 1), proc(10, 9), proc(20, 1), proc(21, 20)], 1, 9), vec![20, 21]);
        // invalid: a process that is not a supervisor is ended, wherever it runs
        assert_eq!(to_end(&[proc(1, 0), proc(166, 1), proc(5, 1), proc(6, 5)], 166, 9), vec![5, 6]);
        // a snapshot taken while processes come and go may hold a cycle: it ends
        assert_eq!(to_end(&[proc(1, 0), proc(166, 1), proc(5, 6), proc(6, 5)], 166, 9), vec![5, 6]);
        // the boot not in its own snapshot (it raced the read): still spared
        assert_eq!(to_end(&[proc(1, 0), proc(5, 1)], 166, 9), vec![5]);
    }

    #[test]
    fn a_processs_stat_names_its_parent_and_whether_it_is_gone_or_the_kernels() {
        let p = parse_stat("72 (chromium) S 1 72 72 0 -1 4194560 1180 0 0 0 3 1 0 0 20 0 22 0 4106 0\n").unwrap();
        assert_eq!((p.pid, p.ppid, p.name.as_str(), p.zombie, p.kernel), (72, 1, "chromium", false, false));
        // a name with spaces and a parenthesis
        let p = parse_stat("80 (my (odd) job) R 8 80 80 0 -1 4194304 0 0 0 0 0 0 0 0 20 0 1 0 4200 0").unwrap();
        assert_eq!((p.pid, p.ppid, p.name.as_str()), (80, 8, "my (odd) job"));
        // a name cut mid-character at its 15 bytes, read as bytes: still seen
        let p = parse_stat(&String::from_utf8_lossy(b"81 (aaaaaaaaaaaaaa\xc3) S 8 81 81 0 -1 4194304 0 0 0 0 0 0 0 0 20 0 1 0 4300 0")).unwrap();
        assert_eq!((p.pid, p.ppid, p.name.as_str()), (81, 8, "aaaaaaaaaaaaaa\u{fffd}"));
        // exited and unreaped (these from Linux 7.3): gone, but not a
        // leader whose own thread exited while another runs
        assert!(parse_stat("33 (z) Z 32 31 30 0 -1 4227148 20 0 0 0 0 0 0 0 20 0 1 0 2130792 0 0").unwrap().zombie);
        assert!(!parse_stat("34 (z) Z 31 31 30 0 -1 4227084 128 0 0 0 0 0 0 0 20 0 2 0 2130812 0 0").unwrap().zombie);
        assert!(parse_stat("2 (kthreadd) S 0 0 0 0 -1 2129984 0 0 0 0 0 8 0 0 20 0 1 0 14 0 0").unwrap().kernel);
        // invalid: cut short, or not a stat line
        assert_eq!(parse_stat("72 (chromium) S 1 72"), None);
        assert_eq!(parse_stat("not a stat"), None);
    }

    #[test]
    fn this_hosts_processes_are_read_with_their_parents() {
        // read only: nothing is signalled (`end_others` is the container's alone)
        let procs = processes();
        let me = procs.iter().find(|p| p.pid == std::process::id() as libc::pid_t).expect("this test's own process");
        assert!(!me.zombie && !me.kernel && me.ppid > 0, "{me:?}");
    }

    #[test]
    fn a_zombie_is_gone() {
        let mut child = Command::new("true").spawn().expect("true runs");
        let pid = child.id() as libc::pid_t;
        // bounded: `true` exits at once
        let t0 = Instant::now();
        while alive(pid) && t0.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!alive(pid), "exited and unreaped, it is gone");
        let _ = child.wait();
        assert!(!alive(pid));
        assert!(alive(std::process::id() as libc::pid_t));
    }
}
