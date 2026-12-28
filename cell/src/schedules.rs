//! Scheduled records (docs/api.md, "Scheduled records"): a fragment's data
//! schedules, which its editors add at run time, each appending one record
//! to one of its own channels, as the fragment itself, at each minute its
//! cron names. Records already drive everything: an app's channel triggers
//! run its jobs from one, its pages show it live, and a computer following
//! the channel wakes for it. An agent's routine is one on its own agent
//! fragment's `tasks` (`{kind: "routine", text, chat}`: docs/chat-records.md),
//! which its agent adds as the fragment's editor (Paul, 2026-10-20: "for
//! basic crons the agent shouldn't need to build a new fragment, it would
//! just add schedule to itself"); nothing here knows that.
//!
//! They are kept in `record_schedules`, beside `schedules`, which holds the
//! installed code's cron triggers and is made again at every install
//! (jobs.rs `sync_schedules`): these are the fragment's own data, written by
//! people and kept across installs. The alarm fires both in one pass
//! (`fire_cron`, whose second half is `fire_records` here), each moving on
//! by the one rule (`Cron::next_fire`). A fire appends under a key of its
//! schedule and the minute it was due (`fragment_core::schedule::fire_key`),
//! so a pass that fires it again appends nothing twice; one the alarm came
//! to late is one fire, the minutes it missed skipped; past the owner's
//! overdraft none fires, each moving on, and one event says so. Viewers
//! list them, each only where they may read its channel (a schedule holds
//! the record it appends: `schedule::shown`); editors (an agent for its
//! owner among them, at most an editor) add, pause, resume and remove them.
//!
//! The pure rules (the bounds, the channel's admission, the key, the words)
//! are `fragment_core::schedule`.

use fragment_core::cron::Cron;
use fragment_core::{npub, permit, schedule};
use fragment_proto::ledger::Why;
use fragment_proto::{
    limits, AddSchedule, ErrorCode, FireSchedule, OpCall, OpKind, Role, Schedule, ScheduleAdded, ScheduleFired, ScheduleList, ScheduleRemoved, ScheduleUpdated, ScheduleWhen, SetSchedule,
    BUILTIN_CHANNELS,
};
use serde::Deserialize;
use serde_json::{json, Value};
use worker::*;

use crate::error::{CellError, CellResult};
use crate::fragment::{decide, json_response, Caller, FragmentCell, MetaKey};
use crate::js;

/// A `record_schedules` row, as the cell wrote it.
#[derive(Deserialize)]
struct Row {
    id: i64,
    cron: String,
    channel: String,
    /// The record's body, as canonical JSON.
    body: String,
    created_by: String,
    created_at: i64,
    /// None while paused.
    next_at: Option<i64>,
    last_at: Option<i64>,
    /// Whose ask it is: whoever its maker acted for, else its maker
    /// (FIN-720). `None` on one made before (Fragment step 15): its maker's
    /// (`Row::asker`).
    asker: Option<String>,
    /// Optional canonical JSON of `ScheduleWhen` pre-fire guard (Fragment step 20).
    when_spec: Option<String>,
    /// Target fragment's `npub` when `when_spec` names another fragment (Fragment step 20).
    when_life: Option<String>,
}

const COLUMNS: &str = "id, cron, channel, body, created_by, created_at, next_at, last_at, asker, when_spec, when_life";

impl Row {
    /// Whose ask it is, always: its asker, or, on one made before askers,
    /// its maker (`created_by`), whom it fires as, checked as if they asked
    /// now (FIN-720).
    fn asker(&self) -> &str {
        self.asker.as_deref().unwrap_or(&self.created_by)
    }

    /// Only the cell writes `record_schedules`, from a checked cron.
    fn cron(&self) -> Cron {
        Cron::parse(&self.cron).unwrap_or_else(|e| panic!("record_schedules.cron is a checked schedule: {e}: {:?}", self.cron))
    }

    /// Only the cell writes `record_schedules`, from a JSON value.
    fn record(&self) -> Value {
        crate::json_text(&self.body).unwrap_or_else(|e| panic!("record_schedules.body is the JSON the cell wrote: {e}"))
    }

    /// Optional pre-fire guard, decoded from the canonical JSON the cell wrote.
    fn when(&self) -> Option<ScheduleWhen> {
        self.when_spec.as_deref().map(|s| {
            crate::json_text(s).unwrap_or_else(|e| panic!("record_schedules.when_spec is the JSON the cell wrote: {e}"))
        })
    }

    fn view(self) -> Schedule {
        let when = self.when();
        Schedule {
            said: schedule::said(&self.cron),
            record: self.record(),
            when,
            id: self.id,
            cron: self.cron,
            channel: self.channel,
            created_by: npub::display(&self.created_by),
            created_at: self.created_at,
            paused: self.next_at.is_none(),
            next_at: self.next_at,
            last_at: self.last_at,
        }
    }
}

enum WhenOutcome {
    Fire,
    Skip(String),
    Refused(String),
}

fn schedule_id(id: &str) -> CellResult<i64> {
    id.parse::<i64>().ok().filter(|n| *n > 0).ok_or_else(|| CellError::invalid(format!("a schedule's id is a number (`fragment schedule list`), not {id:?}")))
}

impl FragmentCell {
    fn schedule_rows(&self) -> CellResult<Vec<Row>> {
        let rows: Vec<Row> = self.typed(&format!("SELECT {COLUMNS} FROM record_schedules ORDER BY id LIMIT ?"), vec![SqlStorageValue::Integer(limits::RECORD_SCHEDULES_MAX as i64 + 1)])?;
        assert!(rows.len() <= limits::RECORD_SCHEDULES_MAX, "a fragment keeps at most {} scheduled records", limits::RECORD_SCHEDULES_MAX);
        Ok(rows)
    }

    fn schedule_row(&self, id: i64) -> CellResult<Row> {
        let rows: Vec<Row> = self.typed(&format!("SELECT {COLUMNS} FROM record_schedules WHERE id = ?"), vec![SqlStorageValue::Integer(id)])?;
        rows.into_iter().next().ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("no schedule #{id}")))
    }

    /// The schedule the same as `c` (and bound target life `when_life`) asked
    /// by `asker`, or one kept before askers made by `maker` (none: ""), if
    /// one is kept (`schedule::SAME_SCHEDULE`).
    fn same_schedule(&self, c: &schedule::Checked, when_life: Option<&str>, asker: &str, maker: &str) -> CellResult<Option<Row>> {
        let when = c.when_json.as_deref().unwrap_or("");
        let life = when_life.unwrap_or("");
        let rows: Vec<Row> = self.typed(
            &format!("SELECT {COLUMNS} FROM record_schedules WHERE {} ORDER BY id LIMIT 1", schedule::SAME_SCHEDULE),
            vec![c.expr.as_str().into(), c.channel.as_str().into(), c.body.as_str().into(), when.into(), life.into(), asker.into(), maker.into()],
        )?;
        Ok(rows.into_iter().next())
    }

    /// Resolves the live `Signed` principal under which a schedule's `when`
    /// guard evaluates on its target fragment. On an agent fragment whose
    /// owner is `asker`, evaluates as that agent acting for `asker` (matching
    /// the agent's real execution standing, including live holds and
    /// owner/agent membership); otherwise evaluates directly as `asker`.
    async fn guard_signed(&self, asker: &str) -> CellResult<crate::routed::Signed> {
        if let Some(agent_id) = self.meta(MetaKey::AgentIdentity)? {
            if let Ok(agent) = crate::ask_registry(&self.env, &crate::registry::calls::Lookup { who: agent_id }).await {
                if agent.kind == fragment_proto::IdentityKind::Agent
                    && agent.owner.as_deref().is_some_and(|o| permit::owner_is(asker, o))
                {
                    let mut signed = crate::routed::Signed::new(agent, None);
                    signed.acting_for = Some(asker.to_string());
                    return Ok(signed);
                }
            }
        }
        let identity = crate::ask_registry(&self.env, &crate::registry::calls::Lookup { who: asker.to_string() }).await?;
        Ok(crate::routed::Signed::new(identity, None))
    }

    /// Evaluates a schedule's optional pre-fire `when` guard live via read-only
    /// query (`reads: true`). Always enforces live membership, agent hold, and
    /// target life binding (`EXPECTED_LIFE_HEADER`); when `force` is true, a
    /// `200` answer bypasses `when.field` truthiness while access failures
    /// still refuse.
    async fn evaluate_when(&self, when: &ScheduleWhen, when_life: Option<&str>, asker: &str, force: bool, call_id: &str) -> WhenOutcome {
        let self_name = match self.name() {
            Ok(n) => n,
            Err(e) => return WhenOutcome::Refused(e.public_message()),
        };
        let signed = match self.guard_signed(asker).await {
            Ok(s) => s,
            Err(e) => return WhenOutcome::Refused(format!("schedule asker unavailable: {}", e.public_message())),
        };
        let input = when.input.clone().unwrap_or_else(|| json!({}));
        let (status, text) = match when.fragment.as_deref().filter(|f| *f != self_name.as_str()) {
            Some(target) => {
                let Ok(url) = Url::parse(&format!("{}/api/f/{target}/reads/{}", self.cfg.platform(), when.op)) else {
                    return WhenOutcome::Refused(format!("invalid target fragment {target:?}"));
                };
                let routed = crate::routed::Routed { name: target.to_string(), url, signed: Some(signed), credential: None };
                let body = json!({ "id": call_id, "input": input }).to_string();
                let resp = match when_life {
                    Some(life) => routed.ask_with(&self.env, Method::Post, &format!("/api/reads/{}", when.op), Some(&body), None, &[(crate::jobs::EXPECTED_LIFE_HEADER, life)]).await,
                    None => routed.ask(&self.env, Method::Post, &format!("/api/reads/{}", when.op), Some(&body), None).await,
                };
                let mut resp = match resp {
                    Ok(r) => r,
                    Err(e) => return WhenOutcome::Refused(format!("{target}/{}: {}", when.op, e.public_message())),
                };
                let status = resp.status_code();
                let text = match resp.text().await {
                    Ok(t) => t,
                    Err(e) => return WhenOutcome::Refused(format!("{target}/{}: {e}", when.op)),
                };
                (status, text)
            }
            None => {
                let Ok(url) = Url::parse(&format!("{}/api/f/{self_name}/reads/{}", self.cfg.platform(), when.op)) else {
                    return WhenOutcome::Refused("invalid local guard url".into());
                };
                let signed = match self.as_whom(Some(signed)).await {
                    Ok(s) => s,
                    Err(e) => return WhenOutcome::Refused(e.public_message()),
                };
                let caller = Caller { signed, unresolved: None, url, site: false };
                let op_call = OpCall { id: call_id.to_string(), input };
                let mut resp = match self.api_op(&caller, &when.op, op_call, true, 0, false).await {
                    Ok(r) => r,
                    Err(e) => return WhenOutcome::Refused(format!("{}: {}", when.op, e.public_message())),
                };
                let status = resp.status_code();
                let text = match resp.text().await {
                    Ok(t) => t,
                    Err(e) => return WhenOutcome::Refused(format!("{}: {e}", when.op)),
                };
                (status, text)
            }
        };
        let answer: Value = crate::json_text(&text).unwrap_or(Value::Null);
        if !(200..300).contains(&status) {
            let msg = answer["message"].as_str().unwrap_or("guard query refused");
            let target = when.fragment.as_deref().unwrap_or(self_name.as_str());
            return WhenOutcome::Refused(format!("{target}/{}: {msg} ({status})", when.op));
        }
        if force || schedule::when_matches(&answer["result"], &when.field) {
            WhenOutcome::Fire
        } else {
            let target = when.fragment.as_deref().unwrap_or(self_name.as_str());
            WhenOutcome::Skip(format!("{target}/{} returned falsy {}", when.op, when.field))
        }
    }

    /// Its scheduled records, for its page (`__schedules`) and the API:
    /// viewers and up, each schedule only to a role that may read its
    /// channel (`schedule::shown`), since it carries the record each fire
    /// appends there.
    pub(crate) fn schedule_list(&self, caller: &Caller) -> CellResult<ScheduleList> {
        let role = self.require(caller, false, Role::Viewer)?;
        let shown = self.schedule_rows()?.into_iter().map(|row| Ok(self.schedule_shown(role, &row.channel)?.then(|| row.view()))).collect::<CellResult<Vec<_>>>()?;
        Ok(ScheduleList { schedules: shown.into_iter().flatten().collect() })
    }

    /// Whether `role` sees a schedule on `channel` (`schedule::shown`):
    /// its read role, as `channel_read_role` answers it now.
    fn schedule_shown(&self, role: Role, channel: &str) -> CellResult<bool> {
        let read = match self.channel_read_role(channel) {
            Ok(read) => Some(read),
            Err(gone) if gone.code == ErrorCode::NotFound => None,
            Err(e) => return Err(e),
        };
        Ok(schedule::shown(role, read))
    }

    /// `GET /api/f/<name>/schedules`
    pub(crate) fn schedules_api(&self, caller: &Caller) -> CellResult<Response> {
        json_response(&self.schedule_list(caller)?)
    }

    /// `POST /api/f/<name>/schedules` (editor, and a write: past the owner's
    /// overdraft it is refused): a schedule added, or the same one found
    /// (added again, it is that one). Its channel must take posts from
    /// whoever holds its post role, a role the caller holds. When a `when`
    /// guard is set, verifies that `asker` can currently read the target query
    /// and binds cross-fragment guards to the target's current life (`npub`).
    pub(crate) async fn add_schedule(&self, caller: &Caller, body: AddSchedule) -> CellResult<Response> {
        let role = self.require(caller, false, Role::Editor)?;
        let by = self.caller_id(caller)?.to_string();
        // whose ask it is: whom an agent acts for, else its maker
        let asker = caller.signed.as_ref().and_then(|s| s.acting_for.clone()).unwrap_or_else(|| by.clone());
        self.writable().await?;
        let checked = schedule::check(&body)?;
        let builtin = BUILTIN_CHANNELS.contains(&checked.channel.as_str());
        let decl = if builtin { None } else { self.declared_channel(&checked.channel)? };
        schedule::admit_channel(&checked.channel, decl.as_ref(), builtin, role)?;

        // Validate any `when` guard target and bind cross-fragment life (`npub`).
        let self_name = self.name()?;
        let life = self.life()?;
        let when_life = match &checked.when {
            None => None,
            Some(when) => {
                let signed = self.guard_signed(&asker).await?;
                match when.fragment.as_deref().filter(|f| *f != self_name.as_str()) {
                    Some(target) => {
                        let check = crate::fragment::calls::TargetCheck {
                            principal: asker.clone(),
                            op: when.op.clone(),
                            query_only: true,
                            identity: Some(signed.identity.clone()),
                            acting_for: signed.acting_for.clone(),
                        };
                        let target_life = crate::fragment::call(&self.env, target, &check).await?.ok_or_else(|| {
                            CellError::new(
                                ErrorCode::Forbidden,
                                format!("cannot guard schedule with {target}/{}: target fragment not found, operation is not a query, or you lack access", when.op),
                            )
                        })?;
                        // Re-check incarnation, channel, and membership after the await.
                        self.same_life(life, "while checking the schedule guard")?;
                        let role_now = self.require(caller, false, Role::Editor)?;
                        let decl_now = if builtin { None } else { self.declared_channel(&checked.channel)? };
                        schedule::admit_channel(&checked.channel, decl_now.as_ref(), builtin, role_now)?;
                        Some(target_life)
                    }
                    None => {
                        self.same_life(life, "while checking the schedule guard")?;
                        let facts = self.facts()?;
                        let url = Url::parse(&format!("{}/api/f/{self_name}/reads/{}", self.cfg.platform(), when.op))
                            .map_err(|e| CellError::invalid(e.to_string()))?;
                        let local_signed = self.as_whom(Some(signed)).await?;
                        let local_caller = Caller { signed: local_signed, unresolved: None, url, site: false };
                        let standing = self.standing(&local_caller, false)?;
                        let op_decl = self.declared(&when.op).map_err(|_| {
                            CellError::new(ErrorCode::Forbidden, format!("cannot guard schedule with {}: operation is not a declared query or you lack access", when.op))
                        })?;
                        if op_decl.kind != OpKind::Query || decide(facts.visibility, standing, permit::Action::Read(op_decl.role)).is_err() {
                            return Err(CellError::new(
                                ErrorCode::Forbidden,
                                format!("cannot guard schedule with {}: operation is not a declared query or you lack access", when.op),
                            ));
                        }
                        None
                    }
                }
            }
        };

        // one kept before askers is its maker's: found by its maker as
        // themselves or for their owner, never on someone else's ask
        let maker = if caller.signed.as_ref().is_some_and(|s| s.other_asker().is_some()) { "" } else { by.as_str() };
        if let Some(same) = self.same_schedule(&checked, when_life.as_deref(), &asker, maker)? {
            return json_response(&ScheduleAdded { schedule: same.view(), replayed: true });
        }
        let kept = self.count_of("SELECT COUNT(*) AS n FROM record_schedules", vec![])?;
        if kept >= limits::RECORD_SCHEDULES_MAX as u64 {
            return Err(CellError::invalid(format!("this fragment has {kept} scheduled records, the most it may: remove one first (`fragment schedule rm`)")));
        }
        let now = js::now_ms();
        let next = checked.cron.next_fire(now, now).ok_or_else(|| CellError::invalid("this schedule never fires again"))?;
        let when_spec_val = checked.when_json.as_deref().map_or(SqlStorageValue::Null, Into::into);
        let when_life_val = when_life.as_deref().map_or(SqlStorageValue::Null, Into::into);
        let rows: Vec<Row> = self.typed(
            &format!("INSERT INTO record_schedules (cron, channel, body, created_by, created_at, next_at, asker, when_spec, when_life) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING {COLUMNS}"),
            vec![
                checked.expr.as_str().into(),
                checked.channel.as_str().into(),
                checked.body.as_str().into(),
                by.as_str().into(),
                SqlStorageValue::Integer(now),
                SqlStorageValue::Integer(next),
                asker.as_str().into(),
                when_spec_val,
                when_life_val,
            ],
        )?;
        let row = rows.into_iter().next().ok_or_else(|| CellError::host("a schedule's insert returned no row"))?;
        let summary = format!("schedule #{} ({}) on {}, by {}", row.id, row.cron, row.channel, npub::display(&by));
        self.event("schedule.added", &summary, json!({ "schedule": row.id, "cron": row.cron, "channel": row.channel, "by": npub::display(&by) }));
        self.schedule().await?;
        json_response(&ScheduleAdded { schedule: row.view(), replayed: false })
    }

    /// `PUT /api/f/<name>/schedules/<id>` `{paused?, cron?, channel?, record?}`
    /// (editor): pause/resume and/or edit a schedule in place. Editing `cron`,
    /// `channel`, or `record` validates the full schedule (as `add_schedule`
    /// does) and records the editing caller's `asker` so no editor can fire a
    /// modified record under another member's identity.
    pub(crate) async fn set_schedule(&self, caller: &Caller, id: &str, body: SetSchedule) -> CellResult<Response> {
        let role = self.require(caller, false, Role::Editor)?;
        let by = self.caller_id(caller)?.to_string();
        let id = schedule_id(id)?;
        let editing_content = body.cron.is_some() || body.channel.is_some() || body.record.is_some();
        if !editing_content && body.paused.is_none() {
            return Err(CellError::invalid("name at least one field to change: paused, cron, channel, or record"));
        }
        if editing_content || body.paused == Some(false) {
            self.writable().await?;
        }
        let row = self.schedule_row(id)?;
        // its answer carries the record: one the caller may not read is
        // one they are not shown, as the list does not
        if !self.schedule_shown(role, &row.channel)? {
            return Err(CellError::new(ErrorCode::NotFound, format!("no schedule #{id}")));
        }
        if let Some(expected) = &body.if_record {
            if &row.record() != expected {
                return Err(CellError::new(ErrorCode::Conflict, format!("schedule #{id} changed meanwhile; read it again and retry")));
            }
        }
        let target_paused = body.paused.unwrap_or(row.next_at.is_none());
        if !editing_content && row.next_at.is_none() == target_paused {
            return json_response(&ScheduleUpdated { schedule: row.view() });
        }
        let now = js::now_ms();
        let row = if editing_content {
            let asker = caller.signed.as_ref().and_then(|s| s.acting_for.clone()).unwrap_or_else(|| by.clone());
            // an edit leaves its `when` guard as it is: its columns are not
            // written, and the guard is asked as whoever asks for it next
            let merged = AddSchedule {
                cron: body.cron.unwrap_or_else(|| row.cron.clone()),
                channel: body.channel.unwrap_or_else(|| row.channel.clone()),
                record: body.record.unwrap_or_else(|| row.record()),
                when: None,
            };
            let checked = schedule::check(&merged)?;
            let builtin = BUILTIN_CHANNELS.contains(&checked.channel.as_str());
            let decl = if builtin { None } else { self.declared_channel(&checked.channel)? };
            schedule::admit_channel(&checked.channel, decl.as_ref(), builtin, role)?;
            let cron_changed = checked.expr != row.cron;
            let next = match target_paused {
                true => None,
                false if row.next_at.is_none() || cron_changed => {
                    Some(checked.cron.next_fire(now, now).ok_or_else(|| CellError::invalid("this schedule never fires again"))?)
                }
                false => row.next_at,
            };
            let next_at = next.map_or(SqlStorageValue::Null, SqlStorageValue::Integer);
            let rows: Vec<Row> = self.typed(
                &format!("UPDATE record_schedules SET cron = ?, channel = ?, body = ?, next_at = ?, asker = ? WHERE id = ? RETURNING {COLUMNS}"),
                vec![
                    checked.expr.as_str().into(),
                    checked.channel.as_str().into(),
                    checked.body.as_str().into(),
                    next_at,
                    asker.as_str().into(),
                    SqlStorageValue::Integer(id),
                ],
            )?;
            let row = rows.into_iter().next().ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("no schedule #{id}")))?;
            assert_eq!(row.next_at.is_none(), target_paused, "schedule #{id}'s pause was written");
            let summary = format!("schedule #{id} ({}) on {}, edited by {}", row.cron, row.channel, npub::display(&by));
            self.event("schedule.edited", &summary, json!({ "schedule": id, "cron": row.cron, "channel": row.channel, "by": npub::display(&by) }));
            row
        } else {
            let next = match target_paused {
                true => None,
                false => Some(row.cron().next_fire(now, now).ok_or_else(|| CellError::invalid("this schedule never fires again"))?),
            };
            let next_at = next.map_or(SqlStorageValue::Null, SqlStorageValue::Integer);
            let rows: Vec<Row> = self.typed(&format!("UPDATE record_schedules SET next_at = ? WHERE id = ? RETURNING {COLUMNS}"), vec![next_at, SqlStorageValue::Integer(id)])?;
            let row = rows.into_iter().next().ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("no schedule #{id}")))?;
            assert_eq!(row.next_at.is_none(), target_paused, "schedule #{id}'s pause was written");
            let kind = if target_paused { "schedule.paused" } else { "schedule.resumed" };
            self.event(kind, &format!("schedule #{id} by {}", npub::display(&by)), json!({ "schedule": id, "by": npub::display(&by) }));
            row
        };
        self.schedule().await?;
        json_response(&ScheduleUpdated { schedule: row.view() })
    }

    /// `POST /api/f/<name>/schedules/<id>/fire` `{force?}` (editor, and only
    /// the schedule's asker): triggers a scheduled record immediately between
    /// cron ticks. Evaluates any `when` guard live as the schedule's asker;
    /// `force: true` bypasses `when.field` truthiness while still enforcing
    /// live membership and target access.
    pub(crate) async fn fire_schedule(&self, caller: &Caller, id: &str, body: FireSchedule) -> CellResult<Response> {
        let role = self.require(caller, false, Role::Editor)?;
        let by = self.caller_id(caller)?.to_string();
        let id = schedule_id(id)?;
        self.writable().await?;
        // A fire appends the record as its asker's, with their authority and
        // at their cost, so it fires early only on their word: in person or
        // through their own agent, as `add_schedule` names the asker. Another
        // editor could otherwise run someone's routine (and its guard) at will.
        let caller_asker = caller.signed.as_ref().and_then(|s| s.acting_for.as_deref()).unwrap_or(by.as_str());
        // their hold, asked before the reads that decide (`asker_hold`)
        let held = self.asker_hold(caller_asker).await?;
        let row = self.schedule_row(id)?;
        if !self.schedule_shown(role, &row.channel)? {
            return Err(CellError::new(ErrorCode::NotFound, format!("no schedule #{id}")));
        }
        if !permit::owner_is(caller_asker, row.asker()) {
            return Err(CellError::new(ErrorCode::Forbidden, format!("schedule #{id} fires early only for whoever asked for it")));
        }
        let builtin = BUILTIN_CHANNELS.contains(&row.channel.as_str());
        let decl = if builtin { None } else { self.declared_channel(&row.channel)? };
        let record = row.record();
        self.asker_role(row.asker(), held)?
            .ok_or(schedule::Refusal::AskerGone)
            .and_then(|r| schedule::admit_channel(&row.channel, decl.as_ref(), builtin, r))
            .and_then(|()| schedule::fires(&record))
            .map_err(|why| CellError::new(why.code(), why.to_string()))?;

        let life = self.life()?;
        let now = js::now_ms();
        let nonce = u64::from_le_bytes(js::random_bytes::<8>());
        if let Some(when) = row.when() {
            let call_id = format!("when:{}:manual:{now}:{nonce:08x}", row.id);
            let outcome = self.evaluate_when(&when, row.when_life.as_deref(), row.asker(), body.force, &call_id).await;
            if let WhenOutcome::Refused(reason) = outcome {
                return Err(CellError::new(ErrorCode::Forbidden, reason));
            }
            // the guard awaited: their hold again, before the reads below
            let held = self.asker_hold(caller_asker).await?;
            // Re-verify incarnation, triggering caller's permission, and fresh
            // schedule visibility after the await (for both Fire and Skip).
            self.same_life(life, "while evaluating the schedule guard")?;
            let role_now = self.require(caller, false, Role::Editor)?;
            let fresh = self.schedule_row(id)?;
            if !self.schedule_shown(role_now, &fresh.channel)? {
                return Err(CellError::new(ErrorCode::NotFound, format!("no schedule #{id}")));
            }
            if !permit::owner_is(caller_asker, fresh.asker()) {
                return Err(CellError::new(ErrorCode::Forbidden, format!("schedule #{id} fires early only for whoever asked for it")));
            }
            if let WhenOutcome::Skip(reason) = outcome {
                return json_response(&ScheduleFired { fired: false, skipped: true, reason: Some(reason), record: None, schedule: fresh.view() });
            }
            let decl_now = if builtin { None } else { self.declared_channel(&fresh.channel)? };
            self.asker_role(fresh.asker(), held)?
                .ok_or(schedule::Refusal::AskerGone)
                .and_then(|r| schedule::admit_channel(&fresh.channel, decl_now.as_ref(), builtin, r))
                .and_then(|()| schedule::fires(&fresh.record()))
                .map_err(|why| CellError::new(why.code(), why.to_string()))?;
        }

        let fire_key = schedule::manual_fire_key(row.id, now, nonce);
        let (appended, _) = self.append_own(&row.channel, &record, &fire_key, Some(row.asker())).await?;
        let updated: Vec<Row> = self.typed(
            &format!("UPDATE record_schedules SET last_at = MAX(COALESCE(last_at, 0), ?) WHERE id = ? RETURNING {COLUMNS}"),
            vec![SqlStorageValue::Integer(now), SqlStorageValue::Integer(id)],
        )?;
        let schedule_out = updated.into_iter().next().unwrap_or(row).view();
        self.event(
            "schedule.fired",
            &format!("schedule #{id} triggered manually by {}", npub::display(&by)),
            json!({ "schedule": id, "by": npub::display(&by), "force": body.force }),
        );
        json_response(&ScheduleFired { fired: true, skipped: false, reason: None, record: Some(appended), schedule: schedule_out })
    }

    /// `DELETE /api/f/<name>/schedules/<id>` (editor): it fires no more.
    pub(crate) fn remove_schedule(&self, caller: &Caller, id: &str) -> CellResult<Response> {
        self.require(caller, false, Role::Editor)?;
        let by = self.caller_id(caller)?.to_string();
        let id = schedule_id(id)?;
        let gone = self.rows("DELETE FROM record_schedules WHERE id = ? RETURNING id", vec![SqlStorageValue::Integer(id)])?;
        if gone.is_empty() {
            return Err(CellError::new(ErrorCode::NotFound, format!("no schedule #{id}")));
        }
        self.event("schedule.removed", &format!("schedule #{id} by {}", npub::display(&by)), json!({ "schedule": id, "by": npub::display(&by) }));
        json_response(&ScheduleRemoved { ok: true, removed: id })
    }

    /// `fire_cron`'s second half (jobs.rs): the scheduled records due at
    /// `now` append their records, each once for the minute it was due, and
    /// move on to their next minute after now. Past the owner's overdraft
    /// (`read_only`, read once for the pass) none appends: each moves on,
    /// and one event says why. One whose channel no longer takes the
    /// fragment's records (redeclared since), whose asker may no longer
    /// post there (checked as if they asked now: FIN-720), whose record
    /// relays someone (`schedule::fires`), or whose optional `when` guard
    /// does not match or refuses, moves on without appending. What fires
    /// is written for its asker, whose ask the record names.
    pub(crate) async fn fire_records(&self, read_only: Option<Why>, now: i64) -> CellResult<()> {
        // bounded: a fragment's scheduled records
        let due: Vec<Row> = self.typed(
            &format!("SELECT {COLUMNS} FROM record_schedules WHERE next_at <= ? ORDER BY next_at, id LIMIT ?"),
            vec![SqlStorageValue::Integer(now), SqlStorageValue::Integer(limits::RECORD_SCHEDULES_MAX as i64)],
        )?;
        if due.is_empty() {
            return Ok(());
        }
        if let Some(why) = read_only {
            for r in &due {
                self.record_moves_on(r, now, false)?;
            }
            let ids: Vec<i64> = due.iter().map(|r| r.id).collect();
            let said = crate::meter::read_only_refusal(why).message;
            self.event("schedules.blocked", &format!("{} scheduled record(s) did not fire: {said}", due.len()), json!({ "schedules": ids }));
            return Ok(());
        }
        let life = self.life()?;
        for snapshot in &due {
            let at = snapshot.next_at.expect("a due schedule names its minute");
            // its asker's hold, asked before the read that decides (`asker_hold`)
            let held = self.asker_hold(snapshot.asker()).await;
            // Re-read immediately before admission/append so an edit, pause, or
            // removal that landed while an earlier row awaited `append_own` is
            // never overwritten with stale instructions or channel.
            let fresh: Vec<Row> = self.typed(
                &format!("SELECT {COLUMNS} FROM record_schedules WHERE id = ? AND next_at = ?"),
                vec![SqlStorageValue::Integer(snapshot.id), SqlStorageValue::Integer(at)],
            )?;
            // one another asker edited meanwhile, its minute kept, is not the
            // one whose hold was asked: the next pass fires it, asking theirs
            let Some(r) = fresh.into_iter().next().filter(|r| r.asker() == snapshot.asker()) else {
                continue;
            };
            let builtin = BUILTIN_CHANNELS.contains(&r.channel.as_str());
            let decl = if builtin { None } else { self.declared_channel(&r.channel)? };
            let record = r.record();
            // as its asker may now: whether the channel takes the
            // fragment's records at all, from their role (none, they are
            // gone, and it fires no more); and its record relays no one
            // (one kept by a release before `check` refused it)
            // a skipped fire moves on without claiming it fired (`lastAt` keeps the last real one)
            // (a hold the registry could not say: it fires no more this minute)
            let admitted = match held {
                Ok(held) => self
                    .asker_role(r.asker(), held)?
                    .ok_or(schedule::Refusal::AskerGone)
                    .and_then(|role| schedule::admit_channel(&r.channel, decl.as_ref(), builtin, role))
                    .and_then(|()| schedule::fires(&record))
                    .map_err(|why| why.to_string()),
                Err(e) => Err(format!("its asker's hold is unknown: {}", e.public_message())),
            };
            let fired = match admitted {
                Ok(()) => {
                    let proceed = match r.when() {
                        None => true,
                        Some(when) => {
                            let call_id = format!("when:{}:{at}", r.id);
                            match self.evaluate_when(&when, r.when_life.as_deref(), r.asker(), false, &call_id).await {
                                WhenOutcome::Fire => {
                                    // its asker's hold again, before the reads below
                                    let held = self.asker_hold(r.asker()).await;
                                    // Re-verify incarnation, schedule row, and asker role after awaiting `when`.
                                    if self.same_life(life, "while evaluating schedule guard").is_err() {
                                        return Ok(());
                                    }
                                    let still_due = !self
                                        .rows(
                                            "SELECT 1 FROM record_schedules WHERE id = ? AND next_at = ?",
                                            vec![SqlStorageValue::Integer(r.id), SqlStorageValue::Integer(at)],
                                        )?
                                        .is_empty();
                                    let decl_now = if builtin { None } else { self.declared_channel(&r.channel)? };
                                    let still_admitted = match held {
                                        Ok(held) => self
                                            .asker_role(r.asker(), held)?
                                            .ok_or(schedule::Refusal::AskerGone)
                                            .and_then(|role| schedule::admit_channel(&r.channel, decl_now.as_ref(), builtin, role))
                                            .is_ok(),
                                        Err(_) => false,
                                    };
                                    still_due && still_admitted
                                }
                                WhenOutcome::Skip(reason) => {
                                    if self.same_life(life, "while evaluating schedule guard").is_err() {
                                        return Ok(());
                                    }
                                    self.event("schedule.skipped", &format!("schedule #{}: {reason}", r.id), json!({ "schedule": r.id }));
                                    false
                                }
                                WhenOutcome::Refused(reason) => {
                                    if self.same_life(life, "while evaluating schedule guard").is_err() {
                                        return Ok(());
                                    }
                                    self.event("schedule.unfired", &format!("schedule #{}: {reason}", r.id), json!({ "schedule": r.id }));
                                    false
                                }
                            }
                        }
                    };
                    if proceed {
                        self.append_own(&r.channel, &record, &schedule::fire_key(r.id, at), Some(r.asker())).await?;
                        true
                    } else {
                        false
                    }
                }
                Err(why) => {
                    self.event("schedule.unfired", &format!("schedule #{}: {why}", r.id), json!({ "schedule": r.id }));
                    false
                }
            };
            self.record_moves_on(&r, now, fired)?;
        }
        Ok(())
    }

    /// The role `asker` posts with here now, as itself, as `permit::decide`
    /// gives it (`held`: its hold, where one applies), as if it asked now
    /// (FIN-720): `None`, no member, and it fires no more for them, as a
    /// subscription delivers to members alone (`subscription::delivers`).
    fn asker_role(&self, asker: &str, held: Option<Role>) -> CellResult<Option<Role>> {
        let Some(standing) = self.as_itself(asker)? else { return Ok(None) };
        Ok(decide(self.visibility()?, permit::Standing { held, ..standing }, permit::Action::Act(Role::Public)).ok())
    }

    /// `asker`'s hold, where one applies (permit rule 4): an agent's beside
    /// its person here, the registry's; anyone else holds none. Asking lets
    /// other requests run, so the read that decides comes after it.
    async fn asker_hold(&self, asker: &str) -> CellResult<Option<Role>> {
        match self.as_itself(asker)? {
            Some(standing) if standing.beside_person => self.registry_hold(asker).await,
            _ => Ok(None),
        }
    }

    /// A due schedule's next minute after now (`Cron::next_fire`); one that
    /// never fires again goes, saying so. Paused, resumed or removed
    /// meanwhile (its minute changed), it is left as that made it. A skipped
    /// tick leaves `last_at` untouched so a concurrent manual fire's timestamp
    /// is never erased, and a fired tick advances `last_at` monotonically.
    fn record_moves_on(&self, r: &Row, now: i64, fired: bool) -> CellResult<()> {
        let at = r.next_at.expect("a due schedule names its minute");
        match r.cron().next_fire(at, now) {
            Some(next) if fired => self.exec(
                "UPDATE record_schedules SET next_at = ?, last_at = MAX(COALESCE(last_at, 0), ?) WHERE id = ? AND next_at = ?",
                vec![SqlStorageValue::Integer(next), SqlStorageValue::Integer(now), SqlStorageValue::Integer(r.id), SqlStorageValue::Integer(at)],
            ),
            Some(next) => self.exec(
                "UPDATE record_schedules SET next_at = ? WHERE id = ? AND next_at = ?",
                vec![SqlStorageValue::Integer(next), SqlStorageValue::Integer(r.id), SqlStorageValue::Integer(at)],
            ),
            None => {
                self.exec("DELETE FROM record_schedules WHERE id = ? AND next_at = ?", vec![SqlStorageValue::Integer(r.id), SqlStorageValue::Integer(at)])?;
                self.event("schedule.ended", &format!("schedule #{} ({}) never fires again", r.id, r.cron), json!({ "schedule": r.id }));
                Ok(())
            }
        }
    }

    /// Test fleets (`cron-now`): every scheduled record not paused is due now.
    pub(crate) fn records_due_now(&self) -> CellResult<usize> {
        Ok(self.rows("UPDATE record_schedules SET next_at = ? WHERE next_at IS NOT NULL RETURNING id", vec![SqlStorageValue::Integer(js::now_ms())])?.len())
    }
}
