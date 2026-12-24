//! The disks beside.mjs puts in a bucket: each as crates/core's own tests
//! make one (computer/compact.rs, `life_booting`), its objects as files and
//! the head each of its lives left (`Head::encode`) in heads.json.

use std::collections::BTreeMap;
use std::path::Path;

use fpac_remote::{Put, RemoteError};
use fpac_store::{Kind, MemCache, OpenInfo, RemoteGate, Store};
use fragment_core::computer::fpac::{Head, DISK_VOLUME_BYTES};
use sha2::{Digest, Sha256};

const EXTENT: u64 = 64 << 10;
const VOLUME: u64 = DISK_VOLUME_BYTES - DISK_VOLUME_BYTES % EXTENT;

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

fn store_head(h: &Head) -> fpac_store::Head {
    fpac_remote::Head::decode(&h.encode()).expect("core's head is FPAC's line")
}

fn core_head(h: &fpac_store::Head) -> Head {
    Head::decode(&h.encode()).expect("FPAC's head is core's line")
}

fn content(e: u64, life: u64) -> Vec<u8> {
    let mut x = e.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ life;
    (0..EXTENT)
        .map(|_| {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (x >> 56) as u8
        })
        .collect()
}

fn life(b: &mut Bucket, epoch: u64, head: Option<&Head>, boot: &[u64], writes: &[u64]) -> Head {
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
    let mut buf = vec![0u8; EXTENT as usize];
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

/// A disk of `lives`, each what its boot reads and what it writes.
fn disk(out: &Path, name: &str, lives: &[(Vec<u64>, Vec<u64>)]) {
    let mut b = Bucket::default();
    let mut heads: Vec<Head> = Vec::new();
    for (n, (boot, writes)) in lives.iter().enumerate() {
        let head = life(&mut b, n as u64 + 1, heads.last(), boot, writes);
        heads.push(head);
    }
    let dir = out.join(name);
    for (object, body) in &b.0 {
        let file = dir.join("objects").join(object);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, body).unwrap();
    }
    std::fs::write(dir.join("heads.json"), serde_json::to_string(&heads.iter().map(Head::encode).collect::<Vec<_>>()).unwrap()).unwrap();
    println!("{name}: {} objects, {} bytes, {} heads", b.0.len(), b.0.values().map(Vec::len).sum::<usize>(), heads.len());
}

fn main() {
    let out = std::env::args().nth(1).expect("where the disks go");
    let out = Path::new(&out);
    // the disks bench-cell times are others than those compared (`timed`), so
    // a build may learn from the ones and be timed on the others
    let timed = std::env::args().nth(2).is_some_and(|a| a == "timed");
    let or = |compared: u64, other: u64| if timed { other } else { compared };
    let (all, live) = (or(256, 330), or(10, 7));
    let tenth = |of: std::ops::Range<u64>| of.filter(|e| e % live != 0).collect::<Vec<_>>();
    // its first life's segments mostly dead
    disk(out, "garbage", &[(vec![], (0..all).collect()), (vec![], tenth(0..all))]);
    // nothing worth moving
    disk(out, "tidy", &[(vec![], (0..or(40, 57)).collect())]);
    // eight lives over one another, a boot's pack in each, their extents
    // far apart (many pages)
    let far = |n: u64| (0..or(64, 81)).map(|e| e * or(4001, 3089) + n % 3).collect::<Vec<_>>();
    let lives: Vec<_> = (0..8u64).map(|n| (if n == 0 { vec![] } else { far(n - 1)[..8].to_vec() }, far(n))).collect();
    disk(out, "lives", &lives);
    // the first, its extents far apart
    let apart: Vec<u64> = (0..or(300, 370)).map(|e| e * or(1021, 809)).collect();
    let again = apart.iter().copied().enumerate().filter(|(n, _)| *n as u64 % or(12, 9) != 0).map(|(_, e)| e).collect();
    disk(out, "apart", &[(vec![], apart), (vec![], again)]);
}
