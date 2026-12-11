//! A deployment's provider catalog (decisions 22 and 37; docs/computers.md,
//! "Connections and operator keys"): every credential its computers'
//! guests may use, one typed row per provider, from the deployment's
//! configuration (`FRAGMENT_PROVIDERS`, in parts: `part_var`). A row says
//!
//! - what the provider is: a `connection` (WorkOS Pipes, acting as the
//!   person), an `operator` key (the operator's, metered at its price), or
//!   an `own` key (the person's own, which they give the platform);
//! - its hosts: the only hosts its credential is ever sent to;
//! - where the credential goes on a request (`Placement`): a header in a
//!   format (`Authorization: Bearer {}`), a query parameter, or a half of
//!   HTTP basic auth;
//! - the environment variables a guest finds its placeholder in, the
//!   names the vendor's own SDK reads where it has one;
//! - how an operator key's calls are charged (`charges`: what its
//!   vendor's answer says each used, or the price book's for its name,
//!   `fragment_core::price::DEFAULT_CHARGES`), and its own price a call
//!   for every call they don't price (`price`);
//! - an own key's sign-in (`oauth`): the person connects it from settings,
//!   through the provider's own page, instead of pasting it (Paul,
//!   2026-10-08; `own_signin`);
//! - an own key's models (`models`): the chat-completions base URL a guest
//!   sends its model calls to, and the few models a person is offered for
//!   an agent (its `agent.json`'s `model`);
//! - a note (`note`): a line settings' Connections shows people in the
//!   provider's sheet, never on its card (a provider still reviewing the
//!   platform's sign-in, say);
//! - a connection's account host (`account_host`): where each account
//!   lives at a host of its own under the provider's (a Salesforce org at
//!   its My Domain), the suffix those hosts are under and the Pipes
//!   metadata field naming each account's, to which alone its token goes;
//! - an operator key's denied calls (`deny`): the account-wide calls its
//!   vendor can't scope away, which every agent shares the key for.
//!
//! Adding a provider is a catalog row (and, for a connection, the provider
//! enabled in the WorkOS environment): nothing in code names one.

use serde::{Deserialize, Serialize};

/// The most providers a deployment offers.
pub const PROVIDERS_MAX: usize = 64;

/// The Worker variable holding the `n`th part of a deployment's catalog
/// (`Catalog::parts`, from 1): `FRAGMENT_PROVIDERS`, then
/// `FRAGMENT_PROVIDERS_2`, `FRAGMENT_PROVIDERS_3`, … A Workers variable
/// holds 5 KB (developers.cloudflare.com/workers/platform/limits), and one
/// list of every connection's row is longer: Cloudflare refused preview's
/// once it named Linear's (code 10054, 2026-11-30).
pub fn part_var(n: usize) -> String {
    assert!(n >= 1, "parts count from 1");
    match n {
        1 => "FRAGMENT_PROVIDERS".into(),
        n => format!("FRAGMENT_PROVIDERS_{n}"),
    }
}
/// The most hosts one provider names.
pub const HOSTS_MAX: usize = 16;
/// The most places one provider's credential may go.
pub const PLACEMENTS_MAX: usize = 4;
/// The most environment variables one provider's placeholder is in.
pub const ENV_MAX: usize = 4;
/// A header's format, at most.
pub const FORMAT_MAX_BYTES: usize = 64;
/// A header's or a query parameter's name, at most.
pub const PLACE_NAME_MAX_BYTES: usize = 64;
/// An environment variable's name, at most.
pub const ENV_NAME_MAX_BYTES: usize = 64;
/// A URL a row names (its sign-in's, its models' base), at most.
pub const URL_MAX_BYTES: usize = 512;
/// The most models one provider offers a person to pick from.
pub const MODELS_OFFERED_MAX: usize = 16;
/// A model's id as its provider names it, at most (`anthropic/claude-…`).
pub const MODEL_ID_MAX_BYTES: usize = 128;
/// A model's name for people, at most.
pub const MODEL_NAME_MAX_BYTES: usize = 64;
/// A provider's note for people, at most, in characters (a post's length:
/// a line or two under its name).
pub const NOTE_MAX_CHARS: usize = 280;
/// The most characters of a provider's title, or of a scope's name.
pub const TITLE_MAX_CHARS: usize = 40;
/// The most scopes a connection's row names for people.
pub const SCOPE_NAMES_MAX: usize = 64;
/// The most accounts a person connects at one provider: Pipes' own limit
/// (it answers 409 `connected_account_limit_reached` past it).
pub const ACCOUNTS_MAX: u8 = 25;
/// The most calls one operator row denies.
pub const DENY_MAX: usize = 32;
/// A denied call as a row names it, at most.
pub const DENY_ENTRY_MAX_BYTES: usize = 256;
/// A row's `calls_an_hour`, at most.
pub const CALLS_AN_HOUR_MAX: u32 = 100_000;
/// The operator keys held to a number of calls an hour each computer
/// (`calls_an_hour`) unless a row names its own: Google Places, which no
/// call is charged for (2026-11-20: kept free, rate-limited so no one
/// calls it at very high volume). An agent's place lookups take a few
/// calls each; 120 an hour is a lookup every 30 seconds.
pub const DEFAULT_CALLS_AN_HOUR: [(&str, u32); 1] = [("google-places", 120)];
/// An operator row's charges, the calls each is for, a charge's JSON
/// pointer and its unit's name.
pub const CHARGES_MAX: usize = 8;
pub const CHARGE_CALLS_MAX: usize = 8;
pub const CHARGE_POINTER_MAX_BYTES: usize = 128;
pub const CHARGE_UNIT_MAX_BYTES: usize = 32;

/// What a provider's credential is (decisions 22 and 37): a `connection`
/// (WorkOS Pipes, a short-lived token acting as the person), an `operator`
/// key (lent to every agent, each call metered to its owner at the row's
/// price and the margin), or an `own` key (the person's, never metered).
/// The wire type is proto's.
pub use fragment_proto::computer::ConnectionAccess;
pub use fragment_proto::computer::ProviderKind as Kind;

/// Which half of HTTP basic auth (`user:password`) holds the credential.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Half {
    User,
    Password,
}

/// Where a provider takes its credential. On the wire (the catalog's
/// JSON): `{"header": "authorization", "format": "Bearer {}"}` (the format
/// is `{}` unless named), `{"query": "key"}`, or `{"basic": "password"}`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "PlacementWire", into = "PlacementWire")]
pub enum Placement {
    /// A header (its name lower case), its value the format with the
    /// credential in place of `{}`.
    Header { name: String, format: String },
    /// A query parameter, its value the credential.
    Query { name: String },
    /// `Authorization: Basic`, the credential its user or its password.
    Basic { half: Half },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlacementWire {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    header: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    query: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    basic: Option<Half>,
}

impl TryFrom<PlacementWire> for Placement {
    type Error = String;
    fn try_from(w: PlacementWire) -> Result<Placement, String> {
        match (w.header, w.format, w.query, w.basic) {
            (Some(name), format, None, None) => Ok(Placement::Header { name, format: format.unwrap_or_else(|| "{}".into()) }),
            (None, None, Some(name), None) => Ok(Placement::Query { name }),
            (None, None, None, Some(half)) => Ok(Placement::Basic { half }),
            _ => Err("a placement is one of {\"header\", \"format\"?}, {\"query\"} or {\"basic\": \"user\"|\"password\"}".into()),
        }
    }
}

impl From<Placement> for PlacementWire {
    fn from(p: Placement) -> PlacementWire {
        match p {
            Placement::Header { name, format } => PlacementWire { header: Some(name), format: Some(format), query: None, basic: None },
            Placement::Query { name } => PlacementWire { header: None, format: None, query: Some(name), basic: None },
            Placement::Basic { half } => PlacementWire { header: None, format: None, query: None, basic: Some(half) },
        }
    }
}

impl Placement {
    /// How a person reads it: `Authorization: Bearer {}`, `?key=`, `basic auth's password`.
    pub fn describe(&self) -> String {
        match self {
            Placement::Header { name, format } => format!("{name}: {format}"),
            Placement::Query { name } => format!("?{name}="),
            Placement::Basic { half: Half::User } => "basic auth's user".into(),
            Placement::Basic { half: Half::Password } => "basic auth's password".into(),
        }
    }
}

/// A call an operator key never goes on (`deny`): one that reaches the
/// whole account its vendor gave the key for (every agent's history, a
/// key minted from it), which every agent shares. On the wire `"GET
/// /v1/history"`: a method or `*`, then a path in which a `*` segment is
/// any one segment and a last `**` the rest, none or more. Without `**`
/// the path is the whole path: `GET /v2/agent` denies the list and not
/// `/v2/agent/{id}`. Matched case aside (`matches`); a GET entry covers
/// HEAD, which a server answers as GET.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Deny {
    /// `None` is any method.
    method: Option<String>,
    /// Each a literal segment, or `*`.
    segments: Vec<String>,
    /// A last `**`.
    rest: bool,
}

/// The methods a denied call names, or `*`.
const DENY_METHODS: [&str; 7] = ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];

/// A literal segment of a denied call's path: a path's plain characters,
/// never `.` or `..` (nothing a swap's reading of a path would let by:
/// `swap::plain_segments`).
fn deny_segment_ok(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~:@!$&'()+,=".contains(&b))
}

impl TryFrom<String> for Deny {
    type Error = String;
    fn try_from(text: String) -> Result<Deny, String> {
        let bad = || format!("{text:?} is not a call to deny: METHOD /path (a method or *; a * segment is any one, a last ** the rest), at most {DENY_ENTRY_MAX_BYTES} bytes");
        let (method, path) = text.split_once(' ').ok_or_else(bad)?;
        let path = path.strip_prefix('/').filter(|_| text.len() <= DENY_ENTRY_MAX_BYTES).ok_or_else(bad)?;
        let method = match method {
            "*" => None,
            m if DENY_METHODS.contains(&m) => Some(m.to_string()),
            _ => return Err(bad()),
        };
        let mut segments: Vec<String> = path.split('/').filter(|_| !path.is_empty()).map(str::to_string).collect();
        let rest = segments.last().is_some_and(|s| s == "**");
        if rest {
            segments.pop();
        }
        if !segments.iter().all(|s| s == "*" || deny_segment_ok(s)) {
            return Err(bad());
        }
        Ok(Deny { method, segments, rest })
    }
}

impl From<Deny> for String {
    fn from(d: Deny) -> String {
        d.to_string()
    }
}

impl std::fmt::Display for Deny {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let rest = self.rest.then_some("**");
        let path: Vec<&str> = self.segments.iter().map(String::as_str).chain(rest).collect();
        write!(f, "{} /{}", self.method.as_deref().unwrap_or("*"), path.join("/"))
    }
}

impl Deny {
    /// Whether a call of `method` on a path read as `segments` (each
    /// decoded, none empty: `swap::plain_segments`) is this one. A literal
    /// segment is also itself and a `.` suffix (`history.json`), as some
    /// servers route a format suffix to the path without it.
    pub fn matches(&self, method: &str, segments: &[Vec<u8>]) -> bool {
        let method_is = |m: &str| m.eq_ignore_ascii_case(method) || (m == "GET" && method.eq_ignore_ascii_case("HEAD"));
        let length = if self.rest { segments.len() >= self.segments.len() } else { segments.len() == self.segments.len() };
        let segment_is = |p: &String, s: &Vec<u8>| p == "*" || (s.get(..p.len()).is_some_and(|head| head.eq_ignore_ascii_case(p.as_bytes())) && s.get(p.len()).is_none_or(|b| *b == b'.'));
        self.method.as_deref().is_none_or(method_is) && length && self.segments.iter().zip(segments).all(|(p, s)| segment_is(p, s))
    }
}

/// An operator key's price at list: `micros` per `per` calls (the margin
/// is added by the price book).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Price {
    pub micros: i64,
    pub per: u64,
}

/// One way an operator key's calls are charged (FIN-616): the calls it is
/// for (`calls`, each named as a `deny` names one), and what one costs.
/// Naming a `header` of the answer or a `json` pointer (RFC 6901) into its
/// body (a JSON object read whole, or an event stream's last event naming
/// it), it charges the whole number there of `unit`s, at `price` a unit;
/// naming neither, it charges one. Its usage is `<provider>:<unit>`. A
/// row's charges are tried in order: the
/// first that is for the call and whose number its answer says is the
/// call's, and a call none of them prices is charged nothing. What is
/// read is config, never a code path of the vendor's own: a row names its
/// charges, or takes the price book's for its name
/// (`price::DEFAULT_CHARGES`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Charge {
    pub calls: Vec<Deny>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json: Option<String>,
    pub unit: String,
    pub price: Price,
}

impl Charge {
    /// The name the book prices this charge's units by, on `provider`'s
    /// row: its `:` is in no provider's name, so it is never a row's own.
    pub fn priced_as(&self, provider: &str) -> String {
        format!("{provider}:{}", self.unit)
    }
}

/// The price book's charges for operator key `name` (`price::DEFAULT_CHARGES`).
pub fn default_charges(name: &str) -> Vec<Charge> {
    let Some((_, charges)) = crate::price::DEFAULT_CHARGES.iter().find(|(n, _)| *n == name) else { return vec![] };
    let charge = |c: &crate::price::DefaultCharge| Charge {
        calls: c.calls.iter().map(|call| Deny::try_from(call.to_string()).expect("a default charge's calls are calls (the catalog's tests)")).collect(),
        header: c.header.map(str::to_string),
        json: c.json.map(str::to_string),
        unit: c.unit.to_string(),
        price: Price { micros: c.micros, per: c.per },
    };
    charges.iter().map(charge).collect()
}

/// A charge a row may name: 1 to `CHARGE_CALLS_MAX` calls, at most one
/// place to read, a header's name or a pointer an answer could have, a
/// unit of `[a-z0-9-]`, and a price in the book's bounds.
fn check_charge(c: &Charge) -> Result<(), String> {
    if c.calls.is_empty() || c.calls.len() > CHARGE_CALLS_MAX {
        return Err(format!("1 to {CHARGE_CALLS_MAX} calls, not {}", c.calls.len()));
    }
    match (&c.header, &c.json) {
        (None, None) => {}
        (Some(h), None) if !h.is_empty() && h.len() <= PLACE_NAME_MAX_BYTES && h.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') => {}
        (None, Some(p)) if p.len() <= CHARGE_POINTER_MAX_BYTES && crate::price::pointer_segments(p).is_some() => {}
        (Some(_), None) => return Err("a header is a lower-case header name".into()),
        (None, Some(_)) => return Err(format!("a JSON pointer is `/` then 1 to {} segments, none empty, at most {CHARGE_POINTER_MAX_BYTES} bytes", crate::price::POINTER_SEGMENTS_MAX)),
        (Some(_), Some(_)) => return Err("a header or a json pointer, not both".into()),
    }
    let unit_ok = !c.unit.is_empty() && c.unit.len() <= CHARGE_UNIT_MAX_BYTES && c.unit.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !unit_ok {
        return Err(format!("a unit is 1 to {CHARGE_UNIT_MAX_BYTES} of a-z, 0-9 and -"));
    }
    if !(1..=crate::price::PRICE_MAX).contains(&c.price.micros) || !(1..=crate::price::QUANTITY_MAX).contains(&c.price.per) {
        return Err("a price is at least one micro-dollar per at least one unit, within the price book's bounds".into());
    }
    Ok(())
}

/// An own key the person connects through the provider's own sign-in,
/// never pasted (Paul, 2026-10-08: "I don't want the user to need to use
/// the cli or paste an api key though, they should be able to connect them
/// from settings ideally"): an authorization with PKCE (S256) whose code
/// the platform exchanges for a key the person owns, OpenRouter's shape
/// (`own_signin`). On the wire: `{"authorize", "exchange", "manage"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyOAuth {
    /// Where the person's browser goes; `callback_url`, `code_challenge`,
    /// `code_challenge_method`, `state` and `key_label` are added to its
    /// query.
    pub authorize: String,
    /// Where the code is exchanged for the key: `POST {code,
    /// code_verifier, code_challenge_method}` → `{key}`.
    pub exchange: String,
    /// The provider's page where the person sees and revokes their keys.
    pub manage: String,
}

/// Standard authorization-code connection. Fragment completes the browser
/// round trip before importing tokens into Pipes; Pipes owns refresh.
/// The same confidential client must be configured at Pipes. Fixed vendor
/// options (for example offline access) may be in `authorize`'s query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectionOAuth {
    pub authorize: String,
    pub exchange: String,
    pub client_id: String,
    /// What a person may let their agents do, picked as they connect: each
    /// access's scopes (docs/pipes-browser-binding.md, Access).
    pub access: Access,
    /// Where a disconnect revokes the grant (RFC 7009, `POST token=`): a
    /// token Pipes mints for the account, whose grant goes with it
    /// (Google's `https://oauth2.googleapis.com/revoke` takes an access
    /// token and revokes its refresh token too). Without it a disconnect
    /// deletes the account at Pipes and the grant stays at the provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoke: Option<String>,
    /// How its provider spells an authorization's scopes and answers its
    /// grant, where not as RFC 6749 does (`scope`, joined by a space; the
    /// answer itself, a bearer token): Slack's user token,
    /// `{"scope_param": "user_scope", "scopes_joined": ",",
    /// "grant_at": "authed_user", "token_type": "user"}`
    /// (`connection_signin::answered`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<OAuthFormat>,
    /// The provider's page where an admin installs the client's app in
    /// their account, for a provider that authorizes no one in an account
    /// its app is not installed in and whose authorization cannot install
    /// it (monday.com, for an app not in its marketplace: its
    /// `response_type=install` link). It returns nowhere, so settings
    /// offers it as a step of its own beside Connect
    /// (`connection_signin::install_url`, which adds `client_id`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install: Option<String>,
}

/// A provider's own OAuth spelling (`ConnectionOAuth::format`), each fact
/// its row's, read by the one sign-in that names no provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OAuthFormat {
    /// The query parameter its authorization reads scopes in: `scope`, or
    /// one of its own ending `_scope` (Slack's `user_scope`; its `scope` is
    /// its bot's).
    pub scope_param: String,
    /// What joins its scopes there and in its answer: a space or a comma.
    pub scopes_joined: String,
    /// The field of its token answer that holds the grant (Slack's
    /// `authed_user`, beside its app's own); none, the answer itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant_at: Option<String>,
    /// The grant's `token_type`, where not `bearer` (Slack's `user`): its
    /// token is sent as a bearer token all the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_type: Option<String>,
}

/// A connection whose accounts each live at a host of their own under its
/// provider's (a Salesforce org at its My Domain, `acme.my.salesforce.com`):
/// beside its named `hosts`, its token goes to a host under `under` only
/// when that is the host the account's Pipes metadata names (`metadata`,
/// Salesforce's `instance_url`, which Pipes keeps from the provider's token
/// answers). A suffix's hosts are many owners' (anyone may make a free
/// Salesforce org), so the suffix alone never lets a token go. On the wire:
/// `{"metadata": "instance_url", "under": "my.salesforce.com"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountHost {
    pub metadata: String,
    pub under: String,
}

/// A metadata field's name, at most.
pub const METADATA_NAME_MAX_BYTES: usize = 64;

impl AccountHost {
    /// Whether `host` is under it: a host name of one label or more, then
    /// `.under`.
    pub fn covers(&self, host: &str) -> bool {
        valid_host(host) && host.strip_suffix(self.under.as_str()).is_some_and(|rest| rest.len() > 1 && rest.ends_with('.'))
    }

    /// The egress intercept that catches its hosts: `*.under`.
    pub fn glob(&self) -> String {
        format!("*.{}", self.under)
    }

    /// The host an account's Pipes metadata names: its field's URL's host,
    /// when the URL is https on its own port and names no user, and the
    /// host is under it. None otherwise: that account's token goes to no
    /// host under it.
    pub fn of_metadata(&self, metadata: &serde_json::Value) -> Option<String> {
        let url = url::Url::parse(metadata.get(&self.metadata)?.as_str()?).ok()?;
        if url.scheme() != "https" || url.port().is_some() || !url.username().is_empty() || url.password().is_some() {
            return None;
        }
        let host = url.host_str()?;
        self.covers(host).then(|| host.to_string())
    }
}

fn check_account_host(a: &AccountHost) -> Result<(), String> {
    if !valid_host(&a.under) {
        return Err(format!("{:?} is not a lower-case host name to be under", a.under));
    }
    let named = (1..=METADATA_NAME_MAX_BYTES).contains(&a.metadata.len()) && a.metadata.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if !named {
        return Err(format!("{:?} is not a metadata field's name (^[a-z0-9_]{{1,{METADATA_NAME_MAX_BYTES}}}$)", a.metadata));
    }
    Ok(())
}

/// How a provider takes a request's host (`Provider::takes`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Takes<'a> {
    /// One of its named hosts.
    Named,
    /// A host under its account host's suffix: its token goes there only
    /// if the account's metadata names it (`AccountHost::of_metadata`).
    Account(&'a AccountHost),
}

/// A connection's accesses, each what its authorization asks for: read only,
/// read and write, or both (at least one, `connection_signin::check`). Where
/// a row offers both, read and write asks for at least one scope read only
/// does not, which is how a grant is told apart (`connection_signin::access_of`).
/// Where its provider has no read-only scope (Salesforce's `api` is all its
/// user may do), the row names write alone; where the platform only reads
/// (Slack's `slack-user`, whose door handles sending), the row names read
/// alone: there is nothing to pick.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Access {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<Grant>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write: Option<Grant>,
}

impl Access {
    /// What `access` asks for: none where the row offers no such access.
    pub fn of(&self, access: ConnectionAccess) -> Option<&Grant> {
        match access {
            ConnectionAccess::Read => self.read.as_ref(),
            ConnectionAccess::Write => self.write.as_ref(),
        }
    }

    /// The accesses a person may pick as they connect, read only first.
    pub fn offered(&self) -> Vec<ConnectionAccess> {
        self.read.iter().map(|_| ConnectionAccess::Read).chain(self.write.iter().map(|_| ConnectionAccess::Write)).collect()
    }

    /// Each grant the row names, read first.
    pub fn grants(&self) -> impl Iterator<Item = &Grant> {
        self.read.iter().chain(self.write.iter())
    }
}

/// What one access asks the provider for: its OAuth scopes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    pub scopes: Vec<String>,
}

/// A model a person may pick for an agent: its id as the provider names it,
/// and its name for people.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfferedModel {
    pub id: String,
    pub name: String,
}

/// The models an own key's provider serves in OpenAI's chat-completions
/// shape: where a guest sends their calls (`base_url`, on one of the row's
/// hosts, so the swap adds the key), and the few a person is offered for
/// an agent (any of the provider's may be named in `agent.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Models {
    pub base_url: String,
    pub offer: Vec<OfferedModel>,
}

/// How a connection's OAuth client authenticates to its provider (RFC
/// 6749 §2.3.1), under the names OAuth's metadata gives the two
/// (`client_secret_post`, `client_secret_basic`): its row's `client_auth`,
/// beside its `connection_oauth`. On the wire: `"post"` (a row that names
/// none) or `"basic"`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientAuth {
    /// Its id and secret in the code exchange's form, and nothing at a
    /// revocation (Google's, Linear's and Salesforce's take the token
    /// alone).
    #[default]
    Post,
    /// HTTP Basic, its id and secret in the `Authorization` header of the
    /// code exchange and of a revocation, and in neither's body: what
    /// Zoom's, Airtable's, Xero's and Notion's token endpoints ask
    /// (`connection_signin::client_authorization`).
    Basic,
}

impl ClientAuth {
    fn is_post(&self) -> bool {
        *self == ClientAuth::Post
    }
}

/// One provider a deployment offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provider {
    pub name: String,
    pub kind: Kind,
    pub hosts: Vec<String>,
    pub placements: Vec<Placement>,
    pub env: Vec<String>,
    /// An operator row's own price a call, at list, for every call none of
    /// its charges prices (`Provider::charged`); never on another kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price: Option<Price>,
    /// How an operator key's calls are charged (`Charge`), at most
    /// `CHARGES_MAX`: named on its row, or the price book's for its name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub charges: Vec<Charge>,
    /// The most calls an hour each computer makes on an operator key, 1 to
    /// `CALLS_AN_HOUR_MAX`: named on its row, or the defaults' for its name
    /// (`DEFAULT_CALLS_AN_HOUR`); none, no limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calls_an_hour: Option<u32>,
    /// An own key's sign-in: connected from settings, never pasted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth: Option<KeyOAuth>,
    /// Absent means connection authorization is disabled; never falls back
    /// to an unbound Pipes authorization URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_oauth: Option<ConnectionOAuth>,
    /// How many accounts a person may connect at it, 1 to `ACCOUNTS_MAX`
    /// (absent: 1): a connection with `connection_oauth` only. Above 1 it
    /// reads and writes Pipes' several connections (`several`;
    /// docs/pipes-browser-binding.md, Several accounts); at 1 every call
    /// is the compatibility connection's, as before the field was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accounts_max: Option<u8>,
    /// A connection's accounts' own hosts (`AccountHost`): absent, its
    /// token goes to its named hosts alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_host: Option<AccountHost>,
    /// How a connection's OAuth client authenticates to its provider's
    /// token and revocation endpoints (`ClientAuth`): a connection with
    /// `connection_oauth` only. Absent, its id and secret in the code
    /// exchange's body, as before the field was.
    #[serde(default, skip_serializing_if = "ClientAuth::is_post")]
    pub client_auth: ClientAuth,
    /// An own key's models, which a person may pick for their agents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<Models>,
    /// What settings' Connections tells people in its sheet, whatever
    /// their state: plain text, one line (`check_note`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// What people call it (HubSpot, GitLab), where its name's words with
    /// capitals (`notice::provider_name`) are not it: one line, at most
    /// `TITLE_MAX_CHARS` characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// A connection's scopes for people: each scope, as its provider
    /// spells it, and what settings calls it (`Gmail (read)`). Settings
    /// shows a granted scope by its name here and no other, so a row names
    /// what people should see and leaves out its sign-in's. The row's, so a
    /// connection is added with no change to the shell (FIN-509).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub scope_names: std::collections::BTreeMap<String, String>,
    /// An operator key's denied calls (`Deny`), at most `DENY_MAX`: the
    /// swap refuses them before any provider is reached
    /// (`swap::SwapError::Denied`). Empty denies nothing. Not an allowlist:
    /// every other call the vendor offers goes as before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deny: Vec<Deny>,
}

impl Provider {
    /// What people call it: its row's `title`, else its name's words.
    pub fn title(&self) -> String {
        self.title.clone().unwrap_or_else(|| crate::notice::provider_name(&self.name))
    }

    /// How many accounts a person may connect at it (`accounts_max`; 1
    /// when the row names none).
    pub fn accounts_max(&self) -> u8 {
        self.accounts_max.unwrap_or(1)
    }

    /// Whether a person may connect several accounts at it: Pipes' plural
    /// calls, each naming its connected account. Otherwise every call is
    /// the compatibility connection's.
    pub fn several(&self) -> bool {
        self.accounts_max() > 1
    }

    /// What one call on this operator key is charged (FIN-616): the first
    /// of its charges for the call (any of its `methods`, the request's and
    /// any it overrides it with, on its plain path, `swap::call_of`) whose
    /// number its answer says (`said`: a charge reading a header or a JSON
    /// pointer, the whole number there; one reading neither, one), as
    /// `<provider>:<unit>`; else its own price a call (`price`, named on its
    /// row), as `<provider>`; else nothing. A call its vendor refused (no
    /// 2xx) made nothing, and is charged nothing.
    pub fn charged(&self, methods: &[&str], segments: &[Vec<u8>], status: u16, said: impl Fn(&Charge) -> Option<u64>) -> Option<crate::price::Usage> {
        if self.kind != Kind::Operator || !(200..300).contains(&status) {
            return None;
        }
        let for_call = |c: &&Charge| c.calls.iter().any(|d| methods.iter().any(|m| d.matches(m, segments)));
        // a charge that reads nothing counts one call
        let number = |c: &Charge| if c.header.is_none() && c.json.is_none() { Some(1) } else { said(c) };
        let reported = self.charges.iter().filter(for_call).find_map(|c| Some((c.priced_as(&self.name), number(c)?)));
        let (key, units) = match (reported, self.price) {
            (Some(charged), _) => charged,
            (None, Some(_)) => (self.name.clone(), 1),
            (None, None) => return None,
        };
        Some(crate::price::Usage::Key { key, units })
    }

    /// Whether a request to `host` may carry its credential, and how: one
    /// of its named hosts, or a host under its account host's suffix.
    pub fn takes(&self, host: &str) -> Option<Takes<'_>> {
        if self.hosts.iter().any(|h| h == host) {
            return Some(Takes::Named);
        }
        self.account_host.as_ref().filter(|a| a.covers(host)).map(Takes::Account)
    }

    /// Where its credential may go, as a refusal names it: its hosts, and
    /// its account host's glob.
    pub fn where_taken(&self) -> Vec<String> {
        self.hosts.iter().cloned().chain(self.account_host.as_ref().map(AccountHost::glob)).collect()
    }
}

/// Why a catalog is refused (the deploy checks it first; a node with a
/// bad one refuses its first request).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogError {
    /// Not a JSON list of providers.
    Shape(String),
    TooMany(usize),
    /// A provider's name is not `^[a-z0-9-]{1,32}$` (no leading or trailing `-`).
    Name(String),
    /// Two rows name one provider.
    Duplicate(String),
    /// Its hosts are none, too many, or one is not a lower-case host name.
    Hosts { provider: String, why: String },
    /// Its placements are none, too many, conflicting, or one is malformed.
    Placement { provider: String, why: String },
    /// Its environment variables are none, too many, or one is not a name a
    /// guest may be given.
    Env { provider: String, why: String },
    /// Two providers name one environment variable.
    DuplicateEnv(String),
    /// A price on a row that is no operator key, or one out of bounds.
    Price { provider: String, why: String },
    /// A sign-in on a row that is no own key, or one whose URLs are not
    /// https (or a local fleet's loopback).
    OAuth { provider: String, why: String },
    /// Models on a row that is no own key, a base URL not on its hosts, or
    /// an offer that is empty, too long, or names a model badly or twice.
    Models { provider: String, why: String },
    /// A note that is blank, over `NOTE_MAX_CHARS`, or more than one line
    /// of plain text.
    Note { provider: String, why: String },
    /// `accounts_max` out of 1 to `ACCOUNTS_MAX`, or on a row that is no
    /// connection with `connection_oauth`.
    Accounts { provider: String, why: String },
    /// An account host on a row that is no connection, or one whose suffix
    /// is no host name or whose metadata field is no name.
    AccountHost { provider: String, why: String },
    /// `client_auth` on a row that is no connection with
    /// `connection_oauth`: it has no OAuth client to authenticate.
    ClientAuth { provider: String, why: String },
    /// A title or a scope's name that is blank, too long or more than one
    /// line, or scope names on a row that is no connection.
    Names { provider: String, why: String },
    /// `deny` on a row that is no operator key, or more than `DENY_MAX`.
    Deny { provider: String, why: String },
    /// Charges on a row that is no operator key, too many, or one malformed.
    Charges { provider: String, why: String },
    /// A row longer, as configured, than a part of the catalog holds
    /// (`Catalog::parts`).
    TooLong { provider: String, bytes: usize, max: usize },
}

impl std::fmt::Display for CatalogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CatalogError::Shape(e) => write!(f, "the providers are a list of {{name, kind, hosts, placements, env, price?}}: {e}"),
            CatalogError::TooMany(n) => write!(f, "at most {PROVIDERS_MAX} providers, not {n}"),
            CatalogError::Name(n) => write!(f, "{n:?} is not a provider's name (^[a-z0-9-]{{1,32}}$)"),
            CatalogError::Duplicate(n) => write!(f, "{n} is named twice"),
            CatalogError::Hosts { provider, why } => write!(f, "{provider}'s hosts: {why}"),
            CatalogError::Placement { provider, why } => write!(f, "{provider}'s placements: {why}"),
            CatalogError::Env { provider, why } => write!(f, "{provider}'s env: {why}"),
            CatalogError::DuplicateEnv(n) => write!(f, "two providers name the environment variable {n}"),
            CatalogError::Price { provider, why } => write!(f, "{provider}'s price: {why}"),
            CatalogError::OAuth { provider, why } => write!(f, "{provider}'s oauth: {why}"),
            CatalogError::Models { provider, why } => write!(f, "{provider}'s models: {why}"),
            CatalogError::Note { provider, why } => write!(f, "{provider}'s note: {why}"),
            CatalogError::Accounts { provider, why } => write!(f, "{provider}'s accounts_max: {why}"),
            CatalogError::AccountHost { provider, why } => write!(f, "{provider}'s account_host: {why}"),
            CatalogError::ClientAuth { provider, why } => write!(f, "{provider}'s client_auth: {why}"),
            CatalogError::Names { provider, why } => write!(f, "{provider}'s names: {why}"),
            CatalogError::Deny { provider, why } => write!(f, "{provider}'s deny: {why}"),
            CatalogError::Charges { provider, why } => write!(f, "{provider}'s charges: {why}"),
            CatalogError::TooLong { provider, bytes, max } => write!(f, "{provider}'s row is {bytes} bytes, past the {max} a Workers variable holds: shorten it"),
        }
    }
}

impl std::error::Error for CatalogError {}

/// A provider's or a key's name: Pipes' slugs (`google-calendar`) and the
/// operator's own (`perplexity`).
pub fn valid_name(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-')
}

/// A host a credential is for: a lower-case DNS name with a dot (no port,
/// no wildcard).
pub fn valid_host(host: &str) -> bool {
    host.len() <= 253
        && host.contains('.')
        && host.split('.').all(|l| (1..=63).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && !l.starts_with('-') && !l.ends_with('-'))
}

/// Headers a credential may never be put in: the hop's own, the body's
/// framing, cookies, and the platform's (`x-fragment-…`).
const RESERVED_HEADERS: [&str; 13] =
    ["connection", "keep-alive", "proxy-authorization", "proxy-connection", "te", "trailer", "transfer-encoding", "upgrade", "host", "content-length", "content-type", "cookie", "set-cookie"];

/// Environment variables a guest image relies on: never a credential's.
const RESERVED_ENV: [&str; 11] = ["PATH", "HOME", "SHELL", "USER", "ENV", "TERM", "PWD", "PYTHONPATH", "PYTHONSTARTUP", "NODE_OPTIONS", "SSL_CERT_FILE"];
const RESERVED_ENV_PREFIXES: [&str; 4] = ["FRAGMENT_", "LD_", "BASH_", "HERMES_"];

fn header_name_ok(name: &str) -> bool {
    (1..=PLACE_NAME_MAX_BYTES).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !RESERVED_HEADERS.contains(&name)
        && !name.starts_with("x-fragment-")
}

fn format_ok(format: &str) -> bool {
    format.len() <= FORMAT_MAX_BYTES && format.bytes().all(|b| (0x20..=0x7e).contains(&b)) && format.matches("{}").count() == 1 && format.matches(['{', '}']).count() == 2
}

fn query_name_ok(name: &str) -> bool {
    (1..=PLACE_NAME_MAX_BYTES).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// Whether `name` is an environment variable a guest may be given a
/// placeholder in: upper case, and none an image relies on.
pub fn env_name_ok(name: &str) -> bool {
    (1..=ENV_NAME_MAX_BYTES).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        && !name.as_bytes()[0].is_ascii_digit()
        && !RESERVED_ENV.contains(&name)
        && !RESERVED_ENV_PREFIXES.iter().any(|p| name.starts_with(p))
}

/// Whether one place a credential may go is one: a header a credential
/// may go in, in a format with `{}` once; a query parameter's name; or a
/// half of basic auth. A person's Vault holds its secrets to the same
/// rules (`vault`).
pub fn placement_ok(placement: &Placement) -> Result<(), String> {
    match placement {
        Placement::Header { name, format } => {
            if !header_name_ok(name) {
                return Err(format!("{name:?} is not a header a credential may go in (lower case; no hop, framing, cookie or x-fragment- header)"));
            }
            if !format_ok(format) {
                return Err(format!("{format:?} is not a format: printable, at most {FORMAT_MAX_BYTES} bytes, `{{}}` once where the credential goes"));
            }
        }
        Placement::Query { name } => {
            if !query_name_ok(name) {
                return Err(format!("{name:?} is not a query parameter's name"));
            }
        }
        Placement::Basic { .. } => {}
    }
    Ok(())
}

fn check_placements(p: &Provider) -> Result<(), String> {
    if p.placements.is_empty() || p.placements.len() > PLACEMENTS_MAX {
        return Err(format!("1 to {PLACEMENTS_MAX}, not {}", p.placements.len()));
    }
    let mut headers = vec![];
    let mut queries = vec![];
    let mut basic = false;
    for placement in &p.placements {
        placement_ok(placement)?;
        match placement {
            Placement::Header { name, .. } => headers.push(name.as_str()),
            Placement::Query { name } => queries.push(name.as_str()),
            Placement::Basic { .. } => {
                if basic {
                    return Err("basic auth is named twice".into());
                }
                basic = true;
            }
        }
    }
    let mut sorted = headers.clone();
    sorted.sort_unstable();
    sorted.dedup();
    if sorted.len() != headers.len() {
        return Err("a header is named twice".into());
    }
    let mut sorted = queries.clone();
    sorted.sort_unstable();
    sorted.dedup();
    if sorted.len() != queries.len() {
        return Err("a query parameter is named twice".into());
    }
    if basic && headers.contains(&"authorization") {
        return Err("basic auth is the authorization header: name one or the other".into());
    }
    Ok(())
}

/// Whether `host` is this machine's own loopback, by name or address.
pub fn is_loopback(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

/// A URL a row names, checked: https on a host name (no port), or with
/// `loopback`, a local fleet's fake at `http://127.0.0.1:<port>` (the
/// cell refuses one but on a fleet whose egress may reach local addresses).
/// No user, no fragment. Answers its host.
pub fn row_url(u: &str, loopback: bool) -> Result<String, String> {
    if u.len() > URL_MAX_BYTES {
        return Err(format!("a URL is at most {URL_MAX_BYTES} bytes"));
    }
    let parsed = url::Url::parse(u).map_err(|e| format!("{u:?} is not a URL: {e}"))?;
    if !parsed.username().is_empty() || parsed.password().is_some() || parsed.fragment().is_some() {
        return Err(format!("{u:?} names a user or a fragment"));
    }
    let host = parsed.host_str().unwrap_or_default().to_string();
    match parsed.scheme() {
        "https" if valid_host(&host) && parsed.port().is_none() => Ok(host),
        "http" if loopback && is_loopback(&host) && parsed.port().is_some() => Ok(host),
        _ => Err(format!("{u:?} is not https on a host name{}", if loopback { " (nor a local fleet's http://127.0.0.1:<port>)" } else { "" })),
    }
}

/// Whether `id` is a model's id as a provider names one: 1 to
/// `MODEL_ID_MAX_BYTES` of letters, digits and `.`, `_`, `-`, `:`, `/`, `@`.
pub fn valid_model_id(id: &str) -> bool {
    (1..=MODEL_ID_MAX_BYTES).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':' | b'/' | b'@'))
}

fn check_oauth(o: &KeyOAuth) -> Result<(), String> {
    row_url(&o.authorize, true).map_err(|e| format!("authorize: {e}"))?;
    row_url(&o.exchange, true).map_err(|e| format!("exchange: {e}"))?;
    row_url(&o.manage, false).map_err(|e| format!("manage: {e}"))?;
    Ok(())
}

fn check_models(m: &Models, hosts: &[String]) -> Result<(), String> {
    let host = row_url(&m.base_url, false).map_err(|e| format!("base_url: {e}"))?;
    if !hosts.contains(&host) {
        return Err(format!("base_url's host {host} is none of its hosts, so its key would never be added"));
    }
    if m.base_url.ends_with('/') || m.base_url.contains('?') {
        return Err("base_url is named without a query or a trailing /: a guest adds /chat/completions".into());
    }
    if m.offer.is_empty() || m.offer.len() > MODELS_OFFERED_MAX {
        return Err(format!("it offers 1 to {MODELS_OFFERED_MAX} models, not {}", m.offer.len()));
    }
    let mut ids = vec![];
    for o in &m.offer {
        if !valid_model_id(&o.id) {
            return Err(format!("{:?} is not a model's id", o.id));
        }
        if !(1..=MODEL_NAME_MAX_BYTES).contains(&o.name.len()) || !o.name.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
            return Err(format!("{}'s name is 1 to {MODEL_NAME_MAX_BYTES} printable characters", o.id));
        }
        if ids.contains(&o.id.as_str()) {
            return Err(format!("{} is offered twice", o.id));
        }
        ids.push(o.id.as_str());
    }
    Ok(())
}

/// A note people read under a provider's name: 1 to `NOTE_MAX_CHARS`
/// characters, not blank, and no control character (so one line; settings
/// shows it as text, never as markup).
fn check_note(note: &str) -> Result<(), String> {
    let chars = note.chars().count();
    if !(1..=NOTE_MAX_CHARS).contains(&chars) || note.trim().is_empty() {
        return Err(format!("1 to {NOTE_MAX_CHARS} characters, not blank (it has {chars})"));
    }
    if note.chars().any(char::is_control) {
        return Err("one line of plain text: no line break or other control character".into());
    }
    Ok(())
}

/// A name people read in settings (a provider's title, a scope's name): 1
/// to `TITLE_MAX_CHARS` characters, not blank, one line.
fn check_title(what: &str, said: &str) -> Result<(), String> {
    let chars = said.chars().count();
    if !(1..=TITLE_MAX_CHARS).contains(&chars) || said.trim().is_empty() || said.chars().any(char::is_control) {
        return Err(format!("{what} is one line of 1 to {TITLE_MAX_CHARS} characters, not blank"));
    }
    Ok(())
}

/// A deployment's providers, checked: each is offered as its row says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Catalog {
    providers: Vec<Provider>,
}

impl Catalog {
    /// The catalog `json` names: a list of rows.
    pub fn parse(json: &str) -> Result<Catalog, CatalogError> {
        Catalog::parse_parts([json])
    }

    /// The catalog its `parts` (`part_var`'s, in order) name together: each
    /// a list of rows, their rows one catalog's, checked as one.
    pub fn parse_parts<'a>(parts: impl IntoIterator<Item = &'a str>) -> Result<Catalog, CatalogError> {
        let mut rows: Vec<Provider> = vec![];
        for json in parts {
            let part: Vec<Provider> = serde_json::from_slice(json.as_bytes()).map_err(|e| CatalogError::Shape(e.to_string()))?;
            rows.extend(part);
        }
        Catalog::of(rows)
    }

    /// The rows as a deployment names them (`as_configured`), in order, as
    /// the fewest JSON lists of at most `max_bytes` each that hold them,
    /// every row whole in one: the values of `part_var(1)`, `part_var(2)`,
    /// … (`parse_parts` reads them back). None for an empty catalog. A row
    /// longer alone than `max_bytes` is refused, naming it.
    pub fn parts(&self, max_bytes: usize) -> Result<Vec<String>, CatalogError> {
        let mut parts: Vec<String> = vec![];
        let mut part = String::new();
        for p in self.as_configured() {
            let row = serde_json::to_string(&p).expect("a row serializes");
            // `[row]` alone, or `,row]` after the part's rows
            if row.len() + 2 > max_bytes {
                return Err(CatalogError::TooLong { provider: p.name, bytes: row.len() + 2, max: max_bytes });
            }
            if !part.is_empty() && part.len() + 1 + row.len() + 1 > max_bytes {
                part.push(']');
                parts.push(std::mem::take(&mut part));
            }
            part.push(if part.is_empty() { '[' } else { ',' });
            part.push_str(&row);
        }
        if !part.is_empty() {
            part.push(']');
            parts.push(part);
        }
        assert!(parts.iter().all(|p| p.len() <= max_bytes), "each part fits");
        Ok(parts)
    }

    /// `rows`, checked, each operator key with its price (its own, or the
    /// price book's default for its name).
    pub fn of(mut rows: Vec<Provider>) -> Result<Catalog, CatalogError> {
        if rows.len() > PROVIDERS_MAX {
            return Err(CatalogError::TooMany(rows.len()));
        }
        let mut names = vec![];
        let mut envs: Vec<String> = vec![];
        for p in &mut rows {
            if !valid_name(&p.name) {
                return Err(CatalogError::Name(p.name.clone()));
            }
            if names.contains(&p.name) {
                return Err(CatalogError::Duplicate(p.name.clone()));
            }
            names.push(p.name.clone());
            let provider = p.name.clone();
            if p.hosts.is_empty() || p.hosts.len() > HOSTS_MAX {
                return Err(CatalogError::Hosts { provider, why: format!("1 to {HOSTS_MAX}, not {}", p.hosts.len()) });
            }
            if let Some(h) = p.hosts.iter().find(|h| !valid_host(h)) {
                return Err(CatalogError::Hosts { provider, why: format!("{h:?} is not a lower-case host name") });
            }
            p.hosts.sort_unstable();
            p.hosts.dedup();
            check_placements(p).map_err(|why| CatalogError::Placement { provider: provider.clone(), why })?;
            if p.env.is_empty() || p.env.len() > ENV_MAX {
                return Err(CatalogError::Env { provider, why: format!("1 to {ENV_MAX} names, not {}", p.env.len()) });
            }
            for e in &p.env {
                if !env_name_ok(e) {
                    return Err(CatalogError::Env { provider, why: format!("{e:?} is not one a guest may be given (upper case; none an image relies on, nor FRAGMENT_…)") });
                }
                if envs.contains(e) {
                    return Err(CatalogError::DuplicateEnv(e.clone()));
                }
                envs.push(e.clone());
            }
            match (p.kind, p.price) {
                (Kind::Operator, Some(price)) => {
                    if !(1..=crate::price::PRICE_MAX).contains(&price.micros) || !(1..=crate::price::QUANTITY_MAX).contains(&price.per) {
                        return Err(CatalogError::Price { provider, why: "at least one micro-dollar per at least one call, within the price book's bounds".into() });
                    }
                }
                (_, Some(_)) => return Err(CatalogError::Price { provider, why: format!("a {} has no price: only an operator key is metered", p.kind.name()) }),
                (_, None) => {}
            }
            match (p.kind, p.charges.is_empty()) {
                (Kind::Operator, true) => p.charges = default_charges(&p.name),
                (Kind::Operator, false) if p.charges.len() > CHARGES_MAX => return Err(CatalogError::Charges { provider, why: format!("at most {CHARGES_MAX}, not {}", p.charges.len()) }),
                (Kind::Operator, false) => {
                    for c in &p.charges {
                        check_charge(c).map_err(|why| CatalogError::Charges { provider: provider.clone(), why })?;
                    }
                }
                (_, false) => return Err(CatalogError::Charges { provider, why: format!("a {} has no charges: only an operator key is metered", p.kind.name()) }),
                (_, true) => {}
            }
            match (p.kind, p.calls_an_hour) {
                (Kind::Operator, None) => p.calls_an_hour = DEFAULT_CALLS_AN_HOUR.iter().find(|(n, _)| *n == p.name).map(|(_, max)| *max),
                (Kind::Operator, Some(max)) if (1..=CALLS_AN_HOUR_MAX).contains(&max) => {}
                (_, Some(_)) => return Err(CatalogError::Charges { provider, why: format!("calls_an_hour is 1 to {CALLS_AN_HOUR_MAX}, on an operator key alone") }),
                (_, None) => {}
            }
            if let Some(o) = &p.oauth {
                if p.kind != Kind::Own {
                    return Err(CatalogError::OAuth { provider, why: format!("a {} is not signed in to: only an own key is", p.kind.name()) });
                }
                check_oauth(o).map_err(|why| CatalogError::OAuth { provider: provider.clone(), why })?;
            }
            if let Some(o) = &p.connection_oauth {
                if p.kind != Kind::Connection {
                    return Err(CatalogError::OAuth { provider, why: "connection_oauth belongs only to a connection".into() });
                }
                crate::connection_signin::check(o).map_err(|why| CatalogError::OAuth { provider: provider.clone(), why })?;
            }
            if let Some(m) = &p.models {
                if p.kind != Kind::Own {
                    return Err(CatalogError::Models { provider, why: format!("a {} offers no models: only an own key does, its owner's credit paying", p.kind.name()) });
                }
                check_models(m, &p.hosts).map_err(|why| CatalogError::Models { provider: provider.clone(), why })?;
            }
            if let Some(n) = &p.note {
                check_note(n).map_err(|why| CatalogError::Note { provider: provider.clone(), why })?;
            }
            let names = |why: String| CatalogError::Names { provider: provider.clone(), why };
            if let Some(t) = &p.title {
                check_title("its title", t).map_err(names)?;
            }
            if !p.scope_names.is_empty() && p.kind != Kind::Connection {
                return Err(names(format!("a {} has no scopes to name: only a connection does", p.kind.name())));
            }
            if p.scope_names.len() > SCOPE_NAMES_MAX {
                return Err(names(format!("at most {SCOPE_NAMES_MAX} scope names, not {}", p.scope_names.len())));
            }
            for (scope, said) in &p.scope_names {
                if scope.is_empty() || scope.len() > 256 || !scope.bytes().all(|b| (0x21..=0x7e).contains(&b)) {
                    return Err(names(format!("{scope:?} is no OAuth scope")));
                }
                check_title(&format!("{scope}'s name"), said).map_err(names)?;
            }
            if let Some(n) = p.accounts_max {
                if !(1..=ACCOUNTS_MAX).contains(&n) {
                    return Err(CatalogError::Accounts { provider, why: format!("1 to {ACCOUNTS_MAX} (Pipes' limit), not {n}") });
                }
                if p.kind != Kind::Connection || p.connection_oauth.is_none() {
                    return Err(CatalogError::Accounts { provider, why: "only a connection with connection_oauth connects several accounts: they are imported by its callback".into() });
                }
            }
            if p.client_auth != ClientAuth::Post && (p.kind != Kind::Connection || p.connection_oauth.is_none()) {
                return Err(CatalogError::ClientAuth { provider, why: "only a connection with connection_oauth has an OAuth client to authenticate".into() });
            }
            if !p.deny.is_empty() && p.kind != Kind::Operator {
                return Err(CatalogError::Deny { provider, why: format!("a {} is its person's own: only an operator key, which every agent shares, denies calls", p.kind.name()) });
            }
            if p.deny.len() > DENY_MAX {
                return Err(CatalogError::Deny { provider, why: format!("at most {DENY_MAX} calls, not {}", p.deny.len()) });
            }
            if let Some(a) = &p.account_host {
                if p.kind != Kind::Connection {
                    return Err(CatalogError::AccountHost { provider, why: format!("a {} has no accounts: only a connection does", p.kind.name()) });
                }
                check_account_host(a).map_err(|why| CatalogError::AccountHost { provider: provider.clone(), why })?;
                // a named host under the suffix would take any account's
                // token, whatever its metadata names: never
                if let Some(h) = p.hosts.iter().find(|h| a.covers(h)) {
                    return Err(CatalogError::AccountHost { provider, why: format!("{h} is under {}: an account's own host there is its metadata's to name, never the row's", a.under) });
                }
                // a reconnect of one of several updates it, which can't
                // carry metadata (`keys::pipes_import` replaces the one)
                if p.several() {
                    return Err(CatalogError::AccountHost { provider, why: "an account host's connection connects one account".into() });
                }
            }
        }
        let catalog = Catalog { providers: rows };
        catalog.priced_once()?;
        Ok(catalog)
    }

    /// Each name the book prices for this catalog has one price, and the
    /// book holds them all with its own keys beside them
    /// (`price::PRICES_MAX`, less `price::KEYS_RESERVED`): a charge's unit at
    /// another price than a name already priced (a part's, another
    /// charge's) is refused, never priced as whichever came first.
    fn priced_once(&self) -> Result<(), CatalogError> {
        let mut seen: Vec<(String, i64, u64)> = vec![];
        // one rate, however written: 5,000,000 per 1,000 is 5,000 per 1
        let same = |(m, p): (i64, u64), (n, q): (i64, u64)| i128::from(m) * i128::from(q) == i128::from(n) * i128::from(p);
        for (provider, key, micros, per, old) in self.named_prices() {
            match seen.iter().find(|(k, ..)| *k == key) {
                // an older release's estimate a call yields to the row's own price a call
                Some((_, m, p)) if !same((*m, *p), (micros, per)) && !(old && key == provider) => return Err(CatalogError::Charges { provider, why: format!("{key} is priced twice, at two prices") }),
                Some(_) => {}
                None => seen.push((key, micros, per)),
            }
        }
        match seen.len() + crate::price::KEYS_RESERVED <= crate::price::PRICES_MAX {
            true => Ok(()),
            false => Err(CatalogError::TooMany(seen.len())),
        }
    }

    /// The rows as a deployment names them (its Worker's, in `parts`):
    /// each default left out (a row's charges and calls an hour, as the
    /// book's for its name), so the variable stays the size of its config
    /// and the cell's parse fills them in again.
    pub fn as_configured(&self) -> Vec<Provider> {
        let mut rows = self.providers.clone();
        for p in rows.iter_mut().filter(|p| p.kind == Kind::Operator) {
            if p.charges == default_charges(&p.name) {
                p.charges.clear();
            }
        }
        rows
    }

    /// This catalog and a person's Vault's secrets beside it, each a row
    /// of its own (`vault::row`), for one request's swap: their names are
    /// none of the catalog's (`vault::name_ok`).
    pub fn with(&self, vault: Vec<Provider>) -> Catalog {
        assert!(vault.iter().all(|v| v.kind == Kind::Own && self.named(&v.name, false).is_none()), "a vault's secret is an own key, named apart from the catalog's keys");
        Catalog { providers: self.providers.iter().cloned().chain(vault).collect() }
    }

    pub fn providers(&self) -> &[Provider] {
        &self.providers
    }

    pub fn get(&self, name: &str) -> Option<&Provider> {
        self.providers.iter().find(|p| p.name == name)
    }

    /// The row a placeholder naming `name` is for: a connection's (`fcx_`,
    /// `connection`) or a key's (`fck_`). A person's Vault secret, a key,
    /// may share a connection's name (`vault::name_ok`; a connection the
    /// deployment offers after its person named a secret so), and each
    /// placeholder still names one row.
    pub fn named(&self, name: &str, connection: bool) -> Option<&Provider> {
        self.providers.iter().find(|p| p.name == name && (p.kind == Kind::Connection) == connection)
    }

    pub fn is_empty(&self) -> bool {
        self.providers.is_empty()
    }

    /// Every host any provider names, each once.
    pub fn hosts(&self) -> Vec<String> {
        let mut hosts: Vec<String> = self.providers.iter().flat_map(|p| p.hosts.iter().cloned()).collect();
        hosts.sort_unstable();
        hosts.dedup();
        hosts
    }

    /// What the swap intercepts, each once: every named host, and each
    /// account host's glob (`*.under`).
    pub fn intercepts(&self) -> Vec<String> {
        let mut caught: Vec<String> = self.providers.iter().flat_map(Provider::where_taken).collect();
        caught.sort_unstable();
        caught.dedup();
        caught
    }

    /// Every environment variable any provider names: what a guest may be
    /// given (so an image can pass them all through, whichever it holds).
    pub fn env_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.providers.iter().flat_map(|p| p.env.iter().cloned()).collect();
        names.sort_unstable();
        names
    }

    /// The providers whose models an agent may run now, in the catalog's
    /// order (docs/computers.md, "An agent's own model"): each an own key
    /// whose row offers models, which its owner set (`set`) and the agent
    /// is not narrowed from (`narrowed`, its `connections`: `None` is every
    /// one). Its guest's view gives it each as a credential with a
    /// `modelBase`; its `agent.json`'s `model` runs only on one of these,
    /// and otherwise it runs on its tier.
    pub fn model_providers(&self, set: &[String], narrowed: Option<&[String]>) -> Vec<String> {
        self.providers
            .iter()
            .filter(|p| p.kind == Kind::Own && p.models.is_some() && set.contains(&p.name) && narrowed.is_none_or(|list| list.contains(&p.name)))
            .map(|p| p.name.clone())
            .collect()
    }

    /// The names whose units a quote's item must say (`ledger::quote`):
    /// each operator row's charges that read their vendor's number.
    pub fn counted(&self) -> Vec<String> {
        let reading = |c: &&Charge| c.header.is_some() || c.json.is_some();
        self.providers.iter().filter(|p| p.kind == Kind::Operator).flat_map(|p| p.charges.iter().filter(reading).map(|c| c.priced_as(&p.name))).collect()
    }

    /// The operator keys' prices, as the price book takes them: each row's
    /// own a call, each of its charges' a unit (`Charge::priced_as`), and,
    /// for an older release's queued rows, the names it priced
    /// (`price::LEGACY_KEYS`). A name is priced once, as the first of these
    /// names it.
    pub fn key_prices(&self) -> Vec<crate::price::KeyPrice> {
        let mut prices: Vec<crate::price::KeyPrice> = vec![];
        for (_, key, micros, per, _) in self.named_prices() {
            if !prices.iter().any(|k| k.key == key) {
                prices.push(crate::price::KeyPrice { key, micros, per });
            }
        }
        prices
    }

    /// Every name the book prices for each operator row, by its row's
    /// name, in `key_prices`' order, a name once or more: its own price a
    /// call, its charges', and an older release's names of it (`true`:
    /// those fill a name nothing else prices, at no price of their own).
    fn named_prices(&self) -> Vec<(String, String, i64, u64, bool)> {
        use crate::price::LEGACY_KEYS;
        let mut named = vec![];
        for p in self.providers.iter().filter(|p| p.kind == Kind::Operator) {
            let own = p.price.map(|price| (p.name.clone(), price.micros, price.per, false));
            let charged = p.charges.iter().map(|c| (c.priced_as(&p.name), c.price.micros, c.price.per, false));
            let theirs = |name: &str| name == p.name || name.strip_prefix(p.name.as_str()).is_some_and(|rest| rest.starts_with(':'));
            let legacy = LEGACY_KEYS.iter().filter(|(name, ..)| theirs(name)).map(|(name, micros, per)| (name.to_string(), *micros, *per, true));
            named.extend(own.into_iter().chain(charged).chain(legacy).map(|(key, micros, per, old)| (p.name.clone(), key, micros, per, old)));
        }
        named
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn google() -> serde_json::Value {
        json!({
            "name": "google", "kind": "connection",
            "hosts": ["gmail.googleapis.com", "www.googleapis.com"],
            "placements": [{ "header": "authorization", "format": "Bearer {}" }],
            "env": ["GOOGLE_OAUTH_ACCESS_TOKEN"],
        })
    }

    fn parse(v: serde_json::Value) -> Result<Catalog, CatalogError> {
        Catalog::parse(&v.to_string())
    }

    /// Valid: each kind, each placement, and an operator key's default
    /// price from the price book.
    #[test]
    fn a_catalog_of_every_kind_and_placement() {
        let c = parse(json!([
            google(),
            { "name": "perplexity", "kind": "operator", "hosts": ["api.perplexity.ai"], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": ["PERPLEXITY_API_KEY"] },
            { "name": "google-places", "kind": "operator", "hosts": ["places.googleapis.com"], "placements": [{ "header": "x-goog-api-key" }, { "query": "key" }], "env": ["GOOGLE_PLACES_API_KEY"], "price": { "micros": 1, "per": 1 } },
            { "name": "mail", "kind": "own", "hosts": ["api.mail.test"], "placements": [{ "basic": "password" }], "env": ["MAIL_API_KEY"] },
        ]))
        .unwrap();
        assert_eq!(c.providers().len(), 4);
        assert_eq!((c.get("perplexity").unwrap().price, &c.get("perplexity").unwrap().charges), (None, &default_charges("perplexity")), "the price book's charges, and no price of its own");
        assert_eq!(c.get("google-places").unwrap().price, Some(Price { micros: 1, per: 1 }), "a row's own price wins");
        assert_eq!(c.get("google-places").unwrap().placements[0], Placement::Header { name: "x-goog-api-key".into(), format: "{}".into() }, "a header's format is {{}} unless named");
        assert_eq!(c.get("mail").unwrap().placements[0], Placement::Basic { half: Half::Password });
        assert_eq!(c.hosts(), vec!["api.mail.test", "api.perplexity.ai", "gmail.googleapis.com", "places.googleapis.com", "www.googleapis.com"]);
        assert_eq!(c.env_names(), vec!["GOOGLE_OAUTH_ACCESS_TOKEN", "GOOGLE_PLACES_API_KEY", "MAIL_API_KEY", "PERPLEXITY_API_KEY"]);
        assert_eq!(c.key_prices().iter().map(|k| k.key.as_str()).collect::<Vec<_>>(), vec!["perplexity:call", "perplexity", "google-places", "google-places:photo"], "only operator keys are priced: their charges, their own and an older release's names");
        // the wire form reads back as it is written
        let again = Catalog::parse(&serde_json::to_string(c.providers()).unwrap()).unwrap();
        assert_eq!(again, c);
        assert!(Catalog::parse("[]").unwrap().is_empty());
    }

    /// FIN-616: what one call of each vendor is charged, by the first of
    /// its row's charges that is for the call and whose number its answer
    /// says: xAI's ticks on a POST (a read says its cost again), ElevenLabs'
    /// characters by either header, its music a call, Firecrawl's credits
    /// on a scrape and a v2 search (a crawl's poll is not read), fal's
    /// units on Klein alone, X's posts on a read, Perplexity's and Browser
    /// Use's starts a call each; a call its vendor refused nothing; a row's
    /// own price for every call its charges don't price; Google Places'
    /// nothing. A request's method override counts as its method, as a
    /// deny's does. The book prices each name once, an older release's too.
    #[test]
    fn a_call_is_charged_by_its_vendors_own_number() {
        let row = |name: &str, extra: serde_json::Value| {
            let mut row = json!({ "name": name, "kind": "operator", "hosts": [format!("api.{name}.test")], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": [format!("{}_KEY", name.to_uppercase().replace('-', "_"))] });
            row.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            row
        };
        let names = ["xai", "elevenlabs", "firecrawl", "fal", "x", "perplexity", "browser-use", "google-places"];
        let c = parse(json!(names.map(|n| row(n, json!({}))))).unwrap();
        let segments = |path: &str| path.split('/').filter(|s| !s.is_empty()).map(|s| s.as_bytes().to_vec()).collect::<Vec<_>>();
        // `said`: what an answer names, by header or pointer
        let call = |name: &str, methods: &[&str], path: &str, status: u16, said: &[(&str, u64)]| {
            let read = |ch: &Charge| said.iter().find(|(at, _)| ch.header.as_deref() == Some(*at) || ch.json.as_deref() == Some(*at)).map(|(_, n)| *n);
            c.get(name).unwrap().charged(methods, &segments(path), status, read).map(|u| match u {
                crate::price::Usage::Key { key, units } => (key, units),
                other => panic!("a key's usage, not {other:?}"),
            })
        };
        let key = |k: &str, units: u64| Some((k.to_string(), units));
        let ticks = [("/usage/cost_in_usd_ticks", 1_234_500)];
        assert_eq!(call("xai", &["POST"], "/v1/responses", 200, &ticks), key("xai:tick", 1_234_500));
        assert_eq!(call("xai", &["POST"], "/v1/images/generations", 200, &ticks), key("xai:tick", 1_234_500), "an image, by its cost");
        assert_eq!(call("xai", &["POST"], "/v1/responses", 200, &[("/response/usage/cost_in_usd_ticks", 77)]), key("xai:tick", 77), "a Responses stream, in its last event's response");
        assert_eq!(call("xai", &["GET"], "/v1/responses/r1", 200, &ticks), None, "a stored response read says its cost again: not read");
        assert_eq!(call("xai", &["POST"], "/v1/chat/completions", 200, &[]), None, "an answer that says nothing, nothing");
        assert_eq!(call("xai", &["POST"], "/v1/responses", 429, &ticks), None, "a call its vendor refused made nothing");
        assert_eq!(call("elevenlabs", &["POST"], "/v1/text-to-speech/voice", 200, &[("character-cost", 200)]), key("elevenlabs:character", 200));
        assert_eq!(call("elevenlabs", &["POST"], "/v1/text-to-speech/voice/stream", 200, &[("x-character-count", 120)]), key("elevenlabs:character", 120), "either header");
        assert_eq!(call("elevenlabs", &["POST"], "/v1/music", 200, &[]), key("elevenlabs:music", 1), "music a call");
        assert_eq!(call("elevenlabs", &["GET"], "/v1/voices", 200, &[]), None, "a voice list, nothing");
        let credits = [("/data/metadata/creditsUsed", 5), ("/creditsUsed", 2)];
        assert_eq!(call("firecrawl", &["POST"], "/v2/scrape", 200, &credits), key("firecrawl:credit", 5));
        assert_eq!(call("firecrawl", &["POST"], "/v1/scrape", 200, &credits), key("firecrawl:credit", 5));
        assert_eq!(call("firecrawl", &["POST"], "/v2/scrape", 200, &[("/data/creditsCost", 5)]), key("firecrawl:credit", 5), "Alexandria scrape says creditsCost under data");
        assert_eq!(call("firecrawl", &["POST"], "/v2/scrape", 200, &[("/data/alexandria/0/creditsCost", 10)]), key("firecrawl:credit", 10), "Alexandria item-only creditsCost fallback");
        assert_eq!(call("firecrawl", &["POST"], "/v2/scrape", 200, &[("/creditsUsed", 15)]), key("firecrawl:credit", 15), "fallback top-level creditsUsed on scrape");
        assert_eq!(call("firecrawl", &["POST"], "/v2/scrape", 200, &[("/data/creditsCost", 0)]), key("firecrawl:credit", 0), "free Alexandria call is 0 credits");
        assert_eq!(call("firecrawl", &["POST"], "/v2/scrape", 403, &credits), None, "a blocked prompt-injection scrape is refused and charged nothing");
        assert_eq!(call("firecrawl", &["POST"], "/v2/parse", 200, &[("/creditsUsed", 12), ("/data/metadata/numPages", 12)]), key("firecrawl:credit", 12), "v2 parse says creditsUsed at top level");
        assert_eq!(call("firecrawl", &["POST"], "/v2/parse", 200, &[("/data/metadata/creditsUsed", 8), ("/data/metadata/numPages", 8)]), key("firecrawl:credit", 8), "parse metadata creditsUsed wins once");
        assert_eq!(call("firecrawl", &["POST"], "/v2/parse", 200, &[("/data/metadata/numPages", 6)]), key("firecrawl:credit", 6), "parse falls back to numPages");
        assert_eq!(call("firecrawl", &["POST"], "/v2/search", 200, &credits), key("firecrawl:credit", 2));
        assert_eq!(call("firecrawl", &["POST"], "/v2/search", 200, &[("/creditsUsed", 0)]), key("firecrawl:credit", 0), "Alexandria discovery search is 0 credits");
        assert_eq!(call("firecrawl", &["POST"], "/v2/map", 200, &[]), key("firecrawl:credit", 1), "a map, a credit");
        assert_eq!(call("firecrawl", &["GET"], "/v2/crawl/c1", 200, &credits), None, "a crawl's poll says the credits so far, again");
        assert_eq!(call("firecrawl", &["GET"], "/v2/batch/scrape/b1", 200, &credits), None, "a batch scrape's poll says the credits so far, again");
        let units = [("x-fal-billable-units", 2)];
        assert_eq!(call("fal", &["POST"], "/fal-ai/flux-2/klein/9b", 200, &units), key("fal:flux-2-klein-9b", 2));
        assert_eq!(call("fal", &["POST"], "/fal-ai/flux-pro", 200, &units), None, "another model's units are priced by no charge");
        let posts = [("/meta/result_count", 7)];
        assert_eq!(call("x", &["GET"], "/2/tweets/search/recent", 200, &posts), key("x:post", 7));
        assert_eq!(call("x", &["POST", "GET"], "/2/tweets/search/recent", 200, &posts), key("x:post", 7), "a method override counts");
        assert_eq!(call("perplexity", &["POST"], "/search", 200, &[]), key("perplexity:call", 1));
        assert_eq!(call("perplexity", &["POST"], "/search", 400, &[]), None);
        assert_eq!(call("browser-use", &["POST"], "/api/v3/sessions", 201, &[]), key("browser-use:session", 1));
        assert_eq!(call("browser-use", &["POST"], "/api/v3/sessions/s1/stop", 200, &[]), None, "a stop is no start");
        assert_eq!(call("google-places", &["GET"], "/v1/places:searchText", 200, &[]), None, "Places is charged nothing");
        // a row's own price: every call its charges don't price
        let own = parse(json!([row("xai", json!({ "price": { "micros": 7, "per": 1 } }))])).unwrap();
        assert_eq!(own.get("xai").unwrap().charged(&["GET"], &segments("/v1/models"), 200, |_| None), Some(crate::price::Usage::Key { key: "xai".into(), units: 1 }));

        let priced: Vec<String> = c.key_prices().into_iter().map(|k| k.key).collect();
        let mut sorted = priced.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), priced.len(), "each name priced once: {priced:?}");
        for name in ["xai:tick", "elevenlabs:character", "elevenlabs:music", "firecrawl:credit", "fal:flux-2-klein-9b", "x:post", "perplexity:call", "browser-use:session"] {
            assert!(priced.iter().any(|p| p == name), "{name}");
        }
        for (name, ..) in crate::price::LEGACY_KEYS {
            assert!(priced.iter().any(|p| p == name), "an older release's {name}, still priced");
        }
        let mut book = crate::price::PriceBook::defaults();
        book.keys = c.key_prices();
        assert_eq!(book.validate(), Ok(()), "a book the ledger takes");
        assert!(parse(json!([row("elevenlabs", json!({})).as_object().cloned().map(|mut r| { r["kind"] = json!("own"); r }).unwrap()])).unwrap().key_prices().is_empty(), "a person's own key is never metered");
    }

    /// Invalid: every rule, each a typed refusal.
    #[test]
    fn a_catalog_that_breaks_a_rule_is_refused() {
        let with = |f: &dyn Fn(&mut serde_json::Value)| {
            let mut g = google();
            f(&mut g);
            parse(json!([g]))
        };
        assert!(matches!(Catalog::parse("{}"), Err(CatalogError::Shape(_))));
        assert!(matches!(with(&|g| g["kind"] = json!("partner")), Err(CatalogError::Shape(_))));
        assert!(matches!(with(&|g| g["extra"] = json!(1)), Err(CatalogError::Shape(_))), "unknown fields are refused");
        assert!(matches!(with(&|g| g["name"] = json!("Google")), Err(CatalogError::Name(_))));
        assert!(matches!(parse(json!([google(), google()])), Err(CatalogError::Duplicate(_))));
        assert!(matches!(with(&|g| g["hosts"] = json!([])), Err(CatalogError::Hosts { .. })));
        assert!(matches!(with(&|g| g["hosts"] = json!(["localhost"])), Err(CatalogError::Hosts { .. })));
        assert!(matches!(with(&|g| g["hosts"] = json!(["*.googleapis.com"])), Err(CatalogError::Hosts { .. })));
        assert!(matches!(with(&|g| g["placements"] = json!([])), Err(CatalogError::Placement { .. })));
        for bad in [
            json!({ "header": "Authorization" }),
            json!({ "header": "host" }),
            json!({ "header": "x-fragment-agent" }),
            json!({ "header": "authorization", "format": "Bearer" }),
            json!({ "header": "authorization", "format": "{} {}" }),
            json!({ "header": "authorization", "format": "Bearer {x}" }),
            json!({ "query": "a b" }),
            json!({ "query": "key", "format": "{}" }),
            json!({ "basic": "both" }),
            json!({}),
        ] {
            let r = with(&|g| g["placements"] = json!([bad.clone()]));
            assert!(matches!(r, Err(CatalogError::Placement { .. }) | Err(CatalogError::Shape(_))), "{bad}: {r:?}");
        }
        assert!(matches!(with(&|g| g["placements"] = json!([{ "basic": "user" }, { "header": "authorization" }])), Err(CatalogError::Placement { .. })));
        assert!(matches!(with(&|g| g["placements"] = json!([{ "query": "k" }, { "query": "k" }])), Err(CatalogError::Placement { .. })));
        assert!(matches!(with(&|g| g["env"] = json!([])), Err(CatalogError::Env { .. })));
        for bad in ["lower", "PATH", "FRAGMENT_API", "LD_PRELOAD", "HERMES_HOME", "1KEY", "A-B"] {
            assert!(matches!(with(&|g| g["env"] = json!([bad])), Err(CatalogError::Env { .. })), "{bad}");
        }
        let twice = json!([google(), { "name": "gmail", "kind": "connection", "hosts": ["gmail.googleapis.com"], "placements": [{ "header": "authorization" }], "env": ["GOOGLE_OAUTH_ACCESS_TOKEN"] }]);
        assert!(matches!(parse(twice), Err(CatalogError::DuplicateEnv(_))));
        assert!(matches!(with(&|g| g["price"] = json!({ "micros": 1, "per": 1 })), Err(CatalogError::Price { .. })), "a connection is not metered");
        let free = json!([{ "name": "nonesuch", "kind": "operator", "hosts": ["a.test"], "placements": [{ "header": "x-api-key" }], "env": ["NONESUCH_KEY"] }]);
        let free = parse(free).expect("an operator key the book has no charges for is offered");
        assert!(free.key_prices().is_empty() && free.get("nonesuch").unwrap().charged(&["GET"], &[], 200, |_| Some(1)).is_none(), "and charged nothing (the swap says so aloud)");
        let zero = json!([{ "name": "k", "kind": "operator", "hosts": ["a.test"], "placements": [{ "header": "x-api-key" }], "env": ["K_KEY"], "price": { "micros": 0, "per": 1 } }]);
        assert!(matches!(parse(zero), Err(CatalogError::Price { .. })));
        let many: Vec<serde_json::Value> = (0..=PROVIDERS_MAX).map(|i| json!({ "name": format!("p{i}"), "kind": "connection", "hosts": ["a.test"], "placements": [{ "header": "x-api-key" }], "env": [format!("P{i}_KEY")] })).collect();
        assert!(matches!(parse(json!(many)), Err(CatalogError::TooMany(_))));
    }

    /// A note: any kind's, kept as written, up to `NOTE_MAX_CHARS`
    /// characters (not bytes); one over, a blank one, or one of two lines
    /// is refused at load.
    #[test]
    fn a_note_is_one_line_of_at_most_its_length() {
        let with = |note: &str| {
            let mut g = google();
            g["note"] = json!(note);
            parse(json!([g]))
        };
        let said = "Google is still reviewing Finite, so Google shows a warning that the app isn't verified when you connect.";
        assert_eq!(with(said).unwrap().get("google").unwrap().note.as_deref(), Some(said));
        assert_eq!(parse(json!([google()])).unwrap().get("google").unwrap().note, None, "no note, none");
        let longest = "é".repeat(NOTE_MAX_CHARS);
        assert!(with(&longest).is_ok(), "{NOTE_MAX_CHARS} characters, though more bytes");
        let over = with(&"a".repeat(NOTE_MAX_CHARS + 1));
        assert!(matches!(&over, Err(CatalogError::Note { provider, .. }) if provider == "google"), "{over:?}");
        assert_eq!(over.unwrap_err().to_string(), "google's note: 1 to 280 characters, not blank (it has 281)");
        for bad in ["", "   ", "one line\nand another", "a\u{7}bell"] {
            assert!(matches!(with(bad), Err(CatalogError::Note { .. })), "{bad:?}");
        }
        let mut key = router();
        key["note"] = json!("Your OpenRouter credit pays.");
        assert!(parse(json!([key])).is_ok(), "an own key's too");
    }

    /// A row's names for people (FIN-509): its title over its name's
    /// words, and a connection's scopes each by a name; a blank or over-long
    /// one, one of two lines, or scope names on another kind are refused at
    /// load, naming the row.
    #[test]
    fn a_row_names_itself_and_its_scopes_for_people() {
        let mut g = google();
        assert_eq!(parse(json!([g.clone()])).unwrap().get("google").unwrap().title(), "Google", "no title: its name's words");
        g["title"] = json!("Google Workspace");
        g["scope_names"] = json!({ "https://www.googleapis.com/auth/gmail.readonly": "Gmail (read)", "repo": "Repositories" });
        let c = parse(json!([g.clone()])).unwrap();
        let p = c.get("google").unwrap();
        assert_eq!((p.title().as_str(), p.scope_names.get("repo").map(String::as_str)), ("Google Workspace", Some("Repositories")));
        assert_eq!(serde_json::to_value(p).unwrap()["scope_names"]["repo"], "Repositories", "kept as written");
        for (field, bad) in [("title", json!("")), ("title", json!("a".repeat(TITLE_MAX_CHARS + 1))), ("title", json!("two\nlines")), ("scope_names", json!({ "repo": " " })), ("scope_names", json!({ "a scope": "Spaced" }))] {
            let mut row = google();
            row[field] = bad.clone();
            let refused = parse(json!([row]));
            assert!(matches!(&refused, Err(CatalogError::Names { provider, .. }) if provider == "google"), "{field} {bad}: {refused:?}");
        }
        let mut key = router();
        key["scope_names"] = json!({ "repo": "Repositories" });
        assert_eq!(parse(json!([key])).unwrap_err().to_string(), "openrouter's names: a own has no scopes to name: only a connection does");
    }

    /// Valid: an operator key's denied calls, read back as written, and a
    /// row without them written as before. Invalid: a malformed call, one
    /// on a row that is no operator key, and more than `DENY_MAX`.
    #[test]
    fn an_operator_key_names_the_calls_it_denies() {
        let key = |deny: serde_json::Value| parse(json!([{ "name": "perplexity", "kind": "operator", "hosts": ["api.perplexity.ai"], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": ["PERPLEXITY_API_KEY"], "deny": deny }]));
        let calls = ["* /generate_auth_token", "GET /v1/files", "* /*/team/**", "GET /api/*/browsers", "* /**", "GET /", "DELETE /v1/places:batch/x.json"];
        let c = key(json!(calls)).unwrap();
        let row = c.get("perplexity").unwrap();
        assert_eq!(row.deny.iter().map(Deny::to_string).collect::<Vec<_>>(), calls, "each as written");
        assert_eq!(serde_json::to_value(row).unwrap()["deny"], json!(calls), "and so in FRAGMENT_PROVIDERS");
        assert!(serde_json::to_value(parse(json!([google()])).unwrap().get("google").unwrap()).unwrap().get("deny").is_none(), "none, not written");
        assert!(key(json!([])).unwrap().get("perplexity").unwrap().deny.is_empty());
        for bad in ["GET", "/v1/files", "get /v1/files", "FETCH /v1/files", "GET v1/files", "GET  /v1/files", "GET /v1/files/", "GET /v1//files", "GET /v1/**/x", "GET /v1/f*", "GET /v1/./x", "GET /v1/../x", "GET /v1/%2F", "GET /v1/a;b", "GET /v1/a b", "* /***"] {
            assert!(matches!(key(json!([bad])), Err(CatalogError::Shape(_))), "{bad}");
        }
        assert!(matches!(key(json!([format!("GET /{}", "a".repeat(DENY_ENTRY_MAX_BYTES))])), Err(CatalogError::Shape(_))));
        assert!(key(json!(vec!["GET /a"; DENY_MAX])).is_ok());
        let over = key(json!(vec!["GET /a"; DENY_MAX + 1]));
        assert!(matches!(&over, Err(CatalogError::Deny { .. })) && over.unwrap_err().to_string() == "perplexity's deny: at most 32 calls, not 33");
        let mut g = google();
        g["deny"] = json!(["GET /gmail/v1/users"]);
        assert!(matches!(parse(json!([g])), Err(CatalogError::Deny { .. })), "a connection is its person's own");
        let mut own = router();
        own["deny"] = json!(["GET /api/v1/keys"]);
        assert!(matches!(parse(json!([own])), Err(CatalogError::Deny { .. })), "and an own key");
    }

    /// A denied call matches its method (a GET also HEAD) and its path
    /// case aside, a `*` segment any one, a last `**` the rest or none, a
    /// literal also with a `.` suffix; nothing else.
    #[test]
    fn a_denied_call_matches_its_method_and_path() {
        let deny = |text: &str| Deny::try_from(text.to_string()).unwrap();
        let path = |p: &str| p.split('/').filter(|s| !s.is_empty()).map(|s| s.as_bytes().to_vec()).collect::<Vec<_>>();
        let cases = [
            ("GET /v1/history", "GET", "/v1/history", true),
            ("GET /v1/history", "head", "/V1/HISTORY", true),
            ("GET /v1/history", "GET", "/v1/history.json", true),
            ("GET /v1/history", "POST", "/v1/history", false),
            ("GET /v1/history", "GET", "/v1/history/abc", false),
            ("GET /v1/history", "GET", "/v1/historyx", false),
            ("GET /v1/history", "GET", "/v1", false),
            ("* /*/team/**", "DELETE", "/v2/team", true),
            ("* /*/team/**", "GET", "/v1/team/activity/x", true),
            ("* /*/team/**", "GET", "/team", false),
            ("GET /api/*/browsers", "GET", "/api/v3/browsers", true),
            ("GET /api/*/browsers", "GET", "/api/v3/browsers/abc", false),
            ("HEAD /x", "GET", "/x", false),
            ("* /**", "PATCH", "/", true),
            ("GET /", "GET", "/", true),
            ("GET /", "GET", "/a", false),
        ];
        for (entry, method, p, denied) in cases {
            assert_eq!(deny(entry).matches(method, &path(p)), denied, "{entry} on {method} {p}");
        }
    }

    fn org() -> serde_json::Value {
        json!({
            "name": "salesforce", "kind": "connection", "hosts": ["login.salesforce.com"],
            "account_host": { "metadata": "instance_url", "under": "my.salesforce.com" },
            "placements": [{ "header": "authorization", "format": "Bearer {}" }],
            "env": ["SALESFORCE_ACCESS_TOKEN"],
        })
    }

    /// An account's own host: a connection may name the suffix its
    /// accounts' hosts are under and the Pipes metadata field naming each
    /// one's. It takes its named hosts as before, a host under the suffix
    /// only as an account's (`Takes::Account`, which the computer holds to
    /// the account's own), and nothing beside the suffix; the egress
    /// catches the suffix's glob. A row without it reads and writes as
    /// before.
    #[test]
    fn an_account_host_is_a_connections_under_its_suffix() {
        let c = parse(json!([google(), org()])).unwrap();
        let p = c.get("salesforce").unwrap();
        let a = p.account_host.as_ref().unwrap();
        assert_eq!(p.takes("login.salesforce.com"), Some(Takes::Named));
        for host in ["acme.my.salesforce.com", "acme--uat.sandbox.my.salesforce.com", "x.develop.my.salesforce.com"] {
            assert_eq!(p.takes(host), Some(Takes::Account(a)), "{host}");
        }
        for host in ["my.salesforce.com", "evilmy.salesforce.com", "acme.my.salesforce.com.evil.test", "acme.my.salesforce.co", "ACME.my.salesforce.com", ".my.salesforce.com", "acme..my.salesforce.com", "acme.my.site.com", "login.salesforce.com.evil.test", ""] {
            assert_eq!(p.takes(host), None, "{host:?}");
        }
        assert_eq!(c.get("google").unwrap().takes("acme.my.salesforce.com"), None, "another row's suffix is not google's");
        assert_eq!(c.get("google").unwrap().takes("www.googleapis.com"), Some(Takes::Named));
        assert_eq!(c.intercepts(), vec!["*.my.salesforce.com", "gmail.googleapis.com", "login.salesforce.com", "www.googleapis.com"]);
        assert_eq!(c.hosts(), vec!["gmail.googleapis.com", "login.salesforce.com", "www.googleapis.com"], "a named host is never a glob");
        assert_eq!(Catalog::parse(&serde_json::to_string(c.providers()).unwrap()).unwrap(), c, "the wire form reads back");
        assert!(!serde_json::to_string(c.get("google").unwrap()).unwrap().contains("account_host"), "a row without it writes as before");
        let with = |f: &dyn Fn(&mut serde_json::Value)| {
            let mut o = org();
            f(&mut o);
            parse(json!([o]))
        };
        assert!(matches!(with(&|o| o["kind"] = json!("own")), Err(CatalogError::AccountHost { .. })), "a connection's alone");
        for under in [json!("com"), json!("*.my.salesforce.com"), json!("My.Salesforce.com"), json!("")] {
            assert!(matches!(with(&|o| o["account_host"]["under"] = under.clone()), Err(CatalogError::AccountHost { .. })), "{under}");
        }
        for field in [json!(""), json!("instance url"), json!("Instance_URL"), json!("x".repeat(65))] {
            assert!(matches!(with(&|o| o["account_host"]["metadata"] = field.clone()), Err(CatalogError::AccountHost { .. })), "{field}");
        }
        assert!(matches!(with(&|o| o["account_host"]["more"] = json!(1)), Err(CatalogError::Shape(_))));
        assert!(matches!(with(&|o| o["hosts"] = json!(["login.salesforce.com", "acme.my.salesforce.com"])), Err(CatalogError::AccountHost { .. })), "a named host under the suffix would skip its account's check");
        assert!(matches!(with(&|o| o["accounts_max"] = json!(2)), Err(CatalogError::AccountHost { .. }) | Err(CatalogError::Accounts { .. })), "one account: a reconnect of one of several can't carry metadata");
        assert!(matches!(with(&|o| o["account_host"]["under"] = json!(7)), Err(CatalogError::Shape(_))));
    }

    /// The host an account's Pipes metadata names: its field's https URL's
    /// host, under the suffix; never another scheme, a port, a user, or a
    /// host beside the suffix.
    #[test]
    fn an_accounts_host_is_its_metadatas_https_host_under_the_suffix() {
        let a = AccountHost { metadata: "instance_url".into(), under: "my.salesforce.com".into() };
        let of = |v: serde_json::Value| a.of_metadata(&json!({ "instance_url": v }));
        assert_eq!(of(json!("https://acme.my.salesforce.com")).as_deref(), Some("acme.my.salesforce.com"));
        assert_eq!(of(json!("https://acme.my.salesforce.com/")).as_deref(), Some("acme.my.salesforce.com"), "a trailing slash");
        assert_eq!(of(json!("https://ACME.my.salesforce.com:443/")).as_deref(), Some("acme.my.salesforce.com"), "as a URL reads it");
        for bad in [json!("http://acme.my.salesforce.com"), json!("https://acme.my.salesforce.com:8443"), json!("https://u:p@acme.my.salesforce.com"), json!("https://evil.test"), json!("https://my.salesforce.com"), json!("https://acme.my.salesforce.com.evil.test"), json!("acme.my.salesforce.com"), json!(""), json!(7), json!(null)] {
            assert_eq!(of(bad.clone()), None, "{bad}");
        }
        assert_eq!(a.of_metadata(&json!({})), None);
        assert_eq!(a.of_metadata(&json!(null)), None);
    }

    /// A connection's authorization names what each access asks for, read
    /// only and read and write: a person picks one as they connect. A row
    /// naming one list of scopes for both is refused (no access to pick).
    #[test]
    fn a_connections_authorization_names_its_read_and_its_write_access() {
        let oauth = |access: serde_json::Value| {
            let mut g = google();
            g["connection_oauth"] = json!({ "authorize": "https://accounts.example/authorize", "exchange": "https://accounts.example/token", "client_id": "client", "access": access });
            parse(json!([g]))
        };
        let c = oauth(json!({ "read": { "scopes": ["mail.read"] }, "write": { "scopes": ["mail.read", "mail.send"] } })).unwrap();
        let o = c.get("google").unwrap().connection_oauth.as_ref().unwrap();
        assert_eq!((o.access.of(ConnectionAccess::Read).unwrap().scopes.as_slice(), o.access.of(ConnectionAccess::Write).unwrap().scopes.as_slice()), (&["mail.read".to_string()][..], &["mail.read".to_string(), "mail.send".to_string()][..]));
        assert_eq!(o.access.offered(), [ConnectionAccess::Read, ConnectionAccess::Write]);
        // a provider with no read-only scope: read and write alone
        let one = oauth(json!({ "write": { "scopes": ["api", "refresh_token"] } })).unwrap();
        let o = one.get("google").unwrap().connection_oauth.as_ref().unwrap();
        assert_eq!((o.access.of(ConnectionAccess::Read), o.access.offered()), (None, vec![ConnectionAccess::Write]));
        assert_eq!(Catalog::parse(&serde_json::to_string(one.providers()).unwrap()).unwrap(), one, "it reads back, naming no read");
        // a connection that only reads: read only alone
        let read_only = oauth(json!({ "read": { "scopes": ["mail.read"] } })).unwrap();
        let o = read_only.get("google").unwrap().connection_oauth.as_ref().unwrap();
        assert_eq!((o.access.of(ConnectionAccess::Write), o.access.offered()), (None, vec![ConnectionAccess::Read]));
        assert_eq!(Catalog::parse(&serde_json::to_string(read_only.providers()).unwrap()).unwrap(), read_only, "it reads back, naming no write");
        assert_eq!(Catalog::parse(&serde_json::to_string(c.providers()).unwrap()).unwrap(), c, "the wire form reads back");
        for bad in [json!({}), json!({ "read": { "scopes": ["mail.read"] }, "write": { "scopes": ["mail.read"] } }), json!({ "read": { "scopes": [] }, "write": { "scopes": ["mail.send"] } }), json!({ "read": { "scopes": ["mail.read"] }, "write": { "scopes": ["mail.send"] }, "admin": { "scopes": ["all"] } }), json!({ "read": { "scopes": ["mail.read"], "extra": 1 }, "write": { "scopes": ["mail.send"] } })] {
            assert!(matches!(oauth(bad.clone()), Err(CatalogError::OAuth { .. }) | Err(CatalogError::Shape(_))), "{bad}");
        }
        let mut g = google();
        g["connection_oauth"] = json!({ "authorize": "https://accounts.example/authorize", "exchange": "https://accounts.example/token", "client_id": "client", "scopes": ["mail.read"] });
        assert!(matches!(parse(json!([g])), Err(CatalogError::Shape(_))), "one list of scopes for both is a row of before: refused, never read as either");
    }

    /// A person's Vault secret (an own key) may share a connection's name,
    /// each placeholder naming its kind's row; a key's name is the
    /// catalog's alone.
    #[test]
    fn a_vault_secret_may_share_a_connections_name_and_never_a_keys() {
        let c = parse(json!([google(), { "name": "perplexity", "kind": "operator", "hosts": ["api.perplexity.ai"], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": ["PERPLEXITY_API_KEY"] }])).unwrap();
        let bearer = Placement::Header { name: "authorization".into(), format: "Bearer {}".into() };
        let with = c.with(vec![crate::vault::row("google", vec!["api.vault.test".into()], bearer.clone())]);
        assert_eq!(with.named("google", true).map(|p| p.hosts.clone()), Some(vec!["gmail.googleapis.com".to_string(), "www.googleapis.com".to_string()]), "the connection's");
        assert_eq!(with.named("google", false).map(|p| p.hosts.clone()), Some(vec!["api.vault.test".to_string()]), "the Vault's");
        assert_eq!((c.named("google", false), c.named("perplexity", true)), (None, None), "no row of the other kind");
        assert_eq!(c.named("perplexity", false).map(|p| p.kind), Some(Kind::Operator));
        let key = crate::vault::row("perplexity", vec!["api.vault.test".into()], bearer);
        assert!(std::panic::catch_unwind(|| c.with(vec![key])).is_err(), "a key's name is never a Vault's");
    }

    /// How a connection's OAuth client authenticates (`client_auth`): a
    /// connection with `connection_oauth` may say HTTP Basic; absent it is
    /// the body, and the row writes as before the field was. No other row
    /// has a client to say it of.
    #[test]
    fn a_connections_client_may_authenticate_with_http_basic() {
        let oauth = json!({ "authorize": "https://accounts.example/authorize", "exchange": "https://accounts.example/token", "client_id": "client", "access": { "write": { "scopes": ["mail.read"] } } });
        let with = |auth: Option<serde_json::Value>, oauth: Option<&serde_json::Value>| {
            let mut g = google();
            if let Some(auth) = auth {
                g["client_auth"] = auth;
            }
            if let Some(o) = oauth {
                g["connection_oauth"] = o.clone();
            }
            parse(json!([g]))
        };
        let c = with(None, Some(&oauth)).unwrap();
        assert_eq!(c.get("google").unwrap().client_auth, ClientAuth::Post, "absent is the body");
        assert!(!serde_json::to_string(c.get("google").unwrap()).unwrap().contains("client_auth"), "a row without it writes as before");
        assert_eq!(with(Some(json!("post")), Some(&oauth)).unwrap(), c, "named, the body is as absent");
        let basic = with(Some(json!("basic")), Some(&oauth)).unwrap();
        assert_eq!(basic.get("google").unwrap().client_auth, ClientAuth::Basic);
        assert!(serde_json::to_string(basic.get("google").unwrap()).unwrap().contains(r#""client_auth":"basic""#), "and reaches the cell as its row says it");
        for bad in [json!("digest"), json!("Basic"), json!(""), json!(null), json!(true)] {
            assert!(matches!(with(Some(bad.clone()), Some(&oauth)), Err(CatalogError::Shape(_))), "{bad}");
        }
        assert!(matches!(with(Some(json!("basic")), None), Err(CatalogError::ClientAuth { .. })), "a connection with no browser-bound connect has no client");
        assert!(with(Some(json!("post")), None).is_ok(), "the body is every row's, said or not");
        let mut key = json!({ "name": "perplexity", "kind": "operator", "hosts": ["api.perplexity.ai"], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": ["PERPLEXITY_API_KEY"] });
        key["client_auth"] = json!("basic");
        assert!(matches!(parse(json!([key])), Err(CatalogError::ClientAuth { .. })), "nor has an operator's key");
    }

    /// Several accounts: a connection whose callback imports them (its
    /// `connection_oauth`) may name 1 to Pipes' 25; absent, it is 1, and the
    /// row hashes and reads back as before the field was.
    #[test]
    fn several_accounts_are_a_browser_bound_connections_up_to_pipes_limit() {
        let oauth = json!({ "authorize": "https://accounts.example/authorize", "exchange": "https://accounts.example/token", "client_id": "client", "access": { "read": { "scopes": ["mail.read"] }, "write": { "scopes": ["mail.modify"] } } });
        let with = |accounts: serde_json::Value, oauth: Option<&serde_json::Value>| {
            let mut g = google();
            g["accounts_max"] = accounts;
            if let Some(o) = oauth {
                g["connection_oauth"] = o.clone();
            }
            parse(json!([g]))
        };
        for n in [1, 2, 25] {
            let c = with(json!(n), Some(&oauth)).unwrap();
            let p = c.get("google").unwrap();
            assert_eq!((p.accounts_max(), p.several()), (n, n > 1), "{n}");
            assert_eq!(Catalog::parse(&serde_json::to_string(c.providers()).unwrap()).unwrap(), c, "the wire form reads back");
        }
        let plain = parse(json!([google()])).unwrap();
        let p = plain.get("google").unwrap();
        assert_eq!((p.accounts_max(), p.several()), (1, false), "absent is one account");
        assert!(!serde_json::to_string(p).unwrap().contains("accounts_max"), "a row without it writes as before");
        for n in [json!(0), json!(26), json!(-1), json!("2"), json!(2.5)] {
            let r = with(n.clone(), Some(&oauth));
            assert!(matches!(r, Err(CatalogError::Accounts { .. }) | Err(CatalogError::Shape(_))), "{n}: {r:?}");
        }
        assert!(matches!(with(json!(2), None), Err(CatalogError::Accounts { .. })), "a connection Pipes' own page connects has no callback to import several");
        let mut key = router();
        key["accounts_max"] = json!(2);
        assert!(matches!(parse(json!([key])), Err(CatalogError::Accounts { .. })), "an own key is one key");
    }

    /// An own key connected through its provider's sign-in, with models: OpenRouter's row.
    pub(crate) fn router() -> serde_json::Value {
        json!({
            "name": "openrouter", "kind": "own", "hosts": ["openrouter.ai"],
            "placements": [{ "header": "authorization", "format": "Bearer {}" }],
            "env": ["OPENROUTER_API_KEY"],
            "oauth": { "authorize": "https://openrouter.ai/auth", "exchange": "https://openrouter.ai/api/v1/auth/keys", "manage": "https://openrouter.ai/settings/keys" },
            "models": { "base_url": "https://openrouter.ai/api/v1", "offer": [{ "id": "anthropic/claude-sonnet-5.5", "name": "Claude Sonnet 5.5" }, { "id": "z-ai/glm-5.3", "name": "GLM-5.3" }] },
        })
    }

    /// Valid: an own key's sign-in and models, read back as written; a
    /// local fleet's fake may be signed in to over loopback http.
    #[test]
    fn an_own_key_signed_in_to_with_models() {
        let c = parse(json!([router()])).unwrap();
        let p = c.get("openrouter").unwrap();
        assert_eq!(p.oauth.as_ref().unwrap().exchange, "https://openrouter.ai/api/v1/auth/keys");
        assert_eq!(p.models.as_ref().unwrap().offer[0], OfferedModel { id: "anthropic/claude-sonnet-5.5".into(), name: "Claude Sonnet 5.5".into() });
        assert_eq!(Catalog::parse(&serde_json::to_string(c.providers()).unwrap()).unwrap(), c, "the wire form reads back");
        let mut local = router();
        local["oauth"]["authorize"] = json!("http://127.0.0.1:4810/auth");
        local["oauth"]["exchange"] = json!("http://localhost:4810/api/v1/auth/keys");
        assert!(parse(json!([local])).is_ok(), "a local fleet's fake");
        assert_eq!(row_url("https://openrouter.ai/auth", false).unwrap(), "openrouter.ai");
    }

    /// Invalid: a sign-in or models on a row that is no own key, a URL that
    /// is not https (or loopback where it may be), a base URL off its hosts,
    /// and an offer that is empty, too long, or names a model badly or twice.
    #[test]
    fn a_sign_in_or_models_that_break_a_rule_are_refused() {
        let with = |f: &dyn Fn(&mut serde_json::Value)| {
            let mut r = router();
            f(&mut r);
            parse(json!([r]))
        };
        assert!(matches!(with(&|r| r["kind"] = json!("connection")), Err(CatalogError::OAuth { .. })));
        assert!(matches!(with(&|r| { r["kind"] = json!("connection"); r.as_object_mut().unwrap().remove("oauth"); }), Err(CatalogError::Models { .. })));
        for bad in ["http://openrouter.ai/auth", "https://openrouter.ai:8443/auth", "https://user@openrouter.ai/auth", "https://openrouter.ai/auth#x", "ftp://openrouter.ai/auth", "http://10.0.0.1:80/auth", "http://127.0.0.1/auth", "not a url"] {
            assert!(matches!(with(&|r| r["oauth"]["authorize"] = json!(bad)), Err(CatalogError::OAuth { .. })), "{bad}");
        }
        assert!(matches!(with(&|r| r["oauth"]["manage"] = json!("http://127.0.0.1:4810/keys")), Err(CatalogError::OAuth { .. })), "a page for people is https");
        assert!(matches!(with(&|r| r["oauth"]["extra"] = json!(1)), Err(CatalogError::Shape(_))));
        assert!(matches!(with(&|r| r["oauth"]["authorize"] = json!(format!("https://openrouter.ai/{}", "a".repeat(URL_MAX_BYTES)))), Err(CatalogError::OAuth { .. })));
        for bad in ["https://api.openrouter.ai/v1", "https://openrouter.ai/api/v1/", "https://openrouter.ai/api/v1?x=1", "http://127.0.0.1:4810/v1"] {
            assert!(matches!(with(&|r| r["models"]["base_url"] = json!(bad)), Err(CatalogError::Models { .. })), "{bad}");
        }
        assert!(matches!(with(&|r| r["models"]["offer"] = json!([])), Err(CatalogError::Models { .. })));
        let many: Vec<serde_json::Value> = (0..=MODELS_OFFERED_MAX).map(|i| json!({ "id": format!("m/{i}"), "name": format!("M{i}") })).collect();
        assert!(matches!(with(&|r| r["models"]["offer"] = json!(many)), Err(CatalogError::Models { .. })));
        for bad in [json!({ "id": "a b", "name": "A" }), json!({ "id": "", "name": "A" }), json!({ "id": "a", "name": "" }), json!({ "id": "a", "name": "tab\there" }), json!({ "id": "x".repeat(MODEL_ID_MAX_BYTES + 1), "name": "X" })] {
            assert!(matches!(with(&|r| r["models"]["offer"] = json!([bad.clone()])), Err(CatalogError::Models { .. })), "{bad}");
        }
        assert!(matches!(with(&|r| r["models"]["offer"] = json!([{ "id": "a", "name": "A" }, { "id": "a", "name": "B" }])), Err(CatalogError::Models { .. })), "named twice");
        assert!(valid_model_id("anthropic/claude-sonnet-5.5") && valid_model_id("deepseek/deepseek-v4.1-flash:floor") && !valid_model_id("a\"b"));
    }

    /// Valid: an own key with models, set, runs an agent's own model, unless
    /// the agent is narrowed from it. Invalid: not set, an own key with no
    /// models, a connection, or a provider the catalog lacks is none.
    #[test]
    fn the_providers_whose_models_an_agent_may_run() {
        let voice = json!({ "name": "elevenlabs", "kind": "own", "hosts": ["api.elevenlabs.io"], "placements": [{ "header": "xi-api-key" }], "env": ["ELEVENLABS_API_KEY"] });
        let c = parse(json!([google(), voice, router()])).unwrap();
        let every: Vec<String> = ["google", "elevenlabs", "openrouter", "nonesuch"].map(String::from).into();
        assert_eq!(c.model_providers(&every, None), vec!["openrouter"], "an own key with models, set, the agent narrowed from nothing");
        assert_eq!(c.model_providers(&every, Some(&["openrouter".into()])), vec!["openrouter"], "narrowed to it");
        assert!(c.model_providers(&every, Some(&["elevenlabs".into(), "google".into()])).is_empty(), "narrowed from it");
        assert!(c.model_providers(&every, Some(&[])).is_empty(), "narrowed from every one");
        assert!(c.model_providers(&["elevenlabs".into(), "google".into()], None).is_empty(), "its key not set");
        assert!(Catalog::default().model_providers(&every, None).is_empty(), "a catalog with no providers");
    }

    #[test]
    fn names_and_hosts() {
        for ok in ["github", "google-calendar", "x1"] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in ["", "GitHub", "a_b", "-a", "a-", &"a".repeat(33)] {
            assert!(!valid_name(bad), "{bad}");
        }
        for ok in ["api.github.com", "api.github.test", "a-b.example"] {
            assert!(valid_host(ok), "{ok}");
        }
        for bad in ["localhost", "API.github.com", "*.github.com", "api.github.com:443", "a..b", "-a.b"] {
            assert!(!valid_host(bad), "{bad}");
        }
    }

    /// FIN-616: an operator row takes the price book's charges for its
    /// name, each parsed and in bounds (a deploy never refuses the book's
    /// own), and the book prices each charge's name once, beside its key's
    /// own price and parts; a row's own charges replace its name's.
    #[test]
    fn an_operator_row_takes_its_names_charges() {
        for (name, defaults) in crate::price::DEFAULT_CHARGES {
            let charges = default_charges(name);
            assert_eq!(charges.len(), defaults.len(), "{name}");
            for c in &charges {
                assert_eq!(check_charge(c), Ok(()), "{name}: {c:?}");
            }
        }
        let row = |name: &str, extra: serde_json::Value| {
            let mut row = json!({ "name": name, "kind": "operator", "hosts": [format!("api.{name}.test")], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": [format!("{}_KEY", name.to_uppercase().replace('-', "_"))] });
            row.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            row
        };
        let c = parse(json!([row("xai", json!({})), row("elevenlabs", json!({})), row("firecrawl", json!({}))])).unwrap();
        assert_eq!(c.get("xai").unwrap().charges, default_charges("xai"));
        assert_eq!(c.get("xai").unwrap().charges[0].priced_as("xai"), "xai:tick");
        let priced: Vec<String> = c.key_prices().iter().map(|k| k.key.clone()).collect();
        let once = |key: &str| priced.iter().filter(|k| *k == key).count() == 1;
        assert!(["xai", "xai:tick", "xai:image", "elevenlabs", "elevenlabs:character", "elevenlabs:music", "elevenlabs:speech", "firecrawl", "firecrawl:credit"].iter().all(|k| once(k)), "each name priced once: {priced:?}");
        let tick = c.key_prices().into_iter().find(|k| k.key == "xai:tick").unwrap();
        assert_eq!((tick.micros, tick.per), (1, 10_000), "a tick is 10^-10 dollars");
        let mut book = crate::price::PriceBook::defaults();
        book.keys = c.key_prices();
        assert_eq!(book.validate(), Ok(()), "the book prices every charge");

        // a row's own charges are its, not its name's
        let own = json!({ "charges": [{ "calls": ["GET /v1/**"], "header": "x-units", "unit": "unit", "price": { "micros": 7, "per": 1 } }] });
        let c = parse(json!([row("xai", own)])).unwrap();
        assert_eq!(c.get("xai").unwrap().charges.len(), 1);
        assert_eq!(c.get("xai").unwrap().charges[0].header.as_deref(), Some("x-units"));
        assert!(c.key_prices().iter().any(|k| k.key == "xai:unit" && k.micros == 7));
        assert!(!c.key_prices().iter().any(|k| k.key == "xai:tick"), "its name's charges are replaced");
        // as a deployment names them: defaults left out, filled in again by the cell's parse
        let defaulted = parse(json!([row("xai", json!({})), row("elevenlabs", json!({})), row("firecrawl", json!({}))])).unwrap();
        let configured = defaulted.as_configured();
        assert!(configured.iter().all(|p| p.charges.is_empty()), "the book's own are left out");
        assert_eq!(Catalog::parse(&serde_json::to_string(&configured).unwrap()).unwrap(), defaulted);
        let mine = parse(json!([row("xai", json!({ "charges": [{ "calls": ["GET /v1/**"], "header": "x-units", "unit": "unit", "price": { "micros": 7, "per": 1 } }] }))])).unwrap();
        assert_eq!(mine.as_configured()[0].charges.len(), 1, "a row's own are kept");
        // a vendor the book has no charges for has none
        let places = parse(json!([row("perplexity", json!({})), row("google-places", json!({}))])).unwrap();
        assert_eq!(places.get("google-places").unwrap().charges, vec![]);
        // Google Places, kept free, at most its calls an hour; a row's own wins
        assert_eq!((places.get("google-places").unwrap().calls_an_hour, places.get("perplexity").unwrap().calls_an_hour), (Some(120), None));
        assert_eq!(parse(json!([row("google-places", json!({ "calls_an_hour": 4 }))])).unwrap().get("google-places").unwrap().calls_an_hour, Some(4));
        for bad in [json!(0), json!(CALLS_AN_HOUR_MAX + 1)] {
            assert!(matches!(parse(json!([row("google-places", json!({ "calls_an_hour": bad }))])), Err(CatalogError::Charges { .. })), "{bad}");
        }
    }

    /// Invalid: charges on a row that is no operator key, too many, or one
    /// malformed, each refused naming its row.
    #[test]
    fn a_malformed_charge_is_refused() {
        let charge = |extra: serde_json::Value| {
            let mut c = json!({ "calls": ["POST /v1/**"], "unit": "call", "price": { "micros": 1, "per": 1 } });
            c.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            c
        };
        let row = |kind: &str, charges: serde_json::Value| json!([{ "name": "vend", "kind": kind, "hosts": ["api.vend.test"], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": ["VEND_KEY"], "price": { "micros": 1, "per": 1 }, "charges": charges }]);
        assert!(parse(row("operator", json!([charge(json!({ "json": "/usage/cost", "unit": "usd" }))]))).is_ok());
        assert!(parse(row("operator", json!([charge(json!({}))]))).is_ok(), "a call's own price");
        let refused = |charges: serde_json::Value| matches!(parse(row("operator", charges)), Err(CatalogError::Charges { provider, .. }) if provider == "vend");
        for bad in [
            json!([charge(json!({ "header": "X-Units" }))]),
            json!([charge(json!({ "header": "x-units", "json": "/a" }))]),
            json!([charge(json!({ "json": "usage/cost" }))]),
            json!([charge(json!({ "json": "/a/b/c/d/e/f/g/h/i" }))]),
            json!([charge(json!({ "unit": "Credits" }))]),
            json!([charge(json!({ "unit": "" }))]),
            json!([charge(json!({ "calls": [] }))]),
            json!([charge(json!({ "price": { "micros": 0, "per": 1 } }))]),
            json!(vec![charge(json!({})); CHARGES_MAX + 1]),
        ] {
            assert!(refused(bad.clone()), "{bad}");
        }
        assert!(matches!(parse(row("own", json!([charge(json!({}))]))), Err(CatalogError::Charges { .. }) | Err(CatalogError::Price { .. })), "only an operator key is charged");
        // a name priced twice is refused at two prices, never priced as whichever came first
        let twice = |a: i64, b: i64| json!([charge(json!({ "unit": "unit", "price": { "micros": a, "per": 1 } })), charge(json!({ "header": "x-units", "unit": "unit", "price": { "micros": b, "per": 1 } }))]);
        assert!(parse(row("operator", twice(5, 5))).is_ok(), "two places to read one unit, at one price");
        let thousand = json!([charge(json!({ "unit": "unit", "price": { "micros": 5_000, "per": 1 } })), charge(json!({ "header": "x-units", "unit": "unit", "price": { "micros": 5_000_000, "per": 1_000 } }))]);
        assert!(parse(row("operator", thousand)).is_ok(), "one rate, however written");
        assert!(refused(twice(5, 6)), "one unit at two prices");
        let speech = json!([{ "name": "elevenlabs", "kind": "operator", "hosts": ["api.elevenlabs.io"], "placements": [{ "header": "xi-api-key" }], "env": ["ELEVENLABS_API_KEY"],
            "charges": [{ "calls": ["GET /v1/example"], "unit": "speech", "price": { "micros": 100_000, "per": 1 } }] }]);
        assert!(matches!(parse(speech), Err(CatalogError::Charges { provider, .. }) if provider == "elevenlabs"), "a charge's unit never takes a part's name at another price");
        assert!(matches!(parse(row("operator", json!([charge(json!({ "calls": ["FETCH /x"] }))]))), Err(CatalogError::Shape(_))), "a call is one a deny could name");
    }

    /// Goal: a catalog longer than a Workers variable holds is written in
    /// parts, each within it and every row whole in one, and reads back as
    /// the catalog it was; one that fits is the one list it always was.
    /// Invalid: a row longer alone than a part holds, named; and a row in
    /// two parts, which are one catalog.
    #[test]
    fn a_catalog_is_written_in_parts_each_within_a_variable() {
        let rows: Vec<serde_json::Value> = (0..12)
            .map(|i| json!({ "name": format!("own-{i}"), "kind": "own", "hosts": [format!("api.own-{i}.test")], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": [format!("OWN_{i}_KEY")] }))
            .collect();
        let c = parse(json!(rows)).unwrap();
        let whole = serde_json::to_string(&c.as_configured()).unwrap();
        assert_eq!(c.parts(whole.len()).unwrap(), vec![whole.clone()], "one that fits is one list, as it was");
        assert_eq!(Catalog::parse(&whole).unwrap(), c);
        let max = whole.len() / 3;
        let parts = c.parts(max).unwrap();
        assert!(parts.len() > 3 && parts.iter().all(|p| p.len() <= max), "{} parts of at most {max} bytes", parts.len());
        for p in &parts {
            assert!(!serde_json::from_str::<Vec<Provider>>(p).unwrap().is_empty(), "each a list of whole rows: {p}");
        }
        assert_eq!(Catalog::parse_parts(parts.iter().map(String::as_str)).unwrap(), c, "read back whole, in order");
        assert!(Catalog::default().parts(max).unwrap().is_empty() && Catalog::parse_parts([]).unwrap().is_empty(), "none for none");
        // a part holds `[row]` at least: the longest row alone, or refused
        let longest = c.as_configured().iter().map(|p| serde_json::to_string(p).unwrap().len()).max().unwrap();
        assert_eq!(c.parts(longest + 2).unwrap().len(), 12, "one row a part");
        let refused = c.parts(longest + 1).unwrap_err();
        assert!(matches!(&refused, CatalogError::TooLong { provider, bytes, max } if provider == "own-10" && *bytes == longest + 2 && *max == longest + 1), "{refused}");
        assert!(matches!(Catalog::parse_parts([parts[0].as_str(), parts[0].as_str()]), Err(CatalogError::Duplicate(_))), "a row in two parts is named twice");
        assert!(matches!(Catalog::parse_parts([parts[0].as_str(), "{}"]), Err(CatalogError::Shape(_))), "each part is a list");
        assert_eq!((part_var(1), part_var(2), part_var(12)), ("FRAGMENT_PROVIDERS".to_string(), "FRAGMENT_PROVIDERS_2".to_string(), "FRAGMENT_PROVIDERS_12".to_string()));
    }
}
