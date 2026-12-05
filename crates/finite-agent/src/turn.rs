//! Finite Agent turn engine built directly on unforked
//! `oi_kit_agent::machine::StateMachine` + `InferenceRunner` + `ToolOperation`
//! (single `run_code` codemode tool), with:
//!
//! - Live streaming draft deltas (`DraftSink`),
//! - Mid-turn steering (`SteerSource`) & cancellation (`Stop`),
//! - 1-retry empty-reply guard when a model returns an empty assistant message
//!   immediately after a tool response (Spike 1 finding).

use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{bail, Result};
use async_trait::async_trait;
use oi_kit_agent::events::AgentEvent;
use oi_kit_agent::inference::{InferenceEffect, InferenceRunner};
use oi_kit_agent::machine::{EffectHandler, MachineSession, SessionLoader, StateMachine, Step};
use oi_kit_agent::operation::{
    applied, last_effective_role, messages_since_kickoff, not_applicable, trailing_error,
    yielded_with, Emitter, MachineEffect, Operation, OperationResult, RunStatus,
};
use oi_kit_agent::tool::{ToolOperation, ToolProvider};
use oi_kit_provider_types::base::Provider;
use oi_kit_provider_types::conversation::message::{Message, MessageContent};
use oi_kit_provider_types::conversation::token_usage::ProviderUsage;
use oi_kit_provider_types::conversation::{Conversation, EffectiveRole};
use oi_kit_provider_types::maybe_send::{MaybeSend, MaybeSync};
use oi_kit_provider_types::model::ModelConfig;
use rmcp::model::{
    CallToolRequestParams, CallToolResult, ContentBlock, ErrorData, JsonObject, Role, Tool,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::memory::{AccessScope, MemoryEngine};
use crate::prompt::build_system_prompt;

/// Result of executing one `run_code` JavaScript snippet in the host's sandbox
/// (Cloudflare `env.LOADER` V8 isolate in `cell/`, or a mock/VM in host tests).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CodeOutput {
    pub ok: bool,
    pub text: String,
    pub rpc_calls: usize,
}

impl CodeOutput {
    pub fn ok(text: impl Into<String>, rpc_calls: usize) -> Self {
        Self {
            ok: true,
            text: text.into(),
            rpc_calls,
        }
    }

    pub fn err(text: impl Into<String>, rpc_calls: usize) -> Self {
        Self {
            ok: false,
            text: text.into(),
            rpc_calls,
        }
    }
}

/// Host codemode executor (`env.LOADER` in Cloudflare Workers).
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
pub trait CodeRunner: MaybeSend + MaybeSync {
    async fn run_code(&self, code: &str) -> CodeOutput;
}

/// Live streaming draft sink (Fragment maps this to `PUT .../channels/chat/draft`).
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
pub trait DraftSink: MaybeSend + MaybeSync {
    async fn on_draft(&self, accumulated_text: &str);
    async fn on_tool_step(&self, summary: &str);
}

pub struct NoopDraftSink;

#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
impl DraftSink for NoopDraftSink {
    async fn on_draft(&self, _accumulated_text: &str) {}
    async fn on_tool_step(&self, _summary: &str) {}
}

/// Optional mid-turn steer source (drains user messages queued while the turn runs).
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
pub trait SteerSource: MaybeSend + MaybeSync {
    async fn take_pending(&self) -> Result<Vec<String>>;
}

pub struct NoSteers;

#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
impl SteerSource for NoSteers {
    async fn take_pending(&self) -> Result<Vec<String>> {
        Ok(Vec::new())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TurnConfig {
    pub model_id: String,
    pub max_tokens: Option<i32>,
    pub max_model_calls: usize,
    pub max_tool_result_bytes: usize,
}

impl Default for TurnConfig {
    fn default() -> Self {
        Self {
            model_id: "@cf/zai-org/glm-5.3".to_owned(),
            max_tokens: Some(4096),
            max_model_calls: 6,
            max_tool_result_bytes: 12_000,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TurnResult {
    pub answer: String,
    pub model_calls: usize,
    pub tool_calls: usize,
    pub stream_chunks: usize,
    pub stopped: bool,
    pub bounded: bool,
}

#[derive(Clone)]
struct AgentSession {
    id: String,
    conversation: Conversation,
}

impl MachineSession for AgentSession {
    fn id(&self) -> &str {
        &self.id
    }

    fn conversation(&self) -> Option<&Conversation> {
        Some(&self.conversation)
    }
}

enum AgentEffect {
    Message(Message),
    Usage(#[allow(dead_code)] Box<ProviderUsage>),
}

impl From<Message> for AgentEffect {
    fn from(m: Message) -> Self {
        AgentEffect::Message(m)
    }
}

impl MachineEffect for AgentEffect {
    fn ensure_message_ids(&mut self) {
        if let AgentEffect::Message(message) = self {
            if message.id.is_none() {
                *message = std::mem::replace(message, Message::user()).with_generated_id_if_missing();
            }
        }
    }
}

impl InferenceEffect for AgentEffect {
    fn record_usage(usage: ProviderUsage) -> Self {
        AgentEffect::Usage(Box::new(usage))
    }
}

struct TurnRuntime {
    conversation: Mutex<Conversation>,
    model_calls: AtomicUsize,
}

impl TurnRuntime {
    fn new(initial: Conversation) -> Self {
        Self {
            conversation: Mutex::new(initial),
            model_calls: AtomicUsize::new(0),
        }
    }

    fn final_answer(&self) -> String {
        let guard = self.conversation.lock().unwrap();
        guard
            .messages()
            .iter()
            .rev()
            .find(|m| m.role == Role::Assistant && !m.as_concat_text().trim().is_empty())
            .map(|m| m.as_concat_text().trim().to_owned())
            .unwrap_or_default()
    }

    fn push_nudge(&self, text: &str) {
        let mut guard = self.conversation.lock().unwrap();
        guard.push(
            Message::user()
                .with_id("empty-reply-nudge")
                .with_text(text),
        );
    }
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
impl SessionLoader<AgentSession> for TurnRuntime {
    async fn load(&self, session_id: &str) -> Result<AgentSession> {
        let conv = self.conversation.lock().unwrap().clone();
        Ok(AgentSession {
            id: session_id.to_owned(),
            conversation: conv,
        })
    }
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
impl EffectHandler<AgentSession, AgentEffect> for TurnRuntime {
    async fn apply_effects(
        &self,
        _session: &AgentSession,
        effects: &mut [AgentEffect],
        _emit: &Emitter,
    ) -> Result<()> {
        let mut conv = self.conversation.lock().unwrap();
        let mut saw_assistant = false;
        for effect in effects {
            if let AgentEffect::Message(msg) = effect {
                if msg.role == Role::Assistant {
                    saw_assistant = true;
                }
                conv.push(msg.clone());
            }
        }
        if saw_assistant {
            self.model_calls.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }
}

struct SystemPromptOp(String);

#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
impl Operation<AgentSession, AgentEffect> for SystemPromptOp {
    fn name(&self) -> &'static str {
        "system_prompt"
    }

    async fn prompt_parts(
        &self,
        _session: &AgentSession,
        _conversation: &Conversation,
    ) -> Result<Vec<(String, String)>> {
        Ok(vec![("system".to_owned(), self.0.clone())])
    }
}

struct SteerOp(Arc<dyn SteerSource>);

#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
impl Operation<AgentSession, AgentEffect> for SteerOp {
    fn name(&self) -> &'static str {
        "steer"
    }

    async fn run(
        &self,
        _session: &AgentSession,
        conversation: &Conversation,
        emit: &Emitter,
    ) -> Result<OperationResult<AgentEffect>> {
        let messages = messages_since_kickoff(conversation)?;
        let would_infer = trailing_error(conversation).is_none()
            && matches!(
                last_effective_role(messages)?,
                EffectiveRole::User | EffectiveRole::Tool
            );
        if !would_infer {
            return not_applicable();
        }
        let pending = self.0.take_pending().await?;
        if pending.is_empty() {
            return not_applicable();
        }
        let effects: Vec<AgentEffect> = pending
            .into_iter()
            .map(|text| AgentEffect::from(emit.message(Message::user().with_text(text))))
            .collect();
        applied(effects)
    }
}

const LIMITS_OP: &str = "limits";

struct MaxCallsOp {
    runtime: Arc<TurnRuntime>,
    max_calls: usize,
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
impl Operation<AgentSession, AgentEffect> for MaxCallsOp {
    fn name(&self) -> &'static str {
        LIMITS_OP
    }

    async fn run(
        &self,
        _session: &AgentSession,
        conversation: &Conversation,
        emit: &Emitter,
    ) -> Result<OperationResult<AgentEffect>> {
        let messages = messages_since_kickoff(conversation)?;
        let would_infer = trailing_error(conversation).is_none()
            && matches!(
                last_effective_role(messages)?,
                EffectiveRole::User | EffectiveRole::Tool
            );
        if !would_infer {
            return not_applicable();
        }
        if self.runtime.model_calls.load(Ordering::SeqCst) >= self.max_calls {
            let msg = emit.message(Message::assistant().with_text(format!(
                "I stopped after reaching the turn limit of {} model calls.",
                self.max_calls
            )));
            return yielded_with([AgentEffect::from(msg)]);
        }
        not_applicable()
    }
}

struct UnknownToolsOp;

#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
impl Operation<AgentSession, AgentEffect> for UnknownToolsOp {
    fn name(&self) -> &'static str {
        "unknown_tools"
    }

    async fn run(
        &self,
        _session: &AgentSession,
        conversation: &Conversation,
        emit: &Emitter,
    ) -> Result<OperationResult<AgentEffect>> {
        let turn = messages_since_kickoff(conversation)?;
        let answered: HashSet<&str> = turn.iter().flat_map(Message::get_tool_response_ids).collect();
        let mut response = Message::user();
        for req in turn
            .iter()
            .flat_map(|m| &m.content)
            .filter_map(MessageContent::as_tool_request)
            .filter(|r| !r.was_executed_externally() && !answered.contains(r.id.as_str()))
        {
            let name = req
                .tool_call
                .as_ref()
                .map(|c| c.name.to_string())
                .unwrap_or_default();
            response.add_tool_response_with_metadata(
                req.id.clone(),
                Ok(CallToolResult::error(vec![ContentBlock::text(format!(
                    "Unknown tool {name:?}. Only `run_code` exists; call SDK namespaces inside `run_code`."
                ))])),
                req.metadata.as_ref(),
            );
        }
        if response.get_tool_response_ids().is_empty() {
            return not_applicable();
        }
        applied([AgentEffect::from(emit.message(response))])
    }
}

struct RunCodeProvider {
    runner: Arc<dyn CodeRunner>,
    drafts: Arc<dyn DraftSink>,
    max_result_bytes: usize,
    tool_calls: Arc<AtomicUsize>,
}

impl RunCodeProvider {
    fn definition() -> Tool {
        let schema: JsonObject = serde_json::from_value(json!({
            "type": "object",
            "properties": {
                "code": {
                    "type": "string",
                    "description": "Async JavaScript body using the Finite Agent SDK (web, browser, brain, todo, fragments, gmail, calendar, linear, memory, api, help). Return a concise JSON-serializable result."
                }
            },
            "required": ["code"]
        }))
        .expect("valid tool schema");
        Tool::new(
            "run_code".to_owned(),
            "Run isolated async JavaScript with the Finite Agent SDK to query personal tools, memory, web search, or browser sessions.".to_owned(),
            Arc::new(schema),
        )
    }
}

fn clip_result(mut text: String, max_bytes: usize) -> String {
    if text.len() > max_bytes {
        let mut cut = max_bytes.saturating_sub(40);
        while cut > 0 && !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push_str("\n...[truncated; project smaller fields in JS]");
    }
    text
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
impl ToolProvider<AgentSession> for RunCodeProvider {
    async fn tools(&self, _session: &AgentSession) -> Result<Vec<Tool>> {
        Ok(vec![Self::definition()])
    }

    async fn call(
        &self,
        _session: &AgentSession,
        _request_id: &str,
        call: CallToolRequestParams,
        _emit: &Emitter,
    ) -> Result<CallToolResult, ErrorData> {
        if call.name != "run_code" {
            return Err(ErrorData::invalid_params(
                format!("unknown tool {}", call.name),
                None,
            ));
        }
        self.tool_calls.fetch_add(1, Ordering::SeqCst);
        let args = call.arguments.unwrap_or_default();
        let code = args
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let first_line = code
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("run_code")
            .trim();
        self.drafts
            .on_tool_step(&format!("Running code: {}", crate::memory::clip_utf8(first_line, 80)))
            .await;

        let out = self.runner.run_code(&code).await;
        let text = clip_result(out.text, self.max_result_bytes);
        if out.ok {
            Ok(CallToolResult::success(vec![ContentBlock::text(text)]))
        } else {
            Ok(CallToolResult::error(vec![ContentBlock::text(text)]))
        }
    }
}

pub struct TurnInput<'a> {
    pub scope: &'a AccessScope,
    pub chat_id: &'a str,
    pub chat_title: &'a str,
    pub now_iso: &'a str,
    pub user_message: &'a str,
}

/// Drive one complete Finite Agent turn using `oi-kit`'s `StateMachine`.
///
/// Streams incremental draft deltas through `drafts` as SSE chunks arrive,
/// drains mid-turn `steers`, respects `cancel`, and retries once if a provider
/// returns an empty assistant message immediately after a tool call.
#[allow(clippy::too_many_arguments)]
pub async fn run_turn(
    input: TurnInput<'_>,
    config: &TurnConfig,
    memory: Arc<MemoryEngine>,
    provider: Arc<dyn Provider>,
    code_runner: Arc<dyn CodeRunner>,
    drafts: Arc<dyn DraftSink>,
    steers: Arc<dyn SteerSource>,
    cancel: CancellationToken,
) -> Result<TurnResult> {
    let (stable_mem, dynamic_ctx) = memory.render_prompt_blocks(
        input.scope,
        input.chat_id,
        input.chat_title,
        input.now_iso,
    )?;
    let system_prompt = build_system_prompt(input.scope, &stable_mem);
    let user_text = format!("{dynamic_ctx}\n\n{}", input.user_message);

    let initial_conv = Conversation::new_unvalidated([Message::user()
        .with_id("turn-user-0")
        .with_text(user_text)]);
    let runtime = Arc::new(TurnRuntime::new(initial_conv));
    let tool_calls = Arc::new(AtomicUsize::new(0));

    let tool_provider = Arc::new(RunCodeProvider {
        runner: code_runner,
        drafts: drafts.clone(),
        max_result_bytes: config.max_tool_result_bytes,
        tool_calls: tool_calls.clone(),
    });

    let mut model_config = ModelConfig::new(&config.model_id);
    model_config.max_tokens = config.max_tokens;

    let operations: Vec<Arc<dyn Operation<AgentSession, AgentEffect>>> = vec![
        Arc::new(SystemPromptOp(system_prompt)),
        Arc::new(SteerOp(steers)),
        Arc::new(MaxCallsOp {
            runtime: runtime.clone(),
            max_calls: config.max_model_calls,
        }),
        Arc::new(ToolOperation::<AgentSession>::new().with_provider(tool_provider)),
        Arc::new(UnknownToolsOp),
    ];
    let inference = InferenceRunner::<AgentSession, AgentEffect>::new(provider, model_config);
    let machine = StateMachine::new(
        operations
            .into_iter()
            .map(Step::Operation)
            .chain(std::iter::once(Step::Inference(Arc::new(inference))))
            .collect(),
        cancel.clone(),
    );

    let session_id = "finite-turn";
    let mut stream_chunks = 0usize;
    let mut stopped = false;
    let mut bounded = false;
    let mut retried_empty = false;

    for pass in 0..40 {
        let session = runtime.load(session_id).await?;
        let (step_tx, mut step_rx) = mpsc::unbounded_channel::<AgentEvent>();
        let step_emit = Emitter::new(step_tx, cancel.clone());
        let drafts_ref = drafts.clone();

        // Drive `machine.step` and the draft-streaming drain concurrently on
        // the same task via `futures::future::join` so live draft deltas fire
        // in real time on single-threaded `wasm32` without `tokio::spawn`.
        let step_fut = async {
            let res = machine.step(&session, &step_emit).await;
            drop(step_emit);
            res
        };
        let drain_fut = async {
            let mut acc = String::new();
            let mut chunks = 0usize;
            while let Some(ev) = step_rx.recv().await {
                if let AgentEvent::Message(msg) = ev {
                    if msg.role == Role::Assistant {
                        let delta = msg.as_concat_text();
                        if !delta.is_empty() {
                            chunks += 1;
                            acc.push_str(&delta);
                            drafts_ref.on_draft(&acc).await;
                        }
                    }
                }
            }
            chunks
        };

        let (step_res, step_chunks) = futures::future::join(step_fut, drain_fut).await;
        stream_chunks += step_chunks;
        let mut step = step_res?;

        let (apply_tx, _apply_rx) = mpsc::unbounded_channel::<AgentEvent>();
        let apply_emit = Emitter::new(apply_tx, cancel.clone());
        machine
            .apply(runtime.as_ref(), &session, &mut step.effects, &apply_emit)
            .await?;

        match step.status {
            RunStatus::Continuing => {
                if pass == 39 {
                    bail!("turn exceeded 40 state-machine passes");
                }
            }
            RunStatus::Yielded => {
                if step.applied_step == Some(LIMITS_OP) {
                    bounded = true;
                    break;
                }
                // Spike 1 guardrail: if the model yielded an empty answer after
                // executing a tool, nudge it once rather than returning blank.
                if runtime.final_answer().is_empty()
                    && tool_calls.load(Ordering::SeqCst) > 0
                    && !retried_empty
                {
                    retried_empty = true;
                    runtime.push_nudge(
                        "Your previous reply after the tool output was empty. Please summarize the tool results and answer the user's question directly.",
                    );
                    continue;
                }
                break;
            }
            RunStatus::Cancelled => {
                stopped = true;
                break;
            }
        }
    }

    Ok(TurnResult {
        answer: runtime.final_answer(),
        model_calls: runtime.model_calls.load(Ordering::SeqCst),
        tool_calls: tool_calls.load(Ordering::SeqCst),
        stream_chunks,
        stopped,
        bounded,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::HybridConfig;
    use crate::provider::{ProviderDialect, SseLineStream, StreamTransport, StreamingOpenAiProvider, ThinkingEffort};
    use crate::sql::test_sqlite::TestSql;
    use futures::stream;
    use std::collections::VecDeque;

    struct FakeTransport {
        responses: Mutex<VecDeque<Vec<String>>>,
    }

    #[async_trait]
    impl StreamTransport for FakeTransport {
        async fn open_stream(&self, _request: Value) -> Result<SseLineStream, oi_kit_provider_types::errors::ProviderError> {
            let lines = self
                .responses
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_default();
            Ok(Box::pin(stream::iter(lines.into_iter().map(Ok))))
        }
    }

    struct FakeCodeRunner;

    #[async_trait]
    impl CodeRunner for FakeCodeRunner {
        async fn run_code(&self, _code: &str) -> CodeOutput {
            CodeOutput::ok(r#"{"price":"$29/mo","uptime":"99.98%"}"#, 1)
        }
    }

    struct RecordingDrafts(Mutex<Vec<String>>);

    #[async_trait]
    impl DraftSink for RecordingDrafts {
        async fn on_draft(&self, text: &str) {
            self.0.lock().unwrap().push(text.to_owned());
        }
        async fn on_tool_step(&self, _summary: &str) {}
    }

    #[tokio::test]
    async fn empty_reply_after_tool_retries_once_and_streams_drafts() {
        let sql = Arc::new(TestSql::in_memory().unwrap());
        let mem = Arc::new(MemoryEngine::new(sql, HybridConfig::default()));

        // Call 1: tool call run_code.
        // Call 2: empty assistant reply (simulates the Spike 1 Workers AI hiccup!).
        // Call 3: after automatic nudge, streams chunked final answer.
        let transport = Arc::new(FakeTransport {
            responses: Mutex::new(VecDeque::from(vec![
                vec![
                    r#"data: {"id":"c1","choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[{"index":0,"id":"tc1","type":"function","function":{"name":"run_code","arguments":"{\"code\":\"return 1;\"}"}}]},"finish_reason":"tool_calls"}]}"#.to_owned(),
                    "data: [DONE]".to_owned(),
                ],
                vec![
                    r#"data: {"id":"c2","choices":[{"index":0,"delta":{"role":"assistant","content":""},"finish_reason":"stop"}]}"#.to_owned(),
                    "data: [DONE]".to_owned(),
                ],
                vec![
                    r#"data: {"id":"c3","choices":[{"index":0,"delta":{"role":"assistant","content":"Pro is "},"finish_reason":null}]}"#.to_owned(),
                    r#"data: {"id":"c3","choices":[{"index":0,"delta":{"content":"$29/mo (99.98% uptime)."},"finish_reason":"stop"}]}"#.to_owned(),
                    "data: [DONE]".to_owned(),
                ],
            ])),
        });

        let provider = Arc::new(StreamingOpenAiProvider::new(
            "fake",
            ProviderDialect::WorkersAi,
            ThinkingEffort::Low,
            transport,
        ));
        let drafts = Arc::new(RecordingDrafts(Mutex::new(Vec::new())));

        let res = run_turn(
            TurnInput {
                scope: &AccessScope::OwnerAll,
                chat_id: "chat_1",
                chat_title: "Status",
                now_iso: "2026-12-04T12:00:00Z",
                user_message: "Check Pro plan price",
            },
            &TurnConfig::default(),
            mem,
            provider,
            Arc::new(FakeCodeRunner),
            drafts.clone(),
            Arc::new(NoSteers),
            CancellationToken::new(),
        )
        .await
        .unwrap();

        assert_eq!(res.tool_calls, 1);
        assert_eq!(res.model_calls, 3, "should have retried once after empty reply");
        assert!(res.answer.contains("$29/mo"), "answer: {}", res.answer);
        assert!(drafts.0.lock().unwrap().len() >= 2, "expected incremental drafts");
    }
}
