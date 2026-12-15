//! `cargo xtask home render`: a Nitro home's release (sandcastle's
//! docs/nitro-home.md, a spike): the cell's release build staged with the
//! config celld deploys, and the configs of what runs beside it in the
//! home (the identity door, macrofiche, Caddy, celld's secrets backend),
//! every one free of secrets; and, apart, the files the home's sealed
//! bundle holds, which never leave this machine unsealed.
//!
//!   cargo xtask build
//!   cargo xtask home render --conf <home.json> --secrets <dir> --out <dir>
//!
//! The deployment is the self-hosted stack's (docs/self-host.md): devstack's
//! `Fleet`, rendered as `cargo xtask dev --runtime celld` renders it, its
//! secrets bound by name in the node's backend (OpenBao, in the home), and
//! its settings, which `celld dev` reads from `.dev.vars` and `celld
//! deploy` does not, written into the config's `vars`. Sign-in is the
//! identity door's, by people's own passkeys (its passkey mode: relying
//! party the platform's host, the door at `<platform>/__door`, its state
//! on the home's encrypted disk), behind the WorkOS endpoints the cell
//! calls; models a deployment's `models` block on real APIs, files
//! macrofiche's. The
//! front door is Caddy, which ends TLS in the home with certificates it
//! gets itself (TLS-ALPN-01): the platform's at its start, a fragment's on
//! its first visit once the home says the fragment exists; or, for a home
//! whose conf says `"certificate": "wildcard"`, one for its name and its
//! fragments' wildcard, which the operator's issuer gets for a key the home
//! makes and keeps (sandcastle's docs/nitro-issuer.md). Nothing here
//! changes the cell.
//!
//! `--secrets` holds what is given to the home from outside, owner-only:
//! `model-keys/<name>` for each key its models call with (by the name the
//! deploy config gives it), `aws/access-key-id` and `aws/secret-access-key`
//! (the fleet bucket's), and `bucket-counter.json` (its counter's place
//! and its own IAM user's keys, celld#30). Every secret of the home's own is made in
//! the home, never here (sandcastle's src/made.rs): the host secret, the
//! code store's key, the cell's secret at the door, the door's own, and
//! the bucket's seal key. A `--secrets` holding one an earlier render made
//! is refused: a home is made again, not carried over.
//!
//! Out: `<out>/release/` (the image's, no secret in it) and
//! `<out>/sealed-files/` (owner-only: what the bundle seals, by the names
//! the home reads them under).

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use fragment_devstack as devstack;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::Digest as _;

/// What renders before the home made its own secrets made here: a home
/// whose inputs hold one is an old home, made again rather than carried
/// over (its host secret and seal key are the home's own now).
const MADE_HERE_BEFORE: [&str; 5] = ["host-secret", "codestorage-key.pem", "door-client-secret", "door/secret", "bucket-seal.json"];
/// The store's secrets the home makes itself (sandcastle's src/made.rs
/// writes them by these names): bound in the cell's config, never in the
/// bundle.
const MADE_IN_HOME: [&str; 3] = ["fragment-host-secret", "fragment-codestorage-private-key", "fragment-workos-api-key"];
/// The code store's public key, which the home makes beside the private
/// one (made.rs `CODESTORE_PUBLIC`): macrofiche reads it from this file.
const CODESTORE_PUBLIC_IN_HOME: &str = "/run/fragment-home/secrets/codestorage.pub.pem";

/// The client the cell is bound as at the door (`WORKOS_CLIENT`).
const DOOR_CLIENT: &str = "client_fragment_home";
/// The fleet bucket's counter, its place and its IAM user's keys, in
/// `--secrets` and in the bundle: the home makes celld's
/// `CELLD_BUCKET_SEAL` of it and its own seal key (celld#30).
const BUCKET_COUNTER: &str = "bucket-counter.json";
/// The door's path on the platform's host, which Caddy hands it: its
/// pages run their passkey ceremonies on the platform's own origin.
const DOOR_PATH: &str = "/__door";
/// macrofiche's path on the platform's host: the CLI and computers reach
/// the code store there (the storage token's `api`), the cell too.
const GIT_PATH: &str = "/__git";
/// The home's loopback ports, as its entrypoint starts each.
const DOOR_PORT: u16 = 8803;
const MACROFICHE_PORT: u16 = 8792;
/// The home's answer to Caddy's "may I get a certificate for this name?"
/// (`nitro-home-guest ask`, sandcastle's crates/nitro-home).
const ASK_PORT: u16 = 8805;
const CELLD_PORT: u16 = 8080;
const OPENBAO_ADDR: &str = "http://127.0.0.1:8200";
/// Where the home writes its opened secrets (a tmpfs), and its own state
/// (its encrypted disk).
const SECRETS_IN_HOME: &str = "/run/fragment-home/secrets";
const STATE_IN_HOME: &str = "/var/lib/fragment-home";
/// Where the home's image holds this release (sandcastle's entry.sh `R`).
const RELEASE_IN_HOME: &str = "/opt/fragment-home/release";
/// What the release names in place of the fragment tree it was rendered
/// from (a computer image's build context, which a home never builds: its
/// images are preloaded by their content key): no path of the rendering
/// machine reaches the image, so two machines render the same release.
const SOURCE_IN_HOME: &str = "/opt/fragment-home/source";
const GIT_PREFIX_IN_HOME: &str = "/opt/macrofiche/git-2.55.0";
const CODESTORE_ORG: &str = "fragment-home";
/// The admin and cleaner Workers' configs beside the cell's
/// (`wrangler.home.jsonc`), which the home deploys first, each under its
/// own name (`celld deploy --named`), as `celld dev --with` does.
const ADMIN_IN_RELEASE: &str = "wrangler.admin.home.jsonc";
const CLEANER_IN_RELEASE: &str = "wrangler.cleaner.home.jsonc";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Computers {
    /// The image a new computer is pinned to, by its name in `images`.
    image: String,
    /// By name, each as the cell's config names an image (a content key,
    /// `celld-image:<sha256>`, for an image the node's engine holds).
    images: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HomeConf {
    /// The platform's host; its fragments are `<name>.<fragment_suffix>`.
    platform_host: String,
    fragment_suffix: String,
    /// The deploy config whose private models the home runs (fragment-deploy's
    /// `preview.jsonc`): its `models`' private side (`private_side`), each
    /// slot calling with the key that config names, given in `--secrets`'
    /// `model-keys/<its name>`. Which models a private agent runs lives in
    /// that config alone (Paul, 2026-12-15: "we should have the exact same
    /// list of tinfoil models on preview and on TEE").
    models_from: PathBuf,
    /// A slot whose model the home takes from another private slot of that
    /// config, by name (`"vision": "kimi_private"`): its model that slot's
    /// (`UPSTREAM`), its own place and settings kept. Transitional
    /// (docs/technical-debt-ledger.md, "A home's vision runs another of
    /// preview's models").
    #[serde(default)]
    models_instead: BTreeMap<String, String>,
    #[serde(default)]
    default_plan: Option<String>,
    #[serde(default)]
    operators: Vec<String>,
    /// The one key (an npub) whose signed asks start new accounts here: a
    /// hosted platform's that adds private agents (its `private_home.key`;
    /// fragment docs/api.md, "A private agent"). The door trusts it alone
    /// (`passkeys.inviter`), and for an email with an account makes nothing.
    #[serde(default)]
    inviter: Option<String>,
    /// Without it, the home makes no computers (its node runs none).
    #[serde(default)]
    computers: Option<Computers>,
    /// The parent's address when its 443 is an SNI router (several homes
    /// on one parent, sandcastle's home-router.sh) rather than forwarded
    /// untouched: its connections open with the PROXY protocol (v2), which
    /// carries each client's address, and the front door takes that header
    /// from this address alone. Without it, nothing changes.
    #[serde(default)]
    proxy_from: Option<std::net::Ipv4Addr>,
    /// Where the front door's certificates come from (sandcastle's
    /// docs/nitro-issuer.md). Without it, nothing changes.
    #[serde(default)]
    certificate: Certificate,
}

/// The front door's certificates.
#[derive(Deserialize, Default, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
enum Certificate {
    /// Caddy's own: one per name by TLS-ALPN-01, the platform's at its start
    /// and a fragment's on its first visit.
    #[default]
    Acme,
    /// One for the platform's name and its fragments' wildcard, which the
    /// operator's issuer gets for a key the home makes and keeps (its
    /// entrypoint's tls.sh); so the platform host is the fragments' suffix.
    Wildcard,
}

fn args(rest: &[String]) -> Result<(PathBuf, PathBuf, PathBuf)> {
    let flag = |name: &str| rest.windows(2).find(|w| w[0] == name).map(|w| PathBuf::from(&w[1]));
    match rest.first().map(String::as_str) {
        Some("render") => Ok((flag("--conf").context("--conf <home.json>")?, flag("--secrets").context("--secrets <dir>")?, flag("--out").context("--out <dir>")?)),
        _ => bail!("usage: cargo xtask home render --conf <home.json> --secrets <dir> --out <dir>"),
    }
}

pub fn home(rest: &[String]) -> Result<()> {
    let (conf, secrets, out) = args(rest)?;
    let c: HomeConf = serde_json::from_str(&devstack::strip_comments(&fs::read_to_string(&conf).with_context(|| format!("read {}", conf.display()))?)).with_context(|| format!("parse {}", conf.display()))?;
    render(&c, &secrets, &out)
}

/// A file of `--secrets`, which must be its owner's alone.
fn read_secret(dir: &Path, name: &str) -> Result<String> {
    let path = dir.join(name);
    let meta = fs::symlink_metadata(&path).with_context(|| format!("{} (the home's input {name})", path.display()))?;
    anyhow::ensure!(meta.is_file() && meta.mode() & 0o077 == 0, "{}: a plain file, its owner's alone", path.display());
    Ok(fs::read_to_string(&path)?.trim_end_matches('\n').to_string())
}

/// What `--secrets` must hold, checked: owner-only, every input given,
/// the counter's file whole, and none of what renders before the home made
/// its own secrets made here.
fn checked_inputs(secrets: &Path) -> Result<()> {
    let meta = fs::metadata(secrets).with_context(|| format!("{} (--secrets)", secrets.display()))?;
    anyhow::ensure!(meta.is_dir() && meta.mode() & 0o077 == 0, "{}: the home's inputs are its owner's alone (0700)", secrets.display());
    for name in MADE_HERE_BEFORE {
        anyhow::ensure!(
            fs::symlink_metadata(secrets.join(name)).is_err(),
            "{}: made by a render before the home made its own secrets; such a home is made again, not rendered (its secrets are the home's own now)",
            secrets.join(name).display()
        );
    }
    // the model keys are read once the models name them (`model_keys`)
    for name in ["aws/access-key-id", "aws/secret-access-key"] {
        read_secret(secrets, name)?;
    }
    let counter: Value = serde_json::from_str(&read_secret(secrets, BUCKET_COUNTER)?).with_context(|| format!("{BUCKET_COUNTER} is JSON"))?;
    let fields = ["bucket", "name", "region", "access_key_id", "secret_access_key"];
    anyhow::ensure!(
        counter.as_object().is_some_and(|o| o.len() == fields.len() && fields.iter().all(|f| o.get(*f).and_then(Value::as_str).is_some_and(|v| !v.is_empty())))
            && counter["bucket"].as_str().is_some_and(|b| b.starts_with("s3://")),
        "{BUCKET_COUNTER}: {{bucket: s3://…, name, region, access_key_id, secret_access_key}}, each given, nothing else"
    );
    Ok(())
}

/// Where in `--secrets` a model key is given: `model-keys/<its name>`.
const MODEL_KEYS: &str = "model-keys";

/// What of a slot is its model, which `models_instead` takes from another
/// slot: the rest (its fallback, its reasoning and its most tokens) is the
/// slot's own place and settings.
const UPSTREAM: [&str; 8] = ["provider", "base_url", "model", "key", "price", "images", "private", "body"];

/// The models a home runs: the deploy config's `models`, private side
/// alone. Its slots marked `"private": true` (`private_only` then checks
/// each is on Tinfoil), and its routes on them as they are. A route on a
/// slot that is not private keeps its name, unlabelled, on the default
/// route's slots: what calls it by name (the model council calls
/// `medium`) still runs, and runs a private model. Its default is
/// private, else nothing is: refused. Its embeddings and transcription as
/// they are, which `private_only` checks. `instead` gives a slot another
/// private slot's model first (`HomeConf::models_instead`).
fn private_side(config: &Value, instead: &BTreeMap<String, String>) -> Result<Value> {
    let models = config.get("models").context("it names no `models`")?;
    let mut models = fragment_core::models::legacy(models).map_err(|e| anyhow::anyhow!("models: {e}"))?;
    let slots = models.get_mut("slots").and_then(Value::as_object_mut).context("models.slots: the slots, by name")?;
    // (docs/technical-debt-ledger.md, "A home's vision runs another of
    // preview's models"); each from the config's slots as written, not as
    // another instead left them
    let written = slots.clone();
    for (slot, from) in instead {
        let model = written.get(from).filter(|s| s.get("private") == Some(&json!(true))).with_context(|| format!("models_instead.{slot}: {from} is none of the config's private slots"))?;
        let own = slots.get_mut(slot).and_then(Value::as_object_mut).with_context(|| format!("models_instead.{slot}: the config has no such slot"))?;
        for field in UPSTREAM {
            match model.get(field) {
                Some(v) => own.insert(field.into(), v.clone()),
                None => own.remove(field),
            };
        }
    }
    slots.retain(|_, s| s.get("private") == Some(&json!(true)));
    anyhow::ensure!(!slots.is_empty(), "models.slots: none is private, and a home runs private models alone");
    let private = slots.keys().cloned().collect::<std::collections::BTreeSet<_>>();
    let default = models["default"].as_str().context("models.default: the route an agent runs on unless a person picks another")?.to_string();
    let routes = models["routes"].as_array().context("models.routes")?;
    let first = routes.iter().find(|r| r["name"] == default.as_str()).with_context(|| format!("models.default: {default} is none of its routes"))?;
    let on = |r: &Value| r["slot"].as_str().is_some_and(|s| private.contains(s));
    anyhow::ensure!(on(first), "models.default: the route {default} runs a model that is not private, and a home's default is private");
    let stand_in = |r: &Value| {
        let mut r2 = json!({ "name": r["name"] });
        for k in ["slot", "vision", "deep"] {
            if let Some(v) = first.get(k) {
                r2[k] = v.clone();
            }
        }
        r2
    };
    let routes: Vec<Value> = routes.iter().map(|r| if on(r) { r.clone() } else { stand_in(r) }).collect();
    models["routes"] = Value::Array(routes);
    Ok(models)
}

/// Each slot's key, given in `--secrets`' `model-keys/<name>` by the name
/// the deploy config gives it: one secret a name, however many slots call
/// with it. Refused: a key the models name and `--secrets` lacks, or holds
/// empty (the cell reads an empty key as none: keys.rs); a name the store
/// would not take (`devstack::store::valid_name`) or the home would not
/// seal (sandcastle's sealed.rs: lowercase, from a letter or a digit).
fn model_keys(secrets: &Path, slot_keys: &[(String, String)]) -> Result<Vec<devstack::ModelKey>> {
    let mut given = BTreeMap::new();
    slot_keys
        .iter()
        .map(|(slot, name)| {
            anyhow::ensure!(
                devstack::store::valid_name(name) && name.bytes().next().is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) && !name.bytes().any(|b| b.is_ascii_uppercase()),
                "models.slots.{slot}: its key's name {name:?} is a store name a home seals: lowercase letters, digits, - and _, from a letter or a digit, at most {} bytes",
                devstack::store::NAME_MAX_BYTES
            );
            if !given.contains_key(name) {
                let at = secrets.join(MODEL_KEYS).join(name);
                let value = read_secret(secrets, &format!("{MODEL_KEYS}/{name}")).with_context(|| format!("models.slots.{slot} calls with the key {name}: give it at {}", at.display()))?;
                anyhow::ensure!(!value.trim().is_empty(), "{}: empty, and models.slots.{slot} calls with it", at.display());
                given.insert(name.clone(), value);
            }
            Ok(devstack::ModelKey { slot: slot.clone(), name: name.clone(), value: given[name].clone() })
        })
        .collect()
}

/// A home's every model is private (Paul: "a private model call must
/// never fall back to a non-private model", and every call a home makes is
/// private): each slot its routes reach (their turns, images, Deep and
/// fallbacks), its embeddings and its transcription, if it names one,
/// marked `"private": true` and on Tinfoil (`on_tinfoil`), whatever else
/// the models say. Its embeddings are named, since unnamed they are
/// Workers AI's. `models` is the cell's (`models_cell`); the first that is
/// not private is refused, before anything is rendered.
fn private_only(models: &Value) -> Result<()> {
    use fragment_core::models::Upstream;
    let m = fragment_core::models::Models::parse(Some(&models.to_string()), &fragment_core::price::PriceBook::defaults(), false).map_err(|e| anyhow::anyhow!("{e}"))?;
    let private = |at: &str, private: bool, upstream: &Upstream| {
        let is = match upstream {
            Upstream::WorkersAi { model } => format!("Workers AI's {model}"),
            Upstream::Openai { base_url, model, .. } => format!("{model} at {base_url}"),
        };
        let marked = if private { "marked private" } else { "not marked private" };
        anyhow::ensure!(
            private && on_tinfoil(upstream),
            "models.{at}: a home's every model is private, marked \"private\": true and on Tinfoil (https://inference.tinfoil.sh/v1), so no call it makes reaches one that is not; this is {is}, {marked}"
        );
        Ok(())
    };
    for slot in &m.slots {
        private(&format!("slots.{}", slot.name), slot.private, &slot.upstream)?;
    }
    let named = models.get(fragment_core::embed::EMBEDDINGS).is_some();
    private(if named { "embeddings" } else { "embeddings, unnamed and so the default" }, m.embeddings.private, &m.embeddings.upstream)?;
    if let Some(t) = &m.transcription {
        private("transcription", t.private, &t.upstream)?;
    }
    Ok(())
}

/// Whether `upstream` is on Tinfoil's confidential inference, over https:
/// its API (`inference.tinfoil.sh`) or a container of its
/// (`*.containers.tinfoil.dev`, as Finite Private's limiter is). Workers AI
/// is not (nor does celld have it).
fn on_tinfoil(upstream: &fragment_core::models::Upstream) -> bool {
    let fragment_core::models::Upstream::Openai { base_url, .. } = upstream else { return false };
    let Ok(url) = reqwest::Url::parse(base_url) else { return false };
    let host = url.host_str().unwrap_or("");
    url.scheme() == "https" && (host == "inference.tinfoil.sh" || host.ends_with(".containers.tinfoil.dev"))
}

/// Writes `text` to `path`, owner-only when `private`.
fn write(path: &Path, text: &str, private: bool) -> Result<()> {
    if let Some(d) = path.parent() {
        fs::DirBuilder::new().recursive(true).mode(if private { 0o700 } else { 0o755 }).create(d)?;
    }
    let _ = fs::remove_file(path);
    let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(if private { 0o600 } else { 0o644 }).open(path).with_context(|| format!("write {}", path.display()))?;
    std::io::Write::write_all(&mut f, text.as_bytes())?;
    Ok(())
}

/// `.dev.vars` as `write_dev_vars` writes it: `KEY=value`, a newline in a
/// value as `\n`.
fn dev_vars(text: &str) -> Result<serde_json::Map<String, Value>> {
    let mut vars = serde_json::Map::new();
    for line in text.lines().filter(|l| !l.is_empty()) {
        let (k, v) = line.split_once('=').with_context(|| format!("a .dev.vars line without =: {}", line.chars().take(40).collect::<String>()))?;
        anyhow::ensure!(vars.insert(k.to_string(), json!(v.replace("\\n", "\n"))).is_none(), "{k} twice in .dev.vars");
    }
    Ok(vars)
}

/// A home shares nothing beyond its members (FIN-1254, gap 6; Paul,
/// 2026-12-11: "Public apps shouldn't be on the home they should be on
/// finite.place"): the cell's `FRAGMENT_SHARING=members`
/// (cell/src/config.rs, `shareable`) serves every fragment there to its
/// members alone and refuses link and public. Set here because devstack's
/// `Fleet` at this branch's base names no such setting; once the branch
/// takes master, the render's `Fleet` says `shareable: MembersOnly` and
/// this goes.
const SHARING: (&str, &str) = ("FRAGMENT_SHARING", "members");

/// The settings a home's three Workers read: devstack's `.dev.vars`, with
/// when the release was made (from its inputs rather than the clock, so
/// the same inputs render the same release, and so the same image and
/// PCR0: `made_at`) and the home's sharing, which `.dev.vars` may not name.
fn home_vars(dev: &str, made_at: u64) -> Result<serde_json::Map<String, Value>> {
    let mut vars = dev_vars(dev)?;
    vars.insert("FRAGMENT_DEPLOYED_AT".into(), Value::String(made_at.to_string()));
    anyhow::ensure!(vars.insert(SHARING.0.into(), json!(SHARING.1)).is_none(), "{}: the home's own setting, which .dev.vars names too", SHARING.0);
    Ok(vars)
}

/// What every file under `dir` hashes to, by its path: the release's id.
fn tree_sha(dir: &Path) -> Result<String> {
    let mut files = vec![];
    let mut stack = vec![dir.to_path_buf()];
    // bounded by the tree
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d)? {
            let p = e?.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                files.push(p);
            }
        }
    }
    files.sort();
    let mut h = sha2::Sha256::new();
    for f in files {
        h.update(f.strip_prefix(dir)?.to_string_lossy().as_bytes());
        h.update([0]);
        h.update(sha2::Sha256::digest(fs::read(&f)?));
    }
    Ok(format!("{:x}", h.finalize()))
}

fn render(c: &HomeConf, secrets: &Path, out: &Path) -> Result<()> {
    if c.certificate == Certificate::Wildcard {
        anyhow::ensure!(
            c.platform_host == c.fragment_suffix,
            "certificate wildcard: its one certificate names the platform host and *.<the fragments' suffix>, so they are one name ({} is not {})",
            c.platform_host,
            c.fragment_suffix
        );
    }
    checked_inputs(secrets)?;
    // the names the cell binds for what the home makes, as made.rs makes them
    let bound = devstack::store::Bound::conventional(true, false, &[], &[]);
    let workos_key = bound.workos.as_ref().map(|(_, key)| key.as_str());
    anyhow::ensure!(
        [Some(bound.host_secret.as_str()), Some(bound.codestorage_key.as_str()), workos_key] == MADE_IN_HOME.map(Some),
        "the cell binds the home's own secrets by the names the home makes them under ({MADE_IN_HOME:?})"
    );
    // the models: the deploy config's private side, checked as a deploy
    // checks them, each slot calling with the key the config names
    let config_text = fs::read_to_string(&c.models_from).with_context(|| format!("read {}", c.models_from.display()))?;
    let config: Value = serde_json::from_str(&devstack::strip_comments(&config_text)).with_context(|| format!("{}: a deploy config", c.models_from.display()))?;
    let models = private_side(&config, &c.models_instead).with_context(|| format!("{}: the models a home runs", c.models_from.display()))?;
    let (models_cell, slot_keys) = crate::deploy::models_cell(&models, false)?;
    anyhow::ensure!(!slot_keys.is_empty(), "the home's models name no slot on an OpenAI-compatible API: celld has no Workers AI");
    private_only(&models_cell)?;
    let model_keys = model_keys(secrets, &slot_keys)?;

    // the cell's release build, staged, and its deployment rendered into it
    let _ = fs::remove_dir_all(out);
    let release = out.join("release");
    let cell = devstack::stage_project(&release.join("cell"))?;
    // the packages the cell's entry imports (the Sandbox SDK), from the
    // pinned npm's node_modules: `celld deploy` bundles the entry in the
    // home, beside them
    copy_modules(&cell, &ENTRY_PACKAGES)?;
    let platform_url = format!("https://{}", c.platform_host);
    let door_url = format!("{platform_url}{DOOR_PATH}");
    // a computer's image is one the node's engine holds, by its content key
    // (celld's `celld-image:<sha256>`), which devstack's scoping of an
    // image built from a Dockerfile does not take: set after the render
    let computer_image = match &c.computers {
        Some(k) => {
            anyhow::ensure!(k.images.contains_key(&k.image), "computers.image {} is none of computers.images", k.image);
            Some(k.image.clone())
        }
        None => None,
    };
    // the home makes these three (MADE_IN_HOME): their bindings are
    // rendered, their values are not, and none reaches the bundle
    let fleet = devstack::Fleet {
        host_secret: String::new(),
        codestorage_org: CODESTORE_ORG.into(),
        codestorage_key_pem: String::new(),
        codestorage_url: format!("https://{}{GIT_PATH}", c.platform_host),
        host_suffix: c.fragment_suffix.clone(),
        host_label_suffix: None,
        // the cell's own default (Cloudflare's): a fragment pushed to in
        // the last day polls its code store this often, and a home's
        // freshly made fragments otherwise woke every 30 s for a day, each
        // wake a write to the bucket and no cell ever idle enough to evict
        poll_interval_s: 300,
        egress_local: false,
        job_retry_delay_s: 10,
        upload_max_bytes: None,
        ai_url: None,
        ai_gateway: None,
        models: Some(models_cell.to_string()),
        model_keys,
        mail_url: None,
        mail_from: None,
        default_plan: c.default_plan.clone(),
        delivery_retry_s: None,
        workos: Some(devstack::WorkOsVars { client_id: DOOR_CLIENT.into(), api_key: String::new(), api_url: Some(door_url.clone()) }),
        stripe: None,
        observability: None,
        platform_url: platform_url.clone(),
        inbox_url: None,
        // the commit's, so a browser on the home's shell sees a new release
        // as on a deployment, and the same inputs name the same one
        deploy_id: Some(deploy_id(&devstack::cell_dir())?),
        // no `/cli/` install of its own: an agent's computer has its CLI
        cli_version: None,
        operators: (!c.operators.is_empty()).then(|| c.operators.join(",")),
        migrations: None,
        signins_pending_max: None,
        cli_begins_per_ip_minute: None,
        test_secret: None,
        computers: computer_image.is_some(),
        computer_image,
        images: vec![],
        computer_snapshots: false,
        // a home runs no SimpleX doors (the e2e's door lane's alone)
        doors: false,
        computer_internet: true,
        door_internet: false,
        // celld's engine answers each intercepted name itself
        computer_pin: None,
        computer_unsaved_max_ms: None,
        computer_disks: None,
        providers: Some("[]".into()),
        operator_key_values: vec![],
        connection_secret_values: vec![],
        // the door has no Pipes: tokens in their people's Vaults, as a box's
        connection_tokens: Some("vault".into()),
        swap_upstream: None,
        connectors: Some(devstack::celld::connectors(false)),
        secrets: devstack::Secrets::Vars,
    };
    fleet.configure(None, &cell)?;
    // the three Workers celld runs (the cell, and the admin and cleaner
    // Workers its service bindings name), each with the deployment's
    // settings in its config's `vars`, as `celld dev` reads them from
    // `.dev.vars` beside each and `celld deploy` does not
    let (cell_config, [admin_config, cleaner_config]) = devstack::celld::celld_config(&cell)?;
    let vars = home_vars(&fs::read_to_string(cell.join(".dev.vars"))?, made_at(&devstack::cell_dir())?)?;
    for (from, to) in [(&admin_config, ADMIN_IN_RELEASE), (&cleaner_config, CLEANER_IN_RELEASE)] {
        let mut config: Value = serde_json::from_str(&fs::read_to_string(from)?)?;
        let obj = config.as_object_mut().context("a config is an object")?;
        anyhow::ensure!(!obj.contains_key("vars"), "{} names no vars of its own", from.display());
        obj.insert("vars".into(), Value::Object(vars.clone()));
        write(&cell.join(to), &serde_json::to_string_pretty(&config)?, false)?;
    }
    let mut config: Value = serde_json::from_str(&fs::read_to_string(&cell_config)?)?;
    let obj = config.as_object_mut().context("a config is an object")?;
    anyhow::ensure!(!obj.contains_key("vars"), "cell/wrangler.jsonc names no vars of its own");
    obj.insert("vars".into(), Value::Object(vars));
    // the AI binding the local render drops (wrangler dev would open a
    // remote session for it): celld binds it, every call rejecting, "this
    // node has no Workers AI" (docs/self-host.md), as a node without it
    let checked_in = devstack::read_config(&devstack::cell_dir())?;
    obj.insert("ai".into(), checked_in.get("ai").cloned().context("cell/wrangler.jsonc binds AI")?);
    if let Some(k) = &c.computers {
        let images = obj.get_mut("containers").and_then(|c| c.get_mut(0)).and_then(|c| c.get_mut("images")).context("the cell's config names its computer's images")?;
        *images = json!(k.images);
    }
    write(&cell.join("wrangler.home.jsonc"), &serde_json::to_string_pretty(&config)?, false)?;
    // the store's values, by their names, go to the bundle alone; the
    // local renders celld deploys none of go too
    let store: Value = serde_json::from_str(&fs::read_to_string(devstack::celld::secrets_file(&cell))?)?;
    let sealed = out.join("sealed-files");
    fs::DirBuilder::new().recursive(true).mode(0o700).create(&sealed)?;
    let values = store["values"].as_object().context("the vars backend's values")?;
    for name in MADE_IN_HOME {
        anyhow::ensure!(values.get(name).and_then(Value::as_str) == Some(""), "{name}: bound, its value the home's to make");
    }
    for (name, value) in values.iter().filter(|(name, _)| !MADE_IN_HOME.contains(&name.as_str())) {
        write(&sealed.join("store").join(name), value.as_str().context("a secret is text")?, true)?;
    }
    for f in [".dev.vars", ".celld.secrets.json", "wrangler.local.jsonc", "wrangler.celld.jsonc", "wrangler.admin.local.jsonc", "wrangler.admin.celld.jsonc", "wrangler.cleaner.local.jsonc", "wrangler.cleaner.celld.jsonc"] {
        let _ = fs::remove_file(cell.join(f));
    }
    for name in ["aws/access-key-id", "aws/secret-access-key", BUCKET_COUNTER] {
        write(&sealed.join(name), &read_secret(secrets, name)?, true)?;
    }

    // what runs beside celld in the home, configured
    // the door: people's own passkeys, its relying party the platform's
    // host, its state on the encrypted disk
    let mut passkeys = json!({ "rp_id": c.platform_host, "origin": platform_url, "state_dir": format!("{STATE_IN_HOME}/door") });
    if let Some(inviter) = &c.inviter {
        anyhow::ensure!(fragment_core::npub::parse(inviter).is_some(), "inviter is an npub, not {inviter:?}");
        passkeys["inviter"] = json!(inviter);
    }
    let door = json!({
        "listen": format!("127.0.0.1:{DOOR_PORT}"),
        "public_url": door_url,
        "secret_file": format!("{SECRETS_IN_HOME}/door/secret"),
        "passkeys": passkeys,
        // its secret's SHA-256 is the home's to add, at each boot, for the
        // secret it makes then (sandcastle's entry.sh)
        "clients": [{ "client_id": DOOR_CLIENT, "redirect_uris": [format!("{platform_url}/auth/callback")] }],
    });
    write(&release.join("door.json"), &serde_json::to_string_pretty(&door)?, false)?;
    let macrofiche = json!({
        "listen": format!("127.0.0.1:{MACROFICHE_PORT}"),
        "state_dir": format!("{STATE_IN_HOME}/macrofiche"),
        "orgs": [{ "name": CODESTORE_ORG, "keys": [{ "pem_file": CODESTORE_PUBLIC_IN_HOME, "kid": "k1" }] }],
        "git_prefix": GIT_PREFIX_IN_HOME,
        "jail": "enforce",
    });
    write(&release.join("macrofiche.json"), &serde_json::to_string_pretty(&macrofiche)?, false)?;
    // celld's secrets backend: OpenBao on the home's loopback, its token a
    // file the entrypoint mints at each boot (no secret here)
    let backend = json!({ "backend": "openbao", "addr": OPENBAO_ADDR, "mount": "secret", "token_file": "/run/fragment-home/celld/openbao.token" });
    write(&release.join("celld-secrets.json"), &backend.to_string(), true)?;
    write(&release.join("Caddyfile"), &caddyfile(c), false)?;
    // what the entrypoint reads; a release without it is `acme`'s
    if c.certificate == Certificate::Wildcard {
        write(&release.join("certificate"), "wildcard\n", false)?;
    }
    // the platform's own name, for the stack's calls to its own URL: this
    // home's Caddy
    write(&release.join("hosts"), &format!("127.0.0.1 {}\n", c.platform_host), false)?;
    in_home_paths(&release, &devstack::cell_dir())?;
    let id = tree_sha(&release)?;
    write(&release.join("release-id"), &format!("{id}\n"), false)?;
    let names: Vec<String> = walk_names(&sealed)?;
    println!("{}", json!({ "release": release, "release_id": id, "sealed_files": names, "sealed_dir": sealed }));
    Ok(())
}

/// The packages the cell's shim imports by name (cell/entry.mjs).
const ENTRY_PACKAGES: [&str; 1] = ["@cloudflare/sandbox"];
/// A package's dependencies, at most this deep (the SDK's are two deep).
const MODULE_DEPTH_MAX: usize = 8;

/// `names` and every package they depend on, copied from the repo's
/// node_modules (npm's flat layout, as `npm ci` makes it) into the
/// project's own.
fn copy_modules(project: &Path, names: &[&str]) -> Result<()> {
    fn copy_dir(from: &Path, to: &Path) -> Result<()> {
        fs::create_dir_all(to)?;
        for e in fs::read_dir(from)? {
            let e = e?;
            let target = to.join(e.file_name());
            if e.file_type()?.is_dir() {
                copy_dir(&e.path(), &target)?;
            } else if e.file_type()?.is_file() {
                fs::copy(e.path(), &target)?;
            }
        }
        Ok(())
    }
    let from = devstack::repo_root().join("node_modules");
    let mut todo: Vec<(String, usize)> = names.iter().map(|n| (n.to_string(), 0)).collect();
    let mut done = std::collections::BTreeSet::new();
    // bounded: each package once, MODULE_DEPTH_MAX deep
    while let Some((name, depth)) = todo.pop() {
        anyhow::ensure!(depth <= MODULE_DEPTH_MAX, "{name}: dependencies past {MODULE_DEPTH_MAX} deep");
        if !done.insert(name.clone()) {
            continue;
        }
        let dir = from.join(&name);
        let manifest: Value = serde_json::from_str(&fs::read_to_string(dir.join("package.json")).with_context(|| format!("{} (npm ci installs it)", dir.display()))?)?;
        copy_dir(&dir, &project.join("node_modules").join(&name))?;
        for dep in manifest["dependencies"].as_object().into_iter().flatten().map(|(k, _)| k) {
            todo.push((dep.clone(), depth + 1));
        }
    }
    Ok(())
}

fn walk_names(dir: &Path) -> Result<Vec<String>> {
    let mut out = vec![];
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d)? {
            let p = e?.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(p.strip_prefix(dir)?.to_string_lossy().into_owned());
            }
        }
    }
    out.sort();
    Ok(out)
}

/// `SOURCE_DATE_EPOCH` (whole seconds), else the commit time of the tree's
/// HEAD: when the release was made, the same for the same inputs.
fn made_at(cell_dir: &Path) -> Result<u64> {
    if let Ok(v) = std::env::var("SOURCE_DATE_EPOCH") {
        return v.trim().parse().with_context(|| format!("SOURCE_DATE_EPOCH {v:?}: whole seconds"));
    }
    let out = std::process::Command::new("git").arg("-C").arg(cell_dir).args(["log", "-1", "--format=%ct", "HEAD"]).output().context("git log")?;
    anyhow::ensure!(out.status.success(), "the fragment tree's HEAD commit time: {}", String::from_utf8_lossy(&out.stderr).trim());
    String::from_utf8_lossy(&out.stdout).trim().parse().context("a commit time is whole seconds")
}

/// The release a home runs (`FRAGMENT_DEPLOY_ID`): the fragment tree's
/// HEAD commit, 12 hex digits, and `-dirty` when its tracked files have
/// changes (as `box pack`'s version begins).
fn deploy_id(cell_dir: &Path) -> Result<String> {
    let git = |args: &[&str]| -> Result<String> {
        let out = std::process::Command::new("git").arg("-C").arg(cell_dir).args(args).output().context("git")?;
        anyhow::ensure!(out.status.success(), "git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let commit = git(&["rev-parse", "HEAD"])?;
    let dirty = !git(&["status", "--porcelain", "--untracked-files=no"])?.is_empty();
    let id = format!("{}{}", commit.get(..12).context("a commit's hex")?, if dirty { "-dirty" } else { "" });
    anyhow::ensure!(fragment_core::release::valid(&id), "{id}: a release id");
    Ok(id)
}

/// The rendered configs name the release's own directory and the fragment
/// tree's by their paths on the rendering machine; in the home they are
/// `RELEASE_IN_HOME` and `SOURCE_IN_HOME`, the same on every machine.
fn in_home_paths(release: &Path, cell_dir: &Path) -> Result<()> {
    let release_at = fs::canonicalize(release)?.to_string_lossy().into_owned();
    let tree_at = fs::canonicalize(cell_dir.join(".."))?.to_string_lossy().into_owned();
    let cell = release.join("cell");
    let mut files = vec![cell.join("wrangler.home.jsonc"), cell.join(ADMIN_IN_RELEASE), cell.join(CLEANER_IN_RELEASE), cell.join("wrangler.jsonc")];
    if let Ok(dir) = fs::read_dir(cell.join(".wrangler/images")) {
        files.extend(dir.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "Dockerfile")));
    }
    for f in files.into_iter().filter(|f| f.exists()) {
        let text = fs::read_to_string(&f).with_context(|| format!("read {}", f.display()))?;
        // the release's path first: it may lie inside the tree's
        let given = release.to_string_lossy();
        let moved = text.replace(&release_at, RELEASE_IN_HOME).replace(given.as_ref(), RELEASE_IN_HOME).replace(&format!("{tree_at}/cell/.."), SOURCE_IN_HOME).replace(&tree_at, SOURCE_IN_HOME);
        if moved != text {
            fs::write(&f, moved).with_context(|| format!("write {}", f.display()))?;
        }
    }
    Ok(())
}

/// The home's front door, Caddy: TLS ended here, in the home, with
/// certificates it gets itself by TLS-ALPN-01 on the port the parent
/// forwards untouched (443), so no DNS token is ever in the home. The
/// platform's is got at its start; a fragment's on its first visit, once
/// `ask` (the home's own check: the cell knows the name) says yes, so a
/// name no fragment holds gets no certificate and Let's Encrypt's limit
/// for the registered domain is spent on real names alone. Certificates
/// and the ACME account live on the home's encrypted disk. Each request
/// goes on to celld on loopback; Caddy replaces the forwarded headers
/// (it trusts no proxy), which celld trusts
/// (`CELLD_TRUST_FORWARDED_HEADERS`), and sets `CF-Connecting-IP` to the
/// client's address (docs/self-host.md, found 48). Behind a parent's SNI
/// router (`proxy_from`), that address is the PROXY protocol's, taken
/// from the parent alone; the TLS still ends here.
///
/// A `wildcard` home's sites both import the file its entrypoint writes,
/// `tls <chain> <key>`, which names the certificate in use; Caddy runs with
/// `--watch` and serves a new one within a second of the file naming it.
fn caddyfile(c: &HomeConf) -> String {
    let servers = match c.proxy_from {
        Some(parent) => format!("\tservers {{\n\t\tlistener_wrappers {{\n\t\t\tproxy_protocol {{\n\t\t\t\ttimeout 5s\n\t\t\t\tallow {parent}/32\n\t\t\t}}\n\t\t\ttls\n\t\t}}\n\t}}\n"),
        None => String::new(),
    };
    let proxy = format!(
        "\treverse_proxy 127.0.0.1:{CELLD_PORT} {{\n\t\theader_up X-Forwarded-Host {{host}}\n\t\theader_up X-Forwarded-Proto https\n\t\theader_up CF-Connecting-IP {{remote_host}}\n\t\tflush_interval -1\n\t}}\n\trequest_body {{\n\t\tmax_size 200MB\n\t}}\n"
    );
    let issuer = "\t\tissuer acme {\n\t\t\tdir https://acme-v02.api.letsencrypt.org/directory\n\t\t\tdisable_http_challenge\n\t\t}\n";
    let (ask, platform_tls, fragment_tls) = match c.certificate {
        Certificate::Acme => (
            format!("\ton_demand_tls {{\n\t\task http://127.0.0.1:{ASK_PORT}/ask\n\t}}\n"),
            format!("\ttls {{\n{issuer}\t}}\n"),
            format!("\ttls {{\n\t\ton_demand\n{issuer}\t}}\n"),
        ),
        Certificate::Wildcard => {
            let import = format!("\timport {STATE_IN_HOME}/tls/caddy-tls\n");
            (String::new(), import.clone(), import)
        }
    };
    format!(
        "# The home's front door (xtask/src/home.rs), rendered for one home.\n\
{{\n\
\tadmin off\n\
\tauto_https disable_redirects\n\
\tstorage file_system {STATE_IN_HOME}/caddy\n\
{ask}\
\tlog {{\n\
\t\toutput file {STATE_IN_HOME}/log/caddy.log\n\
\t}}\n\
{servers}}}\n\
\n\
{platform}:443 {{\n\
{platform_tls}\
\thandle_path {DOOR_PATH}/* {{\n\
\t\treverse_proxy 127.0.0.1:{DOOR_PORT}\n\
\t}}\n\
\thandle_path {GIT_PATH}/* {{\n\
\t\treverse_proxy 127.0.0.1:{MACROFICHE_PORT}\n\
\t}}\n\
\thandle {{\n\
{inner}\t}}\n\
\trequest_body {{\n\
\t\tmax_size 200MB\n\
\t}}\n\
}}\n\
\n\
*.{suffix}:443 {{\n\
{fragment_tls}\
{proxy}}}\n",
        platform = c.platform_host,
        suffix = c.fragment_suffix,
        inner = proxy.lines().take_while(|l| !l.contains("request_body")).map(|l| format!("\t{l}\n")).collect::<String>(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // Goal: `.dev.vars` as devstack writes it reads back to its values, a
    // newline in one restored; a name twice is refused.
    #[test]
    fn dev_vars_read_back() {
        let v = dev_vars("A=1\nB=x\\ny\nC={\"j\":1}\n").unwrap();
        assert_eq!(v["A"], "1");
        assert_eq!(v["B"], "x\ny");
        assert_eq!(v["C"], "{\"j\":1}");
        assert!(dev_vars("A=1\nA=2\n").is_err());
        assert!(dev_vars("no equals\n").is_err());
    }

    // Goal: a home's settings are devstack's, with when its release was
    // made and its sharing, nothing beyond its members (FIN-1254, gap 6);
    // a `.dev.vars` naming the sharing too is refused, so it has one home.
    #[test]
    fn a_home_shares_nothing_beyond_its_members() {
        let v = home_vars("FRAGMENT_PLATFORM_URL=https://home.test\nFRAGMENT_DEPLOYED_AT=1\n", 42).unwrap();
        assert_eq!(v["FRAGMENT_SHARING"], "members");
        assert_eq!(v["FRAGMENT_DEPLOYED_AT"], "42", "when the release was made, not when devstack ran");
        assert_eq!(v["FRAGMENT_PLATFORM_URL"], "https://home.test");
        assert!(home_vars("FRAGMENT_SHARING=members\n", 42).is_err());
    }

    // Goal: a home reaches no model that is not private (Paul: "a private
    // model call must never fall back to a non-private model"). Valid: each
    // slot, its embeddings and its transcription marked private on Tinfoil,
    // its API's or a container's; no transcription at all. Invalid: the
    // OpenRouter models homes ran on until 2026-12-14; one slot elsewhere
    // though marked private, or on Tinfoil unmarked; Tinfoil over http or
    // at a lookalike host; embeddings unnamed (Workers AI's) or not
    // private; a transcription that is not private.
    #[test]
    fn a_home_reaches_no_model_that_is_not_private() {
        let at = |base: &str, model: &str| json!({ "provider": "openai", "base_url": base, "key": "fragment-model-key", "model": model, "price": { "input": 0.65, "output": 1.45 }, "images": true, "private": true });
        let tinfoil = |model: &str| at("https://inference.tinfoil.sh/v1", model);
        let ok = json!({
            "cheap": tinfoil("deepseek-v4-1-flash"), "medium": tinfoil("glm-5-3"), "fallback": at("https://finite-private.finite.containers.tinfoil.dev/v1", "glm-5-3-flash"), "vision": tinfoil("gemma4-31b"),
            "embeddings": { "provider": "openai", "base_url": "https://inference.tinfoil.sh/v1", "key": "fragment-model-key", "model": "nomic-embed-text", "dimensions": 768, "private": true, "price": { "input": 0.05, "output": 0 } },
            "transcription": { "provider": "openai", "base_url": "https://inference.tinfoil.sh/v1", "key": "fragment-model-key", "model": "whisper-large-v3-turbo", "private": true, "price": { "request": 0 } }
        });
        let checked = |m: &Value| crate::deploy::models_cell(m, false).and_then(|(cell, _)| private_only(&cell));
        checked(&ok).unwrap();
        let mut none_heard = ok.clone();
        none_heard.as_object_mut().unwrap().remove("transcription");
        checked(&none_heard).unwrap();
        let refused = |m: &Value, says: &str| {
            let e = format!("{:#}", checked(m).err().unwrap_or_else(|| panic!("taken: {m}")));
            assert!(e.contains(says), "{says}: {e}");
        };
        let with = |f: &dyn Fn(&mut Value)| {
            let mut m = ok.clone();
            f(&mut m);
            m
        };
        // the models homes ran on before: OpenRouter's, its zero data retention no confidential inference
        let openrouter = json!({ "provider": "openai", "base_url": "https://openrouter.ai/api/v1", "key": "fragment-model-key", "model": "z-ai/glm-5.3-flash", "body": { "provider": { "zdr": true, "max_price": { "prompt": 0.15, "completion": 0.5 } } }, "images": true });
        refused(&with(&|m| ["cheap", "medium", "fallback", "vision"].iter().for_each(|s| m[*s] = openrouter.clone())), "z-ai/glm-5.3-flash at https://openrouter.ai/api/v1, not marked private");
        // one alone, a route's fallback (the cell's own rule says so first)
        refused(&with(&|m| m["fallback"] = openrouter.clone()), "models.slots.fallback: ");
        refused(&with(&|m| m["fallback"] = at("https://api.example.com/v1", "m")), "m at https://api.example.com/v1, marked private");
        refused(&with(&|m| m["cheap"]["private"] = json!(false)), "deepseek-v4-1-flash at https://inference.tinfoil.sh/v1, not marked private");
        for host in ["http://inference.tinfoil.sh/v1", "https://inference.tinfoil.sh.example.com/v1", "https://tinfoil.sh/v1", "https://a.containers.tinfoil.dev.example.com/v1", "https://containers.tinfoil.dev/v1"] {
            refused(&with(&|m| m["medium"]["base_url"] = json!(host)), host);
        }
        refused(&with(&|m| { m.as_object_mut().unwrap().remove("embeddings"); }), "embeddings, unnamed and so the default: a home's every model is private");
        refused(&with(&|m| m["embeddings"]["private"] = json!(false)), "models.embeddings: ");
        refused(&with(&|m| m["embeddings"]["base_url"] = json!("https://api.example.com/v1")), "nomic-embed-text at https://api.example.com/v1");
        refused(&with(&|m| m["transcription"]["private"] = json!(false)), "models.transcription: ");
    }

    // Goal: a home runs its deploy config's private models (Paul,
    // 2026-12-15: "we should have the exact same list of tinfoil models on
    // preview and on TEE"). Valid: preview's shape: its private slots and
    // the routes on them as they are; its Standard route, on a slot that is
    // not private, kept by name, unlabelled, on the default route's slots;
    // vision given another private slot's model in its own place
    // (`models_instead`), or left Finite Private's with its own key; the
    // four slots of before 2026-11-17. Invalid: no models; no private slot;
    // a default that is not private; an instead naming no slot, or a slot
    // that is not private.
    #[test]
    fn a_home_runs_its_deployments_private_models() {
        let tinfoil = |model: &str, fallback: Option<&str>| {
            let mut s = json!({ "provider": "openai", "base_url": "https://inference.tinfoil.sh/v1", "key": "tinfoil", "model": model, "price": { "input": 0.3, "output": 1 }, "images": true, "private": true });
            if let Some(f) = fallback {
                s["fallback"] = json!(f);
            }
            s
        };
        let standard = |model: &str| json!({ "provider": "openai", "base_url": "https://openrouter.ai/api/v1", "key": "openrouter", "model": model, "images": true, "fallback": "cloudflare" });
        let mut cheap = tinfoil("inkling-2-small", Some("vision"));
        cheap["reasoning"] = json!("high");
        cheap["max_tokens"] = json!(32768);
        let finite_private = json!({ "provider": "openai", "base_url": "https://finite-private.finite.containers.tinfoil.dev/v1", "key": "finite-private", "model": "glm-5-3-flash", "images": true, "private": true, "fallback": "fallback" });
        let config = json!({ "name": "preview", "models": {
            "default": "cheap",
            "routes": [
                { "name": "cheap", "label": "Private (recommended)", "slot": "cheap", "vision": "vision", "deep": "private_deep" },
                { "name": "medium", "label": "Standard", "slot": "medium", "vision": "cloudflare", "deep": "standard_deep" },
                { "name": "kimi_private", "label": "Kimi K3.1 Pro (private)", "slot": "kimi_private" }
            ],
            "slots": {
                "cheap": cheap,
                "medium": standard("z-ai/glm-5.3-flash"),
                "private_deep": tinfoil("deepseek-v4-1-flash", Some("cheap")),
                "standard_deep": standard("deepseek/deepseek-v4.1-flash"),
                "fallback": tinfoil("deepseek-v4-1-flash", None),
                "vision": finite_private,
                "cloudflare": { "provider": "workers_ai", "model": "@cf/deepseek-ai/deepseek-v4.1-flash-1017", "images": true },
                "kimi_private": tinfoil("kimi-k3-1-pro", Some("cheap"))
            },
            "embeddings": { "provider": "openai", "base_url": "https://inference.tinfoil.sh/v1", "key": "tinfoil", "model": "nomic-embed-text", "dimensions": 768, "private": true, "price": { "input": 0.05, "output": 0 } },
            "transcription": { "provider": "openai", "base_url": "https://inference.tinfoil.sh/v1", "key": "tinfoil", "model": "whisper-large-v3-turbo", "private": true, "price": { "request": 0.01 } }
        }});
        let m = &config["models"];
        let vision_kimi = BTreeMap::from([("vision".to_string(), "kimi_private".to_string())]);
        let home = private_side(&config, &vision_kimi).unwrap();
        assert_eq!(home["slots"].as_object().unwrap().keys().collect::<Vec<_>>(), ["cheap", "fallback", "kimi_private", "private_deep", "vision"], "its private slots alone");
        assert_eq!(home["slots"]["cheap"], m["slots"]["cheap"], "a private slot as it is");
        assert_eq!(home["routes"][0], m["routes"][0]);
        assert_eq!(home["routes"][1], json!({ "name": "medium", "slot": "cheap", "vision": "vision", "deep": "private_deep" }), "Standard: by its name, unlabelled, on the default's slots");
        assert_eq!(home["routes"][2], m["routes"][2]);
        let mut vision = tinfoil("kimi-k3-1-pro", Some("fallback"));
        vision["price"] = m["slots"]["kimi_private"]["price"].clone();
        assert_eq!(home["slots"]["vision"], vision, "vision runs Kimi, in its own place");
        assert_eq!((&home["default"], &home["embeddings"], &home["transcription"]), (&m["default"], &m["embeddings"], &m["transcription"]));
        // the home's checks take it, every slot calling with the config's Tinfoil key
        let (cell, keys) = crate::deploy::models_cell(&home, false).unwrap();
        private_only(&cell).unwrap();
        assert!(keys.iter().all(|(_, k)| k == "tinfoil"), "{keys:?}");
        // each instead takes the slot as the config wrote it, not as another left it
        // (fallback, taken first, given Kimi's; vision then given fallback's as written)
        let chained = BTreeMap::from([("fallback".to_string(), "kimi_private".to_string()), ("vision".to_string(), "fallback".to_string())]);
        assert_eq!(private_side(&config, &chained).unwrap()["slots"]["vision"]["model"], "deepseek-v4-1-flash");
        // without the instead, vision is Finite Private's, with its own key
        let (_, keys) = crate::deploy::models_cell(&private_side(&config, &BTreeMap::new()).unwrap(), false).unwrap();
        assert!(keys.contains(&("vision".to_string(), "finite-private".to_string())), "{keys:?}");
        // the four slots of before 2026-11-17: medium, not private, runs cheap's
        let four = json!({ "models": { "cheap": tinfoil("deepseek-v4-1-flash", None), "medium": standard("z-ai/glm-5.3-flash"), "fallback": tinfoil("deepseek-v4-1-flash", None), "vision": tinfoil("kimi-k3-1-pro", None), "embeddings": m["embeddings"] } });
        let home = private_side(&four, &BTreeMap::new()).unwrap();
        assert_eq!(home["routes"][1]["slot"], "cheap");
        private_only(&crate::deploy::models_cell(&home, false).unwrap().0).unwrap();

        let refused = |c: &Value, instead: &[(&str, &str)], says: &str| {
            let instead = instead.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
            let e = format!("{:#}", private_side(c, &instead).err().unwrap_or_else(|| panic!("taken: {c}")));
            assert!(e.contains(says), "{says}: {e}");
        };
        refused(&json!({ "name": "preview" }), &[], "names no `models`");
        let mut none = config.clone();
        for s in none["models"]["slots"].as_object_mut().unwrap().values_mut() {
            s.as_object_mut().unwrap().remove("private");
        }
        refused(&none, &[], "none is private");
        let mut standard_first = config.clone();
        standard_first["models"]["default"] = json!("medium");
        refused(&standard_first, &[], "the route medium runs a model that is not private");
        refused(&config, &[("vision", "medium")], "medium is none of the config's private slots");
        refused(&config, &[("vision", "nowhere")], "nowhere is none of the config's private slots");
        refused(&config, &[("sight", "kimi_private")], "models_instead.sight: the config has no such slot");
    }

    // Goal: each key a home's models call with is given once, by the name
    // its deploy config gives it (`model-keys/<name>`), however many slots
    // name it. Invalid: a key not given; one others may read; a name that
    // is no store name (a path).
    #[test]
    fn a_home_calls_each_model_with_the_key_its_config_names() {
        let d = std::env::temp_dir().join(format!("home-keys-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::DirBuilder::new().mode(0o700).create(&d).unwrap();
        write(&d.join("model-keys/tinfoil"), "t\n", true).unwrap();
        let slot = |s: &str, k: &str| (s.to_string(), k.to_string());
        let keys = model_keys(&d, &[slot("cheap", "tinfoil"), slot("vision", "tinfoil")]).unwrap();
        assert_eq!(keys.iter().map(|k| (k.slot.as_str(), k.name.as_str(), k.value.as_str())).collect::<Vec<_>>(), [("cheap", "tinfoil", "t"), ("vision", "tinfoil", "t")]);
        let e = format!("{:#}", model_keys(&d, &[slot("cheap", "tinfoil"), slot("vision", "finite-private")]).err().unwrap());
        assert!(e.contains("models.slots.vision calls with the key finite-private: give it at") && e.contains("model-keys/finite-private"), "{e}");
        assert!(model_keys(&d, &[slot("cheap", "../tinfoil")]).err().unwrap().to_string().contains("is a store name"));
        write(&d.join("model-keys/open"), "o", false).unwrap();
        assert!(format!("{:#}", model_keys(&d, &[slot("cheap", "open")]).err().unwrap()).contains("its owner's alone"));
        // empty or blank: the cell would read no key, and every call fail
        for blank in ["", "\n", "  \n"] {
            write(&d.join("model-keys/blank"), blank, true).unwrap();
            assert!(format!("{:#}", model_keys(&d, &[slot("cheap", "blank")]).err().unwrap()).contains("empty, and models.slots.cheap calls with it"), "{blank:?}");
        }
        // a name the store takes but the home does not seal, or the store does not take
        let long = "k".repeat(devstack::store::NAME_MAX_BYTES + 1);
        for bad in ["TINFOIL_KEY", "-tinfoil", "_tinfoil", long.as_str(), ""] {
            write(&d.join("model-keys").join(if bad.is_empty() { "x" } else { bad }), "t", true).unwrap();
            assert!(model_keys(&d, &[slot("cheap", bad)]).err().unwrap().to_string().contains("is a store name a home seals"), "{bad}");
        }
        fs::remove_dir_all(&d).unwrap();
    }

    // Goal: the home's inputs are what is given from outside, each checked;
    // invalid: a secret an earlier render made here (the home's own now),
    // the counter's file short a field or with one more, an input others
    // may read, the directory others may read.
    #[test]
    fn the_inputs_are_what_is_given_from_outside() {
        use std::os::unix::fs::PermissionsExt as _;
        let d = std::env::temp_dir().join(format!("home-inputs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let put = |name: &str, text: &str| write(&d.join(name), text, true).unwrap();
        fs::DirBuilder::new().mode(0o700).create(&d).unwrap();
        let counter = json!({"bucket": "s3://c", "name": "homes/h/bucket", "region": "us-east-2", "access_key_id": "AKIA", "secret_access_key": "s"});
        put("aws/access-key-id", "AKIA");
        put("aws/secret-access-key", "s");
        put(BUCKET_COUNTER, &counter.to_string());
        checked_inputs(&d).unwrap();
        for name in MADE_HERE_BEFORE {
            put(name, "x");
            let e = checked_inputs(&d).unwrap_err().to_string();
            assert!(e.contains(name) && e.contains("made again"), "{name}: {e}");
            fs::remove_file(d.join(name)).unwrap();
        }
        for bad in [json!({"bucket": "s3://c", "name": "n", "region": "r", "access_key_id": "a"}), json!({"bucket": "c", "name": "n", "region": "r", "access_key_id": "a", "secret_access_key": "s"}), {
            let mut c = counter.clone();
            c["key"] = json!("a seal key made outside");
            c
        }] {
            put(BUCKET_COUNTER, &bad.to_string());
            assert!(checked_inputs(&d).unwrap_err().to_string().contains(BUCKET_COUNTER), "{bad}");
        }
        put(BUCKET_COUNTER, &counter.to_string());
        fs::set_permissions(d.join("aws/access-key-id"), fs::Permissions::from_mode(0o644)).unwrap();
        assert!(checked_inputs(&d).is_err());
        fs::set_permissions(d.join("aws/access-key-id"), fs::Permissions::from_mode(0o600)).unwrap();
        fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(checked_inputs(&d).is_err());
        fs::remove_dir_all(&d).unwrap();
    }

    // Goal: the front door ends TLS with certificates it gets itself by
    // TLS-ALPN-01 (never HTTP-01, never a DNS token), the platform's at
    // its start and a fragment's on demand behind the home's own check, on
    // its encrypted disk; it replaces the forwarded headers.
    #[test]
    fn the_front_door_gets_its_own_certificates() {
        let c: HomeConf = serde_json::from_value(json!({
            "platform_host": "home.example.com", "fragment_suffix": "home.example.com", "models_from": "/preview.jsonc"
        }))
        .unwrap();
        let f = caddyfile(&c);
        assert!(f.contains("home.example.com:443 {") && f.contains("*.home.example.com:443 {"));
        assert_eq!(f.matches("disable_http_challenge").count(), 2);
        assert_eq!(f.matches("on_demand\n").count(), 1, "the fragments' names alone on demand");
        assert!(f.contains("ask http://127.0.0.1:8805/ask") && f.contains("storage file_system /var/lib/fragment-home/caddy"));
        assert!(f.contains("admin off") && f.contains("header_up CF-Connecting-IP {remote_host}") && f.contains("header_up X-Forwarded-Proto https"));
        assert!(!f.contains("dns"), "no DNS challenge, no token");
        assert!(f.contains("handle_path /__door/* {\n\t\treverse_proxy 127.0.0.1:8803"), "the door on the platform's own origin");
        assert!(f.contains("handle_path /__git/* {\n\t\treverse_proxy 127.0.0.1:8792"), "the code store, which the CLI reaches");
        assert_eq!(f.matches("handle_path").count(), 2, "on the platform's host alone, no fragment's");
        assert!(!f.contains("proxy_protocol"), "forwarded untouched: no PROXY header taken");
    }

    // Goal: a wildcard home's front door serves the one certificate its
    // entrypoint names in tls/caddy-tls, for its name and every fragment's:
    // no ACME of Caddy's own, nothing on demand, no ask; without the field,
    // the front door is acme's as before; a wildcard home whose platform
    // host is not its fragments' suffix is refused before anything is made.
    #[test]
    fn a_wildcard_front_door_serves_the_issuers_certificate() {
        let conf = |extra: Value| -> serde_json::Result<HomeConf> {
            let mut c = json!({ "platform_host": "home.example.com", "fragment_suffix": "home.example.com", "models_from": "/preview.jsonc" });
            c.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            serde_json::from_value(c)
        };
        let f = caddyfile(&conf(json!({ "certificate": "wildcard" })).unwrap());
        assert_eq!(f.matches("\timport /var/lib/fragment-home/tls/caddy-tls\n").count(), 2, "both sites, one file");
        assert!(!f.contains("issuer acme") && !f.contains("on_demand") && !f.contains("/ask"), "no certificate of Caddy's own");
        assert!(f.contains("home.example.com:443 {\n\timport") && f.contains("*.home.example.com:443 {\n\timport"));
        assert!(f.contains("admin off") && f.contains("handle_path /__door/* {") && f.contains("header_up CF-Connecting-IP {remote_host}"));
        let acme = caddyfile(&conf(json!({ "certificate": "acme" })).unwrap());
        assert_eq!(caddyfile(&conf(json!({})).unwrap()), acme, "no field: acme's");
        assert_eq!(acme.matches("disable_http_challenge").count(), 2);
        assert!(conf(json!({ "certificate": "dns" })).is_err());
        let apart = conf(json!({ "certificate": "wildcard", "fragment_suffix": "apps.example.com" })).unwrap();
        let err = render(&apart, Path::new("/nonexistent"), Path::new("/nonexistent")).unwrap_err().to_string();
        assert!(err.contains("one name"), "{err}");
    }

    // Goal: a rendered release names no path of the machine that rendered
    // it: its own directory and the fragment tree's become the home's fixed
    // ones in its configs and image files, and the rest is untouched.
    #[test]
    fn a_release_names_no_path_of_the_rendering_machine() {
        let root = std::env::temp_dir().join(format!("home-paths-{}", std::process::id()));
        let (tree, release) = (root.join("tree"), root.join("out/release"));
        fs::create_dir_all(tree.join("cell")).unwrap();
        fs::create_dir_all(release.join("cell/.wrangler/images")).unwrap();
        let (r, t) = (fs::canonicalize(&release).unwrap(), fs::canonicalize(&tree).unwrap());
        let config = format!(r#"{{"dockerfile": "{r}/cell/.wrangler/images/stub.Dockerfile", "context": "{t}/cell/..", "file": "{t}/cell/../images/stub/Dockerfile", "keep": "/elsewhere"}}"#, r = r.display(), t = t.display());
        fs::write(release.join("cell/wrangler.home.jsonc"), &config).unwrap();
        fs::write(release.join("cell/.wrangler/images/stub.Dockerfile"), format!("LABEL dev.fragment.project=\"{}/cell\"\n", r.display())).unwrap();
        in_home_paths(&release, &tree.join("cell")).unwrap();
        let got = fs::read_to_string(release.join("cell/wrangler.home.jsonc")).unwrap();
        assert_eq!(got, r#"{"dockerfile": "/opt/fragment-home/release/cell/.wrangler/images/stub.Dockerfile", "context": "/opt/fragment-home/source", "file": "/opt/fragment-home/source/images/stub/Dockerfile", "keep": "/elsewhere"}"#);
        assert_eq!(fs::read_to_string(release.join("cell/.wrangler/images/stub.Dockerfile")).unwrap(), "LABEL dev.fragment.project=\"/opt/fragment-home/release/cell\"\n");
        fs::remove_dir_all(&root).unwrap();
    }

    // Goal: behind a parent's SNI router, the front door takes the PROXY
    // protocol's client address from the parent's address alone, before
    // its own TLS; an address that is not IPv4 is refused.
    #[test]
    fn behind_a_router_the_client_address_is_the_proxy_protocols() {
        let c: HomeConf = serde_json::from_value(json!({
            "platform_host": "org.homes.example.com", "fragment_suffix": "org.homes.example.com", "models_from": "/preview.jsonc", "proxy_from": "10.1.3.1"
        }))
        .unwrap();
        let f = caddyfile(&c);
        assert!(f.contains("\tservers {\n\t\tlistener_wrappers {\n\t\t\tproxy_protocol {\n\t\t\t\ttimeout 5s\n\t\t\t\tallow 10.1.3.1/32\n\t\t\t}\n\t\t\ttls\n"), "{f}");
        assert!(f.find("servers {").unwrap() < f.find("org.homes.example.com:443 {").unwrap(), "a global option");
        assert!(f.contains("header_up CF-Connecting-IP {remote_host}"));
        for bad in ["10.1.3.0/24", "host", "::1"] {
            assert!(serde_json::from_value::<HomeConf>(json!({ "platform_host": "a", "fragment_suffix": "a", "models_from": "/p", "proxy_from": bad })).is_err(), "{bad}");
        }
    }
}
