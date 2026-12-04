//! The FiniteAgent Durable Object, built into its own split Wasm module alone
//! (feature `finite_agent`).
//!
//! Uses `crates/finite-agent` (zero Fragment deps) over DO SQLite (`DoSql`),
//! Cloudflare Workers AI (`env.AI`) streaming SSE, and background DO alarm
//! compaction for the Hybrid memory sawtooth tree.

use std::sync::Arc;

use finite_agent::{anyhow, async_trait};
use finite_agent::memory::{AccessScope, ExtractiveCompactor, HybridConfig, MemoryEngine};
use finite_agent::provider::{
    ProviderDialect, SseLineStream, StreamTransport, StreamingOpenAiProvider, ThinkingEffort,
};
use finite_agent::sql::{validate_readonly_sql, Row, Sql, Val};
use finite_agent::turn::{run_turn, CodeOutput, CodeRunner, NoSteers, NoopDraftSink, TurnConfig, TurnInput};
use fragment_proto::ErrorCode;
use futures_util::stream;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use worker::wasm_bindgen::{JsCast, JsValue};
use worker::*;

use super::{AppendReq, SearchReq, TurnReq};
use crate::config::Release;
use crate::error::{CellError, CellResult};
use crate::js;

/// How soon after a hot-path log append the DO alarm runs background Hybrid compaction.
const COMPACT_ALARM_DELAY_MS: i64 = 2_000;
/// Cap LLM compactor calls per alarm wake so each alarm stays well inside Workers limits.
const COMPACT_CALLS_PER_ALARM: usize = 8;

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

/// Workers AI (`env.AI`) streaming SSE transport for `finite_agent::provider::StreamingOpenAiProvider`.
struct WorkersAiTransport {
    env: Env,
}

#[async_trait(?Send)]
impl StreamTransport for WorkersAiTransport {
    async fn open_stream(
        &self,
        mut request: Value,
    ) -> std::result::Result<SseLineStream, finite_agent::provider::ProviderErrorReexport> {
        let model = request
            .as_object_mut()
            .and_then(|o| o.remove("model"))
            .and_then(|v| v.as_str().map(ToOwned::to_owned))
            .ok_or_else(|| {
                finite_agent::provider::ProviderErrorReexport::ExecutionError(
                    "missing model in chat completion request".to_owned(),
                )
            })?;
        let env_js: &JsValue = self.env.as_ref();
        let mut resp = js::ai_run(env_js, &model, &request, &json!({}))
            .await
            .map_err(|e| {
                finite_agent::provider::ProviderErrorReexport::RequestFailed(e.message)
            })?;
        // Stream response bytes into UTF-8 SSE lines using `worker::Response::stream`.
        let byte_stream = resp.stream().map_err(|e| {
            finite_agent::provider::ProviderErrorReexport::RequestFailed(e.to_string())
        })?;
        let state = (byte_stream, Vec::<u8>::new(), std::collections::VecDeque::<String>::new(), false);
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
                        return Some((Err(anyhow::anyhow!("SSE stream read error: {e}")), (bs, buf, queued, eof)));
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
}

/// Placeholder Milestone-1 `CodeRunner` wired to `FiniteAgent`'s own `MemoryEngine`
/// (`env.LOADER` full JS isolate + `env.BROWSER` CDP + Fragment/WorkOS SDK land in Milestone 2).
struct PendingSandboxRunner;

#[async_trait(?Send)]
impl CodeRunner for PendingSandboxRunner {
    async fn run_code(&self, _code: &str) -> CodeOutput {
        CodeOutput::err(
            "env.LOADER codemode sandbox wiring lands in Milestone 2; answer directly or use memory view.",
            0,
        )
    }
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
        match mem.compact_step(&ExtractiveCompactor, COMPACT_CALLS_PER_ALARM).await {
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
            "status" => {
                let messages = mem
                    .message_count()
                    .map_err(|e| CellError::host(e.to_string()))?;
                let view_bytes = mem
                    .render_view_string()
                    .map(|s| s.len())
                    .unwrap_or(0);
                let needs_compaction = mem.needs_compaction().unwrap_or(false);
                let chats = mem
                    .sdk_chats(&AccessScope::OwnerAll)
                    .map_err(|e| CellError::host(e.to_string()))?;
                answer(&json!({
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
                let prog = mem
                    .compact_step(&ExtractiveCompactor, COMPACT_CALLS_PER_ALARM)
                    .await
                    .map_err(|e| CellError::host(e.to_string()))?;
                answer(&prog)
            }
            "turn" => {
                let r: TurnReq = read(&op, &body)?;
                let scope = match r.shared_chat_only {
                    Some(cid) => AccessScope::SingleChat(cid),
                    None => AccessScope::OwnerAll,
                };
                let mut cfg = TurnConfig::default();
                if let Some(m) = r.model_id {
                    cfg.model_id = m;
                }
                if let Some(max) = r.max_model_calls {
                    cfg.max_model_calls = max;
                }
                #[allow(clippy::arc_with_non_send_sync)]
                let transport = Arc::new(WorkersAiTransport {
                    env: self.env.clone(),
                });
                #[allow(clippy::arc_with_non_send_sync)]
                let provider = Arc::new(StreamingOpenAiProvider::new(
                    "workers-ai",
                    ProviderDialect::WorkersAi,
                    ThinkingEffort::Low,
                    transport,
                ));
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
                    Arc::new(PendingSandboxRunner),
                    Arc::new(NoopDraftSink),
                    Arc::new(NoSteers),
                    finite_agent::CancellationToken::new(),
                )
                .await
                .map_err(|e| CellError::host(e.to_string()))?;
                answer(&result)
            }
            _ => Err(CellError::new(ErrorCode::NotFound, format!("no route {path}"))),
        }
    }
}
