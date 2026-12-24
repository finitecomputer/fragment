//! `cargo xtask deploy --config <file> [--branch <name>] [--pinned-only]`
//! and `cargo xtask teardown --config <file> --branch <name>`
//! (docs/cloudflare-v1.md, decisions 4 and 20).
//!
//! A deployment's configuration is a file outside the repo (JSONC, keys as
//! in `Deployment`), so anyone deploys their own without a fork. Its
//! secrets live in the account's Cloudflare Secrets Store (docs/secrets.md;
//! `cargo xtask secret` sets them), and the config names each by its store
//! name: the deploy reads no secret's value. It first lists the store
//! (read-only) and refuses, before anything is built or made, when a
//! secret the config names is not there; then it waits for every image
//! the config pins to be ready on Cloudflare's network (prepare.rs), and
//! refuses, having changed nothing, when one is not. From the config and the
//! checked-in config (`cell/wrangler.jsonc`) it renders the Worker's own
//! wrangler config under `target/deploy/<name>/`, the store secrets bound
//! by name (`secrets_store_secrets`), makes the bucket and queues it
//! names, and runs `wrangler deploy` (up to three times, again only when it
//! fails in a way it is safe to answer by running it again: `retryable`).
//! Only a branch's
//! test secret is still a Worker secret, uploaded from a file of mode 600
//! that is removed after.
//!
//! A branch deployment (`--branch b`) is a complete copy beside the others
//! in one account and zone: its Worker, Durable Objects, Workflow, queues
//! and bucket are named for it, its platform is `b.<zone>`, and its
//! fragments are `<name>--b.<zone>` (one wildcard DNS record
//! and certificate cover them all). Its repos are named `b--…` in the
//! code.storage org, so it never touches another deployment's.
//!
//! A deployment of its own names its hosts instead of a zone: the
//! platform's (`platform_host`) and the fragments' suffix
//! (`fragment_suffix`), each a zone's own name, so its routes are in two
//! zones (or one, named twice), each in its host's.

pub(crate) mod preview;

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use fragment_devstack as devstack;
use serde::Deserialize;
use serde_json::{json, Value};

/// A deployment's settings (its config file). Unknown keys are refused, so
/// a misspelt one never silently does nothing.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Deployment {
    /// The Cloudflare account it deploys to.
    account_id: String,
    /// A branch deployment's zone, which its routes are on: its platform is
    /// `<branch>.<zone>`. A deployment of its own names none (refused).
    zone: Option<String>,
    /// Opt in per registered connection. No own-key, login or production redirects.
    #[serde(default)]
    preview_oauth: Vec<String>,
    /// The platform's host and the fragments' suffix, for a deployment of
    /// its own (production: `fragment.club`, `fragment.boats`): each a
    /// zone's own name on the account (the same one, for one zone for
    /// both), and each route is in its host's zone.
    platform_host: Option<String>,
    fragment_suffix: Option<String>,
    /// A Cloudflare API token with DNS Edit on the zones, by path: with it,
    /// a deploy makes the proxied record its routes need when it is
    /// missing (xtask/src/dns.rs). Without it, they are made by hand. The
    /// deploying machine's own credential, which xtask itself uses: no
    /// Worker holds it, so it is no store secret.
    dns_token_file: Option<PathBuf>,
    /// The host secret's name in the account's Secrets Store: 32 random
    /// bytes or more (`cargo xtask secret gen`), which seal every value at
    /// rest. Rotated by name, never in place (docs/secrets.md).
    host_secret: String,
    /// The host secret before a rotation, by name: bound while values it
    /// sealed are resealed under `host_secret`.
    host_secret_previous: Option<String>,
    codestorage: CodeStorage,
    workos: WorkOs,
    /// Seats sold through Stripe (docs/billing.md). Without it, seats are
    /// comped by operators only.
    stripe: Option<StripeDeploy>,
    /// The name in the account's Secrets Store of a read-only key to its
    /// Workers Observability (Workers Logs), which the operators' glance
    /// reads (`GET /api/admin/glance`; docs/secrets.md). Without it, the
    /// glance shows the registry's numbers and says the logs' are not
    /// configured.
    observability_read: Option<String>,
    /// Its people's private homes (docs/api.md, "A private agent";
    /// FIN-622): whose home is where, and the key its operators' admin asks
    /// their doors with. Without it, no one has one.
    private_homes: Option<PrivateHomes>,
    /// Whether the Workers keep Cloudflare's own record of each request
    /// (its invocation log: the URL, the headers, a container's id) beside
    /// our own lines. Off unless asked: a preview asks, to debug its hosted
    /// runs; production keeps no record of what each person did.
    #[serde(default)]
    request_logs: bool,
    /// Who may grant credit, set plans, and wipe a
    /// person (npubs, or identities). The hosted e2e's `wipe` signs with an
    /// operator key among them, its file named on its command line
    /// (`--operator-key-file`), never here: the key is the runner's.
    #[serde(default)]
    operators: Vec<String>,
    /// Optional sign-in email allowlist (`FRAGMENT_ALLOWED_EMAILS`): when
    /// empty/absent (production), anyone with a verified email may sign in.
    /// When non-empty (e.g. team-only branch previews), only verified emails
    /// in this list — plus any guest emails an operator adds live in `/admin`
    /// — may sign in.
    #[serde(default)]
    allowed_emails: Vec<String>,
    /// The finite.computer move (docs/migrations.md; `FRAGMENT_MIGRATIONS_MOVER`, `FRAGMENT_MIGRATIONS_CUTOFF_MS`).
    /// Without it, none of its routes answer.
    migrations: Option<Migrations>,
    /// The AI Gateway the model route calls through (its id, named: never
    /// `default`, which makes one that logs). Without it, models are off.
    ai_gateway: Option<String>,
    /// Where the model route's names run (`FRAGMENT_MODELS`, less the keys;
    /// docs/computers.md, Models; decision 61): an object of the slots it
    /// names (`cheap`, `medium`, `fallback`: a tier's call is made on it
    /// once more when its own fails before answering, `vision`: a runtime's
    /// calls about an image), each `{"provider": "workers_ai", "model":
    /// <catalog id>}` or `{"provider": "openai", "base_url", "key": <its
    /// secret's name in the store>, "model", "body"?: <the API's own fields
    /// every call carries>}`. Each slot unnamed is on Workers AI as before
    /// (`fragment_core::models::Models::defaults`). A slot, provider, URL,
    /// model or body the cell would refuse is refused before a deploy, as
    /// is an OpenAI-compatible API without a key, and slots past a Workers
    /// variable's 5 KB.
    models: Option<Value>,
    /// A new person's plan: `guest` (the default), `seat`, or `seat_always_on`.
    default_plan: Option<String>,
    /// Where a person whose computer will not start gets help
    /// (`FRAGMENT_SUPPORT_URL`): an `https:` page or a `mailto:` address
    /// (`fragment_core::computer::support_url_ok`), linked from the shell.
    support_url: Option<String>,
    /// The deployment's public changelog fragment (`FRAGMENT_CHANGELOG_FRAGMENT`):
    /// either a fragment name on this deployment (`changelog--xxxx`) or an
    /// external `https://` URL (`fragment_core::notice::changelog_target_ok`).
    changelog_fragment: Option<String>,
    /// Whether its operators may run an agent on the platform
    /// (`FRAGMENT_PLATFORM_AGENTS=on`; cell/src/finite_agent.rs): its own
    /// runtime, which needs no computer. Off unless asked: the class and
    /// its module ship in every release, dark until a deployment turns it on.
    #[serde(default)]
    platform_agents: bool,
    /// One file a person may send, at most (`FRAGMENT_UPLOAD_MAX_BYTES`;
    /// default `fragment_proto::limits::UPLOAD_MAX_BYTES_DEFAULT`): the
    /// zone's request body limit on its Cloudflare plan, at most
    /// `BLOB_MAX_BYTES`. Clients read it from the platform.
    upload_max_bytes: Option<u64>,
    /// The local hosts an operator opens to jobs, push endpoints and
    /// subscriptions beside the public internet (`FRAGMENT_EGRESS_ALLOW`;
    /// `fragment_core::egress::Allow`): host names, one-level `*.` globs,
    /// IP addresses and networks, at most `egress::ALLOW_MAX`. An entry
    /// naming loopback, link-local, localhost or the platform's own hosts
    /// is refused before a deploy. Empty, the default: public only.
    #[serde(default)]
    egress_allow: Vec<String>,
    /// The address the platform's mail comes from (`FRAGMENT_MAIL_FROM`;
    /// cell/src/mail.rs), on a domain onboarded to Cloudflare Email
    /// Sending (`wrangler email sending enable <domain>`). Without it, the
    /// deployment sends no mail.
    mail_from: Option<String>,
    /// Apex domain routed via Cloudflare Email Routing catch-all to this
    /// Worker's `email()` handler (`FRAGMENT_INBOUND_EMAIL_DOMAIN`; FIN-1123).
    /// Production: `finite.place`; preview: `finite.build`.
    inbound_email_domain: Option<String>,
    /// Optional local-part prefix for preview branch routing on a shared
    /// inbound email domain (`FRAGMENT_INBOUND_EMAIL_PREFIX`, e.g. `p5.`).
    inbound_email_prefix: Option<String>,
    /// Computers (docs/computers.md): the images they run, and the one a
    /// new computer is pinned to. Without it, the deployment makes none.
    computers: Option<Computers>,
    /// SimpleX doors (cell/door.mjs, docs/computers.md "F"): the door's
    /// image. Without it, no door's container is deployed, and a door's
    /// object says this deployment runs none.
    #[serde(default)]
    doors: Option<Doors>,
    /// The connectors its people may link, and the exact endpoints a
    /// computer's relay carries for them (`FRAGMENT_CONNECTORS`;
    /// docs/computers.md, "Connector policy"). Without it, the cell's
    /// default (SimpleX and Telegram); `[]` turns every connector off.
    connectors: Option<Vec<fragment_core::connectors::Connector>>,
    /// The provider catalog a computer's swap offers (decisions 22 and 37;
    /// `fragment_core::catalog`): each row a connection, an operator key or
    /// an own key, with its hosts, placements, environment variables and
    /// (an operator key's) price, and an operator key's `key`: its name in
    /// the store.
    #[serde(default)]
    providers: Vec<Value>,
    /// The price book's version, informational (a ledger's status shows
    /// it): a ledger takes a key's price added or changed at its next call,
    /// whatever the version (#451).
    price_book_version: Option<u32>,
    /// A branch deployment's test levers (`FRAGMENT_TEST_SECRET`, docs/secrets.md):
    /// the file of a secret of 32 bytes or more, with which the hosted e2e
    /// signs its people in and pulls its levers there. Only a `--branch`
    /// deploy takes it: a deployment of its own (production) is refused.
    /// A file, not a store secret: the hosted e2e runner sends its value,
    /// and a store gives no value back.
    test_secret_file: Option<PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Computers {
    /// The image a new computer is pinned to (one of `images`).
    default_image: String,
    /// By name: each image built at every deploy (its Dockerfile and build
    /// context, relative to the repo: `images/hermes/Dockerfile`, `.`, as the
    /// Hermes image carries the CLI and builds from the repo root; and its
    /// build variables), or kept at a digest the account's registry holds
    /// (`{"image": …@sha256:…}`), as every image a CI deploy runs is
    /// (docs/computers.md, "Preview and production").
    images: BTreeMap<String, Image>,
    /// How long a computer whose sleep's save keeps failing stays awake
    /// before it sleeps unsaved (`FRAGMENT_COMPUTER_UNSAVED_MAX_MS`; thirty
    /// minutes when unset: docs/computers.md).
    #[serde(default)]
    unsaved_max_ms: Option<u64>,
    /// The images whose new computers go on a disk (docs/computers.md, "A
    /// disk"; `FRAGMENT_COMPUTER_DISKS`): each one of `images`, its image
    /// one that mounts `/data` from FPAC. None: no disks, as production's.
    #[serde(default)]
    disks: Vec<String>,
    /// What the disks' cleaner does (docs/computers.md, "A disk";
    /// `FRAGMENT_DISK_CLEANER`): `delete` deletes what its plan names;
    /// `plan`, or unset, plans alone and says what it would delete (Paul,
    /// 2026-12-01: plan-only until he flips it).
    #[serde(default)]
    disk_cleaner: Option<DiskCleaner>,
    // No size here: a Durable Object's container is sized as it starts, at
    // the instance its awake time is priced at (fragment_core::price
    // `instance_size`; decision 13's 2 vCPU and 6 GiB), and wrangler
    // refuses `instance_type` for one.
}

/// What the disks' cleaner does (`Computers::disk_cleaner`).
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum DiskCleaner {
    Plan,
    Delete,
}

/// One image computers may be pinned to, as wrangler takes a Durable
/// Object container's named image: built from the tree at every deploy, or
/// a digest already in the account's registry, which a deploy keeps as it
/// is (it waits for Cloudflare to prepare it before it changes anything,
/// and refuses when the account's registry does not have it: prepare.rs).
#[derive(Deserialize, serde::Serialize)]
#[serde(untagged)]
enum Image {
    Built(Built),
    Pinned(Pinned),
}

/// A deployment's SimpleX doors: their image, built from the tree at every
/// deploy (`images/simplex-door/Dockerfile`, `.`) or kept at a digest.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Doors {
    image: Image,
}

/// The SimpleX door's container class in cell/wrangler.jsonc.
const DOOR_CLASS: &str = "SimplexDoor";
/// The address Cloudflare's container network answers every intercepted
/// name with (measured on preview, 2026-12-04: `11.9.0.1`; AAAA
/// `fd00::119:1`), where its intercepts take a request by its Host or TLS
/// server name, at that address or any other: a computer's guest pins the
/// platform's names to it (`FRAGMENT_COMPUTER_PIN`; docs/computers.md,
/// "The platform's names"), so none of their lookups asks public DNS,
/// which that network asks first (FIN-1065). Each guest checks it against
/// the network's own answer, and pins that one instead if it differs.
const CLOUDFLARE_PIN: &str = "11.9.0.1";

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Built {
    dockerfile: String,
    build_context: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    build_vars: BTreeMap<String, String>,
}

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Pinned {
    /// `registry.cloudflare.com/<account>/<repository>@sha256:<64 hex>`: a
    /// reference a deploy printed, or a computer's (docs/computers.md).
    image: String,
}

/// The images the config keeps at a digest (`Image::Pinned`), by name:
/// each one a deploy waits for on Cloudflare's network before it changes
/// anything (prepare.rs). One built from the tree wrangler pushes and
/// prepares itself, before it uploads the Worker.
fn pinned_images(d: &Deployment) -> Vec<&str> {
    let images = d.computers.iter().flat_map(|c| c.images.values()).chain(d.doors.iter().map(|doors| &doors.image));
    images
        .filter_map(|i| match i {
            Image::Pinned(p) => Some(p.image.as_str()),
            Image::Built(_) => None,
        })
        .collect()
}

/// The registry wrangler pushes a deployment's images to.
pub(crate) const REGISTRY: &str = "registry.cloudflare.com";

/// Whether `reference` is an image pinned by digest in `account`'s
/// registry: `registry.cloudflare.com/<account>/<repository>@sha256:` and 64
/// lowercase hex digits, its repository `repository_ok`. Another
/// account's image (a preview's, at a production deploy) is refused here:
/// the account deployed to could not run it.
pub(crate) fn pinned_ok(reference: &str, account: &str) -> bool {
    let Some((repository, hex)) = reference.strip_prefix(REGISTRY).and_then(|r| r.strip_prefix('/')).and_then(|r| r.strip_prefix(account)).and_then(|r| r.strip_prefix('/')).and_then(|r| r.split_once("@sha256:")) else {
        return false;
    };
    !account.is_empty() && repository_ok(repository) && hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Whether `repository` is one in a registry's account: components of
/// lowercase letters and digits joined by `.`, `_` or `-`, separated by
/// `/` (what wrangler takes).
pub(crate) fn repository_ok(repository: &str) -> bool {
    let component = |c: &str| {
        let alnum = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
        !c.is_empty() && c.bytes().all(|b| alnum(b) || b"._-".contains(&b)) && c.bytes().next().is_some_and(alnum) && c.bytes().last().is_some_and(alnum)
    };
    repository.split('/').all(component)
}

/// The deployment's catalog and provider secret names. An operator row's
/// `key` is its API key; a connection with connection_oauth names its OAuth
/// client secret. Values never enter FRAGMENT_PROVIDERS.
type ProviderKeys = Vec<(String, String)>;
fn catalog_of(d: &Deployment) -> Result<(fragment_core::catalog::Catalog, ProviderKeys)> {
    let mut rows = vec![];
    let mut keys = vec![];
    for row in &d.providers {
        let mut row = row.clone();
        let name = row["name"].as_str().unwrap_or("?").to_string();
        let key = row.as_object_mut().and_then(|o| o.remove("key"));
        match (row["kind"].as_str(), key) {
            (Some("operator"), Some(Value::String(k))) => keys.push((name.clone(), k)),
            (Some("connection"), Some(Value::String(k))) if row.get("connection_oauth").is_some_and(|o| !o.is_null()) => keys.push((name.clone(), k)),
            (Some("connection"), None) if row.get("connection_oauth").is_some_and(|o| !o.is_null()) => bail!("providers: connection {name} names its OAuth client secret in key (its store name)"),
            (Some("operator"), _) => bail!("providers: the operator key {name} names its key (its secret's name in the store)"),
            (_, Some(_)) => bail!("providers: {name} is no operator key, so it names no key"),
            (_, None) => {}
        }
        rows.push(serde_json::from_value(row).with_context(|| format!("providers: {name}"))?);
    }
    let catalog = fragment_core::catalog::Catalog::of(rows).map_err(|e| anyhow::anyhow!("providers: {e}"))?;
    // every computer registers each host it catches: one past the egress's
    // room fails every start (fragment_core::computer::egress)
    fragment_core::computer::egress::catalog_fits(catalog.intercepts().len()).map_err(|e| anyhow::anyhow!("providers: {e}"))?;
    Ok((catalog, keys))
}

// a deployment's `models` as the cell reads them: devstack's (models.rs),
// which a self-hosted box (crates/box) renders the same way
pub(crate) use devstack::models::{cell as models_cell, SlotKeys, WORKER_VAR_MAX_BYTES};

/// The deployment's models (`models`, `models_cell`): a config naming
/// none is read as `{}` (the cell's defaults: no transcription).
fn models_of(d: &Deployment) -> Result<(Option<Value>, SlotKeys)> {
    let (cell, keys) = models_cell(d.models.as_ref().unwrap_or(&json!({})), false)?;
    Ok((Some(cell), keys))
}

/// Fields a hard cut took out of the config, and what replaced each: a
/// config naming one is refused, saying so.
const FIELDS_GONE: [(&str, &str); 2] = [
    ("vision_model", "models.vision: {\"provider\": \"workers_ai\", \"model\": <its id>} (2026-10-14, decision 61)"),
    ("fallback_model", "models.fallback: {\"provider\": \"workers_ai\", \"model\": <its id>} (2026-10-14, decision 61)"),
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CodeStorage {
    org: String,
    /// The org's signing key (PKCS#8 P-256, in PEM): its name in the store.
    private_key: String,
    /// The API base (default `https://api.<org>.code.storage`).
    api: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StripeDeploy {
    /// The account's restricted key and this deployment's webhook signing
    /// secret: their names in the store.
    key: String,
    webhook_secret: String,
    /// The deployment's own portal configuration (`bpc_…`), never the
    /// account's default: finite-mono's is.
    portal: Option<String>,
    /// Stripe's automatic tax on a Checkout (decision 54; default true): off
    /// for an account with no tax settings, as a sandbox may be.
    tax: Option<bool>,
    /// The account's restricted key's file, for xtask's own calls (`stripe
    /// check|setup`, a branch's webhook endpoint): the deploying machine's,
    /// as the DNS token is. A branch deployment with it gets an endpoint of
    /// its own at each deploy, its secret a Worker secret (decision 58).
    key_file: Option<PathBuf>,
    /// The API's base (default https://api.stripe.com; tests: the fake).
    api: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkOs {
    /// The environment's client id and API key: their names in the store.
    client_id: String,
    api_key: String,
}

/// Whether a deploy makes the deployment's webhook endpoint itself: a
/// branch's, when the config names the key xtask calls Stripe with
/// (decision 58). Its secret is then a Worker secret, not the store's.
fn makes_endpoint(d: &Deployment, branch: Option<&str>) -> bool {
    branch.is_some() && d.stripe.as_ref().is_some_and(|s| s.key_file.is_some())
}

/// The store secrets the deployment's Workers are bound to, by name.
fn bound(d: &Deployment) -> Result<devstack::store::Bound> {
    bound_for(d, None)
}

/// `bound`, for a deploy of `branch` (one that makes its endpoint binds no
/// store secret for it).
fn bound_for(d: &Deployment, branch: Option<&str>) -> Result<devstack::store::Bound> {
    let (catalog, provider_keys) = catalog_of(d)?;
    let (operator_keys, connection_secrets) = provider_keys.into_iter().partition(|(name, _)| catalog.get(name).is_some_and(|p| p.kind == fragment_core::catalog::Kind::Operator));
    let (_, model_keys) = models_of(d)?;
    Ok(devstack::store::Bound {
        host_secret: d.host_secret.clone(),
        host_secret_previous: d.host_secret_previous.clone(),
        codestorage_key: d.codestorage.private_key.clone(),
        workos: Some((d.workos.client_id.clone(), d.workos.api_key.clone())),
        stripe: d.stripe.as_ref().map(|s| (s.key.clone(), (!makes_endpoint(d, branch)).then(|| s.webhook_secret.clone()))),
        operator_keys,
        connection_secrets,
        model_keys,
        observability_read: d.observability_read.clone(),
        private_home_key: d.private_homes.as_ref().map(|h| h.key.clone()),
    })
}

/// Each store secret the config names, with the field that names it.
fn named_secrets(b: &devstack::store::Bound) -> Vec<(String, &str)> {
    let mut named = vec![("host_secret".to_string(), b.host_secret.as_str())];
    if let Some(previous) = &b.host_secret_previous {
        named.push(("host_secret_previous".into(), previous.as_str()));
    }
    named.push(("codestorage.private_key".into(), b.codestorage_key.as_str()));
    if let Some((client, key)) = &b.workos {
        named.push(("workos.client_id".into(), client.as_str()));
        named.push(("workos.api_key".into(), key.as_str()));
    }
    if let Some((key, webhook)) = &b.stripe {
        named.push(("stripe.key".into(), key.as_str()));
        if let Some(w) = webhook {
            named.push(("stripe.webhook_secret".into(), w.as_str()));
        }
    }
    if let Some(name) = &b.observability_read {
        named.push(("observability_read".into(), name.as_str()));
    }
    if let Some(name) = &b.private_home_key {
        named.push(("private_homes.key".into(), name.as_str()));
    }
    // a secret two slots name is one line, naming both
    let first_model_key = named.len();
    for (slot, name) in &b.model_keys {
        match named[first_model_key..].iter_mut().find(|(_, n)| *n == name.as_str()) {
            Some((field, _)) => field.push_str(&format!(", models.{slot}.key")),
            None => named.push((format!("models.{slot}.key"), name.as_str())),
        }
    }
    for (provider, name) in &b.operator_keys {
        named.push((format!("providers: {provider}'s key"), name.as_str()));
    }
    for (provider, name) in &b.connection_secrets {
        named.push((format!("providers: {provider}'s OAuth client secret"), name.as_str()));
    }
    named
}

/// Every name the config gives a store secret is one (the store's
/// characters, `devstack::store::valid_name`), and the host secret and the
/// one before it are two.
fn check_names(b: &devstack::store::Bound) -> Result<()> {
    for (field, name) in named_secrets(b) {
        if !devstack::store::valid_name(name) {
            let path = if name.contains('/') || name.starts_with('~') {
                " It looks like a file's path: the secrets are no files now. Move the file into the store (cargo xtask secret set <name> --config <file> --from-file <path>) and name it here"
            } else {
                ""
            };
            bail!("{field} is {name:?}, which is no Secrets Store secret's name (1-{} of A-Z, a-z, 0-9, _ and -).{path}", devstack::store::NAME_MAX_BYTES);
        }
    }
    if b.host_secret_previous.as_deref() == Some(b.host_secret.as_str()) {
        bail!("host_secret_previous names the host secret itself: a rotation names the new one as host_secret and the one before as host_secret_previous");
    }
    Ok(())
}

/// What a deploy says when the store lacks secrets the config names (or
/// there is no store): each one, the field naming it, and the command that
/// sets it.
fn refusal(config: &Path, store: Option<&devstack::store::AccountStore>, missing: &[(String, &str)]) -> String {
    assert!(!missing.is_empty(), "a refusal names what is missing");
    let head = match store {
        Some(s) => format!("the account's Secrets Store {} ({}) lacks {} of the secrets this config names", s.name, s.id, missing.len()),
        None => "the account has no Secrets Store yet (the first `cargo xtask secret set` makes it), so it lacks every secret this config names".to_string(),
    };
    format!(
        "{head}; nothing was built or deployed. Set each, then deploy again:\n{}\n(set asks for the value in a terminal, reads it from standard input, or takes --from-file <path>; `cargo xtask secret gen <name>` makes a host secret; docs/secrets.md)",
        set_commands(config, missing).join("\n")
    )
}

/// A line for each missing secret: the field naming it, and the command
/// that sets it.
pub(crate) fn set_commands<S: AsRef<str>>(config: &Path, missing: &[(String, S)]) -> Vec<String> {
    let width = missing.iter().map(|(field, _)| field.len()).max().unwrap_or(0);
    missing.iter().map(|(field, name)| format!("  {field:width$}  cargo xtask secret set {} --config {}", name.as_ref(), config.display())).collect()
}

/// The account's store, holding every secret `bound` names: read-only,
/// before anything is built or made. Refused (`refusal`) otherwise.
fn preflight(tools: &devstack::Tools, d: &Deployment, config: &Path, bound: &devstack::store::Bound) -> Result<devstack::store::AccountStore> {
    let named = named_secrets(bound);
    let Some(store) = devstack::store::account_store(tools, &d.account_id)? else { bail!("{}", refusal(config, None, &named)) };
    let listed = devstack::store::list(tools, &devstack::store::Store::Account { account_id: &d.account_id, store_id: &store.id })?;
    let missing = devstack::store::missing(&named, &listed);
    if !missing.is_empty() {
        bail!("{}", refusal(config, Some(&store), &missing));
    }
    Ok(store)
}

use devstack::valid_branch;

pub(crate) fn expand(path: &Path) -> PathBuf {
    match path.strip_prefix("~") {
        Ok(rest) => PathBuf::from(std::env::var_os("HOME").expect("HOME is set")).join(rest),
        Err(_) => path.to_path_buf(),
    }
}

/// A local file's secret (the DNS token's, a branch's test secret's; never
/// printed): the two the deploying machine holds itself.
fn read_secret(path: &Path) -> Result<String> {
    let path = expand(path);
    let text = fs::read_to_string(&path).with_context(|| format!("read the secret file {}", path.display()))?;
    let text = text.trim().to_string();
    anyhow::ensure!(!text.is_empty(), "the secret file {} is empty", path.display());
    Ok(text)
}

/// The move's stage bucket is private: no r2.dev URL and no custom domain
/// (docs/migrations.md, "Who may read a stage"), read from Cloudflare's
/// own answer. A deploy refuses one that is not, before its Worker goes out.
fn stage_is_private(api: &crate::cloudflare::Api, bucket: &str) -> Result<()> {
    let ask = |path: String| -> Result<Value> {
        let (status, body) = api.call(reqwest::Method::GET, &path, None).map_err(|e| anyhow::anyhow!(e))?;
        anyhow::ensure!(status == 200 && body["success"] == true, "the move's stage bucket {bucket} ({path}): {}", crate::cloudflare::errors(status, &body));
        Ok(body["result"].clone())
    };
    let managed = ask(format!("/r2/buckets/{bucket}/domains/managed"))?;
    let custom = ask(format!("/r2/buckets/{bucket}/domains/custom"))?;
    private(&managed, &custom).map_err(|why| anyhow::anyhow!("the move's stage bucket {bucket} {why}: only the platform may read it (`wrangler r2 bucket dev-url disable`, `wrangler r2 bucket domain remove`), then deploy again"))
}

/// Whether a bucket's r2.dev URL (`managed`) and custom domains (`custom`),
/// as Cloudflare answers them, leave it private. Anything else is not.
fn private(managed: &Value, custom: &Value) -> std::result::Result<(), String> {
    if managed["enabled"] != false {
        return Err(format!("has its r2.dev URL on, or says not that it is off ({})", managed["enabled"]));
    }
    let domains = custom["domains"].as_array().ok_or("names no list of its custom domains")?;
    match domains.is_empty() {
        true => Ok(()),
        false => Err(format!("has custom domains ({})", domains.iter().map(|d| d["domain"].as_str().unwrap_or("?")).collect::<Vec<_>>().join(", "))),
    }
}

/// The move's stage bucket's lifecycle rules (docs/migrations.md,
/// "Deletion"): its own deletion's backstop. A phase 1 stage goes 16 days
/// after it was written (its keep is 14), a phase 2 one after 100 (its keep
/// is 90 past the cutoff), and an upload left unfinished after a day.
fn stage_lifecycle() -> Value {
    const DAY_S: u64 = 24 * 60 * 60;
    let expire = |id: &str, prefix: &str, days: u64| json!({ "id": id, "enabled": true, "conditions": { "prefix": prefix }, "deleteObjectsTransition": { "condition": { "type": "Age", "maxAge": days * DAY_S } } });
    json!({ "rules": [
        expire("p1-after-16-days", "p1/", 16),
        expire("p2-after-100-days", "p2/", 100),
        { "id": "unfinished-uploads-after-a-day", "enabled": true, "conditions": { "prefix": "" }, "abortMultipartUploadsTransition": { "condition": { "type": "Age", "maxAge": DAY_S } } },
    ] })
}

/// Its people's private homes (`private_homes`): the name in the
/// account's Secrets Store of the nostr key (64 hex) the operators' admin
/// signs its asks to their doors with, whose npub each home's door trusts
/// (`passkeys.inviter`); and whose home is where, each `{npub, door}`
/// (`FRAGMENT_PRIVATE_HOMES`; `fragment_core::private_home::parse_homes`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PrivateHomes {
    key: String,
    homes: Vec<Value>,
}

/// The finite.computer move's settings (docs/migrations.md): the mover's
/// key, which alone signs its routes (it holds the key; the deployment
/// holds only this npub), and phase 2's cutoff, if set.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Migrations {
    mover: String,
    #[serde(default)]
    cutoff_ms: Option<i64>,
}

/// The names and hosts one deployment has.
struct Names {
    /// `fragment` or `fragment-<branch>`: the platform Worker's.
    cell: String,
    /// The operators' admin Worker's (cell/src/admin.rs), which the cell's
    /// `ADMIN` binding names: the cell's and `--admin` (`admin_of`).
    admin: String,
    /// The disks' cleaner Worker's (cell/src/cleaner.rs), which the cell's
    /// `CLEANER` binding names: the cell's and `--cleaner`.
    cleaner: String,
    jobs: String,
    deliveries: String,
    dead: String,
    /// The meters' queue (cell/src/meter.rs).
    ledger: String,
    bucket: String,
    /// The finite.computer move's stages (docs/migrations.md): made and
    /// bound only when the config names `migrations`.
    stage: String,
    platform_host: String,
    suffix: String,
    /// `--<branch>`, for a branch.
    label_suffix: Option<String>,
    routes: Vec<Route>,
    /// The hosts those routes answer on, which must be proxied.
    dns: Vec<crate::dns::Wanted>,
    /// Repos this deployment makes are named with this before them.
    repo_prefix: Option<String>,
}

/// A Worker route, and the zone it is in (wrangler's `zone_name`).
#[derive(Debug, PartialEq, Eq)]
struct Route {
    pattern: String,
    zone: String,
}

fn names(d: &Deployment, branch: Option<&str>) -> Result<Names> {
    if !d.preview_oauth.is_empty() {
        let managed = branch.is_some_and(preview::managed_branch);
        anyhow::ensure!(managed && d.zone.as_deref() == Some("finite.build"), "preview_oauth requires a managed Branch Preview on finite.build");
    }
    match (branch, &d.platform_host, &d.fragment_suffix) {
        (Some(b), None, None) => {
            anyhow::ensure!(valid_branch(b), "a branch is 1-16 of a-z, 0-9 and single dashes inside, not {b:?}");
            let zone = d.zone.as_deref().context("a --branch deploys at <branch>.<zone>: the config names its zone")?;
            Ok(Names {
                cell: format!("fragment-{b}"),
                admin: admin_of(&format!("fragment-{b}")),
                cleaner: cleaner_of(&format!("fragment-{b}")),
                jobs: format!("fragment-jobs-{b}"),
                deliveries: format!("fragment-deliveries-{b}"),
                dead: format!("fragment-deliveries-dead-{b}"),
                ledger: format!("fragment-ledger-{b}"),
                bucket: format!("fragment-blobs-{b}"),
                stage: format!("fragment-migrations-stage-{b}"),
                platform_host: format!("{b}.{zone}"),
                suffix: zone.to_string(),
                label_suffix: Some(format!("--{b}")),
                routes: vec![Route { pattern: format!("{b}.{zone}/*"), zone: zone.into() }, Route { pattern: format!("*--{b}.{zone}/*"), zone: zone.into() }],
                // one wildcard covers every branch's platform and fragments
                dns: vec![crate::dns::Wanted { zone: zone.into(), name: format!("*.{zone}") }],
                repo_prefix: Some(format!("{b}--")),
            })
        }
        (None, Some(platform), Some(suffix)) => {
            if let Some(zone) = &d.zone {
                bail!("zone ({zone}) is a branch deployment's: a deployment of its own is on its hosts' zones, platform_host's and fragment_suffix's. Remove it");
            }
            // each host a zone's own name: its route is in that zone. A
            // wildcard never matches its apex, so the suffix's own name
            // (which the cell redirects to the platform) is routed apart,
            // unless it is the platform's too.
            let mut routes = vec![Route { pattern: format!("{platform}/*"), zone: platform.clone() }];
            let mut dns = vec![crate::dns::Wanted { zone: platform.clone(), name: platform.clone() }];
            if suffix != platform {
                routes.push(Route { pattern: format!("{suffix}/*"), zone: suffix.clone() });
                dns.push(crate::dns::Wanted { zone: suffix.clone(), name: suffix.clone() });
            }
            routes.push(Route { pattern: format!("*.{suffix}/*"), zone: suffix.clone() });
            dns.push(crate::dns::Wanted { zone: suffix.clone(), name: format!("*.{suffix}") });
            Ok(Names {
                cell: "fragment".into(),
                admin: admin_of("fragment"),
                cleaner: cleaner_of("fragment"),
                jobs: "fragment-jobs".into(),
                deliveries: "fragment-deliveries".into(),
                dead: "fragment-deliveries-dead".into(),
                ledger: "fragment-ledger".into(),
                bucket: "fragment-blobs".into(),
                stage: "fragment-migrations-stage".into(),
                platform_host: platform.clone(),
                suffix: suffix.clone(),
                label_suffix: None,
                routes,
                dns,
                repo_prefix: None,
            })
        }
        (Some(_), _, _) => bail!("a config naming platform_host or fragment_suffix deploys one deployment of its own: no --branch"),
        (None, _, _) => bail!("name a --branch (or give the config both platform_host and fragment_suffix)"),
    }
}

/// The admin Worker's name beside the cell named `cell`: `<cell>--admin`.
/// No cell's name holds `--` (a branch's never does: `valid_branch`), so
/// no deployment's admin is ever another's cell, which a deploy uploads
/// over and a teardown deletes by name (`fragment-admin-preview` was the
/// cell of a branch `admin-preview`).
fn admin_of(cell: &str) -> String {
    assert!(!cell.contains("--"), "a cell's name holds no `--`: {cell}");
    format!("{cell}--admin")
}

/// The disks' cleaner Worker's name beside the cell named `cell`, as the
/// admin's (`admin_of`): `<cell>--cleaner`.
fn cleaner_of(cell: &str) -> String {
    assert!(!cell.contains("--"), "a cell's name holds no `--`: {cell}");
    format!("{cell}--cleaner")
}

/// The test secret's file a deploy of `branch` takes, if the config names
/// one: a branch deployment's alone. A deployment of its own is refused
/// outright (its levers would be production's), before anything is read.
fn test_secret_file<'a>(d: &'a Deployment, branch: Option<&str>) -> Result<Option<&'a Path>> {
    match (&d.test_secret_file, branch) {
        (None, _) => Ok(None),
        (Some(_), None) => bail!("test_secret_file is a branch deployment's (a preview's): a deployment of its own never has test levers. Remove it, or deploy a --branch"),
        (Some(file), Some(_)) => Ok(Some(file.as_path())),
    }
}

/// The test secret, from its file, checked as the cell checks it (never printed).
fn read_test_secret(file: &Path) -> Result<String> {
    let secret = read_secret(file)?;
    fragment_core::levers::check(&secret).map_err(|why| anyhow::anyhow!("test_secret_file {}: {}", file.display(), why.message()))?;
    Ok(secret)
}

fn load(config: &Path) -> Result<Deployment> {
    load_at(config, &devstack::repo_root())
}

fn load_at(config: &Path, root: &Path) -> Result<Deployment> {
    let mut v = read_json(config)?;
    for (field, now) in FIELDS_GONE {
        if v.get(field).is_some() {
            bail!("{}: {field} is gone; name it as {now}", config.display());
        }
    }
    // a connection named by its row (`{"row": …}`) is that row, read from
    // this checkout: the release's own, never a deployment's copy
    // (devstack::rows)
    if let Some(named) = v.get("providers").and_then(Value::as_array) {
        let rows = devstack::rows::resolved(named, root).with_context(|| format!("check {}", config.display()))?;
        v["providers"] = Value::Array(rows);
    }
    let d: Deployment = serde_json::from_value(v).with_context(|| format!("parse {}", config.display()))?;
    checked(d).with_context(|| format!("check {}", config.display()))
}

/// A config file's JSON (its comments dropped), unchecked.
fn read_json(config: &Path) -> Result<Value> {
    let text = fs::read_to_string(config).with_context(|| format!("read {}", config.display()))?;
    serde_json::from_str(&devstack::strip_comments(&text)).with_context(|| format!("parse {}", config.display()))
}

/// What `cargo xtask secret` takes from a deployment's config: read
/// leniently, so a config that does not load as a deploy loads it still
/// names its account (and `secret list` says why it does not load).
pub(crate) struct SecretsOf {
    pub account_id: String,
    /// The host secret's names (`host_secret`, `host_secret_previous`):
    /// secrets never set again in place.
    pub host_secrets: Vec<String>,
    /// Each store secret the config names, with the field naming it; or
    /// why the config does not load as a deploy loads it.
    pub named: Result<Vec<(String, String)>, String>,
}

pub(crate) fn secrets_of(config: &Path) -> Result<SecretsOf> {
    let v = read_json(config)?;
    let account_id = v["account_id"].as_str().filter(|a| !a.is_empty()).with_context(|| format!("{} names no account_id", config.display()))?.to_string();
    let host_secrets = ["host_secret", "host_secret_previous"].iter().filter_map(|k| v[*k].as_str().map(str::to_string)).collect();
    let named = load(config).and_then(|d| bound(&d)).map(|b| named_secrets(&b).into_iter().map(|(f, n)| (f, n.to_string())).collect()).map_err(|e| format!("{e:#}"));
    Ok(SecretsOf { account_id, host_secrets, named })
}

/// The container classes a rendered Worker config names, in its order:
/// each one's application is what a deploy's `finish` checks.
fn container_classes(cell: &Value) -> Vec<String> {
    cell["containers"].as_array().into_iter().flatten().filter_map(|c| c["class_name"].as_str()).map(str::to_string).collect()
}

/// What the cell would refuse at its first request, refused before a
/// deploy: the provider catalog, a default image it has, its store
/// secrets' names, and its models (`models_of`, through `bound`); and a
/// variable Cloudflare would refuse at the upload (`config_vars`).
fn checked(d: Deployment) -> Result<Deployment> {
    check_names(&bound(&d)?)?;
    config_vars(&d)?;
    if let Some(c) = &d.computers {
        if !c.images.contains_key(&c.default_image) {
            bail!("computers: the default image {:?} is not one of its images", c.default_image);
        }
        if let Some(d) = c.disks.iter().find(|d| !c.images.contains_key(*d)) {
            bail!("computers: the disk image {d:?} is not one of its images");
        }
        if c.images.len() + usize::from(d.doors.is_some()) > crate::prepare::IMAGES_MAX {
            bail!("computers: {} images (and the doors' {}), more than the {} a deploy prepares", c.images.len(), usize::from(d.doors.is_some()), crate::prepare::IMAGES_MAX);
        }
        for (name, image) in &c.images {
            if let Image::Pinned(p) = image {
                if !pinned_ok(&p.image, &d.account_id) {
                    bail!("computers: the image {name:?} is {:?}, not one pinned by digest in this account's registry ({REGISTRY}/{}/<repository>@sha256:<64 hex>)", p.image, d.account_id);
                }
            }
        }
    }
    if let Some(Image::Pinned(p)) = d.doors.as_ref().map(|doors| &doors.image) {
        if !pinned_ok(&p.image, &d.account_id) {
            bail!("doors: the image is {:?}, not one pinned by digest in this account's registry ({REGISTRY}/{}/<repository>@sha256:<64 hex>)", p.image, d.account_id);
        }
    }
    if let Some(u) = d.support_url.as_deref().filter(|u| !fragment_core::computer::support_url_ok(u)) {
        bail!("support_url: {u:?} is no https: page or mailto: address of at most {} visible characters", fragment_core::computer::SUPPORT_URL_MAX_BYTES);
    }
    if let Some(c) = d.changelog_fragment.as_deref().filter(|c| !fragment_core::notice::changelog_target_ok(c)) {
        bail!("changelog_fragment: {c:?} is neither a fragment name (<label>--<suffix>) nor an https:// URL of at most {} characters", fragment_core::notice::CHANGELOG_TARGET_MAX_BYTES);
    }
    if let Some(n) = d.upload_max_bytes.filter(|n| !(1..=fragment_proto::limits::BLOB_MAX_BYTES).contains(n)) {
        bail!("upload_max_bytes: {n} is not 1 to {} bytes (a blob's most)", fragment_proto::limits::BLOB_MAX_BYTES);
    }
    if let Some(f) = &d.mail_from {
        fragment_core::mail::Sender::parse(f).map_err(|e| anyhow::anyhow!("mail_from: {e}"))?;
    }
    if let Some(dom) = &d.inbound_email_domain {
        let dom = dom.trim().trim_start_matches('.').to_ascii_lowercase();
        anyhow::ensure!(fragment_core::inbound_email::valid_domain(&dom), "inbound_email_domain: {dom:?} is not a valid DNS domain");
    }
    if let Some(prefix) = &d.inbound_email_prefix {
        let prefix = prefix.trim().to_ascii_lowercase();
        anyhow::ensure!(
            d.inbound_email_domain.is_some(),
            "inbound_email_prefix requires inbound_email_domain to be set"
        );
        anyhow::ensure!(fragment_core::inbound_email::valid_prefix(&prefix), "inbound_email_prefix: {prefix:?} must be 1 to 32 of a-z, 0-9, -, . and _");
    }
    if let Some(c) = &d.connectors {
        fragment_core::connectors::Policy::new(c.clone()).map_err(|e| anyhow::anyhow!("connectors: {e}"))?;
    }
    Ok(d)
}

/// The operator's egress allowlist as the cell's `FRAGMENT_EGRESS_ALLOW`,
/// checked against this deployment's own hosts (which it never opens), or
/// none when it lists nothing.
fn egress_allow(d: &Deployment, n: &Names) -> Result<Option<String>> {
    use fragment_core::egress::Allow;
    Allow::parse(&d.egress_allow, &n.platform_host, &n.suffix).map_err(|e| anyhow::anyhow!("egress_allow: {e}"))?;
    Ok((!d.egress_allow.is_empty()).then(|| Allow::var(&d.egress_allow)))
}

/// A deploy's or a teardown's arguments.
struct Args {
    config: PathBuf,
    branch: Option<String>,
    /// A deploy's `--pinned-only` (`pinned_only`).
    pinned_only: bool,
    /// CI's preview-only, input-resolved images, by name (image.rs,
    /// `IMAGES`), each at most once; never applied to production.
    preview_images: Vec<(String, String)>,
    /// `--no-build` (`Shipped::Built`): CI's deploy ships the build its
    /// e2e ran, as it was made, and builds nothing.
    no_build: bool,
}

fn args(rest: &[String]) -> Result<Args> {
    let usage = || anyhow::anyhow!("usage: cargo xtask deploy --config <file> [--branch <name>] [--pinned-only] [--no-build] [--preview-image <image>=<sha256:…>]… | teardown --config <file> --branch <name>");
    let (mut config, mut branch, mut pinned_only, mut no_build, mut preview_images) = (None, None, false, false, Vec::<(String, String)>::new());
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--config" => config = Some(PathBuf::from(it.next().ok_or_else(usage)?)),
            "--branch" => branch = Some(it.next().ok_or_else(usage)?.clone()),
            "--pinned-only" => pinned_only = true,
            "--no-build" => no_build = true,
            "--preview-image" => {
                let (name, digest) = it.next().ok_or_else(usage)?.split_once('=').ok_or_else(usage)?;
                anyhow::ensure!(crate::image::by_name(name).is_some(), "--preview-image {name:?}: preview follows {}", crate::image::IMAGES.map(|i| i.name).join(", "));
                anyhow::ensure!(!preview_images.iter().any(|(n, _)| n == name), "--preview-image {name:?} is named twice");
                preview_images.push((name.to_string(), digest.to_string()));
            }
            _ => return Err(usage()),
        }
    }
    anyhow::ensure!(preview_images.is_empty() || (branch.as_deref() == Some("preview") && pinned_only), "--preview-image requires --branch preview --pinned-only; production uses its config's pins");
    Ok(Args { config: config.ok_or_else(usage)?, branch, pinned_only, preview_images, no_build })
}

/// The cell a deploy uploads, from `cell/build`: the release's it builds
/// first, or (`--no-build`) the one built already, of this very commit.
enum Shipped {
    Builds,
    /// Only the managed preview child can build this. Even another valid
    /// devstack build in the same checkout must not substitute its files.
    PreviewDev(devstack::built::Mark),
    /// CI's: the release's build its e2e ran (ci.yml, `e2e-build`'s
    /// artifact), shipped as it was made. A build of another commit, or of
    /// a tree with changes, is refused (built.rs, `release_from`): its
    /// bytes would deploy under this commit's release.
    Built { commit: String },
}

impl Shipped {
    /// What the deploy of the checkout at `root` ships, built already
    /// (`--no-build`) and checked before anything is read or made, so
    /// another commit's build stops it at once.
    fn of(no_build: bool, root: &Path, build: &Path) -> Result<Shipped> {
        if !no_build {
            return Ok(Shipped::Builds);
        }
        let commit = crate::build::checkout_commit_at(root).context("--no-build ships a commit's build, and this checkout is none's (its tree has changes, or it is no git checkout): commit them, or deploy without --no-build")?;
        let shipped = Shipped::Built { commit };
        let mark = shipped.check(root, build)?;
        println!(
            "deploy: ships {} as it was built, from {}, and builds nothing: its {} files, each as {} lists it (SHA-256 {})",
            build.display(),
            mark.made_from.as_deref().unwrap_or_default(),
            mark.files,
            devstack::built::FILES,
            mark.files_sha256
        );
        Ok(shipped)
    }

    /// That `build` holds what this deploy uploads: the release's finished
    /// build, every file as it wrote it; built already, this commit's, and
    /// the checkout at `root` still that commit and nothing else (one
    /// switched meanwhile would render another commit's config around it).
    fn check(&self, root: &Path, build: &Path) -> Result<devstack::built::Mark> {
        Ok(match self {
            Shipped::Builds => devstack::built::release(build)?,
            Shipped::PreviewDev(expected) => {
                let mark = devstack::built::mark_of(build)?;
                anyhow::ensure!(mark.profile == crate::build::Profile::Dev.name() && &mark == expected, "branch preview build changed before upload");
                mark
            }
            Shipped::Built { commit } => {
                let now = crate::build::checkout_commit_at(root);
                anyhow::ensure!(
                    now.as_deref() == Some(commit.as_str()),
                    "deploy: the checkout was {commit}, whose build this deploy ships, and is now {}: it changed under the deploy, which stops here, before the Worker is deployed; deploy again from one commit",
                    now.as_deref().unwrap_or("none's (its tree has changes)")
                );
                devstack::built::release_from(build, commit)?
            }
        })
    }

    /// The release this deploy deploys as: the commit of the build it
    /// ships, checked again now, never HEAD read anew; or, building, the
    /// checkout's.
    fn release(&self, root: &Path, build: &Path) -> Result<Release> {
        match self {
            Shipped::Builds | Shipped::PreviewDev(_) => release_at(root),
            Shipped::Built { commit } => {
                self.check(root, build)?;
                release_of(&short_commit(root, commit)?, false)
            }
        }
    }
}

/// Override, in memory, the preview's pin of image `name` with master's
/// (its preview repository at `digest`), where the config pins it
/// (image.rs, `Runs`): `hermes` as the computers' default; the door as the
/// doors' image, when the config runs doors (one that names none runs
/// none, and deploys as it would without). Any other image its config
/// names (an upgrade check's starting image: `--upgrade-from`,
/// docs/computers.md "Preview and production") stays at the digest the
/// config pins it to. Other config (including production's file) is
/// neither rewritten nor published. The resulting pins pass the normal
/// preflight and rollout.
fn preview_image(d: &mut Deployment, name: &str, digest: &str) -> Result<()> {
    let image = crate::image::by_name(name).with_context(|| format!("preview follows no image {name:?}"))?;
    let reference = format!("{REGISTRY}/{}/{}@{digest}", d.account_id, image.preview);
    anyhow::ensure!(pinned_ok(&reference, &d.account_id), "preview image must be sha256:<64 lowercase hex digits>");
    let pinned = Image::Pinned(Pinned { image: reference.clone() });
    match image.runs {
        crate::image::Runs::Computers => {
            let computers = d.computers.as_mut().context("preview config has no computers")?;
            computers.default_image = name.into();
            computers.images.insert(name.into(), pinned);
        }
        crate::image::Runs::Doors => match d.doors.as_mut() {
            Some(doors) => doors.image = pinned,
            None => {
                println!("preview runs no doors (its config names none): master's door image {reference} is not deployed");
                return Ok(());
            }
        },
    }
    println!("preview follows master's image: {reference} ({name})");
    Ok(())
}

/// `--pinned-only`, CI's deploy (.github/workflows/ci.yml): every computer
/// image the config names is kept at its digest, so the deploy builds none.
/// Image building and preparation are separate from deploying the Worker:
/// preview resolves its input-keyed image first, production uses its
/// manually promoted pin. Neither deploy rebuilds an image merely because
/// the Worker changed. An image built from the
/// tree is refused, by name, before anything is read, built or made.
fn pinned_only(d: &Deployment) -> Result<()> {
    let computers = d.computers.iter().flat_map(|c| &c.images).filter(|(_, i)| matches!(i, Image::Built(_))).map(|(name, _)| name.as_str());
    let doors = d.doors.iter().filter(|doors| matches!(doors.image, Image::Built(_))).map(|_| "the SimpleX door's");
    let built: Vec<&str> = computers.chain(doors).collect();
    if !built.is_empty() {
        bail!(
            "--pinned-only builds no image, and this config builds {} from the tree: pin each at a digest this account's registry holds ({REGISTRY}/{}/<repository>@sha256:<64 hex>; docs/computers.md, \"Preview and production\"), or deploy it without --pinned-only where Docker runs",
            built.join(", "),
            d.account_id
        );
    }
    Ok(())
}

/// wrangler on the pinned Node (`devstack::Tools::wrangler`), for `account`.
pub(crate) fn wrangler(tools: &devstack::Tools, account: &str) -> Result<Command> {
    let mut c = tools.wrangler()?;
    c.env("CLOUDFLARE_ACCOUNT_ID", account).current_dir(devstack::repo_root());
    Ok(c)
}

/// Runs wrangler; an answer that says the thing exists already is success
/// (making the bucket and queues is idempotent).
fn ensure(cmd: &mut Command, what: &str) -> Result<()> {
    let out = cmd.stdin(Stdio::null()).output().with_context(|| format!("run wrangler for {what}"))?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if out.status.success() || text.contains("already exists") || text.contains("already taken") {
        return Ok(());
    }
    bail!("{what}: {}", text.trim())
}

/// How much of each of a try's streams is kept to classify its failure:
/// the end, where wrangler says what failed (an image's build before it
/// prints a lot).
const DEPLOY_KEPT_BYTES: usize = 1 << 20;

/// Docker's, when an image's push waits too long for the registry's answer
/// (the hand deploys' 4 GB layer did): pushed again, the layers the
/// registry has are skipped. Only a deploy that builds an image pushes one.
const PUSH_TIMEOUT: &str = "timeout awaiting response headers";

/// Wrangler's (4.145), when it uploaded the Worker and then could not
/// apply its Durable Object-managed Container application settings (it
/// reads the new version back first, which Cloudflare may answer "not
/// ready" for longer than wrangler asks: 2026-10-24); its next sentence
/// says to run the same `wrangler deploy` again.
const SETTINGS_UNAPPLIED: &str = "The Worker version was deployed, but Wrangler could not finish applying its Durable Object-managed Container application settings.";

/// Wrangler's (4.145), when it uploaded a Worker it had just made and then
/// read it back (`GET …/workers/workers/<name>`, for its triggers) before
/// Cloudflare's API answered for it: a 404 (`[code: 10007]`) for the
/// Worker it made. Seen
/// 2026-12-01 on the cleaner's first deploy to a branch copy (the admin's
/// first on preview, 2026-11-21, was read back in time). The upload
/// landed, so the same deploy run again finishes it (`deploy_whole`): a
/// second version of the same Worker, the same script and config, which
/// for one that binds no object changes nothing but the version's id (the
/// cell's own rollout runs its deploy again the same way).
const NEW_WORKER_UNSEEN: &str = "This Worker does not exist on your account.";

/// Tries of a Worker's whole `wrangler deploy` (`deploy_whole`): again
/// only after `NEW_WORKER_UNSEEN`, a little later each time.
const WHOLE_TRIES: u32 = 3;

/// Whether a failed `wrangler deploy` of the Worker `name` uploaded it and
/// then found it not yet answered for (`NEW_WORKER_UNSEEN`): worth running
/// again, and only then.
fn new_worker_unseen(output: &str, name: &str) -> bool {
    let plain = without_ansi(output);
    let uploaded = format!("Uploaded {name} (");
    let read_back = format!("/workers/workers/{name})");
    plain.lines().any(|l| l.trim_start().starts_with(&uploaded)) && plain.contains(&read_back) && plain.contains(NEW_WORKER_UNSEEN) && plain.contains("[code: 10007]")
}

/// A Worker's whole `wrangler deploy` on `config`, one that binds no object
/// (the disks' cleaner; the admin's bare first upload), run again when it
/// uploaded a new Worker Cloudflare did not yet answer for
/// (`new_worker_unseen`), `WHOLE_TRIES` at most; any other failure at once.
fn deploy_whole(tools: &devstack::Tools, account: &str, config: &Path, name: &str) -> Result<()> {
    for tried in 1..=WHOLE_TRIES {
        let (status, output) = run_teed(wrangler(tools, account)?.arg("deploy").arg("-c").arg(config)).with_context(|| format!("could not start wrangler deploy for {name}"))?;
        if status.success() {
            return Ok(());
        }
        if tried == WHOLE_TRIES || !new_worker_unseen(&output, name) {
            bail!("{name} could not be deployed ({status})");
        }
        println!("deploy: {name} was uploaded, and Cloudflare did not yet answer for it (try {tried} of {WHOLE_TRIES}): deploying it again");
        std::thread::sleep(Duration::from_secs(5 * u64::from(tried)));
    }
    unreachable!("the last try returns")
}

/// How a `wrangler deploy` that ended with `status` and printed `output`
/// ended (rollout.rs): done; an image's push that timed out (Docker's words
/// on a line that names the registry: before any upload, so worth running
/// again); the container settings not applied (`SETTINGS_UNAPPLIED`, the
/// error it ended on: worth running again, as wrangler says); or failed, as
/// wrangler's `[ERROR]` said it. Whether a failed one left the Worker live
/// is read from its deployments, never from its words.
fn wrangled(status: ExitStatus, output: &str) -> crate::rollout::Wrangled {
    use crate::rollout::Wrangled;
    if status.success() {
        return Wrangled::Done;
    }
    let plain = without_ansi(output);
    if plain.lines().any(|l| l.contains(PUSH_TIMEOUT) && l.contains(&format!("https://{REGISTRY}/"))) {
        return Wrangled::PushTimedOut;
    }
    // the error's line, and the lines it wraps onto, up to a blank one
    let lines: Vec<&str> = plain.lines().collect();
    let said = lines.iter().rposition(|l| l.contains("[ERROR]")).map(|at| {
        let error = lines[at..].iter().take_while(|l| !l.trim().is_empty()).map(|l| l.trim()).collect::<Vec<_>>().join(" ");
        error.split_once("[ERROR]").map_or(error.clone(), |(_, e)| e.trim().to_string())
    });
    match said {
        Some(said) if said.contains(SETTINGS_UNAPPLIED) => Wrangled::SettingsUnapplied(said),
        said => Wrangled::Failed(said.unwrap_or_else(|| format!("wrangler deploy failed: {status}"))),
    }
}

/// `text` without its terminal escapes (wrangler colours its errors where
/// it thinks a terminal, or CI, shows them).
fn without_ansi(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            plain.push(c);
            continue;
        }
        // a CSI sequence (`ESC [`, parameters, one final byte in @..~),
        // else a two-character one
        if chars.next() == Some('[') {
            for c in chars.by_ref() {
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
        }
    }
    plain
}

/// The deploy's platform as rollout.rs drives it: wrangler on the rendered
/// config, Cloudflare's API with wrangler's token, and the platform's own
/// `/healthz/objects`.
struct Cloudflare<'a> {
    api: crate::cloudflare::Api,
    tools: &'a devstack::Tools,
    /// The Worker's name, and its rendered config (`target/deploy/…`).
    script: String,
    config: PathBuf,
    /// `wrangler deploy` with its arguments (and a branch's secrets file).
    deploy: Command,
    platform: String,
    http: reqwest::blocking::Client,
}

impl Cloudflare<'_> {
    /// The version the newest deployment serves (one at 100%, as every
    /// deploy of ours is), or `None`: no Worker.
    fn deployed(&self) -> Result<Option<String>> {
        let (status, body) = self.api.call(reqwest::Method::GET, &format!("/workers/scripts/{}/deployments", self.script), None).map_err(anyhow::Error::msg)?;
        if status == 404 {
            return Ok(None);
        }
        anyhow::ensure!(status == 200 && body["success"] == true, "the Worker {}'s deployments: {}", self.script, crate::cloudflare::errors(status, &body));
        let mut deployments: Vec<&Value> = body["result"]["deployments"].as_array().into_iter().flatten().collect();
        deployments.sort_by_key(|d| std::cmp::Reverse(d["created_on"].as_str().unwrap_or_default().to_string()));
        let Some(newest) = deployments.first() else { return Ok(None) };
        match newest["versions"].as_array().map(Vec::as_slice) {
            Some([one]) if one["percentage"].as_f64() == Some(100.0) => Ok(one["version_id"].as_str().map(str::to_string)),
            _ => bail!("the Worker {}'s newest deployment is split between versions ({}): a gradual deployment is no deploy of ours; deploy it whole by hand first", self.script, newest["versions"]),
        }
    }

    /// The version `id`, as Cloudflare answers it: not ready yet, just
    /// uploaded, is an error (code 100146, what wrangler met on 2026-10-24).
    fn read_version(&self, id: &str) -> Result<Value> {
        let (status, body) = self.api.call(reqwest::Method::GET, &format!("/workers/scripts/{}/versions/{id}", self.script), None).map_err(anyhow::Error::msg)?;
        anyhow::ensure!(status == 200 && body["success"] == true, "the Worker {}'s version {id}: {}", self.script, crate::cloudflare::errors(status, &body));
        Ok(body["result"].clone())
    }

    /// wrangler with `args` on the rendered config, its output passed
    /// through: its status and what it printed.
    fn wrangler(&self, args: &[&str]) -> Result<(ExitStatus, String)> {
        let mut cmd = wrangler(self.tools, &self.api.account)?;
        cmd.args(args).arg("-c").arg(&self.config);
        let shown = crate::shown(&cmd);
        run_teed(&mut cmd).with_context(|| format!("could not start {shown}"))
    }
}

/// A version's plain-text variable `name`.
fn variable(version: &Value, name: &str) -> Option<String> {
    let bindings = version["resources"]["bindings"].as_array()?;
    bindings.iter().find(|b| b["type"] == "plain_text" && b["name"] == name).and_then(|b| b["text"].as_str()).map(str::to_string)
}

impl crate::rollout::Platform for Cloudflare<'_> {
    fn live(&mut self) -> Result<Option<crate::rollout::Live>> {
        let Some(id) = self.deployed()? else { return Ok(None) };
        let version = self.read_version(&id)?;
        let release = variable(&version, "FRAGMENT_DEPLOY_ID").with_context(|| format!("the live version {id} names no FRAGMENT_DEPLOY_ID: no deploy of ours"))?;
        Ok(Some(crate::rollout::Live { version: id, release, schema: variable(&version, "FRAGMENT_SCHEMA") }))
    }

    fn version(&mut self) -> Result<Option<String>> {
        self.deployed()
    }

    fn deploy(&mut self) -> Result<crate::rollout::Wrangled> {
        let shown = crate::shown(&self.deploy);
        let (status, output) = run_teed(&mut self.deploy).with_context(|| format!("could not start {shown}"))?;
        Ok(wrangled(status, &output))
    }

    /// What `wrangler deploy` does after its upload, done for the version
    /// live: the version read back; each container application the rendered
    /// config names (the Computer's, a SimpleX door's) checked as wrangler
    /// checks it (it applies no setting of ours: the rendered config names
    /// none, `worker_config`); the triggers deployed.
    fn finish(&mut self, id: &str) -> Result<()> {
        let version = self.read_version(id)?;
        let rendered: Value = serde_json::from_str(&devstack::strip_comments(&fs::read_to_string(&self.config).with_context(|| format!("read {}", self.config.display()))?)).context("the rendered config is JSON")?;
        for class in container_classes(&rendered) {
            let binding = version["resources"]["bindings"].as_array().into_iter().flatten().find(|b| b["type"] == "durable_object_namespace" && b["class_name"] == class.as_str());
            let namespace = binding.and_then(|b| b["namespace_id"].as_str()).with_context(|| format!("the version binds no namespace of {class}, whose container the config names"))?;
            let (status, app) = self.api.call(reqwest::Method::GET, &format!("/containers/applications/{namespace}"), None).map_err(anyhow::Error::msg)?;
            anyhow::ensure!(status == 200, "the {class}'s container application: {}", crate::cloudflare::errors(status, &app));
            let app = &app["result"];
            anyhow::ensure!(
                app["scheduling_policy"] == "durable_object" && app["durable_objects"]["namespace_id"] == namespace,
                "the {class}'s container application is not its namespace's, scheduled by it ({app}): fix it by hand"
            );
        }
        let (status, _) = self.wrangler(&["triggers", "deploy"])?;
        anyhow::ensure!(status.success(), "wrangler triggers deploy: {status}");
        Ok(())
    }

    fn probe(&mut self) -> Result<crate::rollout::Probed> {
        self.probed("objects")
    }

    fn rollback(&mut self, to: &crate::rollout::Live) -> Result<()> {
        let message = format!("cargo xtask deploy: back to {}, the new release failed", to.release);
        let (status, _) = self.wrangler(&["rollback", &to.version, "--yes", "--message", &message])?;
        anyhow::ensure!(status.success(), "wrangler rollback {}: {status}", to.version);
        Ok(())
    }
}

impl Cloudflare<'_> {
    /// `GET /healthz/admin`: the admin Worker's probe of every object
    /// class, through the cell (cell/src/admin.rs).
    fn probe_admin(&self) -> Result<crate::rollout::Probed> {
        self.probed("admin")
    }

    /// `GET /healthz/<what>`, read as a probe (`rollout::probe_of`): its
    /// release named by its body and by the Worker that answered.
    fn probed(&self, what: &str) -> Result<crate::rollout::Probed> {
        let url = format!("{}/healthz/{what}", self.platform);
        let resp = self.http.get(&url).send().with_context(|| format!("GET {url}"))?;
        let status = resp.status().as_u16();
        let named = resp.headers().get("x-fragment-deploy").and_then(|v| v.to_str().ok()).map(str::to_string);
        let body: Value = resp.json().unwrap_or(Value::Null);
        Ok(crate::rollout::probe_of(status, &body, named.as_deref()))
    }
}

/// The schema a release's objects run, as the deploy names it
/// (`FRAGMENT_SCHEMA`): the first 16 hex digits of the SHA-256 of the
/// lock the compiled steps make (`fragment_core::migrate::host::
/// platform_lock`: every class's steps, applied to a new object), never of
/// the lock file, which a hand deploy's tree may hold stale, and of the
/// tag of the Worker's last Durable Object migration (`cell`'s
/// `migrations`): a class made, renamed or deleted changes what the
/// objects are with no step. The cell this deploy ships is built from the
/// same crates and config. A release is rolled back only to one of the
/// same (rollout.rs): an object that ran a newer step refuses older code
/// (docs/MODEL.md, Schemas), and older code has no class a newer migration
/// made.
pub(crate) fn schema_id(cell: &Value) -> Result<String> {
    let lock = fragment_core::migrate::host::platform_lock().map_err(|e| anyhow::anyhow!("the Durable Objects' steps do not apply to a new object: {e}"))?;
    let tag = cell["migrations"].as_array().and_then(|m| m.last()).and_then(|m| m["tag"].as_str()).context("cell/wrangler.jsonc's migrations end with a tag")?;
    Ok(fragment_core::blob::sha256_hex(format!("{lock}migration {tag}\n").as_bytes())[..16].to_string())
}

/// Runs `cmd` (no stdin) to its end, its output passed through to this
/// process's as it comes, and returns its status and the last
/// DEPLOY_KEPT_BYTES of each of its streams.
fn run_teed(cmd: &mut Command) -> std::io::Result<(ExitStatus, String)> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let (out, err) = (child.stdout.take().expect("stdout is piped"), child.stderr.take().expect("stderr is piped"));
    let out = std::thread::spawn(move || tee(out, std::io::stdout()));
    let err = std::thread::spawn(move || tee(err, std::io::stderr()));
    let status = child.wait()?;
    let mut kept = out.join().expect("the stdout tee does not panic")?;
    kept.extend(err.join().expect("the stderr tee does not panic")?);
    Ok((status, String::from_utf8_lossy(&kept).into_owned()))
}

/// Copies `from` to `to` to its end, keeping the last DEPLOY_KEPT_BYTES
/// (to twice that, between trims). A write that fails is dropped, never
/// the read: the child must never block on a pipe no one drains.
fn tee(mut from: impl Read, mut to: impl Write) -> std::io::Result<Vec<u8>> {
    let (mut kept, mut buf) = (Vec::new(), [0u8; 8192]);
    loop {
        let n = match from.read(&mut buf) {
            Ok(0) => return Ok(kept),
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        let _ = to.write_all(&buf[..n]).and_then(|()| to.flush());
        kept.extend_from_slice(&buf[..n]);
        if kept.len() > 2 * DEPLOY_KEPT_BYTES {
            kept.drain(..kept.len() - DEPLOY_KEPT_BYTES);
        }
    }
}

/// The waits before asking finite.chat again for the CLI release it
/// names, after a failed ask (`cli_release::shipped`, 15 s each at most).
const CLI_LOOKUP_AGAIN_AFTER_S: [u64; 2] = [5, 20];

/// The release a deploy makes: its id and when it was made.
struct Release {
    /// The published CLI release it names (`FRAGMENT_CLI_VERSION`): the one
    /// CI verified for these inputs, else the one finite.chat names as it
    /// deploys (`cli_release::shipped`), else none.
    cli_version: Option<String>,
    /// `FRAGMENT_DEPLOY_ID`: its commit, which is also its release, the one
    /// id every call between its Worker and its objects carries
    /// (fragment_core::release). A tree with changes not committed is
    /// marked with the deploy's second as well, so two such deploys of one
    /// commit are two releases, never one whose calls the other admits.
    id: String,
    /// `FRAGMENT_DEPLOYED_AT`: the deploy's second, which every such call
    /// carries too, so an object of the release before, refusing it,
    /// restarts onto this one (fragment_core::release `restarts`). A later
    /// deploy is a later second, a rollback's included.
    deployed_at: u64,
}

/// The release of the checkout at `root`, from its commit and the clock.
fn release_at(root: &Path) -> Result<Release> {
    let sha = short_commit(root, "HEAD")?;
    let dirty = Command::new("git").args(["status", "--porcelain"]).current_dir(root).output()?;
    release_of(&sha, !dirty.stdout.is_empty())
}

/// `rev`'s commit as a release names it: `git rev-parse --short=12`.
fn short_commit(root: &Path, rev: &str) -> Result<String> {
    let out = Command::new("git").args(["rev-parse", "--short=12", rev]).current_dir(root).output()?;
    anyhow::ensure!(out.status.success(), "git rev-parse {rev}");
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// A release of commit `sha` (whether its tree has changes too), now.
fn release_of(sha: &str, dirty: bool) -> Result<Release> {
    let at_s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs();
    let id = deploy_id(sha, dirty, at_s);
    anyhow::ensure!(fragment_core::release::valid(&id), "the deploy's id {id:?} is a release's (fragment_core::release::valid)");
    anyhow::ensure!(fragment_core::release::deployed(&at_s.to_string()) == Some(at_s), "the deploy's second {at_s} is a deploy time (fragment_core::release::deployed)");
    let cli_version = std::env::var("FRAGMENT_RELEASED_CLI_VERSION").ok().filter(|v| !v.is_empty());
    anyhow::ensure!(cli_version.as_deref().is_none_or(|v| fragment_core::release::cli_version(v).is_some()), "FRAGMENT_RELEASED_CLI_VERSION must be major.minor.patch");
    Ok(Release { id, deployed_at: at_s, cli_version })
}

/// A deploy's id from its commit, whether its tree has changes not
/// committed, and when it is made (seconds): `<sha>`, or `<sha>-dirty-<s>`.
fn deploy_id(sha: &str, dirty: bool, at_s: u64) -> String {
    if dirty {
        format!("{sha}-dirty-{at_s}")
    } else {
        sha.to_string()
    }
}

/// A file only its owner reads, removed when dropped.
struct SecretFile(PathBuf);

impl SecretFile {
    fn write(path: PathBuf, value: &Value) -> Result<SecretFile> {
        let _ = fs::remove_file(&path);
        let mut f = fs::OpenOptions::new().create_new(true).write(true).mode(0o600).open(&path)?;
        f.write_all(value.to_string().as_bytes())?;
        Ok(SecretFile(path))
    }
}

impl Drop for SecretFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// `cargo xtask stripe check|setup --config <file> [--branch <name>]
/// [--webhook-secret-file <path>]` (xtask/src/stripe.rs).
pub fn stripe(rest: &[String]) -> Result<()> {
    let usage = || anyhow::anyhow!("usage: cargo xtask stripe check|setup --config <file> [--branch <name>] [--webhook-secret-file <path>]");
    let (verb, rest) = rest.split_first().ok_or_else(usage)?;
    let (mut config, mut branch, mut secret_file) = (None, None, None);
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--config" => config = Some(PathBuf::from(it.next().ok_or_else(usage)?)),
            "--branch" => branch = Some(it.next().ok_or_else(usage)?.clone()),
            "--webhook-secret-file" => secret_file = Some(PathBuf::from(it.next().ok_or_else(usage)?)),
            _ => return Err(usage()),
        }
    }
    let d = load(&config.ok_or_else(usage)?)?;
    let n = names(&d, branch.as_deref())?;
    let st = d.stripe.as_ref().context("the config has no `stripe`: this deployment sells no seats")?;
    let key_file = st.key_file.as_deref().context("stripe.key_file names the account's restricted key's file, for xtask's own calls")?;
    let s = crate::stripe::Stripe::new(st.api.as_deref().unwrap_or("https://api.stripe.com"), &read_secret(key_file)?)?;
    let platform = format!("https://{}", n.platform_host);
    match verb.as_str() {
        "check" => {
            let wrong = crate::stripe::check(&s, &platform, st.portal.as_deref())?;
            if wrong.is_empty() {
                println!("stripe: {platform}'s prices, portal and webhook endpoint are as docs/billing.md wants them");
                return Ok(());
            }
            for w in &wrong {
                println!("  {w}");
            }
            bail!("stripe: {} thing(s) to fix", wrong.len())
        }
        "setup" => {
            let made = crate::stripe::setup(&s, &platform, st.portal.as_deref(), secret_file.as_deref())?;
            for p in &made.prices {
                println!("made the price {p}");
            }
            if let Some(p) = &made.portal {
                println!("made the portal configuration {p}: name it in the config's stripe.portal");
            }
            match (&made.endpoint, &secret_file) {
                (Some((id, file)), _) => println!(
                    "made the webhook endpoint {id} at {}: its signing secret is in {} (0600); store it: cargo xtask secret set {} --config <this config> --from-file {}",
                    crate::stripe::endpoint_url(&platform),
                    file.display(),
                    st.webhook_secret,
                    file.display()
                ),
                (None, None) if branch.is_none() => println!("no endpoint made: name --webhook-secret-file <path> for its signing secret"),
                _ => {}
            }
            Ok(())
        }
        _ => Err(usage()),
    }
}

pub fn deploy(rest: &[String]) -> Result<()> {
    deploy_with(args(rest)?, None)
}

fn deploy_with(args: Args, preview: Option<preview::Publish>) -> Result<()> {
    let Args { config, branch, pinned_only: pinned, preview_images, no_build } = args;
    let root = devstack::repo_root();
    let build = devstack::cell_dir().join("build");
    let mut shipped = Shipped::of(no_build, &root, &build)?;
    let mut d = load(&config)?;
    if let Some(request) = &preview {
        let branch = branch.as_deref().filter(|b| preview::managed_branch(b)).context("expected a managed preview branch")?;
        anyhow::ensure!(pinned && preview_images.is_empty() && d.test_secret_file.is_some(), "expected a pinned branch preview with test levers");
        d = preview::branch_settings(d, branch)?;
        request.check(&root)?;
    }
    for (name, digest) in &preview_images {
        preview_image(&mut d, name, digest)?;
    }
    if pinned {
        pinned_only(&d)?;
    }
    let n = names(&d, branch.as_deref())?;
    egress_allow(&d, &n)?;
    // the two local files are read before anything is built or made
    let dns_token = d.dns_token_file.as_deref().map(read_secret).transpose()?;
    let test_secret = test_secret_file(&d, branch.as_deref())?.map(read_test_secret).transpose()?;
    if let Some(p) = &d.default_plan {
        anyhow::ensure!(matches!(p.as_str(), "guest" | "seat" | "seat_always_on"), "default_plan is guest, seat or seat_always_on, not {p:?}");
    }
    anyhow::ensure!(d.ai_gateway.as_deref() != Some("default"), "ai_gateway names the deployment's own gateway: `default` makes one that logs");
    let bound = bound_for(&d, branch.as_deref())?;
    let tools = devstack::Tools::locate()?;
    // Cloudflare's API beside wrangler, with its token: the images, the
    // Worker's deployments (rollout.rs)
    let mut api = crate::cloudflare::Api::from_env(&d.account_id)?;
    // and every store secret the Worker is bound to is there (read-only)
    let store = preflight(&tools, &d, &config, &bound)?;
    println!("secrets: the {} the config names are in the account's Secrets Store {} ({})", named_secrets(&bound).len(), store.name, store.id);
    // and every image it pins ready on Cloudflare's network, before anything
    // is built or changed: wrangler waits 15 minutes and no longer
    // (prepare.rs)
    let pinned = pinned_images(&d);
    if !pinned.is_empty() {
        crate::prepare::until_ready(&mut api, &mut crate::prepare::Wall::new(), &pinned, crate::prepare::DEPLOY_LIMIT)
            .context("deploy: refused before anything was built or changed; deploy again once the image is ready")?;
    }
    if let Shipped::Builds = shipped {
        if preview.as_ref().is_some_and(|p| p.profile == crate::build::Profile::Dev) {
            shipped = Shipped::PreviewDev(crate::build::cell_mark(crate::build::Profile::Dev)?);
        } else {
            crate::build()?;
        }
    }
    // before the config is rendered and anything remote changes
    let mut release = shipped.release(&root, &build)?;
    if let Some(request) = &preview {
        release.id = request.check(&root)?;
    }
    // CI released no CLI for these inputs: the one finite.chat ships now,
    // so this deployment's `/cli/` install still fetches an exact published
    // release (a production deploy whose release failed keeps the one
    // before). Asked again after a failure, as none named holds until the
    // next deploy: then that install answers 404, which the run says.
    if release.cli_version.is_none() {
        let mut named = crate::cli_release::shipped();
        for wait_s in CLI_LOOKUP_AGAIN_AFTER_S {
            if named.is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_secs(wait_s));
            named = crate::cli_release::shipped();
        }
        match named {
            Ok(v) => {
                println!("deploy: CLI {v}, the release finite.chat names (CI released none for these inputs)");
                release.cli_version = Some(v);
            }
            Err(e) => println!("::warning title=No CLI release named::this deployment names no CLI release, so its /cli/ install answers 404 until the next deploy: {e:#}"),
        }
    }
    let deploy_id = &release.id;
    let dir = devstack::repo_root().join("target/deploy").join(&n.cell);
    fs::create_dir_all(&dir)?;
    let cell = worker_config(&d, &n, &store.id, &release, &devstack::repo_root())?;
    let cell_config = dir.join("cell.json");
    fs::write(&cell_config, serde_json::to_string_pretty(&cell)?)?;
    let admin = admin_config(&d, &cell, &n, &store.id, &devstack::repo_root())?;
    let admin_config = dir.join("admin.json");
    fs::write(&admin_config, serde_json::to_string_pretty(&admin)?)?;
    let admin_made = script_exists(&api, &n.admin)?;
    let mut cleaner = cleaner_config(&cell, &n, &devstack::repo_root())?;
    if preview.is_some() {
        // No public route. A managed preview verifies this binding via the
        // Worker settings API alongside the cell and admin health probes.
        cleaner["vars"] = json!({"FRAGMENT_DEPLOY_ID": deploy_id});
    }
    let cleaner_config = dir.join("cleaner.json");
    fs::write(&cleaner_config, serde_json::to_string_pretty(&cleaner)?)?;
    let platform_url = format!("https://{}", n.platform_host);

    println!("deploying {} ({deploy_id}) to {platform_url}", n.cell);
    match &dns_token {
        Some(token) => crate::dns::ensure(token, &d.account_id, &n.dns)?,
        None => println!("dns: no dns_token_file, so these must be proxied by hand: {}", n.dns.iter().map(|w| w.name.as_str()).collect::<Vec<_>>().join(", ")),
    }
    ensure(wrangler(&tools, &d.account_id)?.args(["r2", "bucket", "create", &n.bucket]), "the bucket")?;
    if d.migrations.is_some() {
        // the move's stages, and the rules that expire them should its own
        // deletion miss one (set whole each deploy: idempotent)
        ensure(wrangler(&tools, &d.account_id)?.args(["r2", "bucket", "create", &n.stage]), "the move's stage bucket")?;
        let rules = dir.join("stage-lifecycle.json");
        fs::write(&rules, stage_lifecycle().to_string())?;
        let rules = rules.to_string_lossy().into_owned();
        ensure(wrangler(&tools, &d.account_id)?.args(["r2", "bucket", "lifecycle", "set", &n.stage, "--file", &rules, "--force"]), "the move's stage bucket's lifecycle rules")?;
        stage_is_private(&api, &n.stage)?;
    }
    for q in [&n.dead, &n.deliveries, &n.ledger] {
        ensure(wrangler(&tools, &d.account_id)?.args(["queues", "create", q]), "a queue")?;
    }
    // the release's build, finished, as wrangler reads it: never one a
    // `cargo xtask dev` rebuilt meanwhile, and none rebuilds it until every
    // try has read it (devstack's built.rs)
    let reading = devstack::built::reading(&build)?;
    shipped.check(&root, &build)?;
    if let Some(request) = &preview {
        anyhow::ensure!(request.check(&root)? == *deploy_id, "branch preview changed before upload");
    }
    // the disks' cleaner Worker first, whole, before anything the release
    // before can't undo (a branch's Stripe endpoint made anew, below): it
    // binds the bucket alone, and the cell binds it. An older cell calls it
    // as a newer, the same pass (cleaner.rs `Clean`)
    deploy_whole(&tools, &d.account_id, &cleaner_config, &n.cleaner).map_err(|e| anyhow::anyhow!("deploy: the cleaner Worker: {e:#}; the cell binds it, so the cell was not deployed: nothing of it changed"))?;
    let mut deploy_cell = wrangler(&tools, &d.account_id)?;
    deploy_cell.arg("deploy").arg("-c").arg(&cell_config);
    // a branch's own Stripe webhook endpoint, made anew (decision 58): its
    // secret is a Worker secret, as the test secret is
    let webhook = match (makes_endpoint(&d, branch.as_deref()), &d.stripe) {
        (true, Some(st)) => {
            let key = read_secret(st.key_file.as_deref().expect("makes_endpoint checked it"))?;
            let s = crate::stripe::Stripe::new(st.api.as_deref().unwrap_or("https://api.stripe.com"), &key)?;
            let secret = crate::stripe::branch_endpoint(&s, &platform_url)?;
            println!("stripe: made {}'s own webhook endpoint (its secret a Worker secret)", crate::stripe::endpoint_url(&platform_url));
            Some(secret)
        }
        _ => None,
    };
    // a preview's levers (cell/src/levers.rs) and its Stripe endpoint's
    // secret, a branch's alone (checked above), are the Worker secrets left
    let mut worker_secrets = serde_json::Map::new();
    if let Some(secret) = &test_secret {
        assert!(n.label_suffix.is_some(), "only a branch deployment takes a test secret");
        worker_secrets.insert("FRAGMENT_TEST_SECRET".into(), json!(secret));
    }
    if let Some(secret) = &webhook {
        assert!(n.label_suffix.is_some(), "only a branch deployment makes its endpoint");
        worker_secrets.insert("FRAGMENT_STRIPE_WEBHOOK".into(), json!(secret));
    }
    let admin_secrets = admin_worker_secrets(&worker_secrets);
    let test_secrets = match worker_secrets.is_empty() {
        false => {
            let file = SecretFile::write(dir.join("cell-secrets.json"), &Value::Object(worker_secrets))?;
            deploy_cell.arg("--secrets-file").arg(&file.0);
            Some(file)
        }
        true => None,
    };
    if !admin_made {
        let bare = dir.join("admin-bare.json");
        fs::write(&bare, serde_json::to_string_pretty(&admin_bare(&admin))?)?;
        println!("deploy: no admin Worker {} yet: making it with no object binding first, so the cell may bind it", n.admin);
        deploy_whole(&tools, &d.account_id, &bare, &n.admin).map_err(|e| anyhow::anyhow!("deploy: the admin Worker could not be made: {e:#}; the cell binds it, so the cell was not deployed: nothing of it changed"))?;
    }
    // `wrangler deploy` on: finished, verified at every object class, or
    // the release before back (rollout.rs)
    let mut platform = Cloudflare {
        api,
        tools: &tools,
        script: n.cell.clone(),
        config: cell_config.clone(),
        deploy: deploy_cell,
        platform: platform_url.clone(),
        http: reqwest::blocking::Client::builder().timeout(Duration::from_secs(20)).build()?,
    };
    // a branch's Stripe endpoint made anew deleted the one before, whose
    // signing secret the release before holds: no rollback restores it
    let rollback = match &webhook {
        Some(_) => Err(format!("this deploy made {}'s Stripe webhook endpoint anew and deleted the one before, whose signing secret the release before holds: rolled back, every webhook would fail its signature", crate::stripe::endpoint_url(&platform_url))),
        None => Ok(()),
    };
    let outcome = crate::rollout::run(&mut platform, &mut crate::prepare::Wall::new(), deploy_id, &schema_id(&cell)?, rollback)?;
    drop(test_secrets);
    outcome.result()?;
    // The admin Worker, from the same build and release, once every object
    // class answers the cell's: not atomic with the cell's, which is
    // (docs/technical-debt-ledger.md, "The admin Worker deploys after the
    // cell"). It failing fails the job, and leaves only the operators'
    // routes down (refused as `deploying`) until the next deploy.
    let behind = |why: String| anyhow::anyhow!("deploy: the cell is deployed and every object class answers {deploy_id}, but the admin Worker {} is not: {why}. Only the operators' routes are down until a deploy finishes it: deploy again", n.admin);
    let mut deploy_admin = wrangler(&tools, &d.account_id)?;
    deploy_admin.arg("deploy").arg("-c").arg(&admin_config);
    let admin_secrets = match admin_secrets.is_empty() {
        false => {
            let file = SecretFile::write(dir.join("admin-secrets.json"), &Value::Object(admin_secrets))?;
            deploy_admin.arg("--secrets-file").arg(&file.0);
            Some(file)
        }
        true => None,
    };
    let (status, _) = run_teed(&mut deploy_admin).context("could not start wrangler deploy for the admin Worker")?;
    drop(admin_secrets);
    if !status.success() {
        return Err(behind(format!("wrangler deploy {status}")));
    }
    drop(reading);
    crate::rollout::admin_verified(&mut || platform.probe_admin(), &mut crate::prepare::Wall::new(), deploy_id).map_err(behind)?;
    println!("deployed {deploy_id}, every object class answering it:");
    println!("  the platform  {platform_url}/  (sign-in redirect: {platform_url}/auth/callback)");
    if test_secret.is_some() {
        println!("  test levers   on (test_secret_file): cargo xtask e2e --hosted --config <this config> --branch {}", branch.as_deref().unwrap_or(""));
    }
    println!("  fragments     https://<name>{}.{}/", n.label_suffix.as_deref().unwrap_or(""), n.suffix);
    println!("  objects       curl -s {platform_url}/healthz/objects");
    println!("  admin         {platform_url}/admin  (its Worker {}: curl -s {platform_url}/healthz/admin)", n.admin);
    println!("  cleaner       its Worker {}, the disks' (no route)", n.cleaner);
    Ok(())
}

/// The platform Worker's config, rendered from the deployment's and the
/// checked-in one (`root`'s `cell/`), its store secrets bound by name in
/// the store `store_id`. No value of a secret is in it.
fn worker_config(d: &Deployment, n: &Names, store_id: &str, release: &Release, root: &Path) -> Result<Value> {
    let bound = bound_for(d, n.label_suffix.as_deref())?;
    let platform_url = format!("https://{}", n.platform_host);
    let mut cell = devstack::read_config(&root.join("cell"))?;
    let schema = schema_id(&cell)?;
    let c = cell.as_object_mut().context("cell/wrangler.jsonc is an object")?;
    c.remove("build");
    c.insert("name".into(), json!(n.cell));
    c.insert("main".into(), json!(root.join("cell/entry.mjs")));
    // the release's files the build wrote (build.rs), uploaded with the
    // Worker: from the config written under target/deploy, by its path
    let assets = c.get_mut("assets").and_then(Value::as_object_mut).context("cell/wrangler.jsonc names the cell's Static Assets")?;
    let dir = assets.get("directory").and_then(Value::as_str).context("the cell's Static Assets name their directory")?;
    let dir = root.join("cell").join(dir);
    assets.insert("directory".into(), json!(dir));
    c.insert("workers_dev".into(), json!(false));
    c.insert("preview_urls".into(), json!(false));
    // logs, never traces: a trace records each fetch's URL and query
    // (Cloudflare's spans and attributes), and a job's fetch carries a
    // secret filled into its URL (docs/secrets.md). Pinned off, so a
    // compatibility date that turns tracing on with `enabled` (Cloudflare's
    // stated plan) cannot start keeping them (#814). Cloudflare's own
    // record of each request only where the deployment asks for it
    // (`request_logs`); our own lines always.
    c.insert("observability".into(), json!({ "enabled": true, "logs": { "enabled": true, "invocation_logs": d.request_logs }, "traces": { "enabled": false } }));
    c.insert("routes".into(), json!(n.routes.iter().map(|r| json!({ "pattern": r.pattern, "zone_name": r.zone })).collect::<Vec<_>>()));
    c.insert("workflows".into(), json!([{ "name": n.jobs, "binding": "JOBS", "class_name": "Job" }]));
    let mut buckets = vec![json!({ "binding": "BLOBS", "bucket_name": n.bucket })];
    if d.migrations.is_some() {
        buckets.push(json!({ "binding": "STAGE", "bucket_name": n.stage }));
    }
    c.insert("r2_buckets".into(), json!(buckets));
    // every queue the checked-in config names, renamed for this deployment
    let renamed = |q: &Value| -> Result<Value> {
        match q.as_str() {
            Some("fragment-deliveries") => Ok(json!(n.deliveries)),
            Some("fragment-deliveries-dead") => Ok(json!(n.dead)),
            Some("fragment-ledger") => Ok(json!(n.ledger)),
            other => bail!("cell/wrangler.jsonc names a queue this deploy does not know: {other:?}"),
        }
    };
    let queues = &mut c["queues"];
    for list in ["producers", "consumers"] {
        for q in queues[list].as_array_mut().context("cell/wrangler.jsonc lists its queues")? {
            q["queue"] = renamed(&q["queue"])?;
            if !q["dead_letter_queue"].is_null() {
                q["dead_letter_queue"] = renamed(&q["dead_letter_queue"])?;
            }
        }
    }
    // the SimpleX door's container, taken out to be put back with the
    // deployment's own image, or left out: the computers' is the first
    let containers = c["containers"].as_array_mut().context("cell/wrangler.jsonc lists its containers")?;
    let door = containers.iter().position(|x| x["class_name"] == DOOR_CLASS).map(|i| containers.remove(i)).context("cell/wrangler.jsonc names the SimpleX door's container")?;
    // the deployment's own images in place of the e2e's stubs, or none: one
    // built from the tree, or kept at its digest
    match &d.computers {
        Some(computers) => {
            let container = &mut c["containers"][0];
            let mut images = serde_json::Map::new();
            for (name, image) in &computers.images {
                let mut i = json!(image);
                if let Image::Built(b) = image {
                    i["dockerfile"] = json!(root.join(&b.dockerfile));
                    i["build_context"] = json!(root.join(&b.build_context));
                }
                images.insert(name.clone(), i);
            }
            container["images"] = Value::Object(images);
            // no setting wrangler applies to its container application after
            // the Worker's upload (observability, ssh, flags): a deploy
            // whose Worker is live finishes without them (rollout.rs)
            let keys: Vec<&String> = container.as_object().context("the container is an object")?.keys().collect();
            anyhow::ensure!(keys.iter().all(|k| ["class_name", "scheduling_policy", "images"].contains(&k.as_str())), "cell/wrangler.jsonc's container names {keys:?}: one with settings wrangler applies after the upload is no deploy rollout.rs finishes");
        }
        None => {
            c.remove("containers");
        }
    }
    if let Some(doors) = &d.doors {
        let mut door = door;
        let mut image = json!(doors.image);
        if let Image::Built(b) = &doors.image {
            image["dockerfile"] = json!(root.join(&b.dockerfile));
            image["build_context"] = json!(root.join(&b.build_context));
        }
        door["images"] = json!({ "door": image });
        let keys: Vec<&String> = door.as_object().context("the door's container is an object")?.keys().collect();
        anyhow::ensure!(keys.iter().all(|k| ["class_name", "scheduling_policy", "images"].contains(&k.as_str())), "cell/wrangler.jsonc's door container names {keys:?}: one with settings wrangler applies after the upload is no deploy rollout.rs finishes");
        match c.get_mut("containers").and_then(|x| x.as_array_mut()) {
            Some(containers) => containers.push(door),
            None => {
                c.insert("containers".into(), json!([door]));
            }
        }
    }
    let mut vars = json!({
        "FRAGMENT_DEPLOY_ID": release.id,
        "FRAGMENT_DEPLOYED_AT": release.deployed_at.to_string(),
        // read back by the next deploy, which goes back to this release only at its schema (rollout.rs)
        "FRAGMENT_SCHEMA": schema,
        "FRAGMENT_HOST_SUFFIX": n.suffix,
        "FRAGMENT_PLATFORM_URL": platform_url,
        "CODESTORAGE_ORG": d.codestorage.org,
    });
    let v = vars.as_object_mut().expect("an object");
    if let Some(version) = &release.cli_version {
        v.insert("FRAGMENT_CLI_VERSION".into(), json!(version));
    }
    if let Some(s) = &n.label_suffix {
        v.insert("FRAGMENT_HOST_LABEL_SUFFIX".into(), json!(s));
    }
    if let Some(p) = &n.repo_prefix {
        v.insert("CODESTORAGE_REPO_PREFIX".into(), json!(p));
    }
    if let Some(api) = &d.codestorage.api {
        v.insert("CODESTORAGE_API_URL".into(), json!(api));
    }
    v.extend(config_vars(d)?);
    if let Some(allow) = egress_allow(d, n)? {
        v.insert("FRAGMENT_EGRESS_ALLOW".into(), json!(allow));
    }
    // the account whose logs the glance reads, with the key bound beside
    // it, and this deployment's Worker, whose lines alone it counts
    if d.observability_read.is_some() {
        v.insert("FRAGMENT_ACCOUNT_ID".into(), json!(d.account_id));
        v.insert("FRAGMENT_WORKER_NAME".into(), json!(n.cell));
    }
    vars_fit(v)?;
    c.insert("vars".into(), vars);
    anyhow::ensure!(!c.contains_key("secrets_store_secrets"), "cell/wrangler.jsonc binds no secrets of its own: a deployment's are bound here");
    c.insert("secrets_store_secrets".into(), devstack::store::bindings_json(store_id, &bound.cell()));
    // its `ADMIN` and `CLEANER` bindings name this deployment's Workers, never another's
    devstack::pair_admin(&mut cell, &mut devstack::read_admin_config(&root.join("cell"))?, &n.admin)?;
    devstack::pair_cleaner(&mut cell, &mut devstack::read_cleaner_config(&root.join("cell"))?, &n.cleaner)?;
    if !d.preview_oauth.is_empty() {
        let branch = n.label_suffix.as_deref().and_then(|s| s.strip_prefix("--")).context("expected a Branch Preview")?;
        cell["services"].as_array_mut().context("expected service bindings")?.push(json!({
            "binding": "PREVIEW_CALLBACKS", "service": "fragment-branch-connections",
            "entrypoint": "Register", "props": {"branch":branch}
        }));
    }
    Ok(cell)
}

/// The cell's variables its deployment's config alone says: all but its
/// release's, its names' (`Names`), its egress allowlist (checked against
/// them) and its logs' account. `checked` writes them too, so a config
/// whose variable Cloudflare would refuse is refused before it merges.
fn config_vars(d: &Deployment) -> Result<serde_json::Map<String, Value>> {
    let mut v = serde_json::Map::new();
    if !d.operators.is_empty() {
        v.insert("FRAGMENT_OPERATORS".into(), json!(d.operators.join(",")));
    }
    if !d.allowed_emails.is_empty() {
        let emails = fragment_core::registry::allowlist::normalize_list(&d.allowed_emails)
            .map_err(|e| anyhow::anyhow!("allowed_emails: {e}"))?;
        v.insert("FRAGMENT_ALLOWED_EMAILS".into(), json!(emails.join(",")));
    }
    if let Some(m) = &d.migrations {
        anyhow::ensure!(fragment_core::npub::parse(&m.mover).is_some(), "migrations.mover is the mover's npub, not {:?}", m.mover);
        anyhow::ensure!(m.cutoff_ms.is_none_or(|c| c > 0), "migrations.cutoff_ms is ms since the epoch");
        v.insert("FRAGMENT_MIGRATIONS_MOVER".into(), json!(m.mover));
        if let Some(c) = m.cutoff_ms {
            v.insert("FRAGMENT_MIGRATIONS_CUTOFF_MS".into(), json!(c.to_string()));
        }
    }
    if let Some(g) = &d.ai_gateway {
        v.insert("AI_GATEWAY_ID".into(), json!(g));
    }
    if let Some(p) = &d.default_plan {
        v.insert("FRAGMENT_DEFAULT_PLAN".into(), json!(p));
    }
    if let Some(u) = &d.support_url {
        v.insert("FRAGMENT_SUPPORT_URL".into(), json!(u));
    }
    if let Some(c) = &d.changelog_fragment {
        v.insert("FRAGMENT_CHANGELOG_FRAGMENT".into(), json!(c.trim()));
    }
    if let Some(n) = d.upload_max_bytes {
        v.insert("FRAGMENT_UPLOAD_MAX_BYTES".into(), json!(n.to_string()));
    }
    if d.platform_agents {
        v.insert("FRAGMENT_PLATFORM_AGENTS".into(), json!("on"));
    }
    if let Some(f) = &d.mail_from {
        v.insert("FRAGMENT_MAIL_FROM".into(), json!(f.trim()));
    }
    if let Some(dom) = &d.inbound_email_domain {
        v.insert("FRAGMENT_INBOUND_EMAIL_DOMAIN".into(), json!(dom.trim().trim_start_matches('.').to_ascii_lowercase()));
    }
    if let Some(prefix) = &d.inbound_email_prefix {
        v.insert("FRAGMENT_INBOUND_EMAIL_PREFIX".into(), json!(prefix.trim().to_ascii_lowercase()));
    }
    if let Some(s) = &d.stripe {
        if let Some(p) = &s.portal {
            v.insert("FRAGMENT_STRIPE_PORTAL".into(), json!(p));
        }
        if s.tax == Some(false) {
            v.insert("FRAGMENT_STRIPE_TAX".into(), json!("off"));
        }
    }
    if let (Some(models), _) = models_of(d)? {
        v.insert("FRAGMENT_MODELS".into(), Value::String(models.to_string()));
    }
    if let Some(computers) = &d.computers {
        v.insert("FRAGMENT_COMPUTER_IMAGE".into(), json!(computers.default_image));
        v.insert("FRAGMENT_COMPUTER_PIN".into(), json!(CLOUDFLARE_PIN));
        if let Some(ms) = computers.unsaved_max_ms {
            v.insert("FRAGMENT_COMPUTER_UNSAVED_MAX_MS".into(), json!(ms.to_string()));
        }
        if !computers.disks.is_empty() {
            v.insert("FRAGMENT_COMPUTER_DISKS".into(), json!(computers.disks.join(",")));
        }
        if computers.disk_cleaner == Some(DiskCleaner::Delete) {
            v.insert("FRAGMENT_DISK_CLEANER".into(), json!("delete"));
        }
    }
    // the catalog in parts, each a variable's (`catalog::part_var`)
    let (catalog, _) = catalog_of(d)?;
    if !d.preview_oauth.is_empty() {
        let mut callbacks = BTreeMap::new();
        for name in &d.preview_oauth {
            anyhow::ensure!(catalog.get(name).is_some_and(|p| p.connection_oauth.is_some()), "preview_oauth needs a configured OAuth connection: {name}");
            anyhow::ensure!(callbacks.insert(name, preview::shared_callback(name)).is_none(), "duplicate preview_oauth provider: {name}");
        }
        v.insert("FRAGMENT_PREVIEW_CALLBACKS".into(), json!(serde_json::to_string(&callbacks)?));
    }
    for (i, part) in catalog.parts(WORKER_VAR_MAX_BYTES).map_err(|e| anyhow::anyhow!("providers: {e}"))?.into_iter().enumerate() {
        v.insert(fragment_core::catalog::part_var(i + 1), Value::String(part));
    }
    if let Some(version) = d.price_book_version {
        v.insert("FRAGMENT_PRICE_BOOK_VERSION".into(), json!(version.to_string()));
    }
    if let Some(c) = &d.connectors {
        v.insert("FRAGMENT_CONNECTORS".into(), json!(serde_json::to_string(c)?));
    }
    // no door's container deployed (`worker_config`), so the cell offers no
    // SimpleX (cell/src/config.rs `doors`)
    if d.doors.is_none() {
        v.insert("FRAGMENT_DOORS".into(), json!("off"));
    }
    if let Some(h) = &d.private_homes {
        let listed = serde_json::to_string(&h.homes)?;
        fragment_core::private_home::parse_homes(&listed).map_err(|e| anyhow::anyhow!("private_homes.homes: {e}"))?;
        v.insert("FRAGMENT_PRIVATE_HOMES".into(), json!(listed));
    }
    vars_fit(&v)?;
    Ok(v)
}

/// Each of a Worker's variables within `WORKER_VAR_MAX_BYTES`, or the first
/// past it refused, named: Cloudflare refuses the upload (code 10054).
fn vars_fit(vars: &serde_json::Map<String, Value>) -> Result<()> {
    for (name, value) in vars {
        let bytes = match value {
            Value::String(s) => s.len(),
            other => other.to_string().len(),
        };
        if bytes > WORKER_VAR_MAX_BYTES {
            bail!("the Worker variable {name} is {bytes} bytes, past the {WORKER_VAR_MAX_BYTES} one may hold (Cloudflare's limit is 5 KB a variable: developers.cloudflare.com/workers/platform/limits)");
        }
    }
    Ok(())
}

/// The admin Worker's config (cell/wrangler.admin.jsonc), rendered beside
/// the cell's (`cell`, `worker_config`'s): the cell's objects, bound in the
/// cell's script (devstack `pair_admin`), and the cell's variables whole,
/// its release among them, so the objects admit its calls and its
/// settings are the cell's (cell/src/config.rs reads both from one set);
/// no route, no workers.dev or preview URL: the cell's binding alone
/// reaches it. Its store secrets (`Bound::admin`: the logs' read key) are
/// bound in the store `store_id`, and are the cell's no more.
fn cell_for_pairing(cell: &Value) -> Value {
    let mut base = cell.clone();
    if let Some(services) = base.get_mut("services").and_then(Value::as_array_mut) {
        services.retain(|s| {
            !(s["binding"] == "PREVIEW_CALLBACKS"
                && s["service"] == "fragment-branch-connections"
                && s["entrypoint"] == "Register")
        });
    }
    base
}

fn admin_config(d: &Deployment, cell: &Value, n: &Names, store_id: &str, root: &Path) -> Result<Value> {
    let mut cell = cell_for_pairing(cell);
    let mut admin = devstack::read_admin_config(&root.join("cell"))?;
    devstack::pair_admin(&mut cell, &mut admin, &n.admin)?;
    let a = admin.as_object_mut().context("cell/wrangler.admin.jsonc is an object")?;
    let main = a.get("main").and_then(Value::as_str).context("cell/wrangler.admin.jsonc names its main")?;
    a.insert("main".into(), json!(root.join("cell").join(main)));
    a.insert("workers_dev".into(), json!(false));
    a.insert("preview_urls".into(), json!(false));
    a.insert("observability".into(), cell["observability"].clone());
    a.insert("vars".into(), cell["vars"].clone());
    anyhow::ensure!(a.get("vars").is_some_and(Value::is_object) && a.get("observability").is_some_and(Value::is_object), "the cell's config is rendered first");
    let bound = bound_for(d, n.label_suffix.as_deref())?;
    if !bound.admin().is_empty() {
        a.insert("secrets_store_secrets".into(), devstack::store::bindings_json(store_id, &bound.admin()));
    }
    Ok(admin)
}

/// The disks' cleaner Worker's config (cell/wrangler.cleaner.jsonc), rendered
/// beside the cell's (`cell`, rendered first): the cell's compatibility date
/// and its blobs' bucket alone (devstack `pair_cleaner`), and its logs as
/// the cell's. No route, variable or secret: it reads none.
fn cleaner_config(cell: &Value, n: &Names, root: &Path) -> Result<Value> {
    let mut cell = cell_for_pairing(cell);
    let mut cleaner = devstack::read_cleaner_config(&root.join("cell"))?;
    devstack::pair_cleaner(&mut cell, &mut cleaner, &n.cleaner)?;
    let c = cleaner.as_object_mut().context("cell/wrangler.cleaner.jsonc is an object")?;
    let main = c.get("main").and_then(Value::as_str).context("cell/wrangler.cleaner.jsonc names its main")?;
    c.insert("main".into(), json!(root.join("cell").join(main)));
    c.insert("workers_dev".into(), json!(false));
    c.insert("preview_urls".into(), json!(false));
    c.insert("observability".into(), cell["observability"].clone());
    anyhow::ensure!(c.get("observability").is_some_and(Value::is_object), "the cell's config is rendered first");
    Ok(cleaner)
}

/// The admin Worker as a first deploy uploads it, before the cell binds
/// it: Cloudflare refuses a binding to a Worker that does not exist, the
/// cell's to the admin and the admin's to the cell's classes alike, so on
/// a deployment that has no admin Worker yet (a new one; one deployed
/// before it was split) it is made with no object binding, and the cell's
/// deploy may then bind it. Its routes fail until the deploy binds its
/// objects, after the cell's.
fn admin_bare(admin: &Value) -> Value {
    let mut bare = admin.clone();
    bare.as_object_mut().expect("a rendered config is an object").remove("durable_objects");
    bare
}

/// The Worker secrets the admin Worker is given beside the cell's: a
/// preview's test secret alone, so that the admin, as the cell, knows a
/// test fleet (`Config::test_hooks`): its mail to an e2e person's address
/// goes nowhere rather than to the real provider (cell/src/mail.rs). The
/// Stripe endpoint's secret is the cell's alone: no admin route reads it.
fn admin_worker_secrets(cell: &serde_json::Map<String, Value>) -> serde_json::Map<String, Value> {
    cell.iter().filter(|(k, _)| k.as_str() == "FRAGMENT_TEST_SECRET").map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// Whether the account has a Worker named `script` (its deployments read).
fn script_exists(api: &crate::cloudflare::Api, script: &str) -> Result<bool> {
    let (status, body) = api.call(reqwest::Method::GET, &format!("/workers/scripts/{script}/deployments"), None).map_err(anyhow::Error::msg)?;
    match status {
        404 => Ok(false),
        200 if body["success"] == true => Ok(true),
        _ => bail!("the Worker {script}'s deployments: {}", crate::cloudflare::errors(status, &body)),
    }
}

/// `cargo xtask e2e --hosted --config <file> --branch <b> [--only … |
/// --except …] [--dry-run | --sweep [<run>] | --sweep-all] [--max-paid-calls
/// <n>] [--upgrade-from <image>]`: the suite's
/// own arguments for that branch deployment, from its config: the zone, the
/// test secret's file (named, never read here), and what the deployment
/// offers (computers, models). A deployment of its own is refused: the
/// hosted lane runs on a preview. `--upgrade-from` names one of the
/// config's images other than its default, the one an upgrade starts from
/// (docs/computers.md, "Preview and production").
pub fn hosted_e2e_args(rest: &[String]) -> Result<Vec<String>> {
    let usage = || {
        anyhow::anyhow!(
            "usage: cargo xtask e2e --hosted --config <file> --branch <name> [--only <section>[,...] | --except <section>[,...]] [--dry-run | --sweep [<run>] | --sweep-all] [--max-paid-calls <n>] [--operator-key-file <file>] [--upgrade-from <image>]"
        )
    };
    let (mut config, mut branch, mut passed, mut operator_key_file, mut upgrade_from) = (None, None, vec![], None, None);
    let mut it = rest.iter().peekable();
    // bounded: each pass takes one argument at least
    while let Some(a) = it.next() {
        match a.as_str() {
            "--hosted" => {}
            "--config" => config = Some(PathBuf::from(it.next().ok_or_else(usage)?)),
            "--branch" => branch = Some(it.next().ok_or_else(usage)?.clone()),
            // an operator key's file (`fragment operator key` makes one): the
            // runner reads it by path; the deployment lists its npub
            "--operator-key-file" => operator_key_file = Some(PathBuf::from(it.next().ok_or_else(usage)?)),
            "--upgrade-from" => upgrade_from = Some(it.next().ok_or_else(usage)?.clone()),
            "--only" | "--except" | "--max-paid-calls" => {
                passed.push(a.clone());
                passed.push(it.next().ok_or_else(usage)?.clone());
            }
            "--dry-run" | "--sweep-all" => passed.push(a.clone()),
            // the run it names, when the next argument is not another flag
            // (the suite checks it is one)
            "--sweep" => {
                passed.push(a.clone());
                passed.extend(it.next_if(|next| !next.starts_with("--")).cloned());
            }
            _ => return Err(usage()),
        }
    }
    let (config, branch) = (config.ok_or_else(usage)?, branch.ok_or_else(usage)?);
    let d = load(&config)?;
    // a deployment of its own takes no --branch: production never runs it
    let n = names(&d, Some(&branch)).context("the hosted lane runs on a branch deployment (a preview)")?;
    // a branch's suffix is its zone
    let mut args = vec!["--hosted".to_string(), "--zone".into(), n.suffix, "--branch".into(), branch.clone()];
    if let Some(file) = test_secret_file(&d, Some(&branch))? {
        args.extend(["--secret-file".to_string(), expand(file).to_string_lossy().into_owned()]);
    }
    // the run reads the key, and checks it is one of these
    if let Some(file) = &operator_key_file {
        anyhow::ensure!(!d.operators.is_empty(), "--operator-key-file names a key the deployment's operators list: its config's operators are empty");
        args.extend(["--operator-key-file".to_string(), expand(file).to_string_lossy().into_owned(), "--operators".into(), d.operators.join(",")]);
    }
    // its new computers on disks: the default image's are (`disks`)
    let disks = d.computers.as_ref().is_some_and(|c| c.disks.contains(&c.default_image));
    let offers: Vec<&str> = [(d.computers.is_some(), "computers"), (disks, "disks"), (d.doors.is_some(), "doors"), (d.ai_gateway.is_some(), "models")].into_iter().filter(|(on, _)| *on).map(|(_, o)| o).collect();
    if !offers.is_empty() {
        args.extend(["--offers".to_string(), offers.join(",")]);
    }
    // an upgrade's starting image: one of the config's that new computers
    // do not start on, or there is nothing to upgrade from
    if let Some(image) = upgrade_from {
        let c = d.computers.as_ref().context("--upgrade-from names one of the deployment's computer images: its config has no `computers`")?;
        anyhow::ensure!(c.images.contains_key(&image), "--upgrade-from {image:?} is not one of the config's images ({})", c.images.keys().cloned().collect::<Vec<_>>().join(", "));
        anyhow::ensure!(image != c.default_image, "--upgrade-from {image:?} is the default image, which an upgrade goes to: name the image it starts from");
        args.extend(["--upgrade-from".to_string(), image]);
    }
    args.extend(passed);
    Ok(args)
}

/// Removes a branch deployment: its Worker (its Durable Objects and
/// data with them), its Workflow and its queues. Its bucket is emptied by
/// the deployment's own blob grace and left: R2 refuses to delete a bucket
/// with objects in it. Irreversible: ask before running it.
pub fn teardown(rest: &[String]) -> Result<()> {
    let Args { config, branch, pinned_only, preview_images, no_build } = args(rest)?;
    anyhow::ensure!(!pinned_only && !no_build, "--pinned-only and --no-build are a deploy's: a teardown builds nothing");
    anyhow::ensure!(preview_images.is_empty(), "--preview-image is a deploy's");
    let d = load(&config)?;
    anyhow::ensure!(branch.is_some(), "teardown removes a branch deployment: name its --branch");
    let n = names(&d, branch.as_deref())?;
    let tools = devstack::Tools::locate()?;
    // the admin Worker first: it binds the cell's classes, and Cloudflare
    // deletes no class another Worker binds (one deployed before the split
    // has none)
    if script_exists(&crate::cloudflare::Api::from_env(&d.account_id)?, &n.admin)? {
        ensure(wrangler(&tools, &d.account_id)?.args(["delete", "--name", &n.admin, "--force"]), "the admin Worker")?;
    }
    // Cloudflare deletes neither first: not a Worker that still consumes a
    // queue (10064), nor a queue a Worker still binds. So its consumers go,
    // then the Worker, then its queues.
    for q in [&n.deliveries, &n.dead, &n.ledger] {
        ensure(wrangler(&tools, &d.account_id)?.args(["queues", "consumer", "remove", q, &n.cell]), "a queue's consumer")?;
    }
    ensure(wrangler(&tools, &d.account_id)?.args(["delete", "--name", &n.cell, "--force"]), "the Worker")?;
    // the cleaner once the cell that binds it is gone (one deployed before it has none)
    if script_exists(&crate::cloudflare::Api::from_env(&d.account_id)?, &n.cleaner)? {
        ensure(wrangler(&tools, &d.account_id)?.args(["delete", "--name", &n.cleaner, "--force"]), "the cleaner Worker")?;
    }
    ensure(wrangler(&tools, &d.account_id)?.args(["workflows", "delete", &n.jobs]), "the Workflow")?;
    for q in [&n.deliveries, &n.dead, &n.ledger] {
        ensure(wrangler(&tools, &d.account_id)?.args(["queues", "delete", q]), "a queue")?;
    }
    println!("removed {}, {} and {}; its bucket {} stays (empty it, then `wrangler r2 bucket delete {}`)", n.admin, n.cell, n.cleaner, n.bucket, n.bucket);
    if d.migrations.is_some() {
        println!("its move's stage bucket {} stays too (its lifecycle rules empty it)", n.stage);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    /// CD's preview deploy's failure (master run 39495348843), as wrangler
    /// printed it there, colours and all.
    const CONTAINER_APPLY_CI: &str = "Uploaded fragment-preview (6.41 sec)\n\n\x1b[31m✘ \x1b[41;31m[\x1b[41;97mERROR\x1b[41;31m]\x1b[0m \x1b[1mThe Worker version was deployed, but Wrangler could not finish applying its Durable Object-managed Container application settings. Re-run the same `wrangler deploy` command to retry and finish deployment.\x1b[0m\n\n\n🪵  Logs were written to \"/home/runner/.config/.wrangler/logs/wrangler-2026-10-20_21-14-56_155.log\"\n";
    /// A hand deploy's image push that timed out (2026-10-07).
    const PUSH_TIMEOUT_HAND: &str = "edd7ace4: Pushing [=====>    ] 1.2GB/4.1GB\nfailed to do request: Put \"https://registry.cloudflare.com/v2/acct/fragment-claude-smoke-computer-hermes/blobs/uploads/edd7ace4-5361-459f-9b4d-c51822ce7ada?digest=sha256%3A964fade076b4f7bfb29f8230df8d4fe482bf097ede709a00fff82a55c78391f8\": net/http: timeout awaiting response headers\n\n✘ [ERROR] Docker command exited with code: 1\n";

    fn exited(code: i32) -> ExitStatus {
        ExitStatus::from_raw(code << 8)
    }

    /// How a `wrangler deploy` ended, for rollout.rs: the registry's push
    /// timeout (before any upload) and the container settings wrangler
    /// could not apply (it says to run it again) are worth running again;
    /// every failure is said as wrangler said it (in CI's colours, or
    /// plain and wrapped as a terminal wraps it), and rollout.rs reads the
    /// Worker's deployments to know whether it left the Worker live. A
    /// timeout from any host but the registry is no push timeout, and the
    /// settings' words are read only as the error wrangler ended on.
    #[test]
    fn a_deploy_s_end_is_read_as_wrangler_says_it() {
        use crate::rollout::Wrangled;
        assert_eq!(wrangled(exited(0), "Current Version ID: 13f90f05"), Wrangled::Done);
        let applying = "The Worker version was deployed, but Wrangler could not finish applying its Durable Object-managed Container application settings. Re-run the same `wrangler deploy` command to retry and finish deployment.";
        assert_eq!(wrangled(exited(1), CONTAINER_APPLY_CI), Wrangled::SettingsUnapplied(applying.into()));
        let wrapped = "✘ [ERROR] The Worker version was deployed, but Wrangler could not finish\n  applying its Durable Object-managed Container application settings.\n  Re-run the same `wrangler deploy` command to retry and finish deployment.\n";
        assert_eq!(wrangled(exited(1), wrapped), Wrangled::SettingsUnapplied(applying.into()));
        let then_other = format!("{applying}\n\n✘ [ERROR] Docker command exited with code: 1\n");
        assert_eq!(wrangled(exited(1), &then_other), Wrangled::Failed("Docker command exited with code: 1".into()), "only the error it ended on");
        let preparing = "├ Preparing hermes for Cloudflare Containers\n\n\x1b[31m✘ \x1b[41;31m[\x1b[41;97mERROR\x1b[41;31m]\x1b[0m \x1b[1mTimed out while preparing the container image on Cloudflare's network.\x1b[0m\n\n";
        assert_eq!(wrangled(exited(1), preparing), Wrangled::Failed("Timed out while preparing the container image on Cloudflare's network.".into()));
        assert_eq!(wrangled(exited(1), PUSH_TIMEOUT_HAND), Wrangled::PushTimedOut);
        assert_eq!(wrangled(exited(1), &format!("\x1b[2m{PUSH_TIMEOUT_HAND}\x1b[0m")), Wrangled::PushTimedOut);
        let pull = "failed to do request: Head \"https://registry-1.docker.io/v2/library/debian/manifests/bookworm\": net/http: timeout awaiting response headers\n✘ [ERROR] Docker command exited with code: 1\n";
        assert_eq!(wrangled(exited(1), pull), Wrangled::Failed("Docker command exited with code: 1".into()), "a base image's pull timing out is no push's");
        assert_eq!(wrangled(exited(1), ""), Wrangled::Failed("wrangler deploy failed: exit status: 1".into()), "nothing said");
        assert_eq!(without_ansi("\x1b[41;97mERROR\x1b[0m \x1b7ok\x1b[1m"), "ERROR ok");
    }

    /// The release a deploy goes back to is read from a version as
    /// Cloudflare answers it (production's 13f90f05, 2026-10-24, its
    /// bindings cut down), and its schema is the lock's, named in the
    /// rendered config.
    #[test]
    fn a_version_names_its_release_and_schema() {
        let version = json!({ "resources": { "bindings": [
            { "name": "COMPUTER", "class_name": "Computer", "namespace_id": "89eb26fc134141d1b2b7dee7b2ed9fd6", "type": "durable_object_namespace" },
            { "name": "FRAGMENT_DEPLOY_ID", "text": "0e9bc7b36e5c", "type": "plain_text" },
            { "name": "FRAGMENT_SCHEMA", "text": "5c1e3b0f2a9d4e61", "type": "plain_text" },
            { "name": "HOST_SECRET", "type": "secrets_store_secret" }
        ] } });
        assert_eq!(variable(&version, "FRAGMENT_DEPLOY_ID").as_deref(), Some("0e9bc7b36e5c"));
        assert_eq!(variable(&version, "FRAGMENT_SCHEMA").as_deref(), Some("5c1e3b0f2a9d4e61"));
        assert_eq!(variable(&version, "HOST_SECRET"), None, "a secret is no variable");
        assert_eq!(variable(&json!({}), "FRAGMENT_DEPLOY_ID"), None);
        let schema = schema_id(&devstack::read_config(&devstack::repo_root().join("cell")).unwrap()).unwrap();
        assert!(schema.len() == 16 && schema.bytes().all(|b| b.is_ascii_hexdigit()), "{schema}");
    }

    /// Goal: the schema a version names is its code's, whatever the lock
    /// file in a hand deploy's tree says (review of #605: a stale lock
    /// would let a rollback go beneath steps the objects ran). Method: the
    /// fingerprint is of the lock the compiled steps make; the tree's lock,
    /// current, makes the same one, and a stale lock (a step's line cut
    /// off) is drift `cargo xtask check` names, with the fingerprint unmoved.
    #[test]
    fn a_release_names_the_schema_its_code_runs_not_its_lock_file() {
        use fragment_core::migrate::{host, CLASSES};
        let made = host::platform_lock().unwrap();
        let cell = devstack::read_config(&devstack::repo_root().join("cell")).unwrap();
        let tag = cell["migrations"].as_array().and_then(|m| m.last()).and_then(|m| m["tag"].as_str()).unwrap().to_string();
        let fingerprint = fragment_core::blob::sha256_hex(format!("{made}migration {tag}\n").as_bytes())[..16].to_string();
        assert_eq!(schema_id(&cell).unwrap(), fingerprint);
        let file = fs::read_to_string(devstack::repo_root().join(host::LOCK_PATH)).unwrap();
        assert_eq!(file, made, "the tree's lock is current (cargo xtask check holds it)");
        // the lock as a tree whose newest step was never locked holds it
        let newest = file.lines().rfind(|l| l.starts_with("step ")).expect("a locked step").to_string();
        let stale: String = file.lines().filter(|l| *l != newest).map(|l| format!("{l}\n")).collect();
        assert!(!host::drift(&stale, &CLASSES).is_empty(), "a lock missing a step is drift: {newest}");
        assert_eq!(schema_id(&cell).unwrap(), fingerprint, "and the fingerprint is the code's still");
    }

    /// Goal: a class made, renamed or deleted (a Durable Object migration,
    /// with no schema step) is forward only, as a step is: the release
    /// before has no class the migration made, so a failed deploy does not
    /// go back to it. Method: the tree's config with one migration more
    /// names another schema (one rollout.rs never goes back across:
    /// `a_release_whose_schema_moved_is_never_rolled_back`); the same
    /// config names the same; one with no migration none.
    #[test]
    fn a_durable_object_migration_is_a_new_schema() {
        let cell = devstack::read_config(&devstack::repo_root().join("cell")).unwrap();
        let mut moved = cell.clone();
        moved["migrations"].as_array_mut().unwrap().push(json!({ "tag": "e2e-next", "new_sqlite_classes": ["Probe"] }));
        assert_eq!(schema_id(&cell).unwrap(), schema_id(&cell.clone()).unwrap(), "a deploy of the same tree is the same schema");
        assert_ne!(schema_id(&moved).unwrap(), schema_id(&cell).unwrap(), "a new migration is a new schema, with no step");
        let mut none = cell.clone();
        none.as_object_mut().unwrap().remove("migrations");
        assert!(schema_id(&none).is_err(), "a Worker config with no migration names no schema");
    }

    /// A new Worker's upload that Cloudflare did not yet answer for is
    /// deployed again; any other failure, or that error with no upload
    /// before it (another Worker's, or none), is not. The output is the
    /// cleaner's first deploy's, 2026-12-01, as wrangler printed it.
    #[test]
    fn a_new_workers_upload_not_yet_answered_for_is_deployed_again() {
        let raced = "Total Upload: 385.93 KiB / gzip: 157.57 KiB\nWorker Startup Time: 2 ms\nUploaded fragment-cleanpr2--cleaner (1.49 sec)\n\x1b[31m✘ \x1b[41;31m[\x1b[41;97mERROR\x1b[41;31m]\x1b[0m \x1b[1mA request to the Cloudflare API (/accounts/5ae8/workers/workers/fragment-cleanpr2--cleaner) failed.\x1b[0m\n  This Worker does not exist on your account. [code: 10007]\n";
        assert!(new_worker_unseen(raced, "fragment-cleanpr2--cleaner"));
        assert!(!new_worker_unseen(raced, "fragment-cleanpr2--admin"), "another Worker's upload");
        assert!(!new_worker_unseen(&raced.replace("Uploaded fragment-cleanpr2--cleaner (1.49 sec)\n", ""), "fragment-cleanpr2--cleaner"), "nothing uploaded");
        let refused = "Uploaded fragment-cleanpr2--cleaner (1.49 sec)\n✘ [ERROR] A request to the Cloudflare API failed.\n  Authentication error [code: 10000]\n";
        assert!(!new_worker_unseen(refused, "fragment-cleanpr2--cleaner"), "any other error");
        let elsewhere = raced.replace("/workers/workers/fragment-cleanpr2--cleaner)", "/workers/scripts/fragment-cleanpr2--cleaner/settings)");
        assert!(!new_worker_unseen(&elsewhere, "fragment-cleanpr2--cleaner"), "a 404 from another of its reads");
    }

    /// A try's output is passed through whole, and only its end is kept
    /// to classify it, at most twice DEPLOY_KEPT_BYTES.
    #[test]
    fn a_tries_output_passes_through_and_its_end_is_kept() {
        let input: Vec<u8> = (0..3 * DEPLOY_KEPT_BYTES + 12_345).map(|i| (i % 251) as u8).collect();
        let mut shown = Vec::new();
        let kept = tee(std::io::Cursor::new(&input), &mut shown).expect("a tee of memory");
        assert_eq!(shown, input, "everything is passed through");
        assert!(kept.len() >= DEPLOY_KEPT_BYTES && kept.len() <= 2 * DEPLOY_KEPT_BYTES, "{} kept", kept.len());
        assert!(input.ends_with(&kept), "the end is kept");
        let mut shown = Vec::new();
        assert_eq!(tee(CONTAINER_APPLY_CI.as_bytes(), &mut shown).expect("a tee of memory"), CONTAINER_APPLY_CI.as_bytes());
        // a child's two streams are both kept, as wrangler's error is on
        // stderr and Docker's push on either
        let said = "✘ [ERROR] Authentication error [code: 10000]";
        let (status, output) = run_teed(Command::new("/bin/sh").args(["-c", "echo pushed; echo \"$0\" >&2; exit 1", said])).expect("run /bin/sh");
        assert_eq!(status.code(), Some(1));
        assert_eq!(output, format!("pushed\n{said}\n"));
        assert_eq!(wrangled(status, &output), crate::rollout::Wrangled::Failed("Authentication error [code: 10000]".into()));
    }

    /// A deploy's id is its commit, which `/healthz` answers and CD checks;
    /// an uncommitted tree's is that deploy's alone, so two of one commit
    /// are two releases. Both are releases' ids.
    #[test]
    fn a_deploy_id_names_one_release() {
        assert_eq!(deploy_id("bc8b87e7a1b2", false, 1_760_918_400), "bc8b87e7a1b2");
        assert_eq!(deploy_id("bc8b87e7a1b2", false, 1), deploy_id("bc8b87e7a1b2", false, 2), "a commit deployed again is one release");
        let (a, b) = (deploy_id("bc8b87e7a1b2", true, 1_760_918_400), deploy_id("bc8b87e7a1b2", true, 1_760_918_401));
        assert_eq!(a, "bc8b87e7a1b2-dirty-1760918400");
        assert_ne!(a, b, "two uncommitted trees of one commit are two releases");
        assert!(fragment_core::release::valid(&a) && fragment_core::release::valid(&deploy_id(&"f".repeat(12), true, u64::MAX)));
    }

    /// The release the rendering tests deploy.
    fn test_release() -> Release {
        Release { id: "abc123".into(), deployed_at: 1_792_615_843, cli_version: None }
    }

    /// The Worker's variables name the release and when it was deployed,
    /// as the cell reads them (config.rs): what an object of the release
    /// before restarts onto (fragment_core::release `restarts`).
    #[test]
    fn a_deploy_names_its_release_and_its_second() {
        let n = names(&deployment(None, None), Some("dev")).unwrap();
        let vars = worker_config(&deployment(None, None), &n, "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap()["vars"].clone();
        assert_eq!(vars["FRAGMENT_DEPLOY_ID"], "abc123");
        assert_eq!(vars["FRAGMENT_DEPLOYED_AT"], "1792615843", "a Worker variable is a string");
        assert_eq!(vars["FRAGMENT_DEPLOYED_AT"].as_str().and_then(fragment_core::release::deployed), Some(1_792_615_843));
        assert_eq!(vars["FRAGMENT_SCHEMA"], schema_id(&devstack::read_config(&devstack::repo_root().join("cell")).unwrap()).unwrap(), "the schema a rollback to it is checked against");
        assert!(vars.get("FRAGMENT_CLI_VERSION").is_none(), "a failed or absent CLI release promises no update");
        let mut with_cli = test_release();
        with_cli.cli_version = Some("0.15.10".into());
        let named = worker_config(&deployment(None, None), &n, "0f0e0d0c", &with_cli, &devstack::repo_root()).unwrap();
        assert_eq!(named["vars"]["FRAGMENT_CLI_VERSION"], "0.15.10");
        let release = release_at(&devstack::repo_root()).unwrap();
        assert!(fragment_core::release::valid(&release.id) && release.deployed_at > 1_792_615_843, "this tree's, made now");
    }

    /// A branch config (on the zone finite.place) with neither host, else a
    /// deployment of its own's (no zone).
    fn deployment(platform: Option<&str>, suffix: Option<&str>) -> Deployment {
        Deployment {
            account_id: "acct".into(),
            preview_oauth: vec![],
            zone: (platform.is_none() && suffix.is_none()).then(|| "finite.place".into()),
            platform_host: platform.map(str::to_string),
            fragment_suffix: suffix.map(str::to_string),
            dns_token_file: None,
            host_secret: "fragment-host-secret".into(),
            host_secret_previous: None,
            codestorage: CodeStorage { org: "o".into(), private_key: "fragment-codestorage-private-key".into(), api: None },
            workos: WorkOs { client_id: "fragment-workos-client-id".into(), api_key: "fragment-workos-api-key".into() },
            stripe: None,
            observability_read: None,
            private_homes: None,
            request_logs: false,
            operators: vec![],
            allowed_emails: vec![],
            migrations: None,
            ai_gateway: None,
            models: None,
            default_plan: None,
            support_url: None,
            changelog_fragment: None,
            platform_agents: false,
            upload_max_bytes: None,
            egress_allow: vec![],
            mail_from: None,
            inbound_email_domain: None,
            inbound_email_prefix: None,
            computers: None,
            doors: None,
            connectors: None,
            providers: vec![],
            price_book_version: None,
            test_secret_file: None,
        }
    }

    /// A config file of `body` in this test's own scratch, and its path.
    fn config_file(test: &str, body: &Value) -> PathBuf {
        let dir = devstack::repo_root().join("target/xtask-tests").join(test);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("deploy.jsonc");
        fs::write(&path, body.to_string()).unwrap();
        path
    }

    #[test]
    fn shared_callbacks_are_only_for_selected_connections_on_managed_dev_hosts() {
        let root = devstack::repo_root();
        let mut d = deployment(None, None);
        d.zone = Some("finite.build".into());
        d.providers = devstack::rows::resolved(&[json!({"row":"google", "key":"test-google", "client_id":"test-client"})], &root).unwrap();
        let branch = "sc-012345abcdef";
        let render = |d: &Deployment| worker_config(d, &names(d, Some(branch)).unwrap(), "0f0e0d0c", &test_release(), &root).unwrap();
        let direct = render(&d);
        assert_eq!(direct["services"].as_array().unwrap().len(), 2);
        assert!(direct["vars"].get("FRAGMENT_PREVIEW_CALLBACKS").is_none());
        d.preview_oauth = vec!["google".into()];
        for bad in [None, Some("preview"), Some("sc-bad"), Some("sc-012345abcdefg")] {
            assert!(names(&d, bad).is_err());
        }
        let routed_names = names(&d, Some(branch)).unwrap();
        let routed = worker_config(&d, &routed_names, "0f0e0d0c", &test_release(), &root).unwrap();
        assert_eq!(routed["services"][2], json!({"binding":"PREVIEW_CALLBACKS","service":"fragment-branch-connections","entrypoint":"Register","props":{"branch":branch}}));
        let admin = admin_config(&d, &routed, &routed_names, "0f0e0d0c", &root).unwrap();
        assert_eq!(admin["name"], routed_names.admin);
        let cleaner = cleaner_config(&routed, &routed_names, &root).unwrap();
        assert_eq!(cleaner["name"], routed_names.cleaner);
        let callbacks: Value = serde_json::from_str(routed["vars"]["FRAGMENT_PREVIEW_CALLBACKS"].as_str().unwrap()).unwrap();
        assert_eq!(callbacks, json!({"google":"https://branch-connections.finite.build/api/connections/google/callback"}));
        let reported = preview::configured(&d, Some("https://sc-012345abcdef.finite.build")).unwrap();
        assert_eq!(reported["callbacks"]["providers"][0], callbacks["google"]);
        assert_eq!(reported["callbacks"]["workos"], "https://sc-012345abcdef.finite.build/auth/callback");
        d.zone = Some("other.example".into());
        assert!(names(&d, Some(branch)).is_err());
        d.zone = Some("finite.build".into());
        d.preview_oauth = vec!["missing".into()];
        assert!(config_vars(&d).is_err());
        d.preview_oauth = vec!["google".into(), "google".into()];
        assert!(config_vars(&d).is_err());
    }

    #[test]
    fn a_connection_binds_its_client_secret_without_exposing_it_in_the_catalog() {
        let mut d = deployment(Some("fragment.club"), Some("fragment.boats"));
        d.providers.push(serde_json::json!({
            "name": "google", "kind": "connection", "hosts": ["www.googleapis.com"],
            "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": ["GOOGLE_OAUTH_ACCESS_TOKEN"],
            "connection_oauth": { "authorize": "https://accounts.google.com/o/oauth2/v2/auth?access_type=offline&prompt=consent", "exchange": "https://oauth2.googleapis.com/token", "client_id": "mock-client", "access": { "read": { "scopes": ["scope.readonly"] }, "write": { "scopes": ["scope"] } } },
            "key": "fragment-google-oauth-secret"
        }));
        let (catalog, _) = catalog_of(&d).unwrap();
        assert!(!serde_json::to_string(catalog.providers()).unwrap().contains("fragment-google-oauth-secret"));
        let bound = bound_for(&d, None).unwrap();
        assert!(bound.operator_keys.is_empty());
        assert!(bound.cell().contains(&("CONNECTION_SECRET_GOOGLE".into(), "fragment-google-oauth-secret")));
        // how its client authenticates reaches the cell's catalog as its row says it
        assert!(!serde_json::to_string(catalog.providers()).unwrap().contains("client_auth"), "a row that names none is as it was");
        d.providers[0]["client_auth"] = "basic".into();
        assert!(serde_json::to_string(catalog_of(&d).unwrap().0.providers()).unwrap().contains(r#""client_auth":"basic""#));
        d.providers[0]["client_auth"] = "digest".into();
        assert!(catalog_of(&d).is_err(), "a way to authenticate the catalog does not know");
        d.providers[0].as_object_mut().unwrap().remove("client_auth");
        d.providers[0].as_object_mut().unwrap().remove("key");
        assert!(catalog_of(&d).is_err(), "configured OAuth needs its secret binding");
        d.providers[0].as_object_mut().unwrap().remove("connection_oauth");
        assert!(catalog_of(&d).is_ok(), "a disabled connection can still read its existing state");
    }

    /// The test levers are a preview's: a deployment of its own (production)
    /// that names a test secret is refused before anything is read, a
    /// branch takes it, and a config without one has none.
    #[test]
    fn a_test_secret_is_a_branch_deployments_alone() {
        let mut production = deployment(Some("fragment.club"), Some("fragment.boats"));
        production.test_secret_file = Some("~/.config/fragment/secrets/test-secret".into());
        let refused = test_secret_file(&production, None).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(refused.contains("never has test levers"), "{refused}");
        // nor may it be deployed as a branch to slip one in
        assert!(names(&production, Some("p5")).is_err());

        let mut branch = deployment(None, None);
        assert!(matches!(test_secret_file(&branch, Some("p5")), Ok(None)), "no field, no levers");
        branch.test_secret_file = Some("/run/secrets/test".into());
        assert_eq!(test_secret_file(&branch, Some("p5")).unwrap(), Some(Path::new("/run/secrets/test")));
        assert!(test_secret_file(&branch, None).is_err(), "a branch config deployed without --branch is a deployment of its own");
    }

    /// A test secret is checked as the cell checks it: too short is refused.
    #[test]
    fn a_short_test_secret_is_refused() {
        let dir = devstack::repo_root().join("target/xtask-tests/short-secret");
        fs::create_dir_all(&dir).unwrap();
        let (short, long) = (dir.join("short"), dir.join("long"));
        fs::write(&short, "too-short\n").unwrap();
        fs::write(&long, format!("{}\n", "a1".repeat(32))).unwrap();
        let refused = read_test_secret(&short).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(refused.contains("at least 32 bytes") && !refused.contains("too-short"), "{refused}");
        assert_eq!(read_test_secret(&long).unwrap().len(), 64);
    }

    /// The hosted e2e reads its preview from the deployment's config: its
    /// zone, the secret's file (named, not read), and what it offers. A
    /// deployment of its own is refused.
    #[test]
    fn the_hosted_e2e_reads_its_preview_from_the_config() {
        let text = fs::read_to_string(devstack::repo_root().join("deploy/example.jsonc")).unwrap();
        let mut v: Value = serde_json::from_str(&devstack::strip_comments(&text)).unwrap();
        v["zone"] = json!("finite.place");
        v["ai_gateway"] = json!("fragment-dev");
        v["test_secret_file"] = json!("/run/secrets/p5-test");
        let args = |rest: &[&str]| hosted_e2e_args(&rest.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        let path = config_file("hosted-args", &v);
        let got = args(&["--hosted", "--config", path.to_str().unwrap(), "--branch", "p5", "--dry-run", "--only", "computers,templates"]).unwrap();
        assert_eq!(
            got,
            ["--hosted", "--zone", "finite.place", "--branch", "p5", "--secret-file", "/run/secrets/p5-test", "--offers", "computers,models", "--dry-run", "--only", "computers,templates"]
        );
        // doors too, where it names them
        let mut doors = v.clone();
        doors["doors"] = json!({ "image": { "dockerfile": "images/simplex-door/Dockerfile", "build_context": "." } });
        let path = config_file("hosted-args-doors", &doors);
        let got = args(&["--hosted", "--config", path.to_str().unwrap(), "--branch", "p5", "--only", "simplex-door"]).unwrap();
        assert_eq!(got, ["--hosted", "--zone", "finite.place", "--branch", "p5", "--secret-file", "/run/secrets/p5-test", "--offers", "computers,doors,models", "--only", "simplex-door"]);
        // no gateway, no computers: it offers neither
        v.as_object_mut().unwrap().remove("ai_gateway");
        v.as_object_mut().unwrap().remove("computers");
        let path = config_file("hosted-args-bare", &v);
        let got = args(&["--hosted", "--config", path.to_str().unwrap(), "--branch", "p5"]).unwrap();
        assert_eq!(got, ["--hosted", "--zone", "finite.place", "--branch", "p5", "--secret-file", "/run/secrets/p5-test"]);
        // a sweep: one run's (named, or the last that finished here), or all
        let base = ["--hosted", "--zone", "finite.place", "--branch", "p5", "--secret-file", "/run/secrets/p5-test"];
        let with = |more: &[&str]| base.iter().chain(more).map(|s| s.to_string()).collect::<Vec<_>>();
        let sweep = |more: &[&str]| args(&[&["--hosted", "--config", path.to_str().unwrap(), "--branch", "p5"][..], more].concat()).unwrap();
        assert_eq!(sweep(&["--sweep", "c58b2a"]), with(&["--sweep", "c58b2a"]));
        assert_eq!(sweep(&["--sweep"]), with(&["--sweep"]));
        assert_eq!(sweep(&["--sweep", "--max-paid-calls", "0"]), with(&["--sweep", "--max-paid-calls", "0"]), "a flag after it is not its run");
        assert_eq!(sweep(&["--sweep-all"]), with(&["--sweep-all"]));
        // an operator key's file (named, not read) and the operators it is among
        let npub = fragment_core::npub::encode(&"ab".repeat(32));
        v["operators"] = json!([npub]);
        let path = config_file("hosted-args-operator", &v);
        let got = args(&["--hosted", "--config", path.to_str().unwrap(), "--branch", "p5", "--operator-key-file", "/run/secrets/p5-operator"]).unwrap();
        assert_eq!(got, with(&["--operator-key-file", "/run/secrets/p5-operator", "--operators", &npub]));
        v["operators"] = json!([]);
        let path = config_file("hosted-args-operator-unlisted", &v);
        assert!(args(&["--hosted", "--config", path.to_str().unwrap(), "--branch", "p5", "--operator-key-file", "/k"]).is_err(), "a key among no operators");
        // an upgrade's starting image: one of the config's images, not its default
        let upgrade_from = |v: &Value, test: &str, image: &str| {
            let path = config_file(test, v);
            args(&["--hosted", "--config", path.to_str().unwrap(), "--branch", "p5", "--upgrade-from", image, "--only", "agent-restart"])
        };
        assert!(upgrade_from(&v, "hosted-args-upgrade-no-computers", "production").is_err(), "a deployment that makes no computers");
        let build = json!({ "dockerfile": "images/hermes/Dockerfile", "build_context": "." });
        v["computers"] = json!({ "default_image": "hermes", "images": { "hermes": build, "production": build } });
        assert_eq!(upgrade_from(&v, "hosted-args-upgrade", "production").unwrap(), with(&["--offers", "computers", "--upgrade-from", "production", "--only", "agent-restart"]));
        assert!(upgrade_from(&v, "hosted-args-upgrade-default", "hermes").is_err(), "the default is what an upgrade goes to");
        assert!(upgrade_from(&v, "hosted-args-upgrade-unknown", "stub-next").is_err(), "an image the config does not name");
        // production: a deployment of its own runs no hosted lane
        v["platform_host"] = json!("fragment.club");
        v["fragment_suffix"] = json!("fragment.boats");
        let path = config_file("hosted-args-production", &v);
        assert!(args(&["--hosted", "--config", path.to_str().unwrap(), "--branch", "p5"]).is_err());
        assert!(args(&["--hosted", "--config", path.to_str().unwrap()]).is_err(), "a branch is named");
        assert!(args(&["--hosted", "--branch", "p5"]).is_err(), "a config is named");
    }

    /// The move's stage bucket is private only with its r2.dev URL off and
    /// no custom domain, as Cloudflare says them; anything else, or an
    /// answer that says neither, is not.
    #[test]
    fn the_stage_bucket_is_private_only_when_cloudflare_says_so() {
        let off = json!({ "bucketId": "b", "domain": "pub-x.r2.dev", "enabled": false });
        let none = json!({ "domains": [] });
        assert_eq!(private(&off, &none), Ok(()));
        assert!(private(&json!({ "enabled": true }), &none).is_err(), "r2.dev on");
        assert!(private(&json!({}), &none).is_err(), "r2.dev unsaid");
        assert!(private(&off, &json!({ "domains": [{ "domain": "stage.example.com", "enabled": true }] })).unwrap_err().contains("stage.example.com"));
        assert!(private(&off, &json!({})).is_err(), "no list");
    }

    /// The move's stage bucket is bound, and its settings written, only on a
    /// deployment whose config names `migrations`; a mover that is no npub
    /// is refused before anything is made; and the bucket's rules expire
    /// what the move's own deletion misses (docs/migrations.md, "Deletion").
    #[test]
    fn the_move_is_bound_only_where_configured() {
        let n = names(&deployment(None, None), Some("dev")).unwrap();
        let plain = worker_config(&deployment(None, None), &n, "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap();
        assert_eq!(plain["r2_buckets"], json!([{ "binding": "BLOBS", "bucket_name": "fragment-blobs-dev" }]));
        assert!(plain["vars"].get("FRAGMENT_MIGRATIONS_MOVER").is_none());
        let npub = fragment_core::npub::encode(&"ab".repeat(32));
        let mut d = deployment(None, None);
        d.migrations = Some(Migrations { mover: npub.clone(), cutoff_ms: Some(4_102_444_800_000) });
        let cell = worker_config(&d, &n, "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap();
        assert_eq!(cell["r2_buckets"], json!([{ "binding": "BLOBS", "bucket_name": "fragment-blobs-dev" }, { "binding": "STAGE", "bucket_name": "fragment-migrations-stage-dev" }]));
        assert_eq!((&cell["vars"]["FRAGMENT_MIGRATIONS_MOVER"], &cell["vars"]["FRAGMENT_MIGRATIONS_CUTOFF_MS"]), (&json!(npub), &json!("4102444800000")));
        d.migrations = Some(Migrations { mover: "npub1nope".into(), cutoff_ms: None });
        assert!(worker_config(&d, &n, "0f0e0d0c", &test_release(), &devstack::repo_root()).is_err(), "a mover that is no npub");
        let rules = stage_lifecycle();
        let ages: Vec<(String, u64)> = rules["rules"].as_array().unwrap().iter().map(|r| (r["conditions"]["prefix"].as_str().unwrap().to_string(), r.pointer("/deleteObjectsTransition/condition/maxAge").or(r.pointer("/abortMultipartUploadsTransition/condition/maxAge")).unwrap().as_u64().unwrap() / 86_400)).collect();
        assert_eq!(ages, [("p1/".to_string(), 16), ("p2/".to_string(), 100), (String::new(), 1)]);
    }

    /// Goal: a deployment's admin Worker is its own, never another's: the
    /// cell's binding names it, it binds the cell's own classes in the
    /// cell's script (a branch's in the branch's, never the main one's),
    /// with the cell's variables and so its release, and it has no route
    /// or public URL. Its first upload binds no object (`admin_bare`).
    /// Method: a branch's and a deployment of its own's, rendered.
    #[test]
    fn a_deployments_admin_worker_is_its_own() {
        for (d, branch, cell_name, admin_name) in [(deployment(None, None), Some("p5"), "fragment-p5", "fragment-p5--admin"), (deployment(Some("finite.chat"), Some("finite.place")), None, "fragment", "fragment--admin")] {
            let n = names(&d, branch).unwrap();
            assert_eq!((n.cell.as_str(), n.admin.as_str()), (cell_name, admin_name));
            let root = devstack::repo_root();
            let cell = worker_config(&d, &n, "0f0e0d0c", &test_release(), &root).unwrap();
            let cleaner_name = format!("{cell_name}--cleaner");
            assert_eq!(cell["services"], json!([{ "binding": "ADMIN", "service": admin_name }, { "binding": "CLEANER", "service": cleaner_name }]), "the cell hands its admin's routes, and its disks' passes, to this deployment's");
            let cleaner = cleaner_config(&cell, &n, &root).unwrap();
            assert_eq!((&cleaner["name"], &cleaner["main"]), (&json!(cleaner_name), &json!(root.join("cell/build/cleaner/index.js"))));
            let bucket = if branch.is_some() { "fragment-blobs-p5" } else { "fragment-blobs" };
            assert_eq!(cleaner["r2_buckets"], json!([{ "binding": "BLOBS", "bucket_name": bucket }]), "this deployment's blobs, alone");
            assert_eq!((&cleaner["workers_dev"], &cleaner["preview_urls"], &cleaner["compatibility_date"]), (&json!(false), &json!(false), &cell["compatibility_date"]));
            for absent in ["routes", "vars", "durable_objects", "secrets_store_secrets", "services", "containers", "queues", "assets"] {
                assert!(cleaner.get(absent).is_none(), "the cleaner has no {absent}");
            }
            let admin = admin_config(&d, &cell, &n, "0f0e0d0c", &root).unwrap();
            assert_eq!(admin["name"], admin_name);
            assert_eq!(admin["main"], json!(root.join("cell/build/admin/index.js")));
            assert_eq!(admin["vars"], cell["vars"], "the cell's variables whole: its release, its settings");
            assert_eq!(admin["vars"]["FRAGMENT_DEPLOY_ID"], "abc123");
            assert_eq!(admin["compatibility_date"], cell["compatibility_date"]);
            assert_eq!((&admin["workers_dev"], &admin["preview_urls"]), (&json!(false), &json!(false)));
            assert_eq!(admin["observability"], cell["observability"], "our logs, no request's record, never traces, as the cell's");
            for absent in ["routes", "migrations", "secrets_store_secrets", "services", "containers", "queues", "workflows", "ai", "images", "browser"] {
                assert!(admin.get(absent).is_none(), "the admin has no {absent}");
            }
            let bindings = admin["durable_objects"]["bindings"].as_array().unwrap();
            assert_eq!(bindings.len(), cell["durable_objects"]["bindings"].as_array().unwrap().len());
            assert!(bindings.iter().all(|b| b["script_name"] == cell_name), "the cell's classes, in this deployment's cell: {bindings:?}");
            assert_eq!(admin["assets"]["directory"], json!(root.join("cell/build/assets")), "the release's files, as the cell's");
            assert!(admin.get("r2_buckets").is_none(), "no bucket: this deployment makes no move's stages");
            let bare = admin_bare(&admin);
            assert!(bare.get("durable_objects").is_none() && bare["name"] == admin_name && bare["vars"] == admin["vars"], "a first upload binds no object, and is otherwise the same");
        }
        // the logs' read key: bound to the admin Worker, and the cell's no more
        let mut d = deployment(None, None);
        d.observability_read = Some("fragment-observability-read".into());
        let n = names(&d, Some("p5")).unwrap();
        let cell = worker_config(&d, &n, "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap();
        let admin = admin_config(&d, &cell, &n, "0f0e0d0c", &devstack::repo_root()).unwrap();
        assert_eq!(admin["secrets_store_secrets"], json!([{ "binding": "OBSERVABILITY_READ", "store_id": "0f0e0d0c", "secret_name": "fragment-observability-read" }]));
        assert!(!cell["secrets_store_secrets"].as_array().unwrap().iter().any(|b| b["binding"] == "OBSERVABILITY_READ"), "no fragment's isolate holds it");
        assert_eq!((&admin["vars"]["FRAGMENT_ACCOUNT_ID"], &admin["vars"]["FRAGMENT_WORKER_NAME"]), (&json!("acct"), &json!("fragment-p5")), "the account it reads, and the cell's lines alone");
        // the private homes' key: the admin Worker's alone; whose home is where, a var of both
        let mut h = deployment(None, None);
        let ada = fragment_core::npub::encode(&"a".repeat(64));
        h.private_homes = Some(PrivateHomes { key: "fragment-private-home-key".into(), homes: vec![json!({ "npub": ada, "door": "https://h1.example.com/__door" })] });
        let cell = worker_config(&h, &n, "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap();
        let admin = admin_config(&h, &cell, &n, "0f0e0d0c", &devstack::repo_root()).unwrap();
        assert_eq!(admin["secrets_store_secrets"], json!([{ "binding": "PRIVATE_HOME_KEY", "store_id": "0f0e0d0c", "secret_name": "fragment-private-home-key" }]));
        assert!(!cell["secrets_store_secrets"].as_array().unwrap().iter().any(|b| b["binding"] == "PRIVATE_HOME_KEY"), "no fragment's isolate holds it");
        let listed = json!(json!([{ "npub": ada, "door": "https://h1.example.com/__door" }]).to_string());
        assert_eq!((&cell["vars"]["FRAGMENT_PRIVATE_HOMES"], &admin["vars"]["FRAGMENT_PRIVATE_HOMES"]), (&listed, &listed));
        h.private_homes = Some(PrivateHomes { key: "k".into(), homes: vec![json!({ "npub": ada, "door": "http://h1.example.com/__door/" })] });
        assert!(worker_config(&h, &n, "0f0e0d0c", &test_release(), &devstack::repo_root()).is_err(), "a door on https, no trailing slash");
        // the move's stages, when the deployment makes them: staff read a move there
        d.migrations = Some(Migrations { mover: fragment_core::npub::encode(&"a".repeat(64)), cutoff_ms: None });
        let cell = worker_config(&d, &n, "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap();
        let admin = admin_config(&d, &cell, &n, "0f0e0d0c", &devstack::repo_root()).unwrap();
        assert_eq!(admin["r2_buckets"], json!([{ "binding": "STAGE", "bucket_name": "fragment-migrations-stage-p5" }]));
    }

    /// Goal: a preview's admin Worker knows it is a test fleet, as its cell
    /// does, so its trial and comp mail to an e2e person's address never
    /// reaches the real provider (review of #1436), and holds no secret its
    /// routes don't read. Method: the cell's Worker secrets, each kind.
    #[test]
    fn the_admin_gets_the_test_secret_and_no_other() {
        let mut cell = serde_json::Map::new();
        assert!(admin_worker_secrets(&cell).is_empty(), "none: none");
        cell.insert("FRAGMENT_STRIPE_WEBHOOK".into(), json!("whsec_x"));
        assert!(admin_worker_secrets(&cell).is_empty(), "the webhook's is the cell's alone");
        cell.insert("FRAGMENT_TEST_SECRET".into(), json!("t"));
        let admin = admin_worker_secrets(&cell);
        assert_eq!(Value::Object(admin), json!({ "FRAGMENT_TEST_SECRET": "t" }));
    }

    /// Goal: no deployment's admin Worker is ever another deployment's cell
    /// in the same account, which a deploy would upload over and a
    /// teardown delete (review of #1433: branch `preview`'s admin was
    /// branch `admin-preview`'s cell, and the unbranched admin branch
    /// `admin`'s). Method: the names of branches made to collide, and of a
    /// deployment of its own, each admin against every cell.
    #[test]
    fn no_admin_worker_is_another_deployments_cell() {
        let branches = ["preview", "admin-preview", "admin", "p5", "admin-p5", "a", "admin-a", "a-admin"];
        let mut all: Vec<Names> = branches.iter().map(|b| names(&deployment(None, None), Some(b)).unwrap()).collect();
        all.push(names(&deployment(Some("finite.chat"), Some("finite.place")), None).unwrap());
        for n in &all {
            assert!(n.admin.ends_with("--admin") && n.admin.contains("--"), "{}", n.admin);
            for other in &all {
                assert_ne!(n.admin, other.cell, "{}'s admin is {}'s cell", n.cell, other.cell);
            }
        }
        let admins: std::collections::BTreeSet<&str> = all.iter().map(|n| n.admin.as_str()).collect();
        assert_eq!(admins.len(), all.len(), "each deployment's admin is its own");
        assert!(std::panic::catch_unwind(|| admin_of("fragment-a--b")).is_err(), "a cell's name never holds `--`");
    }

    /// A branch is a copy of its own beside the others: every name is
    /// marked, and its hosts are single labels under the zone.
    #[test]
    fn a_branch_names_everything_for_itself() {
        let n = names(&deployment(None, None), Some("dev")).unwrap();
        assert_eq!((n.cell.as_str(), n.admin.as_str(), n.bucket.as_str(), n.stage.as_str()), ("fragment-dev", "fragment-dev--admin", "fragment-blobs-dev", "fragment-migrations-stage-dev"));
        assert_eq!((n.deliveries.as_str(), n.dead.as_str(), n.ledger.as_str()), ("fragment-deliveries-dev", "fragment-deliveries-dead-dev", "fragment-ledger-dev"));

        assert_eq!(n.platform_host, "dev.finite.place");
        // both routes in the one zone, as the Worker's config renders them
        let cell = worker_config(&deployment(None, None), &n, "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap();
        assert_eq!(cell["routes"], json!([{ "pattern": "dev.finite.place/*", "zone_name": "finite.place" }, { "pattern": "*--dev.finite.place/*", "zone_name": "finite.place" }]));
        // one wildcard in the zone covers the platform and every fragment
        assert_eq!(n.dns, [crate::dns::Wanted { zone: "finite.place".into(), name: "*.finite.place".into() }]);
        assert_eq!((n.label_suffix.as_deref(), n.repo_prefix.as_deref()), (Some("--dev"), Some("dev--")));
        for bad in ["", "Dev", "a--b", "-a", "a-", "a.b", "seventeen-letters"] {
            assert!(names(&deployment(None, None), Some(bad)).is_err(), "{bad:?}");
        }
        // a branch is at <branch>.<zone>: a config without a zone has none
        let mut zoneless = deployment(None, None);
        zoneless.zone = None;
        let refused = names(&zoneless, Some("dev")).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(refused.contains("names its zone"), "{refused}");
    }

    /// A deployment of its own is on two zones: the platform's route and
    /// record in the platform's, the fragments' in the suffix's, with the
    /// suffix's own name (a wildcard never matches its apex) routed and
    /// proxied too, so its redirect to the platform answers. It names no
    /// zone of its own, takes no branch, and names both hosts.
    #[test]
    fn a_deployment_of_its_own_routes_each_host_in_its_zone() {
        let d = deployment(Some("finite.chat"), Some("finite.place"));
        let n = names(&d, None).unwrap();
        assert_eq!((n.platform_host.as_str(), n.suffix.as_str()), ("finite.chat", "finite.place"));
        let cell = worker_config(&d, &n, "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap();
        assert_eq!(
            cell["routes"],
            json!([
                { "pattern": "finite.chat/*", "zone_name": "finite.chat" },
                { "pattern": "finite.place/*", "zone_name": "finite.place" },
                { "pattern": "*.finite.place/*", "zone_name": "finite.place" },
            ])
        );
        assert_eq!((cell["vars"]["FRAGMENT_PLATFORM_URL"].as_str(), cell["vars"]["FRAGMENT_HOST_SUFFIX"].as_str()), (Some("https://finite.chat"), Some("finite.place")));
        assert!(cell["vars"].get("FRAGMENT_HOST_LABEL_SUFFIX").is_none() && cell["vars"].get("CODESTORAGE_REPO_PREFIX").is_none());
        assert_eq!(
            n.dns,
            [
                crate::dns::Wanted { zone: "finite.chat".into(), name: "finite.chat".into() },
                crate::dns::Wanted { zone: "finite.place".into(), name: "finite.place".into() },
                crate::dns::Wanted { zone: "finite.place".into(), name: "*.finite.place".into() },
            ]
        );
        assert_eq!((n.label_suffix, n.repo_prefix), (None, None));
        // one zone for both: its apex is the platform's, routed once
        let one = deployment(Some("example.dev"), Some("example.dev"));
        let n = names(&one, None).unwrap();
        assert_eq!(n.dns, [crate::dns::Wanted { zone: "example.dev".into(), name: "example.dev".into() }, crate::dns::Wanted { zone: "example.dev".into(), name: "*.example.dev".into() }]);
        assert_eq!(n.routes, [Route { pattern: "example.dev/*".into(), zone: "example.dev".into() }, Route { pattern: "*.example.dev/*".into(), zone: "example.dev".into() }]);
        // a zone beside its hosts is a branch config's: refused, never ignored
        let mut zoned = deployment(Some("finite.chat"), Some("finite.place"));
        zoned.zone = Some("finite.place".into());
        let refused = names(&zoned, None).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(refused.contains("zone (finite.place) is a branch deployment's"), "{refused}");
        assert!(names(&d, Some("b")).is_err());
        assert!(names(&deployment(None, None), None).is_err());
        // one host alone is neither kind, with a branch or without
        for half in [deployment(Some("finite.chat"), None), deployment(None, Some("finite.place"))] {
            assert!(names(&half, None).err().is_some_and(|e| e.to_string().contains("both platform_host and fragment_suffix")));
            assert!(names(&half, Some("b")).err().is_some_and(|e| e.to_string().contains("no --branch")));
        }
    }

    /// The example and the hosted e2e's configs parse and check, each with
    /// the platform's catalog: Google, the four operator keys at their
    /// list prices, each key's store secret named, and the person's own
    /// OpenRouter, signed in to, with models; and every name they give
    /// a secret is the one dev and the e2e bind locally
    /// (`store::Bound::conventional`), so the three never drift apart.
    #[test]
    fn the_example_and_e2e_configs_parse() {
        let mut offered = vec![];
        for file in ["deploy/example.jsonc", "deploy/e2e.jsonc"] {
            let path = devstack::repo_root().join(file);
            let d = load(&path).unwrap();
            assert!(names(&d, Some("dev")).is_ok(), "{file}");
            assert_eq!(d.computers.as_ref().map(|c| c.default_image.as_str()), Some("hermes"), "{file}");
            let (catalog, keys) = catalog_of(&d).unwrap();
            // no list of rows here: what the two files offer is held alike
            // below, and each operator key is read from its row
            offered.push(catalog.providers().iter().map(|p| p.name.clone()).collect::<Vec<_>>());
            let operators: Vec<&str> = catalog.providers().iter().filter(|p| p.kind == fragment_core::catalog::Kind::Operator).map(|p| p.name.as_str()).collect();
            assert!(catalog.get("google").is_some_and(|p| p.kind == fragment_core::catalog::Kind::Connection), "{file}: Google, a connection");
            let own = catalog.get("openrouter").unwrap();
            assert!(own.oauth.is_some() && own.models.as_ref().is_some_and(|m| m.offer.len() == 6), "{file}: OpenRouter is signed in to, and offers its models");
            assert_eq!(keys.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), operators, "{file}: each operator key's store secret, and no other's");
            let operator = catalog.providers().iter().filter(|p| p.kind == fragment_core::catalog::Kind::Operator);
            assert!(operator.into_iter().all(|p| p.price.is_none() && p.charges == fragment_core::catalog::default_charges(&p.name)), "{file}: each key charged as the book says");
            let mut book = fragment_core::price::PriceBook::defaults();
            book.keys = catalog.key_prices();
            assert_eq!(book.validate(), Ok(()), "{file}: a book the ledger takes");
            // the example's tiers through OpenRouter (decision 61); a preview's on Workers AI
            let slots: &[&str] = if file == "deploy/example.jsonc" { &["cheap", "medium"] } else { &[] };
            let conventional = devstack::store::Bound::conventional(true, false, &operators, slots);
            assert_eq!(bound(&d).unwrap(), conventional, "{file}: the names dev and the e2e bind");
        }
        assert_eq!(offered[0], offered[1], "the example and the hosted e2e offer the same providers, in one order");
    }

    /// Every connection's row, by shape and never by name (FIN-509): each
    /// file of deploy/providers is one row, named as its file, which a
    /// deployment names (`{"row": …}`, `devstack::rows`) and so never
    /// copies. It holds none of a deployment's facts. Named with them (its
    /// client's id, and its secret's store name, which is bound) it loads
    /// and connects through the browser; named alone it loads without that
    /// connect. It says what people call it, and names for people every
    /// scope it asks for but signing in, and no other. A skill of the
    /// managed set is for it, and what that skill tells an agent of its
    /// access (`references/*-access.json`) is the row's own. So a
    /// connection is added as one row file and one skill folder, and no
    /// list is edited. And each skill's connection has a row.
    #[test]
    fn each_connection_row_loads_names_its_scopes_and_has_a_skill() {
        let root = devstack::repo_root();
        let example = read_json(&root.join("deploy/example.jsonc")).unwrap();
        // the managed set's skills: each connection's folders, by its name
        // (a connection may have several: two services of one account)
        let mut skills: std::collections::BTreeMap<String, Vec<PathBuf>> = Default::default();
        let mut dirs = vec![root.join("templates/skills/skills")];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()) {
                if entry.is_dir() {
                    dirs.push(entry);
                } else if entry.file_name().is_some_and(|n| n == "SKILL.md") {
                    let text = fs::read_to_string(&entry).unwrap();
                    if let Some(connection) = fragment_templates::blessed::skill_connection(&text) {
                        skills.entry(connection.to_string()).or_default().push(dir.clone());
                    }
                }
            }
        }
        let out = root.join("target/xtask-tests/connection-rows");
        fs::create_dir_all(&out).unwrap();
        let mut files: Vec<PathBuf> = fs::read_dir(root.join(devstack::rows::DIR)).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "jsonc")).collect();
        files.sort();
        assert!(!files.is_empty(), "deploy/providers holds the connections' rows");
        let mut rows = vec![];
        for path in &files {
            let said = path.display();
            let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or_else(|| panic!("{said} is named for its row")).to_string();
            let written = read_json(path).unwrap();
            assert!(written.get("key").is_none() && written["connection_oauth"].get("client_id").is_none(), "{said}: a row holds no deployment's facts: its secret's store name and its client's id are given where a deployment names it");
            // as a deployment names it: the example's providers, and this row
            let deployed = |reference: Value| {
                let mut config = example.clone();
                let providers = config["providers"].as_array_mut().unwrap();
                providers.retain(|p| p["row"] != name.as_str());
                providers.push(reference);
                let file = out.join(format!("{name}.jsonc"));
                fs::write(&file, config.to_string()).unwrap();
                load(&file).unwrap_or_else(|e| panic!("{said} loads in a deployment: {e:#}"))
            };
            let alone = deployed(json!({ "row": name }));
            assert!(catalog_of(&alone).unwrap().0.get(&name).is_some_and(|p| p.connection_oauth.is_none()), "{said}: named alone, it is offered without its browser-bound connect");
            let secret = format!("fragment-{name}-oauth-secret");
            let d = deployed(json!({ "row": name, "key": secret, "client_id": format!("{name}-client") }));
            let (catalog, _) = catalog_of(&d).unwrap();
            let p = catalog.get(&name).unwrap();
            let o = p.connection_oauth.as_ref().unwrap_or_else(|| panic!("{said}: a connection, connected through the browser"));
            if o.access.read.is_some() && o.access.write.is_some() {
                assert!(!o.authorize.split_once('?').is_some_and(|(_, q)| q.split('&').any(|pair| pair == "include_granted_scopes=true")), "{said}: a row offering read only and read and write must not set include_granted_scopes=true (FIN-1236)");
            }
            assert!(p.kind == fragment_core::catalog::Kind::Connection && p.title.is_some(), "{said}: a connection, with what people call it (title)");
            assert!(bound(&d).unwrap().cell().iter().any(|(_, named)| *named == secret), "{said}: its client secret is bound from the store");
            let asked: Vec<&String> = o.access.grants().flat_map(|g| &g.scopes).collect();
            for scope in &asked {
                assert!(fragment_core::connection_signin::IDENTITY_SCOPES.contains(&scope.as_str()) || p.scope_names.contains_key(*scope), "{said}: scope_names names {scope} for people");
            }
            for named in p.scope_names.keys() {
                assert!(asked.contains(&named), "{said}: scope_names names {named}, which no access asks for");
            }
            let folders = skills.get(&name).unwrap_or_else(|| panic!("{said}: no skill of the managed set is for it (its SKILL.md's metadata: fragment: connection: {name})"));
            for told in folders.iter().flat_map(|folder| fs::read_dir(folder.join("references")).into_iter().flatten()).map(|e| e.unwrap().path()).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with("-access.json"))) {
                assert_eq!(read_json(&told).unwrap(), written["connection_oauth"]["access"], "{}: the access {said} asks for", told.display());
            }
            rows.push(name);
        }
        for (connection, folders) in &skills {
            assert!(rows.contains(connection), "{} is for {connection}, which has no row ({}/{connection}.jsonc)", folders[0].display(), devstack::rows::DIR);
        }
    }

    /// A config naming every connection's row, each with its deployment's
    /// facts, beside the example's keys; and those rows' names.
    fn every_connection_row() -> (Value, Vec<String>) {
        let root = devstack::repo_root();
        let mut config = read_json(&root.join("deploy/example.jsonc")).unwrap();
        let mut rows: Vec<String> = fs::read_dir(root.join(devstack::rows::DIR)).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "jsonc")).map(|p| p.file_stem().unwrap().to_str().unwrap().to_string()).collect();
        rows.sort();
        assert!(rows.len() >= 9, "every connection: {rows:?}");
        let providers = config["providers"].as_array_mut().unwrap();
        providers.retain(|p| p.get("row").is_none());
        providers.extend(rows.iter().map(|name| json!({ "row": name, "key": format!("fragment-{name}-oauth-secret"), "client_id": format!("{name}-client") })));
        (config, rows)
    }

    /// Goal: monday.com's connect, from its row as a deployment names it.
    /// Its install page, with the client's id, is a step of its own: an
    /// app in no marketplace is installed in an account from there alone,
    /// by an admin, and comes back to nothing. Its authorization is any
    /// row's, its own query (`force_install_if_needed`) first.
    #[test]
    fn monday_coms_connect_offers_its_install_page_beside_its_authorization() {
        use fragment_core::connection_signin::{authorize_url, install_url};
        let (config, _) = every_connection_row();
        let d = load(&config_file("monday-com-connect", &config)).unwrap();
        let (catalog, _) = catalog_of(&d).unwrap();
        let o = catalog.get("monday-com").and_then(|p| p.connection_oauth.as_ref()).unwrap();
        assert_eq!(install_url(o).as_deref(), Some("https://auth.monday.com/oauth2/authorize?response_type=install&client_id=monday-com-client"));
        let callback = "https://finite.example/api/connections/monday-com/callback";
        let asked = |scopes: &str| {
            format!("https://auth.monday.com/oauth2/authorize?force_install_if_needed=true&client_id=monday-com-client&redirect_uri=https%3A%2F%2Ffinite.example%2Fapi%2Fconnections%2Fmonday-com%2Fcallback&response_type=code&scope={scopes}&state=state&code_challenge=challenge&code_challenge_method=S256")
        };
        assert_eq!(authorize_url(o, o.access.read.as_ref().unwrap(), callback, "challenge", "state"), asked("me%3Aread+boards%3Aread+updates%3Aread+users%3Aread"));
        assert_eq!(authorize_url(o, o.access.write.as_ref().unwrap(), callback, "challenge", "state"), asked("me%3Aread+boards%3Aread+boards%3Awrite+updates%3Aread+updates%3Awrite+users%3Aread"));
        let others: Vec<&String> = catalog.providers().iter().filter(|p| p.connection_oauth.as_ref().is_some_and(|o| o.install.is_some())).map(|p| &p.name).collect();
        assert_eq!(others, ["monday-com"], "no other row has an install page");
    }

    /// Goal: a deployment naming every connection's row, each with its
    /// deployment's facts, beside the example's keys, deploys: within a
    /// computer's egress room (fragment_core::computer::egress), each of its
    /// Worker's variables within what Cloudflare takes (it refused
    /// preview's catalog, code 10054, once it named Linear's beside
    /// Google's), and the catalog read back from them as the cell reads it
    /// (cell/src/config.rs `providers`) the deployment's whole.
    #[test]
    fn every_connection_row_deploys_within_a_workers_variable() {
        use fragment_core::catalog::{part_var, Catalog, PROVIDERS_MAX};
        let (config, rows) = every_connection_row();
        let root = devstack::repo_root();
        let d = load(&config_file("every-connection-row", &config)).unwrap();
        let cell = worker_config(&d, &names(&d, Some("preview")).unwrap(), "0f0e0d0c", &test_release(), &root).unwrap();
        let vars = cell["vars"].as_object().unwrap();
        for (name, value) in vars {
            let bytes = value.as_str().map_or_else(|| value.to_string().len(), str::len);
            assert!(bytes <= WORKER_VAR_MAX_BYTES, "{name} is {bytes} bytes, past a Workers variable's {WORKER_VAR_MAX_BYTES}");
        }
        let parts: Vec<&str> = (1..=PROVIDERS_MAX).map_while(|n| vars.get(&part_var(n)).and_then(Value::as_str)).collect();
        assert!(parts.len() > 1, "more than one variable holds: {} part(s)", parts.len());
        let (catalog, _) = catalog_of(&d).unwrap();
        assert!(rows.iter().all(|r| catalog.get(r).is_some_and(|p| p.connection_oauth.is_some())), "every connection, connected through the browser");
        assert_eq!(Catalog::parse_parts(parts).unwrap(), catalog, "the cell reads the catalog whole, in order");
    }

    /// Goal: a config one of whose Worker variables Cloudflare would refuse
    /// is refused by the check every load runs (`secret list --config` too,
    /// so before it merges), naming the variable; one just within loads.
    #[test]
    fn a_variable_cloudflare_would_refuse_is_refused_at_load() {
        let mut config = read_json(&devstack::repo_root().join("deploy/example.jsonc")).unwrap();
        let npub = format!("npub1{}", "q".repeat(58));
        // 80 of 63 characters and 79 commas: 5,119 bytes
        config["operators"] = json!(vec![npub.clone(); 80]);
        let refused = load(&config_file("variable-too-long", &config)).err().map(|e| format!("{e:#}")).unwrap_or_default();
        assert!(refused.contains("the Worker variable FRAGMENT_OPERATORS is 5119 bytes, past the 5000"), "{refused}");
        // 78: 4,991 bytes
        config["operators"] = json!(vec![npub; 78]);
        assert!(load(&config_file("variable-within", &config)).is_ok());
    }

    #[test]
    fn allowed_emails_normalizes_and_rejects_bad_addresses() {
        let mut config = read_json(&devstack::repo_root().join("deploy/example.jsonc")).unwrap();
        let d = load(&config_file("allowlist-empty", &config)).unwrap();
        assert!(!config_vars(&d).unwrap().contains_key("FRAGMENT_ALLOWED_EMAILS"));

        config["allowed_emails"] = json!([" Bob@Example.COM ", "alice@example.com", "bob@example.com"]);
        let d = load(&config_file("allowlist-ok", &config)).unwrap();
        let vars = config_vars(&d).unwrap();
        assert_eq!(vars.get("FRAGMENT_ALLOWED_EMAILS"), Some(&json!("alice@example.com,bob@example.com")));

        config["allowed_emails"] = json!(["alice@example.com", "not-an-email"]);
        let err = load(&config_file("allowlist-bad", &config)).err().map(|e| format!("{e:#}")).unwrap_or_default();
        assert!(err.contains("allowed_emails"), "{err}");
    }

    /// A provider's note: the example's (its google row's, commented out)
    /// loads once uncommented and is kept as written; one over its 280
    /// characters is refused at load, naming its row.
    #[test]
    fn a_provider_note_loads_and_an_over_long_one_is_refused() {
        let path = devstack::repo_root().join("deploy/example.jsonc");
        let example = fs::read_to_string(&path).unwrap();
        let commented = example.lines().find(|l| l.trim_start().starts_with("// \"note\":")).expect("the example's google row has a commented note");
        let field: Value = serde_json::from_str(&format!("{{{}}}", commented.trim_start().trim_start_matches("// ").trim_end_matches(','))).unwrap();
        let note = field["note"].as_str().unwrap();
        let dir = devstack::repo_root().join("target/xtask-tests/provider-note");
        fs::create_dir_all(&dir).unwrap();
        let with = |note: &str| {
            let file = dir.join("deploy.jsonc");
            fs::write(&file,example.replacen(commented, &format!("\"note\": {},", serde_json::to_string(note).unwrap()), 1)).unwrap();
            load(&file)
        };
        let d = with(note).unwrap();
        let (catalog, _) = catalog_of(&d).unwrap();
        assert_eq!(catalog.get("google").unwrap().note.as_deref(), Some(note));
        assert!(catalog.providers().iter().filter(|p| p.name != "google").all(|p| p.note.is_none()), "the other rows have none");
        let over = "a".repeat(fragment_core::catalog::NOTE_MAX_CHARS + 1);
        let refused = with(&over).err().map(|e| format!("{e:#}")).unwrap_or_default();
        assert!(refused.contains("providers: google's note: 1 to 280 characters"), "{refused}");
    }

    /// A deployment that sells seats binds Stripe's key and its endpoint's
    /// secret from the store; a branch whose deploy makes its own endpoint
    /// (it names the key's file) binds the key alone: its endpoint's secret
    /// is a Worker secret (decision 58).
    #[test]
    fn a_branch_that_makes_its_endpoint_binds_no_store_secret_for_it() {
        let mut d = deployment(None, None);
        d.stripe = Some(StripeDeploy { key: "fragment-stripe-key".into(), webhook_secret: "fragment-stripe-webhook-secret".into(), portal: None, tax: None, key_file: None, api: None });
        let named = |b: &devstack::store::Bound| named_secrets(b).into_iter().map(|(_, n)| n.to_string()).collect::<Vec<_>>();
        assert!(named(&bound_for(&d, Some("p5")).unwrap()).contains(&"fragment-stripe-webhook-secret".to_string()), "no key file: the store's");
        d.stripe.as_mut().unwrap().key_file = Some("/run/secrets/stripe".into());
        let production = named(&bound_for(&d, None).unwrap());
        let branch = named(&bound_for(&d, Some("p5")).unwrap());
        assert!(production.contains(&"fragment-stripe-webhook-secret".to_string()) && production.contains(&"fragment-stripe-key".to_string()));
        assert!(!branch.contains(&"fragment-stripe-webhook-secret".to_string()) && branch.contains(&"fragment-stripe-key".to_string()));
        assert!(makes_endpoint(&d, Some("p5")) && !makes_endpoint(&d, None));
    }

    /// Every name a config gives a store secret is one: a path (the old
    /// fields' values pasted into the new ones) or anything outside the
    /// store's characters is refused with its field, and a rotation names
    /// two host secrets, not one twice.
    #[test]
    fn a_name_that_is_no_store_name_is_refused() {
        let refused = |edit: &dyn Fn(&mut Deployment)| {
            let mut d = deployment(None, None);
            edit(&mut d);
            checked(d).err().map(|e| e.to_string()).unwrap_or_default()
        };
        let r = refused(&|d| d.host_secret = "~/.config/fragment/secrets/host-secret".into());
        assert!(r.contains("host_secret is \"~/.config") && r.contains("looks like a file's path"), "{r}");
        let r = refused(&|d| d.workos.api_key = "workos api key".into());
        assert!(r.contains("workos.api_key is \"workos api key\"") && !r.contains("file's path"), "{r}");
        let r = refused(&|d| d.codestorage.private_key = String::new());
        assert!(r.contains("codestorage.private_key"), "{r}");
        let r = refused(&|d| d.host_secret_previous = Some("fragment-host-secret".into()));
        assert!(r.contains("names the host secret itself"), "{r}");
        let r = refused(&|d| d.providers = vec![json!({ "name": "xai", "kind": "operator", "hosts": ["api.x.ai"], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": ["XAI_API_KEY"], "key": "x/y" })]);
        assert!(r.contains("providers: xai's key is \"x/y\""), "{r}");
        assert!(refused(&|d| d.host_secret_previous = Some("fragment-host-secret-2026-09".into())).is_empty(), "a rotation's two names");
    }

    /// The preflight: a store holding every secret the config names lets
    /// the deploy on; one lacking some is refused, naming each missing
    /// secret, its field, and the command that sets it; no store at all is
    /// refused the same way, every secret named.
    #[test]
    fn the_preflight_names_each_missing_secret() {
        let mut d = deployment(None, None);
        d.host_secret_previous = Some("fragment-host-secret-old".into());
        d.providers = vec![json!({ "name": "xai", "kind": "operator", "hosts": ["api.x.ai"], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": ["XAI_API_KEY"], "key": "fragment-xai-api-key" })];
        let b = bound(&checked(d).unwrap()).unwrap();
        let named = named_secrets(&b);
        let listed = |names: &[&str]| names.iter().map(|n| devstack::store::Listed { name: n.to_string(), id: "0".into(), created: String::new(), modified: String::new() }).collect::<Vec<_>>();
        let all = ["fragment-host-secret", "fragment-host-secret-old", "fragment-codestorage-private-key", "fragment-workos-client-id", "fragment-workos-api-key", "fragment-xai-api-key", "another-projects-secret"];
        assert!(devstack::store::missing(&named, &listed(&all)).is_empty(), "every one there: the deploy goes on");

        let missing = devstack::store::missing(&named, &listed(&all[..4]));
        let config = Path::new("/home/p/.config/finite-next/e2e.jsonc");
        let store = devstack::store::AccountStore { name: "fragment".into(), id: "0f0e".into() };
        let said = refusal(config, Some(&store), &missing);
        assert!(said.starts_with("the account's Secrets Store fragment (0f0e) lacks 2 of the secrets this config names; nothing was built or deployed"), "{said}");
        assert!(said.contains("workos.api_key        cargo xtask secret set fragment-workos-api-key --config /home/p/.config/finite-next/e2e.jsonc"), "{said}");
        assert!(said.contains("providers: xai's key  cargo xtask secret set fragment-xai-api-key --config /home/p/.config/finite-next/e2e.jsonc"), "{said}");
        assert!(!said.contains("fragment-host-secret "), "what is there is not named: {said}");

        let said = refusal(config, None, &named);
        assert!(said.starts_with("the account has no Secrets Store yet"), "{said}");
        assert_eq!(said.matches("cargo xtask secret set ").count(), named.len(), "{said}");
    }

    /// Goal: a config without `connectors` leaves the cell its default; one
    /// with them hands the Worker exactly those, `[]` included; a bad one
    /// is refused before anything is built.
    #[test]
    fn connectors_render_for_the_worker_only_when_named() {
        let mut d = deployment(Some("finite.chat"), Some("finite.place"));
        let render = |d: &Deployment| worker_config(d, &names(d, None).unwrap(), "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap();
        assert!(render(&d)["vars"].get("FRAGMENT_CONNECTORS").is_none(), "the cell's default");
        d.connectors = Some(vec![]);
        let off = render(&d);
        assert_eq!(fragment_core::connectors::Policy::parse(off["vars"]["FRAGMENT_CONNECTORS"].as_str().unwrap()).unwrap().entries().len(), 0);
        d.connectors = Some(serde_json::from_value(json!([{"id": "other", "relayTargets": [{"host": "api.internal", "port": 443}]}])).unwrap());
        assert!(checked(d).is_err());
    }

    /// The Worker's config a deploy writes: every secret a binding to its
    /// store secret by name, no secret's value and no old name anywhere in
    /// it, and the WorkOS client id no longer a variable.
    /// Goal (#814): no deployment traces its fetches, whose URLs may carry
    /// a filled secret; its logs stay on.
    #[test]
    fn a_deploy_never_traces_its_fetches() {
        for file in ["deploy/e2e.jsonc", "deploy/example.jsonc"] {
            let text = fs::read_to_string(devstack::repo_root().join(file)).unwrap();
            let v: Value = serde_json::from_str(&devstack::strip_comments(&text)).unwrap();
            let d = load(&config_file("traces", &v)).unwrap();
            let cell = worker_config(&d, &names(&d, Some("p5")).unwrap(), "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap();
            assert_eq!((&cell["observability"]["enabled"], &cell["observability"]["traces"]), (&json!(true), &json!({ "enabled": false })), "{file}");
        }
    }

    /// Goal (2026-12-07): Cloudflare's own record of each request (its
    /// invocation log: the URL, the headers, a container's id) is kept
    /// only by a deployment that asks for it (`request_logs`: a preview's,
    /// whose hosted runs are debugged with them); our own lines are kept
    /// either way, and the admin Worker keeps what the cell does.
    /// Method: the example config rendered without the field, and with it
    /// false and true.
    #[test]
    fn a_deploy_keeps_request_logs_only_when_asked() {
        let text = fs::read_to_string(devstack::repo_root().join("deploy/example.jsonc")).unwrap();
        let mut v: Value = serde_json::from_str(&devstack::strip_comments(&text)).unwrap();
        let root = devstack::repo_root();
        for (asked, kept) in [(None, false), (Some(false), false), (Some(true), true)] {
            match asked {
                Some(a) => v["request_logs"] = json!(a),
                None => assert!(v.get("request_logs").is_none(), "the example asks for none"),
            }
            let d = load(&config_file("request-logs", &v)).unwrap();
            let n = names(&d, Some("p5")).unwrap();
            let cell = worker_config(&d, &n, "0f0e0d0c", &test_release(), &root).unwrap();
            assert_eq!(cell["observability"], json!({ "enabled": true, "logs": { "enabled": true, "invocation_logs": kept }, "traces": { "enabled": false } }), "{asked:?}");
            let admin = admin_config(&d, &cell, &n, "0f0e0d0c", &root).unwrap();
            assert_eq!(admin["observability"], cell["observability"], "{asked:?}");
        }
        v["request_logs"] = json!("yes");
        assert!(load(&config_file("request-logs", &v)).is_err(), "a boolean or nothing");
    }

    /// Goal: agents run on the platform only on a deployment that asks
    /// (`platform_agents`): its variable is `on` then, and absent otherwise,
    /// which the cell reads as off. Method: the example config rendered
    /// without the field, and with it false and true.
    #[test]
    fn platform_agents_are_on_only_when_asked() {
        let text = fs::read_to_string(devstack::repo_root().join("deploy/example.jsonc")).unwrap();
        let mut v: Value = serde_json::from_str(&devstack::strip_comments(&text)).unwrap();
        let root = devstack::repo_root();
        for (asked, on) in [(None, None), (Some(false), None), (Some(true), Some("on"))] {
            match asked {
                Some(a) => v["platform_agents"] = json!(a),
                None => assert!(v.get("platform_agents").is_none(), "the example asks for none"),
            }
            let d = load(&config_file("platform-agents", &v)).unwrap();
            let n = names(&d, Some("p5")).unwrap();
            let cell = worker_config(&d, &n, "0f0e0d0c", &test_release(), &root).unwrap();
            assert_eq!(cell["vars"].get("FRAGMENT_PLATFORM_AGENTS").and_then(Value::as_str), on, "{asked:?}");
        }
        v["platform_agents"] = json!("on");
        assert!(load(&config_file("platform-agents", &v)).is_err(), "a boolean or nothing");
    }

    #[test]
    fn the_deploy_binds_its_secrets_by_name() {
        let text = fs::read_to_string(devstack::repo_root().join("deploy/e2e.jsonc")).unwrap();
        let mut v: Value = serde_json::from_str(&devstack::strip_comments(&text)).unwrap();
        v["host_secret_previous"] = json!("fragment-host-secret-old");
        let d = load(&config_file("bindings", &v)).unwrap();
        let n = names(&d, Some("p5")).unwrap();
        let cell = worker_config(&d, &n, "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap();
        let bound: Vec<(&str, &str)> = cell["secrets_store_secrets"].as_array().unwrap().iter().map(|b| (b["binding"].as_str().unwrap(), b["secret_name"].as_str().unwrap())).collect();
        assert_eq!(
            bound,
            [
                ("HOST_SECRET", "fragment-host-secret"),
                ("HOST_SECRET_PREVIOUS", "fragment-host-secret-old"),
                ("CODESTORAGE_KEY", "fragment-codestorage-private-key"),
                ("WORKOS_CLIENT", "fragment-workos-client-id"),
                ("WORKOS_KEY", "fragment-workos-api-key"),
                ("OPERATOR_KEY_X", "fragment-x-api-key"),
                ("OPERATOR_KEY_FIRECRAWL", "fragment-firecrawl-api-key"),
                ("OPERATOR_KEY_FAL", "fragment-fal-api-key"),
                ("OPERATOR_KEY_BROWSER_USE", "fragment-browser-use-api-key"),
                ("OPERATOR_KEY_PERPLEXITY", "fragment-perplexity-api-key"),
                ("OPERATOR_KEY_GOOGLE_PLACES", "fragment-google-places-api-key"),
                ("OPERATOR_KEY_XAI", "fragment-xai-api-key"),
                ("OPERATOR_KEY_ELEVENLABS", "fragment-elevenlabs-api-key"),
            ]
        );
        assert!(cell["secrets_store_secrets"].as_array().unwrap().iter().all(|b| b["store_id"] == "0f0e0d0c"));
        assert!(cell["vars"].get("WORKOS_CLIENT_ID").is_none(), "the client id is a binding now");
        let providers = cell["vars"]["FRAGMENT_PROVIDERS"].as_str().unwrap();
        assert!(bound[5..].iter().all(|(_, name)| !providers.contains(name)), "a key's store name is the deploy's, not the cell's");
        let whole = cell.to_string();
        for old in ["FRAGMENT_HOST_SECRET", "CODESTORAGE_PRIVATE_KEY", "WORKOS_API_KEY", "FRAGMENT_KEY_", "key_file", "secrets/"] {
            assert!(!whole.contains(old), "{old} is in a rendered config");
        }
    }

    /// Goal: a deploy, a branch's too, uploads the release's files with the
    /// Worker, and serves none of them but through it. Method: the config it
    /// writes (under target/deploy, so paths are absolute) names the
    /// directory the build writes, bound as ASSETS, every request the
    /// Worker's first.
    #[test]
    fn the_deploy_uploads_the_release_files() {
        let own = deployment(Some("fragment.club"), Some("fragment.boats"));
        for (d, branch) in [(&own, None), (&deployment(None, None), Some("p5"))] {
            let cell = worker_config(d, &names(d, branch).unwrap(), "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap();
            let assets = &cell["assets"];
            assert_eq!(assets["directory"], json!(devstack::repo_root().join("cell/build/assets")), "{branch:?}");
            assert_eq!((&assets["binding"], &assets["run_worker_first"]), (&json!("ASSETS"), &json!(true)), "{branch:?}");
        }
    }

    /// Every deploy, and its rollback (wrangler reads the config for
    /// both), asks Cloudflare to move each object onto the new code at
    /// once (docs/MODEL.md, "Calls between releases").
    #[test]
    fn every_object_takes_the_deploys_code_at_once() {
        let own = deployment(Some("fragment.club"), Some("fragment.boats"));
        for (d, branch) in [(&own, None), (&deployment(None, None), Some("p5"))] {
            let cell = worker_config(d, &names(d, branch).unwrap(), "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap();
            assert_eq!(cell["durable_objects"]["code_update_strategy"], json!({ "mode": "immediate" }), "{branch:?}");
        }
    }

    /// A field gone in a hard cut is refused, never deployed without:
    /// OpenRouter's key, and the secrets' files the store replaced (a
    /// provider's among them).
    #[test]
    fn a_config_naming_a_field_gone_is_refused() {
        let text = fs::read_to_string(devstack::repo_root().join("deploy/example.jsonc")).unwrap();
        let fresh: Value = serde_json::from_str(&devstack::strip_comments(&text)).unwrap();
        // each field, and the object (a JSON pointer) it is added to
        for (field, within) in [("openrouter_api_key_file", ""), ("host_secret_file", ""), ("key_file", "/providers/1")] {
            let mut v = fresh.clone();
            v.pointer_mut(within).and_then(Value::as_object_mut).expect("the config has it").insert(field.into(), json!("~/f"));
            let refused = load(&config_file(field, &v)).err().map(|e| format!("{e:#}")).unwrap_or_default();
            assert!(refused.contains(&format!("unknown field `{field}`")), "{refused}");
        }
        assert!(load(&config_file("fresh", &fresh)).is_ok());
    }

    /// The provider catalog, its keys' store names, and a default image are
    /// checked before anything deploys.
    #[test]
    fn a_bad_catalog_or_image_is_refused_before_a_deploy() {
        let row = |extra: Value| {
            let mut r = json!({ "name": "perplexity", "kind": "operator", "hosts": ["api.perplexity.ai"], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": ["PERPLEXITY_API_KEY"] });
            r.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            r
        };
        let with = |rows: Vec<Value>| {
            let mut d = deployment(None, None);
            d.providers = rows;
            d
        };
        let d = with(vec![row(json!({ "key": "fragment-perplexity-api-key" }))]);
        let (catalog, keys) = catalog_of(&d).unwrap();
        let perplexity = catalog.get("perplexity").unwrap();
        assert_eq!((perplexity.price, &perplexity.charges), (None, &fragment_core::catalog::default_charges("perplexity")), "the price book's charges, at list");
        assert_eq!(keys, vec![("perplexity".to_string(), "fragment-perplexity-api-key".to_string())]);
        assert!(!serde_json::to_string(catalog.providers()).unwrap().contains("fragment-perplexity-api-key"), "the key's store name is the deploy's, never the cell's");
        assert!(checked(d).is_ok());
        assert!(checked(with(vec![row(json!({}))])).is_err(), "an operator key names its store secret");
        assert!(checked(with(vec![row(json!({ "key": "k", "name": "Perplexity" }))])).is_err());
        assert!(checked(with(vec![row(json!({ "key": "k", "hosts": ["localhost"] }))])).is_err());
        let google = json!({ "name": "google", "kind": "connection", "hosts": ["www.googleapis.com"], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": ["GOOGLE_OAUTH_ACCESS_TOKEN"], "key": "k" });
        assert!(checked(with(vec![google])).is_err(), "a connection has no key");
        let mut d = deployment(None, None);
        d.computers = Some(Computers { default_image: "hermes".into(), images: BTreeMap::new(), unsaved_max_ms: None, disks: vec![], disk_cleaner: None });
        assert!(checked(d).is_err());
        assert!(checked(deployment(None, None)).is_ok());
    }

    /// Goal: a deployment whose catalog would leave a computer's egress no
    /// room for the platform's hosts and a full Vault's is refused by the
    /// check every load runs (`secret list --config` too), naming how many
    /// it catches; one at the most loads. A host two rows name counts once,
    /// as a computer registers it once.
    #[test]
    fn a_catalog_past_the_egress_room_is_refused_at_load() {
        use fragment_core::computer::egress::CATALOG_HOSTS_MAX;
        let caught = |n: usize| -> Vec<Value> { (0..n).map(|i| json!({ "name": format!("p{i}"), "kind": "operator", "key": format!("k{i}"), "hosts": [format!("h{i}.test"), "shared.test"], "placements": [{ "header": "x-api-key" }], "env": [format!("P{i}_KEY")] })).collect() };
        let with = |rows: Vec<Value>| {
            let mut d = deployment(None, None);
            d.providers = rows;
            d
        };
        // n rows, n hosts of their own and one they share
        assert!(checked(with(caught(CATALOG_HOSTS_MAX - 1))).is_ok());
        let refused = checked(with(caught(CATALOG_HOSTS_MAX))).map(|_| ()).unwrap_err().to_string();
        assert!(refused.contains(&format!("providers: they catch {} hosts, and a computer's egress has room for at most {CATALOG_HOSTS_MAX}", CATALOG_HOSTS_MAX + 1)), "{refused}");
    }

    /// A deployment's SimpleX doors (cell/door.mjs): none named, no door
    /// container deployed; the door's image built from the tree, its paths
    /// made the repo's, beside the computers' or alone; kept at a digest,
    /// waited for as a computer's is, and one not in this account's
    /// registry refused.
    #[test]
    fn a_doors_container_is_the_configs_alone() {
        let n = names(&deployment(None, None), Some("preview")).unwrap();
        let classes = container_classes;
        let plain = worker_config(&deployment(None, None), &n, "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap();
        assert!(classes(&plain).is_empty(), "no computers and no doors: no container");
        assert_eq!(plain["vars"]["FRAGMENT_DOORS"], "off", "and the cell told it runs none, so it offers no SimpleX");
        let mut d = deployment(None, None);
        d.doors = Some(Doors { image: Image::Built(Built { dockerfile: "images/simplex-door/Dockerfile".into(), build_context: ".".into(), build_vars: BTreeMap::new() }) });
        let cell = worker_config(&d, &n, "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap();
        assert_eq!(classes(&cell), vec![DOOR_CLASS.to_string()], "doors alone");
        assert!(cell["vars"].get("FRAGMENT_DOORS").is_none(), "doors run: nothing said");
        assert_eq!(cell["containers"][0]["images"]["door"]["dockerfile"], json!(devstack::repo_root().join("images/simplex-door/Dockerfile")));
        let digest = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
        let pinned = format!("registry.cloudflare.com/acct/fragment-preview-door@sha256:{digest}");
        d.doors = Some(Doors { image: Image::Pinned(Pinned { image: pinned.clone() }) });
        assert_eq!(pinned_images(&d), vec![pinned.as_str()], "waited for as a computer's pinned image is");
        assert!(checked(d).is_ok());
        let mut other = deployment(None, None);
        other.doors = Some(Doors { image: Image::Pinned(Pinned { image: format!("docker.io/x/door@sha256:{digest}") }) });
        assert!(checked(other).is_err(), "a door's image pinned elsewhere");
        // beside the computers': both classes, the computers' first
        let text = fs::read_to_string(devstack::repo_root().join("deploy/e2e.jsonc")).unwrap();
        let mut v: Value = serde_json::from_str(&devstack::strip_comments(&text)).unwrap();
        v["doors"] = json!({ "image": { "dockerfile": "images/simplex-door/Dockerfile", "build_context": "." } });
        let both = load(&config_file("doors-and-computers", &v)).unwrap();
        let cell = worker_config(&both, &names(&both, Some("preview")).unwrap(), "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap();
        assert_eq!(classes(&cell), vec!["Computer".to_string(), DOOR_CLASS.to_string()]);
        // CI's deploy builds no image: a door's built from the tree is refused there too
        let why = pinned_only(&both).err().map(|e| format!("{e:#}")).unwrap_or_default();
        assert!(why.contains("the SimpleX door's"), "{why}");
        // a deploy prepares at most IMAGES_MAX images, the door's among them
        let mut full = deployment(None, None);
        let image = |i: usize| (format!("i{i}"), Image::Pinned(Pinned { image: format!("registry.cloudflare.com/acct/fragment-preview-{i}@sha256:{digest}") }));
        let computers = || Some(Computers { default_image: "i0".into(), images: (0..crate::prepare::IMAGES_MAX).map(image).collect(), unsaved_max_ms: None, disks: vec![], disk_cleaner: None });
        full.computers = computers();
        let mut with_door = deployment(None, None);
        with_door.computers = computers();
        assert!(checked(full).is_ok(), "{} computer images alone", crate::prepare::IMAGES_MAX);
        with_door.doors = Some(Doors { image: Image::Pinned(Pinned { image: pinned.clone() }) });
        let why = checked(with_door).err().map(|e| format!("{e:#}")).unwrap_or_default();
        assert!(why.contains(&format!("more than the {} a deploy prepares", crate::prepare::IMAGES_MAX)), "{why}");
    }

    /// An image kept at its digest beside one built from the tree
    /// (docs/computers.md, "Preview and production"): the pinned image is given
    /// to wrangler as it is, nothing to build, and the built one with its
    /// paths made the repo's; a pinned image that is not a digest in this
    /// account's registry is refused before anything is built, and so is an
    /// entry that is both or neither.
    #[test]
    fn a_stable_image_is_kept_at_its_digest() {
        let text = fs::read_to_string(devstack::repo_root().join("deploy/e2e.jsonc")).unwrap();
        let mut v: Value = serde_json::from_str(&devstack::strip_comments(&text)).unwrap();
        let account = v["account_id"].as_str().unwrap().to_string();
        let digest = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
        let stable = format!("registry.cloudflare.com/{account}/fragment-preview-hermes@sha256:{digest}");
        let built = json!({ "dockerfile": "images/hermes/Dockerfile", "build_context": "." });
        v["computers"]["images"] = json!({ "hermes": { "image": stable }, "next": built });
        let d = load(&config_file("pinned-stable", &v)).unwrap();
        let cell = worker_config(&d, &names(&d, Some("preview")).unwrap(), "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap();
        let images = &cell["containers"][0]["images"];
        assert_eq!(images["hermes"], json!({ "image": stable }), "kept as it is: nothing to build");
        assert_eq!(images["next"]["dockerfile"], json!(devstack::repo_root().join("images/hermes/Dockerfile")));
        assert_eq!(images["next"]["build_context"], json!(devstack::repo_root().join(".")));
        assert_eq!(cell["vars"]["FRAGMENT_COMPUTER_IMAGE"], "hermes", "new computers start on stable");
        assert_eq!(cell["vars"]["FRAGMENT_COMPUTER_PIN"], "11.9.0.1", "its computers pin the platform's names to Cloudflare's address for them");
        assert!(cell["vars"].get("FRAGMENT_COMPUTER_DISKS").is_none(), "no disks unless named");
        assert!(cell["vars"].get("FRAGMENT_DISK_CLEANER").is_none(), "the cleaner plans alone unless told to delete");
        // new computers of an image named go on disks; a name not among
        // its images is refused
        let mut on = v.clone();
        on["computers"]["disks"] = json!(["next"]);
        let d_on = load(&config_file("disks-on", &on)).unwrap();
        let cell_on = worker_config(&d_on, &names(&d_on, Some("preview")).unwrap(), "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap();
        assert_eq!(cell_on["vars"]["FRAGMENT_COMPUTER_DISKS"], "next");
        // the cleaner deletes only when the config says so (Paul: plan-only until he flips it)
        for (cleaner, var) in [(json!("plan"), None), (json!("delete"), Some("delete"))] {
            let mut c = on.clone();
            c["computers"]["disk_cleaner"] = cleaner.clone();
            let d_c = load(&config_file(&format!("cleaner-{cleaner}"), &c)).unwrap();
            let cell_c = worker_config(&d_c, &names(&d_c, Some("preview")).unwrap(), "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap();
            assert_eq!(cell_c["vars"].get("FRAGMENT_DISK_CLEANER").and_then(Value::as_str), var, "{cleaner}");
        }
        let mut wrong = on.clone();
        wrong["computers"]["disk_cleaner"] = json!("yes");
        assert!(load(&config_file("cleaner-wrong", &wrong)).is_err(), "only plan or delete");
        on["computers"]["disks"] = json!(["stub"]);
        assert!(load(&config_file("disks-unknown", &on)).err().is_some_and(|e| format!("{e:#}").contains("the disk image \"stub\" is not one of its images")));
        assert_eq!(pinned_images(&d), vec![stable.as_str()], "the deploy waits for the pinned image alone: wrangler prepares the one it builds");
        assert!(pinned_images(&deployment(None, None)).is_empty(), "no computers, no image to wait for");

        let refused = |hermes: Value, test: &str| {
            let mut v = v.clone();
            v["computers"]["images"]["hermes"] = hermes;
            load(&config_file(test, &v)).err().map(|e| format!("{e:#}")).unwrap_or_default()
        };
        for (bad, test) in [
            (format!("registry.cloudflare.com/{account}/fragment-preview-hermes:latest"), "pinned-tag"),
            (format!("registry.cloudflare.com/ffffffffffffffffffffffffffffffff/fragment-preview-hermes@sha256:{digest}"), "pinned-other-account"),
            (format!("docker.io/{account}/fragment-preview-hermes@sha256:{digest}"), "pinned-other-registry"),
            (format!("registry.cloudflare.com/{account}/fragment-preview-hermes@sha256:{}", &digest[..12]), "pinned-short"),
            (format!("registry.cloudflare.com/{account}/fragment-preview-hermes@sha256:{}", digest.to_uppercase()), "pinned-upper"),
            (format!("registry.cloudflare.com/{account}/Hermes@sha256:{digest}"), "pinned-repo-case"),
            (format!("registry.cloudflare.com/{account}/@sha256:{digest}"), "pinned-no-repo"),
        ] {
            let why = refused(json!({ "image": bad }), test);
            assert!(why.contains("computers: the image \"hermes\" is") && why.contains("not one pinned by digest in this account's registry"), "{bad}: {why}");
        }
        let both = refused(json!({ "image": stable, "dockerfile": "images/hermes/Dockerfile", "build_context": "." }), "pinned-and-built");
        assert!(both.contains("parse"), "both: {both}");
        assert!(refused(json!({}), "pinned-neither").contains("parse"), "neither");
        assert!(pinned_ok(&format!("registry.cloudflare.com/{account}/a/b.c_d-e@sha256:{digest}"), &account));
        assert!(!pinned_ok(&stable, ""), "no account");
    }

    /// Goal: CI's deploy (`--pinned-only`) builds no image. Method: the
    /// deploy itself, on a config whose DNS token's file is not there, so
    /// that a deploy that gets past its first checks stops at reading it.
    /// Invalid: an image built from the tree beside a pinned one, refused
    /// naming it before that read (and deployed by hand without the flag);
    /// the flag on a teardown. Valid: every image at its digest, or no
    /// computers.
    #[test]
    fn a_pinned_only_deploy_refuses_an_image_it_would_build() {
        let text = fs::read_to_string(devstack::repo_root().join("deploy/e2e.jsonc")).unwrap();
        let mut v: Value = serde_json::from_str(&devstack::strip_comments(&text)).unwrap();
        let account = v["account_id"].as_str().unwrap().to_string();
        let stable = json!({ "image": format!("registry.cloudflare.com/{account}/fragment-preview-hermes@sha256:{}", "9f".repeat(32)) });
        let built = json!({ "dockerfile": "images/hermes/Dockerfile", "build_context": "." });
        v["dns_token_file"] = json!(devstack::repo_root().join("target/xtask-tests/pinned-only/no-dns-token"));
        let deploy_with = |v: &Value, test: &str, more: &[&str]| {
            let path = config_file(test, v);
            let rest: Vec<String> = [&["--config", path.to_str().unwrap(), "--branch", "preview"][..], more].concat().iter().map(|s| s.to_string()).collect();
            deploy(&rest).err().map(|e| format!("{e:#}")).unwrap_or_default()
        };
        let read_the_token = "read the secret file";

        v["computers"]["images"] = json!({ "hermes": stable, "next": built });
        let refused = deploy_with(&v, "pinned-only-built", &["--pinned-only"]);
        assert!(refused.contains("--pinned-only builds no image, and this config builds next from the tree") && !refused.contains(read_the_token), "{refused}");
        assert!(deploy_with(&v, "pinned-only-by-hand", &[]).contains(read_the_token), "without the flag it goes on");

        v["computers"]["images"] = json!({ "hermes": stable, "next": stable });
        assert!(deploy_with(&v, "pinned-only-pinned", &["--pinned-only"]).contains(read_the_token), "every image at its digest");
        v.as_object_mut().unwrap().remove("computers");
        assert!(deploy_with(&v, "pinned-only-no-computers", &["--pinned-only"]).contains(read_the_token), "no computers, no image");

        let path = config_file("pinned-only-teardown", &v);
        for flag in ["--pinned-only", "--no-build"] {
            let refused = teardown(&["--config", path.to_str().unwrap(), "--branch", "preview", flag].map(String::from)).err().map(|e| e.to_string()).unwrap_or_default();
            assert!(refused.contains("--pinned-only and --no-build are a deploy's"), "{flag}: {refused}");
        }
    }

    /// A scratch checkout of one commit, and a build directory beside it
    /// (outside it, as `cell/build` is ignored), under target/xtask-tests:
    /// (the checkout, the build, its commit).
    fn scratch_checkout(name: &str) -> (PathBuf, PathBuf, String) {
        let base = devstack::repo_root().join("target/xtask-tests").join(name);
        let _ = fs::remove_dir_all(&base);
        let (repo, build) = (base.join("repo"), base.join("build"));
        fs::create_dir_all(&repo).unwrap();
        git_in(&repo, &["init", "-q"]);
        fs::write(repo.join("file"), "a").unwrap();
        git_in(&repo, &["add", "file"]);
        git_in(&repo, &["commit", "-q", "-m", "A"]);
        let commit = git_in(&repo, &["rev-parse", "HEAD"]);
        (repo, build, commit)
    }

    fn git_in(repo: &Path, args: &[&str]) -> String {
        let out = Command::new("git").args(["-c", "user.name=Test", "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false"]).args(args).current_dir(repo).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// A finished release build in `build`, made from `made_from`.
    fn mark_build(build: &Path, made_from: Option<&str>) {
        fs::create_dir_all(build.join("assets")).unwrap();
        fs::write(build.join(devstack::built::WASM), b"\0asm release").unwrap();
        fs::write(build.join("assets/shell.3f9a2c1b4d5e.js"), b"shell").unwrap();
        devstack::built::building(build, devstack::built::RELEASE).unwrap().finish(made_from).unwrap();
    }

    #[test]
    fn only_a_managed_dev_preview_can_upload_its_exact_dev_build() {
        let (repo, build, commit) = scratch_checkout("preview-dev");
        let dev = || devstack::built::building(&build, crate::build::Profile::Dev.name()).unwrap().finish(Some(&commit)).unwrap();
        mark_build(&build, Some(&commit));
        let preview = Shipped::PreviewDev(dev());
        preview.check(&repo, &build).unwrap();
        assert!(Shipped::of(false, &repo, &build).unwrap().check(&repo, &build).is_err());
        assert!(Shipped::of(true, &repo, &build).is_err());
        for flag in ["--dev", "--publish", "--profile", "--release"] {
            assert!(args(&["--config".into(), "production.jsonc".into(), flag.into()]).is_err());
        }
        fs::write(build.join(devstack::built::WASM), b"changed").unwrap();
        assert!(preview.check(&repo, &build).is_err());
        dev();
        assert!(preview.check(&repo, &build).is_err(), "another finished dev build");
        mark_build(&build, Some(&commit));
        assert!(preview.check(&repo, &build).is_err(), "a release replacing dev");
        Shipped::of(true, &repo, &build).unwrap();
        fs::remove_dir_all(repo.parent().unwrap()).unwrap();
    }

    /// Goal: CI's deploy (`--no-build`) ships the build its e2e ran, and
    /// only when that build is of the commit it deploys: its release is
    /// that commit's, and nothing else may run under it. Valid: the
    /// release's build of this commit, checked as the deploy starts and
    /// again as wrangler reads it (a replay). Invalid: another commit's
    /// build (an artifact of another run), and a build of a tree with
    /// changes. A deploy that builds takes the release's build it made,
    /// whatever its commit, as before.
    #[test]
    fn a_deploy_that_builds_nothing_ships_its_own_commits_build() {
        let parse = |args: &[&str]| super::args(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap();
        assert!(parse(&["--config", "preview.jsonc", "--branch", "preview", "--pinned-only", "--no-build"]).no_build);
        assert!(!parse(&["--config", "preview.jsonc", "--branch", "preview", "--pinned-only"]).no_build);
        let nowhere = Path::new("/nonexistent");
        assert!(matches!(Shipped::of(false, nowhere, nowhere).unwrap(), Shipped::Builds), "a deploy that builds checks its build once built");

        let (repo, build, this) = scratch_checkout("no-build");
        let other = "d".repeat(40);
        mark_build(&build, Some(&this));
        let built = Shipped::of(true, &repo, &build).unwrap();
        assert!(matches!(&built, Shipped::Built { commit } if *commit == this));
        assert_eq!(built.check(&repo, &build).unwrap(), built.check(&repo, &build).unwrap());
        mark_build(&build, Some(&other));
        let refused = format!("{:#}", built.check(&repo, &build).unwrap_err());
        assert!(refused.contains(&format!("build of {other}, not of {this}")), "{refused}");
        assert!(Shipped::of(true, &repo, &build).is_err(), "nor does one start");
        Shipped::Builds.check(&repo, &build).unwrap();
        mark_build(&build, None);
        let refused = format!("{:#}", built.check(&repo, &build).unwrap_err());
        assert!(refused.contains("no commit (its tree had changes)"), "{refused}");
        fs::remove_dir_all(repo.parent().unwrap()).unwrap();
    }

    /// Goal: a deploy that builds nothing deploys as the commit whose build
    /// it checked, never as one HEAD names later (Codex review of #1640: a
    /// checkout switched while the deploy waits for its images would ship
    /// A's bytes as release B). Valid: the release is the checked commit's,
    /// asked again (a replay). Invalid: the checkout moved to another
    /// commit, or back at it with changes not committed: refused before the
    /// config is rendered, and as wrangler reads the build. Restart: the
    /// checkout clean at that commit again deploys as it.
    #[test]
    fn a_deploy_that_builds_nothing_deploys_as_the_commit_it_checked() {
        let (repo, build, a) = scratch_checkout("no-build-release");
        mark_build(&build, Some(&a));
        let shipped = Shipped::of(true, &repo, &build).unwrap();
        assert_eq!(shipped.release(&repo, &build).unwrap().id, a[..12]);
        assert_eq!(shipped.release(&repo, &build).unwrap().id, a[..12]);

        git_in(&repo, &["commit", "-q", "--allow-empty", "-m", "B"]);
        let moved = shipped.release(&repo, &build);
        assert!(moved.is_err(), "A's build deployed as {:?}", moved.map(|r| r.id));
        assert!(shipped.check(&repo, &build).is_err(), "nor read by wrangler");

        git_in(&repo, &["checkout", "-q", &a]);
        fs::write(repo.join("file"), "changed").unwrap();
        assert!(shipped.release(&repo, &build).is_err(), "A with changes is not A");
        git_in(&repo, &["checkout", "-q", "--", "file"]);
        assert_eq!(shipped.release(&repo, &build).unwrap().id, a[..12]);
        fs::remove_dir_all(repo.parent().unwrap()).unwrap();
    }

    /// Only a pinned preview deploy may override its images, each named
    /// once. The normal config stays unchanged on disk; `hermes`, the
    /// default, and the doors' image resolve to master's account-local
    /// digests in the Worker's effective config, and another image the
    /// config pins (an upgrade's starting one) is kept.
    #[test]
    fn preview_follows_each_image_and_production_keeps_its_pins() {
        let digest = format!("sha256:{}", "ab".repeat(32));
        let door_digest = format!("sha256:{}", "ef".repeat(32));
        let (hermes, door) = (format!("hermes={digest}"), format!("door={door_digest}"));
        let parse = |args: &[&str]| super::args(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        let mut d = deployment(None, None);
        let text = fs::read_to_string(devstack::repo_root().join("deploy/e2e.jsonc")).unwrap();
        let v: Value = serde_json::from_str(&devstack::strip_comments(&text)).unwrap();
        d.computers = Some(serde_json::from_value(v["computers"].clone()).unwrap());
        // the door pinned by hand in the config, as preview's was before master's job owned it
        let by_hand = format!("{REGISTRY}/{}/fragment-preview-door@sha256:{}", d.account_id, "01".repeat(32));
        d.doors = Some(Doors { image: Image::Pinned(Pinned { image: by_hand }) });
        let old = serde_json::to_value(&d.computers.as_ref().unwrap().images).unwrap();
        let production = parse(&["--config", "production.jsonc", "--pinned-only"]).unwrap();
        assert!(production.preview_images.is_empty());
        assert_eq!(serde_json::to_value(&d.computers.as_ref().unwrap().images).unwrap(), old);
        for bad in [
            vec!["--config", "production.jsonc", "--pinned-only", "--preview-image", &hermes],
            vec!["--config", "production.jsonc", "--branch", "production", "--pinned-only", "--preview-image", &door],
            vec!["--config", "preview.jsonc", "--branch", "preview", "--preview-image", &hermes],
            vec!["--config", "preview.jsonc", "--branch", "preview", "--pinned-only", "--preview-image", &digest],
            vec!["--config", "preview.jsonc", "--branch", "preview", "--pinned-only", "--preview-image", "stub=sha256:00"],
            vec!["--config", "preview.jsonc", "--branch", "preview", "--pinned-only", "--preview-image", &hermes, "--preview-image", &hermes],
            vec!["--config", "preview.jsonc", "--branch", "preview", "--pinned-only", "--preview-image"],
            vec!["--config", "preview.jsonc", "--branch", "preview", "--pinned-only", "--preview-image-digest", &digest],
        ] { assert!(parse(&bad).is_err(), "{bad:?}"); }
        let good = parse(&["--config", "preview.jsonc", "--branch", "preview", "--pinned-only", "--preview-image", &hermes, "--preview-image", &door]).unwrap();
        assert_eq!(good.preview_images, [("hermes".to_string(), digest.clone()), ("door".to_string(), door_digest.clone())]);
        for bad in ["latest", "sha256:abc", "sha256:../../other"] {
            assert!(preview_image(&mut d, "hermes", bad).is_err());
            assert!(preview_image(&mut d, "door", bad).is_err());
        }
        assert!(preview_image(&mut d, "stub", &digest).is_err());
        for (name, digest) in &good.preview_images {
            preview_image(&mut d, name, digest).unwrap();
        }
        pinned_only(&d).unwrap();
        let c = d.computers.as_ref().unwrap();
        assert_eq!(c.default_image, "hermes");
        let expected = format!("{REGISTRY}/{}/fragment-preview-computer-hermes-canary@{digest}", d.account_id);
        let expected_door = format!("{REGISTRY}/{}/fragment-preview-door@{door_digest}", d.account_id);
        assert_eq!(serde_json::to_value(&c.images["hermes"]).unwrap(), json!({"image": expected}));
        assert_eq!(pinned_images(&d), [expected.as_str(), expected_door.as_str()], "each waited for before the deploy changes anything");
        let worker = worker_config(&d, &names(&d, Some("preview")).unwrap(), "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap();
        assert_eq!(worker["vars"]["FRAGMENT_COMPUTER_IMAGE"], "hermes");
        assert_eq!(container_classes(&worker), ["Computer", DOOR_CLASS]);
        assert_eq!(worker["containers"][0]["images"]["hermes"], json!({"image": expected}));
        assert_eq!(worker["containers"][1]["images"], json!({"door": {"image": expected_door}}));
        // Replaying the same resolution leaves the effective config alone.
        let before = pinned_images(&d).into_iter().map(str::to_string).collect::<Vec<_>>();
        preview_image(&mut d, "hermes", &digest).unwrap();
        preview_image(&mut d, "door", &door_digest).unwrap();
        assert_eq!(pinned_images(&d), before);
        // an upgrade's starting image, pinned by the config, stays as pinned
        let production = format!("{REGISTRY}/{}/fragment-computer-hermes@sha256:{}", d.account_id, "cd".repeat(32));
        d.computers.as_mut().unwrap().images.insert("production".into(), Image::Pinned(Pinned { image: production.clone() }));
        preview_image(&mut d, "hermes", &digest).unwrap();
        let c = d.computers.as_ref().unwrap();
        assert_eq!(serde_json::to_value(&c.images["production"]).unwrap(), json!({"image": production}));
        assert_eq!(serde_json::to_value(&c.images["hermes"]).unwrap(), json!({"image": expected}));
    }

    /// Goal: a config that runs no doors (production's, today) deploys as
    /// it did before preview followed the door. Valid: preview's two
    /// overrides on a config without doors render the Worker's config the
    /// override of `hermes` alone did, with no door's container, and wait
    /// for Hermes's image alone; a door built from the tree is still
    /// refused by `--pinned-only` until the override pins it.
    #[test]
    fn a_config_without_doors_deploys_as_before() {
        let text = fs::read_to_string(devstack::repo_root().join("deploy/e2e.jsonc")).unwrap();
        let v: Value = serde_json::from_str(&devstack::strip_comments(&text)).unwrap();
        let (digest, door_digest) = (format!("sha256:{}", "ab".repeat(32)), format!("sha256:{}", "ef".repeat(32)));
        let rendered = |d: &Deployment| worker_config(d, &names(d, Some("preview")).unwrap(), "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap();
        let mut hermes_alone = load(&config_file("no-doors-hermes", &v)).unwrap();
        preview_image(&mut hermes_alone, "hermes", &digest).unwrap();
        let mut both = load(&config_file("no-doors-both", &v)).unwrap();
        assert!(both.doors.is_none(), "deploy/e2e.jsonc runs no doors");
        preview_image(&mut both, "hermes", &digest).unwrap();
        preview_image(&mut both, "door", &door_digest).unwrap();
        assert!(both.doors.is_none(), "the override runs no door the config does not");
        pinned_only(&both).unwrap();
        assert_eq!(rendered(&both), rendered(&hermes_alone));
        assert_eq!(container_classes(&rendered(&both)), ["Computer"]);
        assert_eq!(pinned_images(&both), pinned_images(&hermes_alone));
        // a door the config builds from the tree: refused by CI's deploy
        // until master's pin replaces it in memory
        let mut built = v.clone();
        built["doors"] = json!({ "image": { "dockerfile": "images/simplex-door/Dockerfile", "build_context": "." } });
        let mut d = load(&config_file("door-built", &built)).unwrap();
        preview_image(&mut d, "hermes", &digest).unwrap();
        let why = pinned_only(&d).err().map(|e| format!("{e:#}")).unwrap_or_default();
        assert!(why.contains("builds the SimpleX door's from the tree"), "{why}");
        preview_image(&mut d, "door", &door_digest).unwrap();
        pinned_only(&d).unwrap();
    }

    /// The deployment's mail: its `mail_from` is the cell's
    /// `FRAGMENT_MAIL_FROM`, beside the Email Sending binding the cell's
    /// config declares; without one, the cell sends no mail.
    #[test]
    fn the_mail_comes_from_the_config_s_address() {
        let text = fs::read_to_string(devstack::repo_root().join("deploy/e2e.jsonc")).unwrap();
        let mut v: Value = serde_json::from_str(&devstack::strip_comments(&text)).unwrap();
        let rendered = |v: &Value, test: &str| {
            let d = load(&config_file(test, v)).unwrap();
            worker_config(&d, &names(&d, Some("p5")).unwrap(), "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap()
        };
        v.as_object_mut().unwrap().remove("mail_from");
        let none = rendered(&v, "mail-none");
        assert!(none["vars"].get("FRAGMENT_MAIL_FROM").is_none());
        v["mail_from"] = json!(" fragment <mail@finite.place> ");
        let cell = rendered(&v, "mail-from");
        assert_eq!(cell["vars"]["FRAGMENT_MAIL_FROM"], "fragment <mail@finite.place>");
        assert_eq!(cell["send_email"], json!([{ "name": "EMAIL" }]));
        v["mail_from"] = json!("mail@finite.place");
        assert_eq!(rendered(&v, "mail-bare")["vars"]["FRAGMENT_MAIL_FROM"], "mail@finite.place");
        for from in ["", "not an address", "Fragment <mail@finite.place", "mail@finite.place\n", "\"Fragment\" <mail@finite.place>"] {
            v["mail_from"] = json!(from);
            let why = format!("{:#}", load(&config_file("mail-invalid", &v)).err().unwrap());
            assert!(why.contains("mail_from:"), "{why}");
        }
    }

    #[test]
    fn inbound_email_domain_and_prefix_render_and_validate() {
        let text = fs::read_to_string(devstack::repo_root().join("deploy/e2e.jsonc")).unwrap();
        let mut v: Value = serde_json::from_str(&devstack::strip_comments(&text)).unwrap();
        let rendered = |v: &Value, test: &str| {
            let d = load(&config_file(test, v)).unwrap();
            worker_config(&d, &names(&d, Some("p5")).unwrap(), "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap()
        };
        let none = rendered(&v, "inbound-email-none");
        assert!(none["vars"].get("FRAGMENT_INBOUND_EMAIL_DOMAIN").is_none());
        v["inbound_email_domain"] = json!(" Finite.Build ");
        v["inbound_email_prefix"] = json!("p5.");
        let cell = rendered(&v, "inbound-email-set");
        assert_eq!(cell["vars"]["FRAGMENT_INBOUND_EMAIL_DOMAIN"], "finite.build");
        assert_eq!(cell["vars"]["FRAGMENT_INBOUND_EMAIL_PREFIX"], "p5.");
        v.as_object_mut().unwrap().remove("inbound_email_domain");
        let why = format!("{:#}", load(&config_file("inbound-email-prefix-only", &v)).err().unwrap());
        assert!(why.contains("inbound_email_prefix requires inbound_email_domain"), "{why}");
        v["inbound_email_domain"] = json!("not a domain");
        let why = format!("{:#}", load(&config_file("inbound-email-bad-domain", &v)).err().unwrap());
        assert!(why.contains("inbound_email_domain:"), "{why}");
    }

    /// Finite's own deployment's `models` (deploy/example.jsonc; decision
    /// 61): its tiers on GLM-5.3 Flash through OpenRouter, each naming its
    /// key, which is bound for each slot (one secret, two bindings) and is
    /// nowhere in the cell's variable, and its provider routing, which is,
    /// under the ceiling the price book charges; its fallback and vision on
    /// Workers AI's DeepSeek V4.1 Flash. A preview's (deploy/e2e.jsonc) names
    /// its transcription slot alone: its tiers are on Workers AI, and it
    /// needs no OpenRouter key to deploy.
    #[test]
    fn a_deployments_models_bind_their_keys_and_render_without_them() {
        let rendered = |file: &str| {
            let d = load(&devstack::repo_root().join(file)).unwrap();
            let n = names(&d, Some("p5")).unwrap();
            (worker_config(&d, &n, "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap(), bound(&d).unwrap())
        };
        let (cell, b) = rendered("deploy/example.jsonc");
        let models: Value = serde_json::from_str(cell["vars"]["FRAGMENT_MODELS"].as_str().unwrap()).unwrap();
        let routing = json!({ "provider": { "zdr": true, "sort": "throughput", "require_parameters": true, "quantizations": ["fp8", "bf16"], "max_price": { "prompt": 0.15, "completion": 0.5 } } });
        let routed = json!({ "provider": "openai", "base_url": "https://openrouter.ai/api/v1", "model": "z-ai/glm-5.3-flash", "body": routing });
        let flash = json!({ "provider": "workers_ai", "model": "@cf/deepseek-ai/deepseek-v4.1-flash-1017" });
        let whisper = json!({ "provider": "workers_ai", "model": "@cf/openai/whisper-large-v3-turbo", "price": { "neurons_a_minute": 46.63 } });
        let listed = fragment_core::models::legacy(&json!({ "cheap": routed, "medium": routed, "fallback": flash, "vision": flash, "transcription": whisper })).unwrap();
        assert_eq!(models, listed, "no key in the cell's variable, the routing in it, as routes over slots, its transcription slot as named");
        assert_eq!(models["transcription"], whisper);
        assert_eq!(models["routes"].as_array().map(|r| r.iter().map(|r| r["name"].clone()).collect::<Vec<_>>()), Some(vec![json!("cheap"), json!("medium")]));
        let parsed = fragment_core::models::Models::parse(Some(&models.to_string()), &fragment_core::price::PriceBook::defaults(), false).unwrap();
        assert_eq!(parsed.slots[parsed.routes[parsed.default].slot].upstream.model(), fragment_core::models::OPENROUTER_FLASH);
        // the ceiling OpenRouter routes under is the one the price book charges, with OpenRouter's fee
        use fragment_core::price::{BP, CREDITS_FEE_BP_DEFAULT, OPENROUTER_FEE_BP};
        let row = parsed.priced(fragment_core::price::PriceBook::defaults()).models.into_iter().find(|m| m.model == fragment_core::models::OPENROUTER_FLASH).unwrap().price;
        let ceiling = |per_million: &Value| (per_million.as_f64().unwrap() * 1e6).round() as i64 * i64::from(BP + OPENROUTER_FEE_BP) / i64::from(BP + CREDITS_FEE_BP_DEFAULT);
        let max = &routing["provider"]["max_price"];
        assert!(row.input >= ceiling(&max["prompt"]) && row.cached_input >= row.input && row.cache_write >= row.input && row.output >= ceiling(&max["completion"]), "{row:?}");
        let bindings: Vec<(&str, &str)> = cell["secrets_store_secrets"].as_array().unwrap().iter().map(|b| (b["binding"].as_str().unwrap(), b["secret_name"].as_str().unwrap())).collect();
        assert!(bindings.contains(&("MODEL_KEY_CHEAP", "fragment-openrouter-key")) && bindings.contains(&("MODEL_KEY_MEDIUM", "fragment-openrouter-key")), "{bindings:?}");
        assert!(!bindings.iter().any(|(binding, _)| *binding == "MODEL_KEY_FALLBACK" || *binding == "MODEL_KEY_VISION"), "Workers AI needs no key");
        assert_eq!(b.model_keys, [("cheap".to_string(), "fragment-openrouter-key".to_string()), ("medium".into(), "fragment-openrouter-key".into())]);
        // a deploy without the key is refused, naming it once, with both slots
        let named = named_secrets(&b);
        assert_eq!(named.iter().filter(|(_, n)| *n == "fragment-openrouter-key").map(|(f, _)| f.as_str()).collect::<Vec<_>>(), ["models.cheap.key, models.medium.key"]);
        let all: Vec<&str> = named.iter().map(|(_, n)| *n).filter(|n| *n != "fragment-openrouter-key").collect();
        let listed: Vec<devstack::store::Listed> = all.iter().map(|n| devstack::store::Listed { name: n.to_string(), id: "0".into(), created: String::new(), modified: String::new() }).collect();
        let missing = devstack::store::missing(&named, &listed);
        let said = refusal(Path::new("/home/p/prod.jsonc"), Some(&devstack::store::AccountStore { name: "fragment".into(), id: "0f0e".into() }), &missing);
        assert!(said.contains("lacks 1 of the secrets") && said.contains("models.cheap.key, models.medium.key  cargo xtask secret set fragment-openrouter-key --config /home/p/prod.jsonc"), "{said}");

        // the preview's: every tier on Workers AI, no key named or bound,
        // and the transcription slot it names
        let (cell, b) = rendered("deploy/e2e.jsonc");
        let models: Value = serde_json::from_str(cell["vars"]["FRAGMENT_MODELS"].as_str().unwrap()).unwrap();
        assert_eq!(models, fragment_core::models::legacy(&json!({ "transcription": whisper })).unwrap(), "the cell's defaults, every slot on Workers AI, transcribing on the Whisper it names");
        let parsed = fragment_core::models::Models::parse(Some(&models.to_string()), &fragment_core::price::PriceBook::defaults(), false).unwrap();
        assert_eq!(parsed, fragment_core::models::Models { transcription: parsed.transcription.clone(), ..fragment_core::models::Models::defaults() }, "the cell's defaults");
        assert_eq!(parsed.transcription.as_ref().map(|t| t.upstream.model()), Some("@cf/openai/whisper-large-v3-turbo"));
        assert!(b.model_keys.is_empty() && !cell.to_string().contains("MODEL_KEY_"));
    }

    /// Goal: a deployment's `models` the cell would refuse, or whose key the
    /// deploy could not bind, is refused before anything is read or made,
    /// saying which slot and why; the fields it replaced are refused, naming
    /// it. Invalid: an unknown provider, an OpenAI-compatible API without a
    /// key's name (or with one that is no string, or no store name), a key
    /// on a Workers AI slot, a bad base URL, an unknown slot, an unpriced
    /// model (on OpenRouter, one whose slot names no whole ceiling),
    /// `models` no object, and `vision_model` or `fallback_model`. Valid: a
    /// slot alone, rendered with the rest the cell's, and any model on
    /// OpenRouter at its ceiling.
    #[test]
    fn a_deployments_models_out_of_shape_are_refused() {
        let with = |models: Value| {
            let mut d = deployment(None, None);
            d.models = Some(models);
            checked(d).err().map(|e| format!("{e:#}")).unwrap_or_default()
        };
        let row = |extra: Value| {
            let mut r = json!({ "provider": "openai", "base_url": "https://finite-private.finite.containers.tinfoil.dev/v1", "key": "fragment-finite-private-key", "model": "glm-5-3-flash" });
            r.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            json!({ "cheap": r })
        };
        assert_eq!(with(row(json!({}))), "", "Finite Private's, as example.jsonc names it");
        let refused = |models: Value, says: &str| {
            let e = with(models.clone());
            assert!(e.contains(says), "{models}: {e}");
        };
        refused(row(json!({ "provider": "anthropic" })), "models.slots.cheap: its provider is workers_ai (a Workers AI model, through the gateway) or openai (an OpenAI-compatible API), not \"anthropic\"");
        refused(json!({ "cheap": { "model": "glm-5-3-flash" } }), "models.slots.cheap: its provider is workers_ai");
        refused(json!({ "cheap": { "provider": "openai", "base_url": "https://a.example/v1", "model": "glm-5-3-flash" } }), "models.slots.cheap: an OpenAI-compatible API names its key");
        refused(row(json!({ "key": 7 })), "models.slots.cheap: its key is its secret's name in the store, a string");
        refused(row(json!({ "key": "~/.config/fragment/secrets/finite-private" })), "models.cheap.key is \"~/.config/fragment/secrets/finite-private\", which is no Secrets Store secret's name");
        refused(json!({ "vision": { "provider": "workers_ai", "model": "@cf/deepseek-ai/deepseek-v4.1-flash-1017", "key": "fragment-finite-private-key" } }), "models.slots.vision: only an OpenAI-compatible API (provider openai) names a key");
        refused(row(json!({ "base_url": "http://finite-private.finite.containers.tinfoil.dev/v1" })), "models.slots.cheap: base_url:");
        refused(row(json!({ "base_url": "http://127.0.0.1:4810/v1" })), "models.slots.cheap: base_url:");
        refused(row(json!({ "base_url": "https://finite-private.finite.containers.tinfoil.dev/v1/" })), "without a query or a trailing /");
        refused(row(json!({ "model": "glm-6" })), "models.slots.cheap: the model \"glm-6\" is not in the price book");
        // a model on OpenRouter is priced at the ceiling its slot names: any id, none without one
        let openrouter = |max_price: Value| row(json!({ "base_url": "https://openrouter.ai/api/v1", "key": "fragment-openrouter-key", "model": "deepseek/deepseek-v4.1-flash", "body": { "provider": { "zdr": true, "max_price": max_price } } }));
        assert_eq!(with(openrouter(json!({ "prompt": 0.15, "completion": 0.5 }))), "", "an id the book has no row for, at its ceiling");
        refused(row(json!({ "base_url": "https://openrouter.ai/api/v1", "model": "deepseek/deepseek-v4.1-flash", "body": { "provider": { "zdr": true } } })), "models.slots.cheap: a model on OpenRouter is priced at the ceiling its calls route under: name it in body.provider.max_price");
        refused(openrouter(json!({ "prompt": 0.15 })), "models.slots.cheap: body.provider.max_price.completion is the dollars a million tokens");
        for base_url in ["https://OPENROUTER.AI/api/v1", "https://openrouter.ai:443/api/v1", "https://eu.openrouter.ai/api/v1"] {
            refused(row(json!({ "base_url": base_url, "model": "anthropic/claude-opus-5.5" })), "models.slots.cheap: a model on OpenRouter is priced at the ceiling its calls route under");
        }
        // a list of routes is checked as the cell checks it
        refused(json!({ "routes": [], "default": "cheap", "slots": { "cheap": { "provider": "workers_ai", "model": "@cf/zai-org/glm-5.3" } } }), "models.routes: 1 to 8 routes, the ones people pick, not 0");
        refused(json!([]), "models is an object");
        // a body: the API's own fields, rendered as named; one the cell refuses, refused here
        refused(row(json!({ "body": "zdr" })), "body is a JSON object of the fields every call to this API carries");
        refused(row(json!({ "body": { "max_tokens": 64 } })), "models.slots.cheap: body names max_tokens, which the route writes itself");
        refused(row(json!({ "body": { "x": "a".repeat(4096) } })), "models.slots.cheap: body is 4104 bytes of JSON, past 4096");
        let big = row(json!({ "body": { "x": "a".repeat(2500) } }))["cheap"].clone();
        refused(json!({ "cheap": big, "medium": big }), "past a Workers variable's 5000: shorten the slots' bodies");
        assert_eq!(with(row(json!({ "body": { "provider": { "zdr": true } } }))), "", "a body within its bounds");
        // a model off OpenRouter at the list price its slot names (the private tier's fallback, Tinfoil's)
        let listed = json!({ "input": 0.65, "cached_input": 0.13, "output": 1.45 });
        let tinfoil = |price: Value| json!({ "fallback": { "provider": "openai", "base_url": "https://inference.tinfoil.sh/v1", "key": "fragment-tinfoil-api-key", "model": "deepseek-v4-1-flash", "price": price } });
        assert_eq!(with(tinfoil(listed.clone())), "", "an id the book has no row for, at the price its slot names");
        refused(tinfoil(json!({ "input": 0.65 })), "models.slots.fallback: price.output is the dollars a million tokens its API lists, from 0 to 1000, not nothing");
        refused(tinfoil(json!({ "input": -1, "output": 1.45 })), "models.slots.fallback: price.input is the dollars a million tokens its API lists, from 0 to 1000, not -1");
        let mut priced_twice = openrouter(json!({ "prompt": 0.15, "completion": 0.5 }));
        priced_twice["cheap"]["price"] = listed.clone();
        refused(priced_twice, "models.slots.cheap: a model on OpenRouter is priced at its ceiling (body.provider.max_price), not a price of its own");
        // a slot alone: rendered as the routes it meant, the rest the default config's
        let text = fs::read_to_string(devstack::repo_root().join("deploy/e2e.jsonc")).unwrap();
        let mut v: Value = serde_json::from_str(&devstack::strip_comments(&text)).unwrap();
        v["models"] = json!({ "fallback": { "provider": "workers_ai", "model": "@cf/zai-org/glm-5.3" } });
        let d = load(&config_file("models-fallback", &v)).unwrap();
        let n = names(&d, Some("p5")).unwrap();
        let vars = worker_config(&d, &n, "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap()["vars"].clone();
        let alone = json!({ "fallback": { "provider": "workers_ai", "model": "@cf/zai-org/glm-5.3" } });
        assert_eq!(vars["FRAGMENT_MODELS"], fragment_core::models::legacy(&alone).unwrap().to_string(), "and no transcription slot: none named");
        let parsed = fragment_core::models::Models::parse(vars["FRAGMENT_MODELS"].as_str(), &fragment_core::price::PriceBook::defaults(), false).unwrap();
        assert_eq!(parsed.transcription, None, "a config naming no transcription slot transcribes nothing");
        // Tinfoil's, its price in the cell's variable and its key bound for its slot alone
        v["models"] = tinfoil(listed.clone());
        let d = load(&config_file("models-tinfoil", &v)).unwrap();
        let cell = worker_config(&d, &n, "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap();
        let models: Value = serde_json::from_str(cell["vars"]["FRAGMENT_MODELS"].as_str().unwrap()).unwrap();
        assert_eq!(models["slots"]["fallback"], json!({ "provider": "openai", "base_url": "https://inference.tinfoil.sh/v1", "model": "deepseek-v4-1-flash", "price": listed }), "no key in the cell's variable, the price in it");
        assert_eq!(bound(&d).unwrap().model_keys, [("fallback".to_string(), "fragment-tinfoil-api-key".to_string())]);
        // a transcription slot on an OpenAI-compatible API (a box's own
        // server): its price in the cell's variable, its key bound for it alone
        let stt = json!({ "provider": "openai", "base_url": "https://stt.example.internal/v1", "model": "whisper-large-v3", "price": { "audio_minute": 0.006 } });
        let mut keyed = stt.clone();
        keyed["key"] = json!("fragment-transcription-key");
        v["models"] = json!({ "transcription": keyed });
        let d = load(&config_file("models-transcription", &v)).unwrap();
        let cell = worker_config(&d, &n, "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap();
        let models: Value = serde_json::from_str(cell["vars"]["FRAGMENT_MODELS"].as_str().unwrap()).unwrap();
        assert_eq!(models["transcription"], stt, "no key in the cell's variable, the price in it");
        assert_eq!(bound(&d).unwrap().model_keys, [("transcription".to_string(), "fragment-transcription-key".to_string())]);
        refused(json!({ "transcription": stt }), "models.transcription: an OpenAI-compatible API names its key");
        let mut plain = keyed.clone();
        plain["base_url"] = json!("http://stt.example.internal/v1");
        refused(json!({ "transcription": plain }), "models.transcription: base_url:");
        refused(json!({ "transcription": { "provider": "workers_ai", "model": "@cf/openai/whisper-large-v3-turbo" } }), "models.transcription: price is {\"neurons_a_minute\"");
        refused(json!({ "transcription": { "provider": "workers_ai", "model": "@cf/openai/whisper-large-v3-turbo", "price": { "neurons_a_minute": 46.63 }, "key": "k" } }), "models.transcription: only an OpenAI-compatible API (provider openai) names a key");
        refused(json!({ "transcription": { "provider": "workers_ai", "model": "@cf/openai/whisper-large-v3-turbo", "price": { "neurons_a_minute": 46.63 }, "private": true } }), "models.transcription: Workers AI and OpenRouter are not private");
        // Tinfoil's Whisper, private, at its price a request: as preview names it
        let mut ears = json!({ "provider": "openai", "base_url": "https://inference.tinfoil.sh/v1", "model": "whisper-large-v3-turbo", "price": { "request": 0.01 }, "private": true });
        ears["key"] = json!("fragment-tinfoil-api-key");
        assert_eq!(with(json!({ "transcription": ears })), "", "a private slot on a confidential API");
        // a private tier whose fallback is not private is refused before anything is made (Paul, 2026-10-22)
        let mut private = row(json!({ "private": true }));
        private["vision"] = private["cheap"].clone();
        private["fallback"] = json!({ "provider": "workers_ai", "model": "@cf/deepseek-ai/deepseek-v4.1-flash-1017" });
        refused(private.clone(), "models.slots.fallback: the route cheap is private, and its agents' failures and stalls reach fallback");
        private["fallback"] = tinfoil(listed.clone())["fallback"].clone();
        private["fallback"]["private"] = json!(true);
        assert_eq!(with(private), "", "the private tier: every slot its calls reach private");
        // the fields it replaced
        for (field, now) in [("vision_model", "models.vision"), ("fallback_model", "models.fallback")] {
            let mut v = v.clone();
            v[field] = json!("@cf/deepseek-ai/deepseek-v4.1-flash-1017");
            let refused = load(&config_file(field, &v)).err().map(|e| format!("{e:#}")).unwrap_or_default();
            assert!(refused.contains(&format!("{field} is gone; name it as {now}")), "{refused}");
        }
    }

    /// The support link a person whose computer will not start is shown:
    /// an https page or a mailto address, refused before a deploy
    /// otherwise; named, it is the cell's `FRAGMENT_SUPPORT_URL`.
    #[test]
    fn a_support_link_is_checked_and_rendered() {
        let with = |u: Option<&str>| {
            let mut d = deployment(None, None);
            d.support_url = u.map(str::to_string);
            d
        };
        assert!(checked(with(Some("https://help.example.dev"))).is_ok() && checked(with(Some("mailto:help@example.dev"))).is_ok() && checked(with(None)).is_ok());
        let refused = checked(with(Some("javascript:alert(1)"))).err().map(|e| format!("{e:#}")).unwrap_or_default();
        assert!(refused.contains("support_url: \"javascript:alert(1)\" is no https: page or mailto: address"), "{refused}");
        let text = fs::read_to_string(devstack::repo_root().join("deploy/e2e.jsonc")).unwrap();
        let mut v: Value = serde_json::from_str(&devstack::strip_comments(&text)).unwrap();
        v["support_url"] = json!("mailto:help@example.dev");
        let d = load(&config_file("support-named", &v)).unwrap();
        let n = names(&d, Some("p5")).unwrap();
        assert_eq!(worker_config(&d, &n, "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap()["vars"]["FRAGMENT_SUPPORT_URL"], "mailto:help@example.dev");
    }

    #[test]
    fn a_changelog_fragment_is_checked_and_rendered() {
        let with = |c: Option<&str>| {
            let mut d = deployment(None, None);
            d.changelog_fragment = c.map(str::to_string);
            checked(d)
        };
        assert!(with(None).is_ok());
        assert!(with(Some("changelog--k3x9")).is_ok());
        assert!(with(Some("https://changelog--k3x9.finite.place")).is_ok());
        let refused = with(Some("javascript:alert(1)")).err().map(|e| format!("{e:#}")).unwrap_or_default();
        assert!(refused.contains("changelog_fragment:"), "{refused}");
        let text = fs::read_to_string(devstack::repo_root().join("deploy/e2e.jsonc")).unwrap();
        let mut v: Value = serde_json::from_str(&devstack::strip_comments(&text)).unwrap();
        v["changelog_fragment"] = json!("changelog--k3x9");
        let d = load(&config_file("changelog-named", &v)).unwrap();
        let n = names(&d, Some("p5")).unwrap();
        assert_eq!(worker_config(&d, &n, "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap()["vars"]["FRAGMENT_CHANGELOG_FRAGMENT"], "changelog--k3x9");
    }

    /// A person's upload bound: the zone's, named or the default (no
    /// variable), refused before a deploy past a blob's or at 0; named, it
    /// is the cell's `FRAGMENT_UPLOAD_MAX_BYTES`.
    #[test]
    fn an_upload_bound_is_checked_and_rendered() {
        let with = |n: Option<u64>| {
            let mut d = deployment(None, None);
            d.upload_max_bytes = n;
            d
        };
        let most = fragment_proto::limits::BLOB_MAX_BYTES;
        assert!(checked(with(Some(200_000_000))).is_ok() && checked(with(Some(most))).is_ok() && checked(with(None)).is_ok());
        for refused in [0, most + 1] {
            let said = checked(with(Some(refused))).err().map(|e| format!("{e:#}")).unwrap_or_default();
            assert!(said.contains(&format!("upload_max_bytes: {refused} is not 1 to {most} bytes")), "{said}");
        }
        let text = fs::read_to_string(devstack::repo_root().join("deploy/e2e.jsonc")).unwrap();
        let mut v: Value = serde_json::from_str(&devstack::strip_comments(&text)).unwrap();
        let d = load(&config_file("upload-default", &v)).unwrap();
        let n = names(&d, Some("p5")).unwrap();
        assert!(worker_config(&d, &n, "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap()["vars"].get("FRAGMENT_UPLOAD_MAX_BYTES").is_none(), "the default names none");
        v["upload_max_bytes"] = json!(200_000_000);
        let d = load(&config_file("upload-named", &v)).unwrap();
        assert_eq!(worker_config(&d, &n, "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap()["vars"]["FRAGMENT_UPLOAD_MAX_BYTES"], "200000000");
    }

    /// The operator's egress allowlist: none by default (no variable), and
    /// one that would open the deployment's own hosts or loopback refused
    /// before a deploy; named, it is the cell's `FRAGMENT_EGRESS_ALLOW`.
    #[test]
    fn an_egress_allowlist_is_checked_and_rendered() {
        let text = fs::read_to_string(devstack::repo_root().join("deploy/e2e.jsonc")).unwrap();
        let mut v: Value = serde_json::from_str(&devstack::strip_comments(&text)).unwrap();
        let d = load(&config_file("egress-default", &v)).unwrap();
        let n = names(&d, Some("p5")).unwrap();
        assert!(worker_config(&d, &n, "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap()["vars"].get("FRAGMENT_EGRESS_ALLOW").is_none(), "the default names none");
        v["egress_allow"] = json!(["*.corp.internal", "10.20.0.0/16", "100.101.102.103"]);
        let d = load(&config_file("egress-named", &v)).unwrap();
        let rendered = worker_config(&d, &n, "0f0e0d0c", &test_release(), &devstack::repo_root()).unwrap()["vars"]["FRAGMENT_EGRESS_ALLOW"].clone();
        assert_eq!(rendered, "*.corp.internal,10.20.0.0/16,100.101.102.103");
        // as the cell reads it back at its start
        let read = fragment_core::egress::Allow::from_var(rendered.as_str(), &n.platform_host, &n.suffix).unwrap();
        assert!(!read.is_empty() && read.celld().starts_with("*.corp.internal,10.20.0.0/16,100.101.102.103/32,!"), "{}", read.celld());
        for (entry, said) in [("127.0.0.0/8", "loopback"), ("p5.finite.place", "the platform's own"), ("*.finite.place", "the platform's own"), ("wiki:80", "no host name")] {
            v["egress_allow"] = json!([entry]);
            let d = load(&config_file("egress-refused", &v)).unwrap();
            let refused = egress_allow(&d, &n).err().map(|e| format!("{e:#}")).unwrap_or_default();
            assert!(refused.starts_with("egress_allow: ") && refused.contains(said), "{entry}: {refused}");
        }
    }
}
