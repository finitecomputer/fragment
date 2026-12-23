//! The `Fragment` supervisor: one Durable Object per fragment. It owns the
//! fragment's identity, members, visibility, secrets, file-plane pins, and
//! code record, and it answers every call into the app. The router has
//! already verified the caller; it hands over a `Routed` (routed.rs: the
//! fragment's name, the URL the request arrived on, how its site was
//! addressed, and who is asking) in headers only it sets, decoded once
//! here into a `Caller`. On the control API the router resolved who is
//! asking; on the site it did not, and the fragment resolves them only
//! where its answer depends on it (`identified`, `reader`). Calls from
//! inside the platform (calls.rs, and a computer's routes below) are
//! answered before that decode: they carry no caller.
//!
//! Routes (inner paths; the router maps the public ones onto them):
//!
//!   POST   /create                        create (the signer owns it)
//!   DELETE /delete                        delete (owner)
//!   GET    /api/status                    viewer
//!   GET    /api/manifest                  viewer: fragment.json at main
//!   GET    /api/members                   viewer
//!   PUT    /api/members/<id|npub>         owner (a key names the identity holding it)
//!   DELETE /api/members/<id|npub>         owner, or the member themselves
//!   POST   /api/invites  GET /api/invites  DELETE /api/invites/<email>   owner (decision 48)
//!   PUT    /api/visibility                owner
//!   POST   /api/rotate                    owner
//!   PUT    /api/secrets/<KEY>  GET /api/secrets  DELETE /api/secrets/<KEY>   editor
//!   GET    /api/storage-token             editor; ?access=read: a member, viewer and up
//!   POST   /api/refresh                   editor
//!   GET    /api/files  /api/file?path=   viewer
//!   PUT    /api/blobs/<sha256>            editor (the body, streamed and hashed)
//!   GET|HEAD /api/blobs/<sha256>          viewer
//!   GET    /api/events?since=|tail=       viewer
//!   GET    /api/channels  /api/channels/<channel>?after=   viewer; the channel's reader
//!   POST   /api/channels/<channel>        the channel's post role ({id, body}: the platform appends)
//!   PUT    /api/channels/<channel>/draft  the channel's post role ({turn, text}: shown live, never stored)
//!   POST   /api/ops/<operation>           the operation's role (a job answers its run)
//!   GET    /api/runs?status=&op=  /api/runs/<id>   viewer
//!   POST   /api/replay  POST /api/pause   editor
//!   GET    /api/triggers                  viewer
//!   GET /api/schedules   viewer; POST /api/schedules  PUT|DELETE /api/schedules/<id>   editor (schedules.rs)
//!   POST   /api/inbox                     the inbox token (no signature)
//!   *      /serve/<path>                  the site, `__files`, `__file`, `__op`, `__watch`
//!   PUT    /api/cap                       owner: the fragment's monthly cap on the owner's ledger (meter.rs)
//!   GET    /api/card                      viewer: the preview card's JPEG (card.rs)
//!   POST   /api/card  PUT /api/card       editor: a shot again; an upload as the card (card.rs)
//!   POST   <calls.rs's paths>             the platform's typed calls (`calls::HEADER`), a run's
//!                                         Workflow's and the app facet's capabilities' among them;
//!                                         never routed from outside

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::sync::Arc;

use fragment_core::permit::{self, Action, Standing, Verdict};
use fragment_core::npub;
use fragment_core::owner::Owner;
use fragment_core::seed;
use fragment_proto::{
    limits, search, valid_fragment_name, CodeStatus, Counts, CreateFragment, Created, ErrorCode, FragmentStatus, IdentityKind, Pins, Role, Urls,
    Visibility,
};
use fragment_templates::blessed;
use serde::de::DeserializeOwned;
use serde_json::value::RawValue;
use serde_json::{json, Value};
use worker::wasm_bindgen::{JsCast, JsValue};
use worker::*;

use crate::config::Config;
use crate::cs::Cs;
use crate::error::{CellError, CellResult};
use crate::js;
use crate::routed::{decode, reply, Credential, Routed, Signed};

pub(crate) mod calls;

use calls::{
    AgentMade, Call, DoorActor, DoorCheck, FaceOf, FilesList, FilesRead, FilesStat, FragmentLever, InviteAnswer, JobAdvance, JobEffect, JobFinish, KeysLever,
    Picture, ReachOf, Report, Routine, SearchStatus, VisibilityOf, WipeMembership, WipeOwned, Whose,
};

/// The alarm fires no sooner than this after it is armed …
pub(crate) const ALARM_SOON_MS: i64 = 50;
/// … or than this after it failed.
const ALARM_RETRY_MS: i64 = 30_000;
/// The longest a due card's shot waits for queued runs to start first
/// (`fragment_core::alarm::card_waits`).
const CARD_WAIT_MAX_MS: i64 = 10_000;

// exported by the cell's build alone (lib.rs, "Two Workers, one crate")
#[cfg_attr(feature = "cell", durable_object)]
pub struct FragmentCell {
    pub(crate) state: State,
    pub(crate) raw: JsValue,
    pub(crate) env: Env,
    /// The isolate's settings (config.rs: built once per isolate).
    pub(crate) cfg: &'static Config,
    /// Serializes pin refreshes: two refreshes racing could leave the older head pinned.
    pub(crate) plane: futures_util::lock::Mutex<()>,
    /// Serializes `seed`: a create's, a writer's and the alarm's would each
    /// take the same step, and the second commit, changing nothing, is
    /// refused (publish.rs). Its stage is in its rows, not here
    /// (`fragment_core::seed`).
    pub(crate) seeding: futures_util::lock::Mutex<()>,
    /// Serializes an agent's renames: each reads its job, commits it and
    /// sets its face (members.rs `face_put`).
    pub(crate) renaming: futures_util::lock::Mutex<()>,
    pub(crate) rate: RefCell<fragment_core::ratelimit::Rate>,
    /// Whether this activation has swept its pending mutations.
    pub(crate) swept: Cell<bool>,
    /// Whether this activation has had its woke trigger's chance (jobs.rs
    /// `woke_chance`): started, or found none declared.
    pub(crate) woke: Cell<bool>,
    /// The ledger ids a call or a sweep is settling now (channels.rs).
    pub(crate) settling: RefCell<BTreeMap<String, Arc<futures_util::lock::Mutex<()>>>>,
    /// The search sources a write or a forget is sending now
    /// (searchable.rs): one at a time a source.
    pub(crate) search_sending: RefCell<BTreeMap<String, Arc<futures_util::lock::Mutex<()>>>>,
    /// How the app facet starts (ops.rs `app_loader`).
    pub(crate) app: js::AppLoader,
    /// Test fleets only: the facet start the `facet-calls` lever counts
    /// capability calls for, and how many it has made.
    pub(crate) facet_calls: Cell<(u32, u64)>,
    /// What this activation knows of its live sockets (live.rs).
    pub(crate) live: RefCell<crate::live::LiveMemory>,
    /// The minute it last set the alarm to close a request count for.
    pub(crate) meter_armed: Cell<i64>,
    /// The open minute's request count (meter.rs `count_request`), as the
    /// storage's key-value API holds it: not read yet (`None`), none, or
    /// one.
    pub(crate) meter_open: RefCell<Option<Option<crate::meter::OpenCount>>>,
    /// A record woke an idle search cursor, and the alarm is not armed for
    /// it yet (search.rs `log_search`; `after_answer` arms it).
    pub(crate) search_woke: Cell<bool>,
    /// A list's row was queued (members.rs `index_change`), or a record
    /// moved what its members' lists show (listed.rs `listed_send`):
    /// `after_answer` sends the rows queued, and arms the alarm for a send
    /// that waits.
    pub(crate) listed_moved: Cell<bool>,
    /// What a write leaves for after its answer is asked for, and has not
    /// begun (`later`).
    pub(crate) later_asked: Cell<bool>,
    /// A test fleet's `hold-install` lever (ops.rs): whether a pending
    /// install waits (plane.rs `install_pending`), and whether one is
    /// waiting now. In memory: a life's end, which remakes its storage,
    /// leaves it as the test set it.
    pub(crate) test_hold_install: Cell<(bool, bool)>,
    /// A test fleet's `hold-launch` lever (ops.rs): whether a launch's
    /// batch, made, waits before it is written (jobs.rs `launch_queued`),
    /// and whether one is waiting now. In memory, as `test_hold_install`.
    pub(crate) test_hold_launch: Cell<(bool, bool)>,
    /// A test fleet's `hold-card` lever (ops.rs): whether the alarm's pass
    /// waits where it chooses its card's shot (`on_alarm`), and whether one
    /// is waiting now. In memory, as `test_hold_install`.
    pub(crate) test_hold_card: Cell<(bool, bool)>,
    /// A test can leave outgoing list changes waiting in the outbox.
    pub(crate) test_hold_index: Cell<bool>,
    /// A launch is under way (`launch_queued`): one at a time, without an
    /// await before its `createBatch`; another finding one leaves its runs
    /// queued for the alarm's next pass.
    pub(crate) launching: Cell<bool>,
    /// The code version and UTC day it last noted a dynamic worker for.
    pub(crate) dw_noted: RefCell<Option<(String, i64)>>,
    /// Its schema as it started (schema.rs): ready, or refused.
    pub(crate) schema: crate::schema::Schema,
}

#[cfg(feature = "cell")]
impl DurableObject for FragmentCell {
    fn new(state: State, env: Env) -> Self {
        let raw: JsValue = state._inner().into();
        let state = State::from(raw.clone().unchecked_into::<worker_sys::DurableObjectState>());
        let sql = state.storage().sql();
        let schema = crate::schema::Schema::start(&raw, sql.clone(), &fragment_core::migrate::FRAGMENT, &state.id().to_string());
        let cfg = Config::from_env(&env);
        let rate = fragment_core::ratelimit::Rate::new(limits::PUBLIC_CALLS_PER_MIN, limits::PUBLIC_CALLS_PER_MIN_FRAGMENT);
        let app = crate::ops::app_loader(&raw, env.as_ref(), sql.clone());
        FragmentCell {
            state,
            raw,
            env,
            cfg,
            plane: futures_util::lock::Mutex::new(()),
            seeding: futures_util::lock::Mutex::new(()),
            renaming: futures_util::lock::Mutex::new(()),
            rate: RefCell::new(rate),
            swept: Cell::new(false),
            woke: Cell::new(false),
            facet_calls: Cell::new((0, 0)),
            settling: RefCell::default(),
            search_sending: RefCell::default(),
            app,
            live: RefCell::default(),
            meter_armed: Cell::new(-1),
            meter_open: RefCell::new(None),
            search_woke: Cell::new(false),
            listed_moved: Cell::new(false),
            later_asked: Cell::new(false),
            test_hold_install: Cell::new((false, false)),
            test_hold_launch: Cell::new((false, false)),
            test_hold_card: Cell::new((false, false)),
            test_hold_index: Cell::new(false),
            launching: Cell::new(false),
            dw_noted: RefCell::new(None),
            schema,
        }
    }

    async fn fetch(&self, req: Request) -> Result<Response> {
        if let Some(refused) = crate::routed::refused(&req, &self.cfg.deploy_id)? {
            return Ok(refused);
        }
        if let Some(probed) = crate::routed::probed(&req, &self.schema)? {
            return Ok(probed);
        }
        match self.route(req).await {
            Ok(resp) => Ok(resp),
            Err(e) => e.response(),
        }
    }

    async fn alarm(&self) -> Result<Response> {
        // Queued runs' Workflows start first, before anything here calls out
        // (`launch_queued`; xtask/src/guards.rs holds this order). The alarm
        // begins with a fresh subrequest budget, and a Workflow keeps the
        // budget of the call that made it.
        self.launch_queued().await;
        if self.schema.refused() {
            // a delete's cleanup goes on, refused or not: it ends in its
            // storage's release, which makes the fragment current (ended.rs)
            self.drain_ended().await;
            let due = self.ended_due_at().ok().flatten();
            self.schema.refused_alarm(&self.state, due).await?;
            return Response::ok("");
        }
        if let Err(e) = self.on_alarm().await {
            self.event("alarm.failed", &e.message, json!({ "code": e.code }));
            // Whatever is due, a failing alarm tries again no sooner than
            // this, so a lasting failure never spins.
            let _ = self.arm(None, ALARM_RETRY_MS).await;
        }
        Response::ok("")
    }

    async fn websocket_message(&self, ws: WebSocket, message: WebSocketIncomingMessage) -> Result<()> {
        let WebSocketIncomingMessage::String(s) = message else { return Ok(()) };
        if self.state.get_tags(&ws).iter().any(|t| t == "live") {
            self.live_message(&ws, &s).await;
        } else if crate::json_text::<Value>(&s).is_ok_and(|v| v["type"] == "ping") {
            ws.send_with_str(r#"{"type":"pong"}"#)?;
        }
        Ok(())
    }

    async fn websocket_close(&self, ws: WebSocket, code: usize, reason: String, _clean: bool) -> Result<()> {
        if self.state.get_tags(&ws).iter().any(|t| t == "live") {
            self.live_closed(&ws);
        }
        let code = if code == 1005 || code == 1006 { 1000 } else { code as u16 };
        let _ = ws.close(Some(code), Some(reason));
        Ok(())
    }

    async fn websocket_error(&self, _ws: WebSocket, _error: Error) -> Result<()> {
        Ok(())
    }
}

/// An `events` record's body as `event` writes it.
#[derive(serde::Deserialize)]
struct EventBody<'a> {
    #[serde(borrow)]
    summary: &'a RawValue,
    #[serde(borrow)]
    data: &'a RawValue,
}

#[derive(serde::Serialize)]
struct EventView<'a> {
    id: i64,
    at: i64,
    kind: &'a str,
    summary: &'a RawValue,
    data: &'a RawValue,
}

#[derive(serde::Serialize)]
struct Events<'a> {
    events: Vec<EventView<'a>>,
}

/// Who is calling, as the router established it (`Routed`, less the name).
#[derive(Clone)]
pub struct Caller {
    /// Who signed, or whose session this is (`None`: anonymous, or not
    /// resolved yet): an identity always with its kind, and the key when
    /// one signed.
    pub signed: Option<Signed>,
    /// A site request's signer or session, not resolved yet (`signed` is
    /// `None` meanwhile). Until `identified` resolves it the caller reads
    /// as anonymous, which never sees more than who they are would.
    pub unresolved: Option<Credential>,
    /// The URL the request arrived on: canonical URLs, cookies, and the
    /// query string derive from it.
    pub url: url::Url,
    /// A site request (`/serve/…`): its page's, not the API's.
    pub site: bool,
}

impl Caller {
    /// Someone the platform resolved itself, with no request of theirs at
    /// hand (a live socket's identity asked again): signed, as themselves.
    pub(crate) fn of(signed: Signed) -> Caller {
        Caller { signed: Some(signed), unresolved: None, url: url::Url::parse("https://fragment.internal/").expect("a URL"), site: false }
    }

    /// The caller's identity (an npub), when someone signed or has a session.
    pub fn principal(&self) -> Option<&str> {
        self.signed.as_ref().map(|s| s.id.as_str())
    }

    /// The key it signed with (64 hex).
    pub fn key(&self) -> Option<&str> {
        self.signed.as_ref().and_then(|s| s.key.as_deref())
    }

    pub fn kind(&self) -> Option<IdentityKind> {
        self.signed.as_ref().map(|s| s.kind)
    }

    /// An agent's owner.
    pub fn owner(&self) -> Option<&str> {
        self.signed.as_ref().and_then(|s| s.owner.as_deref())
    }
}

/// The fragment's `meta` rows, one variant per key: every read and write
/// names its row here, so each key is spelled once (`key`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MetaKey {
    /// `<label>--<suffix>`, written when a create claims it.
    Name,
    /// When a create in progress claimed the name (the claim expires).
    ClaimedAt,
    /// When the fragment was created, its incarnation: a fragment exists
    /// once it has this row, written last.
    CreatedAt,
    /// Who owns it, by name (`fragment_core::owner::Owner`): a person's
    /// identity, who made it, or `org:<id>` once it moved into their org
    /// (FIN-222). The one record of it, and of the ledger it bills.
    Owner,
    /// The fragment's own key.
    Npub,
    /// Its secret key, sealed for this cell.
    FragmentSecret,
    Visibility,
    /// The share link's token.
    ViewToken,
    InboxToken,
    /// Its code.storage repo.
    Repo,
    /// Set beside `Repo` when the repo is named by this life's own key,
    /// read by nothing in this release: a release before FIN-1176's, rolled
    /// back to, deletes only a repo so marked. Goes by 2026-12-31, once
    /// production runs this release (docs/technical-debt-ledger.md, "A
    /// fragment still marks a repo named by its life's key").
    RepoOfLife,
    /// Its app facet's name, `app@<incarnation>`: each life of a name has
    /// its own app database (`app_facet`).
    AppFacet,
    /// The latest members index change (members.rs).
    IndexVersion,
    /// When the next pass runs (a day after the last, or within the poll
    /// interval while the fragment is busy: plane.rs `busy`).
    PollAt,
    /// A queued run's Workflow could not be started: queued runs wait
    /// until then to be tried again (`runs_due_at`).
    LaunchRetryAt,
    /// When the pins last may have fallen behind the repo: a storage token
    /// was minted for it, or a move failed to follow (plane.rs `may_lag`).
    OutsideAt,
    /// A template still to commit (publish.rs).
    TemplatePending,
    /// The title a copied template's fragment starts with
    /// (`TemplatePending`'s), stamped into its `fragment.json`.
    TemplateTitle,
    /// The commits the cell pins (plane.rs).
    PinMain,
    PinLive,
    /// When a request first asked code.storage for the pins (plane.rs
    /// `ensure_pins`); after it, moves arrive by refresh or poll.
    PinsCheckedAt,
    /// The commit main's manifest was read from.
    MainReadAt,
    /// The commit live's code was installed from.
    LiveReadAt,
    /// `fragment.json` at main, as JSON text.
    ManifestMain,
    /// The live manifest's `meta`, as JSON text: a page's Open Graph tags.
    MetaLive,
    /// The live manifest's `files` (`FilesDecl`), as JSON text: its page as
    /// the files view, and that view's layer (FIN-372).
    FilesLive,
    /// The live manifest's `immutable`, with the commit it was read from
    /// (`site::Declared`, JSON): the site's paths kept for good, beside
    /// that commit's tree alone (site.rs `declared_immutable`, FIN-391).
    ImmutableLive,
    /// Per woke trigger's operation, the main commit its last triggered run
    /// started at (JSON, op → commit or null): what a wake compares main's
    /// head against before it starts anything (jobs.rs `woke_due`).
    WokeCovered,
    /// The blessed template live runs and its release (`<name>@<release>`,
    /// blessed.rs in crates/templates), when it names one.
    Blessed,
    /// What its members' lists show of it (`{kind, title?, role?,
    /// picture?}`): its title and an agent's role are kept here alone, set
    /// at its making and through its face route (members.rs `face_put`).
    Face,
    /// An agent fragment's picture as main's last move read it (`<sha256>
    /// <type> <commit>`, plane.rs `read_picture`): what `calls::Picture`
    /// answers.
    Picture,
    /// An agent's rename whose job commit's answer was lost, and the
    /// renames before it the job may hold: a JSON array of `[name, sha256
    /// of the job it wrote]`. The next takes a name for an old one only
    /// while its job is the one that rename wrote (members.rs `job_says`).
    Renaming,
    /// The marks `GET manifest` gave its editors with the title each read
    /// showed (a JSON array of `[mark, title]`, at most `TITLE_READS_MAX`,
    /// newest last): a write of `fragment.json` naming one is an older CLI
    /// renaming it (plane.rs `title_from_read`; the debt ledger).
    TitleRead,
    /// The channels that list records, their kinds, fields and read
    /// roles, as the rows last carried them (listed.rs `listed_fence`).
    Listed,
    /// When a listed record last sent its readers' rows (ms), and the send
    /// waiting for its gap's end (`<at> <role>`; listed.rs `listed_send`).
    ListedSentAt,
    ListedDue,
    /// The channels its people's search holds, as the rows last named
    /// them (search.rs `search_fence`): a JSON array of names.
    Searched,
    /// Whether this life may have written its search index (searchable.rs):
    /// set before its first upsert is sent. Unset, a search answers
    /// `indexed: false` waking no index; set, a push's deletes are
    /// forgotten, and the life's end ends its index.
    Search,
    /// Why live's code was not installed.
    CodeError,
    /// When the blob collection runs next.
    BlobsGcAt,
    /// The fragment's VAPID key, sealed (push.rs).
    Vapid,
    /// The prefix of each postable channel's running total of body bytes
    /// (channels.rs `posted_key`: `posted_bytes:<channel>`).
    PostedBytes,
    /// Test fleets only: a shorter ledger window (`/test/fragment ledger`).
    TestLedgerMs,
    /// Test fleets only: how many more queue sends fail (`fail-deliveries`).
    TestFailDeliveries,
    /// Test fleets only: how many more outbox writes fail (`fail-outbox`).
    TestFailOutbox,
    /// Test fleets only: how many more trigger steps fail (`fail-triggers`).
    TestFailTriggers,
    /// Test fleets only: how many more step answers are lost on their way
    /// back to the Workflow, after the step was performed (`drop-effects`).
    TestDropEffects,
    /// Test fleets only: while set, an advance after a run's first step
    /// waits (`hold-advances`), naming its run in `TestAdvanceHeld`.
    TestHoldAdvances,
    /// Test fleets only: while set, the alarm sends no list row
    /// (`hold-rows`): what a list shows was sent by a request.
    TestHoldRows,
    /// Test fleets only: the capability calls each start of the app facet
    /// may make (`facet-calls`), as Cloudflare spends a facet's subrequests.
    TestFacetCalls,
    /// Test fleets only: fewer records a postable channel keeps
    /// (`posted-kept`), so a lane reaches the trim without 100,000 posts.
    TestPostedKept,
    /// Test fleets only: fewer bytes a postable channel keeps (`posted-bytes`).
    TestPostedBytes,
    TestAdvanceHeld,
    /// Test fleets: while set, a wake with something due waits before it
    /// reads the ledger (jobs.rs `held_woke`), at most `TEST_HOLD_MAX_MS`.
    TestHoldWoke,
    /// Test fleets: set while a wake waits there, until it has decided
    /// (`woke-held`).
    TestWokeHeld,
    /// Test fleets: while set, a live socket's upgrade waits after who it
    /// is was asked (live.rs `held_live`), at most `TEST_HOLD_MAX_MS`.
    TestHoldLive,
    /// Test fleets: set while an upgrade waits there (`live-held`).
    TestLiveHeld,
    /// Test fleets: while set, this agent fragment refuses its places'
    /// word on its turns (runs_on.rs `turns_in`), as one that does not
    /// answer (`refuse-turns`).
    TestRefuseTurns,
    /// Test fleets: a shorter time an ask holds its agent unclaimed here
    /// (asks.rs `ask_unclaimed_ms`, the `unclaimed` lever).
    TestUnclaimedMs,
    /// Where this agent fragment's agent runs (`fragment_core::host`):
    /// one of its owner's computers, or the platform (runs_on.rs).
    Host,
    /// The bytes the platform keeps for its agent while that is its host
    /// (its runtime object's storage), as its last answer said: counted
    /// with this fragment's own (meter.rs `sample_storage`).
    HostBytes,
    /// The agent identity its own key holds, once it ran on a host.
    AgentIdentity,
    /// What this agent may use of its owner's (`fragment_core::grants`):
    /// set by its owner in person, through their computer (runs_on.rs), or
    /// taken once from that computer's row from before the move. None:
    /// every provider they have, each connection's default account.
    Grants,
    /// Its door's public key (`<door> <64 hex>`), registered by a link its
    /// owner started, gone once they unlink (fragment_core::door).
    Door,
    /// The link ticket made last, until redeemed or past its time
    /// (`<door> <nonce> <exp>`).
    DoorTicket,
    /// A connector fragment's binding as one of its owner's agent's doors
    /// (`<door> <agent fragment>`), set and cleared by its owner in person
    /// (doors.rs; fragment_core::door::Hosted).
    DoorActor,
    /// The installed code's `inbox` (`InboxDecl::stored`: `<header>
    /// <SECRET>`, else its JSON): its inbox takes a delivery only by that
    /// secret, its inbox token admits nothing, and it may answer
    /// (fragment_core::manifest::InboxDecl).
    InboxSecret,
    /// The blessed connector template it was made from (`blessed::
    /// CONNECTORS`), while it runs no other code: no one but its owner edits
    /// it, and only then may it be a door (doors.rs).
    DoorTemplate,
    /// A connector that ran other code since (plane.rs), for good: what its
    /// owner's Vault lent it as one is not the new code's to send (jobs.rs
    /// `lent`), as its own secrets went then.
    Unmade,
    /// Its owner's row was told its reach (`Sharing.reach`, reach.rs).
    ReachTold,
    /// Test fleets only: how many more paid AI steps fail just after their
    /// call was paid and kept (`fail-after-paid`), so the step is retried.
    TestFailAfterPaid,
    /// Test fleets only: how many more video steps lose their model's
    /// answer before it is kept (`lose-video-answers`), as a restart or a
    /// broken try would, so the step is tried again without it.
    TestLoseVideoAnswers,
    /// Test fleets only: how many more meter acknowledgements are lost
    /// (`fail-meter-acks`), so the queue delivers their batch again.
    TestFailMeterAcks,
    /// The last minute whose request count was closed into a row (meter.rs).
    MeterClosed,
    /// The last minute whose open request count was folded into its row
    /// (meter.rs `fold_open`): a count at or below it is never folded again.
    MeterFolded,
    /// The dynamic workers noted today, `<day>:<id>,<id>…` (meter.rs
    /// `note_dynamic_worker`): one a version and day across restarts, so a
    /// move between never bills its next owner for it again.
    DynamicWorkerNoted,
    /// When storage was last sampled (meter.rs).
    StorageSampledAt,
    /// The preview card and its schedule (card.rs: `fragment_core::card::Cards`, as JSON).
    Cards,
    /// Test fleets only: how many more card shots open a page nothing
    /// serves, so they fail (`fail-cards`).
    TestFailCards,
    /// Test fleets only: how many more card shots find the fragment gone
    /// members only between their look at it and their page's load, as an
    /// owner restricting it then makes it (`members-while-shot`).
    TestMembersWhileShot,
    /// Test fleets only: how many more fetches that send one of its blobs
    /// find its door unlinked between their read of the blob and their
    /// request, as its owner unlinking it then makes it (`unlink-while-read`).
    TestUnlinkWhileRead,
    /// Test fleets only: how many more calls into its search index fail
    /// before they are sent (`fail-search-index`): the index out of reach.
    TestFailSearchIndex,
    /// Test fleets only: how many more `calls::VisibilityOf` reads fail
    /// (`fail-signin-visibility`).
    TestFailSigninVisibility,
    /// Test fleets only: the connector policy its doors ask in place of the
    /// deployment's (`connectors`), so a run turns one off and on again.
    TestConnectors,
    /// Its icon's SHA-256: one of its blobs, a PNG (icon.rs).
    Icon,
    /// When its last icon makings started (ms, a JSON array, oldest
    /// first): the hour's are counted (`fragment_core::icon::admit`).
    IconMakings,
    /// Set once someone whose ask was not its owner's wrote its code, or
    /// was given a token that writes it (`stamp_others`): its code is then
    /// no longer its owner's alone, so it reads none of their other apps
    /// (`job.read`, FIN-615 PR 16b), even once no one else is in it.
    OthersWrote,
}

impl MetaKey {
    pub(crate) const fn key(self) -> &'static str {
        match self {
            MetaKey::Name => "name",
            MetaKey::ClaimedAt => "claimed_at",
            MetaKey::CreatedAt => "created_at",
            MetaKey::AppFacet => "app_facet",
            MetaKey::Owner => "owner",
            MetaKey::Npub => "npub",
            MetaKey::FragmentSecret => "fragment_secret",
            MetaKey::Visibility => "visibility",
            MetaKey::ViewToken => "view_token",
            MetaKey::InboxToken => "inbox_token",
            MetaKey::Repo => "repo",
            MetaKey::RepoOfLife => "repo_of_life",
            MetaKey::IndexVersion => "index_version",
            MetaKey::PollAt => "poll_at",
            MetaKey::LaunchRetryAt => "launch_retry_at",
            MetaKey::OutsideAt => "outside_at",
            MetaKey::TemplatePending => "template_pending",
            MetaKey::TemplateTitle => "template_title",
            MetaKey::PinMain => "pin_main",
            MetaKey::PinLive => "pin_live",
            MetaKey::PinsCheckedAt => "pins_checked_at",
            MetaKey::MainReadAt => "main_read_at",
            MetaKey::LiveReadAt => "live_read_at",
            MetaKey::ManifestMain => "manifest_main",
            MetaKey::MetaLive => "meta_live",
            MetaKey::FilesLive => "files_live",
            MetaKey::ImmutableLive => "immutable_live",
            MetaKey::WokeCovered => "woke_covered",
            MetaKey::Blessed => "blessed",
            MetaKey::Face => "face",
            MetaKey::Picture => "picture",
            MetaKey::Renaming => "renaming",
            MetaKey::TitleRead => "title_read",
            MetaKey::Listed => "listed",
            MetaKey::ListedSentAt => "listed_sent_at",
            MetaKey::ListedDue => "listed_due",
            MetaKey::Searched => "searched",
            MetaKey::Search => "search",
            MetaKey::CodeError => "code_error",
            MetaKey::BlobsGcAt => "blobs_gc_at",
            MetaKey::Vapid => "vapid",
            MetaKey::PostedBytes => "posted_bytes",
            MetaKey::TestLedgerMs => "test_ledger_ms",
            MetaKey::TestFailDeliveries => "test_fail_deliveries",
            MetaKey::TestFailOutbox => "test_fail_outbox",
            MetaKey::TestFailTriggers => "test_fail_triggers",
            MetaKey::TestDropEffects => "test_drop_effects",
            MetaKey::TestHoldAdvances => "test_hold_advances",
            MetaKey::TestHoldRows => "test_hold_rows",
            MetaKey::TestFacetCalls => "test_facet_calls",
            MetaKey::TestPostedKept => "test_posted_kept",
            MetaKey::TestPostedBytes => "test_posted_bytes",
            MetaKey::TestAdvanceHeld => "test_advance_held",
            MetaKey::TestHoldWoke => "test_hold_woke",
            MetaKey::TestWokeHeld => "test_woke_held",
            MetaKey::TestHoldLive => "test_hold_live",
            MetaKey::TestLiveHeld => "test_live_held",
            MetaKey::TestRefuseTurns => "test_refuse_turns",
            MetaKey::TestUnclaimedMs => "test_unclaimed_ms",
            MetaKey::Host => "host",
            MetaKey::HostBytes => "host_bytes",
            MetaKey::AgentIdentity => "agent_identity",
            MetaKey::Grants => "grants",
            MetaKey::Door => "door",
            MetaKey::DoorTicket => "door_ticket",
            MetaKey::DoorActor => "door_actor",
            MetaKey::InboxSecret => "inbox_secret",
            MetaKey::DoorTemplate => "door_template",
            MetaKey::Unmade => "unmade",
            MetaKey::ReachTold => "reach_told",
            MetaKey::TestFailAfterPaid => "test_fail_after_paid",
            MetaKey::TestLoseVideoAnswers => "test_lose_video_answers",
            MetaKey::TestFailMeterAcks => "test_fail_meter_acks",

            MetaKey::MeterClosed => "meter_closed",
            MetaKey::MeterFolded => "meter_folded",
            MetaKey::DynamicWorkerNoted => "dynamic_worker_noted",
            MetaKey::StorageSampledAt => "storage_sampled_at",
            MetaKey::Cards => "cards",
            MetaKey::TestFailCards => "test_fail_cards",
            MetaKey::TestMembersWhileShot => "test_members_while_shot",
            MetaKey::TestUnlinkWhileRead => "test_unlink_while_read",
            MetaKey::TestFailSearchIndex => "test_fail_search_index",
            MetaKey::TestFailSigninVisibility => "test_fail_signin_visibility",
            MetaKey::TestConnectors => "test_connectors",
            MetaKey::Icon => "icon",
            MetaKey::IconMakings => "icon_makings",
            MetaKey::OthersWrote => "others_wrote",
        }
    }

    /// The pin of `which`, one of `plane::REFS`.
    pub(crate) fn pin(which: &str) -> MetaKey {
        match which {
            "main" => MetaKey::PinMain,
            "live" => MetaKey::PinLive,
            other => panic!("{other} is not a pinned ref"),
        }
    }

    /// The commit what follows `which` was read from (plane.rs `follow`).
    pub(crate) fn read_at(which: &str) -> MetaKey {
        match which {
            "main" => MetaKey::MainReadAt,
            "live" => MetaKey::LiveReadAt,
            other => panic!("{other} is not a pinned ref"),
        }
    }
}

/// A created fragment's facts as one request reads them (`facts`): the
/// `meta` rows its routes consult, in one statement. It is that request's
/// snapshot and is never kept, so nothing invalidates it: a handler that
/// writes one of these rows and reads it back in the same request
/// (create, rotate, visibility) reads `meta` directly, and `ensure_pins`
/// updates the pins it moves.
pub(crate) struct Facts {
    pub name: String,
    pub visibility: Visibility,
    pub view_token: String,
    /// Its repo at code.storage: `None` until its first writer's seed makes
    /// it, a blessed template's (`seed::Making::SeedsLater`).
    pub repo: Option<String>,
    pub pin_main: Option<String>,
    pub pin_live: Option<String>,
    /// Whether a request has asked code.storage for the pins yet.
    pub pins_checked: bool,
}

impl Facts {
    /// The pin of `which`, one of `plane::REFS`.
    pub(crate) fn pin(&self, which: &str) -> Option<&str> {
        match which {
            "main" => self.pin_main.as_deref(),
            "live" => self.pin_live.as_deref(),
            other => panic!("{other} is not a pinned ref"),
        }
    }

    pub(crate) fn set_pin(&mut self, which: &str, pin: Option<String>) {
        match which {
            "main" => self.pin_main = pin,
            "live" => self.pin_live = pin,
            other => panic!("{other} is not a pinned ref"),
        }
    }
}

pub(crate) fn missing(key: MetaKey) -> CellError {
    CellError::host(format!("a created fragment has no {}", key.key()))
}

fn not_created() -> CellError {
    CellError::new(ErrorCode::NotFound, fragment_proto::NOT_CREATED)
}

/// Whether a standing is the caller's own (a membership, or an agent
/// member's owner), not a share link or a visibility floor.
pub(crate) fn as_themselves(standing: Standing) -> bool {
    standing.member.is_some() || standing.owns_member_agent
}

/// The caller's role for `action`, or the refusal and why
/// (`permit::decide`), over the visibility and standing a request read once.
pub(crate) fn decide(visibility: Visibility, standing: Standing, action: Action) -> CellResult<Role> {
    match permit::decide(&permit::Facts { visibility, standing, action }) {
        Verdict::Allow(role) => Ok(role),
        // what is dangerous asks on a card first (owner_ask.rs `confirm_first`), and
        // its route's own `require` refuses an agent still
        Verdict::Ask(_) => Err(CellError::new(ErrorCode::Forbidden, "its owner confirms this, on a card")),
        Verdict::Refuse(refusal) => Err(CellError::new(if refusal.sign_in { ErrorCode::Unauthenticated } else { ErrorCode::Forbidden }, refusal.message())),
    }
}

pub(crate) async fn body_json<T: DeserializeOwned>(req: &mut Request) -> CellResult<T> {
    crate::json_body(&req.bytes().await?)
}

/// The internal call `path` with `body` on fragment `name` (`computer/…`
/// from a computer's routes and egress).
pub(crate) async fn ask(env: &Env, name: &str, path: &str, body: &Value) -> CellResult<Value> {
    crate::routed::ask_object(env, "FRAGMENT", name, path, body).await
}

/// Asks fragment `name` `call` (calls.rs): its answer, read as the call's
/// type, or its refusal as it named it (`routed::call`).
pub(crate) fn call<'a, C: Call>(env: &'a Env, name: &'a str, call: &C) -> impl std::future::Future<Output = CellResult<C::Answer>> + 'a
where
    C::Answer: DeserializeOwned + 'a,
{
    const { assert!(crate::routed::routed_under(C::PATH, "/call/"), "a fragment's calls are its /call/… routes") };
    crate::routed::call(env, "FRAGMENT", name, call)
}

/// `call`, its answer passed on as the fragment made it, unread: its
/// status, headers and body (`routed::pass`).
pub(crate) fn pass<'a, C: Call>(env: &'a Env, name: &'a str, call: &C) -> impl std::future::Future<Output = CellResult<Response>> + 'a {
    const { assert!(crate::routed::routed_under(C::PATH, "/call/"), "a fragment's calls are its /call/… routes") };
    crate::routed::pass(env, "FRAGMENT", name, call)
}

pub(crate) use crate::json_response::json_response;

pub(crate) fn decode_segment(s: &str) -> String {
    url::form_urlencoded::parse(format!("x={}", s.replace('+', "%2B")).as_bytes()).next().map(|(_, v)| v.into_owned()).unwrap_or_default()
}

impl FragmentCell {
    pub(crate) fn sql(&self) -> SqlStorage {
        self.state.storage().sql()
    }

    pub(crate) fn rows(&self, q: &str, binds: Vec<SqlStorageValue>) -> CellResult<Vec<Value>> {
        Ok(self.sql().exec(q, binds)?.to_array::<Value>()?)
    }

    /// Rows decoded into `T`: a row that does not fit is a host fault.
    pub(crate) fn typed<T: DeserializeOwned>(&self, q: &str, binds: Vec<SqlStorageValue>) -> CellResult<Vec<T>> {
        Ok(self.sql().exec(q, binds)?.to_array::<T>()?)
    }

    pub(crate) fn exec(&self, q: &str, binds: Vec<SqlStorageValue>) -> CellResult<()> {
        self.sql().exec(q, binds)?;
        Ok(())
    }

    pub(crate) fn meta(&self, key: MetaKey) -> CellResult<Option<String>> {
        let [value] = self.metas([key])?;
        Ok(value)
    }

    /// Several `meta` rows in one statement, in the order `keys` names them.
    pub(crate) fn metas<const N: usize>(&self, keys: [MetaKey; N]) -> CellResult<[Option<String>; N]> {
        #[derive(serde::Deserialize)]
        struct Row {
            key: String,
            value: String,
        }
        let marks = vec!["?"; N].join(", ");
        let rows: Vec<Row> = self.typed(&format!("SELECT key, value FROM meta WHERE key IN ({marks})"), keys.iter().map(|k| k.key().into()).collect())?;
        assert!(rows.len() <= N, "meta.key is the primary key");
        let mut out: [Option<String>; N] = std::array::from_fn(|_| None);
        for row in rows {
            let i = keys.iter().position(|k| k.key() == row.key).expect("the IN list answers only the keys it names");
            out[i] = Some(row.value);
        }
        Ok(out)
    }

    pub(crate) fn set_meta(&self, key: MetaKey, value: &str) -> CellResult<()> {
        self.exec("INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value", vec![key.key().into(), value.into()])
    }

    pub(crate) fn del_meta(&self, key: MetaKey) -> CellResult<()> {
        self.exec("DELETE FROM meta WHERE key = ?", vec![key.key().into()])
    }

    /// A meta value every created fragment has.
    pub(crate) fn must(&self, key: MetaKey) -> CellResult<String> {
        self.meta(key)?.ok_or_else(|| missing(key))
    }

    /// The app facet's name: this life's (`MetaKey::AppFacet`).
    pub(crate) fn app_facet(&self) -> CellResult<String> {
        self.must(MetaKey::AppFacet)
    }

    pub(crate) fn count(&self, q: &str) -> CellResult<u64> {
        Ok(self.rows(q, vec![])?.first().and_then(|r| r["n"].as_u64()).unwrap_or(0))
    }

    /// Appends to the audit trail: the `events` channel, written by the platform.
    pub(crate) fn event(&self, kind: &str, summary: &str, data: Value) {
        let summary: String = summary.chars().take(500).collect();
        let _ = self.append("events", "platform", fragment_proto::Author::Platform, kind, &json!({ "summary": summary, "data": data }), None);
    }

    /// The fragment's name, or 404 when it was never created (or was deleted).
    pub(crate) fn name(&self) -> CellResult<String> {
        match self.metas([MetaKey::CreatedAt, MetaKey::Name])? {
            [Some(_), Some(name)] => Ok(name),
            [Some(_), None] => Err(missing(MetaKey::Name)),
            [None, _] => Err(not_created()),
        }
    }

    /// The fragment's facts for one request (`Facts`), or 404 when it was
    /// never created (or was deleted): one statement.
    pub(crate) fn facts(&self) -> CellResult<Facts> {
        let [created_at, name, visibility, view_token, repo, pin_main, pin_live, pins_checked_at] = self.metas([
            MetaKey::CreatedAt,
            MetaKey::Name,
            MetaKey::Visibility,
            MetaKey::ViewToken,
            MetaKey::Repo,
            MetaKey::PinMain,
            MetaKey::PinLive,
            MetaKey::PinsCheckedAt,
        ])?;
        if created_at.is_none() {
            return Err(not_created());
        }
        let visibility = visibility.ok_or_else(|| missing(MetaKey::Visibility))?;
        Ok(Facts {
            name: name.ok_or_else(|| missing(MetaKey::Name))?,
            visibility: self.served_visibility(&visibility)?,
            view_token: view_token.ok_or_else(|| missing(MetaKey::ViewToken))?,
            repo,
            pin_main,
            pin_live,
            pins_checked: pins_checked_at.is_some(),
        })
    }

    pub(crate) fn visibility(&self) -> CellResult<Visibility> {
        self.served_visibility(&self.must(MetaKey::Visibility)?)
    }

    /// The visibility its owner set (`stored`) as this deployment serves it
    /// (`permit::Shareable::served`): the one every decision, page and
    /// answer reads. A private home's is members only, whatever was set.
    fn served_visibility(&self, stored: &str) -> CellResult<Visibility> {
        Ok(self.cfg.shareable.served(Self::set_visibility_of(stored)?))
    }

    /// The visibility its owner set, before the deployment's sharing: what
    /// the owner's list row keeps (members.rs), which the list serves as
    /// its deployment does as it reads the row (principal.rs `listed`), so
    /// the row is right whichever way `FRAGMENT_SHARING` goes. No decision
    /// reads it: they read `facts()` and `visibility()`.
    pub(crate) fn visibility_as_set(&self) -> CellResult<Visibility> {
        Self::set_visibility_of(&self.must(MetaKey::Visibility)?)
    }

    fn set_visibility_of(stored: &str) -> CellResult<Visibility> {
        Visibility::parse(stored).ok_or_else(|| CellError::host(format!("stored visibility {stored:?}")))
    }

    /// Whether `who` is its owner (`permit::owner_is`): a person. An org's
    /// app is no one's by this test.
    pub(crate) fn owned_by(&self, who: &str) -> CellResult<bool> {
        Ok(permit::owner_is(who, &self.must(MetaKey::Owner)?))
    }

    /// Who owns it (FIN-222): its `owner` meta row, a person's identity or
    /// `org:<id>`, which names its ledger and its owner's list.
    pub(crate) fn owner(&self) -> CellResult<Owner> {
        let name = self.must(MetaKey::Owner)?;
        Owner::parse(&name).ok_or_else(|| CellError::host(format!("its owner row names {name:?}")))
    }

    pub(crate) fn member_role(&self, principal: &str) -> CellResult<Option<Role>> {
        let rows = self.rows("SELECT role FROM members WHERE principal = ?", vec![principal.into()])?;
        Ok(rows.first().and_then(|r| r["role"].as_str()).and_then(Role::parse))
    }

    /// What the caller brings, in one statement (`permit::Standing`): the
    /// membership of whom it asks for (an agent's owner, named in `for`;
    /// else the signer), or an agent of theirs that is a member (they read
    /// what it reads); an agent's own membership and its person's; and
    /// whether this is a connector, and the caller its owner in person. The
    /// rules over them are `permit::decide`'s alone. A request reads it
    /// once and decides with it as often as it asks.
    pub(crate) fn standing(&self, caller: &Caller, link: bool) -> CellResult<Standing> {
        let Some(signed) = caller.signed.as_ref() else {
            return Ok(Standing { link, ..Standing::default() });
        };
        let asker = signed.acting_for.as_deref().unwrap_or(&signed.id);
        let person = signed.owner.as_deref();
        if signed.acting_for.is_some() && person.is_none() {
            return Err(CellError::host("an agent acting for someone has no owner"));
        }
        #[derive(serde::Deserialize)]
        struct Row {
            role: Option<String>,
            agent: i64,
            own_role: Option<String>,
            person_role: Option<String>,
            door: Option<String>,
            owner: Option<String>,
        }
        let rows: Vec<Row> = self.typed(
            "SELECT (SELECT role FROM members WHERE principal = ?) AS role, EXISTS (SELECT 1 FROM members WHERE owner = ?) AS agent, \
             (SELECT role FROM members WHERE principal = ?) AS own_role, (SELECT role FROM members WHERE principal = ?) AS person_role, \
             (SELECT value FROM meta WHERE key = ?) AS door, (SELECT value FROM meta WHERE key = ?) AS owner",
            vec![
                asker.into(),
                asker.into(),
                signed.id.as_str().into(),
                person.unwrap_or_default().into(),
                MetaKey::DoorTemplate.key().into(),
                MetaKey::Owner.key().into(),
            ],
        )?;
        let row = rows.into_iter().next().expect("a SELECT without FROM answers one row");
        let role = |r: Option<String>| r.as_deref().and_then(Role::parse);
        let (member, person_role) = (role(row.role), role(row.person_role));
        let (member, person_role) = match signed.admin_of.as_deref() {
            None => (member, person_role),
            Some(org) => {
                let as_person = signed.in_person() || (signed.acting_for.is_some() && signed.other_asker().is_none());
                permit::app_roles(row.owner.as_deref(), org, as_person, signed.kind == IdentityKind::Agent, member, person_role)
            }
        };
        // read only on a connector, where it lifts the viewer ceiling
        let owner_in_person = match (&row.door, row.owner) {
            (None, _) => false,
            (Some(_), Some(owner)) => signed.owner_in_person(&owner),
            (Some(_), None) => return Err(missing(MetaKey::Owner)),
        };
        Ok(Standing {
            member,
            owns_member_agent: member.is_none() && row.agent != 0,
            link,
            signed: true,
            cap: signed.acting_for.as_ref().map(|_| permit::Cap { agent: role(row.own_role), owner: person_role }),
            held: signed.held,
            // its person is a member here, not its owner (members.rs `entity_of`)
            beside_person: person_role.is_some_and(|r| r != Role::Owner),
            connector: row.door.is_some(),
            owner_in_person,
            // read only on a connector, of an agent signing as itself
            door_agent: row.door.is_some() && signed.acting_for.is_none() && signed.kind == fragment_proto::IdentityKind::Agent && self.door_member()?.is_some_and(|(id, _)| id == fragment_core::npub::display(&signed.id)),
        })
    }

    /// Resolve an admin only for an org's app. Never carry another
    /// fragment's answer through a forwarded request.
    async fn app_admin(&self, signed: &Signed) -> CellResult<Option<String>> {
        if !self.meta(MetaKey::Owner)?.is_some_and(|o| o.starts_with(fragment_core::ledger::org::ORG_LEDGER_PREFIX)) {
            return Ok(None);
        }
        let person = match signed.kind {
            IdentityKind::Person => signed.id.clone(),
            IdentityKind::Agent => match &signed.owner {
                Some(owner) => owner.clone(),
                None => return Ok(None),
            },
        };
        crate::ask_registry(&self.env, &crate::registry::orgs::AppsAdminOf { person }).await
    }

    /// Whom a request acts as here: as the router named it, but an
    /// agent's for its owner where its owner holds no membership and it
    /// holds one is its own (`permit::acts_as_itself`): from here it reads,
    /// acts and is named as the agent alone, as if it had signed without
    /// `for`, so an app is never told its owner with the agent's role.
    /// Anyone else who asked it is themselves here, never the agent (FIN-720).
    pub(crate) async fn as_whom(&self, signed: Option<Signed>) -> CellResult<Option<Signed>> {
        let Some(mut signed) = signed else { return Ok(None) };
        signed.identity.admin_of = self.app_admin(&signed).await?;
        let Some(owner) = signed.acting_for.as_deref().filter(|_| signed.other_asker().is_none()) else { return Ok(Some(signed)) };
        #[derive(serde::Deserialize)]
        struct Row {
            owner: Option<String>,
            agent: Option<String>,
        }
        let rows: Vec<Row> = self.typed(
            "SELECT (SELECT role FROM members WHERE principal = ?) AS owner, (SELECT role FROM members WHERE principal = ?) AS agent",
            vec![owner.into(), signed.id.as_str().into()],
        )?;
        let row = rows.into_iter().next().expect("a SELECT without FROM answers one row");
        let role = |r: Option<String>| r.as_deref().and_then(Role::parse);
        if permit::acts_as_itself(role(row.owner), role(row.agent)) {
            signed.acting_for = None;
        }
        Ok(Some(signed))
    }

    /// Whether the caller sees the fragment as themselves (a member, or an
    /// agent's owner), not by its link or its visibility: their sockets are
    /// tagged `p:<id>` and close when that standing is revoked.
    pub(crate) fn has_standing(&self, caller: &Caller) -> CellResult<bool> {
        Ok(as_themselves(self.standing(caller, false)?))
    }

    /// The caller's role for reading, or the refusal: `needs` is the weakest
    /// role that may read.
    pub(crate) fn require(&self, caller: &Caller, link: bool, needs: Role) -> CellResult<Role> {
        self.admit(&self.facts()?, caller, link, needs)
    }

    /// `require` over facts the request already read. A route that decides
    /// more than once reads its standing itself and calls `decide`.
    pub(crate) fn admit(&self, facts: &Facts, caller: &Caller, link: bool, needs: Role) -> CellResult<Role> {
        decide(facts.visibility, self.standing(caller, link)?, Action::Read(needs))
    }

    /// The caller with who they are resolved: a site request's credential,
    /// asked of the registry here, once (a stale session is nobody; a key
    /// no one holds is 401; a registry that cannot answer is 503). Any
    /// other caller as it came.
    ///
    /// A session of another life of the name (one made again while the
    /// registry answered among them) is nobody's here (`signed_here`), and
    /// signs in again; one from before lives were kept names none, so a
    /// life made while the registry answered drops it too.
    pub(crate) async fn identified<'a>(&self, caller: &'a Caller, name: &str) -> CellResult<Cow<'a, Caller>> {
        let Some(credential) = &caller.unresolved else { return Ok(Cow::Borrowed(caller)) };
        let life = self.meta(MetaKey::CreatedAt)?;
        let signed = credential.clone().resolve(&self.env, name).await?;
        let signed = signed.filter(|_| self.meta(MetaKey::CreatedAt).ok().flatten() == life);
        let signed = self.as_whom(signed).await?;
        let signed = self.signed_here(signed)?;
        Ok(Cow::Owned(Caller { signed, unresolved: None, url: caller.url.clone(), site: caller.site }))
    }

    /// `signed` as this life takes it: a site session's identity only while
    /// the session names this life (`fragment_core::site_signin::its_life`;
    /// none once it ended, or before it began); any other as it came.
    pub(crate) fn signed_here(&self, signed: Option<Signed>) -> CellResult<Option<Signed>> {
        let Some(signed) = signed else { return Ok(None) };
        if signed.life.is_none() {
            return Ok(Some(signed));
        }
        let here = self.life_of()?;
        Ok(here.filter(|here| fragment_core::site_signin::its_life(signed.life.as_deref(), here)).map(|_| signed))
    }

    /// The caller of a read that answers alike for everyone who may see
    /// the fragment with `needs` (a page, a file: `public`; a blob:
    /// `viewer`): who they are is resolved only when the anonymous standing
    /// may not read, since no one sees less than that
    /// (`permit::decide` only adds to it). A refusal is the
    /// resolved caller's (401 or 403).
    ///
    /// Asking the registry lets other requests run meanwhile (a deploy's
    /// pin move among them), so `facts` are read again after it: the
    /// answer's tree rows and the pin it streams from are one snapshot.
    pub(crate) async fn reader<'a>(&self, facts: &mut Facts, caller: &'a Caller, link: bool, needs: Role) -> CellResult<Cow<'a, Caller>> {
        if caller.unresolved.is_some() && self.admit(facts, caller, link, needs).is_ok() {
            return Ok(Cow::Borrowed(caller));
        }
        let caller = self.identified(caller, &facts.name).await?;
        if matches!(caller, Cow::Owned(_)) {
            *facts = self.facts()?;
        }
        self.admit(facts, &caller, link, needs)?;
        Ok(caller)
    }

    /// What a value this fragment seals names (keys.rs): it opens only here.
    pub(crate) fn scope(&self) -> String {
        crate::keys::scope("Fragment", &self.state)
    }

    /// The signer's identity.
    pub(crate) fn caller_id<'a>(&self, caller: &'a Caller) -> CellResult<&'a str> {
        caller.principal().ok_or_else(|| CellError::new(ErrorCode::Unauthenticated, "sign the request"))
    }

    /// Before a commit to its code lands (files.rs `commit_in`: the files
    /// API, a job's or mutation's files, an AI step's) or a token that
    /// writes its repo is minted: unless the write is at its owner's ask,
    /// its code is no longer its owner's alone (`MetaKey::OthersWrote`, kept
    /// for good; FIN-615 PR 16b). `writer` signs it; `asker`, whom an agent
    /// acts for. Its owner's ask is theirs in person, their own agent's for
    /// them or as itself, or its own code's (its key: a trigger's, a cron's).
    pub(crate) fn stamp_others(&self, writer: &str, asker: Option<&str>) -> CellResult<()> {
        // one with no owner reads no one's apps (`job.read`)
        let Some(owner) = self.meta(MetaKey::Owner)?.map(|o| npub::display(&o)) else { return Ok(()) };
        let owners = match asker {
            Some(asker) => npub::display(asker) == owner,
            None if npub::display(writer) == owner || writer == self.own_key()? => true,
            None => {
                #[derive(serde::Deserialize)]
                struct Row {
                    owner: Option<String>,
                }
                let rows: Vec<Row> = self.typed("SELECT owner FROM members WHERE principal = ? AND kind = 'agent'", vec![writer.into()])?;
                rows.first().and_then(|r| r.owner.as_deref()).is_some_and(|o| npub::display(o) == owner)
            }
        };
        if owners {
            return Ok(());
        }
        self.set_meta(MetaKey::OthersWrote, "1")
    }

    /// Its schema made current, else refused; and one from before
    /// `Sharing.reach` tells its owner's row once (reach.rs), which fails
    /// no request.
    fn ready(&self) -> CellResult<()> {
        self.schema.ready()?;
        if let Err(e) = self.reach_told() {
            worker::console_error!("its owner's row was not told its reach: {:?}", e.code);
        }
        Ok(())
    }

    /// A call from inside the platform (calls.rs), read as the type its
    /// path names.
    async fn called(&self, path: &str, body: &[u8]) -> CellResult<Response> {
        if path == FragmentLever::PATH && self.cfg.test_hooks {
            let FragmentLever(body) = decode(body)?;
            // its schema's levers answer on a fragment that refuses its
            // schema, as does the look at its ended lives' cleanup
            if let Some(op) = body["op"].as_str().filter(|op| op.starts_with("schema")) {
                let shape = body["shape"].as_str().or(body["step"].as_str());
                return json_response(&crate::schema::fragment_lever(&self.raw, self.sql(), &self.state.id().to_string(), op, shape)?);
            }
            if body["op"] != "ended" {
                self.schema.ready()?;
            }
            return json_response(&self.test_fragment(&body).await?);
        }
        // a fragment that refuses its schema still ends: a wipe's end
        // removes everything (schema.rs)
        match path {
            WipeOwned::PATH => return reply::<WipeOwned>(self.wipe_owned(decode(body)?).await),
            WipeMembership::PATH => return reply::<WipeMembership>(self.wipe_membership(decode(body)?).await),
            _ => {}
        }
        self.ready()?;
        // the app facet's capabilities: each call one of its subrequests,
        // to a fragment that is
        if calls::CAPABILITIES.contains(&path) {
            if let Some(limit) = self.facet_calls_lever()? {
                // the runtime's refusal, not the platform's: unmarked, so the
                // app reads its words, as it reads Cloudflare's own throw
                return Ok(limit.unmarked_response()?);
            }
            self.name()?;
        }
        match path {
            KeysLever::PATH if self.cfg.test_hooks => {
                // this cell's own sealing: the e2e checks that what one
                // fragment seals another cannot open
                let KeysLever(body) = decode(body)?;
                let answer = match (body["op"].as_str(), body["plaintext"].as_str(), body["sealed"].as_str()) {
                    (Some("seal"), Some(text), _) => json!({ "sealed": crate::keys::seal(&self.env, &self.scope(), text.as_bytes()).await? }),
                    (Some("open"), _, Some(sealed)) => json!({ "plaintext": String::from_utf8_lossy(&crate::keys::open(&self.env, &self.scope(), sealed).await?.plaintext) }),
                    _ => return Err(CellError::invalid("op is seal {plaintext} or open {sealed}")),
                };
                json_response(&answer)
            }
            VisibilityOf::PATH => {
                self.test_countdown(MetaKey::TestFailSigninVisibility, "its visibility was not read")?;
                reply::<VisibilityOf>(self.facts().and_then(|f| {
                    let direct_page = self.meta(MetaKey::Blessed)?.is_some_and(|installed| {
                        let t = installed.split_once('@').map_or(installed.as_str(), |(t, _)| t);
                        fragment_templates::blessed::first_page(t, "site/index.html").is_some()
                    });
                    Ok(calls::FrameTarget { visibility: f.visibility, direct_page })
                }))
            }
            Picture::PATH => self.picture().await,
            DoorCheck::PATH => reply::<DoorCheck>(self.door_check(decode(body)?)),
            DoorActor::PATH => reply::<DoorActor>(self.door_actor(decode(body)?)),
            FaceOf::PATH => reply::<FaceOf>(self.face_of()),
            calls::LifeOf::PATH => reply::<calls::LifeOf>(self.life_of()),
            calls::TargetCheck::PATH => reply::<calls::TargetCheck>(self.target_check(decode(body)?).await),
            calls::LendOf::PATH => reply::<calls::LendOf>(self.lend_here(&decode(body)?)),
            calls::AskFor::PATH => reply::<calls::AskFor>(self.ask_for(decode(body)?).await),
            calls::PostAsk::PATH => reply::<calls::PostAsk>(self.post_ask(decode(body)?).await),
            calls::LendAnswer::PATH => reply::<calls::LendAnswer>(self.lend_answer(&decode(body)?).await),
            calls::TurnsIn::PATH => reply::<calls::TurnsIn>(self.turns_in(decode(body)?)),
            ReachOf::PATH => reply::<ReachOf>(self.reach_of()),
            AgentMade::PATH => reply::<AgentMade>(self.agent_with_person(decode(body)?).await),
            calls::AgentJoined::PATH => reply::<calls::AgentJoined>(self.agent_joined(decode(body)?).await),
            calls::AgentWake::PATH => reply::<calls::AgentWake>(self.agent_wake(decode(body)?).await),
            calls::ApplyMove::PATH => reply::<calls::ApplyMove>(self.apply_move(decode(body)?).await),
            InviteAnswer::PATH => {
                let answer: InviteAnswer = decode(body)?;
                reply::<InviteAnswer>(match answer.yes {
                    true => self.claim_invite(&answer).await.map(Some),
                    false => self.decline_invite(&answer).await.map(|()| None),
                })
            }
            Report::PATH => reply::<Report>(self.delivery_report(&decode(body)?)),
            calls::Deliverable::PATH => reply::<calls::Deliverable>(self.deliverable(decode(body)?).await),
            calls::Acked::PATH => reply::<calls::Acked>(self.meter_acked(&decode(body)?).await),
            calls::CurrentOwner::PATH => {
                let _held = self.plane.lock().await;
                reply::<calls::CurrentOwner>(self.meta(MetaKey::Owner))
            }
            Whose::PATH => reply::<Whose>(self.whose(&decode::<Whose>(body)?.principal)),
            Routine::PATH => reply::<Routine>(self.move_routine(decode(body)?).await),
            JobAdvance::PATH => reply::<JobAdvance>(self.job_advance(decode(body)?).await),
            JobEffect::PATH => reply::<JobEffect>(self.job_effect(decode(body)?).await),
            JobFinish::PATH => reply::<JobFinish>(self.job_finish(decode(body)?)),
            FilesRead::PATH => self.files_read(&decode::<FilesRead>(body)?.path).await,
            FilesList::PATH => reply::<FilesList>(self.list_main(&decode::<FilesList>(body)?.prefix)),
            FilesStat::PATH => reply::<FilesStat>(self.stat_main(&decode::<FilesStat>(body)?.path).await),
            search::Upsert::PATH => self.app_upsert(decode(body)?).await,
            search::Delete::PATH => self.search_remove(decode(body)?).await,
            search::Query::PATH => self.app_query(decode(body)?).await,
            SearchStatus::PATH => self.search_state().await,
            _ => Err(CellError::new(ErrorCode::NotFound, format!("no call {path}"))),
        }
    }

    async fn route(&self, mut req: Request) -> CellResult<Response> {
        let path = req.path();
        if req.headers().has(calls::HEADER)? {
            let body = req.bytes().await?;
            return self.called(&path, &body).await;
        }
        // a fragment that refuses its schema still ends: its owner's
        // delete removes everything (schema.rs)
        if !(req.method() == Method::Delete && path == "/delete") {
            self.ready()?;
        }
        if let Some(route) = path.strip_prefix("/computer/") {
            // Only a computer's routes and egress set the header; the router never passes it.
            if req.headers().get(crate::computer::INTERNAL_HEADER)?.is_none() {
                return Err(CellError::new(ErrorCode::NotFound, format!("no route {path}")));
            }
            if route == "grants" {
                return json_response(&self.grants(&req.bytes().await?).await?);
            }
            let route = route.to_string();
            let body = req.bytes().await?;
            return json_response(&self.runs_on(&route, &body).await?);
        }
        // Every route below is the router's: decoded once, from headers only it sets.
        let Routed { name: routed_name, url, signed, credential } = Routed::from_headers(req.headers())?;
        if let Some(expected) = req.headers().get(crate::address::IDENTITY_HEADER)? {
            if self.meta(MetaKey::Npub)?.as_deref() != Some(expected.as_str()) || self.meta(MetaKey::CreatedAt)?.is_none() {
                return Err(CellError::new(ErrorCode::NotFound, "the app at this address has ended"));
            }
        }
        if let Some(expected_life) = req.headers().get(crate::jobs::EXPECTED_LIFE_HEADER)? {
            if self.meta(MetaKey::Npub)?.as_deref() != Some(expected_life.as_str()) || self.meta(MetaKey::CreatedAt)?.is_none() {
                return Err(CellError::new(ErrorCode::Forbidden, "this target fragment was recreated since the grant was made; re-grant access to it"));
            }
        }
        // a site session the router resolved for another life of the name
        // (one made again since) is nobody's here
        let signed = self.signed_here(signed)?;
        let caller = Caller { signed: self.as_whom(signed).await?, unresolved: credential, url, site: path.starts_with("/serve/") };
        // every request the router hands a fragment is its owner's to pay for
        self.count_request().await;
        self.meter_soon().await;
        // a fragment on a blessed template runs the release this build
        // serves (decision 40): one installed from an older release (the
        // platform deployed since) installs again first, its code included
        if let Err(e) = self.blessed_current().await {
            self.event("blessed.install-failed", &e.message, json!({ "code": e.code }));
        }
        // its woke trigger, once this activation, for a person or an agent
        self.woke_chance(&caller, &routed_name);
        if let Some(rest) = path.strip_prefix("/serve/") {
            let rest = rest.to_string();
            return self.serve(req, &caller, &routed_name, &rest).await;
        }
        // the router resolves who is asking on every route but the site's
        if caller.unresolved.is_some() {
            return Err(CellError::host(format!("the router left the caller of {path} unresolved")));
        }
        let query = |k: &str| caller.url.query_pairs().find(|(q, _)| q == k).map(|(_, v)| v.into_owned());
        let segments: Vec<String> = path.trim_start_matches('/').split('/').map(decode_segment).collect();
        let segs: Vec<&str> = segments.iter().map(String::as_str).collect();
        match (req.method(), segs.as_slice()) {
            (Method::Post, ["create"]) => {
                let body: CreateFragment = body_json(&mut req).await?;
                if body.name != routed_name {
                    return Err(CellError::host("the router addressed a different fragment than the body names"));
                }
                self.create(&caller, body).await
            }
            (Method::Delete, ["delete"]) => self.delete(&caller).await,
            // a question the platform embedded once, for many fragments:
            // the router maps no outside path here (searchable.rs)
            (Method::Post, ["search", "asked"]) => {
                let asked = body_json(&mut req).await?;
                self.search_asked(&caller, asked).await
            }
            // whether the caller may read it, and no more: what a sign-in
            // asks before it mints a member's redemption (auth.rs
            // `mint_for`); the router maps no outside path here
            // and the life that knows them, which their mint names
            (Method::Get, ["signin", "known"]) => json_response(&json!({ "role": self.require(&caller, false, Role::Viewer)?, "life": self.life_key()? })),
            // whom someone asking for access asks (auth/ask.rs); the
            // router maps no outside path here either
            (Method::Get, ["signin", "asking"]) => self.may_ask_route(&caller),
            (Method::Post, ["signin", "ask"]) => {
                let body = body_json(&mut req).await?;
                self.ask_access(&caller, body).await
            }
            (Method::Get, ["api", "status"]) => json_response(&self.status(&caller)?),
            // Only the platform's share handler routes here, after its
            // session and form checks. One caller for the entire sheet.
            (Method::Post, ["share", "sheet"]) => crate::share::serve_sheet(self, &caller, &routed_name, body_json(&mut req).await?).await,
            (Method::Get, ["api", "grants"]) => self.grants_api(&caller),
            (Method::Put, ["api", "grants"]) => {
                let body = body_json(&mut req).await?;
                self.put_grant_api(&caller, body).await
            }
            (Method::Delete, ["api", "grants", target, op]) => self.delete_grant_api(&caller, target, op),
            (Method::Get, ["api", "address"]) => self.address(&caller).await,
            (Method::Put, ["api", "address"]) => {
                let body = body_json(&mut req).await?;
                self.claim_address(&caller, body).await
            }
            (Method::Get, ["api", "manifest"]) => self.manifest(&caller),
            (Method::Get, ["api", "members"]) => json_response(&self.members(&caller).await?),
            (Method::Put, ["api", "members", who]) => {
                let body = body_json(&mut req).await?;
                self.set_member(&caller, who, body).await
            }
            (Method::Delete, ["api", "members", who]) => self.remove_member(&caller, who).await,
            (Method::Put, ["api", "members", agent, "lend"]) => {
                let lend: fragment_proto::Lend = body_json(&mut req).await?;
                self.set_lend(&caller, agent, lend).await
            }
            (Method::Post, ["api", "invites"]) => {
                let body = body_json(&mut req).await?;
                json_response(&self.create_invite(&caller, body).await?)
            }
            (Method::Get, ["api", "invites"]) => json_response(&self.invites(&caller).await?),
            // who owns it, and its move to another owner (moves.rs)
            (Method::Get, ["api", "owner"]) => self.owner_get(&caller).await,
            (Method::Post, ["api", "owner"]) => {
                let body = body_json(&mut req).await?;
                self.owner_offer(&caller, body).await
            }
            (Method::Delete, ["api", "owner", "move"]) => self.owner_withdraw(&caller).await,
            (Method::Delete, ["api", "invites", email]) => self.revoke_invite(&caller, email).await,
            (Method::Put, ["api", "cap"]) => {
                let body = body_json(&mut req).await?;
                self.put_cap(&caller, body).await
            }
            (Method::Put, ["api", "visibility"]) => {
                let body = body_json(&mut req).await?;
                self.set_visibility(&caller, body).await
            }
            (Method::Post, ["api", "rotate"]) => {
                let bytes = req.bytes().await?;
                let body: Value =
                    if bytes.is_empty() { json!({}) } else { serde_json::from_slice(&bytes).map_err(|e| CellError::invalid(format!("body: {e}")))? };
                self.rotate(&caller, body)
            }
            (Method::Put, ["api", "secrets", key]) => {
                let bytes = req.bytes().await?;
                self.put_secret(&caller, key, bytes).await
            }
            (Method::Get, ["api", "secrets"]) => self.list_secrets(&caller),
            (Method::Get, ["api", "door"]) => json_response(&self.door_binding(&caller)?),
            (Method::Post, ["api", "door"]) => {
                let body: Value = body_json(&mut req).await?;
                json_response(&self.bind_door(&caller, &body).await?)
            }
            (Method::Delete, ["api", "secrets", key]) => self.delete_secret(&caller, key),
            (Method::Get, ["api", "storage-token"]) => {
                let access = fragment_proto::StorageAccess::parse(query("access").as_deref()).map_err(CellError::invalid)?;
                self.storage_token(&caller, access).await
            }
            (Method::Post, ["api", "refresh"]) => {
                // the ref its writer moved, or both (fragment_proto::Refresh)
                let refs = fragment_proto::Refresh::refs_of(&req.bytes().await?).map_err(CellError::invalid)?;
                self.refresh(&caller, &refs).await
            }
            (Method::Get, ["api", "files"]) => self.files(&caller).await,
            (Method::Post, ["api", "files"]) => {
                let body = body_json(&mut req).await?;
                self.write_files_api(&caller, body).await
            }
            (Method::Post, ["api", "deploy"]) => {
                let bytes = req.bytes().await?;
                let body: Value =
                    if bytes.is_empty() { json!({}) } else { serde_json::from_slice(&bytes).map_err(|e| CellError::invalid(format!("body: {e}")))? };
                self.deploy_api(&caller, body).await
            }
            (Method::Get, ["api", "card"]) => self.card_api(&caller, &req).await,
            (Method::Post, ["api", "card"]) => self.again_card(&caller).await,
            (Method::Put, ["api", "card"]) => {
                let bytes = req.bytes().await?;
                self.upload_card(&caller, bytes).await
            }
            (Method::Put, ["api", "face"]) => {
                let body = body_json(&mut req).await?;
                self.face_put(&caller, body).await
            }
            // comments on its pages (comments.rs): its members, signed in
            (Method::Get, ["api", "comments"]) => self.comments_api(&caller).await,
            (Method::Post, ["api", "comments"]) => {
                let body = body_json(&mut req).await?;
                self.add_comment(&caller, body).await
            }
            (Method::Put, ["api", "comments", id]) => {
                let body = body_json(&mut req).await?;
                self.set_comment(&caller, id, body).await
            }
            (Method::Delete, ["api", "comments", id]) => self.delete_comment(&caller, id).await,
            (Method::Get, ["api", "icon"]) => self.icon_get(&caller, &req).await,
            (Method::Put, ["api", "icon"]) => self.icon_put(&caller, &mut req).await,
            (Method::Delete, ["api", "icon"]) => self.icon_delete(&caller).await,
            (Method::Post, ["api", "icon", "make"]) => {
                let bytes = req.bytes().await?;
                let body: Value =
                    if bytes.is_empty() { json!({}) } else { serde_json::from_slice(&bytes).map_err(|e| CellError::invalid(format!("body: {e}")))? };
                self.icon_make(&caller, body).await
            }
            (Method::Get, ["api", "file"]) => self.file(&caller, &query("path").unwrap_or_default()).await,
            (Method::Get, ["api", "events"]) => self.events(&caller, query("since").and_then(|s| s.parse().ok()).unwrap_or(0), query("tail")),
            (Method::Get, ["api", "channels"]) => self.channels(&caller, query("joined").as_deref()),
            (Method::Get, ["api", "channels", channel]) => {
                let (after, before, limit) = crate::channels::page_query(&caller.url)?;
                self.channel(&caller, channel, after, before, limit).await
            }
            (Method::Get, ["api", "channels", channel, "newest"]) => self.newest_api(&caller, channel),
            (Method::Post, ["api", "channels", channel]) => {
                let body = body_json(&mut req).await?;
                let channel = channel.to_string();
                self.post_api(&caller, &channel, body).await
            }
            (Method::Post, ["api", "channels", channel, "held"]) => {
                let body = body_json(&mut req).await?;
                let channel = channel.to_string();
                self.held_api(&caller, &channel, body)
            }
            (Method::Put, ["api", "channels", channel, "draft"]) => {
                let body = body_json(&mut req).await?;
                let channel = channel.to_string();
                self.draft_api(&caller, &channel, body)
            }
            (Method::Post, ["api", "ops", op]) => {
                let body = body_json(&mut req).await?;
                let op = op.to_string();
                let hops = req.headers().get(crate::jobs::HOPS_HEADER)?.and_then(|h| h.parse::<u32>().ok()).unwrap_or(0);
                let internal = req.headers().get(crate::jobs::EXPECTED_LIFE_HEADER)?.is_some();
                self.api_op(&caller, &op, body, false, hops, internal).await
            }
            (Method::Post, ["api", "reads", op]) => {
                let body = body_json(&mut req).await?;
                let op = op.to_string();
                self.api_op(&caller, &op, body, true, 0, false).await
            }
            (Method::Put, ["api", "blobs", sha]) => {
                let sha = sha.to_string();
                self.put_blob(&caller, &sha, &req).await
            }
            (method @ (Method::Get | Method::Head), ["api", "blobs", sha]) => {
                let range = req.headers().get("range")?;
                self.get_blob(&caller, sha, method == Method::Head, range.as_deref()).await
            }
            (Method::Get, ["api", "runs"]) => {
                let limit = query("limit").and_then(|s| s.parse().ok()).unwrap_or(30);
                self.runs_api(&caller, query("status"), query("op"), limit)
            }
            (Method::Get, ["api", "runs", id]) => self.run_api(&caller, id),
            (Method::Post, ["api", "replay"]) => {
                let body = body_json(&mut req).await?;
                self.replay(&caller, body).await
            }
            (Method::Post, ["api", "pause"]) => {
                let body = body_json(&mut req).await?;
                self.pause(&caller, body)
            }
            (Method::Get, ["api", "triggers"]) => self.triggers_api(&caller),
            // its scheduled records (schedules.rs): viewers list, editors change
            (Method::Get, ["api", "schedules"]) => self.schedules_api(&caller),
            (Method::Post, ["api", "schedules"]) => {
                let body = body_json(&mut req).await?;
                self.add_schedule(&caller, body).await
            }
            (Method::Put, ["api", "schedules", id]) => {
                let body = body_json(&mut req).await?;
                let id = id.to_string();
                self.set_schedule(&caller, &id, body).await
            }
            (Method::Post, ["api", "schedules", id, "fire"]) => {
                let bytes = req.bytes().await?;
                let body: fragment_proto::FireSchedule =
                    if bytes.is_empty() { Default::default() } else { serde_json::from_slice(&bytes).map_err(|e| CellError::invalid(format!("body: {e}")))? };
                let id = id.to_string();
                self.fire_schedule(&caller, &id, body).await
            }
            (Method::Delete, ["api", "schedules", id]) => self.remove_schedule(&caller, id),
            // its app's database, for its owner (export.rs)
            (Method::Get, ["api", "database"]) => self.database(&caller, query("table"), query("offset")).await,
            (Method::Post, ["api", "search"]) => {
                let q = body_json(&mut req).await?;
                self.search_query(&caller, q).await
            }
            (Method::Post, ["api", "search", "upsert"]) => {
                let up = body_json(&mut req).await?;
                self.search_upsert(&caller, up).await
            }
            (Method::Post, ["api", "search", "delete"]) => {
                let d = body_json(&mut req).await?;
                self.search_delete(&caller, d).await
            }
            (Method::Get, ["api", "search", "sources"]) => self.search_sources(&caller, query("after"), query("limit")).await,
            (Method::Get, ["api", "search", "status"]) => self.search_status(&caller).await,
            (Method::Post, ["api", "subscriptions"]) => {
                let body: Value = body_json(&mut req).await?;
                self.subscribe(&caller, &body).await
            }
            (Method::Get, ["api", "subscriptions"]) => self.subscriptions(&caller),
            (Method::Delete, ["api", "subscriptions", id]) => self.unsubscribe(&caller, id),
            // a delivery, or (`quiet`) its door's question before it stops
            (Method::Post, ["api", "inbox", quiet @ ..]) if quiet.is_empty() || quiet == ["quiet"] => {
                // its code's inbox, else its inbox token
                let given = match self.meta(MetaKey::InboxSecret)? {
                    Some(stored) => crate::jobs::Admits::Code {
                        inbox: fragment_core::manifest::InboxDecl::from_stored(&stored).map_err(CellError::host)?,
                        headers: req.headers().clone(),
                    },
                    None => crate::jobs::Admits::Token(match req.headers().get("x-fragment-inbox-token")? {
                        Some(t) => t,
                        None => query("t").unwrap_or_default(),
                    }),
                };
                let hops = req.headers().get(crate::jobs::HOPS_HEADER)?.and_then(|h| h.parse().ok()).unwrap_or(0);
                let body = req.bytes().await?;
                match quiet.is_empty() {
                    true => self.inbox(given, hops, &body).await,
                    false => self.inbox_quiet(given, &body).await,
                }
            }
            _ => Err(CellError::new(ErrorCode::NotFound, format!("no route {} {path}", req.method().as_ref()))),
        }
    }

    async fn create(&self, caller: &Caller, body: CreateFragment) -> CellResult<Response> {
        let owner = self.caller_id(caller)?.to_string();
        if !valid_fragment_name(&body.name) {
            return Err(CellError::invalid("a fragment's name is <label>--<suffix> (docs/api.md, Names)"));
        }
        // the create door checked it (lib.rs); a fragment no host reaches is never made
        fragment_core::names::host_fits(&body.name, self.cfg.host_label_suffix()).map_err(CellError::invalid)?;
        if let Some(t) = body.template.as_deref().filter(|t| crate::publish::template(t).is_none() && blessed::template(t).is_none()) {
            let names: Vec<&str> = fragment_templates::CATALOG.iter().map(|t| t.name).chain(blessed::BLESSED).collect();
            return Err(CellError::invalid(format!("no template {t:?}; the templates are {}", names.join(", "))));
        }
        if let Some(title) = &body.title {
            if body.template.is_none() {
                return Err(CellError::invalid("a title is a template's fragment's, its first fragment.json's; others say theirs in fragment.json"));
            }
            if title.trim().is_empty() || title.chars().count() > limits::TITLE_MAX_CHARS {
                return Err(CellError::invalid(format!("a title is 1 to {} characters", limits::TITLE_MAX_CHARS)));
            }
        }
        // a visibility the deployment shares beyond is refused before
        // anything is made (a private home's: reach.rs `beyond_members`)
        if let Some(v) = body.visibility {
            crate::reach::beyond_members(self.cfg, v)?;
        }
        // a connector's only editor is its owner (doors.rs `connector_role`):
        // its agent at its making, an editor, is refused before anything is
        let connector = body.template.as_deref().is_some_and(|t| blessed::CONNECTORS.contains(&t));
        if connector && body.agent.is_some() {
            return Err(CellError::invalid("a connector has no editor but its owner: make it without its agent, then add the agent as a viewer"));
        }
        let cs_cfg = self.cfg.codestorage();
        let making = match body.template.as_deref() {
            None => seed::Making::Plain,
            // the release's code: its repo comes at its first file
            Some(t) if blessed::template(t).is_some() => seed::Making::SeedsLater,
            Some(_) => seed::Making::SeedsNow,
        };
        // Claim the name before the first await: a concurrent create for the
        // same name reaches this same object and must see it taken.
        // A claim left by a create that crashed mid-flight lapses.
        let claim_at = js::now_ms();
        let claimed = match seed::step(&self.stage()?, &seed::Event::Claim { at: claim_at }) {
            Ok((claimed, _)) => claimed,
            Err(seed::Refused::Taken) => return Err(CellError::new(ErrorCode::AlreadyExists, format!("fragment {} already exists", body.name))),
            Err(other) => return Err(crate::publish::refused(other)),
        };
        self.set_meta(MetaKey::Name, &body.name)?;
        self.set_meta(MetaKey::ClaimedAt, &claim_at.to_string())?;
        // what it waited on, for its client (`Server-Timing`, after the router's)
        let mut laps = js::Laps::start();
        // Run independent preparation awaits concurrently (identity check,
        // blessed manifest read, key generation, and forgetting any prior
        // life's sign-ins), checking errors in order before committing.
        let made = async {
            let agent_fut = async {
                let at = js::now_ms();
                let res = match &body.agent {
                    Some(who) => self.own_agent(who, &owner).await.map(Some),
                    None => Ok(None),
                };
                (res, js::now_ms() - at)
            };
            let face_fut = async {
                let at = js::now_ms();
                let res = match body.template.as_deref() {
                    Some(t) => {
                        let blessed = crate::assets::blessed_manifest(&self.env, t).await.ok().and_then(Result::ok);
                        if blessed.as_ref().is_some_and(|m| m.kind() == fragment_proto::FragmentKind::Agent) && body.visibility.is_some_and(|v| v != Visibility::Members) {
                            Err(CellError::new(ErrorCode::Forbidden, crate::alone::AGENT))
                        } else {
                            let (kind, title) = blessed.as_ref().map_or((fragment_proto::FragmentKind::App, None), |m| (m.kind(), m.title()));
                            Ok(Some(crate::members::face(kind, body.title.as_deref().map(str::trim).or(title), None, None, false)))
                        }
                    }
                    None => Ok(None),
                };
                (res, js::now_ms() - at)
            };
            let key_fut = async {
                let at = js::now_ms();
                let res = crate::keys::nostr_keypair(&self.env, &self.scope()).await;
                (res, js::now_ms() - at)
            };
            let forget_fut = async {
                let at = js::now_ms();
                let res = crate::ask_registry(&self.env, &crate::registry::calls::ForgetSite { fragment: body.name.clone(), ended: None }).await;
                (res, js::now_ms() - at)
            };
            let ((agent, id_ms), (face, mf_ms), (key, key_ms), (forgotten, fg_ms)) = futures_util::future::join4(agent_fut, face_fut, key_fut, forget_fut).await;
            if body.agent.is_some() {
                laps.took("identity", id_ms);
            }
            if body.template.is_some() {
                laps.took("manifest", mf_ms);
            }
            laps.took("key", key_ms);
            laps.took("signins", fg_ms);
            let agent = agent?;
            let face = face?;
            let (pubkey, sealed) = key?;
            let fragment_npub = npub::encode(&pubkey);
            // its repo, unless its template's seed makes it after the answer
            let repo = match making.repo_first() {
                true => {
                    let repo = Cs::new(cs_cfg, &self.env).ensure_repo(&crate::publish::repo_name(self.cfg, &body.name, &fragment_npub)?).await?;
                    laps.lap("repo");
                    Some(repo)
                }
                false => None,
            };
            // no sign-in of an earlier life of the name's carries into this
            // one (`fragment_core::site_signin`): the registry forgot them
            // above; a registry that could not answer makes nothing
            forgotten?;
            Ok::<_, CellError>((agent, repo, fragment_npub, sealed, face))
        };
        // every await of its making is above: what follows is written in
        // one turn, its owner's row and its agent's together, so no list
        // row (this request's, `after_answer`'s, the alarm's) goes out
        // before either is in
        let (agent, repo, fragment_npub, sealed, face) = match made.await {
            Ok(r) => r,
            Err(e) => {
                self.del_meta(MetaKey::Name)?;
                self.del_meta(MetaKey::ClaimedAt)?;
                return Err(e);
            }
        };
        let now = js::now_ms();
        // none asked: its template's, as this deployment serves it (a
        // private home's new app is members only)
        let visibility = body.visibility.unwrap_or_else(|| self.cfg.shareable.served(Visibility::made_from(body.template.as_deref())));
        assert!(self.cfg.shareable.allows(visibility), "a fragment is made only with what its deployment allows");
        let (view_token, inbox_token) = (js::random_hex::<12>(), js::random_hex::<16>());
        let poll_at = (now + self.cfg.poll_interval_ms).to_string();
        let created_at = now.to_string();
        if let Some(repo) = &repo {
            self.set_meta(MetaKey::Repo, repo)?;
            // for a rollback alone (`MetaKey::RepoOfLife`)
            self.set_meta(MetaKey::RepoOfLife, "1")?;
        }
        for (k, v) in [
            (MetaKey::Owner, owner.as_str()),
            (MetaKey::Npub, fragment_npub.as_str()),
            (MetaKey::FragmentSecret, sealed.as_str()),
            (MetaKey::Visibility, visibility.as_str()),
            (MetaKey::ViewToken, view_token.as_str()),
            (MetaKey::InboxToken, inbox_token.as_str()),
            (MetaKey::IndexVersion, "0"),
            (MetaKey::PollAt, poll_at.as_str()),
            (MetaKey::AppFacet, format!("{}@{created_at}", js::APP_FACET).as_str()),
            // written last: a fragment exists once it has created_at
            (MetaKey::CreatedAt, created_at.as_str()),
        ] {
            self.set_meta(k, v)?;
        }
        self.exec(
            "INSERT INTO members (principal, role, added_by, added_at, kind, owner) VALUES (?, 'owner', ?, ?, ?, ?)",
            vec![
                owner.as_str().into(),
                owner.as_str().into(),
                SqlStorageValue::Integer(now),
                caller.kind().map_or(SqlStorageValue::Null, |k| k.as_str().into()),
                caller.owner().map_or(SqlStorageValue::Null, |o| o.into()),
            ],
        )?;
        if let Some(t) = &body.template {
            self.set_meta(MetaKey::TemplatePending, t)?;
            // a connector's: its owner's alone to edit from its making (doors.rs)
            if blessed::CONNECTORS.contains(&t.as_str()) {
                self.set_meta(MetaKey::DoorTemplate, t)?;
            }
            if let Some(title) = &body.title {
                self.set_meta(MetaKey::TemplateTitle, title.trim())?;
            }
        }
        if let Some(face) = &face {
            self.set_meta(MetaKey::Face, face)?;
        }
        self.index_change(&owner, Some(Role::Owner))?;
        // its agent, an editor in the same turn as its owner (members.rs
        // `join_own_agent`), before the install below awaits: every list
        // row of it names that agent
        if let Some(target) = &agent {
            self.join_own_agent(target)?;
        }
        // its making is written: the stage its rows say is the one its
        // machine says, and what follows is that step's effects, in order
        let (made, effects) = seed::step(&claimed, &seed::Event::Made { making, agent: agent.is_some() }).map_err(crate::publish::refused)?;
        assert!(self.stage()? == made, "a making's rows say the stage it made");
        let shown = repo.as_deref().unwrap_or("made after this answer");
        self.event("create", &format!("fragment {} created by {owner} (repo {shown})", body.name), json!({ "repo": repo, "key": caller.key().map(npub::display) }));
        for effect in effects {
            match effect {
                // a template that seeds after the answer runs from the
                // release meanwhile; failing that, its seed's install does.
                // Under the plane's lock, as every install is (plane.rs
                // `install_pending`): a delete waits for it, and a writer's
                // seed installs live wholly before or after it; asked again
                // under the lock, this life is still the fragment's
                seed::Effect::InstallFromRelease => {
                    let installed = {
                        let _held = self.plane.lock().await;
                        if self.meta(MetaKey::CreatedAt)?.as_deref() != Some(created_at.as_str()) {
                            return Err(CellError::new(ErrorCode::NotFound, format!("{} ended while it was made", body.name)));
                        }
                        self.install_pending().await
                    };
                    if let Err(e) = installed {
                        self.event("template.failed", &format!("its template did not install from the release: {}", e.message), json!({ "code": e.code }));
                    }
                    laps.lap("install");
                }
                seed::Effect::FlushIndex => {
                    self.flush_index().await;
                    laps.lap("list");
                }
                // its seed, from its commit on (publish.rs `seed`): one that
                // did not land is retried by the alarm, and whichever seed
                // lands it tells its agents they joined
                seed::Effect::Commit => {
                    if let Err(e) = self.seed(seed::Event::Write, None).await {
                        self.event("template.failed", &e.message, json!({ "code": e.code }));
                    }
                    laps.lap("seed");
                }
                // its agent's computer told it joined (an outbox the alarm
                // retries), as after a `PUT members/{agent}`
                seed::Effect::TellJoined => {
                    self.flush_joined().await;
                    laps.lap("joined");
                }
                // `soon`: its seed after the answer is its alarm's, due at
                // once (a pending template keeps it busy after: plane.rs
                // `busy`), which a restart keeps
                seed::Effect::Arm { soon } => {
                    match soon {
                        true => self.schedule_by(js::now_ms()).await?,
                        false => self.schedule().await?,
                    }
                    laps.lap("alarm");
                }
                seed::Effect::EnsureRepo | seed::Effect::Deploy | seed::Effect::Land => unreachable!("a making's own effects begin its seed at its commit"),
            }
        }
        let created = json_response(&Created {
            name: body.name.clone(),
            npub: fragment_npub,
            owner: owner.clone(),
            visibility,
            view_token,
            inbox_token,
            // a blessed template's: empty until its first file makes it
            repo: repo.unwrap_or_default(),
            canonical: self.cfg.canonical(&caller.url, &body.name),
        })?;
        Ok(laps.stamp(created)?)
    }

    /// Ends the fragment's life at once and answers once one round of its
    /// members' lists has been told, its owner's first: the alarm tells
    /// the rest and deletes the app's database and the blobs (ended.rs).
    async fn delete(&self, caller: &Caller) -> CellResult<Response> {
        // an agent's, for its owner or its asker, asks them to confirm it
        self.confirm_first(caller, permit::Danger::Delete, None).await?;
        // a life ends between the plane's steps, never inside one: a
        // refresh or install in flight (a seed's, publish.rs) finishes in
        // this life, which its end then clears, and never writes its pins,
        // tree or code into the next; asked again under the lock, which
        // another end may have taken first
        let (name, ended, life_key) = {
            let _held = self.plane.lock().await;
            let name = self.name()?;
            self.require(caller, false, Role::Owner)?;
            let life_key = self.life_key()?;
            (name, self.end_life()?, life_key)
        };
        self.tell_ended(Some(&ended.owner)).await;
        self.forget_invites(&name, &ended.life).await;
        self.forget_signins(&name, &life_key).await;
        self.forget_grants(&ended.owner, &name, &life_key).await;
        self.schedule().await?;
        json_response(&json!({ "ok": true, "deleted": name }))
    }

    /// The ended life's grants in its owner's Vault (FIN-678): any to its
    /// name from before lives were kept become this life's (vault.rs
    /// `ended`), so the name made again binds none. An owner who is no
    /// person has no Vault. Best effort, as the invites' forget: a Vault
    /// that does not hear it leaves such a grant for the next life of the
    /// name to bind, as master's release would have given it.
    async fn forget_grants(&self, owner: &str, name: &str, life: &str) {
        if !npub::is_identity(owner) {
            return;
        }
        if let Err(e) = crate::vault::ended(&self.env, owner, name, life).await {
            console_error!("{name}: its ended life's Vault grants were not marked ({:?})", e.code);
        }
    }

    /// The ended life's site sessions, their redemptions and its people's
    /// yeses go now (`fragment_core::site_signin`): those naming `life`, its
    /// key, never a newer life's. A registry that does not answer leaves
    /// them for the name's next create, or their own end; none acts for
    /// another life meanwhile.
    async fn forget_signins(&self, name: &str, life: &str) {
        let forget = crate::registry::calls::ForgetSite { fragment: name.to_string(), ended: Some(life.to_string()) };
        if let Err(e) = crate::ask_registry(&self.env, &forget).await {
            console_error!("{name}: its ended life's sign-ins were not forgotten by the registry ({:?})", e.code);
        }
    }

    pub(crate) fn code_status(&self) -> CellResult<CodeStatus> {
        let rows = self.rows("SELECT sha, loader_id FROM code WHERE id = 1", vec![])?;
        let text = |col: &str| rows.first().map(|r| r[col].as_str().expect("code's columns are TEXT").to_string());
        Ok(CodeStatus { sha: text("sha"), id: text("loader_id"), operations: self.operations()?, error: self.meta(MetaKey::CodeError)? })
    }

    pub(crate) fn status(&self, caller: &Caller) -> CellResult<FragmentStatus> {
        let facts = self.facts()?;
        let role = decide(facts.visibility, self.standing(caller, false)?, Action::Read(Role::Viewer))?;
        let [npub, owner, inbox_token] = self.metas([MetaKey::Npub, MetaKey::Owner, MetaKey::InboxToken])?;
        Ok(FragmentStatus {
            kind: self.kind()?,
            title: self.title()?,
            agent_role: self.agent_role()?,
            npub: npub.ok_or_else(|| missing(MetaKey::Npub))?,
            owner: npub::display(&owner.ok_or_else(|| missing(MetaKey::Owner))?),
            role,
            visibility: facts.visibility,
            // empty until its repo is made (`seed::Making::SeedsLater`)
            repo: facts.repo.unwrap_or_default(),
            pins: Pins { main: facts.pin_main, live: facts.pin_live },
            counts: Counts {
                files: self.count("SELECT COUNT(*) AS n FROM tree WHERE ref = 'main'")?,
                events: self.count("SELECT COUNT(*) AS n FROM records WHERE channel = 'events'")?,
                members: self.count("SELECT COUNT(*) AS n FROM members")?,
            },
            code: self.code_status()?,
            // the share link is its owner's to give (and their agent's, sharing for them): a member asks them
            view_token: self.shares(caller).then_some(facts.view_token),
            // it stays its owner's and their agents' while it has reach (reach.rs)
            reach: self.reaches()?,
            // why its link and public stay shut: what its share sheet offers
            link_shut: self.link_shut()?,
            // and, here, that nothing is shared beyond its members (a home's)
            members_only_here: self.cfg.shareable == fragment_core::permit::Shareable::MembersOnly,
            inbox_token: if role >= Role::Editor { Some(inbox_token.ok_or_else(|| missing(MetaKey::InboxToken))?) } else { None },
            urls: Urls { canonical: self.cfg.canonical(&caller.url, &facts.name), platform: self.cfg.platform(), inbox: self.cfg.inbox() },
            blob_min_bytes: Some(fragment_core::blob::BLOB_MIN_BYTES as u64),
            page: self.cards()?.page,
            name: facts.name,
        })
    }

    /// The `events` channel in the shape `fragment events` reads: the page
    /// after `since`, or with `tail` the newest `tail` events (oldest first
    /// either way). Without `tail`, a log longer than one page never
    /// showed its recent events to `fragment events --tail`.
    fn events(&self, caller: &Caller, since: i64, tail: Option<String>) -> CellResult<Response> {
        self.require(caller, false, Role::Viewer)?;
        let (after, limit) = match tail {
            None => (since, limits::EVENTS_PAGE),
            Some(t) => {
                let n = t.parse::<usize>().ok().filter(|n| (1..=limits::EVENTS_PAGE).contains(n));
                let Some(n) = n else { return Err(CellError::invalid(format!("tail is 1-{}", limits::EVENTS_PAGE))) };
                if since != 0 {
                    return Err(CellError::invalid("since or tail, not both"));
                }
                let oldest = self.rows(
                    "SELECT MIN(seq) AS seq FROM (SELECT seq FROM records WHERE channel = 'events' ORDER BY seq DESC LIMIT ?)",
                    vec![SqlStorageValue::Integer(n as i64)],
                )?;
                (oldest.first().and_then(|r| r["seq"].as_i64()).map_or(0, |seq| seq - 1), n)
            }
        };
        let records = self.read_channel("events", after, limit)?;
        let mut events = Vec::with_capacity(records.len());
        for r in &records {
            // the platform's own body, `{summary, data}`, taken apart without building it
            let body: EventBody = crate::json_text(r.body.get()).map_err(|e| CellError::host(format!("event {}: {e}", r.seq)))?;
            events.push(EventView { id: r.seq, at: r.at, kind: &r.kind, summary: body.summary, data: body.data });
        }
        json_response(&Events { events })
    }

    /// After queued runs' starts (`alarm`), the alarm runs an ended life's
    /// cleanup (ended.rs) whether or not a life was made since; then the
    /// life's index, search, joined and delivery outboxes, due schedules
    /// (the code's and its records'), and the pass: the trims, the poll
    /// backstop (while the pins may lag), the blob collection, running runs
    /// checked, and the storage sample. The next pass is a day away, or
    /// within the poll interval while the fragment is busy (`arm`), and
    /// soon when runs were queued meanwhile (`launch_due_at`): a run queued
    /// while this pass works waits for its end. Last, a preview card due is
    /// shot (card.rs), unless runs were queued meanwhile: they start first,
    /// in the next pass. Then it re-arms.
    async fn on_alarm(&self) -> CellResult<()> {
        self.drain_ended().await;
        if self.meta(MetaKey::CreatedAt)?.is_none() {
            // what an ended life still has to clean, if anything
            return self.schedule().await;
        }
        // an invite that ran out waits no more, and its owner's list is told
        // in this pass's flush (`arm` wakes the alarm at each one's expiry)
        if let Err(e) = self.drop_spent_invites().await {
            self.event("invites.drop-failed", &e.message, json!({ "code": e.code }));
        }
        // a listed send that waited for its gap's end queues its rows for this flush
        if let Err(e) = self.listed_send_due() {
            self.event("listed.send-failed", &e.message, json!({ "code": e.code }));
        }
        // test fleets: `hold-rows` keeps its rows for a request to send
        if !(self.cfg.test_hooks && self.meta(MetaKey::TestHoldRows)?.is_some()) {
            self.flush_index().await;
        }
        self.flush_search().await;
        self.search_forget_due().await;
        // a template still to land that the release does not run takes its
        // next step (publish.rs `seed`); one it runs waits for its first
        // writer, and asks code.storage nothing here
        if let Err(e) = self.seed(seed::Event::Alarm, None).await {
            self.event("template.failed", &e.message, json!({ "code": e.code }));
        }
        // after its seed: an agent's notice waits until its template is in
        // (`Stage::joins_wait`)
        self.flush_joined().await;
        self.flush_asks().await;
        self.drain_deliveries().await;
        if let Err(e) = self.flush_meters(false).await {
            self.event("meter.flush-failed", &e.message, json!({ "code": e.code }));
        }
        // Settles pending mutations that are due; one that fails waits for
        // its own next try and never fails the alarm.
        self.sweep_due().await?;
        self.fire_cron().await?;
        let poll_at: i64 = self.meta(MetaKey::PollAt)?.and_then(|s| s.parse().ok()).unwrap_or(0);
        if poll_at <= js::now_ms() {
            self.trim_audit()?;
            self.trim_runs()?;
            self.trim_writes()?;
            if self.pins_may_lag()? {
                self.poll().await;
            }
            if let Err(e) = self.collect_blobs().await {
                self.event("blobs.collect-failed", &e.message, json!({ "code": e.code }));
            }
            self.reconcile_runs().await;
            if let Err(e) = self.sample_storage(false) {
                self.event("meter.sample-failed", &e.message, json!({ "code": e.code }));
            }
            let quiet = crate::plane::QUIET_PASS_MS.max(self.cfg.poll_interval_ms);
            self.set_meta(MetaKey::PollAt, &(js::now_ms() + quiet).to_string())?;
        }
        if self.cfg.test_hooks {
            self.held_card().await;
        }
        // A run queued while this pass worked starts before a card's shot
        // (a browser's seconds, which an object's next alarm waits for): the
        // shot waits for the next pass, armed at once, which starts the run
        // first (`launch_queued`), for at most CARD_WAIT_MAX_MS of its due.
        if !fragment_core::alarm::card_waits(self.launch_waiting()?, self.card_due_at()?, js::now_ms(), CARD_WAIT_MAX_MS) {
            if let Err(e) = self.drain_card().await {
                self.event("card.drain-failed", &e.message, json!({ "code": e.code }));
            }
        }
        self.schedule().await
    }

    /// Arms the alarm for the earliest due work.
    pub(crate) async fn schedule(&self) -> CellResult<()> {
        self.arm(None, ALARM_SOON_MS).await
    }

    /// Arms the alarm for the earliest due work, or `at` if that is sooner.
    pub(crate) async fn schedule_by(&self, at: i64) -> CellResult<()> {
        self.arm(Some(at), ALARM_SOON_MS).await
    }

    /// What a write leaves for after its answer (`after_answer`): its
    /// records' deliveries, the runs it queued, the alarm for search. Asked
    /// for any number of times before it begins, it runs once.
    pub(crate) fn later(&self) {
        if self.later_asked.replace(true) {
            return;
        }
        // SAFETY: the reasoning of worker-macros' own handlers, which hand
        // the runtime `&'static self` futures: the object is never
        // destroyed while a promise it gave the runtime runs, and
        // `waitUntil` holds this one until it settles.
        let cell: &'static FragmentCell = unsafe { &*(self as *const FragmentCell) };
        self.state.wait_until(cell.after_answer());
    }

    /// After the answer: the delivery outbox drained (a computer's wakes
    /// among it), the alarm armed for queued runs (`arm_launch`) and for a
    /// search cursor a record woke, none of which the answer waits on. Each
    /// is the alarm's too (the outbox's rows and a woken cursor stay due,
    /// queued runs stay queued), so whatever this cuts short or fails is
    /// late, never lost. One line says where it waited, when it did anything.
    async fn after_answer(&self) {
        // a turn of its own: written in the answer's, its writes would join
        // the answer's commit, and the answer would wait on them
        worker::Delay::from(std::time::Duration::ZERO).await;
        // a write from here on asks again: this run may read before it
        self.later_asked.set(false);
        let mut laps = js::Laps::start();
        let searched = self.search_woke.replace(false);
        if searched {
            if let Err(e) = self.schedule().await {
                console_error!("{}", json!({ "event": "search.arm-failed", "code": e.code }));
            }
        }
        laps.lap("search");
        // a row queued, or a record that moved what lists show: the rows
        // go now, not at the alarm's next pass (what this round leaves, and
        // a send that waits for its gap's end, the alarm sends)
        let listed = self.listed_moved.replace(false);
        if listed {
            self.flush_index().await;
            if let Err(e) = self.schedule().await {
                console_error!("{}", json!({ "event": "listed.arm-failed", "code": e.code }));
            }
        }
        laps.lap("listed");
        // side by side: a wake waits on its computer's start, and a launch
        // waits on no wake
        let t0 = js::now_ms();
        let drain = async { (self.drain_deliveries().await, js::now_ms() - t0) };
        let launch = async { (self.arm_launch().await, js::now_ms() - t0) };
        let ((drained, drain_ms), (launched, launch_ms)) = futures_util::future::join(drain, launch).await;
        laps.took("drain", drain_ms);
        laps.took("launch", launch_ms);
        if searched || listed || launched || drained.queued + drained.woken > 0 {
            laps.log("later", json!({ "fragment": self.name().ok(), "listed": listed, "queued": drained.queued, "woken": drained.woken, "armed": launched }));
        }
    }

    /// Arms the alarm for the earliest due work (or `also`), but no sooner
    /// than `min_ms` from now. A busy fragment's next pass comes within the
    /// poll interval: a pass further off is brought in (plane.rs `busy`).
    async fn arm(&self, also: Option<i64>, min_ms: i64) -> CellResult<()> {
        let ended = self.ended_due_at()?;
        let [created_at, poll_at] = self.metas([MetaKey::CreatedAt, MetaKey::PollAt])?;
        if created_at.is_none() {
            // no life: an ended one's cleanup is all that comes due
            if let Some(at) = ended {
                let at = at.max(js::now_ms() + min_ms);
                self.state.storage().set_alarm(ScheduledTime::new(js_sys::Date::new(&JsValue::from_f64(at as f64)))).await?;
            }
            return Ok(());
        }
        let soon = js::now_ms() + self.cfg.poll_interval_ms;
        let mut poll_at: i64 = poll_at.and_then(|s| s.parse().ok()).unwrap_or(soon);
        if poll_at > soon && self.busy()? {
            poll_at = soon;
            self.set_meta(MetaKey::PollAt, &poll_at.to_string())?;
        }
        let outbox = self.rows("SELECT MIN(next_at) AS at FROM index_outbox", vec![])?.first().and_then(|r| r["at"].as_i64());
        let due = [outbox, self.listed_due_at()?, self.search_due_at()?, self.search_forget_due_at()?, self.joined_due_at()?, self.asks_due_at()?, self.runs_due_at()?, self.pending_due_at()?, self.outbox_due_at()?, self.meter_due_at()?, self.card_due_at()?, self.invites_due_at()?, ended, also];

        let now = js::now_ms();
        let at = due.into_iter().flatten().fold(poll_at, i64::min).max(now + min_ms);
        // an alarm still to come that is sooner stays (`alarm::to_set`)
        let Some(at) = fragment_core::alarm::to_set(self.state.storage().get_alarm().await?, at, now, min_ms) else { return Ok(()) };
        self.state.storage().set_alarm(ScheduledTime::new(js_sys::Date::new(&JsValue::from_f64(at as f64)))).await?;
        Ok(())
    }

    /// Closes the change feeds of one principal (a revoked member) or of
    /// every share-link holder (`view`).
    pub(crate) fn close_sockets(&self, tag: &str, reason: &str) {
        for ws in self.state.get_websockets_with_tag(tag) {
            let _ = ws.close(Some(crate::live::ACCESS_ENDED), Some(reason));
        }
    }
}
