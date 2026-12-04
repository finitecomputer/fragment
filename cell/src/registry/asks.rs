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

use fragment_core::registry::asks::{self as rules, Full};
use fragment_core::{mail, npub, registry::said};
use fragment_proto::notice::Notice;
use fragment_proto::{limits, ErrorCode, IdentityKind, Reason};
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};
use worker::*;

use super::calls::{By, Call};
use super::{body, reply, RegistryCell};
use crate::error::{CellError, CellResult};
use crate::js;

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

#[derive(Deserialize)]
struct LifeRow {
    life: String,
}

#[derive(Deserialize)]
struct OwnerRow {
    owner: String,
}

/// How a request is met (`asks_met`).
pub(crate) enum Met<'a> {
    /// An invite went to this email.
    Invited(&'a str),
    /// The life with this npub ended.
    Ended(&'a str),
}

#[derive(Deserialize)]
struct NoticedRow {
    fragment: String,
    requester: String,
    title: String,
    email: Option<String>,
}

impl RegistryCell {
    /// Requests that ran out, dismissed ones past their quiet, and counts
    /// before yesterday, gone.
    fn sweep_asks(&self, now: i64) -> CellResult<()> {
        self.exec(rules::SWEEP_ASKS, vec![SqlStorageValue::Integer(now)])?;
        self.exec(rules::SWEEP_DAYS, vec![SqlStorageValue::Integer(rules::day(now) - 1)])
    }

    /// `/asks/ask`: the request kept against its owner, who is told (their
    /// pages, and a mail while their day allows), unless one is kept
    /// already (asked again, or dismissed a while ago: nothing told). Every
    /// check comes before any write.
    async fn ask_access(&self, b: AskAccess) -> CellResult<Asked> {
        if !fragment_proto::valid_fragment_name(&b.fragment) || !npub::is_identity(&b.life) || !npub::is_identity(&b.owner) || b.title.chars().count() > limits::TITLE_MAX_CHARS {
            return Err(CellError::invalid("a request names a fragment, its life, its owner's identity, and its title"));
        }
        let who = self.by(&b.by)?;
        if who.kind != IdentityKind::Person {
            return Err(CellError::new(ErrorCode::Forbidden, "a person asks for access, on the platform's page: an agent asks its owner"));
        }
        if who.id == b.owner {
            return Err(CellError::new(ErrorCode::Conflict, format!("{} is yours", b.fragment)));
        }
        let owner = self.stored_identity(&b.owner, "a fragment's owner")?;
        if owner.kind != IdentityKind::Person {
            return Err(CellError::host(format!("{} names {} its owner, who is no person", b.fragment, b.owner)));
        }
        let email = self.email_of(&who.id)?.ok_or_else(|| CellError::new(ErrorCode::Forbidden, "sign in with an email to ask for access: its owner sees you by it"))?;
        // an invite to it waits on them (sent while their page was open):
        // nothing kept, no one told, and their page shows them the invite
        if self.waiting_to(&who.id, &b.fragment)?.is_some() {
            return Ok(Asked { again: false, email, invited: true });
        }
        let now = js::now_ms();
        self.sweep_asks(now)?;
        // the name's earlier lives ended: what they were asked goes, their
        // owners told (their ends may never have reached here)
        let earlier = self.rows::<OwnerRow>(rules::EARLIER, vec![b.fragment.as_str().into(), b.life.as_str().into()])?;
        assert!(earlier.len() <= limits::ACCESS_ASKS_PER_FRAGMENT_MAX, "a fragment holds a bounded number of requests");
        let key = || vec![SqlStorageValue::from(b.fragment.as_str()), SqlStorageValue::from(who.id.as_str())];
        if let Some(kept) = self.row::<LifeRow>(rules::KEPT, key())? {
            assert_eq!(kept.life, b.life, "a request of an earlier life went just now");
            // asked again, or dismissed a while ago: its owner is told nothing
            self.tell_owners(earlier).await;
            return Ok(Asked { again: true, email, invited: false });
        }
        let today = SqlStorageValue::Integer(rules::day(now));
        let waiting = self.count(rules::WAITING, vec![b.fragment.as_str().into()])?;
        let asked = self.count(rules::ASKED_ON, vec![who.id.as_str().into(), today.clone()])?;
        let full = match rules::may_keep(waiting, asked) {
            Ok(()) => None,
            Err(Full::Fragment) => Some(CellError::new(ErrorCode::RateLimited, "its owner has many requests waiting: ask again later")),
            Err(Full::Person) => Some(CellError::new(ErrorCode::RateLimited, format!("a person asks for access {} times a day at most: ask again tomorrow", limits::ACCESS_ASKS_DAILY_MAX))),
        };
        if let Some(refused) = full {
            self.tell_owners(earlier).await;
            return Err(refused);
        }
        self.exec(
            rules::KEEP,
            vec![
                b.fragment.as_str().into(),
                who.id.as_str().into(),
                b.life.as_str().into(),
                owner.id.as_str().into(),
                b.title.as_str().into(),
                SqlStorageValue::Integer(now),
                SqlStorageValue::Integer(rules::expires(now)),
            ],
        )?;
        self.exec(rules::COUNT_ASKED, vec![who.id.as_str().into(), today])?;
        self.mail_owner(&owner.id, &email, &b.title, now).await?;
        self.tell_person(&owner.id).await;
        self.tell_owners(earlier).await;
        Ok(Asked { again: false, email, invited: false })
    }

    /// Mails `owner` about a request, while their day allows and they have
    /// an email. Its place in their day is taken before it goes, the check
    /// and the count one statement (`rules::TAKE_MAIL`): two requests at
    /// once never both take the last place, and nothing is written after
    /// the send, so a wipe of the owner meanwhile leaves no row naming
    /// them. The request stands whether its mail went or not (their notice
    /// is the request), so a mail not sent is logged, not refused, and
    /// still counted.
    async fn mail_owner(&self, owner: &str, from: &str, title: &str, now: i64) -> CellResult<()> {
        let Some(to) = self.email_of(owner)? else { return Ok(()) };
        // its answer read, or the request's transaction cannot commit
        // (RETURNING: a statement still in progress)
        let taken = self.rows::<IgnoredAny>(rules::TAKE_MAIL, vec![owner.into(), SqlStorageValue::Integer(rules::day(now)), SqlStorageValue::Integer(i64::from(limits::ACCESS_ASK_MAILS_DAILY_MAX))])?;
        if taken.is_empty() {
            return Ok(());
        }
        let asked = mail::access_asked(&to, from, title, &format!("{}/", self.cfg.platform()));
        if let Err(e) = crate::mail::send(&self.env, self.cfg.mailing(), &asked).await {
            console_error!("{}", serde_json::json!({ "event": "asks.mail-failed", "owner": owner, "code": e.code, "message": e.message }));
        }
        Ok(())
    }

    /// `/asks/dismiss`: its owner's no. It stays, dismissed, a while
    /// (`ACCESS_ASK_QUIET_S`), and is in their notices no more.
    async fn dismiss_ask(&self, b: DismissAsk) -> CellResult<()> {
        let who = self.invitee_by(&b.by, b.acting_for.as_deref())?;
        let now = js::now_ms();
        self.sweep_asks(now)?;
        let key = || vec![b.fragment.as_str().into(), b.requester.as_str().into(), who.id.as_str().into()];
        if self.count(rules::WAITS, key())? == 0 {
            return Err(CellError::new(ErrorCode::NotFound, format!("no request for {} from {} waits on you", b.fragment, b.requester)).because(Reason::Gone));
        }
        let mut binds = vec![SqlStorageValue::Integer(now), SqlStorageValue::Integer(rules::quiet_until(now))];
        binds.extend(key());
        self.exec(rules::DISMISS, binds)?;
        self.tell_person(&who.id).await;
        Ok(())
    }

    /// The requests waiting on `owner`, as their notices say them, the
    /// newest first, at most `ACCESS_ASKS_NOTICED_MAX`. One whose
    /// requester no one signs in as now (wiped meanwhile) is not told.
    pub(super) fn asked_of(&self, owner: &str) -> CellResult<Vec<Notice>> {
        let rows = self.rows::<NoticedRow>(rules::NOTICED, vec![owner.into(), SqlStorageValue::Integer(js::now_ms()), SqlStorageValue::Integer(limits::ACCESS_ASKS_NOTICED_MAX as i64)])?;
        assert!(rows.len() <= limits::ACCESS_ASKS_NOTICED_MAX, "an owner's notices hold a bounded number of requests");
        Ok(rows.into_iter().filter_map(|r| r.email.map(|email| said::access_asked(&r.fragment, &r.requester, &email, &r.title))).collect())
    }

    /// The requests met: `fragment`'s from whoever signs in as an email an
    /// invite went to (registry/invites.rs `invite`), or every one of the
    /// life that ended (`ForgetInvite::life`), never a newer life's; gone,
    /// dismissed ones too, and their owners' pages told.
    pub(super) async fn asks_met(&self, fragment: &str, met: Met<'_>) -> CellResult<()> {
        let owners = match met {
            Met::Invited(email) => self.rows::<OwnerRow>(rules::MET_BY, vec![fragment.into(), email.into()])?,
            Met::Ended(life) => self.rows::<OwnerRow>(rules::ENDED, vec![fragment.into(), life.into()])?,
        };
        assert!(owners.len() <= limits::ACCESS_ASKS_PER_FRAGMENT_MAX, "a fragment holds a bounded number of requests");
        self.tell_owners(owners).await;
        Ok(())
    }

    /// The pages of each owner of `owners` told, once each.
    async fn tell_owners(&self, owners: Vec<OwnerRow>) {
        let mut told: Vec<String> = owners.into_iter().map(|o| o.owner).collect();
        told.sort();
        told.dedup();
        for owner in told {
            self.tell_person(&owner).await;
        }
    }

    /// The registry's routes for requests for access, or `None`.
    pub(super) async fn asks_route(&self, path: &str, bytes: &[u8]) -> Option<CellResult<Response>> {
        Some(match path {
            AskAccess::PATH => reply::<AskAccess>(async { self.ask_access(body(bytes)?).await }.await),
            DismissAsk::PATH => reply::<DismissAsk>(async { self.dismiss_ask(body(bytes)?).await }.await),
            _ => return None,
        })
    }
}
