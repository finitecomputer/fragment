//! The fragment's live socket (`__live`), one per page: channel
//! subscriptions resumed from a cursor, presence, change signals, and the
//! page's live queries. Each socket's state lives in its hibernation
//! attachment, so a hibernated object still knows who subscribed to what.
//! The frames are `fragment_proto::live::{LiveIn, LiveOut}`: every message
//! is decoded into one before anything reads it, and a frame that does not
//! decode is answered with an error naming why.
//!
//! A subscribe answers one page: at most `CHANNEL_PAGE` records and about
//! `CHANNEL_PAGE_MAX_BYTES` of frames. With `more`, the socket is not live
//! on the channel yet, and the client subscribes again from `next`; the
//! page that reaches the end makes it live. A record appended while a
//! client pages comes in a later page, never live ahead of the records
//! before it, so a client's cursor never jumps a gap.
//!
//! A socket is sent a channel's record or draft only on a decision that
//! holds now (`sends_to`): its role, the one a connect decides
//! (`permit::decide` over the caller's standing), reads the channel as it
//! is declared now (`socket_reads`), and a socket signed by a key was
//! asked who it is within `LIVE_IDENTITY_MS`. A follower that is not is
//! closed with 4001 (`ROLE_CHANGED`), never skipped: the library
//! reconnects, decided afresh, and resubscribes each channel from its
//! cursor, which a channel above its role refuses until it may read it
//! again; so no record is missed. Each time who it is is asked again
//! (below), its role is decided again too, and one that would differ now
//! closes it with 4001 as well. So what the fragment decides reaches
//! every socket at once: a member removed or their role changed, a person
//! joining (their agents' sockets reopen: a hold applies beside its
//! person), the visibility, the share link (decided as a socket opens),
//! and a deploy that changes a channel's read role or drops a channel
//! (every socket reopens, plane.rs `install_rows`, so one refused it
//! subscribes again as it may now). And what the registry
//! holds of who it is reaches a key's socket (an agent held lower by its
//! owner, a key revoked) within `LIVE_IDENTITY_MS` plus one reconnect, and
//! a cookie's (a sign-out) at its next frame after that. A socket asks
//! the same `decide` at its subscribe and at each query. Removing a member
//! closes theirs, and rotating the share link closes link holders' (4003);
//! deleting the fragment closes every socket (4004). Both codes are final:
//! the browser library does not reconnect after them. A member whose role
//! changes here has theirs closed with 4001 at once.
//!
//! A query over the socket runs as the socket's principal and role, as its
//! subscriptions read, and outside the public call budget (ops.rs): no
//! HTTP request, router, or registry lookup a run. Its bound is the
//! principal's (`fragment_core::live::QueryBudget`), shared by its
//! sockets. Opening a socket at the public role is one call of the public
//! budget, so reconnecting to get more is bounded as calls are.
//!
//! A signed-in socket acts as who it connected as, at the role it
//! connected with, until the registry is asked again with the credential
//! it connected with, and its role decided again with what it answers: at
//! its next frame once `LIVE_IDENTITY_MS` passed, or half that for a key's
//! socket, so a client that pings that often (a computer's follower, the
//! CLI) is never past the bound when a broadcast comes. A key is a public key, kept in the
//! socket's attachment, so it is asked about after waking too; a cookie's
//! token is a secret, held in this activation's memory only. A socket
//! whose credential no longer names its principal (a sign-out, an ended
//! session, a revoked key), or whose cookie this activation does not hold
//! (it woke from hibernation), is closed with 4001, and its page
//! reconnects as whoever it is now. A computer's follower and a phone sign
//! with a key: each reconnect costs them a catch-up, and a phone shows it.
//! A page's (a cookie's) is unseen.
//!
//! A fragment holds at most `LIVE_SOCKETS_MAX` sockets, and a principal at
//! most `LIVE_SOCKETS_PER_PRINCIPAL`. Presence comes whole in `hello`,
//! then one change at a time, each encoded once and sent to every socket
//! (the O(N) bytes of a change, never O(N²)); a socket's changes past
//! `PRESENCE_PER_S` a second are dropped.

use std::collections::{BTreeMap, BTreeSet};

use fragment_core::live::{presence_admit, QueryBudget, QueryRefused};
use fragment_core::facet::Answered;
use fragment_core::npub;
use fragment_core::permit::{Action, Standing};
use fragment_proto::live::{Answer, Cursor, LiveIn, LiveOut, Present, Query, Subscribe};
use fragment_proto::{limits, valid_op_id, ChannelRecord, ErrorBody, ErrorCode, OpKind, Role, Via, Visibility};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use worker::*;

use crate::error::{CellError, CellResult};
use crate::fragment::{Caller, FragmentCell, MetaKey};
use crate::js;
use crate::ops::Invocation;
use crate::routed::Credential;

/// Channels one socket may follow.
const SUBSCRIPTIONS_MAX: usize = 16;
/// Records read at a time while a page fills: a page stops at its byte
/// budget long before a thousand records of 64 KiB are in memory.
const PAGE_READ_BATCH: usize = 50;
/// The close code for a socket whose member's role changed, or whose
/// identity is checked again: not final, so the page reconnects and hears
/// who it is now.
const ROLE_CHANGED: u16 = 4001;
/// The close code for a socket whose page may no longer see the fragment
/// (a member removed, the share link rotated, a page signed out): final,
/// so the browser library dials no more and tells its page.
pub(crate) const ACCESS_ENDED: u16 = 4003;
/// A close frame's reason, at most (RFC 6455 5.5: a control frame's 125
/// bytes, less the code's two).
const CLOSE_REASON_MAX_BYTES: usize = 123;
/// Every live socket's tag.
const LIVE_TAG: &str = "live";

/// A page's socket this fragment refuses (401 or 403: its person signed
/// out, or may no longer see it), opened and closed at once, for good
/// (4003), not refused as an HTTP answer. A browser shows no page a
/// refused upgrade's status, only a failed connection, so the page's
/// library dialled again as after a network failure: every half minute,
/// for as long as the page stayed open. And Firefox counts each refused
/// handshake against every socket to that address and path (RFC 6455
/// 7.2.3; its `FailDelayManager` keys an address, a path and a port), and
/// every fragment's socket is `/__live` on the platform's addresses: it
/// held each next one back for up to a minute, one at a time, so one
/// signed-out page left open in a tab kept a new chat's socket in that
/// browser from opening for minutes (Austin, 2026-10-25: an empty chat
/// on the web, even after a reload, that his phone opened). A handshake
/// that completes clears that count, and 4003 is final to the library,
/// pages already open included, which says so to its page (`closed`).
pub(crate) fn refused_page(why: &str) -> CellResult<Response> {
    let reason = &why[..why.floor_char_boundary(CLOSE_REASON_MAX_BYTES)];
    let pair = WebSocketPair::new()?;
    pair.server.accept()?;
    pair.server.close(Some(ACCESS_ENDED), Some(reason))?;
    Ok(Response::from_websocket(pair.client)?)
}

#[derive(Serialize, Deserialize, Clone)]
pub struct LiveState {
    pub id: String,
    pub principal: String,
    pub role: Role,
    pub subs: Vec<String>,
    pub presence: Option<Value>,
    /// When the socket's next presence change is due at its steady pace
    /// (`presence_admit`); 0 lets its first changes through.
    pub presence_at: i64,
    /// When the registry last said who a signed-in socket is.
    pub checked_at: i64,
    /// The key (64 hex, public) a socket signed in with: what the registry
    /// is asked again, however long the object slept. None on a cookie's
    /// socket, and in attachments written before releases kept it (closed
    /// at their next check, as all were); an older release ignores it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Whether it opened with the share link: its role is decided again
    /// as it was decided as it connected (`still_who`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub link: bool,
    /// Whether what it is sent is held while someone else's ask of its
    /// agent is told (asks.rs, `LiveMemory::held`): one whose held frames
    /// this activation does not have (it woke) is closed, never sent past
    /// them. An older release ignores it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
}

impl LiveState {
    /// Whether someone signed in on this socket: an anonymous visitor's
    /// principal names no one the registry knows.
    fn signed(&self) -> bool {
        !self.principal.starts_with(npub::ANON_PREFIX)
    }
}

/// The passes a subscribe's catch-up takes to hand its agent what it reads
/// (`catch_up_handed`), each told before the next: past them it reconnects.
const CATCH_UP_PASSES: usize = 4;

/// What this activation knows of its live sockets besides their
/// attachments, which are the source: after the object wakes, it starts
/// empty and is gathered from them again. Nothing here is authoritative.
#[derive(Default)]
pub(crate) struct LiveMemory {
    /// The sockets (ids) that may follow each channel, gathered from the
    /// attachments at the first append of the activation (`None` before).
    /// A subscribe that makes a socket live adds it in the same step that
    /// writes its attachment, so a follower is never missing; each append
    /// that scans puts its channel's set back to the followers it found,
    /// so one that left (or went without its close event) stays at most
    /// until then. An append to a channel whose set is empty scans nothing.
    followers: Option<BTreeMap<String, BTreeSet<String>>>,
    /// Mutations applied in this activation: each refills every
    /// principal's query budget.
    changes: u64,
    /// Each principal's query budget, shared by its sockets.
    queries: BTreeMap<String, QueryBudget>,
    /// The cookie (a session's or a frame's) each signed-in socket
    /// connected with, by socket id: what the registry is asked again once
    /// `LIVE_IDENTITY_MS` passed. Memory only, never an attachment (a
    /// token is a secret, never stored); a cookie's socket this activation
    /// holds none for is closed at that point. A key is `LiveState::key`.
    credentials: BTreeMap<String, Credential>,
    /// When the fragment's next draft is due at its steady pace
    /// (`presence_admit`'s, across its drafts).
    draft_at: i64,
    /// What each agent's sockets were sent (socket id, frame) while
    /// someone else's ask of it is told (asks.rs): sent once it is, in
    /// order. One whose ask waits with nothing held here (it woke) is
    /// closed at its next record instead (`broadcast_record`).
    held: BTreeMap<String, Vec<(String, String)>>,
}

fn state_of(ws: &WebSocket) -> Option<LiveState> {
    ws.deserialize_attachment::<LiveState>().ok().flatten()
}

/// What a broadcast reads of a socket's attachment: its id, whose it is,
/// its role, the channels it follows, and when a key's socket was last asked who it is,
/// and no more (its presence is any JSON a page set). Every release's
/// attachment has carried them (`LiveState`).
#[derive(Deserialize)]
struct Follows {
    id: String,
    principal: String,
    role: Role,
    subs: Vec<String>,
    checked_at: i64,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    held: bool,
}

/// Whether a follower is sent what a channel read at `read` carries (none:
/// not declared now), on a decision that holds now: its role reads it,
/// and a key's socket was asked who it is within `LIVE_IDENTITY_MS`. One
/// that is not is closed (4001), never skipped (the module doc): records
/// and drafts alike.
fn sends_to(ws: &WebSocket, st: &Follows, read: Option<Role>, now: i64) -> bool {
    let why = if st.key.is_some() && now - st.checked_at >= limits::LIVE_IDENTITY_MS {
        "who you are is checked again: reconnect"
    } else if !read.is_some_and(|read| socket_reads(st.role, read).is_ok()) {
        "what you follow changed: reconnect"
    } else {
        return true;
    };
    let _ = ws.close(Some(ROLE_CHANGED), Some(why));
    false
}

/// Whether a socket at `role` reads what needs `read` (a channel, a
/// query): `decide`, over the socket's kept standing.
fn socket_reads(role: Role, read: Role) -> CellResult<Role> {
    crate::fragment::decide(Visibility::Members, Standing::kept(role), Action::Read(read))
}

fn follows_of(ws: &WebSocket) -> Option<Follows> {
    ws.deserialize_attachment::<Follows>().ok().flatten()
}

fn send(ws: &WebSocket, frame: &LiveOut) {
    let _ = ws.send_with_str(frame.encode());
}

/// A query running on a socket: it is done when this drops, however its
/// run ended.
struct Running<'a> {
    cell: &'a FragmentCell,
    principal: String,
    /// The run's name in its principal's budget: its socket's and the
    /// page's id, so two tabs' ids never collide.
    run: String,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        // the budget went if the map was pruned meanwhile
        if let Some(budget) = self.cell.live.borrow_mut().queries.get_mut(&self.principal) {
            budget.done(&self.run);
        }
    }
}

/// Everyone on `sockets` who shares presence.
fn present_on(sockets: &[WebSocket]) -> Vec<Present> {
    sockets.iter().filter_map(state_of).filter_map(|s| Some(Present { id: s.id, principal: s.principal, data: s.presence? })).collect()
}

impl FragmentCell {
    /// Who is here now, as every page's presence list holds them: one
    /// entry a socket that shares presence (a job's `presence` step).
    pub(crate) fn present(&self) -> Vec<Present> {
        present_on(&self.state.get_websockets_with_tag(LIVE_TAG))
    }

    /// Opens a live socket for a caller who can see the fragment, resolved
    /// from `credential` (kept to ask the registry again later).
    pub(crate) fn live(&self, req: &Request, caller: &Caller, credential: Option<Credential>, principal: &str, link: bool) -> CellResult<Response> {
        if !req.headers().get("upgrade")?.is_some_and(|u| u.eq_ignore_ascii_case("websocket")) {
            return Err(CellError::invalid("__live is a WebSocket; send Upgrade: websocket"));
        }
        let role = self.require(caller, link, Role::Public)?;
        let sockets = self.state.get_websockets_with_tag(LIVE_TAG);
        if sockets.len() >= limits::LIVE_SOCKETS_MAX {
            return Err(CellError::new(ErrorCode::RateLimited, format!("this fragment has {} live sockets open, its most; try again later", sockets.len())));
        }
        let display = npub::display(principal);
        let who = format!("who:{display}");
        let mine = self.state.get_websockets_with_tag(&who).len();
        if mine >= limits::LIVE_SOCKETS_PER_PRINCIPAL {
            return Err(CellError::new(ErrorCode::RateLimited, format!("you have {mine} live sockets open on this fragment, the most one may; close a page")));
        }
        // Opening a socket is a public call for a caller holding the public
        // floor alone, so a new socket's queries are paid for once.
        if role == Role::Public && !self.rate.borrow_mut().allow(principal, js::now_ms()) {
            return Err(CellError::new(ErrorCode::RateLimited, "too many public calls this minute; retry shortly"));
        }
        let presence = present_on(&sockets);
        let tag = match caller.principal() {
            Some(p) if self.has_standing(caller)? => format!("p:{p}"),
            _ if link => "view".to_string(),
            _ => "anon".to_string(),
        };
        let pair = WebSocketPair::new()?;
        let tags = [LIVE_TAG, &tag, &who];
        self.state.accept_websocket_with_tags(&pair.server, &tags);
        let signed_in = caller.principal().is_some();
        // a key goes in the attachment, a cookie's token in memory alone
        let (key, cookie) = match credential.filter(|_| signed_in) {
            Some(Credential::Key(key)) => (Some(key), None),
            cookie => (None, cookie),
        };
        assert!(key.as_deref().is_none_or(npub::is_hex_key), "the router forwards a key it checked");
        let st = LiveState {
            id: js::random_hex::<8>(),
            principal: display,
            role,
            subs: vec![],
            presence: None,
            presence_at: 0,
            checked_at: if signed_in { js::now_ms() } else { 0 },
            key,
            link,
            held: false,
        };
        assert_eq!(st.signed(), signed_in, "a signed-in socket's principal is not an anonymous one");
        if let Some(cookie) = cookie {
            self.live.borrow_mut().credentials.insert(st.id.clone(), cookie);
        }
        pair.server.serialize_attachment(&st)?;
        // the page its person's session speaks to: a frame session's own
        // (the platform's, or a private home's), else the platform's; and
        // where outside senders reach it when that is not there (a
        // self-hosted box's public inbox, or the platform's own when a
        // private home frames it: never the home's)
        let embedder = caller.signed.as_ref().and_then(|s| s.embedder.as_deref());
        let platform = self.cfg.frame_page(embedder).unwrap_or_else(|| self.cfg.platform());
        let inbox = self.cfg.inbox().or_else(|| (platform != self.cfg.platform()).then(|| self.cfg.platform()));
        send(&pair.server, &LiveOut::Hello { id: st.id, principal: st.principal, role, platform, presence, limits: Some(self.cfg.uploads), inbox });
        Ok(Response::from_websocket(pair.client)?)
    }

    /// One socket's presence changed, to every socket (its own too): one
    /// frame, encoded once, and no attachment read.
    fn broadcast_presence(&self, change: Present) {
        let frame = LiveOut::Presence(change).encode();
        for ws in self.state.get_websockets_with_tag(LIVE_TAG) {
            let _ = ws.send_with_str(&frame);
        }
    }

    /// A record to the sockets following its channel, each on a decision
    /// that holds now (`sends_to`): none are looked at when no socket may
    /// follow it (`LiveMemory::followers`).
    pub(crate) fn broadcast_record(&self, r: &ChannelRecord) {
        if !self.followed(&r.channel) {
            return;
        }
        let (read, now) = (self.channel_read_role(&r.channel).ok(), js::now_ms());
        let frame = LiveOut::record_frame(r);
        // an agent handed someone else's ask is sent nothing before it is
        // told (asks.rs): held, in order, or closed when nothing holds it
        let waiting = self.asks_waiting();
        let mut found = BTreeSet::new();
        for ws in self.state.get_websockets_with_tag(LIVE_TAG) {
            let Some(st) = follows_of(&ws) else { continue };
            if st.subs.contains(&r.channel) && sends_to(&ws, &st, read, now) {
                let mut memory = self.live.borrow_mut();
                match memory.held.get_mut(&st.principal) {
                    Some(held) if st.held || waiting.contains(&st.principal) => held.push((st.id.clone(), frame.clone())),
                    // what it held is gone with the activation, or its
                    // agent's ask waits with nothing to hold it: reconnect
                    _ if st.held || waiting.contains(&st.principal) => {
                        drop(memory);
                        let _ = ws.close(Some(ROLE_CHANGED), Some("a turn of yours here is being opened: reconnect"));
                        continue;
                    }
                    _ => {
                        drop(memory);
                        let _ = ws.send_with_str(&frame);
                    }
                }
                found.insert(st.id);
            }
        }
        if let Some(followers) = self.live.borrow_mut().followers.as_mut() {
            followers.insert(r.channel.clone(), found);
        }
    }

    /// A draft to the sockets following its channel, each on a decision
    /// that holds now (`sends_to`), at most
    /// `limits::PRESENCE_PER_S` a second across the fragment (a poster
    /// sends only its latest): `false` when past that pace, and dropped.
    /// `thinking`: ms a text step's model has reasoned with no words yet.
    pub(crate) fn broadcast_draft(&self, channel: &str, principal: &str, turn: &str, text: Option<&str>, thinking: Option<u64>) -> bool {
        let now = js::now_ms();
        let due = self.live.borrow().draft_at;
        let Some(next) = presence_admit(due, now) else { return false };
        self.live.borrow_mut().draft_at = next;
        if !self.followed(channel) {
            return true;
        }
        let read = self.channel_read_role(channel).ok();
        let frame = LiveOut::Draft { channel: channel.to_string(), principal: principal.to_string(), turn: turn.to_string(), text: text.map(str::to_string), at: now, thinking };
        for ws in self.state.get_websockets_with_tag(LIVE_TAG) {
            if follows_of(&ws).is_some_and(|st| st.subs.iter().any(|c| c == channel) && sends_to(&ws, &st, read, now)) {
                send(&ws, &frame);
            }
        }
        true
    }

    pub(crate) fn broadcast_changed(&self, op: &str) {
        self.live.borrow_mut().changes += 1;
        let frame = LiveOut::Changed { op: op.to_string() }.encode();
        for ws in self.state.get_websockets_with_tag(LIVE_TAG) {
            let _ = ws.send_with_str(&frame);
        }
    }

    /// Whether any socket may follow `channel`, from the followers this
    /// activation gathered (the first call gathers them).
    fn followed(&self, channel: &str) -> bool {
        let mut memory = self.live.borrow_mut();
        let followers = memory.followers.get_or_insert_with(|| {
            let mut gathered: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
            for st in self.state.get_websockets_with_tag(LIVE_TAG).iter().filter_map(follows_of) {
                for c in st.subs {
                    gathered.entry(c).or_default().insert(st.id.clone());
                }
            }
            gathered
        });
        followers.get(channel).is_some_and(|sockets| !sockets.is_empty())
    }

    /// A socket goes live on a channel, or stops following it.
    fn set_follower(&self, channel: &str, socket: &str, follows: bool) {
        let mut memory = self.live.borrow_mut();
        let Some(followers) = memory.followers.as_mut() else { return };
        let sockets = followers.entry(channel.to_string()).or_default();
        if follows {
            sockets.insert(socket.to_string());
        } else {
            sockets.remove(socket);
        }
    }

    /// Test fleets: forgets what this activation knows of its sockets, as
    /// waking from hibernation does (`/api/test/fragment` `forget-live`).
    pub(crate) fn live_forget(&self) {
        assert!(self.cfg.test_hooks, "only a test fleet forgets its sockets on demand");
        *self.live.borrow_mut() = LiveMemory::default();
    }

    /// Test fleets: makes every socket's identity check `ms` older, as if
    /// that long had passed (`/api/test/fragment` `age-live`). Answers how
    /// many sockets it aged.
    pub(crate) fn live_age(&self, ms: i64) -> CellResult<usize> {
        assert!(self.cfg.test_hooks, "only a test fleet ages its sockets on demand");
        let sockets = self.state.get_websockets_with_tag(LIVE_TAG);
        for ws in &sockets {
            if let Some(mut st) = state_of(ws) {
                st.checked_at -= ms;
                ws.serialize_attachment(&st)?;
            }
        }
        Ok(sockets.len())
    }

    /// Test fleets: a socket's upgrade waits while `hold-live` is on, at
    /// most `TEST_HOLD_MAX_MS`, saying so (`live-held`): a test changes the
    /// fragment between who it is being asked and its accept.
    pub(crate) async fn held_live(&self) -> CellResult<()> {
        use crate::jobs::{TEST_HOLD_MAX_MS, TEST_HOLD_POLL_MS};
        assert!(self.cfg.test_hooks, "only a test fleet holds an upgrade");
        for _ in 0..TEST_HOLD_MAX_MS / TEST_HOLD_POLL_MS {
            if self.meta(MetaKey::TestHoldLive)?.is_none() {
                return Ok(());
            }
            self.set_meta(MetaKey::TestLiveHeld, "1")?;
            Delay::from(std::time::Duration::from_millis(TEST_HOLD_POLL_MS)).await;
        }
        Ok(())
    }

    /// Whether a socket of `principal`'s follows `channel` live: what is
    /// appended there reaches it now (asks.rs `asks_noted`).
    pub(crate) fn follows_live(&self, principal: &str, channel: &str) -> bool {
        self.followed(channel) && self.state.get_websockets_with_tag(&format!("who:{principal}")).iter().filter_map(follows_of).any(|st| st.subs.iter().any(|c| c == channel))
    }

    /// `agents`' sockets hold what they are sent from here (asks.rs: each
    /// was handed someone else's ask, told next).
    pub(crate) fn hold_live(&self, agents: &[String]) {
        for a in agents {
            let had = self.live.borrow().held.contains_key(a);
            self.live.borrow_mut().held.entry(a.clone()).or_default();
            for ws in self.state.get_websockets_with_tag(&format!("who:{a}")) {
                let Some(mut st) = state_of(&ws) else { continue };
                if st.held && !had {
                    // what it held went with an activation: it catches up
                    let _ = ws.close(Some(ROLE_CHANGED), Some("a turn of yours here is being opened: reconnect"));
                } else if !st.held {
                    st.held = true;
                    let _ = ws.serialize_attachment(&st);
                }
            }
        }
    }

    /// `agent`'s asks here were told (`told`: its sockets are sent what
    /// they held, in order; while a newer one is still to tell, they hold
    /// on), or were not (closed, 4001: each reconnects and catches up once
    /// they are, asks.rs `asks_settled`).
    pub(crate) fn asks_released(&self, agent: &str, told: bool) {
        if told && self.asks_waiting().contains(agent) {
            return;
        }
        let held = self.live.borrow_mut().held.remove(agent);
        for ws in self.state.get_websockets_with_tag(&format!("who:{agent}")) {
            let Some(mut st) = state_of(&ws) else { continue };
            match &held {
                // what it held, in order, and it holds nothing more
                Some(frames) if told => {
                    for (_, frame) in frames.iter().filter(|(id, _)| *id == st.id) {
                        let _ = ws.send_with_str(frame);
                    }
                    if st.held {
                        st.held = false;
                        let _ = ws.serialize_attachment(&st);
                    }
                }
                // not told, or what it held gone with an activation: it
                // reconnects and catches up once it is
                _ if st.held || !told => {
                    let _ = ws.close(Some(ROLE_CHANGED), Some("a turn of yours here could not be opened yet: reconnect"));
                }
                _ => {}
            }
        }
    }

    /// Closes every live socket so that its page reconnects, decided afresh:
    /// what the fragment's channels let it read changed (plane.rs).
    pub(crate) fn reopen_live(&self, reason: &str) {
        self.reopen_sockets(LIVE_TAG, reason);
    }

    /// Closes the sockets of `tag` so that their pages reconnect: a
    /// member's role changed.
    pub(crate) fn reopen_sockets(&self, tag: &str, reason: &str) {
        for ws in self.state.get_websockets_with_tag(tag) {
            let _ = ws.close(Some(ROLE_CHANGED), Some(reason));
        }
    }

    /// One message on a live socket: decoded, then answered. A refusal
    /// goes back on the socket as an error frame; the socket stays open.
    pub(crate) async fn live_message(&self, ws: &WebSocket, text: &str) {
        let Some(mut st) = state_of(ws) else { return };
        if !self.still_who(ws, &mut st).await {
            return;
        }
        let answered = match crate::json_text::<LiveIn>(text) {
            Ok(LiveIn::Query(query)) => {
                send(ws, &LiveOut::Result(self.live_query(&st, query).await));
                Ok(())
            }
            // an agent's catch-up hands it what it reads (asks.rs), sent
            // once its turns here are told, or it reconnects to ask again
            Ok(LiveIn::Subscribe(sub)) => match self.catch_up_handed(&st.principal, &sub).await {
                Ok(()) => self.live_frame(ws, st, LiveIn::Subscribe(sub)),
                Err(e) => {
                    // said as the edge says it (the platform's own failure,
                    // a reference), within a close frame's reason
                    let why = e.public_message();
                    let _ = ws.close(Some(ROLE_CHANGED), Some(&why[..why.floor_char_boundary(CLOSE_REASON_MAX_BYTES)]));
                    return;
                }
            },
            Ok(frame) => self.live_frame(ws, st, frame),
            Err(e) => Err(CellError::invalid(format!("a live frame: {e}"))),
        };
        if let Err(e) = answered {
            send(ws, &LiveOut::Error { message: e.public_message() });
        }
    }

    /// A subscribe's catch-up, as it hands what it reads to an agent
    /// (asks.rs `asks_handed`): its turns told first. Nothing for anyone
    /// else, and nothing when its channel does not read.
    async fn catch_up_handed(&self, principal: &str, sub: &Subscribe) -> CellResult<()> {
        // what is appended while one is told is handed at the next pass:
        // the page goes out (no await between) after one hands nothing new
        for _ in 0..CATCH_UP_PASSES {
            let Ok(after) = self.subscribe_after(&sub.channel, &sub.from) else { return Ok(()) };
            let records = self.read_channel(&sub.channel, after, limits::CHANNEL_PAGE)?;
            if !self.asks_handed(principal, &records, after)? && !self.asks_waiting().contains(principal) {
                return Ok(());
            }
            self.asks_settled(principal).await?;
        }
        Err(CellError::new(ErrorCode::RateLimited, "asks keep coming as this catches up: reconnect"))
    }

    /// Where a subscribe reads from: after its cursor, or its last `n`
    /// (a page opening near the end of a long channel).
    fn subscribe_after(&self, channel: &str, from: &Cursor) -> CellResult<i64> {
        Ok(match from {
            Cursor::Last(n) => (self.channel_head(channel)? - (*n).clamp(0, limits::CHANNEL_PAGE as i64)).max(0),
            Cursor::After(n) => (*n).max(0),
        })
    }

    fn live_frame(&self, ws: &WebSocket, mut st: LiveState, frame: LiveIn) -> CellResult<()> {
        match frame {
            LiveIn::Ping => send(ws, &LiveOut::Pong),
            LiveIn::Subscribe(Subscribe { channel, from }) => {
                socket_reads(st.role, self.channel_read_role(&channel)?)?;
                let live = st.subs.contains(&channel);
                if !live && st.subs.len() >= SUBSCRIPTIONS_MAX {
                    return Err(CellError::invalid(format!("a socket follows at most {SUBSCRIPTIONS_MAX} channels")));
                }
                let after = self.subscribe_after(&channel, &from)?;
                let (frames, next, more) = self.live_page(&channel, after)?;
                // live only with the last page (the module doc)
                if more && live {
                    st.subs.retain(|c| c != &channel);
                    ws.serialize_attachment(&st)?;
                    self.set_follower(&channel, &st.id, false);
                } else if !more && !live {
                    st.subs.push(channel.clone());
                    ws.serialize_attachment(&st)?;
                    self.set_follower(&channel, &st.id, true);
                }
                for f in &frames {
                    let _ = ws.send_with_str(f);
                }
                send(ws, &LiveOut::Subscribed { channel, next, more });
            }
            LiveIn::Unsubscribe { channel } => {
                st.subs.retain(|c| c != &channel);
                ws.serialize_attachment(&st)?;
                self.set_follower(&channel, &st.id, false);
            }
            LiveIn::Presence { data } => {
                let size = data.to_string().len();
                if size > limits::PRESENCE_MAX_BYTES {
                    return Err(CellError::too_large("presence data", size, limits::PRESENCE_MAX_BYTES));
                }
                let Some(at) = presence_admit(st.presence_at, js::now_ms()) else {
                    return Err(CellError::new(ErrorCode::RateLimited, format!("presence changes past {} a second are dropped", limits::PRESENCE_PER_S)));
                };
                let had = st.presence.is_some();
                st.presence = (!data.is_null()).then_some(data);
                st.presence_at = at;
                ws.serialize_attachment(&st)?;
                // clearing presence that was never shared changes nothing
                if had || st.presence.is_some() {
                    self.broadcast_presence(Present { id: st.id, principal: st.principal, data: st.presence.unwrap_or(Value::Null) });
                }
            }
            LiveIn::Query(_) => unreachable!("live_message answers a query"),
        }
        Ok(())
    }

    /// Whether a socket still acts as who it connected as, at the role a
    /// connect would decide now (the module doc); a registry that cannot
    /// answer closes it too: fail closed.
    async fn still_who(&self, ws: &WebSocket, st: &mut LiveState) -> bool {
        let now = js::now_ms();
        // a key's socket before it reaches the bound at a broadcast (`sends_to`)
        let due = if st.key.is_some() { limits::LIVE_IDENTITY_MS / 2 } else { limits::LIVE_IDENTITY_MS };
        if !st.signed() || now - st.checked_at < due {
            return true;
        }
        let credential = match &st.key {
            Some(key) => Some(Credential::Key(key.clone())),
            None => self.live.borrow().credentials.get(&st.id).cloned(),
        };
        let same = match (credential, self.meta(MetaKey::Name)) {
            (Some(credential), Ok(Some(name))) => match credential.resolve(&self.env, &name).await {
                Ok(Some(signed)) if npub::display(&signed.identity.id) == st.principal => Some(Caller::of(signed)),
                Ok(_) | Err(_) => None,
            },
            _ => None,
        };
        // the role a connect would decide now, after the last await: one
        // that differs is reconnected to, at it
        let role = same.map(|caller| self.require(&caller, st.link, Role::Public).ok());
        if role == Some(Some(st.role)) {
            st.checked_at = now;
            if ws.serialize_attachment(&*st).is_ok() {
                return true;
            }
        }
        self.live.borrow_mut().credentials.remove(&st.id);
        let why = if role.is_some() { "your role here changed: reconnect" } else { "who you are is checked again: reconnect" };
        let _ = ws.close(Some(ROLE_CHANGED), Some(why));
        false
    }

    /// A query over the socket, admitted by its principal's budget and
    /// answered with its id: a refusal is the answer's, as `__op` would
    /// refuse it.
    async fn live_query(&self, st: &LiveState, query: Query) -> Answer {
        let Query { id, op, input } = query;
        let outcome = match self.admit_query(&st.principal, &st.id, &id) {
            Ok(running) => {
                let ran = self.socket_query(st, &op, &id, input).await;
                drop(running);
                ran.map(|r| r.result)
            }
            Err(e) => Err(e),
        };
        Answer { id, outcome: outcome.map_err(|e| ErrorBody { error: e.code, message: e.message, reason: e.reason, retry_after_ms: e.retry_after_ms }) }
    }

    fn admit_query(&self, principal: &str, socket: &str, id: &str) -> CellResult<Running<'_>> {
        if !valid_op_id(id) {
            return Err(CellError::invalid("a query's id must match ^[A-Za-z0-9._:-]{1,128}$"));
        }
        let mut memory = self.live.borrow_mut();
        let change = memory.changes;
        // One budget a principal. Past as many as there may be sockets, the
        // idle ones go (a principal whose sockets all left keeps one until
        // then); one that goes while its principal is here starts afresh,
        // which opening sockets (public calls) bounds.
        if memory.queries.len() >= limits::LIVE_SOCKETS_MAX && !memory.queries.contains_key(principal) {
            memory.queries.retain(|_, budget| !budget.idle());
        }
        let run = format!("{socket}/{id}");
        let admitted = memory.queries.entry(principal.to_string()).or_default().admit(&run, change);
        match admitted {
            Ok(()) => Ok(Running { cell: self, principal: principal.to_string(), run }),
            Err(QueryRefused::InFlight) => Err(CellError::invalid(format!("query {id} is still running on this socket: one run at a time for each id"))),
            Err(QueryRefused::Spent) => Err(CellError::new(
                ErrorCode::RateLimited,
                format!("you ran {} queries over live sockets since the fragment last changed: run it over HTTP, or after the next change", limits::LIVE_QUERIES_MAX),
            )),
        }
    }

    /// Runs query `op` as the socket's principal and role (both fixed when
    /// it connected), as `__op` runs one but for the public call budget.
    async fn socket_query(&self, st: &LiveState, op: &str, id: &str, input: Value) -> CellResult<Answered> {
        let decl = self.declared(op)?;
        if decl.kind != OpKind::Query {
            return Err(CellError::invalid(format!("{op} is not a query: only queries run over the live socket (call it through __op)")));
        }
        socket_reads(st.role, decl.role)?;
        let inv = Invocation { principal: &st.principal, asker: None, other: None, role: st.role, op, decl, id: id.to_string(), input, depth: 0, via: Via::Call, trigger: None };
        self.invoke(inv).await
    }

    /// The newest record's seq on a channel (0 when it has none).
    fn channel_head(&self, channel: &str) -> CellResult<i64> {
        let rows = self.rows("SELECT MAX(seq) AS n FROM records WHERE channel = ?", vec![channel.into()])?;
        Ok(rows.first().and_then(|r| r["n"].as_i64()).unwrap_or(0))
    }

    /// One page of a channel after `after` (the module doc's bounds): the
    /// frames, the cursor after them, and whether more may follow.
    fn live_page(&self, channel: &str, after: i64) -> CellResult<(Vec<String>, i64, bool)> {
        let mut frames: Vec<String> = vec![];
        let (mut next, mut bytes) = (after, 0usize);
        for _ in 0..limits::CHANNEL_PAGE.div_ceil(PAGE_READ_BATCH) {
            let batch = self.read_channel(channel, next, PAGE_READ_BATCH)?;
            let end = batch.len() < PAGE_READ_BATCH;
            for r in batch {
                assert!(r.seq > next, "a channel reads in order");
                let seq = r.seq;
                let frame = LiveOut::record_frame(&r);
                if !frames.is_empty() && bytes + frame.len() > limits::CHANNEL_PAGE_MAX_BYTES {
                    return Ok((frames, next, true));
                }
                bytes += frame.len();
                next = seq;
                frames.push(frame);
                if frames.len() == limits::CHANNEL_PAGE {
                    return Ok((frames, next, true));
                }
            }
            if end {
                return Ok((frames, next, false));
            }
        }
        panic!("a page read {} full batches without filling {} records", limits::CHANNEL_PAGE.div_ceil(PAGE_READ_BATCH), limits::CHANNEL_PAGE);
    }

    /// A live socket closed: its presence goes, with its query budget and
    /// its place among followers.
    pub(crate) fn live_closed(&self, ws: &WebSocket) {
        let Some(st) = state_of(ws) else { return };
        {
            let mut memory = self.live.borrow_mut();
            memory.credentials.remove(&st.id);
            if let Some(followers) = memory.followers.as_mut() {
                for c in &st.subs {
                    if let Some(sockets) = followers.get_mut(c) {
                        sockets.remove(&st.id);
                    }
                }
            }
        }
        if st.presence.is_some() {
            self.broadcast_presence(Present { id: st.id, principal: st.principal, data: Value::Null });
        }
    }
}
