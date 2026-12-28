//! One old agent's move, as a pure state machine (docs/migrations.md,
//! "The state machine"): the `Migrations` object (cell/src/migrations.rs)
//! holds a `Move` per old agent and asks this for every change, with the
//! clock passed in. Each input answers the move after it and what to do
//! besides (`Effect`), or `None` when it changes nothing (a replay), or a
//! refusal that changes nothing either.
//!
//! The mailbox is the moves whose `command` is set: one command per old
//! agent at most, replaced as its move goes on, so a report on any other
//! is stale. Every deadline is a function of the move alone (`deadline`),
//! so a restarted object, or one whose alarm slept, reads the same. A
//! move is stored as plain columns (`COLUMNS`, `Move::read`,
//! `Move::values`): no reader of its own in the cell's Wasm.
//! Removable with the move (docs/technical-debt-ledger.md).

use fragment_proto::migrations::{
    command_id, stage_id, stage_prefix, Command, CommandKind, Handoff, HeldReason, Mark, MoveState, Phase, Report, SecretKind, StageDone, ATTEMPTS_MAX, HANDOFF_VALUE_MAX_BYTES, TEXT_MAX_BYTES, WHY_MAX_BYTES,
};
use fragment_proto::vault::{Place, PutSecret};
use fragment_proto::notice::{Notice, NoticeAction, NoticeLevel};
use serde_json::Value;

const MINUTE_MS: i64 = 60 * 1000;
const HOUR_MS: i64 = 60 * MINUTE_MS;
const DAY_MS: i64 = 24 * HOUR_MS;

/// "Not now" asks again after this.
pub const LATER_MS: i64 = DAY_MS;
/// After Yes, the mover says it stopped the old agent within this, or the
/// move is held (the mover is down).
pub const STOP_MS: i64 = HOUR_MS;
/// Staging says how it goes at least this often...
pub const STALL_MS: i64 = 30 * MINUTE_MS;
/// ...and is done within this (the largest old agent, 100 GB at 100 MB/s,
/// takes about 17 minutes).
pub const STAGE_MS: i64 = 12 * HOUR_MS;
/// The new agent opens its stage within this of its routine (a routine
/// read more than an hour late is skipped: docs/chat-records.md).
pub const OPEN_MS: i64 = 2 * HOUR_MS;
/// Routines appended for one stage before the move is held unopened.
pub const ROUTINES_MAX: u32 = 2;
/// The new agent says it is done within this of its stage being written.
pub const DONE_MS: i64 = DAY_MS;
/// An opened import whose stage its agent has not read for this gets its
/// routine again (FIN-868: its agent may have replied before its copy
/// ended, or its copy stopped, and nothing else would bring it back). A
/// copy reads the stage as it goes, by ranges of a file at most (seconds
/// to minutes each), so this is quiet, not a long file; a routine read
/// while a step of the last still runs goes on from `progress.md`, and
/// every step is safe to run twice (`import-agent-home`). At most
/// `DONE_MS / QUIET_MS` an import.
pub const QUIET_MS: i64 = HOUR_MS;
/// A stage's reads mark its move at most this often (a write each), and
/// each mark holds its agent's computer awake as a record does (the cell's
/// egress: docs/migrations.md, "Kept awake while it imports").
pub const HEARD_EVERY_MS: i64 = MINUTE_MS;
/// `Move::quiet_at` over a `moves` row, for the moves `QUIET_WHERE` takes,
/// its one `?` `QUIET_MS`: the cell's supervisor finds quiet imports by
/// it, and its alarm wakes at the soonest. Not stored: `deadline_ms` keeps
/// the meaning the release before gave it, so a rollback reads every row
/// as it did, and only loses the asking again.
pub const QUIET_AT_SQL: &str = "MAX(COALESCE(progress_ms, routine_ms, since_ms), COALESCE(routine_ms, progress_ms, since_ms)) + ?";
/// The moves `QUIET_AT_SQL` is for: opened imports.
pub const QUIET_WHERE: &str = "state = 'importing' AND opened = 1";
/// The mover says it retired the old agent within this.
pub const RETIRE_MS: i64 = DAY_MS;
/// A phase 1 stage is kept this long after it is written, done or not
/// (the old host's encrypted backup remains).
pub const KEEP_MS: i64 = 14 * DAY_MS;
/// A phase 2 stage is kept this long after the cutoff, for a late Yes.
pub const ARCHIVE_KEEP_MS: i64 = 90 * DAY_MS;
/// Phase 2 moves in flight at once: the rest wait their turn.
pub const ARCHIVING_MAX: usize = 8;
/// The routine that starts a stage's import, on its new agent's own
/// `tasks`, naming the chat its person's Yes named (FIN-702), so it runs
/// there and `/move` opens it; naming none, it runs in its owner's home
/// (docs/migrations.md; docs/chat-records.md, "A routine"). Its person's
/// answers join it with the page that asks them (F6). The computer's bridge reads its stage
/// back from these words, to set its SimpleX identity aside before the
/// import ends the stage (images/bridge/src/simplex/stage.rs, `of_routine`):
/// a change of words is a change there too.
pub fn routine_text(stage: &str) -> String {
    format!("Bring yourself over from finite.computer: use the import-agent-home skill, layout finite-computer, stage {stage}.")
}

/// The routine that starts a stage's import on staff's retry of a finished
/// upgrade (`Move::awaits_retire`): begins with `routine_text`'s sentence
/// (so the bridge's `of_routine` reads its stage), then tells the agent
/// explicitly to re-read `import-agent-home` and follow its finished-upgrade
/// repair path (`fragment session import`) instead of improvising from
/// earlier chat context with `fragment home files` (FIN-1136).
pub fn repair_routine_text(stage: &str) -> String {
    format!(
        "{} This is a retry of a finished upgrade: load and read the current import-agent-home skill before running any commands (do not rely on earlier messages in this chat), follow step 0 (\"You may be someone already\") and \"Asked again after your upgrade finished\", and run fragment session import on this stage first — do not run fragment home files instead.",
        routine_text(stage),
    )
}

/// What the mailbox holds for a move. A stage's phase and id are the
/// move's own (`Move::stage`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    StopAndStage,
    Retire(Mark),
    Restart,
}

impl Act {
    pub fn kind(self) -> CommandKind {
        match self {
            Act::StopAndStage => CommandKind::StopAndStage,
            Act::Retire(_) => CommandKind::Retire,
            Act::Restart => CommandKind::Restart,
        }
    }

    /// As its column holds it, and its command's id names it (its step:
    /// a retirement's with its mark, so phase 2's two are two commands).
    fn stored(self) -> &'static str {
        match self {
            Act::StopAndStage => "stop_and_stage",
            Act::Retire(Mark::Migrated) => "retire_migrated",
            Act::Retire(Mark::Archived) => "retire_archived",
            Act::Restart => "restart",
        }
    }

    fn parse(s: &str) -> Option<Act> {
        [Act::StopAndStage, Act::Retire(Mark::Migrated), Act::Retire(Mark::Archived), Act::Restart].into_iter().find(|a| a.stored() == s)
    }
}

/// One old agent's move, as the object stores it (`COLUMNS`: a column
/// added later reads from an older row as its default).
#[derive(Debug, Clone, PartialEq)]
pub struct Move {
    pub old: String,
    pub workos_id: String,
    pub state: MoveState,
    /// A held move's reason.
    pub reason: Option<HeldReason>,
    /// The state a held move was held from: what a retry goes back to.
    pub held_from: Option<MoveState>,
    pub phase: Phase,
    /// 0 until the first Yes (or cutoff); each stage is one attempt.
    pub attempt: u32,
    /// The new agent (its identity) after Yes.
    pub agent: Option<String>,
    /// The mailbox's command for it, if any, and the last `seq` taken on it.
    pub command: Option<Act>,
    pub seq: u64,
    /// When it entered its state.
    pub since_ms: i64,
    /// Staging: the mover's last word (stopped or progress). Archiving's
    /// retirement: when its stage was written. Importing: when its agent
    /// last read its stage (`heard`), within `HEARD_EVERY_MS`.
    pub progress_ms: Option<i64>,
    /// When its attempt's stage was written, until it is swept.
    pub staged_ms: Option<i64>,
    /// Importing: when its routine was last appended, how many were, and
    /// whether the agent opened its stage.
    pub routine_ms: Option<i64>,
    pub routines: u32,
    pub opened: bool,
    /// Its imports so far, one more at each (`importing`), never reset:
    /// its routines' keys name it, so a retry's never repeat an earlier
    /// import's (`routine_key`).
    pub generation: u32,
    /// Phase 2: when its stage expires (the cutoff, plus `ARCHIVE_KEEP_MS`).
    pub expires_ms: Option<i64>,
    /// Withdrawn by staff: a roster that lists it again leaves it so.
    pub by_staff: bool,
    /// Why staff withdrew it, while they keep it out (`withdraw`).
    pub why: Option<String>,
    /// Missing from the last roster (or listed by none yet): staff's
    /// withdrawal taken back leaves it withdrawn, the roster's (`include`).
    pub dropped: bool,
    /// Whether its files reached its Yes's agent: set as an import begins
    /// (`importing`), kept through a retry's new stage, gone with the Yes
    /// (`restart_old`). A roster naming someone else leaves it then
    /// (`Move::imported`).
    pub arrived: bool,
}

/// A move's columns in the object's `moves` table, in order: the last,
/// its deadline, derived from the rest (`Move::deadline`), for the alarm
/// to find it by.
pub const COLUMNS: [&str; 23] = [
    "old", "workos_id", "state", "reason", "held_from", "phase", "attempt", "agent", "command", "seq", "since_ms", "progress_ms", "staged_ms", "routine_ms", "routines", "opened", "expires_ms", "by_staff", "generation", "why", "dropped", "arrived", "deadline_ms",
];

/// A column's value, as SQLite takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Col {
    Null,
    Int(i64),
    Text(String),
}

impl Move {
    /// Its columns' values, `COLUMNS`' order.
    pub fn values(&self) -> Vec<Col> {
        let text = |s: &str| Col::Text(s.to_string());
        let opt_text = |s: Option<&str>| s.map_or(Col::Null, text);
        let opt_int = |n: Option<i64>| n.map_or(Col::Null, Col::Int);
        vec![
            text(&self.old),
            text(&self.workos_id),
            text(self.state.as_str()),
            opt_text(self.reason.map(HeldReason::as_str)),
            opt_text(self.held_from.map(MoveState::as_str)),
            text(self.phase.as_str()),
            Col::Int(i64::from(self.attempt)),
            opt_text(self.agent.as_deref()),
            opt_text(self.command.map(Act::stored)),
            Col::Int(self.seq as i64),
            Col::Int(self.since_ms),
            opt_int(self.progress_ms),
            opt_int(self.staged_ms),
            opt_int(self.routine_ms),
            Col::Int(i64::from(self.routines)),
            Col::Int(i64::from(self.opened)),
            opt_int(self.expires_ms),
            Col::Int(i64::from(self.by_staff)),
            Col::Int(i64::from(self.generation)),
            opt_text(self.why.as_deref()),
            Col::Int(i64::from(self.dropped)),
            Col::Int(i64::from(self.arrived)),
            opt_int(self.deadline()),
        ]
    }

    /// A move from its row, each column by name as SQLite answered it; a
    /// column missing reads as its default.
    pub fn read(row: &Value) -> Result<Move, String> {
        let text = |c: &str| row.get(c).and_then(Value::as_str);
        let int = |c: &str| row.get(c).and_then(Value::as_i64);
        let need = |c: &str| text(c).ok_or_else(|| format!("a move's {c} is missing"));
        let bad = |c: &str| format!("a move's {c} is no value it takes");
        Ok(Move {
            old: need("old")?.into(),
            workos_id: need("workos_id")?.into(),
            state: MoveState::parse(need("state")?).ok_or_else(|| bad("state"))?,
            reason: text("reason").and_then(HeldReason::parse),
            held_from: text("held_from").and_then(MoveState::parse),
            phase: match need("phase")? {
                "p1" => Phase::P1,
                "p2" => Phase::P2,
                _ => return Err(bad("phase")),
            },
            attempt: int("attempt").and_then(|n| u32::try_from(n).ok()).unwrap_or(0),
            agent: text("agent").map(str::to_string),
            command: match text("command") {
                None => None,
                Some(c) => Some(Act::parse(c).ok_or_else(|| bad("command"))?),
            },
            seq: int("seq").and_then(|n| u64::try_from(n).ok()).unwrap_or(0),
            since_ms: int("since_ms").ok_or_else(|| bad("since_ms"))?,
            progress_ms: int("progress_ms"),
            staged_ms: int("staged_ms"),
            routine_ms: int("routine_ms"),
            routines: int("routines").and_then(|n| u32::try_from(n).ok()).unwrap_or(0),
            opened: int("opened") == Some(1),
            expires_ms: int("expires_ms"),
            by_staff: int("by_staff") == Some(1),
            generation: int("generation").and_then(|n| u32::try_from(n).ok()).unwrap_or(0),
            why: text("why").map(str::to_string),
            dropped: int("dropped") == Some(1),
            arrived: int("arrived") == Some(1),
        })
    }
}

/// What to do besides storing the move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Append the import's routine to the new agent's own fragment, for
    /// this stage (`stage_id`).
    Routine { agent: String, stage: String },
    /// Delete this stage's objects (`stage_prefix`): its routes already
    /// refuse, as the move no longer names it.
    Sweep { prefix: String },
    /// Delete its row: staff withdrew it ahead of any roster, and took that
    /// back (`include`).
    Forget,
}

/// A change: the move after it, and its effects.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub to: Move,
    pub effects: Vec<Effect>,
}

/// Why an input is refused; nothing changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// Not in this state (409).
    NotNow(MoveState),
    /// A report on a command that is not its current one (409).
    Stale,
    /// Not the agent the move is bound to (403).
    NotYours,
    /// Not its current stage (404).
    NoStage,
    /// An event that does not fit its command (400).
    Unfit(&'static str),
    /// A withdrawal's why, empty or over `WHY_MAX_BYTES` (400).
    Why,
    /// Its old agent may be stopped or retired: a person's Yes, or the
    /// cutoff, began its move (409).
    Begun,
    /// A Yes into an agent another move is bound to (409).
    Taken,
    /// Staff's retry that would import into its agent again while another
    /// move is bound to that agent (409).
    RetryTaken,
}

impl Refused {
    pub fn message(&self) -> String {
        match self {
            Refused::NotNow(s) => format!("not while the move is {}", s.as_str()),
            Refused::Stale => "not this old agent's current command: a stale attempt's, or done".into(),
            Refused::NotYours => "only the agent this move is bound to".into(),
            Refused::NoStage => "no such stage: another attempt's, or none".into(),
            Refused::Unfit(why) => (*why).into(),
            Refused::Why => format!("a withdrawal says why, in 1 to {WHY_MAX_BYTES} bytes"),
            Refused::Begun => "its move began (its person said Yes, or the cutoff took it): its old agent may be stopped or retired, so it is not offered again; bring it over by hand".into(),
            Refused::Taken => "that agent took in another upgrade already: make a new one, or choose another".into(),
            Refused::RetryTaken => "its agent took in another upgrade since: a retry would import into it beside that one; retire this move, or restart its old agent".into(),
        }
    }
}

/// An input's answer: a change, nothing (a replay), or a refusal.
pub type Outcome = Result<Option<Step>, Refused>;

impl Move {
    /// A row the roster lists for the first time.
    pub fn listed(old: &str, workos_id: &str, bound: bool, now: i64) -> Move {
        Move {
            old: old.into(),
            workos_id: workos_id.into(),
            state: if bound { MoveState::Open } else { MoveState::Listed },
            reason: None,
            held_from: None,
            phase: Phase::P1,
            attempt: 0,
            agent: None,
            command: None,
            seq: 0,
            since_ms: now,
            progress_ms: None,
            staged_ms: None,
            routine_ms: None,
            routines: 0,
            opened: false,
            expires_ms: None,
            by_staff: false,
            generation: 0,
            why: None,
            dropped: false,
            arrived: false,
        }
    }

    /// A row for an old agent no roster has listed yet, for staff to
    /// withdraw ahead of it (`withdraw`): no person, and missing from the
    /// roster. A roster that lists it fills in its person (`relisted`).
    pub fn unlisted(old: &str, now: i64) -> Move {
        Move { state: MoveState::Withdrawn, dropped: true, ..Move::listed(old, "", false, now) }
    }

    /// Whether a roster ever listed it: its person is the roster's.
    pub fn rostered(&self) -> bool {
        !self.workos_id.is_empty()
    }

    /// Its current command's id, while it has one.
    pub fn command_id(&self) -> Option<String> {
        self.command.map(|act| command_id(&self.old, self.attempt, act.stored()))
    }

    /// Its command as the mailbox answers it, flat.
    pub fn command(&self) -> Option<Command> {
        let act = self.command?;
        let staging = act == Act::StopAndStage;
        Some(Command {
            id: command_id(&self.old, self.attempt, act.stored()),
            old: self.old.clone(),
            attempt: self.attempt,
            kind: act.kind(),
            phase: staging.then_some(self.phase),
            stage: if staging { self.stage() } else { None },
            mark: match act {
                Act::Retire(mark) => Some(mark),
                _ => None,
            },
            secrets: self.secrets(),
        })
    }

    /// The secrets its current command hands to its person's Vault: on a
    /// person's Yes (a phase 1 `stop_and_stage`, bound to their agent),
    /// every kind, with no question of its own (the Vault is theirs, and
    /// nothing uses an entry until they set something up); none
    /// otherwise. Every kind, not the roster's `has`: the mover's fleet
    /// can't know which an old agent holds, and the mover hands off only
    /// those it reads (FIN-498).
    pub fn secrets(&self) -> Vec<SecretKind> {
        if self.command != Some(Act::StopAndStage) || self.phase != Phase::P1 || self.agent.is_none() {
            return vec![];
        }
        SecretKind::ALL.to_vec()
    }

    /// Its current attempt's stage id and prefix (none before an attempt).
    pub fn stage(&self) -> Option<String> {
        (self.attempt >= 1).then(|| stage_id(self.phase, &self.old, self.attempt))
    }

    fn prefix(&self) -> String {
        stage_prefix(self.phase, &self.old, self.attempt)
    }

    /// Its import's routine's key, as the agent's fragment appends it once:
    /// the same for each try of one delivery, and new for each routine of
    /// each import (`generation`), a retry's included.
    pub fn routine_key(&self) -> Option<String> {
        self.stage().map(|stage| format!("migration:{stage}:{}.{}", self.generation, self.routines))
    }

    /// The last word of its import: its routine, or its agent's read of
    /// its stage since.
    fn heard_ms(&self) -> i64 {
        self.progress_ms.max(self.routine_ms).unwrap_or(self.since_ms)
    }

    /// An opened import: when it is quiet, `QUIET_MS` after its last word,
    /// and asked again (`tick`); its `deadline` stays its day's end.
    pub fn quiet_at(&self) -> Option<i64> {
        (self.state == MoveState::Importing && self.opened).then(|| self.heard_ms() + QUIET_MS)
    }

    /// Whether its person may still be asked (or the cutoff take it).
    pub fn unasked(&self) -> bool {
        matches!(self.state, MoveState::Listed | MoveState::Open | MoveState::Later | MoveState::Never)
    }

    /// Whether its move began: a Yes bound its agent, or the cutoff made it
    /// phase 2.
    pub fn begun(&self) -> bool {
        self.agent.is_some() || self.phase == Phase::P2
    }

    /// Whether its person said Yes: its agent is bound. Once its import
    /// began it is theirs, whoever a roster names (`reowned`); until then,
    /// an archive the cutoff made too, whose it is stays the roster's word.
    pub fn said_yes(&self) -> bool {
        self.agent.is_some()
    }

    /// Whether its files reached its person's agent: an import began, and
    /// may have ended, been held, or been tried again from a new stage
    /// (`arrived`). Until then a Yes can be given back whole
    /// (`restart_old`), so a roster naming someone else is followed.
    pub fn imported(&self) -> bool {
        self.arrived
    }

    /// A good import whose old agent waits, stopped, for staff's word to
    /// retire it (`done`): no command yet, so staff may still restart the
    /// old agent or try again.
    pub fn awaits_retire(&self) -> bool {
        self.state == MoveState::Retiring && self.command.is_none()
    }

    /// When the supervisor next looks at it, if ever: its state's
    /// deadline, or its stage's keep.
    pub fn deadline(&self) -> Option<i64> {
        let state = match self.state {
            MoveState::Later => Some(self.since_ms + LATER_MS),
            MoveState::Asked => Some(self.since_ms + STOP_MS),
            MoveState::Staging => Some(stall(self)),
            MoveState::Importing => Some(match (self.opened, self.routine_ms) {
                (false, Some(at)) => at + OPEN_MS,
                _ => self.since_ms + DONE_MS,
            }),
            // its day starts at staff's word: until then it waits for them
            MoveState::Retiring => self.command.map(|_| self.since_ms + RETIRE_MS),
            MoveState::Archiving => Some(match &self.command {
                Some(Act::Retire(_)) => self.progress_ms.unwrap_or(self.since_ms) + RETIRE_MS,
                _ if self.progress_ms.is_none() => self.since_ms + STOP_MS,
                _ => stall(self),
            }),
            MoveState::Archived => self.expires_ms,
            _ => None,
        };
        match (state, self.stage_expires()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// When its stage goes, whatever else it waits for: a phase 1 one
    /// `KEEP_MS` after it was written, done or not; a phase 2 one at its
    /// expiry, however its move ended (it is the only copy left: its old
    /// agent was retired as archived). An archived one goes as it expires
    /// (`tick`), and one being imported is read until its import ends.
    fn stage_expires(&self) -> Option<i64> {
        let at = self.staged_ms?;
        match (self.phase, self.state) {
            (Phase::P1, _) => Some(at + KEEP_MS),
            (Phase::P2, MoveState::Archived | MoveState::Importing) => None,
            (Phase::P2, _) => self.expires_ms,
        }
    }

    // ---- helpers that make the next move

    fn moved(&self, state: MoveState, now: i64) -> Move {
        Move { state, since_ms: now, reason: None, held_from: None, ..self.clone() }
    }

    /// Held for staff, from its state now: no command left.
    fn held(&self, reason: HeldReason, now: i64) -> Move {
        Move { state: MoveState::Held, reason: Some(reason), held_from: Some(self.state), command: None, seq: 0, since_ms: now, ..self.clone() }
    }

    /// Its current stage, swept: the effect, and the move without it. A
    /// written phase 2 stage is kept: it goes at its expiry alone
    /// (`expired`).
    fn swept(self, effects: &mut Vec<Effect>) -> Move {
        match self.phase == Phase::P2 && self.staged_ms.is_some() {
            true => self,
            false => self.expired(effects),
        }
    }

    /// Its current stage, swept whatever its phase: past its keep.
    fn expired(mut self, effects: &mut Vec<Effect>) -> Move {
        if self.attempt >= 1 {
            effects.push(Effect::Sweep { prefix: self.prefix() });
        }
        self.staged_ms = None;
        self
    }

    /// A new attempt at its stage, in `phase`: the mover told to stop and
    /// upload it as the new attempt's stage.
    fn attempt_again(&self, state: MoveState, phase: Phase, now: i64) -> Move {
        let attempt = self.attempt + 1;
        Move {
            state,
            reason: None,
            held_from: None,
            phase,
            attempt,
            command: Some(Act::StopAndStage),
            seq: 0,
            since_ms: now,
            progress_ms: None,
            staged_ms: None,
            routine_ms: None,
            routines: 0,
            opened: false,
            ..self.clone()
        }
    }

    /// Staged: its new agent is told to bring itself over.
    fn importing(&self, agent: String, now: i64, staged_ms: i64) -> Step {
        let to = Move {
            state: MoveState::Importing,
            reason: None,
            held_from: None,
            agent: Some(agent.clone()),
            command: None,
            seq: 0,
            since_ms: now,
            progress_ms: None,
            staged_ms: Some(staged_ms),
            routine_ms: Some(now),
            routines: 1,
            opened: false,
            generation: self.generation + 1,
            arrived: true,
            ..self.clone()
        };
        let stage = to.stage().expect("an import is of an attempt");
        Step { to, effects: vec![Effect::Routine { agent, stage }] }
    }

    /// Its import's routine once more, under a key of its own.
    fn routine_again(&self, now: i64) -> Step {
        let to = Move { routine_ms: Some(now), routines: self.routines + 1, ..self.clone() };
        let (agent, stage) = (to.agent.clone().expect("an import has its agent"), to.stage().expect("an import is of an attempt"));
        Step { to, effects: vec![Effect::Routine { agent, stage }] }
    }

    /// A stage that failed or stalled: tried again as a new attempt, up to
    /// `ATTEMPTS_MAX`, else held; the half-written one swept either way.
    fn stage_again_or_hold(&self, reason: HeldReason, now: i64) -> Step {
        let mut effects = vec![];
        let from = self.clone().swept(&mut effects);
        let to = match self.attempt < ATTEMPTS_MAX {
            true => from.attempt_again(if self.phase == Phase::P2 { MoveState::Archiving } else { MoveState::Asked }, self.phase, now),
            false => from.held(reason, now),
        };
        Step { to, effects }
    }
}

/// A staging's deadline: its last word plus `STALL_MS`, within `STAGE_MS`
/// of its start.
fn stall(m: &Move) -> i64 {
    (m.progress_ms.unwrap_or(m.since_ms) + STALL_MS).min(m.since_ms + STAGE_MS)
}

fn step(to: Move) -> Outcome {
    Ok(Some(Step { to, effects: vec![] }))
}

// ---- the roster

/// Its person became known here: listed → open.
pub fn bind(m: &Move, now: i64) -> Option<Step> {
    (m.state == MoveState::Listed).then(|| Step { to: m.moved(MoveState::Open, now), effects: vec![] })
}

/// Missing from a roster: withdrawn, if its person never said Yes. A
/// command it holds (a restart) stays. One staff withdrew stays theirs,
/// marked dropped (`include` leaves it withdrawn).
pub fn withdrawn(m: &Move, now: i64) -> Option<Step> {
    let to = match m.state {
        _ if m.unasked() => m.moved(MoveState::Withdrawn, now),
        MoveState::Withdrawn if m.by_staff && !m.dropped => m.clone(),
        _ => return None,
    };
    Some(Step { to: Move { dropped: true, ..to }, effects: vec![] })
}

/// Listed again (by `workos_id`'s roster row) after a roster withdrew it:
/// offered again, to the person that row names. One staff withdrew stays
/// withdrawn, no longer dropped, and is that person's too, for `include`
/// to offer it to, unless its move began (`Move::begun`: its person's).
pub fn relisted(m: &Move, workos_id: &str, bound: bool, now: i64) -> Option<Step> {
    let to = match (m.state, m.by_staff) {
        (MoveState::Withdrawn, false) => m.moved(if bound { MoveState::Open } else { MoveState::Listed }, now),
        (MoveState::Withdrawn, true) if m.dropped => m.clone(),
        _ => return None,
    };
    let workos_id = if m.rostered() && m.begun() { m.workos_id.clone() } else { workos_id.to_string() };
    Some(Step { to: Move { workos_id, dropped: false, ..to }, effects: vec![] })
}

/// Named by a roster under another key (`workos_id`'s row): whose an old
/// agent is stays the roster's word until its files reach someone's agent
/// (a box's IT correct an address in their list). Unasked, it is theirs
/// now, open when they are known here (`bound`), listed otherwise, its
/// last person's Not now or Never gone with it. A Yes whose files reached
/// no agent yet follows the row too, as staff's `restart_old` would: the
/// old agent given back, the row's person asked. An archive the cutoff
/// made, no Yes yet, is theirs too, archived still: nothing of it is
/// anyone's yet. One staff withdrew stays withdrawn, theirs, for `include`
/// to offer it to; one the roster withdrew is `relisted`'s. Once an import
/// began it is its person's: the key is taken only when it is theirs too
/// (`theirs`: the person it names is the one who said Yes, as when IT move
/// them to a new address), and anyone else's leaves it as it was (`kept`,
/// which the roster's answer tells).
pub fn reowned(m: &Move, workos_id: &str, bound: bool, theirs: bool, now: i64) -> Option<Step> {
    if !m.rostered() || m.workos_id == workos_id {
        return None;
    }
    assert!(!workos_id.is_empty(), "a roster's row names its person");
    let state = if bound { MoveState::Open } else { MoveState::Listed };
    let to = match m.state {
        _ if m.said_yes() && theirs => m.clone(),
        _ if m.said_yes() && !m.imported() => {
            let back = restart_old(m, now).ok()??;
            return Some(Step { to: Move { workos_id: workos_id.to_string(), ..back.to.moved(state, now) }, effects: back.effects });
        }
        _ if m.said_yes() => return None,
        _ if m.unasked() => m.moved(state, now),
        MoveState::Withdrawn if m.by_staff && !m.dropped => m.clone(),
        MoveState::Withdrawn => return None,
        _ if m.phase == Phase::P2 => m.clone(),
        _ => return None,
    };
    Some(Step { to: Move { workos_id: workos_id.to_string(), ..to }, effects: vec![] })
}

/// Whether a roster's row leaves `m` as it was, with its person and not
/// the one the row names: its person said Yes, and the row names someone
/// else (`theirs` false: another person, or no one known here yet), by a
/// new key its import began before (`reowned`), or by one that passed to
/// someone else since. It stays theirs until staff offer it again
/// (`restart_old`).
pub fn kept(m: &Move, theirs: bool) -> bool {
    m.said_yes() && !theirs
}

/// An email's row, its holder changed (a box: IT gave the address to
/// someone new): its last holder's Not now or Never is theirs, not the
/// new holder's, who is asked afresh, open. Any other state stays.
pub fn passed(m: &Move, now: i64) -> Option<Step> {
    matches!(m.state, MoveState::Later | MoveState::Never).then(|| Step { to: m.moved(MoveState::Open, now), effects: vec![] })
}

/// The key a deployment that binds people by email (its config's
/// `migrations.binds_by`, `email`: a box, whose sign-in door's WorkOS ids
/// no one outside it can know) keeps a roster's person under, and finds a
/// signed-in person by: `mail_` and 32 hex digits of a hash of the email
/// as the registry keeps it (trimmed, lower case). A hash, so it is of
/// the old ids' alphabet (a path segment as it is), and staff's list of
/// moves names no one's email. `None`: no email (an `@` inside it).
pub fn email_key(email: &str) -> Option<String> {
    use sha2::{Digest, Sha256};
    let email = email.trim().to_ascii_lowercase();
    let at = email.find('@')?;
    if at == 0 || at + 1 == email.len() || email.len() > TEXT_MAX_BYTES {
        return None;
    }
    let mut h = Sha256::new();
    h.update(b"fragment-migrations/email\0");
    h.update(email.as_bytes());
    let key = format!("mail_{}", hex::encode(&h.finalize()[..16]));
    assert!(fragment_proto::migrations::valid_old(&key), "an email's key is of the old ids' alphabet");
    Some(key)
}

// ---- its person's answers

/// "Not now": asked again after `LATER_MS`.
pub fn later(m: &Move, now: i64) -> Outcome {
    match m.state {
        MoveState::Open => step(m.moved(MoveState::Later, now)),
        MoveState::Later => Ok(None),
        s => Err(Refused::NotNow(s)),
    }
}

/// "Never": not asked, until they ask again.
pub fn never(m: &Move, now: i64) -> Outcome {
    match m.state {
        MoveState::Open | MoveState::Later => step(m.moved(MoveState::Never, now)),
        MoveState::Never => Ok(None),
        s => Err(Refused::NotNow(s)),
    }
}

/// "Ask again", from `/move`: offered again.
pub fn ask_again(m: &Move, now: i64) -> Outcome {
    match m.state {
        MoveState::Never => step(m.moved(MoveState::Open, now)),
        MoveState::Open => Ok(None),
        s => Err(Refused::NotNow(s)),
    }
}

/// "Yes" into `agent`, a new one or one the person had already (Paul
/// 11-19), `bound_elsewhere` when another move of theirs is bound to it:
/// refused then, whatever that move's state, else as `yes`. An agent takes
/// in one move, ever: two would share its one import folder, its SimpleX
/// staging and its keys' names in the Vault, and staff's retry of the
/// first could start while the second imports.
pub fn yes_into(m: &Move, agent: &str, bound_elsewhere: bool, now: i64) -> Outcome {
    if bound_elsewhere {
        return Err(Refused::Taken);
    }
    yes(m, agent, now)
}

/// "Yes", bound to `agent` (the object checked it is the person's own):
/// a new attempt at its stage; or, archived (phase 2), the import of the
/// stage kept for it.
pub fn yes(m: &Move, agent: &str, now: i64) -> Outcome {
    match m.state {
        MoveState::Open | MoveState::Later | MoveState::Never => {
            let mut to = m.attempt_again(MoveState::Asked, Phase::P1, now);
            to.agent = Some(agent.into());
            step(to)
        }
        MoveState::Archived => {
            let staged = m.staged_ms.unwrap_or(m.since_ms);
            Ok(Some(m.importing(agent.into(), now, staged)))
        }
        MoveState::Asked | MoveState::Staging | MoveState::Importing if m.agent.as_deref() == Some(agent) => Ok(None),
        s => Err(Refused::NotNow(s)),
    }
}

// ---- the mover's reports

/// A report on its current command.
pub fn report(m: &Move, r: &Report, now: i64) -> Outcome {
    let Some(act) = m.command else { return Err(Refused::Stale) };
    if m.command_id().as_deref() != Some(r.command.as_str()) {
        return Err(Refused::Stale);
    }
    if r.seq <= m.seq {
        return Ok(None);
    }
    let taken = Move { seq: r.seq, ..m.clone() };
    let unfit = Err(Refused::Unfit("this event does not fit the command it reports on"));
    // each event's fields, as the flat report carries them
    let missing = |what: bool| if what { Ok(()) } else { Err(Refused::Unfit("an event lacks a field it needs: progress bytes and files, staged manifest_sha256, bytes and files, failed step and why, retired receipt")) };
    let kind = r.kind.as_str();
    match kind {
        "progress" => missing(r.bytes.is_some() && r.files.is_some())?,
        "staged" => missing(r.manifest_sha256.is_some() && r.bytes.is_some() && r.files.is_some())?,
        "failed" => missing(r.step.is_some() && r.why.is_some())?,
        "retired" => missing(r.receipt.is_some())?,
        "stopped" | "restarted" => {}
        _ => return Err(Refused::Unfit("a report's kind is stopped, progress, staged, failed, retired or restarted")),
    }
    match (act, kind) {
        (Act::StopAndStage, "stopped" | "progress") => match m.state {
            MoveState::Asked => step(Move { progress_ms: Some(now), ..taken.moved(MoveState::Staging, now) }),
            MoveState::Staging | MoveState::Archiving => step(Move { progress_ms: Some(now), ..taken }),
            s => Err(Refused::NotNow(s)),
        },
        (Act::StopAndStage, "staged") => match m.state {
            MoveState::Asked | MoveState::Staging => {
                let agent = m.agent.clone().ok_or(Refused::Unfit("a phase 1 stage is of a move bound to its agent"))?;
                Ok(Some(taken.importing(agent, now, now)))
            }
            // phase 2: the old agent retired next, as archived
            MoveState::Archiving => step(Move { command: Some(Act::Retire(Mark::Archived)), seq: 0, progress_ms: Some(now), staged_ms: Some(now), ..taken }),
            s => Err(Refused::NotNow(s)),
        },
        (Act::StopAndStage, "failed") => match m.state {
            MoveState::Asked | MoveState::Staging => Ok(Some(taken.stage_again_or_hold(HeldReason::StageFailed, now))),
            MoveState::Archiving => Ok(Some(taken.stage_again_or_hold(HeldReason::ArchiveFailed, now))),
            s => Err(Refused::NotNow(s)),
        },
        (Act::Retire(_), "retired") => match m.state {
            MoveState::Retiring => step(Move { command: None, seq: 0, ..taken.moved(MoveState::Moved, now) }),
            MoveState::Archiving => step(Move { command: None, seq: 0, ..taken.moved(MoveState::Archived, now) }),
            s => Err(Refused::NotNow(s)),
        },
        // a retirement that failed is asked again: its command stays, the
        // mover tries it again, and its deadline alone holds it for staff.
        // The moved mark it ends in is what finite.computer redirects by.
        (Act::Retire(_), "failed") => match m.state {
            MoveState::Retiring | MoveState::Archiving => step(taken),
            s => Err(Refused::NotNow(s)),
        },
        (Act::Restart, "restarted" | "failed") => step(Move { command: None, seq: 0, ..taken }),
        _ => unfit,
    }
}

// ---- the mover's hand-off of an old agent's secrets (F11)

/// A hand-off's kinds, within its bounds: its command's id at most
/// `TEXT_MAX_BYTES`, 1 to 3 items, each kind once, each value 1 to
/// `HANDOFF_VALUE_MAX_BYTES`. Says nothing of a value.
pub fn handoff_kinds(h: &Handoff) -> Result<Vec<SecretKind>, Refused> {
    let command_ok = !h.command.is_empty() && h.command.len() <= TEXT_MAX_BYTES && h.command.bytes().all(|b| b.is_ascii_graphic());
    if !command_ok || h.items.is_empty() || h.items.len() > SecretKind::ALL.len() {
        return Err(Refused::Unfit("a hand-off names its command and 1 to 3 secrets"));
    }
    if h.items.iter().any(|i| i.value.is_empty() || i.value.len() > HANDOFF_VALUE_MAX_BYTES) {
        return Err(Refused::Unfit("a secret's value is 1 to 4096 bytes"));
    }
    let kinds: Vec<SecretKind> = h.items.iter().map(|i| i.kind).collect();
    if kinds.iter().enumerate().any(|(n, k)| kinds[..n].contains(k)) {
        return Err(Refused::Unfit("a hand-off names each kind once"));
    }
    Ok(kinds)
}

/// Whether the mover may hand off `kinds` of `m`'s old agent for
/// `command`: its current command (409 otherwise), whose `secrets` name
/// each (400), while its old agent is being stopped or staged (409).
pub fn handoff(m: &Move, command: &str, kinds: &[SecretKind]) -> Result<(), Refused> {
    if m.command_id().as_deref() != Some(command) {
        return Err(Refused::Stale);
    }
    let asked = m.secrets();
    if !kinds.iter().all(|k| asked.contains(k)) {
        return Err(Refused::Unfit("a hand-off names only the secrets its command asks for"));
    }
    match m.state {
        MoveState::Asked | MoveState::Staging => Ok(()),
        s => Err(Refused::NotNow(s)),
    }
}

/// Where a handed-off Nostr key signs: finite.site, whose API and git
/// remotes the old agent's sites are under (2026-11-13: a moved
/// agent brings its own sites over).
pub const NOSTR_KEY_HOST: &str = "finite.site";

/// A secret handed off, as its person's Vault keeps it: its name there,
/// bound to the new agent's fragment, toward the hosts its kind goes to.
/// `None`: a Nostr key that is not one (the Vault takes no other value).
///
/// - Telegram's token, toward `api.telegram.org`: lent from there to the
///   new agent's Telegram connector by Settings, as its `TELEGRAM_BOT_TOKEN`.
/// - OpenRouter's key, toward `openrouter.ai`.
/// - The Nostr key, as 64 hex, to sign with (NIP-98) toward
///   `NOSTR_KEY_HOST`: the new agent brings its old sites over itself,
///   each finite.site call signed by the old agent's key, which never
///   leaves the Vault. Its hosts are set only with its value, and a key
///   is handed off once, so they are right here or never.
///
/// Its name is its kind's and the agent's, at most 32 bytes:
/// `telegram-<fragment>` whole when it fits; otherwise the label cut short
/// and the first 6 hex of the fragment name's SHA-256 beside it
/// (`telegram-<label…>-<hash>--<suffix>`), so two of a person's agents
/// whose cut names would meet do not share one. The Vault refuses a
/// hand-off a name another agent's secret holds, should two meet anyway.
pub fn vault_secret(kind: SecretKind, fragment: &str, value: &str) -> Option<(String, PutSecret)> {
    let (word, hosts, place, value) = match kind {
        SecretKind::TelegramBotToken => ("telegram", vec!["api.telegram.org".to_string()], Place::default(), value.to_string()),
        SecretKind::OpenrouterKey => ("openrouter", vec!["openrouter.ai".to_string()], Place::default(), value.to_string()),
        SecretKind::NostrNsec => ("nostr", vec![NOSTR_KEY_HOST.to_string()], Place { sign: Some("nip98".into()), ..Place::default() }, crate::npub::secret_hex(value)?),
    };
    let (label, suffix) = fragment_proto::split_fragment_name(fragment)?;
    let whole = format!("{word}-{fragment}");
    let name = if whole.len() <= 32 {
        whole
    } else {
        let hash = &crate::blob::sha256_hex(fragment.as_bytes())[..6];
        let room = 32 - word.len() - 1 - 1 - hash.len() - 2 - suffix.len();
        let label = label[..label.len().min(room)].trim_end_matches('-');
        format!("{word}-{label}-{hash}--{suffix}")
    };
    Some((name, PutSecret { value: Some(value), hosts, place, agents: vec![fragment.to_string()], apps: vec![], people: vec![], connection: None, held: None, renew: vec![] }))
}

// ---- the mover's upload

/// Whether the mover may upload `stage` now: the stage its old agent's
/// current `stop_and_stage` names (another, 403), while it stages, the
/// old agent stopped (`staging`, or phase 2's `archiving` once stopped:
/// 409 otherwise). It reads nothing either way.
pub fn uploadable(m: &Move, stage: &str) -> Result<(), Refused> {
    if m.command != Some(Act::StopAndStage) || m.stage().as_deref() != Some(stage) {
        return Err(Refused::NotYours);
    }
    match (m.state, m.progress_ms) {
        (MoveState::Staging, _) | (MoveState::Archiving, Some(_)) => Ok(()),
        (s, _) => Err(Refused::NotNow(s)),
    }
}

// ---- the new agent

/// Who may read stage `stage`: the bound agent, its current stage, while
/// it imports (the order of the refusals: who, which, when).
fn its_stage(m: &Move, agent: &str, stage: &str) -> Result<(), Refused> {
    if m.agent.as_deref() != Some(agent) {
        return Err(Refused::NotYours);
    }
    if m.stage().as_deref() != Some(stage) {
        return Err(Refused::NoStage);
    }
    Ok(())
}

/// Whether the agent may read its stage now: its own, while importing.
pub fn readable(m: &Move, agent: &str, stage: &str) -> Result<(), Refused> {
    its_stage(m, agent, stage)?;
    match m.state {
        MoveState::Importing => Ok(()),
        s => Err(Refused::NotNow(s)),
    }
}

/// The agent opened its stage.
pub fn open(m: &Move, agent: &str, stage: &str) -> Outcome {
    readable(m, agent, stage)?;
    match m.opened {
        true => Ok(None),
        false => step(Move { opened: true, ..m.clone() }),
    }
}

/// The agent read its stage (`readable`): its import's last word, kept at
/// most every `HEARD_EVERY_MS`, so a quiet import is asked again from
/// there (`tick`).
pub fn heard(m: &Move, agent: &str, stage: &str, now: i64) -> Outcome {
    readable(m, agent, stage)?;
    match m.progress_ms.is_some_and(|at| now < at + HEARD_EVERY_MS) {
        true => Ok(None),
        false => step(Move { progress_ms: Some(now), ..m.clone() }),
    }
}

/// The agent says its import ended. It is harmless either way: its reads
/// end, its stage is kept to its keep, and nothing is asked of the mover.
/// Well, its move is `retiring` with no command, the old agent stopped
/// until staff's `retire` (`awaits_retire`); not, it is held for staff.
/// The same answer again changes nothing.
pub fn done(m: &Move, agent: &str, stage: &str, d: &StageDone, now: i64) -> Outcome {
    its_stage(m, agent, stage)?;
    match (m.state, d.ok) {
        (MoveState::Importing, ok) => step(match ok {
            true => Move { command: None, seq: 0, ..m.moved(MoveState::Retiring, now) },
            false => m.held(HeldReason::ImportFailed, now),
        }),
        (MoveState::Retiring | MoveState::Moved, true) => Ok(None),
        (MoveState::Held, false) if m.reason == Some(HeldReason::ImportFailed) => Ok(None),
        (s, _) => Err(Refused::NotNow(s)),
    }
}

// ---- the supervisor

/// Its deadline passed (`deadline` at or before `now`), or an opened
/// import went quiet (`quiet_at`): what happens then. `None` when nothing
/// is due.
pub fn tick(m: &Move, now: i64) -> Option<Step> {
    let due = m.deadline().is_some_and(|d| d <= now);
    if !due && m.quiet_at().is_none_or(|q| q > now) {
        return None;
    }
    // a stage past its keep goes first, whatever the state
    if m.stage_expires().is_some_and(|at| at <= now) {
        let mut effects = vec![];
        let to = m.clone().expired(&mut effects);
        // what else is due is looked at again at the next pass
        return Some(Step { to, effects });
    }
    let to = match m.state {
        MoveState::Later => m.moved(MoveState::Open, now),
        MoveState::Asked => m.held(HeldReason::MoverDown, now),
        MoveState::Staging => return Some(m.stage_again_or_hold(HeldReason::StageFailed, now)),
        MoveState::Importing if !m.opened && m.routines < ROUTINES_MAX => return Some(m.routine_again(now)),
        MoveState::Importing if !m.opened => m.held(HeldReason::NotOpened, now),
        // opened, and quiet within its day (FIN-868)
        MoveState::Importing if !due => return Some(m.routine_again(now)),
        MoveState::Importing => m.held(HeldReason::ImportTimedOut, now),
        MoveState::Retiring => m.held(HeldReason::RetireTimedOut, now),
        MoveState::Archiving => match &m.command {
            Some(Act::Retire(_)) => m.held(HeldReason::ArchiveFailed, now),
            _ => return Some(m.stage_again_or_hold(HeldReason::ArchiveFailed, now)),
        },
        MoveState::Archived => {
            let mut effects = vec![];
            let to = m.clone().expired(&mut effects).moved(MoveState::Expired, now);
            return Some(Step { to, effects });
        }
        _ => return None,
    };
    Some(Step { to, effects: vec![] })
}

/// When the object's alarm next has work: the earliest deadline of any
/// move (`deadline`), or the cutoff while an unasked move waits for it and
/// there is room to archive one. Past the cutoff with every slot taken,
/// an archiving move's own deadline wakes it (or its report, which sets
/// the alarm again): not the past cutoff, at once, over and over.
pub fn next_wake(deadline: Option<i64>, cutoff_ms: Option<i64>, unasked: u64, archiving: usize, now: i64) -> Option<i64> {
    let cutoff = cutoff_ms.filter(|c| unasked > 0 && (*c > now || archiving < ARCHIVING_MAX));
    [deadline, cutoff].into_iter().flatten().min()
}

/// Phase 2, at the cutoff (`cutoff_ms`): a move whose person never said
/// Yes is staged and retired, unasked, its stage kept `ARCHIVE_KEEP_MS`
/// past the cutoff. The object takes at most `ARCHIVING_MAX` at once.
pub fn cutoff(m: &Move, cutoff_ms: i64, now: i64) -> Option<Step> {
    (m.unasked() && now >= cutoff_ms).then(|| {
        let mut to = m.attempt_again(MoveState::Archiving, Phase::P2, now);
        to.agent = None;
        to.expires_ms = Some(cutoff_ms + ARCHIVE_KEEP_MS);
        Step { to, effects: vec![] }
    })
}

// ---- operators

/// Asked again, from where it was held: a new attempt at its stage, or its
/// retirement again (an archive's, its stage kept), or its import's
/// routine again (phase 2's kept stage).
/// A good import waiting for staff's retire is tried again as its import
/// was (`awaits_retire`).
pub fn retry(m: &Move, now: i64) -> Outcome {
    let from = match m.state {
        MoveState::Held => m.held_from,
        _ if m.awaits_retire() => Some(MoveState::Importing),
        s => return Err(Refused::NotNow(s)),
    };
    let mut effects = vec![];
    let to = match (from, m.phase) {
        (Some(MoveState::Retiring), _) => Move { command: Some(Act::Retire(Mark::Migrated)), seq: 0, ..m.moved(MoveState::Retiring, now) },
        // an archive staged whose retirement's word never came: its
        // retirement again, its stage kept (the mover may have retired the
        // old agent and lost its receipt: the stage is the only copy then)
        (Some(MoveState::Archiving), _) if m.staged_ms.is_some() => Move { command: Some(Act::Retire(Mark::Archived)), seq: 0, progress_ms: Some(now), ..m.moved(MoveState::Archiving, now) },
        (Some(MoveState::Archiving), _) => m.clone().swept(&mut effects).attempt_again(MoveState::Archiving, Phase::P2, now),
        (Some(MoveState::Importing), Phase::P2) => {
            let agent = m.agent.clone().ok_or(Refused::Unfit("a held import has its agent"))?;
            let staged = m.staged_ms.ok_or(Refused::Unfit("its phase 2 stage is gone, past its expiry: nothing is left to import"))?;
            return Ok(Some(m.importing(agent, now, staged)));
        }
        _ => {
            if m.agent.is_none() {
                return Err(Refused::Unfit("a move is staged again only for the agent it was bound to"));
            }
            m.clone().swept(&mut effects).attempt_again(MoveState::Asked, Phase::P1, now)
        }
    };
    Ok(Some(Step { to, effects }))
}

/// Staff's `retry`, `bound_elsewhere` when another move is bound to its
/// agent: one that would stage or import into that agent again (phase 1
/// asked again, phase 2's kept stage imported again) is refused then, both
/// moves left as they were, as a Yes into it is (`yes_into`): two imports
/// would share the agent's one import folder. A retry that only retires,
/// or stages an archive no Yes bound to an agent, goes on.
pub fn retry_into(m: &Move, bound_elsewhere: bool, now: i64) -> Outcome {
    let step = retry(m, now)?;
    if bound_elsewhere && step.as_ref().is_some_and(|s| matches!(s.to.state, MoveState::Asked | MoveState::Importing)) {
        return Err(Refused::RetryTaken);
    }
    Ok(step)
}

/// Whether staff may start its old agent again and offer it again
/// (`restart_old`): a phase 1 move until its retirement began. An
/// archive's (phase 2) has no old agent left to start.
pub fn restartable(m: &Move) -> bool {
    match m.state {
        MoveState::Asked | MoveState::Staging | MoveState::Importing => m.phase == Phase::P1,
        MoveState::Retiring => m.phase == Phase::P1 && m.awaits_retire(),
        MoveState::Held => m.phase == Phase::P1 && matches!(m.held_from, Some(MoveState::Asked | MoveState::Staging | MoveState::Importing)),
        _ => false,
    }
}

/// The old agent started again and offered again: a person who changed
/// their mind after Yes, or a move staff give up on (a good import's too,
/// until staff retire it). Never once its retirement began.
pub fn restart_old(m: &Move, now: i64) -> Outcome {
    if !restartable(m) {
        return Err(Refused::NotNow(m.state));
    }
    let mut effects = vec![];
    let from = m.clone().swept(&mut effects);
    let to = Move { agent: None, command: Some(Act::Restart), seq: 0, progress_ms: None, routine_ms: None, routines: 0, opened: false, arrived: false, ..from.moved(MoveState::Open, now) };
    Ok(Some(Step { to, effects }))
}

/// Retired as migrated, on staff's word: a good import waiting for it
/// (`awaits_retire`), or a held move staff finished by hand. Its stage
/// is kept to its keep (the old agent's retirement cannot be undone).
pub fn retire(m: &Move, now: i64) -> Outcome {
    if m.state != MoveState::Held && !m.awaits_retire() {
        return Err(Refused::NotNow(m.state));
    }
    step(Move { command: Some(Act::Retire(Mark::Migrated)), seq: 0, ..m.moved(MoveState::Retiring, now) })
}

/// Out of the move by staff, saying why: offered no more, never archived,
/// whatever a roster says (the will-not-move list). A held move has no
/// command left; a restart pending stays, so its old agent still starts.
/// The same why again changes nothing; another replaces it.
pub fn withdraw(m: &Move, why: &str, now: i64) -> Outcome {
    let why = why.trim();
    if why.is_empty() || why.len() > WHY_MAX_BYTES {
        return Err(Refused::Why);
    }
    match m.state {
        MoveState::Withdrawn if m.by_staff && m.why.as_deref() == Some(why) => Ok(None),
        MoveState::Withdrawn if m.by_staff => step(Move { why: Some(why.into()), ..m.clone() }),
        MoveState::Listed | MoveState::Open | MoveState::Later | MoveState::Never | MoveState::Held | MoveState::Withdrawn => {
            let mut effects = vec![];
            let to = Move { by_staff: true, why: Some(why.into()), ..m.clone().swept(&mut effects).moved(MoveState::Withdrawn, now) };
            Ok(Some(Step { to, effects }))
        }
        s => Err(Refused::NotNow(s)),
    }
}

/// Staff's withdrawal taken back: offered again, `open` for a person here
/// (`bound`), else `listed`. A row withdrawn ahead of any roster is
/// forgotten; one a roster dropped stays withdrawn, the roster's, until a
/// roster lists it. Anything else is not staff's to take back: nothing.
/// One whose move began (a Yes binds its agent; the cutoff makes it phase
/// 2) is refused: its old agent may be stopped or retired, and a phase 2
/// stage is the only copy left, which an offer's Yes would stage afresh.
pub fn include(m: &Move, bound: bool, now: i64) -> Outcome {
    if m.state != MoveState::Withdrawn || !m.by_staff {
        return Ok(None);
    }
    if m.begun() {
        return Err(Refused::Begun);
    }
    if !m.rostered() {
        return Ok(Some(Step { to: m.clone(), effects: vec![Effect::Forget] }));
    }
    let to = match m.dropped {
        true => m.clone(),
        false => m.moved(if bound { MoveState::Open } else { MoveState::Listed }, now),
    };
    step(Move { by_staff: false, why: None, ..to })
}

// ---- what its person is told (F4)

/// An open move, as its person is asked (`GET /api/notices`): a notice that
/// must be answered, in the server's words, which call it the agent's
/// upgrade: the same agent, in a better home. They promise only what
/// comes: supported files and skills (files past the cap, and a skill
/// that needs what this platform lacks, stay behind). Its key is new, so
/// they never promise the same one. Its Yes,
/// "Upgrade <name>", opens `page` (the platform's `/move`, which asks what
/// the import needs and says Yes); Not now and Never post to the person's
/// own routes. `picture`: the roster has one, which the platform reads for
/// them.
pub fn offer(old: &str, name: &str, picture: bool, page: &str) -> Notice {
    let post = |label: &str, verb: &str| NoticeAction { label: label.into(), post: Some(format!("/api/migrations/offers/{old}/{verb}")), body: None, open: None, field: false, done: None, grants: false };
    // a nameless agent: "your agent", "Your agent" where a line starts
    let (name, lead) = match name.trim() {
        "" => ("your agent", "Your agent"),
        n => (n, n),
    };
    Notice {
        id: format!("move:{old}"),
        kind: "move_offer".into(),
        level: NoticeLevel::Info,
        title: format!("{lead}'s upgrade is ready"),
        text: Some("Its memories, chats, and supported files and skills come with it, to a more secure home with a fresh key.".into()),
        detail: None,
        until: None,
        actions: vec![NoticeAction::open(format!("Upgrade {name}"), page), post("Not now", "later"), post("Never", "never")],
        must_answer: true,
        image: picture.then(|| format!("/api/migrations/offers/{old}/picture")),
        field: None,
        agent: None,
        quiet: false,
        read: false,
        dismissible: false,
        at: None,
    }
}

/// Where `m` is, as `/move` tells its person (`Offer.said`), `name` its
/// old agent's: plain, and only what its state says. A held move says
/// nothing is lost only while its stage is kept: past its keep (a phase 2
/// stage's expiry, the only copy left), a retry has nothing to import.
pub fn said(m: &Move, name: &str) -> String {
    let (name, lead) = match name.trim() {
        "" => ("your agent", "Your agent"),
        n => (n, n),
    };
    match m.state {
        MoveState::Listed | MoveState::Open | MoveState::Later => format!("{lead}'s upgrade is ready."),
        MoveState::Never => "You said never.".into(),
        MoveState::Asked => format!("Pausing {name} for its upgrade…"),
        MoveState::Staging | MoveState::Archiving => format!("Packing up {name}…"),
        MoveState::Importing => format!("Upgrading {name}…"),
        MoveState::Retiring | MoveState::Moved => "Upgraded.".into(),
        MoveState::Held if m.staged_ms.is_some() => "Paused, with nothing lost: someone from Finite will look at it and be in touch.".into(),
        MoveState::Held => "Paused: someone from Finite will look at it and be in touch.".into(),
        MoveState::Archived => format!("{lead} is archived. You can still upgrade it."),
        MoveState::Expired => "Its archive was deleted.".into(),
        MoveState::Withdrawn => "No longer offered.".into(),
    }
}

#[cfg(test)]
mod tests {
    //! Each transition: valid (it moves), invalid (refused, nothing
    //! changes), replay (the same input again changes nothing) and restart
    //! (a move stored and read back, as a restarted object reads it, goes
    //! on the same).
    use super::*;


    const T0: i64 = 1_800_000_000_000;
    const AGENT: &str = "npub1agent";
    const WHY: &str = "a staff test account";

    /// Stored and read back: a restarted object's move, from its columns
    /// as SQLite answers them.
    fn restarted(m: &Move) -> Move {
        let row: serde_json::Map<String, Value> = COLUMNS
            .iter()
            .zip(m.values())
            .map(|(c, v)| {
                let v = match v {
                    Col::Null => Value::Null,
                    Col::Int(n) => Value::from(n),
                    Col::Text(t) => Value::from(t),
                };
                (c.to_string(), v)
            })
            .collect();
        let back = Move::read(&Value::Object(row)).expect("a move reads back");
        assert_eq!(&back, m, "a move reads back as it was");
        back
    }

    fn to(o: Outcome) -> Move {
        o.expect("taken").expect("a change").to
    }

    fn open_move() -> Move {
        Move::listed("prj_1", "user_1", true, T0)
    }

    /// A report on `m`'s current command, with the fields its event needs.
    fn report_on(m: &Move, seq: u64, event: &str) -> Report {
        let mut r = Report::of(&m.command_id().expect("a command"), seq, event);
        match event {
            "progress" => (r.bytes, r.files) = (Some(5), Some(1)),
            "staged" => (r.manifest_sha256, r.bytes, r.files) = (Some("ab".repeat(32)), Some(10), Some(2)),
            "failed" => (r.step, r.why) = (Some("stream".into()), Some("x".into())),
            "retired" => r.receipt = Some("snap".into()),
            _ => {}
        }
        r
    }

    /// Asked, then stopped: staging.
    fn staging() -> Move {
        let asked = to(yes(&open_move(), AGENT, T0));
        to(report(&asked, &report_on(&asked, 1, "stopped"), T0 + 1))
    }

    fn staged_event() -> &'static str {
        "staged"
    }

    fn importing() -> Move {
        let s = staging();
        to(report(&s, &report_on(&s, 2, staged_event()), T0 + 10))
    }

    fn ok() -> StageDone {
        StageDone { ok: true, report_sha256: None, why: None }
    }

    /// Goal: the routine's words are the ones the computer's bridge reads
    /// its stage from (images/bridge/src/simplex/stage.rs tests the same
    /// sentence), so its SimpleX identity is set aside before the stage ends.
    #[test]
    fn the_routine_names_its_stage_as_the_bridge_reads_it() {
        assert_eq!(routine_text("u_0a-9Z.p1.2"), "Bring yourself over from finite.computer: use the import-agent-home skill, layout finite-computer, stage u_0a-9Z.p1.2.");
        let repair = repair_routine_text("u_0a-9Z.p1.2");
        assert!(repair.starts_with(&format!("{} ", routine_text("u_0a-9Z.p1.2"))));
        assert!(repair.contains("import-agent-home") && repair.contains("fragment session import") && repair.contains("Asked again after your upgrade finished"));
    }

    #[test]
    fn a_roster_row_is_listed_or_open_and_binds_once() {
        let listed = Move::listed("prj_1", "user_1", false, T0);
        assert_eq!(listed.state, MoveState::Listed);
        assert_eq!(listed.deadline(), None);
        let bound = bind(&listed, T0 + 1).expect("binds");
        assert_eq!(bound.to.state, MoveState::Open);
        // replay: bound already
        assert_eq!(bind(&bound.to, T0 + 2), None);
        assert_eq!(bind(&restarted(&bound.to), T0 + 2), None);
        // invalid: only a listed row binds
        assert_eq!(bind(&staging(), T0 + 2), None);
    }

    #[test]
    fn not_now_comes_back_a_day_later() {
        let m = open_move();
        let later_m = to(later(&m, T0 + 5));
        assert_eq!((later_m.state, later_m.deadline()), (MoveState::Later, Some(T0 + 5 + LATER_MS)));
        assert_eq!(later(&later_m, T0 + 6), Ok(None), "replay");
        assert_eq!(tick(&later_m, T0 + 5 + LATER_MS - 1), None, "not yet");
        let back = tick(&restarted(&later_m), T0 + 5 + LATER_MS).expect("due");
        assert_eq!(back.to.state, MoveState::Open);
        assert_eq!(later(&staging(), T0), Err(Refused::NotNow(MoveState::Staging)), "invalid");
        // a long sleep: one pass catches it up
        assert_eq!(tick(&later_m, T0 + 30 * DAY_MS).expect("due").to.state, MoveState::Open);
    }

    #[test]
    fn never_until_asked_again() {
        let m = open_move();
        let n = to(never(&m, T0));
        assert_eq!((n.state, n.deadline()), (MoveState::Never, None));
        assert_eq!(never(&n, T0), Ok(None), "replay");
        assert_eq!(never(&to(later(&m, T0)), T0).map(|s| s.map(|s| s.to.state)), Ok(Some(MoveState::Never)), "from later too");
        let again = to(ask_again(&restarted(&n), T0 + 1));
        assert_eq!(again.state, MoveState::Open);
        assert_eq!(ask_again(&again, T0 + 2), Ok(None), "replay");
        assert_eq!(ask_again(&Move::listed("o", "u", false, T0), T0), Err(Refused::NotNow(MoveState::Listed)), "invalid");
        assert_eq!(never(&importing(), T0), Err(Refused::NotNow(MoveState::Importing)), "invalid");
    }

    #[test]
    fn yes_asks_the_mover_to_stop_and_stage() {
        let a = to(yes(&open_move(), AGENT, T0));
        assert_eq!((a.state, a.attempt, a.phase, a.agent.as_deref()), (MoveState::Asked, 1, Phase::P1, Some(AGENT)));
        assert_eq!(a.command, Some(Act::StopAndStage));
        let c = a.command().expect("its command, as the mailbox answers it");
        assert_eq!((c.kind, c.phase, c.stage.as_deref(), c.mark), (CommandKind::StopAndStage, Some(Phase::P1), Some("prj_1.p1.1"), None));
        assert_eq!(a.command_id().as_deref(), Some("prj_1:1:stop_and_stage"));
        assert_eq!(a.deadline(), Some(T0 + STOP_MS));
        assert_eq!(yes(&a, AGENT, T0 + 1), Ok(None), "replay by the same agent");
        assert_eq!(yes(&restarted(&a), "npub1other", T0 + 1), Err(Refused::NotNow(MoveState::Asked)), "another agent");
        assert_eq!(yes(&Move::listed("o", "u", false, T0), AGENT, T0), Err(Refused::NotNow(MoveState::Listed)), "unbound");
        assert_eq!(to(yes(&to(never(&open_move(), T0)), AGENT, T0)).state, MoveState::Asked, "from never too");
    }

    /// Goal: an agent the person had already may take in an old agent, one
    /// move, ever (Paul 11-19). Valid: no other move bound to it. Invalid:
    /// another bound to it, whatever its state, a kept stage's import too.
    /// Replay: this move's own Yes again changes nothing.
    #[test]
    fn a_yes_into_an_agent_another_move_is_bound_to_is_refused() {
        let a = to(yes_into(&open_move(), AGENT, false, T0));
        assert_eq!((a.state, a.agent.as_deref()), (MoveState::Asked, Some(AGENT)));
        assert_eq!(yes_into(&a, AGENT, false, T0 + 1), Ok(None), "replay");
        assert_eq!(yes_into(&open_move(), AGENT, true, T0), Err(Refused::Taken));
        let archived = Move { state: MoveState::Archived, phase: Phase::P2, attempt: 1, staged_ms: Some(T0), ..open_move() };
        assert_eq!(yes_into(&archived, AGENT, true, T0), Err(Refused::Taken), "a kept stage's import too");
        assert_eq!(to(yes_into(&archived, AGENT, false, T0)).state, MoveState::Importing);
    }

    #[test]
    fn the_mover_down_holds_the_move() {
        let a = to(yes(&open_move(), AGENT, T0));
        assert_eq!(tick(&a, T0 + STOP_MS - 1), None);
        let h = tick(&restarted(&a), T0 + STOP_MS).expect("due").to;
        assert_eq!((h.state, h.reason, h.held_from, h.command), (MoveState::Held, Some(HeldReason::MoverDown), Some(MoveState::Asked), None));
        assert_eq!(h.deadline(), None, "held waits for staff");
    }

    #[test]
    fn stopped_starts_staging_and_progress_keeps_it_alive() {
        let a = to(yes(&open_move(), AGENT, T0));
        let s = to(report(&a, &report_on(&a, 1, "stopped"), T0 + 1));
        assert_eq!((s.state, s.seq, s.progress_ms), (MoveState::Staging, 1, Some(T0 + 1)));
        assert_eq!(s.deadline(), Some(T0 + 1 + STALL_MS));
        // replay: the same seq, or an older one, changes nothing
        assert_eq!(report(&s, &report_on(&s, 1, "stopped"), T0 + 2), Ok(None));
        let p = to(report(&restarted(&s), &report_on(&s, 2, "progress"), T0 + 20 * MINUTE_MS));
        assert_eq!(p.deadline(), Some(T0 + 20 * MINUTE_MS + STALL_MS));
        // progress from asked: stopped first, implied
        assert_eq!(to(report(&a, &report_on(&a, 1, "progress"), T0 + 1)).state, MoveState::Staging);
        // invalid: another command's id is stale (409), an event that does
        // not fit its command is 400; neither changes it
        let stale = Report::of("prj_1:0:stop_and_stage", 9, "stopped");
        assert_eq!(report(&s, &stale, T0), Err(Refused::Stale));
        assert!(matches!(report(&s, &report_on(&s, 9, "retired"), T0), Err(Refused::Unfit(_))));
        assert_eq!(report(&open_move(), &stale, T0), Err(Refused::Stale), "no command at all");
    }

    #[test]
    fn a_stalled_stage_is_tried_again_then_held() {
        let s = staging();
        // stalled: attempt 2, the first's prefix swept
        let again = tick(&s, s.deadline().unwrap()).expect("due");
        assert_eq!((again.to.state, again.to.attempt), (MoveState::Asked, 2));
        assert_eq!(again.effects, vec![Effect::Sweep { prefix: "p1/prj_1/1/".into() }]);
        assert_eq!(again.to.command_id().as_deref(), Some("prj_1:2:stop_and_stage"));
        // the stale attempt's report is refused now
        assert_eq!(report(&again.to, &report_on(&s, 5, staged_event()), T0), Err(Refused::Stale));
        // a whole staging is bounded too, however it progresses
        let mut long = staging();
        long.progress_ms = Some(long.since_ms + STAGE_MS - 1);
        assert_eq!(long.deadline(), Some(long.since_ms + STAGE_MS));
        // failed: the same as a stall; the third time, held
        let mut m = staging();
        for attempt in 1..=ATTEMPTS_MAX {
            assert_eq!(m.attempt, attempt);
            let st = to(report(&m, &report_on(&m, 9, "failed"), T0));
            if attempt < ATTEMPTS_MAX {
                assert_eq!(st.state, MoveState::Asked);
                m = to(report(&st, &report_on(&st, 1, "stopped"), T0));
            } else {
                assert_eq!((st.state, st.reason, st.held_from), (MoveState::Held, Some(HeldReason::StageFailed), Some(MoveState::Staging)));
            }
        }
    }

    #[test]
    fn staged_starts_the_import_with_its_routine() {
        let s = staging();
        let st = report(&s, &report_on(&s, 2, staged_event()), T0 + 10).unwrap().unwrap();
        let i = &st.to;
        assert_eq!((i.state, i.command, i.staged_ms, i.routines), (MoveState::Importing, None, Some(T0 + 10), 1));
        assert_eq!(st.effects, vec![Effect::Routine { agent: AGENT.into(), stage: "prj_1.p1.1".into() }]);
        assert_eq!(i.deadline(), Some(T0 + 10 + OPEN_MS));
        // replay: the command is gone, so a report on it is stale
        assert_eq!(report(i, &report_on(&s, 3, staged_event()), T0), Err(Refused::Stale));
    }

    #[test]
    fn an_unopened_stage_gets_its_routine_once_more_then_held() {
        let i = importing();
        let again = tick(&restarted(&i), T0 + 10 + OPEN_MS).expect("due");
        assert_eq!(again.effects, vec![Effect::Routine { agent: AGENT.into(), stage: "prj_1.p1.1".into() }]);
        assert_eq!((again.to.routines, again.to.state), (2, MoveState::Importing));
        let at = again.to.deadline().unwrap();
        let held = tick(&again.to, at).expect("due").to;
        assert_eq!((held.state, held.reason), (MoveState::Held, Some(HeldReason::NotOpened)));
        assert_eq!(held.staged_ms, Some(T0 + 10), "its stage kept for staff");
        assert_eq!(held.deadline(), Some(T0 + 10 + KEEP_MS), "until its keep");
    }

    #[test]
    fn only_the_bound_agent_reads_its_current_stage_while_importing() {
        let i = importing();
        assert_eq!(readable(&i, AGENT, "prj_1.p1.1"), Ok(()));
        assert_eq!(readable(&i, "npub1other", "prj_1.p1.1"), Err(Refused::NotYours));
        assert_eq!(readable(&i, AGENT, "prj_1.p1.2"), Err(Refused::NoStage));
        assert_eq!(readable(&staging(), AGENT, "prj_1.p1.1"), Err(Refused::NotNow(MoveState::Staging)));
        let o = to(open(&i, AGENT, "prj_1.p1.1"));
        assert!(o.opened);
        assert_eq!(open(&o, AGENT, "prj_1.p1.1"), Ok(None), "replay");
        assert_eq!((o.deadline(), o.quiet_at()), (Some(T0 + 10 + DONE_MS), Some(T0 + 10 + QUIET_MS)), "opened: done within a day of its stage, read within the hour of its routine");
        let held = tick(&restarted(&o), T0 + 10 + DONE_MS).expect("due").to;
        assert_eq!(held.reason, Some(HeldReason::ImportTimedOut));
    }

    /// Goal (FIN-868): an opened import that goes quiet (its agent replied
    /// before its copy ended, or the copy stopped) is asked again with no
    /// one's nudge: its routine once more, under a new key, an hour after
    /// the stage was last read, each hour it stays quiet, within its day;
    /// then held as before. Its reads put that off, marked a minute apart
    /// at most. Restart: stored and read back, the same. Invalid: another
    /// agent's read marks nothing.
    #[test]
    fn a_quiet_import_gets_its_routine_again() {
        let stage = "prj_1.p1.1";
        let o = to(open(&importing(), AGENT, stage));
        assert_eq!(o.quiet_at(), Some(T0 + 10 + QUIET_MS), "unread: an hour from its routine");
        // its copy reads as it goes: a minute apart at most, each a write
        let first = to(heard(&o, AGENT, stage, T0 + 20));
        assert_eq!(heard(&first, AGENT, stage, T0 + 20 + HEARD_EVERY_MS - 1), Ok(None), "within the minute: nothing to write");
        assert_eq!(heard(&o, "npub1other", stage, T0 + 30 * MINUTE_MS), Err(Refused::NotYours));
        let read = to(heard(&restarted(&first), AGENT, stage, T0 + 30 * MINUTE_MS));
        assert_eq!(read.quiet_at(), Some(T0 + 30 * MINUTE_MS + QUIET_MS), "an hour from its last read");
        assert_eq!(read.deadline(), Some(T0 + 10 + DONE_MS), "its deadline the release before's: a rollback reads it as it did");
        assert_eq!(tick(&read, T0 + 20 + QUIET_MS), None, "not quiet an hour yet");
        // quiet an hour: its routine again
        let at = T0 + 30 * MINUTE_MS + QUIET_MS;
        let again = tick(&restarted(&read), at).expect("quiet for an hour: due");
        assert_eq!(again.effects, vec![Effect::Routine { agent: AGENT.into(), stage: stage.into() }]);
        assert_eq!((again.to.state, again.to.routines, again.to.routine_ms), (MoveState::Importing, 2, Some(at)));
        assert_ne!(again.to.routine_key(), read.routine_key(), "a key of its own: the agent's fragment appends it");
        assert_eq!((again.to.quiet_at(), again.to.deadline()), (Some(at + QUIET_MS), read.deadline()), "quiet again an hour on; its deadline as it was");
        // still quiet: once each hour, within its day
        let next = |m: &Move| m.quiet_at().into_iter().chain(m.deadline()).min().expect("importing");
        let mut m = again.to;
        while let Some(s) = tick(&m, next(&m)) {
            if s.to.state != MoveState::Importing {
                assert_eq!((s.to.state, s.to.reason, s.to.held_from), (MoveState::Held, Some(HeldReason::ImportTimedOut), Some(MoveState::Importing)));
                assert_eq!(m.deadline(), Some(T0 + 10 + DONE_MS), "held at its day's end");
                break;
            }
            assert_eq!(s.to.routine_ms.map(|r| r - m.routine_ms.unwrap()), Some(QUIET_MS), "an hour apart");
            m = restarted(&s.to);
        }
        assert_eq!(m.routines, 24, "at most a routine an hour of its day");
        // a done ends it: nothing is asked again
        let d = to(done(&read, AGENT, stage, &ok(), at - 1));
        assert_eq!((d.quiet_at(), tick(&d, at)), (None, None));
    }

    /// Goal (FIN-868): the cell finds quiet imports, and arms its alarm, by
    /// `QUIET_AT_SQL` over `QUIET_WHERE`, so it must say what `quiet_at`
    /// says of every row, or a row would be due that `tick` never moves
    /// (an alarm at once, over and over). Method: moves in each shape, as
    /// the object stores them, in its schema; the SQL against each.
    #[test]
    fn the_quiet_sql_says_what_quiet_at_says() {
        use crate::migrate::{host::Lite, migrate, Db, MIGRATIONS};
        let db = Lite::new();
        db.transaction(|db| migrate(db, &MIGRATIONS, 1)).expect("its schema");
        let stage = "prj_1.p1.1";
        let opened = to(open(&importing(), AGENT, stage));
        let read = to(heard(&opened, AGENT, stage, T0 + 30 * MINUTE_MS));
        let again = tick(&read, T0 + 30 * MINUTE_MS + QUIET_MS).expect("quiet").to;
        let older = Move { progress_ms: Some(T0 + 1), ..opened.clone() };
        let shapes = [("unopened", importing()), ("opened", opened.clone()), ("read", read), ("again", again), ("older", older), ("done", to(done(&opened, AGENT, stage, &ok(), T0 + 40))), ("staging", staging())];
        for (n, (name, m)) in shapes.iter().enumerate() {
            let cols = COLUMNS.join(", ");
            let vals: Vec<String> = m.values().into_iter().map(|c| match c {
                Col::Null => "NULL".into(),
                Col::Int(i) => i.to_string(),
                Col::Text(t) => format!("'{t}'"),
            }).collect();
            db.exec(&format!("INSERT INTO moves ({cols}, offer) VALUES ({}, '{{}}'); UPDATE moves SET old = '{name}' WHERE old = 'prj_1';", vals.join(", "))).unwrap_or_else(|e| panic!("{name} {n}: {e}"));
        }
        let sql = format!("SELECT old, CASE WHEN {QUIET_WHERE} THEN {} END AS quiet FROM moves", QUIET_AT_SQL.replace('?', &QUIET_MS.to_string()));
        let got: Vec<(String, Option<i64>)> = db.rows(&sql).expect("read").iter().map(|r| (r["old"].as_str().unwrap_or_default().to_string(), r["quiet"].as_i64())).collect();
        for (name, m) in &shapes {
            let row = got.iter().find(|(o, _)| o == name).unwrap_or_else(|| panic!("{name} stored"));
            assert_eq!(row.1, m.quiet_at(), "{name}: the SQL says what quiet_at says");
        }
        assert!(got.iter().filter(|(_, q)| q.is_some()).count() == 4, "the opened imports alone: {got:?}");
    }

    /// Goal (FIN-463, after the first real move): `done` is harmless. A
    /// good import keeps its stage to its keep and leaves the old agent
    /// stopped, its retirement waiting for staff's word: the mailbox holds
    /// nothing for it and no deadline holds it, while its person reads it
    /// as done.
    #[test]
    fn done_ok_keeps_the_stage_and_waits_for_staffs_retire() {
        let i = to(open(&importing(), AGENT, "prj_1.p1.1"));
        let d = done(&i, AGENT, "prj_1.p1.1", &ok(), T0 + 100).unwrap().unwrap();
        assert_eq!(d.effects, vec![], "its stage is kept");
        assert_eq!((d.to.state, d.to.command, d.to.staged_ms), (MoveState::Retiring, None, Some(T0 + 10)));
        assert_eq!(d.to.command(), None, "nothing in the mailbox: the old agent stays stopped");
        assert_eq!(d.to.deadline(), Some(T0 + 10 + KEEP_MS), "no retirement's day: only its stage's keep");
        assert_eq!(said(&d.to, "Juniper"), "Upgraded.");
        assert_eq!(readable(&d.to, AGENT, "prj_1.p1.1"), Err(Refused::NotNow(MoveState::Retiring)), "its routes refuse at once");
        assert_eq!(done(&restarted(&d.to), AGENT, "prj_1.p1.1", &ok(), T0 + 101), Ok(None), "replay");
        let bad = StageDone { ok: false, report_sha256: None, why: Some("x".into()) };
        assert_eq!(done(&d.to, AGENT, "prj_1.p1.1", &bad, T0), Err(Refused::NotNow(MoveState::Retiring)), "the other answer after");
        assert_eq!(done(&i, "npub1other", "prj_1.p1.1", &ok(), T0), Err(Refused::NotYours));
        // no clock retires it, or holds it: past a retirement's day, nothing
        assert_eq!(tick(&d.to, T0 + 100 + RETIRE_MS), None);
        // its keep passes: its stage goes, and it still waits for staff
        let swept = tick(&restarted(&d.to), T0 + 10 + KEEP_MS).expect("its keep");
        assert_eq!(swept.effects, vec![Effect::Sweep { prefix: "p1/prj_1/1/".into() }]);
        assert_eq!((swept.to.state, swept.to.command, swept.to.deadline()), (MoveState::Retiring, None, None));
        // staff's retire: now the mover retires it, within a day, its stage kept
        let r = retire(&restarted(&d.to), T0 + 200).unwrap().unwrap();
        assert_eq!(r.effects, vec![], "its stage is kept to its keep");
        assert_eq!((r.to.state, r.to.command, r.to.staged_ms), (MoveState::Retiring, Some(Act::Retire(Mark::Migrated)), Some(T0 + 10)));
        assert_eq!(r.to.command_id().as_deref(), Some("prj_1:1:retire_migrated"));
        assert_eq!(r.to.deadline(), Some(T0 + 200 + RETIRE_MS), "a day for its word, from staff's retire");
        assert_eq!(retire(&r.to, T0 + 201), Err(Refused::NotNow(MoveState::Retiring)), "asked once");
        assert_eq!(done(&r.to, AGENT, "prj_1.p1.1", &ok(), T0 + 201), Ok(None), "replay after");
        // retired: moved, its stage still kept to its keep
        let m = to(report(&r.to, &report_on(&r.to, 1, "retired"), T0 + 300));
        assert_eq!((m.state, m.command, m.deadline()), (MoveState::Moved, None, Some(T0 + 10 + KEEP_MS)));
        assert_eq!(report(&m, &report_on(&r.to, 2, "retired"), T0), Err(Refused::Stale), "done with");
        assert_eq!(tick(&m, T0 + 10 + KEEP_MS).expect("its keep").effects, vec![Effect::Sweep { prefix: "p1/prj_1/1/".into() }]);
    }

    /// Until staff retire it, a good import can still be undone or tried
    /// again: the old agent restarted (offered again), or a new attempt
    /// staged into the same new agent. Once its retirement is asked, not.
    #[test]
    fn after_done_ok_staff_restart_the_old_agent_or_retry() {
        let d = to(done(&importing(), AGENT, "prj_1.p1.1", &ok(), T0 + 100));
        let back = restart_old(&restarted(&d), T0 + 101).unwrap().unwrap();
        assert_eq!((back.to.state, back.to.agent.clone(), back.to.command), (MoveState::Open, None, Some(Act::Restart)));
        assert_eq!(back.effects, vec![Effect::Sweep { prefix: "p1/prj_1/1/".into() }]);
        let again = retry(&restarted(&d), T0 + 102).unwrap().unwrap();
        assert_eq!((again.to.state, again.to.attempt, again.to.agent.as_deref(), again.to.command), (MoveState::Asked, 2, Some(AGENT), Some(Act::StopAndStage)));
        assert_eq!(again.effects, vec![Effect::Sweep { prefix: "p1/prj_1/1/".into() }], "the superseded attempt's stage");
        // the second attempt imports into the same agent, and waits again
        let s = to(report(&again.to, &report_on(&again.to, 1, "stopped"), T0 + 103));
        let i2 = to(report(&s, &report_on(&s, 2, staged_event()), T0 + 104));
        let d2 = to(done(&i2, AGENT, "prj_1.p1.2", &ok(), T0 + 105));
        assert_eq!((d2.state, d2.command, d2.staged_ms), (MoveState::Retiring, None, Some(T0 + 104)));
        // once staff asked for its retirement, neither
        let r = to(retire(&d, T0 + 106));
        assert_eq!(restart_old(&r, T0 + 107), Err(Refused::NotNow(MoveState::Retiring)), "never once retirement began");
        assert_eq!(retry(&r, T0 + 107), Err(Refused::NotNow(MoveState::Retiring)));
        // and a withdrawal waits for the old agent to be restarted first
        assert_eq!(withdraw(&d, WHY, T0 + 107), Err(Refused::NotNow(MoveState::Retiring)));
    }

    #[test]
    fn a_failed_import_is_held_and_its_stage_kept() {
        let i = importing();
        let bad = StageDone { ok: false, report_sha256: None, why: Some("x".into()) };
        let d = done(&i, AGENT, "prj_1.p1.1", &bad, T0).unwrap().unwrap();
        assert_eq!((d.to.state, d.to.reason, d.to.staged_ms), (MoveState::Held, Some(HeldReason::ImportFailed), Some(T0 + 10)));
        assert_eq!((d.effects.as_slice(), d.to.deadline()), (&[][..], Some(T0 + 10 + KEEP_MS)), "kept to its keep");
        assert_eq!(done(&restarted(&d.to), AGENT, "prj_1.p1.1", &bad, T0), Ok(None), "replay");
        assert_eq!(done(&d.to, AGENT, "prj_1.p1.1", &ok(), T0), Err(Refused::NotNow(MoveState::Held)));
        // staff's retire keeps it too; a retry supersedes it
        assert_eq!(retire(&d.to, T0 + 1).unwrap().unwrap().effects, vec![]);
        assert_eq!(retry(&d.to, T0 + 1).unwrap().unwrap().effects, vec![Effect::Sweep { prefix: "p1/prj_1/1/".into() }]);
    }

    #[test]
    fn a_failed_retirement_is_asked_again_until_its_deadline() {
        let r = to(retire(&to(done(&importing(), AGENT, "prj_1.p1.1", &ok(), T0)), T0));
        // failed: still retiring, its command still the mover's, its deadline unmoved
        let f = to(report(&r, &report_on(&r, 1, "failed"), T0 + 5));
        assert_eq!((f.state, f.command_id().as_deref(), f.deadline()), (MoveState::Retiring, Some("prj_1:1:retire_migrated"), r.deadline()));
        assert_eq!(report(&f, &report_on(&r, 1, "failed"), T0), Ok(None), "replay");
        // the next try goes through: moved
        let m = to(report(&restarted(&f), &report_on(&r, 2, "retired"), T0 + 6));
        assert_eq!(m.state, MoveState::Moved);
        // never through, its day passes: held, and staff retry it as the same command
        let h = tick(&f, T0 + RETIRE_MS).expect("due").to;
        assert_eq!((h.state, h.reason), (MoveState::Held, Some(HeldReason::RetireTimedOut)));
        let again = to(retry(&h, T0 + 1));
        assert_eq!((again.state, again.command_id().as_deref()), (MoveState::Retiring, Some("prj_1:1:retire_migrated")));
        // phase 2's retirement the same, held at its own deadline
        let a = cutoff(&Move::listed("o", "u", false, T0), T0, T0).unwrap().to;
        let s = to(report(&a, &report_on(&a, 1, staged_event()), T0 + 1));
        let f = to(report(&s, &report_on(&s, 1, "failed"), T0 + 2));
        assert_eq!((f.state, f.command), (MoveState::Archiving, Some(Act::Retire(Mark::Archived))));
        assert_eq!(tick(&f, T0 + 1 + RETIRE_MS).expect("due").to.reason, Some(HeldReason::ArchiveFailed));
    }

    #[test]
    fn a_stage_is_kept_fourteen_days_done_or_not() {
        let held = tick(&importing(), T0 + 10 + OPEN_MS).and_then(|s| tick(&s.to, s.to.deadline().unwrap())).expect("held").to;
        let keep = T0 + 10 + KEEP_MS;
        assert_eq!(tick(&held, keep - 1), None);
        let swept = tick(&restarted(&held), keep).expect("due");
        assert_eq!(swept.effects, vec![Effect::Sweep { prefix: "p1/prj_1/1/".into() }]);
        assert_eq!((swept.to.state, swept.to.staged_ms, swept.to.deadline()), (MoveState::Held, None, None));
    }

    #[test]
    fn staff_retry_restart_retire_and_withdraw() {
        let held = tick(&to(yes(&open_move(), AGENT, T0)), T0 + STOP_MS).unwrap().to;
        // retry: a new attempt
        let r = to(retry(&held, T0 + 1));
        assert_eq!((r.state, r.attempt), (MoveState::Asked, 2));
        assert_eq!(retry(&r, T0), Err(Refused::NotNow(MoveState::Asked)), "only a held move");
        // restart-old: offered again, the old agent restarted, unbound
        let back = restart_old(&r, T0 + 2).unwrap().unwrap();
        assert_eq!((back.to.state, back.to.agent.clone(), back.to.command), (MoveState::Open, None, Some(Act::Restart)));
        assert_eq!(back.to.command_id().as_deref(), Some("prj_1:2:restart"));
        let restarted_ = to(report(&back.to, &report_on(&back.to, 1, "restarted"), T0 + 3));
        assert_eq!((restarted_.state, restarted_.command), (MoveState::Open, None));
        // a Yes after: attempt 3, never mixed with the others
        assert_eq!(to(yes(&restarted_, AGENT, T0 + 4)).attempt, 3);
        assert_eq!(restart_old(&open_move(), T0), Err(Refused::NotNow(MoveState::Open)));
        let retiring = to(retire(&to(done(&importing(), AGENT, "prj_1.p1.1", &ok(), T0)), T0));
        assert_eq!(restart_old(&retiring, T0), Err(Refused::NotNow(MoveState::Retiring)), "never once retirement began");
        // retire: a held move finished by hand
        let ret = to(retire(&restarted(&held), T0 + 5));
        assert_eq!((ret.state, ret.command), (MoveState::Retiring, Some(Act::Retire(Mark::Migrated))));
        assert_eq!(retire(&open_move(), T0), Err(Refused::NotNow(MoveState::Open)));
        // withdraw: out, and a roster leaves it out
        let w = to(withdraw(&held, WHY, T0 + 6));
        assert_eq!((w.state, w.by_staff, w.command), (MoveState::Withdrawn, true, None));
        assert_eq!(withdraw(&w, WHY, T0), Ok(None), "replay");
        assert_eq!(relisted(&restarted(&w), "user_1", true, T0), None);
        assert_eq!(withdraw(&staging(), WHY, T0), Err(Refused::NotNow(MoveState::Staging)), "in flight: restart it first");
    }

    /// Goal: staff's retry never starts a second import into an agent
    /// (fragment#1393's review). The sequence: A imported into the agent and
    /// waits for staff's retire; B bound to the same agent (a row an older
    /// release wrote, or one restart-old freed) and importing; then staff
    /// retry A. Invalid: that retry (phase 1, staged again), and a held
    /// phase 2 import's retry into its kept stage: 409, A as it was.
    /// Valid: the same retries with the agent free; a retry that only
    /// retires; an archive staged again, which no Yes bound to an agent.
    #[test]
    fn a_retry_never_imports_into_an_agent_another_move_is_bound_to() {
        let a = to(done(&to(open(&importing(), AGENT, "prj_1.p1.1")), AGENT, "prj_1.p1.1", &ok(), T0 + 100));
        assert!(a.awaits_retire());
        let b = to(yes(&Move::listed("prj_2", "user_1", true, T0), AGENT, T0 + 200));
        let b = to(report(&b, &report_on(&b, 1, "stopped"), T0 + 201));
        let b = to(report(&b, &report_on(&b, 2, staged_event()), T0 + 202));
        assert_eq!((b.state, b.agent.as_deref()), (MoveState::Importing, Some(AGENT)));
        assert_eq!(retry_into(&restarted(&a), true, T0 + 300), Err(Refused::RetryTaken), "A staged again beside B");
        let again = to(retry_into(&a, false, T0 + 300));
        assert_eq!((again.state, again.attempt, again.agent.as_deref()), (MoveState::Asked, 2, Some(AGENT)), "the agent free");
        // a retirement held for staff retires again, whatever its agent took in since
        let held = tick(&to(retire(&a, T0 + 400)), T0 + 400 + RETIRE_MS).expect("its day").to;
        assert_eq!((held.state, held.held_from), (MoveState::Held, Some(MoveState::Retiring)));
        assert_eq!(to(retry_into(&held, true, T0 + 500)).state, MoveState::Retiring);
        // phase 2: an archive staged again (no agent); a held late import's kept stage
        let cut = T0;
        let p2 = cutoff(&Move::listed("o", "u", true, T0), cut, cut).unwrap().to;
        let stalled = Move { state: MoveState::Held, held_from: Some(MoveState::Archiving), reason: Some(HeldReason::StageFailed), ..p2.clone() };
        assert_eq!(to(retry_into(&stalled, true, cut + 1)).state, MoveState::Archiving, "an archive, bound to no agent, staged again");
        let s = to(report(&p2, &report_on(&p2, 1, "stopped"), cut + 1));
        let st = to(report(&s, &report_on(&s, 2, staged_event()), cut + 2));
        let ar = to(report(&st, &report_on(&st, 1, "retired"), cut + 3));
        let failed = StageDone { ok: false, report_sha256: None, why: Some("x".into()) };
        let f = to(done(&to(yes(&ar, AGENT, cut + 10)), AGENT, "o.p2.1", &failed, cut + 11));
        assert_eq!(retry_into(&f, true, cut + 12), Err(Refused::RetryTaken), "its kept stage, beside B");
        assert_eq!(to(retry_into(&f, false, cut + 12)).state, MoveState::Importing);
    }

    #[test]
    fn a_roster_withdraws_the_unasked_and_lists_them_again() {
        let m = open_move();
        let w = withdrawn(&m, T0).expect("withdrawn").to;
        assert_eq!((w.state, w.by_staff), (MoveState::Withdrawn, false));
        assert_eq!(withdrawn(&w, T0), None, "replay");
        assert_eq!(withdrawn(&staging(), T0), None, "in flight: untouched");
        assert_eq!(relisted(&restarted(&w), "user_1", true, T0).expect("again").to.state, MoveState::Open);
        assert_eq!(relisted(&w, "user_1", false, T0).expect("again").to.state, MoveState::Listed);
        assert_eq!(relisted(&m, "user_1", true, T0), None, "only a withdrawn one");
        // a restart pending stays through it, so the old agent still restarts
        let mut pending = open_move();
        pending.command = Some(Act::Restart);
        assert_eq!(withdrawn(&pending, T0).unwrap().to.command, Some(Act::Restart));
    }

    /// The will-not-move list: staff withdraw an old agent no roster has
    /// listed yet; a roster that lists it then fills in its person and
    /// leaves it withdrawn, offered to no one, the cutoff passing it by.
    #[test]
    fn staff_withdraw_ahead_of_the_roster_and_it_stays_out() {
        let w = to(withdraw(&Move::unlisted("prj_9", T0), WHY, T0));
        assert_eq!((w.state, w.by_staff, w.why.as_deref(), w.dropped, w.rostered()), (MoveState::Withdrawn, true, Some(WHY), true, false));
        assert_eq!(w.command(), None, "the mover is told nothing");
        let w = restarted(&w);
        // a roster lists it: its person filled in, still withdrawn
        let listed = relisted(&w, "user_9", true, T0 + 1).expect("its person filled in").to;
        assert_eq!((listed.state, listed.by_staff, listed.workos_id.as_str(), listed.dropped, listed.why.as_deref()), (MoveState::Withdrawn, true, "user_9", false, Some(WHY)));
        assert_eq!(relisted(&listed, "user_9", true, T0 + 2), None, "replay");
        assert_eq!(bind(&listed, T0 + 2), None, "never offered");
        // the person's answers and the cutoff pass it by
        for answer in [later(&listed, T0), never(&listed, T0), ask_again(&listed, T0), yes(&listed, AGENT, T0)] {
            assert_eq!(answer, Err(Refused::NotNow(MoveState::Withdrawn)));
        }
        assert_eq!(cutoff(&listed, T0, T0 + 3), None, "never archived");
        // a roster that drops it, and one that lists it again: withdrawn throughout
        let dropped = withdrawn(&restarted(&listed), T0 + 4).expect("dropped").to;
        assert_eq!((dropped.state, dropped.by_staff, dropped.dropped), (MoveState::Withdrawn, true, true));
        assert_eq!(withdrawn(&dropped, T0 + 5), None, "replay");
        let back = relisted(&dropped, "user_9", false, T0 + 6).expect("listed again").to;
        assert_eq!((back.state, back.by_staff, back.dropped, back.workos_id.as_str()), (MoveState::Withdrawn, true, false, "user_9"));
        // listed again under another person: theirs, still withdrawn
        let other = relisted(&dropped, "user_other", false, T0 + 6).expect("listed again").to;
        assert_eq!((other.state, other.by_staff, other.workos_id.as_str()), (MoveState::Withdrawn, true, "user_other"));
        assert_eq!(reowned(&dropped, "user_other", true, false, T0 + 6), None, "dropped: relisted's");
    }

    /// Goal: staff's withdrawal keeps an offer from everyone, but not whose
    /// it is: a roster that names it under another person while it waits
    /// makes it theirs, so taking the withdrawal back offers it to them,
    /// never to the person the roster no longer names. Replay: the same
    /// roster row again changes nothing. Invalid: one whose move began stays
    /// its person's, under any roster.
    #[test]
    fn staffs_withdrawn_offer_follows_its_roster_row() {
        let w = to(withdraw(&open_move(), WHY, T0));
        let theirs = reowned(&w, "user_new", false, false, T0 + 1).expect("theirs now").to;
        assert_eq!((theirs.state, theirs.by_staff, theirs.why.as_deref(), theirs.workos_id.as_str(), theirs.since_ms), (MoveState::Withdrawn, true, Some(WHY), "user_new", w.since_ms), "withdrawn still");
        assert_eq!(reowned(&theirs, "user_new", false, false, T0 + 2), None, "replay");
        assert_eq!(bind(&theirs, T0 + 2), None, "still offered to no one");
        let back = to(include(&theirs, true, T0 + 3));
        assert_eq!((back.state, back.workos_id.as_str()), (MoveState::Open, "user_new"), "offered to whom the roster names last");
        // begun (a Yes, then held), withdrawn by staff: its person's
        let asked = to(yes(&open_move(), AGENT, T0));
        let held = tick(&restarted(&asked), T0 + STOP_MS).expect("the mover down").to;
        let begun = to(withdraw(&held, WHY, T0 + STOP_MS));
        assert!(begun.begun());
        assert_eq!(reowned(&begun, "user_new", true, false, T0 + STOP_MS + 1), None);
        let dropped = withdrawn(&begun, T0 + STOP_MS + 1).expect("dropped").to;
        assert_eq!(relisted(&dropped, "user_new", true, T0 + STOP_MS + 2).expect("listed again").to.workos_id, begun.workos_id);
    }

    /// Goal: whose an old agent is stays the roster's word until its files
    /// reach its person's agent (a box's IT corrects an address in its
    /// list). Valid: one listed, open, later or never under one person,
    /// named under another, is theirs, open if they are known here, else
    /// listed, asked afresh; one a roster withdrew, listed again under
    /// another, is theirs. Replay: the same row again changes nothing.
    /// Invalid: importing, done, or withdrawn by staff, it stays whose it
    /// was (a Yes not yet importing: `a_list_moves_what_no_one_has_yet`).
    #[test]
    fn an_unasked_offer_follows_its_roster_row() {
        let open = open_move();
        assert!(!open.workos_id.is_empty() && open.workos_id != "user_new");
        let theirs = reowned(&open, "user_new", true, false, T0 + 1).expect("theirs now").to;
        assert_eq!((theirs.state, theirs.workos_id.as_str(), theirs.since_ms), (MoveState::Open, "user_new", T0 + 1));
        assert_eq!(reowned(&theirs, "user_new", true, false, T0 + 2), None, "replay");
        assert_eq!(reowned(&open, "user_new", false, false, T0 + 1).expect("not known here").to.state, MoveState::Listed);
        for unasked in [to(later(&open, T0)), to(never(&open, T0))] {
            let moved = reowned(&unasked, "user_new", true, false, T0 + 1).expect("theirs now").to;
            assert_eq!((moved.state, moved.workos_id.as_str()), (MoveState::Open, "user_new"), "the last person's answer goes with it");
            assert_eq!(moved.deadline(), None, "nothing asks again on the last person's clock");
        }
        let importing = to(yes(&open, AGENT, T0)).importing(AGENT.into(), T0, T0).to;
        assert_eq!(reowned(&importing, "user_new", true, false, T0 + 1), None, "its import began: its person's");
        assert_eq!(reowned(&Move::unlisted("prj_9", T0), "user_new", true, false, T0), None, "no person yet: the roster's listing fills it in");
        // the roster's own withdrawal, listed again under another person
        let w = withdrawn(&open, T0 + 1).expect("withdrawn").to;
        let back = relisted(&w, "user_new", true, T0 + 2).expect("listed again").to;
        assert_eq!((back.state, back.workos_id.as_str()), (MoveState::Open, "user_new"));
        assert_eq!(reowned(&w, "user_new", true, false, T0 + 2), None, "withdrawn: relisted's");
    }

    /// Goal: a box's IT keep whose each agent is, in their list, and the
    /// move follows it wherever nothing of it is in anyone's agent yet.
    /// Valid: a Yes whose person the list now names by a new address of
    /// theirs takes that address, as it was otherwise; a Yes the list gives
    /// to someone else before its import began is theirs, its old agent
    /// given back as restart-old would; an archive the cutoff made, no Yes
    /// yet, is whoever the list names now, archived still. Invalid: once
    /// its import began, a Yes the list gives to someone else, or to no one
    /// known here, stays its person's, kept, and only staff's restart-old
    /// offers it to the one the list names (then it is unasked: theirs at
    /// the next roster). Replay: the same row again changes nothing.
    #[test]
    fn a_list_moves_what_no_one_has_yet() {
        let asked = to(yes(&open_move(), AGENT, T0));
        // their own new address
        let renamed = reowned(&asked, "mail_new", true, true, T0 + 1).expect("their new address").to;
        assert_eq!(renamed, Move { workos_id: "mail_new".into(), ..asked.clone() }, "the address alone: its state, clock and agent as they were");
        assert_eq!(reowned(&renamed, "mail_new", true, true, T0 + 2), None, "replay");
        assert!(!kept(&renamed, true));
        // someone else's, or no one's yet, before its files reached its
        // agent: it follows the list, its Yes given back as staff's
        // restart_old would
        let staging = Move { state: MoveState::Staging, ..asked.clone() };
        let held = staging.held(HeldReason::StageFailed, T0);
        for begun in [&asked, &staging, &held] {
            assert!(!begun.imported() && kept(begun, false), "{:?}", begun.state);
            for (bound, state) in [(true, MoveState::Open), (false, MoveState::Listed)] {
                let back = to(restart_old(begun, T0 + 1));
                let s = reowned(begun, "mail_other", bound, false, T0 + 1).expect("the list's address");
                assert_eq!(s.to, Move { workos_id: "mail_other".into(), ..back.moved(state, T0 + 1) }, "{:?}", begun.state);
                assert_eq!((s.to.agent.clone(), s.to.command), (None, Some(Act::Restart)), "the old agent given back");
                assert!(!kept(&s.to, false), "nothing kept: it is the row's");
                assert_eq!(reowned(&s.to, "mail_other", bound, false, T0 + 2), None, "replay");
            }
        }
        // once its import began, it stays its person's, and the roster is
        // told: a held import tried again, or a good one waiting for its
        // retire, stages again (asked), its files in its agent all the same
        let importing = asked.importing(AGENT.into(), T0 + 1, T0 + 1).to;
        let waits = Move { state: MoveState::Retiring, command: None, ..importing.clone() };
        let moved = Move { state: MoveState::Moved, command: None, ..importing.clone() };
        let restaged = to(retry(&importing.held(HeldReason::ImportFailed, T0 + 2), T0 + 3));
        let redone = to(retry(&waits, T0 + 3));
        assert_eq!((restaged.state, redone.state), (MoveState::Asked, MoveState::Asked), "tried again from a new stage");
        assert!(!asked.imported() && !Move { state: MoveState::Importing, ..asked.clone() }.imported(), "its state alone never says its files arrived");
        for imported in [importing.clone(), waits, moved, importing.held(HeldReason::ImportFailed, T0), restaged.clone(), Move { state: MoveState::Staging, ..restaged }, redone] {
            assert!(imported.imported(), "{:?}", imported.state);
            for bound in [true, false] {
                assert_eq!(reowned(&imported, "mail_other", bound, false, T0 + 1), None, "{:?}: theirs", imported.state);
            }
            assert!(kept(&imported, false), "{:?}: the roster is told it stays theirs", imported.state);
        }
        assert!(!kept(&open_move(), false), "nothing is kept that no one said Yes to");
        // staff offer an imported one again: unasked, it follows the list
        let again = to(restart_old(&importing, T0 + 2));
        assert!(!again.said_yes() && !again.imported() && !kept(&again, false), "its Yes given back, and what arrived with it");
        let theirs = reowned(&again, "mail_other", true, false, T0 + 3).expect("theirs now").to;
        assert_eq!((theirs.state, theirs.workos_id.as_str()), (MoveState::Open, "mail_other"));
        // an archive no one said Yes to: whoever the list names now
        let cut = T0 + DAY_MS;
        let archiving = cutoff(&Move::listed("o", "mail_nobody", false, T0), cut, cut).expect("archiving").to;
        let archived = Move { state: MoveState::Archived, staged_ms: Some(cut), expires_ms: Some(cut + ARCHIVE_KEEP_MS), ..archiving.clone() };
        for a in [archiving, archived] {
            let moved = reowned(&a, "mail_new", false, false, cut + 1).expect("the list's address").to;
            assert_eq!(moved, Move { workos_id: "mail_new".into(), ..a.clone() }, "{:?}: the address alone", a.state);
            assert_eq!(reowned(&moved, "mail_new", true, false, cut + 2), None, "replay");
            assert!(!kept(&moved, false));
        }
        // its Yes made it theirs
        let late = Move { state: MoveState::Importing, agent: Some(AGENT.into()), arrived: true, ..cutoff(&Move::listed("o", "mail_a", true, T0), cut, cut).unwrap().to };
        assert_eq!(reowned(&late, "mail_new", true, false, cut + 1), None);
        assert!(kept(&late, false));
    }

    /// Goal: step 8 marks each move whose files reached its Yes's agent
    /// before it (`arrived`): an import begun, ended or held, and one tried
    /// again from a new stage (an agent, and an import so far). Not one
    /// whose Yes is not importing yet, nor one staff restarted (no agent),
    /// nor an unasked one. Read back as the cell reads it: `imported`.
    #[test]
    fn step_8_marks_what_arrived_before_it() {
        use crate::migrate::{self, host::Lite, Db, MIGRATIONS};
        let db = Lite::new();
        let seven = migrate::Class { steps: &MIGRATIONS.steps[..7], ..MIGRATIONS };
        assert!(db.transaction(|db| migrate::migrate(db, &seven, 0)).is_ok());
        let rows = [
            ("importing", "importing", "NULL", "'a'", 1, true),
            ("held_import", "held", "'importing'", "'a'", 1, true),
            ("retiring", "retiring", "NULL", "'a'", 1, true),
            ("moved", "moved", "NULL", "'a'", 1, true),
            ("retried", "asked", "NULL", "'a'", 1, true),
            ("retried_staging", "staging", "NULL", "'a'", 1, true),
            ("retried_held", "held", "'staging'", "'a'", 1, true),
            ("asked", "asked", "NULL", "'a'", 0, false),
            ("held_stage", "held", "'staging'", "'a'", 0, false),
            ("restarted", "open", "NULL", "NULL", 1, false),
            ("listed", "listed", "NULL", "NULL", 0, false),
        ];
        for (old, state, held_from, agent, generation, _) in rows {
            db.harness(&format!("INSERT INTO moves (old, workos_id, state, held_from, phase, attempt, agent, seq, since_ms, routines, opened, by_staff, offer, generation) VALUES ('{old}', 'mail_x', '{state}', {held_from}, 'p1', 1, {agent}, 0, 0, 0, 0, 0, '{{}}', {generation})"));
        }
        assert!(db.transaction(|db| migrate::migrate(db, &MIGRATIONS, 0)).is_ok());
        for (old, .., arrived) in rows {
            let m = Move::read(&db.rows(&format!("SELECT * FROM moves WHERE old = '{old}'")).expect("moves read")[0]).expect("a move");
            assert_eq!(m.imported(), arrived, "{old}");
        }
        assert!(matches!(db.transaction(|db| migrate::migrate(db, &MIGRATIONS, 0)), Ok(migrate::Ran::Current { .. })), "replay: nothing runs again");
    }

    /// Goal: an email's new holder is asked afresh: its last holder's Not
    /// now or Never opens, nothing else moves. Replay: open, nothing.
    #[test]
    fn an_emails_new_holder_is_asked_afresh() {
        let open = open_move();
        for answered in [to(later(&open, T0)), to(never(&open, T0))] {
            let theirs = passed(&answered, T0 + 1).expect("asked afresh").to;
            assert_eq!((theirs.state, theirs.since_ms, theirs.deadline(), theirs.workos_id.as_str()), (MoveState::Open, T0 + 1, None, open.workos_id.as_str()));
            assert_eq!(passed(&theirs, T0 + 2), None, "replay");
        }
        let asked = to(yes(&open, AGENT, T0));
        let w = to(withdraw(&open, WHY, T0));
        for stays in [Move::listed("prj_1", "user_1", false, T0), asked, w] {
            assert_eq!(passed(&stays, T0 + 1), None, "{:?}", stays.state);
        }
    }

    /// Goal: a box's people are found by their email, as the registry keeps
    /// it: the same key however it is written, another for another email,
    /// of the old ids' alphabet, never naming the email; no `@` inside, no
    /// key. Replay: the same key each time.
    #[test]
    fn an_email_has_one_key() {
        let key = email_key("Ann@Example.com").expect("an email");
        assert_eq!(email_key(" ann@example.com\n").as_deref(), Some(key.as_str()), "as the registry keeps it");
        assert_eq!(email_key("ann@example.com").as_deref(), Some(key.as_str()), "replay");
        assert_ne!(email_key("bob@example.com"), Some(key.clone()));
        assert!(key.starts_with("mail_") && key.len() == 37 && fragment_proto::migrations::valid_old(&key) && !key.contains("ann"), "{key}");
        for none in ["", "ann", "@example.com", "ann@", "  @ "] {
            assert_eq!(email_key(none), None, "{none:?}");
        }
        assert_eq!(email_key(&format!("{}@example.com", "a".repeat(TEXT_MAX_BYTES))), None, "past a roster's text");
    }

    /// `include` takes back staff's withdrawal alone: offered again (open
    /// for a person here, else listed); a row withdrawn ahead of any roster
    /// forgotten; one a roster dropped left withdrawn, the roster's.
    #[test]
    fn include_takes_back_staffs_withdrawal_alone() {
        // ahead of any roster: forgotten
        let ahead = to(withdraw(&Move::unlisted("prj_9", T0), WHY, T0));
        let gone = include(&restarted(&ahead), false, T0 + 1).expect("taken").expect("a change");
        assert_eq!(gone.effects, vec![Effect::Forget]);
        // listed, open, said Never, its old agent given back: open for a person here, else listed
        let never_m = to(never(&open_move(), T0));
        let restarting = restart_old(&staging(), T0).unwrap().unwrap().to;
        let given_back = to(report(&restarting, &report_on(&restarting, 1, "restarted"), T0));
        for from in [Move::listed("prj_1", "user_1", false, T0), open_move(), never_m, given_back] {
            let w = to(withdraw(&from, WHY, T0 + 1));
            for (bound, state) in [(true, MoveState::Open), (false, MoveState::Listed)] {
                let back = to(include(&restarted(&w), bound, T0 + 2));
                assert_eq!((back.state, back.by_staff, back.why.as_deref(), back.since_ms), (state, false, None, T0 + 2), "from {:?}", from.state);
                assert_eq!(include(&back, bound, T0 + 3), Ok(None), "replay");
            }
        }
        // a roster dropped it, before staff's withdrawal or after: withdrawn still, the roster's
        let roster_first = to(withdraw(&withdrawn(&open_move(), T0).unwrap().to, WHY, T0 + 1));
        let staff_first = withdrawn(&to(withdraw(&open_move(), WHY, T0)), T0 + 1).unwrap().to;
        for w in [roster_first, staff_first] {
            let back = to(include(&restarted(&w), true, T0 + 2));
            assert_eq!((back.state, back.by_staff, back.why.as_deref()), (MoveState::Withdrawn, false, None));
            assert_eq!(include(&back, true, T0 + 3), Ok(None), "the roster's withdrawal is not staff's to take back");
            // and a roster that lists it offers it again
            assert_eq!(relisted(&back, "user_1", true, T0 + 4).expect("again").to.state, MoveState::Open);
        }
        // nothing to take back: in flight, or never withdrawn
        assert_eq!(include(&staging(), true, T0), Ok(None));
        assert_eq!(include(&open_move(), true, T0), Ok(None));
    }

    #[test]
    fn a_withdrawal_says_why_in_bounds() {
        let m = open_move();
        for bad in ["", "   ", &"x".repeat(WHY_MAX_BYTES + 1)] {
            assert_eq!(withdraw(&m, bad, T0), Err(Refused::Why), "{bad:?}");
        }
        let longest = "y".repeat(WHY_MAX_BYTES);
        assert_eq!(to(withdraw(&m, &longest, T0)).why, Some(longest));
        let w = to(withdraw(&m, "  trimmed  ", T0));
        assert_eq!(w.why.as_deref(), Some("trimmed"));
        // the same why again changes nothing; a new one replaces it
        assert_eq!(withdraw(&w, "trimmed", T0 + 1), Ok(None), "replay");
        let again = to(withdraw(&w, "another reason", T0 + 2));
        assert_eq!((again.why.as_deref(), again.since_ms), (Some("another reason"), T0));
        assert_eq!(withdraw(&staging(), "", T0), Err(Refused::Why), "a why is checked first");
    }

    /// A restart pending (staff gave the old agent back) survives staff's
    /// withdrawal: the old agent still starts again.
    #[test]
    fn staffs_withdrawal_keeps_a_restart_pending() {
        let back = restart_old(&staging(), T0 + 2).unwrap().unwrap().to;
        let w = to(withdraw(&back, WHY, T0 + 3));
        assert_eq!((w.state, w.command), (MoveState::Withdrawn, Some(Act::Restart)));
        assert_eq!(w.command_id().as_deref(), Some("prj_1:1:restart"));
    }

    #[test]
    fn phase_two_archives_the_unasked_then_expires_them() {
        let cut = T0 + 1000;
        let m = Move::listed("prj_1", "user_1", false, T0);
        assert_eq!(cutoff(&m, cut, cut - 1), None, "not yet");
        assert_eq!(cutoff(&staging(), cut, cut), None, "asked: untouched");
        let a = cutoff(&m, cut, cut).expect("archiving").to;
        assert_eq!((a.state, a.phase, a.attempt, a.expires_ms), (MoveState::Archiving, Phase::P2, 1, Some(cut + ARCHIVE_KEEP_MS)));
        assert_eq!(a.command().and_then(|c| c.stage), Some("prj_1.p2.1".into()));
        assert_eq!(a.deadline(), Some(cut + STOP_MS));
        // stopped, staged: retired next, as archived
        let s = to(report(&a, &report_on(&a, 1, "stopped"), cut + 1));
        let st = to(report(&restarted(&s), &report_on(&s, 2, staged_event()), cut + 2));
        assert_eq!((st.state, st.command, st.staged_ms), (MoveState::Archiving, Some(Act::Retire(Mark::Archived)), Some(cut + 2)));
        assert_eq!(st.command_id().as_deref(), Some("prj_1:1:retire_archived"));
        let ar = to(report(&st, &report_on(&st, 1, "retired"), cut + 3));
        assert_eq!((ar.state, ar.deadline()), (MoveState::Archived, Some(cut + ARCHIVE_KEEP_MS)), "kept 90 days, not 14");
        // its 90 days: expired, swept
        let e = tick(&restarted(&ar), cut + ARCHIVE_KEEP_MS).expect("due");
        assert_eq!(e.to.state, MoveState::Expired);
        assert_eq!(e.effects, vec![Effect::Sweep { prefix: "p2/prj_1/1/".into() }]);
        assert_eq!(yes(&e.to, AGENT, cut), Err(Refused::NotNow(MoveState::Expired)));
        // a late Yes before then imports the kept stage; staff then retire it as migrated
        let late = yes(&ar, AGENT, cut + 10).unwrap().unwrap();
        assert_eq!(late.effects, vec![Effect::Routine { agent: AGENT.into(), stage: "prj_1.p2.1".into() }]);
        let d = done(&late.to, AGENT, "prj_1.p2.1", &ok(), cut + 11).unwrap().unwrap();
        assert_eq!((d.to.state, d.to.command), (MoveState::Retiring, None), "staff's word first");
        assert_eq!(d.effects, vec![], "kept to its expiry");
        assert_eq!(to(retire(&d.to, cut + 12)).command, Some(Act::Retire(Mark::Migrated)));
    }

    /// Phase 2's two retirements are two commands: as archived at the
    /// cutoff, then as migrated after a late import. A mover that keys its
    /// work by the id does both, the second not answered from the first's
    /// receipt.
    #[test]
    fn a_late_import_retires_under_a_command_of_its_own() {
        let cut = T0;
        let a = cutoff(&Move::listed("o", "u", true, T0), cut, cut).unwrap().to;
        let s = to(report(&a, &report_on(&a, 1, "stopped"), cut + 1));
        let st = to(report(&restarted(&s), &report_on(&s, 2, staged_event()), cut + 2));
        let archived = st.command_id().expect("retired as archived");
        let ar = to(report(&st, &report_on(&st, 1, "retired"), cut + 3));
        let late = to(yes(&ar, AGENT, cut + 10));
        let d = to(retire(&to(done(&late, AGENT, "o.p2.1", &ok(), cut + 11)), cut + 11));
        let migrated = d.command_id().expect("retired as migrated");
        assert_ne!(archived, migrated, "two retirements, two commands");
        // the archive's receipt again is stale: it changes nothing
        assert_eq!(report(&d, &Report { command: archived, ..report_on(&d, 1, "retired") }, cut + 12), Err(Refused::Stale));
    }

    /// A phase 2 stage is the only copy left (its old agent is retired), so
    /// it is kept until its expiry whatever its import does: a failed
    /// import keeps it for staff's retry; held past its expiry, it goes,
    /// and a retry is refused. Its person is told nothing is lost only
    /// while it is kept.
    #[test]
    fn a_failed_late_import_keeps_its_stage_until_it_expires() {
        let cut = T0;
        let a = cutoff(&Move::listed("o", "u", true, T0), cut, cut).unwrap().to;
        let s = to(report(&a, &report_on(&a, 1, "stopped"), cut + 1));
        let st = to(report(&restarted(&s), &report_on(&s, 2, staged_event()), cut + 2));
        let ar = to(report(&st, &report_on(&st, 1, "retired"), cut + 3));
        let late = to(yes(&ar, AGENT, cut + 10));
        let failed = StageDone { ok: false, report_sha256: None, why: Some("x".into()) };
        let f = done(&late, AGENT, "o.p2.1", &failed, cut + 11).unwrap().unwrap();
        assert_eq!((f.to.state, f.to.reason), (MoveState::Held, Some(HeldReason::ImportFailed)));
        assert_eq!((f.effects.as_slice(), f.to.deadline()), (&[][..], Some(cut + ARCHIVE_KEEP_MS)), "kept, to its expiry");
        assert_eq!(said(&f.to, "Ada"), "Paused, with nothing lost: someone from Finite will look at it and be in touch.", "its stage kept");
        let again = to(retry(&f.to, cut + 12));
        assert_eq!((again.state, again.stage().as_deref()), (MoveState::Importing, Some("o.p2.1")));
        let gone = tick(&f.to, cut + ARCHIVE_KEEP_MS).expect("its expiry");
        assert_eq!(gone.effects, vec![Effect::Sweep { prefix: "p2/o/1/".into() }]);
        assert_eq!((gone.to.state, gone.to.deadline()), (MoveState::Held, None));
        assert!(matches!(retry(&gone.to, cut + ARCHIVE_KEEP_MS + 1), Err(Refused::Unfit(_))), "nothing left to import");
        assert_eq!(said(&gone.to, "Ada"), "Paused: someone from Finite will look at it and be in touch.", "its stage gone: no promise");
    }

    /// Past the cutoff, the alarm wakes for it only while there is room to
    /// archive: with every slot taken, an archiving move's own deadline
    /// wakes it, not the past cutoff again at once.
    /// A phase 2 stage goes at its expiry alone, however its move ends: a
    /// good import, or staff's retire or withdrawal after a failed one.
    #[test]
    fn a_phase_two_stage_is_kept_to_its_expiry_however_its_move_ends() {
        let cut = T0;
        let expiry = cut + ARCHIVE_KEEP_MS;
        let a = cutoff(&Move::listed("o", "u", true, T0), cut, cut).unwrap().to;
        let s = to(report(&a, &report_on(&a, 1, "stopped"), cut + 1));
        let st = to(report(&restarted(&s), &report_on(&s, 2, staged_event()), cut + 2));
        let ar = to(report(&st, &report_on(&st, 1, "retired"), cut + 3));
        let late = to(yes(&ar, AGENT, cut + 10));
        // done well, then retired as migrated on staff's word: its stage kept
        let d = done(&late, AGENT, "o.p2.1", &ok(), cut + 11).unwrap().unwrap();
        assert_eq!((d.effects.as_slice(), d.to.staged_ms), (&[][..], Some(cut + 2)), "kept after a good import");
        assert_eq!(d.to.deadline(), Some(expiry), "waiting for staff: only its expiry");
        let r = to(retire(&d.to, cut + 12));
        let m = to(report(&r, &report_on(&r, 1, "retired"), cut + 12));
        assert_eq!((m.state, m.deadline()), (MoveState::Moved, Some(expiry)), "moved, its stage kept to its expiry");
        assert_eq!(tick(&m, expiry - 1), None);
        let gone = tick(&m, expiry).expect("its expiry");
        assert_eq!(gone.effects, vec![Effect::Sweep { prefix: "p2/o/1/".into() }]);
        assert_eq!((gone.to.state, gone.to.deadline()), (MoveState::Moved, None));
        // a failed import held: staff's retire or withdrawal keeps it too
        let failed = StageDone { ok: false, report_sha256: None, why: Some("x".into()) };
        let held = to(done(&late, AGENT, "o.p2.1", &failed, cut + 11));
        let retired = retire(&held, cut + 12).unwrap().unwrap();
        assert_eq!((retired.effects.as_slice(), retired.to.staged_ms), (&[][..], Some(cut + 2)), "kept after staff's retire");
        let withdrawn = withdraw(&held, WHY, cut + 12).unwrap().unwrap();
        assert_eq!((withdrawn.effects.as_slice(), withdrawn.to.deadline()), (&[][..], Some(expiry)), "kept after staff's withdrawal");
        assert_eq!(tick(&withdrawn.to, expiry).expect("its expiry").effects, vec![Effect::Sweep { prefix: "p2/o/1/".into() }]);
        // and staff's include leaves it so: its old agent is retired, its
        // stage the only copy (an offer's Yes would stage it afresh)
        assert_eq!(include(&restarted(&withdrawn.to), true, cut + 13), Err(Refused::Begun));
    }

    /// A move withdrawn after its person said Yes (held), or once the cutoff
    /// took it, is not offered again by `include`: its old agent may be
    /// stopped or retired, and a Yes would stage it afresh.
    #[test]
    fn include_refuses_a_move_whose_old_agent_was_stopped() {
        let held = tick(&to(yes(&open_move(), AGENT, T0)), T0 + STOP_MS).unwrap().to;
        let w = to(withdraw(&held, WHY, T0 + 1));
        assert_eq!(include(&restarted(&w), true, T0 + 2), Err(Refused::Begun));
        let cut = T0 + 10;
        let archiving = cutoff(&open_move(), cut, cut).unwrap().to;
        // never stopped, attempt after attempt: held, archive_failed
        let mut held_archive = archiving;
        while held_archive.state != MoveState::Held {
            held_archive = tick(&held_archive, held_archive.deadline().unwrap()).unwrap().to;
        }
        let at = held_archive.since_ms;
        let w = to(withdraw(&held_archive, WHY, at + 1));
        assert_eq!(include(&w, false, at + 2), Err(Refused::Begun));
    }

    /// Each routine a stage's imports send has a key of its own: the once
    /// more, and a retry's after it was held, never repeat an earlier key
    /// (the agent's fragment appends a key once, so a repeat never reached
    /// it). Each try of one delivery reads the same key.
    #[test]
    fn a_retried_import_sends_its_routines_under_fresh_keys() {
        let cut = T0;
        let a = cutoff(&Move::listed("o", "u", true, T0), cut, cut).unwrap().to;
        let s = to(report(&a, &report_on(&a, 1, "stopped"), cut + 1));
        let st = to(report(&restarted(&s), &report_on(&s, 2, staged_event()), cut + 2));
        let ar = to(report(&st, &report_on(&st, 1, "retired"), cut + 3));
        let first = to(yes(&ar, AGENT, cut + 10));
        let once_more = tick(&first, first.deadline().unwrap()).expect("due").to;
        let held = tick(&once_more, once_more.deadline().unwrap()).expect("due").to;
        assert_eq!(held.reason, Some(HeldReason::NotOpened));
        let retried = retry(&held, held.since_ms + 1).unwrap().unwrap();
        assert_eq!(retried.effects, vec![Effect::Routine { agent: AGENT.into(), stage: "o.p2.1".into() }]);
        let again = tick(&retried.to, retried.to.deadline().unwrap()).expect("due").to;
        let keys = [&first, &once_more, &retried.to, &again].map(|m| m.routine_key().expect("importing"));
        assert_eq!(keys.iter().collect::<std::collections::HashSet<_>>().len(), 4, "{keys:?}");
        assert_eq!(restarted(&retried.to).routine_key(), retried.to.routine_key(), "one delivery, one key");
    }

    #[test]
    fn past_the_cutoff_with_no_room_the_alarm_waits_for_a_deadline() {
        let (cut, now) = (T0, T0 + 5);
        assert_eq!(next_wake(Some(cut + 99), Some(cut + 10), 1, 0, cut), Some(cut + 10), "before it: the cutoff");
        assert_eq!(next_wake(None, Some(cut), 3, ARCHIVING_MAX - 1, now), Some(cut), "past it, with room: at once");
        assert_eq!(next_wake(Some(now + 60_000), Some(cut), 3, ARCHIVING_MAX, now), Some(now + 60_000), "no room: the next deadline");
        assert_eq!(next_wake(None, Some(cut), 3, ARCHIVING_MAX, now), None, "no room, no deadline: nothing");
        assert_eq!(next_wake(None, Some(cut + 10), 0, 0, cut), None, "nothing unasked: no cutoff");
    }

    /// An archive staged, whose retirement's word never came, is held; staff's
    /// retry asks for the retirement again, its stage kept (the mover may
    /// have retired the old agent and lost its receipt: the stage is the
    /// only copy then), not a new stage of an old agent that may be gone.
    #[test]
    fn a_held_archive_retirement_is_retried_with_its_stage_kept() {
        let cut = T0;
        let a = cutoff(&Move::listed("o", "u", true, T0), cut, cut).unwrap().to;
        let s = to(report(&a, &report_on(&a, 1, "stopped"), cut + 1));
        let st = to(report(&restarted(&s), &report_on(&s, 2, staged_event()), cut + 2));
        let held = tick(&st, st.deadline().unwrap()).expect("its retirement's day").to;
        assert_eq!((held.state, held.reason, held.staged_ms), (MoveState::Held, Some(HeldReason::ArchiveFailed), Some(cut + 2)));
        let r = retry(&held, cut + 10).unwrap().unwrap();
        assert_eq!(r.effects, vec![], "its stage is kept");
        assert_eq!((r.to.state, r.to.attempt, r.to.command, r.to.staged_ms), (MoveState::Archiving, 1, Some(Act::Retire(Mark::Archived)), Some(cut + 2)));
        assert_eq!(r.to.deadline(), Some(cut + 10 + RETIRE_MS), "a day for its word, from the retry");
        // the mover's receipt, again or late, archives it
        let ar = to(report(&r.to, &report_on(&r.to, 1, "retired"), cut + 11));
        assert_eq!(ar.state, MoveState::Archived);
    }

    #[test]
    fn a_failing_archive_is_tried_again_then_held() {
        let cut = T0;
        let a = cutoff(&Move::listed("o", "u", true, T0), cut, cut).unwrap().to;
        let again = tick(&a, a.deadline().unwrap()).expect("due");
        assert_eq!((again.to.state, again.to.attempt, again.to.phase), (MoveState::Archiving, 2, Phase::P2));
        let mut m = again.to;
        m.attempt = ATTEMPTS_MAX;
        let held = tick(&m, m.deadline().unwrap()).expect("due").to;
        assert_eq!((held.state, held.reason), (MoveState::Held, Some(HeldReason::ArchiveFailed)));
        let retried = to(retry(&held, cut + 1));
        assert_eq!((retried.state, retried.phase, retried.attempt), (MoveState::Archiving, Phase::P2, ATTEMPTS_MAX + 1));
    }

    #[test]
    fn a_move_from_an_older_row_reads_with_its_defaults() {
        let row = serde_json::json!({ "old": "o", "workos_id": "u", "state": "open", "phase": "p1", "attempt": 0, "since_ms": 5 });
        assert_eq!(Move::read(&row), Ok(Move::listed("o", "u", true, 5)));
        for bad in [serde_json::json!({ "workos_id": "u", "state": "open", "phase": "p1", "since_ms": 5 }), serde_json::json!({ "old": "o", "workos_id": "u", "state": "lost", "phase": "p1", "since_ms": 5 }), serde_json::json!({ "old": "o", "workos_id": "u", "state": "open", "phase": "p1", "since_ms": 5, "command": "explode" })] {
            assert!(Move::read(&bad).is_err(), "{bad}");
        }
    }

    /// A move's command, as the mailbox answers it, for each act; and a
    /// report lacking a field its event needs is refused, changing nothing.
    #[test]
    fn commands_are_flat_and_reports_need_their_fields() {
        let mut m = to(yes(&open_move(), AGENT, T0));
        let c = m.command().unwrap();
        assert_eq!((c.id.as_str(), c.kind, c.stage.as_deref(), c.mark), ("prj_1:1:stop_and_stage", CommandKind::StopAndStage, Some("prj_1.p1.1"), None));
        m.command = Some(Act::Retire(Mark::Archived));
        let c = restarted(&m).command().unwrap();
        assert_eq!((c.id.as_str(), c.kind, c.phase, c.stage, c.mark), ("prj_1:1:retire_archived", CommandKind::Retire, None, None, Some(Mark::Archived)));
        m.command = Some(Act::Restart);
        assert_eq!(restarted(&m).command().map(|c| (c.kind, c.mark)), Some((CommandKind::Restart, None)));
        m.command = None;
        assert_eq!(m.command(), None);
        // a staged report needs its manifest's hash, bytes and files
        let s = staging();
        let mut r = report_on(&s, 2, "staged");
        r.manifest_sha256 = None;
        assert!(matches!(report(&s, &r, T0), Err(Refused::Unfit(_))));
        let mut r = report_on(&s, 2, "progress");
        r.files = None;
        assert!(matches!(report(&s, &r, T0), Err(Refused::Unfit(_))));
        let mut r = report_on(&s, 2, "failed");
        r.why = None;
        assert!(matches!(report(&s, &r, T0), Err(Refused::Unfit(_))));
    }

    /// The mover uploads only the stage it was told to, while it stages.
    #[test]
    fn the_mover_uploads_only_its_commanded_stage_while_it_stages() {
        let asked = to(yes(&open_move(), AGENT, T0));
        assert_eq!(uploadable(&asked, "prj_1.p1.1"), Err(Refused::NotNow(MoveState::Asked)), "not stopped yet");
        let s = staging();
        assert_eq!(uploadable(&s, "prj_1.p1.1"), Ok(()));
        assert_eq!(uploadable(&restarted(&s), "prj_1.p1.1"), Ok(()), "restart");
        for other in ["prj_1.p1.2", "prj_2.p1.1", "prj_1.p2.1", ""] {
            assert_eq!(uploadable(&s, other), Err(Refused::NotYours), "{other}");
        }
        let i = importing();
        assert_eq!(uploadable(&i, "prj_1.p1.1"), Err(Refused::NotYours), "staged: its command is done");
        assert_eq!(uploadable(&open_move(), "prj_1.p1.1"), Err(Refused::NotYours), "no command at all");
        // phase 2: once stopped
        let a = cutoff(&Move::listed("o", "u", false, T0), T0, T0).unwrap().to;
        assert_eq!(uploadable(&a, "o.p2.1"), Err(Refused::NotNow(MoveState::Archiving)));
        let st = to(report(&a, &report_on(&a, 1, "stopped"), T0 + 1));
        assert_eq!(uploadable(&st, "o.p2.1"), Ok(()));
    }

    /// Goal: an open move asks its person in the server's words, alone over
    /// everything (must-answer), as their agent's upgrade, with its three
    /// answers: Upgrade opens the page, Not now and Never post to the
    /// person's own routes; its picture is read through the platform, and a
    /// nameless agent is still asked. It promises no free month: the move's
    /// seat has no end (Paul, 2026-11-19).
    #[test]
    fn an_offer_asks_in_words_with_its_answers() {
        let n = offer("prj_1", " Ada ", true, "https://chat.test/move");
        assert_eq!((n.id.as_str(), n.kind.as_str(), n.level, n.must_answer), ("move:prj_1", "move_offer", NoticeLevel::Info, true));
        assert_eq!(
            (n.title.as_str(), n.text.as_deref()),
            ("Ada's upgrade is ready", Some("Its memories, chats, and supported files and skills come with it, to a more secure home with a fresh key."))
        );
        let words = format!("{} {}", n.title, n.text.as_deref().unwrap_or_default()).to_lowercase();
        assert!(!words.contains("month") && !words.contains("free"), "no free month: {words}");
        let acts: Vec<(&str, Option<&str>, Option<&str>)> = n.actions.iter().map(|a| (a.label.as_str(), a.open.as_deref(), a.post.as_deref())).collect();
        assert_eq!(
            acts,
            vec![("Upgrade Ada", Some("https://chat.test/move"), None), ("Not now", None, Some("/api/migrations/offers/prj_1/later")), ("Never", None, Some("/api/migrations/offers/prj_1/never"))]
        );
        assert!(n.actions.iter().all(|a| a.body.is_none()), "each posts {{}}");
        assert_eq!(n.image.as_deref(), Some("/api/migrations/offers/prj_1/picture"));
        let bare = offer("prj_2", "  ", false, "https://chat.test/move");
        assert_eq!((bare.title.as_str(), bare.actions[0].label.as_str(), bare.image), ("Your agent's upgrade is ready", "Upgrade your agent", None));
    }

    /// Goal: `/move` says where each move is in plain words, from its state
    /// alone, as an upgrade: ready, pausing, packing up, upgrading,
    /// upgraded, or paused for staff (nothing lost only while its stage is
    /// kept: held before one was made, it says no more than paused).
    #[test]
    fn where_a_move_is_in_words() {
        let open = open_move();
        assert_eq!(said(&open, "Ada"), "Ada's upgrade is ready.");
        assert_eq!(said(&open, " "), "Your agent's upgrade is ready.");
        assert_eq!(said(&to(never(&open, T0)), "Ada"), "You said never.");
        let asked = to(yes(&open, AGENT, T0));
        assert_eq!(said(&asked, "Ada"), "Pausing Ada for its upgrade…");
        assert_eq!(said(&staging(), "Ada"), "Packing up Ada…");
        assert_eq!(said(&importing(), " "), "Upgrading your agent…");
        let held = tick(&asked, T0 + STOP_MS).expect("held").to;
        assert_eq!((held.state, said(&held, "Ada").as_str()), (MoveState::Held, "Paused: someone from Finite will look at it and be in touch."), "no stage yet");
        assert_eq!(said(&restarted(&held), "Ada"), said(&held, "Ada"), "restart");
    }

    /// Goal: a person's Yes asks for every kind of secret for their Vault
    /// (F11), whatever the roster's `has` says (FIN-498: the mover's fleet
    /// can't know it), and takes any of them, only for that command, while
    /// it stops or stages, each into an entry bound to the new agent
    /// toward its kind's hosts.
    #[test]
    fn a_yes_hands_off_the_old_agents_secrets() {
        use fragment_proto::migrations::HandoffItem;
        let asked = to(yes(&open_move(), AGENT, T0));
        // valid: every kind asked; all of them, or some (the rest not read), on its command, while asked or staging
        assert_eq!(asked.secrets(), SecretKind::ALL.to_vec());
        assert_eq!(asked.command().unwrap().secrets, SecretKind::ALL.to_vec(), "as the mailbox answers it");
        let cmd = asked.command_id().unwrap();
        assert_eq!(handoff(&asked, &cmd, &SecretKind::ALL), Ok(()));
        let s = staging();
        assert_eq!(s.secrets(), SecretKind::ALL.to_vec(), "staging");
        for kind in SecretKind::ALL {
            assert_eq!(handoff(&restarted(&s), &s.command_id().unwrap(), &[kind]), Ok(()), "staging, restarted: {kind:?} alone");
        }
        // invalid: another command, a move past staging
        assert_eq!(handoff(&s, "prj_1:2:stop_and_stage", &[SecretKind::NostrNsec]), Err(Refused::Stale));
        let i = importing();
        assert_eq!(handoff(&i, &cmd, &[SecretKind::NostrNsec]), Err(Refused::Stale), "staged: its command is done");
        // none without a Yes: phase 2's stop_and_stage, an unasked move, staff's restart
        let p2 = cutoff(&Move::listed("o", "u", false, T0), T0, T0).unwrap().to;
        assert_eq!(p2.secrets(), vec![]);
        assert_eq!(p2.command().unwrap().secrets, vec![], "as the mailbox answers it");
        assert_eq!(handoff(&p2, &p2.command_id().unwrap(), &[SecretKind::NostrNsec]), Err(Refused::Unfit("a hand-off names only the secrets its command asks for")));
        assert_eq!(open_move().secrets(), vec![]);
        // its bounds: each kind once, 1 to 3, a value 1 to 4096 bytes
        let item = |kind, value: &str| HandoffItem { kind, value: value.into() };
        let h = |items| Handoff { command: cmd.clone(), items };
        assert_eq!(handoff_kinds(&h(vec![item(SecretKind::NostrNsec, "x"), item(SecretKind::TelegramBotToken, "y")])), Ok(vec![SecretKind::NostrNsec, SecretKind::TelegramBotToken]));
        assert!(handoff_kinds(&h(vec![])).is_err());
        assert!(handoff_kinds(&h(vec![item(SecretKind::NostrNsec, "x"), item(SecretKind::NostrNsec, "y")])).is_err());
        assert!(handoff_kinds(&h(vec![item(SecretKind::OpenrouterKey, "")])).is_err());
        assert!(handoff_kinds(&h(vec![item(SecretKind::OpenrouterKey, &"k".repeat(HANDOFF_VALUE_MAX_BYTES + 1))])).is_err());
        assert!(handoff_kinds(&Handoff { command: "c".repeat(TEXT_MAX_BYTES + 1), items: vec![item(SecretKind::NostrNsec, "x")] }).is_err());
        assert!(handoff_kinds(&Handoff { command: format!("{cmd}\nnostr_nsec"), items: vec![item(SecretKind::NostrNsec, "x")] }).is_err(), "one line");
    }

    #[test]
    fn each_kind_is_a_vault_entry_of_the_new_agent() {
        use crate::catalog::Catalog;
        let (name, put) = vault_secret(SecretKind::TelegramBotToken, "kestrel--x7k2", "123:abc").unwrap();
        assert_eq!((name.as_str(), put.hosts.as_slice(), put.agents.as_slice(), put.value.as_deref().unwrap()), ("telegram-kestrel--x7k2", &["api.telegram.org".to_string()][..], &["kestrel--x7k2".to_string()][..], "123:abc"));
        let (name, put) = vault_secret(SecretKind::OpenrouterKey, "kestrel--x7k2", "sk-or-1").unwrap();
        assert_eq!((name.as_str(), put.hosts.as_slice()), ("openrouter-kestrel--x7k2", &["openrouter.ai".to_string()][..]));
        // NIP-19's example key: kept as hex, to sign with toward finite.site
        // (its sites' API and git remotes), bound to the new agent alone
        let nsec = "nsec1vl029mgpspedva04g90vltkh6fvh240zqtv9k0t9af8935ke9laqsnlfe5";
        let hex = "67dea2ed018072d675f5415ecfaed7d2597555e202d85b3d65ea4e58d2d92ffa";
        let (name, put) = vault_secret(SecretKind::NostrNsec, "kestrel--x7k2", nsec).unwrap();
        assert_eq!(
            (name.as_str(), put.value.as_deref().unwrap(), put.hosts.as_slice(), put.place.sign.as_deref(), put.agents.as_slice()),
            ("nostr-kestrel--x7k2", hex, &["finite.site".to_string()][..], Some("nip98"), &["kestrel--x7k2".to_string()][..])
        );
        assert_eq!(vault_secret(SecretKind::NostrNsec, "kestrel--x7k2", hex).unwrap().1.value.as_deref(), Some(hex), "hex too");
        assert_eq!(vault_secret(SecretKind::NostrNsec, "kestrel--x7k2", "nsec1nope"), None, "not a key");
        // a long label is cut short to fit a name, beside its whole name's
        // hash: two agents whose cut labels meet still have names of their own
        let (alpha, beta) = ("abcdefghijklmnop-alpha--x7k2", "abcdefghijklmnop-beta--x7k2");
        for kind in SecretKind::ALL {
            let value = if kind == SecretKind::NostrNsec { nsec } else { "tok-123" };
            let (a, b) = (vault_secret(kind, alpha, value).unwrap().0, vault_secret(kind, beta, value).unwrap().0);
            assert!(a != b && a.len() <= 32 && b.len() <= 32, "{a} {b}");
        }
        // every entry passes the Vault's rules
        let long = format!("{}--x7k2", "a".repeat(20) + "-b");
        let catalog = Catalog::default();
        for kind in SecretKind::ALL {
            let value = if kind == SecretKind::NostrNsec { nsec } else { "tok-123" };
            for fragment in ["kestrel--x7k2", long.as_str()] {
                let (name, put) = vault_secret(kind, fragment, value).unwrap();
                assert!(name.len() <= 32 && name.ends_with("--x7k2"), "{name}");
                let checked = crate::vault::check(&name, &put, None, &catalog, false).unwrap_or_else(|e| panic!("{name}: {e}"));
                if kind == SecretKind::NostrNsec {
                    // it signs toward finite.site: not parked, so its agent's view lists it
                    assert_eq!((checked.hosts.as_slice(), &checked.placing), (&["finite.site".to_string()][..], &crate::vault::Placing::Nip98), "{name}");
                }
            }
        }
    }

    /// Goal: a good import waiting for staff (`retiring`, no command)
    /// never reaches the release before #1263, which reads that row but
    /// not its meaning: its staff ops refuse it, and once its stage's
    /// keep passes it holds it `retire_timed_out`, whose `retry` retires
    /// the old agent. Its object holds step 7, which that release refuses
    /// before it reads a row, at every call and alarm (`schema_refused`),
    /// whether the stage was kept or swept; nothing changes, and rolled
    /// forward, staff's retry imports again. Method: a waiting move, before
    /// and after its keep, written as the cell writes it on this code's
    /// object; started by the code of six steps; then by this code again.
    #[test]
    fn a_move_waiting_for_staff_is_refused_by_the_release_before() {
        use crate::migrate::{self, host::Lite, Db, Ran, SchemaError, MIGRATIONS};
        let before = migrate::Class { steps: &MIGRATIONS.steps[..6], ..MIGRATIONS };
        let newest = MIGRATIONS.steps.len() as u32;
        let waiting = to(done(&importing(), AGENT, "prj_1.p1.1", &ok(), T0 + 100));
        assert_eq!((waiting.state, waiting.command, waiting.deadline()), (MoveState::Retiring, None, Some(T0 + 10 + KEEP_MS)));
        let swept = tick(&waiting, T0 + 10 + KEEP_MS).expect("its keep").to;
        assert_eq!((swept.state, swept.command, swept.deadline()), (MoveState::Retiring, None, None), "its stage gone, no deadline left");
        let literal = |c: Col| match c {
            Col::Null => "NULL".to_string(),
            Col::Int(n) => n.to_string(),
            Col::Text(t) => format!("'{}'", t.replace('\'', "''")),
        };
        for m in [waiting, swept] {
            let db = Lite::new();
            assert_eq!(db.transaction(|db| migrate::migrate(db, &MIGRATIONS, T0)), Ok(Ran::Made { version: newest }));
            let values: Vec<String> = m.values().into_iter().map(literal).collect();
            db.exec(&format!("INSERT INTO moves ({}, offer) VALUES ({}, '')", COLUMNS.join(", "), values.join(", "))).expect("written as this code writes it");
            let refused = db.transaction(|db| migrate::migrate(db, &before, T0 + 200));
            assert_eq!(refused, Err(SchemaError::Newer { class: "Migrations", held: newest, known: 6 }), "the release before refuses the object");
            assert_eq!(migrate::held(&db, &MIGRATIONS).expect("held").len() as u32, newest, "unchanged");
            // rolled forward: this code takes it, the move as it was
            assert_eq!(db.transaction(|db| migrate::migrate(db, &MIGRATIONS, T0 + 300)), Ok(Ran::Current { version: newest }));
            let rows = db.rows("SELECT * FROM moves").expect("its moves");
            let back = Move::read(&rows[0]).expect("a move reads back");
            assert_eq!(back, m, "nothing changed");
            // and staff's retry imports again, never retires
            let again = to(retry(&back, T0 + 400));
            assert_eq!((again.state, again.phase, again.attempt), (MoveState::Asked, Phase::P1, m.attempt + 1));
            assert!(!matches!(again.command, Some(Act::Retire(_))), "{:?}", again.command);
        }
    }
}
