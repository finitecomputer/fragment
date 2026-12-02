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
//! A disk's objects are listed in one pass (the cell's `STORED_LIST_PAGES`,
//! within `STORED_LIST_MS`), and counted only when that pass listed the
//! whole of its prefix: a count never moves on a part of it. One that does
//! not fit is not counted that day, its time charged by the next count that
//! does (the platform's cleaner keeps a disk far under a pass).
//!
//! A count is a task of its own, never its alarm's handler (the cell's
//! `count_stored_later`): nothing its lifecycle wants waits on it.
//!
//! A count over more than a day (a computer nothing reached for days, a
//! disk that did not fit a pass) is charged as one row a day of
//! it (`owed_batch`), each within what a ledger row holds.

use fragment_proto::computer::{ComputerKept, ComputerNotice};

use crate::computer::fpac::DISK_VOLUME_BYTES;
use crate::computer::limits::STORED_EVERY_MS;
use crate::ledger::{Meter, MeterRow, BATCH_ROWS_MAX};
use crate::notice::{size, usd};
use crate::price::{PriceBook, StorageClass, Usage, STORAGE_BYTE_HOURS_PER};

const HOUR_MS: u128 = 3_600_000;
/// The latest time a count keeps (Unix ms, the year 9999): its days added
/// never overflow.
const TIME_MAX_MS: i64 = 253_402_300_799_999;

/// What a computer last counted of what it keeps in the bucket, and whether
/// that count's row is still owed to its owner's ledger. Its own meta row
/// (`stored`), which a release from before it never reads: four numbers
/// (`text`), the rows made again from them as they are sent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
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
}

/// Days in the book's month (`STORAGE_BYTE_HOURS_PER`: a GB for 720 hours).
const MONTH_DAYS: i64 = (STORAGE_BYTE_HOURS_PER / 1_000_000_000 / 24) as i64;

/// What `bytes` kept a month costs its owner (µ$), at `book`'s R2 price
/// with its margin: exactly the month of daily rows a steady count charges
/// (`owed_batch`'s row of a day, each priced and rounded as the ledger
/// does, times the book's days). None where a day's row could not be
/// priced either.
pub fn kept_monthly(bytes: u64, book: &PriceBook) -> Option<i64> {
    let byte_hours = bytes.checked_mul(24)?;
    let day = book.price(&Usage::Storage { class: StorageClass::R2, byte_hours }).ok()?.charge;
    day.checked_mul(MONTH_DAYS)
}

impl Stored {
    /// Its owner is told when its disk keeps more than twice the disk's
    /// size, as its last count found (`ComputerNotice::StoredLarge`; Paul,
    /// 2026-12-01: told, never capped). A computer with no disk keeps none.
    pub fn told(&self) -> Option<ComputerNotice> {
        (self.at_ms.is_some() && self.disk_bytes > 2 * DISK_VOLUME_BYTES).then_some(ComputerNotice::StoredLarge { bytes: self.disk_bytes, size: DISK_VOLUME_BYTES })
    }

    /// What it keeps, as its owner reads it (`ComputerView::kept`): its
    /// last count's bytes, its saves' and its disk's together, and a month
    /// of them at `book`'s price; none before its first count. Under half
    /// a cent a month is said so, never "$0.00"; nothing kept, so.
    pub fn kept(&self, book: &PriceBook) -> Option<ComputerKept> {
        let at = self.at_ms?;
        let bytes = self.saves_bytes.saturating_add(self.disk_bytes);
        let text = match kept_monthly(bytes, book) {
            _ if bytes == 0 => "nothing yet".into(),
            Some(month) if month < 5_000 => format!("{}, under a cent a month", size(bytes)),
            Some(month) => format!("{}, about {} a month", size(bytes), usd(month)),
            None => size(bytes),
        };
        Some(ComputerKept { at, bytes, text })
    }

    /// What a meta row says (`text`'s form only), none for any other (its
    /// next count starts afresh, charging nothing for the time before).
    pub fn read(text: &str) -> Option<Stored> {
        let mut parts = text.split(' ');
        let mut next = || parts.next();
        // a time a count could have: a Unix ms, a day of them added never overflowing
        let time = |p: &str| if p == "-" { Some(None) } else { p.parse::<i64>().ok().filter(|t| (0..=TIME_MAX_MS).contains(t)).map(Some) };
        let stored = Stored { at_ms: time(next()?)?, saves_bytes: next()?.parse().ok()?, disk_bytes: next()?.parse().ok()?, owed_from_ms: time(next()?)? };
        let whole = next().is_none() && stored.text() == text;
        (whole && stored.owed_from_ms.is_none_or(|from| stored.at_ms.is_some_and(|at| from < at))).then_some(stored)
    }

    /// Its meta row: `<at> <saves bytes> <disk bytes> <owed from>`, `-` for
    /// a time it has none of.
    pub fn text(&self) -> String {
        let time = |t: Option<i64>| t.map_or_else(|| "-".to_string(), |t| t.to_string());
        format!("{} {} {} {}", time(self.at_ms), self.saves_bytes, self.disk_bytes, time(self.owed_from_ms))
    }

    /// When it next counts: at once when it never has, else a day after its
    /// last count. A row owed is sent first, whenever its alarm runs.
    pub fn due_ms(&self) -> i64 {
        match self.at_ms {
            Some(at) => at.saturating_add(STORED_EVERY_MS),
            None => i64::MIN,
        }
    }

    /// A count of `saves_bytes` and `disk_bytes` (the whole of its disk's
    /// listing) at `now_ms`: true when it
    /// left a row owed (`owed_batch`), charging them for the time since the
    /// last count. None owed for its first count, for one that counted
    /// under a byte-hour, and for a clock that went back (the last count is
    /// kept: the next charges from it). Asked only with no row owed: each
    /// row goes before a count after it is made.
    pub fn count(&mut self, now_ms: i64, saves_bytes: u64, disk_bytes: u64) -> bool {
        assert!(self.owed_from_ms.is_none(), "a row owed is sent before the next count");
        if self.at_ms.is_some_and(|from| now_ms <= from) || !(0..=TIME_MAX_MS).contains(&now_ms) {
            return false;
        }
        let owed_from_ms = self.at_ms.filter(|from| byte_hours(*from, now_ms, saves_bytes.saturating_add(disk_bytes)) > 0);
        *self = Stored { at_ms: Some(now_ms), saves_bytes, disk_bytes, owed_from_ms };
        owed_from_ms.is_some()
    }

    /// The batch that sends what computer `computer` owes, named as its
    /// first row: a row a day of the count's time (`STORED_EVERY_MS`, the
    /// last part a day or less), each under the time it starts and at the
    /// count's time, so a long count stays within what a ledger row holds;
    /// the same each time it is made. Past `BATCH_ROWS_MAX` days, its last
    /// that many.
    pub fn owed_batch(&self, computer: &str) -> Option<Meter> {
        let (from_ms, to_ms) = (self.owed_from_ms?, self.at_ms?);
        let bytes = self.saves_bytes.saturating_add(self.disk_bytes);
        let days = usize::try_from((to_ms - from_ms + STORED_EVERY_MS - 1) / STORED_EVERY_MS).unwrap_or(usize::MAX);
        let first = from_ms.max(to_ms - STORED_EVERY_MS * BATCH_ROWS_MAX as i64);
        // bounded: BATCH_ROWS_MAX rows
        let rows: Vec<MeterRow> = (0..days.min(BATCH_ROWS_MAX) as i64)
            .map(|k| first + k * STORED_EVERY_MS)
            .take_while(|start| *start < to_ms)
            .map(|start| MeterRow {
                reference: format!("stored:{computer}:{start}"),
                usage: Usage::Storage { class: StorageClass::R2, byte_hours: byte_hours(start, (start + STORED_EVERY_MS).min(to_ms), bytes) },
                fragment: None,
                agent: None,
                computer: Some(computer.to_string()),
                at_ms: to_ms,
            })
            .filter(|r| !matches!(r.usage, Usage::Storage { byte_hours: 0, .. }))
            .collect();
        let batch = rows.first()?.reference.clone();
        Some(Meter { batch, rows })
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

    /// Goal (Paul, 2026-12-01: told, never capped): its owner is told when
    /// its disk keeps more than twice the disk's size, by its last count;
    /// not at twice, not before its first count, never for saves alone;
    /// and what a month of it costs is a month of its daily rows.
    #[test]
    fn its_owner_is_told_past_twice_its_disk_and_what_a_month_costs() {
        let twice = 2 * DISK_VOLUME_BYTES;
        let at = |disk_bytes| Stored { at_ms: Some(T), saves_bytes: 0, disk_bytes, owed_from_ms: None };
        assert_eq!(at(twice + 1).told(), Some(ComputerNotice::StoredLarge { bytes: twice + 1, size: DISK_VOLUME_BYTES }));
        assert_eq!(at(twice).told(), None, "at twice: not told");
        assert_eq!(Stored { at_ms: None, ..at(10 * twice) }.told(), None, "never counted: not told");
        assert_eq!(Stored { saves_bytes: 10 * twice, ..at(0) }.told(), None, "saves alone: no disk");
        let book = PriceBook::defaults();
        assert_eq!(kept_monthly(GB, &book), Some(22_500), "a GB-month at R2's price with its margin");
        let day = |bytes: u64| book.price(&Usage::Storage { class: StorageClass::R2, byte_hours: bytes * 24 }).unwrap().charge;
        assert_eq!(kept_monthly(30 * GB, &book), Some(30 * day(30 * GB)), "a month is thirty of its daily rows");
        // each day's row rounds on its own (Codex on #1631: 666 MB's rows are
        // 500 µ$ a day, $0.015 a month, where its GB-month would say 14,985)
        assert_eq!((day(666_000_000), kept_monthly(666_000_000, &book)), (500, Some(15_000)));
        assert_eq!(kept_monthly(1, &book), Some(30 * day(1)), "a row charges at least what the book rounds a day to");
        assert_eq!(kept_monthly(u64::MAX, &book), None, "past what a day's row may say: none, as its count charges none");
    }

    /// Goal: its owner reads what it keeps, saves and disk together, and a
    /// month of it in the platform's words; nothing before its first count.
    #[test]
    fn its_owner_reads_what_it_keeps_and_a_month_of_it() {
        let book = PriceBook::defaults();
        let at = |saves_bytes, disk_bytes| Stored { at_ms: Some(T), saves_bytes, disk_bytes, owed_from_ms: None };
        assert_eq!(at(GB, 2_100_000_000).kept(&book), Some(ComputerKept { at: T, bytes: 3_100_000_000, text: "3.1 GB, about $0.07 a month".into() }));
        assert_eq!(at(0, 45_200_000_000).kept(&book).map(|k| k.text), Some("45.2 GB, about $1.02 a month".into()));
        assert_eq!(at(50_000_000, 0).kept(&book).map(|k| k.text), Some("50 MB, under a cent a month".into()));
        assert_eq!(at(0, 0).kept(&book).map(|k| k.text), Some("nothing yet".into()), "never \"1 MB\"");
        assert_eq!(at(666_000_000, 0).kept(&book).map(|k| k.text), Some("666 MB, about $0.02 a month".into()), "as its rows charge it");
        assert_eq!(Stored { at_ms: None, ..at(GB, GB) }.kept(&book), None);
    }

    /// A seat holder's ledger.
    fn ledger() -> (Ledger, Memory) {
        let (mut l, mut s) = (Ledger::new(T), Memory::default());
        l.set_plan(&mut s, &SetPlan { id: "plan".into(), plan: Plan::Seat }, T).unwrap();
        (l, s)
    }

    /// A batch's byte-hours, every row's.
    fn hours(m: &Meter) -> u64 {
        m.rows.iter().map(|r| if let Usage::Storage { byte_hours, .. } = r.usage { byte_hours } else { panic!("a storage row") }).sum()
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
        let cut = std::panic::catch_unwind(move || {
            let mut s = s;
            s.count(T + 3 * DAY, GB, 0)
        });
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
        let mut cut = s;
        cut.count(T + 2 * DAY, GB, 0);
        s.count(T + 2 * DAY + 3_600_000, GB, 0);
        let made = s.owed_batch(C).unwrap();
        assert_eq!(cut.owed_batch(C).unwrap().rows[0].reference, made.rows[0].reference, "the same start names it");
        assert_eq!(l.meter(&mut st, &made, T + 2 * DAY + 3_600_000, &book).unwrap().rows_new, 2, "a day and an hour: a row a day");
        assert_eq!(hours(&first) + hours(&made), GB * 49, "49 hours of a GB: once each");
    }

    /// Goal (Codex on #1597): a count over many days (a computer nothing
    /// reached for weeks, a big disk whose count waited for its sleep) is
    /// charged whole, as a row a day, each within what a ledger row holds,
    /// where one row would pass the ledger's quantity limit and be refused,
    /// the time lost. The rows are the same each time the batch is made;
    /// the last part is a day or less; past `BATCH_ROWS_MAX` days, the last
    /// that many. Method: 1 TB for 42 days and a half, on one ledger.
    #[test]
    fn a_long_count_is_a_row_a_day() {
        let tb = 1_000 * GB;
        let mut s = Stored::default();
        s.count(T, 0, 0);
        let to = T + 42 * DAY + DAY / 2;
        assert!(s.count(to, 0, tb));
        let one = byte_hours(T, to, tb);
        assert!(one > crate::price::QUANTITY_MAX, "one row would pass the ledger's limit: {one}");
        let batch = s.owed_batch(C).unwrap();
        assert_eq!((batch.rows.len(), batch.batch.as_str()), (43, batch.rows[0].reference.as_str()));
        assert_eq!(batch.rows[0].reference, format!("stored:{C}:{T}"));
        assert_eq!(batch.rows[42].reference, format!("stored:{C}:{}", T + 42 * DAY));
        assert!(batch.rows.iter().all(|r| r.at_ms == to && r.usage.validate().is_ok()));
        let total: u64 = batch.rows.iter().map(|r| if let Usage::Storage { byte_hours, .. } = r.usage { byte_hours } else { 0 }).sum();
        assert_eq!((total, hours(&Meter { batch: String::new(), rows: vec![batch.rows[42].clone()] })), (one, tb * 12), "every hour once, the last half a day");
        assert_eq!(hours(&batch), one);
        assert_eq!(s.owed_batch(C), Some(batch.clone()), "the same each time");
        let (mut l, mut st) = ledger();
        let charged = l.meter(&mut st, &batch, to, &PriceBook::defaults()).expect("charged");
        assert_eq!((charged.rows_new, charged.refused.len()), (43, 0));
        // past BATCH_ROWS_MAX days: its last that many
        let mut old = Stored::default();
        old.count(T, 0, 0);
        old.count(T + 1_500 * DAY, GB, 0);
        let rows = old.owed_batch(C).unwrap().rows;
        assert_eq!((rows.len(), rows[0].reference.clone()), (BATCH_ROWS_MAX, format!("stored:{C}:{}", T + 500 * DAY)));
    }

    /// A count reads back whole, a row owed included, in one spelling; any
    /// other row reads as none (counted afresh): another form, a number out
    /// of range (a time no count has, so no row's arithmetic overflows), a
    /// row owed from a time not before its count.
    #[test]
    fn its_row_reads_back() {
        let mut s = Stored::default();
        assert_eq!((s.text().as_str(), Stored::read("- 0 0 -")), ("- 0 0 -", Some(s)));
        s.count(T, 5, 7);
        assert_eq!(s.text(), format!("{T} 5 7 -"));
        s.count(T + DAY, 5, 7);
        assert_eq!(s.text(), format!("{} 5 7 {T}", T + DAY));
        assert_eq!(Stored::read(&s.text()), Some(s));
        let late = format!("{TIME_MAX_MS} 0 0 -");
        assert!(Stored::read(&late).is_some_and(|l| l.due_ms() > TIME_MAX_MS), "the latest time adds a day");
        for bad in ["", "{}", "- 0 0", "- 0 0 - -", "1 -1 0 -", "01 0 0 -", "1  0 0 -", "x 0 0 -", "- 0 0 1", "5 0 0 5", "5 0 0 6", "1 18446744073709551616 0 -", "-1 0 0 -", "253402300800000 0 0 -", "9223372036854775807 0 0 -", "5 0 0 -9223372036854775808"] {
            assert_eq!(Stored::read(bad), None, "{bad:?}");
        }
    }
}
