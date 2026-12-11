//! Work left running on the computer, outside any turn (docs/bridge.md,
//! "Work left running"): its own CPU time (its cgroup's) and network
//! bytes, read every `LOAD_SLICE_MS`, whatever started the work. Each
//! slice goes to the engine, over a floor or not (`Input::Slice`).

use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::sync::{mpsc, watch};

use crate::engine::Input;
use crate::limits::{LOAD_CPU_FLOOR_PERMILLE, LOAD_NET_FLOOR_BYTES_PER_S};
use crate::marker::save_marked;
#[cfg(test)]
use crate::limits::LOAD_SLICE_MS;

/// Whether a slice `ms` long, from counters `was` to `now` (CPU µs,
/// network bytes), was over either floor. A microsecond of CPU a
/// millisecond is a thousandth of a core.
pub fn over(was: (u64, u64), now: (u64, u64), ms: u64) -> bool {
    let ms = ms.max(1);
    now.0.saturating_sub(was.0) / ms >= LOAD_CPU_FLOOR_PERMILLE || now.1.saturating_sub(was.1).saturating_mul(1000) / ms >= LOAD_NET_FLOOR_BYTES_PER_S
}

/// `usage_usec` of a cgroup v2 `cpu.stat`.
pub fn cgroup_cpu(stat: &str) -> Option<u64> {
    stat.lines().find_map(|l| l.strip_prefix("usage_usec ")).and_then(|v| v.trim().parse().ok())
}

/// Bytes received and sent on every interface of `/proc/net/dev` but
/// loopback (a server the agent talks to on the computer is its own).
pub fn net_bytes(dev: &str) -> Option<u64> {
    let mut total = 0u64;
    for line in dev.lines().skip(2) {
        let (name, rest) = line.split_once(':')?;
        let f: Vec<u64> = rest.split_whitespace().map(|v| v.parse().ok()).collect::<Option<_>>()?;
        // receive: bytes and 7 more; transmit: bytes …
        if name.trim() != "lo" {
            total = total.saturating_add(*f.first()?).saturating_add(*f.get(8)?);
        }
    }
    Some(total)
}

/// This computer's counters: its cgroup's CPU time and its network bytes.
pub fn counters() -> Option<(u64, u64)> {
    let cpu = cgroup_cpu(&std::fs::read_to_string("/sys/fs/cgroup/cpu.stat").ok()?)?;
    Some((cpu, net_bytes(&std::fs::read_to_string("/proc/net/dev").ok()?)?))
}

/// A slice's edge: its counters, its time as the engine's clock reads it
/// and as a monotonic one does (a guest clock set back would shrink a
/// slice), and whether a save was marked there.
#[derive(Clone, Copy)]
struct Edge {
    counters: (u64, u64),
    at: u64,
    since: std::time::Instant,
    marked: bool,
}

/// Looks at an edge: the marker before the counters (`read`), so a save
/// that ends as they are read was marked at this edge, and its last work,
/// on either side of it, says nothing.
fn edge(saving: &Path, read: impl FnOnce() -> Option<(u64, u64)>) -> Option<Edge> {
    let at = crate::log::now_ms();
    let marked = save_marked(saving, at);
    let counters = read()?;
    Some(Edge { counters, at, since: std::time::Instant::now(), marked })
}

/// Reads the counters (`read`: `counters`) every `every` for the bridge's
/// life, and gives the engine each slice (`wrap` puts it in `inbox`). A
/// slice a platform save overlapped says nothing: else a save would hold
/// the computer it saves, and its end save it again (FIN-1134). One did
/// when the hold (`held`) was up at any moment of it, or the save's marker
/// (`saving`, `save_marked`) was believed at either of its edges. Each edge
/// reads the marker, then the counters, then the hold: the platform writes
/// the marker with the hold and it stands until the save is over (its
/// `/data/work` and the disk read after it, the hold let go), and the guest
/// is held (`held` up) before a save's first work. So a save begun in a
/// slice held it by the time its work was read, and one under way at
/// either edge of it is marked there. With no counters to read, it says so
/// once and gives none.
pub async fn watch<M, R: Fn() -> Option<(u64, u64)>>(inbox: mpsc::Sender<M>, wrap: fn(Input) -> M, every: Duration, mut held: watch::Receiver<bool>, saving: PathBuf, read: R, mut stop: watch::Receiver<bool>) {
    let mut last = edge(&saving, &read);
    crate::ev!("load.counters", { "read": last.is_some() });
    let mut every = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
    // bounded by the bridge's life: one read per slice, ended by `stop`
    while let Some(was) = last {
        tokio::select! {
            _ = every.tick() => {}
            _ = crate::net::stopped(&mut stop) => return,
        }
        let Some(now) = edge(&saving, &read) else { continue };
        // held now, or at any moment since the last look (a change), looked
        // at after the counters: a save whose work they read held it by then
        let holding = held.has_changed().unwrap_or(false) | *held.borrow_and_update();
        last = Some(now);
        let ms = now.since.duration_since(was.since).as_millis() as u64;
        let saved = holding || was.marked || now.marked;
        let slice = Input::Slice { from: was.at, over: (!saved).then(|| over(was.counters, now.counters, ms)) };
        if inbox.send(wrap(slice)).await.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: u64 = LOAD_SLICE_MS;

    /// Goal: a slice at either floor is over it, and one just under both
    /// is not. Invalid: a counter that went back is no work, and a slice
    /// of no time is read as a millisecond.
    #[test]
    fn a_slice_is_over_either_floor() {
        let zero = (0, 0);
        assert!(over(zero, (LOAD_CPU_FLOOR_PERMILLE * S, 0), S), "the CPU's floor");
        assert!(over(zero, (0, LOAD_NET_FLOOR_BYTES_PER_S * S / 1000), S), "the network's floor");
        assert!(!over(zero, (LOAD_CPU_FLOOR_PERMILLE * S - 1, LOAD_NET_FLOOR_BYTES_PER_S * S / 1000 - 1), S), "just under both");
        assert!(!over((5, 5), (4, 4), S), "went back");
        assert!(!over(zero, (1, 1), 0), "no time");
    }

    /// A scratch directory of the test's own, made empty.
    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("bridge-load-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Goal (Codex on FIN-1176's bridge PR): an edge looks at the marker
    /// before its counters, so a save that ends as they are read (its
    /// marker removed then) was marked there; at the next edge it is not.
    /// Invalid: no counters, no edge.
    #[test]
    fn an_edge_looks_at_the_marker_first() {
        let dir = scratch("edge");
        let marker = dir.join("saving");
        std::fs::write(&marker, "60000\n").unwrap();
        let ending = edge(&marker, || {
            std::fs::remove_file(&marker).unwrap();
            Some((1, 2))
        });
        assert!(ending.is_some_and(|e| e.marked && e.counters == (1, 2)), "marked as its counters were read");
        assert!(edge(&marker, || Some((3, 4))).is_some_and(|e| !e.marked), "gone at the next");
        assert!(edge(&marker, || None).is_none(), "no counters");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Goal (Codex's second look at FIN-1176's bridge PR): an edge looks at
    /// the hold after its counters, so a save's first work, its guest held
    /// as they were read, says nothing: the guest is held before a save's
    /// first work (`answer_holds` says so before it answers the hold).
    #[tokio::test]
    async fn a_hold_is_looked_at_after_the_counters() {
        let dir = scratch("held-after");
        let (tx, mut rx) = mpsc::channel(4);
        let (held_tx, held_rx) = watch::channel(false);
        let (stop_tx, stop_rx) = watch::channel(false);
        let reads = std::sync::atomic::AtomicU64::new(0);
        // the watch's first read, then its first slice's end: the guest held
        // as it was read, and a save's first gigabyte sent
        let read = move || {
            let n = reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if n == 1 {
                held_tx.send_replace(true);
            }
            Some((0, n * 1_000_000_000))
        };
        tokio::spawn(watch(tx, |i| i, Duration::from_millis(50), held_rx, dir.join("saving"), read, stop_rx));
        match rx.recv().await {
            Some(Input::Slice { over, .. }) => assert_eq!(over, None, "held as its counters were read"),
            other => panic!("a slice: {other:?}"),
        }
        stop_tx.send_replace(true);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Goal (Codex on #1349, FIN-1134): a save's own work says nothing of
    /// the computer's. Valid: a busy computer, a core's CPU time at each
    /// read, gives slices over the floor. Invalid: a slice the platform's
    /// hold began in, stood through or ended in says nothing, however busy;
    /// nor one its save's marker stood at either end of (its `/data/work`
    /// copied with the hold let go), nor the one it was removed in. A marker
    /// never removed says nothing past its end (FIN-1176).
    ///
    /// The slices are the watch's own, on a paused clock that moves only
    /// while every task waits: so the next slice is read after each step
    /// here, and none is queued before it. On a running clock a busy runner
    /// let slices read before a step queue behind it, and a CI run asserted
    /// "marked" of a slice read before its marker was written.
    #[tokio::test(start_paused = true)]
    async fn a_slice_under_a_save_is_no_work() {
        let dir = scratch("slices");
        let marker = dir.join("saving");
        let (tx, mut rx) = mpsc::channel(16);
        let (held_tx, held_rx) = watch::channel(false);
        let (stop_tx, stop_rx) = watch::channel(false);
        // a busy computer: a core's CPU time for a slice more at each read.
        // A slice's `ms` is real time, not the paused clock's: over the
        // floor unless twenty slices of it pass between two reads
        let reads = std::sync::atomic::AtomicU64::new(0);
        let busy = move || Some((reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst) * S * 1000, 0));
        tokio::spawn(watch(tx, |i| i, Duration::from_millis(S), held_rx, marker.clone(), busy, stop_rx));
        let over = |i: Option<Input>| match i {
            Some(Input::Slice { over, .. }) => over,
            other => panic!("a slice: {other:?}"),
        };
        assert_eq!(over(rx.recv().await), Some(true), "a busy computer is over the floor");
        held_tx.send_replace(true);
        assert_eq!(over(rx.recv().await), None, "held at its end, it says nothing");
        assert_eq!(over(rx.recv().await), None, "nor under the hold");
        held_tx.send_replace(false);
        assert_eq!(over(rx.recv().await), None, "nor in the slice the hold ended in");
        assert_eq!(over(rx.recv().await), Some(true), "and after it, work again");
        // the hold let go, its marker standing while its work is copied
        let lasting = |ms: u64| std::fs::write(&marker, format!("{ms}\n")).unwrap();
        lasting(60_000);
        assert_eq!(over(rx.recv().await), None, "marked at its end, it says nothing");
        assert_eq!(over(rx.recv().await), None, "still marked");
        std::fs::remove_file(&marker).unwrap();
        assert_eq!(over(rx.recv().await), None, "nor the one it was removed in");
        assert_eq!(over(rx.recv().await), Some(true), "work again after it");
        // a marker its platform never removed: its lifetime passed, as one
        // written that long ago (its mtime), it says nothing past its end
        lasting(60_000);
        assert_eq!(over(rx.recv().await), None, "marked");
        let ago = std::time::SystemTime::now() - Duration::from_millis(60_001);
        std::fs::File::options().write(true).open(&marker).unwrap().set_modified(ago).unwrap();
        assert_eq!(over(rx.recv().await), None, "nor the one its end passed in");
        assert_eq!(over(rx.recv().await), Some(true), "work again past its end");
        assert!(marker.exists(), "with no removal");
        stop_tx.send_replace(true);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn counters_parse() {
        assert_eq!(cgroup_cpu("usage_usec 631383441\nuser_usec 517364789\n"), Some(631_383_441));
        assert_eq!(cgroup_cpu("user_usec 1\n"), None);
        let dev = "Inter-|   Receive                                                |  Transmit\n face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n    lo:  820992   13530    0    0    0     0          0         0   820992   13530    0    0    0     0       0          0\n  eth0: 7254812  120885    0    0    0     0          0         0  5787279   81328    0    0    0     0       0          0\n";
        assert_eq!(net_bytes(dev), Some(7_254_812 + 5_787_279), "loopback left out");
        assert_eq!(net_bytes("a\nb\n eth0: 1 2\n"), None, "a line short of its fields");
    }
}
