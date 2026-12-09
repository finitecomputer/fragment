//! A disk's compaction (FIN-783; FPAC's docs/design.md, "The cleaner"):
//! a life of the platform's own, while the disk sleeps, that writes the
//! live extents of its mostly dead segments again into new, dense ones, so
//! the old fall to the cleaner's deletes. FPAC's own `clean::compact` does
//! the work, unchanged; this runs it where the bucket is reached only by
//! awaits (the cleaner Worker, cell/src/cleaner.rs), so it is pure and
//! taken in rounds: each run reads only what was fetched, and names what
//! it still needs (`Step::Needs`), which the Worker fetches before the next.
//! What a pass reads is planned first from the format alone (`plan`): the
//! head's checkpoint, then its every page, then the live images of the
//! segments it will move, each piece once; so a pass takes about three
//! rounds, and holds the pages and the live bytes it moves, no more
//! (Codex on this change's first head).
//!
//! Nothing that exists changes: every object it writes is new, under its
//! own epoch (put-if-absent), and the head moves only when its Durable
//! Object takes the one head it posts, by the head's own rules. Before that
//! post, the pass is checked end to end from the bucket, by FPAC's format
//! alone (`sums`, then `check`): each extent it moved, read through the new
//! head as the bucket now holds it (its checkpoint, page and image, each
//! against the sum its parent names), must be the bytes the old head named.
//! Any other answer posts nothing, and the old head stands.

use std::collections::BTreeMap;

use fpac_format::limits::{EXTENT_BYTES, PAGE_EXTENTS, SEGMENT_FIXED_BYTES};
use fpac_format::{Checkpoint, Loc, SegId};
use fpac_remote::{Put, RemoteError};
pub use fpac_store::Ask;
use fpac_store::{clean, OpenInfo, RemoteGate};
use sha2::{Digest, Sha256};

use super::fpac::{Head, DISK_VOLUME_BYTES};

/// Bytes of live extents one pass moves, at most. What the cleaner
/// Worker's 128 MB holds at once, for `DISK_VOLUME_BYTES`' 79 pages: the
/// pages fetched (13 MB) and the store's map of them (about 16 MB), the
/// live images fetched, held in its cache and put again (3 × this), and
/// the pages its checkpoint rewrites (13 MB at most): about 66 MB.
pub const PASS_BYTES: u64 = 8 << 20;
/// Rounds of fetches one run takes, at most: `plan`'s three (the
/// checkpoint, its pages, the live images), and the store's own open.
pub const ROUNDS_MAX: u32 = 8;
/// Bytes a pass holds of the bucket at once, at most: its pages and its
/// live images, with room.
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

    /// `len` bytes of `name` from `offset` put together from the images
    /// fetched apart (`plan`'s): only a read that begins at one image
    /// fetched and ends with another, as a compaction's of a segment's live
    /// images does; the dead images between read as zeros, which it never
    /// installs (each it installs is checked against its sum).
    fn pieced(&self, name: &str, offset: u64, buf: &mut [u8]) -> bool {
        let image = EXTENT_BYTES as usize;
        let end = offset + buf.len() as u64;
        let piece = |at: u64| self.ranges.get(&(name.to_string(), at, image)).and_then(Option::as_ref).filter(|b| b.len() == image);
        if buf.len() < image || piece(offset).is_none() || piece(end - image as u64).is_none() {
            return false;
        }
        buf.fill(0);
        for ((_, at, _), body) in self.ranges.range((name.to_string(), offset, 0)..(name.to_string(), end, 0)) {
            if let Some(b) = body.as_ref().filter(|b| b.len() == image && *at + image as u64 <= end) {
                let from = (*at - offset) as usize;
                buf[from..from + image].copy_from_slice(b);
            }
        }
        true
    }

    fn whole_of(&self, name: &str) -> Option<Option<&[u8]>> {
        self.whole.get(name).map(Option::as_deref)
    }

    fn range_of(&self, name: &str, offset: u64, len: usize) -> Option<Option<&[u8]>> {
        self.ranges.get(&(name.to_string(), offset, len)).map(Option::as_deref)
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
                None if self.fetched.pieced(name, offset, buf) => return Ok(Some(buf.len())),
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

/// A clean head's checkpoint, read from `fetched` and checked against the
/// sum its head names; none for a disk with no checkpoint yet.
fn checkpoint_of(fetched: &Fetched, head: &Head) -> Step<Option<Checkpoint>> {
    let Some(c) = head.checkpoint else { return Step::Done(None) };
    let name = fpac_format::checkpoint_name(c.epoch, c.seq);
    match fetched.whole_of(&name) {
        None => Step::Needs(vec![Ask::Whole(name)]),
        Some(None) => Step::Failed(format!("{name}, its head's checkpoint, is gone")),
        Some(Some(b)) if fpac_format::sha256(b) != c.sum => Step::Failed(format!("{name} is not its head's checkpoint")),
        Some(Some(b)) => fpac_format::decode_checkpoint(b).map_or_else(|e| Step::Failed(format!("{name}: {e}")), |c| Step::Done(Some(c))),
    }
}

/// Each live extent the pages of `c` that `want` names map, and where:
/// each page read from `fetched` and checked against the sum `c` names.
fn entries_of(fetched: &Fetched, c: &Checkpoint, want: impl Fn(u32) -> bool, mut each: impl FnMut(u64, Loc)) -> Step<()> {
    let refs: Vec<_> = c.pages.iter().filter(|pr| want(pr.page)).collect();
    let needs: Vec<Ask> = refs.iter().map(|pr| fpac_store::page_name(pr)).filter(|n| fetched.whole_of(n).is_none()).map(Ask::Whole).collect();
    if !needs.is_empty() {
        return Step::Needs(needs);
    }
    for pr in refs {
        let name = fpac_store::page_name(pr);
        let Some(Some(b)) = fetched.whole_of(&name) else { return Step::Failed(format!("{name}, a page its checkpoint names, is gone")) };
        if fpac_format::sha256(b) != pr.sum {
            return Step::Failed(format!("{name} is not the page its checkpoint names"));
        }
        match fpac_format::decode_page(b) {
            Ok((page, entries)) if page == pr.page => {
                for (i, loc) in entries.into_iter().filter(|(_, l)| !l.is_zero()) {
                    each(u64::from(page) * u64::from(PAGE_EXTENTS) + u64::from(i), loc);
                }
            }
            Ok((page, _)) => return Step::Failed(format!("{name} is page {page}")),
            Err(e) => return Step::Failed(format!("{name}: {e}")),
        }
    }
    Step::Done(())
}

/// What a pass reads, planned from the format alone as FPAC's
/// `clean::compact` will choose (its rule, mirrored: a segment under
/// `COMPACT_LIVE_PERCENT_MAX` live, not its own life's, the emptiest first,
/// within `PASS_BYTES`): the head's checkpoint, every page, then each live
/// image of the segments it will move, apart (`Fetched::pieced` puts each
/// segment's read together). Done: the reads not fetched yet (none: all
/// are). Were the two rules ever to differ, the pass's own reads name what
/// is missing, a round more.
fn plan(fetched: &Fetched, epoch: u64, head: &Head, sizes: &BTreeMap<SegId, u64>) -> Step<Vec<Ask>> {
    let c = match checkpoint_of(fetched, head) {
        Step::Done(Some(c)) => c,
        Step::Done(None) => return Step::Done(Vec::new()),
        Step::Needs(n) => return Step::Needs(n),
        Step::Failed(why) => return Step::Failed(why),
    };
    let mut live: BTreeMap<SegId, Vec<u32>> = BTreeMap::new();
    match entries_of(fetched, &c, |_| true, |_, loc| live.entry(loc.seg).or_default().push(loc.offset)) {
        Step::Done(()) => {}
        Step::Needs(n) => return Step::Needs(n),
        Step::Failed(why) => return Step::Failed(why),
    }
    let images = |seg: &SegId| sizes.get(seg).map_or(0, |b| b.saturating_sub(u64::from(SEGMENT_FIXED_BYTES)) / u64::from(EXTENT_BYTES));
    let mut chosen: Vec<(SegId, Vec<u32>)> = live.into_iter().filter(|(seg, ext)| seg.epoch != epoch && images(seg) > 0 && (ext.len() as u64) * 100 < images(seg) * clean::COMPACT_LIVE_PERCENT_MAX).collect();
    chosen.sort_by_key(|(seg, ext)| ((ext.len() as u64) * 1000 / images(seg).max(1), *seg));
    let (mut moved, mut asks) = (0u64, Vec::new());
    for (seg, ext) in chosen {
        if (moved + ext.len() as u64) * u64::from(EXTENT_BYTES) > PASS_BYTES {
            break;
        }
        moved += ext.len() as u64;
        let name = fpac_format::segment_name(seg);
        asks.extend(ext.into_iter().map(|offset| Ask::Range { name: name.clone(), offset: u64::from(offset), len: EXTENT_BYTES as usize }).filter(|a| !fetched.has(a)));
    }
    Step::Done(asks)
}

/// One run of a pass as life `epoch` (the platform's, minted while the disk
/// sleeps) from `head` (its stored head, clean), with `sizes` (each segment
/// object's bytes, from the bucket's listing): what it moved, none when no
/// segment was worth it, or what it still needs (`plan`'s first).
pub fn pass(fetched: &Fetched, epoch: u64, head: &Head, sizes: &BTreeMap<SegId, u64>) -> Step<Option<Moved>> {
    assert!(epoch > head.epoch && head.clean, "a pass is a later life than a clean head's");
    match plan(fetched, epoch, head, sizes) {
        Step::Done(asks) if asks.is_empty() => {}
        Step::Done(asks) | Step::Needs(asks) => return Step::Needs(asks),
        Step::Failed(why) => return Step::Failed(why),
    }
    let mut gate = Gate::new(fetched);
    let run = clean::compact(&mut gate, &info(epoch, head), sizes, PASS_BYTES, |_| true).map_err(|e| e.to_string());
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

/// Each extent of `extents` as `head` names it, by FPAC's format alone,
/// read from `fetched`: its checkpoint and the pages that map them, each
/// against the sum its parent names, then each image against its own
/// sum64; its SHA-256 (one the map names nowhere reads as zeros). All the
/// reads one round needs are named at once.
pub fn sums(fetched: &Fetched, head: &Head, extents: &[u64]) -> Step<Vec<[u8; 32]>> {
    let c = match checkpoint_of(fetched, head) {
        Step::Done(Some(c)) => c,
        Step::Done(None) => return Step::Failed("a head with no checkpoint maps nothing".into()),
        Step::Needs(n) => return Step::Needs(n),
        Step::Failed(why) => return Step::Failed(why),
    };
    let wanted: std::collections::BTreeSet<u64> = extents.iter().copied().collect();
    let pages: std::collections::BTreeSet<u32> = extents.iter().map(|e| (e / u64::from(PAGE_EXTENTS)) as u32).collect();
    let mut locs: BTreeMap<u64, Loc> = BTreeMap::new();
    match entries_of(fetched, &c, |p| pages.contains(&p), |e, loc| {
        if wanted.contains(&e) {
            locs.insert(e, loc);
        }
    }) {
        Step::Done(()) => {}
        Step::Needs(n) => return Step::Needs(n),
        Step::Failed(why) => return Step::Failed(why),
    }
    let image = EXTENT_BYTES as usize;
    let zeros: [u8; 32] = Sha256::digest(vec![0u8; image]).into();
    let (mut out, mut needs) = (Vec::with_capacity(extents.len()), Vec::new());
    for &e in extents {
        let Some(loc) = locs.get(&e) else {
            out.push(zeros);
            continue;
        };
        let name = fpac_format::segment_name(loc.seg);
        match fetched.range_of(&name, u64::from(loc.offset), image) {
            None => needs.push(Ask::Range { name, offset: u64::from(loc.offset), len: image }),
            Some(None) => return Step::Failed(format!("{name}, which extent {e} reads from, is gone")),
            Some(Some(b)) if loc.len != EXTENT_BYTES || b.len() != image || fpac_format::sum64(b) != loc.sum => return Step::Failed(format!("extent {e} is not its sum in {name}")),
            Some(Some(b)) => out.push(Sha256::digest(b).into()),
        }
    }
    if needs.is_empty() {
        Step::Done(out)
    } else {
        Step::Needs(needs)
    }
}

/// The check before a pass's head is posted: each extent it moved, read
/// through its new `head` from what the bucket holds now (`fetched`, read
/// back after its puts landed, never its own copies), is the bytes the old
/// head named (`before`, `sums`' answer). Done: the head may be posted.
pub fn check(fetched: &Fetched, head: &Head, extents: &[u64], before: &[[u8; 32]]) -> Step<()> {
    assert_eq!(extents.len(), before.len(), "a sum for each extent moved");
    match sums(fetched, head, extents) {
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
    use fpac_store::{Kind, MemCache, OpenInfo, Store};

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
        life_booting(b, epoch, head, &[], writes)
    }

    /// `life`, its boot first reading `boot`, as a mount notes what its boot
    /// reads for its sleep's pack.
    fn life_booting(b: &mut Bucket, epoch: u64, head: Option<&Head>, boot: &[u64], writes: &[u64]) -> Head {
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
        s.record_boot();
        let mut buf = vec![0u8; EXTENT_BYTES as usize];
        for &e in boot {
            s.read(b, &mut cache, e, &mut buf).unwrap();
        }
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
        let (before, rounds) = b.rounds(&mut fetched, |f| sums(f, head, &moved.extents));
        assert_eq!(rounds, 1, "the old head's sums from what the pass read");
        let before = before.unwrap();
        for (name, body) in &moved.puts {
            assert_eq!(b.put(name, body).unwrap(), Put::Created, "{name} is new");
        }
        let (checked, rounds) = b.rounds(&mut Fetched::default(), |f| check(f, &moved.head, &moved.extents, &before));
        assert!(rounds <= 4, "its check took {rounds} rounds: its checkpoint, its pages, its images");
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

    /// Goal: a pass over a disk whose live data spreads over many map pages
    /// takes a few rounds however many there are: its checkpoint, every
    /// page at once, the live images it moves, the store's own open (Codex
    /// on this change's first head: a page a round passed `ROUNDS_MAX`).
    /// Method: a disk with garbage across 24 pages, compacted (its rounds
    /// asserted in `compacted`), then every extent read.
    #[test]
    fn a_pass_over_many_pages_takes_a_few_rounds() {
        let mut b = Bucket::default();
        let page = u64::from(PAGE_EXTENTS);
        let all: Vec<u64> = (0..24).flat_map(|p| (0..8).map(move |j| p * page + j)).collect();
        let h1 = life(&mut b, 1, None, &all);
        let again: Vec<u64> = all.iter().copied().filter(|e| e % 8 != 0).collect();
        let h2 = life(&mut b, 2, Some(&h1), &again);
        let expected: BTreeMap<u64, Vec<u8>> = all.iter().map(|&e| (e, content(e, if e % 8 == 0 { 1 } else { 2 }))).collect();
        let (moved, checked) = compacted(&mut b, 3, &h2);
        assert_eq!(checked, Ok(()));
        assert_eq!(moved.extents, all.iter().copied().filter(|e| e % 8 == 0).collect::<Vec<_>>());
        reads(&mut b, 4, &moved.head, &expected);
    }

    /// Goal: a wake from the compacted head that takes its boot extents from
    /// the pack its checkpoint names, before any page (as FPAC's mount
    /// does), reads every byte as before: the compaction's checkpoint names
    /// the head's own pack, and the pages its next open loads to check it,
    /// as the head's did (FPAC v0.1.3), the pack's images the disk's bytes still (a
    /// compaction moves extents, it changes none), and a packed image of a
    /// moved extent, its old segment no longer listed, is not taken (Codex
    /// on this change). Method: a disk whose second life's boot read the
    /// extents the compaction moves, so its pack holds them; compacted;
    /// the next open installs the whole pack, then reads every extent.
    #[test]
    fn a_wake_through_the_compacted_heads_pack_reads_every_byte() {
        let mut b = Bucket::default();
        let all: Vec<u64> = (0..256).collect();
        let h1 = life(&mut b, 1, None, &all);
        let survivors: Vec<u64> = all.iter().copied().filter(|e| e % 10 == 0).collect();
        let again: Vec<u64> = all.iter().copied().filter(|e| e % 10 != 0).collect();
        let h2 = life_booting(&mut b, 2, Some(&h1), &survivors, &again);
        let expected: BTreeMap<u64, Vec<u8>> = all.iter().map(|&e| (e, content(e, if e % 10 == 0 { 1 } else { 2 }))).collect();
        let (moved, checked) = compacted(&mut b, 3, &h2);
        assert_eq!((checked, moved.extents.clone()), (Ok(()), survivors.clone()));
        let checkpoint = |h: &Head| {
            let c = h.checkpoint.expect("a checkpoint");
            fpac_format::decode_checkpoint(&b.0[&fpac_format::checkpoint_name(c.epoch, c.seq)]).unwrap()
        };
        let (before, after) = (checkpoint(&h2), checkpoint(&moved.head));
        assert!(before.pack.is_some() && after.pack == before.pack, "the compaction's checkpoint names the head's pack");
        // and the pages its next open loads to check that pack, as the
        // head's did (FPAC v0.1.3, FIN-933: a pack places nothing by itself)
        assert!(!before.boot_pages.is_empty() && after.boot_pages == before.boot_pages, "the compaction's checkpoint names the head's boot pages: {:?}, then {:?}", before.boot_pages, after.boot_pages);
        let mut s = Store::open(&mut b, &info(4, &moved.head)).unwrap();
        let mut cache = MemCache::default();
        let (name, pr) = s.pack_to_fetch().expect("its checkpoint names a pack");
        let body = b.0[&name].clone();
        let v = s.pack_header(&name, &pr, &body).unwrap();
        let mut installed = 0;
        for (off, len) in Store::pack_ranges(&v, 0, u64::MAX) {
            installed += s.pack_install(&mut cache, &v, off, &body[off as usize..(off + len) as usize]).unwrap();
        }
        assert!(installed > 0, "the pack's images of extents that did not move are taken");
        let mut buf = vec![0u8; EXTENT_BYTES as usize];
        for (e, want) in &expected {
            s.read(&mut b, &mut cache, *e, &mut buf).unwrap();
            assert!(buf == *want, "extent {e}");
        }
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
        let before = b.rounds(&mut fetched, |f| sums(f, &head, &moved.extents)).0.unwrap();
        for (name, body) in &moved.puts {
            b.put(name, body).unwrap();
        }
        // bytes that differ from the old head's: the check names the extent
        let mut wrong = before.clone();
        wrong[1] = wrong[0];
        let checked = b.rounds(&mut Fetched::default(), |f| check(f, &moved.head, &moved.extents, &wrong)).0;
        assert_eq!(checked, Err(format!("extent {} reads otherwise through the new head", moved.extents[1])));
        // damaged in the bucket after its put
        let seg = moved.puts.iter().find(|(n, _)| n.starts_with("e3/s")).map(|(n, _)| n.clone()).unwrap();
        let body = b.0.get_mut(&seg).unwrap();
        let last = body.len() - 1;
        body[last] ^= 0x40;
        let checked = b.rounds(&mut Fetched::default(), |f| check(f, &moved.head, &moved.extents, &before)).0;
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
