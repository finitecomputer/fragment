//! The `relay` runtime: the bridge as Hermes' Relay connector (decision 21;
//! the wire in `wire`). Hermes' one multiplexed gateway dials
//! `ws://<listen>/relay` with its token; the bridge hands it each turn as an
//! inbound message routed to the agent's profile, and turns what Hermes
//! sends back into the bridge's runtime events:
//!
//! - a reply streams as `draft` frames, then arrives as a `send` that
//!   answers the turn's message: a reply part;
//! - a step is a tool call's end, which our image's plugin says on the
//!   activity socket (`activity_connection`); progress text is none;
//! - a call the model asked for is its intent (`turn.call`), which the
//!   plugin says on that socket before Hermes runs any call of the
//!   response (Hermes' `post_api_request`);
//! - a helper (a delegated child) is said beside its work's `working` as
//!   it starts and stops (Hermes' `subagent_start`, `subagent_stop`):
//!   `Event::Child`, its start naming its turn, its end only the child;
//! - a `send` answering nothing that starts with a notice glyph (`💾`,
//!   `⚠️`, `⏳`, …: `wire::NOTICES`) is a notice (`Event::Notice`), with a
//!   turn running or not (its review comes after its turn's `✅`);
//! - the model's text beside a tool call arrives as a reply too (Hermes
//!   ends a draft segment at every tool boundary with such a `send`), and is
//!   one, whole: the engine posts it before the step that follows (Paul,
//!   2026-10-24: everything the agent says is a reply in the chat). The
//!   two sockets keep no order between them: a step that reaches the bridge
//!   while those words still stream waits for them (at most
//!   `limits::STEP_HOLD_MS`), so they post before it; words that come after
//!   a step that had none are its, late, or the turn's next, and another
//!   reply after them says which (`Inflight::late_reply`); and while a
//!   reply's image links are fetched, everything of its turn after it (its
//!   steps, a later reply, a card, a file, its end) waits in order, so the
//!   reply keeps its files and no later part is sealed out of turn
//!   (`Inflight::queue`);
//! - an approval is a `prompt` frame; the owner's answer goes back as an
//!   inbound `prompt_response`, at once, mid-turn;
//! - a question to answer in words (an open `clarify`, `❓ …`, or the
//!   `✏️ Type your answer:` after "Other") is a `send`: a reply part, and
//!   the turn asks (`Event::Asked`); the asker's next message comes back as
//!   an inbound in the same chat at once (`Command::Tell`), which Hermes'
//!   clarify intercept takes as the answer mid-turn; files sent with it
//!   come as lines of its words (the driver's), as the clarify takes words
//!   alone, and its audio as its media too, which Hermes transcribes and
//!   answers the clarify with (its `_prepare_clarify_reply_text`: a voice
//!   memo's words are the answer, and one it hears nothing in leaves the
//!   question open). A clarify card's owner's message is its "Other" with those
//!   words (`Command::Answer`): the answer, then the words. A Stop while it asks,
//!   or while a clarify's card of choices is open, interrupts, then answers
//!   `skip` (`wire::STOP_WORDS`) so the waiting clarify lets go;
//! - `👀` on, then off as the turn ends, then `✅` or `❌` (Hermes'
//!   processing hooks; Relay has no other end): a turn ends at its `❌`, at
//!   its `✅` once it said something, and, stopped, at its `👀` off (a
//!   cancelled bracket gets neither). A message Hermes took while its
//!   gateway was starting is bracketed twice, first empty (queued behind
//!   its startup restore, then run): that `✅` ends nothing, and Hermes
//!   ends no person's turn without saying something. No clock: a bracket
//!   that never ends is the engine's idle bound's;
//! - a routine whose model answers exactly `[SILENT]` (nothing to tell)
//!   says nothing: Hermes' warning in its place (`wire::UNEXPECTED_SILENCE`,
//!   sent for every Relay message, as none says it needs no reply) is
//!   dropped for a routine's turn alone, and ends it as its words would; a
//!   person's message answered so gets it, as Hermes says it;
//! - a file is uploaded to `/relay/media`, then sent by `send_media`, or
//!   sent by a URL of its provider's, which the bridge fetches (`fetch`),
//!   answering once it has it; a reply's image links (which Hermes sends as
//!   images only from a reply it did not stream) are fetched too, and are
//!   the reply's files, its end waiting for them; a message's attachments
//!   are re-hosted at `/relay/media/<id>`;
//! - a command of the menu (`menu`) is said as it is: a turn's text
//!   (`TurnStart::command`), or beside the running turn
//!   (`Command::Aside`: `/steer`, `/btw`), whose answers (a `send`
//!   answering it, a side question's `💬 /btw: …` after) are messages of
//!   their own (`Event::Say`), never the running turn's;
//! - a message quoting another carries Hermes' quoted reply.
//!
//! Every inbound is kept until Hermes acks it and handed again on its next
//! dial (Hermes drops one it saw, by message id), but a stopped turn's: one
//! stopped or let go before Hermes took it is never handed again. A new
//! dial replaces the one before.

pub mod fetch;
pub mod menu;
pub mod wire;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use hyper::body::Incoming;
use hyper::{Method, Request, Response, StatusCode};
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::Message;

use crate::limits;
use crate::net::{self, Body};
use crate::records::{Outcome, Step};
use crate::runtime::{Command, Event, Kept, LocalFile, OwnerOnlyCheck, Runtime, RuntimeError, RuntimeFuture, RuntimeIo, TurnStart};
use crate::scratch::{InUse, NoRoom, Reservation, Scratch};
use crate::transfer::Unreceived;
use wire::{Action, FromGateway};

/// Files kept for Hermes (uploads and re-hosted attachments), at most; past
/// it the oldest go.
pub const MEDIA_KEPT_MAX: usize = 256;
/// Messages of a turn that are no reply (a notice, "Other"'s ask for
/// words, its progress) that the bridge remembers, at most (only so their
/// edits change nothing).
pub const TAKEN_KEPT_MAX: usize = 64;
/// Commands said beside a turn (`Command::Aside`) whose answers the bridge
/// still knows, at most: the oldest go (Hermes answers one at once).
pub const ASIDES_KEPT_MAX: usize = 64;

#[derive(Debug, Clone)]
pub struct RelayConfig {
    /// Where Hermes dials (`GATEWAY_RELAY_URL` is `http://<listen>`).
    pub listen: SocketAddr,
    /// `GATEWAY_RELAY_ID` and `GATEWAY_RELAY_SECRET`, the same on both sides.
    pub gateway_id: String,
    pub secret: String,
    /// Where uploads land (scratch, not `/data`), and its bytes at most
    /// (`limits::SCRATCH_MAX_BYTES`; a test's fewer).
    pub media_dir: PathBuf,
    pub media_max_bytes: u64,
    /// A file sent by URL may come over plain http from a local address (a
    /// test's fake server; `BRIDGE_MEDIA_LOCAL=allow`).
    pub media_local: bool,
    /// Hermes' home (`HERMES_HOME`): each agent's profile there is its
    /// memory of its chats (`Runtime::memory`). None: a test's Hermes that
    /// keeps none.
    pub home: Option<PathBuf>,
}

pub struct Relay {
    pub config: RelayConfig,
    /// Its port, already bound to `config.listen` (the bridge's start binds
    /// it): a port picked and let go before a bind may be another's by
    /// then, so the relay binds nothing itself.
    pub listener: std::net::TcpListener,
}

/// A file Hermes may fetch, or one it uploaded. One it uploaded (or that
/// was fetched for it) is pinned (`LocalFile::pin`) while the table keeps
/// it, Hermes may send it yet, and while any reply it was sent with is not
/// posted. A message's file is its turn's (the driver's).
#[derive(Debug, Clone)]
struct Media {
    file: LocalFile,
}

#[derive(Default)]
struct MediaTable {
    by_id: HashMap<String, Media>,
    order: Vec<String>,
    uploads: u64,
}

impl MediaTable {
    fn insert(&mut self, id: String, m: Media) {
        if self.by_id.insert(id.clone(), m).is_none() {
            self.order.push(id);
        }
        // bounded by MEDIA_KEPT_MAX: each pass lets one go (its file then
        // goes when its scratch needs the room, unless a post still uses it)
        while self.order.len() > MEDIA_KEPT_MAX {
            let old = self.order.remove(0);
            self.by_id.remove(&old);
        }
    }

    /// Lets the oldest upload go, for room: whether there was one.
    fn let_go_oldest_upload(&mut self) -> bool {
        let Some(at) = self.order.iter().position(|id| id.starts_with("up-")) else { return false };
        let id = self.order.remove(at);
        self.by_id.remove(&id);
        true
    }
}

/// Room in the relay's scratch for `size` bytes as `name`: its oldest
/// uploads let go while it is full of those in use (bounded by the table).
fn room(media: &Arc<Mutex<MediaTable>>, scratch: &Scratch, name: &str, size: u64) -> Result<Reservation, NoRoom> {
    // bounded by MEDIA_KEPT_MAX: each pass lets one upload go, or ends
    loop {
        match scratch.reserve(name, size) {
            Err(NoRoom::Full { .. }) if media.lock().expect("the media table").let_go_oldest_upload() => continue,
            other => return other,
        }
    }
}

/// What the connections tell the runtime's loop, and a file sent by URL
/// once fetched (or refused): the answer to `request` on `conn`.
enum Wire {
    /// Children run on `conn` (or none do), and a helper started or ended
    /// beside it (`wire::activity_child`).
    Activity { conn: u64, working: bool, child: Option<(String, crate::runtime::ChildChange)> },
    Call { turn: String, call: crate::records::Call },
    Tool { turn: String, step: Step },
    Connected { conn: u64, tx: mpsc::Sender<Message> },
    Frame { conn: u64, text: String },
    Closed { conn: u64 },
    Fetched { conn: u64, request: String, chat: String, caption: String, file: Result<LocalFile, String> },
    /// One of a reply's image links (its markdown, `link`), fetched or not.
    Pictured { turn: String, part: u32, link: String, file: Result<LocalFile, String> },
}

/// A turn Hermes was handed.
struct Inflight {
    start: TurnStart,
    chat: String,
    profile: String,
    order: u64,
    frame: String,
    acked: bool,
    /// Its inbound went out on a greeted connection at least once.
    sent: bool,
    /// Reply messages, by the id the bridge gave them, and their parts.
    parts: HashMap<String, u32>,
    next_part: u32,
    /// It said something: a reply, a draft, a step, a prompt, a file (so
    /// its next `✅` is its end, not the startup gate's empty bracket's).
    said: bool,
    stopped: bool,
    /// It asked its asker something to answer in words, not yet told.
    asking: bool,
    /// Its question was answered by a voice memo alone (`Command::Tell`'s
    /// `voice`), which Hermes hears or not: it is `asking` still (a Stop
    /// says `skip` to the clarify) until the turn speaks, calls or steps
    /// (`went_on`).
    hearing: bool,
    /// A clarify's card of choices is open, not yet answered.
    carded: bool,
    /// A clarify's "Other" was answered in words on its card, which went to
    /// Hermes with the answer: its `✏️ Type your answer:` that follows asks
    /// nothing.
    worded: bool,
    /// Draft frames came since its last reply `send`: words stream, and the
    /// `send` that ends them is still to come (Hermes ends a draft segment
    /// at every tool boundary with one, so the model's words before a tool
    /// call arrive as a reply, which its tool's observation can come before).
    drafting: bool,
    /// Words came since its last step, not that step's late ones: the
    /// next step's.
    worded_since_step: bool,
    /// Its last step came with no words nor any streaming: its words, if
    /// any, are still to come (its end overtook their `send`).
    unworded_step: bool,
    /// The words that came first after an unworded step: its, late, or the
    /// turn's next. A reply after them, no step between, says they were
    /// its: interim (`Event::Interim`, just before that reply).
    late_reply: Option<u32>,
    /// The turn's events (steps, replies and their files, cards, its end)
    /// that wait, in the order they came, behind what is not whole yet: a
    /// reply's image links being fetched (nothing after a reply may seal
    /// it before its files are on it), or the words a draft segment
    /// streams after its tool's observation came first (`words_at`: where in
    /// the queue those words go when their `send` comes, before the steps
    /// that came meanwhile; `held_at`, since when). Let go in order once
    /// nothing is awaited (`drain`); the words are waited for at most
    /// `limits::STEP_HOLD_MS`, the files within the fetch's own bound.
    queue: VecDeque<Event>,
    words_at: Option<usize>,
    held_at: Option<tokio::time::Instant>,
    /// Its end is said (queued behind what waits, or posted): another
    /// says nothing more.
    ending: bool,
    /// Messages that are no reply (a notice, "Other"'s ask for words, its
    /// progress): an edit of one changes nothing.
    taken: Vec<String>,
    /// Its replies' image links being fetched (`picture`), and the reply
    /// parts they are in with their text as it stands.
    pictures: usize,
    pictured: HashMap<u32, String>,
    /// Owner-only `brains.txt` roster carried on this turn; recorded into
    /// `Loop::brains_sent` only once Hermes acknowledges delivery (FIN-960).
    pending_brains: Option<String>,
}

impl Inflight {
    /// The turn spoke or stepped after a voice answer (`hearing`): Hermes
    /// heard it, and its clarify let go; a question it asks next is a new
    /// one.
    fn went_on(&mut self) {
        if self.hearing {
            self.hearing = false;
            self.asking = false;
        }
    }

    /// Something of the turn is not whole yet, so what comes after it waits.
    fn waits(&self) -> bool {
        self.pictures > 0 || self.words_at.is_some()
    }

    /// The words a draft segment streamed are not waited for any more (a
    /// question, a card, a file or the end came instead, or their wait is
    /// out): the steps that waited for them go once nothing else waits.
    fn stop_waiting_for_words(&mut self) {
        self.drafting = false;
        self.words_at = None;
        self.held_at = None;
    }

    /// A message that is no reply (its edits change nothing), the oldest
    /// let go past `TAKEN_KEPT_MAX`.
    fn take_message(&mut self, id: String) {
        if self.taken.len() >= TAKEN_KEPT_MAX {
            self.taken.remove(0);
        }
        self.taken.push(id);
    }

    /// The end a reaction on its message says (the module's doc): `❌`;
    /// `✅` once it said something; once stopped, its `👀` off or either.
    fn ended_by(&self, emoji: &str, remove: bool) -> Option<Outcome> {
        match (emoji, remove) {
            (wire::STARTED, true) | (wire::DONE | wire::FAILED, false) if self.stopped => Some(Outcome::Stopped),
            (wire::FAILED, false) => Some(Outcome::Error("Hermes' turn failed".into())),
            (wire::DONE, false) if self.said => Some(Outcome::Idle),
            _ => None,
        }
    }
}

/// A prompt's answer, kept until Hermes acks it.
struct PendingAnswer {
    buffer: String,
    frame: String,
}

impl Runtime for Relay {
    fn name(&self) -> &'static str {
        "relay"
    }

    fn menu(&self) -> &'static [crate::runtime::MenuItem] {
        menu::MENU
    }

    fn memory(&self) -> Option<crate::runtime::Memory> {
        let home = self.config.home.clone()?;
        Some(std::sync::Arc::new(move |agent: &str| wire::profile_dir(&home, agent)))
    }

    fn run(self: Box<Self>, io: RuntimeIo) -> RuntimeFuture {
        let Relay { config, listener } = *self;
        Box::pin(run(config, listener, io))
    }
}

async fn run(cfg: RelayConfig, listener: std::net::TcpListener, mut io: RuntimeIo) -> Result<(), RuntimeError> {
    let scratch = Arc::new(Scratch::new(cfg.media_dir.clone(), cfg.media_max_bytes).map_err(|e| RuntimeError::Setup(format!("{}: {e}", cfg.media_dir.display())))?);
    let listener = listener.set_nonblocking(true).and_then(|()| tokio::net::TcpListener::from_std(listener)).map_err(|e| RuntimeError::Setup(format!("listen {}: {e}", cfg.listen)))?;
    crate::ev!("relay.listening", { "listen": cfg.listen.to_string() });
    let media = Arc::new(Mutex::new(MediaTable::default()));
    let (wire_tx, mut wire_rx) = mpsc::channel::<Wire>(256);
    let conns = Arc::new(std::sync::atomic::AtomicU64::new(0));
    {
        let (cfg, media, scratch, wire_tx, conns) = (cfg.clone(), media.clone(), scratch.clone(), wire_tx.clone(), conns.clone());
        let handler = move |req: Request<Incoming>, _peer: SocketAddr| {
            let (cfg, media, scratch, wire_tx, conns) = (cfg.clone(), media.clone(), scratch.clone(), wire_tx.clone(), conns.clone());
            async move { handle(req, cfg, media, scratch, wire_tx, conns).await }
        };
        tokio::spawn(net::serve(listener, handler, io.shutdown.clone()));
    }

    let mut st = Loop { cfg, events: io.events.clone(), media, scratch, wire_tx, inflight: HashMap::new(), by_chat: HashMap::new(), brains_sent: HashMap::new(), check_owner_only: io.check_owner_only, answers: Vec::new(), asides: VecDeque::new(), activity: std::collections::BTreeSet::new(), conn: None, greeted: false, next_message: 0, next_order: 0 };
    let mut shutdown = io.shutdown.clone();
    // bounded by the bridge's life: one input per pass, ended by shutdown
    loop {
        let due = st.hold_due();
        let held_out = async move {
            match due {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = held_out => st.held_out().await,
            c = io.commands.recv() => match c {
                Some(c) => st.command(c).await,
                None => return Ok(()),
            },
            w = wire_rx.recv() => match w {
                Some(w) => st.wire(w).await,
                None => return Err(RuntimeError::Failed("the relay listener ended".into())),
            },
            _ = crate::net::stopped(&mut shutdown) => {
                if let Some((_, tx)) = st.conn.take() {
                    let _ = tx.try_send(Message::Close(Some(CloseFrame { code: CloseCode::Away, reason: "the computer is stopping".into() })));
                }
                return Ok(());
            }
        }
    }
}

fn bearer_ok(req: &Request<Incoming>, cfg: &RelayConfig) -> Result<(), wire::Refused> {
    let header = req.headers().get("authorization").and_then(|v| v.to_str().ok());
    wire::verify(header, &cfg.gateway_id, &cfg.secret, i64::try_from(crate::log::now_ms() / 1000).expect("seconds fit"))
}

async fn handle(mut req: Request<Incoming>, cfg: RelayConfig, media: Arc<Mutex<MediaTable>>, scratch: Arc<Scratch>, wire_tx: mpsc::Sender<Wire>, conns: Arc<std::sync::atomic::AtomicU64>) -> Response<Body> {
    let path = req.uri().path().to_string();
    if path == "/relay" || path == "/relay/activity" {
        let activity = path == "/relay/activity";
        let checked = bearer_ok(&req, &cfg);
        let Some((response, socket)) = net::accept_ws(&mut req) else {
            return net::refusal(StatusCode::BAD_REQUEST, "invalid", "the relay is a WebSocket");
        };
        tokio::spawn(async move {
            let Some(ws) = socket.await else { return };
            match checked {
                Err(refused) => {
                    crate::ev!("relay.refused", { "why": refused.reason() });
                    let (mut sink, _) = ws.split();
                    let _ = sink.send(Message::Close(Some(CloseFrame { code: CloseCode::from(4401), reason: refused.reason().into() }))).await;
                }
                Ok(()) => {
                    let conn = conns.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    if activity {
                        activity_connection(ws, wire_tx, conn).await;
                    } else {
                        connection(ws, wire_tx, conn).await;
                    }
                }
            }
        });
        return response;
    }
    if path == "/relay/media" && req.method() == Method::POST {
        if bearer_ok(&req, &cfg).is_err() {
            return net::refusal(StatusCode::UNAUTHORIZED, "unauthenticated", "the relay's token");
        }
        let media_type = req.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("application/octet-stream").to_string();
        let name = req.headers().get("x-media-filename").and_then(|v| v.to_str().ok()).unwrap_or("file").chars().filter(|c| !c.is_control() && *c != '/').take(200).collect::<String>();
        let too_large = || net::refusal(StatusCode::PAYLOAD_TOO_LARGE, "too_large", &format!("at most {} bytes", limits::ATTACHMENT_MAX_BYTES));
        let declared = req.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
        if declared.is_some_and(|n| n > limits::ATTACHMENT_MAX_BYTES) {
            return too_large();
        }
        // its declared length, or the most it may be
        let room_for = declared.unwrap_or(limits::ATTACHMENT_MAX_BYTES);
        let id = {
            let mut t = media.lock().expect("the media table");
            t.uploads += 1;
            format!("up-{}", t.uploads)
        };
        let reserved = match room(&media, &scratch, &id, room_for) {
            Ok(r) => r,
            Err(e) => return net::refusal(StatusCode::INSUFFICIENT_STORAGE, "host", &e.to_string()),
        };
        let path = scratch.dir().join(&id);
        let (size, used) = match crate::transfer::receive(req.into_body(), reserved, &path, room_for).await {
            Ok(got) => got,
            Err(Unreceived::TooLarge) => return too_large(),
            Err(Unreceived::Empty) => return net::refusal(StatusCode::BAD_REQUEST, "invalid", "an empty file"),
            Err(Unreceived::Cut(e)) => return net::refusal(StatusCode::BAD_REQUEST, "invalid", &e),
            Err(Unreceived::Disk(e)) => return net::refusal(StatusCode::INTERNAL_SERVER_ERROR, "host", &e),
        };
        let file = LocalFile { path, media_type, name: if name.is_empty() { "file".into() } else { name }, size, pin: Kept(Some(Arc::new(used))) };
        media.lock().expect("the media table").insert(id.clone(), Media { file });
        crate::ev!("relay.media_uploaded", { "id": id, "size": size });
        return net::json_answer(StatusCode::OK, &json!({ "id": id }));
    }
    if let Some(id) = path.strip_prefix("/relay/media/") {
        if bearer_ok(&req, &cfg).is_err() {
            return net::refusal(StatusCode::UNAUTHORIZED, "unauthenticated", "the relay's token");
        }
        let found = media.lock().expect("the media table").by_id.get(id).cloned();
        let Some(m) = found else { return net::refusal(StatusCode::NOT_FOUND, "not_found", "no such media") };
        // served whole: a file past Hermes' own cap is never hosted for it
        // (`start`), and one it uploaded is its already
        if m.file.size > limits::HERMES_MEDIA_MAX_BYTES {
            return net::refusal(StatusCode::PAYLOAD_TOO_LARGE, "too_large", "named by its path alone");
        }
        return match tokio::fs::read(&m.file.path).await {
            Ok(bytes) => Response::builder()
                .status(StatusCode::OK)
                .header("content-type", m.file.media_type.as_str())
                .header("content-disposition", format!("attachment; filename=\"{}\"", m.file.name.replace('"', "")))
                .body(http_body_util::Full::new(Bytes::from(bytes)))
                .expect("a well-formed answer"),
            Err(e) => net::refusal(StatusCode::NOT_FOUND, "not_found", &e.to_string()),
        };
    }
    net::refusal(StatusCode::NOT_FOUND, "not_found", "the relay answers /relay and /relay/media")
}

/// The reply part an event is about, if any.
fn part_of(e: &Event) -> Option<u32> {
    match e {
        Event::Reply { part, .. } | Event::Attachment { part, .. } | Event::Retract { part, .. } => Some(*part),
        _ => None,
    }
}

/// A fetched file, kept with the uploads (`up-<n>` in the media directory,
/// let go as they are): named as Hermes names it, else as its URL does.
async fn keep(media: &Arc<Mutex<MediaTable>>, scratch: &Scratch, f: fetch::Fetched, name: Option<String>) -> Result<LocalFile, String> {
    let id = {
        let mut t = media.lock().expect("the media table");
        t.uploads += 1;
        format!("up-{}", t.uploads)
    };
    let reserved = room(media, scratch, &id, f.bytes.len() as u64).map_err(|e| format!("keeping it: {e}"))?;
    let path = scratch.dir().join(&id);
    // in use before the rename shows it: never a moment it may go
    let used = Arc::new(InUse::new([path.clone()]));
    let written = async {
        tokio::fs::write(reserved.part(), &f.bytes).await?;
        tokio::fs::rename(reserved.part(), &path).await
    };
    if let Err(e) = written.await {
        let _ = tokio::fs::remove_file(reserved.part()).await;
        return Err(format!("keeping it: {e}"));
    }
    drop(reserved);
    let name = name.filter(|n| !n.trim().is_empty()).or_else(|| f.url.file_name()).unwrap_or_else(|| "file".into());
    let file = LocalFile { path, media_type: f.media_type.to_string(), name, size: f.bytes.len() as u64, pin: Kept(Some(used)) };
    media.lock().expect("the media table").insert(id, Media { file: file.clone() });
    Ok(file)
}

/// One dial: frames in to the loop, frames out from it, until either ends.
async fn connection(ws: net::ServerWs, wire_tx: mpsc::Sender<Wire>, conn: u64) {
    let (mut sink, mut stream) = ws.split();
    let (tx, mut rx) = mpsc::channel::<Message>(256);
    if wire_tx.send(Wire::Connected { conn, tx }).await.is_err() {
        return;
    }
    crate::ev!("relay.connected", { "conn": conn });
    let writer = tokio::spawn(async move {
        // bounded by the connection: ends when the loop drops its sender
        while let Some(m) = rx.recv().await {
            let closing = matches!(m, Message::Close(_));
            if sink.send(m).await.is_err() || closing {
                break;
            }
        }
        let _ = sink.close().await;
    });
    // bounded by the connection: ends when the peer closes or errs
    while let Some(m) = stream.next().await {
        match m {
            Ok(Message::Text(t)) => {
                if wire_tx.send(Wire::Frame { conn, text: t.to_string() }).await.is_err() {
                    break;
                }
            }
            Ok(Message::Close(_)) | Err(_) => break,
            Ok(_) => {}
        }
    }
    writer.abort();
    let _ = wire_tx.send(Wire::Closed { conn }).await;
    crate::ev!("relay.closed", { "conn": conn });
}

/// The gateway's runtime work and tool steps, authenticated as it is. A
/// socket alone holds nothing: `{"working": true}` holds until `false`, its
/// close, or 30 s without a frame or ping; a call the model asked for
/// (`wire::asked_call`) is its intent, and a call's end
/// (`wire::observed_tool`) its step. Each frame is answered once the loop
/// has it, so its hook returns only then, before Hermes can end the turn.
async fn activity_connection(ws: net::ServerWs, wire_tx: mpsc::Sender<Wire>, conn: u64) {
    let (mut sink, mut stream) = ws.split();
    if sink.send(Message::text("ready")).await.is_ok() {
        // bounded by the connection: ends when the peer closes, errs or
        // goes quiet
        while let Ok(Some(frame)) = tokio::time::timeout(std::time::Duration::from_secs(30), stream.next()).await {
            let answer = match frame {
                Ok(Message::Ping(data)) => Message::Pong(data),
                Ok(Message::Text(text)) => {
                    let v = (text.len() <= 4096).then(|| serde_json::from_str::<Value>(&text).ok()).flatten();
                    if let Some(working) = v.as_ref().and_then(|v| v.get("working")).and_then(Value::as_bool) {
                        // a helper said wrongly is no helper; its work holds all the same
                        let child = wire::activity_child(v.as_ref().expect("parsed")).unwrap_or_else(|wire::ChildRefused| {
                            crate::ev!("relay.child_refused", { "conn": conn });
                            None
                        });
                        let _ = wire_tx.send(Wire::Activity { conn, working, child }).await;
                        Message::text("working")
                    } else if let Some((turn, call)) = v.as_ref().and_then(wire::asked_call) {
                        let _ = wire_tx.send(Wire::Call { turn, call }).await;
                        Message::text("called")
                    } else if let Some((turn, step)) = v.as_ref().and_then(wire::observed_tool) {
                        let _ = wire_tx.send(Wire::Tool { turn, step }).await;
                        Message::text("observed")
                    } else {
                        crate::ev!("relay.activity_refused", { "bytes": text.len() });
                        Message::text("refused")
                    }
                }
                Ok(Message::Close(_)) | Err(_) => break,
                Ok(_) => continue,
            };
            if sink.send(answer).await.is_err() {
                break;
            }
        }
    }
    let _ = sink.close().await;
    let _ = wire_tx.send(Wire::Activity { conn, working: false, child: None }).await;
}

struct Loop {
    cfg: RelayConfig,
    events: mpsc::Sender<Event>,
    media: Arc<Mutex<MediaTable>>,
    /// Where uploads and fetched files land, bounded (scratch.rs).
    scratch: Arc<Scratch>,
    /// A file sent by URL comes back here, fetched.
    wire_tx: mpsc::Sender<Wire>,
    inflight: HashMap<String, Inflight>,
    by_chat: HashMap<String, String>,
    /// Last owner-only `brains.txt` roster text acknowledged by Hermes per
    /// chat session, paired with when it was acked so idle/daily session
    /// resets still receive the roster again (FIN-960).
    brains_sent: HashMap<String, (String, tokio::time::Instant)>,
    /// Live owner-only audience revalidator invoked immediately before Relay
    /// builds an outbound frame carrying `brains.txt`. `None` fails closed.
    check_owner_only: Option<OwnerOnlyCheck>,
    /// Activity sockets currently reporting children running.
    activity: std::collections::BTreeSet<u64>,
    answers: Vec<PendingAnswer>,
    /// Commands said beside a turn (`Command::Aside`), by their message id,
    /// and the agent and chat they were said in: what answers one is a
    /// message of its own.
    asides: VecDeque<(String, String, String)>,
    conn: Option<(u64, mpsc::Sender<Message>)>,
    greeted: bool,
    next_message: u64,
    next_order: u64,
}

impl Loop {
    async fn emit(&self, e: Event) {
        // The bridge's engine drains these; a closed queue means it is
        // shutting down, and the event no longer matters.
        let _ = self.events.send(e).await;
    }

    /// Hermes is (or is no longer) on a greeted connection: the bridge
    /// claims turns only while it is, so a turn is claimed by a life whose
    /// Hermes is there to take it (one handed meanwhile is kept until
    /// acked, and handed again on the next dial).
    async fn greet(&mut self, greeted: bool) {
        if self.greeted == greeted {
            return;
        }
        self.greeted = greeted;
        self.emit(Event::Connected(greeted)).await;
    }

    /// Sends a frame on the greeted connection: whether it went.
    fn send(&self, frame: String) -> bool {
        let Some((_, tx)) = &self.conn else { return false };
        if !self.greeted {
            return false;
        }
        let sent = tx.try_send(Message::text(frame)).is_ok();
        if !sent {
            crate::ev!("relay.send_dropped", { "why": "the connection's queue is full or closed; it is handed again on the next dial" });
        }
        sent
    }

    async fn command(&mut self, c: Command) {
        match c {
            Command::Start(ts) => self.start(*ts).await,
            // A turn let go by the bridge (gone quiet, its agent gone) is
            // stopped as a Stop stops it, as Claude Code's is: once its
            // proof is gone it goes on as no one's ask (FIN-720). Its end,
            // should one come, is stale to the engine, which let it go.
            Command::Stop { turn } | Command::Forget { turn } => {
                let Some(f) = self.inflight.get_mut(&turn) else { return };
                if f.acked || f.sent {
                    // Hermes has it (or may): interrupt it now, and again at
                    // its ack or the next dial, should this one be lost.
                    f.stopped = true;
                    let frame = wire::interrupt(&f.profile, &f.chat);
                    // a clarify waiting on the person (their words, or its
                    // card) never sees the interrupt: words let it go, and
                    // the turn stops
                    let asking = (f.asking || f.carded).then(|| (f.start.asker.clone(), f.start.asker_name.clone()));
                    crate::ev!("relay.interrupt", { "turn": turn });
                    self.send(frame);
                    if let Some((by, by_name)) = asking {
                        self.tell(&turn, 0, &by, &by_name, wire::STOP_WORDS, &[]);
                    }
                } else {
                    // Never sent: it never starts.
                    self.forget(&turn);
                    self.emit(Event::End { turn, outcome: Outcome::Stopped }).await;
                }
            }
            Command::Answer { turn, prompt, option, seq, by, words, .. } => {
                // Answered or expired, the card asks no more: a Stop after
                // it says nothing to a clarify.
                if let Some(f) = self.inflight.get_mut(&turn) {
                    f.carded = false;
                }
                // An expiry needs no word to Hermes: its own wait (the
                // image sets an approval's and a clarify's to the bridge's
                // prompt TTL) times out with the card.
                let (Some(option), Some(f)) = (option, self.inflight.get_mut(&turn)) else { return };
                let message_id = format!("{turn}-a{seq}");
                let m = wire::Inbound { chat: &f.chat, chat_name: &f.start.chat_name, profile: &f.profile, message_id: &message_id, user_id: &by, user_name: "owner", text: "", media: &[], context: None, command: false, quote: None, topic: wire::topic(f.start.simplex) };
                let buffer = format!("a-{turn}-{seq}");
                let frame = wire::prompt_answer(&m, &buffer, &prompt, &option);
                // "Other" answered in words: Hermes takes the answer (and
                // waits on words) before it reads the next inbound, the
                // words, as its clarify's answer; its ask for them shows
                // nothing
                f.worded = words.is_some();
                let _ = self.send(frame.clone());
                self.answers.push(PendingAnswer { buffer, frame });
                if let Some(words) = words {
                    self.tell(&turn, seq, &by, "owner", &words, &[]);
                }
            }
            Command::Tell { turn, seq, by, by_name, text, files, voice, .. } => self.tell(&turn, seq, &by, &by_name, &text, if voice { &files } else { &[] }),
            Command::Aside { agent, fragment, chat_name, simplex, turn, id, by, by_name, text } => {
                // in the agent's chat, as it is, kept until Hermes acks it:
                // Hermes takes a command mid-turn (`/steer` lands in the
                // running turn after its next tool call) or beside none
                // into the running turn's own conversation (a room's, too)
                let running = turn.as_ref().and_then(|t| self.inflight.get(t)).map(|f| f.chat.clone());
                let chat = running.unwrap_or_else(|| wire::chat_id(&fragment, &agent, None));
                let profile = wire::profile(&agent);
                let m = wire::Inbound { chat: &chat, chat_name: &chat_name, profile: &profile, message_id: &id, user_id: &by, user_name: &by_name, text: &text, media: &[], context: None, command: true, quote: None, topic: wire::topic(simplex) };
                let buffer = format!("x-{id}");
                let frame = wire::inbound(&m, &buffer);
                crate::ev!("relay.aside", { "id": id, "turn": turn, "running": turn.as_ref().is_some_and(|t| self.inflight.contains_key(t)) });
                if self.asides.len() >= ASIDES_KEPT_MAX {
                    self.asides.pop_front();
                }
                self.asides.push_back((id, agent, fragment));
                let _ = self.send(frame.clone());
                self.answers.push(PendingAnswer { buffer, frame });
            }
        }
    }

    /// The asker's words for a turn that asked them (`Command::Tell`): an
    /// inbound in the turn's chat, kept until Hermes acks it. A voice memo
    /// alone (`voice`: its `files` are given only then) is hosted as its
    /// media, within Hermes' media cap, as a turn's start hosts its files,
    /// so Hermes transcribes it and answers its clarify with its words
    /// (Austin, 2026-11-17: the clarify got only its file's line, and the
    /// agent transcribed it itself); its question stays open until the turn
    /// goes on (`hearing`), as Hermes keeps it when it hears nothing. Words,
    /// or other files, are words alone, as the clarify takes them (with
    /// audio, Hermes would answer with the audio's words alone).
    fn tell(&mut self, turn: &str, seq: u64, by: &str, by_name: &str, text: &str, files: &[LocalFile]) {
        if !self.inflight.contains_key(turn) {
            return;
        }
        let mut hosted = Vec::new();
        {
            let mut t = self.media.lock().expect("the media table");
            for (i, f) in files.iter().enumerate().filter(|(_, f)| f.media_type.starts_with("audio/") && f.size <= limits::HERMES_MEDIA_MAX_BYTES) {
                let id = format!("told-{turn}-{seq}-{i}");
                let url = format!("http://{}/relay/media/{id}", self.cfg.listen);
                // unpinned, as a turn's start's: the turn keeps its files
                t.insert(id, Media { file: LocalFile { pin: Kept::default(), ..f.clone() } });
                hosted.push((url, f.media_type.clone()));
            }
        }
        let Some(f) = self.inflight.get_mut(turn) else { return };
        f.hearing = !hosted.is_empty();
        f.asking = f.hearing;
        let message_id = format!("{turn}-t{seq}");
        let m = wire::Inbound { chat: &f.chat, chat_name: &f.start.chat_name, profile: &f.profile, message_id: &message_id, user_id: by, user_name: by_name, text, media: &hosted, context: None, command: false, quote: None, topic: wire::topic(f.start.simplex) };
        let buffer = format!("t-{turn}-{seq}");
        let frame = wire::inbound(&m, &buffer);
        crate::ev!("relay.told", { "turn": turn, "seq": seq, "media": hosted.len() });
        let _ = self.send(frame.clone());
        self.answers.push(PendingAnswer { buffer, frame });
    }

    fn forget(&mut self, turn: &str) {
        if let Some(f) = self.inflight.remove(turn) {
            if self.by_chat.get(&f.chat).is_some_and(|t| t == turn) {
                self.by_chat.remove(&f.chat);
            }
        }
    }

    async fn start(&mut self, ts: TurnStart) {
        let chat = wire::chat_id(&ts.fragment, &ts.agent.fragment, ts.room.as_deref());
        let profile = wire::profile(&ts.agent.fragment);
        if let Some(old) = self.by_chat.get(&chat).cloned() {
            // The engine runs one turn of an agent in a chat at a time; a
            // second one here means its Forget never came.
            crate::ev!("relay.replaced", { "turn": old, "by": ts.turn });
            self.forget(&old);
        }
        // a file past Hermes' own media cap, which it would read whole, is
        // named by its path alone (`with_files`, below): never hosted
        let mut hosted = Vec::new();
        {
            let mut t = self.media.lock().expect("the media table");
            for (i, f) in ts.files.iter().enumerate().filter(|(_, f)| f.size <= limits::HERMES_MEDIA_MAX_BYTES) {
                let id = format!("in-{}-{i}", ts.turn);
                let url = format!("http://{}/relay/media/{id}", self.cfg.listen);
                // unpinned: the turn keeps its files; a reply that sends
                // one on pins it then (`SendMedia`), so the table never
                // holds a message's files past their use
                t.insert(id, Media { file: LocalFile { pin: Kept::default(), ..f.clone() } });
                hosted.push((url, f.media_type.clone()));
            }
        }
        // a turn after a cut one is told so, as read-only context beside
        // the message (TurnStart::note); Hermes' own session was closed at
        // boot (hermes-boot, `close_cut_turns`), so the message is a turn of
        // its own, never folded into the cut one's. Its owner's SimpleX chat
        // says so as its topic (`wire::SIMPLEX_TOPIC`).
        // File notes belong after the new message's words. Hermes prepends
        // voice transcripts, so a channel-context block for the files would
        // leave those words above it and the "new message" empty.
        // Menu commands keep their text verbatim; a session reset clears our
        // remembered roster so the fresh session receives it again.
        let (text, base_context) = if ts.command {
            self.brains_sent.remove(&chat);
            (ts.text.clone(), super::with_files(ts.note.as_deref().unwrap_or(""), &ts.asker_name, ts.attachments.len(), &ts.files))
        } else {
            let note = ts.note.as_deref().filter(|n| !n.trim().is_empty()).unwrap_or("").to_string();
            (super::with_files(&ts.text, &ts.asker_name, ts.attachments.len(), &ts.files), note)
        };
        let base_inbound = wire::Inbound { chat: &chat, chat_name: &ts.chat_name, profile: &profile, message_id: &ts.turn, user_id: &ts.asker, user_name: &ts.asker_name, text: &text, media: &hosted, context: Some(&base_context), command: ts.command, quote: ts.quote.as_ref(), topic: wire::topic(ts.simplex) };
        // Always retain the roster-free frame for reconnect replays so a
        // cached roster can never be delivered later after an audience change.
        let replay_frame = wire::inbound(&base_inbound, &ts.turn);
        let verified_brains = if !ts.command && self.conn.is_some() && self.greeted {
            if let Some(brains) = owner_brains(self.cfg.home.as_deref(), &chat, &ts, &self.brains_sent, tokio::time::Instant::now()) {
                let ok = match &self.check_owner_only {
                    Some(check) => check(ts.agent.fragment.clone(), ts.fragment.clone(), ts.agent.owner.clone()).await,
                    None => false,
                };
                ok.then_some(brains)
            } else {
                None
            }
        } else {
            None
        };
        let (first_frame, candidate_brains) = match verified_brains {
            Some(b) => {
                let ctx = if base_context.is_empty() { b.clone() } else { format!("{b}\n\n{base_context}") };
                let with_brains = wire::Inbound { context: Some(&ctx), ..base_inbound };
                (wire::inbound(&with_brains, &ts.turn), Some(b))
            }
            None => (replay_frame.clone(), None),
        };
        self.next_order += 1;
        let turn = ts.turn.clone();
        let sent = self.send(first_frame);
        let pending_brains = if sent { candidate_brains } else { None };
        self.inflight.insert(turn.clone(), Inflight { start: ts, chat: chat.clone(), profile, order: self.next_order, frame: replay_frame, acked: false, sent, parts: HashMap::new(), next_part: 1, said: false, stopped: false, asking: false, hearing: false, carded: false, worded: false, drafting: false, worded_since_step: false, unworded_step: false, late_reply: None, queue: VecDeque::new(), words_at: None, held_at: None, ending: false, taken: Vec::new(), pictures: 0, pictured: HashMap::new(), pending_brains });
        self.by_chat.insert(chat, turn.clone());
        crate::ev!("relay.inbound", { "turn": turn, "sent": sent });
    }

    async fn wire(&mut self, w: Wire) {
        match w {
            Wire::Call { turn, call } => {
                // a call is the turn going on, past a voice answer heard
                if let Some(f) = self.inflight.get_mut(&turn) {
                    f.went_on();
                }
                self.emit(Event::Called { turn, call }).await
            }
            Wire::Tool { turn, step } => self.step(&turn, step).await,
            Wire::Activity { conn, working, child } => {
                // a helper's end goes before the hold it leaves lets go
                if let Some((child, change)) = child {
                    self.emit(Event::Child { child, change }).await;
                }
                if working {
                    self.activity.insert(conn);
                    assert!(self.activity.len() <= 2 * limits::AGENTS_MAX, "at most two activity sockets per profile during a reconnect");
                } else {
                    self.activity.remove(&conn);
                }
                self.emit(Event::Working(!self.activity.is_empty())).await;
            }
            Wire::Connected { conn, tx } => {
                if let Some((old, old_tx)) = self.conn.replace((conn, tx)) {
                    crate::ev!("relay.replaced_dial", { "conn": old });
                    let _ = old_tx.try_send(Message::Close(Some(CloseFrame { code: CloseCode::from(4000), reason: "replaced by a new dial".into() })));
                }
                self.greet(false).await;
            }
            Wire::Pictured { turn, part, link, file } => self.pictured(&turn, part, link, file).await,
            Wire::Fetched { conn, request, chat, caption, file } => {
                let answer = self.fetched(&chat, caption, file).await;
                // answered on the dial that asked, if it is still the one
                if self.conn.as_ref().is_some_and(|(c, _)| *c == conn) {
                    let _ = self.send(wire::result(&request, answer));
                }
            }
            Wire::Closed { conn } => {
                if self.conn.as_ref().is_some_and(|(c, _)| *c == conn) {
                    self.conn = None;
                    self.greet(false).await;
                }
            }
            Wire::Frame { conn, text } => {
                if !self.conn.as_ref().is_some_and(|(c, _)| *c == conn) {
                    return;
                }
                if text.len() > limits::FRAME_MAX_BYTES {
                    crate::ev!("relay.frame_refused", { "bytes": text.len() });
                    return;
                }
                for f in wire::frames(&text) {
                    match f {
                        Ok(frame) => self.frame(frame).await,
                        Err(why) => crate::ev!("relay.frame_invalid", { "why": why }),
                    }
                }
            }
        }
    }

    async fn frame(&mut self, f: FromGateway) {
        match f {
            FromGateway::Hello => {
                // Hermes reconnected (possibly after restart/session close):
                // clear remembered rosters so fresh sessions get `brains.txt`.
                self.brains_sent.clear();
                self.greet(true).await;
                if let Some((_, tx)) = &self.conn {
                    let _ = tx.try_send(Message::text(wire::descriptor()));
                }
                // A stopped turn Hermes never took is never handed again:
                // its proof may be closed, and another's open (FIN-720). It
                // ends here, its chat interrupted should Hermes have taken
                // it and its ack been lost (no other turn of ours is in that
                // chat: `start` replaces one).
                let stopped: Vec<(String, String)> = self.inflight.iter().filter(|(_, f)| f.stopped && !f.acked).map(|(id, f)| (id.clone(), wire::interrupt(&f.profile, &f.chat))).collect();
                for (turn, interrupt) in stopped {
                    let _ = self.send(interrupt);
                    self.forget(&turn);
                    crate::ev!("relay.dropped", { "turn": turn, "why": "stopped before Hermes took it" });
                    self.emit(Event::End { turn, outcome: Outcome::Stopped }).await;
                }
                // Every other inbound not acked, in the order handed, then
                // every answer, then every Stop: Hermes drops what it
                // already saw.
                let mut unacked: BTreeMap<u64, (String, String)> = BTreeMap::new();
                for (id, f) in self.inflight.iter_mut().filter(|(_, f)| !f.acked) {
                    // Replayed turns always use the roster-free frame (`f.frame`)
                    // with the same buffer_id; clear `pending_brains` so a later
                    // ack does not record an unsent roster.
                    f.pending_brains = None;
                    unacked.insert(f.order, (id.clone(), f.frame.clone()));
                }
                for (id, frame) in unacked.into_values() {
                    let sent = self.send(frame);
                    if let Some(f) = self.inflight.get_mut(&id) {
                        f.sent |= sent;
                    }
                }
                for a in &self.answers {
                    let _ = self.send(a.frame.clone());
                }
                let stops: Vec<String> = self.inflight.values().filter(|f| f.stopped && f.acked).map(|f| wire::interrupt(&f.profile, &f.chat)).collect();
                for frame in stops {
                    let _ = self.send(frame);
                }
            }
            FromGateway::InboundAck { buffer_id } => {
                let acked_brains = if let Some(f) = self.inflight.get_mut(&buffer_id) {
                    if !f.acked {
                        f.acked = true;
                        let brains = f.pending_brains.take().map(|b| (f.chat.clone(), b));
                        // Stopped before Hermes took it: tell it now.
                        let stop = f.stopped.then(|| wire::interrupt(&f.profile, &f.chat));
                        if let Some(frame) = stop {
                            let _ = self.send(frame);
                        }
                        crate::ev!("relay.acked", { "turn": buffer_id });
                        self.emit(Event::Taken { turn: buffer_id.clone() }).await;
                        brains
                    } else {
                        None
                    }
                } else {
                    self.answers.retain(|a| a.buffer != buffer_id);
                    None
                };
                if let Some((chat, roster)) = acked_brains {
                    self.brains_sent.insert(chat, (roster, tokio::time::Instant::now()));
                }
            }
            FromGateway::GoingIdle => {
                let _ = self.send(wire::going_idle_ack());
            }
            FromGateway::Outbound { request_id, action } => {
                // a file sent by a URL of its provider's is answered once
                // fetched (`Wire::Fetched`), the loop going on meanwhile
                let answer = match action {
                    Action::SendMedia { chat, source_url, caption, filename, .. } if self.hosted(&source_url).is_none() && fetch::parse(&source_url, true).is_ok() => self.fetch_media(&request_id, chat, source_url, caption, filename),
                    action => Some(self.act(action).await),
                };
                if let Some(answer) = answer {
                    let _ = self.send(wire::result(&request_id, answer));
                }
            }
            FromGateway::Other(_) => {}
        }
    }

    fn message_id(&mut self) -> String {
        self.next_message += 1;
        format!("m{}", self.next_message)
    }

    async fn act(&mut self, action: Action) -> Value {
        let ok = json!({ "success": true });
        // One line per op Hermes asks for: its kind and ids, never its text.
        match &action {
            Action::Send { chat, content, reply, .. } => crate::ev!("relay.op", { "op": "send", "chat": chat, "reply": reply, "chars": content.chars().count(), "turn": self.by_chat.get(chat) }),
            Action::Edit { chat, message_id, content } => crate::ev!("relay.op", { "op": "edit", "chat": chat, "message": message_id, "chars": content.chars().count() }),
            Action::React { chat, message_id, emoji, remove } => crate::ev!("relay.op", { "op": "react", "chat": chat, "message": message_id, "emoji": emoji, "remove": remove, "turn": self.by_chat.get(chat) }),
            Action::Draft { chat, draft_id, content, done } => crate::ev!("relay.op", { "op": "draft", "chat": chat, "draft": draft_id, "final": done, "chars": content.chars().count() }),
            Action::Prompt { chat, prompt_id, options, .. } => crate::ev!("relay.op", { "op": "prompt", "chat": chat, "prompt": prompt_id, "options": options.len() }),
            Action::Unsupported { op } => crate::ev!("relay.op", { "op": op, "supported": false }),
            other => crate::ev!("relay.op", { "op": format!("{other:?}").split([' ', '{']).next().unwrap_or("").to_lowercase() }),
        }
        // what answers a command said beside a turn (`/steer`'s word on it,
        // a side question's start, and its answer after) is a message of
        // its own, never the running turn's, nor something it said
        if let Action::Send { chat, content, reply_to, .. } = &action {
            let answering = reply_to.as_ref().and_then(|r| self.asides.iter().find(|a| &a.0 == r)).map(|a| (a.1.clone(), a.2.clone()));
            let btw = reply_to.is_none() && wire::btw_answer(content);
            let said = answering.or_else(|| btw.then(|| wire::split_chat_id(chat).map(|(f, a)| (a.to_string(), f.to_string()))).flatten());
            if let Some((agent, fragment)) = said {
                let id = self.message_id();
                let (text, _) = wire::uncursored(content);
                crate::ev!("relay.aside_answered", { "chat": chat, "answering": reply_to });
                // the owner's command's answer, theirs: in no room
                self.emit(Event::Say { agent, fragment, text: text.to_string(), files: Vec::new(), room: None }).await;
                return json!({ "success": true, "message_id": id });
            }
        }
        match &action {
            Action::Send { chat, .. } | Action::Edit { chat, .. } | Action::Draft { chat, .. } | Action::Prompt { chat, .. } | Action::SendMedia { chat, .. } => self.spoke(chat),
            _ => {}
        }
        let turn_of = |chat: &str, by_chat: &HashMap<String, String>| by_chat.get(chat).cloned();
        match action {
            Action::Send { chat, content, reply, .. } => {
                let id = self.message_id();
                let (text, _) = wire::uncursored(&content);
                let text = text.to_string();
                let Some(turn) = turn_of(&chat, &self.by_chat) else {
                    let Some((fragment, agent)) = wire::split_chat_id(&chat) else { return json!({ "success": false, "error": "no chat by that id" }) };
                    let (agent, fragment) = (agent.to_string(), fragment.to_string());
                    // a notice after its turn (its review, released once
                    // the turn is done) is still that turn's
                    match wire::notice(&text) {
                        Some((category, text)) => self.emit(Event::Notice { agent, fragment, category, text }).await,
                        None => self.emit(Event::Say { agent, fragment, text, files: Vec::new(), room: wire::room_of_chat_id(&chat).map(str::to_string) }).await,
                    }
                    return json!({ "success": true, "message_id": id });
                };
                let f = self.inflight.get_mut(&turn).expect("by_chat names a held turn");
                if f.start.routine && wire::unexpected_silence(&text) {
                    // a routine with nothing to tell, its answer exactly
                    // `[SILENT]`: nothing said, as Hermes' own cron delivers
                    // nothing for it; Hermes' warning in its place (Relay
                    // tells it no message needs no reply) is no reply nor
                    // notice, and its `✅` (it spoke) ends the turn
                    f.take_message(id.clone());
                    crate::ev!("relay.silent", { "turn": turn });
                    return json!({ "success": true, "message_id": id });
                }
                let notice = if reply { None } else { wire::notice(&text) };
                if let Some((category, text)) = notice {
                    // neither a reply nor a step: its edits change nothing
                    f.take_message(id.clone());
                    let (fragment, agent) = (f.start.fragment.clone(), f.start.agent.fragment.clone());
                    crate::ev!("relay.notice", { "turn": turn, "category": category.as_str() });
                    self.emit(Event::Notice { agent, fragment, category, text }).await;
                } else if f.worded && text.trim_start().starts_with("✏️") {
                    // "Other"'s ask for words, which went with its answer
                    f.worded = false;
                    f.take_message(id.clone());
                    crate::ev!("relay.worded", { "turn": turn });
                } else if let Some(question) = wire::question(&text) {
                    // asked in words: the question shows as the agent's
                    // (after any step before it), and the asker's next
                    // message is its answer
                    let part = f.next_part;
                    f.next_part += 1;
                    f.parts.insert(id.clone(), part);
                    f.asking = true;
                    // no words to wait for: the steps before it go first
                    f.stop_waiting_for_words();
                    self.drain(&turn, false).await;
                    self.out(&turn, Event::Reply { turn: turn.clone(), part, text: question }).await;
                    self.out(&turn, Event::Asked { turn: turn.clone() }).await;
                } else if reply {
                    // the model's words, whole (its answer, or what it said
                    // before a tool call): a reply part, which the engine
                    // posts at the next step, part, card or end. Words its
                    // steps waited for go before them; any other, in order.
                    // Late words before them were a step's: interim, said
                    // just before them, wherever they go.
                    let part = f.next_part;
                    f.next_part += 1;
                    f.parts.insert(id.clone(), part);
                    f.drafting = false;
                    let said = f.late_reply.take().map(|late| Event::Interim { turn: turn.clone(), part: late }).into_iter().chain([Event::Reply { turn: turn.clone(), part, text: text.clone() }]);
                    match f.words_at.take() {
                        Some(at) => {
                            f.held_at = None;
                            let at = at.min(f.queue.len());
                            for (i, e) in said.enumerate() {
                                f.queue.insert(at + i, e);
                            }
                        }
                        None => {
                            if std::mem::take(&mut f.unworded_step) {
                                f.late_reply = Some(part);
                            } else {
                                f.worded_since_step = true;
                            }
                            for e in said {
                                self.out(&turn, e).await;
                            }
                        }
                    }
                    // its image links are its files, once fetched: what
                    // comes after it waits for them
                    let links = wire::image_links(&text);
                    if let Some(f) = self.inflight.get_mut(&turn).filter(|_| !links.is_empty()) {
                        f.pictures += links.len();
                        f.pictured.insert(part, text);
                    }
                    self.picture(&turn, part, links);
                    self.drain(&turn, false).await;
                } else {
                    // its progress, or another message answering nothing:
                    // no step (those are observed), nor words
                    f.take_message(id.clone());
                }
                json!({ "success": true, "message_id": id })
            }
            Action::Edit { chat, message_id, content } => {
                let Some(turn) = turn_of(&chat, &self.by_chat) else { return ok };
                let f = self.inflight.get_mut(&turn).expect("by_chat names a held turn");
                if let Some(part) = f.parts.get(&message_id).copied() {
                    // the engine takes it while the part is open, and no
                    // later (posted, a reply is whole)
                    let (text, _) = wire::uncursored(&content);
                    self.out(&turn, Event::Reply { turn: turn.clone(), part, text: text.to_string() }).await;
                } else if f.taken.contains(&message_id) {
                    return ok;
                } else {
                    return json!({ "success": false, "error": "no message of this turn by that id" });
                }
                ok
            }
            Action::Delete { chat, message_id } => {
                if let Some(turn) = turn_of(&chat, &self.by_chat) {
                    // taken back, its image links are no reply's files
                    let part = self.inflight.get_mut(&turn).and_then(|f| {
                        let part = f.parts.get(&message_id).copied()?;
                        f.pictured.remove(&part);
                        Some(part)
                    });
                    if let Some(part) = part {
                        self.out(&turn, Event::Retract { turn: turn.clone(), part }).await;
                    }
                }
                ok
            }
            Action::Typing { .. } => ok,
            Action::React { chat, message_id, emoji, remove } => {
                let Some(turn) = turn_of(&chat, &self.by_chat) else { return ok };
                if message_id != turn {
                    return ok;
                }
                let f = self.inflight.get_mut(&turn).expect("held");
                if let Some(outcome) = f.ended_by(&emoji, remove) {
                    self.end(&turn, outcome).await;
                }
                ok
            }
            Action::Draft { chat, content, .. } => {
                if let Some(turn) = turn_of(&chat, &self.by_chat) {
                    let f = self.inflight.get_mut(&turn).expect("by_chat names a held turn");
                    f.drafting = true;
                    let (text, _) = wire::uncursored(&content);
                    self.emit(Event::Draft { turn, text: text.to_string() }).await;
                }
                ok
            }
            Action::Prompt { chat, prompt_id, content, options, timeout_s, clarify } => {
                let Some(turn) = turn_of(&chat, &self.by_chat) else { return json!({ "success": false, "error": "no turn runs in that chat" }) };
                let id = self.message_id();
                let f = self.inflight.get_mut(&turn).expect("by_chat names a held turn");
                f.carded |= clarify;
                // the engine posts an open reply before the card; the steps
                // before it go first, as soon as a reply's files are in
                f.stop_waiting_for_words();
                self.drain(&turn, false).await;
                self.out(&turn, Event::Prompt { turn: turn.clone(), prompt: prompt_id, text: content, options, ttl_ms: timeout_s.map(|s| s.saturating_mul(1000)) }).await;
                json!({ "success": true, "message_id": id })
            }
            Action::SendMedia { chat, source_url, caption, filename, .. } => {
                let Some(mut m) = self.hosted(&source_url) else { return json!({ "success": false, "error": "only media uploaded to this connector, or at an http(s) URL, is sent" }) };
                if let Some(name) = filename {
                    m.file.name = name;
                }
                // a message's file sent on is pinned for the reply's life
                self.attach(&chat, caption, crate::scratch::pinned(m.file)).await
            }
            Action::GetChatInfo { chat } => {
                let name = self.by_chat.get(&chat).and_then(|t| self.inflight.get(t)).map(|f| f.start.chat_name.clone()).or_else(|| wire::split_chat_id(&chat).map(|(f, _)| f.split('.').next().unwrap_or(f).to_string())).unwrap_or(chat);
                json!({ "success": true, "chat_info": { "name": name, "type": "group" } })
            }
            Action::Unsupported { op } => json!({ "success": false, "error": format!("unsupported op {op}") }),
        }
    }

    /// A file Hermes uploaded to `/relay/media` (or a message's, re-hosted
    /// there) that a URL names.
    fn hosted(&self, url: &str) -> Option<Media> {
        let id = url.rsplit_once("/relay/media/")?.1;
        self.media.lock().expect("the media table").by_id.get(id).cloned()
    }

    /// A file of the chat's turn, its own reply part with its caption: the
    /// op's answer.
    async fn attach(&mut self, chat: &str, caption: String, file: LocalFile) -> Value {
        let id = self.message_id();
        let Some(turn) = self.by_chat.get(chat).cloned() else {
            let Some((fragment, agent)) = wire::split_chat_id(chat) else { return json!({ "success": false, "error": "no chat by that id" }) };
            // A background completion has no bridge-owned turn, just as
            // its text send above. Its file is a reply of its own, in its
            // conversation's room.
            let room = wire::room_of_chat_id(chat).map(str::to_string);
            self.emit(Event::Say { agent: agent.into(), fragment: fragment.into(), text: caption, files: vec![file], room }).await;
            return json!({ "success": true, "message_id": id });
        };
        let f = self.inflight.get_mut(&turn).expect("held");
        let part = f.next_part;
        f.next_part += 1;
        // a part of its own: the engine posts the one open before it; the
        // steps before it go first, as soon as a reply's files are in
        f.stop_waiting_for_words();
        self.drain(&turn, false).await;
        if !caption.trim().is_empty() {
            self.out(&turn, Event::Reply { turn: turn.clone(), part, text: caption }).await;
        }
        self.out(&turn, Event::Attachment { turn: turn.clone(), part, file }).await;
        json!({ "success": true, "message_id": id })
    }

    /// A file Hermes sends by a URL of its provider's (FAL's image, say):
    /// fetched apart from the loop (`fetch`, within its bounds), kept with
    /// the uploads, then attached as an upload is, and the op answered then
    /// (`Wire::Fetched`, `fetched`). Refused, it answers why, and Hermes
    /// sends the link as text instead.
    fn fetch_media(&mut self, request: &str, chat: String, url: String, caption: String, filename: Option<String>) -> Option<Value> {
        crate::ev!("relay.op", { "op": "send_media", "chat": chat, "by_url": true, "turn": self.by_chat.get(&chat) });
        if !self.by_chat.contains_key(&chat) && wire::split_chat_id(&chat).is_none() {
            return Some(json!({ "success": false, "error": "no chat by that id" }));
        }
        self.spoke(&chat);
        // no dial: no one to answer, nor to fetch it for
        let (conn, _) = self.conn.as_ref()?;
        let (conn, request, tx, media, scratch, local) = (*conn, request.to_string(), self.wire_tx.clone(), self.media.clone(), self.scratch.clone(), self.cfg.media_local);
        tokio::spawn(async move {
            let file = match fetch::fetch(&url, local).await {
                Ok(f) => keep(&media, &scratch, f, filename).await,
                Err(why) => Err(why.to_string()),
            };
            crate::ev!("relay.fetched", { "chat": chat, "ok": file.is_ok(), "size": file.as_ref().map_or(0, |f| f.size), "why": file.as_ref().err() });
            let _ = tx.send(Wire::Fetched { conn, request, chat, caption, file }).await;
        });
        None
    }

    /// A reply's image links (`wire::image_links`: Hermes sends them as
    /// images only from a reply it did not stream, and ours stream), each
    /// fetched as a file sent by URL is (`Wire::Pictured`, `pictured`).
    fn picture(&self, turn: &str, part: u32, links: Vec<(String, String)>) {
        for (link, url) in links {
            let (tx, media, scratch, local, turn) = (self.wire_tx.clone(), self.media.clone(), self.scratch.clone(), self.cfg.media_local, turn.to_string());
            tokio::spawn(async move {
                let file = match fetch::fetch(&url, local).await {
                    Ok(f) => keep(&media, &scratch, f, None).await,
                    Err(why) => Err(why.to_string()),
                };
                crate::ev!("relay.pictured", { "turn": turn, "part": part, "ok": file.is_ok(), "why": file.as_ref().err() });
                let _ = tx.send(Wire::Pictured { turn, part, link, file }).await;
            });
        }
    }

    /// One of a reply's image links, fetched: the reply without it, and the
    /// file on it, put right after that reply's own events (before whatever
    /// came after it, which waited); refused, the link stays. The last of a
    /// turn's lets go what waited for it (its end among them).
    async fn pictured(&mut self, turn: &str, part: u32, link: String, file: Result<LocalFile, String>) {
        // a turn over (stopped, gone quiet) takes no file
        let Some(f) = self.inflight.get_mut(turn) else { return };
        f.pictures = f.pictures.saturating_sub(1);
        // a part taken back since (Hermes' delete) shows nothing of it
        let shown = match (&file, f.pictured.get_mut(&part)) {
            (Ok(_), Some(text)) => {
                *text = wire::without_links(text, std::slice::from_ref(&link));
                Some(text.clone())
            }
            _ => None,
        };
        if f.pictures == 0 {
            f.pictured.clear();
        }
        if let (Some(text), Ok(file)) = (shown, file) {
            let files = [Event::Reply { turn: turn.to_string(), part, text }, Event::Attachment { turn: turn.to_string(), part, file }];
            match f.queue.iter().rposition(|e| part_of(e) == Some(part)) {
                // its reply still waits in the queue: just after it (words
                // awaited at or past there keep their place behind it)
                Some(at) => {
                    for (i, e) in files.into_iter().enumerate() {
                        let here = at + 1 + i;
                        f.queue.insert(here, e);
                        if let Some(w) = f.words_at.as_mut().filter(|w| **w >= here) {
                            *w += 1;
                        }
                    }
                }
                // its reply went out, and all that came after it waits: now
                None => {
                    for e in files {
                        self.emit(e).await;
                    }
                }
            }
        }
        self.drain(turn, false).await;
    }

    /// A file sent by URL, fetched or refused: attached to the chat's turn
    /// still running, and the op's answer.
    async fn fetched(&mut self, chat: &str, caption: String, file: Result<LocalFile, String>) -> Value {
        match file {
            Ok(file) => self.attach(chat, caption, file).await,
            Err(why) => json!({ "success": false, "error": format!("the file at that URL is not sent: {why}") }),
        }
    }

    /// A tool call's end, a step of its turn (which said something, so its
    /// `✅` ends it), after the model's words before the call: a reply part
    /// the engine posts before the step. One that comes while its words
    /// still stream (their `send` to come) waits for them, which go before
    /// it (`Inflight::words_at`); one that comes while something before it
    /// is not whole waits in order (`out`).
    async fn step(&mut self, turn: &str, step: Step) {
        let Some(f) = self.inflight.get_mut(turn) else { return };
        f.said = true;
        f.unworded_step = !f.drafting && !f.worded_since_step;
        f.worded_since_step = false;
        if f.drafting && f.words_at.is_none() {
            f.words_at = Some(f.queue.len());
            f.held_at = Some(tokio::time::Instant::now());
            crate::ev!("relay.steps_wait", { "turn": turn, "for": "words" });
        }
        self.out(turn, Event::Step { turn: turn.to_string(), step }).await;
    }

    /// An event of the turn, in its order: at once, or, while something
    /// before it is not whole (`Inflight::waits`) or others wait, behind
    /// them. Bounded: past `limits::QUEUED_EVENTS_MAX` waiting, all go at
    /// once (a file still coming is then too late for its reply).
    async fn out(&mut self, turn: &str, e: Event) {
        let Some(f) = self.inflight.get_mut(turn) else { return };
        if matches!(e, Event::Step { .. }) {
            f.went_on();
        }
        if !f.waits() && f.queue.is_empty() {
            self.emit(e).await;
            return;
        }
        f.queue.push_back(e);
        if f.queue.len() >= limits::QUEUED_EVENTS_MAX {
            crate::ev!("relay.queue_full", { "turn": turn, "events": f.queue.len() });
            self.drain(turn, true).await;
        }
    }

    /// What waits goes, in order, once nothing is awaited; or at once
    /// (`force`: an end that is no idle one, a queue past its bound). Its
    /// end among them lets the turn go.
    async fn drain(&mut self, turn: &str, force: bool) {
        let Some(f) = self.inflight.get_mut(turn) else { return };
        if f.queue.is_empty() || (!force && f.waits()) {
            return;
        }
        if force {
            f.stop_waiting_for_words();
        }
        let waited: Vec<Event> = f.queue.drain(..).collect();
        crate::ev!("relay.released", { "turn": turn, "events": waited.len(), "force": force });
        if waited.iter().any(|e| matches!(e, Event::End { .. })) {
            self.forget(turn);
        }
        for e in waited {
            self.emit(e).await;
        }
    }

    /// When the soonest wait for words alone runs out (a wait on image
    /// links is the fetch's, which answers within its own bound).
    fn hold_due(&self) -> Option<tokio::time::Instant> {
        let wait = std::time::Duration::from_millis(limits::STEP_HOLD_MS);
        self.inflight.values().filter(|f| f.pictures == 0).filter_map(|f| f.held_at).map(|at| at + wait).min()
    }

    /// Steps whose wait for the words before them ran out post now: the
    /// words, should their `send` still come, are a reply after them.
    async fn held_out(&mut self) {
        let now = tokio::time::Instant::now();
        let wait = std::time::Duration::from_millis(limits::STEP_HOLD_MS);
        let due: Vec<String> = self.inflight.iter().filter(|(_, f)| f.pictures == 0 && f.held_at.is_some_and(|at| at + wait <= now)).map(|(id, _)| id.clone()).collect();
        for turn in due {
            if let Some(f) = self.inflight.get_mut(&turn) {
                f.stop_waiting_for_words();
            }
            crate::ev!("relay.steps_held_out", { "turn": turn, "ms": limits::STEP_HOLD_MS });
            self.drain(&turn, false).await;
        }
    }

    /// The turn's end, after all that waits: done with a reply's images
    /// still coming, once they are in hand; stopped or failed, at once (a
    /// file still coming is let go).
    async fn end(&mut self, turn: &str, outcome: Outcome) {
        let Some(f) = self.inflight.get_mut(turn) else { return };
        let idle = outcome == Outcome::Idle;
        if f.ending {
            // its idle end waits for a file; a stop or failure now ends it
            if !idle {
                self.drain(turn, true).await;
            }
            return;
        }
        f.ending = true;
        f.stop_waiting_for_words();
        f.queue.push_back(Event::End { turn: turn.to_string(), outcome });
        self.drain(turn, !idle).await;
    }

    /// The chat's turn said something (so its next `✅` is its end), and
    /// went on from a voice answer (`went_on`).
    fn spoke(&mut self, chat: &str) {
        if let Some(f) = self.by_chat.get(chat).and_then(|t| self.inflight.get_mut(t)) {
            f.said = true;
            f.went_on();
        }
    }
}

/// Re-attach `brains.txt` after this interval so Hermes idle/daily session
/// resets or context compaction never leave a chat permanently without its
/// Brains roster (FIN-960).
const BRAINS_TTL: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// Read the agent's owner-only Brains roster (`brains.txt`) only when the
/// chat's verified audience is exclusively the agent's owner (`ts.owner_only`),
/// the asker is the owner, and it is neither a room nor a command — and emit
/// it only when not already acknowledged within `BRAINS_TTL` with the same text.
fn owner_brains(
    home: Option<&std::path::Path>,
    chat: &str,
    ts: &TurnStart,
    sent: &HashMap<String, (String, tokio::time::Instant)>,
    now: tokio::time::Instant,
) -> Option<String> {
    if !ts.owner_only || ts.command || ts.room.is_some() || ts.asker != ts.agent.owner {
        return None;
    }
    let path = wire::profile_dir(home?, &ts.agent.fragment).join(wire::BRAINS_FILE);
    let text = std::fs::read_to_string(path).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some((prev, at)) = sent.get(chat) {
        if prev == trimmed && now.saturating_duration_since(*at) < BRAINS_TTL {
            return None;
        }
    }
    Some(trimmed.to_string())
}

#[cfg(test)]
mod brains_tests {
    use super::*;
    use crate::runtime::Agent;

    fn turn(asker: &str, room: Option<&str>, command: bool, owner_only: bool) -> TurnStart {
        TurnStart {
            turn: "t1".into(),
            agent: Agent { fragment: "juniper--k3x9".into(), identity: "npub1juniper".into(), name: "Juniper".into(), owner: "npub1paul".into(), credentials: vec![], key: None, runtime: None, claude: Default::default() },
            fragment: "chat--k3x9".into(),
            chat_name: "chat".into(),
            seq: 1,
            asker: asker.into(),
            asker_name: "paul".into(),
            text: "hi".into(),
            attachments: vec![],
            attachments_in: None,
            late: None,
            files: vec![],
            routine: false,
            claim_seq: None,
            note: None,
            age: None,
            disk: None,
            command,
            reply_to: None,
            quote: None,
            simplex: false,
            continues: None,
            room: room.map(str::to_string),
            place: None,
            owner_only,
        }
    }

    #[test]
    fn owner_brains_is_attached_once_only_for_owner_only_chats() {
        let dir = std::env::temp_dir().join(format!("bridge-owner-brains-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let profile = wire::profile_dir(&dir, "juniper--k3x9");
        std::fs::create_dir_all(&profile).unwrap();
        let file = profile.join(wire::BRAINS_FILE);
        let r1 = "Your owner's brains: Garden (garden--k3x9, editor).";
        std::fs::write(&file, format!("{r1}\n")).unwrap();
        let mut sent = HashMap::new();
        let t0 = tokio::time::Instant::now();
        // Shared multi-person chat (owner_only = false) never receives owner's private brains
        assert_eq!(owner_brains(Some(&dir), "shared", &turn("npub1paul", None, false, false), &sent, t0), None);
        assert_eq!(owner_brains(Some(&dir), "dm", &turn("npub1teammate", None, false, true), &sent, t0), None);
        assert_eq!(owner_brains(Some(&dir), "room", &turn("npub1paul", Some("C0123"), false, true), &sent, t0), None);
        assert_eq!(owner_brains(Some(&dir), "dm", &turn("npub1paul", None, true, true), &sent, t0), None);
        // Before ack, a retry/next turn still gets the roster (never suppressed before delivery)
        assert_eq!(owner_brains(Some(&dir), "dm", &turn("npub1paul", None, false, true), &sent, t0).as_deref(), Some(r1));
        assert_eq!(owner_brains(Some(&dir), "dm", &turn("npub1paul", None, false, true), &sent, t0).as_deref(), Some(r1));
        // Once acked, unchanged roster is suppressed within TTL
        sent.insert("dm".into(), (r1.into(), t0));
        assert_eq!(owner_brains(Some(&dir), "dm", &turn("npub1paul", None, false, true), &sent, t0 + std::time::Duration::from_secs(60)), None);
        // After TTL (idle/daily reset), roster is sent again
        assert_eq!(owner_brains(Some(&dir), "dm", &turn("npub1paul", None, false, true), &sent, t0 + BRAINS_TTL).as_deref(), Some(r1));
        // When roster changes within TTL, next turn receives the updated roster
        let r2 = "Your owner's brains: Garden (garden--k3x9, editor); Ops (ops--a1b2, editor).";
        std::fs::write(&file, format!("{r2}\n")).unwrap();
        assert_eq!(owner_brains(Some(&dir), "dm", &turn("npub1paul", None, false, true), &sent, t0 + std::time::Duration::from_secs(60)).as_deref(), Some(r2));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn relay_revalidates_before_send_and_omits_roster_on_reconnect_replay() {
        let dir = std::env::temp_dir().join(format!("bridge-relay-brains-replay-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let profile = wire::profile_dir(&dir, "juniper--k3x9");
        std::fs::create_dir_all(&profile).unwrap();
        let roster = "Your owner's brains: Garden (garden--k3x9, editor).";
        std::fs::write(profile.join(wire::BRAINS_FILE), format!("{roster}\n")).unwrap();

        let make_loop = |allow: Arc<std::sync::atomic::AtomicBool>, calls: Arc<std::sync::atomic::AtomicUsize>| {
            let (ev_tx, _ev_rx) = mpsc::channel(16);
            let (wire_tx, _wire_rx) = mpsc::channel(16);
            let media_dir = dir.join("media");
            std::fs::create_dir_all(&media_dir).unwrap();
            let cfg = RelayConfig { listen: "127.0.0.1:0".parse().unwrap(), gateway_id: "g".into(), secret: "s".into(), media_dir: media_dir.clone(), media_max_bytes: 1024, media_local: true, home: Some(dir.clone()) };
            let check: OwnerOnlyCheck = Arc::new(move |_, _, _| {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let ok = allow.load(std::sync::atomic::Ordering::SeqCst);
                Box::pin(async move { ok })
            });
            Loop {
                cfg,
                events: ev_tx,
                media: Arc::new(Mutex::new(MediaTable::default())),
                scratch: Arc::new(Scratch::new(media_dir, 1024).unwrap()),
                wire_tx,
                inflight: HashMap::new(),
                by_chat: HashMap::new(),
                brains_sent: HashMap::new(),
                check_owner_only: Some(check),
                answers: Vec::new(),
                asides: VecDeque::new(),
                activity: std::collections::BTreeSet::new(),
                conn: None,
                greeted: false,
                next_message: 0,
                next_order: 0,
            }
        };

        // 1. Disconnected: skips check, stores roster-free frame, pending_brains is None
        let allow = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut st = make_loop(allow.clone(), calls.clone());
        st.start(turn("npub1paul", None, false, true)).await;
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0, "no HTTP check when disconnected");
        assert!(!st.inflight["t1"].frame.contains(roster), "stored frame never caches roster");
        assert!(st.inflight["t1"].pending_brains.is_none());

        // 2. Connected + live check approves: first frame includes roster, stored replay omits it
        let (ws1_tx, mut ws1_rx) = mpsc::channel(16);
        st.conn = Some((1, ws1_tx));
        st.greeted = true;
        st.start(turn("npub1paul", None, false, true)).await;
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        let first = ws1_rx.try_recv().unwrap().into_text().unwrap();
        assert!(first.contains(roster), "live-verified initial frame carries roster");
        assert!(!st.inflight["t1"].frame.contains(roster), "replay frame omits roster");
        assert!(st.inflight["t1"].pending_brains.is_some());

        // 3. Reconnect before ack: replays roster-free frame with same buffer_id and clears pending_brains
        let (ws2_tx, mut ws2_rx) = mpsc::channel(16);
        st.conn = Some((2, ws2_tx));
        st.frame(FromGateway::Hello).await;
        let _descriptor = ws2_rx.try_recv().unwrap();
        let replayed = ws2_rx.try_recv().unwrap().into_text().unwrap();
        let replayed_json: serde_json::Value = serde_json::from_str(&replayed).unwrap();
        assert_eq!(replayed_json["bufferId"], "t1", "preserves bufferId on replay");
        assert!(!replayed.contains(roster), "reconnect replay never sends stale roster");
        assert!(st.inflight["t1"].pending_brains.is_none(), "pending_brains cleared on replay");
        st.frame(FromGateway::InboundAck { buffer_id: "t1".into() }).await;
        assert!(st.brains_sent.is_empty(), "ack of roster-free replay does not suppress future roster");

        // 4. Connected + live check denies: outbound frame omits roster
        allow.store(false, std::sync::atomic::Ordering::SeqCst);
        let mut ts2 = turn("npub1paul", None, false, true);
        ts2.turn = "t2".into();
        st.start(ts2).await;
        let denied = ws2_rx.try_recv().unwrap().into_text().unwrap();
        assert!(!denied.contains(roster), "revoked audience never receives roster");
        assert!(st.inflight["t2"].pending_brains.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
