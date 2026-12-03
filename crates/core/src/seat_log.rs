//! An org's seat history (docs/billing.md, "Seat history"; FIN-855): every
//! change to one of its seats, held or offered, is an entry in its
//! governance log, written in the change's own turn by the registry's one
//! writer of seats (cell/src/registry/object/seat_log.rs). An entry carries the
//! seat as it was and as it became, so the seats held on each day of a
//! month are worked out from the log alone (`held_by_day`); a seat whose
//! first entry found it there already (made before its history began) was
//! as it was since its row was made.
//!
//! These are the rules, each a pure function of what was read: what a
//! change is called (`action`), which statements write a seat
//! (`writes_seats`, the registry's guard), and the rebuild.

use std::collections::{BTreeMap, BTreeSet};

use fragment_proto::org::SeatKind;
use serde::{Deserialize, Serialize};

use crate::ledger::{Month, DAY_MS};

/// The tables a seat's state is in: its row, and its org's standing (a
/// paid seat is good while its org's subscription is).
pub const SEAT_TABLES: [&str; 2] = ["org_members", "orgs"];

/// Seats an org's change reads, before and after: an org holds at most
/// `org::SEATS_PER_ORG_MAX`, held or offered; past this, a change fails
/// loudly rather than log part of it.
pub const SEATS_READ_MAX: u64 = 2 * crate::org::SEATS_PER_ORG_MAX;

/// A seat as its row and its org's standing say at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seat {
    /// Its holder (an npub); `None`: offered, no one's until they accept it.
    pub person: Option<String>,
    pub kind: SeatKind,
    /// Outside Stripe: an operator's comp, or an invoiced org's seat.
    pub comped: bool,
    /// Comped, or its org's subscription in good standing (`org::Held::good`).
    pub good: bool,
}

impl Seat {
    /// Held: someone's, and good. An offer is not held, nor a lapsed seat.
    pub fn held(&self) -> bool {
        self.person.is_some() && self.good
    }
}

/// Who made a change, as its entry says; the entry's actor names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum By {
    /// One of the org's admins (their npub).
    Admin,
    /// The seat's own person: accepting, declining, leaving, buying (their npub).
    Person,
    /// An operator (their name): a comp, its end, an invoiced mark, a wipe.
    Staff,
    /// Stripe: a subscription as fetched from it (`stripe`).
    Stripe,
    /// The registry itself: a comp's end come, a cancel landed (`system`).
    System,
}

/// What a change did to a seat: its entry's action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Offered to an email: no one's until they accept it.
    Offered,
    /// Given at once: to one of the org's own (an admin's add, a comp, a
    /// Checkout), or an offer taken for its person by staff (a comp for
    /// someone signed in).
    Added,
    /// Its offer accepted, by its person's own yes.
    Accepted,
    /// Accepted by someone who came from another org (`Detail::org`).
    MovedIn,
    /// Its holder went to another org (`Detail::org`).
    MovedOut,
    /// Made a comp, outside Stripe.
    Comped,
    /// Made paid, on its org's subscription.
    Paid,
    /// Its kind changed: always-on, or a computer that sleeps.
    Kind,
    /// Its org's subscription stopped paying: not held until it pays again.
    Lapsed,
    /// Its org's subscription pays again.
    Restored,
    /// Gone: removed, declined, withdrawn, left, ended or wiped.
    Removed,
}

impl Action {
    pub const ALL: [Action; 11] = [
        Action::Offered,
        Action::Added,
        Action::Accepted,
        Action::MovedIn,
        Action::MovedOut,
        Action::Comped,
        Action::Paid,
        Action::Kind,
        Action::Lapsed,
        Action::Restored,
        Action::Removed,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Action::Offered => "seat-offered",
            Action::Added => "seat-added",
            Action::Accepted => "seat-accepted",
            Action::MovedIn => "seat-moved-in",
            Action::MovedOut => "seat-moved-out",
            Action::Comped => "seat-comped",
            Action::Paid => "seat-paid",
            Action::Kind => "seat-kind",
            Action::Lapsed => "seat-lapsed",
            Action::Restored => "seat-restored",
            Action::Removed => "seat-removed",
        }
    }

    pub fn parse(s: &str) -> Option<Action> {
        Action::ALL.into_iter().find(|a| a.as_str() == s)
    }
}

/// A change that moves a person from one org (`from`) to another (`to`):
/// their seat in `from` goes out, and the one they accept in `to` comes in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Move {
    pub from: String,
    pub to: String,
}

/// What a change to one of `org`'s seats from `from` to `to` (each `None`:
/// no seat), made by `by`, is called, a move's (`moved`) as one; `None`: it
/// did not change. An offer is accepted only by its person's own yes.
pub fn action(org: &str, from: Option<&Seat>, to: Option<&Seat>, moved: Option<&Move>, by: By) -> Option<Action> {
    let into = moved.is_some_and(|m| m.to == org);
    let out = moved.is_some_and(|m| m.from == org);
    Some(match (from, to) {
        (f, t) if f == t => return None,
        (None, None) => return None,
        (None, Some(t)) if t.person.is_none() => Action::Offered,
        (None, Some(_)) if into => Action::MovedIn,
        (None, Some(_)) => Action::Added,
        (Some(f), None) if out && f.person.is_some() => Action::MovedOut,
        (Some(_), None) => Action::Removed,
        (Some(f), Some(t)) if f.person.is_none() && t.person.is_some() => match (into, by) {
            (true, _) => Action::MovedIn,
            (false, By::Person) => Action::Accepted,
            (false, _) => Action::Added,
        },
        // a holder never changes but by their going: another is a new holder's
        (Some(f), Some(t)) if f.person != t.person => Action::Added,
        (Some(f), Some(t)) if f.comped != t.comped => match t.comped {
            true => Action::Comped,
            false => Action::Paid,
        },
        (Some(f), Some(t)) if f.kind != t.kind => Action::Kind,
        (Some(f), Some(t)) => {
            assert_ne!(f.good, t.good, "a seat that changed and kept its holder, comp and kind changed its standing");
            match t.good {
                true => Action::Restored,
                false => Action::Lapsed,
            }
        }
    })
}

/// A seat entry's detail, as the governance log keeps it (ids, never an
/// email).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Detail {
    pub by: By,
    /// Who holds it, or held it (`None`: an offer).
    pub person: Option<String>,
    /// The seat before the change (`None`: it was not).
    pub from: Option<Seat>,
    /// The seat after it (`None`: it went).
    pub to: Option<Seat>,
    /// When its row was made (ms): a seat whose first entry found it there
    /// already was as `from` since then.
    pub since: i64,
    /// A move's other org: where it went, or came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org: Option<String>,
}

/// One seat entry of an org's log as read back: when, which seat, and
/// its detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub at: i64,
    pub seat: String,
    pub detail: Detail,
}

/// The seats (by id) held on each day of `month` (UTC), worked out from an
/// org's seat entries alone, oldest first, as far as `now` (a month under
/// way counts nothing past it). A seat counts on a day it was held at any
/// moment of: from the day it is accepted (an offer is not held) to the day
/// it ends. A seat whose first entry found it there already counts as it
/// was from its `since`.
pub fn held_by_day(entries: &[Entry], month: Month, now: i64) -> Vec<BTreeSet<String>> {
    let days = month.days();
    let (start, end) = (days.start * DAY_MS, (days.end * DAY_MS).min(now));
    let mut held = vec![BTreeSet::new(); usize::try_from(days.end - days.start).expect("a month has days")];
    // held over [from, to): a hold of no length (two changes in one
    // millisecond, in the log's order) still holds its moment
    let mut mark = |seat: &str, from: i64, to: i64| {
        let (from, to) = (from.max(start), to.max(from + 1).min(end));
        if from >= to {
            return;
        }
        for day in (from - start) / DAY_MS..=(to - 1 - start) / DAY_MS {
            held[usize::try_from(day).expect("a day of the month")].insert(seat.to_string());
        }
    };
    // each seat's state since when: held or not
    let mut state: BTreeMap<&str, (i64, bool)> = BTreeMap::new();
    for e in entries {
        let was = match state.get(e.seat.as_str()) {
            Some(&s) => Some(s),
            None => e.detail.from.as_ref().map(|f| (e.detail.since, f.held())),
        };
        if let Some((since, true)) = was {
            mark(&e.seat, since, e.at);
        }
        state.insert(&e.seat, (e.at, e.detail.to.as_ref().is_some_and(Seat::held)));
    }
    for (seat, (since, on)) in state {
        if on {
            mark(seat, since, end);
        }
    }
    held
}

/// Whether `sql` writes a seat's state (a row of a `SEAT_TABLES` table):
/// the registry refuses such a statement anywhere but its one writer of
/// seats, which logs what it changed.
pub fn writes_seats(sql: &str) -> bool {
    // most statements name neither table: nothing to split
    if !sql.as_bytes().windows(3).any(|w| w.eq_ignore_ascii_case(b"org")) {
        return false;
    }
    let lower = sql.to_ascii_lowercase();
    // a name may be quoted ("orgs", `orgs`, [orgs])
    let words: Vec<&str> = lower
        .split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ',' | ';'))
        .map(|w| w.trim_matches(|c| matches!(c, '"' | '`' | '[' | ']' | '\'')))
        .filter(|w| !w.is_empty())
        .collect();
    words.iter().enumerate().any(|(i, w)| {
        if !SEAT_TABLES.contains(w) || i == 0 {
            return false;
        }
        let before = |back: usize| i.checked_sub(back).map(|j| words[j]);
        match before(1) {
            // INSERT [OR …] INTO, REPLACE INTO
            Some("into") => true,
            Some("update") => true,
            // UPDATE OR <conflict> t
            Some(_) if before(2) == Some("or") && before(3) == Some("update") => true,
            Some("from") => before(2) == Some("delete"),
            _ => false,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANN: &str = "npub1ann";
    /// 2026-12-01T00:00:00Z.
    const DEC: i64 = 1_796_083_200_000;

    fn seat(person: Option<&str>, comped: bool, good: bool) -> Seat {
        Seat { person: person.map(str::to_string), kind: SeatKind::SeatAlwaysOn, comped, good }
    }

    fn entry(at: i64, id: &str, from: Option<Seat>, to: Option<Seat>, since: i64) -> Entry {
        let person = to.as_ref().or(from.as_ref()).and_then(|s| s.person.clone());
        Entry { at, seat: id.to_string(), detail: Detail { by: By::Admin, person, from, to, since, org: None } }
    }

    fn december() -> Month {
        Month::parse("2026-12").expect("a month")
    }

    /// Valid: each change a path makes is called as it is.
    #[test]
    fn each_change_is_named() {
        let offered = seat(None, true, true);
        let held = seat(Some(ANN), true, true);
        let paid = seat(Some(ANN), false, true);
        let lapsed = seat(Some(ANN), false, false);
        let mut sleeping = held.clone();
        sleeping.kind = SeatKind::Seat;
        let moved = Move { from: "org-a".into(), to: "org-b".into() };
        let cases = [
            ("org-a", None, Some(&offered), None, Some(Action::Offered)),
            ("org-a", None, Some(&held), None, Some(Action::Added)),
            ("org-a", Some(&offered), Some(&held), None, Some(Action::Accepted)),
            ("org-b", Some(&offered), Some(&held), Some(&moved), Some(Action::MovedIn)),
            ("org-b", None, Some(&held), Some(&moved), Some(Action::MovedIn)),
            ("org-a", Some(&held), None, Some(&moved), Some(Action::MovedOut)),
            ("org-a", Some(&offered), None, Some(&moved), Some(Action::Removed)),
            ("org-a", Some(&paid), Some(&held), None, Some(Action::Comped)),
            ("org-a", Some(&held), Some(&paid), None, Some(Action::Paid)),
            ("org-a", Some(&held), Some(&sleeping), None, Some(Action::Kind)),
            ("org-a", Some(&paid), Some(&lapsed), None, Some(Action::Lapsed)),
            ("org-a", Some(&lapsed), Some(&paid), None, Some(Action::Restored)),
            ("org-a", Some(&held), None, None, Some(Action::Removed)),
            ("org-a", Some(&offered), None, None, Some(Action::Removed)),
        ];
        for (org, from, to, moved, want) in cases {
            assert_eq!(action(org, from, to, moved, By::Person), want, "{from:?} → {to:?} in {org}");
        }
        // an offer staff take for its person (a comp for someone signed in)
        // is given, not accepted: acceptance is the person's own yes
        assert_eq!(action("org-a", Some(&offered), Some(&held), None, By::Staff), Some(Action::Added));
        assert_eq!(action("org-a", Some(&offered), Some(&held), None, By::Admin), Some(Action::Added));
        for a in Action::ALL {
            assert_eq!(Action::parse(a.as_str()), Some(a));
            assert!(a.as_str().starts_with("seat-"));
        }
        assert_eq!(Action::parse("seat-sold"), None);
    }

    /// Replay: a seat as it was is no change, so a step done again logs
    /// nothing; a change named once whatever else it did.
    #[test]
    fn a_seat_as_it_was_is_no_change() {
        let held = seat(Some(ANN), true, true);
        assert_eq!(action("org-a", Some(&held), Some(&held.clone()), None, By::Person), None);
        assert_eq!(action("org-a", None, None, None, By::Staff), None);
        // accepted while its org's mark made it a comp: one entry, an accept
        assert_eq!(action("org-a", Some(&seat(None, false, true)), Some(&held), None, By::Person), Some(Action::Accepted));
    }

    /// A detail is kept as JSON and read back the same; a move's other org
    /// only when there is one.
    #[test]
    fn a_detail_reads_back() {
        let d = Detail { by: By::Stripe, person: Some(ANN.into()), from: Some(seat(Some(ANN), false, true)), to: Some(seat(Some(ANN), false, false)), since: DEC, org: None };
        let text = serde_json::to_string(&d).expect("json");
        assert!(!text.contains("\"org\""), "{text}");
        assert!(text.contains("\"by\":\"stripe\"") && text.contains("\"kind\":\"seat_always_on\""), "{text}");
        assert_eq!(serde_json::from_str::<Detail>(&text).expect("read back"), d);
    }

    /// The month's seats held, day by day, from the log alone: an offer
    /// counts from the day it is accepted, a removal on its own day, a lapse
    /// not, a seat made before its history began from its row's time, and a
    /// month under way not past now.
    #[test]
    fn seats_held_each_day_rebuild_from_the_log() {
        let day = |d: i64| DEC + (d - 1) * DAY_MS;
        let hour = 3_600_000;
        let (offer, held) = (seat(None, true, true), seat(Some(ANN), true, true));
        let entries = [
            // a: offered on the 2nd, accepted on the 5th, removed on the 20th
            entry(day(2), "a", None, Some(offer.clone()), day(2)),
            entry(day(5) + 9 * hour, "a", Some(offer.clone()), Some(held.clone()), day(2)),
            entry(day(20) + 15 * hour, "a", Some(held.clone()), None, day(2)),
            // b: held since November, before the history began; its first
            // entry, its kind, on the 10th; still held
            entry(day(10), "b", Some(held.clone()), Some(Seat { kind: SeatKind::Seat, ..held.clone() }), DEC - 30 * DAY_MS),
            // c: paid, lapsed on the 8th, paid again on the 12th
            entry(DEC - 5 * DAY_MS, "c", None, Some(seat(Some("npub1c"), false, true)), DEC - 5 * DAY_MS),
            entry(day(8) + hour, "c", Some(seat(Some("npub1c"), false, true)), Some(seat(Some("npub1c"), false, false)), DEC - 5 * DAY_MS),
            entry(day(12), "c", Some(seat(Some("npub1c"), false, false)), Some(seat(Some("npub1c"), false, true)), DEC - 5 * DAY_MS),
            // d: offered and never accepted
            entry(day(3), "d", None, Some(offer), day(3)),
            // e: added and removed within the hour on the 31st
            entry(day(31) + hour, "e", None, Some(held.clone()), day(31)),
            entry(day(31) + 2 * hour, "e", Some(held), None, day(31)),
        ];
        let month = december();
        let by_day = held_by_day(&entries, month, i64::MAX);
        assert_eq!(by_day.len(), 31, "December has 31 days");
        let on = |d: usize| by_day[d - 1].iter().map(String::as_str).collect::<Vec<_>>();
        assert_eq!(on(1), ["b", "c"]);
        assert_eq!(on(4), ["b", "c"], "an offer is not held");
        assert_eq!(on(5), ["a", "b", "c"], "held from the day it is accepted");
        assert_eq!(on(8), ["a", "b", "c"], "held for part of the day it lapsed");
        assert_eq!(on(9), ["a", "b"], "lapsed: not held");
        assert_eq!(on(12), ["a", "b", "c"], "paid again");
        assert_eq!(on(20), ["a", "b", "c"], "held on the day it ends");
        assert_eq!(on(21), ["b", "c"]);
        assert_eq!(on(31), ["b", "c", "e"], "an hour is a day");
        let days: usize = by_day.iter().map(BTreeSet::len).sum();
        assert_eq!(days, 16 + 31 + 28 + 1, "a's 16 days, b's 31, c's 28, e's 1");
        // the month under way: nothing past now
        let so_far = held_by_day(&entries, month, day(6) + hour);
        assert_eq!(so_far.iter().map(BTreeSet::len).collect::<Vec<_>>()[..7], [2, 2, 2, 2, 3, 3, 0]);
        // an earlier month: b, from its row's time
        let november = Month::parse("2026-11").expect("a month");
        let nov = held_by_day(&entries, november, i64::MAX);
        assert_eq!(nov.len(), 30);
        assert_eq!(nov[0].len(), 1, "b only");
        assert_eq!(nov[29].iter().map(String::as_str).collect::<Vec<_>>(), ["b", "c"]);
    }

    /// Two changes in one millisecond, in the log's order, keep the day
    /// the seat was held; a change at midnight exactly belongs to the day
    /// it begins.
    #[test]
    fn ties_and_midnight() {
        let day = |d: i64| DEC + (d - 1) * DAY_MS;
        let held = seat(Some(ANN), true, true);
        let entries = [
            // a: held and removed in the same millisecond on the 3rd
            entry(day(3) + 5, "a", None, Some(held.clone()), day(3)),
            entry(day(3) + 5, "a", Some(held.clone()), None, day(3)),
            // b: held from midnight of the 10th exactly, removed at midnight of the 12th exactly
            entry(day(10), "b", None, Some(held.clone()), day(10)),
            entry(day(12), "b", Some(held.clone()), None, day(10)),
            // c: removed at the month's last millisecond, held since November
            entry(DEC + 31 * DAY_MS - 1, "c", Some(held), None, DEC - DAY_MS),
        ];
        let by_day = held_by_day(&entries, december(), i64::MAX);
        let days_of = |seat: &str| (1..=31).filter(|d| by_day[d - 1].contains(seat)).collect::<Vec<usize>>();
        assert_eq!(days_of("a"), [3], "a hold of no length keeps its day");
        assert_eq!(days_of("b"), [10, 11], "from the day that begins at its midnight, not the day it ends at midnight");
        assert_eq!(days_of("c"), (1..=31).collect::<Vec<_>>());
        // a seat that changes at the next month's first millisecond is no day of this one
        let january = held_by_day(&[entry(DEC + 31 * DAY_MS, "d", None, Some(seat(Some(ANN), true, true)), DEC + 31 * DAY_MS)], december(), i64::MAX);
        assert!(january.iter().all(BTreeSet::is_empty));
    }

    /// The month's days are UTC calendar days, leap years included.
    #[test]
    fn a_months_days() {
        assert_eq!(december().days().start * DAY_MS, DEC);
        let feb = |y: &str| Month::parse(y).expect("a month").days();
        assert_eq!(feb("2028-02").end - feb("2028-02").start, 29);
        assert_eq!(feb("2027-02").end - feb("2027-02").start, 28);
        assert_eq!(Month::parse("1970-01").expect("a month").days().start, 0);
    }

    /// The registry's guard: every statement that writes a seat's row or
    /// its org's standing, as the registry writes them, and none that only
    /// reads them or writes another table.
    #[test]
    fn writes_seats_finds_every_write() {
        let writes = [
            "INSERT INTO org_members (id, org, person, email, admin, seat, comped, sleeps, added_at, added_by) VALUES (?, ?, NULL, ?, ?, ?, ?, 0, ?, ?)",
            "UPDATE org_members SET seat = ?, comped = ?, until_ms = NULL WHERE id = ?",
            "DELETE FROM org_members WHERE org = ?",
            "UPDATE org_members SET comped = 1 WHERE org = ? AND seat IS NOT NULL AND comped = 0 RETURNING person",
            "INSERT INTO orgs (id, name, created_at, created_by, status) VALUES (?, ?, ?, ?, NULL)",
            "DELETE FROM orgs WHERE id = ?",
            "UPDATE orgs SET customer = NULL, subscription = NULL,\n             status = NULL WHERE id = ? AND subscription = ?",
            "update orgs set synced_at = ? where id = ?",
            "INSERT OR IGNORE INTO org_members (id) VALUES (?)",
            "UPDATE OR REPLACE orgs SET name = ?",
            "REPLACE INTO orgs(id) VALUES (?)",
            "Update Org_Members SET seat = NULL",
            "DELETE FROM \"org_members\" WHERE id = ?",
            "UPDATE `orgs` SET status = ?",
            "INSERT INTO [org_members] (id) VALUES (?)",
        ];
        for q in writes {
            assert!(writes_seats(q), "{q}");
        }
        let others = [
            "SELECT m.id FROM org_members m WHERE m.org = ?",
            "SELECT subscription, status FROM orgs WHERE id = ?",
            "INSERT INTO org_governance (org, request, at, actor, action, subject, detail) VALUES (?, ?, ?, ?, ?, ?, ?)",
            "INSERT INTO org_payers (org, person, subscription) VALUES (?, ?, ?)",
            "DELETE FROM org_content_offers WHERE org = ?",
            "INSERT INTO plan_syncs (person, since, due, tries) VALUES (?, ?, ?, 0) ON CONFLICT (person) DO UPDATE SET since = excluded.since",
            "DELETE FROM quantity_syncs WHERE org = ?",
            "UPDATE org_content SET admin = 0 WHERE org = ? AND person = ?",
            "SELECT COUNT(*) AS n FROM sessions WHERE identity = ?",
            "DELETE FROM sessions WHERE hash IN (SELECT hash FROM orgs)",
        ];
        for q in others {
            assert!(!writes_seats(q), "{q}");
        }
    }
}
