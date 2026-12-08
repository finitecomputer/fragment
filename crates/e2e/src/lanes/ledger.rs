//! The usage ledger (docs/ledger.md),
//! end to end on workerd: plans and guests (who make no fragments, and
//! still edit a seat's), a seat's included credit, operators' commands, AI
//! steps' charges, once whatever retries (bug 2), zero credit and the
//! overdraft (past it, no new fragments, and cron and triggers start no
//! runs until a top-up), a fragment's cap, the meters that reach the
//! ledger through the queue, and the model route, streamed and not,
//! charged after its answer, waiting on no ledger in the common case
//! (decision 62). The model is the Workers AI fake behind the model route (a lower
//! rung at the vendor boundary, labeled so); a test sets the usage each
//! answer reports, so every charge is checked against the price book.

use std::time::{Duration, Instant};

use anyhow::Result;
use fragment_core::price::{PriceBook, Usage};
use fragment_fakes::workers_ai::{embedding as fake_embedding, heard as fake_heard, image_bytes, spoken_wav, Pace, Used, EMBEDDING_DIMENSIONS, IMAGE_MODEL, TRANSCRIBE_MODEL};
use fragment_nip98::Keys;
use serde_json::{json, Value};

use super::app::ship;
use super::jobs::{settle, started};
use crate::api::{url_enc, Api, Call, Reply, Socket};

use crate::Suite;

const LEDGER_APP: &[u8] = include_bytes!("../../fixtures/ledger.mjs");
const LEDGER_JSON: &[u8] = include_bytes!("../../fixtures/ledger.json");
/// A fragment whose cron (due next new year, unless a test makes it due)
/// and file trigger each run a mutation, and a read `landed` asks; and a
/// channel its scheduled record appends to.
const TRIGGERS_APP: &[u8] = br#"import { DurableObject } from "cloudflare:workers";
export class App extends DurableObject {
  tick() { return { ok: true }; }
  filed({ paths }) { return { paths }; }
  notes() { return { notes: [] }; }
}
"#;
const TRIGGERS_JSON: &[u8] = br#"{
  "operations": { "tick": { "kind": "mutation" }, "filed": { "kind": "mutation" }, "notes": { "kind": "query", "role": "viewer" } },
  "channels": { "pings": { "read": "viewer", "post": "editor" } },
  "triggers": [{ "cron": "0 0 1 1 *", "run": "tick" }, { "files": "notes/**", "run": "filed" }]
}"#;
/// DeepSeek V4.1 Flash: the cheap tier's model and the route's vision model
/// (fragment_core::models::CHEAP_MODEL, VISION_MODEL_DEFAULT).
const CHEAP: &str = "@cf/deepseek-ai/deepseek-v4.1-flash-1017";
const VISION: &str = CHEAP;
/// The route's fallback, Inkling 2 Small
/// (fragment_core::models::FALLBACK_MODEL_DEFAULT).
const FALLBACK: &str = "@cf/thinkingmachines/inkling-2-small";
/// The model route, as an agent calls it (its computer's model intercept).
const MODEL_ROUTE: &str = "/api/models/v1/chat/completions";
/// The ids the model route takes (`fragment_core::models::Models::listed`).
const MODELS_ROUTE: &str = "/api/models/v1/models";
/// Its transcriptions (decision 9).
const TRANSCRIBE_ROUTE: &str = "/api/models/v1/audio/transcriptions";
/// The model route's embeddings (fragment_core::embed).
const EMBEDDINGS_ROUTE: &str = "/api/models/v1/embeddings";
/// A voice memo as each browser's recorder makes it (the chat template's
/// `MEMO_TYPES`, WebM first; docs/chat-records.md, "A voice memo"):
/// Chrome's and Firefox's (and Safari's since 18.4) WebM/Opus with no
/// duration in its header, an older Safari's fragmented MP4/AAC, and
/// Ogg/Opus, the recorder's next choice and other apps' voice notes; and a
/// messenger's (SimpleX's: MP4/AAC as Android's and iOS's recorders write
/// it, at 16 kHz, its index after its samples). Each is 2 s of a quiet
/// 440 Hz tone, made with FFmpeg 9 (`-f lavfi -i
/// sine=frequency=440:duration=2:sample_rate=48000 -af volume=-30dB -ac 1
/// -b:a 32k`, then `-c:a libopus -f webm -live 1`, `-c:a aac -movflags
/// frag_keyframe+empty_moov+default_base_moof -f mp4`, and `-c:a libopus
/// -f ogg`; SimpleX's at `sample_rate=16000`, `-c:a aac -f mp4`).
const BROWSER_MEMOS: [(&str, &[u8]); 4] = [
    ("WebM/Opus (Chrome, Firefox, Safari 18.4+)", include_bytes!("../../fixtures/memo-chrome.webm")),
    ("MP4/AAC (an older Safari)", include_bytes!("../../fixtures/memo-safari.m4a")),
    ("Ogg/Opus", include_bytes!("../../fixtures/memo-opus.ogg")),
    ("MP4/AAC (SimpleX's voice message)", include_bytes!("../../fixtures/memo-simplex.m4a")),
];
/// How long Whisper hears each of `BROWSER_MEMOS`, in seconds: its 2 s of
/// tone, and its codec's padding (FFprobe: 2.000 s the WebM and the Ogg,
/// 2.027 s the fragmented MP4, 2.048 s the plain one), as the WAV's
/// 1,400 to 1,700 thousandths of a neuron allow its 2 s.
const MEMO_SECONDS: (f64, f64) = (1.9, 2.2);

/// Whether `milli` thousandths of a neuron is what the route charges for
/// `lo..=hi` seconds of audio (fragment_core::transcribe::usage_of), on
/// Workers AI's Whisper at its price (`crate::whisper_slot`).
fn charged_for(milli: u64, (lo, hi): (f64, f64)) -> bool {
    let at = |seconds: f64| fragment_core::transcribe::usage_of(&whisper(), &json!({ "text": "", "transcription_info": { "duration": seconds } }));
    match (at(lo), at(hi)) {
        (Some(Usage::Neurons { milli: lo }), Some(Usage::Neurons { milli: hi })) => (lo..=hi).contains(&milli),
        _ => false,
    }
}
/// The transcription slot the node names, and a deployment the hosted lane
/// meets: Workers AI's Whisper at its price (`crate::whisper_slot`).
pub(super) fn whisper() -> fragment_core::transcribe::Slot {
    fragment_core::transcribe::slot_of(&mut json!({ "transcription": crate::whisper_slot() })).expect("the e2e's slot is a deployment's").expect("named")
}

/// Its decisions (fragment_core::decide).
const DECIDE_ROUTE: &str = "/api/models/v1/decide";
const GLM: &str = "@cf/zai-org/glm-5.3";
pub(super) const USD: i64 = 1_000_000;

fn tokens(model: &str, input: u64, cached: u64, output: u64) -> Usage {
    Usage::Tokens { model: model.into(), input, cached_input: cached, cache_write: 0, output }
}

/// A model call's body as an agent sends it: the cheap tier, one message.
fn hello() -> Value {
    json!({ "model": "cheap", "messages": [{ "role": "user", "content": "hello" }] })
}

/// What the default book charges for `usage`.
/// A stream's text with the fake's ids masked (`fake` and 8 hex digits,
/// `call_` and digits): they count the fake's answers, so they move with
/// the lanes' order.
pub(super) fn ids_masked(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    // bounded by the text: each pass takes at least one byte of it
    while let Some(c) = rest.chars().next() {
        let (prefix, digits): (&str, fn(&u8) -> bool) = match () {
            () if rest.starts_with("\"fake") => ("\"fake", u8::is_ascii_hexdigit),
            () if rest.starts_with("\"call_") => ("\"call_", u8::is_ascii_digit),
            () => {
                out.push(c);
                rest = &rest[c.len_utf8()..];
                continue;
            }
        };
        let n = rest.as_bytes()[prefix.len()..].iter().take_while(|b| digits(b)).count();
        out.push_str(prefix);
        out.push('#');
        rest = &rest[prefix.len() + n..];
    }
    out
}

/// The client's bytes of the Workers AI fake's streamed answer to "hello"
/// (prompt 40, cached 10, completion 30), ids masked: usage dropped from
/// each chunk with choices, its last line OpenAI's last chunk.
const STREAMED_WORKERS_AI: &str = "\
    data: {\"choices\":[{\"delta\":{\"content\":\"\",\"role\":\"assistant\"},\"finish_reason\":null,\"index\":0,\"logprobs\":null}],\"created\":0,\"id\":\"fake#\",\"model\":\"@cf/deepseek-ai/deepseek-v4.1-flash-1017\",\"object\":\"chat.completion.chunk\"}\n\n\
    data: {\"choices\":[{\"delta\":{\"content\":\"echo: hello\"},\"finish_reason\":null,\"index\":0,\"logprobs\":null}],\"created\":0,\"id\":\"fake#\",\"model\":\"@cf/deepseek-ai/deepseek-v4.1-flash-1017\",\"object\":\"chat.completion.chunk\"}\n\n\
    data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\",\"index\":0,\"logprobs\":null}],\"created\":0,\"id\":\"fake#\",\"model\":\"@cf/deepseek-ai/deepseek-v4.1-flash-1017\",\"object\":\"chat.completion.chunk\"}\n\n\
    data: {\"choices\":[],\"created\":0,\"id\":\"fake#\",\"model\":\"@cf/deepseek-ai/deepseek-v4.1-flash-1017\",\"object\":\"chat.completion.chunk\",\"usage\":{\"completion_tokens\":0,\"prompt_tokens\":0,\"prompt_tokens_details\":{\"cached_tokens\":0},\"total_tokens\":0}}\n\n\
    data: {\"choices\":[],\"id\":\"fake#\",\"object\":\"chat.completion.chunk\",\"usage\":{\"completion_tokens\":30,\"neurons\":1.8,\"prompt_tokens\":40,\"prompt_tokens_details\":{\"cached_tokens\":10},\"total_tokens\":70}}\n\n\
    data: [DONE]\n\n";

pub(super) fn charge(usage: &Usage) -> i64 {
    PriceBook::defaults().price(usage).expect("the book prices the tiers' models").charge
}

/// The fewest output tokens on `model`, after `prompt` in, that charge at
/// least `micros` (a call a test sizes to move a balance where it wants).
pub(super) fn tokens_costing(model: &str, prompt: u64, micros: i64) -> u64 {
    let costs = |n: u64| charge(&tokens(model, prompt, 0, n));
    let mut hi = 1u64;
    // bounded: doubling past any charge a ledger takes ($100,000 a row)
    for _ in 0..64 {
        if costs(hi) >= micros {
            break;
        }
        hi *= 2;
    }
    let mut lo = 0u64;
    // bounded: a binary search over 64 bits
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if costs(mid) < micros {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo
}

pub(super) fn ledger(api: &Api, keys: &Keys) -> Value {
    api.signed(keys, "GET", "/api/ledger", None).map(|r| r.body).unwrap_or(Value::Null)
}

fn m(v: &Value, k: &str) -> i64 {
    v[k].as_i64().unwrap_or(i64::MIN)
}

/// A ledger's references under `prefix` (a test hook); one that does not
/// answer says why, and lists none.
pub(super) fn entries(api: &Api, identity: &str, prefix: &str) -> Vec<Value> {
    match api.unsigned("POST", "/api/test/ledger", Some(&json!({ "identity": identity, "op": "entries", "prefix": prefix }))) {
        Ok(r) if r.status == 200 => r.body["entries"].as_array().cloned().unwrap_or_default(),
        Ok(r) => {
            println!("      (the ledger's entries under {prefix}: {r})");
            Vec::new()
        }
        Err(e) => {
            println!("      (the ledger's entries under {prefix}: {e:#})");
            Vec::new()
        }
    }
}

/// The charges of one run's steps (one a step, whatever attempt made it).
fn run_steps(api: &Api, identity: &str, name: &str, run: &Value) -> Vec<Value> {
    let marker = format!("/run/{}/step/", run["id"]);
    entries(api, identity, &format!("step:{name}@")).into_iter().filter(|e| e["ref"].as_str().is_some_and(|r| r.contains(&marker))).collect()
}

/// What a run's steps were charged on the ledger, together.
fn run_charged(api: &Api, identity: &str, name: &str, run: &Value) -> i64 {
    run_steps(api, identity, name, run).iter().filter_map(charged).sum()
}


/// What moved a ledger's balance, ever (a test hook).
fn totals(api: &Api, identity: &str) -> Value {
    api.unsigned("POST", "/api/test/ledger", Some(&json!({ "identity": identity, "op": "totals" }))).map(|r| r.body).unwrap_or(Value::Null)
}

pub(super) fn lever(api: &Api, fragment: &str, op: &str, extra: Value) -> Result<Reply> {
    let mut body = json!({ "fragment": fragment, "op": op });
    if let (Some(b), Some(e)) = (body.as_object_mut(), extra.as_object()) {
        b.extend(e.clone());
    }
    api.unsigned("POST", "/api/test/fragment", Some(&body))
}

/// Waits for a deploy to land: a query answers once it has.
fn landed(s: &Suite, api: &Api, keys: &Keys, name: &str, wait: Duration) {
    s.eventually(wait, || api.op(keys, name, "notes", "q", json!({})).is_ok_and(|r| r.status == 200));
}

/// What a row the ledger charged was charged (a paid call's, charged after
/// its answer); none for any other entry.
pub(super) fn charged(entry: &Value) -> Option<i64> {
    if entry["entry"]["entry"] != "row" {
        return None;
    }
    entry["entry"]["charge"].as_i64()
}

/// The usage a charged row was priced from.
pub(super) fn usage(entry: &Value) -> &Value {
    &entry["entry"]["row"]["usage"]
}

/// How many references are under `prefix` once none has landed for a
/// second, within 20 s: a paid call is charged just after its answer, so a
/// count to compare later calls against waits for the rows of calls made
/// before it.
pub(super) fn quiet(api: &Api, identity: &str, prefix: &str) -> usize {
    let t0 = Instant::now();
    let mut last = entries(api, identity, prefix).len();
    // bounded: a read a second for 20 s
    while t0.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_secs(1));
        let now = entries(api, identity, prefix).len();
        if now == last {
            return now;
        }
        last = now;
    }
    last
}

/// Makes the gate forget what it heard (`forget-gate` on `identity`'s
/// ledger: the router's isolate's gate and the ledger's; locally one
/// isolate runs them all), so the next paid call asks the ledger.
pub(super) fn forget_gate(api: &Api, identity: &str) -> Result<()> {
    let r = api.unsigned("POST", "/api/test/ledger", Some(&json!({ "identity": identity, "op": "forget-gate" })))?;
    anyhow::ensure!(r.status == 200, "the gate forgets: {r}");
    Ok(())
}

/// What the router's gate holds for `identity` within the window
/// (`gate-heard`): `{refused, allowed}`.
pub(super) fn gate_heard(api: &Api, identity: &str) -> Result<Value> {
    let r = api.unsigned("POST", "/api/test/ledger", Some(&json!({ "identity": identity, "op": "gate-heard" })))?;
    anyhow::ensure!(r.status == 200, "what the gate heard: {r}");
    Ok(r.body)
}

/// Waits until the router's gate holds `identity`'s `answer` (`"refused"`
/// or `"allowed"`): what an ask beside a call heard, kept for the next
/// call. A barrier on the gate's own state, not a timer.
pub(super) fn gate_hears(s: &Suite, api: &Api, identity: &str, answer: &str) -> bool {
    s.eventually(Duration::from_secs(30), || gate_heard(api, identity).is_ok_and(|h| h[answer] == true))
}

/// Pins `identity`'s ledger to this month for the lane: its test clock
/// (`clock {offsetMs}`) runs on from the 15th, its now and the rows it
/// hears alike, so the lane's spends and the checks against its caps are
/// in one month however late in a month it runs (one run over midnight on
/// the 31st checked October's spend against November's: CI run
/// 41254067181). Before anything the lane spends.
fn pin_month(api: &Api, identity: &str) -> Result<()> {
    let r = api.unsigned("POST", "/api/test/ledger", Some(&json!({ "identity": identity, "op": "clock", "offsetMs": mid_month_offset_ms() })))?;
    anyhow::ensure!(r.status == 200, "the ledger's clock moves: {r}");
    Ok(())
}

/// How far a test clock moves to run on from the 15th of this month (UTC):
/// a lane pinned so has two weeks before its month ends, however late in a
/// month it starts.
pub(super) fn mid_month_offset_ms() -> i64 {
    const DAY_MS: i64 = 24 * 3600 * 1000;
    let now = crate::api::now_ms();
    let (_, _, day) = fragment_core::cron::civil(now.div_euclid(DAY_MS));
    (15 - i64::from(day)) * DAY_MS - now.rem_euclid(DAY_MS)
}

/// How many of the node's log lines name `event`: what the cell said aloud.
pub(super) fn logged(s: &Suite, event: &str) -> usize {
    let log = s.node.as_ref().map(|n| std::fs::read_to_string(&n.log).unwrap_or_default()).unwrap_or_default();
    log.matches(&format!("\"event\":\"{event}\"")).count()
}

pub fn ledger_lane(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("ledger", &[crate::Need::Fakes, crate::Need::Deployment, crate::Need::Levers]) {
        return Ok(());
    }
    let wait = Duration::from_secs(40);
    s.ai.clear_script();
    let op_session = api.sign_in("operator@e2e.test")?;
    let op_id = api.approve(&op_session, &s.operator)?.body["id"].as_str().unwrap_or("").to_string();
    let operator = s.operator.clone();
    let command = |who: &str, what: &str, body: Value| api.signed(&operator, "POST", &format!("/api/ledger/{who}/{what}"), Some(&body));

    // ---- plans: a new person is the deployment's default (a seat here)
    let owner = api.person()?;
    let owner_id = api.identity(&owner)?;
    pin_month(api, &owner_id)?;
    let v = ledger(api, &owner);
    s.ok(
        "a new person is a seat here (FRAGMENT_DEFAULT_PLAN), with the month's included credit",
        v["plan"] == "seat" && v["seat"] == "active" && m(&v, "includedGrantedMicros") == 50 * USD && m(&v, "balanceMicros") == 50 * USD && v["standing"]["standing"] == "ok",
        &v,
    );

    // ---- operators' commands: valid, refused, replayed, conflicting
    let grant = json!({ "id": "g1", "micros": USD, "by": op_id, "why": "the ledger lane" });
    let r = api.signed(&owner, "POST", &format!("/api/ledger/{owner_id}/grant"), Some(&grant))?;
    s.ok("only the deployment's operators grant credit", r.status == 403, &r);
    let r = command(&owner_id, "grant", grant.clone())?;
    let after = ledger(api, &owner);
    s.ok("an operator's grant is purchased credit", r.status == 200 && m(&after, "purchasedMicros") == USD && m(&after, "balanceMicros") == 51 * USD, &after);
    let r = command(&owner_id, "grant", grant.clone())?;
    s.ok("the same grant again changes nothing", r.status == 200 && ledger(api, &owner) == after, &r);
    let r = command(&owner_id, "grant", json!({ "id": "g1", "micros": 2 * USD, "by": op_id, "why": "the ledger lane" }))?;
    s.ok("its id with another body is refused (409)", r.status == 409 && r.error() == "conflicting_body", &r);
    let r = command(&owner_id, "grant", json!({ "id": "g0", "micros": 0, "by": op_id, "why": "nothing" }))?;
    s.ok("a grant of nothing is refused (400)", r.status == 400, &r);
    let r = command(&owner_id, "grant", json!({ "id": "g2", "micro": 5, "by": op_id, "why": "" }))?;
    s.ok("a misspelt field is refused, not read as nothing", r.status == 400, &r);
    let r = command(&owner_id, "grant", json!({ "id": "g3", "micros": 5, "by": owner_id, "why": "" }))?;
    s.ok("a grant names the operator who signs it", r.status == 400, &r);
    let email = Api::email_of(&owner);
    let r = command(&email, "overdraft", json!({ "id": "o1", "micros": 2 * USD }))?;
    let again = command(&email, "overdraft", json!({ "id": "o1", "micros": 2 * USD }))?;
    let bad = command(&email, "overdraft", json!({ "id": "o2", "micros": 2_000 * USD }))?;
    s.ok("an operator names a person by email too; an overdraft past its limit is refused", r.status == 200 && again.status == 200 && bad.status == 400, json!([r.status, again.status, bad.status]));
    let r = command(&owner_id, "plan", json!({ "id": "p1", "plan": "emperor" }))?;
    s.ok("a plan that is none is refused", r.status == 400, &r);
    // a seat's state has one writer, the registry (docs/billing.md): an
    // operator comps or ends a seat there (the orgs section), and the
    // ledger's own `seat` command is no route, whatever order it names
    let seated = api.person()?;
    let seated_id = api.identity(&seated)?;
    let ahead = command(&seated_id, "seat", json!({ "id": "s-ahead", "seat": "canceled", "seq": u64::MAX / 2 }))?;
    let sv = ledger(api, &seated);
    s.ok(
        "an operator's ledger `seat` command is no route (404), saying where seats are: their seat is as the registry left it",
        ahead.status == 404 && ahead.message().contains("/api/admin/seats") && sv["seat"] == "active" && sv["standing"]["standing"] == "ok",
        json!([ahead.body, sv]),
    );

    // ---- a guest: no agents, no AI steps, no fragments of their own
    // (decision 25; Paul, 2026-10-03). Their fragment was made while they
    // were a seat (the default here), so it is one a guest owns.
    let guest = api.person()?;
    let guest_id = api.identity(&guest)?;
    let guest_app = s.named(api, &guest, "ledger-guest")?;
    let c = s.create(api, &guest, &guest_app)?;
    ship(s, &c, LEDGER_APP, LEDGER_JSON);
    landed(s, api, &guest, &guest_app, wait);
    let r = command(&guest_id, "plan", json!({ "id": "to-guest", "plan": "guest" }))?;
    let gv = ledger(api, &guest);
    s.ok(
        "an operator sets a plan: a guest's standing stops agents, whatever its credit",
        r.status == 200 && gv["plan"] == "guest" && gv["standing"] == json!({ "standing": "agents_stopped", "why": "guest" }),
        &gv,
    );
    let refused = |r: &Reply| r.status == 403 && r.error() == "forbidden" && r.message().starts_with("guests can't create fragments");
    let made = s.named(api, &guest, "ledger-guest-new")?;
    let r = api.create(&guest, &made)?;
    s.ok("a guest's create is refused, 403, saying why", refused(&r), &r);
    let again = api.create(&guest, &made)?;
    let none = api.status(&guest, &made)?;
    s.ok("asked again it is refused again (a refusal is not remembered), and nothing was made", refused(&again) && none.status == 404, format!("{again} | {none}"));
    let r = api.signed(&guest, "POST", "/api/fragments", Some(&json!({ "label": s.name("ledger-guest-todo"), "template": "todo" })))?;
    s.ok("nor does a guest make one from a template", refused(&r), &r);
    let hand = Keys::generate();
    let reg = "/api/identities";
    let r = api.signed(&guest, "POST", reg, Some(&json!({ "kind": "agent", "proof": api.proof(&hand, "POST", reg, &guest) })))?;
    anyhow::ensure!(r.status == 200, "a guest's agent key: {r}");
    let r = api.signed(&hand, "POST", "/api/fragments", Some(&json!({ "label": s.name("ledger-guest-agent") })))?;
    s.ok("nor does an agent make one for a guest", refused(&r), &r);
    let calls = s.ai.calls().len();
    let r = api.op(&guest, &guest_app, "summarize", "g-1", json!({ "text": "a guest's step" }))?;
    let run = settle(api, &guest, &guest_app, started(&r), &["succeeded", "held"], wait);
    s.ok(
        "a guest's AI step is refused, saying why, and never reaches the model",
        run["status"] == "held" && run["error"].as_str().is_some_and(|e| e.contains("a guest pays for nothing")) && s.ai.calls().len() == calls,
        &run,
    );
    // the gate forgets what it heard, as an isolate made anew holds nothing
    forget_gate(api, &guest_id)?;
    let first = api.signed(&hand, "POST", MODEL_ROUTE, Some(&hello()))?;
    let taught = gate_hears(s, api, &guest_id, "refused");
    let calls = s.ai.calls().len();
    let r = api.signed(&hand, "POST", MODEL_ROUTE, Some(&hello()))?;
    s.ok(
        "a guest's agent's model call: the first, its gate cold, goes on (the ledger asked beside it); the next is refused, 403, saying why, and never reaches the model",
        first.status == 200 && taught && r.status == 403 && r.message().contains("a guest pays for nothing") && s.ai.calls().len() == calls,
        json!({ "first": first.status, "taught": taught, "next": r.body }),
    );
    // its ledger slowed past the gate's wait: had a call asked it, the call
    // would have gone on once the wait ran out
    let slow = |ms: u64| api.unsigned("POST", "/api/test/ledger", Some(&json!({ "identity": guest_id, "op": "slow", "ms": ms })));
    let slowed = slow(10_000)?;
    let again = api.signed(&hand, "POST", MODEL_ROUTE, Some(&hello()))?;
    let restored = slow(0)?;
    s.ok(
        "and the calls after, within the minute, are refused from what the gate heard, asking the ledger nothing (slowed to 10 s, it would have let one go on)",
        slowed.status == 200 && again.status == 403 && again.message().contains("a guest pays for nothing") && s.ai.calls().len() == calls && restored.status == 200,
        json!({ "again": again.body }),
    );
    let r = api.op(&guest, &guest_app, "note", "gn-1", json!({ "text": "a guest writes" }))?;
    s.ok("a guest's fragment still takes writes (it is billed nothing)", r.status == 200, &r);
    // a guest pays for nothing, so a deploy of theirs is not shot (decision
    // 31): this deploy's own skip, after any its first deploy had, and no
    // card wanted once the alarm has decided (a deploy's answer comes
    // before the alarm looks)
    let skips = || super::site::event_kinds(api, &guest, &guest_app).iter().filter(|k| *k == "card.skipped").count();
    let skips_before = skips();
    s.commit(&c, &[("notes/guest.md", Some(b"a guest deploys"))]);
    s.deploy(&c);
    let unshot = || super::site::cards(api, &guest_app)["cards"]["wanted"].is_null();
    let skipped = s.eventually(wait, || skips() > skips_before && unshot());
    s.ok(
        "a guest's deploy gets no preview card: its ledger takes no shot",
        skipped,
        json!({ "cards": super::site::cards(api, &guest_app), "events": super::site::event_kinds(api, &guest, &guest_app), "skipsBefore": skips_before }),
    );
    // a canceled seat makes no new fragment (`permit::guest`), but an app
    // made before is written to and shot as before: its card is a write's
    if s.shoots_cards() {
        let lapsed = api.person()?;
        let comped = api.signed(&s.operator, "POST", "/api/admin/seats", Some(&json!({ "email": Api::email_of(&lapsed), "kind": "seat" })))?;
        let seat = comped.body["seat"]["id"].as_str().unwrap_or("").to_string();
        anyhow::ensure!(comped.status == 200 && s.eventually(wait, || ledger(api, &lapsed)["seat"] == "active"), "a comped seat: {comped}");
        let app = s.named(api, &lapsed, "ledger-lapsed")?;
        let c = s.create(api, &lapsed, &app)?;
        ship(s, &c, LEDGER_APP, LEDGER_JSON);
        landed(s, api, &lapsed, &app, wait);
        let ended = api.signed(&s.operator, "DELETE", &format!("/api/admin/seats/{seat}"), None)?;
        anyhow::ensure!(ended.status == 200 && s.eventually(wait, || ledger(api, &lapsed)["seat"] == "canceled"), "its comp ended: {ended}");
        s.commit(&c, &[("notes/lapsed.md", Some(b"a canceled seat deploys"))]);
        let live = s.deploy(&c);
        let card = super::site::card_showing(s, api, &lapsed, &app, &live);
        s.ok(
            "a canceled seat's app, made before, still gets its deploy's preview card (a write's, not a new fragment's)",
            card.is_some(),
            json!({ "ledger": ledger(api, &lapsed), "events": super::site::event_kinds(api, &lapsed, &app) }),
        );
    }

    // ---- an AI step: gated, then charged after it from the usage it reported
    let name = s.named(api, &owner, "ledger")?;
    let c = s.create(api, &owner, &name)?;
    ship(s, &c, LEDGER_APP, LEDGER_JSON);
    landed(s, api, &owner, &name, wait);

    // a guest editor of a seat's fragment still writes there: its owner pays (decision 26)
    api.share(&name, &guest_id, "editor")?;
    let w = api.op(&guest, &name, "note", "gn-seat", json!({ "text": "a guest edits a seat's fragment" }))?;
    let post = api.signed(&guest, "POST", &format!("/api/f/{name}/channels/talk"), Some(&json!({ "id": "g-talk", "body": { "text": "a guest posts" } })))?;
    s.ok("a guest editor still writes to a seat's fragment, and posts there", w.status == 200 && post.status == 200, format!("{w} | {post}"));
    let r = command(&guest_id, "plan", json!({ "id": "to-seat", "plan": "seat" }))?;
    let made_now = api.create(&guest, &made)?;
    s.ok("an operator moves the guest to a seat, and the same create makes the fragment", r.status == 200 && made_now.status == 200 && made_now.body["name"] == made.as_str(), &made_now);
    let before = ledger(api, &owner);
    s.ai.set_usage(&[Used { prompt: 1000, cached: 200, completion: 500 }]);
    let r = api.op(&owner, &name, "summarize", "t-1", json!({ "text": "the notes", "tier": "cheap" }))?;
    let run = settle(api, &owner, &name, started(&r), &["succeeded", "held"], wait);
    let paid = charge(&tokens(CHEAP, 800, 200, 500));
    s.ok(
        "an AI step runs on its tier's model through the model route",
        run["status"] == "succeeded" && run["output"]["text"] == "echo: the notes" && run["output"]["model"] == CHEAP && run["output"]["tier"] == "cheap",
        &run,
    );
    // its row goes with the fragment's meters, from its outbox, just after the step
    let billed = s.eventually(wait, || entries(api, &owner_id, &format!("step:{name}@")).iter().any(|e| charged(e) == Some(paid)));
    let step = entries(api, &owner_id, &format!("step:{name}@"));
    s.ok(
        "it is charged after its call, from its usage (input less what was cached), once",
        billed && step.len() == 1 && charged(&step[0]) == Some(paid) && step[0]["entry"]["row"]["fragment"] == name.as_str(),
        json!(step),
    );
    // (the fragment's own meters bill the owner too, a few micro-dollars at a time)
    let after = ledger(api, &owner);
    s.ok(
        "the owner's balance moved by the charge, nothing is held, and the run shows its cost",
        m(&before, "balanceMicros") - m(&after, "balanceMicros") >= paid && m(&after, "reservedMicros") == 0 && run["costMicros"] == paid && run_charged(api, &owner_id, &name, &run) == paid,
        json!({ "before": before, "after": after, "charge": paid }),
    );
    let call = s.ai.calls().last().cloned();
    s.ok(
        "the gateway's metadata names the payer by an opaque id, never a name",
        call.as_ref().is_some_and(|c| c.metadata["user_id"].as_str().is_some_and(|u| u.len() == 16 && u.bytes().all(|b| b.is_ascii_hexdigit()) && !owner_id.contains(u)) && c.body["reasoning_effort"] == "low"),
        format!("{:?}", call.map(|c| c.metadata)),
    );

    // ---- a call that fails for good is charged nothing (nothing was held)
    s.ai.fail_next(&[400]);
    let r = api.op(&owner, &name, "summarize", "t-400", json!({ "text": "refused", "tier": "cheap" }))?;
    let run = settle(api, &owner, &name, started(&r), &["succeeded", "held"], wait);
    let v = ledger(api, &owner);
    s.ok(
        "a step the model refuses for good is held, and charged nothing",
        run["status"] == "held" && m(&v, "reservedMicros") == 0 && run["costMicros"].as_i64().unwrap_or(0) == 0 && run_steps(api, &owner_id, &name, &run).is_empty(),
        json!({ "run": run, "ledger": v }),
    );
    // its model and the fallback both down: every try fails
    s.ai.down(&[CHEAP, FALLBACK]);
    let r = api.op(&owner, &name, "summarize", "t-503", json!({ "text": "flaky", "tier": "cheap" }))?;
    let run = settle(api, &owner, &name, started(&r), &["succeeded", "held"], Duration::from_secs(90));
    s.ai.down(&[]);
    let v = ledger(api, &owner);
    s.ok(
        "a step whose retries run out is charged nothing too",
        run["status"] == "held" && m(&v, "reservedMicros") == 0 && run["costMicros"].as_i64().unwrap_or(0) == 0 && run_steps(api, &owner_id, &name, &run).is_empty(),
        json!({ "run": run, "ledger": v }),
    );

    // ---- bug 2: a step tried again after its call was paid never buys again
    lever(api, &name, "fail-after-paid", json!({ "times": 1 }))?;
    let calls = s.ai.calls().len();
    s.ai.set_usage(&[Used { prompt: 100, cached: 0, completion: 10 }]);
    let r = api.op(&owner, &name, "summarize", "t-retried", json!({ "text": "paid once", "tier": "cheap" }))?;
    let run = settle(api, &owner, &name, started(&r), &["succeeded", "held"], wait);
    let once = charge(&tokens(CHEAP, 100, 0, 10));
    let billed = s.eventually(wait, || run_charged(api, &owner_id, &name, &run) == once);
    s.ok(
        "a text step that failed after its paid call is tried again from what it kept: one call, one charge (bug 2)",
        run["status"] == "succeeded" && run["output"]["text"] == "echo: paid once" && s.ai.calls().len() == calls + 1 && billed && run_steps(api, &owner_id, &name, &run).len() == 1 && run["costMicros"] == once,
        json!({ "run": run, "calls": s.ai.calls().len() - calls }),
    );
    lever(api, &name, "fail-after-paid", json!({ "times": 1 }))?;
    let images = || s.ai.calls().iter().filter(|c| c.model == IMAGE_MODEL).count();
    let drawn = images();
    let r = api.op(&owner, &name, "draw", "d-1", json!({ "prompt": "a lighthouse", "path": "art/lighthouse.jpg" }))?;
    let run = settle(api, &owner, &name, started(&r), &["succeeded", "held"], wait);
    // Workers AI's price: 4.80 neurons a 512×512 tile, 9.60 a step (fragment_core::media)
    let image = |tiles: u64, steps: u64| charge(&Usage::Neurons { milli: tiles * 4_800 + steps * 9_600 });
    let billed = s.eventually(wait, || run_charged(api, &owner_id, &name, &run) == image(4, 4));
    s.ok(
        "an image step whose commit failed after it was paid commits from its kept bytes: one image bought (bug 2), charged its 4 tiles and 4 steps in neurons",
        run["status"] == "succeeded"
            && s.file_at(c["repo"].as_str().unwrap_or(""), "main", "art/lighthouse.jpg") == Some(image_bytes("a lighthouse"))
            && images() == drawn + 1
            && billed,
        json!({ "run": run, "images": images() - drawn }),
    );
    let r = api.op(&owner, &name, "draw", "d-wide", json!({ "prompt": "a wide shore", "path": "art/shore.jpg", "steps": 8 }))?;
    let run = settle(api, &owner, &name, started(&r), &["succeeded", "held"], wait);
    let billed = s.eventually(wait, || run_charged(api, &owner_id, &name, &run) == image(6, 8));
    let step = run_steps(api, &owner_id, &name, &run);
    s.ok(
        "an image is charged the tiles it covers (1536×1024: 6) and the steps it took, from its usage",
        run["status"] == "succeeded" && step.len() == 1 && billed && run["costMicros"] == image(6, 8) && m(&ledger(api, &owner), "reservedMicros") == 0,
        json!({ "run": run, "step": step }),
    );
    // a replay pays only for the step it had not paid for: the first call
    // answers, the second is refused for good
    let calls = s.ai.calls().len();
    s.ai.pass_next(1);
    s.ai.fail_next(&[400]);
    let r = api.op(&owner, &name, "twice", "w-1", json!({ "a": "first", "b": "second" }))?;
    let held = settle(api, &owner, &name, started(&r), &["succeeded", "held"], wait);
    // its paid step's receipt as the release before decision 62 left it:
    // kept, not marked charged, charged under an attempt's reference
    let before = lever(api, &name, "receipt-before", json!({ "run": held["id"] }))?;
    api.signed(&owner, "POST", &format!("/api/f/{name}/replay"), Some(&json!({ "run": held["id"] })))?;
    let done = settle(api, &owner, &name, held["id"].as_i64().unwrap_or(0), &["succeeded"], wait);
    s.ok(
        "a replayed run reuses the step it paid for: the model is asked for the other alone",
        held["status"] == "held" && done["status"] == "succeeded" && done["output"] == json!({ "one": "echo: first", "two": "echo: second" }) && s.ai.calls().len() - calls == 3,
        json!({ "held": held, "done": done, "calls": s.ai.calls().len() - calls }),
    );
    let second = s.eventually(wait, || run_steps(api, &owner_id, &name, &done).len() == 2);
    let rows = run_steps(api, &owner_id, &name, &done);
    let step = |i: u32| rows.iter().find(|e| e["ref"].as_str().is_some_and(|r| r.ends_with(&format!("/step/{i}")))).and_then(charged);
    s.ok(
        "a receipt the release before kept is never charged again: the replay charges the other step alone, and the run's cost counts the first once",
        before.status == 200 && before.body["receipts"] == 1 && second && step(1).is_some_and(|two| done["costMicros"].as_i64() == held["costMicros"].as_i64().map(|one| one + two)),
        json!({ "held": held["costMicros"], "done": done["costMicros"], "rows": rows }),
    );

    // ---- FIN-1112: quiet 20% low-credit warning (visible with ?inbox=1, hidden from legacy, clears on top-up)
    let v = ledger(api, &owner);
    let included = m(&v, "includedGrantedMicros");
    let target_spend = (m(&v, "balanceMicros") - included / 10).max(USD);
    let n_low = tokens_costing(GLM, 10, target_spend);
    s.ai.set_usage(&[Used { prompt: 10, cached: 0, completion: n_low }]);
    let r = api.op(&owner, &name, "summarize", "t-low-credit", json!({ "text": "near twenty percent", "tier": "medium" }))?;
    let run_low = settle(api, &owner, &name, started(&r), &["succeeded", "held"], wait);
    s.eventually(wait, || {
        let b = m(&ledger(api, &owner), "balanceMicros");
        b > 0 && b <= included / 5
    });
    let inbox_low = api.signed(&owner, "GET", "/api/notices?field=1&inbox=1", None)?;
    let legacy_low = api.signed(&owner, "GET", "/api/notices?field=1", None)?;
    let low_hit = inbox_low.body["notices"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|n| n["kind"] == "credit_low")
        .cloned()
        .unwrap_or(Value::Null);
    let legacy_saw_low = legacy_low.body["notices"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|n| n["kind"] == "credit_low");
    let low_billing_ok = low_hit["actions"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|a| a["label"] == "Billing" && a["open"].as_str().is_some_and(|u| u.ends_with("/settings#settings-billing")));
    // each read answered with its list: an error has none, and would pass
    // an absence check by saying nothing
    let listed = |r: &crate::api::Reply| r.status == 200 && r.body["notices"].is_array();
    command(&owner_id, "grant", json!({ "id": "g-low-clear", "micros": included / 2, "by": op_id, "why": "above 20% again" }))?;
    let inbox_after_topup = api.signed(&owner, "GET", "/api/notices?field=1&inbox=1", None)?;
    let cleared_after_topup = !inbox_after_topup.body["notices"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|n| n["kind"] == "credit_low");
    s.ok(
        "crossing at or below 20% of monthly credit surfaces a quiet, dismissible credit_low notice via ?inbox=1 with a #settings-billing link, stays hidden from legacy callers, and clears after top-up",
        run_low["status"] == "succeeded"
            && low_hit["id"].as_str().is_some_and(|id| id.starts_with("credit_low:"))
            && low_hit["level"] == "warn"
            && low_hit["quiet"] == true
            && low_hit["dismissible"] == true
            && !low_hit["read"].as_bool().unwrap_or(false)
            && low_billing_ok
            && listed(&inbox_low)
            && listed(&legacy_low)
            && !legacy_saw_low
            && listed(&inbox_after_topup)
            && cleared_after_topup,
        json!({ "low_hit": low_hit, "legacy_saw_low": legacy_saw_low, "statuses": [inbox_low.status, legacy_low.status, inbox_after_topup.status], "after_topup": inbox_after_topup.body }),
    );

    // ---- zero credit: agents and AI steps stop; fragments keep taking writes
    let v = ledger(api, &owner);
    let n = tokens_costing(GLM, 10, m(&v, "balanceMicros") + USD / 2);
    s.ai.set_usage(&[Used { prompt: 10, cached: 0, completion: n }]);
    let r = api.op(&owner, &name, "summarize", "t-big", json!({ "text": "a long answer", "tier": "medium" }))?;
    let run = settle(api, &owner, &name, started(&r), &["succeeded", "held"], wait);
    s.eventually(wait, || m(&ledger(api, &owner), "balanceMicros") < 0);
    let v = ledger(api, &owner);
    s.ok(
        "usage that happened is charged in full, past zero: the balance is below it",
        run["status"] == "succeeded" && m(&v, "balanceMicros") < 0 && m(&v, "balanceMicros") > -2 * USD && v["standing"] == json!({ "standing": "agents_stopped", "why": "no_credit" }),
        &v,
    );
    // what they are told (FIN-458): their ledger's words for it, first, with
    // a pack to buy where packs are sold (a seat's holder, as they are)
    let notices_now = |k: &Keys| -> Result<Value> {
        let r = api.signed(k, "GET", "/api/notices", None)?;
        anyhow::ensure!(r.status == 200, "their notices: {r}");
        Ok(r.body["notices"].clone())
    };
    let credit = |notices: &Value| notices.as_array().into_iter().flatten().find(|n| n["id"] == "credit").cloned();
    // a pack is for a seat the registry gave them (`PackBegin`): this lane's
    // person is a seat by the deployment's default plan, which is none
    let mine = api.signed(&owner, "GET", "/api/seat", None)?.body;
    let sold = !mine["offer"].is_null() && !mine["seat"].is_null();
    let buy = if sold { json!([{ "label": "Buy $25 of credit", "post": "/api/billing/packs", "body": {} }]) } else { json!(null) };
    let notices = notices_now(&owner)?;
    s.ok(
        "out of credit, they are told so first, in Settings' words, with a pack to buy only where they may buy one (sold, and a seat the registry gave them)",
        notices[0]["id"] == "credit"
            && notices[0]["kind"] == "credit"
            && notices[0]["level"] == "warn"
            && notices[0]["title"] == "Your agents are stopped"
            && notices[0]["text"] == "The credit is used up; adding credit starts them again."
            && (if sold { notices[0]["actions"] == buy } else { notices[0]["actions"].as_array().is_none_or(|a| a.is_empty()) }),
        json!({ "notices": notices, "sold": sold, "seat": mine }),
    );
    let calls = s.ai.calls().len();
    // the gate heard the owner within the minute, when they had credit: it
    // asks afresh, where the lever reaches the isolate a step's object runs in
    let decision = json!({ "input": "chips", "questions": { "snack": { "type": "predicate", "instructions": "Is it a snack?" } } });
    if s.one_isolate() {
        forget_gate(api, &owner_id)?;
        let r = api.op(&owner, &name, "summarize", "t-zero", json!({ "text": "at zero", "tier": "cheap" }))?;
        let run = settle(api, &owner, &name, started(&r), &["succeeded", "held"], wait);
        s.ok(
            "at zero an AI step is refused, saying why",
            run["status"] == "held" && run["error"].as_str().is_some_and(|e| e.contains("agents are stopped: the credit is used up")) && s.ai.calls().len() == calls,
            &run,
        );
        let r = api.op(&owner, &name, "decide", "decision-zero", decision.clone())?;
        let run = settle(api, &owner, &name, started(&r), &["succeeded", "held"], wait);
        s.ok("at zero a decision is refused before its vendor call", run["status"] == "held" && run["error"].as_str().is_some_and(|e| e.contains("credit is used up")) && s.ai.calls().len() == calls, &run);
    } else {
        s.skip(
            "at zero an AI step and a decision are refused at once, the gate forgotten",
            "the lever forgets the router's isolate's gate, and celld runs the step's object in an isolate of its own, whose gate heard the owner within the minute",
        );
    }
    let hand = Keys::generate();
    let reg = "/api/identities";
    let r = api.signed(&owner, "POST", reg, Some(&json!({ "kind": "agent", "proof": api.proof(&hand, "POST", reg, &owner) })))?;
    anyhow::ensure!(r.status == 200, "an agent of the owner's: {r}");
    // the gate forgets what it heard, as an isolate made anew holds nothing
    forget_gate(api, &owner_id)?;
    let first = api.signed(&hand, "POST", MODEL_ROUTE, Some(&hello()))?;
    let taught = gate_hears(s, api, &owner_id, "refused");
    let calls = s.ai.calls().len();
    let r = api.signed(&hand, "POST", MODEL_ROUTE, Some(&hello()))?;
    s.ok(
        "and so is their agent's model call: a gate that heard nothing lets the first start at once, asking the ledger beside it, and refuses the next (402) before its vendor call",
        first.status == 200 && taught && r.status == 402 && r.message().contains("agents are stopped") && s.ai.calls().len() == calls,
        json!({ "first": first.status, "taught": taught, "next": r.body }),
    );
    let w = api.op(&owner, &name, "note", "n-zero", json!({ "text": "at zero" }))?;
    let q = api.op(&owner, &name, "notes", "q", json!({}))?;
    s.ok("while its fragments keep taking writes and serving reads", w.status == 200 && q.status == 200, json!([w.status, q.status]));

    // ---- past the overdraft: read-only until a top-up brings it above zero
    // A fragment of the owner's whose cron and file triggers run mutations,
    // made at zero credit (a person makes fragments there, as they write).
    // Its cron is due next new year; the `cron-now` lever makes it due at once.
    let trig = s.named(api, &owner, "ledger-triggers")?;
    let tc = s.create(api, &owner, &trig)?;
    ship(s, &tc, TRIGGERS_APP, TRIGGERS_JSON);
    landed(s, api, &owner, &trig, wait);
    let runs = |op: &str| -> Vec<Value> {
        api.signed(&owner, "GET", &format!("/api/f/{trig}/runs?op={op}"), None).ok().and_then(|r| r.body["runs"].as_array().cloned()).unwrap_or_default()
    };
    let blocked = |op: &str, via: &str| runs(op).into_iter().find(|r| r["via"] == via && r["status"] == "blocked" && r["error"].as_str().is_some_and(|e| e.contains("read-only")));
    let succeeded = |op: &str, via: &str| runs(op).iter().filter(|r| r["via"] == via && r["status"] == "succeeded").count();
    // and a scheduled record (docs/api.md, "Scheduled records"), due next new year too
    let pings = || super::jobs::records(api, &owner, &trig, "pings").len();
    let scheduled = api.signed(&owner, "POST", &format!("/api/f/{trig}/schedules"), Some(&json!({ "cron": "0 0 1 1 *", "channel": "pings", "record": { "ping": true } })))?;
    lever(api, &trig, "cron-now", json!({}))?;
    let ran = s.eventually(wait, || succeeded("tick", "cron") == 1);
    let pinged = s.eventually(wait, || pings() == 1);
    s.ok("before, its cron runs (a mutation, as the fragment), and its scheduled record appends", ran && scheduled.status == 200 && pinged, json!({ "tick": runs("tick"), "scheduled": scheduled.body }));
    let back = m(&ledger(api, &owner), "balanceMicros").unsigned_abs() as i64 + USD;
    // their pages watch their list: told when the standing changes, and not before
    let url = format!("{}/api/fragments/watch", api.base);
    let mut tab = Socket::connect(api, &url, Some(&owner), None, None).map(|(w, _)| w).and_then(|mut w| w.expect("hello").map(|_| w));
    // (what the lane did before, its cron's runs, told first: read until a read waits 5 s for nothing)
    let quiet = tab.as_mut().map(|w| (0..10).take_while(|_| w.next().is_ok()).count() < 10).unwrap_or(false);
    command(&owner_id, "grant", json!({ "id": "g-back", "micros": back, "by": op_id, "why": "back above zero" }))?;
    let lifted = tab.as_mut().map(|w| w.next().unwrap_or_else(|e| json!(format!("{e:#}")))).unwrap_or_else(|e| json!(format!("{e:#}")));
    let notices = notices_now(&owner)?;
    s.ok(
        "credit back above zero: their pages, quiet before, are told it changed, and they are told of credit no more",
        quiet && lifted == json!({ "type": "changed" }) && credit(&notices).is_none(),
        json!({ "quiet": quiet, "lifted": lifted, "notices": notices }),
    );
    let v = ledger(api, &owner);
    let n = tokens_costing(GLM, 10, m(&v, "balanceMicros") + 3 * USD);
    s.ai.set_usage(&[Used { prompt: 10, cached: 0, completion: n }]);
    // the gate heard the owner at zero: it asks afresh, now they have credit again
    forget_gate(api, &owner_id)?;
    let r = api.op(&owner, &name, "summarize", "t-over", json!({ "text": "past the overdraft", "tier": "medium" }))?;
    let run = settle(api, &owner, &name, started(&r), &["succeeded", "held"], wait);
    s.eventually(wait, || ledger(api, &owner)["standing"]["standing"] == "read_only");
    let v = ledger(api, &owner);
    s.ok(
        "a charge past the $2 overdraft makes the person's fragments read-only",
        run["status"] == "succeeded" && m(&v, "balanceMicros") <= -2 * USD && v["standing"] == json!({ "standing": "read_only", "why": "overdrawn" }),
        &v,
    );
    let notices = notices_now(&owner)?;
    let said = credit(&notices).unwrap_or_default();
    s.ok(
        "past the overdraft, they are told that too, in Settings' words",
        said["title"] == "Your fragments are read-only, and your agents are stopped" && said["text"] == "The balance reached the overdraft; credit that brings it above zero ends it." && (if sold { said["actions"] == buy } else { true }),
        &notices,
    );
    // the fragment trusts what it heard of its owner's standing for up to a minute
    lever(api, &name, "forget-standing", json!({}))?;
    let w = api.op(&owner, &name, "note", "n-over", json!({ "text": "past the overdraft" }))?;
    let post = api.signed(&owner, "POST", &format!("/api/f/{name}/channels/talk"), Some(&json!({ "id": "p-over", "body": { "text": "hi" } })))?;
    let files = api.signed(&owner, "POST", &format!("/api/f/{name}/files"), Some(&json!({ "files": [{ "path": "a.txt", "text": "a" }] })))?;
    let deploy = api.signed(&owner, "POST", &format!("/api/f/{name}/deploy"), Some(&json!({})))?;
    let refused = [&w, &post, &files, &deploy].iter().all(|r| r.status == 402 && r.error() == "budget_used_up" && r.message().contains("read-only"));
    s.ok("then its mutations, posts, file writes and deploys are refused, 402, saying why", refused, format!("{w} | {post} | {files} | {deploy}"));
    let q = api.op(&owner, &name, "notes", "q", json!({}))?;
    let st = api.status(&owner, &name)?;
    s.ok(
        "while its reads still serve",
        q.status == 200 && q.body["result"]["notes"].as_array().is_some_and(|n| n.iter().any(|t| t == "at zero")) && st.status == 200,
        format!("{q} | {st}"),
    );
    let over = api.create(&owner, &s.named(api, &owner, "ledger-over")?)?;
    s.ok("nor do they make a new fragment, 402, saying why", over.status == 402 && over.error() == "budget_used_up" && over.message().contains("read-only"), &over);

    // its cron and its triggers start no runs: each is a blocked run, saying why (Paul, 2026-10-03)
    lever(api, &trig, "forget-standing", json!({}))?;
    lever(api, &trig, "cron-now", json!({}))?;
    let cron = s.eventually(wait, || blocked("tick", "cron").is_some());
    s.ok("past the overdraft its cron starts no run: the tick is a blocked run, saying why", cron && succeeded("tick", "cron") == 1, json!(runs("tick")));
    let said = || {
        api.signed(&owner, "GET", &format!("/api/f/{trig}/events?tail=50"), None)
            .ok()
            .and_then(|r| r.body["events"].as_array().and_then(|l| l.iter().find(|e| e["kind"] == "schedules.blocked").cloned()))
    };
    let told = s.eventually(wait, || said().is_some());
    s.ok(
        "nor does its scheduled record append: one event says why",
        told && pings() == 1 && said().is_some_and(|e| e["summary"].as_str().is_some_and(|t| t.contains("did not fire") && t.contains("read-only"))),
        json!({ "event": said(), "pings": pings() }),
    );
    s.commit(&tc, &[("notes/past.md", Some(b"past the overdraft"))]);
    let filed = s.eventually(wait, || blocked("filed", "files").is_some());
    s.ok("nor does a file trigger, for a commit to main from outside", filed && succeeded("filed", "files") == 0, json!(runs("filed")));
    let held = blocked("tick", "cron").map(|r| r["id"].clone()).unwrap_or_default();
    let r = api.signed(&owner, "POST", &format!("/api/f/{trig}/replay"), Some(&json!({ "run": held })))?;
    s.ok("and a replay of the blocked run is refused, 402, saying why", r.status == 402 && r.error() == "budget_used_up" && r.message().contains("read-only"), &r);

    let top = m(&ledger(api, &owner), "balanceMicros").unsigned_abs() as i64 + USD;
    command(&owner_id, "grant", json!({ "id": "g-top", "micros": top, "by": op_id, "why": "a top-up" }))?;
    lever(api, &name, "forget-standing", json!({}))?;
    let w = api.op(&owner, &name, "note", "n-top", json!({ "text": "after the top-up" }))?;
    let v = ledger(api, &owner);
    s.ok("a top-up above zero restores writes", w.status == 200 && v["standing"]["standing"] == "ok", format!("{w} | {v}"));
    let notices = notices_now(&owner)?;
    s.ok("and they are told of credit no more", credit(&notices).is_none(), &notices);
    lever(api, &trig, "forget-standing", json!({}))?;
    lever(api, &trig, "cron-now", json!({}))?;
    let cron = s.eventually(wait, || succeeded("tick", "cron") == 2);
    s.commit(&tc, &[("notes/after.md", Some(b"after the top-up"))]);
    let filed = s.eventually(wait, || succeeded("filed", "files") == 1);
    let pinged = s.eventually(wait, || pings() == 2);
    s.ok("and its cron and file triggers start runs again, and its scheduled record appends", cron && filed && pinged, json!({ "tick": runs("tick"), "filed": runs("filed"), "pings": pings() }));
    let r = api.signed(&owner, "POST", &format!("/api/f/{trig}/replay"), Some(&json!({ "run": held })))?;
    let replayed = s.eventually(wait, || {
        api.signed(&owner, "GET", &format!("/api/f/{trig}/runs/{held}"), None).is_ok_and(|r| r.body["status"] == "succeeded" && r.body["attempt"] == 2)
    });
    s.ok("and the run blocked past the overdraft replays", r.status == 200 && replayed, &r);

    // ---- a fragment's cap stops everyone but its owner (decision 26)
    let visitor = api.person()?;
    let visitor_id = api.identity(&visitor)?;
    api.share(&name, &visitor_id, "viewer")?;
    let r = api.signed(&visitor, "PUT", &format!("/api/f/{name}/cap"), Some(&json!({ "id": "c0", "micros": 1 })))?;
    s.ok("only a fragment's owner sets its cap", r.status == 403, &r);
    let cap = json!({ "id": "c1", "micros": 1_000 });
    let r = api.signed(&owner, "PUT", &format!("/api/f/{name}/cap"), Some(&cap))?;
    let again = api.signed(&owner, "PUT", &format!("/api/f/{name}/cap"), Some(&cap))?;
    let conflict = api.signed(&owner, "PUT", &format!("/api/f/{name}/cap"), Some(&json!({ "id": "c1", "micros": 2_000 })))?;
    let bad = api.signed(&owner, "PUT", &format!("/api/f/{name}/cap"), Some(&json!({ "id": "c2", "micros": -1 })))?;
    s.ok(
        "the owner sets it ($0.001 here), once by its id; another body is 409, a negative cap 400",
        r.status == 200 && r.body["capMicros"] == 1_000 && again.status == 200 && conflict.status == 409 && bad.status == 400,
        format!("{r} | {again} | {conflict} | {bad}"),
    );
    let v = ledger(api, &owner);
    let spent = v["fragments"].as_array().and_then(|f| f.iter().find(|f| f["fragment"] == name.as_str()).cloned()).unwrap_or_default();
    s.ok("the owner's ledger shows the fragment's month against its cap", spent["capMicros"] == 1_000 && m(&spent, "spentMicros") > 1_000, &spent);
    let calls = s.ai.calls().len();
    let r = api.op(&visitor, &name, "ask", "v-1", json!({ "text": "from a visitor" }))?;
    let theirs = settle(api, &owner, &name, started(&r), &["succeeded", "held"], wait);
    s.ok(
        "past its cap, a visitor's AI step is refused, saying why",
        theirs["status"] == "held" && theirs["error"].as_str().is_some_and(|e| e.contains("cap this month")) && s.ai.calls().len() == calls,
        &theirs,
    );
    let r = api.op(&visitor, &name, "decide", "decision-visitor-cap", decision.clone())?;
    let theirs = settle(api, &owner, &name, started(&r), &["succeeded", "held"], wait);
    s.ok("past its cap, a visitor's decision is refused before its vendor call", theirs["status"] == "held" && theirs["error"].as_str().is_some_and(|e| e.contains("cap this month")) && s.ai.calls().len() == calls, &theirs);
    let r = api.op(&owner, &name, "decide", "decision-owner-cap", decision)?;
    let ours = settle(api, &owner, &name, started(&r), &["succeeded", "held"], wait);
    s.ok("the owner's decision can still run past their fragment's cap", ours["status"] == "succeeded", &ours);
    let r = api.op(&owner, &name, "ask", "o-1", json!({ "text": "from its owner" }))?;
    let ours = settle(api, &owner, &name, started(&r), &["succeeded", "held"], wait);
    s.ok("while its owner's goes on", ours["status"] == "succeeded" && ours["output"]["text"] == "echo: from its owner", &ours);
    let r = api.signed(&owner, "PUT", &format!("/api/f/{name}/cap"), Some(&json!({ "id": "c3", "micros": null })))?;
    s.ok("a cap goes back to the default ($5)", r.status == 200 && r.body["capMicros"] == 5 * USD && r.body["default"] == true, &r);

    // ---- the model route, called as an agent: metered from the final usage
    let hand = Keys::generate();
    let reg = "/api/identities";
    let r = api.signed(&owner, "POST", reg, Some(&json!({ "kind": "agent", "proof": api.proof(&hand, "POST", reg, &owner) })))?;
    anyhow::ensure!(r.status == 200, "an agent of the owner's: {r}");
    let route = MODEL_ROUTE;
    let chat = |stream: bool| json!({ "model": "cheap", "stream": stream, "messages": [{ "role": "user", "content": "hello" }] });
    let aig = || entries(api, &owner_id, "aig:");
    let before = aig().len();
    s.ai.set_usage(&[Used { prompt: 50, cached: 0, completion: 20 }]);
    let r = api.signed(&hand, "POST", route, Some(&chat(false)))?;
    let paid = charge(&tokens(CHEAP, 50, 0, 20));
    let landed = s.eventually(wait, || aig().len() == before + 1 && aig().iter().any(|e| charged(e) == Some(paid)));
    s.ok(
        "an unstreamed call answers OpenAI's shape, and is charged after it, from its usage",
        r.status == 200 && r.body["choices"][0]["message"]["content"] == "echo: hello" && landed,
        json!({ "answer": r.body, "entries": aig() }),
    );
    s.ai.set_usage(&[Used { prompt: 40, cached: 10, completion: 30 }]);
    let r = api.signed(&hand, "POST", route, Some(&chat(true)))?;
    let lines: Vec<Value> = r.text.lines().filter_map(|l| l.strip_prefix("data: ")).filter(|d| *d != "[DONE]").filter_map(|d| serde_json::from_str(d).ok()).collect();
    let last = lines.last().cloned().unwrap_or_default();
    let shaped = lines.iter().filter(|l| l["choices"].as_array().is_some_and(|c| !c.is_empty())).all(|l| l.get("usage").is_none())
        && last["choices"] == json!([]) && last["usage"]["completion_tokens"] == 30;
    let streamed = charge(&tokens(CHEAP, 30, 10, 30));
    let landed = s.eventually(wait, || aig().iter().any(|e| charged(e) == Some(streamed)));
    s.ok("a streamed call reaches the client in OpenAI's shape (usage once, last)", r.status == 200 && shaped, &r.text);
    s.ok("its bytes are the ones pinned", ids_masked(&r.text) == STREAMED_WORKERS_AI, ids_masked(&r.text));
    s.ok("and is charged from its last, cumulative usage only", landed, json!(aig()));
    // a client that goes away mid-answer: the call is read on, and charged
    s.ai.set_usage(&[Used { prompt: 41, cached: 0, completion: 7 }]);
    s.ai.pace_next(&[Pace { every_ms: 0, thinking: 0, hold_ms: 0 }]);
    s.ai.hold_streams();
    let before = aig().len();
    let hung = api.signed_hung_up(&hand, route, &chat(true));
    s.ai.release_streams();
    let (status, read) = hung?;
    let gone = charge(&tokens(CHEAP, 41, 0, 7));
    let landed = s.eventually(wait, || aig().len() == before + 1 && aig().iter().any(|e| charged(e) == Some(gone)));
    s.ok(
        "a client that hangs up after the answer's first event leaves the call read on to its usage, and charged from it",
        status == 200 && read.starts_with("data: ") && !read.contains("[DONE]") && landed,
        json!({ "status": status, "read": read, "entries": aig() }),
    );
    quote(s, api, &hand, &owner, &owner_id, wait)?;
    let (before, said) = (aig().len(), logged(s, "ledger.unknown-usage"));
    s.ai.break_next();
    let r = api.signed(&hand, "POST", route, Some(&chat(true)))?;
    let loud = s.eventually(wait, || logged(s, "ledger.unknown-usage") > said);
    s.ok(
        "a stream that broke before its usage is charged nothing, said aloud (ledger.unknown-usage): billing never stops an agent",
        r.status == 200 && loud && aig().len() == before,
        json!({ "loud": loud, "entries": aig().len() - before }),
    );
    gate_waits_on_no_ledger(s, api, &hand, &owner_id)?;
    cap_mid_stream(s, api, wait)?;
    reads_write_nothing(s, api, &operator)?;
    racing_calls(s, api, wait)?;
    fallback(s, api, &hand, &owner_id, wait)?;
    let r = api.signed(&hand, "POST", route, Some(&json!({ "model": "high", "messages": [{ "role": "user", "content": "hi" }] })))?;
    s.ok("a model that is no route's and no model's id (high) is refused, naming those it may (400)", r.status == 400 && r.message().contains("GET /v1/models lists them"), &r);
    by_id(s, api, &hand, &owner, &owner_id, wait)?;
    vision(s, api, wait)?;
    transcription(s, api, wait)?;
    decisions_route(s, api, wait)?;
    embeddings_route(s, api, wait)?;
    let r = api.signed(&owner, "POST", route, Some(&chat(false)))?;
    s.ok("a person does not call the model route (an agent does, for whom its owner pays)", r.status == 403, &r);
    let elsewhere = s.named(api, &visitor, "ledger-elsewhere")?;
    s.create(api, &visitor, &elsewhere)?;
    let r = api.signed(&hand, "POST", &format!("{route}?fragment={}", url_enc(&elsewhere)), Some(&chat(false)))?;
    s.ok("a call names only a fragment its agent is in", r.status == 403, &r);
    api.signed(&owner, "PUT", &format!("/api/f/{name}/members/{}", fragment_core::npub::encode(hand.pubkey_hex())), Some(&json!({ "role": "editor" })))?;
    api.signed(&owner, "PUT", &format!("/api/f/{name}/cap"), Some(&json!({ "id": "c4", "micros": 1_000 })))?;
    // `for` names only the agent's own owner (permit::may_act_for): a turn
    // naming anyone else is refused as it is signed, before any fragment
    let r = api.signed(&hand, "POST", &format!("{route}?fragment={}&for={}", url_enc(&name), url_enc(&visitor_id)), Some(&chat(false)))?;
    s.ok(
        "an agent turn naming someone other than its owner (`for`) is refused, 403",
        r.status == 403 && r.message().contains("its own owner"),
        &r,
    );
    let r = api.signed(&hand, "POST", &format!("{route}?fragment={}&for={}", url_enc(&name), url_enc(&owner_id)), Some(&chat(false)))?;
    s.ok("and one for its owner goes on", r.status == 200, &r);

    // ---- the meters: requests, dynamic workers and storage, once each
    s.ai.clear_script();
    meters(s, api, wait)
}

/// A quote (FIN-448; docs/ledger.md, A quote): an agent quotes a job of
/// model calls for its owner, by the tier's name and by its model's id,
/// beside names the book does not price; the answer is the owner's ledger
/// beside each item's charge, and the calls, made, are charged what it
/// said.
fn quote(s: &mut Suite, api: &Api, hand: &Keys, owner: &Keys, owner_id: &str, wait: Duration) -> Result<()> {
    const QUOTE: &str = "/api/ledger/quote";
    // tokens no other call of the lane's reports
    let (input, output) = (321u64, 47u64);
    let ask = json!({ "items": [
        { "model": "cheap", "input": input, "output": output, "calls": 2 },
        { "model": CHEAP, "input": input, "output": output },
        { "key": "e2e-no-such-key", "calls": 3 },
        { "model": "e2e-no-such-model", "input": 1 },
    ] });
    let each = charge(&tokens(CHEAP, input, 0, output));
    // the owner's ledger read beside it: a meter landing between the two
    // reads moves one, so they are read again until both are one moment's
    let (mut status, mut quoted, mut theirs) = (0, Value::Null, Value::Null);
    let same = s.eventually(wait, || {
        (status, quoted) = api.signed(hand, "POST", QUOTE, Some(&ask)).map_or((0, Value::Null), |r| (r.status, r.body));
        theirs = ledger(api, owner);
        status == 200 && quoted["ledger"] == theirs
    });
    let items = &quoted["items"];
    s.ok(
        "an agent's quote is its owner's: its owner's ledger beside each item priced as the ledger charges it, a tier by the model it runs, and what is left",
        same
            && items[0] == json!({ "pricedAs": CHEAP, "eachMicros": each, "calls": 2, "chargeMicros": 2 * each })
            && items[1] == json!({ "pricedAs": CHEAP, "eachMicros": each, "calls": 1, "chargeMicros": each })
            && m(&quoted, "totalMicros") == 3 * each
            && m(&quoted, "leftMicros") == m(&theirs, "balanceMicros").max(0),
        &quoted,
    );
    s.ok(
        "a name the book does not price is said so, never guessed, and adds nothing",
        items[2] == json!({ "pricedAs": "e2e-no-such-key", "calls": 3, "unknown": "no_price" }) && items[3] == json!({ "pricedAs": "e2e-no-such-model", "calls": 1, "unknown": "no_price" }),
        &quoted,
    );
    let theirs_too = api.signed(owner, "POST", QUOTE, Some(&json!({ "items": [] })))?;
    let bad = api.signed(hand, "POST", QUOTE, Some(&json!({ "items": [{ "key": "fal", "calls": 0 }] })))?;
    let misspelt = api.signed(hand, "POST", QUOTE, Some(&json!({ "items": [{ "model": "cheap", "inputs": 5 }] })))?;
    let unsigned = api.unsigned("POST", QUOTE, Some(&ask))?;
    s.ok(
        "a person quotes nothing to read what is left; calls out of bounds and a misspelt field are refused (400), and no one unsigned is quoted",
        theirs_too.status == 200 && theirs_too.body["items"] == json!([]) && theirs_too.body["totalMicros"] == 0 && bad.status == 400 && misspelt.status == 400 && unsigned.status == 401,
        format!("{theirs_too} | {bad} | {misspelt} | {unsigned}"),
    );
    // the job, made: three calls of those tokens
    let rows = || entries(api, owner_id, "aig:").into_iter().filter(|e| *usage(e) == json!(tokens(CHEAP, input, 0, output))).filter_map(|e| charged(&e)).collect::<Vec<_>>();
    let before = rows();
    s.ai.set_usage(&[Used { prompt: input, cached: 0, completion: output }; 3]);
    let mut answered = vec![];
    for _ in 0..3 {
        answered.push(api.signed(hand, "POST", MODEL_ROUTE, Some(&hello()))?.status);
    }
    let landed = s.eventually(wait, || rows().len() == before.len() + 3);
    let after = rows();
    let charged_total: i64 = after.iter().sum::<i64>() - before.iter().sum::<i64>();
    s.ok(
        "the calls quoted, made, are charged what the quote said",
        answered == [200, 200, 200] && landed && charged_total == m(&quoted, "totalMicros"),
        json!({ "quoted": quoted["totalMicros"], "charged": charged_total, "rows": after, "answered": answered }),
    );
    Ok(())
}

/// A model by its own id (Paul, 2026-10-16: "be able to run `/model` with
/// hermes and see the real model"): an agent's call naming one runs on its
/// slot, metered at its price, falling back as that slot does; one no slot
/// runs is refused, naming the ids the route takes; and the route lists
/// them, to an agent alone.
fn by_id(s: &mut Suite, api: &Api, hand: &Keys, owner: &Keys, owner_id: &str, wait: Duration) -> Result<()> {
    let aig = || entries(api, owner_id, "aig:");
    let say = |model: &str| json!({ "model": model, "messages": [{ "role": "user", "content": "hi" }] });
    let tried = |s: &Suite, from: usize| s.ai.calls()[from..].iter().map(|c| c.model.clone()).collect::<Vec<_>>();
    let settled_at = |micros: i64, model: &str| aig().iter().any(|e| charged(e) == Some(micros) && usage(e)["model"] == model);
    let (calls, before) = (s.ai.calls().len(), quiet(api, owner_id, "aig:"));
    s.ai.set_usage(&[Used { prompt: 30, cached: 0, completion: 11 }]);
    let r = api.signed(hand, "POST", MODEL_ROUTE, Some(&say(GLM)))?;
    let priced = charge(&tokens(GLM, 30, 0, 11));
    let settled = s.eventually(wait, || aig().len() == before + 1 && settled_at(priced, GLM));
    s.ok(
        "a call naming a model by its own id (GLM-5.3, the medium tier's) runs on it, charged at its price",
        r.status == 200 && r.body["choices"][0]["message"]["content"] == "echo: hi" && tried(s, calls) == [GLM] && settled,
        json!({ "status": r.status, "tried": tried(s, calls), "entries": aig().len() - before }),
    );
    // the cheap tier's id, its caller's tier said: the cheap slot's, which falls back
    let (calls, before) = (s.ai.calls().len(), quiet(api, owner_id, "aig:"));
    s.ai.fail_next(&[429]);
    s.ai.set_usage(&[Used { prompt: 20, cached: 0, completion: 7 }]);
    let r = api.call(Call { method: "POST", url: format!("{}{MODEL_ROUTE}", api.base), body: Some(say(CHEAP).to_string().into_bytes()), content_type: Some("application/json"), keys: Some(hand), extra: vec![("x-fragment-tier", "cheap".into())], ..Call::default() })?;
    let priced = charge(&tokens(FALLBACK, 20, 0, 7));
    let settled = s.eventually(wait, || aig().len() == before + 1 && settled_at(priced, FALLBACK));
    s.ok(
        "one naming the cheap tier's model by its id, its tier said, is the cheap tier's call: its 429 is made once more on the fallback model, charged once",
        r.status == 200 && tried(s, calls) == [CHEAP, FALLBACK] && settled,
        json!({ "status": r.status, "tried": tried(s, calls), "entries": aig().len() - before }),
    );
    // a third route (FIN-1185), said by its name alone, a name no code knows: its slot's model, at its price
    let (calls, before) = (s.ai.calls().len(), quiet(api, owner_id, "aig:"));
    s.ai.set_usage(&[Used { prompt: 12, cached: 0, completion: 5 }]);
    let unnamed = json!({ "messages": [{ "role": "user", "content": "hi" }] });
    let r = api.call(Call { method: "POST", url: format!("{}{MODEL_ROUTE}", api.base), body: Some(unnamed.to_string().into_bytes()), content_type: Some("application/json"), keys: Some(hand), extra: vec![("x-fragment-tier", crate::THIRD_ROUTE.into())], ..Call::default() })?;
    let priced = charge(&tokens(FALLBACK, 12, 0, 5));
    let settled = s.eventually(wait, || aig().len() == before + 1 && settled_at(priced, FALLBACK));
    s.ok(
        "a call naming no model, its route a third one said by its name, runs on that route's model, charged at its price",
        r.status == 200 && tried(s, calls) == [FALLBACK] && settled,
        json!({ "status": r.status, "tried": tried(s, calls), "entries": aig().len() - before }),
    );
    let (calls, before) = (s.ai.calls().len(), quiet(api, owner_id, "aig:"));
    let r = api.signed(hand, "POST", MODEL_ROUTE, Some(&say("gpt-4o")))?;
    let said = r.message().to_string();
    s.ok(
        "an id no slot runs is refused (400), nothing charged or sent, naming the ids the route takes and none of its names",
        r.status == 400 && [CHEAP, GLM, FALLBACK].iter().all(|id| said.contains(id)) && !said.contains("cheap") && tried(s, calls).is_empty() && aig().len() == before,
        &r,
    );
    let r = api.call(Call { method: "POST", url: format!("{}{MODEL_ROUTE}", api.base), body: Some(say(GLM).to_string().into_bytes()), content_type: Some("application/json"), keys: Some(hand), extra: vec![("x-fragment-tier", "cheapest".into())], ..Call::default() })?;
    s.ok("a route said that is none is refused, naming the routes (400)", r.status == 400 && r.message().contains(&format!("x-fragment-tier names one of this deployment's routes: cheap, medium, {}", crate::THIRD_ROUTE)), &r);
    let r = api.signed(hand, "GET", MODELS_ROUTE, None)?;
    let listed: Vec<&str> = r.body["data"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str()).collect();
    s.ok(
        "the route lists the ids it takes (GET /api/models/v1/models), OpenAI's list, each once, and nothing of where each runs",
        r.status == 200 && r.body["object"] == "list" && listed == [CHEAP, GLM, FALLBACK] && r.body["data"].as_array().is_some_and(|d| d.iter().all(|m| m["object"] == "model")) && !r.text.contains("workers_ai"),
        &r,
    );
    let r = api.signed(owner, "GET", MODELS_ROUTE, None)?;
    s.ok("a person lists none: the route is an agent's", r.status == 403, &r);
    Ok(())
}

/// The gate (decision 62; docs/ledger.md, "The gate"): a paid call waits
/// on no ledger in the common case. With the payer's ledger slowed to 10 s
/// an answer (the `slow` lever), a call whose gate heard the payer within
/// the minute answers at once; one whose gate must ask waits at most the
/// gate's 1.5 s, then goes on (a ledger that does not answer refuses
/// nothing); and both are charged once the ledger answers the queue.
fn gate_waits_on_no_ledger(s: &mut Suite, api: &Api, hand: &Keys, owner_id: &str) -> Result<()> {
    let call = || api.signed(hand, "POST", MODEL_ROUTE, Some(&json!({ "model": "cheap", "messages": [{ "role": "user", "content": "quick" }] })));
    let slow = |ms: u64| api.unsigned("POST", "/api/test/ledger", Some(&json!({ "identity": owner_id, "op": "slow", "ms": ms })));
    let aig = || entries(api, owner_id, "aig:");
    let before = aig().len();
    // the gate hears the owner now
    let warm = call()?;
    let slowed = slow(10_000)?;
    let quick = call()?;
    forget_gate(api, owner_id)?;
    let cold = call()?;
    // the ask beside it waits longer than the gate once did: kept when the slowed ledger answers
    let learned = gate_hears(s, api, owner_id, "allowed");
    // the queue's consumer waits on the slowed ledger, and its rows land after
    let all = s.eventually(Duration::from_secs(90), || aig().len() == before + 3);
    let restored = slow(0)?;
    s.ok(
        "with its payer's ledger slowed to 10 s an answer, a call whose gate heard the payer within the minute answers, asking nothing",
        warm.status == 200 && slowed.status == 200 && quick.status == 200 && quick.body["choices"][0]["message"]["content"] == "echo: quick",
        &quick,
    );
    s.ok(
        "one whose gate heard nothing answers, its ledger asked beside it, and that ledger's answer, 10 s late, is kept for the next call; every call is charged once the ledger answers",
        cold.status == 200 && (learned || !s.one_isolate()) && all && restored.status == 200,
        json!({ "cold": cold.status, "learned": learned, "rows": aig().len() - before }),
    );
    Ok(())
}

/// A cap reached mid-stream (FIN-320: the gate off the call path): a
/// payer's ledger refuses (its lending used up) while their agent's
/// streamed call is held after its first delta, the gate cold. The stream
/// still ends whole and is charged once at its usage; the refusal, heard
/// beside it, stops the next call before its vendor call.
fn cap_mid_stream(s: &mut Suite, api: &Api, wait: Duration) -> Result<()> {
    let payer = api.person()?;
    let payer_id = api.identity(&payer)?;
    let hand = Keys::generate();
    let reg = "/api/identities";
    let r = api.signed(&payer, "POST", reg, Some(&json!({ "kind": "agent", "proof": api.proof(&hand, "POST", reg, &payer) })))?;
    anyhow::ensure!(r.status == 200, "an agent of the payer's: {r}");
    let lent = api.unsigned("POST", "/api/test/ledger", Some(&json!({ "identity": payer_id, "op": "paid-calls", "max": 0 })))?;
    anyhow::ensure!(lent.status == 200, "the payer's lending: {lent}");
    let aig = || entries(api, &payer_id, "aig:");
    let before = aig().len();
    forget_gate(api, &payer_id)?;
    s.ai.pace_next(&[Pace { every_ms: 0, thinking: 0, hold_ms: 0 }]);
    s.ai.hold_streams();
    let chat = json!({ "model": "cheap", "stream": true, "messages": [{ "role": "user", "content": "a long one" }] });
    let (streamed, taught) = std::thread::scope(|t| {
        let streaming = t.spawn(|| api.signed(&hand, "POST", MODEL_ROUTE, Some(&chat)));
        // the stream is held mid-way while the gate hears the refusal
        let taught = gate_hears(s, api, &payer_id, "refused");
        s.ai.release_streams();
        (streaming.join().expect("the streamed call's thread"), taught)
    });
    let streamed = streamed?;
    let charged = s.eventually(wait, || aig().len() == before + 1);
    let calls = s.ai.calls().len();
    let next = api.signed(&hand, "POST", MODEL_ROUTE, Some(&hello()))?;
    s.ok(
        "a cap reached mid-stream: the stream, begun with its gate cold, ends whole ([DONE]) and is charged once; the refusal heard beside it stops the next call (402) before its vendor call",
        streamed.status == 200 && streamed.text.contains("data: [DONE]") && taught && charged && next.status == 402 && s.ai.calls().len() == calls,
        json!({ "taught": taught, "charged": aig().len() - before, "next": next.body }),
    );
    Ok(())
}

/// What a ledger has written (the `writes` lever): its rows since its
/// activation began, as SQLite counts them, and whether it holds a head.
fn writes(api: &Api, identity: &str) -> Result<Value> {
    let r = api.unsigned("POST", "/api/test/ledger", Some(&json!({ "identity": identity, "op": "writes" })))?;
    anyhow::ensure!(r.status == 200 && r.body["rows"].is_u64(), "the writes lever on {identity}: {r}");
    Ok(r.body)
}

/// A read writes nothing (F14): a ledger's first call makes it, writing
/// its head; after that its gate (`may-spend`) and its status read the
/// head as last written and answer, writing no row, head or alarm. Its
/// person has no fragment, so nothing of theirs is metered while it is
/// counted, and is a guest, whose creates their ledger's gate refuses,
/// asked each time (a create's gate keeps no answer).
fn reads_write_nothing(s: &mut Suite, api: &Api, operator: &Keys) -> Result<()> {
    let reader = api.person()?;
    let reader_id = api.identity(&reader)?;
    let unmade = writes(api, &reader_id)?;
    let first = ledger(api, &reader);
    let made = writes(api, &reader_id)?;
    s.ok(
        "a ledger's first call, a read of its status, makes it: its head written, a new person's default plan (a seat here)",
        unmade["head"] == false && made["head"] == true && made["rows"].as_u64() > unmade["rows"].as_u64() && first["plan"] == "seat",
        json!({ "unmade": unmade, "made": made, "first": first }),
    );
    let guest = api.signed(operator, "POST", &format!("/api/ledger/{reader_id}/plan"), Some(&json!({ "id": "reader-guest", "plan": "guest" })))?;
    anyhow::ensure!(guest.status == 200, "the reader made a guest: {guest}");
    let name = s.named(api, &reader, "ledger-reader")?;
    let before = writes(api, &reader_id)?;
    let mut answers = Vec::new();
    // bounded: three of each
    for _ in 0..3 {
        let create = api.create(&reader, &name)?;
        answers.push((create.status, create.error().to_string(), ledger(api, &reader)));
    }
    let after = writes(api, &reader_id)?;
    let refused = answers.iter().all(|(status, error, _)| *status == 403 && error == "forbidden");
    let same = answers.iter().all(|(_, _, read)| *read == answers[0].2) && answers[0].2["plan"] == "guest";
    s.ok(
        "then its reads write nothing: three creates its gate refuses (`may-spend`) and three reads of its status leave every row as it was, each answering as the first",
        refused && same && after["rows"] == before["rows"] && after["head"] == true,
        json!({ "before": before, "after": after, "answers": answers.iter().map(|(status, _, read)| json!([status, read])).collect::<Vec<_>>() }),
    );
    // its alarm lost (a sweep that failed, its retry unset too): the sweep
    // rolls each month, and a month's credit pays a debt, so a read sets it
    // again, as a change would
    let lost = api.unsigned("POST", "/api/test/ledger", Some(&json!({ "identity": reader_id, "op": "lose-alarm" })))?;
    let without = writes(api, &reader_id)?;
    let read = ledger(api, &reader);
    let with = writes(api, &reader_id)?;
    s.ok(
        "a ledger whose alarm was lost has it set again by its next read, so its sweep still rolls each month; the read answers as before",
        lost.status == 200 && without["alarm"] == false && with["alarm"] == true && read == answers[0].2,
        json!({ "without": without, "with": with, "read": read }),
    );
    Ok(())
}

/// Two paid calls racing (F14: the gate reads, writing nothing): a
/// payer's agent's two model calls at once, the gate cold, the payer's
/// ledger asked beside each, are each charged once, and the balance moves
/// by both charges and nothing else.
fn racing_calls(s: &mut Suite, api: &Api, wait: Duration) -> Result<()> {
    let payer = api.person()?;
    let payer_id = api.identity(&payer)?;
    let hand = Keys::generate();
    let reg = "/api/identities";
    let r = api.signed(&payer, "POST", reg, Some(&json!({ "kind": "agent", "proof": api.proof(&hand, "POST", reg, &payer) })))?;
    anyhow::ensure!(r.status == 200, "an agent of the payer's: {r}");
    let before = ledger(api, &payer);
    forget_gate(api, &payer_id)?;
    let call = || api.signed(&hand, "POST", MODEL_ROUTE, Some(&hello()));
    let (a, b) = std::thread::scope(|t| {
        let a = t.spawn(call);
        let b = t.spawn(call);
        (a.join().expect("a racing call's thread"), b.join().expect("a racing call's thread"))
    });
    let (a, b) = (a?, b?);
    let aig = || entries(api, &payer_id, "aig:");
    let both = s.eventually(wait, || aig().len() == 2);
    let charges: Vec<i64> = aig().iter().filter_map(charged).collect();
    let after = ledger(api, &payer);
    s.ok(
        "two paid calls racing, the gate cold and the payer's ledger asked beside each: each is charged once, and the balance moves by both charges and nothing else",
        a.status == 200
            && b.status == 200
            && both
            && charges.len() == 2
            && charges.iter().all(|c| *c > 0)
            && m(&before, "balanceMicros") - m(&after, "balanceMicros") == charges.iter().sum::<i64>(),
        json!({ "calls": [a.status, b.status], "charges": charges, "before": before, "after": after }),
    );
    Ok(())
}

/// The route's fallback (Paul, 2026-10-08): a call whose model fails before
/// answering (Workers AI's 502 "could not route request to AI model", as
/// GLM-5.3 Flash answered every call for five minutes on 2026-10-09) is
/// made once more, the same, on the fallback model, Inkling 2 Small, and
/// charged once at the fallback's prices; when the fallback fails too, its
/// failure is the call's, after two tries and no more, and nothing is
/// charged; a refusal of the request is never tried again.
fn fallback(s: &mut Suite, api: &Api, hand: &Keys, owner_id: &str, wait: Duration) -> Result<()> {
    let chat = |stream: bool| json!({ "model": "cheap", "stream": stream, "messages": [{ "role": "user", "content": "hello" }] });
    let aig = || entries(api, owner_id, "aig:");
    let tried = |s: &Suite, from: usize| s.ai.calls()[from..].iter().map(|c| c.model.clone()).collect::<Vec<_>>();
    s.ai.down(&[CHEAP]);
    let (calls, before) = (s.ai.calls().len(), quiet(api, owner_id, "aig:"));
    s.ai.set_usage(&[Used { prompt: 60, cached: 0, completion: 25 }]);
    let r = api.signed(hand, "POST", MODEL_ROUTE, Some(&chat(false)))?;
    let made = s.ai.calls()[calls..].to_vec();
    let fell = charge(&tokens(FALLBACK, 60, 0, 25));
    let settled = s.eventually(wait, || {
        let new = aig();
        new.len() == before + 1 && new.iter().filter(|e| charged(e) == Some(fell)).count() == 1
    });
    s.ok(
        "a call whose model is down is made once more, the same, on the fallback model (Inkling 2 Small), which answers it",
        r.status == 200
            && r.body["choices"][0]["message"]["content"] == "echo: hello"
            && tried(s, calls) == [CHEAP, FALLBACK]
            && made.len() == 2
            && made[0].body == made[1].body
            && made[0].metadata == made[1].metadata,
        json!({ "status": r.status, "answer": r.body, "tried": tried(s, calls) }),
    );
    s.ok("charged once, from the fallback's usage, at its prices", settled, json!({ "charge": fell, "entries": aig() }));
    let (calls, before) = (s.ai.calls().len(), quiet(api, owner_id, "aig:"));
    s.ai.set_usage(&[Used { prompt: 40, cached: 10, completion: 30 }]);
    let r = api.signed(hand, "POST", MODEL_ROUTE, Some(&chat(true)))?;
    let last = r.text.lines().filter_map(|l| l.strip_prefix("data: ")).filter(|d| *d != "[DONE]").filter_map(|d| serde_json::from_str::<Value>(d).ok()).next_back().unwrap_or_default();
    let streamed = charge(&tokens(FALLBACK, 30, 10, 30));
    let settled = s.eventually(wait, || aig().len() == before + 1 && aig().iter().any(|e| charged(e) == Some(streamed)));
    s.ok(
        "a streamed call falls back the same, streams the fallback's answer in OpenAI's shape, and is charged from its last usage at its prices",
        r.status == 200 && last["choices"] == json!([]) && last["usage"]["completion_tokens"] == 30 && tried(s, calls) == [CHEAP, FALLBACK] && settled,
        json!({ "status": r.status, "tried": tried(s, calls), "entries": aig().len() - before }),
    );
    s.ai.down(&[CHEAP, FALLBACK]);
    let (calls, before) = (s.ai.calls().len(), quiet(api, owner_id, "aig:"));
    let r = api.signed(hand, "POST", MODEL_ROUTE, Some(&chat(false)))?;
    s.ai.down(&[]);
    s.ok(
        "when the fallback is down too, its 502 is the call's, after two tries and no more, and nothing is charged",
        r.status == 502 && r.text.contains("could not route request to AI model") && tried(s, calls) == [CHEAP, FALLBACK] && aig().len() == before,
        json!({ "status": r.status, "answer": r.text, "tried": tried(s, calls) }),
    );
    let calls = s.ai.calls().len();
    s.ai.fail_next(&[400]);
    let r = api.signed(hand, "POST", MODEL_ROUTE, Some(&chat(false)))?;
    s.ok("a refusal of the request (400) is the call's: the fallback is not asked", r.status == 400 && tried(s, calls) == [CHEAP], json!({ "status": r.status, "tried": tried(s, calls) }));
    // a runtime's own switch when its model stalls (Hermes' `fallback_providers`): the route's `fallback`
    let named = |stream: bool| json!({ "model": "fallback", "stream": stream, "messages": [{ "role": "user", "content": "hello" }] });
    let (calls, before) = (s.ai.calls().len(), quiet(api, owner_id, "aig:"));
    s.ai.set_usage(&[Used { prompt: 30, cached: 0, completion: 10 }]);
    let r = api.signed(hand, "POST", MODEL_ROUTE, Some(&named(false)))?;
    let priced = charge(&tokens(FALLBACK, 30, 0, 10));
    let settled = s.eventually(wait, || aig().len() == before + 1 && aig().iter().any(|e| charged(e) == Some(priced)));
    s.ok(
        "`fallback` names the deployment's fallback model (a runtime's switch when its model stalls), and is charged at its prices",
        r.status == 200 && r.body["choices"][0]["message"]["content"] == "echo: hello" && tried(s, calls) == [FALLBACK] && settled,
        json!({ "status": r.status, "tried": tried(s, calls), "entries": aig().len() - before }),
    );
    s.ai.down(&[FALLBACK]);
    let calls = s.ai.calls().len();
    let r = api.signed(hand, "POST", MODEL_ROUTE, Some(&named(false)))?;
    s.ai.down(&[]);
    s.ok("and has no fallback of its own: its model's 502 is the call's, after one try", r.status == 502 && tried(s, calls) == [FALLBACK], json!({ "status": r.status, "tried": tried(s, calls) }));
    Ok(())
}

/// An image of about `bytes` as a `data:` URL: a PNG's head (1×1), then
/// filler, as the Workers AI fake reads it.
fn png_url(bytes: usize) -> String {
    use base64::Engine;
    let mut png = vec![
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15,
        0xc4, 0x89,
    ];
    let head = "data:image/png;base64,";
    // base64 is 4 characters for every 3 bytes
    let raw = (bytes.saturating_sub(head.len()) / 4 * 3).max(png.len());
    png.resize(raw, 0);
    format!("{head}{}", base64::engine::general_purpose::STANDARD.encode(&png))
}

/// The model route's `vision` (Paul, 2026-10-05): the deployment's vision
/// model, DeepSeek V4.1 Flash unless its config names another, for a runtime's
/// calls about an image (Hermes' screenshots: the hermes lane drives one),
/// metered on the payer's ledger as any call; and a call as large as
/// Hermes' shrunk screenshot fits the route, one past its cap refused
/// before anything is reserved or sent. Its payer is a person of its own,
/// whose credit covers the large call's worst case (its bytes as tokens).
fn vision(s: &mut Suite, api: &Api, wait: Duration) -> Result<()> {
    let owner = api.person()?;
    let owner_id = api.identity(&owner)?;
    let hand = &Keys::generate();
    let reg = "/api/identities";
    let r = api.signed(&owner, "POST", reg, Some(&json!({ "kind": "agent", "proof": api.proof(hand, "POST", reg, &owner) })))?;
    anyhow::ensure!(r.status == 200, "an agent of the owner's: {r}");
    let owner_id = owner_id.as_str();
    let route = MODEL_ROUTE;
    let look = |url: &str| json!({ "model": "vision", "messages": [{ "role": "user", "content": [{ "type": "text", "text": "what is on this screen?" }, { "type": "image_url", "image_url": { "url": url } }] }] });
    let aig = || entries(api, owner_id, "aig:");
    let (calls, before) = (s.ai.calls().len(), quiet(api, owner_id, "aig:"));
    let small = png_url(256);
    s.ai.set_usage(&[Used { prompt: 1_200, cached: 0, completion: 40 }]);
    let r = api.signed(hand, "POST", route, Some(&look(&small)))?;
    let call = s.ai.calls().get(calls).cloned();
    let shown = call.as_ref().is_some_and(|c| c.model == VISION && c.body.get("model").is_none() && c.body["messages"][0]["content"][1]["image_url"]["url"] == small.as_str());
    let priced = charge(&tokens(VISION, 1_200, 0, 40));
    let settled = s.eventually(wait, || aig().len() == before + 1 && aig().iter().any(|e| charged(e) == Some(priced)));
    s.ok(
        "`vision` runs the deployment's vision model (DeepSeek V4.1 Flash by default), the image as it was sent, and is charged on its payer's ledger",
        r.status == 200 && shown && settled,
        json!({ "status": r.status, "model": call.as_ref().map(|c| c.model.clone()), "entries": aig().len() - before }),
    );
    let r = api.signed(hand, "POST", route, Some(&json!({ "model": "medium", "messages": look(&small)["messages"] })))?;
    s.ok("an image sent to the medium tier is the model's refusal (GLM-5.3 reads none), passed through", r.status == 400 && r.text.contains("takes no image input"), &r);
    s.ai.down(&[VISION]);
    let calls = s.ai.calls().len();
    let r = api.signed(hand, "POST", route, Some(&look(&small)))?;
    s.ai.down(&[]);
    s.ok(
        "`vision` has no fallback (DeepSeek reads no images): its model's 502 is the call's, after one try",
        r.status == 502 && s.ai.calls().len() == calls + 1,
        json!({ "status": r.status, "calls": s.ai.calls().len() - calls }),
    );

    // Hermes shrinks a screenshot a call refused as too large to 5 MiB of
    // data URL and tries once more: that call fits
    let (calls, charged) = (s.ai.calls().len(), quiet(api, owner_id, "aig:"));
    let shrunk = png_url(fragment_core::models::IMAGE_DATA_URL_MAX_BYTES);
    let r = api.signed(hand, "POST", route, Some(&look(&shrunk)))?;
    let sent = s.ai.calls().get(calls).map(|c| c.body["messages"][0]["content"][1]["image_url"]["url"].as_str().map_or(0, str::len));
    s.ok(
        &format!("a call carrying Hermes' shrunk screenshot ({} bytes of image) fits the route and reaches the model whole", shrunk.len()),
        r.status == 200 && sent == Some(shrunk.len()),
        json!({ "status": r.status, "sent": sent, "message": r.message() }),
    );
    // its charge lands through the ledger's queue after its answer (on celld
    // more than a second after): the count the next call is held to is
    // taken once it has landed
    let landed = s.eventually(wait, || aig().len() == charged + 1);
    let (calls, before) = (s.ai.calls().len(), aig().len());
    anyhow::ensure!(landed, "the shrunk call's charge lands: {before} rows, {charged} before it");
    let over = png_url(fragment_core::models::MODEL_BODY_MAX_BYTES + 1024);
    let sent = api.signed(hand, "POST", route, Some(&look(&over)));
    let untouched = s.ai.calls().len() == calls && aig().len() == before;
    over_cap(s, "one past the route's cap is refused, 413, nothing charged or sent", sent, untouched)
}

/// A body past a route's cap: refused, 413, with nothing charged or sent
/// (`untouched`). celld answers the 413 from the declared length at once
/// and closes the connection on the body it never read, so this client's
/// upload breaks before it reads the answer (docs/self-host.md, found 31):
/// there, the 413 is a skip, and nothing charged or sent still a check.
fn over_cap(s: &mut Suite, label: &str, sent: Result<Reply>, untouched: bool) -> Result<()> {
    match sent {
        Ok(r) => s.ok(label, r.status == 413 && untouched, json!({ "status": r.status, "message": r.message() })),
        Err(e) if s.on_celld() => {
            s.skip(label, "celld closes the connection under the upload it refused, so this client never reads its 413 (docs/self-host.md, found 31)");
            s.ok(&format!("{label}: nothing charged or sent"), untouched, format!("{e:#}"));
        }
        Err(e) => return Err(e),
    }
    Ok(())
}

/// A transcription's form, as OpenAI's SDKs write it: each field, then the
/// audio as `file`.
fn transcription_form(fields: &[(&str, &str)], audio: &[u8]) -> Vec<u8> {
    let b = "e2e-form-77aa";
    let mut body = Vec::new();
    for (name, value) in fields {
        body.extend(format!("--{b}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes());
    }
    body.extend(format!("--{b}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"memo.wav\"\r\nContent-Type: audio/wav\r\n\r\n").as_bytes());
    body.extend(audio);
    body.extend(format!("\r\n--{b}--\r\n").as_bytes());
    body
}

/// A transcription, signed by `keys`: the form's fields and its audio.
pub(super) fn transcription_call(api: &Api, keys: &Keys, fields: &[(&str, &str)], audio: &[u8]) -> Result<Reply> {
    api.call(Call {
        method: "POST",
        url: format!("{}{TRANSCRIBE_ROUTE}", api.base),
        body: Some(transcription_form(fields, audio)),
        content_type: Some("multipart/form-data; boundary=e2e-form-77aa"),
        keys: Some(keys),
        ..Call::default()
    })
}

/// The model route's decisions (docs/api.md, Models): an agent's `POST
/// /api/models/v1/decide`, a job's `ai.decide` input with its media
/// inline, on the Clef family, its owner paying: charged after it at the
/// input tokens it counted, answered as the step is; refused before
/// anything is sent when it is no decision the route takes; the model's
/// refusal passed through and charged nothing; a malformed answer charged,
/// and 502; never a person's. Its payer is a person of its own.
fn decisions_route(s: &mut Suite, api: &Api, wait: Duration) -> Result<()> {
    use base64::Engine;
    use fragment_core::decide::Model;
    let owner = api.person()?;
    let owner_id = api.identity(&owner)?;
    let hand = &Keys::generate();
    let reg = "/api/identities";
    let r = api.signed(&owner, "POST", reg, Some(&json!({ "kind": "agent", "proof": api.proof(hand, "POST", reg, &owner) })))?;
    anyhow::ensure!(r.status == 200, "an agent of the owner's: {r}");
    let owner_id = owner_id.as_str();
    let aig = || entries(api, owner_id, "aig:");
    let settled_at = |charge: i64| aig().iter().any(|e| charged(e) == Some(charge));
    let snack = json!({ "snack": { "type": "predicate", "instructions": "Is it a snack?" } });
    let asked = json!({ "input": "kale chips", "questions": snack });
    s.ai.clear_script();
    let (calls, before) = (s.ai.calls().len(), quiet(api, owner_id, "aig:"));
    s.ai.set_usage(&[Used { prompt: 400, cached: 0, completion: 0 }]);
    let r = api.signed(hand, "POST", DECIDE_ROUTE, Some(&asked))?;
    let call = s.ai.calls().get(calls).cloned();
    let priced = charge(&tokens(Model::ClefFlash.id(), 400, 0, 0));
    let settled = s.eventually(wait, || aig().len() == before + 1 && settled_at(priced));
    s.ok(
        "an agent's decision runs clef-flash unless named, answers as the step does ({model, answers, usage}), and is charged on its owner's ledger at its input tokens",
        r.status == 200 && r.body["model"] == Model::ClefFlash.id() && r.body["answers"]["snack"] == json!({ "type": "predicate", "probability": 0.5 })
            && call.as_ref().is_some_and(|c| c.model == Model::ClefFlash.id() && c.body["state"] == "kale chips" && c.authorization.is_none()) && settled,
        json!({ "status": r.status, "answer": r.body, "entries": aig() }),
    );
    let memo = format!("data:audio/wav;base64,{}", base64::engine::general_purpose::STANDARD.encode(spoken_wav("is this a snack", 1)));
    let heard = json!({ "model": "clef-omni", "input": "a voice memo", "questions": snack, "media": [{ "data": memo }] });
    let (calls, before) = (s.ai.calls().len(), quiet(api, owner_id, "aig:"));
    s.ai.set_usage(&[Used { prompt: 900, cached: 0, completion: 0 }]);
    let r = api.signed(hand, "POST", DECIDE_ROUTE, Some(&heard))?;
    let call = s.ai.calls().get(calls).cloned();
    let priced = charge(&tokens(Model::ClefOmni.id(), 900, 0, 0));
    let settled = s.eventually(wait, || aig().len() == before + 1 && settled_at(priced));
    s.ok(
        "a voice memo inline is heard on clef-omni, at its price",
        r.status == 200 && r.body["model"] == Model::ClefOmni.id() && call.as_ref().is_some_and(|c| c.model == Model::ClefOmni.id() && c.body["audio"] == json!([memo])) && settled,
        json!({ "status": r.status, "answer": r.body }),
    );
    let (calls, before) = (s.ai.calls().len(), quiet(api, owner_id, "aig:"));
    let mut refused = Vec::new();
    for (body, why) in [
        (json!({ "input": "a voice memo", "questions": snack, "media": [{ "data": memo }] }), "clef-omni alone"),
        (json!({ "input": "chips", "questions": snack, "media": [{ "sha256": "a".repeat(64), "type": "image/png" }] }), "carries its media inline"),
        (json!({ "model": "cheap", "input": "chips", "questions": snack }), "model is one of"),
        (json!({ "state": "chips", "questions": snack }), "and nothing else"),
    ] {
        let r = api.signed(hand, "POST", DECIDE_ROUTE, Some(&body))?;
        refused.push((r.status == 400 && r.message().contains(why), r.status, r.message().to_string()));
    }
    s.ok(
        "audio for clef-flash, a blob (an agent's media is inline), a model no Clef's, and the provider's own names are refused, 400, saying why, nothing charged or sent",
        refused.iter().all(|(ok, _, _)| *ok) && s.ai.calls().len() == calls && aig().len() == before,
        format!("{refused:?}"),
    );
    s.ai.fail_next(&[400]);
    let r = api.signed(hand, "POST", DECIDE_ROUTE, Some(&asked))?;
    s.ok("the model's refusal is passed through, and nothing is charged", r.status == 400 && aig().len() == before, json!({ "status": r.status, "entries": aig() }));
    s.ai.decide_next(&[json!({ "answers": {}, "usage": { "input_tokens": 300 } })]);
    let r = api.signed(hand, "POST", DECIDE_ROUTE, Some(&asked))?;
    let priced = charge(&tokens(Model::ClefFlash.id(), 300, 0, 0));
    let settled = s.eventually(wait, || aig().len() == before + 1 && settled_at(priced));
    s.ok("an answer that does not answer what was asked is 502, and charged: it was paid for", r.status == 502 && r.message().contains("question set") && settled, json!({ "status": r.status, "message": r.message() }));
    let r = api.signed(&owner, "POST", DECIDE_ROUTE, Some(&asked))?;
    s.ok("a person does not call it (an agent does, for whom its owner pays)", r.status == 403, &r);
    Ok(())
}

/// The model route's embeddings (fragment_core::embed): OpenAI's shape on
/// the deployment's embeddings slot, BGE-M3 on Workers AI unnamed (the
/// fake's vectors: words hashed), each unit length, its answer naming its
/// space; charged on the agent's owner's ledger after it, at the input
/// tokens counted from what it sent (Workers AI reports none); refused
/// past its bounds before anything is sent or charged, its model's own
/// refusal passed through uncharged, and refused for a person.
fn embeddings_route(s: &mut Suite, api: &Api, wait: Duration) -> Result<()> {
    use base64::Engine;
    use fragment_core::embed::{estimated_tokens, MODEL_DEFAULT};
    let owner = api.person()?;
    let owner_id = api.identity(&owner)?;
    let hand = &Keys::generate();
    let reg = "/api/identities";
    let r = api.signed(&owner, "POST", reg, Some(&json!({ "kind": "agent", "proof": api.proof(hand, "POST", reg, &owner) })))?;
    anyhow::ensure!(r.status == 200, "an agent of the owner's: {r}");
    let owner_id = owner_id.as_str();
    let aig = || entries(api, owner_id, "aig:");
    let settled_at = |charge: i64| aig().iter().any(|e| charged(e) == Some(charge));
    let texts = ["the harbour lantern audit", "an audit of the harbour lantern", "quarterly tax forms"].map(String::from);
    let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>();
    s.ai.clear_script();
    let (calls, before) = (s.ai.calls().len(), quiet(api, owner_id, "aig:"));
    let r = api.signed(hand, "POST", EMBEDDINGS_ROUTE, Some(&json!({ "input": texts, "model": "embeddings" })))?;
    let call = s.ai.calls().get(calls).cloned();
    let vectors: Vec<Vec<f32>> = r.body["data"].as_array().into_iter().flatten().map(|d| d["embedding"].as_array().into_iter().flatten().filter_map(Value::as_f64).map(|x| x as f32).collect()).collect();
    let theirs = vectors.len() == texts.len() && vectors.iter().zip(&texts).all(|(v, t)| v.len() == EMBEDDING_DIMENSIONS && dot(v, &fake_embedding(t, EMBEDDING_DIMENSIONS)) > 0.9999);
    let near = theirs && dot(&vectors[0], &vectors[1]) > dot(&vectors[0], &vectors[2]);
    let counted = estimated_tokens(&texts);
    let priced = charge(&tokens(MODEL_DEFAULT, counted, 0, 0));
    let settled = s.eventually(wait, || aig().len() == before + 1 && settled_at(priced));
    s.ok(
        "an agent's embeddings run on BGE-M3 unless the deployment names another, come back unit length in order, named by their space, and are charged on its owner's ledger at the tokens counted from what it sent",
        r.status == 200 && theirs && near && r.body["space"] == json!({ "model": MODEL_DEFAULT, "dimensions": 1024, "version": null }) && r.body["usage"]["prompt_tokens"] == counted
            && call.as_ref().is_some_and(|c| c.model == MODEL_DEFAULT && c.body == json!({ "text": texts }) && c.authorization.is_none()) && settled,
        json!({ "status": r.status, "space": r.body["space"], "usage": r.body["usage"], "entries": aig() }),
    );
    let r = api.signed(hand, "POST", EMBEDDINGS_ROUTE, Some(&json!({ "input": "the harbour lantern audit", "encoding_format": "base64" })))?;
    let bytes = r.body["data"][0]["embedding"].as_str().and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok()).unwrap_or_default();
    let decoded: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
    s.ok(
        "base64, as OpenAI's SDKs ask, is each vector's little-endian float32s",
        r.status == 200 && decoded.len() == EMBEDDING_DIMENSIONS && dot(&decoded, &fake_embedding(&texts[0], EMBEDDING_DIMENSIONS)) > 0.9999,
        json!({ "status": r.status, "bytes": bytes.len() }),
    );
    // its charge lands before the refusals are counted: a ledger's queue
    // may take longer than `quiet`'s second to deliver it (celld's does)
    s.eventually(wait, || aig().len() == before + 2);
    let (calls, before) = (s.ai.calls().len(), quiet(api, owner_id, "aig:"));
    let mut refused = Vec::new();
    for (body, why) in [
        (json!({ "input": vec!["x"; fragment_core::embed::INPUTS_MAX + 1] }), "1 to 100 inputs"),
        // 1,400 bytes of numbers: BGE-M3 reads 773 tokens, the bound 1,403
        (json!({ "input": ["ok", "1,2,3,4,5,6,7,8,9,0\n".repeat(70)] }), "input 1 may be 1403 tokens, past the embeddings slot's 512"),
        (json!({ "input": [" "] }), "has no embedding"),
        (json!({ "input": [1, 2] }), "token arrays are not taken"),
        (json!({ "input": "x", "dimensions": 256 }), "not cut to 256"),
        (json!({ "input": "x", "model": "cheap" }), "model is embeddings"),
    ] {
        let r = api.signed(hand, "POST", EMBEDDINGS_ROUTE, Some(&body))?;
        refused.push((r.status == 400 && r.message().contains(why), r.status, r.message().to_string()));
    }
    s.ok(
        "too many inputs, one past the slot's window (nothing is cut), an empty one, tokens for text, another length and a chat model are refused, 400, saying why, nothing sent or charged",
        refused.iter().all(|(ok, _, _)| *ok) && s.ai.calls().len() == calls && aig().len() == before,
        format!("{refused:?}"),
    );
    s.ai.fail_next(&[429]);
    let r = api.signed(hand, "POST", EMBEDDINGS_ROUTE, Some(&json!({ "input": "x" })))?;
    s.ok("the model's refusal is passed through, and nothing is charged", r.status == 429 && aig().len() == before, json!({ "status": r.status, "entries": aig() }));
    let r = api.signed(&owner, "POST", EMBEDDINGS_ROUTE, Some(&json!({ "input": "x" })))?;
    s.ok("a person does not call it (an agent does, for whom its owner pays)", r.status == 403, &r);
    Ok(())
}

/// The model route's transcriptions (decision 9: a voice memo is one the
/// agent transcribes itself): OpenAI's multipart shape, `model` `whisper`,
/// Workers AI's Whisper (the fake reads a memo's words from it), metered on
/// the agent's owner's ledger at Workers AI's 46.63 neurons a minute of
/// audio, charged after it at what it heard; refused past its 10 MiB,
/// nothing charged or sent, and for a person. Its payer is a person of its
/// own.
fn transcription(s: &mut Suite, api: &Api, wait: Duration) -> Result<()> {
    let owner = api.person()?;
    let owner_id = api.identity(&owner)?;
    let hand = &Keys::generate();
    let reg = "/api/identities";
    let r = api.signed(&owner, "POST", reg, Some(&json!({ "kind": "agent", "proof": api.proof(hand, "POST", reg, &owner) })))?;
    anyhow::ensure!(r.status == 200, "an agent of the owner's: {r}");
    let owner_id = owner_id.as_str();
    let aig = || entries(api, owner_id, "aig:");
    let memo = spoken_wav("hello from a voice memo", 3);
    let (calls, before) = (s.ai.calls().len(), quiet(api, owner_id, "aig:"));
    let r = transcription_call(api, hand, &[("model", "whisper"), ("response_format", "json")], &memo)?;
    let call = s.ai.calls().get(calls).cloned();
    use base64::Engine;
    let sent = call.as_ref().is_some_and(|c| {
        c.model == TRANSCRIBE_MODEL && c.body["audio"] == base64::engine::general_purpose::STANDARD.encode(&memo) && c.body["task"] == "transcribe" && c.body["vad_filter"] == true && c.body.get("language").is_none() && c.authorization.is_none()
    });
    let heard = charge(&Usage::Neurons { milli: 2_332 });
    let settled = s.eventually(wait, || aig().len() == before + 1 && aig().iter().any(|e| charged(e) == Some(heard)));
    s.ok(
        "a transcription is OpenAI's shape on Workers AI's Whisper (the audio as it came, its voice-activity filter on, no language: Whisper detects it), charged at the 3 s it heard",
        r.status == 200 && r.body == json!({ "text": "hello from a voice memo" }) && sent && settled,
        json!({ "status": r.status, "answer": r.text, "model": call.as_ref().map(|c| c.model.clone()), "entries": aig() }),
    );
    let r = transcription_call(api, hand, &[("model", "whisper"), ("response_format", "text"), ("language", "de")], &memo)?;
    let asked = s.ai.calls().last().map(|c| c.body["language"].clone());
    s.ok(
        "asked for text, it answers the text alone; a language it was told reaches Whisper",
        r.status == 200 && r.text == "hello from a voice memo" && asked == Some(json!("de")) && r.headers.get("content-type").is_some_and(|t| t.to_str().unwrap_or("").starts_with("text/plain")),
        json!({ "status": r.status, "answer": r.text, "language": asked }),
    );
    // its charge lands before the refusals are counted: a ledger's queue
    // may take longer than `quiet`'s second to deliver it (celld's does)
    s.eventually(wait, || aig().len() == before + 2);
    let (calls, before) = (s.ai.calls().len(), quiet(api, owner_id, "aig:"));
    let over = vec![0u8; fragment_core::transcribe::AUDIO_MAX_BYTES + 1];
    let sent = transcription_call(api, hand, &[("model", "whisper")], &over);
    let untouched = s.ai.calls().len() == calls && aig().len() == before;
    over_cap(s, "audio past 10 MiB is refused, 413, nothing charged or sent", sent, untouched)?;
    let r = transcription_call(api, hand, &[("model", "whisper-1")], &memo)?;
    let r2 = api.signed(hand, "POST", TRANSCRIBE_ROUTE, Some(&json!({ "model": "whisper" })))?;
    s.ok(
        "a model other than `whisper`, or a body that is no form, is refused, saying why, nothing charged",
        r.status == 400 && r.message().contains("whisper") && r2.status == 400 && r2.message().contains("multipart") && s.ai.calls().len() == calls && aig().len() == before,
        json!({ "model": r.message(), "json": r2.message() }),
    );
    s.ai.fail_next(&[400]);
    let r = transcription_call(api, hand, &[("model", "whisper")], &memo)?;
    s.ok(
        "Whisper's refusal is passed through, sent once, and nothing is charged",
        r.status == 400 && s.ai.calls().len() == calls + 1 && aig().len() == before,
        json!({ "status": r.status, "calls": s.ai.calls().len() - calls, "entries": aig() }),
    );
    // Workers AI short of capacity a moment: asked once more, the memo is heard, and charged once
    let heard_n = || aig().iter().filter(|e| charged(e) == Some(heard)).count();
    let (calls, before, was) = (s.ai.calls().len(), quiet(api, owner_id, "aig:"), heard_n());
    s.ai.fail_next(&[429]);
    let r = transcription_call(api, hand, &[("model", "whisper"), ("response_format", "json")], &memo)?;
    let settled = s.eventually(wait, || aig().len() == before + 1 && heard_n() == was + 1);
    s.ok(
        "a transcription Workers AI refuses for capacity (429) is asked once more, heard, and charged once",
        r.status == 200 && r.body == json!({ "text": "hello from a voice memo" }) && s.ai.calls().len() == calls + 2 && settled,
        json!({ "status": r.status, "answer": r.text, "calls": s.ai.calls().len() - calls, "entries": aig() }),
    );
    let (calls, before) = (s.ai.calls().len(), quiet(api, owner_id, "aig:"));
    s.ai.fail_next(&[503, 429]);
    let r = transcription_call(api, hand, &[("model", "whisper")], &memo)?;
    let after = r.headers.get("retry-after").and_then(|v| v.to_str().ok()).map(str::to_string);
    s.ok(
        "refused twice, the second refusal is passed on with a retry-after, and nothing is charged",
        r.status == 429 && after.as_deref() == Some("5") && s.ai.calls().len() == calls + 2 && aig().len() == before,
        json!({ "status": r.status, "retry_after": after, "calls": s.ai.calls().len() - calls, "entries": aig() }),
    );
    let r = transcription_call(api, &owner, &[("model", "whisper")], &memo)?;
    s.ok("a person does not call it (an agent does, for whom its owner pays)", r.status == 403, &r);
    Ok(())
}

/// A fragment's meters reach its owner's ledger through the queue, each
/// row once by its reference, a resent batch answered as before. Its owner
/// is a person of its own, so nothing else bills their ledger meanwhile.
fn meters(s: &mut Suite, api: &Api, wait: Duration) -> Result<()> {
    let owner = api.person()?;
    let owner_id = api.identity(&owner)?;
    let name = s.named(api, &owner, "ledger-meters")?;
    let c = s.create(api, &owner, &name)?;
    let live = ship(s, &c, LEDGER_APP, LEDGER_JSON);
    landed(s, api, &owner, &name, wait);
    // the deploy's preview card, whose browser time is metered too (none
    // on celld, which has no Browser Rendering)
    let card = match s.shoots_cards() {
        true => super::site::card_showing(s, api, &owner, &name, &live),
        false => None,
    };
    for _ in 0..5 {
        api.op(&owner, &name, "notes", "q", json!({}))?;
    }
    let sent = lever(api, &name, "meter-now", json!({}))?.body;
    let key = sent["key"].as_str().unwrap_or("").to_string();
    // every row the outbox held (one batch at a time: those after the first follow its acknowledgement)
    let carried: Vec<(String, Value)> = sent["rows"].as_array().into_iter().flatten().map(|r| (r["ref"].as_str().unwrap_or("").to_string(), r["usage"].clone())).collect();
    let acked = s.eventually(wait, || lever(api, &name, "meter", json!({})).is_ok_and(|r| r.body["batches"] == json!([]) && r.body["rows"] == json!([])));
    let rows = |prefix: &str| entries(api, &owner_id, &format!("{prefix}:{key}:"));
    let landed = |prefix: &str| -> bool {
        let ledger = rows(prefix);
        let sent: Vec<&(String, Value)> = carried.iter().filter(|(r, _)| r.starts_with(&format!("{prefix}:"))).collect();
        !sent.is_empty() && sent.iter().all(|(r, usage)| ledger.iter().filter(|e| e["ref"] == r.as_str()).map(|e| &e["entry"]["row"]["usage"]).collect::<Vec<_>>() == [usage])
    };
    let counted: i64 = carried.iter().filter(|(r, _)| r.starts_with("req:")).filter_map(|(_, u)| u["count"].as_i64()).sum();
    s.ok(
        "a fragment's requests reach its owner's ledger, counted per minute, each row once as it was sent",
        acked && counted >= 6 && landed("req") && rows("req").iter().all(|e| e["entry"]["row"]["fragment"] == name.as_str()),
        json!({ "sent": sent, "ledger": rows("req") }),
    );
    s.ok("its code version is one dynamic worker today, once however often it ran", rows("dw").len() == 1 && rows("dw")[0]["entry"]["charge"] == 3_000, json!(rows("dw")));
    // its card's shot: the browser time it took, at the book's browser-hour price
    let shot = |e: &Value| -> bool {
        let usage: Option<Usage> = serde_json::from_value(e["entry"]["row"]["usage"].clone()).ok();
        matches!(usage, Some(Usage::Browser { ms }) if ms > 0) && usage.as_ref().is_some_and(|u| e["entry"]["charge"] == charge(u)) && e["entry"]["row"]["fragment"] == name.as_str()
    };
    let shots = || rows("card");
    if s.shoots_cards() {
        let metered = s.eventually(wait, || {
            let _ = lever(api, &name, "meter-now", json!({ "sample": false }));
            shots().iter().any(shot)
        });
        s.ok(
            "its preview card's shot reaches the owner's ledger: its browser time, priced at Browser Rendering's hour",
            card.is_some() && metered && shots().iter().all(shot),
            json!({ "card": super::site::card_detail(&card), "ledger": shots() }),
        );
    } else {
        s.skip_card("its preview card's shot reaches the owner's ledger");
    }
    s.ok(
        "a storage sample bills its SQLite as byte-hours",
        rows("store").iter().any(|e| e["entry"]["row"]["usage"]["class"] == "sqlite" && e["entry"]["row"]["usage"]["byte_hours"].as_u64().is_some_and(|b| b > 0)),
        json!(rows("store")),
    );
    // a batch applied whose acknowledgement is lost is sent again, and answered as before
    let before = totals(api, &owner_id);
    let had: Vec<Value> = rows("req");
    lever(api, &name, "fail-meter-acks", json!({ "times": 2 }))?;
    for _ in 0..3 {
        api.op(&owner, &name, "notes", "q", json!({}))?;
    }
    lever(api, &name, "meter-now", json!({ "sample": false }))?;
    lever(api, &name, "meter-now", json!({ "sample": false, "resend": true }))?;
    let acked = s.eventually(Duration::from_secs(60), || lever(api, &name, "meter", json!({})).is_ok_and(|r| r.body["batches"] == json!([]) && r.body["rows"] == json!([])));
    let after = totals(api, &owner_id);

    let new: Vec<Value> = rows("req").into_iter().filter(|e| !had.contains(e)).collect();
    let charged: i64 = new.iter().filter_map(|e| e["entry"]["charge"].as_i64()).sum();
    s.ok(
        "a batch sent again after its acknowledgement was lost charges its rows once",
        acked && new.len() == 1 && new[0]["entry"]["row"]["usage"]["count"].as_i64() >= Some(3) && m(&after, "charged") - m(&before, "charged") == charged,
        json!({ "before": before, "after": after, "new": new }),
    );
    // a life's end takes its open minute's count with it: the name made
    // again counts only its own requests, never the deleted life's
    let held = 10;
    for _ in 0..held {
        api.op(&owner, &name, "notes", "q", json!({}))?;
    }
    let open = lever(api, &name, "meter", json!({}))?.body;
    let deleted = api.signed(&owner, "DELETE", &format!("/api/f/{name}"), None)?;
    s.create(api, &owner, &name)?;
    let again = lever(api, &name, "meter", json!({}))?.body;
    let counted = |state: &Value| -> i64 {
        let open: i64 = state["counted"].as_array().into_iter().flatten().filter_map(|m| m["count"].as_i64()).sum();
        let closed: i64 = state["rows"].as_array().into_iter().flatten().filter(|r| r["ref"].as_str().is_some_and(|r| r.starts_with("req:"))).filter_map(|r| r["usage"]["count"].as_i64()).sum();
        open + closed
    };
    s.ok(
        "a fragment deleted with its minute's requests still counting: the name made again counts none of them",
        counted(&open) >= held && deleted.status == 200 && counted(&again) < held,
        json!({ "before the delete": open, "deleted": deleted.status, "made again": again }),
    );
    let _ = c;
    Ok(())
}

/// The model route's transcription on the deployment's own Whisper
/// (decision 9), a section of its own so it runs alone on a preview
/// (`--only transcribe`): an agent of a person's sends a two seconds' memo
/// (words, to the fake; silence, to Workers AI's Whisper), and is answered
/// in OpenAI's shape, settled at the length Whisper heard (46.63 neurons a
/// minute: about 1,555 thousandths for 2 s), never at its reservation.
/// Hosted, it is the proof that Workers AI's own answer reads as the route
/// reads it: it prints that answer's shape (the route's
/// `x-fragment-answer-shape`: its keys, and its `usage`) and the settle,
/// pass or fail; and that Whisper reads each browser's own recording
/// (`BROWSER_MEMOS`: WebM/Opus, MP4/AAC fragmented and plain, Ogg/Opus),
/// which the route sends on as it came, printing what it heard, each
/// charged at its length (`MEMO_SECONDS`; on the fakes, which decode no
/// audio, its bytes at 16 kbps). Five paid calls. A deployment whose slot
/// is an OpenAI-compatible API's (preview's, Tinfoil's Whisper) is charged
/// at that slot's own price (`transcribe::COST`), which the lane does not
/// know: it checks the charge was made, and prints it.
pub fn transcribe_lane(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("transcribe", &[crate::Need::Models, crate::Need::Levers]) {
        return Ok(());
    }
    // its memo, then each browser's
    let owner = api.person_paying(1 + BROWSER_MEMOS.len() as u64)?;
    let owner_id = api.identity(&owner)?;
    let hand = &Keys::generate();
    let reg = "/api/identities";
    let r = api.signed(&owner, "POST", reg, Some(&json!({ "kind": "agent", "proof": api.proof(hand, "POST", reg, &owner) })))?;
    anyhow::ensure!(r.status == 200, "an agent of the owner's: {r}");
    let memo = spoken_wav("a memo for the record", 2);
    let r = transcription_call(api, hand, &[("model", "whisper"), ("response_format", "json")], &memo)?;
    let shape = r.headers.get("x-fragment-answer-shape").and_then(|v| v.to_str().ok()).unwrap_or("(none)").to_string();
    println!("      (transcribed: {} {}; Whisper's answer: {shape})", r.status, r.text.chars().take(200).collect::<String>());
    // Workers AI's Whisper at its neurons a minute, or an
    // OpenAI-compatible slot at its own price
    let own_price = |e: &Value| charged(e).is_some_and(|c| c > 0) && usage(e)["kind"] == "key" && usage(e)["key"] == fragment_core::transcribe::COST;
    let heard = |e: &Value| own_price(e) || (charged(e).is_some() && usage(e)["kind"] == "neurons" && usage(e)["milli"].as_u64().is_some_and(|m| (1_400..=1_700).contains(&m)));
    s.eventually(Duration::from_secs(60), || !entries(api, &owner_id, "aig:").is_empty());
    let aig = entries(api, &owner_id, "aig:");
    for e in &aig {
        println!("      (its charge: usage {} charge {:?})", usage(e), charged(e));
    }
    s.ok(
        "the model route transcribes a memo on the deployment's Whisper, answered in OpenAI's shape and charged at the 2 s it heard in neurons, or at its slot's own price",
        r.status == 200 && r.body["text"].is_string() && aig.len() == 1 && aig.iter().all(heard),
        json!({ "status": r.status, "answer": r.text.chars().take(300).collect::<String>(), "shape": shape, "entries": aig }),
    );
    // the containers a person's browser records in, sent on as they came:
    // Whisper must read each itself
    for (browser, memo) in BROWSER_MEMOS {
        let earlier = entries(api, &owner_id, "aig:");
        let before = earlier.len();
        let r = transcription_call(api, hand, &[("model", "whisper"), ("response_format", "json")], memo)?;
        println!("      ({browser}: {} {})", r.status, r.text.chars().take(200).collect::<String>());
        if r.status == 200 {
            s.eventually(Duration::from_secs(60), || entries(api, &owner_id, "aig:").len() > before);
        }
        let aig = entries(api, &owner_id, "aig:");
        // its length as Whisper hears it; the fake decodes no audio, and
        // hears its bytes at 16 kbps
        let seconds = match s.on_fakes() {
            true => (fake_heard(memo).1, fake_heard(memo).1),
            false => MEMO_SECONDS,
        };
        let newest = aig.iter().find(|e| !earlier.contains(e));
        let charged_its_length = newest.is_some_and(|e| own_price(e) || (charged(e).is_some() && usage(e)["kind"] == "neurons" && usage(e)["milli"].as_u64().is_some_and(|m| charged_for(m, seconds))));
        s.ok(
            &format!("a memo in {browser} is heard on the deployment's Whisper, and charged at its length ({:.2} to {:.2} s)", seconds.0, seconds.1),
            r.status == 200 && r.body["text"].is_string() && aig.len() == before + 1 && charged_its_length,
            json!({ "status": r.status, "answer": r.text.chars().take(300).collect::<String>(), "entries": aig }),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: a browser's memo is charged at its length, not at any length.
    /// Valid: 2 s and its codec's padding on Whisper; on the fakes, the
    /// length the fake hears. Invalid: a minute, half its length, none, and
    /// on the fakes, Whisper's 2 s.
    #[test]
    fn a_memo_is_charged_at_its_length() {
        let milli = |seconds: f64| match fragment_core::transcribe::usage_of(&whisper(), &json!({ "text": "", "transcription_info": { "duration": seconds } })) {
            Some(Usage::Neurons { milli }) => milli,
            other => panic!("{seconds} s is {other:?}"),
        };
        for seconds in [2.0, 2.027, 2.048] {
            assert!(charged_for(milli(seconds), MEMO_SECONDS), "{seconds} s");
        }
        for seconds in [60.0, 1.0, 0.0, 3.0] {
            assert!(!charged_for(milli(seconds), MEMO_SECONDS), "{seconds} s is not a 2 s memo's charge");
        }
        for (browser, memo) in BROWSER_MEMOS {
            let heard = fake_heard(memo).1;
            assert!(charged_for(milli(heard), (heard, heard)), "{browser} on the fake");
            assert!(!charged_for(milli(2.0), (heard, heard)), "{browser} on the fake is not Whisper's 2 s");
        }
    }
}
