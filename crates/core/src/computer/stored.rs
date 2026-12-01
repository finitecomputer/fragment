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

use serde::{Deserialize, Serialize};

use crate::computer::limits::STORED_EVERY_MS;
use crate::ledger::{Meter, MeterRow};
use crate::price::{StorageClass, Usage};

const HOUR_MS: u128 = 3_600_000;

/// What a computer last counted of what it keeps in the bucket, and whether
/// that count's row is still owed to its owner's ledger. Its own meta row
/// (`stored`), which a release from before it never reads: plain numbers,
/// the row made again from them as it is sent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stored {
    /// When it last counted (Unix ms): the next row charges from here.
    /// None: it never counted, so its first count charges nothing (time
    /// before a release that counts is not charged).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<i64>,
    /// What that count found: its saves' archives (`Saves::stored_bytes`).
    #[serde(default)]
    pub saves_bytes: u64,
    /// And its disk's objects, as the bucket lists them.
    #[serde(default)]
    pub disk_bytes: u64,
    /// The count before it, when that count's row (from it to `at_ms`, of
    /// these bytes) is still owed: one at a time, sent before any count
    /// after it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owed_from_ms: Option<i64>,
}

impl Stored {
    /// What a meta row says, none counted for one this release cannot read
    /// (its next count starts afresh, charging nothing for the time before).
    pub fn read(text: &str) -> Option<Stored> {
        serde_json::from_str(text).ok()
    }

    /// Its meta row.
    pub fn text(&self) -> String {
        serde_json::to_string(self).expect("a count serializes")
    }

    /// When it next counts: at once when it never has, else a day after its
    /// last count. A row owed is sent first, whenever its alarm runs.
    pub fn due_ms(&self) -> i64 {
        match self.at_ms {
            None => i64::MIN,
            Some(at) => at.saturating_add(STORED_EVERY_MS),
        }
    }

    /// A count of `saves_bytes` and `disk_bytes` at `now_ms`: true when it
    /// left a row owed (`owed_batch`), charging them for the time since the
    /// last count. None owed for its first count, for one that counted
    /// under a byte-hour, and for a clock that went back (the last count is
    /// kept: the next charges from it). Asked only with no row owed: each
    /// row goes before a count after it is made.
    pub fn count(&mut self, now_ms: i64, saves_bytes: u64, disk_bytes: u64) -> bool {
        assert!(self.owed_from_ms.is_none(), "a row owed is sent before the next count");
        if self.at_ms.is_some_and(|from| now_ms <= from) {
            return false;
        }
        let owed_from_ms = self.at_ms.filter(|from| byte_hours(*from, now_ms, saves_bytes.saturating_add(disk_bytes)) > 0);
        *self = Stored { at_ms: Some(now_ms), saves_bytes, disk_bytes, owed_from_ms };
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
        let mut cut = s;
        cut.count(T + 2 * DAY, GB, 0);
        s.count(T + 2 * DAY + 3_600_000, GB, 0);
        let made = s.owed_batch(C).unwrap();
        assert_eq!(cut.owed_batch(C).unwrap().rows[0].reference, made.rows[0].reference, "the same start names it");
        assert_eq!(l.meter(&mut st, &made, T + 2 * DAY + 3_600_000, &book).unwrap().rows_new, 1);
        assert_eq!(hours(&first) + hours(&made), GB * 49, "49 hours of a GB: once each");
    }

    /// A release from before it reads none of it; a count from this one
    /// reads back whole, a row owed included; one that is not a count reads
    /// as none.
    #[test]
    fn its_row_reads_back() {
        assert_eq!(Stored::read("{}"), Some(Stored::default()));
        let mut s = Stored::default();
        s.count(T, 5, 7);
        assert_eq!(s.text(), format!(r#"{{"atMs":{T},"savesBytes":5,"diskBytes":7}}"#));
        s.count(T + DAY, 5, 7);
        assert_eq!(Stored::read(&s.text()), Some(s));
        assert_eq!(Stored::read("not a count"), None);
    }
}
