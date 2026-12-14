//! A computer's move onto a disk (docs/computers.md, "A move onto a disk";
//! `fragment_core::computer::moving`): begun at the stop of a sleep whose
//! save worked, while its container still runs, before its snapshot. Each
//! step is a job of its own in the guest, so the move outlasts the alarm of
//! the sleep it began in: the stop stays open, as a disk's final flush
//! keeps it, and each look at it (`Action::Look`, an overdue stop asked
//! again) follows the job (`move_pass`). Its step is kept in meta
//! (`MoveStep`), so an isolate that takes over goes on with it.
//!
//! `computer-move copy` copies `/data` onto a new disk under the
//! computer's own prefix, its route armed for that disk alone; its final
//! flush posts a clean head, which this DO keeps in meta (`MoveHead`), never
//! in the `disk` table. `computer-move check` mounts that head read-only, as
//! the life after it (a read-only FPAC opens only an older life's head),
//! and reads every file back from storage. Then one transaction makes it a
//! disk computer. Anything less fails the move: its saves stay its only
//! authority, a try is spent, and what the try put in the bucket is
//! deleted at a later sleep's move, before anything is put again.

use std::time::Duration;

use fragment_core::computer::moving::{Said, Step};
use fragment_core::computer::{fpac, moving, Event, NotChosen, Phase, Saving};
use serde_json::{json, Value};
use worker::wasm_bindgen::JsValue;
use worker::{console_error, Delay, SqlStorageValue};

use super::{wiped_computer, ComputerCell, MetaKey, AFTER_SNAPSHOT_MS, DISK_READ_MS, MARK_EXEC_MS, SNAPSHOT_MIN_MS, WIPE_PAGES_PER_CALL};
use crate::error::{CellError, CellResult};
use crate::js;

/// What a sleep's stop does about a move.
pub(super) enum Moved {
    /// No move: its stop goes on as a saves computer's.
    No,
    /// A move under way: its stop stays open, looked at again.
    Under,
    /// It moved: its stop goes on with no snapshot, its next start a disk's.
    Switched,
    /// No move, its job's kill not seen to end it: its stop goes on with no
    /// snapshot, which that job could still be writing beside (its destroy
    /// ends it; Codex on FIN-851).
    Unkilled,
}

// a move's container is kept past its bound (`arm`'s idle), within the
// runtime's cap
const _: () = assert!(moving::MOVE_MAX_MS + super::RUNTIME_IDLE_MS <= fpac::IDLE_TIMEOUT_MAX_MS, "a move's idle fits the runtime's cap");

/// The test levers' failures (`fpac-move-fail`), taken by the next move.
const LEVER_STEPS: [&str; 5] = ["copy", "flush", "mismatch", "check", "cut"];
/// The lever's `mismatch`: every file's hash in the copy's manifest made
/// one no file has, before its check.
const LEVER_MISMATCH: &str = r#"sed -i 's/"h":"/"h":"0/' /run/fpac-move/manifest.jsonl"#;

impl ComputerCell {
    /// The test lever's failure for this move, if one is set.
    fn move_lever(&self) -> Option<String> {
        self.cfg.test_hooks.then(|| self.meta(MetaKey::MoveFail).ok().flatten()).flatten()
    }

    /// The start whose move is under way, if one is.
    fn move_life(&self) -> Option<u64> {
        self.meta(MetaKey::MoveLife).ok().flatten().and_then(|g| g.parse().ok())
    }

    /// Start `generation`'s move's step, and when the move began. Out of
    /// line: `arm` and the disk routes each read it.
    #[inline(never)]
    fn move_step(&self, generation: u64) -> Option<(Step, i64)> {
        (self.move_life() == Some(generation)).then(|| self.meta(MetaKey::MoveStep).ok().flatten().and_then(|k| moving::read_step(&k))).flatten()
    }

    /// Whether start `generation`'s move is under way: its stop stays open,
    /// each look at it a pass (`Action::Look`).
    pub(super) fn move_under_way(&self, generation: u64) -> bool {
        self.move_step(generation).is_some()
    }

    /// A pass of a sleep's move, in its stop (`stop`), its save `saved`,
    /// within this drive's time (`until_ms`): begun, or followed. One pass
    /// at a time in an isolate; another meanwhile finds it under way.
    pub(super) async fn try_move(&self, generation: u64, id: &str, saved: bool, until_ms: i64) -> Moved {
        if self.moving.get() {
            return Moved::Under;
        }
        self.moving.set(true);
        let moved = self.move_pass(generation, id, saved, until_ms).await;
        self.moving.set(false);
        moved
    }

    async fn move_pass(&self, generation: u64, id: &str, saved: bool, until_ms: i64) -> Moved {
        // a move of an earlier start whose stop ended another way: a try spent
        if let Some(life) = self.move_life().filter(|l| *l != generation) {
            self.move_failed(life, id, "its stop ended as it ran", "");
        }
        let step = match self.move_step(generation) {
            Some(step) => step,
            None => match self.move_begin(generation, id, saved).await {
                Some(step) => step,
                None => return Moved::No,
            },
        };
        let moved = self.move_follow(generation, id, step, until_ms).await;
        if !matches!(moved, Moved::Under) {
            let _ = self.delete_meta(MetaKey::MoveFail);
        }
        moved
    }

    /// Its move begun, if it is due: its copy's job started.
    async fn move_begin(&self, generation: u64, id: &str, saved: bool) -> Option<(Step, i64)> {
        let on_disk = self.lifecycle().is_ok_and(|l| l.disk()) || self.disk().ok().flatten().is_some();
        let on_disks = self.meta(MetaKey::Image).ok().flatten().is_some_and(|image| self.cfg.computer_disks.contains(&image));
        let tries = self.meta(MetaKey::MoveTries).ok().flatten().and_then(|t| t.parse::<u32>().ok()).unwrap_or(0);
        match moving::due(saved, on_disk, on_disks, tries) {
            Ok(()) => {}
            // what every sleep of a computer that never moves says: nothing
            Err(moving::Stays::OnDisk | moving::Stays::NotOnDisks) => return None,
            Err(stays) => {
                self.move_said(id, generation, "not now", stays.word(), "", 0);
                return None;
            }
        }
        let g = JsValue::from_f64(generation as f64);
        // an image from before the move's steps never moves, no try spent
        if self.move_sh(&g, moving::HAS_MOVE).await.0 != Some(0) {
            self.move_said(id, generation, "not now", "its image has no computer-move", "", 0);
            return None;
        }
        // what an earlier try put in the bucket, deleted first: its life
        // ended long since, so nothing of it lands after (`WIPE_SETTLE_MS`)
        if self.meta(MetaKey::MoveLeftovers).ok().flatten().is_some() {
            let prefix = fpac::disk_prefix(id)?;
            match js::blob_delete_under(&self.env, js::BLOBS, &prefix, WIPE_PAGES_PER_CALL).await {
                Ok((objects, false)) => {
                    let _ = self.delete_meta(MetaKey::MoveLeftovers);
                    self.move_said(id, generation, "leftovers deleted", "an earlier try's objects", "", objects as i64);
                }
                Ok((objects, true)) => {
                    self.move_said(id, generation, "not now", "an earlier try's objects are still being deleted", "", objects as i64);
                    return None;
                }
                Err(e) => {
                    self.move_said(id, generation, "not now", &format!("an earlier try's objects: {:?}", e.code), &e.message, 0);
                    return None;
                }
            }
        }
        // its state before anything is put: a try from here is spent or switched
        let began = self.now();
        let kept = self
            .set_meta(MetaKey::MoveLife, &generation.to_string())
            .and_then(|()| self.set_meta(MetaKey::MoveLeftovers, "1"))
            .and_then(|()| self.delete_meta(MetaKey::MoveHead))
            .and_then(|()| self.set_meta(MetaKey::MoveStep, &moving::write_step(Step::Copy, began)));
        if let Err(e) = kept {
            self.move_said(id, generation, "not now", &format!("its state was not kept: {:?}", e.code), &e.message, 0);
            return None;
        }
        if let Err((why, said)) = self.move_start(generation, id, Step::Copy, began).await {
            self.move_failed(generation, id, &why, &said);
            return None;
        }
        // the lever's `copy`: its job killed as it runs
        if self.move_lever().as_deref() == Some("copy") {
            self.move_kill(&g, (id, generation), Step::Copy).await;
        }
        Some((Step::Copy, began))
    }

    /// `step`'s job started, its route armed for it first (`move_props`).
    async fn move_start(&self, generation: u64, id: &str, step: Step, began: i64) -> Result<(), (String, String)> {
        let hosts = self.armed.borrow().as_ref().filter(|(a, _)| *a == generation).map(|(_, h)| h.clone()).unwrap_or_default();
        match self.arm(generation, id, hosts).await {
            Ok(true) => {}
            Ok(false) => return Err(("its start is no longer the one running".into(), String::new())),
            Err(e) => return Err((format!("its disk's route: {:?}", e.code), e.message)),
        }
        let ms = (began + moving::MOVE_MAX_MS - moving::JOB_SLACK_MS - self.now()).max(1);
        let g = JsValue::from_f64(generation as f64);
        match self.move_sh(&g, &moving::start_script(step, ms)).await {
            (Some(0), _) => Ok(()),
            (exit, out) => Err((format!("its {} did not start: exit {exit:?}", step.word()), out.chars().take(300).collect::<String>())),
        }
    }

    /// Its move followed, within this drive's time: each job's status read
    /// every `moving::POLL_MS`, its check started once its copy is done, and
    /// the switch once its check is. Under way past this pass's time; failed
    /// past the move's bound.
    async fn move_follow(&self, generation: u64, id: &str, (mut step, began): (Step, i64), until_ms: i64) -> Moved {
        let g = JsValue::from_f64(generation as f64);
        // what this pass may take: a stop's end after it, and a snapshot's
        // least time should it fail (`snapshot_ms`)
        let pass_until = until_ms - AFTER_SNAPSHOT_MS - SNAPSHOT_MIN_MS;
        // bounded: by this pass's time, each turn a poll's wait
        loop {
            let (exit, out) = self.move_sh(&g, &moving::status_script(step)).await;
            let said = moving::answer(&out, step.done());
            let now = self.now();
            // a wake asked as it moves (not its owner's Restart, whose start
            // waits for it), read after its status (Codex on FIN-851): the
            // move gives way, no try spent, and its stop goes on to that
            // start; unless its check is done, its switch at once
            let woken = matches!(self.lifecycle().map(|l| l.phase), Ok(Phase::Sleeping { owes_start: true, restarting: false, .. }));
            // its status unread (the read cut short or refused: its script
            // ends 0 whatever it finds): its job may run on, so it is
            // killed, seen gone, before its stop goes on (Codex on FIN-851)
            if exit != Some(0) {
                let killed = self.move_kill(&g, (id, generation), step).await;
                let (why, said) = (format!("its {}'s status was not read", step.word()), out.chars().take(200).collect::<String>());
                match woken {
                    true => self.move_gives_way(generation, id, &why, &said, now - began),
                    false => self.move_failed(generation, id, &why, &said),
                }
                return if killed { Moved::No } else { Moved::Unkilled };
            }
            if woken && (matches!(said, Said::Running) || matches!(said, Said::Done(_)) && step == Step::Copy) {
                let killed = !matches!(said, Said::Running) || self.move_kill(&g, (id, generation), step).await;
                self.move_gives_way(generation, id, "woken as it moved", "", now - began);
                return if killed { Moved::No } else { Moved::Unkilled };
            }
            match said {
                Said::Running if now >= began + moving::MOVE_MAX_MS => {
                    let killed = self.move_kill(&g, (id, generation), step).await;
                    self.move_failed(generation, id, &format!("its {} ran past the move's {} minutes", step.word(), moving::MOVE_MAX_MS / 60_000), "");
                    return if killed { Moved::No } else { Moved::Unkilled };
                }
                Said::Running if now + moving::POLL_MS as i64 >= pass_until => {
                    self.move_said(id, generation, "under way", step.word(), "", now - began);
                    return Moved::Under;
                }
                Said::Running => Delay::from(Duration::from_millis(moving::POLL_MS)).await,
                // nothing switched: no try spent, its state gone
                Said::Waits(why) => {
                    self.move_gives_way(generation, id, &format!("its {} waits", step.word()), &why, now - began);
                    return Moved::No;
                }
                // too little room on its container's disk (FIN-1204): its
                // disk read as a start reads it, so its owner is told it is
                // filling (a move needs less than where that is told) and
                // the glance counts it; never a wait no one sees
                Said::NoRoom(why) => {
                    self.move_gives_way(generation, id, &format!("its {} waits for room", step.word()), &why, now - began);
                    // within this pass's time (or a later sleep's wait reads it)
                    if self.now() + DISK_READ_MS <= pass_until {
                        self.read_disk(generation, false).await;
                    }
                    return Moved::No;
                }
                Said::Failed(why) => {
                    self.move_failed(generation, id, &format!("its {} failed", step.word()), &why);
                    return Moved::No;
                }
                Said::Done(said) if step == Step::Copy => {
                    self.move_did(id, generation, "copied", &said);
                    // the lever's `cut`: as if this isolate went here; the
                    // next look goes on from its step
                    if self.move_lever().as_deref() == Some("cut") {
                        let _ = self.delete_meta(MetaKey::MoveFail);
                        self.move_said(id, generation, "under way", "the lever's cut", "", now - began);
                        return Moved::Under;
                    }
                    if self.move_lever().as_deref() == Some("mismatch") {
                        self.move_sh(&g, LEVER_MISMATCH).await;
                    }
                    if self.move_head_checked(generation).is_none() {
                        self.move_failed(generation, id, "its final flush posted no clean head", "");
                        return Moved::No;
                    }
                    if let Err(e) = self.set_meta(MetaKey::MoveStep, &moving::write_step(Step::Check, began)) {
                        self.move_failed(generation, id, &format!("its step was not kept: {:?}", e.code), &e.message);
                        return Moved::No;
                    }
                    if let Err((why, said)) = self.move_start(generation, id, Step::Check, began).await {
                        self.move_failed(generation, id, &why, &said);
                        return Moved::No;
                    }
                    step = Step::Check;
                }
                Said::Done(said) => {
                    self.move_did(id, generation, "checked", &said);
                    let switched = match self.move_head_checked(generation) {
                        Some(head) => self.switch(generation, &head),
                        None => Err(CellError::host("its head changed as it was checked")),
                    };
                    return match switched {
                        Ok(()) => {
                            // one line per move (lesson 14)
                            self.move_said(id, generation, "switched", &head_line(self).unwrap_or_default(), "", self.now() - began);
                            Moved::Switched
                        }
                        Err(e) => {
                            self.move_failed(generation, id, &format!("its switch: {:?}", e.code), &e.message);
                            Moved::No
                        }
                    };
                }
            }
        }
    }

    /// `step`'s job killed, with every process of its group: whether it was
    /// seen to end.
    async fn move_kill(&self, g: &JsValue, (id, generation): (&str, u64), step: Step) -> bool {
        let (exit, out) = self.move_sh(g, &moving::kill_script(step)).await;
        if exit != Some(0) {
            self.move_said(id, generation, "job outlived its kill", &format!("its {}: exit {exit:?}", step.word()), &out.chars().take(300).collect::<String>(), 0);
        }
        exit == Some(0)
    }

    /// A wake asked between a move's passes (none runs in this isolate): its
    /// stop is looked at now, not at its next minute, so the move gives way
    /// at once (Codex on FIN-851).
    pub(super) async fn move_look_now(&self) {
        let woken = match self.lifecycle().map(|l| l.phase) {
            Ok(Phase::Sleeping { generation, owes_start: true, restarting: false, .. }) => Some(generation),
            _ => None,
        };
        let Some(generation) = woken.filter(|g| self.move_under_way(*g) && !self.moving.get()) else { return };
        let id = self.meta(MetaKey::Id).ok().flatten().unwrap_or_default();
        match self.alarm_by(self.now()).await {
            Ok(()) => self.move_said(&id, generation, "look asked", "woken as it moved", "", 0),
            Err(e) => self.move_said(&id, generation, "look not asked", &format!("{:?}", e.code), &e.message, 0),
        }
    }

    /// The head its copy's final flush posted, if clean and of this life.
    fn move_head_checked(&self, generation: u64) -> Option<fpac::Head> {
        let head = self.meta(MetaKey::MoveHead).ok().flatten().and_then(|l| fpac::Head::decode(&l));
        head.filter(|h| h.epoch == generation && h.clean && h.checkpoint.is_some())
    }

    /// One short run of `sh -c <script>` in its container (`MARK_EXEC_MS`):
    /// its exit (none when it was cut short) and its output's last bytes.
    async fn move_sh(&self, g: &JsValue, script: &str) -> (Option<i64>, String) {
        let keep = JsValue::from_f64(moving::ANSWER_KEEP_BYTES as f64);
        let argv = js::to_js(&json!(["sh", "-c", script]));
        match self.call("exec", &[g.clone(), argv, JsValue::from_f64(MARK_EXEC_MS as f64), keep]).await.and_then(|o| js::from_js(&o).map_err(CellError::host)) {
            Ok(out) => (out["exitCode"].as_i64(), out["output"].as_str().unwrap_or_default().to_string()),
            Err(e) => (None, e.message),
        }
    }

    /// The move's disk's props for its route (`disk_props`, a computer on no
    /// disk), while start `generation`'s move is under way: its own prefix;
    /// for its copy, that life, handed no head (a new disk); for its check,
    /// the life after it, handed the copy's head (the lever's `check`: none).
    /// From its meta, so an isolate that takes over arms it the same.
    #[inline(never)]
    pub(super) fn move_props(&self, id: &str, generation: u64) -> CellResult<JsValue> {
        let Some((step, _)) = self.move_step(generation) else { return Ok(JsValue::NULL) };
        let prefix = fpac::disk_prefix(id).ok_or_else(|| CellError::host(format!("{id} names no disk")))?;
        let name = prefix.trim_start_matches("disks/").trim_end_matches('/').to_string();
        let (epoch, head) = match step {
            Step::Copy => (generation, None),
            Step::Check => (generation + 1, (self.move_lever().as_deref() != Some("check")).then(|| self.meta(MetaKey::MoveHead).ok().flatten()).flatten()),
        };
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

    /// A move that gives way for a later sleep: no try spent, its state
    /// gone but its leftovers' mark (what it put is deleted at the next try).
    fn move_gives_way(&self, generation: u64, id: &str, why: &str, said: &str, ms: i64) {
        let _ = self.delete_meta(MetaKey::MoveLife).and_then(|()| self.delete_meta(MetaKey::MoveStep)).and_then(|()| self.delete_meta(MetaKey::MoveHead));
        self.move_said(id, generation, "not now", why, said, ms);
    }

    /// A move that failed: a try spent, its state gone but its leftovers'
    /// mark (deleted at the next try). Its line says whether the tries are
    /// spent: operators read it. Its job, if it runs on, goes with its
    /// container at this stop's destroy.
    fn move_failed(&self, generation: u64, id: &str, why: &str, said: &str) {
        let tries = self.meta(MetaKey::MoveTries).ok().flatten().and_then(|t| t.parse::<u32>().ok()).unwrap_or(0) + 1;
        let kept = self
            .set_meta(MetaKey::MoveTries, &tries.to_string())
            .and_then(|()| self.delete_meta(MetaKey::MoveLife))
            .and_then(|()| self.delete_meta(MetaKey::MoveStep))
            .and_then(|()| self.delete_meta(MetaKey::MoveHead));
        // its tries the number; the last says they are spent
        let spent = if tries >= moving::TRIES_MAX { " (its tries are spent)" } else { "" };
        self.move_said(id, generation, "failed", &format!("{why}{spent}"), said, i64::from(tries));
        if let Err(e) = kept {
            self.move_said(id, generation, "state not kept", &format!("{:?}", e.code), &e.message, i64::from(tries));
        }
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
        let now = self.now();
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
        writes.extend([MetaKey::MoveLife, MetaKey::MoveStep, MetaKey::MoveHead, MetaKey::MoveTries, MetaKey::MoveLeftovers].map(|k| (DELETE_META, vec![k.key().into()])));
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
        if !moving::saves_expired(at, self.now()) || !self.saves().is_ok_and(|s| s.every_save().iter().any(|v| v.at_ms <= at)) {
            return;
        }
        match self.update_saves(|s| s.let_go_taken_by(at)) {
            Ok(lost) => self.forget(lost).await,
            Err(e) => self.say_failed(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "move": "old saves kept", "error": e.code }), json!({ "message": e.message })),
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
        self.move_said(id, 0, "went back", "an operator chose a save it had before its move", "", number as i64);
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
            "step": self.meta(MetaKey::MoveStep)?,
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

impl ComputerCell {
    /// One line of a move's (lesson 14): what it did and why, in the
    /// platform's words, naming its computer, and a number (the time it had
    /// left, or objects deleted); what its job or an error said (`said`,
    /// which may hold a path) only while its owner lets Finite diagnose it
    /// (FIN-1108). Not async, so each caller's state machine holds no
    /// encoder of its own.
    fn move_said(&self, id: &str, generation: u64, what: &str, why: &str, said: &str, n: i64) {
        let line = json!({ "computer": id, "move": what, "generation": generation, "why": why, "n": n });
        let said = if said.is_empty() { Value::Null } else { json!({ "said": said }) };
        match what {
            "failed" | "job outlived its kill" | "state not kept" | "look not asked" => self.say_failed(line, said),
            _ => self.say(line, said),
        }
    }

    /// A step's answer on its line (`copied`, `checked`): what its job said,
    /// only while its owner lets Finite diagnose it.
    fn move_did(&self, id: &str, generation: u64, what: &str, said: &Value) {
        self.say(json!({ "computer": id, "move": what, "generation": generation }), json!({ "said": said }));
    }
}

/// The head stored, for the switch's line.
fn head_line(c: &ComputerCell) -> Option<String> {
    c.disk().ok().flatten().and_then(|d| d.head).map(|h| h.encode())
}
