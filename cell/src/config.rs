//! The fleet's settings, from Worker variables (`cell/.dev.vars` in dev,
//! rendered `vars` at deploy), built once per isolate (`CONFIG`). Nothing about a fleet is a constant in code
//! (docs/cloudflare-v1.md, decision 4): the hostname suffix and the code.storage org
//! arrive here. The fleet's secrets do not: the host secret, the
//! code.storage key, and WorkOS's client id and API key are Secrets Store
//! bindings, read only by keys.rs.

use std::sync::OnceLock;

use fragment_proto::ledger::Plan;
use fragment_proto::{limits, valid_fragment_name, ErrorCode};
use worker::Env;

use crate::error::{CellError, CellResult};

pub struct CodeStorageConfig {
    pub org: String,
    /// The API base, e.g. `https://api.<org>.code.storage`.
    pub api: String,
    /// `CODESTORAGE_REPO_PREFIX`: what this deployment's repos are named
    /// with first (a branch deployment's `<branch>--`), so deployments that
    /// share an org never share a repo.
    pub repo_prefix: String,
}

/// WorkOS AuthKit (phase 4 slice B): fragment's own environment, configured
/// when its client id is bound (`secrets_store::WORKOS_CLIENT`; keys.rs
/// reads it, and its API key, as `keys::workos`).
pub struct WorkOsConfig {
    /// `WORKOS_API_URL` (default https://api.workos.com; dev and the e2e: the fake).
    pub api: String,
    /// Where its people's connection tokens are kept and refreshed
    /// (`FRAGMENT_CONNECTION_TOKENS`, `held_connections::Custody`): this
    /// WorkOS's Pipes (hosted), or each person's Vault (a self-hosted box,
    /// whose WorkOS is its identity door, which has no Pipes). A value it
    /// does not know is a broken deploy.
    pub tokens: fragment_core::held_connections::Custody,
}

/// Stripe (docs/billing.md): configured when its key is bound
/// (`secrets_store::STRIPE_KEY`; keys.rs reads it, and the webhook's
/// signing secret). Without it seats are comped only.
pub struct StripeConfig {
    /// `STRIPE_API_URL` (default https://api.stripe.com; dev and the e2e: the fake).
    pub api: String,
    /// `FRAGMENT_STRIPE_PORTAL`: the deployment's own portal configuration
    /// (never the account's default, which finite-mono's is).
    pub portal: Option<String>,
    /// `FRAGMENT_STRIPE_TAX` (default on): Stripe's automatic tax on a
    /// Checkout, prices before tax (decision 54); `off` where the account
    /// has no tax settings (a sandbox).
    pub tax: bool,
}

/// The finite.computer move's settings (`FRAGMENT_MIGRATIONS_MOVER`,
/// `FRAGMENT_MIGRATIONS_CUTOFF_MS`: plain values, read with no decoder).
pub struct MigrationsConfig {
    /// The mover's key, 64 hex (`mover`, an npub): its NIP-98 signature
    /// alone reaches the mover's routes. The mover holds the key; this
    /// deployment holds no secret for it.
    pub mover: String,
    /// Phase 2's cutoff, ms since the epoch (`cutoff_ms`): unanswered moves
    /// are staged and retired from then on. None: no phase 2 yet.
    pub cutoff_ms: Option<i64>,
}

/// The account's Workers Logs, which the operators' glance reads
/// (`fragment_core::glance`): configured when its read-only key is bound
/// (`secrets_store::OBSERVABILITY_READ`) and the account and this
/// deployment's Worker are named.
pub struct ObservabilityConfig {
    /// `FRAGMENT_ACCOUNT_ID`, which a deploy that binds the key writes.
    pub account_id: String,
    /// `FRAGMENT_WORKER_NAME`, this deployment's Worker, which a deploy
    /// that binds the key writes beside it: its lines alone are counted
    /// (an account holds other deployments).
    pub script: String,
    /// `CLOUDFLARE_API_URL` (default https://api.cloudflare.com/client/v4;
    /// dev and the e2e: the fake).
    pub api: String,
}

pub struct Config {
    /// `FRAGMENT_CONNECTORS`: the connectors an owner may link, and their
    /// relay targets; absent, `connectors::Policy::default()` (docs/computers.md, "Connector policy").
    pub connectors: fragment_core::connectors::Policy,
    /// `FRAGMENT_DOORS=off`: the deployment runs no SimpleX doors (no door
    /// container: a deploy config without `doors`, or a local node's
    /// `Fleet::doors` off, which drop the class and write this beside it),
    /// so Settings offers no SimpleX (`connectors::Policy::offered`). Unset,
    /// it runs them.
    pub doors: bool,
    /// `CODESTORAGE_ORG` (required) and the settings beside it.
    codestorage: CodeStorageConfig,
    /// `FRAGMENT_HOST_SUFFIX`: fragments are served from `<name>.<suffix>`.
    /// Every deployment names one.
    pub host_suffix: String,
    /// `FRAGMENT_HOST_LABEL_SUFFIX` (`--<branch>`): a branch deployment's
    /// fragments are `<name>--<branch>.<suffix>`, beside the other
    /// branches' in one zone.
    host_label_suffix: Option<String>,
    /// `FRAGMENT_UPLOAD_MAX_BYTES` (the deploy config's `upload_max_bytes`;
    /// default `limits::UPLOAD_MAX_BYTES_DEFAULT`, at most
    /// `limits::BLOB_MAX_BYTES`): the zone's request limit, the most one
    /// file a person sends may be. The list and a page's hello tell clients.
    pub uploads: fragment_proto::UploadLimits,
    /// `FRAGMENT_POLL_INTERVAL_S`: a busy fragment's pass, and the poll backstop (default 300).
    pub poll_interval_ms: i64,
    /// `FRAGMENT_EGRESS_LOCAL=allow`: jobs may fetch private and loopback
    /// addresses (dev and e2e fleets, which call local fakes). Never on a
    /// shared fleet.
    pub egress_local: bool,
    /// `FRAGMENT_PLATFORM_AGENTS=on` (the deploy config's
    /// `platform_agents`): operators may run an agent on the platform
    /// (finite_agent.rs). Off, its route is none, and its class and module
    /// are deployed and never used (Paul, 2026-12-09: dark in production).
    pub platform_agents: bool,
    /// `FRAGMENT_PRIVATE_HOMES` (the deploy config's `private_homes.homes`):
    /// whose private home is where (docs/api.md, "A private agent";
    /// `fragment_core::private_home`). Empty: no one has one, and nothing
    /// of it shows.
    pub private_homes: Vec<fragment_core::private_home::Home>,
    /// `FRAGMENT_HOME_OF` (a private home's; FIN-1266): the platform this
    /// cell is its owner's home at, that platform's fragments, and its
    /// owner's email (`fragment_core::places::HomeOf`). Its shell shows
    /// that platform's things beside its own, through the key it keeps for
    /// its owner there (`places::key`). Absent, this cell is no home.
    pub home_of: Option<fragment_core::places::HomeOf>,
    /// `FRAGMENT_SHARING=members` (a private home's, FIN-1254): nothing
    /// here is shared beyond its members. Every fragment is served as
    /// members only, whatever its owner set before, a new app is made so,
    /// and its link and public are refused (`fragment_core::permit::
    /// Shareable`; reach.rs `beyond_members`). Unset, each is shared as its
    /// owner sets it; any other value is a broken deploy.
    pub shareable: fragment_core::permit::Shareable,
    /// `FRAGMENT_EGRESS_ALLOW` (the deploy config's `egress_allow`, comma
    /// separated): the local hosts an operator opens to jobs, push
    /// endpoints and subscriptions (a self-hosted org's intranet), never
    /// loopback, link-local, localhost or the platform's own
    /// (`fragment_core::egress::Allow`). Unset: none, public only.
    pub egress_allow: fragment_core::egress::Allow,
    /// The shortest wait before a delivery, or a card's shot, is tried
    /// again (10 s; the wait grows with the delivery's age, and a shot's
    /// doubles), and the longest (an hour). `FRAGMENT_DELIVERY_RETRY_S`
    /// pins both: a test fleet's fixed pace.
    pub delivery_retry_s: u32,
    pub delivery_retry_max_s: u32,
    /// `AI_GATEWAY_ID`: the AI Gateway the model route calls through
    /// (models.rs): the deployment's own, named, since `default` makes a
    /// gateway that logs (spike S4).
    pub ai_gateway_id: Option<String>,
    /// `FRAGMENT_AI_URL`: dev and the e2e only. The model route POSTs the
    /// AI binding's input to `<url>/run/<model>` instead (a fake at the
    /// vendor boundary, labeled so: models.rs) and needs no gateway.
    pub ai_url: Option<String>,
    /// `FRAGMENT_MAIL_FROM`: a bare address or unquoted `Name <address>`
    /// (the deploy config's `mail_from`), on a domain onboarded to Email
    /// Sending; none: the deployment sends no mail (mail.rs).
    pub mail_from: Option<fragment_core::mail::Sender>,
    /// `FRAGMENT_MAIL_URL`: dev and the e2e only. Mail is POSTed to
    /// `<url>/send` (the binding's input) instead: a fake at the vendor
    /// boundary, which never sends it.
    pub mail_url: Option<String>,
    /// `FRAGMENT_INBOUND_EMAIL_DOMAIN` (or `INBOUND_EMAIL_DOMAIN`): the apex
    /// domain whose Cloudflare Email Routing catch-all delivers into brains
    /// (production: `finite.place`, preview: `finite.build`, dev/e2e:
    /// `fragment.localhost`). Unset: inbound email is off.
    pub inbound_email_domain: Option<String>,
    /// `FRAGMENT_INBOUND_EMAIL_PREFIX` (or `INBOUND_EMAIL_PREFIX`): optional
    /// local-part prefix for preview branch routing (e.g. `p5.`).
    pub inbound_email_prefix: Option<String>,
    workos: Option<WorkOsConfig>,
    /// Stripe, when the deployment sells seats (`stripe()` says why not);
    /// `stripe::client` takes it as it is.
    pub stripe: Option<StripeConfig>,
    /// The logs the glance reads; none: not configured.
    pub observability: Option<ObservabilityConfig>,
    /// `FRAGMENT_PLATFORM_URL` (required): the platform's own origin, where
    /// sign-in and the platform session live (e.g. https://finite.chat).
    /// It is also the contact a push's VAPID token names (`sub`, RFC 8292):
    /// a push service may refuse one it cannot reach (Apple's answers 403
    /// `BadJwtToken`).
    pub platform_url: String,
    /// Only the managed dev branch deployer supplies these provider URIs.
    preview_callbacks: std::collections::BTreeMap<String, String>,
    /// `FRAGMENT_CHANGELOG_FRAGMENT` (optional): the deployment's public
    /// changelog fragment, as a local fragment name or external `https://` URL.
    pub changelog_fragment: Option<fragment_core::notice::ChangelogTarget>,
    /// `FRAGMENT_INBOX_URL` (optional): where outside senders reach apps'
    /// inboxes (`POST <it>/api/f/<name>/inbox`), when that is not the
    /// platform's origin: a self-hosted box's public inbox, the one route
    /// it opens to the internet (crates/devstack/src/public_inbox.rs).
    /// Absent, senders use the platform's.
    pub inbox_url: Option<String>,
    /// `FRAGMENT_EMBEDDED_BY` (optional): the one other site's origin whose
    /// page may frame this platform's own (a private home's, framed by
    /// finite.chat: docs/api.md, "Embedded"): the shell's page names it in
    /// `frame-ancestors`, as do the frames inside it (`shown`), and a
    /// sign-in in its frame keeps its cookies in its partition
    /// (`auth::Jar`). Absent, no other site's page frames the platform's.
    pub embedded_by: Option<String>,
    /// `FRAGMENT_DEFAULT_PLAN`: a new person's plan (docs/ledger.md):
    /// `guest`, the default and production's, or `seat` or
    /// `seat_always_on` (dev and the e2e: `seat`).
    pub default_plan: Plan,
    /// `FRAGMENT_OPERATORS`: keys and identities, as npubs or 64 hex
    /// (`parse_list` reads each as 64 hex), that grant credit and set
    /// plans, seats and overdrafts.
    operators: Option<Result<Vec<String>, String>>,
    /// `FRAGMENT_MIGRATIONS_*` (the deploy config's `migrations`): the
    /// finite.computer move (docs/migrations.md). Without it, none of its
    /// routes answer.
    pub migrations: Option<MigrationsConfig>,
    /// `FRAGMENT_TEST_SECRET` (a Worker secret): the test levers
    /// (`/api/test/*`) answer requests that carry it, on a local fleet or a
    /// branch deployment only (`fragment_core::levers`). Without it they
    /// are no route, as on production.
    pub test_secret: Option<fragment_core::levers::TestSecret>,
    /// Whether this fleet has test levers (`test_secret` is set): the
    /// cells' test controls answer only on one, and only through the
    /// router's routes, which check the secret.
    pub test_hooks: bool,
    /// A branch deployment's levers reach the e2e's own things alone
    /// (`fragment_core::levers::Fleet::Branch`): its `e2e-…` fragments and
    /// its e2e people's ledgers, never the registry's, and its e2e people
    /// are made within a day's caps. A local fleet's reach everything.
    pub levers_scoped: bool,
    /// `FRAGMENT_DEPLOY_ID`: which deployment this is (the deploy sets it;
    /// `/healthz` answers it in `x-fragment-deploy`; default `dev`). It is
    /// the release every call into a platform object carries, and every
    /// object admits only its own (fragment_core::release): a Worker
    /// variable, so the Worker and every object of one deploy run one value.
    pub deploy_id: String,
    /// `FRAGMENT_CLI_VERSION`: the published CLI release this deployment
    /// names (`x-fragment-cli`) and its `/cli/` install sends each machine
    /// to (lib.rs `cli_download`): the one CI published and verified for its
    /// inputs, else the one finite.chat named as it deployed (a preview, a
    /// branch, dev, a production deploy whose release failed); a box's, the
    /// one it was packed with. Absent where none was named.
    pub cli_version: Option<String>,
    /// `FRAGMENT_DEPLOYED_AT`: when this release was deployed, whole
    /// seconds since 1970 (the deploy sets it; none where a fleet sets none,
    /// dev's default), which the platform's page names (shell.rs). A Worker
    /// variable, as the release is.
    pub deployed_at: Option<u64>,
    /// `FRAGMENT_PROVIDERS` (and its parts after it, `providers`): the
    /// provider catalog (`fragment_core::catalog`),
    /// every credential a computer's guest may use: the WorkOS Pipes
    /// connections, the operator's keys (each bound as
    /// `secrets_store::operator_key` names it, and each priced, which is the
    /// price book's `keys`) and people's own keys, each with its hosts, its
    /// placements and its environment variables. None by default.
    /// `FRAGMENT_PRICE_BOOK_VERSION` (default the defaults',
    /// `fragment_core::price::DEFAULT_BOOK_VERSION`; the book's is the higher
    /// of the two) is informational (#451).
    pub providers: fragment_core::catalog::Catalog,
    /// The price book this release charges with (`configured_book`): the
    /// core's defaults at `FRAGMENT_PRICES`' fee and margin (a self-hosted
    /// box's none), each OpenRouter slot's ceiling from `models`, the
    /// operator keys' prices from `providers`, and the version. Built and checked once per isolate; every call into a
    /// ledger is its own release's, so a ledger keeps none of its own
    /// (decision 62).
    pub book: fragment_core::price::PriceBook,
    /// `FRAGMENT_MODELS` (the deploy config's `models`, less its keys): where
    /// each of the model route's names runs, its tiers', `fallback` (a
    /// tier's call is made on it once more when its own fails before
    /// answering) and `vision` (a runtime's calls about an image): a Workers
    /// AI model, or a model on an OpenAI-compatible API, whose key is bound
    /// for its slot (`secrets_store::model_key`). Each slot unnamed is on
    /// Workers AI as before (`fragment_core::models::Models`); one out of
    /// shape, or whose model neither the price book nor its slot's ceiling
    /// prices (one on OpenRouter names its ceiling), is refused, at the
    /// deploy and here. A local fleet's may name its fake on
    /// 127.0.0.1.
    pub models: fragment_core::models::Models,
    /// `FRAGMENT_SWAP_UPSTREAM` (the e2e only): a swapped request goes here,
    /// its host in `x-fragment-upstream-host`, instead of to its host.
    pub swap_upstream: Option<String>,
}

fn var(env: &Env, name: &str) -> Option<String> {
    env.var(name).ok().map(|v| v.to_string().trim().to_string()).filter(|s| !s.is_empty())
}

/// The provider catalog (`FRAGMENT_PROVIDERS`, then `FRAGMENT_PROVIDERS_2`
/// and on, while there is a next: `catalog::part_var`): a deployment whose
/// is malformed is refused at its first request (the deploy checks it
/// first). None by default.
fn providers(env: &Env) -> fragment_core::catalog::Catalog {
    use fragment_core::catalog::{part_var, Catalog, PROVIDERS_MAX};
    // a part holds one row at least
    let parts: Vec<String> = (1..=PROVIDERS_MAX).map_while(|n| var(env, &part_var(n))).collect();
    Catalog::parse_parts(parts.iter().map(String::as_str)).unwrap_or_else(|e| panic!("FRAGMENT_PROVIDERS: {e}"))
}

/// Where this fleet runs, as its levers see it (`levers::fleet_of`): its
/// fragments' hosts carry a branch's mark, or it lets jobs reach local
/// addresses (dev's and the e2e's), or neither.
fn levers_fleet(local: bool, branch: bool) -> fragment_core::levers::Fleet {
    fragment_core::levers::fleet_of(branch, local)
}

/// `FRAGMENT_EGRESS_LOCAL`: whether jobs may reach local addresses (dev's
/// and the e2e's fleets).
fn egress_local(env: &Env) -> bool {
    var(env, "FRAGMENT_EGRESS_LOCAL").as_deref() == Some("allow")
}

/// Its release, as every build reads it, each as `Config` derives it: the
/// release every call into an object carries and is checked against
/// (`routed::stamp`), and whether this fleet has test levers. What an object in a Wasm module of its own reads of its
/// deployment (lib.rs, "One Worker, several Wasm modules") besides its own
/// settings (`Computer`): not `Config`, whose build parses every setting
/// (the models, the connectors, the egress list), code and time such a
/// module would carry and spend again at its first object.
pub struct Release {
    pub deploy_id: String,
    /// SearchIndex's alone: the Computer reads its own (`Computer`), and
    /// the cell's build its `Config`'s.
    #[cfg(feature = "search_index")]
    pub test_hooks: bool,
}

static RELEASE: OnceLock<Release> = OnceLock::new();

impl Release {
    /// The isolate's (`RELEASE`), as `Config::from_env` keeps its own.
    pub fn from_env(env: &Env) -> &'static Release {
        let release = RELEASE.get_or_init(|| Release {
            deploy_id: deploy_id(env),
            #[cfg(feature = "search_index")]
            test_hooks: test_secret(env, levers_fleet(egress_local(env), var(env, "FRAGMENT_HOST_LABEL_SUFFIX").is_some())).is_some(),
        });
        assert_eq!(deploy_id(env), release.deploy_id, "a Worker variable changed under a running isolate");
        release
    }
}

/// What the Computer's own Wasm module reads of its deployment (lib.rs,
/// "One Worker, several Wasm modules"; FIN-983): the settings its object
/// reads, each built by the function `Config`'s build uses for it, so the
/// two never differ, and nothing else: not the egress list, the uploads,
/// Stripe, the mail or the operators, which the router alone reads.
#[cfg(feature = "computer")]
pub struct Computer {
    pub deploy_id: String,
    pub test_hooks: bool,
    pub levers_scoped: bool,
    pub providers: fragment_core::catalog::Catalog,
    pub connectors: fragment_core::connectors::Policy,
    pub models: fragment_core::models::Models,
    pub book: fragment_core::price::PriceBook,
    /// `FRAGMENT_COMPUTER_IMAGE`: the image a new computer is pinned to (a
    /// name in wrangler.jsonc's `containers` images). Unset, the deployment
    /// makes no computers.
    pub computer_image: Option<String>,
    /// `FRAGMENT_COMPUTER_SNAPSHOTS=off`: computers sleep without a
    /// container snapshot and wake from their image and backup (local
    /// workerd takes no snapshots).
    pub computer_snapshots: bool,
    /// `FRAGMENT_COMPUTER_DISKS` (the deploy config's `computers.disks`):
    /// the images, by name, whose `/data` is an FPAC disk (docs/computers.md,
    /// "A disk"). A computer made pinned to one of them is made on a disk;
    /// none else, and none made before. Unset or empty: none (production
    /// today).
    pub computer_disks: Vec<String>,
    /// `FRAGMENT_DISK_CLEANER=delete` (the deploy config's
    /// `computers.disk_cleaner`): the disks' cleaner deletes what its plan
    /// names (docs/computers.md, "A disk"). Unset: it plans and says what it
    /// would delete, and deletes nothing (approved on 2026-12-01: plan-only
    /// on preview until it is flipped).
    pub disk_cleaner_deletes: bool,
    /// `FRAGMENT_COMPUTER_UNSAVED_MAX_MS` (the deploy config's
    /// `computers.unsaved_max_ms`): how long a computer whose sleep's save
    /// keeps failing stays awake before it sleeps unsaved. See
    /// docs/computers.md, Lifecycle, and `fragment_core::computer`.
    pub computer_unsaved_max_ms: i64,
    /// `FRAGMENT_COMPUTER_PIN`: the address a computer's runtime answers
    /// every intercepted name with, and whose intercepts match a request's
    /// Host or TLS server name at any address (Cloudflare's, local
    /// workerd's): its guest pins the platform's names to it at once
    /// (`FRAGMENT_INTERNAL_PIN`, docs/computers.md "The platform's names"),
    /// so no lookup of one asks public DNS. Unset: none pinned (celld's
    /// engine answers each name itself, at an address of its own).
    pub computer_pin: Option<String>,
    /// `FRAGMENT_SUPPORT_URL` (the deploy config's `support_url`): where a
    /// person whose computer will not start gets help, an `https:` page or
    /// a `mailto:` address (`fragment_core::computer::support_url_ok`).
    /// Unset, the shell shows them what to tell whoever runs it.
    pub support_url: Option<String>,
    /// `FRAGMENT_CHANGELOG_FRAGMENT` (the deploy config's `changelog_fragment`):
    /// where update notices link "What's new".
    pub changelog_fragment: Option<fragment_core::notice::ChangelogTarget>,
    codestorage: CodeStorageConfig,
    workos: Option<WorkOsConfig>,
    host_suffix: String,
    host_label_suffix: Option<String>,
    platform_url: String,
}

#[cfg(feature = "computer")]
static COMPUTER: OnceLock<Computer> = OnceLock::new();

#[cfg(feature = "computer")]
impl Computer {
    /// The isolate's (`COMPUTER`): built once, from `env`'s variables, as
    /// `Config::from_env` keeps its own.
    pub fn from_env(env: &Env) -> &'static Computer {
        let cfg = COMPUTER.get_or_init(|| Computer::build(env));
        assert_eq!(deploy_id(env), cfg.deploy_id, "a Worker variable changed under a running isolate");
        cfg
    }

    fn build(env: &Env) -> Computer {
        let host_label_suffix = host_label_suffix(env);
        let egress_local = egress_local(env);
        let levers_fleet = levers_fleet(egress_local, host_label_suffix.is_some());
        let test_secret = test_secret(env, levers_fleet);
        let (providers, models) = (providers(env), models(env, egress_local));
        Computer {
            deploy_id: deploy_id(env),
            test_hooks: test_secret.is_some(),
            levers_scoped: levers_scoped(test_secret.as_ref(), levers_fleet),
            book: configured_book(&providers, &models, book_version(env), prices(env)),
            providers,
            models,
            connectors: connectors(env),
            computer_image: var(env, "FRAGMENT_COMPUTER_IMAGE"),
            computer_snapshots: var(env, "FRAGMENT_COMPUTER_SNAPSHOTS").as_deref() != Some("off"),
            computer_disks: var(env, "FRAGMENT_COMPUTER_DISKS").map(|v| v.split(',').map(str::trim).filter(|n| !n.is_empty()).map(str::to_string).collect()).unwrap_or_default(),
            disk_cleaner_deletes: var(env, "FRAGMENT_DISK_CLEANER").as_deref() == Some("delete"),
            computer_unsaved_max_ms: var(env, "FRAGMENT_COMPUTER_UNSAVED_MAX_MS")
                .map(|v| v.parse::<i64>().ok().filter(|ms| *ms >= 0).unwrap_or_else(|| panic!("FRAGMENT_COMPUTER_UNSAVED_MAX_MS is a whole number of ms, not {v:?}")))
                .unwrap_or(fragment_core::computer::UNSAVED_MAX_MS_DEFAULT),
            computer_pin: var(env, "FRAGMENT_COMPUTER_PIN").map(|a| {
                assert!(a.parse::<std::net::Ipv4Addr>().is_ok(), "FRAGMENT_COMPUTER_PIN is an IPv4 address, not {a:?}");
                a
            }),
            support_url: support_url(env),
            changelog_fragment: changelog_fragment(env),
            codestorage: codestorage(env),
            workos: workos(env),
            host_suffix: host_suffix(env),
            host_label_suffix,
            platform_url: platform_url(env),
        }
    }

    pub fn codestorage(&self) -> &CodeStorageConfig {
        &self.codestorage
    }

    pub fn workos(&self) -> CellResult<&WorkOsConfig> {
        configured_workos(&self.workos)
    }

    fn host_label_suffix(&self) -> &str {
        self.host_label_suffix.as_deref().unwrap_or("")
    }

    /// A computer's own origin (its ports are served there), on the
    /// platform's scheme and port; `None` for an id that is no computer's.
    pub fn computer_origin(&self, id: &str) -> Option<String> {
        let suffix = &self.host_suffix;
        let label = fragment_proto::computer::computer_label(id)?;
        let platform = url::Url::parse(&self.platform_url).ok()?;
        let port = platform.port().map(|p| format!(":{p}")).unwrap_or_default();
        Some(format!("{}://{label}{}.{suffix}{port}", platform.scheme(), self.host_label_suffix()))
    }

    /// Resolved URL of the configured changelog fragment, on the platform's
    /// scheme and port (for local fragment names) or as configured (for external URLs).
    pub fn changelog_url(&self) -> Option<String> {
        let target = self.changelog_fragment.as_ref()?;
        let platform = url::Url::parse(&self.platform_url).ok()?;
        let port = platform.port().map(|p| format!(":{p}")).unwrap_or_default();
        let suffix = &self.host_suffix;
        let branch = self.host_label_suffix();
        Some(target.resolve(|name| format!("{}://{name}{branch}.{suffix}{port}", platform.scheme())))
    }
}

/// What the Registry's own Wasm module reads of its deployment (lib.rs,
/// "One Worker, several Wasm modules"; FIN-983): its release (`Release`),
/// the two caps no one else reads (in its build alone), and the settings
/// it shares with the router, which `Config`'s build takes from this one's,
/// so the two never differ and each build parses them with one code. Not the
/// models, the connectors, the egress list, the uploads or the operators,
/// which it never reads.
pub struct Registry {
    #[cfg(feature = "registry")]
    pub release: &'static Release,
    pub test_hooks: bool,
    pub levers_scoped: bool,
    pub providers: fragment_core::catalog::Catalog,
    /// `FRAGMENT_SIGNINS_PENDING_MAX`: sign-ins begun and not finished that
    /// the Registry keeps before it lets the oldest go (default
    /// `SIGNINS_PENDING_MAX_DEFAULT`).
    #[cfg(feature = "registry")]
    pub signins_pending_max: u64,
    /// `FRAGMENT_CLI_BEGINS_PER_IP_MINUTE`: CLI codes one address may ask
    /// for a minute (default `CLI_BEGINS_PER_IP_MINUTE_DEFAULT`).
    #[cfg(feature = "registry")]
    pub cli_begins_per_ip_minute: u32,
    /// `FRAGMENT_EGRESS_LOCAL=allow`, as `Config`'s: a connection's token
    /// exchange may reach a local endpoint (dev's and the e2e's fleets).
    #[cfg(feature = "registry")]
    pub egress_local: bool,
    workos: Option<WorkOsConfig>,
    /// As `Config`'s.
    pub stripe: Option<StripeConfig>,
    mail_from: Option<fragment_core::mail::Sender>,
    mail_url: Option<String>,
    host_label_suffix: Option<String>,
    platform_url: String,
    /// `FRAGMENT_ALLOWED_EMAILS`: optional comma-separated list of verified
    /// emails allowed to sign in (plus any guest emails operators add live to
    /// `signin_allowlist`). Absent or empty: unrestricted (production's
    /// default). Malformed: fails closed at sign-in.
    #[cfg(feature = "registry")]
    pub allowed_emails: Option<Result<Vec<String>, String>>,
    /// As `Config`'s.
    preview_callbacks: std::collections::BTreeMap<String, String>,
}

#[cfg(feature = "registry")]
static REGISTRY: OnceLock<Registry> = OnceLock::new();

impl Registry {
    #[cfg(feature = "registry")]
    /// The isolate's (`REGISTRY`): built once, from `env`'s variables, as
    /// `Config::from_env` keeps its own.
    pub fn from_env(env: &Env) -> &'static Registry {
        let cfg = REGISTRY.get_or_init(|| Registry::build(env).0);
        assert_eq!(deploy_id(env), cfg.release.deploy_id, "a Worker variable changed under a running isolate");
        cfg
    }

    /// Its settings, and the test secret its levers' are derived from
    /// (which `Config` keeps, and it does not).
    fn build(env: &Env) -> (Registry, Option<fragment_core::levers::TestSecret>) {
        let host_label_suffix = host_label_suffix(env);
        let local = egress_local(env);
        let levers_fleet = levers_fleet(local, host_label_suffix.is_some());
        let test_secret = test_secret(env, levers_fleet);
        let registry = Registry {
            #[cfg(feature = "registry")]
            release: Release::from_env(env),
            test_hooks: test_secret.is_some(),
            levers_scoped: levers_scoped(test_secret.as_ref(), levers_fleet),
            providers: providers(env),
            #[cfg(feature = "registry")]
            signins_pending_max: var(env, "FRAGMENT_SIGNINS_PENDING_MAX")
                .and_then(|s| s.parse::<u64>().ok())
                .filter(|n| *n >= 1)
                // the registry counts rows as i64; a larger setting means "no cap to speak of"
                .map(|n| n.min(i64::MAX as u64))
                .unwrap_or(fragment_proto::limits::SIGNINS_PENDING_MAX_DEFAULT),
            #[cfg(feature = "registry")]
            cli_begins_per_ip_minute: var(env, "FRAGMENT_CLI_BEGINS_PER_IP_MINUTE")
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|n| *n >= 1)
                .unwrap_or(fragment_proto::limits::CLI_BEGINS_PER_IP_MINUTE_DEFAULT),
            #[cfg(feature = "registry")]
            egress_local: local,
            workos: workos(env),
            stripe: stripe(env),
            mail_from: mail_from(env),
            mail_url: mail_url(env),
            host_label_suffix,
            platform_url: platform_url(env),
            #[cfg(feature = "registry")]
            allowed_emails: var(env, "FRAGMENT_ALLOWED_EMAILS")
                .filter(|raw| !raw.trim().is_empty())
                .map(|raw| fragment_core::registry::allowlist::parse_env_list(&raw)),
            preview_callbacks: preview_callbacks(env),
        };
        (registry, test_secret)
    }

    #[cfg(feature = "registry")]
    /// As `Config::host_label_suffix`.
    pub fn host_label_suffix(&self) -> &str {
        self.host_label_suffix.as_deref().unwrap_or("")
    }

    #[cfg(feature = "registry")]
    /// As `Config::stripe`.
    pub fn stripe(&self) -> CellResult<&StripeConfig> {
        configured_stripe(&self.stripe)
    }

    #[cfg(feature = "registry")]
    /// As `Config::stripe_deployment`.
    pub fn stripe_deployment(&self) -> &str {
        &self.platform_url
    }

    #[cfg(feature = "registry")]
    pub fn workos(&self) -> CellResult<&WorkOsConfig> {
        configured_workos(&self.workos)
    }

    /// As `Config::connection_callback`.
    #[cfg(feature = "registry")]
    pub fn connection_callback(&self, provider: &str) -> fragment_core::connection_signin::Callback {
        fragment_core::connection_signin::Callback::new(&self.platform_url, provider, self.preview_callbacks.get(provider).map(String::as_str))
    }

    #[cfg(feature = "registry")]
    /// As `Config::platform`.
    pub fn platform(&self) -> String {
        self.platform_url.clone()
    }

    #[cfg(feature = "registry")]
    /// As `Config::mailing`.
    pub fn mailing(&self) -> Mailing<'_> {
        Mailing { from: self.mail_from.as_ref(), url: self.mail_url.as_deref(), test_hooks: self.test_hooks }
    }
}

/// What reads a person's connections (connections.rs, `keys::workos`): the
/// catalog's providers, the deployment's WorkOS, and the platform's origin
/// (a sign-in's callback). The cell's `Config`, the Computer's own
/// (`Computer`) and the Registry's (`Registry`) each answer it, so one code
/// serves every build and none carries another's settings.
pub trait Connecting {
    fn catalog(&self) -> &fragment_core::catalog::Catalog;
    fn workos(&self) -> CellResult<&WorkOsConfig>;
    fn platform(&self) -> String;
}

impl Connecting for Config {
    fn catalog(&self) -> &fragment_core::catalog::Catalog {
        &self.providers
    }
    fn workos(&self) -> CellResult<&WorkOsConfig> {
        Config::workos(self)
    }
    fn platform(&self) -> String {
        Config::platform(self)
    }
}

#[cfg(feature = "computer")]
impl Connecting for Computer {
    fn catalog(&self) -> &fragment_core::catalog::Catalog {
        &self.providers
    }
    fn workos(&self) -> CellResult<&WorkOsConfig> {
        Computer::workos(self)
    }
    fn platform(&self) -> String {
        self.platform_url.clone()
    }
}

#[cfg(feature = "registry")]
impl Connecting for Registry {
    fn catalog(&self) -> &fragment_core::catalog::Catalog {
        &self.providers
    }
    fn workos(&self) -> CellResult<&WorkOsConfig> {
        Registry::workos(self)
    }
    fn platform(&self) -> String {
        Registry::platform(self)
    }
}

/// The deployment's mail settings, as mail.rs sends with them: its
/// sender, the mail fake's address (dev and the e2e), and whether it has
/// test levers (an e2e person's mail goes nowhere on a preview). Borrowed
/// from the cell's `Config` or the Registry's own (`Registry`), so mail.rs
/// is one code for both.
#[derive(Clone, Copy)]
pub struct Mailing<'a> {
    pub from: Option<&'a fragment_core::mail::Sender>,
    pub url: Option<&'a str>,
    pub test_hooks: bool,
}

/// `FRAGMENT_HOST_SUFFIX`, without a leading dot, lower case: where
/// fragments are served (a host name, or the isolate does not start).
fn host_suffix(env: &Env) -> String {
    let host_suffix = var(env, "FRAGMENT_HOST_SUFFIX").map(|s| s.trim_start_matches('.').to_ascii_lowercase()).expect("FRAGMENT_HOST_SUFFIX names where fragments are served");
    assert!(fragment_core::frames::is_origin(&format!("https://{host_suffix}")), "FRAGMENT_HOST_SUFFIX is a host name");
    host_suffix
}

/// `FRAGMENT_HOST_LABEL_SUFFIX`, lower case: a branch deployment's
/// fragments share its zone with other branches'.
/// `FRAGMENT_SUPPORT_URL`: where a person whose computer will not start
/// gets help (`Computer::support_url`), read by each computer and by the
/// router's list of them (`crate::computer::listed`).
pub fn support_url(env: &Env) -> Option<String> {
    var(env, "FRAGMENT_SUPPORT_URL").map(|u| {
        assert!(fragment_core::computer::support_url_ok(&u), "FRAGMENT_SUPPORT_URL is an https: page or a mailto: address, not {u:?}");
        u
    })
}

fn host_label_suffix(env: &Env) -> Option<String> {
    let host_label_suffix = var(env, "FRAGMENT_HOST_LABEL_SUFFIX").map(|s| s.to_ascii_lowercase());
    assert!(
        host_label_suffix.as_deref().is_none_or(valid_label_suffix),
        "FRAGMENT_HOST_LABEL_SUFFIX is `--` and a branch name (1-{} of a-z, 0-9 and single dashes inside)",
        fragment_proto::limits::BRANCH_MAX_BYTES
    );
    host_label_suffix
}

/// `FRAGMENT_PLATFORM_URL`: the platform's origin, named in frames'
/// `frame-ancestors` and messages' targets (fragment_core::frames), so it
/// is one exactly.
fn platform_url(env: &Env) -> String {
    let platform_url = var(env, "FRAGMENT_PLATFORM_URL").map(|u| u.trim_end_matches('/').to_string()).unwrap_or_default();
    assert!(fragment_core::frames::is_origin(&platform_url), "FRAGMENT_PLATFORM_URL (required) is an origin (scheme://host[:port], lower case, no path)");
    platform_url
}

/// `FRAGMENT_INBOX_URL`: an origin, as the platform's is, or none.
fn inbox_url(env: &Env) -> Option<String> {
    let url = var(env, "FRAGMENT_INBOX_URL")?.trim_end_matches('/').to_string();
    assert!(fragment_core::frames::is_origin(&url), "FRAGMENT_INBOX_URL is an origin (scheme://host[:port], lower case, no path)");
    Some(url)
}

/// `FRAGMENT_EMBEDDED_BY`: an origin, as the platform's is, over https and
/// another site than `platform`'s (`frames::embedder_refused`), or none.
fn embedded_by(env: &Env, platform: &str) -> Option<String> {
    let url = var(env, "FRAGMENT_EMBEDDED_BY")?.trim_end_matches('/').to_string();
    assert!(fragment_core::frames::is_origin(&url), "FRAGMENT_EMBEDDED_BY is an origin (scheme://host[:port], lower case, no path)");
    if let Some(why) = fragment_core::frames::embedder_refused(&url, platform) {
        panic!("FRAGMENT_EMBEDDED_BY: {why}");
    }
    Some(url)
}

/// `FRAGMENT_CONNECTORS`: the connectors an owner may link; absent, the default.
fn connectors(env: &Env) -> fragment_core::connectors::Policy {
    var(env, "FRAGMENT_CONNECTORS").map_or_else(fragment_core::connectors::Policy::default, |v| fragment_core::connectors::Policy::parse(&v).unwrap_or_else(|e| panic!("FRAGMENT_CONNECTORS: {e}")))
}

/// `FRAGMENT_MODELS`, against the core's default book.
fn models(env: &Env, egress_local: bool) -> fragment_core::models::Models {
    fragment_core::models::Models::parse(var(env, "FRAGMENT_MODELS").as_deref(), &fragment_core::price::PriceBook::defaults(), egress_local).unwrap_or_else(|e| panic!("FRAGMENT_MODELS: {e}"))
}

/// `FRAGMENT_PRICES`: what the deployment charges over list
/// (`fragment_core::price::Prices`). Unset, the hosted platform's credits
/// fee and margin; `list`, neither: a self-hosted box's, which crates/box
/// sets and no deploy config names. Another value is a broken deploy.
fn prices(env: &Env) -> fragment_core::price::Prices {
    fragment_core::price::Prices::parse(var(env, "FRAGMENT_PRICES").as_deref()).unwrap_or_else(|e| panic!("{e}"))
}

/// `FRAGMENT_PRICE_BOOK_VERSION`, 1 when unset.
fn book_version(env: &Env) -> u32 {
    var(env, "FRAGMENT_PRICE_BOOK_VERSION").map(|v| v.parse().unwrap_or_else(|_| panic!("FRAGMENT_PRICE_BOOK_VERSION is a whole number"))).unwrap_or(1)
}

/// The deployment's code.storage (`CODESTORAGE_*`).
fn codestorage(env: &Env) -> CodeStorageConfig {
    let org = var(env, "CODESTORAGE_ORG").unwrap_or_else(|| panic!("CODESTORAGE_ORG names the deployment's code.storage org"));
    let api =
        var(env, "CODESTORAGE_API_URL").map(|a| a.trim_end_matches('/').to_string()).unwrap_or_else(|| fragment_core::codestorage::default_api(&org));
    let repo_prefix = var(env, "CODESTORAGE_REPO_PREFIX").unwrap_or_default();
    assert!(
        repo_prefix.is_empty() || (repo_prefix.ends_with("--") && repo_prefix.len() <= 20 && repo_prefix.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')),
        "CODESTORAGE_REPO_PREFIX is a branch name and `--`"
    );
    CodeStorageConfig { org, api, repo_prefix }
}

/// The deployment's WorkOS, when its client is bound.
fn workos(env: &Env) -> Option<WorkOsConfig> {
    crate::keys::bound(env, fragment_core::secrets_store::WORKOS_CLIENT).then(|| WorkOsConfig {
        api: var(env, "WORKOS_API_URL").map(|u| u.trim_end_matches('/').to_string()).unwrap_or_else(|| "https://api.workos.com".into()),
        tokens: fragment_core::held_connections::Custody::parse(var(env, "FRAGMENT_CONNECTION_TOKENS").as_deref()).unwrap_or_else(|e| panic!("{e}")),
    })
}

/// `workos`'s, or why sign-in can't be asked of it.
fn configured_workos(workos: &Option<WorkOsConfig>) -> CellResult<&WorkOsConfig> {
    workos.as_ref().ok_or_else(|| CellError::new(ErrorCode::HostFailed, format!("sign-in is not configured on this fleet (no {} binding)", fragment_core::secrets_store::WORKOS_CLIENT)))
}

/// The deployment's Stripe, when its key is bound.
fn stripe(env: &Env) -> Option<StripeConfig> {
    crate::keys::bound(env, fragment_core::secrets_store::STRIPE_KEY).then(|| StripeConfig {
        api: var(env, "STRIPE_API_URL").map(|u| u.trim_end_matches('/').to_string()).unwrap_or_else(|| "https://api.stripe.com".into()),
        portal: var(env, "FRAGMENT_STRIPE_PORTAL").filter(|p| !p.is_empty()),
        tax: match var(env, "FRAGMENT_STRIPE_TAX").as_deref() {
            None | Some("on") => true,
            Some("off") => false,
            Some(other) => panic!("FRAGMENT_STRIPE_TAX is on or off, not {other:?}"),
        },
    })
}

/// `stripe`'s, when this deployment sells seats: else a 400 that says so.
pub(crate) fn configured_stripe(stripe: &Option<StripeConfig>) -> CellResult<&StripeConfig> {
    stripe
        .as_ref()
        .ok_or_else(|| CellError::invalid(format!("this deployment sells no seats (no {} binding): an operator comps them", fragment_core::secrets_store::STRIPE_KEY)).because(fragment_proto::Reason::NotSold))
}

/// `FRAGMENT_MAIL_FROM`, the deployment's sender, or none.
fn mail_from(env: &Env) -> Option<fragment_core::mail::Sender> {
    env.var("FRAGMENT_MAIL_FROM").ok().map(|f| fragment_core::mail::Sender::parse(&f.to_string()).unwrap_or_else(|e| panic!("FRAGMENT_MAIL_FROM: {e}")))
}

/// `FRAGMENT_MAIL_URL`: the mail fake's (dev and the e2e).
fn mail_url(env: &Env) -> Option<String> {
    var(env, "FRAGMENT_MAIL_URL").map(|u| u.trim_end_matches('/').to_string())
}

/// Whether a fleet's levers reach the e2e's own things alone: a branch
/// deployment's, when it has levers.
fn levers_scoped(test_secret: Option<&fragment_core::levers::TestSecret>, fleet: fragment_core::levers::Fleet) -> bool {
    test_secret.is_some() && fleet == fragment_core::levers::Fleet::Branch
}

/// `FRAGMENT_TEST_SECRET`, as this fleet honours it: a local fleet's or a
/// branch deployment's. One set on a deployment of its own, or one too
/// short, is said in the log and honoured nowhere: the levers stay off,
/// and nothing else is refused.
fn test_secret(env: &Env, fleet: fragment_core::levers::Fleet) -> Option<fragment_core::levers::TestSecret> {
    use fragment_core::levers::honoured;
    let secret = env.secret("FRAGMENT_TEST_SECRET").ok().map(|s| s.to_string().trim().to_string()).filter(|s| !s.is_empty());
    match honoured(secret.as_deref(), fleet) {
        Ok(secret) => secret,
        Err(why) => {
            worker::console_error!("{}", serde_json::json!({ "event": "levers.refused", "why": why.message() }));
            None
        }
    }
}

/// `FRAGMENT_DEPLOY_ID`, or `dev` where a fleet names none: a release's
/// id (fragment_core::release::valid), or the isolate does not start.
fn deploy_id(env: &Env) -> String {
    let id = var(env, "FRAGMENT_DEPLOY_ID").unwrap_or_else(|| "dev".into());
    assert!(fragment_core::release::valid(&id), "FRAGMENT_DEPLOY_ID is 1 to {} of letters, digits, `.`, `_` and `-`", fragment_core::release::ID_MAX_BYTES);
    id
}

/// `FRAGMENT_DEPLOYED_AT`, or `None` where a fleet sets none: seconds as
/// digits (fragment_core::release::deployed), or the isolate does not start.
fn deployed_at(env: &Env) -> Option<u64> {
    let v = var(env, "FRAGMENT_DEPLOYED_AT")?;
    let at = fragment_core::release::deployed(&v);
    assert!(at.is_some(), "FRAGMENT_DEPLOYED_AT is whole seconds since 1970, 1 to {} digits", fragment_core::release::DEPLOYED_MAX_DIGITS);
    at
}

/// The isolate's settings, built from the first `env` it is handed and
/// shared by every request, cell, and queue batch it runs after that.
///
/// A cache, so its contract. Source: the deployment's Worker variables.
/// Invalidation: a deploy (or, in dev, a change to `.dev.vars`, which
/// reloads) starts new isolates, and each builds its own. Stale reads:
/// impossible, because a Worker version's variables are fixed for every
/// isolate that runs it; `from_env` checks that on every call against
/// `FRAGMENT_DEPLOY_ID`.
static CONFIG: OnceLock<Config> = OnceLock::new();

/// The price book a release charges with: the core's defaults, at the
/// deployment's `prices` (a self-hosted box's at list), each model slot's
/// ceiling (an OpenRouter tier's: `Models::priced`), the configuration's
/// operator keys' prices, and the higher of its version and the defaults'
/// (decision 4: pricing lives there). One the core refuses (its checks are
/// the deploy's too, so none should come) is said aloud, and the defaults
/// at the deployment's `prices` charge instead: a billing problem never
/// stops an agent (decision 62).
fn configured_book(providers: &fragment_core::catalog::Catalog, models: &fragment_core::models::Models, version: u32, prices: fragment_core::price::Prices) -> fragment_core::price::PriceBook {
    let mut book = models.priced(prices.book(fragment_core::price::PriceBook::defaults()));
    book.keys = providers.key_prices();
    book.keys.extend(models.cost_keys());
    // the platform's own (a computer's disk writes), whatever its keys
    book.keys.extend(fragment_core::price::platform_keys());
    book.version = book.version.max(version);
    match book.validate() {
        Ok(()) => book,
        Err(fault) => {
            worker::console_error!("{}", serde_json::json!({ "event": "ledger.book-refused", "version": book.version, "fault": format!("{fault:?}") }));
            prices.book(fragment_core::price::PriceBook::defaults())
        }
    }
}

impl Config {
    /// What one message of `kind`'s may carry, the one choice of it: a
    /// person's files pass the zone (`uploads`, which the deployment
    /// names); an agent's go from its computer, which no zone meets, and
    /// are at most a blob's. The upload route holds it, and the list says it.
    pub fn uploads_for(&self, kind: fragment_proto::IdentityKind) -> fragment_proto::UploadLimits {
        match kind {
            fragment_proto::IdentityKind::Person => self.uploads,
            fragment_proto::IdentityKind::Agent => fragment_proto::UploadLimits { upload_max_bytes: limits::BLOB_MAX_BYTES, ..self.uploads },
        }
    }

    /// The isolate's settings (`CONFIG`): built once, from `env`'s variables.
    pub fn from_env(env: &Env) -> &'static Config {
        let cfg = CONFIG.get_or_init(|| Config::build(env));
        // one variable read, against the 19 a build takes: variables that
        // changed under a running isolate would break the contract above
        assert_eq!(deploy_id(env), cfg.deploy_id, "a Worker variable changed under a running isolate");
        cfg
    }

    fn build(env: &Env) -> Config {
        // the settings the router shares with the Registry, built as its own are
        let (Registry { test_hooks, levers_scoped, providers, workos, stripe, mail_from, mail_url, host_label_suffix, platform_url, preview_callbacks, .. }, test_secret) =
            Registry::build(env);
        let pinned_retry_s = var(env, "FRAGMENT_DELIVERY_RETRY_S").and_then(|s| s.parse::<u32>().ok()).filter(|s| *s >= 1);
        let host_suffix = host_suffix(env);
        let egress_local = egress_local(env);
        // its raw value, read whole by the core (`Allow::from_var`: absent or
        // blank, none); the deploy checked it: one out of shape is a broken deploy
        let egress_allow = {
            let platform = url::Url::parse(&platform_url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
            let raw = env.var("FRAGMENT_EGRESS_ALLOW").ok().map(|v| v.to_string());
            fragment_core::egress::Allow::from_var(raw.as_deref(), &platform, &host_suffix).unwrap_or_else(|e| panic!("FRAGMENT_EGRESS_ALLOW: {e}"))
        };
        let models = models(env, egress_local);
        let embedded_by = embedded_by(env, &platform_url);
        Config {
            connectors: connectors(env),
            doors: var(env, "FRAGMENT_DOORS").is_none_or(|v| v != "off"),
            codestorage: codestorage(env),
            host_suffix,
            host_label_suffix,
            uploads: {
                let upload_max_bytes = var(env, "FRAGMENT_UPLOAD_MAX_BYTES")
                    .map(|v| v.parse::<u64>().ok().filter(|n| (1..=limits::BLOB_MAX_BYTES).contains(n)).unwrap_or_else(|| panic!("FRAGMENT_UPLOAD_MAX_BYTES is 1 to {} bytes, not {v:?}", limits::BLOB_MAX_BYTES)))
                    .unwrap_or(limits::UPLOAD_MAX_BYTES_DEFAULT);
                fragment_proto::UploadLimits {
                    upload_max_bytes,
                    files_per_message: limits::FILES_PER_MESSAGE,
                    store_part_bytes: Some(upload_max_bytes.min(limits::UPLOAD_MAX_BYTES_DEFAULT)),
                }
            },
            poll_interval_ms: var(env, "FRAGMENT_POLL_INTERVAL_S").and_then(|s| s.parse::<i64>().ok()).filter(|s| *s >= 1).unwrap_or(300) * 1000,
            egress_local,
            platform_agents: var(env, "FRAGMENT_PLATFORM_AGENTS").is_some_and(|v| v == "on"),
            private_homes: var(env, "FRAGMENT_PRIVATE_HOMES").map_or_else(Vec::new, |l| fragment_core::private_home::parse_homes(&l).unwrap_or_else(|e| panic!("FRAGMENT_PRIVATE_HOMES: {e}"))),
            home_of: var(env, "FRAGMENT_HOME_OF").map(|h| fragment_core::places::parse_home_of(&h).unwrap_or_else(|e| panic!("FRAGMENT_HOME_OF: {e}"))),
            shareable: fragment_core::permit::Shareable::parse(var(env, "FRAGMENT_SHARING").as_deref()).unwrap_or_else(|e| panic!("{e}")),
            egress_allow,
            delivery_retry_s: pinned_retry_s.unwrap_or(10),
            delivery_retry_max_s: pinned_retry_s.unwrap_or(3600),
            workos,
            observability: var(env, "FRAGMENT_ACCOUNT_ID")
                .filter(|a| !a.is_empty() && crate::keys::bound(env, fragment_core::secrets_store::OBSERVABILITY_READ))
                .zip(var(env, "FRAGMENT_WORKER_NAME").filter(|w| fragment_core::glance::valid_script(w)))
                .map(|(account_id, script)| ObservabilityConfig {
                account_id,
                script,
                api: var(env, "CLOUDFLARE_API_URL").map(|u| u.trim_end_matches('/').to_string()).unwrap_or_else(|| "https://api.cloudflare.com/client/v4".into()),
            }),
            stripe,
            platform_url,
            preview_callbacks,
            changelog_fragment: changelog_fragment(env),
            inbox_url: inbox_url(env),
            embedded_by,
            default_plan: default_plan(env),
            ai_gateway_id: var(env, "AI_GATEWAY_ID").inspect(|id| {
                assert!(id != "default", "AI_GATEWAY_ID names the deployment's own gateway: `default` makes one that logs (spike S4)");
            }),
            ai_url: var(env, "FRAGMENT_AI_URL").map(|u| u.trim_end_matches('/').to_string()),
            mail_from,
            mail_url,
            inbound_email_domain: var(env, "FRAGMENT_INBOUND_EMAIL_DOMAIN")
                .or_else(|| var(env, "INBOUND_EMAIL_DOMAIN"))
                .map(|d| {
                    let d = d.trim_start_matches('.').to_ascii_lowercase();
                    assert!(fragment_core::inbound_email::valid_domain(&d), "FRAGMENT_INBOUND_EMAIL_DOMAIN is a valid DNS domain, not {d:?}");
                    d
                }),
            inbound_email_prefix: var(env, "FRAGMENT_INBOUND_EMAIL_PREFIX")
                .or_else(|| var(env, "INBOUND_EMAIL_PREFIX"))
                .map(|p| {
                    let p = p.to_ascii_lowercase();
                    assert!(fragment_core::inbound_email::valid_prefix(&p), "FRAGMENT_INBOUND_EMAIL_PREFIX is 1 to 32 of a-z, 0-9, -, . and _, not {p:?}");
                    p
                }),
            operators: var(env, "FRAGMENT_OPERATORS").map(|l| fragment_core::npub::parse_list(&l)),
            // deploy checked both: a value that is not one is a broken deploy
            migrations: var(env, "FRAGMENT_MIGRATIONS_MOVER").map(|m| MigrationsConfig {
                mover: fragment_core::npub::parse(&m).unwrap_or_else(|| panic!("FRAGMENT_MIGRATIONS_MOVER is an npub, not {m:?}")),
                cutoff_ms: var(env, "FRAGMENT_MIGRATIONS_CUTOFF_MS").map(|c| c.parse::<i64>().ok().filter(|c| *c > 0).unwrap_or_else(|| panic!("FRAGMENT_MIGRATIONS_CUTOFF_MS is ms since the epoch, not {c:?}"))),
            }),
            test_hooks,
            levers_scoped,
            test_secret,
            deploy_id: deploy_id(env),
            cli_version: var(env, "FRAGMENT_CLI_VERSION").filter(|v| fragment_core::release::cli_version(v).is_some()),
            deployed_at: deployed_at(env),
            book: configured_book(&providers, &models, book_version(env), prices(env)),
            providers,
            models,
            swap_upstream: var(env, "FRAGMENT_SWAP_UPSTREAM").map(|u| u.trim_end_matches('/').to_string()),
        }
    }

    /// The keys (64 hex) the deployment lists as its operators, for
    /// `permit::operator`: none when it lists none.
    pub fn operators(&self) -> CellResult<&[String]> {
        match &self.operators {
            None => Ok(&[]),
            Some(Err(e)) => Err(CellError::host(format!("FRAGMENT_OPERATORS: {e}"))),
            Some(Ok(listed)) => Ok(listed),
        }
    }

    /// A branch deployment's mark on its fragments' labels (`--<branch>`),
    /// or nothing.
    pub fn host_label_suffix(&self) -> &str {
        self.host_label_suffix.as_deref().unwrap_or("")
    }

    /// Stripe, when this deployment sells seats: else a 400 that says so.
    pub fn stripe(&self) -> CellResult<&StripeConfig> {
        configured_stripe(&self.stripe)
    }

    /// The deployment as Stripe's metadata names it: its platform's origin.
    pub fn stripe_deployment(&self) -> &str {
        &self.platform_url
    }

    pub fn workos(&self) -> CellResult<&WorkOsConfig> {
        configured_workos(&self.workos)
    }

    pub fn connection_callback(&self, provider: &str) -> fragment_core::connection_signin::Callback {
        fragment_core::connection_signin::Callback::new(&self.platform_url, provider, self.preview_callbacks.get(provider).map(String::as_str))
    }

    /// The platform's origin (`FRAGMENT_PLATFORM_URL`).
    pub fn platform(&self) -> String {
        self.platform_url.clone()
    }

    /// Its mail settings, as mail.rs sends with them.
    pub fn mailing(&self) -> Mailing<'_> {
        Mailing { from: self.mail_from.as_ref(), url: self.mail_url.as_deref(), test_hooks: self.test_hooks }
    }

    /// The page a frame session shows in and speaks to, its `embedder`:
    /// the platform's own, or a private home this deployment lists (its
    /// key's mint names it: places.rs). None for any other: that session
    /// is no one's here. The router's serve path decides a frame's page by
    /// it, and a fragment's socket names it to its page (the hello's
    /// `platform`, the platform's own for every other session).
    pub fn frame_page(&self, embedder: Option<&str>) -> Option<String> {
        embedder.filter(|e| *e == self.platform_url || fragment_core::places::listed(&self.private_homes, e).is_some()).map(str::to_string)
    }

    /// Where the platform's own pages show: its origin and its embedder's
    /// page (`embedded_by`), the pages every framing policy names.
    pub fn shown(&self) -> fragment_core::frames::Shown {
        fragment_core::frames::Shown::new(&self.platform_url, self.embedded_by.as_deref())
    }

    /// Where outside senders reach apps' inboxes, when not the platform's
    /// origin (`FRAGMENT_INBOX_URL`).
    pub fn inbox(&self) -> Option<String> {
        self.inbox_url.clone()
    }

    /// Whether `host` is the platform's own (`FRAGMENT_PLATFORM_URL`'s),
    /// which the router takes before any fragment's under the suffix.
    pub fn is_platform_host(&self, host: &str) -> bool {
        url::Url::parse(&self.platform_url).is_ok_and(|u| u.host_str().is_some_and(|h| h.eq_ignore_ascii_case(host)))
    }

    /// Whether `host` is the suffix's own: its name, or its `www` (with a
    /// branch's mark, as an address's host is: `www--<branch>`). Past
    /// `is_platform_host`, it is no one's: the platform is elsewhere, and
    /// the router sends it there. No address is one (`address_of_host`),
    /// and none may be claimed (`FragmentCell::claim_address`).
    pub fn is_suffix(&self, host: &str) -> bool {
        self.host_suffix.eq_ignore_ascii_case(host) || label_under(host, &self.host_suffix).is_some_and(|label| label.strip_suffix(self.host_label_suffix()) == Some("www"))
    }

    pub fn codestorage(&self) -> &CodeStorageConfig {
        &self.codestorage
    }

    /// The fragment a hostname names, when it is `<name>.<suffix>` (a
    /// name is one DNS label, so the suffix's one wildcard certificate
    /// covers every fragment). This is the only way a host becomes a
    /// fragment: an exact single label under the suffix (with a branch's
    /// mark, its own).
    pub fn fragment_of_host(&self, host: &str) -> Option<String> {
        let label = label_under(host, &self.host_suffix)?;
        let name = match &self.host_label_suffix {
            Some(branch) => label.strip_suffix(branch.as_str())?,
            None => &label,
        };
        valid_fragment_name(name).then(|| name.to_string())
    }

    /// A claimed address's label, in this deployment alone. A lookup in
    /// the registry still has to prove it names a fragment.
    pub fn address_of_host(&self, host: &str) -> Option<String> {
        if self.is_platform_host(host) || self.is_suffix(host) { return None; }
        let label = label_under(host, &self.host_suffix)?;
        let name = label.strip_suffix(self.host_label_suffix())?;
        fragment_core::address::valid(name, self.host_label_suffix()).then(|| name.to_string())
    }

    pub fn address_origin(&self, arrived: &url::Url, label: &str) -> String {
        format!("{}://{label}{}", arrived.scheme(), self.address_suffix(arrived))
    }

    pub fn address_suffix(&self, arrived: &url::Url) -> String {
        let port = arrived.port().map(|p| format!(":{p}")).unwrap_or_default();
        format!("{}.{suffix}{port}", self.host_label_suffix(), suffix = self.host_suffix)
    }

    /// The computer a hostname names (`<24 hex>--computer.<suffix>`, a
    /// branch's mark before the dot): its own origin, where its ports are.
    pub fn computer_of_host(&self, host: &str) -> Option<String> {
        let label = label_under(host, &self.host_suffix)?;
        let label = match &self.host_label_suffix {
            Some(branch) => label.strip_suffix(branch.as_str())?.to_string(),
            None => label,
        };
        fragment_proto::computer::computer_of_label(&label)
    }

    /// The label a host has under the suffix (`x` of `x.<suffix>`), if it
    /// is one: such a host is a fragment's or no one's, never the platform's.
    pub fn subdomain(&self, host: &str) -> Option<String> {
        label_under(host, &self.host_suffix)
    }

    /// Where a fragment is served, given the URL a request arrived on (its
    /// scheme and port carry over).
    pub fn canonical(&self, arrived: &url::Url, name: &str) -> String {
        format!("{}/", self.origin(arrived, name))
    }

    /// A fragment's own origin as a visitor from outside reaches it, with
    /// no request to take a scheme and port from (card.rs: the renderer
    /// opens it): the platform's (`FRAGMENT_PLATFORM_URL`'s) scheme and port.
    pub fn outside_origin(&self, name: &str) -> String {
        let arrived = url::Url::parse(&self.platform_url).expect("FRAGMENT_PLATFORM_URL is an origin (checked as the isolate starts)");
        self.origin(&arrived, name)
    }

    /// A fragment's own origin, as a browser on its page names it in
    /// `Origin` (`scheme://host[:port]`).
    pub fn origin(&self, arrived: &url::Url, name: &str) -> String {
        // The router resolved this request's public address before making
        // its Routed URL. Keep that real origin through sockets, auth,
        // app fetches and relative links; never rewrite it to the default.
        if arrived.host_str().and_then(|host| self.address_of_host(host)).is_some() {
            return arrived.origin().ascii_serialization();
        }
        // A request that came by a host neither the platform's nor under
        // the suffix (a box's loopback port, where its own CLI calls past
        // the door in front of it) names links on the platform's scheme
        // and port, which a device opens; it has none of its own to give.
        let platform;
        let arrived = match arrived.host_str() {
            Some(host) if !self.is_platform_host(host) && self.subdomain(host).is_none() => {
                platform = url::Url::parse(&self.platform_url).expect("FRAGMENT_PLATFORM_URL is an origin (checked as the isolate starts)");
                &platform
            }
            _ => arrived,
        };
        let port = arrived.port().map(|p| format!(":{p}")).unwrap_or_default();
        let host = name;
        let branch = self.host_label_suffix.as_deref().unwrap_or("");
        format!("{}://{host}{branch}.{}{port}", arrived.scheme(), self.host_suffix)
    }

    /// Resolved URL of the configured changelog fragment for a request arriving
    /// at `arrived`, or `None` when no changelog fragment is configured.
    pub fn changelog_url(&self, arrived: &url::Url) -> Option<String> {
        self.changelog_fragment.as_ref().map(|target| target.resolve(|name| self.origin(arrived, name)))
    }
}

/// `FRAGMENT_PREVIEW_CALLBACKS`, optional: the shared callback URL of each
/// connection a managed dev branch's deployer routes through one (FIN-1137).
fn preview_callbacks(env: &Env) -> std::collections::BTreeMap<String, String> {
    var(env, "FRAGMENT_PREVIEW_CALLBACKS")
        .map(|v| crate::json_text(&v).expect("FRAGMENT_PREVIEW_CALLBACKS maps connection names to shared callback URLs"))
        .unwrap_or_default()
}

/// `FRAGMENT_CHANGELOG_FRAGMENT`, optional: a local fragment name or external `https://` URL.
fn changelog_fragment(env: &Env) -> Option<fragment_core::notice::ChangelogTarget> {
    var(env, "FRAGMENT_CHANGELOG_FRAGMENT").map(|c| {
        fragment_core::notice::ChangelogTarget::parse(&c).unwrap_or_else(|| panic!("FRAGMENT_CHANGELOG_FRAGMENT is not a fragment name or https:// URL: {c:?}"))
    })
}

/// `FRAGMENT_DEFAULT_PLAN`, `guest` when unset. Any other value is the
/// deployment's mistake, found as its first isolate starts.
fn default_plan(env: &Env) -> Plan {
    match var(env, "FRAGMENT_DEFAULT_PLAN").as_deref() {
        None | Some("guest") => Plan::Guest,
        Some("seat") => Plan::Seat,
        Some("seat_always_on") => Plan::SeatAlwaysOn,
        Some(other) => panic!("FRAGMENT_DEFAULT_PLAN is guest, seat or seat_always_on, not {other:?}"),
    }
}

/// A branch's mark on its fragments' labels: `--` and its name (a branch
/// `xtask deploy` makes), so `<name>--<branch>.<suffix>` stays one DNS
/// label under the zone's one wildcard certificate (docs/cloudflare-v1.md,
/// decision 20; a create past it is refused: `fragment_core::names`), and
/// a computer's `<24 hex>--computer--<branch>` fits in one.
fn valid_label_suffix(s: &str) -> bool {
    s.strip_prefix("--").is_some_and(fragment_proto::valid_branch)
}

/// The label `host` has under `suffix` (`x` of `x.<suffix>`), if it is one.
fn label_under(host: &str, suffix: &str) -> Option<String> {
    let host = host.to_ascii_lowercase();
    host.strip_suffix(suffix)?.strip_suffix('.').map(str::to_string)
}
