//! The e2e's own model configs (crates/e2e/src/main.rs), copied by the setup.
use serde_json::{json, Value};
#[allow(dead_code)]
pub fn private_tier_models(fake: &str) -> Value {
    let mut private = json!({ "provider": "openai", "base_url": format!("{fake}/v1"), "model": fragment_core::models::FINITE_PRIVATE_FLASH, "private": true });
    let tinfoil = json!({ "provider": "openai", "base_url": format!("{fake}/v1"), "model": fragment_fakes::workers_ai::TINFOIL_FLASH, "price": tinfoil_price(), "images": true, "private": true });
    let standard = json!({ "provider": "openai", "base_url": format!("{fake}/v1"), "model": fragment_core::models::OPENROUTER_FLASH, "body": openrouter_routing(), "label": "Standard", "fallback": "cloudflare", "vision": "cloudflare", "reasoning": "high", "deep": "standard_deep" });
    let standard_deep = json!({ "provider": "openai", "base_url": format!("{fake}/v1"), "model": fragment_fakes::workers_ai::OPENROUTER_DEEPSEEK, "body": openrouter_deep_routing(), "reasoning": "max", "max_tokens": DEEP_MAX_TOKENS, "fallback": "cloudflare" });
    let cloudflare = json!({ "provider": "workers_ai", "model": fragment_core::models::DEEPSEEK_FLASH, "images": true });
    let vision = private.clone();
    let mut private_deep = tinfoil.clone();
    private_deep.as_object_mut().unwrap().extend([("reasoning".into(), json!("max")), ("max_tokens".into(), json!(DEEP_MAX_TOKENS)), ("fallback".into(), json!("cheap"))]);
    private.as_object_mut().unwrap().extend([("label".into(), json!("Private (recommended)")), ("reasoning".into(), json!("high")), ("deep".into(), json!("private_deep")), ("fallback".into(), json!("private_deep"))]);
    // its transcriptions on a private Whisper server, the fake's
    // OpenAI-compatible face, at the price its slot names
    let transcription = json!({ "provider": "openai", "base_url": format!("{fake}/v1"), "model": fragment_fakes::workers_ai::OPENAI_TRANSCRIBE_MODEL, "price": { "audio_minute": TRANSCRIPTION_AUDIO_MINUTE, "request": TRANSCRIPTION_REQUEST }, "private": true });
    listed(json!({ "cheap": private, "medium": standard, "fallback": tinfoil, "vision": vision, "cloudflare": cloudflare, "private_deep": private_deep, "standard_deep": standard_deep, "transcription": transcription }))
}
#[allow(dead_code)]
fn listed(old: Value) -> Value {
    fragment_core::models::legacy(&old).expect("the e2e's models are a deployment's")
}
#[allow(dead_code)]
pub const TRANSCRIPTION_REQUEST: f64 = 0.001;
#[allow(dead_code)]
pub const TRANSCRIPTION_AUDIO_MINUTE: f64 = 0.006;
#[allow(dead_code)]
pub const DEEP_MAX_TOKENS: u32 = 32_768;
#[allow(dead_code)]
pub fn openrouter_deep_routing() -> Value {
    json!({ "provider": { "zdr": true, "sort": "throughput", "require_parameters": true, "quantizations": ["fp8", "bf16"], "max_price": { "prompt": 0.3, "completion": 1.2 } } })
}
#[allow(dead_code)]
pub fn openrouter_routing() -> Value {
    json!({ "provider": { "zdr": true, "sort": "throughput", "require_parameters": true, "quantizations": ["fp8", "bf16"], "max_price": { "prompt": 0.15, "completion": 0.5 } } })
}
#[allow(dead_code)]
pub fn tinfoil_price() -> Value {
    json!({ "input": 0.65, "cached_input": 0.13, "output": 1.45 })
}
#[allow(dead_code)]
pub fn plain_models() -> Value {
    let mut models = listed(json!({
        "cheap": { "provider": "workers_ai", "model": fragment_core::models::CHEAP_MODEL, "label": RECOMMENDED_LABEL },
        "medium": { "provider": "workers_ai", "model": fragment_core::models::MEDIUM_MODEL, "label": STANDARD_LABEL },
        "transcription": whisper_slot()
    }));
    let third = json!({ "name": THIRD_ROUTE, "label": THIRD_LABEL, "slot": fragment_core::models::FALLBACK, "vision": fragment_core::models::VISION });
    models["routes"].as_array_mut().expect("a deployment's routes").push(third);
    models
}
#[allow(dead_code)]
pub const THIRD_LABEL: &str = "Inkling 2 Small";
#[allow(dead_code)]
pub const THIRD_ROUTE: &str = "inkling";
#[allow(dead_code)]
pub fn whisper_slot() -> Value {
    json!({ "provider": "workers_ai", "model": fragment_fakes::workers_ai::TRANSCRIBE_MODEL, "price": { "neurons_a_minute": WHISPER_NEURONS_A_MINUTE } })
}
#[allow(dead_code)]
pub const WHISPER_NEURONS_A_MINUTE: f64 = 46.63;
#[allow(dead_code)]
pub const STANDARD_LABEL: &str = "Standard";
#[allow(dead_code)]
pub const RECOMMENDED_LABEL: &str = "Recommended";
