//! A computer's disk writes, charged to its owner (docs/ledger.md, "A
//! computer's disk writes"; FIN-783): what its guest put in the platform's
//! bucket through the platform's route, as its daily count lists its disk
//! (`Stored`): each life's objects, under its epoch (`e<epoch>/…`, written
//! once and fenced to that life), their bytes and their number, since what
//! its last count charged. Priced as two keys every book carries
//! (`price::DEFAULT_DISK_WRITES`: egress for the bytes, R2's Class A for
//! the puts), so the release before, whose book lacks them, charges
//! nothing rather than reading a usage kind it does not know. Its own meta
//! row (`written`), which that release never reads.
//!
//! What the platform writes by itself is never its owner's: a count before
//! a disk's first (a release before this one counted nothing; a move's copy
//! lands before its computer is on a disk, so before its first count) is
//! where its charges start.

use std::collections::BTreeMap;

use crate::ledger::{Meter, MeterRow};
use crate::price::{Usage, DISK_WRITE_BYTES, DISK_WRITE_PUTS};

/// The latest time a count keeps (Unix ms, the year 9999).
const TIME_MAX_MS: i64 = 253_402_300_799_999;

/// What a count's listing found of one life (its epoch's objects).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Life {
    pub bytes: u64,
    pub objects: u64,
}

/// A count's row still owed to its owner's ledger: what it charges (`bytes`,
/// `objects`), from what was charged before (its references'), counted at
/// `at_ms`. Made again the same until the ledger takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Owed {
    pub from_epoch: u64,
    pub from_bytes: u64,
    pub from_objects: u64,
    pub bytes: u64,
    pub objects: u64,
    pub at_ms: i64,
}

/// What a disk's writes were charged up to: the newest life a count charged
/// (its epoch) and how much of it, every life before it charged whole or
/// before its first count; and its row still owed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Written {
    pub epoch: u64,
    pub bytes: u64,
    pub objects: u64,
    pub owed: Option<Owed>,
}

impl Written {
    /// What its meta row says: three numbers, or nine with a row owed; none
    /// for any other (its next count then starts afresh, charging nothing).
    pub fn read(text: &str) -> Option<Written> {
        let n: Vec<&str> = text.split(' ').collect();
        let u = |i: usize| n[i].parse::<u64>().ok();
        let frontier = |w: Option<Owed>| Some(Written { epoch: u(0)?, bytes: u(1)?, objects: u(2)?, owed: w });
        match n.len() {
            3 => frontier(None),
            9 => {
                let at_ms = n[8].parse::<i64>().ok().filter(|at| (0..=TIME_MAX_MS).contains(at))?;
                frontier(Some(Owed { from_epoch: u(3)?, from_bytes: u(4)?, from_objects: u(5)?, bytes: u(6)?, objects: u(7)?, at_ms }))
            }
            _ => None,
        }
    }

    /// Its meta row (`read`'s form).
    pub fn text(&self) -> String {
        let head = format!("{} {} {}", self.epoch, self.bytes, self.objects);
        match self.owed {
            None => head,
            Some(o) => format!("{head} {} {} {} {} {} {}", o.from_epoch, o.from_bytes, o.from_objects, o.bytes, o.objects, o.at_ms),
        }
    }

    /// A count at `now_ms` of what its disk holds, by life (`lives`: FPAC's
    /// names alone), from what was charged (`before`). Its first count
    /// (none before) starts from what is there now and charges nothing. A
    /// row still owed is kept as it is and sent first: nothing is counted
    /// over it. Otherwise, owed: what lives after the newest charged hold,
    /// and what that one holds past what was charged of it (a life still
    /// writing, or one its sleep left part shipped); lives before it are
    /// charged already, and what a cleaner deleted is never a credit.
    pub fn count(before: Option<&Written>, lives: &BTreeMap<u64, Life>, now_ms: i64) -> Written {
        let newest = lives.iter().next_back().map(|(e, l)| (*e, *l)).unwrap_or_default();
        let Some(b) = before else {
            return Written { epoch: newest.0, bytes: newest.1.bytes, objects: newest.1.objects, owed: None };
        };
        if b.owed.is_some() {
            return *b;
        }
        let at = lives.get(&b.epoch).copied().unwrap_or_default();
        let (mut bytes, mut objects) = (at.bytes.saturating_sub(b.bytes), at.objects.saturating_sub(b.objects));
        for life in lives.range(b.epoch.saturating_add(1)..).map(|(_, l)| l) {
            bytes = bytes.saturating_add(life.bytes);
            objects = objects.saturating_add(life.objects);
        }
        let (epoch, upto) = if newest.0 > b.epoch { (newest.0, newest.1) } else { (b.epoch, Life { bytes: b.bytes.max(at.bytes), objects: b.objects.max(at.objects) }) };
        let owed = (bytes > 0 || objects > 0).then_some(Owed { from_epoch: b.epoch, from_bytes: b.bytes, from_objects: b.objects, bytes, objects, at_ms: now_ms });
        Written { epoch, bytes: upto.bytes, objects: upto.objects, owed }
    }

    /// The batch that sends its row owed for computer `computer`: its bytes
    /// and its puts, each under where the count started from, so the same
    /// each time it is made; none with none owed.
    pub fn owed_batch(&self, computer: &str) -> Option<Meter> {
        let o = self.owed?;
        let from = format!("{computer}:{}:{}:{}", o.from_epoch, o.from_bytes, o.from_objects);
        let row = |what: &str, key: &str, units: u64| MeterRow {
            reference: format!("{what}:{from}"),
            usage: Usage::Key { key: key.to_string(), units },
            fragment: None,
            agent: None,
            computer: Some(computer.to_string()),
            at_ms: o.at_ms,
        };
        let rows: Vec<MeterRow> = [row("written", DISK_WRITE_BYTES, o.bytes), row("puts", DISK_WRITE_PUTS, o.objects)]
            .into_iter()
            .filter(|r| matches!(r.usage, Usage::Key { units, .. } if units > 0))
            .collect();
        (!rows.is_empty()).then(|| Meter { batch: format!("written:{from}"), rows })
    }

    /// The owner's ledger has its row (charged now, before, or refused for
    /// good): owed no more.
    pub fn took(&mut self) {
        self.owed = None;
    }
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
    const DAY: i64 = 24 * 3_600_000;

    fn ledger() -> (Ledger, Memory) {
        let (mut l, mut s) = (Ledger::new(T), Memory::default());
        l.set_plan(&mut s, &SetPlan { id: "plan".into(), plan: Plan::Seat }, T).unwrap();
        (l, s)
    }

    fn lives(l: &[(u64, u64, u64)]) -> BTreeMap<u64, Life> {
        l.iter().map(|&(e, bytes, objects)| (e, Life { bytes, objects })).collect()
    }

    /// A batch's units under each key.
    fn units(m: &Meter) -> (u64, u64) {
        let of = |key: &str| m.rows.iter().filter_map(|r| if let Usage::Key { key: k, units } = &r.usage { (k == key).then_some(*units) } else { None }).sum();
        (of(DISK_WRITE_BYTES), of(DISK_WRITE_PUTS))
    }

    /// Goal: what its guest wrote since its last count is charged, its
    /// bytes at egress's price and its objects at R2's puts', with the
    /// margin: a GB in 128 objects, $0.038364; its first count charges
    /// nothing (no write before a release that counts them). Method: three
    /// counts a day apart on one ledger, each row taken.
    #[test]
    fn writes_since_the_last_count_are_charged_at_egress_and_puts() {
        let book = PriceBook::defaults();
        let (mut l, mut s) = ledger();
        // before this release: lives 1 to 3 wrote 5 GB; counted, charged nothing
        let mut w = Written::count(None, &lives(&[(1, 2 * GB, 300), (2, GB, 100), (3, 2 * GB, 200)]), T);
        assert_eq!((w.epoch, w.bytes, w.objects, w.owed), (3, 2 * GB, 200, None));
        assert_eq!(w.owed_batch(C), None);
        // life 3 writes 1 GB more in 128 objects, life 4 a GB in 128
        w = Written::count(Some(&w), &lives(&[(1, 2 * GB, 300), (2, GB, 100), (3, 3 * GB, 328), (4, GB, 128)]), T + DAY);
        let batch = w.owed_batch(C).expect("owed");
        assert_eq!(units(&batch), (2 * GB, 256));
        assert_eq!(batch.rows.iter().map(|r| r.reference.as_str()).collect::<Vec<_>>(), [format!("written:{C}:3:{}:200", 2 * GB), format!("puts:{C}:3:{}:200", 2 * GB)]);
        let charged = l.meter(&mut s, &batch, T + DAY, &book).expect("charged");
        assert_eq!(charged.charged, 2 * 38_364, "$0.038364 a GB in 128 objects");
        w.took();
        assert_eq!((w.epoch, w.bytes, w.objects, w.owed), (4, GB, 128, None));
        // nothing new: nothing owed
        w = Written::count(Some(&w), &lives(&[(3, 3 * GB, 328), (4, GB, 128)]), T + 2 * DAY);
        assert_eq!((w.owed, w.owed_batch(C)), (None, None));
    }

    /// Goal (the coordinator, 12-02): what the platform writes by itself is
    /// never its owner's: a move's copy lands before its computer is on a
    /// disk, so before its first count, which charges nothing; what its own
    /// lives write after is charged. Method: a disk whose first count finds
    /// a moved /data of 5 GB.
    #[test]
    fn a_moved_computers_first_count_charges_nothing_for_the_copy() {
        let copy = lives(&[(7, 5 * GB, 640)]);
        let mut w = Written::count(None, &copy, T);
        assert_eq!((w.owed, w.owed_batch(C)), (None, None), "the copy is the platform's");
        w = Written::count(Some(&w), &lives(&[(7, 5 * GB, 640), (8, 100_000_000, 12)]), T + DAY);
        assert_eq!(units(&w.owed_batch(C).unwrap()), (100_000_000, 12), "its own life after it, charged");
    }

    /// Goal: a life is charged what reached the bucket, whenever it is
    /// counted: one still writing, its rest at the next count; one whose
    /// sleep died midway, what it shipped before (its next start fences it:
    /// nothing more lands under its epoch). Never a credit: a count that
    /// finds less (a cleaner deleted superseded objects) owes nothing for
    /// it, and lives before the newest charged are not counted again.
    #[test]
    fn a_life_is_charged_what_reached_the_bucket() {
        let mut w = Written::count(None, &lives(&[]), T);
        assert_eq!((w.epoch, w.bytes, w.objects), (0, 0, 0), "a new disk: all it writes is its own");
        // life 1 writing: 300 MB in 40 so far
        w = Written::count(Some(&w), &lives(&[(1, 300_000_000, 40)]), T + DAY);
        assert_eq!(units(&w.owed_batch(C).unwrap()), (300_000_000, 40));
        w.took();
        // its sleep died midway: 50 MB in 7 more reached the bucket, then life 2
        w = Written::count(Some(&w), &lives(&[(1, 350_000_000, 47), (2, 10_000_000, 3)]), T + 2 * DAY);
        assert_eq!(units(&w.owed_batch(C).unwrap()), (60_000_000, 10));
        w.took();
        // a cleaner deleted life 1's superseded objects: no credit, nothing owed
        w = Written::count(Some(&w), &lives(&[(1, 1_000_000, 2), (2, 10_000_000, 3)]), T + 3 * DAY);
        assert_eq!(w.owed, None);
        // a life before the newest charged is never counted again
        w = Written::count(Some(&w), &lives(&[(1, 900_000_000, 90), (2, 10_000_000, 3)]), T + 4 * DAY);
        assert_eq!(w.owed, None);
    }

    /// Goal (replay, restart): its row owed is made again the same until
    /// the ledger takes it: sent twice, charged once; read back from its
    /// meta row, the same batch; a count while it is owed counts nothing
    /// over it; a count cut before its write is made again from the same
    /// start. Its meta row in any other form reads as none.
    #[test]
    fn its_row_owed_is_the_same_until_taken() {
        let book = PriceBook::defaults();
        let (mut l, mut s) = ledger();
        let start = Written::count(None, &lives(&[(1, GB, 128)]), T);
        let now = lives(&[(1, GB, 128), (2, GB, 128)]);
        let w = Written::count(Some(&start), &now, T + DAY);
        // cut before its write, counted again: the same row
        assert_eq!(Written::count(Some(&start), &now, T + DAY).owed_batch(C), w.owed_batch(C));
        let batch = w.owed_batch(C).unwrap();
        let first = l.meter(&mut s, &batch, T + DAY, &book).unwrap();
        // its answer lost: read back, sent again, charged once
        let again = Written::read(&w.text()).expect("its row reads back");
        assert_eq!(again, w);
        assert_eq!(again.owed_batch(C), Some(batch.clone()));
        let replayed = l.meter(&mut s, &again.owed_batch(C).unwrap(), T + DAY + 60_000, &book).unwrap();
        assert_eq!((first.charged, replayed.rows_new), (38_364, first.rows_new), "the same answer: charged once");
        // still owed, a later count adds nothing over it
        assert_eq!(Written::count(Some(&w), &lives(&[(1, GB, 128), (2, 2 * GB, 256)]), T + 2 * DAY), w);
        for bad in ["", "1 2", "1 2 3 4", "x 2 3", "1 2 3 1 1 1 1 1 -5", "1 2 3 1 1 1 1 1 253402300800000"] {
            assert_eq!(Written::read(bad), None, "{bad:?}");
        }
        assert_eq!(Written::read("4 5 6"), Some(Written { epoch: 4, bytes: 5, objects: 6, owed: None }));
    }
}
