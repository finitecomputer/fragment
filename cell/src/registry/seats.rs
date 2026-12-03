//! An org's admins and their paid seats (docs/billing.md; decisions 51 and
//! 52): while the org pays, an admin offers a seat or an admin's place by
//! email (offers.rs: no one's until they accept it), removes one, and
//! removes admins. One of the org's own members is given a seat at once
//! (they are in it by their yes); an admin's place is power over the org,
//! so even a member's is an offer. A paid seat is the one sold,
//! `seat_always_on` (Paul, 2026-10-15), and bills from its offer: the
//! org's subscription counts every paid seat, held or offered.
//!
//! Who pays (billing.rs `org_payers`: the person whose Checkout made its
//! subscription) is no other admin's to remove, and their seat no other's
//! to take; only they open its billing (the portal renews it, and changes
//! its card); and while its subscription lives they stay: they step down,
//! leave or move only once it has ended (offers.rs `depart`; Alex's rule,
//! Paul's call, 2026-10-18). A handoff is an operator's, by hand. A wiped
//! payer's subscription is canceled, and once that lands the org forgets
//! their customer (`forget_payer`). No card pays for an org its owner no
//! longer manages, and no one else uses its owner's customer.
//!
//! The seats are the registry's; Stripe's item quantity is a copy. A
//! change queues the org in `quantity_syncs`, in the change's own turn, and
//! the registry's alarm pushes what the count read fresh asks
//! (`fragment_core::stripe::push`): its quantity, prorated onto the next
//! invoice, or, no paid seat left, a cancel (`stripe_cancels`, below; a
//! cancel deletes the prorations left pending). Two changes at once never
//! leave Stripe a seat short: the push after both reads both. A push that
//! fails is tried again; a seat change is never undone for it. An org no
//! one is in or offered goes once nothing of it bills (`drop_if_empty`);
//! its Stripe customer is kept.
//!
//! An admin's removal of the org's last paid seat is refused: its
//! subscription is canceled in Stripe's portal, at the period's end. A
//! member's going (leaving, moving, wiped) that leaves none cancels it at
//! once.
//!
//! An org an operator marked invoiced (content.rs `invoiced`; docs/billing.md,
//! "An org paid by invoice") pays Finite directly: while the mark is set,
//! its admins offer and remove seats as a paying org's do, but each is a
//! comp, outside Stripe, within the seats it prepaid for when the mark
//! names them; removing one ends the comp.

use fragment_proto::org::{OrgMember, SeatKind};
use serde::Serialize;

use super::calls::{By, Call};
use super::*;

/// `POST /orgs/seats/add`: an admin offers a paid seat to `email`, of the
/// kind sold (any other is refused); one of the org's members takes it at once.
#[derive(Serialize, Deserialize)]
pub(crate) struct AddSeat {
    pub by: By,
    pub email: String,
    pub kind: SeatKind,
}

/// A seat or admin offered or given: the row, its org's name, whether this
/// call made it, and who made it (their email, for the offer's mail).
#[derive(Serialize, Deserialize)]
pub(crate) struct Added {
    pub member: OrgMember,
    pub org_name: String,
    pub created: bool,
    pub from: Option<String>,
}

impl Call for AddSeat {
    const PATH: &'static str = "/orgs/seats/add";
    type Answer = Added;
}

/// `POST /orgs/seats/remove`: an admin removes a paid seat, held or
/// offered. An admin's own row stays, seatless. Answers the row as it was.
#[derive(Serialize, Deserialize)]
pub(crate) struct RemoveSeat {
    pub by: By,
    pub seat: String,
}

impl Call for RemoveSeat {
    const PATH: &'static str = "/orgs/seats/remove";
    type Answer = OrgMember;
}

/// `POST /orgs/admins/add`: an admin offers someone (by email) an admin's
/// place too; one of the org's members takes it at once.
#[derive(Serialize, Deserialize)]
pub(crate) struct AddAdmin {
    pub by: By,
    pub email: String,
}

impl Call for AddAdmin {
    const PATH: &'static str = "/orgs/admins/add";
    type Answer = Added;
}

/// `POST /orgs/admins/remove`: an admin stops being one (a row with a seat
/// keeps it; one without goes), or an admin's place offered is withdrawn.
/// The org keeps one admin at least, and who pays steps down only themselves.
#[derive(Serialize, Deserialize)]
pub(crate) struct RemoveAdmin {
    pub by: By,
    pub member: String,
}

impl Call for RemoveAdmin {
    const PATH: &'static str = "/orgs/admins/remove";
    type Answer = OrgMember;
}
