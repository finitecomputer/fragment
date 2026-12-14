//! A computer's move onto a disk (docs/computers.md, "A move onto a disk";
//! FIN-851): the rules the Computer DO moves a computer with saves by. At a
//! sleep whose save worked, while its container still runs, its image's
//! `computer-move` copies `/data` onto a new disk under the computer's own
//! disk prefix and reads it back from storage; then one write makes it a
//! disk computer, its next wake a disk's. Before that write its saves are
//! the only authority, and a failed move changes nothing of them.
//!
//! Each step runs as a job of its own in the guest (`start_script`), so the
//! move outlasts the alarm of the sleep it began in: its stop stays open,
//! as a disk's final flush keeps it (FIN-783), and each look at the stop
//! reads the job's status (`status_script`) until it ends or the move's own
//! bound (`MOVE_MAX_MS`) passes.
//!
//! Its state is only meta keys a release before it ignores (Paul's rule,
//! "keep rollback: derive, don't store"): a move under way never puts the
//! disk in the `disk` table, which a release before would take as a disk
//! computer's. After the switch, it is one, as any made on a disk.

use serde_json::Value;

use crate::computer::held::HOLD_KEEP;
use crate::computer::limits::STOP_LOOK_MS;

/// Tries a computer gets: past them it stays on its saves, and operators
/// are told (its line).
pub const TRIES_MAX: u32 = 3;
/// A move, both its steps, ends within this of its beginning, or it failed:
/// a container's whole `/data` (about 17 GB) copies at the 50 MB/s a
/// container ships and reads back at 64 MB/s in about 10 minutes.
pub const MOVE_MAX_MS: i64 = 60 * 60_000;
/// A step's job is told to end this much before the move's bound, so its
/// own answer comes before the bound kills it.
pub const JOB_SLACK_MS: i64 = 30_000;
/// How often a pass at the stop reads its job's status while it waits.
pub const POLL_MS: u64 = 2_000;
/// The saves it had are kept this long after it moved (Paul, 2026-12-01:
/// "keep old saves 7 days"): an operator's choice of one in that time
/// takes it back off its disk (`way_back`).
pub const SAVES_KEPT_MS: i64 = 7 * 24 * 3_600_000;
/// The image's steps (images/bridge/src/moving.rs), by their path.
pub const MOVE: &str = "/usr/local/bin/computer-move";
/// Whether the image has them: an image from before (no move) is never asked.
pub const HAS_MOVE: &str = "test -x /usr/local/bin/computer-move";
/// What one status read keeps of its output (its last lines).
pub const ANSWER_KEEP_BYTES: usize = 4096;
/// Where a step's job keeps its output and its pid, in the guest.
const JOBS: &str = "/run/fpac-move";
/// What a status read says last while its job still runs.
const RUNNING: &str = "RUNNING";

const _: () = assert!(MOVE_MAX_MS > 2 * JOB_SLACK_MS && (POLL_MS as i64) < STOP_LOOK_MS, "a move's bound holds its jobs' slack; a pass polls more often than its stop is looked at");

/// A move's two steps, each a job of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Copy,
    Check,
}

impl Step {
    pub fn word(self) -> &'static str {
        match self {
            Step::Copy => "copy",
            Step::Check => "check",
        }
    }

    /// The word its job's last line says when it did all it says.
    pub fn done(self) -> &'static str {
        match self {
            Step::Copy => "copied",
            Step::Check => "checked",
        }
    }

    pub fn of(word: &str) -> Option<Step> {
        match word {
            "copy" => Some(Step::Copy),
            "check" => Some(Step::Check),
            _ => None,
        }
    }
}

/// A move under way, as its meta keeps it: its step, and when the move began
/// (its bound counts from there): `<step> <began_ms>`.
pub fn read_step(kept: &str) -> Option<(Step, i64)> {
    let (step, began) = kept.split_once(' ')?;
    Some((Step::of(step)?, began.parse().ok()?))
}

pub fn write_step(step: Step, began_ms: i64) -> String {
    format!("{} {began_ms}", step.word())
}

/// `sh -c` that starts `step`'s job, in a session of its own so it outlives
/// the exec that starts it, told to end within `ms`: its output (its last
/// line its answer) and its pid kept under `JOBS`.
pub fn start_script(step: Step, ms: i64) -> String {
    let w = step.word();
    format!("mkdir -p {JOBS} && rm -f {JOBS}/{w}.out {JOBS}/{w}.pid && (setsid {MOVE} {w} --ms {ms} > {JOBS}/{w}.out 2>&1 < /dev/null & echo $! > {JOBS}/{w}.pid)")
}

/// `sh -c` that reads `step`'s job: its output, then `RUNNING` while its
/// process lives (not a zombie: a job its parent never reaped has ended).
/// Whether it lives is read first: a job found ended has said all it says,
/// where one that ends between the two reads would seem to say nothing.
/// Each read keeps its sleep's hold up first (`HOLD_KEEP`): a move outlasts
/// the lifetime its markers carry, and its steps read the copies its image
/// staged for the save, which it keeps only while it is held (FIN-1176).
pub fn status_script(step: Step) -> String {
    let w = step.word();
    format!("{HOLD_KEEP}; p=$(cat {JOBS}/{w}.pid 2>/dev/null); s=$(awk '{{print $3}}' /proc/$p/stat 2>/dev/null); cat {JOBS}/{w}.out 2>/dev/null; if [ -n \"$p\" ] && [ -n \"$s\" ] && [ \"$s\" != Z ]; then echo {RUNNING}; fi; true")
}

/// `sh -c` that kills `step`'s job and every process of its group, and
/// exits 0 only once its job is seen gone (within 3 s). `kill -KILL -<pid>`:
/// Debian's dash refuses `--` there, and BusyBox takes this form too
/// (Codex on FIN-851).
pub fn kill_script(step: Step) -> String {
    let w = step.word();
    format!("p=$(cat {JOBS}/{w}.pid 2>/dev/null); [ -n \"$p\" ] || exit 0; kill -KILL -$p 2>/dev/null; i=0; while [ $i -lt 30 ]; do s=$(awk '{{print $3}}' /proc/$p/stat 2>/dev/null); if [ -z \"$s\" ] || [ \"$s\" = Z ]; then exit 0; fi; sleep 0.1; i=$((i+1)); done; exit 1")
}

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
}

impl Stays {
    /// Its word on a move's line.
    pub fn word(self) -> &'static str {
        match self {
            Stays::Unsaved => "Unsaved",
            Stays::OnDisk => "OnDisk",
            Stays::NotOnDisks => "NotOnDisks",
            Stays::TriesSpent => "TriesSpent",
        }
    }
}

/// Whether a sleep moves: its save worked, it is on no disk, its image is
/// one its deployment puts on disks, and it has tries left.
pub fn due(saved: bool, on_disk: bool, image_on_disks: bool, tries: u32) -> Result<(), Stays> {
    match () {
        _ if on_disk => Err(Stays::OnDisk),
        _ if !image_on_disks => Err(Stays::NotOnDisks),
        _ if !saved => Err(Stays::Unsaved),
        _ if tries >= TRIES_MAX => Err(Stays::TriesSpent),
        _ => Ok(()),
    }
}

/// A step's job, as a status read finds it (`status_script`'s output).
#[derive(Debug, Clone, PartialEq)]
pub enum Said {
    /// Still running.
    Running,
    /// Its last line `{"move": <done>, ...}`: it did all it says.
    Done(Value),
    /// `{"move": "waits", "why"}`: not at this sleep, for a reason that
    /// passes (a database its hold kept live, an entry gone as it walked);
    /// no try spent.
    Waits(String),
    /// `{"move": "waits", "room": {...}, "why"}`: its container's disk has
    /// too little room for the move's (FIN-1204); no try spent, and its
    /// disk read so its owner is told it is filling.
    NoRoom(String),
    /// Anything else (its own failure, or a job gone with no word): why.
    Failed(String),
}

pub fn answer(output: &str, done: &str) -> Said {
    let line = output.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default();
    if line == RUNNING {
        return Said::Running;
    }
    let said: Option<Value> = serde_json::from_slice(line.as_bytes()).ok();
    let why = |v: &Value| v["why"].as_str().unwrap_or("it said nothing").chars().take(500).collect();
    match said {
        Some(v) if v["move"] == done => Said::Done(v),
        Some(v) if v["move"] == "waits" && v["room"].is_object() => Said::NoRoom(why(&v)),
        Some(v) if v["move"] == "waits" => Said::Waits(why(&v)),
        Some(v) if v["move"] == "failed" => Said::Failed(why(&v)),
        _ => Said::Failed(format!("its job ended saying nothing it does: {}", line.chars().take(500).collect::<String>())),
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
    /// on disks (none in production), and it has a try left; whichever
    /// holds it back is said.
    #[test]
    fn a_sleep_moves_only_saved_onto_its_deployments_disks_with_tries() {
        assert_eq!(due(true, false, true, 0), Ok(()));
        assert_eq!(due(true, false, true, TRIES_MAX - 1), Ok(()));
        assert_eq!(due(false, false, true, 0), Err(Stays::Unsaved));
        assert_eq!(due(true, true, true, 0), Err(Stays::OnDisk));
        assert_eq!(due(true, false, false, 0), Err(Stays::NotOnDisks), "production: no image on disks");
        assert_eq!(due(true, false, true, TRIES_MAX), Err(Stays::TriesSpent));
    }

    /// Goal: a status read says running while its job lives, its job's own
    /// answer once it ended (done, waits or its failure), and a failure for
    /// a job gone with no word (killed, or the container gone).
    #[test]
    fn a_jobs_status_is_read_by_its_last_line() {
        let copied = json!({ "move": "copied", "files": 3 }).to_string();
        assert!(matches!(answer(&format!("noise\n{copied}\n"), "copied"), Said::Done(v) if v["files"] == 3));
        assert_eq!(answer("RUNNING\n", "copied"), Said::Running);
        assert_eq!(answer("a daemon's line\nRUNNING", "copied"), Said::Running, "output so far, then running");
        assert!(matches!(answer(&copied, "checked"), Said::Failed(_)), "another step's word");
        let failed = json!({ "move": "failed", "step": "check", "why": "work/a: found x, the copy made y" }).to_string();
        assert_eq!(answer(&failed, "checked"), Said::Failed("work/a: found x, the copy made y".into()));
        let waits = json!({ "move": "waits", "why": "a database kept live" }).to_string();
        assert_eq!(answer(&waits, "copied"), Said::Waits("a database kept live".into()));
        // too little room on its container's disk, as the image says it
        // (images/bridge/src/moving.rs): its own answer
        let room = json!({ "move": "waits", "why": "the container's disk has 5 bytes free, and a move's disk needs 9", "room": { "free": 5, "needs": 9 } }).to_string();
        assert_eq!(answer(&room, "copied"), Said::NoRoom("the container's disk has 5 bytes free, and a move's disk needs 9".into()));
        assert_eq!(answer(&room, "checked"), Said::NoRoom("the container's disk has 5 bytes free, and a move's disk needs 9".into()), "its check's too");
        assert!(matches!(answer("", "copied"), Said::Failed(w) if w.contains("saying nothing")), "killed: gone with no word");
    }

    /// Goal: a move's step is kept and read back as one; anything else is
    /// none; its job's scripts name its step's own files.
    #[test]
    fn a_step_reads_back_as_it_was_kept() {
        for step in [Step::Copy, Step::Check] {
            assert_eq!(read_step(&write_step(step, 1_234)), Some((step, 1_234)));
            assert!(start_script(step, 60_000).contains(&format!("{MOVE} {} --ms 60000", step.word())));
            assert!(status_script(step).contains(&format!("{}.pid", step.word())) && kill_script(step).contains(&format!("{}.pid", step.word())));
        }
        for bad in ["", "copy", "copy x", "move 1", "check 1 2"] {
            assert_eq!(read_step(bad), None, "{bad:?}");
        }
    }

    /// Goal: a step's job outlives the run that starts it (that run ends
    /// at once), a status read says it runs while it does and its answer
    /// once it ended, and a kill ends it and every process it started: as
    /// `sh` runs them in a container, here with a stand-in for the step.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_job_outlives_its_start_and_its_kill_ends_it() {
        use std::process::Command;
        use std::time::{Duration, Instant};
        let dir = std::env::temp_dir().join(format!("fragment-move-jobs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let jobs = dir.join("jobs").display().to_string();
        let step_bin = dir.join("computer-move");
        // the stand-in: a child that outlives it unless its group is
        // killed, then its answer once its `--ms` passed
        std::fs::write(&step_bin, "#!/bin/sh\nsleep 60 &\necho $! > \"$(dirname \"$0\")/child.pid\"\nsleep $(($3 / 1000))\necho '{\"move\":\"copied\",\"files\":1}'\n").unwrap();
        Command::new("chmod").arg("+x").arg(&step_bin).status().unwrap();
        let run = |script: String| {
            let script = script.replace(JOBS, &jobs).replace(MOVE, &step_bin.display().to_string()).replace("/run/computer", &dir.join("run").display().to_string());
            let out = Command::new("sh").arg("-c").arg(&script).output().unwrap();
            (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned())
        };
        let alive = |pid: &str| std::path::Path::new(&format!("/proc/{}", pid.trim())).exists() && !std::fs::read_to_string(format!("/proc/{}/stat", pid.trim())).unwrap_or_default().contains(") Z ");
        // a job whose `--ms` is 30 s: started, its start's run quick
        let t0 = Instant::now();
        assert!(run(start_script(Step::Copy, 30_000)).0, "it starts");
        assert!(t0.elapsed() < Duration::from_secs(5), "its start's run ends at once");
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(answer(&run(status_script(Step::Copy)).1, "copied"), Said::Running);
        let child = std::fs::read_to_string(dir.join("child.pid")).unwrap();
        assert!(alive(&child));
        // killed: it and its child gone, and it said nothing (its kill
        // exits 0 only once it saw it gone)
        assert!(run(kill_script(Step::Copy)).0);
        std::thread::sleep(Duration::from_millis(300));
        assert!(!alive(&child), "its group went with it");
        assert!(matches!(answer(&run(status_script(Step::Copy)).1, "copied"), Said::Failed(w) if w.contains("saying nothing")));
        // a job that ends: its answer read
        assert!(run(start_script(Step::Copy, 0)).0);
        let t0 = Instant::now();
        let said = loop {
            let said = answer(&run(status_script(Step::Copy)).1, "copied");
            if said != Said::Running || t0.elapsed() > Duration::from_secs(10) {
                break said;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        assert!(matches!(&said, Said::Done(v) if v["files"] == 1), "its answer: {said:?}");
        let _ = run(kill_script(Step::Copy));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Goal (Codex on FIN-1176): each look at a move's job keeps its
    /// sleep's hold up, so a move that runs past the lifetime its markers
    /// carry (`MARKED_MS` from their write; a move runs up to an hour)
    /// still finds its guest held, and the copies its image staged for the
    /// save still there. Its status reads as before. Invalid: a look where
    /// the hold is gone makes none.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_look_at_a_move_keeps_its_hold_up() {
        use std::process::Command;
        use std::time::{Duration, SystemTime};
        let dir = std::env::temp_dir().join(format!("fragment-move-hold-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (run, jobs) = (dir.join("run"), dir.join("jobs"));
        std::fs::create_dir_all(&run).unwrap();
        std::fs::create_dir_all(&jobs).unwrap();
        let look = || {
            let script = status_script(Step::Copy).replace("/run/computer", &run.display().to_string()).replace(JOBS, &jobs.display().to_string());
            let out = Command::new("sh").arg("-c").arg(&script).output().unwrap();
            (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned())
        };
        let age = |m: &str| std::fs::metadata(run.join(m)).unwrap().modified().unwrap().elapsed().unwrap_or_default();
        for m in ["hold", "saving"] {
            std::fs::write(run.join(m), "1230000\n").unwrap();
            std::fs::File::options().write(true).open(run.join(m)).unwrap().set_modified(SystemTime::now() - Duration::from_secs(19 * 60)).unwrap();
        }
        std::fs::write(jobs.join("copy.out"), "{\"move\":\"copied\",\"files\":1}\n").unwrap();
        let (ok, out) = look();
        assert!(ok && matches!(answer(&out, "copied"), Said::Done(v) if v["files"] == 1), "its status as before: {out:?}");
        assert!(age("hold") < Duration::from_secs(60) && age("saving") < Duration::from_secs(60), "kept up from the look");
        assert_eq!(std::fs::read_to_string(run.join("hold")).unwrap(), "1230000\n", "its lifetime as it was");
        std::fs::remove_file(run.join("hold")).unwrap();
        std::fs::remove_file(run.join("saving")).unwrap();
        assert!(look().0 && !run.join("hold").exists() && !run.join("saving").exists(), "none made");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn its_old_saves_go_a_week_after_its_move() {
        let at = 1_000_000;
        assert!(!saves_expired(at, at + SAVES_KEPT_MS - 1));
        assert!(saves_expired(at, at + SAVES_KEPT_MS));
        assert!(!saves_expired(i64::MAX, 0));
    }
}
