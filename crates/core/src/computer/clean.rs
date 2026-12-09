//! The cleaner's plan (docs/computers.md, "A disk"; FIN-783): which of a
//! sleeping disk's objects no head it may open from needs, so the platform
//! deletes them (finitecomputer/fpac docs/design.md, "The cleaner", at the
//! v0.1.3 our images pin). Planned from the heads its Computer DO stores,
//! never from a guest's word: a guest that could delete could destroy its
//! own past, and one that lied could have the platform delete what a kept
//! checkpoint needs. Pure: the cleaner Worker (cell/src/cleaner.rs) lists,
//! reads and deletes.
//!
//! Kept, by FPAC's rule (`fpac_format::plan_deletes`):
//! - the head's checkpoint and the `KEPT_CHECKPOINTS - 1` before it in the
//!   chain's order (FPAC's `fpac_store::clean::kept_checkpoints`), and the
//!   checkpoint of the head a start falls back to (`back`, which a life
//!   that checkpointed often may have pushed out of those three);
//! - everything each names (its pages, live segments, pack and crash pack),
//!   and the segments a replay from it reads;
//! - every object of the oldest of those two heads' lives and of every
//!   later life (a life still writing, or one a replay reads);
//! - every object younger than `CLEAN_AGE_MS_MIN`.
//!
//! Everything else of FPAC's naming under the disk's prefix goes, at most
//! `DELETES_MAX` a pass. A pass that cannot tell (a head with no checkpoint,
//! a kept checkpoint missing from its listing) plans nothing.

pub use fpac_format::Checkpoint;

use crate::computer::fpac::Head;
use crate::computer::limits::STORED_CLEAN_MS;

/// A checkpoint's object, at most: FPAC's own bound.
pub const CHECKPOINT_BYTES_MAX: u64 = fpac_format::limits::CHECKPOINT_BYTES_MAX;

/// A checkpoint as a pass reads it from its object `name` (`e5/c3`), a
/// sealed disk's too: authenticated, not sealed, so read without its key
/// (FPAC's `decode_checkpoint_unverified`; its object's SHA-256 is checked
/// before, `Kept::sum`). One that says it is another (misfiled) is no
/// checkpoint to plan from, as FPAC's open refuses it.
pub fn read_checkpoint(name: &str, body: &[u8]) -> Result<Checkpoint, String> {
    let c = fpac_format::decode_checkpoint_unverified(body).map_err(|e| e.to_string())?;
    match fpac_format::checkpoint_name(c.epoch, c.seq) == name {
        true => Ok(c),
        false => Err(format!("it says it is {}", fpac_format::checkpoint_name(c.epoch, c.seq))),
    }
}

/// Checkpoints kept up to the head's: FPAC's `KEPT_CHECKPOINTS`.
pub const KEPT_CHECKPOINTS: usize = 3;
/// Objects younger than this are never deleted: FPAC's `CLEAN_AGE_MS_MIN`
/// (a replay, or a life still writing, may need them; R2 promises no bound
/// on a put in flight).
pub const CLEAN_AGE_MS_MIN: i64 = 24 * 3_600_000;
/// Deletes one pass makes, at most: one R2 delete of many keys. What is
/// left is the next day's.
pub const DELETES_MAX: usize = 1000;

/// A pass deletes only with this much of its turn left (`may_delete`):
/// its one delete of `DELETES_MAX` keys lands well within it, so no delete
/// outlasts the turn its DO gave it, whenever the DO stops waiting.
pub const TURN_LEFT_MS_MIN: i64 = 15_000;
const _: () = assert!(TURN_LEFT_MS_MIN < STORED_CLEAN_MS, "a turn leaves a pass time to delete");

/// Whether a pass may still delete at `now_ms`, the turn its DO gave it
/// ending at `until_ms` (no count of its disk lists before then: a delete
/// between a listing's pages would make that count part before and part
/// after).
pub fn may_delete(now_ms: i64, until_ms: i64) -> bool {
    now_ms < until_ms.saturating_sub(TURN_LEFT_MS_MIN)
}

/// Why a pass plans nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Skip {
    /// A head with no checkpoint: a first life's, nothing to plan from.
    NoCheckpoint,
    /// A checkpoint it keeps is not in the listing (another listing's
    /// part, or gone): planning without it could delete what it names.
    Unlisted(String),
}

/// A checkpoint a pass reads before it plans: its object's name under the
/// disk's prefix, and the SHA-256 its head names (the head's, back's), or
/// none (checked against R2's own record as it is read).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub name: String,
    pub sum: Option<[u8; 32]>,
}

/// The checkpoints a pass keeps and reads, from the heads its DO stores and
/// the object names its listing found (under the disk's prefix, `e5/c3`).
pub fn kept(head: &Head, back: Option<&Head>, names: &[&str]) -> Result<Vec<Kept>, Skip> {
    let Some(h) = head.checkpoint else { return Err(Skip::NoCheckpoint) };
    let back = match back {
        Some(b) => Some(b.checkpoint.ok_or(Skip::NoCheckpoint)?),
        None => None,
    };
    let mut all: Vec<(u64, u64)> = names.iter().filter_map(|n| checkpoint_of(n)).filter(|c| *c <= (h.epoch, h.seq)).collect();
    all.sort_unstable();
    all.dedup();
    let newest = all.split_off(all.len().saturating_sub(KEPT_CHECKPOINTS));
    let mut kept: Vec<Kept> = newest.iter().map(|&(e, s)| Kept { name: fpac_format::checkpoint_name(e, s), sum: ((e, s) == (h.epoch, h.seq)).then_some(h.sum) }).collect();
    for (want, sum) in std::iter::once((h, h.sum)).chain(back.map(|b| (b, b.sum))) {
        let name = fpac_format::checkpoint_name(want.epoch, want.seq);
        if !names.contains(&name.as_str()) {
            return Err(Skip::Unlisted(name));
        }
        match kept.iter_mut().find(|k| k.name == name) {
            Some(k) => k.sum = Some(sum),
            None => kept.push(Kept { name, sum: Some(sum) }),
        }
    }
    Ok(kept)
}

/// What a pass deletes: of `objects` (each its name under the disk's prefix
/// and its age by R2's record, ms), those none of the `kept` checkpoints
/// (as read and checked) needs, by FPAC's rule from the oldest of the two
/// heads' lives on, and from the first life whose writes may not all be
/// charged yet (`charged`: every life up to it charged whole,
/// `written::Written::settled`; none, a disk never counted, charges
/// nothing it holds): an object is charged before it may go; at most
/// `DELETES_MAX`, in the listing's order.
pub fn plan(head: &Head, back: Option<&Head>, charged: Option<u64>, kept: &[Checkpoint], objects: &[(String, i64)], age_ms_min: i64) -> Vec<String> {
    assert!(!kept.is_empty(), "a pass plans from the checkpoints it kept");
    let heads = back.map_or(head.epoch, |b| b.epoch.min(head.epoch));
    let floor = charged.map_or(heads, |c| heads.min(c.saturating_add(1)));
    let aged: Vec<(String, u64)> = objects.iter().map(|(n, age)| (n.clone(), u64::try_from(*age).unwrap_or(0))).collect();
    let mut deletes = fpac_format::plan_deletes(kept, floor, &aged, u64::try_from(age_ms_min).unwrap_or(u64::MAX));
    deletes.truncate(DELETES_MAX);
    deletes
}

/// A checkpoint's object name, `e<epoch>/c<seq>`: its (epoch, seq).
fn checkpoint_of(name: &str) -> Option<(u64, u64)> {
    let (e, rest) = name.strip_prefix('e')?.split_once('/')?;
    let seq = rest.strip_prefix('c')?;
    let (e, seq) = (e.parse().ok()?, seq.parse().ok()?);
    (fpac_format::checkpoint_name(e, seq) == name).then_some((e, seq))
}

#[cfg(test)]
mod tests {
    use fpac_format::{Link, PageRef, SegId};

    use super::*;
    use crate::computer::fpac::CheckpointRef;

    const DAY: i64 = CLEAN_AGE_MS_MIN;

    fn head(epoch: u64, ck: Option<(u64, u64, u8)>) -> Head {
        Head { epoch, checkpoint: ck.map(|(e, s, sum)| CheckpointRef { epoch: e, seq: s, sum: [sum; 32] }), clean: true }
    }

    /// A checkpoint `e<epoch>/c<seq>` covering its chain to `end`, naming
    /// `pages` (epoch, seq, page) and `segments` (epoch, seq).
    fn checkpoint(epoch: u64, seq: u64, end: (u64, u64), pages: &[(u64, u64, u32)], segments: &[(u64, u64)]) -> Checkpoint {
        Checkpoint {
            epoch,
            seq,
            end: Link { epoch: end.0, seq: end.1, sum: [0; 32] },
            volume_bytes: 1 << 30,
            pack: None,
            crash_pack: None,
            pages: pages.iter().map(|&(e, s, p)| PageRef { page: p, epoch: e, seq: s, sum: [0; 32] }).collect(),
            boot_pages: vec![],
            segments: segments.iter().map(|&(e, s)| (SegId { epoch: e, seq: s }, [0; 32])).collect(),
        }
    }

    /// Goal: a pass keeps the head's checkpoint and the two before it, as
    /// FPAC's cleaner does, and the checkpoint of the head a start falls
    /// back to however old it is, each the head's own sum named; a later
    /// life's checkpoint is no head's, not one to keep. Method: a listing
    /// of three lives' checkpoints.
    #[test]
    fn a_pass_keeps_three_checkpoints_and_the_fall_backs() {
        let names = ["e5/c1", "e5/c2", "e6/c1", "e7/c3", "e7/c4", "e7/c5", "e8/c1", "e7/s9", "e07/c6", "e7/c6x"];
        let (h, b) = (head(7, Some((7, 5, 1))), head(6, Some((6, 1, 2))));
        let three = kept(&h, Some(&b), &names).expect("a plan");
        let named: Vec<(&str, Option<u8>)> = three.iter().map(|k| (k.name.as_str(), k.sum.map(|s| s[0]))).collect();
        assert_eq!(named, vec![("e7/c3", None), ("e7/c4", None), ("e7/c5", Some(1)), ("e6/c1", Some(2))], "three up to the head's, and back's");
        // its back among the three: kept once
        let among = kept(&head(7, Some((7, 5, 1))), Some(&head(7, Some((7, 4, 3)))), &names).unwrap();
        assert_eq!(among.iter().map(|k| (k.name.as_str(), k.sum.map(|s| s[0]))).collect::<Vec<_>>(), vec![("e7/c3", None), ("e7/c4", Some(3)), ("e7/c5", Some(1))]);
        // a head that opened from an older life's checkpoint keeps up to that one
        let older = kept(&head(9, Some((7, 4, 3))), None, &names).unwrap();
        assert_eq!(older.iter().map(|k| k.name.as_str()).collect::<Vec<_>>(), vec!["e6/c1", "e7/c3", "e7/c4"]);
    }

    /// Valid and invalid: a pass deletes only well within its turn; at its
    /// end, past it, or with a turn that is none, it deletes nothing.
    #[test]
    fn a_pass_deletes_only_well_within_its_turn() {
        let until = 1_000_000;
        assert!(may_delete(until - STORED_CLEAN_MS, until));
        assert!(may_delete(until - TURN_LEFT_MS_MIN - 1, until));
        assert!(!may_delete(until - TURN_LEFT_MS_MIN, until));
        assert!(!may_delete(until, until));
        assert!(!may_delete(until + 1, until));
        assert!(!may_delete(0, i64::MIN));
    }

    /// Valid and invalid: a checkpoint reads back from the object its name
    /// says, and not from another's (misfiled), nor from bytes that are none.
    #[test]
    fn a_checkpoint_reads_only_as_the_one_its_name_says() {
        let body = fpac_format::encode_checkpoint(&checkpoint(7, 3, (7, 30), &[(7, 3, 0)], &[(6, 1)]));
        let read = read_checkpoint("e7/c3", &body).expect("its own");
        assert_eq!((read.epoch, read.seq, read.pages.len()), (7, 3, 1));
        assert_eq!(read_checkpoint("e7/c4", &body).map(|_| ()), Err("it says it is e7/c3".into()));
        assert!(read_checkpoint("e7/c3", b"not a checkpoint").is_err());
    }

    /// Invalid: a pass plans nothing from a head or a back with no
    /// checkpoint (a first life's: nothing to plan from), or with a kept
    /// checkpoint missing from its listing.
    #[test]
    fn a_pass_without_its_checkpoints_plans_nothing() {
        let names = ["e7/c5", "e6/c1"];
        assert_eq!(kept(&head(7, None), None, &names), Err(Skip::NoCheckpoint));
        assert_eq!(kept(&head(7, Some((7, 5, 1))), Some(&head(6, None)), &names), Err(Skip::NoCheckpoint));
        assert_eq!(kept(&head(7, Some((7, 6, 1))), None, &names), Err(Skip::Unlisted("e7/c6".into())));
        assert_eq!(kept(&head(7, Some((7, 5, 1))), Some(&head(5, Some((5, 2, 2)))), &names), Err(Skip::Unlisted("e5/c2".into())));
    }

    /// Goal (the reason back is kept): a life that checkpointed four times
    /// pushes the head it falls back to out of FPAC's three; its checkpoint,
    /// what that names, and every object of its life are still kept, so a
    /// start that falls back to it opens. What no kept checkpoint names, of
    /// a life before both heads and a day old, goes; a young one stays;
    /// what is not FPAC's stays; at most `DELETES_MAX` a pass. Method: a
    /// disk of lives 4, 5 and 6, the head life 6's fourth checkpoint, back
    /// life 5's.
    #[test]
    fn a_plan_keeps_what_a_fall_back_opens() {
        let (h, b) = (head(6, Some((6, 4, 1))), head(5, Some((5, 2, 2))));
        let life6 = |seq| checkpoint(6, seq, (6, 10 * seq), &[(6, seq, 0)], &[(6, 1), (5, 3)]);
        let back = checkpoint(5, 2, (5, 4), &[(4, 1, 0), (5, 2, 1)], &[(4, 2), (5, 3), (5, 4)]);
        let read = [life6(2), life6(3), life6(4), back];
        let objects: Vec<(String, i64)> = [
            ("e4/c1", DAY),   // an older life's checkpoint: no head's
            ("e4/m1-0", DAY), // named by back's checkpoint: kept
            ("e4/s2", DAY),   // named by back's: kept
            ("e4/s3", DAY),   // named by none: deleted
            ("e4/s4", 1),     // named by none, too young: kept
            ("e5/c1", DAY),   // back's life, before back's checkpoint: kept (its life)
            ("e5/s9", DAY),   // back's life, past its end: a replay reads it
            ("e6/c1", DAY),   // the head's life: kept
            ("fs/x", DAY),    // not FPAC's: kept
        ]
        .iter()
        .map(|(n, a)| (n.to_string(), *a))
        .collect();
        let mut planned = plan(&h, Some(&b), None, &read, &objects, DAY);
        planned.sort();
        assert_eq!(planned, vec!["e4/c1", "e4/s3"]);
        // without back, its life goes too: what back is kept for
        let without = plan(&h, None, None, &read[..3], &objects, DAY);
        assert!(without.contains(&"e5/c1".to_string()) && without.contains(&"e4/s2".to_string()), "{without:?}");
        // a life whose writes are not all charged yet keeps all it holds,
        // however old, until its count settles it (the coordinator, 12-02:
        // a late write survives a pass until it is charged)
        let unsettled = plan(&h, Some(&b), Some(3), &read, &objects, DAY);
        assert_eq!(unsettled, Vec::<String>::new(), "life 4 not settled: kept whole");
        let mut settled = plan(&h, Some(&b), Some(4), &read, &objects, DAY);
        settled.sort();
        assert_eq!(settled, vec!["e4/c1", "e4/s3"], "settled: as before");
        // bounded
        let many: Vec<(String, i64)> = (1..=DELETES_MAX as u64 + 5).map(|s| (format!("e3/s{s}"), DAY)).collect();
        assert_eq!(plan(&h, Some(&b), None, &read, &many, DAY).len(), DELETES_MAX);
    }
}
