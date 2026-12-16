//! A fragment life's search index (docs/api.md, "A fragment's search"):
//! one `SearchIndex` Durable Object a life, named by its scope
//! (`fragment_core::searchable::scope`) and called by that fragment's
//! supervisor alone (searchable.rs, through `routed::send`), which decides
//! who reads and writes it, embeds, and forgets. This holds the rows and
//! answers: each source's sections in chunks, their words (FTS5, by
//! field) and vectors (`fragment_core::search_index`), and a search's two
//! legs, fused.
//!
//! An object of its own, not the supervisor's tables (FIN-310): a search
//! is synchronous work (about 5 ms at 10k chunks, 65 ms at 100k), which
//! here holds up only other searches of the same index, never its app;
//! its storage is its own; and its life's end is one `deleteAll`.
//!
//! A write is one transaction, so a search sees one revision of a source
//! or the other. Each index holds the vectors of one space (the
//! deployment's embeddings): a write in another clears it first, and its
//! sources are written again by their apps (the supervisor logs it). The
//! meaning leg reads every chunk's sign code from memory (`Resident`),
//! read again after a write.
//!
//! **Its end** (`end`: the life ended, ended.rs) releases its storage
//! whole, then marks it ended, so a write sent before the end that lands
//! after it writes nothing.
//!
//! **Deleted text** leaves every answer in its write's transaction, and the
//! words index's segments at the next fold (the alarm, `FOLD_AFTER_MS`
//! after a removal: FTS5 `optimize`). SQLite's freed pages keep its bytes
//! until reused (DO SQLite refuses `secure_delete` and `VACUUM`), and
//! Cloudflare's point-in-time recovery keeps 30 days of every object's
//! history: Paul's call, FIN-310 decision 4.

use std::collections::BTreeMap;

use base64::Engine;
use fragment_core::search_index as engine;
use fragment_proto::search as wire;
use serde::{Deserialize, Serialize};

/// Chunks an index holds before the status says to split it into child
/// fragments (FIN-310: a search stays under about 15 ms warm).
pub(crate) const CHUNKS_SPLIT: u64 = 25_000;
/// Chunks an index holds at most: a write past it is refused (507).
pub(crate) const CHUNKS_MAX: u64 = 50_000;

/// A source, whole, as the supervisor sends it: its chunks embedded
/// (`vector`, base64 of a held vector's code then its int8, or none:
/// a hash this index holds, or a deployment that embeds nothing).
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Write {
    pub source: String,
    pub revision: String,
    pub replaces: Option<String>,
    pub title: String,
    pub at: Option<String>,
    pub fields: BTreeMap<String, String>,
    /// The space its vectors are in; none, the deployment embeds nothing.
    pub space: Option<wire::Space>,
    pub sections: Vec<WriteSection>,
    /// Its writer's fence (`engine::admits`), if it sends one.
    #[serde(default)]
    pub fence: Option<u64>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WriteSection {
    pub id: String,
    pub heading: Option<String>,
    pub context: Vec<String>,
    pub at: Option<String>,
    pub location: Option<wire::Location>,
    pub chunks: Vec<WriteChunk>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WriteChunk {
    pub body: String,
    pub hash: String,
    pub vector: Option<String>,
}

/// A held vector as a write carries it.
pub(crate) fn held_b64(h: &engine::Held) -> String {
    let bytes: Vec<u8> = h.code.iter().copied().chain(h.q.iter().map(|x| *x as u8)).collect();
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// What a write came to.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Wrote {
    /// Written (`written` false: that revision was its already), in
    /// `chunks`; `cleared`, the index held another space's and was
    /// emptied first.
    Written { written: bool, chunks: usize, cleared: bool },
    /// `replaces` is not the source's revision now. Here and below,
    /// `cleared` as above: a clear comes first, so a refused write may
    /// follow one, and its writer is told so it writes every source again.
    Conflict {
        current: Option<String>,
        #[serde(default)]
        cleared: bool,
    },
    /// A chunk sent without its vector is one the index no longer holds
    /// (a write in between took it): sent again, embedded.
    MissingVectors {
        #[serde(default)]
        cleared: bool,
    },
    /// Past `max` (`CHUNKS_MAX`, or a test fleet's lower), with `chunks`
    /// held.
    Full {
        chunks: u64,
        max: u64,
        #[serde(default)]
        cleared: bool,
    },
    /// Its writer's fence is below `fence`, the source's: nothing is
    /// written (a newer write or delete of it was taken).
    Fenced { fence: u64 },
    /// Its life ended: nothing is written.
    Ended,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Ask {
    pub q: String,
    pub limit: usize,
    /// `hybrid`, `lexical` or `semantic`, as the supervisor resolved it.
    pub mode: wire::Mode,
    pub fields: BTreeMap<String, String>,
    pub after: Option<String>,
    pub before: Option<String>,
    /// The question's float32 vector, base64, in `space`.
    pub vector: Option<String>,
    pub space: Option<wire::Space>,
    /// Whether to say what it knows of the question's words, for a
    /// question across fragments (`wire::WordStats`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub words: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Page {
    pub after: String,
    pub limit: usize,
}

// The object: a Wasm module of its own in the cell's Worker (lib.rs,
// "One Worker, several Wasm modules"), which the cell's own holds none of.
#[cfg(feature = "search_index")]
mod object;
