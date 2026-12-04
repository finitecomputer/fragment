//! A fragment's search (docs/api.md, "A fragment's search"): its sources'
//! sections, indexed in a `SearchIndex` object of the life's own
//! (search_index.rs), named by its scope (`searchable::scope`: its
//! identity, its incarnation, `members`), which no caller names. Opt-in:
//! nothing is held for a fragment until an editor writes a source, and a
//! fragment that never searches costs nothing: a life that never wrote
//! one (`MetaKey::Search` unset) answers a search empty, `indexed: false`,
//! embedding nothing and waking no index.
//!
//! The fragment is the authority. A reader (a viewer up) searches its
//! index; an editor writes it; the role is checked before anything is
//! read or sent, so a member removed reads nothing more. Writes and
//! questions are embedded here (models.rs `embedded`, on the deployment's
//! embeddings slot, in chunks the slot reads whole), a write paid for by
//! the fragment's owner and a question by its asker (an agent's owner);
//! an anonymous reader's question is searched by its words alone. A
//! deployment that embeds nothing (`Models::embeddings_refused`: a private
//! one without a private slot) indexes and searches by words alone.
//!
//! A question the platform embedded already (`search_asked`, the
//! meta-brain's fan-out across fragments) is searched by the vector it
//! carries, never embedded again, so its asker pays once.
//!
//! The fragment's own app writes and asks its index through its `Search`
//! capability (`app_upsert`, `app_query`; fragment/calls.rs, entry.mjs,
//! platform.mjs's `this.searchIndex`), as
//! the fragment itself: no role, and its owner pays for its questions too.
//!
//! A source named by one of the fragment's paths is forgotten when a move
//! of main deletes that file (`search_forget`, plane.rs): written to
//! `search_forget` in the move's turn, deleted from the index by the alarm
//! it arms (and before a search), a failure tried again later, and left
//! out of every answer until it is gone.
//!
//! One source is sent one thing at a time (`Sending`): a write of a
//! source waits for a forget of it in flight, and sends any still to send
//! before itself, whenever it is due, or is refused; so no forget ever
//! lands after a later write.
//!
//! A life's index is ended when the life ends (ended.rs), with its
//! database and blobs, if that life may have written it (`MetaKey::Search`,
//! set before its first write is sent, recorded with the ended life): its
//! storage released, and every write refused after, one sent before and
//! landing after too. A write checks the life after each wait
//! (`search_life`), so one the end overtook writes nothing, and marks
//! nothing of the next life.

use std::collections::{HashMap, HashSet};

use fragment_core::search_index as engine;
use fragment_core::searchable as rules;
use fragment_proto::search as wire;
use fragment_proto::{ErrorCode, IdentityKind, Role};
use futures_util::future::{join, join_all};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use worker::*;

use crate::error::{CellError, CellResult};
use crate::fragment::{json_response, Caller, FragmentCell, MetaKey};
use crate::models::{embedded, Embedding, InFragment};
use crate::routed::Routed;
use crate::search_index::{self as index, Wrote};

/// Forgotten sources a pass deletes from the index, at most.
const FORGETS_PER_PASS: i64 = 100;
/// How long after a failed try a forgotten source is tried again.
const FORGET_RETRY_MS: i64 = 5 * 60 * 1000;

/// Who writes or asks: a caller, whose role is checked and who pays for a
/// question, or the fragment's own app (its `Search` capability), which
/// acts as the fragment itself: no role, its owner paying for all of it.
#[derive(Clone, Copy)]
enum By<'a> {
    Caller(&'a Caller),
    App,
}

/// Who a caller is, as search pays and counts it.
struct Asker {
    /// The person whose ledger pays (an agent's owner), if any.
    payer: Option<String>,
    /// The agent asking, if one is.
    agent: Option<String>,
}

fn asker(caller: &Caller) -> Asker {
    match caller.signed.as_ref() {
        None => Asker { payer: None, agent: None },
        Some(s) if s.identity.kind == IdentityKind::Agent => Asker { payer: s.identity.owner.clone(), agent: Some(s.identity.id.clone()) },
        Some(s) => Asker { payer: Some(s.identity.id.clone()), agent: None },
    }
}

fn check_peers(names: Vec<String>, skip: Option<&str>, max: usize) -> CellResult<Vec<String>> {
    let mut out: Vec<String> = Vec::with_capacity(names.len());
    for name in names {
        if !fragment_proto::valid_fragment_name(&name) {
            return Err(CellError::invalid(format!("fragments must be named in full, <label>--<suffix>, not {name:?}")));
        }
        if skip == Some(name.as_str()) || out.contains(&name) {
            continue;
        }
        if out.len() >= max {
            return Err(CellError::invalid(format!("at most {max} peer fragments")));
        }
        out.push(name);
    }
    Ok(out)
}

impl By<'_> {
    /// Who pays, given the fragment's `owner`.
    fn asker(self, owner: &str) -> Asker {
        match self {
            By::Caller(c) => asker(c),
            By::App => Asker { payer: Some(owner.to_string()), agent: None },
        }
    }
}

#[derive(Deserialize)]
struct Forget {
    source: String,
}

/// The index's answer to `known`.
#[derive(Deserialize)]
struct KnownHashes {
    known: Vec<String>,
}

/// The index's answer to `delete`: `fenced`, the source's higher fence
/// that refused it.
#[derive(Deserialize)]
struct Deleted {
    deleted: bool,
    #[serde(default)]
    fenced: Option<u64>,
}

/// A question's vector: embedded here, or given by the platform's route
/// (none: by its words alone).
enum Question {
    Embed,
    Given(Option<String>),
}

/// One source held: while it is, nothing else sends it to the index.
struct Sending<'a> {
    cell: &'a FragmentCell,
    source: String,
    guard: Option<futures_util::lock::OwnedMutexGuard<()>>,
}

impl Drop for Sending<'_> {
    fn drop(&mut self) {
        drop(self.guard.take());
        // the last holder, with no one waiting, takes the entry out
        let mut sending = self.cell.search_sending.borrow_mut();
        if sending.get(&self.source).is_some_and(|lock| std::sync::Arc::strong_count(lock) == 1) {
            sending.remove(&self.source);
        }
    }
}

impl FragmentCell {
    /// This life's index: its object's name.
    fn search_scope(&self) -> CellResult<String> {
        Ok(rules::scope(&self.state.id().to_string(), self.search_life()?))
    }

    /// This life (its incarnation): a write checks it is still the one it
    /// began in after each wait, as the fragment may have been deleted
    /// (or wiped, or made again) meanwhile.
    fn search_life(&self) -> CellResult<i64> {
        let [created] = self.metas([MetaKey::CreatedAt])?;
        created.and_then(|c| c.parse::<i64>().ok()).ok_or_else(|| crate::fragment::missing(MetaKey::CreatedAt))
    }

    fn search_same_life(&self, life: i64) -> CellResult<()> {
        let [created] = self.metas([MetaKey::CreatedAt])?;
        if created.and_then(|c| c.parse::<i64>().ok()) != Some(life) {
            return Err(CellError::new(ErrorCode::NotFound, "this fragment was deleted while the source was written"));
        }
        Ok(())
    }

    /// Whether this life may have written its index.
    pub(crate) fn search_indexed(&self) -> CellResult<bool> {
        Ok(self.metas([MetaKey::Search])?[0].is_some())
    }

    /// `op` on the index `scope` (search_index.rs), with `body`: its answer.
    async fn search_index<T: DeserializeOwned>(&self, scope: &str, op: &str, body: &impl Serialize) -> CellResult<T> {
        self.test_countdown(MetaKey::TestFailSearchIndex, "the search index is out of reach")?;
        crate::routed::ask_object(&self.env, "SEARCH_INDEX", scope, &format!("index/{op}"), body).await
    }

    /// Waits for, then holds, `source`.
    async fn search_hold(&self, source: &str) -> Sending<'_> {
        let lock = self.search_sending.borrow_mut().entry(source.to_string()).or_default().clone();
        let guard = lock.lock_owned().await;
        Sending { cell: self, source: source.to_string(), guard: Some(guard) }
    }

    /// Holds `source` if nothing else does.
    fn search_try_hold(&self, source: &str) -> Option<Sending<'_>> {
        let lock = self.search_sending.borrow_mut().entry(source.to_string()).or_default().clone();
        let guard = lock.try_lock_owned()?;
        Some(Sending { cell: self, source: source.to_string(), guard: Some(guard) })
    }

    /// `source`'s forget, if one waits (due or not): sent now, held, before
    /// a write of it. The write is refused if it cannot be.
    async fn search_forget_first(&self, scope: &str, source: &str) -> CellResult<()> {
        if self.rows("SELECT 1 FROM search_forget WHERE source = ?", vec![source.into()])?.is_empty() {
            return Ok(());
        }
        if let Err(e) = self.search_index::<Deleted>(scope, "delete", &json!({ "source": source })).await {
            return Err(CellError::new(ErrorCode::UpstreamFailed, format!("its file's deletion is not yet out of the index ({}): try again", e.message)));
        }
        self.exec("DELETE FROM search_forget WHERE source = ?", vec![source.into()])?;
        Ok(())
    }

    /// The space this deployment's vectors are in, or none: it embeds
    /// nothing.
    fn search_space(&self) -> Option<wire::Space> {
        let models = &self.cfg.models;
        models.embeddings_refused().is_none().then(|| models.embeddings.search_space())
    }

    /// `todo`'s vectors, held as an index holds them (by their hashes),
    /// embedded on the deployment's slot, paid by `payer`.
    async fn search_embed(&self, todo: &[&rules::Chunk], payer: &str, agent: Option<&str>, fragment: &InFragment<'_>) -> CellResult<HashMap<String, String>> {
        let mut out = HashMap::new();
        // as many a call as the slot's model takes
        for batch in todo.chunks(self.cfg.models.embeddings.inputs_max) {
            let inputs: Vec<String> = batch.iter().map(|c| c.input.clone()).collect();
            match embedded(&self.env, &inputs, payer, agent, Some(fragment), &self.state, None).await? {
                Embedding::Vectors { vectors, .. } => {
                    for (c, v) in batch.iter().zip(vectors) {
                        let held = engine::hold(&v).ok_or_else(|| CellError::new(ErrorCode::UpstreamFailed, "the embeddings model answered a vector with no direction"))?;
                        out.insert(c.hash.clone(), index::held_b64(&held));
                    }
                }
                Embedding::Refused { status, text, retry_after_ms } => {
                    let code = if status == 429 { ErrorCode::RateLimited } else { ErrorCode::UpstreamFailed };
                    // the provider's words are the logs' alone
                    crate::error::vendor_said("embeddings", "embed", status, &text);
                    let refused = CellError::new(code, format!("the embeddings model refused ({status})"));
                    // its rate limit: the writer waits this long, then writes again
                    return Err(match retry_after_ms {
                        Some(ms) => refused.retry_after(ms),
                        None => refused,
                    });
                }
            }
        }
        Ok(out)
    }

    /// `POST /api/search/upsert` (an editor): a source, whole.
    pub(crate) async fn search_upsert(&self, caller: &Caller, up: wire::Upsert) -> CellResult<Response> {
        self.search_write(By::Caller(caller), up).await
    }

    async fn search_write(&self, by: By<'_>, up: wire::Upsert) -> CellResult<Response> {
        let facts = self.facts()?;
        if let By::Caller(caller) = by {
            self.admit(&facts, caller, false, Role::Editor)?;
        }
        rules::check(&up).map_err(CellError::invalid)?;
        let life = self.search_life()?;
        let scope = rules::scope(&self.state.id().to_string(), life);
        // the source, held to its end: a forget of it in flight lands
        // first, and one still to send is sent first
        let _held = self.search_hold(&up.source).await;
        self.search_same_life(life)?;
        // from here a write may reach the index: the life's end ends it
        self.set_meta(MetaKey::Search, "1")?;
        self.search_forget_first(&scope, &up.source).await?;
        let [owner] = self.metas([MetaKey::Owner])?;
        let owner = owner.ok_or_else(|| crate::fragment::missing(MetaKey::Owner))?;
        let who = by.asker(&owner);
        let acts_for_another = matches!(by, By::Caller(c) if c.signed.as_ref().is_some_and(|s| s.acting_for.as_deref().is_some_and(|f| f != owner)));
        let by_owner = who.payer.as_deref() == Some(owner.as_str()) && !acts_for_another;
        let fragment = InFragment { name: &facts.name, owner: &owner, by_owner };
        let space = self.search_space();
        let slot = &self.cfg.models.embeddings;
        let chunks = rules::chunked(&up, slot.max_input_tokens, slot.document_prefix.as_deref());
        let mut vectors: HashMap<String, String> = HashMap::new();
        // at most twice: once more, embedding all, when the index lost a
        // vector it said it held (a write in between took it); `cleared`,
        // whether either emptied an index of another space first
        let mut cleared_before = false;
        for attempt in 0..2 {
            if let Some(space) = &space {
                let hashes: Vec<&str> = chunks.iter().map(|c| c.hash.as_str()).collect::<HashSet<_>>().into_iter().collect();
                let held: KnownHashes = if attempt == 0 { self.search_index(&scope, "known", &json!({ "space": space, "hashes": hashes })).await? } else { KnownHashes { known: vec![] } };
                let held: HashSet<&str> = held.known.iter().map(String::as_str).collect();
                let mut seen = HashSet::new();
                let todo: Vec<&rules::Chunk> = chunks.iter().filter(|c| !held.contains(c.hash.as_str()) && !vectors.contains_key(&c.hash) && seen.insert(c.hash.as_str())).collect();
                vectors.extend(self.search_embed(&todo, &owner, who.agent.as_deref(), &fragment).await?);
            }
            // the life it began in, still: else nothing is sent
            self.search_same_life(life)?;
            let write = index_write(&up, &chunks, &vectors, space.clone());
            let wrote: Wrote = self.search_index(&scope, "upsert", &write).await?;
            // and after: an end that overtook it refused it
            self.search_same_life(life)?;
            match wrote {
                Wrote::Written { written, chunks, cleared } => {
                    let cleared = cleared || cleared_before;
                    if cleared {
                        // the deployment's embeddings moved: the index is
                        // written again from its sources, starting with this one
                        console_log!("{}", json!({ "event": "search.space-changed", "fragment": facts.name, "now": space }));
                    }
                    return json_response(&json!({ "source": up.source, "revision": up.revision, "written": written, "chunks": chunks, "cleared": cleared }));
                }
                Wrote::Conflict { current, cleared } => {
                    let body = json!({ "error": ErrorCode::Conflict, "message": "the source's revision is not the one this replaces", "current": current, "cleared": cleared || cleared_before });
                    return Ok(Response::from_json(&body)?.with_status(409));
                }
                Wrote::MissingVectors { cleared } => {
                    cleared_before |= cleared;
                    if attempt > 0 {
                        break;
                    }
                }
                Wrote::Full { chunks, max, cleared } => {
                    let message = format!("this fragment's index holds {chunks} chunks, at most {max}: split its sources across fragments");
                    let body = json!({ "error": ErrorCode::StorageFull, "message": message, "cleared": cleared || cleared_before });
                    return Ok(Response::from_json(&body)?.with_status(507));
                }
                Wrote::Fenced { fence } => {
                    let body = json!({ "error": ErrorCode::Conflict, "message": "a newer write or delete of this source was taken (its fence is higher)", "fence": fence, "cleared": cleared_before });
                    return Ok(Response::from_json(&body)?.with_status(409));
                }
                Wrote::Ended => return Err(CellError::new(ErrorCode::NotFound, "this fragment was deleted while the source was written")),
            }
        }
        let body = json!({ "error": ErrorCode::UpstreamFailed, "message": "the index lost vectors it held twice: try again", "cleared": cleared_before });
        Ok(Response::from_json(&body)?.with_status(502))
    }

    /// `POST /api/search/delete` (an editor): a source, gone.
    pub(crate) async fn search_delete(&self, caller: &Caller, d: wire::Delete) -> CellResult<Response> {
        self.require(caller, false, Role::Editor)?;
        self.search_remove(d).await
    }

    pub(crate) async fn search_remove(&self, d: wire::Delete) -> CellResult<Response> {
        if d.source.is_empty() || d.source.len() > wire::SOURCE_MAX_BYTES {
            return Err(CellError::invalid(format!("source is 1 to {} bytes", wire::SOURCE_MAX_BYTES)));
        }
        rules::check_fence(d.fence).map_err(CellError::invalid)?;
        if !self.search_indexed()? {
            if d.fence.is_none() {
                return json_response(&json!({ "source": d.source, "deleted": false }));
            }
            // a fenced delete leaves its tombstone in an index never written
            // too: from here the index may hold one, so the life's end ends it
            self.set_meta(MetaKey::Search, "1")?;
        }
        let life = self.search_life()?;
        let scope = rules::scope(&self.state.id().to_string(), life);
        let _held = self.search_hold(&d.source).await;
        self.search_same_life(life)?;
        let gone: Deleted = self.search_index(&scope, "delete", &json!({ "source": d.source, "fence": d.fence })).await?;
        self.search_same_life(life)?;
        if let Some(fence) = gone.fenced {
            let body = json!({ "error": ErrorCode::Conflict, "message": "a newer write or delete of this source was taken (its fence is higher)", "fence": fence });
            return Ok(Response::from_json(&body)?.with_status(409));
        }
        self.exec("DELETE FROM search_forget WHERE source = ?", vec![d.source.as_str().into()])?;
        json_response(&json!({ "source": d.source, "deleted": gone.deleted }))
    }

    /// `GET /api/search/sources?after=&limit=` (an editor): its sources,
    /// ascending, a page at a time.
    pub(crate) async fn search_sources(&self, caller: &Caller, after: Option<String>, limit: Option<String>) -> CellResult<Response> {
        self.require(caller, false, Role::Editor)?;
        let limit: usize = match limit {
            None => wire::SOURCES_PAGE_MAX,
            Some(l) => l.parse().ok().filter(|l| (1..=wire::SOURCES_PAGE_MAX).contains(l)).ok_or_else(|| CellError::invalid(format!("limit is 1 to {}", wire::SOURCES_PAGE_MAX)))?,
        };
        if !self.search_indexed()? {
            return json_response(&json!({ "sources": [], "next": null }));
        }
        let scope = self.search_scope()?;
        self.search_drain(&scope).await;
        let mut page: serde_json::Value = self.search_index(&scope, "sources", &index::Page { after: after.unwrap_or_default(), limit }).await?;
        let pending = self.search_pending()?;
        if let Some(sources) = page["sources"].as_array_mut() {
            sources.retain(|s| !s["source"].as_str().is_some_and(|x| pending.contains(x)));
        }
        json_response(&page)
    }

    /// `GET /api/search/status` (a reader): what the index holds.
    pub(crate) async fn search_status(&self, caller: &Caller) -> CellResult<Response> {
        self.require(caller, false, Role::Viewer)?;
        self.search_state().await
    }

    pub(crate) async fn search_state(&self) -> CellResult<Response> {
        let semantic = if self.search_space().is_some() { "on" } else { "off" };
        let mut status: serde_json::Value = if self.search_indexed()? {
            let mut s: serde_json::Value = self.search_index(&self.search_scope()?, "status", &json!({})).await?;
            // a live life's index is never ended: the levers' to see
            s.as_object_mut().map(|o| o.remove("ended"));
            s
        } else {
            json!({ "exists": false, "sources": 0, "chunks": 0, "bytes": 0, "chunks_split": index::CHUNKS_SPLIT, "chunks_max": index::CHUNKS_MAX })
        };
        status["semantic"] = json!(semantic);
        status["forgetting"] = json!(self.search_pending()?.len());
        json_response(&status)
    }

    /// `POST /api/search` (a reader): the sections that answer a question.
    pub(crate) async fn search_query(&self, caller: &Caller, q: wire::Query) -> CellResult<Response> {
        self.search_found(By::Caller(caller), false, q, Question::Embed).await
    }

    /// `POST __search` (a reader, from the fragment's own page, a share
    /// link's too): the sections that answer a question, as the API's
    /// (FIN-372: the files view's search). When `also` names peer fragments,
    /// fans out across this fragment and those peers as the signed-in caller
    /// (an anonymous share-link visitor searches only this fragment and sees
    /// peers as `denied`).
    pub(crate) async fn search_page(&self, caller: &Caller, link: bool, q: wire::Query, also: Vec<String>) -> CellResult<Response> {
        if also.is_empty() {
            return self.search_found(By::Caller(caller), link, q, Question::Embed).await;
        }
        let facts = self.facts()?;
        self.admit(&facts, caller, link, Role::Viewer)?;
        let peers = check_peers(also, Some(&facts.name), wire::IN_MAX - 1)?;
        if peers.is_empty() {
            return self.search_found(By::Caller(caller), link, q, Question::Embed).await;
        }
        rules::check_query(&q).map_err(CellError::invalid)?;
        let Some(who) = caller.signed.as_ref() else {
            // Anonymous / share-link visitor: search only this fragment, never
            // reach into or disclose peer fragments.
            let mut own = self.search_found(By::Caller(caller), link, q, Question::Embed).await?;
            let mut body: Value = serde_json::from_slice(&own.bytes().await?).unwrap_or_else(|_| json!({ "results": [], "semantic": "off", "indexed": false }));
            if let Some(hits) = body.get_mut("results").and_then(Value::as_array_mut) {
                for hit in hits {
                    hit["fragment"] = json!(facts.name);
                }
            }
            let own_state = if body["indexed"] == false { wire::Reached::NoIndex } else { wire::Reached::Searched };
            let mut fragments = Vec::with_capacity(1 + peers.len());
            fragments.push(wire::Asked { name: facts.name, state: own_state, message: None });
            for peer in peers {
                fragments.push(wire::Asked { name: peer, state: wire::Reached::Denied, message: None });
            }
            body["fragments"] = json!(fragments);
            body["urls"] = json!({});
            return json_response(&body);
        };
        let mut all = Vec::with_capacity(1 + peers.len());
        all.push(facts.name.clone());
        all.extend(peers);
        let asked = wire::Across { q: q.q, fragments: all, limit: q.limit, mode: q.mode, fields: q.fields, after: q.after, before: q.before };
        let limit = asked.limit.unwrap_or(wire::RESULTS_DEFAULT);
        let vector = crate::across::question_vector(&self.env, self.cfg, who, &asked, &self.state).await?;
        let space = vector.as_ref().map(|_| self.cfg.models.embeddings.search_space());
        let semantic = vector.is_some();
        let inner_query = fragment_core::across::query(&asked, Some(fragment_core::across::asked_limit(limit)));
        let inner = json!(wire::Forwarded { query: inner_query.clone(), vector: vector.clone() }).to_string();
        let own_fut = async {
            let mut resp = self.search_found(By::Caller(caller), link, inner_query, Question::Given(vector)).await?;
            Ok((resp.status_code(), resp.bytes().await?))
        };
        let peer_futs = join_all(asked.fragments[1..].iter().map(|name| crate::across::ask(&self.env, &caller.url, who, name, &inner)));
        let (own_ans, peer_ans) = join(own_fut, peer_futs).await;
        let mut answers = Vec::with_capacity(asked.fragments.len());
        answers.push(own_ans);
        answers.extend(peer_ans);
        let mut merged = crate::across::merge_answers(&asked, limit, space.as_ref(), semantic, answers);
        let mut urls = serde_json::Map::new();
        if let Some(frags) = merged["fragments"].as_array() {
            for f in frags {
                if f["state"] == "searched" {
                    if let Some(name) = f["name"].as_str().filter(|n| *n != facts.name) {
                        urls.insert(name.to_string(), json!(self.peer_url(&caller.url, name)));
                    }
                }
            }
        }
        merged["urls"] = Value::Object(urls);
        json_response(&merged)
    }

    /// `POST __pins` (a reader, from the fragment's own page): live `main`
    /// pins of peer fragments, checked as the signed-in caller via each peer's
    /// `/api/status` (no LLM call; anonymous share-link visitors see `denied`).
    pub(crate) async fn pins_page(&self, caller: &Caller, link: bool, fragments: Vec<String>) -> CellResult<Response> {
        let facts = self.facts()?;
        self.admit(&facts, caller, link, Role::Viewer)?;
        let peers = check_peers(fragments, None, wire::IN_MAX)?;
        let Some(who) = caller.signed.as_ref() else {
            let mut pins = serde_json::Map::new();
            for peer in peers {
                pins.insert(peer, json!({ "state": "denied" }));
            }
            return json_response(&json!({ "pins": pins }));
        };
        let own_name = facts.name.clone();
        let own_pin = facts.pin_main.clone();
        let results = join_all(peers.iter().map(|peer| {
            let peer = peer.clone();
            let own_name = own_name.clone();
            let own_pin = own_pin.clone();
            async move {
                if peer == own_name {
                    let url = self.peer_url(&caller.url, &peer);
                    return (peer, json!({ "state": "ok", "main": own_pin, "url": url }));
                }
                let routed = Routed { name: peer.clone(), url: caller.url.clone(), signed: Some(who.clone()), credential: None };
                let entry = match routed.ask(&self.env, Method::Get, "/api/status", None, None).await {
                    Ok(mut resp) => match resp.status_code() {
                        200 => match resp.bytes().await.ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
                            Some(v) => {
                                let main = v["pins"]["main"].as_str().map(str::to_string);
                                let title = v["title"].as_str().map(str::to_string);
                                let mut obj = json!({ "state": "ok", "main": main, "url": self.peer_url(&caller.url, &peer) });
                                if let Some(t) = title {
                                    obj["title"] = json!(t);
                                }
                                obj
                            }
                            None => json!({ "state": "failed" }),
                        },
                        // Collapse 401/403/404 to `denied` so __pins is not an
                        // existence oracle for arbitrary candidate fragment names.
                        401 | 403 | 404 => json!({ "state": "denied" }),
                        _ => json!({ "state": "failed" }),
                    },
                    Err(_) => json!({ "state": "failed" }),
                };
                (peer, entry)
            }
        }))
        .await;
        let mut pins = serde_json::Map::new();
        for (peer, entry) in results {
            pins.insert(peer, entry);
        }
        json_response(&json!({ "pins": pins }))
    }

    fn peer_url(&self, arrived: &url::Url, peer: &str) -> String {
        let origin = if arrived.host_str().and_then(|h| self.cfg.address_of_host(h)).is_some() {
            self.cfg.outside_origin(peer)
        } else {
            self.cfg.origin(arrived, peer)
        };
        format!("{origin}/")
    }

    /// `POST /search/asked` (a reader, by the platform's own route, which
    /// the router maps no outside path to): a question embedded already.
    pub(crate) async fn search_asked(&self, caller: &Caller, asked: wire::Forwarded) -> CellResult<Response> {
        self.search_found(By::Caller(caller), false, asked.query, Question::Given(asked.vector)).await
    }

    async fn search_found(&self, by: By<'_>, link: bool, q: wire::Query, question: Question) -> CellResult<Response> {
        let facts = self.facts()?;
        if let By::Caller(caller) = by {
            self.admit(&facts, caller, link, Role::Viewer)?;
        }
        rules::check_query(&q).map_err(CellError::invalid)?;
        let space = self.search_space();
        // `wire::Found`, its hits passed through as the index wrote them
        // (`wire::Hit`): read as JSON, not again as Rust (the cell's Wasm
        // is budgeted)
        let found = |results: Vec<serde_json::Value>, semantic: bool, indexed: bool| {
            let mut found = json!({ "results": results, "semantic": if semantic { "on" } else { "off" }, "indexed": indexed });
            if let Some(s) = &space {
                found["space"] = json!(s);
                found["scheme"] = json!(wire::SCHEME);
            }
            found
        };
        // a question across fragments pools every fragment's word
        // statistics (fragment_core::across::pool_words)
        let words = matches!(question, Question::Given(_));
        if let (Question::Given(Some(v)), Some(s)) = (&question, &space) {
            engine::vector_of(v, s.dimensions).map_err(CellError::invalid)?;
        }
        if !self.search_indexed()? {
            // nothing written, so nothing embedded and no index woken
            return json_response(&found(vec![], false, false));
        }
        let scope = self.search_scope()?;
        self.search_drain(&scope).await;
        // what it waited on, for its client (`Server-Timing`)
        let mut laps = crate::js::Laps::start();
        let vector = match question {
            _ if space.is_none() || q.mode == wire::Mode::Lexical => None,
            Question::Given(v) => v,
            Question::Embed => self.search_embed_question(by, &facts.name, &q.q, &mut laps).await?,
        };
        let mode = match (q.mode, vector.is_some()) {
            (wire::Mode::Semantic, true) => wire::Mode::Semantic,
            (wire::Mode::Hybrid, true) => wire::Mode::Hybrid,
            _ => wire::Mode::Lexical,
        };
        let limit = q.limit.unwrap_or(wire::RESULTS_DEFAULT);
        let ask = index::Ask { q: q.q, limit, mode, fields: q.fields, after: q.after, before: q.before, vector, space: space.clone(), words };
        let t0 = crate::js::now_ms();
        let answer: serde_json::Value = self.search_index(&scope, "search", &ask).await?;
        laps.took("index", crate::js::now_ms() - t0);
        let pending = self.search_pending()?;
        let hits = answer["results"].as_array().cloned().unwrap_or_default();
        let mut results: Vec<serde_json::Value> = hits.into_iter().filter(|h| !h["source"].as_str().is_some_and(|s| pending.contains(s))).collect();
        for (i, h) in results.iter_mut().enumerate() {
            h["rank"] = json!(i + 1);
        }
        let mut found = found(results, answer["semantic"] == true, true);
        if let Some(w) = answer.get("words") {
            found["words"] = w.clone();
        }
        let mut resp = json_response(&found)?;
        if let Some(timing) = laps.server_timing() {
            resp.headers_mut().set("server-timing", &timing)?;
        }
        Ok(resp)
    }

    /// The question's vector, embedded and paid by its asker (an agent's
    /// owner; the fragment's owner for its app's); none for an anonymous
    /// reader, or a refusal (it is searched by its words).
    async fn search_embed_question(&self, by: By<'_>, name: &str, q: &str, laps: &mut crate::js::Laps) -> CellResult<Option<String>> {
        let [owner] = self.metas([MetaKey::Owner])?;
        let owner = owner.ok_or_else(|| crate::fragment::missing(MetaKey::Owner))?;
        let who = by.asker(&owner);
        let Some(payer) = &who.payer else { return Ok(None) };
        let fragment = InFragment { name, owner: &owner, by_owner: payer == &owner };
        // after the slot's query prefix, as its chunks after its document prefix
        let question = self.cfg.models.embeddings.question(q);
        match embedded(&self.env, &[question], payer, who.agent.as_deref(), Some(&fragment), &self.state, Some(laps)).await? {
            Embedding::Vectors { vectors, .. } => Ok(vectors.into_iter().next().map(|v| rules::vector_b64(&v))),
            Embedding::Refused { status, text, .. } => {
                console_warn!("{}", json!({ "event": "search.query-unembedded", "status": status, "why": text }));
                Ok(None)
            }
        }
    }

    /// A write through the app facet's `Search` capability (calls.rs).
    /// The app is the fragment itself, so its own index is its to write and
    /// ask, with no role checked, and everything it embeds is paid by the
    /// fragment's owner (its code cannot vouch for whoever called it); its
    /// delete and status are the API's own (`search_remove`, `search_state`).
    pub(crate) async fn app_upsert(&self, up: wire::Upsert) -> CellResult<Response> {
        self.search_write(By::App, up).await
    }

    /// A question through the app facet's `Search` capability (calls.rs).
    pub(crate) async fn app_query(&self, q: wire::Query) -> CellResult<Response> {
        self.search_found(By::App, false, q, Question::Embed).await
    }

    /// The sources a move of main deleted (`removed`): forgotten by the
    /// index, if this life wrote one. Written in the move's turn, due at
    /// once: the alarm the move arms sends them (`search_forget_due`).
    pub(crate) fn search_forget(&self, removed: &[String]) -> CellResult<()> {
        if removed.is_empty() || !self.search_indexed()? {
            return Ok(());
        }
        let now = SqlStorageValue::Integer(crate::js::now_ms());
        for path in removed.iter().filter(|p| p.len() <= wire::SOURCE_MAX_BYTES) {
            self.exec("INSERT INTO search_forget (source, next_at) VALUES (?, ?) ON CONFLICT (source) DO UPDATE SET next_at = excluded.next_at", vec![path.as_str().into(), now.clone()])?;
        }
        Ok(())
    }

    /// When the alarm next forgets, if anything is to be forgotten.
    pub(crate) fn search_forget_due_at(&self) -> CellResult<Option<i64>> {
        Ok(self.rows("SELECT MIN(next_at) AS at FROM search_forget", vec![])?.first().and_then(|r| r["at"].as_i64()))
    }

    /// The alarm's pass: the sources due to be forgotten, sent.
    pub(crate) async fn search_forget_due(&self) {
        if self.search_forget_due_at().ok().flatten().is_none_or(|at| at > crate::js::now_ms()) {
            return;
        }
        match self.search_scope() {
            Ok(scope) => self.search_drain(&scope).await,
            Err(e) => {
                console_error!("{}", json!({ "event": "search.forget-unsent", "error": e.message }));
                self.search_forget_later();
            }
        }
    }

    /// The sources still to forget.
    fn search_pending(&self) -> CellResult<HashSet<String>> {
        Ok(self.typed::<Forget>("SELECT source FROM search_forget", vec![])?.into_iter().map(|f| f.source).collect())
    }

    /// Every due source tried again in `FORGET_RETRY_MS`.
    fn search_forget_later(&self) {
        let now = crate::js::now_ms();
        if let Err(e) = self.exec("UPDATE search_forget SET next_at = ? WHERE next_at <= ?", vec![SqlStorageValue::Integer(now + FORGET_RETRY_MS), SqlStorageValue::Integer(now)]) {
            console_error!("{}", json!({ "event": "search.forget-unwritten", "error": e.message }));
        }
    }

    /// Deletes from the index the sources due to be forgotten, a pass of
    /// at most `FORGETS_PER_PASS`; each gone there goes here. On a failure
    /// the rest wait `FORGET_RETRY_MS`.
    async fn search_drain(&self, scope: &str) {
        let now = SqlStorageValue::Integer(crate::js::now_ms());
        let due: Vec<Forget> = match self.typed("SELECT source FROM search_forget WHERE next_at <= ? ORDER BY next_at LIMIT ?", vec![now, SqlStorageValue::Integer(FORGETS_PER_PASS)]) {
            Ok(d) => d,
            Err(e) => return console_error!("{}", json!({ "event": "search.forget-unread", "error": e.message })),
        };
        for f in due {
            // held, so a write of it waits; held already, it is a write's,
            // which sends it first, or another pass's
            let Some(_held) = self.search_try_hold(&f.source) else { continue };
            match self.rows("SELECT 1 FROM search_forget WHERE source = ?", vec![f.source.as_str().into()]) {
                Ok(rows) if rows.is_empty() => continue,
                Ok(_) => {}
                Err(e) => return console_error!("{}", json!({ "event": "search.forget-unread", "error": e.message })),
            }
            match self.search_index::<Deleted>(scope, "delete", &json!({ "source": f.source })).await {
                Ok(_) => {
                    if let Err(e) = self.exec("DELETE FROM search_forget WHERE source = ?", vec![f.source.as_str().into()]) {
                        console_error!("{}", json!({ "event": "search.forget-unwritten", "error": e.message }));
                    }
                }
                Err(e) => {
                    console_warn!("{}", json!({ "event": "search.forget-failed", "code": e.code, "error": e.message }));
                    return self.search_forget_later();
                }
            }
        }
    }

    /// The lever `search-index` (ops.rs, test fleets): the index of this
    /// life, or of the life `incarnation` (an ended one's too), as it
    /// holds; `hold` true or false holds its next writes before they are
    /// written (each counted, `held`), or lets them go; `chunks_max` lowers
    /// the chunks it takes.
    pub(crate) async fn search_index_lever(&self, body: &serde_json::Value) -> CellResult<serde_json::Value> {
        let incarnation = match body["incarnation"].as_i64() {
            Some(i) => i,
            None => self.search_life()?,
        };
        let scope = rules::scope(&self.state.id().to_string(), incarnation);
        let mut ask = json!({});
        if let Some(hold) = body["hold"].as_bool() {
            ask["hold"] = json!(hold);
        }
        if !body["chunks_max"].is_null() {
            ask["chunks_max"] = body["chunks_max"].clone();
        }
        let index: serde_json::Value = self.search_index(&scope, "test", &ask).await?;
        Ok(json!({ "incarnation": incarnation, "index": index }))
    }

    /// An ended life's index ended (ended.rs; a life that may have written
    /// one): its storage released, and never written again, by a write
    /// landing late too.
    pub(crate) async fn search_drop(&self, incarnation: i64) -> CellResult<()> {
        let scope = rules::scope(&self.state.id().to_string(), incarnation);
        self.search_index::<serde_json::Value>(&scope, "end", &json!({})).await?;
        Ok(())
    }
}

/// `up` as its index takes it: each chunk with its held vector, when this
/// write embedded it (else the index holds its hash's), in `space`.
fn index_write(up: &wire::Upsert, chunks: &[rules::Chunk], vectors: &HashMap<String, String>, space: Option<wire::Space>) -> index::Write {
    let sections = up
        .sections
        .iter()
        .enumerate()
        .map(|(i, s)| index::WriteSection {
            id: s.id.clone(),
            heading: s.heading.clone(),
            context: s.context.clone(),
            at: s.at.clone(),
            location: s.location,
            chunks: chunks.iter().filter(|c| c.section == i).map(|c| index::WriteChunk { body: c.text.clone(), hash: c.hash.clone(), vector: vectors.get(&c.hash).cloned() }).collect(),
        })
        .collect();
    index::Write {
        source: up.source.clone(),
        revision: up.revision.clone(),
        replaces: up.replaces.clone(),
        title: up.title.clone().unwrap_or_default(),
        at: up.at.clone(),
        fields: up.fields.clone(),
        fence: up.fence,
        space,
        sections,
    }
}
