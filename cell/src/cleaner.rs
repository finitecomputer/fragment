//! The cleaner Worker (FIN-783; docs/computers.md, "A disk"): this crate
//! built with its `cleaner` feature alone (lib.rs, "Two Workers, one crate"),
//! deployed as its own Worker beside the cell from the same run and release
//! (cell/wrangler.cleaner.jsonc; xtask/src/deploy.rs), so a disk's deletes
//! cost no fragment's isolate anything (Paul, 2026-12-01: "the cleaner runs
//! in its own Worker, like the admin split"). Only the cell's `CLEANER`
//! binding reaches it: no route, no workers.dev or preview URL. It binds the
//! platform's bucket and nothing else.
//!
//! One call, `POST /clean`, from a sleeping computer's Durable Object, at
//! most once a day (its count of what it keeps, computer/object.rs): the disk's
//! prefix and the heads the DO stores. It lists the prefix whole, reads the
//! checkpoints it keeps, each checked against the sum its head names or
//! R2's own, plans by `fragment_core::computer::clean` (FPAC's rule), and,
//! when asked to, deletes what the plan names, `DELETES_MAX` at most, only
//! well within the turn the DO gave it (`Clean::until_ms`). A pass that
//! cannot tell (a listing past its pages, a kept checkpoint missing,
//! unreadable or not its sum) deletes nothing and says why.

use std::collections::BTreeMap;

use fragment_core::computer::clean::{self, Skip};
use fragment_core::computer::compact::{self, Fetched, Step};
use fragment_core::computer::fpac::{self, Head};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use worker::{Env, Method, Request, Response};

use crate::error::{CellError, CellResult};
use crate::js;

/// The cell's binding to the cleaner Worker (cell/wrangler.jsonc `services`).
pub const BINDING: &str = "CLEANER";
/// Pages (1000 objects each) a pass lists, at most: a disk's prefix whole
/// (its live objects, FPAC's 16,384 segments and their map pages, and what
/// a day or more of rewrites left), or no deletes.
pub const LIST_PAGES: usize = 100;

/// A pass the DO asks for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Clean {
    /// The computer's id: its disk's prefix is `fpac::disk_prefix`'s.
    pub computer: String,
    /// Its head, and the head its start falls back to, as the DO stores
    /// them (`Head::encode`).
    pub head: String,
    pub back: Option<String>,
    /// Objects younger than this stay (`clean::CLEAN_AGE_MS_MIN`; a test
    /// fleet's lever, less).
    pub age_ms_min: i64,
    /// Delete what the plan names (the deployment's switch); else plan only.
    pub delete: bool,
    /// When the turn its DO gave it ends (ms; `ComputerCell::counting`):
    /// no count of the disk lists before then, and the pass deletes only
    /// well within it (`clean::may_delete`), whenever the DO stops waiting.
    pub until_ms: i64,
    /// Every life up to it charged whole for its writes
    /// (`written::Written::settled`; 0, a disk never counted): no object of
    /// a later life goes yet, so each is charged before it may. None from a
    /// cell before disk writes were charged (a rollback of the cell alone):
    /// it plans, and deletes nothing (Codex on PR 4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charged: Option<u64>,
}

/// What a pass found and did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cleaned {
    /// The objects its listing found, and their bytes.
    pub objects: u64,
    pub bytes: u64,
    /// What its plan named, and its bytes.
    pub planned: u64,
    pub planned_bytes: u64,
    /// What it deleted (`planned`, when asked to delete).
    pub deleted: u64,
    /// Why it planned nothing, when it could not tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
}

/// The cell's side: a pass asked of the cleaner Worker through its binding
/// (cell/wrangler.jsonc `services`), its answer as it said it. A deployment
/// that binds none has no cleaner: none asked (computer/object.rs). The
/// Computer's module's alone (lib.rs, "One Worker, several Wasm modules").
#[cfg(feature = "computer")]
pub(crate) async fn ask(env: &Env, ask: &Clean) -> CellResult<Cleaned> {
    let bytes = call(env, "clean", serde_json::to_string(ask).expect("a pass serializes")).await?;
    serde_json::from_slice(&bytes).map_err(|e| CellError::host(format!("the cleaner's answer: {e}")))
}

/// A call of the cleaner Worker's route `path` with `body`, through its
/// binding: its answer's bytes, or why not. One for both routes, not one
/// per answer's type (each its own state machine in the cell's Wasm).
#[cfg(feature = "computer")]
async fn call(env: &Env, path: &str, body: String) -> CellResult<Vec<u8>> {
    let worker = env.service(BINDING).map_err(|_| CellError::host(format!("this deployment binds no cleaner Worker ({BINDING})")))?;
    let mut init = worker::RequestInit::new();
    init.with_method(Method::Post).with_body(Some(body.into()));
    let mut answer = worker.fetch_request(Request::new_with_init(&format!("https://cleaner.internal/{path}"), &init)?).await?;
    let bytes = answer.bytes().await?;
    if answer.status_code() != 200 {
        return Err(CellError::host(format!("the cleaner answered {}: {}", answer.status_code(), String::from_utf8_lossy(&bytes))));
    }
    Ok(bytes)
}

/// The cleaner Worker's routes (its `fetch`, lib.rs): `POST /clean` and
/// `POST /compact`.
pub async fn route(mut req: Request, env: &Env) -> CellResult<Response> {
    if req.method() != Method::Post {
        return Err(CellError::new(fragment_proto::ErrorCode::NotFound, "no such route"));
    }
    match req.path().as_str() {
        "/clean" => {
            let ask: Clean = serde_json::from_slice(&crate::read_body(&mut req, 4096).await?).map_err(|e| CellError::invalid(format!("a pass: {e}")))?;
            Ok(Response::from_json(&pass(env, &ask).await?)?)
        }
        "/compact" => {
            let ask: Compact = serde_json::from_slice(&crate::read_body(&mut req, 4096).await?).map_err(|e| CellError::invalid(format!("a compaction: {e}")))?;
            Ok(Response::from_json(&compaction(env, &ask).await?)?)
        }
        _ => Err(CellError::new(fragment_proto::ErrorCode::NotFound, "no such route")),
    }
}

/// A compaction the DO asks for (`compact`): its disk, its stored head
/// (clean), the epoch it minted for it, and when its turn ends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Compact {
    pub computer: String,
    pub head: String,
    pub epoch: u64,
    pub until_ms: i64,
}

/// What a compaction did: the head for its DO to post (none: nothing
/// moved, or it could not, and why), what it moved, and what it put.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Compacted {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    pub segments: u64,
    pub extents: u64,
    pub objects: u64,
    pub bytes: u64,
    pub rounds: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
}

/// The cell's side of a compaction (`ask`'s): the Computer's module's
/// alone, as `ask`.
#[cfg(feature = "computer")]
pub(crate) async fn ask_compact(env: &Env, ask: &Compact) -> CellResult<Compacted> {
    let bytes = call(env, "compact", serde_json::to_string(ask).expect("a compaction serializes")).await?;
    serde_json::from_slice(&bytes).map_err(|e| CellError::host(format!("the cleaner's answer: {e}")))
}

/// Fetches what a run named into `fetched`, within the pass's bound,
/// weighed before any is fetched (`sizes`: each object's bytes, as listed
/// or put).
async fn fetch(env: &Env, prefix: &str, fetched: &mut Fetched, asks: &[compact::Ask], sizes: &BTreeMap<String, u64>) -> CellResult<Result<(), String>> {
    let more: u64 = asks
        .iter()
        .map(|a| match a {
            compact::Ask::Whole(name) => sizes.get(name).copied().unwrap_or(0),
            compact::Ask::Range { len, .. } => *len as u64,
        })
        .sum();
    if fetched.bytes() + more > compact::FETCHED_BYTES_MAX {
        return Ok(Err(format!("its reads would pass {} bytes", compact::FETCHED_BYTES_MAX)));
    }
    for a in asks {
        let body = match a {
            compact::Ask::Whole(name) => js::blob_whole(env, js::BLOBS, &format!("{prefix}{name}"), compact::FETCHED_BYTES_MAX).await?.map(|(b, _)| b),
            compact::Ask::Range { name, offset, len } => js::blob_range(env, &format!("{prefix}{name}"), *offset, *len as u64).await?,
        };
        fetched.add(a, body);
        if fetched.bytes() > compact::FETCHED_BYTES_MAX {
            return Ok(Err(format!("its reads pass {} bytes", compact::FETCHED_BYTES_MAX)));
        }
    }
    Ok(Ok(()))
}

/// Runs `run` over what is fetched, fetching what it names, `ROUNDS_MAX`
/// rounds at most.
async fn rounds<T>(env: &Env, prefix: &str, sizes: &BTreeMap<String, u64>, fetched: &mut Fetched, done: &mut Compacted, run: impl Fn(&Fetched) -> Step<T>) -> CellResult<Result<T, String>> {
    for _ in 0..compact::ROUNDS_MAX {
        done.rounds += 1;
        match run(fetched) {
            Step::Done(t) => return Ok(Ok(t)),
            Step::Failed(why) => return Ok(Err(why)),
            Step::Needs(asks) => {
                if let Err(why) = fetch(env, prefix, fetched, &asks, sizes).await? {
                    return Ok(Err(why));
                }
            }
        }
    }
    Ok(Err(format!("its reads took past {} rounds", compact::ROUNDS_MAX)))
}

/// A compaction (`compact`'s): runs FPAC's own over what it fetches, sums
/// what it moved as the old head names it, puts its new objects (only
/// where nothing is), reads them back through the new head and checks
/// each extent against those sums. Only then is its head answered, for
/// its DO to post by the head's rules; any other way, none, and the old
/// head stands.
async fn compaction(env: &Env, ask: &Compact) -> CellResult<Compacted> {
    let prefix = fpac::disk_prefix(&ask.computer).ok_or_else(|| CellError::invalid("a compaction names a computer's id"))?;
    let head = Head::decode(&ask.head).filter(|h| h.clean && ask.epoch > h.epoch).ok_or_else(|| CellError::invalid(format!("a compaction starts from a clean head before its epoch: {:?}", ask.head)))?;
    let mut done = Compacted::default();
    let skip = |done: Compacted, why: String| Ok(Compacted { skipped: Some(why), ..done });
    let (listed, whole) = js::blob_listed(env, js::BLOBS, &prefix, LIST_PAGES).await?;
    if !whole {
        return skip(done, format!("its prefix lists past {LIST_PAGES} pages"));
    }
    let sizes = compact::segment_sizes(listed.iter().map(|o| (&o.key[prefix.len()..], o.size)));
    let mut bytes: BTreeMap<String, u64> = listed.iter().map(|o| (o.key[prefix.len()..].to_string(), o.size)).collect();
    drop(listed);
    let mut fetched = Fetched::default();
    let moved = match rounds(env, &prefix, &bytes, &mut fetched, &mut done, |f| compact::pass(f, ask.epoch, &head, &sizes)).await? {
        Ok(Some(m)) => m,
        Ok(None) => return Ok(done),
        Err(why) => return skip(done, why),
    };
    done.segments = moved.segments as u64;
    done.extents = moved.extents.len() as u64;
    let before = match rounds(env, &prefix, &bytes, &mut fetched, &mut done, |f| compact::sums(f, &head, &moved.extents)).await? {
        Ok(b) => b,
        Err(why) => return skip(done, why),
    };
    drop(fetched);
    if js::now_ms() >= ask.until_ms {
        return skip(done, "its turn ended before its puts".into());
    }
    for (name, body) in &moved.puts {
        let sum: [u8; 32] = Sha256::digest(body).into();
        if !js::blob_put_new(env, js::BLOBS, &format!("{prefix}{name}"), body, &sum).await? {
            return skip(done, format!("{name} was there already"));
        }
        done.objects += 1;
        done.bytes += body.len() as u64;
        bytes.insert(name.clone(), body.len() as u64);
    }
    // its bodies landed: the check reads them back from the bucket alone
    let compact::Moved { head: new_head, extents, .. } = moved;
    let mut back = Fetched::default();
    match rounds(env, &prefix, &bytes, &mut back, &mut done, |f| compact::check(f, &new_head, &extents, &before)).await? {
        Ok(()) => {}
        Err(why) => return skip(done, format!("its check: {why}")),
    }
    if js::now_ms() >= ask.until_ms {
        return skip(done, "its turn ended before its head".into());
    }
    done.head = Some(new_head.encode());
    Ok(done)
}

async fn pass(env: &Env, ask: &Clean) -> CellResult<Cleaned> {
    let prefix = fpac::disk_prefix(&ask.computer).ok_or_else(|| CellError::invalid("a pass names a computer's id"))?;
    let read_head = |line: &str| Head::decode(line).ok_or_else(|| CellError::invalid(format!("a head: {line:?}")));
    let head = read_head(&ask.head)?;
    let back = ask.back.as_deref().map(read_head).transpose()?;
    let now = js::now_ms();
    let (listed, whole) = js::blob_listed(env, js::BLOBS, &prefix, LIST_PAGES).await?;
    let mut done = Cleaned { objects: listed.len() as u64, bytes: listed.iter().map(|o| o.size).sum(), ..Cleaned::default() };
    if !whole {
        done.skipped = Some(format!("its prefix lists past {LIST_PAGES} pages"));
        return Ok(done);
    }
    let names: Vec<&str> = listed.iter().map(|o| &o.key[prefix.len()..]).collect();
    let kept = match clean::kept(&head, back.as_ref(), &names) {
        Ok(kept) => kept,
        Err(Skip::NoCheckpoint) => return Ok(Cleaned { skipped: Some("a head names no checkpoint".into()), ..done }),
        Err(Skip::Unlisted(name)) => return Ok(Cleaned { skipped: Some(format!("the checkpoint {name} is not listed")), ..done }),
    };
    let mut read = Vec::with_capacity(kept.len());
    for k in &kept {
        let key = format!("{prefix}{}", k.name);
        let Some((body, r2_sum)) = js::blob_whole(env, js::BLOBS, &key, clean::CHECKPOINT_BYTES_MAX).await? else {
            return Ok(Cleaned { skipped: Some(format!("the checkpoint {} is gone", k.name)), ..done });
        };
        let sum: [u8; 32] = Sha256::digest(&body).into();
        let want = k.sum.or(r2_sum);
        if want != Some(sum) {
            return Ok(Cleaned { skipped: Some(format!("the checkpoint {} is not its sum", k.name)), ..done });
        }
        match clean::read_checkpoint(&k.name, &body) {
            Ok(c) => read.push(c),
            Err(e) => return Ok(Cleaned { skipped: Some(format!("the checkpoint {}: {e}", k.name)), ..done }),
        }
    }
    let aged: Vec<(String, i64)> = listed.iter().map(|o| (o.key[prefix.len()..].to_string(), now - o.uploaded_ms)).collect();
    let planned = clean::plan(&head, back.as_ref(), ask.charged, &read, &aged, ask.age_ms_min);
    let named: std::collections::HashSet<&str> = planned.iter().map(String::as_str).collect();
    done.planned = planned.len() as u64;
    done.planned_bytes = listed.iter().filter(|o| named.contains(&o.key[prefix.len()..])).map(|o| o.size).sum();
    if ask.delete && !planned.is_empty() {
        if ask.charged.is_none() {
            return Ok(Cleaned { skipped: Some("its cell charges no disk writes: nothing deleted".into()), ..done });
        }
        if !clean::may_delete(js::now_ms(), ask.until_ms) {
            return Ok(Cleaned { skipped: Some("its turn was ending: nothing deleted".into()), ..done });
        }
        let keys: Vec<String> = planned.iter().map(|n| format!("{prefix}{n}")).collect();
        js::blob_delete(env, js::BLOBS, &keys).await?;
        done.deleted = done.planned;
    }
    Ok(done)
}
