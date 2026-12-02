//! Finite Private, OpenRouter and Tinfoil (docs/cloudflare-v1.md,
//! decision 61; docs/computers.md, Models): the model route on a node
//! shaped as the private tier, as preview and production run it
//! (`private_tier_models`; deploy/example.jsonc's Private and Standard).
//! Private, the cheap tier: Finite Private, its fallback Tinfoil's DeepSeek
//! V4.1 Flash (a model only the config names, on a key of its own, at the
//! list price its slot names, reading images) and its vision Finite
//! Private. Standard, the medium tier: OpenRouter's GLM-5.3 Flash with the
//! slot's provider routing (its `body`), its fallback and vision a slot of
//! its own, Workers AI's DeepSeek V4.1 Flash. The vendors are the model fake's
//! two faces (a lower rung at the vendor boundary): its OpenAI-compatible
//! one answers Finite Private's model as finite-mono's
//! `finite-private-limiter` does, OpenRouter's as OpenRouter does (its
//! usage on its accounting frame) and Tinfoil's as Tinfoil does, letting
//! in only the keys the node binds, and keeps each request's body.
//!
//! What `checks` proves: an agent's call on either tier reaches its API
//! with the platform's key and nothing of the agent's, unstreamed, streamed
//! and calling a tool, and is charged on its payer's ledger at its model's
//! price; OpenRouter's carries the slot's provider routing over the
//! agent's own, and its stream is charged from its accounting frame; its
//! failures before answering (a 502, its credit spent, no endpoint left)
//! are made once more on Workers AI without its routing, a 402 logged
//! aloud; Finite Private refusing the platform's key (401) falls back to
//! Tinfoil, logged aloud; a refusal of the request is the call's, on
//! either API; a call naming a model by its own id is its slot's (Finite
//! Private's the cheap tier's, OpenRouter's the medium tier's with its
//! routing, Workers AI's Standard's fallback's, with no fallback of its
//! own); a call that hangs is the caller's to give up on (the route never
//! tries again on its own); and a job's `ai.text` runs there too, on
//! either tier, a tool loop among its steps, falling back the same.
//!
//! What `tier_checks` proves: a Private call Finite Private fails before
//! answering is made once more on Tinfoil with Tinfoil's key (never Finite
//! Private's), streamed or not, a job's step too, and charged at that
//! price, its cached tokens at theirs; a `vision` call runs on Finite
//! Private and falls back the same, its image sent on as it came; the
//! route's `fallback` runs there; the route lists its ids and nothing of
//! where each runs; Tinfoil's key refused is the call's failure, charged
//! nothing and logged aloud; each tier's Deep; and Standard falls back, and
//! sees, within its own route: OpenRouter's failure on Workers AI, never
//! Tinfoil, its `vision` and `fallback` there too, a job's step the same.
//!
//! What `transcription_checks` proves: the node's transcription slot, on
//! an OpenAI-compatible API marked private (a Whisper server as Tinfoil's,
//! the fake's face), is where an agent's voice memo goes: OpenAI's form at
//! the slot's `base_url`, its model and its key, never Workers AI's and
//! never the route's name; answered in OpenAI's shape, charged at the
//! slot's dollars a minute by the second and its request's price; a memo
//! of digital silence, in each recorder's container, no words, sent to no
//! model and charged nothing; a fast refusal for capacity tried once more
//! and charged once; a redirect from it never followed; a refusal of the
//! request passed through, charged nothing.
//!
//! What `open_ears_checks` proves, on the same tiers with Workers AI's
//! Whisper as their transcription slot, which is not private: a memo is
//! refused, sent to no model, charged nothing.
//!
//! The fallback of each status (429, 5xx, a model down) and "the fallback
//! fails too" are crates/core's (models.rs) and the ledger lane's.

use std::time::Duration;

use anyhow::Result;
use fragment_core::models::Models;
use fragment_core::price::{PriceBook, Usage};
use fragment_fakes::workers_ai::{Face, Reply, Used};
use fragment_nip98::Keys;
use serde_json::{json, Value};

use super::ai_tools;
use super::app::ship;
use super::jobs::{settle, started};
use super::ledger::{charged, entries, ids_masked, logged, quiet, transcription_call, usage};
use crate::api::{Api, Call};
use crate::{Suite, FINITE_PRIVATE_KEY, TINFOIL_KEY, TRANSCRIPTION_KEY};

const LEDGER_APP: &[u8] = include_bytes!("../../fixtures/ledger.mjs");
const LEDGER_JSON: &[u8] = include_bytes!("../../fixtures/ledger.json");
/// The model route, as an agent calls it (its computer's model intercept).
const ROUTE: &str = "/api/models/v1/chat/completions";
/// Finite Private's GLM-5.3 Flash, the cheap tier's here.
const PRIVATE: &str = fragment_core::models::FINITE_PRIVATE_FLASH;
/// OpenRouter's GLM-5.3 Flash, the medium tier's here.
const ROUTED: &str = fragment_core::models::OPENROUTER_FLASH;
/// Workers AI's DeepSeek V4.1 Flash: the fallback and the vision model here.
const FLASH: &str = fragment_core::models::DEEPSEEK_FLASH;
/// Tinfoil's DeepSeek V4.1 Flash, the private tier's fallback.
const TINFOIL: &str = fragment_fakes::workers_ai::TINFOIL_FLASH;
/// DeepSeek V4.1 Flash as OpenRouter names it: Standard's Deep here.
const ROUTED_DEEP: &str = fragment_fakes::workers_ai::OPENROUTER_DEEPSEEK;
/// The self-hosted Whisper the node's transcription slot names.
const TRANSCRIBER: &str = fragment_fakes::workers_ai::OPENAI_TRANSCRIBE_MODEL;
/// Memos of digital silence as each recorder writes them, which Whisper
/// with no voice-activity filter hears as "Thank you." (fragment_core's
/// silence.rs, whose tests read them too).
const SILENT_MEMOS: [(&str, &[u8]); 4] = [
    ("WebM/Opus", include_bytes!("../../fixtures/memo-silent-chrome.webm")),
    ("fragmented MP4/AAC", include_bytes!("../../fixtures/memo-silent-safari.m4a")),
    ("Ogg/Opus", include_bytes!("../../fixtures/memo-silent-opus.ogg")),
    ("MP4/AAC, Apple's encoder", include_bytes!("../../fixtures/memo-silent-apple.m4a")),
];
/// How long a call the fake holds back hangs: past the impatient caller's
/// wait, as a stalled stream is past Hermes' 20 s.
const HANG: Duration = Duration::from_secs(15);
const PATIENCE: Duration = Duration::from_secs(5);

fn tokens(model: &str, input: u64, output: u64) -> Usage {
    Usage::Tokens { model: model.into(), input, cached_input: 0, cache_write: 0, output }
}

fn cached(model: &str, input: u64, cached_input: u64, output: u64) -> Usage {
    Usage::Tokens { model: model.into(), input, cached_input, cache_write: 0, output }
}

fn chat(model: &str, stream: bool) -> Value {
    json!({ "model": model, "stream": stream, "messages": [{ "role": "user", "content": "hello" }] })
}

/// The agent's bytes of OpenRouter's streamed tool call (prompt 45,
/// completion 13), ids masked: its accounting frame, without its usage,
/// then OpenAI's last chunk.
const STREAMED_OPENROUTER: &str = "\
    data: {\"choices\":[{\"delta\":{\"content\":\"\",\"role\":\"assistant\"},\"finish_reason\":null,\"index\":0,\"logprobs\":null}],\"created\":0,\"id\":\"fake#\",\"model\":\"z-ai/glm-5.3-flash\",\"object\":\"chat.completion.chunk\"}\n\n\
    data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"function\":{\"arguments\":\"{\\\"command\\\":\\\"echo routed\\\"}\",\"name\":\"terminal\"},\"id\":\"call_#\",\"index\":0,\"type\":\"function\"}]},\"finish_reason\":null,\"index\":0,\"logprobs\":null}],\"created\":0,\"id\":\"fake#\",\"model\":\"z-ai/glm-5.3-flash\",\"object\":\"chat.completion.chunk\"}\n\n\
    data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\",\"index\":0,\"logprobs\":null}],\"created\":0,\"id\":\"fake#\",\"model\":\"z-ai/glm-5.3-flash\",\"object\":\"chat.completion.chunk\"}\n\n\
    data: {\"choices\":[{\"delta\":{\"content\":\"\",\"role\":\"assistant\"},\"finish_reason\":\"tool_calls\",\"index\":0,\"logprobs\":null}],\"created\":0,\"id\":\"fake#\",\"model\":\"z-ai/glm-5.3-flash\",\"object\":\"chat.completion.chunk\"}\n\n\
    data: {\"choices\":[],\"id\":\"fake#\",\"object\":\"chat.completion.chunk\",\"usage\":{\"completion_tokens\":13,\"cost\":0.0,\"prompt_tokens\":45,\"prompt_tokens_details\":{\"cache_write_tokens\":0,\"cached_tokens\":0},\"total_tokens\":58}}\n\n\
    data: [DONE]\n\n";

/// The agent's bytes of Finite Private's streamed tool call (prompt 40,
/// completion 12), ids masked.
const STREAMED_PRIVATE: &str = "\
    data: {\"choices\":[{\"delta\":{\"content\":\"\",\"role\":\"assistant\"},\"finish_reason\":null,\"index\":0,\"logprobs\":null}],\"created\":0,\"id\":\"fake#\",\"model\":\"glm-5-3-flash\",\"object\":\"chat.completion.chunk\"}\n\n\
    data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"function\":{\"arguments\":\"{\\\"command\\\":\\\"echo private\\\"}\",\"name\":\"terminal\"},\"id\":\"call_#\",\"index\":0,\"type\":\"function\"}]},\"finish_reason\":null,\"index\":0,\"logprobs\":null}],\"created\":0,\"id\":\"fake#\",\"model\":\"glm-5-3-flash\",\"object\":\"chat.completion.chunk\"}\n\n\
    data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\",\"index\":0,\"logprobs\":null}],\"created\":0,\"id\":\"fake#\",\"model\":\"glm-5-3-flash\",\"object\":\"chat.completion.chunk\"}\n\n\
    data: {\"choices\":[],\"created\":0,\"id\":\"fake#\",\"model\":\"glm-5-3-flash\",\"object\":\"chat.completion.chunk\",\"usage\":{\"completion_tokens\":12,\"prompt_tokens\":40,\"prompt_tokens_details\":null,\"total_tokens\":52}}\n\n\
    data: [DONE]\n\n";

/// A streamed answer's data lines, `[DONE]` left out.
fn lines(text: &str) -> Vec<Value> {
    text.lines().filter_map(|l| l.strip_prefix("data: ")).filter(|d| *d != "[DONE]").filter_map(|d| serde_json::from_str(d).ok()).collect()
}

pub fn finite_private(s: &mut Suite, _: &Api) -> Result<()> {
    if !s.section("finite-private", &[crate::Need::Fakes, crate::Need::Node, crate::Need::Levers]) {
        return Ok(());
    }
    s.stop()?;
    let api = s.start_as_private_tier()?;
    s.ai.accept_key(FINITE_PRIVATE_KEY);
    s.ai.accept_key_for(TINFOIL, TINFOIL_KEY);
    s.ai.accept_key_for(TRANSCRIBER, TRANSCRIPTION_KEY);
    s.ai.clear_script();
    let checked = checks(s, &api);
    s.ai.clear_script();
    s.ai.down(&[]);
    s.ai.transcripts(false);
    let tiered = tier_checks(s, &api);
    s.ai.clear_script();
    let transcribed = transcription_checks(s, &api);
    // its transcriptions on a slot that is not private: refused
    s.stop()?;
    let api = s.start_as_private_tier_open_ears()?;
    let refused = open_ears_checks(s, &api);
    // the node as the lanes after it expect it: every tier on Workers AI
    s.ai.clear_script();
    s.ai.down(&[]);
    s.ai.transcripts(false);
    s.stop()?;
    s.start(false)?;
    checked.and(tiered).and(transcribed).and(refused)
}

/// A node shaped as the private tier, its transcription slot Workers AI's
/// Whisper, which is not private: an agent's memo is refused, saying why,
/// sent to no model and charged nothing (`Models::transcription_refused`).
fn open_ears_checks(s: &mut Suite, api: &Api) -> Result<()> {
    let owner = api.person()?;
    let owner_id = api.identity(&owner)?;
    let hand = Keys::generate();
    let reg = "/api/identities";
    let r = api.signed(&owner, "POST", reg, Some(&json!({ "kind": "agent", "proof": api.proof(&hand, "POST", reg, &owner) })))?;
    anyhow::ensure!(r.status == 200, "an agent of the owner's: {r}");
    let memo = fragment_fakes::workers_ai::spoken_wav("hello from a voice memo", 3);
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    let r = transcription_call(api, &hand, &[("model", "whisper"), ("response_format", "json")], &memo)?;
    s.ok(
        "a deployment with a private route and a transcription slot that is not private refuses a memo, 403, saying why: it reaches no model and is charged nothing",
        r.status == 403 && r.message().contains("not private") && s.ai.calls().len() == calls && entries(api, &owner_id, "aig:").len() == before,
        json!({ "status": r.status, "message": r.message(), "calls": s.ai.calls().len() - calls, "entries": entries(api, &owner_id, "aig:") }),
    );
    Ok(())
}

/// The private tier's transcriptions (the module's doc), on a node of its
/// shape.
fn transcription_checks(s: &mut Suite, api: &Api) -> Result<()> {
    use base64::Engine;
    use fragment_core::transcribe::COST;
    let wait = Duration::from_secs(40);
    let owner = api.person()?;
    let owner_id = api.identity(&owner)?;
    let hand = Keys::generate();
    let reg = "/api/identities";
    let r = api.signed(&owner, "POST", reg, Some(&json!({ "kind": "agent", "proof": api.proof(&hand, "POST", reg, &owner) })))?;
    anyhow::ensure!(r.status == 200, "an agent of the owner's: {r}");
    let aig = || entries(api, &owner_id, "aig:");
    // the node's book, and what its slot's seconds cost at the dollars a
    // minute it names, in sixtieths of a micro-dollar
    let models = crate::private_tier_models(&s.ai.node().url).to_string();
    let parsed = Models::parse(Some(&models), &PriceBook::defaults(), true).expect("the node's models");
    let mut book = parsed.priced(PriceBook::defaults());
    book.keys.extend(parsed.cost_keys());
    let micros = |usd: f64| (usd * 1e6).round() as u64;
    let sixtieths = |n: u64| n * micros(crate::TRANSCRIPTION_AUDIO_MINUTE) + 60 * micros(crate::TRANSCRIPTION_REQUEST);
    let seconds = |n: u64| Usage::Key { key: COST.into(), units: sixtieths(n) };
    let charge = |usage: &Usage| book.price(usage).expect("the node's book prices its slot's cost").charge;
    let settled_at = |before: usize, n: u64| {
        let now = aig();
        now.len() == before + 1 && now.iter().any(|e| charged(e) == Some(charge(&seconds(n))) && usage(e)["kind"] == "key" && usage(e)["key"] == COST && usage(e)["units"] == sixtieths(n))
    };
    let memo = fragment_fakes::workers_ai::spoken_wav("hello from a voice memo", 3);
    let slot_key = format!("Bearer {TRANSCRIPTION_KEY}");

    // ---- a memo on the slot's API: OpenAI's form at its base_url, its model and key
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    let r = transcription_call(api, &hand, &[("model", "whisper"), ("response_format", "json"), ("language", "de")], &memo)?;
    let made = s.ai.calls()[calls..].to_vec();
    let sent = made.len() == 1 && {
        let c = &made[0];
        c.face == Face::OpenAi
            && c.model == TRANSCRIBER
            && c.authorization.as_deref() == Some(slot_key.as_str())
            && c.body["response_format"] == "verbose_json"
            && c.body["language"] == "de"
            && c.body["file"] == base64::engine::general_purpose::STANDARD.encode(&memo)
            && (c.body["filename"].clone(), c.body["content_type"].clone()) == (json!("memo.wav"), json!("audio/wav"))
    };
    let settled = s.eventually(wait, || settled_at(before, 3));
    s.ok(
        "a voice memo on a private OpenAI-compatible transcription slot is OpenAI's form at its base_url (its model, never `whisper`; its own key; the audio and its name as they came; the language passed on), answered in OpenAI's shape and charged at the slot's dollars a minute for the 3 s it heard and its price a request",
        r.status == 200 && r.body == json!({ "text": "hello from a voice memo" }) && sent && settled,
        json!({ "status": r.status, "answer": r.text, "made": made.iter().map(|c| json!({ "face": format!("{:?}", c.face), "model": c.model, "format": c.body["response_format"], "keyed": c.authorization.as_deref() == Some(slot_key.as_str()) })).collect::<Vec<_>>(), "charge": charge(&seconds(3)), "entries": aig() }),
    );
    let r = transcription_call(api, &hand, &[("model", "whisper"), ("response_format", "text")], &memo)?;
    s.ok("asked for text, it answers the text alone", r.status == 200 && r.text == "hello from a voice memo", json!({ "status": r.status, "answer": r.text }));
    s.eventually(wait, || aig().len() == before + 2);

    // ---- a memo of digital silence: no words, before anything is sent
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    let mut heard = Vec::new();
    for (what, audio) in SILENT_MEMOS {
        let r = transcription_call(api, &hand, &[("model", "whisper")], audio)?;
        heard.push(json!({ "memo": what, "status": r.status, "answer": r.text }));
    }
    let r = transcription_call(api, &hand, &[("model", "whisper"), ("response_format", "text")], SILENT_MEMOS[0].1)?;
    heard.push(json!({ "memo": "as text", "status": r.status, "answer": r.text }));
    let empty = |h: &Value| h["status"] == 200 && h["answer"] == if h["memo"] == "as text" { "" } else { r#"{"text":""}"# };
    s.ok(
        "a memo of digital silence (WebM/Opus, Ogg/Opus, MP4/AAC, fragmented or Apple's) is no words, as Workers AI's filter hears it: answered empty, sent to no model (where Whisper would make up \"Thank you.\"), charged nothing",
        heard.iter().all(empty) && s.ai.calls().len() == calls && aig().len() == before,
        json!({ "heard": heard, "calls": s.ai.calls().len() - calls, "entries": aig() }),
    );

    // ---- its API short of capacity a moment: asked once more, charged once
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.fail_next(&[429]);
    let r = transcription_call(api, &hand, &[("model", "whisper")], &memo)?;
    let settled = s.eventually(wait, || settled_at(before, 3));
    s.ok(
        "a transcription its API refuses for capacity (429) is asked once more, heard, and charged once",
        r.status == 200 && s.ai.calls().len() == calls + 2 && settled,
        json!({ "status": r.status, "calls": s.ai.calls().len() - calls, "entries": aig() }),
    );

    // ---- its API redirecting elsewhere: never followed, so the slot's key
    // and the memo reach no other server, and nothing is charged
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.redirect_next(&format!("{}{}", s.ai.node().url, fragment_fakes::workers_ai::REDIRECTED_PATH));
    let r = transcription_call(api, &hand, &[("model", "whisper")], &memo)?;
    let made = s.ai.calls()[calls..].to_vec();
    s.ok(
        "a redirect from its API is not followed: the slot's key and the memo go to its base_url alone, the redirect passed on as its answer, nothing charged",
        r.status == 307 && made.len() == 1 && made[0].model == TRANSCRIBER && !made.iter().any(|c| c.model == fragment_fakes::workers_ai::REDIRECTED) && aig().len() == before,
        json!({ "status": r.status, "made": made.iter().map(|c| json!({ "model": c.model, "keyed": c.authorization.is_some() })).collect::<Vec<_>>(), "entries": aig() }),
    );

    // ---- a refusal of the request: passed through, charged nothing
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.fail_next(&[400]);
    let r = transcription_call(api, &hand, &[("model", "whisper")], &memo)?;
    s.ok(
        "its API's refusal is passed through, sent once, and nothing is charged",
        r.status == 400 && s.ai.calls().len() == calls + 1 && aig().len() == before,
        json!({ "status": r.status, "calls": s.ai.calls().len() - calls, "entries": aig() }),
    );
    Ok(())
}

/// The private tier's checks (the module's doc), on a node of its shape.
fn tier_checks(s: &mut Suite, api: &Api) -> Result<()> {
    let wait = Duration::from_secs(40);
    let owner = api.person()?;
    let owner_id = api.identity(&owner)?;
    let hand = Keys::generate();
    let reg = "/api/identities";
    let r = api.signed(&owner, "POST", reg, Some(&json!({ "kind": "agent", "proof": api.proof(&hand, "POST", reg, &owner) })))?;
    anyhow::ensure!(r.status == 200, "an agent of the owner's: {r}");
    let aig = || entries(api, &owner_id, "aig:");
    let tried = |s: &Suite, from: usize| s.ai.calls()[from..].iter().map(|c| (c.face, c.model.clone())).collect::<Vec<_>>();
    let fell = || vec![(Face::OpenAi, PRIVATE.to_string()), (Face::OpenAi, TINFOIL.to_string())];
    // the node's book: the defaults, and Tinfoil's slot at the price it names
    let models = crate::private_tier_models(&s.ai.node().url).to_string();
    let book = Models::parse(Some(&models), &PriceBook::defaults(), true).expect("the node's models").priced(PriceBook::defaults());
    let charge = |usage: &Usage| book.price(usage).expect("the node's book prices its models").charge;
    let (private_key, tinfoil_key) = (format!("Bearer {FINITE_PRIVATE_KEY}"), format!("Bearer {TINFOIL_KEY}"));
    let settled_as = |before: usize, model: &str, micros: i64| {
        let now = aig();
        now.len() == before + 1 && now.iter().any(|e| charged(e) == Some(micros) && usage(e)["model"] == model)
    };

    // ---- Finite Private's failure before answering: once more on Tinfoil, with Tinfoil's key
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.fail_next(&[429]);
    s.ai.set_usage(&[Used { prompt: 60, cached: 0, completion: 25 }]);
    let r = api.signed(&hand, "POST", ROUTE, Some(&chat("cheap", false)))?;
    let made = s.ai.calls()[calls..].to_vec();
    let priced = charge(&tokens(TINFOIL, 60, 25));
    let settled = s.eventually(wait, || settled_as(before, TINFOIL, priced));
    s.ok(
        "a call Finite Private answers 429 is made once more, the same, on Tinfoil's DeepSeek V4.1 Flash, carrying Tinfoil's key and not Finite Private's",
        r.status == 200
            && r.body["choices"][0]["message"]["content"] == "echo: hello"
            && tried(s, calls) == fell()
            && made.len() == 2
            && made[0].authorization.as_deref() == Some(private_key.as_str())
            && made[1].authorization.as_deref() == Some(tinfoil_key.as_str())
            && made[0].body["messages"] == made[1].body["messages"]
            && made[1].body["model"] == TINFOIL,
        json!({ "status": r.status, "tried": format!("{:?}", tried(s, calls)), "keys": made.iter().map(|c| c.authorization.as_ref().map(String::len)).collect::<Vec<_>>() }),
    );
    s.ok("charged once, at the list price Tinfoil's slot names (the book's fee and margin on it)", settled, json!({ "charge": priced, "entries": aig() }));
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.down(&[PRIVATE]);
    s.ai.set_usage(&[Used { prompt: 70, cached: 40, completion: 12 }]);
    let r = api.signed(&hand, "POST", ROUTE, Some(&chat("cheap", true)))?;
    s.ai.down(&[]);
    let last = lines(&r.text).last().cloned().unwrap_or_default();
    let priced = charge(&cached(TINFOIL, 30, 40, 12));
    let settled = s.eventually(wait, || settled_as(before, TINFOIL, priced));
    s.ok(
        "a streamed call whose Finite Private model is down falls back the same, streamed in OpenAI's shape, its cached tokens charged at Tinfoil's cached price",
        r.status == 200 && last["choices"] == json!([]) && last["usage"]["completion_tokens"] == 12 && tried(s, calls) == fell() && settled,
        json!({ "status": r.status, "tried": format!("{:?}", tried(s, calls)), "last": last, "charge": priced, "entries": aig() }),
    );

    // ---- the route's `fallback` (Hermes' own switch): on Tinfoil
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.set_usage(&[Used { prompt: 30, cached: 0, completion: 10 }]);
    let r = api.signed(&hand, "POST", ROUTE, Some(&chat("fallback", false)))?;
    let call = s.ai.calls().get(calls).cloned();
    let settled = s.eventually(wait, || settled_as(before, TINFOIL, charge(&tokens(TINFOIL, 30, 10))));
    s.ok(
        "`fallback` runs on Tinfoil's DeepSeek V4.1 Flash with Tinfoil's key, charged at its price",
        r.status == 200 && tried(s, calls) == [(Face::OpenAi, TINFOIL.to_string())] && call.is_some_and(|c| c.authorization.as_deref() == Some(tinfoil_key.as_str())) && settled,
        format!("{} {:?}", r.status, tried(s, calls)),
    );
    let r = api.signed(&hand, "GET", "/api/models/v1/models", None)?;
    let listed: Vec<&str> = r.body["data"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str()).collect();
    s.ok(
        "the route lists its ids, each once, its routes' own models first, then each slot's by its name, and nothing of their prices or where each runs (no base URL, no routing)",
        r.status == 200 && listed == [PRIVATE, ROUTED, FLASH, TINFOIL, ROUTED_DEEP] && !r.text.contains("price") && !r.text.contains("/v1") && !r.text.contains("zdr"),
        &r,
    );

    // ---- Standard (the medium tier): within its own route, never Tinfoil
    let as_standard = |body: Value| Call {
        method: "POST",
        url: format!("{}{ROUTE}", api.base),
        body: Some(body.to_string().into_bytes()),
        content_type: Some("application/json"),
        keys: Some(&hand),
        extra: vec![("x-fragment-tier", "medium".into())],
        ..Call::default()
    };
    let standard_fell = || vec![(Face::OpenAi, ROUTED.to_string()), (Face::WorkersAi, FLASH.to_string())];
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.fail_next(&[429]);
    s.ai.set_usage(&[Used { prompt: 50, cached: 0, completion: 20 }]);
    let r = api.signed(&hand, "POST", ROUTE, Some(&chat("medium", false)))?;
    let settled = s.eventually(wait, || settled_as(before, FLASH, charge(&tokens(FLASH, 50, 20))));
    s.ok(
        "a Standard call OpenRouter answers 429 is made once more on its route's own fallback, Workers AI's DeepSeek V4.1 Flash, never Tinfoil, and charged at Workers AI's price",
        r.status == 200 && tried(s, calls) == standard_fell() && settled,
        json!({ "status": r.status, "tried": format!("{:?}", tried(s, calls)), "entries": aig().len() - before }),
    );
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.set_usage(&[Used { prompt: 30, cached: 0, completion: 10 }]);
    let r = api.call(as_standard(chat("fallback", false)))?;
    let settled = s.eventually(wait, || settled_as(before, FLASH, charge(&tokens(FLASH, 30, 10))));
    s.ok(
        "a Standard agent's `fallback` (its tier said) is its route's, Workers AI's DeepSeek V4.1 Flash",
        r.status == 200 && tried(s, calls) == [(Face::WorkersAi, FLASH.to_string())] && settled,
        format!("{} {:?}", r.status, tried(s, calls)),
    );
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.set_usage(&[Used { prompt: 30, cached: 0, completion: 10 }]);
    let r = api.call(as_standard(chat(TINFOIL, false)))?;
    let settled = s.eventually(wait, || settled_as(before, TINFOIL, charge(&tokens(TINFOIL, 30, 10))));
    s.ok(
        "a Standard agent naming Tinfoil's model by its id runs that model, with Tinfoil's key, not its route's fallback: an id is a model, only the aliases follow a route",
        r.status == 200 && tried(s, calls) == [(Face::OpenAi, TINFOIL.to_string())] && settled,
        format!("{} {:?}", r.status, tried(s, calls)),
    );

    // ---- Deep (Paul, 2026-10-27): a delegate names its tier's Deep by its id, thinking at `max`
    let as_tier = |tier: &'static str, body: Value| Call {
        method: "POST",
        url: format!("{}{ROUTE}", api.base),
        body: Some(body.to_string().into_bytes()),
        content_type: Some("application/json"),
        keys: Some(&hand),
        extra: vec![("x-fragment-tier", tier.into())],
        ..Call::default()
    };
    let delegated = |model: &str| json!({ "model": model, "stream": false, "reasoning_effort": "max", "max_tokens": 60_000, "messages": [{ "role": "user", "content": "build it" }] });
    let deep_cap = u64::from(crate::DEEP_MAX_TOKENS);
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.set_usage(&[Used { prompt: 400, cached: 100, completion: 300 }]);
    let r = api.call(as_tier("cheap", delegated(TINFOIL)))?;
    let call = s.ai.calls().get(calls).cloned();
    let settled = s.eventually(wait, || settled_as(before, TINFOIL, charge(&cached(TINFOIL, 300, 100, 300))));
    s.ok(
        "a Private delegate naming its Deep's id runs Tinfoil's DeepSeek V4.1 Flash with Tinfoil's key, at `max` and Deep's cap of 32,768 tokens, charged at Tinfoil's price",
        r.status == 200
            && tried(s, calls) == [(Face::OpenAi, TINFOIL.to_string())]
            && call.as_ref().is_some_and(|c| c.authorization.as_deref() == Some(tinfoil_key.as_str()) && c.body["reasoning_effort"] == "max" && c.body["max_tokens"] == deep_cap)
            && settled,
        json!({ "status": r.status, "tried": format!("{:?}", tried(s, calls)), "body": call.map(|c| c.body) }),
    );
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.fail_next(&[503]);
    s.ai.set_usage(&[Used { prompt: 400, cached: 0, completion: 300 }]);
    let r = api.call(as_tier("cheap", delegated(TINFOIL)))?;
    let made = s.ai.calls()[calls..].to_vec();
    let settled = s.eventually(wait, || settled_as(before, PRIVATE, charge(&tokens(PRIVATE, 400, 300))));
    s.ok(
        "Private's Deep answering 503 is made once more on Private's Fast, with its key and smaller token cap: within Private, never out of it",
        r.status == 200
            && tried(s, calls) == [(Face::OpenAi, TINFOIL.to_string()), (Face::OpenAi, PRIVATE.to_string())]
            && made.get(1).is_some_and(|c| c.authorization.as_deref() == Some(private_key.as_str()) && c.body["reasoning_effort"] == "max" && c.body["max_tokens"] == fragment_core::models::MAX_TOKENS)
            && made[0].body["max_tokens"] == deep_cap
            && made[0].body["messages"] == made[1].body["messages"]
            && settled,
        json!({ "status": r.status, "tried": format!("{:?}", tried(s, calls)) }),
    );
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.set_usage(&[Used { prompt: 400, cached: 100, completion: 300 }]);
    let r = api.call(as_tier("medium", delegated(ROUTED_DEEP)))?;
    let call = s.ai.calls().get(calls).cloned();
    let settled = s.eventually(wait, || settled_as(before, ROUTED_DEEP, charge(&cached(ROUTED_DEEP, 300, 100, 300))));
    s.ok(
        "a Standard delegate naming its Deep's id runs OpenRouter's DeepSeek V4.1 Flash under its own routing, at `max` and Deep's cap, charged at its slot's ceiling",
        r.status == 200
            && tried(s, calls) == [(Face::OpenAi, ROUTED_DEEP.to_string())]
            && call.as_ref().is_some_and(|c| c.body["provider"] == crate::openrouter_deep_routing()["provider"] && c.body["reasoning_effort"] == "max" && c.body["max_tokens"] == deep_cap && c.authorization.as_deref() == Some(private_key.as_str()))
            && settled,
        json!({ "status": r.status, "tried": format!("{:?}", tried(s, calls)), "body": call.map(|c| c.body) }),
    );
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.fail_next(&[429]);
    s.ai.set_usage(&[Used { prompt: 400, cached: 0, completion: 300 }]);
    let r = api.call(as_tier("medium", delegated(ROUTED_DEEP)))?;
    let made = s.ai.calls()[calls..].to_vec();
    let settled = s.eventually(wait, || settled_as(before, FLASH, charge(&tokens(FLASH, 400, 300))));
    s.ok(
        "Standard's Deep answering 429 is made once more on Standard's Cloudflare, never Tinfoil",
        r.status == 200 && tried(s, calls) == [(Face::OpenAi, ROUTED_DEEP.to_string()), (Face::WorkersAi, FLASH.to_string())]
            && made.get(1).is_some_and(|c| c.body["max_tokens"] == fragment_core::models::MAX_TOKENS)
            && settled,
        json!({ "status": r.status, "tried": format!("{:?}", tried(s, calls)) }),
    );
    // A smaller request stays smaller on both tries, even when Fast's
    // fallback has Deep's larger cap.
    for (tier, model, cap) in [("cheap", TINFOIL, 512), ("medium", ROUTED_DEEP, 512), ("cheap", PRIVATE, 512)] {
        let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
        let mut body = delegated(model);
        body["max_tokens"] = json!(cap);
        s.ai.fail_next(&[503]);
        let r = api.call(as_tier(tier, body))?;
        let made = s.ai.calls()[calls..].to_vec();
        let once = s.eventually(wait, || aig().len() == before + 1);
        s.ok(
            &format!("{tier}'s {model} fallback never raises the caller's smaller token limit"),
            r.status == 200 && made.len() == 2 && made.iter().all(|c| c.body["max_tokens"] == cap) && once,
            json!({ "status": r.status, "tried": format!("{:?}", tried(s, calls)) }),
        );
    }

    // ---- `vision` on Finite Private, falling back to Tinfoil's, which reads images
    let png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
    let look = json!({ "model": "vision", "messages": [{ "role": "user", "content": [{ "type": "text", "text": "what is this?" }, { "type": "image_url", "image_url": { "url": png } }] }] });
    let image_of = |c: &fragment_fakes::workers_ai::AiCall| c.body["messages"][0]["content"][1]["image_url"]["url"].as_str() == Some(png);
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.set_usage(&[Used { prompt: 900, cached: 0, completion: 40 }]);
    let r = api.signed(&hand, "POST", ROUTE, Some(&look))?;
    let call = s.ai.calls().get(calls).cloned();
    let settled = s.eventually(wait, || settled_as(before, PRIVATE, charge(&tokens(PRIVATE, 900, 40))));
    s.ok(
        "`vision` runs on Finite Private with its key, the image sent as it came, charged at its price",
        r.status == 200 && tried(s, calls) == [(Face::OpenAi, PRIVATE.to_string())] && call.is_some_and(|c| image_of(&c) && c.authorization.as_deref() == Some(private_key.as_str())) && settled,
        json!({ "status": r.status, "tried": format!("{:?}", tried(s, calls)), "answer": r.body }),
    );
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.fail_next(&[503]);
    s.ai.set_usage(&[Used { prompt: 900, cached: 0, completion: 40 }]);
    let r = api.signed(&hand, "POST", ROUTE, Some(&look))?;
    let made = s.ai.calls()[calls..].to_vec();
    let settled = s.eventually(wait, || settled_as(before, TINFOIL, charge(&tokens(TINFOIL, 900, 40))));
    s.ok(
        "a `vision` call Finite Private answers 503 is made once more on Tinfoil's DeepSeek V4.1 Flash, whose slot says it reads images: the same image, Tinfoil's key, charged at its price",
        r.status == 200 && tried(s, calls) == fell() && made.iter().all(image_of) && made.get(1).is_some_and(|c| c.authorization.as_deref() == Some(tinfoil_key.as_str())) && settled,
        json!({ "status": r.status, "tried": format!("{:?}", tried(s, calls)), "entries": aig().len() - before }),
    );
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.set_usage(&[Used { prompt: 900, cached: 0, completion: 40 }]);
    let r = api.call(as_standard(look.clone()))?;
    let call = s.ai.calls().get(calls).cloned();
    let settled = s.eventually(wait, || settled_as(before, FLASH, charge(&tokens(FLASH, 900, 40))));
    s.ok(
        "a Standard agent's `vision` (its tier said) runs on its route's, Workers AI's DeepSeek V4.1 Flash, the image sent as it came, never Finite Private",
        r.status == 200 && tried(s, calls) == [(Face::WorkersAi, FLASH.to_string())] && call.is_some_and(|c| c.body["messages"][0]["content"][1]["image_url"]["url"].as_str() == Some(png)) && settled,
        json!({ "status": r.status, "tried": format!("{:?}", tried(s, calls)) }),
    );

    // ---- Tinfoil's key refused: the call's failure, charged nothing, said aloud
    let (calls, before, alarms) = (s.ai.calls().len(), aig().len(), logged(s, "model.platform-key"));
    s.ai.accept_key_for(TINFOIL, "tk_another");
    s.ai.fail_next(&[503]);
    let r = api.signed(&hand, "POST", ROUTE, Some(&chat("cheap", false)))?;
    s.ai.accept_key_for(TINFOIL, TINFOIL_KEY);
    let loud = s.eventually(wait, || logged(s, "model.platform-key") > alarms);
    s.ok(
        "when Finite Private answers 503 and Tinfoil refuses its key (401), Tinfoil's refusal is the call's, after two tries and no more, nothing is charged, and its key's trouble is logged aloud",
        r.status == 401 && tried(s, calls) == fell() && loud && aig().len() == before,
        json!({ "status": r.status, "tried": format!("{:?}", tried(s, calls)), "loud": loud, "answer": r.text }),
    );

    // ---- a job's text step: on Finite Private, falling back to Tinfoil
    let name = s.named(api, &owner, "tier")?;
    let c = s.create(api, &owner, &name)?;
    ship(s, &c, LEDGER_APP, LEDGER_JSON);
    s.eventually(wait, || api.op(&owner, &name, "notes", "q", json!({})).is_ok_and(|r| r.status == 200));
    let calls = s.ai.calls().len();
    s.ai.fail_next(&[502]);
    s.ai.set_usage(&[Used { prompt: 1_000, cached: 0, completion: 500 }]);
    let r = api.op(&owner, &name, "summarize", "tier-1", json!({ "text": "the notes", "tier": "cheap" }))?;
    let run = settle(api, &owner, &name, started(&r), &["succeeded", "held"], wait);
    let made = s.ai.calls()[calls..].to_vec();
    s.ok(
        "a job's `ai.text` whose Finite Private answers 502 is answered by Tinfoil's DeepSeek V4.1 Flash with Tinfoil's key, once, and costs that call at its price",
        run["status"] == "succeeded"
            && run["output"]["text"] == "echo: the notes"
            && run["output"]["model"] == TINFOIL
            && tried(s, calls) == fell()
            && made.get(1).is_some_and(|c| c.authorization.as_deref() == Some(tinfoil_key.as_str()))
            && run["costMicros"] == charge(&tokens(TINFOIL, 1_000, 500)),
        json!({ "run": run, "tried": format!("{:?}", tried(s, calls)) }),
    );
    let calls = s.ai.calls().len();
    s.ai.fail_next(&[502]);
    s.ai.set_usage(&[Used { prompt: 800, cached: 0, completion: 300 }]);
    let r = api.op(&owner, &name, "summarize", "tier-2", json!({ "text": "the standard notes", "tier": "medium" }))?;
    let run = settle(api, &owner, &name, started(&r), &["succeeded", "held"], wait);
    s.ok(
        "a job's `ai.text` on Standard whose OpenRouter answers 502 is answered by its route's fallback, Workers AI's DeepSeek V4.1 Flash, and costs that call",
        run["status"] == "succeeded" && run["output"]["model"] == FLASH && tried(s, calls) == standard_fell() && run["costMicros"] == charge(&tokens(FLASH, 800, 300)),
        json!({ "run": run, "tried": format!("{:?}", tried(s, calls)) }),
    );

    // ---- videos: made where the tiers are private, as images are (Paul, 2026-10-31)
    let calls = s.ai.calls().len();
    let r = api.op(&owner, &name, "film", "video-private", json!({ "prompt": "waves", "path": "video/waves.mp4" }))?;
    let run = settle(api, &owner, &name, started(&r), &["succeeded", "held"], wait);
    let made = s.ai.calls().into_iter().skip(calls).filter(|c| c.model == fragment_fakes::workers_ai::VIDEO_MODEL).count();
    s.ok(
        "a deployment whose tiers are private makes videos as it makes images: one call, its MP4 written, its seconds charged at 720P's price",
        run["status"] == "succeeded" && run["output"]["mediaType"] == "video/mp4" && made == 1 && run["costMicros"].as_i64() == Some(charge(&tokens("alibaba/hh1-t2v@720P", 0, 5_000))),
        json!({ "run": run, "made": made }),
    );

    // ---- embeddings: Private's tier is private and its embeddings slot is not (none is named)
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    let r = api.signed(&hand, "POST", "/api/models/v1/embeddings", Some(&json!({ "input": "the standard notes" })))?;
    s.ok(
        "a deployment whose tiers are private embeds nothing on a slot that is not: 403, saying why, nothing sent or charged",
        r.status == 403 && r.message().contains("not private") && s.ai.calls().len() == calls && quiet(api, &owner_id, "aig:") == before,
        &r,
    );
    Ok(())
}

fn checks(s: &mut Suite, api: &Api) -> Result<()> {
    let wait = Duration::from_secs(40);
    let owner = api.person()?;
    let owner_id = api.identity(&owner)?;
    let hand = Keys::generate();
    let reg = "/api/identities";
    let r = api.signed(&owner, "POST", reg, Some(&json!({ "kind": "agent", "proof": api.proof(&hand, "POST", reg, &owner) })))?;
    anyhow::ensure!(r.status == 200, "an agent of the owner's: {r}");
    let aig = || entries(api, &owner_id, "aig:");
    // each call since `from`: the face it reached, and its model
    let tried = |s: &Suite, from: usize| s.ai.calls()[from..].iter().map(|c| (c.face, c.model.clone())).collect::<Vec<_>>();
    let private = |n: usize| vec![(Face::OpenAi, PRIVATE.to_string()); n];
    let routed = |n: usize| vec![(Face::OpenAi, ROUTED.to_string()); n];
    let fell = || vec![(Face::OpenAi, PRIVATE.to_string()), (Face::OpenAi, TINFOIL.to_string())];
    let fell_from_routed = || vec![(Face::OpenAi, ROUTED.to_string()), (Face::WorkersAi, FLASH.to_string())];
    let routing = crate::openrouter_routing();
    // what a usage is charged here: the node's book is the defaults,
    // OpenRouter's slot at its ceiling and Tinfoil's at its list, from its
    // config (`Models::priced`)
    let models = crate::private_tier_models(&s.ai.node().url).to_string();
    let book = Models::parse(Some(&models), &PriceBook::defaults(), true).expect("the node's models").priced(PriceBook::defaults());
    let charge = |usage: &Usage| book.price(usage).expect("the node's book prices its models").charge;
    let platform_key = format!("Bearer {FINITE_PRIVATE_KEY}");
    // the one new row since `before`, charged `micros` from its usage, on `model`
    let settled_as = |before: usize, model: &str, micros: i64| {
        let now = aig();
        now.len() == before + 1 && now.iter().any(|e| charged(e) == Some(micros) && usage(e)["model"] == model)
    };

    // ---- each tier on Finite Private, with the platform's key alone
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.set_usage(&[Used { prompt: 50, cached: 0, completion: 20 }]);
    let r = api.signed(&hand, "POST", ROUTE, Some(&chat("cheap", false)))?;
    let call = s.ai.calls().get(calls).cloned();
    let priced = charge(&tokens(PRIVATE, 50, 20));
    let settled = s.eventually(wait, || settled_as(before, PRIVATE, priced));
    s.ok(
        "a cheap call runs on Finite Private (its model by its id there), answered in OpenAI's shape, and is charged on its payer's ledger at its price",
        r.status == 200 && r.body["choices"][0]["message"]["content"] == "echo: hello" && tried(s, calls) == private(1) && call.as_ref().is_some_and(|c| c.body["model"] == PRIVATE) && settled,
        json!({ "status": r.status, "answer": r.body, "tried": format!("{:?}", tried(s, calls)), "entries": aig().len() - before }),
    );
    s.ok(
        "it carries the platform's Finite Private key and nothing of the agent's: no signature, no gateway metadata",
        call.as_ref().is_some_and(|c| c.authorization.as_deref() == Some(platform_key.as_str()) && c.metadata.is_null() && c.affinity.is_none() && c.body["reasoning_effort"] == "low" && c.body["max_tokens"] == 16_384 && c.body.get("provider").is_none()),
        format!("{:?}", call.map(|c| (c.metadata, c.affinity, c.body["reasoning_effort"].clone(), c.body.get("provider").cloned(), c.authorization.map(|a| a.len())))),
    );

    // ---- the medium tier on OpenRouter, its slot's provider routing over the agent's own
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.set_usage(&[Used { prompt: 70, cached: 40, completion: 20 }]);
    let mut asked = chat("medium", false);
    asked["provider"] = json!({ "zdr": false, "order": ["somewhere-dear"] });
    asked["temperature"] = json!(0.3);
    // how hard it thinks: `max`, the dearest, passes as sent (a Deep call's)
    asked["reasoning_effort"] = json!("max");
    asked["plugins"] = json!([{ "id": "web" }]);
    asked["web_search_options"] = json!({ "search_context_size": "high" });
    asked["models"] = json!(["anthropic/claude-opus-5.5"]);
    let r = api.signed(&hand, "POST", ROUTE, Some(&asked))?;
    let call = s.ai.calls().get(calls).cloned();
    let priced = charge(&cached(ROUTED, 30, 40, 20));
    let settled = s.eventually(wait, || settled_as(before, ROUTED, priced));
    s.ok(
        "a medium call runs on OpenRouter's GLM-5.3 Flash with the platform's key, carrying its slot's provider routing in place of the agent's, the agent's temperature and reasoning effort as it sent them (max, the dearest) and none of its extras (plugins, web search, other models), and is charged at OpenRouter's price, its cached tokens told",
        r.status == 200
            && tried(s, calls) == routed(1)
            && call.as_ref().is_some_and(|c| {
                c.body["provider"] == routing["provider"]
                    && c.body["temperature"] == 0.3
                    && c.body["reasoning_effort"] == "max"
                    && ["plugins", "web_search_options", "models"].iter().all(|k| c.body.get(*k).is_none())
                    && c.body["model"] == ROUTED
                    && c.authorization.as_deref() == Some(platform_key.as_str())
            })
            && settled,
        json!({ "status": r.status, "tried": format!("{:?}", tried(s, calls)), "body": call.map(|c| c.body), "entries": aig().len() - before }),
    );
    // streamed, calling a tool: charged from OpenRouter's accounting frame
    s.ai.transcripts(true);
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.set_usage(&[Used { prompt: 45, cached: 0, completion: 13 }]);
    let tools = json!([{ "type": "function", "function": { "name": "terminal", "parameters": { "type": "object" } } }]);
    let run = json!({ "model": "medium", "stream": true, "tools": tools, "messages": [{ "role": "user", "content": "[paul] run: echo routed" }] });
    let r = api.signed(&hand, "POST", ROUTE, Some(&run))?;
    s.ai.transcripts(false);
    let streamed = lines(&r.text);
    let called = streamed.iter().find_map(|l| l["choices"][0]["delta"]["tool_calls"][0]["function"]["name"].as_str().map(str::to_string));
    let last = streamed.last().cloned().unwrap_or_default();
    let shaped = streamed.iter().filter(|l| l["choices"].as_array().is_some_and(|c| !c.is_empty())).all(|l| l.get("usage").is_none()) && last["choices"] == json!([]) && last["usage"]["completion_tokens"] == 13;
    let call = s.ai.calls().get(calls).cloned();
    let priced = charge(&tokens(ROUTED, 45, 13));
    let settled = s.eventually(wait, || settled_as(before, ROUTED, priced));
    s.ok(
        "a streamed medium call on OpenRouter calls its tool, carrying the routing and the tools, reaches the agent in OpenAI's shape (its usage once, last), and is charged from OpenRouter's accounting frame",
        r.status == 200 && called.as_deref() == Some("terminal") && shaped && tried(s, calls) == routed(1) && call.as_ref().is_some_and(|c| c.body["provider"] == routing["provider"] && c.body["tools"] == tools && c.body["stream"] == true) && settled,
        json!({ "status": r.status, "called": called, "last": last, "entries": aig(), "charge": priced }),
    );
    s.ok("its bytes are the ones pinned", ids_masked(&r.text) == STREAMED_OPENROUTER, ids_masked(&r.text));

    // streamed, calling a tool
    s.ai.transcripts(true);
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.set_usage(&[Used { prompt: 40, cached: 0, completion: 12 }]);
    let tools = json!([{ "type": "function", "function": { "name": "terminal", "parameters": { "type": "object" } } }]);
    let run = json!({ "model": "cheap", "stream": true, "tools": tools, "messages": [{ "role": "user", "content": "[paul] run: echo private" }] });
    let r = api.signed(&hand, "POST", ROUTE, Some(&run))?;
    s.ai.transcripts(false);
    let streamed = lines(&r.text);
    let called = streamed.iter().find_map(|l| l["choices"][0]["delta"]["tool_calls"][0]["function"]["name"].as_str().map(str::to_string));
    let last = streamed.last().cloned().unwrap_or_default();
    let shaped = streamed.iter().filter(|l| l["choices"].as_array().is_some_and(|c| !c.is_empty())).all(|l| l.get("usage").is_none()) && last["choices"] == json!([]) && last["usage"]["completion_tokens"] == 12;
    let priced = charge(&tokens(PRIVATE, 40, 12));
    let settled = s.eventually(wait, || settled_as(before, PRIVATE, priced));
    s.ok(
        "a streamed call reaches the agent in OpenAI's shape, its tool call as Finite Private streamed it, and is charged from its last usage",
        r.status == 200 && called.as_deref() == Some("terminal") && shaped && tried(s, calls) == private(1) && settled,
        json!({ "status": r.status, "called": called, "last": last, "entries": aig().len() - before }),
    );
    s.ok("its bytes are the ones pinned", ids_masked(&r.text) == STREAMED_PRIVATE, ids_masked(&r.text));

    // ---- failed before answering: Standard's once more on Workers AI, without OpenRouter's routing
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.fail_next(&[502]);
    let r = api.signed(&hand, "POST", ROUTE, Some(&chat("medium", false)))?;
    let made = s.ai.calls()[calls..].to_vec();
    let once = s.eventually(wait, || aig().len() == before + 1);
    s.ok(
        "OpenRouter's 502 falls back the same, charged once, and Workers AI is sent the call without OpenRouter's routing",
        r.status == 200 && tried(s, calls) == fell_from_routed() && once && made.len() == 2 && made[0].body["provider"] == routing["provider"] && made[1].body.get("provider").is_none(),
        json!({ "status": r.status, "tried": format!("{:?}", tried(s, calls)), "fallback": made.get(1).map(|c| c.body.clone()) }),
    );
    let calls = s.ai.calls().len();
    s.ai.fail_next(&[400]);
    let r = api.signed(&hand, "POST", ROUTE, Some(&chat("cheap", false)))?;
    s.ok("a refusal of the request (400) is the call's: Tinfoil is not asked", r.status == 400 && tried(s, calls) == private(1), format!("{} {:?}", r.status, tried(s, calls)));
    // the platform's own trouble on an OpenAI-compatible API: not the caller's to fail for
    let (alarms, before) = (logged(s, "model.platform-key"), aig().len());
    s.ai.accept_key("fpk_live_another");
    let calls = s.ai.calls().len();
    let r = api.signed(&hand, "POST", ROUTE, Some(&chat("cheap", false)))?;
    s.ai.accept_key(FINITE_PRIVATE_KEY);
    let loud = s.eventually(wait, || logged(s, "model.platform-key") > alarms);
    // charged after its answer: its row lands before the next call's count
    let once = s.eventually(wait, || aig().len() == before + 1);
    s.ok(
        "a platform key Finite Private refuses (its 401) falls back to Tinfoil, which answers, is charged once, and is logged aloud",
        r.status == 200 && r.body["choices"][0]["message"]["content"] == "echo: hello" && tried(s, calls) == fell() && loud && once,
        format!("{} {:?} {} loud={loud}", r.status, tried(s, calls), r.text),
    );
    let (calls, before, alarms) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"), logged(s, "model.platform-key"));
    s.ai.fail_next(&[402]);
    s.ai.set_usage(&[Used { prompt: 20, cached: 0, completion: 9 }]);
    let r = api.signed(&hand, "POST", ROUTE, Some(&chat("medium", true)))?;
    let priced = charge(&tokens(FLASH, 20, 9));
    let settled = s.eventually(wait, || settled_as(before, FLASH, priced));
    let loud = s.eventually(wait, || logged(s, "model.platform-key") > alarms);
    s.ok(
        "OpenRouter's 402 (the platform's credit spent) falls back to Workers AI, streamed, charged as Workers AI's, and is logged aloud",
        r.status == 200 && lines(&r.text).last().is_some_and(|l| l["usage"]["completion_tokens"] == 9) && tried(s, calls) == fell_from_routed() && settled && loud,
        json!({ "status": r.status, "tried": format!("{:?}", tried(s, calls)), "loud": loud, "entries": aig().len() - before }),
    );
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.fail_next(&[404]);
    let r = api.signed(&hand, "POST", ROUTE, Some(&chat("medium", false)))?;
    let once = s.eventually(wait, || aig().len() == before + 1);
    s.ok(
        "OpenRouter's 404 (no endpoint left by its routing) falls back to Workers AI, charged once",
        r.status == 200 && r.body["choices"][0]["message"]["content"] == "echo: hello" && tried(s, calls) == fell_from_routed() && once,
        format!("{} {:?}", r.status, tried(s, calls)),
    );
    let calls = s.ai.calls().len();
    s.ai.fail_next(&[400]);
    let r = api.signed(&hand, "POST", ROUTE, Some(&chat("medium", false)))?;
    s.ok("OpenRouter's refusal of the request (400) is the call's too", r.status == 400 && tried(s, calls) == routed(1), format!("{} {:?}", r.status, tried(s, calls)));

    // ---- each slot's model by its own id (Paul, 2026-10-16: "see the real model")
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.set_usage(&[Used { prompt: 25, cached: 0, completion: 9 }]);
    let r = api.signed(&hand, "POST", ROUTE, Some(&chat(PRIVATE, false)))?;
    let call = s.ai.calls().get(calls).cloned();
    let settled = s.eventually(wait, || settled_as(before, PRIVATE, charge(&tokens(PRIVATE, 25, 9))));
    s.ok(
        "a call naming Finite Private's model by its id is the cheap tier's: on Finite Private with the platform's key, charged at its price",
        r.status == 200 && tried(s, calls) == private(1) && call.as_ref().is_some_and(|c| c.body["model"] == PRIVATE && c.authorization.as_deref() == Some(platform_key.as_str())) && settled,
        json!({ "status": r.status, "tried": format!("{:?}", tried(s, calls)), "entries": aig().len() - before }),
    );
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.set_usage(&[Used { prompt: 35, cached: 0, completion: 12 }]);
    let as_medium = Call { method: "POST", url: format!("{}{ROUTE}", api.base), body: Some(chat(ROUTED, true).to_string().into_bytes()), content_type: Some("application/json"), keys: Some(&hand), extra: vec![("x-fragment-tier", "medium".into())], ..Call::default() };
    let r = api.call(as_medium)?;
    let call = s.ai.calls().get(calls).cloned();
    let settled = s.eventually(wait, || settled_as(before, ROUTED, charge(&tokens(ROUTED, 35, 12))));
    s.ok(
        "one naming OpenRouter's GLM-5.3 Flash by its id, its tier said (medium), is the medium tier's: streamed on OpenRouter with its slot's provider routing, charged from its accounting frame",
        r.status == 200 && lines(&r.text).last().is_some_and(|l| l["usage"]["completion_tokens"] == 12) && tried(s, calls) == routed(1) && call.as_ref().is_some_and(|c| c.body["provider"] == routing["provider"] && c.body["model"] == ROUTED) && settled,
        json!({ "status": r.status, "tried": format!("{:?}", tried(s, calls)), "entries": aig().len() - before }),
    );
    let (calls, before) = (s.ai.calls().len(), quiet(api, &owner_id, "aig:"));
    s.ai.fail_next(&[429]);
    let r = api.signed(&hand, "POST", ROUTE, Some(&chat(FLASH, false)))?;
    s.ok(
        "one naming Workers AI's DeepSeek V4.1 Flash (Standard's fallback's and vision's) is that slot's: on Workers AI, and its 429 is the call's, no second try, nothing charged",
        r.status == 429 && tried(s, calls) == [(Face::WorkersAi, FLASH.to_string())] && aig().len() == before,
        json!({ "status": r.status, "tried": format!("{:?}", tried(s, calls)) }),
    );

    // ---- a call that hangs: the caller's to give up on
    let calls = s.ai.calls().len();
    s.ai.delay_next(&[HANG.as_millis() as u64]);
    let gave_up = api.impatient(PATIENCE).signed(&hand, "POST", ROUTE, Some(&chat("cheap", true))).is_err();
    let during = tried(s, calls);
    let r = api.signed(&hand, "POST", ROUTE, Some(&chat("fallback", true)))?;
    s.ok(
        "a call Finite Private holds past its caller's patience is the caller's to give up on: the route makes no second try of its own, and the caller's `fallback` answers at once",
        gave_up && during == private(1) && r.status == 200 && tried(s, calls) == fell(),
        json!({ "gaveUp": gave_up, "during": format!("{during:?}"), "status": r.status, "tried": format!("{:?}", tried(s, calls)) }),
    );

    // ---- a job's text step on either tier
    let name = s.named(api, &owner, "private")?;
    let c = s.create(api, &owner, &name)?;
    ship(s, &c, LEDGER_APP, LEDGER_JSON);
    s.eventually(wait, || api.op(&owner, &name, "notes", "q", json!({})).is_ok_and(|r| r.status == 200));
    let calls = s.ai.calls().len();
    s.ai.set_usage(&[Used { prompt: 1_000, cached: 0, completion: 500 }]);
    let r = api.op(&owner, &name, "summarize", "fp-1", json!({ "text": "the notes", "tier": "cheap" }))?;
    let run = settle(api, &owner, &name, started(&r), &["succeeded", "held"], wait);
    let call = s.ai.calls().get(calls).cloned();
    s.ok(
        "a job's `ai.text` runs on Finite Private with the platform's key, and costs its call at Finite Private's price",
        run["status"] == "succeeded"
            && run["output"]["text"] == "echo: the notes"
            && run["output"]["model"] == PRIVATE
            && run["output"]["tier"] == "cheap"
            && tried(s, calls) == private(1)
            && call.is_some_and(|c| c.authorization.as_deref() == Some(platform_key.as_str()))
            && run["costMicros"] == charge(&tokens(PRIVATE, 1_000, 500)),
        &run,
    );
    let calls = s.ai.calls().len();
    s.ai.set_usage(&[Used { prompt: 800, cached: 0, completion: 300 }]);
    let r = api.op(&owner, &name, "summarize", "fp-3", json!({ "text": "the routed notes", "tier": "medium" }))?;
    let run = settle(api, &owner, &name, started(&r), &["succeeded", "held"], wait);
    let call = s.ai.calls().get(calls).cloned();
    s.ok(
        "a job's `ai.text` on the medium tier runs on OpenRouter, streamed, carrying its slot's provider routing, and costs its call at OpenRouter's price, read from its accounting frame",
        run["status"] == "succeeded"
            && run["output"]["text"] == "echo: the routed notes"
            && run["output"]["model"] == ROUTED
            && tried(s, calls) == routed(1)
            && call.as_ref().is_some_and(|c| c.body["provider"] == routing["provider"] && c.body["stream"] == true && c.authorization.as_deref() == Some(platform_key.as_str()))
            && run["costMicros"] == charge(&tokens(ROUTED, 800, 300)),
        json!({ "run": run, "tried": format!("{:?}", tried(s, calls)), "body": call.map(|c| c.body) }),
    );

    // ---- a job's tool loop on Finite Private (ai_tools.rs's fixture), and
    // its fallback sent the same tools
    let tooled = ai_tools::tools_fragment(s, api, &owner, "private-tools")?;
    let calls = s.ai.calls().len();
    s.ai.reply_next(&[ai_tools::asks("shard"), Reply::Text("A small piece.".into())]);
    let run = ai_tools::look_up(api, &owner, &tooled, "fp-tools", json!({ "question": "What is a shard?" }), wait)?;
    let made = s.ai.calls()[calls..].to_vec();
    let first = &run["output"]["answers"][0];
    s.ok(
        "a job's tool loop runs on Finite Private, streamed: its tools sent, the tool call answered, the tool's result read by the next call",
        run["status"] == "succeeded"
            && tried(s, calls) == private(2)
            && made.iter().all(|c| c.body["tools"] == json!([ai_tools::lookup()]) && c.body["stream"] == true && c.authorization.as_deref() == Some(platform_key.as_str()))
            && first["finish_reason"] == "tool_calls"
            && first["model"] == PRIVATE
            && made[1].body["messages"][2]["content"] == "a small piece of something larger"
            && run["output"]["text"] == "A small piece.",
        json!({ "run": run, "tried": format!("{:?}", tried(s, calls)) }),
    );
    let calls = s.ai.calls().len();
    s.ai.fail_next(&[429]);
    s.ai.reply_next(&[ai_tools::asks("fragment"), Reply::Text("A part broken off.".into())]);
    let run = ai_tools::look_up(api, &owner, &tooled, "fp-tools-429", json!({ "question": "What is a fragment?" }), wait)?;
    let made = s.ai.calls()[calls..].to_vec();
    let first = &run["output"]["answers"][0];
    s.ok(
        "Finite Private's 429 on a tool step falls back to Tinfoil, sent the same messages and tools, whose tool call is the answer",
        run["status"] == "succeeded"
            && tried(s, calls) == [(Face::OpenAi, PRIVATE.to_string()), (Face::OpenAi, TINFOIL.to_string()), (Face::OpenAi, PRIVATE.to_string())]
            && made[0].body["tools"] == made[1].body["tools"]
            && made[0].body["messages"] == made[1].body["messages"]
            && first["model"] == TINFOIL
            && first["finish_reason"] == "tool_calls"
            && first["timing"]["calls"] == 2
            && run["output"]["text"] == "A part broken off.",
        json!({ "run": run, "tried": format!("{:?}", tried(s, calls)) }),
    );
    Ok(())
}
