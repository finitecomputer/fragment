//! Computers' wire types (docs/computers.md): what the owner reads and
//! sends (`/api/computers…`), and what the guest reads about itself
//! (`GET /api/computer`). The lifecycle's own state is
//! `fragment_core::computer`.

use serde::{Deserialize, Serialize};

/// A computer's id: `computer:` and 24 hex.
pub fn valid_computer_id(id: &str) -> bool {
    id.strip_prefix("computer:").is_some_and(|h| h.len() == 24 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// A computer's host label under the fragments' suffix: its own origin,
/// cross-site from the platform, for its ports (`<24 hex>--computer`;
/// no fragment's name has `--`, so no fragment's host is one).
pub fn computer_label(id: &str) -> Option<String> {
    valid_computer_id(id).then(|| format!("{}--computer", &id["computer:".len()..]))
}

/// The computer a host label names (`computer_label`'s inverse).
pub fn computer_of_label(label: &str) -> Option<String> {
    let id = format!("computer:{}", label.strip_suffix("--computer")?);
    valid_computer_id(&id).then_some(id)
}

/// Where a computer is in its life (`fragment_core::computer::Phase`, for
/// people).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerPhase {
    Asleep,
    Starting,
    Awake,
    Sleeping,
    /// Its starts kept failing: its owner can wake it to try again.
    WontWake,
}

/// An agent fragment a computer runs, as the guest and the owner see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerAgent {
    /// The agent fragment's name (`<label>--<suffix>`).
    pub fragment: String,
    /// The agent's identity (its fragment's npub): it acts as this.
    pub identity: String,
    /// Its fragment's label (`juniper` of `juniper--k3x9`): how people
    /// `@mention` it, and its runtime's profile. Never its name, which is
    /// its agent fragment's title (docs/api.md, "An agent's name and
    /// picture"), and which no computer view carries: on the wire `name`,
    /// as it always was, and `label` here, so no code shows it for one.
    #[serde(rename = "name")]
    pub label: String,
    /// Its owner, a person.
    pub owner: String,
    /// The providers of the deployment's catalog (its connections, the
    /// operator's keys and its owner's own) it may have swapped in through
    /// the computer's swap (decisions 22 and 37): `None` (`null`), every
    /// one its owner has, by default, since a person's agents are not
    /// fenced from each other (decision 44); a list narrows it to those, a
    /// role's specialization rather than a wall.
    #[serde(default)]
    pub connections: Option<Vec<String>>,
    /// The providers whose models it may run now
    /// (`fragment_core::catalog::Catalog::model_providers`): its
    /// `agent.json`'s `model` runs only on one of these, else it runs on
    /// its tier (docs/computers.md, "An agent's own model").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub model_providers: Vec<String>,
    /// The guest's view only (`GET /api/computer`): each credential the
    /// agent may use now, its placeholder in its environment variables.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub credentials: Vec<AgentCredential>,
    /// Which of its owner's accounts it uses at each connection that takes
    /// several (`PUT …/agents/{fragment}/accounts/{provider}`): provider →
    /// the account's id (its default when it holds several, or its single
    /// pick). None named: the owner's default.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub accounts: std::collections::BTreeMap<String, String>,
    /// When narrowed to a specific subset of its owner's accounts at a
    /// multi-account connection: provider → sorted list of allowed account
    /// ids (empty means none). Absent: all of its owner's accounts (unless
    /// a legacy single pick in `accounts` narrows it).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub account_sets: std::collections::BTreeMap<String, Vec<String>>,
    /// The guest's view only: its identity's key (64 hex), the one its
    /// fragment signs as, which a door's ticket is checked with
    /// (fragment_core::door).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

/// The deployment's model routes as a computer's guest and its owner's
/// Settings read them (`fragment_core::models::Models::ids_by_name`):
/// every route, in its config's order, and which is the default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelIds {
    /// Model ids declared image-capable by the deployment. Absent on old cells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<String>>,
    /// The two routes an image older than `choices` reads
    /// (`fragment_core::models::VIEW_ROUTES`): `cheap`, `medium`, the
    /// default route's `fallback` and `vision`, and `routes`. Debt
    /// (docs/technical-debt-ledger.md, "The computer's view carries two
    /// fixed routes beside the list"); nothing new reads them, and they go
    /// once every pinned image reads `choices`, by 2027-01-31.
    pub cheap: String,
    pub medium: String,
    pub fallback: String,
    pub vision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routes: Option<TierRoutes>,
    /// Every route the deployment lists, in its config's order (FIN-1185,
    /// 2026-12-08; add-only: a reader older than it reads the two above).
    /// Settings offers each labelled one, and an agent runs on the one its
    /// `agent.json`'s `tier` names, else on `default`. Empty from a cell
    /// before it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<RouteChoice>,
    /// The default route's name: what an agent naming none, or one not
    /// listed, runs on. None from a cell before `choices`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
}

/// A route as the view lists it (`ModelIds::choices`): its name (what
/// `agent.json`'s `tier` stores and a call's `x-fragment-tier` says), what
/// Settings calls it (none: its name), whether it is private (every model
/// its agents reach is), its model's id (its Fast), its fallback's and
/// vision model's ids, the effort its turns think at, and its Deep.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteChoice {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default)]
    pub private: bool,
    pub id: String,
    pub fallback: String,
    pub vision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deep: Option<RouteMode>,
}

/// The two tiers' routes (`ModelIds::routes`), each a `RouteChoice` as an
/// image older than the list reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TierRoutes {
    pub cheap: TierRoute,
    pub medium: TierRoute,
}

/// A tier's route as an image older than the list reads it: a
/// `RouteChoice` without its name and id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TierRoute {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default)]
    pub private: bool,
    pub fallback: String,
    pub vision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deep: Option<RouteMode>,
}

/// A route's Deep (`RouteChoice::deep`), which its agents' delegates run
/// on (Paul, 2026-10-27): its model's id, the effort it thinks at when the
/// deployment names one, and its fallback's id, when it has one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteMode {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<String>,
}

/// What a provider's credential is (docs/computers.md, "Connections and
/// operator keys"; `fragment_core::catalog`).
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    /// The person's account at the provider, through WorkOS Pipes.
    Connection,
    /// The operator's key, each call metered to the agent's owner.
    Operator,
    /// The person's own key, never metered.
    Own,
}

impl ProviderKind {
    pub fn name(self) -> &'static str {
        match self {
            ProviderKind::Connection => "connection",
            ProviderKind::Operator => "operator",
            ProviderKind::Own => "own",
        }
    }
}

/// One credential an agent may use, as its guest learns it: the
/// placeholder to send, the environment variables to put it in, and the
/// only hosts it is swapped for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCredential {
    pub provider: String,
    pub kind: ProviderKind,
    pub env: Vec<String>,
    pub placeholder: String,
    pub hosts: Vec<String>,
    /// An own key's provider that serves models (its catalog row's
    /// `models`): its chat-completions base URL, on one of `hosts`, where
    /// an agent whose `agent.json` names a model of the provider sends its
    /// calls with the placeholder as its key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_base: Option<String>,
    /// For a multi-account connection: the Pipes account id this placeholder
    /// targets (`data_installation_…`). Absent for single-account providers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    /// For a multi-account connection: the account's display label (email).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// Optional owner-chosen nickname for this account (e.g. "Work").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nickname: Option<String>,
    /// Whether this account is the agent's default for this provider.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub default: bool,
    /// Access level granted to this account (`read` or `write`), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<ConnectionAccess>,
    /// Scopes granted to this account, for guest discovery.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub granted: Option<Vec<String>>,
}

/// A provider as its person sees it (`GET /api/connections`): the state
/// of their credential there.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderState {
    /// A connection whose account is connected.
    Connected,
    /// A connection whose account must be authorized again.
    NeedsReauthorization,
    /// A connection with no account connected.
    NotConnected,
    /// An operator key the deployment lends.
    Offered,
    /// An own key the person has given.
    Set,
    /// An own key the person has not given.
    NotSet,
}

/// An operator key's price at list (micro-dollars per `per` calls).
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderPrice {
    pub micros: i64,
    pub per: u64,
}

/// `GET /api/connections`'s row: one provider the deployment offers.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderView {
    pub provider: String,
    /// What people call it (`fragment_core::notice::provider_name`: xAI,
    /// Google Places): the one source of every client's words for it.
    /// Add-only: an answer from before it names none.
    #[serde(default)]
    pub name: String,
    pub kind: ProviderKind,
    pub state: ProviderState,
    pub hosts: Vec<String>,
    pub env: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub price: Option<ProviderPrice>,
    /// An own key the person connects through the provider's sign-in
    /// (`POST …/authorize`, then the provider's page), never pasted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub sign_in: Option<ProviderSignIn>,
    /// The models an own key's provider offers for the person's agents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub models: Option<Vec<ProviderModel>>,
    /// The account a connection is connected to, as its provider named it
    /// when the person connected it (its email): shown to them, never
    /// trusted for access. None when the provider gave none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub account: Option<String>,
    /// The scopes a connection's account holds, as Pipes says of it: what
    /// the person allowed when they connected it, which may be less than
    /// its row asks for. None when Pipes names none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub granted: Option<Vec<String>>,
    /// What its row asks for that `granted` lacks, never a sign-in scope
    /// (`connection_signin::missing`): settings names them, with a
    /// reconnect to add them. Empty when nothing is; None when `granted`
    /// is, or its row names no scopes (no `connection_oauth`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub missing: Option<Vec<String>>,
    /// What a connection's account lets the person's agents do, as its
    /// grant holds it (`connection_signin::access_of`): what they picked
    /// as they connected it, or read only where they left every write
    /// scope unticked. None when `granted` is, its row names no
    /// `connection_oauth`, or it offers read and write alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub access: Option<ConnectionAccess>,
    /// The accesses a person may pick as they connect a connection, read
    /// only first: both where its provider has a read-only scope, read and
    /// write alone where it has none (then `access` is none: what its agents
    /// may do is the account's own permissions at the provider). None for
    /// another kind, or a connection with no `connection_oauth`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub accesses: Option<Vec<ConnectionAccess>>,
    /// The provider's page where an admin installs its app in their
    /// account, before anyone there connects (its catalog row's
    /// `connection_oauth.install`, with the client's id): settings offers
    /// it beside Connect, a step of its own. None where its row names none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub install: Option<String>,
    /// The deployment's note on it (its catalog row's `note`), which
    /// settings shows under its name, connected or not: plain text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub note: Option<String>,
    /// A connection's scopes for people (its catalog row's `scope_names`):
    /// each scope as `granted` and `missing` spell it, and what settings
    /// calls it. A granted scope it does not name is not shown (a sign-in's
    /// never is); a missing one is, by its last path segment. Add-only: none
    /// where its row names none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub scope_names: Option<std::collections::BTreeMap<String, String>>,
    /// A connection the person may connect several accounts at (its row's
    /// `accounts_max` above 1): each of theirs, oldest first, the default
    /// the oldest connected one, whose `account`, `granted` and `missing`
    /// the fields above are (and `state` connected while any is). None
    /// where a person connects one account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub accounts: Option<Vec<ConnectionAccount>>,
    /// How many accounts they may connect there (its row's `accounts_max`),
    /// beside `accounts`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub accounts_max: Option<u8>,
    /// What the person is charged for an operator key's calls, as the
    /// ledger charges them (micro-dollars per `per` calls: its price in the
    /// answering release's price book, with the book's margin, rounded up),
    /// which settings shows, never `price`. None for another kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub charged: Option<ProviderPrice>,
}

/// What a person lets their agents do with a connection's account, picked
/// as they connect it: read only, or read and write. Its provider enforces
/// it (the account is granted only the scopes asked for it), and settings
/// shows it as the grant holds it.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionAccess {
    Read,
    Write,
}

impl ConnectionAccess {
    /// Its word on the wire and in a pending connect's row.
    pub fn word(self) -> &'static str {
        match self {
            ConnectionAccess::Read => "read",
            ConnectionAccess::Write => "write",
        }
    }

    /// Read back from its word. None: no access this code knows.
    pub fn of_word(word: &str) -> Option<ConnectionAccess> {
        [ConnectionAccess::Read, ConnectionAccess::Write].into_iter().find(|a| a.word() == word)
    }
}

/// One of a person's accounts at a connection that takes several: its
/// Pipes id (what an agent's pick, a reconnect and a disconnect name), its
/// label, state and scopes as `ProviderView`'s are a single account's.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionAccount {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub account: Option<String>,
    /// Optional owner-chosen nickname (e.g. "Work", "Personal").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub nickname: Option<String>,
    /// Whether this account is the owner's chosen default for its provider.
    #[cfg_attr(feature = "schema", schemars(extend("default" = false)))]
    #[serde(default, skip_serializing_if = "crate::is_default")]
    pub default: bool,
    pub state: ProviderState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub granted: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub missing: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub access: Option<ConnectionAccess>,
    /// One they disconnected that Pipes holds still (its disconnect did not
    /// finish, or an import landed after it): not connected, used by no
    /// agent; settings offers to disconnect it again.
    #[cfg_attr(feature = "schema", schemars(extend("default" = false)))]
    #[serde(default, skip_serializing_if = "crate::is_default")]
    pub disconnecting: bool,
}

/// An own key's sign-in, as its person sees it.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSignIn {
    /// The provider's page where they see and revoke their keys.
    pub manage: String,
}

/// A model a person may pick for an agent (`agent.json`'s `model:
/// {provider, id}`).
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderModel {
    pub id: String,
    pub name: String,
}

/// `GET /api/connections`.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Providers {
    pub providers: Vec<ProviderView>,
    /// A separate shell-only linked reader, never a swappable credential.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub signal_reader: Option<bool>,
}

/// `PUT /api/computers/{id}/agents/{fragment}/connections`: the providers
/// an agent may use, all of them named at once, or `null` for every one
/// its owner has (the default again). The field is named even when it is
/// `null`: the route refuses a body without it (`Option::deserialize`, not
/// an `Option`'s implied default).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentConnections {
    #[serde(deserialize_with = "Option::deserialize")]
    pub connections: Option<Vec<String>>,
}

/// `PUT /api/computers/{id}/agents/{fragment}/accounts/{provider}`: which
/// of its owner's accounts there the agent uses, by its id (one of theirs,
/// as `GET /api/connections` lists it), or `null` for the default. When
/// `accounts` is present, it narrows the agent to that subset of account ids
/// (or empty for none), while `account` picks the agent's default among them
/// (`null` follows the owner's default). The `account` field is named even
/// when it is `null`, as `AgentConnections`' is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentAccount {
    #[serde(deserialize_with = "Option::deserialize")]
    pub account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accounts: Option<Vec<String>>,
}

/// `GET /api/computers/{id}` (its owner), `POST /api/computers` (made, or
/// the one the person has), and the guest's `GET /api/computer`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerView {
    pub computer: String,
    pub owner: String,
    /// The pinned image's name (the deployment's `containers` config).
    pub image: String,
    /// The version of the image it runs now (`fragment_core::computer::
    /// version_of`): its running start's; none while it runs nothing
    /// (asleep, starting, won't wake).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The version its next start runs: its pinned image as the deployment
    /// has it now (a deploy that changed the image, or a pin, changes it);
    /// none when the deployment has no image by that name. Running another,
    /// a restart takes it, and so does its next sleep and wake.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest: Option<String>,
    pub phase: ComputerPhase,
    /// Its newest start (the Computer DO's generation, 0 before its first):
    /// what a restart names, so the same restart asked twice is made once.
    #[serde(default)]
    pub generation: u64,
    /// Why it won't wake, or why a wake was refused (the owner's credit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// What its owner is told of it now (docs/computers.md, "What its
    /// owner is told"), the most pressing first: it won't start, its saves
    /// are failing, a start went back to an older save, or an update is
    /// ready. Its owner's view only (the guest's is empty).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<ComputerNotice>,
    /// Until when its owner lets Finite diagnose it (FIN-1108): while so,
    /// the platform's log lines may name it and its agents, with each
    /// call's status and timing, never what was said. None: not now. Its
    /// owner's view only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnose_until: Option<i64>,
    /// Its agents, in the order it took them: its owner's first is first
    /// (the shell's main agent).
    pub agents: Vec<ComputerAgent>,
    /// Its own origin, where its ports are served.
    pub origin: String,
    /// The guest's view only: every environment variable a credential of
    /// the deployment's catalog may be in, whether its agents hold it now
    /// or not (so an image can pass them all through, once).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub credential_env: Vec<String>,
    /// The model route's models' ids, by its names, as the deployment
    /// names them now (docs/computers.md, "A model by its id"): a guest
    /// names its models by their ids and follows a change of them while it
    /// runs, and its owner's pages show the model each agent runs by its id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<ModelIds>,
    /// What its last start that came up restored (docs/computers.md, "What
    /// a wake restored"); none before its first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restored: Option<ComputerRestore>,
    /// Its starts that went back in time: each woke with a `/data` older
    /// than the end of the life before it (a crash, or a sleep that slept
    /// unsaved).
    #[serde(default)]
    pub rollbacks: u64,
    /// The saves of its `/data` it keeps, newest first (docs/computers.md,
    /// "Saves and what a wake restores"): a wake restores the newest one
    /// that restores.
    #[serde(default)]
    pub saves: Vec<ComputerSave>,
    /// It stays awake whatever is open: its owner's `seat_always_on` seat,
    /// unless they let it sleep (docs/billing.md).
    #[serde(default)]
    pub always_on: bool,
    /// The image it is on does SimpleX: its bridge said so
    /// (`fragment_core::computer::does_simplex`), and its owner's Settings
    /// offer SimpleX only then. Absent for an image that never said so.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub simplex: bool,
    /// The guest's view only: what its XFTP relay carries
    /// (`fragment_core::relay`; `GET /api/computer/relay`), so its bridge
    /// sends its SimpleX core's files through it. Absent from a platform
    /// without one, and the core then reaches no file server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<RelayOffer>,
    /// Every endpoint its relay carries (`RelayTarget`); `relay` is those on
    /// 443, for images that read only it. The guest's view alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_targets: Option<Vec<RelayTarget>>,
    /// Its disk as the platform last read it, and the room it has left
    /// (docs/computers.md, "Room to restore"); absent before its first read.
    /// Its owner's view and its guest's alike: its agents make room when it
    /// is filling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk: Option<DiskRoom>,
    /// What takes its disk, as the platform read it after its newest awake
    /// save (docs/computers.md, "Room to restore"): its biggest folders
    /// and files. Its owner's view only; absent before the first read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sizes: Option<ComputerSizes>,
    /// What it keeps in the platform's bucket, as its last daily count
    /// found it (docs/ledger.md, "A computer's storage"), and a month of it
    /// in its owner's words. Its owner's view only; absent before its first
    /// count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept: Option<ComputerKept>,
    /// Whether its update waits for room (docs/computers.md, "An image's
    /// share of the disk"): its save may not restore beside a newer image,
    /// or its disk is told filling. Its owner makes room first.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub room_first: bool,
    /// The guest's view only: its agents whose SimpleX link moved into a
    /// door of their own (docs/bridge.md, "SimpleX"): its bridge starts
    /// none of their cores again, whatever its own files say (a save from
    /// before the move, restored, holds no mark of it).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub simplex_moved: Vec<String>,
    /// The guest's view only: a part of it went unread (its owner's Vault,
    /// or their connections' states, did not answer), so its agents'
    /// credentials may be short of what they hold. Nothing tells its guest
    /// when they answer again, so it reads its view again shortly.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
}

/// What takes a computer's disk (docs/computers.md, "Room to
/// restore"): all of `/data` (`total`, allocated bytes; absent in one read
/// before it was kept), its biggest folders to a few levels below it, its
/// caches too, and its biggest files, each the biggest first, their paths
/// below `/data`, read after a save at `at`.
/// What a computer keeps in the bucket (`ComputerView::kept`): its saves'
/// archives and its disk's objects together (`bytes`), counted at `at`
/// (ms), and the line its owner reads (`text`: "3.1 GB, about $0.07 a
/// month"), in the platform's words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerKept {
    pub at: i64,
    pub bytes: u64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerSizes {
    pub at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
    pub folders: Vec<SizeEntry>,
    pub files: Vec<SizeEntry>,
    /// What its folders hold, by kind, the most first
    /// (`fragment_core::computer::storage_kinds`): its owner's Storage.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<KindSize>,
}

/// One kind of what takes a computer's disk, and the bytes it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct KindSize {
    pub kind: StorageKind,
    pub bytes: u64,
}

/// What a folder of a computer's `/data` holds, in plain words: its work's
/// projects, downloads, browser data and caches, and its agents' own state
/// (the rest of `/data`: docs/computers.md, "Data and the restore gate").
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageKind {
    Projects,
    Downloads,
    Browser,
    Agents,
    Caches,
}

/// `POST /api/computers/{id}/files/delete`: the file its owner deletes,
/// named by its path below `/data` as `ComputerSizes` names it (`work/…`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileAsk {
    pub path: String,
}

/// One folder or file of `ComputerSizes`: its path below `/data` and the
/// bytes it holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SizeEntry {
    pub path: String,
    pub bytes: u64,
}

/// A computer's disk as the platform last read it (`df` of its container,
/// and `du` of its `/data` after an awake save), and the room it has left
/// (docs/computers.md, "Room to restore"), in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskRoom {
    /// Its size, and what was free.
    pub total: u64,
    pub free: u64,
    /// What a restore of its `/data` writes, as last read after a save;
    /// absent before the first such read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<u64>,
    /// What it can still take: the least of what is free now and what a
    /// restore of its `/data` would leave beside the largest image, each
    /// less the restore's own floor. At 0 its save may no longer restore.
    pub room: u64,
    /// Its owner and its agents are told it is filling (`disk_filling`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub filling: bool,
    /// When it was read.
    pub at: i64,
}

/// One endpoint a computer's relay carries: exactly this DNS name and port
/// (the deployment's connector policy, `fragment_core::connectors`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelayTarget {
    pub host: String,
    pub port: u16,
}

/// The hosts and the port a computer's XFTP relay carries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayOffer {
    pub hosts: Vec<String>,
    pub port: u16,
}

/// One save of a computer's `/data`, as its view shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerSave {
    /// 1 for its first save, one more for each after it.
    pub number: u64,
    /// Its id (its first record's), as a wake's `restored.save` names it.
    pub id: String,
    /// When it was taken (ms).
    pub at: i64,
    /// The start it is of.
    pub generation: u64,
    /// Whether its guest answered the hold before it was taken.
    pub held: bool,
    /// Its restore failed as a whole save, or the image's check of it did:
    /// no wake restores it again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unusable: bool,
    /// When an operator set it aside, choosing an older save for its next
    /// start (docs/computers.md, "Saves and what a wake restores"): kept
    /// for a while, and its owner's export reads it, but no wake restores
    /// it. None for every other save.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_aside: Option<i64>,
}

/// Where a start's `/data` came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestoreSource {
    /// A container snapshot, a cache of the save it names, for one image.
    Snapshot,
    /// The save itself (`DirectoryBackup`), into the image.
    Backup,
    /// Nothing: a computer never saved (its first start, or one whose saves
    /// all failed).
    Nothing,
    /// Its disk (docs/computers.md, "A disk"): `/data` mounted as it was
    /// at its last flush, nothing restored.
    Disk,
}

/// How one of a computer's lives (a start that came up) ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LifeEnd {
    /// Its sleep (the Computer DO's sequence, which saves first).
    Sleep,
    /// It stopped on its own: a crash, or the runtime's idle stop.
    Exit,
}

/// What one start restored, as the Computer DO recorded it as it came up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerRestore {
    /// The start (the Computer DO's generation).
    pub generation: u64,
    pub from: RestoreSource,
    /// The save's id (its backup record's), when it restored one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save: Option<String>,
    /// When that save was taken, and how old it was at this start (ms);
    /// none for nothing, or a save made before the platform kept its time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age_ms: Option<i64>,
    /// How the life before it ended; none for its first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<LifeEnd>,
    /// Whether it went back in time: the life before it ended other than
    /// by a sleep that saved, so what it did since its own start was lost.
    pub rollback: bool,
    /// When it came up (ms).
    pub at: i64,
}

/// Why a start went back to an older save: how the life whose work is lost
/// ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LossCause {
    /// It stopped on its own (a crash, a host restart, the runtime's idle
    /// stop), or died while its sleep was saving it.
    Crash,
    /// Its saves kept failing for the deployment's bound
    /// (`computers.unsaved_max_ms`), and it was put to sleep unsaved.
    Unsaved,
    /// Its owner restarted it, and the restart's save failed.
    Restart,
    /// Its sleep saved it, but that save would not restore (its archive
    /// gone or altered, or the image's check of it failed): the start fell
    /// back to the save before it.
    Unusable,
}

/// One thing a computer's owner is told of it (`ComputerView::notices`;
/// docs/computers.md, "What its owner is told"). Times are ms; the page
/// says them in its person's own clock. Each is derived from the Computer
/// DO's own state, so it is the same whoever reads it, and goes when what
/// it says is no longer so (or, for `went_back`, once its owner says they
/// saw it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ComputerNotice {
    /// Its starts kept failing: it starts again only when its owner asks
    /// (a restart). `why` is the last failure, as the platform said it.
    WontWake { why: String },
    /// Its saves are failing: what it did since `since` is in no save yet,
    /// and a stop now would go back to save `save` (none: an empty `/data`).
    /// `stops_at`, when a sleep's save has failed and nothing keeps it in
    /// use: when it will be put to sleep unsaved if no save works first
    /// (none: not while something uses it, or never, for an always-on
    /// computer). It keeps trying until then.
    #[serde(rename_all = "camelCase")]
    Unsaved {
        since: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        save: Option<u64>,
        /// The first failure of this run of them, how many, and the last's why.
        failing_since: i64,
        failures: u32,
        why: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stops_at: Option<i64>,
    },
    /// A start went back to an older save (a rollback), or will as it next
    /// starts (`pending`: it is asleep after the loss). `life` is the start
    /// whose work since `saved_at` is in no save: what its owner says they
    /// saw (`POST …/notices/seen {life}`), after which it is told no more.
    #[serde(rename_all = "camelCase")]
    WentBack {
        life: u64,
        cause: LossCause,
        /// When that life ended, when the platform knows.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ended_at: Option<i64>,
        pending: bool,
        /// The save it went back to (none: nothing, an empty `/data`), and
        /// when that save was taken.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        save: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        saved_at: Option<i64>,
        /// When the start that went back came up (none while `pending`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<i64>,
        /// No turn ran and no port tab was used on that life after the save
        /// it went back to: nothing the platform ran since may have changed
        /// its files (false when it may have, or is not known).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        unchanged: bool,
        /// It went back because its newest save did not fit its disk: that
        /// save is set aside, kept a while, and its owner may still export
        /// it (docs/computers.md, "Saves and what a wake restores").
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        too_big: bool,
    },
    /// An update is ready: it is awake on another image than its next
    /// start runs (`version`, its view's `latest`), with no turn running.
    /// A restart takes it, and so does its next sleep and wake. Its owner
    /// may put it off (`POST …/notices/later {version}`): told no more until
    /// a version other than that one is ready. `roomFirst`: its save may not
    /// restore beside the new image (docs/computers.md, "An image's share of
    /// the disk"), so it stays on the image it has until there is room, and
    /// its owner is asked to make room first, never to restart.
    #[serde(rename_all = "camelCase")]
    Update {
        version: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        room_first: bool,
    },
    /// Its disk is filling, as the platform last read it (`df` of its
    /// container, after a start came up and after each save, and `du` of its
    /// `/data` after an awake save): `free` of its `total` bytes are free,
    /// and it has `room` left before its save may no longer restore
    /// (docs/computers.md, "Room to restore"; 0 from a platform before it).
    /// A save that does not restore leaves a computer that cannot start,
    /// so its owner is told well before.
    DiskFilling {
        total: u64,
        free: u64,
        #[serde(default)]
        room: u64,
    },
    /// Its guest can't reach what its agents need, as it last said
    /// (FIN-1108; docs/computers.md, "The platform's names"): public DNS
    /// hasn't answered where it runs since `dnsSince` (its agents' web may
    /// not work; the platform's own names are pinned), or its calls to the
    /// platform went unanswered from `from` to `to`. Told to its owner
    /// alone: nothing of it is logged naming the computer.
    #[serde(rename_all = "camelCase")]
    Unreached {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dns_since: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<i64>,
    },
    /// One of its agents keeps it awake for a job (FIN-1198;
    /// docs/computers.md, "Awake holds"), saying why (`reason`, its own
    /// words), since `since` until `until` at most. Its owner may stop it
    /// (`POST …/awake/stop {agent}`).
    Awake { agent: String, reason: String, since: i64, until: i64 },
}

/// `POST /api/computer/awake`, its guest's, as one of its agents
/// (`x-fragment-agent`): keep this computer awake for `forMs` from now, for
/// the job `reason` names, which its owner reads (FIN-1198).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AwakeAsk {
    pub reason: String,
    #[serde(rename = "forMs")]
    pub for_ms: i64,
}

/// What an awake ask, or its end (`DELETE /api/computer/awake`), leaves:
/// the agent's hold, its first ask and its end (none once ended), and
/// whether its computer is always on (it stays awake anyway, keeping none).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AwakeHeld {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub always_on: bool,
}

/// `POST /api/computers/{id}/awake/stop`: its owner stops the awake hold
/// of its agent `agent` asked at `since` (an `awake` notice's Stop). A Stop
/// on an older hold's notice ends none asked since; one naming no `since`
/// ends whichever it holds (its agent's own end, `fragment awake --end`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AwakeStop {
    pub agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<i64>,
}

/// `PUT /api/computers/{id}/diagnose`: its owner lets Finite diagnose it
/// for `fragment_core::computer::DIAGNOSE_MS` from now (`on`), or no more.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiagnoseAsk {
    pub on: bool,
}

/// `POST /api/computers/{id}/restart`: the start its owner restarts, as
/// their view named it (`generation`); none, or 0, restarts whatever runs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestartAsk {
    #[serde(default)]
    pub generation: Option<u64>,
}

/// `POST /api/computers/{id}/notices/seen`: its owner saw the notice of
/// the lost life `life` (a `went_back` notice's).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoticeSeen {
    pub life: u64,
    /// The notice read is the one that says its newest save did not fit
    /// its disk (its OK says so): another of that life hides only itself.
    #[serde(default, rename = "tooBig", skip_serializing_if = "std::ops::Not::not")]
    pub too_big: bool,
}

/// `POST /api/computers/{id}/notices/later`: its owner put off the update
/// to `version` (an `update` notice's): told no more until another is ready.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateLater {
    pub version: String,
}

/// `POST /api/computers/{id}/ports/{port}/ticket` → a one-time link that
/// signs a browser in to the computer's origin for that port.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortTicket {
    pub url: String,
    pub expires_at: i64,
}

/// What a port ticket asks for: where on the port its browser lands, the
/// port's root by default. A path and a query an image reads, such as an
/// agent's screen's `/?agent=<agent fragment>` (docs/computers.md, Ports):
/// the platform carries it and reads nothing in it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortTicketAsk {
    #[serde(default)]
    pub path: Option<String>,
}

/// A ticket's landing path is at most this many bytes.
pub const PORT_PATH_MAX_BYTES: usize = 512;

/// Whether `path` may be where a ticket lands on its port: `/`, then
/// visible ASCII (no fragment `#`, no `\`), no `//` (which a redirect
/// could read as another host), and no `.` or `..` segment in its path
/// (which would leave the port).
pub fn valid_port_path(path: &str) -> bool {
    let visible = path.bytes().all(|b| (0x21..=0x7e).contains(&b) && b != b'#' && b != b'\\');
    let segments = path.split('?').next().unwrap_or("").split('/').all(|s| s != "." && s != "..");
    path.starts_with('/') && path.len() <= PORT_PATH_MAX_BYTES && visible && !path.contains("//") && segments
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An agent's connections and account are named even when `null`: a
    /// body without the field is refused, never read as the default.
    #[test]
    fn a_null_is_named_and_a_missing_field_refused() {
        let connections = |text: &str| serde_json::from_slice::<AgentConnections>(text.as_bytes()).map(|c| c.connections).map_err(|e| e.to_string());
        assert_eq!(connections(r#"{"connections":null}"#), Ok(None));
        assert_eq!(connections(r#"{"connections":["github"]}"#), Ok(Some(vec!["github".to_string()])));
        assert!(connections("{}").unwrap_err().contains("missing field `connections`"));
        let account = |text: &str| serde_json::from_slice::<AgentAccount>(text.as_bytes()).map(|a| a.account).map_err(|e| e.to_string());
        assert_eq!(account(r#"{"account":null}"#), Ok(None));
        assert_eq!(account(r#"{"account":"acct_1"}"#), Ok(Some("acct_1".to_string())));
        assert!(account("{}").unwrap_err().contains("missing field `account`"));
    }

    /// Valid: the port's root, or a path and query an image reads. Invalid:
    /// anything that is not a path on the port.
    #[test]
    fn a_tickets_landing_is_a_path_on_its_port() {
        for ok in ["/", "/?agent=juniper.paul", "/novnc/core/rfb.js", "/a/b?c=d&e=f%20g", "/?q=a/../b"] {
            assert!(valid_port_path(ok), "{ok}");
        }
        for bad in ["", "?agent=juniper.paul", "agent", "//evil.example/", "/a//b", "/../6081/", "/a/./b", "/a/..", "/a b", "/a#b", "/a\\b", "/\u{e9}", "/\n"] {
            assert!(!valid_port_path(bad), "{bad:?}");
        }
        assert!(valid_port_path(&format!("/{}", "a".repeat(PORT_PATH_MAX_BYTES - 1))));
        assert!(!valid_port_path(&format!("/{}", "a".repeat(PORT_PATH_MAX_BYTES))));
        let ask: PortTicketAsk = serde_json::from_str("{}").unwrap();
        assert_eq!(ask.path, None, "no path: the port's root");
        assert!(serde_json::from_str::<PortTicketAsk>(r#"{"next":"/"}"#).is_err(), "a field it does not know is refused");
    }

    #[test]
    fn computer_ids_and_their_labels() {
        let id = "computer:0123456789abcdef01234567";
        assert!(valid_computer_id(id));
        assert_eq!(computer_label(id).as_deref(), Some("0123456789abcdef01234567--computer"));
        assert_eq!(computer_of_label("0123456789abcdef01234567--computer").as_deref(), Some(id));
        for bad in ["computer:", "computer:0123456789ABCDEF01234567", "computer:0123", "id:0123456789abcdef01234567"] {
            assert!(!valid_computer_id(bad), "{bad}");
        }
        assert_eq!(computer_of_label("todo--k3x9"), None);
        // a computer's label is never a fragment's name: a name has no `--`
        assert!(!crate::valid_fragment_name("0123456789abcdef01234567--computer"));
    }

    /// Goal: an agent's connections are every one its owner has unless a
    /// list narrows them (decision 44), and `null` says so on the wire.
    #[test]
    fn an_agents_connections_are_all_unless_narrowed() {
        let all: AgentConnections = serde_json::from_str(r#"{"connections":null}"#).unwrap();
        assert_eq!(all.connections, None);
        let narrowed: AgentConnections = serde_json::from_str(r#"{"connections":["github"]}"#).unwrap();
        assert_eq!(narrowed.connections, Some(vec!["github".to_string()]));
        let agent = ComputerAgent { fragment: "juniper--k3x9".into(), identity: "id:a".into(), label: "juniper".into(), owner: "id:p".into(), connections: None, model_providers: vec![], credentials: vec![], accounts: Default::default(), account_sets: Default::default(), key: None };
        let v = serde_json::to_value(&agent).unwrap();
        assert_eq!(v["connections"], serde_json::Value::Null, "the default is named, as null");
        assert!(v.get("credentials").is_none(), "the owner's view names no placeholder");
        assert!(v.get("modelProviders").is_none(), "none whose models it may run, left out");
        assert_eq!((v["name"].as_str(), v.get("label")), (Some("juniper"), None), "its label, on the wire as `name`, as it always was");
        let own = ComputerAgent { model_providers: vec!["openrouter".into()], ..agent };
        assert_eq!(serde_json::to_value(&own).unwrap()["modelProviders"], serde_json::json!(["openrouter"]));
        let older: ComputerAgent = serde_json::from_str(r#"{"fragment":"juniper--k3x9","identity":"id:a","name":"juniper","owner":"id:p"}"#).unwrap();
        assert_eq!(older.label, "juniper");
        assert_eq!(older.connections, None);
        assert!(older.credentials.is_empty() && older.model_providers.is_empty());
    }

    /// What its owner is told, on the wire as the shell reads it: a kind,
    /// camelCase fields, what is unknown left out.
    #[test]
    fn a_computers_notices_on_the_wire() {
        let unsaved = ComputerNotice::Unsaved { since: 10, save: Some(3), failing_since: 20, failures: 2, why: "R2".into(), stops_at: None };
        assert_eq!(serde_json::to_value(&unsaved).unwrap(), serde_json::json!({ "kind": "unsaved", "since": 10, "save": 3, "failingSince": 20, "failures": 2, "why": "R2" }));
        let back = ComputerNotice::WentBack { life: 4, cause: LossCause::Unsaved, ended_at: Some(30), pending: true, save: None, saved_at: None, at: None, unchanged: false, too_big: false };
        assert_eq!(serde_json::to_value(&back).unwrap(), serde_json::json!({ "kind": "went_back", "life": 4, "cause": "unsaved", "endedAt": 30, "pending": true }));
        let quiet = ComputerNotice::WentBack { life: 4, cause: LossCause::Crash, ended_at: Some(30), pending: false, save: Some(2), saved_at: Some(20), at: Some(40), unchanged: true, too_big: false };
        assert_eq!(serde_json::to_value(&quiet).unwrap()["unchanged"], true, "told only when so");
        assert_eq!(serde_json::to_value(ComputerNotice::WontWake { why: "x".into() }).unwrap(), serde_json::json!({ "kind": "wont_wake", "why": "x" }));
        let update = ComputerNotice::Update { version: "0123456789ab".into(), room_first: false };
        assert_eq!(serde_json::to_value(&update).unwrap(), serde_json::json!({ "kind": "update", "version": "0123456789ab" }));
        let waits = ComputerNotice::Update { version: "0123456789ab".into(), room_first: true };
        assert_eq!(serde_json::to_value(&waits).unwrap(), serde_json::json!({ "kind": "update", "version": "0123456789ab", "roomFirst": true }));
        for n in [unsaved, back, quiet, update, waits] {
            assert_eq!(serde_json::from_value::<ComputerNotice>(serde_json::to_value(&n).unwrap()).unwrap(), n);
        }
        // a view from before notices reads as none, at no start
        let v: ComputerView = serde_json::from_str(r#"{"computer":"computer:0123456789abcdef01234567","owner":"id:p","image":"stub","phase":"asleep","agents":[],"origin":"https://x"}"#).unwrap();
        assert!(v.notices.is_empty() && v.generation == 0 && v.version.is_none() && v.latest.is_none());
        let ask: RestartAsk = serde_json::from_str("{}").unwrap();
        assert_eq!(ask.generation, None);
        assert!(serde_json::from_str::<RestartAsk>(r#"{"gen":1}"#).is_err() && serde_json::from_str::<NoticeSeen>(r#"{"life":1,"x":2}"#).is_err(), "a field it does not know is refused");
        assert!(serde_json::from_str::<UpdateLater>(r#"{"version":"0123456789ab","life":1}"#).is_err() && serde_json::from_str::<UpdateLater>("{}").is_err(), "it names a version, and only that");
    }

    /// The guest's credentials on the wire, as an image reads them.
    #[test]
    fn a_guests_credential() {
        let c = AgentCredential {
            provider: "google".into(),
            kind: ProviderKind::Connection,
            env: vec!["GOOGLE_OAUTH_ACCESS_TOKEN".into()],
            placeholder: "fcx_google_00".into(),
            hosts: vec!["www.googleapis.com".into()],
            model_base: None,
            account_id: None,
            account: None,
            nickname: None,
            default: false,
            access: None,
            granted: None,
        };
        let v = serde_json::to_value(&c).unwrap();
        assert_eq!(v, serde_json::json!({ "provider": "google", "kind": "connection", "env": ["GOOGLE_OAUTH_ACCESS_TOKEN"], "placeholder": "fcx_google_00", "hosts": ["www.googleapis.com"] }));
        // multi-account credential carries account metadata additively
        let multi = AgentCredential {
            account_id: Some("data_installation_1".into()),
            account: Some("work@acme.com".into()),
            nickname: Some("Work".into()),
            default: true,
            access: Some(ConnectionAccess::Write),
            granted: Some(vec!["mail.read".into()]),
            ..c.clone()
        };
        let mv = serde_json::to_value(&multi).unwrap();
        assert_eq!((&mv["accountId"], &mv["account"], &mv["nickname"], &mv["default"], &mv["access"]), (&serde_json::json!("data_installation_1"), &serde_json::json!("work@acme.com"), &serde_json::json!("Work"), &serde_json::json!(true), &serde_json::json!("write")));
        // an own key's provider that serves models names their base
        let own = AgentCredential { provider: "openrouter".into(), kind: ProviderKind::Own, env: vec!["OPENROUTER_API_KEY".into()], placeholder: "fck_openrouter_00".into(), hosts: vec!["openrouter.ai".into()], model_base: Some("https://openrouter.ai/api/v1".into()), ..c };
        assert_eq!(serde_json::to_value(&own).unwrap()["modelBase"], "https://openrouter.ai/api/v1");
        assert_eq!(serde_json::to_value(ProviderState::NeedsReauthorization).unwrap(), "needs_reauthorization");
        // AgentAccount still reads legacy `{account}` and new `{account, accounts}`
        let legacy: AgentAccount = serde_json::from_str(r#"{"account":"data_1"}"#).unwrap();
        assert_eq!((legacy.account.as_deref(), legacy.accounts), (Some("data_1"), None));
        let subset: AgentAccount = serde_json::from_str(r#"{"account":null,"accounts":["data_1","data_2"]}"#).unwrap();
        assert_eq!((subset.account, subset.accounts), (None, Some(vec!["data_1".into(), "data_2".into()])));
    }
}
