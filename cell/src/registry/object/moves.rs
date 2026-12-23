//! The Registry's object (registry/object.rs): its part of moves.rs, the
//! moves of apps between owners waiting for their new owner's yes
//! (FIN-222).

use crate::registry::moves::*;
use fragment_core::owner::{self, Owner};
use fragment_core::registry::asks;
use fragment_core::{mail, npub, permit, registry::said};
use fragment_proto::notice::Notice;
use fragment_proto::owner::{AppOwner, MoveAnswered, MoveTo, MoveWaiting, MovesWaiting, Moving, OwnerRef};
use fragment_proto::{limits, ErrorCode, IdentityKind, Reason};
use futures_util::future::join_all;
use serde::Deserialize;
use worker::*;
use super::calls::Call;
use super::{body, reply, RegistryCell};
use crate::error::{CellError, CellResult};
use crate::fragment::calls::ApplyMove;
use crate::js;

/// A place to ask about an app, never proof that an org owns it.
#[derive(Deserialize)]
struct AppCheck {
    id: i64,
    fragment: String,
}

/// `moves_waiting`, read whole.
#[derive(Deserialize)]
struct MoveRow {
    id: String,
    fragment: String,
    life: String,
    title: String,
    from_owner: String,
    to_owner: String,
    offered_by: String,
    offered_at: i64,
}

const MOVE_COLUMNS: &str = "id, fragment, life, title, from_owner, to_owner, offered_by, offered_at";

#[derive(Deserialize)]
struct PersonRow {
    person: String,
}

fn gone() -> CellError {
    CellError::new(ErrorCode::NotFound, "This offer is no longer available.").because(Reason::Gone)
}

fn answering() -> CellError {
    CellError::new(ErrorCode::Conflict, "This move is being accepted right now. Try again in a moment.")
}

/// A move's yes under way (`RegistryCell::answering`), let go however
/// its answer ends.
struct Answering<'a> {
    held: &'a std::cell::RefCell<std::collections::BTreeSet<String>>,
    fragment: String,
}

impl Drop for Answering<'_> {
    fn drop(&mut self) {
        self.held.borrow_mut().remove(&self.fragment);
    }
}

impl RegistryCell {
    /// An owner as a page names it (an org by its name, a person by their
    /// email), from its `owner` row's name.
    fn owner_ref(&self, owner: &str) -> CellResult<OwnerRef> {
        match Owner::parse(owner) {
            Some(Owner::Org(id)) => Ok(OwnerRef::Org { name: self.org_row(&id)?.map(|o| o.name), id }),
            Some(Owner::Person(id)) => Ok(OwnerRef::Person { email: self.email_of(&id)?, id: npub::display(&id) }),
            None => Err(CellError::host(format!("an owner named {owner:?}"))),
        }
    }

    /// The move of `fragment` waiting, if any.
    fn move_of(&self, fragment: &str) -> CellResult<Option<MoveRow>> {
        self.row(&format!("SELECT {MOVE_COLUMNS} FROM moves_waiting WHERE fragment = ?"), vec![fragment.into()])
    }

    /// The people who speak for `owner`: that person, or the admins of
    /// that org (at most `SEATS_PER_ORG_MAX`), each of whose pages a
    /// change to a move waiting on it tells.
    pub(super) fn speakers(&self, owner: &str) -> CellResult<Vec<String>> {
        Ok(match Owner::parse(owner) {
            Some(Owner::Person(id)) => vec![id],
            Some(Owner::Org(org)) => self
                .rows::<PersonRow>(
                    "SELECT person FROM org_members WHERE org = ? AND admin != 0 AND person IS NOT NULL LIMIT ?",
                    vec![org.as_str().into(), SqlStorageValue::Integer(fragment_core::org::SEATS_PER_ORG_MAX as i64)],
                )?
                .into_iter()
                .map(|r| r.person)
                .collect(),
            None => vec![],
        })
    }

    /// The pages of whoever a move concerns told: its offerer, and whoever
    /// speaks for its new owner.
    async fn tell_move(&self, row: &MoveRow) {
        let mut people = self.speakers(&row.to_owner).unwrap_or_default();
        people.push(row.offered_by.clone());
        people.sort();
        people.dedup();
        join_all(people.iter().map(|p| self.tell_person(p))).await;
    }

    /// Both offering and accepting use the same current membership.
    fn can_offer(&self, from: &Owner, to: &Owner, by: &str) -> CellResult<(bool, bool)> {
        let place = self.member_of(by)?;
        let admin_of = place.as_ref().and_then(super::orgs::MemberRow::apps_admin);
        let allowed = permit::may_offer_app(from, to, by, place.as_ref().map(|m| m.org.as_str()), admin_of);
        Ok((allowed, permit::speaks_for(to, by, admin_of)))
    }

    /// `/moves/offer`: who it goes to, decided here, where the orgs and
    /// the emails are: the offerer's own org, or (an org's app) the person
    /// signing in with that email. Moved now when the offerer speaks for
    /// the new owner too; else kept for their yes, and their pages told.
    /// One offer waits a fragment: another is taken back first (409).
    async fn offer_move(&self, b: OfferMove) -> CellResult<Offered> {
        if !fragment_proto::valid_fragment_name(&b.fragment) || !npub::is_identity(&b.life) || b.title.chars().count() > limits::TITLE_MAX_CHARS {
            return Err(CellError::invalid("a move names a fragment, its life, and its title"));
        }
        let who = self.by(&super::calls::By::Identity(b.by.clone()))?;
        if who.kind != IdentityKind::Person {
            return Err(CellError::new(ErrorCode::Forbidden, "a person moves an app, in person: an agent does not"));
        }
        if self.answering.borrow().contains(&b.fragment) {
            return Err(answering());
        }
        let from = Owner::parse(&b.from).ok_or_else(|| CellError::host(format!("{} names its owner {:?}", b.fragment, b.from)))?;
        let to = match &b.to {
            MoveTo::Org { id } => Owner::Org(id.clone()),
            MoveTo::Person { email } => {
                let email = email.trim().to_ascii_lowercase();
                if !mail::valid_address(&email) {
                    return Err(CellError::invalid(format!("{email} isn't an email address.")));
                }
                let person = self
                    .person_by_email(&email)?
                    .ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("No one signs in as {email} yet. Once they have, give it to them.")))?;
                Owner::Person(person)
            }
        };
        let (allowed, now) = self.can_offer(&from, &to, &who.id)?;
        if !allowed {
            return Err(CellError::new(ErrorCode::Forbidden, "You can only move apps between you and your org."));
        }
        owner::may_move(&from, &to, b.kind, b.connector).map_err(|why| CellError::invalid(why.message()))?;
        let to_name = to.name();
        if now {
            return Ok(Offered { to: to_name, now: true });
        }
        if let Some(waiting) = self.move_of(&b.fragment)? {
            if waiting.life == b.life {
                let shown = self.owner_ref(&waiting.to_owner)?;
                return Err(CellError::new(ErrorCode::Conflict, format!("A move of this app to {} is waiting already. Withdraw it first.", shown.shown())));
            }
            // an earlier life's, its end not heard here: spent
            self.exec("DELETE FROM moves_waiting WHERE fragment = ?", vec![b.fragment.as_str().into()])?;
        }
        if self.count("SELECT COUNT(*) AS n FROM moves_waiting WHERE to_owner = ?", vec![to_name.as_str().into()])? >= limits::MOVES_WAITING_MAX as u64 {
            return Err(CellError::new(ErrorCode::RateLimited, format!("{} apps wait on their answer already. Try again once they have answered some.", limits::MOVES_WAITING_MAX)));
        }
        let row = MoveRow {
            id: super::orgs::fresh_id("move-"),
            fragment: b.fragment,
            life: b.life,
            title: b.title,
            from_owner: b.from,
            to_owner: to_name.clone(),
            offered_by: who.id,
            offered_at: js::now_ms(),
        };
        self.exec(
            &format!("INSERT INTO moves_waiting ({MOVE_COLUMNS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?)"),
            vec![
                row.id.as_str().into(),
                row.fragment.as_str().into(),
                row.life.as_str().into(),
                row.title.as_str().into(),
                row.from_owner.as_str().into(),
                row.to_owner.as_str().into(),
                row.offered_by.as_str().into(),
                SqlStorageValue::Integer(row.offered_at),
            ],
        )?;
        self.tell_move(&row).await;
        Ok(Offered { to: to_name, now: false })
    }

    /// The asker's yes or no to a move waiting on them, or on the org
    /// whose apps they administer: a person, in person. A yes moves it (the
    /// fragment's `ApplyMove`, from the life and owner it was offered
    /// from); one it cannot make now (the new owner's ledger refused, or
    /// the fragment did not answer) waits still, its refusal answered. One
    /// whose life ended, or whose owner changed, is spent: forgotten, 404.
    async fn answer_move(&self, b: AnswerMove) -> CellResult<MoveAnswered> {
        let who = self.by(&b.by)?;
        if who.kind != IdentityKind::Person {
            return Err(CellError::new(ErrorCode::Forbidden, "a person answers a move, in person: an agent does not"));
        }
        let row = self.row::<MoveRow>(&format!("SELECT {MOVE_COLUMNS} FROM moves_waiting WHERE id = ?"), vec![b.id.as_str().into()])?.ok_or_else(gone)?;
        let to = Owner::parse(&row.to_owner).ok_or_else(|| CellError::host(format!("a move of {} names {:?}", row.fragment, row.to_owner)))?;
        // one waiting on someone else is none of theirs to see
        if !permit::speaks_for(&to, &who.id, self.apps_admin_of(&who.id)?.as_deref()) {
            return Err(gone());
        }
        // another's yes to it under way decides it: no second answer
        if self.answering.borrow().contains(&row.fragment) {
            return Err(answering());
        }
        let forget = || self.exec("DELETE FROM moves_waiting WHERE id = ?", vec![row.id.as_str().into()]);
        if !b.yes {
            forget()?;
            self.tell_move(&row).await;
            return Ok(MoveAnswered { fragment: row.fragment, owner: None });
        }
        // Re-read the offerer's place in the same turn that takes the yes.
        let from = Owner::parse(&row.from_owner).ok_or_else(|| CellError::host("a move has no owner"))?;
        let (allowed, _) = self.can_offer(&from, &to, &row.offered_by)?;
        if !allowed {
            forget()?;
            self.tell_move(&row).await;
            return Err(gone());
        }
        // held from here to its end, so its offer stands while it moves
        self.answering.borrow_mut().insert(row.fragment.clone());
        let _held = Answering { held: &self.answering, fragment: row.fragment.clone() };
        let apply = ApplyMove { life: row.life.clone(), from: row.from_owner.clone(), to: row.to_owner.clone(), mover: row.offered_by.clone(), accepted_by: who.id };
        match crate::fragment::call(&self.env, &row.fragment, &apply).await {
            Ok(()) => {}
            Err(e) if matches!(e.code, ErrorCode::NotFound | ErrorCode::Conflict) => {
                forget()?;
                self.tell_move(&row).await;
                return Err(CellError::new(ErrorCode::NotFound, format!("the move of {} is spent: {}", row.fragment, e.message)).because(Reason::Gone));
            }
            Err(e) => return Err(e),
        }
        self.moved_here(&Moved { fragment: row.fragment.clone(), life: row.life.clone(), from: row.from_owner.clone(), to: row.to_owner.clone() }).await?;
        Ok(MoveAnswered { owner: Some(self.owner_ref(&row.to_owner)?), fragment: row.fragment })
    }

    /// Its owner took its offer back: forgotten, and whoever it concerned
    /// told. One whose yes is under way is 409: it may be moving.
    async fn withdraw_move(&self, b: WithdrawMove) -> CellResult<()> {
        if self.answering.borrow().contains(&b.fragment) {
            return Err(answering());
        }
        if let Some(row) = self.move_of(&b.fragment)? {
            self.exec("DELETE FROM moves_waiting WHERE fragment = ?", vec![b.fragment.as_str().into()])?;
            self.tell_move(&row).await;
        }
        Ok(())
    }

    /// It moved (a yes here, or the fragment's own move at once,
    /// `Moved`): a move of that life still waiting from its old owner is
    /// spent (one its new owner offered since stays); that life's requests
    /// for access wait on its new owner, one from whoever speaks for that
    /// owner met; and whoever any of it concerns told.
    async fn moved_here(&self, b: &Moved) -> CellResult<()> {
        // Retire a check after a handoff. A failed cleanup costs a
        // fresh read at departure, never a lost check for a later move.
        if let Some(Owner::Org(org)) = Owner::parse(&b.from) {
            if let Ok(Some(check)) = self.row::<AppCheck>(
                "SELECT id, fragment FROM org_app_checks WHERE org = ? AND fragment = ? AND life = ?",
                vec![org.as_str().into(), b.fragment.as_str().into(), b.life.as_str().into()],
            ) {
                let _ = self.still_owns(&b.from, check).await;
            }
        }
        let mut told = Vec::new();
        if let Some(row) = self.move_of(&b.fragment)?.filter(|m| m.life == b.life && m.from_owner == b.from) {
            self.exec("DELETE FROM moves_waiting WHERE fragment = ? AND life = ? AND from_owner = ?", vec![b.fragment.as_str().into(), b.life.as_str().into(), b.from.as_str().into()])?;
            told.extend(self.speakers(&row.to_owner)?);
            told.push(row.offered_by);
        }
        self.exec(asks::MOVED, vec![b.fragment.as_str().into(), b.life.as_str().into(), b.to.as_str().into()])?;
        let owners = self.speakers(&b.to)?;
        for person in &owners {
            self.exec(asks::MET_AS_OWNER, vec![b.fragment.as_str().into(), b.life.as_str().into(), person.as_str().into()])?;
        }
        told.extend(owners);
        told.extend(self.speakers(&b.from)?);
        told.sort();
        told.dedup();
        join_all(told.iter().map(|p| self.tell_person(p))).await;
        Ok(())
    }

    /// The fragment's life `life` ended (invites.rs `forget_invite`): its
    /// move forgotten, never a newer life's; none named, whichever waits.
    /// Its end decides it, a yes under way or not (that one's `ApplyMove`
    /// finds it gone).
    pub(super) async fn moves_ended(&self, fragment: &str, life: Option<&str>) -> CellResult<()> {
        if let Some(life) = life {
            self.exec("DELETE FROM org_app_checks WHERE fragment = ? AND life = ?", vec![fragment.into(), life.into()])?;
        }
        let Some(row) = self.move_of(fragment)?.filter(|m| life.is_none_or(|l| l == m.life)) else { return Ok(()) };
        self.exec("DELETE FROM moves_waiting WHERE fragment = ? AND life = ?", vec![fragment.into(), row.life.as_str().into()])?;
        self.tell_move(&row).await;
        Ok(())
    }

    /// Register the question, never an answer. Give a later move a
    /// fresh id so a concurrent negative answer cannot erase its check.
    fn check_before_leaving(&self, b: CheckBeforeLeaving) -> CellResult<()> {
        let admin = self.apps_admin_of(&b.accepted_by)?;
        if !permit::administers(&Owner::Org(b.org.clone()), admin.as_deref()) {
            return Err(CellError::new(ErrorCode::Conflict, "An admin must accept this app."));
        }
        self.exec(
            "INSERT OR REPLACE INTO org_app_checks (org, fragment, life) VALUES (?, ?, ?)",
            vec![b.org.into(), b.fragment.into(), b.life.into()],
        )
    }

    /// Ask the fragment itself. A newer reservation has a different id.
    async fn still_owns(&self, owner: &str, check: AppCheck) -> CellResult<bool> {
        let current = crate::fragment::call(&self.env, &check.fragment, &crate::fragment::calls::CurrentOwner {}).await?;
        if current.as_deref() == Some(owner) {
            return Ok(true);
        }
        self.exec("DELETE FROM org_app_checks WHERE id = ?", vec![SqlStorageValue::Integer(check.id)])?;
        Ok(false)
    }

    /// Fail closed on an unreadable owner. A stale check can survive a
    /// failed handoff or a dropped reply. Bound cleanup per request.
    pub(super) async fn org_has_apps(&self, org: &str) -> CellResult<bool> {
        let owner = Owner::Org(org.to_owned()).name();
        for _ in 0..limits::MOVES_WAITING_MAX {
            let Some(check) = self.row::<AppCheck>("SELECT id, fragment FROM org_app_checks WHERE org = ? LIMIT 1", vec![org.into()])? else {
                return Ok(false);
            };
            if self.still_owns(&owner, check).await? {
                return Ok(true);
            }
        }
        Err(CellError::new(ErrorCode::Conflict, "We’re still checking your org’s apps. Try again."))
    }

    /// Who owns it, in words, with its move waiting, and the org its
    /// owner, asking in person, could move it into (none when they are
    /// alone in it: `alone_in_org`).
    fn owner_of(&self, b: OwnerOf) -> CellResult<AppOwner> {
        let owner = self.owner_ref(&b.owner)?;
        let moving = match self.move_of(&b.fragment)?.filter(|m| m.life == b.life) {
            Some(m) => Some(Moving { to: self.owner_ref(&m.to_owner)?, by: npub::display(&m.offered_by), at: m.offered_at }),
            None => None,
        };
        let theirs = match (Owner::parse(&b.owner), b.asker.as_deref()) {
            (Some(Owner::Person(p)), Some(asker)) => fragment_core::permit::owner_is(asker, &p),
            _ => false,
        };
        let your_org = match (theirs && owner::org_may_own(b.kind, b.connector).is_ok(), b.asker.as_deref()) {
            // an org of one is not somewhere else to put it
            (true, Some(asker)) => match self.member_of(asker)? {
                Some(m) if !self.alone_in_org(&m)? => self.org_row(&m.org)?.map(|o| o.reference()),
                _ => None,
            },
            _ => None,
        };
        Ok(AppOwner { owner, moving, your_org, cant_move: None })
    }

    /// The moves waiting on `person`, or on the org whose apps they
    /// administer, the newest first: at most `MOVES_WAITING_MAX` each.
    fn moves_on(&self, person: &str) -> CellResult<Vec<MoveRow>> {
        let org = self.apps_admin_of(person)?.map(|o| Owner::Org(o).name());
        let rows = self.rows::<MoveRow>(
            &format!("SELECT {MOVE_COLUMNS} FROM moves_waiting WHERE to_owner IN (?, ?) ORDER BY offered_at DESC LIMIT ?"),
            vec![person.into(), org.as_deref().unwrap_or(person).into(), SqlStorageValue::Integer(2 * limits::MOVES_WAITING_MAX as i64)],
        )?;
        assert!(rows.len() <= 2 * limits::MOVES_WAITING_MAX, "a person sees a bounded number of moves");
        Ok(rows)
    }

    /// `/moves/waiting`: the moves waiting on the asker, a person.
    fn moves_for(&self, b: MovesFor) -> CellResult<MovesWaiting> {
        let who = self.by(&b.by)?;
        if who.kind != IdentityKind::Person {
            return Err(CellError::new(ErrorCode::Forbidden, "a person answers a move, in person: an agent does not"));
        }
        let moves = self
            .moves_on(&who.id)?
            .into_iter()
            .map(|m| {
                Ok(MoveWaiting {
                    id: m.id,
                    from: self.owner_ref(&m.from_owner)?,
                    to: self.owner_ref(&m.to_owner)?,
                    by_email: self.email_of(&m.offered_by)?,
                    by: npub::display(&m.offered_by),
                    fragment: m.fragment,
                    title: m.title,
                    at: m.offered_at,
                })
            })
            .collect::<CellResult<Vec<_>>>()?;
        Ok(MovesWaiting { moves })
    }

    /// The moves waiting on `person` as their notices say them (invites.rs
    /// `notices_of`).
    pub(super) fn moves_noticed(&self, person: &str) -> CellResult<Vec<Notice>> {
        self.moves_on(person)?
            .into_iter()
            .map(|m| {
                let org = match Owner::parse(&m.to_owner) {
                    Some(Owner::Org(id)) => Some(self.org_row(&id)?.map_or(id, |o| o.name)),
                    _ => None,
                };
                Ok(said::move_offered(&m.id, &m.title, self.email_of(&m.offered_by)?.as_deref(), org.as_deref()))
            })
            .collect()
    }

    /// The registry's routes for moves, or `None`.
    pub(super) async fn moves_route(&self, path: &str, bytes: &[u8]) -> Option<CellResult<Response>> {
        Some(match path {
            CheckBeforeLeaving::PATH => reply::<CheckBeforeLeaving>(body(bytes).and_then(|b| self.check_before_leaving(b))),
            OfferMove::PATH => reply::<OfferMove>(async { self.offer_move(body(bytes)?).await }.await),
            AnswerMove::PATH => reply::<AnswerMove>(async { self.answer_move(body(bytes)?).await }.await),
            WithdrawMove::PATH => reply::<WithdrawMove>(async { self.withdraw_move(body(bytes)?).await }.await),
            Moved::PATH => reply::<Moved>(async { self.moved_here(&body(bytes)?).await }.await),
            OwnerOf::PATH => reply::<OwnerOf>(body(bytes).and_then(|b| self.owner_of(b))),
            MovesFor::PATH => reply::<MovesFor>(body(bytes).and_then(|b| self.moves_for(b))),
            _ => return None,
        })
    }
}
