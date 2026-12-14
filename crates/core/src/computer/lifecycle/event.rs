//! What the Computer DO tells its lifecycle (`Event`, under its deployment's
//! `Rules`), and what each step answers (`Step`: its actions, its alarm, the
//! life it ended).

use fragment_proto::computer::LifeEnd;
use serde::{Deserialize, Serialize};

use crate::computer::limits::{IDLE_MS, UNSAVED_MAX_MS_DEFAULT};

/// The deployment's rules for its computers' lifecycles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rules {
    /// A sleep whose save keeps failing keeps its container this long at
    /// most, then sleeps unsaved (docs/computers.md, Lifecycle).
    pub unsaved_max_ms: i64,
}

impl Default for Rules {
    fn default() -> Rules {
        Rules { unsaved_max_ms: UNSAVED_MAX_MS_DEFAULT }
    }
}

/// What woke it. Each holds it the idle wait (Paul, 2026-11-18: one
/// number); only its owner's lifts "won't wake".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wake {
    /// A record on a channel one of its agents subscribed to.
    Record,
    /// A port tab is opening.
    Tab,
    /// Its owner asked (the shell, the CLI): also lifts "won't wake".
    Owner,
    /// One of its agents was added to a fragment (Paul, 2026-10-03: agents
    /// are woken eagerly, to hide a wake's latency): the guest lists its
    /// agent's fragments and follows the new one before anyone speaks
    /// there, and is held as a record holds it, since someone is about to.
    Joined,
}

impl Wake {
    /// The idle wait, whatever woke it: one number for every hold.
    pub(super) fn hold_ms(self) -> i64 {
        IDLE_MS
    }
}

/// A socket the Computer DO accepted that keeps it awake while open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Socket {
    /// The guest's own (`/api/computer/keepalive`): it is busy.
    Keepalive,
    /// A person's tab onto one of its ports.
    Tab,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    Wake { why: Wake },
    /// A record its agents follow, or the notice of one's join, was posted
    /// at `at_ms` (the poster's clock), ahead of the wake it brings: work its
    /// guest has not taken up (`Lifecycle`'s `owed_ms`), unless a keepalive
    /// is open (a guest at work queues what comes) or opened after it (that
    /// work took it up), until a keepalive opens.
    Posted { at_ms: i64 },
    /// The start `generation` finished: running, its intercepts set, its
    /// data restored.
    Ready { generation: u64 },
    StartFailed { generation: u64, why: String },
    /// The start `generation` was from a snapshot, and failed (or its
    /// container stopped before it came up). The DO has forgotten the
    /// snapshot, so the next start is from the image and the save: it is
    /// started again at once, and the first in a wake is no strike against
    /// the computer (the snapshot was at fault, not the computer).
    SnapshotFailed { generation: u64, why: String },
    /// The start `generation` restored a save that is unusable (its archive
    /// is gone or corrupt, or the image's check of what it restored
    /// failed), or one whose restore found no room on its disk: the DO
    /// marked it unusable, or set it aside (`Saves::too_big`). With an
    /// `older` save left to try, it starts again at once from that one, no
    /// strike against it; with none, a strike, as any failed start.
    RestoreFailed { generation: u64, why: String, older: bool },
    Opened { socket: Socket },
    Closed { socket: Socket },
    /// A person used one of its port tabs: its page sent the container a
    /// message (the DO tells it a minute apart at most: cell/entry.mjs,
    /// `TAB_USED_EVERY_MS`). An open tab holds the computer only this way,
    /// `IDLE_MS` after its last use: a page left open says nothing (its
    /// screen backs off to silence when no one touches it), and a computer
    /// under it sleeps as under no tab (Paul, 2026-11-18).
    TabUsed,
    /// Its guest worked where no socket of its says so: a move's import
    /// read its stage, which the platform copies from (docs/migrations.md,
    /// "Kept awake while it imports"), a minute apart at most. Awake, it is
    /// held `IDLE_MS`, as a port tab's use holds it; in any other phase it
    /// is nothing: it starts no computer, and cancels no sleep (one heard
    /// after its container went, or as its owner put it to sleep, is none
    /// of a running life's).
    Worked,
    /// The DO touched the hold of start `generation` and waited: whether
    /// the guest answered `held` in time.
    Held { generation: u64, held: bool },
    /// Save `seq` of start `generation` took its home's record (`/data`
    /// without its work: the guest's own state, what the hold is for), and
    /// takes its work's next.
    HomeSaved { generation: u64, seq: u64 },
    /// Save `seq` of start `generation` worked: the DO keeps it.
    Saved { generation: u64, seq: u64 },
    /// Save `seq` of start `generation` failed (`seq` 0: its hold found no
    /// container to save).
    SaveFailed { generation: u64, seq: u64, why: String },
    /// The sleep `generation` finished: the container is gone.
    Asleep { generation: u64 },
    /// A disk's sleep `generation` finished, its final flush not ending in
    /// a clean head: what its guest wrote since its wait's last look may
    /// not have shipped (FPAC's crash bound, about a second). Its life ends
    /// unsaved, saying so (Codex on #1552).
    AsleepUnshipped { generation: u64 },
    /// The container stopped on its own (a crash, the runtime's idle stop,
    /// a start the runtime refused). `no_room`: the runtime refused its
    /// start for want of room (`refused_for_room`); its words go to the
    /// logs, never into a reason its owner reads (FIN-1237). Absent in
    /// rows written before it, read as false.
    /// Heard during a sleep's stop, which signalled it, it is nothing: that
    /// stop reports its end itself (`Asleep`).
    Exited {
        generation: u64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        no_room: bool,
    },
    /// The start `generation` failed, and destroys what it started next:
    /// that container's exit is no crash (`Phase::Starting`'s
    /// `destroying`), and the start's own report follows. Kept with the
    /// lifecycle, so an isolate that comes up after it knows it too.
    StartFailing { generation: u64 },
    /// The start `generation` found the container before it still running
    /// past its destroy (a snapshot the runtime still takes holds a sleep's
    /// container until it ends), or its isolate went as it looked
    /// (`unplanned_start`), and started nothing: made again at once, no
    /// strike, until that container has had a stop's deadline
    /// (`SLEEP_DEADLINE_MS`) since the first such try; a failure after.
    StartBlocked { generation: u64 },
    Alarm,
    /// Its owner put it to sleep: what held it is let go (its sockets close
    /// with its container).
    Sleep,
    /// Its owner restarted it (the shell's Restart): running, a sleep that
    /// saves if it can and stops whether or not it did (its save failing
    /// keeps no container: they asked), then a start; asleep or won't wake,
    /// a start. `generation` is the start they restart (`restarts`), 0 for
    /// whatever runs: an earlier one's restart was made already, and is
    /// nothing now.
    Restart { generation: u64 },
    /// The owner's plan changed: an always-on computer never sleeps.
    AlwaysOn { on: bool },
    /// An operator chose the save its next start restores, setting the
    /// newer ones aside (`Saves::choose`), while no container ran: the
    /// saves were at fault, not the computer, so its strikes are counted
    /// anew, and one that won't wake is asleep, so its next wake or restart
    /// starts it. Nothing else: no start is made, and one begun since (a
    /// wake as it was chosen) restores the save chosen already.
    SaveChosen,
    /// Its owner's export, begun at `since_ms`, asks for a save of its disk
    /// (which keeps none of its own: docs/computers.md, "A disk"), taken
    /// awake under the hold as any awake save; the export wakes it. Nothing
    /// for a computer with saves of its own, nor once a save landed since
    /// (the export's look raced it: Codex on #1552).
    ExportAsked { since_ms: i64 },
    /// Its owner's export stopped waiting for that save (its wait ran out):
    /// the ask goes, so no later moment takes a save nobody waits for.
    ExportDropped,
    /// One of its agents asks to keep it awake for a job (FIN-1198;
    /// `AwakeHold`), `for_ms` from now, saying why (`awake_ask_refused`
    /// checked first). Taken only awake, from its agents' work (a keepalive
    /// open: a turn, or its runtime's own work), else `Step::refused` says
    /// why. Asked again, its end moves later, never earlier. An always-on
    /// computer keeps nothing: it stays awake anyway.
    AwakeAsked { agent: String, reason: String, for_ms: i64 },
    /// An agent's awake hold ends: its own end (`fragment awake --end`), or
    /// its owner's Stop, naming the hold its notice told of (`since`): one
    /// asked since goes on. One it has none of is nothing. It sleeps as it
    /// would have with none, no idle wait after it.
    AwakeEnded {
        agent: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<i64>,
    },
}

/// What a start refused for want of room adds to its failure's reason;
/// `said::wont_start` puts it in its owner's words.
pub const NO_ROOM: &str = "its server had no room for it";

/// Whether the runtime's word on a container's exit (its `monitor()`'s
/// rejection, cell/entry.mjs) is a start refused for want of room: a box's
/// engine answers 429 once its memory for computers is spent (FIN-1237).
pub fn refused_for_room(said: &str) -> bool {
    said.contains("[429]")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    /// Start the container (from a snapshot, or the image and a restore:
    /// the DO's choice), then report `Ready` or `StartFailed`.
    Start { generation: u64 },
    /// Begin its sleep: hold the guest, then report `Held` (or `Asleep`
    /// when its container is gone already).
    Sleep { generation: u64 },
    /// Hold the guest for a save while it stays awake, then report `Held`.
    Hold { generation: u64 },
    /// Save `/data` as save `seq` (leaving out what a held guest copied, when
    /// `held`), then report `Saved` or `SaveFailed`.
    Save { generation: u64, held: bool, seq: u64 },
    /// Let go of the guest's hold: an awake save's end, or a sleep that
    /// will not stop it.
    Unhold { generation: u64 },
    /// End its sleep: a snapshot (when its save worked: a cache of it), the
    /// signal, the wait, the destroy; then report `Asleep`.
    Stop { generation: u64, saved: bool },
    /// Look whether the container of the stop under way is gone, and report
    /// `Asleep` if it is: a look (`STOP_LOOK_MS`) finds a stop whose end its
    /// isolate took with it, which no exit report ends (its container's,
    /// heard during a stop, is that stop's own to report).
    Look { generation: u64 },
    /// Meter awake time from `from_ms` to `to_ms` to the owner.
    Meter { from_ms: i64, to_ms: i64 },
    /// Remind `agent` that its awake hold ends soon (`AWAKE_REMIND_MS`): a
    /// routine on its own `tasks`, `text`, as its owner's ask, its record's
    /// id `key` (posted once, whoever posts it again).
    Remind { agent: String, key: String, text: String },
}

/// What the computer says of its saves in its view (its `why`), as one
/// step changes it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SaveNote {
    /// As it was.
    #[default]
    Same,
    Says(String),
    /// A save worked: nothing to say.
    Clear,
}

/// What an event answered: the actions to perform, in order, and when the
/// DO's alarm should next fire (`None`: no alarm needed).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Step {
    pub actions: Vec<Action>,
    pub alarm_ms: Option<i64>,
    /// Why what was asked did nothing: a wake (it won't wake), an awake
    /// hold (not from its agents' work).
    pub refused: Option<String>,
    /// A life (a start that came up) ended with this event: the DO tells
    /// its `Saves` before it performs the actions (the next start reads it).
    pub ended: Option<Ended>,
    /// What its view says of its saves from now on.
    pub note: SaveNote,
}

/// How one life ended: the start it was, by what, and whether its sleep
/// saved it (a sleep's stop after a save that worked). A container that
/// died while its sleep held or saved it, before the sleep stopped it,
/// ended by `Exit`: it stopped on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ended {
    pub generation: u64,
    pub by: LifeEnd,
    #[serde(default)]
    pub saved: bool,
    /// When it ended (ms); 0 for an end recorded before ends were timed.
    #[serde(default)]
    pub at_ms: i64,
    /// Its sleep was its owner's restart.
    #[serde(default)]
    pub restart: bool,
    /// Nothing was done on it since its newest save that worked, or since
    /// it came up when it had none (`Lifecycle::worked`): what it ran from
    /// that save on is in that save. False for an end recorded before this
    /// was kept: told as any loss.
    #[serde(default)]
    pub quiet: bool,
    /// No turn ran and no port tab was used on it since that save (a
    /// keepalive opened or closed, a tab's page spoke: `Lifecycle`'s
    /// `changed`): what the platform ran that may change its files is in
    /// that save. `quiet` is this and more. False for an end recorded
    /// before this was kept: told as a change lost.
    #[serde(default)]
    pub unchanged: bool,
}
