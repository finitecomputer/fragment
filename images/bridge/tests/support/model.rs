//! A scripted model behind `FRAGMENT_MODEL` (lesson 13: a pure function of
//! the transcript), in OpenAI's chat-completions shape, streamed or not:
//!
//! - the answer is `scripted: <the last user message's text>`;
//! - a last user message asking to `use the terminal`, with no tool result
//!   yet, is answered with a `terminal` tool call (`echo tool-ran` after
//!   `sleep 2`; `use the terminal slowly`: after `sleep 8`; `use the
//!   terminal twice`: `echo first-ran`, then that one), and one saying
//!   `risky` with one Hermes flags (`rm -rf …`); once a tool result is in
//!   the transcript, the answer names it; `run: <command>` runs that, and
//!   `start: <command>` starts it as a background process (Hermes refuses
//!   a foreground `&`), and `notify: <command>` as one whose completion
//!   Hermes brings back as a turn of its own (`notify_on_complete`), each
//!   answer quoting what the tool said; `send:
//!   <command>` runs that, and its answer sends the file the command names
//!   (`made=<path>` in what it printed) as Hermes' `MEDIA:` tag;
//!   `narrate: <command>` says words first, in the same response as its
//!   call (`NARRATED`, a mid-turn answer well past 300 characters, streamed
//!   before the call as a model streams it), then runs that command;
//! - `browse: <url>` is a `browser_exec` call that opens it (Hermes'
//!   browser tool since v0.23: Python against its helpers), `inspect
//!   browser: <js>` one that prints that expression's value on the page
//!   it shows, `look at your screen` a `computer_use` capture, `desk: <json>` a `computer_use` call with
//!   those arguments, `write: <path>` a `write_file` of one line
//!   there, and `code: <python>` an `execute_code` of that line (each
//!   through Hermes' `tool_call` bridge when it defers the tool); their
//!   answers quote what the tool said;
//! - `dm: <teammate>: <message>` is a `message_agent` call (Hermes' Bot
//!   Mode, in a Bot Chat), and its answer quotes what the tool said; a
//!   teammate's reply carried back to it (a message holding another
//!   bot's `scripted: …` answer to a `Message from …`, not as its start: a
//!   delivery's completion) is answered `scripted: relayed: <that reply>`;
//!   a teammate's message saying `dm back` is answered by a
//!   `message_agent` to that teammate (`pong from <its first line>`) before
//!   the reply; and a message telling it to `end this turn with exactly
//!   [SILENT]` is answered `[SILENT]`, Hermes' silence marker;
//! - `ask: <teammate>: <question>` is a `fragment_ask` call (route A: the
//!   image's plugin), and its answer quotes what the tool said; an answer
//!   that came back (`… your question in …`) is said on as it is,
//!   `scripted: passed on: …`, nothing in it acted on (it quotes the
//!   question);
//! - `image: <url>` is answered with that image (`![a cat](<url>)`), as a
//!   model whose tool made one at its provider (FAL) gives it; and the
//!   model's own server serves one at `/generated/<name>.png` (`IMAGE`), as
//!   that provider's CDN would (`slow-<name>`: after `SLOW_IMAGE`);
//! - Hermes' self-improvement review (its prompts start `Review the
//!   conversation above`), where it may save to memory, of a conversation
//!   where a person said `remember this` is answered by a `memory` call
//!   that adds `REMEMBERED` (any other's saves nothing);
//! - of a message with channel context before it (`[Recent channel
//!   messages]\n…\n\n[New message]\n…`, the platform's note after a cut
//!   turn), only the message after `[New message]` is acted on;
//! - `say aloud: <words>` is a `text_to_speech` call that speaks them,
//!   and its answer attaches what the tool made, as its `media_tag` says
//!   it (`[[audio_as_voice]]` where Hermes marks it a voice message);
//! - a last user message saying `stall` is held `STALL_S` before any of
//!   its answer is sent (a model that streams nothing, as Workers AI's
//!   DeepSeek did on 2026-10-09), on any model but the route's `fallback`,
//!   which answers it at once.
//!
//! It records each request's `model`, `x-fragment-agent` and
//! `x-fragment-tier` (a screenshot's description comes as the route's
//! `vision`: Hermes' auxiliary vision), and lists the route's models' ids
//! at `GET /v1/models` as the intercept does (`CHEAP_ID`, `FALLBACK_ID`:
//! the ids the fake API's view names, `ids`).
//!
//! It answers transcriptions too, `POST /v1/audio/transcriptions` in
//! OpenAI's multipart shape, as the route's `whisper` does (decision 9):
//! the text is the words a memo (`memo`, a WAV) says in a chunk of its own,
//! `{"text": …}`. As the intercept does, it refuses one that names no agent,
//! by `x-fragment-agent` or by its key (`Authorization: Bearer
//! agent:<name>`), and records the key, the form's fields and the audio's
//! size. And speech, `POST /v1/audio/speech` in OpenAI's shape (Hermes'
//! `openai` speech, which asks for Opus where its chat's platform wants
//! voice messages): `SPOKEN_OGG` for `opus`, `SPOKEN_MP3` for any other
//! format, each request recorded.

#![allow(dead_code)]

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use http_body_util::BodyExt;
use hyper::body::Incoming;
use hyper::{Request, Response, StatusCode};
use serde_json::{json, Value};
use tokio::sync::watch;

use fragment_bridge::net::{self, Body};

/// The route's models' ids the image reads in its view (`GET
/// /api/computer`'s `models`), as Finite's deployment names them: its two
/// routes on OpenRouter's GLM-5.3 Flash, a fallback on Workers AI's.
pub const CHEAP_ID: &str = "z-ai/glm-5.3-flash";
pub const FALLBACK_ID: &str = "@cf/deepseek-ai/deepseek-v4.1-flash-1017";
/// The cheap route's own fallback (2026-10-24): what its agent's stall
/// falls back to, by its id.
pub const ROUTE_FALLBACK_ID: &str = "deepseek-v4-1-flash";

/// The view's `models` as the cell lists them (FIN-1185): `cheap`, the
/// default, falling back to a model of its own (`ROUTE_FALLBACK_ID`), and
/// `medium`, on the same model, falling back to `FALLBACK_ID`; and beside
/// them the two fixed routes an older image reads, which this image does
/// not.
pub fn ids() -> Value {
    let route = |name: &str, fallback: &str| json!({ "name": name, "private": false, "id": CHEAP_ID, "fallback": fallback, "vision": FALLBACK_ID });
    let older = |fallback: &str| json!({ "private": false, "fallback": fallback, "vision": FALLBACK_ID });
    json!({
        "default": "cheap", "choices": [route("cheap", ROUTE_FALLBACK_ID), route("medium", FALLBACK_ID)],
        "cheap": CHEAP_ID, "medium": CHEAP_ID, "fallback": FALLBACK_ID, "vision": FALLBACK_ID, "routes": { "cheap": older(ROUTE_FALLBACK_ID), "medium": older(FALLBACK_ID) },
    })
}

#[derive(Default, Debug, Clone)]
pub struct Call {
    pub path: String,
    pub model: String,
    pub agent: Option<String>,
    /// Its `x-fragment-tier`: the tier its agent runs on.
    pub tier: Option<String>,
    pub stream: bool,
    /// The request as it came (a failure's detail: what the model was given);
    /// a transcription's, its form's fields but the audio.
    pub body: Value,
    /// Its `authorization`, as it came.
    pub authorization: Option<String>,
    /// When it came, in ms since the epoch (the clock of the image's log).
    pub at: u64,
}

/// A second of silence, as a WAV, that says `words` in a chunk of its own
/// (`said`): a voice memo (the stub's scripted runtime and the Workers AI
/// fake read it the same way).
pub fn memo(words: &str) -> Vec<u8> {
    fragment_bridge::runtime::script::memo(words)
}

/// What a memo says: its `said` chunk, or nothing.
fn said_in(audio: &[u8]) -> Option<String> {
    let at = audio.windows(4).position(|w| w == b"said")?;
    let len = u32::from_le_bytes(audio.get(at + 4..at + 8)?.try_into().ok()?) as usize;
    Some(String::from_utf8_lossy(audio.get(at + 8..at + 8 + len)?).into_owned())
}

/// A multipart form's parts, `(name, bytes)`, read as OpenAI's SDKs write
/// one (test support, not a parser of every form).
fn form_parts(content_type: &str, body: &[u8]) -> Vec<(String, Vec<u8>)> {
    let Some(boundary) = content_type.split("boundary=").nth(1).map(|b| b.trim_matches('"')) else { return vec![] };
    let delimiter = format!("--{boundary}");
    let mut parts = vec![];
    let text = body;
    let mut starts = vec![];
    let d = delimiter.as_bytes();
    let mut i = 0;
    while i + d.len() <= text.len() {
        if &text[i..i + d.len()] == d {
            starts.push(i);
            i += d.len();
        } else {
            i += 1;
        }
    }
    for w in starts.windows(2) {
        let part = &text[w[0] + d.len()..w[1]];
        let part = part.strip_prefix(b"\r\n").unwrap_or(part);
        let part = part.strip_suffix(b"\r\n").unwrap_or(part);
        let Some(split) = part.windows(4).position(|x| x == b"\r\n\r\n") else { continue };
        let head = String::from_utf8_lossy(&part[..split]).into_owned();
        let Some(name) = head.split("name=\"").nth(1).and_then(|n| n.split('"').next()) else { continue };
        parts.push((name.to_string(), part[split + 4..].to_vec()));
    }
    parts
}

/// A transcription, answered as the route's `whisper` answers it.
fn transcription(content_type: &str, body: &[u8], agent: &Option<String>, authorization: &Option<String>) -> (Value, Response<Body>) {
    let parts = form_parts(content_type, body);
    let field = |n: &str| parts.iter().find(|(k, _)| k == n).map(|(_, v)| String::from_utf8_lossy(v).into_owned());
    let audio = parts.iter().find(|(k, _)| k == "file").map(|(_, v)| v.clone()).unwrap_or_default();
    let fields = json!({ "model": field("model"), "language": field("language"), "prompt": field("prompt"), "response_format": field("response_format"), "audio_bytes": audio.len() });
    let keyed = authorization.as_deref().and_then(|a| a.strip_prefix("Bearer agent:"));
    if agent.is_none() && keyed.is_none() {
        return (fields, net::refusal(StatusCode::UNAUTHORIZED, "unauthenticated", "name the agent this call is for"));
    }
    if field("model").as_deref() != Some("whisper") {
        return (fields, net::refusal(StatusCode::BAD_REQUEST, "invalid", "a transcription's model is \"whisper\""));
    }
    let text = said_in(&audio).unwrap_or_else(|| "(no words)".into());
    let answer = match field("response_format").as_deref() {
        Some("text") => Response::builder().status(StatusCode::OK).header("content-type", "text/plain").body(http_body_util::Full::new(bytes::Bytes::from(text))).unwrap(),
        _ => net::json_answer(StatusCode::OK, &json!({ "text": text })),
    };
    (fields, answer)
}

pub struct Model {
    pub addr: SocketAddr,
    pub calls: Arc<Mutex<Vec<Call>>>,
    /// Preflight refusals, separate from dispatched provider calls.
    pub refused: Arc<AtomicUsize>,
    deploying_until: Arc<Mutex<Option<Instant>>>,
    failing: Arc<Mutex<Option<String>>>,
    _stop: watch::Sender<bool>,
}

impl Model {
    pub async fn start(bind: &str) -> Model {
        let listener = tokio::net::TcpListener::bind(bind).await.expect("the model listens");
        let addr = listener.local_addr().unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let refused = Arc::new(AtomicUsize::new(0));
        let deploying_until = Arc::new(Mutex::new(None));
        let failing = Arc::new(Mutex::new(None));
        let (stop, rx) = watch::channel(false);
        let c = calls.clone();
        let r = refused.clone();
        let d = deploying_until.clone();
        let f = failing.clone();
        let handler = move |req: Request<Incoming>, _peer: SocketAddr| {
            let c = c.clone();
            let r = r.clone();
            let d = d.clone();
            let f = f.clone();
            async move { handle(req, c, r, d, f).await }
        };
        tokio::spawn(net::serve(listener, handler, rx));
        Model { addr, calls, refused, deploying_until, failing, _stop: stop }
    }

    pub fn deploying_for(&self, duration: Duration) {
        *self.deploying_until.lock().unwrap() = Some(Instant::now() + duration);
    }

    pub fn fail_model(&self, model: &str) {
        *self.failing.lock().unwrap() = Some(model.into());
    }
}

/// A native child in the delegation gate, excluding the parent's async
/// completion turn (which quotes its goal too).
pub fn delegate_goal(body: &Value) -> bool {
    body["messages"].as_array().and_then(|m| m.iter().rev().find(|m| m["role"] == "user")).is_some_and(|m| {
        let text = text_of(&m["content"]);
        text.contains("run: touch /data/work/juniper--k3x9/delegate-started") && !text.contains("[ASYNC DELEGATION")
    })
}

/// How long `stall` holds a call: well past the image's stale timeout
/// (hermes-boot's `STALE_TIMEOUT_S`, 20 s), so Hermes gives up on it first.
pub const STALL_S: u64 = 120;

/// Whether a call stalls: its last user message says `stall`, and it is
/// not to the route's `fallback` (by its id, or its name).
fn stalls(body: &Value) -> bool {
    let last_user = body["messages"].as_array().and_then(|m| m.iter().rev().find(|m| m["role"] == "user")).map(|m| text_of(&m["content"])).unwrap_or_default();
    // Hermes' review prompts say "install" (and so `stall`): never one of a test's
    last_user.contains("stall") && !last_user.starts_with("Review the conversation above") && body["model"] != FALLBACK_ID && body["model"] != ROUTE_FALLBACK_ID && body["model"] != "fallback"
}

/// What `narrate: <command>` says before its call: a mid-turn answer, well
/// past the 300 characters a step's words were once cut to.
pub fn narrated() -> String {
    let more = "Each part of it I check against what you asked, so the answer you get is one you can use as it is. ".repeat(12);
    format!("scripted: here is what I found so far, before I run it. {}", more.trim_end())
}

/// The terminal calls `prepare the approvals proof` makes before its card,
/// and the id of its effect's call (Publish), which a test counts in the
/// model's calls: a rolled-back `/data` forgets the file it writes.
pub const PREPARE_STEPS: usize = 6;
pub const APPROVAL_EFFECT: &str = "call_approval_effect";

/// What `write: <path>` has Hermes' write_file put there.
pub const WRITTEN: &str = "written by the agent\n";
/// How long the model's server takes to serve `/generated/slow-…png`.
pub const SLOW_IMAGE: Duration = Duration::from_secs(6);

/// The image the model's server serves at `/generated/…png`: a 1×1 PNG,
/// one pixel of the agents' violet.
pub const IMAGE: &[u8] = b"\x89\x50\x4e\x47\x0d\x0a\x1a\x0a\x00\x00\x00\x0d\x49\x48\x44\x52\x00\x00\x00\x01\x00\x00\x00\x01\x08\x06\x00\x00\x00\x1f\x15\xc4\x89\x00\x00\x00\x0d\x49\x44\x41\x54\x78\x9c\x63\x58\xd1\xfd\xea\x3f\x00\x07\x19\x03\x1d\x5b\xc5\x9f\x97\x00\x00\x00\x00\x49\x45\x4e\x44\xae\x42\x60\x82";
/// The speech the model's server says, by the format asked: an Ogg's
/// first page for `opus`, an MP3's head for any other (test bytes, not a
/// recording: Hermes reads only their container's mark).
pub const SPOKEN_OGG: &[u8] = b"OggS\x00\x02\x00\x00\x00\x00\x00\x00\x00\x00OpusHead scripted speech";
pub const SPOKEN_MP3: &[u8] = b"ID3\x04\x00\x00\x00\x00\x00\x00 scripted speech";

/// Speech, answered as OpenAI's `/v1/audio/speech` answers it.
fn speech(body: &Value) -> Response<Body> {
    let (media_type, bytes) = if body["response_format"] == "opus" { ("audio/ogg", SPOKEN_OGG) } else { ("audio/mpeg", SPOKEN_MP3) };
    Response::builder().status(StatusCode::OK).header("content-type", media_type).body(http_body_util::Full::new(bytes::Bytes::from_static(bytes))).unwrap()
}

/// What Hermes' memory review saves (its `memory` tool, `add`).
pub const REMEMBERED: &str = "Paul tests the bridge in Docker.";

fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join(" "),
        _ => String::new(),
    }
}

/// The answer for a transcript: `(text, tool call)` (or calls: an array).
pub fn answer(body: &Value) -> (String, Option<Value>) {
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let last_user = messages.iter().rev().find(|m| m["role"] == "user").map(|m| text_of(&m["content"])).unwrap_or_default();
    let inbound_text = last_user.clone();
    // Hermes renders an inbound's read-only context before the message it
    // comes with (`[Recent channel messages]\n…\n\n[New message]\n[name]
    // text`): the context is reference (the platform's note on a cut turn),
    // the message what it answers. A message joined after a cut request
    // (`[paul] do the risky thing\n\n[paul] good morning`) has no marker,
    // and is answered whole.
    let last_user = match last_user.rsplit_once("[New message]\n") {
        Some((_, message)) => message.to_string(),
        None => last_user,
    };
    let tool_result = messages.iter().rev().take_while(|m| m["role"] != "user").find(|m| m["role"] == "tool").map(|m| text_of(&m["content"]));
    let offered = |name: &str| body["tools"].as_array().is_some_and(|t| t.iter().any(|t| t["function"]["name"] == name));
    let has_terminal = offered("terminal");
    // Use only paths named in the turn: seeing pixels does not tell a
    // model which local file its terminal can copy into an app.
    if last_user.contains("put this image into my app") {
        if tool_result.is_some() {
            return ("scripted: copied both attachments into the app\nMEDIA:/data/work/juniper--k3x9/app/public/logo.png\nMEDIA:/data/work/juniper--k3x9/app/public/guide.pdf".into(), None);
        }
        let path = |mime: &str, legacy: &str| inbound_text.lines().find(|line| line.contains(mime))
            .or_else(|| inbound_text.lines().find(|line| line.contains(legacy) || (mime == "image/png" && line.contains("[Image attached at:"))))
            .and_then(|line| line.split_whitespace().find(|word| word.starts_with('/')))
            .map(|path| path.trim_end_matches(['.', ']']))
            .filter(|path| path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b)));
        let (Some(image), Some(pdf)) = (path("image/png", "image_url:"), path("application/pdf", ".pdf")) else {
            return ("scripted: missing an attachment's local path".into(), None);
        };
        let command = format!("mkdir -p /data/work/juniper--k3x9/app/public && cp -- '{image}' /data/work/juniper--k3x9/app/public/logo.png && cp -- '{pdf}' /data/work/juniper--k3x9/app/public/guide.pdf && sha256sum /data/work/juniper--k3x9/app/public/logo.png /data/work/juniper--k3x9/app/public/guide.pdf");
        return (String::new(), Some(json!({ "index": 0, "id": "call_copy_attachments", "type": "function", "function": { "name": "terminal", "arguments": json!({ "command": command }).to_string() } })));
    }
    // FIN-432's group (docker.rs `a_groups_helpers_end_together`): two
    // tasks of one `group`, a fast one and a slow one; the group's one
    // report is read, never its tasks run again
    if last_user.contains("[ASYNC DELEGATION") && (last_user.contains("group-slow-done") || last_user.contains("venues")) {
        return ("scripted: the group reported".into(), None);
    }
    if last_user.contains("delegate the grouped work") {
        if tool_result.is_some() {
            return ("scripted: grouped delegation dispatched".into(), None);
        }
        let tasks = json!([
            { "goal": "run: touch /data/work/juniper--k3x9/group-fast-done", "group": "venues" },
            { "goal": "run: sleep 20; touch /data/work/juniper--k3x9/group-slow-done", "group": "venues" },
        ]);
        let call = json!({ "index": 0, "id": "call_delegate_group", "type": "function", "function": { "name": "delegate_task", "arguments": json!({ "tasks": tasks, "max_iterations": 5 }).to_string() } });
        return (String::new(), Some(call));
    }
    if last_user.contains("[ASYNC DELEGATION") && last_user.contains("fragment-delegate-complete") {
        return ("scripted: checked the delegated result: fragment-delegate-complete\nMEDIA:/data/work/juniper--k3x9/delegate.txt".into(), None);
    }
    // The delegation gate calls Hermes' actual background tool. Its child
    // holds a terminal tool long enough for the parent's turn to finish.
    if last_user.contains("delegate the gate work") {
        if tool_result.is_some() {
            return ("scripted: delegation dispatched".into(), None);
        }
        if offered("delegate_task") {
            let call = json!({ "index": 0, "id": "call_delegate_gate", "type": "function", "function": { "name": "delegate_task", "arguments": json!({ "tasks": [{ "goal": "run: touch /data/work/juniper--k3x9/delegate-started; sleep 12; touch /data/work/juniper--k3x9/delegate-finished; echo fragment-delegate-complete > /data/work/juniper--k3x9/delegate.txt; cat /data/work/juniper--k3x9/delegate.txt" }], "max_iterations": 5 }).to_string() } });
            return (String::new(), Some(call));
        }
        return ("scripted: delegate_task is not offered".into(), None);
    }
    // P6, as a real turn runs before its card: `prepare the approvals
    // proof` checks the draft in `PREPARE_STEPS` terminal calls, each with
    // its words first, then says its plan at length and asks its card (a
    // clarify, Publish or Keep private). Its effect (`approval-effects`)
    // only for Publish: answered live (the clarify's result), or late (a
    // fresh turn whose message is the answer: cards.rs).
    let results = messages.iter().rev().take_while(|m| m["role"] != "user").filter(|m| m["role"] == "tool").count();
    let effect = || json!({ "index": 0, "id": APPROVAL_EFFECT, "type": "function", "function": { "name": "terminal", "arguments": json!({ "command": "echo published >> /data/work/juniper--k3x9/approval-effects" }).to_string() } });
    if last_user.contains("prepare the approvals proof") && has_terminal {
        if results < PREPARE_STEPS {
            let call = json!({ "index": 0, "id": format!("call_prepare_{results}"), "type": "function", "function": { "name": "terminal", "arguments": json!({ "command": format!("echo checked part {results} of the draft >> /data/work/juniper--k3x9/prepared") }).to_string() } });
            return (format!("Checking part {results} of the draft before I publish anything."), Some(call));
        }
        if results == PREPARE_STEPS {
            let args = json!({ "questions": [{ "question": "Publish the approvals proof?", "choices": ["Publish", "Keep private"] }] });
            let call = json!({ "index": 0, "id": "call_prepare_ask", "type": "function", "function": { "name": "clarify", "arguments": args.to_string() } });
            return (narrated(), Some(call));
        }
        // the clarify's result names every choice offered, and the one chosen
        if results == PREPARE_STEPS + 1 && tool_result.as_deref().unwrap_or("").contains("\"user_response\": \"Publish") {
            return (String::new(), Some(effect()));
        }
        return ("scripted: done with the approvals proof".into(), None);
    }
    // the card's question as Hermes asked it (with its "skip" line), and
    // the option as Hermes labels it ("Publish (Recommended)")
    if let Some(chose) = last_user.split_once("Answer to your earlier question “Publish the approvals proof?").and_then(|(_, rest)| rest.split_once("”: ")).map(|(_, c)| c.trim().to_string()) {
        if tool_result.is_some() {
            return ("scripted: published the approvals proof".into(), None);
        }
        if chose.starts_with("Publish") {
            return (String::new(), Some(effect()));
        }
        return (format!("scripted: kept it private ({chose})"), None);
    }
    // `use the terminal twice`: a quick command, then, at once, one that
    // sleeps 2 s (the second's progress line comes within Hermes' 1.5 s edit
    // interval of the first's, as a real model's quick second call does),
    // then the answer
    if last_user.contains("use the terminal twice") && has_terminal && results < 2 {
        let command = if results == 0 { "echo first-ran" } else { "sleep 2 && echo tool-ran" };
        let call = json!({ "index": 0, "id": format!("call_{}", results + 1), "type": "function", "function": { "name": "terminal", "arguments": json!({ "command": command }).to_string() } });
        return (String::new(), Some(call));
    }
    // `run within <n>s: <command>`: that command, the terminal given its own
    // timeout of n seconds (the call's `timeout`)
    let within = last_user.lines().find_map(|l| {
        let (_, rest) = l.split_once("run within ")?;
        let (secs, command) = rest.split_once("s: ")?;
        Some((secs.trim().parse::<u64>().ok()?, command.trim().to_string()))
    });
    if let (Some((secs, command)), true, None) = (within, has_terminal, &tool_result) {
        let call = json!({ "index": 0, "id": "call_1", "type": "function", "function": { "name": "terminal", "arguments": json!({ "command": command, "timeout": secs }).to_string() } });
        return (String::new(), Some(call));
    }
    // `both: <a> | <b>`: both commands, two calls in the one response
    // (Hermes runs a terminal's one after the other)
    let both = last_user.lines().find_map(|l| l.split_once("both: ").map(|(_, c)| c.to_string()));
    if let (Some(both), true, None) = (both, has_terminal, &tool_result) {
        let calls = both.split(" | ").enumerate().map(|(i, c)| json!({ "index": i, "id": format!("call_{}", i + 1), "type": "function", "function": { "name": "terminal", "arguments": json!({ "command": c.trim() }).to_string() } })).collect();
        return (String::new(), Some(Value::Array(calls)));
    }
    // `reuse: <a> | <b> | …`: each command in a response of its own, every
    // call named `call_0`, as some providers name every response's first
    // call (Hermes renames the later ones, `call_0_d2`, after saying them);
    // then the answer
    let reuse = last_user.lines().find_map(|l| l.split_once("reuse: ").map(|(_, c)| c.to_string()));
    if let (Some(reuse), true) = (reuse, has_terminal) {
        return match reuse.split(" | ").map(str::trim).nth(results) {
            Some(command) => (String::new(), Some(json!({ "index": 0, "id": "call_0", "type": "function", "function": { "name": "terminal", "arguments": json!({ "command": command }).to_string() } }))),
            None => (format!("scripted: ran {results} commands"), None),
        };
    }
    // `run: <command>` on a line of what the user said: that command, and an
    // answer that quotes what it printed
    let run = last_user.lines().find_map(|l| l.split_once("run: ").map(|(_, c)| c.trim().to_string())).filter(|c| !c.is_empty());
    // `start: <command>`: that command as Hermes' background process
    let start = last_user.lines().find_map(|l| l.split_once("start: ").map(|(_, c)| c.trim().to_string())).filter(|c| !c.is_empty());
    // `notify: <command>`: that command as a background process whose
    // completion Hermes brings back to the chat as a turn of its own
    let notify = last_user.lines().find_map(|l| l.split_once("notify: ").map(|(_, c)| c.trim().to_string())).filter(|c| !c.is_empty());
    // `send: <command>`: that command, then the file it names sent
    let send = last_user.lines().find_map(|l| l.split_once("send: ").map(|(_, c)| c.trim().to_string())).filter(|c| !c.is_empty());
    // `narrate: <command>`: words first (`narrated`), in the response that
    // calls the terminal with that command
    let narrate = last_user.lines().find_map(|l| l.split_once("narrate: ").map(|(_, c)| c.trim().to_string())).filter(|c| !c.is_empty());
    // `browse: <url>`: the browser tool goes there; `inspect browser:
    // <js>`: it prints that on the page it shows; `look at your screen`:
    // computer_use captures it. Each answer quotes what its tool said.
    let browse = last_user.lines().find_map(|l| l.split_once("browse: ").map(|(_, u)| u.trim().to_string())).filter(|u| !u.is_empty());
    let inspect_browser = last_user.lines().find_map(|l| l.split_once("inspect browser: ").map(|(_, expression)| expression.trim().to_string())).filter(|s| !s.is_empty());
    let look = last_user.contains("look at your screen");
    // `desk: <json>`: computer_use with those arguments (a scroll, a focus)
    let desk = last_user.lines().find_map(|l| l.split_once("desk: ").and_then(|(_, a)| serde_json::from_str::<Value>(a.trim()).ok())).filter(Value::is_object);
    // `write: <path>`: Hermes' write_file puts `WRITTEN` there
    let write = last_user.lines().find_map(|l| l.split_once("write: ").map(|(_, p)| p.trim().to_string())).filter(|p| !p.is_empty());
    // `code: <python>`: Hermes' execute_code runs that line
    let code = last_user.lines().find_map(|l| l.split_once("code: ").map(|(_, p)| p.trim().to_string())).filter(|p| !p.is_empty());
    // `say aloud: <words>`: Hermes' text_to_speech speaks them
    let aloud = last_user.lines().find_map(|l| l.split_once("say aloud: ").map(|(_, w)| w.trim().to_string())).filter(|w| !w.is_empty());
    // `clarify: <question> | <choice> | …`: Hermes' clarify asks it, with those choices
    let clarify = last_user.lines().find_map(|l| l.split_once("clarify: ").map(|(_, q)| q.split('|').map(|p| p.trim().to_string()).collect::<Vec<_>>())).filter(|q| !q[0].is_empty());
    // `ask: <teammate>: <question>`: the image's fragment_ask asks it
    let ask = last_user.lines().find_map(|l| l.split_once("] ask: ").map(|(_, r)| r).or_else(|| l.strip_prefix("ask: "))).and_then(|rest| rest.split_once(": ")).map(|(t, q)| (t.trim().to_string(), q.trim().to_string())).filter(|(t, q)| !t.is_empty() && !q.is_empty());
    // `dm: <teammate>: <message>`: Bot Mode's message_agent sends it
    let dm = last_user.lines().find_map(|l| l.split_once("dm: ").and_then(|(_, rest)| rest.split_once(": ")).map(|(t, m)| (t.trim().to_string(), m.trim().to_string()))).filter(|(t, m)| !t.is_empty() && !m.is_empty());
    // a teammate's message asking to be messaged back: its handle
    let dm_back = last_user.contains("dm back").then(|| last_user.split_once("Message from ").and_then(|(_, m)| m.split_once("(@")).and_then(|(_, h)| h.split_once(')')).map(|(h, _)| h.to_string())).flatten();
    // a teammate's reply, carried back to the bot that messaged it
    let relayed = last_user.find("scripted: ").filter(|at| *at > 0 && last_user.contains("Message from")).map(|at| {
        let rest = &last_user[at..];
        rest.split(['\n', '"']).next().unwrap_or(rest).trim_end_matches('\\').to_string()
    });
    if let Some(result) = tool_result {
        if aloud.is_some() {
            // what the tool made, attached as its media tag says (a voice
            // message's mark and all)
            let tag = serde_json::from_str::<Value>(&result).ok().and_then(|r| r["media_tag"].as_str().map(str::to_string));
            return (tag.map_or_else(|| format!("scripted: the speech tool said: {result}"), |tag| format!("scripted: spoke\n{tag}")), None);
        }
        if send.is_some() {
            let made: String = result.split_once("made=").map(|(_, rest)| rest.chars().take_while(|c| !c.is_whitespace() && !matches!(c, '"' | '\\' | ',')).collect()).unwrap_or_default();
            return (format!("scripted: sent\nMEDIA:{made}"), None);
        }
        if run.is_some() || start.is_some() || notify.is_some() || narrate.is_some() || browse.is_some() || inspect_browser.is_some() || look || desk.is_some() || write.is_some() || code.is_some() || clarify.is_some() || dm.is_some() || dm_back.is_some() || ask.is_some() {
            return (format!("scripted: the tool said: {}", result.chars().take(4000).collect::<String>()), None);
        }
        let ran = if result.contains("tool-ran") { "the tool ran" } else { "the tool said something else" };
        return (format!("scripted: {ran}"), None);
    }
    if let (Some(command), true) = (narrate.as_deref(), has_terminal) {
        let call = json!({ "index": 0, "id": "call_1", "type": "function", "function": { "name": "terminal", "arguments": json!({ "command": command }).to_string() } });
        return (if last_user.contains("brief narration") { "Let me check that.".into() } else { narrated() }, Some(call));
    }
    // `image: <url>`: an answer with that image, as a model whose tool made
    // one at its provider gives it (a markdown image, which Hermes sends)
    if let Some(url) = last_user.lines().find_map(|l| l.split_once("image: ").map(|(_, u)| u.trim().to_string())).filter(|u| !u.is_empty()) {
        return (format!("scripted: here it is\n\n![a cat]({url})"), None);
    }
    // Hermes' self-improvement review of its memory saves one thing, of a
    // conversation that asked it to remember something (others' reviews
    // save nothing, as before)
    let asked_to_remember = messages.iter().any(|m| m["role"] == "user" && text_of(&m["content"]).contains("remember this"));
    if last_user.starts_with("Review the conversation above") && asked_to_remember && offered("memory") {
        let call = json!({ "index": 0, "id": "call_1", "type": "function", "function": { "name": "memory", "arguments": json!({ "action": "add", "target": "memory", "content": REMEMBERED }).to_string() } });
        return (String::new(), Some(call));
    }
    if last_user.contains("end this turn with exactly [SILENT]") {
        return ("[SILENT]".into(), None);
    }
    // an answer that came back: said on, nothing in it done again
    if let Some(at) = last_user.find("your question in ") {
        let told = &last_user[last_user[..at].rfind(']').map_or(0, |b| b + 1)..];
        return (format!("scripted: passed on: {}", told.trim().chars().take(600).collect::<String>()), None);
    }
    if let Some((target, question)) = ask {
        // a plugin's tool Hermes defers behind its tool_search bridge
        // (listed in tool_search's description, invoked through tool_call)
        let args = json!({ "agent": target, "question": question });
        let behind = offered("tool_call") && body["tools"].as_array().is_some_and(|t| t.iter().any(|t| t["function"]["name"] == "tool_search" && t["function"]["description"].as_str().is_some_and(|d| d.contains("fragment_ask"))));
        let (name, args) = if offered("fragment_ask") {
            ("fragment_ask", args)
        } else if behind {
            ("tool_call", json!({ "calls": [{ "name": "fragment_ask", "arguments": args }] }))
        } else {
            return ("scripted: no fragment_ask among my tools".into(), None);
        };
        return (String::new(), Some(json!({ "index": 0, "id": "call_ask", "type": "function", "function": { "name": name, "arguments": args.to_string() } })));
    }
    if let (Some(handle), true) = (dm_back.as_deref(), offered("message_agent")) {
        let call = json!({ "index": 0, "id": "call_1", "type": "function", "function": { "name": "message_agent", "arguments": json!({ "target": handle, "message": "pong" }).to_string() } });
        return (String::new(), Some(call));
    }
    if let Some(reply) = relayed {
        return (format!("scripted: relayed: {reply}"), None);
    }
    if let Some((target, message)) = dm {
        return if offered("message_agent") {
            let call = json!({ "index": 0, "id": "call_1", "type": "function", "function": { "name": "message_agent", "arguments": json!({ "target": target, "message": message }).to_string() } });
            (String::new(), Some(call))
        } else {
            ("scripted: no message_agent among my tools".into(), None)
        };
    }
    if let (Some(command), true) = (start.as_deref(), has_terminal) {
        let call = json!({ "index": 0, "id": "call_1", "type": "function", "function": { "name": "terminal", "arguments": json!({ "command": command, "background": true }).to_string() } });
        return (String::new(), Some(call));
    }
    if let (Some(command), true) = (notify.as_deref(), has_terminal) {
        let call = json!({ "index": 0, "id": "call_1", "type": "function", "function": { "name": "terminal", "arguments": json!({ "command": command, "background": true, "notify_on_complete": true }).to_string() } });
        return (String::new(), Some(call));
    }
    let command = if let Some(c) = run.as_deref().or(send.as_deref()) {
        Some(c)
    } else if last_user.contains("risky") {
        Some("rm -rf /tmp/fragment-risky && echo tool-ran")
    } else if last_user.contains("use the terminal slowly") {
        Some("sleep 8 && echo tool-ran")
    } else if last_user.contains("use the terminal") {
        Some("sleep 2 && echo tool-ran")
    } else {
        None
    };
    if let (Some(command), true) = (command, has_terminal) {
        let call = json!({ "index": 0, "id": "call_1", "type": "function", "function": { "name": "terminal", "arguments": json!({ "command": command }).to_string() } });
        return (String::new(), Some(call));
    }
    let call = |name: &str, args: Value| json!({ "index": 0, "id": "call_1", "type": "function", "function": { "name": name, "arguments": args.to_string() } });
    // Hermes defers computer_use behind its tool_search bridge: listed in
    // tool_search's description, invoked through tool_call
    let deferred = |name: &str| offered("tool_call") && body["tools"].as_array().is_some_and(|t| t.iter().any(|t| t["function"]["name"] == "tool_search" && t["function"]["description"].as_str().is_some_and(|d| d.contains(name))));
    let look = match (desk, look) {
        (Some(args), _) => Some(args),
        (None, true) => Some(json!({ "action": "capture", "mode": "vision", "app": "screen" })),
        (None, false) => None,
    };
    if let Some(path) = write {
        let args = json!({ "path": path, "content": WRITTEN });
        return if offered("write_file") {
            (String::new(), Some(call("write_file", args)))
        } else if deferred("write_file") {
            (String::new(), Some(call("tool_call", json!({ "calls": [{ "name": "write_file", "arguments": args }] }))))
        } else {
            ("scripted: no write_file among my tools".into(), None)
        };
    }
    if let Some(words) = aloud {
        let args = json!({ "text": words });
        return if offered("text_to_speech") {
            (String::new(), Some(call("text_to_speech", args)))
        } else if deferred("text_to_speech") {
            (String::new(), Some(call("tool_call", json!({ "calls": [{ "name": "text_to_speech", "arguments": args }] }))))
        } else {
            ("scripted: no text_to_speech among my tools".into(), None)
        };
    }
    if let Some(q) = clarify {
        let args = json!({ "questions": [{ "question": q[0], "choices": q[1..] }] });
        return if offered("clarify") { (String::new(), Some(call("clarify", args))) } else { ("scripted: no clarify among my tools".into(), None) };
    }
    if let Some(code) = code {
        let args = json!({ "code": code });
        return if offered("execute_code") {
            (String::new(), Some(call("execute_code", args)))
        } else if deferred("execute_code") {
            (String::new(), Some(call("tool_call", json!({ "calls": [{ "name": "execute_code", "arguments": args }] }))))
        } else {
            ("scripted: no execute_code among my tools".into(), None)
        };
    }
    // Hermes' browser_exec runs Python against its pre-imported helpers
    // (new_tab, wait_for_load, page_info, js), its first line the step's label
    let browser_code = match (&browse, &inspect_browser) {
        (Some(url), _) => Some(format!("# Opening {url}\nnew_tab({})\nwait_for_load()\nprint(page_info())", json!(url))),
        (None, Some(expression)) => Some(format!("# Reading the page\nprint(js({}))", json!(expression))),
        (None, None) => None,
    };
    if let Some(code) = browser_code {
        let args = json!({ "code": code });
        return if offered("browser_exec") {
            (String::new(), Some(call("browser_exec", args)))
        } else if deferred("browser_exec") {
            (String::new(), Some(call("tool_call", json!({ "calls": [{ "name": "browser_exec", "arguments": args }] }))))
        } else {
            ("scripted: no browser_exec among my tools".into(), None)
        };
    }
    match (browse, look) {
        (None, Some(args)) if offered("computer_use") => return (String::new(), Some(call("computer_use", args))),
        (None, Some(args)) if deferred("computer_use") => return (String::new(), Some(call("tool_call", json!({ "calls": [{ "name": "computer_use", "arguments": args }] })))),
        (None, Some(_)) => return ("scripted: no computer_use among my tools".into(), None),
        _ => {}
    }
    // The first line of what the user said: Hermes appends its own notes
    // (a first contact's introduction) after it.
    let said = last_user.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string();
    (format!("scripted: {said}"), None)
}

async fn handle(req: Request<Incoming>, calls: Arc<Mutex<Vec<Call>>>, refused: Arc<AtomicUsize>, deploying_until: Arc<Mutex<Option<Instant>>>, failing: Arc<Mutex<Option<String>>>) -> Response<Body> {
    let path = req.uri().path().to_string();
    let agent = req.headers().get("x-fragment-agent").and_then(|v| v.to_str().ok()).map(str::to_string);
    let tier = req.headers().get("x-fragment-tier").and_then(|v| v.to_str().ok()).map(str::to_string);
    let authorization = req.headers().get("authorization").and_then(|v| v.to_str().ok()).map(str::to_string);
    let content_type = req.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    if path.starts_with("/generated/") && path.ends_with(".png") {
        if path.starts_with("/generated/slow-") {
            tokio::time::sleep(SLOW_IMAGE).await;
        }
        return Response::builder().status(StatusCode::OK).header("content-type", "image/png").body(http_body_util::Full::new(bytes::Bytes::from_static(IMAGE))).unwrap();
    }
    if path.ends_with("/models") {
        // the intercept's list (`Models::listed`): the ids, never the route's names
        let model = |id: &str| json!({ "id": id, "object": "model", "created": 0, "owned_by": "fragment" });
        return net::json_answer(StatusCode::OK, &json!({ "object": "list", "data": [model(CHEAP_ID), model(FALLBACK_ID), model(ROUTE_FALLBACK_ID)] }));
    }
    let body = req.into_body().collect().await.map(|b| b.to_bytes()).unwrap_or_default();
    if path.ends_with("/audio/transcriptions") {
        let (fields, answer) = transcription(&content_type, &body, &agent, &authorization);
        calls.lock().unwrap().push(Call { path, model: fields["model"].as_str().unwrap_or("").into(), agent, tier, stream: false, body: fields, authorization, at: fragment_bridge::log::now_ms() });
        return answer;
    }
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    if path.ends_with("/audio/speech") {
        calls.lock().unwrap().push(Call { path, model: v["model"].as_str().unwrap_or("").into(), agent, tier, stream: false, body: v.clone(), authorization, at: fragment_bridge::log::now_ms() });
        return speech(&v);
    }
    if path.ends_with("/chat/completions") && deploying_until.lock().unwrap().is_some_and(|until| Instant::now() < until) {
        refused.fetch_add(1, Ordering::SeqCst);
        let mut response = net::refusal(StatusCode::SERVICE_UNAVAILABLE, "deploying", "a deploy is going out");
        response.headers_mut().insert("x-fragment-model-not-dispatched", "deploying".parse().unwrap());
        response.headers_mut().insert("x-fragment-release-refused", "previous-release".parse().unwrap());
        return response;
    }
    let stream = v["stream"] == json!(true);
    calls.lock().unwrap().push(Call { path: path.clone(), model: v["model"].as_str().unwrap_or("").into(), agent, tier, stream, body: v.clone(), authorization, at: fragment_bridge::log::now_ms() });
    if !path.ends_with("/chat/completions") {
        return net::refusal(StatusCode::NOT_FOUND, "not_found", "the scripted model answers /v1/chat/completions");
    }
    if failing.lock().unwrap().as_deref().is_some_and(|m| v["model"] == m) {
        return net::refusal(StatusCode::INTERNAL_SERVER_ERROR, "provider_failed", "the scripted model is unavailable");
    }
    if delegate_goal(&v) && matches!(v["model"].as_str(), Some(ROUTE_FALLBACK_ID | "deepseek/deepseek-v4.1-flash")) && v["messages"].as_array().and_then(|m| m.last()).is_some_and(|m| m["role"] == "user") {
        // Think past Fast's stale window: native Deep must keep waiting.
        tokio::time::sleep(Duration::from_secs(25)).await;
    }
    if stalls(&v) {
        // nothing at all, not even the answer's head, until the stall is over
        tokio::time::sleep(std::time::Duration::from_secs(STALL_S)).await;
    }
    let (text, tool) = answer(&v);
    let model = v["model"].as_str().unwrap_or(CHEAP_ID).to_string();
    let usage = json!({ "prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15 });
    let finish = if tool.is_some() { "tool_calls" } else { "stop" };
    // a call, or several (an array of them)
    let calls = match tool {
        Some(Value::Array(calls)) => calls,
        tool => tool.into_iter().collect(),
    };
    if !stream {
        let mut message = json!({ "role": "assistant", "content": if text.is_empty() { Value::Null } else { json!(text) } });
        if !calls.is_empty() {
            let calls: Vec<Value> = calls.into_iter().map(|mut t| { t.as_object_mut().unwrap().remove("index"); t }).collect();
            message["tool_calls"] = json!(calls);
        }
        return net::json_answer(StatusCode::OK, &json!({ "id": "chatcmpl-scripted", "object": "chat.completion", "created": 0, "model": model, "choices": [{ "index": 0, "message": message, "finish_reason": finish }], "usage": usage }));
    }
    let chunk = |delta: Value, finish: Value| json!({ "id": "chatcmpl-scripted", "object": "chat.completion.chunk", "created": 0, "model": model, "choices": [{ "index": 0, "delta": delta, "finish_reason": finish }] });
    let mut sse = String::new();
    sse.push_str(&format!("data: {}\n\n", chunk(json!({ "role": "assistant", "content": "" }), Value::Null)));
    // Its words in a few pieces, so a draft streams; then its call, if any
    // (words before a call, as a model streams them: `narrate:`).
    let chars: Vec<char> = text.chars().collect();
    for piece in chars.chunks(chars.len().div_ceil(3).max(1)) {
        sse.push_str(&format!("data: {}\n\n", chunk(json!({ "content": piece.iter().collect::<String>() }), Value::Null)));
    }
    if !calls.is_empty() {
        sse.push_str(&format!("data: {}\n\n", chunk(json!({ "tool_calls": calls }), Value::Null)));
    }
    let mut last = chunk(json!({}), json!(finish));
    last["usage"] = usage;
    sse.push_str(&format!("data: {last}\n\ndata: [DONE]\n\n"));
    Response::builder().status(StatusCode::OK).header("content-type", "text/event-stream").header("cache-control", "no-cache").body(http_body_util::Full::new(bytes::Bytes::from(sse))).unwrap()
}

#[test]
fn a_memo_is_transcribed_as_the_route_would() {
    let memo = memo("hello from a voice memo");
    let form = |fields: &[(&str, &str)]| {
        let mut b = Vec::new();
        for (k, v) in fields {
            b.extend(format!("--xx\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").as_bytes());
        }
        b.extend(b"--xx\r\nContent-Disposition: form-data; name=\"file\"; filename=\"m.wav\"\r\nContent-Type: audio/wav\r\n\r\n");
        b.extend(&memo);
        b.extend(b"\r\n--xx--\r\n");
        b
    };
    let key = Some("Bearer agent:juniper--k3x9".to_string());
    let (fields, r) = transcription("multipart/form-data; boundary=xx", &form(&[("model", "whisper"), ("response_format", "json")]), &None, &key);
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!((fields["model"].clone(), fields["language"].clone(), fields["audio_bytes"].clone()), (json!("whisper"), Value::Null, json!(memo.len())));
    let (_, r) = transcription("multipart/form-data; boundary=xx", &form(&[("model", "whisper")]), &None, &Some("Bearer fragment-model".into()));
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED, "a placeholder names no agent");
    let (_, r) = transcription("multipart/form-data; boundary=xx", &form(&[("model", "whisper-1")]), &None, &key);
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    assert_eq!(said_in(&memo).as_deref(), Some("hello from a voice memo"));
}

#[test]
fn speech_is_said_and_attached() {
    let tools = json!([{ "type": "function", "function": { "name": "text_to_speech" } }]);
    let (_, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] say aloud: the basil is watered" }], "tools": tools }));
    let call = call.expect("a call");
    assert_eq!((call["function"]["name"].as_str(), call["function"]["arguments"].as_str()), (Some("text_to_speech"), Some(json!({ "text": "the basil is watered" }).to_string().as_str())));
    let made = json!({ "success": true, "file_path": "/t/s.ogg", "media_tag": "[[audio_as_voice]]\nMEDIA:/t/s.ogg", "voice_compatible": true }).to_string();
    let (t, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] say aloud: the basil is watered" }, { "role": "assistant", "tool_calls": [] }, { "role": "tool", "content": made }], "tools": tools }));
    assert_eq!((t.as_str(), call), ("scripted: spoke\n[[audio_as_voice]]\nMEDIA:/t/s.ogg", None));
    let (t, _) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] say aloud: hi" }] }));
    assert_eq!(t, "scripted: no text_to_speech among my tools");
    let format = |f: &str| speech(&json!({ "model": "speech", "input": "hi", "response_format": f })).headers()["content-type"].to_str().unwrap().to_string();
    assert_eq!((format("opus"), format("mp3")), ("audio/ogg".to_string(), "audio/mpeg".to_string()));
}

#[test]
fn answers_are_the_transcripts() {
    let (t, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] hi there" }] }));
    assert_eq!((t.as_str(), call), ("scripted: [paul] hi there", None));
    let tools = json!([{ "type": "function", "function": { "name": "terminal" } }]);
    let (_, call) = answer(&json!({ "messages": [{ "role": "user", "content": "please use the terminal" }], "tools": tools }));
    assert!(call.is_some());
    let (t, call) = answer(&json!({ "messages": [{ "role": "user", "content": "please use the terminal" }, { "role": "assistant", "tool_calls": [] }, { "role": "tool", "content": "tool-ran\n" }], "tools": tools }));
    assert_eq!((t.as_str(), call), ("scripted: the tool ran", None));
    // `reuse:` says each command in a response of its own, each `call_0`
    let reuse = |results: usize| {
        let mut messages = vec![json!({ "role": "user", "content": "[paul] reuse: echo a | echo b" })];
        for _ in 0..results {
            messages.extend([json!({ "role": "assistant", "tool_calls": [] }), json!({ "role": "tool", "content": "a\n" })]);
        }
        answer(&json!({ "messages": messages, "tools": tools }))
    };
    for (results, command) in [(0, "echo a"), (1, "echo b")] {
        let (_, call) = reuse(results);
        let call = call.expect("a call");
        assert_eq!((call["id"].as_str(), call["function"]["arguments"].as_str()), (Some("call_0"), Some(json!({ "command": command }).to_string().as_str())));
    }
    assert_eq!(reuse(2), ("scripted: ran 2 commands".to_string(), None));
    // `run:` runs its command, and the answer quotes what it printed
    let (_, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] run: fragment list --json" }], "tools": tools }));
    assert!(call.is_some_and(|c| c["function"]["arguments"].as_str().unwrap().contains("fragment list --json")));
    let (t, _) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] run: fragment list" }, { "role": "assistant", "tool_calls": [] }, { "role": "tool", "content": "skills--k3x9 (editor)" }], "tools": tools }));
    assert_eq!(t, "scripted: the tool said: skills--k3x9 (editor)");
    // `send:` runs its command, and the answer sends the file it named
    let (_, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] send: echo made=/t/a.txt" }], "tools": tools }));
    assert!(call.is_some_and(|c| c["function"]["arguments"].as_str().unwrap().contains("echo made=/t/a.txt")));
    let (t, _) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] send: echo made=/t/a.txt" }, { "role": "assistant", "tool_calls": [] }, { "role": "tool", "content": "{\"output\": \"made=/t/a.txt\", \"exit_code\": 0}" }], "tools": tools }));
    assert_eq!(t, "scripted: sent\nMEDIA:/t/a.txt");
    // the browser, and computer_use directly or behind Hermes' tool_search
    let browser = json!([{ "type": "function", "function": { "name": "browser_exec" } }]);
    let (_, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] browse: https://example.com" }], "tools": browser }));
    let code = |call: Option<Value>| serde_json::from_str::<Value>(call.unwrap()["function"]["arguments"].as_str().unwrap()).unwrap()["code"].as_str().unwrap().to_string();
    assert_eq!(code(call), "# Opening https://example.com\nnew_tab(\"https://example.com\")\nwait_for_load()\nprint(page_info())");
    let (_, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] inspect browser: navigator.webdriver === false ? 'ordinary' : 'automated'" }], "tools": browser }));
    assert_eq!(code(call), "# Reading the page\nprint(js(\"navigator.webdriver === false ? 'ordinary' : 'automated'\"))");
    let (t, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] browse: https://example.com" }], "tools": tools }));
    assert_eq!((t.as_str(), call), ("scripted: no browser_exec among my tools", None));
    let bridged = json!([{ "type": "function", "function": { "name": "tool_search", "description": "… computer_use: Background desktop control …" } }, { "type": "function", "function": { "name": "tool_call" } }]);
    let (_, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] look at your screen" }], "tools": bridged }));
    let call = call.unwrap();
    assert!(call["function"]["name"] == "tool_call" && call["function"]["arguments"].as_str().unwrap().contains("\"computer_use\""), "{call}");
    let (t, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] look at your screen" }], "tools": tools }));
    assert_eq!((t.as_str(), call), ("scripted: no computer_use among my tools", None));
    // `desk:` is computer_use with its arguments, and the answer quotes it
    let (_, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] desk: {\"action\": \"scroll\", \"direction\": \"down\"}" }], "tools": bridged }));
    let args: Value = serde_json::from_str(call.unwrap()["function"]["arguments"].as_str().unwrap()).unwrap();
    assert_eq!(args, json!({ "calls": [{ "name": "computer_use", "arguments": { "action": "scroll", "direction": "down" } }] }));
    let (t, _) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] desk: {\"action\": \"scroll\"}" }, { "role": "assistant", "tool_calls": [] }, { "role": "tool", "content": "scrolled" }], "tools": bridged }));
    assert_eq!(t, "scripted: the tool said: scrolled");
    // `start:` is a background process, and the answer quotes what it said
    let (_, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] start: chromium about:blank" }], "tools": tools }));
    assert_eq!(call.unwrap()["function"]["arguments"], json!({ "command": "chromium about:blank", "background": true }).to_string());
    let (t, _) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] start: chromium" }, { "role": "assistant", "tool_calls": [] }, { "role": "tool", "content": "{\"session_id\": \"proc_1\"}" }], "tools": tools }));
    assert_eq!(t, "scripted: the tool said: {\"session_id\": \"proc_1\"}");
    // write_file, directly or behind tool_search, and the answer quotes it
    let files = json!([{ "type": "function", "function": { "name": "write_file" } }]);
    let (_, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] write: ~/notes.txt" }], "tools": files }));
    assert_eq!(call.unwrap()["function"]["arguments"], json!({ "path": "~/notes.txt", "content": WRITTEN }).to_string());
    let bridged = json!([{ "type": "function", "function": { "name": "tool_search", "description": "… write_file: Write content …" } }, { "type": "function", "function": { "name": "tool_call" } }]);
    let (_, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] write: ~/notes.txt" }], "tools": bridged }));
    assert!(call.is_some_and(|c| c["function"]["name"] == "tool_call" && c["function"]["arguments"].as_str().unwrap().contains("\"write_file\"")));
    let (t, _) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] write: ~/notes.txt" }, { "role": "assistant", "tool_calls": [] }, { "role": "tool", "content": "{\"path\": \"/h/notes.txt\"}" }], "tools": files }));
    assert_eq!(t, "scripted: the tool said: {\"path\": \"/h/notes.txt\"}");
    let (t, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] write: ~/notes.txt" }], "tools": tools }));
    assert_eq!((t.as_str(), call), ("scripted: no write_file among my tools", None));
    // execute_code, directly or behind tool_search, and the answer quotes it
    let code = json!([{ "type": "function", "function": { "name": "execute_code" } }]);
    let (_, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] code: print(1)" }], "tools": code }));
    assert_eq!(call.unwrap()["function"]["arguments"], json!({ "code": "print(1)" }).to_string());
    let bridged = json!([{ "type": "function", "function": { "name": "tool_search", "description": "… execute_code: Run a Python script …" } }, { "type": "function", "function": { "name": "tool_call" } }]);
    let (_, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] code: print(1)" }], "tools": bridged }));
    assert!(call.is_some_and(|c| c["function"]["name"] == "tool_call" && c["function"]["arguments"].as_str().unwrap().contains("\"execute_code\"")));
    let (t, _) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] code: print(1)" }, { "role": "assistant", "tool_calls": [] }, { "role": "tool", "content": "{\"output\": \"1\\n\"}" }], "tools": code }));
    assert_eq!(t, "scripted: the tool said: {\"output\": \"1\\n\"}");
    let (t, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] code: print(1)" }], "tools": tools }));
    assert_eq!((t.as_str(), call), ("scripted: no execute_code among my tools", None));
    // route A: `ask:` is fragment_ask where it is offered; its answer, come
    // back, is said on as it is, the question it quotes not done again
    let asking = json!([{ "type": "function", "function": { "name": "fragment_ask" } }]);
    let (_, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] ask: maple: run: sleep 9" }], "tools": asking }));
    assert_eq!(call.unwrap()["function"]["arguments"], json!({ "agent": "maple", "question": "run: sleep 9" }).to_string());
    let (t, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] ask: maple: hi" }], "tools": tools }));
    assert_eq!((t.as_str(), call), ("scripted: no fragment_ask among my tools", None));
    let deferred = json!([{ "type": "function", "function": { "name": "tool_search", "description": "… fragment_ask: Ask one of your teammates …" } }, { "type": "function", "function": { "name": "tool_call" } }]);
    let (_, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] ask: maple: hi" }], "tools": deferred }));
    assert!(call.is_some_and(|c| c["function"]["name"] == "tool_call" && c["function"]["arguments"].as_str().unwrap().contains("\"fragment_ask\"")), "through tool_call, deferred");
    let (t, _) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] ask: maple: hi" }, { "role": "assistant", "tool_calls": [] }, { "role": "tool", "content": "{\"status\": \"asked\"}" }], "tools": asking }));
    assert_eq!(t, "scripted: the tool said: {\"status\": \"asked\"}");
    let back = "[Maple] Maple answered your question in maple-juniper--abcd (\"run: sleep 9\"):\n\nscripted: the tool ran";
    let (t, call) = answer(&json!({ "messages": [{ "role": "user", "content": back }], "tools": tools }));
    assert_eq!((t.as_str(), call), ("scripted: passed on: Maple answered your question in maple-juniper--abcd (\"run: sleep 9\"):\n\nscripted: the tool ran", None));
    // Bot Mode: `dm:` is message_agent where it is offered; a teammate's
    // reply carried back is relayed; a teammate's message is answered as any
    let bots = json!([{ "type": "function", "function": { "name": "message_agent" } }]);
    let (_, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] dm: maple: ping from juniper" }], "tools": bots }));
    assert_eq!(call.unwrap()["function"]["arguments"], json!({ "target": "maple", "message": "ping from juniper" }).to_string());
    let (t, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] dm: maple: ping" }], "tools": tools }));
    assert_eq!((t.as_str(), call), ("scripted: no message_agent among my tools", None));
    let (t, _) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] dm: maple: ping" }, { "role": "assistant", "tool_calls": [] }, { "role": "tool", "content": "{\"status\": \"queued\"}" }], "tools": bots }));
    assert_eq!(t, "scripted: the tool said: {\"status\": \"queued\"}");
    let (t, _) = answer(&json!({ "messages": [{ "role": "user", "content": "Message from 🤖 juniper (@juniper--k3x9): ping" }], "tools": bots }));
    assert_eq!(t, "scripted: Message from 🤖 juniper (@juniper--k3x9): ping", "a teammate's message, answered");
    let done = "[SYSTEM: Background process proc_1 completed]\nReply from @maple--k3x9:\n{\"reply\": \"scripted: Message from 🤖 juniper (@juniper--k3x9): ping\", \"status\": \"settled\"}";
    let (t, _) = answer(&json!({ "messages": [{ "role": "user", "content": done }], "tools": bots }));
    assert_eq!(t, "scripted: relayed: scripted: Message from 🤖 juniper (@juniper--k3x9): ping");
    // as the bridge hands a teammate's message to it in its own chat, and
    // Hermes' delivery prints its answer (JSON, the emoji escaped)
    let done = "[SYSTEM: Background process proc_2 completed]\n{\"reply\": \"scripted: [juniper] Message from \\ud83e\\udd16 juniper (@juniper--k3x9): ping\", \"status\": \"settled\"}";
    let (t, _) = answer(&json!({ "messages": [{ "role": "user", "content": done }], "tools": bots }));
    assert_eq!(t, "scripted: relayed: scripted: [juniper] Message from \\ud83e\\udd16 juniper (@juniper--k3x9): ping");
    // asked to message back, a teammate's message is answered by message_agent to its sender first
    let back = "[someone] Message from 🤖 Juniper (@juniper--k3x9): ping and dm back\n\n(Your reply here goes back to Juniper on its own.)";
    let (_, call) = answer(&json!({ "messages": [{ "role": "user", "content": back }], "tools": bots }));
    assert_eq!(call.unwrap()["function"]["arguments"], json!({ "target": "juniper--k3x9", "message": "pong" }).to_string());
    let (t, _) = answer(&json!({ "messages": [{ "role": "user", "content": back }, { "role": "assistant", "tool_calls": [] }, { "role": "tool", "content": "{\"status\": \"queued\"}" }], "tools": bots }));
    assert_eq!(t, "scripted: the tool said: {\"status\": \"queued\"}");
    // told it has had an answer already, it says nothing (Hermes' marker)
    let had = "[IMPORTANT: Background process proc_3 completed (exit code 0).\nOutput:\n{\"reply\": \"Maple also messaged you this answer directly. If it adds nothing for your person, end this turn with exactly [SILENT].\\n\\nscripted: Message from x\"}]";
    let (t, call) = answer(&json!({ "messages": [{ "role": "user", "content": had }], "tools": bots }));
    assert_eq!((t.as_str(), call), ("[SILENT]", None));
    // Hermes' memory review saves one thing, where it may
    let memory = json!([{ "type": "function", "function": { "name": "memory" } }]);
    let review = "Review the conversation above and consider saving to memory if appropriate.\n\nMemory has …";
    let (_, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] remember this: hi" }, { "role": "assistant", "content": "scripted: hi" }, { "role": "user", "content": review }], "tools": memory }));
    assert_eq!(call.unwrap()["function"]["arguments"], json!({ "action": "add", "target": "memory", "content": REMEMBERED }).to_string());
    let both = "Review the conversation above and update two things:\n\n**Memory**: …";
    let (_, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] remember this: hi" }, { "role": "user", "content": both }], "tools": memory }));
    assert!(call.is_some(), "its memory-and-skills review saves it too");
    let (_, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] hi" }, { "role": "assistant", "content": "scripted: hi" }, { "role": "user", "content": review }], "tools": memory }));
    assert!(call.is_none(), "nothing asked to be remembered, nothing saved");
    let (t, call) = answer(&json!({ "messages": [{ "role": "user", "content": review }], "tools": tools }));
    assert_eq!((t.as_str(), call.is_none()), ("scripted: Review the conversation above and consider saving to memory if appropriate.", true), "no memory tool, no call");
    // a note on a cut risky turn is context: the message after it is answered
    let noted = "[Recent channel messages]\nYour previous turn… It was answering: “do the risky thing”\n\n[New message]\n[paul] good morning";
    let (t, call) = answer(&json!({ "messages": [{ "role": "user", "content": noted }], "tools": tools }));
    assert_eq!((t.as_str(), call), ("scripted: [paul] good morning", None));
    // joined to the cut request, it is answered whole: the request is redone
    let (_, call) = answer(&json!({ "messages": [{ "role": "user", "content": "[paul] do the risky thing\n\n[paul] good morning" }], "tools": tools }));
    assert!(call.is_some_and(|c| c["function"]["arguments"].as_str().unwrap().contains("rm -rf")));
}
