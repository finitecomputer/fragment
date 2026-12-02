//! A disk's compaction (FIN-783; FPAC's docs/design.md, "The cleaner"):
//! a life of the platform's own, while the disk sleeps, that writes the
//! live extents of its mostly dead segments again into new, dense ones, so
//! the old fall to the cleaner's deletes. FPAC's own `clean::compact` does
//! the work, unchanged; this runs it where the bucket is reached only by
//! awaits (the cleaner Worker, cell/src/cleaner.rs), so it is pure and
//! taken in rounds: each run reads only what was fetched, and names what
//! it still needs (`Step::Needs`), which the Worker fetches before the next.
//!
//! Nothing that exists changes: every object it writes is new, under its
//! own epoch (put-if-absent), and the head moves only when its Durable
//! Object takes the one head it posts, by the head's own rules. Before that
//! post, the pass is checked end to end from the bucket (`sums`, then
//! `check`): each extent it moved, read through the new head as the bucket
//! now holds it, must be the bytes the old head named. Any other answer
//! posts nothing, and the old head stands.

use std::collections::BTreeMap;

use fpac_format::limits::EXTENT_BYTES;
use fpac_format::SegId;
use fpac_remote::{Put, RemoteError};
pub use fpac_store::Ask;
use fpac_store::{clean, MemCache, OpenInfo, RemoteGate, Store};
use sha2::{Digest, Sha256};

use super::fpac::{Head, DISK_VOLUME_BYTES};

/// Bytes of live extents one pass moves, at most: what the cleaner
/// Worker's 128 MB holds beside a disk's map pages, fetched once for the
/// pass and once again for its check (each at most `PAGE_BYTES_MAX` × its
/// pages: 13 MB for `DISK_VOLUME_BYTES`).
pub const PASS_BYTES: u64 = 8 << 20;
/// Rounds of fetches one run takes, at most: an open reads its checkpoint,
/// then its pages and its replay's segments, then the extents it moves.
pub const ROUNDS_MAX: u32 = 8;
/// Bytes a pass holds of the bucket at once, at most.
pub const FETCHED_BYTES_MAX: u64 = 48 << 20;

const _: () = assert!(PASS_BYTES <= clean::COMPACT_BYTES_MAX && PASS_BYTES < FETCHED_BYTES_MAX);

/// What a pass read of its disk: objects whole and pieces of them, each by
/// its name under the disk's prefix (absent: none), as the bucket answered.
#[derive(Debug, Default)]
pub struct Fetched {
    whole: BTreeMap<String, Option<Vec<u8>>>,
    ranges: BTreeMap<(String, u64, usize), Option<Vec<u8>>>,
    bytes: u64,
}

impl Fetched {
    /// What the bucket answered to `ask` (none: absent).
    pub fn add(&mut self, ask: &Ask, body: Option<Vec<u8>>) {
        self.bytes += body.as_ref().map_or(0, |b| b.len() as u64);
        match ask {
            Ask::Whole(name) => {
                self.whole.insert(name.clone(), body);
            }
            Ask::Range { name, offset, len } => {
                self.ranges.insert((name.clone(), *offset, *len), body);
            }
        }
    }

    /// Bytes it holds.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    fn has(&self, ask: &Ask) -> bool {
        match ask {
            Ask::Whole(name) => self.whole.contains_key(name),
            Ask::Range { name, offset, len } => self.whole.contains_key(name) || self.ranges.contains_key(&(name.clone(), *offset, *len)),
        }
    }
}

/// How a run went: done, or the reads it still needs (fetch them, run
/// again), or why it cannot.
#[derive(Debug, PartialEq, Eq)]
pub enum Step<T> {
    Done(T),
    Needs(Vec<Ask>),
    Failed(String),
}

/// A pass's work, nothing of it in the bucket yet: the objects to put, in
/// order, the head to post once they landed and were checked, and the
/// extents it moved (from its segments' own headers).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    pub puts: Puts,
    pub head: Head,
    pub extents: Vec<u64>,
    pub segments: usize,
    pub live_before: usize,
    pub live_after: usize,
}

/// Objects a run put, by name, in order.
type Puts = Vec<(String, Vec<u8>)>;

/// The remote gate over what was fetched: a read of anything else is a
/// need (and fails this run); puts are kept, and read back from here.
struct Gate<'a> {
    fetched: &'a Fetched,
    puts: Puts,
    needs: Vec<Ask>,
}

impl<'a> Gate<'a> {
    fn new(fetched: &'a Fetched) -> Gate<'a> {
        Gate { fetched, puts: Vec::new(), needs: Vec::new() }
    }

    fn need(&mut self, ask: Ask) -> RemoteError {
        if !self.needs.contains(&ask) {
            self.needs.push(ask);
        }
        RemoteError::Unavailable("not fetched yet".into())
    }

    fn put_of(&self, name: &str) -> Option<&[u8]> {
        self.puts.iter().find(|(n, _)| n == name).map(|(_, b)| b.as_slice())
    }

    /// A run's end: done; or, failed for want of a read (a hint an open
    /// gave counts, so a round fetches all it named), its needs; or why.
    fn ended<T>(self, run: Result<T, String>) -> Step<(T, Puts)> {
        match run {
            Ok(t) => Step::Done((t, self.puts)),
            Err(_) if !self.needs.is_empty() => Step::Needs(self.needs),
            Err(why) => Step::Failed(why),
        }
    }
}

impl RemoteGate for Gate<'_> {
    fn get_range(&mut self, name: &str, offset: u64, buf: &mut [u8]) -> Result<Option<usize>, RemoteError> {
        // a whole object (its own put, or fetched) from `offset`; else the
        // piece fetched for this very read
        let whole = match self.put_of(name) {
            Some(b) => Some(Some(b)),
            None => self.fetched.whole.get(name).map(Option::as_deref),
        };
        let bytes = match whole {
            Some(None) => return Ok(None),
            Some(Some(b)) => b.get(usize::try_from(offset).unwrap_or(usize::MAX)..).unwrap_or_default(),
            None => match self.fetched.ranges.get(&(name.to_string(), offset, buf.len())) {
                Some(None) => return Ok(None),
                Some(Some(b)) => b.as_slice(),
                None => return Err(self.need(Ask::Range { name: name.to_string(), offset, len: buf.len() })),
            },
        };
        let n = bytes.len().min(buf.len());
        buf[..n].copy_from_slice(&bytes[..n]);
        Ok(Some(n))
    }

    fn get(&mut self, name: &str, sink: &mut dyn FnMut(&[u8])) -> Result<Option<u64>, RemoteError> {
        if let Some(b) = self.put_of(name) {
            sink(b);
            return Ok(Some(b.len() as u64));
        }
        match self.fetched.whole.get(name) {
            Some(Some(b)) => {
                sink(b);
                Ok(Some(b.len() as u64))
            }
            Some(None) => Ok(None),
            None => Err(self.need(Ask::Whole(name.to_string()))),
        }
    }

    fn put(&mut self, name: &str, body: &[u8]) -> Result<Put, RemoteError> {
        match self.put_of(name) {
            Some(b) if b == body => Ok(Put::Same),
            Some(b) => Ok(Put::Conflict { sha256: Sha256::digest(b).into() }),
            None => {
                self.puts.push((name.to_string(), body.to_vec()));
                Ok(Put::Created)
            }
        }
    }

    fn prefetch(&mut self, asks: &[Ask]) {
        for a in asks {
            if !self.fetched.has(a) && !self.needs.contains(a) {
                self.needs.push(a.clone());
            }
        }
    }
}

/// Each segment's bytes, from a listing of its disk (names under its
/// prefix): what a pass weighs a segment's images by.
pub fn segment_sizes<'a>(listed: impl Iterator<Item = (&'a str, u64)>) -> BTreeMap<SegId, u64> {
    let seg = |name: &str| {
        let (e, s) = name.strip_prefix('e')?.split_once("/s")?;
        let id = SegId { epoch: e.parse().ok()?, seq: s.parse().ok()? };
        // FPAC's one spelling of it
        (id.epoch > 0 && id.seq > 0 && fpac_format::segment_name(id) == name).then_some(id)
    };
    listed.filter_map(|(name, bytes)| Some((seg(name)?, bytes))).collect()
}

fn store_head(h: &Head) -> fpac_store::Head {
    fpac_remote::Head::decode(&h.encode()).expect("core's head is FPAC's line")
}

fn core_head(h: &fpac_store::Head) -> Head {
    Head::decode(&h.encode()).expect("FPAC's head is core's line")
}

fn info(epoch: u64, head: &Head) -> OpenInfo {
    OpenInfo { epoch, volume_bytes: DISK_VOLUME_BYTES - DISK_VOLUME_BYTES % u64::from(EXTENT_BYTES), head: Some(store_head(head)), seal: None }
}

/// One run of a pass as life `epoch` (the platform's, minted while the disk
/// sleeps) from `head` (its stored head, clean), with `sizes` (each segment
/// object's bytes, from the bucket's listing): what it moved, none when no
/// segment was worth it, or what it still needs.
pub fn pass(fetched: &Fetched, epoch: u64, head: &Head, sizes: &BTreeMap<SegId, u64>) -> Step<Option<Moved>> {
    assert!(epoch > head.epoch && head.clean, "a pass is a later life than a clean head's");
    let mut gate = Gate::new(fetched);
    let mut posts: Vec<fpac_store::Head> = Vec::new();
    let run = clean::compact(&mut gate, &info(epoch, head), sizes, PASS_BYTES, |h| {
        posts.push(*h);
        true
    })
    .map_err(|e| e.to_string());
    match gate.ended(run) {
        Step::Done((c, _)) if c.segments_compacted == 0 => Step::Done(None),
        Step::Done((c, puts)) => {
            let mut extents = Vec::new();
            for (name, body) in &puts {
                if name.strip_prefix(&format!("e{epoch}/s")).is_some_and(|n| n.parse::<u64>().is_ok()) {
                    match fpac_format::decode_segment_header(body) {
                        Ok(h) => extents.extend(h.entries.iter().filter(|e| e.len > 0).map(|e| e.extent)),
                        Err(e) => return Step::Failed(format!("its own segment {name}: {e}")),
                    }
                }
            }
            extents.sort_unstable();
            extents.dedup();
            Step::Done(Some(Moved { puts, head: core_head(&c.head), extents, segments: c.segments_compacted, live_before: c.live_before, live_after: c.live_after }))
        }
        Step::Needs(n) => Step::Needs(n),
        Step::Failed(why) => Step::Failed(why),
    }
}

/// Each extent of `extents` as `head` names it, read from `fetched` by a
/// life `epoch` that writes nothing: its SHA-256.
pub fn sums(fetched: &Fetched, epoch: u64, head: &Head, extents: &[u64]) -> Step<Vec<[u8; 32]>> {
    let mut gate = Gate::new(fetched);
    let run = (|| {
        let mut s = Store::open(&mut gate, &info(epoch, head)).map_err(|e| e.to_string())?;
        let (mut cache, mut buf) = (MemCache::default(), vec![0u8; EXTENT_BYTES as usize]);
        // every extent read in the one run, so a round fetches all its misses
        let (mut out, mut failed) = (Vec::with_capacity(extents.len()), None);
        for &e in extents {
            match s.read(&mut gate, &mut cache, e, &mut buf) {
                Ok(()) => out.push(Sha256::digest(&buf).into()),
                Err(why) => {
                    failed.get_or_insert(format!("extent {e}: {why}"));
                }
            }
        }
        failed.map_or(Ok(out), Err)
    })();
    match gate.ended(run) {
        Step::Done((out, _)) => Step::Done(out),
        Step::Needs(n) => Step::Needs(n),
        Step::Failed(why) => Step::Failed(why),
    }
}

/// The check before a pass's head is posted: each extent it moved, read
/// through its new `head` from what the bucket holds now (`fetched`, read
/// back after its puts landed, never its own copies), is the bytes the old
/// head named (`before`, `sums`' answer). Done: the head may be posted.
pub fn check(fetched: &Fetched, epoch: u64, head: &Head, extents: &[u64], before: &[[u8; 32]]) -> Step<()> {
    assert_eq!(extents.len(), before.len(), "a sum for each extent moved");
    match sums(fetched, epoch + 1, head, extents) {
        Step::Done(after) => match extents.iter().zip(before.iter().zip(&after)).find(|(_, (b, a))| b != a) {
            Some((e, _)) => Step::Failed(format!("extent {e} reads otherwise through the new head")),
            None => Step::Done(()),
        },
        Step::Needs(n) => Step::Needs(n),
        Step::Failed(why) => Step::Failed(why),
    }
}

#[cfg(test)]
mod tests {
    use fpac_store::{Kind, OpenInfo};

    use super::*;

    /// The bucket: every object by name, put only where none is.
    #[derive(Default)]
    struct Bucket(BTreeMap<String, Vec<u8>>);

    impl RemoteGate for Bucket {
        fn get_range(&mut self, name: &str, offset: u64, buf: &mut [u8]) -> Result<Option<usize>, RemoteError> {
            let Some(b) = self.0.get(name) else { return Ok(None) };
            let from = (offset as usize).min(b.len());
            let n = (b.len() - from).min(buf.len());
            buf[..n].copy_from_slice(&b[from..from + n]);
            Ok(Some(n))
        }
        fn get(&mut self, name: &str, sink: &mut dyn FnMut(&[u8])) -> Result<Option<u64>, RemoteError> {
            Ok(self.0.get(name).map(|b| {
                sink(b);
                b.len() as u64
            }))
        }
        fn put(&mut self, name: &str, body: &[u8]) -> Result<Put, RemoteError> {
            match self.0.get(name) {
                Some(b) if b == body => Ok(Put::Same),
                Some(b) => Ok(Put::Conflict { sha256: Sha256::digest(b).into() }),
                None => {
                    self.0.insert(name.to_string(), body.to_vec());
                    Ok(Put::Created)
                }
            }
        }
    }

    impl Bucket {
        /// What the bucket answers to a run's needs.
        fn answer(&self, fetched: &mut Fetched, asks: &[Ask]) {
            for a in asks {
                let body = match a {
                    Ask::Whole(name) => self.0.get(name).cloned(),
                    Ask::Range { name, offset, len } => self.0.get(name).map(|b| {
                        let from = (*offset as usize).min(b.len());
                        b[from..(from + len).min(b.len())].to_vec()
                    }),
                };
                fetched.add(a, body);
            }
        }

        /// A run taken in rounds, as the cleaner Worker takes it: its answer
        /// and the rounds it took.
        fn rounds<T>(&self, fetched: &mut Fetched, run: impl Fn(&Fetched) -> Step<T>) -> (Result<T, String>, u32) {
            for round in 1..=ROUNDS_MAX {
                match run(fetched) {
                    Step::Done(t) => return (Ok(t), round),
                    Step::Failed(why) => return (Err(why), round),
                    Step::Needs(asks) => self.answer(fetched, &asks),
                }
            }
            (Err("rounds".into()), ROUNDS_MAX)
        }

        fn sizes(&self) -> BTreeMap<SegId, u64> {
            segment_sizes(self.0.iter().map(|(n, b)| (n.as_str(), b.len() as u64)))
        }
    }

    const VOLUME: u64 = DISK_VOLUME_BYTES - DISK_VOLUME_BYTES % EXTENT_BYTES as u64;

    /// Extent `e`'s bytes as life `life` wrote them.
    fn content(e: u64, life: u64) -> Vec<u8> {
        let mut x = e.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ life;
        (0..EXTENT_BYTES).map(|_| {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (x >> 56) as u8
        }).collect()
    }

    /// A life `epoch` from `head` that writes `writes` and sleeps as FPAC's
    /// daemon does: its clean head.
    fn life(b: &mut Bucket, epoch: u64, head: Option<&Head>, writes: &[u64]) -> Head {
        let mut s = Store::open(b, &OpenInfo { epoch, volume_bytes: VOLUME, head: head.map(store_head), seal: None }).unwrap();
        let mut cache = MemCache::default();
        let (objs, _) = s.prepare_head();
        for o in &objs {
            fpac_store::ship(b, o, 1).unwrap();
        }
        if !objs.is_empty() {
            s.checkpoint_landed(&objs);
        }
        s.head_posted();
        for &e in writes {
            s.write(b, &mut cache, e, 0, &content(e, epoch)).unwrap();
        }
        s.cut().unwrap();
        while let Some(o) = s.build_next(&mut cache).unwrap() {
            fpac_store::ship(b, &o, 1).unwrap();
            let Kind::Segment(seq) = o.kind else { unreachable!("a build is a segment") };
            s.landed(seq);
        }
        s.stop_boot();
        if let Some(p) = s.pack(&mut cache).unwrap() {
            fpac_store::ship(b, &p, 1).unwrap();
            let Kind::Pack(pr) = p.kind else { unreachable!("a pack") };
            s.pack_landed(pr);
        }
        if s.checkpoint_due() {
            for pr in s.checkpoint_needs(true) {
                let body = b.0[&fpac_store::page_name(&pr)].clone();
                s.install_page(pr, &body).unwrap();
            }
            let out = s.checkpoint();
            for o in &out {
                fpac_store::ship(b, o, 1).unwrap();
            }
            s.checkpoint_landed(&out);
        }
        core_head(&s.clean_head())
    }

    /// Every extent of `expected` as a life opened from `head` reads it.
    fn reads(b: &mut Bucket, epoch: u64, head: &Head, expected: &BTreeMap<u64, Vec<u8>>) {
        let mut s = Store::open(b, &info(epoch, head)).unwrap();
        let (mut cache, mut buf) = (MemCache::default(), vec![0u8; EXTENT_BYTES as usize]);
        for (e, want) in expected {
            s.read(b, &mut cache, *e, &mut buf).unwrap();
            assert!(buf == *want, "extent {e}");
        }
    }

    /// A disk whose first life's segments are mostly dead: life 1 writes
    /// 256 extents (two segments' worth), life 2 writes nine in ten again.
    /// Its head, and every extent as it reads now.
    fn disk_with_garbage(b: &mut Bucket) -> (Head, BTreeMap<u64, Vec<u8>>) {
        let all: Vec<u64> = (0..256).collect();
        let h1 = life(b, 1, None, &all);
        let again: Vec<u64> = all.iter().copied().filter(|e| e % 10 != 0).collect();
        let h2 = life(b, 2, Some(&h1), &again);
        let expected = all.iter().map(|&e| (e, content(e, if e % 10 == 0 { 1 } else { 2 }))).collect();
        (h2, expected)
    }

    /// A pass as the cleaner Worker runs it, to the end: its work, the old
    /// head's sums of what it moved, its puts landed, and its check from
    /// what the bucket then holds.
    fn compacted(b: &mut Bucket, epoch: u64, head: &Head) -> (Moved, Result<(), String>) {
        let mut fetched = Fetched::default();
        let (moved, rounds) = b.rounds(&mut fetched, |f| pass(f, epoch, head, &b.sizes()));
        let moved = moved.unwrap().expect("a disk with garbage has segments worth moving");
        assert!(rounds <= 5, "its reads took {rounds} rounds");
        let before = b.rounds(&mut fetched, |f| sums(f, epoch, head, &moved.extents)).0.unwrap();
        for (name, body) in &moved.puts {
            assert_eq!(b.put(name, body).unwrap(), Put::Created, "{name} is new");
        }
        let checked = b.rounds(&mut Fetched::default(), |f| check(f, epoch, &moved.head, &moved.extents, &before)).0;
        (moved, checked)
    }

    /// Goal: a pass moves the live extents of the mostly dead segments into
    /// new ones under its own epoch, nothing else changes, its check from
    /// the bucket passes, and a life opened from its head reads every byte
    /// as before, with fewer live segments. Method: a disk with garbage,
    /// compacted by the platform's life 3, then opened by life 4.
    #[test]
    fn a_pass_moves_the_live_extents_and_every_byte_reads_the_same() {
        let mut b = Bucket::default();
        let (head, expected) = disk_with_garbage(&mut b);
        let before: BTreeMap<String, Vec<u8>> = b.0.clone();
        let (moved, checked) = compacted(&mut b, 3, &head);
        assert_eq!(checked, Ok(()));
        assert!(moved.segments >= 1 && moved.live_after < moved.live_before, "{} segments, {} live to {}", moved.segments, moved.live_before, moved.live_after);
        assert_eq!(moved.extents, (0..256).filter(|e| e % 10 == 0).collect::<Vec<_>>(), "life 1's live extents, and only those");
        assert!(moved.head.clean && moved.head.epoch == 3);
        assert!(moved.puts.iter().all(|(n, _)| n.starts_with("e3/")), "new objects under its epoch alone");
        assert!(before.iter().all(|(n, body)| b.0.get(n) == Some(body)), "nothing that was there changed");
        reads(&mut b, 4, &moved.head, &expected);
    }

    /// Goal: a pass stopped anywhere, its head not posted, leaves the old
    /// head reading every byte: what it put is named by nothing. Method:
    /// half its puts landed, then all of them; the old head read each time.
    #[test]
    fn a_pass_stopped_before_its_head_leaves_the_old_head_whole() {
        let mut b = Bucket::default();
        let (head, expected) = disk_with_garbage(&mut b);
        let mut fetched = Fetched::default();
        let moved = b.rounds(&mut fetched, |f| pass(f, 3, &head, &b.sizes())).0.unwrap().unwrap();
        let half = moved.puts.len() / 2;
        for (name, body) in &moved.puts[..half] {
            b.put(name, body).unwrap();
        }
        reads(&mut b, 4, &head, &expected);
        for (name, body) in &moved.puts[half..] {
            b.put(name, body).unwrap();
        }
        reads(&mut b, 5, &head, &expected);
    }

    /// Goal: a disk with no segment mostly dead is left alone: nothing to
    /// put, no head. Method: one life's writes, compacted.
    #[test]
    fn a_disk_with_nothing_worth_moving_is_left_alone() {
        let mut b = Bucket::default();
        let head = life(&mut b, 1, None, &(0..256).collect::<Vec<_>>());
        let moved = b.rounds(&mut Fetched::default(), |f| pass(f, 2, &head, &b.sizes())).0;
        assert_eq!(moved, Ok(None));
    }

    /// Goal: the check before a head is posted reads the moved extents back
    /// from the bucket: one damaged there after its put, or one whose bytes
    /// differ from what the old head named, fails it, so no head is posted
    /// and the old one stands. Method: a pass's puts landed, then a byte of
    /// a new segment flipped in the bucket; and a pass checked against old
    /// sums one of which is another extent's.
    #[test]
    fn a_moved_extent_not_as_the_old_head_named_it_fails_the_check() {
        let mut b = Bucket::default();
        let (head, expected) = disk_with_garbage(&mut b);
        let mut fetched = Fetched::default();
        let moved = b.rounds(&mut fetched, |f| pass(f, 3, &head, &b.sizes())).0.unwrap().unwrap();
        let before = b.rounds(&mut fetched, |f| sums(f, 3, &head, &moved.extents)).0.unwrap();
        for (name, body) in &moved.puts {
            b.put(name, body).unwrap();
        }
        // bytes that differ from the old head's: the check names the extent
        let mut wrong = before.clone();
        wrong[1] = wrong[0];
        let checked = b.rounds(&mut Fetched::default(), |f| check(f, 3, &moved.head, &moved.extents, &wrong)).0;
        assert_eq!(checked, Err(format!("extent {} reads otherwise through the new head", moved.extents[1])));
        // damaged in the bucket after its put
        let seg = moved.puts.iter().find(|(n, _)| n.starts_with("e3/s")).map(|(n, _)| n.clone()).unwrap();
        let body = b.0.get_mut(&seg).unwrap();
        let last = body.len() - 1;
        body[last] ^= 0x40;
        let checked = b.rounds(&mut Fetched::default(), |f| check(f, 3, &moved.head, &moved.extents, &before)).0;
        assert!(checked.is_err(), "a damaged extent: {checked:?}");
        // the old head still reads every byte
        reads(&mut b, 4, &head, &expected);
    }

    /// Goal: a segment is weighed by its own object alone, by FPAC's one
    /// spelling of its name. Method: a listing with other objects and
    /// names spelled otherwise.
    #[test]
    fn only_segments_are_weighed() {
        let listed = [("e1/s1", 10u64), ("e1/c1", 5), ("e2/s07", 3), ("e0/s1", 4), ("e2/s2", 7), ("e1/m1-0", 2), ("e1/s1x", 1)];
        let sizes = segment_sizes(listed.into_iter());
        assert_eq!(sizes.into_iter().collect::<Vec<_>>(), vec![(SegId { epoch: 1, seq: 1 }, 10), (SegId { epoch: 2, seq: 2 }, 7)]);
    }
}
