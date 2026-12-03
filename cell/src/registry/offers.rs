//! Offers (docs/billing.md, "The model"; the security audit's H1): nobody
//! joins an org, or takes an admin's place in one, without their own yes.
//! An org's admin offers a seat, an admin's place, or both, to an email
//! (seats.rs), one of its own members' too; the row waits on it with no
//! person (`org_members.person` NULL), and a paid seat offered bills from
//! the offer (decision 52). Whoever signs in with that email, verified,
//! sees it (`GET /api/seat`'s `offered`, with its org's name and who
//! offered it), and accepts it while its org pays (an operator's comp
//! stands alone), which makes them its person, or merges it into their own
//! row in that org, or declines it, which removes it. Signing in attaches
//! nothing.
//!
//! One function writes a row's person, `enroll`, and each caller names the
//! yes it acts on (`Yes`): the person's accept; their own Checkout, paid,
//! whose org it makes (billing.rs); or an operator's comp of a person
//! (orgs.rs; operators are trusted). An org's members given a seat need no
//! offer: they are in it by their yes, and leave it by their own (`leave`,
//! or stepping down as its admin).
//!
//! Accepting while in another org is a move, one of the departures `depart`
//! makes (`fragment_core::org::departing`): alone there (offers aside), that
//! org ends with them, its offers withdrawn; else they go, unless they are
//! its last admin while other people are in it, or pay for it while its
//! subscription lives (they cancel it first). Their old seat goes with
//! their old row.

use fragment_proto::org::MySeat;
use serde::Serialize;

use super::calls::{By, Call};
use super::*;

/// `POST /orgs/offers/accept`: the asker accepts an offer to an email of
/// theirs. Answers their seat as it is then; accepted already, the same.
#[derive(Serialize, Deserialize)]
pub(crate) struct AcceptOffer {
    pub by: By,
    pub offer: String,
}

impl Call for AcceptOffer {
    const PATH: &'static str = "/orgs/offers/accept";
    type Answer = MySeat;
}

/// `POST /orgs/offers/decline`: the asker declines an offer to an email of
/// theirs: it goes. One that is none (declined already) is 404.
#[derive(Serialize, Deserialize)]
pub(crate) struct DeclineOffer {
    pub by: By,
    pub offer: String,
}

impl Call for DeclineOffer {
    const PATH: &'static str = "/orgs/offers/decline";
    type Answer = MySeat;
}

/// `POST /orgs/leave`: a seat's holder who is no admin leaves their org.
#[derive(Serialize, Deserialize)]
pub(crate) struct LeaveOrg {
    pub by: By,
}

impl Call for LeaveOrg {
    const PATH: &'static str = "/orgs/leave";
    type Answer = MySeat;
}
