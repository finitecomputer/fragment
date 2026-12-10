//! A turn of the agent, on `oi_kit_agent::machine::StateMachine` +
//! `InferenceRunner`: its system prompt, its memory's view, and the model's
//! reply streamed as it comes (`DraftSink`), bounded in model calls and
//! cancellable. Its tools are its host's (`tools::ToolProvider`), run by
//! oi-kit's `ToolOperation` within the turn's bounds (`ToolLimits`); one the
//! model names that the turn does not offer is answered as unknown by the
//! `InferenceRunner`, and the turn goes on. A turn offered none sends what
//! it did before tools.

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
use oi_kit_agent::tool::ToolOperation;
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
use crate::tools::{BoundedTools, ToolLimits, ToolProvider};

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
    /// Model calls a turn offered no tools may make (an unknown tool's
    /// answer costs one).
    pub max_model_calls: usize,
    /// The bounds on a turn offered tools, its model calls among them.
    #[serde(default)]
    pub tools: ToolLimits,
}

impl TurnConfig {
    pub fn new(model_id: impl Into<String>) -> Self {
        Self { model_id: model_id.into(), max_tokens: Some(4096), max_model_calls: 4, tools: ToolLimits::default() }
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

/// oi-kit's `ToolOperation`, which runs nothing after a model answer that
/// broke (an error after its calls): the turn ends on the error, as one
/// with no tools does.
struct ToolsOp(ToolOperation<AgentSession>);

#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
impl Operation<AgentSession, AgentEffect> for ToolsOp {
    fn name(&self) -> &'static str {
        Operation::<AgentSession, AgentEffect>::name(&self.0)
    }

    async fn finalize_cancellation(&self, session: &AgentSession, conversation: &Conversation, emit: &Emitter) -> Vec<AgentEffect> {
        self.0.finalize_cancellation(session, conversation, emit).await
    }

    async fn inference_tools(&self, session: &AgentSession) -> Result<Vec<rmcp::model::Tool>> {
        Operation::<AgentSession, AgentEffect>::inference_tools(&self.0, session).await
    }

    async fn run(&self, session: &AgentSession, conversation: &Conversation, emit: &Emitter) -> Result<OperationResult<AgentEffect>> {
        if trailing_error(conversation).is_some() {
            return not_applicable();
        }
        self.0.run(session, conversation, emit).await
    }
}

/// A turn offered no tools: a call the model sent malformed, which the
/// `InferenceRunner` leaves (it answers a name not offered), answered as
/// unknown so the model answers in words. Offered tools, `ToolOperation`
/// answers it in its place.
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
/// goes to `drafts` as it streams, `tools` are what the model may call,
/// and `cancel` stops it.
pub async fn run_turn(
    input: TurnInput<'_>,
    config: &TurnConfig,
    memory: Arc<MemoryEngine>,
    provider: Arc<dyn Provider>,
    tools: Arc<dyn ToolProvider>,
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

    // a stop while the host lists its tools ends the turn before it
    // starts, whatever the listing came to
    let listing = std::pin::pin!(BoundedTools::offered(tools, config.tools));
    let stop = std::pin::pin!(cancel.cancelled());
    let listed = futures::future::select(listing, stop).await;
    if cancel.is_cancelled() {
        return Ok(TurnResult { answer: String::new(), model_calls: 0, stream_chunks: 0, stopped: true, bounded: false });
    }
    let offered = match listed {
        futures::future::Either::Left((offered, _)) => offered?,
        futures::future::Either::Right(_) => unreachable!("not cancelled"),
    };
    let (max_calls, passes_max) = match offered {
        // each pass is one step of the machine: a model call, or its tool
        // calls' answers, so two a model call and a few to end on
        Some(_) => (config.tools.model_calls, 2 * config.tools.model_calls + 8),
        // as before tools: a turn of words takes one or two
        None => (config.max_model_calls, 16),
    };
    let mut operations: Vec<Arc<dyn Operation<AgentSession, AgentEffect>>> = vec![
        Arc::new(SystemPromptOp(system_prompt)),
        Arc::new(MaxCallsOp {
            runtime: runtime.clone(),
            max_calls,
        }),
    ];
    match offered {
        Some(offered) => operations.push(Arc::new(ToolsOp(ToolOperation::new().with_provider(Arc::new(offered))))),
        None => operations.push(Arc::new(UnknownToolsOp)),
    }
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

    for pass in 0..passes_max {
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
                if pass == passes_max - 1 {
                    bail!("turn exceeded {passes_max} state-machine passes");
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
    use crate::tools::{NoTools, ToolSpec};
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
        turn_with(responses, config, Arc::new(NoTools), CancellationToken::new()).await.unwrap()
    }

    async fn turn_with(responses: Vec<Vec<String>>, config: &TurnConfig, tools: Arc<dyn ToolProvider>, cancel: CancellationToken) -> Result<(TurnResult, Arc<FakeTransport>, Vec<String>)> {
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
            tools,
            drafts.clone(),
            cancel,
        )
        .await?;
        let drafts = drafts.0.lock().unwrap().clone();
        Ok((res, transport, drafts))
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

    /// Every request four toolless turns send, in order (words, an unknown
    /// tool, a malformed call, the bound): what a turn offered no tools sends
    /// the model, pinned byte for byte.
    async fn toolless_requests() -> Vec<Value> {
        let words = vec![vec![
            line("c1", r#"{"role":"assistant","content":"Pro is "}"#, "null"),
            line("c1", r#"{"content":"$29/mo."}"#, r#""stop""#),
            "data: [DONE]".to_owned(),
        ]];
        let unknown = vec![
            vec![
                line("c1", r#"{"role":"assistant","tool_calls":[{"index":0,"id":"tc1","type":"function","function":{"name":"run_code","arguments":"{}"}}]}"#, r#""tool_calls""#),
                "data: [DONE]".to_owned(),
            ],
            vec![line("c2", r#"{"role":"assistant","content":"I can only answer in words."}"#, r#""stop""#), "data: [DONE]".to_owned()],
        ];
        let malformed = vec![
            vec![
                line("c1", r#"{"role":"assistant","tool_calls":[{"index":0,"id":"tc1","type":"function","function":{"name":"run_code","arguments":"{not json"}}]}"#, r#""tool_calls""#),
                "data: [DONE]".to_owned(),
            ],
            vec![line("c2", r#"{"role":"assistant","content":"In words, then."}"#, r#""stop""#), "data: [DONE]".to_owned()],
        ];
        let ask = |n: u32| vec![
            line("c", &format!(r#"{{"role":"assistant","tool_calls":[{{"index":0,"id":"tc{n}","type":"function","function":{{"name":"x","arguments":"{{}}"}}}}]}}"#), r#""tool_calls""#),
            "data: [DONE]".to_owned(),
        ];
        let mut all = vec![];
        for (responses, config) in [
            (words, TurnConfig::new("medium")),
            (unknown, TurnConfig::new("medium")),
            (malformed, TurnConfig::new("medium")),
            (vec![ask(1), ask(2), ask(3), ask(4), ask(5)], TurnConfig::new("medium")),
        ] {
            let (_, transport, _) = turn(responses, &config).await;
            all.extend(transport.requests.lock().unwrap().iter().cloned());
        }
        all
    }

    /// Goal: a turn offered no tools sends the model exactly what it sent
    /// before tools existed (the fixture was written from that code), its
    /// answers to an unknown tool and a malformed call and its bound of 4
    /// model calls included.
    #[tokio::test]
    async fn a_turn_with_no_tools_sends_what_it_always_sent() {
        let sent = toolless_requests().await;
        if std::env::var_os("FINITE_AGENT_WRITE_GOLDEN").is_some() {
            std::fs::write(GOLDEN_PATH, serde_json::to_string_pretty(&sent).unwrap() + "\n").unwrap();
        }
        let golden: Value = serde_json::from_str(include_str!("../tests/golden/toolless_requests.json")).unwrap();
        assert_eq!(Value::Array(sent), golden);
    }

    /// Relative to the package's folder, where cargo runs its tests.
    const GOLDEN_PATH: &str = "tests/golden/toolless_requests.json";

    /// The host's tools in a test: `search`, answering `answer`, its calls
    /// kept. With `stop`, a call stops the turn and never answers.
    struct Notes {
        names: Vec<&'static str>,
        answer: String,
        calls: Mutex<Vec<(String, Value)>>,
        stop: Option<CancellationToken>,
    }

    impl Notes {
        fn answering(answer: &str) -> Arc<Notes> {
            Arc::new(Notes { names: vec!["search"], answer: answer.to_owned(), calls: Mutex::new(vec![]), stop: None })
        }
    }

    #[async_trait]
    impl ToolProvider for Notes {
        async fn tools(&self) -> Result<Vec<ToolSpec>> {
            let schema = serde_json::json!({ "type": "object", "properties": { "query": { "type": "string" } }, "required": ["query"] });
            Ok(self.names.iter().map(|n| ToolSpec { name: (*n).to_owned(), description: "Search the owner's notes.".to_owned(), input_schema: schema.as_object().unwrap().clone() }).collect())
        }

        async fn call(&self, name: &str, arguments: serde_json::Map<String, Value>) -> Result<String, String> {
            self.calls.lock().unwrap().push((name.to_owned(), Value::Object(arguments)));
            if let Some(stop) = &self.stop {
                stop.cancel();
                futures::future::pending::<()>().await;
            }
            Ok(self.answer.clone())
        }
    }

    /// One model call asking for these tools: (id, name, arguments).
    fn asks(calls: &[(&str, &str, &str)]) -> Vec<String> {
        let calls: Vec<Value> = calls
            .iter()
            .enumerate()
            .map(|(i, (id, name, args))| serde_json::json!({ "index": i, "id": id, "type": "function", "function": { "name": name, "arguments": args } }))
            .collect();
        vec![line("c", &serde_json::json!({ "role": "assistant", "tool_calls": calls }).to_string(), r#""tool_calls""#), "data: [DONE]".to_owned()]
    }

    fn says(text: &str) -> Vec<String> {
        vec![line("w", &serde_json::json!({ "role": "assistant", "content": text }).to_string(), r#""stop""#), "data: [DONE]".to_owned()]
    }

    /// The tool messages the model was sent in call `n`, by their call's id.
    fn tool_answers(transport: &FakeTransport, n: usize) -> Vec<(String, String)> {
        let requests = transport.requests.lock().unwrap();
        requests[n]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["role"] == "tool")
            .map(|m| (m["tool_call_id"].as_str().unwrap_or_default().to_owned(), m["content"].as_str().unwrap_or_default().to_owned()))
            .collect()
    }

    /// Goal: a tool the turn offers is offered the model with its schema,
    /// called with the model's arguments, and its answer read by the
    /// model's next call, which answers in words.
    #[tokio::test]
    async fn a_tool_the_turn_offers_is_called_and_its_answer_read() {
        let notes = Notes::answering("n-3: Bees: spring inspection");
        let responses = vec![asks(&[("tc1", "search", r#"{"query":"bees"}"#)]), says("You have one bee note.")];
        let (res, transport, _) = turn_with(responses, &TurnConfig::new("medium"), notes.clone(), CancellationToken::new()).await.unwrap();
        assert_eq!(res.answer, "You have one bee note.");
        assert_eq!((res.model_calls, res.stopped, res.bounded), (2, false, false));
        assert_eq!(*notes.calls.lock().unwrap(), [("search".to_owned(), serde_json::json!({ "query": "bees" }))]);
        let offered = transport.requests.lock().unwrap()[0]["tools"].clone();
        assert_eq!(offered[0]["function"]["name"], "search", "{offered}");
        assert_eq!(offered[0]["function"]["parameters"]["required"], serde_json::json!(["query"]), "{offered}");
        assert_eq!(tool_answers(&transport, 1), [("tc1".to_owned(), "n-3: Bees: spring inspection".to_owned())]);
    }

    /// Goal: a turn's tool calls are bounded: one past the bound runs
    /// nothing and tells the model so, and the model still answers.
    #[tokio::test]
    async fn a_turn_is_bounded_in_tool_calls() {
        let notes = Notes::answering("found");
        let config = TurnConfig { tools: ToolLimits { calls: 2, ..ToolLimits::default() }, ..TurnConfig::new("medium") };
        let three = asks(&[("a", "search", r#"{"query":"1"}"#), ("b", "search", r#"{"query":"2"}"#), ("c", "search", r#"{"query":"3"}"#)]);
        let (res, transport, _) = turn_with(vec![three, says("Done.")], &config, notes.clone(), CancellationToken::new()).await.unwrap();
        assert_eq!(res.answer, "Done.");
        assert_eq!(notes.calls.lock().unwrap().len(), 2, "no call past the bound runs");
        let answers = tool_answers(&transport, 1);
        assert_eq!(answers.len(), 3, "every call is answered: {answers:?}");
        assert!(answers[2].1.contains("this turn has made its 2 tool calls"), "{answers:?}");
    }

    /// Goal: a result longer than the bound is cut, at a character's edge,
    /// before the model reads it, and says so.
    #[tokio::test]
    async fn a_long_result_is_cut_before_the_model_reads_it() {
        let notes = Notes::answering(&"x".repeat(100));
        let config = TurnConfig { tools: ToolLimits { result_bytes: 64, ..ToolLimits::default() }, ..TurnConfig::new("medium") };
        let (_, transport, _) = turn_with(vec![asks(&[("a", "search", "{}")]), says("ok")], &config, notes, CancellationToken::new()).await.unwrap();
        let read = tool_answers(&transport, 1)[0].1.clone();
        assert_eq!(read, format!("{}\n[cut: the first 30 of 100 bytes]", "x".repeat(30)));
        assert!(read.len() <= 64, "the note within the bound: {}", read.len());
    }

    /// Goal: a turn offered tools has its own bound on model calls (not a
    /// toolless turn's 4), and says it stopped there, even when each round
    /// asks for a tool it has and one it does not.
    #[tokio::test]
    async fn a_turn_with_tools_is_bounded_by_its_own_model_calls() {
        let config = TurnConfig { tools: ToolLimits { model_calls: 6, ..ToolLimits::default() }, ..TurnConfig::new("medium") };
        let rounds = (0..8).map(|n| asks(&[(&format!("t{n}"), "search", "{}"), (&format!("u{n}"), "run_code", "{}")])).collect();
        let (res, transport, _) = turn_with(rounds, &config, Notes::answering("again"), CancellationToken::new()).await.unwrap();
        assert!(res.bounded, "{res:?}");
        assert_eq!(transport.requests.lock().unwrap().len(), 6, "no call past the bound");
        assert!(res.answer.contains("turn limit of 6"), "{}", res.answer);
    }

    /// Goal: a tool the model asks for that the turn does not offer is
    /// answered as unknown beside the ones it does, and nothing runs for it.
    #[tokio::test]
    async fn a_tool_not_offered_is_answered_as_unknown() {
        let notes = Notes::answering("found");
        let responses = vec![asks(&[("a", "run_code", "{}"), ("b", "search", r#"{"query":"q"}"#)]), says("ok")];
        let (res, transport, _) = turn_with(responses, &TurnConfig::new("medium"), notes.clone(), CancellationToken::new()).await.unwrap();
        assert_eq!(res.answer, "ok");
        assert_eq!(notes.calls.lock().unwrap().len(), 1, "only the offered tool ran");
        let answers = tool_answers(&transport, 1);
        let unknown = answers.iter().find(|(id, _)| id == "a").map(|(_, t)| t.clone()).unwrap_or_default();
        assert!(unknown.contains("run_code") && unknown.contains("search"), "it names the tools there are: {answers:?}");
        assert!(answers.iter().any(|(id, t)| id == "b" && t == "found"), "{answers:?}");
    }

    /// Goal: a call the model sends malformed is answered with why, runs
    /// nothing, and the turn goes on.
    #[tokio::test]
    async fn a_malformed_call_is_answered_and_the_turn_goes_on() {
        let notes = Notes::answering("found");
        let (res, transport, _) = turn_with(vec![asks(&[("a", "search", "{not json")]), says("ok")], &TurnConfig::new("medium"), notes.clone(), CancellationToken::new()).await.unwrap();
        assert_eq!((res.answer.as_str(), res.model_calls), ("ok", 2));
        assert!(notes.calls.lock().unwrap().is_empty(), "nothing ran");
        let answers = tool_answers(&transport, 1);
        assert!(answers.len() == 1 && answers[0].0 == "a" && answers[0].1.contains("error"), "{answers:?}");
    }

    /// Goal: a stop while a tool runs stops the turn: the tool's answer is
    /// never waited for, and no model call follows.
    #[tokio::test]
    async fn a_stop_stops_a_slow_tool() {
        let stop = CancellationToken::new();
        let notes = Arc::new(Notes { names: vec!["search"], answer: String::new(), calls: Mutex::new(vec![]), stop: Some(stop.clone()) });
        let responses = vec![asks(&[("a", "search", "{}")]), says("never")];
        let (res, transport, _) = turn_with(responses, &TurnConfig::new("medium"), notes, stop).await.unwrap();
        assert!(res.stopped, "{res:?}");
        assert_eq!(transport.requests.lock().unwrap().len(), 1, "no model call after the stop");
    }

    /// Goal: a stop while one tool runs starts none of the others the
    /// model asked for in the same answer.
    #[tokio::test]
    async fn a_stop_starts_no_further_tool() {
        let stop = CancellationToken::new();
        let notes = Arc::new(Notes { names: vec!["search"], answer: String::new(), calls: Mutex::new(vec![]), stop: Some(stop.clone()) });
        let two = asks(&[("a", "search", r#"{"query":"1"}"#), ("b", "search", r#"{"query":"2"}"#)]);
        let (res, _, _) = turn_with(vec![two, says("never")], &TurnConfig::new("medium"), notes.clone(), stop).await.unwrap();
        assert!(res.stopped, "{res:?}");
        assert_eq!(notes.calls.lock().unwrap().len(), 1, "the second never started");
    }

    /// The host's tools, still being listed when the turn is stopped.
    struct Listing;

    #[async_trait]
    impl ToolProvider for Listing {
        async fn tools(&self) -> Result<Vec<ToolSpec>> {
            futures::future::pending::<()>().await;
            Ok(vec![])
        }

        async fn call(&self, _name: &str, _arguments: serde_json::Map<String, Value>) -> Result<String, String> {
            Ok(String::new())
        }
    }

    /// Goal: a stop while the host lists its tools stops the turn, with no
    /// model call.
    #[tokio::test]
    async fn a_stop_while_tools_are_listed_stops_the_turn() {
        let stop = CancellationToken::new();
        stop.cancel();
        let ran = tokio::time::timeout(std::time::Duration::from_secs(5), turn_with(vec![says("never")], &TurnConfig::new("medium"), Arc::new(Listing), stop)).await;
        let (res, transport, _) = ran.expect("the turn ends").unwrap();
        assert!(res.stopped, "{res:?}");
        assert!(transport.requests.lock().unwrap().is_empty(), "no model call");
    }

    /// The host's tools, failing to list as the turn is stopped.
    struct Failing(CancellationToken);

    #[async_trait]
    impl ToolProvider for Failing {
        async fn tools(&self) -> Result<Vec<ToolSpec>> {
            self.0.cancel();
            anyhow::bail!("the listing failed")
        }

        async fn call(&self, _name: &str, _arguments: serde_json::Map<String, Value>) -> Result<String, String> {
            Ok(String::new())
        }
    }

    /// Goal: a stop while the host lists its tools is a stop, even if the
    /// listing then fails.
    #[tokio::test]
    async fn a_stop_is_a_stop_whatever_the_listing_comes_to() {
        let stop = CancellationToken::new();
        let (res, transport, _) = turn_with(vec![says("never")], &TurnConfig::new("medium"), Arc::new(Failing(stop.clone())), stop).await.unwrap();
        assert!(res.stopped, "{res:?}");
        assert!(transport.requests.lock().unwrap().is_empty(), "no model call");
    }

    /// Goal: a model's answer that breaks after naming a tool runs no tool,
    /// and no model call follows: the turn ends on the error.
    #[tokio::test]
    async fn a_broken_answer_runs_no_tool() {
        let notes = Notes::answering("found");
        let mut broken = asks(&[("a", "search", r#"{"query":"q"}"#)]);
        broken.insert(1, r#"data: {"error":{"message":"upstream failed","type":"server_error"}}"#.to_owned());
        let ran = turn_with(vec![broken, says("never")], &TurnConfig::new("medium"), notes.clone(), CancellationToken::new()).await;
        let said = ran.as_ref().map(|(r, _, _)| format!("{r:?}")).unwrap_or_else(|e| format!("{e:#}"));
        assert!(notes.calls.lock().unwrap().is_empty(), "nothing ran: {said}");
        let calls = ran.as_ref().map(|(_, t, _)| t.requests.lock().unwrap().len()).unwrap_or(1);
        assert_eq!(calls, 1, "no model call after the error: {said}");
    }

    /// Goal: a model that names its calls the same in each answer (as some
    /// do, `functions.search:0`) has each call run and answered.
    #[tokio::test]
    async fn a_call_id_used_again_is_still_run() {
        let notes = Notes::answering("found");
        let rounds = vec![asks(&[("functions.search:0", "search", r#"{"query":"1"}"#)]), asks(&[("functions.search:0", "search", r#"{"query":"2"}"#)]), says("Both found.")];
        let (res, transport, _) = turn_with(rounds, &TurnConfig::new("medium"), notes.clone(), CancellationToken::new()).await.unwrap();
        assert_eq!(res.answer, "Both found.");
        let asked: Vec<Value> = notes.calls.lock().unwrap().iter().map(|(_, a)| a["query"].clone()).collect();
        assert_eq!(asked, [serde_json::json!("1"), serde_json::json!("2")]);
        assert_eq!(tool_answers(&transport, 2).len(), 2, "each call answered, under an id of its own");
    }

    /// Goal: a toolless turn keeps its 16 steps whatever its bound on model
    /// calls, as before tools.
    #[tokio::test]
    async fn a_toolless_turn_keeps_its_sixteen_steps() {
        let ask = |n: u32| asks(&[(&format!("tc{n}"), "run_code", "{not json")]);
        let config = TurnConfig { max_model_calls: 18, ..TurnConfig::new("medium") };
        let ran = turn_with((0..20).map(ask).collect(), &config, Arc::new(NoTools), CancellationToken::new()).await;
        let err = ran.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(err.contains("exceeded 16"), "{err}");
    }

    /// Goal: a host offering two tools of one name is an error, before any
    /// model call.
    #[tokio::test]
    async fn two_tools_of_one_name_are_refused() {
        let notes = Arc::new(Notes { names: vec!["search", "search"], answer: String::new(), calls: Mutex::new(vec![]), stop: None });
        let err = turn_with(vec![says("never")], &TurnConfig::new("medium"), notes, CancellationToken::new()).await.err().expect("refused");
        assert!(err.to_string().contains("two tools are named \"search\""), "{err:#}");
    }
}
