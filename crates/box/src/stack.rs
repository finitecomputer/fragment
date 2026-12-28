//! `fragment-box run`: the box's stack, in the foreground of the unit that
//! runs it. What `cargo xtask dev --runtime celld --real-agent` runs, from a
//! release and a config instead of a checkout, with no dev stand-ins:
//!
//! - OpenBao, the node's secrets backend, on loopback (seam 12);
//! - the identity door in front of the config's OpenID Connect provider,
//!   on loopback, reached at its public URL (seam 4);
//! - nothing of the code store's: it is the config's, a service of its own
//!   (seam 5);
//! - `celld dev` on the release's cell, its computers on the box's
//!   sandcastle engine (seams 1 and 2), behind the front door on the
//!   platform's port, and its SimpleX doors (cell/door.mjs) there too, one
//!   `lite` VM each, when its release names their image (`door_image`).
//!
//! Nothing a box serves is faked: sign-in is the provider's, the models are
//! the config's (a slot left on Workers AI fails, as no box has it), there
//! is no Stripe, and mail fails as celld has no mailer. Apps' jobs reach
//! public addresses only, twice over: the cell's local egress
//! (`FRAGMENT_EGRESS_LOCAL`) is never on, so a job's fetch of a private or
//! loopback address by name or number is refused before it is made; and
//! celld runs public-only egress (`egress_settings`), so a public name that
//! resolves to the box's own addresses is refused where it is dialed. The
//! box's own services the cell calls (the door, the code store, the
//! platform, the models) are opened to it by host and port alone.
//!
//! Everything it makes lives in the config's state directory (`State`),
//! never in the release: a new release, or the one before, runs on the same
//! data.

use std::fs;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use fragment_devstack as devstack;
use serde_json::json;

use fragment_core::computer::{ALARM_WALL_MS, SAVE_DEADLINE_MS, START_DEADLINE_MS};

use crate::config::{read_secret, Config};
use crate::release::Release;

/// The cell's client at the door: its `WORKOS_CLIENT`.
pub const DOOR_CLIENT: &str = "client_fragment_box";
/// The image new computers are pinned to, by its name in the node's config.
pub const COMPUTER_IMAGE: &str = "hermes";
/// How long a start may take: a first start pulls the agents' image (a few
/// GB) over the box's line, and a start cut short pulls again, so the bound
/// is a safety net, not a limit: the node says each minute it is still
/// starting (`devstack::celld::start_within`).
pub const READY_WITHIN: Duration = Duration::from_secs(24 * 3600);
/// How often a fragment's pins are checked against its store: the cell's
/// own default, as on a Cloudflare deployment.
const POLL_INTERVAL_S: u32 = 300;
/// A failed job step's first retry: the cell's own default.
const JOB_RETRY_DELAY_S: u32 = 10;
/// A new person's plan: a seat, with the month's included credit (no box
/// sells seats: it has no Stripe).
const DEFAULT_PLAN: &str = "seat";

/// The box's state directory and what it holds, each made on first use and
/// the owner's alone (0700; each secret 0600):
///
/// - `secrets/`: the host secret, which seals every person's Vault; the
///   operator key; the door's secret and its client's;
/// - `openbao/`: OpenBao's data and its seal key;
/// - `node/`: the cell's project as celld runs it, every person's data in
///   `node/.celld/dev`, the release's cell linked in as `node/cell`;
/// - `logs/`: each start's node log;
/// - `public-inbox.sock`: the public inbox's socket, while the box runs with
///   one (`config::PublicInbox`);
/// - `run.lock`: held by the one `run` on it (`hold_run`).
///
/// Back all of it up, with the box stopped. Only `logs/` can be lost.
pub struct State {
    pub root: PathBuf,
}

impl State {
    pub fn secrets(&self) -> PathBuf {
        self.root.join("secrets")
    }
    pub fn openbao(&self) -> PathBuf {
        self.root.join("openbao")
    }
    pub fn node(&self) -> PathBuf {
        self.root.join("node")
    }
    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }
    pub fn operator_key(&self) -> PathBuf {
        self.secrets().join("operator-key")
    }
    pub fn public_inbox(&self) -> PathBuf {
        self.root.join(crate::config::PUBLIC_INBOX_SOCKET)
    }

    pub fn run_lock(&self) -> PathBuf {
        self.root.join("run.lock")
    }

    /// One `run` at a time on this state (FIN-1069): its lock, held while
    /// the returned file is, or why not. A second run beside a running box
    /// would share its data (a second OpenBao and celld on it), and its
    /// cleanup removes every computer on the engine named for this state's
    /// node: the running box's. So it is refused before anything starts or
    /// is armed to clean up, never waited on. The lock goes with its
    /// process however it ends, so a start after a crash takes it; its
    /// file is closed across exec, so celld and OpenBao never hold it.
    pub fn hold_run(&self) -> Result<fs::File> {
        let path = self.run_lock();
        let f = fs::OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(&path).with_context(|| format!("open {}", path.display()))?;
        match f.try_lock() {
            Ok(()) => Ok(f),
            Err(fs::TryLockError::WouldBlock) => anyhow::bail!(
                "another fragment-box runs on {} (it holds {}): two would share its data and its computers. Stop, start and restart Fragment with systemctl",
                self.root.display(),
                path.display()
            ),
            Err(fs::TryLockError::Error(e)) => Err(e).with_context(|| format!("lock {}", path.display())),
        }
    }

    /// Makes its directories, refusing a state directory inside a release
    /// (the release is replaced whole by the next one), and one that others
    /// may read.
    pub fn prepare(&self, release: &Release) -> Result<()> {
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
        let mut dirs = fs::DirBuilder::new();
        dirs.recursive(true).mode(0o700);
        dirs.create(&self.root).with_context(|| format!("make {}", self.root.display()))?;
        outside_releases(&self.root, release)?;
        // its owner alone runs on it: another user (root, by sudo) would
        // leave files there its owner can't open, its run's lock among them
        let me = fs::metadata("/proc/self").context("this process's user")?.uid();
        owned_by(&self.root, fs::metadata(&self.root)?.uid(), me)?;
        let mode = fs::metadata(&self.root)?.permissions().mode();
        anyhow::ensure!(mode & 0o077 == 0, "state_dir {} is open to others (mode {:o}): chmod 700 it, its owner the box's user", self.root.display(), mode & 0o777);
        for dir in [self.secrets(), self.openbao(), self.node(), self.logs()] {
            dirs.create(&dir).with_context(|| format!("make {}", dir.display()))?;
        }
        Ok(())
    }

    /// A secret the box makes for itself (`make`), kept in `secrets/<name>`
    /// (0600) from its first start on: restarts and new releases keep
    /// every Vault, repo and sign-in readable.
    pub fn secret(&self, name: &str, make: impl FnOnce() -> String) -> Result<String> {
        use std::io::Write as _;
        let path = self.secrets().join(name);
        match read_secret(&path) {
            Ok(s) => return Ok(s),
            Err(_) if !path.exists() => {}
            Err(e) => return Err(e),
        }
        let value = make().trim().to_string();
        let mut f = fs::OpenOptions::new().create_new(true).write(true).mode(0o600).open(&path).with_context(|| format!("make {}", path.display()))?;
        f.write_all(value.as_bytes())?;
        f.sync_all()?;
        // as every later start reads it: trimmed
        Ok(value)
    }
}

/// Refuses to run on a state directory whose owner (`owner`) isn't the user
/// this runs as (`me`).
fn owned_by(root: &Path, owner: u32, me: u32) -> Result<()> {
    anyhow::ensure!(
        owner == me,
        "state_dir {} belongs to user {owner}, and this runs as user {me}: run Fragment as its owner, the service's user (systemctl), never as another or as root, whose files there its owner couldn't open",
        root.display()
    );
    Ok(())
}

/// Refuses a state directory that is, by any path (a link included), inside
/// a release or the directory releases are kept in: a release is replaced
/// whole, and its data would go with it.
fn outside_releases(root: &Path, release: &Release) -> Result<()> {
    let real = fs::canonicalize(root).with_context(|| format!("resolve {}", root.display()))?;
    let releases = release.dir.parent().unwrap_or(&release.dir);
    anyhow::ensure!(
        !real.starts_with(&release.dir) && !real.starts_with(releases),
        "state_dir {} is inside {} (as {}): the box's data lives outside every release",
        root.display(),
        releases.display(),
        real.display()
    );
    Ok(())
}

/// The release's cell as the box's node runs it, in `node`: `node/cell`,
/// a link to the release's cell (celld runs a project's own files alone,
/// and keeps its state beside its config, so the node is a project of the
/// box's that links the release in); and its configs, each path under
/// `cell/` (its entry, its admin Worker's, its disks' cleaner Worker's,
/// its assets), its build step
/// dropped (the release is built), and the computers' images left to the
/// stack (`Fleet::images`). The release itself is only read.
pub fn write_project(release: &Release, node: &Path) -> Result<()> {
    let cell = release.cell();
    let under = |rel: &str| -> Result<String> {
        anyhow::ensure!(!rel.starts_with('/') && !rel.split('/').any(|p| p == ".."), "the release's config names {rel:?}, outside its cell");
        anyhow::ensure!(cell.join(rel).exists(), "the release has no {} (its config names it)", cell.join(rel).display());
        Ok(format!("{RELEASE_LINK}/{rel}"))
    };
    let mut config = devstack::read_config(&cell)?;
    let obj = config.as_object_mut().context("a wrangler config is an object")?;
    obj.remove("build");
    let main = obj.get("main").and_then(|m| m.as_str()).context("the cell's config names its entry")?.to_string();
    obj.insert("main".into(), json!(under(&main)?));
    let assets = obj.get("assets").and_then(|a| a["directory"].as_str()).context("the cell's config names its assets")?.to_string();
    obj["assets"]["directory"] = json!(under(&assets)?);
    let containers = obj.get_mut("containers").and_then(|c| c.as_array_mut()).context("the cell's config names its containers")?;
    anyhow::ensure!(containers.iter().any(|c| c["class_name"] == devstack::COMPUTER_CLASS), "the cell's config has the computers' class");
    // each class's images are the release's pinned ones (`plan`), never a
    // build; a release packed before doors has no doors' class
    for c in containers.iter_mut().filter(|c| c["class_name"] == devstack::COMPUTER_CLASS || c["class_name"] == devstack::DOOR_CLASS) {
        c["images"] = json!({});
    }
    let mut admin = devstack::read_admin_config(&cell)?;
    let admin_main = admin["main"].as_str().context("the admin Worker's config names its entry")?.to_string();
    admin["main"] = json!(under(&admin_main)?);
    let mut cleaner = devstack::read_cleaner_config(&cell)?;
    let cleaner_main = cleaner["main"].as_str().context("the cleaner Worker's config names its entry")?.to_string();
    cleaner["main"] = json!(under(&cleaner_main)?);
    // the link, replaced in one step (a new link renamed over it)
    let link = node.join(RELEASE_LINK);
    let tmp = node.join(format!(".{RELEASE_LINK}.new"));
    let _ = fs::remove_file(&tmp);
    std::os::unix::fs::symlink(&cell, &tmp).with_context(|| format!("link {}", tmp.display()))?;
    fs::rename(&tmp, &link).with_context(|| format!("move {} to {}", tmp.display(), link.display()))?;
    fs::write(node.join("wrangler.jsonc"), serde_json::to_string_pretty(&config)?)?;
    fs::write(node.join(devstack::ADMIN_CONFIG), serde_json::to_string_pretty(&admin)?)?;
    fs::write(node.join(devstack::CLEANER_CONFIG), serde_json::to_string_pretty(&cleaner)?)?;
    Ok(())
}

/// The node's link to the release's cell (`write_project`).
pub const RELEASE_LINK: &str = "cell";

/// The computer image as the node's config names it: the config's pinned
/// reference, or else the release's, which the engine pulls once by its
/// digest and keeps. Never a Dockerfile: a box builds nothing.
pub fn computer_image(release: &Release, config: &Config) -> Result<serde_json::Value> {
    let image = config.computer_image.as_deref().or(release.manifest.computer_image.as_deref()).with_context(|| {
        format!("release {} names no agents' image (it was packed before releases named one): name one in the config's computer_image", release.manifest.version)
    })?;
    Ok(json!({ "image": image }))
}

/// The SimpleX doors' image as the node's config names it: the release's
/// pinned reference (`Manifest::door_image`), which the engine pulls once
/// by its digest and keeps; none in a release packed before releases named
/// one, which runs no doors. Never a Dockerfile: a box builds nothing.
pub fn door_image(release: &Release) -> Option<serde_json::Value> {
    release.manifest.door_image.as_ref().map(|image| json!({ "image": image }))
}

/// What the box binds and runs, every file it reads read: the deployment
/// (`devstack::Fleet`) less where its secrets are kept, which OpenBao,
/// started after, decides.
pub struct Plan {
    pub fleet: devstack::Fleet,
    pub door: fragment_identity_door::Config,
}

/// What a box offers of connections (`connections`): its catalog's JSON
/// (none: it offers none), and each row's client secret, by row.
pub type Offered = (Option<String>, Vec<(String, String)>);

/// The connections the box offers (FIN-883; docs/self-host/connections.md):
/// the catalog of the rows its config names, each as the release ships it
/// (`deploy/providers/<row>.jsonc`, devstack::rows) with the org's client's
/// id in it, checked as the cell reads one; and each client's secret, read
/// from its file. None and none: it offers none. Their tokens are kept in
/// their people's Vaults (`FRAGMENT_CONNECTION_TOKENS=vault`), since the
/// door has no Pipes.
pub fn connections(config: &Config, release: &Release) -> Result<Offered> {
    if config.connections.is_empty() {
        return Ok((None, vec![]));
    }
    let references: Vec<serde_json::Value> = config.connections.iter().map(crate::config::Connection::reference).collect();
    let mut rows = devstack::rows::resolved(&references, &release.dir).with_context(|| format!("connections: release {} ships no such row", release.manifest.version))?;
    for (row, c) in rows.iter_mut().zip(&config.connections) {
        let o = row.as_object_mut().context("a row is an object")?;
        // its secret is bound by its name, never written into the catalog
        o.remove("key");
        anyhow::ensure!(o.get("kind").and_then(serde_json::Value::as_str) == Some("connection"), "connections.{}: the row is no connection", c.row);
    }
    let catalog = serde_json::Value::Array(rows).to_string();
    fragment_core::catalog::Catalog::parse(&catalog).map_err(|e| anyhow::anyhow!("connections: {e}"))?;
    let mut secrets = Vec::with_capacity(config.connections.len());
    for c in &config.connections {
        let secret = read_secret(&c.secret_file).with_context(|| format!("connections.{}.client_secret_file", c.row))?;
        // OpenBao takes a value of this at most; an OAuth client's secret is far less
        anyhow::ensure!(
            secret.len() <= devstack::openbao::VALUE_BYTES_MAX && !secret.contains(['\n', '\r']),
            "connections.{}.client_secret_file: {} holds no client secret (one line, at most {} bytes)",
            c.row,
            c.secret_file.display(),
            devstack::openbao::VALUE_BYTES_MAX
        );
        secrets.push((c.row.clone(), secret));
    }
    Ok((Some(catalog), secrets))
}

/// The box's deployment, from its config and release, its own secrets made
/// on first use (`State::secret`).
pub fn plan(config: &Config, release: &Release, state: &State) -> Result<Plan> {
    let vouched = fragment_identity_door::Vouched::new(&config.vouched_domains).map_err(|e| anyhow::anyhow!("door.vouched_domains: {e}"))?;
    let provider = config.provider.read(&vouched).map_err(|e| anyhow::anyhow!("door.provider: {e}"))?;
    let door_secret = state.secret("door-secret", || devstack::random_hex(32))?;
    let client_secret = state.secret("door-client-secret", || devstack::random_hex(32))?;
    let client = fragment_identity_door::Client::with_secret(DOOR_CLIENT, &client_secret, &[&format!("{}/auth/callback", config.platform_url)]).map_err(|e| anyhow::anyhow!("the door's client: {e}"))?;
    let door = fragment_identity_door::Config::new(config.door_listen(), &config.door_url, door_secret.into_bytes(), provider, vouched, vec![client]).map_err(|e| anyhow::anyhow!("door: {e}"))?;
    let store_key = store_key(config)?;
    let operator = state.secret("operator-key", || fragment_nip98::Keys::generate().secret_hex())?;
    let operator = fragment_nip98::Keys::from_secret_hex(operator.trim()).with_context(|| format!("{} holds an operator key (64 hex)", state.operator_key().display()))?;
    let operators: Vec<String> = std::iter::once(fragment_core::npub::encode(operator.pubkey_hex())).chain(config.operators.iter().cloned()).collect();
    let mut model_keys = vec![];
    for k in &config.model_keys {
        let value = read_secret(&k.file).with_context(|| format!("model_keys.{}", k.name))?;
        model_keys.push(devstack::ModelKey { slot: k.slot.clone(), name: k.name.clone(), value });
    }
    let (providers, connection_secret_values) = connections(config, release)?;
    let fleet = devstack::Fleet {
        host_secret: state.secret("host-secret", || devstack::random_hex(32))?,
        codestorage_org: config.codestore.org.clone(),
        codestorage_key_pem: store_key,
        codestorage_url: config.codestore.url.clone(),
        host_suffix: config.fragments.clone(),
        host_label_suffix: None,
        poll_interval_s: POLL_INTERVAL_S,
        // never on a box: apps' jobs reach public addresses only
        egress_local: false,
        job_retry_delay_s: JOB_RETRY_DELAY_S,
        upload_max_bytes: None,
        // the AI binding (celld's refuses each call): every slot the config
        // names runs on its own endpoint
        ai_url: None,
        ai_gateway: None,
        models: Some(config.models.clone()),
        model_keys,
        // the Email binding: celld has no mailer, so a send fails
        mail_url: None,
        mail_from: None,
        default_plan: Some(DEFAULT_PLAN.into()),
        // its client pays each model provider directly: a person's credit
        // is spent at the provider's price, with no hosted fee or margin
        prices: fragment_core::price::Prices::List,
        // its fragments shared as each owner sets them (a private home's
        // shares nothing beyond its members: xtask's home render)
        shareable: fragment_core::permit::Shareable::AsSet,
        delivery_retry_s: None,
        workos: Some(devstack::WorkOsVars { client_id: DOOR_CLIENT.into(), api_key: client_secret, api_url: Some(config.door_url.clone()) }),
        stripe: None,
        observability: None,
        private_homes: None,
        platform_url: config.platform_url.clone(),
        deploy_id: Some(release.manifest.version.clone()),
        // the CLI release it was packed with: its `/cli/` install's
        cli_version: release.manifest.cli.clone(),
        operators: Some(operators.join(",")),
        allowed_emails: None,
        // the move from the old platform, when the config turns it on: its
        // roster names people by the email the door signs them in with
        migrations: config.migrations.as_ref().map(|m| devstack::Migrations { mover: m.mover.clone(), cutoff_ms: m.cutoff_ms, by_email: true }),
        signins_pending_max: None,
        cli_begins_per_ip_minute: None,
        test_secret: None,
        computer_image: Some(COMPUTER_IMAGE.into()),
        images: vec![(COMPUTER_IMAGE.into(), computer_image(release, config)?)],
        // SimpleX doors, one always-on `lite` VM (256 MiB of the engine's
        // budget) per person who links SimpleX, on its release's image
        door_image: door_image(release),
        computer_snapshots: false,
        computers: true,
        doors: release.manifest.door_image.is_some(),
        computer_internet: true,
        door_internet: true,
        // the krun engine answers each intercepted name itself, at an
        // address of its own: nothing to pin (docs/computers.md, "The
        // platform's names")
        computer_pin: None,
        computer_unsaved_max_ms: None,
        computer_disks: None,
        // the connections its config names, their tokens in their people's
        // Vaults: the door has no Pipes
        providers,
        operator_key_values: vec![],
        connection_secret_values,
        connection_tokens: Some("vault".into()),
        swap_upstream: None,
        // the messengers its config allows (Slack only with the public
        // inbox, its events' one way in), checked as it was read
        connectors: Some(devstack::celld::connectors(&config.messengers)),
        inbox_url: config.public_inbox.as_ref().map(|p| p.url.clone()),
        embedded_by: None,
        home_of: None,
        // set once OpenBao runs (`run`)
        secrets: devstack::Secrets::Vars,
    };
    Ok(Plan { fleet, door })
}

/// The code store's org key, read from its file and checked as the cell
/// signs with it: a P-256 key in PKCS#8 PEM.
fn store_key(config: &Config) -> Result<String> {
    let pem = read_secret(&config.codestore.key_file).context("codestore.key_file")?;
    fragment_core::codestorage::OrgKey::from_pem(&pem).map_err(|e| anyhow::anyhow!("codestore.key_file {}: {e}", config.codestore.key_file.display()))?;
    Ok(pem)
}

/// Whether the code store at `url` answers: its repos' list, asked with no
/// token, which a store refuses (401) once it serves. Any HTTP answer will
/// do; no answer at all is the store missing or down.
fn store_answers(url: &str) -> Result<()> {
    let http = reqwest::blocking::Client::builder().timeout(Duration::from_secs(10)).build()?;
    http.get(format!("{url}/api/repos"))
        .send()
        .map(drop)
        .with_context(|| format!("codestore.url {url} does not answer: start the code store (install.md Step 6), or name the one that runs"))
}

/// How long a start waits for the engine to answer its health. The
/// engine's unit starts before Fragment's (install.md Step 11, `After=`),
/// but it answers only once it is ready: on a fresh box, or after a
/// reboot, Fragment's first start can come first, finding no socket yet,
/// one this user may not open yet, or an earlier run's, refusing.
pub const ENGINE_WAIT: Duration = Duration::from_secs(60);

/// `answers` asked until it answers, for `bound` at most, saying so when
/// it has to wait (with what it said first) and once it answered. Past the
/// bound, what it says last.
fn until_answers(bound: Duration, mut answers: impl FnMut() -> Result<()>) -> Result<()> {
    let t0 = std::time::Instant::now();
    let mut waited = false;
    // bounded: `bound`, a look every 500 ms
    loop {
        match answers() {
            Ok(()) if waited => {
                println!("fragment-box: the engine answered after {:.1?}", t0.elapsed());
                return Ok(());
            }
            Ok(()) => return Ok(()),
            Err(e) if t0.elapsed() >= bound => return Err(e.context(format!("the engine did not answer within {} s", bound.as_secs()))),
            Err(e) => {
                if !waited {
                    println!("fragment-box: waiting up to {} s for the engine to answer: {e:#}", bound.as_secs());
                    waited = true;
                }
                std::thread::sleep(Duration::from_millis(500).min(bound));
            }
        }
    }
}

/// The runtime and its engine: the release's celld and esbuild, the
/// config's sandcastle engine, which must answer now, and the node's
/// settings (`celld_settings`, with its share of memory, `node_mib`),
/// which the release's celld must take.
pub fn celld_tools(config: &Config, release: &Release, node_mib: Option<u64>) -> Result<devstack::celld::CelldTools> {
    let engine = devstack::celld::Engine::Krun(config.engine.clone());
    engine.check()?;
    let celld = release.bin("celld");
    let settings = celld_settings(config, node_mib)?;
    takes_box_settings(&celld, &settings)?;
    Ok(devstack::celld::CelldTools { celld, esbuild: release.bin("esbuild"), engine, settings })
}

/// What the box sets for its node's celld: its egress (`egress_settings`),
/// its handlers' budget (`HANDLER_BUDGET_S`), that its computers outlive
/// the node's process (`KEEP_VAR`), and the memory it may use
/// (`MEMORY_VAR`): its share of the machine (`Split`), or all of it while
/// the split is unsound, never what the box's own environment holds (none
/// only when the machine's memory can't be read).
pub fn celld_settings(config: &Config, node_mib: Option<u64>) -> Result<Vec<(String, String)>> {
    let mut settings = egress_settings(config)?;
    settings.push((HANDLER_BUDGET_VAR.into(), HANDLER_BUDGET_S.to_string()));
    settings.push((KEEP_VAR.into(), "1".into()));
    if let Some(mib) = node_mib {
        settings.push((MEMORY_VAR.into(), mib.to_string()));
    }
    Ok(settings)
}

/// celld's setting for the memory its node may use, in MiB: it draws its
/// pressure lines in it (it sheds cells at 80%, and its own RSS's hard
/// line is 95%), never in the whole machine, whose rest is the computers'
/// and the system's. Without it, celld takes the whole machine as its own.
pub const MEMORY_VAR: &str = "CELLD_MEMORY_MB";
/// What the box keeps for the rest of itself, beside its node and its
/// computers: the system, OpenBao, the door, the code store and the engine.
pub const SYSTEM_MIB: u64 = 2048;
/// The least memory the box's node may have (celld: every chat, page and
/// app). With less, it sheds cells while it is still small.
pub const NODE_MIN_MIB: u64 = 2048;
/// Where the machine says how much memory it has (`MemTotal`).
pub const MEMINFO: &str = "/proc/meminfo";

/// The machine's memory, as the box splits it (FIN-1237): the computers'
/// budget (the engine's `memory_mib_max`, which the engine admits each
/// computer by, refusing one past it), the system's (`SYSTEM_MIB`), and
/// the node's share, the rest, which celld draws its lines in
/// (`MEMORY_VAR`). The node never counts the computers: their room is the
/// engine's call, and busy computers never close the box to chats.
/// The budget is this machine's own engine's (`ENGINE_CONFIG`), never the
/// sum a placer's health answers for every Mac it runs computers on: a
/// computer on a Mac you added takes none of this machine's memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Split {
    pub machine_mib: u64,
    pub computers_mib: u64,
    pub node_mib: u64,
}

impl Split {
    /// `machine_mib` split with `computers_mib` for the computers, or why
    /// that leaves the node too little.
    pub fn of(machine_mib: u64, computers_mib: u64) -> Result<Split> {
        let node_mib = machine_mib.saturating_sub(computers_mib).saturating_sub(SYSTEM_MIB);
        let most = machine_mib.saturating_sub(SYSTEM_MIB + NODE_MIN_MIB);
        anyhow::ensure!(most > 0, "this machine has {machine_mib} MiB of memory: a box needs more than {} MiB ({SYSTEM_MIB} MiB for the system, {NODE_MIN_MIB} MiB for chats and pages) before any computer", SYSTEM_MIB + NODE_MIN_MIB);
        anyhow::ensure!(
            node_mib >= NODE_MIN_MIB,
            "the engine's memory_mib_max ({computers_mib} MiB for computers) leaves chats and pages {node_mib} MiB of this machine's {machine_mib} MiB, with {SYSTEM_MIB} MiB kept for the system. They need at least {NODE_MIN_MIB} MiB, or the box refuses them while its computers are busy. Set \"memory_mib_max\" to at most {most} in {ENGINE_CONFIG} (install.md Step 4) and restart the engine"
        );
        Ok(Split { machine_mib, computers_mib, node_mib })
    }

    /// The split in words, as `check` and a start say it.
    pub fn line(&self) -> String {
        format!("memory {} MiB: computers {} MiB (this Mac's engine's memory_mib_max), chats and pages {} MiB, the system {SYSTEM_MIB} MiB", self.machine_mib, self.computers_mib, self.node_mib)
    }
}

/// The machine's memory, MiB (`meminfo`'s `MemTotal`).
pub fn machine_mib(meminfo: &Path) -> Result<u64> {
    let read = fs::read_to_string(meminfo).with_context(|| format!("read {}", meminfo.display()))?;
    let kib = read.lines().find_map(|l| l.strip_prefix("MemTotal:")).and_then(|r| r.trim().strip_suffix("kB")).and_then(|n| n.trim().parse::<u64>().ok());
    Ok(kib.with_context(|| format!("{} names no MemTotal in kB", meminfo.display()))? / 1024)
}

/// The machine's memory (`machine_mib`) and its own engine's budget for
/// computers (its config's `memory_mib_max`), split (`Split::of`).
pub fn memory_split(engine_config: &Path, meminfo: &Path) -> Result<Split> {
    let machine_mib = machine_mib(meminfo)?;
    let engine: serde_json::Value = serde_json::from_slice(&fs::read(engine_config).with_context(|| format!("read {}", engine_config.display()))?).with_context(|| format!("{} is not JSON", engine_config.display()))?;
    let computers_mib = engine.get("memory_mib_max").and_then(|v| v.as_u64()).with_context(|| {
        format!("{} names no \"memory_mib_max\": how much memory its computers may take isn't known, so the box can't keep the rest for chats and pages. Set it (install.md Step 4) and restart the engine", engine_config.display())
    })?;
    Split::of(machine_mib, computers_mib)
}

/// celld's setting that keeps a node's containers across its processes
/// (FIN-1077): a start keeps what the last process left and each agent's
/// computer object takes its own back as it next runs, a stop or a crash
/// leaves them running, and one no object claims within 45 minutes is
/// destroyed. So a restart of Fragment, planned or not, loses no work a
/// computer has not saved yet; without it, celld destroys every computer
/// at each start and stop, as dev's node does.
pub const KEEP_VAR: &str = "CELLD_KEEP_CONTAINERS";

/// celld's bound on one JavaScript handler, in seconds: past it, celld
/// cuts the handler. Its default is 300.
pub const HANDLER_BUDGET_VAR: &str = "CELLD_HANDLER_BUDGET_S";
/// What the box gives each handler: a minute past the longest any of the
/// cell's runs, which celld's 300 s cut mid-way.
/// - Each of a computer's drives fits one Durable Object alarm's wall
///   (`ALARM_WALL_MS`, Cloudflare's 15 minutes): a start from a save
///   (`START_DEADLINE_MS`), or a sleep's hold, save and stop.
/// - A request runs one such drive, as an alarm does: each start its
///   events leave due (a fallback past a save that would not restore) is
///   made by an alarm of its own, never in the request that woke it (the
///   cell's `drive_after`).
///
/// Cut short, such a start fails at its deadline though its restore
/// worked. The minute leaves the cell to end its own drive first, as on
/// Cloudflare, and covers a request's short drives beside it (a record's
/// `Posted` before its wake). celld's queue leases grow with it (its
/// `lease_duration_ms`), and a lease ends only when it expires: a message
/// in flight as celld stops comes back after this.
pub const HANDLER_BUDGET_S: u64 = (ALARM_WALL_MS as u64 + 60_000) / 1_000;
const _: () = assert!(START_DEADLINE_MS <= ALARM_WALL_MS && SAVE_DEADLINE_MS <= ALARM_WALL_MS, "a start, and a save, fit one alarm's wall");
const _: () = assert!(HANDLER_BUDGET_S * 1_000 > ALARM_WALL_MS as u64, "a request's drive fits one handler");

/// celld's setting for public-only egress, and the one naming the local
/// services beside it.
pub const PUBLIC_ONLY_VAR: &str = "CELLD_EGRESS_PUBLIC_ONLY";
pub const SERVICES_VAR: &str = "CELLD_EGRESS_SERVICES";
/// The most services celld takes (its egress.rs `SERVICES_MAX`).
pub const SERVICES_MAX: usize = 32;

/// The node's egress: public addresses only (celld refuses loopback,
/// private and its own addresses, after a name resolves), and beside them
/// the box's own services the cell calls, each by its host and port: the
/// door (a sign-in's exchange), the code store, the platform and each
/// model server. On a box those names resolve to the box itself, so an
/// app's job reaches them as any person on the network does, and nothing
/// else of the box: not OpenBao, not celld's operator API.
pub fn egress_settings(config: &Config) -> Result<Vec<(String, String)>> {
    let mut urls = vec![config.door_url.clone(), config.codestore.url.clone(), config.platform_url.clone()];
    let models: serde_json::Value = serde_json::from_str(&config.models).context("the rendered models")?;
    base_urls(&models, &mut urls);
    let mut services: Vec<String> = vec![];
    for raw in urls {
        let url = reqwest::Url::parse(&raw).with_context(|| format!("{raw:?} is no URL"))?;
        let (host, port) = (url.host_str().with_context(|| format!("{raw} names no host"))?, url.port_or_known_default().with_context(|| format!("{raw} names no port"))?);
        let service = format!("{host}:{port}");
        if !services.contains(&service) {
            services.push(service);
        }
    }
    services.sort();
    anyhow::ensure!(services.len() <= SERVICES_MAX, "the box opens {} services to its node, past celld's {SERVICES_MAX}: fewer model servers", services.len());
    Ok(vec![(PUBLIC_ONLY_VAR.into(), "1".into()), (SERVICES_VAR.into(), services.join(","))])
}

/// The model servers a rendered `models` calls: each slot's `base_url`,
/// and the embeddings' and transcription's. Read where the cell reads
/// them, never from a slot's `body` (request data a server may take, which
/// can hold anything).
fn base_urls(models: &serde_json::Value, out: &mut Vec<String>) {
    let rows = models.get("slots").and_then(|s| s.as_object()).into_iter().flat_map(|slots| slots.values());
    let rows = rows.chain([fragment_core::embed::EMBEDDINGS, fragment_core::transcribe::TRANSCRIPTION].iter().filter_map(|k| models.get(*k)));
    out.extend(rows.filter_map(|row| row.get("base_url").and_then(|u| u.as_str()).map(String::from)));
}

/// Whether `celld` takes `settings` (its settings are checked before it
/// does anything, `--version` included), and knows each setting the box
/// relies on, refusing a celld from before one, saying so:
/// - the services setting: such a celld would ignore it, and its
///   public-only egress would then refuse the door and the code store, so
///   every sign-in would fail. A box never runs with its egress open;
/// - the setting that keeps the computers (`KEEP_VAR`): such a celld would
///   destroy every agent's computer at each start and stop of Fragment,
///   with what it had not saved yet.
pub fn takes_box_settings(celld: &Path, settings: &[(String, String)]) -> Result<()> {
    let run = |env: &[(String, String)]| -> Result<std::process::Output> {
        let mut cmd = std::process::Command::new(celld);
        cmd.arg("--version").env_remove(PUBLIC_ONLY_VAR).env_remove(SERVICES_VAR).env_remove(KEEP_VAR).env_remove(MEMORY_VAR);
        for (k, v) in env {
            cmd.env(k, v);
        }
        cmd.output().with_context(|| format!("run {} --version", celld.display()))
    };
    let taken = run(settings)?;
    anyhow::ensure!(taken.status.success(), "{} refuses the box's settings: {}", celld.display(), String::from_utf8_lossy(&taken.stderr).trim());
    let probe = run(&[(PUBLIC_ONLY_VAR.into(), "1".into()), (SERVICES_VAR.into(), "not-a-service".into())])?;
    anyhow::ensure!(
        !probe.status.success() && String::from_utf8_lossy(&probe.stderr).contains(SERVICES_VAR),
        "{} predates {SERVICES_VAR}: its public-only egress would refuse the box's own door and code store. Use a release whose celld opens them",
        celld.display()
    );
    let probe = run(&[(KEEP_VAR.into(), "not-a-flag".into())])?;
    anyhow::ensure!(
        !probe.status.success() && String::from_utf8_lossy(&probe.stderr).contains(KEEP_VAR),
        "{} predates {KEEP_VAR}: it would destroy every agent's computer at each start and stop of Fragment, with what it had not saved. Use a release whose celld keeps them",
        celld.display()
    );
    let probe = run(&[(MEMORY_VAR.into(), "not-a-size".into())])?;
    anyhow::ensure!(
        !probe.status.success() && String::from_utf8_lossy(&probe.stderr).contains(MEMORY_VAR),
        "{} predates {MEMORY_VAR}: it would count the computers' memory as its own, and refuse every chat and page while they are busy (FIN-1237). Use a release whose celld takes it",
        celld.display()
    );
    Ok(())
}

/// Runs the box until a stop is asked for (systemd's SIGINT to the unit's
/// group, or SIGTERM), and then ends clean. Its node or OpenBao ending by
/// itself, whatever its status (a crash, or a node that fenced itself),
/// from the node's start on, is an error, so the unit running it starts it
/// again.
pub fn run(config: &Config, release: &Release) -> Result<()> {
    let state = State { root: config.state_dir.clone() };
    state.prepare(release)?;
    // held until the run ends: before anything starts or cleans up
    let _running = state.hold_run()?;
    let engine = devstack::celld::Engine::Krun(config.engine.clone());
    until_answers(ENGINE_WAIT, || engine.check())?;
    // a split that overfills the machine is `check`'s to refuse: a start
    // says so and goes on, its node drawing its lines in the whole machine
    // as before, rather than leave the box down after an upgrade. Either
    // way the box tells celld its share, so a `MEMORY_VAR` the box's own
    // environment holds never reaches it; only a machine whose memory it
    // can't read leaves celld to find its own, as celld does
    let split = memory_split(Path::new(ENGINE_CONFIG), Path::new(MEMINFO))
        .inspect_err(|e| println!("fragment-box: warning: {e:#}. Until then chats and pages take their lines from the whole machine, and may be refused while computers are busy"))
        .ok();
    let node_mib = match split {
        Some(split) => Some(split.node_mib),
        None => machine_mib(Path::new(MEMINFO)).inspect_err(|e| println!("fragment-box: warning: {e:#}: its node finds its memory itself")).ok(),
    };
    let tools = celld_tools(config, release, node_mib)?;
    for slot in &config.workers_ai_slots {
        println!("fragment-box: models.{slot} is left on Workers AI, which no box has: each call to it fails");
    }
    // From here on a stop (systemd's SIGINT to the unit's group) reaches the
    // node, which stops itself, while this process outlives it to say how
    // the run ended. Any other termination kills what this process started.
    // Before anything starts, so nothing is left unwatched. Nothing on the
    // engine is removed here: the node keeps the agents' computers
    // (`KEEP_VAR`) for its next start, where each agent's takes its own
    // back, and a box builds no image (`computer_image`), so its node never
    // starts celld's image builder.
    let interrupt = devstack::signals::outlive_interrupt()?;
    devstack::signals::on_termination(move |signal| {
        println!("fragment-box: signal {signal}: stopped the node; its computers stay on the engine for its next start");
        // a stop asked for (an operator's SIGTERM), as the unit's SIGINT is
        std::process::exit(0);
    })?;
    let Plan { fleet, door } = plan(config, release, &state)?;
    // the start, judged once: a stop asked for during it (systemd's SIGINT,
    // or a SIGTERM, whose own thread ends the process) is no failure,
    // whatever it cut short; anything else that ended it is
    let Started { node, took, mut bao, bao_took, door: _door, renewer: _renewer } = match start(config, release, &state, &tools, fleet, door, &interrupt) {
        Ok(started) => started,
        Err(e) => {
            devstack::signals::wait_if_terminating();
            println!("fragment-box: stopped before its node was ready; its computers stay on the engine for its next start");
            if interrupt.settle()? {
                println!("fragment-box: stopped during its start, as asked");
                return Ok(());
            }
            return Err(e);
        }
    };
    // the public inbox, when its operator turned it on, once the node holds
    // the platform's port (so no delivery reaches anything else there), and
    // after a start that refused nothing it serves (a second run fails on
    // the node's ports first). Until then a sender's delivery finds no
    // socket and Funnel answers it 502, which the sender sends again. One
    // that won't start leaves the box serving its tailnet, and says why
    let inbox = match public_inbox(config, &state) {
        Ok(inbox) => inbox,
        Err(e) => {
            println!("fragment-box: the public inbox did not start, so outside senders' deliveries are refused: {e:#}");
            None
        }
    };
    println!("fragment-box {}: ready in {took:.1?} at {} (its front door: {})", release.manifest.version, config.platform_url, node.base);
    println!("  release:   {} ({}, schema {}, {})", release.dir.display(), release.manifest.commit, release.manifest.schema, release.manifest.celld);
    println!("  sign-in:   the identity door at {} (127.0.0.1:{}), signing people in at {}", config.door_url, config.ports.door, config.provider.issuer);
    println!("  fragments: <name>.{}", config.fragments);
    println!("  computers: on the engine at {}, image {}", config.engine.display(), computer_image(release, config)?["image"].as_str().unwrap_or_default());
    println!("  doors:     {}", doors_said(release));
    if let Ok(Some(health)) = engine.health() {
        for line in machines(&health) {
            println!("             {line}");
        }
    }
    println!("  secrets:   OpenBao at 127.0.0.1:{} (ready in {bao_took:.1?})", config.ports.openbao);
    println!("  egress:    public addresses only, and the box's own {}", tools.settings.iter().find(|(k, _)| k == SERVICES_VAR).map_or("", |(_, v)| v.as_str()));
    println!("  handlers:  up to {HANDLER_BUDGET_S} s each (one alarm's wall, and a minute)");
    if let Some(split) = split {
        println!("  {}", split.line());
    }
    println!("  code:      {} (org {})", config.codestore.url, config.codestore.org);
    println!("  state:     {}", state.root.display());
    match (&config.public_inbox, &inbox) {
        (Some(p), Some(i)) => println!("  inbox:     public at {}: POST /api/f/<name>/inbox alone, through {}", p.url, i.socket().display()),
        (Some(p), None) => println!("  inbox:     public at {} did not start (above): outside senders are refused", p.url),
        (None, _) => println!("  inbox:     tailnet only (no public_inbox)"),
    }
    println!("  {}", messengers_said(config, release));
    println!("  node log:  {}", node.log.display());
    // until a stop is asked for, or the node or OpenBao ends by itself,
    // which fails the run, whatever its status (devstack's watch.rs)
    let end = devstack::watch::until_end(node, Some(&mut bao), interrupt)?;
    println!("fragment-box: {}; its computers left running stay on the engine for its next start", end.line());
    drop(bao);
    drop(inbox);
    end.result()
}

/// What the engine's health says of the machines that run computers: one
/// line each, when a placer fronts several (sandcastle's docs/placer.md,
/// its `placer.engines`), and a warning for each that doesn't answer. An
/// engine of one machine says nothing more.
pub fn machines(health: &serde_json::Value) -> Vec<String> {
    let Some(engines) = health.pointer("/placer/engines").and_then(serde_json::Value::as_array) else { return vec![] };
    let gone_after = health.pointer("/placer/gone_after_s").and_then(serde_json::Value::as_u64);
    let gb = |mib: u64| format!("{:.0} GB", mib as f64 / 1024.0);
    let computers = |n: u64| if n == 1 { "1 computer".to_string() } else { format!("{n} computers") };
    engines
        .iter()
        .map(|e| {
            let id = e.get("id").and_then(serde_json::Value::as_str).unwrap_or("?");
            let place = if e.get("where").and_then(serde_json::Value::as_str) == Some("local") { "this Mac" } else { "over the tailnet" };
            let n = e.get("placed").and_then(serde_json::Value::as_u64).unwrap_or(0);
            let placed = computers(n);
            let error = e.get("error").and_then(serde_json::Value::as_str);
            let why = error.map_or(String::new(), |w| format!(" ({w})"));
            let help = "see troubleshoot.md, \"A Mac you added doesn't answer\"";
            match e.get("reach").and_then(serde_json::Value::as_str) {
                Some("up") => {
                    let room = match (e.get("memory_mib_max").and_then(serde_json::Value::as_u64), e.get("memory_mib").and_then(serde_json::Value::as_u64)) {
                        (Some(max), Some(used)) => format!("{} of {} free for computers", gb(max.saturating_sub(used)), gb(max)),
                        _ => "its room for computers unknown".to_string(),
                    };
                    format!("machine {id} ({place}): up, {room}, {placed} placed there")
                }
                // never up since the placer started, and refused or unanswered
                // (a wrong secret, a closed port): the same as unreachable
                Some("unreachable") | Some("unknown") if error.is_some() => {
                    let (wait, they) = if n == 1 { ("waits", "it starts") } else { ("wait", "they start") };
                    let then = gone_after.map_or(String::new(), |s| format!("; after {s} s without an answer, {they} on another machine at the next wake"));
                    format!("warning: machine {id} ({place}) doesn't answer{why}. No computer starts there, and the {placed} placed there {wait} for it{then} ({help})")
                }
                Some("gone") => format!("warning: machine {id} ({place}) hasn't answered for too long{why}. The computers placed there start on another machine at their next wake ({help})"),
                _ => format!("machine {id} ({place}): not asked yet"),
            }
        })
        .collect()
}

/// What `check` says of the engine's health: each machine the placer
/// runs computers on, or a warning when the engine has no placer in front
/// of it (a box installed before every box ran one adds it at its next
/// upgrade).
fn engine_lines(config: &Config, health: Option<serde_json::Value>) -> Vec<String> {
    match health {
        Some(health) if health.get("placer").is_none() => vec![format!(
            "warning: the engine at {} is this Mac's alone, with no placer in front of it, so no Mac you add can run computers: add the placer (install.md Step 4, The placer; operate.md, Upgrades)",
            config.engine.display()
        )],
        health => health.as_ref().map(machines).unwrap_or_default(),
    }
}

/// What `check` and the ready lines say of the messengers its people may
/// use: those its config allows (`Config::messengers`), those it leaves
/// off, and SimpleX allowed on a release that runs no doors (`plan`'s
/// `doors`: a release packed before `door_image`), whose cell offers none.
fn messengers_said(config: &Config, release: &Release) -> String {
    let name = |id: &str| match id {
        "simplex" => "SimpleX",
        "slack" => "Slack",
        "telegram" => "Telegram",
        other => other,
    }
    .to_string();
    let all = fragment_core::connectors::Policy::default();
    let list = |ids: Vec<String>| if ids.is_empty() { "none".to_string() } else { ids.join(", ") };
    let on = list(config.messengers.iter().map(|m| name(m)).collect());
    let off: Vec<String> = all.entries().iter().filter(|c| !config.messengers.contains(&c.id)).map(|c| name(&c.id)).collect();
    let mut said = format!("messengers: {on}");
    if !off.is_empty() {
        said.push_str(&format!("; off: {}", list(off)));
    }
    if release.manifest.door_image.is_none() && config.messengers.iter().any(|m| m == fragment_core::door::SIMPLEX) {
        said.push_str("; SimpleX: not on this release, so Settings doesn't offer it");
    }
    said
}

/// What `check` says of the public inbox.
fn check_line(config: &Config) -> String {
    let state = State { root: config.state_dir.clone() };
    match &config.public_inbox {
        Some(p) => format!("public inbox at {}: POST /api/f/<name>/inbox alone, through {}", p.url, state.public_inbox().display()),
        None => "public inbox off: the box takes nothing from outside its tailnet".into(),
    }
}

/// The public inbox's proxy (`fragment_devstack::public_inbox`) on the
/// state directory's socket, in front of the node's front door, when the
/// config turns it on.
pub fn public_inbox(config: &Config, state: &State) -> Result<Option<devstack::public_inbox::PublicInbox>> {
    let Some(_) = &config.public_inbox else { return Ok(None) };
    let opts = devstack::public_inbox::Options {
        socket: state.public_inbox(),
        upstream_port: config.ports.platform,
        platform_url: config.platform_url.clone(),
        limits: devstack::public_inbox::Limits::BOX,
    };
    devstack::public_inbox::PublicInbox::start(opts).map(Some).context("the public inbox")
}

/// What a started box runs: its node, ready, and beside it OpenBao, the
/// door and the renewal of the node's token.
struct Started {
    node: devstack::Node,
    took: Duration,
    bao: devstack::openbao::OpenBao,
    bao_took: Duration,
    door: fragment_identity_door::Door,
    renewer: devstack::openbao::Renewer,
}

/// Starts the door, OpenBao and the node, until the node is ready. A stop
/// asked for before OpenBao or the node begins, which could not reach it,
/// ends the start before it does; one after reaches it, and ends the start
/// as it exits. OpenBao is watched from the node's start on: its end before
/// the node is ready fails the start at once, not at the start's bound (a
/// day).
fn start(config: &Config, release: &Release, state: &State, tools: &devstack::celld::CelldTools, mut fleet: devstack::Fleet, door: fragment_identity_door::Config, interrupt: &devstack::signals::Interrupt) -> Result<Started> {
    let not_asked = || -> Result<()> {
        anyhow::ensure!(!interrupt.heard(), "a stop was asked for");
        Ok(())
    };
    let door = fragment_identity_door::Door::start(door).map_err(|e| anyhow::anyhow!("the identity door: {e}"))?;
    not_asked()?;
    let (mut bao, bao_took) = devstack::openbao::OpenBao::start(&release.bin("openbao"), devstack::openbao::Options { dir: state.openbao(), port: config.ports.openbao, audit: false })
        .map_err(|e| anyhow::anyhow!("OpenBao: {e}"))?;
    fleet.secrets = devstack::Secrets::OpenBao(bao.target());
    write_project(release, &state.node())?;
    fleet.configure(None, &state.node())?;
    let renewer = devstack::openbao::Renewer::start(bao.target(), devstack::openbao::RENEW_EVERY);
    let opts = devstack::NodeOptions { project: state.node(), listener: devstack::hold_port(config.ports.platform)?, log_dir: state.logs(), own_group: false };
    not_asked()?;
    println!("fragment-box {}: starting its node (a first start pulls the agents' image, a few GB)", release.manifest.version);
    let mut bao_exit = None;
    let started = devstack::celld::start_within(tools, &opts, READY_WITHIN, &mut || match bao.exited() {
        Ok(None) => Ok(()),
        Ok(Some(status)) => {
            bao_exit = Some(status);
            anyhow::bail!("OpenBao exited ({status}) before the node was ready")
        }
        Err(e) => Err(anyhow::anyhow!("OpenBao: {e}")),
    });
    match started {
        Ok((node, took)) => Ok(Started { node, took, bao, bao_took, door, renewer }),
        Err(e) => {
            let Some(status) = bao_exit else { return Err(e) };
            let log = bao.layout().log();
            anyhow::bail!("OpenBao exited by itself ({status}) before the node was ready, so the node was stopped: the run fails, so its supervisor starts it again. The end of its log, {}:\n{}", log.display(), devstack::watch::tail(&log));
        }
    }
}

/// The box's engine's own config (sandcastle's), whose `trusted_images`
/// names the list `activate` writes (install.md Step 4).
pub const ENGINE_CONFIG: &str = "/etc/sandcastle/engine.json";

/// What a nested build costs: why the engine must trust the release's
/// images.
const SLOW: &str = "each first start of a new image the release names (the agents', the SimpleX doors') builds it in a nested VM, about half an hour on a Mac for the agents'";

/// The engine's settings a box can't run without (install.md Step 4), read
/// from its config: a front door, so computers reach the box's own names,
/// and, when the release names images to trust and the config runs no
/// other (`computer_image`), where the engine reads its list of them
/// (returned). A config rewritten from sandcastle's own guide, as an
/// engine upgrade done by it does, has neither, so `check` refuses it
/// rather than warning.
pub fn engine_settings(config: &Config, release: &Release, engine_config: &Path) -> Result<Option<PathBuf>> {
    let bytes = fs::read(engine_config).map_err(|e| {
        let fix = match e.kind() {
            std::io::ErrorKind::PermissionDenied => format!("check reads it as this user, and it holds no secrets, so make it readable: `sudo chmod 0644 {}`", engine_config.display()),
            _ => "write it as install.md Step 4 says".to_string(),
        };
        anyhow::anyhow!("{} could not be read ({e}): {fix}", engine_config.display())
    })?;
    let engine = serde_json::from_slice::<serde_json::Value>(&bytes)
        .map_err(|e| anyhow::anyhow!("{} is not JSON ({e}), and the engine won't start on it: fix it as install.md Step 4 says", engine_config.display()))?;
    let host = config.platform_url.split_once("://").map_or(config.platform_url.as_str(), |(_, h)| h);
    // as the engine takes it: names and ports both, or it won't start
    let door = engine.get("front_door");
    let hosts = door.and_then(|d| d.get("hosts")).and_then(|h| h.as_array()).is_some_and(|h| !h.is_empty());
    let ports = door.and_then(|d| d.get("ports")).and_then(|p| p.as_object()).is_some_and(|p| !p.is_empty());
    anyhow::ensure!(
        hosts && ports,
        "{} names no \"front_door\" with its hosts and ports: agents' computers can't reach {host} or the apps at *.{}. Put it back (install.md Step 4) and restart the engine",
        engine_config.display(),
        config.fragments
    );
    if release.manifest.trusted_images.is_empty() || config.computer_image.is_some() {
        return Ok(None);
    }
    let list = engine.get("trusted_images").and_then(|v| v.as_str()).map(PathBuf::from);
    anyhow::ensure!(
        list.is_some(),
        "{} names no \"trusted_images\": {SLOW}. Add \"trusted_images\": \"{}\" (install.md Step 4) and restart the engine",
        engine_config.display(),
        crate::release::TRUSTED_IMAGES
    );
    Ok(list)
}

/// What stands between this release's images and the engine building them
/// on its host (sandcastle's trust.rs), each a warning: the list the
/// engine reads (`engine_settings`) is one it would not read (not root's
/// alone, on its path or itself; not a list of ids alone, as sandcastle
/// parses it) or one that does not name them. Each such image builds in a
/// VM instead. Warnings, not refusals: a new release's `check` runs before
/// its `activate` writes the list (operate.md, Upgrades).
pub fn trust_warnings(release: &Release, list: &Path) -> Vec<String> {
    use std::os::unix::fs::MetadataExt as _;
    let (ids, slow) = (&release.manifest.trusted_images, SLOW);
    let rewrite = format!("run `sudo {} activate{}`", release.bin("fragment-box").display(), if list == Path::new(crate::release::TRUSTED_IMAGES) { String::new() } else { format!(" --trusted-images {}", list.display()) });
    let mut said = vec![];
    // as the engine reads it: each directory from `/`, and the file, root's
    // and writable by root alone
    // and none a link: the engine opens each without following one
    let owned = |m: &fs::Metadata| m.uid() == 0 && m.mode() & 0o022 == 0;
    let unowned = list.ancestors().skip(1).find(|d| fs::symlink_metadata(d).map(|m| !m.is_dir() || !owned(&m)).unwrap_or(true));
    match fs::symlink_metadata(list) {
        Err(e) => return vec![format!("{} could not be read ({e}): {rewrite}, or {slow}", list.display())],
        Ok(m) if !m.file_type().is_file() => return vec![format!("{} is not a file: the engine reads none, so {slow}", list.display())],
        Ok(m) if m.len() > TRUST_LIST_BYTES_MAX => return vec![format!("{} is past {TRUST_LIST_BYTES_MAX} bytes, so the engine reads none of it: {rewrite}, or {slow}", list.display())],
        Ok(m) if !owned(&m) || unowned.is_some() => said.push(format!(
            "{} is not root's and writable by root alone ({}), so the engine won't read it: {rewrite}, or {slow}",
            list.display(),
            unowned.map_or("the file".to_string(), |d| d.display().to_string())
        )),
        Ok(_) => {}
    }
    // as the engine parses it: the ids alone, each an id, or none of it
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct List {
        images: Vec<String>,
    }
    match fs::read(list).ok().and_then(|b| serde_json::from_slice::<List>(&b).ok()).filter(|l| l.images.len() <= TRUST_LIST_IMAGES_MAX && l.images.iter().all(|i| crate::release::valid_image_id(i))) {
        None => said.push(format!("{} is not a list of image ids alone, so the engine reads none of it: {rewrite}, or {slow}", list.display())),
        Some(l) => {
            let missing: Vec<&str> = ids.iter().filter(|id| !l.images.contains(id)).map(|s| s.as_str()).collect();
            if !missing.is_empty() {
                said.push(format!("{} does not name this release's images ({}): {rewrite}, or {slow}", list.display(), missing.join(", ")));
            }
        }
    }
    said
}

/// The images, and the bytes, sandcastle reads from a list at most (its
/// trust.rs `IMAGES_MAX`, `FILE_BYTES_MAX`): past either, it reads none.
const TRUST_LIST_IMAGES_MAX: usize = 256;
const TRUST_LIST_BYTES_MAX: u64 = 64 << 10;

/// What `check` and the ready lines say of SimpleX doors: on the engine,
/// on the release's image, or none, since the release names no image.
fn doors_said(release: &Release) -> String {
    match &release.manifest.door_image {
        Some(image) => format!("SimpleX's, on the engine, a 256 MiB VM for each person who links it, image {image}"),
        None => format!("none: release {} names no doors' image, so its people can't link SimpleX", release.manifest.version),
    }
}

/// What `fragment-box check` says of a config and a release, having read
/// every file the config names and asked the engine: the plan, or why not.
pub fn check(config: &Config, release: &Release) -> Result<Vec<String>> {
    release.verify()?;
    let state = State { root: config.state_dir.clone() };
    if state.root.exists() {
        outside_releases(&state.root, release)?;
    }
    let list = engine_settings(config, release, Path::new(ENGINE_CONFIG))?;
    let split = memory_split(Path::new(ENGINE_CONFIG), Path::new(MEMINFO))?;
    celld_tools(config, release, Some(split.node_mib))?;
    let image = computer_image(release, config)?;
    store_answers(&config.codestore.url)?;
    let vouched = fragment_identity_door::Vouched::new(&config.vouched_domains).map_err(|e| anyhow::anyhow!("door.vouched_domains: {e}"))?;
    config.provider.read(&vouched).map_err(|e| anyhow::anyhow!("door.provider: {e}"))?;
    for k in &config.model_keys {
        read_secret(&k.file).with_context(|| format!("model_keys.{}", k.name))?;
    }
    connections(config, release)?;
    store_key(config)?;
    let mut said = vec![
        format!("release {} ({}, schema {}, {})", release.manifest.version, release.manifest.commit, release.manifest.schema, release.manifest.celld),
        format!("platform {}, fragments <name>.{}, door {}", config.platform_url, config.fragments, config.door_url),
        format!("state {}", state.root.display()),
        format!("computers on {}", image["image"].as_str().unwrap_or_default()),
        format!("doors: {}", doors_said(release)),
        split.line(),
        match config.connections.is_empty() {
            true => "connections: none".to_string(),
            false => format!("connections: {}", config.connections.iter().map(|c| c.row.as_str()).collect::<Vec<_>>().join(", ")),
        },
        messengers_said(config, release),
    ];
    said.extend(config.workers_ai_slots.iter().map(|s| format!("models.{s} is left on Workers AI, which no box has: each call to it fails")));
    if let Some(list) = list {
        said.extend(trust_warnings(release, &list).into_iter().map(|w| format!("warning: {w}")));
    }
    // an engine that stops answering after `celld_tools` asked it fails the
    // check, as it would there: a `check && start` never starts on it
    said.extend(engine_lines(config, devstack::celld::Engine::Krun(config.engine.clone()).health()?));
    said.push(check_line(config));
    if !state.root.exists() {
        said.push(format!("{} does not exist yet: the first start makes it", state.root.display()));
    }
    Ok(said)
}

#[cfg(test)]
mod tests {
    /// Goal: a start waits, bounded, for an engine that does not answer
    /// yet, and goes on once it does; one that answers is not waited for,
    /// and one that never does is waited for no longer than the bound, its
    /// last words said.
    #[test]
    fn a_start_waits_for_the_engine_to_answer() {
        let t0 = std::time::Instant::now();
        let e = until_answers(Duration::from_millis(600), || anyhow::bail!("connect engine.sock: No such file or directory")).unwrap_err();
        let waited = t0.elapsed();
        assert!(waited >= Duration::from_millis(600) && waited < Duration::from_secs(3), "{waited:?}");
        assert!(format!("{e:#}").contains("did not answer within") && format!("{e:#}").contains("No such file"), "{e:#}");
        let mut asked = 0;
        let t0 = std::time::Instant::now();
        until_answers(Duration::from_secs(10), || {
            asked += 1;
            anyhow::ensure!(asked >= 3, "connect engine.sock: Permission denied");
            Ok(())
        })
        .unwrap();
        assert!(asked == 3 && t0.elapsed() < Duration::from_secs(3), "{asked}");
        let t0 = std::time::Instant::now();
        until_answers(Duration::from_secs(10), || Ok(())).unwrap();
        assert!(t0.elapsed() < Duration::from_millis(50));
    }

    use super::*;
    use crate::release::{Manifest, MANIFEST};

    /// A release with the cell's configs as the repo has them, built files
    /// stood in for.
    fn release(root: &Path) -> Release {
        let dir = root.join("releases/r1");
        let cell = dir.join("cell");
        fs::create_dir_all(cell.join("build/assets")).unwrap();
        fs::create_dir_all(cell.join("build/admin")).unwrap();
        fs::create_dir_all(cell.join("build/cleaner")).unwrap();
        let repo = devstack::cell_dir();
        let mut config = devstack::read_config(&repo).unwrap();
        config.as_object_mut().unwrap().remove("build");
        fs::write(cell.join("wrangler.jsonc"), config.to_string()).unwrap();
        fs::copy(repo.join(devstack::ADMIN_CONFIG), cell.join(devstack::ADMIN_CONFIG)).unwrap();
        fs::copy(repo.join(devstack::CLEANER_CONFIG), cell.join(devstack::CLEANER_CONFIG)).unwrap();
        fs::write(cell.join("entry.mjs"), "").unwrap();
        fs::write(cell.join("build/admin/index.js"), "").unwrap();
        fs::write(cell.join("build/cleaner/index.js"), "").unwrap();
        let manifest = Manifest { version: "r1".into(), commit: "c".repeat(40), arch: "x86_64".into(), schema: "s".into(), celld: "celld".into(), computer_image: Some(format!("ghcr.io/finitecomputer/fragment-hermes@sha256:{}", "b".repeat(64))), door_image: Some(format!("ghcr.io/finitecomputer/fragment-door@sha256:{}", "d".repeat(64))), trusted_images: vec![], cli: Some("0.15.26".into()), files: Default::default() };
        fs::write(dir.join(MANIFEST), serde_json::to_vec(&manifest).unwrap()).unwrap();
        Release::at(&dir).unwrap()
    }

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("box-stack-{}", devstack::random_hex(6)));
        fs::create_dir_all(&dir).unwrap();
        fs::canonicalize(dir).unwrap()
    }

    /// A config whose secret files exist, under `root`.
    fn config(root: &Path) -> Config {
        config_with(root, "")
    }

    /// As `config`, with `keys` (each `"key": value,`) beside its own.
    fn config_with(root: &Path, keys: &str) -> Config {
        use std::os::unix::fs::PermissionsExt as _;
        for (f, value) in [("provider-secret", "s3cret\n".to_string()), ("model-key", "s3cret\n".to_string()), ("codestore-key.pem", fragment_fakes::codestorage::generate_org_key_pem())] {
            fs::write(root.join(f), value).unwrap();
            fs::set_permissions(root.join(f), fs::Permissions::from_mode(0o600)).unwrap();
        }
        let text = crate::config::tests::config_text(crate::config::tests::MODELS)
            .replace("/var/lib/fragment-box", &root.join("state").display().to_string())
            .replace("/etc/fragment-box", &root.display().to_string())
            .replace("\"engine\"", &format!("{keys} \"engine\""));
        Config::parse(&text).unwrap()
    }

    /// Goal: the box's node is configured as a deployment, never as dev:
    /// no local egress (apps' jobs reach public addresses only), no fakes'
    /// URLs (Workers AI, mail, WorkOS, Stripe), no test levers, sign-in
    /// through its own door, its release named, its prices at list (no
    /// hosted fee or margin: FIN-1238), its secrets in its state directory
    /// and none in its variables. The release's own files are only read.
    /// Restart: a second plan keeps every secret it made.
    #[test]
    fn the_box_is_a_deployment_not_dev() {
        let root = scratch();
        let release = release(&root);
        let config = config(&root);
        let state = State { root: config.state_dir.clone() };
        state.prepare(&release).unwrap();
        let first = plan(&config, &release, &state).unwrap();
        write_project(&release, &state.node()).unwrap();
        let mut fleet = first.fleet;
        fleet.secrets = devstack::Secrets::Vars;
        fleet.configure(None, &state.node()).unwrap();
        let vars = fs::read_to_string(state.node().join(".dev.vars")).unwrap();
        for absent in ["FRAGMENT_EGRESS_LOCAL", "FRAGMENT_AI_URL", "FRAGMENT_MAIL_URL", "STRIPE", "FRAGMENT_TEST_SECRET", "FRAGMENT_PROVIDERS", "FRAGMENT_MIGRATIONS", "s3cret"] {
            assert!(!vars.contains(absent), "{absent} in {vars}");
        }
        for present in ["CODESTORAGE_API_URL=http://127.0.0.1:8792", "CODESTORAGE_ORG=fragment-box", "FRAGMENT_PLATFORM_URL=https://chat.example.net", "FRAGMENT_HOST_SUFFIX=apps.example.net", "WORKOS_API_URL=https://door.example.net", "FRAGMENT_DEPLOY_ID=r1", "FRAGMENT_CLI_VERSION=0.15.26", "FRAGMENT_COMPUTER_IMAGE=hermes", "FRAGMENT_POLL_INTERVAL_S=300", "FRAGMENT_PRICES=list"] {
            assert!(vars.contains(present), "{present} not in {vars}");
        }
        // apps' jobs: the box's own services are refused before a fetch
        let allow = fragment_core::egress::Allow::default();
        for private in ["http://127.0.0.1:8802/v1/sys/health", "http://localhost:8804/", "http://[::1]:8790/", "http://100.101.1.2/", "http://192.168.1.10/", "http://openbao/", "http://door.internal/"] {
            assert!(fragment_core::egress::check(private, vars.contains("FRAGMENT_EGRESS_LOCAL=allow"), &allow).is_err(), "{private} is reachable");
        }
        assert!(fragment_core::egress::check("https://example.com/", false, &allow).is_ok());
        // the node's config: the release's files by absolute path, the
        // computers on the release's image alone
        let local: serde_json::Value = serde_json::from_str(&fs::read_to_string(devstack::local_config(&state.node())).unwrap()).unwrap();
        assert_eq!(local["main"], json!("cell/entry.mjs"));
        let cleaner: serde_json::Value = serde_json::from_str(&fs::read_to_string(devstack::cleaner_local_config(&state.node())).unwrap()).unwrap();
        assert_eq!(cleaner["main"], json!("cell/build/cleaner/index.js"), "the disks' cleaner Worker runs the release's build too");
        assert_eq!(fs::read_link(state.node().join(RELEASE_LINK)).unwrap(), release.cell(), "the node links the release's cell in");
        let classes: Vec<&str> = local["containers"].as_array().unwrap().iter().map(|c| c["class_name"].as_str().unwrap()).collect();
        assert_eq!(classes, [devstack::COMPUTER_CLASS, devstack::DOOR_CLASS], "computers and SimpleX doors");
        let images = local["containers"][0]["images"].as_object().unwrap();
        assert_eq!(images.keys().collect::<Vec<_>>(), ["hermes"]);
        assert_eq!(images["hermes"], json!({ "image": release.manifest.computer_image.clone().unwrap() }), "the release's pinned image, never a build");
        assert_eq!(local["containers"][1]["images"], json!({ "door": { "image": release.manifest.door_image.clone().unwrap() } }), "the doors' too");
        assert!(local.get("build").is_none());
        // its secrets, made once, kept
        let secrets: Vec<String> = ["host-secret", "operator-key", "door-secret", "door-client-secret"].iter().map(|n| fs::read_to_string(state.secrets().join(n)).unwrap()).collect();
        let again = plan(&config, &release, &state).unwrap();
        assert_eq!(again.fleet.host_secret, secrets[0]);
        assert_eq!(again.fleet.workos.as_ref().unwrap().api_key, secrets[3]);
        assert!(again.fleet.operators.unwrap().starts_with("npub1"));
        // the move, once its config turns it on: the box mover's key, and
        // its roster's people bound by the email the door signs them in with
        let mover = fragment_core::npub::encode(&"ab".repeat(32));
        let mut moving = config;
        moving.migrations = Some(crate::config::Migrations { mover: mover.clone(), cutoff_ms: None });
        let mut fleet = plan(&moving, &release, &state).unwrap().fleet;
        fleet.secrets = devstack::Secrets::Vars;
        fleet.configure(None, &state.node()).unwrap();
        let vars = fs::read_to_string(state.node().join(".dev.vars")).unwrap();
        assert!(vars.contains(&format!("FRAGMENT_MIGRATIONS_MOVER={mover}")) && vars.contains("FRAGMENT_MIGRATIONS_BINDS_BY=email") && !vars.contains("FRAGMENT_MIGRATIONS_CUTOFF_MS"), "{vars}");
        fs::remove_dir_all(&root).unwrap();
    }

    /// Goal: a box offers the connections its config names (FIN-883), each
    /// its row as the release ships it with the org's client id in it, its
    /// secret bound by name and never written in the node's variables, and
    /// their tokens kept in Vaults; a row the release lacks, or a secret
    /// others may read, is refused before anything starts. Replay: planned
    /// again, the same.
    #[test]
    fn a_box_offers_the_connections_its_config_names() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = scratch();
        let release = release(&root);
        let rows = release.dir.join(devstack::rows::DIR);
        fs::create_dir_all(&rows).unwrap();
        for row in ["google", "slack-user"] {
            fs::copy(devstack::repo_root().join(devstack::rows::DIR).join(format!("{row}.jsonc")), rows.join(format!("{row}.jsonc"))).unwrap();
        }
        let base = config(&root);
        let secret = root.join("google-oauth-secret");
        fs::write(&secret, "GOCSPX-test-secret\n").unwrap();
        fs::set_permissions(&secret, fs::Permissions::from_mode(0o600)).unwrap();
        let with = |connections: Vec<crate::config::Connection>| Config { connections, ..config(&root) };
        let google = crate::config::Connection { row: "google".into(), client_id: "123-abc.apps.googleusercontent.com".into(), secret_file: secret.clone(), accounts_max: Some(2), note: None };
        let config = with(vec![google.clone()]);
        let state = State { root: config.state_dir.clone() };
        state.prepare(&release).unwrap();
        for _ in 0..2 {
            let planned = plan(&config, &release, &state).unwrap();
            let catalog: serde_json::Value = serde_json::from_str(planned.fleet.providers.as_deref().unwrap()).unwrap();
            assert_eq!(catalog.as_array().unwrap().len(), 1);
            let row = &catalog[0];
            assert_eq!((row["name"].as_str(), row["kind"].as_str(), row["accounts_max"].as_u64()), (Some("google"), Some("connection"), Some(2)));
            assert_eq!(row["connection_oauth"]["client_id"], "123-abc.apps.googleusercontent.com");
            assert!(row.get("key").is_none(), "its secret's name is bound, never in the catalog: {row}");
            assert_eq!(planned.fleet.connection_secret_values, [("google".to_string(), "GOCSPX-test-secret".to_string())]);
            assert_eq!(planned.fleet.connection_tokens.as_deref(), Some("vault"));
            let mut fleet = planned.fleet;
            write_project(&release, &state.node()).unwrap();
            fleet.secrets = devstack::Secrets::Vars;
            fleet.configure(None, &state.node()).unwrap();
            let vars = fs::read_to_string(state.node().join(".dev.vars")).unwrap();
            assert!(vars.contains("FRAGMENT_CONNECTION_TOKENS=vault") && vars.contains("FRAGMENT_PROVIDERS="), "{vars}");
            assert!(!vars.contains("GOCSPX-test-secret"), "no secret in the node's variables");
        }
        // none named: none offered, still kept in Vaults
        let none = plan(&base, &release, &state).unwrap();
        assert!(none.fleet.providers.is_none() && none.fleet.connection_secret_values.is_empty());
        assert_eq!(none.fleet.connection_tokens.as_deref(), Some("vault"));
        // a row this release lacks
        let lacking = with(vec![crate::config::Connection { row: "salesforce".into(), ..google.clone() }]);
        let e = format!("{:#}", plan(&lacking, &release, &state).err().unwrap());
        assert!(e.contains("connections") && e.contains("salesforce"), "{e}");
        // a file that is no secret: two lines, or past OpenBao's limit
        fs::write(&secret, "line one\nline two\n").unwrap();
        let e = format!("{:#}", plan(&config, &release, &state).err().unwrap());
        assert!(e.contains("holds no client secret"), "{e}");
        fs::write(&secret, "x".repeat(devstack::openbao::VALUE_BYTES_MAX + 1)).unwrap();
        let e = format!("{:#}", plan(&config, &release, &state).err().unwrap());
        assert!(e.contains("holds no client secret"), "{e}");
        fs::write(&secret, "GOCSPX-test-secret\n").unwrap();
        // a secret others may read
        fs::set_permissions(&secret, fs::Permissions::from_mode(0o644)).unwrap();
        let e = format!("{:#}", plan(&config, &release, &state).err().unwrap());
        assert!(e.contains("connections.google.client_secret_file") && e.contains("chmod 600"), "{e}");
        fs::remove_dir_all(&root).unwrap();
    }

    /// Goal: the node's egress is public-only, and opens exactly the box's
    /// own services the cell calls, each by its host and port: the door,
    /// the code store, the platform and each model server, once each.
    #[test]
    fn egress_opens_the_boxs_own_services_alone() {
        let root = scratch();
        let config = config(&root);
        let settings = egress_settings(&config).unwrap();
        assert_eq!(settings[0], (PUBLIC_ONLY_VAR.to_string(), "1".to_string()));
        assert_eq!(settings[1], (SERVICES_VAR.to_string(), "127.0.0.1:8792,chat.example.net:443,door.example.net:443,models.example.net:443".to_string()));
        // a slot's request body is data, never an endpoint
        let mut with_body = config;
        let mut models: serde_json::Value = serde_json::from_str(&with_body.models).unwrap();
        models["slots"]["cheap"]["body"] = json!({ "routing": { "base_url": "/v1" } });
        with_body.models = models.to_string();
        assert_eq!(egress_settings(&with_body).unwrap(), settings);
        fs::remove_dir_all(&root).unwrap();
    }

    /// Goal: the node's celld gives each handler more than the longest any
    /// of the cell's runs: one drive, a request's as an alarm's, up to an
    /// alarm's wall (a request that wakes a computer makes its start, each
    /// fallback past a save that would not restore its alarm's); not
    /// celld's default 300 s, which cut a start from a big save, nor six
    /// walls, which kept a queue's message 91 minutes after a stop.
    /// Valid: the budget is among what the node starts with, its egress
    /// beside it.
    #[test]
    fn the_node_gives_handlers_one_alarms_wall() {
        let root = scratch();
        let config = config(&root);
        let settings = celld_settings(&config, Some(5_771)).unwrap();
        let budget: u64 = settings.iter().find(|(k, _)| k == HANDLER_BUDGET_VAR).map(|(_, v)| v.parse().unwrap()).expect("the budget is set");
        assert_eq!(budget, 960, "one drive of 15 minutes, and a minute");
        assert!(budget * 1_000 > ALARM_WALL_MS as u64 && budget > 300);
        assert_eq!(settings[..2], egress_settings(&config).unwrap()[..], "the egress beside it");
        // FIN-1077: its computers outlive the node's process, for its next start
        assert!(settings.contains(&(KEEP_VAR.to_string(), "1".to_string())), "the node keeps its computers: {settings:?}");
        fs::remove_dir_all(&root).unwrap();
    }

    /// Goal: `check` and `run` say each machine a placer runs computers on
    /// (sandcastle's `placer.engines`): valid, one up with its room and
    /// what is placed there; invalid, one that doesn't answer, or never
    /// has (a wrong secret), or is gone, as a warning with the placer's
    /// reason; an engine of one machine, or a health missing its numbers,
    /// says what it knows and no more; one with no placer, a warning.
    #[test]
    fn check_says_each_machine() {
        let health = serde_json::json!({ "placer": { "gone_after_s": 600, "engines": [
            { "id": "studio-a", "where": "local", "reach": "up", "memory_mib": 12288, "memory_mib_max": 106496, "placed": 2, "error": null },
            { "id": "studio-b", "where": "node", "reach": "unreachable", "memory_mib": 6144, "memory_mib_max": 106496, "placed": 1, "error": "connect: Connection refused" },
            { "id": "studio-c", "where": "node", "reach": "up", "placed": 0 },
            { "id": "studio-d", "where": "node", "reach": "gone", "placed": 0, "error": "timed out" },
            { "id": "studio-e", "where": "node", "reach": "unknown", "placed": 0 },
            { "id": "studio-f", "where": "node", "reach": "unknown", "placed": 0, "error": "401: unauthorized" },
        ] } });
        let lines = machines(&health);
        assert_eq!(lines[0], "machine studio-a (this Mac): up, 92 GB of 104 GB free for computers, 2 computers placed there");
        assert_eq!(
            lines[1],
            "warning: machine studio-b (over the tailnet) doesn't answer (connect: Connection refused). No computer starts there, and the 1 computer placed there waits for it; after 600 s without an answer, it starts on another machine at the next wake (see troubleshoot.md, \"A Mac you added doesn't answer\")"
        );
        assert_eq!(lines[2], "machine studio-c (over the tailnet): up, its room for computers unknown, 0 computers placed there");
        assert!(lines[3].starts_with("warning: machine studio-d (over the tailnet) hasn't answered for too long (timed out). The computers placed there start on another machine"), "{}", lines[3]);
        assert_eq!(lines[4], "machine studio-e (over the tailnet): not asked yet");
        assert!(lines[5].starts_with("warning: machine studio-f (over the tailnet) doesn't answer (401: unauthorized). No computer starts there, and the 0 computers placed there wait"), "{}", lines[5]);
        assert_eq!(lines.len(), 6);
        assert!(machines(&serde_json::json!({ "vms": 0, "memory_mib_max": 6144 })).is_empty(), "one machine's engine: nothing more");
        // what check says of each answer: the machines; a warning for an
        // engine with no placer, naming the step that adds it (one that
        // doesn't answer fails the check: `check`'s `?`)
        let root = scratch();
        let config = config(&root);
        assert_eq!(engine_lines(&config, Some(health)).len(), 6);
        let w = engine_lines(&config, Some(serde_json::json!({ "vms": 0 })));
        assert!(w.len() == 1 && w[0].starts_with("warning: the engine at ") && w[0].contains("no placer") && w[0].contains("install.md Step 4"), "{w:?}");
        assert!(engine_lines(&config, None).is_empty());
        fs::remove_dir_all(&root).unwrap();
    }

    /// Goal (FIN-1237): the box gives its node the machine's memory less
    /// the computers' budget and the system's, and refuses a budget that
    /// leaves chats and pages too little, saying what to set; the node is
    /// told its share, and only a sound one. Valid: the guide's split (the
    /// machine less 8 GB for computers), the least share. Invalid: the
    /// lab's overfilled box (12 GiB of a 14 GiB machine), a budget past
    /// the machine, a machine too small for a box, an engine config with
    /// no budget, a meminfo with no total.
    #[test]
    fn the_box_splits_its_memory_and_refuses_a_split_that_overfills_it() {
        assert_eq!(Split::of(65_536, 65_536 - 8_192).unwrap(), Split { machine_mib: 65_536, computers_mib: 57_344, node_mib: 6_144 });
        assert_eq!(Split::of(16_384, 16_384 - SYSTEM_MIB - NODE_MIN_MIB).unwrap().node_mib, NODE_MIN_MIB, "the least share");
        let lab = Split::of(13_963, 12_288).unwrap_err().to_string();
        assert!(lab.contains("leaves chats and pages 0 MiB") && lab.contains("at most 9867") && lab.contains(ENGINE_CONFIG), "{lab}");
        assert!(Split::of(8_192, 1 << 40).is_err(), "a budget past the machine");
        assert!(Split::of(4_096, 0).unwrap_err().to_string().contains("before any computer"));
        // read as the box reads them
        let root = scratch();
        let (engine, meminfo) = (root.join("engine.json"), root.join("meminfo"));
        fs::write(&meminfo, "MemTotal:       14298344 kB\nMemFree:          1024 kB\n").unwrap();
        fs::write(&engine, r#"{"memory_mib_max": 6144, "pull": true}"#).unwrap();
        assert_eq!(memory_split(&engine, &meminfo).unwrap(), Split { machine_mib: 13_963, computers_mib: 6_144, node_mib: 5_771 });
        fs::write(&engine, r#"{"memory_mib_max": 12288}"#).unwrap();
        assert!(memory_split(&engine, &meminfo).unwrap_err().to_string().contains("at most 9867"));
        fs::write(&engine, r#"{"pull": true}"#).unwrap();
        assert!(memory_split(&engine, &meminfo).unwrap_err().to_string().contains("names no \"memory_mib_max\""));
        fs::write(&meminfo, "MemFree: 1024 kB\n").unwrap();
        assert!(format!("{:#}", memory_split(&engine, &meminfo).unwrap_err()).contains("MemTotal"));
        let config = config(&root);
        assert!(celld_settings(&config, Some(5_771)).unwrap().contains(&(MEMORY_VAR.to_string(), "5771".to_string())));
        assert!(!celld_settings(&config, None).unwrap().iter().any(|(k, _)| k == MEMORY_VAR), "a machine whose memory can't be read: celld finds its own");
        fs::write(&meminfo, "MemTotal:       14298344 kB\n").unwrap();
        assert_eq!(machine_mib(&meminfo).unwrap(), 13_963, "an unsound split's node is told the whole machine");
        fs::remove_dir_all(&root).unwrap();
    }

    /// Goal: `check` refuses an engine config the box can't run on: one
    /// it can't read, one with no front door (computers couldn't reach the
    /// box's names), or one with no list when the release names images to
    /// trust, as sandcastle's own guide writes it at an engine upgrade.
    /// Valid: both settings there, the list's path returned. No list needed
    /// when the release names no image, or the config runs another; a front
    /// door always.
    #[test]
    fn check_refuses_an_engine_without_its_front_door_or_list() {
        let root = scratch();
        let mut config = config(&root);
        let mut rel = release(&root);
        rel.manifest.trusted_images = vec![format!("sha256:{}", "e".repeat(64))];
        let (engine, list) = (root.join("engine.json"), root.join("release-images.json"));
        let refused = |c: &Config, r: &Release| engine_settings(c, r, &engine).unwrap_err().to_string();
        let e = refused(&config, &rel);
        assert!(e.contains("could not be read") && e.contains("install.md Step 4") && !e.contains("chmod"), "missing: {e}");
        fs::write(&engine, "{").unwrap();
        let e = refused(&config, &rel);
        assert!(e.contains("is not JSON") && !e.contains("chmod"), "{e}");
        // unreadable to this user (unless the tests run as root, who reads anything)
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&engine, fs::Permissions::from_mode(0o000)).unwrap();
            if fs::read(&engine).is_err() {
                let e = refused(&config, &rel);
                assert!(e.contains("could not be read") && e.contains(&format!("sudo chmod 0644 {}", engine.display())), "unreadable: {e}");
            }
            fs::set_permissions(&engine, fs::Permissions::from_mode(0o644)).unwrap();
        }
        let front_door = json!({ "hosts": ["chat.example.net"], "ports": { "443": "127.0.0.1:8443" } });
        // sandcastle's guide's own config: neither
        fs::write(&engine, r#"{"memory_mib_max": 8192, "pull": true}"#).unwrap();
        let e = refused(&config, &rel);
        assert!(e.contains("names no \"front_door\"") && e.contains("can't reach chat.example.net") && e.contains(&format!("*.{}", config.fragments)), "{e}");
        fs::write(&engine, json!({ "trusted_images": list, "front_door": null }).to_string()).unwrap();
        assert!(refused(&config, &rel).contains("names no \"front_door\""));
        // one the engine would refuse at its next start
        for door in [json!({}), json!({ "hosts": [], "ports": { "443": "127.0.0.1:8443" } }), json!({ "hosts": ["chat.example.net"] })] {
            fs::write(&engine, json!({ "trusted_images": list, "front_door": door }).to_string()).unwrap();
            assert!(refused(&config, &rel).contains("names no \"front_door\""), "{door}");
        }
        fs::write(&engine, json!({ "front_door": front_door }).to_string()).unwrap();
        let e = refused(&config, &rel);
        assert!(e.contains("names no \"trusted_images\"") && e.contains("nested VM"), "{e}");
        fs::write(&engine, json!({ "front_door": front_door, "trusted_images": 7 }).to_string()).unwrap();
        assert!(refused(&config, &rel).contains("names no \"trusted_images\""));
        // both: the list is the one the engine names
        fs::write(&engine, json!({ "front_door": front_door, "trusted_images": list }).to_string()).unwrap();
        assert_eq!(engine_settings(&config, &rel, &engine).unwrap(), Some(list.clone()));
        // no list needed: another image runs, or the release names none
        fs::write(&engine, json!({ "front_door": front_door }).to_string()).unwrap();
        config.computer_image = Some(format!("celld-image:{}", "c".repeat(64)));
        assert_eq!(engine_settings(&config, &rel, &engine).unwrap(), None);
        config.computer_image = None;
        rel.manifest.trusted_images.clear();
        assert_eq!(engine_settings(&config, &rel, &engine).unwrap(), None);
        // a front door still
        fs::write(&engine, "{}").unwrap();
        assert!(refused(&config, &rel).contains("names no \"front_door\""));
        fs::remove_dir_all(&root).unwrap();
    }

    /// Goal: `check` warns when the engine would build the release's
    /// image in a VM: the list it reads is missing, not one it would read,
    /// or names another image. Valid: the list naming the image: no warning
    /// but root's ownership, which a test's own files can't have.
    #[test]
    fn check_warns_when_the_engine_wont_trust_the_image() {
        let root = scratch();
        let mut rel = release(&root);
        let id = format!("sha256:{}", "e".repeat(64));
        rel.manifest.trusted_images = vec![id.clone()];
        let list = root.join("release-images.json");
        let warn = |r: &Release| trust_warnings(r, &list);
        // a list elsewhere than activate's: its rewrite names it
        let w = warn(&rel);
        assert!(w.len() == 1 && w[0].contains("could not be read") && w[0].contains("--trusted-images"), "{w:?}");
        fs::write(&list, json!({ "images": [format!("sha256:{}", "f".repeat(64))] }).to_string()).unwrap();
        let w = warn(&rel);
        assert!(w.iter().any(|w| w.contains("does not name this release's image") && w.contains(&id)), "{w:?}");
        // one entry the engine can't read spoils the whole list for it
        fs::write(&list, json!({ "images": [&id, "fragment-hermes:latest"] }).to_string()).unwrap();
        assert!(warn(&rel).iter().any(|w| w.contains("not a list of image ids alone")));
        fs::write(&list, json!({ "images": [&id], "all": true }).to_string()).unwrap();
        assert!(warn(&rel).iter().any(|w| w.contains("not a list of image ids alone")));
        fs::write(&list, format!("{}{}", json!({ "images": [&id] }), " ".repeat(64 << 10))).unwrap();
        assert!(warn(&rel)[0].contains("past 65536 bytes"));
        fs::write(&list, json!({ "images": [&id] }).to_string()).unwrap();
        let w = warn(&rel);
        assert!(w.len() == 1 && w[0].contains("not root's"), "only its owner is left: {w:?}");
        fs::remove_dir_all(&root).unwrap();
    }

    /// Goal: one run at a time on a state, as its owner: a second hold of
    /// its run's lock is refused while the first is held, saying why, and
    /// taken once it is let go (a crash lets it go too); a user other than
    /// the state's owner is refused before anything is made there.
    #[test]
    fn one_run_at_a_time_as_the_states_owner() {
        let root = scratch();
        let state = State { root: root.join("state") };
        state.prepare(&release(&root)).unwrap();
        let first = state.hold_run().unwrap();
        let e = state.hold_run().unwrap_err().to_string();
        assert!(e.contains("another fragment-box runs") && e.contains("systemctl"), "{e}");
        drop(first);
        let again = state.hold_run().unwrap();
        drop(again);
        assert!(owned_by(&state.root, 1000, 1000).is_ok());
        let e = owned_by(&state.root, 1000, 0).unwrap_err().to_string();
        assert!(e.contains("belongs to user 1000") && e.contains("runs as user 0"), "{e}");
        fs::remove_dir_all(&root).unwrap();
    }

    /// Goal: a box takes nothing from outside its tailnet unless its config
    /// names a public inbox; with one, the proxy listens on the state
    /// directory's socket, alone in front of the platform's port, and a
    /// delivery reaches it under the platform's own name, from the sender
    /// tailscaled named. A second start while it serves is refused, and it
    /// serves on. Restart: a start after a crash takes the socket it left.
    #[test]
    fn the_public_inbox_is_off_unless_named() {
        use std::io::{Read as _, Write as _};
        let root = scratch();
        let off = config(&root);
        let state = State { root: off.state_dir.clone() };
        state.prepare(&release(&root)).unwrap();
        assert!(public_inbox(&off, &state).unwrap().is_none());
        assert!(!state.public_inbox().exists(), "off: no socket");
        assert!(check_line(&off).contains("off"), "{}", check_line(&off));
        // a stand-in for the node's front door on the platform's port
        let front = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = front.local_addr().unwrap().port();
        let (tx, seen) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for conn in front.incoming() {
                let mut conn = conn.unwrap();
                let mut buf = [0u8; 8192];
                let n = conn.read(&mut buf).unwrap();
                tx.send(String::from_utf8_lossy(&buf[..n]).to_string()).unwrap();
                conn.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 11\r\n\r\n{\"ok\":true}").unwrap();
            }
        });
        let mut on = off;
        on.public_inbox = Some(crate::config::PublicInbox { url: "https://inbox.tailnet.ts.net".into() });
        on.ports.platform = port;
        let ask = |socket: &Path| {
            let mut c = std::os::unix::net::UnixStream::connect(socket).unwrap();
            c.write_all(b"POST /api/f/hooks--k3x9/inbox?t=ab12 HTTP/1.1\r\nx-forwarded-for: 203.0.113.7\r\ncontent-type: application/json\r\ncontent-length: 2\r\n\r\n{}").unwrap();
            let mut out = String::new();
            c.read_to_string(&mut out).unwrap();
            out
        };
        for round in 0..2 {
            let inbox = public_inbox(&on, &state).unwrap().unwrap();
            assert_eq!(inbox.socket(), state.public_inbox());
            if round == 0 {
                let out = ask(inbox.socket());
                assert!(out.starts_with("HTTP/1.1 200 OK") && out.ends_with("{\"ok\":true}"), "{out}");
                let req = seen.recv_timeout(Duration::from_secs(5)).unwrap();
                assert!(req.starts_with("POST /api/f/hooks--k3x9/inbox HTTP/1.1") && req.contains("x-fragment-inbox-token: ab12\r\n"), "the token in its header alone: {req}");
                assert!(req.contains("host: chat.example.net\r\n") && req.contains("cf-connecting-ip: 203.0.113.7\r\n"), "{req}");
                // a second start while it serves is refused, and leaves it be
                assert!(public_inbox(&on, &state).is_err());
                assert!(ask(inbox.socket()).starts_with("HTTP/1.1 200 OK"));
                // a crash: its socket stays, answering no one
                drop(inbox);
                drop(std::os::unix::net::UnixListener::bind(state.public_inbox()).unwrap());
            } else {
                assert!(ask(inbox.socket()).starts_with("HTTP/1.1 200 OK"));
                drop(inbox);
                assert!(!state.public_inbox().exists(), "a stop removes it");
            }
        }
        assert!(check_line(&on).contains("public inbox at https://inbox.tailnet.ts.net"), "{}", check_line(&on));
        fs::remove_dir_all(&root).unwrap();
    }

    /// Goal (FIN-1289): a box runs SimpleX doors on its release's pinned
    /// image, never a build, and says so; a release packed before releases
    /// named one runs none, its node's config without the doors' class, and
    /// says its people can't link SimpleX. Replay: planned and written
    /// again, the same.
    #[test]
    fn a_box_runs_doors_on_its_releases_image_alone() {
        let root = scratch();
        let release = release(&root);
        let config = config(&root);
        let state = State { root: config.state_dir.clone() };
        state.prepare(&release).unwrap();
        let door_class = |fleet: devstack::Fleet| -> Option<serde_json::Value> {
            let mut fleet = fleet;
            fleet.secrets = devstack::Secrets::Vars;
            write_project(&release, &state.node()).unwrap();
            fleet.configure(None, &state.node()).unwrap();
            let local: serde_json::Value = serde_json::from_str(&fs::read_to_string(devstack::local_config(&state.node())).unwrap()).unwrap();
            local["containers"].as_array().unwrap().iter().find(|c| c["class_name"] == devstack::DOOR_CLASS).map(|c| c["images"].clone())
        };
        let image = release.manifest.door_image.clone().unwrap();
        for _ in 0..2 {
            let fleet = plan(&config, &release, &state).unwrap().fleet;
            assert!(fleet.doors);
            assert_eq!(door_class(fleet), Some(json!({ "door": { "image": image } })));
        }
        assert_eq!(doors_said(&release), format!("SimpleX's, on the engine, a 256 MiB VM for each person who links it, image {image}"));
        // a release from before doors: its manifest names no image
        let mut old = release.clone();
        old.manifest.door_image = None;
        let fleet = plan(&config, &old, &state).unwrap().fleet;
        assert!(!fleet.doors && fleet.door_image.is_none());
        assert_eq!(door_class(fleet), None, "no doors' class, so no door is started");
        assert_eq!(doors_said(&old), "none: release r1 names no doors' image, so its people can't link SimpleX");
        fs::remove_dir_all(&root).unwrap();
    }

    /// Goal: a box tells its cell where senders reach its apps' inboxes
    /// only with its public inbox, and allows the messengers its config
    /// names (FIN-1289): unnamed, today's, SimpleX and, with the public
    /// inbox, Slack; never Telegram. `check` and the ready lines say which
    /// are on and off, and, on a release that names no doors' image, that
    /// SimpleX can't run there, whose cell is told so. Replay: planned
    /// again, the same.
    #[test]
    fn a_box_allows_the_messengers_its_config_names() {
        let root = scratch();
        let release = release(&root);
        let off = config(&root);
        let state = State { root: off.state_dir.clone() };
        state.prepare(&release).unwrap();
        let ids = |fleet: &devstack::Fleet| -> Vec<String> { fragment_core::connectors::Policy::parse(fleet.connectors.as_deref().unwrap()).unwrap().entries().iter().map(|c| c.id.clone()).collect() };
        const INBOX: &str = r#""public_inbox": { "url": "https://inbox.tailnet.ts.net" },"#;
        let on = config_with(&root, INBOX);
        let slack_alone = config_with(&root, &format!(r#"{INBOX} "messengers": ["slack"],"#));
        let none = config_with(&root, r#""messengers": [],"#);
        for _ in 0..2 {
            let without = plan(&off, &release, &state).unwrap().fleet;
            assert_eq!((without.inbox_url.as_deref(), ids(&without)), (None, vec!["simplex".to_string()]));
            let with = plan(&on, &release, &state).unwrap().fleet;
            assert_eq!((with.inbox_url.as_deref(), ids(&with)), (Some("https://inbox.tailnet.ts.net"), vec!["simplex".to_string(), "slack".to_string()]));
            assert_eq!(ids(&plan(&slack_alone, &release, &state).unwrap().fleet), ["slack"]);
            assert!(ids(&plan(&none, &release, &state).unwrap().fleet).is_empty(), "none: `[]`");
            assert!(with.doors, "its release names the doors' image");
        }
        // a release from before doors (its manifest names no image)
        let mut old = release.clone();
        old.manifest.door_image = None;
        assert_eq!(messengers_said(&off, &release), "messengers: SimpleX; off: Telegram, Slack");
        assert_eq!(messengers_said(&on, &release), "messengers: SimpleX, Slack; off: Telegram");
        assert_eq!(messengers_said(&off, &old), "messengers: SimpleX; off: Telegram, Slack; SimpleX: not on this release, so Settings doesn't offer it");
        assert_eq!(messengers_said(&on, &old), "messengers: SimpleX, Slack; off: Telegram; SimpleX: not on this release, so Settings doesn't offer it");
        assert_eq!(messengers_said(&slack_alone, &old), "messengers: Slack; off: SimpleX, Telegram");
        assert_eq!(messengers_said(&none, &release), "messengers: none; off: SimpleX, Telegram, Slack");
        // the cell's variables say it: doors run, so nothing is said of them
        let vars = |release: &Release| -> String {
            let mut fleet = plan(&on, release, &state).unwrap().fleet;
            write_project(release, &state.node()).unwrap();
            fleet.secrets = devstack::Secrets::Vars;
            fleet.configure(None, &state.node()).unwrap();
            fs::read_to_string(state.node().join(".dev.vars")).unwrap()
        };
        let now = vars(&release);
        assert!(now.contains("FRAGMENT_INBOX_URL=https://inbox.tailnet.ts.net"), "{now}");
        assert!(now.contains("\"slack\"") && !now.contains("telegram"), "{now}");
        assert!(!now.contains("FRAGMENT_DOORS"), "it runs doors, so its cell offers SimpleX: {now}");
        let before = vars(&old);
        assert!(before.contains("FRAGMENT_DOORS=off"), "it runs no doors, so its cell offers no SimpleX: {before}");
        fs::remove_dir_all(&root).unwrap();
    }

    /// Goal: the box's data never lands in a release, and a state directory
    /// others may read is refused.
    #[test]
    fn state_lives_outside_every_release() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = scratch();
        let release = release(&root);
        let inside = State { root: release.dir.join("state") };
        assert!(inside.prepare(&release).unwrap_err().to_string().contains("outside every release"));
        let link = root.join("state-link");
        fs::create_dir_all(release.dir.join("inside")).unwrap();
        std::os::unix::fs::symlink(release.dir.join("inside"), &link).unwrap();
        let aliased = State { root: link };
        assert!(aliased.prepare(&release).unwrap_err().to_string().contains("outside every release"), "a link into a release is inside it");
        let open = State { root: root.join("open") };
        fs::create_dir_all(&open.root).unwrap();
        fs::set_permissions(&open.root, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(open.prepare(&release).unwrap_err().to_string().contains("chmod 700"));
        fs::remove_dir_all(&root).unwrap();
    }
}
