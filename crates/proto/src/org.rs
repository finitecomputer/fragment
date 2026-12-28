//! Orgs and seats' public wire types (docs/billing.md; docs/cloudflare-v1.md,
//! decisions 51 to 53): what the shell and the CLI read of a person's seat
//! and their org, and what operators send to comp a seat. The rules are
//! `fragment_core::org`; the registry keeps the rows.

use serde::{Deserialize, Serialize};

use crate::ledger::Plan;

/// A seat's kind: the plan it gives its holder (decision 25).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeatKind {
    /// A computer that sleeps when idle, and $50 of credit a month: an
    /// operator's comp (or a deployment's plan) only, no longer sold
    /// (Paul, 2026-10-15).
    Seat,
    /// $200 a month, the one seat sold: a computer that stays awake,
    /// unless its owner lets it sleep, and $100 of credit a month.
    SeatAlwaysOn,
}

impl SeatKind {
    /// The one kind Stripe sells (Paul, 2026-10-15: "the $200 plan and
    /// the $25 credit pack"), and the kind a buyer who names none buys.
    pub const SOLD: SeatKind = SeatKind::SeatAlwaysOn;

    /// `SOLD`, as serde's default for a body's `kind`.
    pub fn sold() -> SeatKind {
        SeatKind::SOLD
    }

    pub fn plan(self) -> Plan {
        match self {
            SeatKind::Seat => Plan::Seat,
            SeatKind::SeatAlwaysOn => Plan::SeatAlwaysOn,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            SeatKind::Seat => "seat",
            SeatKind::SeatAlwaysOn => "seat_always_on",
        }
    }

    pub fn parse(s: &str) -> Option<SeatKind> {
        match s {
            "seat" => Some(SeatKind::Seat),
            "seat_always_on" => Some(SeatKind::SeatAlwaysOn),
            _ => None,
        }
    }
}

/// An org's name and id, as a seat's holder sees it: the wire's
/// (`owner::OrgRef`), where an app's owner names it too.
pub use crate::owner::OrgRef;

/// A person's own seat (`GET /api/seat`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeatView {
    /// The seat's id in its org.
    pub id: String,
    pub org: OrgRef,
    pub kind: SeatKind,
    /// An operator's, outside Stripe.
    pub comped: bool,
    /// Whether the seat is in good standing (a lapsed one stops agents).
    pub good: bool,
    /// Whether its holder lets their `seat_always_on` computer sleep.
    pub sleeps: bool,
    pub admin: bool,
    /// While its org's subscription is a trial: when it ends (seconds).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trial_ends: Option<i64>,
}

/// An offer to a person: an org named an email of theirs for a seat, an
/// admin's place, or both. Nothing of it is theirs until they accept it
/// (`POST /api/seat/offers/{id}/accept`), which moves them from an org
/// they are in; they may decline it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfferedSeat {
    pub id: String,
    pub org: OrgRef,
    /// The seat offered (`None`: an admin's place alone).
    pub kind: Option<SeatKind>,
    pub admin: bool,
    /// An operator's comp, outside Stripe.
    pub comped: bool,
    /// Who offered it: the email of the person who did (an admin, or an
    /// operator who is a person; `None`: an operator key no one holds, or
    /// someone since gone).
    pub from: Option<String>,
    /// The email of theirs it names.
    pub email: String,
}

/// A person's seat, their org, and the seats offered them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MySeat {
    pub seat: Option<SeatView>,
    /// The org they are in without a seat (an admin who holds none).
    pub org: Option<OrgRef>,
    pub admin: bool,
    /// They pay for their org (their Checkout made its subscription): only
    /// they open its billing (Stripe's portal).
    #[serde(default)]
    pub pays: bool,
    /// No one else is in their org (no other seat, admin or offer), and
    /// no app waits to move into it. A page hides what only an org of
    /// several needs (its keys, moving an app into it).
    #[serde(default)]
    pub alone: bool,
    pub offered: Vec<OfferedSeat>,
    /// Their org pays Finite by invoice (an operator's mark, `Invoiced`):
    /// its seats are comps, and no card pays for it.
    #[serde(default)]
    pub invoiced: bool,
}

/// `GET /api/seat`'s answer: `MySeat`, whether they are a guest
/// (`fragment_core::permit::guest`), and what is sold, for a page to show:
/// none where nothing is (no Stripe: billing off, every seat a comp).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeatStatus {
    #[serde(flatten)]
    pub mine: MySeat,
    pub guest: bool,
    pub offer: Option<Offer>,
    /// Why no app of theirs moves into their org now: it takes none (no
    /// credit of its own: docs/billing.md, An org's own credit), asked as
    /// a move asks it (the cell's `moves::cant_take`). A page offers no
    /// Ownership then. Unset alone in it, or while a move waits into it
    /// (its Withdraw stays offered).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cant_move: Option<String>,
}

/// What is sold (decision 25; `fragment_core::stripe::offer`), in
/// micro-dollars: the one seat's kind, its monthly price and the credit it
/// includes each month, and a credit pack's price.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Offer {
    pub kind: SeatKind,
    pub seat_micros: i64,
    pub included_micros: i64,
    pub pack_micros: i64,
}

/// `PUT /api/seat`: a `seat_always_on` holder lets their computer sleep, or not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetSleeps {
    pub sleeps: bool,
}

/// One of an org's people: an admin, a seat's holder, or both, held by a
/// person (`person`) who accepted it, or offered to an email.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrgMember {
    /// The row's id: a seat is changed or removed by it.
    pub id: String,
    /// `None`: an offer to `email`, until whoever holds it accepts it.
    pub person: Option<String>,
    /// The email it was offered to; a held one shows its holder's latest.
    pub email: String,
    pub admin: bool,
    pub seat: Option<SeatKind>,
    pub comped: bool,
    pub added_at: i64,
}

/// `GET /api/org` (an admin's view; an operator's of any org).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrgView {
    pub id: String,
    pub name: String,
    pub created_at: i64,
    pub members: Vec<OrgMember>,
    /// Who pays: the person whose Checkout made its subscription (`None`:
    /// comped only, never paid, or paid by invoice). Only they step down
    /// as its admin.
    #[serde(default)]
    pub payer: Option<String>,
    /// It pays Finite by invoice (`None`: it does not).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invoiced: Option<Invoiced>,
    /// When its running trial ends, seconds since the epoch (`None`: it is
    /// in no trial).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trial_end: Option<i64>,
}

/// `PUT /api/admin/orgs/{org}/trial`: when an org's running trial ends, an
/// operator's (FIN-898): seconds since the epoch, earlier or later than
/// its end now, at most 90 days from now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetTrialEnd {
    pub trial_end: i64,
}

/// An org's invoiced mark (docs/billing.md, "An org paid by invoice"): an
/// operator's, set while it pays Finite directly, outside Stripe. Its
/// admins' seats are comps while it is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Invoiced {
    /// The seats it prepaid for, held or offered (`None`: no cap).
    pub seats: Option<u64>,
    /// When an operator set it, ms.
    pub at: i64,
}

/// `PUT /api/admin/orgs/{org}/invoiced`: an operator marks an org paid by
/// invoice (`invoiced`, its prepaid `seats` when named), or clears the
/// mark, once by `id`. Clearing it keeps its seats.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetInvoiced {
    pub id: String,
    pub invoiced: bool,
    #[serde(default)]
    pub seats: Option<u64>,
}

/// `POST /api/admin/seats`: an operator comps a seat of `kind` for
/// `email`, in `org` (an existing one), or else in the org its person is
/// in, or else in a new org of one named by the email.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CompSeat {
    pub email: String,
    pub kind: SeatKind,
    #[serde(default)]
    pub org: Option<String>,
    /// When a new comp ends by itself, ms since the epoch (none: it lasts
    /// until ended). A comp held already keeps its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_ms: Option<i64>,
}

/// `PATCH /api/admin/seats/<id>`: a comped seat's new kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetSeatKind {
    pub kind: SeatKind,
}

/// An operator's comp, done: the seat, and the org it is in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Comped {
    pub seat: OrgMember,
    pub org: OrgRef,
    /// Whether this call made the seat (a replay answers the same seat, `false`).
    pub created: bool,
    /// Whether the platform mailed the email its seat (a new comp, on a
    /// deployment that sends mail; a mail that failed is `false`, the seat made).
    #[serde(default)]
    pub mailed: bool,
}

/// A trial code (decision 56), as operators see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrialCode {
    pub id: String,
    /// As shown: `XXXX-XXXX-XXXX-XXXX`.
    pub code: String,
    pub name: String,
    pub kind: SeatKind,
    pub days: u32,
    pub capacity: u64,
    /// After this (ms), it is refused.
    pub expires_at: Option<i64>,
    pub active: bool,
    /// Each change raises it: a change names the one it saw.
    pub revision: u64,
    pub created_at: i64,
    pub created_by: String,
    /// Its uses that bought a subscription, and its Checkouts still open.
    pub subscribed: u64,
    pub open: u64,
    pub uses: Vec<TrialUse>,
}

/// Someone's use of a trial code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrialUse {
    pub person: String,
    pub email: Option<String>,
    pub at: i64,
    /// Its subscription's status, once its Checkout completed.
    pub status: Option<String>,
}

/// `POST /api/admin/trials`: a new code; `code` none, one is made. Its
/// `kind` is the seat sold (`SeatKind::SOLD`) when none is named; the
/// registry refuses any other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewTrialCode {
    pub name: String,
    #[serde(default = "SeatKind::sold")]
    pub kind: SeatKind,
    pub days: u32,
    pub capacity: u64,
    #[serde(default)]
    pub expires_at: Option<i64>,
    #[serde(default)]
    pub code: Option<String>,
}

/// `PATCH /api/admin/trials/<id>`: what changes, if `revision` is still
/// the code's (else 409). Capacity only grows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TrialCodeChange {
    pub revision: u64,
    #[serde(default)]
    pub capacity: Option<u64>,
    #[serde(default)]
    pub active: Option<bool>,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub expires_at: Option<i64>,
}

/// A person as the operators' list shows them (`GET /api/admin/people`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminPerson {
    pub npub: String,
    pub email: Option<String>,
    pub joined_at: i64,
    pub last_sign_in_at: Option<i64>,
    pub org: Option<OrgRef>,
    pub admin: bool,
    pub seat: Option<AdminSeat>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminSeat {
    pub id: String,
    pub kind: SeatKind,
    pub comped: bool,
    pub good: bool,
    /// Whether its holder lets their `seat_always_on` computer sleep (their
    /// choice in Settings, `PUT /api/seat`): why a good always-on seat's
    /// computer is not always on. An older cell's answer has none: false.
    #[serde(default)]
    pub sleeps: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminPeople {
    pub people: Vec<AdminPerson>,
    /// Ask after this for the next page (`None`: the last).
    pub next: Option<String>,
}

/// An org as the operators' list shows it (`GET /api/admin/orgs`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminOrg {
    pub id: String,
    pub name: String,
    pub created_at: i64,
    /// Its subscription's status (`None`: it never paid).
    pub status: Option<String>,
    pub customer: Option<String>,
    pub subscription: Option<String>,
    pub period_end: Option<i64>,
    pub cancel_at_end: bool,
    pub admins: u64,
    pub paid_seats: u64,
    pub comped_seats: u64,
    pub pending: u64,
    /// It pays Finite by invoice (`None`: it does not).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invoiced: Option<Invoiced>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminOrgs {
    pub orgs: Vec<AdminOrg>,
    pub next: Option<String>,
}

/// One push waiting in a queue, tried and failed at least once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Failing {
    /// `plan` (a person's ledger and computer) or `quantity` (an org's
    /// subscription in Stripe).
    pub queue: String,
    pub target: String,
    pub tries: u64,
    pub due: i64,
}

/// Billing's health (`GET /api/admin/health`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminHealth {
    pub orgs_paying: u64,
    pub orgs_lapsed: u64,
    pub seats_paid: u64,
    pub seats_comped: u64,
    pub plan_pushes_queued: u64,
    pub quantity_pushes_queued: u64,
    pub failing: Vec<Failing>,
    /// The newest subscription event applied (Stripe's seconds).
    pub last_event_at: Option<i64>,
    /// The oldest copy of a subscription (ms): the reconcile keeps it
    /// within a day.
    pub oldest_copy_at: Option<i64>,
}

/// The operators' glance (`GET /api/admin/glance`): who joined and signed
/// in, from the registry, and what ran, from the deployment's Workers
/// Logs, read as it is asked (no cache: the page asks again every minute).
/// Never a person's own objects: no number here calls a computer, a
/// fragment or a ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminGlance {
    /// When it was read (ms).
    pub at: i64,
    pub signups: GlanceSignups,
    pub signed_in: GlanceSignedIn,
    /// The newest people, newest first (`fragment_core::glance::NEW_PEOPLE_MAX`).
    pub new_people: Vec<GlancePerson>,
    pub logs: GlanceLogs,
}

/// People made in the last hour, since `dayStart` (the operator's
/// midnight), in the last seven days, and ever.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlanceSignups {
    pub hour: u64,
    pub today: u64,
    pub week: u64,
    pub total: u64,
}

/// People who signed in in the last day and the last seven: a sign-in,
/// not use (a session lasts thirty days).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlanceSignedIn {
    pub day: u64,
    pub week: u64,
}

/// A person who joined, as the glance lists them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlancePerson {
    pub npub: String,
    pub email: Option<String>,
    pub joined_at: i64,
    pub last_sign_in_at: Option<i64>,
    pub seat: Option<AdminSeat>,
    /// When their first agent was made, if one was.
    pub agent_at: Option<i64>,
    /// Their computer's id.
    pub computer: String,
    /// Whether their computer was awake in the last seven days, as the
    /// logs say; none when the logs were not read.
    pub computer_up: Option<bool>,
}

/// What the deployment's Workers Logs say, or why there is nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum GlanceLogs {
    /// No key to read them is bound (`observability_read` in the
    /// deployment's config: docs/secrets.md).
    NotConfigured,
    /// The read failed: why, as Cloudflare or the platform said.
    #[serde(rename_all = "camelCase")]
    Failed { why: String },
    #[serde(rename_all = "camelCase")]
    Read {
        /// When these numbers were read (ms): a read is kept a short while
        /// (`fragment_core::glance::LOGS_FRESH_MS`), so this is how old they
        /// are, which the page shows.
        at: i64,
        /// Why a newer read failed, when these are a kept one standing in
        /// for it (a 429 under the account's query limit).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        why_kept: Option<String>,
        /// Distinct computers whose lines say they are awake: in the last
        /// ten minutes (an awake one logs at least every five), since
        /// `dayStart`, in the last seven days.
        computers_awake_now: u64,
        computers_awake_today: u64,
        computers_awake_week: u64,
        /// Computers whose lines in the last day say they are in trouble,
        /// the most lines first.
        trouble: Vec<GlanceTrouble>,
        /// Why the reasons saves failed (`GlanceTrouble::why`) were not
        /// read, when they were not: the rest stands without them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        why_unread: Option<String>,
    },
}

/// A computer in trouble, as its lines in the last day say.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlanceTrouble {
    pub computer: String,
    pub kind: TroubleKind,
    /// Its lines that said so.
    pub lines: u64,
    /// Whose it is, and their email, when a person's computer.
    pub npub: Option<String>,
    pub email: Option<String>,
    /// For `saves_failing`: the reason its newest failed save gave, and
    /// when, if that line is among the newest read
    /// (`fragment_core::glance::WHYS_READ_MAX`); none for another kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<TroubleWhy>,
}

/// Why a computer's save failed, as its line said: the platform's words,
/// short, with a person's paths left out (`fragment_core::glance::why`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TroubleWhy {
    /// When it was logged (ms).
    pub at: i64,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TroubleKind {
    /// Its starts kept failing: it won't wake until its owner restarts it.
    WontWake,
    /// A save of it failed.
    SavesFailing,
    /// Its disk had less than `fragment_core::computer::ROOM_TOLD_MAX` of
    /// room (docs/computers.md, "Room to restore").
    DiskFilling,
}

/// What an operator did (`GET /api/admin/log`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminLogEntry {
    pub n: u64,
    pub at: i64,
    pub operator: String,
    pub action: String,
    pub target: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminLog {
    pub entries: Vec<AdminLogEntry>,
    /// Ask before this for the next page (`None`: the last).
    pub next: Option<u64>,
}

/// A person in an org's content (decisions 69 to 71), apart from its
/// seats: in by their own yes to an admin's place; one who stepped down is
/// in it still, an admin no more.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentPerson {
    pub person: String,
    /// Their latest sign-in's email.
    pub email: Option<String>,
    pub admin: bool,
    /// When they came in (ms).
    pub since: i64,
}

/// A content admin's place offered to an email: no one's until whoever
/// signs in with it accepts it, while the grounds it was made on hold;
/// answered once, withdrawn, or expired.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentOffer {
    pub id: String,
    pub org: OrgRef,
    pub email: String,
    /// `admin`, `payer` (the org's first) or `operator` (a recovery).
    pub grounds: String,
    /// Who offered it: their email (`None`: an operator key no one holds).
    pub from: Option<String>,
    pub at: i64,
    pub expires_at: i64,
    /// `accepted`, `declined`, `withdrawn` or `expired`; `None` while it
    /// waits.
    pub answer: Option<String>,
}

/// The content admins' places offered to a person's emails
/// (`GET /api/orgs/offers`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContentOffers {
    pub offers: Vec<ContentOffer>,
}

/// One entry of an org's governance log: who did what to whom, under
/// which request id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GovernanceEntry {
    pub seq: u64,
    pub at: i64,
    /// The person who did it (an operator's name for a recovery).
    pub actor: String,
    pub action: String,
    pub subject: Option<String>,
    pub request: String,
    /// What it did, by id (never an email).
    pub detail: serde_json::Value,
}

/// An org's content, to its content admins (`GET /api/orgs/{org}/content`):
/// its people, the admins' places offered and waiting, and its governance
/// log, the newest first, a page at a time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrgContent {
    pub org: OrgRef,
    pub people: Vec<ContentPerson>,
    pub offers: Vec<ContentOffer>,
    pub log: Vec<GovernanceEntry>,
    /// Ask `before` this for the next page (`None`: the last).
    pub next: Option<u64>,
}

/// `POST /api/admin/orgs/{org}/payer`: an operator names the person an
/// org's credit is invoiced to (an email, or an npub), once by `id`: its
/// governance log's record of who pays (orgs pay out of band), which gives
/// them no power of its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NamePayer {
    pub id: String,
    pub person: String,
}

/// An org's payer named (`NamePayer`): who, and the log entry's number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PayerNamed {
    pub org: String,
    pub person: String,
    pub email: Option<String>,
    pub seq: u64,
}

/// `POST /api/orgs/{org}/content-admin-offers`: offer `email` a content
/// admin's place, once by `id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewContentAdmin {
    pub id: String,
    pub email: String,
}

/// One operator-added entry in the deployment's sign-in allowlist
/// (`GET /api/admin/allowlist`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllowlistEntry {
    pub email: String,
    pub added_at: i64,
    pub added_by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// `GET /api/admin/allowlist`: whether this deployment restricts sign-in to an
/// allowlist, the read-only emails from its deploy config, and any guest emails
/// added live by operators.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllowlistView {
    pub restricted: bool,
    pub configured: Vec<String>,
    pub added: Vec<AllowlistEntry>,
}

/// `POST /api/admin/allowlist`: an operator adds a guest email to this
/// deployment's sign-in allowlist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AllowlistAdd {
    pub email: String,
    #[serde(default)]
    pub note: Option<String>,
}

/// `DELETE /api/admin/allowlist?email=...`: result of removing an
/// operator-added email (revoking any active sessions if the email is no
/// longer allowed by deploy config either).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllowlistRemoved {
    pub email: String,
    pub removed: bool,
    pub sessions_revoked: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_round_trip_and_name_their_plans() {
        for k in [SeatKind::Seat, SeatKind::SeatAlwaysOn] {
            assert_eq!(SeatKind::parse(k.as_str()), Some(k));
            assert_eq!(serde_json::to_value(k).unwrap(), serde_json::json!(k.as_str()));
            assert_eq!(serde_json::to_value(k.plan()).unwrap(), serde_json::json!(k.as_str()));
        }
        assert_eq!(SeatKind::parse("guest"), None);
    }

    #[test]
    fn a_trial_code_is_of_the_seat_sold_unless_it_names_another() {
        let none: NewTrialCode = serde_json::from_value(serde_json::json!({ "name": "x", "days": 30, "capacity": 1 })).unwrap();
        assert_eq!((none.kind, SeatKind::SOLD), (SeatKind::SeatAlwaysOn, SeatKind::SeatAlwaysOn));
        let named: NewTrialCode = serde_json::from_value(serde_json::json!({ "name": "x", "kind": "seat", "days": 30, "capacity": 1 })).unwrap();
        assert_eq!(named.kind, SeatKind::Seat, "read as named: the registry refuses it");
    }

    /// Goal: an operator sees a seat's holder's choice to let its computer
    /// sleep, and an older cell's answer, which has none, still reads.
    #[test]
    fn an_admin_seat_says_whether_its_holder_lets_it_sleep() {
        let seat = AdminSeat { id: "mem-0123456789abcdef".into(), kind: SeatKind::SeatAlwaysOn, comped: true, good: true, sleeps: true };
        let v = serde_json::to_value(&seat).unwrap();
        assert_eq!(v, serde_json::json!({ "id": "mem-0123456789abcdef", "kind": "seat_always_on", "comped": true, "good": true, "sleeps": true }));
        assert_eq!(serde_json::from_value::<AdminSeat>(v).unwrap(), seat, "it round-trips");
        let older: AdminSeat = serde_json::from_value(serde_json::json!({ "id": "mem-0123456789abcdef", "kind": "seat_always_on", "comped": true, "good": true })).unwrap();
        assert!(!older.sleeps, "an older cell's seat, saying nothing, is read as not let sleep");
    }

    #[test]
    fn a_comp_refuses_fields_it_does_not_take() {
        let ok: CompSeat = serde_json::from_value(serde_json::json!({ "email": "a@b.c", "kind": "seat" })).unwrap();
        assert_eq!(ok.org, None);
        assert!(serde_json::from_value::<CompSeat>(serde_json::json!({ "email": "a@b.c", "kind": "seat", "paid": true })).is_err());
        assert!(serde_json::from_value::<CompSeat>(serde_json::json!({ "email": "a@b.c", "kind": "guest" })).is_err());
    }
}
