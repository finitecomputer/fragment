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

use fragment_core::org::{self, Departure, Seating, Status, Unseated, ADMINS_PER_ORG_MAX, SYNC_BATCH, SYNC_RETRY_MS};
use fragment_core::stripe::{self as core_stripe, Push, Snapshot, Subscription};
use fragment_proto::org::{Invoiced, OrgMember, SeatKind};
use serde::Serialize;

use super::billing::SubscriptionCopy;
use super::calls::{By, Call};
use super::orgs::{not_found, MemberRow};
use super::seat_log;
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

/// Why a subscription's cancel is queued (`stripe_cancels.why`): each has
/// its own after-word in `run_cancels`.
/// No paid seat is left of its org.
pub(super) const WHY_NO_SEAT: &str = "no paid seat is left";
/// Its payer was wiped and the org goes on without them (a payer's own
/// going is refused while it lives: offers.rs `depart`): once it lands,
/// the org forgets their customer (`forget_payer`).
pub(super) const WHY_PAYER_WIPED: &str = "its payer was wiped";
/// Its org ended (with a wipe, or a move of its last person).
pub(super) const WHY_ENDED: &str = "its org ended";
/// A paid Checkout whose buyer could not take its seat.
pub(super) const WHY_STRAY: &str = "a paid Checkout whose buyer could not take its seat";
/// It names an org the registry has no row of: canceled after a grace,
/// unless an org took it meanwhile (billing.rs `CancelOrphan`).
pub(super) const WHY_ORPHAN: &str = "it names an org that is not there";

#[derive(Deserialize)]
struct QuantityRow {
    org: String,
    since: i64,
    tries: i64,
}

#[derive(Deserialize)]
struct CancelRow {
    subscription: String,
    org: String,
    why: String,
    since: i64,
    tries: i64,
}

#[derive(Deserialize)]
pub(super) struct OrgSub {
    pub(super) subscription: Option<String>,
    pub(super) status: Option<String>,
    items: Option<String>,
    customer: Option<String>,
    period_end: Option<i64>,
    trial_end: Option<i64>,
    pub(super) cancel_at_end: i64,
}

impl RegistryCell {
    /// The org `by` admins, and their row.
    fn admin_of(&self, by: &By) -> CellResult<(Identity, MemberRow)> {
        let who = self.person_by(by)?;
        let m = self.member_of(&who.id)?.filter(|m| m.admins(None)).ok_or_else(|| CellError::new(ErrorCode::Forbidden, "only an org's admins change its seats and admins").because(Reason::NotAdmin))?;
        Ok((who, m))
    }

    /// One of `org`'s rows, by its id: another org's is none.
    fn member_in(&self, org: &str, id: &str) -> CellResult<MemberRow> {
        let m = self.member(id)?;
        if m.org != org {
            return Err(not_found(format!("no seat {id}")).because(Reason::Gone));
        }
        Ok(m)
    }

    /// An org's billing columns; `None`: no such org (one that ended).
    pub(super) fn org_sub(&self, org: &str) -> CellResult<Option<OrgSub>> {
        self.row::<OrgSub>("SELECT subscription, status, items, customer, period_end, trial_end, cancel_at_end FROM orgs WHERE id = ?", vec![org.into()])
    }

    /// An org that pays, by card or by invoice: its seats and admins may
    /// change, and it offers them. One that never paid, or lapsed, buys
    /// again first; a comped org's seats are its operators'.
    fn paying(&self, org: &str) -> CellResult<()> {
        if !self.pays_now(org)? {
            return Err(CellError::invalid("your org pays for no seats now: buy one first (Checkout), then offer the rest").because(Reason::OrgNotPaying));
        }
        Ok(())
    }

    /// Whether `org` pays now, by card (`org_pays`) or by invoice: its
    /// admins' offers are made and taken.
    pub(super) fn pays_now(&self, org: &str) -> CellResult<bool> {
        Ok(self.org_pays(org)? || self.invoiced(org)?.is_some())
    }

    /// Whether `org` takes a paid seat `how` (`fragment_core::org::seating`):
    /// a trial is for a seat of one (docs/billing.md, "Trials"; team trials
    /// are not in v1), so while it runs none is added or accepted.
    pub(super) fn seating(&self, org: &str, how: Seating) -> CellResult<()> {
        let sub = self.org_sub(org)?.ok_or_else(|| not_found(format!("no org {org}")))?;
        let status = sub.subscription.as_ref().and(sub.status.as_deref()).and_then(Status::parse);
        match org::seating(status, how) {
            Ok(()) => Ok(()),
            Err(Unseated::NotPaying) => Err(CellError::invalid("your org pays for no seats now: buy one first (Checkout), then offer the rest").because(Reason::OrgNotPaying)),
            Err(Unseated::TrialSeatOfOne) => {
                let said = match how {
                    Seating::Accept => "this org is on a trial, which is for a seat of one: its seat can be accepted once it is paid",
                    _ => "a trial is for a seat of one; add seats once it is paid",
                };
                Err(CellError::invalid(said).because(Reason::TrialSeatOfOne))
            }
        }
    }

    /// Whether `org` pays now: a subscription in good standing.
    pub(super) fn org_pays(&self, org: &str) -> CellResult<bool> {
        let sub = self.org_sub(org)?.ok_or_else(|| not_found(format!("no org {org}")))?;
        Ok(sub.subscription.is_some() && sub.status.as_deref().and_then(Status::parse).is_some_and(Status::is_good))
    }

    /// The org's payer is `person`'s row's, and the asker is someone else:
    /// what is theirs (their place as admin, their seat) is not the asker's
    /// to take.
    fn payers_own(&self, m: &MemberRow, asker: &str) -> CellResult<bool> {
        Ok(m.person.as_deref().is_some_and(|p| p != asker) && self.payer_of(&m.org)? == m.person)
    }

    /// The org's paid seats, held and offered.
    pub(super) fn paid_seats(&self, org: &str) -> CellResult<u64> {
        self.count("SELECT COUNT(*) AS n FROM org_members WHERE org = ? AND seat IS NOT NULL AND comped = 0", vec![org.into()])
    }

    /// Queues `org`'s counts to be pushed to Stripe, in the caller's turn:
    /// after every change to its rows, so an org left with no paid seat has
    /// its subscription canceled, and one left with no one is dropped.
    pub(super) fn queue_quantities(&self, org: &str) -> CellResult<()> {
        let now = SqlStorageValue::Integer(js::now_ms());
        self.exec(
            "INSERT INTO quantity_syncs (org, since, due, tries) VALUES (?, ?, ?, 0)
             ON CONFLICT (org) DO UPDATE SET since = excluded.since, due = excluded.due, tries = 0",
            vec![org.into(), now.clone(), now],
        )
    }

    fn email_arg(raw: &str) -> CellResult<String> {
        super::signin::email_of(raw).ok_or_else(|| CellError::invalid(format!("{raw:?} is not an email")).because(Reason::NotAnEmail))
    }

    /// The email's person, refused while a wipe of them runs.
    fn person_for_offer(&self, email: &str) -> CellResult<Option<String>> {
        let person = self.person_by_email(email)?;
        if let Some(p) = &person {
            self.not_wiping_id(p)?;
        }
        Ok(person)
    }

    /// `org`'s member the email's person is, if they are one.
    fn member_by_email(&self, org: &str, person: Option<&str>) -> CellResult<Option<MemberRow>> {
        match person {
            Some(p) => Ok(self.member_of(p)?.filter(|m| m.org == org)),
            None => Ok(None),
        }
    }

    fn admins_room(&self, org: &str) -> CellResult<()> {
        // offers count: an admin's place offered is one of the ten
        if self.count("SELECT COUNT(*) AS n FROM org_members WHERE org = ? AND admin = 1", vec![org.into()])? >= ADMINS_PER_ORG_MAX {
            return Err(CellError::invalid(format!("an org has at most {ADMINS_PER_ORG_MAX} admins, offered ones included")).because(Reason::AdminsFull));
        }
        Ok(())
    }

    /// Whether `org` takes one more seat its admins add: by invoice, within
    /// its prepaid seats, held or offered (an operator's own comps count, and
    /// are not held to them); by card, as its subscription allows (`seating`).
    fn seat_room(&self, org: &str, invoiced: Option<Invoiced>) -> CellResult<()> {
        let Some(mark) = invoiced else { return self.seating(org, Seating::Add) };
        let Some(prepaid) = mark.seats else { return Ok(()) };
        if self.count("SELECT COUNT(*) AS n FROM org_members WHERE org = ? AND seat IS NOT NULL", vec![org.into()])? >= prepaid {
            return Err(CellError::invalid(format!("your org's {prepaid} prepaid seats are all taken: ask Finite for more")).because(Reason::PrepaidSeatsTaken));
        }
        Ok(())
    }

    fn add_seat(&self, b: AddSeat) -> CellResult<Added> {
        let (who, admin) = self.admin_of(&b.by)?;
        seat_log::by(seat_log::By::Admin, &who.id)?;
        core_stripe::for_sale(b.kind)?;
        let org_row = self.stored_org(&admin.org)?;
        self.paying(&org_row.id)?;
        // paid by invoice: the seat is a comp, outside Stripe
        let invoiced = self.invoiced(&org_row.id)?;
        let comped = i64::from(invoiced.is_some());
        let email = Self::email_arg(&b.email)?;
        let person = self.person_for_offer(&email)?;
        let from = self.email_of(&who.id)?;
        let added = |member: &MemberRow, created: bool| -> CellResult<Added> { Ok(Added { member: member.wire(None)?, org_name: org_row.name.clone(), created, from: from.clone() }) };
        // one of its members: the seat is theirs at once, in their own row
        if let Some(m) = self.member_by_email(&org_row.id, person.as_deref())? {
            return match m.seat()? {
                Some(k) if k == b.kind && m.comped == comped => added(&m, false),
                Some(_) => Err(conflict(format!("{email} holds a seat here already")).because(Reason::AlreadyOffered)),
                None => {
                    self.seat_room(&org_row.id, invoiced)?;
                    self.check_seats_room(&org_row.id)?;
                    self.seat_exec(
                        &org_row.id,
                        "UPDATE org_members SET seat = ?, comped = ?, until_ms = NULL WHERE id = ?",
                        vec![b.kind.as_str().into(), SqlStorageValue::Integer(comped), m.id.as_str().into()],
                    )?;
                    if let Some(p) = &m.person {
                        self.queue_sync(p)?;
                    }
                    self.queue_quantities(&org_row.id)?;
                    added(&self.member(&m.id)?, true)
                }
            };
        }
        // anyone else is offered it: it bills from now (decision 52), and is
        // theirs once they accept it. Every check comes before any write, so
        // a refusal writes nothing (no mail counted for an offer not made).
        let offer = match self.offer_in(&org_row.id, &email)? {
            Some(o) if o.seat.is_some() => {
                // the same offer again is answered again
                if o.seat()? == Some(b.kind) && o.comped == comped {
                    return added(&o, false);
                }
                return Err(conflict(format!("{email} is offered a seat here already")).because(Reason::AlreadyOffered));
            }
            Some(o) => {
                // an admin's place offered: the seat joins it
                self.seat_room(&org_row.id, invoiced)?;
                self.check_seats_room(&org_row.id)?;
                self.offer_mail_room(&org_row.id)?;
                self.seat_exec(&org_row.id, "UPDATE org_members SET seat = ?, comped = ? WHERE id = ?", vec![b.kind.as_str().into(), SqlStorageValue::Integer(comped), o.id.as_str().into()])?;
                self.member(&o.id)?
            }
            None => {
                self.seat_room(&org_row.id, invoiced)?;
                self.check_offer_room(&email)?;
                self.check_seats_room(&org_row.id)?;
                self.offer_mail_room(&org_row.id)?;
                self.insert_offer(&org_row.id, &email, false, Some(b.kind), comped != 0, &who.id)?
            }
        };
        assert!(offer.person.is_none(), "an offer is no one's until they accept it");
        self.count_offer_mail(&org_row.id)?;
        self.queue_quantities(&org_row.id)?;
        added(&offer, true)
    }

    /// A seat of the org `by` admins, held or offered, theirs to remove: a
    /// paid one, or, while it pays by invoice, a comp (its seats are its
    /// admins'). Answers whether it pays by invoice.
    fn admins_seat(&self, by: &By, seat: &str) -> CellResult<(MemberRow, bool)> {
        let (_, admin) = self.admin_of(by)?;
        let m = self.member_in(&admin.org, seat)?;
        let invoiced = self.invoiced(&m.org)?.is_some();
        match m.seat()? {
            Some(_) if m.comped == 0 || invoiced => Ok((m, invoiced)),
            Some(_) => Err(CellError::invalid(format!("{seat} is comped: an operator changes it"))),
            None => Err(not_found(format!("no seat {seat}")).because(Reason::Gone)),
        }
    }

    fn remove_seat(&self, b: RemoveSeat) -> CellResult<OrgMember> {
        let (m, invoiced) = self.admins_seat(&b.by, &b.seat)?;
        let who = self.person_by(&b.by)?;
        seat_log::by(seat_log::By::Admin, &who.id)?;
        if self.payers_own(&m, &who.id)? {
            return Err(CellError::new(ErrorCode::Forbidden, format!("{} pays for this org: their seat is theirs to give up", m.email)).because(Reason::PayerOnly));
        }
        // an org paid by invoice has no live subscription (content.rs
        // `mark_invoiced`), so no paid seat of it keeps one alive
        if m.comped == 0 && !invoiced && self.paid_seats(&m.org)? <= 1 {
            return Err(CellError::invalid("this is the org's last paid seat: cancel its subscription in Payment and invoices (it ends with the period)").because(Reason::LastPaidSeat));
        }
        if m.comped != 0 {
            console_log!("{}", json!({ "invoiced-seat-removed": m.id, "org": m.org }));
        }
        if m.admin != 0 {
            // an admin (or an admin's place offered) keeps their place
            self.seat_exec(&m.org, "UPDATE org_members SET seat = NULL, comped = 0, sleeps = 0, until_ms = NULL WHERE id = ?", vec![m.id.as_str().into()])?;
        } else {
            self.seat_exec(&m.org, "DELETE FROM org_members WHERE id = ?", vec![m.id.as_str().into()])?;
        }
        if let Some(p) = &m.person {
            self.queue_sync(p)?;
        }
        self.queue_quantities(&m.org)?;
        m.wire(None)
    }

    fn add_admin(&self, b: AddAdmin) -> CellResult<Added> {
        let (who, admin) = self.admin_of(&b.by)?;
        seat_log::by(seat_log::By::Admin, &who.id)?;
        let org_row = self.stored_org(&admin.org)?;
        self.paying(&org_row.id)?;
        let email = Self::email_arg(&b.email)?;
        let person = self.person_for_offer(&email)?;
        let from = self.email_of(&who.id)?;
        let added = |member: &MemberRow, created: bool| -> CellResult<Added> { Ok(Added { member: member.wire(None)?, org_name: org_row.name.clone(), created, from: from.clone() }) };
        // an admin already: answered as they are
        if let Some(m) = self.member_by_email(&org_row.id, person.as_deref())?.filter(|m| m.admin != 0) {
            return added(&m, false);
        }
        // anyone else is offered it, one of its members too (an admin's place
        // is power over the org, and theirs only by their yes): an admin once
        // they accept it. Every check comes before any write.
        let offer = match self.offer_in(&org_row.id, &email)? {
            Some(o) if o.admin != 0 => return added(&o, false),
            Some(o) => {
                self.admins_room(&org_row.id)?;
                self.offer_mail_room(&org_row.id)?;
                self.seat_exec(&org_row.id, "UPDATE org_members SET admin = 1 WHERE id = ?", vec![o.id.as_str().into()])?;
                self.member(&o.id)?
            }
            None => {
                self.check_offer_room(&email)?;
                self.admins_room(&org_row.id)?;
                self.offer_mail_room(&org_row.id)?;
                self.insert_offer(&org_row.id, &email, true, None, false, &who.id)?
            }
        };
        assert!(offer.person.is_none(), "an offer is no one's until they accept it");
        self.count_offer_mail(&org_row.id)?;
        added(&offer, true)
    }

    fn remove_admin(&self, b: RemoveAdmin) -> CellResult<OrgMember> {
        let (who, admin) = self.admin_of(&b.by)?;
        seat_log::by(seat_log::By::Admin, &who.id)?;
        let m = self.member_in(&admin.org, &b.member)?;
        if m.admin == 0 {
            return Err(not_found(format!("{} is no admin", b.member)).because(Reason::Gone));
        }
        // a member's admin's place goes through the one change to a place
        // (offers.rs `depart`: who pays stays while it lives, and the last
        // admin of others stays); who pays is no other admin's to remove
        if m.person.is_some() {
            if self.payers_own(&m, &who.id)? {
                return Err(CellError::new(ErrorCode::Forbidden, format!("{} pays for this org: only they step down as its admin", m.email)).because(Reason::PayerOnly));
            }
            self.depart(&m, Departure::StepDown)?;
            return m.wire(None);
        }
        // an admin's place offered is withdrawn (a seat offered with it stays)
        if m.seat.is_some() {
            self.seat_exec(&m.org, "UPDATE org_members SET admin = 0 WHERE id = ?", vec![m.id.as_str().into()])?;
        } else {
            self.seat_exec(&m.org, "DELETE FROM org_members WHERE id = ?", vec![m.id.as_str().into()])?;
            self.queue_quantities(&m.org)?;
        }
        m.wire(None)
    }

    /// The org's subscription as the registry keeps it. A copy with no
    /// item of the seat sold (one kept from a subscription of the $100
    /// seat, no longer sold) is refused, as Stripe's own is.
    fn snapshot_of(&self, sub: &OrgSub) -> CellResult<Option<Snapshot>> {
        let (Some(id), Some(status), Some(items), Some(customer)) = (&sub.subscription, &sub.status, &sub.items, &sub.customer) else {
            return Ok(None);
        };
        let items: Vec<(SeatKind, String, u64)> = crate::json_text(items).map_err(|e| CellError::host(format!("orgs.items: {e}")))?;
        let Some((_, item, seats)) = items.into_iter().find(|(k, _, _)| *k == SeatKind::SOLD) else {
            return Err(CellError::host(format!("{id} has no item of the seat sold")));
        };
        let status = Status::parse(status).ok_or_else(|| CellError::host(format!("orgs.status {status:?}")))?;
        Ok(Some(Snapshot {
            id: id.clone(),
            customer: customer.clone(),
            status,
            item,
            seats,
            period_end: sub.period_end,
            trial_end: sub.trial_end,
            cancel_at_period_end: sub.cancel_at_end != 0,
        }))
    }

    /// Brings `org`'s subscription to what its paid seats ask
    /// (`fragment_core::stripe::push`): its quantity, writing what Stripe
    /// answers, or, none left, its cancel queued. Then an org no one is in
    /// goes once nothing of it bills. An org already gone has nothing to push.
    async fn push_quantities(&self, org: &str, key: &str) -> CellResult<()> {
        let Some(sub) = self.org_sub(org)? else { return Ok(()) };
        if let Some(snapshot) = self.snapshot_of(&sub)? {
            match core_stripe::push(&snapshot, self.paid_seats(org)?) {
                Push::Nothing => {}
                Push::Quantity(form) => {
                    let stripe = crate::stripe::client(&self.env, &self.cfg.stripe).await?;
                    let answered: Subscription = stripe.post(&format!("/v1/subscriptions/{}", snapshot.id), &form, key).await?;
                    let copy: SubscriptionCopy = answered.snapshot().map_err(CellError::host)?.into();
                    self.seats_changed(|| {
                        seat_log::by(seat_log::By::Stripe, seat_log::STRIPE)?;
                        self.apply_subscription_copy(org, &copy, None)
                    })?;
                }
                Push::Cancel => self.queue_cancel(&snapshot.id, org, WHY_NO_SEAT)?,
            }
        }
        self.seats_changed(|| {
            seat_log::by(seat_log::By::System, seat_log::SYSTEM)?;
            self.drop_if_empty(org)
        })
    }

    /// An org no one is in or offered goes once nothing of it bills (no
    /// subscription, or one ended, its cancel landed) and it has no content
    /// (content.rs `has_content`): its row, who paid, its queued push. Its
    /// Stripe customer is kept (invoices, tax, refunds); the registry's
    /// link to it goes with the row.
    pub(super) fn drop_if_empty(&self, org: &str) -> CellResult<()> {
        if self.count("SELECT COUNT(*) AS n FROM org_members WHERE org = ?", vec![org.into()])? > 0 {
            return Ok(());
        }
        // its content outlives its billing (decision 69): its people, its
        // ledger and what it owns stay the org's
        if self.has_content(org)? {
            return Ok(());
        }
        let Some(sub) = self.org_sub(org)? else { return Ok(()) };
        if let Some(id) = &sub.subscription {
            let status = sub.status.as_deref().and_then(Status::parse).ok_or_else(|| CellError::host(format!("orgs.status of {org} is {:?}", sub.status)))?;
            let canceling = self.count("SELECT COUNT(*) AS n FROM stripe_cancels WHERE subscription = ?", vec![id.as_str().into()])? > 0;
            if !status.is_ended() || canceling {
                // its cancel is queued (`push_quantities`): it goes once that lands
                return Ok(());
            }
        }
        self.seat_exec(org, "DELETE FROM orgs WHERE id = ?", vec![org.into()])?;
        self.exec("DELETE FROM org_payers WHERE org = ?", vec![org.into()])?;
        self.content_dropped(org)?;
        self.exec("DELETE FROM quantity_syncs WHERE org = ?", vec![org.into()])?;
        console_log!("{}", json!({ "org-ended": org }));
        assert!(self.org_sub(org)?.is_none(), "an org dropped is gone");
        Ok(())
    }

    /// One queued push of `r.org`'s counts; the queue's row goes once it
    /// lands (unless queued again meanwhile), else it is tried again later.
    pub(super) async fn push_queued(&self, org: &str) -> CellResult<bool> {
        let Some(r) = self.row::<QuantityRow>("SELECT org, since, tries FROM quantity_syncs WHERE org = ?", vec![org.into()])? else { return Ok(true) };
        self.push_row(r).await
    }

    async fn push_row(&self, r: QuantityRow) -> CellResult<bool> {
        let since = SqlStorageValue::Integer(r.since);
        let key = format!("fragment-qty-{}-{}-{}", r.org, r.since, r.tries);
        match self.push_quantities(&r.org, &key).await {
            Ok(()) => {
                self.exec("DELETE FROM quantity_syncs WHERE org = ? AND since = ?", vec![r.org.as_str().into(), since])?;
                Ok(true)
            }
            Err(e) => {
                console_error!("{}", json!({ "quantity-sync": r.org, "tries": r.tries + 1, "failed": e.message }));
                let wait = SYNC_RETRY_MS.saturating_mul(1 << r.tries.clamp(0, 6));
                self.exec(
                    "UPDATE quantity_syncs SET tries = tries + 1, due = ? WHERE org = ? AND since = ?",
                    vec![SqlStorageValue::Integer(js::now_ms() + wait), r.org.as_str().into(), since],
                )?;
                Ok(false)
            }
        }
    }

    /// The alarm's quantity pushes: a batch of the queued ones that are
    /// due. A pushed one leaves the queue unless queued again meanwhile.
    pub(super) async fn quantity_alarm(&self) -> CellResult<()> {
        let now = js::now_ms();
        let due = self.rows::<QuantityRow>(
            "SELECT org, since, tries FROM quantity_syncs WHERE due <= ? ORDER BY due LIMIT ?",
            vec![SqlStorageValue::Integer(now), SqlStorageValue::Integer(SYNC_BATCH.into())],
        )?;
        // bounded: at most SYNC_BATCH pushes a run
        for r in due {
            self.push_row(r).await?;
        }
        self.arm_quantities().await
    }

    pub(super) async fn arm_quantities(&self) -> CellResult<()> {
        #[derive(Deserialize)]
        struct Due {
            due: Option<i64>,
        }
        let due = self.row::<Due>("SELECT MIN(due) AS due FROM (SELECT due FROM quantity_syncs UNION ALL SELECT due FROM stripe_cancels)", vec![])?.and_then(|r| r.due);
        match due {
            Some(due) => self.arm_at(due).await,
            None => Ok(()),
        }
    }

    /// A reconcile, or a webhook, that finds Stripe's count other than the
    /// seats' queues a push (the seats are the truth), as does a
    /// subscription that may still bill an org with no paid seat left.
    pub(super) fn queue_quantities_if_drifted(&self, org: &str, copy: &SubscriptionCopy) -> CellResult<()> {
        let have: u64 = copy.items.iter().filter(|(k, _, _)| *k == SeatKind::SOLD).map(|(_, _, q)| q).sum();
        let want = self.paid_seats(org)?;
        let due = match Status::parse(&copy.status) {
            Some(s) if want == 0 => !s.is_ended(),
            Some(s) => s.is_good() && have != want,
            None => false,
        };
        if due {
            self.queue_quantities(org)?;
        }
        Ok(())
    }

    // ------------------------------------------------------------- cancels

    /// Queues `subscription`'s cancel, at once, in the caller's turn (`why`:
    /// one of the `WHY_` reasons, each with its own after-word). Queued
    /// twice, the first stays.
    pub(super) fn queue_cancel(&self, subscription: &str, org: &str, why: &str) -> CellResult<()> {
        self.queue_cancel_after(subscription, org, why, 0)
    }

    /// `queue_cancel`, due `after_ms` from now (an orphan's grace).
    pub(super) fn queue_cancel_after(&self, subscription: &str, org: &str, why: &str, after_ms: i64) -> CellResult<()> {
        assert!((0..=super::billing::ORPHAN_GRACE_MS).contains(&after_ms), "a cancel waits a grace at most");
        let now = js::now_ms();
        self.exec(
            "INSERT INTO stripe_cancels (subscription, org, why, since, due, tries) VALUES (?, ?, ?, ?, ?, 0) ON CONFLICT (subscription) DO NOTHING",
            vec![subscription.into(), org.into(), why.into(), SqlStorageValue::Integer(now), SqlStorageValue::Integer(now + after_ms)],
        )
    }

    /// Cancels `subscription` in Stripe, at once (no proration: anything
    /// owed back is a refund by hand in Stripe's dashboard), its customer
    /// kept: fetched first, never one not this deployment's, nor one Stripe
    /// has none of (`None`: gone), and one ended already is answered as it
    /// is. A cancel that raced another is fetched again. Then the
    /// prorations its seat changes left pending on its customer are
    /// deleted, so its card is charged nothing more (Paul, 2026-10-17).
    async fn cancel_one(&self, stripe: &crate::stripe::Stripe, subscription: &str) -> CellResult<Option<SubscriptionCopy>> {
        let path = format!("/v1/subscriptions/{subscription}");
        let sub: Subscription = match stripe.get(&path).await {
            Ok(s) => s,
            Err(e) if e.code == ErrorCode::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        if !core_stripe::ours(&sub.metadata, self.cfg.stripe_deployment()) {
            return Ok(None);
        }
        let ended = |s: &Subscription| Status::parse(&s.status).is_some_and(Status::is_ended);
        let canceled = match ended(&sub) {
            true => sub,
            false => match stripe.delete::<Subscription>(&path).await {
                Ok(s) => s,
                Err(e) if matches!(e.code, ErrorCode::InvalidRequest | ErrorCode::NotFound) => {
                    let again: Subscription = stripe.get(&path).await?;
                    if !ended(&again) {
                        return Err(e);
                    }
                    again
                }
                Err(e) => return Err(e),
            },
        };
        if !ended(&canceled) {
            return Err(CellError::host(format!("Stripe answered the cancel of {subscription} with {}", canceled.status)));
        }
        Self::drop_pending(stripe, &canceled.customer, subscription).await?;
        Ok(Some(canceled.snapshot().map_err(CellError::host)?.into()))
    }

    /// Deletes `customer`'s pending invoice items of `subscription` (its
    /// seat changes' prorations, waiting for an invoice that would charge
    /// them). Bounded: `PENDING_ITEMS_MAX`; more is a failure, tried again.
    async fn drop_pending(stripe: &crate::stripe::Stripe, customer: &str, subscription: &str) -> CellResult<()> {
        let mut seen = 0usize;
        let mut after: Option<String> = None;
        // bounded: PENDING_ITEMS_MAX items, 100 a page
        loop {
            let from = after.as_deref().map(|a| format!("&starting_after={a}")).unwrap_or_default();
            let page: core_stripe::List<core_stripe::InvoiceItem> = stripe.get(&format!("/v1/invoiceitems?customer={customer}&pending=true&limit=100{from}")).await?;
            seen += page.data.len();
            if seen > core_stripe::PENDING_ITEMS_MAX {
                return Err(CellError::host(format!("{customer} has more than {} pending invoice items", core_stripe::PENDING_ITEMS_MAX)));
            }
            after = page.data.last().map(|i| i.id.clone());
            for item in page.data.iter().filter(|i| i.subscription() == Some(subscription)) {
                #[derive(Deserialize)]
                struct Deleted {
                    deleted: bool,
                }
                let d: Deleted = stripe.delete(&format!("/v1/invoiceitems/{}", item.id)).await?;
                if !d.deleted {
                    return Err(CellError::host(format!("Stripe kept the invoice item {}", item.id)));
                }
            }
            if !page.has_more || after.is_none() {
                return Ok(());
            }
        }
    }

    /// The org forgets the customer of a payer who was wiped, once their
    /// subscription's cancel landed: its billing columns and who paid go
    /// (only while that subscription is still its own), so no one left in
    /// it opens that customer's portal or buys on it. Its admins buy again
    /// on a customer of their own.
    fn forget_payer(&self, org: &str, subscription: &str) -> CellResult<()> {
        self.seat_exec(
            org,
            "UPDATE orgs SET customer = NULL, subscription = NULL, status = NULL, items = NULL, period_end = NULL, trial_end = NULL,
             cancel_at_end = 0, event_at = NULL, synced_at = NULL WHERE id = ? AND subscription = ?",
            vec![org.into(), subscription.into()],
        )?;
        self.exec("DELETE FROM org_payers WHERE org = ? AND subscription = ?", vec![org.into(), subscription.into()])?;
        assert!(self.org_sub(org)?.is_none_or(|s| s.subscription.as_deref() != Some(subscription)), "a payer's subscription, forgotten, is no org's");
        Ok(())
    }

    /// The queued cancels that are due (`org`'s whatever their due, but an
    /// orphan's, when named: a wipe's), each tried once: one that lands
    /// leaves the queue, its org told (when the subscription is its own:
    /// its paid seats lapse; a payer's who went, the org forgets their
    /// customer) and dropped if no one is in it; one that fails is tried
    /// again later. An orphan an org took meanwhile is that org's, and not
    /// canceled. Answers whether none of them is left.
    pub(super) async fn run_cancels(&self, org: Option<&str>) -> CellResult<bool> {
        let now = SqlStorageValue::Integer(js::now_ms());
        let batch = SqlStorageValue::Integer(SYNC_BATCH.into());
        let due = match org {
            Some(o) => self.rows::<CancelRow>(
                "SELECT subscription, org, why, since, tries FROM stripe_cancels WHERE org = ? AND (why != ? OR due <= ?) ORDER BY due LIMIT ?",
                vec![o.into(), WHY_ORPHAN.into(), now, batch],
            )?,
            None => self.rows::<CancelRow>("SELECT subscription, org, why, since, tries FROM stripe_cancels WHERE due <= ? ORDER BY due LIMIT ?", vec![now, batch])?,
        };
        if due.is_empty() {
            return Ok(true);
        }
        let stripe = crate::stripe::client(&self.env, &self.cfg.stripe).await?;
        let mut left = false;
        // bounded: at most SYNC_BATCH cancels a run
        for r in due {
            let current = self.org_sub(&r.org)?.and_then(|s| s.subscription);
            if r.why == WHY_ORPHAN && current.as_deref() == Some(r.subscription.as_str()) {
                self.exec("DELETE FROM stripe_cancels WHERE subscription = ?", vec![r.subscription.as_str().into()])?;
                continue;
            }
            match self.cancel_one(&stripe, &r.subscription).await {
                Ok(copy) => {
                    console_log!("{}", json!({ "stripe-cancel": r.subscription, "org": r.org, "why": r.why, "ours": copy.is_some() }));
                    // its queue row goes in the same transaction as what the
                    // cancel changes here: one that rolls back keeps it queued
                    // (a cancel landed is answered as it is, asked again)
                    self.seats_changed(|| {
                        seat_log::by(seat_log::By::System, seat_log::SYSTEM)?;
                        self.exec("DELETE FROM stripe_cancels WHERE subscription = ?", vec![r.subscription.as_str().into()])?;
                        // read again: its org may have changed across the cancel's awaits
                        let current = self.org_sub(&r.org)?.and_then(|s| s.subscription);
                        if let Some(c) = copy.filter(|c| current.as_deref() == Some(c.id.as_str())) {
                            self.apply_subscription_copy(&r.org, &c, None)?;
                        }
                        if r.why == WHY_PAYER_WIPED {
                            self.forget_payer(&r.org, &r.subscription)?;
                        }
                        self.drop_if_empty(&r.org)
                    })?;
                }
                Err(e) => {
                    left = true;
                    console_error!("{}", json!({ "stripe-cancel": r.subscription, "org": r.org, "tries": r.tries + 1, "failed": e.message }));
                    let wait = SYNC_RETRY_MS.saturating_mul(1 << r.tries.clamp(0, 6));
                    self.exec(
                        "UPDATE stripe_cancels SET tries = tries + 1, due = ? WHERE subscription = ? AND since = ?",
                        vec![SqlStorageValue::Integer(js::now_ms() + wait), r.subscription.as_str().into(), SqlStorageValue::Integer(r.since)],
                    )?;
                }
            }
        }
        Ok(!left)
    }

    /// The alarm's cancels, after its quantity pushes (one that queued a
    /// cancel has it run in the same alarm).
    pub(super) async fn cancel_alarm(&self) -> CellResult<()> {
        self.run_cancels(None).await?;
        self.arm_quantities().await
    }

    /// The registry's routes for an org's admins, or `None`.
    pub(super) async fn seats_route(&self, path: &str, bytes: &[u8]) -> Option<CellResult<Response>> {
        Some(match path {
            AddSeat::PATH => reply::<AddSeat>(self.armed_seats(|| self.add_seat(body(bytes)?)).await),
            RemoveSeat::PATH => reply::<RemoveSeat>(self.armed_seats(|| self.remove_seat(body(bytes)?)).await),
            AddAdmin::PATH => reply::<AddAdmin>(self.armed_seats(|| self.add_admin(body(bytes)?)).await),
            RemoveAdmin::PATH => reply::<RemoveAdmin>(self.armed_seats(|| self.remove_admin(body(bytes)?)).await),
            _ => return None,
        })
    }

    /// A change in one turn, its seats logged, then the alarm armed for what
    /// it queued.
    pub(super) async fn armed_seats<T>(&self, change: impl FnOnce() -> CellResult<T>) -> CellResult<T> {
        let answer = self.seats_changed(change)?;
        self.arm_syncs().await?;
        self.arm_quantities().await?;
        Ok(answer)
    }
}
