//! The platform's markers in `/run/computer` (docs/computers.md, "The
//! hold"): `hold` (`BRIDGE_HOLD`: claim nothing, quiet what runs, and
//! answer it) and `saving` (`BRIDGE_SAVING`: the computer's CPU and network
//! are the save's). The platform writes each holding its hold's end, one
//! decimal line of ms since the Unix epoch, and each is believed until
//! then, its one expiry: one whose removal the platform lost ends on its
//! own (FIN-1176), so no lost removal keeps an agent from its turns.

use std::io::Read;
use std::path::Path;
use std::time::Duration;

use crate::limits::{MARKER_AHEAD_MAX_MS, MARKER_MAX_BYTES, SAVING_MARKER_MAX_AGE_MS};

/// What a marker's file says.
enum Mark {
    /// No file.
    Gone,
    /// No end: empty, as a platform from before the end was written makes
    /// it (or as the platform's `printf` begins it), or unreadable here.
    Unended(std::fs::Metadata),
    Ends(u64),
    /// No marker the platform writes: no file, past its bytes, no time.
    Foreign,
}

fn read(path: &Path) -> Mark {
    let Ok(meta) = std::fs::metadata(path) else { return Mark::Gone };
    if !meta.is_file() {
        return Mark::Foreign;
    }
    let mut text = String::new();
    match std::fs::File::open(path).and_then(|f| f.take(MARKER_MAX_BYTES as u64 + 1).read_to_string(&mut text)) {
        Ok(_) if text.is_empty() => Mark::Unended(meta),
        Ok(_) if text.len() <= MARKER_MAX_BYTES => text.trim().parse().map_or(Mark::Foreign, Mark::Ends),
        Ok(_) => Mark::Foreign,
        // removed as it was read: gone; its bytes no text: no time;
        // unreadable here: as one with no end
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Mark::Gone,
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => Mark::Foreign,
        Err(_) => Mark::Unended(meta),
    }
}

/// Whether an end is ahead of `now_ms`, and no further than
/// `MARKER_AHEAD_MAX_MS`: one further is no hold's (a clock that far off,
/// or a file the platform did not write).
fn ahead(end: u64, now_ms: u64) -> bool {
    now_ms < end && end <= now_ms.saturating_add(MARKER_AHEAD_MAX_MS)
}

/// Whether the platform holds this computer at `now_ms`, on this clock
/// (`hold`, at `BRIDGE_HOLD`): its end ahead. A hold with no end, which a
/// platform from before the end was written makes, holds while it exists,
/// as every hold did (the debt ledger).
pub fn held_at(hold: &Path, now_ms: u64) -> bool {
    match read(hold) {
        Mark::Ends(end) => ahead(end, now_ms),
        Mark::Unended(_) => true,
        Mark::Gone | Mark::Foreign => false,
    }
}

/// Whether the platform holds this computer now (`held_at`).
pub fn held(hold: &Path) -> bool {
    held_at(hold, crate::log::now_ms())
}

/// Whether a save runs at `now_ms`, on this clock (`saving`, at
/// `BRIDGE_SAVING`): its end ahead. One with no end, which a platform from
/// before the end was written makes, is believed `SAVING_MARKER_MAX_AGE_MS`
/// from its mtime, that platform's bound, never when dated ahead of this
/// clock (the debt ledger).
pub fn save_marked(saving: &Path, now_ms: u64) -> bool {
    match read(saving) {
        Mark::Ends(end) => ahead(end, now_ms),
        Mark::Unended(meta) => meta.modified().ok().and_then(|m| m.elapsed().ok()).is_some_and(|age| age < Duration::from_millis(SAVING_MARKER_MAX_AGE_MS)),
        Mark::Gone | Mark::Foreign => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch directory of the test's own, made empty.
    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("bridge-marker-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn dated(marker: &Path, at: std::time::SystemTime) {
        std::fs::File::options().write(true).open(marker).unwrap().set_modified(at).unwrap();
    }

    /// Goal (FIN-1176): `hold` and `saving` are each believed until the end
    /// they carry, and never after. Valid: an end ahead, as the platform
    /// writes it (one line). Invalid: no file, a directory, no time, a time
    /// past its bound ahead, a file past its bytes, bytes no text. Replay:
    /// a newer hold's end written over it is believed again. Restart: a
    /// marker the platform never removed (its one try failed, or a snapshot
    /// kept it), read by a bridge that starts after its end, is over.
    #[test]
    fn a_marker_is_believed_until_its_end() {
        let dir = scratch("ends");
        let now: u64 = 1_765_000_000_000;
        type Reader = fn(&Path, u64) -> bool;
        for (name, believed) in [("hold", held_at as Reader), ("saving", save_marked as Reader)] {
            let marker = dir.join(name);
            assert!(!believed(&marker, now), "{name}: none");
            std::fs::write(&marker, format!("{}\n", now + 20 * 60_000)).unwrap();
            assert!(believed(&marker, now), "{name}: ahead");
            assert!(believed(&marker, now + 20 * 60_000 - 1), "{name}: to its end");
            assert!(!believed(&marker, now + 20 * 60_000), "{name}: at its end, over");
            assert!(!believed(&marker, now + 60 * 60_000), "{name}: a bridge started after it");
            std::fs::write(&marker, format!("{}\n", now + 40 * 60_000)).unwrap();
            assert!(believed(&marker, now + 20 * 60_000), "{name}: a newer hold's end, written over it");
            std::fs::write(&marker, format!("{}", now + MARKER_AHEAD_MAX_MS)).unwrap();
            assert!(believed(&marker, now), "{name}: at its bound ahead, without a newline");
            for bad in ["soon".into(), "-1".into(), "1.5e12".into(), "\n".into(), format!("{now} {now}"), format!("{}{}", "0".repeat(MARKER_MAX_BYTES), now + 1)] {
                std::fs::write(&marker, &bad).unwrap();
                assert!(!believed(&marker, now), "{name}: {bad:?}");
            }
            std::fs::write(&marker, [0xff, 0xfe]).unwrap();
            assert!(!believed(&marker, now), "{name}: no text");
            std::fs::remove_file(&marker).unwrap();
            std::fs::create_dir(&marker).unwrap();
            assert!(!believed(&marker, now), "{name}: a directory");
            std::fs::remove_dir(&marker).unwrap();
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Goal (the finding of #1801's `a_saving_marker_ahead_of_the_clock_
    /// expires_too`, its end now in the file): a marker ahead of this clock
    /// (the guest's clock set back) is not believed for long. An end
    /// further ahead than `MARKER_AHEAD_MAX_MS`, an hour say, is no hold's,
    /// of either marker. A `saving` with no end dated an hour ahead is not
    /// believed either: before, it was fresh for that hour and its bound
    /// more.
    #[test]
    fn a_marker_ahead_of_the_clock_expires_too() {
        let dir = scratch("ahead");
        let now = crate::log::now_ms();
        for name in ["hold", "saving"] {
            let marker = dir.join(name);
            std::fs::write(&marker, format!("{}\n", now + 60 * 60_000)).unwrap();
            assert!(!held_at(&marker, now) && !save_marked(&marker, now), "{name}: an end an hour ahead");
            std::fs::write(&marker, format!("{}\n", now + MARKER_AHEAD_MAX_MS + 1)).unwrap();
            assert!(!held_at(&marker, now) && !save_marked(&marker, now), "{name}: just past its bound ahead");
        }
        let saving = dir.join("saving");
        std::fs::write(&saving, b"").unwrap();
        dated(&saving, std::time::SystemTime::now() + Duration::from_secs(3_600));
        assert!(!save_marked(&saving, now), "no end, dated an hour ahead");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Goal (the debt ledger): a marker with no end, from a platform before
    /// the end was written, is read as every marker was: `hold` while it
    /// exists, whatever its date, and `saving` for that platform's bound
    /// from its mtime. Its end, once written over it, alone counts.
    #[test]
    fn a_marker_with_no_end_is_read_as_before() {
        let dir = scratch("unended");
        let now = crate::log::now_ms();
        let (hold, saving) = (dir.join("hold"), dir.join("saving"));
        for marker in [&hold, &saving] {
            std::fs::write(marker, b"").unwrap();
        }
        assert!(held_at(&hold, now) && save_marked(&saving, now), "touched now");
        let old = std::time::SystemTime::now() - Duration::from_millis(SAVING_MARKER_MAX_AGE_MS + 1_000);
        dated(&hold, old);
        dated(&saving, old);
        assert!(held_at(&hold, now) && held_at(&hold, u64::MAX), "a hold while it exists");
        assert!(!save_marked(&saving, now), "a save past its bound from its mtime");
        // its end, though touched now (a rollback's touch keeps what it held)
        std::fs::write(&saving, format!("{}\n", now - 60_000)).unwrap();
        assert!(!save_marked(&saving, now), "an end long past");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
