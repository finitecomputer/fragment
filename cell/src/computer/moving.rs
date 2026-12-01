//! A computer's move onto a disk (docs/computers.md, "A move onto a disk";
//! `fragment_core::computer::moving`): run inside the stop of a sleep whose
//! save worked, while its container still runs, before its snapshot. The
//! image's `computer-move copy` copies `/data` onto a new disk under the
//! computer's own prefix, its route armed for that disk alone; its final
//! flush posts a clean head, which this DO keeps in meta (`MoveHead`), never
//! in the `disk` table. `computer-move check` mounts that head read-only, as
//! the life after it (a read-only FPAC opens only an older life's head),
//! and reads every file back from storage. Then one transaction makes it a
//! disk computer. Anything less fails the move: its saves stay its only
//! authority, a try is spent, and what the try put in the bucket is
//! deleted at a later sleep's move, before anything is put again.

use fragment_core::computer::{fpac, moving, Event, NotChosen, Phase, Saving};
use serde_json::{json, Value};
use worker::wasm_bindgen::JsValue;
use worker::{console_error, console_log, SqlStorageValue};

use super::{wiped_computer, ComputerCell, MetaKey, AFTER_SNAPSHOT_MS, MARK_EXEC_MS, RUNTIME_IDLE_MS, SNAPSHOT_MIN_MS, WIPE_PAGES_PER_CALL};

// each arm of its route sets its runtime's idle stop to `RUNTIME_IDLE_MS`
// from then: past any move's whole time
const _: () = assert!(moving::MOVE_MAX_MS < RUNTIME_IDLE_MS, "a move ends before its runtime's idle stop, set again by each arm");
use crate::error::{CellError, CellResult};
use crate::js;

/// What a sleep's stop does about a move.
pub(super) enum Moved {
    /// No move: its stop goes on as a saves computer's.
    No,
    /// A move this isolate runs for this stop: that stop reports.
    Under,
    /// It moved: its stop goes on with no snapshot, its next start a disk's.
    Switched,
}

/// How a move's steps ended, but failed.
enum Stepped {
    /// The lever's `cut`: as if its isolate went.
    Cut,
    /// The guest waits for a later sleep (`moving::Said::Waits`).
    Waits(String),
    /// Copied and checked: the head checked, and the copy's line.
    Done(fpac::Head, Value),
}

/// The test levers' failures (`fpac-move-fail`), taken by the next move.
const LEVER_STEPS: [&str; 5] = ["copy", "flush", "mismatch", "check", "cut"];
/// The lever's `copy`: the copy's run is given this, and killed by its bound
/// (the exec's own kill), whatever it had done: a stub's copy is done in
/// seconds, so any longer a bound would not cut it.
const LEVER_KILL_MS: i64 = 1;
/// The lever's `mismatch`: every file's hash in the copy's manifest made
/// one no file has, before its check.
const LEVER_MISMATCH: &str = r#"sed -i 's/"h":"/"h":"0/' /run/fpac-move/manifest.jsonl"#;

impl ComputerCell {
    /// The test lever's failure for this move, if one is set.
    fn move_lever(&self) -> Option<String> {
        self.cfg.test_hooks.then(|| self.meta(MetaKey::MoveFail).ok().flatten()).flatten()
    }

    /// Whether an earlier isolate began start `generation`'s move and went
    /// before it ended (a stop looked at again finds it: `Action::Look`).
    pub(super) fn move_cut(&self, generation: u64) -> bool {
        self.moving.get() != Some(generation) && self.meta(MetaKey::MoveLife).ok().flatten().and_then(|g| g.parse::<u64>().ok()) == Some(generation)
    }

    /// A sleep's move, in its stop (`stop`), its save `saved`, by `until_ms`.
    pub(super) async fn try_move(&self, generation: u64, id: &str, saved: bool, until_ms: i64) -> Moved {
        if self.moving.get() == Some(generation) {
            return Moved::Under;
        }
        let t0 = js::now_ms();
        if self.move_cut(generation) {
            // its copy's daemon may run on; this stop's destroy ends it
            self.move_failed(generation, id, "its isolate went as it ran", t0);
            return Moved::No;
        }
        let on_disk = self.lifecycle().is_ok_and(|l| l.disk()) || self.disk().ok().flatten().is_some();
        let on_disks = self.meta(MetaKey::Image).ok().flatten().is_some_and(|image| self.cfg.computer_disks.contains(&image));
        let tries = self.meta(MetaKey::MoveTries).ok().flatten().and_then(|t| t.parse::<u32>().ok()).unwrap_or(0);
        // what its sleep's steps leave it: a stop's end after it, and a
        // snapshot's least time should it fail (`snapshot_ms`)
        let left = |now: i64| until_ms - now - AFTER_SNAPSHOT_MS - SNAPSHOT_MIN_MS;
        match moving::due(saved, on_disk, on_disks, tries, left(t0)) {
            Ok(()) => {}
            // what every sleep of a computer that never moves says: nothing
            Err(moving::Stays::OnDisk | moving::Stays::NotOnDisks) => return Moved::No,
            Err(stays) => {
                move_said(id, generation, "not now", stays.word(), left(t0));
                return Moved::No;
            }
        }
        let g = JsValue::from_f64(generation as f64);
        // an image from before the move's steps never moves, no try spent
        if self.move_exec(&g, json!(["sh", "-c", moving::HAS_MOVE]), MARK_EXEC_MS).await.0 != Some(0) {
            move_said(id, generation, "not now", "its image has no computer-move", 0);
            return Moved::No;
        }
        // what an earlier try put in the bucket, deleted first: its life
        // ended long since, so nothing of it lands after (`WIPE_SETTLE_MS`)
        if self.meta(MetaKey::MoveLeftovers).ok().flatten().is_some() {
            let Some(prefix) = fpac::disk_prefix(id) else { return Moved::No };
            match js::blob_delete_under(&self.env, js::BLOBS, &prefix, WIPE_PAGES_PER_CALL).await {
                Ok((objects, false)) => {
                    let _ = self.delete_meta(MetaKey::MoveLeftovers);
                    move_said(id, generation, "leftovers deleted", "an earlier try's objects", objects as i64);
                }
                Ok((objects, true)) => {
                    move_said(id, generation, "not now", "an earlier try's objects are still being deleted", objects as i64);
                    return Moved::No;
                }
                Err(e) => {
                    move_said(id, generation, "not now", &format!("an earlier try's objects: {}", e.message), 0);
                    return Moved::No;
                }
            }
        }
        // its time, once those are done
        let budget = left(js::now_ms());
        if budget < moving::MOVE_MIN_MS {
            move_said(id, generation, "not now", moving::Stays::NoTime.word(), budget);
            return Moved::No;
        }
        // its state before anything is put: a try from here is spent or switched
        let begun = self.set_meta(MetaKey::MoveLife, &generation.to_string()).and_then(|()| self.set_meta(MetaKey::MoveLeftovers, "1")).and_then(|()| self.delete_meta(MetaKey::MoveHead));
        if let Err(e) = begun {
            move_said(id, generation, "not now", &format!("its state was not kept: {}", e.message), 0);
            return Moved::No;
        }
        self.moving.set(Some(generation));
        let lever = self.move_lever();
        let steps = self.move_steps(generation, id, budget, lever.as_deref()).await;
        self.moving.set(None);
        *self.move_route.borrow_mut() = None;
        if lever.is_some() {
            let _ = self.delete_meta(MetaKey::MoveFail);
        }
        let switched = match steps {
            // the lever's `cut`: as if this isolate went, its state kept
            Ok(Stepped::Cut) => return Moved::Under,
            // nothing put: no try spent, its state gone
            Ok(Stepped::Waits(why)) => {
                let _ = self.delete_meta(MetaKey::MoveLife);
                move_said(id, generation, "not now", &why, 0);
                return Moved::No;
            }
            Ok(Stepped::Done(head, copied)) => self.switch(generation, &head).map(|()| copied),
            Err(why) => Err(CellError::host(why)),
        };
        match switched {
            Ok(copied) => {
                // one line per move (lesson 14)
                console_log!("{}", json!({ "computer": id, "move": "switched", "generation": generation, "head": head_line(self), "files": copied["files"], "bytes": copied["bytes"], "ms": js::now_ms() - t0 }));
                Moved::Switched
            }
            Err(e) => {
                self.move_failed(generation, id, &e.message, t0);
                Moved::No
            }
        }
    }

    /// The copy and the check, within `budget_ms`, or why not.
    async fn move_steps(&self, generation: u64, id: &str, budget_ms: i64, lever: Option<&str>) -> Result<Stepped, String> {
        let g = JsValue::from_f64(generation as f64);
        let (copy_ms, check_ms) = moving::bounds(budget_ms);
        self.arm_move(generation, id, generation, None).await?;
        let exec_ms = if lever == Some("copy") { LEVER_KILL_MS } else { copy_ms + moving::EXEC_SLACK_MS };
        let (exit, out) = self.move_exec(&g, json!([moving::MOVE, "copy", "--ms", copy_ms.to_string()]), exec_ms).await;
        let copied = match moving::answer(exit, &out, "copied") {
            moving::Said::Done(v) => v,
            moving::Said::Waits(why) => return Ok(Stepped::Waits(why)),
            moving::Said::Failed(why) => return Err(format!("its copy: {why}")),
        };
        console_log!("{}", json!({ "computer": id, "move": "copied", "generation": generation, "said": copied }));
        if lever == Some("cut") {
            return Ok(Stepped::Cut);
        }
        if lever == Some("mismatch") {
            self.move_exec(&g, json!(["sh", "-c", LEVER_MISMATCH]), MARK_EXEC_MS).await;
        }
        let head = self.meta(MetaKey::MoveHead).ok().flatten().and_then(|l| fpac::Head::decode(&l));
        let head = head.filter(|h| h.epoch == generation && h.clean && h.checkpoint.is_some()).ok_or("its final flush posted no clean head")?;
        // as the life after it: a read-only mount opens only an older
        // life's head, and puts nothing under its own epoch
        let handed = (lever != Some("check")).then(|| head.encode());
        self.arm_move(generation, id, generation + 1, handed).await?;
        let (exit, out) = self.move_exec(&g, json!([moving::MOVE, "check", "--ms", check_ms.to_string()]), check_ms + moving::EXEC_SLACK_MS).await;
        let checked = match moving::answer(exit, &out, "checked") {
            moving::Said::Done(v) => v,
            moving::Said::Waits(why) | moving::Said::Failed(why) => return Err(format!("its check: {why}")),
        };
        console_log!("{}", json!({ "computer": id, "move": "checked", "generation": generation, "said": checked }));
        Ok(Stepped::Done(head, copied))
    }

    /// Its route armed for the move's disk, as life `epoch`, handed `head`.
    async fn arm_move(&self, generation: u64, id: &str, epoch: u64, head: Option<String>) -> Result<(), String> {
        *self.move_route.borrow_mut() = Some((epoch, head));
        let hosts = self.armed.borrow().as_ref().filter(|(a, _)| *a == generation).map(|(_, h)| h.clone()).unwrap_or_default();
        match self.arm(generation, id, hosts).await {
            Ok(true) => Ok(()),
            Ok(false) => Err("its start is no longer the one running".into()),
            Err(e) => Err(format!("its disk's route: {}", e.message)),
        }
    }

    /// One run of `argv` in its container, within `ms`: its exit (none
    /// when it was cut short) and its output's last bytes.
    async fn move_exec(&self, g: &JsValue, argv: Value, ms: i64) -> (Option<i64>, String) {
        let keep = JsValue::from_f64(moving::ANSWER_KEEP_BYTES as f64);
        match self.call("exec", &[g.clone(), js::to_js(&argv), JsValue::from_f64(ms as f64), keep]).await.and_then(|o| js::from_js(&o).map_err(CellError::host)) {
            Ok(out) => (out["exitCode"].as_i64(), out["output"].as_str().unwrap_or_default().to_string()),
            Err(e) => (None, e.message),
        }
    }

    /// The move's disk's props for its route (`disk_props`), while one is
    /// armed: its own prefix, the life it runs as, the head it is handed.
    pub(super) fn move_props(&self, id: &str) -> CellResult<JsValue> {
        let Some((epoch, head)) = self.move_route.borrow().clone() else { return Ok(JsValue::NULL) };
        let prefix = fpac::disk_prefix(id).ok_or_else(|| CellError::host(format!("{id} names no disk")))?;
        let name = prefix.trim_start_matches("disks/").trim_end_matches('/').to_string();
        Ok(js::to_js(&json!({ "prefix": prefix, "name": name, "epoch": epoch, "volume": fpac::DISK_VOLUME_BYTES, "head": head })))
    }

    /// A head the move's disk posts (`disk_head`, a computer on no disk):
    /// taken by the head's rules against the one kept (`MoveHead`), from
    /// the running life's move alone. The lever's `flush`: its clean head
    /// refused, as a final flush that cannot post one.
    pub(super) fn move_head(&self, epoch: u64, line: &str) -> CellResult<Value> {
        let refused = |why: &str, status: u16| Ok(json!({ "refused": why, "status": status }));
        let moving = self.meta(MetaKey::MoveLife)?.and_then(|g| g.parse::<u64>().ok());
        if moving != Some(epoch) || self.lifecycle()?.running() != Some(epoch) {
            return refused("this computer is on no disk", 404);
        }
        let Some(proposed) = fpac::Head::decode(line) else { return refused("a malformed head", 400) };
        if proposed.epoch != epoch {
            return refused("only the running life posts a head", 409);
        }
        if proposed.clean && self.move_lever().as_deref() == Some("flush") {
            return refused("the lever refuses its clean head", 409);
        }
        let kept = self.meta(MetaKey::MoveHead)?.and_then(|l| fpac::Head::decode(&l));
        match fpac::decide(kept.as_ref(), epoch, &proposed) {
            fpac::Decision::Take => {
                self.set_meta(MetaKey::MoveHead, &proposed.encode())?;
                Ok(json!({ "answer": "taken" }))
            }
            fpac::Decision::Same => Ok(json!({ "answer": "same" })),
            fpac::Decision::Refuse(why) => refused(why, 409),
        }
    }

    /// A move that failed: a try spent, its state gone but its leftovers'
    /// mark (deleted at the next try). Its line says whether the tries are
    /// spent: operators read it.
    fn move_failed(&self, generation: u64, id: &str, why: &str, t0: i64) {
        let tries = self.meta(MetaKey::MoveTries).ok().flatten().and_then(|t| t.parse::<u32>().ok()).unwrap_or(0) + 1;
        let kept = self.set_meta(MetaKey::MoveTries, &tries.to_string()).and_then(|()| self.delete_meta(MetaKey::MoveLife)).and_then(|()| self.delete_meta(MetaKey::MoveHead));
        console_error!("{}", json!({ "computer": id, "move": "failed", "generation": generation, "why": why, "tries": tries, "givenUp": tries >= moving::TRIES_MAX, "ms": js::now_ms() - t0, "kept": kept.err().map(|e| e.message) }));
    }

    /// The switch (rule B): in one transaction, its disk's row with the
    /// head checked (a disk a life of which came up: never started afresh),
    /// its lifecycle a disk's, its move's state gone. Refused, nothing
    /// changed, unless its stop is still this sleep's, its save worked.
    fn switch(&self, generation: u64, head: &fpac::Head) -> CellResult<()> {
        let mut life = self.lifecycle()?;
        let this_stop = matches!(life.phase, Phase::Sleeping { generation: g, .. } if g == generation) && matches!(life.saving(), Some(Saving::Stop { saved: true, .. }));
        if life.disk() || !this_stop {
            return Err(CellError::host("its sleep changed as it moved"));
        }
        // a pin as it moved (no disk row yet, so its pin's rule let it) to
        // an image that mounts no disk: its next start could not mount one
        // (Codex on FIN-851)
        if !self.meta(MetaKey::Image)?.is_some_and(|image| self.cfg.computer_disks.contains(&image)) {
            return Err(CellError::host("it was pinned to an image that mounts no disk as it moved"));
        }
        let ck = head.checkpoint.ok_or_else(|| CellError::host("a clean head names its checkpoint"))?;
        life.moved_onto_disk(generation);
        let text = serde_json::to_string(&life).map_err(|e| CellError::host(e.to_string()))?;
        let now = js::now_ms();
        // its saves set aside: kept a week whatever its exports save since
        let mut saves = self.saves()?;
        let lost = saves.set_all_aside(now);
        let saves = serde_json::to_string(&saves).map_err(|e| CellError::host(e.to_string()))?;
        let head_row: Vec<SqlStorageValue> = vec![(fpac::DISK_VOLUME_BYTES as i64).into(), (head.epoch as i64).into(), (ck.epoch as i64).into(), (ck.seq as i64).into(), hex::encode(ck.sum).into()];
        let mut writes: Writes = vec![
            ("INSERT INTO disk (id, volume_bytes, head_epoch, head_ck_epoch, head_ck_seq, head_ck_sum, head_clean, came_up) VALUES (0, ?, ?, ?, ?, ?, 1, 1)", head_row),
            (SET_META, vec![MetaKey::Lifecycle.key().into(), text.into()]),
            (SET_META, vec![MetaKey::Saves.key().into(), saves.into()]),
            (SET_META, vec![MetaKey::MovedAt.key().into(), now.to_string().into()]),
        ];
        writes.extend([MetaKey::MoveLife, MetaKey::MoveHead, MetaKey::MoveTries, MetaKey::MoveLeftovers].map(|k| (DELETE_META, vec![k.key().into()])));
        self.write_all(writes)?;
        for record in &lost {
            console_error!("{}", json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "unforgotten": record["id"] }));
        }
        let stored = self.disk()?.and_then(|d| d.head);
        assert_eq!(stored, Some(*head), "the head checked is the head stored");
        Ok(())
    }

    /// At a disk's sleep: the saves it had before it moved go, a week on
    /// (`moving::SAVES_KEPT_MS`), their records deleted.
    pub(super) async fn trim_moved(&self) {
        let Some(at) = self.meta(MetaKey::MovedAt).ok().flatten().and_then(|t| t.parse::<i64>().ok()) else { return };
        if !moving::saves_expired(at, js::now_ms()) || !self.saves().is_ok_and(|s| s.every_save().iter().any(|v| v.at_ms <= at)) {
            return;
        }
        match self.update_saves(|s| s.let_go_taken_by(at)) {
            Ok(lost) => self.forget(lost).await,
            Err(e) => console_error!("{}", json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "move": "old saves kept", "error": e.message })),
        }
    }

    /// The way back after a move: an operator's choice of save `number`,
    /// one it had before it moved (`choose_save`). Off its disk, asleep,
    /// its next start restores that save, and it is never moved again by
    /// itself (its tries spent). One transaction with the choice: a choice
    /// refused writes nothing (Codex on FIN-851). What its disk holds stays
    /// in the bucket (never condemn a copy: it may hold newer writes) until
    /// its wipe. `None`: no such move or save, the usual choice's.
    pub(super) fn way_back(&self, id: &str, number: u64, now_ms: i64) -> CellResult<Option<Result<Vec<Value>, NotChosen>>> {
        let Some(moved_at) = self.meta(MetaKey::MovedAt)?.and_then(|t| t.parse::<i64>().ok()) else { return Ok(None) };
        let mut life = self.lifecycle()?;
        let mut saves = self.saves()?;
        if !life.disk() || self.disk()?.is_none() || !saves.every_save().iter().any(|s| s.number == number && s.at_ms <= moved_at) {
            return Ok(None);
        }
        let chosen = saves.choose(number, now_ms);
        if chosen.is_err() || life.running().is_some() {
            return Ok(Some(chosen));
        }
        life.left_disk();
        // its strikes counted anew, one that won't wake asleep, in this
        // write (its caller's drive tells it again, the same: Codex on
        // FIN-851, an isolate gone between left it off its disk, won't wake)
        life.apply_with(Event::SaveChosen, now_ms, &self.rules());
        let text = serde_json::to_string(&life).map_err(|e| CellError::host(e.to_string()))?;
        let saves = serde_json::to_string(&saves).map_err(|e| CellError::host(e.to_string()))?;
        self.write_all(vec![
            ("DELETE FROM disk WHERE id = 0", vec![]),
            (SET_META, vec![MetaKey::Lifecycle.key().into(), text.into()]),
            (SET_META, vec![MetaKey::Saves.key().into(), saves.into()]),
            (SET_META, vec![MetaKey::MoveTries.key().into(), moving::TRIES_MAX.to_string().into()]),
            // its disk's objects, kept, for its wipe to find
            (SET_META, vec![MetaKey::MoveLeftovers.key().into(), "1".into()]),
            (DELETE_META, vec![MetaKey::MovedAt.key().into()]),
        ])?;
        move_said(id, 0, "went back", "an operator chose a save it had before its move", number as i64);
        Ok(Some(chosen))
    }

    /// The lever `fpac-move-fail`: the next move fails at `step`.
    pub(super) fn move_fail_lever(&self, step: Option<&str>) -> CellResult<Value> {
        let step = step.filter(|s| LEVER_STEPS.contains(s)).ok_or_else(|| CellError::invalid(format!("fpac-move-fail names its step: one of {LEVER_STEPS:?}")))?;
        self.set_meta(MetaKey::MoveFail, step)?;
        Ok(json!({ "moveFail": step }))
    }

    /// The lever `fpac-saves`: a computer made on a disk, never started,
    /// made one with saves, as one made before its deployment put
    /// computers on disks (its disk's row gone, its lifecycle a saves').
    pub(super) fn saves_lever(&self) -> CellResult<Value> {
        let mut life = self.lifecycle()?;
        let fresh = self.disk()?.is_some_and(|d| d.head.is_none()) && life.disk() && life.generation() == 0 && life.running().is_none();
        if !fresh {
            return Err(CellError::invalid("fpac-saves takes a computer made on a disk, never started"));
        }
        life.left_disk();
        let text = serde_json::to_string(&life).map_err(|e| CellError::host(e.to_string()))?;
        self.write_all(vec![("DELETE FROM disk WHERE id = 0", vec![]), (SET_META, vec![MetaKey::Lifecycle.key().into(), text.into()])])?;
        Ok(json!({ "disk": false }))
    }

    /// Its move's state, for the lever `fpac`'s read.
    pub(super) fn move_view(&self) -> CellResult<Value> {
        Ok(json!({
            "life": self.meta(MetaKey::MoveLife)?,
            "head": self.meta(MetaKey::MoveHead)?,
            "tries": self.meta(MetaKey::MoveTries)?.and_then(|t| t.parse::<u32>().ok()).unwrap_or(0),
            "leftovers": self.meta(MetaKey::MoveLeftovers)?.is_some(),
            "movedAt": self.meta(MetaKey::MovedAt)?.and_then(|t| t.parse::<i64>().ok()),
        }))
    }
}

/// What one transaction writes (`write_all`).
type Writes = Vec<(&'static str, Vec<SqlStorageValue>)>;
const SET_META: &str = "INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value";
const DELETE_META: &str = "DELETE FROM meta WHERE key = ?";

impl ComputerCell {
    /// `writes`, all or none (`js::transaction_sync`): one path for each
    /// of the move's transactions, so the cell's Wasm holds one.
    fn write_all(&self, writes: Writes) -> CellResult<()> {
        if self.wiped.get() {
            return Err(wiped_computer());
        }
        let sql = self.sql();
        crate::js::transaction_sync(&self.raw, move || writes.into_iter().try_for_each(|(q, binds)| sql.exec(q, binds).map(|_| ()).map_err(CellError::from)))
    }
}

/// One line of a move's (lesson 14): what it did or why not, and a
/// number (the time it had left, or objects deleted). Not async, so each
/// caller's state machine holds no encoder of its own.
fn move_said(id: &str, generation: u64, what: &str, why: &str, n: i64) {
    console_log!("{}", json!({ "computer": id, "move": what, "generation": generation, "why": why, "n": n }));
}

/// The head stored, for the switch's line.
fn head_line(c: &ComputerCell) -> Option<String> {
    c.disk().ok().flatten().and_then(|d| d.head).map(|h| h.encode())
}
