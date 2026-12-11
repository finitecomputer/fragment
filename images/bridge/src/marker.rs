//! The platform's markers in `/run/computer` (docs/computers.md, "The
//! hold"): `hold` (`BRIDGE_HOLD`: claim nothing, quiet what runs, and
//! answer it) and `saving` (`BRIDGE_SAVING`: the computer's CPU and network
//! are the save's). The platform writes in each how long it holds, one
//! decimal line of ms, and each is believed that long from its last write
//! (its mtime), on this machine's clock alone: its one expiry. One whose
//! removal the platform lost ends on its own (FIN-1176), so no lost removal
//! keeps an agent from its turns; one touched again (a move onto a disk
//! keeps its hold so) holds that long from the touch.

use std::io::Read;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use crate::limits::{MARKER_AHEAD_MAX_MS, MARKER_MAX_BYTES, SAVING_MARKER_MAX_AGE_MS};

/// What a marker's file says.
enum Mark {
    /// No file.
    Gone,
    /// No lifetime: empty, as a platform from before it was written makes
    /// it (or as the platform's `printf` begins it), or unreadable here.
    Unended(std::fs::Metadata),
    /// Its end on this clock: its mtime and the lifetime it holds.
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
        Ok(_) if text.len() <= MARKER_MAX_BYTES => match (text.trim().parse::<u64>(), written_ms(&meta)) {
            (Ok(lasts), Some(at)) => Mark::Ends(at.saturating_add(lasts)),
            (Ok(_), None) => Mark::Unended(meta),
            (Err(_), _) => Mark::Foreign,
        },
        Ok(_) => Mark::Foreign,
        // removed as it was read: gone; its bytes no text: no time;
        // unreadable here: as one with no lifetime
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Mark::Gone,
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => Mark::Foreign,
        Err(_) => Mark::Unended(meta),
    }
}

/// When a marker was last written, in ms since the Unix epoch on this
/// clock (its mtime): none before the epoch.
fn written_ms(meta: &std::fs::Metadata) -> Option<u64> {
    meta.modified().ok()?.duration_since(UNIX_EPOCH).ok().map(|d| d.as_millis() as u64)
}

/// Whether an end is ahead of `now_ms`, and no further than
/// `MARKER_AHEAD_MAX_MS`: one further is no hold's (a lifetime no hold
/// has, a file the platform did not write, or one written that far ahead
/// of this clock, as a clock set back after it leaves it).
fn ahead(end: u64, now_ms: u64) -> bool {
    now_ms < end && end <= now_ms.saturating_add(MARKER_AHEAD_MAX_MS)
}

/// Whether the platform holds this computer at `now_ms`, on this clock
/// (`hold`, at `BRIDGE_HOLD`): its end ahead. A hold with no lifetime,
/// which a platform from before it was written makes, holds while it
/// exists, as every hold did (the debt ledger).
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
/// `BRIDGE_SAVING`): its end ahead. One with no lifetime, which a platform
/// from before it was written makes, is believed `SAVING_MARKER_MAX_AGE_MS`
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

    /// Its mtime set to `at_ms` on this clock: as written (or touched) then.
    fn dated(marker: &Path, at_ms: u64) {
        let at = UNIX_EPOCH + Duration::from_millis(at_ms);
        std::fs::File::options().write(true).open(marker).unwrap().set_modified(at).unwrap();
    }

    /// `text` written at `at_ms`.
    fn written(marker: &Path, text: &str, at_ms: u64) {
        std::fs::write(marker, text).unwrap();
        dated(marker, at_ms);
    }

    /// Goal (FIN-1176): `hold` and `saving` are each believed the lifetime
    /// they carry from their last write, and never after. Valid: a
    /// lifetime, as the platform writes it (one line). Invalid: no file, a
    /// directory, no time, a lifetime past its bound, a file past its
    /// bytes, bytes no text. Replay: touched again (a move keeps its hold
    /// so), it holds that long from the touch; a newer lifetime written
    /// over it counts from its write. Restart: a marker the platform never
    /// removed (its one try failed, or a snapshot kept it), read by a bridge
    /// that starts after its end, is over.
    #[test]
    fn a_marker_is_believed_its_lifetime() {
        let dir = scratch("lifetime");
        let at: u64 = 1_765_000_000_000;
        let lasts = 20 * 60_000;
        type Reader = fn(&Path, u64) -> bool;
        for (name, believed) in [("hold", held_at as Reader), ("saving", save_marked as Reader)] {
            let marker = dir.join(name);
            assert!(!believed(&marker, at), "{name}: none");
            written(&marker, &format!("{lasts}\n"), at);
            assert!(believed(&marker, at), "{name}: as written");
            assert!(believed(&marker, at + lasts - 1), "{name}: to its end");
            assert!(!believed(&marker, at + lasts), "{name}: at its end, over");
            assert!(!believed(&marker, at + 3 * lasts), "{name}: a bridge started after it");
            dated(&marker, at + 3 * lasts);
            assert!(believed(&marker, at + 4 * lasts - 1) && !believed(&marker, at + 4 * lasts), "{name}: touched, its lifetime from the touch");
            written(&marker, &format!("{}\n", 2 * lasts), at);
            assert!(believed(&marker, at + lasts), "{name}: a newer lifetime, written over it");
            written(&marker, &format!("{MARKER_AHEAD_MAX_MS}"), at);
            assert!(believed(&marker, at), "{name}: its bound, without a newline");
            for bad in ["soon".into(), "-1".into(), "1.5e6".into(), "\n".into(), format!("{lasts} {lasts}"), format!("{}{lasts}", "0".repeat(MARKER_MAX_BYTES)), format!("{}", MARKER_AHEAD_MAX_MS + 1)] {
                written(&marker, &bad, at);
                assert!(!believed(&marker, at), "{name}: {bad:?}");
            }
            std::fs::write(&marker, [0xff, 0xfe]).unwrap();
            assert!(!believed(&marker, crate::log::now_ms()), "{name}: no text");
            std::fs::remove_file(&marker).unwrap();
            std::fs::create_dir(&marker).unwrap();
            assert!(!believed(&marker, at), "{name}: a directory");
            std::fs::remove_dir(&marker).unwrap();
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Goal (the finding of #1801's `a_saving_marker_ahead_of_the_clock_
    /// expires_too`): a marker dated ahead of this clock (the guest's clock
    /// set back after its write) is not believed for long. Dated an hour
    /// ahead, its end is past its bound and no hold's, of either marker;
    /// dated minutes ahead, it is believed to its end, no further. A
    /// `saving` with no lifetime dated an hour ahead is not believed
    /// either: before, it was fresh for that hour and its bound more.
    #[test]
    fn a_marker_ahead_of_the_clock_expires_too() {
        let dir = scratch("ahead");
        let now = crate::log::now_ms();
        let lasts = 20 * 60_000;
        for name in ["hold", "saving"] {
            let marker = dir.join(name);
            written(&marker, &format!("{lasts}\n"), now + 60 * 60_000);
            assert!(!held_at(&marker, now) && !save_marked(&marker, now), "{name}: dated an hour ahead");
            written(&marker, &format!("{lasts}\n"), now + 5 * 60_000);
            assert!(held_at(&marker, now) && save_marked(&marker, now), "{name}: dated minutes ahead");
            assert!(!held_at(&marker, now + 25 * 60_000) && !save_marked(&marker, now + 25 * 60_000), "{name}: to its end, no further");
        }
        let saving = dir.join("saving");
        written(&saving, "", now + 60 * 60_000);
        assert!(!save_marked(&saving, now), "no lifetime, dated an hour ahead");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Goal (the debt ledger): a marker with no lifetime, from a platform
    /// before it was written, is read as every marker was: `hold` while it
    /// exists, whatever its date, and `saving` for that platform's bound
    /// from its mtime. Replay (Codex on FIN-1176): that platform, rolled
    /// back to, touches a marker this one wrote and never removed, past its
    /// end: it holds its lifetime from the touch, so that platform's next
    /// save is held, not hot-copied.
    #[test]
    fn a_marker_with_no_lifetime_is_read_as_before() {
        let dir = scratch("unended");
        let now = crate::log::now_ms();
        let (hold, saving) = (dir.join("hold"), dir.join("saving"));
        for marker in [&hold, &saving] {
            std::fs::write(marker, b"").unwrap();
        }
        assert!(held_at(&hold, now) && save_marked(&saving, now), "touched now");
        let old = now - SAVING_MARKER_MAX_AGE_MS - 1_000;
        dated(&hold, old);
        dated(&saving, old);
        assert!(held_at(&hold, now) && held_at(&hold, u64::MAX), "a hold while it exists");
        assert!(!save_marked(&saving, now), "a save past its bound from its mtime");
        for marker in [&hold, &saving] {
            written(marker, "60000\n", now - 60 * 60_000);
            assert!(!held_at(marker, now) && !save_marked(marker, now), "a lifetime long past");
            dated(marker, now);
            assert!(held_at(marker, now + 59_999) && save_marked(marker, now + 59_999), "touched by that platform, held again");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
