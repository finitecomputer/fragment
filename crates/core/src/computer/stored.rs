//! What a computer keeps in the platform's bucket, as its owner's ledger is
//! charged for it (docs/ledger.md, "Who pays"; FIN-783): its saves'
//! archives and its disk's objects, as `Usage::Storage { class: R2 }`, the
//! usage a fragment's blobs are charged as, at the same price (Paul,
//! 2026-12-01: R2's list price and the margin, one rule for both).
//!
//! Its Durable Object counts them once a day (`STORED_EVERY_MS`), asleep or
//! awake, and charges the bytes it counts for the time since its last count:
//! one row a count, under the count before it (`stored:<computer>:<from>`).
//! The row is kept with the count, in the one write that moves the count on
//! (`Stored::count`), and sent until its owner's ledger has it
//! (`Stored::took`): a count lost before that write is made again from the
//! same start, and a row sent again is the same row, which the ledger
//! charges once. So each hour is charged once, whatever is cut where.

use serde::{Deserialize, Serialize};

use crate::computer::limits::STORED_EVERY_MS;
use crate::ledger::{Meter, MeterRow};
use crate::price::{StorageClass, Usage};

const HOUR_MS: u128 = 3_600_000;

/// What a computer last counted of what it keeps in the bucket, and the
/// row that count made until its owner's ledger has it. Its own meta row
/// (`stored`), which a release from before it never reads.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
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
    /// The row that count made, until its owner's ledger has it: one at a
    /// time, sent before any count after it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owed: Option<MeterRow>,
}

impl Stored {
    /// When it next counts: at once when it never has, else a day after its
    /// last count. A row owed is sent first, whenever its alarm runs.
    pub fn due_ms(&self) -> i64 {
        match self.at_ms {
            None => i64::MIN,
            Some(at) => at.saturating_add(STORED_EVERY_MS),
        }
    }

    /// A count of `saves_bytes` and `disk_bytes` at `now_ms` for computer
    /// `computer`: the row charging them for the time since the last count
    /// (owed until `took`), if any. None for its first count, for one that
    /// counted nothing, and for a clock that went back (the last count's
    /// time is kept: the next charges from it). Asked only with no row
    /// owed: each row goes before a count after it is made.
    pub fn count(&mut self, computer: &str, now_ms: i64, saves_bytes: u64, disk_bytes: u64) -> Option<MeterRow> {
        assert!(self.owed.is_none(), "a row owed is sent before the next count");
        let row = match self.at_ms {
            None => None,
            Some(from) if now_ms <= from => return None,
            Some(from) => stored_row(computer, from, now_ms, saves_bytes.saturating_add(disk_bytes)),
        };
        *self = Stored { at_ms: Some(now_ms), saves_bytes, disk_bytes, owed: row.clone() };
        row
    }

    /// The owner's ledger has row `reference` (charged now, before, or
    /// refused for good): it is owed no more.
    pub fn took(&mut self, reference: &str) {
        if self.owed.as_ref().is_some_and(|r| r.reference == reference) {
            self.owed = None;
        }
    }

    /// The batch that sends the row owed: one row, named as it is.
    pub fn owed_batch(&self) -> Option<Meter> {
        self.owed.as_ref().map(|r| Meter { batch: r.reference.clone(), rows: vec![r.clone()] })
    }
}

/// The row charging `bytes` kept from `from_ms` to `to_ms`, none when that
/// is no byte-hour.
fn stored_row(computer: &str, from_ms: i64, to_ms: i64, bytes: u64) -> Option<MeterRow> {
    let elapsed = u128::try_from(to_ms - from_ms).ok()?;
    let byte_hours = u64::try_from(u128::from(bytes) * elapsed / HOUR_MS).unwrap_or(u64::MAX);
    (byte_hours > 0).then(|| MeterRow {
        reference: format!("stored:{computer}:{from_ms}"),
        usage: Usage::Storage { class: StorageClass::R2, byte_hours },
        fragment: None,
        agent: None,
        computer: Some(computer.to_string()),
        at_ms: to_ms,
    })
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

    /// Goal: a computer's saves and disk are charged their byte-hours since
    /// the last count, at the book's R2 price with its margin, the price a
    /// fragment's blobs are charged; its first count charges nothing.
    /// Method: three counts a day apart, each row taken, on one ledger.
    #[test]
    fn a_day_kept_is_charged_at_r2s_price() {
        let mut s = Stored::default();
        assert_eq!(s.due_ms(), i64::MIN, "never counted: due at once");
        assert_eq!(s.count(C, T, 2 * GB, 0), None, "its first count charges nothing");
        assert_eq!((s.at_ms, s.saves_bytes, s.due_ms()), (Some(T), 2 * GB, T + DAY));
        let row = s.count(C, T + DAY, 2 * GB, 28 * GB).expect("a day of 30 GB");
        assert_eq!(row.reference, format!("stored:{C}:{T}"));
        assert_eq!(row.usage, Usage::Storage { class: StorageClass::R2, byte_hours: 30 * GB * 24 });
        assert_eq!((row.computer.as_deref(), row.at_ms, row.fragment.clone()), (Some(C), T + DAY, None));
        assert_eq!(s.owed.as_ref(), Some(&row), "owed with the count that made it");
        let (mut l, mut st) = ledger();
        let book = PriceBook::defaults();
        let charged = l.meter(&mut st, &s.owed_batch().unwrap(), T + DAY, &book).expect("charged");
        // 30 GB for a day: a thirtieth of a GB-month of 30 GB, at $0.015 and half again
        assert_eq!(charged.charged, book.price(&row.usage).unwrap().charge);
        assert_eq!(charged.charged, 22_500, "30 GB-days at $0.0225 a GB-month");
        s.took(&row.reference);
        assert_eq!(s.owed, None);
        let next = s.count(C, T + 2 * DAY, 0, 30 * GB).expect("the next day");
        assert_eq!(next.reference, format!("stored:{C}:{}", T + DAY), "each row under the count before it");
    }

    /// Invalid: a count of nothing kept makes no row but moves the count
    /// on (that time had nothing to charge); a clock that went back makes
    /// none and keeps the count where it was; a row is never made while
    /// one is owed.
    #[test]
    fn nothing_kept_and_a_clock_gone_back_charge_nothing() {
        let mut s = Stored::default();
        s.count(C, T, 0, 0);
        assert_eq!(s.count(C, T + DAY, 0, 0), None);
        assert_eq!(s.at_ms, Some(T + DAY), "nothing kept that day: the count moves on");
        assert_eq!(s.count(C, T + DAY - 1, GB, 0), None);
        assert_eq!((s.at_ms, s.saves_bytes), (Some(T + DAY), 0), "a clock gone back: the count kept");
        // under a byte-hour: no row, and the time counted
        assert_eq!(s.count(C, T + DAY + 1, 1, 0), None);
        assert_eq!(s.at_ms, Some(T + DAY + 1));
        s.count(C, T + 2 * DAY, GB, 0).expect("a row");
        let cut = std::panic::catch_unwind(move || s.clone().count(C, T + 3 * DAY, GB, 0));
        assert!(cut.is_err(), "a count while a row is owed is a bug");
    }

    /// Replay and restart: a row sent again (its answer lost) is charged
    /// once; a row owed outlives its object's restart (it is kept with the
    /// count); a count lost before it was kept (its object cut before the
    /// write) is made again from the same start, so the hours between are
    /// charged once, never twice and never missed. Method: the counts an
    /// object makes through each cut, on one ledger, the bytes charged
    /// summed against the hours kept.
    #[test]
    fn each_hour_is_charged_once_whatever_is_cut() {
        let (mut l, mut st) = ledger();
        let book = PriceBook::defaults();
        let mut s = Stored::default();
        s.count(C, T, GB, 0);
        // a day: its row made, then its send's answer lost
        let first = s.count(C, T + DAY, GB, 0).expect("a row");
        let sent = l.meter(&mut st, &s.owed_batch().unwrap(), T + DAY, &book).unwrap();
        // the object restarts: its count, and the row owed, read back
        let mut s: Stored = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(s.owed.as_ref(), Some(&first), "the row owed is read back");
        let again = l.meter(&mut st, &s.owed_batch().unwrap(), T + DAY + 60_000, &book).unwrap();
        assert_eq!((again.charged, again.rows_new), (sent.charged, sent.rows_new), "the same batch answers as it did");
        s.took(&first.reference);
        // the next count is cut before it is kept: the one after it charges from the same start
        let mut cut = s.clone();
        let lost = cut.count(C, T + 2 * DAY, GB, 0).unwrap();
        let made = s.count(C, T + 2 * DAY + 3_600_000, GB, 0).unwrap();
        assert_eq!(lost.reference, made.reference, "the same start names it");
        let second = l.meter(&mut st, &s.owed_batch().unwrap(), T + 2 * DAY + 3_600_000, &book).unwrap();
        assert_eq!(second.rows_new, 1);
        s.took(&made.reference);
        let kept_hours: u64 = [first, made].iter().map(|r| if let Usage::Storage { byte_hours, .. } = r.usage { byte_hours } else { 0 }).sum();
        assert_eq!(kept_hours, GB * 49, "49 hours of a GB: once each");
        // and a row its ledger never takes is not resent forever: taken is taken
        s.took("stored:elsewhere:1");
        assert_eq!(s.owed, None);
    }

    /// A release from before it reads none of it, and a stored count from
    /// this one reads back whole, a row owed included.
    #[test]
    fn its_row_reads_back() {
        assert_eq!(serde_json::from_str::<Stored>("{}").unwrap(), Stored::default());
        let mut s = Stored::default();
        s.count(C, T, 5, 7);
        assert_eq!(serde_json::to_string(&s).unwrap(), format!(r#"{{"atMs":{T},"savesBytes":5,"diskBytes":7}}"#));
    }
}
