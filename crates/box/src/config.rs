//! The box's one config file (`/etc/fragment-box/box.jsonc` by
//! convention): JSON with `//` comments, keys as in `Raw`, checked whole
//! before anything starts, so a box that runs meets nothing malformed
//! later. Secrets are never in it: it names the files that hold them, each
//! owner-only (refused otherwise).
//!
//! ```jsonc
//! {
//!   "state_dir": "/var/lib/fragment-box",
//!   "platform_url": "https://chat.example.net",
//!   "fragments": "apps.example.net",
//!   "door": {
//!     "public_url": "https://door.example.net",
//!     "provider": { "issuer": "https://idp.example.ts.net", "client_id": "…",
//!                   "client_secret_file": "/etc/fragment-box/provider-secret" },
//!     "vouched_domains": ["example.com"]
//!   },
//!   "engine": "/var/lib/sandcastle/engine.sock",
//!   "models": { "cheap": { "provider": "openai", "base_url": "https://…/v1", "key": "model-key", "model": "…" } },
//!   "model_keys": { "model-key": "/etc/fragment-box/model-key" },
//!   "codestore": { "url": "http://127.0.0.1:8792", "org": "fragment-box",
//!                  "key_file": "/etc/fragment-box/codestore-key.pem" },
//!   "connections": { "google": { "client_id": "…",
//!                                "client_secret_file": "/etc/fragment-box/google-oauth-secret" } },
//!   // optional: webhooks from outside, to apps' inboxes alone
//!   "public_inbox": { "url": "https://inbox.example-tailnet.ts.net" },
//!   // optional: the messengers people may use; absent, SimpleX, and
//!   // Slack with the public inbox
//!   "messengers": ["simplex", "slack"],
//!   // optional: agents moving from the old platform (docs/self-host/move-agents.md):
//!   // the box mover's key, and the day unanswered moves end (ms; absent, never)
//!   "migrations": { "mover": "npub1…", "cutoff_ms": 1790000000000 }
//! }
//! ```

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use fragment_identity_door::ProviderFile;
use serde::Deserialize;

/// The config file at most, and each secret file it names.
pub const FILE_BYTES_MAX: u64 = 1 << 20;
/// The most operators a config names beside the box's own key.
pub const OPERATORS_MAX: usize = 16;
/// An OAuth client's id, at most (Salesforce's consumer keys are 85).
pub const CLIENT_ID_MAX_BYTES: usize = 512;

/// The ports the box's services listen on, on loopback: the platform's
/// (its front door, which the TLS proxy in front of the box sends
/// requests to), the identity door's (the same proxy's, for the door's
/// name) and OpenBao's. Nothing but the TLS proxy is ever pointed at the
/// first two.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Ports {
    pub platform: u16,
    pub door: u16,
    pub openbao: u16,
}

impl Default for Ports {
    fn default() -> Ports {
        Ports { platform: 8790, door: 8804, openbao: 8802 }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    state_dir: PathBuf,
    platform_url: String,
    fragments: String,
    door: RawDoor,
    #[serde(default)]
    operators: Vec<String>,
    engine: PathBuf,
    models: serde_json::Value,
    #[serde(default)]
    model_keys: BTreeMap<String, PathBuf>,
    computer_image: Option<String>,
    codestore: RawStore,
    #[serde(default)]
    connections: BTreeMap<String, RawConnection>,
    #[serde(default)]
    ports: Ports,
    public_inbox: Option<RawInbox>,
    messengers: Option<Vec<String>>,
    migrations: Option<Migrations>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawInbox {
    url: String,
}

/// The move from the old platform (docs/migrations.md), when its operator
/// turned it on: the box mover's key (an npub; it holds the key, the box no
/// secret for it), and phase 2's cutoff, ms since the epoch (absent: no
/// phase 2). A box binds the people its roster names by the email its door
/// signed them in with (`binds_by` `email`), always: no one outside it
/// knows its door's WorkOS ids.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Migrations {
    pub mover: String,
    pub cutoff_ms: Option<i64>,
}

/// A connection the box offers (docs/self-host/connections.md): a row the
/// release ships (`deploy/providers/<row>.jsonc`), named by its file, and
/// the org's own OAuth app at that provider.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConnection {
    client_id: String,
    client_secret_file: PathBuf,
    accounts_max: Option<u8>,
    note: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDoor {
    public_url: String,
    provider: ProviderFile,
    #[serde(default)]
    vouched_domains: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStore {
    url: String,
    org: String,
    key_file: PathBuf,
}

/// The code store apps' source lives in (code.storage's contract: the
/// box's own, beside it, or code.storage itself): its API, its org, and
/// the file of the org's signing key (PKCS#8 P-256, in PEM). A box runs
/// no stand-in for one: a config without it is refused.
#[derive(Debug, Clone)]
pub struct Store {
    pub url: String,
    pub org: String,
    pub key_file: PathBuf,
}

/// The box's config, checked.
pub struct Config {
    /// Where everything the box makes lives (`State`), absolute.
    pub state_dir: PathBuf,
    /// The platform's origin, as people's browsers reach it.
    pub platform_url: String,
    /// Fragments are served at `<name>.<fragments>`.
    pub fragments: String,
    pub door_url: String,
    pub provider: ProviderFile,
    pub vouched_domains: Vec<String>,
    /// npubs who may wipe people and grant credit, beside the box's own
    /// operator key (`State::operator_key`).
    pub operators: Vec<String>,
    /// The sandcastle engine's socket: computers are its microVMs.
    pub engine: PathBuf,
    /// The cell's `FRAGMENT_MODELS`, rendered as a deploy renders a
    /// config's (`fragment_devstack::models::cell`), and each slot's key:
    /// its secret's name and the file holding its value.
    pub models: String,
    pub model_keys: Vec<ModelKey>,
    /// Slots left on Workers AI, which no box has: each call to one fails.
    pub workers_ai_slots: Vec<String>,
    /// A registry reference new computers run, pinned by its digest, in
    /// place of the release's own (`Manifest::computer_image`).
    pub computer_image: Option<String>,
    pub codestore: Store,
    /// The connections it offers, by row: each kept in its people's Vaults
    /// and refreshed by the box (FIN-883).
    pub connections: Vec<Connection>,
    pub ports: Ports,
    /// The public inbox (`fragment_devstack::public_inbox`), when its
    /// operator turned it on: off, the box takes nothing from outside its
    /// tailnet.
    pub public_inbox: Option<PublicInbox>,
    /// The messengers its people may use (connectors' ids), as its config
    /// names them, checked, or today's when it names none
    /// (`fragment_devstack::celld::messengers`): its cell's connectors are
    /// the default's of these alone.
    pub messengers: Vec<String>,
    /// The move from the old platform, when its operator turned it on.
    pub migrations: Option<Migrations>,
}

/// A connection the box offers: its row (a file the release ships), the
/// org's OAuth client's id, the file holding its secret, and what the
/// config sets of the row's own (`accounts_max`, `note`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    pub row: String,
    pub client_id: String,
    pub secret_file: PathBuf,
    pub accounts_max: Option<u8>,
    pub note: Option<String>,
}

impl Connection {
    /// Its secret's name in the box's store, as devstack binds a
    /// connection's (`Fleet::connection_secret_values`).
    pub fn secret_name(&self) -> String {
        format!("fragment-{}-oauth-secret", self.row)
    }

    /// Its reference in a deployment's `providers` (devstack::rows), its
    /// secret's name beside its client's id.
    pub fn reference(&self) -> serde_json::Value {
        let mut r = serde_json::json!({ "row": self.row, "key": self.secret_name(), "client_id": self.client_id });
        if let Some(n) = self.accounts_max {
            r["accounts_max"] = n.into();
        }
        if let Some(note) = &self.note {
            r["note"] = note.as_str().into();
        }
        r
    }
}

/// The public inbox: the origin webhook senders reach it at (Tailscale
/// Funnel's name for the box's `inbox` node), which hands each request to
/// the proxy's socket in the state directory (`State::public_inbox`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicInbox {
    pub url: String,
}

/// The public inbox's socket, in the state directory.
pub const PUBLIC_INBOX_SOCKET: &str = "public-inbox.sock";

/// A slot's key: its secret's name in the box's store, and the file the
/// operator keeps its value in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelKey {
    pub slot: String,
    pub name: String,
    pub file: PathBuf,
}

/// A file of the operator's, bounded; holding a secret, owner-only.
pub fn read_file(path: &Path, secret: bool) -> Result<String> {
    use std::os::unix::fs::PermissionsExt as _;
    let meta = std::fs::metadata(path).with_context(|| format!("read {}", path.display()))?;
    anyhow::ensure!(meta.is_file(), "{} is not a file", path.display());
    anyhow::ensure!(meta.len() <= FILE_BYTES_MAX, "{} is past {FILE_BYTES_MAX} bytes", path.display());
    if secret && meta.permissions().mode() & 0o077 != 0 {
        bail!("{} holds a secret and others may read it: chmod 600 it", path.display());
    }
    std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))
}

/// A secret file's value: its text, trimmed, never empty.
pub fn read_secret(path: &Path) -> Result<String> {
    let value = read_file(path, true)?.trim().to_string();
    anyhow::ensure!(!value.is_empty(), "{} is empty", path.display());
    Ok(value)
}

/// A host name as a URL keeps it: lower case labels of letters, digits and
/// `-`, at least two of them, at most 253 bytes.
fn dns_name(name: &str) -> bool {
    name.len() <= 253
        && name.contains('.')
        && name.split('.').all(|l| (1..=63).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && !l.starts_with('-') && !l.ends_with('-'))
}

/// Whether `host` is this machine's own (a box tried on one machine).
fn loopback(host: &str) -> bool {
    host == "localhost" || host.ends_with(".localhost") || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// An origin people reach: https on a name, or http on this machine's own
/// (a box tried on one machine), no path, query or credentials. Its host.
pub(crate) fn origin(field: &str, raw: &str) -> Result<String> {
    let u = url_parts(raw).with_context(|| format!("{field}: {raw:?} is an https:// origin (no path)"))?;
    let (scheme, host) = u;
    match scheme {
        "https" => {}
        "http" if loopback(&host) => {}
        _ => bail!("{field}: {raw:?} is https (http only on this machine's own names: localhost)"),
    }
    Ok(host)
}

/// `scheme://host[:port]` (a trailing `/` allowed): the scheme and the
/// host, lower case.
fn url_parts(raw: &str) -> Option<(&str, String)> {
    let (scheme, rest) = raw.split_once("://")?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.is_empty() || rest.contains(['/', '?', '#', '@']) {
        return None;
    }
    let host = match rest.rsplit_once(':') {
        Some((h, port)) if port.parse::<u16>().is_ok_and(|p| p > 0) => h,
        Some(_) => return None,
        None => rest,
    };
    let host = host.to_ascii_lowercase();
    (dns_name(&host) || loopback(&host)).then_some((scheme, host))
}

/// Whether `host` is one label under `suffix`: an app's address.
fn app_host(host: &str, suffix: &str) -> bool {
    host.strip_suffix(suffix).and_then(|h| h.strip_suffix('.')).is_some_and(|label| !label.is_empty() && !label.contains('.'))
}

impl Config {
    /// The config in the file at `path`, checked; the secret files it names
    /// are read (and so checked) as the box starts.
    pub fn read(path: &Path) -> Result<Config> {
        let text = read_file(path, false)?;
        Config::parse(&text).with_context(|| format!("the box's config, {}", path.display()))
    }

    pub fn parse(text: &str) -> Result<Config> {
        let raw: Raw = serde_json::from_str(&fragment_devstack::strip_comments(text)).context("JSON with // comments, keys as docs/self-host.md's box config names them")?;
        anyhow::ensure!(raw.state_dir.is_absolute(), "state_dir is an absolute path, not {}", raw.state_dir.display());
        anyhow::ensure!(raw.engine.is_absolute(), "engine is the absolute path of the sandcastle engine's socket, not {}", raw.engine.display());
        let platform = origin("platform_url", &raw.platform_url)?;
        let door = origin("door.public_url", &raw.door.public_url)?;
        let fragments = raw.fragments.trim_end_matches('.').to_ascii_lowercase();
        anyhow::ensure!(dns_name(&fragments) || loopback(&fragments), "fragments is the name apps are served under (`<name>.<fragments>`), not {:?}", raw.fragments);
        anyhow::ensure!(platform != door, "the platform and the door are two names: {platform} is both");
        // an app named as the platform's or the door's first label would
        // never be reached: neither is one label under the apps' name
        for (field, host) in [("platform_url", &platform), ("door.public_url", &door)] {
            anyhow::ensure!(!app_host(host, &fragments), "{field}: {host} is an app's address under {fragments}: give it a name outside it");
        }
        fragment_identity_door::Vouched::new(&raw.door.vouched_domains).map_err(|e| anyhow::anyhow!("door.vouched_domains: {e}"))?;
        anyhow::ensure!(raw.operators.len() <= OPERATORS_MAX, "operators: at most {OPERATORS_MAX}");
        for o in &raw.operators {
            anyhow::ensure!(fragment_core::npub::parse(o).is_some(), "operators: {o:?} is no npub");
        }
        let ports = raw.ports;
        let all = [ports.platform, ports.door, ports.openbao];
        for (i, p) in all.iter().enumerate() {
            anyhow::ensure!(*p != 0, "ports: each is a port, 1 to 65535");
            anyhow::ensure!(!all[..i].contains(p), "ports: {p} is named twice");
        }
        let (models, keys) = fragment_devstack::models::cell(&raw.models, false).context("models")?;
        let mut model_keys = vec![];
        for (slot, name) in keys {
            anyhow::ensure!(fragment_devstack::store::valid_name(&name), "models: the slot {slot}'s key {name:?} is a secret's name: 1 to 64 letters, digits, - and _");
            let file = raw.model_keys.get(&name).with_context(|| format!("models: the slot {slot} calls with the key {name:?}: name its file in model_keys"))?;
            anyhow::ensure!(file.is_absolute(), "model_keys.{name}: an absolute path, not {}", file.display());
            model_keys.push(ModelKey { slot, name, file: file.clone() });
        }
        for name in raw.model_keys.keys() {
            anyhow::ensure!(model_keys.iter().any(|k| &k.name == name), "model_keys.{name}: no slot of models calls with it");
        }
        let workers_ai_slots = workers_ai_slots(&models);
        if let Some(image) = &raw.computer_image {
            anyhow::ensure!(pinned_reference(image), "computer_image: a registry reference pinned by its digest (`<name>@sha256:<64 hex>`), or an image the engine holds (`celld-image:<64 hex>`), not {image:?}");
        }
        let s = raw.codestore;
        origin("codestore.url", &s.url).map(drop).or_else(|_| local_origin(&s.url)).context("codestore.url")?;
        anyhow::ensure!(
            fragment_devstack::codestore::valid_org(&s.org),
            "codestore.org: 1 to {} letters, digits, - and _, not {:?}",
            fragment_devstack::codestore::ORG_BYTES_MAX,
            s.org
        );
        anyhow::ensure!(s.key_file.is_absolute(), "codestore.key_file: an absolute path, not {}", s.key_file.display());
        let codestore = Store { url: s.url.trim_end_matches('/').to_string(), org: s.org, key_file: s.key_file };
        let mut connections = Vec::with_capacity(raw.connections.len());
        for (row, c) in raw.connections {
            let field = format!("connections.{row}");
            anyhow::ensure!(row_name(&row), "{field}: a connection is named by its row's file (deploy/providers/<row>.jsonc): lower case letters, digits and -");
            anyhow::ensure!(
                (1..=CLIENT_ID_MAX_BYTES).contains(&c.client_id.len()) && c.client_id.bytes().all(|b| b.is_ascii_graphic()),
                "{field}.client_id: the OAuth app's client id, as its provider shows it (no spaces)"
            );
            anyhow::ensure!(c.client_secret_file.is_absolute(), "{field}.client_secret_file: an absolute path, not {}", c.client_secret_file.display());
            if let Some(n) = c.accounts_max {
                anyhow::ensure!((1..=fragment_core::catalog::ACCOUNTS_MAX).contains(&n), "{field}.accounts_max: 1 to {}", fragment_core::catalog::ACCOUNTS_MAX);
            }
            connections.push(Connection { row, client_id: c.client_id, secret_file: c.client_secret_file, accounts_max: c.accounts_max, note: c.note });
        }
        // one store name, one value: a model key named as a connection's
        // secret would bind two
        for c in &connections {
            anyhow::ensure!(
                !model_keys.iter().any(|k| k.name == c.secret_name()),
                "models: the key {:?} is connections.{}'s secret's name in the box's store: give the model key another name",
                c.secret_name(),
                c.row
            );
        }
        let public_inbox = match raw.public_inbox {
            None => None,
            Some(i) => {
                let host = origin("public_inbox.url", &i.url)?;
                anyhow::ensure!(host != platform && host != door, "public_inbox.url: {host} is the platform's or the door's name: the public inbox has a name of its own (its Tailscale node's)");
                anyhow::ensure!(!app_host(&host, &fragments) && host != fragments, "public_inbox.url: {host} is an app's address under {fragments}: give it a name outside it");
                let socket = raw.state_dir.join(PUBLIC_INBOX_SOCKET);
                anyhow::ensure!(
                    socket.as_os_str().len() <= fragment_devstack::public_inbox::SOCKET_PATH_MAX,
                    "public_inbox: its socket, {}, is longer than a Unix socket's path may be: a shorter state_dir",
                    socket.display()
                );
                // as a browser writes an origin (lower case, no default
                // port), which is how the cell takes `FRAGMENT_INBOX_URL`:
                // any other spelling would stop it serving
                let url = reqwest::Url::parse(&i.url).map(|u| u.origin().ascii_serialization()).context("public_inbox.url")?;
                anyhow::ensure!(fragment_core::frames::is_origin(&url), "public_inbox.url: {:?} is no origin a browser could name", i.url);
                Some(PublicInbox { url })
            }
        };
        let messengers = fragment_devstack::celld::messengers(raw.messengers.as_deref(), public_inbox.is_some())?;
        if let Some(m) = &raw.migrations {
            anyhow::ensure!(fragment_core::npub::parse(&m.mover).is_some(), "migrations.mover: the box mover's key, an npub (`fragment-box mover key`), not {:?}", m.mover);
            anyhow::ensure!(m.cutoff_ms.is_none_or(|c| c > 0), "migrations.cutoff_ms: ms since the epoch, not {:?}", m.cutoff_ms);
        }
        Ok(Config {
            state_dir: raw.state_dir,
            platform_url: raw.platform_url.trim_end_matches('/').to_string(),
            fragments,
            door_url: raw.door.public_url.trim_end_matches('/').to_string(),
            provider: raw.door.provider,
            vouched_domains: raw.door.vouched_domains,
            operators: raw.operators,
            engine: raw.engine,
            models: models.to_string(),
            model_keys,
            workers_ai_slots,
            computer_image: raw.computer_image,
            codestore,
            connections,
            ports,
            public_inbox,
            messengers,
            migrations: raw.migrations,
        })
    }

    /// Where the door listens: loopback, its port.
    pub fn door_listen(&self) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], self.ports.door))
    }
}

/// A row's name, as its file is named (`devstack::rows`).
fn row_name(name: &str) -> bool {
    (1..=64).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// An external store on this machine (`http://127.0.0.1:<port>`): a store
/// the box's operator runs beside it.
fn local_origin(raw: &str) -> Result<()> {
    let (scheme, host) = url_parts(raw).context("an http(s) origin")?;
    anyhow::ensure!(scheme == "http" && loopback(&host), "https, or http on this machine");
    Ok(())
}

/// An image pinned to its content: a registry reference pinned by its
/// digest (`<name>@sha256:<64 lower hex>`), which the engine pulls; or one
/// the engine already holds by celld's content key
/// (`celld-image:<64 lower hex>`), loaded from an image archive.
pub fn pinned_reference(image: &str) -> bool {
    let hex64 = |d: &str| d.len() == 64 && d.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if let Some(key) = image.strip_prefix("celld-image:") {
        return hex64(key);
    }
    image.rsplit_once("@sha256:").is_some_and(|(name, digest)| !name.is_empty() && !name.contains(char::is_whitespace) && hex64(digest))
}

/// The slots a rendered `models` leaves on Workers AI (its `slots`, its
/// embeddings, and a transcription slot named there: one named nowhere
/// transcribes nothing), by name.
fn workers_ai_slots(models: &serde_json::Value) -> Vec<String> {
    let mut found = vec![];
    if let Some(slots) = models.get("slots").and_then(|s| s.as_object()) {
        found.extend(slots.iter().filter(|(_, r)| r["provider"] == "workers_ai").map(|(n, _)| n.clone()));
    }
    let embeddings = fragment_core::embed::EMBEDDINGS;
    match models.get(embeddings) {
        Some(r) if r["provider"] != "workers_ai" => {}
        _ => found.push(embeddings.to_string()),
    }
    let transcription = fragment_core::transcribe::TRANSCRIPTION;
    if models.get(transcription).is_some_and(|r| r["provider"] == "workers_ai") {
        found.push(transcription.to_string());
    }
    found
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const MODELS: &str = r#"{
      "cheap": { "provider": "openai", "base_url": "https://models.example.net/v1", "key": "box-model-key", "model": "m", "price": { "input": 0, "output": 0 } },
      "medium": { "provider": "openai", "base_url": "https://models.example.net/v1", "key": "box-model-key", "model": "m", "price": { "input": 0, "output": 0 } },
      "fallback": { "provider": "openai", "base_url": "https://models.example.net/v1", "key": "box-model-key", "model": "m", "price": { "input": 0, "output": 0 } },
      "vision": { "provider": "openai", "base_url": "https://models.example.net/v1", "key": "box-model-key", "model": "m", "price": { "input": 0, "output": 0 } },
      "transcription": { "provider": "openai", "base_url": "https://models.example.net/v1", "key": "box-model-key", "model": "whisper", "price": { "request": 0 } },
      "embeddings": { "provider": "openai", "base_url": "https://models.example.net/v1", "key": "box-model-key", "model": "bge-m3", "dimensions": 1024, "version": "1", "max_input_tokens": 8192, "price": { "input": 0, "output": 0 } }
    }"#;

    pub(crate) fn config_text(models: &str) -> String {
        format!(
            r#"{{ // a box
              "state_dir": "/var/lib/fragment-box",
              "platform_url": "https://chat.example.net",
              "fragments": "apps.example.net",
              "door": {{ "public_url": "https://door.example.net",
                         "provider": {{ "issuer": "https://idp.example.ts.net", "client_id": "c", "client_secret_file": "/etc/fragment-box/provider-secret" }},
                         "vouched_domains": ["example.com"] }},
              "engine": "/var/lib/sandcastle/engine.sock",
              "models": {models},
              "model_keys": {{ "box-model-key": "/etc/fragment-box/model-key" }},
              "codestore": {{ "url": "http://127.0.0.1:8792", "org": "fragment-box", "key_file": "/etc/fragment-box/codestore-key.pem" }}
            }}"#
        )
    }

    /// Goal: a box's config is read whole, its models rendered as a deploy
    /// renders them, each slot's key by its file, and nothing left on
    /// Workers AI said. Replay: parsed again, the same.
    #[test]
    fn a_boxs_config_reads_whole() {
        for _ in 0..2 {
            let c = Config::parse(&config_text(MODELS)).unwrap();
            assert_eq!((c.platform_url.as_str(), c.fragments.as_str(), c.door_url.as_str()), ("https://chat.example.net", "apps.example.net", "https://door.example.net"));
            assert_eq!(c.ports, Ports::default());
            let slots: Vec<&str> = c.model_keys.iter().map(|k| k.slot.as_str()).collect();
            assert_eq!(slots, ["cheap", "embeddings", "fallback", "medium", "transcription", "vision"]);
            assert!(c.model_keys.iter().all(|k| k.name == "box-model-key" && k.file == Path::new("/etc/fragment-box/model-key")));
            assert!(!c.models.contains("box-model-key"), "the cell's models name no key: {}", c.models);
            assert!(c.workers_ai_slots.is_empty(), "{:?}", c.workers_ai_slots);
            assert_eq!((c.codestore.url.as_str(), c.codestore.org.as_str()), ("http://127.0.0.1:8792", "fragment-box"));
            assert!(c.computer_image.is_none());
        }
        // a slot left unnamed, or on Workers AI, is said, never faked
        let unnamed: String = MODELS.lines().filter(|l| !l.contains("\"fallback\"") && !l.contains("\"vision\"") && !l.contains("\"embeddings\"")).collect::<Vec<_>>().join("\n").replace("\"request\": 0 } },", "\"request\": 0 } }");
        let c = Config::parse(&config_text(&unnamed)).unwrap();
        assert_eq!(c.workers_ai_slots, ["fallback", "vision", "embeddings"]);
        // a transcription slot named nowhere transcribes nothing: none is
        // left on Workers AI; one named on it is said
        let none: String = MODELS.lines().filter(|l| !l.contains("\"transcription\"")).collect::<Vec<_>>().join("\n");
        let c = Config::parse(&config_text(&none)).unwrap();
        assert!(c.workers_ai_slots.is_empty(), "{:?}", c.workers_ai_slots);
        assert_eq!(workers_ai_slots(&serde_json::json!({ "embeddings": { "provider": "openai" }, "transcription": { "provider": "workers_ai" } })), ["transcription"]);
    }

    /// Goal: what a box can't serve, or would serve wrong, is refused before
    /// anything starts, saying what to change.
    #[test]
    fn what_a_box_cannot_serve_is_refused() {
        let ok = config_text(MODELS);
        let refused = |text: String, says: &str| {
            let e = format!("{:#}", Config::parse(&text).err().unwrap_or_else(|| panic!("taken: {text}")));
            assert!(e.contains(says), "{says}: {e}");
        };
        refused(ok.replace("https://chat.example.net", "http://chat.example.net"), "platform_url");
        refused(ok.replace("https://chat.example.net", "https://chat.example.net/app"), "platform_url");
        refused(ok.replace("https://door.example.net", "https://chat.example.net"), "two names");
        refused(ok.replace("https://door.example.net", "https://door.apps.example.net"), "an app's address");
        refused(ok.replace("/var/lib/fragment-box", "fragment-box"), "state_dir");
        refused(ok.replace("/var/lib/sandcastle/engine.sock", "engine.sock"), "engine");
        refused(ok.replace("\"box-model-key\": \"/etc", "\"other-key\": \"/etc"), "model_keys");
        refused(ok.replace("https://models.example.net", "http://127.0.0.1:8080"), "models");
        refused(ok.replace("\"vouched_domains\": [\"example.com\"]", "\"vouched_domains\": [\"github\"]"), "vouched_domains");
        refused(ok.replace("\"engine\"", "\"computer_image\": \"ghcr.io/x/hermes:latest\", \"engine\""), "computer_image");
        refused(ok.replace("\"engine\"", "\"ports\": { \"door\": 8790 }, \"engine\""), "named twice");
        refused(ok.replace("\"engine\"", "\"operators\": [\"alice\"], \"engine\""), "npub");
        refused(ok.replace("\"engine\"", "\"surprise\": 1, \"engine\""), "surprise");
        refused(ok.replace("box-model-key", "provider.prod"), "secret's name");
        // a box runs no stand-in store: no codestore, no box
        let start = ok.find(",\n              \"codestore\"").unwrap();
        let end = ok[start..].find("}\n").unwrap() + start + 1;
        refused(format!("{}{}", &ok[..start], &ok[end..]), "codestore");
        refused(ok.replace("\"org\": \"fragment-box\"", "\"org\": \"a b\""), "codestore.org");
        refused(ok.replace("http://127.0.0.1:8792", "http://store.example.net"), "codestore.url");
        // the public inbox: a name of its own, an origin, nothing else
        let inbox = |url: &str| ok.replace("\"engine\"", &format!("\"public_inbox\": {{ \"url\": \"{url}\" }}, \"engine\""));
        refused(inbox("https://chat.example.net"), "public_inbox.url");
        refused(inbox("https://door.example.net"), "public_inbox.url");
        refused(inbox("https://hooks.apps.example.net"), "public_inbox.url");
        refused(inbox("http://inbox.tailnet.ts.net"), "public_inbox.url");
        refused(inbox("https://inbox.tailnet.ts.net/api"), "public_inbox.url");
        refused(ok.replace("\"engine\"", "\"public_inbox\": { \"url\": \"https://inbox.tailnet.ts.net\", \"open\": true }, \"engine\""), "open");
        refused(inbox("https://inbox.tailnet.ts.net").replace("/var/lib/fragment-box", &format!("/{}", "s".repeat(100))), "public_inbox");
        assert_eq!(Config::parse(&ok).unwrap().public_inbox, None, "off unless named");
        assert_eq!(Config::parse(&inbox("https://inbox.tailnet.ts.net/")).unwrap().public_inbox, Some(PublicInbox { url: "https://inbox.tailnet.ts.net".into() }));
        // other spellings of that origin are taken as a browser writes it,
        // which is how the cell takes it (fragment_core::frames::is_origin)
        for spelled in ["https://Inbox.Tailnet.ts.net", "https://inbox.tailnet.ts.net:443", "https://INBOX.tailnet.ts.net:443/"] {
            let url = Config::parse(&inbox(spelled)).unwrap().public_inbox.unwrap().url;
            assert_eq!(url, "https://inbox.tailnet.ts.net", "{spelled}");
            assert!(fragment_core::frames::is_origin(&url), "{url}");
        }
        assert_eq!(Config::parse(&inbox("https://inbox.tailnet.ts.net:8443")).unwrap().public_inbox.unwrap().url, "https://inbox.tailnet.ts.net:8443", "a port of its own is kept");
        // on one machine, http on its own names
        let local = ok.replace("https://chat.example.net", "http://chat.localhost:9790").replace("https://door.example.net", "http://door.localhost:9804");
        assert_eq!(Config::parse(&local).unwrap().platform_url, "http://chat.localhost:9790");
        let pinned = ok.replace("\"engine\"", &format!("\"computer_image\": \"ghcr.io/x/hermes@sha256:{}\", \"engine\"", "a".repeat(64)));
        assert!(Config::parse(&pinned).unwrap().computer_image.is_some());
        let held = ok.replace("\"engine\"", &format!("\"computer_image\": \"celld-image:{}\", \"engine\"", "b".repeat(64)));
        assert!(Config::parse(&held).unwrap().computer_image.is_some());
        refused(ok.replace("\"engine\"", "\"computer_image\": \"celld-image:abc\", \"engine\""), "computer_image");
    }

    /// Goal: a config's connections are read as named (FIN-883), and a
    /// name no row's file could have, a client id with a space, a relative
    /// secret file, an `accounts_max` past the catalog's, or a field it
    /// does not know is refused, saying which.
    #[test]
    fn connections_are_read_and_their_mistakes_refused() {
        let with = |block: &str| config_text(MODELS).replace("\"engine\"", &format!("\"connections\": {block}, \"engine\""));
        let c = Config::parse(&with(r#"{ "google": { "client_id": "123-abc.apps.googleusercontent.com", "client_secret_file": "/etc/fragment-box/google-oauth-secret", "accounts_max": 2 },
                                         "slack-user": { "client_id": "1234.5678", "client_secret_file": "/etc/fragment-box/slack", "note": "Ask IT first." } }"#)).unwrap();
        let rows: Vec<&str> = c.connections.iter().map(|c| c.row.as_str()).collect();
        assert_eq!(rows, ["google", "slack-user"]);
        assert_eq!(c.connections[0].reference(), serde_json::json!({ "row": "google", "key": "fragment-google-oauth-secret", "client_id": "123-abc.apps.googleusercontent.com", "accounts_max": 2 }));
        assert_eq!(c.connections[1].reference()["note"], "Ask IT first.");
        assert!(Config::parse(&config_text(MODELS)).unwrap().connections.is_empty(), "none named: none");
        let refused = |block: &str, says: &str| {
            let e = format!("{:#}", Config::parse(&with(block)).err().unwrap_or_else(|| panic!("taken: {block}")));
            assert!(e.contains(says), "{says}: {e}");
        };
        refused(r#"{ "Google": { "client_id": "x", "client_secret_file": "/s" } }"#, "connections.Google");
        refused(r#"{ "../google": { "client_id": "x", "client_secret_file": "/s" } }"#, "row's file");
        refused(r#"{ "google": { "client_id": "x y", "client_secret_file": "/s" } }"#, "client_id");
        refused(r#"{ "google": { "client_id": "", "client_secret_file": "/s" } }"#, "client_id");
        refused(r#"{ "google": { "client_id": "x", "client_secret_file": "secrets/g" } }"#, "absolute path");
        refused(r#"{ "google": { "client_id": "x", "client_secret_file": "/s", "accounts_max": 0 } }"#, "accounts_max");
        refused(r#"{ "google": { "client_id": "x", "client_secret_file": "/s", "accounts_max": 26 } }"#, "accounts_max");
        refused(r#"{ "google": { "client_id": "x", "client_secret": "inline" } }"#, "client_secret");
        // a model key may not take a connection's secret's store name
        let clash = with(r#"{ "google": { "client_id": "x", "client_secret_file": "/s" } }"#).replace("box-model-key", "fragment-google-oauth-secret");
        let e = format!("{:#}", Config::parse(&clash).err().unwrap());
        assert!(e.contains("fragment-google-oauth-secret") && e.contains("another name"), "{e}");
    }

    /// Goal (FIN-1289): the org's admin says which messengers its people
    /// may use. Valid: no `messengers`, as on every box before it, is
    /// today's (SimpleX, and Slack with the public inbox), so nothing a
    /// client uses disappears on an upgrade; named, those alone, `[]` none.
    /// Invalid: a name no messenger has, one named twice, Telegram, and
    /// Slack without the public inbox, each refused saying what to change.
    /// Replay: parsed again, the same.
    #[test]
    fn messengers_are_the_admins_to_name() {
        let ok = config_text(MODELS);
        let inbox = |text: &str| text.replace("\"engine\"", "\"public_inbox\": { \"url\": \"https://inbox.tailnet.ts.net\" }, \"engine\"");
        let named = |text: &str, list: &str| text.replace("\"engine\"", &format!("\"messengers\": {list}, \"engine\""));
        for _ in 0..2 {
            assert_eq!(Config::parse(&ok).unwrap().messengers, ["simplex"], "unnamed, no public inbox: SimpleX alone");
            assert_eq!(Config::parse(&inbox(&ok)).unwrap().messengers, ["simplex", "slack"], "unnamed, with it: Slack too");
            assert_eq!(Config::parse(&named(&inbox(&ok), r#"["slack"]"#)).unwrap().messengers, ["slack"], "SimpleX turned off");
            assert_eq!(Config::parse(&named(&ok, r#"["simplex"]"#)).unwrap().messengers, ["simplex"]);
            assert!(Config::parse(&named(&ok, "[]")).unwrap().messengers.is_empty(), "none");
        }
        let refused = |text: String, says: &str| {
            let e = format!("{:#}", Config::parse(&text).err().unwrap_or_else(|| panic!("taken: {text}")));
            assert!(e.contains(says), "{says}: {e}");
        };
        refused(named(&ok, r#"["signal"]"#), "messengers: \"signal\" is none of simplex, telegram, slack");
        refused(named(&ok, r#"["simplex", "simplex"]"#), "messengers: simplex is named twice");
        refused(named(&inbox(&ok), r#"["telegram"]"#), "messengers: Telegram doesn't run on a box yet");
        refused(named(&ok, r#"["slack"]"#), "messengers: slack needs public_inbox, since its events come in through it");
        refused(named(&ok, r#""simplex""#), "JSON");
    }

    /// Goal: the move from the old platform is off until the box's admin
    /// names the box mover's key; its cutoff is theirs to give or leave out.
    /// Invalid: a key that is no npub, a cutoff before the epoch, a key the
    /// move doesn't read. Replay: parsed again, the same.
    #[test]
    fn the_move_is_the_admins_to_turn_on() {
        let ok = config_text(MODELS);
        let npub = fragment_core::npub::encode(&"ab".repeat(32));
        let moving = |m: &str| ok.replace("\"engine\"", &format!("\"migrations\": {m}, \"engine\""));
        for _ in 0..2 {
            assert_eq!(Config::parse(&ok).unwrap().migrations, None, "unnamed: no move");
            let m = Config::parse(&moving(&format!(r#"{{ "mover": "{npub}" }}"#))).unwrap().migrations;
            assert_eq!(m, Some(Migrations { mover: npub.clone(), cutoff_ms: None }), "no cutoff: no phase 2");
            let m = Config::parse(&moving(&format!(r#"{{ "mover": "{npub}", "cutoff_ms": 1790000000000 }}"#))).unwrap().migrations;
            assert_eq!(m.and_then(|m| m.cutoff_ms), Some(1_790_000_000_000));
        }
        let refused = |text: String, says: &str| {
            let e = format!("{:#}", Config::parse(&text).err().unwrap_or_else(|| panic!("taken: {text}")));
            assert!(e.contains(says), "{says}: {e}");
        };
        refused(moving(r#"{ "mover": "alice" }"#), "migrations.mover: the box mover's key, an npub (`fragment-box mover key`)");
        refused(moving(&format!(r#"{{ "mover": "{npub}", "cutoff_ms": 0 }}"#)), "migrations.cutoff_ms: ms since the epoch");
        refused(moving(&format!(r#"{{ "mover": "{npub}", "binds_by": "workos" }}"#)), "JSON");
        refused(moving("{}"), "JSON");
    }

    /// Goal: a secret file others may read is refused; one of the owner's
    /// alone is read, trimmed.
    #[test]
    fn secret_files_are_the_owners_alone() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::env::temp_dir().join(format!("box-secret-{}", fragment_devstack::random_hex(6)));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("key");
        std::fs::write(&f, "sk-test\n").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(read_secret(&f).unwrap_err().to_string().contains("chmod 600"));
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(read_secret(&f).unwrap(), "sk-test");
        std::fs::write(&f, " \n").unwrap();
        assert!(read_secret(&f).unwrap_err().to_string().contains("empty"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
