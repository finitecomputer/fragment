//! Build and name the private Workers installed by vault_sources.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{ensure, Context, Result};
use fragment_devstack as devstack;
use fragment_proto::vault::{source_binding, SourceInfo};
use serde_json::{json, Value};

pub fn worker_name(cell: &str, source: &str) -> String {
    format!("{cell}--vault-{source}")
}

pub fn sources(root: &Path, names: &[String]) -> Result<Vec<SourceInfo>> {
    let mut bindings = std::collections::BTreeSet::new();
    names.iter().map(|source| {
        ensure!(bindings.insert(source_binding(source)), "duplicate vault source binding for {source}");
        let info = devstack::vault::descriptor(root, source)?;
        ensure!(root.join("adapters").join(source).join("wrangler.jsonc").is_file(), "vault source {source} has no Worker");
        Ok(info)
    }).collect()
}

pub fn bind(cell: &mut Value, source: &str, worker: &str) -> Result<()> {
    cell["services"].as_array_mut().context("the cell config has a services array")?.push(json!({
        "binding": source_binding(source),
        "service": worker,
    }));
    Ok(())
}

/// wasm-bindgen's Node wrapper loads bytes from disk and compiles them at
/// runtime. Workers instead supplies a precompiled module as an import.
/// Check the pinned SDK's loader before swapping it in our private copy.
const NODE_LOADER: &str = "const path = require('path').join(__dirname, 'core_bg.wasm');
const bytes = require('fs').readFileSync(path);

const wasmModule = new WebAssembly.Module(bytes);";

pub fn build(tools: &devstack::Tools, source: &str, name: &str) -> Result<PathBuf> {
    let root = devstack::repo_root();
    let input = root.join("adapters").join(source);
    let out = root.join("target").join(format!("vault-adapter-{source}"));
    fs::create_dir_all(&out)?;
    for file in ["package.json", "package-lock.json", "worker.mjs", "logic.mjs"] {
        fs::copy(input.join(file), out.join(file)).with_context(|| format!("staging {source}/{file}"))?;
    }
    devstack::node::ensure_modules(&tools.node, &out, &root.join(devstack::TOOLS_DIR), &tools.cache)?;
    if source == devstack::vault::PROTOTYPE_SOURCE {
        let sdk = out.join("node_modules/@1password/sdk-core/nodejs");
        let patched = out.join("sdk-core");
        fs::create_dir_all(&patched)?;
        let core = fs::read_to_string(sdk.join("core.js"))?;
        ensure!(core.matches(NODE_LOADER).count() == 1, "the pinned @1password/sdk-core Wasm loader changed: review the Workers shim");
        for entry in fs::read_dir(&sdk)? {
            let entry = entry?;
            if entry.file_name() != "core.js" {
                fs::copy(entry.path(), patched.join(entry.file_name()))?;
            }
        }
        let core = format!("import wasmModule from './core_bg.wasm';\n{}", core.replace(NODE_LOADER, ""));
        fs::write(patched.join("core.js"), core)?;
    }
    let mut config = devstack::read_config(&input)?;
    ensure!(config["workers_dev"] == false && config["preview_urls"] == false && config.get("routes").is_none() && config.get("route").is_none(), "vault adapters are private Workers");
    config["name"] = name.into();
    let path = out.join(format!("{name}.json"));
    fs::write(&path, serde_json::to_vec_pretty(&config)?)?;
    Ok(path)
}

pub fn dry_run(tools: &devstack::Tools) -> Result<()> {
    let source = devstack::vault::PROTOTYPE_SOURCE;
    let config = build(tools, source, &worker_name("fragment", source))?;
    let out = config.with_file_name("bundle");
    crate::run(tools.wrangler()?.arg("deploy").arg("--dry-run").arg("-c").arg(config).arg("--outdir").arg(out))
}
