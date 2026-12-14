//! Invites by email (docs/cloudflare-v1.md, decisions 48 and 63). A
//! fragment shares with an email: the invite waits on it in the fragment
//! (members.rs), and here, kept against the email, which the platform
//! mails a link to its own page: the fragment's sign-in there
//! (`/auth/fragment`), which asks its person to accept it before it opens
//! the fragment (FIN-502). Nobody joins someone else's fragment
//! without their own yes (Paul, 2026-10-22: an invite "shouldn't auto add
//! to their app list"), as nobody joins an org without theirs (offers.rs).
//! Whoever signs in with the email, verified, sees it (`GET /api/invites`:
//! the fragment's title as it was sent, its role, who shared it) and
//! accepts it, which makes them a member there, or declines it, which
//! takes it from the fragment (the fragment's `InviteAnswer`). Signing in
//! never makes a share, nor meets one. The mails a person has sent are
//! capped by the day.

use fragment_proto::{Identity, Role};
use serde::{Deserialize, Serialize};

use super::calls::{By, Call};
use crate::error::CellResult;

/// `POST /invites/waiting`: the invites waiting on the emails the asker (a
/// person, or their agent acting `for` them: `invitee_by`) signs in with.
#[derive(Serialize, Deserialize)]
pub(crate) struct InvitesFor {
    pub by: By,
    pub acting_for: Option<String>,
}

impl Call for InvitesFor {
    const PATH: &'static str = "/invites/waiting";
    type Answer = serde_json::Value;
}

/// `POST /invites/at-site`: the person a session on fragment `fragment`'s
/// origin names (`token`, its cookie's), when an invite to that fragment
/// waits on their emails (`waiting_to`); none when none does, the session
/// is not live, or it is no person's. What that origin's refusal of them
/// shows first instead (auth.rs `refused_by_fragment`, FIN-1092): one
/// call, reading their own invite to this fragment alone, so its answer
/// tells no one of anyone else's.
#[derive(Serialize, Deserialize)]
pub(crate) struct InviteAtSite {
    pub token: String,
    pub fragment: String,
}

impl Call for InviteAtSite {
    const PATH: &'static str = "/invites/at-site";
    type Answer = Option<Identity>;

    fn checked(answer: Option<Identity>) -> CellResult<Option<Identity>> {
        answer.map(super::calls::identity_checked).transpose()
    }
}

/// `POST /invites/notices`: what the registry tells the person `person`
/// (FIN-458, `GET /api/notices`; the router resolved them): each invite
/// waiting on an email of theirs, in words (`fragment_core::registry::said`).
#[derive(Serialize, Deserialize)]
pub(crate) struct NoticesOf {
    pub person: String,
    #[serde(default)]
    pub changelog: Option<String>,
}

/// Internal answer of `Registry::notices_of`: notices whose audience is already
/// resolved (plus `unseated_announcements` when `mine.seat` is `None`, filtered
/// in `notices::route` against the person's actual ledger standing to match `/api/seat`).
#[derive(Serialize, Deserialize)]
pub(crate) struct RegistryNotices {
    pub notices: fragment_proto::notice::NoticeList,
    #[serde(default)]
    pub unseated_announcements: Vec<fragment_proto::notice::Announcement>,
}

impl Call for NoticesOf {
    const PATH: &'static str = "/invites/notices";
    type Answer = RegistryNotices;
}

/// `POST /invites/answer`: the asker's yes (`yes`) or no to `fragment`'s
/// invite waiting on an email of theirs. Answers the role they hold there
/// after a yes, and the life the fragment claimed it in (its npub, which a
/// member's mint after it names: calls.rs `Mint::life`); none after a no;
/// 404 when none waits (taken back,
/// answered, run out). One call for both: the cell's Wasm carries one
/// round trip, not two.
#[derive(Serialize, Deserialize)]
pub(crate) struct AnswerInvite {
    pub by: By,
    pub acting_for: Option<String>,
    pub fragment: String,
    pub yes: bool,
}

/// `AnswerInvite`'s answer.
#[derive(Serialize, Deserialize)]
pub(crate) struct InviteAnswered {
    pub role: Option<Role>,
    pub life: Option<String>,
}

impl Call for AnswerInvite {
    const PATH: &'static str = "/invites/answer";
    type Answer = InviteAnswered;
}

/// `POST /invites/forget`: `fragment`'s owner took back its invite waiting
/// on `email` (members.rs `revoke_invite`), or, `email` none, the fragment
/// ended (ended.rs): forgotten here, and the pages of whoever holds each
/// email told.
#[derive(Serialize, Deserialize)]
pub(crate) struct ForgetInvite {
    pub email: Option<String>,
    pub fragment: String,
    /// The ended life (its npub), whose requests for access go with it
    /// (registry/asks.rs `asks_met`); none, the requests stay.
    #[serde(default)]
    pub life: Option<String>,
}

impl Call for ForgetInvite {
    const PATH: &'static str = "/invites/forget";
    type Answer = ();
}
