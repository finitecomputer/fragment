//! A test fleet's levers on a computer (`POST /api/test/computer`;
//! levers.rs in the cell, `computer::calls::Lever`): moved out of
//! computer.rs as they were (FIN-986). A fleet without test hooks never
//! reaches them (`ComputerCell::route`).

use super::*;

impl ComputerCell {
    /// A test fleet's lever on this computer (`POST /api/test/computer`,
    /// docs/api.md): `kill` sends SIGKILL to the guest's PID 1, so its
    /// container exits as a crash does and its real exit is reported;
    /// `saves` answers what it keeps of its saves and what its last start
    /// restored; `fail-saves {times}` fails its next saves (0: none more);
    /// `hang-backups {ms}` makes its container's backups never answer, as a
    /// sick one's (r4, r6), and bounds its saves' backups by `ms` (0: its
    /// shim back); `hold-saves {on}` holds each save before its backups
    /// until it is let go (`on: false`), within their budget; `alive-check
    /// {ms, freeze}` makes its next start wait
    /// `ms` for its guest to read its view, as a start from a snapshot does,
    /// with `freeze` its guest stopped so it never does (#362); `always-on
    /// {on}` is its owner's plan changing (the plan itself does not reach a
    /// computer yet); `expire-sign-ins` puts every own-key sign-in under way
    /// past its time (its owner's Vault's, and any begun here before the
    /// move); `expire-held {provider, ms?}` makes each access token its
    /// owner's Vault holds at that connection due for a refresh at its next
    /// use, its life ending `ms` from now (none: now), as its life running
    /// out would (a deployment that keeps connections in
    /// Vaults: vault/held.rs); `vault-wipe-as-before` wipes its owner's Vault as a release
    /// from before asks did, leaving its asks; `legacy-grants {agent, row?}` makes an agent's row from
    /// before the grants' move owed, as step 6 keeps one its fragment had not
    /// taken (`fragment_core::grants::Owed`), then reads what is owed;
    /// `legacy-own-key {provider, key?}` and `legacy-sign-in {provider}`
    /// keep an own key, or begin its sign-in, as a release before the own
    /// keys' move did (M16), here;
    /// `legacy-uses {month?, row?}` makes a month of uses owed as step 7
    /// keeps one (`row`: its `[{agent, provider, calls, micros}]`), handed
    /// over at its owner's next look, then reads every month owed;
    /// `fail-restore {save}` stops the restore of each start from save
    /// `save` (its number; 0: none) for want of room, a failed start as
    /// the sandbox runtime's guard makes one on a disk too small for it;
    /// `damage-restores {times}` damages the next restores on their way, one
    /// byte each, and `damage-stored {save}` R2's copy of save `save`
    /// (cell/backups.mjs);
    /// `slow-snapshot {ms}` makes its next sleep's snapshot one that takes
    /// `ms` (0: none), taken whether or not the deployment takes snapshots,
    /// holding its container meanwhile as the runtime's does;
    /// `snapshot-bound {ms}` gives its next sleep's snapshot `ms`;
    /// `fpac` reads its disk's row; `fpac-head {head}`, asleep, makes
    /// `head` its disk's newest, the head it had the one before, as a life
    /// whose last head will not open leaves it;
    /// `clean-age {ms?}` keeps its disk's cleaner off objects younger than
    /// `ms` alone (none: a day); `clean` makes its cleaner's pass now;
    /// `compact {ms?}` its disk's compaction now (`compact_ask`), its head
    /// posted `ms` after the cleaner's answer (a wake meanwhile wins);
    /// `stored {ms?, on?}` reads its count of what it keeps in the bucket as
    /// it stands; `ms` puts its last count that much earlier (a day passing)
    /// and, as `on: true`, has its alarm count and send at once (its pause
    /// cleared); `on: false` counts here instead and keeps the row owed,
    /// unsent, as a ledger that did not answer would (its alarm's pause too).
    pub(super) async fn lever(&self, b: &calls::Lever) -> CellResult<Value> {
        assert!(self.cfg.test_hooks, "only a test fleet pulls a computer's levers");
        if b.op == "schema" {
            return crate::schema::view(self.sql(), &fragment_core::migrate::COMPUTER);
        }
        let id = self.must(MetaKey::Id)?;
        match b.op.as_str() {
            "fail-saves" => {
                // 0 clears it: the saves after it fail no more
                let times = b.times.filter(|t| *t <= FAIL_SAVES_MAX).ok_or_else(|| CellError::invalid(format!("fail-saves names its times, 0 to {FAIL_SAVES_MAX}")))?;
                match times {
                    0 => self.delete_meta(MetaKey::FailSaves)?,
                    n => self.set_meta(MetaKey::FailSaves, &n.to_string())?,
                }
                console_log!("{}", json!({ "computer": id, "lever": "fail-saves", "times": times }));
                Ok(json!({ "computer": id, "failSaves": times }))
            }
            "hang-backups" => {
                // a sick container's backups (r4, r6): its shim never answers,
                // and its saves' backups are given `ms` (0: the shim back)
                let ms = b.ms.map(i64::from).filter(|ms| *ms <= BACKUPS_MS).ok_or_else(|| CellError::invalid(format!("hang-backups names its ms, 0 to {BACKUPS_MS}")))?;
                let generation = match self.lifecycle()?.phase {
                    Phase::Awake { generation, .. } => Some(generation),
                    _ => None,
                };
                let script = if ms > 0 { SHIM_HANG } else { SHIM_UNHANG };
                match generation {
                    Some(g) => self.mark(&JsValue::from_f64(g as f64), script, MARK_EXEC_MS).await?,
                    None if ms > 0 => return Err(CellError::invalid("it is not awake: wake it first")),
                    None => {}
                }
                match ms {
                    0 => self.delete_meta(MetaKey::HangBackups)?,
                    ms => self.set_meta(MetaKey::HangBackups, &ms.to_string())?,
                }
                console_log!("{}", json!({ "computer": id, "lever": "hang-backups", "ms": ms, "generation": generation }));
                Ok(json!({ "computer": id, "hangBackups": ms }))
            }
            "alive-check" => {
                // its next start waits for its guest as one from a snapshot
                // does; frozen, its guest never reads its view (#362)
                let ms = b.ms.map(i64::from).filter(|ms| (1..=ALIVE_MS).contains(ms)).ok_or_else(|| CellError::invalid(format!("alive-check names its ms, 1 to {ALIVE_MS}")))?;
                let freeze = b.freeze.unwrap_or(false);
                self.set_meta(MetaKey::AliveCheck, &json!({ "ms": ms, "freeze": freeze }).to_string())?;
                console_log!("{}", json!({ "computer": id, "lever": "alive-check", "ms": ms, "freeze": freeze }));
                Ok(json!({ "computer": id, "aliveCheck": { "ms": ms, "freeze": freeze } }))
            }
            "hold-saves" => {
                // its saves wait before their backups while on (off: the one
                // waiting goes on), so a test acts as one is under way
                let on = b.on.ok_or_else(|| CellError::invalid("hold-saves names on: true or false"))?;
                if on { self.set_meta(MetaKey::HoldSaves, "1")? } else { self.delete_meta(MetaKey::HoldSaves)? }
                console_log!("{}", json!({ "computer": id, "lever": "hold-saves", "on": on }));
                Ok(json!({ "computer": id, "holdSaves": on }))
            }
            "snapshot-bound" => {
                // its next sleep's snapshot is given `ms`, as one after a
                // slow save is (0: what its sleep leaves it)
                let ms = b.ms.map(i64::from).filter(|ms| *ms <= SNAPSHOT_MAX_MS).ok_or_else(|| CellError::invalid(format!("snapshot-bound names its ms, 0 to {SNAPSHOT_MAX_MS}")))?;
                match ms {
                    0 => self.delete_meta(MetaKey::SnapshotBound)?,
                    ms => self.set_meta(MetaKey::SnapshotBound, &ms.to_string())?,
                }
                console_log!("{}", json!({ "computer": id, "lever": "snapshot-bound", "ms": ms }));
                Ok(json!({ "computer": id, "snapshotBound": ms }))
            }
            "slow-snapshot" => {
                // its next sleep's snapshot takes `ms`, as a disk's first
                // snapshot after it grew does (local workerd takes none); a
                // deployment that takes real ones keeps no made-up one
                if self.cfg.computer_snapshots {
                    return Err(CellError::invalid("this deployment takes snapshots of its own: slow-snapshot makes one where none is taken"));
                }
                let ms = b.ms.map(i64::from).filter(|ms| *ms <= SNAPSHOT_MAX_MS).ok_or_else(|| CellError::invalid(format!("slow-snapshot names its ms, 0 to {SNAPSHOT_MAX_MS}")))?;
                match ms {
                    0 => self.delete_meta(MetaKey::SlowSnapshot)?,
                    ms => self.set_meta(MetaKey::SlowSnapshot, &ms.to_string())?,
                }
                console_log!("{}", json!({ "computer": id, "lever": "slow-snapshot", "ms": ms }));
                Ok(json!({ "computer": id, "slowSnapshot": ms }))
            }
            "slow-tell" | "slow-start-tell" => {
                // its next restart's (or start's, within TELL_MAX_MS) owner is told `ms` late (0:
                // on time), as a slow principal answers: the window in which
                // its alarm makes the start the restart owed (`drive_events`'
                // answer), or its owner's sleep ends a start before it is made
                let key = if b.op == "slow-tell" { MetaKey::SlowTell } else { MetaKey::SlowStartTell };
                let ms = b.ms.map(u64::from).filter(|ms| *ms <= SLOW_TELL_MAX_MS).ok_or_else(|| CellError::invalid(format!("{} names its ms, 0 to {SLOW_TELL_MAX_MS}", b.op)))?;
                match ms {
                    0 => self.delete_meta(key)?,
                    ms => self.set_meta(key, &ms.to_string())?,
                }
                console_log!("{}", json!({ "computer": id, "lever": b.op, "ms": ms }));
                Ok(json!({ "computer": id, "slowTell": ms }))
            }
            "fail-starts" | "fail-takeover-destroys" | "fail-unmark" => {
                // the next `times` starts fail with their container up, or
                // the next takeovers' destroys leave it running, or the next
                // final save unmarks fail before removing `/run/computer/saving`
                // (0: none)
                let key = match b.op.as_str() {
                    "fail-starts" => MetaKey::FailStarts,
                    "fail-unmark" => MetaKey::FailUnmark,
                    _ => MetaKey::FailTakeOverDestroys,
                };
                let times = b.times.filter(|t| *t <= LEVER_FAILS_MAX).ok_or_else(|| CellError::invalid("it names its times, 0 to 10"))?;
                self.set_meta(key, &times.to_string())?;
                Ok(json!({ "computer": id }))
            }
            "alarm-in" => {
                // its alarm fires in `ms`, whatever its lifecycle asked for
                let ms = b.ms.ok_or_else(|| CellError::invalid("alarm-in names its ms"))?;
                self.alarm_at(Some(self.now() + i64::from(ms))).await?;
                Ok(json!({ "computer": id }))
            }
            "clock" => {
                // its clock moves on `ms` (none: read as it is), as that
                // much time passing would: what fell due by then is due,
                // its alarm fires at once for it, and a wait on it ends
                // (`wait_clock`, its host's bounds); a local fleet's alone
                if !self.clock_moves() {
                    return Err(CellError::new(ErrorCode::Forbidden, "a computer's clock moves on a local fleet alone: a preview's bill real time"));
                }
                if let Some(ms) = b.ms {
                    if !(1..=CLOCK_MOVE_MAX_MS).contains(&ms) {
                        return Err(CellError::invalid(format!("clock moves on 1 to {CLOCK_MOVE_MAX_MS} ms")));
                    }
                    // its alarm stays where it was on its clock: set again, the
                    // runtime's comes `ms` sooner
                    let due = self.alarm_due().await?;
                    let offset_ms = self.clock().offset_ms + i64::from(ms);
                    self.set_meta(MetaKey::Clock, &offset_ms.to_string())?;
                    self.clock_offset.set(Some(offset_ms));
                    // its host told at once (`host` tells it the clock): a
                    // wait under way there (a snapshot's hold, a bound)
                    // ends at its next look, not at its next call
                    self.host()?;
                    if let Some(at) = due {
                        self.alarm_at(Some(at)).await?;
                    }
                    console_log!("{}", json!({ "computer": id, "lever": "clock", "ms": ms, "offset": offset_ms }));
                }
                assert!(self.clock().offset_ms >= i64::from(b.ms.unwrap_or(0)), "a clock moved on is at least that far on");
                Ok(json!({ "computer": id, "now": self.now(), "offset": self.clock().offset_ms, "alarm": self.alarm_due().await? }))
            }
            "stall-failing-start" | "stall-takeover" | "stall-unhold" => {
                // its next start that fails waits `ms` between storing that
                // it fails and destroying its container, or its next
                // takeover of a start destroying, before its destroy, or its
                // next let-go of a hold between its look and its command (0: none)
                let key = match b.op.as_str() {
                    "stall-takeover" => MetaKey::StallTakeOver,
                    "stall-unhold" => MetaKey::StallUnhold,
                    _ => MetaKey::StallFailingStart,
                };
                let ms = b.ms.filter(|ms| u64::from(*ms) <= STALL_FAILING_START_MAX_MS).ok_or_else(|| CellError::invalid("it names its ms, 0 to 600000"))?;
                self.set_meta(key, &ms.to_string())?;
                Ok(json!({ "computer": id }))
            }
            "expire-sign-ins" => {
                // every own-key sign-in under way is past its time, as ten
                // minutes would leave it: its owner's Vault's, and any begun
                // here before the move; each row stays, refused by its expiry
                self.exec("UPDATE own_signins SET expires_at = ?", vec![self.now().into()])?;
                let here = self.rows("SELECT COUNT(*) AS n FROM own_signins", vec![])?.first().and_then(|r| r["n"].as_u64()).unwrap_or(0);
                let vault = crate::vault::expire_sign_ins(&self.env, &self.must(MetaKey::Owner)?).await?;
                Ok(json!({ "computer": id, "expiredSignIns": here + vault }))
            }
            "expire-held" => {
                let provider = b.provider.as_deref().ok_or_else(|| CellError::invalid("expire-held names its provider"))?;
                let expired = crate::vault::held::expire(&self.env, &self.must(MetaKey::Owner)?, provider, b.ms).await?;
                Ok(json!({ "computer": id, "expired": expired }))
            }
            "vault-wipe-as-before" => {
                // its owner's Vault wiped as a release from before asks
                // wipes it (a rollback's): the tables alone, the asks left
                let left = crate::vault::wipe_as_before(&self.env, &self.must(MetaKey::Owner)?).await?;
                Ok(json!({ "computer": id, "asksLeft": left }))
            }
            "legacy-own-key" | "legacy-sign-in" => {
                // as a release before the move kept them (a computer from
                // before it): an own key, written when given, then which it
                // holds (never a key); or a sign-in begun here, its nonce and
                // the provider's page to send a browser to
                let provider = b.provider.as_deref().unwrap_or_default();
                let row = self.cfg.providers.get(provider).filter(|p| p.kind == Kind::Own).ok_or_else(|| CellError::invalid(format!("{} names an own key's provider", b.op)))?;
                let scope = crate::keys::scope(SEAL_CLASS, &self.state);
                if b.op == "legacy-own-key" {
                    if let Some(key) = &b.key {
                        let sealed = crate::keys::seal(&self.env, &scope, key.as_bytes()).await?;
                        self.exec(
                            "INSERT INTO own_keys (provider, sealed, set_at) VALUES (?, ?, ?) ON CONFLICT (provider) DO UPDATE SET sealed = excluded.sealed, set_at = excluded.set_at",
                            vec![provider.into(), sealed.into(), self.now().into()],
                        )?;
                    }
                    return Ok(json!({ "computer": id, "held": self.owed_own()? }));
                }
                let o = row.oauth.as_ref().ok_or_else(|| CellError::invalid(format!("{provider} has no sign-in")))?;
                let nonce = own_signin::nonce(&js::random_bytes::<{ own_signin::NONCE_BYTES }>());
                let verifier = own_signin::b64url(&js::random_bytes::<{ own_signin::VERIFIER_BYTES }>());
                let sealed = crate::keys::seal(&self.env, &scope, verifier.as_bytes()).await?;
                self.exec(
                    "INSERT INTO own_signins (nonce, provider, sealed, expires_at) VALUES (?, ?, ?, ?)",
                    vec![own_signin::nonce_key(&nonce).into(), provider.into(), sealed.into(), (self.now() + own_signin::SIGNIN_TTL_MS).into()],
                )?;
                let url = own_signin::authorize_url(o, &crate::connections::callback_url(self.cfg, provider), &own_signin::challenge(&verifier), &nonce);
                Ok(json!({ "computer": id, "nonce": nonce, "url": url }))
            }
            "simplex" => {
                // its bridge's word that its image does SimpleX (`said_simplex`), or its forgetting
                let on = b.on.ok_or_else(|| CellError::invalid("simplex names on: true or false"))?;
                if on {
                    if version_running(&self.lifecycle()?, &self.saves()?).is_none() {
                        return Err(CellError::invalid("it is not running: wake it first"));
                    }
                    self.said_simplex().await?;
                } else {
                    self.delete_meta(MetaKey::Simplex)?;
                    self.tell_owner().await;
                }
                let view = self.view().await?;
                Ok(json!({ "computer": id, "simplex": view.simplex }))
            }
            "damage" | "fail" => {
                // `damage`: one byte of each flipped, its length kept, as
                // FIN-775's handover came out of a container (its receiver's
                // check refuses it); `fail`: each answered 500 once its
                // container answered (a handover's answer lost after it packed)
                let path = b.path.as_deref().filter(|p| p.starts_with('/')).ok_or_else(|| CellError::invalid("damage and fail name their bridge's path"))?;
                let times = b.times.unwrap_or(1);
                let method = if b.op == "damage" { "damagePort" } else { "failPort" };
                self.call(method, &[JsValue::from_str(path), JsValue::from_f64(f64::from(times))]).await?;
                Ok(json!({ "computer": id, "op": b.op, "path": path, "times": times }))
            }
            "fail-set" => {
                // the next `times` sets of its move records to step `path` fail
                let times = b.times.unwrap_or(1);
                self.failing_sets.replace((b.path.clone().unwrap_or_default(), times));
                Ok(json!({ "computer": id, "op": b.op, "times": times }))
            }
            "fail-read" => {
                // the next `times` reads of its SimpleX move records marked
                // moved fail, as a computer gone unavailable once its core
                // stopped would (simplex_move.rs's failure handler, unable
                // to read its mark); a move's first read, before its
                // handover, reads as ever
                let times = b.times.unwrap_or(1);
                self.failing_reads.set(times);
                Ok(json!({ "computer": id, "op": b.op, "times": times }))
            }
            "always-on" => {
                let on = b.on.ok_or_else(|| CellError::invalid("always-on names on: true or false"))?;
                self.drive(Event::AlwaysOn { on }).await?;
                console_log!("{}", json!({ "computer": id, "lever": "always-on", "on": on }));
                Ok(json!({ "computer": id, "alwaysOn": on, "view": self.view().await? }))
            }
            "kill" => {
                // the container this isolate signals is the one it watches
                if let Some(exited) = self.take_over().await? {
                    self.drive(exited).await?;
                }
                let Some(generation) = self.lifecycle()?.running() else {
                    return Err(CellError::invalid("it is not running: wake it first"));
                };
                // on a disk, its daemon's count as it is killed (a crash
                // test's evidence that writes were shipping)
                let unshipped = if self.lifecycle()?.disk() {
                    let argv = js::to_js(&json!(["sh", "-c", DISK_STATUS]));
                    let out = self.call("exec", &[JsValue::from_f64(generation as f64), argv, JsValue::from_f64(DISK_STATUS_EXEC_MS as f64)]).await.ok().and_then(|o| js::from_js(&o).ok());
                    out.and_then(|o| fpac::Status::read(o["output"].as_str().unwrap_or_default())).map(|s| s.unshipped_bytes)
                } else {
                    None
                };
                let sent = self.call("signal", &[JsValue::from_f64(generation as f64), JsValue::from_f64(SIGKILL)]).await?;
                if sent.as_bool() != Some(true) {
                    return Err(CellError::host(format!("start {generation}'s container is not running here")));
                }
                console_log!("{}", json!({ "computer": id, "lever": "kill", "generation": generation, "unshipped": unshipped }));
                Ok(json!({ "computer": id, "killed": generation, "unshipped": unshipped }))
            }
            "damage-restores" => {
                // the next `times` restores of its saves each come with one
                // byte flipped on their way through the gateway, their length
                // kept, as FIN-775's transfers came (0: none); answers how
                // many the lever's last pull left unspent
                let times = b.times.filter(|t| *t <= LEVER_FAILS_MAX).ok_or_else(|| CellError::invalid("it names its times, 0 to 10"))?;
                let unspent = self.call("damage", &[JsValue::from_f64(f64::from(times))]).await?.as_f64().map_or(0, |n| n as u32);
                console_log!("{}", json!({ "computer": id, "lever": b.op, "times": times, "unspent": unspent }));
                Ok(json!({ "computer": id, "unspent": unspent }))
            }
            "damage-stored" => {
                // save `save`'s archives in R2, one byte of each flipped: a
                // stored copy really bad, which a start finds unusable
                let n = b.save.ok_or_else(|| CellError::invalid("damage-stored names its save's number"))?;
                let saves = self.saves()?;
                let save = saves.every_save().into_iter().find(|s| s.number == n).ok_or_else(|| CellError::invalid(format!("no save {n}")))?;
                for record in &save.records {
                    self.call("damageStored", &[js::to_js(record)]).await?;
                }
                console_log!("{}", json!({ "computer": id, "lever": b.op, "save": n }));
                Ok(json!({ "computer": id }))
            }
            "fail-restore" => {
                // each start that restores save `save` stops its restore for
                // want of room, as on a disk that save no longer fits (0: none)
                let save = b.save.ok_or_else(|| CellError::invalid("fail-restore names its save's number (0: none)"))?;
                match save {
                    0 => self.delete_meta(MetaKey::FailRestore)?,
                    n => self.set_meta(MetaKey::FailRestore, &n.to_string())?,
                }
                console_log!("{}", json!({ "computer": id, "lever": "fail-restore", "save": save }));
                Ok(json!({ "computer": id, "failRestore": save }))
            }
            "disk" => {
                // a read of its disk as `DISK_READ`'s answer would give it,
                // kept and told as one is (`read_disk`): a test fleet's
                // computers share their host's disk, which never fills
                let (total, free) = b.total.zip(b.free).filter(|(t, f)| *t > 0 && f <= t).ok_or_else(|| CellError::invalid("disk names its total and free bytes, free at most total"))?;
                let d = fragment_core::computer::ComputerDisk { total, free, at: self.now(), generation: self.lifecycle()?.generation(), data: b.data };
                let kept = self.update_saves(|s| s.measured(d))?;
                console_log!("{}", json!({ "computer": id, "lever": "disk", "total": total, "free": free, "data": b.data, "kept": kept }));
                Ok(json!({ "computer": id, "disk": d, "kept": kept }))
            }
            "saves" => {
                let life = self.lifecycle()?;
                let mut v = serde_json::to_value(self.saves()?).map_err(|e| CellError::host(e.to_string()))?;
                v["computer"] = json!(id);
                v["generation"] = json!(life.generation());
                v["saving"] = json!(life.saving());
                v["unsavedSince"] = json!(life.unsaved_since_ms());
                v["freeSince"] = json!(life.free_since_ms());
                v["keepalives"] = json!(life.keepalives());
                // when this isolate last heard its guest read its view (a
                // test waits for its bridge to take a lever's read so)
                v["heard"] = json!(self.heard_ms.get());
                v["heldUntil"] = json!(life.held_until_ms());
                v["saveDue"] = json!(life.save_due_ms());
                v["unmarkDue"] = json!(life.unmark_due_ms());
                v["unmarkOwed"] = json!(life.unmark_owed());
                v["phase"] = json!(life.phase);
                v["failures"] = json!(life.failures());
                // a container runs for this object, whichever start's
                v["running"] = json!(self.container_running().await);
                // the keepalives the runtime holds open, beside those it counts
                v["keepalivesHeld"] = json!(self.keepalives_held()?);
                v["failSaves"] = json!(self.meta(MetaKey::FailSaves)?.and_then(|n| n.parse::<u32>().ok()).unwrap_or(0));
                v["hangBackups"] = json!(self.meta(MetaKey::HangBackups)?.and_then(|n| n.parse::<i64>().ok()).unwrap_or(0));
                v["holdSaves"] = json!(self.meta(MetaKey::HoldSaves)?.is_some());
                v["stallUnhold"] = json!(self.meta(MetaKey::StallUnhold)?.is_some());
                // a lever's slow snapshot not yet taken (taken as it begins)
                v["slowSnapshot"] = json!(self.meta(MetaKey::SlowSnapshot)?.is_some());
                // a lever's slow tell not yet taken (taken as its wait begins)
                v["slowTell"] = json!(self.meta(MetaKey::SlowTell)?.is_some());
                // its clock, and when its alarm fires on it (a test that
                // moves it reads its deadlines here)
                v["now"] = json!(self.now());
                v["offset"] = json!(self.clock().offset_ms);
                v["alarm"] = json!(self.alarm_due().await?);
                Ok(v)
            }
            "clean-age" => {
                // its disk's cleaner keeps objects younger than `ms` (a test
                // fleet's disk has nothing a day old); none: the day again
                match b.ms {
                    Some(ms) => self.set_meta(MetaKey::CleanAge, &ms.to_string())?,
                    None => self.delete_meta(MetaKey::CleanAge)?,
                }
                Ok(json!({ "computer": id, "cleanAgeMs": b.ms }))
            }
            "clean" => {
                // its disk's cleaner's pass now, as its alarm asks it: none
                // when one may not run (awake, its head not clean, no
                // cleaner), and never during its storage's turn
                if self.counting.get() {
                    return Err(CellError::invalid("a count or a cleaner's pass is under way: ask again"));
                }
                let Some(ask) = self.clean_ask(&id)? else { return Ok(json!({ "computer": id, "cleaned": null })) };
                self.counting.set(true);
                let _ends = Ends(self.counting.clone());
                let done = crate::cleaner::ask(&self.env, &ask).await?;
                Ok(json!({ "computer": id, "cleaned": done, "delete": ask.delete }))
            }
            "compact" => {
                // its disk's compaction now, as its alarm asks it after a
                // cleaner's pass: none when one may not run; `ms`, its head
                // posted that long after its answer, on its clock (a wake
                // meanwhile wins)
                if self.counting.get() {
                    return Err(CellError::invalid("a count or a cleaner's pass is under way: ask again"));
                }
                let Some(ask) = self.compact_ask(&id)? else { return Ok(json!({ "computer": id, "compacted": null })) };
                self.counting.set(true);
                let _ends = Ends(self.counting.clone());
                let done = crate::cleaner::ask_compact(&self.env, &ask).await?;
                if let Some(ms) = b.ms.filter(|ms| *ms > 0) {
                    self.wait_clock(i64::from(ms)).await;
                }
                let head = match &done.head {
                    Some(line) => self.disk_head(ask.epoch, line)?,
                    None => Value::Null,
                };
                Ok(json!({ "computer": id, "epoch": ask.epoch, "compacted": done, "head": head }))
            }
            "stored" => {
                let stored = match (b.on, b.ms) {
                    // counted here, its row kept owed as after a send that failed (its alarm pauses)
                    (Some(false), ms) => {
                        let stored = self.count_stored(ms.map_or(0, i64::from), false).await?;
                        self.stored_retry_ms.set(self.now() + STORED_RETRY_MS);
                        stored
                    }
                    // its alarm's to count and send, at once
                    (Some(true), _) | (None, Some(_)) => {
                        let mut stored = self.stored()?;
                        // never under a count under way, which writes its own after it
                        if let Some(ms) = b.ms.filter(|_| stored.owed_from_ms.is_none() && !self.counting.get()) {
                            stored.at_ms = stored.at_ms.map(|at| at - i64::from(ms));
                            self.set_meta(MetaKey::Stored, &stored.text())?;
                        }
                        self.stored_retry_ms.set(0);
                        self.alarm_by(self.now()).await?;
                        stored
                    }
                    // the count as it stands, nothing moved
                    (None, None) => self.stored()?,
                };
                let owed = stored.owed_batch(&id).map(|b| b.rows);
                // and its disk's writes, as charged up to and owed
                let written = written_of(&self.sql())?.map(|w| json!({ "settled": w.settled, "open": w.open.iter().map(|(e, o)| json!([e, o.bytes, o.objects, o.newer_at])).collect::<Vec<_>>(), "n": w.n, "owed": w.owed_batch(&id).map(|b| b.rows) }));
                Ok(json!({ "computer": id, "atMs": stored.at_ms, "savesBytes": stored.saves_bytes, "diskBytes": stored.disk_bytes, "owed": owed, "written": written }))
            }
            // its last count's disk bytes, as a test fleet sets them (no
            // test writes a disk tens of GB big): what its owner's view
            // (`kept`) then says. Never under a
            // count, which writes its own after it.
            "stored-disk" => {
                let bytes = b.data.ok_or_else(|| CellError::invalid("stored-disk names its data: the bytes its disk keeps"))?;
                if self.counting.get() {
                    return Err(CellError::invalid("a count is under way: ask again"));
                }
                let mut stored = self.stored()?;
                // never the bytes of a row still owed: it is made again the same until taken
                if stored.owed_from_ms.is_some() {
                    return Err(CellError::invalid("a row of its count is owed: ask again once it is sent"));
                }
                stored.disk_bytes = bytes;
                stored.at_ms.get_or_insert(self.now());
                self.set_meta(MetaKey::Stored, &stored.text())?;
                Ok(json!({ "computer": id, "atMs": stored.at_ms, "savesBytes": stored.saves_bytes, "diskBytes": stored.disk_bytes }))
            }
            // its disk's row (docs/computers.md, "A disk"), as stored
            "fpac" => {
                let disk = self.disk()?;
                Ok(json!({
                    "disk": self.lifecycle()?.disk(),
                    "volume": disk.map(|d| d.volume),
                    "head": disk.and_then(|d| d.head).map(|h| h.encode()),
                    "back": disk.and_then(|d| d.back).map(|h| h.encode()),
                    "sleptUnshipped": disk.and_then(|d| d.slept_unshipped),
                    "cameUp": disk.map(|d| d.came_up),
                    // when this isolate last heard its guest read its view
                    "heard": self.heard_ms.get(),
                    "fell": self.meta(MetaKey::DiskFell)?.and_then(|j| crate::json_text::<Value>(&j).ok()),
                    "move": self.move_view()?,
                }))
            }
            // its next move onto a disk fails at `step` (moving.rs)
            "fpac-move-fail" => self.move_fail_lever(b.step.as_deref()),
            // a computer with saves, as one made before its deployment put
            // computers on disks: made on a disk, never started (moving.rs)
            "fpac-saves" => self.saves_lever(),
            // what one life of its disk put in the bucket, as the bucket
            // lists it (a test's evidence of what shipped, apart from the
            // head's rules): at most a page of names
            "fpac-objects" => {
                let epoch = b.epoch.ok_or_else(|| CellError::invalid("fpac-objects names its life's epoch"))?;
                let prefix = fpac::disk_prefix(&id).ok_or_else(|| CellError::invalid("this computer is on no disk"))?;
                let (names, more) = js::blob_list(&self.env, js::BLOBS, &format!("{prefix}e{epoch}/")).await?;
                Ok(json!({ "computer": id, "epoch": epoch, "objects": names.iter().map(|n| n.rsplit('/').next().unwrap_or_default()).collect::<Vec<_>>(), "more": more }))
            }
            // FIN-1048's measurement (cell/fin1048.mjs; a draft PR's scratch):
            // the runtime disk its next start opens ("pack", "nopack"), or its
            // own image ("off")
            "fin1048-mode" => {
                let mode = b.head.as_deref().filter(|m| ["pack", "nopack", "off"].contains(m)).ok_or_else(|| CellError::invalid("fin1048-mode names its head: pack, nopack or off"))?;
                js::blob_put_bytes(&self.env, js::BLOBS, "fin1048/mode", mode.as_bytes()).await?;
                Ok(json!({ "computer": id, "fin1048": mode }))
            }
            // what the platform's own exec sees in its running start: its
            // root, mounts, /data, /run, both disks' daemons and the loader's log
            "fin1048" => {
                let Some(generation) = self.lifecycle()?.running() else {
                    return Err(CellError::invalid("it is not running"));
                };
                let argv = js::to_js(&json!(["sh", "-c", FIN1048_DIAG]));
                let out = js::from_js(&self.call("exec", &[JsValue::from_f64(generation as f64), argv, JsValue::from_f64(15_000.0), JsValue::from_f64(60_000.0)]).await?).map_err(CellError::host)?;
                Ok(json!({ "computer": id, "generation": generation, "exitCode": out["exitCode"], "output": out["output"] }))
            }
            // its running daemon's own count, as its sleep's wait reads it
            // (`fpac status`): what it holds unshipped this moment
            "fpac-status" => {
                let Some(generation) = self.lifecycle()?.running() else {
                    return Err(CellError::invalid("it is not running"));
                };
                let argv = js::to_js(&json!(["sh", "-c", DISK_STATUS]));
                let out = js::from_js(&self.call("exec", &[JsValue::from_f64(generation as f64), argv, JsValue::from_f64(DISK_STATUS_EXEC_MS as f64)]).await?).map_err(CellError::host)?;
                let status = fpac::Status::read(out["output"].as_str().unwrap_or_default());
                Ok(json!({ "computer": id, "generation": generation, "unshipped": status.map(|s| s.unshipped_bytes), "misses": status.map(|s| s.misses), "refetches": status.map(|s| s.refetches), "checkpoints": status.and_then(|s| s.checkpoints) }))
            }
            // a head that will not open, its newest, the one it had kept as
            // the head before: asleep only, as a life's last post leaves it
            // its disk's route refuses (503, as R2 down) for `ms` from its
            // next stop's signal, at most `fpac::guest_flush_ms`'s bound: its
            // final flush tried again until it lands (FIN-783)
            // (`fpac-refuse-pages-at-stop`: only its gets of map pages, the
            // loads its final checkpoint makes, FPAC v0.1.1 asking again)
            op @ ("fpac-refuse-at-stop" | "fpac-refuse-pages-at-stop") => {
                let max = fpac::guest_flush_ms(fpac::flush_kept_ms(self.rules().unsaved_max_ms));
                let ms = b.ms.map(i64::from).filter(|ms| (1..=max).contains(ms)).ok_or_else(|| CellError::invalid(format!("{op} names its ms, 1 to {max}")))?;
                let pages = op == "fpac-refuse-pages-at-stop";
                self.set_meta(MetaKey::RefuseAtStop, &format!("{ms}{}", if pages { " pages" } else { "" }))?;
                Ok(json!({ "computer": id, "refuseAtStop": ms, "pages": pages }))
            }
            "fpac-head" => {
                let line = b.head.as_deref().ok_or_else(|| CellError::invalid("fpac-head names a head"))?;
                let head = fpac::Head::decode(line).ok_or_else(|| CellError::invalid("fpac-head's head is not one"))?;
                let disk = self.disk()?.ok_or_else(|| CellError::invalid("this computer is on no disk"))?;
                if !matches!(self.lifecycle()?.phase, Phase::Asleep { .. }) {
                    return Err(CellError::invalid("fpac-head moves the head of a computer asleep"));
                }
                self.set_disk_heads(Some(&head), disk.head.as_ref())?;
                Ok(json!({ "head": head.encode(), "back": disk.head.map(|h| h.encode()) }))
            }
            "legacy-grants" => {
                // an agent's row from before the move that its fragment had
                // not taken when step 6 dropped the old rows: owed, as that
                // step keeps it (`{connections, accounts}`), when named; then
                // what is owed, or none
                let agent = b.agent.as_deref().ok_or_else(|| CellError::invalid("legacy-grants names its agent"))?;
                let identity = self.runs(agent)?;
                if let Some(written) = &b.row {
                    let row = grants::Row::of(written).ok_or_else(|| CellError::invalid("a row is its connections as stored and its accounts"))?;
                    let mut owed = self.owed()?;
                    owed.0.insert(agent.to_string(), (identity, row));
                    self.set_meta(MetaKey::GrantsOwed, &owed.stored().expect("one owed"))?;
                }
                let row = self.owed()?.0.remove(agent).map(|(_, row)| row.value());
                Ok(json!({ "computer": id, "agent": agent, "row": row }))
            }
            "legacy-uses" => {
                // a month of uses from before the move, owed as step 7 keeps
                // one (`[{agent, provider, calls, micros}]`), when named:
                // handed over at its owner's next look, as by a computer that
                // slept since the deploy; then every month owed
                if let Some(rows) = b.row.as_ref().filter(|r| r.is_array()) {
                    let month = b.month.as_deref().and_then(Month::parse).ok_or_else(|| CellError::invalid("legacy-uses names its month, YYYY-MM"))?;
                    let key = format!("{USES_OWED}{}", month.0);
                    self.exec("INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value", vec![key.into(), rows.to_string().into()])?;
                }
                self.uses_due_ms.set(0);
                let owed = self.rows("SELECT key, value FROM meta WHERE key LIKE 'uses_owed:%' ORDER BY key", vec![])?;
                let mut months = serde_json::Map::new();
                for r in owed {
                    let month = r["key"].as_str().and_then(|k| k.strip_prefix(USES_OWED)).and_then(|m| m.parse().ok()).map(Month);
                    let rows = r["value"].as_str().and_then(|v| crate::json_text::<Value>(v).ok());
                    if let (Some(month), Some(rows)) = (month, rows) {
                        months.insert(month.label(), rows);
                    }
                }
                Ok(json!({ "computer": id, "owed": months }))
            }
            op => Err(CellError::invalid(format!("no computer lever {op:?}: kill, saves, fail-saves, hang-backups, alive-check, slow-tell, stall-failing-start, stall-takeover, fail-starts, fail-takeover-destroys, fail-restore, damage-restores, damage-stored, alarm-in, clock, always-on, disk, legacy-grants, legacy-own-key, legacy-sign-in or legacy-uses"))),
        }
    }
}

/// FIN-1048's measurement: what the platform's exec sees (the `fin1048` lever).
const FIN1048_DIAG: &str = r#"
echo "== who: uid $(id -u), pid 1 $(cat /proc/1/comm), os $(. /etc/os-release 2>/dev/null; echo $PRETTY_NAME), /opt: $(ls /opt 2>&1 | tr '\n' ' ')"
echo "== mounts (point, type, source)"; awk '{ for (i = 7; $i != "-"; i++); print $5, $(i+1), $(i+2) }' /proc/self/mountinfo | head -40
echo "== /data"; ls /data 2>&1 | head -12; df -h / /data 2>&1
echo "== /run"; ls /run 2>&1 | tr '\n' ' '; echo
echo "== /data's daemon"; /usr/local/bin/fpac status 2>&1 | head -c 1500; echo
echo "== the root's daemon"; /run/fin1048/fpac status --state /run/fpac-root 2>&1 | head -c 1500; echo
echo "== daemons"; for d in /proc/[0-9]*; do [ "$(cat $d/comm 2>/dev/null)" = fpac ] || continue; echo "pid ${d#/proc/} ppid $(awk '/^PPid/{print $2}' $d/status): $(tr '\0' ' ' < $d/cmdline | cut -c1-160)"; grep -E '^(VmPeak|VmLck|VmHWM|VmRSS|RssAnon|RssFile)' $d/status | tr -s ' \t' ' ' | tr '\n' ';'; echo; done
echo "== loader"; tail -n 40 /run/fin1048/boot.log 2>&1
echo "== the root daemon's log"; tail -c 2500 /run/fin1048/fpac-root.log 2>&1
"#;
