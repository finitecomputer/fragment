//! A deployment config's `models` as the cell reads them
//! (`FRAGMENT_MODELS`), and the store secret each slot names for its key:
//! one rendering for every deployment that has a config, Cloudflare's
//! (xtask/src/deploy.rs), `cargo xtask dev --real-agent`'s
//! (xtask/src/dev_agent.rs) and a self-hosted box's (crates/box), so none
//! reads a slot another way.

use anyhow::{bail, Result};
use serde_json::Value;

/// Each slot of the model route on an OpenAI-compatible API, and its key's
/// name in the store.
pub type SlotKeys = Vec<(String, String)>;

/// The transcription slot a deployment's `models` is given when it names
/// none (`cell`): Workers AI's Whisper large v3 turbo, at its 46.63
/// neurons a minute (developers.cloudflare.com/workers-ai/platform/pricing,
/// read 2026-10-07), where every deployment transcribed before its slot was
/// its config's. Debt (docs/technical-debt-ledger.md): gone once
/// fragment-deploy's configs name `models.transcription`.
pub const TRANSCRIPTION_UNTIL_NAMED: &str = r#"{"provider": "workers_ai", "model": "@cf/openai/whisper-large-v3-turbo", "price": {"neurons_a_minute": 46.63}}"#;

/// A deployment config's `models`: the cell's (`FRAGMENT_MODELS`, its
/// routes over its slots, each slot's upstream less its key) and the store
/// secret each slot on an OpenAI-compatible API names for its key. Such a
/// slot names one; a Workers AI slot names none. A config naming the four
/// slots of before 2026-11-17 is read as the routes it meant
/// (`fragment_core::models::legacy`: debt, docs/technical-debt-ledger.md),
/// and one naming no `transcription` slot is given
/// `TRANSCRIPTION_UNTIL_NAMED` (debt too).
/// Checked as the cell checks them (`fragment_core::models::Models::parse`),
/// on no local address unless `local` (a local fleet's models file, whose
/// egress reaches this machine). `cargo xtask dev --real-agent` reads one
/// too (xtask/src/dev_agent.rs), and a self-hosted box (crates/box).
pub fn cell(models: &Value, local: bool) -> Result<(Value, SlotKeys)> {
    let mut cell = fragment_core::models::legacy(models).map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut keys = vec![];
    let Some(top) = cell.as_object_mut() else { bail!("models is an object: its default, routes and slots") };
    let transcription = fragment_core::transcribe::TRANSCRIPTION;
    if !top.contains_key(transcription) {
        top.insert(transcription.into(), serde_json::from_str(TRANSCRIPTION_UNTIL_NAMED).expect("the slot is JSON"));
    }
    let mut rows: Vec<(String, String, &mut Value)> = vec![];
    for (key, value) in top.iter_mut() {
        if key == fragment_core::embed::EMBEDDINGS || key == transcription {
            rows.push((key.clone(), key.clone(), value));
        } else if let Some(slots) = value.as_object_mut().filter(|_| key == "slots") {
            rows.extend(slots.iter_mut().map(|(name, row)| (format!("slots.{name}"), name.clone(), row)));
        }
    }
    for (at, slot, row) in rows {
        let key = row.as_object_mut().and_then(|o| o.remove("key"));
        match (row["provider"].as_str(), key) {
            (Some("openai"), Some(Value::String(k))) => keys.push((slot, k)),
            (Some("openai"), Some(_)) => bail!("models.{at}: its key is its secret's name in the store, a string"),
            (Some("openai"), None) => bail!("models.{at}: an OpenAI-compatible API names its key: its secret's name in the store (cargo xtask secret set <name> --config <file>)"),
            (Some("workers_ai"), Some(_)) => bail!("models.{at}: only an OpenAI-compatible API (provider openai) names a key"),
            (Some("workers_ai"), None) => {}
            (other, _) => bail!(
                "models.{at}: its provider is workers_ai (a Workers AI model, through the gateway) or openai (an OpenAI-compatible API), not {}",
                other.map_or("none".to_string(), |p| format!("{p:?}"))
            ),
        }
    }
    // the order a config's object named them in before (each slot's binding is its name's)
    keys.sort();
    let text = cell.to_string();
    fragment_core::models::Models::parse(Some(&text), &fragment_core::price::PriceBook::defaults(), local).map_err(|e| anyhow::anyhow!("{e}"))?;
    if text.len() > WORKER_VAR_MAX_BYTES {
        bail!("models is {} bytes as the cell's FRAGMENT_MODELS, past a Workers variable's {WORKER_VAR_MAX_BYTES}: shorten the slots' bodies", text.len());
    }
    Ok((cell, keys))
}

/// A Workers variable's largest value: 5 KB (developers.cloudflare.com/
/// workers/platform/limits, Environment variables: "Variable size 5 KB"),
/// taken as 5,000 bytes. The API refuses an upload past 5,120 ("Text
/// binding … exceeds the limit of 5.1 kB", code 10054).
pub const WORKER_VAR_MAX_BYTES: usize = 5_000;
