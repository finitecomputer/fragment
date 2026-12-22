//! Hermes' Relay wire, as Hermes v0.21.5 (tag `v2026.9.24`, contract
//! version 1) speaks it, read from its `gateway/relay/` (docs/bridge.md,
//! "Hermes' Relay"; its code wins over its contract document). Pure:
//! frames in, frames out.
//!
//! Frames are JSON objects, one per line, each ending with `\n`, each under
//! `limits::FRAME_MAX_BYTES`. Hermes dials; the bridge is its connector.

use base64::Engine;
use hmac::{Hmac, Mac};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::Sha256;

use crate::records::{valid_post_id, Call, Category, NoticeCategory, PromptOption, Step, ToolEvidence, ToolStatus};

/// The contract this connector speaks.
pub const CONTRACT_VERSION: u64 = 1;
/// The default platform: Hermes' own generic `relay`, so none of its
/// per-platform branches (Slack's threads, Telegram's emoji) apply, and
/// the first descriptor's (the session default Hermes keeps). Every chat's
/// inbound says it but a Telegram door's (`platform`).
pub const PLATFORM: &str = "relay";
/// The platform a chat that is its agent's Telegram door says it is
/// (`TurnStart::door`; FIN-1293). Hermes then treats it as its own
/// Telegram does: its `text_to_speech` makes Ogg Opus, which the
/// connector sends as a voice bubble (`OPUS_VOICE_PLATFORMS`), its turns
/// end at `👍` or `👎` (`done`, `failed`), and its session is keyed by it
/// (`session_key`).
pub const TELEGRAM: &str = "telegram";
/// Every platform this connector's chats say they are, the default first:
/// what the gateway is told it fronts (`GATEWAY_RELAY_PLATFORMS`, so a
/// session restored after a restart still answers through this socket:
/// Hermes' `fronts_platform`), a descriptor for each (`descriptors`), and
/// what the image configures for each (hermes-boot's `profile_config`).
pub const PLATFORMS: [&str; 2] = [PLATFORM, TELEGRAM];

/// The platform a chat says it is to Hermes, by the door it is of its agent:
/// a Telegram door's is `telegram`; every other chat's `relay`, whichever
/// door (a Slack door's rooms are chats of their own: `chat_id`).
pub fn platform(door: Option<&str>) -> &'static str {
    match door {
        Some(TELEGRAM) => TELEGRAM,
        _ => PLATFORM,
    }
}
/// A dial's token is good this much past its `exp` (the guest's own clock,
/// so this is only a safety margin).
pub const TOKEN_SKEW_S: i64 = 120;
const TOKEN_MAX_BYTES: usize = 1024;
/// The longest reply Hermes sends in one message (it splits longer ones).
pub const MESSAGE_MAX_CHARS: u64 = 16_000;
/// What Hermes appends to a message while it streams by edits.
pub const CURSOR: &str = " ▉";
/// The reactions that bracket a turn: `👀` on as it starts, off as it
/// ends, then `✅` or `❌` (Hermes has no other end-of-turn signal): its
/// `RelayAdapter` processing hooks, with `_ACK_EMOJI_DEFAULT`, which every
/// platform but Telegram gets.
pub const STARTED: &str = "👀";
pub const DONE: &str = "✅";
pub const FAILED: &str = "❌";
/// Telegram's in their place (`_ACK_EMOJI_BY_PLATFORM`).
pub const TELEGRAM_DONE: &str = "👍";
pub const TELEGRAM_FAILED: &str = "👎";

/// Whether a reaction ends a turn done (`DONE`, `TELEGRAM_DONE`), and
/// failed (`FAILED`, `TELEGRAM_FAILED`), in any chat: Hermes picks the set
/// by its event's platform, else by the one it last heard the chat say
/// (`_ack_emoji`, its `_platform_by_chat`), so a chat whose Telegram door
/// was unlinked, `relay` since, may still end at `👍` until Hermes
/// restarts. These are the only reactions it sends through the Relay.
pub fn done(emoji: &str) -> bool {
    emoji == DONE || emoji == TELEGRAM_DONE
}

pub fn failed(emoji: &str) -> bool {
    emoji == FAILED || emoji == TELEGRAM_FAILED
}

/// The ops this connector takes (the descriptor's `supported_ops`). Of
/// decision 21's list, `task_card` exists in v0.21.5 but Hermes sends it
/// for Slack chats only (`run_turn.py`: `source.platform == SLACK`), so
/// steps come from its tool hooks (`observed_tool`); `follow_up` is
/// Discord's interaction tokens. Neither is advertised.
pub const SUPPORTED_OPS: [&str; 9] = ["send", "edit", "delete", "typing", "react", "draft", "prompt", "send_media", "get_chat_info"];

/// The Authorization a gateway dials with: `Bearer
/// base64url(id:exp:hex(HMAC-SHA256(secret, "id:exp")))`, unpadded (its
/// `gateway/relay/auth.py`).
pub fn token(gateway_id: &str, secret: &str, exp: i64) -> String {
    let signed = format!("{gateway_id}:{exp}");
    let sig = crate::records::hex(&mac(secret, &signed));
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(format!("{signed}:{sig}"))
}

fn mac(secret: &str, msg: &str) -> Vec<u8> {
    let mut m = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC takes a key of any length");
    m.update(msg.as_bytes());
    m.finalize().into_bytes().to_vec()
}

/// Why a dial is refused: closed 4401, `expired` for a token past its time
/// (Hermes dials again), `unauthorized` otherwise (after a handshake once,
/// Hermes stops: its secret was revoked).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    Expired,
    Unauthorized,
}

impl Refused {
    pub fn reason(self) -> &'static str {
        match self {
            Refused::Expired => "expired",
            Refused::Unauthorized => "unauthorized",
        }
    }
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

/// Checks an `Authorization` header: a token for `gateway_id` under
/// `secret`, not past its `exp` by more than the skew.
pub fn verify(header: Option<&str>, gateway_id: &str, secret: &str, now_s: i64) -> Result<(), Refused> {
    let token = header.and_then(|h| h.strip_prefix("Bearer ")).filter(|t| t.len() <= TOKEN_MAX_BYTES).ok_or(Refused::Unauthorized)?;
    let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(token.trim_end_matches('=')).map_err(|_| Refused::Unauthorized)?;
    let raw = String::from_utf8(raw).map_err(|_| Refused::Unauthorized)?;
    let mut parts = raw.rsplitn(3, ':');
    let (sig, exp, payload) = match (parts.next(), parts.next(), parts.next()) {
        (Some(s), Some(e), Some(p)) => (s, e, p),
        _ => return Err(Refused::Unauthorized),
    };
    let exp: i64 = exp.parse().map_err(|_| Refused::Unauthorized)?;
    let sig = unhex(sig).ok_or(Refused::Unauthorized)?;
    let mut m = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC takes a key of any length");
    m.update(format!("{payload}:{exp}").as_bytes());
    let signed_by_secret = m.verify_slice(&sig).is_ok();
    if !signed_by_secret || payload != gateway_id {
        return Err(Refused::Unauthorized);
    }
    if exp != 0 && now_s > exp + TOKEN_SKEW_S {
        return Err(Refused::Expired);
    }
    Ok(())
}

/// A frame from the gateway.
#[derive(Debug, Clone, PartialEq)]
pub enum FromGateway {
    /// One per fronted identity on each dial: answer with the descriptors.
    Hello,
    /// An action, answered by `outbound_result` under the same id (Hermes
    /// waits 30 s for it).
    Outbound { request_id: String, action: Action },
    /// It took a delivered inbound (its handler returned).
    InboundAck { buffer_id: String },
    /// It is going away on purpose: answer `going_idle_ack`.
    GoingIdle,
    /// A type this connector does not read (`interrupt`: a `/stop` typed in
    /// Hermes' own UI; the contract adds types additively).
    Other(String),
}

/// An action Hermes asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// A new message: a reply when it answers a message (`reply_to`, or
    /// the metadata's `reply_to_message_id`, or a final's `notify`), else
    /// its tool progress. `reply_to`: the message it answers, when it names
    /// one.
    Send { chat: String, content: String, reply: bool, reply_to: Option<String> },
    /// The whole text of a message it sent, again.
    Edit { chat: String, message_id: String, content: String },
    /// A message it sent, taken back.
    Delete { chat: String, message_id: String },
    Typing { chat: String },
    /// A reaction on a message of the chat's.
    React { chat: String, message_id: String, emoji: String, remove: bool },
    /// A streamed reply's text so far; `final` seals it (only for Slack's
    /// stream-is-the-message chats: elsewhere the final is a `send`).
    Draft { chat: String, draft_id: u64, content: String, done: bool },
    /// A question with buttons; its answer is an inbound `prompt_response`.
    /// `clarify`: the model's own question (`prompt_kind: "clarify"`), not
    /// an approval.
    Prompt { chat: String, prompt_id: String, content: String, options: Vec<PromptOption>, timeout_s: Option<u64>, clarify: bool },
    /// A file, uploaded to `/relay/media` first (`source_url`).
    SendMedia { chat: String, media_kind: String, source_url: String, caption: String, filename: Option<String> },
    GetChatInfo { chat: String },
    /// An op this connector does not take: answered `{success: false}`.
    Unsupported { op: String },
}

/// The frames in one WebSocket message: one JSON object a line. A line that
/// is not one is an error of its own; the rest still count.
pub fn frames(text: &str) -> Vec<Result<FromGateway, String>> {
    text.split('\n').map(str::trim).filter(|l| !l.is_empty()).map(frame).collect()
}

fn frame(line: &str) -> Result<FromGateway, String> {
    let v: Value = serde_json::from_str(line).map_err(|e| format!("not JSON: {e}"))?;
    let s = |o: &Value, k: &str| o[k].as_str().map(str::to_string);
    Ok(match v["type"].as_str() {
        Some("hello") => FromGateway::Hello,
        Some("inbound_ack") => FromGateway::InboundAck { buffer_id: s(&v, "bufferId").ok_or("inbound_ack names no bufferId")? },
        Some("going_idle") => FromGateway::GoingIdle,
        Some("outbound") => {
            let request_id = s(&v, "requestId").ok_or("outbound names no requestId")?;
            FromGateway::Outbound { request_id, action: action(&v["action"]) }
        }
        Some(other) => FromGateway::Other(other.to_string()),
        None => return Err("a frame with no type".into()),
    })
}

/// A prompt's options. A clarify's "Other" (`other`: Hermes' ids are
/// positional, `c0`… then `other`) is answered in words.
fn options(v: &Value, clarify: bool) -> Vec<PromptOption> {
    let Some(items) = v.as_array() else { return Vec::new() };
    items
        .iter()
        .filter_map(|o| {
            let id = o["id"].as_str()?.to_string();
            let label = o["label"].as_str().unwrap_or(&id).to_string();
            let style = o["style"].as_str().filter(|s| !s.is_empty()).map(str::to_string);
            let words = clarify && id == "other";
            Some(PromptOption { id, label, style, words, computer: false })
        })
        .collect()
}

fn action(a: &Value) -> Action {
    let s = |k: &str| a[k].as_str().unwrap_or("").to_string();
    let op = s("op");
    match op.as_str() {
        "send" => {
            let reply_to = a["reply_to"].as_str().or_else(|| a["metadata"]["reply_to_message_id"].as_str()).map(str::to_string);
            let reply = reply_to.is_some() || a["metadata"]["notify"] == json!(true);
            Action::Send { chat: s("chat_id"), content: s("content"), reply, reply_to }
        }
        "edit" => Action::Edit { chat: s("chat_id"), message_id: s("message_id"), content: s("content") },
        "delete" => Action::Delete { chat: s("chat_id"), message_id: s("message_id") },
        "typing" => Action::Typing { chat: s("chat_id") },
        "react" => Action::React { chat: s("chat_id"), message_id: s("message_id"), emoji: s("emoji"), remove: a["remove"] == json!(true) },
        "draft" => Action::Draft { chat: s("chat_id"), draft_id: a["draft_id"].as_u64().unwrap_or(0), content: s("content"), done: a["final"] == json!(true) },
        "prompt" => {
            // a clarify with choices asks `❓ <question>`: the card shows the question
            let clarify = s("prompt_kind") == "clarify";
            let content = s("content");
            let content = if clarify { question(&content).unwrap_or(content) } else { content };
            Action::Prompt { chat: s("chat_id"), prompt_id: s("prompt_id"), content, options: options(&a["options"], clarify), timeout_s: a["timeout_s"].as_u64(), clarify }
        }
        "send_media" => Action::SendMedia {
            chat: s("chat_id"),
            media_kind: s("media_kind"),
            source_url: s("source_url"),
            caption: s("content"),
            filename: a["filename"].as_str().map(str::to_string),
        },
        "get_chat_info" => Action::GetChatInfo { chat: s("chat_id") },
        _ => Action::Unsupported { op },
    }
}

fn line(v: Value) -> String {
    let mut out = v.to_string();
    out.push('\n');
    out
}

/// The answer to each `hello`: a descriptor for every platform this
/// connector's chats are (`PLATFORMS`, the default first), each the
/// gateway's required keys and the ops this connector takes, the same for
/// each. Hermes keeps one per platform, and refuses a chat's message until
/// its platform's has come (`permission_denied`: its `_relay_connector`),
/// so all of them go at a dial's first `hello`, before any message is
/// handed again. Draft streaming on, so a reply streams as `draft` frames
/// and its final arrives as one `send`.
pub fn descriptors() -> Vec<String> {
    PLATFORMS.iter().map(|platform| line(json!({ "type": "descriptor", "descriptor": {
        "contract_version": CONTRACT_VERSION,
        "platform": platform,
        "label": "Fragment",
        "max_message_length": MESSAGE_MAX_CHARS,
        "supports_draft_streaming": true,
        "supports_edit": true,
        "supports_threads": false,
        "markdown_dialect": "markdown",
        "len_unit": "chars",
        "supported_ops": SUPPORTED_OPS,
    } }))).collect()
}

pub fn result(request_id: &str, result: Value) -> String {
    line(json!({ "type": "outbound_result", "requestId": request_id, "result": result }))
}

pub fn going_idle_ack() -> String {
    line(json!({ "type": "going_idle_ack" }))
}

/// An agent's profile's directory, under Hermes' home: its sessions
/// (`state.db`) and the rest of its memory.
pub fn profile_dir(home: &std::path::Path, agent_fragment: &str) -> std::path::PathBuf {
    home.join("profiles").join(profile(agent_fragment))
}

/// A Hermes profile id for an agent fragment (`^[a-z0-9][a-z0-9_-]{0,63}$`,
/// Hermes' `PROFILE_ID_RE`): its name, which is one already (`juniper--k3x9`),
/// any other character as `-`. A name that does not fit is cut and keeps a
/// hash of the whole, so two agents never share a profile.
pub fn profile(agent_fragment: &str) -> String {
    let mut out: String = agent_fragment.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c.to_ascii_lowercase() } else { '-' }).collect();
    if !out.starts_with(|c: char| c.is_ascii_alphanumeric()) {
        out.insert(0, 'a');
    }
    // Hermes reserves a few names; ours always hold a `-` (`label-user`),
    // but a hand-made one may not.
    if matches!(out.as_str(), "hermes" | "default" | "test" | "tmp" | "root" | "sudo" | "main") {
        out.push_str("-agent");
    }
    if out.len() > 64 {
        let digest = <Sha256 as sha2::Digest>::digest(agent_fragment.as_bytes());
        out.truncate(55);
        out.push('-');
        out.push_str(&crate::records::hex(&digest)[..8]);
    }
    assert!(valid_profile(&out), "a profile id: {out}");
    out
}

pub fn valid_profile(p: &str) -> bool {
    let first_ok = p.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    first_ok && p.len() <= 64 && p.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// The chat id Hermes is given: the chat fragment and the agent, so two
/// agents in one chat are two chats to Hermes (its adapter keeps per-chat
/// state by this id alone), and the room of the agent's door it was said
/// in, if any (`TurnStart::room`): a session of its own each.
pub fn chat_id(fragment: &str, agent_fragment: &str, room: Option<&str>) -> String {
    match room {
        Some(room) => format!("{fragment}/{agent_fragment}/{room}"),
        None => format!("{fragment}/{agent_fragment}"),
    }
}

/// The chat fragment and agent of a chat id (its room aside).
pub fn split_chat_id(chat: &str) -> Option<(&str, &str)> {
    let mut parts = chat.splitn(3, '/');
    let (f, a) = (parts.next()?, parts.next()?);
    (!f.is_empty() && !a.is_empty()).then_some((f, a))
}

/// The room of a chat id, if it names one (`chat_id`).
pub fn room_of_chat_id(chat: &str) -> Option<&str> {
    chat.splitn(3, '/').nth(2).filter(|room| crate::records::valid_token(room, 64))
}

/// The session Hermes keeps for one agent's chat: one per chat, shared by
/// everyone in it (`group_sessions_per_user: false`), in its profile's
/// namespace, keyed by the platform its inbound says (`platform`; Hermes'
/// `build_session_key`).
pub fn session_key(profile: &str, platform: &str, chat: &str) -> String {
    let ns = match profile {
        "" | "default" => "main".to_string(),
        "main" => "main~".to_string(),
        p => p.to_string(),
    };
    format!("agent:{ns}:{platform}:group:{chat}")
}

/// Stops a chat's running turn (never a `/stop` message: one while the
/// session is busy stalls Hermes' reader).
pub fn interrupt(profile: &str, platform: &str, chat: &str) -> String {
    line(json!({ "type": "interrupt_inbound", "session_key": session_key(profile, platform, chat), "chat_id": chat }))
}

/// A message of a chat's, as Hermes reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct Inbound<'a> {
    pub chat: &'a str,
    pub chat_name: &'a str,
    /// The platform its chat says it is (`platform`).
    pub platform: &'a str,
    /// The profile that answers it (Hermes' multiplexed gateway routes on it).
    pub profile: &'a str,
    /// Its id to Hermes, who drops one delivered twice by it.
    pub message_id: &'a str,
    pub user_id: &'a str,
    pub user_name: &'a str,
    pub text: &'a str,
    /// Re-hosted attachments: `(url, media type)`.
    pub media: &'a [(String, String)],
    /// What the turn is told before its message, read-only: the platform's
    /// note after a cut turn (crate::note). Carried as the inbound's
    /// `context` (the contract's channel context, "reference only: it never
    /// triggers the agent"), which Hermes renders before the message as
    /// `[Recent channel messages]\n…\n\n[New message]\n[name] text`
    /// (`gateway/relay/ws_transport.py`, `_render_relay_context`;
    /// `gateway/run_inbound.py`, `_prefix_inbound_sender_context`): never
    /// the person's words, so never attributed to them.
    pub context: Option<&'a str>,
    /// Its text is a command of the runtime's menu (relay/menu.rs), said as
    /// it is; a message's never reads as one.
    pub command: bool,
    /// The message it quotes: Hermes' quoted reply (`reply_to_message_id`,
    /// `reply_to: {text, is_own}`), which it renders before the message as
    /// `[Replying to: "<text>"]` (`[Replying to your previous message: …]`
    /// for its own; `gateway/run_inbound.py`,
    /// `_prepend_inbound_reply_context`).
    pub quote: Option<&'a crate::runtime::Quote>,
    /// What its chat is, said as the chat's topic (`source.chat_topic`):
    /// Hermes renders it in that chat's session context, in its system
    /// prompt (`**Channel Topic:** …`, `gateway/session.py`,
    /// `build_session_context_prompt`), pinned per session and rendered
    /// again only when it changes. Its owner's SimpleX chat alone has one
    /// (`SIMPLEX_TOPIC`), on every inbound there, so the pin holds.
    pub topic: Option<&'a str>,
}

/// What an agent is told of its owner's SimpleX chat, in that chat alone
/// (`TurnStart::simplex`): a fact, which Hermes' session context reads as
/// a label (never an instruction; the rule never to set SimpleX up is the
/// relay hint's, hermes-boot's `SIMPLEX`). Once in that chat's system
/// prompt, never beside each message (a voice memo's transcript, which
/// Hermes puts before the message and its context, stays the message's).
pub const SIMPLEX_TOPIC: &str = "Your owner's SimpleX: what you say here reaches their phone.";

/// The topic of a chat that is (or is not) its owner's SimpleX chat.
pub fn topic(simplex: bool) -> Option<&'static str> {
    simplex.then_some(SIMPLEX_TOPIC)
}

/// A delivery, buffered until the gateway acks it: a group message, so
/// Hermes reads it as `[name] …` in the chat's one session. A leading `/`
/// is a command to Hermes (`/new` would reset the session), so a message's
/// is kept from reading as one: only a command of the menu, which the
/// agent's owner sent as one (`{kind: "command"}`), is said as it is.
pub fn inbound(m: &Inbound, buffer_id: &str) -> String {
    let text = match !m.command && m.text.trim_start().starts_with('/') {
        true => format!("\u{200b}{}", m.text),
        false => m.text.to_string(),
    };
    line(event(m, buffer_id, &text, None))
}

/// The answer to a side question (`/btw`, relay/menu.rs), which Hermes sends
/// as a message answering nothing once its auxiliary call is done: its
/// first line `💬 /btw: "<question>"` (`gateway.btw.answer`), or `❌ /btw
/// failed: …` (`gateway.btw.failed`), the glyph and `/btw` in every locale
/// of v0.21.6. A message of its own, never a running turn's progress.
pub fn btw_answer(text: &str) -> bool {
    let first = text.trim_start().lines().next().unwrap_or("");
    (first.starts_with('💬') || first.starts_with('❌')) && first.contains("/btw")
}

/// A prompt's answer: a structured `prompt_response` Hermes resolves
/// mid-turn, never dispatched as chat. `text` is the option as Hermes' own
/// buttons send it.
pub fn prompt_answer(m: &Inbound, buffer_id: &str, prompt_id: &str, option_id: &str) -> String {
    line(event(m, buffer_id, &format!("/{option_id}"), Some(json!({ "prompt_id": prompt_id, "option_id": option_id }))))
}

fn event(m: &Inbound, buffer_id: &str, text: &str, prompt_response: Option<Value>) -> Value {
    let mut event = json!({
        "text": text,
        "message_id": m.message_id,
        "source": {
            "platform": m.platform,
            "chat_id": m.chat,
            "chat_type": "group",
            "chat_name": m.chat_name,
            "user_id": m.user_id,
            "user_name": m.user_name,
            "profile": m.profile,
            "message_id": m.message_id,
        },
    });
    if let Some(t) = m.topic {
        event["source"]["chat_topic"] = json!(t);
    }
    if !m.media.is_empty() {
        event["media_urls"] = json!(m.media.iter().map(|(u, _)| u).collect::<Vec<_>>());
        event["media"] = json!(m.media.iter().map(|(u, t)| json!({ "url": u, "mime": t })).collect::<Vec<_>>());
    }
    // one item with no source: Hermes renders it as the text alone
    if let Some(note) = m.context.filter(|n| !n.trim().is_empty()) {
        event["context"] = json!([{ "text": note }]);
    }
    if let Some(q) = m.quote {
        event["reply_to_message_id"] = json!(q.id);
        event["reply_to"] = json!({ "text": q.text, "is_own": q.own });
    }
    if let Some(pr) = prompt_response {
        event["prompt_response"] = pr;
    }
    json!({ "type": "inbound", "bufferId": buffer_id, "event": event })
}

/// What a Stop answers a clarify waiting on its person with (one asked in
/// words, or a card of choices): Hermes' own word for skipping a question
/// (v0.21.6's `clarify_gateway.SKIP_WORD`, which any clarify takes, choices
/// or none). Its wait never reads an interrupt, so without an answer the
/// interrupted turn would wait out the clarify's timeout; answered, it
/// lets go and the turn ends.
pub const STOP_WORDS: &str = "skip";

/// Hermes asking its person something to answer in words, as Relay carries
/// it: an open `clarify` (the base adapter's `❓ <question>`, its choices
/// numbered when it has some) or, after "Other" on a clarify's card,
/// `✏️ Type your answer:`. Read by the glyph alone: the words are English
/// in v0.21.5, and upstream's translations (`locales/`) keep each glyph.
/// The words to show for it; `None` for any other message. Hermes takes
/// the person's next message as the answer (its gateway's clarify
/// intercept), even while the turn runs.
pub fn question(text: &str) -> Option<String> {
    let t = text.trim_start();
    let asked = t.strip_prefix('❓').or_else(|| t.strip_prefix("✏️"))?.trim();
    (!asked.is_empty()).then(|| asked.to_string())
}

/// The glyphs Hermes v0.21.6's gateway starts its notices with, and what
/// each is about: every message it sends mid-turn that is neither a reply
/// nor tool progress (its status and warning rails, its busy acks, a
/// prompt's acks, its self-improvement review), read from its `gateway/`,
/// `agent/` and `locales/en.yaml`. No tool's emoji is among them (its
/// registry's, and `⚙️`/`⚡`, its default ones), so no progress line reads
/// as one. Nor are its words on a person's own message (`⏩` a steer's,
/// `↪` a redirect's) and a side question's answer (`💬 /btw: …`): those
/// are messages of their own (`act`'s asides, before any notice). Longest
/// first: `⚠️` before `⚠`.
const NOTICES: &[(&str, NoticeCategory)] = &[
    // its self-improvement review (`display.review.summary_callback`)
    ("💾", NoticeCategory::Memory),
    // its inactivity warning ("I seem to be stuck"), a sub-agent's failure
    // (`format_subagent_failure_line`), its agent's warnings
    ("⚠️", NoticeCategory::Warning),
    ("⚠", NoticeCategory::Warning),
    // a denied approval's ack, and failures
    ("❌", NoticeCategory::Warning),
    ("⛔", NoticeCategory::Warning),
    // busy acks ("⏳ Compressing context"), waits, expiries, timeouts
    ("⏳", NoticeCategory::Info),
    ("⌛", NoticeCategory::Info),
    ("⏱️", NoticeCategory::Info),
    ("⏱", NoticeCategory::Info),
    // an approval's or a choice's ack ("✅ Approved once"), compaction done
    ("✅", NoticeCategory::Info),
    ("✓", NoticeCategory::Info),
    // context compaction's status
    ("🗜️", NoticeCategory::Info),
    ("📦", NoticeCategory::Info),
    ("💤", NoticeCategory::Info),
    ("ℹ️", NoticeCategory::Info),
    ("ℹ", NoticeCategory::Info),
    // a cancelled clarify
    ("↩️", NoticeCategory::Info),
];

/// A message of Hermes' that is a notice (`NOTICES`, by its leading
/// glyph): what it is about, and its words without the glyph; `None` for
/// any other.
pub fn notice(text: &str) -> Option<(NoticeCategory, String)> {
    let t = text.trim_start();
    let (glyph, category) = NOTICES.iter().find(|(g, _)| t.starts_with(g))?;
    let words = t[glyph.len()..].trim_start_matches('\u{fe0f}').trim();
    (!words.is_empty()).then(|| (*category, words.to_string()))
}

/// What Hermes v0.21.7 says in place of a reply when its model answered
/// only a silence marker (exactly `[SILENT]`, `gateway/response_filters.py`)
/// for a message it judges needed one: `_unexpected_silence_reply`
/// (`gateway/run_turn.py`), `gateway.errors.unexpected_silence` in its
/// `locales/en.yaml` (the image sets no language). A turn may stay silent
/// only when the message was addressed to someone else (an event's
/// `reply_expected: false`) or is Hermes' own machinery; Relay carries
/// neither (its `_event_from_wire` reads no `reply_expected`, which only
/// Slack's own adapter sets, nor `internal`: v0.21.7, and upstream's main on
/// 2026-10-26), so every message it hands Hermes is one that needed a
/// reply, a routine's too. The bridge says nothing of it for a routine
/// (relay/mod.rs, `act`). The real-Hermes lane checks these words
/// (tests/docker.rs, `a_routine_may_say_nothing`).
pub const UNEXPECTED_SILENCE: &str = "⚠️ The model returned only a silence marker for a message that needed a reply. Try again or rephrase.";

/// Whether a message of Hermes' is its `UNEXPECTED_SILENCE`, whole: words
/// of the model's that merely quote it are not.
pub fn unexpected_silence(text: &str) -> bool {
    text.trim() == UNEXPECTED_SILENCE
}

/// What in an image link's URL says it is an image, as Hermes reads one
/// (`extract_images`): an image's extension, or FAL's or Replicate's CDN.
const IMAGE_MARKERS: [&str; 8] = [".png", ".jpg", ".jpeg", ".gif", ".webp", "fal.media", "fal-cdn", "replicate.delivery"];

/// A reply's image links, as Hermes v0.21.6's `extract_images` reads them
/// (`gateway/platforms/base.py`): `![alt](http(s)://…)` whose URL says it
/// is an image (`IMAGE_MARKERS`), each as its markdown stands in the text,
/// and its URL; at most `ATTACHMENTS_MAX`. Hermes sends them as images only
/// from a reply it did not stream, and ours are all streamed (its
/// post-stream delivery takes `MEDIA:` files alone), so the bridge does.
pub fn image_links(text: &str) -> Vec<(String, String)> {
    let mut links = Vec::new();
    let mut at = 0;
    // bounded by the text: each pass moves `at` forward
    while let Some(found) = text[at..].find("![") {
        let start = at + found;
        at = start + 2;
        let Some(close) = text[at..].find("](") else { break };
        if text[at..at + close].contains(['[', ']']) {
            continue;
        }
        let from = at + close + 2;
        let Some(end) = text[from..].find(|c: char| c == ')' || c.is_whitespace()).filter(|e| text[from + e..].starts_with(')')) else { continue };
        let url = &text[from..from + end];
        let lower = url.to_ascii_lowercase();
        if (lower.starts_with("https://") || lower.starts_with("http://")) && IMAGE_MARKERS.iter().any(|m| lower.contains(m)) {
            links.push((text[start..from + end + 1].to_string(), url.to_string()));
            if links.len() == crate::limits::ATTACHMENTS_MAX {
                break;
            }
        }
        at = from + end + 1;
    }
    links
}

/// A reply's text without the image links that are its files now, and the
/// blank lines they leave.
pub fn without_links(text: &str, links: &[String]) -> String {
    let mut out = text.to_string();
    for l in links {
        out = out.replacen(l.as_str(), "", 1);
    }
    let lines: Vec<&str> = out.lines().map(str::trim_end).collect();
    let mut kept: Vec<&str> = Vec::new();
    for l in lines {
        if l.is_empty() && kept.last().is_none_or(|p| p.is_empty()) {
            continue;
        }
        kept.push(l);
    }
    kept.join("\n").trim().to_string()
}

/// A message's text without the edit stream's cursor, and whether it still
/// streams.
pub fn uncursored(content: &str) -> (&str, bool) {
    match content.strip_suffix(CURSOR) {
        Some(text) => (text, true),
        None => (content, false),
    }
}

/// What Hermes' tools do (a step's category), by their names as v0.21.7
/// registers them (`tools/`). A tool not here is `other`, but for its
/// browser's (`browser_…`).
const TOOLS: &[(&str, Category)] = &[
    ("terminal", Category::Shell),
    ("execute_code", Category::Shell),
    ("process_manage", Category::Shell),
    ("web_search", Category::Web),
    ("x_search", Category::Web),
    ("read_file", Category::Read),
    ("web_extract", Category::Read),
    ("search_files", Category::Read),
    ("session_search", Category::Read),
    ("skill_view", Category::Read),
    ("skills_list", Category::Read),
    ("vision_analyze", Category::Read),
    ("write_file", Category::Write),
    ("patch", Category::Write),
    ("skill_manage", Category::Write),
    ("browser_navigate", Category::Browser),
    ("browser_click", Category::Browser),
    ("browser_type", Category::Browser),
    ("browser_exec", Category::Browser),
    ("computer_use", Category::Browser),
    ("image_generate", Category::Image),
    ("delegate_task", Category::Delegate),
    ("message_agent", Category::Delegate),
    ("memory", Category::Memory),
    ("video_generate", Category::Other),
    ("text_to_speech", Category::Other),
    ("clarify", Category::Other),
    ("todo_list", Category::Other),
    ("cronjob_manage", Category::Other),
];

/// What a Hermes tool does.
pub fn category_of(tool: &str) -> Category {
    match TOOLS.iter().find(|(name, _)| *name == tool) {
        Some((_, c)) => *c,
        None if tool.starts_with("browser_") => Category::Browser,
        None => Category::Other,
    }
}

/// A tool call's end, as our image's `fragment-activity` plugin observes
/// it (Hermes' `post_tool_call`) on the activity socket: the turn it is a
/// step of (Hermes' message id, ours), the call's preview and exit code
/// (Hermes' own display helpers'), its outcome.
#[derive(Deserialize)]
struct Observed {
    turn: String,
    tool: String,
    #[serde(default)]
    args: String,
    #[serde(default)]
    excerpt: String,
    tool_call_id: String,
    status: ToolStatus,
    duration_ms: u64,
    /// The response whose calls were running (`Asked::response`); an older
    /// image's plugin says none.
    #[serde(default)]
    response: Option<String>,
}

/// The step an observed end is, and its turn: the one source of steps
/// (nothing is read from Hermes' progress text, nor inferred from silence).
pub fn observed_tool(v: &Value) -> Option<(String, Step)> {
    let o = Observed::deserialize(v).ok()?;
    if !valid_post_id(&o.turn) || o.tool.is_empty() || !valid_post_id(&o.tool_call_id) || o.response.as_deref().is_some_and(|r| !valid_post_id(r)) {
        return None;
    }
    let evidence = ToolEvidence { tool_call_id: o.tool_call_id, status: o.status, duration_ms: o.duration_ms, response: o.response };
    Some((o.turn, Step { category: category_of(&o.tool), ok: o.status == ToolStatus::Completed, tool: o.tool, args: o.args, excerpt: o.excerpt, evidence: Some(evidence) }))
}

/// A tool call the model asked for, as our image's `fragment-activity`
/// plugin hears it (Hermes' `post_api_request`, before Hermes runs any call
/// of its response) on the activity socket: its turn (Hermes' message id,
/// ours); the response that asked for it (an id the plugin gives each
/// response once: its gateway's life and count) and its place there; the
/// call's id, tool and preview (Hermes' own display helper's).
#[derive(Deserialize)]
struct Asked {
    turn: String,
    response: String,
    call: AskedCall,
}

#[derive(Deserialize)]
struct AskedCall {
    position: u32,
    tool_call_id: String,
    tool: String,
    #[serde(default)]
    args: String,
}

/// The call an asked frame says the model wants, and its turn: its intent,
/// before it runs (`turn.call`).
pub fn asked_call(v: &Value) -> Option<(String, Call)> {
    let a = Asked::deserialize(v).ok()?;
    if !valid_post_id(&a.turn) || !valid_post_id(&a.response) || a.call.tool.is_empty() || !valid_post_id(&a.call.tool_call_id) {
        return None;
    }
    Some((a.turn, Call { category: category_of(&a.call.tool), response: a.response, position: a.call.position, tool: a.call.tool, args: a.call.args, tool_call_id: a.call.tool_call_id }))
}

/// A frame says a helper wrongly (`activity_child`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChildRefused;

/// A helper's runtime id (Hermes' child session id), at most: it is hashed
/// into its records' (`records::child_id`), never kept as said.
const CHILD_RUNTIME_ID_MAX_BYTES: usize = 256;

/// A helper's start or end said beside a `working` frame (our image's
/// plugin, at Hermes' `subagent_start` and `subagent_stop`): `child` (its
/// session id) with `turn` (ours, the Relay message's) and `goal` as it
/// starts, or with `ended: true` as it stops. `Ok(None)`: the frame says no
/// helper (an older plugin's, or one recorded nowhere).
pub fn activity_child(v: &Value) -> Result<Option<(String, crate::runtime::ChildChange)>, ChildRefused> {
    #[derive(Deserialize)]
    struct Said {
        child: Option<String>,
        turn: Option<String>,
        #[serde(default)]
        goal: String,
        #[serde(default)]
        ended: bool,
    }
    use crate::runtime::ChildChange;
    let said = Said::deserialize(v).map_err(|_| ChildRefused)?;
    let Some(child) = said.child else { return Ok(None) };
    if child.is_empty() || child.len() > CHILD_RUNTIME_ID_MAX_BYTES {
        return Err(ChildRefused);
    }
    let change = match (said.turn, said.ended) {
        (Some(turn), false) if valid_post_id(&turn) => ChildChange::Started { turn, goal: said.goal },
        (None, true) => ChildChange::Ended,
        _ => return Err(ChildRefused),
    };
    Ok(Some((child, change)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A helper said beside `working`: its start names its turn and task,
    /// its end that it ended; a frame naming none says no helper. Invalid:
    /// no id, a long one, a turn that is no post id, both a turn and an
    /// end, neither.
    #[test]
    fn a_helper_beside_working() {
        use crate::runtime::ChildChange;
        assert_eq!(activity_child(&json!({ "working": true })), Ok(None), "an older plugin's");
        let started = activity_child(&json!({ "working": true, "turn": "t-1", "child": "20261107_x", "goal": "Find venues" }));
        assert_eq!(started, Ok(Some(("20261107_x".into(), ChildChange::Started { turn: "t-1".into(), goal: "Find venues".into() }))));
        assert_eq!(activity_child(&json!({ "working": false, "child": "c", "ended": true })), Ok(Some(("c".into(), ChildChange::Ended))));
        for bad in [
            json!({ "working": true, "child": "", "turn": "t" }),
            json!({ "working": true, "child": "c".repeat(CHILD_RUNTIME_ID_MAX_BYTES + 1), "turn": "t" }),
            json!({ "working": true, "child": "c", "turn": "has space" }),
            json!({ "working": true, "child": "c", "turn": "t", "ended": true }),
            json!({ "working": true, "child": "c" }),
            json!({ "working": false, "child": "c", "ended": "yes" }),
            json!({ "working": false, "child": 7, "ended": true }),
        ] {
            assert_eq!(activity_child(&bad), Err(ChildRefused), "{bad}");
        }
    }

    /// A call the model asked for is its turn, response, place, id, tool
    /// and preview; one with no turn, no response, no place, no tool, or an
    /// id that is no post id is none. An end names its response, or (an
    /// older image's) none; one naming no post id is none.
    #[test]
    fn an_asked_call() {
        let (turn, call) = asked_call(&json!({ "turn": "abc123", "response": "f00d-2", "call": { "position": 1, "tool_call_id": "call_0", "tool": "terminal", "args": "make deploy" } })).expect("a call");
        assert_eq!((turn.as_str(), call.response.as_str(), call.position, call.tool_call_id.as_str(), call.tool.as_str(), call.args.as_str(), call.category), ("abc123", "f00d-2", 1, "call_0", "terminal", "make deploy", Category::Shell));
        for bad in [
            json!({ "response": "r", "call": { "position": 0, "tool_call_id": "c", "tool": "t" } }),
            json!({ "turn": "t", "call": { "position": 0, "tool_call_id": "c", "tool": "t" } }),
            json!({ "turn": "t", "response": "has space", "call": { "position": 0, "tool_call_id": "c", "tool": "t" } }),
            json!({ "turn": "t", "response": "r", "call": { "tool_call_id": "c", "tool": "t" } }),
            json!({ "turn": "t", "response": "r", "call": { "position": -1, "tool_call_id": "c", "tool": "t" } }),
            json!({ "turn": "t", "response": "r", "call": { "position": 0, "tool_call_id": "c", "tool": "" } }),
            json!({ "turn": "t", "response": "r", "call": { "position": 0, "tool_call_id": "has space", "tool": "t" } }),
            json!({ "turn": "t", "tool_call_id": "c", "tool": "t", "status": "ok" }),
        ] {
            assert!(asked_call(&bad).is_none(), "{bad}");
        }
        let end = json!({ "turn": "t", "tool": "terminal", "args": "ls", "tool_call_id": "call_0_d2", "status": "completed", "duration_ms": 3 });
        let response = |v: &Value| observed_tool(v).and_then(|(_, s)| s.evidence).map(|e| e.response);
        assert_eq!(response(&end), Some(None), "an older image's end names none");
        let mut of = end.clone();
        of["response"] = json!("f00d-2");
        assert_eq!(response(&of), Some(Some("f00d-2".to_string())));
        of["response"] = json!("has space");
        assert_eq!(response(&of), None);
    }

    /// A question in words is an open clarify (`❓`, as Hermes' base
    /// adapter sends it, with or without numbered choices) or the prompt to
    /// type after "Other", in any language; anything else, an empty
    /// question included, is not one.
    #[test]
    fn a_question_in_words() {
        assert_eq!(question("❓ What do you plant in your garden?").as_deref(), Some("What do you plant in your garden?"));
        assert_eq!(question("  ❓ Which?\n\n  1. a\n  2. b\n\nReply with the number").as_deref(), Some("Which?\n\n  1. a\n  2. b\n\nReply with the number"));
        assert_eq!(question("✏️ Type your answer:").as_deref(), Some("Type your answer:"));
        assert_eq!(question("✏️ Digita la tua risposta:").as_deref(), Some("Digita la tua risposta:"));
        for not in ["What do you plant?", "📖 read_file x", "❓", "❓   ", "✏️", "💻 terminal ❓", "✍️ Writing notes.md"] {
            assert_eq!(question(not), None, "{not}");
        }
    }

    /// A notice is Hermes' message that starts with one of its notice
    /// glyphs: what it is about, its words without the glyph. A progress
    /// line (a tool's emoji, Hermes' default ones included), a question in
    /// words, a reply, or a glyph with no words is no notice.
    #[test]
    fn a_notice_is_by_its_glyph() {
        let n = |t: &str| notice(t).map(|(c, w)| (c.as_str(), w));
        assert_eq!(n("💾 Self-improvement review: Memory updated"), Some(("memory", "Self-improvement review: Memory updated".into())));
        assert_eq!(n("⚠️ I seem to be stuck (no activity for 5 min)."), Some(("warning", "I seem to be stuck (no activity for 5 min).".into())));
        assert_eq!(n("⚠ Compression aborted: x"), Some(("warning", "Compression aborted: x".into())));
        assert_eq!(n("⚠️ Subagent failed — \"research\" after 12s."), Some(("warning", "Subagent failed — \"research\" after 12s.".into())));
        assert_eq!(n("⏳ Compressing context — your message is queued"), Some(("info", "Compressing context — your message is queued".into())));
        assert_eq!(n("⌛ Approval timed out after 1 hour — the command was NOT run."), Some(("info", "Approval timed out after 1 hour — the command was NOT run.".into())));
        assert_eq!(n("✅ Approved once"), Some(("info", "Approved once".into())));
        assert_eq!(n("❌ Denied"), Some(("warning", "Denied".into())));
        assert_eq!(n("  ℹ️ Context compression deferred"), Some(("info", "Context compression deferred".into())));
        assert_eq!(n("⏱️ The AI model service is rate-limiting requests."), Some(("info", "The AI model service is rate-limiting requests.".into())));
        // a steer's word, a redirect's, a side question's answer: messages of their own (asides)
        for not in ["💻 terminal: `ls`", "🔍 Searching the web for x", "⚙️ computer_use...", "⚡ some_tool", "📝 Updating skill x", "💬 thinking", "❓ Which one?", "✏️ Type your answer:", "Here is the answer.", "💾", "⚠️  ", "", "⏩ Steer queued into current run — arrives after the next tool call: 'x'", "↪ Redirected current run", "💬 /btw: \"why\"\n\nbecause"] {
            assert_eq!(n(not), None, "{not}");
        }
    }

    /// Hermes' words for a bare silence marker are known whole (around
    /// whitespace), and only whole: a reply that quotes them, another
    /// warning, or a model's own `[SILENT]` is not them.
    #[test]
    fn hermes_words_for_a_bare_silence() {
        assert!(unexpected_silence(UNEXPECTED_SILENCE));
        assert!(unexpected_silence(&format!("\n{UNEXPECTED_SILENCE}  ")));
        for not in [
            "[SILENT]",
            "",
            "⚠️ I seem to be stuck (no activity for 1 min).",
            "⚠️ The model returned only a silence marker",
            &format!("Hermes said: {UNEXPECTED_SILENCE}"),
            &format!("{UNEXPECTED_SILENCE}\n\nThe shelf is in stock."),
        ] {
            assert!(!unexpected_silence(not), "{not:?}");
        }
    }

    /// A reply's image links are Hermes': markdown images whose URL says it
    /// is one (an extension, FAL's CDN), http(s) only; a link, a page, a
    /// relative image, a broken one is none. Taken out, the text keeps the
    /// rest, with no blank lines piled where they were.
    #[test]
    fn a_replys_image_links() {
        let text = "Here it is:\n\n![a cat](https://v3.fal.media/files/abc/xyz)\n\nand ![two](http://cdn.test/b.PNG?x=1) too, [a link](https://e.test/c.png), ![page](https://e.test/page.html), ![mine](./__blob/aa), ![bad](https://e.test/x .png), ![x](ftp://e.test/x.png)";
        let links = image_links(text);
        assert_eq!(links, vec![("![a cat](https://v3.fal.media/files/abc/xyz)".to_string(), "https://v3.fal.media/files/abc/xyz".to_string()), ("![two](http://cdn.test/b.PNG?x=1)".to_string(), "http://cdn.test/b.PNG?x=1".to_string())]);
        let rest = without_links(text, &links.iter().map(|(m, _)| m.clone()).collect::<Vec<_>>());
        assert!(rest.starts_with("Here it is:\n\nand  too, [a link]"), "{rest:?}");
        assert_eq!(without_links("scripted: here it is\n\n![a](https://a.test/a.png)", &["![a](https://a.test/a.png)".into()]), "scripted: here it is");
        assert!(image_links("no images here ![unclosed](https://a.test/a.png").is_empty());
        let many: String = (0..12).map(|i| format!("![{i}](https://a.test/{i}.png) ")).collect();
        assert_eq!(image_links(&many).len(), crate::limits::ATTACHMENTS_MAX);
    }

    /// The gateway's own test vector (docs/bridge.md, "Hermes' Relay"): its
    /// token is ours, and ours is checked as the gateway mints it.
    #[test]
    fn a_token_is_the_gateways() {
        let t = token("gw-test", "s3cr3t", 1_790_000_000);
        assert_eq!(t, "Z3ctdGVzdDoxNzkwMDAwMDAwOjc4OGFkOWU3NmUyNWQzMzQ0NGJjZWJhOGQ2ZWRkYzM0MmIzZjVjYjliZmU5MTQ5NzNjZjYzNzZhMzdhMWNlYWQ");
        let bearer = format!("Bearer {t}");
        assert_eq!(verify(Some(&bearer), "gw-test", "s3cr3t", 1_790_000_000), Ok(()));
        assert_eq!(verify(Some(&bearer), "gw-test", "s3cr3t", 1_790_000_000 + TOKEN_SKEW_S), Ok(()), "within the skew");
        assert_eq!(verify(Some(&bearer), "gw-test", "s3cr3t", 1_790_000_000 + TOKEN_SKEW_S + 1), Err(Refused::Expired));
        assert_eq!(verify(Some(&bearer), "gw-test", "another", 1_790_000_000), Err(Refused::Unauthorized));
        assert_eq!(verify(Some(&bearer), "gw-other", "s3cr3t", 1_790_000_000), Err(Refused::Unauthorized));
        for bad in [None, Some(""), Some("Bearer"), Some("Bearer !!"), Some("Basic Z3c="), Some("Bearer Z3ctdGVzdDox")] {
            assert_eq!(verify(bad, "gw-test", "s3cr3t", 1_790_000_000), Err(Refused::Unauthorized), "{bad:?}");
        }
        assert_eq!(verify(Some(&format!("{bearer}=")), "gw-test", "s3cr3t", 1_790_000_000), Ok(()), "padded");
        let t = token("a:b", "k", 10);
        assert_eq!(verify(Some(&format!("Bearer {t}")), "a:b", "k", 10), Ok(()), "an id with colons splits from the right");
        // exp 0 never expires (Hermes' make_token with no ttl)
        let forever = token("gw", "k", 0);
        assert_eq!(verify(Some(&format!("Bearer {forever}")), "gw", "k", i64::MAX - TOKEN_SKEW_S), Ok(()));
    }

    #[test]
    fn frames_read_one_a_line() {
        let text = "{\"type\":\"hello\",\"platform\":\"relay\",\"botId\":\"\"}\n{\"type\":\"inbound_ack\",\"bufferId\":\"7\"}\n\nnot json\n{\"type\":\"going_idle\"}\n{\"type\":\"interrupt\"}";
        let got = frames(text);
        assert_eq!(got.len(), 5);
        assert_eq!(got[0], Ok(FromGateway::Hello));
        assert_eq!(got[1], Ok(FromGateway::InboundAck { buffer_id: "7".into() }));
        assert!(got[2].is_err());
        assert_eq!(got[3], Ok(FromGateway::GoingIdle));
        assert_eq!(got[4], Ok(FromGateway::Other("interrupt".into())));
        let out = |a: Value| frames(&json!({ "type": "outbound", "requestId": "r1", "action": a }).to_string()).remove(0).expect("a frame");
        assert_eq!(out(json!({ "op": "send", "chat_id": "c", "content": "Hi", "reply_to": "12" })), FromGateway::Outbound { request_id: "r1".into(), action: Action::Send { chat: "c".into(), content: "Hi".into(), reply: true, reply_to: Some("12".into()) } });
        assert_eq!(out(json!({ "op": "send", "chat_id": "c", "content": "💻 terminal", "reply_to": null, "metadata": {} })), FromGateway::Outbound { request_id: "r1".into(), action: Action::Send { chat: "c".into(), content: "💻 terminal".into(), reply: false, reply_to: None } });
        assert_eq!(out(json!({ "op": "send", "chat_id": "c", "content": "x", "metadata": { "notify": true } })), FromGateway::Outbound { request_id: "r1".into(), action: Action::Send { chat: "c".into(), content: "x".into(), reply: true, reply_to: None } });
        assert_eq!(out(json!({ "op": "draft", "chat_id": "c", "draft_id": 3, "content": "He", "final": false })), FromGateway::Outbound { request_id: "r1".into(), action: Action::Draft { chat: "c".into(), draft_id: 3, content: "He".into(), done: false } });
        let p = out(json!({ "op": "prompt", "chat_id": "c", "content": "Run?", "prompt_kind": "approval", "prompt_id": "ab.12", "options": [{ "id": "once", "label": "Allow Once", "style": "primary" }, { "id": "deny", "label": "Deny" }] }));
        let FromGateway::Outbound { action: Action::Prompt { prompt_id, options, clarify, .. }, .. } = p else { panic!("a prompt") };
        assert_eq!((prompt_id.as_str(), clarify), ("ab.12", false), "an approval");
        assert_eq!(options[0], PromptOption { id: "once".into(), label: "Allow Once".into(), style: Some("primary".into()), words: false, computer: false });
        assert_eq!(options[1].style, None);
        // a clarify's choices (Hermes' send_clarify): the question without its glyph, and "Other" answered in words
        let c = out(json!({ "op": "prompt", "chat_id": "c", "content": "❓ Which color?", "prompt_kind": "clarify", "prompt_id": "q.1", "options": [{ "id": "c0", "label": "red" }, { "id": "other", "label": "✏️ Other (type answer)" }] }));
        let FromGateway::Outbound { action: Action::Prompt { content, options, clarify, .. }, .. } = c else { panic!("a prompt") };
        assert_eq!((content.as_str(), clarify), ("Which color?", true), "the model's own question");
        assert_eq!(options.iter().map(|o| (o.id.as_str(), o.words)).collect::<Vec<_>>(), vec![("c0", false), ("other", true)]);
        let FromGateway::Outbound { action: Action::Prompt { options, .. }, .. } = out(json!({ "op": "prompt", "chat_id": "c", "content": "Run?", "prompt_kind": "approval", "prompt_id": "ab.13", "options": [{ "id": "other", "label": "Other" }] })) else { panic!("a prompt") };
        assert!(!options[0].words, "only a clarify's Other takes words");
        assert_eq!(out(json!({ "op": "task_card" })), FromGateway::Outbound { request_id: "r1".into(), action: Action::Unsupported { op: "task_card".into() } });
        assert!(frames("{\"type\":\"outbound\"}")[0].is_err(), "an outbound with no request id");
    }

    #[test]
    fn what_is_sent_is_one_frame_a_line() {
        let ds = descriptors();
        let named: Vec<Value> = ds.iter().map(|d| serde_json::from_str::<Value>(d.trim_end()).unwrap()["descriptor"]["platform"].clone()).collect();
        assert_eq!(named, vec![json!(PLATFORM), json!(TELEGRAM)], "one for each platform, the default first");
        for d in &ds {
            assert!(d.ends_with('\n') && d.matches('\n').count() == 1);
            let v: Value = serde_json::from_str(d.trim_end()).unwrap();
            for k in ["contract_version", "platform", "label", "max_message_length", "supports_draft_streaming", "supports_edit", "supports_threads", "markdown_dialect", "len_unit"] {
                assert!(!v["descriptor"][k].is_null(), "the gateway requires {k}");
            }
            assert_eq!(v["descriptor"]["supported_ops"], json!(SUPPORTED_OPS));
            assert_eq!(v["descriptor"]["max_message_length"], json!(MESSAGE_MAX_CHARS), "ours, on every platform");
        }
        let media = vec![("http://127.0.0.1:1/relay/media/m1".to_string(), "image/png".to_string())];
        let m = Inbound { chat: "talk--k3x9/juniper--k3x9", chat_name: "talk", platform: PLATFORM, profile: "juniper--k3x9", message_id: "12", user_id: "npub1bob", user_name: "bob", text: "/new please", media: &media, context: None, command: false, quote: None, topic: None };
        let i: Value = serde_json::from_str(inbound(&m, "b4").trim_end()).unwrap();
        assert_eq!(i["bufferId"], "b4");
        assert_eq!(i["event"]["message_id"], "12");
        assert_eq!(i["event"]["source"]["profile"], "juniper--k3x9");
        assert_eq!(i["event"]["source"]["chat_type"], "group");
        assert_eq!(i["event"]["text"], "\u{200b}/new please", "a leading slash is kept from reading as a command");
        assert_eq!(i["event"]["media"][0]["mime"], "image/png");
        assert!(i["event"].get("context").is_none(), "no note, no context");
        // a note is the inbound's read-only context, never its text
        let noted: Value = serde_json::from_str(inbound(&Inbound { text: "good morning", context: Some("Your previous turn…"), ..m.clone() }, "b5").trim_end()).unwrap();
        assert_eq!((noted["event"]["text"].clone(), noted["event"]["context"].clone()), (json!("good morning"), json!([{ "text": "Your previous turn…" }])));
        let a: Value = serde_json::from_str(prompt_answer(&Inbound { media: &[], ..m.clone() }, "a1", "ab.12", "once").trim_end()).unwrap();
        assert_eq!(a["event"]["prompt_response"], json!({ "prompt_id": "ab.12", "option_id": "once" }));
        assert_eq!(a["event"]["text"], "/once");
        let s: Value = serde_json::from_str(interrupt("juniper--k3x9", PLATFORM, "talk--k3x9/juniper--k3x9").trim_end()).unwrap();
        assert_eq!(s, json!({ "type": "interrupt_inbound", "session_key": "agent:juniper--k3x9:relay:group:talk--k3x9/juniper--k3x9", "chat_id": "talk--k3x9/juniper--k3x9" }));
        assert_eq!(session_key("default", PLATFORM, "c"), "agent:main:relay:group:c");
        assert_eq!(session_key("main", PLATFORM, "c"), "agent:main~:relay:group:c");
        // a Telegram door's chat: its inbound, its session and its Stop say telegram
        let tg: Value = serde_json::from_str(inbound(&Inbound { platform: platform(Some("telegram")), media: &[], ..m.clone() }, "b8").trim_end()).unwrap();
        assert_eq!(tg["event"]["source"]["platform"], "telegram");
        assert_eq!(i["event"]["source"]["platform"], "relay", "any other chat's: relay");
        let s: Value = serde_json::from_str(interrupt("juniper--k3x9", TELEGRAM, "telegram--k3x9/juniper--k3x9").trim_end()).unwrap();
        assert_eq!(s["session_key"], "agent:juniper--k3x9:telegram:group:telegram--k3x9/juniper--k3x9");
        // a command of the menu, sent as one by the agent's owner, is said as it is
        let cmd: Value = serde_json::from_str(inbound(&Inbound { text: "/usage", command: true, media: &[], ..m.clone() }, "b6").trim_end()).unwrap();
        assert_eq!(cmd["event"]["text"], "/usage");
        // a quote is Hermes' quoted reply: the id it answers, and the text
        let q = crate::runtime::Quote { id: "t9".into(), text: "the plan, step 1".into(), own: true };
        let quoted: Value = serde_json::from_str(inbound(&Inbound { text: "do that one", quote: Some(&q), media: &[], ..m.clone() }, "b7").trim_end()).unwrap();
        assert_eq!((&quoted["event"]["reply_to_message_id"], &quoted["event"]["reply_to"]), (&json!("t9"), &json!({ "text": "the plan, step 1", "is_own": true })));
        assert!(i["event"].get("reply_to").is_none() && i["event"].get("reply_to_message_id").is_none(), "no quote, none");
    }

    /// Goal (Paul, 2026-10-26): in its owner's SimpleX chat the agent is
    /// told, once in that chat's session, that what it says there reaches
    /// their phone: the chat's topic, on every inbound there (a turn's, an
    /// answer's, an aside's), its sender and text untouched; any other chat
    /// has none.
    #[test]
    fn its_owners_simplex_chat_says_so_as_its_topic() {
        assert_eq!(topic(true), Some(SIMPLEX_TOPIC));
        assert_eq!(topic(false), None);
        let m = Inbound { chat: "c", chat_name: "juniper-simplex", platform: PLATFORM, profile: "juniper--k3x9", message_id: "12", user_id: "npub1paul", user_name: "paul", text: "water the basil", media: &[], context: None, command: false, quote: None, topic: topic(true) };
        let i: Value = serde_json::from_str(inbound(&m, "b1").trim_end()).unwrap();
        assert_eq!((&i["event"]["source"]["chat_topic"], &i["event"]["source"]["user_name"], &i["event"]["text"]), (&json!(SIMPLEX_TOPIC), &json!("paul"), &json!("water the basil")));
        assert!(i["event"].get("context").is_none(), "nothing beside the message: a voice memo's transcript reads as its message");
        let a: Value = serde_json::from_str(prompt_answer(&m, "a1", "ab.12", "c0").trim_end()).unwrap();
        assert_eq!(a["event"]["source"]["chat_topic"], json!(SIMPLEX_TOPIC), "an answer's too: the session's pin holds");
        let plain: Value = serde_json::from_str(inbound(&Inbound { topic: topic(false), ..m.clone() }, "b2").trim_end()).unwrap();
        assert!(plain["event"]["source"].get("chat_topic").is_none(), "any other chat: none");
        assert!(SIMPLEX_TOPIC.len() < 80 && !SIMPLEX_TOPIC.contains(['\n', '`', '"']), "one short plain line: {SIMPLEX_TOPIC}");
    }

    /// A side question's answer is read by its glyph line, in every
    /// locale of v0.21.6 (`💬 /btw: "…"`, `💬 /btw : « … »`, `💬 /btw:「…」`);
    /// its start (`💬 Side question: …`) answers the question's own message.
    /// Goal (FIN-1293): a Telegram door's chat is Telegram to Hermes; any
    /// other door's chat, or a chat that is no door, is `relay`. Either's
    /// turn ends at either set of reactions.
    #[test]
    fn a_telegram_doors_chat_is_telegram_to_hermes() {
        assert_eq!(platform(Some("telegram")), TELEGRAM);
        for door in [None, Some("slack"), Some("simplex"), Some("Telegram"), Some("")] {
            assert_eq!(platform(door), PLATFORM, "{door:?}");
        }
        // either set ends any chat's turn (Hermes may say Telegram's in a
        // chat it once heard say telegram)
        assert!(done(DONE) && done(TELEGRAM_DONE) && failed(FAILED) && failed(TELEGRAM_FAILED));
        for neither in [STARTED, "❓", "✔️", "👌", ""] {
            assert!(!done(neither) && !failed(neither), "{neither:?}");
        }
        assert!(!done(FAILED) && !done(TELEGRAM_FAILED) && !failed(DONE) && !failed(TELEGRAM_DONE));
        assert_eq!(PLATFORMS[0], PLATFORM, "the default first: the descriptor's, and the first hello's");
        assert!(PLATFORMS.contains(&TELEGRAM));
    }

    #[test]
    fn a_side_questions_answer() {
        for yes in ["💬 /btw: \"which file?\"\n\nmain.rs", "💬 /btw : « quel fichier »\n\nmain.rs", "  💬 /btw:「どの」\n\nmain.rs", "❌ /btw failed: \"x\"\nno model", "❌ A /btw sikertelen: \"x\"\nno"] {
            assert!(btw_answer(yes), "{yes}");
        }
        for no in ["💬 Side question: \"which file?\"", "/btw which file?", "echo: 💬 /btw", "❌ the turn failed", "💬 hello\n/btw"] {
            assert!(!btw_answer(no), "{no}");
        }
    }

    #[test]
    fn profiles_are_hermes_ids() {
        assert_eq!(profile("juniper--k3x9"), "juniper--k3x9", "a fragment's name is one as it is");
        assert_eq!(profile("Juniper.Paul"), "juniper-paul");
        assert_eq!(profile("-x.y"), "a-x-y");
        assert_eq!(profile("default"), "default-agent");
        let long = format!("{}--k3x9", "a".repeat(80));
        let p = profile(&long);
        assert!(p.len() <= 64 && valid_profile(&p), "{p}");
        assert_ne!(p, profile(&format!("{}--k3x9", "a".repeat(81))), "two long names, two profiles");
        assert_eq!(split_chat_id(&chat_id("talk--k3x9", "juniper--k3x9", None)), Some(("talk--k3x9", "juniper--k3x9")));
        // a room's: a session of its own, in the same chat of the same agent
        assert_eq!(chat_id("slack--k3x9", "juniper--k3x9", Some("C0123")), "slack--k3x9/juniper--k3x9/C0123");
        assert_eq!(split_chat_id(&chat_id("slack--k3x9", "juniper--k3x9", Some("C0123"))), Some(("slack--k3x9", "juniper--k3x9")));
        assert_ne!(session_key("juniper--k3x9", PLATFORM, &chat_id("slack--k3x9", "juniper--k3x9", Some("C0123"))), session_key("juniper--k3x9", PLATFORM, &chat_id("slack--k3x9", "juniper--k3x9", Some("D0456"))));
        assert_ne!(session_key("juniper--k3x9", PLATFORM, &chat_id("slack--k3x9", "juniper--k3x9", Some("C0123"))), session_key("juniper--k3x9", PLATFORM, &chat_id("slack--k3x9", "juniper--k3x9", None)));
        assert_eq!(room_of_chat_id(&chat_id("slack--k3x9", "juniper--k3x9", Some("C0123"))), Some("C0123"));
        assert_eq!(room_of_chat_id(&chat_id("slack--k3x9", "juniper--k3x9", None)), None);
        assert_eq!(room_of_chat_id("slack--k3x9/juniper--k3x9/../x"), None);
        assert_eq!(split_chat_id("nochat"), None);
    }

    /// A step is a tool call's observed end, its outcome as observed: a
    /// frame without what makes one, or naming an outcome not ours, is none.
    #[test]
    fn a_step_is_an_observed_end() {
        for (status, ok) in [("completed", true), ("failed", false), ("timed_out", false), ("cancelled", false), ("blocked", false)] {
            let v = json!({ "turn": "t-1", "tool": "terminal", "args": "ls", "excerpt": "Exit code: 0", "tool_call_id": "call_1", "status": status, "duration_ms": 12 });
            let (turn, step) = observed_tool(&v).expect(status);
            assert_eq!(crate::records::turn_step(&turn, 1, &step), json!({ "kind": "turn.step", "turn": "t-1", "step": 1, "tool": "terminal", "category": "shell", "args": "ls", "ok": ok, "excerpt": "Exit code: 0", "tool_call_id": "call_1", "status": status, "duration_ms": 12 }));
        }
        let bare = json!({ "turn": "t-1", "tool": "memory", "tool_call_id": "call_1", "status": "completed", "duration_ms": 1 });
        assert_eq!(observed_tool(&bare).map(|(_, s)| (s.args, s.excerpt, s.category)), Some((String::new(), String::new(), Category::Memory)));
        for (field, bad) in [("status", json!("timeout")), ("status", json!("ok")), ("turn", json!("")), ("tool_call_id", json!("a b")), ("tool", json!("")), ("duration_ms", json!(-1))] {
            let mut v = bare.clone();
            v[field] = bad;
            assert!(observed_tool(&v).is_none(), "{v}");
        }
        assert!(observed_tool(&json!({ "working": true })).is_none());
        assert_eq!(category_of("browser_snapshot"), Category::Browser);
        assert_eq!(category_of("invented_tool"), Category::Other);
        assert_eq!(uncursored("Hello ▉"), ("Hello", true));
    }
}

