//! Work left running on the computer, outside any turn (docs/bridge.md,
//! "Work left running"): its own CPU time (its cgroup's) and network
//! bytes, read every `LOAD_SLICE_MS`, whatever started the work. Each
//! slice goes to the engine, over a floor or not (`Input::Slice`).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::sync::{mpsc, watch};

use crate::engine::Input;
use crate::limits::{LOAD_CPU_FLOOR_PERMILLE, LOAD_NET_FLOOR_BYTES_PER_S, SAVING_AHEAD_MAX_MS, SAVING_MARKER_MAX_AGE_MS, SAVING_MARKER_MAX_BYTES};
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

fn read() -> Option<(u64, u64)> {
    let cpu = cgroup_cpu(&std::fs::read_to_string("/sys/fs/cgroup/cpu.stat").ok()?)?;
    Some((cpu, net_bytes(&std::fs::read_to_string("/proc/net/dev").ok()?)?))
}

/// Whether the platform's save marker (`BRIDGE_SAVING`; docs/computers.md,
/// "The hold") says a save runs at `now_ms`, on this clock: the file holds
/// the save's end, one decimal line, and is believed until then, its one
/// expiry. An end more than `SAVING_AHEAD_MAX_MS` ahead is no save's (a
/// clock that far off, or a file the platform did not write). No file, or
/// one that is no file, past `SAVING_MARKER_MAX_BYTES`, or no time: no
/// save. An empty one, as a platform before the end was written leaves it
/// (its `touch`), is believed `SAVING_MARKER_MAX_AGE_MS` from its mtime,
/// as this bridge read every marker before (the debt ledger).
pub fn save_marked(path: &Path, now_ms: u64) -> bool {
    let Ok(meta) = std::fs::metadata(path) else { return false };
    let mut text = String::new();
    let read = meta.is_file() && std::fs::File::open(path).and_then(|f| f.take(SAVING_MARKER_MAX_BYTES as u64 + 1).read_to_string(&mut text)).is_ok();
    if !read || text.len() > SAVING_MARKER_MAX_BYTES {
        return false;
    }
    match text.trim() {
        "" => match meta.modified().and_then(|m| m.elapsed().map_err(std::io::Error::other)) {
            Ok(age) => age < Duration::from_millis(SAVING_MARKER_MAX_AGE_MS),
            // dated ahead of this clock (skew), or no mtime: a save under way
            Err(_) => true,
        },
        end => end.parse::<u64>().is_ok_and(|until| now_ms < until && until <= now_ms.saturating_add(SAVING_AHEAD_MAX_MS)),
    }
}

/// Reads the counters every `every` for the bridge's life, and gives the
/// engine each slice (`wrap` puts it in `inbox`). A slice a platform save
/// overlapped says nothing: else a save would hold the computer it saves,
/// and its end save it again (FIN-1134). One did when the hold (`held`)
/// was up at any moment of it, or the save's marker (`saving`,
/// `save_marked`) was believed at its start or its end: the platform writes
/// the marker with the hold and it stands until the save is over (its
/// `/data/work` and the disk read after it, the hold let go), so a save
/// begun in a slice held it, and one under way at either end of it is
/// marked there. With no counters to read, it says so once and gives none.
pub async fn watch<M>(inbox: mpsc::Sender<M>, wrap: fn(Input) -> M, every: Duration, mut held: watch::Receiver<bool>, saving: PathBuf, mut stop: watch::Receiver<bool>) {
    // a slice's start as the engine's clock reads it, its length as a
    // monotonic one does (a guest clock set back would shrink it), and
    // whether a save was marked as it began
    let look = || {
        let at = crate::log::now_ms();
        (at, std::time::Instant::now(), save_marked(&saving, at))
    };
    let mut last = read().map(|c| (c, look()));
    crate::ev!("load.counters", { "read": last.is_some() });
    let mut every = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
    // bounded by the bridge's life: one read per slice, ended by `stop`
    while let Some((was, (at, since, began_marked))) = last {
        tokio::select! {
            _ = every.tick() => {}
            _ = crate::net::stopped(&mut stop) => return,
        }
        // held now, or at any moment since the last look (a change)
        let holding = held.has_changed().unwrap_or(false) | *held.borrow_and_update();
        let Some(c) = read() else { continue };
        let now = look();
        last = Some((c, now));
        let ms = since.elapsed().as_millis() as u64;
        let saved = holding || began_marked || now.2;
        let slice = Input::Slice { from: at, over: (!saved).then(|| over(was, c, ms)) };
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

    /// Goal (FIN-1176): the save's marker is believed until the end it
    /// carries, and never after. Valid: an end ahead, as the platform writes
    /// it (one line). Invalid: no file, a directory, no time, a time past
    /// its bound ahead, a file past its bytes. Replay: a newer hold's end
    /// written over it is believed again. Restart: a marker the platform
    /// never removed (its one try failed, or a snapshot kept it), read by a
    /// bridge that starts after its end, is over. An empty one, as the
    /// release before writes it, is believed by its mtime for that
    /// release's bound (the debt ledger).
    #[test]
    fn a_save_is_marked_until_its_end() {
        let dir = scratch("marked");
        let marker = dir.join("saving");
        let now: u64 = 1_765_000_000_000;
        assert!(!save_marked(&marker, now), "none");
        std::fs::write(&marker, format!("{}\n", now + 15 * 60_000)).unwrap();
        assert!(save_marked(&marker, now), "ahead");
        assert!(save_marked(&marker, now + 15 * 60_000 - 1), "to its end");
        assert!(!save_marked(&marker, now + 15 * 60_000), "at its end, over");
        assert!(!save_marked(&marker, now + 60 * 60_000), "a bridge started after it");
        std::fs::write(&marker, format!("{}\n", now + 30 * 60_000)).unwrap();
        assert!(save_marked(&marker, now + 15 * 60_000), "a newer hold's end, written over it");
        std::fs::write(&marker, format!("{}", now + SAVING_AHEAD_MAX_MS)).unwrap();
        assert!(save_marked(&marker, now), "at its bound ahead, without a newline");
        for bad in [format!("{}", now + SAVING_AHEAD_MAX_MS + 1), "soon".into(), "-1".into(), "1.5e12".into(), format!("{now} {now}"), format!("{}{}", "0".repeat(SAVING_MARKER_MAX_BYTES), now + 1)] {
            std::fs::write(&marker, &bad).unwrap();
            assert!(!save_marked(&marker, now), "{bad:?}");
        }
        std::fs::write(&marker, [0xff, 0xfe]).unwrap();
        assert!(!save_marked(&marker, now), "no text");
        std::fs::remove_file(&marker).unwrap();
        std::fs::create_dir(&marker).unwrap();
        assert!(!save_marked(&marker, now), "a directory");
        std::fs::remove_dir(&marker).unwrap();
        // the release before's touch: its mtime, whatever the end asked
        let touched = std::fs::File::create(&marker).unwrap();
        assert!(save_marked(&marker, 0) && save_marked(&marker, u64::MAX), "fresh");
        touched.set_modified(std::time::SystemTime::now() - Duration::from_millis(SAVING_MARKER_MAX_AGE_MS + 1_000)).unwrap();
        assert!(!save_marked(&marker, now), "past that release's bound");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Goal (Codex on #1349, FIN-1134): a save's own work says nothing of
    /// the computer's. Valid: this machine's counters, a thread spinning,
    /// give slices over the floor. Invalid: a slice the platform's hold
    /// overlapped says nothing, however busy, nor one the hold ended in;
    /// nor one its save's marker stood at either end of (its `/data/work`
    /// copied with the hold let go), nor the one it was removed in. A marker
    /// never removed says nothing past its end (FIN-1176).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_slice_under_a_save_is_no_work() {
        let spin = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let spinning = spin.clone();
        // bounded by the test: it stops it
        let spinner = std::thread::spawn(move || {
            while spinning.load(std::sync::atomic::Ordering::Relaxed) {
                std::hint::black_box(0u64);
            }
        });
        let dir = scratch("slices");
        let marker = dir.join("saving");
        let (tx, mut rx) = mpsc::channel(16);
        let (held_tx, held_rx) = watch::channel(false);
        let (stop_tx, stop_rx) = watch::channel(false);
        tokio::spawn(watch(tx, |i| i, Duration::from_millis(200), held_rx, marker.clone(), stop_rx));
        let over = |i: Option<Input>| match i {
            Some(Input::Slice { over, .. }) => over,
            other => panic!("a slice: {other:?}"),
        };
        assert_eq!(over(rx.recv().await), Some(true), "a spinning core is over the floor");
        held_tx.send_replace(true);
        rx.recv().await;
        assert_eq!(over(rx.recv().await), None, "under the hold, it says nothing");
        held_tx.send_replace(false);
        assert_eq!(over(rx.recv().await), None, "nor in the slice the hold ended in");
        assert_eq!(over(rx.recv().await), Some(true), "and after it, work again");
        // the hold let go, its marker standing while its work is copied
        let end = |ms: u64| std::fs::write(&marker, format!("{}\n", crate::log::now_ms() + ms)).unwrap();
        end(60_000);
        rx.recv().await;
        assert_eq!(over(rx.recv().await), None, "marked, it says nothing");
        assert_eq!(over(rx.recv().await), None, "still marked");
        std::fs::remove_file(&marker).unwrap();
        // the one it was removed in says nothing; work again after it
        let mut after = vec![];
        while after.last() != Some(&Some(true)) && after.len() < 4 {
            after.push(over(rx.recv().await));
        }
        assert!(after.len() <= 3 && after.last() == Some(&Some(true)) && after[0].is_none(), "{after:?}");
        // a marker its platform never removed: over at its end
        end(1_500);
        rx.recv().await;
        assert_eq!(over(rx.recv().await), None, "marked");
        let mut after = vec![];
        while after.last() != Some(&Some(true)) && after.len() < 12 {
            after.push(over(rx.recv().await));
        }
        assert!(after.len() < 12 && after.last() == Some(&Some(true)), "work again past its end, with no removal: {after:?}");
        stop_tx.send_replace(true);
        spin.store(false, std::sync::atomic::Ordering::Relaxed);
        spinner.join().unwrap();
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
