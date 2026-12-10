//! Its agent's tools (fragment_core::tools::agent), read-only, each a call
//! of the platform's API through its egress as its agent, its owner's
//! work (`Ask::path_for`): whose it may be is the egress's to decide
//! (runs_on.rs `asked`, `mandate::signs`), never the tool's.

use finite_agent::tools::{ToolProvider, ToolSpec};
use finite_agent::{anyhow, async_trait};
use fragment_core::tools::agent::{self, Ask, Call};
use fragment_proto::search::FoundAcross;
use fragment_proto::{FragmentList, FragmentStatus};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use worker::Method;

use super::Egress;
use crate::js;

/// The most of a file it reads: the engine shows its model far less
/// (`ToolLimits::result_bytes`), and no route bounds a file's bytes.
const FILE_READ_MAX_BYTES: usize = 64 * 1024;

/// The platform's tools, through its agent's egress, for its owner (an
/// npub).
pub(super) struct FragmentTools {
    pub(super) egress: Egress,
    pub(super) owner: String,
}

impl FragmentTools {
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
}

#[async_trait(?Send)]
impl ToolProvider for FragmentTools {
    async fn tools(&self) -> anyhow::Result<Vec<ToolSpec>> {
        agent::offered()
            .into_iter()
            .map(|t| {
                let (Some(name), Some(description), Some(input_schema)) = (t["name"].as_str(), t["description"].as_str(), t["inputSchema"].as_object()) else {
                    anyhow::bail!("a tool has a name, a description and an object's input schema: {t}")
                };
                Ok(ToolSpec { name: name.to_string(), description: description.to_string(), input_schema: input_schema.clone() })
            })
            .collect()
    }

    async fn call(&self, name: &str, arguments: Map<String, Value>) -> Result<String, String> {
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
