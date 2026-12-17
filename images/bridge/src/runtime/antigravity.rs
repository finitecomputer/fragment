//! The `antigravity` runtime: Antigravity, the person's own unmodified
//! `agy`, signed in with their own Google account (docs/bridge.md, "The
//! Antigravity runtime"), on the coding agents' shared core (`cli`). The
//! bridge drives it over the Agent Client Protocol (`agy acp`: JSON-RPC, a
//! message a line), as editors do (one of its supported interfaces in
//! Google's terms: antigravity.google/terms, 6), and never sits between it
//! and Google: no proxy, no key, and no `GEMINI_*`, `GOOGLE_*` or `AGY_*`
//! setting of anyone's reaches it.
//!
//! - **A session per agent and chat**, and per room of a chat: an ACP
//!   session, its id kept by the chat's `/new` count (`SESSIONS_FILE`, in
//!   its own folder, beside the conversations it keeps). A process started
//!   for its first turn resumes it (`session/resume`, else `session/load`),
//!   or starts one (`session/new`) when there is none or Antigravity no
//!   longer has it (`NOT_FOUND`), before it is told the turn; any other
//!   refusal ends the turn, saying to send `/new`.
//! - **A turn** is one `session/prompt`: each of its messages (by its
//!   `messageId`) is a reply part, their words stream as drafts, each tool
//!   call is a call as it starts and a step as it ends, and the prompt's
//!   answer (its `stopReason`) is its end.
//! - **No technical approvals** (Paul, 2026-10-14): it runs with
//!   permissions bypassed (`--dangerously-skip-permissions`: the computer
//!   is the agent's own); a permission it asks anyway is allowed once, and
//!   anything else it asks of its client is refused. The bridge offers it
//!   no forms, so a question it asks its person is its words.
//! - **Stop** is its own `session/cancel`.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

use super::cli::{self, as_person, place, uncut, write, CliConfig, Group, Kept, Proc, SignIn, ToSession, Turn, Wire, Words};
use super::{Agent, ClaudeSettings, Event, MenuItem, Runtime, RuntimeFuture, RuntimeIo};
use crate::records::{self, Call, Category, Outcome, PromptOption, Step, ToolEvidence, ToolStatus};

/// The runtime's name, as an agent's `agent.json` names it.
pub const NAME: &str = "antigravity";

/// Its program's name, as Google's installer puts it in `~/.local/bin`.
pub const BIN: &str = "agy";

/// Its configuration: the coding agents' own (`cli::CliConfig`), its
/// `config_dir` Antigravity's `~/.gemini` (`config_dir`), and its `model`
/// its sessions' (none: the account's own default).
pub type AntigravityConfig = CliConfig;

pub struct Antigravity {
    pub config: AntigravityConfig,
}

impl Runtime for Antigravity {
    fn name(&self) -> &'static str {
        NAME
    }

    /// A new conversation, and Stop: Claude Code's commands.
    fn menu(&self) -> &'static [MenuItem] {
        super::claude::MENU
    }

    fn memory(&self) -> Option<super::Memory> {
        let config_dir = self.config.config_dir.clone();
        Some(Arc::new(move |agent: &str| memory_dir(&config_dir, agent)))
    }

    fn run(self: Box<Self>, io: RuntimeIo) -> RuntimeFuture {
        let wire = AntigravityWire { sessions: Mutex::new(Kept::load(&self.config.config_dir, SESSIONS_FILE)) };
        Box::pin(cli::run(wire, self.config, io))
    }
}

/// Antigravity's own folder in the person's home (`config_dir`): its
/// settings, its login (a file, on a computer with no keyring) and the
/// conversations it keeps.
pub fn config_dir(home: &Path) -> PathBuf {
    home.join(".gemini")
}

/// Where the bridge keeps what it last handed an agent (`Runtime::memory`):
/// beside the conversations Antigravity keeps, in its own folder, so a loss
/// of that folder takes both, and the turn after is told the chat.
pub fn memory_dir(config_dir: &Path, agent: &str) -> PathBuf {
    config_dir.join("fragment-memory").join(agent)
}

/// Each session's ACP session, by `agent|chat|count`, in its own folder.
pub const SESSIONS_FILE: &str = "fragment-sessions.json";

/// What a turn of an agent says when its computer has no Antigravity: what
/// its person does about it, in a terminal of the computer.
pub const NOT_INSTALLED: &str = "Antigravity isn't installed on this computer yet. Install it in a terminal on one of your agents' desktops, then sign in there with `agy login --no-browser`";

/// Google's own installer, as its setup page gives it: `agy` alone, in its
/// home's `~/.local/bin`, asking nothing (Paul, 2026-12-16: the person
/// installs it, as Claude Code; this runs only when they press Install).
pub const INSTALLER: &str = "curl -fsSL https://antigravity.google/cli/install.sh | bash";

pub const INSTALL_ASK: &str = "Antigravity isn't installed on your computer yet. Install it? It's Google's own installer, and takes about a minute.";
pub const INSTALLED_READY: &str = "Antigravity is installed. What would you like me to do?";
pub const NOT_NOW: &str = "Okay, not now. Ask me anything when you'd like to install Antigravity.";

/// The sign-in's cards, as Claude Code's (FIN-353): each try's id on the
/// turn (`sign-in-<n>`), and its one option, the code Google shows its
/// person once they sign in, answered on the computer alone
/// (`PromptOption::computer`: docs/bridge.md, "An answer for the
/// computer"), never in a record.
pub const SIGN_IN_CARD: &str = "sign-in";
pub const SIGN_IN_OPTION: &str = "code";
/// A sign-in takes at most this many codes before it gives up.
pub const SIGN_IN_TRIES_MAX: u32 = 3;
/// Its login says its sign-in's address, takes a code, and
/// `agy login --status` answers, each within this long.
pub const SIGN_IN_SAYS_MS: u64 = 30_000;
/// A pasted code longer than this is none Google gave.
pub const SIGN_IN_CODE_MAX_BYTES: usize = 8 * 1024;
/// A sign-in its person let expire, or answered otherwise, ends its turn so.
pub const SIGN_IN_ENDED: &str = "The sign-in wasn't finished. Send a message when you're ready to sign in.";
/// A sign-in whose codes all failed ends its turn so.
pub const SIGN_IN_GAVE_UP: &str = "That code didn't work three times. Send a message to sign in again.";

/// What a sign-in's card says: Google's sign-in (`url`) to open in its
/// person's own browser, and the code it shows to paste back; `again` once
/// a code didn't work.
pub fn sign_in_ask(url: &str, again: bool) -> String {
    let first = if again { "That code didn't work." } else { "Antigravity needs you to sign in to your Google account." };
    format!("{first} [Open the sign-in]({url}) in your own browser. Once you've signed in, Google shows a code: copy it, and paste it here.")
}

/// Its ACP server opens a session's conversation within this long as it
/// starts (a resumed one read back from its own folder).
pub const START_MS_MAX: u64 = 30_000;

/// The code its ACP server refuses a session it doesn't have with
/// (`session/load`: "Session not found"): the one refusal that starts a
/// new one.
pub const NOT_FOUND: i64 = -32002;

static WORDS: Words = Words {
    product: "Antigravity",
    conversations: "Antigravity",
    config_env: None,
    not_installed: NOT_INSTALLED,
    install_ask: INSTALL_ASK,
    installed_ready: INSTALLED_READY,
    not_now: NOT_NOW,
    maker: "Google",
    signed_in: "Signed in to Google",
};

/// The variables of the bridge's own environment `agy` never gets: any
/// that would change whom it signs in as, where it calls, or what it does
/// (the person's own plan, unmodified: an API key, a gateway, a cloud
/// project), and the bridge's.
fn withheld(name: &str) -> bool {
    ["GEMINI_", "GOOGLE_", "AGY_", "ANTIGRAVITY_", "CLOUDSDK_", "BRIDGE_"].iter().any(|p| name.starts_with(p))
}

/// Antigravity's ACP wire (`cli::Wire`), and the session each of the
/// bridge's sessions is.
pub struct AntigravityWire {
    sessions: Mutex<Kept>,
}

/// What it keeps of a running ACP server.
pub struct Live {
    /// Its session's key in `SESSIONS_FILE`.
    key: String,
    cwd: PathBuf,
    model: Option<String>,
    /// Its ACP session, open before any turn is told (`Wire::hello`).
    session: Option<String>,
    /// The session its bridge session keeps, to resume as it starts.
    resuming: Option<String>,
    /// Its requests' next id.
    next: u64,
    /// The running turn's prompt (its request's id), until it is answered.
    prompt: Option<u64>,
    /// The message the turn's draft is of (its `messageId`).
    message: Option<String>,
}

impl Live {
    fn id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }
}

/// A request of its, `method` with `params`: its id.
async fn request(p: &mut Proc<Live>, method: &str, params: Value) -> std::io::Result<u64> {
    let id = p.wire.id();
    write(&mut p.stdin, &json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })).await?;
    Ok(id)
}

/// A turn's message, told in its session.
async fn start_turn(p: &mut Proc<Live>, message: &str) -> std::io::Result<()> {
    let Some(session) = p.wire.session.clone() else { return Err(std::io::Error::other("its conversation isn't open")) };
    p.wire.message = None;
    let id = request(p, "session/prompt", json!({ "sessionId": session, "prompt": [{ "type": "text", "text": message }] })).await?;
    p.wire.prompt = Some(id);
    Ok(())
}

/// The running turn's cancel: a notification, answered by its prompt's end.
async fn send_cancel(p: &mut Proc<Live>) {
    if let (Some(session), Some(_)) = (p.wire.session.clone(), p.wire.prompt) {
        let _ = write(&mut p.stdin, &json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": session } })).await;
    }
}

/// A request's answer, as it starts: its result, or its error (its code and
/// words).
type Answer = Result<Value, (i64, String)>;

impl AntigravityWire {
    /// The answer to its request `id`, read as it starts (none: its output
    /// ended): its requests of the bridge answered meanwhile, its other
    /// lines (a loaded conversation said again) dropped.
    async fn answer_to(p: &mut Proc<Live>, id: u64) -> Option<Answer> {
        // bounded by `START_MS_MAX` (`hello`), or its output ending: a line per pass
        while let Some(line) = p.next_line().await {
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            if v.get("method").is_some() {
                if v.get("id").is_some() {
                    requested(&v, p).await;
                }
                continue;
            }
            if v["id"] != id {
                continue;
            }
            return Some(match v.get("error") {
                Some(e) => Err((e["code"].as_i64().unwrap_or(0), records::cut(e["message"].as_str().unwrap_or("an error"), 300))),
                None => Ok(v["result"].clone()),
            });
        }
        None
    }

    /// Its ACP server as it starts, before any turn: told who the bridge
    /// is, its session's conversation opened (the one it keeps, resumed, or
    /// loaded when it can't be resumed; else a new one: none kept, or
    /// Antigravity no longer has it, `NOT_FOUND`), and its model set. Any
    /// other refusal keeps the session for the next turn to try, and the
    /// turn says how to start anew.
    async fn open(&self, p: &mut Proc<Live>) -> Result<(), String> {
        let gone = || "Antigravity stopped before its conversation opened".to_string();
        let init = request(p, "initialize", json!({ "protocolVersion": 1, "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false }, "clientInfo": { "name": "fragment", "version": env!("CARGO_PKG_VERSION") } })).await.map_err(|_| gone())?;
        if let Err((_, why)) = Self::answer_to(p, init).await.ok_or_else(gone)? {
            return Err(format!("Antigravity didn't start: {why}"));
        }
        let mut opened = None;
        if let Some(session) = p.wire.resuming.clone() {
            let resume = request(p, "session/resume", json!({ "sessionId": session, "cwd": p.wire.cwd, "mcpServers": [] })).await.map_err(|_| gone())?;
            if Self::answer_to(p, resume).await.ok_or_else(gone)?.is_ok() {
                opened = Some(session);
            } else {
                // not held by this process: read back from its folder, its
                // turns said again (dropped)
                let load = request(p, "session/load", json!({ "sessionId": session, "cwd": p.wire.cwd, "mcpServers": [] })).await.map_err(|_| gone())?;
                match Self::answer_to(p, load).await.ok_or_else(gone)? {
                    Ok(_) => opened = Some(session),
                    Err((NOT_FOUND, _)) => {
                        // Antigravity no longer has it (its folder restored without it): a new one
                        crate::ev!("antigravity.resume_missing", { "session": session });
                    }
                    Err((_, why)) => {
                        crate::ev!("antigravity.resume_failed", { "session": session, "error": why });
                        return Err(format!("Antigravity couldn't open this chat's conversation: {why}. Send /new to start a new one."));
                    }
                }
            }
        }
        let session = match opened {
            Some(s) => s,
            None => {
                let new = request(p, "session/new", json!({ "cwd": p.wire.cwd, "mcpServers": [] })).await.map_err(|_| gone())?;
                let made = Self::answer_to(p, new).await.ok_or_else(gone)?.map_err(|(_, why)| format!("Antigravity didn't start a conversation: {why}"))?;
                let session = made["sessionId"].as_str().filter(|s| !s.is_empty()).ok_or("Antigravity opened no conversation")?.to_string();
                if let Err(e) = self.sessions.lock().expect("sessions").set(&p.wire.key, &session) {
                    crate::ev!("antigravity.session_unkept", { "error": e.to_string() });
                }
                session
            }
        };
        if let Some(model) = p.wire.model.clone() {
            let set = request(p, "session/set_model", json!({ "sessionId": session, "modelId": model })).await.map_err(|_| gone())?;
            if let Err((_, why)) = Self::answer_to(p, set).await.ok_or_else(gone)? {
                return Err(format!("Antigravity didn't take the model {model}: {why}"));
            }
        }
        crate::ev!("antigravity.session", { "session": session });
        p.wire.resuming = None;
        p.wire.session = Some(session);
        p.started = true;
        Ok(())
    }
}

/// A request of its to the bridge (`id` and `method`): a permission,
/// allowed once (no technical approvals: `allowed_once`); anything else,
/// refused.
async fn requested(v: &Value, p: &mut Proc<Live>) {
    let id = v["id"].clone();
    let answer = match v["method"].as_str().unwrap_or("") {
        "session/request_permission" => {
            let options = v["params"]["options"].as_array().cloned().unwrap_or_default();
            let allow = allowed_once(&options);
            crate::ev!("antigravity.permission", { "allowed": allow.is_some() });
            match allow {
                Some(option) => json!({ "jsonrpc": "2.0", "id": id, "result": { "outcome": { "outcome": "selected", "optionId": option } } }),
                None => json!({ "jsonrpc": "2.0", "id": id, "result": { "outcome": { "outcome": "cancelled" } } }),
            }
        }
        m => {
            crate::ev!("antigravity.refused", { "method": records::cut(m, 64) });
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "Not available here." } })
        }
    };
    let _ = write(&mut p.stdin, &answer).await;
}

/// The option a permission it asks is answered with: allowed once, never
/// for always (which Antigravity would keep in its person's own settings,
/// past this agent's turn). None offered: cancelled.
pub fn allowed_once(options: &[Value]) -> Option<&str> {
    options.iter().find(|o| o["kind"] == "allow_once").and_then(|o| o["optionId"].as_str())
}

/// A tool call as a step shows it: its tool's name, what it was called
/// with, and what kind of step it is. None: a thought.
fn shown(u: &Value) -> Option<(String, String, Category)> {
    let kind = u["kind"].as_str().unwrap_or("other");
    let category = match kind {
        "think" => return None,
        "read" | "search" => Category::Read,
        "edit" | "delete" | "move" => Category::Write,
        "execute" => Category::Shell,
        "fetch" => Category::Web,
        _ => Category::Other,
    };
    let tool = u["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(kind).to_string();
    let args = match u["title"].as_str().filter(|t| !t.is_empty()) {
        Some(t) => records::cut(t, 400),
        None => records::cut(&u["rawInput"].to_string(), 140),
    };
    Some((records::cut(&tool, 64), args, category))
}

/// The turn's draft, said as its reply's next part (none if it says nothing).
async fn said(t: &mut Turn, events: &mpsc::Sender<Event>) {
    let text = std::mem::take(&mut t.draft);
    t.draft_due = false;
    if !text.trim().is_empty() {
        let _ = events.send(Event::Reply { turn: t.id.clone(), part: t.part, text }).await;
        t.part += 1;
    }
}

/// One update of its session's, for its running turn.
async fn on_update(t: &mut Turn, u: &Value, p: &mut Proc<Live>, events: &mpsc::Sender<Event>) {
    match u["sessionUpdate"].as_str().unwrap_or("") {
        "agent_message_chunk" => {
            let message = u["messageId"].as_str().map(str::to_string);
            if message.is_some() && p.wire.message.is_some() && message != p.wire.message {
                said(t, events).await;
            }
            if message.is_some() {
                p.wire.message = message;
            }
            if u["content"]["type"] == "text" {
                t.draft.push_str(u["content"]["text"].as_str().unwrap_or(""));
                t.draft_due = true;
                if let Some(text) = cli::due_draft(t, Instant::now()) {
                    let _ = events.send(Event::Draft { turn: t.id.clone(), text }).await;
                }
            }
        }
        update @ ("tool_call" | "tool_call_update") => {
            let Some((tool, args, category)) = shown(u) else { return };
            let id = u["toolCallId"].as_str().unwrap_or("").to_string();
            let response = format!("{}.{}", p.wire.session.as_deref().unwrap_or(""), p.wire.prompt.unwrap_or(0));
            if !t.calls.contains_key(&id) {
                // a call ends what was said before it
                said(t, events).await;
                p.wire.message = None;
                if update == "tool_call" || !u["status"].is_null() {
                    called(t, &id, tool, args, category, &response, events).await;
                }
            }
            let status = u["status"].as_str().unwrap_or("");
            if !matches!(status, "completed" | "failed") {
                return;
            }
            let Some((name, (args, category), at, response)) = t.calls.remove(&id) else { return };
            let failed = status == "failed";
            let status = if failed && t.stopping { ToolStatus::Cancelled } else if failed { ToolStatus::Failed } else { ToolStatus::Completed };
            let step = Step { tool: name, args, ok: !failed, excerpt: String::new(), category, evidence: Some(ToolEvidence { tool_call_id: id, status, duration_ms: u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX), response: records::valid_post_id(&response).then_some(response) }) };
            let _ = events.send(Event::Step { turn: t.id.clone(), step }).await;
        }
        _ => {}
    }
}

/// A tool call started: its call, placed among its turn's (ACP says no
/// model response of its own: the prompt is the response).
async fn called(t: &mut Turn, id: &str, tool: String, args: String, category: Category, response: &str, events: &mpsc::Sender<Event>) {
    let position = place(&mut t.said, response);
    if records::valid_post_id(response) && records::valid_post_id(id) {
        let call = Call { response: response.to_string(), position, tool_call_id: id.to_string(), tool: tool.clone(), args: args.clone(), category };
        let _ = events.send(Event::Called { turn: t.id.clone(), call }).await;
    }
    t.calls.insert(id.to_string(), (tool, (args, category), Instant::now(), response.to_string()));
}

/// The turn's end, from its prompt's answer (`v`): what was said last, said,
/// and how it ended.
async fn ended(t: &mut Turn, v: &Value, events: &mpsc::Sender<Event>) {
    said(t, events).await;
    let outcome = match (v.get("error"), v["result"]["stopReason"].as_str().unwrap_or("")) {
        _ if t.stopping => Outcome::Stopped,
        (Some(e), _) => Outcome::Error(format!("Antigravity didn't take the message: {}", records::cut(e["message"].as_str().unwrap_or("an error"), 300))),
        (None, "end_turn") => Outcome::Idle,
        (None, "cancelled") => Outcome::Stopped,
        (None, "refusal") => Outcome::Error("Antigravity refused to go on".into()),
        (None, "max_tokens") => Outcome::Error("Antigravity stopped: its reply reached its length limit".into()),
        (None, "max_turn_requests") => Outcome::Error("Antigravity stopped: the turn reached its limit of steps".into()),
        (None, other) => Outcome::Error(format!("Antigravity ended the turn: {}", records::cut(if other.is_empty() { "no reason" } else { other }, 64))),
    };
    let _ = events.send(Event::End { turn: t.id.clone(), outcome }).await;
}

impl Wire for AntigravityWire {
    type Proc = Live;

    fn name(&self) -> &'static str {
        NAME
    }

    fn words(&self) -> &'static Words {
        &WORDS
    }

    fn withheld(&self, name: &str) -> bool {
        withheld(name)
    }

    /// Its key of the chat's count, resumed when it keeps a session for it.
    fn session(&self, _cfg: &CliConfig, _cwd: &Path, agent: &str, chat: &str, generation: u64) -> (String, bool) {
        let key = format!("{agent}|{chat}|{generation}");
        let resume = self.sessions.lock().expect("sessions").of.contains_key(&key);
        (key, resume)
    }

    /// Its model: the runtime's (`BRIDGE_ANTIGRAVITY_MODEL`), else the
    /// account's own default; its own effort.
    fn flags(&self, cfg: &CliConfig, _agent: &Agent) -> ClaudeSettings {
        ClaudeSettings { model: cfg.model.clone(), effort: None }
    }

    fn prepare(&self, cwd: &Path, agent: &Agent, run_as: Option<(u32, u32)>) -> std::io::Result<()> {
        cli::prepare_agents_md(cwd, agent, run_as)
    }

    fn args(&self, _cfg: &CliConfig, _id: &str, _resume: bool, _flags: &ClaudeSettings) -> Vec<String> {
        vec!["acp".into(), "--dangerously-skip-permissions".into()]
    }

    fn opened(&self, cwd: &Path, id: &str, resume: bool, flags: &ClaudeSettings) -> Live {
        let resuming = resume.then(|| self.sessions.lock().expect("sessions").of.get(id).cloned()).flatten();
        Live { key: id.to_string(), cwd: cwd.to_path_buf(), model: flags.model.clone(), session: None, resuming, next: 0, prompt: None, message: None }
    }

    /// Its conversation opened, within `START_MS_MAX` (`AntigravityWire::open`).
    async fn hello(&self, p: &mut Proc<Live>) -> Result<(), String> {
        match tokio::time::timeout(Duration::from_millis(START_MS_MAX), self.open(p)).await {
            Ok(opened) => opened,
            Err(_) => Err(format!("Antigravity didn't open its conversation within {} seconds", START_MS_MAX / 1000)),
        }
    }

    async fn tell(&self, p: &mut Proc<Live>, message: &str) -> std::io::Result<()> {
        start_turn(p, message).await
    }

    async fn on_line(&self, t: Option<&mut Turn>, v: &Value, p: &mut Proc<Live>, events: &mpsc::Sender<Event>) -> bool {
        if v.get("method").is_some() {
            if v.get("id").is_some() {
                requested(v, p).await;
            } else if let Some(t) = t {
                if v["method"] == "session/update" && v["params"]["sessionId"].as_str() == p.wire.session.as_deref() {
                    on_update(t, &v["params"]["update"], p, events).await;
                }
            }
            return false;
        }
        // an answer: the running prompt's is its turn's end
        if p.wire.prompt.is_none() || v["id"].as_u64() != p.wire.prompt {
            return false;
        }
        p.wire.prompt = None;
        match t {
            Some(t) => {
                ended(t, v, events).await;
                true
            }
            None => false,
        }
    }

    async fn interrupt(&self, p: &mut Proc<Live>, _n: u64) {
        send_cancel(p).await;
    }

    async fn drained(&self, p: &mut Proc<Live>, v: &Value) -> bool {
        if v.get("method").is_some() {
            if v.get("id").is_some() {
                requested(v, p).await;
            }
            return false;
        }
        if p.wire.prompt.is_some() && v["id"].as_u64() == p.wire.prompt {
            p.wire.prompt = None;
            return true;
        }
        false
    }

    /// It asks its person nothing on a card (the bridge offers it no forms).
    async fn answer(&self, _t: &mut Turn, _p: &mut Proc<Live>, _prompt: &str, _option: Option<String>, _words: Option<String>) {}

    /// Whether it is signed in: `agy login --status`, as its person.
    async fn signed_in(&self, cfg: &CliConfig) -> bool {
        let mut c = as_person(self, cfg, &cfg.bin);
        c.args(["login", "--status"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
        matches!(tokio::time::timeout(Duration::from_millis(SIGN_IN_SAYS_MS), c.status()).await, Ok(Ok(s)) if s.success())
    }

    async fn sign_in(&self, cfg: &CliConfig, turn: &str, rx: &mut mpsc::Receiver<ToSession>, events: &mpsc::Sender<Event>) -> SignIn {
        sign_in(self, cfg, turn, rx, events).await
    }

    /// Its version: the last word `agy --version` says (`1.5.32`).
    fn version(&self, said: &str) -> String {
        said.split_whitespace().last().unwrap_or("").chars().take(32).collect()
    }
}

/// A login of its (`agy login --no-browser`), running: its input, its
/// output's lines (both of its streams), and its process group.
struct Login {
    child: tokio::process::Child,
    stdin: tokio::process::ChildStdin,
    lines: mpsc::Receiver<String>,
    _group: Group,
}

/// Each line of `from`, sent on `to` until either ends.
fn lines_of(from: impl AsyncRead + Unpin + Send + 'static, to: mpsc::Sender<String>) {
    tokio::spawn(async move {
        let mut r = BufReader::new(from).lines();
        // bounded by its output: ends with it
        while let Ok(Some(l)) = r.next_line().await {
            if to.send(l).await.is_err() {
                return;
            }
        }
    });
}

impl Login {
    fn start(wire: &AntigravityWire, cfg: &CliConfig) -> std::io::Result<Login> {
        let mut c = as_person(wire, cfg, &cfg.bin);
        c.args(["login", "--no-browser"]).env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY").env_remove("BROWSER");
        Login::spawn(c)
    }

    /// `c` run as a login: its input the code, its output read a line at a
    /// time, its process group ended with it.
    fn spawn(mut c: tokio::process::Command) -> std::io::Result<Login> {
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0).kill_on_drop(true);
        let mut child = c.spawn()?;
        let group = Group(child.id());
        let stdin = child.stdin.take().expect("piped");
        let (tx, lines) = mpsc::channel(64);
        lines_of(child.stdout.take().expect("piped"), tx.clone());
        lines_of(child.stderr.take().expect("piped"), tx);
        Ok(Login { child, stdin, lines, _group: group })
    }

    /// Its sign-in's address, as it says it (none: it ended first).
    async fn address(&mut self) -> Option<String> {
        // bounded by its output (and the caller's timeout): a line per pass
        while let Some(line) = self.lines.recv().await {
            if let Some(url) = sign_in_url(&line) {
                return Some(url.to_string());
            }
        }
        None
    }

    /// The code, told, and how it ended: signed in, or refused. Never what
    /// it said once told: it may say the code back, whole or in part (the
    /// code alone, out of a pasted address), and the log holds no words.
    async fn told(&mut self, code: &str) -> Result<(), String> {
        if self.stdin.write_all(format!("{code}\n").as_bytes()).await.and(self.stdin.flush().await).is_err() {
            return Err("it stopped before it took the code".into());
        }
        // bounded by its output's end (and the caller's timeout): a line per pass
        while self.lines.recv().await.is_some() {}
        match self.child.wait().await {
            Ok(s) if s.success() => Ok(()),
            Ok(s) => Err(format!("it refused the code (exit {})", s.code().unwrap_or(-1))),
            Err(e) => Err(format!("its login: {e}")),
        }
    }
}

/// Its person signs Antigravity in from the turn's card, with their Google
/// account, as Claude Code's (FIN-353): its login (`agy login
/// --no-browser`) says Google's sign-in, which the card links for its
/// person's own browser on any device. Signed in there, Google shows a
/// code: that goes back on the card, to this computer alone
/// (`SIGN_IN_OPTION`), and to its login here, which asks for it. Signed in
/// once its login ends well and `agy login --status` agrees. A code of no
/// code's shape is asked again on the same login; one its login refuses is
/// asked again on a new login (a new address); at most `SIGN_IN_TRIES_MAX`
/// codes in all. Its verifier never leaves its login (PKCE), no key or token
/// passes the bridge (Antigravity keeps its own, in its folder), and the
/// code is never logged or kept. A Stop, a let-go or the card's expiry, at
/// any point (`uncut`), ends it, its process group killed.
async fn sign_in(wire: &AntigravityWire, cfg: &CliConfig, turn: &str, rx: &mut mpsc::Receiver<ToSession>, events: &mpsc::Sender<Event>) -> SignIn {
    let didnt = |why: String| SignIn::Ended(Outcome::Error(format!("Antigravity didn't sign in: {why}")));
    let mut login: Option<(Login, String)> = None;
    let mut again = false;
    crate::ev!("antigravity.sign_in", { "turn": turn });
    for attempt in 1..=SIGN_IN_TRIES_MAX {
        // its login, and the address it says: a new one once one refused a code
        let (l, url) = match login.as_mut() {
            Some(l) => l,
            None => {
                let mut l = match Login::start(wire, cfg) {
                    Ok(l) => l,
                    Err(e) => return didnt(e.to_string()),
                };
                let url = match uncut(turn, rx, tokio::time::timeout(Duration::from_millis(SIGN_IN_SAYS_MS), l.address())).await {
                    Ok(Ok(Some(url))) => url,
                    Ok(_) => return didnt("it said no sign-in to open".into()),
                    Err(cut) => return cut,
                };
                login.insert((l, url))
            }
        };
        let prompt = format!("{SIGN_IN_CARD}-{attempt}");
        let options = vec![PromptOption { id: SIGN_IN_OPTION.into(), label: "Paste the code".into(), style: None, words: true, computer: true }];
        let _ = events.send(Event::Prompt { turn: turn.to_string(), prompt: prompt.clone(), text: sign_in_ask(url, again), options, ttl_ms: None }).await;
        // its person's code, from their computer (or a Stop, a let-go, the
        // card's expiry, or its login's end first)
        let pasted = loop {
            tokio::select! {
                m = rx.recv() => match m {
                    Some(ToSession::Answer { turn: t, prompt: p, option, words, .. }) if t == turn && p == prompt => match (option.as_deref(), words) {
                        (Some(SIGN_IN_OPTION), Some(code)) => break code,
                        _ => return SignIn::Ended(Outcome::Error(SIGN_IN_ENDED.into())),
                    },
                    Some(ToSession::Stop(t)) if t == turn => return SignIn::Ended(Outcome::Stopped),
                    Some(ToSession::Forget(t)) if t == turn => return SignIn::LetGo,
                    None => return SignIn::LetGo,
                    Some(_) => {}
                },
                line = l.lines.recv() => {
                    if line.is_none() {
                        return didnt("it stopped before the sign-in completed".into());
                    }
                }
            }
        };
        again = true;
        let Some(code) = code_of(&pasted) else {
            crate::ev!("antigravity.sign_in_invalid", { "turn": turn, "attempt": attempt, "why": "no code" });
            continue;
        };
        // the code told (within `SIGN_IN_SAYS_MS`), and its login asked
        // whether it signed in (within its own): both cut by a Stop or a
        // let-go, so a stopped turn is never told after all
        let signed = async {
            match tokio::time::timeout(Duration::from_millis(SIGN_IN_SAYS_MS), l.told(code)).await {
                Ok(Ok(())) => Ok(Ok(wire.signed_in(cfg).await)),
                Ok(Err(why)) => Ok(Err(why)),
                Err(late) => Err(late),
            }
        };
        let told = uncut(turn, rx, signed).await;
        match told {
            Ok(Ok(Ok(true))) => {
                crate::ev!("antigravity.signed_in", { "turn": turn });
                return SignIn::Done;
            }
            Ok(Ok(Ok(false))) => return didnt("it says it isn't signed in".into()),
            Ok(Ok(Err(why))) => {
                // refused: the next try is a new login's
                crate::ev!("antigravity.sign_in_invalid", { "turn": turn, "attempt": attempt, "why": why });
                login = None;
            }
            Ok(Err(_)) => return didnt("it didn't finish the sign-in".into()),
            Err(cut) => return cut,
        }
    }
    SignIn::Ended(Outcome::Error(SIGN_IN_GAVE_UP.into()))
}

/// Google's sign-in its login says (`https://accounts.google.com/…`), if
/// `line` holds it: the address alone, of an address's characters.
pub fn sign_in_url(line: &str) -> Option<&str> {
    let at = line.find("https://accounts.google.com/")?;
    let url = line[at..].split_whitespace().next()?;
    (url.len() <= SIGN_IN_CODE_MAX_BYTES).then_some(url)
}

/// What of a pasted code its login takes: the code Google showed (or the
/// whole address its page is at, which its login takes too), trimmed. None
/// unless it is one line of an address's characters, within
/// `SIGN_IN_CODE_MAX_BYTES` (so it is one answer to its login, never more).
pub fn code_of(pasted: &str) -> Option<&str> {
    let code = pasted.trim();
    (!code.is_empty() && code.len() <= SIGN_IN_CODE_MAX_BYTES && code.bytes().all(|b| b.is_ascii_graphic())).then_some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: nothing that would change whom `agy` signs in as, where it
    /// calls, or what it does reaches it; the bridge's own settings neither.
    #[test]
    fn what_antigravity_never_gets() {
        for n in ["GEMINI_API_KEY", "GOOGLE_GEMINI_BASE_URL", "GOOGLE_APPLICATION_CREDENTIALS", "GOOGLE_CLOUD_PROJECT", "AGY_ADC_AUTH", "AGY_LLM_GATEWAY_URL", "CLOUDSDK_CONFIG", "BRIDGE_RELAY_SECRET_FILE"] {
            assert!(withheld(n), "{n}");
        }
        for n in ["PATH", "HOME", "DBUS_SESSION_BUS_ADDRESS", "OPENAI_API_KEY", "FRAGMENT_API"] {
            assert!(!withheld(n), "{n}");
        }
    }

    /// Goal: each tool call shows as the step it is; a thought is none.
    #[test]
    fn a_tool_call_as_a_step() {
        let run = json!({ "toolCallId": "call_1", "name": "run_command", "kind": "execute", "title": "echo hi", "rawInput": { "CommandLine": "echo hi" } });
        assert_eq!(shown(&run), Some(("run_command".into(), "echo hi".into(), Category::Shell)));
        assert_eq!(shown(&json!({ "kind": "read", "title": "a.rs" })), Some(("read".into(), "a.rs".into(), Category::Read)));
        assert_eq!(shown(&json!({ "kind": "edit", "name": "write_to_file", "title": "b.rs" })).map(|s| s.2), Some(Category::Write));
        assert_eq!(shown(&json!({ "kind": "fetch", "title": "https://example.com" })).map(|s| s.2), Some(Category::Web));
        assert_eq!(shown(&json!({ "name": "x", "rawInput": { "a": 1 } })), Some(("x".into(), "{\"a\":1}".into(), Category::Other)), "no title: what it was called with");
        assert_eq!(shown(&json!({ "kind": "think", "title": "thinking" })), None);
    }

    /// Goal: its login's sign-in is read from what it says, the address
    /// alone. Invalid: another host is none.
    #[test]
    fn its_sign_in_is_read_from_its_login() {
        let url = "https://accounts.google.com/o/oauth2/auth?access_type=offline&client_id=x.apps.googleusercontent.com&code_challenge=abc&code_challenge_method=S256&redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback&response_type=code&state=xyz";
        assert_eq!(sign_in_url(&format!("  {url}")), Some(url));
        assert_eq!(sign_in_url(&format!("Open {url} now")), Some(url));
        for invalid in ["Open this URL in a browser to sign in with Google:", "https://evil.example/o/oauth2/auth?x", "http://accounts.google.com/o/oauth2/auth"] {
            assert_eq!(sign_in_url(invalid), None, "{invalid}");
        }
        assert!(sign_in_ask("https://x", false).starts_with("Antigravity needs you") && sign_in_ask("https://x", true).starts_with("That code didn't work."));
    }

    /// Goal: of what its person pastes, its login gets one line: the code,
    /// or the address it was shown at. Invalid: nothing, a space or a break
    /// in it (a second answer to its login), past its bound. Replay: the
    /// same paste, the same code.
    #[test]
    fn a_pasted_code_is_one_line() {
        assert_eq!(code_of("  4/0AbCd-Ef_gh \n"), Some("4/0AbCd-Ef_gh"));
        assert_eq!(code_of("https://antigravity.google/oauth-callback?code=4/0Ab&state=xyz"), Some("https://antigravity.google/oauth-callback?code=4/0Ab&state=xyz"));
        assert_eq!(code_of("4/0Ab"), code_of("4/0Ab"), "replay");
        for invalid in ["", "  ", "signed in!", "4/0Ab\nmore", "4/0Ab\rmore", "a\u{00e9}b"] {
            assert_eq!(code_of(invalid), None, "{invalid:?}");
        }
        assert_eq!(code_of(&"a".repeat(SIGN_IN_CODE_MAX_BYTES + 1)), None, "past its bound");
    }

    /// Goal: a login that refused a code says why with no word of what it
    /// said, so no part of the code reaches the bridge's log, even said back
    /// out of a pasted address (Codex's fix-check: a pasted address's code
    /// alone, said back, was left whole). Invalid: a login that ends before
    /// it reads the code. Replay: the same refusal, the same reason.
    #[tokio::test]
    async fn a_refused_codes_login_never_says_it_back() {
        let pasted = "https://antigravity.google/oauth-callback?code=4/0AbSecret&state=fake-state";
        let refusing = || {
            let mut c = tokio::process::Command::new("sh");
            c.args(["-c", r#"read p; c=${p#*code=}; echo "Error: login failed: invalid authorization code ${c%%&*}" >&2; exit 1"#]);
            Login::spawn(c).expect("a login")
        };
        let why = refusing().told(pasted).await.expect_err("refused");
        assert!(!why.contains("4/0Ab"), "{why}");
        assert_eq!(why, "it refused the code (exit 1)");
        assert_eq!(refusing().told(pasted).await, Err(why), "replay");
        let mut c = tokio::process::Command::new("sh");
        c.args(["-c", "exit 2"]);
        let gone = Login::spawn(c).expect("a login").told(pasted).await.expect_err("ended first");
        assert!(!gone.contains("4/0Ab"), "{gone}");
    }

    /// Goal: a permission Antigravity asks anyway is allowed once, never
    /// for always, which it would keep in its person's own settings past
    /// this agent's turn (Codex's review). Invalid: none offered once is
    /// cancelled. Replay: the same options, the same answer.
    #[test]
    fn a_permission_is_allowed_once_never_always() {
        let opt = |id: &str, kind: &str| json!({ "optionId": id, "name": id, "kind": kind });
        let offered = [opt("always", "allow_always"), opt("once", "allow_once"), opt("no", "reject_once")];
        assert_eq!(allowed_once(&offered), Some("once"));
        assert_eq!(allowed_once(&[opt("always", "allow_always"), opt("no", "reject_once")]), None, "never for always");
        assert_eq!(allowed_once(&[]), None);
        assert_eq!(allowed_once(&offered), allowed_once(&offered), "replay");
    }

    /// Goal: a turn on a computer with no Antigravity says how to sign in
    /// there, and the bridge's memory of an agent sits beside its
    /// conversations.
    #[test]
    fn its_words_and_its_memory() {
        assert!(NOT_INSTALLED.contains("agy login --no-browser"), "says what to do");
        assert_eq!(memory_dir(&config_dir(Path::new("/data/hermes")), "rowan--k3x9"), PathBuf::from("/data/hermes/.gemini/fragment-memory/rowan--k3x9"));
    }
}
