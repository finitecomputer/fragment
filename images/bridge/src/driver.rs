//! The bridge's I/O around its pure engine (engine.rs):
//!
//! - the restore gate (`RESTORE_PENDING=1`: wait for
//!   `/run/computer/restored` before reading `/data`);
//! - the life: 128 random bits of this process's, never written to `/data`;
//! - the state (store.rs): what each step changed, appended to
//!   `<state>/state.log` and synced before the step's effects, and written
//!   whole to `<state>/state.json` as the bridge starts, as the log fills,
//!   and while the platform holds the computer;
//! - followers: for each agent and each fragment it follows (its chats'
//!   `chat`, its own `tasks`), a wake subscription, a catch-up from the
//!   cursor over `GET …/channels/{c}?after=`, then `__live`, reconnecting
//!   with jitter (lesson 5);
//! - lanes: each fragment's posts, claims and drafts in order, retried by
//!   id; a claim is sent only while the computer is not held
//!   (`/run/computer/hold`, a sleep's mark before its save), and its answer
//!   goes back to the engine;
//! - the runtime's commands (a turn's attachments downloaded first, and its
//!   note read from its chat's journal: what a restart cut of the agent's
//!   turn before it, note.rs) and events;
//! - the keepalive socket, held while the engine says so (decision 39);
//! - the screen (screen.rs), told which agents it runs;
//! - SimpleX, when the image names its core (simplex/run.rs): told each
//!   read of the computer, and waited for by the answer to a hold.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::sync::{mpsc, watch, Notify};
use tokio_tungstenite::tungstenite::Message;

use crate::api::{self, Api, ApiError, HomeChat};
use crate::engine::{self, ChatView, ClaimAnswer, Effect, Engine, Input, Settings};
use crate::history::{Budget, Unavailable};
use crate::limits;
use crate::net::Backoff;
use crate::note;
use crate::ready::Ready;
use crate::records::{self, AttachmentRef, Cause, Record};
use crate::runtime::{Agent, Command, Event, Kept, LocalFile, Memory, Quote, RuntimeIo, Runtimes, TurnStart};
use crate::scratch::Scratch;
use crate::store::{Gate, Store};

/// Each running turn's files (its message's, its answers'), by turn: their
/// pins (`LocalFile::pin`) held until the engine ends the turn (`act`), so
/// no other download makes room with them while its runtime may still read
/// them by path. Any other copy of the file (a reply that sends it on)
/// holds the same pin, as long as it lives.
type TurnFiles = Arc<Mutex<HashMap<String, Vec<Kept>>>>;
use crate::screen::{self, Named, ScreenConfig};

/// What the bridge is given.
#[derive(Debug, Clone)]
pub struct Config {
    /// `FRAGMENT_API`.
    pub api: String,
    /// Where its state lives (`/data/bridge`).
    pub state_dir: PathBuf,
    /// Scratch for attachments, never kept across a sleep.
    pub media_dir: PathBuf,
    /// Its bytes, at most (`limits::SCRATCH_MAX_BYTES`; a test's fewer).
    pub media_max_bytes: u64,
    /// `RESTORE_PENDING=1`: wait for `restored` before reading `/data`.
    pub restore_pending: bool,
    pub restored: PathBuf,
    /// `BRIDGE_HOLD`: while this file exists the platform holds the
    /// computer (a save, a sleep's included), and the bridge claims nothing.
    pub hold: PathBuf,
    /// `BRIDGE_HELD`: the bridge's answer to a hold, which it writes once the
    /// hold exists and no claim of its is in flight, and removes otherwise
    /// (docs/computers.md, "The hold"). An image with more to quiet than the
    /// bridge names another file, and answers the platform itself.
    pub held: PathBuf,
    /// `BRIDGE_SAVING`: while this file (or `hold`) exists, a platform backup
    /// is running (including `/data/work` after the claim hold is released),
    /// so the load watcher ignores backup CPU/network spikes (FIN-1134).
    pub saving: PathBuf,
    /// `BRIDGE_HELD_LEAVE_OUT`: what the save may leave out, written into
    /// the answer one per line (gitignore patterns relative to `/data`):
    /// files the image keeps another way. None by default.
    pub left_out: Vec<String>,
    pub settings: Settings,
    /// `BRIDGE_AGENTS_FILE`: the agents the image has made ready (ready.rs);
    /// none, every agent the platform lists.
    pub agents_file: Option<PathBuf>,
    /// `BRIDGE_SCREEN_LISTEN` and the rest: the screen of each agent it runs
    /// (screen.rs); none, no screen.
    pub screen: Option<ScreenConfig>,
    /// `BRIDGE_KEEPALIVE_PING_MS`: how often the keepalive pings; silent
    /// twice that, it is opened again (`limits::KEEPALIVE_PING_MS`).
    pub keepalive_ping: Duration,
    /// `BRIDGE_COMPUTER_EVERY_MS`: how often the computer's view is read
    /// again while awake (`limits::COMPUTER_EVERY_MS`).
    pub computer_every: Duration,
    /// Fragments one agent follows at most (`limits::FOLLOWS_PER_AGENT_MAX`;
    /// a test's fewer).
    pub follows_max: usize,
    /// Fragments one discovery inspects at most (`limits::DISCOVER_FRAGMENTS_MAX`;
    /// a test's fewer).
    pub discover_max: usize,
    /// `BRIDGE_SIMPLEX_BIN` and the rest: each linked agent's SimpleX core
    /// (simplex/run.rs); none, no SimpleX, and nothing of it runs.
    pub simplex: Option<crate::simplex::run::Config>,
}

/// Why the bridge stopped.
#[derive(Debug)]
pub enum BridgeError {
    /// Its state file contradicts itself: refused, never repaired in place.
    Corrupt(String),
    /// Its state could not be read or written.
    Disk(String),
    /// Its runtime failed for good, or it was misconfigured.
    Runtime(String),
}

impl std::fmt::Display for BridgeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BridgeError::Corrupt(m) => write!(f, "corrupt state: {m}"),
            BridgeError::Disk(m) => write!(f, "state: {m}"),
            BridgeError::Runtime(m) => write!(f, "{m}"),
        }
    }
}

/// This process's life: 128 bits from the kernel's random source, as 32
/// lowercase hex. Never written to `/data`, so no save carries it into
/// another life (docs/chat-records.md, `turn.start`).
pub fn new_life() -> Result<String, BridgeError> {
    use std::io::Read;
    let mut bits = [0u8; 16];
    let mut random = std::fs::File::open("/dev/urandom").map_err(|e| BridgeError::Runtime(format!("/dev/urandom: {e}")))?;
    random.read_exact(&mut bits).map_err(|e| BridgeError::Runtime(format!("/dev/urandom: {e}")))?;
    let life = records::hex(&bits);
    assert!(records::valid_life(&life), "a life is 32 lowercase hex");
    Ok(life)
}

/// Whether `pattern` is one a hold's answer may name (docs/computers.md,
/// "The hold"): a gitignore pattern of letters, digits and `._-/*?[]`, at
/// most `HELD_PATTERN_MAX_BYTES`. The platform refuses an answer with any
/// other, and saves the guest whole.
pub fn left_out_ok(pattern: &str) -> bool {
    (1..=limits::HELD_PATTERN_MAX_BYTES).contains(&pattern.len()) && pattern.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-/*?[]".contains(&b))
}

/// Writes `bytes` to `path` whole: a temporary file beside it, renamed over
/// it, so a reader never sees half.
fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    let tmp = path.with_file_name(name);
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

/// Waits for the platform's restore of `/data` (docs/computers.md, the
/// restore gate). False when told to stop first.
pub async fn restore_gate(cfg: &Config, mut stop: watch::Receiver<bool>) -> bool {
    if !cfg.restore_pending {
        return true;
    }
    crate::ev!("gate.waiting", { "marker": cfg.restored.display().to_string() });
    let started = Instant::now();
    // bounded by the platform: it touches the marker once /data is back, or
    // stops the container
    loop {
        if cfg.restored.exists() {
            crate::ev!("gate.open", { "waitedMs": started.elapsed().as_millis() as u64 });
            return true;
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(20)) => {}
            _ = crate::net::stopped(&mut stop) => return false,
        }
    }
}

// ---- the engine's inbox ----

enum Msg {
    Input(Input),
    /// `GET /api/computer` as read (in a task of its own).
    Computer(api::Computer),
}

/// What followers read of the engine without asking it: the cursors, as of
/// the last step that was persisted; and when an agent of this computer
/// last joined each fragment, which makes every view of it read before
/// stale (a follower of another agent there would miss the new one, and
/// its lead answer an `@mention` of it).
#[derive(Default)]
struct Shared {
    cursors: Mutex<BTreeMap<String, u64>>,
    /// The prompts this life's running turns hold open (`Engine::held`).
    held: Mutex<BTreeSet<(String, String, String)>>,
    /// Chats with an unfinished turn (`Queued`, `Running`, or `Waiting`) per
    /// `(agent, fragment)`: their followers are protected from cap eviction so
    /// Stop and card answers always reach the engine (FIN-1133).
    busy: Mutex<HashSet<(String, String)>>,
    joins: Mutex<HashMap<String, Instant>>,
    /// Each linked agent's SimpleX chat, as the engine is told it
    /// (`Input::Relaying`): the one a routine at home runs in.
    mirrors: Mutex<BTreeMap<String, Option<String>>>,
    /// The image's SimpleX, when it names a core: a move's routine waits
    /// for it (`feed`).
    simplex: Option<crate::simplex::run::Handle>,
}

fn busy_chats(state: &engine::State) -> HashSet<(String, String)> {
    state.turns.values().filter(|t| t.phase != engine::Phase::Ended).map(|t| (t.agent.clone(), t.fragment.clone())).collect()
}

impl Shared {
    fn cursor(&self, agent: &str, fragment: &str, channel: &str) -> u64 {
        self.cursors.lock().expect("cursors").get(&engine::cursor_key(agent, fragment, channel)).copied().unwrap_or(0)
    }

    fn holds(&self, agent: &str, fragment: &str, prompt: &str) -> bool {
        self.held.lock().expect("held").contains(&(agent.to_string(), fragment.to_string(), prompt.to_string()))
    }

    /// An agent of this computer joined `fragment` now.
    fn joined(&self, fragment: &str) {
        let mut joins = self.joins.lock().expect("joins");
        // a join older than a view's life makes no view stale that is not already
        joins.retain(|_, at| at.elapsed() < Duration::from_millis(limits::VIEW_TTL_MS));
        if joins.len() >= limits::JOINS_HELD_MAX {
            crate::ev!("joins.bounded", { "max": limits::JOINS_HELD_MAX });
            joins.clear();
        }
        joins.insert(fragment.to_string(), Instant::now());
    }

    fn joined_at(&self, fragment: &str) -> Option<Instant> {
        self.joins.lock().expect("joins").get(fragment).copied()
    }
}

/// The agents the screen names, from those the bridge runs.
fn named(agents: &[Agent]) -> Vec<Named> {
    agents.iter().map(|a| Named { fragment: a.fragment.clone() }).collect()
}

/// Runs the bridge until `stop` turns true.
pub async fn run(cfg: Config, runtimes: Runtimes, stop: watch::Receiver<bool>) -> Result<(), BridgeError> {
    // The screen's page answers from the start (a viewer's port wakes the
    // computer, and waits for it); its sockets wait for the agents, which
    // are told only past the restore gate, so no lease under `/data` is
    // touched before the restore.
    let (screen_agents, screen_rx) = watch::channel::<Option<Vec<Named>>>(None);
    let simplex_page = crate::simplex::http::Simplex { configured: cfg.simplex.is_some(), ..Default::default() };
    // answers for the computer (answer.rs), each stepped as it comes, its
    // post told whether it was taken (`Effect::ComputerAnswered`)
    let (answers_tx, mut answers_rx) = mpsc::channel::<crate::answer::Ask>(16);
    let taken: Mutex<HashMap<u64, tokio::sync::oneshot::Sender<Result<(), String>>>> = Mutex::new(HashMap::new());
    let mut next_answer = 0u64;
    if let Some(sc) = cfg.screen.clone() {
        let (stop, simplex_page) = (stop.clone(), simplex_page.clone());
        tokio::spawn(async move {
            if let Err(e) = screen::serve(sc, screen_rx, simplex_page, Some(answers_tx), stop).await {
                crate::ev!("screen.failed", { "error": e });
            }
        });
    }
    if !restore_gate(&cfg, stop.clone()).await {
        return Ok(());
    }
    // its state's directory at once, and so `/data`, which on a first start
    // the image makes (docs/computers.md, "Data and the restore gate"): a
    // computer that has run no turn yet still has a `/data` to save, so its
    // sleep saves rather than failing (and keeping it awake). Past the gate,
    // never before: a restore swaps `/data` into place.
    std::fs::create_dir_all(&cfg.state_dir).map_err(|e| BridgeError::Disk(format!("{}: {e}", cfg.state_dir.display())))?;
    let api = Api::new(&cfg.api).map_err(BridgeError::Runtime)?;
    let scratch = Arc::new(Scratch::new(cfg.media_dir.clone(), cfg.media_max_bytes).map_err(|e| BridgeError::Disk(format!("{}: {e}", cfg.media_dir.display())))?);
    // each running turn's files, in use until the engine ends it (scratch.rs)
    let turn_files: TurnFiles = Arc::new(Mutex::new(HashMap::new()));
    // its answer to the platform's holds, for its whole life (none claims
    // yet, and no SimpleX core runs: `quiet` is false only while one does)
    let claims_in_flight = Arc::new(AtomicUsize::new(0));
    let quiet = Arc::new(std::sync::atomic::AtomicBool::new(true));
    // the hold as the runtimes see it, and what of theirs it waits on;
    // `saving_rx` stays true through `/data/work` too so `load::watch` ignores
    // the backup's own CPU and network after the claim hold is released (FIN-1134)
    let (held_tx, held_rx) = watch::channel(false);
    let (saving_tx, saving_rx) = watch::channel(false);
    let runtimes_unquiet = Arc::new(AtomicUsize::new(0));
    // and the state's log, written into its snapshot before the answer
    // (store.rs, `Gate`): unknown until the store opens, so no answer
    // before it has
    let gate = Arc::new(Gate { logged: std::sync::atomic::AtomicBool::new(true), ..Gate::default() });
    let answer: String = cfg.left_out.iter().map(|p| format!("{p}\n")).collect();
    // a core a bridge before this one left running is gone before any hold is answered
    if let Some(sc) = &cfg.simplex {
        crate::simplex::run::kill_strays(sc).await;
    }
    tokio::spawn(answer_holds(
        cfg.hold.clone(),
        cfg.held.clone(),
        cfg.saving.clone(),
        Duration::from_millis(limits::SAVING_MARKER_MAX_AGE_MS),
        answer,
        claims_in_flight.clone(),
        quiet.clone(),
        held_tx,
        saving_tx,
        runtimes_unquiet.clone(),
        gate.clone(),
        stop.clone(),
    ));
    // SimpleX, when the image names its core: told of the computer at each
    // read; it says which agents' links are bound (`relaying`), whose
    // relayed records alone the engine honors, each with its SimpleX chat
    // once found, which is its owner's phone. The sender lives as long as
    // the bridge, so the engine's watch of it never ends on its own.
    let (relaying_tx, mut relaying_rx) = watch::channel(std::collections::BTreeMap::<String, Option<String>>::new());
    let simplex = cfg.simplex.clone().map(|sc| crate::simplex::run::start(sc, api.clone(), quiet.clone(), cfg.hold.clone(), relaying_tx.clone(), stop.clone()));
    if let Some(h) = &simplex {
        let _ = simplex_page.handle.set(h.clone());
    }
    let (store, state) = Store::open(&cfg.state_dir, gate)?;
    let store = Mutex::new(store);
    let life = new_life()?;
    let mut engine = Engine::new(state, cfg.settings, &life).map_err(|c| BridgeError::Corrupt(c.0))?;

    let (inbox_tx, mut inbox) = mpsc::channel::<Msg>(limits::INBOX_MAX);
    let (keep_tx, keep_rx) = watch::channel(false);
    let shared = Arc::new(Shared { busy: Mutex::new(busy_chats(engine.state())), simplex: simplex.clone(), ..Shared::default() });

    // Each runtime starts at once (Hermes dials it while the bridge reads
    // the platform), and its events go to the inbox, named by it. The
    // bridge lives as long as every one of them: one that ends ends it.
    let mut to_runtime = BTreeMap::new();
    let mut runtime_tasks = Vec::new();
    let mut runs = Vec::new();
    let marks = Marks::new(held_rx.clone());
    for (serves, runtime) in runtimes.into_inner() {
        engine = engine.with_runtime(&serves, runtime.menu());
        let (cmd_tx, cmd_rx) = mpsc::channel::<Command>(256);
        let (event_tx, mut event_rx) = mpsc::channel::<Event>(1024);
        let (name, memory) = (runtime.name(), runtime.memory());
        runs.push(json!({ "serves": serves, "runtime": name }));
        let task = tokio::spawn(runtime.run(RuntimeIo { commands: cmd_rx, events: event_tx, shutdown: stop.clone(), held: held_rx.clone(), unquiet: runtimes_unquiet.clone() }));
        runtime_tasks.push(Box::pin(async move { (name, task.await) }));
        to_runtime.insert(serves.clone(), (cmd_tx, memory));
        let inbox_tx = inbox_tx.clone();
        let marks = marks.clone();
        tokio::spawn(async move {
            // bounded by the runtime: ends when it drops its sender
            while let Some(event) = event_rx.recv().await {
                match &event {
                    Event::Taken { turn } => marks.taken(turn, true),
                    Event::End { turn, .. } => marks.taken(turn, false),
                    _ => {}
                }
                if inbox_tx.send(Msg::Input(Input::Runtime { runtime: serves.clone(), event })).await.is_err() {
                    return;
                }
            }
        });
    }
    tokio::spawn(marks.clone().after_holds());
    let mut runtime_ended = futures_util::future::select_all(runtime_tasks);

    // The agents, before any record: a turn is handed to an agent it names.
    // With a ready file, only those the image made ready (ready.rs).
    let mut ready = cfg.agents_file.clone().map(Ready::new);
    if let Some(r) = ready.as_mut() {
        r.refresh();
    }
    let gated = |agents: Vec<Agent>, ready: &Option<Ready>| match ready {
        Some(r) => crate::ready::gate(agents, r.agents()),
        None => agents,
    };
    // those of them not ready for the runtime they name now: their turns wait
    let unready = |agents: &[Agent], ready: &Option<Ready>| ready.as_ref().map(|r| crate::ready::unready(agents, r.agents())).unwrap_or_default();
    // each agent's runtime as its `agent.json` named it last (`with_runtimes`)
    let runtime_names: RuntimeNames = Arc::new(Mutex::new(HashMap::new()));
    let computer = tokio::select! {
        c = ask_until(&api, cfg.simplex.is_some(), &runtime_names, stop.clone()) => c,
        ((name, r), _, _) = &mut runtime_ended => return runtime_result(r, name),
    };
    let Some(mut computer) = computer else { return Ok(()) };
    let listed = computer.agents.len();
    computer.agents = gated(computer.agents, &ready);
    screen_agents.send_replace(Some(named(&computer.agents)));
    if let Some(h) = &simplex {
        h.computer(computer.clone(), computer.agents.clone());
    }
    crate::ev!("bridge.start", { "computer": computer.computer, "agents": computer.agents.len(), "listed": listed, "gated": ready.is_some(), "runtimes": runs, "boot": engine.state().boot + 1, "life": life });

    let lanes = Lanes::new(api.clone(), stop.clone(), Claims { inbox: inbox_tx.clone(), hold: cfg.hold.clone(), in_flight: claims_in_flight, simplex: simplex.clone() });
    let held = Held::default();
    let runtime_lanes: BTreeMap<String, RuntimeLane> = to_runtime.into_iter().map(|(serves, (tx, memory))| (serves.clone(), RuntimeLane::spawn(&serves, api.clone(), tx, memory, marks.clone(), scratch.clone(), turn_files.clone(), held.clone(), inbox_tx.clone()))).collect();
    tokio::spawn(keepalive(api.clone(), keep_rx, cfg.keepalive_ping, stop.clone()));
    tokio::spawn(crate::load::watch(inbox_tx.clone(), Msg::Input, Duration::from_millis(limits::LOAD_SLICE_MS), saving_rx, stop.clone()));
    assert!(cfg.follows_max >= 1, "an agent can follow at least its own tasks");
    assert!(cfg.discover_max >= 1, "a discovery reads at least one fragment");
    let follows = Follows {
        api: api.clone(),
        inbox: inbox_tx.clone(),
        shared: shared.clone(),
        stop: stop.clone(),
        running: Arc::new(Mutex::new(HashMap::new())),
        discovering: Mutex::new(HashMap::new()),
        last: Mutex::new(HashMap::new()),
        recent_joins: Arc::new(Mutex::new(HashMap::new())),
        deferred: Arc::new(Mutex::new(HashSet::new())),
        follows_max: cfg.follows_max,
        discover_max: cfg.discover_max,
    };

    // what each agent linked to SimpleX works on in its SimpleX chat, as its
    // link was told last: told again whenever it changes, so its owner's app
    // shows it working (simplex/link.rs, `Link::react`)
    let shown: Mutex<BTreeMap<String, BTreeSet<u64>>> = Default::default();
    let act = |engine: &Engine, step: engine::Step| -> Result<(), BridgeError> {
        if let (true, Some(h)) = (step.dirty, &simplex) {
            let mut shown = shown.lock().expect("shown");
            for a in engine.agents() {
                let working = engine.working(&a.fragment);
                if shown.get(&a.fragment) != Some(&working) {
                    // not taken (the manager busy): said again at the next step
                    if h.working(&a.fragment, working.clone()) {
                        shown.insert(a.fragment.clone(), working);
                    } else {
                        shown.remove(&a.fragment);
                    }
                }
            }
        }
        if step.dirty {
            held.ended(|t| engine.state().turns.get(t).is_none_or(|t| t.phase == engine::Phase::Ended));
            store.lock().expect("store").write(engine.state())?;
            // a turn over lets its files go (bounded: the turns open)
            turn_files.lock().expect("turn files").retain(|t, _| engine.state().turns.get(t).is_some_and(|t| t.phase != engine::Phase::Ended));
            *shared.cursors.lock().expect("cursors") = engine.state().cursors.clone();
            *shared.held.lock().expect("held") = engine.held();
            let freed: Vec<String> = {
                let mut busy = shared.busy.lock().expect("busy");
                let next_busy = busy_chats(engine.state());
                let mut freed: Vec<String> = busy.iter().filter(|k| !next_busy.contains(*k)).map(|(a, _)| a.clone()).collect();
                *busy = next_busy;
                freed.sort();
                freed.dedup();
                freed.retain(|agent| follows.take_deferred(agent));
                freed
            };
            for agent in freed {
                if let Some(a) = engine.agents().iter().find(|a| a.fragment == agent) {
                    follows.discover(a.clone(), None);
                }
            }
        }
        for e in step.effects {
            match e {
                Effect::Post { agent, fragment, channel, id, body, files } => {
                    // what an agent says in its owner's SimpleX chat goes to
                    // their phone too, once posted, whatever started its turn
                    let mirrored = simplex.is_some() && engine.mirror(&agent) == Some(fragment.as_str());
                    let relay = mirrored.then(|| for_simplex(channel, &body, files.len())).flatten();
                    // an asked turn's files go with its answer too (#721)
                    let answers = !files.is_empty() && body["turn"].as_str().and_then(|t| engine.state().turns.get(t)).is_some_and(|t| t.ret.is_some());
                    lanes.push(&fragment, Job::Post { agent, channel, id, body, files, relay, answers })
                }
                Effect::Claim { agent, fragment, turn, id, body } => {
                    // held from its claim, in the step that makes it: let go
                    // only as the engine lets it go (`Held::ended`)
                    held.claimed(&turn);
                    lanes.push(&fragment, Job::Claim { agent, turn, id, body })
                }
                Effect::Fence { agent, fragment, turn, prompt, id, body } => lanes.push(&fragment, Job::Fence { agent, turn, prompt, id, body }),
                Effect::Owed { agent, fragment, channel, turn, id, body } => match engine.state().turns.get(&turn).map(|t| t.fragment.clone()) {
                    // an answer goes from its question's chat's lane, after
                    // the turn's replies, with their files (#721)
                    Some(asked) if channel == records::TASKS && asked != fragment => lanes.push(&asked, Job::Answer { agent, to: fragment, turn, id, body }),
                    _ => lanes.push(&fragment, Job::Owed { agent, channel, turn, id, body }),
                },
                Effect::Draft { agent, fragment, turn, text } => lanes.push(&fragment, Job::Draft { agent, turn, text }),
                Effect::ComputerAnswered { reply, taken: t } => {
                    if let Some(post) = taken.lock().expect("answers").remove(&reply) {
                        let _ = post.send(t);
                    }
                }
                Effect::Runtime { runtime, command } => runtime_lanes.get(&runtime).expect("the engine names only the runtimes it was given").push(command),
                Effect::Keepalive(on) => {
                    crate::ev!("keepalive", { "hold": on });
                    let _ = keep_tx.send(on);
                }
                Effect::ReadCut { agent, identity, fragment, turn } => {
                    // a task of its own, bounded: no lane waits on it, its
                    // chat's claims only until it answers (engine.rs,
                    // `settling`), and one that does not read in time
                    // continues the turn
                    let (api, inbox) = (api.clone(), inbox_tx.clone());
                    tokio::spawn(async move {
                        let waited = cut_waited(&api, &fragment, &agent, &identity, &turn).await;
                        let _ = inbox.send(Msg::Input(Input::CutRead { turn, waited })).await;
                    });
                }
                Effect::Discover { agent, joined } => {
                    if let Some(fragment) = &joined {
                        shared.joined(fragment);
                    }
                    // the agent as the engine runs it: a read of the computer
                    // first would be one more call whose failure loses the join
                    let a = engine.agents().iter().find(|a| a.fragment == agent).expect("the engine asks to list only an agent it runs");
                    follows.discover(a.clone(), joined);
                }
            }
        }
        Ok(())
    };

    let s = engine.step(Input::Agents(computer.agents.clone()), crate::log::now_ms());
    act(&engine, s)?;
    // its disk as its first view says it: filling, its agents are told at
    // their first turns (Codex on #1425)
    let s = engine.step(Input::Disk(computer.disk), crate::log::now_ms());
    act(&engine, s)?;
    let s = engine.step(Input::Unready(unready(&computer.agents, &ready)), crate::log::now_ms());
    act(&engine, s)?;
    // the agents whose SimpleX link is bound, and their chats, as their files
    // say, before any record: a relayed record a cut life posted and never
    // ran is honored, and what is said in their chat goes to the phone
    if let Some(sc) = &cfg.simplex {
        let linked = crate::simplex::run::linked_on_disk(&sc.dir, &computer.agents);
        relaying_tx.send_modify(|now| {
            for (a, chat) in linked {
                let known = now.entry(a).or_insert(None);
                if known.is_none() {
                    *known = chat;
                }
            }
        });
        let linked = relaying_tx.borrow().clone();
        *shared.mirrors.lock().expect("mirrors") = linked.clone();
        let s = engine.step(Input::Relaying(linked), crate::log::now_ms());
        act(&engine, s)?;
    }
    let s = engine.recover(crate::log::now_ms());
    act(&engine, s)?;
    for a in &computer.agents {
        follows.discover(a.clone(), None);
    }

    let mut tick = tokio::time::interval(Duration::from_millis(1000));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut computer_read = Instant::now();
    // one read of the computer at a time, and one asked for while it runs
    // starts once it ends (`OneRead`)
    let one_read = OneRead::default();
    let mut read_due = false;
    let mut stop_rx = stop.clone();
    // the hold as the runtimes see it: as it comes, the state's log is
    // written into its snapshot, which its answer waits for
    let mut holding = held_rx.clone();
    // bounded by the bridge's life: one input per pass, ended by `stop`
    let result = loop {
        tokio::select! {
            biased;
            _ = crate::net::stopped(&mut stop_rx) => break Ok(()),
            Some(ask) = answers_rx.recv() => {
                // an answer for the computer: its value the runtime's alone
                next_answer += 1;
                taken.lock().expect("answers").insert(next_answer, ask.taken);
                let input = Input::ComputerAnswer { agent: ask.agent, turn: ask.turn, prompt: ask.prompt, option: ask.option, words: ask.words, reply: next_answer };
                let s = engine.step(input, crate::log::now_ms());
                if let Err(e) = act(&engine, s) {
                    break Err(e);
                }
            }
            m = inbox.recv() => {
                let Some(m) = m else { break Ok(()) };
                let step = match m {
                    Msg::Input(input) => engine.step(input, crate::log::now_ms()),
                    Msg::Computer(c) => {
                        let agents = gated(c.agents.clone(), &ready);
                        // its disk, filling or not (read before the view goes to SimpleX)
                        let disk = c.disk;
                        if let Some(h) = &simplex {
                            h.computer(c, agents.clone());
                        }
                        let now = Some(named(&agents));
                        screen_agents.send_if_modified(|was| if *was == now { false } else { *was = now; true });
                        // the roster first, then who of it is not ready: a turn
                        // starts on the runtime its agent names now
                        let s = engine.step(Input::Agents(agents.clone()), crate::log::now_ms());
                        if let Err(e) = act(&engine, s) {
                            break Err(e);
                        }
                        // its agents are told of a disk filling at their next turns
                        let s = engine.step(Input::Disk(disk), crate::log::now_ms());
                        if let Err(e) = act(&engine, s) {
                            break Err(e);
                        }
                        let s = engine.step(Input::Unready(unready(&agents, &ready)), crate::log::now_ms());
                        // An agent that left this computer (or is not ready) is followed no more.
                        follows.keep_only(&agents);
                        follows.rediscover_due(&agents);
                        s
                    }
                };
                if let Err(e) = act(&engine, step) {
                    break Err(e);
                }
            }
            Ok(()) = holding.changed() => {
                if let Err(e) = store.lock().expect("store").settle() {
                    break Err(e);
                }
            }
            r = relaying_rx.changed() => {
                if r.is_err() {
                    break Ok(());
                }
                let linked = relaying_rx.borrow_and_update().clone();
                *shared.mirrors.lock().expect("mirrors") = linked.clone();
                let s = engine.step(Input::Relaying(linked), crate::log::now_ms());
                if let Err(e) = act(&engine, s) {
                    break Err(e);
                }
            }
            _ = tick.tick() => {
                let s = engine.step(Input::Tick, crate::log::now_ms());
                if let Err(e) = act(&engine, s) {
                    break Err(e);
                }
                // held, its log written into its snapshot (a backstop: it
                // is, as the hold comes)
                if let Err(e) = store.lock().expect("store").settle() {
                    break Err(e);
                }
                // The computer's agents are read again this often: one assigned
                // to it while it is awake is followed from then. A ready file
                // that changed is read at once: an agent the image just made
                // ready is followed within a tick.
                let ready_changed = ready.as_mut().is_some_and(Ready::refresh);
                read_due |= ready_changed || computer_read.elapsed() >= cfg.computer_every;
                if let Some(reading) = read_due.then(|| one_read.begin()).flatten() {
                    read_due = false;
                    computer_read = Instant::now();
                    reread(&api, cfg.simplex.is_some(), &runtime_names, &inbox_tx, reading);
                }
            }
            ((name, r), _, _) = &mut runtime_ended => break runtime_result(r, name),
        }
    };
    crate::ev!("bridge.stop", { "ok": result.is_ok() });
    result
}

fn runtime_result(r: Result<Result<(), crate::runtime::RuntimeError>, tokio::task::JoinError>, name: &str) -> Result<(), BridgeError> {
    match r {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(BridgeError::Runtime(e.to_string())),
        Err(e) => Err(BridgeError::Runtime(format!("the {name} runtime panicked: {e}"))),
    }
}

/// Reads `GET /api/computer` in a task of its own (a slow platform never
/// holds the engine), into the inbox, `reading` held until its view is in
/// the inbox.
fn reread(api: &Api, simplex: bool, names: &RuntimeNames, inbox: &mpsc::Sender<Msg>, reading: Reading) {
    let (api, names, inbox) = (api.clone(), names.clone(), inbox.clone());
    tokio::spawn(async move {
        if let Some(mut c) = ask_once(&api, simplex).await {
            (c.agents, _) = with_runtimes(&api, c.agents, &names, true).await;
            let _ = inbox.send(Msg::Computer(c)).await;
        }
        drop(reading);
    });
}

/// The computer's reads (`reread`), one at a time: a read can take seconds
/// (each agent's `agent.json` read again), so with reads seconds apart (the
/// stub's `BRIDGE_COMPUTER_EVERY_MS`) two overlapped, and the older, its
/// roster from before an agent was assigned, could land last and drop that
/// agent's turn. A read begins only once the one before it is in the inbox.
#[derive(Debug, Default)]
struct OneRead(Arc<AtomicBool>);

/// A read under way (`OneRead::begin`): its end, however it ends, lets the
/// next begin.
struct Reading(Arc<AtomicBool>);

impl OneRead {
    /// A read begun, or none while one is under way.
    fn begin(&self) -> Option<Reading> {
        self.0.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).ok().map(|_| Reading(Arc::clone(&self.0)))
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Each agent's runtime as its `agent.json` named it last (`None`: it names
/// none), and what it asked of Claude Code, by agent fragment: at most the
/// agents the computer lists.
pub type RuntimeNames = Arc<Mutex<HashMap<String, (Option<String>, crate::runtime::ClaudeSettings)>>>;

/// The computer's agents, each with the runtime its `agent.json` names
/// (`runtime::named`; no file names none): every agent's file read again
/// when `again`, else only one never read. The bridge reads them as it
/// reads the computer (at start, every minute, and as the ready file
/// changes), and a Hermes image's boot as it reads its agents, which runs
/// a Hermes profile only for an agent of Hermes'. One whose file does not
/// read keeps what it named last; one never read is left out (counted in
/// the second value), as an agent not ready is, so no turn of it goes to a
/// runtime it does not name. An agent's runtime changes within a minute.
pub async fn with_runtimes(api: &Api, mut agents: Vec<Agent>, names: &RuntimeNames, again: bool) -> (Vec<Agent>, usize) {
    let known: Vec<String> = if again { Vec::new() } else { names.lock().expect("runtime names").keys().cloned().collect() };
    let reads = agents.iter().filter(|a| !known.contains(&a.fragment)).map(|a| async move { (a.fragment.clone(), api.file(&a.fragment, &a.fragment, "agent.json", api::AGENT_JSON_MAX_BYTES).await) });
    let read = futures_util::future::join_all(reads).await;
    let mut named = names.lock().expect("runtime names");
    for (agent, r) in read {
        let now = match r {
            Ok(b) => (crate::runtime::named(Some(&b)), crate::runtime::ClaudeSettings::of(Some(&b))),
            Err(e) if e.status() == Some(404) => (None, Default::default()),
            Err(e) => {
                crate::ev!("runtime.unread", { "agent": agent, "error": e.to_string() });
                continue;
            }
        };
        let was = named.get(&agent);
        if was.map(|w| &w.0) != Some(&now.0) {
            crate::ev!("agent.runtime", { "agent": agent, "runtime": now.0.as_deref().unwrap_or(crate::runtime::DEFAULT) });
        }
        if was.map(|w| &w.1) != Some(&now.1) {
            crate::ev!("agent.claude", { "agent": agent, "model": now.1.model, "effort": now.1.effort });
        }
        named.insert(agent, now);
    }
    named.retain(|agent, _| agents.iter().any(|a| &a.fragment == agent));
    let listed = agents.len();
    agents.retain(|a| named.contains_key(&a.fragment));
    for a in &mut agents {
        (a.runtime, a.claude) = named[&a.fragment].clone();
    }
    let unread = listed - agents.len();
    (agents, unread)
}

async fn ask_once(api: &Api, simplex: bool) -> Option<api::Computer> {
    match api.computer(simplex).await {
        Ok(c) => Some(c),
        Err(e) => {
            crate::ev!("computer.unread", { "error": e.to_string() });
            None
        }
    }
}

/// `GET /api/computer`, and each agent's runtime, until all answer: at
/// start no agent is left out for a runtime not read (its turns the state
/// holds would be let go as if it had left).
async fn ask_until(api: &Api, simplex: bool, names: &RuntimeNames, stop: watch::Receiver<bool>) -> Option<api::Computer> {
    let mut backoff = Backoff::default();
    // bounded by the platform's answer, or `stop`
    loop {
        if let Some(mut c) = ask_once(api, simplex).await {
            let unread;
            (c.agents, unread) = with_runtimes(api, c.agents, names, true).await;
            if unread == 0 {
                return Some(c);
            }
        }
        if !backoff.wait(stop.clone()).await {
            return None;
        }
    }
}

// ---- followers ----

type FollowKey = (String, String, String);

/// The fragments each agent follows: one task per `(agent, fragment,
/// channel)`, and at most one discovery per agent under way.
struct Follows {
    api: Api,
    inbox: mpsc::Sender<Msg>,
    shared: Arc<Shared>,
    stop: watch::Receiver<bool>,
    running: Arc<Mutex<HashMap<FollowKey, tokio::task::JoinHandle<()>>>>,
    discovering: Mutex<HashMap<String, tokio::task::JoinHandle<()>>>,
    last: Mutex<HashMap<String, Instant>>,
    /// Fragments this agent recently joined (newest first, capped at
    /// `follows_max`), so a newly joined chat is checked right after `tasks`
    /// even when a second join aborts a discovery still under way or an older
    /// platform lists fragments alphabetically (FIN-1133).
    recent_joins: Arc<Mutex<HashMap<String, VecDeque<String>>>>,
    /// Agents whose last discovery deferred at least one follower because
    /// unfinished turns filled `follows_max`: re-discovered as soon as a
    /// busy chat's turn finishes (FIN-1133).
    deferred: Arc<Mutex<HashSet<String>>>,
    follows_max: usize,
    discover_max: usize,
}

impl Follows {
    fn take_deferred(&self, agent: &str) -> bool {
        self.deferred.lock().expect("deferred").remove(agent)
    }

    /// Stops following for agents no longer on this computer, and listing
    /// their fragments.
    fn keep_only(&self, agents: &[Agent]) {
        let mut running = self.running.lock().expect("followers");
        running.retain(|(agent, fragment, channel), h| {
            let keep = agents.iter().any(|a| &a.fragment == agent);
            if !keep {
                crate::ev!("follow.dropped", { "agent": agent, "fragment": fragment, "channel": channel, "why": "the agent left this computer" });
                h.abort();
            }
            keep
        });
        self.discovering.lock().expect("discoveries").retain(|agent, h| {
            let keep = agents.iter().any(|a| &a.fragment == agent);
            if !keep {
                h.abort();
            }
            keep
        });
        self.last.lock().expect("last").retain(|agent, _| agents.iter().any(|a| &a.fragment == agent));
        self.recent_joins.lock().expect("recent joins").retain(|agent, _| agents.iter().any(|a| &a.fragment == agent));
        self.deferred.lock().expect("deferred").retain(|agent| agents.iter().any(|a| &a.fragment == agent));
    }

    fn rediscover_due(&self, agents: &[Agent]) {
        let every = Duration::from_millis(limits::DISCOVER_EVERY_MS);
        let due: Vec<Agent> = {
            let last = self.last.lock().expect("last");
            agents.iter().filter(|a| last.get(&a.fragment).is_none_or(|t| t.elapsed() >= every)).cloned().collect()
        };
        for a in due {
            self.discover(a, None);
        }
    }

    /// Lists the agent's fragments, and follows each chat and its tasks it
    /// does not follow yet (in a task of its own: a slow listing never
    /// holds the engine). What a read failed in a way asking again may pass
    /// (no answer, 429, 5xx) is asked again after a jittered backoff until
    /// it answers: the list, or only the fragments whose channels did not
    /// read, what was found meanwhile followed. Never left to the next
    /// cadence (`DISCOVER_EVERY_MS`): until a start's first listing its
    /// agent follows nothing, its own `tasks` (and so a `joined`) included.
    /// One discovery an agent at a time: a newer one (a join's, the
    /// cadence's) lists after whatever asked for it, and takes the place of
    /// one still under way.
    fn discover(&self, agent: Agent, joined: Option<String>) {
        self.last.lock().expect("last").insert(agent.fragment.clone(), Instant::now());
        if let Some(fragment) = joined.filter(|f| f != &agent.fragment) {
            let mut recent = self.recent_joins.lock().expect("recent joins");
            let q = recent.entry(agent.fragment.clone()).or_default();
            q.retain(|f| f != &fragment);
            q.push_front(fragment);
            while q.len() > self.follows_max {
                q.pop_back();
            }
        }
        let (api, inbox, shared, stop, running, recent_joins, deferred, follows_max, discover_max) = (
            self.api.clone(),
            self.inbox.clone(),
            self.shared.clone(),
            self.stop.clone(),
            self.running.clone(),
            self.recent_joins.clone(),
            self.deferred.clone(),
            self.follows_max,
            self.discover_max,
        );
        let name = agent.fragment.clone();
        let task = tokio::spawn(async move {
            let mut backoff = Backoff::default();
            let mut missed: Option<Vec<String>> = None;
            // The full pass's prioritized fragment order, kept across retries
            // of missed channel reads so a retried fragment keeps its true
            // priority rank when evicting lower-priority idle followers (FIN-1133).
            let mut priority: Vec<String> = Vec::new();
            // bounded by the platform's answers, or `stop`: one listing a pass
            loop {
                let joins: Vec<String> = recent_joins.lock().expect("recent joins").get(&agent.fragment).map(|q| q.iter().cloned().collect()).unwrap_or_default();
                let mut busy_names: Vec<String> = shared.busy.lock().expect("busy").iter().filter(|(a, _)| a == &agent.fragment).map(|(_, f)| f.clone()).collect();
                busy_names.sort();
                match list_follows(&api, &agent, missed.take(), &busy_names, &joins, discover_max, follows_max).await {
                    Ok(listed) => {
                        crate::ev!("discover", { "agent": agent.fragment, "follows": listed.follows.len(), "missed": listed.missed.len() });
                        let full = listed.order.is_some();
                        if let Some(order) = listed.order {
                            priority = order;
                            deferred.lock().expect("deferred").remove(&agent.fragment);
                        }
                        if !listed.gone.is_empty() {
                            let mut recent = recent_joins.lock().expect("recent joins");
                            if let Some(q) = recent.get_mut(&agent.fragment) {
                                q.retain(|f| !listed.gone.contains(f));
                            }
                        }
                        let pending: HashSet<&str> = listed.missed.iter().map(String::as_str).collect();
                        let rank_of = |f: &str, c: &str| -> usize {
                            if f == agent.fragment && c == records::TASKS {
                                0
                            } else {
                                priority.iter().position(|n| n == f).map_or(usize::MAX, |i| i + 1)
                            }
                        };
                        let mut any_deferred = false;
                        let again;
                        // Hold `shared.busy` across admission, eviction, and marking
                        // `deferred` (same lock order as `act`: `busy` -> `deferred`)
                        // so a turn ending mid-decision can never miss waking a
                        // deferred admission (FIN-1133).
                        {
                            let busy_guard = shared.busy.lock().expect("busy");
                            let busy: HashSet<&str> = busy_guard.iter().filter(|(a, _)| a == &agent.fragment).map(|(_, f)| f.as_str()).collect();
                            let mut running = running.lock().expect("followers");
                            running.retain(|_, h| !h.is_finished());
                            for (fragment, channel) in &listed.follows {
                                let key = (agent.fragment.clone(), fragment.clone(), channel.clone());
                                if running.contains_key(&key) {
                                    continue;
                                }
                                let active = running.keys().filter(|(a, _, _)| a == &agent.fragment).count();
                                let is_own_tasks = fragment == &agent.fragment && channel == records::TASKS;
                                let cand_rank = rank_of(fragment, channel);
                                if active >= follows_max {
                                    // Evict the lowest-priority idle follower (deterministic
                                    // tie-break by name), never evicting own `tasks`, a chat
                                    // with an unfinished (`Queued`/`Running`/`Waiting`) turn,
                                    // or a fragment still pending retry (FIN-1133).
                                    let victim = running
                                        .keys()
                                        .filter(|(a, f, c)| {
                                            if a != &agent.fragment {
                                                return false;
                                            }
                                            let own = f == &agent.fragment && c == records::TASKS;
                                            !own && !busy.contains(f.as_str()) && !pending.contains(f.as_str()) && rank_of(f, c) > cand_rank
                                        })
                                        .max_by(|(_, f1, c1), (_, f2, c2)| rank_of(f1, c1).cmp(&rank_of(f2, c2)).then_with(|| (f1, c1).cmp(&(f2, c2))))
                                        .cloned();
                                    if let Some(v) = victim {
                                        if let Some(h) = running.remove(&v) {
                                            crate::ev!("follow.evicted", { "agent": v.0, "fragment": v.1, "channel": v.2, "max": follows_max });
                                            h.abort();
                                        }
                                    } else if !is_own_tasks {
                                        any_deferred = true;
                                        continue;
                                    } else {
                                        any_deferred = true;
                                    }
                                }
                                let h = tokio::spawn(follow(api.clone(), agent.clone(), fragment.clone(), channel.clone(), inbox.clone(), shared.clone(), stop.clone()));
                                running.insert(key, h);
                            }
                            while running.keys().filter(|(a, _, _)| a == &agent.fragment).count() > follows_max {
                                let victim = running
                                    .keys()
                                    .filter(|(a, f, c)| {
                                        if a != &agent.fragment {
                                            return false;
                                        }
                                        let own = f == &agent.fragment && c == records::TASKS;
                                        !own && !busy.contains(f.as_str()) && !pending.contains(f.as_str())
                                    })
                                    .max_by(|(_, f1, c1), (_, f2, c2)| rank_of(f1, c1).cmp(&rank_of(f2, c2)).then_with(|| (f1, c1).cmp(&(f2, c2))))
                                    .cloned();
                                let Some(v) = victim else {
                                    any_deferred = true;
                                    break;
                                };
                                if let Some(h) = running.remove(&v) {
                                    crate::ev!("follow.evicted", { "agent": v.0, "fragment": v.1, "channel": v.2, "max": follows_max });
                                    h.abort();
                                }
                            }
                            if any_deferred || (listed.bounded && !busy.is_empty()) {
                                deferred.lock().expect("deferred").insert(agent.fragment.clone());
                            }
                            // A busy chat read ahead of the cutoff whose turn
                            // ended during the listing: its end found nothing
                            // deferred to wake, so list again now, not at the
                            // next periodic discovery (FIN-1133).
                            again = full && listed.bounded && busy_names.iter().any(|f| !busy.contains(f.as_str()));
                        }
                        if any_deferred {
                            crate::ev!("follow.deferred", { "agent": agent.fragment, "max": follows_max });
                        }
                        if again {
                            continue;
                        }
                        if listed.missed.is_empty() {
                            return;
                        }
                        missed = Some(listed.missed);
                    }
                    Err(e) => {
                        crate::ev!("discover.failed", { "agent": agent.fragment, "error": e.to_string(), "again": e.retryable() });
                        if !e.retryable() {
                            return;
                        }
                    }
                }
                if !backoff.wait(stop.clone()).await {
                    return;
                }
            }
        });
        if let Some(before) = self.discovering.lock().expect("discoveries").insert(name, task) {
            before.abort();
        }
    }
}

/// What one listing found for an agent to follow, and the fragments whose
/// channels did not read in a way asking again may pass.
struct Listed {
    follows: Vec<(String, String)>,
    missed: Vec<String>,
    gone: HashSet<String>,
    /// The full pass's prioritized fragment list (`None` on retry passes).
    order: Option<Vec<String>>,
    /// Whether `follows_max` cut off remaining fragments in this listing.
    bounded: bool,
}

/// Orders the fragments an agent's discovery checks (FIN-1133):
/// 1. the agent's own fragment (`tasks`) first, never crowded out;
/// 2. chats with an unfinished (`Queued`/`Running`/`Waiting`) turn, so a
///    bridge restart always restores their followers (and Stop / card answers)
///    before applying the ordinary chat cutoff;
/// 3. fragments recently announced by `joined`, newest first;
/// 4. unarchived chat fragments (and entries with no `kind`, for older
///    platforms/fakes), preserving the platform's newest-first order;
/// 5. archived chat fragments, preserving the platform's newest-first order;
/// 6. other fragments (apps, brains, etc., unarchived before archived), in
///    case one declares a `chat` channel.
///
/// Deduplicated and bounded to `discover_max + 1`.
fn prioritize_fragments(agent_fragment: &str, entries: Vec<api::FragmentEntry>, busy: &[String], joined: &[String], discover_max: usize) -> Vec<String> {
    assert!(discover_max >= 1, "a listing reads at least one fragment");
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<String> = Vec::new();
    let mut push = |name: String| {
        if seen.insert(name.clone()) {
            out.push(name);
        }
    };
    push(agent_fragment.to_string());
    for f in busy {
        push(f.clone());
    }
    for f in joined {
        push(f.clone());
    }
    let (chats, others): (Vec<_>, Vec<_>) = entries.into_iter().partition(|e| e.kind == "chat" || e.kind.is_empty());
    let (active_chats, archived_chats): (Vec<_>, Vec<_>) = chats.into_iter().partition(|e| !e.archived);
    let (active_others, archived_others): (Vec<_>, Vec<_>) = others.into_iter().partition(|e| !e.archived);
    for e in active_chats.into_iter().chain(archived_chats).chain(active_others).chain(archived_others) {
        push(e.name);
    }
    out.truncate(discover_max + 1);
    out
}

/// What an agent follows: `tasks` of its own fragment if it has one, and
/// `chat` of every fragment it is in that has a postable `chat` channel;
/// of `only` those fragments, when named (a listing's misses, asked again).
/// A fragment whose channels do not read is passed over (the agent left it,
/// or asking again changes nothing) or missed, and keeps the agent from no
/// other.
async fn list_follows(api: &Api, agent: &Agent, only: Option<Vec<String>>, busy: &[String], joined: &[String], discover_max: usize, follows_max: usize) -> Result<Listed, ApiError> {
    let (names, order) = match only {
        Some(names) => (names, None),
        None => {
            let entries = api.fragments(&agent.fragment).await?;
            let ordered = prioritize_fragments(&agent.fragment, entries, busy, joined, discover_max);
            (ordered.clone(), Some(ordered))
        }
    };
    assert!(names.len() <= discover_max + 1, "a listing reads a bounded set of fragments");
    let mut out = Listed { follows: Vec::new(), missed: Vec::new(), gone: HashSet::new(), order, bounded: false };
    for name in names {
        // a miss holds a follow's place: one asked again stays within the bound
        if out.follows.len() + out.missed.len() >= follows_max {
            out.bounded = true;
            crate::ev!("discover.bounded", { "agent": agent.fragment, "max": follows_max });
            break;
        }
        let channels = match api.channels(&agent.fragment, &name).await {
            Ok(c) => c,
            Err(e) if e.gone() => {
                out.gone.insert(name);
                continue;
            }
            Err(e) => {
                crate::ev!("discover.unread", { "agent": agent.fragment, "fragment": name, "error": e.to_string(), "again": e.retryable() });
                if e.retryable() {
                    out.missed.push(name);
                }
                continue;
            }
        };
        let own = name == agent.fragment;
        for c in channels {
            let chat = c.name == records::CHAT && c.post.is_some() && !own;
            let tasks = c.name == records::TASKS && own;
            if chat || tasks {
                out.follows.push((name.clone(), c.name.clone()));
            }
        }
    }
    Ok(out)
}

/// A chat's members and names, read again after `VIEW_TTL_MS`, or for its
/// door when a record needs one (`feed`).
struct ViewCache {
    view: ChatView,
    since: i64,
    read_at: Option<Instant>,
}

impl ViewCache {
    /// Read within its life, and after the last join of an agent of this
    /// computer to the chat (`Shared::joined`).
    fn fresh(&self, joined: Option<Instant>) -> bool {
        self.read_at.is_some_and(|t| t.elapsed() < Duration::from_millis(limits::VIEW_TTL_MS) && joined.is_none_or(|j| j < t))
    }


    /// Reads the chat's agents (in the order they were added), its writers'
    /// names, and when this agent joined: records from before are history.
    async fn read(&mut self, api: &Api, agent: &Agent, fragment: &str, writer: Option<&str>) -> Result<(), ApiError> {
        let mut members = api.members(&agent.fragment, fragment).await?;
        members.sort_by(|a, b| (a.added_at, &a.principal).cmp(&(b.added_at, &b.principal)));
        self.view.agents = members.iter().filter(|m| m.kind == "agent").map(|m| m.principal.clone()).collect();
        self.view.people = members.iter().filter(|m| m.kind != "agent").map(|m| m.principal.clone()).collect();
        self.since = members.iter().find(|m| m.principal == agent.identity).map(|m| m.added_at).unwrap_or(0);
        // the door this chat is of this agent's, as its own row says (the
        // connector's binding, while open: docs/api.md, "An agent's doors")
        self.view.door = members.iter().find(|m| m.principal == agent.identity).and_then(|m| m.door.clone()).filter(|d| records::door_ok(d));
        // Who to name, at most `PEOPLE_MAX` (one `__people`): the writer whose
        // record asked first, then its people, then its other agents (an
        // agent's message, a hand-off, is told by its name: its title, as
        // `__people` says it now).
        let mut ids: Vec<String> = writer.filter(|w| records::is_identity(w) && *w != agent.identity).map(str::to_string).into_iter().collect();
        // the agent itself too: an answer names the agent that gave it
        // (engine.rs, `owe_answer`) from whichever agent's view it holds
        let (agents, people): (Vec<&api::Member>, Vec<&api::Member>) = members.iter().filter(|m| records::is_identity(&m.principal)).partition(|m| m.kind == "agent");
        for m in people.into_iter().chain(agents) {
            if ids.len() >= api::PEOPLE_MAX {
                break;
            }
            if !ids.contains(&m.principal) {
                ids.push(m.principal.clone());
            }
        }
        match api.people(&agent.fragment, fragment, &ids).await {
            Ok(names) => self.view.names = names,
            Err(e) => crate::ev!("people.unread", { "fragment": fragment, "error": e.to_string() }),
        }
        // A writer asked of and not named is "someone" until the next read,
        // not a reason to read again at each of its records. One past the
        // bound was not asked: left unnamed, its first record reads the view
        // again, with it first.
        for id in ids {
            self.view.names.entry(id).or_insert_with(|| "someone".into());
        }
        self.read_at = Some(Instant::now());
        Ok(())
    }
}

/// Why a follower stopped following.
enum Ended {
    /// The agent is no longer in the fragment.
    Gone,
    /// The bridge is stopping.
    Stopped,
    /// The connection ended: follow again after a wait.
    Again(String),
}

/// Follows one channel of one fragment as one agent until the bridge stops
/// or the agent leaves it.
async fn follow(api: Api, agent: Agent, fragment: String, channel: String, inbox: mpsc::Sender<Msg>, shared: Arc<Shared>, stop: watch::Receiver<bool>) {
    let mut backoff = Backoff::default();
    let mut view = ViewCache { view: ChatView::default(), since: 0, read_at: None };
    let tasks = channel == records::TASKS;
    let mut subscribed = false;
    // bounded by the bridge's life (or the agent's membership): one
    // connection per pass, each pass waiting a jittered backoff
    loop {
        if *stop.borrow() {
            return;
        }
        let ended = follow_once(&api, &agent, &fragment, &channel, &inbox, &shared, &stop, &mut view, &mut subscribed, tasks, &mut backoff).await;
        match ended {
            Ended::Stopped => return,
            Ended::Gone => {
                crate::ev!("follow.gone", { "agent": agent.fragment, "fragment": fragment, "channel": channel });
                let _ = inbox.send(Msg::Input(Input::Gone { agent: agent.fragment.clone(), fragment: fragment.clone() })).await;
                return;
            }
            Ended::Again(why) => {
                crate::ev!("follow.reconnect", { "agent": agent.fragment, "fragment": fragment, "channel": channel, "why": why });
                if !backoff.wait(stop.clone()).await {
                    return;
                }
            }
        }
    }
}

fn ended_by(e: ApiError) -> Ended {
    if e.gone() {
        Ended::Gone
    } else {
        Ended::Again(e.to_string())
    }
}

#[allow(clippy::too_many_arguments)]
async fn follow_once(
    api: &Api,
    agent: &Agent,
    fragment: &str,
    channel: &str,
    inbox: &mpsc::Sender<Msg>,
    shared: &Shared,
    stop: &watch::Receiver<bool>,
    view: &mut ViewCache,
    subscribed: &mut bool,
    tasks: bool,
    backoff: &mut Backoff,
) -> Ended {
    // A record on the channel wakes this computer from now on.
    if !*subscribed {
        match ensure_wake(api, agent, fragment, channel).await {
            Ok(()) => *subscribed = true,
            Err(e) => return ended_by(e),
        }
    }
    if !tasks && !view.fresh(shared.joined_at(fragment)) {
        if let Err(e) = view.read(api, agent, fragment, None).await {
            return ended_by(e);
        }
    }
    // Catch up from the cursor, then follow live from where that left off.
    let mut last = shared.cursor(&agent.fragment, fragment, channel);
    for _ in 0..limits::CATCHUP_PAGES_MAX {
        let page = match api.records(&agent.fragment, fragment, channel, last, limits::CATCHUP_PAGE_RECORDS).await {
            Ok(p) => p,
            Err(e) => return ended_by(e),
        };
        let full = page.records.len() as u32 >= limits::CATCHUP_PAGE_RECORDS;
        for r in page.records {
            last = last.max(r.seq);
            if let Some(ended) = feed(api, agent, fragment, r, inbox, shared, view, tasks).await {
                return ended;
            }
        }
        if !full {
            break;
        }
    }
    let ws = match api.live(&agent.fragment, fragment).await {
        Ok(ws) => ws,
        Err(e) => return Ended::Again(e),
    };
    let (mut sink, mut stream) = ws.split();
    let subscribe = |after: u64| Message::text(json!({ "type": "subscribe", "channel": channel, "after": after }).to_string());
    if sink.send(subscribe(last)).await.is_err() {
        return Ended::Again("the live socket closed".into());
    }
    crate::ev!("follow.live", { "agent": agent.fragment, "fragment": fragment, "channel": channel, "after": last });
    let mut ping = tokio::time::interval(Duration::from_millis(limits::LIVE_PING_MS));
    ping.tick().await;
    let mut heard = Instant::now();
    let mut stop = stop.clone();
    // bounded by the socket: ends when it closes, goes quiet, or `stop`
    loop {
        tokio::select! {
            _ = crate::net::stopped(&mut stop) => {
                let _ = sink.close().await;
                return Ended::Stopped;
            }
            _ = ping.tick() => {
                if heard.elapsed() > Duration::from_millis(2 * limits::LIVE_PING_MS) {
                    return Ended::Again("the live socket went quiet".into());
                }
                if sink.send(Message::text(json!({ "type": "ping" }).to_string())).await.is_err() {
                    return Ended::Again("the live socket closed".into());
                }
            }
            m = stream.next() => {
                heard = Instant::now();
                let text = match m {
                    Some(Ok(Message::Text(t))) => t,
                    Some(Ok(Message::Close(frame))) => {
                        let code = frame.as_ref().map(|f| u16::from(f.code)).unwrap_or(1005);
                        // 4003: access revoked; 4004: the fragment was deleted.
                        if matches!(code, 4003 | 4004) {
                            return Ended::Gone;
                        }
                        return Ended::Again(format!("closed {code}"));
                    }
                    Some(Ok(_)) => continue,
                    Some(Err(e)) => return Ended::Again(e.to_string()),
                    None => return Ended::Again("the live socket ended".into()),
                };
                let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
                match v["type"].as_str() {
                    Some("hello") => backoff.reset(),
                    Some("record") if v["channel"] == channel => {
                        let Ok(r) = serde_json::from_value::<Record>(v.clone()) else { continue };
                        if r.seq <= last {
                            continue;
                        }
                        last = r.seq;
                        if let Some(ended) = feed(api, agent, fragment, r, inbox, shared, view, tasks).await {
                            return ended;
                        }
                    }
                    Some("subscribed") if v["more"] == json!(true) => {
                        let next = v["next"].as_u64().unwrap_or(last);
                        if sink.send(subscribe(next.max(last))).await.is_err() {
                            return Ended::Again("the live socket closed".into());
                        }
                    }
                    Some("error") => crate::ev!("follow.refused_frame", { "fragment": fragment, "message": v["message"].as_str().unwrap_or("") }),
                    _ => {}
                }
            }
        }
    }
}

/// One record into the engine, with the chat's view (fresh enough, and
/// knowing its writer). A routine that names no chat is given the chat its
/// agent's home names now (`home_of`; docs/api.md, "An agent's home"); one
/// whose home could not be read, or names a SimpleX chat not made yet,
/// ends the follow, which reads it again after a wait from the engine's
/// cursor, so no fire is lost to a failed read or a chat being made
/// (until it is past the hour a missed routine is skipped after). What
/// ends the follow, if anything: `Stopped` when the engine is gone.
#[allow(clippy::too_many_arguments)]
async fn feed(api: &Api, agent: &Agent, fragment: &str, record: Record, inbox: &mpsc::Sender<Msg>, shared: &Shared, view: &mut ViewCache, tasks: bool) -> Option<Ended> {
    // The move's routine (FIN-463), the platform's on the agent's own
    // `tasks`, as the agent: its stage's SimpleX files are set aside (or
    // given up on) before the routine reaches the engine, so the import it
    // starts, and the `done` that ends the stage, come after by
    // construction (docs/migrations.md, "SimpleX in a stage"). Bounded
    // (`SET_ASIDE_WAIT_MS`); a replay of it waits for nothing. App code asks
    // nothing on `tasks` (the engine passes it by): nothing is set aside,
    // and no home is read, for one it wrote.
    let code_task = tasks && record.by_code();
    if let (true, Some(h)) = (tasks && !code_task && fragment == agent.fragment && record.principal == agent.identity, &shared.simplex) {
        let routine = record.body.get("kind").and_then(Value::as_str) == Some("routine");
        if let Some(stage) = record.body.get("text").and_then(Value::as_str).filter(|_| routine).and_then(crate::simplex::stage::of_routine) {
            h.set_aside_first(&agent.fragment, &stage).await;
        }
    }
    let (input_view, since) = if tasks {
        // A routine that fired while the computer was gone longer than this
        // is skipped, as cron skips a missed run; an answer never is (its
        // claim keeps it to one run however late it is read).
        let answer = matches!(records::task(&record.body), records::Task::Answer { .. });
        let since = if answer { 0 } else { i64::try_from(crate::log::now_ms().saturating_sub(limits::TASKS_BACKLOG_MS)).expect("ms fit") };
        (None, since)
    } else {
        // a writer the view has no name for (a person or another agent past
        // the last read's bound, or new): read again, with it first
        let unknown = records::is_identity(&record.principal) && record.principal != agent.identity && !view.view.names.contains_key(&record.principal);
        // its owner's words carried by another key, or someone's its door
        // heard in a room: whether this chat is a door of the agent's, as
        // its row says now (the engine takes them as its owner's, or as
        // their speaker's, only through that door: `whose`), read again
        // whenever its view names none, so a door bound since it was read
        // (an unlink and a link again, its agent a member throughout, which
        // no join announces) is seen at its first record. One read a
        // record, beside the turn the record starts either way. That read
        // failing in a way asking again may pass ends the follow, which
        // reads the record again from the cursor, so an owner's message is
        // never taken for its carrier's for a blip.
        let relays = record.at >= view.since && record.principal != agent.identity && (records::relayed(&record.body).is_some_and(|r| r.for_ == agent.owner && r.agent == agent.fragment) || records::heard(&record.body).is_some());
        let door = relays && view.view.door.is_none();
        if !view.fresh(shared.joined_at(fragment)) || unknown || door {
            match view.read(api, agent, fragment, Some(&record.principal)).await {
                Ok(()) => {}
                Err(e) if door && e.retryable() => return Some(Ended::Again(format!("its members did not read for its door (seq {}): {e}", record.seq))),
                Err(e) => crate::ev!("view.unread", { "fragment": fragment, "error": e.to_string() }),
            }
        }
        (Some(view.view.clone()), view.since)
    };
    let record = if tasks && !code_task && record.at >= since && records::homeless(&record.body) {
        let simplex = shared.mirrors.lock().expect("mirrors").get(&agent.fragment).cloned().flatten();
        let now = i64::try_from(crate::log::now_ms()).expect("ms fit");
        let waited = now.saturating_sub(record.at) >= i64::try_from(limits::HOME_CHAT_WAIT_MS).expect("ms fit");
        match home_of(api, agent, simplex.as_deref(), waited).await {
            Ok(HomeChat::In(chat)) => {
                crate::ev!("routine.home", { "agent": agent.fragment, "seq": record.seq, "chat": chat });
                Record { body: records::homed(&record.body, &chat), ..record }
            }
            // no chat with its owner at all: passed over, said so
            Ok(HomeChat::Nowhere) => {
                crate::ev!("routine.homeless", { "agent": agent.fragment, "seq": record.seq });
                record
            }
            // its SimpleX chat named and not made yet: read again from the cursor, as a failed read is
            Ok(HomeChat::Unmade) => return Some(Ended::Again("its SimpleX chat is not made yet".into())),
            Err(e) => return Some(Ended::Again(format!("its home was not read: {e}"))),
        }
    } else {
        record
    };
    // an owner's answer to a card of the agent's that no running turn of
    // this life holds is a late one, read against the journal first
    // (cards.rs): a read that failed (a deploy's 503, a timeout) ends the
    // follow, which reads it again from the cursor after a wait, so a card
    // is never closed for a blip. (A turn that ends between this look and
    // the engine's is a race of a few ms; its answer is passed over.)
    let late = !tasks && record.at >= since && record.seq > shared.cursor(&agent.fragment, fragment, &record.channel) && record.by(&agent.owner) && matches!(records::said(&record.body), records::Said::PromptResponse { prompt, card, .. } if card.as_ref().is_none_or(|c| c.agent == agent.identity) && !shared.holds(&agent.fragment, fragment, &prompt));
    let input = if late {
        let read = tokio::time::timeout(Duration::from_millis(limits::CARD_READ_MS_MAX), card_history(api, agent, fragment, &record)).await;
        let history = read.unwrap_or(Err(Unavailable::Read));
        if let Err(Unavailable::Read) = history {
            return Some(Ended::Again(format!("a late card answer's journal did not read (seq {})", record.seq)));
        }
        Input::CardRecord { agent: agent.fragment.clone(), fragment: fragment.to_string(), record, view: input_view, since, history: Box::new(history) }
    } else {
        Input::Record { agent: agent.fragment.clone(), fragment: fragment.to_string(), record, view: input_view, since }
    };
    let fed = inbox.send(Msg::Input(input)).await;
    fed.is_err().then_some(Ended::Stopped)
}

/// The chat an agent's home names now (`api::home_chat`): its `agent.json`,
/// its home SimpleX, the chat bound as its SimpleX door (`simplex_door`),
/// else its SimpleX chat while linked (the one its computer's link
/// mirrors: `simplex`), its owner's list and its own, read as a routine
/// that names no chat fires (at most every 15 minutes a schedule);
/// `waited`: the routine fired `limits::HOME_CHAT_WAIT_MS` ago or more. A
/// read that fails fails it, so the routine is read again, never sent
/// elsewhere; but for a door's look that failed while its computer's link
/// stands, which leaves the routine to that link's chat.
async fn home_of(api: &Api, agent: &Agent, simplex: Option<&str>, waited: bool) -> Result<HomeChat, ApiError> {
    let home = api.home(&agent.fragment).await?;
    let owners = api.fragments_for(&agent.fragment, &agent.owner).await?;
    let mine = api.fragments(&agent.fragment).await?;
    let linked = simplex.is_some_and(|c| mine.iter().any(|m| m.name == c));
    let door = match home {
        api::Home::Simplex => match simplex_door(api, agent, &api::door_candidates(&agent.fragment, &owners, &mine)).await {
            Ok(door) => door,
            Err(_) if linked => None,
            Err(e) => return Err(e),
        },
        api::Home::Chat => None,
    };
    Ok(api::home_chat(&agent.fragment, home, simplex, door.as_deref(), &owners, &mine, waited))
}

/// The chat bound as `agent`'s SimpleX door among `candidates`, as its own
/// row of each one's members says (`door`: docs/api.md, "An agent's
/// doors"), read in order until one does: the connector's binding, the one
/// place it is kept. A read that fails is passed over for the next; only
/// with no door found does it fail the home, so the routine is read again
/// rather than sent to another chat.
async fn simplex_door(api: &Api, agent: &Agent, candidates: &[String]) -> Result<Option<String>, ApiError> {
    assert!(candidates.len() <= crate::limits::HOME_DOORS_MAX, "a home reads a bounded few chats' members");
    let mut failed = None;
    for chat in candidates {
        match api.members(&agent.fragment, chat).await {
            Ok(members) if members.iter().any(|m| m.principal == agent.identity && m.door.as_deref() == Some(crate::simplex::door::DOOR)) => return Ok(Some(chat.clone())),
            Ok(_) => {}
            Err(e) => failed = failed.or(Some(e)),
        }
    }
    failed.map_or(Ok(None), Err)
}

/// The agent's wake subscription on the channel: made unless it has one.
async fn ensure_wake(api: &Api, agent: &Agent, fragment: &str, channel: &str) -> Result<(), ApiError> {
    let subs = api.subscriptions(&agent.fragment, fragment).await?;
    let have = subs.iter().any(|s| s.channel == channel && s.wake && s.principal.as_deref().is_none_or(|p| p == agent.identity));
    if have {
        return Ok(());
    }
    let s = api.subscribe_wake(&agent.fragment, fragment, channel).await?;
    crate::ev!("subscribed", { "agent": agent.fragment, "fragment": fragment, "channel": channel, "id": s.id });
    Ok(())
}

// ---- lanes: each fragment's posts, claims and drafts, in order ----

/// What of a record an agent posts in its owner's SimpleX chat goes to
/// their SimpleX app (the caller's to say it is that chat), its files beside
/// it (simplex/run.rs, `Handle::reply`): a message of its own (a reply;
/// something it says with no turn running), its text and its files, unless
/// it is interim (the model's words before a tool call stay in the chat, as
/// its push leaves them out: docs/chat-records.md, "Push"; a turn may
/// narrate 200 of them, each a notification on the phone); and a card's
/// question, its choices named, since a card shows only in the chat.
/// Nothing else (a relayed message, the owner's own, is the phone's
/// already).
/// What their app is told of a card answered on the agent's computer
/// (`for_simplex`), in place of its words.
const COMPUTER_CARD: &str = "I need something from you on a card in our chat. Type it there, not here: from there it goes to your computer alone.";

fn for_simplex(channel: &str, body: &Value, files: usize) -> Option<String> {
    let text = body["text"].as_str().unwrap_or("");
    match channel {
        records::CHAT if body["interim"] != true && body.get("relayed").is_none() => (!text.trim().is_empty() || files > 0).then(|| text.to_string()),
        records::WORK if body["kind"] == "turn.prompt" => {
            let options = body["options"].as_array()?;
            // an option answered on the agent's computer (a sign-in's code)
            // is never asked for in their app, nor the card's words sent
            // (written for the card, they say to paste it "here"): typed
            // there, it would be a message kept in the chat and no answer
            // (`Prompt::words` leaves it out), so they are told to answer
            // it on its card in the chat, which sends it to the computer alone
            if options.iter().any(|o| o["computer"] == true) {
                return Some(COMPUTER_CARD.to_string());
            }
            let words = options.iter().any(|o| o["words"] == true);
            let labels: Vec<&str> = options.iter().filter(|o| o["words"] != true).filter_map(|o| o["label"].as_str()).collect();
            // the owner's next message answers a card that takes words (engine.rs `told`)
            let how = match (words, labels.is_empty()) {
                (true, true) => String::new(),
                (true, false) => format!("\n\n(Answer with one of: {}, or in your own words.)", labels.join(", ")),
                (false, _) => "\n\n(This one needs a button: answer it in our chat.)".to_string(),
            };
            Some(format!("{text}{how}"))
        }
        _ => None,
    }
}

#[derive(Debug, Clone)]
enum Job {
    /// `relay`: what of it goes to the owner's SimpleX app once posted, for
    /// a post in its owner's SimpleX chat (`for_simplex`), with its files.
    /// `answers`: its turn answers an ask, and its files go with that
    /// answer (`Answer`).
    Post { agent: String, channel: &'static str, id: String, body: Value, files: Vec<LocalFile>, relay: Option<String>, answers: bool },
    /// A turn's `turn.start` on `work`, whose answer the engine waits for.
    Claim { agent: String, turn: String, id: String, body: Value },
    /// A live card answer's closure on `work`, whose answer the engine
    /// waits for before the runtime has the answer.
    Fence { agent: String, turn: String, prompt: String, id: String, body: Value },
    /// One of a turn's last records (on `work`, or an answer on `tasks`):
    /// the engine hears when the lane is done with it.
    Owed { agent: String, channel: &'static str, turn: String, id: String, body: Value },
    /// An asked turn's answer, in its question's chat's lane, so it goes
    /// after the turn's replies there: it takes their files (the blobs this
    /// lane uploaded for them, which its asker reads from this chat), then
    /// goes to its asker's lane (`to`) as the turn's last record, `Owed`.
    Answer { agent: String, to: String, turn: String, id: String, body: Value },
    Draft { agent: String, turn: String, text: Option<String> },
}

impl Job {
    /// The turn a job is of (a post's, by its body: a reply's, a step's).
    fn turn(&self) -> Option<&str> {
        match self {
            Job::Post { body, .. } => body["turn"].as_str(),
            Job::Claim { turn, .. } | Job::Fence { turn, .. } | Job::Owed { turn, .. } | Job::Answer { turn, .. } | Job::Draft { turn, .. } => Some(turn),
        }
    }
}

struct Lane {
    queue: Mutex<VecDeque<Job>>,
    ready: Notify,
}

/// What a lane needs beside its jobs: where claims' answers go, the hold
/// that stops them, and the count of claims in flight (a try between its
/// look at the hold and its answer), which the bridge's answer to a hold
/// waits on.
#[derive(Clone)]
struct Claims {
    inbox: mpsc::Sender<Msg>,
    hold: PathBuf,
    in_flight: Arc<AtomicUsize>,
    /// Where a SimpleX turn's posted reply goes (none without SimpleX).
    simplex: Option<crate::simplex::run::Handle>,
}

/// One claim's try in flight, counted while it lives.
struct Flight<'a>(&'a AtomicUsize);

impl<'a> Flight<'a> {
    fn new(count: &'a AtomicUsize) -> Flight<'a> {
        let before = count.fetch_add(1, Ordering::SeqCst);
        assert!(before < limits::TURNS_OPEN_MAX, "a claim in flight is one of an open turn");
        Flight(count)
    }
}

impl Drop for Flight<'_> {
    fn drop(&mut self) {
        let before = self.0.fetch_sub(1, Ordering::SeqCst);
        assert!(before > 0, "a claim in flight is counted once");
    }
}

#[derive(Clone)]
struct Lanes {
    api: Api,
    stop: watch::Receiver<bool>,
    claims: Claims,
    lanes: Arc<Mutex<HashMap<String, Arc<Lane>>>>,
}

impl Lanes {
    fn new(api: Api, stop: watch::Receiver<bool>, claims: Claims) -> Lanes {
        Lanes { api, stop, claims, lanes: Arc::new(Mutex::new(HashMap::new())) }
    }

    fn push(&self, fragment: &str, job: Job) {
        let lane = {
            let mut lanes = self.lanes.lock().expect("lanes");
            match lanes.get(fragment) {
                Some(l) => l.clone(),
                None => {
                    let l = Arc::new(Lane { queue: Mutex::new(VecDeque::new()), ready: Notify::new() });
                    lanes.insert(fragment.to_string(), l.clone());
                    tokio::spawn(work(self.clone(), fragment.to_string(), l.clone()));
                    l
                }
            }
        };
        {
            let mut q = lane.queue.lock().expect("lane");
            // A lane this long is a platform that stopped answering; the
            // oldest drafts go first (the next carries the whole text).
            if q.len() >= limits::LANE_MAX {
                if let Some(i) = q.iter().position(|j| matches!(j, Job::Draft { .. })) {
                    q.remove(i);
                }
            }
            assert!(q.len() < limits::LANE_MAX, "a fragment's lane holds at most {} posts", limits::LANE_MAX);
            q.push_back(job);
        }
        lane.ready.notify_one();
    }
}

/// A fragment's lane: its jobs in order, each post retried until the
/// platform takes it (its id makes a retry the same record).
async fn work(lanes: Lanes, fragment: String, lane: Arc<Lane>) {
    let (api, claims, mut stop) = (lanes.api.clone(), lanes.claims.clone(), lanes.stop.clone());
    let mut drafted: HashMap<String, Instant> = HashMap::new();
    // the files this lane attached to asked turns' replies, by turn, until
    // their answer takes them (`Job::Answer`); at most as many turns as are
    // open, the oldest let go
    let mut answer_files: VecDeque<(String, Vec<AttachmentRef>)> = VecDeque::new();
    // bounded by the bridge's life: one job per pass
    loop {
        let job = {
            let mut q = lane.queue.lock().expect("lane");
            let job = q.pop_front();
            // A draft a later draft of the same turn replaces is skipped.
            match job {
                Some(Job::Draft { ref turn, text: Some(_), .. }) if q.iter().any(|j| matches!(j, Job::Draft { turn: t, .. } if t == turn)) => continue,
                j => j,
            }
        };
        let Some(job) = job else {
            tokio::select! {
                _ = lane.ready.notified() => continue,
                _ = crate::net::stopped(&mut stop) => return,
            }
        };
        match job {
            Job::Draft { agent, turn, text } => {
                if text.is_some() {
                    // Within its interval it waits, unless its turn has more
                    // behind it (a newer draft, or its reply or its end):
                    // then it is moot, and waiting would hold that behind it
                    // (a reply waited up to the interval so, and an ask's
                    // answer, in its asker's lane, overtook it).
                    let until = drafted.get(&turn).map(|t| *t + Duration::from_millis(limits::DRAFT_INTERVAL_MS));
                    let mut moot = false;
                    // bounded: each pass ends at the interval's end, or as a
                    // job comes (a lane holds at most LANE_MAX)
                    while let Some(left) = until.map(|u| u.saturating_duration_since(Instant::now())).filter(|l| !l.is_zero()) {
                        if lane.queue.lock().expect("lane").iter().any(|j| j.turn() == Some(turn.as_str())) {
                            moot = true;
                            break;
                        }
                        tokio::select! {
                            _ = tokio::time::sleep(left) => {}
                            _ = lane.ready.notified() => {}
                        }
                    }
                    // the interval out, a newer draft of its turn still goes first
                    if moot || (until.is_some() && lane.queue.lock().expect("lane").iter().any(|j| matches!(j, Job::Draft { turn: t, .. } if *t == turn))) {
                        continue;
                    }
                    drafted.insert(turn.clone(), Instant::now());
                } else {
                    drafted.remove(&turn);
                }
                match api.draft(&agent, &fragment, records::CHAT, &turn, text.as_deref()).await {
                    Ok(()) => {}
                    Err(e) if api::rate_limited(&e) => {}
                    Err(e) => crate::ev!("draft.failed", { "fragment": fragment, "turn": turn, "error": e.to_string() }),
                }
            }
            Job::Post { agent, channel, id, body, files, relay, answers } => {
                let turn = body["turn"].as_str().map(str::to_string);
                // what goes back over SimpleX goes only once it is on the chat
                let (sent, refs, _) = post_attached(&api, &fragment, &agent, channel, &id, body, &files, None, limits::POST_TRIES_MAX, stop.clone()).await;
                if let (Some(text), true, Some(sx)) = (relay, sent.on_chat(), claims.simplex.as_ref()) {
                    sx.reply(&agent, &text, &files).await;
                }
                if let (true, true, Some(turn)) = (answers, sent == Sent::Posted && !refs.is_empty(), turn) {
                    match answer_files.iter_mut().find(|(t, _)| *t == turn) {
                        Some((_, kept)) => kept.extend(refs),
                        None => {
                            if answer_files.len() >= limits::TURNS_OPEN_MAX {
                                answer_files.pop_front();
                            }
                            answer_files.push_back((turn, refs));
                        }
                    }
                }
            }
            Job::Answer { agent, to, turn, id, mut body } => {
                // the files of its turn's replies, all posted before it in
                // this lane: its asker reads them from this chat, as itself
                if let Some(i) = answer_files.iter().position(|(t, _)| *t == turn) {
                    let (_, mut refs) = answer_files.remove(i).expect("found");
                    refs.truncate(limits::ATTACHMENTS_MAX);
                    crate::ev!("answer.files", { "turn": turn, "files": refs.len() });
                    body["files"] = json!(refs);
                }
                lanes.push(&to, Job::Owed { agent, channel: records::TASKS, turn, id, body });
            }
            Job::Owed { agent, channel, turn, id, body } => {
                // Done (answered, or given up after its tries) unless the
                // bridge is stopping: then the turn keeps owing it, and the
                // next life posts it again. An answer (on `tasks`) is never
                // given up: it is its question's only delivery, so it is
                // tried until the platform answers it.
                let tries = if channel == records::TASKS { u32::MAX } else { limits::POST_TRIES_MAX };
                let sent = post(&api, &fragment, &agent, channel, &id, body, &[], None, tries, stop.clone()).await;
                if sent.ended() {
                    let _ = claims.inbox.send(Msg::Input(Input::Posted { turn, id, kept: sent == Sent::Posted })).await;
                }
            }
            Job::Claim { agent, turn, id, body } => {
                let answer = claim(&api, &fragment, &agent, &id, &body, Some(&claims), stop.clone()).await;
                // A closed inbox is an engine that has stopped.
                let _ = claims.inbox.send(Msg::Input(Input::Claimed { turn, answer })).await;
            }
            Job::Fence { agent, turn, prompt, id, body } => {
                // an answer's record, not a turn's claim: posted whatever
                // the hold, so a sleep under way loses no answer given
                let answer = claim(&api, &fragment, &agent, &id, &body, None, stop.clone()).await;
                let _ = claims.inbox.send(Msg::Input(Input::Fenced { turn, prompt, answer })).await;
            }
        }
    }
}

/// A turn's claim, posted unless the computer is held (looked at before
/// each try, so a hold made while a try waits stops the next): the
/// platform's answer, or none. Each try is in flight from its look at the
/// hold to its answer, so the bridge never says `held` with one out. With
/// no `claims`, a post whose answer the engine waits for all the same, the
/// hold aside (a live answer's closure: `Job::Fence`).
#[allow(clippy::too_many_arguments)]
async fn claim(api: &Api, fragment: &str, agent: &str, id: &str, body: &Value, claims: Option<&Claims>, stop: watch::Receiver<bool>) -> ClaimAnswer {
    let mut backoff = Backoff::default();
    for attempt in 1..=limits::POST_TRIES_MAX {
        let answered = {
            let _flight = claims.map(|c| Flight::new(&c.in_flight));
            if let Some(claims) = claims.filter(|c| c.hold.exists()) {
                crate::ev!("claim.held", { "fragment": fragment, "id": id, "hold": claims.hold.display().to_string() });
                return ClaimAnswer::Unanswered;
            }
            api.post(agent, fragment, records::WORK, id, body).await
        };
        match answered {
            Ok(posted) => {
                crate::ev!("claimed", { "fragment": fragment, "id": id, "replayed": posted.replayed, "seq": posted.seq, "attempt": attempt });
                return ClaimAnswer::Ours { seq: posted.seq };
            }
            Err(e) if e.status() == Some(409) => {
                crate::ev!("claim.taken", { "fragment": fragment, "id": id, "why": "another life's claim holds the id" });
                return ClaimAnswer::Theirs;
            }
            Err(e) if e.gone() => {
                // Not the agent's to post in (it left, or is held below
                // editor): an answer, and asking again changes nothing.
                crate::ev!("claim.refused", { "fragment": fragment, "id": id, "error": e.to_string() });
                return ClaimAnswer::Refused;
            }
            Err(e) if e.retryable() && attempt < limits::POST_TRIES_MAX => {
                crate::ev!("claim.retry", { "fragment": fragment, "id": id, "attempt": attempt, "error": e.to_string() });
                if !backoff.wait(stop.clone()).await {
                    return ClaimAnswer::Unanswered;
                }
            }
            Err(e) => {
                // Out of tries, or an answer that is none of the above:
                // nothing is known, so it fails closed. The engine claims it
                // again at its next tick.
                crate::ev!("claim.unanswered", { "fragment": fragment, "id": id, "error": e.to_string() });
                return ClaimAnswer::Unanswered;
            }
        }
    }
    unreachable!("the last try returns")
}

/// Whether another life's cut turn `turn` waited on its person as that
/// life left it (`note::waited`), from `fragment`'s `work` back from its
/// tail to the turn's start: at most one `Budget`, within
/// `NOTE_READ_MS_MAX` (a note's bound), which bounds how long its chat
/// claims nothing (engine.rs, `settling`). One that does not read, or not
/// in time, is taken as not waiting, and its turn is continued as before.
async fn cut_waited(api: &Api, fragment: &str, agent: &str, me: &str, turn: &str) -> bool {
    let read = async {
        let mut budget = Budget::default();
        budget.request()?;
        let tail = api.channels(agent, fragment).await?.into_iter().find(|c| c.name == records::WORK).map_or(0, |c| c.seq);
        let started = |rs: &[Record]| rs.iter().any(|r| r.principal == me && r.body["kind"] == "turn.start" && r.body["turn"] == turn);
        read_back(api, agent, fragment, records::WORK, tail.saturating_add(1), started, &mut budget).await
    };
    match tokio::time::timeout(Duration::from_millis(limits::NOTE_READ_MS_MAX), read).await {
        Ok(Ok((work, _))) => {
            let waited = note::waited(&work, me, turn);
            crate::ev!("cut.read", { "fragment": fragment, "turn": turn, "waited": waited });
            waited
        }
        Ok(Err(e)) => {
            crate::ev!("cut.unread", { "fragment": fragment, "turn": turn, "error": e.why() });
            false
        }
        Err(_) => {
            crate::ev!("cut.unread", { "fragment": fragment, "turn": turn, "error": format!("no answer in {} ms", limits::NOTE_READ_MS_MAX) });
            false
        }
    }
}

/// How a post ended: on the chat (this try's, or an earlier life's under
/// its id), refused for good (out of tries, or no longer the agent's to
/// post in), or not ended, the bridge stopping first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sent {
    /// Appended, or a replay of this body: the platform holds it as ours.
    Posted,
    /// Another life's under the same id (409): on the chat, not this life's.
    Taken,
    Refused,
    Stopped,
}

impl Sent {
    /// Done with, either way: what a turn's owed records wait for.
    pub(crate) fn ended(self) -> bool {
        self != Sent::Stopped
    }

    /// The id is on the chat, this life's body or another's.
    pub(crate) fn on_chat(self) -> bool {
        matches!(self, Sent::Posted | Sent::Taken)
    }
}

/// A post, tried until the platform answers it, or `tries` times on a
/// transport error, 429 or 5xx (a jittered backoff between: lesson 5), or
/// refused at once. A relayed record is signed by its `door` at each try,
/// its files' refs in it (simplex/door.rs).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn post(api: &Api, fragment: &str, agent: &str, channel: &str, id: &str, body: Value, files: &[LocalFile], door: Option<&crate::simplex::door::Key>, tries: u32, stop: watch::Receiver<bool>) -> Sent {
    post_seq(api, fragment, agent, channel, id, body, files, door, tries, stop).await.0
}

/// `post`, and the record's seq on its channel when `Posted`: what a
/// SimpleX link shows its agent working on is named by it (simplex/link.rs).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn post_seq(api: &Api, fragment: &str, agent: &str, channel: &str, id: &str, body: Value, files: &[LocalFile], door: Option<&crate::simplex::door::Key>, tries: u32, stop: watch::Receiver<bool>) -> (Sent, Option<u64>) {
    let (sent, _, seq) = post_attached(api, fragment, agent, channel, id, body, files, door, tries, stop).await;
    (sent, seq)
}

/// `post`, the refs its files went as on the record posted (none when it
/// was not posted, or they were refused), and its seq (when `Posted`).
#[allow(clippy::too_many_arguments)]
async fn post_attached(api: &Api, fragment: &str, agent: &str, channel: &str, id: &str, mut body: Value, files: &[LocalFile], door: Option<&crate::simplex::door::Key>, tries: u32, stop: watch::Receiver<bool>) -> (Sent, Vec<AttachmentRef>, Option<u64>) {
    assert!(tries >= 1, "a post is tried");
    let mut backoff = Backoff::default();
    // its files refused here (an agent that is a viewer of a connector's
    // chat may post there, not upload; a file past what the platform takes
    // through the egress, 413): its words go alone, saying so
    let mut files_refused = false;
    // its files, once uploaded: a retried post sends their refs again,
    // never the bytes (a file may be 256 MiB)
    // (the files stay in their scratch while `files` lives: `LocalFile::pin`)
    let mut done: Option<Vec<AttachmentRef>> = None;
    for attempt in 1..=tries {
        let uploading = match &done {
            _ if files_refused => Ok(Vec::new()),
            Some(refs) => Ok(refs.clone()),
            None => match upload(api, fragment, agent, files).await {
                // a file that could not be read goes unattached, never
                // unsaid (once: a retry sends the same record)
                Ok((refs, unread)) => {
                    if unread > 0 {
                        let which = match (unread, files.len()) {
                            (1, 1) => "Its file".to_string(),
                            (n, all) if n == all => "Its files".to_string(),
                            (n, _) => format!("{n} of its files"),
                        };
                        say_unattached(&mut body, &format!("{which} could not be attached."));
                    }
                    Ok(refs)
                }
                Err(e) => Err(e),
            },
        };
        let uploaded = match uploading {
            Err(e) if matches!(e.status(), Some(403 | 413)) && !files.is_empty() => {
                crate::ev!("upload.refused", { "fragment": fragment, "channel": channel, "id": id, "files": files.len(), "status": e.status() });
                files_refused = true;
                say_unattached(&mut body, &format!("{} could not be attached here.", if files.len() == 1 { "Its file" } else { "Its files" }));
                Ok(Vec::new())
            }
            other => other,
        };
        let mut attached = Vec::new();
        let result = match uploaded {
            Ok(refs) => {
                done = Some(refs.clone());
                if !refs.is_empty() {
                    body["attachments"] = json!(refs);
                }
                attached = refs;
                if let Some(door) = door {
                    door.seal(&mut body, fragment, channel, id, crate::log::now_ms() as i64);
                }
                api.post(agent, fragment, channel, id, &body).await
            }
            Err(e) => Err(e),
        };
        match result {
            Ok(posted) => {
                crate::ev!("posted", { "fragment": fragment, "channel": channel, "id": id, "replayed": posted.replayed, "attempt": attempt });
                return (Sent::Posted, attached, posted.seq);
            }
            Err(e) if e.retryable() && attempt < tries => {
                crate::ev!("post.retry", { "fragment": fragment, "id": id, "attempt": attempt, "error": e.to_string() });
                if !backoff.wait(stop.clone()).await {
                    return (Sent::Stopped, Vec::new(), None);
                }
            }
            Err(e) if e.status() == Some(409) => {
                // Another life posted the id with another body: the end of a
                // turn that life ended, or the records of one it claimed
                // (one life per turn). Never retried.
                crate::ev!("post.taken", { "fragment": fragment, "channel": channel, "id": id });
                return (Sent::Taken, Vec::new(), None);
            }
            Err(e) => {
                // Out of tries, or a 403/404: it is no longer the agent's to
                // post in.
                crate::ev!("post.failed", { "fragment": fragment, "channel": channel, "id": id, "error": e.to_string() });
                return (Sent::Refused, Vec::new(), None);
            }
        }
    }
    unreachable!("the last try returns")
}

/// A reply's words, and a line in parentheses after them saying why it
/// carries fewer files than it was sent with.
fn say_unattached(body: &mut Value, why: &str) {
    let said = body["text"].as_str().unwrap_or("").trim_end().to_string();
    body["text"] = json!(format!("{said}{}({why})", if said.is_empty() { "" } else { "\n\n" }));
}

/// Uploads a reply's files as the fragment's blobs, each streamed from
/// disk (transfer.rs): their refs, and how many could not be read (gone,
/// empty, or past the bound), which its post says.
async fn upload(api: &Api, fragment: &str, agent: &str, files: &[LocalFile]) -> Result<(Vec<AttachmentRef>, usize), ApiError> {
    let (mut refs, mut unread) = (Vec::new(), 0);
    for f in files.iter().take(limits::ATTACHMENTS_MAX) {
        let (sha, size) = match crate::transfer::hash_file(&f.path).await {
            Ok(hashed) => hashed,
            Err(e) => {
                crate::ev!("attachment.unattached", { "name": f.name, "why": e.to_string() });
                unread += 1;
                continue;
            }
        };
        api.put_blob_file(agent, fragment, &sha, &f.media_type, &f.path, size).await?;
        refs.push(AttachmentRef { sha256: sha, size, media_type: f.media_type.clone(), name: f.name.clone() });
    }
    Ok((refs, unread))
}

// ---- the runtime's commands ----

/// The turns this life holds, from their claim (`claimed`) until the
/// engine runs them no more (`ended`): one let go while it was made ready
/// (its agent gone from its chat, whose place closed its ask, so its calls
/// would be held to nothing) never reaches its runtime (`send_held`), one
/// lock deciding each.
#[derive(Clone, Default)]
struct Held {
    open: Arc<Mutex<HashSet<String>>>,
}

impl Held {
    fn claimed(&self, turn: &str) {
        self.open.lock().expect("held").insert(turn.to_string());
    }

    /// Those `gone` says the engine runs no more, let go (bounded: the
    /// turns open).
    fn ended(&self, gone: impl Fn(&str) -> bool) {
        self.open.lock().expect("held").retain(|t| !gone(t));
    }

    /// `send`, while `turn` is held: under the lock `ended` takes, so it is
    /// not let go between the look and the send. False, nothing sent, once
    /// it is not.
    fn send_held(&self, turn: &str, send: impl FnOnce()) -> bool {
        let open = self.open.lock().expect("held");
        if !open.contains(turn) {
            return false;
        }
        send();
        true
    }
}

/// Commands to the runtime in order; a turn's attachments are downloaded,
/// and its note read from its chat's journal, before it is handed (so a Stop
/// never overtakes its Start), as an answer's are before it is. A turn
/// whose runtime is current once it has it is due its marker (`Marks`).
struct RuntimeLane {
    tx: mpsc::UnboundedSender<Command>,
}

impl RuntimeLane {
    /// One runtime's lane: a turn's commands all go to one runtime, so they
    /// keep the engine's order, and a runtime slow to read its commands
    /// holds no other's.
    #[allow(clippy::too_many_arguments)]
    fn spawn(serves: &str, api: Api, to_runtime: mpsc::Sender<Command>, memory: Option<Memory>, marks: Marks, scratch: Arc<Scratch>, turn_files: TurnFiles, held: Held, inbox: mpsc::Sender<Msg>) -> RuntimeLane {
        let serves = serves.to_string();
        let (tx, mut rx) = mpsc::unbounded_channel::<Command>();
        tokio::spawn(async move {
            // bounded by the engine: ends when it drops its sender
            while let Some(mut c) = rx.recv().await {
                // an answer's files, downloaded as a turn's are, then named
                // in its words with where each is (`with_files`)
                let keep = |turn: &str, files: &[LocalFile]| turn_files.lock().expect("turn files").entry(turn.to_string()).or_default().extend(files.iter().map(|f| f.pin.clone()));
                match &mut c {
                    Command::Tell { turn, text, attached, files: told, .. } => {
                        if let Some(a) = attached.take() {
                            let files = download(&api, &a.agent, &a.fragment, &a.refs, &scratch).await;
                            keep(turn, &files);
                            *text = crate::runtime::with_files(text, &a.by_name, a.refs.len(), &files);
                            *told = files;
                        }
                    }
                    Command::Answer { turn, words, attached, .. } => {
                        if let Some(a) = attached.take() {
                            let files = download(&api, &a.agent, &a.fragment, &a.refs, &scratch).await;
                            keep(turn, &files);
                            *words = Some(crate::runtime::with_files(words.as_deref().unwrap_or(""), &a.by_name, a.refs.len(), &files));
                        }
                    }
                    _ => {}
                }
                if let Command::Start(ts) = &mut c {
                    // what its runtime last took here: its marker, or one a
                    // hold keeps from its memory still (`Marks::seen`)
                    let memory = memory.as_ref().map(|m| m(&ts.agent.fragment));
                    let seen = memory.as_ref().map(|m| marks.seen(m, &ts.fragment));
                    let note = async {
                        let read = tokio::time::timeout(Duration::from_millis(limits::NOTE_READ_MS_MAX), note_for(&api, ts, seen)).await;
                        read.unwrap_or_else(|_| {
                            crate::ev!("note.unread", { "turn": ts.turn, "why": "the journal answered too slowly" });
                            (None, None)
                        })
                    };
                    let quote = async {
                        let seq = ts.reply_to?;
                        let read = tokio::time::timeout(Duration::from_millis(limits::NOTE_READ_MS_MAX), quote_of(&api, ts, seq)).await;
                        read.unwrap_or_else(|_| {
                            crate::ev!("quote.unread", { "turn": ts.turn, "seq": seq, "why": "the chat answered too slowly" });
                            None
                        })
                    };
                    let (files, (note, due), quote) = tokio::join!(download(&api, &ts.agent.fragment, ts.attachments_in.as_deref().unwrap_or(&ts.fragment), &ts.attachments, &scratch), note, quote);
                    // due before its runtime hears of it, which may say at once
                    if let (Some(m), Some(told)) = (memory, due) {
                        marks.due(&ts.turn, m, &ts.fragment, told);
                    }
                    keep(&ts.turn, &files);
                    ts.files = files;
                    // its disk first (filling: make room), its age (a late
                    // message's), then a late card answer's turn's own note
                    // (engine.rs `hand`), then its room (where, and what was
                    // said there just before), then the journal's
                    let notes: Vec<String> = [ts.disk.take(), ts.age.take(), ts.note.take(), ts.place.take(), note].into_iter().flatten().collect();
                    ts.note = (!notes.is_empty()).then(|| notes.join("\n\n"));
                    // (its own, a card's turn, in the cut note's place; a
                    // room's in a history's or a recap's: `note_for`)
                    assert!(ts.note.as_ref().is_none_or(|n| n.len() <= limits::DISK_NOTE_MAX_BYTES + limits::AGE_NOTE_MAX_BYTES + limits::HISTORY_NOTE_MAX_BYTES + limits::NOTE_MAX_BYTES + 8), "a turn's notes are bounded");
                    ts.quote = quote;
                }
                // room for it first, then at once to its runtime while its
                // engine still holds it: nothing waits between the two
                let Ok(room) = to_runtime.reserve().await else { return };
                let Command::Start(ts) = &c else {
                    room.send(c);
                    continue;
                };
                let turn = ts.turn.clone();
                if !held.send_held(&turn, move || room.send(c)) {
                    // let go while it was made ready (its agent gone from
                    // its chat, whose place closed its ask): it never runs
                    // (FIN-720). Its end is stale to the engine, which let it go.
                    crate::ev!("turn.discarded", { "turn": turn, "why": "let go before it reached its runtime" });
                    let end = Event::End { turn, outcome: records::Outcome::Stopped };
                    let _ = inbox.send(Msg::Input(Input::Runtime { runtime: serves.clone(), event: end })).await;
                }
            }
        });
        RuntimeLane { tx }
    }

    fn push(&self, c: Command) {
        // The engine bounds its open turns, and so the commands in flight.
        let _ = self.tx.send(c);
    }
}

/// The markers of each runtime's memory (crate::seen), each moved to a
/// turn once its runtime has it (`Event::Taken`: never before, so the
/// runtime's memory holds it first), and never under a hold: a save never
/// holds a marker newer than the runtime's own copies, which the hold took
/// first (docs/computers.md, "The hold"). A turn is due its marker only
/// when what its runtime missed was told (`note_for`). One that its runtime
/// ended without taking (stopped while it signed in, refused) moves it too,
/// when that memory was current before it: the turn never reached it. One
/// that was to tell it the chat does not: it never heard it. A write that
/// fails tells the turn after the chat again, never less.
#[derive(Clone)]
struct Marks {
    due: Arc<Mutex<MarksDue>>,
    /// One write of the markers at a time, so an older never lands last.
    writing: Arc<Mutex<()>>,
    held: watch::Receiver<bool>,
}

/// A runtime's memory, and a chat in it.
type MemoryChat = (PathBuf, String);

/// By turn, where each due one's marker is, and whether it tells the chat;
/// and the markers to write, each with the marker its memory held as its
/// turn was taken (`seen`: a memory lost since is not hidden).
#[derive(Default)]
struct MarksDue {
    due: HashMap<String, (MemoryChat, bool)>,
    ready: BTreeMap<MemoryChat, (String, Option<String>)>,
}

impl Marks {
    fn new(held: watch::Receiver<bool>) -> Marks {
        Marks { due: Arc::default(), writing: Arc::default(), held }
    }

    /// One turn of an agent runs in a chat at a time: one due there before
    /// is over, its runtime's word on it lost (a turn the engine let go of).
    fn due(&self, turn: &str, memory: PathBuf, chat: &str, told: bool) {
        let at = (memory, chat.to_string());
        let mut d = self.due.lock().expect("marks");
        d.due.retain(|_, (a, _)| *a != at);
        d.due.insert(turn.to_string(), (at, told));
    }

    /// Its runtime took the turn (`taken`), or ended it, taken or never.
    fn taken(&self, turn: &str, taken: bool) {
        let Some((at, told)) = self.due.lock().expect("marks").due.remove(turn) else { return };
        if taken || !told {
            let on_disk = crate::seen::read(&at.0, &at.1);
            let mut d = self.due.lock().expect("marks");
            // one still waiting there was taken over the same marker
            let before = d.ready.get(&at).map_or(on_disk, |(_, b)| b.clone());
            d.ready.insert(at, (turn.to_string(), before));
        }
        self.write();
    }

    /// What the runtime last took in `chat` in this life: a marker a hold
    /// keeps from its memory still, or one being written (a save after each
    /// turn holds it often, and the turn after must not be told the chat
    /// for it), while its memory holds the marker it held then; else the
    /// marker in its memory.
    fn seen(&self, memory: &Path, chat: &str) -> Option<String> {
        let waiting = self.due.lock().expect("marks").ready.get(&(memory.to_path_buf(), chat.to_string())).cloned();
        let on_disk = crate::seen::read(memory, chat);
        match waiting {
            Some((turn, before)) if before == on_disk => Some(turn),
            _ => on_disk,
        }
    }

    /// Each waiting marker into its memory, unless held; each stays waiting
    /// (`seen`) until it is written, or its write failed. One whose memory
    /// no longer holds the marker it held then (lost meanwhile) is not
    /// written: that memory never had the turn.
    fn write(&self) {
        if *self.held.borrow() {
            return;
        }
        let _one = self.writing.lock().expect("marks' writes");
        let ready = self.due.lock().expect("marks").ready.clone();
        for ((memory, chat), (turn, before)) in ready {
            if crate::seen::read(&memory, &chat) != before {
                crate::ev!("seen.unwritten", { "turn": turn, "fragment": chat, "why": "its memory changed while it waited" });
            } else if let Err(e) = crate::seen::write(&memory, &chat, &turn) {
                crate::ev!("seen.unwritten", { "turn": turn, "fragment": chat, "error": e.to_string() });
            }
            let mut d = self.due.lock().expect("marks");
            let at = (memory, chat);
            if d.ready.get(&at).is_some_and(|(t, _)| *t == turn) {
                d.ready.remove(&at);
            }
        }
    }

    /// Writes what waited on each hold once it is gone, for the bridge's
    /// life.
    async fn after_holds(mut self) {
        // bounded by the bridge: ends when the hold's watch does
        while self.held.changed().await.is_ok() {
            self.write();
        }
    }
}

/// The message a turn's message quotes (`reply_to`, a seq on the chat's
/// `chat`), read as the agent: its text (a command as typed; a file with no
/// words, its names), cut to `QUOTE_TEXT_MAX_BYTES`, and whether it is the
/// agent's own. `None` when it is not there, is no message, or the chat did
/// not answer: a turn is never held back for its quote.
async fn quote_of(api: &Api, ts: &TurnStart, seq: u64) -> Option<Quote> {
    let page = api.records(&ts.agent.fragment, &ts.fragment, records::CHAT, seq.saturating_sub(1), 1).await.map_err(|e| crate::ev!("quote.unread", { "turn": ts.turn, "seq": seq, "error": e.to_string() })).ok()?;
    let r = page.records.into_iter().find(|r| r.seq == seq)?;
    let text = match records::said(&r.body) {
        records::Said::Message(m) if !m.text.trim().is_empty() => m.text,
        records::Said::Message(m) => m.attachments.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", "),
        records::Said::Command(c) if c.args.is_empty() => format!("/{}", c.name),
        records::Said::Command(c) => format!("/{} {}", c.name, c.args),
        _ => String::new(),
    };
    if text.trim().is_empty() {
        crate::ev!("quote.none", { "turn": ts.turn, "seq": seq, "why": "it quotes no message" });
        return None;
    }
    // a room's words are told only in it, and the chat's only outside any
    // room: what the record itself says, so nothing else need be read
    if room_of(&r, &ts.agent) != ts.room {
        crate::ev!("quote.none", { "turn": ts.turn, "seq": seq, "why": "it quotes another room's words" });
        return None;
    }
    let id = records::turn_id(&ts.agent.fragment, &ts.fragment, records::CHAT, seq);
    Some(Quote { id, text: records::cut_bytes(&text, limits::QUOTE_TEXT_MAX_BYTES), own: own_words(&r.principal, &r.body, &ts.agent) })
}

/// The room of the agent's door a `chat` record was said in, as the record
/// itself says (docs/chat-records.md, "A message heard in a room"): the
/// agent's own reply names its turn's (`room`), and a record the platform
/// stamped a door's names its `room`. Any other record is the chat's own,
/// in no room, whatever it claims.
fn room_of(r: &Record, agent: &crate::runtime::Agent) -> Option<String> {
    if r.by(&agent.identity) {
        return r.body.get("room").and_then(Value::as_str).filter(|id| records::valid_token(id, 64)).map(str::to_string);
    }
    match records::said(&r.body) {
        records::Said::Message(m) if r.by_door() => m.room.map(|room| room.id),
        _ => None,
    }
}

/// Whether a record `principal` posted is `agent`'s own words (a quote of
/// it is `reply_to.is_own`): what it posted, but for a message it relays
/// from its owner (docs/chat-records.md, "A relayed message"), which are
/// its owner's.
fn own_words(principal: &str, body: &Value, agent: &crate::runtime::Agent) -> bool {
    note::own_words(principal, body, &agent.identity, &agent.owner)
}

/// A message's attachments, from the chat's blobs to scratch files, each
/// streamed (transfer.rs), and each pinned while any copy of it lives (so
/// one downloaded never goes for the next); one that does not download is
/// left out, and the runtime is told how many (`with_files`).
async fn download(api: &Api, agent: &str, fragment: &str, refs: &[AttachmentRef], scratch: &Scratch) -> Vec<LocalFile> {
    let mut out = Vec::new();
    for r in refs.iter().take(limits::ATTACHMENTS_MAX) {
        match crate::transfer::download(api, agent, fragment, r, scratch).await {
            Ok((path, used)) => out.push(LocalFile { path, media_type: r.media_type.clone(), name: r.name.clone(), size: r.size, pin: Kept(Some(Arc::new(used))) }),
            Err(e) => crate::ev!("attachment.unread", { "sha256": r.sha256, "size": r.size, "error": e.to_string() }),
        }
    }
    out
}

// ---- the journal read back: a turn's note (note.rs), a late card answer (cards.rs) ----

/// Records of `fragment`'s `channel` with a seq below `before`, oldest
/// first: read back a page (`NOTE_PAGE_RECORDS`) at a time, each whole and
/// within `budget` (history.rs), until `enough` says the records read
/// answer, the channel's first record is read, or `NOTE_SCAN_RECORDS_MAX`
/// are. With whether they reach back to its start.
async fn read_back(api: &Api, agent: &str, fragment: &str, channel: &str, before: u64, enough: impl Fn(&[Record]) -> bool, budget: &mut Budget) -> Result<(Vec<Record>, bool), Unavailable> {
    read_pages(api, agent, fragment, channel, before, (limits::NOTE_PAGE_RECORDS, limits::NOTE_SCAN_RECORDS_MAX), enough, budget).await
}

/// `read_back`, a page of `scan.0` records at a time, at most `scan.1`.
#[allow(clippy::too_many_arguments)]
async fn read_pages(api: &Api, agent: &str, fragment: &str, channel: &str, before: u64, scan: (u32, usize), enough: impl Fn(&[Record]) -> bool, budget: &mut Budget) -> Result<(Vec<Record>, bool), Unavailable> {
    let (page_records, most) = scan;
    assert!((1..=limits::NOTE_PAGE_RECORDS).contains(&page_records) && page_records as usize <= most, "a scan reads whole pages");
    let mut got: Vec<Record> = Vec::new();
    // the newest seq not read yet
    let mut upto = before.saturating_sub(1);
    // bounded by `most`: each pass reads a page further back
    loop {
        if upto == 0 {
            return Ok((got, true));
        }
        if enough(&got) || got.len() >= most {
            return Ok((got, false));
        }
        let after = upto.saturating_sub(u64::from(page_records));
        let (page, size) = api.history_records(agent, fragment, channel, after, page_records, budget.request()?).await?;
        budget.bytes(size)?;
        budget.page(&page.records, channel, after, upto)?;
        let mut older: Vec<Record> = page.records.into_iter().filter(|r| r.seq <= upto).collect();
        older.append(&mut got);
        got = older;
        upto = after;
    }
}

/// The journal a late card answer is checked against (cards.rs), at most
/// one `Budget`: `work` back from its tail to the card's turn's start;
/// `chat` back from the answer to before the card (and to the turn's
/// cause, when it is this chat's); and that cause, read alone when it is
/// further back or elsewhere (context: none when it does not read). A card
/// further back than a read goes is `Budget`, final; a call that failed
/// is `Read`, read again by the follower.
async fn card_history(api: &Api, agent: &Agent, fragment: &str, record: &Record) -> Result<crate::history::Journal, Unavailable> {
    let records::Said::PromptResponse { prompt, card, .. } = records::said(&record.body) else { unreachable!("feed reads a card's answer alone") };
    let me = agent.identity.as_str();
    let mut budget = Budget::default();
    budget.request()?;
    let tail = api.channels(&agent.fragment, fragment).await?.into_iter().find(|c| c.name == records::WORK).map_or(0, |c| c.seq);
    let card_of = |r: &Record| r.principal == me && r.body["kind"] == "turn.prompt" && r.body["prompt"] == prompt.as_str() && card.as_ref().is_none_or(|c| r.body["turn"] == c.turn.as_str());
    let start_of = |rs: &[Record], turn: &Value| rs.iter().position(|s| s.principal == me && s.body["kind"] == "turn.start" && &s.body["turn"] == turn);
    let started = |rs: &[Record]| rs.iter().filter(|r| card_of(r)).any(|p| start_of(rs, &p.body["turn"]).is_some());
    let (work, from_start) = read_back(api, &agent.fragment, fragment, records::WORK, tail.saturating_add(1), started, &mut budget).await?;
    let Some(asked) = work.iter().find(|r| card_of(r) && start_of(&work, &r.body["turn"]).is_some()) else {
        return Err(if from_start { Unavailable::Missing } else { Unavailable::Budget });
    };
    let start = &work[start_of(&work, &asked.body["turn"]).expect("found")];
    let cause = serde_json::from_value::<Cause>(start.body["cause"].clone()).ok();
    let in_chat = cause.as_ref().filter(|c| c.fragment == fragment && c.channel == records::CHAT).map(|c| c.seq);
    let reached = |r: &Record| r.at < asked.at;
    let (chat, from_start) = read_back(api, &agent.fragment, fragment, records::CHAT, record.seq.saturating_add(1), |rs| rs.first().is_some_and(|r| reached(r) && in_chat.is_none_or(|seq| r.seq <= seq)), &mut budget).await?;
    if !from_start && !chat.first().is_some_and(reached) {
        return Err(Unavailable::Budget);
    }
    let mut said = None;
    if let Some(c) = &cause {
        said = chat.iter().find(|r| in_chat == Some(r.seq)).cloned();
        if said.is_none() {
            let one = async {
                let (page, _) = api.history_records(&agent.fragment, &c.fragment, &c.channel, c.seq.saturating_sub(1), 1, budget.request()?).await?;
                Ok::<_, Unavailable>(page.records.into_iter().find(|r| r.seq == c.seq))
            };
            said = one.await.unwrap_or_else(|e| {
                crate::ev!("card.cause_unread", { "agent": agent.fragment, "fragment": fragment, "seq": record.seq, "why": e.why() });
                None
            });
        }
    }
    Ok(crate::history::Journal { work, chat, cause: said })
}

/// The note a turn carries (note.rs): at the agent's first turn in a chat
/// continued from its owner's Session Archive, what was said there
/// (`history_note`, at most `HISTORY_NOTE_MAX_BYTES`); what a restart cut
/// of the agent's turn before it in the chat (`cut_note`); and, when its
/// runtime's memory of the chat is behind, the chat (`forgotten_note`, at
/// most `HISTORY_NOTE_MAX_BYTES`), each from the chat's journal. Behind: a
/// turn of the agent's there ran after `seen`, what its runtime was last
/// handed there (crate::seen; `None`: it keeps no memory), as `before`
/// reads it. A runtime behind ran turns there, so it is not told a
/// history, which is a first turn's alone. `None` when there is none, or
/// the journal did not answer: a turn is never held back for its note. A
/// late card answer's turn carries its card's turn as its note already
/// (`TurnStart::note`), in the cut note's place: that turn is the one a
/// restart cut, most often, and is told once. With it, whether its runtime
/// is current once it has the turn (`Some`), and whether only by being told
/// the chat (`true`: then only taking the turn makes it so). `None` when
/// whether it was behind did not read, or the journal read does not reach
/// far enough to say, or what it missed did not read: its marker stays, and
/// the next turn is asked again.
async fn note_for(api: &Api, ts: &TurnStart, seen: Option<Option<String>>) -> (Option<String>, Option<bool>) {
    // a turn in a room (`TurnStart::room`) is told its room alone (`place`):
    // never the chat's history or recap, nor another turn's cut, which may
    // be another room's talk; only, continuing its own cut turn, that turn.
    // Its marker (the chat's own conversation's) stays as it is: a room's
    // turn says nothing of what that conversation holds
    if ts.room.is_some() {
        let cut = match ts.continues {
            Some(_) => cut_note(api, ts, None).await,
            None => None,
        };
        return (cut, None);
    }
    let (before, history) = tokio::join!(before(api, ts, seen.as_ref().map(Option::as_deref)), history_note(api, ts));
    let (before, behind) = before.map_or((None, None), |(b, behind)| (Some(b), behind));
    if behind == Some(true) {
        crate::ev!("note.behind", { "turn": ts.turn, "fragment": ts.fragment, "seen": seen });
    }
    let cut = async { if ts.note.is_some() { None } else { cut_note(api, ts, before.as_ref()).await } };
    let forgot = async { if behind == Some(true) { forgotten_note(api, ts).await } else { Some(None) } };
    let (cut, forgot) = tokio::join!(cut, forgot);
    assert!(history.is_none() || behind != Some(true), "a history or a recap, never both");
    let due = behind.and(forgot.as_ref()).map(Option::is_some);
    let note = [history, cut, forgot.flatten()].into_iter().flatten().collect::<Vec<_>>().join("\n\n");
    assert!(note.len() <= limits::HISTORY_NOTE_MAX_BYTES + limits::NOTE_MAX_BYTES + 2, "a turn's notes are bounded");
    ((!note.is_empty()).then_some(note), due)
}

/// What a chat continued from its owner's Session Archive was (note.rs,
/// `history`), at the agent's first turn there: no turn of its own started
/// in the chat before this one's claim (its `work` read back to the
/// channel's start), and the chat's first records hold its owner's
/// `history`. `None` otherwise, or when the chat did not answer.
async fn history_note(api: &Api, ts: &TurnStart) -> Option<String> {
    let claim = ts.claim_seq?;
    let (agent, chat, me) = (ts.agent.fragment.as_str(), ts.fragment.as_str(), ts.agent.identity.as_str());
    let unread = |e: Unavailable| crate::ev!("note.unread", { "turn": ts.turn, "history": true, "error": e.why() });
    let started = |rs: &[Record]| rs.iter().any(|r| r.principal == me && r.body["kind"] == "turn.start");
    let (work, from_start) = read_back(api, agent, chat, records::WORK, claim, started, &mut Budget::default()).await.map_err(unread).ok()?;
    if started(&work) || !from_start {
        return None;
    }
    let first = api.records(agent, chat, records::CHAT, 0, limits::HISTORY_SCAN_RECORDS).await.map_err(|e| unread(e.into())).ok()?;
    let text = first.records.iter().find_map(|r| note::history(r, &ts.agent.owner))?;
    crate::ev!("note", { "turn": ts.turn, "history": true, "bytes": text.len() });
    Some(text)
}

/// The chat, told to a runtime whose memory of it is behind (`note_for`;
/// note.rs, `exchanges` and `recap`): its messages before the turn's own
/// (for a turn no message of this chat started, those said by its claim),
/// since the agent joined (its `members` row) and its owner's newest `/new`
/// it ran, read back from `chat` until the note is full; `work` back from
/// the claim to their turns' starts, for their tools and that `/new`; and
/// the names of whoever else said them (`__people`, within the note's own
/// time; unread, they are `Someone`). One `Budget`, each read complete or
/// none. `Some(None)` when there is nothing to tell; `None` when the chat
/// did not answer.
async fn forgotten_note(api: &Api, ts: &TurnStart) -> Option<Option<String>> {
    let claim = ts.claim_seq?;
    let (agent, chat, me, owner) = (ts.agent.fragment.as_str(), ts.fragment.as_str(), ts.agent.identity.as_str(), ts.agent.owner.as_str());
    let began = tokio::time::Instant::now();
    let unread = |e: Unavailable| crate::ev!("note.unread", { "turn": ts.turn, "forgotten": true, "error": e.why() });
    // the turn's claim names what started it; the agent's row, when it joined
    let (claimed, members) = tokio::join!(api.records(agent, chat, records::WORK, claim.saturating_sub(1), 1), api.members(agent, chat));
    let claimed = claimed.map_err(|e| unread(e.into())).ok()?.records.into_iter().find(|r| r.seq == claim && r.principal == me && r.body["kind"] == "turn.start" && r.body["turn"] == ts.turn.as_str());
    let since = members.map_err(|e| unread(e.into())).ok()?.into_iter().find(|m| m.principal == me).map(|m| m.added_at);
    let (Some(claimed), Some(since)) = (claimed, since) else {
        crate::ev!("note.unread", { "turn": ts.turn, "forgotten": true, "why": "its claim, or its agent's membership, is not where the turn says" });
        return None;
    };
    let cause = serde_json::from_value::<Cause>(claimed.body["cause"].clone()).ok();
    let in_chat = cause.as_ref().filter(|c| c.fragment == chat && c.channel == records::CHAT).map(|c| c.seq);
    let until = if in_chat.is_some() { i64::MAX } else { claimed.at };
    let mut budget = Budget::default();
    let before = match in_chat {
        Some(seq) => seq,
        None => {
            budget.request().map_err(unread).ok()?;
            api.channels(agent, chat).await.map_err(|e| unread(e.into())).ok()?.into_iter().find(|c| c.name == records::CHAT).map_or(0, |c| c.seq).saturating_add(1)
        }
    };
    let full = |rs: &[Record]| {
        let (said, begins) = note::exchanges(rs, me, owner, since, until);
        begins || note::recap_bytes(&said) >= limits::HISTORY_NOTE_MAX_BYTES
    };
    // small pages: a page of the chat's longest records is one answer still
    let (read, from_start) = read_pages(api, agent, chat, records::CHAT, before, (limits::RECAP_PAGE_RECORDS, limits::RECAP_SCAN_RECORDS), full, &mut budget).await.map_err(unread).ok()?;
    let (mut said, mut begins) = note::exchanges(&read, me, owner, since, until);
    let Some(oldest) = said.first().map(|r| r.at) else {
        crate::ev!("note.none", { "turn": ts.turn, "forgotten": true, "why": "nothing said here before it to tell" });
        return Some(None);
    };
    // their turns' starts and steps: `work` back from the claim to before
    // the oldest of them, and to the start of each turn a reply names
    let replied: Vec<&str> = said.iter().filter(|r| note::own_words(&r.principal, &r.body, me, owner)).filter_map(|r| r.body["turn"].as_str()).collect();
    let started = |rs: &[Record]| rs.first().is_some_and(|r| r.at < oldest) && replied.iter().all(|t| rs.iter().any(|r| r.principal == me && r.body["kind"] == "turn.start" && r.body["turn"] == *t));
    // and whoever else said them, by name, beside it: a name not read in
    // time is `Someone`, and the note goes on
    let mut others: Vec<String> = said.iter().map(|r| r.principal.clone()).filter(|p| p != me && p != owner).collect();
    others.sort();
    others.dedup();
    let names = async {
        if others.is_empty() {
            return BTreeMap::new();
        }
        // within the note's own time, the recap's spare kept
        let by = (began + Duration::from_millis(limits::NOTE_READ_MS_MAX - limits::RECAP_SPARE_MS)).min(tokio::time::Instant::now() + Duration::from_millis(limits::NAMES_READ_MS_MAX));
        let read = tokio::time::timeout_at(by, api.people(agent, chat, &others)).await;
        read.map_err(|_| "the names answered too slowly".to_string()).and_then(|r| r.map_err(|e| e.to_string())).unwrap_or_else(|why| {
            crate::ev!("note.names_unread", { "turn": ts.turn, "why": why });
            BTreeMap::new()
        })
    };
    let (work, names) = tokio::join!(read_back(api, agent, chat, records::WORK, claim, started, &mut budget), names);
    let work = work.map_err(unread).ok()?.0;
    // a `/new` it ran began its runtime's conversation again (one naming no
    // agent was the lead's then): nothing before it is told, nor what it
    // said of the `/new` itself (a new conversation is behind nothing)
    if let Some(seq) = note::restarted(&read, &work, me, owner, chat) {
        let new = records::turn_id(agent, chat, records::CHAT, seq);
        said.retain(|r| r.seq > seq && r.body["turn"] != new.as_str());
        begins = true;
    }
    let Some(text) = note::recap(&said, &work, me, owner, &names, chat, begins || from_start) else {
        crate::ev!("note.none", { "turn": ts.turn, "forgotten": true, "why": "nothing said here since its /new to tell" });
        return Some(None);
    };
    crate::ev!("note", { "turn": ts.turn, "forgotten": true, "messages": said.len(), "bytes": text.len() });
    Some(Some(text))
}

/// What the journal says of the agent's turns before this one in its chat
/// (`work` read back from the turn's claim): its turn before (note.rs
/// `previous`), and whether its runtime, last handed `seen` there
/// (crate::seen; `None`: it keeps no memory), missed one that ran (note.rs
/// `behind`; `None` when the read does not reach far enough to say, as the
/// turn before may not: `Unread`). `None` when the journal did not answer.
async fn before(api: &Api, ts: &TurnStart, seen: Option<Option<&str>>) -> Option<(note::Before, Option<bool>)> {
    let claim = ts.claim_seq?;
    let (agent, chat, me) = (ts.agent.fragment.as_str(), ts.fragment.as_str(), ts.agent.identity.as_str());
    let unread = |e: Unavailable| crate::ev!("note.unread", { "turn": ts.turn, "error": e.why() });
    let known = |rs: &[Record]| note::previous(rs, me, false) != note::Before::Unread && seen.is_none_or(|s| note::behind(rs, me, s, false).is_some());
    let (work, from_start) = read_back(api, agent, chat, records::WORK, claim, known, &mut Budget::default()).await.map_err(unread).ok()?;
    let before = note::previous(&work, me, from_start);
    if before == note::Before::Unread {
        crate::ev!("note.unread", { "turn": ts.turn, "why": "the agent's turn before is further back than a note reads", "read": work.len() });
    }
    let behind = match seen {
        Some(s) => note::behind(&work, me, s, from_start),
        None => Some(false),
    };
    Some((before, behind))
}

/// The note of a cut turn (note.rs), from its chat's journal alone: the
/// agent's turn before it there (`before`; a continuation's, the turn it
/// continues, read back to it); when a restart cut that turn, the record it
/// answered and what it had replied (`chat` back from its tail to that
/// turn's cause, or its start). `None` when nothing was cut, or the journal
/// did not answer.
async fn cut_note(api: &Api, ts: &TurnStart, before: Option<&note::Before>) -> Option<String> {
    let claim = ts.claim_seq?;
    let (agent, chat, me) = (ts.agent.fragment.as_str(), ts.fragment.as_str(), ts.agent.identity.as_str());
    let unread = |e: Unavailable| crate::ev!("note.unread", { "turn": ts.turn, "error": e.why() });
    // a cut turn's continuation is told of that turn, whatever ran between
    // (engine.rs, `continue_turn`); any other turn, of the agent's turn
    // before it when that one was cut
    let cut = match ts.continues.as_deref() {
        Some(continues) => {
            let started = |rs: &[Record]| rs.iter().any(|r| r.principal == me && r.body["kind"] == "turn.start" && r.body["turn"] == continues);
            let (work, _) = read_back(api, agent, chat, records::WORK, claim, started, &mut Budget::default()).await.map_err(unread).ok()?;
            let Some(c) = note::turn(&work, me, continues) else {
                crate::ev!("note.unread", { "turn": ts.turn, "why": "the cut turn it continues is further back than a note reads", "read": work.len() });
                return None;
            };
            c
        }
        None => match before? {
            note::Before::Cut(c) => c.clone(),
            note::Before::Kept | note::Before::Unread => return None,
        },
    };
    // the cut turn's replies, from the chat's tail back to its cause (or,
    // for a routine, to its start: a reply comes after its turn's claim);
    // what it asked and said are the note's detail, so one that does not
    // read leaves the note without it
    let in_chat = cut.cause.fragment == chat && cut.cause.channel == records::CHAT;
    let reached = |r: &Record| r.at < cut.started_at || (in_chat && r.seq <= cut.cause.seq);
    let said = async {
        let tail = api.channels(agent, chat).await?.into_iter().find(|c| c.name == records::CHAT).map_or(0, |c| c.seq);
        read_back(api, agent, chat, records::CHAT, tail + 1, |rs| rs.first().is_some_and(reached), &mut Budget::default()).await
    };
    let said: Vec<Record> = said.await.map_err(unread).map(|(rs, _)| rs).unwrap_or_default();
    let mut cause = said.iter().find(|r| in_chat && r.seq == cut.cause.seq).cloned();
    if cause.is_none() {
        cause = api.records(agent, &cut.cause.fragment, &cut.cause.channel, cut.cause.seq.saturating_sub(1), 1).await.map_err(|e| unread(e.into())).ok().and_then(|p| p.records.into_iter().find(|r| r.seq == cut.cause.seq));
    }
    let asked = cause.as_ref().and_then(note::asked);
    let text = note::text(&cut, asked.as_deref(), &note::replies(&said, me, &cut.turn));
    crate::ev!("note", { "turn": ts.turn, "cut": cut.turn, "steps": cut.steps_total, "bytes": text.len() });
    Some(text)
}

// ---- the hold ----
// ---- the hold ----

/// Whether `/run/computer/saving` exists and its mtime is still within
/// `max_age` of now (FIN-1134). Bounds load suppression if a cleanup alarm
/// fails or the cell rolls back to an older Worker that does not remove
/// `saving`; a newer save refreshes its mtime via `touch`.
fn saving_fresh(path: &Path, max_age: Duration) -> bool {
    let Ok(meta) = std::fs::metadata(path) else { return false };
    match meta.modified().and_then(|m| m.elapsed().map_err(std::io::Error::other)) {
        Ok(age) => age < max_age,
        // Clock skew (mtime slightly in the future) or unsupported mtime:
        // treat as fresh rather than dropping suppression during a live save.
        Err(_) => true,
    }
}

/// The bridge's answer to the platform's hold (docs/computers.md, "The
/// hold"): `held` exists while `hold` does, no claim is in flight (a claim
/// looks at the hold before each try, so none starts once it holds), and no
/// SimpleX core runs (`cores_quiet`: SimpleX stops them all as it sees the
/// hold, and starts none while it lasts; always true with no SimpleX), and
/// nothing of a runtime's own runs outside its turns (`runtimes_unquiet`:
/// each runtime is told the hold, `runtimes_held`, and quiets its own), and
/// not otherwise; and it is first written once the state's log holds
/// nothing its snapshot does not (`gate`: so a save holds the state whole,
/// as an older bridge reads it). The platform clears `held` before each
/// hold, so an answer is always to the hold it finds. The answer is `answer`: what the
/// save may leave out, one per line (none, empty). Looked at every
/// `HOLD_POLL_MS`, for the bridge's life.
#[allow(clippy::too_many_arguments)]
async fn answer_holds(hold: PathBuf, held: PathBuf, saving: PathBuf, saving_max_age: Duration, answer: String, in_flight: Arc<AtomicUsize>, cores_quiet: Arc<std::sync::atomic::AtomicBool>, runtimes_held: watch::Sender<bool>, load_saving: watch::Sender<bool>, runtimes_unquiet: Arc<AtomicUsize>, gate: Arc<Gate>, mut stop: watch::Receiver<bool>) {
    assert!(hold != held, "a hold and its answer are two files");
    assert!(answer.len() <= limits::HELD_ANSWER_MAX_BYTES, "an answer the platform reads whole");
    // bounded by the bridge's life: one look per `HOLD_POLL_MS`, ended by `stop`
    loop {
        let holding = hold.exists();
        let is_saving = holding || saving_fresh(&saving, saving_max_age);
        // stored before the log is looked at (store.rs, `Gate`)
        gate.holding.store(holding, Ordering::SeqCst);
        runtimes_held.send_if_modified(|was| std::mem::replace(was, holding) != holding);
        load_saving.send_if_modified(|was| std::mem::replace(was, is_saving) != is_saving);
        let quiet = holding && in_flight.load(Ordering::SeqCst) == 0 && cores_quiet.load(Ordering::SeqCst) && runtimes_unquiet.load(Ordering::SeqCst) == 0;
        match (quiet, held.exists()) {
            // written whole, then renamed: the platform never reads half.
            // The log stops an answer not made yet, never takes one back:
            // once held, every write is whole and none says the log holds a
            // change (store.rs).
            (true, false) if !gate.logged.load(Ordering::SeqCst) => match write_whole(&held, answer.as_bytes()) {
                Ok(()) => crate::ev!("held", { "held": held.display().to_string() }),
                Err(e) => crate::ev!("held.failed", { "held": held.display().to_string(), "error": e.to_string() }),
            },
            (false, true) => {
                let _ = std::fs::remove_file(&held);
            }
            _ => {}
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(limits::HOLD_POLL_MS)) => {}
            // the log written into its snapshot: looked at again at once
            _ = gate.settled.notified() => {}
            _ = crate::net::stopped(&mut stop) => return,
        }
    }
}

// ---- keepalive ----

/// Holds `GET /api/computer/keepalive` open while `hold` is true, and only
/// then (decision 39: the computer stays awake while it is open). It pings
/// every `every`, as a `__live` socket does: one silent twice that is
/// opened again, since a deploy can cut the platform's side of it with no
/// close reaching here (#557), and the platform, holding no socket, counts
/// it closed.
pub(crate) async fn keepalive(api: Api, mut hold: watch::Receiver<bool>, every: Duration, stop: watch::Receiver<bool>) {
    assert!(!every.is_zero(), "the keepalive pings at an interval");
    let mut backoff = Backoff::default();
    // bounded by the bridge's life: one connection per pass
    loop {
        if *stop.borrow() {
            return;
        }
        if !*hold.borrow() {
            let mut stop2 = stop.clone();
            tokio::select! {
                r = hold.changed() => if r.is_err() { return },
                _ = crate::net::stopped(&mut stop2) => return,
            }
            continue;
        }
        let ws = match api.keepalive().await {
            Ok(ws) => ws,
            Err(e) => {
                crate::ev!("keepalive.failed", { "error": e });
                if !backoff.wait(stop.clone()).await {
                    return;
                }
                continue;
            }
        };
        backoff.reset();
        crate::ev!("keepalive.held");
        let (mut sink, mut stream) = ws.split();
        let mut stop2 = stop.clone();
        let mut ping = tokio::time::interval(every);
        ping.tick().await;
        let mut heard = Instant::now();
        // bounded by the socket, its silence, `hold`, or `stop`
        loop {
            tokio::select! {
                r = hold.changed() => {
                    if r.is_err() || !*hold.borrow() {
                        let _ = sink.close().await;
                        crate::ev!("keepalive.dropped");
                        break;
                    }
                }
                _ = ping.tick() => {
                    // dropped, not closed: its far side may hear nothing
                    if heard.elapsed() > 2 * every {
                        crate::ev!("keepalive.quiet", { "ms": heard.elapsed().as_millis() as u64 });
                        break;
                    }
                    if sink.send(Message::text(json!({ "type": "ping" }).to_string())).await.is_err() {
                        crate::ev!("keepalive.lost");
                        break;
                    }
                }
                m = stream.next() => match m {
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => {
                        crate::ev!("keepalive.lost");
                        break;
                    }
                    Some(Ok(_)) => heard = Instant::now(),
                },
                _ = crate::net::stopped(&mut stop2) => {
                    let _ = sink.close().await;
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Goal (M17; Codex on #1358): a marker moves to a turn only once its
    /// runtime has it (`Event::Taken`), or ended it untaken when that memory
    /// was current (it never reached it), never one that was to tell it the
    /// chat; under a hold only once the hold is gone.
    #[tokio::test]
    async fn a_marker_names_a_turn_its_runtime_took() {
        let root = std::env::temp_dir().join(format!("marks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let memory = root.join("juniper--k3x9");
        let (hold, held) = watch::channel(false);
        let marks = Marks::new(held);
        tokio::spawn(marks.clone().after_holds());
        let seen = || crate::seen::read(&memory, "talk--k3x9");
        marks.due("t1", memory.clone(), "talk--k3x9", false);
        assert_eq!(seen(), None, "due, not taken");
        marks.taken("t1", true);
        assert_eq!(seen().as_deref(), Some("t1"));
        marks.taken("t1", false);
        assert_eq!(seen().as_deref(), Some("t1"), "taken, then ended: once");
        marks.due("t2", memory.clone(), "talk--k3x9", false);
        marks.taken("t2", false);
        assert_eq!(seen().as_deref(), Some("t2"), "ended untaken, its memory current before: it never reached it");
        // Alex's bot on #1358: one that was to tell the chat, ended untaken
        marks.due("told", memory.clone(), "talk--k3x9", true);
        marks.taken("told", false);
        assert_eq!(seen().as_deref(), Some("t2"), "the chat never heard: the marker stays");
        marks.due("told2", memory.clone(), "talk--k3x9", true);
        marks.taken("told2", true);
        assert_eq!(seen().as_deref(), Some("told2"), "the chat heard");
        marks.due("lost", memory.clone(), "talk--k3x9", false);
        marks.due("t2b", memory.clone(), "talk--k3x9", false);
        marks.taken("lost", true);
        assert_eq!(seen().as_deref(), Some("told2"), "one let go of is no longer due");
        marks.taken("t2b", true);
        hold.send_replace(true);
        marks.due("t3", memory.clone(), "talk--k3x9", false);
        marks.taken("t3", true);
        assert_eq!(seen().as_deref(), Some("t2b"), "held: it waits");
        // the turn after, handed while the hold lasts, compares with it
        assert_eq!(marks.seen(&memory, "talk--k3x9").as_deref(), Some("t3"), "held: the turn after sees what it took");
        assert_eq!(marks.seen(&memory, "other--k3x9"), None);
        // Codex on 625dc1fb: its memory lost while it waits hides nothing
        let other = root.join("maple--k3x9");
        crate::seen::write(&other, "talk--k3x9", "m1").unwrap();
        marks.due("m2", other.clone(), "talk--k3x9", false);
        marks.taken("m2", true);
        assert_eq!(marks.seen(&other, "talk--k3x9").as_deref(), Some("m2"));
        std::fs::remove_dir_all(&other).unwrap();
        assert_eq!(marks.seen(&other, "talk--k3x9"), None, "its memory lost: no marker, waiting or not");
        hold.send_replace(false);
        for _ in 0..100 {
            if seen().as_deref() == Some("t3") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(seen().as_deref(), Some("t3"), "the hold gone: written");
        assert!(marks.due.lock().unwrap().ready.is_empty(), "written, or dropped: none waits");
        assert!(!other.exists(), "a memory lost while its marker waited gets none");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Goal (SimpleX, after #584's mid-turn replies; per chat since Paul's
    /// 2026-10-26): of what an agent posts in its owner's SimpleX chat, their
    /// app gets every reply that is not interim (its answer, an open
    /// question, something said unasked), its files with it, and a card's
    /// question with its choices; the model's words before a tool call stay
    /// in the chat, as the chat's push leaves them out, and so do a turn's
    /// work and its owner's own words from the phone.
    #[test]
    fn what_goes_back_over_simplex() {
        let reply = |interim: bool| records::reply("It'll be sunny.", "t1", &[], 0, interim);
        assert_eq!(for_simplex(records::CHAT, &reply(false), 0).as_deref(), Some("It'll be sunny."));
        assert_eq!(for_simplex(records::CHAT, &reply(false), 2).as_deref(), Some("It'll be sunny."), "its files go as files, not noted");
        assert_eq!(for_simplex(records::CHAT, &reply(true), 0), None, "interim: the chat's alone");
        assert_eq!(for_simplex(records::CHAT, &records::reply("", "t1", &[], 0, false), 1).as_deref(), Some(""), "a file alone goes");
        assert_eq!(for_simplex(records::CHAT, &records::reply(" ", "t1", &[], 0, false), 0), None, "nothing said");
        let agent = crate::runtime::Agent { fragment: "juniper--k3x9".into(), identity: "npub1juniper".into(), name: "juniper".into(), owner: "npub1paul".into(), credentials: vec![], key: None, runtime: None, claude: Default::default() };
        assert_eq!(for_simplex(records::CHAT, &records::relayed_message("hi from my phone", &agent, records::VIA_SIMPLEX, &[]), 0), None, "its owner's own, from the phone");
        let option = |id: &str, label: &str, words: bool| records::PromptOption { id: id.into(), label: label.into(), style: None, words, computer: false };
        let card = records::turn_prompt("t1", "c-1", "What should I plant?", &[option("c0", "Basil", false), option("c1", "Mint", false), option("other", "Something else", true)], "npub1paul", 1);
        assert_eq!(for_simplex(records::WORK, &card, 0).as_deref(), Some("What should I plant?\n\n(Answer with one of: Basil, Mint, or in your own words.)"));
        let buttons = records::turn_prompt("t1", "p-1", "Run it?", &[option("once", "Allow once", false)], "npub1paul", 1);
        assert!(for_simplex(records::WORK, &buttons, 0).is_some_and(|t| t.ends_with("answer it in our chat.)")));
        // Claude's sign-in: its code is answered on the computer, never here
        let code = records::turn_prompt("t1", "s-1", &crate::runtime::claude::sign_in_ask("https://claude.example/sign-in", false), &[records::PromptOption { id: "code".into(), label: "Paste the code".into(), style: None, words: true, computer: true }], "npub1paul", 1);
        assert_eq!(for_simplex(records::WORK, &code, 0).as_deref(), Some(COMPUTER_CARD), "never its words, which say to paste it here");
        assert_eq!(for_simplex(records::WORK, &json!({ "kind": "turn.start", "turn": "t1" }), 0), None, "a turn's work records stay");
    }

    /// Goal (FIN-747): every door words an agent's question as this one
    /// does, so a person's app shows it one way whichever door they use.
    /// Method: the cases the connectors' module is held to
    /// (templates/simplex/applib/question.mjs, its test beside the
    /// templates), here too, each as `for_simplex` words it on `work`.
    #[test]
    fn a_question_is_worded_as_every_door_words_it() {
        let cases: Value = serde_json::from_str(include_str!("questions.json")).expect("the cases parse");
        let cases = cases["cases"].as_array().expect("its cases");
        assert!(cases.len() >= 8, "{} cases", cases.len());
        for c in cases {
            assert_eq!(for_simplex(records::WORK, &c["body"], 0), c["said"].as_str().map(str::to_string), "{}", c["of"]);
        }
    }

    /// Goal (Alex's review of #548): a post says how it ended, so what goes
    /// back over SimpleX, and an inbound file's deletion, wait for one on
    /// the chat: a refusal (403, 404) is no post; another life's under the
    /// same id (409) is, as another life's (a cut turn's continuation
    /// waits for its lost end to be this life's own).
    #[tokio::test]
    async fn a_post_says_how_it_ended() {
        for (status, want) in [(200u16, Sent::Posted), (409, Sent::Taken), (403, Sent::Refused), (404, Sent::Refused)] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a port");
            let addr = listener.local_addr().expect("its address");
            let (_stop_tx, stop) = watch::channel(false);
            let answer = move |_req: hyper::Request<hyper::body::Incoming>, _peer: std::net::SocketAddr| async move {
                let code = hyper::StatusCode::from_u16(status).expect("a status");
                if status == 200 { crate::net::json_answer(code, &json!({ "record": { "seq": 1 }, "replayed": false })) } else { crate::net::refusal(code, "refused", "as asked") }
            };
            tokio::spawn(crate::net::serve(listener, answer, stop.clone()));
            let api = Api::new(&format!("http://{addr}")).expect("an address");
            let sent = post(&api, "chat--a1b2", "juniper--k3x9", records::CHAT, "sx:1", json!({ "text": "hi" }), &[], None, limits::POST_TRIES_MAX, stop).await;
            assert_eq!(sent, want, "{status}");
            assert!(sent.ended());
            assert_eq!(sent.on_chat(), status == 200 || status == 409, "on the chat, ours or another life's: {status}");
        }
    }

    /// Goal (Alex's review of #548): a message its agent relays from its
    /// owner, quoted, is its owner's words to the runtime, not the agent's
    /// own; anything else the agent posted is its own.
    #[test]
    fn a_relayed_message_quoted_is_its_owners() {
        let agent = crate::runtime::Agent { fragment: "juniper--k3x9".into(), identity: "npub1juniper".into(), name: "juniper".into(), owner: "npub1paul".into(), credentials: vec![], key: None, runtime: None, claude: Default::default() };
        let relayed = records::relayed_message("hi from my phone", &agent, records::VIA_SIMPLEX, &[]);
        assert!(!own_words("npub1juniper", &relayed, &agent), "its owner's, relayed");
        assert!(own_words("npub1juniper", &json!({ "text": "a reply", "turn": "t1" }), &agent));
        assert!(!own_words("npub1paul", &json!({ "text": "hi" }), &agent));
        let for_someone_else = records::relayed_message("x", &crate::runtime::Agent { owner: "npub1skyler".into(), ..agent.clone() }, records::VIA_SIMPLEX, &[]);
        assert!(own_words("npub1juniper", &for_someone_else, &agent), "a relay for anyone else is no owner's");
    }

    /// Goal: the computer's reads never overlap, so none lands after a
    /// newer one. Valid: a read begins; the next begins once it ended, by
    /// its end or its task's panic (the guard dropped). Invalid: a second
    /// read while one is under way.
    #[test]
    fn the_computer_is_read_once_at_a_time() {
        let one = super::OneRead::default();
        let first = one.begin().expect("the first read begins");
        assert!(one.begin().is_none(), "no second read while the first is under way");
        drop(first);
        let second = one.begin().expect("the next read begins once the first ended");
        let ended = std::thread::spawn(move || {
            let _held = second;
            panic!("a read's task that panics");
        })
        .join();
        assert!(ended.is_err());
        assert!(one.begin().is_some(), "a panicked read lets the next begin");
    }

    /// Goal (FIN-1133): discovery never lets apps, archived chats, or
    /// alphabetically-earlier chats crowd out the agent's own `tasks`, newly
    /// joined chats, or active chats.
    #[test]
    fn discovery_prioritizes_tasks_joined_and_chats_over_apps() {
        let entry = |name: &str, kind: &str, archived: bool| api::FragmentEntry { name: name.into(), role: "editor".into(), kind: kind.into(), owned: false, title: String::new(), archived };
        let entries = vec![
            entry("a-app--1111", "app", false),
            entry("b-app--2222", "app", false),
            entry("c-brain--3333", "brain", false),
            entry("a-archived-chat--3999", "chat", true),
            entry("m-chat--4444", "chat", false),
            entry("z-chat--5555", "chat", false),
            entry("legacy--6666", "", false),
            entry("orbitron-3d--6qeh", "agent", false),
        ];
        let busy = vec!["z-chat--5555".to_string()];
        let joined = vec!["zz-new--9999".to_string(), "m-chat--4444".to_string()];
        let ordered = super::prioritize_fragments("orbitron-3d--6qeh", entries, &busy, &joined, 6);
        assert_eq!(
            ordered,
            vec!["orbitron-3d--6qeh", "z-chat--5555", "zz-new--9999", "m-chat--4444", "legacy--6666", "a-archived-chat--3999", "a-app--1111"],
            "own fragment first, busy chats next, joined next, active chats (and untyped legacy) before archived chats and apps, deduped, bounded to discover_max + 1"
        );
    }

    /// Goal (FIN-1134): releasing `/run/computer/hold` after home is copied
    /// lets runtimes and claims proceed, while keeping `/run/computer/saving`
    /// keeps `load_saving` true so `load::watch` ignores `/data/work` backup
    /// CPU and network until the full save finishes. Backwards-compatible
    /// with an older cell that only touches `hold`.
    #[tokio::test]
    async fn saving_marker_keeps_load_suppressed_after_hold_is_released() {
        let dir = std::env::temp_dir().join(format!("bridge-saving-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let hold = dir.join("hold");
        let held = dir.join("held");
        let saving = dir.join("saving");
        let in_flight = Arc::new(AtomicUsize::new(0));
        let quiet = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let runtimes_unquiet = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(Gate::default());
        let (held_tx, mut held_rx) = watch::channel(false);
        let (saving_tx, mut saving_rx) = watch::channel(false);
        let (stop_tx, stop_rx) = watch::channel(false);
        let task = tokio::spawn(answer_holds(
            hold.clone(),
            held.clone(),
            saving.clone(),
            Duration::from_millis(limits::SAVING_MARKER_MAX_AGE_MS),
            String::new(),
            in_flight,
            quiet,
            held_tx,
            saving_tx,
            runtimes_unquiet,
            gate,
            stop_rx,
        ));

        // 1. Hold + saving both set (start of awake save).
        std::fs::write(&hold, b"").unwrap();
        std::fs::write(&saving, b"").unwrap();
        held_rx.changed().await.unwrap();
        saving_rx.changed().await.unwrap();
        assert!(*held_rx.borrow(), "runtimes held while hold exists");
        assert!(*saving_rx.borrow(), "load suppressed while hold+saving exist");

        // 2. Home saved: `hold` removed, `saving` kept for `/data/work`.
        std::fs::remove_file(&hold).unwrap();
        held_rx.changed().await.unwrap();
        assert!(!*held_rx.borrow(), "runtimes unheld once hold is removed");
        assert!(!held.exists(), "held answer removed once hold is gone");
        assert!(*saving_rx.borrow(), "load stays suppressed while saving exists");

        // 3. Full save finished: `saving` removed.
        std::fs::remove_file(&saving).unwrap();
        saving_rx.changed().await.unwrap();
        assert!(!*saving_rx.borrow(), "load resumes once saving is removed");

        // 4. Older cell without `saving`: `hold` alone still suppresses load.
        std::fs::write(&hold, b"").unwrap();
        saving_rx.changed().await.unwrap();
        assert!(*saving_rx.borrow(), "hold alone suppresses load");
        std::fs::remove_file(&hold).unwrap();
        saving_rx.changed().await.unwrap();
        assert!(!*saving_rx.borrow(), "load resumes once hold is removed");

        stop_tx.send_replace(true);
        task.await.unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Goal (FIN-1134): a stranded `/run/computer/saving` marker (e.g. from a
    /// failed cleanup alarm or rolling the cell back to an older Worker) stops
    /// suppressing `load::watch` once its mtime exceeds `saving_max_age`, and a
    /// fresh `touch` for a newer save suppresses it again.
    #[tokio::test]
    async fn saving_marker_expires_past_max_age() {
        let dir = std::env::temp_dir().join(format!("bridge-saving-ttl-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let hold = dir.join("hold");
        let held = dir.join("held");
        let saving = dir.join("saving");
        let in_flight = Arc::new(AtomicUsize::new(0));
        let quiet = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let runtimes_unquiet = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(Gate::default());
        let (held_tx, _held_rx) = watch::channel(false);
        let (saving_tx, mut saving_rx) = watch::channel(false);
        let (stop_tx, stop_rx) = watch::channel(false);
        let task = tokio::spawn(answer_holds(
            hold,
            held,
            saving.clone(),
            Duration::from_millis(250),
            String::new(),
            in_flight,
            quiet,
            held_tx,
            saving_tx,
            runtimes_unquiet,
            gate,
            stop_rx,
        ));

        std::fs::write(&saving, b"").unwrap();
        saving_rx.changed().await.unwrap();
        assert!(*saving_rx.borrow(), "fresh saving marker suppresses load");

        // Without removing `saving`, wait past `saving_max_age` (250ms).
        tokio::time::timeout(Duration::from_secs(2), saving_rx.changed()).await.expect("stale marker expires").unwrap();
        assert!(!*saving_rx.borrow(), "stale saving marker stops suppressing load once older than max_age");

        // Touching `saving` again for a newer save refreshes its mtime and re-suppresses load.
        std::fs::write(&saving, b"").unwrap();
        tokio::time::timeout(Duration::from_secs(2), saving_rx.changed()).await.expect("fresh touch re-suppresses").unwrap();
        assert!(*saving_rx.borrow(), "refreshed saving marker suppresses load again");

        stop_tx.send_replace(true);
        task.await.unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
