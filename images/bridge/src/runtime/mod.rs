//! The runtime side of the bridge: whatever runs the agents. The bridge's
//! core speaks only these commands and events; each runtime translates them
//! into its own protocol. These ship here:
//!
//! - `relay`: Hermes' Relay (docs/bridge.md, "Hermes' Relay"). Hermes
//!   dials the bridge, which is its connector.
//! - `claude`, `codex` and `antigravity`: the person's own Claude Code,
//!   Codex and Antigravity, each a wire on one core for the coding agents'
//!   CLIs (`cli`; docs/bridge.md, "The coding agents' CLIs").
//! - `script`: a deterministic scripted agent (the stub image), so the
//!   platform's lanes run without any agent runtime at all.
//!
//! Another runtime brings its own module here, or its own bridge: nothing
//! the platform does depends on which one runs (docs/cloudflare-v1.md, the
//! rule).
//!
//! A runtime owns the in-flight turn (lesson 1): the bridge hands it a turn
//! once, and hears back. It never talks to the fragment API: the bridge
//! downloads a turn's attachments before handing it, and uploads a reply's.
//! A turn is handed only in the life that claimed it (docs/chat-records.md,
//! `turn.start`), and a turn is claimed only while its agent's runtime says
//! it can take one (`Event::Connected`).
//!
//! A bridge runs one or more runtimes (`Runtimes`), each by the name agents
//! give it: an agent's `agent.json` `runtime` (`named`), `DEFAULT` when it
//! names none. Its turns go to that runtime, and that runtime's menu is its
//! commands (docs/bridge.md, "Which runtime runs an agent").

pub mod antigravity;
pub mod claude;
pub mod cli;
pub mod codex;
pub mod relay;
pub mod script;

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;

use tokio::sync::{mpsc, watch};

use crate::records::{PromptOption, Step};

/// The runtime an agent whose `agent.json` names none runs (Paul,
/// 2026-10-30: "`runtime: hermes` default").
pub const DEFAULT: &str = "hermes";

/// A runtime's name, as agents give it: `^[a-z0-9-]{1,32}$`.
pub fn valid_name(s: &str) -> bool {
    (1..=32).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The runtime an agent's `agent.json` names (its `runtime`), from its bytes
/// as the platform answered them (none: there is no file). `None`: it names
/// none, so it runs `DEFAULT`; a file that is not JSON names none, as its
/// `home` does (`api::Home::of`). A value that is no runtime's name (not a
/// string, or not `valid_name`) is kept as it is, cut to 64 bytes: no
/// runtime is run by it, so the agent's turns are refused saying so, never
/// handed to the default.
pub fn named(agent_json: Option<&[u8]>) -> Option<String> {
    let v: serde_json::Value = serde_json::from_slice(agent_json?).ok()?;
    match &v["runtime"] {
        serde_json::Value::Null => None,
        serde_json::Value::String(s) => Some(crate::records::cut_bytes(s, RUNTIME_NAMED_MAX_BYTES)),
        other => Some(crate::records::cut_bytes(&other.to_string(), RUNTIME_NAMED_MAX_BYTES)),
    }
}

/// What `named` keeps of an `agent.json`'s `runtime`, at most.
pub const RUNTIME_NAMED_MAX_BYTES: usize = 64;

/// What an agent's `agent.json` asks of Claude Code (`"claude": {"model",
/// "effort"}`; Paul, 2026-11-02): each none, Claude Code's own, and each
/// passed to its sessions as is (`--model`, `--effort`), so its own names
/// (`opus`, `sonnet`, `haiku`, `fable`, or a model's full name; `low` to
/// `max`) track Anthropic's latest with no release of ours.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ClaudeSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

/// Claude Code's effort levels (`claude --help`, 2.1.316: `--effort
/// <level>`).
pub const CLAUDE_EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

impl ClaudeSettings {
    pub fn is_default(&self) -> bool {
        *self == ClaudeSettings::default()
    }

    /// From an agent's `agent.json` bytes (none: there is no file): its
    /// `claude` object's `model`, when it can be a model's name (an alias or
    /// a full name: `^[A-Za-z0-9][A-Za-z0-9._\[\]-]{0,63}$`, never a flag),
    /// and its `effort`, when it is one of `CLAUDE_EFFORTS`. Anything else
    /// is none: Claude Code's own.
    pub fn of(agent_json: Option<&[u8]>) -> ClaudeSettings {
        let Some(v) = agent_json.and_then(|b| serde_json::from_slice::<serde_json::Value>(b).ok()) else { return ClaudeSettings::default() };
        let model = v["claude"]["model"].as_str().filter(|m| {
            (1..=64).contains(&m.len()) && m.as_bytes()[0].is_ascii_alphanumeric() && m.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-[]".contains(&b))
        });
        let effort = v["claude"]["effort"].as_str().filter(|e| CLAUDE_EFFORTS.contains(e));
        ClaudeSettings { model: model.map(str::to_string), effort: effort.map(str::to_string) }
    }
}

/// The runtimes a bridge runs, each with the name agents give it, in the
/// order they start: at most `limits::RUNTIMES_MAX`, each name once.
pub struct Runtimes(Vec<(String, Box<dyn Runtime>)>);

impl Runtimes {
    pub fn new() -> Runtimes {
        Runtimes(Vec::new())
    }

    /// Adds `runtime`, run for the agents that name `name`.
    pub fn with(mut self, name: &str, runtime: Box<dyn Runtime>) -> Runtimes {
        assert!(valid_name(name), "a runtime's name: {name:?}");
        assert!(self.0.iter().all(|(n, _)| n != name), "a runtime is run once: {name}");
        assert!(self.0.len() < crate::limits::RUNTIMES_MAX, "a bridge runs at most {} runtimes", crate::limits::RUNTIMES_MAX);
        self.0.push((name.to_string(), runtime));
        self
    }

    pub fn into_inner(self) -> Vec<(String, Box<dyn Runtime>)> {
        assert!(!self.0.is_empty(), "a bridge runs a runtime");
        self.0
    }
}

impl Default for Runtimes {
    fn default() -> Runtimes {
        Runtimes::new()
    }
}

/// One runtime, run for the agents that name none (`DEFAULT`).
impl From<Box<dyn Runtime>> for Runtimes {
    fn from(runtime: Box<dyn Runtime>) -> Runtimes {
        Runtimes::new().with(DEFAULT, runtime)
    }
}

/// An agent the computer runs (`GET /api/computer`'s `agents`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Agent {
    /// The agent fragment's name (`<label>--<suffix>`): who requests act as
    /// (`x-fragment-agent`).
    pub fragment: String,
    /// The agent's identity (its fragment's npub): who its records are by.
    pub identity: String,
    /// Its display name, which `@mentions` use.
    pub name: String,
    /// Its owner: the only one who answers its prompts (decision 42).
    pub owner: String,
    /// The credentials it may use now (docs/computers.md, "Connections and
    /// operator keys"): each a placeholder that names the agent, which an
    /// image puts in the environment variables named, for the computer's
    /// swap to fill on the way to the provider's hosts. The bridge sends
    /// none itself.
    #[serde(default)]
    pub credentials: Vec<Credential>,
    /// Its identity's key (64 hex), which its fragment signs as: a door's
    /// ticket is checked with it (simplex/door.rs). None from a platform
    /// before doors, which starts no link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// The runtime it runs on, as its `agent.json` names it (`named`): none,
    /// `DEFAULT`. Never the platform's: the driver reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
    /// What its `agent.json` asks of Claude Code (`ClaudeSettings::of`),
    /// read with its runtime. Never the platform's.
    #[serde(default, skip_serializing_if = "ClaudeSettings::is_default")]
    pub claude: ClaudeSettings,
}

/// One credential of an agent's (`GET /api/computer`'s `agents[].credentials`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Credential {
    pub provider: String,
    /// `connection`, `operator` or `own`.
    pub kind: String,
    /// The environment variables it goes in (the vendor's SDK's names).
    pub env: Vec<String>,
    /// `fcx_<provider>_<tag>` or `fck_<provider>_<tag>`.
    pub placeholder: String,
    /// The only hosts it is swapped for.
    pub hosts: Vec<String>,
    /// An own key's provider that serves models: its chat-completions base
    /// URL, where an agent whose `agent.json` names one of its models sends
    /// its calls, the placeholder its key.
    #[serde(default, rename = "modelBase", skip_serializing_if = "Option::is_none")]
    pub model_base: Option<String>,
    /// Multi-account connection metadata (FIN-184): present on credentials
    /// for providers that allow several accounts.
    #[serde(default, rename = "accountId", skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nickname: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub default: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub granted: Vec<String>,
}

/// What an agent whose runtime reads `AGENTS.md` (Claude Code's, Codex's,
/// Antigravity's) is told there of its owner's secrets, as our Hermes image
/// tells its agents on every turn (hermes-boot `SECRETS`): never asked for
/// in chat, the keys it may use listed first, and each asked for by the
/// name listed (FIN-1299, 2026-12-23: an agent could not tell which keys
/// it may use, and a near-miss name showed its person a paste card).
pub const SECRETS: &str = "Never ask your owner to paste a key or token in chat. Run `fragment vault list` for the keys you may use (name, hosts, whose), then `fragment vault ask <name> --why \"…\" --to <host>` by the exact name it lists: one you hold prints its stand-in at once; for any other your owner gets a card on their screen, and you a stand-in, never the value (`fragment skill`, \"A secret your person has\").";

/// The most credentials one agent is given (the platform's catalog holds
/// at most 64 providers, and multi-account connections may emit several
/// credentials for one provider).
pub const CREDENTIALS_MAX: usize = 256;

/// Subdirectory inside a Claude Code agent's config directory where per-agent
/// multi-account connection catalogs (`FRAGMENT_CONNECTIONS_FILE`) are stored,
/// keeping them outside the agent's working repository.
pub const CLAUDE_CONNECTIONS_DIR: &str = "fragment-connections";

/// Serializes an agent's multi-account connection credentials into the JSON
/// file `FRAGMENT_CONNECTIONS_FILE` points to, read by `fragment connection
/// accounts`, `fragment connection call --account`, and `GOOGLE_ACCOUNT=... gwscli`.
/// Holds placeholders only (never real credentials).
pub fn connections_json(agent: &Agent) -> String {
    let mut providers: std::collections::BTreeMap<String, Vec<serde_json::Value>> = std::collections::BTreeMap::new();
    let placeholder_ok = |p: &str| {
        (p.starts_with("fcx_") || p.starts_with("fck_"))
            && p.len() <= 128
            && p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
    };
    for c in &agent.credentials {
        if c.kind != "connection" || !placeholder_ok(&c.placeholder) {
            continue;
        }
        let Some(id) = c.account_id.as_deref().filter(|s| !s.is_empty()) else { continue };
        let mut entry = serde_json::json!({
            "id": id,
            "default": c.default,
            "placeholder": c.placeholder,
        });
        if let Some(a) = &c.account {
            entry["account"] = serde_json::Value::String(a.clone());
        }
        if let Some(n) = &c.nickname {
            entry["nickname"] = serde_json::Value::String(n.clone());
        }
        if let Some(access) = &c.access {
            entry["access"] = serde_json::Value::String(access.clone());
        }
        if !c.granted.is_empty() {
            entry["granted"] = serde_json::json!(c.granted);
        }
        providers.entry(c.provider.clone()).or_default().push(entry);
    }
    serde_json::to_string_pretty(&serde_json::json!({ "providers": providers })).expect("json")
}

/// A file on the bridge's disk: an attachment, downloaded for the runtime
/// or written by it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFile {
    pub path: PathBuf,
    pub media_type: String,
    pub name: String,
    pub size: u64,
    /// What keeps it in its scratch while any copy of it lives (a reply's
    /// file, from the relay taking it until its post is done or given up:
    /// through the event, the open reply, the post's job and a SimpleX
    /// copy alike). None where no scratch bounds it.
    pub pin: Kept,
}

/// A file kept in use (scratch.rs, `InUse`) while any clone of it lives.
/// Not part of what the file is: any two are equal.
#[derive(Debug, Clone, Default)]
pub struct Kept(pub Option<std::sync::Arc<crate::scratch::InUse>>);

impl PartialEq for Kept {
    fn eq(&self, _: &Kept) -> bool {
        true
    }
}

impl Eq for Kept {}

/// Files a person sent with an answer (`Command::Tell`, `Command::Answer`),
/// as their message names them. The driver downloads them as a turn's
/// attachments are, adds each one's name and where it is on this computer
/// to the answer's words (`with_files`), and takes them off the command
/// before the runtime hears it: a runtime takes an answer in words alone
/// (Hermes' clarify does), so its words are how the agent learns of them.
#[derive(Debug, Clone, PartialEq)]
pub struct Attached {
    /// The agent, and the chat its blobs are read from.
    pub agent: String,
    pub fragment: String,
    /// Who sent them, as the agent calls them.
    pub by_name: String,
    pub refs: Vec<crate::records::AttachmentRef>,
}

/// A message's words, then a line for each downloaded file: its original name,
/// its type, and where it is on this computer; and one for any it could not
/// read. Names are the sender's: anything but plain text in them is a space.
pub fn with_files(words: &str, by_name: &str, expected: usize, files: &[LocalFile]) -> String {
    let plain = |s: &str| s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>();
    let by = plain(by_name);
    let mut lines: Vec<String> = Vec::new();
    if !words.trim().is_empty() {
        lines.push(words.to_string());
    }
    for f in files {
        lines.push(format!("[{by} sent a file: '{}' ({}). It is on your computer at: {}]", plain(&f.name), plain(&f.media_type), f.path.display()));
    }
    let unread = expected.saturating_sub(files.len());
    if unread > 0 {
        lines.push(format!("[{by} also sent {unread} file{} that could not be read]", if unread == 1 { "" } else { "s" }));
    }
    lines.join("\n")
}

/// One of the commands a runtime takes from its agent's owner (a chat's
/// `{kind: "command"}` record, docs/chat-records.md): its menu, which the
/// bridge publishes in each chat (`commands` on `work`), and how the
/// bridge carries each. Nothing outside the menu reaches the runtime as a
/// command: a person's text that starts with `/` is a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuItem {
    /// `^[a-z0-9_-]{1,32}$`, without its `/`.
    pub name: &'static str,
    pub description: &'static str,
    /// What its argument is, for the person typing it; `None`: it takes none.
    pub args: Option<&'static str>,
    pub how: How,
    /// Words of its argument that refuse it, each with why: its turn ends
    /// saying so, and the runtime never hears it.
    pub refuse: &'static [(&'static str, &'static str)],
}

/// How the bridge carries a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// A turn of its own, queued as a message's is: the runtime is handed
    /// `/<name> <args>` as the turn's text, said as it is
    /// (`TurnStart::command`).
    Turn,
    /// Stops the agent's running turn in the chat, whoever asked it, and
    /// ends its waiting ones there (they never run). No turn of its own.
    Stop,
    /// As `Stop`, then a turn of its own: a new session for the chat.
    Restart,
    /// Its argument is a message (a turn like any); with none, a `Turn`.
    Message,
    /// Its argument goes into the agent's running turn in the chat at once
    /// (`Command::Aside`); with no turn running, it is a message.
    Steer,
    /// Said beside whatever runs, at once, no turn of its own
    /// (`Command::Aside`): what the runtime answers is a message of its own.
    Aside,
}

/// The message a person's message quotes (`reply_to`), as the runtime is
/// handed it: read from the chat by the driver before the turn is handed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quote {
    /// The quoted record's id to the runtime (its turn id, as if it were one).
    pub id: String,
    /// Its text, at most `limits::QUOTE_TEXT_MAX_BYTES` (a file without
    /// words, its name).
    pub text: String,
    /// It is the agent's own.
    pub own: bool,
}

/// A turn handed to a runtime.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnStart {
    pub turn: String,
    pub agent: Agent,
    /// The chat the turn answers in.
    pub fragment: String,
    /// The chat's label, for the runtime to call it by.
    pub chat_name: String,
    /// The record that started it (its seq in its channel).
    pub seq: u64,
    /// Who asked, and what the runtime calls them.
    pub asker: String,
    pub asker_name: String,
    pub text: String,
    /// The message's attachments, as the record names them.
    pub attachments: Vec<crate::records::AttachmentRef>,
    /// The fragment whose blobs they are, when not the turn's chat: an
    /// answer's are the chat its question was asked in.
    pub attachments_in: Option<String>,
    /// A card's answer read after its turn was gone, this turn its own
    /// (`LateCard`): none for any other turn.
    pub late: Option<LateCard>,
    /// The same attachments on disk (the driver downloads them before the
    /// runtime hears of the turn).
    pub files: Vec<LocalFile>,
    /// A routine (its agent's cron) rather than a person's message.
    pub routine: bool,
    /// Where the turn's claim (its `turn.start`) is on its chat's `work`:
    /// the journal before it says what the turn is told (`note`). `None`
    /// when the platform's answer did not say.
    pub claim_seq: Option<u64>,
    /// What the runtime tells the agent before the message, once
    /// (docs/computers.md, Durability, P5): its turn before this one in this
    /// chat was cut by a restart, what that turn was asked, the steps and
    /// replies the journal recorded of it, and to check what was done before
    /// doing any of it again. Built from the chat's journal alone
    /// (crate::note), by the driver, before the runtime hears of the turn;
    /// `None` when that turn ended any other way. Every runtime is handed
    /// it: Relay as the inbound's read-only `context`, the scripted agent
    /// echoes it. It also tells the chat, when the runtime's memory of it
    /// is behind (crate::seen).
    pub note: Option<String>,
    /// How old its message is, in plain words, when it is handed long after
    /// it was said (crate::note, `age`): the driver puts it first in
    /// `note`, before a card's or a cut turn's. Its own field, as `note`
    /// set by the engine means a card's, in the cut note's place.
    pub age: Option<String>,
    /// Its computer's disk is filling (crate::note, `disk`): told once at
    /// each agent's next turn after each read that finds it so; the driver
    /// puts it first in `note`.
    pub disk: Option<String>,
    /// Its text is a command of the runtime's menu (`/<name> <args>`), said
    /// to it as it is; a message's never is.
    pub command: bool,
    /// The seq on `chat` of the message the turn's message quotes, and that
    /// message (`quote`, read by the driver before the turn is handed;
    /// `None` when it could not be read, or is no message).
    pub reply_to: Option<u64>,
    pub quote: Option<Quote>,
    /// Its chat is its owner's SimpleX chat while linked (`Engine::mirror`):
    /// what the agent says there reaches their phone, whatever started the
    /// turn. Relay tells its agent so in that chat's session
    /// (`relay::wire::SIMPLEX_TOPIC`).
    pub simplex: bool,
    /// It continues the turn named, which a restart cut (engine.rs,
    /// `continue_turn`): its note is that turn's, by its id (driver.rs,
    /// `cut_note`); said by the computer, never as its asker's words.
    pub continues: Option<String>,
    /// The room of the agent's door it was said in (docs/chat-records.md,
    /// "A message heard in a room"), by the door's id for it: a runtime
    /// keeps a conversation per room of a chat (`conversation`), so one
    /// room's talk never sits in another's.
    pub room: Option<String>,
    /// What it is told of that room (note.rs, `place`): where it is, whose
    /// words they are, and what was said there just before. The driver
    /// puts it in `note`, before the journal's.
    pub place: Option<String>,
}

impl TurnStart {
    /// The conversation its runtime keeps it in: its chat's, or, said in a
    /// room of the agent's door, that room's (`<chat>/<room>`).
    pub fn conversation(&self) -> String {
        match &self.room {
            Some(room) => format!("{}/{room}", self.fragment),
            None => self.fragment.clone(),
        }
    }
}

/// What the bridge asks of a runtime.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Start(Box<TurnStart>),
    /// The turn's asker pressed Stop.
    Stop { turn: String },
    /// A prompt's answer (`option`), or its expiry (`None`): only ever once
    /// per prompt. `seq` is the answering record's (a fresh message id).
    /// `words`: what was typed for an option answered in words, on its card
    /// or as a message in its chat (that option's answer). `attached`: the
    /// files sent with such a message, which the driver puts in its words
    /// and takes off (`Attached`), giving the downloaded files as `files`,
    /// as `Tell`'s. `voice`: that message is a voice memo alone, which a
    /// runtime that hears audio answers the option with what it hears (the
    /// relay's), as `Tell`'s.
    Answer { turn: String, prompt: String, option: Option<String>, seq: u64, by: String, words: Option<String>, attached: Option<Attached>, files: Vec<LocalFile>, voice: bool },
    /// The bridge ended the turn itself (it went quiet too long, or its
    /// agent left): forget it.
    Forget { turn: String },
    /// The asker's next message in the turn's chat, while the turn asked
    /// them something to answer in words (`Event::Asked`): the answer,
    /// handed to the running turn at once, never a turn of its own. `seq`
    /// is the message's record (a fresh message id). Its words, its files
    /// or both: `attached`, which the driver downloads, names in its words
    /// and takes off (`Attached`): a runtime never sees them here, but gets
    /// the downloaded files as `files`, as a turn's start does
    /// (`TurnStart::files`). `voice`: the answer is a voice memo alone (no
    /// words, every file audio), which a runtime that hears audio answers
    /// with what it hears (the relay's), its question open until the turn
    /// goes on (`Turn::hearing`).
    Tell { turn: String, seq: u64, by: String, by_name: String, text: String, attached: Option<Attached>, files: Vec<LocalFile>, voice: bool },
    /// A command of the menu said in the agent's chat at once, beside
    /// whatever turn runs there, no turn of its own (`How::Steer` into the
    /// running turn `turn`, `How::Aside`): `/<name> <args>`, its id the
    /// record's (a turn id, as if it were one). What the runtime answers it
    /// with is a message of its own (`Event::Say`).
    /// `simplex`: its chat is its owner's SimpleX chat, as a turn's is
    /// (`TurnStart::simplex`).
    Aside { agent: String, fragment: String, chat_name: String, simplex: bool, turn: Option<String>, id: String, by: String, by_name: String, text: String },
}

/// What a runtime tells the bridge. Every event but `Connected`, `Say`,
/// `Notice` and a helper's end names its turn; one for a turn the bridge no
/// longer holds is dropped.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The runtime has work outside a chat turn (delegated children).
    /// Live only: a new bridge life starts with no such work.
    Working(bool),
    /// The runtime can take turns now (true), or cannot (false). The bridge
    /// claims a turn only while it can, so a turn claimed is one the runtime
    /// is there to run (Relay: Hermes has dialed and said hello). A runtime
    /// that can always take one says so as it starts.
    Connected(bool),
    /// The reply being written, its whole text so far (shown live, never
    /// stored).
    Draft { turn: String, text: String },
    /// Reply `part` (from 1, in order) of the turn, its whole text now. A
    /// later part, a step, a prompt, or the end posts it.
    Reply { turn: String, part: u32, text: String },
    /// Reply `part`, if still open, is interim: the turn worked on after it
    /// (its step came before it, and a later reply says so). A part posted
    /// already stays as it was.
    Interim { turn: String, part: u32 },
    /// A file reply `part` carries (opened empty if it was not).
    Attachment { turn: String, part: u32, file: LocalFile },
    /// Reply `part` taken back before it was posted.
    Retract { turn: String, part: u32 },
    /// A tool call the model asked for, before it runs (`records::Call`):
    /// its intent, recorded so a turn cut while it ran is told of it.
    Called { turn: String, call: crate::records::Call },
    /// A tool call, ended.
    Step { turn: String, step: Step },
    /// A question with buttons; the turn waits for its answer.
    Prompt { turn: String, prompt: String, text: String, options: Vec<PromptOption>, ttl_ms: Option<u64> },
    /// The turn asked its asker something to answer in words (the question
    /// itself is a reply part before this): it waits, running, for their
    /// next message in its chat, which the bridge hands it (`Command::Tell`)
    /// instead of queueing it as a turn behind this one.
    Asked { turn: String },
    /// The runtime holds the turn in its own memory now (Relay: Hermes
    /// acked its inbound; Claude Code: its process was given the message;
    /// the scripted agent: at once): the marker of its memory may name it
    /// (crate::seen; the driver's, never the engine's).
    Taken { turn: String },
    /// The turn is over.
    End { turn: String, outcome: crate::records::Outcome },
    /// Something the runtime said with no turn running (a reminder it set):
    /// posted as a turn of its own in that chat, in the room of the agent's
    /// door its conversation is (`TurnStart::room`), if one.
    Say { agent: String, fragment: String, text: String, files: Vec<LocalFile>, room: Option<String> },
    /// A notice of the runtime's about the agent's work in a chat, neither a
    /// step nor a reply (it seems stuck, its context was compressed, it
    /// updated its memory): the agent's turn running there, or, with none,
    /// the last that ran there in this life, posts it (`turn.notice`).
    Notice { agent: String, fragment: String, category: crate::records::NoticeCategory, text: String },
    /// A helper (a child the runtime delegated work to), by the runtime's
    /// own id for it: started by a running turn, with its task, or ended
    /// (its chat's set, `turn.helpers`). Its end names no turn: it may come
    /// long after its turn's.
    Child { child: String, change: ChildChange },
}

/// What became of a helper (`Event::Child`).
#[derive(Debug, Clone, PartialEq)]
pub enum ChildChange {
    Started { turn: String, goal: String },
    Ended,
}

/// Why a runtime stopped.
#[derive(Debug)]
pub enum RuntimeError {
    /// It could not listen (Relay's port), or read its configuration.
    Setup(String),
    /// Its loop failed for good.
    Failed(String),
}

impl std::fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RuntimeError::Setup(m) => write!(f, "runtime setup: {m}"),
            RuntimeError::Failed(m) => write!(f, "runtime failed: {m}"),
        }
    }
}

/// A card answered after the turn that asked it was gone (a sleep, a
/// restart: cards.rs), as the fresh turn of that answer carries it: which
/// card (`prompt`, its id as its runtime asked it), which of its options,
/// and what the asking turn was asked (its cause's words, if any). A
/// runtime that acts on its own cards' answers reads this, never the
/// fresh turn's words (Alex on #901).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LateCard {
    pub prompt: String,
    pub option: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
}

/// A runtime's two queues, the bridge's shutdown signal, and the hold.
pub struct RuntimeIo {
    pub commands: mpsc::Receiver<Command>,
    pub events: mpsc::Sender<Event>,
    pub shutdown: watch::Receiver<bool>,
    /// Whether the platform holds the computer now, for a save
    /// (docs/computers.md, "The hold"): a runtime quiets what of its own
    /// runs outside its turns (a turn already running may run on).
    pub held: watch::Receiver<bool>,
    /// How many things of the runtimes' own the hold's answer waits on, each
    /// counted while it runs outside a turn under a hold or not: the bridge
    /// answers only at none. One with nothing outside its turns counts none.
    pub unquiet: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

pub type RuntimeFuture = Pin<Box<dyn Future<Output = Result<(), RuntimeError>> + Send>>;

/// An agent runtime the bridge drives.
pub trait Runtime: Send + 'static {
    /// Its name in the log and in `--runtime`.
    fn name(&self) -> &'static str;
    /// The commands it takes from its agents' owners (none by default).
    fn menu(&self) -> &'static [MenuItem] {
        &[]
    }
    /// It hears a voice memo given as an answer (`Command::Tell`'s and
    /// `Command::Answer`'s `voice`): it answers with what it hears in it,
    /// or, hearing nothing, keeps its question waiting (the relay's: Hermes
    /// transcribes it). One that does not (by default) takes the memo as
    /// its file's line, a written answer.
    fn hears(&self) -> bool {
        false
    }
    /// Where it keeps an agent's memory of its chats, by the agent's
    /// fragment: the bridge keeps what it last handed it in each chat there
    /// (crate::seen), so a rollback or a loss of that memory takes the
    /// marker too, and the turn after is told the chat. `None`: it keeps
    /// none, and is never told one.
    fn memory(&self) -> Option<Memory> {
        None
    }
    /// Runs until `shutdown` turns true (then returns promptly: the whole
    /// bridge has `limits::SHUTDOWN_MS_MAX`), or fails for good.
    fn run(self: Box<Self>, io: RuntimeIo) -> RuntimeFuture;
}

/// Where a runtime keeps an agent's memory of its chats, by the agent's
/// fragment (`Runtime::memory`).
pub type Memory = std::sync::Arc<dyn Fn(&str) -> PathBuf + Send + Sync>;

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, at: &str) -> LocalFile {
        LocalFile { path: PathBuf::from(at), media_type: "image/png".into(), name: name.into(), size: 1, pin: Default::default() }
    }

    /// Goal: an agent's runtime is its `agent.json`'s `runtime`. Absent (no
    /// file, no field, `null`, a file that is not JSON): it names none, and
    /// runs the default. Anything else is kept as its name, cut to 64 bytes,
    /// so a value that is no runtime's is refused, never run as the default.
    #[test]
    fn an_agents_runtime_is_what_its_agent_json_names() {
        assert_eq!(named(None), None);
        assert_eq!(named(Some(b"{\"tier\":\"cheap\"}")), None);
        assert_eq!(named(Some(b"{\"runtime\":null}")), None);
        assert_eq!(named(Some(b"not json")), None);
        assert_eq!(named(Some(b"{\"runtime\":\"claude\"}")).as_deref(), Some("claude"));
        assert_eq!(named(Some(b"{\"runtime\":7}")).as_deref(), Some("7"));
        let long = format!("{{\"runtime\":\"{}\"}}", "x".repeat(100));
        assert_eq!(named(Some(long.as_bytes())).map(|n| n.len()), Some(64));
        // what it asks of Claude Code: its own names, else Claude Code's own
        let of = |j: &str| ClaudeSettings::of(Some(j.as_bytes()));
        assert_eq!(of(r#"{"runtime":"claude","claude":{"model":"sonnet","effort":"high"}}"#), ClaudeSettings { model: Some("sonnet".into()), effort: Some("high".into()) });
        assert_eq!(of(r#"{"claude":{"model":"claude-haiku-5-5"}}"#).model.as_deref(), Some("claude-haiku-5-5"));
        assert_eq!(of(r#"{"claude":{"model":"sonnet[1m]"}}"#).model.as_deref(), Some("sonnet[1m]"));
        for e in CLAUDE_EFFORTS {
            assert_eq!(of(&format!(r#"{{"claude":{{"effort":"{e}"}}}}"#)).effort.as_deref(), Some(e));
        }
        assert!(ClaudeSettings::of(None).is_default() && of("not json").is_default() && of(r#"{"tier":"cheap","model":"x"}"#).is_default(), "none: Claude Code's own");
        // invalid: a flag, a space, too long, not a string, an effort of no level
        for bad in [r#"{"claude":{"model":"--dangerously-skip-permissions"}}"#, r#"{"claude":{"model":"so net"}}"#, r#"{"claude":{"model":7}}"#, r#"{"claude":{"model":""}}"#, r#"{"claude":{"effort":"extreme"}}"#, r#"{"claude":{"effort":"HIGH"}}"#, r#"{"claude":"sonnet"}"#] {
            assert!(of(bad).is_default(), "{bad}");
        }
        assert!(of(&format!(r#"{{"claude":{{"model":"{}"}}}}"#, "a".repeat(65))).is_default());
        assert!(valid_name(DEFAULT) && valid_name("codex") && !valid_name("Claude") && !valid_name("") && !valid_name(&"a".repeat(33)));
    }

    /// Goal: a bridge runs each runtime once, by a valid name, at most
    /// `RUNTIMES_MAX`; one runtime alone is the default's.
    #[test]
    fn runtimes_are_named_once() {
        let script = || -> Box<dyn Runtime> { Box::new(script::Script { config: script::ScriptConfig { pace: std::time::Duration::ZERO, scratch: PathBuf::from("/tmp/x"), data: PathBuf::from("/tmp/y"), memory: None } }) };
        let one: Runtimes = script().into();
        assert_eq!(one.into_inner().iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), vec![DEFAULT]);
        assert!(std::panic::catch_unwind(|| Runtimes::new().with("a", script()).with("a", script())).is_err(), "twice");
        assert!(std::panic::catch_unwind(|| Runtimes::new().with("No", script())).is_err(), "not a name");
        let full = (0..crate::limits::RUNTIMES_MAX).fold(Runtimes::new(), |r, i| r.with(&format!("r{i}"), script()));
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| full.with("more", script()))).is_err(), "past the bound");
    }

    /// Goal: an answer's words name each file sent with it and where it is
    /// on the computer, a line each after the words (files alone: no words
    /// line); those not downloaded are counted; a sender's name or a file's
    /// that would break a line is one line still.
    #[test]
    fn an_answers_files_are_named_in_its_words() {
        let a = file("a.png", "/tmp/bridge-media/aa");
        let line = "[paul sent a file: 'a.png' (image/png). It is on your computer at: /tmp/bridge-media/aa]";
        assert_eq!(with_files("these", "paul", 1, std::slice::from_ref(&a)), format!("these\n{line}"));
        assert_eq!(with_files(" ", "paul", 1, std::slice::from_ref(&a)), line, "files alone");
        assert_eq!(with_files("", "paul", 3, std::slice::from_ref(&a)).lines().last(), Some("[paul also sent 2 files that could not be read]"));
        assert_eq!(with_files("ok", "paul", 1, &[]), "ok\n[paul also sent 1 file that could not be read]", "one unread, said so");
        let odd = with_files("", "pa\nul", 1, &[file("a]\n[b.png", "/tmp/x")]);
        assert_eq!(odd.lines().count(), 1, "{odd}");
    }

    #[test]
    fn connections_json_lists_multi_account_credentials_only() {
        let a = Agent {
            fragment: "juniper--k3x9".into(),
            identity: "npub1j".into(),
            name: "juniper".into(),
            owner: "npub1p".into(),
            credentials: vec![
                Credential {
                    provider: "google".into(),
                    kind: "connection".into(),
                    env: vec!["GOOGLE_OAUTH_ACCESS_TOKEN".into()],
                    placeholder: "fcx_google_0001".into(),
                    hosts: vec!["www.googleapis.com".into()],
                    model_base: None,
                    account_id: Some("data_1".into()),
                    account: Some("work@acme.com".into()),
                    nickname: Some("Work".into()),
                    default: true,
                    access: Some("write".into()),
                    granted: vec!["gmail".into()],
                },
                Credential {
                    provider: "google".into(),
                    kind: "connection".into(),
                    env: vec![],
                    placeholder: "fcx_google_0002".into(),
                    hosts: vec!["www.googleapis.com".into()],
                    model_base: None,
                    account_id: Some("data_2".into()),
                    account: Some("me@gmail.com".into()),
                    nickname: Some("Personal".into()),
                    default: false,
                    access: Some("read".into()),
                    granted: vec![],
                },
                Credential {
                    provider: "perplexity".into(),
                    kind: "operator".into(),
                    env: vec!["PERPLEXITY_API_KEY".into()],
                    placeholder: "fck_perplexity_0001".into(),
                    hosts: vec!["api.perplexity.ai".into()],
                    model_base: None,
                    account_id: None,
                    account: None,
                    nickname: None,
                    default: false,
                    access: None,
                    granted: vec![],
                },
            ],
            key: None,
            runtime: None,
            claude: Default::default(),
        };
        let v: serde_json::Value = serde_json::from_str(&connections_json(&a)).unwrap();
        let google = v["providers"]["google"].as_array().unwrap();
        assert_eq!(google.len(), 2);
        assert_eq!(google[0]["id"], "data_1");
        assert_eq!(google[0]["nickname"], "Work");
        assert_eq!(google[0]["default"], true);
        assert_eq!(google[0]["placeholder"], "fcx_google_0001");
        assert_eq!(google[1]["id"], "data_2");
        assert_eq!(google[1]["default"], false);
        assert!(v["providers"].get("perplexity").is_none());
    }
}
