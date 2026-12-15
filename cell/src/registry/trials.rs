//! Trials (docs/billing.md, "Trials"; decision 56): our codes on Stripe's
//! trial. An operator makes a code of the seat sold (`seat_always_on`: any
//! other kind is refused), its days (1 to 30), its places (1 to 10,000)
//! and when it stops; a person who never
//! paid redeems it through a Checkout that asks no card, with Stripe's
//! `trial_period_days`. One trial per person, ever.
//!
//! A place is held by a Checkout still open (its use's `expires_at`, the
//! Checkout's own) or by a subscription the use bought; a Checkout never
//! completed frees its place when it expires, so nothing waits on
//! `checkout.session.expired`. A trial's end is Stripe's: it charges a
//! card added in the portal meanwhile (a decline lapses the seat as any
//! seat's, decision 53), or, with none, cancels the subscription, which
//! lapses it.

use fragment_proto::org::{NewTrialCode, SeatKind, TrialCode, TrialCodeChange};
use serde::Serialize;

use super::calls::Call;
use super::*;

/// `POST /trials/new`: an operator's new code (`by`, for the record).
#[derive(Serialize, Deserialize)]
pub(crate) struct TrialNew {
    pub by: String,
    pub code: NewTrialCode,
}

impl Call for TrialNew {
    const PATH: &'static str = "/trials/new";
    type Answer = TrialCode;
}

/// `POST /trials/list`: every code, newest first (their uses counted).
#[derive(Serialize, Deserialize)]
pub(crate) struct TrialList {}

#[derive(Serialize, Deserialize)]
pub(crate) struct TrialCodes {
    pub codes: Vec<TrialCode>,
}

impl Call for TrialList {
    const PATH: &'static str = "/trials/list";
    type Answer = TrialCodes;
}

/// `POST /trials/get`: one code, with its uses.
#[derive(Serialize, Deserialize)]
pub(crate) struct TrialGet {
    pub id: String,
}

impl Call for TrialGet {
    const PATH: &'static str = "/trials/get";
    type Answer = TrialCode;
}

/// `POST /trials/change`: a code changed, compare-and-set on its revision.
#[derive(Serialize, Deserialize)]
pub(crate) struct TrialChange {
    pub by: String,
    pub id: String,
    pub change: TrialCodeChange,
}

impl Call for TrialChange {
    const PATH: &'static str = "/trials/change";
    type Answer = TrialCode;
}

/// A code's offer to a person: the seat it gives, and for how long.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct TrialOffer {
    pub id: String,
    pub kind: SeatKind,
    pub days: u32,
}

/// `POST /trials/release`: a Checkout that never was (Stripe refused it,
/// or it failed before a session existed) takes its own part out of the
/// person's held trial place (`attempt`, `CheckoutPlan::hold`), and the
/// place goes at once if no other Checkout of theirs holds it: one made,
/// maybe open on Stripe's page, or one still under way, keeps it
/// (fragment_core::org::hold_released). Asked again, or of another hold,
/// it changes nothing.
#[derive(Serialize, Deserialize)]
pub(crate) struct TrialRelease {
    pub person: String,
    pub attempt: String,
}

impl Call for TrialRelease {
    const PATH: &'static str = "/trials/release";
    type Answer = ();
}
