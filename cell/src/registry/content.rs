//! An org's content governance in the registry (docs/cloudflare-v1.md,
//! decisions 69 to 71; the rules are `fragment_core::governance`): its
//! content admins (`org_content`), the admins' places offered to an email
//! (`org_content_offers`), and its governance log (`org_governance`), apart
//! from its billing's `org_members`: a seat or a billing admin's place
//! gives none of it.
//!
//! Every change is a person's own (an agent acts for no one here), or an
//! operator's recovery of an org with no content admin. Each runs in one
//! `transactionSync` with its log entry (`atomically`): a statement that
//! fails rolls back the whole change, entry and all (the registry otherwise
//! keeps each statement as it runs). A client's request id is kept
//! prefixed by its kind (`offer:<id>`), apart from the platform's own
//! (`answer:`, `withdraw:`, `step-down:`, `wipe:`), and a replay is found
//! by its entry before anything is written. An offer is accepted only
//! while the grounds it was made on hold, and a person stepping down (or
//! wiped) takes their waiting offers with them, made or received.

use fragment_core::governance::Answer;
use fragment_proto::org::{ContentOffer, ContentOffers, ContentPerson, OrgContent, OrgView, PayerNamed, SetInvoiced};
use serde::Serialize;

use super::calls::{By, Call};
use super::*;

/// `POST /content/offer`: a content admin's place offered to `email`, by
/// `by` (an admin; who pays, for the first), or by `operator` (the router
/// checked them; the recovery of an org with none).
#[derive(Serialize, Deserialize)]
pub(crate) struct OfferAdmin {
    pub by: Option<By>,
    pub operator: Option<String>,
    pub org: String,
    pub email: String,
    pub request: String,
}

impl Call for OfferAdmin {
    const PATH: &'static str = "/content/offer";
    type Answer = ContentOffer;
}

/// `POST /content/answer`: the asker answers an offer to an email of theirs.
#[derive(Serialize, Deserialize)]
pub(crate) struct AnswerOffer {
    pub by: By,
    pub org: String,
    pub offer: String,
    pub answer: Answer,
}

impl Call for AnswerOffer {
    const PATH: &'static str = "/content/answer";
    type Answer = ContentOffer;
}

/// `POST /content/withdraw`: one of the org's admins takes back an offer
/// waiting.
#[derive(Serialize, Deserialize)]
pub(crate) struct WithdrawOffer {
    pub by: By,
    pub org: String,
    pub offer: String,
}

impl Call for WithdrawOffer {
    const PATH: &'static str = "/content/withdraw";
    type Answer = ContentOffer;
}

/// `POST /content/offers`: the offers waiting on the asker's emails.
#[derive(Serialize, Deserialize)]
pub(crate) struct OffersToMe {
    pub by: By,
}

impl Call for OffersToMe {
    const PATH: &'static str = "/content/offers";
    type Answer = ContentOffers;
}

/// `POST /content/step-down`: an admin no more (the asker, or another
/// admin they name); still in the org's content. Never its last.
#[derive(Serialize, Deserialize)]
pub(crate) struct StepDown {
    pub by: By,
    pub org: String,
    pub person: String,
}

impl Call for StepDown {
    const PATH: &'static str = "/content/step-down";
    type Answer = ContentPerson;
}

/// `POST /content/payer`: an operator (the router checked them) names the
/// person an org's credit is invoiced to: its governance log's record of
/// who pays, an org paying out of band (Paul, 2026-10-30). It gives them no
/// power of its own.
#[derive(Serialize, Deserialize)]
pub(crate) struct NominatePayer {
    pub operator: String,
    pub org: String,
    pub person: String,
    pub request: String,
}

impl Call for NominatePayer {
    const PATH: &'static str = "/content/payer";
    type Answer = PayerNamed;
}

/// `POST /content/invoiced`: an operator (the router checked them) marks
/// an org paid by invoice, or clears the mark (docs/billing.md, "An org
/// paid by invoice"): its governance log's entry is the one fact of it.
/// Answers the org as its operators see it.
#[derive(Serialize, Deserialize)]
pub(crate) struct MarkInvoiced {
    pub operator: String,
    pub org: String,
    pub set: SetInvoiced,
}

impl Call for MarkInvoiced {
    const PATH: &'static str = "/content/invoiced";
    type Answer = OrgView;
}

/// `POST /content/view`: an org's content, to its content admins or an
/// operator (`by` none: the router checked them), its log before `before`.
#[derive(Serialize, Deserialize)]
pub(crate) struct ContentOf {
    pub by: Option<By>,
    pub org: String,
    pub before: Option<u64>,
}

impl Call for ContentOf {
    const PATH: &'static str = "/content/view";
    type Answer = OrgContent;
}
