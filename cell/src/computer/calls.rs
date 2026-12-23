//! A computer's calls from inside the platform as types (`routed::Call`):
//! each call's route, its body, and its answer, defined once. The other
//! objects, the router's levers and the computer's own egress ask with them
//! (`computer::call`), and the computer decodes the same body and answers
//! the same type (`ComputerCell::route`), so the two ends agree at compile
//! time, as a fragment's calls (fragment/calls.rs) and a person's list's do.
//!
//! Every call's path is `/computer/…`, and it carries `INTERNAL_HEADER`
//! (set by `routed::internal_request`), which the router never passes: a
//! request without it is the owner's API, a port's or a keepalive's, and is
//! never decoded as one of these.
//!
//! entry.mjs reports two of them itself (`Exited`, `Tab`), naming the same
//! paths through `routed::InternalRoute`; JavaScript cannot share these
//! types, so their fields keep its names, and the e2e's computers section
//! holds the two ends together. What reaches a computer's guest (its view,
//! a relay's lease) keeps its JSON, as its bridge reads it.
//!
//! An answer that is a computer's view is `ComputerView`. A caller that
//! reads only a field or two of it reads a narrow type of its own
//! (`routed::call_as`), so no decoder of the whole view comes into the cell.

use std::collections::BTreeMap;

use fragment_core::computer::Wake;
use fragment_core::connection_accounts::Held;
use fragment_proto::computer::{AwakeHeld, AwakeStop, ComputerView, ProviderState};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) use crate::routed::Call;

/// An answer that says only that it was done: `{}`.
#[derive(Serialize, Deserialize)]
pub(crate) struct Done {}

/// An answer that says only that it was done, as entry.mjs's reports and
/// a relay's close have always been answered: `{"ok": true}`.
#[derive(Serialize, Deserialize)]
pub(crate) struct Noted {
    pub ok: bool,
}

/// Its owner's view (the shell, as it opens, through `GET
/// /api/computers/{id}`; the operators' person page; an export; a test
/// fleet's lever): a deploy since its last look is news.
#[derive(Serialize, Deserialize)]
pub(crate) struct View {}

impl Call for View {
    const PATH: &'static str = "/computer/view";
    type Answer = ComputerView;
}

/// Whose a computer is, as its view names it: what an export and a test
/// fleet's lever read of it (`routed::call_as`).
#[derive(Deserialize)]
pub(crate) struct ViewOwner {
    pub owner: String,
}

/// An operator's view of the images it runs (orgs.rs, the person page):
/// the whole references of the one it runs and of the one its next start
/// runs, which a promotion copies (docs/computers.md, "Preview and
/// production"). Its owner's view names their versions alone.
#[derive(Serialize, Deserialize)]
pub(crate) struct References {}

/// `running` is none unless it is awake or going to sleep; `next` is none
/// on the deployment's own image.
#[derive(Serialize, Deserialize)]
pub(crate) struct ImageReferences {
    pub running: Option<String>,
    pub next: Option<String>,
}

impl Call for References {
    const PATH: &'static str = "/computer/references";
    type Answer = ImageReferences;
}

/// A wipe of its owner (wipe.rs; docs/api.md, Operators): marked wiped
/// before anything else, its container destroyed, and its saves and its
/// disk's objects deleted a page at a time. A wiped computer answers it
/// too, and one that refuses its schema.
#[derive(Serialize, Deserialize)]
pub(crate) struct Wipe {}

/// What one call of a wipe did. `more`: objects are left, or put lately
/// (call again, after `settle_ms`).
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Wiped {
    pub destroyed: bool,
    pub records: u64,
    pub objects: u64,
    pub more: bool,
    pub settle_ms: i64,
}

impl Call for Wipe {
    const PATH: &'static str = "/computer/wipe";
    type Answer = Wiped;
}

/// A wipe's look at what a computer still holds (wipe.rs `found`), before
/// and after: a page of its saves' objects and one of its disk's.
#[derive(Serialize, Deserialize)]
pub(crate) struct WipeView {}

impl Call for WipeView {
    const PATH: &'static str = "/computer/wipe-view";
    /// `{wiped, made, phase, saves, backups, more, snapshot, disk,
    /// diskMore}`, read by its wipe a field at a time.
    type Answer = Value;
}

/// The agents it runs, by identity, for its owner's list of their
/// computers (computer.rs `theirs`): none made, or another's, 404.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AgentsRun {
    pub owner: String,
}

/// Its agents' identities, the first added first (at most its
/// `AGENTS_MAX`).
#[derive(Serialize, Deserialize)]
pub(crate) struct Running {
    pub agents: Vec<String>,
}

impl Call for AgentsRun {
    const PATH: &'static str = "/computer/agents";
    type Answer = Running;
}

/// Its owner's export (export.rs) asks for the save it copies: the newest
/// that restores, and the newest set aside beside it.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Export {
    pub owner: String,
    /// When its export began: a disk's save from before it is not its
    /// export's.
    #[serde(default)]
    pub since: Option<i64>,
    /// Whether a disk asleep is woken for its save (its export's last look,
    /// past its wait, wakes nothing, and drops the ask: `Event::ExportDropped`).
    #[serde(default = "woken")]
    pub wake: bool,
}

fn woken() -> bool {
    true
}

impl Call for Export {
    const PATH: &'static str = "/computer/export";
    /// `{save, setAside}`, each a save as its export copies it or null;
    /// `{pending: true}` while a disk's save is under way; with
    /// `unsaved`, why it has none. Kept whole in the export's run, as it
    /// came (export.rs `Comp`).
    type Answer = Value;
}

/// A range of one of that save's records, for the same export.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExportRead {
    pub owner: String,
    pub record: String,
    pub offset: u64,
    pub length: u64,
}

impl Call for ExportRead {
    const PATH: &'static str = "/computer/export-read";
    /// The bytes, as R2 answered them: read by its export as it came.
    type Answer = worker::Response;
}

/// Work for its guest (a record on a subscribed channel, an agent's join:
/// deliveries.rs, runs_on.rs), or another reason it wakes.
#[derive(Serialize, Deserialize)]
pub(crate) struct WakeUp {
    pub why: Wake,
    /// When the record (or the join's notice) that brings it was posted.
    #[serde(default)]
    pub at: Option<i64>,
    /// A record's: the frame its guest's notices socket is sent (`GET
    /// /api/computer/notices`), `{"type":"posted", agent, fragment,
    /// channel, seq}` as the fragment wrote it (deliveries.rs `wake`),
    /// passed on as it is. None from a release before it.
    #[serde(default)]
    pub notice: Option<String>,
}

impl Call for WakeUp {
    const PATH: &'static str = "/computer/wake";
    type Answer = ComputerView;
}

/// Its guest's import read its move's stage (`egress_api`): held while it
/// runs, nothing otherwise (`Event::Worked`).
#[derive(Serialize, Deserialize)]
pub(crate) struct Worked {}

impl Call for Worked {
    const PATH: &'static str = "/computer/worked";
    type Answer = Done;
}

/// What its guest reads of it changed where it is not kept (an agent's
/// `agent.json`, its owner's Vault or connections): its guest is told to
/// read its view again (`ComputerCell::view_changed`). With `connections`,
/// the states it kept of its owner's connections are forgotten first, and
/// read again from where they are kept as its guest reads.
#[derive(Serialize, Deserialize)]
pub(crate) struct ViewChanged {
    #[serde(default)]
    pub connections: bool,
}

impl Call for ViewChanged {
    const PATH: &'static str = "/computer/view-changed";
    type Answer = Done;
}

/// One of its agents asks it to stay awake for a job its turns leave
/// running (FIN-1198; `egress_api`'s `/api/computer/awake`), its ask checked
/// (`awake_ask_refused`): a hold it keeps, or a 409 why not.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Awake {
    pub agent: String,
    pub reason: String,
    pub for_ms: i64,
}

impl Call for Awake {
    const PATH: &'static str = "/computer/awake";
    type Answer = AwakeHeld;
}

/// One of its agents ends its awake hold (`fragment awake --end`), held or
/// not: its owner's Stop's body, naming no hold (one decoder for both).
impl Call for AwakeStop {
    const PATH: &'static str = "/computer/awake-end";
    type Answer = AwakeHeld;
}

/// Its owner's seat, as the registry pushes it (registry/orgs.rs).
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg(any(feature = "computer", feature = "registry"))]
pub(crate) struct AlwaysOn {
    pub on: bool,
}

#[cfg(any(feature = "computer", feature = "registry"))]
impl Call for AlwaysOn {
    const PATH: &'static str = "/computer/always-on";
    type Answer = ComputerView;
}

/// The operators' SimpleX move of one of its agents (simplex_move.rs): its
/// record read (`read`), moved on from step `from` (`set`, with the fields
/// of `record` it keeps, and a `go`'s own `claim`), or forgotten
/// (`forget`).
#[derive(Serialize, Deserialize)]
pub(crate) struct SimplexMoves {
    pub op: String,
    pub agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<Value>,
}

impl Call for SimplexMoves {
    const PATH: &'static str = "/computer/simplex-moves";
    /// Its record as it keeps it, which the move reads a field at a time,
    /// and its bridge's word on its link (`read`).
    type Answer = Value;
}

/// The operators' SimpleX handover or way back at its bridge
/// (simplex_move.rs): no JSON call, its body a stream and its asks
/// headers (`routed::internal_stream`), its bridge's answer passed on.
pub(crate) const SIMPLEX_HAND: &str = "/computer/simplex-hand";

/// An operator's pin (orgs.rs); its owner's is `PUT …/image`.
#[derive(Serialize, Deserialize)]
pub(crate) struct Pin {
    pub image: String,
}

impl Call for Pin {
    const PATH: &'static str = "/computer/pin";
    type Answer = ComputerView;
}

/// An operator's start from a save it keeps (orgs.rs; docs/api.md,
/// Operators): the number of the save, as its view lists it.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StartFrom {
    pub save: u64,
}

impl Call for StartFrom {
    const PATH: &'static str = "/computer/start-from";
    type Answer = ComputerView;
}

/// The agent fragment it runs no more, and, from that fragment's ended
/// life (ended.rs), its agent: only that life's row goes, never one a life
/// made again under the name was assigned.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Unassign {
    pub fragment: String,
    #[serde(default)]
    pub identity: Option<String>,
}

impl Call for Unassign {
    const PATH: &'static str = "/computer/unassign";
    type Answer = ComputerView;
}

/// The placeholders a request of its guest's to `host` carries, each its
/// provider and tag (`egress_swap` planned them): their credentials.
#[derive(Serialize, Deserialize)]
pub(crate) struct Credentials {
    pub host: String,
    pub placeholders: Vec<Asked>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Asked {
    pub provider: String,
    pub tag: String,
    /// A connection's placeholder (`fcx_`), not a key's (`fck_`): a Vault's
    /// secret may share a connection's name (`Catalog::named`).
    #[serde(default)]
    pub connection: bool,
}

/// The agent the placeholders name, its owner and identity, and each
/// credential found.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Found {
    pub agent: String,
    pub owner: String,
    pub identity: String,
    pub secrets: Vec<Secret>,
    /// Whether what it was lent covers its owner's accounts.
    pub accounts: bool,
    /// How long it waited on the agent's fragment for what it may use, and
    /// on its person's Vault for their own keys.
    pub grants_ms: Option<i64>,
    pub own_ms: Option<i64>,
    /// The org its owner is in now, asked beside its grants where a
    /// placeholder is a Vault's (FIN-1299): whose Vault is asked beside
    /// theirs.
    #[serde(default)]
    pub org: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Secret {
    pub provider: String,
    pub tag: String,
    pub connection: bool,
    pub secret: String,
}

impl Call for Credentials {
    const PATH: &'static str = "/computer/credentials";
    type Answer = Found;
}

/// A call on operator keys going now (`egress_swap`): its providers'
/// calls this hour, counted.
#[derive(Serialize, Deserialize)]
pub(crate) struct Called {
    pub providers: Vec<String>,
}

impl Call for Called {
    const PATH: &'static str = "/computer/called";
    type Answer = Done;
}

/// The sign-in `nonce` names, begun here before the move (M16) and back
/// from `provider`, finished (once): its verifier (vault.rs `signed_in`).
#[derive(Serialize, Deserialize)]
pub(crate) struct SignedIn {
    pub provider: String,
    pub nonce: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Verifier {
    pub verifier: String,
}

impl Call for SignedIn {
    const PATH: &'static str = "/computer/signed-in";
    type Answer = Verifier;
}

/// The owner's connections' states, as their own read of them just found
/// (kept for the guest's next read: connections.rs); what it kept before
/// the move goes to their Vault first.
#[derive(Serialize, Deserialize)]
pub(crate) struct OwnKeys {
    #[serde(default)]
    pub connections: Option<BTreeMap<String, ProviderState>>,
    /// With them, the accounts at each connection that takes several.
    #[serde(default)]
    pub accounts: Option<BTreeMap<String, Vec<Held>>>,
}

/// The providers of its owner's own keys it kept before the move (M16)
/// and could not hand to their Vault, still owed.
#[derive(Serialize, Deserialize)]
pub(crate) struct Owed {
    pub providers: Vec<String>,
}

impl Call for OwnKeys {
    const PATH: &'static str = "/computer/own-keys";
    type Answer = Owed;
}

/// A ticket its owner minted for a port (`POST …/ports/{port}/ticket`),
/// redeemed on its origin (`/__ticket`): once, and gone.
#[derive(Serialize, Deserialize)]
pub(crate) struct Redeem {
    pub ticket: String,
}

/// The origin's session the ticket became, the port it was for, and how
/// long its cookie lives.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Redeemed {
    pub session: String,
    pub port: u16,
    pub max_age_s: i64,
}

impl Call for Redeem {
    const PATH: &'static str = "/computer/redeem";
    type Answer = Redeemed;
}

/// Its guest's read of its own view (`GET /api/computer`): its bridge said
/// whether its image does SimpleX.
#[derive(Serialize, Deserialize)]
pub(crate) struct Guest {
    #[serde(default)]
    pub simplex: bool,
    /// A disk's boot's numbers (`DiskFacts`'s), with its first read.
    #[serde(default)]
    pub disk: GuestDisk,
    /// The life a disk start's guest is (its route's: `ComputerEgress::handle`).
    #[serde(default)]
    pub epoch: Option<u64>,
    /// What its guest says of reaching what its agents need (FIN-1108):
    /// its owner is told (`fragment_core::computer::reach`).
    #[serde(default)]
    pub reach: fragment_core::computer::reach::Heard,
}

/// What a disk's boot says its mount did.
#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GuestDisk {
    pub mount_ms: Option<u64>,
    pub misses: Option<u64>,
    pub refetches: Option<u64>,
}

impl Call for Guest {
    const PATH: &'static str = "/computer/guest";
    /// Its guest's view, passed on to it as it came (its bridge reads it).
    type Answer = ComputerView;
}

/// A place for one more XFTP relay of its guest's (fragment_core::relay),
/// or why not: the host it is for, and its port.
#[derive(Serialize, Deserialize)]
pub(crate) struct RelayOpen {
    pub host: String,
    pub port: u16,
}

/// Its lease, and what it may carry: reserved against the day's budget.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Lease {
    pub lease: String,
    pub bytes_max: u64,
    pub ms_max: i64,
}

impl Call for RelayOpen {
    const PATH: &'static str = "/computer/relay-open";
    type Answer = Lease;
}

/// A relay's lease ended, and what it carried.
#[derive(Serialize, Deserialize)]
pub(crate) struct RelayClose {
    pub lease: String,
    pub bytes: u64,
}

impl Call for RelayClose {
    const PATH: &'static str = "/computer/relay-close";
    type Answer = Noted;
}

/// Why a disk's boot found its head would not mount (from its disk's route,
/// cell/fpac.mjs: the life its start handed it, and that head; `blank`, its
/// device was blank: nothing of it ever shipped).
#[derive(Serialize, Deserialize)]
pub(crate) struct DiskUnusable {
    pub epoch: u64,
    pub head: Option<String>,
    pub why: String,
    #[serde(default)]
    pub blank: bool,
    /// its device opened, but its filesystem would not mount
    #[serde(default)]
    pub unmountable: bool,
}

/// Whether it was the life that runs, and so taken.
#[derive(Serialize, Deserialize)]
pub(crate) struct Taken {
    pub taken: bool,
}

impl Call for DiskUnusable {
    const PATH: &'static str = "/computer/disk-unusable";
    type Answer = Taken;
}

/// A head the life `epoch` of its disk posts (cell/fpac.mjs, `POST /head`).
#[derive(Serialize, Deserialize)]
pub(crate) struct DiskHead {
    pub epoch: u64,
    pub line: String,
}

impl Call for DiskHead {
    const PATH: &'static str = "/computer/disk-head";
    /// `{answer}` (`taken`, `same`) or `{refused, status}`, handed to the
    /// disk's route (JavaScript) as it came.
    type Answer = Value;
}

/// The runtime's own report that start `generation`'s container exited
/// (entry.mjs; a test fleet's lever sends it as it does), and `why` when
/// the runtime said (its `monitor()`'s rejection: a start it refused).
#[derive(Serialize, Deserialize)]
pub(crate) struct Exited {
    pub generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

impl Call for Exited {
    const PATH: &'static str = "/computer/exited";
    type Answer = Noted;
}

/// A port tab opened, closed, or used (entry.mjs, `port`; `used`: its page
/// spoke, told `TAB_USED_EVERY_MS` apart at most; on a close, a use not
/// told before it). entry.mjs alone sends it, and the object alone reads
/// it: the cell's build has no use for it.
#[cfg(feature = "computer")]
#[derive(Serialize, Deserialize)]
pub(crate) struct Tab {
    pub open: bool,
    #[serde(default)]
    pub used: bool,
}

#[cfg(feature = "computer")]
impl Call for Tab {
    const PATH: &'static str = "/computer/tab";
    type Answer = Noted;
}

/// A test fleet's lever on it (`POST /api/test/computer`; levers.rs):
/// `times` is `fail-saves`' and `damage-restores`', `on` is `always-on`'s
/// and `hold-saves`', `ms` is `hang-backups`' and `alive-check`'s, `freeze`
/// is `alive-check`'s, `total` and `free` are `disk`'s.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Lever {
    pub op: String,
    #[serde(default)]
    pub times: Option<u32>,
    #[serde(default)]
    pub on: Option<bool>,
    /// `hang-backups`' bound, `alive-check`'s, `slow-tell`'s,
    /// `slow-snapshot`'s and `snapshot-bound`'s.
    #[serde(default)]
    pub ms: Option<u32>,
    /// `alive-check`'s: its start's guest stopped as it starts.
    #[serde(default)]
    pub freeze: Option<bool>,
    /// `legacy-grants`': the agent fragment whose row it reads or writes.
    #[serde(default)]
    pub agent: Option<String>,
    /// `legacy-grants`': the row it makes owed, as step 6 keeps it:
    /// `connections` as stored, `accounts` provider → id. `legacy-uses`':
    /// the month's rows it makes owed, as step 7 keeps them.
    #[serde(default)]
    pub row: Option<Value>,
    /// `legacy-own-key`'s and `legacy-sign-in`'s: an own key's provider.
    #[serde(default)]
    pub provider: Option<String>,
    /// `legacy-own-key`'s: the key it keeps, as a release before the move
    /// kept one.
    #[serde(default)]
    pub key: Option<String>,
    /// `legacy-uses`': the month (`YYYY-MM`) it makes owed.
    #[serde(default)]
    pub month: Option<String>,
    /// `damage`'s: its bridge's path whose next `times` answers through
    /// its port come damaged on their way (FIN-775).
    #[serde(default)]
    pub path: Option<String>,
    /// `disk`'s read: its size and what is free, in bytes, and what its
    /// `/data` restores to (none: a start's read, which keeps the last).
    #[serde(default)]
    pub total: Option<u64>,
    #[serde(default)]
    pub free: Option<u64>,
    #[serde(default)]
    pub data: Option<u64>,
    /// `fail-restore`'s: the number of the save whose restores fail;
    /// `damage-stored`'s: the save whose copy in R2 it damages.
    #[serde(default)]
    pub save: Option<u64>,
    /// `fpac-head`'s: the head its disk takes as its newest, as a life that
    /// posted one that will not open would leave it.
    #[serde(default)]
    pub head: Option<String>,
    /// `fpac-objects`': the life whose objects it lists.
    #[serde(default)]
    pub epoch: Option<u64>,
    /// `fpac-move-fail`'s: the step its next move fails at.
    #[serde(default)]
    pub step: Option<String>,
}

impl Call for Lever {
    const PATH: &'static str = "/computer/test";
    /// What each lever says it did, as a test reads it.
    type Answer = Value;
}
