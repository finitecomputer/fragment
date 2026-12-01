//! A computer's move onto a disk (docs/computers.md, "A move onto a disk";
//! FIN-851): the rules the Computer DO moves a computer with saves by. At a
//! sleep whose save worked, while its container still runs, its image's
//! `computer-move` copies `/data` onto a new disk under the computer's own
//! disk prefix and reads it back from storage; then one write makes it a
//! disk computer, its next wake a disk's. Before that write its saves are
//! the only authority, and a failed move changes nothing of them.
//!
//! Its state is only meta keys a release before it ignores (Paul's rule,
//! "keep rollback: derive, don't store"): a move under way never puts the
//! disk in the `disk` table, which a release before would take as a disk
//! computer's. After the switch, it is one, as any made on a disk.

use serde_json::Value;

use crate::computer::limits::SLEEP_DEADLINE_MS;

/// Tries a computer gets: past them it stays on its saves, and operators
/// are told (its line).
pub const TRIES_MAX: u32 = 3;
/// A move given less than this of its sleep's time waits for a later sleep,
/// no try spent: a save that took most of the sleep's time leaves none.
pub const MOVE_MIN_MS: i64 = 3 * 60_000;
/// A move is given this at most: past it, it failed.
pub const MOVE_MAX_MS: i64 = 12 * 60_000;
/// The saves it had are kept this long after it moved (Paul, 2026-12-01:
/// "keep old saves 7 days"): an operator's choice of one in that time
/// takes it back off its disk (`way_back`).
pub const SAVES_KEPT_MS: i64 = 7 * 24 * 3_600_000;
/// What the copy's run of the guest is given more than it is told, and the
/// check's: its own deadline answers first.
pub const EXEC_SLACK_MS: i64 = 15_000;
/// The image's steps (images/bridge/src/moving.rs), by their path.
pub const MOVE: &str = "/usr/local/bin/computer-move";
/// Whether the image has them: an image from before (no move) is never asked.
pub const HAS_MOVE: &str = "test -x /usr/local/bin/computer-move";
/// What one step's answer keeps of its output (its one line).
pub const ANSWER_KEEP_BYTES: usize = 4096;

const _: () = assert!(MOVE_MIN_MS < MOVE_MAX_MS && MOVE_MIN_MS > 2 * EXEC_SLACK_MS, "a move's least time holds both steps' slack");
const _: () = assert!(MOVE_MAX_MS > SLEEP_DEADLINE_MS, "a move outlasts a stop's deadline, which asks its stop again: its own isolate answers that it is under way");

/// Why a sleep does not move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stays {
    /// Its save did not work: the way back would not hold its newest writes.
    Unsaved,
    /// It is on a disk.
    OnDisk,
    /// Its image is none its deployment puts on disks (`computers.disks`;
    /// production's is empty, so no computer there ever moves).
    NotOnDisks,
    /// Its tries are spent.
    TriesSpent,
    /// Its sleep's time left is less than `MOVE_MIN_MS`.
    NoTime,
}

impl Stays {
    /// Its word on a move's line.
    pub fn word(self) -> &'static str {
        match self {
            Stays::Unsaved => "Unsaved",
            Stays::OnDisk => "OnDisk",
            Stays::NotOnDisks => "NotOnDisks",
            Stays::TriesSpent => "TriesSpent",
            Stays::NoTime => "NoTime",
        }
    }
}

/// Whether a sleep moves: its save worked, it is on no disk, its image is
/// one its deployment puts on disks, it has tries left and time for one.
pub fn due(saved: bool, on_disk: bool, image_on_disks: bool, tries: u32, left_ms: i64) -> Result<(), Stays> {
    match () {
        _ if on_disk => Err(Stays::OnDisk),
        _ if !image_on_disks => Err(Stays::NotOnDisks),
        _ if !saved => Err(Stays::Unsaved),
        _ if tries >= TRIES_MAX => Err(Stays::TriesSpent),
        _ if left_ms < MOVE_MIN_MS => Err(Stays::NoTime),
        _ => Ok(()),
    }
}

/// A move's two steps' bounds within `budget_ms` (at most `MOVE_MAX_MS`):
/// the copy, which ships what it writes, three fifths; the check, which
/// reads it all back, what is left. Each is the guest's own deadline; its
/// run is given `EXEC_SLACK_MS` more.
pub fn bounds(budget_ms: i64) -> (i64, i64) {
    let budget = budget_ms.min(MOVE_MAX_MS);
    assert!(budget >= MOVE_MIN_MS, "a move is given its least time");
    let copy = budget * 3 / 5 - EXEC_SLACK_MS;
    (copy, budget - copy - 2 * EXEC_SLACK_MS)
}

/// One step's answer, as its run said it: its exit and its output's last
/// line, `{"move": <done>, ...}` when it did all it says. Anything else is
/// why it failed.
pub fn answer(exit: Option<i64>, output: &str, done: &str) -> Result<Value, String> {
    let line = output.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default();
    let said: Option<Value> = serde_json::from_slice(line.as_bytes()).ok();
    match (exit, said) {
        (Some(0), Some(v)) if v["move"] == done => Ok(v),
        (_, Some(v)) if v["move"] == "failed" => Err(v["why"].as_str().unwrap_or("it said nothing").chars().take(500).collect()),
        (code, _) => Err(format!("exit {code:?}: {}", line.chars().take(500).collect::<String>())),
    }
}

/// Whether the saves it moved from go now (`SAVES_KEPT_MS` past its move).
pub fn saves_expired(moved_at_ms: i64, now_ms: i64) -> bool {
    now_ms >= moved_at_ms.saturating_add(SAVES_KEPT_MS)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Goal: a sleep moves only when its save worked (the way back holds
    /// its newest writes), it is on no disk, its image is its deployment's
    /// on disks (none in production), and it has a try and the time left;
    /// whichever holds it back is said.
    #[test]
    fn a_sleep_moves_only_saved_onto_its_deployments_disks_with_tries_and_time() {
        assert_eq!(due(true, false, true, 0, MOVE_MIN_MS), Ok(()));
        assert_eq!(due(true, false, true, TRIES_MAX - 1, MOVE_MAX_MS), Ok(()));
        assert_eq!(due(false, false, true, 0, MOVE_MAX_MS), Err(Stays::Unsaved));
        assert_eq!(due(true, true, true, 0, MOVE_MAX_MS), Err(Stays::OnDisk));
        assert_eq!(due(true, false, false, 0, MOVE_MAX_MS), Err(Stays::NotOnDisks), "production: no image on disks");
        assert_eq!(due(true, false, true, TRIES_MAX, MOVE_MAX_MS), Err(Stays::TriesSpent));
        assert_eq!(due(true, false, true, 0, MOVE_MIN_MS - 1), Err(Stays::NoTime));
    }

    /// Goal: the two steps and their slack fit the budget, never past
    /// `MOVE_MAX_MS`, the copy the larger.
    #[test]
    fn both_steps_fit_the_budget() {
        for budget in [MOVE_MIN_MS, 5 * 60_000, MOVE_MAX_MS, 14 * 60_000] {
            let (copy, check) = bounds(budget);
            assert!(copy > 0 && check > 0 && copy > check, "{budget}: {copy} {check}");
            assert!(copy + check + 2 * EXEC_SLACK_MS <= budget.min(MOVE_MAX_MS), "{budget}");
        }
    }

    /// Goal: a step worked only when it exited 0 and its last line says it
    /// did; its own failure is said by its words, anything else by its exit.
    #[test]
    fn a_step_is_read_by_its_exit_and_its_last_line() {
        let copied = json!({ "move": "copied", "files": 3 }).to_string();
        assert_eq!(answer(Some(0), &format!("noise\n{copied}\n"), "copied").unwrap()["files"], 3);
        assert!(answer(Some(0), &copied, "checked").is_err(), "another step's word");
        assert!(answer(Some(1), &copied, "copied").is_err(), "an exit that failed");
        assert!(answer(None, &copied, "copied").is_err(), "killed");
        let failed = json!({ "move": "failed", "step": "check", "why": "work/a: found x, the copy made y" }).to_string();
        assert_eq!(answer(Some(1), &failed, "checked").unwrap_err(), "work/a: found x, the copy made y");
        assert!(answer(Some(127), "sh: computer-move: not found", "copied").unwrap_err().contains("127"));
        assert!(answer(Some(0), "", "copied").is_err());
    }

    #[test]
    fn its_old_saves_go_a_week_after_its_move() {
        let at = 1_000_000;
        assert!(!saves_expired(at, at + SAVES_KEPT_MS - 1));
        assert!(saves_expired(at, at + SAVES_KEPT_MS));
        assert!(!saves_expired(i64::MAX, 0));
    }
}
