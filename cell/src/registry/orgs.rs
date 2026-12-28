//! Orgs and seats (docs/billing.md; docs/cloudflare-v1.md, decisions 51 to
//! 53), in the registry beside the people they name. An org is who pays;
//! its members are rows of `org_members`: an admin, a seat's holder, or
//! both, each a person who said yes (offers.rs `enroll`), or an offer to an
//! email, no one's until whoever holds it accepts it (offers.rs). Signing
//! in attaches nothing. A person is in at most one org (`person` is
//! UNIQUE) and holds at most one seat. An org is made only by a Checkout
//! paid (billing.rs) or an operator's comp (`comp_seat`).
//!
//! The registry is the one writer of a seat holder's plan and seat. A
//! change to a seat queues its holder in `plan_syncs` (one row a person),
//! in the change's own turn; the registry's alarm pushes what
//! `fragment_core::org::desired` says to their ledger (`SetPlan`, then
//! `SetSeat` in its own order, `plan_seq`) and their computer (always-on),
//! one push at a time, each read fresh as it goes, so a late one never
//! undoes a newer change. A push that fails is tried again on the alarm;
//! one queued again meanwhile (`since`) stays queued. A ledger whose seat
//! is at a later order than ours (one an operator's `seat` command set,
//! before it went) refuses ours as stale, naming its own: ours moves past
//! it and the seat is told again, so no push is dropped as done unapplied.
//!
//! Comped seats are an operator's (the router checked who asks). Paid
//! seats, and an org's own admins changing them, come with Stripe.

use fragment_proto::org::{CompSeat, Comped, MySeat, OrgMember, OrgRef, OrgView, SeatKind};
use serde::Serialize;

use super::calls::{Call, By};
use super::*;

// ------------------------------------------------------------- calls

/// Only an org-owned app needs this answer, never a sign-in or a
/// request to a personal app.
#[derive(Serialize, Deserialize)]
pub(crate) struct AppsAdminOf {
    pub person: String,
}

impl Call for AppsAdminOf {
    const PATH: &'static str = "/orgs/apps-admin";
    type Answer = Option<String>;
}

/// `POST /orgs/comp`: an operator (`by`, for the record; the router checked
/// them) comps a seat.
#[derive(Serialize, Deserialize)]
pub(crate) struct CompSeatCall {
    pub by: String,
    pub comp: CompSeat,
}

impl Call for CompSeatCall {
    const PATH: &'static str = "/orgs/comp";
    type Answer = Comped;
}

/// `POST /orgs/comp/kind`: an operator changes a comped seat's kind.
#[derive(Serialize, Deserialize)]
pub(crate) struct CompKind {
    pub by: String,
    pub seat: String,
    pub kind: SeatKind,
}

impl Call for CompKind {
    const PATH: &'static str = "/orgs/comp/kind";
    type Answer = OrgMember;
}

/// `POST /orgs/comp/end`: an operator ends a comp. An admin keeps their
/// place, seatless; anyone else's row goes. Answers the row as it was.
#[derive(Serialize, Deserialize)]
pub(crate) struct EndComp {
    pub by: String,
    pub seat: String,
}

impl Call for EndComp {
    const PATH: &'static str = "/orgs/comp/end";
    type Answer = OrgMember;
}

/// `POST /orgs/mine`: the asker's seat, org, and the seats offered them,
/// and who they are (`GET /api/seat` asks their ledger too).
#[derive(Serialize, Deserialize)]
pub(crate) struct Mine {
    pub by: By,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Mined {
    pub person: String,
    pub mine: MySeat,
    /// An app waits to move into their org (its Withdraw stays offered,
    /// whether or not the org takes apps now: `SeatStatus.cant_move`).
    #[serde(default)]
    pub moves_waiting: bool,
}

impl Call for Mine {
    const PATH: &'static str = "/orgs/mine";
    type Answer = Mined;
}

/// `POST /orgs/sleeps`: a seat's holder lets their always-on computer sleep, or not.
#[derive(Serialize, Deserialize)]
pub(crate) struct Sleeps {
    pub by: By,
    pub sleeps: bool,
}

impl Call for Sleeps {
    const PATH: &'static str = "/orgs/sleeps";
    type Answer = MySeat;
}

/// `POST /orgs/view`: an org, to one of its admins (`org` none: theirs), or
/// to an operator (`by` none: the router checked them; `org` named).
#[derive(Serialize, Deserialize)]
pub(crate) struct OrgOf {
    pub by: Option<By>,
    pub org: Option<String>,
}

impl Call for OrgOf {
    const PATH: &'static str = "/orgs/view";
    type Answer = OrgView;
}

/// `POST /orgs/vault`: the org `person` is in now, whose Vault their agents
/// use beside theirs (FIN-1299; vault.rs `org`), whether they admin it, and
/// which of `named` are none of its people. Asked at each use, never kept.
#[derive(Serialize, Deserialize)]
pub(crate) struct OrgVault {
    pub person: String,
    pub named: Vec<String>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct OrgVaulted {
    pub org: Option<OrgRef>,
    pub admin: bool,
    pub strangers: Vec<String>,
}

impl Call for OrgVault {
    const PATH: &'static str = "/orgs/vault";
    type Answer = OrgVaulted;
}

/// `POST /orgs/sync`: a person's plan is pushed again, if they hold a seat
/// (their computer was just made, and learns whether it stays awake). Its
/// maker answers its failure, so it is asked again (cell/src/orgs.rs).
#[derive(Serialize, Deserialize)]
#[cfg(any(feature = "computer", feature = "registry"))]
pub(crate) struct SyncSeat {
    pub person: String,
}

#[cfg(any(feature = "computer", feature = "registry"))]
impl Call for SyncSeat {
    const PATH: &'static str = "/orgs/sync";
    type Answer = ();
}

// ------------------------------------------------------------- rows
