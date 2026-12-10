//! Platform-agnostic streaming `oi_kit_provider_types::base::Provider` over
//! OpenAI-compatible SSE streams (Workers AI, OpenRouter, or test doubles).
//!
//! No `reqwest` or `worker` dependency lives here: the host (Fragment's `cell/`
//! One Pipe or a native test harness) implements `StreamTransport` to supply a
//! stream of raw SSE lines (`data: {...}`).

use std::collections::{HashMap, HashSet};
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures::{Stream, StreamExt};
use oi_kit_provider_types::base::{MessageStream, Provider};
use oi_kit_provider_types::conversation::message::{Message, MessageContent};
use oi_kit_provider_types::errors::ProviderError;
use oi_kit_provider_types::formats::openai;
use oi_kit_provider_types::images::ImageFormat;
use oi_kit_provider_types::maybe_send::{MaybeSend, MaybeSync};
use oi_kit_provider_types::model::ModelConfig;
use rmcp::model::Tool;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub use oi_kit_provider_types::errors::ProviderError as ProviderErrorReexport;

#[cfg(not(target_arch = "wasm32"))]
pub type SseLineStream = Pin<Box<dyn Stream<Item = anyhow::Result<String>> + Send>>;

#[cfg(target_arch = "wasm32")]
pub type SseLineStream = Pin<Box<dyn Stream<Item = anyhow::Result<String>>>>;

/// Wire dialect for reasoning-effort fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderDialect {
    /// Cloudflare Workers AI (`reasoning_effort`, `chat_template_kwargs`).
    WorkersAi,
    /// OpenRouter / OpenAI-compatible (`reasoning: { effort }`, `usage: { include: true }`).
    OpenRouter,
}

/// Thinking effort per model call. Default for interactive Finite Agent turns
/// is `Low` (preserving 92-97% KV prefix cache hits across turns).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThinkingEffort {
    Off,
    #[default]
    Low,
    High,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CallUsage {
    pub model: String,
    pub input_tokens: i64,
    pub cached_tokens: i64,
    pub output_tokens: i64,
    pub reasoning_tokens: i64,
    pub stream_chunks: usize,
}

/// Host transport that opens an OpenAI-compatible streaming chat completion and
/// returns its raw SSE lines (`data: {...}`).
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
pub trait StreamTransport: MaybeSend + MaybeSync {
    async fn open_stream(&self, request: Value) -> Result<SseLineStream, ProviderError>;
}

/// Apply dialect-appropriate reasoning controls without breaking model-specific
/// schemas (e.g. Workers AI GLM-5.3 maps `none` -> `max`, so `Off` uses `low`).
pub fn apply_reasoning_params(
    payload: &mut Value,
    dialect: ProviderDialect,
    model_id: &str,
    effort: ThinkingEffort,
) {
    let Some(obj) = payload.as_object_mut() else {
        return;
    };
    match dialect {
        ProviderDialect::OpenRouter => {
            match effort {
                ThinkingEffort::Off => {
                    obj.insert(
                        "reasoning".to_owned(),
                        json!({ "enabled": false, "exclude": true }),
                    );
                }
                ThinkingEffort::Low => {
                    obj.insert("reasoning".to_owned(), json!({ "effort": "low" }));
                }
                ThinkingEffort::High => {
                    obj.insert("reasoning".to_owned(), json!({ "effort": "high" }));
                }
            }
            obj.insert("usage".to_owned(), json!({ "include": true }));
        }
        ProviderDialect::WorkersAi => {
            let is_glm_5_3 = model_id.contains("glm-5.3");
            let is_glm_4_7 = model_id.contains("glm-4.7");
            match effort {
                ThinkingEffort::Off => {
                    if is_glm_5_3 {
                        obj.insert("reasoning_effort".to_owned(), json!("low"));
                    } else if is_glm_4_7 {
                        obj.insert(
                            "chat_template_kwargs".to_owned(),
                            json!({ "enable_thinking": false }),
                        );
                    } else {
                        obj.insert("reasoning_effort".to_owned(), json!("none"));
                        obj.insert(
                            "chat_template_kwargs".to_owned(),
                            json!({ "enable_thinking": false }),
                        );
                    }
                }
                ThinkingEffort::Low => {
                    if is_glm_4_7 {
                        obj.insert(
                            "chat_template_kwargs".to_owned(),
                            json!({ "enable_thinking": false }),
                        );
                    } else {
                        obj.insert("reasoning_effort".to_owned(), json!("low"));
                    }
                }
                ThinkingEffort::High => {
                    if is_glm_4_7 {
                        obj.insert(
                            "chat_template_kwargs".to_owned(),
                            json!({ "enable_thinking": true }),
                        );
                    } else {
                        obj.insert("reasoning_effort".to_owned(), json!("high"));
                    }
                }
            }
        }
    }
}

/// Real streaming `oi-kit` `Provider` backed by any `StreamTransport`.
pub struct StreamingOpenAiProvider {
    name: String,
    dialect: ProviderDialect,
    effort: ThinkingEffort,
    transport: Arc<dyn StreamTransport>,
    usage_sink: Arc<Mutex<Vec<CallUsage>>>,
}

impl StreamingOpenAiProvider {
    pub fn new(
        name: impl Into<String>,
        dialect: ProviderDialect,
        effort: ThinkingEffort,
        transport: Arc<dyn StreamTransport>,
    ) -> Self {
        Self {
            name: name.into(),
            dialect,
            effort,
            transport,
            usage_sink: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn recorded_usage(&self) -> Vec<CallUsage> {
        self.usage_sink
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }
}

fn sniff_usage_line(line: &str, usage: &mut CallUsage) {
    let Some(data) = line.trim().strip_prefix("data:").map(str::trim) else {
        return;
    };
    if data.is_empty() || data == "[DONE]" {
        return;
    }
    let Ok(val) = serde_json::from_str::<Value>(data) else {
        return;
    };
    if let Some(m) = val.get("model").and_then(Value::as_str) {
        if !m.is_empty() {
            usage.model = m.to_owned();
        }
    }
    let is_summary = val.get("choices").is_none()
        || val
            .get("choices")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty);

    let mut reasoning_only = false;
    if let Some(delta) = val
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|c| c.first())
        .and_then(|c| c.get("delta"))
    {
        let has_content = delta
            .get("content")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty());
        let has_tool = delta
            .get("tool_calls")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty());
        let has_reason = delta
            .get("reasoning_content")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty())
            || delta
                .get("reasoning")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty());
        if has_content || has_tool {
            usage.stream_chunks += 1;
        }
        if has_reason && !has_content && !has_tool {
            reasoning_only = true;
        }
    }

    if let Some(u) = val.get("usage").filter(|v| v.is_object()) {
        let prompt_toks = u.get("prompt_tokens").and_then(Value::as_i64).unwrap_or(0);
        let comp_toks = u
            .get("completion_tokens")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let cached = u
            .get("prompt_tokens_details")
            .and_then(|d| d.get("cached_tokens"))
            .and_then(Value::as_i64)
            .or_else(|| u.get("cache_read_input_tokens").and_then(Value::as_i64));
        let explicit_reason = u
            .get("completion_tokens_details")
            .and_then(|d| d.get("reasoning_tokens"))
            .and_then(Value::as_i64);

        if is_summary {
            if prompt_toks > 0 {
                usage.input_tokens = prompt_toks;
            }
            if comp_toks > 0 {
                usage.output_tokens = comp_toks;
            }
            if let Some(v) = cached {
                if v > 0 || usage.cached_tokens == 0 {
                    usage.cached_tokens = v;
                }
            }
            if let Some(v) = explicit_reason {
                usage.reasoning_tokens = v;
            }
        } else {
            if prompt_toks > 0 {
                usage.input_tokens = prompt_toks;
            }
            if let Some(v) = cached {
                if v > 0 {
                    usage.cached_tokens = v;
                }
            }
            if let Some(v) = explicit_reason {
                usage.reasoning_tokens = v;
            } else if reasoning_only && comp_toks > 0 {
                usage.reasoning_tokens += comp_toks;
            }
        }
    }
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
impl Provider for StreamingOpenAiProvider {
    fn get_name(&self) -> &str {
        &self.name
    }

    async fn stream(
        &self,
        model_config: &ModelConfig,
        system: &str,
        messages: &[Message],
        tools: &[Tool],
    ) -> Result<MessageStream, ProviderError> {
        let mut payload = openai::create_request(
            model_config,
            system,
            messages,
            tools,
            &ImageFormat::OpenAi,
            true,
        )
        .map_err(|e| ProviderError::ExecutionError(e.to_string()))?;
        apply_reasoning_params(&mut payload, self.dialect, &model_config.model_name, self.effort);

        let raw_lines = self.transport.open_stream(payload).await?;
        let sink = self.usage_sink.clone();
        let state = Arc::new(Mutex::new((
            CallUsage {
                model: model_config.model_name.clone(),
                ..Default::default()
            },
            false,
        )));

        let inspected = raw_lines.map(move |item| {
            if let Ok(ref line) = item {
                if let Ok(mut guard) = state.lock() {
                    sniff_usage_line(line, &mut guard.0);
                    let is_done = line
                        .trim()
                        .strip_prefix("data:")
                        .is_some_and(|d| d.trim() == "[DONE]");
                    if is_done && !guard.1 {
                        guard.1 = true;
                        if let Ok(mut s) = sink.lock() {
                            s.push(guard.0.clone());
                        }
                    }
                }
            }
            item
        });

        let parsed = openai::response_to_streaming_message(Box::pin(inspected))
            .map(|res| res.map_err(|e| ProviderError::ExecutionError(e.to_string())));
        if tools.is_empty() {
            return Ok(Box::pin(parsed));
        }
        // a call is told apart by its id, and some models name their calls
        // the same in each answer (`functions.search:0`): one an earlier
        // answer used is renamed, the same way each time it streams
        let before: HashSet<String> = messages
            .iter()
            .flat_map(|m| &m.content)
            .filter_map(MessageContent::as_tool_request)
            .map(|r| r.id.clone())
            .collect();
        let mut renamed: HashMap<String, String> = HashMap::new();
        let unique = parsed.map(move |res| {
            res.map(|(message, usage)| {
                let message = message.map(|mut m| {
                    for content in &mut m.content {
                        if let MessageContent::ToolRequest(request) = content {
                            if before.contains(&request.id) {
                                request.id = renamed.entry(request.id.clone()).or_insert_with_key(|id| fresh_id(id, &before)).clone();
                            }
                        }
                    }
                    m
                });
                (message, usage)
            })
        });
        Ok(Box::pin(unique))
    }
}

/// `id` with the first suffix `~<n>` none of `taken` has.
fn fresh_id(id: &str, taken: &HashSet<String>) -> String {
    // bounded: `taken` holds finitely many ids
    (1..).map(|n| format!("{id}~{n}")).find(|f| !taken.contains(f)).expect("an unused suffix")
}
