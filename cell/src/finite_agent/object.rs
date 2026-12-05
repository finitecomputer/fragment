//! The FiniteAgent Durable Object, built into its own split Wasm module alone
//! (feature `finite_agent`).
//!
//! Wires `crates/finite-agent` (zero Fragment deps) to:
//! - DO SQLite (`DoSql`) for Hybrid cross-chat memory + background alarm compaction,
//! - Fragment's One Pipe (`ctx.finiteHost.modelStream` -> `models.rs` + `Ledger`),
//! - Cloudflare `env.LOADER` (`ctx.finiteHost.runCode` -> isolated JS codemode),
//! - Cloudflare Browser Rendering CDP (`browser.rs`, zero `Runtime.evaluate`),
//! - Fragment's chat-record lifecycle (`turn.start`, `turn.step`, live `draft`,
//!   final `chat` reply, `turn.end`, mid-turn steering, and `Stop`).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

use finite_agent::memory::{AccessScope, Compactor, ExtractiveCompactor, HybridConfig, MemoryEngine};
use finite_agent::provider::{
    ProviderDialect, ProviderErrorReexport, SseLineStream, StreamTransport, StreamingOpenAiProvider,
    ThinkingEffort,
};
use finite_agent::sql::{validate_readonly_sql, Row, Sql, Val};
use finite_agent::turn::{
    run_turn, CodeOutput, CodeRunner, DraftSink, NoSteers, NoopDraftSink, SteerSource, TurnConfig,
    TurnInput,
};
use finite_agent::{anyhow, async_trait, CancellationToken};
use fragment_proto::ErrorCode;
use futures_util::stream;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use worker::wasm_bindgen::{JsCast, JsValue};
use worker::*;

use super::browser::BrowserSessions;
use super::{AppendReq, Assign, SearchReq, TurnReq, Unassign, WakeJoined, WakeRecord};
use crate::config::Release;
use crate::error::{CellError, CellResult};
use crate::js;

/// How soon after a hot-path log append the DO alarm runs background Hybrid compaction.
const COMPACT_ALARM_DELAY_MS: i64 = 2_000;
/// Cap LLM compactor calls per alarm wake so each alarm stays well inside Workers limits.
const COMPACT_CALLS_PER_ALARM: usize = 8;
/// Minimum interval between `PUT .../channels/chat/draft` calls (stays safely under `PRESENCE_PER_S`).
const DRAFT_MIN_INTERVAL_MS: i64 = 250;
/// Default Fragment One Pipe model route for interactive turns (`MEDIUM_MODEL`, GLM-5.3).
const DEFAULT_ONE_PIPE_MODEL: &str = "medium";
/// Default Fragment One Pipe model route for alarm compaction (`CHEAP_MODEL`, DeepSeek Flash).
const DEFAULT_COMPACT_MODEL: &str = "cheap";

/// Cloudflare Durable Object SQLite implementation of `finite_agent::sql::Sql`.
struct DoSql {
    sql: SqlStorage,
    raw_state: JsValue,
}

fn to_sql_val(v: &Val) -> SqlStorageValue {
    match v {
        Val::Null => SqlStorageValue::Null,
        Val::Int(i) => SqlStorageValue::Integer(*i),
        Val::Real(r) => SqlStorageValue::Float(*r),
        Val::Text(s) => SqlStorageValue::String(s.clone()),
    }
}

fn from_sql_val(v: SqlStorageValue) -> anyhow::Result<Val> {
    Ok(match v {
        SqlStorageValue::Null => Val::Null,
        SqlStorageValue::Boolean(b) => Val::Int(i64::from(b)),
        SqlStorageValue::Integer(i) => Val::Int(i),
        SqlStorageValue::Float(f) => Val::Real(f),
        SqlStorageValue::String(s) => Val::Text(s),
        SqlStorageValue::Blob(_) => anyhow::bail!("unexpected blob column"),
    })
}

impl Sql for DoSql {
    fn query(&self, sql: &str, params: &[Val]) -> anyhow::Result<Vec<Row>> {
        let bound: Vec<SqlStorageValue> = params.iter().map(to_sql_val).collect();
        let cursor = self
            .sql
            .exec(sql, bound)
            .map_err(|e| anyhow::anyhow!("{sql}: {e}"))?;
        cursor
            .raw()
            .map(|row| {
                row.map_err(|e| anyhow::anyhow!("{e}"))?
                    .into_iter()
                    .map(from_sql_val)
                    .collect::<anyhow::Result<Row>>()
            })
            .collect()
    }

    fn query_readonly_json(
        &self,
        sql: &str,
        params: &[Val],
        max_rows: usize,
    ) -> anyhow::Result<Vec<Value>> {
        let clean = validate_readonly_sql(sql)?;
        let bound: Vec<SqlStorageValue> = params.iter().map(to_sql_val).collect();
        let rows: Vec<Value> = self
            .sql
            .exec(&clean, bound)
            .and_then(|c| c.to_array())
            .map_err(|e| anyhow::anyhow!("{clean}: {e}"))?;
        Ok(rows.into_iter().take(max_rows).collect())
    }

    fn atomically(&self, body: &mut dyn FnMut() -> anyhow::Result<()>) -> anyhow::Result<()> {
        js::transaction_sync_mut(&self.raw_state, &mut || {
            body().map_err(|e| e.to_string())
        })
        .map_err(|e| anyhow::anyhow!("{e}"))
    }
}

/// Convert a streaming `worker::Response` into an `SseLineStream`.
async fn sse_lines_from_response(
    mut resp: Response,
) -> std::result::Result<SseLineStream, ProviderErrorReexport> {
    let status = resp.status_code();
    if status != 200 {
        let err_text = resp.text().await.unwrap_or_default();
        return Err(ProviderErrorReexport::RequestFailed(format!(
            "model endpoint returned {status}: {}",
            err_text.chars().take(400).collect::<String>()
        )));
    }
    let byte_stream = resp
        .stream()
        .map_err(|e| ProviderErrorReexport::RequestFailed(e.to_string()))?;
    let state = (byte_stream, Vec::<u8>::new(), VecDeque::<String>::new(), false);
    let line_stream = stream::unfold(state, |(mut bs, mut buf, mut queued, mut eof)| async move {
        use futures_util::StreamExt;
        loop {
            if let Some(line) = queued.pop_front() {
                return Some((Ok(line), (bs, buf, queued, eof)));
            }
            if eof {
                return None;
            }
            match bs.next().await {
                Some(Ok(chunk)) => {
                    buf.extend_from_slice(&chunk);
                    while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                        let raw: Vec<u8> = buf.drain(..=pos).collect();
                        let line = String::from_utf8_lossy(&raw)
                            .trim_end_matches(&['\r', '\n'][..])
                            .to_owned();
                        queued.push_back(line);
                    }
                }
                Some(Err(e)) => {
                    eof = true;
                    return Some((
                        Err(anyhow::anyhow!("SSE stream read error: {e}")),
                        (bs, buf, queued, eof),
                    ));
                }
                None => {
                    eof = true;
                    if !buf.is_empty() {
                        let line = String::from_utf8_lossy(&buf)
                            .trim_end_matches(&['\r', '\n'][..])
                            .to_owned();
                        buf.clear();
                        queued.push_back(line);
                    }
                }
            }
        }
    });
    Ok(Box::pin(line_stream))
}

/// Fragment One Pipe streaming transport (`ctx.finiteHost.modelStream` ->
/// `ComputerEgress` -> `models.rs` + `Ledger` metering + devstack fake).
struct OnePipeTransport {
    raw_ctx: JsValue,
    agent: String,
    tier: Option<String>,
}

#[async_trait(?Send)]
impl StreamTransport for OnePipeTransport {
    async fn open_stream(
        &self,
        request: Value,
    ) -> std::result::Result<SseLineStream, ProviderErrorReexport> {
        let body = serde_json::to_string(&request)
            .map_err(|e| ProviderErrorReexport::ExecutionError(e.to_string()))?;
        let resp = js::finite_model_stream(&self.raw_ctx, &self.agent, &body, self.tier.as_deref())
            .await
            .map_err(|e| ProviderErrorReexport::RequestFailed(e.message))?;
        sse_lines_from_response(resp).await
    }
}

/// Direct Workers AI (`env.AI`) fallback when running unassigned standalone turns.
struct WorkersAiTransport {
    env: Env,
}

#[async_trait(?Send)]
impl StreamTransport for WorkersAiTransport {
    async fn open_stream(
        &self,
        mut request: Value,
    ) -> std::result::Result<SseLineStream, ProviderErrorReexport> {
        let model = request
            .as_object_mut()
            .and_then(|o| o.remove("model"))
            .and_then(|v| v.as_str().map(ToOwned::to_owned))
            .ok_or_else(|| {
                ProviderErrorReexport::ExecutionError(
                    "missing model in chat completion request".to_owned(),
                )
            })?;
        let env_js: &JsValue = self.env.as_ref();
        let resp = js::ai_run(env_js, &model, &request, &json!({}))
            .await
            .map_err(|e| ProviderErrorReexport::RequestFailed(e.message))?;
        sse_lines_from_response(resp).await
    }
}

/// Alarm-driven LLM compactor routed through Fragment's One Pipe (`cheap` slot),
/// gracefully falling back to `ExtractiveCompactor` on any transient error.
struct OnePipeCompactor {
    raw_ctx: JsValue,
    agent: String,
}

impl OnePipeCompactor {
    async fn call_cheap(&self, prompt: &str, max_bytes: usize) -> Option<String> {
        let req_body = json!({
            "model": DEFAULT_COMPACT_MODEL,
            "stream": false,
            "max_tokens": 160,
            "reasoning_effort": "low",
            "messages": [
                { "role": "system", "content": "Compress conversation logs into a single dense factual line. Preserve exact names, dates, numbers, and latest preferences. Output only the summary." },
                { "role": "user", "content": prompt }
            ]
        });
        let body = serde_json::to_string(&req_body).ok()?;
        let mut resp = js::finite_model_stream(&self.raw_ctx, &self.agent, &body, Some(DEFAULT_COMPACT_MODEL))
            .await
            .ok()?;
        if resp.status_code() != 200 {
            return None;
        }
        let text = resp.text().await.ok()?;
        let v: Value = crate::json_text(&text).ok()?;
        let content = v["choices"][0]["message"]["content"].as_str()?.trim();
        if content.is_empty() {
            return None;
        }
        Some(finite_agent::memory::clip_utf8(
            &finite_agent::memory::clean_one_line(content),
            max_bytes,
        ))
    }
}

#[async_trait(?Send)]
impl Compactor for OnePipeCompactor {
    async fn summarize_leaf(&self, chat_id: &str, kind: &str, text: &str) -> anyhow::Result<String> {
        if text.len() <= finite_agent::memory::FREE_NODE_BYTES {
            return ExtractiveCompactor.summarize_leaf(chat_id, kind, text).await;
        }
        let prompt = format!(
            "Summarize this {kind} message from chat [{chat_id}] in <= {} bytes:\n{}",
            finite_agent::memory::FREE_NODE_BYTES,
            finite_agent::memory::clip_utf8(text, 2000)
        );
        if let Some(s) = self.call_cheap(&prompt, finite_agent::memory::FREE_NODE_BYTES).await {
            return Ok(s);
        }
        ExtractiveCompactor.summarize_leaf(chat_id, kind, text).await
    }

    async fn merge_nodes(
        &self,
        left_span: &str,
        left: &str,
        right_span: &str,
        right: &str,
    ) -> anyhow::Result<String> {
        let prompt = format!(
            "Merge these two chronological summaries into ONE dense factual line (<= {} bytes). Keep latest values when facts change.\n[{left_span}] {left}\n[{right_span}] {right}",
            finite_agent::memory::FREE_NODE_BYTES
        );
        if let Some(s) = self.call_cheap(&prompt, finite_agent::memory::FREE_NODE_BYTES).await {
            return Ok(s);
        }
        ExtractiveCompactor.merge_nodes(left_span, left, right_span, right).await
    }
}

/// Real Cloudflare `env.LOADER` codemode sandbox runner (`globalOutbound: null`,
/// bounded `cpuMs`, capability RPC via `FiniteSandboxHost`).
struct LoaderCodeRunner {
    raw_ctx: JsValue,
    agent: Option<String>,
    finite_id: String,
    chat_id: String,
    shared_chat_only: Option<String>,
}

#[async_trait(?Send)]
impl CodeRunner for LoaderCodeRunner {
    async fn run_code(&self, code: &str) -> CodeOutput {
        let props = json!({
            "agent": self.agent,
            "finiteId": self.finite_id,
            "chatId": self.chat_id,
            "sharedChatOnly": self.shared_chat_only,
        });
        match js::finite_run_code(&self.raw_ctx, code, &props).await {
            Ok(v) => CodeOutput {
                ok: v["ok"].as_bool().unwrap_or(false),
                text: v["text"].as_str().unwrap_or("").to_owned(),
                rpc_calls: v["rpc_calls"].as_u64().unwrap_or(0) as usize,
            },
            Err(e) => CodeOutput::err(format!("env.LOADER error: {}", e.message), 0),
        }
    }
}

/// Streams live draft updates (`PUT /api/f/<chat>/channels/chat/draft`,
/// throttled to stay under `PRESENCE_PER_S`) and posts `turn.step` records on `work`.
struct FragmentDraftSink {
    raw_ctx: JsValue,
    agent: String,
    fragment: String,
    turn_id: String,
    last_draft_ms: Cell<i64>,
    step_seq: Cell<u32>,
}

impl FragmentDraftSink {
    fn new(raw_ctx: JsValue, agent: String, fragment: String, turn_id: String) -> Self {
        Self {
            raw_ctx,
            agent,
            fragment,
            turn_id,
            last_draft_ms: Cell::new(0),
            step_seq: Cell::new(0),
        }
    }

    async fn clear(&self) {
        let path = format!("/api/f/{}/channels/chat/draft", self.fragment);
        let body = json!({ "turn": self.turn_id, "text": Value::Null }).to_string();
        let _ = js::finite_api_fetch(&self.raw_ctx, &self.agent, "PUT", &path, Some(&body)).await;
    }
}

#[async_trait(?Send)]
impl DraftSink for FragmentDraftSink {
    async fn on_draft(&self, accumulated_text: &str) {
        let now = js::now_ms();
        let last = self.last_draft_ms.get();
        if last > 0 && now - last < DRAFT_MIN_INTERVAL_MS {
            return;
        }
        self.last_draft_ms.set(now);
        let path = format!("/api/f/{}/channels/chat/draft", self.fragment);
        let clipped = finite_agent::memory::clip_utf8(accumulated_text, 50_000);
        let body = json!({ "turn": self.turn_id, "text": clipped }).to_string();
        let _ = js::finite_api_fetch(&self.raw_ctx, &self.agent, "PUT", &path, Some(&body)).await;
    }

    async fn on_tool_step(&self, summary: &str) {
        let next = self.step_seq.get().saturating_add(1);
        self.step_seq.set(next);
        let path = format!("/api/f/{}/channels/work", self.fragment);
        let body = json!({
            "id": format!("st:{}:{next}", self.turn_id),
            "body": {
                "kind": "turn.step",
                "turn": self.turn_id,
                "summary": summary,
            }
        })
        .to_string();
        let _ = js::finite_api_fetch(&self.raw_ctx, &self.agent, "POST", &path, Some(&body)).await;
    }
}

/// Drains mid-turn steering messages queued for a chat while a turn is running.
struct ChatSteerSource {
    fragment: String,
    pending: Rc<RefCell<HashMap<String, Vec<String>>>>,
}

#[async_trait(?Send)]
impl SteerSource for ChatSteerSource {
    async fn take_pending(&self) -> anyhow::Result<Vec<String>> {
        let mut map = self.pending.borrow_mut();
        Ok(map.remove(&self.fragment).unwrap_or_default())
    }
}

#[derive(Deserialize)]
struct SdkInvokeReq {
    method: String,
    #[serde(default)]
    args: Vec<Value>,
    #[serde(default)]
    shared_chat_only: Option<String>,
}

// Exported by FiniteAgent's own Wasm module alone (lib.rs, "One Worker, several
// Wasm modules").
#[cfg_attr(feature = "finite_agent", durable_object)]
pub struct FiniteAgentCell {
    state: State,
    env: Env,
    raw: JsValue,
    release: &'static Release,
    schema: crate::schema::Schema,
    browsers: BrowserSessions,
    active_turns: RefCell<HashMap<String, CancellationToken>>,
    pending_steers: Rc<RefCell<HashMap<String, Vec<String>>>>,
}

#[cfg(feature = "finite_agent")]
impl DurableObject for FiniteAgentCell {
    fn new(state: State, env: Env) -> Self {
        let raw: JsValue = state._inner().into();
        let state = State::from(raw.clone().unchecked_into::<worker_sys::DurableObjectState>());
        let schema = crate::schema::Schema::start(
            &raw,
            state.storage().sql(),
            &fragment_core::migrate::FINITE_AGENT,
            &state.id().to_string(),
        );
        let release = Release::from_env(&env);
        FiniteAgentCell {
            state,
            env,
            raw,
            release,
            schema,
            browsers: BrowserSessions::default(),
            active_turns: RefCell::new(HashMap::new()),
            pending_steers: Rc::new(RefCell::new(HashMap::new())),
        }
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
        let mem = self.memory();
        let agent = self.meta("agent").ok().flatten();
        let result = match agent {
            Some(agent) => {
                let compactor = OnePipeCompactor {
                    raw_ctx: self.raw.clone(),
                    agent,
                };
                mem.compact_step(&compactor, COMPACT_CALLS_PER_ALARM).await
            }
            None => mem.compact_step(&ExtractiveCompactor, COMPACT_CALLS_PER_ALARM).await,
        };
        match result {
            Ok(prog) if prog.has_more => {
                let at = js::now_ms() + COMPACT_ALARM_DELAY_MS;
                self.state
                    .storage()
                    .set_alarm(ScheduledTime::new(js_sys::Date::new(&JsValue::from_f64(at as f64))))
                    .await?;
            }
            Ok(_) => {}
            Err(e) => {
                console_error!("{}", json!({ "event": "finite_agent.compact_failed", "error": e.to_string() }));
            }
        }
        Response::ok("")
    }
}

impl FiniteAgentCell {
    fn memory(&self) -> Arc<MemoryEngine> {
        // wasm32 is single-threaded so `SqlStorage` / `JsValue` are `!Send`,
        // while `finite-agent` uses `Arc` to share the same API with host builds.
        #[allow(clippy::arc_with_non_send_sync)]
        let sql = Arc::new(DoSql {
            sql: self.state.storage().sql(),
            raw_state: self.raw.clone(),
        });
        #[allow(clippy::arc_with_non_send_sync)]
        Arc::new(MemoryEngine::new(sql, HybridConfig::default()))
    }

    fn meta(&self, key: &str) -> CellResult<Option<String>> {
        let rows: Vec<Value> = self
            .state
            .storage()
            .sql()
            .exec("SELECT value FROM meta WHERE key = ?", vec![key.into()])
            .and_then(|c| c.to_array())
            .map_err(|e| CellError::host(format!("meta read {key}: {e}")))?;
        Ok(rows
            .first()
            .and_then(|r| r["value"].as_str())
            .map(str::to_string))
    }

    fn set_meta(&self, key: &str, value: &str) -> CellResult<()> {
        self.state
            .storage()
            .sql()
            .exec(
                "INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                vec![key.into(), value.into()],
            )
            .map_err(|e| CellError::host(format!("meta write {key}: {e}")))?;
        Ok(())
    }

    fn del_meta(&self, key: &str) -> CellResult<()> {
        self.state
            .storage()
            .sql()
            .exec("DELETE FROM meta WHERE key = ?", vec![key.into()])
            .map_err(|e| CellError::host(format!("meta delete {key}: {e}")))?;
        Ok(())
    }

    fn finite_id(&self) -> String {
        match self.meta("agent").ok().flatten() {
            Some(agent) => super::id_for(&agent),
            None => self.state.id().to_string(),
        }
    }

    async fn schedule_compact_if_needed(&self, mem: &MemoryEngine) -> CellResult<()> {
        if mem.needs_compaction().unwrap_or(false) {
            let at = js::now_ms() + COMPACT_ALARM_DELAY_MS;
            self.state
                .storage()
                .set_alarm(ScheduledTime::new(js_sys::Date::new(&JsValue::from_f64(at as f64))))
                .await?;
        }
        Ok(())
    }

    async fn api_json(&self, agent: &str, method: &str, path: &str, body: Option<&Value>) -> CellResult<Value> {
        let body_str = body.map(|v| v.to_string());
        let mut resp = js::finite_api_fetch(&self.raw, agent, method, path, body_str.as_deref()).await?;
        let status = resp.status_code();
        let text = resp.text().await.unwrap_or_default();
        if !(200..300).contains(&status) {
            return Err(CellError::host(format!("{method} {path} answered {status}: {}", text.chars().take(300).collect::<String>())));
        }
        if text.is_empty() {
            return Ok(Value::Null);
        }
        crate::json_text(&text).map_err(|e| CellError::host(format!("{method} {path} JSON: {e}")))
    }

    /// Determine whether `fragment` is strictly private to the agent's owner or a shared chat.
    /// Any human member other than `owner`, or public/link visibility, enforces `AccessScope::SingleChat`.
    async fn scope_for_chat(&self, agent: &str, owner: &str, fragment: &str) -> (AccessScope, String, String) {
        let mut title = fragment.to_string();
        let mut shared = false;

        if let Ok(info) = self.api_json(agent, "GET", &format!("/api/f/{fragment}/status"), None).await {
            if let Some(t) = info["title"].as_str().filter(|s| !s.trim().is_empty()) {
                title = t.to_string();
            }
            if let Some(chat_owner) = info["owner"].as_str() {
                if !same_identity(chat_owner, owner) {
                    shared = true;
                }
            }
            if let Some(vis) = info["visibility"].as_str() {
                if vis != "members" {
                    shared = true;
                }
            }
        } else {
            // Fail closed on privacy if metadata lookup fails.
            shared = true;
        }

        if !shared {
            match self.api_json(agent, "GET", &format!("/api/f/{fragment}/members"), None).await {
                Ok(members_resp) => {
                    let members = members_resp["members"]
                        .as_array()
                        .or_else(|| members_resp.as_array())
                        .cloned()
                        .unwrap_or_default();
                    for m in members {
                        let kind = m["kind"].as_str().unwrap_or("person");
                        let principal = m["principal"].as_str().or_else(|| m["id"].as_str()).unwrap_or("");
                        if kind == "person" && !principal.is_empty() && !same_identity(principal, owner) {
                            shared = true;
                            break;
                        }
                    }
                }
                Err(_) => {
                    shared = true;
                }
            }
        }

        if shared {
            (AccessScope::SingleChat(fragment.to_string()), format!("shared:{fragment}"), title)
        } else {
            (AccessScope::OwnerAll, "private".to_owned(), title)
        }
    }

    fn build_provider(&self, assigned_agent: Option<&str>, model_hint: &str) -> Arc<StreamingOpenAiProvider> {
        #[allow(clippy::arc_with_non_send_sync)]
        let transport: Arc<dyn StreamTransport> = match assigned_agent {
            Some(agent) => {
                let tier = matches!(model_hint, "cheap" | "medium" | "fallback" | "vision")
                    .then(|| model_hint.to_string());
                Arc::new(OnePipeTransport {
                    raw_ctx: self.raw.clone(),
                    agent: agent.to_string(),
                    tier,
                })
            }
            None => Arc::new(WorkersAiTransport { env: self.env.clone() }),
        };
        #[allow(clippy::arc_with_non_send_sync)]
        Arc::new(StreamingOpenAiProvider::new(
            "fragment-one-pipe",
            ProviderDialect::WorkersAi,
            ThinkingEffort::Low,
            transport,
        ))
    }

    async fn handle_wake_joined(&self, w: WakeJoined) -> CellResult<Value> {
        let Some(agent) = self.meta("agent")? else {
            return Ok(json!({ "ok": false, "reason": "unassigned" }));
        };
        if w.fragment == agent {
            return Ok(json!({ "ok": true, "skipped": "own_fragment" }));
        }
        // Subscribe to `chat` channel if the fragment declares one.
        let sub_path = format!("/api/f/{}/subscriptions", w.fragment);
        match self
            .api_json(&agent, "POST", &sub_path, Some(&json!({ "channel": "chat", "wake": true })))
            .await
        {
            Ok(v) => Ok(json!({ "ok": true, "subscribed": true, "fragment": w.fragment, "subscription": v })),
            Err(e) => Ok(json!({ "ok": true, "subscribed": false, "fragment": w.fragment, "note": e.message })),
        }
    }

    async fn handle_wake_record(&self, w: WakeRecord) -> CellResult<Value> {
        if w.channel != "chat" {
            return Ok(json!({ "ok": true, "ignored": "non_chat_channel" }));
        }
        let Some(agent) = self.meta("agent")? else {
            return Ok(json!({ "ok": false, "reason": "unassigned" }));
        };
        let Some(owner) = self.meta("owner")? else {
            return Ok(json!({ "ok": false, "reason": "no_owner" }));
        };
        let Some(identity) = self.meta("identity")? else {
            return Ok(json!({ "ok": false, "reason": "no_identity" }));
        };

        let cursor_key = format!("cursor:{}:{}", w.fragment, w.channel);
        let cursor: i64 = self
            .meta(&cursor_key)?
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0);
        if w.seq <= cursor {
            return Ok(json!({ "ok": true, "skipped": "already_processed", "cursor": cursor }));
        }

        let page_path = format!("/api/f/{}/channels/{}?after={cursor}&limit=32", w.fragment, w.channel);
        let page = self.api_json(&agent, "GET", &page_path, None).await?;
        let records = page["records"].as_array().cloned().unwrap_or_default();
        if records.is_empty() {
            return Ok(json!({ "ok": true, "processed": 0 }));
        }

        let mut max_seq = cursor;
        let mut to_run: Vec<(i64, String, String, i64)> = Vec::new();
        for rec in &records {
            let seq = rec["seq"].as_i64().unwrap_or(0);
            if seq > max_seq {
                max_seq = seq;
            }
            let principal = rec["principal"].as_str().unwrap_or("");
            if principal.is_empty() || same_identity(principal, &identity) {
                continue;
            }
            if rec["author"].as_str() == Some("code") {
                continue;
            }
            let body = &rec["body"];
            let kind = body["kind"].as_str().unwrap_or("message");
            if kind == "stop" {
                if let Some(cancel) = self.active_turns.borrow().get(&w.fragment) {
                    cancel.cancel();
                }
                continue;
            }
            if kind != "message" && !body.is_string() {
                continue;
            }
            let text = body
                .as_str()
                .or_else(|| body["text"].as_str())
                .unwrap_or("")
                .trim();
            if text.is_empty() {
                continue;
            }
            // If `to` is present, only answer if this agent is named.
            if let Some(to) = body["to"].as_array() {
                if !to.is_empty() && !to.iter().filter_map(Value::as_str).any(|t| same_identity(t, &identity)) {
                    continue;
                }
            }
            let at_ms = rec["at"].as_i64().unwrap_or_else(js::now_ms);
            to_run.push((seq, principal.to_string(), text.to_string(), at_ms));
        }

        if max_seq > cursor {
            self.set_meta(&cursor_key, &max_seq.to_string())?;
        }

        if to_run.is_empty() {
            return Ok(json!({ "ok": true, "processed": 0, "cursor": max_seq }));
        }

        // If a turn is already active in this chat, queue the new messages as mid-turn steers.
        if self.active_turns.borrow().contains_key(&w.fragment) {
            let mut map = self.pending_steers.borrow_mut();
            let entry = map.entry(w.fragment.clone()).or_default();
            for (_, _, text, _) in to_run {
                entry.push(text);
            }
            return Ok(json!({ "ok": true, "steered": true }));
        }

        // Process the latest batch sequentially (typically 1 message).
        let mut turns_ran = 0usize;
        let mem = self.memory();
        let (scope, log_scope, chat_title) = self.scope_for_chat(&agent, &owner, &w.fragment).await;
        let shared_chat_only = match &scope {
            AccessScope::SingleChat(cid) => Some(cid.clone()),
            AccessScope::OwnerAll => None,
        };
        let default_model = self
            .meta("model")?
            .unwrap_or_else(|| DEFAULT_ONE_PIPE_MODEL.to_owned());

        for (seq, asker, text, at_ms) in to_run {
            let turn_id = turn_id_for(&agent, &w.fragment, &w.channel, seq);
            let cancel = CancellationToken::new();
            self.active_turns.borrow_mut().insert(w.fragment.clone(), cancel.clone());

            // 1. Post `turn.start` on `work`.
            let work_path = format!("/api/f/{}/channels/work", w.fragment);
            let _ = self
                .api_json(
                    &agent,
                    "POST",
                    &work_path,
                    Some(&json!({
                        "id": format!("ts:{turn_id}"),
                        "body": {
                            "kind": "turn.start",
                            "turn": turn_id,
                            "cause": { "channel": w.channel, "seq": seq },
                            "asker": asker,
                        }
                    })),
                )
                .await;

            // 2. Append user message to Hybrid DO SQLite memory (hot path, non-blocking).
            let _ = mem.append_log(&w.fragment, &chat_title, &log_scope, "user", &text, at_ms);

            // 3. Drive `oi-kit` StateMachine with One Pipe + `env.LOADER` + live draft streaming.
            let provider = self.build_provider(Some(&agent), &default_model);
            let cfg = TurnConfig {
                model_id: default_model.clone(),
                ..TurnConfig::default()
            };
            #[allow(clippy::arc_with_non_send_sync)]
            let runner: Arc<dyn CodeRunner> = Arc::new(LoaderCodeRunner {
                raw_ctx: self.raw.clone(),
                agent: Some(agent.clone()),
                finite_id: super::id_for(&agent),
                chat_id: w.fragment.clone(),
                shared_chat_only: shared_chat_only.clone(),
            });
            #[allow(clippy::arc_with_non_send_sync)]
            let drafts = Arc::new(FragmentDraftSink::new(
                self.raw.clone(),
                agent.clone(),
                w.fragment.clone(),
                turn_id.clone(),
            ));
            #[allow(clippy::arc_with_non_send_sync)]
            let steers: Arc<dyn SteerSource> = Arc::new(ChatSteerSource {
                fragment: w.fragment.clone(),
                pending: self.pending_steers.clone(),
            });

            let now_iso = iso_now(js::now_ms());
            let run_res = run_turn(
                TurnInput {
                    scope: &scope,
                    chat_id: &w.fragment,
                    chat_title: &chat_title,
                    now_iso: &now_iso,
                    user_message: &text,
                },
                &cfg,
                mem.clone(),
                provider,
                runner,
                drafts.clone(),
                steers,
                cancel,
            )
            .await;

            self.active_turns.borrow_mut().remove(&w.fragment);
            drafts.clear().await;

            let (outcome, reply_text) = match run_res {
                Ok(res) => {
                    let outcome = if res.stopped { "stopped" } else { "done" };
                    (outcome, Some(res.answer))
                }
                Err(e) => {
                    console_error!("{}", json!({ "event": "finite_agent.turn_failed", "turn": turn_id, "error": e.to_string() }));
                    ("error", Some(format!("I ran into an error completing that turn: {e}")))
                }
            };

            if let Some(answer) = reply_text.filter(|s| !s.trim().is_empty()) {
                let chat_path = format!("/api/f/{}/channels/chat", w.fragment);
                let clipped = finite_agent::memory::clip_utf8(&answer, 55_000);
                let _ = self
                    .api_json(
                        &agent,
                        "POST",
                        &chat_path,
                        Some(&json!({
                            "id": format!("rp:{turn_id}:1"),
                            "body": { "text": clipped, "turn": turn_id }
                        })),
                    )
                    .await;
                let _ = mem.append_log(&w.fragment, &chat_title, &log_scope, "assistant", &clipped, js::now_ms());
                let _ = self.schedule_compact_if_needed(&mem).await;
            }

            // 4. Post `turn.end` on `work`.
            let _ = self
                .api_json(
                    &agent,
                    "POST",
                    &work_path,
                    Some(&json!({
                        "id": format!("te:{turn_id}"),
                        "body": {
                            "kind": "turn.end",
                            "turn": turn_id,
                            "outcome": outcome,
                        }
                    })),
                )
                .await;
            turns_ran += 1;
        }

        Ok(json!({ "ok": true, "processed": turns_ran, "cursor": max_seq }))
    }

    fn handle_sdk_memory(&self, mem: &MemoryEngine, req: SdkInvokeReq) -> CellResult<Response> {
        let scope = match req.shared_chat_only {
            Some(cid) => AccessScope::SingleChat(cid),
            None => AccessScope::OwnerAll,
        };
        let args = &req.args;
        let map_err = |e: anyhow::Error| CellError::invalid(e.to_string());
        match req.method.as_str() {
            "search" => {
                let query = args.first().and_then(Value::as_str).unwrap_or("");
                let chat = args.get(1).and_then(|o| o["chat"].as_str());
                let limit = args.get(1).and_then(|o| o["limit"].as_u64()).unwrap_or(8) as usize;
                let hits = mem.sdk_search(&scope, query, chat, limit).map_err(map_err)?;
                Ok(Response::from_json(&hits)?)
            }
            "sql" => {
                let query = args.first().and_then(Value::as_str).unwrap_or("");
                let rows = mem.sdk_sql(&scope, query).map_err(map_err)?;
                Ok(Response::from_json(&rows)?)
            }
            "zoom" => {
                let id = args.first().and_then(Value::as_i64).ok_or_else(|| CellError::invalid("memory.zoom(id, n) requires integer id"))?;
                let n = args.get(1).and_then(Value::as_i64).unwrap_or(1);
                let out = mem.sdk_zoom(&scope, id, n).map_err(map_err)?;
                Ok(Response::from_json(&out)?)
            }
            "recent" => {
                let chat = args.first().and_then(|o| o["chat"].as_str());
                let limit = args.first().and_then(|o| o["limit"].as_u64()).unwrap_or(10) as usize;
                let hits = mem.sdk_recent(&scope, chat, limit).map_err(map_err)?;
                Ok(Response::from_json(&hits)?)
            }
            "chats" => {
                let chats = mem.sdk_chats(&scope).map_err(map_err)?;
                Ok(Response::from_json(&chats)?)
            }
            "date" => {
                let id = args.first().and_then(Value::as_i64).ok_or_else(|| CellError::invalid("memory.date(id) requires integer id"))?;
                let out = mem.sdk_date(&scope, id).map_err(map_err)?;
                Ok(Response::from_json(&out)?)
            }
            other => Err(CellError::invalid(format!("unknown memory.{other}"))),
        }
    }

    async fn route(&self, mut req: Request) -> CellResult<Response> {
        self.schema.ready()?;
        let path = req.path();
        let op = path
            .strip_prefix("/finite/")
            .ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("no route {path}")))?
            .to_string();
        let body = req.bytes().await?;
        fn read<'a, T: Deserialize<'a>>(op: &str, body: &'a [u8]) -> CellResult<T> {
            serde_json::from_slice(body).map_err(|e| CellError::invalid(format!("finite/{op}: {e}")))
        }
        fn answer(a: &impl Serialize) -> CellResult<Response> {
            Ok(Response::from_json(a)?)
        }

        let mem = self.memory();
        match op.as_str() {
            "assign" => {
                let r: Assign = read(&op, &body)?;
                self.set_meta("agent", &r.agent)?;
                self.set_meta("owner", &r.owner)?;
                self.set_meta("identity", &r.identity)?;
                if let Some(m) = r.model.filter(|s| !s.trim().is_empty()) {
                    self.set_meta("model", &m)?;
                }
                answer(&json!({ "ok": true, "agent": r.agent, "owner": r.owner, "identity": r.identity }))
            }
            "unassign" => {
                let r: Unassign = read(&op, &body)?;
                let current_id = self.meta("identity")?;
                let matches = r.identity.is_none() || current_id.as_deref() == r.identity.as_deref();
                if matches {
                    for (_, token) in self.active_turns.borrow_mut().drain() {
                        token.cancel();
                    }
                    self.del_meta("agent")?;
                    self.del_meta("owner")?;
                    self.del_meta("identity")?;
                    self.del_meta("model")?;
                }
                answer(&json!({ "ok": true, "unassigned": matches }))
            }
            "wake-joined" => {
                let r: WakeJoined = read(&op, &body)?;
                let out = self.handle_wake_joined(r).await?;
                answer(&out)
            }
            "wake-record" => {
                let r: WakeRecord = read(&op, &body)?;
                let out = self.handle_wake_record(r).await?;
                answer(&out)
            }
            "sdk-memory" => {
                let r: SdkInvokeReq = read(&op, &body)?;
                self.handle_sdk_memory(&mem, r)
            }
            "sdk-browser" => {
                let r: SdkInvokeReq = read(&op, &body)?;
                let out = self.browsers.handle(&self.env, &r.method, &r.args).await?;
                answer(&out)
            }
            "status" => {
                let messages = mem
                    .message_count()
                    .map_err(|e| CellError::host(e.to_string()))?;
                let view_bytes = mem.render_view_string().map(|s| s.len()).unwrap_or(0);
                let needs_compaction = mem.needs_compaction().unwrap_or(false);
                let chats = mem
                    .sdk_chats(&AccessScope::OwnerAll)
                    .map_err(|e| CellError::host(e.to_string()))?;
                answer(&json!({
                    "agent": self.meta("agent")?,
                    "owner": self.meta("owner")?,
                    "identity": self.meta("identity")?,
                    "model": self.meta("model")?.unwrap_or_else(|| DEFAULT_ONE_PIPE_MODEL.to_owned()),
                    "messages": messages,
                    "view_bytes": view_bytes,
                    "needs_compaction": needs_compaction,
                    "chats": chats,
                }))
            }
            "append" => {
                let r: AppendReq = read(&op, &body)?;
                let id = mem
                    .append_log(&r.chat_id, &r.chat_title, &r.scope, &r.kind, &r.text, r.at_ms)
                    .map_err(|e| CellError::host(e.to_string()))?;
                self.schedule_compact_if_needed(&mem).await?;
                answer(&json!({ "id": id }))
            }
            "search" => {
                let r: SearchReq = read(&op, &body)?;
                let scope = match r.shared_chat_only {
                    Some(cid) => AccessScope::SingleChat(cid),
                    None => AccessScope::OwnerAll,
                };
                let hits = mem
                    .sdk_search(&scope, &r.query, r.chat_id.as_deref(), r.limit)
                    .map_err(|e| CellError::host(e.to_string()))?;
                answer(&json!({ "hits": hits }))
            }
            "compact" => {
                let prog = match self.meta("agent")? {
                    Some(agent) => {
                        let compactor = OnePipeCompactor {
                            raw_ctx: self.raw.clone(),
                            agent,
                        };
                        mem.compact_step(&compactor, COMPACT_CALLS_PER_ALARM).await
                    }
                    None => mem.compact_step(&ExtractiveCompactor, COMPACT_CALLS_PER_ALARM).await,
                }
                .map_err(|e| CellError::host(e.to_string()))?;
                answer(&prog)
            }
            "turn" => {
                let r: TurnReq = read(&op, &body)?;
                let scope = match &r.shared_chat_only {
                    Some(cid) => AccessScope::SingleChat(cid.clone()),
                    None => AccessScope::OwnerAll,
                };
                let log_scope = match &r.shared_chat_only {
                    Some(cid) => format!("shared:{cid}"),
                    None => "private".to_owned(),
                };
                let assigned_agent = self.meta("agent")?;
                let mut cfg = TurnConfig::default();
                if let Some(m) = r.model_id {
                    cfg.model_id = m;
                } else if assigned_agent.is_some() {
                    cfg.model_id = self
                        .meta("model")?
                        .unwrap_or_else(|| DEFAULT_ONE_PIPE_MODEL.to_owned());
                }
                if let Some(max) = r.max_model_calls {
                    cfg.max_model_calls = max;
                }

                let _ = mem.append_log(&r.chat_id, &r.chat_title, &log_scope, "user", &r.user_message, js::now_ms());

                let provider = self.build_provider(assigned_agent.as_deref(), &cfg.model_id);
                #[allow(clippy::arc_with_non_send_sync)]
                let runner: Arc<dyn CodeRunner> = Arc::new(LoaderCodeRunner {
                    raw_ctx: self.raw.clone(),
                    agent: assigned_agent,
                    finite_id: self.finite_id(),
                    chat_id: r.chat_id.clone(),
                    shared_chat_only: r.shared_chat_only.clone(),
                });
                let result = run_turn(
                    TurnInput {
                        scope: &scope,
                        chat_id: &r.chat_id,
                        chat_title: &r.chat_title,
                        now_iso: &r.now_iso,
                        user_message: &r.user_message,
                    },
                    &cfg,
                    mem.clone(),
                    provider,
                    runner,
                    Arc::new(NoopDraftSink),
                    Arc::new(NoSteers),
                    CancellationToken::new(),
                )
                .await
                .map_err(|e| CellError::host(e.to_string()))?;

                if !result.answer.trim().is_empty() {
                    let _ = mem.append_log(&r.chat_id, &r.chat_title, &log_scope, "assistant", &result.answer, js::now_ms());
                    let _ = self.schedule_compact_if_needed(&mem).await;
                }
                answer(&result)
            }
            _ => Err(CellError::new(ErrorCode::NotFound, format!("no route {path}"))),
        }
    }
}

/// Deterministic turn id per `docs/chat-records.md`:
/// first 24 hex digits of SHA-256 of `<agent>|<fragment>/<channel>/<seq>`.
fn turn_id_for(agent: &str, fragment: &str, channel: &str, seq: i64) -> String {
    let raw = format!("{agent}|{fragment}/{channel}/{seq}");
    let digest = Sha256::digest(raw.as_bytes());
    hex::encode(&digest[..12])
}

/// Compare two Fragment identity strings (raw 64-hex or `npub1...`).
fn same_identity(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    fragment_core::npub::display(a) == fragment_core::npub::display(b)
}

fn iso_now(ms: i64) -> String {
    let d = js_sys::Date::new(&JsValue::from_f64(ms as f64));
    String::from(d.to_iso_string())
}
