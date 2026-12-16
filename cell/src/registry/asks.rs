//! Requests for access to a fragment (docs/api.md, Asking for access;
//! FIN-502). Someone signed in who is not in a fragment asks its owner for
//! it, on the platform's page (auth/ask.rs): the router asks the fragment
//! whom it names its owner, and the request is kept here against that
//! owner, who sees it among their notices (`asked_of`) and is mailed about
//! it. Their answer is their own invite to the requester's email (`POST
//! /api/f/{fragment}/invites`, which takes the request away: `asks_met`),
//! or Dismiss (`dismiss`). A request gives the requester nothing: an
//! invite still waits for their yes (decision 63).
//!
//! Bounded, and kept against the life asked of (its npub), as
//! `fragment_core::registry::asks` says: its statements are run here as
//! they are tested there, on the registry's own schema with a clock the
//! test moves (FIN-512). A dismissed request keeps the same person asking
//! again quiet a while; the requester is answered as for any request asked
//! again, and never told it was dismissed.

use serde::{Deserialize, Serialize};

use super::calls::{By, Call};

/// `POST /asks/ask`, the fragment's own (members.rs `ask_access`): `by`
/// (a person signed in, not in it) asks for access to `fragment`, the life
/// of it `life` (its npub), whose owner is `owner` and title `title`. The
/// fragment sends it while that life is its own, so a request never names
/// a life that ended before it was sent.
#[derive(Serialize, Deserialize)]
pub(crate) struct AskAccess {
    pub by: By,
    pub fragment: String,
    pub life: String,
    pub owner: String,
    pub title: String,
}

/// A request kept: whether one was kept already (`again`: nothing is told
/// its owner this time), and the email its owner sees it by; or none kept,
/// as an invite to it waits on their emails (`invited`: its page shows
/// them the invite instead).
#[derive(Serialize, Deserialize)]
pub(crate) struct Asked {
    pub again: bool,
    pub email: String,
    #[serde(default)]
    pub invited: bool,
}

impl Call for AskAccess {
    const PATH: &'static str = "/asks/ask";
    type Answer = Asked;
}

/// `POST /asks/dismiss`: `fragment`'s owner (or their agent, acting `for`
/// them) dismisses `requester`'s request. 404 when none waits on them.
#[derive(Serialize, Deserialize)]
pub(crate) struct DismissAsk {
    pub by: By,
    pub acting_for: Option<String>,
    pub fragment: String,
    pub requester: String,
}

impl Call for DismissAsk {
    const PATH: &'static str = "/asks/dismiss";
    type Answer = ();
}
