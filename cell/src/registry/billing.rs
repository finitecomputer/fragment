//! Paid seats (docs/billing.md, "Stripe"; decisions 51 to 53): what the
//! registry keeps of each org's Stripe customer and subscription, and the
//! seat a Checkout buys its buyer. Stripe holds the payment state; the
//! registry keeps a copy (`orgs`' columns), only ever written from a
//! subscription fetched from Stripe (by the Checkout's return, a webhook,
//! or the daily reconcile), never from an event's own copy of it. An org's
//! customer is written only so, from its subscription: never before a
//! payment.
//!
//! An org is made only once paid (the audit's H1): a person's first
//! Checkout writes nothing but a trial's place, and names in its session
//! the org it will make (`checkout_begin`); its completion makes it, its
//! buyer its admin and its paid seat's holder (`apply_checkout`). Its
//! customer is the one Stripe's Checkout made. Only an admin of their org
//! that pays for nothing (lapsed, or comped and ended) buys again in it, on
//! its own customer. A Checkout paid whose buyer can no longer take its
//! seat (they joined another org meanwhile, left this one, or are being
//! wiped) is canceled at once (seats.rs `queue_cancel`): it seats no one.
//!
//! An org has one subscription. A newer one replaces it only once it has
//! ended (a lapsed org that buys again); an event older than the last one
//! applied changes nothing. A change to whether the org pays queues a plan
//! push for each of its paid seats' holders (orgs.rs). Who pays for it is
//! the buyer whose Checkout made the subscription it has (`org_payers`).

use fragment_core::stripe::Snapshot;
use fragment_proto::org::{OrgView, SeatKind, SetTrialEnd};
use serde::Serialize;

use super::calls::{By, Call};
use super::*;

/// The subscription a call carries, as fetched from Stripe.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SubscriptionCopy {
    pub id: String,
    pub customer: String,
    pub status: String,
    /// Its seat item and quantity, as `orgs.items` has kept them since
    /// seats were sold of two kinds: `[(kind, item, quantity)]`.
    pub items: Vec<(SeatKind, String, u64)>,
    pub period_end: Option<i64>,
    pub trial_end: Option<i64>,
    pub cancel_at_end: bool,
}

impl From<Snapshot> for SubscriptionCopy {
    fn from(s: Snapshot) -> SubscriptionCopy {
        SubscriptionCopy {
            id: s.id,
            customer: s.customer,
            status: s.status.as_str().to_string(),
            items: vec![(SeatKind::SOLD, s.item, s.seats)],
            period_end: s.period_end,
            trial_end: s.trial_end,
            cancel_at_end: s.cancel_at_period_end,
        }
    }
}

/// `POST /billing/checkout`: a person is to buy a seat. The org it buys in
/// (their own that buys again, or the id of the one its payment will
/// make: nothing is made before), and what Stripe needs to sell it.
#[derive(Serialize, Deserialize)]
pub(crate) struct CheckoutBegin {
    pub by: By,
    /// The seat's kind, as asked: only the one sold is.
    pub kind: SeatKind,
    /// A trial code, as typed.
    pub trial: Option<String>,
    /// Until when a trial's place is held: the Checkout's own expiry (ms).
    pub until_ms: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CheckoutPlan {
    pub person: String,
    pub email: String,
    pub org: String,
    pub org_name: String,
    /// The org's own customer, when it buys again; `None`: Checkout makes
    /// one for the buyer's email (a new org's), never another's.
    pub customer: Option<String>,
    pub kind: SeatKind,
    /// The seats it bills from the start: a new org's one, or an org that
    /// buys again's paid seats, the buyer's own included (Stripe's page
    /// shows the whole).
    pub quantity: u64,
    pub trial: Option<super::trials::TrialOffer>,
    /// This Checkout's own part of the trial's held place: taken out if it
    /// never is (`TrialRelease`).
    pub hold: Option<String>,
}

impl Call for CheckoutBegin {
    const PATH: &'static str = "/billing/checkout";
    type Answer = CheckoutPlan;
}

/// `POST /billing/pack`: a credit pack is to be bought by `by`, for
/// themselves (a seat's holder) or for a member of the org they admin who
/// holds a seat. Whose ledger it grants, and what Stripe needs.
#[derive(Serialize, Deserialize)]
pub(crate) struct PackBegin {
    pub by: By,
    pub member: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PackPlan {
    pub buyer: String,
    pub person: String,
    pub email: String,
    pub org: String,
    pub org_name: String,
    pub customer: Option<String>,
}

impl Call for PackBegin {
    const PATH: &'static str = "/billing/pack";
    type Answer = PackPlan;
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Customer {
    pub customer: String,
}

/// `POST /billing/checked-out`: a Checkout that completed, and the
/// subscription it made: its buyer's seat, once by its session.
#[derive(Serialize, Deserialize)]
pub(crate) struct ApplyCheckout {
    pub session: String,
    pub org: String,
    pub person: String,
    pub kind: SeatKind,
    pub subscription: SubscriptionCopy,
    /// The trial code it redeemed.
    #[serde(default)]
    pub trial: Option<String>,
}

impl Call for ApplyCheckout {
    const PATH: &'static str = "/billing/checked-out";
    type Answer = Applied;
}

/// `POST /billing/subscription`: an org's subscription, as fetched; `at`
/// is the event's time (none: a fetch of the platform's own).
#[derive(Serialize, Deserialize)]
pub(crate) struct ApplySubscription {
    pub org: String,
    pub subscription: SubscriptionCopy,
    pub at: Option<i64>,
}

/// `POST /billing/trial-end`: an operator (the router checked them) moves
/// the end of an org's running trial, earlier or later (FIN-898;
/// docs/billing.md, "Trials"). Its subscription is fetched from Stripe and
/// its trial's end set there; the registry's copy is written by the
/// webhook that change sends, as any change of Stripe's is. Answers the
/// org as its operators see it, its trial's end as Stripe answered.
#[derive(Serialize, Deserialize)]
pub(crate) struct TrialEnd {
    pub operator: String,
    pub org: String,
    pub set: SetTrialEnd,
}

impl Call for TrialEnd {
    const PATH: &'static str = "/billing/trial-end";
    type Answer = OrgView;
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Applied {
    pub applied: bool,
    /// A subscription naming an org the registry has no row of (its
    /// Checkout never applied: the router looks it up, else cancels it).
    #[serde(default)]
    pub orphan: bool,
}

impl Call for ApplySubscription {
    const PATH: &'static str = "/billing/subscription";
    type Answer = Applied;
}

/// `POST /billing/orphan`: a live subscription of this deployment's names
/// an org the registry has no row of, and no Checkout of its applies (its
/// completion never reached the platform, and Stripe has none to look
/// up): it is canceled after a grace (`ORPHAN_GRACE_MS`), unless an org
/// takes it meanwhile, so no card pays for an org that is not there.
#[derive(Serialize, Deserialize)]
pub(crate) struct CancelOrphan {
    pub subscription: String,
    pub org: String,
}

impl Call for CancelOrphan {
    const PATH: &'static str = "/billing/orphan";
    type Answer = Applied;
}

/// `POST /billing/customer-of`: the customer of the org a person admins
/// (the portal's).
#[derive(Serialize, Deserialize)]
pub(crate) struct CustomerOf {
    pub by: By,
}

impl Call for CustomerOf {
    const PATH: &'static str = "/billing/customer-of";
    type Answer = Customer;
}
