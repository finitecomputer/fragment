//! The `codex` runtime: Codex, the person's own unmodified `codex`, signed
//! in with their own ChatGPT plan (docs/bridge.md, "The Codex runtime"),
//! on the coding agents' shared core (`cli`). The bridge drives it over its
//! app server (`codex app-server`: JSON-RPC, a message a line), as OpenAI's
//! own editors do, and never sits between it and OpenAI: no proxy, no base
//! URL, no key, and no `OPENAI_*` or `CODEX_*` setting of anyone's reaches
//! it.
//!
//! - **A session per agent and chat**, and per room of a chat: a Codex
//!   thread, its id kept by the chat's `/new` count (`THREADS_FILE`, in
//!   Codex's own folder, beside the threads it keeps). A process started for
//!   its first turn resumes it (`thread/resume`), or starts one
//!   (`thread/start`) when there is none or Codex no longer has it, before
//!   it is told the turn; any other refusal ends the turn, saying to send
//!   `/new`.
//! - **A turn** is one `turn/start`: each agent message is a reply part,
//!   its words stream as drafts, each tool item is a call as it starts and
//!   a step as it completes, and `turn/completed` is its end.
//! - **No technical approvals** (Paul, 2026-10-14): it runs with approvals
//!   off and no sandbox (`approvalPolicy: never`, `danger-full-access`: the
//!   computer is the agent's own). A question it asks its person
//!   (`item/tool/requestUserInput`) is cards; anything else it asks of its
//!   client is declined.
//! - **Stop** is its own `turn/interrupt`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

use super::cli::{self, as_person, keep, place, uncut, write, CliConfig, Group, Kept, Proc, SignIn, ToSession, Turn, Wire, Words};
use super::{Agent, ClaudeSettings, Event, MenuItem, Runtime, RuntimeFuture, RuntimeIo};
use crate::records::{self, Call, Category, Outcome, PromptOption, Step, ToolEvidence, ToolStatus};

/// The runtime's name, as an agent's `agent.json` names it.
pub const NAME: &str = "codex";

/// Its configuration: the coding agents' own (`cli::CliConfig`), its
/// `config_dir` Codex's `CODEX_HOME` (`config_dir`), and its `model` its
/// threads' (none: the account's own default).
pub type CodexConfig = CliConfig;

pub struct Codex {
    pub config: CodexConfig,
}

impl Runtime for Codex {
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
        let wire = CodexWire { threads: Mutex::new(Kept::load(&self.config.config_dir, THREADS_FILE)) };
        Box::pin(cli::run(wire, self.config, io))
    }
}

/// The person's `CODEX_HOME` in their home (`CodexConfig::config_dir`).
pub fn config_dir(home: &Path) -> PathBuf {
    home.join(".codex")
}

/// Where the bridge keeps what it last handed an agent (`Runtime::memory`):
/// beside the threads Codex keeps, in its own folder, so a loss of that
/// folder takes both, and the turn after is told the chat.
pub fn memory_dir(config_dir: &Path, agent: &str) -> PathBuf {
    config_dir.join("fragment-memory").join(agent)
}

/// Each session's thread, by `agent|chat|count`, in `CODEX_HOME`.
pub const THREADS_FILE: &str = "fragment-threads.json";

/// What a turn of an agent says when its computer has no Codex: what its
/// person does about it, in a terminal of the computer.
pub const NOT_INSTALLED: &str = "Codex isn't installed on this computer yet. Install it in a terminal on one of your agents' desktops, then sign in there with `codex login --device-auth`";

/// OpenAI's own installer, as its setup page gives it: Codex alone, in
/// its home, with no Node, asking nothing (Paul, 2026-12-16: the person
/// installs it, as Claude Code; this runs only when they press Install).
pub const INSTALLER: &str = "curl -fsSL https://chatgpt.com/codex/install.sh | CODEX_NON_INTERACTIVE=1 sh";

pub const INSTALL_ASK: &str = "Codex isn't installed on your computer yet. Install it? It's OpenAI's own installer, and takes about a minute.";
pub const INSTALLED_READY: &str = "Codex is installed. What would you like me to do?";
pub const NOT_NOW: &str = "Okay, not now. Ask me anything when you'd like to install Codex.";

/// The sign-in's cards, as Claude Code's (FIN-353): each try's id on the
/// turn (`sign-in-<n>`), and its one option, the address its person's
/// browser ended on, answered on the computer alone
/// (`PromptOption::computer`: docs/bridge.md, "An answer for the
/// computer"), never in a record.
pub const SIGN_IN_CARD: &str = "sign-in";
pub const SIGN_IN_OPTION: &str = "address";
/// A sign-in takes at most this many addresses before it gives up.
pub const SIGN_IN_TRIES_MAX: u32 = 3;
/// Its app server says its sign-in's address, its login answers an
/// address, and `codex login status` answers, each within this long.
pub const SIGN_IN_SAYS_MS: u64 = 30_000;
/// A pasted address longer than this is none its login gave.
pub const SIGN_IN_ADDRESS_MAX_BYTES: usize = 8 * 1024;
/// A sign-in its person let expire, or answered otherwise, ends its turn so.
pub const SIGN_IN_ENDED: &str = "The sign-in wasn't finished. Send a message when you're ready to sign in.";
/// A sign-in whose addresses all failed ends its turn so.
pub const SIGN_IN_GAVE_UP: &str = "That address didn't work three times. Send a message to sign in again.";

/// What a sign-in's card says: OpenAI's sign-in (`url`) to open in its
/// person's own browser, and the address it ends on to paste back; `again`
/// once an address didn't work.
pub fn sign_in_ask(url: &str, again: bool) -> String {
    let first = if again { "That address didn't work." } else { "Codex needs you to sign in to your ChatGPT account." };
    format!("{first} [Open the sign-in]({url}) in your own browser. Once you've signed in, it goes to a page that won't load: copy that page's whole address from the address bar, and paste it here.")
}

/// Its app server opens a session's thread within this long as it starts
/// (a resumed one read back from its own folder).
pub const START_MS_MAX: u64 = 30_000;

/// What Codex says of a thread it no longer has, refusing to resume it:
/// the one refusal that starts a new one.
pub const NO_ROLLOUT: &str = "no rollout found";

static WORDS: Words = Words {
    product: "Codex",
    conversations: "Codex",
    config_env: "CODEX_HOME",
    not_installed: NOT_INSTALLED,
    install_ask: INSTALL_ASK,
    installed_ready: INSTALLED_READY,
    not_now: NOT_NOW,
    maker: "OpenAI",
    signed_in: "Signed in to ChatGPT",
};

/// The variables of the bridge's own environment `codex` never gets: any
/// that would change whom it signs in as, where it calls, or what it does
/// (the person's own plan, unmodified), and the bridge's.
fn withheld(name: &str) -> bool {
    name.starts_with("OPENAI_") || name.starts_with("CODEX_") || name.starts_with("BRIDGE_") || name.starts_with("AZURE_OPENAI_")
}

/// Codex's app server wire (`cli::Wire`), and the thread each session's is.
pub struct CodexWire {
    threads: Mutex<Kept>,
}

/// What it keeps of a running app server.
pub struct Live {
    /// Its session's key in `THREADS_FILE`.
    key: String,
    cwd: PathBuf,
    model: Option<String>,
    /// Its thread, open before any turn is told (`Wire::hello`).
    thread: Option<String>,
    /// The thread its session keeps, to resume as it starts.
    resuming: Option<String>,
    /// Its requests' next id, and what each of a turn's asked.
    next: u64,
    asked: HashMap<u64, Asking>,
    /// The running turn's id, once it says it.
    turn: Option<String>,
    /// An interrupt waiting on the running turn's id.
    interrupt: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Asking {
    Turn,
    Other,
}

impl Live {
    fn id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn ask(&mut self, what: Asking) -> u64 {
        let id = self.id();
        self.asked.insert(id, what);
        id
    }
}

/// A request of its, `method` with `params`, asking `what`.
async fn request(p: &mut Proc<Live>, what: Asking, method: &str, params: Value) -> std::io::Result<()> {
    let id = p.wire.ask(what);
    write(&mut p.stdin, &json!({ "id": id, "method": method, "params": params })).await
}

/// Its session's thread, asked for: the one it keeps resumed, else a new
/// one; each with approvals off, no sandbox, and its working folder. Its
/// request's id.
async fn ask_thread(p: &mut Proc<Live>) -> std::io::Result<u64> {
    let mut params = json!({ "cwd": p.wire.cwd, "approvalPolicy": "never", "sandbox": "danger-full-access" });
    if let Some(m) = &p.wire.model {
        params["model"] = json!(m);
    }
    let method = match p.wire.resuming.clone() {
        Some(thread) => {
            params["threadId"] = json!(thread);
            "thread/resume"
        }
        None => "thread/start",
    };
    let id = p.wire.id();
    write(&mut p.stdin, &json!({ "id": id, "method": method, "params": params })).await?;
    Ok(id)
}

/// A turn's message, told on its thread: no interrupt waits on it yet.
async fn start_turn(p: &mut Proc<Live>, message: &str) -> std::io::Result<()> {
    let Some(thread) = p.wire.thread.clone() else { return Err(std::io::Error::other("its conversation isn't open")) };
    p.wire.turn = None;
    p.wire.interrupt = false;
    request(p, Asking::Turn, "turn/start", json!({ "threadId": thread, "input": [{ "type": "text", "text": message, "text_elements": [] }] })).await
}

/// The running turn's interrupt, once its id is known.
async fn send_interrupt(p: &mut Proc<Live>) {
    if let (Some(thread), Some(turn)) = (p.wire.thread.clone(), p.wire.turn.clone()) {
        p.wire.interrupt = false;
        let _ = request(p, Asking::Other, "turn/interrupt", json!({ "threadId": thread, "turnId": turn })).await;
    }
}

/// A response to a request of a turn's: the turn's id (an interrupt
/// waiting on it sent), or why Codex refused the turn (and no interrupt
/// waits on it then).
async fn answered(p: &mut Proc<Live>, v: &Value) -> Option<String> {
    let what = v["id"].as_u64().and_then(|id| p.wire.asked.remove(&id))?;
    let error = v.get("error").map(|e| e["message"].as_str().unwrap_or("an error").to_string());
    match (what, error) {
        (Asking::Turn, None) => {
            p.wire.turn = v["result"]["turn"]["id"].as_str().map(str::to_string);
            if p.wire.interrupt {
                send_interrupt(p).await;
            }
            None
        }
        (Asking::Turn, Some(why)) => {
            p.wire.interrupt = false;
            Some(format!("Codex didn't take the message: {}", records::cut(&why, 300)))
        }
        (Asking::Other, _) => None,
    }
}

impl CodexWire {
    /// Its app server as it starts, before any turn: told who the bridge
    /// is, and its session's thread opened: the one it keeps, resumed, else
    /// a new one (none kept, or Codex no longer has it: `NO_ROLLOUT`). Any
    /// other refusal keeps the thread for the next turn to try, and the turn
    /// says how to start anew. Nothing else it says meanwhile is a turn's (a
    /// request of its, declined). Its requests go as they always went (the
    /// handshake, then the thread, unanswered), so its recordings replay.
    async fn open(&self, p: &mut Proc<Live>) -> Result<(), String> {
        let gone = || "Codex stopped before its conversation opened".to_string();
        let init = p.wire.id();
        write(&mut p.stdin, &json!({ "id": init, "method": "initialize", "params": { "clientInfo": { "name": "fragment", "version": env!("CARGO_PKG_VERSION") } } })).await.map_err(|_| gone())?;
        write(&mut p.stdin, &json!({ "method": "initialized" })).await.map_err(|_| gone())?;
        let mut opening = ask_thread(p).await.map_err(|_| gone())?;
        // bounded by `START_MS_MAX` (`hello`), or its output ending: a line per pass
        while let Some(line) = p.next_line().await {
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            if v.get("method").is_some() {
                if v.get("id").is_some() {
                    requested(None, &v, p, &mpsc::channel(1).0).await;
                }
                continue;
            }
            let error = v.get("error").map(|e| records::cut(e["message"].as_str().unwrap_or("an error"), 300));
            if v["id"] == init {
                if let Some(why) = error {
                    return Err(format!("Codex didn't start: {why}"));
                }
                continue;
            }
            if v["id"] != opening {
                continue;
            }
            match (error, p.wire.resuming.clone()) {
                (None, resumed) => return self.ready(p, &v["result"], resumed.as_deref()),
                (Some(why), Some(thread)) if why.contains(NO_ROLLOUT) => {
                    // Codex no longer has it (its folder restored without it): a new one
                    crate::ev!("codex.resume_missing", { "thread": thread });
                    p.wire.resuming = None;
                    opening = ask_thread(p).await.map_err(|_| gone())?;
                }
                (Some(why), Some(thread)) => {
                    crate::ev!("codex.resume_failed", { "thread": thread, "error": why });
                    return Err(format!("Codex couldn't open this chat's conversation: {why}. Send /new to start a new one."));
                }
                (Some(why), None) => return Err(format!("Codex didn't start a conversation: {why}")),
            }
        }
        Err(gone())
    }

    /// Its thread opened (`result`), kept for its session unless it is the
    /// one it resumed (`resumed`): its turns are told now.
    fn ready(&self, p: &mut Proc<Live>, result: &Value, resumed: Option<&str>) -> Result<(), String> {
        let thread = result["thread"]["id"].as_str().filter(|t| !t.is_empty()).ok_or("Codex opened no conversation")?.to_string();
        if resumed != Some(thread.as_str()) {
            let kept = self.threads.lock().expect("threads").set(&p.wire.key, &thread);
            if let Err(e) = kept {
                crate::ev!("codex.thread_unkept", { "error": e.to_string() });
            }
        }
        crate::ev!("codex.thread", { "thread": thread });
        p.wire.resuming = None;
        p.wire.thread = Some(thread);
        p.started = true;
        Ok(())
    }
}

/// A request of its to the bridge (`id` and `method`): a question for its
/// person is cards on the turn (`turn`); anything else, declined.
async fn requested(t: Option<&mut Turn>, v: &Value, p: &mut Proc<Live>, events: &mpsc::Sender<Event>) {
    let id = v["id"].clone();
    match (v["method"].as_str().unwrap_or(""), t) {
        ("item/tool/requestUserInput", Some(t)) => {
            let questions: Vec<Value> = v["params"]["questions"].as_array().cloned().unwrap_or_default();
            let item = v["params"]["itemId"].as_str().unwrap_or("ask").to_string();
            cli::ask_cards(t, &id.to_string(), &item, Value::Array(questions.clone()), &questions, events).await;
        }
        (m @ ("item/commandExecution/requestApproval" | "item/fileChange/requestApproval"), _) => {
            crate::ev!("codex.declined", { "method": m });
            let _ = write(&mut p.stdin, &json!({ "id": id, "result": { "decision": "decline" } })).await;
        }
        (m @ ("execCommandApproval" | "applyPatchApproval"), _) => {
            crate::ev!("codex.declined", { "method": m });
            let _ = write(&mut p.stdin, &json!({ "id": id, "result": { "decision": "denied" } })).await;
        }
        ("mcpServer/elicitation/request", _) => {
            let _ = write(&mut p.stdin, &json!({ "id": id, "result": { "action": "decline" } })).await;
        }
        (m, _) => {
            crate::ev!("codex.declined", { "method": records::cut(m, 64) });
            let _ = write(&mut p.stdin, &json!({ "id": id, "error": { "code": -32601, "message": "Not available here." } })).await;
        }
    }
}

/// A tool item as a step shows it: its tool's name, what it was called
/// with, and what kind of step it is. None: no tool's (a message, its
/// reasoning, its plan).
fn shown(item: &Value) -> Option<(String, String, Category)> {
    let s = |k: &str| item[k].as_str().unwrap_or("").to_string();
    Some(match item["type"].as_str().unwrap_or("") {
        "commandExecution" => {
            let action = &item["commandActions"][0];
            let said = action["command"].as_str().map(str::to_string).unwrap_or_else(|| s("command"));
            let category = match action["type"].as_str().unwrap_or("") {
                "read" | "listFiles" | "search" => Category::Read,
                _ => Category::Shell,
            };
            ("shell".into(), records::cut(&said, 400), category)
        }
        "fileChange" => {
            let paths: Vec<&str> = item["changes"].as_array().into_iter().flatten().filter_map(|c| c["path"].as_str()).collect();
            ("apply_patch".into(), records::cut(&paths.join(", "), 400), Category::Write)
        }
        "mcpToolCall" => (format!("{}.{}", s("server"), s("tool")), records::cut(&item["arguments"].to_string(), 140), Category::Other),
        "dynamicToolCall" => (s("tool"), records::cut(&item["arguments"].to_string(), 140), Category::Other),
        "webSearch" => ("web_search".into(), s("query"), Category::Web),
        "imageView" => ("view_image".into(), s("path"), Category::Read),
        "collabAgentToolCall" => (s("tool"), records::cut(&item["receiverThreadIds"].to_string(), 140), Category::Delegate),
        _ => return None,
    })
}

/// One line of the app server's, for its running turn: what it means to
/// the bridge, sent; true once the turn ended.
async fn on_turn(t: &mut Turn, v: &Value, p: &mut Proc<Live>, events: &mpsc::Sender<Event>) -> bool {
    let params = &v["params"];
    match v["method"].as_str().unwrap_or("") {
        "turn/started" => {
            p.wire.turn = params["turn"]["id"].as_str().map(str::to_string);
            if p.wire.interrupt {
                send_interrupt(p).await;
            }
        }
        "item/agentMessage/delta" => {
            t.draft.push_str(params["delta"].as_str().unwrap_or(""));
            t.draft_due = true;
            if let Some(text) = cli::due_draft(t, Instant::now()) {
                let _ = events.send(Event::Draft { turn: t.id.clone(), text }).await;
            }
        }
        "item/started" => {
            let item = &params["item"];
            if item["type"] == "agentMessage" {
                t.draft.clear();
                t.draft_due = false;
            } else if let Some((tool, args, category)) = shown(item) {
                called(t, item, tool, args, category, params["turnId"].as_str().unwrap_or(""), events).await;
            }
        }
        "item/completed" => {
            let item = &params["item"];
            if item["type"] == "agentMessage" {
                let text = item["text"].as_str().unwrap_or("").to_string();
                t.draft.clear();
                t.draft_due = false;
                if !text.trim().is_empty() {
                    let _ = events.send(Event::Reply { turn: t.id.clone(), part: t.part, text }).await;
                    t.part += 1;
                }
            } else if let Some((tool, args, category)) = shown(item) {
                let id = item["id"].as_str().unwrap_or("").to_string();
                if !t.calls.contains_key(&id) {
                    // said only done: its call, then its step
                    called(t, item, tool, args, category, params["turnId"].as_str().unwrap_or(""), events).await;
                }
                let Some((name, (args, category), at, response)) = t.calls.remove(&id) else { return false };
                let failed = failed(item);
                let status = if failed && t.stopping { ToolStatus::Cancelled } else if failed { ToolStatus::Failed } else { ToolStatus::Completed };
                let step = Step { tool: name, args, ok: !failed, excerpt: String::new(), category, evidence: Some(ToolEvidence { tool_call_id: id, status, duration_ms: u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX), response: records::valid_post_id(&response).then_some(response) }) };
                let _ = events.send(Event::Step { turn: t.id.clone(), step }).await;
            }
        }
        "turn/completed" => {
            p.wire.turn = None;
            let turn = &params["turn"];
            let outcome = match turn["status"].as_str().unwrap_or("") {
                _ if t.stopping => Outcome::Stopped,
                "completed" => Outcome::Idle,
                "interrupted" => Outcome::Stopped,
                _ => Outcome::Error(match turn["error"]["message"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    Some(s) => records::cut(s, 300),
                    None => format!("Codex ended the turn: {}", turn["status"].as_str().unwrap_or("an error")),
                }),
            };
            let _ = events.send(Event::End { turn: t.id.clone(), outcome }).await;
            return true;
        }
        _ => {}
    }
    false
}

/// Whether a completed tool item failed: it says so (its status there and
/// not completed, or a command's exit code not 0); one that says neither
/// (a kind with no status) completed.
fn failed(item: &Value) -> bool {
    item["status"].as_str().is_some_and(|st| st != "completed") || item["exitCode"].as_i64().is_some_and(|c| c != 0)
}

/// A tool item started: its call, placed among its turn's (Codex says no
/// model response of its own: the turn is the response).
async fn called(t: &mut Turn, item: &Value, tool: String, args: String, category: Category, response: &str, events: &mpsc::Sender<Event>) {
    let id = item["id"].as_str().unwrap_or("").to_string();
    if t.calls.contains_key(&id) {
        return;
    }
    let position = place(&mut t.said, response);
    if records::valid_post_id(response) && records::valid_post_id(&id) {
        let call = Call { response: response.to_string(), position, tool_call_id: id.clone(), tool: tool.clone(), args: args.clone(), category };
        let _ = events.send(Event::Called { turn: t.id.clone(), call }).await;
    }
    t.calls.insert(id, (tool, (args, category), Instant::now(), response.to_string()));
}

impl Wire for CodexWire {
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

    /// Its key of the chat's count, resumed when it keeps a thread for it.
    fn session(&self, _cfg: &CliConfig, _cwd: &Path, agent: &str, chat: &str, generation: u64) -> (String, bool) {
        let key = format!("{agent}|{chat}|{generation}");
        let resume = self.threads.lock().expect("threads").of.contains_key(&key);
        (key, resume)
    }

    /// Its model: the runtime's (`BRIDGE_CODEX_MODEL`), else the account's
    /// own default; its own effort.
    fn flags(&self, cfg: &CliConfig, _agent: &Agent) -> ClaudeSettings {
        ClaudeSettings { model: cfg.model.clone(), effort: None }
    }

    fn prepare(&self, cwd: &Path, agent: &Agent, run_as: Option<(u32, u32)>) -> std::io::Result<()> {
        prepare(cwd, agent, run_as)
    }

    fn args(&self, _cfg: &CliConfig, _id: &str, _resume: bool, _flags: &ClaudeSettings) -> Vec<String> {
        vec!["app-server".into()]
    }

    fn opened(&self, cwd: &Path, id: &str, resume: bool, flags: &ClaudeSettings) -> Live {
        let resuming = resume.then(|| self.threads.lock().expect("threads").of.get(id).cloned()).flatten();
        Live { key: id.to_string(), cwd: cwd.to_path_buf(), model: flags.model.clone(), thread: None, resuming, next: 0, asked: HashMap::new(), turn: None, interrupt: false }
    }

    /// Its thread opened, within `START_MS_MAX` (`CodexWire::open`).
    async fn hello(&self, p: &mut Proc<Live>) -> Result<(), String> {
        match tokio::time::timeout(Duration::from_millis(START_MS_MAX), self.open(p)).await {
            Ok(opened) => opened,
            Err(_) => Err(format!("Codex didn't open its conversation within {} seconds", START_MS_MAX / 1000)),
        }
    }

    async fn tell(&self, p: &mut Proc<Live>, message: &str) -> std::io::Result<()> {
        start_turn(p, message).await
    }

    async fn on_line(&self, t: Option<&mut Turn>, v: &Value, p: &mut Proc<Live>, events: &mpsc::Sender<Event>) -> bool {
        if v.get("method").is_none() {
            if let Some(why) = answered(p, v).await {
                // its process is of no use: it ends, and the next turn starts another
                let _ = p.child.start_kill();
                if let Some(t) = t {
                    let outcome = if t.stopping { Outcome::Stopped } else { Outcome::Error(why) };
                    let _ = events.send(Event::End { turn: t.id.clone(), outcome }).await;
                    return true;
                }
            }
            return false;
        }
        if v.get("id").is_some() {
            requested(t, v, p, events).await;
            return false;
        }
        match t {
            Some(t) => on_turn(t, v, p, events).await,
            None => false,
        }
    }

    async fn interrupt(&self, p: &mut Proc<Live>, _n: u64) {
        if p.wire.turn.is_some() {
            send_interrupt(p).await;
        } else {
            p.wire.interrupt = true;
        }
    }

    async fn drained(&self, p: &mut Proc<Live>, v: &Value) -> bool {
        if v.get("method").is_none() {
            // the turn let go of never began, if Codex refused it
            return answered(p, v).await.is_some();
        }
        if v.get("id").is_some() {
            requested(None, v, p, &mpsc::channel(1).0).await;
            return false;
        }
        if v["method"] == "turn/started" {
            p.wire.turn = v["params"]["turn"]["id"].as_str().map(str::to_string);
            if p.wire.interrupt {
                send_interrupt(p).await;
            }
        }
        v["method"] == "turn/completed"
    }

    async fn answer(&self, t: &mut Turn, p: &mut Proc<Live>, prompt: &str, option: Option<String>, words: Option<String>) {
        let Some(asked) = cli::answered(t, prompt, option, words) else { return };
        let (Ok(a) | Err(a)) = &asked;
        let id: Value = serde_json::from_str(&a.request).unwrap_or(Value::Null);
        match asked {
            Err(_) => {
                let _ = write(&mut p.stdin, &json!({ "id": id, "error": { "code": -32000, "message": "No one answered in time." } })).await;
            }
            Ok(a) => {
                let answers: serde_json::Map<String, Value> = a.input.as_array().into_iter().flatten().zip(&a.cards).map(|(q, c)| (q["id"].as_str().unwrap_or("").to_string(), json!({ "answers": [c.3.clone().expect("all answered")] }))).collect();
                let _ = write(&mut p.stdin, &json!({ "id": id, "result": { "answers": answers } })).await;
            }
        }
    }

    /// Whether it is signed in: `codex login status`, as its person.
    async fn signed_in(&self, cfg: &CliConfig) -> bool {
        let mut c = as_person(self, cfg, &cfg.bin);
        c.args(["login", "status"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
        matches!(tokio::time::timeout(Duration::from_millis(SIGN_IN_SAYS_MS), c.status()).await, Ok(Ok(s)) if s.success())
    }

    async fn sign_in(&self, cfg: &CliConfig, turn: &str, rx: &mut mpsc::Receiver<ToSession>, events: &mpsc::Sender<Event>) -> SignIn {
        sign_in(self, cfg, turn, rx, events).await
    }

    /// Its version: the last word `codex --version` says (`codex-cli 0.177.3`).
    fn version(&self, said: &str) -> String {
        said.split_whitespace().last().unwrap_or("").chars().take(32).collect()
    }
}

/// What came of a sign-in's address.
enum Came {
    SignedIn,
    /// Its login refused it as no address of this sign-in's: asked again.
    Invalid,
    Failed(String),
}

/// Its person signs Codex in from the turn's card, with their ChatGPT
/// account, as Claude Code's (FIN-353): its app server starts OpenAI's
/// sign-in in a browser, whose page the card links for its person's own
/// browser on any device. Signed in there, their browser goes back to its
/// login on this computer (`127.0.0.1`), which theirs can't reach: that
/// address goes back on the card, to this computer alone
/// (`SIGN_IN_OPTION`), and to its login here, as their browser would have
/// taken it (`ask_login`), then on to the page its login sends it to, where
/// its login ends. Signed in once its app server says the sign-in
/// completed and `codex login status` agrees; an address its login refuses
/// (another sign-in's) is asked again, at most `SIGN_IN_TRIES_MAX` times.
/// Its verifier never leaves its login (PKCE), no key or token passes the
/// bridge (Codex keeps its own, in `CODEX_HOME`), and the address is never
/// logged or kept. A Stop, a let-go or the card's expiry, at any point
/// (`uncut`), ends it, its process group killed.
async fn sign_in(wire: &CodexWire, cfg: &CliConfig, turn: &str, rx: &mut mpsc::Receiver<ToSession>, events: &mpsc::Sender<Event>) -> SignIn {
    let didnt = |why: String| SignIn::Ended(Outcome::Error(format!("Codex didn't sign in: {why}")));
    let mut c = as_person(wire, cfg, &cfg.bin);
    c.arg("app-server").env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY").env_remove("BROWSER");
    c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).process_group(0).kill_on_drop(true);
    let mut child = match c.spawn() {
        Ok(c) => c,
        Err(e) => return didnt(e.to_string()),
    };
    let _group = Group(child.id());
    let mut stdin = child.stdin.take().expect("piped");
    let mut lines = BufReader::new(child.stdout.take().expect("piped")).lines();
    let started = async {
        write(&mut stdin, &json!({ "id": 1, "method": "initialize", "params": { "clientInfo": { "name": "fragment", "version": env!("CARGO_PKG_VERSION") } } })).await?;
        write(&mut stdin, &json!({ "method": "initialized" })).await?;
        write(&mut stdin, &json!({ "id": 2, "method": "account/login/start", "params": { "type": "chatgpt" } })).await
    };
    if let Err(e) = started.await {
        return didnt(e.to_string());
    }
    // its sign-in's address, or why not
    let said = uncut(turn, rx, async {
        tokio::time::timeout(Duration::from_millis(SIGN_IN_SAYS_MS), async {
            // bounded by its timeout: one line per pass
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                if v["id"] == 2 && v.get("method").is_none() {
                    return Some(v);
                }
            }
            None
        })
        .await
        .ok()
        .flatten()
    })
    .await;
    let v = match said {
        Ok(Some(v)) => v,
        Ok(None) => return didnt("it said no sign-in to open".into()),
        Err(cut) => return cut,
    };
    let r = &v["result"];
    let (Some(url), Some(login)) = (r["authUrl"].as_str(), r["loginId"].as_str()) else {
        return didnt(records::cut(v["error"]["message"].as_str().unwrap_or("it said no sign-in to open"), 300));
    };
    let Some((authority, port)) = callback_of(url) else { return didnt("its sign-in goes back to no address on this computer".into()) };
    crate::ev!("codex.sign_in", { "turn": turn });
    for attempt in 1..=SIGN_IN_TRIES_MAX {
        let prompt = format!("{SIGN_IN_CARD}-{attempt}");
        let options = vec![PromptOption { id: SIGN_IN_OPTION.into(), label: "Paste the address".into(), style: None, words: true, computer: true }];
        let _ = events.send(Event::Prompt { turn: turn.to_string(), prompt: prompt.clone(), text: sign_in_ask(url, attempt > 1), options, ttl_ms: None }).await;
        // its person's address, from their computer (or a Stop, a let-go,
        // the card's expiry, or its login's end first)
        let pasted = loop {
            tokio::select! {
                m = rx.recv() => match m {
                    Some(ToSession::Answer { turn: t, prompt: p, option, words, .. }) if t == turn && p == prompt => match (option.as_deref(), words) {
                        (Some(SIGN_IN_OPTION), Some(address)) => break address,
                        _ => return SignIn::Ended(Outcome::Error(SIGN_IN_ENDED.into())),
                    },
                    Some(ToSession::Stop(t)) if t == turn => return SignIn::Ended(Outcome::Stopped),
                    Some(ToSession::Forget(t)) if t == turn => return SignIn::LetGo,
                    None => return SignIn::LetGo,
                    Some(_) => {}
                },
                line = lines.next_line() => {
                    let Ok(Some(line)) = line else { return didnt("it stopped before the sign-in completed".into()) };
                    if let Some(done) = completed(&line, login) {
                        return match came_of(wire, cfg, done).await {
                            Came::SignedIn => signed(turn),
                            Came::Failed(why) => didnt(why),
                            Came::Invalid => didnt("its login refused it".into()),
                        };
                    }
                }
            }
        };
        let Some(query) = callback_query(&pasted) else {
            crate::ev!("codex.sign_in_invalid", { "turn": turn, "attempt": attempt, "why": "no sign-in's address" });
            continue;
        };
        // what came of it: its login takes it, and says the sign-in
        // completed, or refuses it
        let came = uncut(turn, rx, async {
            tokio::time::timeout(Duration::from_millis(SIGN_IN_SAYS_MS), async {
                match ask_login(&authority, port, &format!("/auth/callback?{query}")).await {
                    Ok((status, _)) if (400..500).contains(&status) => return Came::Invalid,
                    // signed in, it sends the browser on to its own page on
                    // this computer, where its login ends: that page, as the
                    // browser would go on to it (its query no part: the
                    // page asks only for its path)
                    Ok((_, Some(next))) => {
                        if let Some(path) = success_path(&next, port) {
                            let _ = ask_login(&authority, port, path).await;
                        }
                    }
                    Ok(_) => {}
                    Err(e) => return Came::Failed(format!("its sign-in on this computer didn't answer: {e}")),
                }
                // bounded by its timeout, or its output ending: a line per pass
                while let Ok(Some(line)) = lines.next_line().await {
                    if let Some(done) = completed(&line, login) {
                        return came_of(wire, cfg, done).await;
                    }
                }
                Came::Failed("it stopped before the sign-in completed".into())
            })
            .await
            .unwrap_or_else(|_| Came::Failed("it didn't finish the sign-in".into()))
        })
        .await;
        match came {
            Ok(Came::SignedIn) => return signed(turn),
            Ok(Came::Invalid) => crate::ev!("codex.sign_in_invalid", { "turn": turn, "attempt": attempt, "why": "refused" }),
            Ok(Came::Failed(why)) => return didnt(why),
            Err(cut) => return cut,
        }
    }
    SignIn::Ended(Outcome::Error(SIGN_IN_GAVE_UP.into()))
}

fn signed(turn: &str) -> SignIn {
    crate::ev!("codex.signed_in", { "turn": turn });
    SignIn::Done
}

/// Its login's end, if `line` says it (`account/login/completed`, of
/// `login`): signed in, or why not.
fn completed(line: &str, login: &str) -> Option<Result<(), String>> {
    let v: Value = serde_json::from_str(line).ok()?;
    if v["method"] != "account/login/completed" || v["params"]["loginId"].as_str().is_some_and(|l| l != login) {
        return None;
    }
    Some(if v["params"]["success"] == true { Ok(()) } else { Err(records::cut(v["params"]["error"].as_str().unwrap_or("it didn't complete"), 300)) })
}

/// What its login's end came to: signed in once `codex login status`
/// agrees.
async fn came_of(wire: &CodexWire, cfg: &CliConfig, done: Result<(), String>) -> Came {
    match done {
        Ok(()) if wire.signed_in(cfg).await => Came::SignedIn,
        Ok(()) => Came::Failed("it says it isn't signed in".into()),
        Err(why) => Came::Failed(why),
    }
}

/// Where its login waits on this computer for its person's browser, from
/// its sign-in's address (`redirect_uri`, `http://localhost:<port>/auth/callback`):
/// the host their browser names (its `Host`), and its port. None unless
/// it is on this computer.
pub fn callback_of(auth_url: &str) -> Option<(String, u16)> {
    let (_, query) = auth_url.split_once('?')?;
    let uri = unescape(query.split('&').find_map(|kv| kv.strip_prefix("redirect_uri="))?)?;
    let (authority, path) = uri.strip_prefix("http://")?.split_once('/')?;
    let (host, port) = authority.rsplit_once(':')?;
    let port = port.parse::<u16>().ok().filter(|p| *p != 0)?;
    (matches!(host, "localhost" | "127.0.0.1") && path == "auth/callback").then(|| (authority.to_string(), port))
}

/// A query value's `%XX` escapes (and `+`) undone; none if one is no
/// escape. The images' workspace has no URL crate, and this reads one
/// value its own login wrote.
fn unescape(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    // bounded by its length: a byte or an escape per pass
    while i < b.len() {
        match b[i] {
            b'%' => {
                let hex = b.get(i + 1..i + 3).filter(|h| h.iter().all(u8::is_ascii_hexdigit))?;
                out.push(u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// What of a pasted address its login takes: the query of the address its
/// person's browser ended on (`…/auth/callback?code=…&state=…`), as their
/// browser would send it. None unless it holds a code and a state, in an
/// address's characters alone, within `SIGN_IN_ADDRESS_MAX_BYTES`.
pub fn callback_query(pasted: &str) -> Option<&str> {
    let pasted = pasted.trim();
    if pasted.len() > SIGN_IN_ADDRESS_MAX_BYTES {
        return None;
    }
    let (_, rest) = pasted.split_once("/auth/callback?")?;
    let query = rest.split('#').next().unwrap_or("");
    if query.is_empty() || !query.bytes().all(|b| b.is_ascii_graphic()) {
        return None;
    }
    let has = |k: &str| query.split('&').any(|kv| kv.split_once('=').is_some_and(|(n, v)| n == k && !v.is_empty()));
    (has("code") && has("state")).then_some(query)
}

/// The page its login sends its person's browser on to (`next`, its
/// `Location`), if one of its own on this computer (`port`): its path,
/// with no query.
pub fn success_path(next: &str, port: u16) -> Option<&str> {
    let rest = ["http://127.0.0.1", "http://localhost"].iter().find_map(|h| next.strip_prefix(h)?.strip_prefix(':')?.strip_prefix(port.to_string().as_str()))?;
    let path = rest.split(['?', '#']).next().unwrap_or("");
    (path.starts_with('/') && path.len() <= 256 && path.bytes().all(|b| b.is_ascii_graphic())).then_some(path)
}

/// One request of its person's browser's, made to its login on this
/// computer as their browser would make it (`GET target`, named by their
/// `Host`): the status it answered, and where it sends the browser next
/// (its `Location`), if anywhere. Of its answer, its head alone is read.
async fn ask_login(authority: &str, port: u16, target: &str) -> std::io::Result<(u16, Option<String>)> {
    let mut s = TcpStream::connect(("127.0.0.1", port)).await?;
    s.write_all(format!("GET {target} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n").as_bytes()).await?;
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    // bounded by its head's bound, or its answer's end
    while !head.windows(4).any(|w| w == b"\r\n\r\n") && head.len() < LOGIN_HEAD_MAX_BYTES {
        let n = s.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        head.extend_from_slice(&buf[..n]);
    }
    let head = String::from_utf8_lossy(&head);
    let status = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).ok_or_else(|| std::io::Error::other("it gave no status"))?;
    let next = head.lines().skip(1).take_while(|l| !l.is_empty()).find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case("location")).map(|(_, v)| v.trim().to_string()));
    Ok((status, next))
}

/// The most of its login's answer's head read: its success page's address
/// carries its sign-in's id token.
const LOGIN_HEAD_MAX_BYTES: usize = 32 * 1024;

/// What of `SOUL.md` its `AGENTS.md` carries, at most: well within the
/// project instructions Codex reads (32 KiB by default).
pub const SOUL_MAX_BYTES: usize = 16 * 1024;

/// The agent's `AGENTS.md`, which Codex reads in its working folder as a
/// conversation starts: who it is, the `fragment` CLI that acts as it, and
/// its soul (`soul`: its `SOUL.md`, none if it has none), carried whole,
/// as Claude Code's `@SOUL.md` imports it (Codex imports no file, and a
/// read of it would be a step of every conversation's first turn).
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
         Your computer writes this file again when it changes. Keep your own notes in `NOTES.md` in this folder, and read them when you need them. Your agent fragment keeps them and `SOUL.md`, so they outlast this computer.\n\n\
         # Who you are and your job\n\n\
         This is your `SOUL.md`, in this folder, which your owner edits too.\n\n\
         {soul}\n",
        name = agent.name,
        fragment = agent.fragment,
        owner = agent.owner,
    )
}

/// The agent's working directory, made ready for its `codex`: its own
/// (`run_as`'s), with its `AGENTS.md` as it is now (its soul as it is now).
pub fn prepare(cwd: &Path, agent: &Agent, run_as: Option<(u32, u32)>) -> std::io::Result<()> {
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

    /// Goal: nothing that would change whom `codex` signs in as, where it
    /// calls, or what it does reaches it; the bridge's own settings neither.
    #[test]
    fn what_codex_never_gets() {
        for n in ["OPENAI_API_KEY", "OPENAI_BASE_URL", "CODEX_HOME", "CODEX_API_KEY", "BRIDGE_RELAY_SECRET_FILE", "AZURE_OPENAI_API_KEY"] {
            assert!(withheld(n), "{n}");
        }
        for n in ["PATH", "HOME", "ANTHROPIC_API_KEY", "FRAGMENT_API"] {
            assert!(!withheld(n), "{n}");
        }
    }

    /// Goal: each tool item shows as the step it is; a message, its
    /// reasoning and its plan are none.
    #[test]
    fn a_tool_item_as_a_step() {
        let run = json!({ "type": "commandExecution", "command": "/usr/bin/bash -lc 'echo hi'", "commandActions": [{ "type": "unknown", "command": "echo hi" }] });
        assert_eq!(shown(&run), Some(("shell".into(), "echo hi".into(), Category::Shell)));
        let read = json!({ "type": "commandExecution", "command": "/usr/bin/bash -lc 'cat a'", "commandActions": [{ "type": "read", "command": "cat a", "name": "a", "path": "a" }] });
        assert_eq!(shown(&read).map(|s| s.2), Some(Category::Read));
        let edit = json!({ "type": "fileChange", "changes": [{ "path": "/a/b.rs", "kind": { "type": "update" }, "diff": "" }, { "path": "/a/c.rs" }] });
        assert_eq!(shown(&edit), Some(("apply_patch".into(), "/a/b.rs, /a/c.rs".into(), Category::Write)));
        assert_eq!(shown(&json!({ "type": "webSearch", "query": "rust" })).map(|s| s.2), Some(Category::Web));
        for none in ["agentMessage", "reasoning", "plan", "userMessage", "contextCompaction"] {
            assert_eq!(shown(&json!({ "type": none })), None, "{none}");
        }
    }

    /// Goal: a completed item failed only when it says so; one with no
    /// status (a web search's) completed.
    #[test]
    fn an_item_failed_only_when_it_says_so() {
        assert!(!failed(&json!({ "type": "commandExecution", "status": "completed", "exitCode": 0 })));
        assert!(!failed(&json!({ "type": "webSearch", "query": "rust" })), "no status: completed");
        assert!(failed(&json!({ "type": "commandExecution", "status": "failed", "exitCode": null })));
        assert!(failed(&json!({ "type": "commandExecution", "status": "completed", "exitCode": 2 })));
        assert!(failed(&json!({ "type": "fileChange", "status": "declined" })));
    }

    /// Goal: where its login waits is read from its sign-in's address, on
    /// this computer alone. Invalid: another host, scheme or path, no port,
    /// or a broken escape is none.
    #[test]
    fn its_login_is_found_from_its_sign_ins_address() {
        let at = |redirect: &str| format!("https://auth.openai.com/oauth/authorize?response_type=code&client_id=app_x&redirect_uri={redirect}&scope=openid%20profile&state=abc");
        assert_eq!(callback_of(&at("http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback")), Some(("localhost:1455".into(), 1455)));
        assert_eq!(callback_of(&at("http%3A%2F%2F127.0.0.1%3A40123%2Fauth%2Fcallback")), Some(("127.0.0.1:40123".into(), 40123)));
        for invalid in ["http%3A%2F%2Fevil.example%3A1455%2Fauth%2Fcallback", "https%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback", "http%3A%2F%2Flocalhost%2Fauth%2Fcallback", "http%3A%2F%2Flocalhost%3A0%2Fauth%2Fcallback", "http%3A%2F%2Flocalhost%3A1455%2Fother", "http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback%ZZ"] {
            assert_eq!(callback_of(&at(invalid)), None, "{invalid}");
        }
        assert_eq!(callback_of("https://auth.openai.com/oauth/authorize?state=abc"), None, "no redirect");
        assert_eq!(unescape("a%20b+c%2F"), Some("a b c/".into()));
        assert_eq!(unescape("%+1"), None, "no escape");
    }

    /// Goal: signed in, its login's own page on this computer is followed
    /// by its path alone (its id token no part). Invalid: another host or
    /// port, or no path.
    #[test]
    fn its_logins_own_page_is_followed_by_its_path() {
        assert_eq!(success_path("http://127.0.0.1:1455/success?id_token=eyJ.a.b&needs_setup=false", 1455), Some("/success"));
        assert_eq!(success_path("http://localhost:1455/success", 1455), Some("/success"));
        for invalid in ["http://127.0.0.1:1456/success", "http://127.0.0.1:14550/success", "https://chatgpt.com/codex?source=login", "http://evil.example:1455/success", "http://127.0.0.1:1455", "/success"] {
            assert_eq!(success_path(invalid, 1455), None, "{invalid}");
        }
    }

    /// Goal: of what its person pastes, its login gets the query of the
    /// address their browser ended on, and nothing else. Invalid: no code
    /// or state, a break or space in it (no header of its own), past its
    /// bound. Replay: the same address, the same query.
    #[test]
    fn a_pasted_address_is_its_query_alone() {
        let address = "http://localhost:1455/auth/callback?code=ac_123&scope=openid+profile&state=xyz";
        assert_eq!(callback_query(address), Some("code=ac_123&scope=openid+profile&state=xyz"));
        assert_eq!(callback_query(&format!("  {address}#frag \n")), Some("code=ac_123&scope=openid+profile&state=xyz"), "trimmed, its fragment no part");
        assert_eq!(callback_query(address), callback_query(address), "replay");
        for invalid in [
            "",
            "signed in!",
            "http://localhost:1455/auth/callback?state=xyz",
            "http://localhost:1455/auth/callback?code=&state=xyz",
            "http://localhost:1455/auth/callback?code=ac_123",
            "http://localhost:1455/auth/callback?code=ac 123&state=xyz",
            "http://localhost:1455/auth/callback?code=ac_123&state=xyz\r\nHost: evil",
            "http://localhost:1455/success?code=ac_123&state=xyz",
        ] {
            assert_eq!(callback_query(invalid), None, "{invalid:?}");
        }
        let long = format!("{address}&pad={}", "a".repeat(SIGN_IN_ADDRESS_MAX_BYTES));
        assert_eq!(callback_query(&long), None, "past its bound");
        assert!(sign_in_ask("https://x", false).starts_with("Codex needs you") && sign_in_ask("https://x", true).starts_with("That address didn't work."));
    }

    /// Goal: its folder is ready for Codex: an `AGENTS.md` naming it, the
    /// CLI and its soul. Replay: the same agent again writes nothing.
    #[test]
    fn an_agents_folder_names_it_its_soul_and_the_cli() {
        let dir = std::env::temp_dir().join(format!("codex-prepare-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let a = Agent { fragment: "rowan--k3x9".into(), identity: "npub1rowan".into(), name: "Rowan".into(), owner: "npub1paul".into(), credentials: vec![], key: None, runtime: Some("codex".into()), claude: Default::default() };
        let cwd = dir.join("work").join(&a.fragment);
        prepare(&cwd, &a, None).expect("prepared");
        let agents = std::fs::read_to_string(cwd.join("AGENTS.md")).expect("its AGENTS.md");
        for said in ["You are Rowan", "`rowan--k3x9`", "`npub1paul`", "`fragment skill`", "`SOUL.md`", "`NOTES.md`", "Your owner hasn't written it yet."] {
            assert!(agents.contains(said), "{said}: {agents}");
        }
        let long_ago = std::time::UNIX_EPOCH + Duration::from_secs(1);
        std::fs::File::options().write(true).open(cwd.join("AGENTS.md")).and_then(|f| f.set_modified(long_ago)).expect("its time set");
        prepare(&cwd, &a, None).expect("again");
        assert_eq!(std::fs::metadata(cwd.join("AGENTS.md")).and_then(|m| m.modified()).expect("a time"), long_ago, "replay writes nothing");
        assert!(!cwd.join("CLAUDE.md").exists(), "nothing of Claude Code's");
        // its soul, carried whole: written again as it changes
        std::fs::write(cwd.join("SOUL.md"), "You grow tomatoes.\n").expect("its soul");
        prepare(&cwd, &a, None).expect("its soul now");
        let agents = std::fs::read_to_string(cwd.join("AGENTS.md")).expect("again");
        assert!(agents.ends_with("You grow tomatoes.\n") && !agents.contains("hasn't written"), "{agents}");
        // invalid: past its bound, cut, and the rest named
        std::fs::write(cwd.join("SOUL.md"), "a".repeat(SOUL_MAX_BYTES + 10)).expect("a long soul");
        prepare(&cwd, &a, None).expect("cut");
        let agents = std::fs::read_to_string(cwd.join("AGENTS.md")).expect("again");
        assert!(agents.contains("(The rest is in `SOUL.md`.)") && agents.len() < SOUL_MAX_BYTES + 2048, "{}", agents.len());
        assert!(NOT_INSTALLED.contains("codex login --device-auth"), "says what to do");
        assert_eq!(memory_dir(&config_dir(Path::new("/data/hermes")), "rowan--k3x9"), PathBuf::from("/data/hermes/.codex/fragment-memory/rowan--k3x9"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
