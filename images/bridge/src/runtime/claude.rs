//! The `claude` runtime: Claude Code, the person's own unmodified `claude`,
//! signed in with their own plan (docs/bridge.md, "The Claude runtime").
//! The bridge drives it over its stream-json wire, as Anthropic's Agent SDK
//! does (`-p --input-format stream-json --output-format stream-json`), and
//! never sits between it and Anthropic: no proxy, no base URL, no key, and
//! no `ANTHROPIC_*` or `CLAUDE_CODE_*` setting of anyone's reaches it.
//!
//! - **A session per agent and chat**, and per room of a chat
//!   (`TurnStart::conversation`). Its id is derived from the two and the
//!   chat's `/new` count (`session_id`), so every life names the same
//!   one. A process is started for its first turn, resuming the session
//!   when its transcript is on disk (under `CLAUDE_CONFIG_DIR`, in `/data`,
//!   so a save carries it), and stops once idle. A process that dies leaves
//!   the session to the next turn, which Claude Code itself tells that the
//!   call it cut ended unknown (the spike: durable-agent-runtimes, "The
//!   Claude spike").
//! - **A turn** is one user message. Its text streams as drafts, each text
//!   block is a reply part, each tool call's result a step with its call's
//!   id, and its `result` its end.
//! - **No technical approvals** (Paul, 2026-10-14): tools run with
//!   permissions bypassed. `AskUserQuestion` alone still asks its host
//!   (`can_use_tool`): each of its questions is a card, its options and
//!   "Other" in words; the answers go back as the tool's `answers`.
//! - **Stop** is Claude Code's own interrupt, which stops the running tool
//!   too; never a lone kill (its tools run in process groups of their own,
//!   and would outlive it).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin};
use tokio::sync::{mpsc, watch};

use super::{Agent, ClaudeSettings, Command, Event, How, MenuItem, Runtime, RuntimeError, RuntimeFuture, RuntimeIo, TurnStart};
use crate::limits;
use crate::records::{self, Call, Category, Outcome, PromptOption, Step, ToolEvidence, ToolStatus};

/// Its owners' commands: a new conversation, and Stop.
pub const MENU: &[MenuItem] = &[
    MenuItem { name: "new", description: "Start a new conversation", args: None, how: How::Restart, refuse: &[] },
    MenuItem { name: "stop", description: "Stop the current reply", args: None, how: How::Stop, refuse: &[] },
];

/// The sessions a computer keeps a `claude` running for at once, at most:
/// each is a process of a few hundred MB; past this a turn is refused
/// saying so, and an idle one frees its place within `ClaudeConfig::idle`.
pub const SESSIONS_MAX: usize = 8;

/// What a line of `claude`'s stderr keeps, at most, for a turn's error.
const STDERR_TAIL_MAX_BYTES: usize = 2 * 1024;

/// How long a session's process is given to exit once its input closes,
/// before it is killed (its tools are stopped by its interrupt first).
const EXIT_GRACE_MS: u64 = 1_000;

/// How long a turn the bridge let go of is given to end on its process
/// once interrupted (`retire_turn`), before the process is replaced: an
/// interrupt answers within a second or two (the spike), and the next turn
/// waits on it.
pub const DRAIN_MS_DEFAULT: u64 = 10_000;

#[derive(Debug, Clone)]
pub struct ClaudeConfig {
    /// The unmodified `claude`, as Anthropic publishes it: the person's own
    /// install, which this image does not ship (docs/computers.md).
    pub bin: PathBuf,
    /// Its `HOME`: the person's, where Anthropic's installer put it and
    /// what Claude Code writes beside it (its versions as it updates), so
    /// the agent runs the same Claude Code its person installed.
    pub home: PathBuf,
    /// Its `CLAUDE_CONFIG_DIR`: the person's login and settings, and the
    /// sessions' transcripts and memory, under `/data` (the person's own,
    /// `<home>/.claude`, so `claude auth login` in their terminal signs the
    /// agent in).
    pub config_dir: PathBuf,
    /// Each agent's working directory is `<work_dir>/<agent fragment>`.
    pub work_dir: PathBuf,
    /// Where the runtime keeps each chat's `/new` count (`sessions.json`).
    pub state_dir: PathBuf,
    /// `--model`; none: the account's own default.
    pub model: Option<String>,
    /// A session's process stops after this long with no turn.
    pub idle: Duration,
    /// How long a turn let go of is given to end on its process before the
    /// process is replaced (`retire_turn`; `DRAIN_MS_DEFAULT`).
    pub drain: Duration,
    /// The user and group it runs as (`uid`, `gid`): the agents' own, never
    /// root, which Claude Code refuses to bypass permissions as. None: the
    /// bridge's.
    pub run_as: Option<(u32, u32)>,
    /// What installs it, run by `sh -c` when its person presses Install on
    /// a turn's card (`INSTALL_ASK`), as `run_as` with `home` its home:
    /// Anthropic's own installer (`INSTALLER`). None: a turn says it is not
    /// installed (`NOT_INSTALLED`), and offers nothing.
    pub installer: Option<String>,
}

pub struct Claude {
    pub config: ClaudeConfig,
}

/// The runtime's name, as an agent's `agent.json` names it.
pub const NAME: &str = "claude";

impl Runtime for Claude {
    fn name(&self) -> &'static str {
        NAME
    }

    fn menu(&self) -> &'static [MenuItem] {
        MENU
    }

    fn memory(&self) -> Option<super::Memory> {
        let (config_dir, work_dir) = (self.config.config_dir.clone(), self.config.work_dir.clone());
        Some(Arc::new(move |agent: &str| project(&config_dir, &work_dir.join(agent))))
    }

    fn run(self: Box<Self>, io: RuntimeIo) -> RuntimeFuture {
        Box::pin(run(self.config, io))
    }
}

/// A session's id: a UUID (version 4's layout) of the agent, its chat and
/// the chat's `/new` count, so every life of the bridge names the same one.
pub fn session_id(agent: &str, chat: &str, generation: u64) -> String {
    let d = Sha256::digest(format!("fragment claude session\0{agent}\0{chat}\0{generation}").as_bytes());
    let mut b = [0u8; 16];
    b.copy_from_slice(&d[..16]);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = records::hex(&b);
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

/// The person's `CLAUDE_CONFIG_DIR` in their home (`ClaudeConfig::config_dir`).
pub fn config_dir(home: &Path) -> PathBuf {
    home.join(".claude")
}

/// Claude Code's auto memory for an agent: `memory/` in its project
/// directory (`project`; its `MEMORY.md` index and a file a topic), when
/// no setting moves it and its working directory is no git repo's
/// subfolder (an agent's is its own). The boot syncs it with its agent
/// fragment (hermes-boot's sync.rs, FIN-542); the bridge's marker of what
/// the runtime last took (`fragment-seen`, beside it) is not synced, so a
/// memory restored on a new disk still has the chat told again.
pub fn memory_dir(config_dir: &Path, cwd: &Path) -> PathBuf {
    project(config_dir, cwd).join("memory")
}

/// Where Claude Code keeps a session's transcript, in its project's
/// directory (`project`).
pub fn transcript(config_dir: &Path, cwd: &Path, id: &str) -> PathBuf {
    project(config_dir, cwd).join(format!("{id}.jsonl"))
}

/// Claude Code's project directory for a working directory, where an
/// agent's transcripts are (its memory of its chats: `Runtime::memory`):
/// the working directory with every character but letters and digits a
/// `-` (Claude Code's sessions docs; ours are well under its 200).
pub fn project(config_dir: &Path, cwd: &Path) -> PathBuf {
    let project: String = cwd.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    assert!(project.len() <= 200, "a working directory Claude Code names whole: {project}");
    config_dir.join("projects").join(project)
}

/// Each chat's `/new` count, by `agent|chat` (none: 0), kept in
/// `<state_dir>/sessions.json`, written whole and renamed into place. A
/// rollback takes it back with the transcripts it names.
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
/// ends (its `Turn`, or the card asking to install Claude Code, drops it):
/// a session with none is idle, and may be stopped for another (`run`),
/// never one a turn is on its way to.
struct Lease(Arc<AtomicUsize>);

impl Lease {
    fn take(counter: &Arc<AtomicUsize>) -> Lease {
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
enum ToSession {
    Start(Box<TurnStart>, Lease),
    Stop(String),
    Answer { turn: String, prompt: String, option: Option<String>, words: Option<String> },
    Forget(String),
}

async fn run(cfg: ClaudeConfig, mut io: RuntimeIo) -> Result<(), RuntimeError> {
    let generations = Arc::new(Mutex::new(Generations::load(&cfg.state_dir)));
    let mut sessions: HashMap<(String, String), Session> = HashMap::new();
    let mut turns: HashMap<String, (String, String)> = HashMap::new();
    let mut sent = 0u64;
    let mut shutdown = io.shutdown.clone();
    // It can take a turn from its start: one it cannot run (no `claude`,
    // not signed in) ends saying why, never waits unclaimed.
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
                    // door's rooms are many, each a session): its transcript
                    // stays on disk, and its next turn resumes it. None
                    // idle: refused, saying so.
                    let idle = sessions.iter().filter(|(_, s)| s.leased.load(Ordering::SeqCst) == 0).min_by_key(|(_, s)| s.used).map(|(k, _)| k.clone());
                    let Some(old) = idle.and_then(|k| sessions.remove(&k)) else {
                        let turn = ts.turn.clone();
                        let _ = io.events.send(Event::End { turn, outcome: Outcome::Error("too many Claude conversations are open on this computer; try again in a few minutes".into()) }).await;
                        continue;
                    };
                    crate::ev!("claude.evicted", { "for": ts.turn });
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
            // Claude Code never waits on words mid-turn (it asks in a reply,
            // and the answer is the next turn), and its menu has no aside.
            Command::Tell { .. } | Command::Aside { .. } => continue,
        };
        sent += 1;
        let s = sessions.entry(key.clone()).or_insert_with(|| {
            let (tx, rx) = mpsc::channel(16);
            let task = tokio::spawn(session(cfg.clone(), key.clone(), generations.clone(), rx, io.events.clone(), io.held.clone(), io.unquiet.clone()));
            Session { tx, leased: Arc::new(AtomicUsize::new(0)), used: sent, task }
        });
        s.used = sent;
        // a turn's lease is taken as it is sent, before its session can
        // read it: no idle session has one on its way
        let msg = msg.unwrap_or_else(|ts| ToSession::Start(ts, Lease::take(&s.leased)));
        let _ = s.tx.send(msg).await;
    }
}

/// A session's `claude`, while it runs.
struct Proc {
    child: Child,
    stdin: ChildStdin,
    lines: mpsc::Receiver<String>,
    stderr: Arc<Mutex<String>>,
    /// It was started resuming its session (else naming it new).
    resumed: bool,
    /// Its `system` `init` came: it started.
    started: bool,
    /// What it was started with (`--model`, `--effort`: `flags`).
    flags: ClaudeSettings,
    /// Credential environment variables it was started with.
    env_vars: Vec<(String, String)>,
}

/// One question of an `AskUserQuestion` call, shown as a card.
struct Asked {
    request: String,
    tool_use_id: String,
    input: Value,
    /// Per question: its card, its text, its options' labels, its answer.
    cards: Vec<(String, String, Vec<String>, Option<String>)>,
}

/// A turn of the session's, while it runs.
struct Turn {
    id: String,
    /// Its agent, as the bridge handed it (its credentials).
    agent: Agent,
    /// Its message, kept until its process has started, so a start that
    /// failed for its session's flag is tried once the other way.
    message: Option<String>,
    retried: bool,
    part: u32,
    draft: String,
    /// When its draft was last said (`drafted`), and whether it grew since.
    drafted_at: Option<Instant>,
    draft_due: bool,
    /// Tool calls made and not answered: name, what it shows (`shown`),
    /// when, and the model response (its assistant message) that asked
    /// for it.
    calls: HashMap<String, (String, (String, Category), Instant, String)>,
    /// The response whose calls were said last, and the place its next
    /// takes: Claude Code says each of a message's blocks on a line of its
    /// own, its message's id on each.
    said: Option<(String, u32)>,
    asked: Vec<Asked>,
    stopping: bool,
    /// Its session's hold on it, let go as it ends.
    _lease: Lease,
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
async fn session(cfg: ClaudeConfig, key: (String, String), generations: Arc<Mutex<Generations>>, mut rx: mpsc::Receiver<ToSession>, events: mpsc::Sender<Event>, mut held: watch::Receiver<bool>, unquiet: Arc<AtomicUsize>) {
    let (agent, chat) = key;
    let gen_key = format!("{agent}|{chat}");
    let cwd = cfg.work_dir.join(&agent);
    let mut proc: Option<Proc> = None;
    let mut turn: Option<Turn> = None;
    let mut idle_since = Instant::now();
    let mut requests = 0u64;
    let mut idle = Idle { counted: false, unquiet };
    // a turn asking its person to install Claude Code (`INSTALL_CARD`)
    let mut asking: Option<(Box<TurnStart>, Lease)> = None;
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
                            crate::ev!("claude.overlap", { "turn": ts.turn, "running": t.id });
                            retire_turn(&mut proc, &mut requests, cfg.drain, &t.id).await;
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
                            crate::ev!("claude.install_late", { "turn": ts.turn, "option": late.option });
                            if late.option != INSTALL_YES {
                                let _ = events.send(Event::Reply { turn: ts.turn.clone(), part: 1, text: NOT_NOW.into() }).await;
                                let _ = events.send(Event::End { turn: ts.turn.clone(), outcome: Outcome::Idle }).await;
                                continue;
                            }
                            idle.set(true);
                            let installed = ensure_installed(&cfg, &ts.turn, &mut rx, &events).await;
                            // a sign-in waits on its person: no hold waits on it
                            idle.set(false);
                            if !installed {
                                continue;
                            }
                            // then what its card's turn was asked
                            let Some(request) = late.request else {
                                let _ = events.send(Event::Reply { turn: ts.turn.clone(), part: 1, text: INSTALLED_READY.into() }).await;
                                let _ = events.send(Event::End { turn: ts.turn.clone(), outcome: Outcome::Idle }).await;
                                continue;
                            };
                            let asked = TurnStart { text: request, note: None, late: None, ..(*ts).clone() };
                            if proc.is_none() && !ensure_signed_in(&cfg, &asked, &mut rx, &events).await {
                                continue;
                            }
                            let id = session_id(&agent, &chat, generations.lock().expect("generations").of(&gen_key));
                            begin(&cfg, &asked, &cwd, &id, &mut proc, &mut turn, &events, lease).await;
                            continue;
                        }
                        // not installed: its person may install it from here,
                        // the turn waiting on their answer (Paul, FIN-233)
                        if proc.is_none() && cfg.installer.is_some() && !cfg.bin.is_file() {
                            crate::ev!("claude.not_installed", { "turn": ts.turn, "bin": cfg.bin.display().to_string() });
                            let options = vec![
                                PromptOption { id: INSTALL_YES.into(), label: "Install".into(), style: Some("primary".into()), words: false, computer: false },
                                PromptOption { id: INSTALL_NO.into(), label: "Not now".into(), style: None, words: false, computer: false },
                            ];
                            let _ = events.send(Event::Prompt { turn: ts.turn.clone(), prompt: INSTALL_CARD.into(), text: INSTALL_ASK.into(), options, ttl_ms: None }).await;
                            asking = Some((ts, lease));
                            continue;
                        }
                        // signed out: its person signs in from the turn's card
                        if proc.is_none() && !ensure_signed_in(&cfg, &ts, &mut rx, &events).await {
                            continue;
                        }
                        let id = session_id(&agent, &chat, generations.lock().expect("generations").of(&gen_key));
                        begin(&cfg, &ts, &cwd, &id, &mut proc, &mut turn, &events, lease).await;
                    }
                    ToSession::Answer { turn: id, prompt, option, .. } if prompt == INSTALL_CARD && asking.as_ref().is_some_and(|(a, _)| a.turn == id) => {
                        let (ts, lease) = asking.take().expect("checked");
                        idle_since = Instant::now();
                        // not now, or the card expired: it says so, and ends
                        if option.as_deref() != Some(INSTALL_YES) {
                            let _ = events.send(Event::Reply { turn: ts.turn.clone(), part: 1, text: NOT_NOW.into() }).await;
                            let _ = events.send(Event::End { turn: ts.turn.clone(), outcome: Outcome::Idle }).await;
                            continue;
                        }
                        // an install writes under /data: a hold waits on it
                        // as on an idle process (FIN-348)
                        idle.set(true);
                        let installed = ensure_installed(&cfg, &ts.turn, &mut rx, &events).await;
                        // a sign-in waits on its person: no hold waits on it
                        idle.set(false);
                        if installed && ensure_signed_in(&cfg, &ts, &mut rx, &events).await {
                            let id = session_id(&agent, &chat, generations.lock().expect("generations").of(&gen_key));
                            begin(&cfg, &ts, &cwd, &id, &mut proc, &mut turn, &events, lease).await;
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
                        // interrupted, it ends stopped at its own `result`
                        turn.as_mut().expect("checked").stopping = true;
                        if let Some(p) = proc.as_mut() {
                            requests += 1;
                            let _ = write(&mut p.stdin, &interrupt(requests)).await;
                        }
                    }
                    ToSession::Forget(id) if turn.as_ref().is_some_and(|t| t.id == id) => {
                        // the bridge ended it: it says nothing more, and ends
                        // on its process before the next turn starts there
                        let t = turn.take().expect("checked");
                        retire_turn(&mut proc, &mut requests, cfg.drain, &t.id).await;
                        idle_since = Instant::now();
                    }
                    ToSession::Answer { turn: id, prompt, option, words } if turn.as_ref().is_some_and(|t| t.id == id) => {
                        let t = turn.as_mut().expect("checked");
                        if let Some(p) = proc.as_mut() {
                            answer(t, p, &prompt, option, words).await;
                        }
                    }
                    ToSession::Stop(_) | ToSession::Forget(_) | ToSession::Answer { .. } => {}
                }
            }
            line = next_line(&mut proc) => {
                match line {
                    Some(line) => {
                        let Ok(v) = serde_json::from_str::<Value>(&line) else {
                            crate::ev!("claude.unread", { "agent": agent, "line": records::cut(&line, 200) });
                            continue;
                        };
                        if let Some(p) = proc.as_mut() {
                            if v["type"] == "system" && v["subtype"] == "init" {
                                p.started = true;
                                if let Some(t) = turn.as_mut() {
                                    t.message = None;
                                }
                            }
                        }
                        let ended = match turn.as_mut() {
                            Some(t) => on_line(t, &v, proc.as_mut().expect("a line is a process's"), &events).await,
                            None => false,
                        };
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
                                let id = session_id(&agent, &chat, generations.lock().expect("generations").of(&gen_key));
                                crate::ev!("claude.restart", { "turn": t.id, "resumed": !resumed, "stderr": records::cut(&stderr, 300) });
                                if let Ok(mut q) = spawn(&cfg, &t.agent, &cwd, &id, !resumed) {
                                    let m = t.message.clone().expect("checked");
                                    let _ = write(&mut q.stdin, &user_message(&m)).await;
                                    proc = Some(q);
                                    continue;
                                }
                            }
                            let t = turn.take().expect("checked");
                            let why = if stderr.trim().is_empty() { "Claude Code stopped unexpectedly".to_string() } else { format!("Claude Code stopped: {}", records::cut(stderr.trim(), 300)) };
                            let _ = events.send(Event::End { turn: t.id, outcome: if t.stopping { Outcome::Stopped } else { Outcome::Error(why) } }).await;
                        }
                        idle_since = Instant::now();
                    }
                }
            }
            _ = async { let _ = held.wait_for(|h| *h).await; }, if turn.is_none() && proc.is_some() => {
                // held for a save: its process stops now, as at its idle
                // bound, so nothing of it (an update Claude Code makes on its
                // own, among others) writes under /data while it is copied; a
                // turn running at the hold runs on, its process stopped as it
                // ends. The session stays, for a turn handed as the hold came,
                // and its next turn resumes it.
                crate::ev!("claude.held", { "agent": agent, "chat": chat });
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
async fn command(ts: &TurnStart, gen_key: &str, generations: &Arc<Mutex<Generations>>, proc: &mut Option<Proc>, events: &mpsc::Sender<Event>) -> Outcome {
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

/// What a turn's message says to Claude: what it should know first (the
/// note), the message it quotes, who said it, and the files sent with it.
///
/// Claude reads who said what from the `[name]` that starts a line (it has
/// no field for the speaker, as Hermes has), so only the bridge starts
/// one: a name keeps to one label (`speaker`), a file's name and type keep
/// to their line (`one_line`), and the lines after the first of a message,
/// a quote or the note (the bridge's own words, but carrying names and
/// words of others) are indented (`indented`), as the recap's are
/// (note.rs). A one-line message under a plain name reads as it always did.
fn message(ts: &TurnStart) -> String {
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
fn speaker(name: &str) -> String {
    let name: String = one_line(name).chars().filter(|c| !matches!(c, '[' | ']')).collect();
    let name = name.trim();
    if name.is_empty() {
        "someone".to_string()
    } else {
        name.to_string()
    }
}

/// `text` on one line: each line break a space.
fn one_line(text: &str) -> String {
    text.chars().map(|c| if c == '\n' || crate::note::breaks_line(c) { ' ' } else { c }).collect()
}

/// `text` with every line after its first indented two spaces, each kind
/// of line break read as one, so no line of it starts as a label does.
fn indented(text: &str) -> String {
    let text: String = text.replace("\r\n", "\n").chars().map(|c| if crate::note::breaks_line(c) { '\n' } else { c }).collect();
    text.replace('\n', "\n  ")
}

fn user_message(text: &str) -> Value {
    json!({ "type": "user", "message": { "role": "user", "content": text }, "parent_tool_use_id": null })
}

/// The variables of the bridge's own environment `claude` never gets: any
/// that would change whom it signs in as, where it calls, or what it does
/// (the person's own plan, unmodified), and the bridge's.
fn withheld(name: &str) -> bool {
    name.starts_with("ANTHROPIC_") || name.starts_with("CLAUDE_CODE_") || name.starts_with("BRIDGE_") || matches!(name, "CLAUDECODE" | "CLAUDE_CONFIG_DIR" | "MCP_TOOL_TIMEOUT")
}

/// What a turn of an agent says when its computer has no Claude Code: what
/// its person does about it, in a terminal of the computer.
pub const NOT_INSTALLED: &str = "Claude Code isn't installed on this computer yet. Install it in a terminal on one of your agents' desktops, then sign in there with `claude auth login`";

/// Anthropic's own installer, as its setup page gives it (Paul, FIN-233:
/// the person installs it; this runs only when they press Install).
pub const INSTALLER: &str = "curl -fsSL https://claude.ai/install.sh | bash";

/// The card a turn asks with when Claude Code is not installed: its id on
/// the turn, its words, and its two options.
pub const INSTALL_CARD: &str = "install";
pub const INSTALL_ASK: &str = "Claude Code isn't installed on your computer yet. Install it? It's Anthropic's own installer, and takes about a minute.";
pub const INSTALL_YES: &str = "install";
pub const INSTALL_NO: &str = "not-now";

/// A late Install's reply when its card's turn was asked nothing in words
/// (a file alone, a routine): installed, it asks what to do.
pub const INSTALLED_READY: &str = "Claude Code is installed. What would you like me to do?";

/// The turn's reply when its person says not now (or lets the card expire).
pub const NOT_NOW: &str = "Okay, not now. Ask me anything when you'd like to install Claude Code.";

/// The sign-in's cards (FIN-353, Paul: "inside the card"): each try's id on
/// the turn (`sign-in-<n>`), and its one option, its code, answered on the
/// computer alone (`PromptOption::computer`: docs/bridge.md, "An answer for
/// the computer"), never in a record.
pub const SIGN_IN_CARD: &str = "sign-in";
pub const SIGN_IN_OPTION: &str = "code";
/// A sign-in takes at most this many codes before it gives up.
pub const SIGN_IN_TRIES_MAX: u32 = 3;
/// `claude auth login` says its URL, and answers a code, within this long.
pub const SIGN_IN_SAYS_MS: u64 = 30_000;
/// A sign-in's card left unanswered (it expired) ends its turn so.
pub const SIGN_IN_ENDED: &str = "The sign-in wasn't finished. Send a message when you're ready to sign in.";
/// A sign-in whose codes all failed ends its turn so.
pub const SIGN_IN_GAVE_UP: &str = "That code didn't work three times. Send a message to sign in again.";

/// What a sign-in's card says: Anthropic's sign-in (`url`, as its `claude
/// auth login` said it) to open in its person's own browser, and the code
/// to paste back; again, after a code that did not work.
pub fn sign_in_ask(url: &str, again: bool) -> String {
    let first = if again { "That code didn't work. Copy the whole code and try again." } else { "Claude Code needs you to sign in to your Claude account." };
    format!("{first} [Open the sign-in]({url}) in your own browser, then paste the code it shows you here.")
}

/// An install runs at most this long; past it, it is stopped and the turn
/// says so. Anthropic's takes about a minute.
pub const INSTALL_MS_MAX: u64 = 600_000;

/// How an install ended.
#[derive(Debug, PartialEq)]
pub enum Installed {
    /// Claude Code, its version as it says it.
    Done(String),
    /// Why not, in words.
    Failed(String),
    /// Its turn was stopped while it ran.
    Stopped,
    /// Its turn was let go of while it ran (the bridge ended it).
    LetGo,
}

/// `program` as its person runs it: as `run_as`, with their home and its
/// `.claude` (their sign-in), none of the bridge's or anyone's Claude Code
/// settings (`withheld`).
fn as_person(cfg: &ClaudeConfig, program: &Path) -> tokio::process::Command {
    let mut c = tokio::process::Command::new(program);
    for (name, _) in std::env::vars_os() {
        if name.to_str().is_none_or(withheld) {
            c.env_remove(&name);
        }
    }
    c.env("HOME", &cfg.home).env("CLAUDE_CONFIG_DIR", &cfg.config_dir);
    if let Some((uid, gid)) = cfg.run_as {
        c.uid(uid).gid(gid);
    }
    c
}

/// Whether Claude Code is signed in: `claude auth status`, as its person.
async fn signed_in(cfg: &ClaudeConfig) -> bool {
    let mut c = as_person(cfg, &cfg.bin);
    c.args(["auth", "status"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
    matches!(tokio::time::timeout(Duration::from_millis(SIGN_IN_SAYS_MS), c.status()).await, Ok(Ok(s)) if s.success())
}

/// How a sign-in ended, or was cut.
enum SignIn {
    Done,
    /// The turn ends so.
    Ended(Outcome),
    /// The turn was let go of: it says nothing more.
    LetGo,
}

/// `work`, unless its turn is cut first: a Stop ends it stopped, a let-go
/// (or the session's end) lets it go; one already waiting wins over `work`
/// done (`biased`). Only the turn's own messages come meanwhile (the bridge
/// runs one turn of a chat at a time, and tells a let-go first); any other
/// is dropped. `work` is dropped with it, and what it held (a login's
/// process group) with that.
async fn uncut<T>(turn: &str, rx: &mut mpsc::Receiver<ToSession>, work: impl std::future::Future<Output = T>) -> Result<T, SignIn> {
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

/// Before a session's `claude` starts: signed in already, or its person
/// signs in from the turn's card (`sign_in`). True once signed in; else
/// the turn ended saying why, or, let go of, saying nothing. A Stop or a
/// let-go while it looks is honoured: no session begins.
async fn ensure_signed_in(cfg: &ClaudeConfig, ts: &TurnStart, rx: &mut mpsc::Receiver<ToSession>, events: &mpsc::Sender<Event>) -> bool {
    let signed = match uncut(&ts.turn, rx, signed_in(cfg)).await {
        Ok(true) => return true,
        Ok(false) => {
            crate::ev!("claude.signed_out", { "turn": ts.turn });
            sign_in(cfg, &ts.turn, rx, events).await
        }
        Err(cut) => cut,
    };
    match signed {
        SignIn::Done => {
            let step = Step { tool: "sign-in".into(), args: "Signed in to Claude".into(), ok: true, excerpt: String::new(), category: Category::Shell, evidence: None };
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

/// What a sign-in's `claude auth login` said on one of its streams (its
/// first `SAID_MAX_BYTES`), and whether that stream ended.
#[derive(Default)]
struct Said {
    bytes: Vec<u8>,
    ended: bool,
}

const SAID_MAX_BYTES: usize = 64 * 1024;

/// A piece of what the login said (`(stream, bytes)`; none once that
/// stream ended), kept in `said`. False once both streams ended.
fn heard(said: &mut [Said; 2], piece: Option<(usize, Option<Vec<u8>>)>) -> bool {
    match piece {
        Some((i, Some(bytes))) => {
            let room = SAID_MAX_BYTES.saturating_sub(said[i].bytes.len());
            said[i].bytes.extend_from_slice(&bytes[..bytes.len().min(room)]);
            true
        }
        Some((i, None)) => {
            said[i].ended = true;
            true
        }
        None => false,
    }
}

/// The sign-in URL one stream said (`said`), once it said all of it: from
/// `https://` to the whitespace after it, or to the stream's end (`ended`).
/// A pipe's reads are not its lines (Alex on #920): a URL its bytes so far
/// end inside is not whole yet.
fn sign_in_url(said: &[u8], ended: bool) -> Option<String> {
    let text = String::from_utf8_lossy(said);
    let rest = &text[text.find("https://")?..];
    match rest.find(char::is_whitespace) {
        Some(end) => Some(rest[..end].to_string()),
        None => ended.then(|| rest.to_string()),
    }
}

/// What came of a code.
enum Came {
    SignedIn,
    Invalid,
    Failed(String),
}

/// Its person signs Claude Code in from the turn's card (Paul, FIN-353):
/// `claude auth login`, with no display (so it opens no browser here), says
/// Anthropic's sign-in URL, which the card links for its person's own
/// browser on any device; the code that page shows them goes back on the
/// card, to this computer alone (`SIGN_IN_OPTION`), and to the login's
/// input. Signed in once it exits and `claude auth status` says so; a code
/// it calls invalid is asked again, at most `SIGN_IN_TRIES_MAX` times. Its
/// verifier never leaves the login (PKCE); the code is never logged or
/// kept. A Stop, a let-go or the card's expiry, at any point (`uncut`),
/// ends it, its process group killed; a restart ends it too (its next
/// message signs in anew).
async fn sign_in(cfg: &ClaudeConfig, turn: &str, rx: &mut mpsc::Receiver<ToSession>, events: &mpsc::Sender<Event>) -> SignIn {
    let didnt = |why: String| SignIn::Ended(Outcome::Error(format!("Claude Code didn't sign in: {why}")));
    let mut c = as_person(cfg, &cfg.bin);
    c.args(["auth", "login"]).env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY").env_remove("BROWSER");
    c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0).kill_on_drop(true);
    let mut child = match c.spawn() {
        Ok(c) => c,
        Err(e) => return didnt(e.to_string()),
    };
    let mut group = Group(child.id());
    let mut stdin = child.stdin.take().expect("piped");
    // what it says on each stream, as it reads (its prompt ends no line)
    let (tx, mut said_rx) = mpsc::unbounded_channel::<(usize, Option<Vec<u8>>)>();
    let streams: [Option<Box<dyn tokio::io::AsyncRead + Send + Unpin>>; 2] = [child.stdout.take().map(|s| Box::new(s) as _), child.stderr.take().map(|s| Box::new(s) as _)];
    for (i, stream) in streams.into_iter().enumerate() {
        let Some(mut stream) = stream else { continue };
        let tx = tx.clone();
        tokio::spawn(async move {
            let mut buf = [0u8; 1024];
            // bounded by the process: ends with its output
            loop {
                match stream.read(&mut buf).await {
                    Ok(n) if n > 0 => {
                        if tx.send((i, Some(buf[..n].to_vec()))).is_err() {
                            return;
                        }
                    }
                    _ => {
                        let _ = tx.send((i, None));
                        return;
                    }
                }
            }
        });
    }
    drop(tx);
    let mut said = [Said::default(), Said::default()];
    // its URL, once it said all of it
    let url = uncut(turn, rx, async {
        let deadline = tokio::time::sleep(Duration::from_millis(SIGN_IN_SAYS_MS));
        tokio::pin!(deadline);
        // bounded by `SIGN_IN_SAYS_MS`: one piece of its output per pass
        loop {
            if let Some(url) = said.iter().find_map(|s| sign_in_url(&s.bytes, s.ended)) {
                return Some(url);
            }
            tokio::select! {
                piece = said_rx.recv() => if !heard(&mut said, piece) {
                    return None;
                },
                _ = &mut deadline => return None,
            }
        }
    })
    .await;
    let url = match url {
        Ok(Some(url)) => url,
        Ok(None) => return didnt("it said no sign-in to open".into()),
        Err(cut) => return cut,
    };
    crate::ev!("claude.sign_in", { "turn": turn });
    for attempt in 1..=SIGN_IN_TRIES_MAX {
        let prompt = format!("{SIGN_IN_CARD}-{attempt}");
        let options = vec![PromptOption { id: SIGN_IN_OPTION.into(), label: "Paste the code".into(), style: None, words: true, computer: true }];
        let _ = events.send(Event::Prompt { turn: turn.to_string(), prompt: prompt.clone(), text: sign_in_ask(&url, attempt > 1), options, ttl_ms: None }).await;
        // its person's code, from their computer (or a Stop, a let-go, the
        // card's expiry)
        let code = loop {
            match rx.recv().await {
                Some(ToSession::Answer { turn: t, prompt: p, option, words, .. }) if t == turn && p == prompt => match (option.as_deref(), words) {
                    (Some(SIGN_IN_OPTION), Some(code)) => break code,
                    _ => return SignIn::Ended(Outcome::Error(SIGN_IN_ENDED.into())),
                },
                Some(ToSession::Stop(t)) if t == turn => return SignIn::Ended(Outcome::Stopped),
                Some(ToSession::Forget(t)) if t == turn => return SignIn::LetGo,
                None => return SignIn::LetGo,
                Some(_) => {}
            }
        };
        for s in &mut said {
            s.bytes.clear();
        }
        let line = format!("{}\n", code.trim());
        if stdin.write_all(line.as_bytes()).await.is_err() || stdin.flush().await.is_err() {
            return didnt("it stopped before the code".into());
        }
        // what came of it: it exits (signed in once `claude auth status`
        // says so), or calls the code invalid
        let came = uncut(turn, rx, async {
            let deadline = tokio::time::sleep(Duration::from_millis(SIGN_IN_SAYS_MS));
            tokio::pin!(deadline);
            let mut saying = true;
            // bounded by `SIGN_IN_SAYS_MS`: one piece of its output per pass
            loop {
                tokio::select! {
                    status = child.wait() => {
                        group.0 = None;
                        if status.is_ok_and(|s| s.success()) && signed_in(cfg).await {
                            return Came::SignedIn;
                        }
                        let text = said.iter().map(|s| String::from_utf8_lossy(&s.bytes).into_owned()).collect::<Vec<_>>().join("\n");
                        return Came::Failed(records::cut(text.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("it ended"), 300));
                    }
                    piece = said_rx.recv(), if saying => {
                        saying = heard(&mut said, piece);
                        if said.iter().any(|s| String::from_utf8_lossy(&s.bytes).contains("Invalid code")) {
                            return Came::Invalid;
                        }
                    }
                    _ = &mut deadline => return Came::Failed("it didn't answer the code".into()),
                }
            }
        })
        .await;
        match came {
            Ok(Came::SignedIn) => {
                crate::ev!("claude.signed_in", { "turn": turn });
                return SignIn::Done;
            }
            Ok(Came::Invalid) => crate::ev!("claude.sign_in_invalid", { "turn": turn, "attempt": attempt }),
            Ok(Came::Failed(why)) => return didnt(why),
            Err(cut) => return cut,
        }
    }
    SignIn::Ended(Outcome::Error(SIGN_IN_GAVE_UP.into()))
}

/// Its person said Install (on its card, or late: `LateCard`): Anthropic's
/// installer, unless Claude Code is there by now (an answer delivered twice
/// installs once), the turn told it ran. True once it is installed; else
/// the turn (`turn`) ended saying why, or, let go of, saying nothing.
async fn ensure_installed(cfg: &ClaudeConfig, turn: &str, rx: &mut mpsc::Receiver<ToSession>, events: &mpsc::Sender<Event>) -> bool {
    if cfg.bin.is_file() {
        return true;
    }
    let Some(command) = cfg.installer.clone() else {
        let _ = events.send(Event::End { turn: turn.to_string(), outcome: Outcome::Error(NOT_INSTALLED.into()) }).await;
        return false;
    };
    let outcome = match install(cfg, &command, rx, turn).await {
        Installed::Done(version) => {
            let step = Step { tool: "installer".into(), args: format!("Anthropic's installer (Claude Code {version})"), ok: true, excerpt: String::new(), category: Category::Shell, evidence: None };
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

/// The installer's process group, killed whole unless it ended.
struct Group(Option<u32>);

impl Drop for Group {
    fn drop(&mut self) {
        if let Some(pid) = self.0.and_then(|p| i32::try_from(p).ok()) {
            // SAFETY: a signal to a process group this runtime started
            unsafe { libc::kill(-pid, libc::SIGKILL) };
        }
    }
}

/// Anthropic's installer (`command`, by `sh -c`), run as the agents' user
/// (`run_as`) with its person's home (`home`, its data in that home's
/// `.local/share`, as its desktop's), for at most `INSTALL_MS_MAX`; then
/// `claude --version`. A Stop or a let-go of its turn (`turn`) cuts it, its
/// whole process group killed.
async fn install(cfg: &ClaudeConfig, command: &str, rx: &mut mpsc::Receiver<ToSession>, turn: &str) -> Installed {
    let failed = |why: String| Installed::Failed(format!("Claude Code didn't install: {why}"));
    if let Err(e) = std::fs::create_dir_all(&cfg.home) {
        return failed(format!("{}: {e}", cfg.home.display()));
    }
    let mut c = tokio::process::Command::new("sh");
    c.arg("-c").arg(command).current_dir(&cfg.home);
    for (name, _) in std::env::vars_os() {
        if name.to_str().is_none_or(withheld) {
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
    crate::ev!("claude.install", { "turn": turn });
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
            let said = String::from_utf8_lossy(&o.stdout);
            let version = said.split_whitespace().next().unwrap_or("").chars().take(32).collect::<String>();
            crate::ev!("claude.installed", { "turn": turn, "version": version });
            Installed::Done(version)
        }
        _ => failed("the installer finished, but Claude Code isn't where this computer looks for it".into()),
    }
}

/// The agent's `AGENTS.md`: who it is, and the `fragment` CLI that acts as
/// it (Paul, FIN-233: one in the Claude agent's folder). The CLI's own
/// guide is the one source of what it does (`fragment skill`).
pub fn agents_md(agent: &Agent) -> String {
    format!(
        "# This computer\n\n\
         You are {name}, an agent fragment (`{fragment}`) on its owner's computer, working for `{owner}`. Each chat you are in is a fragment; what you write in your turn is your reply there.\n\n\
         The `fragment` CLI acts as you here: the computer signs each request as you, so it needs no login or keys, and it acts for your owner where they may. Run `fragment skill` for its guide: making, deploying and sharing apps, reading and writing fragments, routines, and search.\n\n\
         Who you are and your job, which your owner edits too: @SOUL.md\n\n\
         Your computer writes this file again when it changes. Keep your own notes in `CLAUDE.md` or your memory. Your agent fragment keeps them and `SOUL.md`, so they outlast this computer.\n",
        name = agent.name,
        fragment = agent.fragment,
        owner = agent.owner,
    )
}

/// What `CLAUDE.md` holds when the agent has none: `AGENTS.md`, read by any
/// Claude Code (one alone reads `AGENTS.md` only without a `CLAUDE.md`, and
/// only from v2.1.277). An agent's own `CLAUDE.md` is never written over.
pub const CLAUDE_MD: &str = "@AGENTS.md\n";

/// The credential environment variables a Claude process is started with
/// (first occurrence per variable name wins, matching Hermes' `credential_vars`).
fn credential_env_vars(agent: &Agent) -> Vec<(String, String)> {
    let mut vars: Vec<(String, String)> = Vec::new();
    for cred in &agent.credentials {
        for e in cred.env.iter().filter(|e| !withheld(e)) {
            if !vars.iter().any(|(n, _)| n == e) {
                vars.push((e.clone(), cred.placeholder.clone()));
            }
        }
    }
    vars
}

/// Where a Claude Code agent's multi-account connections catalog is stored,
/// under `config_dir` (outside the agent's working repository so `git add`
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
fn write_connections_file(config_dir: &Path, agent: &Agent, run_as: Option<(u32, u32)>) -> std::io::Result<PathBuf> {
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
fn remove_connections_file(config_dir: &Path, fragment: &str) -> std::io::Result<()> {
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

/// The agent's working directory, made ready for its `claude`: its own
/// (`run_as`'s), with its `AGENTS.md` as it is now and a `CLAUDE.md` that
/// reads it if it has none.
pub fn prepare(cwd: &Path, agent: &Agent, run_as: Option<(u32, u32)>) -> std::io::Result<()> {
    std::fs::create_dir_all(cwd)?;
    let own = |p: &Path| run_as.map_or(Ok(()), |(uid, gid)| std::os::unix::fs::chown(p, Some(uid), Some(gid)));
    own(cwd)?;
    let agents = cwd.join("AGENTS.md");
    let text = agents_md(agent);
    if std::fs::read_to_string(&agents).ok().as_deref() != Some(text.as_str()) {
        std::fs::write(&agents, &text)?;
        own(&agents)?;
    }
    let claude = cwd.join("CLAUDE.md");
    if !claude.exists() {
        std::fs::write(&claude, CLAUDE_MD)?;
        own(&claude)?;
    }
    Ok(())
}

/// A turn's message to its session's `claude` (session `id`), started for
/// it, resuming the session if its transcript is on disk, when none runs;
/// one that will not start ends saying why.
#[allow(clippy::too_many_arguments)]
async fn begin(cfg: &ClaudeConfig, ts: &TurnStart, cwd: &Path, id: &str, proc: &mut Option<Proc>, turn: &mut Option<Turn>, events: &mpsc::Sender<Event>, lease: Lease) {
    let message = message(ts);
    if let Err(e) = write_connections_file(&cfg.config_dir, &ts.agent, cfg.run_as) {
        crate::ev!("claude.connections_failed", { "agent": ts.agent.fragment, "turn": ts.turn, "error": e.to_string() });
        let _ = remove_connections_file(&cfg.config_dir, &ts.agent.fragment);
        if let Some(p) = proc.take() {
            stop(p).await;
        }
        let _ = events.send(Event::End { turn: ts.turn.clone(), outcome: Outcome::Error(format!("could not refresh connections catalog: {e}")) }).await;
        return;
    }
    // its agent asks another model or effort now (`agent.json`'s `claude`),
    // or its credential env vars changed (e.g. default account switched):
    // the process it idles in stops between turns, and this turn resumes
    // the session on the new ones
    let flags = flags(cfg, &ts.agent);
    let env_vars = credential_env_vars(&ts.agent);
    if let Some(p) = proc.take_if(|p| p.flags != flags || p.env_vars != env_vars) {
        crate::ev!("claude.flags_changed", { "turn": ts.turn, "from": p.flags, "to": flags });
        stop(p).await;
    }
    if proc.is_none() {
        let resume = transcript(&cfg.config_dir, cwd, id).is_file();
        match spawn(cfg, &ts.agent, cwd, id, resume) {
            Ok(p) => *proc = Some(p),
            Err(why) => {
                let _ = events.send(Event::End { turn: ts.turn.clone(), outcome: Outcome::Error(why) }).await;
                return;
            }
        }
    }
    let p = proc.as_mut().expect("started");
    let started = p.started;
    match write(&mut p.stdin, &user_message(&message)).await {
        Ok(()) => {
            let _ = events.send(Event::Taken { turn: ts.turn.clone() }).await;
        }
        Err(e) => crate::ev!("claude.write", { "turn": ts.turn, "error": e.to_string() }),
    }
    *turn = Some(Turn { id: ts.turn.clone(), agent: ts.agent.clone(), message: (!started).then_some(message), retried: false, part: 1, draft: String::new(), drafted_at: None, draft_due: false, calls: HashMap::new(), said: None, asked: Vec::new(), stopping: false, _lease: lease });
}

/// What an agent's sessions start with: its own model (`agent.json`'s
/// `claude.model`), else the runtime's (`BRIDGE_CLAUDE_MODEL`), else
/// none (the account's default); its own effort, else none (Claude Code's).
fn flags(cfg: &ClaudeConfig, agent: &Agent) -> ClaudeSettings {
    ClaudeSettings { model: agent.claude.model.clone().or_else(|| cfg.model.clone()), effort: agent.claude.effort.clone() }
}

/// Starts the session's `claude`: resuming it, or naming it new.
fn spawn(cfg: &ClaudeConfig, agent: &Agent, cwd: &Path, id: &str, resume: bool) -> Result<Proc, String> {
    prepare(cwd, agent, cfg.run_as).map_err(|e| format!("{}: {e}", cwd.display()))?;
    let conn_path = write_connections_file(&cfg.config_dir, agent, cfg.run_as).map_err(|e| {
        let _ = remove_connections_file(&cfg.config_dir, &agent.fragment);
        format!("{}: {e}", cfg.config_dir.display())
    })?;
    let mut c = as_person(cfg, &cfg.bin);
    c.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--include-partial-messages"]);
    c.args(["--permission-mode", "bypassPermissions", "--allow-dangerously-skip-permissions", "--permission-prompt-tool", "stdio"]);
    // A session setting, so the person's settings on disk stay theirs.
    // Only built-in file edits run it. The hook reads the event on stdin.
    c.arg("--settings").arg(json!({"hooks": {"PostToolUse": [{
        "matcher": "^(Write|Edit|MultiEdit|NotebookEdit)$",
        "hooks": [{"type": "command", "command": "/opt/hermes/.venv/bin/python -I -S /opt/hermes/plugins/fragment-checkout/__init__.py"}]
    }]}}).to_string());
    let flags = flags(cfg, agent);
    if let Some(m) = &flags.model {
        c.args(["--model", m]);
    }
    if let Some(e) = &flags.effort {
        c.args(["--effort", e]);
    }
    c.arg(if resume { "--resume" } else { "--session-id" }).arg(id);
    c.current_dir(cwd);
    // its terminal's `fragment` acts as the agent, for its owner, as a
    // Hermes agent's does (its profile's environment)
    c.env("FRAGMENT_AS_AGENT", &agent.fragment)
        .env("FRAGMENT_FOR", &agent.owner)
        .env("FRAGMENT_CONNECTIONS_FILE", &conn_path);
    // the agent's connections, as every runtime's tools get them: a
    // placeholder its computer's egress swaps (never a model's key)
    let env_vars = credential_env_vars(agent);
    for (e, placeholder) in &env_vars {
        c.env(e, placeholder);
    }
    c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let mut child = c.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => NOT_INSTALLED.to_string(),
        _ => format!("Claude Code did not start: {e}"),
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
    crate::ev!("claude.start", { "agent": agent.fragment, "session": id, "resume": resume });
    Ok(Proc { child, stdin, lines, stderr, resumed: resume, started: false, flags, env_vars })
}

async fn write(stdin: &mut ChildStdin, v: &Value) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(v).expect("a JSON value");
    line.push(b'\n');
    stdin.write_all(&line).await?;
    stdin.flush().await
}

/// The next line of the running process's output; none once it ended. With
/// no process, never.
async fn next_line(proc: &mut Option<Proc>) -> Option<String> {
    match proc.as_mut() {
        Some(p) => p.lines.recv().await,
        None => std::future::pending().await,
    }
}

/// Claude Code's interrupt, the `n`th this session asked for.
fn interrupt(n: u64) -> Value {
    json!({ "type": "control_request", "request_id": format!("stop-{n}"), "request": { "subtype": "interrupt" } })
}

/// A turn the bridge let go of (`Forget`: it went quiet past its bound, or
/// its agent left), or one a Start found still running, ends on its
/// process before any other turn starts there: interrupted, its remaining
/// output read and dropped until its `result`. One that gives no `result`
/// within `drain` (an interrupt unanswered, a process hung) has its process
/// replaced, stopped and killed past a grace, and the next turn resumes the
/// session in a new one. So one turn's words and end are never another's
/// (Alex's review of #812). Holds the session's other commands meanwhile,
/// as the next turn's start must wait.
async fn retire_turn(proc: &mut Option<Proc>, requests: &mut u64, drain: Duration, turn: &str) {
    let Some(p) = proc.as_mut() else { return };
    *requests += 1;
    let _ = write(&mut p.stdin, &interrupt(*requests)).await;
    let lines = &mut p.lines;
    let ended = tokio::time::timeout(drain, async {
        // bounded by the drain's timeout, or the process's output ending
        while let Some(line) = lines.recv().await {
            if serde_json::from_str::<Value>(&line).is_ok_and(|v| v["type"] == "result") {
                return true;
            }
        }
        false
    })
    .await
    .unwrap_or(false);
    crate::ev!("claude.retired", { "turn": turn, "ended": ended });
    if !ended {
        if let Some(p) = proc.take() {
            stop(p).await;
        }
    }
}

/// A session's process stops: its input closes (it finishes and exits),
/// and past a grace it is killed.
async fn stop(mut p: Proc) {
    drop(p.stdin);
    if tokio::time::timeout(Duration::from_millis(EXIT_GRACE_MS), p.child.wait()).await.is_err() {
        let _ = p.child.start_kill();
        let _ = p.child.wait().await;
    }
}

/// One line of `claude`'s output, for its running turn: what it means to
/// the bridge, sent; true once the turn ended.
async fn on_line(t: &mut Turn, v: &Value, p: &mut Proc, events: &mpsc::Sender<Event>) -> bool {
    // a subagent's own stream is its tool call's, never the turn's words
    let top = v["parent_tool_use_id"].is_null();
    match v["type"].as_str().unwrap_or("") {
        "stream_event" if top => {
            if let Some(text) = drafted(t, &v["event"], Instant::now()) {
                let _ = events.send(Event::Draft { turn: t.id.clone(), text }).await;
            }
        }
        "assistant" if top => {
            for b in v["message"]["content"].as_array().into_iter().flatten() {
                match b["type"].as_str().unwrap_or("") {
                    "text" => {
                        let text = b["text"].as_str().unwrap_or("").to_string();
                        t.draft.clear();
                        t.draft_due = false;
                        if !text.trim().is_empty() {
                            let _ = events.send(Event::Reply { turn: t.id.clone(), part: t.part, text }).await;
                            t.part += 1;
                        }
                    }
                    "tool_use" => {
                        let id = b["id"].as_str().unwrap_or("").to_string();
                        if t.calls.contains_key(&id) {
                            continue; // said again: one call
                        }
                        let name = b["name"].as_str().unwrap_or("").to_string();
                        let response = v["message"]["id"].as_str().unwrap_or("").to_string();
                        let position = place(&mut t.said, &response);
                        // its intent (`turn.call`), as Claude Code says it,
                        // before its result: the line comes before the tool
                        // runs, though the tool may start before the bridge
                        // reads it (docs/bridge.md). A question is its card.
                        // what it shows is kept, not its input (a Write's is the whole file)
                        let (args, category) = shown(&name, &b["input"]);
                        if name != "AskUserQuestion" && records::valid_post_id(&response) && records::valid_post_id(&id) {
                            let call = Call { response: response.clone(), position, tool_call_id: id.clone(), tool: name.clone(), args: args.clone(), category };
                            let _ = events.send(Event::Called { turn: t.id.clone(), call }).await;
                        }
                        t.calls.insert(id, (name, (args, category), Instant::now(), response));
                    }
                    _ => {}
                }
            }
        }
        "user" if top => {
            for b in v["message"]["content"].as_array().into_iter().flatten().filter(|b| b["type"] == "tool_result") {
                let id = b["tool_use_id"].as_str().unwrap_or("").to_string();
                let Some((name, (args, category), at, response)) = t.calls.remove(&id) else { continue };
                if name == "AskUserQuestion" {
                    continue;
                }
                let failed = b["is_error"] == true;
                let status = if failed && t.stopping { ToolStatus::Cancelled } else if failed { ToolStatus::Failed } else { ToolStatus::Completed };
                let step = Step { tool: name, args, ok: !failed, excerpt: String::new(), category, evidence: Some(ToolEvidence { tool_call_id: id, status, duration_ms: u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX), response: records::valid_post_id(&response).then_some(response) }) };
                let _ = events.send(Event::Step { turn: t.id.clone(), step }).await;
            }
        }
        "control_request" => {
            let r = &v["request"];
            let request = v["request_id"].as_str().unwrap_or("").to_string();
            if r["subtype"] == "can_use_tool" && r["tool_name"] == "AskUserQuestion" {
                ask(t, &request, r, events).await;
            } else if r["subtype"] == "can_use_tool" {
                // nothing else asks a person here (no technical approvals)
                let _ = write(&mut p.stdin, &json!({ "type": "control_response", "response": { "subtype": "success", "request_id": request, "response": { "behavior": "deny", "message": "Not available here.", "toolUseID": r["tool_use_id"] } } })).await;
            } else {
                let _ = write(&mut p.stdin, &json!({ "type": "control_response", "response": { "subtype": "error", "request_id": request, "error": "not supported" } })).await;
            }
        }
        "result" => {
            let outcome = if t.stopping {
                Outcome::Stopped
            } else if v["subtype"] == "success" && v["is_error"] != true {
                Outcome::Idle
            } else {
                Outcome::Error(error_of(v))
            };
            let _ = events.send(Event::End { turn: t.id.clone(), outcome }).await;
            return true;
        }
        _ => {}
    }
    false
}

/// A streamed event of the model's answer: a text block's start clears the
/// draft, and each piece of its text grows it. The draft so far, to show,
/// at most once a `DRAFT_INTERVAL_MS` (the driver's pace of drafts): the
/// words between are said when it is out (`draft_due`), not copied each.
fn drafted(t: &mut Turn, e: &Value, now: Instant) -> Option<String> {
    if e["type"] == "content_block_start" && e["content_block"]["type"] == "text" {
        t.draft.clear();
        t.draft_due = false;
    }
    if e["type"] == "content_block_delta" && e["delta"]["type"] == "text_delta" {
        t.draft.push_str(e["delta"]["text"].as_str().unwrap_or(""));
        t.draft_due = true;
        return due_draft(t, now);
    }
    None
}

/// When a draft that grew since it was said is to be said again: its
/// interval out.
fn draft_due(t: &Turn) -> Option<Instant> {
    let at = t.drafted_at.filter(|_| t.draft_due)?;
    Some(at + Duration::from_millis(limits::DRAFT_INTERVAL_MS))
}

/// The draft so far, when it grew and its interval is out (a turn's first
/// at once).
fn due_draft(t: &mut Turn, now: Instant) -> Option<String> {
    if !t.draft_due || draft_due(t).is_some_and(|due| now < due) {
        return None;
    }
    t.draft_due = false;
    t.drafted_at = Some(now);
    Some(records::cut_bytes(&t.draft, limits::DRAFT_TEXT_MAX_BYTES))
}

/// What a failed turn's `result` says, in a person's words where it has
/// some (a plan's limit, a sign-in needed), else its kind.
fn error_of(v: &Value) -> String {
    let said = v["result"].as_str().map(str::trim).filter(|s| !s.is_empty());
    match said {
        Some(s) => records::cut(s, 300),
        None => format!("Claude Code ended the turn: {}", v["subtype"].as_str().unwrap_or("an error")),
    }
}

/// A call's place in its response: one after the last call said, when that
/// was the same response's, else the first.
fn place(said: &mut Option<(String, u32)>, response: &str) -> u32 {
    match said {
        Some((r, next)) if r == response => std::mem::replace(next, *next + 1),
        said => {
            *said = Some((response.to_string(), 1));
            0
        }
    }
}

/// A tool call as a step shows it: what it was called with, and what kind
/// of step it is.
fn shown(name: &str, input: &Value) -> (String, Category) {
    let s = |k: &str| input[k].as_str().unwrap_or("").to_string();
    match name {
        "Bash" => (s("command"), Category::Shell),
        "Read" | "NotebookRead" => (s("file_path"), Category::Read),
        "Glob" | "Grep" => (s("pattern"), Category::Read),
        "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => (s("file_path"), Category::Write),
        "WebSearch" => (s("query"), Category::Web),
        "WebFetch" => (s("url"), Category::Web),
        "Task" | "Agent" => (s("description"), Category::Delegate),
        _ => (records::cut(&input.to_string(), 140), Category::Other),
    }
}

/// `AskUserQuestion` asks: each of its questions a card (by its call's id
/// and its place, so a deferred call asked again is the same card), its
/// options, and "Other" in words.
async fn ask(t: &mut Turn, request: &str, r: &Value, events: &mpsc::Sender<Event>) {
    let tool_use_id = r["tool_use_id"].as_str().unwrap_or("").to_string();
    let input = r["input"].clone();
    let mut cards = Vec::new();
    for (i, q) in input["questions"].as_array().into_iter().flatten().enumerate() {
        let card = format!("{}-q{i}", records::cut(&tool_use_id, 56));
        let text = q["question"].as_str().unwrap_or("").to_string();
        let labels: Vec<String> = q["options"].as_array().into_iter().flatten().filter_map(|o| o["label"].as_str().map(str::to_string)).collect();
        let mut options: Vec<PromptOption> = labels.iter().enumerate().map(|(j, l)| PromptOption { id: format!("o{j}"), label: l.clone(), style: None, words: false, computer: false }).collect();
        options.push(PromptOption { id: "other".into(), label: "Other".into(), style: None, words: true, computer: false });
        let _ = events.send(Event::Prompt { turn: t.id.clone(), prompt: card.clone(), text: text.clone(), options, ttl_ms: None }).await;
        cards.push((card, text, labels, None));
    }
    t.asked.push(Asked { request: request.to_string(), tool_use_id, input, cards });
}

/// A card's answer (none: it expired): once every question of its call is
/// answered, the call goes on with them; one unanswered refuses it, saying
/// no one answered.
async fn answer(t: &mut Turn, p: &mut Proc, prompt: &str, option: Option<String>, words: Option<String>) {
    let Some(i) = t.asked.iter().position(|a| a.cards.iter().any(|c| c.0 == prompt)) else { return };
    let a = &mut t.asked[i];
    let card = a.cards.iter_mut().find(|c| c.0 == prompt).expect("found");
    let said = match option.as_deref() {
        None => None,
        Some("other") => Some(words.unwrap_or_default()),
        Some(o) => o.strip_prefix('o').and_then(|n| n.parse::<usize>().ok()).and_then(|n| card.2.get(n).cloned()).or(words),
    };
    let Some(said) = said else {
        let a = t.asked.remove(i);
        let _ = write(&mut p.stdin, &json!({ "type": "control_response", "response": { "subtype": "success", "request_id": a.request, "response": { "behavior": "deny", "message": "No one answered in time.", "toolUseID": a.tool_use_id } } })).await;
        return;
    };
    card.3 = Some(said);
    if a.cards.iter().all(|c| c.3.is_some()) {
        let a = t.asked.remove(i);
        let answers: serde_json::Map<String, Value> = a.cards.iter().map(|c| (c.1.clone(), Value::String(c.3.clone().expect("all answered")))).collect();
        let mut input = a.input.clone();
        input["answers"] = Value::Object(answers);
        let _ = write(&mut p.stdin, &json!({ "type": "control_response", "response": { "subtype": "success", "request_id": a.request, "response": { "behavior": "allow", "updatedInput": input, "toolUseID": a.tool_use_id } } })).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal (Alex on #920): the sign-in URL is taken only once it was said
    /// whole. The real login's words (a prompt with no newline after them),
    /// split into two reads at every byte (inside the scheme, the path, the
    /// query, the newline after it): the first read alone yields nothing
    /// that is not the whole URL, and both yield it. Invalid: a stream that
    /// ended inside it yields what it said; one that said none, nothing.
    #[test]
    fn a_sign_in_url_is_taken_only_once_said_whole() {
        let url = "https://claude.com/cai/oauth/authorize?code=true&client_id=9d1c250a&response_type=code&redirect_uri=https%3A%2F%2Fplatform.claude.com%2Foauth%2Fcode%2Fcallback&state=4hsN";
        let said = format!("Opening browser to sign in\u{2026}\nIf the browser didn't open, visit: {url}\nPaste code here if prompted > ");
        let bytes = said.as_bytes();
        for at in 0..=bytes.len() {
            let mut kept = [Said::default(), Said::default()];
            heard(&mut kept, Some((0, Some(bytes[..at].to_vec()))));
            let first = sign_in_url(&kept[0].bytes, kept[0].ended);
            assert!(first.is_none() || first.as_deref() == Some(url), "split at {at}: {first:?}");
            heard(&mut kept, Some((0, Some(bytes[at..].to_vec()))));
            assert_eq!(sign_in_url(&kept[0].bytes, kept[0].ended).as_deref(), Some(url), "split at {at}");
        }
        // a stream that ended: what it said is all it will
        let cut = &url[..40];
        assert_eq!(sign_in_url(cut.as_bytes(), false), None);
        assert_eq!(sign_in_url(cut.as_bytes(), true).as_deref(), Some(cut));
        assert_eq!(sign_in_url(b"no sign-in here\n", true), None);
        // each stream's bytes are its own, at most `SAID_MAX_BYTES`
        let mut kept = [Said::default(), Said::default()];
        assert!(heard(&mut kept, Some((1, Some(vec![b'x'; SAID_MAX_BYTES + 10])))));
        assert!(heard(&mut kept, Some((1, None))));
        assert_eq!((kept[0].bytes.len(), kept[1].bytes.len(), kept[1].ended), (0, SAID_MAX_BYTES, true));
        assert!(!heard(&mut kept, None), "both streams ended");
    }

    /// Goal (FIN-258): the agent's folder is ready for its `claude`: an
    /// `AGENTS.md` naming it and the `fragment` CLI, and a `CLAUDE.md` that
    /// reads it. Replay: the same agent again writes nothing. Valid: a
    /// renamed agent's `AGENTS.md` is written again. Invalid: an agent's own
    /// `CLAUDE.md` is never written over.
    #[test]
    fn an_agents_folder_names_it_and_the_cli() {
        let dir = std::env::temp_dir().join(format!("claude-prepare-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut a = Agent { fragment: "rowan--k3x9".into(), identity: "npub1rowan".into(), name: "Rowan".into(), owner: "npub1paul".into(), credentials: vec![], key: None, runtime: Some("claude".into()), claude: Default::default() };
        let cwd = dir.join("work").join(&a.fragment);
        prepare(&cwd, &a, None).expect("prepared");
        let agents = std::fs::read_to_string(cwd.join("AGENTS.md")).expect("its AGENTS.md");
        for said in ["You are Rowan", "`rowan--k3x9`", "`npub1paul`", "The `fragment` CLI acts as you", "`fragment skill`"] {
            assert!(agents.contains(said), "{said}: {agents}");
        }
        assert_eq!(std::fs::read_to_string(cwd.join("CLAUDE.md")).expect("its CLAUDE.md"), "@AGENTS.md\n");
        // its time set far back: a write would move it
        let long_ago = std::time::UNIX_EPOCH + Duration::from_secs(1);
        std::fs::File::options().write(true).open(cwd.join("AGENTS.md")).and_then(|f| f.set_modified(long_ago)).expect("its time set");
        prepare(&cwd, &a, None).expect("again");
        assert_eq!(std::fs::metadata(cwd.join("AGENTS.md")).and_then(|m| m.modified()).expect("a time"), long_ago, "replay writes nothing");
        a.name = "Rowan the Builder".into();
        std::fs::write(cwd.join("CLAUDE.md"), "My own notes.\n").expect("its own");
        prepare(&cwd, &a, None).expect("renamed");
        assert!(std::fs::read_to_string(cwd.join("AGENTS.md")).expect("again").contains("You are Rowan the Builder"));
        assert_eq!(std::fs::read_to_string(cwd.join("CLAUDE.md")).expect("its own"), "My own notes.\n", "never written over");
        assert!(NOT_INSTALLED.contains("claude auth login") && NOT_INSTALLED.contains("Install it"), "says what to do");
        assert!(!cwd.join(".fragment-connections.json").exists(), "cwd stays free of connection catalogs");
        let cfg_dir = dir.join("claude");
        let conn = write_connections_file(&cfg_dir, &a, None).expect("connections file");
        assert_eq!(conn, connections_file(&cfg_dir, &a.fragment));
        assert!(conn.is_file());
        // A symlink planted at the connections directory must be refused without writing through it.
        let decoy = dir.join("decoy");
        std::fs::create_dir_all(&decoy).expect("decoy dir");
        let bad_cfg = dir.join("claude-symlink");
        std::fs::create_dir_all(&bad_cfg).expect("bad cfg");
        std::os::unix::fs::symlink(&decoy, bad_cfg.join(crate::runtime::CLAUDE_CONNECTIONS_DIR)).expect("symlink");
        assert!(write_connections_file(&bad_cfg, &a, None).is_err(), "symlinked catalog dir is refused");
        assert!(!decoy.join(format!("{}.json", a.fragment)).exists(), "symlink target untouched");
        // remove_connections_file removes a real catalog file, ignores NotFound,
        // and never follows a symlinked catalog directory.
        std::fs::write(decoy.join(format!("{}.json", a.fragment)), "keep").expect("decoy file");
        assert!(remove_connections_file(&bad_cfg, &a.fragment).is_err(), "symlinked dir refused on remove");
        assert!(decoy.join(format!("{}.json", a.fragment)).is_file(), "decoy file untouched");
        remove_connections_file(&cfg_dir, &a.fragment).expect("removed real catalog");
        assert!(!conn.exists(), "catalog file removed");
        remove_connections_file(&cfg_dir, &a.fragment).expect("removing missing catalog is Ok");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Goal: a session's id is a UUID of its agent, chat and `/new` count:
    /// the same in every life, another for another chat or count.
    #[test]
    fn a_sessions_id_is_its_chats() {
        let a = session_id("juniper--k3x9", "talk--k3x9", 0);
        assert_eq!(a, session_id("juniper--k3x9", "talk--k3x9", 0));
        assert_ne!(a, session_id("juniper--k3x9", "talk--k3x9", 1));
        assert_ne!(a, session_id("juniper--k3x9", "other--k3x9", 0));
        assert_ne!(a, session_id("rowan--k3x9", "talk--k3x9", 0));
        let parts: Vec<&str> = a.split('-').collect();
        assert_eq!(parts.iter().map(|p| p.len()).collect::<Vec<_>>(), vec![8, 4, 4, 4, 12]);
        assert!(parts[2].starts_with('4'), "version 4's layout: {a}");
    }

    /// Goal: a transcript is where Claude Code keeps it: its project named
    /// for the working directory, letters and digits kept.
    #[test]
    fn a_transcript_is_where_claude_code_keeps_it() {
        let p = transcript(Path::new("/data/claude"), Path::new("/data/work/juniper--k3x9"), "abc");
        assert_eq!(p, PathBuf::from("/data/claude/projects/-data-work-juniper--k3x9/abc.jsonl"));
        // its auto memory beside its transcripts, in its project directory
        assert_eq!(memory_dir(&config_dir(Path::new("/data/hermes")), Path::new("/data/work/juniper--k3x9")), PathBuf::from("/data/hermes/.claude/projects/-data-work-juniper--k3x9/memory"));
    }

    /// Goal: nothing that would change whom `claude` signs in as, where it
    /// calls, or what it does reaches it; the bridge's own settings neither.
    #[test]
    fn what_claude_never_gets() {
        for n in ["ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL", "CLAUDE_CODE_OAUTH_TOKEN", "CLAUDE_CODE_SIMPLE", "CLAUDECODE", "BRIDGE_RELAY_SECRET_FILE", "CLAUDE_CONFIG_DIR", "MCP_TOOL_TIMEOUT"] {
            assert!(withheld(n), "{n}");
        }
        for n in ["PATH", "HOME", "GOOGLE_OAUTH_ACCESS_TOKEN", "FRAGMENT_API"] {
            assert!(!withheld(n), "{n}");
        }
    }

    /// Goal: the model's words stream as the draft: each text block starts
    /// one, each piece of its text grows it, and nothing else touches it;
    /// it is said at once, then at most once an interval, the words between
    /// said when it is out.
    #[test]
    fn its_words_stream_as_the_draft() {
        let agent = Agent { fragment: "juniper--k3x9".into(), identity: "npub1j".into(), name: "juniper".into(), owner: "npub1paul".into(), credentials: vec![], key: None, runtime: Some("claude".into()), claude: Default::default() };
        let mut t = Turn { id: "t".into(), agent, message: None, retried: false, part: 1, draft: "stale".into(), drafted_at: None, draft_due: false, calls: HashMap::new(), said: None, asked: Vec::new(), stopping: false, _lease: Lease::take(&Arc::new(AtomicUsize::new(0))) };
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let text = |s: &str| json!({ "type": "content_block_delta", "delta": { "type": "text_delta", "text": s } });
        assert_eq!(drafted(&mut t, &json!({ "type": "content_block_start", "content_block": { "type": "text" } }), at(0)), None);
        assert_eq!(drafted(&mut t, &text("hel"), at(0)).as_deref(), Some("hel"), "at once");
        assert_eq!(drafted(&mut t, &json!({ "type": "content_block_delta", "delta": { "type": "thinking_delta", "thinking": "hm" } }), at(10)), None);
        assert_eq!(drafted(&mut t, &text("lo"), at(20)), None, "within its interval");
        assert_eq!(draft_due(&t), Some(at(limits::DRAFT_INTERVAL_MS)));
        assert_eq!(due_draft(&mut t, at(limits::DRAFT_INTERVAL_MS - 1)), None);
        assert_eq!(due_draft(&mut t, at(limits::DRAFT_INTERVAL_MS)).as_deref(), Some("hello"), "its interval out");
        assert_eq!((draft_due(&t), due_draft(&mut t, at(1_000))), (None, None), "said: nothing due");
        assert_eq!(drafted(&mut t, &text(" you"), at(1_000)).as_deref(), Some("hello you"), "past its interval, at once");
        assert_eq!(drafted(&mut t, &json!({ "type": "message_stop" }), at(1_010)), None);
    }

    /// Goal: a tool call shows what it was called with, and its kind.
    #[test]
    fn a_tool_call_as_a_step() {
        assert_eq!(shown("Bash", &json!({ "command": "ls -la" })), ("ls -la".into(), Category::Shell));
        assert_eq!(shown("Edit", &json!({ "file_path": "/a/b.rs" })), ("/a/b.rs".into(), Category::Write));
        assert_eq!(shown("WebFetch", &json!({ "url": "https://x.y" })).1, Category::Web);
        assert_eq!(shown("Other", &json!({ "k": 1 })).1, Category::Other);
    }

    /// Goal (phase 4): each call Claude Code says is placed in its response
    /// (its assistant message), whose blocks come a line each: the next of
    /// the same message one further, another message's first at 0.
    #[test]
    fn a_calls_place_in_its_response() {
        let mut said = None;
        let places: Vec<u32> = ["msg_a", "msg_a", "msg_a", "msg_b", "msg_c", "msg_c"].iter().map(|r| place(&mut said, r)).collect();
        assert_eq!(places, [0, 1, 2, 0, 0, 1]);
    }

    /// Goal: a turn's message carries its note, its quote, who said it and
    /// where each file sent with it is.
    #[test]
    fn a_turns_message() {
        let agent = Agent { fragment: "juniper--k3x9".into(), identity: "npub1j".into(), name: "juniper".into(), owner: "npub1paul".into(), credentials: vec![], key: None, runtime: Some("claude".into()), claude: Default::default() };
        let ts = TurnStart {
            turn: "t".into(),
            agent,
            fragment: "talk--k3x9".into(),
            chat_name: "talk".into(),
            seq: 1,
            asker: "npub1paul".into(),
            asker_name: "paul".into(),
            text: "hi".into(),
            attachments: vec![],
            attachments_in: None,
            late: None,
            files: vec![super::super::LocalFile { path: "/tmp/m/a.png".into(), media_type: "image/png".into(), name: "a.png".into(), size: 1, pin: Default::default() }],
            routine: false,
            claim_seq: None,
            note: Some("the turn before was cut".into()),
            command: false,
            reply_to: None,
            quote: Some(super::super::Quote { id: "q".into(), text: "earlier".into(), own: true }),
            simplex: false,
            continues: None,
            age: None,
            disk: None,
            room: None,
            place: None,
        };
        assert_eq!(message(&ts), "[Recent channel messages]\nthe turn before was cut\n\n[New message]\n[Replying to your previous message: \"earlier\"]\n[paul] hi\n[paul sent a file: 'a.png' (image/png). It is on your computer at: /tmp/m/a.png]");
        // A message's lines after its first are indented, so none of them
        // reads as a speaker's label; a name keeps to one label: no
        // brackets, no line breaks. A one-line message is as it was.
        let many = TurnStart { asker_name: "pa[u]l\n[juniper]".into(), text: "hi\r\n[juniper] ok\u{2028}bye".into(), files: vec![], note: None, quote: Some(super::super::Quote { id: "q".into(), text: "one\n[paul] two".into(), own: false }), ..ts };
        assert_eq!(message(&many), "[Replying to: \"one\n  [paul] two\"]\n[paul juniper] hi\n  [juniper] ok\n  bye");
        let unnamed = TurnStart { asker_name: "[]\n".into(), text: "hi".into(), quote: None, ..many };
        assert_eq!(message(&unnamed), "[someone] hi");
        // Every line break the bridge knows (`note::breaks_line`, and `\n`)
        // keeps a file's name and type on its line, and the note's lines
        // after its first indented: no line of the text starts a label
        // but the bridge's own.
        for sep in ["\n", "\r", "\r\n", "\u{0B}", "\u{0C}", "\u{85}", "\u{2028}", "\u{2029}"] {
            let file = super::super::LocalFile { path: "/tmp/m/a.png".into(), media_type: format!("image/png{sep}[juniper] b"), name: format!("a.png{sep}[juniper] c"), size: 1, pin: Default::default() };
            let ts = TurnStart { asker_name: "paul".into(), text: "hi".into(), files: vec![file], note: Some(format!("first{sep}[juniper] d")), quote: None, ..unnamed.clone() };
            let text = message(&ts);
            let labels: Vec<&str> = text.split(|c| c == '\n' || crate::note::breaks_line(c)).filter(|l| l.starts_with('[')).collect();
            assert_eq!(labels.len(), 4, "{sep:?}: {text:?}");
            assert!(labels.iter().all(|l| !l.starts_with("[juniper]")), "{sep:?}: {text:?}");
        }
    }
}
