//! `cargo xtask <command>`: the repo's tooling, in Rust.
//!
//!   build [--dev]    build cell/ for wasm32 (worker-build 0.8.5: build.rs);
//!                    --dev is `dev`'s build (cell/wrangler.jsonc's rebuild):
//!                    no fat LTO and no wasm-opt, so a change to a file of the
//!                    release rebuilds in seconds; deploys and the e2e refuse it
//!   dev [--clean] [--real-agent [--models <config>]] [--runtime wrangler|celld]
//!       [--codestore fake|macrofiche|external]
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
//!                    --codestore macrofiche keeps git in macrofiche
//!                    (MACROFICHE_BIN) on :8792, its state under
//!                    target/devstack/macrofiche; external, in a store
//!                    already running (CODESTORAGE_API_URL, CODESTORAGE_ORG,
//!                    CODESTORAGE_PRIVATE_KEY_FILE): docs/self-host.md, seam 5
//!   box pack --celld <path> --computer-image <ref@sha256:…|celld-image:…>
//!       --door-image <ref@sha256:…|celld-image:…>
//!       [--cli <version>] [--out <dir>] [--version <id>]
//!                    a self-hosted box's release from this checkout: its
//!                    directory and tarball under target/box (the release
//!                    cell, fragment-box, the celld named, esbuild and
//!                    OpenBao, the agents' and the doors' images by their pinned names, and
//!                    the CLI release its people install, finite.chat's
//!                    unless named),
//!                    which a box runs with no cargo or checkout
//!                    (xtask/src/box_pack.rs; docs/self-host.md, "The box")
//!   try <template> [name]
//!                    on the running dev stack: a fragment from a template
//!                    (todo, inbox, notes), scaffolded under target/devstack/try
//!                    so nothing lands in the repo; prints what to open and paste
//!   preview         deploy or reuse a branch preview (preview --help)
//!   scenario        run a Calendar scenario (scenario --help)
//!   e2e [args...]    build, then run crates/e2e (args pass through: --only <section>[,...],
//!                    --except <section>[,...], or --shard <k>/<n> (the table's, as CI
//!                    splits it); --rehearse keeps the hosted lane's rules on the
//!                    local node). The build builds the computer images ahead of
//!                    the node beside the Rust. --build-only builds and runs
//!                    nothing; --no-build runs what a build left. CI builds in two
//!                    jobs: the cell (`xtask build`) and --suite-only (the CLI, the
//!                    suite and the images, no cell)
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
//!   audit            every Cargo.lock, package-lock.json and pnpm-lock.yaml
//!                    against the advisory databases: cargo-deny (RustSec)
//!                    with each workspace's deny.toml, npm audit on the
//!                    pinned Node and pnpm audit on the pinned pnpm,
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
//!   image disk <reference> [--platform linux/amd64|linux/arm64]
//!                    an image's share of a fresh computer's disk, refused past
//!                    IMAGE_DISK_MAX (xtask/src/image/disk.rs; images/'s
//!                    Docker lane runs it on the Hermes image, for each
//!                    platform it builds). Cloudflare's linux/amd64 unless named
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
mod box_pack;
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
mod modules;
mod prepare;
mod remote_loads;
mod retire;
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
/// Optional file holding a real Firecrawl API key for local dev / `--real-agent`
/// runs (read from a file, like `FRAGMENT_DEV_MODEL_KEY_FILE`, never a CLI arg).
const DEV_FIRECRAWL_KEY_FILE_ENV: &str = "FRAGMENT_DEV_FIRECRAWL_KEY_FILE";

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

/// A plain dev stack's models: the cell's defaults, every route on the
/// Workers AI fake, and its transcriptions on the fake's Whisper (the model
/// preview's config names, at its price), as a deploy reads them.
fn dev_models() -> Result<String> {
    let whisper = serde_json::json!({ "provider": "workers_ai", "model": fragment_fakes::workers_ai::TRANSCRIBE_MODEL, "price": { "neurons_a_minute": 46.63 } });
    let models = serde_json::Value::Object([(fragment_core::transcribe::TRANSCRIPTION.to_string(), whisper)].into_iter().collect());
    let (cell, _) = deploy::models_cell(&models, true)?;
    Ok(cell.to_string())
}

/// What `cargo xtask dev` is asked for: `--clean`, `--real-agent`, and
/// `--models <config>` with it; `--runtime celld` (docs/self-host.md, seam
/// 1); `--codestore` (seam 5); `--sharing members`, a private home's
/// (`FRAGMENT_SHARING`).
struct DevArgs {
    clean: bool,
    real_agent: bool,
    models: Option<std::path::PathBuf>,
    celld: bool,
    codestore: devstack::codestore::Kind,
    shareable: fragment_core::permit::Shareable,
}

fn dev_args(args: &[String]) -> Result<DevArgs> {
    let mut out = DevArgs { clean: false, real_agent: false, models: None, celld: false, codestore: devstack::codestore::Kind::Fake, shareable: fragment_core::permit::Shareable::AsSet };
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
            "--codestore" => out.codestore = devstack::codestore::Kind::parse(it.next().map(String::as_str).unwrap_or_default())?,
            "--sharing" => {
                out.shareable = match it.next() {
                    Some(v) if !v.trim().is_empty() => fragment_core::permit::Shareable::parse(Some(v)).map_err(|e| anyhow::anyhow!("--sharing: {e}"))?,
                    _ => bail!("--sharing names how far its fragments are shared: members"),
                }
            }
            other => bail!("dev takes --clean, --real-agent, --models <config>, --runtime <wrangler|celld>, --codestore <fake|macrofiche|external> and --sharing members, not {other:?}"),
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
    let macrofiche_dir = devstack::repo_root().join("target/devstack/macrofiche");
    let workos_users = devstack::repo_root().join("target/devstack/workos.json");
    if clean {
        // the fake's and dev's own macrofiche's repos, never an external
        // store's, wherever it keeps them
        if args.codestore.cleared_by_clean() {
            let _ = std::fs::remove_file(&state);
            if macrofiche_dir.exists() {
                std::fs::remove_dir_all(&macrofiche_dir).with_context(|| format!("clear {}", macrofiche_dir.display()))?;
            }
        }
        let _ = std::fs::remove_file(&workos_users);
        // the node's state too, before the fleet seeds its local store again
        devstack::clear_state(&devstack::cell_dir())?;
    }
    let store = dev_codestore(args.codestore)?;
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
    let firecrawl_key = match std::env::var_os(DEV_FIRECRAWL_KEY_FILE_ENV) {
        Some(path) => {
            let text = std::fs::read_to_string(&path).with_context(|| format!("reading {} ({DEV_FIRECRAWL_KEY_FILE_ENV})", Path::new(&path).display()))?;
            let key = text.trim().to_string();
            if key.is_empty() {
                bail!("{DEV_FIRECRAWL_KEY_FILE_ENV} points to an empty file");
            }
            Some(key)
        }
        None => None,
    };
    let mut operator_key_values: Vec<(String, String)> = DEV_OPERATOR_KEYS.iter().map(|(name, _, key)| (name.to_string(), key.to_string())).collect();
    if let Some(key) = firecrawl_key.clone() {
        operator_key_values.push(("firecrawl".to_string(), key));
    }
    let fleet = devstack::Fleet {
        host_secret: devstack::dev_secret("host-secret", || devstack::random_hex(32))?,
        codestorage_org: store.org.clone(),
        codestorage_key_pem: store.key_pem.clone(),
        codestorage_url: store.url.clone(),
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
        // the hosted platform's fee and margin, as a deployment charges
        prices: fragment_core::price::Prices::Marked,
        // as each owner sets it, or (`--sharing members`) nothing beyond
        // its members, as a private home shares
        shareable: args.shareable,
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
        private_homes: None,
        // the CLI's host: sign-in and approvals happen where it points
        platform_url: format!("http://127.0.0.1:{DEV_PORT}"),
        inbox_url: None,
        embedded_by: None,
        home_of: None,
        // dev's one release, the cell's `dev`
        deploy_id: None,
        // the CLI release finite.chat names, for its `/cli/` install; none
        // offline, and that install answers 404
        cli_version: crate::cli_release::shipped().inspect_err(|e| println!("dev names no CLI release: {e:#}")).ok(),
        operators: Some(fragment_core::npub::encode(operator.pubkey_hex())),
        allowed_emails: None,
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
        door_image: None,
        computer_snapshots: false,
        computers: true,
        // a door's image is built only for a stack that runs them (the e2e's door lane)
        doors: false,
        computer_internet: true,
        door_internet: true,
        // workerd's sidecar's address for the platform's names; celld's
        // engine answers each name itself
        computer_pin: celld.is_none().then(|| devstack::containers::WORKERD_PIN.into()),
        computer_unsaved_max_ms: None,
        computer_disks: None,
        // with the WorkOS fake (dev's default), its stand-in provider; a real
        // WorkOS environment has no such provider, so then none
        providers: Some(dev_providers(workos_fake.as_ref().map(|f| f.connection_oauth()), firecrawl_key.is_some())),
        operator_key_values,
        connection_secret_values: workos_fake.as_ref().map(|_| vec![(DEV_CONNECTION.into(), "mock-connection-secret".into())]).unwrap_or_default(),
        connection_tokens: None,
        swap_upstream: None,
        // celld's: a self-hosted deployment's messengers as a box names
        // none, so no Telegram (no inbound webhooks)
        connectors: match &celld {
            Some(_) => Some(devstack::celld::connectors(&devstack::celld::messengers(None, false)?)),
            None => None,
        },
        // wrangler's local store under cell/.wrangler/state; on celld, its
        // node's backend: a file of their values, or OpenBao (seam 12)
        secrets: match (&celld, &openbao) {
            (None, _) => devstack::Secrets::Store,
            (Some(_), None) => devstack::Secrets::Vars,
            (Some(_), Some((bao, _))) => devstack::Secrets::OpenBao(bao.target()),
        },
    };
    fleet.configure(Some(&tools), &devstack::cell_dir())?;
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
    if args.shareable == fragment_core::permit::Shareable::MembersOnly {
        println!("  sharing:      nothing beyond members, as a private home's (FRAGMENT_SHARING=members)");
    }
    println!("  fragments:    http://<name>.fragment.localhost:{DEV_PORT}/");
    println!("  code.storage: {}", store.said);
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
    // models read from a file that names no transcription slot transcribe nothing
    let models = real.as_ref().map(|r| &r.models).or(file.as_ref().map(|f| &f.models));
    if models.is_some_and(|m| serde_json::from_str::<serde_json::Value>(m).ok().and_then(|v| v.get(fragment_core::transcribe::TRANSCRIPTION).cloned()).is_none()) {
        println!("  transcription: none (its models name no `transcription` slot: a voice memo's transcription answers 404)");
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
    if firecrawl_key.is_some() {
        println!("  firecrawl:    api.firecrawl.dev (operator key from {DEV_FIRECRAWL_KEY_FILE_ENV})");
    }
    println!("  try one:      cargo xtask try todo | inbox   (in another terminal)");
    println!("  wipe someone: fragment --host http://127.0.0.1:{DEV_PORT} operator wipe <email> --yes --key-file {}", operator_file.display());
    // Ctrl-C stops the node, and xtask outlives it to remove the containers
    // it left (wrangler's teardown removes its computers, not their
    // sidecars), and notes it: a stop asked for
    let interrupt = devstack::signals::outlive_interrupt()?;
    // SIGTERM or SIGHUP to xtask alone, which the node never hears: it would
    // run on, orphaned, starting Chromes; so all xtask started dies with it
    // (`on_termination`; Ctrl-C, outlived here, still reaches the node
    // itself). A stop asked for, so it exits 0 (devstack's watch.rs)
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
    // until a stop is asked for, or the node or OpenBao ends by itself,
    // which fails the run, so a supervisor starts it again (watch.rs)
    let end = devstack::watch::until_end(node, openbao.as_mut(), interrupt)?;
    println!("{}", end.line());
    // dev's own macrofiche, stopped with the stack (a box's own store,
    // `external`, is its own service)
    if let Some(mut m) = store.macrofiche {
        match m.stop() {
            Ok(()) => println!("stopped macrofiche"),
            Err(e) => println!("macrofiche: {e:#}"),
        }
    }
    // the runtime's own containers: wrangler's in Docker, or celld's VMs on
    // its krun engine (a node that stops reaps its own)
    let removed = match &celld {
        Some(c) => c.engine.remove(&devstack::cell_dir())?,
        None => devstack::containers::remove(&devstack::cell_dir())?.containers,
    };
    println!("removed {removed} containers the dev node left");
    end.result()
}

/// The dev stack's code store (docs/self-host.md, seam 5), started or
/// found: the fake on :8792 with its state in target/devstack (the
/// default), macrofiche on :8792 with its state in
/// target/devstack/macrofiche, or a store already running. A cell
/// remembers each fragment's repo, so switching stores takes `--clean`
/// (or carrying the repos across).
struct DevStore {
    url: String,
    org: String,
    key_pem: String,
    /// What the banner says it is.
    said: String,
    /// Held while the stack runs (each stops when dropped).
    _fake: Option<fragment_fakes::codestorage::CodeStorage>,
    macrofiche: Option<devstack::codestore::Macrofiche>,
}

fn dev_codestore(kind: devstack::codestore::Kind) -> Result<DevStore> {
    use devstack::codestore::{ExternalStore, Kind, Macrofiche, MacroficheOptions};
    let root = devstack::repo_root();
    match kind {
        Kind::Fake => {
            let key = devstack::dev_secret("codestorage-org-key.pem", fragment_fakes::codestorage::generate_org_key_pem)?;
            let fake = fragment_fakes::codestorage::CodeStorage::start(fragment_fakes::codestorage::Options {
                org: DEV_ORG.into(),
                org_key_pem: Some(key.clone()),
                state_file: Some(root.join("target/devstack/codestorage.json")),
                port: DEV_CODESTORAGE_PORT,
                ..Default::default()
            })?;
            let said = format!("{} (the fake)", fake.url);
            Ok(DevStore { url: fake.url.clone(), org: DEV_ORG.into(), key_pem: key, said, _fake: Some(fake), macrofiche: None })
        }
        Kind::Macrofiche => {
            let bin = devstack::codestore::macrofiche_bin()?;
            let key = devstack::dev_secret("codestorage-org-key.pem", fragment_fakes::codestorage::generate_org_key_pem)?;
            let opts = MacroficheOptions {
                dir: root.join("target/devstack/macrofiche"),
                port: DEV_CODESTORAGE_PORT,
                org: DEV_ORG.into(),
                key_pem: key.clone(),
                log_dir: root.join("target/devstack"),
            };
            let (m, took) = Macrofiche::start(&bin, &opts)?;
            let said = format!("{} (macrofiche {}, ready in {took:.1?}; its state {}, its log {})", m.url, bin.display(), opts.state().display(), m.log.display());
            Ok(DevStore { url: m.url.clone(), org: DEV_ORG.into(), key_pem: key, said, _fake: None, macrofiche: Some(m) })
        }
        Kind::External => {
            let x = ExternalStore::from_env()?;
            let said = format!("{} (a store already running, org {})", x.url, x.org);
            Ok(DevStore { url: x.url, org: x.org, key_pem: x.key_pem, said, _fake: None, macrofiche: None })
        }
    }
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
/// operator keys (`DEV_OPERATOR_KEYS`), optional real `firecrawl` row when
/// `FRAGMENT_DEV_FIRECRAWL_KEY_FILE` is set, and its own key (`DEV_OWN_KEY`).
fn dev_providers(oauth: Option<serde_json::Value>, firecrawl: bool) -> String {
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
    if firecrawl {
        rows.push(serde_json::json!({
            "name": "firecrawl",
            "kind": "operator",
            "hosts": ["api.firecrawl.dev"],
            "placements": bearer,
            "env": ["FIRECRAWL_API_KEY"],
            "deny": [
                "* /*/team/**", "GET /*/crawl/active", "GET /*/crawl/ongoing",
                "GET /v2/agent", "GET /v2/interact", "GET /v2/browser",
                "GET /v2/monitor", "* /*/slack/**"
            ]
        }));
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
    // CI's split (ci.yml): the cell is built once, in a job of its own
    // (`cargo xtask build`), and all else, `--suite-only`, in another
    // beside it (their caches are saved after them, so a red run still
    // saves); each shard's runner, given what both built, builds the images
    // its node runs ahead (`--images-only`, from the layers it kept), then
    // `--no-build` runs the shard. `--build-only` is the two builds at once,
    // for one machine. Given the run's selection (`selection_only`), the
    // steps that build images build those that run's node builds; given
    // none, a whole run's
    const STEPS: [&str; 4] = ["--build-only", "--suite-only", "--images-only", "--no-build"];
    let steps: Vec<&String> = args.iter().filter(|a| STEPS.contains(&a.as_str())).collect();
    if steps.len() > 1 {
        bail!("{} are steps of one run, one at a time", STEPS.join(", "));
    }
    let step = steps.first().map(|s| s.as_str());
    let suite_args: Vec<&String> = args.iter().filter(|a| !STEPS.contains(&a.as_str())).collect();
    if matches!(step, Some("--build-only" | "--suite-only" | "--images-only")) && !selection_only(&suite_args) {
        bail!("{} takes a run's selection alone (--only, --except, --shard and their values), the images its node builds", step.unwrap_or_default());
    }
    if step == Some("--images-only") {
        return build_images(&suite_args);
    }
    // the pinned Node and node_modules, before the build; the suite finds
    // them in place
    devstack::Tools::locate()?;
    if step == Some("--suite-only") {
        return build_beside_cell(&suite_args);
    }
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

/// What the e2e runs: the cell, and beside it all else
/// (`build_beside_cell`).
fn build_e2e(selection: &[&String]) -> Result<()> {
    let t0 = std::time::Instant::now();
    let built = std::thread::scope(|s| {
        let cell = s.spawn(build::cell);
        let rest = build_beside_cell(selection);
        cell.join().expect("the cell's build does not panic").and(rest)
    });
    println!("built the cell, the CLI, the suite and the images in {:.1?}", t0.elapsed());
    built
}

/// What the e2e runs beside the cell: the CLI (the e2e drives it too), the
/// suite, and the images the node's boot builds, built ahead so its build
/// finds every layer cached: those of the container classes the run's node
/// runs, as the suite plans them for the run's `selection` (`--containers`:
/// a run whose sections use no computer builds none).
fn build_beside_cell(selection: &[&String]) -> Result<()> {
    // the suite first, which plans the images, then the CLI beside them
    // (the two cargo builds share one target, so one at a time)
    build_suite()?;
    std::thread::scope(|s| {
        let images = s.spawn(|| build_images(selection));
        let cli = build_cli();
        cli.and(images.join().expect("the images' build does not panic"))
    })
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

/// The shell's TypeScript type-checks (cell/shell/tsconfig.json, its
/// `*.ts`: strict), with `tsc` as package.json pins it, on the pinned Node
/// and the node_modules the pinned pnpm installs. esbuild only strips
/// types as it bundles (crates/templates/bundle.rs): this is where they
/// are held.
fn typescript_checks(root: &Path) -> Result<()> {
    let tools = root.join(devstack::TOOLS_DIR);
    let cache = root.join(devstack::CACHE_DIR);
    let node = devstack::node::locate(&tools)?;
    devstack::pnpm::ensure_modules(&node, root, &tools, &cache)?;
    let started = std::time::Instant::now();
    run(node.script(&root.join("node_modules/typescript/bin/tsc"), &cache)?.args(["--project", "cell/shell"]).current_dir(root))?;
    println!("TypeScript: cell/shell type-checks (tsc, {:.1?})", started.elapsed());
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

/// One of check's parts: its name, and what runs it from the repo's root.
type CheckPart = (&'static str, fn(&Path) -> Result<()>);

/// `cargo xtask check`'s parts, in the order it runs them: none needs what
/// another leaves, so CI gives each its own runner or shares one between
/// short ones (ci.yml's `check-part`, which a test below holds to this
/// list), and `--only` runs those named.
const CHECKS: [CheckPart; 5] = [("source", check_source), ("tests", check_tests), ("clippy", check_clippy), ("engine", check_engine), ("cell", check_cell)];

/// The parts `args` ask for: every one, or `--only <part>[,...]`'s. A part
/// there is none of, or one named twice, is refused before anything runs.
fn check_parts(args: &[String]) -> Result<Vec<CheckPart>> {
    let names = || CHECKS.map(|(name, _)| name).join(", ");
    let only: Vec<&str> = match args {
        [] => return Ok(CHECKS.to_vec()),
        [flag, parts] if flag == "--only" => parts.split(',').collect(),
        _ => bail!("usage: cargo xtask check [--only <part>[,...]], of {}", names()),
    };
    for (at, part) in only.iter().enumerate() {
        anyhow::ensure!(CHECKS.iter().any(|(name, _)| name == part), "check has no part {part:?}: it has {}", names());
        anyhow::ensure!(!only[..at].contains(part), "{part} is named twice");
    }
    Ok(CHECKS.into_iter().filter(|(name, _)| only.contains(name)).collect())
}

fn check(args: &[String]) -> Result<()> {
    let root = devstack::repo_root();
    for (name, part) in check_parts(args)? {
        let started = std::time::Instant::now();
        part(&root).with_context(|| format!("check's {name}"))?;
        println!("check: {name} passes ({:.1?})", started.elapsed());
    }
    // last, so its warnings are the last lines a reader sees; never fails
    retire::warn(&root);
    Ok(())
}

/// What the tree's files say, read and never compiled: the source guards,
/// the locks, and the JavaScript's syntax, tests and types.
fn check_source(root: &Path) -> Result<()> {
    no_conflict_markers(root)?;
    no_html_sinks(root)?;
    no_eval_sinks(root)?;
    no_remote_loads(root)?;
    no_built_paths(root)?;
    no_latest_release(root)?;
    schema_lock::holds(root)?;
    wire::holds(root)?;
    let read = |path: &str| std::fs::read_to_string(root.join(path)).with_context(|| format!("read {path}"));
    let copies = INSTALL_COPIES.map(|(path, platform)| read(path).map(|text| (path, platform, text)));
    let copies: Vec<(&str, &str, String)> = copies.into_iter().collect::<Result<_>>()?;
    skill_installs_release(&read("cli/SKILL.md")?, &read(".github/workflows/release.yml")?, &copies)?;
    javascript_parses(root)?;
    javascript_tests(root)?;
    typescript_checks(root)
}

/// The workspace's host tests.
fn check_tests(root: &Path) -> Result<()> {
    run(devstack::outside_cargo("cargo").args(["test", "--workspace", "--all-features"]).current_dir(root))
}

/// The workspace's clippy, for this machine.
fn check_clippy(root: &Path) -> Result<()> {
    run(devstack::outside_cargo("cargo")
        .args(["clippy", "--workspace", "--all-targets", "--all-features", "--", "-D", "warnings"])
        .current_dir(root))
}

/// The platform's runtime, a workspace of its own (crates/finite-agent:
/// oi-kit's serde_json features stay out of the root's): its tests and its
/// clippy.
fn check_engine(root: &Path) -> Result<()> {
    let engine = root.join("crates/finite-agent");
    run(devstack::outside_cargo("cargo").args(["test"]).current_dir(&engine))?;
    run(devstack::outside_cargo("cargo").args(["clippy", "--all-targets", "--", "-D", "warnings"]).current_dir(&engine))
}

/// The cell's clippy for wasm32: the cell's build, then the admin Worker's,
/// SearchIndex's module's, the Computer's, the Registry's, FiniteAgent's
/// and the disks' cleaner Worker's (cell/src/lib.rs, "Two Workers, one
/// crate"): each its own exports, and the object's code linted in its own
/// build.
fn check_cell(_root: &Path) -> Result<()> {
    for features in [
        &[][..],
        &["--no-default-features", "--features", "admin"],
        &["--no-default-features", "--features", "search_index"],
        &["--no-default-features", "--features", "computer"],
        &["--no-default-features", "--features", "registry"],
        &["--no-default-features", "--features", "finite_agent"],
        &["--no-default-features", "--features", "cleaner"],
    ] {
        run(devstack::outside_cargo("cargo")
            .args(["clippy", "--target", "wasm32-unknown-unknown"])
            .args(features)
            .args(["--", "-D", "warnings"])
            .env("CARGO_ENCODED_RUSTFLAGS", build::CELL_TARGET_FLAGS.join("\x1f"))
            .current_dir(Path::new(&devstack::cell_dir())))?;
    }
    Ok(())
}

/// No committed file names GitHub's latest release (its downloads' or its
/// API's): that is one flag per repository, which any release there takes
/// by default, so an install that follows it breaks the day another
/// release takes it. Each install names the exact version it fetches
/// (`fragment_core::release::CLI_DOWNLOADS`, or a platform's `/cli/`).
fn no_latest_release(root: &Path) -> Result<()> {
    // spelled in two, so this file does not name it
    let latest = concat!("releases/", "latest");
    let out = Command::new("git").args(["grep", "-n", "-I", "-F", "-e", latest]).current_dir(root).output().context("git grep")?;
    match out.status.code() {
        Some(1) => Ok(()),
        Some(0) => bail!("{latest} follows whichever release last took GitHub's one `latest` flag: name the exact version (releases/download/v<version>/…, or a platform's /cli/):\n{}", String::from_utf8_lossy(&out.stdout)),
        _ => bail!("git grep: {}", String::from_utf8_lossy(&out.stderr)),
    }
}

/// The CLI's one-line install (cli/SKILL.md), `{{from}}` where its file
/// comes from: a platform's `/cli/`, which answers with the exact release
/// that platform names (the cell's `cli_download`, `FRAGMENT_CLI_VERSION`).
const INSTALL: &str = "mkdir -p ~/.local/bin && curl -fsSL {{from}}fragment-$(uname -s)-$(uname -m).tar.gz | tar -xzf - -C ~/.local/bin";
/// The skill's: its platform's `/cli/`.
const INSTALL_FROM: &str = "{{platform}}/cli/";
/// The exact release the README and the self-host guide fetch, on GitHub,
/// until finite.chat and a box release serve `/cli/`
/// (docs/technical-debt-ledger.md, "Two install lines name a CLI release
/// by hand", which says by when it goes).
const PINNED_CLI: &str = "https://github.com/finitecomputer/fragment/releases/download/v0.15.26/";
/// Each copy of the install, and where it fetches from.
const INSTALL_COPIES: [(&str, &str); 4] = [
    ("cli/GUIDE.md", INSTALL_FROM),
    ("cell/shell/settings.js", "${origin}/cli/"),
    ("README.md", PINNED_CLI),
    ("docs/self-host/install.md", PINNED_CLI),
];
/// Each target the release builds, and its asset's name: the `uname -s` and
/// `uname -m` of the machines it runs on, which the install command names.
const RELEASE_ASSETS: [(&str, &str); 4] = [
    ("aarch64-apple-darwin", "Darwin-arm64"),
    ("x86_64-apple-darwin", "Darwin-x86_64"),
    ("x86_64-unknown-linux-musl", "Linux-x86_64"),
    ("aarch64-unknown-linux-musl", "Linux-aarch64"),
];

/// cli/SKILL.md (`fragment skill`) is a skill, and its one-line install
/// (`INSTALL`), which GUIDE.md, the README, the shell's settings and the
/// self-host guide copy, fetches `fragment-$(uname -s)-$(uname -m).tar.gz`
/// of the release its platform names: the release workflow
/// (`.github/workflows/release.yml`) must build exactly the assets the
/// platform sends it to (`fragment_core::release::CLI_ASSETS`), each a
/// tarball of `fragment` alone. Otherwise a renamed asset or a stale copy
/// breaks the install, and nothing says so until someone runs it.
fn skill_installs_release(skill: &str, workflow: &str, copies: &[(&str, &str, String)]) -> Result<()> {
    anyhow::ensure!(skill.starts_with("---\nname: fragment\ndescription: "), "cli/SKILL.md opens with a skill's name and description");
    let install = INSTALL.replace("{{from}}", INSTALL_FROM);
    anyhow::ensure!(skill.lines().any(|l| l.trim() == install), "cli/SKILL.md does not show the install command: {install}");
    let pinned = PINNED_CLI.strip_prefix(fragment_core::release::CLI_DOWNLOADS).and_then(|v| v.strip_prefix('v')?.strip_suffix('/'));
    anyhow::ensure!(pinned.and_then(fragment_core::release::cli_version).is_some(), "{PINNED_CLI} is no CLI release's downloads");
    for (path, from, text) in copies {
        let install = INSTALL.replace("{{from}}", from);
        anyhow::ensure!(text.contains(&install), "{path} does not show cli/SKILL.md's install command: {install}");
    }
    let field = |key: &str| workflow.lines().filter_map(|l| l.trim().strip_prefix(key)).collect::<Vec<_>>();
    let built: Vec<(&str, &str)> = field("target: ").into_iter().zip(field("asset: ")).collect();
    anyhow::ensure!(built == RELEASE_ASSETS, "the release builds {built:?}, not the assets the install fetches: {RELEASE_ASSETS:?}");
    let assets = RELEASE_ASSETS.map(|(_, asset)| asset);
    anyhow::ensure!(assets == fragment_core::release::CLI_ASSETS, "the platform's /cli/ sends installs to {:?}, not the assets the release builds: {assets:?}", fragment_core::release::CLI_ASSETS);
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
        Some("preview") => deploy::preview::run(&args[1..]),
        Some("scenario") => deploy::preview::scenario::run(&args[1..]),
        Some("e2e") => e2e(&args[1..]),
        Some("check") => check(&args[1..]),
        Some("box") => box_pack::run(&args[1..]),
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
        _ => bail!("usage: cargo xtask build [--dev] | dev [--clean] | try <template> [name] | e2e [--build-only | --no-build] [--only | --except <section>[,...] | --shard <k>/<n>] [--rehearse] | preview --help | scenario --help | e2e --hosted --config <file> --branch <name> [--dry-run | --sweep] | check [--only <part>[,...]] | audit | box pack --celld <path> --computer-image <ref> --door-image <ref> [--cli <version>] [--out <dir>] [--version <id>] | schema-lock | wire | skills-catalog | secret set <name> | gen <name> | list --config <file> | deploy --config <file> [--branch <name>] [--pinned-only] [--no-build] | image push <image> | copy <image> | disk <reference> --from <reference> --repository <name> --tag <tag> [--summary <file>] | teardown --config <file> --branch <name>"),
    }
}

#[cfg(test)]
mod tests {
    /// `cargo xtask check` runs every part, `--only` those it names in
    /// check's own order, and a part there is none of is refused: a CI job
    /// that names one would otherwise pass having checked nothing.
    #[test]
    fn check_runs_the_parts_it_is_asked_for() {
        let parts = |a: &[&str]| super::check_parts(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>()).map(|p| p.into_iter().map(|(name, _)| name).collect::<Vec<_>>());
        assert_eq!(parts(&[]).unwrap(), super::CHECKS.map(|(name, _)| name));
        assert_eq!(parts(&["--only", "cell,source"]).unwrap(), ["source", "cell"]);
        for bad in [&["--only"][..], &["--only", ""], &["--only", "source,"], &["--only", "nothing"], &["--only", "cell,cell"], &["cell"], &["--except", "cell"]] {
            assert!(parts(bad).is_err(), "{bad:?}");
        }
    }

    /// CI's jobs (ci.yml, `check-part`) run every part of the check, each
    /// once: one that no job names would never run there, and `check` would
    /// still be green.
    #[test]
    fn cis_jobs_run_every_part_of_the_check_once() {
        let text = std::fs::read_to_string(super::devstack::repo_root().join(".github/workflows/ci.yml")).unwrap();
        let job = text.split_once("\n  check-part:\n").expect("ci.yml has `check-part`").1;
        let job = job.split_once("\n  check:\n").expect("`check` follows it").0;
        let mut named: Vec<&str> = job.lines().filter_map(|l| l.trim().strip_prefix("- { job: ")?.split_once("parts: ")?.1.strip_suffix(" }"))
            .flat_map(|parts| parts.trim_matches('"').split(',')).collect();
        let mut parts = super::CHECKS.map(|(name, _)| name);
        named.sort_unstable();
        parts.sort_unstable();
        assert_eq!(named, parts);
        assert!(job.contains("run: cargo xtask check --only ${{ matrix.parts }}\n"), "each job runs its own parts");
    }

    /// `cargo xtask dev`'s flags: each alone and together; an unknown one,
    /// `--models` without its config, and `--models` without `--real-agent`
    /// are refused before anything builds.
    #[test]
    fn dev_takes_its_flags_and_refuses_others() {
        let args = |a: &[&str]| super::dev_args(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        let none = args(&[]).unwrap();
        assert!(!none.clean && !none.real_agent && none.models.is_none());
        assert_eq!(none.shareable, fragment_core::permit::Shareable::AsSet, "shared as each owner sets it, unless asked");
        let all = args(&["--real-agent", "--clean", "--models", "preview.jsonc"]).unwrap();
        assert!(all.clean && all.real_agent && all.models.as_deref() == Some(std::path::Path::new("preview.jsonc")));
        assert_eq!(args(&["--sharing", "members"]).unwrap().shareable, fragment_core::permit::Shareable::MembersOnly);
        for bad in [&["--hermes"][..], &["--real-agent", "--models"], &["--models", "preview.jsonc"], &["--sharing"], &["--sharing", "public"], &["--sharing", ""]] {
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
        let rows: Vec<fragment_core::catalog::Provider> = serde_json::from_str(&super::dev_providers(Some(oauth), false)).expect("rows");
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
        let rows: Vec<fragment_core::catalog::Provider> = serde_json::from_str(&super::dev_providers(None, false)).expect("rows");
        let catalog = fragment_core::catalog::Catalog::of(rows).expect("dev's catalog, no WorkOS fake");
        assert!(catalog.get(super::DEV_CONNECTION).is_none() && catalog.providers().len() == super::DEV_OPERATOR_KEYS.len() + 1);
        // with optional local Firecrawl key: includes the real Firecrawl operator row and its default credit charges
        let rows: Vec<fragment_core::catalog::Provider> = serde_json::from_str(&super::dev_providers(None, true)).expect("rows with firecrawl");
        let catalog = fragment_core::catalog::Catalog::of(rows).expect("dev's catalog with firecrawl");
        assert!(catalog.get("firecrawl").is_some_and(|p| p.kind == fragment_core::catalog::Kind::Operator && !p.charges.is_empty() && p.hosts == ["api.firecrawl.dev"]));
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
        let copies: Vec<_> = super::INSTALL_COPIES.iter().map(|(path, platform)| (*path, *platform, read(path))).collect();
        assert!(super::skill_installs_release(&skill, &workflow, &copies).is_ok());
        assert!(super::skill_installs_release(&skill, &workflow.replace("asset: Darwin-arm64", "asset: Darwin-aarch64"), &copies).is_err());
        assert!(super::skill_installs_release(&skill, &workflow, &[("README.md", super::PINNED_CLI, read("README.md").replace("uname -m", "arch"))]).is_err());
        // a copy that fetches from elsewhere than its own, or a skill that names one platform
        assert!(super::skill_installs_release(&skill, &workflow, &[("README.md", "https://preview.example/cli/", read("README.md"))]).is_err());
        assert!(super::skill_installs_release(&skill, &workflow, &[("cell/shell/settings.js", super::PINNED_CLI, read("cell/shell/settings.js"))]).is_err());
        assert!(super::skill_installs_release(&skill.replace("{{platform}}/cli/", "https://finite.chat/cli/"), &workflow, &copies).is_err());
        assert!(super::skill_installs_release(&skill.replacen("name: fragment", "title: fragment", 1), &workflow, &copies).is_err());
        assert!(super::skill_installs_release(&skill, &workflow.replace("pattern: fragment-*", "pattern: '*'"), &copies).is_err());
    }

    /// No committed file follows GitHub's latest release: each install
    /// names the exact version it fetches. Fails on a tree that still has one.
    #[test]
    fn nothing_follows_the_latest_release() {
        super::no_latest_release(&super::devstack::repo_root()).unwrap();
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
