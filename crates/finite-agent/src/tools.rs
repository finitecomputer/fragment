//! The tools a turn offers its model (`ToolProvider`), run through
//! oi-kit's `ToolOperation` behind one adapter that keeps a turn's bounds
//! (`ToolLimits`): its tool calls, and the bytes of each result the model
//! is shown. A host's tools never see the bounds; no tool can pass them.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use anyhow::{bail, Result};
use async_trait::async_trait;
use futures::future::{select, Either};
use oi_kit_agent::operation::Emitter;
use oi_kit_agent::tool::ToolProvider as OiToolProvider;
use oi_kit_provider_types::maybe_send::{MaybeSend, MaybeSync};
use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock, ErrorData, Tool};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// One tool, as the model is offered it: its name, what it does, and the
/// JSON Schema of its input (an object's).
#[derive(Clone, Debug, PartialEq)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub input_schema: Map<String, Value>,
}

/// The tools a host gives one turn. A call answers words for the model, or
/// why it failed, also in words: the model reads either and goes on.
#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
pub trait ToolProvider: MaybeSend + MaybeSync {
    /// The tools the turn offers, asked once as it starts.
    async fn tools(&self) -> Result<Vec<ToolSpec>>;
    async fn call(&self, name: &str, arguments: Map<String, Value>) -> Result<String, String>;
}

/// A turn offered no tools: it sends what a turn sent before tools existed.
pub struct NoTools;

#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
impl ToolProvider for NoTools {
    async fn tools(&self) -> Result<Vec<ToolSpec>> {
        Ok(vec![])
    }

    async fn call(&self, name: &str, _arguments: Map<String, Value>) -> Result<String, String> {
        Err(format!("There is no tool {name:?}."))
    }
}

/// The bounds on a turn offered tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolLimits {
    /// Model calls the turn may make: each tool round costs one, and the
    /// answer one more.
    pub model_calls: usize,
    /// Tool calls the turn may make; one past it is answered that the turn
    /// has made its calls, and runs nothing.
    pub calls: usize,
    /// The bytes of one result the model is shown; past them it is cut, at
    /// a character's edge, and told so.
    pub result_bytes: usize,
}

impl Default for ToolLimits {
    /// A turn that searches, reads a few files and answers fits: 16 calls
    /// in 12 model calls (some rounds ask for several at once; preview's
    /// default model took 1 to 3 calls for a search-and-read prompt). 16
    /// results of 12 KiB, about 3k tokens each, are 48k tokens at most.
    fn default() -> Self {
        Self { model_calls: 12, calls: 16, result_bytes: 12 * 1024 }
    }
}

/// The host's tools as oi-kit's provider, its list asked once and the
/// turn's bounds kept on every call.
pub(crate) struct BoundedTools {
    tools: Arc<dyn ToolProvider>,
    offered: Vec<Tool>,
    limits: ToolLimits,
    calls: AtomicUsize,
}

impl BoundedTools {
    /// The tools a turn offers; none is no adapter at all, so a turn
    /// offered no tools runs as it did before tools existed.
    pub(crate) async fn offered(tools: Arc<dyn ToolProvider>, limits: ToolLimits) -> Result<Option<Self>> {
        let specs = tools.tools().await?;
        if specs.is_empty() {
            return Ok(None);
        }
        let mut offered: Vec<Tool> = Vec::with_capacity(specs.len());
        // bounded by the host's list
        for s in specs {
            if offered.iter().any(|t| t.name == s.name) {
                bail!("two tools are named {:?}", s.name);
            }
            offered.push(Tool::new(s.name, s.description, Arc::new(s.input_schema)));
        }
        Ok(Some(Self { tools, offered, limits, calls: AtomicUsize::new(0) }))
    }
}

fn words(text: String, error: bool) -> CallToolResult {
    match error {
        true => CallToolResult::error(vec![ContentBlock::text(text)]),
        false => CallToolResult::success(vec![ContentBlock::text(text)]),
    }
}

/// `text` in at most `max` bytes: as it is, or its start cut at a
/// character's edge with a note saying so, the note counted in `max` (a
/// bound too small for any note has none).
pub(crate) fn cut(text: String, max: usize) -> String {
    if text.len() <= max {
        return text;
    }
    let total = text.len();
    // the note's longest: the bytes kept are no more digits than the total
    let note_max = format!("\n[cut: the first {total} of {total} bytes]").len();
    let mut end = max.saturating_sub(note_max);
    // bounded: a character is at most 4 bytes
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    match max >= note_max {
        true => format!("{}\n[cut: the first {end} of {total} bytes]", &text[..end]),
        false => {
            let mut end = max;
            // bounded: a character is at most 4 bytes
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text[..end].to_owned()
        }
    }
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
impl<S: MaybeSend + MaybeSync> OiToolProvider<S> for BoundedTools {
    async fn tools(&self, _session: &S) -> Result<Vec<Tool>> {
        Ok(self.offered.clone())
    }

    async fn call(&self, _session: &S, _request_id: &str, call: CallToolRequestParams, emit: &Emitter) -> Result<CallToolResult, ErrorData> {
        // stopped while an earlier call of the same answer ran: no more start
        if emit.cancel_token().is_cancelled() {
            return Ok(words("Stopped.".to_owned(), true));
        }
        let made = self.calls.fetch_add(1, Ordering::SeqCst);
        if made >= self.limits.calls {
            return Ok(words(format!("Not run: this turn has made its {} tool calls. Answer with what you have.", self.limits.calls), true));
        }
        let ran = self.tools.call(&call.name, call.arguments.unwrap_or_default());
        // a stop stops a slow tool too
        let answer = match select(Box::pin(ran), Box::pin(emit.cancelled())).await {
            Either::Left((answer, _)) => answer,
            Either::Right(_) => Err("Stopped.".to_owned()),
        };
        Ok(match answer {
            Ok(text) => words(cut(text, self.limits.result_bytes), false),
            Err(why) => words(cut(why, self.limits.result_bytes), true),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_result_is_cut_at_a_characters_edge_and_says_so() {
        assert_eq!(cut("short".into(), 64), "short", "under the bound: as it is");
        let exact = "x".repeat(64);
        assert_eq!(cut(exact.clone(), 64), exact, "at the bound: as it is");
        let long = cut("x".repeat(100), 64);
        assert_eq!(long, format!("{}\n[cut: the first 30 of 100 bytes]", "x".repeat(30)));
        // é is 2 bytes: the edge before it, never inside it
        let accented = cut("é".repeat(100), 64);
        assert!(accented.starts_with(&"é".repeat(15)) && accented.ends_with("of 200 bytes]"), "{accented}");
        // the note counts: nothing cut is longer than its bound
        for max in [0, 1, 8, 30, 40, 64, 1000, 12 * 1024] {
            for text in ["x".repeat(13_000), "é".repeat(7_000), "€".repeat(5_000)] {
                let kept = cut(text.clone(), max);
                assert!(kept.len() <= max && text.starts_with(kept.split("\n[cut:").next().unwrap_or("")), "{max}: {}", kept.len());
            }
        }
    }
}
