//! The computer's swap (decisions 22 and 37; Paul, 2026-10-04;
//! docs/computers.md): a guest finds each credential its agent may use as
//! a placeholder in a standard environment variable
//! (`PERPLEXITY_API_KEY=fck_perplexity_<tag>`), so any SDK or CLI sends it
//! where its provider takes a credential, unmodified, with no header of
//! ours. The intercept swaps in the real credential when the request goes
//! to one of that provider's own hosts, in a place its catalog row names
//! (`catalog::Placement`).
//!
//! - `fcx_<provider>_<tag>`: a connection (WorkOS Pipes, as the person);
//! - `fck_<provider>_<tag>`: a key (the operator's, or the person's own).
//!
//! `<tag>` is a keyed MAC of (computer, agent fragment, provider) under a
//! key only the platform holds (`TagKey`, derived from its host secret).
//! So a placeholder names its agent, and no one can make one: the
//! intercept reads the agent from it, among the agents that run on that
//! computer now (an agent removed has no tags that verify), and a guest
//! that leaks one leaks nothing usable from anywhere but that computer.

use std::collections::BTreeMap;

use base64::Engine;
use fragment_proto::ErrorCode;
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::Sha256;

use crate::catalog::{Catalog, Half, Kind, Placement, Provider};

/// A connection's placeholder begins so, a key's so.
pub const CONNECTION_PREFIX: &str = "fcx_";
pub const KEY_PREFIX: &str = "fck_";
/// A tag is this many bytes of its MAC, as lower-case hex.
pub const TAG_BYTES: usize = 16;
pub const TAG_HEX: usize = 2 * TAG_BYTES;
/// The most placeholders one request carries.
pub const PLACEHOLDERS_MAX: usize = 4;
/// What the tag key is derived from the host secret with.
const TAG_SALT: &[u8] = b"fragment credential tags";
const TAG_INFO: &[u8] = b"v1";

/// The key tags are made with: HKDF-SHA256 of a host secret under a label
/// of its own, so it is never stored, never provisioned apart, and rotates
/// with the host secret.
#[derive(Clone)]
pub struct TagKey([u8; 32]);

impl std::fmt::Debug for TagKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TagKey(…)")
    }
}

impl TagKey {
    pub fn derive(host_secret: &str) -> TagKey {
        assert!(host_secret.len() >= crate::seal::HOST_SECRET_MIN_BYTES, "a host secret is checked before tags are made with it");
        let mut key = [0u8; 32];
        Hkdf::<Sha256>::new(Some(TAG_SALT), host_secret.as_bytes()).expand(TAG_INFO, &mut key).expect("32 bytes is a valid HKDF-SHA256 length");
        TagKey(key)
    }

    fn mac(&self, computer: &str, agent: &str, provider: &str) -> Hmac<Sha256> {
        // NUL-separated: no name holds one, so no two triples MAC alike
        assert!(![computer, agent, provider].iter().any(|s| s.is_empty() || s.contains('\0')), "a tag names a computer, an agent and a provider");
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.0).expect("HMAC takes a key of any length");
        for part in [computer, agent, provider] {
            mac.update(part.as_bytes());
            mac.update(b"\0");
        }
        mac
    }

    fn mac_account(&self, computer: &str, agent: &str, provider: &str, account: &str) -> Hmac<Sha256> {
        // 4 NUL-separated non-empty parts: domain-separated from the 3-part MAC above.
        assert!(![computer, agent, provider, account].iter().any(|s| s.is_empty() || s.contains('\0')), "an account tag names a computer, an agent, a provider and an account");
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.0).expect("HMAC takes a key of any length");
        for part in [computer, agent, provider, account] {
            mac.update(part.as_bytes());
            mac.update(b"\0");
        }
        mac
    }

    /// The tag of `agent` on `computer` for `provider`.
    pub fn tag(&self, computer: &str, agent: &str, provider: &str) -> String {
        hex::encode(&self.mac(computer, agent, provider).finalize().into_bytes()[..TAG_BYTES])
    }

    /// The tag of `agent` on `computer` for a specific connected `account` at `provider`.
    pub fn account_tag(&self, computer: &str, agent: &str, provider: &str, account: &str) -> String {
        hex::encode(&self.mac_account(computer, agent, provider, account).finalize().into_bytes()[..TAG_BYTES])
    }

    /// Whether `tag` is that one (in constant time).
    pub fn verifies(&self, computer: &str, agent: &str, provider: &str, tag: &str) -> bool {
        let Ok(bytes) = hex::decode(tag) else { return false };
        bytes.len() == TAG_BYTES && self.mac(computer, agent, provider).verify_truncated_left(&bytes).is_ok()
    }

    /// Whether `tag` is `agent`'s tag for `account` at `provider` (in constant time).
    pub fn verifies_account(&self, computer: &str, agent: &str, provider: &str, account: &str, tag: &str) -> bool {
        let Ok(bytes) = hex::decode(tag) else { return false };
        bytes.len() == TAG_BYTES && self.mac_account(computer, agent, provider, account).verify_truncated_left(&bytes).is_ok()
    }
}

/// The agent among `agents` (those on `computer` now) whose tag for
/// `provider` this is, under any of `keys` (the current host secret's,
/// then the previous one's while a rotation is under way).
pub fn agent_of<'a>(keys: &[TagKey], computer: &str, agents: &'a [String], provider: &str, tag: &str) -> Option<&'a str> {
    assert!(!keys.is_empty(), "a tag is verified under at least one key");
    agents.iter().find(|a| keys.iter().any(|k| k.verifies(computer, a, provider, tag))).map(String::as_str)
}

/// The agent (and optional specific account id) whose tag for `provider`
/// this is: first checks the 3-part `(computer, agent, provider)` tag
/// (`None` account, for single-account providers and older guests), then
/// checks 4-part `(computer, agent, provider, account)` tags across
/// `accounts` (for multi-account connections).
pub fn target_of<'a, 'b>(keys: &[TagKey], computer: &str, agents: &'a [String], provider: &str, accounts: &'b [String], tag: &str) -> Option<(&'a str, Option<&'b str>)> {
    if let Some(agent) = agent_of(keys, computer, agents, provider, tag) {
        return Some((agent, None));
    }
    for agent in agents {
        for account in accounts {
            if keys.iter().any(|k| k.verifies_account(computer, agent, provider, account, tag)) {
                return Some((agent.as_str(), Some(account.as_str())));
            }
        }
    }
    None
}

/// A placeholder, as a guest sends it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Placeholder {
    /// `fcx_` (a connection's) rather than `fck_` (a key's).
    pub connection: bool,
    pub provider: String,
    pub tag: String,
}

impl Placeholder {
    pub fn new(kind: Kind, provider: &str, tag: &str) -> Placeholder {
        assert!(crate::catalog::valid_name(provider) && tag.len() == TAG_HEX, "a placeholder names a provider and a tag");
        Placeholder { connection: kind == Kind::Connection, provider: provider.to_string(), tag: tag.to_string() }
    }

    pub fn text(&self) -> String {
        format!("{}{}_{}", if self.connection { CONNECTION_PREFIX } else { KEY_PREFIX }, self.provider, self.tag)
    }

    /// The placeholder, its tag elided: what a log or a refusal names.
    pub fn named(&self) -> String {
        format!("{}{}_…", if self.connection { CONNECTION_PREFIX } else { KEY_PREFIX }, self.provider)
    }
}

/// Where in a request a placeholder was found.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Location {
    /// A header, by its lower-case name.
    Header(String),
    /// A query parameter, by its name.
    Query(String),
    /// A half of `Authorization: Basic`.
    Basic(Half),
    /// The URL's path, where no credential goes.
    Path,
}

impl Location {
    fn describe(&self) -> String {
        match self {
            Location::Header(h) => format!("the {h} header"),
            Location::Query(q) => format!("the query parameter {q}"),
            Location::Basic(Half::User) => "basic auth's user".into(),
            Location::Basic(Half::Password) => "basic auth's password".into(),
            Location::Path => "the path".into(),
        }
    }

    fn allowed_by(&self, p: &Placement) -> bool {
        match (self, p) {
            (Location::Header(h), Placement::Header { name, .. }) => h == name,
            (Location::Query(q), Placement::Query { name }) => q == name,
            (Location::Basic(a), Placement::Basic { half }) => a == half,
            _ => false,
        }
    }
}

/// Why a request's placeholders are refused, typed: each says what to do
/// instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwapError {
    /// A placeholder's prefix followed by no provider and tag.
    Malformed { at: String },
    /// A provider the deployment does not offer.
    NotOffered { placeholder: String },
    /// A connection's prefix on a key's provider, or the other way.
    WrongKind { placeholder: String, kind: Kind },
    /// Sent to a host that is not its provider's.
    WrongHost { placeholder: String, host: String, hosts: Vec<String> },
    /// In a place its provider does not take its credential.
    WrongPlace { placeholder: String, at: String, places: Vec<String> },
    /// More than one placeholder, or more than the placeholder, in one
    /// place that takes a credential alone.
    NotAlone { at: String },
    /// More than `PLACEHOLDERS_MAX` placeholders.
    TooMany(usize),
    /// An operator key on a call its row denies (`catalog::Deny`), named
    /// as the row names it.
    Denied { placeholder: String, call: String },
    /// An operator key that denies calls, on a path its row can't read
    /// plainly (`plain_segments`), which a vendor might read as one.
    Unplain { placeholder: String },
}

impl SwapError {
    pub fn code(&self) -> ErrorCode {
        match self {
            // a token is never sent to a host it was not made for, nor a
            // shared key on a call that reaches its whole account
            SwapError::WrongHost { .. } | SwapError::Denied { .. } | SwapError::Unplain { .. } => ErrorCode::Forbidden,
            _ => ErrorCode::InvalidRequest,
        }
    }
}

impl std::fmt::Display for SwapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SwapError::Malformed { at } => write!(f, "a placeholder in {at} is malformed (fcx_<provider>_<tag> or fck_<provider>_<tag>, as its environment variable holds it)"),
            SwapError::NotOffered { placeholder } => write!(f, "{placeholder} names a provider this deployment does not offer"),
            SwapError::WrongKind { placeholder, kind } => write!(f, "{placeholder} has the wrong prefix: the provider is a {}", kind.name()),
            SwapError::WrongHost { placeholder, host, hosts } => write!(f, "{placeholder} is for {}, not {host}", hosts.join(", ")),
            SwapError::WrongPlace { placeholder, at, places } => write!(f, "{placeholder} goes in {}, not {at}", places.join(" or ")),
            SwapError::NotAlone { at } => write!(f, "{at} takes one placeholder, alone"),
            SwapError::TooMany(n) => write!(f, "at most {PLACEHOLDERS_MAX} placeholders a request, not {n}"),
            SwapError::Denied { placeholder, call } => write!(f, "{placeholder} is a key every agent shares, so it is never sent on {call}: that call reaches the whole account"),
            SwapError::Unplain { placeholder } => write!(f, "{placeholder} goes only on a path read plainly: no encoded / or \\, no ;, leftover %, space or control byte, and no . or .. segment"),
        }
    }
}

impl std::error::Error for SwapError {}

fn token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

/// The placeholders in `text`, each with where it starts and ends. A
/// placeholder begins with its prefix where no token byte comes before it
/// (so one inside a longer token, a JWT's say, is none), then a provider's
/// name and `_`, and ends where no token byte comes after it. One so begun
/// whose tag is not 32 lower-case hex is malformed (cut short, or run on):
/// refused, never sent on as it is.
fn tokens(text: &str, at: &Location) -> Result<Vec<(usize, usize, Placeholder)>, SwapError> {
    let bytes = text.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    // bounded by the text: each pass moves past a match or ends
    while let Some(off) = text[i..].find("fc") {
        let start = i + off;
        i = start + 2;
        let rest = &text[start..];
        let connection = rest.starts_with(CONNECTION_PREFIX);
        if !(connection || rest.starts_with(KEY_PREFIX)) || (start > 0 && token_byte(bytes[start - 1])) {
            continue;
        }
        let body = &rest[CONNECTION_PREFIX.len()..];
        let name_len = body.bytes().take_while(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-').count();
        let provider = &body[..name_len];
        let after = &body[name_len..];
        // a candidate is a prefix, a provider's name and `_`; past that, a
        // tag that is not one is a placeholder cut short
        if !crate::catalog::valid_name(provider) || !after.starts_with('_') {
            continue;
        }
        let malformed = || SwapError::Malformed { at: at.describe() };
        let tag_len = after[1..].bytes().take_while(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()).count();
        let end = start + CONNECTION_PREFIX.len() + name_len + 1 + tag_len;
        if tag_len != TAG_HEX || bytes.get(end).is_some_and(|b| token_byte(*b)) {
            return Err(malformed());
        }
        out.push((start, end, Placeholder { connection, provider: provider.to_string(), tag: after[1..1 + tag_len].to_string() }));
        i = end;
    }
    Ok(out)
}

/// `Authorization: Basic`'s `(user, password)`, when the value is one.
fn basic_of(value: &str) -> Option<(String, String)> {
    let (scheme, rest) = value.trim().split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let decoded = base64::engine::general_purpose::STANDARD.decode(rest.trim()).ok()?;
    let text = String::from_utf8(decoded).ok()?;
    let (user, password) = text.split_once(':')?;
    Some((user.to_string(), password.to_string()))
}

/// A query string's pieces: each raw `name=value` and its decoded pair.
fn query_pieces(query: &str) -> Vec<(&str, String, String)> {
    query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|piece| {
            let (k, v) = url::form_urlencoded::parse(piece.as_bytes()).next().map(|(k, v)| (k.into_owned(), v.into_owned())).unwrap_or_default();
            (piece, k, v)
        })
        .collect()
}

/// One placeholder found, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Found {
    placeholder: Placeholder,
    at: Location,
    /// The place holds the placeholder alone (a header may hold a scheme
    /// word beside it: `Bearer fck_…`).
    alone: bool,
}

/// A request as the swap reads it: its headers (names lower case), its
/// raw query string and its path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outgoing {
    pub headers: Vec<(String, String)>,
    pub query: Option<String>,
}

/// A request's swap, planned: the placeholders it carries, each checked
/// against the catalog (its provider offered, its kind's prefix, the host
/// its provider's, the place one its provider takes), the distinct ones
/// in `wanted`, in the order they appear.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    found: Vec<Found>,
    pub wanted: Vec<Placeholder>,
}

/// Every placeholder in a request's `headers`, `query` and `path`, where
/// it is: a malformed one refused.
fn scan(headers: &[(String, String)], query: Option<&str>, path: &str) -> Result<Vec<Found>, SwapError> {
    let mut found = vec![];
    let mut add = |text: &str, at: Location| -> Result<(), SwapError> {
        let t = tokens(text, &at)?;
        let alone = t.len() == 1 && t[0].0 == 0 && t[0].1 == text.len();
        for (_, _, placeholder) in t {
            found.push(Found { placeholder, at: at.clone(), alone });
        }
        Ok(())
    };
    for (name, value) in headers {
        assert_eq!(name, &name.to_ascii_lowercase(), "header names are read lower case");
        match (name.as_str(), basic_of(value)) {
            ("authorization", Some((user, password))) => {
                add(&user, Location::Basic(Half::User))?;
                add(&password, Location::Basic(Half::Password))?;
            }
            _ => add(value, Location::Header(name.clone()))?,
        }
    }
    for (_, name, value) in query_pieces(query.unwrap_or_default()) {
        add(&value, Location::Query(name))?;
    }
    add(path, Location::Path)?;
    Ok(found)
}

/// The distinct placeholders a request carries, in the order they appear,
/// before any is checked against a catalog: a person's Vault names its
/// own (`vault`), so the swap asks it before planning (`Plan::of`).
pub fn found(headers: &[(String, String)], query: Option<&str>, path: &str) -> Result<Vec<Placeholder>, SwapError> {
    let mut distinct: Vec<Placeholder> = vec![];
    for f in scan(headers, query, path)? {
        if !distinct.contains(&f.placeholder) {
            distinct.push(f.placeholder);
        }
    }
    if distinct.len() > PLACEHOLDERS_MAX {
        return Err(SwapError::TooMany(distinct.len()));
    }
    Ok(distinct)
}

/// Each wanted placeholder's secret among those resolved for its request
/// (the Computer's, then the Vault's), matched by the whole placeholder: a
/// connection's and a Vault secret's may share a name and a tag
/// (`Catalog::named`), never a secret. One resolved to nothing is left out.
pub fn resolved(wanted: &[Placeholder], answered: &[(Placeholder, String)]) -> BTreeMap<Placeholder, String> {
    wanted.iter().filter_map(|w| answered.iter().find(|(p, s)| p == w && !s.is_empty()).map(|(_, s)| (w.clone(), s.clone()))).collect()
}

/// Whether `s` is a credential the swap may place: printable ASCII, a
/// space only inside (no line break, so it never adds a header).
fn credential_ok(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| (0x20..=0x7e).contains(&b)) && !s.starts_with(' ') && !s.ends_with(' ')
}

/// Headers some servers read a request's method from instead of its own
/// (`X-HTTP-Method-Override: GET` on a POST): a row's `deny` reads each.
const METHOD_OVERRIDES: [&str; 3] = ["x-http-method-override", "x-http-method", "x-method-override"];

/// A request's path as a row's `deny` reads it: each segment
/// percent-decoded, an empty one (a doubled or a trailing `/`) dropped.
/// `None` when it can't be read plainly, so a vendor might read it as
/// another path: a segment holding a `/` or `\` (encoded), a `;`, a `%`
/// left after decoding, a space or a control byte, or a `.` or `..`
/// segment.
fn plain_segments(path: &str) -> Option<Vec<Vec<u8>>> {
    let mut out = vec![];
    for raw in path.split('/') {
        let s = crate::site::percent_decoded(raw.as_bytes());
        if s == b"." || s == b".." || s.iter().any(|b| b"/\\;%".contains(b) || *b <= b' ' || *b == 0x7f) {
            return None;
        }
        if !s.is_empty() {
            out.push(s);
        }
    }
    Some(out)
}

/// A request as a row's `deny` and `charges` read it (`Deny::matches`):
/// its method and any a header overrides it with, and its path's plain
/// segments; none when the path can't be read plainly.
pub fn call_of<'a>(method: &'a str, headers: &'a [(String, String)], path: &str) -> Option<(Vec<&'a str>, Vec<Vec<u8>>)> {
    let segments = plain_segments(path)?;
    let overrides = headers.iter().filter(|(n, _)| METHOD_OVERRIDES.contains(&n.as_str())).map(|(_, v)| v.trim());
    Some((std::iter::once(method).chain(overrides).collect(), segments))
}

/// A call the platform makes for its own agent (`PlatformEgress`'s
/// `vendor` route), which holds no placeholder: the one operator row that
/// takes `host`, its placeholder, and the header a guest's would ride in,
/// in that row's first header placement. Planned with that header
/// (`Plan::of`), the call is denied, placed, hidden and charged as a
/// guest's is. Its tag names no agent: the platform knows which it is.
pub fn platform_call<'a>(catalog: &'a Catalog, host: &str) -> Result<(&'a Provider, Placeholder, (String, String)), String> {
    let rows: Vec<&Provider> = catalog.providers().iter().filter(|p| p.kind == Kind::Operator && p.takes(host).is_some()).collect();
    let row = match rows.as_slice() {
        [row] => *row,
        [] => return Err(format!("no operator key is for {host}")),
        _ => return Err(format!("more than one operator key is for {host}")),
    };
    let header = row.placements.iter().find_map(|pl| match pl {
        Placement::Header { name, format } => Some((name, format)),
        _ => None,
    });
    let (name, format) = header.ok_or_else(|| format!("{}'s key goes in no header", row.name))?;
    let placeholder = Placeholder::new(Kind::Operator, &row.name, &"0".repeat(TAG_HEX));
    let value = format.replacen("{}", &placeholder.text(), 1);
    Ok((row, placeholder, (name.clone(), value)))
}

impl Plan {
    /// Reads `headers`, `query` and `path` of a `method` request to
    /// `host`. A request with no placeholder plans nothing, and goes on as
    /// it came.
    pub fn of(method: &str, headers: &[(String, String)], query: Option<&str>, path: &str, catalog: &Catalog, host: &str) -> Result<Plan, SwapError> {
        let found = scan(headers, query, path)?;
        let mut wanted: Vec<Placeholder> = vec![];
        let mut places: Vec<&Location> = vec![];
        for f in &found {
            let text = f.placeholder.named();
            // its kind's row; else another of its name, to say it is the wrong kind
            let p = catalog.named(&f.placeholder.provider, f.placeholder.connection).or_else(|| catalog.get(&f.placeholder.provider)).ok_or_else(|| SwapError::NotOffered { placeholder: text.clone() })?;
            if (p.kind == Kind::Connection) != f.placeholder.connection {
                return Err(SwapError::WrongKind { placeholder: text, kind: p.kind });
            }
            // a host under a connection's account host is planned here; the
            // computer holds it to the account's own (`AccountHost::of_metadata`)
            if p.takes(host).is_none() {
                return Err(SwapError::WrongHost { placeholder: text, host: host.to_string(), hosts: p.where_taken() });
            }
            if !p.placements.iter().any(|pl| f.at.allowed_by(pl)) {
                return Err(SwapError::WrongPlace { placeholder: text, at: f.at.describe(), places: p.placements.iter().map(Placement::describe).collect() });
            }
            // a query parameter and a half of basic auth are the credential
            // alone; a header is its format, which may hold more
            let alone_needed = !matches!(f.at, Location::Header(_));
            if places.contains(&&f.at) || (alone_needed && !f.alone) {
                return Err(SwapError::NotAlone { at: f.at.describe() });
            }
            // a key every agent shares never goes on a call its row denies,
            // by its method or one a header overrides it with; and a call
            // its charges price is one they read plainly, so no spelling
            // of a path goes uncharged (FIN-616)
            if p.kind == Kind::Operator && !(p.deny.is_empty() && p.charges.is_empty()) {
                let (methods, segments) = call_of(method, headers, path).ok_or_else(|| SwapError::Unplain { placeholder: text.clone() })?;
                if let Some(d) = p.deny.iter().find(|d| methods.iter().any(|m| d.matches(m, &segments))) {
                    return Err(SwapError::Denied { placeholder: text, call: d.to_string() });
                }
            }
            places.push(&f.at);
            if !wanted.contains(&f.placeholder) {
                wanted.push(f.placeholder.clone());
            }
        }
        if wanted.len() > PLACEHOLDERS_MAX {
            return Err(SwapError::TooMany(wanted.len()));
        }
        Ok(Plan { found, wanted })
    }

    pub fn is_empty(&self) -> bool {
        self.wanted.is_empty()
    }

    /// What an answer to this request must never show its guest: each
    /// operator key it carried, by its provider's name, as a Vault's fills
    /// are named (a vendor may echo what it was sent). Where one went as a
    /// half of basic auth, the header's base64 is named too, which a short
    /// key's own spellings would not name. A connection's token and an own
    /// key are its agent's owner's, not the operator's; a Vault's fills are
    /// named apart, as the Vault answers them. `out` is `apply`'s, with
    /// `secrets`.
    pub fn operator_keys(&self, catalog: &Catalog, secrets: &BTreeMap<Placeholder, String>, out: &Outgoing) -> Vec<(String, String)> {
        let mut hidden: Vec<(String, String)> = vec![];
        let mut add = |name: &str, value: String| {
            if !value.is_empty() && !hidden.iter().any(|(n, v)| n == name && *v == value) {
                hidden.push((name.to_string(), value));
            }
        };
        for f in &self.found {
            let operator = catalog.named(&f.placeholder.provider, f.placeholder.connection).is_some_and(|row| row.kind == Kind::Operator);
            let Some(secret) = secrets.get(&f.placeholder).filter(|_| operator) else { continue };
            add(&f.placeholder.provider, secret.clone());
            if matches!(f.at, Location::Basic(_)) {
                let sent = out.headers.iter().find(|(name, _)| name == "authorization").and_then(|(_, v)| v.strip_prefix("Basic "));
                add(&f.placeholder.provider, sent.unwrap_or_default().to_string());
            }
        }
        hidden
    }

    /// The request with each placeholder's credential in its place: a
    /// header is its placement's format around the secret, a query
    /// parameter the secret (percent-encoded), a half of basic auth the
    /// secret (the other half as it came). Everything else goes as it came.
    /// Every wanted placeholder is in `secrets`, each printable ASCII: a
    /// token, or a Vault's value with a space inside, where its person's
    /// place carries one (`vault::check`; a query's is encoded).
    pub fn apply(&self, headers: &[(String, String)], query: Option<&str>, catalog: &Catalog, secrets: &BTreeMap<Placeholder, String>) -> Outgoing {
        for w in &self.wanted {
            let s = secrets.get(w).expect("every wanted placeholder is resolved before the swap");
            assert!(credential_ok(s), "a credential is printable ASCII, a space only inside (checked as it is resolved)");
        }
        let at = |loc: &Location| self.found.iter().find(|f| &f.at == loc);
        let format_of = |f: &Found| {
            let p = catalog.named(&f.placeholder.provider, f.placeholder.connection).expect("a planned placeholder's provider is offered");
            p.placements.iter().find_map(|pl| match pl {
                Placement::Header { name, format } if Location::Header(name.clone()) == f.at => Some(format.clone()),
                _ => None,
            })
        };
        let mut out = Vec::with_capacity(headers.len());
        for (name, value) in headers {
            let basic = (name == "authorization").then(|| basic_of(value)).flatten();
            let swapped = match basic {
                Some((user, password)) => {
                    let user_f = at(&Location::Basic(Half::User));
                    let pass_f = at(&Location::Basic(Half::Password));
                    if user_f.is_none() && pass_f.is_none() {
                        value.clone()
                    } else {
                        let user = user_f.map_or(user, |f| secrets[&f.placeholder].clone());
                        let password = pass_f.map_or(password, |f| secrets[&f.placeholder].clone());
                        format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}")))
                    }
                }
                None => match at(&Location::Header(name.clone())) {
                    Some(f) => format_of(f).expect("a header's placeholder is planned only where its provider takes it").replacen("{}", &secrets[&f.placeholder], 1),
                    None => value.clone(),
                },
            };
            out.push((name.clone(), swapped));
        }
        let query = query.map(|q| {
            query_pieces(q)
                .into_iter()
                .map(|(raw, name, _)| match at(&Location::Query(name.clone())) {
                    Some(f) => {
                        let key: String = url::form_urlencoded::byte_serialize(name.as_bytes()).collect();
                        let value: String = url::form_urlencoded::byte_serialize(secrets[&f.placeholder].as_bytes()).collect();
                        format!("{key}={value}")
                    }
                    None => raw.to_string(),
                })
                .collect::<Vec<_>>()
                .join("&")
        });
        Outgoing { headers: out, query }
    }
}

/// Scans `Authorization: Basic ...` headers for `{{NAME}}` placeholders inside
/// the decoded `user:password` payload so job fetches can fill lent connection
/// credentials placed in Basic auth halves.
pub fn basic_placeholders(headers: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = vec![];
    for (k, v) in headers {
        if !k.eq_ignore_ascii_case("authorization") {
            continue;
        }
        let Some((user, pass)) = basic_of(v) else { continue };
        for half in [user, pass] {
            for name in crate::secrets::placeholders(&half) {
                if !out.iter().any(|existing| existing == name) {
                    out.push(name.to_string());
                }
            }
        }
    }
    out
}

/// A job fetch's lent-connection placeholders, planned through `Plan::of` so
/// app fetches and computer swaps share one placement checker and canonical
/// renderer (FIN-1101 / FIN-1277): headers, Basic auth halves, query
/// parameters, path refusal, host matching, and Basic base64 redaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPlan {
    plan: Plan,
    headers: Vec<(String, String)>,
    query: Option<String>,
    by_key: BTreeMap<String, Placeholder>,
}

impl AppPlan {
    /// Plans `connections` (app placeholder key → catalog connection provider)
    /// against `method`, lower-case `headers`, raw `query`, `path`, and `host`
    /// using `Plan::of`.
    pub fn of(
        method: &str,
        headers: &[(String, String)],
        query: Option<&str>,
        path: &str,
        catalog: &Catalog,
        host: &str,
        connections: &BTreeMap<String, String>,
    ) -> Result<AppPlan, SwapError> {
        let mut by_key = BTreeMap::new();
        for (i, (key, provider)) in connections.iter().enumerate() {
            if catalog.named(provider, true).is_none() {
                return Err(SwapError::NotOffered { placeholder: format!("{{{{{key}}}}}") });
            }
            let tag = format!("{:032x}", i + 1);
            by_key.insert(key.clone(), Placeholder::new(Kind::Connection, provider, &tag));
        }
        let substitute = |text: &str| -> String {
            let mut s = text.to_string();
            for (key, ph) in &by_key {
                let needle = format!("{{{{{key}}}}}");
                if s.contains(&needle) {
                    s = s.replace(&needle, &ph.text());
                }
            }
            s
        };
        let mut norm_headers = Vec::with_capacity(headers.len());
        for (name, value) in headers {
            let lower = name.to_ascii_lowercase();
            let rewritten = match (lower.as_str(), basic_of(value)) {
                ("authorization", Some((user, pass))) => {
                    let u2 = substitute(&user);
                    let p2 = substitute(&pass);
                    if u2 == user && p2 == pass {
                        value.clone()
                    } else {
                        format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{u2}:{p2}")))
                    }
                }
                _ => {
                    let sub = substitute(value);
                    // A header carrying a lent connection is formatted whole by
                    // `Plan::apply`: refuse mixing another `{{SECRET}}` in it.
                    if sub != *value && !crate::secrets::placeholders(&sub).is_empty() {
                        return Err(SwapError::NotAlone { at: Location::Header(lower).describe() });
                    }
                    sub
                }
            };
            norm_headers.push((lower, rewritten));
        }
        let norm_query = query.map(|q| {
            query_pieces(q)
                .into_iter()
                .map(|(raw, name, value)| {
                    let sub = substitute(&value);
                    if sub == value {
                        raw.to_string()
                    } else {
                        let k: String = url::form_urlencoded::byte_serialize(name.as_bytes()).collect();
                        let v: String = url::form_urlencoded::byte_serialize(sub.as_bytes()).collect();
                        format!("{k}={v}")
                    }
                })
                .collect::<Vec<_>>()
                .join("&")
        });
        let decoded_path = String::from_utf8_lossy(&crate::site::percent_decoded(path.as_bytes())).into_owned();
        let norm_path = substitute(&decoded_path);
        let plan = Plan::of(method, &norm_headers, norm_query.as_deref(), &norm_path, catalog, host)?;
        Ok(AppPlan { plan, headers: norm_headers, query: norm_query, by_key })
    }

    /// Applies `values` (app placeholder key → vended access token) through
    /// `Plan::apply`, returning the rendered request and every `(key, secret)`
    /// pair to redact from responses and error messages (including any encoded
    /// Basic auth header value).
    pub fn apply(&self, catalog: &Catalog, values: &BTreeMap<String, String>) -> (Outgoing, Vec<(String, String)>) {
        let mut secrets = BTreeMap::new();
        for (key, ph) in &self.by_key {
            if let Some(val) = values.get(key) {
                secrets.insert(ph.clone(), val.clone());
            }
        }
        let out = self.plan.apply(&self.headers, self.query.as_deref(), catalog, &secrets);
        let mut hidden = Vec::new();
        for (key, ph) in &self.by_key {
            if let Some(val) = values.get(key) {
                if !val.is_empty() {
                    hidden.push((key.clone(), val.clone()));
                }
            }
            if self.plan.found.iter().any(|f| &f.placeholder == ph && matches!(f.at, Location::Basic(_))) {
                if let Some(sent) = out.headers.iter().find(|(n, _)| n == "authorization").and_then(|(_, v)| v.strip_prefix("Basic ")) {
                    if !sent.is_empty() {
                        hidden.push((key.clone(), sent.to_string()));
                    }
                }
            }
        }
        (out, hidden)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const COMPUTER: &str = "computer:0123456789abcdef01234567";
    const SECRET: &str = "a host secret of thirty-two bytes or more, for tests";

    fn key() -> TagKey {
        TagKey::derive(SECRET)
    }

    fn catalog() -> Catalog {
        Catalog::parse(
            &json!([
                { "name": "google", "kind": "connection", "hosts": ["gmail.googleapis.com", "www.googleapis.com"], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": ["GOOGLE_OAUTH_ACCESS_TOKEN"] },
                { "name": "perplexity", "kind": "operator", "hosts": ["api.perplexity.ai"], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": ["PERPLEXITY_API_KEY"] },
                { "name": "google-places", "kind": "operator", "hosts": ["places.googleapis.com"], "placements": [{ "header": "x-goog-api-key" }, { "query": "key" }], "env": ["GOOGLE_PLACES_API_KEY"] },
                { "name": "mail", "kind": "own", "hosts": ["api.mail.test"], "placements": [{ "basic": "password" }], "env": ["MAIL_API_KEY"] },
            ])
            .to_string(),
        )
        .unwrap()
    }

    fn ph(kind: Kind, provider: &str, agent: &str) -> Placeholder {
        Placeholder::new(kind, provider, &key().tag(COMPUTER, agent, provider))
    }

    fn h(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn secrets(pairs: &[(&Placeholder, &str)]) -> BTreeMap<Placeholder, String> {
        pairs.iter().map(|(p, s)| ((*p).clone(), s.to_string())).collect()
    }

    /// Goal (a platform agent's vendor call): the platform places the
    /// operator key of the one row that takes the host, where that row
    /// takes it, and plans it as a guest's: placed, hidden, and refused
    /// on a call the row denies. A host no operator key is for has none.
    #[test]
    fn the_platform_places_the_key_of_the_row_its_host_is_for() {
        let c = catalog();
        let (row, p, (name, value)) = platform_call(&c, "api.perplexity.ai").expect("perplexity's");
        assert_eq!((row.name.as_str(), name.as_str()), ("perplexity", "authorization"));
        assert_eq!(value, format!("Bearer {}", p.text()));
        let headers = h(&[("content-type", "application/json"), (&name, &value)]);
        let plan = Plan::of("POST", &headers, None, "/chat/completions", &c, "api.perplexity.ai").expect("planned as a guest's");
        let keyed = secrets(&[(&p, "pplx-op")]);
        let out = plan.apply(&headers, None, &c, &keyed);
        assert_eq!(out.headers, h(&[("content-type", "application/json"), ("authorization", "Bearer pplx-op")]));
        assert_eq!(plan.operator_keys(&c, &keyed, &out), vec![("perplexity".to_string(), "pplx-op".to_string())], "hidden in its answer");
        let (_, _, (name, _)) = platform_call(&c, "places.googleapis.com").expect("a header and a query: the header");
        assert_eq!(name, "x-goog-api-key");
        assert_eq!(platform_call(&c, "gmail.googleapis.com").err(), Some("no operator key is for gmail.googleapis.com".into()), "a connection's host");
        assert_eq!(platform_call(&c, "example.com").err(), Some("no operator key is for example.com".into()));
        let only_basic = Catalog::parse(&json!([{ "name": "search", "kind": "operator", "hosts": ["api.search.test"], "placements": [{ "basic": "user" }], "env": ["SEARCH_API_KEY"] }]).to_string()).unwrap();
        assert_eq!(platform_call(&only_basic, "api.search.test").err(), Some("search's key goes in no header".into()));
        let denying = Catalog::parse(
            &json!([{ "name": "crawl", "kind": "operator", "hosts": ["api.crawl.test"], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": ["CRAWL_API_KEY"], "deny": ["* /*/team/**"] }]).to_string(),
        )
        .unwrap();
        let (_, _, (name, value)) = platform_call(&denying, "api.crawl.test").unwrap();
        let headers = h(&[(&name, &value)]);
        assert!(Plan::of("POST", &headers, None, "/v2/search", &denying, "api.crawl.test").is_ok());
        assert!(matches!(Plan::of("GET", &headers, None, "/v2/team/credit-usage", &denying, "api.crawl.test"), Err(SwapError::Denied { .. })), "a call its row denies");
    }

    /// Valid: a tag names its agent on its computer for its provider, and
    /// reads back as that agent among the computer's.
    #[test]
    fn a_tag_names_its_agent() {
        let agents = vec!["juniper--k3x9".to_string(), "maple--k3x9".to_string()];
        let t = key().tag(COMPUTER, "juniper--k3x9", "google");
        assert_eq!(t.len(), TAG_HEX);
        assert_eq!(t, key().tag(COMPUTER, "juniper--k3x9", "google"), "deterministic: a placeholder is stable across reads and restarts");
        assert!(key().verifies(COMPUTER, "juniper--k3x9", "google", &t));
        assert_eq!(agent_of(&[key()], COMPUTER, &agents, "google", &t), Some("juniper--k3x9"));
        let m = key().tag(COMPUTER, "maple--k3x9", "google");
        assert_ne!(m, t);
        assert_eq!(agent_of(&[key()], COMPUTER, &agents, "google", &m), Some("maple--k3x9"), "each agent's own");
        // account-bound tags are domain-separated from provider-only tags and resolve to (agent, Some(account))
        let accounts = vec!["data_installation_1".to_string(), "data_installation_2".to_string()];
        let a1 = key().account_tag(COMPUTER, "juniper--k3x9", "google", "data_installation_1");
        let a2 = key().account_tag(COMPUTER, "juniper--k3x9", "google", "data_installation_2");
        assert_ne!(a1, t, "domain-separated from 3-part tag");
        assert_ne!(a1, a2, "distinct per account");
        assert_eq!(target_of(&[key()], COMPUTER, &agents, "google", &accounts, &t), Some(("juniper--k3x9", None)));
        assert_eq!(target_of(&[key()], COMPUTER, &agents, "google", &accounts, &a1), Some(("juniper--k3x9", Some("data_installation_1"))));
        assert_eq!(target_of(&[key()], COMPUTER, &agents, "google", &accounts, &a2), Some(("juniper--k3x9", Some("data_installation_2"))));
        assert_eq!(target_of(&[key()], COMPUTER, &agents, "google", &["data_installation_2".to_string()], &a1), None, "disconnected account's tag no longer verifies");
        let p = ph(Kind::Operator, "perplexity", "juniper--k3x9");
        assert!(p.text().starts_with("fck_perplexity_") && p.text().len() == "fck_perplexity_".len() + TAG_HEX);
        assert!(ph(Kind::Connection, "google", "juniper--k3x9").text().starts_with("fcx_google_"));
        assert_eq!(format!("{:?}", key()), "TagKey(…)", "the key is never printed");
    }

    /// Invalid: a forged tag, another computer's agent's, another
    /// provider's, and one under another host secret verify as no agent.
    #[test]
    fn a_forged_or_anothers_tag_names_no_agent() {
        let agents = vec!["juniper--k3x9".to_string()];
        let forged = "0".repeat(TAG_HEX);
        assert_eq!(agent_of(&[key()], COMPUTER, &agents, "google", &forged), None);
        let elsewhere = key().tag("computer:ffffffffffffffffffffffff", "juniper--k3x9", "google");
        assert_eq!(agent_of(&[key()], COMPUTER, &agents, "google", &elsewhere), None, "the same agent name on another computer");
        let skyler = key().tag(COMPUTER, "juniper.skyler", "google");
        assert_eq!(agent_of(&[key()], COMPUTER, &agents, "google", &skyler), None, "an agent not on this computer");
        let other = key().tag(COMPUTER, "juniper--k3x9", "perplexity");
        assert_eq!(agent_of(&[key()], COMPUTER, &agents, "google", &other), None, "another provider's tag");
        let rekeyed = TagKey::derive("another host secret of thirty-two bytes, for tests").tag(COMPUTER, "juniper--k3x9", "google");
        assert_eq!(agent_of(&[key()], COMPUTER, &agents, "google", &rekeyed), None);
        for bad in ["", "zz", &"A".repeat(TAG_HEX), &"0".repeat(TAG_HEX - 2)] {
            assert_eq!(agent_of(&[key()], COMPUTER, &agents, "google", bad), None, "{bad}");
        }
    }

    /// Revoked: an agent no longer on the computer has no tag that
    /// verifies; a rotation keeps the previous secret's tags until it ends.
    #[test]
    fn removing_an_agent_revokes_its_tags() {
        let t = key().tag(COMPUTER, "juniper--k3x9", "google");
        let before = vec!["juniper--k3x9".to_string(), "maple--k3x9".to_string()];
        let after = vec!["maple--k3x9".to_string()];
        assert_eq!(agent_of(&[key()], COMPUTER, &before, "google", &t), Some("juniper--k3x9"));
        assert_eq!(agent_of(&[key()], COMPUTER, &after, "google", &t), None);
        let next = TagKey::derive("the next host secret, thirty-two bytes or more");
        assert_eq!(agent_of(&[next.clone(), key()], COMPUTER, &before, "google", &t), Some("juniper--k3x9"), "during a rotation");
        assert_eq!(agent_of(&[next], COMPUTER, &before, "google", &t), None, "after it");
    }

    /// Header, valid: the placeholder's header becomes its format around
    /// the secret, whatever scheme word the guest wrote; other headers go
    /// as they came.
    #[test]
    fn a_header_placement() {
        let c = catalog();
        let p = ph(Kind::Operator, "perplexity", "juniper--k3x9");
        let headers = h(&[("authorization", &format!("Bearer {}", p.text())), ("accept", "application/json")]);
        let plan = Plan::of("GET", &headers, None, "/search", &c, "api.perplexity.ai").unwrap();
        assert_eq!(plan.wanted, vec![p.clone()]);
        let out = plan.apply(&headers, None, &c, &secrets(&[(&p, "pplx-real")]));
        assert_eq!(out.headers, h(&[("authorization", "Bearer pplx-real"), ("accept", "application/json")]));
        let bare = h(&[("authorization", &p.text())]);
        let out = Plan::of("GET", &bare, None, "/", &c, "api.perplexity.ai").unwrap().apply(&bare, None, &c, &secrets(&[(&p, "pplx-real")]));
        assert_eq!(out.headers, h(&[("authorization", "Bearer pplx-real")]), "the format is the catalog's");
        let gp = ph(Kind::Operator, "google-places", "juniper--k3x9");
        let headers = h(&[("x-goog-api-key", &gp.text())]);
        let out = Plan::of("GET", &headers, None, "/v1/places:searchText", &c, "places.googleapis.com").unwrap().apply(&headers, None, &c, &secrets(&[(&gp, "AIzaReal")]));
        assert_eq!(out.headers, h(&[("x-goog-api-key", "AIzaReal")]));
        // nothing to swap: as it came
        let plain = h(&[("authorization", "Bearer sk-own"), ("x-request-id", "a.fck_x")]);
        let plan = Plan::of("GET", &plain, Some("q=1"), "/", &c, "api.perplexity.ai").unwrap();
        assert!(plan.is_empty());
        assert_eq!(plan.apply(&plain, Some("q=1"), &c, &BTreeMap::new()), Outgoing { headers: plain.clone(), query: Some("q=1".into()) });
        // a JWT holding `fck_` inside a token is no placeholder
        let jwt = h(&[("authorization", "Bearer eyJhbGciOi.xfck_perplexity_abc.sig")]);
        assert!(Plan::of("GET", &jwt, None, "/", &c, "api.perplexity.ai").unwrap().is_empty());
    }

    /// Header, invalid: a malformed placeholder, another provider's host,
    /// the wrong header, the wrong prefix, two in one header, an offer
    /// the deployment has not.
    #[test]
    fn a_header_placement_refused() {
        let c = catalog();
        let p = ph(Kind::Operator, "perplexity", "juniper--k3x9");
        let plan = |headers: Vec<(String, String)>, host: &str| Plan::of("GET", &headers, None, "/", &c, host);
        let short = &p.text()[..p.text().len() - 1];
        let long = format!("{}0", p.text());
        let run_on = format!("{}Z", p.text());
        for bad in ["Bearer fck_perplexity_", "Bearer fck_perplexity_abc", short, &long, &run_on] {
            assert!(matches!(plan(h(&[("authorization", bad)]), "api.perplexity.ai"), Err(SwapError::Malformed { .. })), "{bad}");
        }
        // no provider's name and `_` after the prefix: no placeholder at all
        for none in ["fck_Perplexity_00000000000000000000000000000000", "fcx__00000000000000000000000000000000", "a.fck_x.b"] {
            assert!(plan(h(&[("x-request-id", none)]), "api.perplexity.ai").unwrap().is_empty(), "{none}");
        }
        let e = plan(h(&[("authorization", &format!("Bearer {}", p.text()))]), "www.googleapis.com").unwrap_err();
        assert!(matches!(e, SwapError::WrongHost { .. }) && e.code() == ErrorCode::Forbidden, "{e}");
        assert!(e.to_string().contains("is for api.perplexity.ai, not www.googleapis.com") && !e.to_string().contains(&p.tag), "a refusal never names the tag: {e}");
        let e = plan(h(&[("x-api-key", &p.text())]), "api.perplexity.ai").unwrap_err();
        assert!(matches!(e, SwapError::WrongPlace { .. }) && e.to_string().contains("goes in authorization: Bearer {}"), "{e}");
        let wrong = Placeholder { connection: true, ..p.clone() };
        assert!(matches!(plan(h(&[("authorization", &wrong.text())]), "api.perplexity.ai"), Err(SwapError::WrongKind { .. })));
        let twice = format!("{} {}", p.text(), p.text());
        assert!(matches!(plan(h(&[("authorization", &twice)]), "api.perplexity.ai"), Err(SwapError::NotAlone { .. })));
        let notion = Placeholder::new(Kind::Connection, "notion", &"0".repeat(TAG_HEX));
        assert!(matches!(plan(h(&[("authorization", &notion.text())]), "api.notion.com"), Err(SwapError::NotOffered { .. })));
        // inside a path's token it is no placeholder: sent as it came, which
        // carries nothing (a key in a URL is a place the catalog cannot name)
        assert!(Plan::of("GET", &[], None, &format!("/bot{}/send", p.text()), &c, "api.perplexity.ai").unwrap().is_empty());
        let path = Plan::of("GET", &[], None, &format!("/{}/send", p.text()), &c, "api.perplexity.ai");
        assert!(matches!(path, Err(SwapError::WrongPlace { .. })), "no credential goes in a path: {path:?}");
    }

    /// A connection's account host: a request to one of its named hosts, or
    /// to a host under its suffix, is planned (the computer then holds the
    /// latter to the account's own host); one to a host beside the suffix
    /// is refused, naming where the placeholder goes, the glob among them.
    #[test]
    fn an_account_hosts_suffix_is_planned_and_nothing_beside_it() {
        let c = Catalog::parse(
            &json!([{ "name": "salesforce", "kind": "connection", "hosts": ["login.salesforce.com"], "account_host": { "metadata": "instance_url", "under": "my.salesforce.com" },
                      "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": ["SALESFORCE_ACCESS_TOKEN"] }])
            .to_string(),
        )
        .unwrap();
        let p = ph(Kind::Connection, "salesforce", "juniper--k3x9");
        let headers = h(&[("authorization", &format!("Bearer {}", p.text()))]);
        for host in ["login.salesforce.com", "acme.my.salesforce.com", "acme--uat.sandbox.my.salesforce.com"] {
            assert_eq!(Plan::of("GET", &headers, None, "/services/data", &c, host).unwrap().wanted, vec![p.clone()], "{host}");
        }
        for host in ["my.salesforce.com", "acme.my.salesforce.com.evil.test", "evil.test", "acmemy.salesforce.com"] {
            let e = Plan::of("GET", &headers, None, "/", &c, host).unwrap_err();
            assert!(matches!(e, SwapError::WrongHost { .. }) && e.to_string().contains("is for login.salesforce.com, *.my.salesforce.com, not"), "{host}: {e}");
        }
    }

    /// Query, valid and invalid: the parameter's value is the secret,
    /// percent-encoded, the rest of the query as it came; the placeholder
    /// must be the value alone, in a parameter its provider takes.
    #[test]
    fn a_query_placement() {
        let c = catalog();
        let gp = ph(Kind::Operator, "google-places", "juniper--k3x9");
        let q = format!("input=caf%C3%A9+near+me&key={}&fields=name", gp.text());
        let plan = Plan::of("GET", &[], Some(&q), "/maps/api/place", &c, "places.googleapis.com").unwrap();
        let out = plan.apply(&[], Some(&q), &c, &secrets(&[(&gp, "AIza/real+key")]));
        assert_eq!(out.query.as_deref(), Some("input=caf%C3%A9+near+me&key=AIza%2Freal%2Bkey&fields=name"));
        let other = format!("q={}", gp.text());
        assert!(matches!(Plan::of("GET", &[], Some(&other), "/", &c, "places.googleapis.com"), Err(SwapError::WrongPlace { .. })));
        let prefixed = format!("key=x{}", gp.text());
        assert!(Plan::of("GET", &[], Some(&prefixed), "/", &c, "places.googleapis.com").unwrap().is_empty(), "inside a token: none");
        let spaced = format!("key=my+{}", gp.text());
        assert!(matches!(Plan::of("GET", &[], Some(&spaced), "/", &c, "places.googleapis.com"), Err(SwapError::NotAlone { .. })));
        let both = format!("key={}&key={}", gp.text(), gp.text());
        assert!(matches!(Plan::of("GET", &[], Some(&both), "/", &c, "places.googleapis.com"), Err(SwapError::NotAlone { .. })));
    }

    /// Basic auth, valid and invalid: the half its provider names is the
    /// secret, the other as it came, encoded again.
    #[test]
    fn a_basic_placement() {
        let c = catalog();
        let mail = ph(Kind::Own, "mail", "juniper--k3x9");
        let enc = |s: &str| format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(s));
        let headers = h(&[("authorization", &enc(&format!("api:{}", mail.text())))]);
        let plan = Plan::of("GET", &headers, None, "/v3/send", &c, "api.mail.test").unwrap();
        assert_eq!(plan.wanted, vec![mail.clone()]);
        let out = plan.apply(&headers, None, &c, &secrets(&[(&mail, "key-real")]));
        assert_eq!(out.headers, h(&[("authorization", &enc("api:key-real"))]));
        let user = h(&[("authorization", &enc(&format!("{}:", mail.text())))]);
        assert!(matches!(Plan::of("GET", &user, None, "/", &c, "api.mail.test"), Err(SwapError::WrongPlace { .. })), "the user half is not the one it takes");
        let not_basic = h(&[("authorization", &format!("Bearer {}", mail.text()))]);
        assert!(matches!(Plan::of("GET", &not_basic, None, "/", &c, "api.mail.test"), Err(SwapError::WrongPlace { .. })));
        let plain = h(&[("authorization", &enc("api:own-key"))]);
        assert!(Plan::of("GET", &plain, None, "/", &c, "api.mail.test").unwrap().is_empty());
    }

    /// Replay: planning and applying the same request twice gives the same
    /// request; a swapped request carries no placeholder, so it plans
    /// nothing again.
    #[test]
    fn a_swap_replayed_is_the_same_swap() {
        let c = catalog();
        let gp = ph(Kind::Operator, "google-places", "juniper--k3x9");
        let mail = ph(Kind::Own, "mail", "juniper--k3x9");
        let headers = h(&[("x-goog-api-key", &gp.text())]);
        let q = format!("key={}", gp.text());
        let s = secrets(&[(&gp, "AIzaReal")]);
        let once = Plan::of("GET", &headers, Some(&q), "/", &c, "places.googleapis.com").unwrap();
        assert_eq!(once.wanted, vec![gp.clone()], "one placeholder in two places is wanted once");
        let first = once.apply(&headers, Some(&q), &c, &s);
        let again = Plan::of("GET", &headers, Some(&q), "/", &c, "places.googleapis.com").unwrap().apply(&headers, Some(&q), &c, &s);
        assert_eq!(first, again);
        assert!(Plan::of("GET", &first.headers, first.query.as_deref(), "/", &c, "places.googleapis.com").unwrap().is_empty());
        let enc = |s: &str| format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(s));
        let basic = h(&[("authorization", &enc(&format!("api:{}", mail.text())))]);
        let out = Plan::of("GET", &basic, None, "/", &c, "api.mail.test").unwrap().apply(&basic, None, &c, &secrets(&[(&mail, "key-real")]));
        assert!(Plan::of("GET", &out.headers, None, "/", &c, "api.mail.test").unwrap().is_empty());
    }

    #[test]
    fn at_most_four_placeholders_a_request() {
        let c = Catalog::parse(
            &json!([{ "name": "p", "kind": "operator", "hosts": ["a.test"], "placements": [{ "header": "x-a" }, { "header": "x-b" }, { "header": "x-c" }, { "header": "x-d" }], "env": ["P_KEY"], "price": { "micros": 1, "per": 1 } }, { "name": "q", "kind": "operator", "hosts": ["a.test"], "placements": [{ "header": "x-e" }], "env": ["Q_KEY"], "price": { "micros": 1, "per": 1 } }]).to_string(),
        )
        .unwrap();
        let agents = ["a.paul", "b.paul", "c.paul", "d.paul", "e.paul"];
        let mut headers = vec![];
        for (i, header) in ["x-a", "x-b", "x-c", "x-d"].iter().enumerate() {
            headers.push((header.to_string(), ph(Kind::Operator, "p", agents[i]).text()));
        }
        assert_eq!(Plan::of("GET", &headers, None, "/", &c, "a.test").unwrap().wanted.len(), 4);
        headers.push(("x-e".into(), ph(Kind::Operator, "q", agents[4]).text()));
        assert_eq!(Plan::of("GET", &headers, None, "/", &c, "a.test"), Err(SwapError::TooMany(5)));
    }

    #[test]
    #[should_panic(expected = "every wanted placeholder is resolved")]
    fn applying_an_unresolved_placeholder_is_a_bug() {
        let c = catalog();
        let p = ph(Kind::Operator, "perplexity", "juniper--k3x9");
        let headers = h(&[("authorization", &p.text())]);
        Plan::of("GET", &headers, None, "/", &c, "api.perplexity.ai").unwrap().apply(&headers, None, &c, &BTreeMap::new());
    }

    #[test]
    #[should_panic(expected = "a credential is printable ASCII")]
    fn a_secret_with_a_line_break_is_a_bug() {
        let c = catalog();
        let p = ph(Kind::Operator, "perplexity", "juniper--k3x9");
        let headers = h(&[("authorization", &p.text())]);
        Plan::of("GET", &headers, None, "/", &c, "api.perplexity.ai").unwrap().apply(&headers, None, &c, &secrets(&[(&p, "a\r\nx-evil: 1")]));
    }

    #[test]
    #[should_panic(expected = "a credential is printable ASCII")]
    fn a_secret_with_a_space_at_an_end_is_a_bug() {
        let c = catalog();
        let p = ph(Kind::Operator, "perplexity", "juniper--k3x9");
        let headers = h(&[("authorization", &p.text())]);
        Plan::of("GET", &headers, None, "/", &c, "api.perplexity.ai").unwrap().apply(&headers, None, &c, &secrets(&[(&p, "token ")]));
    }

    /// Valid (FIN-1144): a Vault value with a space inside, as its person
    /// may keep one for a header or basic auth (`vault::check`), goes whole
    /// in its header's format, and whole in basic auth's base64, the other
    /// half as it came; in a query parameter (one kept before its place
    /// moved there) it goes encoded, never splitting the query.
    #[test]
    fn a_vault_value_with_a_space_inside_goes_whole() {
        let key = ph(Kind::Own, "acme", "ada--k3x9");
        let row = |p: Placement| crate::vault::row("acme", vec!["api.acme.test".into()], p);
        let spaced = "ab12 cd34";
        let with = catalog().with(vec![row(Placement::Header { name: "authorization".into(), format: "Token {}".into() })]);
        let headers = h(&[("authorization", &format!("Token {}", key.text()))]);
        let out = Plan::of("GET", &headers, None, "/", &with, "api.acme.test").expect("planned").apply(&headers, None, &with, &secrets(&[(&key, spaced)]));
        assert_eq!(out.headers, h(&[("authorization", "Token ab12 cd34")]));
        let with = catalog().with(vec![row(Placement::Basic { half: Half::Password })]);
        let given = format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("ada:{}", key.text())));
        let headers = h(&[("authorization", &given)]);
        let out = Plan::of("GET", &headers, None, "/", &with, "api.acme.test").expect("planned").apply(&headers, None, &with, &secrets(&[(&key, spaced)]));
        let sent = out.headers[0].1.strip_prefix("Basic ").map(|b| base64::engine::general_purpose::STANDARD.decode(b).unwrap());
        assert_eq!(sent.as_deref(), Some(b"ada:ab12 cd34".as_slice()));
        let with = catalog().with(vec![row(Placement::Query { name: "key".into() })]);
        let query = format!("key={}&q=1", key.text());
        let out = Plan::of("GET", &[], Some(&query), "/", &with, "api.acme.test").expect("planned").apply(&[], Some(&query), &with, &secrets(&[(&key, spaced)]));
        assert_eq!(out.query.as_deref(), Some("key=ab12+cd34&q=1"));
    }

    /// Valid: a request's placeholders are found before any catalog is
    /// read, a Vault's name among them, each once, in order; and a Vault's
    /// row beside the catalog plans and swaps as a catalog row does, its
    /// signature's header (`Nostr {}`) in place of the guest's.
    #[test]
    fn a_vault_s_secret_is_found_first_and_planned_beside_the_catalog() {
        let linear = ph(Kind::Own, "linear", "ada--k3x9");
        let nostr = ph(Kind::Own, "nostr-ada", "ada--k3x9");
        let mail = ph(Kind::Own, "mail", "ada--k3x9");
        let headers = h(&[("authorization", &format!("Bearer {}", linear.text())), ("x-other", &linear.text())]);
        let found = found(&headers, Some(&format!("k={}", mail.text())), "/v1").expect("found");
        assert_eq!(found, vec![linear.clone(), mail.clone()]);
        // not offered by the catalog alone, planned once the Vault's row is beside it
        assert!(matches!(Plan::of("GET", &h(&[("authorization", &format!("Bearer {}", linear.text()))]), None, "/", &catalog(), "api.linear.app"), Err(SwapError::NotOffered { .. })));
        let row = crate::vault::row("linear", vec!["api.linear.app".into()], Placement::Header { name: "authorization".into(), format: "Bearer {}".into() });
        let with = catalog().with(vec![row]);
        let headers = h(&[("authorization", &format!("Bearer {}", linear.text()))]);
        let plan = Plan::of("GET", &headers, None, "/", &with, "api.linear.app").expect("planned");
        assert_eq!(plan.wanted, vec![linear.clone()]);
        let out = plan.apply(&headers, None, &with, &secrets(&[(&linear, "lin_api_x")]));
        assert_eq!(out.headers, h(&[("authorization", "Bearer lin_api_x")]));
        // toward another host it is refused, as a catalog row's is
        assert!(matches!(Plan::of("GET", &headers, None, "/", &with, "evil.example"), Err(SwapError::WrongHost { .. })));
        // a signature replaces the guest's header whole
        let signing = crate::vault::Placing::Nip98.placement();
        let with = catalog().with(vec![crate::vault::row("nostr-ada", vec!["finite.site".into()], signing)]);
        let headers = h(&[("authorization", &format!("Bearer {}", nostr.text()))]);
        let plan = Plan::of("GET", &headers, None, "/", &with, "finite.site").expect("planned");
        let out = plan.apply(&headers, None, &with, &secrets(&[(&nostr, "eyJldmVudCI6MX0")]));
        assert_eq!(out.headers, h(&[("authorization", "Nostr eyJldmVudCI6MX0")]));
        // a request to that host carrying no placeholder (git's own basic
        // auth, as finite.site mints it) plans nothing and goes as it came
        let git = h(&[("authorization", "Basic Z2l0OmZzX21pbnRlZA=="), ("git-protocol", "version=2")]);
        let plan = Plan::of("GET", &git, Some("service=git-upload-pack"), "/a/b.git/info/refs", &with, "finite.site").expect("nothing to plan");
        assert!(plan.is_empty());
        let out = plan.apply(&git, Some("service=git-upload-pack"), &with, &BTreeMap::new());
        assert_eq!((out.headers, out.query.as_deref()), (git, Some("service=git-upload-pack")));
    }

    /// A person's Vault secret named `linear` before the deployment offered
    /// a `linear` connection stays theirs once it does: its placeholder
    /// (`fck_`) is planned as the Vault's row, toward the Vault's host, and
    /// the connection's (`fcx_`) as the connection's, each refused at the
    /// other's host. With no Vault row beside it, a key's placeholder of a
    /// connection's name is the wrong kind, as before.
    #[test]
    fn a_vault_secret_named_as_a_connection_stays_its_persons() {
        let c = Catalog::parse(
            &json!([{ "name": "linear", "kind": "connection", "hosts": ["api.linear.app"], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": ["LINEAR_OAUTH_ACCESS_TOKEN"] }]).to_string(),
        )
        .unwrap();
        let vaulted = ph(Kind::Own, "linear", "ada--k3x9");
        let connected = ph(Kind::Connection, "linear", "ada--k3x9");
        let with = c.with(vec![crate::vault::row("linear", vec!["linear.example".into()], Placement::Header { name: "x-linear-key".into(), format: "{}".into() })]);
        let mine = h(&[("x-linear-key", &vaulted.text())]);
        let plan = Plan::of("GET", &mine, None, "/", &with, "linear.example").expect("the Vault's");
        assert_eq!(plan.apply(&mine, None, &with, &secrets(&[(&vaulted, "lin_api_x")])).headers, h(&[("x-linear-key", "lin_api_x")]), "in the Vault's place");
        let theirs = h(&[("authorization", &format!("Bearer {}", connected.text()))]);
        let plan = Plan::of("GET", &theirs, None, "/", &with, "api.linear.app").expect("the connection's");
        assert_eq!(plan.apply(&theirs, None, &with, &secrets(&[(&connected, "pipes-token")])).headers, h(&[("authorization", "Bearer pipes-token")]));
        assert!(matches!(Plan::of("GET", &mine, None, "/", &with, "api.linear.app"), Err(SwapError::WrongHost { .. })), "the Vault's toward the connection's host");
        assert!(matches!(Plan::of("GET", &theirs, None, "/", &with, "linear.example"), Err(SwapError::WrongHost { .. })), "the connection's toward the Vault's host");
        assert!(matches!(Plan::of("GET", &mine, None, "/", &c, "linear.example"), Err(SwapError::WrongKind { .. })), "no Vault row beside it: the wrong kind, as before");
    }

    /// One request carrying a connection's placeholder and a Vault
    /// secret's of the same name (one tag: it names computer, agent and
    /// name, not kind), each where its row takes it: each is filled with its
    /// own secret, never the other's, whichever answered first.
    #[test]
    fn a_connections_and_a_vault_secrets_placeholder_in_one_request_each_get_their_own() {
        let c = Catalog::parse(&json!([{ "name": "google", "kind": "connection", "hosts": ["www.googleapis.com"], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": ["GOOGLE_OAUTH_ACCESS_TOKEN"] }]).to_string()).unwrap();
        let connected = ph(Kind::Connection, "google", "ada--k3x9");
        let vaulted = ph(Kind::Own, "google", "ada--k3x9");
        assert_eq!(connected.tag, vaulted.tag, "one tag");
        let with = c.with(vec![crate::vault::row("google", vec!["www.googleapis.com".into()], Placement::Query { name: "key".into() })]);
        let headers = h(&[("authorization", &format!("Bearer {}", connected.text()))]);
        let query = format!("key={}", vaulted.text());
        let plan = Plan::of("GET", &headers, Some(&query), "/drive/v3/files", &with, "www.googleapis.com").expect("both planned");
        assert_eq!(plan.wanted.len(), 2);
        // matched by name and tag alone (#1206's first cut), the Computer's
        // answer, first, filled the Vault's placeholder with the connection's token
        let first = [(connected.clone(), "ya29.oauth".to_string()), (vaulted.clone(), "AIza-vault".to_string())];
        let by_name_and_tag = first.iter().find(|(p, _)| p.provider == vaulted.provider && p.tag == vaulted.tag).map(|(_, s)| s.as_str());
        assert_eq!(by_name_and_tag, Some("ya29.oauth"), "the bug this resolves");
        for answered in [vec![(connected.clone(), "ya29.oauth".to_string()), (vaulted.clone(), "AIza-vault".to_string())], vec![(vaulted.clone(), "AIza-vault".to_string()), (connected.clone(), "ya29.oauth".to_string())]] {
            let secrets = resolved(&plan.wanted, &answered);
            assert_eq!((secrets[&connected].as_str(), secrets[&vaulted].as_str()), ("ya29.oauth", "AIza-vault"));
            let out = plan.apply(&headers, Some(&query), &with, &secrets);
            assert_eq!((out.headers, out.query.as_deref()), (h(&[("authorization", "Bearer ya29.oauth")]), Some("key=AIza-vault")));
        }
        assert_eq!(resolved(&plan.wanted, &[(connected.clone(), "ya29.oauth".to_string())]).len(), 1, "the Vault's unanswered is left out, never filled with the connection's");
        assert!(resolved(std::slice::from_ref(&connected), &[(connected.clone(), String::new())]).is_empty(), "an empty secret is none");
    }

    /// An operator key whose row denies calls (`catalog::Deny`). Valid:
    /// every other call on the same key goes, the same path by another
    /// method among them, and an own key or no key on a denied call goes
    /// as before. Invalid: a denied call is refused (403), naming the
    /// call and never the tag, however its path is spelled; a path it
    /// can't read plainly is refused too. A row that denies nothing
    /// refuses neither.
    #[test]
    fn an_operator_key_is_never_sent_on_a_call_its_row_denies() {
        let c = Catalog::parse(
            &json!([
                { "name": "elevenlabs", "kind": "operator", "hosts": ["api.elevenlabs.io"], "placements": [{ "header": "xi-api-key" }], "env": ["ELEVENLABS_API_KEY"],
                  "deny": ["GET /v1/history", "POST /v1/workspaces/api-keys/disable", "* /*/team/**", "GET /api/*/browsers", "GET /v2/agent"] },
                { "name": "xai", "kind": "operator", "hosts": ["api.x.ai"], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": ["XAI_API_KEY"] },
                { "name": "google-places", "kind": "operator", "hosts": ["places.googleapis.com"], "placements": [{ "header": "x-goog-api-key" }], "env": ["GOOGLE_PLACES_API_KEY"] },
            ])
            .to_string(),
        )
        .unwrap();
        let p = ph(Kind::Operator, "elevenlabs", "juniper--k3x9");
        let headers = h(&[("xi-api-key", &p.text())]);
        let plan = |method: &str, path: &str| Plan::of(method, &headers, None, path, &c, "api.elevenlabs.io");
        for (method, path) in [
            ("POST", "/v1/text-to-speech/e2e-voice"),
            ("GET", "/v2/voices"),
            ("GET", "/v1/shared-voices"),
            ("POST", "/v1/music"),
            ("POST", "/api/v3/browsers"),
            ("PATCH", "/api/v3/browsers/abc"),
            ("GET", "/v2/agent/abc"),
            ("GET", "/v1/history-of-art"),
            ("GET", "/"),
        ] {
            assert_eq!(plan(method, path).map(|p| p.wanted), Ok(vec![p.clone()]), "{method} {path}");
        }
        for (method, path, call) in [
            ("GET", "/v1/history", "GET /v1/history"),
            ("HEAD", "/v1/history", "GET /v1/history"),
            ("GET", "/V1/History", "GET /v1/history"),
            ("GET", "//v1//history/", "GET /v1/history"),
            ("GET", "/v1/%68istory", "GET /v1/history"),
            ("GET", "/v1/history.json", "GET /v1/history"),
            ("POST", "/v1/workspaces/api-keys/disable", "POST /v1/workspaces/api-keys/disable"),
            ("GET", "/v2/team", "* /*/team/**"),
            ("DELETE", "/v2/team/activity", "* /*/team/**"),
            ("POST", "/v1/Team/a/b/c", "* /*/team/**"),
            ("GET", "/api/v4/browsers", "GET /api/*/browsers"),
            ("GET", "/v2/agent/", "GET /v2/agent"),
        ] {
            let e = plan(method, path).unwrap_err();
            assert_eq!(e, SwapError::Denied { placeholder: p.named(), call: call.into() }, "{method} {path}");
            assert_eq!(e.code(), ErrorCode::Forbidden);
            assert!(e.to_string().contains(&format!("never sent on {call}")) && !e.to_string().contains(&p.tag), "{e}");
        }
        for path in ["/v1%2Fhistory", "/v1/%2fhistory", "/v1/%5Chistory", "/v1/history;x", "/v1/./history", "/v1/../v1/history", "/v1/%2e%2e/history", "/v1/%2568istory", "/v1/history%00", "/v1/history%20"] {
            let e = plan("GET", path).unwrap_err();
            assert!(e == SwapError::Unplain { placeholder: p.named() } && e.code() == ErrorCode::Forbidden && !e.to_string().contains(&p.tag), "{path}: {e}");
        }
        // a method a header overrides it with is read too
        for header in METHOD_OVERRIDES {
            let overridden = h(&[("xi-api-key", &p.text()), (header, "get")]);
            let e = Plan::of("POST", &overridden, None, "/api/v3/browsers", &c, "api.elevenlabs.io").unwrap_err();
            assert_eq!(e, SwapError::Denied { placeholder: p.named(), call: "GET /api/*/browsers".into() }, "{header}");
        }
        // no key, or a person's own on the very call: as before
        assert!(Plan::of("GET", &h(&[("xi-api-key", "sk-own")]), None, "/v1/history", &c, "api.elevenlabs.io").unwrap().is_empty());
        let mine = ph(Kind::Own, "mine", "juniper--k3x9");
        let with = c.with(vec![crate::vault::row("mine", vec!["api.elevenlabs.io".into()], Placement::Header { name: "xi-api-key".into(), format: "{}".into() })]);
        let own = h(&[("xi-api-key", &mine.text())]);
        assert_eq!(Plan::of("GET", &own, None, "/v1/history", &with, "api.elevenlabs.io").unwrap().wanted, vec![mine]);
        // a row that denies nothing but charges (FIN-616) reads its path
        // plainly too, so no spelling of a call goes uncharged; one that
        // does neither refuses neither
        let x = ph(Kind::Operator, "xai", "juniper--k3x9");
        let bearer = h(&[("authorization", &format!("Bearer {}", x.text()))]);
        assert_eq!(Plan::of("GET", &bearer, None, "/v1/history", &c, "api.x.ai").unwrap().wanted, vec![x.clone()]);
        for path in ["/v1/%2e%2e/files", "/v1/a;b", "/v1/responses%2F"] {
            assert_eq!(Plan::of("POST", &bearer, None, path, &c, "api.x.ai").unwrap_err(), SwapError::Unplain { placeholder: x.named() }, "{path}");
        }
        let gp = ph(Kind::Operator, "google-places", "juniper--k3x9");
        let key = h(&[("x-goog-api-key", &gp.text())]);
        for path in ["/v1/history", "/v1/%2e%2e/files", "/v1/a;b"] {
            assert_eq!(Plan::of("GET", &key, None, path, &c, "places.googleapis.com").unwrap().wanted, vec![gp.clone()], "{path}");
        }
    }

    /// Invalid: what the scan refuses, before any secret is asked for.
    #[test]
    fn the_scan_refuses_a_malformed_placeholder_and_more_than_four() {
        assert!(matches!(found(&h(&[("authorization", "Bearer fck_linear_abc")]), None, "/"), Err(SwapError::Malformed { .. })));
        let many: Vec<String> = (0..5).map(|i| ph(Kind::Own, &format!("k{i}"), "ada--k3x9").text()).collect();
        let headers: Vec<(String, String)> = many.iter().enumerate().map(|(i, p)| (format!("x-k{i}"), p.clone())).collect();
        assert_eq!(found(&headers, None, "/"), Err(SwapError::TooMany(5)));
        assert_eq!(found(&h(&[("accept", "*/*")]), None, "/"), Ok(vec![]));
    }

    /// Valid and invalid: an answer hides each operator key the swap put on
    /// its request, by its provider's name, a basic auth half's header
    /// whole too; a connection's token and an own key, the agent's owner's,
    /// are not the operator's to hide, and a request with no placeholder
    /// hides nothing.
    #[test]
    fn an_answer_hides_the_operator_keys_its_request_carried() {
        let c = Catalog::parse(
            &json!([
                { "name": "google", "kind": "connection", "hosts": ["www.googleapis.com"], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": ["GOOGLE_OAUTH_ACCESS_TOKEN"] },
                { "name": "perplexity", "kind": "operator", "hosts": ["api.perplexity.ai"], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": ["PERPLEXITY_API_KEY"] },
                { "name": "google-places", "kind": "operator", "hosts": ["places.googleapis.com"], "placements": [{ "header": "x-goog-api-key" }, { "query": "key" }], "env": ["GOOGLE_PLACES_API_KEY"] },
                { "name": "twilio", "kind": "operator", "hosts": ["api.twilio.test"], "placements": [{ "basic": "password" }], "env": ["TWILIO_KEY"], "price": { "micros": 1, "per": 1 } },
                { "name": "mail", "kind": "own", "hosts": ["api.mail.test"], "placements": [{ "basic": "password" }], "env": ["MAIL_API_KEY"] },
            ])
            .to_string(),
        )
        .unwrap();
        let hides = |headers: &[(String, String)], query: Option<&str>, host: &str, pairs: &[(&Placeholder, &str)]| {
            let plan = Plan::of("GET", headers, query, "/", &c, host).unwrap();
            let secrets = secrets(pairs);
            plan.operator_keys(&c, &secrets, &plan.apply(headers, query, &c, &secrets))
        };
        let p = ph(Kind::Operator, "perplexity", "juniper--k3x9");
        let headers = h(&[("authorization", &format!("Bearer {}", p.text()))]);
        assert_eq!(hides(&headers, None, "api.perplexity.ai", &[(&p, "pplx-real")]), vec![("perplexity".to_string(), "pplx-real".to_string())]);
        // a query parameter's key, and the same key twice named once
        let gp = ph(Kind::Operator, "google-places", "juniper--k3x9");
        let headers = h(&[("x-goog-api-key", &gp.text())]);
        let q = format!("key={}", gp.text());
        assert_eq!(hides(&headers, Some(&q), "places.googleapis.com", &[(&gp, "AIzaReal")]), vec![("google-places".to_string(), "AIzaReal".to_string())]);
        // a half of basic auth: the key, and the header's base64 it went in
        let t = ph(Kind::Operator, "twilio", "juniper--k3x9");
        let auth = format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("AC1:{}", t.text())));
        let headers = h(&[("authorization", &auth)]);
        let sent = base64::engine::general_purpose::STANDARD.encode("AC1:tw-real");
        assert_eq!(hides(&headers, None, "api.twilio.test", &[(&t, "tw-real")]), vec![("twilio".to_string(), "tw-real".to_string()), ("twilio".to_string(), sent)]);
        // the owner's own: not the operator's
        let g = ph(Kind::Connection, "google", "juniper--k3x9");
        let headers = h(&[("authorization", &format!("Bearer {}", g.text()))]);
        assert_eq!(hides(&headers, None, "www.googleapis.com", &[(&g, "ya29.token")]), vec![]);
        let m = ph(Kind::Own, "mail", "juniper--k3x9");
        let auth = format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("api:{}", m.text())));
        assert_eq!(hides(&h(&[("authorization", &auth)]), None, "api.mail.test", &[(&m, "mail-real")]), vec![]);
        // nothing swapped, nothing hidden
        assert_eq!(hides(&h(&[("authorization", "Bearer sk-own")]), None, "api.perplexity.ai", &[]), vec![]);
    }

    #[test]
    fn app_connections_share_plan_of_for_headers_basic_query_and_path_refusal() {
        let c = Catalog::parse(
            &json!([
                { "name": "google", "kind": "connection", "hosts": ["gmail.googleapis.com"], "placements": [{ "header": "authorization", "format": "Bearer {}" }], "env": ["GOOGLE_TOKEN"] },
                { "name": "caldav", "kind": "connection", "hosts": ["dav.example.test"], "placements": [{ "basic": "password" }], "env": ["CALDAV_PASS"] },
                { "name": "qconn", "kind": "connection", "hosts": ["api.q.test"], "placements": [{ "query": "access_token" }], "env": ["Q_TOKEN"] }
            ])
            .to_string(),
        )
        .unwrap();
        let conns = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<BTreeMap<_, _>>();
        let vals = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<BTreeMap<_, _>>();

        // Header placement renders canonical catalog format (ignores arbitrary surrounding text)
        let headers = h(&[("authorization", "Bearer {{GOOGLE_TOKEN}}")]);
        let plan = AppPlan::of("GET", &headers, None, "/gmail/v1/users/me/messages", &c, "gmail.googleapis.com", &conns(&[("GOOGLE_TOKEN", "google")])).expect("google bearer");
        let (out, hidden) = plan.apply(&c, &vals(&[("GOOGLE_TOKEN", "ya29.real")]));
        assert_eq!(out.headers, h(&[("authorization", "Bearer ya29.real")]));
        assert_eq!(hidden, vec![("GOOGLE_TOKEN".into(), "ya29.real".into())]);

        // Wrong host, wrong header, path, and mixed placeholders refused
        assert!(matches!(AppPlan::of("GET", &headers, None, "/", &c, "evil.example.com", &conns(&[("GOOGLE_TOKEN", "google")])), Err(SwapError::WrongHost { .. })));
        assert!(matches!(AppPlan::of("GET", &h(&[("x-token", "{{GOOGLE_TOKEN}}")]), None, "/", &c, "gmail.googleapis.com", &conns(&[("GOOGLE_TOKEN", "google")])), Err(SwapError::WrongPlace { .. })));
        assert!(matches!(AppPlan::of("GET", &[], None, "/v1/%7B%7BGOOGLE_TOKEN%7D%7D", &c, "gmail.googleapis.com", &conns(&[("GOOGLE_TOKEN", "google")])), Err(SwapError::WrongPlace { .. })));
        assert!(matches!(AppPlan::of("GET", &h(&[("authorization", "Bearer {{GOOGLE_TOKEN}} {{OTHER}}")]), None, "/", &c, "gmail.googleapis.com", &conns(&[("GOOGLE_TOKEN", "google")])), Err(SwapError::NotAlone { .. })));

        // Basic auth half placement + Basic base64 redaction
        let raw_basic = format!("Basic {}", base64::engine::general_purpose::STANDARD.encode("alice:{{CALDAV_PASS}}"));
        let bheaders = h(&[("authorization", &raw_basic)]);
        assert_eq!(basic_placeholders(&bheaders.iter().cloned().collect()), vec!["CALDAV_PASS".to_string()]);
        let bplan = AppPlan::of("GET", &bheaders, None, "/dav", &c, "dav.example.test", &conns(&[("CALDAV_PASS", "caldav")])).expect("basic pass");
        let (bout, bhidden) = bplan.apply(&c, &vals(&[("CALDAV_PASS", "secret-pass")]));
        let expected_b64 = base64::engine::general_purpose::STANDARD.encode("alice:secret-pass");
        assert_eq!(bout.headers, h(&[("authorization", &format!("Basic {expected_b64}"))]));
        assert!(bhidden.contains(&("CALDAV_PASS".into(), "secret-pass".into())));
        assert!(bhidden.contains(&("CALDAV_PASS".into(), expected_b64)));

        // Query placement
        let qplan = AppPlan::of("GET", &[], Some("foo=1&access_token=%7B%7BQ_TOKEN%7D%7D"), "/items", &c, "api.q.test", &conns(&[("Q_TOKEN", "qconn")])).expect("query");
        let (qout, _) = qplan.apply(&c, &vals(&[("Q_TOKEN", "q+tok")]));
        assert_eq!(qout.query.as_deref(), Some("foo=1&access_token=q%2Btok"));
    }
}
