//! A turn of the agent, on `oi_kit_agent::machine::StateMachine` +
//! `InferenceRunner`: its system prompt, its memory's view, and the model's
//! reply streamed as it comes (`DraftSink`), bounded in model calls and
//! cancellable. A turn offers the model no tools: one the model asks for
//! anyway is answered as unknown, and the turn goes on.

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
use oi_kit_provider_types::base::Provider;
use oi_kit_provider_types::conversation::message::{Message, MessageContent};
use oi_kit_provider_types::conversation::token_usage::ProviderUsage;
use oi_kit_provider_types::conversation::{Conversation, EffectiveRole};
use oi_kit_provider_types::maybe_send::{MaybeSend, MaybeSync};
use oi_kit_provider_types::model::ModelConfig;
use rmcp::model::{CallToolResult, ContentBlock, Role};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::memory::{AccessScope, MemoryEngine};
use crate::prompt::build_system_prompt;

/// Where the reply's text so far goes as it streams (the host's draft).
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
pub trait DraftSink: MaybeSend + MaybeSync {
    async fn on_draft(&self, accumulated_text: &str);
}

pub struct NoopDraftSink;

#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
impl DraftSink for NoopDraftSink {
    async fn on_draft(&self, _accumulated_text: &str) {}
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TurnConfig {
    /// The model the host's route knows it by.
    pub model_id: String,
    pub max_tokens: Option<i32>,
    /// Model calls one turn may make (an unknown tool's answer costs one).
    pub max_model_calls: usize,
}

impl TurnConfig {
    pub fn new(model_id: impl Into<String>) -> Self {
        Self { model_id: model_id.into(), max_tokens: Some(4096), max_model_calls: 4 }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TurnResult {
    pub answer: String,
    pub model_calls: usize,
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

/// A tool the model asked for, though the turn offered none: answered as
/// unknown, so the model answers in words.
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
                    "There is no tool {name:?}: no tools exist here. Answer in words."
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

pub struct TurnInput<'a> {
    /// The agent's own words, as its host gives them: who it is and the
    /// place's rules (the system prompt's stable start).
    pub system: &'a str,
    pub scope: &'a AccessScope,
    pub chat_id: &'a str,
    pub chat_title: &'a str,
    pub now_iso: &'a str,
    pub user_message: &'a str,
}

/// Drives one turn with `oi-kit`'s `StateMachine`: the reply's text so far
/// goes to `drafts` as it streams, and `cancel` stops it.
pub async fn run_turn(
    input: TurnInput<'_>,
    config: &TurnConfig,
    memory: Arc<MemoryEngine>,
    provider: Arc<dyn Provider>,
    drafts: Arc<dyn DraftSink>,
    cancel: CancellationToken,
) -> Result<TurnResult> {
    let (stable_mem, dynamic_ctx) = memory.render_prompt_blocks(
        input.scope,
        input.chat_id,
        input.chat_title,
        input.now_iso,
    )?;
    let system_prompt = build_system_prompt(input.system, &stable_mem);
    let user_text = format!("{dynamic_ctx}\n\n{}", input.user_message);

    let initial_conv = Conversation::new_unvalidated([Message::user()
        .with_id("turn-user-0")
        .with_text(user_text)]);
    let runtime = Arc::new(TurnRuntime::new(initial_conv));

    let mut model_config = ModelConfig::new(&config.model_id);
    model_config.max_tokens = config.max_tokens;

    let operations: Vec<Arc<dyn Operation<AgentSession, AgentEffect>>> = vec![
        Arc::new(SystemPromptOp(system_prompt)),
        Arc::new(MaxCallsOp {
            runtime: runtime.clone(),
            max_calls: config.max_model_calls,
        }),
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

    // each pass is one step of the machine; a turn of words takes one or two
    const PASSES_MAX: usize = 16;
    for pass in 0..PASSES_MAX {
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
                if pass == PASSES_MAX - 1 {
                    bail!("turn exceeded {PASSES_MAX} state-machine passes");
                }
            }
            RunStatus::Yielded => {
                bounded = step.applied_step == Some(LIMITS_OP);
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
    use serde_json::Value;
    use std::collections::VecDeque;

    /// The model's streams, one per call, and the requests it was sent.
    struct FakeTransport {
        responses: Mutex<VecDeque<Vec<String>>>,
        requests: Mutex<Vec<Value>>,
    }

    #[async_trait]
    impl StreamTransport for FakeTransport {
        async fn open_stream(&self, request: Value) -> Result<SseLineStream, oi_kit_provider_types::errors::ProviderError> {
            self.requests.lock().unwrap().push(request);
            let lines = self
                .responses
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_default();
            Ok(Box::pin(stream::iter(lines.into_iter().map(Ok))))
        }
    }

    struct RecordingDrafts(Mutex<Vec<String>>);

    #[async_trait]
    impl DraftSink for RecordingDrafts {
        async fn on_draft(&self, text: &str) {
            self.0.lock().unwrap().push(text.to_owned());
        }
    }

    fn line(id: &str, delta: &str, finish: &str) -> String {
        format!(r#"data: {{"id":"{id}","choices":[{{"index":0,"delta":{delta},"finish_reason":{finish}}}]}}"#)
    }

    async fn turn(responses: Vec<Vec<String>>, config: &TurnConfig) -> (TurnResult, Arc<FakeTransport>, Vec<String>) {
        let sql = Arc::new(TestSql::in_memory().unwrap());
        let mem = Arc::new(MemoryEngine::new(sql, HybridConfig::default()));
        let transport = Arc::new(FakeTransport { responses: Mutex::new(VecDeque::from(responses)), requests: Mutex::new(Vec::new()) });
        let provider = Arc::new(StreamingOpenAiProvider::new("fake", ProviderDialect::WorkersAi, ThinkingEffort::Low, transport.clone()));
        let drafts = Arc::new(RecordingDrafts(Mutex::new(Vec::new())));
        let res = run_turn(
            TurnInput {
                system: "You are Juniper, an agent on Fragment.",
                scope: &AccessScope::OwnerAll,
                chat_id: "chat_1",
                chat_title: "Status",
                now_iso: "2026-12-09T12:00:00Z",
                user_message: "What is the Pro plan's price?",
            },
            config,
            mem,
            provider,
            drafts.clone(),
            CancellationToken::new(),
        )
        .await
        .unwrap();
        let drafts = drafts.0.lock().unwrap().clone();
        (res, transport, drafts)
    }

    /// Goal: a turn of words is one model call, its system prompt the
    /// agent's own words, offered no tools, its reply streamed as drafts.
    #[tokio::test]
    async fn a_reply_streams_as_drafts_in_one_call_with_no_tools() {
        let (res, transport, drafts) = turn(
            vec![vec![
                line("c1", r#"{"role":"assistant","content":"Pro is "}"#, "null"),
                line("c1", r#"{"content":"$29/mo."}"#, r#""stop""#),
                "data: [DONE]".to_owned(),
            ]],
            &TurnConfig::new("medium"),
        )
        .await;
        assert_eq!(res.answer, "Pro is $29/mo.");
        assert_eq!((res.model_calls, res.stopped, res.bounded), (1, false, false));
        assert_eq!(drafts, ["Pro is ", "Pro is $29/mo."], "each chunk's text so far");
        let requests = transport.requests.lock().unwrap();
        let sent = &requests[0];
        assert_eq!(sent["model"], "medium");
        assert!(sent.get("tools").is_none_or(|t| t.as_array().is_some_and(|t| t.is_empty())), "no tools offered: {sent}");
        let system = sent["messages"][0]["content"].as_str().unwrap_or_default();
        assert!(system.starts_with("You are Juniper, an agent on Fragment."), "{sent}");
    }

    /// Goal: a tool the model asks for though none exists is answered as
    /// unknown, and the model's next call answers in words.
    #[tokio::test]
    async fn an_unknown_tool_is_refused_and_the_turn_goes_on() {
        let (res, _, _) = turn(
            vec![
                vec![
                    line("c1", r#"{"role":"assistant","tool_calls":[{"index":0,"id":"tc1","type":"function","function":{"name":"run_code","arguments":"{}"}}]}"#, r#""tool_calls""#),
                    "data: [DONE]".to_owned(),
                ],
                vec![line("c2", r#"{"role":"assistant","content":"I can only answer in words."}"#, r#""stop""#), "data: [DONE]".to_owned()],
            ],
            &TurnConfig::new("medium"),
        )
        .await;
        assert_eq!(res.answer, "I can only answer in words.");
        assert_eq!(res.model_calls, 2);
    }

    /// Goal: a model that keeps asking for tools is bounded by the turn's
    /// model calls, and the turn says so.
    #[tokio::test]
    async fn a_turn_is_bounded_in_model_calls() {
        let ask = |n: u32| vec![
            line("c", &format!(r#"{{"role":"assistant","tool_calls":[{{"index":0,"id":"tc{n}","type":"function","function":{{"name":"x","arguments":"{{}}"}}}}]}}"#), r#""tool_calls""#),
            "data: [DONE]".to_owned(),
        ];
        let config = TurnConfig { max_model_calls: 2, ..TurnConfig::new("medium") };
        let (res, transport, _) = turn(vec![ask(1), ask(2), ask(3)], &config).await;
        assert!(res.bounded, "{res:?}");
        assert_eq!(transport.requests.lock().unwrap().len(), 2, "no call past the bound");
        assert!(res.answer.contains("turn limit of 2"), "{}", res.answer);
    }
}
