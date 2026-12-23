//! What every coding agent's CLI runtime shares (FIN-1224): the person's
//! own unmodified CLI (Claude Code, Codex, Antigravity), installed by its
//! maker's own installer into their `/data` when they press Install on a
//! turn's card, signed in with their own plan, and driven over its own
//! wire. The bridge never sits between it and its maker: no proxy, no
//! base URL, no key. What differs between them is each one's `Wire`: how
//! it is started, what it is told and what it says, how it is stopped, and
//! how it signs in.
//!
//! - **A session per agent and chat**, and per room of a chat
//!   (`TurnStart::conversation`), each its own process, started for its
//!   first turn, resuming the session its CLI kept (in `/data`, so a save
//!   carries it), and stopped once idle. A chat's `/new` starts its next.
//! - **A turn** is one user message. Its text streams as drafts, each text
//!   block is a reply part, each tool call's result a step with its call's
//!   id, and its end its end.
//! - **No technical approvals** (Paul, 2026-10-14): tools run with
//!   permissions bypassed. A question the CLI asks its person is a card.
//! - **Stop** is the CLI's own interrupt, which stops the running tool
//!   too; never a lone kill (its tools run in process groups of their own,
//!   and would outlive it).

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin};
use tokio::sync::{mpsc, watch};

use super::{Agent, ClaudeSettings, Command, Event, RuntimeError, RuntimeIo, TurnStart};
use crate::limits;
use crate::records::{self, Category, Outcome, PromptOption, Step};

/// The sessions a computer keeps a CLI running for at once, at most: each
/// is a process of a few hundred MB; past this a turn is refused saying
/// so, and an idle one frees its place within `CliConfig::idle`.
pub const SESSIONS_MAX: usize = 8;

/// What a line of the CLI's stderr keeps, at most, for a turn's error.
const STDERR_TAIL_MAX_BYTES: usize = 2 * 1024;

/// How long a session's process is given to exit once its input closes,
/// before it is killed (its tools are stopped by its interrupt first).
const EXIT_GRACE_MS: u64 = 1_000;

/// How long a turn the bridge let go of is given to end on its process
/// once interrupted (`retire_turn`), before the process is replaced: an
/// interrupt answers within a second or two (the spike), and the next turn
/// waits on it.
pub const DRAIN_MS_DEFAULT: u64 = 10_000;

/// An install runs at most this long; past it, it is stopped and the turn
/// says so. Each maker's takes about a minute.
pub const INSTALL_MS_MAX: u64 = 600_000;

/// The card a turn asks with when its CLI is not installed: its id on the
/// turn, and its two options.
pub const INSTALL_CARD: &str = "install";
pub const INSTALL_YES: &str = "install";
pub const INSTALL_NO: &str = "not-now";

#[derive(Debug, Clone)]
pub struct CliConfig {
    /// The unmodified CLI, as its maker publishes it: the person's own
    /// install, which this image does not ship (docs/computers.md).
    pub bin: PathBuf,
    /// Its `HOME`: the person's, where its maker's installer put it and
    /// what it writes beside it (its versions as it updates), so the agent
    /// runs the same CLI its person installed.
    pub home: PathBuf,
    /// Its own folder (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, Antigravity's
    /// `~/.gemini`): the person's login and settings, and the sessions it
    /// keeps, under `/data` (the person's own, in `home`, so a sign-in in
    /// their terminal signs the agent in).
    pub config_dir: PathBuf,
    /// Each agent's working directory is `<work_dir>/<agent fragment>`.
    pub work_dir: PathBuf,
    /// Where the runtime keeps each chat's `/new` count (`sessions.json`),
    /// and what else its wire keeps of its sessions.
    pub state_dir: PathBuf,
    /// Its model; none: the account's own default.
    pub model: Option<String>,
    /// A session's process stops after this long with no turn.
    pub idle: Duration,
    /// How long a turn let go of is given to end on its process before the
    /// process is replaced (`retire_turn`; `DRAIN_MS_DEFAULT`).
    pub drain: Duration,
    /// The user and group it runs as (`uid`, `gid`): the agents' own, never
    /// root. None: the bridge's.
    pub run_as: Option<(u32, u32)>,
    /// What installs it, run by `sh -c` when its person presses Install on
    /// a turn's card, as `run_as` with `home` its home: its maker's own
    /// installer. None: a turn says it is not installed
    /// (`Words::not_installed`), and offers nothing.
    pub installer: Option<String>,
}

/// What a CLI's runtime says, in its own words.
pub struct Words {
    /// What its person calls it ("Claude Code").
    pub product: &'static str,
    /// Its sessions, as "too many … conversations" names them.
    pub conversations: &'static str,
    /// Its environment variable naming its own folder
    /// (`CliConfig::config_dir`); none: it finds it in its `HOME`.
    pub config_env: Option<&'static str>,
    /// What a turn says when its computer has no CLI and nothing installs it.
    pub not_installed: &'static str,
    /// The install card's words.
    pub install_ask: &'static str,
    /// A late Install's reply when its card's turn was asked nothing in
    /// words (a file alone, a routine): installed, it asks what to do.
    pub installed_ready: &'static str,
    /// The turn's reply when its person says not now (or lets the card expire).
    pub not_now: &'static str,
    /// Its installer's maker, as the install's step names it ("Anthropic").
    pub maker: &'static str,
    /// The step a sign-in done adds ("Signed in to Claude").
    pub signed_in: &'static str,
}

/// How a sign-in ended, or was cut.
pub enum SignIn {
    Done,
    /// The turn ends so.
    Ended(Outcome),
    /// The turn was let go of: it says nothing more.
    LetGo,
}

/// What differs between the CLIs: how each is started, told a turn, read,
/// stopped, asked and signed in. Its `Proc` is what it keeps of a running
/// process (Codex's thread, say).
pub trait Wire: Send + Sync + 'static {
    type Proc: Send + 'static;
    /// Its runtime's name, as `agent.json` names it; its log events' prefix.
    fn name(&self) -> &'static str;
    fn words(&self) -> &'static Words;
    /// The variables of the bridge's own environment it never gets: any that
    /// would change whom it signs in as, where it calls, or what it does
    /// (the person's own plan, unmodified), and the bridge's.
    fn withheld(&self, name: &str) -> bool;
    /// A session's id and whether it resumes one its CLI kept: of the
    /// agent, its chat and the chat's `/new` count (`generation`).
    fn session(&self, cfg: &CliConfig, cwd: &Path, agent: &str, chat: &str, generation: u64) -> (String, bool);
    /// What an agent's sessions start with (its model and effort).
    fn flags(&self, cfg: &CliConfig, agent: &Agent) -> ClaudeSettings;
    /// The agent's working directory, made ready for its CLI.
    fn prepare(&self, cwd: &Path, agent: &Agent, run_as: Option<(u32, u32)>) -> std::io::Result<()>;
    /// The CLI's arguments for session `id`, resuming it or naming it new.
    fn args(&self, cfg: &CliConfig, id: &str, resume: bool, flags: &ClaudeSettings) -> Vec<String>;
    /// What it keeps of a process started for session `id`.
    fn opened(&self, cwd: &Path, id: &str, resume: bool, flags: &ClaudeSettings) -> Self::Proc;
    /// What it is told as it starts, before any turn (a handshake): why
    /// it will not run, if it will not (its process is killed, and the
    /// turn ends saying so).
    fn hello(&self, p: &mut Proc<Self::Proc>) -> impl Future<Output = Result<(), String>> + Send;
    /// A turn's message, told.
    fn tell(&self, p: &mut Proc<Self::Proc>, message: &str) -> impl Future<Output = std::io::Result<()>> + Send;
    /// One line of its output, for its running turn if any: what it means
    /// to the bridge, sent; true once the turn ended. A line that says it
    /// started sets `Proc::started` (and clears the turn's kept message).
    fn on_line(&self, t: Option<&mut Turn>, v: &Value, p: &mut Proc<Self::Proc>, events: &mpsc::Sender<Event>) -> impl Future<Output = bool> + Send;
    /// Its interrupt, the `n`th this session asked for.
    fn interrupt(&self, p: &mut Proc<Self::Proc>, n: u64) -> impl Future<Output = ()> + Send;
    /// A line of its output while a turn let go of drains (`retire_turn`):
    /// true once it ends that turn. Nothing of it is the bridge's.
    fn drained(&self, p: &mut Proc<Self::Proc>, v: &Value) -> impl Future<Output = bool> + Send;
    /// A card's answer (none: it expired), for its running turn.
    fn answer(&self, t: &mut Turn, p: &mut Proc<Self::Proc>, prompt: &str, option: Option<String>, words: Option<String>) -> impl Future<Output = ()> + Send;
    /// Whether it is signed in, asked as its person.
    fn signed_in(&self, cfg: &CliConfig) -> impl Future<Output = bool> + Send;
    /// Its person signs it in from the turn's card.
    fn sign_in(&self, cfg: &CliConfig, turn: &str, rx: &mut mpsc::Receiver<ToSession>, events: &mpsc::Sender<Event>) -> impl Future<Output = SignIn> + Send;
    /// Its version, from what its `--version` said.
    fn version(&self, said: &str) -> String;
}

/// Each chat's `/new` count, by `agent|chat` (none: 0), kept in
/// `<state_dir>/sessions.json`, written whole and renamed into place. A
/// rollback takes it back with the sessions it names.
struct Generations {
    path: PathBuf,
    of: BTreeMap<String, u64>,
}

impl Generations {
    fn load(state_dir: &Path) -> Generations {
        let path = state_dir.join("sessions.json");
        let of = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Generations { path, of }
    }

    fn of(&self, key: &str) -> u64 {
        self.of.get(key).copied().unwrap_or(0)
    }

    fn bump(&mut self, key: &str) -> std::io::Result<u64> {
        let n = self.of(key) + 1;
        self.of.insert(key.to_string(), n);
        let tmp = self.path.with_extension("json.tmp");
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&tmp, serde_json::to_vec(&self.of).expect("a map of counts"))?;
        std::fs::rename(&tmp, &self.path)?;
        Ok(n)
    }
}

/// A session's hold on a turn sent to it, from its sending until the turn
/// ends (its `Turn`, or the card asking to install the CLI, drops it): a
/// session with none is idle, and may be stopped for another (`run`),
/// never one a turn is on its way to.
pub struct Lease(Arc<AtomicUsize>);

impl Lease {
    pub fn take(counter: &Arc<AtomicUsize>) -> Lease {
        counter.fetch_add(1, Ordering::SeqCst);
        Lease(counter.clone())
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A session's task, as the bridge holds it: its sender, its turns'
/// leases (`Lease`), when it was last sent something, and the task.
struct Session {
    tx: mpsc::Sender<ToSession>,
    leased: Arc<AtomicUsize>,
    used: u64,
    task: tokio::task::JoinHandle<()>,
}

/// What the bridge tells a session's task.
pub enum ToSession {
    Start(Box<TurnStart>, Lease),
    Stop(String),
    Answer { turn: String, prompt: String, option: Option<String>, words: Option<String> },
    Forget(String),
}

/// The runtime's task: each command to its conversation's session.
pub async fn run<W: Wire>(wire: W, cfg: CliConfig, mut io: RuntimeIo) -> Result<(), RuntimeError> {
    let wire = Arc::new(wire);
    let name = wire.name();
    let generations = Arc::new(Mutex::new(Generations::load(&cfg.state_dir)));
    let mut sessions: HashMap<(String, String), Session> = HashMap::new();
    let mut turns: HashMap<String, (String, String)> = HashMap::new();
    let mut sent = 0u64;
    let mut shutdown = io.shutdown.clone();
    // It can take a turn from its start: one it cannot run (no CLI, not
    // signed in) ends saying why, never waits unclaimed.
    let _ = io.events.send(Event::Connected(true)).await;
    // bounded by the bridge's life: one command per pass
    loop {
        let c = tokio::select! {
            c = io.commands.recv() => c,
            _ = crate::net::stopped(&mut shutdown) => return Ok(()),
        };
        let Some(c) = c else { return Ok(()) };
        sessions.retain(|_, s| !s.tx.is_closed());
        turns.retain(|_, key| sessions.contains_key(key));
        let (key, msg) = match c {
            Command::Start(ts) => {
                // a session per conversation: its chat, or a room of it
                let key = (ts.agent.fragment.clone(), ts.conversation());
                if !sessions.contains_key(&key) && sessions.len() >= SESSIONS_MAX {
                    // the least lately used of the idle ones stops for it (a
                    // door's rooms are many, each a session): what its CLI
                    // kept stays on disk, and its next turn resumes it. None
                    // idle: refused, saying so.
                    let idle = sessions.iter().filter(|(_, s)| s.leased.load(Ordering::SeqCst) == 0).min_by_key(|(_, s)| s.used).map(|(k, _)| k.clone());
                    let Some(old) = idle.and_then(|k| sessions.remove(&k)) else {
                        let turn = ts.turn.clone();
                        let why = format!("too many {} conversations are open on this computer; try again in a few minutes", wire.words().conversations);
                        let _ = io.events.send(Event::End { turn, outcome: Outcome::Error(why) }).await;
                        continue;
                    };
                    crate::ev!(&format!("{name}.evicted"), { "for": ts.turn });
                    // its sender dropped, it stops its process and ends
                    drop(old.tx);
                    let _ = tokio::time::timeout(Duration::from_millis(EXIT_GRACE_MS + 1_000), old.task).await;
                }
                turns.insert(ts.turn.clone(), key.clone());
                (key, Err(ts))
            }
            Command::Stop { turn } => match turns.get(&turn) {
                Some(key) => (key.clone(), Ok(ToSession::Stop(turn))),
                None => continue,
            },
            Command::Answer { turn, prompt, option, words, .. } => match turns.get(&turn) {
                Some(key) => (key.clone(), Ok(ToSession::Answer { turn, prompt, option, words })),
                None => continue,
            },
            Command::Forget { turn } => match turns.remove(&turn) {
                Some(key) => (key, Ok(ToSession::Forget(turn))),
                None => continue,
            },
            // the CLI never waits on words mid-turn (it asks in a reply, and
            // the answer is the next turn), and its menu has no aside.
            Command::Tell { .. } | Command::Aside { .. } => continue,
        };
        sent += 1;
        let s = sessions.entry(key.clone()).or_insert_with(|| {
            let (tx, rx) = mpsc::channel(16);
            let task = tokio::spawn(session(wire.clone(), cfg.clone(), key.clone(), generations.clone(), rx, io.events.clone(), io.held.clone(), io.unquiet.clone()));
            Session { tx, leased: Arc::new(AtomicUsize::new(0)), used: sent, task }
        });
        s.used = sent;
        // a turn's lease is taken as it is sent, before its session can
        // read it: no idle session has one on its way
        let msg = msg.unwrap_or_else(|ts| ToSession::Start(ts, Lease::take(&s.leased)));
        let _ = s.tx.send(msg).await;
    }
}

/// A session's CLI, while it runs, and what its wire keeps of it (`wire`).
pub struct Proc<S> {
    pub child: Child,
    pub stdin: ChildStdin,
    lines: mpsc::Receiver<String>,
    stderr: Arc<Mutex<String>>,
    /// It was started resuming its session (else naming it new).
    pub resumed: bool,
    /// It said it started (`Wire::on_line`).
    pub started: bool,
    /// What it was started with (its model and effort: `Wire::flags`).
    pub flags: ClaudeSettings,
    /// Credential environment variables it was started with.
    env_vars: Vec<(String, String)>,
    pub wire: S,
}

impl<S> Proc<S> {
    /// The next line of its output (none once it ended), for a wire that
    /// waits on its CLI outside a turn (`Wire::hello`), within a bound of
    /// its own.
    pub async fn next_line(&mut self) -> Option<String> {
        self.lines.recv().await
    }
}

/// One question the CLI asked its person, shown as cards.
pub struct Asked {
    /// The request it waits on the answer to.
    pub request: String,
    /// Its call's id.
    pub tool_use_id: String,
    pub input: Value,
    /// Per question: its card, its text, its options' labels, its answer.
    pub cards: Vec<(String, String, Vec<String>, Option<String>)>,
}

/// A turn of the session's, while it runs.
pub struct Turn {
    pub id: String,
    /// Its agent, as the bridge handed it (its credentials).
    pub agent: Agent,
    /// Its message, kept until its process has started, so a start that
    /// failed for its session's flag is tried once the other way.
    pub message: Option<String>,
    pub retried: bool,
    pub part: u32,
    pub draft: String,
    /// When its draft was last said (`due_draft`), and whether it grew since.
    pub drafted_at: Option<Instant>,
    pub draft_due: bool,
    /// Tool calls made and not answered: name, what it shows, when, and
    /// the model response that asked for it.
    pub calls: HashMap<String, (String, (String, Category), Instant, String)>,
    /// The response whose calls were said last, and the place its next
    /// takes (`place`).
    pub said: Option<(String, u32)>,
    pub asked: Vec<Asked>,
    pub stopping: bool,
    /// Its session's hold on it, let go as it ends.
    pub _lease: Lease,
}

/// A session counted while its process runs with no turn on it: what a
/// hold waits on (`RuntimeIo::unquiet`), uncounted as it stops or the
/// session ends.
struct Idle {
    counted: bool,
    unquiet: Arc<AtomicUsize>,
}

impl Idle {
    fn set(&mut self, idle: bool) {
        if idle != self.counted {
            if idle {
                self.unquiet.fetch_add(1, Ordering::SeqCst);
            } else {
                self.unquiet.fetch_sub(1, Ordering::SeqCst);
            }
            self.counted = idle;
        }
    }
}

impl Drop for Idle {
    fn drop(&mut self) {
        self.set(false);
    }
}

#[allow(clippy::too_many_arguments)]
async fn session<W: Wire>(wire: Arc<W>, cfg: CliConfig, key: (String, String), generations: Arc<Mutex<Generations>>, mut rx: mpsc::Receiver<ToSession>, events: mpsc::Sender<Event>, mut held: watch::Receiver<bool>, unquiet: Arc<AtomicUsize>) {
    let wire = &*wire;
    let (name, words) = (wire.name(), wire.words());
    let (agent, chat) = key;
    let gen_key = format!("{agent}|{chat}");
    let cwd = cfg.work_dir.join(&agent);
    let mut proc: Option<Proc<W::Proc>> = None;
    let mut turn: Option<Turn> = None;
    let mut idle_since = Instant::now();
    let mut requests = 0u64;
    let mut idle = Idle { counted: false, unquiet };
    // a turn asking its person to install the CLI (`INSTALL_CARD`)
    let mut asking: Option<(Box<TurnStart>, Lease)> = None;
    let session_of = |generations: &Arc<Mutex<Generations>>| wire.session(&cfg, &cwd, &agent, &chat, generations.lock().expect("generations").of(&gen_key));
    // bounded by its idle stop, or the bridge dropping its sender
    loop {
        idle.set(proc.is_some() && turn.is_none());
        let idle_left = cfg.idle.saturating_sub(idle_since.elapsed());
        // the words a draft said since are said once its interval is out
        let draft_at = turn.as_ref().and_then(draft_due);
        let draft_left = draft_at.map_or(Duration::ZERO, |at| at.saturating_duration_since(Instant::now()));
        tokio::select! {
            m = rx.recv() => {
                let Some(m) = m else { break };
                match m {
                    ToSession::Start(ts, lease) => {
                        // the bridge runs one turn of an agent in a chat at a
                        // time, so one still here was let go of: it ends on its
                        // process before this one starts there
                        if let Some(t) = turn.take() {
                            crate::ev!(&format!("{name}.overlap"), { "turn": ts.turn, "running": t.id });
                            retire_turn(wire, &mut proc, &mut requests, cfg.drain, &t.id).await;
                        }
                        if ts.command {
                            let outcome = command(&ts, &gen_key, &generations, &mut proc, &events).await;
                            let _ = events.send(Event::End { turn: ts.turn.clone(), outcome }).await;
                            idle_since = Instant::now();
                            continue;
                        }
                        asking = None;
                        // its install card answered after its turn was gone
                        // (a sleep, a restart: cards.rs): the answer, as the
                        // fresh turn carries it, never read from its words
                        if let Some(late) = ts.late.clone().filter(|l| l.prompt == INSTALL_CARD) {
                            idle_since = Instant::now();
                            crate::ev!(&format!("{name}.install_late"), { "turn": ts.turn, "option": late.option });
                            if late.option != INSTALL_YES {
                                let _ = events.send(Event::Reply { turn: ts.turn.clone(), part: 1, text: words.not_now.into() }).await;
                                let _ = events.send(Event::End { turn: ts.turn.clone(), outcome: Outcome::Idle }).await;
                                continue;
                            }
                            idle.set(true);
                            let installed = ensure_installed(wire, &cfg, &ts.turn, &mut rx, &events).await;
                            // a sign-in waits on its person: no hold waits on it
                            idle.set(false);
                            if !installed {
                                continue;
                            }
                            // then what its card's turn was asked
                            let Some(request) = late.request else {
                                let _ = events.send(Event::Reply { turn: ts.turn.clone(), part: 1, text: words.installed_ready.into() }).await;
                                let _ = events.send(Event::End { turn: ts.turn.clone(), outcome: Outcome::Idle }).await;
                                continue;
                            };
                            let asked = TurnStart { text: request, note: None, late: None, ..(*ts).clone() };
                            if proc.is_none() && !ensure_signed_in(wire, &cfg, &asked, &mut rx, &events).await {
                                continue;
                            }
                            let (id, resume) = session_of(&generations);
                            begin(wire, &cfg, &asked, &cwd, &id, resume, &mut proc, &mut turn, &events, lease).await;
                            continue;
                        }
                        // not installed: its person may install it from here,
                        // the turn waiting on their answer (Paul, FIN-233)
                        if proc.is_none() && cfg.installer.is_some() && !cfg.bin.is_file() {
                            crate::ev!(&format!("{name}.not_installed"), { "turn": ts.turn, "bin": cfg.bin.display().to_string() });
                            let options = vec![
                                PromptOption { id: INSTALL_YES.into(), label: "Install".into(), style: Some("primary".into()), words: false, computer: false },
                                PromptOption { id: INSTALL_NO.into(), label: "Not now".into(), style: None, words: false, computer: false },
                            ];
                            let _ = events.send(Event::Prompt { turn: ts.turn.clone(), prompt: INSTALL_CARD.into(), text: words.install_ask.into(), options, ttl_ms: None }).await;
                            asking = Some((ts, lease));
                            continue;
                        }
                        // signed out: its person signs in from the turn's card
                        if proc.is_none() && !ensure_signed_in(wire, &cfg, &ts, &mut rx, &events).await {
                            continue;
                        }
                        let (id, resume) = session_of(&generations);
                        begin(wire, &cfg, &ts, &cwd, &id, resume, &mut proc, &mut turn, &events, lease).await;
                    }
                    ToSession::Answer { turn: id, prompt, option, .. } if prompt == INSTALL_CARD && asking.as_ref().is_some_and(|(a, _)| a.turn == id) => {
                        let (ts, lease) = asking.take().expect("checked");
                        idle_since = Instant::now();
                        // not now, or the card expired: it says so, and ends
                        if option.as_deref() != Some(INSTALL_YES) {
                            let _ = events.send(Event::Reply { turn: ts.turn.clone(), part: 1, text: words.not_now.into() }).await;
                            let _ = events.send(Event::End { turn: ts.turn.clone(), outcome: Outcome::Idle }).await;
                            continue;
                        }
                        // an install writes under /data: a hold waits on it
                        // as on an idle process (FIN-348)
                        idle.set(true);
                        let installed = ensure_installed(wire, &cfg, &ts.turn, &mut rx, &events).await;
                        // a sign-in waits on its person: no hold waits on it
                        idle.set(false);
                        if installed && ensure_signed_in(wire, &cfg, &ts, &mut rx, &events).await {
                            let (id, resume) = session_of(&generations);
                            begin(wire, &cfg, &ts, &cwd, &id, resume, &mut proc, &mut turn, &events, lease).await;
                        }
                    }
                    ToSession::Stop(id) if asking.as_ref().is_some_and(|(a, _)| a.turn == id) => {
                        asking = None;
                        let _ = events.send(Event::End { turn: id, outcome: Outcome::Stopped }).await;
                        idle_since = Instant::now();
                    }
                    ToSession::Forget(id) if asking.as_ref().is_some_and(|(a, _)| a.turn == id) => {
                        asking = None;
                        idle_since = Instant::now();
                    }
                    ToSession::Stop(id) if turn.as_ref().is_some_and(|t| t.id == id) => {
                        // interrupted, it ends stopped at its own end
                        turn.as_mut().expect("checked").stopping = true;
                        if let Some(p) = proc.as_mut() {
                            requests += 1;
                            wire.interrupt(p, requests).await;
                        }
                    }
                    ToSession::Forget(id) if turn.as_ref().is_some_and(|t| t.id == id) => {
                        // the bridge ended it: it says nothing more, and ends
                        // on its process before the next turn starts there
                        let t = turn.take().expect("checked");
                        retire_turn(wire, &mut proc, &mut requests, cfg.drain, &t.id).await;
                        idle_since = Instant::now();
                    }
                    ToSession::Answer { turn: id, prompt, option, words } if turn.as_ref().is_some_and(|t| t.id == id) => {
                        let t = turn.as_mut().expect("checked");
                        if let Some(p) = proc.as_mut() {
                            wire.answer(t, p, &prompt, option, words).await;
                        }
                    }
                    ToSession::Stop(_) | ToSession::Forget(_) | ToSession::Answer { .. } => {}
                }
            }
            line = next_line(&mut proc) => {
                match line {
                    Some(line) => {
                        let Ok(v) = serde_json::from_str::<Value>(&line) else {
                            crate::ev!(&format!("{name}.unread"), { "agent": agent, "line": records::cut(&line, 200) });
                            continue;
                        };
                        let ended = wire.on_line(turn.as_mut(), &v, proc.as_mut().expect("a line is a process's"), &events).await;
                        if ended {
                            turn = None;
                            idle_since = Instant::now();
                        }
                    }
                    None => {
                        // its process ended: a start that failed for its
                        // session's flag is tried once the other way
                        let p = proc.take().expect("a process ended");
                        let stderr = p.stderr.lock().expect("stderr").clone();
                        let resumed = p.resumed;
                        let started = p.started;
                        drop(p);
                        if let Some(t) = turn.as_mut() {
                            if !started && !t.retried && t.message.is_some() {
                                t.retried = true;
                                let (id, _) = session_of(&generations);
                                crate::ev!(&format!("{name}.restart"), { "turn": t.id, "resumed": !resumed, "stderr": records::cut(&stderr, 300) });
                                if let Ok(mut q) = spawn(wire, &cfg, &t.agent, &cwd, &id, !resumed).await {
                                    let m = t.message.clone().expect("checked");
                                    let _ = wire.tell(&mut q, &m).await;
                                    proc = Some(q);
                                    continue;
                                }
                            }
                            let t = turn.take().expect("checked");
                            let why = if stderr.trim().is_empty() { format!("{} stopped unexpectedly", words.product) } else { format!("{} stopped: {}", words.product, records::cut(stderr.trim(), 300)) };
                            let _ = events.send(Event::End { turn: t.id, outcome: if t.stopping { Outcome::Stopped } else { Outcome::Error(why) } }).await;
                        }
                        idle_since = Instant::now();
                    }
                }
            }
            _ = async { let _ = held.wait_for(|h| *h).await; }, if turn.is_none() && proc.is_some() => {
                // held for a save: its process stops now, as at its idle
                // bound, so nothing of it (an update its CLI makes on its
                // own, among others) writes under /data while it is copied; a
                // turn running at the hold runs on, its process stopped as it
                // ends. The session stays, for a turn handed as the hold came,
                // and its next turn resumes it.
                crate::ev!(&format!("{name}.held"), { "agent": agent, "chat": chat });
                if let Some(p) = proc.take() {
                    stop(p).await;
                }
            }
            _ = tokio::time::sleep(draft_left), if draft_at.is_some() => {
                if let Some(t) = turn.as_mut() {
                    if let Some(text) = due_draft(t, Instant::now()) {
                        let _ = events.send(Event::Draft { turn: t.id.clone(), text }).await;
                    }
                }
            }
            _ = tokio::time::sleep(idle_left), if turn.is_none() && asking.is_none() => {
                // idle: its process stops, and so does this task
                break;
            }
        }
    }
    if let Some(p) = proc.take() {
        stop(p).await;
    }
}

/// A command of the menu said as a turn: `/new` starts the chat's next
/// session (its count one on, its process stopped), and says so.
async fn command<S>(ts: &TurnStart, gen_key: &str, generations: &Arc<Mutex<Generations>>, proc: &mut Option<Proc<S>>, events: &mpsc::Sender<Event>) -> Outcome {
    let name = ts.text.trim().trim_start_matches('/').split_whitespace().next().unwrap_or("");
    match name {
        "new" => {
            if let Some(p) = proc.take() {
                stop(p).await;
            }
            let bumped = generations.lock().expect("generations").bump(gen_key);
            match bumped {
                Ok(_) => {
                    let _ = events.send(Event::Reply { turn: ts.turn.clone(), part: 1, text: "Started a new conversation.".into() }).await;
                    Outcome::Idle
                }
                Err(e) => Outcome::Error(format!("could not start a new conversation: {e}")),
            }
        }
        other => Outcome::Error(format!("/{other} is not one of this agent's commands")),
    }
}

/// What a turn's message says to the CLI: what it should know first (the
/// note), the message it quotes, who said it, and the files sent with it.
///
/// The CLI reads who said what from the `[name]` that starts a line (it has
/// no field for the speaker, as Hermes has), so only the bridge starts
/// one: a name keeps to one label (`speaker`), a file's name and type keep
/// to their line (`one_line`), and the lines after the first of a message,
/// a quote or the note (the bridge's own words, but carrying names and
/// words of others) are indented (`indented`), as the recap's are
/// (note.rs). A one-line message under a plain name reads as it always did.
pub fn message(ts: &TurnStart) -> String {
    let mut out = String::new();
    if let Some(note) = &ts.note {
        out.push_str(&format!("[Recent channel messages]\n{}\n\n[New message]\n", indented(note)));
    }
    if let Some(q) = &ts.quote {
        let whose = if q.own { "your previous message" } else { "" };
        let quoted = indented(&q.text);
        if whose.is_empty() {
            out.push_str(&format!("[Replying to: \"{quoted}\"]\n"));
        } else {
            out.push_str(&format!("[Replying to {whose}: \"{quoted}\"]\n"));
        }
    }
    let who = speaker(&ts.asker_name);
    out.push_str(&format!("[{who}] {}", indented(&ts.text)));
    for f in &ts.files {
        out.push_str(&format!("\n[{who} sent a file: '{}' ({}). It is on your computer at: {}]", one_line(&f.name), one_line(&f.media_type), f.path.display()));
    }
    let unread = ts.attachments.len().saturating_sub(ts.files.len());
    if unread > 0 {
        out.push_str(&format!("\n[{who} also sent {unread} file{} that could not be read]", if unread == 1 { "" } else { "s" }));
    }
    out
}

/// A speaker's name as one label: no brackets (which would close it or
/// open another) and no line breaks; nothing left is "someone".
pub fn speaker(name: &str) -> String {
    let name: String = one_line(name).chars().filter(|c| !matches!(c, '[' | ']')).collect();
    let name = name.trim();
    if name.is_empty() {
        "someone".to_string()
    } else {
        name.to_string()
    }
}

/// `text` on one line: each line break a space.
pub fn one_line(text: &str) -> String {
    text.chars().map(|c| if c == '\n' || crate::note::breaks_line(c) { ' ' } else { c }).collect()
}

/// `text` with every line after its first indented two spaces, each kind
/// of line break read as one, so no line of it starts as a label does.
pub fn indented(text: &str) -> String {
    let text: String = text.replace("\r\n", "\n").chars().map(|c| if crate::note::breaks_line(c) { '\n' } else { c }).collect();
    text.replace('\n', "\n  ")
}

/// How an install ended.
#[derive(Debug, PartialEq)]
pub enum Installed {
    /// The CLI, its version as it says it.
    Done(String),
    /// Why not, in words.
    Failed(String),
    /// Its turn was stopped while it ran.
    Stopped,
    /// Its turn was let go of while it ran (the bridge ended it).
    LetGo,
}

/// `program` as its person runs it: as `run_as`, with their home and the
/// CLI's own folder in it (their sign-in), none of the bridge's or anyone's
/// settings of it (`Wire::withheld`).
pub fn as_person<W: Wire>(wire: &W, cfg: &CliConfig, program: &Path) -> tokio::process::Command {
    let mut c = tokio::process::Command::new(program);
    for (name, _) in std::env::vars_os() {
        if name.to_str().is_none_or(|n| wire.withheld(n)) {
            c.env_remove(&name);
        }
    }
    c.env("HOME", &cfg.home);
    if let Some(var) = wire.words().config_env {
        c.env(var, &cfg.config_dir);
    }
    if let Some((uid, gid)) = cfg.run_as {
        c.uid(uid).gid(gid);
    }
    c
}

/// `work`, unless its turn is cut first: a Stop ends it stopped, a let-go
/// (or the session's end) lets it go; one already waiting wins over `work`
/// done (`biased`). Only the turn's own messages come meanwhile (the bridge
/// runs one turn of a chat at a time, and tells a let-go first); any other
/// is dropped. `work` is dropped with it, and what it held (a login's
/// process group) with that.
pub async fn uncut<T>(turn: &str, rx: &mut mpsc::Receiver<ToSession>, work: impl Future<Output = T>) -> Result<T, SignIn> {
    tokio::pin!(work);
    // bounded by `work`: each pass takes one message
    loop {
        tokio::select! {
            biased;
            m = rx.recv() => match m {
                Some(ToSession::Stop(t)) if t == turn => return Err(SignIn::Ended(Outcome::Stopped)),
                Some(ToSession::Forget(t)) if t == turn => return Err(SignIn::LetGo),
                None => return Err(SignIn::LetGo),
                Some(_) => {}
            },
            v = &mut work => return Ok(v),
        }
    }
}

/// Before a session's CLI starts: signed in already, or its person signs
/// in from the turn's card (`Wire::sign_in`). True once signed in; else
/// the turn ended saying why, or, let go of, saying nothing. A Stop or a
/// let-go while it looks is honoured: no session begins.
async fn ensure_signed_in<W: Wire>(wire: &W, cfg: &CliConfig, ts: &TurnStart, rx: &mut mpsc::Receiver<ToSession>, events: &mpsc::Sender<Event>) -> bool {
    let signed = match uncut(&ts.turn, rx, wire.signed_in(cfg)).await {
        Ok(true) => return true,
        Ok(false) => {
            crate::ev!(&format!("{}.signed_out", wire.name()), { "turn": ts.turn });
            wire.sign_in(cfg, &ts.turn, rx, events).await
        }
        Err(cut) => cut,
    };
    match signed {
        SignIn::Done => {
            let step = Step { tool: "sign-in".into(), args: wire.words().signed_in.into(), ok: true, excerpt: String::new(), category: Category::Shell, evidence: None };
            let _ = events.send(Event::Step { turn: ts.turn.clone(), step }).await;
            true
        }
        SignIn::Ended(outcome) => {
            let _ = events.send(Event::End { turn: ts.turn.clone(), outcome }).await;
            false
        }
        SignIn::LetGo => false,
    }
}

/// Its person said Install (on its card, or late: `LateCard`): its maker's
/// installer, unless the CLI is there by now (an answer delivered twice
/// installs once), the turn told it ran. True once it is installed; else
/// the turn (`turn`) ended saying why, or, let go of, saying nothing.
async fn ensure_installed<W: Wire>(wire: &W, cfg: &CliConfig, turn: &str, rx: &mut mpsc::Receiver<ToSession>, events: &mpsc::Sender<Event>) -> bool {
    if cfg.bin.is_file() {
        return true;
    }
    let words = wire.words();
    let Some(command) = cfg.installer.clone() else {
        let _ = events.send(Event::End { turn: turn.to_string(), outcome: Outcome::Error(words.not_installed.into()) }).await;
        return false;
    };
    let outcome = match install(wire, cfg, &command, rx, turn).await {
        Installed::Done(version) => {
            let step = Step { tool: "installer".into(), args: format!("{}'s installer ({} {version})", words.maker, words.product), ok: true, excerpt: String::new(), category: Category::Shell, evidence: None };
            let _ = events.send(Event::Step { turn: turn.to_string(), step }).await;
            return true;
        }
        Installed::Failed(why) => Outcome::Error(why),
        Installed::Stopped => Outcome::Stopped,
        // the bridge ended it: it says nothing more
        Installed::LetGo => return false,
    };
    let _ = events.send(Event::End { turn: turn.to_string(), outcome }).await;
    false
}

/// A process group this runtime started, killed whole unless it ended.
pub struct Group(pub Option<u32>);

impl Drop for Group {
    fn drop(&mut self) {
        if let Some(pid) = self.0.and_then(|p| i32::try_from(p).ok()) {
            // SAFETY: a signal to a process group this runtime started
            unsafe { libc::kill(-pid, libc::SIGKILL) };
        }
    }
}

/// Its maker's installer (`command`, by `sh -c`), run as the agents' user
/// (`run_as`) with its person's home (`home`, its data in that home's
/// `.local/share`, as its desktop's), for at most `INSTALL_MS_MAX`; then
/// its `--version`. A Stop or a let-go of its turn (`turn`) cuts it, its
/// whole process group killed.
async fn install<W: Wire>(wire: &W, cfg: &CliConfig, command: &str, rx: &mut mpsc::Receiver<ToSession>, turn: &str) -> Installed {
    let product = wire.words().product;
    let failed = |why: String| Installed::Failed(format!("{product} didn't install: {why}"));
    if let Err(e) = std::fs::create_dir_all(&cfg.home) {
        return failed(format!("{}: {e}", cfg.home.display()));
    }
    let mut c = tokio::process::Command::new("sh");
    c.arg("-c").arg(command).current_dir(&cfg.home);
    for (name, _) in std::env::vars_os() {
        if name.to_str().is_none_or(|n| wire.withheld(n)) {
            c.env_remove(&name);
        }
    }
    c.env("HOME", &cfg.home).env("XDG_DATA_HOME", cfg.home.join(".local/share"));
    if let Some((uid, gid)) = cfg.run_as {
        c.uid(uid).gid(gid);
    }
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0);
    let child = match c.spawn() {
        Ok(c) => c,
        Err(e) => return failed(e.to_string()),
    };
    let mut group = Group(child.id());
    crate::ev!(&format!("{}.install", wire.name()), { "turn": turn });
    let out = child.wait_with_output();
    tokio::pin!(out);
    let deadline = tokio::time::sleep(Duration::from_millis(INSTALL_MS_MAX));
    tokio::pin!(deadline);
    // bounded by `INSTALL_MS_MAX`: one message of its session per pass
    let out = loop {
        tokio::select! {
            o = &mut out => break o,
            _ = &mut deadline => return failed("the installer took too long".into()),
            m = rx.recv() => match m {
                Some(ToSession::Stop(t)) if t == turn => return Installed::Stopped,
                Some(ToSession::Forget(t)) if t == turn => return Installed::LetGo,
                None => return Installed::LetGo,
                Some(_) => {}
            }
        }
    };
    group.0 = None;
    let out = match out {
        Ok(o) => o,
        Err(e) => return failed(e.to_string()),
    };
    if !out.status.success() {
        let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        let tail: Vec<&str> = said.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        return failed(records::cut(&tail[tail.len().saturating_sub(3)..].join(" "), 300));
    }
    // as its person would find it: the launcher it put where this computer looks
    let mut v = tokio::process::Command::new(&cfg.bin);
    v.arg("--version").env("HOME", &cfg.home).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    if let Some((uid, gid)) = cfg.run_as {
        v.uid(uid).gid(gid);
    }
    match tokio::time::timeout(Duration::from_secs(30), v.output()).await {
        Ok(Ok(o)) if o.status.success() => {
            let version = wire.version(&String::from_utf8_lossy(&o.stdout));
            crate::ev!(&format!("{}.installed", wire.name()), { "turn": turn, "version": version });
            Installed::Done(version)
        }
        _ => failed(format!("the installer finished, but {product} isn't where this computer looks for it")),
    }
}

/// The credential environment variables a CLI process is started with
/// (first occurrence per variable name wins, matching Hermes' `credential_vars`).
pub fn credential_env_vars<W: Wire>(wire: &W, agent: &Agent) -> Vec<(String, String)> {
    let mut vars: Vec<(String, String)> = Vec::new();
    for cred in &agent.credentials {
        for e in cred.env.iter().filter(|e| !wire.withheld(e)) {
            if !vars.iter().any(|(n, _)| n == e) {
                vars.push((e.clone(), cred.placeholder.clone()));
            }
        }
    }
    vars
}

/// Where an agent's multi-account connections catalog is stored, under
/// `config_dir` (outside the agent's working repository so `git add`
/// never picks it up).
pub fn connections_file(config_dir: &Path, fragment: &str) -> PathBuf {
    config_dir.join(crate::runtime::CLAUDE_CONNECTIONS_DIR).join(format!("{fragment}.json"))
}

/// Writes the agent's multi-account connections catalog (`FRAGMENT_CONNECTIONS_FILE`)
/// atomically under `config_dir` when its contents changed, without following
/// any guest-controlled symlinks: opens `<config_dir>/fragment-connections`
/// with `O_DIRECTORY | O_NOFOLLOW` (never calling path-based `chown` on the
/// directory) and creates/fchowns/renames the file strictly through that
/// directory descriptor (`openat` `O_CREAT | O_EXCL | O_NOFOLLOW` + `fchown`
/// + `renameat`).
pub fn write_connections_file(config_dir: &Path, agent: &Agent, run_as: Option<(u32, u32)>) -> std::io::Result<PathBuf> {
    use std::ffi::CString;
    use std::io::Write;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::io::{AsRawFd, FromRawFd, OwnedFd};

    std::fs::create_dir_all(config_dir)?;
    let dir = config_dir.join(crate::runtime::CLAUDE_CONNECTIONS_DIR);
    let dir_c = CString::new(dir.as_os_str().as_bytes()).map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "nul in path"))?;
    // Create the subdirectory if absent; never chown it (root-owned 0755 is
    // traversable by the agent user and cannot be abused via a planted symlink).
    // SAFETY: `dir_c` is a valid NUL-terminated path.
    if unsafe { libc::mkdir(dir_c.as_ptr(), 0o755) } != 0 {
        let e = std::io::Error::last_os_error();
        if e.kind() != std::io::ErrorKind::AlreadyExists {
            return Err(e);
        }
    }
    // Open the directory without following symlinks so all subsequent operations
    // stay pinned to this real directory inode.
    // SAFETY: `dir_c` is a valid NUL-terminated path.
    let raw_dirfd = unsafe { libc::open(dir_c.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC) };
    if raw_dirfd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `raw_dirfd` is a valid open file descriptor we just created.
    let dirfd = unsafe { OwnedFd::from_raw_fd(raw_dirfd) };

    let file_name = format!("{}.json", agent.fragment);
    let file_c = CString::new(file_name.as_bytes()).map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "nul in filename"))?;
    let path = connections_file(config_dir, &agent.fragment);
    let text = crate::runtime::connections_json(agent);

    let unchanged = {
        // SAFETY: `dirfd` and `file_c` are valid; O_NOFOLLOW rejects symlinks and
        // O_NONBLOCK prevents a planted FIFO from blocking before the regular-file check.
        let existing = unsafe { libc::openat(dirfd.as_raw_fd(), file_c.as_ptr(), libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC) };
        if existing >= 0 {
            // SAFETY: `existing` is a newly opened regular/non-symlink fd.
            let mut f = unsafe { std::fs::File::from_raw_fd(existing) };
            let is_regular = f.metadata().map(|m| m.is_file()).unwrap_or(false);
            if is_regular {
                let mut cur = String::new();
                use std::io::Read;
                f.read_to_string(&mut cur).is_ok() && cur == text
            } else {
                false
            }
        } else {
            false
        }
    };
    if !unchanged {
        static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0)
            ^ TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let tmp_name = format!("{}.{}-{:016x}.tmp", agent.fragment, std::process::id(), nonce);
        let tmp_c = CString::new(tmp_name.as_bytes()).map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "nul in tmp filename"))?;
        // SAFETY: `dirfd` and `tmp_c` are valid; O_CREAT|O_EXCL|O_NOFOLLOW never follows symlinks.
        let raw_fd = unsafe { libc::openat(dirfd.as_raw_fd(), tmp_c.as_ptr(), libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC, 0o644) };
        if raw_fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: `raw_fd` is a newly opened descriptor.
        let mut f = unsafe { std::fs::File::from_raw_fd(raw_fd) };
        let write_result = (|| -> std::io::Result<()> {
            f.write_all(text.as_bytes())?;
            if let Some((uid, gid)) = run_as {
                // SAFETY: `f` is an open file descriptor we created with O_CREAT|O_EXCL|O_NOFOLLOW.
                if unsafe { libc::fchown(f.as_raw_fd(), uid, gid) } != 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            drop(f);
            // SAFETY: `dirfd`, `tmp_c`, and `file_c` are valid.
            if unsafe { libc::renameat(dirfd.as_raw_fd(), tmp_c.as_ptr(), dirfd.as_raw_fd(), file_c.as_ptr()) } != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        })();
        if write_result.is_err() {
            // SAFETY: best-effort cleanup of the temp file we created inside `dirfd`.
            unsafe { libc::unlinkat(dirfd.as_raw_fd(), tmp_c.as_ptr(), 0) };
        }
        write_result?;
    }
    Ok(path)
}

/// Removes an agent's connection catalog without following symlinks on its
/// directory, so a failed catalog refresh never leaves a stale nickname map
/// behind for explicit account selection.
pub fn remove_connections_file(config_dir: &Path, fragment: &str) -> std::io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::io::{AsRawFd, FromRawFd, OwnedFd};

    let dir = config_dir.join(crate::runtime::CLAUDE_CONNECTIONS_DIR);
    let dir_c = CString::new(dir.as_os_str().as_bytes()).map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "nul in path"))?;
    // SAFETY: `dir_c` is a valid NUL-terminated path; O_NOFOLLOW rejects symlinks.
    let raw_dirfd = unsafe { libc::open(dir_c.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC) };
    if raw_dirfd < 0 {
        let e = std::io::Error::last_os_error();
        return if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) };
    }
    // SAFETY: `raw_dirfd` is a valid open file descriptor we just created.
    let dirfd = unsafe { OwnedFd::from_raw_fd(raw_dirfd) };
    let file_name = format!("{fragment}.json");
    let file_c = CString::new(file_name.as_bytes()).map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "nul in filename"))?;
    // SAFETY: `dirfd` and `file_c` are valid; unlinkat operates only inside `dirfd`.
    if unsafe { libc::unlinkat(dirfd.as_raw_fd(), file_c.as_ptr(), 0) } != 0 {
        let e = std::io::Error::last_os_error();
        if e.kind() != std::io::ErrorKind::NotFound {
            return Err(e);
        }
    }
    Ok(())
}

/// `text`, written as `path` unless it holds it already, owned by
/// `run_as`: how an agent's folder gets the files its runtime writes.
pub fn keep(path: &Path, text: &str, run_as: Option<(u32, u32)>) -> std::io::Result<()> {
    if std::fs::read_to_string(path).ok().as_deref() != Some(text) {
        std::fs::write(path, text)?;
        if let Some((uid, gid)) = run_as {
            std::os::unix::fs::chown(path, Some(uid), Some(gid))?;
        }
    }
    Ok(())
}

/// A turn's message to its session's CLI (session `id`), started for it,
/// resuming the session if its CLI kept it (`resume`), when none runs; one
/// that will not start ends saying why.
#[allow(clippy::too_many_arguments)]
async fn begin<W: Wire>(wire: &W, cfg: &CliConfig, ts: &TurnStart, cwd: &Path, id: &str, resume: bool, proc: &mut Option<Proc<W::Proc>>, turn: &mut Option<Turn>, events: &mpsc::Sender<Event>, lease: Lease) {
    let name = wire.name();
    let message = message(ts);
    if let Err(e) = write_connections_file(&cfg.config_dir, &ts.agent, cfg.run_as) {
        crate::ev!(&format!("{name}.connections_failed"), { "agent": ts.agent.fragment, "turn": ts.turn, "error": e.to_string() });
        let _ = remove_connections_file(&cfg.config_dir, &ts.agent.fragment);
        if let Some(p) = proc.take() {
            stop(p).await;
        }
        let _ = events.send(Event::End { turn: ts.turn.clone(), outcome: Outcome::Error(format!("could not refresh connections catalog: {e}")) }).await;
        return;
    }
    // its agent asks another model or effort now (`agent.json`), or its
    // credential env vars changed (e.g. default account switched): the
    // process it idles in stops between turns, and this turn resumes the
    // session on the new ones
    let flags = wire.flags(cfg, &ts.agent);
    let env_vars = credential_env_vars(wire, &ts.agent);
    if let Some(p) = proc.take_if(|p| p.flags != flags || p.env_vars != env_vars) {
        crate::ev!(&format!("{name}.flags_changed"), { "turn": ts.turn, "from": p.flags, "to": flags });
        stop(p).await;
    }
    if proc.is_none() {
        match spawn(wire, cfg, &ts.agent, cwd, id, resume).await {
            Ok(p) => *proc = Some(p),
            Err(why) => {
                let _ = events.send(Event::End { turn: ts.turn.clone(), outcome: Outcome::Error(why) }).await;
                return;
            }
        }
    }
    let p = proc.as_mut().expect("started");
    let started = p.started;
    match wire.tell(p, &message).await {
        Ok(()) => {
            let _ = events.send(Event::Taken { turn: ts.turn.clone() }).await;
        }
        Err(e) => crate::ev!(&format!("{name}.write"), { "turn": ts.turn, "error": e.to_string() }),
    }
    *turn = Some(Turn { id: ts.turn.clone(), agent: ts.agent.clone(), message: (!started).then_some(message), retried: false, part: 1, draft: String::new(), drafted_at: None, draft_due: false, calls: HashMap::new(), said: None, asked: Vec::new(), stopping: false, _lease: lease });
}

/// Starts the session's CLI: resuming it, or naming it new.
async fn spawn<W: Wire>(wire: &W, cfg: &CliConfig, agent: &Agent, cwd: &Path, id: &str, resume: bool) -> Result<Proc<W::Proc>, String> {
    let words = wire.words();
    wire.prepare(cwd, agent, cfg.run_as).map_err(|e| format!("{}: {e}", cwd.display()))?;
    let conn_path = write_connections_file(&cfg.config_dir, agent, cfg.run_as).map_err(|e| {
        let _ = remove_connections_file(&cfg.config_dir, &agent.fragment);
        format!("{}: {e}", cfg.config_dir.display())
    })?;
    let flags = wire.flags(cfg, agent);
    let mut c = as_person(wire, cfg, &cfg.bin);
    c.args(wire.args(cfg, id, resume, &flags));
    c.current_dir(cwd);
    // its terminal's `fragment` acts as the agent, for its owner, as a
    // Hermes agent's does (its profile's environment)
    c.env("FRAGMENT_AS_AGENT", &agent.fragment)
        .env("FRAGMENT_FOR", &agent.owner)
        .env("FRAGMENT_CONNECTIONS_FILE", &conn_path);
    // the agent's connections, as every runtime's tools get them: a
    // placeholder its computer's egress swaps (never a model's key)
    let env_vars = credential_env_vars(wire, agent);
    for (e, placeholder) in &env_vars {
        c.env(e, placeholder);
    }
    c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let mut child = c.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => words.not_installed.to_string(),
        _ => format!("{} did not start: {e}", words.product),
    })?;
    let stdin = child.stdin.take().expect("piped");
    let stdout = child.stdout.take().expect("piped");
    let mut err = child.stderr.take().expect("piped");
    let (tx, lines) = mpsc::channel(256);
    tokio::spawn(async move {
        let mut r = BufReader::new(stdout).lines();
        // bounded by the process: ends with its output
        while let Ok(Some(l)) = r.next_line().await {
            if tx.send(l).await.is_err() {
                return;
            }
        }
    });
    let stderr = Arc::new(Mutex::new(String::new()));
    let tail = stderr.clone();
    tokio::spawn(async move {
        let mut buf = [0u8; 1024];
        // bounded by the process: ends with its output
        while let Ok(n) = err.read(&mut buf).await {
            if n == 0 {
                return;
            }
            let mut t = tail.lock().expect("stderr");
            t.push_str(&String::from_utf8_lossy(&buf[..n]));
            if t.len() > STDERR_TAIL_MAX_BYTES {
                let cut = t.len() - STDERR_TAIL_MAX_BYTES;
                let at = (cut..t.len()).find(|i| t.is_char_boundary(*i)).unwrap_or(t.len());
                t.drain(..at);
            }
        }
    });
    crate::ev!(&format!("{}.start", wire.name()), { "agent": agent.fragment, "session": id, "resume": resume });
    let mut p = Proc { child, stdin, lines, stderr, resumed: resume, started: false, wire: wire.opened(cwd, id, resume, &flags), flags, env_vars };
    if let Err(why) = wire.hello(&mut p).await {
        crate::ev!(&format!("{}.hello_failed", wire.name()), { "agent": agent.fragment, "session": id, "error": records::cut(&why, 300) });
        let _ = p.child.start_kill();
        let _ = p.child.wait().await;
        return Err(why);
    }
    Ok(p)
}

/// One JSON line to the CLI's input.
pub async fn write(stdin: &mut ChildStdin, v: &Value) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(v).expect("a JSON value");
    line.push(b'\n');
    stdin.write_all(&line).await?;
    stdin.flush().await
}

/// The next line of the running process's output; none once it ended. With
/// no process, never.
async fn next_line<S>(proc: &mut Option<Proc<S>>) -> Option<String> {
    match proc.as_mut() {
        Some(p) => p.lines.recv().await,
        None => std::future::pending().await,
    }
}

/// A turn the bridge let go of (`Forget`: it went quiet past its bound, or
/// its agent left), or one a Start found still running, ends on its
/// process before any other turn starts there: interrupted, its remaining
/// output read and dropped until its end (`Wire::drained`). One that
/// gives none within `drain` (an interrupt unanswered, a process hung) has
/// its process replaced, stopped and killed past a grace, and the next turn
/// resumes the session in a new one. So one turn's words and end are never
/// another's (Alex's review of #812). Holds the session's other commands
/// meanwhile, as the next turn's start must wait.
async fn retire_turn<W: Wire>(wire: &W, proc: &mut Option<Proc<W::Proc>>, requests: &mut u64, drain: Duration, turn: &str) {
    let Some(p) = proc.as_mut() else { return };
    *requests += 1;
    wire.interrupt(p, *requests).await;
    let ended = tokio::time::timeout(drain, async {
        // bounded by the drain's timeout, or the process's output ending
        while let Some(line) = p.lines.recv().await {
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            if wire.drained(p, &v).await {
                return true;
            }
        }
        false
    })
    .await
    .unwrap_or(false);
    crate::ev!(&format!("{}.retired", wire.name()), { "turn": turn, "ended": ended });
    if !ended {
        if let Some(p) = proc.take() {
            stop(p).await;
        }
    }
}

/// A session's process stops: its input closes (it finishes and exits),
/// and past a grace it is killed.
async fn stop<S>(mut p: Proc<S>) {
    drop(p.stdin);
    if tokio::time::timeout(Duration::from_millis(EXIT_GRACE_MS), p.child.wait()).await.is_err() {
        let _ = p.child.start_kill();
        let _ = p.child.wait().await;
    }
}

/// When a draft that grew since it was said is to be said again: its
/// interval out.
pub fn draft_due(t: &Turn) -> Option<Instant> {
    let at = t.drafted_at.filter(|_| t.draft_due)?;
    Some(at + Duration::from_millis(limits::DRAFT_INTERVAL_MS))
}

/// The draft so far, when it grew and its interval is out (a turn's first
/// at once).
pub fn due_draft(t: &mut Turn, now: Instant) -> Option<String> {
    if !t.draft_due || draft_due(t).is_some_and(|due| now < due) {
        return None;
    }
    t.draft_due = false;
    t.drafted_at = Some(now);
    Some(records::cut_bytes(&t.draft, limits::DRAFT_TEXT_MAX_BYTES))
}

/// A call's place in its response: one after the last call said, when that
/// was the same response's, else the first.
pub fn place(said: &mut Option<(String, u32)>, response: &str) -> u32 {
    match said {
        Some((r, next)) if r == response => std::mem::replace(next, *next + 1),
        said => {
            *said = Some((response.to_string(), 1));
            0
        }
    }
}

/// The cards of a question the CLI asked (`questions`, each with its
/// `question` and `options[].label`), each by its call's id and its place
/// (so a call asked again is the same card), its options, and "Other" in
/// words, answered on the computer alone (`PromptOption::computer`, never
/// in a record) when the question says it is secret (`isSecret`); kept as
/// the turn's (`Turn::asked`), the call's answer waiting on them all
/// (`answered`).
pub async fn ask_cards(t: &mut Turn, request: &str, tool_use_id: &str, input: Value, questions: &[Value], events: &mpsc::Sender<Event>) {
    let mut cards = Vec::new();
    for (i, q) in questions.iter().enumerate() {
        let card = format!("{}-q{i}", records::cut(tool_use_id, 56));
        let text = q["question"].as_str().unwrap_or("").to_string();
        let labels: Vec<String> = q["options"].as_array().into_iter().flatten().filter_map(|o| o["label"].as_str().map(str::to_string)).collect();
        let mut options: Vec<PromptOption> = labels.iter().enumerate().map(|(j, l)| PromptOption { id: format!("o{j}"), label: l.clone(), style: None, words: false, computer: false }).collect();
        let secret = q["isSecret"] == true;
        options.push(PromptOption { id: "other".into(), label: if secret { "Your answer" } else { "Other" }.into(), style: None, words: true, computer: secret });
        let _ = events.send(Event::Prompt { turn: t.id.clone(), prompt: card.clone(), text: text.clone(), options, ttl_ms: None }).await;
        cards.push((card, text, labels, None));
    }
    t.asked.push(Asked { request: request.to_string(), tool_use_id: tool_use_id.to_string(), input, cards });
}

/// A card's answer (none: it expired), kept on its question: the question
/// whole once each of its cards is answered (`Ok`), refused once one is not
/// (`Err`), or neither yet (`None`). Its cards are the turn's no more once
/// it is whole or refused.
pub fn answered(t: &mut Turn, prompt: &str, option: Option<String>, words: Option<String>) -> Option<Result<Asked, Asked>> {
    let i = t.asked.iter().position(|a| a.cards.iter().any(|c| c.0 == prompt))?;
    let a = &mut t.asked[i];
    let card = a.cards.iter_mut().find(|c| c.0 == prompt).expect("found");
    let said = match option.as_deref() {
        None => None,
        Some("other") => Some(words.unwrap_or_default()),
        Some(o) => o.strip_prefix('o').and_then(|n| n.parse::<usize>().ok()).and_then(|n| card.2.get(n).cloned()).or(words),
    };
    let Some(said) = said else {
        return Some(Err(t.asked.remove(i)));
    };
    card.3 = Some(said);
    if a.cards.iter().all(|c| c.3.is_some()) {
        return Some(Ok(t.asked.remove(i)));
    }
    None
}

/// Its sessions' folder of what the runtime keeps of its own, as JSON:
/// `<state_dir>/<file>`, read whole (none or unread: empty) and written
/// whole, renamed into place.
pub struct Kept {
    path: PathBuf,
    pub of: BTreeMap<String, String>,
}

impl Kept {
    pub fn load(state_dir: &Path, file: &str) -> Kept {
        let path = state_dir.join(file);
        let of = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Kept { path, of }
    }

    pub fn set(&mut self, key: &str, value: &str) -> std::io::Result<()> {
        self.of.insert(key.to_string(), value.to_string());
        let tmp = self.path.with_extension("json.tmp");
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&tmp, serde_json::to_vec(&self.of).expect("a map of strings"))?;
        std::fs::rename(&tmp, &self.path)
    }
}

/// What of `SOUL.md` an agent's `AGENTS.md` carries, at most: well within
/// the project instructions Codex reads (32 KiB by default).
pub const SOUL_MAX_BYTES: usize = 16 * 1024;

/// The agent's `AGENTS.md`, which Codex and Antigravity each read in its
/// working folder as a conversation starts (and nothing above it): who it
/// is, the `fragment` CLI that acts as it, how it asks for a secret
/// (`runtime::SECRETS`), and its soul (`soul`: its
/// `SOUL.md`, none if it has none), carried whole, as Claude Code's
/// `@SOUL.md` imports it (neither imports a file, and a read of it would be
/// a step of every conversation's first turn).
pub fn agents_md(agent: &Agent, soul: Option<&str>) -> String {
    let soul = match soul.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) if s.len() > SOUL_MAX_BYTES => format!("{}\n\n(The rest is in `SOUL.md`.)", records::cut_bytes(s, SOUL_MAX_BYTES)),
        Some(s) => s.to_string(),
        None => "Your owner hasn't written it yet.".to_string(),
    };
    format!(
        "# This computer\n\n\
         You are {name}, an agent fragment (`{fragment}`) on its owner's computer, working for `{owner}`. Each chat you are in is a fragment; what you write in your turn is your reply there.\n\n\
         The `fragment` CLI acts as you here: the computer signs each request as you, so it needs no login or keys, and it acts for your owner where they may. Run `fragment skill` for its guide: making, deploying and sharing apps, reading and writing fragments, routines, and search.\n\n\
         {secrets}\n\n\
         Your computer writes this file again when it changes. Keep your own notes in `NOTES.md` in this folder, and read them when you need them. Your agent fragment keeps them and `SOUL.md`, so they outlast this computer.\n\n\
         # Who you are and your job\n\n\
         This is your `SOUL.md`, in this folder, which your owner edits too.\n\n\
         {soul}\n",
        name = agent.name,
        fragment = agent.fragment,
        owner = agent.owner,
        secrets = crate::runtime::SECRETS,
    )
}

/// The agent's working directory, made ready for a CLI that reads
/// `AGENTS.md`: its own (`run_as`'s), with its `AGENTS.md` as it is now
/// (its soul as it is now).
pub fn prepare_agents_md(cwd: &Path, agent: &Agent, run_as: Option<(u32, u32)>) -> std::io::Result<()> {
    std::fs::create_dir_all(cwd)?;
    if let Some((uid, gid)) = run_as {
        std::os::unix::fs::chown(cwd, Some(uid), Some(gid))?;
    }
    let soul = std::fs::read_to_string(cwd.join("SOUL.md")).ok();
    keep(&cwd.join("AGENTS.md"), &agents_md(agent, soul.as_deref()), run_as)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: what a turn's file is the speaker's line, and a name with
    /// brackets or breaks keeps to one label.
    #[test]
    fn a_speaker_keeps_to_one_label() {
        assert_eq!(speaker("[ann]\nbo"), "ann bo");
        assert_eq!(speaker(" "), "someone");
    }

    /// Goal: its folder is ready for a CLI that reads `AGENTS.md`: one
    /// naming it, the `fragment` CLI, how it asks for a secret (FIN-1299)
    /// and its soul. Replay: the same agent again writes nothing.
    #[test]
    fn an_agents_folder_names_it_its_soul_and_the_cli() {
        let dir = std::env::temp_dir().join(format!("cli-agents-md-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let a = Agent { fragment: "rowan--k3x9".into(), identity: "npub1rowan".into(), name: "Rowan".into(), owner: "npub1paul".into(), credentials: vec![], key: None, runtime: Some("codex".into()), claude: Default::default() };
        let cwd = dir.join("work").join(&a.fragment);
        prepare_agents_md(&cwd, &a, None).expect("prepared");
        let agents = std::fs::read_to_string(cwd.join("AGENTS.md")).expect("its AGENTS.md");
        for said in ["You are Rowan", "`rowan--k3x9`", "`npub1paul`", "`fragment skill`", crate::runtime::SECRETS, "`SOUL.md`", "`NOTES.md`", "Your owner hasn't written it yet."] {
            assert!(agents.contains(said), "{said}: {agents}");
        }
        let long_ago = std::time::UNIX_EPOCH + Duration::from_secs(1);
        std::fs::File::options().write(true).open(cwd.join("AGENTS.md")).and_then(|f| f.set_modified(long_ago)).expect("its time set");
        prepare_agents_md(&cwd, &a, None).expect("again");
        assert_eq!(std::fs::metadata(cwd.join("AGENTS.md")).and_then(|m| m.modified()).expect("a time"), long_ago, "replay writes nothing");
        assert!(!cwd.join("CLAUDE.md").exists(), "nothing of Claude Code's");
        // its soul, carried whole: written again as it changes
        std::fs::write(cwd.join("SOUL.md"), "You grow tomatoes.\n").expect("its soul");
        prepare_agents_md(&cwd, &a, None).expect("its soul now");
        let agents = std::fs::read_to_string(cwd.join("AGENTS.md")).expect("again");
        assert!(agents.ends_with("You grow tomatoes.\n") && !agents.contains("hasn't written"), "{agents}");
        // invalid: past its bound, cut, and the rest named
        std::fs::write(cwd.join("SOUL.md"), "a".repeat(SOUL_MAX_BYTES + 10)).expect("a long soul");
        prepare_agents_md(&cwd, &a, None).expect("cut");
        let agents = std::fs::read_to_string(cwd.join("AGENTS.md")).expect("again");
        assert!(agents.contains("(The rest is in `SOUL.md`.)") && agents.len() < SOUL_MAX_BYTES + 2048, "{}", agents.len());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
