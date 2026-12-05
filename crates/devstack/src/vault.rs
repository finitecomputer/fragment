//! The source catalog shared by local fleets and deploy.

use std::path::Path;

use anyhow::{ensure, Context, Result};
use fragment_proto::vault::SourceInfo;

pub const PROTOTYPE_SOURCE: &str = "1password";

pub fn descriptor(root: &Path, source: &str) -> Result<SourceInfo> {
    ensure!(fragment_core::catalog::valid_name(source), "invalid vault source name {source:?}");
    let path = root.join("deploy/vault-sources").join(format!("{source}.jsonc"));
    let info: SourceInfo = serde_json::from_value(crate::read_jsonc(&path)?).with_context(|| format!("reading vault source {source}"))?;
    ensure!(info.source == source, "{} must name the vault source {source}", path.display());
    Ok(info)
}
