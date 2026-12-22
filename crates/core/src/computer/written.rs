//! A computer's disk writes, charged to its owner (docs/ledger.md, "A
//! computer's disk writes"; FIN-783): what its guest put in the platform's
//! bucket through the platform's route, as its daily count lists its disk
//! (`Stored`): each life's objects, under its epoch (`e<epoch>/…`, written
//! once), their bytes and their number. Priced as two keys every book
//! carries (`price::DEFAULT_DISK_WRITES`: egress for the bytes, R2's Class
//! A for the puts), so the release before, whose book lacks them, charges
//! nothing rather than reading a usage kind it does not know. Its own meta
//! row (`written`), which that release never reads.
//!
//! A life is charged what reached the bucket at each count, then again its
//! growth, until it is settled: `SETTLE_MS` after a count first saw a newer
//! life (a put in flight as its life ended, or its sleep's last, lands
//! within minutes of that newer life's start, so before it; Codex on this
//! change's first heads), at a count that charged its growth first. Lives
//! settled are never counted again, so a cleaner's deletes are no credit.
//!
//! What the platform writes by itself is never its owner's: a disk's first
//! count starts from what is there (a release before this one counted
//! nothing; a move's copy lands before its computer is on a disk, so before
//! its first count).

use crate::ledger::{Meter, MeterRow};
use crate::price::{Usage, DISK_WRITE_BYTES, DISK_WRITE_PUTS};

/// A life is settled this long after a count first saw a newer one: never
/// counted again.
pub const SETTLE_MS: i64 = 24 * 3_600_000;
/// Lives kept open at most (a computer started this many times in a day):
/// past them, the oldest are settled as they stand.
pub const OPEN_MAX: usize = 256;
/// The latest time a count keeps (Unix ms, the year 9999).
const TIME_MAX_MS: i64 = 253_402_300_799_999;

/// What a count's listing found of one life (its epoch's objects): their
/// bytes and their number.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Life {
    pub bytes: u64,
    pub objects: u64,
}

impl Life {
    /// One object of `size` bytes listed under life `epoch`, added to
    /// `lives` (by epoch, oldest first: a sorted list, which costs the
    /// cell's Wasm less than a map).
    pub fn add(lives: &mut Vec<(u64, Life)>, epoch: u64, size: u64) {
        let i = match lives.binary_search_by_key(&epoch, |(e, _)| *e) {
            Ok(i) => i,
            Err(i) => {
                lives.insert(i, (epoch, Life::default()));
                i
            }
        };
        let life = &mut lives[i].1;
        life.bytes = life.bytes.saturating_add(size);
        life.objects += 1;
    }
}

/// An open life: what of it was charged, and when a count first saw a
/// newer life (none yet: it may be the one writing).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Open {
    pub bytes: u64,
    pub objects: u64,
    pub newer_at: Option<i64>,
}

/// A count's row still owed to its owner's ledger: its number (its
/// references'), what it charges, and when it was counted. Made again the
/// same until the ledger takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Owed {
    pub n: u64,
    pub bytes: u64,
    pub objects: u64,
    pub at_ms: i64,
}

/// What a disk's writes were charged: every life up to `settled` whole and
/// settled; the lives after it (`open`), what of each was charged; the
/// number its next row takes (`n`); and its row still owed. `open` is by
/// epoch, oldest first, each once.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Written {
    pub settled: u64,
    pub open: Vec<(u64, Open)>,
    pub n: u64,
    pub owed: Option<Owed>,
}

impl Written {
    /// What its meta row says (`text`'s form); none for any other (its next
    /// count then starts afresh, charging nothing).
    pub fn read(text: &str) -> Option<Written> {
        let mut parts = text.split(' ');
        let settled = parts.next()?.parse().ok()?;
        let n = parts.next()?.parse().ok()?;
        let owed = match parts.next()? {
            "-" => None,
            o => {
                let f: Vec<&str> = o.split(':').collect();
                let at_ms = f.get(2)?.parse::<i64>().ok().filter(|at| (0..=TIME_MAX_MS).contains(at))?;
                (f.len() == 3).then_some(())?;
                Some(Owed { n, bytes: f[0].parse().ok()?, objects: f[1].parse().ok()?, at_ms })
            }
        };
        let mut open: Vec<(u64, Open)> = Vec::new();
        for life in parts {
            let f: Vec<&str> = life.split(':').collect();
            if f.len() != 4 || open.len() >= OPEN_MAX {
                return None;
            }
            let epoch: u64 = f[0].parse().ok()?;
            let newer_at = match f[3] {
                "-" => None,
                t => Some(t.parse::<i64>().ok().filter(|at| (0..=TIME_MAX_MS).contains(at))?),
            };
            // each after the one before, as `text` writes them
            if epoch <= open.last().map_or(settled, |(e, _)| *e) {
                return None;
            }
            open.push((epoch, Open { bytes: f[1].parse().ok()?, objects: f[2].parse().ok()?, newer_at }));
        }
        Some(Written { settled, open, n, owed })
    }

    /// Its meta row: `<settled> <n> <owed: bytes:objects:at, or ->
    /// <epoch:bytes:objects:newer_at, or ->…`.
    pub fn text(&self) -> String {
        let owed = self.owed.map_or("-".to_string(), |o| format!("{}:{}:{}", o.bytes, o.objects, o.at_ms));
        let mut t = format!("{} {} {owed}", self.settled, self.n);
        for (epoch, o) in &self.open {
            let newer = o.newer_at.map_or("-".to_string(), |at| at.to_string());
            t.push_str(&format!(" {epoch}:{}:{}:{newer}", o.bytes, o.objects));
        }
        t
    }

    /// A count at `now_ms` of what its disk holds, by life (`lives`: FPAC's
    /// names alone), from what was charged (`before`). Its first count
    /// (none before) starts from what is there now and charges nothing:
    /// every life listed opens at what it holds, so what any goes on
    /// writing (a late put too) is charged. A row still owed is kept as it
    /// is and sent first: nothing is counted over it. Otherwise, owed: what
    /// each life after the settled ones holds past what was charged of it;
    /// then each settled that may be, oldest first.
    pub fn count(before: Option<&Written>, lives: &[(u64, Life)], now_ms: i64) -> Written {
        Written::count_settling(before, lives, now_ms, SETTLE_MS, 0)
    }

    /// `count`, a life settled `settle_ms` after a newer one was first seen
    /// (`SETTLE_MS`; a test fleet's lever, less: its disk has nothing a day
    /// old); each life before `began` (its Durable Object's newest start,
    /// whether or not that life wrote) or before the newest listed is one a
    /// newer life followed. `lives` by epoch, oldest first (`Life::add`).
    pub fn count_settling(before: Option<&Written>, lives: &[(u64, Life)], now_ms: i64, settle_ms: i64, began: u64) -> Written {
        assert!(lives.windows(2).all(|p| p[0].0 < p[1].0), "lives are listed by epoch, each once");
        let top = lives.last().map_or(0, |(e, _)| *e).max(began);
        let first;
        let b = match before {
            Some(b) if b.owed.is_some() => return b.clone(),
            Some(b) => b,
            None => {
                let open = lives.iter().map(|(e, l)| (*e, Open { bytes: l.bytes, objects: l.objects, newer_at: None })).collect();
                first = Written { settled: lives.first().map_or(0, |(e, _)| e - 1), open, n: 0, owed: None };
                &first
            }
        };
        let mut w = Written { settled: b.settled, open: b.open.clone(), n: b.n, owed: None };
        let (mut bytes, mut objects) = (0u64, 0u64);
        for (epoch, life) in lives.iter().filter(|(e, _)| *e > b.settled) {
            let i = match w.open.binary_search_by_key(epoch, |(e, _)| *e) {
                Ok(i) => i,
                Err(i) => {
                    w.open.insert(i, (*epoch, Open::default()));
                    i
                }
            };
            let charged = &mut w.open[i].1;
            bytes = bytes.saturating_add(life.bytes.saturating_sub(charged.bytes));
            objects = objects.saturating_add(life.objects.saturating_sub(charged.objects));
            charged.bytes = charged.bytes.max(life.bytes);
            charged.objects = charged.objects.max(life.objects);
        }
        // a newer life seen: each before it starts toward settling now
        for (epoch, open) in w.open.iter_mut() {
            if *epoch < top {
                open.newer_at.get_or_insert(now_ms);
            }
        }
        // settled, oldest first, its growth charged above: SETTLE_MS after
        // a count first saw a newer life
        let mut gone = 0;
        for (i, (epoch, open)) in w.open.iter().enumerate() {
            let due = open.newer_at.is_some_and(|at| now_ms.saturating_sub(at) >= settle_ms);
            if !due && w.open.len() - i <= OPEN_MAX {
                break;
            }
            w.settled = *epoch;
            gone = i + 1;
        }
        w.open.drain(..gone);
        w.owed = (bytes > 0 || objects > 0).then_some(Owed { n: w.n, bytes, objects, at_ms: now_ms });
        w
    }

    /// Whether it holds room for one more open life (`OPEN_MAX`): a row
    /// past it would not read back (`read`), so no life of the platform's
    /// is added to a full one (Codex on PR 5).
    pub fn has_room(&self) -> bool {
        self.open.len() < OPEN_MAX
    }

    /// Life `epoch`, the platform's own (its disk's compaction,
    /// `computer::compact`), newer than any it holds, with room for it
    /// (`has_room`): open at the most there could be, so nothing it writes
    /// is ever charged; it settles as any life does.
    pub fn platform(&mut self, epoch: u64) {
        assert!(self.has_room(), "a row with room for the platform's life");
        assert!(epoch > self.open.last().map_or(self.settled, |(e, _)| *e), "the platform's life is the newest");
        self.open.push((epoch, Open { bytes: u64::MAX, objects: u64::MAX, newer_at: None }));
    }

    /// The batch that sends its row owed for computer `computer`: its bytes
    /// and its puts, under its row's number, so the same each time it is
    /// made; none with none owed.
    pub fn owed_batch(&self, computer: &str) -> Option<Meter> {
        let o = self.owed?;
        let row = |what: &str, key: &str, units: u64| MeterRow {
            reference: format!("{what}:{computer}:{}", o.n),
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
        (!rows.is_empty()).then(|| Meter { batch: format!("written:{computer}:{}", o.n), rows })
    }

    /// The owner's ledger has its row (charged now, before, or refused for
    /// good): owed no more, and its next row takes the next number.
    pub fn took(&mut self) {
        if self.owed.take().is_some() {
            self.n += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use fragment_proto::ledger::{Plan, SetPlan};

    use super::*;
    use crate::computer::testing::{owners, T};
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

    /// Lives as listed: (epoch, bytes, objects).
    fn lives(l: &[(u64, u64, u64)]) -> Vec<(u64, Life)> {
        l.iter().map(|&(e, bytes, objects)| (e, Life { bytes, objects })).collect()
    }

    /// Its open lives' epochs.
    fn epochs(w: &Written) -> Vec<u64> {
        w.open.iter().map(|(e, _)| *e).collect()
    }

    /// Its open life `epoch`.
    fn at(w: &Written, epoch: u64) -> Open {
        w.open.iter().find(|(e, _)| *e == epoch).expect("an open life").1
    }

    /// A batch's units under each key.
    fn units(m: &Meter) -> (u64, u64) {
        let of = |key: &str| m.rows.iter().filter_map(|r| if let Usage::Key { key: k, units } = &r.usage { (k == key).then_some(*units) } else { None }).sum();
        (of(DISK_WRITE_BYTES), of(DISK_WRITE_PUTS))
    }

    /// A count, its row taken.
    fn counted(w: &Written, l: &[(u64, Life)], now: i64) -> (Written, Option<(u64, u64)>) {
        let mut w = Written::count(Some(w), l, now);
        let owed = w.owed_batch(C).map(|b| units(&b));
        w.took();
        (w, owed)
    }

    /// Goal: what its guest wrote since its last count is charged, its
    /// bytes at egress's price and its objects at R2's puts', with the
    /// margin: a GB in 128 objects, $0.038364; its first count charges
    /// nothing (no write before a release that counts them). Method: counts
    /// a day apart on one ledger, each row taken.
    #[test]
    fn writes_since_the_last_count_are_charged_at_egress_and_puts() {
        let book = PriceBook::defaults();
        let (mut l, mut s) = ledger();
        // before this release: lives 1 to 3 wrote 5 GB; counted, charged nothing
        let mut w = Written::count(None, &lives(&[(1, 2 * GB, 300), (2, GB, 100), (3, 2 * GB, 200)]), T);
        assert_eq!((w.settled, epochs(&w), at(&w, 3), w.owed), (0, vec![1, 2, 3], Open { bytes: 2 * GB, objects: 200, newer_at: None }, None));
        assert_eq!(w.owed_batch(C), None);
        // life 3 writes a GB more in 128 objects, life 4 a GB in 128
        let now = lives(&[(1, 2 * GB, 300), (2, GB, 100), (3, 3 * GB, 328), (4, GB, 128)]);
        w = Written::count(Some(&w), &now, T + DAY);
        let batch = w.owed_batch(C).expect("owed");
        assert_eq!(units(&batch), (2 * GB, 256));
        assert_eq!(batch.rows.iter().map(|r| r.reference.as_str()).collect::<Vec<_>>(), [format!("written:{C}:0"), format!("puts:{C}:0")]);
        let charged = l.meter(&mut s, &owners(), &batch, T + DAY, &book).expect("charged");
        assert_eq!(charged.charged, 2 * 38_364, "$0.038364 a GB in 128 objects");
        w.took();
        // nothing new: nothing owed, and life 3, a day after life 4 was first seen, settles
        let (w, owed) = counted(&w, &now, T + 2 * DAY);
        assert_eq!((owed, w.settled, epochs(&w), w.n), (None, 3, vec![4], 1));
    }

    /// Goal (the coordinator, 12-02): what the platform writes by itself is
    /// never its owner's: a move's copy lands before its computer is on a
    /// disk, so before its first count, which charges nothing; what its own
    /// lives write after is charged. Method: a disk whose first count finds
    /// a moved /data of 5 GB.
    #[test]
    fn a_moved_computers_first_count_charges_nothing_for_the_copy() {
        let mut w = Written::count(None, &lives(&[(7, 5 * GB, 640)]), T);
        assert_eq!((w.owed, w.owed_batch(C)), (None, None), "the copy is the platform's");
        w = Written::count(Some(&w), &lives(&[(7, 5 * GB, 640), (8, 100_000_000, 12)]), T + DAY);
        assert_eq!(units(&w.owed_batch(C).unwrap()), (100_000_000, 12), "its own life after it, charged");
    }

    /// Goal (Codex on the first head): a life is charged what reached the
    /// bucket, whenever it lands: one still writing, its rest at the next
    /// count; one whose sleep died midway, what it shipped; a put in flight
    /// as a newer life began, landing after a count saw that life, at the
    /// next count; never twice. A life settles only once a newer one began
    /// and it was quiet a day; a cleaner's deletes are no credit.
    #[test]
    fn a_life_is_charged_what_reached_the_bucket_late_writes_too() {
        let mut w = Written::count(None, &lives(&[]), T);
        assert_eq!((w.settled, w.open.len()), (0, 0), "a new disk: all it writes is its own");
        // life 1 writing: 300 MB in 40 so far
        let (next, owed) = counted(&w, &lives(&[(1, 300_000_000, 40)]), T + 60_000);
        assert_eq!(owed, Some((300_000_000, 40)));
        w = next;
        // its sleep died midway with 50 MB in 7 more shipped; life 2 began; a
        // put of life 1 still in flight lands after this count saw life 2
        let (next, owed) = counted(&w, &lives(&[(1, 350_000_000, 47), (2, 10_000_000, 3)]), T + 200_000);
        assert_eq!(owed, Some((60_000_000, 10)));
        w = next;
        let late = lives(&[(1, 358_000_000, 48), (2, 10_000_000, 3)]);
        let (next, owed) = counted(&w, &late, T + DAY);
        assert_eq!(owed, Some((8_000_000, 1)), "the late put, charged");
        w = next;
        assert_eq!(w.settled, 0, "life 2 was first seen less than a day ago");
        // a day later, nothing new: life 1 settles; life 2, the newest, stays open
        let (next, owed) = counted(&w, &late, T + 2 * DAY);
        assert_eq!((owed, next.settled, epochs(&next)), (None, 1, vec![2]));
        w = next;
        // a cleaner deleted life 1's objects: no credit; and it is never counted again
        let (next, owed) = counted(&w, &lives(&[(1, 900_000_000, 90), (2, 1_000_000, 1)]), T + 3 * DAY);
        assert_eq!((owed, at(&next, 2).bytes, at(&next, 2).objects), (None, 10_000_000, 3), "settled lives are past, shrinkage no credit");
    }

    /// Goal (Codex on the second head): a life idle a day, whose last put
    /// lands behind the listing's cursor at the count that first sees a
    /// newer life, is not settled at that count: the next count, a day on,
    /// charges the put before it settles.
    #[test]
    fn a_late_put_behind_the_cursor_is_charged_before_its_life_settles() {
        let start = Written::count(None, &lives(&[(9, GB, 128)]), T);
        // idle a day; then life 10 begins as a last put of life 9 is in flight
        let (w, owed) = counted(&start, &lives(&[(9, GB, 128), (10, 1_000_000, 1)]), T + 2 * DAY);
        assert_eq!((owed, w.settled, at(&w, 9).newer_at), (Some((1_000_000, 1)), 8, Some(T + 2 * DAY)), "not settled: a newer life only now seen");
        // the next count lists the late put: charged, then life 9 settles
        let (w, owed) = counted(&w, &lives(&[(9, GB + 16, 129), (10, 1_000_000, 1)]), T + 3 * DAY);
        assert_eq!((owed, w.settled), (Some((16, 1)), 9));
    }

    /// Goal (Codex on the third head): a disk's first count opens every
    /// life it lists at what it holds, charging nothing: a late put of a
    /// life a newer one followed, landing behind that listing's cursor, is
    /// charged at the next count. And a life is followed by every start
    /// after it, written or not (its DO's newest, `began`): it settles a
    /// day after, though nothing newer is listed.
    #[test]
    fn a_first_count_keeps_late_puts_and_a_silent_start_settles_its_life() {
        let first = Written::count(None, &lives(&[(9, GB, 128), (10, 1_000_000, 1)]), T);
        assert_eq!((first.owed, first.settled, at(&first, 9).newer_at), (None, 8, Some(T)));
        let (w, owed) = counted(&first, &lives(&[(9, GB + 16, 129), (10, 1_000_000, 1)]), T + DAY);
        assert_eq!((owed, w.settled), (Some((16, 1)), 9), "the late put, charged, then life 9 settled");
        // lives 10 and 11 woke and slept writing nothing: life 9 listed newest
        let start = Written::count(None, &lives(&[(9, GB, 128)]), T);
        let w = Written::count_settling(Some(&start), &lives(&[(9, GB, 128)]), T + 1, SETTLE_MS, 11);
        assert_eq!(at(&w, 9).newer_at, Some(T + 1), "followed by start 11");
        let w = Written::count_settling(Some(&w), &lives(&[(9, GB, 128)]), T + 1 + DAY, SETTLE_MS, 11);
        assert_eq!((w.settled, w.open.len()), (9, 0));
    }

    /// Goal: a test fleet's count settles at once (its lever's window, 0):
    /// each life its growth charged, then every life but the newest settled.
    #[test]
    fn a_test_fleets_count_settles_at_once() {
        let start = Written::count(None, &lives(&[(1, GB, 128)]), T);
        let w = Written::count_settling(Some(&start), &lives(&[(1, GB + 5, 129), (2, 7, 1), (3, 9, 1)]), T + 1, 0, 0);
        assert_eq!((units(&w.owed_batch(C).unwrap()), w.settled, epochs(&w)), ((21, 3), 2, vec![3]));
    }

    /// Goal (replay, restart): its row owed is made again the same until
    /// the ledger takes it: sent twice, charged once; read back from its
    /// meta row, the same batch; a count while it is owed counts nothing
    /// over it; a count cut before its write is made again the same. Its
    /// meta row in any other form reads as none.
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
        let first = l.meter(&mut s, &owners(), &batch, T + DAY, &book).unwrap();
        // its answer lost: read back, sent again, charged once
        let again = Written::read(&w.text()).expect("its row reads back");
        assert_eq!(again, w);
        assert_eq!(again.owed_batch(C), Some(batch.clone()));
        let replayed = l.meter(&mut s, &owners(), &again.owed_batch(C).unwrap(), T + DAY + 60_000, &book).unwrap();
        assert_eq!((first.charged, replayed.rows_new), (38_364, first.rows_new), "the same answer: charged once");
        // still owed, a later count adds nothing over it
        assert_eq!(Written::count(Some(&w), &lives(&[(1, GB, 128), (2, 2 * GB, 256)]), T + 2 * DAY), w);
        // taken: its next row takes the next number
        let mut taken = w.clone();
        taken.took();
        assert_eq!((taken.n, taken.owed), (1, None));
        assert_eq!(Written::read(&taken.text()), Some(taken));
        for bad in ["", "1", "1 2", "1 2 x", "1 2 3:4", "1 2 - 1:2:3:-", "1 2 - 5:2:3", "1 2 - 5:2:3:- 5:2:3:-", "1 2 - 6:2:3:- 5:2:3:-", "1 2 - 5:2:3:x", "1 2 3:4:-5", "1 2 3:4:253402300800000"] {
            assert_eq!(Written::read(bad), None, "{bad:?}");
        }
        assert_eq!(Written::read("4 0 -"), Some(Written { settled: 4, ..Written::default() }));
    }

    /// Goal: what the platform's own life writes (a disk's compaction) is
    /// never charged, its owner's lives before and after it are, and it
    /// settles as any life does. Method: a life marked the platform's
    /// before it writes, counted over three days.
    #[test]
    fn the_platforms_own_life_is_never_charged() {
        let mut w = Written::count(None, &lives(&[(1, GB, 128)]), T);
        w.platform(2);
        assert_eq!(Written::read(&w.text()), Some(w.clone()), "its row reads back");
        let (w, owed) = counted(&w, &lives(&[(1, GB + 16, 129), (2, 5 * GB, 640)]), T + DAY);
        assert_eq!(owed, Some((16, 1)), "its owner's late put, and nothing of the compaction's 5 GB");
        let (w, owed) = counted(&w, &lives(&[(1, GB + 16, 129), (2, 6 * GB, 700), (3, GB, 128)]), T + 2 * DAY);
        assert_eq!((owed, w.settled), (Some((GB, 128)), 1), "the next life's writes alone");
        let (w, owed) = counted(&w, &lives(&[(2, 6 * GB, 700), (3, GB, 128)]), T + 3 * DAY);
        assert_eq!((owed, w.settled, epochs(&w)), (None, 2, vec![3]), "settled a day after a newer life, as any");
    }

    /// Goal: a row holding `OPEN_MAX` open lives takes no life of the
    /// platform's, which would make it one that does not read back; one
    /// short of it does, and reads back. Method: rows of each size.
    #[test]
    fn a_full_row_takes_no_life_of_the_platforms() {
        let full = Written { open: (1..=OPEN_MAX as u64).map(|e| (e, Open::default())).collect(), ..Written::default() };
        assert!(!full.has_room());
        assert_eq!(Written::read(&full.text()).as_ref(), Some(&full), "a full row reads back");
        let mut short = Written { open: (1..OPEN_MAX as u64).map(|e| (e, Open::default())).collect(), ..Written::default() };
        assert!(short.has_room());
        short.platform(OPEN_MAX as u64 + 7);
        assert_eq!(Written::read(&short.text()), Some(short), "the platform's life added, the row reads back");
    }

    /// Goal: a listing, in its names' order (`e10/…` before `e9/…`), sums
    /// each life once, by epoch. Method: objects added as R2 lists them.
    #[test]
    fn a_listing_in_its_names_order_sums_each_life_once() {
        let mut l = Vec::new();
        for (epoch, size) in [(10, 8), (100, 1), (10, 2), (9, 4), (9, 4)] {
            Life::add(&mut l, epoch, size);
        }
        assert_eq!(l, lives(&[(9, 8, 2), (10, 10, 2), (100, 1, 1)]));
    }
}
