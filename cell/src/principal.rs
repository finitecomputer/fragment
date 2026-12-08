//! The `Principal` cell: one Durable Object per identity (an npub), holding
//! the index of the fragments it belongs to (what `GET /api/fragments`
//! lists). The fragments are the authority; each delivers its changes here
//! from an outbox, versioned so a late delivery never undoes a newer one.
//! A fragment's row in its owner's list also carries its sharing (who may
//! open it, its members and guests, the invites waiting), sent with each
//! change to them (the access view, share.rs, asks a fragment for who
//! they are only when they count someone else), and
//! every row its agents (a chat's lead first), sent with each change to
//! them; a chat's row shows its newest message from this person's search
//! (below). So the platform's page reads this one cell and wakes no
//! fragment. Which keys an identity holds is the registry's (registry.rs).
//!
//! Six things here are the person's own, not a fragment's:
//!
//! - **Archived**, **on their dock** and **pinned**, flags on their row
//!   (`PUT /api/fragments/{name}/archived`, `…/dock`, `…/pinned`): their
//!   view of the fragment, which no fragment's change touches. Each goes
//!   when they leave the fragment, or it is made again (not archived, on
//!   the dock, not pinned).
//! - **The microphone** (`PUT /api/fragments/{name}/microphone`): their yes
//!   to its page using it, asked once by the shell (FIN-615, PR 11), on its
//!   row, gone as a pin goes; for a chat of the release's chat template
//!   (its face says so), their one yes for every such chat (`person_own`).
//!   A row's list says which is lent (`microphone`), derived, never kept.
//! - **Seen** (`PUT /api/fragments/{name}/seen`): the place in a chat's
//!   search entries (below) up to which they have seen its messages, so
//!   its row counts the rest as `unread` (at most
//!   `limits::LISTED_UNREAD_MAX`). A chat they never marked counts every
//!   entry it holds. Kept beside the row, never on it (a table of its own,
//!   which an older list gains as it starts: docs/technical-debt-ledger.md,
//!   "Objects made before versioned schemas"), and gone with their entries when they
//!   leave the fragment, or it is made again. An entry names no author, so a
//!   message of their own sent from elsewhere counts too.
//! - **Search** (docs/cloudflare-v1.md, decision 9 and lesson 12): the text
//!   of the messages in the fragments they are in, which each fragment sends
//!   from an outbox of its own (search.rs), in FTS5. An entry is keyed by its
//!   fragment and its place in that fragment's log (`n`), so a delivery sent
//!   twice, or late, adds nothing twice. Entries are fenced by the row: a
//!   delivery is taken only while the row names a role, at the incarnation
//!   it was sent from, and only the messages of the channels the row names
//!   as searched; the row's removal (or a new incarnation) drops them all,
//!   and a row that names other channels drops the rest; a search reads
//!   only entries of rows that name a role. At most
//!   `SEARCH_ENTRIES_PER_FRAGMENT_MAX` a fragment and `SEARCH_ENTRIES_MAX` in
//!   all are kept, the oldest going first. A chat's newest entry is its
//!   row's `preview` (and `previewAt`, when it was said); a chat with none here (no message every member may
//!   read, or its entries gone past the total) shows none.
//! - **Watching** (`GET /api/fragments/watch`; Paul on p5, 2026-10-05: an
//!   app his agent made did not show in his sidebar until he reloaded):
//!   the person's open shells, and any CLI, hold a socket here, hibernated
//!   (the router decided whose list it is). Each change this list applies
//!   (a row's, newer than the one it holds: a fragment made, shared with
//!   them, changed, left or deleted; their archiving or their dock; or a chat's message
//!   new here, its preview) is told to every
//!   one as `{type: "changed"}`, naming nothing: each page reads the list
//!   again with its own credential, so a socket that outlives its session
//!   learns only that something changed. A socket closed or lost misses
//!   nothing a page needs: it reads the list again as it reconnects. At
//!   most `LIST_WATCHERS_MAX` at once; nothing is read from them.
//!
//!   Each owner of what they are told (FIN-458, `GET /api/notices`) tells
//!   the same sockets when its notices change (`calls::Changed`),
//!   so a page reads them again with the list: their computer, and the
//!   registry for the invites waiting on their emails (one made, renewed,
//!   answered or taken back). One frame for all, naming nothing.
//! - **Their export** (docs/api.md, Export; export.rs): everything that is
//!   theirs as one archive in R2, built here on this cell's alarm, which is
//!   its only use, its place kept in its tables (`exports`, `export_tail`,
//!   `export_parts`, `export_blobs`) between slices.
//!
//! **Wiped** (docs/api.md, Operators): a wipe of its person (or of the
//! person who owns its agent) closes its sockets and empties it in one
//! step, leaving one row that says so (`wiped`). From then it takes
//! nothing and lists nothing: a change still on its way from a fragment's
//! outbox is taken (so the outbox forgets it) and kept nowhere, so nothing
//! of a wiped person's list comes back. An identity is never made again.
//!
//! **Its calls** are `calls`' types, each a POST of its body to its route,
//! and a page's socket (`watch`). Only platform code calls a list: the
//! router hands it no request of a client's.

pub(crate) mod calls;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use fragment_core::npub;
use fragment_core::search::{self, Query};
use fragment_proto::{
    limits, valid_channel_name, ErrorCode, FragmentKind, FragmentList, ListedFragment, ListedRecord, MessageHit, PendingSessionPlacement, Reason, Role, SearchAnswer, Seen, SessionArchiveShard,
    SessionCreatePlacement, SessionExistingPlacement, SessionPlacementState, Sharing,
};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use worker::wasm_bindgen::{JsCast, JsValue};
use worker::*;

use crate::error::{CellError, CellResult};
use crate::routed::{decode, reply};
use calls::{
    AbortSessionPlacement, BeginSessionCommit, Call, Changed, ClaimSessionPlacement, ClaimSessionPlacementAnswer, CommitSessionPlacement, ConfirmSessionPlacement, DismissNoticeCall,
    EndSessionCommit, ExportDownload, ExportLever, ExportNow, ExportStart, Face, ForgetNoticeAcksCall, GetSessionPlacement, IndexChange, List, ListLever, MarkNoticesReadCall, MarkSeen,
    NoticeAcks, Own, Search, SearchApplied, SearchBatch, SetOwn, WipeEnd, WipeEnded, WipeExports, WipePage, WipeRow, WipeView,
};

/// Safety TTL for an in-flight guarded Session Archive placement/creation gate
/// in case the router worker terminates before calling `CommitSessionPlacement`
/// or `AbortSessionPlacement`.
const PLACEMENT_CLAIM_TTL_MS: i64 = 30_000;
/// Safety TTL for an in-flight conversation commit held by a `Fragment` DO
/// across `CodeStorage` commit so `replaceFrom` cannot move a key mid-commit.
const SESSION_COMMIT_TTL_MS: i64 = 60_000;
/// Window during which a newly created `sessions` shard name is remembered in
/// memory if its `IndexChange` has not yet landed in `memberships`.
const PLACEMENT_RECENT_TTL_MS: i64 = 60_000;
/// Maximum pending `(session_key -> shard)` placements held at once for one owner.
const SESSION_PLACEMENTS_MAX: usize = 4096;
/// Age after which an unconfirmed placement row may be pruned if the pending
/// table reaches `SESSION_PLACEMENTS_MAX`.
const SESSION_PLACEMENT_STALE_MS: i64 = 86_400_000;
/// Key in `person_own` storing this owner's monotonic Session Archive placement version.
const PLACEMENT_VERSION_KEY: &str = "sessions-placement-version";

#[derive(Default)]
pub(crate) struct PlacementGate {
    in_flight: Option<InFlightPlacement>,
    recent: Vec<(String, i64)>,
    committing: BTreeMap<String, InFlightSessionCommit>,
}

struct InFlightPlacement {
    token: String,
    expires_at: i64,
}

struct InFlightSessionCommit {
    commit_id: String,
    shard: String,
    expires_at: i64,
}

/// The rows one `WipeView` page lists.
const WIPE_VIEW_PAGE: i64 = 200;

/// A page's socket's route (`watch`): the one call that is no request and answer.
const WATCH: &str = "/watch";
/// The tag of the sockets that watch this list.
const WATCH_TAG: &str = "watch";
/// A watching socket's first frame, as it opens.
const HELLO: &str = r#"{"type":"hello"}"#;
/// What a watching socket is told of a change: no more.
const CHANGED: &str = r#"{"type":"changed"}"#;

/// The columns `List` and a search read of a row, its listed records
/// (`listed`), a chat's newest search
/// entry (`said`, and when: `said_at`), read by its place in its fragment's log, and its entries
/// after the place its person last saw (`unread`), counted up to the one
/// bound number (`limits::LISTED_UNREAD_MAX`, `listed_binds`). Its
/// readers order it, and a search narrows it to the rows it names.
const LISTED: &str = "SELECT fragment AS name, role, sharing, face, archived, dock, pinned,
  CASE WHEN json_extract(face, '$.chatRelease') THEN COALESCE((SELECT value FROM person_own WHERE name = 'microphone-chats'), 0) ELSE microphone END AS microphone,
  (SELECT records FROM listed l WHERE l.fragment = m.fragment) AS listed,
  CASE WHEN json_extract(face, '$.kind') = 'chat'
    THEN (SELECT text FROM search_entries e WHERE e.fragment = m.fragment ORDER BY e.n DESC LIMIT 1) END AS said,
  CASE WHEN json_extract(face, '$.kind') = 'chat'
    THEN (SELECT at FROM search_entries e WHERE e.fragment = m.fragment ORDER BY e.n DESC LIMIT 1) END AS said_at,
  CASE WHEN json_extract(face, '$.kind') = 'chat'
    THEN (SELECT COUNT(*) FROM (SELECT 1 FROM search_entries e WHERE e.fragment = m.fragment
      AND e.n > COALESCE((SELECT n FROM seen s WHERE s.fragment = m.fragment), 0) LIMIT ?)) ELSE 0 END AS unread
  FROM memberships m WHERE role IS NOT NULL";

// exported by the cell's build alone (lib.rs, "Two Workers, one crate")
#[cfg_attr(feature = "cell", durable_object)]
pub struct PrincipalCell {
    pub(crate) state: State,
    /// The state as the runtime handed it (a synchronous transaction's).
    pub(crate) raw: JsValue,
    pub(crate) env: Env,
    /// Its person was wiped (`wiped`'s row, read as it starts): it takes
    /// nothing more.
    pub(crate) wiped: Cell<bool>,
    /// The fleet has test levers (`FRAGMENT_TEST_SECRET`): `ListLever` and
    /// `ExportLever` answer.
    pub(crate) test_hooks: bool,
    /// Its schema as it started (schema.rs): ready, or refused.
    pub(crate) schema: crate::schema::Schema,
    /// Owner-scoped Session Archive placement/creation gate, serializing
    /// concurrent shard creation and bridging `IndexChange` delivery lag.
    pub(crate) placement_gate: RefCell<PlacementGate>,
}

/// A `memberships` row as `List` reads it.
#[derive(Deserialize)]
struct Listed {
    name: String,
    role: Role,
    sharing: Option<String>,
    face: Option<String>,
    archived: i64,
    microphone: i64,
    dock: i64,
    pinned: i64,
    listed: Option<String>,
    said: Option<String>,
    said_at: Option<i64>,
    unread: i64,
}

impl Own {
    /// Its column on a row.
    fn column(self) -> &'static str {
        match self {
            Own::Archived => "archived",
            Own::Dock => "dock",
            Own::Pinned => "pinned",
            Own::Microphone => "microphone",
        }
    }
}

/// A search's hit: a matching entry's place, and its snippet.
#[derive(Deserialize)]
struct Hit {
    fragment: String,
    channel: String,
    seq: i64,
    at: i64,
    snippet: Option<String>,
}

#[cfg(feature = "cell")]
impl DurableObject for PrincipalCell {
    fn new(state: State, env: Env) -> Self {
        let raw: JsValue = state._inner().into();
        let state = State::from(raw.clone().unchecked_into::<worker_sys::DurableObjectState>());
        let sql = state.storage().sql();
        let schema = crate::schema::Schema::start(&raw, sql.clone(), &fragment_core::migrate::PRINCIPAL, &state.id().to_string());
        let wiped = schema.wiped(&sql);
        let test_hooks = crate::config::Config::from_env(&env).test_hooks;
        PrincipalCell { state, raw, env, wiped: Cell::new(wiped), test_hooks, schema, placement_gate: RefCell::new(PlacementGate::default()) }
    }

    async fn fetch(&self, req: Request) -> Result<Response> {
        if let Some(refused) = crate::routed::refused(&req, &crate::config::Config::from_env(&self.env).deploy_id)? {
            return Ok(refused);
        }
        if let Some(probed) = crate::routed::probed(&req, &self.schema)? {
            return Ok(probed);
        }
        match self.route(req).await {
            Ok(r) => Ok(r),
            Err(e) => e.response(),
        }
    }

    // its person's export, built a slice at a time (export.rs)
    async fn alarm(&self) -> Result<Response> {
        if self.schema.refused_alarm(&self.state, None).await? {
            return Response::ok("ok");
        }
        self.export_alarm().await;
        Response::ok("ok")
    }

    // A watching socket says nothing the list reads.
    async fn websocket_message(&self, _ws: WebSocket, _message: WebSocketIncomingMessage) -> Result<()> {
        Ok(())
    }

    async fn websocket_close(&self, ws: WebSocket, code: usize, reason: String, _clean: bool) -> Result<()> {
        let code = if code == 1005 || code == 1006 { 1000 } else { code as u16 };
        let _ = ws.close(Some(code), Some(reason));
        Ok(())
    }

    async fn websocket_error(&self, _ws: WebSocket, _error: Error) -> Result<()> {
        Ok(())
    }
}

impl PrincipalCell {
    pub(crate) fn sql(&self) -> SqlStorage {
        self.state.storage().sql()
    }

    fn rows(&self, q: &str, binds: Vec<SqlStorageValue>) -> CellResult<Vec<Value>> {
        Ok(self.sql().exec(q, binds)?.to_array::<Value>()?)
    }

    fn typed<T: serde::de::DeserializeOwned>(&self, q: &str, binds: Vec<SqlStorageValue>) -> CellResult<Vec<T>> {
        Ok(self.sql().exec(q, binds)?.to_array::<T>()?)
    }

    fn count(&self, q: &str, binds: Vec<SqlStorageValue>) -> CellResult<i64> {
        let rows = self.rows(q, binds)?;
        let n = rows.first().and_then(|r| r["n"].as_i64()).ok_or_else(|| CellError::host(format!("a count answered no number: {q}")))?;
        assert!(n >= 0, "a count is never negative");
        Ok(n)
    }

    async fn route(&self, mut req: Request) -> CellResult<Response> {
        let path = req.path();
        if path == WATCH {
            if self.wiped.get() {
                return Err(CellError::new(ErrorCode::NotFound, "this list's person was wiped: it has no socket"));
            }
            self.schema.ready()?;
            return self.watch(&req);
        }
        let body = req.bytes().await?;
        if self.test_hooks && (path == ListLever::PATH || path == ExportLever::PATH) {
            return self.levers(&path, &body);
        }
        // a wipe ends a list that refuses its schema too, and a wiped
        // list answers as one, refused or not (schema.rs)
        match path.as_str() {
            WipeView::PATH => return reply::<WipeView>(self.wipe_view(decode(&body)?)),
            WipeEnd::PATH => return reply::<WipeEnd>(self.wipe_end()),
            // its export's objects first: the step that ends it awaits nothing
            WipeExports::PATH => return reply::<WipeExports>(self.wipe_exports(decode(&body)?).await),
            _ => {}
        }
        if self.wiped.get() {
            return self.wiped_answer(&path);
        }
        self.schema.ready()?;
        match path.as_str() {
            IndexChange::PATH => {
                let applied = self.index(decode(&body)?)?;
                if applied {
                    self.tell();
                }
                reply::<IndexChange>(Ok(()))
            }
            List::PATH => {
                let list: List = decode(&body)?;
                let rows: Vec<Listed> = self.typed(&format!("{LISTED} ORDER BY fragment"), listed_binds())?;
                let fragments = rows.into_iter().map(listed).collect::<CellResult<Vec<_>>>()?;
                let kind = if list.agent { fragment_proto::IdentityKind::Agent } else { fragment_proto::IdentityKind::Person };
                reply::<List>(Ok(FragmentList { fragments, limits: Some(crate::config::Config::from_env(&self.env).uploads_for(kind)) }))
            }
            SetOwn::PATH => {
                self.set_own(decode(&body)?)?;
                self.tell();
                reply::<SetOwn>(Ok(()))
            }
            MarkSeen::PATH => {
                let (seen, moved) = self.mark_seen(decode(&body)?)?;
                if moved {
                    self.tell();
                }
                reply::<MarkSeen>(Ok(seen))
            }
            SearchBatch::PATH => reply::<SearchBatch>(self.take_entries(decode(&body)?)),
            Search::PATH => reply::<Search>(self.search(&decode::<Search>(&body)?.q)),
            // their export (export.rs): the router's, for the signer
            ExportStart::PATH => reply::<ExportStart>(self.start_export(&decode::<ExportStart>(&body)?.person).await),
            ExportNow::PATH => reply::<ExportNow>(self.export_now()),
            ExportDownload::PATH => self.download(decode(&body)?).await,
            // something of theirs the list does not hold changed: their pages read again
            Changed::PATH => {
                decode::<Changed>(&body)?;
                self.tell();
                reply::<Changed>(Ok(()))
            }
            GetSessionPlacement::PATH => {
                decode::<GetSessionPlacement>(&body)?;
                reply::<GetSessionPlacement>(self.get_session_placement())
            }
            ClaimSessionPlacement::PATH => reply::<ClaimSessionPlacement>(self.claim_session_placement(decode(&body)?)),
            CommitSessionPlacement::PATH => reply::<CommitSessionPlacement>(self.commit_session_placement(decode(&body)?)),
            AbortSessionPlacement::PATH => reply::<AbortSessionPlacement>(self.abort_session_placement(decode(&body)?)),
            ConfirmSessionPlacement::PATH => reply::<ConfirmSessionPlacement>(self.confirm_session_placement(decode(&body)?)),
            BeginSessionCommit::PATH => reply::<BeginSessionCommit>(self.begin_session_commit(decode(&body)?)),
            EndSessionCommit::PATH => reply::<EndSessionCommit>(self.end_session_commit(decode(&body)?)),
            NoticeAcks::PATH => {
                decode::<NoticeAcks>(&body)?;
                reply::<NoticeAcks>(self.notice_acks())
            }
            MarkNoticesReadCall::PATH => {
                let changed = self.mark_notices_read(decode(&body)?)?;
                if changed {
                    self.tell();
                }
                reply::<MarkNoticesReadCall>(Ok(()))
            }
            DismissNoticeCall::PATH => {
                let changed = self.dismiss_notice(decode(&body)?)?;
                if changed {
                    self.tell();
                }
                reply::<DismissNoticeCall>(Ok(()))
            }
            ForgetNoticeAcksCall::PATH => {
                self.forget_notice_acks(decode(&body)?)?;
                reply::<ForgetNoticeAcksCall>(Ok(()))
            }
            p => Err(CellError::new(ErrorCode::NotFound, format!("no route {p}"))),
        }
    }

    /// The levers (`ListLever`, `ExportLever`), on fleets with them only.
    /// Its schema's view answers on a list that refuses it.
    fn levers(&self, path: &str, body: &[u8]) -> CellResult<Response> {
        assert!(self.test_hooks, "a list's levers answer on fleets with them only");
        if path == ListLever::PATH {
            let lever: ListLever = decode(body)?;
            if lever.op == "schema" {
                return reply::<ListLever>(crate::schema::view(self.sql(), &fragment_core::migrate::PRINCIPAL));
            }
            if !self.wiped.get() {
                self.schema.ready()?;
            }
            return reply::<ListLever>(self.test_lever(&lever.op));
        }
        if !self.wiped.get() {
            self.schema.ready()?;
        }
        reply::<ExportLever>(self.export_lever(decode(body)?))
    }

    /// A list lever (`POST /api/test/list {identity, op}`) but its
    /// schema's view: `before-searched` makes it a list from before schema
    /// versions and before its rows named the channels searched (#186),
    /// whose table never gained the column (the lists on p5, 2026-10-08:
    /// every newer change to one is refused, 500), as this start goes on;
    /// the next refuses it, a reset required (schema.rs). Answers its columns.
    fn test_lever(&self, op: &str) -> CellResult<Value> {
        let columns = |sql: &SqlStorage| -> CellResult<Vec<String>> {
            let cols: Vec<Value> = sql.exec("PRAGMA table_info(memberships)", None)?.to_array()?;
            Ok(cols.iter().filter_map(|c| c["name"].as_str().map(str::to_string)).collect())
        };
        let sql = self.sql();
        match op {
            "before-searched" => {
                if columns(&sql)?.iter().any(|c| c == "searched") {
                    sql.exec("DROP TABLE IF EXISTS _schema; ALTER TABLE memberships DROP COLUMN searched", None)?;
                }
                let now = columns(&sql)?;
                assert!(!now.iter().any(|c| c == "searched"), "the list is one from before the column");
                Ok(json!({ "columns": now }))
            }
            "reset-placement-gate" => {
                // Simulates a Principal DO restart or expiry of the in-memory
                // placement/commit guards while keeping durable SQLite rows intact.
                let mut gate = self.placement_gate.borrow_mut();
                let committing = gate.committing.len();
                let had_in_flight = gate.in_flight.is_some();
                gate.committing.clear();
                gate.in_flight = None;
                Ok(json!({ "clearedCommitting": committing, "clearedInFlight": had_in_flight }))
            }
            other => Err(CellError::new(ErrorCode::NotFound, format!("no list lever {other}"))),
        }
    }

    /// What a wiped list answers: a change taken and kept nowhere, an empty
    /// list, a search that finds nothing, and no archiving, dock or seen.
    fn wiped_answer(&self, path: &str) -> CellResult<Response> {
        assert!(self.wiped.get(), "only a wiped list answers so");
        match path {
            IndexChange::PATH => reply::<IndexChange>(Ok(())),
            List::PATH => reply::<List>(Ok(FragmentList { fragments: vec![], limits: None })),
            SearchBatch::PATH => reply::<SearchBatch>(Ok(SearchApplied { member: false, applied: 0 })),
            Search::PATH => reply::<Search>(Ok(SearchAnswer { fragments: vec![], messages: vec![] })),
            NoticeAcks::PATH => reply::<NoticeAcks>(Ok(vec![])),
            p => Err(CellError::new(ErrorCode::NotFound, format!("no route {p}: this list's person was wiped"))),
        }
    }

    /// A wipe's read (wipe.rs): its rows a page at a time.
    fn wipe_view(&self, view: WipeView) -> CellResult<WipePage> {
        let rows: Vec<WipeRow> = self.typed(
            "SELECT fragment, role FROM memberships WHERE fragment > ? ORDER BY fragment LIMIT ?",
            vec![view.after.unwrap_or_default().into(), SqlStorageValue::Integer(WIPE_VIEW_PAGE + 1)],
        )?;
        let more = rows.len() as i64 > WIPE_VIEW_PAGE;
        let rows: Vec<WipeRow> = rows.into_iter().take(WIPE_VIEW_PAGE as usize).collect();
        Ok(WipePage { rows, more })
    }

    /// A wipe's end (wipe.rs): its sockets closed and every table dropped
    /// and made again empty, with the row that says it was wiped, in one
    /// step (no await).
    fn wipe_end(&self) -> CellResult<WipeEnded> {
        for ws in self.state.get_websockets() {
            let _ = ws.close(Some(4003), Some("this person was wiped"));
        }
        let rows = self.count("SELECT COUNT(*) AS n FROM memberships", vec![])?;
        // one step, no await: emptied and marked, or neither
        let sql = self.sql();
        crate::schema::remake(sql.clone(), &fragment_core::migrate::PRINCIPAL)?;
        if !self.wiped.get() {
            sql.exec("INSERT INTO wiped (at) VALUES (?)", vec![SqlStorageValue::Integer(crate::js::now_ms())])?;
        }
        self.wiped.set(true);
        *self.placement_gate.borrow_mut() = PlacementGate::default();
        assert_eq!(self.count("SELECT COUNT(*) AS n FROM memberships", vec![])?, 0, "a wiped list holds no row");
        assert_eq!(self.count("SELECT COUNT(*) AS n FROM wiped", vec![])?, 1, "a wiped list says so once");
        Ok(WipeEnded { rows: rows as u64 })
    }

    /// A socket that watches this list (the router decided whose it is):
    /// hibernated, told of each change (`tell`), at most
    /// `LIST_WATCHERS_MAX` at once.
    fn watch(&self, req: &Request) -> CellResult<Response> {
        if !req.headers().get("upgrade")?.is_some_and(|u| u.eq_ignore_ascii_case("websocket")) {
            return Err(CellError::invalid("a list is watched over a WebSocket; send Upgrade: websocket"));
        }
        let open = self.state.get_websockets_with_tag(WATCH_TAG).len();
        if open >= limits::LIST_WATCHERS_MAX {
            return Err(CellError::new(ErrorCode::RateLimited, format!("{open} pages watch this list, the most it tells; close one")));
        }
        let pair = WebSocketPair::new()?;
        self.state.accept_websocket_with_tags(&pair.server, &[WATCH_TAG]);
        pair.server.send_with_str(HELLO)?;
        Ok(Response::from_websocket(pair.client)?)
    }

    /// Tells every watching socket that the list changed. One that fails
    /// (closing as it is told) is its page's to reconnect, which reads the
    /// list again then.
    fn tell(&self) {
        let watching = self.state.get_websockets_with_tag(WATCH_TAG);
        assert!(watching.len() <= limits::LIST_WATCHERS_MAX, "a list holds at most its watchers");
        for ws in watching {
            let _ = ws.send_with_str(CHANGED);
        }
    }

    fn notice_acks(&self) -> CellResult<Vec<fragment_core::notice::NoticeAck>> {
        self.typed("SELECT id, read_at, dismissed_at FROM notice_acks", vec![])
    }

    fn prune_notice_acks(&self) -> CellResult<()> {
        // Bound dismissed and read-only rows independently so historical
        // dismissals can never starve newly read notices.
        let max = SqlStorageValue::Integer(fragment_core::notice::NOTICE_ACKS_MAX as i64);
        self.rows(
            "DELETE FROM notice_acks
             WHERE dismissed_at IS NOT NULL
               AND id NOT IN (
                 SELECT id FROM notice_acks
                 WHERE dismissed_at IS NOT NULL
                 ORDER BY dismissed_at DESC, id DESC
                 LIMIT ?
               )",
            vec![max.clone()],
        )?;
        self.rows(
            "DELETE FROM notice_acks
             WHERE dismissed_at IS NULL
               AND id NOT IN (
                 SELECT id FROM notice_acks
                 WHERE dismissed_at IS NULL
                 ORDER BY COALESCE(read_at, 0) DESC, id DESC
                 LIMIT ?
               )",
            vec![max],
        )?;
        Ok(())
    }

    fn forget_notice_acks(&self, call: ForgetNoticeAcksCall) -> CellResult<()> {
        let max = fragment_core::notice::NOTICE_ACKS_MAX * 2;
        if call.stale.len() > max {
            return Err(CellError::invalid(format!("at most {max} stale notice acks to forget at once")));
        }
        for ack in &call.stale {
            if fragment_core::notice::valid_notice_id(&ack.id) {
                // Guard with both `dismissed_at IS NULL` and observed `read_at`
                // so a concurrent dismissal or newer mark-read can never be erased.
                self.rows(
                    "DELETE FROM notice_acks WHERE id = ? AND dismissed_at IS NULL AND read_at = ?",
                    vec![ack.id.as_str().into(), SqlStorageValue::Integer(ack.read_at)],
                )?;
            }
        }
        Ok(())
    }

    fn mark_notices_read(&self, call: MarkNoticesReadCall) -> CellResult<bool> {
        if call.ids.len() > fragment_core::notice::NOTICE_READ_BATCH_MAX {
            return Err(CellError::invalid(format!("at most {} notice ids at once", fragment_core::notice::NOTICE_READ_BATCH_MAX)));
        }
        for id in &call.ids {
            if !fragment_core::notice::valid_notice_id(id) {
                return Err(CellError::invalid(format!("invalid notice id {id:?}")));
            }
        }
        if call.ids.is_empty() {
            return Ok(false);
        }
        let now = crate::js::now_ms();
        let mut any = false;
        for id in &call.ids {
            let rows = self.rows(
                "INSERT INTO notice_acks (id, read_at, dismissed_at) VALUES (?, ?, NULL)
                 ON CONFLICT (id) DO UPDATE SET read_at = excluded.read_at
                 WHERE notice_acks.read_at IS NULL OR notice_acks.read_at < excluded.read_at
                 RETURNING id",
                vec![id.as_str().into(), SqlStorageValue::Integer(now)],
            )?;
            if !rows.is_empty() {
                any = true;
            }
        }
        if any {
            self.prune_notice_acks()?;
        }
        Ok(any)
    }

    fn dismiss_notice(&self, call: DismissNoticeCall) -> CellResult<bool> {
        if !fragment_core::notice::valid_notice_id(&call.id) {
            return Err(CellError::invalid(format!("invalid notice id {:?}", call.id)));
        }
        let now = crate::js::now_ms();
        let rows = self.rows(
            "INSERT INTO notice_acks (id, read_at, dismissed_at) VALUES (?, ?, ?)
             ON CONFLICT (id) DO UPDATE SET
               read_at = COALESCE(notice_acks.read_at, excluded.read_at),
               dismissed_at = COALESCE(notice_acks.dismissed_at, excluded.dismissed_at)
             WHERE notice_acks.dismissed_at IS NULL RETURNING id",
            vec![call.id.as_str().into(), SqlStorageValue::Integer(now), SqlStorageValue::Integer(now)],
        )?;
        if !rows.is_empty() {
            self.prune_notice_acks()?;
            return Ok(true);
        }
        Ok(false)
    }

    /// Applies a fragment's change to its row, when it is newer than the
    /// row's. A change that removes the person, or comes from a new
    /// incarnation, drops what the row held for them: their archiving,
    /// their dock and their search entries; one that names the channels searched drops
    /// the entries of any other.
    fn index(&self, c: IndexChange) -> CellResult<bool> {
        if c.searched.as_ref().is_some_and(|s| s.len() > limits::CHANNELS_MAX || !s.iter().all(|ch| valid_channel_name(ch))) {
            return Err(CellError::invalid(format!("{}'s searched channels are more than a fragment declares, or not channels' names", c.fragment)));
        }
        if c.face.as_ref().is_some_and(|f| f.agents.len() > limits::LISTED_AGENTS_MAX || !f.agents.iter().all(|a| npub::is_identity(a))) {
            return Err(CellError::invalid(format!("{}'s agents are more than a row names, or not identities", c.fragment)));
        }
        if c.listed.len() > limits::LISTED_POSTERS_MAX || !c.listed.iter().all(fragment_core::listed::valid) {
            return Err(CellError::invalid(format!("{}'s listed records are more than a row carries, or not ones a fragment sends", c.fragment)));
        }
        // only a row a role names carries what its fragment's people do
        if c.role.is_none() && !c.listed.is_empty() {
            return Err(CellError::invalid(format!("{}'s change removes this person and carries listed records", c.fragment)));
        }
        let stored = self.rows("SELECT incarnation, version, role, face FROM memberships WHERE fragment = ?", vec![c.fragment.as_str().into()])?;
        let old_owned_sessions = stored.first().is_some_and(|r| {
            r["role"].as_str() == Some("owner")
                && r["face"]
                    .as_str()
                    .and_then(|f| crate::json_text::<Face>(f).ok())
                    .is_some_and(|f| f.kind == FragmentKind::Sessions)
        });
        let new_owned_sessions = c.role == Some(Role::Owner) && c.face.as_ref().is_some_and(|f| f.kind == FragmentKind::Sessions);
        let (newer, reborn) = match stored.first() {
            None => (true, false),
            Some(r) => {
                let (inc, ver) = (r["incarnation"].as_i64().unwrap_or(0), r["version"].as_i64().unwrap_or(0));
                (c.incarnation > inc || (c.incarnation == inc && c.version > ver), c.incarnation != inc)
            }
        };
        if !newer {
            return Ok(false);
        }
        let role = c.role.map_or(SqlStorageValue::Null, |r| r.as_str().into());
        let sharing = match &c.sharing {
            Some(s) => serde_json::to_string(s).map_err(|e| CellError::host(format!("sharing: {e}")))?.into(),
            None => SqlStorageValue::Null,
        };
        let face = match &c.face {
            Some(f) => serde_json::to_string(f).map_err(|e| CellError::host(format!("face: {e}")))?.into(),
            None => SqlStorageValue::Null,
        };
        let searched = match &c.searched {
            Some(s) => serde_json::to_string(s).map_err(|e| CellError::host(format!("searched: {e}")))?.into(),
            None => SqlStorageValue::Null,
        };
        let gone = c.role.is_none() || reborn;
        // the face is the change's, as every column but the person's own
        // (archiving, the dock, pins) is: a fragment sends its face on every row
        // a role names once it has one (it is never taken back within a
        // life), so a change without one is a life that has none yet, never
        // the face of one before it; no change touches the person's own
        // but the one that ends what they were about
        self.rows(
            "INSERT INTO memberships (fragment, role, incarnation, version, sharing, face, archived, dock, searched) VALUES (?, ?, ?, ?, ?, ?, 0, 1, ?)
             ON CONFLICT (fragment) DO UPDATE SET role = excluded.role, incarnation = excluded.incarnation, version = excluded.version,
               sharing = excluded.sharing, face = excluded.face, searched = excluded.searched,
               archived = CASE WHEN ? THEN 0 ELSE memberships.archived END,
               dock = CASE WHEN ? THEN 1 ELSE memberships.dock END,
               pinned = CASE WHEN ? THEN 0 ELSE memberships.pinned END,
               microphone = CASE WHEN ? THEN 0 ELSE memberships.microphone END",
            vec![
                c.fragment.as_str().into(),
                role,
                SqlStorageValue::Integer(c.incarnation),
                SqlStorageValue::Integer(c.version),
                sharing,
                face,
                searched.clone(),
                SqlStorageValue::Integer(i64::from(gone)),
                SqlStorageValue::Integer(i64::from(gone)),
                SqlStorageValue::Integer(i64::from(gone)),
                SqlStorageValue::Integer(i64::from(gone)),
            ],
        )?;
        // what its people are doing is the change's whole, as its face is:
        // a row without any shows none
        match c.listed.is_empty() {
            true => self.rows("DELETE FROM listed WHERE fragment = ?", vec![c.fragment.as_str().into()])?,
            false => {
                let records = serde_json::to_string(&c.listed).map_err(|e| CellError::host(format!("listed: {e}")))?;
                self.rows(
                    "INSERT INTO listed (fragment, records) VALUES (?, ?) ON CONFLICT (fragment) DO UPDATE SET records = excluded.records",
                    vec![c.fragment.as_str().into(), records.into()],
                )?
            }
        };
        if gone {
            self.rows("DELETE FROM search_entries WHERE fragment = ?", vec![c.fragment.as_str().into()])?;
            self.rows("DELETE FROM seen WHERE fragment = ?", vec![c.fragment.as_str().into()])?;
            self.rows("DELETE FROM session_placements WHERE shard = ?", vec![c.fragment.as_str().into()])?;
            let mut gate = self.placement_gate.borrow_mut();
            gate.recent.retain(|(name, _)| name != &c.fragment);
            gate.committing.retain(|_, active| active.shard != c.fragment);
        } else if c.searched.is_some() {
            self.rows(
                "DELETE FROM search_entries WHERE fragment = ? AND channel NOT IN (SELECT value FROM json_each(?))",
                vec![c.fragment.as_str().into(), searched],
            )?;
        }
        if (old_owned_sessions != new_owned_sessions) || (gone && (old_owned_sessions || new_owned_sessions)) {
            let _ = self.bump_placement_version()?;
        }
        Ok(true)
    }

    fn placement_version(&self) -> CellResult<i64> {
        let rows = self.rows("SELECT value FROM person_own WHERE name = ?", vec![PLACEMENT_VERSION_KEY.into()])?;
        Ok(rows.first().and_then(|r| r["value"].as_i64()).unwrap_or(0))
    }

    fn bump_placement_version(&self) -> CellResult<i64> {
        let next = self.placement_version()? + 1;
        self.rows(
            "INSERT INTO person_own (name, value) VALUES (?, ?) ON CONFLICT (name) DO UPDATE SET value = excluded.value",
            vec![PLACEMENT_VERSION_KEY.into(), SqlStorageValue::Integer(next)],
        )?;
        Ok(next)
    }

    /// Owned `kind = "sessions"` shards alone (`name -> active`), never reading
    /// or returning any other fragment kind or non-owned archive.
    fn owned_session_shards(&self, now: i64) -> CellResult<BTreeMap<String, bool>> {
        let rows = self.rows(
            "SELECT fragment, archived FROM memberships WHERE role = 'owner' AND json_extract(face, '$.kind') = ? ORDER BY fragment",
            vec![FragmentKind::Sessions.as_str().into()],
        )?;
        let mut owned = BTreeMap::new();
        for r in rows {
            if let Some(name) = r["fragment"].as_str() {
                owned.insert(name.to_string(), r["archived"].as_i64().unwrap_or(0) == 0);
            }
        }
        let mut gate = self.placement_gate.borrow_mut();
        gate.recent.retain(|(name, exp)| *exp > now && !owned.contains_key(name));
        for (name, _) in &gate.recent {
            owned.insert(name.clone(), true);
        }
        Ok(owned)
    }

    fn stored_session_placements(&self) -> CellResult<BTreeMap<String, PendingSessionPlacement>> {
        let rows = self.rows(
            "SELECT key, shard, bytes, chunks, files FROM session_placements ORDER BY key LIMIT ?",
            vec![SqlStorageValue::Integer(SESSION_PLACEMENTS_MAX as i64)],
        )?;
        let mut out = BTreeMap::new();
        for r in rows {
            if let (Some(key), Some(shard)) = (r["key"].as_str(), r["shard"].as_str()) {
                out.insert(
                    key.to_string(),
                    PendingSessionPlacement {
                        shard: shard.to_string(),
                        bytes: u64::try_from(r["bytes"].as_i64().unwrap_or(0).max(0)).unwrap_or(0),
                        chunks: u64::try_from(r["chunks"].as_i64().unwrap_or(0).max(0)).unwrap_or(0),
                        files: u64::try_from(r["files"].as_i64().unwrap_or(0).max(0)).unwrap_or(0),
                    },
                );
            }
        }
        Ok(out)
    }

    fn get_session_placement(&self) -> CellResult<SessionPlacementState> {
        let now = crate::js::now_ms();
        let version = self.placement_version()?;
        let owned = self.owned_session_shards(now)?;
        let shards: Vec<SessionArchiveShard> = owned
            .iter()
            .map(|(name, &active)| SessionArchiveShard {
                name: name.clone(),
                active,
                private: false,
            })
            .collect();
        let placements: BTreeMap<String, PendingSessionPlacement> = self
            .stored_session_placements()?
            .into_iter()
            .filter(|(_, p)| owned.contains_key(&p.shard))
            .collect();
        assert!(placements.len() <= SESSION_PLACEMENTS_MAX, "session placements stay within bound");
        Ok(SessionPlacementState { version, shards, placements })
    }

    fn validate_session_placements(
        owned: &BTreeMap<String, bool>,
        placed: &BTreeMap<String, PendingSessionPlacement>,
        existing: &[SessionExistingPlacement],
        create_items: &[SessionCreatePlacement],
    ) -> CellResult<()> {
        for e in existing {
            let Some(&active) = owned.get(&e.shard) else {
                return Err(CellError::new(
                    ErrorCode::Conflict,
                    "target session archive shard is not an owned session archive; reload and retry",
                ));
            };
            if let Some(prev) = placed.get(&e.key) {
                if prev.shard != e.shard {
                    if e.replace_from.as_deref() != Some(prev.shard.as_str()) {
                        return Err(CellError::new(
                            ErrorCode::Conflict,
                            "conversation is already placed on another session archive shard; reload and retry",
                        ));
                    }
                    if !active {
                        return Err(CellError::new(
                            ErrorCode::Conflict,
                            "target session archive shard is archived; reload and retry",
                        ));
                    }
                }
            } else {
                if e.replace_from.is_some() {
                    return Err(CellError::new(
                        ErrorCode::Conflict,
                        "pending placement to move no longer exists; reload and retry",
                    ));
                }
                if e.is_new && !active {
                    return Err(CellError::new(
                        ErrorCode::Conflict,
                        "target session archive shard is archived; reload and retry",
                    ));
                }
            }
        }
        for c in create_items {
            if let Some(prev) = placed.get(&c.key) {
                if c.replace_from.as_deref() != Some(prev.shard.as_str()) {
                    return Err(CellError::new(
                        ErrorCode::Conflict,
                        "conversation is already placed on a session archive shard; reload and retry",
                    ));
                }
            } else if c.replace_from.is_some() {
                return Err(CellError::new(
                    ErrorCode::Conflict,
                    "pending placement to move no longer exists; reload and retry",
                ));
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn upsert_session_placement(&self, key: &str, shard: &str, lease: &str, bytes: u64, chunks: u64, files: u64, now: i64) -> CellResult<()> {
        let bytes_i64 = i64::try_from(bytes).unwrap_or(i64::MAX);
        let chunks_i64 = i64::try_from(chunks).unwrap_or(i64::MAX);
        let files_i64 = i64::try_from(files).unwrap_or(i64::MAX);
        self.rows(
            "INSERT INTO session_placements (key, shard, lease, bytes, chunks, files, at) VALUES (?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT (key) DO UPDATE SET shard = excluded.shard, lease = excluded.lease, bytes = excluded.bytes, chunks = excluded.chunks, files = excluded.files, at = excluded.at",
            vec![
                key.into(),
                shard.into(),
                lease.into(),
                SqlStorageValue::Integer(bytes_i64),
                SqlStorageValue::Integer(chunks_i64),
                SqlStorageValue::Integer(files_i64),
                SqlStorageValue::Integer(now),
            ],
        )?;
        Ok(())
    }

    fn reject_if_committing(&self, now: i64, existing: &[SessionExistingPlacement], create_items: &[SessionCreatePlacement]) -> CellResult<()> {
        let mut gate = self.placement_gate.borrow_mut();
        gate.committing.retain(|_, active| active.expires_at > now);
        for key in existing.iter().map(|e| e.key.as_str()).chain(create_items.iter().map(|c| c.key.as_str())) {
            if gate.committing.contains_key(key) {
                return Err(CellError::new(
                    ErrorCode::Conflict,
                    "a commit for this conversation is currently in flight; reload and retry",
                ).because(Reason::PlacementStale));
            }
        }
        Ok(())
    }

    fn claim_session_placement(&self, req: ClaimSessionPlacement) -> CellResult<ClaimSessionPlacementAnswer> {
        let now = crate::js::now_ms();
        {
            let mut gate = self.placement_gate.borrow_mut();
            if let Some(held) = &gate.in_flight {
                if held.expires_at > now {
                    return Err(CellError::new(
                        ErrorCode::Conflict,
                        "another session archive placement is already in flight for this owner; reload and retry",
                    ));
                }
                gate.in_flight = None;
            }
        }
        let current_version = self.placement_version()?;
        if req.if_version != current_version {
            return Err(CellError::new(
                ErrorCode::Conflict,
                "session archive placement changed since inspection; reload and retry",
            ));
        }
        self.reject_if_committing(now, &req.existing, &req.create_items)?;
        let owned = self.owned_session_shards(now)?;
        let placed = self.stored_session_placements()?;
        Self::validate_session_placements(&owned, &placed, &req.existing, &req.create_items)?;

        let new_keys = req.existing.iter().filter(|e| !placed.contains_key(&e.key)).count()
            + req.create_items.iter().filter(|c| !placed.contains_key(&c.key)).count();
        if placed.len() + new_keys > SESSION_PLACEMENTS_MAX {
            self.rows(
                "DELETE FROM session_placements WHERE at < ?",
                vec![SqlStorageValue::Integer(now - SESSION_PLACEMENT_STALE_MS)],
            )?;
            let remaining = self.count("SELECT COUNT(*) AS n FROM session_placements", vec![])? as usize;
            if remaining + new_keys > SESSION_PLACEMENTS_MAX {
                return Err(CellError::new(
                    ErrorCode::RateLimited,
                    format!("too many pending session archive placements ({remaining}); finish or confirm in-flight roll-ups first"),
                ));
            }
        }

        let has_moves = req.existing.iter().any(|e| e.replace_from.is_some())
            || req.create_items.iter().any(|c| c.replace_from.is_some());
        if req.create_items.is_empty() && !has_moves {
            let lease = req.token;
            for e in &req.existing {
                self.upsert_session_placement(&e.key, &e.shard, &lease, e.bytes, e.chunks, e.files, now)?;
            }
            let version = self.bump_placement_version()?;
            return Ok(ClaimSessionPlacementAnswer::Committed { version, lease });
        }

        // For any `replace_from` move, atomically revoke the old lease on the
        // source shard in SQLite BEFORE releasing control so NO new writer can
        // pass `BeginSessionCommit` for that key on `from` while the router
        // fences `from`'s `main` ref in `CodeStorage` (survives Principal DO
        // restarts and expiry of the in-memory `committing` map).
        for (key, from) in req
            .existing
            .iter()
            .filter_map(|e| e.replace_from.as_deref().map(|f| (e.key.as_str(), f)))
            .chain(req.create_items.iter().filter_map(|c| c.replace_from.as_deref().map(|f| (c.key.as_str(), f))))
        {
            self.rows(
                "UPDATE session_placements SET lease = '' WHERE key = ? AND shard = ?",
                vec![key.into(), from.into()],
            )?;
        }

        self.placement_gate.borrow_mut().in_flight = Some(InFlightPlacement {
            token: req.token,
            expires_at: now + PLACEMENT_CLAIM_TTL_MS,
        });
        Ok(ClaimSessionPlacementAnswer::Reserved)
    }

    fn commit_session_placement(&self, req: CommitSessionPlacement) -> CellResult<i64> {
        let now = crate::js::now_ms();
        let token_ok = {
            let mut gate = self.placement_gate.borrow_mut();
            let ok = gate.in_flight.as_ref().is_some_and(|h| h.token == req.token && h.expires_at > now);
            if ok {
                gate.in_flight = None;
            }
            for (name, _) in &req.created {
                if !gate.recent.iter().any(|(n, _)| n == name) {
                    gate.recent.push((name.clone(), now + PLACEMENT_RECENT_TTL_MS));
                }
            }
            ok
        };
        if !token_ok {
            if !req.created.is_empty() {
                let _ = self.bump_placement_version()?;
            }
            return Err(CellError::new(
                ErrorCode::Conflict,
                "session archive placement claim expired before commit; reload and retry",
            ));
        }
        let create_items: Vec<SessionCreatePlacement> = req.created.iter().flat_map(|(_, ks)| ks.iter().cloned()).collect();
        if let Err(err) = self.reject_if_committing(now, &req.existing, &create_items) {
            let _ = self.bump_placement_version()?;
            return Err(err);
        }
        let owned = self.owned_session_shards(now)?;
        let placed = self.stored_session_placements()?;
        if let Err(err) = Self::validate_session_placements(&owned, &placed, &req.existing, &create_items) {
            let _ = self.bump_placement_version()?;
            return Err(err);
        }
        for e in &req.existing {
            self.upsert_session_placement(&e.key, &e.shard, &req.token, e.bytes, e.chunks, e.files, now)?;
        }
        for (shard, items) in &req.created {
            for item in items {
                self.upsert_session_placement(&item.key, shard, &req.token, item.bytes, item.chunks, item.files, now)?;
            }
        }
        self.bump_placement_version()
    }

    fn abort_session_placement(&self, req: AbortSessionPlacement) -> CellResult<()> {
        let now = crate::js::now_ms();
        {
            let mut gate = self.placement_gate.borrow_mut();
            if gate.in_flight.as_ref().is_some_and(|h| h.token == req.token) {
                gate.in_flight = None;
            }
            for name in &req.created {
                if !gate.recent.iter().any(|(n, _)| n == name) {
                    gate.recent.push((name.clone(), now + PLACEMENT_RECENT_TTL_MS));
                }
            }
        }
        let mut cleared = 0u64;
        for (key, shard) in &req.materialized {
            let gone = self.rows(
                "DELETE FROM session_placements WHERE key = ? AND shard = ? RETURNING key",
                vec![key.as_str().into(), shard.as_str().into()],
            )?;
            cleared += gone.len() as u64;
        }
        if !req.created.is_empty() || cleared > 0 {
            let _ = self.bump_placement_version()?;
        }
        Ok(())
    }

    fn begin_session_commit(&self, req: BeginSessionCommit) -> CellResult<()> {
        let now = crate::js::now_ms();
        if req.lease.is_empty() {
            return Err(CellError::new(
                ErrorCode::Conflict,
                "session archive placement lease is missing or stale; reload and retry",
            ).because(Reason::PlacementStale));
        }
        {
            let mut gate = self.placement_gate.borrow_mut();
            gate.committing.retain(|_, active| active.expires_at > now);
            for key in &req.keys {
                if gate.committing.get(key).is_some_and(|a| a.commit_id != req.commit_id) {
                    return Err(CellError::new(
                        ErrorCode::Conflict,
                        "another commit for this conversation is already in flight; reload and retry",
                    ).because(Reason::PlacementStale));
                }
            }
        }
        for key in &req.keys {
            let rows = self.rows("SELECT shard, lease FROM session_placements WHERE key = ?", vec![key.as_str().into()])?;
            let valid = rows.first().is_some_and(|r| {
                r["shard"].as_str() == Some(req.shard.as_str()) && r["lease"].as_str() == Some(req.lease.as_str())
            });
            if !valid {
                return Err(CellError::new(
                    ErrorCode::Conflict,
                    "session archive placement lease is stale or moved to another shard; reload and retry",
                ).because(Reason::PlacementStale));
            }
        }
        let mut gate = self.placement_gate.borrow_mut();
        for key in req.keys {
            gate.committing.insert(
                key,
                InFlightSessionCommit {
                    commit_id: req.commit_id.clone(),
                    shard: req.shard.clone(),
                    expires_at: now + SESSION_COMMIT_TTL_MS,
                },
            );
        }
        Ok(())
    }

    fn end_session_commit(&self, req: EndSessionCommit) -> CellResult<()> {
        {
            let mut gate = self.placement_gate.borrow_mut();
            for key in &req.keys {
                if gate.committing.get(key).is_some_and(|a| a.commit_id == req.commit_id) {
                    gate.committing.remove(key);
                }
            }
        }
        if req.committed {
            let mut cleared = 0u64;
            for key in &req.keys {
                let gone = self.rows(
                    "DELETE FROM session_placements WHERE key = ? AND shard = ? AND lease = ? RETURNING key",
                    vec![key.as_str().into(), req.shard.as_str().into(), req.lease.as_str().into()],
                )?;
                cleared += gone.len() as u64;
            }
            if cleared > 0 {
                let _ = self.bump_placement_version()?;
            }
        }
        Ok(())
    }

    fn confirm_session_placement(&self, req: ConfirmSessionPlacement) -> CellResult<u64> {
        let mut cleared = 0u64;
        for item in &req.confirmed {
            let gone = match item.lease.as_deref().filter(|l| !l.is_empty()) {
                Some(lease) => self.rows(
                    "DELETE FROM session_placements WHERE key = ? AND shard = ? AND lease = ? RETURNING key",
                    vec![item.key.as_str().into(), item.shard.as_str().into(), lease.into()],
                )?,
                None => self.rows(
                    "DELETE FROM session_placements WHERE key = ? AND shard = ? RETURNING key",
                    vec![item.key.as_str().into(), item.shard.as_str().into()],
                )?,
            };
            cleared += gone.len() as u64;
        }
        if cleared > 0 {
            let _ = self.bump_placement_version()?;
        }
        Ok(cleared)
    }

    /// The person archives a fragment of theirs, or brings it back; takes
    /// it off their dock, or puts it back; pins it, or unpins it: only a row
    /// that names a role
    /// (404 for any other, as for a fragment they cannot see). The same
    /// again answers the same.
    fn set_own(&self, SetOwn { fragment, own, on }: SetOwn) -> CellResult<()> {
        let fragment = fragment.as_str();
        if !fragment_proto::valid_fragment_name(fragment) {
            return Err(CellError::invalid(format!("{fragment:?} is not a fragment's name (<label>--<suffix>)")));
        }
        let column = own.column();
        // a release chat's microphone is their one yes for every such chat
        if let Own::Microphone = own {
            let rows = self.rows("SELECT json_extract(face, '$.chatRelease') AS chat FROM memberships WHERE fragment = ? AND role IS NOT NULL", vec![fragment.into()])?;
            let Some(row) = rows.first() else {
                return Err(CellError::new(ErrorCode::NotFound, format!("no fragment {fragment} of yours")));
            };
            if row["chat"].as_i64() == Some(1) {
                self.rows(
                    "INSERT INTO person_own (name, value) VALUES ('microphone-chats', ?) ON CONFLICT (name) DO UPDATE SET value = excluded.value",
                    vec![SqlStorageValue::Integer(i64::from(on))],
                )?;
                return Ok(());
            }
        }
        let changed = self.rows(
            &format!("UPDATE memberships SET {column} = ? WHERE fragment = ? AND role IS NOT NULL RETURNING {column}, role, json_extract(face, '$.kind') AS kind"),
            vec![SqlStorageValue::Integer(i64::from(on)), fragment.into()],
        )?;
        let Some(row) = changed.first() else {
            return Err(CellError::new(ErrorCode::NotFound, format!("no fragment {fragment} of yours")));
        };
        assert_eq!(changed.len(), 1, "a fragment is one row");
        assert_eq!(row[column].as_i64(), Some(i64::from(on)), "the row says what was set");
        if matches!(own, Own::Archived) && row["role"].as_str() == Some("owner") && row["kind"].as_str() == Some(FragmentKind::Sessions.as_str()) {
            let _ = self.bump_placement_version()?;
        }
        Ok(())
    }

    /// The person has seen a fragment's messages up to its newest entry
    /// here: only a row that names a role (404 for any other, as for a
    /// fragment they cannot see). The place never goes back, so the same
    /// again changes nothing. Answers what the row counts now (none), and
    /// whether the place moved (only then are their pages told).
    fn mark_seen(&self, s: MarkSeen) -> CellResult<(Seen, bool)> {
        if !fragment_proto::valid_fragment_name(&s.fragment) {
            return Err(CellError::invalid(format!("{:?} is not a fragment's name (<label>--<suffix>)", s.fragment)));
        }
        let held = self.count("SELECT COUNT(*) AS n FROM memberships WHERE fragment = ? AND role IS NOT NULL", vec![s.fragment.as_str().into()])?;
        if held == 0 {
            return Err(CellError::new(ErrorCode::NotFound, format!("no fragment {} of yours", s.fragment)));
        }
        let newest = self.count("SELECT COALESCE(MAX(n), 0) AS n FROM search_entries WHERE fragment = ?", vec![s.fragment.as_str().into()])?;
        let was = self.rows("SELECT n FROM seen WHERE fragment = ?", vec![s.fragment.as_str().into()])?.first().and_then(|r| r["n"].as_i64());
        let moved = was.is_none_or(|n| newest > n);
        if moved {
            self.rows(
                "INSERT INTO seen (fragment, n) VALUES (?, ?) ON CONFLICT (fragment) DO UPDATE SET n = MAX(seen.n, excluded.n)",
                vec![s.fragment.as_str().into(), SqlStorageValue::Integer(newest)],
            )?;
        }
        let unread = self.count(
            "SELECT COUNT(*) AS n FROM search_entries WHERE fragment = ? AND n > (SELECT n FROM seen WHERE fragment = ?)",
            vec![s.fragment.as_str().into(), s.fragment.as_str().into()],
        )?;
        assert_eq!(unread, 0, "a fragment marked seen counts nothing unread");
        Ok((Seen { name: s.fragment, unread: 0 }, moved))
    }

    /// A fragment's messages, taken while this person holds a role on it
    /// at the incarnation they come from, and only those of the channels
    /// the row names as searched (a late batch's of a channel tightened
    /// since are not); each entry once. A row that names none yet (one
    /// from before rows did) takes nothing yet. Then the fragment's
    /// entries past its limit, and everyone's past the total, go, the
    /// oldest first. A chat's new message is its row's preview: the
    /// list's watchers are told.
    fn take_entries(&self, b: SearchBatch) -> CellResult<SearchApplied> {
        if !fragment_proto::valid_fragment_name(&b.fragment) {
            return Err(CellError::invalid(format!("{:?} is not a fragment's name", b.fragment)));
        }
        if b.entries.len() > limits::SEARCH_BATCH_MAX {
            return Err(CellError::invalid(format!("a delivery carries at most {} entries", limits::SEARCH_BATCH_MAX)));
        }
        for e in &b.entries {
            let valid = e.n >= 1 && e.seq >= 1 && e.at >= 0 && valid_channel_name(&e.channel) && e.text.len() <= limits::SEARCH_TEXT_MAX_BYTES;
            if !valid {
                return Err(CellError::invalid(format!("entry {} of {} is not one a fragment sends", e.n, b.fragment)));
            }
        }
        let fenced = self.rows(
            "SELECT searched, json_extract(face, '$.kind') = 'chat' AS chat FROM memberships WHERE fragment = ? AND role IS NOT NULL AND incarnation = ? AND searched IS NOT NULL",
            vec![b.fragment.as_str().into(), SqlStorageValue::Integer(b.incarnation)],
        )?;
        let Some(row) = fenced.first() else {
            return Ok(SearchApplied { member: false, applied: 0 });
        };
        let searched = row["searched"].as_str().expect("a fenced row names its searched channels");
        let searched: Vec<String> = crate::json_text(searched).map_err(|e| CellError::host(format!("{}'s stored searched channels: {e}", b.fragment)))?;
        let chat = row["chat"].as_i64() == Some(1);
        let mut applied = 0u64;
        for e in b.entries.iter().filter(|e| searched.contains(&e.channel)) {
            let added = self.rows(
                "INSERT INTO search_entries (fragment, n, channel, seq, at, text) VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT (fragment, n) DO NOTHING RETURNING id",
                vec![
                    b.fragment.as_str().into(),
                    SqlStorageValue::Integer(e.n),
                    e.channel.as_str().into(),
                    SqlStorageValue::Integer(e.seq),
                    SqlStorageValue::Integer(e.at),
                    e.text.as_str().into(),
                ],
            )?;
            applied += added.len() as u64;
        }
        assert!(applied <= b.entries.len() as u64, "each entry is taken at most once");
        // the fragment's newest; then everyone's newest
        self.rows(
            "DELETE FROM search_entries WHERE fragment = ? AND n <= (SELECT n FROM search_entries WHERE fragment = ? ORDER BY n DESC LIMIT 1 OFFSET ?)",
            vec![b.fragment.as_str().into(), b.fragment.as_str().into(), SqlStorageValue::Integer(limits::SEARCH_ENTRIES_PER_FRAGMENT_MAX)],
        )?;
        let over = self.count("SELECT COUNT(*) AS n FROM search_entries", vec![])? - limits::SEARCH_ENTRIES_MAX;
        if over > 0 {
            // kept to the total after every delivery, so one is over by at most its own
            assert!(over <= limits::SEARCH_BATCH_MAX as i64, "the total is kept after each delivery");
            self.rows("DELETE FROM search_entries WHERE id IN (SELECT id FROM search_entries ORDER BY at, id LIMIT ?)", vec![SqlStorageValue::Integer(over)])?;
        }
        if chat && applied > 0 {
            self.tell();
        }
        Ok(SearchApplied { member: true, applied })
    }

    /// `GET /api/search?q=`: the fragments whose title or label hold every
    /// word, then the newest messages that do, from fragments this person
    /// holds a role on now (a row's role is its fence: a removal arrives as
    /// its row's change, newer than any delivery before it).
    fn search(&self, q: &str) -> CellResult<SearchAnswer> {
        let query = Query::parse(q).map_err(|e| CellError::invalid(e.to_string()))?;
        let Some(fts) = query.fts() else {
            return Ok(SearchAnswer { fragments: vec![], messages: vec![] });
        };
        // each row's name and face alone (its title read as a list reads
        // it: `listed`), then the whole rows of the first few they match
        #[derive(Deserialize)]
        struct Named {
            name: String,
            face: Option<String>,
        }
        let rows: Vec<Named> = self.typed("SELECT fragment AS name, face FROM memberships WHERE role IS NOT NULL ORDER BY fragment", vec![])?;
        let named: Vec<String> = rows
            .into_iter()
            .filter(|r| query.names(&r.name, r.face.as_deref().and_then(|f| crate::json_text::<Face>(f).ok()).and_then(|f| f.title).as_deref()))
            .take(limits::SEARCH_FRAGMENTS_MAX)
            .map(|r| r.name)
            .collect();
        let fragments = match named.is_empty() {
            true => vec![],
            false => {
                let mut binds = listed_binds();
                binds.push(serde_json::to_string(&named).expect("names serialize").into());
                let rows: Vec<Listed> = self.typed(&format!("{LISTED} AND fragment IN (SELECT value FROM json_each(?)) ORDER BY fragment"), binds)?;
                rows.into_iter().map(listed).collect::<CellResult<Vec<_>>>()?
            }
        };
        assert!(fragments.len() <= limits::SEARCH_FRAGMENTS_MAX, "a search answers a bounded page");
        // the newest hits' places, then the snippets of those alone, in one
        // statement (each hit's rowid comes from a column, an INTEGER: a
        // bound number reaches SQLite as a REAL, which FTS5 takes as no
        // rowid bound at all)
        let hits: Vec<Hit> = self.typed(
            "WITH hits AS (SELECT e.id AS id, e.fragment AS fragment, e.channel AS channel, e.seq AS seq, e.at AS at
               FROM search_text JOIN search_entries e ON e.id = search_text.rowid
               JOIN memberships m ON m.fragment = e.fragment AND m.role IS NOT NULL
               WHERE search_text MATCH ? ORDER BY e.at DESC, e.id DESC LIMIT ?)
             SELECT h.fragment AS fragment, h.channel AS channel, h.seq AS seq, h.at AS at, snippet(search_text, 0, '', '', '…', 24) AS snippet
             FROM hits h JOIN search_text ON search_text.rowid = h.id WHERE search_text MATCH ? ORDER BY h.at DESC, h.id DESC",
            vec![fts.as_str().into(), SqlStorageValue::Integer(limits::SEARCH_MESSAGES_MAX as i64), fts.as_str().into()],
        )?;
        assert!(hits.len() <= limits::SEARCH_MESSAGES_MAX, "a search answers a bounded page");
        let messages = hits
            .into_iter()
            .filter(|hit| fragment_proto::valid_fragment_name(&hit.fragment))
            .map(|hit| MessageHit { snippet: search::snippet(hit.snippet.as_deref().unwrap_or_default()).to_string(), fragment: hit.fragment, channel: hit.channel, seq: hit.seq, at: hit.at })
            .collect();
        Ok(SearchAnswer { fragments, messages })
    }
}

/// `people`'s pages told their notices changed (`Changed`), after the
/// answer (`wait_until`), never on its path: best effort, a page not told
/// reads them next time. One future type for every owner that tells so
/// (the ledger, the registry), so the cell's Wasm carries one.
pub(crate) fn tell_later(state: &State, env: &Env, people: Vec<String>, event: &'static str) {
    let env = env.clone();
    state.wait_until(async move {
        for person in people {
            if let Err(e) = ask(&env, &person, &Changed {}).await {
                console_error!("{}", serde_json::json!({ "event": event, "person": person, "failed": e.message }));
            }
        }
    });
}

/// Asks `identity`'s list `call`: its answer, read as the call's type, or
/// its refusal as it named it.
pub(crate) async fn ask<C: Call>(env: &Env, identity: &str, call: &C) -> CellResult<C::Answer>
where
    C::Answer: DeserializeOwned,
{
    let bytes = answered(env, identity, C::PATH, body(call)).await?;
    serde_json::from_slice(&bytes).map_err(|e| CellError::host(format!("{identity}'s list's answer to {}: {e}", C::PATH)))
}

/// `ask`, its answer passed on as the list made it, unread: its status,
/// headers and body (the router's, for a person's own requests). Not an
/// `async fn`: one future type (`sent`'s) serves every call.
pub(crate) fn pass<'a, C: Call>(env: &'a Env, identity: &'a str, call: &C) -> impl std::future::Future<Output = CellResult<Response>> + 'a {
    sent(env, identity, C::PATH, body(call))
}

fn body<C: Call>(call: &C) -> CellResult<String> {
    // a call of another object's (a fragment's `/call/…`, a computer's
    // `/computer/…`) cannot compile against a list
    const { assert!(!crate::routed::routed_under(C::PATH, "/call/") && !crate::routed::routed_under(C::PATH, "/computer/"), "a list's calls are its own routes") };
    serde_json::to_string(call).map_err(|e| CellError::host(format!("{}'s body: {e}", C::PATH)))
}

/// `ask`'s round trip, one copy for every call: its 200's bytes, or its refusal.
async fn answered(env: &Env, identity: &str, path: &str, body: CellResult<String>) -> CellResult<Vec<u8>> {
    let mut resp = sent(env, identity, path, body).await?;
    let status = resp.status_code();
    let bytes = resp.bytes().await?;
    if status == 200 {
        return Ok(bytes);
    }
    Err(crate::routed::refusal(&bytes, || format!("{identity}'s list answered {status} to {path}")))
}

/// Every call to a list: its body posted to its route, asked once (a
/// caller retries on its own: an outbox, a page, an operator's wipe).
async fn sent(env: &Env, identity: &str, path: &str, body: CellResult<String>) -> CellResult<Response> {
    let mut init = RequestInit::new();
    init.with_method(Method::Post).with_body(Some(body?.into()));
    let req = Request::new_with_init(&format!("https://principal.internal{path}"), &init)?;
    crate::routed::send(env, "PRINCIPAL", identity, req).await
}

/// A socket that watches `identity`'s list (`GET /api/fragments/watch`):
/// a fresh request, the client's handshake and nothing else of theirs, and
/// its answer, the socket.
pub(crate) async fn watch(env: &Env, identity: &str, handshake: &Request) -> CellResult<Response> {
    let headers = Headers::new();
    headers.set("upgrade", "websocket")?;
    headers.set("connection", "Upgrade")?;
    for k in crate::WEBSOCKET_HEADERS {
        if let Some(v) = handshake.headers().get(k)? {
            headers.set(k, &v)?;
        }
    }
    let mut init = RequestInit::new();
    init.with_method(Method::Get).with_headers(headers);
    let req = Request::new_with_init(&format!("https://principal.internal{WATCH}"), &init)?;
    crate::routed::send(env, "PRINCIPAL", identity, req).await
}

/// `LISTED`'s one bound number: the most unread a row counts.
fn listed_binds() -> Vec<SqlStorageValue> {
    vec![SqlStorageValue::Integer(i64::from(limits::LISTED_UNREAD_MAX))]
}

/// A row as a list shows it.
fn listed(r: Listed) -> CellResult<ListedFragment> {
    let sharing = match r.sharing.as_deref().map(crate::json_text::<Sharing>) {
        Some(Ok(s)) => Some(s),
        Some(Err(e)) => return Err(CellError::host(format!("{}'s stored sharing: {e}", r.name))),
        None => None,
    };
    let face = r.face.as_deref().and_then(|f| crate::json_text::<Face>(f).ok());
    let (kind, title, picture, agent_role, agents, chat_release) = face.map_or((FragmentKind::App, None, None, None, Vec::new(), false), |f| (f.kind, f.title, f.picture, f.role, f.agents, f.chat_release));
    let preview = r.said.as_deref().map(search::preview).filter(|p| !p.is_empty()).map(str::to_string);
    let preview_at = preview.as_ref().and(r.said_at);
    let unread = u32::try_from(r.unread).ok().filter(|n| *n <= limits::LISTED_UNREAD_MAX);
    let unread = unread.ok_or_else(|| CellError::host(format!("{}'s unread count {} is outside its bound", r.name, r.unread)))?;
    let listed: Vec<ListedRecord> = match r.listed.as_deref().map(crate::json_text) {
        Some(Ok(records)) => records,
        Some(Err(e)) => return Err(CellError::host(format!("{}'s stored listed records: {e}", r.name))),
        None => vec![],
    };
    assert!(listed.len() <= limits::LISTED_POSTERS_MAX, "a row carries what it took, a bounded number");
    // the label, read off the one test as the row is read (FIN-615 PR 18)
    let only_you = r.role == Role::Owner && sharing.as_ref().is_some_and(Sharing::only_you);
    Ok(ListedFragment { name: r.name, role: r.role, kind, title, picture, agent_role, agents, preview, preview_at, unread, sharing, archived: r.archived != 0, dock: r.dock != 0, pinned: r.pinned != 0, microphone: r.microphone != 0, chat_release, only_you, owned: false, listed })
}
