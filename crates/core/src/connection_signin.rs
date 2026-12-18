//! Authorization-code connections: only the browser-bound callback exchanges
//! a code, then hands the tokens to Pipes. No provider refresh logic lives here.
//! This small URL/form codec uses existing url/serde/PKCE primitives because
//! the cell uses Workers Fetch, not a native OAuth client's HTTP transport.

use crate::catalog::{self, ClientAuth, ConnectionAccess, ConnectionOAuth, Grant};
use serde_json::{json, Value};

pub const SCOPES_MAX: usize = 32;
pub const SCOPE_MAX_BYTES: usize = 256;
pub const TOKEN_MAX_BYTES: usize = 8192;
pub const PENDING_PER_SESSION_MAX: u64 = 8;
/// One synchronous SQLite statement: a mismatched callback consumes nothing;
/// the winner consumes the transaction before the caller awaits any vendor.
pub const TAKE_PENDING: &str = "DELETE FROM connection_signins WHERE state = ? AND session = ? AND provider = ? AND expires_at > ? RETURNING issuer, subject, config, sealed, expires_at, intent, account, access";
/// A disconnect's end of every attempt at its account still pending, each
/// session's: (issuer, subject, provider). No index has the subject: it
/// reads at most the fleet's pending sign-ins (`signins_pending_max`).
pub const FENCE_PENDING: &str = "DELETE FROM connection_signins WHERE issuer = ? AND subject = ? AND provider = ?";
/// A disconnect's lasting fence of its account (issuer, subject, provider,
/// when): kept until a connect of the person's is known to have imported
/// again (`UNFENCE`), so an import whose outcome was unknown that lands at
/// Pipes after the disconnect is never taken for a connection.
pub const FENCE: &str = "INSERT INTO connection_fences (issuer, subject, provider, fenced_at) VALUES (?, ?, ?, ?) ON CONFLICT (issuer, subject, provider) DO UPDATE SET fenced_at = excluded.fenced_at";
/// A connect of the account known to have imported (Pipes answered it
/// 200 or 201): its fence goes. Nothing else lifts one.
pub const UNFENCE: &str = "DELETE FROM connection_fences WHERE issuer = ? AND subject = ? AND provider = ?";
/// The providers a person's account is fenced at: (issuer, subject).
pub const FENCED: &str = "SELECT provider FROM connection_fences WHERE issuer = ? AND subject = ?";
/// Where a person connects several accounts at a provider, a disconnect
/// of one of them fences that account alone (issuer, subject, provider,
/// identifier, when), by its identifier (`connection_accounts::lasting`:
/// one that names none is not fenced so), so an import of it whose outcome was
/// unknown that lands after is not taken for a connection, and their other
/// accounts there stay connected. A connect of that identifier known to
/// have imported lifts it (`UNFENCE_ACCOUNT`), as does a wipe.
pub const FENCE_ACCOUNT: &str = "INSERT INTO connection_account_fences (issuer, subject, provider, identifier, fenced_at) VALUES (?, ?, ?, ?, ?) ON CONFLICT (issuer, subject, provider, identifier) DO UPDATE SET fenced_at = excluded.fenced_at";
/// The most fences of one person's accounts at a provider kept: the
/// newest (`TRIM_ACCOUNT_FENCES`), far more accounts than Pipes connects.
pub const ACCOUNT_FENCES_MAX: u64 = 64;
/// Keeps a person's newest `ACCOUNT_FENCES_MAX` account fences at a
/// provider: (issuer, subject, provider).
pub const TRIM_ACCOUNT_FENCES: &str = "DELETE FROM connection_account_fences WHERE issuer = ?1 AND subject = ?2 AND provider = ?3 AND identifier NOT IN (SELECT identifier FROM connection_account_fences WHERE issuer = ?1 AND subject = ?2 AND provider = ?3 ORDER BY fenced_at DESC LIMIT 64)";
/// A connect of an account known to have imported: that identifier's fence
/// goes (issuer, subject, provider, identifier).
pub const UNFENCE_ACCOUNT: &str = "DELETE FROM connection_account_fences WHERE issuer = ? AND subject = ? AND provider = ? AND identifier = ?";
/// The accounts a person stands fenced at: (issuer, subject) → (provider,
/// identifier).
pub const FENCED_ACCOUNTS: &str = "SELECT provider, identifier FROM connection_account_fences WHERE issuer = ? AND subject = ?";
/// A disconnect of one of several accounts, recorded by the account's
/// Pipes id before anything goes (issuer, subject, provider, account,
/// when), whatever its fence (`connection_accounts::lasting`): asked again
/// once Pipes deleted the account, it is known for the person's own
/// (`DISCONNECTED`), and finishes. Kept, the newest `DISCONNECTS_MAX`, so
/// it may be asked as often as wanted.
pub const DISCONNECTING: &str = "INSERT INTO connection_disconnects (issuer, subject, provider, account, at) VALUES (?, ?, ?, ?, ?) ON CONFLICT (issuer, subject, provider, account) DO UPDATE SET at = excluded.at";
/// The most disconnects of a person's accounts at a provider kept.
pub const DISCONNECTS_MAX: u64 = 64;
/// Keeps a person's newest `DISCONNECTS_MAX` named-account disconnects at a
/// provider: (issuer, subject, provider). The whole-provider/single-account
/// slot (`account = ''`) is kept apart so it is never evicted by account churn.
pub const TRIM_DISCONNECTS: &str = "DELETE FROM connection_disconnects WHERE issuer = ?1 AND subject = ?2 AND provider = ?3 AND account != '' AND account NOT IN (SELECT account FROM connection_disconnects WHERE issuer = ?1 AND subject = ?2 AND provider = ?3 AND account != '' ORDER BY at DESC LIMIT 64)";
/// Whether a person disconnected an account at a provider: (issuer,
/// subject, provider, account).
pub const DISCONNECTED: &str = "SELECT COUNT(*) AS n FROM connection_disconnects WHERE issuer = ? AND subject = ? AND provider = ? AND account = ?";
/// Most recent disconnect or unverified replacement timestamp for either the
/// whole provider (`account = ''`) or the named account:
/// (issuer, subject, provider, account).
pub const DISCONNECTED_AT: &str = "SELECT MAX(at) AS at FROM connection_disconnects WHERE issuer = ?1 AND subject = ?2 AND provider = ?3 AND (account = '' OR account = ?4)";
/// Owner-chosen nickname for one of their connected accounts at a provider:
/// (issuer, subject, provider, account, nickname, updated_at).
pub const SET_ACCOUNT_NICKNAME: &str = "INSERT INTO connection_account_nicknames (issuer, subject, provider, account, nickname, updated_at) VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT (issuer, subject, provider, account) DO UPDATE SET nickname = excluded.nickname, updated_at = excluded.updated_at";
/// Keeps at most 64 newest nicknames per (issuer, subject, provider).
pub const TRIM_ACCOUNT_NICKNAMES: &str = "DELETE FROM connection_account_nicknames WHERE issuer = ?1 AND subject = ?2 AND provider = ?3 AND account NOT IN (SELECT account FROM connection_account_nicknames WHERE issuer = ?1 AND subject = ?2 AND provider = ?3 ORDER BY updated_at DESC LIMIT 64)";
/// Removes one account's nickname: (issuer, subject, provider, account).
pub const DELETE_ACCOUNT_NICKNAME: &str = "DELETE FROM connection_account_nicknames WHERE issuer = ? AND subject = ? AND provider = ? AND account = ?";
/// Removes all nicknames at a provider (whole-provider disconnect): (issuer, subject, provider).
pub const DELETE_PROVIDER_NICKNAMES: &str = "DELETE FROM connection_account_nicknames WHERE issuer = ? AND subject = ? AND provider = ?";
/// Reads a user's account nicknames: (issuer, subject) → (provider, account, nickname).
pub const ACCOUNT_NICKNAMES: &str = "SELECT provider, account, nickname FROM connection_account_nicknames WHERE issuer = ? AND subject = ?";
/// Owner-chosen default account for a multi-account provider:
/// (issuer, subject, provider, account, updated_at).
pub const SET_ACCOUNT_DEFAULT: &str = "INSERT INTO connection_account_defaults (issuer, subject, provider, account, updated_at) VALUES (?, ?, ?, ?, ?) ON CONFLICT (issuer, subject, provider) DO UPDATE SET account = excluded.account, updated_at = excluded.updated_at";
/// Clears a provider's default when it matches a disconnected/cleared account:
/// (issuer, subject, provider, account).
pub const DELETE_ACCOUNT_DEFAULT: &str = "DELETE FROM connection_account_defaults WHERE issuer = ? AND subject = ? AND provider = ? AND account = ?";
/// Clears a provider's default whole: (issuer, subject, provider).
pub const DELETE_PROVIDER_DEFAULT: &str = "DELETE FROM connection_account_defaults WHERE issuer = ? AND subject = ? AND provider = ?";
/// Reads a user's chosen default accounts: (issuer, subject) → (provider, account).
pub const ACCOUNT_DEFAULTS: &str = "SELECT provider, account FROM connection_account_defaults WHERE issuer = ? AND subject = ?";
/// An import sent to Pipes (FIN-588), written in the turn it is sent,
/// before it goes: (issuer, subject, until) → its id. `until` is
/// `IMPORT_HELD_MS` from now, past which it may no longer land. Pipes'
/// known answer deletes it (`IMPORT_KNOWN`); an unknown one keeps it at
/// least `UNCERTAIN_HOLD_MS` from then (`IMPORT_UNKNOWN`). A restart of the
/// Registry, which forgets what `Finishing` held, keeps it too: a wipe
/// waits while one of the person's is kept (`IMPORTS_HELD`).
pub const IMPORT_SENT: &str = "INSERT INTO connection_imports (issuer, subject, until) VALUES (?, ?, ?) RETURNING id";
/// An import Pipes answered with a known outcome (it imported, or was
/// refused): it lands no later. (id)
pub const IMPORT_KNOWN: &str = "DELETE FROM connection_imports WHERE id = ?";
/// An import answered with no known outcome (a timeout, a 5xx, an error):
/// kept until `UNCERTAIN_HOLD_MS` from its end, or its `until`, the later.
/// (until, id)
pub const IMPORT_UNKNOWN: &str = "UPDATE connection_imports SET until = MAX(until, ?) WHERE id = ?";
/// The imports that may no longer land, gone (now): each import sent
/// first ends these, so the table holds only the last `IMPORT_HELD_MS`'.
pub const IMPORTS_PAST: &str = "DELETE FROM connection_imports WHERE until <= ?";
/// How many imports of a WorkOS user's may still land at Pipes: (issuer,
/// subject, now).
pub const IMPORTS_HELD: &str = "SELECT COUNT(*) AS n FROM connection_imports WHERE issuer = ? AND subject = ? AND until > ?";
/// How many imports of any of a person's WorkOS users may still land at
/// Pipes: (identity, now).
pub const IDENTITY_IMPORTS_HELD: &str = "SELECT COUNT(*) AS n FROM connection_imports WHERE (issuer, subject) IN (SELECT issuer, subject FROM subjects WHERE identity = ?) AND until > ?";
/// How long an import sent may land at Pipes, should no answer say: the
/// longest it is under way (`DECIDE_WAIT_MS`, more than its at most three
/// calls to Pipes, each within the vendor's 30 s), then the while one
/// whose outcome is unknown may still land (`UNCERTAIN_HOLD_MS`).
pub const IMPORT_HELD_MS: i64 = crate::connection_accounts::DECIDE_WAIT_MS + crate::connection_accounts::UNCERTAIN_HOLD_MS;

/// Which account key (if any) must record a monotonic replacement watermark
/// BEFORE sending an import to custody so that even a lost reply or Registry
/// restart after custody commits cannot leave an old app grant vending the
/// replaced account once `IMPORT_HELD_MS` expires.
///
/// - Single-account providers (`import: None`): always `Some("")` (no verified
///   continuity identifier).
/// - Multi-account `Reauthorize(id)`: `None` only when both `previous_identifier`
///   and `new_identifier` are present and identical; otherwise `Some(id)`.
/// - Multi-account `Compatibility` / `Add`: `None` (adds a brand-new account).
pub fn pre_import_invalidation<'a>(
    import: Option<&'a crate::connection_accounts::Import>,
    previous_identifier: Option<&str>,
    new_identifier: Option<&str>,
) -> Option<&'a str> {
    use crate::connection_accounts::Import;
    match import {
        None => Some(""),
        Some(Import::Reauthorize(id)) => {
            let same_account = previous_identifier.is_some() && previous_identifier == new_identifier;
            if same_account { None } else { Some(id.as_str()) }
        }
        Some(Import::Compatibility | Import::Add) => None,
    }
}
const RESERVED: &[&str] = &["client_id", "redirect_uri", "response_type", "scope", "state", "code_challenge", "code_challenge_method", "code", "code_verifier", "client_secret"];

fn token(s: &str, max: usize) -> bool {
    (1..=max).contains(&s.len()) && s.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

/// Whether `t` is a token a grant may hold (`tokens_of`'s rule):
/// printable, no space, at most `TOKEN_MAX_BYTES`.
pub fn token_ok(t: &str) -> bool {
    token(t, TOKEN_MAX_BYTES)
}

/// A grant's `scope` as its provider joined it (`joined`, a space or a
/// comma), held to what a grant may hold and spelled as its row spells
/// them (`named`: `scopes_named`); none, an unbounded list.
pub fn granted_scopes(scope: &str, joined: &str, named: &[String]) -> Option<Vec<String>> {
    if scope.len() > SCOPES_MAX * (SCOPE_MAX_BYTES + 1) {
        return None;
    }
    let split = if joined.is_empty() { " " } else { joined };
    bounded(scope.split(split).filter(|s| !s.is_empty()).map(str::to_string).collect()).map(|s| spelled_as_asked(s, named))
}

pub fn check(o: &ConnectionOAuth) -> Result<(), String> {
    catalog::row_url(&o.authorize, true)?;
    catalog::row_url(&o.exchange, true)?;
    let a = url::Url::parse(&o.authorize).expect("checked");
    let e = url::Url::parse(&o.exchange).expect("checked");
    if a.query_pairs().any(|(k, _)| RESERVED.contains(&k.as_ref())) || e.query().is_some() {
        return Err("OAuth endpoints must not supply protocol parameters; exchange has no query".into());
    }
    // a provider's own spelling: scopes in `scope` or a `*_scope` of its
    // own, never the authorize URL's, joined by a space or a comma that no
    // scope holds (one that did would ask for two)
    if let Some(f) = &o.format {
        let own = f.scope_param == "scope" || f.scope_param.strip_suffix("_scope").is_some_and(|p| (1..=24).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_lowercase()));
        if !own || a.query_pairs().any(|(k, _)| k == f.scope_param.as_str()) {
            return Err(format!("{:?} is no parameter to ask for scopes in: `scope`, or ^[a-z]{{1,24}}_scope$, and not the authorize URL's own", f.scope_param));
        }
        if ![" ", ","].contains(&f.scopes_joined.as_str()) {
            return Err("scopes are joined by a space or a comma".into());
        }
        if f.scopes_joined == "," && o.access.grants().flat_map(|g| &g.scopes).any(|s| s.contains(',')) {
            return Err("a scope joined by commas holds none".into());
        }
        let field = |s: &str, max: usize| (1..=max).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
        if !f.grant_at.as_deref().is_none_or(|g| field(g, 64)) || !f.token_type.as_deref().is_none_or(|t| field(t, 32)) {
            return Err("a grant's field and its token type are each ^[a-z_]+$ (64 and 32 at most)".into());
        }
    }
    if let Some(r) = &o.revoke {
        catalog::row_url(r, true)?;
        if url::Url::parse(r).expect("checked").query().is_some() {
            return Err("the revocation endpoint has no query: the token is its form's".into());
        }
    }
    if let Some(i) = &o.install {
        catalog::row_url(i, true)?;
        if url::Url::parse(i).expect("checked").query_pairs().any(|(k, _)| k == "client_id") {
            return Err("the install page names no client_id: it is the deployment's, added to its query".into());
        }
    }
    let bounded = |g: &Grant| (1..=SCOPES_MAX).contains(&g.scopes.len()) && g.scopes.iter().all(|s| token(s, SCOPE_MAX_BYTES) && !s.contains(['"', '\\']));
    let any = o.access.read.is_some() || o.access.write.is_some();
    if !token(&o.client_id, 256) || !any || !o.access.read.as_ref().is_none_or(bounded) || !o.access.write.as_ref().is_none_or(bounded) {
        return Err("a connection needs a client id, at least one access (read, write, or both), and 1–32 bounded OAuth scopes for each".into());
    }
    if let (Some(read), Some(write)) = (&o.access.read, &o.access.write) {
        if !write.scopes.iter().any(|s| !identity(s) && !read.scopes.contains(s)) {
            return Err("its write access asks for a scope its read access does not: that scope is how a grant of read and write is told from one of read only (a provider offering one access names it alone)".into());
        }
    }
    Ok(())
}

/// What a grant of `granted` lets its agents do: read only while every
/// scope it holds, but signing in, is one read only asks for; else read
/// and write. A scope its row does not name now (one an earlier row asked
/// for, or one the provider added) is never taken for reading. So it is
/// what the person picked as they connected, unless they left every write
/// scope unticked, or a reconnect as read only kept an earlier grant's (a
/// provider that keeps what was granted before: Google's
/// `include_granted_scopes`): it is said as the grant holds it. None where
/// the row names write alone (its provider has no read-only scope): there
/// is no access to tell, only its provider user's permissions.
pub fn access_of(o: &ConnectionOAuth, granted: &[String]) -> Option<ConnectionAccess> {
    let read = o.access.read.as_ref()?;
    Some(match granted.iter().all(|s| identity(s) || read.scopes.contains(s)) {
        true => ConnectionAccess::Read,
        false => ConnectionAccess::Write,
    })
}

/// The provider's page a person is sent to, asking for what `grant` (the
/// access they picked, `Access::of`) asks, as its row says the provider
/// spells scopes (`format`; RFC 6749's `scope`, a space, else).
pub fn authorize_url(o: &ConnectionOAuth, grant: &Grant, callback: &str, challenge: &str, state: &str) -> String {
    let mut u = url::Url::parse(&o.authorize).expect("catalog checked");
    let (param, joined) = o.format.as_ref().map_or(("scope", " "), |f| (f.scope_param.as_str(), f.scopes_joined.as_str()));
    u.query_pairs_mut().append_pair("client_id", &o.client_id).append_pair("redirect_uri", callback)
        .append_pair("response_type", "code").append_pair(param, &grant.scopes.join(joined))
        .append_pair("state", state).append_pair("code_challenge", challenge).append_pair("code_challenge_method", "S256");
    u.into()
}

/// The provider's page where an admin installs the client's app in their
/// account (its row's `install`), before anyone there connects: its
/// query with the client's id. None where the row names none.
pub fn install_url(o: &ConnectionOAuth) -> Option<String> {
    let mut u = url::Url::parse(o.install.as_deref()?).expect("catalog checked");
    u.query_pairs_mut().append_pair("client_id", &o.client_id);
    Some(u.into())
}

/// What an attempt under way keeps of its row's authorization, hashed
/// (the cell's `begin_connection`), so a callback after the row changed
/// under it finishes nothing: its `connection_oauth` as JSON, but for its
/// install page, which neither the authorization nor the exchange reads.
/// A row's install page, named or changed by a deploy, leaves an attempt
/// begun before it to finish, and a row that names none hashes as it did
/// before the field was.
pub fn fingerprint(o: &ConnectionOAuth) -> String {
    serde_json::to_string(&ConnectionOAuth { install: None, ..o.clone() }).expect("OAuth config serializes")
}

/// A provider sees this same URI at authorization and exchange. When a
/// preview uses a shared callback the provider gets a routing ticket as
/// state. The browser cookie and the pending row keep the original state.
pub struct Callback {
    pub uri: String,
    pub shared: bool,
}

impl Callback {
    pub fn new(platform: &str, provider: &str, shared: Option<&str>) -> Self {
        match shared {
            Some(uri) => Self { uri: uri.to_string(), shared: true },
            None => Self { uri: format!("{platform}/api/connections/{provider}/callback"), shared: false },
        }
    }

    /// Keep existing direct attempts readable. A switch to or from a
    /// shared URI while the browser is away invalidates the attempt.
    pub fn fingerprint(&self, o: &ConnectionOAuth) -> String {
        let row = fingerprint(o);
        if self.shared { format!("{}\n{row}", self.uri) } else { row }
    }
}

pub fn exchange_form(o: &ConnectionOAuth, callback: &str, code: &str, verifier: &str, secret: &str) -> String {
    url::form_urlencoded::Serializer::new(String::new()).append_pair("grant_type", "authorization_code")
        .append_pair("client_id", &o.client_id).append_pair("client_secret", secret).append_pair("redirect_uri", callback)
        .append_pair("code", code).append_pair("code_verifier", verifier).finish()
}

/// A code exchange as its row's client authenticates (`ClientAuth`): its
/// `Authorization` header, and its form. In the body, no header and
/// `exchange_form`'s; with HTTP Basic, the header
/// (`client_authorization`) and a form that names neither its id nor its
/// secret: a request authenticates one way (RFC 6749 §2.3.1).
pub fn exchange(o: &ConnectionOAuth, auth: ClientAuth, callback: &str, code: &str, verifier: &str, secret: &str) -> (Option<String>, String) {
    match auth {
        ClientAuth::Post => (None, exchange_form(o, callback, code, verifier, secret)),
        ClientAuth::Basic => {
            let form = url::form_urlencoded::Serializer::new(String::new()).append_pair("grant_type", "authorization_code")
                .append_pair("redirect_uri", callback).append_pair("code", code).append_pair("code_verifier", verifier).finish();
            (client_authorization(auth, &o.client_id, secret), form)
        }
    }
}

/// The `Authorization` header a connection's client authenticates with,
/// at its code exchange and at a revocation, where its row says HTTP Basic
/// (`ClientAuth::Basic`): its id and secret, each form-encoded, joined by
/// a colon and said in base64 (RFC 6749 §2.3.1 and its Appendix B; an id
/// or a secret of letters, digits and `-._` is left as it is, which every
/// such provider's are). None where its row puts them in the body.
pub fn client_authorization(auth: ClientAuth, client_id: &str, secret: &str) -> Option<String> {
    use base64::Engine;
    let encoded = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
    (auth == ClientAuth::Basic).then(|| format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", encoded(client_id), encoded(secret)))))
}

/// A revocation's form (RFC 7009 §2.1; Google documents `token` alone).
pub fn revoke_form(token: &str) -> String {
    url::form_urlencoded::Serializer::new(String::new()).append_pair("token", token).finish()
}

/// The scopes that only sign a person in, or keep them signed in: OpenID
/// Connect's `openid`, `email`, `profile` and `offline_access` (a refresh
/// token: OpenID Connect Core 11, which Microsoft and Atlassian ask for by
/// that name), Google's long names for `email` and `profile`, and Slack's
/// `identify`, which it adds beside any user scope and names in a renewal's
/// answer (docs.slack.dev, reference/scopes/identify, read 2026-11-29). A
/// provider grants them beside whatever else the person allows (Google's
/// granular consent offers no box for them; Microsoft may leave
/// `offline_access` out of its answer's `scope`), so a grant of these alone
/// lets an agent do nothing (`tokens_of` refuses it), none is ever missing, and
/// none tells an access.
pub const IDENTITY_SCOPES: [&str; 7] = ["openid", "email", "profile", "offline_access", "identify", "https://www.googleapis.com/auth/userinfo.email", "https://www.googleapis.com/auth/userinfo.profile"];

fn identity(scope: &str) -> bool {
    IDENTITY_SCOPES.contains(&scope)
}

/// A grant's scopes, held as a grant may hold them: 1 to `SCOPES_MAX`
/// bounded tokens.
fn bounded(scopes: Vec<String>) -> Option<Vec<String>> {
    ((1..=SCOPES_MAX).contains(&scopes.len()) && scopes.iter().all(|s| token(s, SCOPE_MAX_BYTES))).then_some(scopes)
}

/// Tokens are deliberately not Debug. Errors contain no vendor response.
/// A refresh token is required: never import a short-lived grant.
pub struct Tokens {
    access: String,
    refresh: String,
    /// The access token's lifetime in seconds; None where the token
    /// endpoint named none (`expires_at`).
    pub expires_in: Option<u32>,
    scopes: Vec<String>,
    /// What Pipes keeps of the grant's answer, on an import that makes an
    /// account (`import_metadata`, `kept`).
    metadata: Option<Value>,
}

/// Why a token endpoint's answer is not imported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// No bounded bearer grant with a refresh token.
    Invalid,
    /// A grant of nothing the row asks for beyond signing in: the person
    /// left every other box unticked.
    NoScopes,
}

/// Every scope a row names, of either access: what a grant's answer is
/// read against (`spelled_as_asked`), whichever access was asked for.
pub fn scopes_named(o: &ConnectionOAuth) -> Vec<String> {
    let mut named: Vec<String> = vec![];
    for s in o.access.grants().flat_map(|g| g.scopes.iter()) {
        if !named.contains(s) {
            named.push(s.clone());
        }
    }
    named
}

/// A token endpoint's answer as RFC 6749 §5.1 spells a grant (what
/// `tokens_of` reads), as its row says its provider answers one
/// (`format`): the field that holds it, its token type, and its scopes'
/// joiner. A provider of its own format names what it granted: never RFC
/// 6749's default of what was asked. None: no such grant (Slack's
/// `ok: false`, its bot's token alone, or one naming no scope), so
/// nothing is imported.
pub fn answered(o: &ConnectionOAuth, answer: &Value) -> Option<Value> {
    let Some(f) = &o.format else { return Some(answer.clone()) };
    let mut grant = match &f.grant_at {
        None => answer.clone(),
        Some(at) => answer.get(at).filter(|g| g.is_object())?.clone(),
    };
    let scope = grant.get("scope")?.as_str()?.to_string();
    if let Some(t) = &f.token_type {
        if !grant["token_type"].as_str().is_some_and(|g| g.eq_ignore_ascii_case(t)) {
            return None;
        }
        grant["token_type"] = json!("Bearer");
    }
    if f.scopes_joined == "," {
        grant["scope"] = json!(scope.replace(',', " "));
    }
    Some(grant)
}

/// A token endpoint's answer as the grant to import, or why it is none.
/// Its scopes are spelled as `named` (the row's every scope,
/// `scopes_named`) spells them, where the provider answered them another
/// way.
pub fn tokens_of(answer: &Value, requested: &[String], named: &[String]) -> Result<Tokens, Refused> {
    use Refused::Invalid;
    let access = answer["access_token"].as_str().filter(|s| token(s, TOKEN_MAX_BYTES)).ok_or(Invalid)?;
    let refresh = answer["refresh_token"].as_str().filter(|s| token(s, TOKEN_MAX_BYTES)).ok_or(Invalid)?;
    if !answer["token_type"].as_str().ok_or(Invalid)?.eq_ignore_ascii_case("bearer") { return Err(Invalid); }
    // RFC 6749 §5.1 only recommends `expires_in` (Salesforce never names
    // it); named, it must be a lifetime
    let expires_in = match answer.get("expires_in") {
        None => None,
        Some(s) => Some(s.as_u64().filter(|s| (1..=86_400).contains(s)).ok_or(Invalid)? as u32),
    };
    // RFC 6749: omitted scope means the requested scope. A partial grant is
    // kept: the person may untick what they will not allow (Google's
    // granular consent), and Pipes holds exactly what the provider granted.
    let scopes = match answer.get("scope") {
        None => requested.to_vec(),
        Some(s) => {
            let s = s.as_str().filter(|s| s.len() <= SCOPES_MAX * (SCOPE_MAX_BYTES + 1)).ok_or(Invalid)?;
            spelled_as_asked(bounded(s.split(' ').map(str::to_string).collect()).ok_or(Invalid)?, named)
        }
    };
    if requested.iter().any(|s| !identity(s)) && !scopes.iter().any(|s| !identity(s) && requested.contains(s)) {
        return Err(Refused::NoScopes);
    }
    Ok(Tokens { access: access.into(), refresh: refresh.into(), expires_in, scopes, metadata: None })
}

/// A grant's scopes, each spelled as its row names it (`named`: the row's
/// every scope) where the provider answered it another way (Microsoft may
/// answer `https://graph.microsoft.com/Mail.Read` as `Mail.Read`, or lower
/// case): as named exactly, else the one scope named so without regard to
/// case, else the one scope named as a URL whose last segment it is. Two
/// such, or none, and it stays as answered: never guessed. One answered twice
/// so is kept once. Whatever reads the grant after (its import, `missing`,
/// `access_of`) reads the row's own spelling.
fn spelled_as_asked(granted: Vec<String>, named: &[String]) -> Vec<String> {
    let last = |r: &str| r.contains("://").then(|| r.rsplit('/').next().unwrap_or(r).to_string());
    let mut spelled: Vec<String> = vec![];
    for g in granted {
        // each step decides when it finds one or more: one is the name, more
        // is a tie, kept as answered; the next step looks only where none
        let by_case: Vec<&String> = named.iter().filter(|r| r.eq_ignore_ascii_case(&g)).collect();
        let by_last: Vec<&String> = named.iter().filter(|r| last(r).is_some_and(|s| s.eq_ignore_ascii_case(&g))).collect();
        let s = if named.contains(&g) {
            g
        } else if !by_case.is_empty() {
            if by_case.len() == 1 { by_case[0].clone() } else { g }
        } else if by_last.len() == 1 {
            by_last[0].clone()
        } else {
            g
        };
        if !spelled.contains(&s) {
            spelled.push(s);
        }
    }
    spelled
}

/// What a connection's row asks for that its grant lacks, in the row's
/// order: each requested scope not granted, never a sign-in one. Settings
/// names them, and offers a reconnect to add them.
pub fn missing(requested: &[String], granted: &[String]) -> Vec<String> {
    requested.iter().filter(|s| !identity(s) && !granted.contains(s)).cloned().collect()
}

/// The scopes a connected account holds, as Pipes says of it (its
/// `scopes`, which the import set: `Tokens::import_body`), held to what a
/// grant may hold. None: it names none, or an unbounded list, so nothing
/// is said to be missing.
pub fn pipes_scopes(account: &Value) -> Option<Vec<String>> {
    let scopes = account["scopes"].as_array()?.iter().map(|s| s.as_str().map(str::to_string)).collect::<Option<Vec<_>>>()?;
    bounded(scopes)
}

impl Tokens {
    /// These tokens, with what Pipes is to keep of their answer
    /// (`import_metadata`) when an import makes their account.
    pub fn keeping(self, metadata: Option<Value>) -> Tokens {
        Tokens { metadata, ..self }
    }

    /// What Pipes is to keep of their answer, on an import that makes an
    /// account (WorkOS takes `metadata` on create alone).
    pub fn metadata(&self) -> Option<&Value> {
        self.metadata.as_ref()
    }

    /// When the access token expires, for Pipes (`import_body`), given the
    /// time now: its lifetime from now, or, where the token endpoint named
    /// none, now, so Pipes refreshes it before its first use.
    pub fn expires_at(&self, now_ms: i64) -> String {
        crate::export::rfc3339(now_ms + i64::from(self.expires_in.unwrap_or(0)) * 1000)
    }

    /// These tokens as a Vault keeps them (a self-hosted box's custody:
    /// `held_connections`), landed as `import`, labeled `label`, the
    /// provider's account `identifier`.
    pub fn held(&self, import: &crate::connection_accounts::Import, label: Option<&str>, identifier: Option<&str>) -> crate::held_connections::HeldImport {
        crate::held_connections::HeldImport {
            import: import.into(),
            grant: crate::held_connections::Grant { access: self.access.clone(), refresh: self.refresh.clone() },
            expires_in: self.expires_in,
            scopes: self.scopes.clone(),
            label: label.map(str::to_string),
            identifier: identifier.map(str::to_string),
            metadata: self.metadata.clone(),
        }
    }

    /// WorkOS's documented connected-account import/update body. `account`
    /// is its label (`account_label`); `null` clears an earlier account's
    /// on an update.
    pub fn import_body(&self, expires_at: &str, account: Option<&str>) -> Value {
        json!({ "access_token": self.access, "refresh_token": self.refresh, "expires_at": expires_at, "scopes": self.scopes, "state": "connected", "account_display_name": account })
    }
}

/// Whose connection an attempt is: a WorkOS user's (`issuer`, `subject`)
/// account at `provider`, as its pending row names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub issuer: String,
    pub subject: String,
    pub provider: String,
}

/// The callbacks past their pending row (`TAKE_PENDING` spent it) and not
/// yet answered, which a disconnect fences (`fence`) as it ends the rows
/// still pending (`FENCE_PENDING`), so that no attempt begun before it
/// connects the account after it. One still exchanging its code is
/// cancelled: `may_import` says no, and it imports nothing (the grant its
/// exchange made is not revoked: the provider's revocation ends its whole
/// grant to the client, a newer connect's with it, and this one's tokens
/// are kept nowhere). One importing refuses the fence instead, since what
/// it sent Pipes cannot be called back, and a delete after it could as
/// well remove a newer connect's. An import that answered with no known
/// outcome is no longer under way, and the lasting fence (`FENCE`) holds
/// against it should it land later.
/// A wipe (`fence_all`) also waits that import out, by its row
/// (`IMPORT_SENT`), so a wipe lists the person's accounts only once it
/// landed or never will (FIN-588).
/// The Registry keeps it in memory, not a table: each finish runs inside
/// the Registry and ends with it, so the one a restart starts has none
/// under way; an import it sent before is kept by its row. It holds one
/// entry per finish under way, each gone at its answer (an exchange and an
/// import, each within its vendor's timeout).
#[derive(Debug, Default)]
pub struct Finishing {
    next: u64,
    under_way: Vec<Finish>,
}

#[derive(Debug)]
struct Finish {
    id: u64,
    account: Account,
    step: Step,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Exchanging,
    /// A fence came while it exchanged: it imports nothing.
    Cancelled,
    Importing,
}

/// A fence refused: a callback is importing into the account now, which
/// the person's next disconnect, once it answers, fences.
#[derive(Debug, PartialEq, Eq)]
pub struct Importing;

impl Finishing {
    /// A callback that just spent its pending row, under way: its id, for
    /// `may_import` and `end`.
    pub fn begin(&mut self, account: Account) -> u64 {
        self.next += 1;
        self.under_way.push(Finish { id: self.next, account, step: Step::Exchanging });
        self.next
    }

    /// Whether callback `id` may import now: no fence came since it began.
    /// From a yes it is importing, and each fence of its account is
    /// refused until it `end`s.
    pub fn may_import(&mut self, id: u64) -> bool {
        let f = self.under_way.iter_mut().find(|f| f.id == id).expect("a callback asks while it is under way");
        assert!(f.step != Step::Importing, "a callback imports once");
        let may = f.step == Step::Exchanging;
        if may {
            f.step = Step::Importing;
        }
        may
    }

    /// Callback `id` answered, whatever it answered.
    pub fn end(&mut self, id: u64) {
        let before = self.under_way.len();
        self.under_way.retain(|f| f.id != id);
        assert_eq!(self.under_way.len() + 1, before, "a callback ends once");
    }

    /// A disconnect of `account`: each of its callbacks still exchanging
    /// is cancelled (how many), unless one is importing, which refuses the
    /// fence and changes nothing. Another account's are left as they are.
    pub fn fence(&mut self, account: &Account) -> Result<usize, Importing> {
        if self.under_way.iter().any(|f| f.account == *account && f.step == Step::Importing) {
            return Err(Importing);
        }
        let mut cancelled = 0;
        for f in self.under_way.iter_mut().filter(|f| f.account == *account && f.step == Step::Exchanging) {
            f.step = Step::Cancelled;
            cancelled += 1;
        }
        Ok(cancelled)
    }

    /// A wipe's fence (FIN-588; `wipe_connections`) of each of a person's
    /// `accounts` at once, all or none: refused, nothing cancelled, while
    /// any of them imports, or `held` imports of their WorkOS user's may
    /// still land at Pipes (`IMPORTS_HELD`: sent, and not known to have
    /// answered, before a restart too); else each callback exchanging at
    /// any of them cancelled (how many). Once it answers, no callback begun
    /// before it lands at Pipes after the wipe lists their accounts there
    /// (a new one needs a live session, which the wipe's begin ended).
    pub fn fence_all(&mut self, accounts: &[Account], held: u64) -> Result<usize, Importing> {
        if held > 0 || self.under_way.iter().any(|f| f.step == Step::Importing && accounts.contains(&f.account)) {
            return Err(Importing);
        }
        let mut cancelled = 0;
        for a in accounts {
            cancelled += self.fence(a).expect("none of them imports");
        }
        Ok(cancelled)
    }
}

/// An account label, at most (an email address's longest).
pub const ACCOUNT_LABEL_MAX_BYTES: usize = 254;

/// Whether `label` is one a person may be shown as their account's: no
/// control character, nor one that reorders the text around it (a bidi
/// override or isolate, which could show another address than it is).
pub fn label_ok(label: &str) -> bool {
    let reorders = |c: char| matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    (1..=ACCOUNT_LABEL_MAX_BYTES).contains(&label.len()) && !label.chars().any(|c| c.is_control() || reorders(c))
}

/// The account a grant is for, as its person knows it: the email of the
/// OpenID Connect ID token the token endpoint answered beside the grant
/// (when the connection asks for `openid` and its provider's email scope,
/// Google's `https://www.googleapis.com/auth/userinfo.email`). Its
/// signature is not checked: it came straight from the provider's token
/// endpoint over TLS (OpenID Connect Core 3.1.3.7, step 6), it must name
/// this client as its audience, and the label is only ever shown to its
/// person, never trusted for access. None: no ID token, or no verified
/// email in it.
pub fn account_label(answer: &Value, client_id: &str) -> Option<String> {
    let claims = id_claims(answer, client_id)?;
    // some providers send the boolean as a string
    if claims["email_verified"] == false || claims["email_verified"] == "false" {
        return None;
    }
    claims["email"].as_str().filter(|e| label_ok(e)).map(str::to_string)
}

/// The provider account a grant is for, as the provider tells its
/// accounts apart: the `sub` of the same ID token (`account_label`'s, for
/// this client), the account's for good (an email may change). Where a
/// person connects several accounts it is the Pipes account's
/// `account_identifier`, so a grant of one already connected reauthorizes
/// it (`connection_accounts::import_of`). None: no ID token, or no `sub`.
pub fn account_identifier(answer: &Value, client_id: &str) -> Option<String> {
    id_claims(answer, client_id)?["sub"].as_str().filter(|s| crate::connection_accounts::identifier_ok(s)).map(str::to_string)
}

/// What Pipes keeps of a grant's answer for a connection's account host
/// (WorkOS' import `metadata`): the field its row names (Salesforce's
/// `instance_url`), when it names a host under the row's suffix
/// (`AccountHost::of_metadata`). None: it names none such, and the account
/// gets its host from Pipes' next refresh, if any.
pub fn import_metadata(answer: &Value, a: &catalog::AccountHost) -> Option<Value> {
    a.of_metadata(answer)?;
    let mut m = serde_json::Map::new();
    m.insert(a.metadata.clone(), answer[&a.metadata].clone());
    Some(Value::Object(m))
}

/// The claims of the ID token beside a grant, when it names this client
/// as its audience (OpenID Connect Core 3.1.3.7, step 6: straight from
/// the token endpoint over TLS, so its signature is not checked).
fn id_claims(answer: &Value, client_id: &str) -> Option<Value> {
    use base64::Engine;
    let id_token = answer["id_token"].as_str().filter(|t| t.len() <= TOKEN_MAX_BYTES)?;
    let payload = id_token.split('.').nth(1)?;
    let claims: Value = serde_json::from_slice(&base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?).ok()?;
    let ours = claims["aud"] == client_id || claims["aud"].as_array().is_some_and(|a| a.iter().any(|x| x == client_id));
    ours.then_some(claims)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `tokens_of`, read against what was asked alone: an answer that
    /// spells its scopes as its row does.
    fn tokens(answer: &Value, requested: &[String]) -> Result<Tokens, Refused> {
        tokens_of(answer, requested, requested)
    }

    fn config() -> ConnectionOAuth {
        let grant = |scopes: &[&str]| Grant { scopes: scopes.iter().map(|s| s.to_string()).collect() };
        let access = catalog::Access { read: Some(grant(&["mail.read", "files.read"])), write: Some(grant(&["mail.read", "mail.send", "files.read"])) };
        ConnectionOAuth { authorize: "https://accounts.example/authorize?access_type=offline&prompt=consent".into(), exchange: "https://accounts.example/token".into(), client_id: "client".into(), access, revoke: None, format: None, install: None }
    }

    fn id_token(claims: Value) -> Value {
        use base64::Engine;
        let b64 = |v: &Value| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string());
        json!({ "id_token": format!("{}.{}.signature", b64(&json!({ "alg": "RS256" })), b64(&claims)) })
    }

    #[test]
    fn an_account_label_is_a_verified_email_of_an_id_token_for_this_client() {
        let good = json!({ "aud": "client", "email": "me@example.com", "email_verified": true });
        assert_eq!(account_label(&id_token(good.clone()), "client").as_deref(), Some("me@example.com"));
        assert_eq!(account_label(&id_token(json!({ "aud": ["other", "client"], "email": "me@example.com" })), "client").as_deref(), Some("me@example.com"), "an audience list naming this client");
        let unlabeled = |claims: Value| account_label(&id_token(claims), "client").is_none();
        assert!(unlabeled(json!({ "aud": "another-client", "email": "me@example.com" })), "another client's token");
        assert!(unlabeled(json!({ "email": "me@example.com" })), "no audience");
        assert!(unlabeled(json!({ "aud": "client", "email": "me@example.com", "email_verified": false })), "an unverified email");
        assert!(unlabeled(json!({ "aud": "client", "email": "me@example.com", "email_verified": "false" })), "an unverified email, as a string");
        assert!(unlabeled(json!({ "aud": "client", "email": "moc.elpmaxe@\u{202e}me" })), "a bidi override");
        assert!(unlabeled(json!({ "aud": "client", "email": "me\u{2066}@example.com" })), "a bidi isolate");
        assert!(unlabeled(json!({ "aud": "client", "email": "" })), "an empty email");
        assert!(unlabeled(json!({ "aud": "client", "email": "me\n@example.com" })), "a control character");
        assert!(unlabeled(json!({ "aud": "client", "email": format!("{}@example.com", "x".repeat(ACCOUNT_LABEL_MAX_BYTES)) })), "too long");
        assert!(unlabeled(json!({ "aud": "client", "email": 7 })), "not a string");
        for answer in [json!({}), json!({ "id_token": "not-a-jwt" }), json!({ "id_token": "a.!!!.c" }), json!({ "id_token": 1 }), json!({ "id_token": format!("a.{}.c", "x".repeat(TOKEN_MAX_BYTES)) })] {
            assert!(account_label(&answer, "client").is_none(), "{answer}");
        }
    }

    #[test]
    fn an_account_identifier_is_the_sub_of_an_id_token_for_this_client() {
        let of = |claims: Value| account_identifier(&id_token(claims), "client");
        assert_eq!(of(json!({ "aud": "client", "sub": "110248495921238986420", "email": "me@example.com" })).as_deref(), Some("110248495921238986420"));
        assert_eq!(of(json!({ "aud": ["other", "client"], "sub": "1102" })).as_deref(), Some("1102"), "an audience list naming this client");
        assert_eq!(of(json!({ "aud": "client", "sub": "1102", "email_verified": false })).as_deref(), Some("1102"), "an unverified email does not change whose account it is");
        assert!(of(json!({ "aud": "another-client", "sub": "1102" })).is_none(), "another client's token");
        assert!(of(json!({ "aud": "client" })).is_none(), "no sub");
        for bad in [json!(""), json!("a b"), json!(7), json!("x".repeat(256))] {
            assert!(of(json!({ "aud": "client", "sub": bad })).is_none(), "{bad}");
        }
        assert!(account_identifier(&json!({}), "client").is_none(), "no ID token");
    }

    #[test]
    fn a_revocation_endpoint_is_checked_as_the_others_and_absent_from_the_config_hash() {
        let mut o = config();
        let without = serde_json::to_string(&o).unwrap();
        assert!(!without.contains("revoke"), "a row without one hashes as it did before revocation was offered");
        o.revoke = Some("https://accounts.example/revoke".into());
        assert!(check(&o).is_ok());
        for bad in ["http://attacker.example/revoke", "https://accounts.example/revoke?token=fixed", "not a url"] {
            o.revoke = Some(bad.into());
            assert!(check(&o).is_err(), "{bad}");
        }
        let form: std::collections::BTreeMap<_, _> = url::form_urlencoded::parse(revoke_form("a+b/c=").as_bytes()).into_owned().collect();
        assert_eq!(form, std::collections::BTreeMap::from([("token".to_string(), "a+b/c=".to_string())]));
    }

    /// Goal: a client that authenticates with HTTP Basic (its row's
    /// `client_auth`: RFC 6749 §2.3.1, as Zoom's, Airtable's, Xero's and
    /// Notion's token endpoints ask) sends its id and secret in the header
    /// alone, each form-encoded first; in the body, an exchange is the
    /// form it always was, with no header.
    #[test]
    fn a_basic_client_authenticates_in_its_header_and_never_its_body() {
        use base64::Engine;
        let callback = "https://platform.example/api/connections/mail/callback";
        let fields = |form: &str| url::form_urlencoded::parse(form.as_bytes()).map(|(k, _)| k.into_owned()).collect::<std::collections::BTreeSet<_>>();
        let credentials = |header: Option<String>| {
            let header = header.expect("a Basic client's header");
            String::from_utf8(base64::engine::general_purpose::STANDARD.decode(header.strip_prefix("Basic ").expect("the Basic scheme")).expect("base64")).expect("text")
        };
        let mut o = config();
        let (header, form) = exchange(&o, ClientAuth::Post, callback, "c+/=&", "verifier", "fake-secret");
        assert_eq!((header, form.as_str()), (None, exchange_form(&o, callback, "c+/=&", "verifier", "fake-secret").as_str()), "in the body: no header, and the form as it was");
        assert_eq!(fields(&form), ["client_id", "client_secret", "code", "code_verifier", "grant_type", "redirect_uri"].map(String::from).into());
        assert_eq!(client_authorization(ClientAuth::Post, "client", "fake-secret"), None);

        let (header, form) = exchange(&o, ClientAuth::Basic, callback, "c+/=&", "verifier", "fake-secret");
        assert_eq!(credentials(header), "client:fake-secret");
        assert_eq!(fields(&form), ["code", "code_verifier", "grant_type", "redirect_uri"].map(String::from).into(), "one authentication method a request: neither its id nor its secret is the body's");
        assert!(!form.contains("fake-secret"));
        let sent: std::collections::BTreeMap<_, _> = url::form_urlencoded::parse(form.as_bytes()).into_owned().collect();
        assert_eq!((sent["grant_type"].as_str(), sent["redirect_uri"].as_str(), sent["code"].as_str(), sent["code_verifier"].as_str()), ("authorization_code", callback, "c+/=&", "verifier"));
        // each half form-encoded before they are joined, so a colon in an
        // id is never taken for the join
        o.client_id = "cli:ent".into();
        assert_eq!(credentials(exchange(&o, ClientAuth::Basic, callback, "code", "verifier", "s e/c+r=t").0), "cli%3Aent:s+e%2Fc%2Br%3Dt");
        assert_eq!(credentials(client_authorization(ClientAuth::Basic, "cli:ent", "s e/c+r=t")), "cli%3Aent:s+e%2Fc%2Br%3Dt");
    }

    #[test]
    fn the_durable_transaction_is_session_provider_bound_and_spent_once() {
        use rusqlite::{Connection, params};
        let db = Connection::open_in_memory().unwrap();
        for step in crate::migrate::REGISTRY.steps {
            db.execute_batch(step.sql).unwrap();
        }
        for (state, session, provider, expiry) in [("a", "session-a", "mail", 100), ("b", "session-b", "drive", 100), ("old", "session-a", "mail", 50)] {
            db.execute("INSERT INTO connection_signins (state, session, provider, issuer, subject, config, sealed, expires_at) VALUES (?, ?, ?, 'issuer', 'user', 'config', 'sealed', ?)", params![state, session, provider, expiry]).unwrap();
        }
        let take = |state: &str, session: &str, provider: &str, now: i64| {
            let mut q = db.prepare(TAKE_PENDING).unwrap();
            let taken = q.query(params![state, session, provider, now]).unwrap().next().unwrap().is_some();
            taken
        };
        assert!(!take("a", "session-b", "mail", 50), "another user/session cannot take it");
        assert!(!take("a", "another-session-a", "mail", 50), "same identity in another session is insufficient");
        assert!(!take("a", "session-a", "drive", 50), "another provider cannot take it");
        assert!(!take("old", "session-a", "mail", 50), "expiry is exclusive");
        assert!(take("a", "session-a", "mail", 50), "the correct attempt survives mismatches");
        assert!(!take("a", "session-a", "mail", 50), "replay has no transaction");
        assert!(take("b", "session-b", "drive", 50), "another person's transaction was untouched");
    }

    #[test]
    fn a_disconnect_ends_every_pending_attempt_at_its_account_and_no_other() {
        use rusqlite::{Connection, params};
        let db = Connection::open_in_memory().unwrap();
        for step in crate::migrate::REGISTRY.steps {
            db.execute_batch(step.sql).unwrap();
        }
        for (state, session, issuer, subject, provider) in [
            ("a1", "session-a", "issuer", "user-a", "mail"),
            ("a2", "another-session-a", "issuer", "user-a", "mail"),
            ("a-drive", "session-a", "issuer", "user-a", "drive"),
            ("b", "session-b", "issuer", "user-b", "mail"),
            ("a-elsewhere", "session-a", "another-issuer", "user-a", "mail"),
        ] {
            db.execute("INSERT INTO connection_signins (state, session, provider, issuer, subject, config, sealed, expires_at) VALUES (?, ?, ?, ?, ?, 'config', 'sealed', 100)", params![state, session, provider, issuer, subject]).unwrap();
        }
        let fence = |issuer: &str, subject: &str, provider: &str| db.execute(FENCE_PENDING, params![issuer, subject, provider]).unwrap();
        let take = |state: &str, session: &str, provider: &str| db.prepare(TAKE_PENDING).unwrap().query(params![state, session, provider, 50]).unwrap().next().unwrap().is_some();
        assert_eq!(fence("issuer", "user-a", "mail"), 2, "each of the account's sessions' attempts");
        assert!(!take("a1", "session-a", "mail") && !take("a2", "another-session-a", "mail"), "a callback after the disconnect has no transaction");
        assert_eq!(fence("issuer", "user-a", "mail"), 0, "a second disconnect finds none");
        assert!(take("a-drive", "session-a", "drive"), "the person's attempt at another provider is untouched");
        assert!(take("b", "session-b", "mail"), "another person's attempt at the provider is untouched");
        assert!(take("a-elsewhere", "session-a", "mail"), "another issuer's user is another account");
    }

    #[test]
    fn a_lasting_fence_stands_until_a_known_import_and_only_for_its_account() {
        use rusqlite::{Connection, params};
        let db = Connection::open_in_memory().unwrap();
        for step in crate::migrate::REGISTRY.steps {
            db.execute_batch(step.sql).unwrap();
        }
        let fenced = |issuer: &str, subject: &str| -> Vec<String> {
            let mut q = db.prepare(FENCED).unwrap();
            let mut providers: Vec<String> = q.query_map(params![issuer, subject], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
            providers.sort();
            providers
        };
        db.execute(FENCE, params!["issuer", "user-a", "mail", 10]).unwrap();
        db.execute(FENCE, params!["issuer", "user-a", "mail", 20]).unwrap();
        db.execute(FENCE, params!["issuer", "user-a", "drive", 30]).unwrap();
        assert_eq!(fenced("issuer", "user-a"), ["drive", "mail"], "a second disconnect keeps one fence, at its later time");
        assert_eq!(db.query_row("SELECT fenced_at FROM connection_fences WHERE provider = 'mail'", [], |r| r.get::<_, i64>(0)).unwrap(), 20);
        assert!(fenced("issuer", "user-b").is_empty() && fenced("another-issuer", "user-a").is_empty(), "another person's account is not fenced");
        assert_eq!(db.execute(UNFENCE, params!["issuer", "user-a", "mail"]).unwrap(), 1, "a known import lifts its provider's fence");
        assert_eq!(fenced("issuer", "user-a"), ["drive"], "and no other provider's");
        assert_eq!(db.execute(UNFENCE, params!["issuer", "user-a", "mail"]).unwrap(), 0);
    }

    #[test]
    fn an_accounts_fence_stands_for_its_identifier_alone_until_it_imports() {
        use rusqlite::{Connection, params};
        let db = Connection::open_in_memory().unwrap();
        for step in crate::migrate::REGISTRY.steps {
            db.execute_batch(step.sql).unwrap();
        }
        let fenced = |subject: &str| -> Vec<(String, String)> {
            let mut q = db.prepare(FENCED_ACCOUNTS).unwrap();
            let mut l: Vec<(String, String)> = q.query_map(params!["issuer", subject], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
            l.sort();
            l
        };
        let pair = |p: &str, i: &str| (p.to_string(), i.to_string());
        db.execute(FENCE_ACCOUNT, params!["issuer", "user-a", "mail", "sub-1", 10]).unwrap();
        db.execute(FENCE_ACCOUNT, params!["issuer", "user-a", "mail", "sub-1", 20]).unwrap();
        db.execute(FENCE_ACCOUNT, params!["issuer", "user-a", "mail", "sub-2", 30]).unwrap();
        db.execute(FENCE_ACCOUNT, params!["issuer", "user-a", "drive", "sub-1", 40]).unwrap();
        assert_eq!(fenced("user-a"), [pair("drive", "sub-1"), pair("mail", "sub-1"), pair("mail", "sub-2")], "one fence an identifier and provider");
        assert!(fenced("user-b").is_empty(), "another person's accounts are not fenced");
        assert_eq!(db.execute(UNFENCE_ACCOUNT, params!["issuer", "user-a", "mail", "sub-1"]).unwrap(), 1, "a known import of that account lifts its fence");
        assert_eq!(fenced("user-a"), [pair("drive", "sub-1"), pair("mail", "sub-2")], "and no other's");
        for i in 0..ACCOUNT_FENCES_MAX + 3 {
            db.execute(FENCE_ACCOUNT, params!["issuer", "user-a", "mail", format!("many-{i}"), 100 + i as i64]).unwrap();
            db.execute(TRIM_ACCOUNT_FENCES, params!["issuer", "user-a", "mail"]).unwrap();
        }
        let mail: Vec<String> = fenced("user-a").into_iter().filter(|(p, _)| p == "mail").map(|(_, i)| i).collect();
        assert_eq!(mail.len() as u64, ACCOUNT_FENCES_MAX, "the newest are kept");
        assert!(!mail.contains(&"many-0".to_string()) && mail.contains(&format!("many-{}", ACCOUNT_FENCES_MAX + 2)));
        assert_eq!(fenced("user-a").iter().filter(|(p, _)| p == "drive").count(), 1, "another provider's are not trimmed");
        assert!(TRIM_ACCOUNT_FENCES.ends_with(&format!("LIMIT {ACCOUNT_FENCES_MAX})")), "the trim keeps ACCOUNT_FENCES_MAX");
        // every disconnect of one of several, by its id, its fence or none:
        // the person's own, at that provider, the newest kept
        let disconnected = |subject: &str, provider: &str, account: &str| db.query_row(DISCONNECTED, params!["issuer", subject, provider, account], |r| r.get::<_, i64>(0)).unwrap() == 1;
        db.execute(DISCONNECTING, params!["issuer", "user-a", "mail", "data_installation_1", 10]).unwrap();
        db.execute(DISCONNECTING, params!["issuer", "user-a", "mail", "data_installation_1", 20]).unwrap();
        assert!(disconnected("user-a", "mail", "data_installation_1"), "asked twice, one record");
        assert!(!disconnected("user-b", "mail", "data_installation_1") && !disconnected("user-a", "drive", "data_installation_1"), "never another person's, nor at another provider");
        for i in 0..DISCONNECTS_MAX + 2 {
            db.execute(DISCONNECTING, params!["issuer", "user-a", "mail", format!("data_installation_d{i}"), 100 + i as i64]).unwrap();
            db.execute(TRIM_DISCONNECTS, params!["issuer", "user-a", "mail"]).unwrap();
        }
        let kept: i64 = db.query_row("SELECT COUNT(*) FROM connection_disconnects WHERE provider = 'mail'", [], |r| r.get(0)).unwrap();
        assert_eq!(kept as u64, DISCONNECTS_MAX, "the newest are kept");
        assert!(!disconnected("user-a", "mail", "data_installation_1") && disconnected("user-a", "mail", &format!("data_installation_d{}", DISCONNECTS_MAX + 1)));
        assert!(TRIM_DISCONNECTS.ends_with(&format!("LIMIT {DISCONNECTS_MAX})")), "the trim keeps DISCONNECTS_MAX");
        // a pending row from before several accounts is a connect
        db.execute("INSERT INTO connection_signins (state, session, provider, issuer, subject, config, sealed, expires_at) VALUES ('s', 'session', 'mail', 'issuer', 'user-a', 'config', 'sealed', 100)", []).unwrap();
        let taken: (String, Option<String>) = db.query_row(TAKE_PENDING, params!["s", "session", "mail", 50], |r| Ok((r.get(5)?, r.get(6)?))).unwrap();
        assert_eq!(taken, ("connect".to_string(), None));
    }

    fn account(subject: &str, provider: &str) -> Account {
        Account { issuer: "issuer".into(), subject: subject.into(), provider: provider.into() }
    }

    #[test]
    fn a_fence_cancels_the_accounts_exchanging_callbacks_and_waits_for_an_importing_one() {
        let (a, b, a_drive) = (account("user-a", "mail"), account("user-b", "mail"), account("user-a", "drive"));
        let mut f = Finishing::default();
        let (a1, a2, b1, d1) = (f.begin(a.clone()), f.begin(a.clone()), f.begin(b.clone()), f.begin(a_drive.clone()));
        assert_eq!(f.fence(&a), Ok(2));
        assert!(!f.may_import(a1) && !f.may_import(a2), "a callback exchanging when its account was disconnected imports nothing");
        assert!(f.may_import(b1) && f.may_import(d1), "another person's, and another provider's, import");
        assert_eq!(f.fence(&a), Ok(0), "a cancelled callback holds no fence back");
        for id in [a1, a2, b1, d1] {
            f.end(id);
        }
        assert!(f.under_way.is_empty());

        let newer = f.begin(a.clone());
        assert!(f.may_import(newer), "a connect begun after the fence imports");
        let exchanging = f.begin(a.clone());
        assert_eq!(f.fence(&a), Err(Importing), "an import under way refuses the disconnect");
        assert_eq!(f.fence(&b), Ok(0), "and no other account's");
        assert!(f.may_import(exchanging), "a refused fence cancelled nothing");
        f.end(newer);
        assert_eq!(f.fence(&a), Err(Importing));
        f.end(exchanging);
        assert_eq!(f.fence(&a), Ok(0), "once the imports answered, the disconnect goes");
        assert!(f.under_way.is_empty());
        assert_eq!(Finishing::default().fence(&a), Ok(0), "a restarted Registry has none under way");
    }

    /// Goal: a wipe never lists a person's accounts at Pipes while an
    /// import of theirs may land after (FIN-588): its fence of every
    /// connection of theirs is refused while one imports at any, and
    /// changes nothing then (no callback cancelled); once none does, each
    /// exchanging is cancelled and imports nothing, and another person's
    /// is untouched. Method: imports and exchanges at two providers.
    #[test]
    fn a_wipes_fence_waits_for_every_import_and_cancels_every_exchange() {
        let (mail, drive, other) = (account("user-a", "mail"), account("user-a", "drive"), account("user-b", "mail"));
        let theirs = [mail.clone(), drive.clone()];
        let mut f = Finishing::default();
        let (importing, exchanging, others) = (f.begin(drive.clone()), f.begin(mail.clone()), f.begin(other.clone()));
        assert!(f.may_import(importing));
        assert_eq!(f.fence_all(&theirs, 0), Err(Importing), "an import at drive refuses the wipe's fence");
        assert!(f.may_import(exchanging), "a refused fence cancelled nothing: mail's exchange still imports");
        assert_eq!(f.fence_all(&theirs, 0), Err(Importing));
        f.end(importing);
        f.end(exchanging);
        let late = f.begin(mail.clone());
        assert_eq!(f.fence_all(&theirs, 1), Err(Importing), "none under way, but an import of theirs held (its row) refuses it too, and cancels nothing");
        assert_eq!(f.fence_all(&theirs, 0), Ok(1), "no import under way nor held: mail's exchange cancelled");
        assert!(!f.may_import(late), "it imports nothing after the wipe's fence");
        assert!(f.may_import(others), "another person's callback imports");
        assert_eq!(f.fence_all(&[], 0), Ok(0), "no connections: nothing fenced");
        assert_eq!(Finishing::default().fence_all(&theirs, 0), Ok(0), "a restarted Registry has none under way");
    }

    /// Goal: an import sent to Pipes may land there until Pipes answers it
    /// with a known outcome, or, unknown (a timeout or a fault after it was
    /// sent), until its hold runs out, a restart of the Registry between or
    /// not (FIN-588): a wipe neither fences, lists nor ends the person
    /// meanwhile, of one account or several; one Pipes answered holds
    /// nothing; another person's, or another issuer's, holds none of
    /// theirs; and past ones go. Method: the import rows on the migrated
    /// Registry schema, asked by a `Finishing` as a restarted Registry's
    /// (none under way), either side of each hold.
    #[test]
    fn a_wipe_waits_out_an_import_sent_even_across_a_restart() {
        use crate::connection_accounts::UNCERTAIN_HOLD_MS as HOLD;
        use rusqlite::{Connection, params};
        let db = Connection::open_in_memory().unwrap();
        for step in crate::migrate::REGISTRY.steps {
            db.execute_batch(step.sql).unwrap();
        }
        for (identity, issuer, subject) in [("person-a", "issuer", "user-a"), ("person-b", "issuer", "user-b")] {
            db.execute("INSERT INTO subjects (issuer, subject, identity, linked_at, email, signed_in_at) VALUES (?, ?, ?, 0, '', 0)", params![issuer, subject, identity]).unwrap();
        }
        let sent = |issuer: &str, subject: &str, now: i64| -> i64 {
            db.execute(IMPORTS_PAST, params![now]).unwrap();
            db.query_row(IMPORT_SENT, params![issuer, subject, now + IMPORT_HELD_MS], |r| r.get(0)).unwrap()
        };
        let held = |subject: &str, now: i64| -> u64 { db.query_row(IMPORTS_HELD, params!["issuer", subject, now], |r| r.get::<_, i64>(0)).unwrap() as u64 };
        let identity_held = |identity: &str, now: i64| -> u64 { db.query_row(IDENTITY_IMPORTS_HELD, params![identity, now], |r| r.get::<_, i64>(0)).unwrap() as u64 };
        let theirs = [account("user-a", "mail"), account("user-a", "drive")];

        // sent at 1_000; the Registry restarts before Pipes answers
        sent("issuer", "user-a", 1_000);
        let mut restarted = Finishing::default();
        assert_eq!(restarted.fence_all(&theirs, held("user-a", 2_000)), Err(Importing), "an import a restart cut off may still land: the wipe waits");
        assert_eq!(identity_held("person-a", 2_000), 1, "and its end waits too");
        assert_eq!(restarted.fence_all(&theirs, held("user-a", 1_000 + IMPORT_HELD_MS - 1)), Err(Importing), "until it may no longer land");
        assert_eq!((held("user-b", 2_000), identity_held("person-b", 2_000)), (0, 0), "another person's wipe does not wait for it");
        sent("other-issuer", "user-b", 2_000);
        assert_eq!(identity_held("person-b", 2_000), 0, "nor for another issuer's user of the same id");
        assert_eq!(restarted.fence_all(&theirs, held("user-a", 1_000 + IMPORT_HELD_MS)), Ok(0), "its hold out: the wipe fences, then lists again");
        assert_eq!(identity_held("person-a", 1_000 + IMPORT_HELD_MS), 0);

        // one Pipes answered, either way, holds nothing once it did
        let known = sent("issuer", "user-a", 300_000);
        assert_eq!(held("user-a", 300_000), 1, "an import under way is held");
        db.execute(IMPORT_KNOWN, params![known]).unwrap();
        assert_eq!((held("user-a", 300_000), identity_held("person-a", 300_000)), (0, 0), "one Pipes answered holds nothing");
        assert_eq!(db.query_row("SELECT COUNT(*) FROM connection_imports WHERE until <= 300000", [], |r| r.get::<_, i64>(0)).unwrap(), 0, "past ones went as it was sent");

        // one whose answer was unknown: held from its end, or its send's
        // hold, the later
        let early = sent("issuer", "user-a", 400_000);
        db.execute(IMPORT_UNKNOWN, params![400_000 + 1_000 + HOLD, early]).unwrap();
        assert_eq!(held("user-a", 400_000 + IMPORT_HELD_MS - 1), 1, "an early unknown end keeps its send's hold");
        assert_eq!(held("user-a", 400_000 + IMPORT_HELD_MS), 0);
        let slow = sent("issuer", "user-a", 500_000);
        let end = 500_000 + IMPORT_HELD_MS;
        db.execute(IMPORT_UNKNOWN, params![end + HOLD, slow]).unwrap();
        assert_eq!(restarted.fence_all(&theirs, held("user-a", end + HOLD - 1)), Err(Importing), "a slow unknown end is held from it");
        assert_eq!(restarted.fence_all(&theirs, held("user-a", end + HOLD)), Ok(0));
    }

    #[test]
    #[should_panic(expected = "a callback imports once")]
    fn a_callback_imports_once() {
        let mut f = Finishing::default();
        let id = f.begin(account("user-a", "mail"));
        assert!(f.may_import(id));
        f.may_import(id);
    }

    #[test]
    #[should_panic(expected = "a callback ends once")]
    fn a_callback_ends_once() {
        let mut f = Finishing::default();
        let id = f.begin(account("user-a", "mail"));
        f.end(id);
        f.end(id);
    }

    #[test]
    fn protocol_parameters_cannot_be_overridden_by_configuration() {
        let o = config();
        assert!(check(&o).is_ok());
        for key in RESERVED {
            let mut o = o.clone();
            o.authorize.push_str(&format!("&{key}=another"));
            assert!(check(&o).is_err(), "{key}");
        }
        let mut bad = o.clone();
        bad.exchange.push_str("?code=wrong");
        assert!(check(&bad).is_err());
        for access in [ConnectionAccess::Read, ConnectionAccess::Write] {
            for refused in [vec!["scope with spaces".to_string()], vec!["s".to_string(); SCOPES_MAX + 1], vec![], vec!["a\"b".to_string()]] {
                bad = o.clone();
                match access {
                    ConnectionAccess::Read => bad.access.read.as_mut().unwrap().scopes = refused.clone(),
                    ConnectionAccess::Write => bad.access.write.as_mut().unwrap().scopes = refused.clone(),
                }
                assert!(check(&bad).is_err(), "{access:?}: {refused:?}");
            }
        }
        bad = o.clone();
        bad.access.write = bad.access.read.clone();
        assert!(check(&bad).is_err(), "write asks for nothing read does not");
        bad.access.write.as_mut().unwrap().scopes.push("openid".into());
        assert!(check(&bad).is_err(), "nor only a sign-in scope beside it");
        bad.access.read = None;
        assert!(check(&bad).is_ok(), "write alone, its provider having no read-only scope");
        bad.access.write = None;
        assert!(check(&bad).is_err(), "neither read nor write");
        bad = o.clone();
        bad.access.write = None;
        assert!(check(&bad).is_ok(), "read alone, a connection that only reads");
        bad = o;
        bad.authorize = "http://attacker.example/authorize".into();
        assert!(check(&bad).is_err());
    }

    /// A provider whose app an admin installs in their account before
    /// anyone there connects (monday.com's, for an app not in its
    /// marketplace): its install page, with the client's id, is a step of
    /// its own; the authorization is as any other's, its row's own query
    /// kept. A row names no client id there, and no install page is any
    /// other row's.
    #[test]
    fn an_install_page_names_the_client_and_leaves_the_authorization_as_it_was() {
        let mut o = config();
        assert_eq!(install_url(&o), None, "a row with no install page offers none");
        o.authorize = "https://auth.monday.com/oauth2/authorize?force_install_if_needed=true".into();
        o.install = Some("https://auth.monday.com/oauth2/authorize?response_type=install".into());
        assert!(check(&o).is_ok());
        assert_eq!(install_url(&o).as_deref(), Some("https://auth.monday.com/oauth2/authorize?response_type=install&client_id=client"));
        let callback = "https://platform.example/api/connections/monday-com/callback";
        let u = url::Url::parse(&authorize_url(&o, o.access.write.as_ref().unwrap(), callback, "challenge", "state")).unwrap();
        let q: Vec<(String, String)> = u.query_pairs().into_owned().collect();
        let pair = |k: &str, v: &str| (k.to_string(), v.to_string());
        assert_eq!(q, [pair("force_install_if_needed", "true"), pair("client_id", "client"), pair("redirect_uri", callback), pair("response_type", "code"), pair("scope", "mail.read mail.send files.read"), pair("state", "state"), pair("code_challenge", "challenge"), pair("code_challenge_method", "S256")]);
        for refused in ["https://auth.monday.com/oauth2/authorize?response_type=install&client_id=another", "http://auth.monday.com/install", "https://auth.monday.com/install#x", "not a url"] {
            let mut bad = o.clone();
            bad.install = Some(refused.into());
            assert!(check(&bad).is_err(), "{refused}");
        }
    }

    /// An attempt begun before a deploy that names, or changes, a row's
    /// install page finishes after it: the fingerprint it keeps is the
    /// row's authorization as it was before the field was, install page
    /// aside. One that changes what the authorization asks still finishes
    /// nothing.
    #[test]
    fn an_install_page_leaves_an_attempt_under_way_to_finish() {
        let o = config();
        let before = serde_json::to_string(&o).unwrap();
        assert!(!before.contains("install"), "a row naming none serializes as before the field was: {before}");
        assert_eq!(fingerprint(&o), before);
        let mut installs = o.clone();
        installs.install = Some("https://accounts.example/install".into());
        assert_eq!(fingerprint(&installs), before, "named");
        installs.install = Some("https://accounts.example/install?again=1".into());
        assert_eq!(fingerprint(&installs), before, "changed");
        let mut asks = o.clone();
        asks.authorize.push_str("&another=1");
        assert_ne!(fingerprint(&asks), before);
        asks = o.clone();
        asks.access.write.as_mut().unwrap().scopes.push("mail.delete".into());
        assert_ne!(fingerprint(&asks), before);
    }

    #[test]
    fn a_shared_callback_changes_the_attempt_but_not_the_code_verifier() {
        let o = config();
        let host = "https://sc-012345abcdef.dev.example";
        let direct = Callback::new(host, "mail", None);
        assert!(!direct.shared);
        assert_eq!(direct.uri, format!("{host}/api/connections/mail/callback"));
        assert_eq!(direct.fingerprint(&o), fingerprint(&o));
        let uri = "https://shared.dev.example/api/connections/mail/callback";
        let shared = Callback::new(host, "mail", Some(uri));
        assert!(shared.shared);
        assert_ne!(shared.fingerprint(&o), direct.fingerprint(&o));
        assert_ne!(shared.fingerprint(&o), Callback::new(host, "mail", Some("https://elsewhere.example")).fingerprint(&o));
        let auth = authorize_url(&o, o.access.read.as_ref().unwrap(), &shared.uri, "challenge", "ticket");
        let parsed = url::Url::parse(&auth).unwrap();
        let query: std::collections::BTreeMap<_, _> = parsed.query_pairs().into_owned().collect();
        assert_eq!(query["state"], "ticket");
        assert_eq!(query["redirect_uri"], uri);
        assert_eq!(query["code_challenge"], "challenge");
        let form = exchange_form(&o, &shared.uri, "code", "verifier", "secret");
        let sent: std::collections::BTreeMap<_, _> = url::form_urlencoded::parse(form.as_bytes()).into_owned().collect();
        assert_eq!(sent["redirect_uri"], query["redirect_uri"]);
        assert_eq!(sent["code_verifier"], "verifier");
        assert!(!sent.contains_key("state"));
    }

    #[test]
    fn authorize_and_exchange_bind_the_same_client_callback_and_challenge() {
        let o = config();
        let callback = "https://platform.example/api/connections/mail/callback";
        let u = url::Url::parse(&authorize_url(&o, o.access.of(ConnectionAccess::Read).unwrap(), callback, "challenge", "state")).unwrap();
        let q: std::collections::BTreeMap<_, _> = u.query_pairs().into_owned().collect();
        let wrote = url::Url::parse(&authorize_url(&o, o.access.write.as_ref().unwrap(), callback, "challenge", "state")).unwrap();
        assert_eq!(wrote.query_pairs().find(|(k, _)| k == "scope").map(|(_, v)| v.into_owned()).as_deref(), Some("mail.read mail.send files.read"), "read and write asks for its own scopes");
        assert_eq!(q["state"], "state");
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["code_challenge"], "challenge");
        assert_eq!(q["redirect_uri"], callback);
        assert_eq!(q["client_id"], "client");
        assert_eq!(q["scope"], "mail.read files.read");
        assert_eq!(q["access_type"], "offline");
        let form = exchange_form(&o, callback, "c+/=&", "verifier", "fake-secret");
        let form: std::collections::BTreeMap<_, _> = url::form_urlencoded::parse(form.as_bytes()).into_owned().collect();
        assert_eq!(form["code"], "c+/=&");
        assert_eq!(form["code_verifier"], "verifier");
        assert_eq!(form["redirect_uri"], callback);
        assert_eq!(form["client_id"], "client");
        assert_eq!(form["grant_type"], "authorization_code");
    }

    const EMAIL: &str = "https://www.googleapis.com/auth/userinfo.email";

    fn requested() -> Vec<String> {
        ["mail.read", "files.read", "openid", EMAIL].map(String::from).to_vec()
    }

    fn granting(scope: &str) -> Value {
        json!({ "access_token": "mock-access", "refresh_token": "mock-refresh", "expires_in": 3600, "token_type": "Bearer", "scope": scope })
    }

    #[test]
    fn bounded_grants_are_imported_with_exactly_the_scopes_granted() {
        let requested = requested();
        let good = granting(&requested.join(" "));
        let got = tokens(&good, &requested).expect("complete grant");
        let body = got.import_body("2026-10-20T20:00:00Z", None);
        assert_eq!(body["state"], "connected");
        assert_eq!(body["scopes"], json!(requested));
        assert!(body.get("account_display_name").is_some_and(Value::is_null), "an update clears an earlier account's label");
        assert_eq!(got.import_body("2026-10-20T20:00:00Z", Some("me@example.com"))["account_display_name"], "me@example.com");
        let scopes = |scope: &str| tokens(&granting(scope), &requested).map(|t| t.import_body("2026-10-20T20:00:00Z", None)["scopes"].clone());
        assert_eq!(scopes("openid mail.read"), Ok(json!(["openid", "mail.read"])), "a partial grant, recorded as the provider answered it");
        assert_eq!(scopes("files.read"), Ok(json!(["files.read"])), "with no sign-in scope at all");
        for field in ["access_token", "refresh_token", "token_type"] {
            let mut bad = good.clone();
            bad.as_object_mut().unwrap().remove(field);
            assert_eq!(tokens(&bad, &requested).err(), Some(Refused::Invalid), "missing {field}");
        }
        let too_long = format!("mail.read {}", "s".repeat(SCOPE_MAX_BYTES + 1));
        let too_many = vec!["mail.read"; SCOPES_MAX + 1].join(" ");
        for (field, value) in [("scope", json!(null)), ("scope", json!("")), ("scope", json!("mail.read  files.read")), ("scope", json!(too_long)), ("scope", json!(too_many)), ("expires_in", json!(0)), ("expires_in", json!(86401)), ("expires_in", json!(null)), ("expires_in", json!("3600")), ("expires_in", json!(3600.5)), ("access_token", json!("x".repeat(TOKEN_MAX_BYTES + 1))), ("token_type", json!("MAC"))] {
            let mut bad = good.clone();
            bad[field] = value;
            assert_eq!(tokens(&bad, &requested).err(), Some(Refused::Invalid), "invalid {field}");
        }
        let mut omitted = good;
        omitted.as_object_mut().unwrap().remove("scope");
        assert_eq!(tokens(&omitted, &requested).map(|t| t.import_body("2026-10-20T20:00:00Z", None)["scopes"].clone()), Ok(json!(requested)), "RFC 6749: an omitted scope is the one requested");
    }

    /// A connection's account host: the field of the grant's answer its
    /// row names (Salesforce's `instance_url`) is what Pipes keeps, when it
    /// names a host under the suffix; anything else of the answer, and a
    /// field naming another host, is never sent. Tokens carry it unchanged.
    #[test]
    fn what_pipes_keeps_of_a_grant_is_its_account_host_alone() {
        let a = catalog::AccountHost { metadata: "instance_url".into(), under: "my.salesforce.com".into() };
        let mut answer = granting("api refresh_token");
        answer["instance_url"] = json!("https://acme.my.salesforce.com");
        answer["id"] = json!("https://login.salesforce.com/id/00D000000000001/005000000000001");
        answer["signature"] = json!("c2lnbmF0dXJl");
        assert_eq!(import_metadata(&answer, &a), Some(json!({ "instance_url": "https://acme.my.salesforce.com" })));
        for elsewhere in [json!("https://evil.test"), json!("http://acme.my.salesforce.com"), json!(7)] {
            answer["instance_url"] = elsewhere.clone();
            assert_eq!(import_metadata(&answer, &a), None, "{elsewhere}");
        }
        answer.as_object_mut().unwrap().remove("instance_url");
        assert_eq!(import_metadata(&answer, &a), None, "none named");
        let requested = vec!["api".to_string(), "refresh_token".to_string()];
        let kept = tokens(&granting("api refresh_token"), &requested).unwrap().keeping(Some(json!({ "instance_url": "https://acme.my.salesforce.com" })));
        assert_eq!(kept.metadata(), Some(&json!({ "instance_url": "https://acme.my.salesforce.com" })));
        assert!(kept.import_body("2026-11-10T00:00:00Z", None).get("metadata").is_none(), "the body an update sends too names none");
        assert_eq!(tokens(&granting("api"), &requested).unwrap().metadata(), None);
    }

    /// A token endpoint that names no `expires_in` (RFC 6749 §5.1 only
    /// recommends it; Salesforce's never does) leaves the grant's lifetime
    /// unknown: it is imported as expired already, so Pipes refreshes it
    /// before its first use, on a first connect (WorkOS: an access token, a
    /// refresh token and `expires_at`) and a reconnect alike (an update
    /// replaces both, the earlier grant's included). A grant that names
    /// one keeps it, as before.
    #[test]
    fn a_grant_of_unknown_lifetime_is_imported_expired() {
        let requested = requested();
        let named = granting(&requested.join(" "));
        let mut unnamed = named.clone();
        unnamed.as_object_mut().unwrap().remove("expires_in");
        let now = 1_793_000_000_000;
        let unknown = tokens(&unnamed, &requested).expect("a grant with no lifetime named");
        assert_eq!(unknown.expires_in, None);
        assert_eq!(unknown.expires_at(now), crate::export::rfc3339(now), "expired as it lands");
        let body = unknown.import_body(&unknown.expires_at(now), None);
        assert_eq!((body["access_token"].as_str(), body["refresh_token"].as_str(), body["state"].as_str()), (Some("mock-access"), Some("mock-refresh"), Some("connected")));
        let known = tokens(&named, &requested).expect("a grant naming its lifetime");
        assert_eq!(known.expires_in, Some(3600));
        assert_eq!(known.expires_at(now), crate::export::rfc3339(now + 3_600_000));
    }

    /// A Salesforce-shaped row, built here, and its token endpoint's
    /// answer as Salesforce documents it (help.salesforce.com,
    /// remoteaccess_oauth_web_server_flow, read 2026-11-10): no
    /// `expires_in`, the scopes granted space-separated, its org's
    /// `instance_url`, and an ID token for this client. It connects: Pipes
    /// gets it expired (to refresh first) and keeps its org's host, its
    /// label the ID token's verified email, and nothing it asked for missing.
    #[test]
    fn salesforces_answer_connects_expired_keeping_its_orgs_host() {
        let requested: Vec<String> = ["api", "refresh_token", "openid", "email"].map(String::from).to_vec();
        let a = catalog::AccountHost { metadata: "instance_url".into(), under: "my.salesforce.com".into() };
        let mut answer = id_token(json!({ "aud": "client", "sub": "https://login.salesforce.com/id/00D000000000001EAA/005000000000001AAA", "email": "ada@acme.com", "email_verified": true }));
        for (k, v) in [("access_token", json!("00D000000000001!AQ0AQ")), ("refresh_token", json!("5Aep861.refresh")), ("signature", json!("c2lnbmF0dXJl")), ("scope", json!("refresh_token openid api email")),
                       ("instance_url", json!("https://acme.my.salesforce.com")), ("id", json!("https://login.salesforce.com/id/00D000000000001EAA/005000000000001AAA")), ("token_type", json!("Bearer")), ("issued_at", json!("1793000000000"))] {
            answer[k] = v;
        }
        let granted = tokens(&answer, &requested).expect("Salesforce's documented answer");
        assert_eq!(granted.expires_in, None);
        assert_eq!(granted.expires_at(1_793_000_000_000), crate::export::rfc3339(1_793_000_000_000), "expired as it lands");
        assert!(missing(&requested, &pipes_scopes(&json!({ "scopes": granted.import_body("x", None)["scopes"] })).unwrap()).is_empty());
        assert_eq!(import_metadata(&answer, &a), Some(json!({ "instance_url": "https://acme.my.salesforce.com" })));
        assert_eq!(account_label(&answer, "client").as_deref(), Some("ada@acme.com"));
        // no read-only scope: read and write alone, and no access to tell
        let access = catalog::Access { read: None, write: Some(Grant { scopes: requested.clone() }) };
        let o = ConnectionOAuth { authorize: "https://login.salesforce.com/services/oauth2/authorize?prompt=login%20consent".into(), exchange: "https://login.salesforce.com/services/oauth2/token".into(), client_id: "client".into(), access, revoke: None, format: None, install: None };
        assert!(check(&o).is_ok());
        assert_eq!((o.access.offered(), access_of(&o, &granted.scopes)), (vec![ConnectionAccess::Write], None));
    }

    #[test]
    fn a_grant_of_signing_in_alone_is_refused_as_no_scopes() {
        let requested = requested();
        for scope in ["openid", "openid https://www.googleapis.com/auth/userinfo.email", "openid email profile https://www.googleapis.com/auth/userinfo.profile", "calendar openid"] {
            assert_eq!(tokens(&granting(scope), &requested).err(), Some(Refused::NoScopes), "{scope}");
        }
        let signing_in: Vec<String> = ["openid", "email"].map(String::from).to_vec();
        assert!(tokens(&granting("openid"), &signing_in).is_ok(), "a row that asks for signing in alone takes any grant of it");
        assert_eq!(tokens(&granting("openid  email"), &signing_in).err(), Some(Refused::Invalid), "and still only a bounded one");
    }

    #[test]
    fn what_a_grant_lacks_is_what_its_row_asks_for_beyond_signing_in() {
        let requested = requested();
        let of = |granted: &[&str]| missing(&requested, &granted.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(of(&["openid", "mail.read"]), ["files.read"]);
        assert_eq!(of(&["mail.read", "files.read"]), Vec::<String>::new(), "sign-in's scopes are never missing");
        assert_eq!(of(&["openid"]), ["mail.read", "files.read"], "in the row's order");
        assert_eq!(of(&["calendar", "files.read", "mail.read", EMAIL, "openid"]), Vec::<String>::new());
        // what Pipes holds of a connected account, read back as a grant is
        assert_eq!(pipes_scopes(&json!({ "scopes": ["openid", "mail.read"] })), Some(vec!["openid".to_string(), "mail.read".to_string()]));
        let too_many = vec!["mail.read"; SCOPES_MAX + 1];
        for account in [json!({}), json!({ "scopes": [] }), json!({ "scopes": null }), json!({ "scopes": "mail.read" }), json!({ "scopes": ["mail.read", 7] }), json!({ "scopes": ["mail read"] }), json!({ "scopes": [""] }), json!({ "scopes": ["s".repeat(SCOPE_MAX_BYTES + 1)] }), json!({ "scopes": too_many })] {
            assert_eq!(pipes_scopes(&account), None, "{account}");
        }
    }

    /// A grant is read and write while it holds a scope only read and
    /// write asks for, whatever was picked: one of read only, or of read
    /// and write with every such scope unticked, is read only; a read-only
    /// reconnect that kept an earlier grant's write scope is read and write.
    #[test]
    fn a_grant_is_read_and_write_while_it_holds_a_scope_read_only_does_not_ask_for() {
        let o = config();
        let of = |granted: &[&str]| access_of(&o, &granted.iter().map(|s| s.to_string()).collect::<Vec<_>>()).expect("a row of both");
        assert_eq!(of(&["mail.read", "files.read", "openid"]), ConnectionAccess::Read);
        assert_eq!(of(&["mail.read", "mail.send", "files.read"]), ConnectionAccess::Write);
        assert_eq!(of(&["mail.send"]), ConnectionAccess::Write, "a partial grant of read and write");
        assert_eq!(of(&["openid", "mail.read"]), ConnectionAccess::Read, "read and write with its write scope unticked");
        assert_eq!(of(&[]), ConnectionAccess::Read);
        // a scope read only does not ask for is never taken for reading:
        // one its row no longer names, or one the provider added
        assert_eq!(of(&["mail.read", "mail.modify"]), ConnectionAccess::Write, "a write scope the row dropped since");
        assert_eq!(of(&["mail.read", "admin"]), ConnectionAccess::Write, "a scope the provider granted beside");
        // a sign-in scope only read and write names tells nothing
        let mut signs_in = config();
        signs_in.access.write.as_mut().unwrap().scopes.push("openid".into());
        assert_eq!(access_of(&signs_in, &["openid".to_string(), "mail.read".to_string()]), Some(ConnectionAccess::Read));
        // write alone (no read-only scope at its provider): nothing to tell
        let mut one = config();
        one.access.read = None;
        assert_eq!(access_of(&one, &["mail.read".to_string()]), None);
        // read alone (the connection only reads): read only while every non-identity scope is read's
        let mut read_only = config();
        read_only.access.write = None;
        assert_eq!(access_of(&read_only, &["openid".to_string(), "mail.read".to_string()]), Some(ConnectionAccess::Read));
        assert_eq!(access_of(&read_only, &["mail.read".to_string(), "mail.send".to_string()]), Some(ConnectionAccess::Write));
    }

    /// Microsoft's documented answer (Microsoft identity platform, the
    /// authorization code flow): its Graph scopes by their full names, no
    /// `offline_access` in its `scope` beside the refresh token, and an ID
    /// token whose `email` has no `email_verified`. It connects with nothing
    /// missing, read only or read and write as its grant holds, labeled by
    /// that email.
    #[test]
    fn microsofts_answer_connects_with_its_graph_scopes_and_its_email() {
        let g = |s: &str| format!("https://graph.microsoft.com/{s}");
        let sign = ["openid", "email", "profile", "offline_access"].map(String::from);
        let grant = |scopes: &[&str]| Grant { scopes: sign.iter().cloned().chain(scopes.iter().map(|s| g(s))).collect() };
        let access = catalog::Access { read: Some(grant(&["User.Read", "Mail.Read", "Calendars.Read", "Files.Read", "Contacts.Read"])), write: Some(grant(&["User.Read", "Mail.ReadWrite", "Mail.Send", "Calendars.ReadWrite", "Files.ReadWrite", "Contacts.ReadWrite"])) };
        let o = ConnectionOAuth { authorize: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize?prompt=select_account".into(), exchange: "https://login.microsoftonline.com/common/oauth2/v2.0/token".into(), client_id: "client".into(), access, revoke: None, format: None, install: None };
        assert!(check(&o).is_ok());
        let answer = |scopes: &[&str]| {
            let mut a = id_token(json!({ "aud": "client", "sub": "AAAAAAAAAAAAAAAAAAAAAIkzqFVrSaSaFHy782bbtaQ", "email": "ada@contoso.com", "preferred_username": "ada@contoso.com", "name": "Ada" }));
            let scope = ["openid", "profile", "email"].iter().map(|s| s.to_string()).chain(scopes.iter().map(|s| g(s))).collect::<Vec<_>>().join(" ");
            for (k, v) in [("token_type", json!("Bearer")), ("scope", json!(scope)), ("expires_in", json!(3599)), ("ext_expires_in", json!(3599)), ("access_token", json!("eyJ0eXAiOiJKV1Qi.access")), ("refresh_token", json!("M.C5.refresh"))] {
                a[k] = v;
            }
            a
        };
        for (access, scopes) in [(ConnectionAccess::Read, &["User.Read", "Mail.Read", "Calendars.Read", "Files.Read", "Contacts.Read"][..]), (ConnectionAccess::Write, &["User.Read", "Mail.ReadWrite", "Mail.Send", "Calendars.ReadWrite", "Files.ReadWrite", "Contacts.ReadWrite"][..])] {
            let requested = &o.access.of(access).unwrap().scopes;
            let a = answer(scopes);
            let granted = tokens(&a, requested).expect("Microsoft's documented answer");
            assert_eq!(access_of(&o, &granted.scopes), Some(access), "{access:?}");
            assert_eq!(missing(requested, &granted.scopes), Vec::<String>::new(), "{access:?}: offline_access, answered or not, is never missing");
            assert_eq!(account_label(&a, "client").as_deref(), Some("ada@contoso.com"));
        }
        // offline_access with signing in alone is no grant of anything
        let write_scopes = &o.access.write.as_ref().unwrap().scopes;
        assert_eq!(tokens(&granting("openid offline_access"), write_scopes).err(), Some(Refused::NoScopes));
        // Microsoft may answer its Graph scopes by their short names, or in
        // another case: read in the row's spelling, they connect the same
        let read = &o.access.read.as_ref().unwrap().scopes;
        let short = answer(&[]);
        for scope in ["openid profile email User.Read Mail.Read Calendars.Read Files.Read Contacts.Read", "openid profile email https://graph.microsoft.com/user.read https://graph.microsoft.com/mail.read https://graph.microsoft.com/calendars.read https://graph.microsoft.com/files.read https://graph.microsoft.com/contacts.read", "openid profile email User.Read https://graph.microsoft.com/Mail.Read mail.read Calendars.Read Files.Read Contacts.Read"] {
            let mut a = short.clone();
            a["scope"] = json!(scope);
            let granted = tokens(&a, read).expect(scope);
            assert_eq!((access_of(&o, &granted.scopes), missing(read, &granted.scopes)), (Some(ConnectionAccess::Read), vec![]), "{scope}");
            assert!(granted.scopes.iter().all(|s| ["openid", "profile", "email"].contains(&s.as_str()) || read.contains(s)), "{scope}: {:?}", granted.scopes);
        }
        let named = scopes_named(&o);
        let mut wrote = short.clone();
        wrote["scope"] = json!("openid Mail.Read mail.send");
        assert_eq!(tokens_of(&wrote, write_scopes, &named).map(|t| access_of(&o, &t.scopes)).ok().flatten(), Some(ConnectionAccess::Write), "a write scope by its short name is read and write");
        // read against the row's every scope, whichever access was asked: a
        // read and write connect answered with read only's short names is
        // read only, as their full names are
        let mut read_only = short.clone();
        read_only["scope"] = json!("openid User.Read Mail.Read");
        let full = tokens_of(&{ let mut a = short.clone(); a["scope"] = json!(format!("openid {} {}", g("User.Read"), g("Mail.Read"))); a }, write_scopes, &named).map(|t| access_of(&o, &t.scopes)).ok().flatten();
        assert_eq!((tokens_of(&read_only, write_scopes, &named).map(|t| access_of(&o, &t.scopes)).ok().flatten(), full), (Some(ConnectionAccess::Read), Some(ConnectionAccess::Read)));
    }

    /// A provider's answer spelled another way is read as the row names its
    /// scopes, never guessed: an exact name first; a short or other-case name
    /// only where it is one scope's; two such, and it stays as answered.
    #[test]
    fn an_answer_spelled_another_way_is_read_as_its_row_names_it_never_guessed() {
        let named = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let spell = |granted: &[&str], row: &[&str]| spelled_as_asked(named(granted), &named(row));
        assert_eq!(spell(&["read"], &["https://a.example/read", "https://b.example/read"]), ["read"], "two URL scopes end in it: not guessed");
        assert_eq!(spell(&["read"], &["https://a.example/read", "read"]), ["read"], "an exact name over an alias");
        assert_eq!(spell(&["READ"], &["https://a.example/read", "read"]), ["read"], "one named so without regard to case");
        assert_eq!(spell(&["Read"], &["https://a.example/read", "https://a.example/READ"]), ["Read"], "two of other case: not guessed");
        assert_eq!(spell(&["Read"], &["read", "READ", "https://a.example/read"]), ["Read"], "a tie of case is kept as answered, never taken on to a URL's last segment");
        assert_eq!(spell(&["mail.read", "Mail.Read"], &["https://graph.microsoft.com/Mail.Read"]), ["https://graph.microsoft.com/Mail.Read"], "one scope, kept once");
        assert_eq!(spell(&["email"], &["https://www.googleapis.com/auth/userinfo.email"]), ["email"], "Google's sign-in names are no aliases of each other");
        assert_eq!(spell(&["api", "refresh_token"], &["api", "refresh_token", "openid"]), ["api", "refresh_token"], "as named, unchanged");
    }

    /// Google's row asks it to show its account chooser, then its consent,
    /// and to keep what the person granted before, so a reconnect asks only
    /// for the rest (docs/pipes-browser-binding.md): the authorize URL's own
    /// query goes to Google as written, its space still one `prompt` of two
    /// values.
    #[test]
    fn a_fixed_prompt_of_two_values_reaches_the_provider_whole() {
        let mut o = config();
        o.authorize = "https://accounts.google.com/o/oauth2/v2/auth?access_type=offline&include_granted_scopes=true&prompt=select_account%20consent".into();
        assert!(check(&o).is_ok());
        let u = url::Url::parse(&authorize_url(&o, o.access.write.as_ref().unwrap(), "https://platform.example/api/connections/google/callback", "challenge", "state")).unwrap();
        let prompts: Vec<String> = u.query_pairs().filter(|(k, _)| k == "prompt").map(|(_, v)| v.into_owned()).collect();
        assert_eq!(prompts, ["select_account consent"]);
        assert_eq!(u.query_pairs().filter(|(k, v)| k == "include_granted_scopes" && v == "true").count(), 1);
    }

    /// A Linear-shaped row, built here: Linear's authorize takes its
    /// scopes comma-separated and always grants `read` beside them, so the
    /// row asks for `write` alone, one scope either way; its answer names
    /// both, space-separated (linear.app/developers/oauth-2-0-authentication,
    /// read 2026-11-10), and nothing is missing. An answer naming its scopes
    /// as a list (Linear's apps made before December 2023) is refused, never
    /// read as a grant of nothing.
    #[test]
    fn a_grant_of_more_than_was_asked_connects_with_nothing_missing() {
        let linear = |scope: &str| Grant { scopes: vec![scope.into()] };
        let access = catalog::Access { read: Some(linear("read")), write: Some(linear("write")) };
        let o = ConnectionOAuth { authorize: "https://linear.app/oauth/authorize?actor=user&prompt=consent".into(), exchange: "https://api.linear.app/oauth/token".into(), client_id: "client".into(), access, revoke: Some("https://api.linear.app/oauth/revoke".into()), format: None, install: None };
        assert!(check(&o).is_ok());
        let asked = |access: ConnectionAccess| -> Vec<(String, String)> {
            url::Url::parse(&authorize_url(&o, o.access.of(access).unwrap(), "https://platform.example/api/connections/linear/callback", "challenge", "state")).unwrap().query_pairs().into_owned().collect()
        };
        for (access, scope) in [(ConnectionAccess::Read, "read"), (ConnectionAccess::Write, "write")] {
            let query = asked(access);
            assert!(query.contains(&("scope".into(), scope.into())) && query.contains(&("actor".into(), "user".into())) && query.contains(&("prompt".into(), "consent".into())), "{access:?}: {query:?}");
        }
        let answer = json!({ "access_token": "mock-access", "token_type": "Bearer", "expires_in": 86399, "scope": "read write", "refresh_token": "mock-refresh" });
        let requested = &o.access.write.as_ref().unwrap().scopes;
        let granted = tokens(&answer, requested).expect("Linear's documented answer");
        assert_eq!(granted.import_body("2026-11-10T00:00:00Z", None)["scopes"], json!(["read", "write"]), "Pipes holds what Linear granted");
        assert!(missing(requested, &granted.scopes).is_empty());
        assert_eq!(access_of(&o, &granted.scopes), Some(ConnectionAccess::Write));
        let mut read = answer.clone();
        read["scope"] = json!("read");
        let read_scopes = &o.access.read.as_ref().unwrap().scopes;
        let read_only = tokens(&read, read_scopes).expect("a read-only grant");
        assert_eq!((access_of(&o, &read_only.scopes), missing(read_scopes, &read_only.scopes)), (Some(ConnectionAccess::Read), vec![]), "read only, as picked, nothing missing");
        let mut listed = answer;
        listed["scope"] = json!(["read", "write"]);
        assert_eq!(tokens(&listed, requested).err(), Some(Refused::Invalid));
    }

    /// Slack's user token, its person's own (FIN-832): its authorization
    /// asks for them as `user_scope`, comma-joined (`scope` is its app's
    /// own, the bot's), and its token endpoint answers the person's grant
    /// under `authed_user`, `token_type` `user` and its scopes comma-joined,
    /// beside `ok` and the team (docs.slack.dev, installing-with-oauth,
    /// oauth.v2.access and using-token-rotation, read 2026-11-29: a refresh
    /// token, and `expires_in` 43,200, only with rotation on). Valid: read
    /// only asks for its scopes as `user_scope` and no `scope`; that answer
    /// is a grant of read only, imported with each scope; read and write's
    /// is read and write; a renewal's scopes, which add `identify`, are the
    /// access they were. Invalid: an answer with no `authed_user` (Slack's
    /// `ok: false`, or its app's token alone), or one with no refresh token
    /// (rotation off), imports nothing; `identify` alone is no scope to act
    /// on; a row whose parameter is another
    /// protocol one, or the authorize URL's own, whose joiner is neither a
    /// space nor a comma, or whose grant field is no field name, is refused.
    #[test]
    fn slacks_user_grant_is_asked_and_read_where_slack_puts_it() {
        let grant = |scopes: &[&str]| Grant { scopes: scopes.iter().map(|s| s.to_string()).collect() };
        let read = ["channels:history", "channels:read", "search:read"];
        let access = catalog::Access { read: Some(grant(&read)), write: None };
        let o = ConnectionOAuth {
            authorize: "https://slack.com/oauth/v2/authorize".into(), exchange: "https://slack.com/api/oauth.v2.access".into(), client_id: "1234.5678".into(), access, revoke: None,
            format: Some(catalog::OAuthFormat { scope_param: "user_scope".into(), scopes_joined: ",".into(), grant_at: Some("authed_user".into()), token_type: Some("user".into()) }),
            install: None,
        };
        assert_eq!(check(&o), Ok(()));
        assert_eq!(o.access.offered(), [ConnectionAccess::Read]);
        let query: Vec<(String, String)> = url::Url::parse(&authorize_url(&o, o.access.read.as_ref().unwrap(), "https://platform.example/api/connections/slack/callback", "challenge", "state")).unwrap().query_pairs().into_owned().collect();
        assert!(query.contains(&("user_scope".into(), "channels:history,channels:read,search:read".into())), "{query:?}");
        assert!(!query.iter().any(|(k, _)| k == "scope"), "no bot scopes: {query:?}");
        let answer = |scope: &str| json!({ "ok": true, "app_id": "A0KRD7HC3", "team": { "id": "T9TK3CUKW", "name": "Acme" }, "enterprise": null, "is_enterprise_install": false,
            "authed_user": { "id": "U1234", "scope": scope, "access_token": "xoxe.xoxp-1-mock", "token_type": "user", "refresh_token": "xoxe-1-mock", "expires_in": 43200 } });
        let named = scopes_named(&o);
        let of = |a: &Value, requested: &[String]| answered(&o, a).ok_or(Refused::Invalid).and_then(|g| tokens_of(&g, requested, &named));
        let read_scopes = &o.access.read.as_ref().unwrap().scopes;
        let got = of(&answer("channels:history,channels:read,search:read"), read_scopes).expect("Slack's documented answer");
        assert_eq!((got.access.as_str(), got.refresh.as_str(), got.expires_in), ("xoxe.xoxp-1-mock", "xoxe-1-mock", Some(43200)));
        assert_eq!(got.import_body("2026-11-29T00:00:00Z", None)["scopes"], json!(read), "Pipes holds each scope Slack granted");
        assert_eq!((access_of(&o, &got.scopes), missing(read_scopes, &got.scopes)), (Some(ConnectionAccess::Read), vec![]));
        // a renewal's scopes, as real Slack answered them: `identify` beside
        // what was granted, which is no access of its own
        let renewed = |scopes: &[&str]| ["identify"].iter().chain(scopes).map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!((access_of(&o, &renewed(&read)), missing(read_scopes, &renewed(&read))), (Some(ConnectionAccess::Read), vec![]), "renewed, it is still read only");
        assert_eq!(access_of(&o, &renewed(&["channels:read", "chat:write"])), Some(ConnectionAccess::Write));
        assert_eq!(of(&answer("identify"), read_scopes).err(), Some(Refused::NoScopes), "who they are alone is nothing to do");
        let refused = json!({ "ok": false, "error": "invalid_code" });
        let bots = json!({ "ok": true, "access_token": "xoxb-mock", "token_type": "bot", "scope": "chat:write", "refresh_token": "xoxe-1-bot", "expires_in": 43200 });
        let mut unrotated = answer("channels:history");
        unrotated["authed_user"].as_object_mut().unwrap().remove("refresh_token");
        let mut bot_typed = answer("channels:history");
        bot_typed["authed_user"]["token_type"] = json!("bot");
        let mut unscoped = answer("channels:history");
        unscoped["authed_user"].as_object_mut().unwrap().remove("scope");
        for (why, a) in [("ok: false", refused), ("its app's token alone", bots), ("rotation off: no refresh token", unrotated), ("a token of another type", bot_typed), ("no scope named: never taken for what was asked", unscoped)] {
            assert_eq!(of(&a, read_scopes).err(), Some(Refused::Invalid), "{why}");
        }
        let with = |f: &dyn Fn(&mut ConnectionOAuth)| { let mut o = o.clone(); f(&mut o); check(&o) };
        fn f(o: &mut ConnectionOAuth) -> &mut catalog::OAuthFormat { o.format.as_mut().unwrap() }
        assert!(with(&|o| f(o).scope_param = "state".into()).is_err(), "another protocol parameter");
        assert!(with(&|o| f(o).scope_param = "response_mode".into()).is_err(), "one that changes how the callback comes back");
        assert!(with(&|o| o.authorize = "https://slack.com/oauth/v2/authorize?user_scope=admin".into()).is_err(), "the authorize URL's own");
        assert!(with(&|o| f(o).scope_param = "User_scope".into()).is_err(), "no parameter name");
        assert!(with(&|o| f(o).scopes_joined = "+".into()).is_err(), "neither a space nor a comma");
        assert!(with(&|o| o.access.read.as_mut().unwrap().scopes[0] = "channels:history,chat:write".into()).is_err(), "a comma in a scope asks for two");
        assert!(with(&|o| f(o).grant_at = Some("authed user".into())).is_err(), "no field name");
        assert!(with(&|o| f(o).token_type = Some("User Token".into())).is_err(), "no token type");
        assert!(with(&|o| { f(o).scope_param = "scope".into(); f(o).grant_at = None; f(o).token_type = None; }).is_ok(), "`scope` itself, comma-joined, the answer itself (Linear's)");
    }

    #[test]
    fn pre_import_invalidation_covers_single_and_unverified_reauth() {
        use crate::connection_accounts::Import;
        // Single-account import always invalidates pre-import (even if reply is lost)
        assert_eq!(pre_import_invalidation(None, None, None), Some(""));
        assert_eq!(pre_import_invalidation(None, Some("sub-a"), Some("sub-a")), Some(""));
        // Verified same-account multi-account reauth preserves working grants
        let reauth = Import::Reauthorize("data_installation_1".into());
        assert_eq!(pre_import_invalidation(Some(&reauth), Some("sub-a"), Some("sub-a")), None);
        // Unverified or changed multi-account reauth invalidates pre-import
        assert_eq!(pre_import_invalidation(Some(&reauth), Some("sub-a"), None), Some("data_installation_1"));
        assert_eq!(pre_import_invalidation(Some(&reauth), None, Some("sub-a")), Some("data_installation_1"));
        assert_eq!(pre_import_invalidation(Some(&reauth), None, None), Some("data_installation_1"));
        assert_eq!(pre_import_invalidation(Some(&reauth), Some("sub-a"), Some("sub-b")), Some("data_installation_1"));
        // Adding a new multi-account never invalidates existing accounts
        assert_eq!(pre_import_invalidation(Some(&Import::Add), None, None), None);
        assert_eq!(pre_import_invalidation(Some(&Import::Compatibility), None, None), None);
    }
}
