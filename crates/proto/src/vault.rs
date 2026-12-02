//! A person's Vault (FIN-466; docs/secrets.md, "A person's Vault"): the
//! secrets their agents and apps use without holding them. A value goes in
//! and never comes out: every answer here names a secret, never its value.

use serde::{Deserialize, Serialize};

/// `PUT /api/vault/{secret}`: a secret set (or set again), whole. Only its
/// person sets one, so only they say where its value goes; set again with
/// no value, it keeps the one it holds and goes where this says. Its
/// `Debug` shows the value, as the wire's checker needs: never print one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PutSecret {
    /// The value: a printable token, or, for `place.sign`, a Nostr secret
    /// key as 64 hex. None, the value it holds is kept: a secret it does
    /// not hold yet, or one that would go from signing to filling or back,
    /// is refused (400).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub value: Option<String>,
    /// An external field held in a connected password manager, instead of a
    /// local `value` (choose at most one; neither keeps whatever is held).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub from: Option<SecretSource>,
    /// The only hosts it is ever sent to (exact DNS names); none, it is
    /// parked and fills nothing.
    pub hosts: Vec<String>,
    /// Where it goes on a request; none, `Authorization: Bearer {}`.
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(extend("default" = {})))]
    pub place: Place,
    /// The agents that may use it, each by its fragment's name (Paul,
    /// 2026-11-09: per agent). With `apps`, at least one between them.
    pub agents: Vec<String>,
    /// The apps that may use it, each under the name its code fills
    /// (FIN-615, PR 12: per app, as per agent).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = [])))]
    pub apps: Vec<AppUse>,
    /// The secret as its writer last read it (`Secret::revision`), or
    /// `none` for a name not kept: one that changed since is refused (409)
    /// and nothing is written. None, it is set whatever is held.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub held: Option<String>,
    /// With `held`, agents of `agents` it grants as they are now though it
    /// names them already: an agent made again since, which its person
    /// turns on again (Settings). Every other agent and app it grants
    /// already keeps the life it was granted, and each it adds is granted
    /// the life it holds now (docs/secrets.md, "A person's Vault").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = [])))]
    pub renew: Vec<String>,
}

/// An app of its person's that may use a secret, and the name its code
/// fills it by: `{{KEY}}` in a job's fetch, which an app's own secret of
/// that name fills first (docs/secrets.md, "A person's Vault").
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AppUse {
    /// The app's fragment name.
    pub app: String,
    /// The secret's name in its code (`^[A-Z][A-Z0-9_]{0,63}$`).
    pub key: String,
}

/// `PUT /api/vault/{secret}/apps/{app}`: the secret lent to `app` under
/// `key`, the name its code fills, in place of any name it had for that
/// app; nothing else of the secret changes, so a lend never puts back what
/// its person changed meanwhile (FIN-615, PR 12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LendSecret {
    /// The secret's name in the app's code (`^[A-Z][A-Z0-9_]{0,63}$`).
    pub key: String,
}

/// Where a secret goes on a request: one of a header in a format
/// (`{"header": "authorization", "format": "Bearer {}"}`), a query
/// parameter (`{"query": "key"}`), a half of basic auth (`{"basic":
/// "password"}`), or a NIP-98 signature over the request (`{"sign":
/// "nip98"}`: the Vault signs, its key never leaves it). None of them,
/// `Authorization: Bearer {}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Place {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub header: Option<String>,
    /// The header's value, `{}` the secret; with `header` alone, `{}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub query: Option<String>,
    /// `user` or `password`: which half of basic auth it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub basic: Option<String>,
    /// `nip98`: a NIP-98 signature over the request (kind 27235, its URL,
    /// method and body), in `Authorization: Nostr …`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub sign: Option<String>,
}

/// A secret as its person reads it: everything but its value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Secret {
    pub name: String,
    pub hosts: Vec<String>,
    pub place: Place,
    pub agents: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = [])))]
    pub apps: Vec<AppUse>,
    /// The life each agent and app it names was granted in (FIN-678); none
    /// in a secret kept before lives were.
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(extend("default" = {})))]
    pub lives: Lives,
    /// When its value was set, in ms since the epoch.
    pub set_at: i64,
    /// When set, the secret resolves from a connected external password
    /// manager instead of a locally sealed value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub from: Option<SecretSource>,
    /// Which one it is (a new value, or a change to its hosts, place,
    /// agents or apps, makes another), in every answer that reads it: what
    /// a `PutSecret::held` names. Never kept with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub revision: Option<String>,
}

/// The life each agent and app a secret names was granted in (FIN-678),
/// each grant's own: its fragment's npub (an agent's identity) as the
/// secret was set, or null where no fragment held the name then. Only that
/// life uses it: a fragment made again under the name is another, and uses
/// it once its person sets the secret again. A name missing here was
/// granted before lives were kept: it binds to the first life that uses
/// it, if that life began before the secret's value was set.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Lives {
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = {})))]
    pub agents: std::collections::BTreeMap<String, Option<String>>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = {})))]
    pub apps: std::collections::BTreeMap<String, Option<String>>,
}

impl Lives {
    pub fn is_empty(&self) -> bool {
        self.agents.is_empty() && self.apps.is_empty()
    }
}

/// `GET /api/vault`: the person's secrets, by name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SecretList {
    pub secrets: Vec<Secret>,
}

/// `DELETE /api/vault/{secret}`: whether there was one to remove.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SecretRemoved {
    pub name: String,
    pub removed: bool,
}

/// `POST /api/vault/asks`: an agent asks its person for a secret. The
/// person answers in a card the
/// platform draws (a notice, `GET /api/notices`, also reached directly at
/// `SecretAsk.url`), never in a chat's
/// records, so no agent, model or app ever reads what they paste.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct AskSecret {
    /// The secret's name in its person's Vault (1 to 32 of `a-z0-9-`).
    pub name: String,
    /// Why, in the agent's words, shown on the card: 1 to 200 characters.
    pub why: String,
    /// The hosts it would go to (exact DNS names, at most 8); none, kept
    /// and sent nowhere until its person says where.
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(extend("default" = [])))]
    pub hosts: Vec<String>,
    /// A secret its person keeps already (its value refused, say): its
    /// card leads with a masked field and Replace, which swaps the sealed
    /// value and keeps the rest (FIN-1144). For a new name, no different.
    /// Written only when true, so an ask without it reads as before.
    #[serde(default, skip_serializing_if = "crate::is_default")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = false)))]
    pub replace: bool,
}

/// Where an ask stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AskState {
    /// On its person's card, not answered yet.
    Waiting,
    /// Answered: the secret is in their Vault, bound to the agent.
    Saved,
    /// Their Decline.
    Declined,
    /// Not answered in time, or asked again since.
    Expired,
}

impl AskState {
    /// Its name, as the wire and the Vault's rows say it.
    pub fn name(self) -> &'static str {
        match self {
            AskState::Waiting => "waiting",
            AskState::Saved => "saved",
            AskState::Declined => "declined",
            AskState::Expired => "expired",
        }
    }

    /// The state `name` names (`name`'s inverse).
    pub fn named(name: &str) -> Option<AskState> {
        [AskState::Waiting, AskState::Saved, AskState::Declined, AskState::Expired].into_iter().find(|s| s.name() == name)
    }
}

/// An ask, as its agent and its person read it: never a value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct SecretAsk {
    /// 32 hex.
    pub id: String,
    pub name: String,
    pub state: AskState,
    /// When it expires unanswered, in ms since the epoch.
    pub expires_at: i64,
    /// Platform-origin URL the person can open directly (`/vault/ask/{id}`)
    /// to enter or approve this secret on the platform's own page.
    pub url: String,
}

/// `POST /api/vault/asks/{id}`: the person's answer — what they pasted for a
/// new secret, `allow: true` to share or widen a secret they already keep,
/// or `replace: true` with what they pasted to swap its value.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AnswerAsk {
    /// Which secret its card showed held under the ask's name (its
    /// revision, `"none"` for none), as the card's action carries it: the
    /// answer grants what the card said, or nothing (409).
    pub held: String,
    /// What the person pasted (required for a new secret; refused with `allow`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub value: Option<String>,
    /// True on an Allow card for an existing secret: keeps its sealed value
    /// and place, adds the asking agent, and unions any asked hosts.
    #[serde(default)]
    #[cfg_attr(feature = "schema", schemars(extend("default" = false)))]
    pub allow: bool,
    /// True for Replace on a card for an existing secret (FIN-1144), with
    /// `value`: swaps its sealed value and keeps its place, hosts and
    /// grants, adds the asking agent and unions any asked hosts, as Allow.
    #[serde(default, skip_serializing_if = "crate::is_default")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = false)))]
    pub replace: bool,
}

/// The external field a secret resolves from when its agent or app uses it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SecretSource {
    pub source: String,
    #[serde(rename = "ref")]
    pub reference: String,
    pub label: String,
}

/// Setup instructions installed by the deployment for one source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SourceInfo {
    pub source: String,
    pub title: String,
    pub setup_url: String,
    pub setup_steps: Vec<String>,
    pub token_label: String,
    pub disconnect_note: String,
}

/// A configured source, with connection metadata when linked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Source {
    pub info: SourceInfo,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub link: Option<Link>,
}

/// A retained connection for a source this deployment no longer offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DisabledLink {
    pub source: String,
    pub label: String,
    pub at: i64,
    pub revision: String,
}

/// The password managers available in the person's Settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Sources {
    pub sources: Vec<Source>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = [])))]
    pub disabled: Vec<DisabledLink>,
}

/// The safe part of a connection, as seen by its person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Link {
    pub label: String,
    pub at: i64,
    pub revision: String,
}

/// Connect a source using its setup token. Its derived Debug contains the token for the wire checker. Never log one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Connect {
    pub token: String,
}

/// Whether a connection was removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LinkRemoved {
    pub removed: bool,
}

/// The available items from the connected vault.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Items {
    pub items: Vec<Item>,
}

/// An item title and the opaque ID used to browse its fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Item {
    pub item: String,
    pub title: String,
}

/// Bindable fields and optional website host hints for one item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Fields {
    pub fields: Vec<Field>,
    pub hosts: Vec<String>,
}

/// A field label and the opaque reference used to bind it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Field {
    #[serde(rename = "ref")]
    pub reference: String,
    pub label: String,
}

/// The service binding for an enabled source, named by its catalog id.
pub fn source_binding(source: &str) -> String {
    format!("VAULT_SOURCE_{}", source.replace('-', "_").to_ascii_uppercase())
}
