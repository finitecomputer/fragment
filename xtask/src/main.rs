//! `cargo xtask <command>`: the repo's tooling, in Rust.
//!
//!   build [--dev]    build cell/ for wasm32 (worker-build 0.8.5: build.rs);
//!                    --dev is `dev`'s build (cell/wrangler.jsonc's rebuild):
//!                    no fat LTO and no wasm-opt, so a change to a file of the
//!                    release rebuilds in seconds; deploys and the e2e refuse it
//!   dev [--clean] [--real-agent [--models <config>]] [--runtime wrangler|celld]
//!                    build, then run the stack in the foreground under
//!                    `wrangler dev`: the cell on :8790 (fragments at
//!                    <name>.fragment.localhost:8790), the
//!                    code.storage fake on :8792, and the Workers AI fake on :8796
//!                    behind the model route (its calls spend their payer's
//!                    ledger; new people are seats with the month's included
//!                    credit); --real-agent runs computers on our Hermes image
//!                    and text on real models (xtask/src/dev_agent.rs);
//!                    FRAGMENT_MODELS_FILE and FRAGMENT_MODEL_KEY_FILE put
//!                    the text tiers on a deployment's own models, without
//!                    the image (docs/self-host.md, seam 3)
//!                    --runtime celld runs it on `celld dev` (CELLD_BIN;
//!                    docs/self-host.md, seam 1): no cards, computers only
//!                    on this machine's krun engine
//!                    (CELLD_CONTAINER_ENGINE=krun:<socket>; seam 2),
//!                    the secrets bound as on wrangler and read by celld
//!                    from OpenBao on :8802, its audit log on, or with
//!                    FRAGMENT_SECRETS_BACKEND=vars from its node's file
//!                    of their values (seam 12)
//!   try <template> [name]
//!                    on the running dev stack: a fragment from a template
//!                    (todo, inbox, notes), scaffolded under target/devstack/try
//!                    so nothing lands in the repo; prints what to open and paste
//!   e2e [args...]    build, then run crates/e2e (args pass through: --only <section>[,...],
//!                    --except <section>[,...], or --shard <k>/<n> (the table's, as CI
//!                    splits it); --rehearse keeps the hosted lane's rules on the
//!                    local node). The build builds the computer images ahead of
//!                    the node beside the Rust. CI splits it in two steps, so the
//!                    cache saves between them: --build-only (builds, runs
//!                    nothing), then --no-build (runs what the build left)
//!   e2e --hosted --config <file> --branch <name> [--only … | --except …]
//!       [--dry-run | --sweep] [--max-paid-calls <n>] [--operator-key-file <file>]
//!       [--upgrade-from <image>]
//!                    the suite against that branch deployment on its real vendors
//!                    (crates/e2e/src/hosted.rs); --dry-run prints its plan;
//!                    --operator-key-file names an operator key the config's
//!                    operators list (its `wipe` section's); --upgrade-from
//!                    names a config's image agent-restart's computer starts
//!                    on, upgrades from into the default, and goes back to
//!   check            every first-party JavaScript file parses (node --check;
//!                    xtask/src/js_syntax.rs) and none turns a string into
//!                    markup (xtask/src/html_sinks.rs), no runtime code runs
//!                    a string as script (xtask/src/eval_sinks.rs), the
//!                    schema lock is what the Durable Objects' steps make
//!                    (xtask/src/schema_lock.rs), the wire's files are what
//!                    crates/proto makes and its lock breaks nothing
//!                    master's holds (xtask/src/wire/), then host tests and
//!                    clippy, warnings denied
//!   audit            every Cargo.lock and package-lock.json against the
//!                    advisory databases: cargo-deny (RustSec) with each
//!                    workspace's deny.toml, npm audit on the pinned Node,
//!                    each ignore with its reason (xtask/src/audit.rs,
//!                    docs/security/dependency-scanning.md); CI's audit.yml
//!                    runs it, never `check`
//!   schema-lock      appends the Durable Objects' new schema steps to
//!                    crates/core/migrations/schema.lock, refusing to change
//!                    or drop a locked one (crates/core/src/migrate.rs)
//!   wire             writes the wire's OpenAPI document and reference
//!                    (docs/wire) and its lock (crates/proto/wire.lock) from
//!                    crates/proto, then says what it breaks of master's
//!                    (xtask/src/wire/)
//!   skills-catalog
//!                    writes cell/shell/optional-skills-hermes.json, the Hermes
//!                    optional skills a person can switch on, read from the
//!                    pinned Hermes image (xtask/src/skills_catalog.rs)
//!   secret set <name> --config <file> [--from-file <path>]
//!   secret gen <name> --config <file>
//!   secret list --config <file>
//!                    the deployment's secrets in its account's Cloudflare
//!                    Secrets Store: set one (wrangler's hidden prompt, standard
//!                    input, or a file once), make a host secret, or list names
//!                    and times; --local <state dir> for wrangler's local store
//!                    instead (xtask/src/secret.rs)
//!   deploy --config <file> [--branch <name>] [--pinned-only] [--no-build] [--preview-image <image>=<sha256:…>]…
//!                    build and deploy to Cloudflare from a deployment's config
//!                    (deploy/example.jsonc), once its secrets are all in the
//!                    store: a branch gets a complete copy of its own at
//!                    <branch>.<zone> (xtask/src/deploy.rs); --pinned-only
//!                    (CI's) refuses a config that builds a computer image
//!                    rather than keeping it at its digest; --no-build (CI's)
//!                    ships the release's build cell/build holds, refused
//!                    unless it was made from this very commit
//!                    --preview-image (hermes, door) requires --branch preview
//!                    --pinned-only, and changes only its in-memory pins
//!   image preview --output <file> [--build | --dry-run] [--summary <file>]
//!                    resolve each of master's input-keyed images (Hermes,
//!                    the SimpleX door), or build it, and prepare them
//!                    (--build; one it builds held to the disk budget first);
//!                    write each one's input key and digest for CI's preview
//!                    deploy. --dry-run prints its plan without credentials
//!                    or calls
//!   image disk <reference>
//!                    an image's share of a fresh computer's disk, refused past
//!                    IMAGE_DISK_MAX (xtask/src/image/disk.rs; images/'s
//!                    Docker lane runs it on the Hermes image)
//!   cli-release plan | record <tag>
//!                    CI's CLI input lookup/version plan, or record and
//!                    verify inputs after publishing all four tarballs
//!   image push <image> --repository <name> --tag <tag> [--summary <file>]
//!                    build an image (hermes, door) as a deploy builds it and
//!                    push it to the registry of the account CLOUDFLARE_ACCOUNT_ID
//!                    names, held to the disk budget (image disk), then print
//!                    the digest a config pins it at
//!                    (xtask/src/image.rs; the Image workflow runs it)
//!   image copy <image> --from <reference> --repository <name> --tag <tag> [--summary <file>]
//!                    copy an image another account's registry holds
//!                    (FROM_CLOUDFLARE_ACCOUNT_ID's) into that one, byte for
//!                    byte (skopeo), its digest checked unchanged: a promotion
//!   teardown --config <file> --branch <name>
//!                    remove a branch deployment (irreversible)
//!   stripe check|setup --config <file> [--branch <name>] [--webhook-secret-file <path>]
//!                    the deployment's Stripe as docs/billing.md wants it, on the
//!                    account its stripe.key_file names: check reads and says what
//!                    is wrong; setup makes what is missing (xtask/src/stripe.rs)
//!
//! dev, e2e, secret, deploy, image and teardown run wrangler and npm on the pinned Node,
//! and check runs `node --check` on it, fetched into target/tools on first
//! use, never a `node` from PATH (crates/devstack/src/node.rs).
//!
//! fragment.club runs on celld from the `celld` branch (the tag celld-final)
//! until the cutover (docs/cloudflare-v1.md, decision 35): `deploy` never
//! reaches it.

use std::net::TcpStream;
use std::path::Path;
use std::process::Command;

use anyhow::{bail, Context, Result};
use fragment_devstack as devstack;

mod audit;
mod build;
mod built_paths;
#[cfg(test)]
mod ci_caches;
#[cfg(test)]
mod ci_gate;
mod cloudflare;
mod cli_release;
mod deploy;
mod dev_agent;
mod dns;
mod eval_sinks;
mod guards;
mod html_sinks;
mod image;
mod inputs;
mod js_syntax;
mod prepare;
mod remote_loads;
#[cfg(test)]
mod markdown_dom;
#[cfg(test)]
mod continue_js;
mod rollout;
mod schema_lock;
mod skills_catalog;
mod wire;
// CI's freshness of its cached builds, compiled by itself with rustc
// (ci.yml); here for its tests alone
#[cfg(test)]
mod stamp;
mod secret;
mod stripe;

const DEV_PORT: u16 = 8790;
const DEV_CODESTORAGE_PORT: u16 = 8792;
const DEV_WORKOS_PORT: u16 = 8794;
/// The Workers AI fake behind the model route (`FRAGMENT_AI_URL`): dev
/// never calls real models.
const DEV_AI_PORT: u16 = 8796;
/// The mail fake (`FRAGMENT_MAIL_URL`): dev never sends real mail, and
/// prints each message instead.
const DEV_MAIL_PORT: u16 = 8798;
/// The Stripe fake (docs/billing.md): dev never charges a card; its
/// Checkout is a page with a Pay button.
const DEV_STRIPE_PORT: u16 = 8800;
/// OpenBao, on loopback, where the cell's secrets are (on celld, unless
/// `FRAGMENT_SECRETS_BACKEND=vars`: `dev_openbao`).
const DEV_OPENBAO_PORT: u16 = 8802;
const DEV_STRIPE_KEY: &str = "sk_test_fragment_dev";
const DEV_STRIPE_WEBHOOK: &str = "whsec_fragment_dev";
/// Where dev's mail says it comes from.
const DEV_MAIL_FROM: &str = "fragment <mail@fragment.localhost>";
/// The WorkOS fake's environment in dev.
const DEV_WORKOS_CLIENT: &str = "client_fragment_dev";
const DEV_WORKOS_KEY: &str = "sk_test_fragment_dev";
/// The identity door (crates/identity-door), dev's sign-in on celld, as a
/// self-hosted box's (docs/self-host.md, seam 4): its port, the client the
/// cell is bound as; and the OpenID Connect provider behind it (the fake,
/// with its one-field form), its port and the door's client there.
const DEV_DOOR_PORT: u16 = 8804;
const DEV_DOOR_CLIENT: &str = "client_fragment_dev_door";
const DEV_DOOR_KEY: &str = "sk_door_fragment_dev";
const DEV_OIDC_PORT: u16 = 8806;
const DEV_OIDC_CLIENT: &str = "fragment-dev-door";
const DEV_OIDC_SECRET: &str = "fragment-dev-door-secret";
const DEV_ORG: &str = "fragment-dev";
/// Dev's one connection: the WorkOS fake's stand-in OAuth provider (the
/// e2e `connections` lane's `e2e-oauth`), so settings' Connections can be
/// connected, seen connected and turned off locally. Its consent answers at
/// once and nothing real is connected; its client secret is the fake's.
const DEV_CONNECTION: &str = "sample";
/// Dev's stand-in operator keys (each its name, list price in micro-dollars
/// a call, and a made-up key no host takes) and own key, beside
/// `DEV_CONNECTION`, so settings' Connections shows each kind locally.
/// Their hosts are `.test` names: a call to one goes nowhere.
const DEV_OPERATOR_KEYS: [(&str, i64, &str); 2] = [("web-search", 5_000, "dev-web-search-key"), ("page-reader", 10_000, "dev-page-reader-key")];
const DEV_OWN_KEY: &str = "mailbox";

/// A command as errors show it: the program and its arguments only
/// (`{cmd:?}` would print the environment set on it, where a deploy may
/// hand wrangler its token).
fn shown(cmd: &Command) -> String {
    std::iter::once(cmd.get_program()).chain(cmd.get_args()).map(|a| a.to_string_lossy()).collect::<Vec<_>>().join(" ")
}

fn run(cmd: &mut Command) -> Result<()> {
    let shown = shown(cmd);
    let status = cmd.status().with_context(|| format!("could not start {shown}"))?;
    if !status.success() {
        bail!("{shown} failed: {status}");
    }
    Ok(())
}

/// cell/ for wasm32, the release's (build.rs).
fn build() -> Result<()> {
    build::cell()
}

/// `cargo xtask build [--dev]`.
fn build_cmd(args: &[String]) -> Result<()> {
    match args {
        [] => build(),
        [dev] if dev == "--dev" => build::cell_as(build::Profile::Dev),
        _ => bail!("build takes --dev alone, not {args:?}"),
    }
}

/// What `cargo xtask dev` is asked for: `--clean`, `--real-agent`, and
/// A plain dev stack's models: the cell's defaults, every route on the
/// Workers AI fake, and its transcriptions on the fake's Whisper (the model
/// preview's config names, at its price), as a deploy reads them.
fn dev_models() -> Result<String> {
    let whisper = serde_json::json!({ "provider": "workers_ai", "model": fragment_fakes::workers_ai::TRANSCRIBE_MODEL, "price": { "neurons_a_minute": 46.63 } });
    let models = serde_json::Value::Object([(fragment_core::transcribe::TRANSCRIPTION.to_string(), whisper)].into_iter().collect());
    let (cell, _) = deploy::models_cell(&models, true)?;
    Ok(cell.to_string())
}

/// `--models <config>` with it; `--runtime celld` (docs/self-host.md, seam 1).
struct DevArgs {
    clean: bool,
    real_agent: bool,
    models: Option<std::path::PathBuf>,
    celld: bool,
}

fn dev_args(args: &[String]) -> Result<DevArgs> {
    let mut out = DevArgs { clean: false, real_agent: false, models: None, celld: false };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--clean" => out.clean = true,
            "--real-agent" => out.real_agent = true,
            "--models" => out.models = Some(it.next().context("--models names a deployment's config")?.into()),
            "--runtime" => {
                out.celld = match it.next().map(String::as_str) {
                    Some("wrangler") => false,
                    Some("celld") => true,
                    other => bail!("--runtime is wrangler or celld, not {}", other.unwrap_or("nothing")),
                }
            }
            other => bail!("dev takes --clean, --real-agent, --models <config> and --runtime <wrangler|celld>, not {other:?}"),
        }
    }
    if out.models.is_some() && !out.real_agent {
        bail!("--models picks --real-agent's models: name --real-agent too");
    }
    Ok(out)
}

fn dev(args: &[String]) -> Result<()> {
    let args = dev_args(args)?;
    // the runtime: wrangler's local workerd, or celld (docs/self-host.md,
    // seam 1), located first: a missing CELLD_BIN stops the run at once
    let celld = args.celld.then(devstack::celld::CelldTools::locate).transpose()?;
    if args.real_agent && celld.as_ref().is_some_and(|c| !c.engine.computers()) {
        bail!("--real-agent runs computers on our Hermes image, and this celld node runs none: set CELLD_CONTAINER_ENGINE=krun:<the engine's socket> (docs/self-host.md, seam 2)");
    }
    // its models and key are read before anything builds
    let real = args.real_agent.then(|| dev_agent::RealAgent::read(args.models.as_deref())).transpose()?;
    // a self-hosted stack's own models (FRAGMENT_MODELS_FILE; docs/self-host.md, seam 3)
    let file = dev_agent::ModelsFile::read()?;
    if real.is_some() && file.is_some() {
        bail!("--real-agent's models and {}'s are one or the other: unset {} or drop --real-agent", dev_agent::MODELS_FILE_ENV, dev_agent::MODELS_FILE_ENV);
    }
    // the text tiers' models and their key: --real-agent's, or the file's
    let named = real.as_ref().map(|r| (&r.models, &r.slots, &r.key)).or(file.as_ref().map(|f| (&f.models, &f.slots, &f.key)));
    // the pinned Node and node_modules first: one that cannot be had stops
    // the run before a build
    let tools = devstack::Tools::locate()?;
    // dev's build, as wrangler's rebuild makes it (cell/wrangler.jsonc)
    build::cell_as(build::Profile::Dev)?;
    let clean = args.clean;
    let state = devstack::repo_root().join("target/devstack/codestorage.json");
    let workos_users = devstack::repo_root().join("target/devstack/workos.json");
    if clean {
        let _ = std::fs::remove_file(&state);
        let _ = std::fs::remove_file(&workos_users);
        // the node's state too, before the fleet seeds its local store again
        devstack::clear_state(&devstack::cell_dir())?;
    }
    let key = devstack::dev_secret("codestorage-org-key.pem", fragment_fakes::codestorage::generate_org_key_pem)?;
    let fake = fragment_fakes::codestorage::CodeStorage::start(fragment_fakes::codestorage::Options {
        org: DEV_ORG.into(),
        org_key_pem: Some(key.clone()),
        state_file: Some(state),
        port: DEV_CODESTORAGE_PORT,
        ..Default::default()
    })?;
    // sign-in: a real WorkOS environment when its files are named (its
    // redirect URI must include http://127.0.0.1:8790/auth/callback); else
    // on celld the identity door, as a self-hosted box signs people in;
    // else the WorkOS fake
    let read = |var: &str| -> Result<Option<String>> {
        match std::env::var_os(var) {
            Some(path) => Ok(Some(std::fs::read_to_string(&path).with_context(|| format!("reading {}", Path::new(&path).display()))?.trim().to_string())),
            None => Ok(None),
        }
    };
    let mut door = None;
    let (workos, workos_fake) = match (read("WORKOS_CLIENT_ID_FILE")?, read("WORKOS_API_KEY_FILE")?) {
        (Some(client_id), Some(api_key)) => (devstack::WorkOsVars { client_id, api_key, api_url: None }, None),
        _ if celld.is_some() => {
            let d = dev_door(DEV_DOOR_PORT)?;
            let vars = devstack::WorkOsVars { client_id: DEV_DOOR_CLIENT.into(), api_key: DEV_DOOR_KEY.into(), api_url: Some(d.door.url.clone()) };
            door = Some(d);
            (vars, None)
        }
        _ => {
            let fake = dev_workos_fake(&devstack::cell_dir(), &workos_users, DEV_WORKOS_PORT)?;
            (devstack::WorkOsVars { client_id: DEV_WORKOS_CLIENT.into(), api_key: DEV_WORKOS_KEY.into(), api_url: Some(fake.url.clone()) }, Some(fake))
        }
    };
    // an operator key no person holds, the dev node's own, so a person is
    // wiped here as on a deployment (`fragment operator wipe`), and signs in
    // again as a new one: a fresh agent's first run
    let operator_file = devstack::repo_root().join("target/devstack/operator-key");
    let operator = devstack::dev_secret("operator-key", || fragment_nip98::Keys::generate().secret_hex())?;
    let operator = fragment_nip98::Keys::from_secret_hex(operator.trim()).with_context(|| format!("{} holds an operator key (64 hex)", operator_file.display()))?;
    let ai = fragment_fakes::workers_ai::WorkersAi::start(DEV_AI_PORT)?;
    // the cell's own secrets: wrangler's local store, or on celld its node's
    // backend, a file of their values or OpenBao (docs/self-host.md, seam 12)
    let openbao = dev_openbao(celld.is_some(), clean, DEV_OPENBAO_PORT)?;
    let mailer = fragment_fakes::mail::Mailer::start(DEV_MAIL_PORT, true)?;
    let stripe = fragment_fakes::stripe::Stripe::start(DEV_STRIPE_PORT, DEV_STRIPE_KEY)?;
    stripe.set_endpoint(&format!("http://127.0.0.1:{DEV_PORT}/api/stripe/webhook"), DEV_STRIPE_WEBHOOK);
    let workos_label = match (&workos.api_url, &door) {
        (Some(u), Some(d)) => format!("the identity door at {u}, signing people in at {} (the OpenID Connect fake: sign in as any email)", d.provider.url),
        (Some(u), None) => format!("{u} (the fake)"),
        (None, _) => format!("WorkOS {}", workos.client_id),
    };
    let fleet = devstack::Fleet {
        host_secret: devstack::dev_secret("host-secret", || devstack::random_hex(32))?,
        codestorage_org: DEV_ORG.into(),
        codestorage_key_pem: key,
        codestorage_url: fake.url.clone(),
        host_suffix: "fragment.localhost".into(),
        host_label_suffix: None,
        // A dev fragment's pins move by its own moves, the CLI's refresh, and this poll.
        poll_interval_s: 10,
        egress_local: true,
        job_retry_delay_s: 2,
        upload_max_bytes: None,
        // text and images: the Workers AI fake, every tier on it, unless
        // --real-agent puts the text tiers on real models
        ai_url: Some(ai.url.clone()),
        ai_gateway: None,
        // and a plain stack's, the cell's defaults with its transcriptions
        // on the fake's Whisper (`dev_models`)
        models: Some(match named {
            Some((models, _, _)) => models.clone(),
            None => dev_models()?,
        }),
        // its slots on an OpenAI-compatible API, each on the one key dev binds
        model_keys: named
            .map(|(_, slots, key)| slots.iter().map(|slot| devstack::ModelKey { slot: slot.clone(), name: devstack::store::MODEL_KEY.into(), value: key.clone() }).collect())
            .unwrap_or_default(),
        // the mail fake, which prints each message (dev never sends real mail)
        mail_url: Some(mailer.url.clone()),
        mail_from: Some(DEV_MAIL_FROM.into()),
        // a dev person is a seat, with the month's included credit
        default_plan: Some("seat".into()),
        delivery_retry_s: None,
        workos: Some(workos),
        stripe: Some(devstack::StripeVars {
            key: DEV_STRIPE_KEY.into(),
            webhook_secret: DEV_STRIPE_WEBHOOK.into(),
            api_url: Some(stripe.url.clone()),
            portal: None,
            tax: false,
        }),
        // dev's glance reads no logs: it says they are not configured
        observability: None,
        // the CLI's host: sign-in and approvals happen where it points
        platform_url: format!("http://127.0.0.1:{DEV_PORT}"),
        operators: Some(fragment_core::npub::encode(operator.pubkey_hex())),
        // dev runs no move (docs/migrations.md)
        migrations: None,
        signins_pending_max: None,
        cli_begins_per_ip_minute: None,
        test_secret: None,
        // on celld, computers only on the krun engine: they need the
        // runtime's egress intercepts and snapshots (docs/self-host.md,
        // seam 2)
        computer_image: celld.as_ref().is_none_or(|c| c.engine.computers()).then(|| if real.is_some() { dev_agent::RealAgent::IMAGE } else { "stub" }.into()),
        images: match &real {
            Some(_) => vec![(dev_agent::RealAgent::IMAGE.into(), devstack::hermes_image())],
            None => vec![],
        },
        computer_snapshots: false,
        computers: true,
        // a door's image is built only for a stack that runs them (the e2e's door lane)
        doors: false,
        computer_internet: true,
        door_internet: true,
        computer_unsaved_max_ms: None,
        computer_disks: None,
        // with the WorkOS fake (dev's default), its stand-in provider; a real
        // WorkOS environment has no such provider, so then none
        providers: Some(dev_providers(workos_fake.as_ref().map(|f| f.connection_oauth()))),
        operator_key_values: DEV_OPERATOR_KEYS.iter().map(|(name, _, key)| (name.to_string(), key.to_string())).collect(),
        connection_secret_values: workos_fake.as_ref().map(|_| vec![(DEV_CONNECTION.into(), "mock-connection-secret".into())]).unwrap_or_default(),
        swap_upstream: None,
        // celld's: a self-hosted deployment links no Telegram (no inbound webhooks)
        connectors: celld.as_ref().map(|_| devstack::celld::connectors()),
        // wrangler's local store under cell/.wrangler/state; on celld, its
        // node's backend: a file of their values, or OpenBao (seam 12)
        secrets: match (&celld, &openbao) {
            (None, _) => devstack::Secrets::Store,
            (Some(_), None) => devstack::Secrets::Vars,
            (Some(_), Some((bao, _))) => devstack::Secrets::OpenBao(bao.target()),
        },
    };
    fleet.configure(&tools, &devstack::cell_dir())?;
    // the cell's token, renewed while the stack runs (each start renews it too)
    let _renewer = openbao.as_ref().map(|(bao, _)| devstack::openbao::Renewer::start(bao.target(), devstack::openbao::RENEW_EVERY));
    let opts = devstack::NodeOptions {
        project: devstack::cell_dir(),
        listener: devstack::hold_port(DEV_PORT)?,
        log_dir: devstack::repo_root().join("target/devstack"),
        // in the terminal's group: Ctrl-C stops it with xtask
        own_group: false,
    };
    let (node, took) = match &celld {
        None => devstack::Node::start(&tools, &opts)?,
        Some(celld) => devstack::celld::start(celld, &opts)?,
    };
    println!("fragment dev: {} (ready in {took:.1?}; Ctrl-C stops it)", node.base);
    match &celld {
        None => println!("  runtime:      wrangler dev (workerd)"),
        Some(c) if c.engine.computers() => println!("  runtime:      celld dev ({}): computers on {}, no cards, no icons drawn (docs/self-host.md)", c.celld.display(), c.engine.value()),
        Some(c) => println!("  runtime:      celld dev ({}): no computers, no cards, no icons drawn (docs/self-host.md)", c.celld.display()),
    }
    println!("  node log:     {}", node.log.display());
    println!("  fragments:    http://<name>.fragment.localhost:{DEV_PORT}/");
    println!("  code.storage: {} (the fake)", fake.url);
    match &real {
        Some(r) => {
            println!("  models:       {} on real models, {}'s (paid by {}'s key); the rest on the Workers AI fake at {}", r.slots.join(", "), r.from.display(), dev_agent::KEY_FILE_ENV, ai.url);
            println!("  computers:    our Hermes image, built from the tree (its first build takes a while)");
        }
        None => match &file {
            Some(f) => println!("  models:       {} on {}'s models (its key: {}); the rest on the Workers AI fake at {}", f.slots.join(", "), f.from.display(), dev_agent::MODEL_KEY_FILE_ENV, ai.url),
            None => println!("  models:       {} (the Workers AI fake: echoes, never a real model; --real-agent for real ones)", ai.url),
        },
    }
    println!("  seats:        {} (the Stripe fake: its Checkout is a Pay button)", stripe.url);
    match &openbao {
        Some((bao, took)) => println!(
            "  secrets:      OpenBao {} at {} on loopback (ready in {took:.1?}; its state {}, its log {})",
            devstack::openbao::OPENBAO_VERSION,
            bao.target().addr,
            bao.layout().dir.display(),
            bao.layout().log().display()
        ),
        None if celld.is_some() => println!("  secrets:      celld's file of their values ({}, FRAGMENT_SECRETS_BACKEND=vars: `celld dev`'s alone)", devstack::celld::secrets_file(&devstack::cell_dir()).display()),
        None => println!("  secrets:      wrangler's local Secrets Store"),
    }

    println!("  sign-in:      http://127.0.0.1:{DEV_PORT}/ via {workos_label}");
    if workos_fake.is_some() {
        println!("  connections:  {DEV_CONNECTION} (the WorkOS fake's stand-in: connects at once, nothing real)");
    }
    println!("  keys:         {}, and your own {DEV_OWN_KEY} (stand-ins: their hosts are .test names)", DEV_OPERATOR_KEYS.map(|(name, _, _)| name).join(", "));
    println!("  try one:      cargo xtask try todo | inbox   (in another terminal)");
    println!("  wipe someone: fragment --host http://127.0.0.1:{DEV_PORT} operator wipe <email> --yes --key-file {}", operator_file.display());
    // Ctrl-C stops the node, and xtask outlives it to remove the containers
    // it left (wrangler's teardown removes its computers, not their
    // sidecars), and notes it: a stop asked for
    let interrupt = devstack::signals::outlive_interrupt()?;
    // SIGTERM or SIGHUP to xtask alone, which the node never hears: it would
    // run on, orphaned, starting Chromes; so all xtask started dies with it
    // (`on_termination`; Ctrl-C, outlived here, still reaches the node
    // itself). A stop asked for, so it exits 0 (`dev_end`)
    let engine = celld.as_ref().map(|c| c.engine.clone());
    devstack::signals::on_termination(move |signal| {
        use std::io::Write;
        // its terminal may be gone (SIGHUP): a print that fails is no reason
        // to skip the sweep
        let mut out = std::io::stdout();
        let _ = writeln!(out, "\nsignal {signal}: dev stopped its node and browsers, and removes its containers");
        let removed = match &engine {
            Some(engine) => engine.remove(&devstack::cell_dir()),
            None => devstack::containers::remove(&devstack::cell_dir()).map(|r| r.containers),
        };
        let _ = match removed {
            Ok(n) => writeln!(out, "removed {n} containers the dev node left"),
            Err(e) => writeln!(out, "could not remove the dev node's containers: {e:#}"),
        };
        std::process::exit(0);
    })?;
    let mut openbao = openbao.map(|(bao, _)| bao);
    // the stack runs until a stop is asked or a process it needs exits:
    // unbounded, as a server's run is
    let bao_exit = loop {
        if node.exited()? {
            break None;
        }
        if let Some(status) = openbao.as_mut().map(devstack::openbao::OpenBao::exited).transpose()?.flatten() {
            break Some(status);
        }
        std::thread::sleep(DEV_WATCH_EVERY);
    };
    // a SIGTERM or SIGHUP: `on_termination`'s thread killed what dev
    // started, and ends the process itself once it has cleaned up, with 0
    if devstack::signals::terminating() {
        // bounded by that thread, which exits the process
        loop {
            std::thread::park();
        }
    }
    let what = node.what();
    let log = node.log.clone();
    let ended = match bao_exit {
        None => DevEnded::Node { what, status: node.wait()? },
        Some(status) => {
            // a Ctrl-C stops OpenBao and the node together; else the node
            // runs on without its secrets, so dev stops it
            if interrupt.heard() {
                node.wait()?;
            } else {
                println!("OpenBao exited ({status}) with no stop asked: dev stops its node");
                // past its stop's time it is killed; the sweep below runs
                // either way
                if let Err(e) = node.stop() {
                    println!("the node did not stop cleanly: {e:#}");
                }
            }
            DevEnded::OpenBao { status }
        }
    };
    let asked = interrupt.settle()?;
    println!("{}", ended.line());
    // the runtime's own containers: wrangler's in Docker, or celld's VMs on
    // its krun engine (a node that stops reaps its own)
    let removed = match &celld {
        Some(c) => c.engine.remove(&devstack::cell_dir())?,
        None => devstack::containers::remove(&devstack::cell_dir())?.containers,
    };
    println!("removed {removed} containers the dev node left");
    let log = match &ended {
        DevEnded::Node { .. } => log,
        DevEnded::OpenBao { .. } => openbao.as_ref().map(|b| b.layout().log()).unwrap_or(log),
    };
    dev_end(asked, &ended, &log)
}

/// How often `xtask dev` looks whether its node or OpenBao has exited.
const DEV_WATCH_EVERY: std::time::Duration = std::time::Duration::from_millis(250);

/// The lines of a log a failed run shows: the reason is near its end.
const DEV_LOG_TAIL_LINES: usize = 30;

/// The bytes of a log's end read for them, at most: a box's node log
/// grows with every request for as long as the node runs.
const DEV_LOG_TAIL_BYTES: u64 = 16 * 1024;

/// What ended a dev stack's run.
#[derive(Debug)]
enum DevEnded {
    /// Its node's process exited.
    Node { what: &'static str, status: std::process::ExitStatus },
    /// Its OpenBao exited, and dev stopped the node.
    OpenBao { status: std::process::ExitStatus },
}

impl DevEnded {
    fn line(&self) -> String {
        match self {
            DevEnded::Node { what, status } => format!("the node ({what}) exited: {status}"),
            DevEnded::OpenBao { status } => format!("OpenBao exited: {status}; the node is stopped"),
        }
    }
}

/// How a dev stack's run ends, once its node has stopped: a stop asked for
/// (Ctrl-C, or a service manager's SIGINT to the whole group) is a clean
/// end; anything else fails, whatever the process's own status, so a
/// supervisor restarts the stack (systemd's `Restart=on-failure`), with
/// the end of `log`, the process's own, which says why.
fn dev_end(asked: bool, ended: &DevEnded, log: &Path) -> Result<()> {
    if asked {
        return Ok(());
    }
    let lines = log_tail(log);
    let log = log.display();
    match ended {
        DevEnded::Node { what, status } => bail!("the node ({what}) exited by itself ({status}), with no stop asked: dev exits non-zero, so its supervisor restarts it. The end of its log, {log}:\n{lines}"),
        DevEnded::OpenBao { status } => bail!("OpenBao exited by itself ({status}), with no stop asked, so dev stopped its node and exits non-zero, so its supervisor restarts it. The end of its log, {log}:\n{lines}"),
    }
}

/// The last `DEV_LOG_TAIL_LINES` lines of a log, from its last
/// `DEV_LOG_TAIL_BYTES` alone, or why it can't be read.
fn log_tail(log: &Path) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let read = || -> std::io::Result<String> {
        let mut f = std::fs::File::open(log)?;
        let len = f.metadata()?.len();
        f.seek(SeekFrom::Start(len.saturating_sub(DEV_LOG_TAIL_BYTES)))?;
        let mut bytes = Vec::new();
        f.take(DEV_LOG_TAIL_BYTES).read_to_end(&mut bytes)?;
        let text = String::from_utf8_lossy(&bytes);
        let mut lines: Vec<&str> = text.lines().collect();
        // a read that starts mid-file starts mid-line: that line goes,
        // unless it is all there is
        if len > DEV_LOG_TAIL_BYTES && lines.len() > 1 {
            lines.remove(0);
        }
        Ok(lines[lines.len().saturating_sub(DEV_LOG_TAIL_LINES)..].join("\n"))
    };
    read().unwrap_or_else(|e| format!("(unread: {e})"))
}

/// The dev stack's OpenBao (docs/self-host.md, seam 12), where the cell's
/// secrets are: on celld, `FRAGMENT_SECRETS_BACKEND` is `openbao` (the
/// default, as on any self-hosted deployment) or `vars` (a file of their
/// values, which only `celld dev` reads); on wrangler, which has a Secrets
/// Store of its own, unset. The pinned OpenBao (or
/// `FRAGMENT_OPENBAO_TARBALL`'s), on loopback at `port`, its audit log on,
/// its state in `target/devstack/openbao-<port>` (cleared by `--clean`,
/// after which every secret is seeded again). With it, how long its start
/// took.
fn dev_openbao(celld: bool, clean: bool, port: u16) -> Result<Option<(devstack::openbao::OpenBao, std::time::Duration)>> {
    let var = std::env::var("FRAGMENT_SECRETS_BACKEND").ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    if !celld {
        if let Some(v) = var {
            bail!("FRAGMENT_SECRETS_BACKEND={v} is celld's: wrangler dev has a Secrets Store of its own (drop it, or add --runtime celld)");
        }
        return Ok(None);
    }
    match var.as_deref().unwrap_or("openbao") {
        "vars" => return Ok(None),
        "openbao" => {}
        other => bail!("FRAGMENT_SECRETS_BACKEND is vars or openbao, not {other:?}"),
    }
    let dir = devstack::repo_root().join(format!("target/devstack/openbao-{port}"));
    if clean && dir.exists() {
        std::fs::remove_dir_all(&dir).with_context(|| format!("clear {}", dir.display()))?;
    }
    let bin = devstack::openbao::locate(&devstack::repo_root().join(devstack::TOOLS_DIR))?;
    let opts = devstack::openbao::Options { dir, port, audit: true };
    Ok(Some(devstack::openbao::OpenBao::start(&bin, opts)?))
}

/// Dev's WorkOS fake on `port` (wrangler's: dev on celld signs in through
/// the identity door, `dev_door`), its users kept in `users_file`, and every
/// subject `project`'s node signs someone in by taken as it is (a node from
/// before the file, or one whose file went): a fake made new each start
/// would give the first email to sign in the subject of whoever had it
/// before.
fn dev_workos_fake(project: &Path, users_file: &Path, port: u16) -> Result<fragment_fakes::workos::WorkOs> {
    let fake = fragment_fakes::workos::WorkOs::start_on(port, DEV_WORKOS_CLIENT, DEV_WORKOS_KEY)?;
    fake.keep_users_in(users_file)?;
    fake.adopt(&devstack::signed_in_subjects(project, &format!("workos:{DEV_WORKOS_CLIENT}"))?)?;
    Ok(fake)
}

/// Dev's sign-in on celld: the identity door on `port`, as a self-hosted
/// box's (docs/self-host.md, seam 4), in front of the OpenID Connect fake
/// on `DEV_OIDC_PORT`, whose form signs in as any email (a person's subject
/// is derived from their email, so each is the same person at every
/// start). The door's own secret is kept in target/devstack, so a sign-in
/// under way when dev restarts still finishes.
struct DevDoor {
    door: fragment_identity_door::Door,
    provider: fragment_fakes::oidc::Oidc,
}

fn dev_door(port: u16) -> Result<DevDoor> {
    use fragment_identity_door::oidc::{Settings, Vars};
    let provider = fragment_fakes::oidc::Oidc::start_on(DEV_OIDC_PORT, DEV_OIDC_CLIENT, DEV_OIDC_SECRET).context("start the OpenID Connect fake")?;
    let secret = devstack::dev_secret("identity-door-secret", || devstack::random_hex(32))?;
    let settings = Settings::parse(Vars { issuer: &provider.url, client_id: DEV_OIDC_CLIENT, ..Vars::default() })?;
    let provider_config = fragment_identity_door::ProviderConfig { settings, client_secret: DEV_OIDC_SECRET.into(), ca_pem: None };
    let client = fragment_identity_door::Client::with_secret(DEV_DOOR_CLIENT, DEV_DOOR_KEY, &[&format!("http://127.0.0.1:{DEV_PORT}/auth/callback")])?;
    let url = format!("http://127.0.0.1:{port}");
    let config = fragment_identity_door::Config::new(std::net::SocketAddr::from(([127, 0, 0, 1], port)), &url, secret.into_bytes(), provider_config, Default::default(), vec![client])?;
    let door = fragment_identity_door::Door::start(config)?;
    Ok(DevDoor { door, provider })
}

/// Dev's provider catalog: its connection (`DEV_CONNECTION`) where its
/// authorization is, at `oauth` (the WorkOS fake's `connection_oauth`), its
/// operator keys (`DEV_OPERATOR_KEYS`) and its own key (`DEV_OWN_KEY`).
fn dev_providers(oauth: Option<serde_json::Value>) -> String {
    let bearer = serde_json::json!([{ "header": "authorization", "format": "Bearer {}" }]);
    let env = |name: &str| format!("{}_API_KEY", name.to_uppercase().replace('-', "_"));
    let notes = ["A stand-in web search.", "A stand-in page reader."];
    // the stand-in's scopes for people, as a real row names its own; its
    // sign-in's (openid) is unnamed, so it is no chip
    let scope_names = serde_json::json!({ "mail.read": "Mail (read)", "files.read": "Files (read)", "mail.send": "Mail (send)" });
    let mut rows: Vec<serde_json::Value> = oauth
        .map(|oauth| {
            serde_json::json!({
                "name": DEV_CONNECTION, "kind": "connection", "hosts": ["sample.test"], "placements": bearer, "env": ["SAMPLE_TOKEN"],
                "connection_oauth": oauth, "note": "A stand-in: nothing real is connected.", "scope_names": scope_names,
            })
        })
        .into_iter()
        .collect();
    for ((name, micros, _), note) in DEV_OPERATOR_KEYS.iter().zip(notes) {
        rows.push(serde_json::json!({ "name": name, "kind": "operator", "hosts": [format!("{name}.test")], "placements": bearer, "env": [env(name)], "price": { "micros": micros, "per": 1 }, "note": note }));
    }
    rows.push(serde_json::json!({ "name": DEV_OWN_KEY, "kind": "own", "hosts": [format!("{DEV_OWN_KEY}.test")], "placements": bearer, "env": [env(DEV_OWN_KEY)], "note": "Your own key for a stand-in mail service." }));
    serde_json::Value::Array(rows).to_string()
}

/// The templates `try` scaffolds.
const TRY_TEMPLATES: [&str; 4] = ["todo", "inbox", "notes", "doc"];

fn try_template(args: &[String]) -> Result<()> {
    let usage = || format!("usage: cargo xtask try <{}> [name]", TRY_TEMPLATES.join("|"));
    let tpl = args.first().ok_or_else(|| anyhow::anyhow!(usage()))?;
    if !TRY_TEMPLATES.contains(&tpl.as_str()) {
        bail!("{}", usage());
    }
    if TcpStream::connect(("127.0.0.1", DEV_PORT)).is_err() {
        bail!("nothing answers on :{DEV_PORT}: start `cargo xtask dev` in another terminal, wait for `ready`, then try again");
    }
    let root = devstack::repo_root();
    run(devstack::outside_cargo("cargo").args(["build", "--quiet", "--manifest-path"]).arg(root.join("Cargo.toml")).args(["-p", "fragment-cli"]))?;
    let cli = root.join("target/debug/fragment");
    let host = format!("http://127.0.0.1:{DEV_PORT}");
    let name = args.get(1).cloned().unwrap_or_else(|| format!("{tpl}-{}", devstack::random_hex(2)));
    let dir = root.join("target/devstack/try");
    std::fs::create_dir_all(&dir)?;
    // your CLI key must be a person's on the dev fleet (phase 4: people sign in)
    let who = Command::new(&cli).args(["whoami"]).env("FRAGMENT_HOST", &host).output()?;
    if !who.status.success() {
        bail!(
            "your CLI key is no one's on the dev stack yet. Once:\n  FRAGMENT_HOST={host} {} login\n(the dev stack signs in through the WorkOS fake: any email)",
            cli.display()
        );
    }
    let out = Command::new(&cli).args(["init", &name, "--template", tpl]).env("FRAGMENT_HOST", &host).current_dir(&dir).output()?;
    let text = String::from_utf8_lossy(&out.stdout);
    print!("{text}");
    eprint!("{}", String::from_utf8_lossy(&out.stderr));
    if !out.status.success() {
        bail!("fragment init failed (a name already taken? pass another: cargo xtask try {tpl} <name>)");
    }
    let line = |prefix: &str| text.lines().find_map(|l| l.strip_prefix(prefix)).map(str::trim).unwrap_or("").to_string();
    let alias = format!("alias fragment='FRAGMENT_HOST={host} {}'", cli.display());
    println!("\nnext:");
    println!("  open it      {}", line("share link:"));
    if tpl == "inbox" {
        let hook = line("webhook URL:");
        println!("  post to it   curl -s -X POST '{hook}' -H 'content-type: application/json' -d '{{\"payload\":{{\"text\":\"hi\"}}}}'");
        println!("  or a page    curl -s -X POST '{hook}' -H 'content-type: application/json' -d '{{\"payload\":{{\"url\":\"https://example.com\"}}}}'");
    }
    println!("  the CLI      {alias}");
    let query = if tpl == "doc" { "notes" } else { "list" };
    println!("               fragment runs {name} | fragment channel {name} | fragment call {name} {query}");
    println!("  change it    edit {}, then: fragment deploy {name} --dir {}", dir.join(&name).display(), dir.join(&name).display());
    Ok(())
}

fn e2e(args: &[String]) -> Result<()> {
    // the hosted lane: a branch deployment, read from its config; it needs
    // the CLI and the suite, and no Worker built here (a dry run, the suite alone)
    if args.iter().any(|a| a == "--hosted") {
        let suite_args = deploy::hosted_e2e_args(args)?;
        match suite_args.iter().any(|a| a == "--dry-run") {
            true => build_suite()?,
            false => build_native()?,
        }
        return run(Command::new(devstack::repo_root().join(E2E_BIN)).args(suite_args));
    }
    // CI's split (ci.yml): `--build-only` builds once, in a job of its own
    // (and the cache is saved after it, so a red run still saves); each
    // shard's runner, given what it built, builds the images its node runs
    // ahead (`--images-only`, from the Actions cache), then `--no-build`
    // runs the shard. Given the run's selection (`selection_only`), the
    // first two build the images that run's node builds; given none, a
    // whole run's
    const STEPS: [&str; 3] = ["--build-only", "--images-only", "--no-build"];
    let steps: Vec<&String> = args.iter().filter(|a| STEPS.contains(&a.as_str())).collect();
    if steps.len() > 1 {
        bail!("{} are steps of one run, one at a time", STEPS.join(", "));
    }
    let step = steps.first().map(|s| s.as_str());
    let suite_args: Vec<&String> = args.iter().filter(|a| !STEPS.contains(&a.as_str())).collect();
    if matches!(step, Some("--build-only" | "--images-only")) && !selection_only(&suite_args) {
        bail!("{} takes a run's selection alone (--only, --except, --shard and their values), the images its node builds", step.unwrap_or_default());
    }
    if step == Some("--images-only") {
        return build_images(&suite_args);
    }
    // the pinned Node and node_modules, before the build; the suite finds
    // them in place
    devstack::Tools::locate()?;
    if step != Some("--no-build") {
        build_e2e(&suite_args)?;
    }
    if step == Some("--build-only") {
        return Ok(());
    }
    run(Command::new(devstack::repo_root().join(E2E_BIN)).args(suite_args))
}

/// The suite alone, for this machine.
fn build_suite() -> Result<()> {
    let manifest = devstack::repo_root().join("Cargo.toml");
    run(devstack::outside_cargo("cargo").args(["build", "--quiet", "--release", "--manifest-path"]).arg(&manifest).args(["-p", "fragment-e2e"]))
}

/// The suite, as `build_e2e` leaves it.
const E2E_BIN: &str = "target/release/fragment-e2e";
/// Whether `args` are a run's selection alone: nothing, or one of `--only`,
/// `--except` or `--shard` with its value (the suite refuses two; its
/// values are the suite's to check, as the run starts).
fn selection_only(args: &[&String]) -> bool {
    match args {
        [] => true,
        [flag, _] => ["--only", "--except", "--shard"].contains(&flag.as_str()),
        _ => false,
    }
}

/// What the e2e runs: the cell, the CLI (the e2e drives it too) and the
/// suite beside it, and the images the node's boot builds, built ahead
/// beside the cell so its build finds every layer cached: those of the
/// container classes the run's node runs, as the suite plans them for the
/// run's `selection` (`--containers`: a run whose sections use no computer
/// builds none).
fn build_e2e(selection: &[&String]) -> Result<()> {
    let t0 = std::time::Instant::now();
    // the suite first, which plans the images, then the CLI beside them
    // (the two cargo builds share one target, so one at a time)
    let built = std::thread::scope(|s| {
        let cell = s.spawn(build::cell);
        let rest = build_suite().and_then(|()| {
            let images = s.spawn(|| build_images(selection));
            build_cli().and(images.join().expect("the images' build does not panic"))
        });
        cell.join().expect("the cell's build does not panic").and(rest)
    });
    println!("built the cell, the CLI, the suite and the images in {:.1?}", t0.elapsed());
    built
}

/// The images the run's node builds as it boots, built ahead: those of the
/// container classes it runs, as the suite (built) plans them for the
/// run's `selection`. None for a run on celld (FRAGMENT_E2E_RUNTIME=celld),
/// which makes no computers here (docs/self-host.md, seam 2).
fn build_images(selection: &[&String]) -> Result<()> {
    if std::env::var("FRAGMENT_E2E_RUNTIME").as_deref() == Ok("celld") {
        return Ok(());
    }
    build::images(&node_classes(selection)?)
}

/// The container classes the run's node runs (`selection`: its `--only`,
/// `--except` or `--shard`), as the suite plans them (`--containers`).
fn node_classes(selection: &[&String]) -> Result<Vec<String>> {
    let suite = devstack::repo_root().join(E2E_BIN);
    let out = Command::new(&suite).args(selection).arg("--containers").output().with_context(|| format!("run {}", suite.display()))?;
    anyhow::ensure!(out.status.success(), "{} --containers: {}{}", suite.display(), String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let classes: Vec<String> = String::from_utf8(out.stdout)?.lines().map(str::to_string).collect();
    println!("the run's node runs {}", if classes.is_empty() { "no container".to_string() } else { classes.join(" and ") });
    Ok(classes)
}

/// The CLI and the suite, for this machine.
fn build_native() -> Result<()> {
    let t0 = std::time::Instant::now();
    build_cli()?;
    build_suite()?;
    println!("built the CLI and the suite in {:.1?}", t0.elapsed());
    Ok(())
}

/// The CLI, for this machine (the e2e drives it).
fn build_cli() -> Result<()> {
    let t0 = std::time::Instant::now();
    let manifest = devstack::repo_root().join("Cargo.toml");
    run(devstack::outside_cargo("cargo").args(["build", "--quiet", "--release", "--manifest-path"]).arg(&manifest).args(["-p", "fragment-cli"]))?;
    println!("built the CLI in {:.1?}", t0.elapsed());
    Ok(())
}

/// A merge conflict's markers (git's diff3 style too), at the start of a
/// line: none may be committed.
fn conflict_marker(line: &str) -> bool {
    ["<<<<<<< ", "||||||| ", ">>>>>>> "].iter().any(|m| line.starts_with(m)) || line == "======="
}

/// Fails on a tracked text file holding conflict markers: a rebase that
/// committed one compiles when it lands in docs or a lockfile.
fn no_conflict_markers(root: &Path) -> Result<()> {
    let out = Command::new("git").args(["ls-files", "-z"]).current_dir(root).output().context("git ls-files")?;
    anyhow::ensure!(out.status.success(), "git ls-files: {}", String::from_utf8_lossy(&out.stderr));
    let mut found = vec![];
    for path in out.stdout.split(|b| *b == 0).filter(|p| !p.is_empty()) {
        let path = String::from_utf8_lossy(path).into_owned();
        // a file that is not text (a font, an image) holds no markers
        let Ok(text) = std::fs::read_to_string(root.join(&path)) else { continue };
        let at = text.lines().enumerate().filter(|(_, l)| conflict_marker(l)).map(|(i, _)| format!("{path}:{}", i + 1));
        found.extend(at);
    }
    anyhow::ensure!(found.is_empty(), "conflict markers are committed:\n{}", found.join("\n"));
    Ok(())
}

/// Every first-party JavaScript file parses, on the pinned Node (fetched
/// into target/tools on first use; no node_modules needed): seconds here,
/// where the e2e would find it most of an hour in (xtask/src/js_syntax.rs).
fn javascript_parses(root: &Path) -> Result<()> {
    let node = devstack::node::locate(&root.join(devstack::TOOLS_DIR))?;
    let started = std::time::Instant::now();
    let files = js_syntax::files(root)?;
    js_syntax::check(&node, &root.join(devstack::CACHE_DIR), root, &files)?;
    println!("JavaScript: {} files parse (node --check on Node v{}, {:.1?})", files.len(), devstack::node::NODE_VERSION, started.elapsed());
    Ok(())
}

/// The shell's JavaScript tests pass (`*.test.mjs`, xtask/src/js_syntax.rs),
/// on the same pinned Node.
fn javascript_tests(root: &Path) -> Result<()> {
    let node = devstack::node::locate(&root.join(devstack::TOOLS_DIR))?;
    let files = js_syntax::files(root)?;
    let tests = js_syntax::tests(&files);
    js_syntax::test(&node, &root.join(devstack::CACHE_DIR), root, &tests)?;
    println!("JavaScript: {} test files pass (node --test on Node v{})", tests.len(), devstack::node::NODE_VERSION);
    Ok(())
}

/// No first-party JavaScript turns a string into markup
/// (xtask/src/html_sinks.rs): text becomes DOM only by the DOM's own
/// constructors, so no file or message can script a fragment's origin.
fn no_html_sinks(root: &Path) -> Result<()> {
    let sources = html_sinks::sources(root)?;
    html_sinks::check(&sources, &html_sinks::ALLOWED)?;
    println!("HTML sinks: none in {} sources ({} allowed, each with why)", sources.len(), html_sinks::ALLOWED.len());
    Ok(())
}

/// No runtime code runs a string as script (xtask/src/eval_sinks.rs): no
/// DevTools evaluate, no page driver's, no `eval`, `Function` or timer of a
/// string, no `import()` of a URL made at run time.
fn no_eval_sinks(root: &Path) -> Result<()> {
    let files = eval_sinks::sources(root)?;
    eval_sinks::check(&files, &eval_sinks::ALLOWED)?;
    println!("eval sinks: none in {} runtime files ({} allowed, each with why)", files.len(), eval_sinks::ALLOWED.len());
    Ok(())
}

/// No page of this repo loads a script, stylesheet or font from another
/// domain (xtask/src/remote_loads.rs): a security hole and a privacy leak.
/// We serve our own, from the release, on the page's own origin.
fn no_remote_loads(root: &Path) -> Result<()> {
    let files = remote_loads::sources(root)?;
    remote_loads::check(&files, &remote_loads::ALLOWED)?;
    println!("remote loads: none in {} pages, stylesheets and scripts ({} allowed, each with why)", files.len(), remote_loads::ALLOWED.len());
    Ok(())
}

/// No crate of the workspace compiles in where its checkout is
/// (xtask/src/built_paths.rs): cargo takes a build kept from another
/// checkout as built, and such a path would still name that one.
fn no_built_paths(root: &Path) -> Result<()> {
    let sources = built_paths::sources(root)?;
    built_paths::check(&sources, built_paths::ALLOWED)?;
    println!("built paths: no checkout's path compiled into {} Rust files (1 allowed, with why)", sources.len());
    Ok(())
}

fn check() -> Result<()> {
    let root = devstack::repo_root();
    no_conflict_markers(&root)?;
    no_html_sinks(&root)?;
    no_eval_sinks(&root)?;
    no_remote_loads(&root)?;
    no_built_paths(&root)?;
    schema_lock::holds(&root)?;
    wire::holds(&root)?;
    let read = |path: &str| std::fs::read_to_string(root.join(path)).with_context(|| format!("read {path}"));
    let copies = ["cli/GUIDE.md", "README.md", "cell/shell/settings.js"].map(|path| read(path).map(|text| (path, text)));
    let copies: Vec<(&str, String)> = copies.into_iter().collect::<Result<_>>()?;
    skill_installs_release(&read("cli/SKILL.md")?, &read(".github/workflows/release.yml")?, &copies)?;
    javascript_parses(&root)?;
    javascript_tests(&root)?;
    run(devstack::outside_cargo("cargo").args(["test", "--workspace", "--all-features"]).current_dir(&root))?;
    run(devstack::outside_cargo("cargo")
        .args(["clippy", "--workspace", "--all-targets", "--all-features", "--", "-D", "warnings"])
        .current_dir(&root))?;
    // the cell's build, then the admin Worker's (cell/src/lib.rs, "Two
    // Workers, one crate"): each its own exports
    for features in [&[][..], &["--features", "admin"]] {
        run(devstack::outside_cargo("cargo")
            .args(["clippy", "--target", "wasm32-unknown-unknown"])
            .args(features)
            .args(["--", "-D", "warnings"])
            .env("CARGO_ENCODED_RUSTFLAGS", build::CELL_TARGET_FLAGS.join("\x1f"))
            .current_dir(Path::new(&devstack::cell_dir())))?;
    }
    Ok(())
}

/// Where the one-line install fetches the CLI from.
const RELEASES: &str = "https://github.com/finitecomputer/fragment/releases/latest/download/";
/// Each target the release builds, and its asset's name: the `uname -s` and
/// `uname -m` of the machines it runs on, which the install command names.
const RELEASE_ASSETS: [(&str, &str); 4] = [
    ("aarch64-apple-darwin", "Darwin-arm64"),
    ("x86_64-apple-darwin", "Darwin-x86_64"),
    ("x86_64-unknown-linux-musl", "Linux-x86_64"),
    ("aarch64-unknown-linux-musl", "Linux-aarch64"),
];

/// cli/SKILL.md (`fragment skill`) is a skill, and its one-line install,
/// which the shell's settings, GUIDE.md, and the README copy, fetches
/// the latest release's `fragment-$(uname -s)-$(uname -m).tar.gz`: the
/// release workflow (`.github/workflows/release.yml`) must build exactly
/// those assets, each a tarball of `fragment` alone. Otherwise a renamed
/// asset or a stale copy breaks the install, and nothing says so until
/// someone runs it.
fn skill_installs_release(skill: &str, workflow: &str, copies: &[(&str, String)]) -> Result<()> {
    anyhow::ensure!(skill.starts_with("---\nname: fragment\ndescription: "), "cli/SKILL.md opens with a skill's name and description");
    let install = skill.lines().map(str::trim).find(|l| l.contains(RELEASES)).context("cli/SKILL.md shows no install command")?;
    let fetched = format!("{RELEASES}fragment-$(uname -s)-$(uname -m).tar.gz | tar -xzf - -C ~/.local/bin");
    anyhow::ensure!(install.ends_with(&fetched), "the install command unpacks {fetched}, not: {install}");
    for (path, text) in copies {
        anyhow::ensure!(text.contains(install), "{path} does not show cli/SKILL.md's install command: {install}");
    }
    let field = |key: &str| workflow.lines().filter_map(|l| l.trim().strip_prefix(key)).collect::<Vec<_>>();
    let built: Vec<(&str, &str)> = field("target: ").into_iter().zip(field("asset: ")).collect();
    anyhow::ensure!(built == RELEASE_ASSETS, "the release builds {built:?}, not the assets the install fetches: {RELEASE_ASSETS:?}");
    let packed = r#"tar -czf "$RUNNER_TEMP/fragment-${{ matrix.asset }}.tar.gz" -C "target/${{ matrix.target }}/release" fragment"#;
    anyhow::ensure!(workflow.contains(packed), "each release asset is a tarball of `fragment` alone: {packed}");
    // called from ci.yml, the release shares its run, and its artifacts
    anyhow::ensure!(workflow.contains("pattern: fragment-*") && !workflow.contains("dist/*"), "the release downloads and attaches its own assets alone");
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("build") => build_cmd(&args[1..]),
        Some("dev") => dev(&args[1..]),
        Some("try") => try_template(&args[1..]),
        Some("e2e") => e2e(&args[1..]),
        Some("check") => check(),
        Some("audit") => audit::run(&args[1..]),
        Some("schema-lock") => schema_lock::write(&devstack::repo_root()),
        Some("wire") => wire::write(&devstack::repo_root()),
        Some("skills-catalog") => skills_catalog::run(&args[1..]),
        Some("secret") => secret::secret(&args[1..]),
        Some("deploy") => deploy::deploy(&args[1..]),
        Some("teardown") => deploy::teardown(&args[1..]),
        Some("stripe") => deploy::stripe(&args[1..]),
        Some("image") => image::image(&args[1..]),
        Some("cli-release") => cli_release::run(&args[1..]),
        _ => bail!("usage: cargo xtask build [--dev] | dev [--clean] | try <template> [name] | e2e [--build-only | --no-build] [--only | --except <section>[,...] | --shard <k>/<n>] [--rehearse] | e2e --hosted --config <file> --branch <name> [--dry-run | --sweep] | check | audit | schema-lock | wire | skills-catalog | secret set <name> | gen <name> | list --config <file> | deploy --config <file> [--branch <name>] [--pinned-only] [--no-build] | image push <image> | copy <image> | disk <reference> --from <reference> --repository <name> --tag <tag> [--summary <file>] | teardown --config <file> --branch <name>"),
    }
}

#[cfg(test)]
mod tests {
    /// Goal: a dev stack's run ends cleanly only on a stop asked for; a node
    /// or OpenBao that exits by itself fails it, whatever its status (a
    /// celld node that fences exits 3; one sent SIGTERM by someone else
    /// exits 0), and says what ended, how, and where its log is. Valid:
    /// asked, either way. Invalid: unasked, each kind and status.
    #[test]
    fn a_dev_run_ends_cleanly_only_on_a_stop_asked_for() {
        use std::os::unix::process::ExitStatusExt;
        use super::{dev_end, DevEnded};
        let exit = |code: i32| std::process::ExitStatus::from_raw(code << 8);
        let killed = std::process::ExitStatus::from_raw(9);
        // a long-running node's log: far more than the end that is read
        let dir = fragment_devstack::repo_root().join(format!("target/tmp/dev-end-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a directory for the log");
        let log = dir.join("node.log");
        let mut text: String = (0..20_000).map(|i| format!("request {i}: 200\n")).collect();
        text.push_str("SELF-FENCE: node lease not renewed within TTL\n");
        std::fs::write(&log, &text).expect("write the log");
        let missing = dir.join("gone.log");
        for status in [exit(0), exit(3), killed] {
            assert!(dev_end(true, &DevEnded::Node { what: "celld dev", status }, &log).is_ok(), "asked, {status}");
            assert!(dev_end(true, &DevEnded::OpenBao { status }, &log).is_ok(), "asked, OpenBao {status}");
            let e = dev_end(false, &DevEnded::Node { what: "celld dev", status }, &log).expect_err("unasked fails").to_string();
            assert!(e.contains("the node (celld dev) exited by itself") && e.contains(&status.to_string()), "{e}");
            assert!(e.contains(&log.display().to_string()) && e.ends_with("SELF-FENCE: node lease not renewed within TTL"), "names its log and ends with its end: {e}");
            assert!(e.contains("request 19999: 200") && !e.contains("request 19900: 200"), "its last lines alone: {e}");
            let e = dev_end(false, &DevEnded::OpenBao { status }, &log).expect_err("unasked fails").to_string();
            assert!(e.contains("OpenBao exited by itself") && e.contains("dev stopped its node"), "{e}");
            let e = dev_end(false, &DevEnded::Node { what: "celld dev", status }, &missing).expect_err("unasked fails").to_string();
            assert!(e.contains("(unread: "), "a log that can't be read still fails the run, saying so: {e}");
        }
        std::fs::remove_dir_all(&dir).expect("remove the log");
    }

    /// Goal: a log's end is read from its last bytes alone, whole lines
    /// only, however long the log; a short log is read whole.
    #[test]
    fn a_log_tail_reads_only_the_end() {
        let dir = fragment_devstack::repo_root().join(format!("target/tmp/log-tail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a directory for the logs");
        let long = dir.join("long.log");
        let text: String = (0..100_000).map(|i| format!("line {i}\n")).collect();
        std::fs::write(&long, &text).expect("write the long log");
        let tail = super::log_tail(&long);
        let lines: Vec<&str> = tail.lines().collect();
        assert_eq!(lines.len(), super::DEV_LOG_TAIL_LINES);
        assert_eq!(lines.last(), Some(&"line 99999"));
        assert_eq!(lines.first(), Some(&format!("line {}", 100_000 - super::DEV_LOG_TAIL_LINES).as_str()));
        let one = dir.join("one.log");
        std::fs::write(&one, "x".repeat(40_000)).expect("write a log of one long line");
        assert_eq!(super::log_tail(&one).len(), super::DEV_LOG_TAIL_BYTES as usize, "a single long line keeps its end");
        let short = dir.join("short.log");
        std::fs::write(&short, "one\ntwo\n").expect("write the short log");
        assert_eq!(super::log_tail(&short), "one\ntwo");
        std::fs::remove_dir_all(&dir).expect("remove the logs");
    }

    /// `cargo xtask dev`'s flags: each alone and together; an unknown one,
    /// `--models` without its config, and `--models` without `--real-agent`
    /// are refused before anything builds.
    #[test]
    fn dev_takes_its_flags_and_refuses_others() {
        let args = |a: &[&str]| super::dev_args(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        let none = args(&[]).unwrap();
        assert!(!none.clean && !none.real_agent && none.models.is_none());
        let all = args(&["--real-agent", "--clean", "--models", "preview.jsonc"]).unwrap();
        assert!(all.clean && all.real_agent && all.models.as_deref() == Some(std::path::Path::new("preview.jsonc")));
        for bad in [&["--hermes"][..], &["--real-agent", "--models"], &["--models", "preview.jsonc"]] {
            assert!(args(bad).is_err(), "{bad:?}");
        }
    }

    /// A plain dev stack's models are the cell's defaults, and it
    /// transcribes on the fake's Whisper, named by its own config.
    #[test]
    fn a_plain_dev_stack_transcribes_on_the_fake() {
        let text = super::dev_models().unwrap();
        let m = fragment_core::models::Models::parse(Some(&text), &fragment_core::price::PriceBook::defaults(), true).unwrap();
        let t = m.transcription.clone().expect("a slot");
        assert_eq!((t.upstream.model(), t.price), (fragment_fakes::workers_ai::TRANSCRIBE_MODEL, fragment_core::transcribe::Price::Neurons { milli_a_minute: 46_630 }));
        assert_eq!(fragment_core::models::Models { transcription: None, ..m }, fragment_core::models::Models::defaults(), "the cell's defaults otherwise");
    }

    /// Dev's connection is one a deployment's catalog takes as it is.
    #[test]
    fn dev_providers_is_a_valid_catalog() {
        let access = serde_json::json!({ "read": { "scopes": ["mail.read", "openid"] }, "write": { "scopes": ["mail.read", "mail.send", "openid"] } });
        let oauth = serde_json::json!({ "authorize": "http://127.0.0.1:8794/test-oauth/authorize", "exchange": "http://127.0.0.1:8794/test-oauth/token", "client_id": "mock-connection-client", "access": access, "revoke": "http://127.0.0.1:8794/test-oauth/revoke" });
        let rows: Vec<fragment_core::catalog::Provider> = serde_json::from_str(&super::dev_providers(Some(oauth))).expect("rows");
        let catalog = fragment_core::catalog::Catalog::of(rows).expect("dev's catalog");
        assert!(catalog.get(super::DEV_CONNECTION).is_some_and(|p| p.connection_oauth.is_some()));
        // its scopes are named as a real row's are, but for its sign-in's
        // (openid), so settings shows its chips locally (FIN-509)
        let named: Vec<&str> = catalog.get(super::DEV_CONNECTION).map(|p| p.scope_names.keys().map(String::as_str).collect()).unwrap_or_default();
        let shown: Vec<&str> = fragment_fakes::workos::CONNECTION_WRITE_SCOPES.into_iter().filter(|s| *s != "openid").collect();
        assert_eq!(named.len(), shown.len(), "{named:?}");
        assert!(shown.iter().all(|s| named.contains(s)), "{named:?}");
        for (name, micros, _) in super::DEV_OPERATOR_KEYS {
            assert!(catalog.get(name).is_some_and(|p| p.kind == fragment_core::catalog::Kind::Operator && p.price.is_some_and(|pr| pr.micros == micros)), "{name}");
        }
        assert!(catalog.get(super::DEV_OWN_KEY).is_some_and(|p| p.kind == fragment_core::catalog::Kind::Own));
        // with a real WorkOS environment: its keys, and no connection
        let rows: Vec<fragment_core::catalog::Provider> = serde_json::from_str(&super::dev_providers(None)).expect("rows");
        let catalog = fragment_core::catalog::Catalog::of(rows).expect("dev's catalog, no WorkOS fake");
        assert!(catalog.get(super::DEV_CONNECTION).is_none() && catalog.providers().len() == super::DEV_OPERATOR_KEYS.len() + 1);
    }

    /// Git's markers, the diff3 base's included, are caught at a line's
    /// start; text that only mentions one, or a longer rule, is not.
    #[test]
    fn conflict_markers_are_caught_at_a_line_start() {
        for line in ["<<<<<<< HEAD", "||||||| parent of e8dd007 (e2e: …)", "=======", ">>>>>>> e8dd007 (e2e: …)"] {
            assert!(super::conflict_marker(line), "{line}");
        }
        for line in ["  <<<<<<< indented", "a ======= b", "========", "the `<<<<<<< ` marker", ">>>>>>>"] {
            assert!(!super::conflict_marker(line), "{line}");
        }
    }

    /// The repo's own skill, release workflow, and copies agree; a renamed
    /// asset, a stale copy, or a skill without its frontmatter does not.
    #[test]
    fn the_install_fetches_what_the_release_builds() {
        let read = |path: &str| std::fs::read_to_string(super::devstack::repo_root().join(path)).unwrap();
        let (skill, workflow) = (read("cli/SKILL.md"), read(".github/workflows/release.yml"));
        let copies = [("README.md", read("README.md"))];
        assert!(super::skill_installs_release(&skill, &workflow, &copies).is_ok());
        assert!(super::skill_installs_release(&skill, &workflow.replace("asset: Darwin-arm64", "asset: Darwin-aarch64"), &copies).is_err());
        assert!(super::skill_installs_release(&skill, &workflow, &[("README.md", read("README.md").replace("uname -m", "arch"))]).is_err());
        assert!(super::skill_installs_release(&skill.replacen("name: fragment", "title: fragment", 1), &workflow, &copies).is_err());
        assert!(super::skill_installs_release(&skill, &workflow.replace("pattern: fragment-*", "pattern: '*'"), &copies).is_err());
    }

    /// Goal: `--build-only` takes a run's selection, which picks the
    /// images it builds ahead (so a build for `--no-build --only
    /// simplex-door` builds the door's too), and nothing else it would
    /// ignore. Valid: none (CI's), `--only`, `--except` or `--shard` with
    /// its value. Invalid: a flag with no value, two of them (the suite
    /// refuses that run), any other argument.
    #[test]
    fn a_build_alone_takes_a_runs_selection_alone() {
        let selection = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            super::selection_only(&args.iter().collect::<Vec<_>>())
        };
        for valid in [&[][..], &["--only", "simplex-door"], &["--except", "computers"], &["--shard", "1/5"]] {
            assert!(selection(valid), "{valid:?}");
        }
        for invalid in [&["--only"][..], &["--rehearse"], &["--only", "auth", "--rehearse"], &["--only", "simplex-door", "--except", "computers"], &["simplex-door"], &["--hosted", "x"]] {
            assert!(!selection(invalid), "{invalid:?}");
        }
    }

    #[test]
    fn a_failed_command_never_shows_its_environment() {
        let mut cmd = std::process::Command::new("wrangler");
        cmd.args(["dev", "--port", "8790"]).env("FRAGMENT_KEYS_HOST_SECRET", "not-a-real-secret");
        assert_eq!(super::shown(&cmd), "wrangler dev --port 8790");
    }
}
