//! The `claude` runtime: Claude Code, the person's own unmodified `claude`,
//! signed in with their own plan (docs/bridge.md, "The Claude runtime"), on
//! the coding agents' shared core (`cli`). The bridge drives it over its
//! stream-json wire, as Anthropic's Agent SDK does (`-p --input-format
//! stream-json --output-format stream-json`), and never sits between it and
//! Anthropic: no proxy, no base URL, no key, and no `ANTHROPIC_*` or
//! `CLAUDE_CODE_*` setting of anyone's reaches it.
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

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

use super::cli::{self, as_person, place, uncut, write, CliConfig, Group, Proc, SignIn, ToSession, Turn, Wire, Words};
use super::{Agent, ClaudeSettings, Event, How, MenuItem, Runtime, RuntimeFuture, RuntimeIo};
use crate::records::{self, Call, Category, Outcome, PromptOption, Step, ToolEvidence, ToolStatus};

pub use super::cli::{connections_file, Installed, DRAIN_MS_DEFAULT, INSTALL_CARD, INSTALL_MS_MAX, INSTALL_NO, INSTALL_YES, SESSIONS_MAX};

#[cfg(test)]
use super::cli::{draft_due, due_draft, message, remove_connections_file, write_connections_file, Lease};
#[cfg(test)]
use crate::limits;
#[cfg(test)]
use super::TurnStart;
#[cfg(test)]
use std::{collections::HashMap, sync::atomic::AtomicUsize};

/// Its owners' commands: a new conversation, and Stop.
pub const MENU: &[MenuItem] = &[
    MenuItem { name: "new", description: "Start a new conversation", args: None, how: How::Restart, refuse: &[] },
    MenuItem { name: "stop", description: "Stop the current reply", args: None, how: How::Stop, refuse: &[] },
];

/// Its configuration: the coding agents' own (`cli::CliConfig`), its
/// `config_dir` Claude Code's `CLAUDE_CONFIG_DIR` (`config_dir`), its
/// `model` its `--model`, and its `run_as` never root, which Claude Code
/// refuses to bypass permissions as.
pub type ClaudeConfig = CliConfig;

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
        Box::pin(cli::run(ClaudeWire, self.config, io))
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

/// Claude Code's stream-json wire (`cli::Wire`): what it keeps of a process
/// is all `cli::Proc`'s.
pub struct ClaudeWire;

static WORDS: Words = Words {
    product: "Claude Code",
    conversations: "Claude",
    config_env: Some("CLAUDE_CONFIG_DIR"),
    not_installed: NOT_INSTALLED,
    install_ask: INSTALL_ASK,
    installed_ready: INSTALLED_READY,
    not_now: NOT_NOW,
    maker: "Anthropic",
    signed_in: "Signed in to Claude",
};

impl Wire for ClaudeWire {
    type Proc = ();

    fn name(&self) -> &'static str {
        NAME
    }

    fn words(&self) -> &'static Words {
        &WORDS
    }

    fn withheld(&self, name: &str) -> bool {
        withheld(name)
    }

    /// Its id of the chat's count, resumed when its transcript is on disk.
    fn session(&self, cfg: &CliConfig, cwd: &Path, agent: &str, chat: &str, generation: u64) -> (String, bool) {
        let id = session_id(agent, chat, generation);
        let resume = transcript(&cfg.config_dir, cwd, &id).is_file();
        (id, resume)
    }

    fn flags(&self, cfg: &CliConfig, agent: &Agent) -> ClaudeSettings {
        flags(cfg, agent)
    }

    fn prepare(&self, cwd: &Path, agent: &Agent, run_as: Option<(u32, u32)>) -> std::io::Result<()> {
        prepare(cwd, agent, run_as)
    }

    fn args(&self, _cfg: &CliConfig, id: &str, resume: bool, flags: &ClaudeSettings) -> Vec<String> {
        let mut a: Vec<String> = ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--include-partial-messages"].map(String::from).to_vec();
        a.extend(["--permission-mode", "bypassPermissions", "--allow-dangerously-skip-permissions", "--permission-prompt-tool", "stdio"].map(String::from));
        // A session setting, so the person's settings on disk stay theirs.
        // Only built-in file edits run it. The hook reads the event on stdin.
        a.push("--settings".into());
        a.push(
            json!({"hooks": {"PostToolUse": [{
                "matcher": "^(Write|Edit|MultiEdit|NotebookEdit)$",
                "hooks": [{"type": "command", "command": "/opt/hermes/.venv/bin/python -I -S /opt/hermes/plugins/fragment-checkout/__init__.py"}]
            }]}})
            .to_string(),
        );
        if let Some(m) = &flags.model {
            a.extend(["--model".into(), m.clone()]);
        }
        if let Some(e) = &flags.effort {
            a.extend(["--effort".into(), e.clone()]);
        }
        a.push(if resume { "--resume" } else { "--session-id" }.into());
        a.push(id.into());
        a
    }

    fn opened(&self, _cwd: &Path, _id: &str, _resume: bool, _flags: &ClaudeSettings) {}

    async fn hello(&self, _p: &mut Proc<()>) -> Result<(), String> {
        Ok(())
    }

    async fn tell(&self, p: &mut Proc<()>, message: &str) -> std::io::Result<()> {
        write(&mut p.stdin, &user_message(message)).await
    }

    async fn on_line(&self, t: Option<&mut Turn>, v: &Value, p: &mut Proc<()>, events: &mpsc::Sender<Event>) -> bool {
        let mut t = t;
        if v["type"] == "system" && v["subtype"] == "init" {
            p.started = true;
            if let Some(t) = t.as_mut() {
                t.message = None;
            }
        }
        match t {
            Some(t) => on_line(t, v, p, events).await,
            None => false,
        }
    }

    async fn interrupt(&self, p: &mut Proc<()>, n: u64) {
        let _ = write(&mut p.stdin, &interrupt(n)).await;
    }

    async fn drained(&self, _p: &mut Proc<()>, v: &Value) -> bool {
        v["type"] == "result"
    }

    async fn answer(&self, t: &mut Turn, p: &mut Proc<()>, prompt: &str, option: Option<String>, words: Option<String>) {
        answer(t, p, prompt, option, words).await
    }

    async fn signed_in(&self, cfg: &CliConfig) -> bool {
        signed_in(cfg).await
    }

    async fn sign_in(&self, cfg: &CliConfig, turn: &str, rx: &mut mpsc::Receiver<ToSession>, events: &mpsc::Sender<Event>) -> SignIn {
        sign_in(cfg, turn, rx, events).await
    }

    /// Its version: the first word `claude --version` says.
    fn version(&self, said: &str) -> String {
        said.split_whitespace().next().unwrap_or("").chars().take(32).collect()
    }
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

/// The words of the card a turn asks with when Claude Code is not installed
/// (`cli::INSTALL_CARD`).
pub const INSTALL_ASK: &str = "Claude Code isn't installed on your computer yet. Install it? It's Anthropic's own installer, and takes about a minute.";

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

/// Whether Claude Code is signed in: `claude auth status`, as its person.
async fn signed_in(cfg: &ClaudeConfig) -> bool {
    let mut c = as_person(&ClaudeWire, cfg, &cfg.bin);
    c.args(["auth", "status"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
    matches!(tokio::time::timeout(Duration::from_millis(SIGN_IN_SAYS_MS), c.status()).await, Ok(Ok(s)) if s.success())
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
    let mut c = as_person(&ClaudeWire, cfg, &cfg.bin);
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

/// The agent's `AGENTS.md`: who it is, the `fragment` CLI that acts as
/// it (Paul, FIN-233: one in the Claude agent's folder), and how it asks
/// for a secret (`runtime::SECRETS`). The CLI's own guide is the one
/// source of what it does (`fragment skill`).
pub fn agents_md(agent: &Agent) -> String {
    format!(
        "# This computer\n\n\
         You are {name}, an agent fragment (`{fragment}`) on its owner's computer, working for `{owner}`. Each chat you are in is a fragment; what you write in your turn is your reply there.\n\n\
         The `fragment` CLI acts as you here: the computer signs each request as you, so it needs no login or keys, and it acts for your owner where they may. Run `fragment skill` for its guide: making, deploying and sharing apps, reading and writing fragments, routines, and search.\n\n\
         {secrets}\n\n\
         Who you are and your job, which your owner edits too: @SOUL.md\n\n\
         Your computer writes this file again when it changes. Keep your own notes in `CLAUDE.md` or your memory. Your agent fragment keeps them and `SOUL.md`, so they outlast this computer.\n",
        name = agent.name,
        fragment = agent.fragment,
        owner = agent.owner,
        secrets = crate::runtime::SECRETS,
    )
}

/// What `CLAUDE.md` holds when the agent has none: `AGENTS.md`, read by any
/// Claude Code (one alone reads `AGENTS.md` only without a `CLAUDE.md`, and
/// only from v2.1.277). An agent's own `CLAUDE.md` is never written over.
pub const CLAUDE_MD: &str = "@AGENTS.md\n";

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

/// What an agent's sessions start with: its own model (`agent.json`'s
/// `claude.model`), else the runtime's (`BRIDGE_CLAUDE_MODEL`), else
/// none (the account's default); its own effort, else none (Claude Code's).
fn flags(cfg: &ClaudeConfig, agent: &Agent) -> ClaudeSettings {
    ClaudeSettings { model: agent.claude.model.clone().or_else(|| cfg.model.clone()), effort: agent.claude.effort.clone() }
}

/// Claude Code's interrupt, the `n`th this session asked for.
fn interrupt(n: u64) -> Value {
    json!({ "type": "control_request", "request_id": format!("stop-{n}"), "request": { "subtype": "interrupt" } })
}

/// One line of `claude`'s output, for its running turn: what it means to
/// the bridge, sent; true once the turn ended.
async fn on_line(t: &mut Turn, v: &Value, p: &mut Proc<()>, events: &mpsc::Sender<Event>) -> bool {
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
/// words between are said when it is out (`cli::draft_due`), not copied each.
fn drafted(t: &mut Turn, e: &Value, now: Instant) -> Option<String> {
    if e["type"] == "content_block_start" && e["content_block"]["type"] == "text" {
        t.draft.clear();
        t.draft_due = false;
    }
    if e["type"] == "content_block_delta" && e["delta"]["type"] == "text_delta" {
        t.draft.push_str(e["delta"]["text"].as_str().unwrap_or(""));
        t.draft_due = true;
        return cli::due_draft(t, now);
    }
    None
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
    let questions = input["questions"].as_array().cloned().unwrap_or_default();
    cli::ask_cards(t, request, &tool_use_id, input, &questions, events).await;
}

/// A card's answer (none: it expired): once every question of its call is
/// answered, the call goes on with them; one unanswered refuses it, saying
/// no one answered.
async fn answer(t: &mut Turn, p: &mut Proc<()>, prompt: &str, option: Option<String>, words: Option<String>) {
    match cli::answered(t, prompt, option, words) {
        None => {}
        Some(Err(a)) => {
            let _ = write(&mut p.stdin, &json!({ "type": "control_response", "response": { "subtype": "success", "request_id": a.request, "response": { "behavior": "deny", "message": "No one answered in time.", "toolUseID": a.tool_use_id } } })).await;
        }
        Some(Ok(a)) => {
            let answers: serde_json::Map<String, Value> = a.cards.iter().map(|c| (c.1.clone(), Value::String(c.3.clone().expect("all answered")))).collect();
            let mut input = a.input.clone();
            input["answers"] = Value::Object(answers);
            let _ = write(&mut p.stdin, &json!({ "type": "control_response", "response": { "subtype": "success", "request_id": a.request, "response": { "behavior": "allow", "updatedInput": input, "toolUseID": a.tool_use_id } } })).await;
        }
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
    /// `AGENTS.md` naming it, the `fragment` CLI and how it asks for a
    /// secret (FIN-1299: `fragment vault list` first), and a `CLAUDE.md` that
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
        for said in ["You are Rowan", "`rowan--k3x9`", "`npub1paul`", "The `fragment` CLI acts as you", "`fragment skill`", crate::runtime::SECRETS, "Run `fragment vault list` for the keys you may use", "by the exact name it lists"] {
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
