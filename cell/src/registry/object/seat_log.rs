//! An org's seat history, written (docs/billing.md, "Seat history"; the
//! rules are `fragment_core::seat_log`): the registry's one writer of
//! seats. A statement that writes a seat's state (its `org_members` row,
//! or its org's standing in `orgs`) runs only through `exec` (`rows`),
//! inside a change (`changed`) that names who makes it (`by`); anywhere
//! else it is refused (`refuse`, in the registry's `exec` and `rows` and
//! content.rs's `Tx`), so no path changes a seat unlogged.
//!
//! A change runs in one transaction (`transactionSync`): it reads an org's
//! seats before its first write there, and once its writes are done it
//! reads them again and logs each seat that differs, one entry a seat, in
//! that org's governance log. A change that fails, or whose log fails,
//! rolls back whole: no seat changes unlogged. A step done again changes no
//! seat, so it logs nothing. Each entry's request is the seat's own count of them
//! (`seat:<id>:<n>`), which no client's takes (theirs are prefixed by kind).

use std::cell::RefCell;

use fragment_core::org::Held;
pub(super) use fragment_core::seat_log::By;
use fragment_core::seat_log::{self, Action, Detail, Move, Seat, SEATS_READ_MAX};
use serde::de::DeserializeOwned;
use serde_json::json;
use worker::{console_error, SqlStorage, SqlStorageValue};

use super::orgs::{MemberRow, OrgRow, MEMBER_COLUMNS};
use super::CountRow;
use crate::error::{CellError, CellResult};
use crate::js;

/// A change open now: a Durable Object runs one event at a time and a
/// change is synchronous, so at most one is.
#[derive(Default)]
struct Open {
    /// Who makes it, and its actor: an npub, an operator's name, `stripe`
    /// or `system`.
    by: Option<(By, String)>,
    moved: Option<Move>,
    /// Each org it wrote, its seats as they were before its first write
    /// there (a few orgs: a move's two, a wipe's few).
    before: Vec<(String, Vec<Read>)>,
}

/// One of an org's seats as read, by its row's id (in id order), with
/// when its row was made.
struct Read {
    id: String,
    since: i64,
    seat: Seat,
}

thread_local! {
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
}

/// The actor of a change Stripe's subscription made.
pub(super) const STRIPE: &str = "stripe";
/// The actor of a change the registry made by itself.
pub(super) const SYSTEM: &str = "system";

/// Runs `f`, a change to seats, then logs every seat it changed; one that
/// fails logs nothing (its transaction rolls back: `seats_changed`).
fn changed(sql: &SqlStorage, f: Box<dyn FnOnce() -> CellResult<()> + '_>) -> CellResult<()> {
    let opened = OPEN.with(|o| o.borrow_mut().replace(Open::default()));
    assert!(opened.is_none(), "a change opens inside no other: seats_changed runs one inside another as its own");
    let done = f();
    let open = OPEN.with(|o| o.borrow_mut().take()).expect("a change is open until it ends");
    done?;
    log(sql, open)
}

/// Names who makes the change open now: once (the same again is no
/// change; another is a contradiction).
pub(super) fn by(who: By, actor: &str) -> CellResult<()> {
    OPEN.with(|o| {
        let mut o = o.borrow_mut();
        let open = o.as_mut().ok_or_else(|| CellError::host(format!("a seat's maker ({actor}) named outside a change")))?;
        match &open.by {
            None => {
                open.by = Some((who, actor.to_string()));
                Ok(())
            }
            Some((b, a)) if *b == who && a == actor => Ok(()),
            Some((b, a)) => Err(CellError::host(format!("a seat change by {a} ({b:?}) named another maker, {actor} ({who:?})"))),
        }
    })
}

/// The change open now moves a person from the org `from` to `to`.
pub(super) fn moved(from: &str, to: &str) -> CellResult<()> {
    OPEN.with(|o| {
        let mut o = o.borrow_mut();
        let open = o.as_mut().ok_or_else(|| CellError::host("a move named outside a change"))?;
        open.moved = Some(Move { from: from.to_string(), to: to.to_string() });
        Ok(())
    })
}

/// The one way a seat's state is written: `q`, a write to `org`'s seats (a
/// row of its `org_members`, or its `orgs` row), inside a change that named
/// its maker. `org`'s seats are read before the change's first write there.
pub(super) fn exec(sql: &SqlStorage, org: &str, q: &str, binds: Vec<SqlStorageValue>) -> CellResult<()> {
    before_write(sql, org, q)?;
    sql.exec(q, binds)?;
    Ok(())
}

/// `exec`, its rows read (`RETURNING`).
pub(super) fn rows<T: DeserializeOwned>(sql: &SqlStorage, org: &str, q: &str, binds: Vec<SqlStorageValue>) -> CellResult<Vec<T>> {
    before_write(sql, org, q)?;
    Ok(sql.exec(q, binds)?.to_array::<T>()?)
}

/// Before `q` writes `org`'s seats: inside a change that named its maker,
/// and their state read, the first time the change writes there.
fn before_write(sql: &SqlStorage, org: &str, q: &str) -> CellResult<()> {
    if !seat_log::writes_seats(q) {
        return Err(CellError::host(format!("the seat writer takes writes to seats alone: {q}")));
    }
    let first = OPEN.with(|o| -> CellResult<bool> {
        let o = o.borrow();
        let open = o.as_ref().ok_or_else(|| CellError::host(format!("a seat written outside a change: {q}")))?;
        if open.by.is_none() {
            return Err(CellError::host(format!("a seat change writes before naming who makes it: {q}")));
        }
        Ok(!open.before.iter().any(|(o, _)| o == org))
    })?;
    if first {
        let seats = seats_of(sql, org)?;
        OPEN.with(|o| {
            if let Some(open) = o.borrow_mut().as_mut() {
                open.before.push((org.to_string(), seats));
            }
        });
    }
    Ok(())
}

/// Refuses `q` when it writes a seat's state: only `exec` does, logged.
pub(super) fn refuse(q: &str) -> CellResult<()> {
    match seat_log::writes_seats(q) {
        true => Err(CellError::host(format!("a seat is written only through its log (registry/object/seat_log.rs): {q}"))),
        false => Ok(()),
    }
}

/// A change left open past its event: none is, as each is synchronous,
/// unless a panic cut one short. One found when an event begins is dropped,
/// unlogged, and said loudly, so the event's own changes log.
pub(super) fn none_left_open() {
    if let Some(open) = OPEN.with(|o| o.borrow_mut().take()) {
        let orgs: Vec<&str> = open.before.iter().map(|(o, _)| o.as_str()).collect();
        console_error!("{}", json!({ "seat-change-left-open": orgs }));
    }
}

/// `org`'s seats now, held or offered, each good as `Held::good` says.
/// Bounded: `SEATS_READ_MAX`, past which the change fails.
fn seats_of(sql: &SqlStorage, org: &str) -> CellResult<Vec<Read>> {
    let org_row = sql.exec("SELECT id, name, created_at, status FROM orgs WHERE id = ?", vec![org.into()])?.to_array::<OrgRow>()?;
    let status = match org_row.first() {
        Some(o) => o.status()?,
        None => None,
    };
    let rows: Vec<MemberRow> = sql
        .exec(
            &format!("SELECT {MEMBER_COLUMNS} FROM org_members m WHERE m.org = ? AND m.seat IS NOT NULL ORDER BY m.id LIMIT ?"),
            vec![org.into(), SqlStorageValue::Integer(SEATS_READ_MAX as i64 + 1)],
        )?
        .to_array()?;
    if rows.len() as u64 > SEATS_READ_MAX {
        return Err(CellError::host(format!("{org} holds more than {SEATS_READ_MAX} seats")));
    }
    rows.into_iter()
        .map(|m| {
            let kind = m.seat()?.ok_or_else(|| CellError::host(format!("{} was read for its seat and holds none", m.id)))?;
            let comped = m.comped != 0;
            let good = Held { kind, comped, status, sleeps: false }.good();
            Ok(Read { id: m.id, since: m.added_at, seat: Seat { person: m.person, kind, comped, good } })
        })
        .collect()
}

/// Logs each seat `open` changed, in its org's governance log: what the
/// change is called, who made it, and the seat as it was and became.
fn log(sql: &SqlStorage, open: Open) -> CellResult<()> {
    let Some((by, actor)) = open.by else {
        assert!(open.before.is_empty(), "a seat is written only once its change names its maker");
        return Ok(());
    };
    let now = js::now_ms();
    for (org, before) in &open.before {
        let after = seats_of(sql, org)?;
        // both in id order: each seat once, as it was and as it is
        let (mut i, mut j) = (0, 0);
        while i < before.len() || j < after.len() {
            let (from, to) = match (before.get(i), after.get(j)) {
                (Some(b), Some(a)) if b.id == a.id => (Some(b), Some(a)),
                (Some(b), Some(a)) if b.id < a.id => (Some(b), None),
                (Some(b), None) => (Some(b), None),
                (_, a) => (None, a),
            };
            i += usize::from(from.is_some());
            j += usize::from(to.is_some());
            let Some(read) = to.or(from) else { unreachable!("a seat is read before or after") };
            let (was, is) = (from.map(|r| &r.seat), to.map(|r| &r.seat));
            let Some(action) = seat_log::action(org, was, is, open.moved.as_ref(), by) else { continue };
            let other = match (action, &open.moved) {
                (Action::MovedIn, Some(m)) => Some(m.from.clone()),
                (Action::MovedOut, Some(m)) => Some(m.to.clone()),
                _ => None,
            };
            let person = is.and_then(|s| s.person.clone()).or_else(|| was.and_then(|s| s.person.clone()));
            let detail = Detail { by, person, from: was.cloned(), to: is.cloned(), since: read.since, org: other };
            let detail = serde_json::to_string(&detail).map_err(|e| CellError::host(e.to_string()))?;
            let id = &read.id;
            let n = sql
                .exec(
                    "SELECT COUNT(*) AS n FROM org_governance WHERE org = ? AND request >= ? AND request < ?",
                    vec![org.as_str().into(), format!("seat:{id}:").into(), format!("seat:{id};").into()],
                )?
                .to_array::<CountRow>()?
                .first()
                .map_or(0, |r| r.n);
            sql.exec(
                "INSERT INTO org_governance (org, request, at, actor, action, subject, detail) VALUES (?, ?, ?, ?, ?, ?, ?)",
                vec![
                    org.as_str().into(),
                    format!("seat:{id}:{}", n + 1).into(),
                    SqlStorageValue::Integer(now),
                    actor.as_str().into(),
                    action.as_str().into(),
                    id.as_str().into(),
                    detail.into(),
                ],
            )?;
        }
    }
    Ok(())
}

impl super::RegistryCell {
    /// A change to seats, logged (`changed`), in one transaction: one that
    /// fails, or whose log fails, leaves nothing of it. Inside another
    /// change, that change's transaction and log are this one's.
    pub(super) fn seats_changed<T>(&self, f: impl FnOnce() -> CellResult<T>) -> CellResult<T> {
        if OPEN.with(|o| o.borrow().is_some()) {
            return f();
        }
        let mut answer = None;
        self.transacted(Box::new(|| {
            answer = Some(f()?);
            Ok(())
        }))?;
        Ok(answer.expect("a change done has its answer"))
    }

    /// `f` and its log in one `transactionSync`: one code path for every
    /// change, whatever it answers.
    fn transacted(&self, f: Box<dyn FnOnce() -> CellResult<()> + '_>) -> CellResult<()> {
        let sql = self.state.storage().sql();
        // SAFETY: `transaction_sync` runs its callback synchronously, before
        // it returns, and drops it then: nothing `f` borrows (this object,
        // the call's body, its answer's slot) is used past this call, which
        // they all outlive.
        let f: Box<dyn FnOnce() -> CellResult<()> + 'static> = unsafe { std::mem::transmute(f) };
        js::transaction_sync(&self.raw, move || changed(&sql, f))
    }

    /// `q`, a write to `org`'s seats, through their log (`exec`).
    pub(super) fn seat_exec(&self, org: &str, q: &str, binds: Vec<SqlStorageValue>) -> CellResult<()> {
        exec(&self.state.storage().sql(), org, q, binds)
    }
}
