//! An app's move to another owner (FIN-222; docs/cloudflare-v1.md,
//! decision 70): a person's app into their org, or an org's app to a
//! person. Its owner offers it (moves.rs, the fragment's), and the offer
//! waits here, kept against the new owner, until whoever speaks for them
//! says yes (that person, or an admin of that org:
//! `fragment_core::permit::speaks_for`), which moves it there, or no. An
//! offerer who speaks for the new owner too moves it in the same act. One
//! offer waits a fragment; its owner takes it back, its new owner
//! declines it, or its life's end forgets it (`ForgetInvite` with no
//! email). The offer grants nothing: the fragment moves only on the yes,
//! from the life and owner it was offered from; while that yes is under
//! way, neither a no, a withdraw nor another offer of it is taken (409).
//! Once it moved, its life's requests for access wait on its new owner.

use fragment_proto::owner::{AppOwner, MoveAnswered, MoveTo, MovesWaiting};
use fragment_proto::FragmentKind;
use serde::{Deserialize, Serialize};

use super::calls::{By, Call};

/// `POST /moves/offer`: `by` (a person, in person: the fragment checked
/// they own it) offers `fragment`'s life `life`, owned by `from` now, to
/// `to`. Answers whom it goes to, and whether it moves now (`by` speaks
/// for them too), or waits for their yes.
#[derive(Serialize, Deserialize)]
pub(crate) struct OfferMove {
    pub by: String,
    pub fragment: String,
    pub life: String,
    pub title: String,
    pub kind: FragmentKind,
    pub connector: bool,
    pub from: String,
    pub to: MoveTo,
}

/// `OfferMove`'s answer: the new owner, as the fragment's `owner` row
/// names it (an npub, or `org:<id>`).
#[derive(Serialize, Deserialize)]
pub(crate) struct Offered {
    pub to: String,
    pub now: bool,
}

impl Call for OfferMove {
    const PATH: &'static str = "/moves/offer";
    type Answer = Offered;
}

/// Before an org can acquire an app, register where to check the owner
/// if the last admin leaves. The fragment holds its move lock throughout.
#[derive(Serialize, Deserialize)]
pub(crate) struct CheckBeforeLeaving {
    pub org: String,
    pub fragment: String,
    pub life: String,
    pub accepted_by: String,
}

impl Call for CheckBeforeLeaving {
    const PATH: &'static str = "/moves/check-before-leaving";
    type Answer = ();
}

/// `POST /moves/answer`: the asker's yes (`yes`) or no to the offer
/// `id` waiting on them, or on the org whose apps they administer.
/// A person, in person. 404 when none waits.
#[derive(Serialize, Deserialize)]
pub(crate) struct AnswerMove {
    pub by: By,
    pub id: String,
    pub yes: bool,
}

impl Call for AnswerMove {
    const PATH: &'static str = "/moves/answer";
    type Answer = MoveAnswered;
}

/// `POST /moves/withdraw`: `fragment`'s owner took back its offer (the
/// fragment checked). Nothing waiting is no fault; one whose yes is under
/// way is 409.
#[derive(Serialize, Deserialize)]
pub(crate) struct WithdrawMove {
    pub fragment: String,
}

impl Call for WithdrawMove {
    const PATH: &'static str = "/moves/withdraw";
    type Answer = ();
}

/// `POST /moves/moved`: `fragment`'s life `life` moved from `from` to
/// `to` at once, its offerer speaking for both (the fragment moved it): a
/// move of it still waiting is spent, and its requests for access wait on
/// its new owner.
#[derive(Serialize, Deserialize)]
pub(crate) struct Moved {
    pub fragment: String,
    pub life: String,
    pub from: String,
    pub to: String,
}

impl Call for Moved {
    const PATH: &'static str = "/moves/moved";
    type Answer = ();
}

/// `POST /moves/owner`: who owns `fragment` (`owner`, its row's name), in
/// words, with the move of its life `life` waiting, if any, and, when
/// `asker` owns it in person and it may be an org's, the org they could
/// move it into.
#[derive(Serialize, Deserialize)]
pub(crate) struct OwnerOf {
    pub fragment: String,
    pub life: String,
    pub owner: String,
    pub asker: Option<String>,
    pub kind: FragmentKind,
    pub connector: bool,
}

impl Call for OwnerOf {
    const PATH: &'static str = "/moves/owner";
    type Answer = AppOwner;
}

/// `POST /moves/waiting`: the moves waiting on `by` (a person), or on the
/// org whose apps they administer.
#[derive(Serialize, Deserialize)]
pub(crate) struct MovesFor {
    pub by: By,
}

impl Call for MovesFor {
    const PATH: &'static str = "/moves/waiting";
    type Answer = MovesWaiting;
}
