//! Its agent's tools: the platform's (fragment_core::tools::agent),
//! read-only, each a call of the platform's API through its egress as its
//! agent, its owner's work (`Ask::path_for`): whose it may be is the
//! egress's to decide (runs_on.rs `asked`, `mandate::signs`), never the
//! tool's. And those its owner's skills declare
//! (fragment_core::tools::declared, read by its host: the egress's `tools`
//! route), each a vendor's call through the egress's `vendor` route, with
//! the operator's key for its host, charged to its owner as they lend it
//! (computer/egress.rs `egress_vendor`).

use std::cell::{Cell, RefCell};

use finite_agent::tools::{ToolProvider, ToolSpec};
use finite_agent::{anyhow, async_trait};
use fragment_core::tools::agent::{self, Ask, Call};
use fragment_core::tools::declared::{self, Declared};
use fragment_proto::search::FoundAcross;
use fragment_proto::{FragmentList, FragmentStatus};
use serde::de::DeserializeOwned;
use serde_json::{json, Map, Value};
use worker::{console_error, Method};

use super::Egress;
use crate::js;

/// The most of a file it reads: the engine shows its model far less
/// (`ToolLimits::result_bytes`), and no route bounds a file's bytes.
const FILE_READ_MAX_BYTES: usize = 64 * 1024;

/// The most of a vendor's answer it reads, for the one part its model
/// reads (`Declared::answer`); a JSON answer cut there is read as text.
const VENDOR_READ_MAX_BYTES: usize = 1024 * 1024;

/// The platform's tools and its owner's skills', through its agent's
/// egress, for its owner (an npub).
pub(super) struct FragmentTools {
    pub(super) egress: Egress,
    pub(super) owner: String,
    /// Set by the runtime, never taken from a tool argument.
    pub(super) private_turn: Option<Value>,
    pub(super) result_bytes: usize,
    pub(super) used: Cell<agent::TurnTools>,
    /// The tools its owner's skills declare, as this turn read them.
    pub(super) declared: RefCell<Vec<Declared>>,
}

impl FragmentTools {
    async fn messages(&self, q: &str) -> Result<String, String> {
        let mut request = self.private_turn.clone().ok_or("personal messages require a private turn")?;
        request["q"] = json!(q);
        request["context"] = json!(true);
        let mut resp = self.egress.send("messages", Method::Post, "http://messages.fragment.internal/", Some(&request), None).await.map_err(|e| e.message)?;
        let status = resp.status_code();
        let text = resp.text().await.map_err(|e| e.to_string())?;
        super::answered(&Method::Post, "messages", status, text).map_err(|e| e.message)
    }

    /// `ask`'s answer, as text; one refused or failed is why, in words.
    async fn text(&self, ask: &Ask) -> Result<String, String> {
        let method = match ask.method {
            "POST" => Method::Post,
            _ => Method::Get,
        };
        self.egress.text(method, &ask.path_for(&self.owner), ask.body.as_ref()).await.map_err(|e| e.message)
    }

    async fn read<T: DeserializeOwned>(&self, ask: &Ask) -> Result<T, String> {
        let text = self.text(ask).await?;
        crate::json_text::<T>(&text).map_err(|e| format!("{}: {e}", ask.path))
    }

    /// The tools its owner's skills declare, as its host reads them for
    /// it, whoever asked: none when they have no skills fragment. One that
    /// can't be read, or offered, is said in the log, never in the turn's
    /// way.
    async fn declared(&self) -> Vec<Declared> {
        let (offered, not) = match self.egress.declared().await {
            Ok(index) => declared::offered(&index),
            Err(e) => (vec![], vec![e.message]),
        };
        if !not.is_empty() {
            console_error!("{}", json!({ "event": "finite.declared_tools", "agent": self.egress.agent, "not": not }));
        }
        offered
    }

    /// `d` called with the model's `args`, through the `vendor` route: what
    /// its answer says where it points, or why not.
    async fn vendor(&self, d: &Declared, args: Map<String, Value>) -> Result<String, String> {
        let (url, body) = declared::request(d, args)?;
        let method = if d.method == "POST" { Method::Post } else { Method::Get };
        let text = self.egress.vendor(method, &url, body.as_ref(), VENDOR_READ_MAX_BYTES).await.map_err(|e| e.message)?;
        Ok(declared::answered(d, text))
    }
}

/// A tool's spec as a model is offered it (MCP's shape).
fn spec_of(t: Value) -> anyhow::Result<ToolSpec> {
    let (Some(name), Some(description), Some(input_schema)) = (t["name"].as_str(), t["description"].as_str(), t["inputSchema"].as_object()) else {
        anyhow::bail!("a tool has a name, a description and an object's input schema: {t}")
    };
    Ok(ToolSpec { name: name.to_string(), description: description.to_string(), input_schema: input_schema.clone() })
}

#[async_trait(?Send)]
impl ToolProvider for FragmentTools {
    async fn tools(&self) -> anyhow::Result<Vec<ToolSpec>> {
        let declared = self.declared().await;
        let personal = self.private_turn.as_ref().map(|_| agent::messages_tool());
        let specs = agent::offered().into_iter().chain(personal).chain(declared.iter().map(declared::spec)).map(spec_of).collect();
        *self.declared.borrow_mut() = declared;
        specs
    }

    async fn call(&self, name: &str, arguments: Map<String, Value>) -> Result<String, String> {
        let vendors = self.declared.borrow().iter().find(|d| d.name == name).cloned();
        // Reserve the turn before any await, even for parallel tool calls.
        self.used.set(self.used.get().calling(name, vendors.is_some())?);
        if name == agent::MESSAGES {
            let q = agent::message_query(self.private_turn.is_some(), &arguments)?;
            let result = self.messages(q).await?;
            let quotes: Vec<Value> = crate::json_text(&result).map_err(|e| e.to_string())?;
            return Ok(agent::message_evidence(&quotes, self.result_bytes));
        }
        if let Some(d) = vendors {
            return self.vendor(&d, arguments).await;
        }
        let call = Call::read(name, arguments)?;
        let first = call.ask();
        match call {
            Call::List { kind } => Ok(agent::listed(&self.read::<FragmentList>(&first).await?, kind)),
            Call::Describe { .. } => Ok(agent::described(&self.read::<FragmentStatus>(&first).await?)),
            Call::Query { operation, input, .. } => {
                let status: FragmentStatus = self.read(&first).await?;
                // each call is its own: a query asked again reads again
                let ask = agent::query(&status, &operation, input, &format!("fa:{}", js::random_hex::<12>()))?;
                Ok(agent::answered(&self.read::<Value>(&ask).await?))
            }
            Call::Read { path: None, .. } => Ok(agent::files(&self.read::<Value>(&first).await?)),
            Call::Read { path: Some(_), .. } => self.egress.text_within(&first.path_for(&self.owner), FILE_READ_MAX_BYTES).await.map_err(|e| e.message),
            Call::Quote(_) => self.text(&first).await,
            Call::Search(_) => Ok(agent::found(&self.read::<FoundAcross>(&first).await?)),
        }
    }
}
