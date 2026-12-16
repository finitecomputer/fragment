//! A fragment's calls from inside the platform as types: each call's
//! route, its body, and its answer, defined once. The other objects, the
//! queues' consumers and the router's levers ask with them
//! (`fragment::call`, or `fragment::pass` for an answer passed on unread),
//! and the fragment decodes the same body and answers the same type
//! (`FragmentCell::called`), so the two ends agree at compile time, as a
//! person's list's calls (principal/calls.rs) and the Registry's do.
//!
//! entry.mjs makes some of them too: a run's Workflow (`Job`) and the app
//! facet's capabilities (`Files`, `Search`), naming the same paths through
//! `routed::InternalRoute`; JavaScript cannot share these types, so the
//! e2e's jobs, files and search sections hold the two ends together.
//!
//! Every call's path is `/call/…`, and it carries `HEADER` (set by
//! `routed::internal_request`), which the router never passes (nor an
//! inbox: `fragment_core::manifest::inbox_header_ok`): a request without it
//! is the router's, and is never decoded as one of these.

use fragment_core::ledger::Metered;
use fragment_core::wipe::LifeLeft;
use fragment_proto::search;
use fragment_proto::{FragmentKind, Identity, IdentityKind, Role, Visibility};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::deliveries::DeliveryKind;

pub(crate) const HEADER: &str = "x-fragment-call";

/// A call to a fragment (`routed::Call`): `PATH` names its route, the
/// implementing type is its body, and `Answer` is what a 200 carries.
pub(crate) use crate::routed::Call;

/// A record relayed through an agent's door (channels.rs `door_checked`),
/// checked by that agent's fragment: posted by its agent `identity`,
/// through the door `door` its owner opened, its `digest` signed (`sig`)
/// by that door's key. 404 when there is no such fragment.
#[derive(Serialize, Deserialize)]
pub(crate) struct DoorCheck {
    pub identity: String,
    pub door: String,
    pub digest: String,
    pub sig: String,
}

impl Call for DoorCheck {
    const PATH: &'static str = "/call/door/check";
    type Answer = ();
}

/// A connector fragment of its owner's (`actor`), bound by them as the
/// agent's door `door` (doors.rs): it is theirs, and an agent, and says so.
#[derive(Serialize, Deserialize)]
pub(crate) struct DoorActor {
    pub owner: String,
    pub door: String,
    pub actor: String,
}

/// The agent's identity, its fragment's own key's.
#[derive(Serialize, Deserialize)]
pub(crate) struct AgentIdentity {
    pub identity: String,
}

impl Call for DoorActor {
    const PATH: &'static str = "/call/door/actor";
    type Answer = AgentIdentity;
}

/// Its face, for whatever names it: an agent shows by its fragment's
/// (share.rs `name_agents`).
#[derive(Serialize, Deserialize)]
pub(crate) struct FaceOf {}

/// Its title, and an agent's picture's address; none for one it has not.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Named {
    pub title: Option<String>,
    pub picture: Option<String>,
}

impl Call for FaceOf {
    const PATH: &'static str = "/call/face";
    type Answer = Named;
}

/// Its life (FIN-678): the identity its agent acts as, else its npub; none
/// where no life holds the name (never made, or ended). What its person's
/// Vault binds a grant to as it is set (vault.rs `lives_now`), so a
/// fragment made again under the name is not granted it.
#[derive(Serialize, Deserialize)]
pub(crate) struct LifeOf {}

impl Call for LifeOf {
    const PATH: &'static str = "/call/life";
    type Answer = Option<String>;
}

/// Checks whether `principal` (or `identity`, when provided) can currently
/// invoke `op` on this fragment (strictly a `query` when `query_only` is true),
/// and if so returns this fragment's current life (`npub`). Answers `None` if
/// the fragment does not exist, `principal` lacks access, or `op` is undeclared
/// (or not a query when `query_only`) — uniform across all failures so granting
/// or adding a schedule guard never acts as an existence oracle for private
/// fragments.
#[derive(Serialize, Deserialize)]
pub(crate) struct TargetCheck {
    pub principal: String,
    pub op: String,
    #[serde(default)]
    pub query_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<Identity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acting_for: Option<String>,
}

impl Call for TargetCheck {
    const PATH: &'static str = "/call/target-check";
    type Answer = Option<String>;
}

/// What an agent member's owner lends it here for someone else's ask
/// (members.rs `lend_here`), asked by that agent's fragment at each use
/// (runs_on.rs `lent_now`): `place` is the key the ask's mandate names, so
/// a fragment made again under its name lends nothing.
/// `asker`, whose ask it is, with `request`, their record that asked (its
/// channel and seq): what their owner allowed once is lent to it alone
/// (owner_ask.rs `lent_once`); none takes nothing allowed once.
#[derive(Serialize, Deserialize)]
pub(crate) struct LendOf {
    pub agent: String,
    pub place: String,
    pub asker: String,
    pub request: Option<(String, i64)>,
}

impl Call for LendOf {
    const PATH: &'static str = "/call/lend";
    type Answer = fragment_proto::Lend;
}

/// What a card asks (owner_ask.rs): `what` as `permit::Ask::what` names it,
/// about `fragment` (a lend's place, with its `key`; a dangerous action's
/// fragment, with its `title`, and a cap's `micros`, none the default).
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Card {
    pub what: String,
    pub fragment: String,
    pub key: Option<String>,
    pub title: Option<String>,
    pub micros: Option<i64>,
}

/// An agent fragment's: a card for `asks` in the chat its asker's newest
/// turn runs in (a lend's: one of theirs that lends it not), else their own
/// newest chat with the agent (`asker` none: a lend's, the one other person
/// whose proven ask is open). Answers the chat it asked in, if any.
#[derive(Serialize, Deserialize)]
pub(crate) struct AskFor {
    pub asker: Option<String>,
    pub asks: String,
    pub card: Card,
}

impl Call for AskFor {
    const PATH: &'static str = "/call/ask";
    type Answer = Option<String>;
}

/// A chat's: the card, in `agent`'s `turn`, posted (or the same one still
/// open kept) while `asks` is in it. Answers whether it is.
#[derive(Serialize, Deserialize)]
pub(crate) struct PostAsk {
    pub agent: String,
    pub asker: String,
    pub asks: String,
    pub turn: String,
    pub card: Card,
}

impl Call for PostAsk {
    const PATH: &'static str = "/call/ask/post";
    type Answer = bool;
}

/// A lend's place: `by`'s Allow once (`always` false) or Always here of
/// `what` (`spend`, `accounts`) for `agent` on `asker`'s ask, answered on
/// its card in another chat. Taken only where `key` is this life's, and
/// `by` is the agent's owner.
#[derive(Serialize, Deserialize)]
pub(crate) struct LendAnswer {
    /// The card that asked (its chat's own key and its seq): what a retry of
    /// its answer writes again is nothing.
    pub ask: String,
    pub agent: String,
    pub asker: String,
    pub key: String,
    pub what: String,
    pub always: bool,
    pub by: String,
}

impl Call for LendAnswer {
    const PATH: &'static str = "/call/ask/lend";
    type Answer = ();
}

/// Its reach, whether its link opens it, and whether it is an agent
/// fragment shared past its owner, for an operator's census (reach.rs).
#[derive(Serialize, Deserialize)]
pub(crate) struct ReachOf {}

#[derive(Serialize, Deserialize)]
pub(crate) struct Reach {
    pub kind: FragmentKind,
    pub reach: bool,
    pub beyond: bool,
    /// An agent fragment shared past its owner and their own agents, as
    /// one from before FIN-544 is (alone.rs); none in an older answer.
    #[serde(default)]
    pub shared: bool,
}

impl Call for ReachOf {
    const PATH: &'static str = "/call/reach";
    type Answer = Reach;
}

/// Who may read it now, and whether its root page is a blessed first page
/// that can be served directly on a framed redemption (auth.rs `frame_target`).
#[derive(Serialize, Deserialize)]
pub(crate) struct FrameTarget {
    pub visibility: Visibility,
    /// True when the fragment runs a blessed template whose `site/index.html`
    /// is owned by the release (`blessed::first_page`).
    #[serde(default)]
    pub direct_page: bool,
}

/// Who may read it now, for a frame's redemption (auth.rs `frame_target`).
#[derive(Serialize, Deserialize)]
pub(crate) struct VisibilityOf {}

impl Call for VisibilityOf {
    const PATH: &'static str = "/call/visibility";
    type Answer = FrameTarget;
}

/// An agent fragment's picture, for `GET /api/identities/<npub>/picture`:
/// its bytes, as the fragment streams them (runs_on.rs `picture`).
#[derive(Serialize, Deserialize)]
pub(crate) struct Picture {}

impl Call for Picture {
    const PATH: &'static str = "/call/picture";
    type Answer = worker::Response;
}

/// `agent`, just made by `person` (members.rs `agent_made`), comes in
/// beside them when they are a member here who is not its owner, at their
/// role. Anything else changes nothing.
#[derive(Serialize, Deserialize)]
pub(crate) struct AgentMade {
    pub person: String,
    pub agent: String,
}

impl Call for AgentMade {
    const PATH: &'static str = "/call/agent-made";
    type Answer = ();
}

/// The turns place `place` (a fragment's name) holds open for agent
/// `agent`, this agent fragment's (runs_on.rs `turns_in`): all of them,
/// one for each asker whose ask of it there is open, as the place's own
/// records say (asks.rs), its `version` of them. Whose ask a turn is is
/// the place's to say, never the agent's computer's (FIN-720). An older
/// version than the one held changes nothing.
#[derive(Serialize, Deserialize)]
pub(crate) struct TurnsIn {
    pub agent: String,
    pub place: String,
    pub version: i64,
    pub turns: Vec<PlaceTurn>,
}

/// One asker's open ask of an agent in its place: the newest of its
/// turns, the place's mandate for it (none for an agent's own words,
/// which nothing proves), until when it holds.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct PlaceTurn {
    pub turn: String,
    pub asker: String,
    pub mandate: Option<String>,
    pub until: i64,
}

impl Call for TurnsIn {
    const PATH: &'static str = "/call/turns-in";
    type Answer = ();
}

/// Agent `identity`, this agent fragment's, was added to `fragment`, its
/// membership made at `at` (runs_on.rs `flush_joined`): when it runs on a
/// computer, its `tasks` say so (once by the membership: a retry posts
/// nothing twice), and that computer is woken.
#[derive(Serialize, Deserialize)]
pub(crate) struct AgentJoined {
    pub identity: String,
    pub fragment: String,
    pub at: i64,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct JoinedAnswer {
    /// Whether it heard: false for an agent that runs on no computer, or
    /// is not this fragment's.
    pub told: bool,
    /// Whether its `tasks` say so: false where it declares none to post to.
    pub posted: bool,
}

impl Call for AgentJoined {
    const PATH: &'static str = "/call/agent-joined";
    type Answer = JoinedAnswer;
}

/// Record `seq` of `channel` in `fragment`, for agent `identity`, this
/// agent fragment's, posted at `at` (ms), from the outbox of a fragment it
/// follows (deliveries.rs `wake`): handed to its host (runs_on.rs
/// `agent_wake`), a computer's guest told which chat has news. Answers
/// whether one took it: none for an agent with no host. 404 for an agent
/// that is not this fragment's (made again since).
#[derive(Serialize, Deserialize)]
pub(crate) struct AgentWake {
    pub identity: String,
    pub fragment: String,
    pub channel: String,
    pub seq: i64,
    pub at: Option<i64>,
}

impl Call for AgentWake {
    const PATH: &'static str = "/call/agent-wake";
    type Answer = bool;
}

/// The invite waiting on `email` here, answered by the person `identity`,
/// who signs in as it, verified (registry/invites.rs): `yes`, they accept
/// it, and their `agents` come in with them (decision 64),
/// at most `AGENTS_PER_OWNER_MAX`; no, they decline it. 404 when none
/// waits. A yes answers the role they hold now, in the life the claim was
/// made in (`Claimed`); a no, none.
#[derive(Serialize, Deserialize)]
pub(crate) struct InviteAnswer {
    pub email: String,
    pub identity: String,
    pub agents: Vec<String>,
    pub yes: bool,
}

/// A yes's claim: the role it left its person with, and the life (its
/// key, runs_on.rs `life_key`) it made them a member of, which their
/// sign-in after it names (fragment_core::site_signin).
#[derive(Serialize, Deserialize)]
pub(crate) struct Claimed {
    pub role: Role,
    pub life: String,
}

impl Call for InviteAnswer {
    const PATH: &'static str = "/call/invite";
    type Answer = Option<Claimed>;
}

/// A wipe's end of a fragment its person `owner` owns (wipe.rs; ended.rs
/// `wipe_owned`): its life ended, its repo with it, and what one pass of
/// its alarm would clean, cleaned now. The lists of `owner` and `agents`
/// are not waited on: the wipe empties them. 403 for someone else's.
#[derive(Serialize, Deserialize)]
pub(crate) struct WipeOwned {
    pub owner: String,
    pub agents: Vec<String>,
}

/// Whether a life ended now, and the ended lives still to clean (`left`;
/// 0: done) with what each has left (`lives`).
#[derive(Serialize, Deserialize)]
pub(crate) struct OwnedEnded {
    pub ended: bool,
    pub left: u64,
    pub lives: Vec<LifeLeft>,
}

impl Call for WipeOwned {
    const PATH: &'static str = "/call/wipe/owned";
    type Answer = OwnedEnded;
}

/// A wipe's leave (wipe.rs; ended.rs `wipe_membership`): the wiped person,
/// or an agent of theirs, leaves this fragment of someone else's, as a
/// member leaves. Answers whether they were a member.
#[derive(Serialize, Deserialize)]
pub(crate) struct WipeMembership {
    pub principal: String,
    pub kind: IdentityKind,
}

impl Call for WipeMembership {
    const PATH: &'static str = "/call/wipe/membership";
    type Answer = bool;
}

/// What the delivery consumer tells a fragment of one of its deliveries
/// (deliveries.rs `delivery_report`).
#[derive(Serialize, Deserialize)]
pub(crate) struct Report {
    pub incarnation: String,
    pub kind: DeliveryKind,
    pub url: String,
    pub sub: Option<i64>,
    pub outcome: Outcome,
    /// The receiver's answer (0: none came).
    pub status: u16,
    pub error: String,
}

#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    /// The receiver dropped the subscription (404 or 410): the fragment drops it too.
    Gone,
    /// The delivery failed for good.
    Failed,
}

impl Call for Report {
    const PATH: &'static str = "/call/delivery/report";
    type Answer = ();
}

/// What the delivery consumer asks a fragment before it sends a record
/// delivery, and before each retry (subscriptions.rs `deliverable`):
/// whether subscription `sub` of its life `incarnation` may still be sent
/// its channel's records.
#[derive(Serialize, Deserialize)]
pub(crate) struct Deliverable {
    pub incarnation: String,
    pub sub: i64,
}

impl Call for Deliverable {
    const PATH: &'static str = "/call/delivery/deliverable";
    type Answer = bool;
}

/// What the meter's consumer tells the fragment its batch `seq` came to
/// (meter.rs `meter_acked`).
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Acked {
    pub seq: i64,
    pub batch: String,
    /// The ledger's answer, or why it never takes the batch (a guest
    /// pays for nothing: their fragments are not billed).
    pub metered: Option<Metered>,
    pub refused: Option<String>,
}

impl Call for Acked {
    const PATH: &'static str = "/call/meter/acked";
    type Answer = ();
}

/// Whose the fragment is, for the model route (models.rs): a call names a
/// fragment its agent `principal` is in.
#[derive(Serialize, Deserialize)]
pub(crate) struct Whose {
    pub principal: String,
}

/// The fragment's owner, and whether the agent naming it is a member.
#[derive(Serialize, Deserialize)]
pub(crate) struct Owned {
    pub owner: String,
    pub member: bool,
}

impl Call for Whose {
    const PATH: &'static str = "/call/whose";
    type Answer = Owned;
}

/// A routine of the platform's for this agent fragment, appended to its own
/// `tasks` once by its `key` (runs_on.rs `move_routine`), as its owner's
/// ask: the finite.computer move's (migrations.rs), naming the chat its Yes
/// named, if any (FIN-702), and an awake hold's reminder (computer
/// object.rs `remind`, FIN-1198), in its owner's home.
#[derive(Serialize, Deserialize)]
pub(crate) struct Routine {
    pub key: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<String>,
}

impl Call for Routine {
    const PATH: &'static str = "/call/move/routine";
    type Answer = ();
}

/// Fleets with levers only (`/api/test/fragment`): a lever on the fragment
/// (ops.rs `test_fragment`), its body the test's.
#[derive(Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct FragmentLever(pub Value);

impl Call for FragmentLever {
    const PATH: &'static str = "/call/test/fragment";
    type Answer = Value;
}

/// Fleets with levers only (`/api/test/keys`): this cell's own sealing,
/// `{op: seal, plaintext}` or `{op: open, sealed}`.
#[derive(Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct KeysLever(pub Value);

impl Call for KeysLever {
    const PATH: &'static str = "/call/test/keys";
    type Answer = Value;
}

/// A run's Workflow (entry.mjs `Job`; jobs.rs) drives it with three calls,
/// each naming the fragment's life it is from (`incarnation`) and the run
/// and attempt it drives: one from an earlier life, or for a run or
/// attempt no longer current, does nothing and is told `{stop: true}`.
///
/// An advance: the job's body re-run in the app facet over the answers of
/// its first `count` steps, up to its next step.
#[derive(Serialize, Deserialize)]
pub(crate) struct JobAdvance {
    pub incarnation: String,
    pub run: i64,
    pub attempt: u32,
    /// Steps taken so far: the cell kept each one's answer.
    pub count: u32,
    /// The last step, when it ran out of retries: its answer is the error
    /// only the Workflow saw.
    #[serde(default)]
    pub failed: Option<FailedStep>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct FailedStep {
    pub index: u32,
    pub kind: String,
    pub error: String,
}

impl Call for JobAdvance {
    const PATH: &'static str = "/call/job/advance";
    /// The next step, or how the run ended.
    type Answer = Value;
}

/// A step, performed and its answer kept: its kind and args decode into a
/// `fragment_core::steps::Step` (a step that does not is the job's failure).
#[derive(Serialize, Deserialize)]
pub(crate) struct JobEffect {
    pub incarnation: String,
    pub run: i64,
    pub attempt: u32,
    pub index: u32,
    pub kind: String,
    pub args: Value,
    /// The Workflow's try of this step, from 1 (its step context's
    /// `attempt`), when it says: a text step's timing reports it.
    #[serde(default, rename = "try")]
    pub tried: Option<u32>,
    /// How many wait-poll cycles the Workflow has slept through for this step
    /// (`job.invoke(..., { wait: true })`).
    #[serde(default)]
    pub waited: u32,
    /// Target run id returned by poll 0 of `job.invoke(..., { wait: true })`,
    /// persisted by the Workflow so subsequent polls read `GET /api/runs/<id>`
    /// directly instead of re-invoking `POST /api/ops/<op>`.
    #[serde(default)]
    pub wait_run: Option<i64>,
}

impl Call for JobEffect {
    const PATH: &'static str = "/call/job/effect";
    /// The step's answer, or `{stop: true}`.
    type Answer = Value;
}

/// The Workflow gave up: the run is held with its `error`.
#[derive(Serialize, Deserialize)]
pub(crate) struct JobFinish {
    pub incarnation: String,
    pub run: i64,
    pub attempt: u32,
    pub error: String,
}

impl Call for JobFinish {
    const PATH: &'static str = "/call/job/finish";
    type Answer = ();
}

/// The app facet's `Files` capability (entry.mjs `Files`; files.rs): a
/// file's bytes at `main`, 404 when there is none.
#[derive(Serialize, Deserialize)]
pub(crate) struct FilesRead {
    pub path: String,
}

impl Call for FilesRead {
    const PATH: &'static str = "/call/files/read";
    type Answer = worker::Response;
}

/// The files at `main` under `prefix`.
#[derive(Serialize, Deserialize)]
pub(crate) struct FilesList {
    pub prefix: String,
}

impl Call for FilesList {
    const PATH: &'static str = "/call/files/list";
    type Answer = Vec<Value>;
}

/// A file at `main`: its size, blob and last commit; none when absent.
#[derive(Serialize, Deserialize)]
pub(crate) struct FilesStat {
    pub path: String,
}

impl Call for FilesStat {
    const PATH: &'static str = "/call/files/stat";
    type Answer = Option<Value>;
}

/// The app facet's `Search` capability (entry.mjs `Search`; searchable.rs):
/// its own index, written and asked with the API's bodies, and answered as
/// the API answers them.
impl Call for search::Upsert {
    const PATH: &'static str = "/call/search/upsert";
    type Answer = worker::Response;
}

impl Call for search::Delete {
    const PATH: &'static str = "/call/search/delete";
    type Answer = worker::Response;
}

impl Call for search::Query {
    const PATH: &'static str = "/call/search/query";
    type Answer = worker::Response;
}

#[derive(Serialize, Deserialize)]
pub(crate) struct SearchStatus {}

impl Call for SearchStatus {
    const PATH: &'static str = "/call/search/status";
    type Answer = worker::Response;
}

/// The capabilities' calls: each is one of the app facet's subrequests
/// (ops.rs `facet_calls_lever`).
pub(crate) const CAPABILITIES: [&str; 7] =
    [FilesRead::PATH, FilesList::PATH, FilesStat::PATH, search::Upsert::PATH, search::Delete::PATH, search::Query::PATH, SearchStatus::PATH];

/// Raw transport data routed by its envelope to one fragment (inbound_email.rs).
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InboundEmailCall {
    pub envelope_from: String,
    pub envelope_to: String,
    pub token: Option<String>,
    pub raw_base64: String,
}

/// Permission to handle mail in a chat, checked by the chat itself.
#[derive(Serialize, Deserialize)]
pub(crate) struct MailChat {
    pub owner: String,
    pub agent: String,
}

impl Call for MailChat {
    const PATH: &'static str = "/call/mail-chat";
    type Answer = bool;
}

/// Outcome of delivery. A brain includes its wiki and ingest run.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InboundEmailReply {
    /// `"received"`, `"ingested"`, `"duplicate"`, `"gmail_confirmation"`, or `"rejected"`.
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reject: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fragment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wiki: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_attachments: Vec<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub gmail_confirmation: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl InboundEmailReply {
    pub(crate) fn rejected(reason: impl Into<String>) -> Self {
        Self {
            status: "rejected".into(),
            reject: Some(reason.into()),
            fragment: None,
            wiki: None,
            run: None,
            external_id: None,
            attachments: Vec::new(),
            skipped_attachments: Vec::new(),
            gmail_confirmation: false,
        }
    }
}

impl Call for InboundEmailCall {
    const PATH: &'static str = "/call/email/inbound";
    type Answer = InboundEmailReply;
}
