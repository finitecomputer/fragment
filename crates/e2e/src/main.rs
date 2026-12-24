//! The fragment end-to-end suite: the real cell under `wrangler dev`
//! (workerd, from a staged copy under `target/e2e/<run>`, so a running
//! `xtask dev` is never touched), the code.storage fake from
//! `crates/fakes`, the real CLI, and signed HTTP the
//! way the CLI and a browser send it. The fakes stand only at vendor
//! boundaries (code.storage, WorkOS, the model, a push service): this is
//! the lower rung under the hosted lane.
//!
//! `cargo xtask e2e [--only <section>[,<section>...] | --except <section>[,...]]`.
//! Each section makes its own fragments, so any set can run alone. Every check prints `ok` or
//! `FAIL`, and a section that stops early is one FAIL, with the sections
//! after it still run; the process exits non-zero when any check fails.
//! A run's scratch (`target/e2e/<run>`: the staged cell, each node boot's
//! log, the lanes' directories and screenshots) is
//! removed when every check passes, and kept when one fails (or when
//! `FRAGMENT_E2E_KEEP` is set).
//!
//! The hosted lane (`--hosted`, hosted.rs) runs the same sections against
//! a branch deployment on real vendors: each section says what it needs
//! (needs.rs), and one that needs what a preview lacks (a fake, the node,
//! the whole deployment, local Docker) is a skip that says why.
//!
//! `FRAGMENT_E2E_RUNTIME=celld` runs the local node on `celld dev` instead
//! (`CELLD_BIN`; docs/self-host.md, seam 1), on the same fakes: a section
//! that needs the runtime's own containers is a skip (needs.rs), and so is
//! a check of what celld has no part in (a card's shot: no Browser
//! Rendering), each saying why. Its secrets are read by celld from OpenBao,
//! its node's secrets backend (docs/self-host.md, seam 12), unless
//! `FRAGMENT_E2E_SECRETS=vars` puts them in its node's secrets file.
//!
//! `FRAGMENT_E2E_CODESTORE=macrofiche` keeps the node's git in macrofiche
//! (`MACROFICHE_BIN`; docs/self-host.md, seam 5), started for the run
//! (store.rs): the lanes read it through its REST API, and a check that
//! pulls one of the code.storage fake's levers is a skip that says which.

mod api;
mod browser;
mod hosted;
mod lanes;
mod needs;
mod store;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine;
use fragment_devstack as devstack;
use fragment_fakes::codestorage::{self as fake, CodeStorage};
use fragment_nip98::Keys;
use serde_json::{json, Value};

use api::Api;
pub use needs::Need;

pub const SUFFIX: &str = "fragment.localhost";
/// The fragments' suffix on a node shaped as fragment.club is since the
/// move to fragment.boats (`Shape::TwoSites`).
pub const BOATS: &str = "boats.localhost";
/// The fragments' suffix on a person's private home started beside the
/// node (`Suite::start_home`), its own page at `localhost`.
pub const HOME_SUFFIX: &str = "home.localhost";
/// Where the next node puts the platform and the fragments, as a browser
/// tells sites apart: Chrome takes an unknown top-level domain's last label
/// as its suffix, so every `*.fragment.localhost` is one site.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// The platform on 127.0.0.1, the fragments under `fragment.localhost`.
    Plain,
    /// As fragment.club is (docs/api.md, Hosts): the
    /// platform at `fragment.localhost`, cross-site from the fragments
    /// (`<flat>.boats.localhost`, one site with each other).
    TwoSites,
    /// As `Plain`, its model route shaped as the private tier
    /// (`private_tier_models`): its tiers and vision on Finite Private, its
    /// fallback Tinfoil's DeepSeek V4.1 Flash on a key of its own, priced by
    /// its slot, reading images (each the model fake's OpenAI-compatible face).
    PrivateTier,
    /// As `PrivateTier`, its transcriptions on Workers AI's Whisper, which
    /// is not private (`private_tier_open_ears_models`): a deployment whose
    /// config names no private transcription slot, whose memos are refused.
    PrivateTierOpenEars,
    /// As `Plain`, with no Stripe (no `stripe` in its config): billing
    /// off, as finite.chat launched, every seat an operator's comp.
    SellsNothing,
    /// As `Plain`, its catalog one operator key longer (`ADDED_KEY`, at a
    /// price of its own) and nothing else changed: a row an operator adds,
    /// with no version to raise (#451).
    OneKeyMore,
    /// As `Plain`, its embeddings slot pinned at another version
    /// (`repinned_models`): another space, as a deployment that moved its
    /// embeddings model is.
    EmbeddingsRepinned,
    /// As `Plain`, people signing in through the identity door
    /// (crates/identity-door; docs/self-host.md, seam 4) at `Suite::door_url`
    /// instead of the WorkOS fake, as a self-hosted box does: the door's
    /// client and key bound as `WORKOS_CLIENT` and `WORKOS_KEY`, and its
    /// people's connections kept in their Vaults (`FRAGMENT_CONNECTION_TOKENS
    /// =vault`, FIN-883): the door has no Pipes.
    Door,
    /// As `Plain`, each new computer of its stub on a disk
    /// (`FRAGMENT_COMPUTER_DISKS`; docs/computers.md, "A disk"): the disk
    /// lane's, on a runtime that gives a container FUSE (krun's).
    Disks,
    /// As `Plain`, with a self-hosted box's public inbox
    /// (`PUBLIC_INBOX_ORIGIN`: `FRAGMENT_INBOX_URL`), so on celld its
    /// connectors keep Slack (`devstack::celld::messengers`).
    PublicInbox,
    /// As `Plain`, priced as a self-hosted box (`FRAGMENT_PRICES=list`,
    /// FIN-1238): its book has no credits fee and no margin.
    AtList,
    /// As `Plain`, sharing nothing beyond its members, as a private home
    /// does (`FRAGMENT_SHARING=members`, FIN-1254 gap 6).
    MembersOnly,
    /// As `Plain`, restricting browser sign-in to a configured email allowlist
    /// (`FRAGMENT_ALLOWED_EMAILS=team@e2e.test`).
    Allowlist,
}

/// The public inbox's origin a node shaped `Shape::PublicInbox` names: the
/// one webhook senders reach a box's apps' inboxes at.
pub const PUBLIC_INBOX_ORIGIN: &str = "https://inbox.tailnet.e2e.test";

/// The CLI release a local node names (`FRAGMENT_CLI_VERSION`), as
/// production names its own: its `/cli/` install sends each machine there.
pub const CLI_VERSION: &str = "0.15.26";

/// The identity door's client, as a node shaped `Shape::Door` is bound to it.
pub const DOOR_CLIENT: &str = "client_fragment_e2e_door";
pub const DOOR_KEY: &str = "sk_door_e2e";

/// Finite Private's key on a node shaped as the private tier (`Shape::PrivateTier`):
/// a test value, in `fpk_live_`'s shape, which the model fake asks for.
pub const FINITE_PRIVATE_KEY: &str = "fpk_live_e2e0c0ffee";

/// The labels a plain node gives its routes (`plain_models`): the routes its
/// Settings offers.
pub const RECOMMENDED_LABEL: &str = "Recommended";
pub const STANDARD_LABEL: &str = "Standard";
pub const THIRD_LABEL: &str = "Inkling 2 Small";

/// The plain node's third route (`plain_models`), named by no code.
pub const THIRD_ROUTE: &str = "inkling";

/// `FRAGMENT_MODELS` on a plain node: every slot on Workers AI as unnamed
/// (`fragment_core::models::Models::defaults`), each route labelled, and its
/// transcriptions on Workers AI's Whisper (`whisper_slot`), as preview's
/// are. Named as configs named them before routes were a list, and read as
/// a deploy reads one (`fragment_core::models::legacy`), so the e2e runs
/// those configs; then a third route, on the fallback's slot, as a config
/// lists more than two (FIN-1185), so its Settings offers three.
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

/// A transcription slot on Workers AI's Whisper large v3 turbo at its 46.63
/// neurons a minute (its pricing page, read 2026-10-07), as preview's
/// config names it: the fake answers it as its catalog says.
pub fn whisper_slot() -> Value {
    json!({ "provider": "workers_ai", "model": fragment_fakes::workers_ai::TRANSCRIBE_MODEL, "price": { "neurons_a_minute": WHISPER_NEURONS_A_MINUTE } })
}

/// `whisper_slot`'s price, neurons a minute of audio.
pub const WHISPER_NEURONS_A_MINUTE: f64 = 46.63;

/// The transcription slot's key on a node shaped as the private tier
/// (`Shape::PrivateTier`): a test value, which the model fake asks for of
/// its transcription model alone.
pub const TRANSCRIPTION_KEY: &str = "tk_transcribe_e2e";

/// The price of the private tier's transcription slot, dollars a minute of
/// audio (OpenAI's whisper-1 list, 2026-11-24) and a request: test values,
/// each part of a slot's price.
pub const TRANSCRIPTION_AUDIO_MINUTE: f64 = 0.006;
pub const TRANSCRIPTION_REQUEST: f64 = 0.001;

/// A config's `models` of the shape before routes were a list, as the cell
/// reads it (xtask's deploy reads it so: `fragment_core::models::legacy`).
fn listed(old: Value) -> Value {
    fragment_core::models::legacy(&old).expect("the e2e's models are a deployment's")
}

/// `plain_models`, its embeddings slot the default model pinned at a
/// version, taking one input a call, with the task prefixes nomic-embed-text asks for
/// (`Shape::EmbeddingsRepinned`): the same vectors in name, another space,
/// which no index of the plain node's holds.
pub fn repinned_models() -> Value {
    let mut models = plain_models();
    models["embeddings"] = json!({
        "provider": "workers_ai",
        "model": fragment_core::embed::MODEL_DEFAULT,
        "dimensions": fragment_core::embed::DIMENSIONS_DEFAULT,
        "version": "e2e-2",
        "document_prefix": "search_document: ",
        "query_prefix": "search_query: ",
        // a model that takes one input a call (Tinfoil's takes 32)
        "inputs_max": 1,
    });
    models
}

/// Tinfoil's key on a node shaped as the private tier (`Shape::PrivateTier`):
/// a test value, which the model fake asks for of Tinfoil's model alone.
pub const TINFOIL_KEY: &str = "tk_e2e0c0ffee";

/// `FRAGMENT_MODELS` on a node shaped as Private and Standard per route
/// (deploy/example.jsonc's), less its keys, each API's base URL the model
/// fake's. Private, the cheap tier: Finite Private, the route's four's
/// fallback (Tinfoil's DeepSeek V4.1 Flash at the list price its slot
/// names, `tinfoil_price`, reading images) and vision (Finite Private),
/// each private. Standard, the medium tier: OpenRouter's GLM-5.3 Flash
/// with its routing, its route's fallback and vision a slot of its own,
/// `cloudflare` (Workers AI's DeepSeek V4.1 Flash, reading images). Each tier
/// its Fast at `high` and its Deep (Paul, 2026-10-27) at `max` and
/// `DEEP_MAX_TOKENS` a call: Private's Tinfoil's DeepSeek V4.1 Flash
/// (`private_deep`), falling back to Private's Fast; Standard's
/// OpenRouter's (`standard_deep`, at its own ceiling,
/// `openrouter_deep_routing`), falling back to Cloudflare. Its
/// transcriptions on an OpenAI-compatible API marked private, as Tinfoil's
/// Whisper is on preview (the fake's face), on a key of their own
/// (`TRANSCRIPTION_KEY`), at `TRANSCRIPTION_AUDIO_MINUTE` and
/// `TRANSCRIPTION_REQUEST`.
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

/// `private_tier_models`, its transcriptions on Workers AI's Whisper
/// (`whisper_slot`), which is not private (`Shape::PrivateTierOpenEars`).
pub fn private_tier_open_ears_models(fake: &str) -> Value {
    let mut models = private_tier_models(fake);
    models["transcription"] = whisper_slot();
    models
}

/// The most one call of a Deep slot writes on a node shaped as the private
/// tier (Paul, 2026-10-27).
pub const DEEP_MAX_TOKENS: u32 = 32_768;

/// The `price` of Tinfoil's slot on a node shaped as the private tier: its
/// list on 2026-10-22, dollars a million tokens.
pub fn tinfoil_price() -> Value {
    json!({ "input": 0.65, "cached_input": 0.13, "output": 1.45 })
}

/// The `body` of Standard's OpenRouter slot on a node shaped as the
/// private tier: deploy/example.jsonc's provider routing.
pub fn openrouter_routing() -> Value {
    json!({ "provider": { "zdr": true, "sort": "throughput", "require_parameters": true, "quantizations": ["fp8", "bf16"], "max_price": { "prompt": 0.15, "completion": 0.5 } } })
}

/// The `body` of Standard's Deep on a node shaped as the private tier:
/// OpenRouter's routing at a ceiling of its own (a test value).
pub fn openrouter_deep_routing() -> Value {
    json!({ "provider": { "zdr": true, "sort": "throughput", "require_parameters": true, "quantizations": ["fp8", "bf16"], "max_price": { "prompt": 0.3, "completion": 1.2 } } })
}
const ORG: &str = "fragment-e2e";
/// The poll backstop runs this often here (5 minutes in production).
pub const POLL_S: u32 = 2;
/// The fleet's bound on one file a person sends (`upload_max_bytes`):
/// below a zone's, so a test makes a file past it cheaply, and named, so
/// the routes and the clients' checks are seen to read the deployment's
/// (lanes/blobs.rs, shell.rs, chat.rs). Above every person's upload the
/// other lanes make (export's 12 MiB).
pub const UPLOAD_MAX_BYTES: u64 = 16_000_000;
/// How long a deleted fragment's cleanup may take (`Suite::ended_cleaned`):
/// at `MEMBERS_MAX` members, its alarm tells the lists a batch a pass (a
/// few seconds here; on a preview, each list a Principal made on the spot).
const ENDED_CLEANUP_IN: Duration = Duration::from_secs(120);
/// The pending sign-ins this fleet keeps: small, so the signin lane fills
/// the table and proves the oldest goes first in a few hundred requests.
pub const SIGNINS_PENDING_MAX: u64 = 200;
/// The local node's CLI codes an address may ask for a minute
/// (`FRAGMENT_CLI_BEGINS_PER_IP_MINUTE`): above what a section's people ask
/// for in a minute, from the run's one address, and small enough for the
/// signin section to pass it from another.
pub const CLI_BEGINS_PER_IP_MINUTE: u32 = 120;
/// A new person's plan here: a seat, so each starts the month with its
/// included credit (production's is `guest`).
pub const DEFAULT_PLAN: &str = "seat";
/// How long a computer whose sleep's save keeps failing stays awake here
/// (`computers.unsaved_max_ms`; thirty minutes in production): short, so
/// the computers lane sees the bound run out and its owner told of it.
pub const UNSAVED_MAX_MS: u64 = 45_000;
/// The disks lane's node's (`Shape::Disks`): long enough that a stop whose
/// final flush its storage holds up is kept past its exit wait, within the
/// bound (the lane's outage at a stop, FIN-783), as on a real deployment.
pub const DISKS_UNSAVED_MAX_MS: u64 = 600_000;
/// The WorkOS fake's environment.
const WORKOS_CLIENT: &str = "client_fragment_e2e";
const WORKOS_KEY: &str = "sk_test_fragment_e2e";
/// The Stripe fake's account key, the node's webhook endpoint's signing
/// secret, and its portal configuration (docs/billing.md).
pub const STRIPE_KEY: &str = "sk_test_fragment_e2e_stripe";
pub const STRIPE_WEBHOOK: &str = "whsec_fragment_e2e";
pub const STRIPE_PORTAL: &str = "bpc_fragment_e2e";
/// The Workers Observability fake's account and its read-only key, which
/// the operators' glance reads its logs with.
pub const OBSERVABILITY_ACCOUNT: &str = "e2e0000000000000000000000000beef";
pub const OBSERVABILITY_KEY: &str = "e2e-observability-read";
/// The node's Worker as its lines name it (`$workers.scriptName`); another
/// deployment's lines in the same account name another.
pub const OBSERVABILITY_SCRIPT: &str = "fragment-e2e";
/// Where the platform's mail says it comes from on the e2e's node.
pub const MAIL_FROM: &str = "fragment <mail@fragment.localhost>";
/// The branch a rehearsal of the hosted lane shapes the local node as.
pub const REHEARSAL_BRANCH: &str = "rh";
/// What the fleet's computers may swap in (docs/computers.md): the
/// platform's own catalog, as the hosted e2e deploys it
/// (`deploy/e2e.jsonc`: Google, and all eight operator keys, at their real
/// hosts, which the swap sends to
/// the upstream fake), each key a test value; and an own key's provider
/// behind basic auth, the e2e's alone.
pub const SWAP_CONNECTION: &str = "google";
pub const SWAP_CONNECTION_HOST: &str = "www.googleapis.com";
pub const SWAP_CONNECTION_ENV: &str = "GOOGLE_OAUTH_ACCESS_TOKEN";
/// The connection's note (its row's `note`, the only one in the e2e's
/// catalog), which settings shows under its name.
pub const SWAP_CONNECTION_NOTE: &str = "Google is still reviewing this app, so Google shows a warning that it isn't verified when you connect.";
/// The operator keys, each its test value and its environment variable.
pub const SWAP_KEYS: [(&str, &str, &str); 8] = [
    ("x", "x-bearer-e2e-51a3", "X_API_BEARER_TOKEN"),
    ("firecrawl", "fc-e2e-631b", "FIRECRAWL_API_KEY"),
    ("fal", "fal-e2e-920a", "FAL_KEY"),
    ("browser-use", "bu-e2e-a278", "BROWSER_USE_API_KEY"),
    ("perplexity", "pplx-e2e-7f3a9c", "PERPLEXITY_API_KEY"),
    ("google-places", "AIza-e2e-places-51b2", "GOOGLE_PLACES_API_KEY"),
    ("xai", "xai-e2e-0c4d22", "XAI_API_KEY"),
    ("elevenlabs", "sk_e2e_eleven_9e1f", "ELEVENLABS_API_KEY"),
];
/// The operator key a node shaped `Shape::OneKeyMore` adds (its name, its
/// test value, its environment variable), and its catalog row: $0.02 a
/// call at list.
pub const ADDED_KEY: (&str, &str, &str) = ("e2e-added", "e2e-added-key-3f9b", "E2E_ADDED_KEY");
pub fn added_key_row() -> Value {
    let (name, _, env) = ADDED_KEY;
    json!({ "name": name, "kind": "operator", "hosts": ["api.added.test"], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": [env], "price": { "micros": 20_000, "per": 1 } })
}
/// A connection a person connects several accounts at (its row's
/// `accounts_max`), through the WorkOS fake's stand-in provider as
/// `e2e-oauth` is, which stays one account a person: both paths run. It
/// offers read and write alone, as a provider with no read-only scope does
/// (`one_access_connection_oauth`), and `e2e-oauth` both accesses.
pub const SEVERAL: &str = "e2e-several";
pub const SEVERAL_MAX: u8 = 3;
pub const SEVERAL_HOST: &str = "several.test";
pub const SEVERAL_ENV: &str = "E2E_SEVERAL_TOKEN";
/// A connection whose accounts each live at a host of their own (its row's
/// `account_host`, as Salesforce's orgs do), through the WorkOS fake's
/// stand-in provider: its named host, and the stand-in's suffix
/// (`fragment_fakes::workos::ACCOUNT_HOSTS_UNDER`), each account's own host
/// the one its Pipes metadata names.
pub const ORG_CONNECTION: &str = "e2e-org";
/// A connection whose OAuth client authenticates with HTTP Basic (its
/// row's `client_auth`, as Zoom's, Airtable's, Xero's and Notion's token
/// endpoints ask), through the WorkOS fake's stand-in provider's client
/// that takes its header alone (`fragment_fakes::workos::BASIC_CLIENT`);
/// `e2e-oauth`'s authenticates in the body, so both run.
pub const BASIC_CONNECTION: &str = "e2e-basic";
pub const BASIC_CONNECTION_HOST: &str = "basic.test";
pub const BASIC_CONNECTION_ENV: &str = "E2E_BASIC_TOKEN";
/// A connection whose provider asks for its person's scopes and answers
/// their grant as Slack does for a user token (its row's `format`, as
/// deploy/providers/slack-user.jsonc names it),
/// through the WorkOS fake's Slack-shaped client
/// (`fragment_fakes::workos::SLACK_CLIENT`).
pub const SLACK_SHAPED: &str = "e2e-slack";
pub const SLACK_SHAPED_HOST: &str = "slack.test";
pub const SLACK_SHAPED_ENV: &str = "E2E_SLACK_TOKEN";
pub const ORG_CONNECTION_HOST: &str = "login.org.test";
pub const ORG_CONNECTION_ENV: &str = "E2E_ORG_TOKEN";
pub const SWAP_OWN: &str = "e2e-mail";
pub const SWAP_OWN_HOST: &str = "api.mail.test";
pub const SWAP_OWN_ENV: &str = "E2E_MAIL_KEY";
/// The person's own OpenRouter (deploy/e2e.jsonc's row): connected through
/// its sign-in, which a local run makes at the OpenRouter fake; its models'
/// calls go to the fake through the swap's upstream.
pub const SWAP_ROUTER: &str = "openrouter";
pub const SWAP_ROUTER_HOST: &str = "openrouter.ai";
pub const SWAP_ROUTER_ENV: &str = "OPENROUTER_API_KEY";

/// The fleet's provider catalog: `deploy/e2e.jsonc`'s, its keys' store
/// names dropped (the deploy's), Google with its note, and the own key's
/// provider; OpenRouter's sign-in at `router_oauth` (the fake's) when one
/// is named.
pub fn swap_providers(router_oauth: Option<Value>) -> Result<Value> {
    let text = std::fs::read_to_string(devstack::repo_root().join("deploy/e2e.jsonc"))?;
    let config: Value = serde_json::from_str(&devstack::strip_comments(&text))?;
    let named = config["providers"].as_array().context("deploy/e2e.jsonc names its providers")?;
    // a connection named by its row is that row (devstack::rows), as a deploy reads it
    let mut rows = devstack::rows::resolved(named, &devstack::repo_root())?;
    for r in &mut rows {
        r.as_object_mut().context("a provider is an object")?.remove("key");
        if let (Some(o), true) = (&router_oauth, r["name"] == SWAP_ROUTER) {
            r["oauth"] = o.clone();
        }
        if r["name"] == SWAP_CONNECTION {
            r["note"] = json!(SWAP_CONNECTION_NOTE);
        }
    }
    rows.push(json!({ "name": SWAP_OWN, "kind": "own", "hosts": [SWAP_OWN_HOST], "placements": [{ "basic": "password" }], "env": [SWAP_OWN_ENV] }));
    fragment_core::catalog::Catalog::parse(&Value::Array(rows.clone()).to_string()).map_err(|e| anyhow!("the e2e's catalog: {e}"))?;
    Ok(Value::Array(rows))
}

/// A vendor fake, the lanes' on a local run only: a section that touches
/// one declares `Need::Fakes`, and the hosted lane skips it before it
/// could. A rehearsal's node still runs on the fakes (`node`), hidden from
/// the lanes as a preview's vendors are.
pub struct Fake<T> {
    what: &'static str,
    fake: Option<T>,
    /// The lanes may use it (a local run's).
    lanes: bool,
}

impl<T> Fake<T> {
    /// A local run's fake, or (`hidden`) a rehearsal's: the node's vendor,
    /// which no lane reaches.
    fn of(hidden: bool, what: &'static str, fake: T) -> Fake<T> {
        Fake { what, fake: Some(fake), lanes: !hidden }
    }

    fn absent(what: &'static str) -> Fake<T> {
        Fake { what, fake: None, lanes: false }
    }

    /// The fake, where the lanes may use it (a local run's).
    fn lanes(&self) -> Option<&T> {
        self.fake.as_ref().filter(|_| self.lanes)
    }

    /// The fake as the node is configured with it.
    fn node(&self) -> &T {
        self.fake.as_ref().unwrap_or_else(|| panic!("a hosted run starts no node on the {} fake", self.what))
    }
}

impl<T> Deref for Fake<T> {
    type Target = T;

    fn deref(&self) -> &T {
        match (&self.fake, self.lanes) {
            (Some(fake), true) => fake,
            (None, false) if self.what == "code.storage" => {
                panic!("the code.storage fake is not this run's (a hosted run, or git in macrofiche): a section that uses it declares Need::Fakes, a check that pulls one of its levers asks Suite::store_levers first, and reads go through Suite::file_at, head and repo_url")
            }
            _ => panic!("the {} fake on the hosted lane: a section that uses it declares Need::Fakes", self.what),
        }
    }
}

/// Where a repo's main stood, to count the commits it took after
/// (`Suite::commits_since`).
pub enum Mark {
    /// The commit packs the fake was sent for the repo, answered or not
    /// (`CodeStorage::requests`).
    Packs(u32),
    /// The commit packs the fake was sent for any repo, answered or not
    /// (`CodeStorage::commit_pack_count`): a check that a write lands in
    /// no repo at all.
    Global(u32),
    /// main's head on macrofiche (`None`: no main yet).
    Head(Option<String>),
}

/// One section as a dry run plans it: what it needs, what it uses where
/// the run has it (`Suite::section_using`), and why it would be skipped
/// (`None`: it would run).
pub struct Planned {
    pub section: String,
    pub needs: Vec<Need>,
    pub uses: Vec<Need>,
    pub skip: Option<String>,
}

/// Phase 2's cutoff on the local node (2100-01-01): the move lane moves its
/// object's clock past it.
pub const MIGRATIONS_CUTOFF_MS: i64 = 4_102_444_800_000;

pub struct Suite {
    /// The sections to run (`None`: all of them), and those not to.
    only: Option<Vec<String>>,
    except: Vec<String>,
    /// The table's shard to run, `k` of `--shard k/n` (from 1; `None`: no split).
    shard: Option<u32>,
    /// Where the run is: under `wrangler dev` with the fakes, or a preview.
    rung: needs::Rung,
    /// The hosted lane's rules: on a preview, or its rehearsal on the local
    /// node (shaped as a branch deployment, its fakes hidden from the lanes).
    hosted_rules: bool,
    /// The preview a hosted run targets (`None`: the local node).
    preview: Option<api::Preview>,
    /// A hosted run's upgrade (`--upgrade-from`: docs/computers.md,
    /// "Preview and production"): agent-restart's computer starts on this
    /// image, then upgrades into the deployment's default and back. `None`:
    /// its restart restarts it on the default.
    pub upgrade_from: Option<String>,
    /// A dry run's plan (`Some`: nothing runs, each section is planned).
    plan: Option<Vec<Planned>>,
    /// What the run's APIs share: the levers' secret, and (hosted) its
    /// people and the paid calls it may lend.
    shared: Arc<api::Run>,
    /// Who made each fragment `create` made (hosted: commits and deploys
    /// go through the API as its owner, where locally a writer pushes to
    /// the code.storage fake).
    owners: RefCell<BTreeMap<String, Keys>>,
    /// Every section a lane asked for, run or not: a name given to
    /// `--only` or `--except` that is none of them fails the run.
    asked: Vec<String>,
    passed: usize,
    failed: Vec<String>,
    /// Checks this rung cannot make, each with why and where it is made.
    skipped: Vec<String>,
    /// The sections that ran, in order: the last is the one running.
    ran: Vec<String>,
    /// What the section running said it needs and uses (`section_using`).
    declared: Vec<Need>,
    /// A lane stopped early: the next section to run gets the node back as
    /// the lanes expect it first.
    recovery_due: bool,
    /// Why the node could not be brought back: every later section is a FAIL.
    lost: Option<String>,
    /// The cron fragment, deployed sections before `triggers` checks its
    /// tick (lanes/mod.rs), or why it was not.
    cron: Option<Result<Option<lanes::jobs::Cron>, String>>,
    /// Chrome, started when a lane first asks for it and shared after.
    chrome: browser::Shared,
    /// The local node's tools (`None`: a hosted run, which starts no node).
    tools: Option<devstack::Tools>,
    /// celld's, when the local node runs on it (`FRAGMENT_E2E_RUNTIME=celld`).
    celld: Option<devstack::celld::CelldTools>,
    /// OpenBao, where celld reads the cell's secrets from (celld's default,
    /// or `FRAGMENT_E2E_SECRETS=openbao`; `vars` for a file of their values:
    /// docs/self-host.md, seam 12), its state and audit log in the run's
    /// scratch.
    openbao: Option<devstack::openbao::OpenBao>,
    node: Option<devstack::Node>,
    /// The node's port, held for the whole run: each of the node's lives
    /// listens on it (`devstack::NodeOptions::listener`), so no other socket
    /// takes it first or while the node is down. `None`: a hosted run.
    listener: Option<Arc<std::net::TcpListener>>,
    port: u16,
    /// Distinguishes this run's fragment names from any earlier state.
    run: String,
    pub fake: Fake<CodeStorage>,
    /// macrofiche, when the node's git lives there (`FRAGMENT_E2E_CODESTORE`,
    /// store.rs): its REST API, and the process, stopped at the run's end.
    store: Option<store::External>,
    macrofiche: Option<devstack::codestore::Macrofiche>,
    /// The model route's vendor boundary, text and images: Workers AI, scripted.
    pub ai: Fake<fragment_fakes::workers_ai::WorkersAi>,
    pub push: Fake<fragment_fakes::push::PushService>,
    /// The platform's mail: Email Sending, faked; what was sent is read here.
    pub mail: Fake<fragment_fakes::mail::Mailer>,
    /// Stripe: seats sold, faked; its events go to the node's webhook.
    pub stripe: Fake<fragment_fakes::stripe::Stripe>,
    /// Workers Observability, faked: the operators' glance reads the log
    /// lines a lane plants in it.
    pub observability: Fake<fragment_fakes::observability::Observability>,
    /// The operator's private home, its door the real one (lanes/
    /// private_agent.rs): the node lists it. Local alone.
    pub private_home: Option<lanes::PrivateHome>,
    org_key: String,
    host_secret: String,
    /// The node's test levers' secret (`FRAGMENT_TEST_SECRET`), made per run.
    test_secret: String,
    /// Sign-in's stand-in: people sign in through it (`Api::person`), and
    /// Pipes', which hands out connections' tokens.
    pub workos: Fake<fragment_fakes::workos::WorkOs>,
    /// The provider APIs a computer's swap sends to.
    pub upstream: Fake<fragment_fakes::upstream::Upstream>,
    /// OpenRouter: an own key's sign-in (the browser's and the cell's
    /// own calls), and its models (a guest's, through `upstream`).
    pub openrouter: Fake<fragment_fakes::openrouter::OpenRouter>,
    /// The fleet's operator (`FRAGMENT_OPERATORS`): a key a person approves
    /// when a lane needs it.
    pub operator: Keys,
    /// The finite.computer mover's key (`FRAGMENT_MIGRATIONS_MOVER`):
    /// the fake mover signs with it (lanes/moves.rs).
    pub mover: Keys,
    /// An operator key no person holds (`FRAGMENT_OPERATORS` lists it, and
    /// nothing ever approves it): a wipe's (`Need::Operator`). Local: made
    /// per run; hosted: `--operator-key-file`'s, or none.
    pub wiper: Option<Keys>,
    pub cli: PathBuf,
    pub scratch: PathBuf,
    /// The node's own copy of the cell project (never `cell/`, where `xtask dev` runs).
    project: PathBuf,
    /// On celld, the run's directory in RAM (devstack::shm), where `project`
    /// is staged, so where `celld dev` keeps its state, and where OpenBao
    /// keeps its: removed as the run ends, however it ends.
    ram: Option<devstack::shm::RunDir>,
    /// The identity door a node shaped `Shape::Door` signs people in
    /// through (`start_through_door`).
    door_url: Option<String>,
    /// The one other site's page that may frame the next node's platform
    /// (`FRAGMENT_EMBEDDED_BY`: `start_embedded`), as a private home's is
    /// framed by finite.chat.
    embedder: Option<String>,
    /// The next node's shape (`start_as_browsers_see_it`).
    shape: Shape,
    /// Where the node's secrets are (`FRAGMENT_E2E_SECRETS`, `secrets_of`):
    /// wrangler's local store, or celld's secrets backend.
    secrets: devstack::Secrets,
    /// Whether the containers the run's nodes left are removed
    /// (`remove_containers`): at its end, or as it drops.
    containers_removed: bool,
    /// Whether the run's local node runs computers and SimpleX doors (their
    /// container classes, and their images built as it boots): when a
    /// section it runs uses them (`node_classes`).
    node_computers: bool,
    node_doors: bool,
}

impl Drop for Suite {
    /// A run that ends early (an error out of `local`, a panic) leaves
    /// none of its containers either: its node is killed first (its own
    /// drop), so it makes none after they are removed.
    fn drop(&mut self) {
        drop(self.node.take());
        if let Err(e) = self.remove_containers() {
            println!("      could not remove this run's containers or images: {e:#}");
        }
        // its state in RAM goes with it (the field's drop), OpenBao's logs
        // kept in the scratch first, once OpenBao is stopped
        if let Some(ram) = &self.ram {
            drop(self.openbao.take());
            keep_openbao_logs(ram.path(), &self.scratch);
        }
    }
}

impl Suite {
    /// The deployment's secrets (label, value): the platform Worker holds
    /// them, never an app. A local run's alone: a section that reads them
    /// declares `Need::Deployment`.
    pub fn deployment_secrets(&self) -> Vec<(&'static str, String)> {
        assert!(!self.hosted_rules, "the hosted lane holds none of the deployment's secrets: a section that reads them declares Need::Deployment");
        vec![
            ("host secret", self.host_secret.clone()),
            // a line of the PEM's body: found however the PEM was escaped
            ("code.storage key", self.org_key.lines().find(|l| !l.starts_with("-----") && !l.trim().is_empty()).unwrap_or_default().trim().to_string()),
            ("WorkOS API key", WORKOS_KEY.into()),
            ("test secret", self.test_secret.clone()),
        ]
        .into_iter()
        // the cell's OpenBao token: secret zero, the one given outside it
        .chain(self.openbao.as_ref().and_then(|b| std::fs::read_to_string(b.layout().cell_token()).ok()).map(|t| ("OpenBao token", t.trim().to_string())))
        .collect()
    }

    /// Whether the cell's secrets are OpenBao's: celld's node reads them there.
    /// Whether this run's rung offers `need` (`needs::unmet`), for a
    /// section that runs a part of itself only where it is offered.
    pub fn meets(&self, need: Need) -> bool {
        needs::unmet(&[need], self.rung).is_none()
    }

    pub fn has_openbao(&self) -> bool {
        self.openbao.is_some()
    }

    /// OpenBao stops: to the cell, its secrets' service is down.
    pub fn openbao_down(&mut self) -> Result<()> {
        Ok(self.openbao.as_mut().context("the run's secrets are OpenBao's")?.down()?)
    }

    /// OpenBao starts again on its state: unsealed by its static seal.
    pub fn openbao_up(&mut self) -> Result<Duration> {
        Ok(self.openbao.as_mut().context("the run's secrets are OpenBao's")?.up()?)
    }

    /// How many times the run's OpenBao initialised its state.
    pub fn openbao_initialisations(&self) -> Result<usize> {
        Ok(devstack::openbao::initialisations(self.openbao.as_ref().context("the run's secrets are OpenBao's")?.layout())?)
    }

    /// Whether the run keeps the hosted lane's rules (on a preview, or its
    /// rehearsal): a section adapts a check, or skips it, where a real
    /// vendor or the deployment's own image answers.
    pub fn hosted(&self) -> bool {
        self.hosted_rules
    }

    /// Whether the local node runs on celld (`FRAGMENT_E2E_RUNTIME=celld`).
    pub fn on_celld(&self) -> bool {
        self.celld.is_some()
    }

    /// Whether the run names the computer-dns section: its computers then
    /// reach the internet (`Fleet::computer_internet`), as a deployment's
    /// do, so their sidecar asks public DNS first, which the section drops.
    fn reaches_internet(&self) -> bool {
        self.only.as_ref().is_some_and(|only| only.iter().any(|o| o == lanes::dns::SECTION))
    }

    /// Whether the run names a real SimpleX link (`simplex-link`): its
    /// doors then reach the internet (`Fleet::door_internet`).
    fn links_simplex(&self) -> bool {
        self.only.as_ref().is_some_and(|only| only.iter().any(|o| o == lanes::simplex_setup::LINK))
    }

    /// Whether the stack runs SimpleX doors: a deployment whose config names
    /// them; a local one whose node runs them (`node_doors`: a run of the
    /// door's lane, which runs by name alone).
    pub fn runs_doors(&self) -> bool {
        needs::missing(Need::Doors, self.rung).is_none() && (self.preview.is_some() || self.node_doors)
    }

    /// Whether the local node runs computers: wrangler's always, celld's on
    /// the krun engine alone (docs/self-host.md, seam 2).
    /// The section asking has said it uses them, or its lone run's node
    /// would have none (`node_classes`).
    pub fn runs_computers(&self) -> bool {
        self.declares_computers("runs_computers");
        self.runtime_runs_computers()
    }

    /// `runs_computers`, for the node's own boot, which is no section's.
    fn runtime_runs_computers(&self) -> bool {
        self.celld.as_ref().is_none_or(|c| c.engine.computers())
    }

    /// The section running said it uses computers (in what it needs, or in
    /// what it uses where the run has them): `asked` is how it asks for
    /// one now. One that had not is planned as using none, so run alone
    /// its node has none, while a whole run's node would let it pass.
    fn declares_computers(&self, asked: &str) {
        let section = self.ran.last().map(String::as_str).unwrap_or_default();
        assert!(
            uses_computers(&self.declared),
            "{section} asks for a computer ({asked}) and never said it uses one: name Need::Computers in what it needs, or in what it uses (Suite::section_using)"
        );
    }

    /// Whether the node runs its Worker and every object in one isolate
    /// (local workerd), so a lever that reads or clears one isolate's
    /// memory (the ledger gate's) reaches the caller's. celld runs each
    /// object in an isolate of its own, as Cloudflare may: there a check
    /// keeps what callers see, not what a lever reads of the gate.
    pub fn one_isolate(&self) -> bool {
        !self.on_celld()
    }

    /// Whether a job's sleep outlives a crash of the node: celld's
    /// Workflows keep it (each instance a cell, its sleep an alarm); local
    /// workerd's hold it as a timer in the process.
    pub fn durable_workflows(&self) -> bool {
        self.on_celld()
    }

    /// Whether the node shoots preview cards: celld has no Browser
    /// Rendering (its `BROWSER` binding rejects every fetch, so every shot
    /// fails there).
    pub fn shoots_cards(&self) -> bool {
        !self.on_celld()
    }

    /// A check of a card's shot on a node that takes none: a skip.
    pub fn skip_card(&mut self, label: &str) {
        self.skip(label, "celld has no Browser Rendering, so the node shoots no cards (docs/self-host.md)");
    }

    /// Whether the node makes and fits icons: celld has no Images binding
    /// (its `IMAGES` binding rejects every call, so every icon made or
    /// uploaded fails there).
    pub fn makes_icons(&self) -> bool {
        !self.on_celld()
    }

    /// A check of an icon made or fitted on a node that makes none: a skip.
    pub fn skip_icon(&mut self, label: &str) {
        self.skip(label, "celld has no Images binding, so the node makes and fits no icons (docs/self-host.md)");
    }

    /// Whether the node's vendors are the fakes: a local run, or its
    /// rehearsal (whose fakes no lane reaches, but which answer the node).
    pub fn on_fakes(&self) -> bool {
        self.preview.is_none()
    }

    /// Whether `--only` names `name`, a part of a section that runs by name
    /// alone, the section named beside it: counted as asked, so naming it
    /// is no unknown name.
    pub fn names(&mut self, name: &str) -> bool {
        self.asked.push(name.to_string());
        self.only.as_ref().is_some_and(|only| only.iter().any(|o| o == name))
    }

    /// A heavy section runs only when `--only` names it (the real-Hermes
    /// lane builds a 3.8 GB image); otherwise it is a skip that says how.
    pub fn section_by_name(&mut self, name: &str, needs: &[Need], why: &str) -> bool {
        if self.only.as_ref().is_some_and(|only| only.iter().any(|o| o == name)) {
            return self.section(name, needs);
        }
        self.asked.push(name.to_string());
        if self.selected(name) {
            // what it needs first: by name it would be skipped all the same
            let why = match (needs::unmet(needs, self.rung), &self.preview) {
                (Some((need, missing)), _) => format!("{missing} ({})", need.name()),
                (None, Some(preview)) => format!("{why}: run it by name, cargo xtask e2e --hosted --config <deploy config> --branch {} --only {name}", preview.branch),
                (None, None) => format!("{why}: run it by name, cargo xtask e2e --only {name}"),
            };
            match &mut self.plan {
                Some(plan) => plan.push(Planned { section: name.into(), needs: needs.to_vec(), uses: vec![], skip: Some(why) }),
                None => self.skip(&format!("the {name} section"), &why),
            }
        }
        false
    }

    /// Whether `--only`, `--except` and `--shard` select the section `name`.
    fn selected(&self, name: &str) -> bool {
        let named = self.only.as_ref().is_none_or(|only| only.iter().any(|o| o == name)) && !self.except.iter().any(|e| e == name);
        named && self.shard.is_none_or(|k| lanes::shard_runs(k, name))
    }

    /// Whether the section `name`, needing `needs`, runs in this suite:
    /// selected, on a rung that has what it needs, and not a dry run.
    pub fn runs(&self, name: &str, needs: &[Need]) -> bool {
        // the section running, asking whether it has a computer to check
        if self.plan.is_none() && self.ran.last().is_some_and(|running| running == name) && uses_computers(needs) {
            self.declares_computers("Suite::runs");
        }
        self.selected(name) && self.plan.is_none() && needs::unmet(needs, self.rung).is_none()
    }

    /// Whether the section `name` runs (it prints its header when it does).
    /// It needs `needs`: on a rung without one of them it is a skip that
    /// says which, and a dry run plans it instead.
    pub fn section(&mut self, name: &str, needs: &[Need]) -> bool {
        self.section_using(name, needs, &[])
    }

    /// `section`, for one that also uses `uses` where the run has them
    /// (its checks of them ask `runs`): a local run plans its node with
    /// them (`node_classes`), so the section finds them there.
    pub fn section_using(&mut self, name: &str, needs: &[Need], uses: &[Need]) -> bool {
        self.asked.push(name.to_string());
        if !self.selected(name) {
            return false;
        }
        let unmet = needs::unmet(needs, self.rung);
        if let Some(plan) = &mut self.plan {
            let skip = unmet.map(|(need, why)| format!("{why} ({})", need.name()));
            plan.push(Planned { section: name.into(), needs: needs.to_vec(), uses: uses.to_vec(), skip });
            return false;
        }
        if let Some((need, why)) = unmet {
            self.skip(&format!("the {name} section"), &format!("{why} ({})", need.name()));
            return false;
        }
        println!("\n# {name}");
        self.ran.push(name.to_string());
        self.declared = needs.iter().chain(uses).copied().collect();
        self.shared.section_starts(name, uses_computers(&self.declared));
        // a section that stopped early leaves Stripe's events as it held
        // them: each starts with them going out (billing-page's early stop
        // once held trials' webhooks back, failing its checks besides)
        if let Some(stripe) = self.stripe.lanes() {
            stripe.release_events(false);
        }
        if let Some(why) = self.lost.clone() {
            self.fail(&format!("{name} did not run: no node"), why);
            return false;
        }
        if std::mem::take(&mut self.recovery_due) {
            if let Err(e) = self.recover() {
                let why = format!("{e:#}");
                self.fail(&format!("{name} did not run: the node would not start again"), &why);
                self.lost = Some(why);
                return false;
            }
        }
        true
    }

    pub fn ok(&mut self, label: &str, cond: bool, detail: impl std::fmt::Display) {
        if cond {
            self.passed += 1;
            println!("ok    {label}");
        } else {
            self.fail(label, detail);
        }
    }

    /// A check local workerd cannot make (it is the hosted lane's): said,
    /// counted, and never a pass.
    pub fn skip(&mut self, label: &str, why: &str) {
        self.skipped.push(label.to_string());
        println!("skip  {label}: {why}");
    }

    pub fn fail(&mut self, label: &str, detail: impl std::fmt::Display) {
        self.failed.push(label.to_string());
        println!("FAIL  {label}: {detail}");
    }

    /// A lane that returned an error or panicked after its section began:
    /// one FAIL, and the next section gets the node back first.
    pub fn stopped_early(&mut self, why: &str) {
        let section = self.ran.last().cloned().unwrap_or_default();
        self.fail(&format!("{section} stopped early"), why);
        self.recovery_due = true;
    }

    /// The node as the lanes expect it, after a lane that stopped early:
    /// started again (so no test lever that lane pulled, the registry held
    /// down among them, outlives it), fragments on their own hosts, the
    /// platform on 127.0.0.1, no extra settings, and no model answers left
    /// scripted.
    fn recover(&mut self) -> Result<()> {
        if self.hosted() {
            // the deployment is not the run's to restart; a hosted lane pulls
            // levers on its own fragments and people alone
            return Ok(());
        }
        self.ai.clear_script();
        self.shape = Shape::Plain;
        if let Some(node) = self.node.take() {
            // one that does not stop in time is killed, and starts all the same
            if let Err(e) = node.stop() {
                println!("      {e:#}");
            }
        }
        self.start(false)?;
        Ok(())
    }

    /// The node's API as the lanes use it: fragments on their own hosts
    /// (hosted: the preview's).
    pub fn api(&self) -> Api {
        match (&self.preview, self.hosted_rules) {
            // a dry run's: it sends nothing
            (Some(preview), _) if self.plan.is_some() => Api::planned(preview, &self.shared),
            (Some(preview), _) => Api::hosted(preview, &self.shared),
            // a local run's plan (`hosted::plan_local`): it sends nothing
            (None, rehearsal) if self.plan.is_some() => {
                let api = Api::planned_local(self.port, SUFFIX, &self.shared);
                if rehearsal { api.branch(REHEARSAL_BRANCH) } else { api }
            }
            // a rehearsal's node is shaped as a branch deployment
            (None, true) => Api::new(self.port, SUFFIX, &self.shared).branch(REHEARSAL_BRANCH),
            (None, false) => Api::new(self.port, SUFFIX, &self.shared),
        }
    }

    /// The shared Chrome, in a context of the lane's own (`None`: no Chrome
    /// is installed). Its pages close when the lease is dropped.
    pub fn browser(&self) -> Result<Option<browser::Lease>> {
        self.chrome.lease()
    }

    /// A label for this run (a fragment's full name adds a suffix:
    /// `named`). Hosted, it is `e2e-<run>-<base>`, so the run's sweep
    /// finds it, and leaves every other run's (hosted/sweep.rs).
    pub fn name(&self, base: &str) -> String {
        match self.hosted_rules {
            true => hosted::sweep::label(&self.run, base),
            false => format!("{base}-{}", self.run),
        }
    }

    /// `base`'s full name for this run, for `owner` (`Api::qualified`).
    pub fn named(&self, api: &Api, owner: &Keys, base: &str) -> Result<String> {
        api.qualified(owner, &self.name(base))
    }

    /// Starts the node as fragment.club is shaped (`Shape::TwoSites`): a
    /// browser treats the platform and the fragments as two sites.
    pub fn start_as_browsers_see_it(&mut self) -> Result<Api> {
        self.start_shaped(Shape::TwoSites)
    }

    /// Starts the node with its model route shaped as the private tier
    /// (`Shape::PrivateTier`): its tiers on Finite Private, Tinfoil behind them.
    pub fn start_as_private_tier(&mut self) -> Result<Api> {
        self.shape = Shape::PrivateTier;
        let started = self.start(false);
        self.shape = Shape::Plain;
        started
    }

    /// Starts the node shaped as the private tier, its transcriptions on a
    /// slot that is not private (`Shape::PrivateTierOpenEars`).
    pub fn start_as_private_tier_open_ears(&mut self) -> Result<Api> {
        self.shape = Shape::PrivateTierOpenEars;
        let started = self.start(false);
        self.shape = Shape::Plain;
        started
    }

    /// Starts the node with no Stripe (`Shape::SellsNothing`): billing off.
    pub fn start_selling_nothing(&mut self) -> Result<Api> {
        self.shape = Shape::SellsNothing;
        let started = self.start(false);
        self.shape = Shape::Plain;
        started
    }

    /// Starts the node with its embeddings in another space
    /// (`Shape::EmbeddingsRepinned`).
    pub fn start_repinned(&mut self) -> Result<Api> {
        self.shape = Shape::EmbeddingsRepinned;
        let started = self.start(false);
        self.shape = Shape::Plain;
        started
    }

    /// This node boot's log, as written so far (`None`: no node runs).
    pub fn node_log(&self) -> Option<String> {
        self.node.as_ref().map(|n| std::fs::read_to_string(&n.log).unwrap_or_default())
    }

    /// Starts the node as `start_through_door` does, its platform's pages
    /// framed by `embedder`'s page (`FRAGMENT_EMBEDDED_BY`), as a private
    /// home's are by finite.chat's.
    pub fn start_embedded(&mut self, door_url: &str, embedder: &str) -> Result<Api> {
        self.embedder = Some(embedder.to_string());
        let started = self.start_through_door(door_url);
        self.embedder = None;
        started
    }

    /// Starts the node signing people in through the identity door at
    /// `door_url` (`Shape::Door`).
    pub fn start_through_door(&mut self, door_url: &str) -> Result<Api> {
        self.door_url = Some(door_url.to_string());
        self.shape = Shape::Door;
        let started = self.start(false);
        self.shape = Shape::Plain;
        started
    }

    /// Starts the node with its stub's new computers on disks
    /// (`Shape::Disks`).
    pub fn start_on_disks(&mut self) -> Result<Api> {
        self.shape = Shape::Disks;
        let started = self.start(false);
        self.shape = Shape::Plain;
        started
    }

    /// Starts the node as a box with its public inbox on
    /// (`Shape::PublicInbox`).
    pub fn start_with_public_inbox(&mut self) -> Result<Api> {
        self.shape = Shape::PublicInbox;
        let started = self.start(false);
        self.shape = Shape::Plain;
        started
    }

    /// Starts the node priced as a self-hosted box, at list
    /// (`Shape::AtList`).
    pub fn start_at_list(&mut self) -> Result<Api> {
        self.shape = Shape::AtList;
        let started = self.start(false);
        self.shape = Shape::Plain;
        started
    }

    /// Starts the node sharing nothing beyond its members, as a private
    /// home (`Shape::MembersOnly`).
    pub fn start_members_only(&mut self) -> Result<Api> {
        self.shape = Shape::MembersOnly;
        let started = self.start(false);
        self.shape = Shape::Plain;
        started
    }

    /// Starts the node with `FRAGMENT_ALLOWED_EMAILS=team@e2e.test`
    /// (`Shape::Allowlist`).
    pub fn start_allowlist(&mut self) -> Result<Api> {
        self.shape = Shape::Allowlist;
        let started = self.start(false);
        self.shape = Shape::Plain;
        started
    }

    /// Starts the node with one operator key more in its catalog
    /// (`Shape::OneKeyMore`).
    pub fn start_with_a_key_more(&mut self) -> Result<Api> {
        self.shape = Shape::OneKeyMore;
        let started = self.start(false);
        self.shape = Shape::Plain;
        started
    }


    fn start_shaped(&mut self, shape: Shape) -> Result<Api> {
        self.shape = shape;
        let started = self.start(false);
        self.shape = Shape::Plain;
        let mut api = started?;
        api.base = format!("http://{SUFFIX}:{}", self.port);
        Ok(api)
    }

    /// Starts the node, fragments on their own hosts.
    pub fn start(&mut self, clean: bool) -> Result<Api> {
        self.start_release(clean, None)
    }

    fn start_release(&mut self, clean: bool, deploy_id: Option<String>) -> Result<Api> {
        anyhow::ensure!(self.preview.is_none(), "a hosted run starts no node: a section that does declares Need::Node");
        assert!(self.node.is_none(), "one node at a time");
        let tools = self.tools.as_ref().context("a local run locates its tools")?;
        if clean {
            // before the fleet seeds the local store in it again
            devstack::clear_state(&self.project)?;
        }
        let fleet = self.fleet(deploy_id)?;
        fleet.configure(Some(tools), &self.project)?;
        let opts = devstack::NodeOptions {
            project: self.project.clone(),
            listener: self.listener.clone().context("a local run holds the node's port")?,
            // each boot's log, in this run's scratch: a FAIL comes with the
            // node's side of it, the logs of a node a lane killed included
            log_dir: self.scratch.clone(),
            // a crash kills wrangler and workerd as one
            own_group: true,
        };
        let (node, _) = match &self.celld {
            None => devstack::Node::start(tools, &opts)?,
            Some(celld) => devstack::celld::start(celld, &opts)?,
        };
        self.node = Some(node);
        // Stripe's events go to the platform's host, as its endpoint would
        self.stripe.node().set_endpoint(&format!("{}/api/stripe/webhook", fleet.platform_url), STRIPE_WEBHOOK);
        Ok(Api::new(self.port, self.suffix(), &self.shared))
    }

    /// The next node's fleet, in its shape (`self.shape`), on the node's
    /// port: what `start_release` configures, and a home's cell starts
    /// from (`start_home`).
    fn fleet(&self, deploy_id: Option<String>) -> Result<devstack::Fleet> {
        Ok(devstack::Fleet {
            host_secret: self.host_secret.clone(),
            codestorage_org: ORG.into(),
            codestorage_key_pem: self.org_key.clone(),
            codestorage_url: self.store_url(),
            host_suffix: self.suffix().to_string(),
            // a rehearsal's node is shaped as a branch deployment, whose
            // levers are scoped as a preview's are
            host_label_suffix: self.hosted_rules.then(|| format!("--{REHEARSAL_BRANCH}")),
            poll_interval_s: POLL_S,
            egress_local: true,
            job_retry_delay_s: 1,
            upload_max_bytes: Some(UPLOAD_MAX_BYTES),
            // the lower rung: the model route's calls go to the Workers AI fake,
            // and, shaped as the private tier, its tiers to the fake's
            // OpenAI-compatible face as Finite Private (lanes/upstream.rs)
            ai_url: Some(self.ai.node().url.clone()),
            ai_gateway: None,
            models: match self.shape {
                Shape::PrivateTier => Some(private_tier_models(&self.ai.node().url).to_string()),
                Shape::PrivateTierOpenEars => Some(private_tier_open_ears_models(&self.ai.node().url).to_string()),
                Shape::Plain | Shape::TwoSites | Shape::SellsNothing | Shape::OneKeyMore | Shape::Door | Shape::Disks | Shape::PublicInbox | Shape::AtList | Shape::MembersOnly | Shape::Allowlist => Some(plain_models().to_string()),
                Shape::EmbeddingsRepinned => Some(repinned_models().to_string()),
            },
            model_keys: {
                let key = |slot: &str, name: &str, value: &str| devstack::ModelKey { slot: slot.into(), name: name.into(), value: value.into() };
                let ears = matches!(self.shape, Shape::PrivateTier);
                match self.shape {
                    Shape::PrivateTier | Shape::PrivateTierOpenEars => vec![
                        key("cheap", "fragment-finite-private-key", FINITE_PRIVATE_KEY),
                        // OpenRouter's, the key the model fake lets in for every model but Tinfoil's
                        key("medium", "fragment-openrouter-key", FINITE_PRIVATE_KEY),
                        key("fallback", "fragment-tinfoil-api-key", TINFOIL_KEY),
                        key("vision", "fragment-finite-private-key", FINITE_PRIVATE_KEY),
                        key("private_deep", "fragment-tinfoil-api-key", TINFOIL_KEY),
                        key("standard_deep", "fragment-openrouter-key", FINITE_PRIVATE_KEY),
                        key("transcription", "fragment-transcription-key", TRANSCRIPTION_KEY),
                    ]
                    .into_iter()
                    .filter(|k| ears || k.slot != "transcription")
                    .collect(),
                    _ => vec![],
                }
            },
            // a self-hosted box has no mailer (crates/box), nor a node shaped as one
            mail_url: (self.shape != Shape::Door).then(|| self.mail.node().url.clone()),
            mail_from: (self.shape != Shape::Door).then(|| MAIL_FROM.into()),
            inbound_email_domain: Some("fragment.localhost".into()),
            inbound_email_prefix: None,
            default_plan: Some(DEFAULT_PLAN.into()),
            // the hosted platform's fee and margin, as a deployment charges,
            // or none, as a self-hosted box charges
            prices: if self.shape == Shape::AtList { fragment_core::price::Prices::List } else { fragment_core::price::Prices::Marked },
            // as each owner sets it, or nothing beyond its members, as a
            // private home shares
            shareable: if self.shape == Shape::MembersOnly { fragment_core::permit::Shareable::MembersOnly } else { fragment_core::permit::Shareable::AsSet },
            delivery_retry_s: Some(1),
            workos: Some(match self.shape {
                Shape::Door => devstack::WorkOsVars {
                    client_id: DOOR_CLIENT.into(),
                    api_key: DOOR_KEY.into(),
                    api_url: Some(self.door_url.clone().context("a node shaped Door names its door (start_through_door)")?),
                },
                _ => devstack::WorkOsVars { client_id: self.workos.node().client_id.clone(), api_key: WORKOS_KEY.into(), api_url: Some(self.workos.node().url.clone()) },
            }),
            stripe: (self.shape != Shape::SellsNothing).then(|| devstack::StripeVars {
                key: STRIPE_KEY.into(),
                webhook_secret: STRIPE_WEBHOOK.into(),
                api_url: Some(self.stripe.node().url.clone()),
                portal: Some(STRIPE_PORTAL.into()),
                tax: true,
            }),
            observability: Some(devstack::ObservabilityVars {
                key: OBSERVABILITY_KEY.into(),
                account_id: OBSERVABILITY_ACCOUNT.into(),
                script: OBSERVABILITY_SCRIPT.into(),
                api_url: self.observability.node().url.clone(),
            }),
            private_homes: self.private_home.as_ref().map(|h| h.vars(&self.operator)),
            platform_url: match self.shape {
                Shape::TwoSites => format!("http://{SUFFIX}:{}", self.port),
                Shape::Plain | Shape::PrivateTier | Shape::PrivateTierOpenEars | Shape::SellsNothing | Shape::OneKeyMore | Shape::EmbeddingsRepinned | Shape::Door | Shape::Disks | Shape::PublicInbox | Shape::AtList | Shape::MembersOnly | Shape::Allowlist => format!("http://127.0.0.1:{}", self.port),
            },
            inbox_url: (self.shape == Shape::PublicInbox).then(|| PUBLIC_INBOX_ORIGIN.into()),
            embedded_by: self.embedder.clone(),
            home_of: None,
            // the cell's `dev`: the levers' stand-in releases are ordered
            // against it (fragment_core::release)
            deploy_id,
            // a CLI release, as production names its own: the install's
            // `/cli/` sends each machine to it (author.rs, `cli`)
            cli_version: Some(CLI_VERSION.into()),
            operators: Some(
                std::iter::once(&self.operator).chain(self.wiper.as_ref()).map(|k| fragment_core::npub::encode(k.pubkey_hex())).collect::<Vec<_>>().join(","),
            ),
            allowed_emails: (self.shape == Shape::Allowlist).then(|| "team@e2e.test".into()),
            // the move, its cutoff far off: the move lane moves its object's
            // clock past it. Off on celld, as on any self-hosted deployment
            // (needs.rs `Need::Move`)
            migrations: (!self.on_celld()).then(|| (fragment_core::npub::encode(self.mover.pubkey_hex()), MIGRATIONS_CUTOFF_MS.to_string())),
            signins_pending_max: Some(SIGNINS_PENDING_MAX),
            cli_begins_per_ip_minute: Some(CLI_BEGINS_PER_IP_MINUTE),
            // the levers, as a preview has them: each request carries the secret
            test_secret: Some(self.test_secret.clone()),
            // on celld, computers only on the krun engine: they need the
            // runtime's egress intercepts and snapshots (docs/self-host.md,
            // seam 2)
            computer_image: (self.runtime_runs_computers() && self.node_computers).then(|| "stub".into()),
            images: vec![],
            door_image: None,
            computer_snapshots: false,
            // each container class, and its images built at every boot, only
            // for a run whose sections use it (`node_classes`)
            computers: self.node_computers,
            doors: self.node_doors,
            // a run must not depend on public DNS (devstack::Fleet), but
            // for a door that links to SimpleX's servers for real, and a
            // computer-dns run's computers, whose public DNS it drops
            computer_internet: self.reaches_internet(),
            door_internet: self.links_simplex(),
            computer_pin: (!self.on_celld()).then(|| devstack::containers::WORKERD_PIN.into()),
            computer_unsaved_max_ms: Some(if self.shape == Shape::Disks { DISKS_UNSAVED_MAX_MS } else { UNSAVED_MAX_MS }),
            computer_disks: (self.shape == Shape::Disks).then(|| "stub".into()),
            providers: Some({
                let mut rows = swap_providers(Some(self.openrouter.node().oauth()))?;
                // the same connections on a box (Shape::Door), which keeps
                // their tokens in its people's Vaults
                rows.as_array_mut().expect("catalog").push(json!({ "name": "e2e-oauth", "kind": "connection", "hosts": ["oauth.test"], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": ["E2E_OAUTH_TOKEN"], "connection_oauth": self.workos.node().installing_connection_oauth() }));
                rows.as_array_mut().expect("catalog").push(json!({ "name": SEVERAL, "kind": "connection", "hosts": [SEVERAL_HOST], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": [SEVERAL_ENV], "connection_oauth": self.workos.node().one_access_connection_oauth(), "accounts_max": SEVERAL_MAX }));
                rows.as_array_mut().expect("catalog").push(json!({ "name": ORG_CONNECTION, "kind": "connection", "hosts": [ORG_CONNECTION_HOST], "account_host": { "metadata": "instance_url", "under": fragment_fakes::workos::ACCOUNT_HOSTS_UNDER }, "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": [ORG_CONNECTION_ENV], "connection_oauth": self.workos.node().connection_oauth() }));
                rows.as_array_mut().expect("catalog").push(json!({ "name": BASIC_CONNECTION, "kind": "connection", "hosts": [BASIC_CONNECTION_HOST], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": [BASIC_CONNECTION_ENV], "client_auth": "basic", "connection_oauth": self.workos.node().basic_connection_oauth() }));
                rows.as_array_mut().expect("catalog").push(json!({ "name": SLACK_SHAPED, "kind": "connection", "hosts": [SLACK_SHAPED_HOST], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": [SLACK_SHAPED_ENV], "connection_oauth": self.workos.node().slack_connection_oauth() }));
                if self.shape == Shape::OneKeyMore {
                    rows.as_array_mut().expect("catalog").push(added_key_row());
                }
                rows.to_string()
            }),
            operator_key_values: SWAP_KEYS.iter().chain((self.shape == Shape::OneKeyMore).then_some(&ADDED_KEY)).map(|(name, value, _)| (name.to_string(), value.to_string())).collect(),
            connection_secret_values: vec![("e2e-oauth".into(), "mock-connection-secret".into()), (SEVERAL.into(), "mock-connection-secret".into()), (ORG_CONNECTION.into(), "mock-connection-secret".into()), (BASIC_CONNECTION.into(), fragment_fakes::workos::BASIC_CLIENT.1.into()), (SLACK_SHAPED.into(), fragment_fakes::workos::SLACK_CLIENT.1.into())],
            // a self-hosted box keeps its people's tokens in their Vaults
            // (FIN-883), with no Pipes behind its door
            connection_tokens: (self.shape == Shape::Door).then(|| "vault".into()),
            swap_upstream: Some(self.upstream.node().url.clone()),
            // celld's: a self-hosted deployment's messengers as a box names
            // none, so no Telegram, and Slack only with its public inbox
            // (Slack's one way in)
            connectors: match self.on_celld() {
                true => Some(devstack::celld::connectors(&devstack::celld::messengers(None, self.shape == Shape::PublicInbox)?)),
                false => None,
            },
            // wrangler's local store, or celld's backend: a file of the
            // values, or OpenBao (`secrets_of`; seam 12)
            secrets: match &self.openbao {
                Some(bao) => devstack::Secrets::OpenBao(bao.target()),
                None => self.secrets.clone(),
            },
        })
    }

    /// Starts a person's private home beside the node: a cell of its own
    /// (`FRAGMENT_HOME_OF` = `home_of`; docs/api.md, Places), its project
    /// staged apart and its state its own, at `http://localhost:<port>` on
    /// `listener`, its fragments under `HOME_SUFFIX`. The node's vendors'
    /// fakes, a host secret of its own, and nothing it sells, mails, runs
    /// computers for or lists as anyone's home. Its process ends as the
    /// answer drops. A local wrangler run's alone.
    pub fn start_home(&self, listener: Arc<std::net::TcpListener>, home_of: String) -> Result<devstack::Node> {
        anyhow::ensure!(self.preview.is_none() && !self.on_celld(), "a home's cell is a local wrangler run's: a section that starts one declares Need::Node and runs on no celld");
        let tools = self.tools.as_ref().context("a local run locates its tools")?;
        let port = listener.local_addr()?.port();
        let mut fleet = self.fleet(None)?;
        fleet.host_secret = devstack::random_hex(32);
        fleet.host_suffix = HOME_SUFFIX.into();
        fleet.host_label_suffix = None;
        fleet.platform_url = format!("http://localhost:{port}");
        fleet.home_of = Some(home_of);
        fleet.private_homes = None;
        fleet.embedded_by = None;
        fleet.inbox_url = None;
        fleet.allowed_emails = None;
        fleet.operators = None;
        fleet.migrations = None;
        fleet.stripe = None;
        (fleet.mail_url, fleet.mail_from) = (None, None);
        (fleet.computers, fleet.doors, fleet.computer_image, fleet.computer_disks) = (false, false, None, None);
        let project = devstack::stage_project(&self.scratch.join("home-cell"))?;
        fleet.configure(Some(tools), &project)?;
        let opts = devstack::NodeOptions { project, listener, log_dir: self.scratch.clone(), own_group: true };
        Ok(devstack::Node::start(tools, &opts)?.0)
    }

    /// The fragments' suffix in the next node's shape.
    fn suffix(&self) -> &'static str {
        match self.shape {
            Shape::TwoSites => BOATS,
            Shape::Plain | Shape::PrivateTier | Shape::PrivateTierOpenEars | Shape::SellsNothing | Shape::OneKeyMore | Shape::EmbeddingsRepinned | Shape::Door | Shape::Disks | Shape::PublicInbox | Shape::AtList | Shape::MembersOnly | Shape::Allowlist => SUFFIX,
        }
    }

    pub fn stop(&mut self) -> Result<()> {
        anyhow::ensure!(self.preview.is_none(), "a hosted run stops no node: a section that does declares Need::Node");
        self.node.take().expect("a running node").stop()
    }

    pub fn crash(&mut self) -> Result<()> {
        anyhow::ensure!(!self.hosted_rules, "the hosted lane crashes no node: a section that does declares Need::Node");
        self.node.take().expect("a running node").crash()
    }

    /// The node's containers on celld's krun engine, each as the engine
    /// lists it (devstack::celld `Engine::containers_of`).
    pub fn engine_containers(&self) -> Result<Vec<Value>> {
        let celld = self.celld.as_ref().context("only celld's node runs its containers on the krun engine")?;
        celld.engine.containers_of(&self.project)
    }

    /// The name celld's node gives object `scope`'s container
    /// (devstack::celld `container_name`).
    pub fn engine_container_name(&self, scope: &str) -> Result<String> {
        anyhow::ensure!(self.celld.is_some(), "only celld's node names its containers");
        devstack::celld::container_name(&self.project, scope)
    }

    /// Starts a container by `name`, one of the node's, on celld's krun
    /// engine, as celld starts one (devstack::celld `Engine::start_named`):
    /// a stand-in for one a crash of the node left running.
    pub fn engine_start_named(&self, name: &str, launch: &Value) -> Result<()> {
        let celld = self.celld.as_ref().context("only celld's node runs its containers on the krun engine")?;
        celld.engine.start_named(&self.project, name, launch)
    }

    /// Starts the node again, as `start(false)` does, keeping what its
    /// last process left on celld's krun engine for its objects to take
    /// back, as a box's node does (`CELLD_KEEP_CONTAINERS=1`, crates/box
    /// `KEEP_VAR`). This start alone: later ones start clean, as dev's.
    pub fn start_keeping(&mut self) -> Result<Api> {
        const KEEP: &str = "CELLD_KEEP_CONTAINERS";
        self.celld.as_mut().context("only celld's node keeps its containers")?.settings.push((KEEP.into(), "1".into()));
        let started = self.start(false);
        if let Some(celld) = self.celld.as_mut() {
            celld.settings.retain(|(k, _)| k != KEEP);
        }
        started
    }

    /// Has the run's computers that are up drop every query they would
    /// send public DNS (devstack::containers::drop_public_dns): the sidecars
    /// dropping, for `public_dns_asked`.
    pub fn drop_public_dns(&self) -> Result<Vec<String>> {
        anyhow::ensure!(!self.hosted_rules, "the hosted lane reaches no container: a section that does declares Need::Node");
        devstack::containers::drop_public_dns(&self.project)
    }

    /// Has each of the run's computers that starts from now drop every query
    /// it would send public DNS from its start, until the watch's `stop`
    /// (devstack::containers::drop_public_dns_at_start).
    pub fn drop_public_dns_at_start(&self) -> Result<devstack::containers::DroppingAtStart> {
        anyhow::ensure!(!self.hosted_rules && !self.on_celld(), "only a local run's computers are Docker's to reach: a section that does declares Need::LocalDocker");
        devstack::containers::drop_public_dns_at_start(&self.project)
    }

    /// What the guest of `computer` wrote since its container started
    /// (devstack::containers::guest_log): None while it is asleep.
    pub fn guest_log(&self, computer: &str) -> Result<Option<String>> {
        anyhow::ensure!(!self.hosted_rules && !self.on_celld(), "only a local run's computers are Docker's to read: a section that does declares Need::LocalDocker");
        devstack::containers::guest_log(&self.project, computer)
    }

    /// The queries to public DNS `sidecars` dropped since `drop_public_dns`.
    pub fn public_dns_asked(&self, sidecars: &[String]) -> Result<u64> {
        devstack::containers::public_dns_asked(sidecars)
    }

    /// Reloads the node's Worker as a deploy does: a new build of its shim
    /// (a comment more), which `wrangler dev` runs as a new version, every
    /// Durable Object starting again; back once wrangler says it is ready.
    /// On celld (run with `--no-watch`), a graceful restart of the node:
    /// every object starts again there too.
    pub fn reload(&mut self) -> Result<()> {
        anyhow::ensure!(!self.hosted_rules, "the hosted lane reloads no node: a section that does declares Need::Node");
        if self.on_celld() {
            self.stop()?;
            self.start(false)?;
            return Ok(());
        }
        let log = self.node.as_ref().context("a running node")?.log.clone();
        let ready = || std::fs::read_to_string(&log).map(|t| t.matches("Local server updated and ready").count()).unwrap_or(0);
        let before = ready();
        let entry = self.project.join("entry.mjs");
        let mut text = std::fs::read_to_string(&entry)?;
        text.push_str(&format!("// reloaded at {}\n", api::now_ms()));
        std::fs::write(&entry, text)?;
        let t0 = Instant::now();
        while ready() == before {
            anyhow::ensure!(t0.elapsed() < Duration::from_secs(90), "the node did not reload within 90 s ({})", log.display());
            std::thread::sleep(Duration::from_millis(200));
        }
        Ok(())
    }

    /// Removes the containers the run's nodes left, then the images they
    /// built (devstack::containers), once, its node stopped: none on a
    /// hosted run, which starts no node. Answers how many of each went.
    fn remove_containers(&mut self) -> Result<Option<(u32, u32)>> {
        if self.tools.is_none() || self.containers_removed {
            return Ok(None);
        }
        // a wrangler node that ran no container class left none and built
        // no image: its run asks Docker nothing, on a machine that may
        // have none running (`node_classes`)
        if self.celld.is_none() && !self.node_computers && !self.node_doors {
            return Ok(None);
        }
        assert!(self.node.is_none(), "the run's node is stopped before its containers go");
        self.containers_removed = true;
        Ok(Some(remove_leftovers(&self.project, self.celld.as_ref().map(|c| &c.engine))?))
    }

    /// Records who owns a fragment made some other way than `create` (the
    /// CLI, the shell), so `commit` and `deploy` act as them.
    pub fn owned(&self, created: &Value, keys: &Keys) {
        let name = created["name"].as_str().expect("created.name");
        self.owners.borrow_mut().insert(name.to_string(), keys.clone());
    }

    /// Creates a fragment signed by `keys`, its owner.
    pub fn create(&self, api: &Api, keys: &Keys, name: &str) -> Result<Value> {
        let r = api.create(keys, name)?;
        if r.status != 200 {
            bail!("create {name}: {r}");
        }
        self.owned(&r.body, keys);
        Ok(r.body)
    }

    /// A commit on main by another writer: a push through the fake (or a
    /// commit pack to macrofiche), then its owner's `refresh`, as the CLI
    /// pushes and refreshes. Hosted, its owner's commit through the files
    /// route (`POST /api/f/{name}/files`: one commit, main moved at once),
    /// since a preview's git is real.
    pub fn commit(&self, created: &Value, changes: &[(&str, Option<&[u8]>)]) -> String {
        if !self.hosted() {
            let sha = self.unannounced_commit(&self.repo_of(created), changes, "e2e commit");
            self.refresh(created);
            return sha;
        }
        let files: Vec<Value> = changes
            .iter()
            .map(|(path, bytes)| match bytes.map(std::str::from_utf8) {
                None => json!({ "path": path, "delete": true }),
                Some(Ok(text)) => json!({ "path": path, "text": text }),
                Some(Err(_)) => json!({ "path": path, "base64": base64::engine::general_purpose::STANDARD.encode(bytes.unwrap_or_default()) }),
            })
            .collect();
        let r = self.as_owner(created, "files", &json!({ "files": files, "message": "e2e commit" }));
        r["commit"].as_str().unwrap_or_else(|| panic!("a commit answers its sha: {r}")).to_string()
    }

    /// Moves live to main's tip through the fake (on macrofiche, live
    /// created there or merged to it), then refreshes (a ref move as
    /// `fragment rollback` makes one). Hosted, its owner's deploy (`POST
    /// /api/f/{name}/deploy`), which installs the app at once.
    pub fn deploy(&self, created: &Value) -> String {
        if !self.hosted() {
            let repo = self.repo_of(created);
            let tip = match &self.store {
                None => {
                    let tip = self.fake.branch(&repo, "main").expect("main has a commit");
                    self.fake.set_branch(&repo, "live", &tip);
                    tip
                }
                Some(store) => store.go_live(&repo, "e2e deploy").unwrap_or_else(|e| panic!("a deploy of {repo}: {e:#}")),
            };
            self.refresh(created);
            return tip;
        }
        let r = self.as_owner(created, "deploy", &json!({ "note": "e2e deploy" }));
        r["live"].as_str().unwrap_or_else(|| panic!("a deploy answers live: {r}")).to_string()
    }

    /// Deletes live through the fake, then refreshes: the fragment runs no
    /// code. Local, on the fake only: the contract deletes no branch
    /// (`store_levers`).
    pub fn undeploy(&self, created: &Value) {
        assert!(!self.hosted(), "live is deleted through the fake");
        self.fake.delete_branch(&self.repo_of(created), "live");
        self.refresh(created);
    }

    /// A commit on main of `repo` that nothing announces: only a refresh or
    /// the poll finds it. Local only.
    pub fn unannounced_commit(&self, repo: &str, changes: &[(&str, Option<&[u8]>)], message: &str) -> String {
        match &self.store {
            None => self.fake.external_commit(repo, "main", changes, message),
            Some(store) => store.commit(repo, "main", changes, message).unwrap_or_else(|e| panic!("a commit on {repo}: {e:#}")).1,
        }
    }

    /// Whether the code.storage fake's levers are the lanes': a local run
    /// whose git is the fake in this process. Its levers are an outage, a
    /// held, failed or sabotaged call, latency, a branch deleted or moved
    /// anywhere, and counts of the requests it answered; on macrofiche a
    /// check that pulls one is a skip that says which (`skip_lever`).
    pub fn store_levers(&self) -> bool {
        self.store.is_none()
    }

    /// A check that pulls the fake's `lever`, on macrofiche: a skip.
    pub fn skip_lever(&mut self, label: &str, lever: &str) {
        let store = self.store.as_ref().map_or("the code store", |s| s.label.as_str()).to_string();
        self.skip(label, &format!("it pulls the code.storage fake's {lever}, and the node's git is in {store} ({}; docs/self-host.md, seam 5)", store::CODESTORE_VAR));
    }

    /// The code store's API base, as the node and the CLI reach it.
    pub fn store_url(&self) -> String {
        match &self.store {
            Some(store) => store.url.clone(),
            None => self.fake.node().url.clone(),
        }
    }

    /// macrofiche's REST API, on a run whose git lives there.
    pub fn external_store(&self) -> Option<&store::External> {
        self.store.as_ref()
    }

    /// A file's bytes on a branch (or at a commit) of `repo`, as the store
    /// holds them.
    pub fn file_at(&self, repo: &str, at: &str, path: &str) -> Option<Vec<u8>> {
        match &self.store {
            None => self.fake.file_at(repo, at, path),
            Some(store) => store.file(repo, at, path).unwrap_or_else(|e| panic!("{e:#}")),
        }
    }

    /// A branch's head in `repo`, as the store holds it.
    pub fn head(&self, repo: &str, branch: &str) -> Option<String> {
        match &self.store {
            None => self.fake.branch(repo, branch),
            Some(store) => store.head(repo, branch).unwrap_or_else(|e| panic!("{e:#}")),
        }
    }

    /// Every path on a branch of `repo`, as the store holds it (none when
    /// the branch is absent).
    pub fn paths(&self, repo: &str, branch: &str) -> Vec<String> {
        match &self.store {
            None => self.fake.paths(repo, branch),
            Some(store) => store.paths(repo, branch).unwrap_or_else(|e| panic!("{e:#}")),
        }
    }

    /// The url form of the repo named `name`, as the store lists it.
    pub fn repo_url(&self, name: &str) -> Option<String> {
        match &self.store {
            None => self.fake.repo_url(name),
            Some(store) => store.repo_url(name).unwrap_or_else(|e| panic!("{e:#}")),
        }
    }

    /// Whether `repo` was deleted at the store.
    pub fn repo_deleted(&self, repo: &str) -> bool {
        match &self.store {
            None => self.fake.repo_deleted(repo),
            Some(store) => store.deleted(repo).unwrap_or_else(|e| panic!("{e:#}")),
        }
    }

    /// A repo whose url form is its name, `name`, with `files` committed on
    /// main: one made before the platform named repos as it does now. The
    /// fake makes it by its lever; macrofiche's url form is its name, so it
    /// is made through the API, as any writer makes one.
    pub fn seed_repo(&self, name: &str, files: &[(&str, &[u8])]) {
        let Some(store) = &self.store else { return self.fake.seed_repo(name, files) };
        let url = store.create_repo(name).unwrap_or_else(|e| panic!("{e:#}"));
        assert_eq!(url, name, "macrofiche's url form is a repo's name");
        let changes: Vec<(&str, Option<&[u8]>)> = files.iter().map(|(p, b)| (*p, Some(*b))).collect();
        store.commit(name, "main", &changes, "seed").unwrap_or_else(|e| panic!("{e:#}"));
    }

    /// `n` empty repos made after every existing one (a busy org, so a
    /// lookup by name must page). On macrofiche, made as the cell makes
    /// one, named for the run.
    pub fn seed_filler(&self, n: usize) {
        let Some(store) = &self.store else { return self.fake.seed_filler(n) };
        for i in 0..n {
            store.create_repo(&format!("filler-{}-{i}", self.run)).unwrap_or_else(|e| panic!("{e:#}"));
        }
    }

    /// The requests to `repo` on one route (`"GET branch"`) the store has
    /// answered, from every caller: the fake counts them; macrofiche's are
    /// not counted here (`None`: a check of a count is a skip).
    pub fn requests(&self, repo: &str, route: &str) -> Option<u32> {
        self.store.is_none().then(|| self.fake.requests(repo, route))
    }

    /// Where every repo stands now, to count the commit packs after it:
    /// on the fake, its global count (every repo's packs, answered or not);
    /// on macrofiche, which counts no requests, `repo`'s main.
    pub fn mark_global(&self, repo: &str) -> Mark {
        match &self.store {
            None => Mark::Global(self.fake.commit_pack_count()),
            Some(_) => Mark::Head(self.head(repo, "main")),
        }
    }

    /// Where `repo`'s main stands now, to count the commits after it
    /// (`commits_since`).
    pub fn mark(&self, repo: &str) -> Mark {
        match &self.store {
            None => Mark::Packs(self.fake.requests(repo, "POST commit-pack")),
            Some(_) => Mark::Head(self.head(repo, "main")),
        }
    }

    /// The commits `repo` took since `mark`: on the fake, the commit packs
    /// sent since (`repo`'s, or every repo's for `mark_global`), answered
    /// or not; on macrofiche, which counts no requests, the commits on main
    /// past the marked head.
    pub fn commits_since(&self, repo: &str, mark: &Mark) -> u64 {
        match (mark, &self.store) {
            (Mark::Packs(n), None) => u64::from(self.fake.requests(repo, "POST commit-pack") - n),
            (Mark::Global(n), None) => u64::from(self.fake.commit_pack_count() - n),
            (Mark::Head(marked), Some(store)) => {
                // no main yet, as at the mark: nothing taken. A main the
                // mark saw and the store no longer has is a fault, never
                // "no commits"
                if self.head(repo, "main").is_none() {
                    assert!(marked.is_none(), "{repo}'s main, at {marked:?} when marked, is gone");
                    return 0;
                }
                let history = store.history(repo, "main").unwrap_or_else(|e| panic!("{e:#}"));
                let at = match marked {
                    None => Some(history.len()),
                    Some(sha) => history.iter().position(|c| c == sha),
                };
                at.unwrap_or_else(|| panic!("{repo}'s main moved more than {} commits past {marked:?}", store::HISTORY_MAX)) as u64
            }
            _ => unreachable!("a mark is the store's that made it"),
        }
    }

    /// The repo `created` names; a chat's, made after its create answers
    /// (docs/api.md, Names: `""` until then), the one its storage token
    /// names, which as a writer of the repo makes it first.
    fn repo_of(&self, created: &Value) -> String {
        if let Some(repo) = created["repo"].as_str().filter(|r| !r.is_empty()) {
            return repo.to_string();
        }
        let name = created["name"].as_str().expect("created.name");
        let owner = self.owners.borrow().get(name).cloned().unwrap_or_else(|| panic!("{name}'s owner is recorded by Suite::create or Suite::owned"));
        let r = self.api().signed(&owner, "GET", &format!("/api/f/{name}/storage-token"), None).unwrap_or_else(|e| panic!("{name}'s storage token: {e:#}"));
        r.body["repo"].as_str().filter(|r| !r.is_empty()).unwrap_or_else(|| panic!("{name}'s storage token names its repo: {r}")).to_string()
    }

    /// The owner's `refresh` after a move through the fake; one that fails
    /// (a code.storage outage a test makes) is the test's to see, as the
    /// CLI only warns.
    fn refresh(&self, created: &Value) {
        let _ = self.call_as_owner(created, "refresh", &json!({}));
    }

    /// `POST /api/f/{name}/{route}`, signed by the owner `create` or
    /// `owned` recorded.
    fn call_as_owner(&self, created: &Value, route: &str, body: &Value) -> Result<api::Reply> {
        let name = created["name"].as_str().expect("created.name");
        let owner = self.owners.borrow().get(name).cloned().unwrap_or_else(|| panic!("{name}'s owner is recorded by Suite::create or Suite::owned"));
        self.api().signed(&owner, "POST", &format!("/api/f/{name}/{route}"), Some(body))
    }

    /// A hosted run's `POST /api/f/{name}/{route}` as its owner: a git move
    /// as a local run makes it through the fake.
    fn as_owner(&self, created: &Value, route: &str, body: &Value) -> Value {
        let name = created["name"].as_str().expect("created.name");
        let r = self.call_as_owner(created, route, body).unwrap_or_else(|e| panic!("{route} {name}: {e:#}"));
        assert!(r.status == 200, "{route} {name}: {r}");
        r.body
    }

    /// Polls `f` until it holds or `timeout` passes. One that runs out says
    /// so, with its place: a wait whose limit is its usual length (a check
    /// that something never happens aside) costs every run that limit.
    #[track_caller]
    pub fn eventually(&self, timeout: Duration, mut f: impl FnMut() -> bool) -> bool {
        let at = std::panic::Location::caller();
        let t0 = Instant::now();
        loop {
            if f() {
                return true;
            }
            if t0.elapsed() > timeout {
                println!("      (a wait ran out its {timeout:.0?} at {}:{})", at.file(), at.line());
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Waits until the object behind the fragment name `name` has no
    /// ended life left to clean up (the `ended` lever; cell ended.rs: a
    /// delete answers first, and its alarm tells the members' lists and
    /// deletes the app's database and the blobs after): whether it got
    /// there, and what the lever last answered.
    #[track_caller]
    pub fn ended_cleaned(&self, api: &Api, name: &str) -> (bool, String) {
        let mut last = String::new();
        let cleaned = self.eventually(ENDED_CLEANUP_IN, || match api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "ended" }))) {
            Ok(r) => {
                last = r.to_string();
                r.status == 200 && r.body["ended"].as_array().is_some_and(Vec::is_empty)
            }
            Err(e) => {
                last = format!("{e:#}");
                false
            }
        });
        (cleaned, last)
    }

    /// Runs the CLI with its own HOME against the node.
    pub fn cli(&self, api: &Api, home: &Path, args: &[&str]) -> Output {
        self.cli_command(api, home, args).output().expect("run the fragment CLI")
    }

    /// `cli` with variables of its own (a token, a secret's value), which
    /// never go on its command line.
    pub fn cli_with_env(&self, api: &Api, home: &Path, args: &[&str], vars: &[(&str, &str)]) -> Output {
        let mut c = self.cli_command(api, home, args);
        c.envs(vars.iter().copied());
        c.output().expect("run the fragment CLI")
    }

    /// The CLI as a lane spawns it itself (a watcher, a piped input): its
    /// config under the HOME the lane sets, on every system.
    pub fn bare_cli(&self) -> Command {
        let mut c = Command::new(&self.cli);
        // a Linux runner's XDG_CONFIG_HOME would put every lane's key in one place
        c.env_remove("XDG_CONFIG_HOME");
        c
    }

    /// `cli` as an agent's computer whose disk has `room` bytes runs it:
    /// its HOME and its temporary folder in `home`, and no file it writes
    /// may grow past `room` (the kernel's `RLIMIT_FSIZE`, the write
    /// refused: `with_room`).
    pub fn cli_in_room(&self, api: &Api, home: &Path, room: u64, args: &[&str]) -> Output {
        let mut c = self.cli_command(api, home, args);
        let tmp = home.join("tmp");
        std::fs::create_dir_all(&tmp).expect("a computer's temporary folder");
        c.env("TMPDIR", &tmp);
        with_room(&mut c, room);
        c.output().expect("run the fragment CLI")
    }

    fn cli_command(&self, api: &Api, home: &Path, args: &[&str]) -> Command {
        let mut c = self.bare_cli();
        c.args(args).env("HOME", home).env("FRAGMENT_HOST", &api.base).env_remove("FRAGMENT_OUTPUT");
        c
    }

    /// `fragment login` in `home`, with a person approving its key in a
    /// browser: the CLI's pending login, a sign-in through the WorkOS fake,
    /// the approval, then the CLI's login finishing.
    /// A login that fails is a FAIL of its own, so the lane's checks that
    /// fail after it have their cause printed first.
    pub fn login(&mut self, api: &Api, home: &Path) -> Output {
        let args = ["login", "--no-wait", "--json"];
        let pending = self.cli(api, home, &args);
        if let Err(e) = cli_data(&args, &pending).and_then(|p| approve_login(api, &p)) {
            // `fragment login` would wait ten minutes for an approval that is not coming
            self.fail("fragment login: a person approves its key in a browser", format!("{e:#}"));
            return pending;
        }
        let out = self.cli(api, home, &["login", "--no-browser"]);
        if !out.status.success() {
            self.fail("fragment login", String::from_utf8_lossy(&out.stderr).to_string());
        }
        out
    }

    /// The `data` of a `--json` CLI answer.
    pub fn cli_json(&self, api: &Api, home: &Path, args: &[&str]) -> Result<Value> {
        cli_data(args, &self.cli(api, home, args))
    }

    /// The key a CLI home logged in with (its config file, per platform).
    pub fn cli_keys(&self, home: &Path) -> Option<Keys> {
        ["Library/Application Support/fragment/config.json", ".config/fragment/config.json"]
            .iter()
            .find_map(|p| std::fs::read_to_string(home.join(p)).ok())
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v["secret_key"].as_str().and_then(Keys::from_secret_hex))
    }

    /// A fresh directory in this run's scratch.
    pub fn dir(&self, name: &str) -> PathBuf {
        let d = self.scratch.join(name);
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("scratch dir");
        d
    }
}

/// `c` runs as on a disk of `room` bytes: no file it writes grows past
/// them (`RLIMIT_FSIZE`), a write past them refused (`EFBIG`, `SIGXFSZ`
/// ignored), as a full disk refuses one.
pub fn with_room(c: &mut Command, room: u64) {
    use std::os::unix::process::CommandExt;
    // SAFETY: between fork and exec, two async-signal-safe calls, no allocation
    unsafe {
        c.pre_exec(move || {
            let limit = libc::rlimit { rlim_cur: room as libc::rlim_t, rlim_max: room as libc::rlim_t };
            if libc::setrlimit(libc::RLIMIT_FSIZE, &limit) != 0 || libc::signal(libc::SIGXFSZ, libc::SIG_IGN) == libc::SIG_ERR {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// The `data` of a `--json` CLI answer (`args`, its command, for errors).
pub fn cli_data(args: &[&str], out: &Output) -> Result<Value> {
    let v: Value = serde_json::from_slice(&out.stdout)
        .with_context(|| format!("fragment {args:?}: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))?;
    if v["ok"] != true {
        bail!("fragment {args:?}: {v}");
    }
    Ok(v["data"].clone())
}

/// The lines a node's Workers logged as JSON, read from its log
/// (`Suite::node_log`), each past what the node puts before it: the
/// `[<worker>] ` of a node of several Workers (the cell and the admin, in
/// one `wrangler dev`), or celld's own log line (`<time>  INFO
/// cell_console: `, then `ERROR ` or `WARN ` for a `console.error` or a
/// `console.warn`); any other line passed over.
pub fn logged_json(log: &str) -> Vec<Value> {
    fn celld(l: &str) -> Option<&str> {
        let (head, line) = l.split_once(" cell_console: ")?;
        head.ends_with(" INFO").then(|| line.strip_prefix("ERROR ").or_else(|| line.strip_prefix("WARN ")).unwrap_or(line))
    }
    let worker = |name: &str| !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    log.lines()
        .map(str::trim)
        .map(|l| match l.strip_prefix('[').and_then(|r| r.split_once("] ")) {
            Some((name, line)) if worker(name) => line,
            _ => celld(l).unwrap_or(l),
        })
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .collect()
}

/// Whom `Suite::login` signs in as for a CLI key (its npub): the same
/// person again when a lane signs in with it.
pub fn cli_email(npub: &str) -> Result<String> {
    Ok(format!("cli-{}@e2e.test", npub.get(5..17).context("an npub is longer than 17 characters")?))
}

/// A person signs in through the WorkOS fake and types the code a pending
/// `fragment login` printed, at the page it names (a key already added has
/// nothing pending).
fn approve_login(api: &Api, pending: &Value) -> Result<()> {
    if pending["pending"] != true {
        return Ok(());
    }
    let npub = pending["npub"].as_str().context("a pending login names its key")?;
    let code = pending["code"].as_str().context("a pending login answers its code")?;
    anyhow::ensure!(pending["url"] == format!("{}/cli", api.base), "a pending login names the platform's /cli, plain: {pending}");
    let session = api.sign_in(&cli_email(npub)?)?;
    approve_code(api, &session, code)
}

fn approve_code(api: &Api, session: &str, code: &str) -> Result<()> {
    let typed = api.type_code(session, code)?;
    anyhow::ensure!(typed.status == 200, "typing the code: {typed}");
    let added = api.add_code(session, code)?;
    anyhow::ensure!(added.status == 200, "adding its key: {added}");
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|s| s == "scenario") {
        return hosted::scenario::run(&args[1..]);
    }
    if let [op, target, dir, driver] = args.as_slice() {
        if op == "scenario-once" && matches!(target.as_str(), "box" | "local") {
            return local(Some(vec![]), vec![], LocalRun { rehearse: None, shard: None, scenario: Some((target, dir, driver)) });
        }
    }
    let args = hosted::parse(&args)?;
    match args.hosted {
        // a wrangler node's (xtask builds no image for a run on celld)
        None if args.containers => {
            let (computers, doors) = node_classes(&hosted::plan_local(args.only, args.except, args.shard, local_rung(None, args.rehearse)));
            for (runs, class) in [(computers, devstack::COMPUTER_CLASS), (doors, devstack::DOOR_CLASS)] {
                if runs {
                    println!("{class}");
                }
            }
            Ok(())
        }
        None => local(args.only, args.except, LocalRun { rehearse: args.rehearse, shard: args.shard, scenario: None }),
        Some(hosted) => hosted::run(args.only, args.except, hosted),
    }
}

/// The CLI the lanes drive (`FRAGMENT_BIN`, else the release build).
fn cli_binary() -> Result<PathBuf> {
    let cli = std::env::var_os("FRAGMENT_BIN").map(PathBuf::from).unwrap_or_else(|| devstack::repo_root().join("target/release/fragment"));
    if !cli.is_file() {
        bail!("no CLI at {} (cargo build --release -p fragment-cli, or set FRAGMENT_BIN)", cli.display());
    }
    Ok(cli)
}

/// A run's name: distinguishes its fragments from any earlier state, and
/// (hosted) names the run its sweep removes; its scratch is
/// `target/e2e/<run>`. Its clock and a random nonce, so runs started in the
/// same second still have names of their own.
fn run_name() -> String {
    let nonce = u16::from_str_radix(&devstack::random_hex(2), 16).expect("two random bytes are a u16");
    hosted::sweep::run_id(api::now_s(), nonce)
}

/// Makes a run's scratch, `dir`: never one another run has made (an id
/// they share is refused, never trampled).
fn make_scratch(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir.parent().expect("a run's scratch is in target/e2e"))?;
    std::fs::create_dir(dir).with_context(|| format!("{}: this run's scratch, made by another run first", dir.display()))
}

/// The node's secrets by `FRAGMENT_E2E_SECRETS`, and whether OpenBao holds
/// them: on wrangler, `store`, its local Secrets Store, as a deploy binds
/// the account's; on celld, its node's secrets backend: `openbao` (the
/// default, as a self-hosted deployment's: docs/self-host.md, seam 12), or
/// `vars`, a file of their values. Either way the cell reads them through
/// its Secrets Store bindings.
fn secrets_of(celld: bool, var: Option<&str>) -> Result<(devstack::Secrets, bool)> {
    match (celld, var) {
        (false, None | Some("store")) => Ok((devstack::Secrets::Store, false)),
        (false, Some(other @ ("vars" | "openbao"))) => bail!("FRAGMENT_E2E_SECRETS={other} is celld's backend: wrangler reads its own Secrets Store (drop it, or add FRAGMENT_E2E_RUNTIME=celld)"),
        (true, Some("store")) => bail!("FRAGMENT_E2E_SECRETS=store is wrangler's: celld reads its node's backend, openbao or vars"),
        (true, Some("vars")) => Ok((devstack::Secrets::Vars, false)),
        (true, None | Some("openbao")) => Ok((devstack::Secrets::Vars, true)),
        (_, Some(other)) => bail!("FRAGMENT_E2E_SECRETS is store, vars or openbao, not {other:?}"),
    }
}

/// A local run's settings beside its sections (hosted.rs `Args`).
struct LocalRun<'a> {
    scenario: Option<(&'a str, &'a str, &'a str)>,
    /// A rehearsal of the hosted lane, lending at most this many paid calls.
    rehearse: Option<u64>,
    shard: Option<u32>,
}

/// The local run: a fresh `wrangler dev` node and the fakes. A rehearsal
/// (`rehearse`: the paid calls it may lend) keeps the hosted lane's rules
/// on it: the node shaped as a branch deployment (its levers scoped as a
/// preview's), people signed in through the levers, git moved through the
/// API, the fakes hidden from the lanes, and each section run or skipped by
/// what it needs, as on a preview; it ends with the sweep. A shard runs the
/// sections the table gives it, in the lanes' order.
fn local(only: Option<Vec<String>>, except: Vec<String>, settings: LocalRun<'_>) -> Result<()> {
    let LocalRun { rehearse, shard, scenario } = settings;
    let root = devstack::repo_root();
    let cli = cli_binary()?;
    let tools = devstack::Tools::locate()?;
    let org_key = fake::generate_org_key_pem();
    let run = run_name();
    let scratch = scenario.map_or_else(|| root.join("target/e2e"), |(_, dir, _)| PathBuf::from(dir)).join(&run);
    make_scratch(&scratch)?;
    // the node's git: the fake in this process, or macrofiche started for
    // the run on its scratch (docs/self-host.md, seam 5)
    let choice = store::Choice::from_env()?;
    if choice == store::Choice::Macrofiche && rehearse.is_some() {
        bail!("a rehearsal keeps a preview's rules, its git hidden from the lanes: drop {}=macrofiche", store::CODESTORE_VAR);
    }
    let (fake, store, macrofiche) = match choice {
        store::Choice::Fake => (Some(CodeStorage::start(fake::Options { org: ORG.into(), org_key_pem: Some(org_key.clone()), ..Default::default() })?), None, None),
        store::Choice::Macrofiche => {
            let bin = devstack::codestore::macrofiche_bin()?;
            let opts = devstack::codestore::MacroficheOptions { dir: scratch.join("macrofiche"), port: devstack::free_port()?, org: ORG.into(), key_pem: org_key.clone(), log_dir: scratch.clone() };
            let (m, took) = devstack::codestore::Macrofiche::start(&bin, &opts)?;
            println!("code store: macrofiche {} at {} (ready in {took:.1?}; its log {})", bin.display(), m.url, m.log.display());
            let store = store::External::new(&m.url, ORG, &org_key, "macrofiche".into())?;
            (None, Some(store), Some(m))
        }
    };
    // the runtime: wrangler dev's workerd, or celld (docs/self-host.md, seam 1)
    let celld = match std::env::var("FRAGMENT_E2E_RUNTIME").as_deref() {
        Err(_) | Ok("wrangler") => None,
        Ok("celld") if rehearse.is_some() => bail!("a rehearsal keeps a preview's rules on wrangler dev: drop FRAGMENT_E2E_RUNTIME=celld"),
        Ok("celld") => Some(devstack::celld::CelldTools::locate()?),
        Ok(other) => bail!("FRAGMENT_E2E_RUNTIME is wrangler or celld, not {other}"),
    };
    // On celld, the project is staged in RAM, and with it the node's state
    // (devstack::shm): on the home disk, another job's writes stalled every
    // SQLite call of the node until it fenced itself (FIN-728). The run's
    // logs stay in its scratch, on disk.
    if let Some((target, _, _)) = scenario {
        anyhow::ensure!((target == "box") == celld.is_some(), "scenario runtime mismatch");
    }
    let ram = match &celld {
        Some(_) if scenario.is_some() => None, // the disposable guest owns its own disk
        Some(_) => Some(devstack::shm::RunDir::claim(&devstack::shm::root(), &run, devstack::shm::ROOM_BYTES, RAM_RUNS)?),
        None => None,
    };
    if let Some(ram) = &ram {
        // where this run's scratch is, should a later run sweep this one's
        // RAM (`keep_gone_runs_logs`)
        std::fs::write(ram.path().join(SCRATCH_NOTE), scratch.display().to_string()).with_context(|| format!("note the scratch in {}", ram.path().display()))?;
        // celld bundles the project's bare imports (`@cloudflare/sandbox`)
        // from the repo's node_modules, which esbuild looks for above the
        // project: staged outside the repo, the run's directory links it
        // (a link its removal takes, never what it links to)
        let modules = root.join("node_modules");
        std::os::unix::fs::symlink(&modules, ram.path().join("node_modules")).with_context(|| format!("link {} into {}", modules.display(), ram.path().display()))?;
    }
    let state = ram.as_ref().map_or(scratch.as_path(), |r| r.path()).to_path_buf();
    let cell = state.join("cell");
    // Ctrl-C (or SIGTERM, SIGHUP) mid-run: the node runs in a process group
    // of its own, which the terminal's signal does not reach, so the run
    // kills it and all else it started (the Chromes: `on_termination`),
    // then removes the containers it left (on celld's krun engine, its VMs)
    // and its state in RAM, keeping OpenBao's logs in its scratch. Installed
    // before the project is staged, which can wait on a build.
    let leftovers = cell.clone();
    let engine = celld.as_ref().map(|c| c.engine.clone());
    let in_ram = ram.as_ref().map(devstack::shm::RunDir::remover);
    let (logs_from, logs_to) = (state.clone(), scratch.clone());
    devstack::signals::on_termination(move |signal| {
        println!("\nsignal {signal}: the run stopped its node and browsers, and removes its containers and images");
        match remove_leftovers(&leftovers, engine.as_ref()) {
            Ok((containers, images)) => println!("      (removed {containers} containers and {images} images of this run)"),
            Err(e) => println!("      could not remove this run's containers or images: {e:#}"),
        }
        if let Some(in_ram) = &in_ram {
            keep_openbao_logs(&logs_from, &logs_to);
            match in_ram.remove() {
                Ok(()) => println!("      (removed the run's state from RAM)"),
                Err(e) => println!("      could not remove the run's state from RAM (the next run removes it): {e:#}"),
            }
        }
    })?;
    let project = devstack::stage_project(&cell)?;
    if only.as_ref().is_some_and(|o| o.iter().any(|n| n == lanes::hermes::SECTION)) {
        lanes::hermes::stage_images(&project)?;
    }
    let test_secret = devstack::random_hex(32);
    if let Some(c) = &celld {
        println!("runtime: celld dev ({}), its computers' engine {}", c.celld.display(), c.engine.value());
    }
    // the cell's secrets: wrangler's store, or celld's node's backend, a
    // file of their values or OpenBao (celld's default)
    let (secrets, with_openbao) = secrets_of(celld.is_some(), std::env::var("FRAGMENT_E2E_SECRETS").ok().as_deref())?;
    // in the run's RAM on celld, beside the node's state: on disk, another
    // job's writes held a secret's read past its deadline
    let openbao = with_openbao.then(|| openbao(&state, &scratch)).transpose()?;
    // until the suite holds OpenBao (its drop keeps them), its logs are
    // kept should what starts next fail
    let logs = KeepOpenBaoLogs { state: state.clone(), scratch: scratch.clone(), armed: openbao.is_some() };
    // a local run's people sign in through the WorkOS fake, and pay the fake
    // model; a rehearsal's, through the levers, lent paid calls as on a preview
    let rung = local_rung(celld.as_ref(), rehearse);
    let shared = match rehearse {
        None => api::Run::new(test_secret.clone(), 0),
        Some(paid_calls) => api::Run::signing_in_by_levers(test_secret.clone(), paid_calls),
    };
    // the containers its node runs, by what its sections use; a celld
    // node keeps its computers' class, which its engine runs or not
    // (docs/self-host.md, seam 2)
    let (computers, node_doors) = node_classes(&hosted::plan_local(only.clone(), except.clone(), shard, rung));
    let node_computers = computers || celld.is_some();
    let hidden = rehearse.is_some();
    let openrouter = fragment_fakes::openrouter::OpenRouter::start()?;
    let listener = devstack::hold_port(0)?;
    let mut s = Suite {
        only,
        except,
        shard,
        rung,
        hosted_rules: rehearse.is_some(),
        preview: None,
        upgrade_from: None,
        plan: None,
        shared,
        owners: RefCell::new(BTreeMap::new()),
        asked: vec![],
        passed: 0,
        failed: vec![],
        skipped: vec![],
        ran: vec![],
        declared: vec![],
        recovery_due: false,
        lost: None,
        cron: None,
        chrome: browser::Shared::new(&scratch),
        tools: Some(tools),
        celld,
        openbao,
        node: None,
        port: listener.local_addr()?.port(),
        listener: Some(listener),
        run,
        fake: match fake {
            Some(fake) => Fake::of(hidden, "code.storage", fake),
            None => Fake::absent("code.storage"),
        },
        store,
        macrofiche,
        ai: Fake::of(hidden, "Workers AI", fragment_fakes::workers_ai::WorkersAi::start(0)?),
        push: Fake::of(hidden, "push service", fragment_fakes::push::PushService::start()?),
        mail: Fake::of(hidden, "mail", fragment_fakes::mail::Mailer::start(0, false)?),
        stripe: Fake::of(hidden, "Stripe", fragment_fakes::stripe::Stripe::start(0, STRIPE_KEY)?),
        observability: Fake::of(hidden, "Workers Observability", fragment_fakes::observability::Observability::start(OBSERVABILITY_ACCOUNT, OBSERVABILITY_KEY)?),
        private_home: None,
        org_key,
        host_secret: devstack::random_hex(32),
        test_secret,
        workos: Fake::of(hidden, "WorkOS", fragment_fakes::workos::WorkOs::start(WORKOS_CLIENT, WORKOS_KEY)?),
        upstream: Fake::of(hidden, "upstream", fragment_fakes::upstream::Upstream::start_with(vec![(SWAP_ROUTER_HOST.into(), openrouter.handler())])?),
        openrouter: Fake::of(hidden, "OpenRouter", openrouter),
        operator: Keys::generate(),
        mover: Keys::generate(),
        wiper: Some(Keys::generate()),
        cli,
        scratch,
        project,
        ram,
        shape: Shape::Plain,
        door_url: None,
        embedder: None,
        secrets,
        containers_removed: false,
        node_computers,
        node_doors,
    };
    if let Some((target, dir, driver)) = scenario {
        let mark = devstack::built::release(&s.project.join("build"))?;
        let source = mark.made_from.context("use a commit-pinned release for a disposable node")?;
        anyhow::ensure!(source.len() == 40 && source.bytes().all(|b| b.is_ascii_hexdigit()) && std::env::var("FRAGMENT_SCENARIO_SOURCE")? == source, "the selected build changed");
        let release = &source[..12];
        let api = s.start_release(true, Some(release.into()))?;
        let result = hosted::scenario::once(&s, &api, target, Path::new(dir), Path::new(driver), &source);
        s.stop()?;
        s.remove_containers()?;
        return result;
    }
    // the suite holds OpenBao now, and keeps its logs as it ends
    let mut logs = logs;
    logs.armed = false;
    if let Some(k) = s.shard {
        println!("shard {k}/{}: {}", lanes::SHARDS.len(), lanes::SHARDS[k as usize - 1].join(", "));
    }
    // the operator's private home, before the node that lists it (not a
    // rehearsal's: a preview lists none of the suite's)
    if !hidden {
        s.private_home = Some(lanes::PrivateHome::start(&s.scratch)?);
    }
    let t0 = Instant::now();
    s.start(true)?;
    // wrangler builds the computer images as it boots: built ahead (xtask's
    // build), every step is a cache hit, and the boot takes seconds
    let log = s.node.as_ref().map(|n| std::fs::read_to_string(&n.log).unwrap_or_default()).unwrap_or_default();
    let cached = log.lines().filter(|l| l.starts_with('#') && l.ends_with(" CACHED")).count();
    println!("the node is ready in {:.1?} (its image builds: {cached} steps cached)", t0.elapsed());
    lanes::run(&mut s);
    if rehearse.is_some() {
        lanes::run_one(&mut s, |s, _| {
            hosted::rehearse_sweep(s);
            Ok(())
        });
    }
    finish(&mut s)
}

/// Removes what a run's nodes left on `project`. A wrangler node's: their
/// containers and sidecars, then the images they built, labeled for it
/// (devstack::containers `remove_images`), so a run's images go with it:
/// each run is a project of its own, whose images no later run uses. A
/// celld node's: the VMs it left on its krun `engine` (a node's own stop
/// reaps them; one killed outright did not), and no image: it built them
/// in that engine (docs/self-host.md, seam 2), under names by their
/// content that the next run builds again, so Docker is never asked.
/// Answers how many containers and images.
fn remove_leftovers(project: &Path, engine: Option<&devstack::celld::Engine>) -> Result<(u32, u32)> {
    if let Some(engine) = engine {
        return Ok((engine.remove(project)?, 0));
    }
    let containers = devstack::containers::remove(project)?.containers;
    Ok((containers, devstack::containers::remove_images(project)?))
}

/// Where a local run runs (its node's, as `local` starts it, celld's
/// `celld`): wrangler's, or celld's, with the fakes; a rehearsal's, shaped
/// as a branch deployment's (`rehearse`: the paid calls it may lend).
fn local_rung(celld: Option<&devstack::celld::CelldTools>, rehearse: Option<u64>) -> needs::Rung {
    match (rehearse, celld) {
        (None, Some(c)) => needs::Rung::Celld { computers: c.engine.computers() },
        (None, None) => needs::Rung::Local,
        // its computers answer through the scripted model: no real agent
        (Some(paid_calls), _) => {
            needs::Rung::Hosted(needs::Offers { levers: true, computers: true, disks: false, doors: false, models: paid_calls > 0, chrome: browser::chrome().is_some(), real_agent: false, operator: true })
        }
    }
}

/// Whether what a section names gives a local node its computers' class:
/// computers, or this machine's Docker.
fn uses_computers(needs: &[Need]) -> bool {
    needs.iter().any(|n| matches!(n, Need::Computers | Need::LocalDocker))
}

/// The container classes a local node runs, by its run's plan: computers
/// (`devstack::COMPUTER_CLASS`) when a section it runs needs or uses
/// computers or this machine's Docker, and SimpleX doors (`DOOR_CLASS`)
/// when one needs doors. With none, the node's config names no container,
/// so its boot builds no image.
fn node_classes(planned: &[Planned]) -> (bool, bool) {
    let computers = planned.iter().any(|p| p.skip.is_none() && (uses_computers(&p.needs) || uses_computers(&p.uses)));
    (computers, Need::Doors.used_by(planned))
}

/// The run's OpenBao (docs/self-host.md, seam 12): the pinned binary, its
/// state in the run's scratch, on a free loopback port, every request in
/// its audit log (read at the run's end: `openbao_reads`).
fn openbao(state: &Path, scratch: &Path) -> Result<devstack::openbao::OpenBao> {
    let bin = devstack::openbao::locate(&devstack::repo_root().join(devstack::TOOLS_DIR))?;
    let opts = devstack::openbao::Options { dir: state.join("openbao"), port: devstack::free_port()?, audit: true };
    let (bao, took) = match devstack::openbao::OpenBao::start(&bin, opts) {
        Ok(started) => started,
        Err(e) => {
            // its log goes with the run's RAM: kept in the scratch first
            keep_openbao_logs(state, scratch);
            return Err(anyhow!(e).context(format!("OpenBao did not start (its logs, kept: {})", scratch.join("openbao").display())));
        }
    };
    println!("secrets: OpenBao {} at {} (ready in {took:.1?}; every secret read by the celld node)", devstack::openbao::OPENBAO_VERSION, bao.target().addr);
    Ok(bao)
}

/// A celld run's RAM directories (devstack::shm): named by run ids, and a
/// gone run's OpenBao logs kept before its directory goes.
const RAM_RUNS: devstack::shm::Runs = devstack::shm::Runs { is_run: hosted::sweep::is_run, before_removing: keep_gone_runs_logs };

/// In a run's RAM directory: the path of its scratch, on disk.
const SCRATCH_NOTE: &str = "scratch";

/// A run killed outright kept nothing of its RAM: before a later run's
/// sweep removes it, its OpenBao logs go to its scratch (`SCRATCH_NOTE`),
/// as its own end would have put them.
fn keep_gone_runs_logs(dir: &Path) {
    let Ok(scratch) = std::fs::read_to_string(dir.join(SCRATCH_NOTE)) else { return };
    let scratch = PathBuf::from(scratch);
    if scratch.is_dir() {
        keep_openbao_logs(dir, &scratch);
    }
}

/// OpenBao's own log and its audit log, copied from `state` (the run's RAM)
/// into `scratch` (`openbao/`), kept for a look after its RAM is removed.
/// Copied, not written there: OpenBao answers a request only once its audit
/// log has it, and a log on the busy disk would hold every secret's read.
/// Nothing to copy when `state` is the scratch (a wrangler run's).
fn keep_openbao_logs(state: &Path, scratch: &Path) {
    if state == scratch {
        return;
    }
    let (from, to) = (state.join("openbao"), scratch.join("openbao"));
    for name in ["openbao.log", "audit.log"] {
        if !from.join(name).is_file() {
            continue;
        }
        if let Err(e) = std::fs::create_dir_all(&to).and_then(|()| std::fs::copy(from.join(name), to.join(name))) {
            println!("      could not keep OpenBao's {name} in {}: {e}", to.display());
        }
    }
}

/// OpenBao's logs kept (`keep_openbao_logs`) when this drops armed: a
/// run's setup failing between OpenBao's start and the suite that holds it.
struct KeepOpenBaoLogs {
    state: PathBuf,
    scratch: PathBuf,
    armed: bool,
}

impl Drop for KeepOpenBaoLogs {
    fn drop(&mut self) {
        if self.armed {
            keep_openbao_logs(&self.state, &self.scratch);
        }
    }
}

/// What the run asked of OpenBao, from its audit log: the cell's reads of
/// the secrets, and the log's size.
fn openbao_reads(s: &Suite) {
    let Some(bao) = &s.openbao else { return };
    match devstack::openbao::audited(bao.layout()) {
        Ok(a) => println!("      (OpenBao: {} reads of the secrets by the cell's token, {} requests in all, {} KiB of audit log)", a.cell_reads, a.requests, a.bytes / 1024),
        Err(e) => println!("      (OpenBao's audit log: {e})"),
    }
}

/// A run's end: a name `--only` or `--except` gave that no section has
/// fails it; the node stops; the counts, each FAIL, and (hosted) what the
/// run spent are printed. Non-zero when any check failed, the scratch kept.
fn finish(s: &mut Suite) -> Result<()> {
    for (flag, name) in s.only.clone().unwrap_or_default().into_iter().map(|n| ("--only", n)).chain(s.except.clone().into_iter().map(|n| ("--except", n))) {
        if !s.asked.contains(&name) {
            s.fail(&format!("{flag} {name}"), "no section has that name");
        }
    }
    // what the run's people spent, from their ledgers, while they answer
    if s.hosted() {
        hosted::spent(s);
    }
    if s.node.is_some() {
        let t0 = Instant::now();
        if let Err(e) = s.stop() {
            s.fail("the node stops at the end of the run", format!("{e:#}"));
        }
        println!("      (the node stopped in {:.1?})", t0.elapsed());
    }
    // its computers' containers and their sidecars, whatever left them
    // (wrangler's teardown removes the containers alone; a crash, neither)
    let t0 = Instant::now();
    match s.remove_containers() {
        Ok(Some((containers, images))) => println!("      (removed {containers} containers and {images} images of this run in {:.1?})", t0.elapsed()),
        Ok(None) => {}
        Err(e) => s.fail("the run removes the containers its nodes left and the images they built", format!("{e:#}")),
    }
    let t0 = Instant::now();
    s.chrome.close();
    println!("      (Chrome closed in {:.1?})", t0.elapsed());
    openbao_reads(s);
    if let Some(mut bao) = s.openbao.take() {
        if let Err(e) = bao.down() {
            s.fail("OpenBao stops at the end of the run", format!("{e:#}"));
        }
    }
    // the node's git, when macrofiche held it: alive through the whole
    // run, then stopped as an operator stops it
    if let Some(mut m) = s.macrofiche.take() {
        match m.exited() {
            Some(status) => s.fail("macrofiche runs through the whole run", format!("it exited ({status}); its log, {}", m.log.display())),
            None => {
                if let Err(e) = m.stop() {
                    s.fail("macrofiche stops at the end of the run", format!("{e:#}"));
                }
            }
        }
    }
    // on celld, the node's state and OpenBao's, in RAM: gone with the run,
    // once both are stopped, and before an exit that runs no drop (OpenBao's
    // logs kept in the scratch, with the run's own)
    if let Some(ram) = s.ram.take() {
        keep_openbao_logs(ram.path(), &s.scratch);
        let t0 = Instant::now();
        match ram.remove() {
            Ok(()) => println!("      (the run's state removed from RAM in {:.1?})", t0.elapsed()),
            Err(e) => s.fail("the run removes its state from RAM", format!("{e:#}")),
        }
    }
    let skipped = match s.hosted() || s.on_celld() || s.store.is_some() {
        true => "skipped (each says why)",
        false => "skipped (the hosted lane's)",
    };
    println!("\n{} passed, {} failed, {} {skipped}", s.passed, s.failed.len(), s.skipped.len());
    if !s.failed.is_empty() {
        for f in &s.failed {
            println!("  FAIL {f}");
        }
        match s.hosted() {
            true => println!("kept for a look: {}", s.scratch.display()),
            false => println!("kept for a look: {} (each node boot's log is node-<port>-<boot>.log there)", s.scratch.display()),
        }
        std::process::exit(1);
    }
    if std::env::var_os("FRAGMENT_E2E_KEEP").is_some() {
        println!("kept: {}", s.scratch.display());
    } else if let Err(e) = std::fs::remove_dir_all(&s.scratch) {
        println!("could not remove {}: {e}", s.scratch.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    /// Goal: a local run's node runs the container classes its sections
    /// use, and no other, so its boot builds no image a run never uses.
    /// Valid: the whole run and CI's first three shards run computers and
    /// no door, its last two (lanes/mod.rs SHARDS) neither; a run naming the door's
    /// lane runs doors; a section that only uses computers where the run
    /// has them (admin's pin) runs them too; sections that make none run
    /// neither (no container, no image). Method: the lanes' own plan.
    #[test]
    fn a_local_node_runs_only_the_containers_its_sections_use() {
        let classes = |only: Option<&[&str]>, except: &[&str], shard: Option<u32>| {
            let only = only.map(|o| o.iter().map(|n| n.to_string()).collect());
            super::node_classes(&crate::hosted::plan_local(only, except.iter().map(|n| n.to_string()).collect(), shard, crate::needs::Rung::Local))
        };
        assert_eq!(classes(None, &[], None), (true, false), "the whole run");
        for k in 1..=crate::lanes::SHARDS.len() as u32 {
            assert_eq!(classes(None, &[], Some(k)), (k <= 3, false), "shard {k}: only the first three make computers");
        }
        assert_eq!(classes(Some(&["simplex-door"]), &[], None), (false, true));
        assert_eq!(classes(Some(&["computers", "simplex-door"]), &[], None), (true, true));
        assert_eq!(classes(Some(&["admin"]), &[], None), (true, false), "admin uses computers where the run makes them");
        for (section, uses) in [("migrations", "its people's computer's schema"), ("restart", "an own key's computer")] {
            assert_eq!(classes(Some(&[section]), &[], None), (true, false), "{section} uses computers: {uses}");
        }
        assert_eq!(classes(Some(&["auth", "create", "keys"]), &[], None), (false, false));
        // a wipe finishes on a node with no computers' class (FIN-661)
        assert_eq!(classes(Some(&["billing", "governance", "move"]), &[], None), (false, false), "their wipes need no computer");
        assert_eq!(classes(Some(&["chat"]), &[], None), (true, false), "this machine's Docker");
    }

    /// Goal: each node's models are a deployment's, as the cell reads them,
    /// the plain node's listing three routes and its third on its own name.
    /// Method: the cell's own parse of each, the fake on a loopback port.
    #[test]
    fn the_nodes_models_are_a_deployments() {
        use fragment_core::models::Models;
        let book = fragment_core::price::PriceBook::defaults();
        let plain = Models::parse(Some(&super::plain_models().to_string()), &book, false).expect("the plain node's");
        assert_eq!(plain.ids_by_name().choices.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["cheap", "medium", super::THIRD_ROUTE]);
        assert!(plain.route_named(super::THIRD_ROUTE).is_some());
        Models::parse(Some(&super::repinned_models().to_string()), &book, false).expect("the repinned node's");
        for models in [super::private_tier_models("http://127.0.0.1:1"), super::private_tier_open_ears_models("http://127.0.0.1:1")] {
            Models::parse(Some(&models.to_string()), &book, true).expect("the private tier's");
        }
    }

    /// Goal: a Worker's JSON line is read from a node's log whether the
    /// node runs one Worker (the line alone) or several (`[<worker>] `
    /// before it, as wrangler writes it), and nothing else is read as one.
    /// Method: a log of each kind of line, as written 2026-11-20.
    #[test]
    fn a_workers_json_lines_are_read_past_its_name() {
        let log = "[fragment] {\"egress\":\"swap\",\"status\":200}\n{\"egress\":\"api\"}\n[fragment--admin] {\"n\":1}\n[wrangler:info] Ready on http://127.0.0.1:1\n[1,2] not a line of ours\n[Bad Name] {\"n\":2}\n  [fragment] {\"n\":3}  \n";
        let read = super::logged_json(log);
        assert_eq!(read, [serde_json::json!({ "egress": "swap", "status": 200 }), serde_json::json!({ "egress": "api" }), serde_json::json!({ "n": 1 }), serde_json::json!({ "n": 3 })]);
    }

    /// Goal: on celld (`FRAGMENT_E2E_RUNTIME=celld`) a Worker's JSON line
    /// is read past celld's own log line, whichever console call wrote it,
    /// and celld's other lines are not read as one.
    /// Method: lines as `celld dev` wrote them on 2026-11-24 (its
    /// `console.error` and `console.warn` with their level before the line).
    #[test]
    fn a_workers_json_lines_are_read_past_celld_s_log_line() {
        let log = "2026-11-24T21:41:57.320083Z  INFO cell_console: {\"egress\":\"swap\",\"grantsMs\":1,\"ownMs\":62}\n2026-11-24T21:41:57.4Z  INFO cell_console: ERROR {\"n\":1}\n2026-11-24T21:41:57.5Z  INFO cell_console: WARN {\"n\":2}\n2026-11-24T21:41:57.6Z  INFO celld::container_krun: {\"event\":\"bridge.boot\"} event=\"container_output\"\n2026-11-24T21:41:57.7Z  INFO cell_console: not json\n";
        let read = super::logged_json(log);
        assert_eq!(read, [serde_json::json!({ "egress": "swap", "grantsMs": 1, "ownMs": 62 }), serde_json::json!({ "n": 1 }), serde_json::json!({ "n": 2 })]);
    }
}
