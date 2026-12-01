//! What a computer keeps in the platform's bucket, as its owner's ledger is
//! charged for it (docs/ledger.md, "A computer's storage"; FIN-783): its
//! saves' archives and its disk's objects, as `Usage::Storage { class: R2 }`,
//! the usage a fragment's blobs are charged as, at the same price (Paul,
//! 2026-12-01: R2's list price and the margin, one rule for both).
//!
//! Its Durable Object counts them once a day (`STORED_EVERY_MS`), asleep or
//! awake, and charges the bytes it counts for the time since its last count:
//! one row a count, under the count before it (`stored:<computer>:<from>`).
//! The row is owed with the count, in the one write that moves the count on
//! (`Stored::count`), and sent until its owner's ledger has it
//! (`Stored::took`): a count lost before that write is made again from the
//! same start, and a row sent again is the same row (made again from the
//! count, `Stored::owed_batch`), which the ledger charges once. So each hour
//! is charged once, whatever is cut where.
//!
//! A disk's objects are listed a few pages an alarm (the cell's
//! `STORED_LIST_PAGES`, within `STORED_LIST_MS`), and counted only once the
//! whole of its prefix was: the count's time never moves on a part of it. A
//! listing goes on over several alarms, from the last key the one before
//! listed (`Stored::listed`), only while no life of its disk runs (a life's
//! new objects can sort before that key: Codex on #1597), the life it began
//! after the one it goes on after; else it starts over.
//!
//! A count runs in an alarm of its own, after its lifecycle's events, and
//! only when its lifecycle's next alarm is a whole pass away
//! (`next_alarm`, `may_count`): it never holds a wake or a sleep's step up.

use crate::computer::limits::{STORED_EVERY_MS, STORED_PASS_MS};
use crate::ledger::{Meter, MeterRow};
use crate::price::{StorageClass, Usage};

const HOUR_MS: u128 = 3_600_000;

/// What a computer last counted of what it keeps in the bucket, whether
/// that count's row is still owed to its owner's ledger, and how far its
/// disk's listing has gone. Its own meta row (`stored`), which a release
/// from before it never reads: one line of text (`text`), the row made
/// again from it as it is sent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stored {
    /// When it last counted (Unix ms): the next row charges from here.
    /// None: it never counted, so its first count charges nothing (time
    /// before a release that counts is not charged).
    pub at_ms: Option<i64>,
    /// What that count found: its saves' archives (`Saves::stored_bytes`).
    pub saves_bytes: u64,
    /// And its disk's objects, as the bucket lists them.
    pub disk_bytes: u64,
    /// The count before it, when that count's row (from it to `at_ms`, of
    /// these bytes) is still owed: one at a time, sent before any count
    /// after it.
    pub owed_from_ms: Option<i64>,
    /// Its disk's listing under way, the next count's: the bytes listed so
    /// far, the life of its disk it began after (its lifecycle's generation),
    /// and the last key listed, which the next listing goes on after.
    pub listing: Option<Listing>,
}

/// A disk's listing under way (`Stored::listing`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    pub bytes: u64,
    pub generation: u64,
    pub after: String,
}

/// When a computer's alarm next fires, from its lifecycle's next alarm
/// (`lifecycle`) and its next count (`count`), each none when nothing is
/// due: the count's, when a whole pass fits before the lifecycle's; else
/// the lifecycle's, after which the count's is weighed again. So a count
/// never holds a lifecycle alarm up, and is never armed in a window it may
/// not use (`may_count`), which would only spin its alarm.
pub fn next_alarm(lifecycle: Option<i64>, count: Option<i64>) -> Option<i64> {
    match (lifecycle, count) {
        (Some(l), Some(c)) if c.saturating_add(STORED_PASS_MS) <= l => Some(c),
        (Some(l), _) => Some(l),
        (None, c) => c,
    }
}

/// Whether an alarm at `now_ms` may count what it keeps, its lifecycle's
/// next alarm `lifecycle`: when that is a whole pass off, or none.
pub fn may_count(lifecycle: Option<i64>, now_ms: i64) -> bool {
    lifecycle.is_none_or(|l| now_ms.saturating_add(STORED_PASS_MS) <= l)
}

impl Stored {
    /// What a meta row says (`text`'s form only), none for any other (its
    /// next count starts afresh, charging nothing for the time before).
    pub fn read(text: &str) -> Option<Stored> {
        let mut parts = text.split(' ');
        let mut next = || parts.next();
        let time = |p: &str| if p == "-" { Some(None) } else { p.parse::<i64>().ok().map(Some) };
        let (at_ms, saves_bytes, disk_bytes, owed_from_ms) = (time(next()?)?, next()?.parse().ok()?, next()?.parse().ok()?, time(next()?)?);
        let listing = match (next()?, next()?, next()?) {
            ("-", "-", "-") => None,
            (_, _, "-") => return None,
            (bytes, generation, after) => Some(Listing { bytes: bytes.parse().ok()?, generation: generation.parse().ok()?, after: after.to_string() }),
        };
        let stored = Stored { at_ms, saves_bytes, disk_bytes, owed_from_ms, listing };
        let whole = next().is_none() && stored.text() == text;
        (whole && owed_from_ms.is_none_or(|from| at_ms.is_some_and(|at| from < at))).then_some(stored)
    }

    /// Its meta row: `<at> <saves bytes> <disk bytes> <owed from> <listed
    /// bytes> <listed life> <listed after>`, `-` for what it has none of (a
    /// key listed after is a bucket key, with no space, never `-`).
    pub fn text(&self) -> String {
        let time = |t: Option<i64>| t.map_or_else(|| "-".to_string(), |t| t.to_string());
        let listing = self.listing.as_ref().map_or_else(|| "- - -".to_string(), |l| format!("{} {} {}", l.bytes, l.generation, l.after));
        format!("{} {} {} {} {listing}", time(self.at_ms), self.saves_bytes, self.disk_bytes, time(self.owed_from_ms))
    }

    /// When it next counts: at once when it never has or its disk's listing
    /// is under way, else a day after its last count. A row owed is sent
    /// first, whenever its alarm runs.
    pub fn due_ms(&self) -> i64 {
        match self.at_ms {
            Some(at) if self.listing.is_none() => at.saturating_add(STORED_EVERY_MS),
            _ => i64::MIN,
        }
    }

    /// A listing of its disk, after its life `generation` (none ran since),
    /// that has more after it: `bytes` listed in all so far (what
    /// `listing_from` gave, and this part's), up to the key `after`, which
    /// the next goes on after. Its count waits for the whole of it. A key a
    /// bucket never lists (empty, with a space, `-`) keeps nothing: the
    /// listing starts over.
    pub fn listed(&mut self, bytes: u64, generation: u64, after: String) {
        let key = !after.is_empty() && !after.contains(' ') && after != "-";
        self.listing = key.then_some(Listing { bytes, generation, after });
    }

    /// Where its disk's next listing starts, and the bytes listed before it,
    /// for a disk under `prefix` whose last life is `generation` and runs
    /// no more: from the start, with none, when the listing under way began
    /// after another life (one that ran since may have put objects before
    /// its key) or names a key outside the prefix.
    pub fn listing_from(&self, generation: u64, prefix: &str) -> (u64, Option<&str>) {
        match &self.listing {
            Some(l) if l.generation == generation && l.after.starts_with(prefix) && l.after.len() > prefix.len() => (l.bytes, Some(l.after.as_str())),
            _ => (0, None),
        }
    }

    /// A count of `saves_bytes` and `disk_bytes` (the whole of its disk's
    /// listing, which this ends) at `now_ms`: true when it
    /// left a row owed (`owed_batch`), charging them for the time since the
    /// last count. None owed for its first count, for one that counted
    /// under a byte-hour, and for a clock that went back (the last count is
    /// kept: the next charges from it). Asked only with no row owed: each
    /// row goes before a count after it is made.
    pub fn count(&mut self, now_ms: i64, saves_bytes: u64, disk_bytes: u64) -> bool {
        assert!(self.owed_from_ms.is_none(), "a row owed is sent before the next count");
        if self.at_ms.is_some_and(|from| now_ms <= from) {
            self.listing = None;
            return false;
        }
        let owed_from_ms = self.at_ms.filter(|from| byte_hours(*from, now_ms, saves_bytes.saturating_add(disk_bytes)) > 0);
        *self = Stored { at_ms: Some(now_ms), saves_bytes, disk_bytes, owed_from_ms, listing: None };
        owed_from_ms.is_some()
    }

    /// The batch that sends the row owed by computer `computer`: one row,
    /// named as it is, the same each time it is made.
    pub fn owed_batch(&self, computer: &str) -> Option<Meter> {
        let (from_ms, to_ms) = (self.owed_from_ms?, self.at_ms?);
        let row = MeterRow {
            reference: format!("stored:{computer}:{from_ms}"),
            usage: Usage::Storage { class: StorageClass::R2, byte_hours: byte_hours(from_ms, to_ms, self.saves_bytes.saturating_add(self.disk_bytes)) },
            fragment: None,
            agent: None,
            computer: Some(computer.to_string()),
            at_ms: to_ms,
        };
        Some(Meter { batch: row.reference.clone(), rows: vec![row] })
    }

    /// The owner's ledger has the row owed (charged now, before, or refused
    /// for good): it is owed no more.
    pub fn took(&mut self) {
        self.owed_from_ms = None;
    }
}

/// `bytes` kept from `from_ms` to `to_ms`, in byte-hours (none for a time
/// that went back).
fn byte_hours(from_ms: i64, to_ms: i64, bytes: u64) -> u64 {
    let elapsed = u128::try_from(to_ms.saturating_sub(from_ms)).unwrap_or(0);
    u64::try_from(u128::from(bytes) * elapsed / HOUR_MS).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use fragment_proto::ledger::{Plan, SetPlan};

    use super::*;
    use crate::computer::testing::T;
    use crate::ledger::{Ledger, Memory};
    use crate::price::PriceBook;

    const C: &str = "computer:0123456789abcdef01234567";
    const GB: u64 = 1_000_000_000;
    const DAY: i64 = STORED_EVERY_MS;

    /// A seat holder's ledger.
    fn ledger() -> (Ledger, Memory) {
        let (mut l, mut s) = (Ledger::new(T), Memory::default());
        l.set_plan(&mut s, &SetPlan { id: "plan".into(), plan: Plan::Seat }, T).unwrap();
        (l, s)
    }

    fn hours(m: &Meter) -> u64 {
        match m.rows[0].usage {
            Usage::Storage { byte_hours, .. } => byte_hours,
            _ => panic!("a storage row"),
        }
    }

    /// Goal: a computer's saves and disk are charged their byte-hours since
    /// the last count, at the book's R2 price with its margin, the price a
    /// fragment's blobs are charged; its first count charges nothing.
    /// Method: three counts a day apart, each row taken, on one ledger.
    #[test]
    fn a_day_kept_is_charged_at_r2s_price() {
        let mut s = Stored::default();
        assert_eq!(s.due_ms(), i64::MIN, "never counted: due at once");
        assert!(!s.count(T, 2 * GB, 0), "its first count charges nothing");
        assert_eq!((s.at_ms, s.saves_bytes, s.due_ms(), s.owed_batch(C)), (Some(T), 2 * GB, T + DAY, None));
        assert!(s.count(T + DAY, 2 * GB, 28 * GB), "a day of 30 GB");
        let batch = s.owed_batch(C).expect("owed with the count that made it");
        let row = &batch.rows[0];
        assert_eq!((batch.batch.as_str(), batch.rows.len()), (row.reference.as_str(), 1));
        assert_eq!(row.reference, format!("stored:{C}:{T}"));
        assert_eq!(row.usage, Usage::Storage { class: StorageClass::R2, byte_hours: 30 * GB * 24 });
        assert_eq!((row.computer.as_deref(), row.at_ms, row.fragment.clone(), row.agent.clone()), (Some(C), T + DAY, None, None));
        let (mut l, mut st) = ledger();
        let book = PriceBook::defaults();
        let charged = l.meter(&mut st, &batch, T + DAY, &book).expect("charged");
        assert_eq!(charged.charged, book.price(&row.usage).unwrap().charge);
        // 30 GB for a day is a GB-month: $0.015 and half again
        assert_eq!(charged.charged, 22_500);
        s.took();
        assert_eq!(s.owed_batch(C), None);
        assert!(s.count(T + 2 * DAY, 0, 30 * GB), "the next day");
        assert_eq!(s.owed_batch(C).unwrap().rows[0].reference, format!("stored:{C}:{}", T + DAY), "each row under the count before it");
    }

    /// Invalid: a count of nothing kept makes no row but moves the count
    /// on (that time had nothing to charge); a clock that went back makes
    /// none and keeps the count where it was; a row is never made while
    /// one is owed.
    #[test]
    fn nothing_kept_and_a_clock_gone_back_charge_nothing() {
        let mut s = Stored::default();
        s.count(T, 0, 0);
        assert!(!s.count(T + DAY, 0, 0));
        assert_eq!(s.at_ms, Some(T + DAY), "nothing kept that day: the count moves on");
        assert!(!s.count(T + DAY - 1, GB, 0));
        assert_eq!((s.at_ms, s.saves_bytes), (Some(T + DAY), 0), "a clock gone back: the count kept");
        assert!(!s.count(T + DAY + 1, 1, 0), "under a byte-hour: no row");
        assert_eq!(s.at_ms, Some(T + DAY + 1), "and the time counted");
        assert!(s.count(T + 2 * DAY, GB, 0));
        let cut = std::panic::catch_unwind(move || s.clone().count(T + 3 * DAY, GB, 0));
        assert!(cut.is_err(), "a count while a row is owed is a bug");
    }

    /// Replay and restart: a row sent again (its answer lost) is charged
    /// once; a row owed outlives its object's restart (it is kept with the
    /// count) and is made again the same; a count lost before it was kept
    /// (its object cut before the write) is made again from the same start,
    /// so the hours between are charged once, never twice and never missed.
    /// Method: the counts an object makes through each cut, on one ledger,
    /// the byte-hours charged summed against the hours kept.
    #[test]
    fn each_hour_is_charged_once_whatever_is_cut() {
        let (mut l, mut st) = ledger();
        let book = PriceBook::defaults();
        let mut s = Stored::default();
        s.count(T, GB, 0);
        // a day: its row owed, then its send's answer lost
        s.count(T + DAY, GB, 0);
        let first = s.owed_batch(C).unwrap();
        let sent = l.meter(&mut st, &first, T + DAY, &book).unwrap();
        // the object restarts: its count, and the row owed, read back
        let mut s = Stored::read(&s.text()).expect("its row reads back");
        assert_eq!(s.owed_batch(C).as_ref(), Some(&first), "the row owed is made again the same");
        let again = l.meter(&mut st, &s.owed_batch(C).unwrap(), T + DAY + 60_000, &book).unwrap();
        assert_eq!((again.charged, again.rows_new), (sent.charged, sent.rows_new), "the same batch answers as it did");
        s.took();
        // the next count is cut before it is kept: the one after it charges from the same start
        let mut cut = s.clone();
        cut.count(T + 2 * DAY, GB, 0);
        s.count(T + 2 * DAY + 3_600_000, GB, 0);
        let made = s.owed_batch(C).unwrap();
        assert_eq!(cut.owed_batch(C).unwrap().rows[0].reference, made.rows[0].reference, "the same start names it");
        assert_eq!(l.meter(&mut st, &made, T + 2 * DAY + 3_600_000, &book).unwrap().rows_new, 1);
        assert_eq!(hours(&first) + hours(&made), GB * 49, "49 hours of a GB: once each");
    }

    /// Goal (Codex on #1597, both rounds): a disk listed in parts is counted
    /// whole, its count's time moving only once the whole of its prefix was
    /// listed, so a disk past one alarm's pages is never charged for part of
    /// itself; and a listing goes on only within the life it began after,
    /// under its own prefix: one a life ran since (whose new objects may
    /// sort before its key), or with a key outside the prefix, starts over.
    /// A restart reads a listing back where it was. Method: a day's count of
    /// a disk listed in three parts across a restart; then the start-overs.
    #[test]
    fn a_disk_listed_in_parts_is_counted_whole() {
        const P: &str = "disks/ab/";
        let mut s = Stored::default();
        s.count(T, GB, 0);
        assert_eq!(s.listing_from(4, P), (0, None));
        s.listed(10 * GB, 4, "disks/ab/e1/s9".into());
        assert_eq!((s.at_ms, s.due_ms(), s.listing_from(4, P)), (Some(T), i64::MIN, (10 * GB, Some("disks/ab/e1/s9"))), "the count waits, due at once");
        let mut s = Stored::read(&s.text()).expect("a listing under way reads back");
        let (so_far, _) = s.listing_from(4, P);
        s.listed(so_far + 5 * GB, 4, "disks/ab/e2/c1".into());
        assert_eq!(s.listing_from(4, P), (15 * GB, Some("disks/ab/e2/c1")));
        let (listed, _) = s.listing_from(4, P);
        assert!(s.count(T + DAY, GB, listed + 5 * GB), "the last part, and the count");
        assert_eq!((s.disk_bytes, s.listing.clone(), s.due_ms()), (20 * GB, None, T + 2 * DAY));
        assert_eq!(hours(&s.owed_batch(C).unwrap()), 21 * GB * 24, "the whole disk and its saves, for the day");
        // a life ran since it began, or its key is not the disk's: from the start
        let mut part = Stored::default();
        part.listed(7, 4, "disks/ab/e3/s1".into());
        assert_eq!(part.listing_from(5, P), (0, None), "another life");
        assert_eq!(part.listing_from(4, "disks/cd/"), (0, None), "another disk's prefix");
        part.listed(7, 4, "disks/ab/".into());
        assert_eq!(part.listing_from(4, P), (0, None), "the prefix itself");
        part.listed(7, 4, "a key".into());
        assert_eq!(part.listing, None, "a key no bucket lists keeps nothing");
        // a count whose clock went back drops its listing, as any count ends it
        let mut back = Stored::default();
        back.count(T, 0, 0);
        back.listed(1, 4, "k".into());
        assert!(!back.count(T - 1, 0, 0));
        assert_eq!((back.at_ms, back.listing), (Some(T), None));
    }

    /// Goal (Codex on #1597, round 2): a count never holds a lifecycle alarm
    /// up. Its alarm is its own only when a whole pass fits before the
    /// lifecycle's next; else the lifecycle's comes first, and the count is
    /// weighed after it. Never an alarm the count may not use (it would
    /// spin): whenever the count's is chosen, it may count then. Method:
    /// each order of the two, and the edges of a pass.
    #[test]
    fn a_count_never_holds_a_lifecycle_alarm_up() {
        let pass = STORED_PASS_MS;
        assert_eq!(next_alarm(None, None), None);
        assert_eq!(next_alarm(Some(T), None), Some(T));
        assert_eq!(next_alarm(None, Some(T)), Some(T));
        assert_eq!(next_alarm(Some(T + pass), Some(T)), Some(T), "a whole pass fits first");
        assert_eq!(next_alarm(Some(T + pass - 1), Some(T)), Some(T + pass - 1), "it doesn't: the lifecycle's first");
        assert_eq!(next_alarm(Some(T), Some(T + DAY)), Some(T));
        assert!(may_count(None, T) && may_count(Some(T + pass), T) && !may_count(Some(T + pass - 1), T) && !may_count(Some(T), T));
        for (l, c) in [(Some(T + pass), Some(T)), (None, Some(T)), (Some(T + 3 * pass), Some(T + pass))] {
            let at = next_alarm(l, c).unwrap();
            assert!(at != c.unwrap() || may_count(l, at), "the count's own alarm is one it may count in: {l:?} {c:?}");
        }
    }

    /// A count reads back whole, a row owed and a listing included, in one
    /// spelling; any other row reads as none (counted afresh): another
    /// form, a number out of range, a row owed from a time not before its
    /// count, a listing with no key.
    #[test]
    fn its_row_reads_back() {
        let mut s = Stored::default();
        assert_eq!((s.text().as_str(), Stored::read("- 0 0 - - - -")), ("- 0 0 - - - -", Some(s.clone())));
        s.count(T, 5, 7);
        assert_eq!(s.text(), format!("{T} 5 7 - - - -"));
        s.count(T + DAY, 5, 7);
        assert_eq!(s.text(), format!("{} 5 7 {T} - - -", T + DAY));
        s.listed(3, 9, "disks/ab/e1/c2".into());
        assert_eq!(s.text(), format!("{} 5 7 {T} 3 9 disks/ab/e1/c2", T + DAY));
        assert_eq!(Stored::read(&s.text()), Some(s));
        for bad in ["", "{}", "- 0 0 - - -", "- 0 0 - - - - -", "1 -1 0 - - - -", "01 0 0 - - - -", "1  0 0 - - - -", "x 0 0 - - - -", "- 0 0 1 - - -", "5 0 0 5 - - -", "5 0 0 6 - - -", "1 18446744073709551616 0 - - - -", "- 0 0 - 5 1 -", "- 0 0 - - - k", "- 0 0 - x 1 k", "- 0 0 - 1 x k", "- 0 0 - 1 -1 k"] {
            assert_eq!(Stored::read(bad), None, "{bad:?}");
        }
    }
}
