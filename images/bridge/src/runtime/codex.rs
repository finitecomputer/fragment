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
//!   (`thread/start`) when there is none or Codex no longer has it.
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
use tokio::io::{AsyncBufReadExt, BufReader};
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
/// its home, with no Node (Paul, 2026-12-16: the person installs it, as
/// Claude Code; this runs only when they press Install).
pub const INSTALLER: &str = "curl -fsSL https://chatgpt.com/codex/install.sh | sh";

pub const INSTALL_ASK: &str = "Codex isn't installed on your computer yet. Install it? It's OpenAI's own installer, and takes about a minute.";
pub const INSTALLED_READY: &str = "Codex is installed. What would you like me to do?";
pub const NOT_NOW: &str = "Okay, not now. Ask me anything when you'd like to install Codex.";

/// The sign-in's card on the turn, and its one option; once its person
/// signed in, it closes as this (`Event::Settled`).
pub const SIGN_IN_CARD: &str = "sign-in";
pub const SIGN_IN_CANCEL: &str = "cancel";
pub const SIGN_IN_DONE: &str = "signed-in";
/// Its app server says its device code within this long; `codex login
/// status` answers within it too.
pub const SIGN_IN_SAYS_MS: u64 = 30_000;
/// A device code lasts 15 minutes (OpenAI's); the sign-in waits no longer.
pub const SIGN_IN_MS_MAX: u64 = 16 * 60_000;
/// A sign-in its person cancelled, or let expire, ends its turn so.
pub const SIGN_IN_ENDED: &str = "The sign-in wasn't finished. Send a message when you're ready to sign in.";

/// What a sign-in's card says: OpenAI's device sign-in (`url`) to open in
/// its person's own browser, the code to enter there, and what to do if
/// their ChatGPT has device codes off.
pub fn sign_in_ask(url: &str, code: &str) -> String {
    format!("Codex needs you to sign in to your ChatGPT account. [Open the sign-in]({url}) in your own browser and enter the code **{code}**. If it says device codes are off, turn on device code sign-in for Codex in ChatGPT's Settings, under Security, then send a message to try again.")
}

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
    /// Its thread, once started or resumed.
    thread: Option<String>,
    /// The thread it was asked to resume, until it answers.
    resuming: Option<String>,
    /// Its requests' next id, and what each one asked.
    next: u64,
    asked: HashMap<u64, Asking>,
    /// What a turn told it before its thread was ready.
    queued: Vec<String>,
    /// The running turn's id, once it says it.
    turn: Option<String>,
    /// An interrupt waiting on the running turn's id.
    interrupt: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Asking {
    Init,
    Thread,
    Turn,
    Other,
}

impl Live {
    fn ask(&mut self, what: Asking) -> u64 {
        self.next += 1;
        self.asked.insert(self.next, what);
        self.next
    }
}

/// A request of its, `method` with `params`, asking `what`.
async fn request(p: &mut Proc<Live>, what: Asking, method: &str, params: Value) {
    let id = p.wire.ask(what);
    let _ = write(&mut p.stdin, &json!({ "id": id, "method": method, "params": params })).await;
}

/// Its session's thread: the one it keeps resumed, else a new one; each
/// with approvals off, no sandbox, and its working folder.
async fn open_thread(p: &mut Proc<Live>) {
    let mut params = json!({ "cwd": p.wire.cwd, "approvalPolicy": "never", "sandbox": "danger-full-access" });
    if let Some(m) = &p.wire.model {
        params["model"] = json!(m);
    }
    match p.wire.resuming.clone() {
        Some(thread) => {
            params["threadId"] = json!(thread);
            request(p, Asking::Thread, "thread/resume", params).await;
        }
        None => request(p, Asking::Thread, "thread/start", params).await,
    }
}

async fn start_turn(p: &mut Proc<Live>, message: &str) {
    let thread = p.wire.thread.clone().expect("a thread");
    p.wire.turn = None;
    request(p, Asking::Turn, "turn/start", json!({ "threadId": thread, "input": [{ "type": "text", "text": message, "text_elements": [] }] })).await;
}

/// The running turn's interrupt, once its id is known.
async fn send_interrupt(p: &mut Proc<Live>) {
    if let (Some(thread), Some(turn)) = (p.wire.thread.clone(), p.wire.turn.clone()) {
        p.wire.interrupt = false;
        request(p, Asking::Other, "turn/interrupt", json!({ "threadId": thread, "turnId": turn })).await;
    }
}

/// What answering a response of its came to.
enum Answered {
    Nothing,
    /// Its thread is ready (`Proc::started`).
    Ready,
    /// It will not run the turn: why.
    Refused(String),
}

impl CodexWire {
    /// A response to a request of the bridge's: its thread ready (kept,
    /// queued turns told), or the turn's id (an interrupt waiting on it
    /// sent), or why not.
    async fn answered(&self, p: &mut Proc<Live>, v: &Value) -> Answered {
        let Some(what) = v["id"].as_u64().and_then(|id| p.wire.asked.remove(&id)) else { return Answered::Nothing };
        let error = v.get("error").map(|e| e["message"].as_str().unwrap_or("an error").to_string());
        match (what, error) {
            (Asking::Thread, None) => {
                let thread = v["result"]["thread"]["id"].as_str().unwrap_or("").to_string();
                if p.wire.resuming.take().as_deref() != Some(thread.as_str()) {
                    let kept = self.threads.lock().expect("threads").set(&p.wire.key, &thread);
                    if let Err(e) = kept {
                        crate::ev!("codex.thread_unkept", { "error": e.to_string() });
                    }
                }
                crate::ev!("codex.thread", { "thread": thread });
                p.wire.thread = Some(thread);
                p.started = true;
                Answered::Ready
            }
            (Asking::Thread, Some(why)) if p.wire.resuming.is_some() => {
                // Codex no longer has it: a new one
                crate::ev!("codex.resume_failed", { "thread": p.wire.resuming, "error": records::cut(&why, 200) });
                p.wire.resuming = None;
                open_thread(p).await;
                Answered::Nothing
            }
            (Asking::Thread, Some(why)) => Answered::Refused(format!("Codex didn't start a conversation: {}", records::cut(&why, 300))),
            (Asking::Turn, None) => {
                p.wire.turn = v["result"]["turn"]["id"].as_str().map(str::to_string);
                if p.wire.interrupt {
                    send_interrupt(p).await;
                }
                Answered::Nothing
            }
            (Asking::Turn, Some(why)) => Answered::Refused(format!("Codex didn't take the message: {}", records::cut(&why, 300))),
            (Asking::Init, Some(why)) => Answered::Refused(format!("Codex didn't start: {}", records::cut(&why, 300))),
            (Asking::Init | Asking::Other, _) => Answered::Nothing,
        }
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
                let failed = item["status"] != "completed" || item["exitCode"].as_i64().is_some_and(|c| c != 0);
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
        Live { key: id.to_string(), cwd: cwd.to_path_buf(), model: flags.model.clone(), thread: None, resuming, next: 0, asked: HashMap::new(), queued: Vec::new(), turn: None, interrupt: false }
    }

    async fn hello(&self, p: &mut Proc<Live>) -> std::io::Result<()> {
        let id = p.wire.ask(Asking::Init);
        write(&mut p.stdin, &json!({ "id": id, "method": "initialize", "params": { "clientInfo": { "name": "fragment", "version": env!("CARGO_PKG_VERSION") } } })).await?;
        write(&mut p.stdin, &json!({ "method": "initialized" })).await?;
        open_thread(p).await;
        Ok(())
    }

    async fn tell(&self, p: &mut Proc<Live>, message: &str) -> std::io::Result<()> {
        if p.wire.thread.is_some() {
            start_turn(p, message).await;
        } else {
            p.wire.queued.push(message.to_string());
        }
        Ok(())
    }

    async fn on_line(&self, t: Option<&mut Turn>, v: &Value, p: &mut Proc<Live>, events: &mpsc::Sender<Event>) -> bool {
        let mut t = t;
        if v.get("method").is_none() {
            match self.answered(p, v).await {
                Answered::Nothing => {}
                Answered::Ready => {
                    if let Some(t) = t.as_mut() {
                        t.message = None;
                        // stopped before its thread was ready: it never began
                        if t.stopping && p.wire.queued.is_empty() {
                            let _ = events.send(Event::End { turn: t.id.clone(), outcome: Outcome::Stopped }).await;
                            return true;
                        }
                    }
                    for m in std::mem::take(&mut p.wire.queued) {
                        start_turn(p, &m).await;
                    }
                }
                Answered::Refused(why) => {
                    // its process is of no use: it ends, and the next turn starts another
                    let _ = p.child.start_kill();
                    p.wire.queued.clear();
                    if let Some(t) = t {
                        let _ = events.send(Event::End { turn: t.id.clone(), outcome: Outcome::Error(why) }).await;
                        return true;
                    }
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
        if p.wire.thread.is_none() {
            // its turn waits on its thread: it never begins
            p.wire.queued.clear();
        } else if p.wire.turn.is_some() {
            send_interrupt(p).await;
        } else {
            p.wire.interrupt = true;
        }
    }

    async fn drained(&self, p: &mut Proc<Live>, v: &Value) -> bool {
        if v.get("method").is_none() {
            return match self.answered(p, v).await {
                // the turn let go of never began
                Answered::Ready => {
                    p.wire.queued.clear();
                    true
                }
                Answered::Refused(_) => true,
                Answered::Nothing => false,
            };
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

/// Its person signs Codex in from the turn's card, with their ChatGPT
/// account: its app server starts a device sign-in, whose page and code the
/// card shows for its person's own browser on any device; signed in once
/// it says the sign-in completed and `codex login status` agrees. No key or
/// token passes the bridge (Codex keeps its own, in `CODEX_HOME`). The card
/// answered (Cancel) or expired, a Stop, a let-go, or the code's expiry
/// ends it, its process group killed.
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
        write(&mut stdin, &json!({ "id": 2, "method": "account/login/start", "params": { "type": "chatgptDeviceCode" } })).await
    };
    if let Err(e) = started.await {
        return didnt(e.to_string());
    }
    // its device code, or why not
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
    let (Some(url), Some(code), Some(login)) = (r["verificationUrl"].as_str(), r["userCode"].as_str(), r["loginId"].as_str()) else {
        return didnt(records::cut(v["error"]["message"].as_str().unwrap_or("it said no sign-in to open"), 300));
    };
    crate::ev!("codex.sign_in", { "turn": turn });
    let prompt = format!("{SIGN_IN_CARD}-1");
    let options = vec![PromptOption { id: SIGN_IN_CANCEL.into(), label: "Cancel".into(), style: None, words: false, computer: false }];
    let _ = events.send(Event::Prompt { turn: turn.to_string(), prompt: prompt.clone(), text: sign_in_ask(url, code), options, ttl_ms: Some(SIGN_IN_MS_MAX) }).await;
    let deadline = tokio::time::sleep(Duration::from_millis(SIGN_IN_MS_MAX));
    tokio::pin!(deadline);
    // bounded by `SIGN_IN_MS_MAX`: one message or line per pass
    loop {
        tokio::select! {
            m = rx.recv() => match m {
                // its login process killed (`Group`), nothing polls the code
                // again, and OpenAI expires it
                Some(ToSession::Answer { turn: t, prompt: p, .. }) if t == turn && p == prompt => return SignIn::Ended(Outcome::Error(SIGN_IN_ENDED.into())),
                Some(ToSession::Stop(t)) if t == turn => return SignIn::Ended(Outcome::Stopped),
                Some(ToSession::Forget(t)) if t == turn => return SignIn::LetGo,
                None => return SignIn::LetGo,
                Some(_) => {}
            },
            line = lines.next_line() => {
                let Ok(Some(line)) = line else { return didnt("it stopped before the sign-in completed".into()) };
                let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                if v["method"] != "account/login/completed" || v["params"]["loginId"].as_str().is_some_and(|l| l != login) {
                    continue;
                }
                if v["params"]["success"] == true && wire.signed_in(cfg).await {
                    crate::ev!("codex.signed_in", { "turn": turn });
                    // its person signed in in their own browser: the card
                    // says so, and waits on no one
                    let _ = events.send(Event::Settled { turn: turn.to_string(), prompt, option: SIGN_IN_DONE.into(), text: "Signed in".into() }).await;
                    return SignIn::Done;
                }
                return didnt(records::cut(v["params"]["error"].as_str().unwrap_or("it didn't complete"), 300));
            }
            _ = &mut deadline => return SignIn::Ended(Outcome::Error(SIGN_IN_ENDED.into())),
        }
    }
}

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
