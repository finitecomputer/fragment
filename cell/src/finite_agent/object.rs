//! An agent's runtime object on the platform (finite_agent.rs): its turns,
//! each a record its agent fragment woke it for, run one at a time from
//! its alarm on the platform's own engine (crates/finite-agent), and its
//! memory. Its requests go through the cell's egress as its agent, its
//! model calls through the deployment's default route; it keeps nothing
//! but what it derived, and its agent's leaving deletes it all.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::Arc;

use finite_agent::memory::{clip_utf8, AccessScope, ExtractiveCompactor, HybridConfig, MemoryEngine};
use finite_agent::prompt::{answer_format, with_quote};
use finite_agent::provider::{ProviderDialect, ProviderErrorReexport, SseLineStream, StreamTransport, StreamingOpenAiProvider, ThinkingEffort};
use finite_agent::sql::{validate_readonly_sql, Row, Sql, Val};
use finite_agent::turn::{run_turn, DraftSink, TurnConfig, TurnInput};
use finite_agent::{anyhow, async_trait, CancellationToken};
use fragment_core::heard::{self, Me, Member, Message};
use fragment_core::npub;
use fragment_proto::ErrorCode;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use worker::wasm_bindgen::{JsCast, JsValue};
use worker::*;

use super::{Forget, Heard, Wake, CHAT};
use crate::config::Release;
use crate::error::{CellError, CellResult};
use crate::js;
use crate::routed::Call;

mod tools;

/// The turns one alarm runs, one after another, before the next alarm.
const TURNS_PER_ALARM: usize = 4;
/// How long a done turn is kept: a record delivered again within it is
/// still the one turn.
const DONE_KEPT_MS: i64 = 24 * 60 * 60 * 1000;
/// The most turns that wait at once; a wake past them is refused for now
/// (`rate_limited`: its outbox tries it again later).
const WAITING_MAX: i64 = 64;
/// Tries at a turn's step that failed for a passing reason (reading its
/// record, its claim), each wait doubling from `RETRY_FIRST_MS`, about
/// eight minutes in all, before it is given up, logged.
const TRIES_MAX: i64 = 8;
const RETRY_FIRST_MS: i64 = 2_000;
/// Tries at a claimed turn's end, which its chat shows as working until it
/// comes: the waits double to `RETRY_MOST_MS`, then stay, about a day in all.
const END_TRIES_MAX: i64 = 36;
const RETRY_MOST_MS: i64 = 60 * 60 * 1000;
/// How soon the alarm comes again when its turns could not be read or
/// written (its storage failed), whatever the platform's own retries do.
const ALARM_AGAIN_MS: i64 = 60_000;
/// The least time between two drafts of a reply (a chat takes at most 10
/// a second).
const DRAFT_EVERY_MS: i64 = 250;
/// A reply's most bytes (docs/chat-records.md, "An agent's reply").
const REPLY_MAX_BYTES: usize = 56 * 1024;
/// A turn's end's error, at most (docs/chat-records.md, `turn.end`).
const ERROR_MAX_CHARS: usize = 300;
/// The most of its agent's SOUL.md a turn is told.
const SOUL_MAX_BYTES: usize = 16 * 1024;
/// The memory summaries one alarm makes, extractive (no model calls).
const COMPACT_STEPS: usize = 8;
/// How soon the alarm comes again while memory has summaries to make.
const COMPACT_AGAIN_MS: i64 = 2_000;
/// A turn's end's error when the life that claimed it ended first.
const LOST: &str = "lost when the platform restarted";
/// What a turn's model is called: the deployment's default route, which a
/// call naming no model takes (models.rs `named`).
const DEFAULT_ROUTE: &str = "default";

/// Its SQLite, as the engine reads and writes it.
struct DoSql {
    sql: SqlStorage,
    raw: JsValue,
}

fn to_sql(v: &Val) -> SqlStorageValue {
    match v {
        Val::Null => SqlStorageValue::Null,
        Val::Int(i) => SqlStorageValue::Integer(*i),
        Val::Real(r) => SqlStorageValue::Float(*r),
        Val::Text(s) => SqlStorageValue::String(s.clone()),
    }
}

fn from_sql(v: SqlStorageValue) -> anyhow::Result<Val> {
    Ok(match v {
        SqlStorageValue::Null => Val::Null,
        SqlStorageValue::Boolean(b) => Val::Int(i64::from(b)),
        SqlStorageValue::Integer(i) => Val::Int(i),
        SqlStorageValue::Float(f) => Val::Real(f),
        SqlStorageValue::String(s) => Val::Text(s),
        SqlStorageValue::Blob(_) => anyhow::bail!("no column of the engine's is a blob"),
    })
}

impl Sql for DoSql {
    fn query(&self, sql: &str, params: &[Val]) -> anyhow::Result<Vec<Row>> {
        let cursor = self.sql.exec(sql, params.iter().map(to_sql).collect::<Vec<_>>()).map_err(|e| anyhow::anyhow!("{sql}: {e}"))?;
        cursor.raw().map(|row| row.map_err(|e| anyhow::anyhow!("{e}"))?.into_iter().map(from_sql).collect()).collect()
    }

    fn query_readonly_json(&self, sql: &str, params: &[Val], max_rows: usize) -> anyhow::Result<Vec<Value>> {
        let clean = validate_readonly_sql(sql)?;
        let rows: Vec<Value> = self.sql.exec(&clean, params.iter().map(to_sql).collect::<Vec<_>>()).and_then(|c| c.to_array()).map_err(|e| anyhow::anyhow!("{clean}: {e}"))?;
        Ok(rows.into_iter().take(max_rows).collect())
    }

    fn atomically(&self, body: &mut dyn FnMut() -> anyhow::Result<()>) -> anyhow::Result<()> {
        let f: Box<dyn FnOnce() -> CellResult<()> + '_> = Box::new(move || body().map_err(|e| CellError::host(e.to_string())));
        // SAFETY: `transaction_sync` runs its callback synchronously, before
        // it returns, and drops it then (registry/object/seat_log.rs `transacted`):
        // `body`, which it borrows, outlives this call.
        let f: Box<dyn FnOnce() -> CellResult<()> + 'static> = unsafe { std::mem::transmute(f) };
        js::transaction_sync(&self.raw, f).map_err(|e| anyhow::anyhow!(e.message))
    }
}

/// Its requests, as its agent (`x-fragment-agent`), through the cell's
/// egress (entry.mjs's `FiniteAgent`, `ctx.platform.egress`): `api`, the
/// platform's API, signed by the agent fragment; `model`, the model route;
/// `vendor`, an operator key's host.
#[derive(Clone)]
struct Egress {
    raw: JsValue,
    agent: String,
}

impl Egress {
    async fn send(&self, route: &str, method: Method, url: &str, body: Option<&Value>, accept: Option<&str>) -> CellResult<Response> {
        let headers = Headers::new();
        headers.set("x-fragment-agent", &self.agent)?;
        if let Some(a) = accept {
            headers.set("accept", a)?;
        }
        let mut init = RequestInit::new();
        if let Some(b) = body {
            headers.set("content-type", "application/json")?;
            init.with_body(Some(JsValue::from_str(&b.to_string())));
        }
        init.with_method(method).with_headers(headers);
        js::platform_egress(&self.raw, Request::new_with_init(url, &init)?, route).await
    }

    /// `method path` of the platform's API, its answer's JSON (null for an
    /// empty one); one that is not 2xx is an error saying so.
    async fn api(&self, method: Method, path: &str, body: Option<&Value>) -> CellResult<Value> {
        let text = self.text(method, path, body).await?;
        match text.is_empty() {
            true => Ok(Value::Null),
            false => crate::json_text(&text).map_err(|e| CellError::host(format!("{path}: {e}"))),
        }
    }

    /// `method path`'s answer as text; one that is not 2xx is an error
    /// (`answered`).
    async fn text(&self, method: Method, path: &str, body: Option<&Value>) -> CellResult<String> {
        let mut resp = self.send("api", method.clone(), &format!("http://api.fragment.internal{path}"), body, None).await?;
        let status = resp.status_code();
        let text = resp.text().await?;
        answered(&method, path, status, text)
    }

    /// `GET path`'s answer as `text`'s, read no further than its first
    /// `max` bytes (a file's, which no route bounds): cut there at a
    /// character's edge, bytes not UTF-8 replaced.
    async fn text_within(&self, path: &str, max: usize) -> CellResult<String> {
        let mut resp = self.send("api", Method::Get, &format!("http://api.fragment.internal{path}"), None, None).await?;
        let status = resp.status_code();
        let text = within(&mut resp, max).await?;
        answered(&Method::Get, path, status, text)
    }

    /// `method url` of an outside vendor, through the `vendor` route (the
    /// operator's key for its host, placed by the platform:
    /// computer/egress.rs `egress_vendor`), its answer read as
    /// `text_within`'s; one that is not 2xx is an error saying so.
    async fn vendor(&self, method: Method, url: &str, body: Option<&Value>, max: usize) -> CellResult<String> {
        let mut resp = self.send("vendor", method.clone(), url, body, None).await?;
        let status = resp.status_code();
        let text = within(&mut resp, max).await?;
        answered(&method, url, status, text)
    }

    /// What its owner's skills declare, as its host reads it for it
    /// (`tools`: finite_agent.rs `declared_tools`), whoever asked.
    async fn declared(&self) -> CellResult<fragment_core::tools::declared::Index> {
        use fragment_core::tools::declared::INDEX_MAX_BYTES;
        let mut resp = self.send("tools", Method::Get, "http://tools.fragment.internal/", None, None).await?;
        let status = resp.status_code();
        let text = answered(&Method::Get, "tools", status, within(&mut resp, INDEX_MAX_BYTES).await?)?;
        crate::json_text(&text).map_err(|e| CellError::host(format!("its owner's skills' tools: {e}")))
    }

    async fn api_as<T: DeserializeOwned>(&self, path: &str) -> CellResult<T> {
        let text = self.text(Method::Get, path, None).await?;
        crate::json_text(&text).map_err(|e| CellError::host(format!("{path}: {e}")))
    }
}

/// `resp`'s body, read no further than its first `max` bytes: cut there
/// at a character's edge, bytes not UTF-8 replaced.
async fn within(resp: &mut Response, max: usize) -> CellResult<String> {
    use futures_util::StreamExt;
    let mut bytes = Vec::new();
    match resp.body() {
        ResponseBody::Stream(_) => {
            let mut chunks = resp.stream()?;
            while bytes.len() <= max {
                let Some(chunk) = chunks.next().await else { break };
                bytes.extend(chunk?);
            }
        }
        _ => bytes = resp.bytes().await?,
    }
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(max)]).into_owned();
    Ok(clip_utf8(&text, max).to_string())
}

/// An API answer's text, or, one not 2xx, an error: `invalid_request`,
/// `forbidden` and `not_found` for a 400, 403 and 404 (for good: `again`),
/// `conflict` for a 409 (an id posted before with another body), else
/// `upstream_failed`, each in its words.
fn answered(method: &Method, path: &str, status: u16, text: String) -> CellResult<String> {
    let code = match status {
        200..=299 => return Ok(text),
        400 => ErrorCode::InvalidRequest,
        403 => ErrorCode::Forbidden,
        404 => ErrorCode::NotFound,
        409 => ErrorCode::Conflict,
        _ => ErrorCode::UpstreamFailed,
    };
    Err(CellError::new(code, format!("{method:?} {path}: {status} {}", clip_utf8(&text, 200))))
}

/// The model route, streaming (`model`), on the deployment's default route,
/// spent in the chat the turn is in (`fragment`: that chat's cap).
struct ModelRoute {
    egress: Egress,
    fragment: String,
}

#[async_trait(?Send)]
impl StreamTransport for ModelRoute {
    async fn open_stream(&self, mut request: Value) -> std::result::Result<SseLineStream, ProviderErrorReexport> {
        if let Some(o) = request.as_object_mut() {
            o.remove("model");
        }
        let url = format!("http://model.fragment.internal/v1/chat/completions?fragment={}", self.fragment);
        let resp = self.egress.send("model", Method::Post, &url, Some(&request), Some("text/event-stream")).await.map_err(|e| ProviderErrorReexport::RequestFailed(e.message))?;
        sse_lines(resp).await
    }
}

/// A streamed answer's lines (`data: …`), as the engine reads them; one
/// that is not 200 is the route's refusal, in its words.
async fn sse_lines(mut resp: Response) -> std::result::Result<SseLineStream, ProviderErrorReexport> {
    use futures_util::StreamExt;
    let status = resp.status_code();
    if status != 200 {
        let why = resp.text().await.unwrap_or_default();
        return Err(ProviderErrorReexport::RequestFailed(format!("the model route answered {status}: {}", clip_utf8(&why, 200))));
    }
    let bytes = resp.stream().map_err(|e| ProviderErrorReexport::RequestFailed(e.to_string()))?;
    let lines = futures_util::stream::unfold((bytes, Vec::<u8>::new(), VecDeque::<String>::new(), false), |(mut bytes, mut buf, mut queued, mut eof)| async move {
        // bounded by the stream: each pass reads a chunk or ends
        loop {
            if let Some(line) = queued.pop_front() {
                return Some((Ok(line), (bytes, buf, queued, eof)));
            }
            if eof {
                return None;
            }
            match bytes.next().await {
                Some(Ok(chunk)) => {
                    buf.extend_from_slice(&chunk);
                    while let Some(at) = buf.iter().position(|&b| b == b'\n') {
                        let line: Vec<u8> = buf.drain(..=at).collect();
                        queued.push_back(String::from_utf8_lossy(&line).trim_end_matches(['\r', '\n']).to_string());
                    }
                }
                Some(Err(e)) => {
                    eof = true;
                    return Some((Err(anyhow::anyhow!("the model's stream failed: {e}")), (bytes, buf, queued, eof)));
                }
                None => {
                    eof = true;
                    if !buf.is_empty() {
                        queued.push_back(String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']).to_string());
                        buf.clear();
                    }
                }
            }
        }
    });
    Ok(Box::pin(lines))
}

/// A reply's text so far, as the chat's draft (`PUT …/channels/chat/draft`),
/// at most every `DRAFT_EVERY_MS`.
struct Drafts {
    egress: Egress,
    path: String,
    turn: String,
    last: Cell<i64>,
}

#[async_trait(?Send)]
impl DraftSink for Drafts {
    async fn on_draft(&self, text: &str) {
        let now = js::now_ms();
        if now - self.last.get() < DRAFT_EVERY_MS {
            return;
        }
        self.last.set(now);
        // a draft is never stored: one lost is the next one's
        let _ = self.egress.api(Method::Put, &self.path, Some(&json!({ "turn": self.turn, "text": clip_utf8(text, REPLY_MAX_BYTES) }))).await;
    }
}

/// A turn as its wake left it, its tries and, claimed, its end once known.
#[derive(Deserialize, Clone)]
struct Turn {
    fragment: String,
    channel: String,
    seq: i64,
    at: i64,
    agent: String,
    identity: String,
    owner: String,
    name: String,
    tries: i64,
    end_body: Option<String>,
}

/// A turn row's columns, as `Turn` reads them.
const COLUMNS: &str = "fragment, channel, seq, at, agent, identity, owner, name, tries, end_body";

/// The record a turn is about, as the chat's page answers it.
#[derive(Deserialize)]
struct Record {
    seq: i64,
    at: i64,
    principal: String,
    #[serde(default)]
    author: Option<String>,
    body: Value,
}

#[derive(Deserialize)]
struct Page {
    records: Vec<Record>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MemberRow {
    principal: String,
    #[serde(default)]
    kind: Option<String>,
    added_at: i64,
}

#[derive(Deserialize)]
struct Members {
    members: Vec<MemberRow>,
}

#[derive(Deserialize)]
struct Status {
    #[serde(default)]
    title: Option<String>,
    owner: String,
    visibility: String,
}

/// How a turn ended (`turn.end`'s `outcome`, and `error`'s words).
enum Outcome {
    Idle,
    Stopped,
    Failed(String),
}

// exported by FiniteAgent's own module alone (lib.rs, "One Worker, several
// Wasm modules")
#[cfg_attr(feature = "finite_agent", durable_object)]
pub struct FiniteAgentCell {
    state: State,
    raw: JsValue,
    /// What it reads of its deployment (config.rs, `Release`).
    release: &'static Release,
    /// Its schema as it started (schema.rs): ready, or refused.
    schema: crate::schema::Schema,
    /// This life's id (`turn.start`'s `life`): a turn another life left
    /// running was lost.
    life: String,
    /// The running turn, and its cut: its agent's leaving cuts it, it
    /// writes nothing more, and its end is posted as a claimed one's is.
    running: RefCell<Option<(CancellationToken, Turn)>>,
}

#[cfg(feature = "finite_agent")]
impl DurableObject for FiniteAgentCell {
    fn new(state: State, env: Env) -> Self {
        let raw: JsValue = state._inner().into();
        let state = State::from(raw.clone().unchecked_into::<worker_sys::DurableObjectState>());
        let schema = crate::schema::Schema::start(&raw, state.storage().sql(), &fragment_core::migrate::FINITE_AGENT, &state.id().to_string());
        let release = Release::from_env(&env);
        FiniteAgentCell { state, raw, release, schema, life: js::random_hex::<16>(), running: RefCell::new(None) }
    }

    async fn fetch(&self, req: Request) -> Result<Response> {
        if let Some(refused) = crate::routed::refused(&req, &self.release.deploy_id)? {
            return Ok(refused);
        }
        if let Some(probed) = crate::routed::probed(&req, &self.schema)? {
            return Ok(probed);
        }
        match self.route(req).await {
            Ok(answer) => Ok(answer),
            Err(e) => e.response(),
        }
    }

    async fn alarm(&self) -> Result<Response> {
        if self.schema.refused_alarm(&self.state, None).await? {
            return Response::ok("");
        }
        // failed, the alarm comes again, however few times the platform
        // retries one that throws
        if let Err(e) = self.run_due().await {
            console_error!("{}", json!({ "event": "finite.turns_failed", "error": e.message }));
            let at = js::now_ms() + ALARM_AGAIN_MS;
            self.state.storage().set_alarm(ScheduledTime::new(js_sys::Date::new(&JsValue::from_f64(at as f64)))).await?;
            return Response::ok("");
        }
        if let Err(e) = self.compact().await {
            console_error!("{}", json!({ "event": "finite.compact_failed", "error": e.message }));
        }
        Response::ok("")
    }
}

impl FiniteAgentCell {
    fn sql(&self) -> SqlStorage {
        self.state.storage().sql()
    }

    fn memory(&self) -> Arc<MemoryEngine> {
        // wasm32 has one thread; the engine shares its API with host builds
        #[allow(clippy::arc_with_non_send_sync)]
        let sql: Arc<dyn Sql> = Arc::new(DoSql { sql: self.sql(), raw: self.raw.clone() });
        #[allow(clippy::arc_with_non_send_sync)]
        Arc::new(MemoryEngine::new(sql, HybridConfig::default()))
    }

    fn rows<T: DeserializeOwned>(&self, q: &str, binds: Vec<SqlStorageValue>) -> CellResult<Vec<T>> {
        Ok(self.sql().exec(q, binds)?.to_array()?)
    }

    async fn route(&self, mut req: Request) -> CellResult<Response> {
        self.schema.ready()?;
        let path = req.path();
        let body = req.bytes().await?;
        fn read<T: DeserializeOwned>(path: &str, body: &[u8]) -> CellResult<T> {
            serde_json::from_slice(body).map_err(|e| CellError::invalid(format!("{path}: {e}")))
        }
        if path == Wake::PATH {
            Ok(Response::from_json(&self.wake(read(&path, &body)?).await?)?)
        } else if path == Forget::PATH {
            let _: Forget = read(&path, &body)?;
            Ok(Response::from_json(&self.forget().await?)?)
        } else {
            Err(CellError::new(ErrorCode::NotFound, format!("no route {path}")))
        }
    }

    /// A record for its agent: a turn, waiting, unless it is one already;
    /// answered at once with the bytes it keeps, and run from its alarm.
    async fn wake(&self, w: Wake) -> CellResult<Heard> {
        let now = js::now_ms();
        self.sql().exec("DELETE FROM turns WHERE state = 'done' AND ended_at < ?", vec![SqlStorageValue::Integer(now - DONE_KEPT_MS)])?;
        #[derive(Deserialize)]
        struct Count {
            n: i64,
        }
        let cause = || vec![w.fragment.as_str().into(), w.channel.as_str().into(), SqlStorageValue::Integer(w.seq), SqlStorageValue::Integer(w.at)];
        let known: Vec<Count> = self.rows("SELECT COUNT(*) AS n FROM turns WHERE fragment = ? AND channel = ? AND seq = ? AND at = ?", cause())?;
        let waiting: Vec<Count> = self.rows("SELECT COUNT(*) AS n FROM turns WHERE state = 'waiting'", vec![])?;
        if known[0].n == 0 && waiting[0].n >= WAITING_MAX {
            return Err(CellError::new(ErrorCode::RateLimited, format!("{WAITING_MAX} records already wait for this agent: try again later")));
        }
        let mut binds = cause();
        binds.extend([w.agent.as_str().into(), w.identity.as_str().into(), w.owner.as_str().into(), w.name.as_str().into(), SqlStorageValue::Integer(now), SqlStorageValue::Integer(now)]);
        self.sql().exec("INSERT OR IGNORE INTO turns (fragment, channel, seq, at, agent, identity, owner, name, state, woken_at, next_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'waiting', ?, ?)", binds)?;
        self.state.storage().set_alarm(ScheduledTime::new(js_sys::Date::new(&JsValue::from_f64(now as f64)))).await?;
        Ok(Heard { bytes: self.sql().database_size() as u64 })
    }

    /// Its agent left the platform, or ended: its running turn is cut, each
    /// claimed turn ends, the running one too (its claim may be on its way:
    /// an end with no claim is no turn), and all it kept goes
    /// (search_index/object.rs `end`, less the mark: a wake after is its
    /// agent's next time on the platform). An end that could not be posted
    /// for a passing reason keeps it all, to be asked again (its agent
    /// fragment signs for it until this answers; ended, it signs no more,
    /// and nothing is owed).
    async fn forget(&self) -> CellResult<bool> {
        let flying = self.running.borrow_mut().take();
        let mut open: Vec<Turn> = self.rows(&format!("SELECT {COLUMNS} FROM turns WHERE state = 'running'"), vec![])?;
        if let Some((cut, t)) = flying {
            cut.cancel();
            if !open.iter().any(|o| key_of(o) == key_of(&t)) {
                open.push(t);
            }
        }
        for t in &open {
            let id = turn_id(t);
            let body = match &t.end_body {
                Some(b) => crate::json_text(b).unwrap_or_else(|_| end_json(&id, Outcome::Stopped)),
                None => end_json(&id, Outcome::Stopped),
            };
            let egress = Egress { raw: self.raw.clone(), agent: t.agent.clone() };
            match self.post_end(&egress, &t.fragment, &id, &body).await {
                Ok(()) => {}
                Err(e) if e.code == ErrorCode::Conflict || for_good(e.code) => {}
                Err(e) => {
                    console_error!("{}", json!({ "event": "finite.unended", "agent": t.agent, "turn": id, "error": e.message }));
                    // the rest stays as it is, run by its alarm
                    self.state.storage().set_alarm(ScheduledTime::new(js_sys::Date::new(&JsValue::from_f64(js::now_ms() as f64)))).await?;
                    return Err(e);
                }
            }
        }
        self.state.storage().delete_all().await?;
        self.state.storage().delete_alarm().await?;
        self.schema.made_again(&self.raw, self.sql(), &fragment_core::migrate::FINITE_AGENT, &self.state.id().to_string())?;
        Ok(true)
    }

    /// Claimed turns whose end is still to post (this life's that failed to
    /// post it, or another life's, lost) end; then the waiting ones run,
    /// oldest first, at most `TURNS_PER_ALARM`, the alarm set again for the
    /// soonest still to do.
    async fn run_due(&self) -> CellResult<()> {
        let now = js::now_ms();
        let due = vec![SqlStorageValue::Integer(now)];
        let open: Vec<Turn> = self.rows(&format!("SELECT {COLUMNS} FROM turns WHERE state = 'running' AND next_at <= ?"), due.clone())?;
        for t in &open {
            self.close(t).await?;
        }
        for _ in 0..TURNS_PER_ALARM {
            let next: Vec<Turn> = self.rows(&format!("SELECT {COLUMNS} FROM turns WHERE state = 'waiting' AND next_at <= ? ORDER BY woken_at, seq LIMIT 1"), due.clone())?;
            let Some(t) = next.into_iter().next() else { break };
            let cut = CancellationToken::new();
            self.running.replace(Some((cut.clone(), t.clone())));
            let ran = self.run(&t, &cut).await;
            self.running.replace(None);
            // forgotten while it ran: nothing of it is left to write (or,
            // that failing, its alarm is set again)
            if cut.is_cancelled() {
                return Ok(());
            }
            ran?;
        }
        #[derive(Deserialize)]
        struct Soonest {
            at: Option<i64>,
        }
        let soonest: Vec<Soonest> = self.rows("SELECT MIN(next_at) AS at FROM turns WHERE state IN ('waiting', 'running')", vec![])?;
        if let Some(at) = soonest.into_iter().next().and_then(|s| s.at) {
            let at = at.max(js::now_ms());
            self.state.storage().set_alarm(ScheduledTime::new(js_sys::Date::new(&JsValue::from_f64(at as f64)))).await?;
        }
        Ok(())
    }

    fn done(&self, t: &Turn) -> CellResult<()> {
        let mut binds = vec![SqlStorageValue::Integer(js::now_ms())];
        binds.extend(key(t));
        self.sql().exec("UPDATE turns SET state = 'done', ended_at = ?, end_body = NULL WHERE fragment = ? AND channel = ? AND seq = ? AND at = ?", binds)?;
        Ok(())
    }

    /// A step of `t` failed: tried again after a wait that doubles, as it
    /// stands, or given up after `most` tries, or at once when it is
    /// refused for good.
    fn again(&self, t: &Turn, step: &str, e: &CellError, most: i64) -> CellResult<()> {
        console_error!("{}", json!({ "event": format!("finite.{step}"), "agent": t.agent, "fragment": t.fragment, "seq": t.seq, "tries": t.tries + 1, "error": e.message }));
        if for_good(e.code) || t.tries + 1 >= most {
            return self.done(t);
        }
        let wait = (RETRY_FIRST_MS << t.tries.min(32)).min(RETRY_MOST_MS);
        let mut binds = vec![SqlStorageValue::Integer(js::now_ms() + wait)];
        binds.extend(key(t));
        self.sql().exec("UPDATE turns SET tries = tries + 1, next_at = ? WHERE fragment = ? AND channel = ? AND seq = ? AND at = ?", binds)?;
        Ok(())
    }

    /// A claimed turn's end, as it is known (else lost), posted; once on
    /// `work` (or there before), the turn is done.
    async fn close(&self, t: &Turn) -> CellResult<()> {
        let id = turn_id(t);
        let body = match &t.end_body {
            Some(b) => crate::json_text(b).map_err(|e| CellError::host(format!("a turn's end: {e}")))?,
            None => end_json(&id, Outcome::Failed(LOST.into())),
        };
        let egress = Egress { raw: self.raw.clone(), agent: t.agent.clone() };
        match self.post_end(&egress, &t.fragment, &id, &body).await {
            // a 409: it ended before, in other words
            Ok(()) => self.done(t),
            Err(e) if e.code == ErrorCode::Conflict => self.done(t),
            Err(e) => self.again(t, "unended", &e, END_TRIES_MAX),
        }
    }

    /// One turn: its record read, and, when it is for its agent, its claim
    /// (`turn.start`), its answer and its end, on the chat's `work`. A step
    /// that fails for a passing reason is tried again (`again`).
    async fn run(&self, t: &Turn, cut: &CancellationToken) -> CellResult<()> {
        let egress = Egress { raw: self.raw.clone(), agent: t.agent.clone() };
        let (message, members) = match self.heard(&egress, t).await {
            Ok(Some(h)) => h,
            Ok(None) => return self.done(t),
            Err(e) => return self.again(t, "unread", &e, TRIES_MAX),
        };
        let id = turn_id(t);
        let mut start = json!({
            "kind": "turn.start", "turn": id, "asker": message.asker, "agent": npub::display(&t.identity),
            "cause": { "fragment": t.fragment, "channel": t.channel, "seq": t.seq }, "life": self.life,
        });
        if message.code {
            start["code"] = json!(true);
        }
        let work = format!("/api/f/{}/channels/work", t.fragment);
        let claimed = egress.api(Method::Post, &work, Some(&json!({ "id": format!("wk:{id}:start"), "body": start }))).await;
        let outcome = match claimed {
            Ok(_) => {
                // claimed: from now its end is owed, by this life or, should
                // it end first, the next (`close`)
                let mut binds = vec![SqlStorageValue::Integer(js::now_ms())];
                binds.extend(key(t));
                self.sql().exec("UPDATE turns SET state = 'running', tries = 0, next_at = ? WHERE fragment = ? AND channel = ? AND seq = ? AND at = ?", binds)?;
                match self.answer(&egress, t, &id, &message, &members, cut).await {
                    Ok(o) => o,
                    Err(e) => Outcome::Failed(e.message),
                }
            }
            // claimed by a life before this one, which ended before its end
            Err(e) if e.code == ErrorCode::Conflict => Outcome::Failed(LOST.into()),
            // the same claim again is the same record (this life's own words)
            Err(e) => return self.again(t, "unclaimed", &e, TRIES_MAX),
        };
        if cut.is_cancelled() {
            return Ok(());
        }
        let body = end_json(&id, outcome);
        let mut binds = vec![body.to_string().into()];
        binds.extend(key(t));
        self.sql().exec("UPDATE turns SET state = 'running', end_body = ?, tries = 0 WHERE fragment = ? AND channel = ? AND seq = ? AND at = ?", binds)?;
        let ended = Turn { end_body: Some(body.to_string()), tries: 0, ..t.clone() };
        self.close(&ended).await
    }

    /// The record a turn names, as the message its agent answers, with the
    /// chat's members; none when it is not for its agent.
    async fn heard(&self, egress: &Egress, t: &Turn) -> CellResult<Option<(Message, Vec<MemberRow>)>> {
        let page: Page = egress.api_as(&format!("/api/f/{}/channels/{}?after={}&limit=1", t.fragment, t.channel, t.seq - 1)).await?;
        // the record it was woken for, never one of a chat made again under
        // its name since (a wake from before `at` was sent names none)
        let Some(record) = page.records.into_iter().find(|r| r.seq == t.seq && (t.at == 0 || r.at == t.at)) else { return Ok(None) };
        let listed: Members = egress.api_as(&format!("/api/f/{}/members", t.fragment)).await?;
        let principals: Vec<String> = listed.members.iter().map(|m| npub::display(&m.principal)).collect();
        let members: Vec<Member<'_>> = listed.members.iter().zip(&principals).map(|(m, p)| Member { principal: p, agent: m.kind.as_deref() == Some("agent"), added_at: m.added_at }).collect();
        let identity = npub::display(&t.identity);
        let me = Me { identity: &identity, name: &t.name, label: t.agent.split("--").next().unwrap_or(&t.agent) };
        let principal = npub::display(&record.principal);
        let said = heard::Said { principal: &principal, author: record.author.as_deref(), at: record.at, body: &record.body };
        let message = heard::heard(&me, &members, &said);
        drop(members);
        Ok(message.map(|m| (m, listed.members)))
    }

    /// A quote is optional context, read with the agent's own access. Never
    /// substitute a nearby record, a room's words, or part of a visual.
    async fn quoted(&self, egress: &Egress, t: &Turn, message: &Message) -> Option<String> {
        let seq = message.reply_to.filter(|&seq| seq < t.seq)?;
        let page: Page = egress.api_as(&format!("/api/f/{}/channels/{CHAT}?after={}&limit=1", t.fragment, seq - 1)).await.ok()?;
        let record = page.records.into_iter().find(|r| r.seq == seq)?;
        let body = &record.body;
        if body.get("room").is_some() || body.get("heard").is_some() || body.get("kind").is_some_and(|kind| kind != "message") {
            return None;
        }
        let text = body.as_str().or_else(|| body.get("text")?.as_str())?;
        if text.trim().is_empty() || text.len() > REPLY_MAX_BYTES {
            return None;
        }
        Some(with_quote(&message.text, text, npub::display(&record.principal) == npub::display(&t.identity) && !matches!(record.author.as_deref(), Some("code" | "door"))))
    }

    /// Its agent's answer to `message`: drafted as it streams, then posted
    /// whole, both in its memory.
    async fn answer(&self, egress: &Egress, t: &Turn, id: &str, message: &Message, members: &[MemberRow], cut: &CancellationToken) -> CellResult<Outcome> {
        let status: Status = egress.api_as(&format!("/api/f/{}/status", t.fragment)).await?;
        // all its memory only where its owner alone reads with it
        let (owner, me) = (npub::display(&t.owner), npub::display(&t.identity));
        let listed: Vec<String> = members.iter().map(|m| npub::display(&m.principal)).collect();
        let listed: Vec<&str> = listed.iter().map(String::as_str).collect();
        let private = heard::owner_alone(&me, &owner, &npub::display(&status.owner), &status.visibility, &listed);
        let (scope, kept_as) = match private {
            true => (AccessScope::OwnerAll, "private".to_string()),
            false => (AccessScope::SingleChat(t.fragment.clone()), format!("shared:{}", t.fragment)),
        };
        let title = status.title.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| t.fragment.clone());
        // its job, in its own fragment's files: none yet is no words
        let soul = match egress.text(Method::Get, &format!("/api/f/{}/file?path=SOUL.md", t.agent), None).await {
            Ok(s) => s,
            Err(e) if e.code == ErrorCode::NotFound => String::new(),
            Err(e) => return Err(e),
        };
        let system = format!(
            "You are {}, an agent on Fragment, answering in a chat. Your tools read the fragments you may, as the person you answer: find one with fragment-list, see what it offers with fragment-describe, then search, read or query it. Any others come from your owner's skills, the web's among them: each says where what you send it goes, so send nothing private there. None changes anything. {}\n\n{}",
            if t.name.is_empty() { &t.agent } else { &t.name },
            answer_format(message.visuals),
            clip_utf8(&soul, SOUL_MAX_BYTES)
        );
        let quoted = if message.visuals { self.quoted(egress, t, message).await } else { None };
        // forgotten while it read: nothing of it is written again
        if cut.is_cancelled() {
            return Ok(Outcome::Stopped);
        }
        let memory = self.memory();
        let asked_at = js::now_ms();
        memory.append_log(&t.fragment, &title, &kept_as, "user", &message.text, asked_at).map_err(|e| CellError::host(e.to_string()))?;
        let route = ModelRoute { egress: egress.clone(), fragment: t.fragment.clone() };
        #[allow(clippy::arc_with_non_send_sync)]
        let provider = Arc::new(StreamingOpenAiProvider::new("fragment", ProviderDialect::WorkersAi, ThinkingEffort::Low, Arc::new(route)));
        let draft = format!("/api/f/{}/channels/{CHAT}/draft", t.fragment);
        #[allow(clippy::arc_with_non_send_sync)]
        let drafts = Arc::new(Drafts { egress: egress.clone(), path: draft.clone(), turn: id.to_string(), last: Cell::new(0) });
        let now = String::from(js_sys::Date::new(&JsValue::from_f64(asked_at as f64)).to_iso_string());
        let input = TurnInput { system: &system, scope: &scope, chat_id: &t.fragment, chat_title: &title, now_iso: &now, user_message: quoted.as_deref().unwrap_or(&message.text) };
        #[allow(clippy::arc_with_non_send_sync)]
        let tools = Arc::new(tools::FragmentTools { egress: egress.clone(), owner: owner.clone(), declared: Default::default() });
        let ran = run_turn(input, &TurnConfig::new(DEFAULT_ROUTE), memory.clone(), provider, tools, drafts, cut.clone()).await;
        if cut.is_cancelled() {
            return Ok(Outcome::Stopped);
        }
        let _ = egress.api(Method::Put, &draft, Some(&json!({ "turn": id, "text": null }))).await;
        let done = ran.map_err(|e| CellError::new(ErrorCode::UpstreamFailed, e.to_string()))?;
        let text = clip_utf8(done.answer.trim(), REPLY_MAX_BYTES);
        if !text.is_empty() {
            let reply = json!({ "id": format!("rp:{id}:1"), "body": { "text": text, "turn": id } });
            egress.api(Method::Post, &format!("/api/f/{}/channels/{CHAT}", t.fragment), Some(&reply)).await?;
            if cut.is_cancelled() {
                return Ok(Outcome::Stopped);
            }
            memory.append_log(&t.fragment, &title, &kept_as, "assistant", &text, js::now_ms()).map_err(|e| CellError::host(e.to_string()))?;
        }
        Ok(if done.stopped { Outcome::Stopped } else { Outcome::Idle })
    }

    /// A turn's end, `body`, on `work`.
    async fn post_end(&self, egress: &Egress, fragment: &str, id: &str, body: &Value) -> CellResult<()> {
        egress.api(Method::Post, &format!("/api/f/{fragment}/channels/work"), Some(&json!({ "id": format!("wk:{id}:end"), "body": body }))).await.map(drop)
    }

    /// Its memory's summaries, a few an alarm, the alarm set again while
    /// some remain.
    async fn compact(&self) -> CellResult<()> {
        let memory = self.memory();
        if !memory.needs_compaction().map_err(|e| CellError::host(e.to_string()))? {
            return Ok(());
        }
        let made = memory.compact_step(&ExtractiveCompactor, COMPACT_STEPS).await.map_err(|e| CellError::host(e.to_string()))?;
        if made.has_more && self.state.storage().get_alarm().await?.is_none() {
            let at = js::now_ms() + COMPACT_AGAIN_MS;
            self.state.storage().set_alarm(ScheduledTime::new(js_sys::Date::new(&JsValue::from_f64(at as f64)))).await?;
        }
        Ok(())
    }
}

/// A turn's row's key.
fn key(t: &Turn) -> Vec<SqlStorageValue> {
    vec![t.fragment.as_str().into(), t.channel.as_str().into(), SqlStorageValue::Integer(t.seq), SqlStorageValue::Integer(t.at)]
}

fn key_of(t: &Turn) -> (&str, &str, i64, i64) {
    (&t.fragment, &t.channel, t.seq, t.at)
}

/// A refusal that trying again will not change: the chat gone, its agent
/// no longer in it, or ended.
fn for_good(code: ErrorCode) -> bool {
    matches!(code, ErrorCode::InvalidRequest | ErrorCode::Forbidden | ErrorCode::NotFound)
}

/// A turn's end (`turn.end`'s `outcome`, and `error`'s words).
fn end_json(id: &str, outcome: Outcome) -> Value {
    match outcome {
        Outcome::Idle => json!({ "kind": "turn.end", "turn": id, "outcome": "idle" }),
        Outcome::Stopped => json!({ "kind": "turn.end", "turn": id, "outcome": "stopped" }),
        Outcome::Failed(why) => json!({ "kind": "turn.end", "turn": id, "outcome": "error", "error": why.chars().take(ERROR_MAX_CHARS).collect::<String>() }),
    }
}

/// A turn's id (docs/chat-records.md, "Turns"): the first 24 hex digits of
/// SHA-256 of `<agent fragment>|<fragment>/<channel>/<seq>`.
fn turn_id(t: &Turn) -> String {
    let digest = Sha256::digest(format!("{}|{}/{}/{}", t.agent, t.fragment, t.channel, t.seq));
    hex::encode(&digest[..12])
}
