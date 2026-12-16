//! Connections whose tokens the deployment keeps and refreshes itself
//! (FIN-883; Paul, 2026-12-01: hosted keeps WorkOS Pipes, a self-hosted box
//! needs no WorkOS): each person's accounts kept in their own Vault, sealed
//! there (cell/src/vault/held.rs; docs/secrets.md), and refreshed on demand
//! as their computer's swap asks for a token. Pure: the Vault holds the
//! records and asks the provider, and this decides.
//!
//! One connection shape: the sign-in, the registry's fences, settings and
//! the swap read a person's accounts as Pipes answers them
//! (`connection_accounts::described`, `listed`; a token's `{active, …}`),
//! so a Vault answers in those shapes too (`described_json`, `list_json`,
//! `token_answer`), and the code above the seam (cell/src/custody.rs) is
//! the same for either home.

use crate::catalog::{AccountHost, ClientAuth, ConnectionOAuth};
use crate::connection_accounts::{Import, Imported};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Where a deployment keeps its people's connection tokens
/// (`FRAGMENT_CONNECTION_TOKENS`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Custody {
    /// WorkOS Pipes holds and refreshes them (hosted; unset, or `pipes`).
    #[default]
    Pipes,
    /// Each person's Vault holds them, and the platform refreshes them
    /// (`vault`: a self-hosted box, which has no WorkOS).
    Vault,
}

impl Custody {
    /// `FRAGMENT_CONNECTION_TOKENS`, read: none is Pipes, as before the
    /// setting was.
    pub fn parse(value: Option<&str>) -> Result<Custody, String> {
        match value.map(str::trim) {
            None | Some("") | Some("pipes") => Ok(Custody::Pipes),
            Some("vault") => Ok(Custody::Vault),
            Some(other) => Err(format!("FRAGMENT_CONNECTION_TOKENS is pipes or vault, not {other:?}")),
        }
    }
}

/// A held access token is refreshed once it has this little left, so the
/// swap never sends one that lapses on its way.
pub const REFRESH_MARGIN_MS: i64 = 5 * 60_000;

/// The life a held access token is given where its provider names none
/// (Salesforce's answers name no `expires_in`; its shortest session is 15
/// minutes), so one in use is refreshed every 10 minutes.
pub const UNKNOWN_LIFETIME_MS: i64 = 15 * 60_000;

/// The longest a swap waits for another's refresh of the same account
/// (the vendor's 30 s, and a margin).
pub const REFRESH_WAIT_MS: i64 = 35_000;

/// How long after a refresh its provider failed (not a refusal for good)
/// no swap asks it again: a token still alive is used meanwhile, and one
/// past its life refused at once, so a burst of swaps never queues behind
/// one slow provider call after another.
pub const RETRY_AFTER_MS: i64 = 30_000;

/// What an account's id starts with: `held_`, then hex.
pub const ID_PREFIX: &str = "held_";

/// An account a Vault holds at one provider, with no token in the clear:
/// its tokens are `sealed` (a `Grant`'s JSON, sealed for that Vault).
/// `generation` changes with every import and refresh, so a write after a
/// wait lands only on the record it read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Held {
    /// `held_` and hex: `connection_accounts::valid_account_id`.
    pub id: String,
    /// The one a call naming no account reaches (a person's first, as
    /// Pipes' compatibility connection).
    pub compatibility: bool,
    /// The provider account it is (the ID token's `sub`).
    pub identifier: Option<String>,
    /// The OAuth client its grant was given to, at the token endpoint that
    /// gave it (`client_of`, as its row named them when it landed): a row
    /// now naming another is a grant that client never gave, so its person
    /// connects again (`current`), and its refresh token goes nowhere.
    pub client: String,
    /// Its label as its person knows it (an email).
    pub label: Option<String>,
    /// The scopes it was granted, as its row spells them.
    pub scopes: Vec<String>,
    /// False once its provider refused a refresh: its person connects it
    /// again.
    pub authorized: bool,
    pub created_ms: i64,
    /// When its grant landed (an import; a refresh keeps it): a disconnect
    /// deletes the grant it revoked alone, never one a connect landed since.
    pub landed_ms: i64,
    /// When its access token is refreshed by (`due`): its provider's
    /// `expires_in`, or `UNKNOWN_LIFETIME_MS`.
    pub expires_ms: i64,
    /// What it keeps of its provider's answers for an account host
    /// (`AccountHost::of_metadata`: Salesforce's `instance_url`).
    pub metadata: Option<Value>,
    pub sealed: String,
    pub generation: u64,
}

/// An account's tokens, as they are sealed. Deliberately not Debug.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    pub access: String,
    pub refresh: String,
}

/// An import into a Vault: what the callback chose (`connection_accounts::
/// import_of`) and the grant, its tokens apart (`Grant`, sealed by the
/// Vault). Deliberately not Debug: it carries the tokens.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeldImport {
    pub import: ImportOf,
    pub grant: Grant,
    pub expires_in: Option<u32>,
    pub scopes: Vec<String>,
    pub label: Option<String>,
    pub identifier: Option<String>,
    pub metadata: Option<Value>,
}

/// `connection_accounts::Import`, on the wire between the registry and a
/// Vault.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportOf {
    Compatibility,
    Add,
    Reauthorize(String),
}

impl From<&Import> for ImportOf {
    fn from(i: &Import) -> ImportOf {
        match i {
            Import::Compatibility => ImportOf::Compatibility,
            Import::Add => ImportOf::Add,
            Import::Reauthorize(id) => ImportOf::Reauthorize(id.clone()),
        }
    }
}

/// When an access token answered at `now_ms` is refreshed by: its life
/// (`expires_in`), or `UNKNOWN_LIFETIME_MS` where none was named.
pub fn expires_ms(expires_in: Option<u32>, now_ms: i64) -> i64 {
    now_ms + expires_in.map_or(UNKNOWN_LIFETIME_MS, |s| i64::from(s) * 1000)
}

/// Whether `held`'s access token is refreshed before it is used now.
pub fn due(held: &Held, now_ms: i64) -> bool {
    held.expires_ms - now_ms <= REFRESH_MARGIN_MS
}

/// Whether `held`'s access token still works now, refreshed or not (a
/// refresh that failed for a while leaves one in use until it lapses).
pub fn alive(held: &Held, now_ms: i64) -> bool {
    held.expires_ms > now_ms
}

/// `import` landed on `list` (a person's accounts at one provider, oldest
/// first), as Pipes lands one: the compatibility connection made or its
/// grant replaced; another account added, unless `max` are held; one
/// connected before reauthorized by its id, or refused when it is gone.
/// A landed account is connected, with this grant's scopes, label,
/// identifier (one given) and metadata, and a new generation. `id` is the
/// id a new account takes, `sealed` the grant sealed.
pub fn land(list: &mut Vec<Held>, import: &HeldImport, client: &str, sealed: String, id: String, max: usize, now_ms: i64) -> Imported {
    let at = match &import.import {
        ImportOf::Compatibility => list.iter().position(|h| h.compatibility),
        ImportOf::Add if list.len() >= max => return Imported::Full,
        ImportOf::Add => None,
        ImportOf::Reauthorize(named) => match list.iter().position(|h| h.id == *named) {
            Some(at) => Some(at),
            None => return Imported::Refused,
        },
    };
    let generation = list.iter().map(|h| h.generation).max().unwrap_or(0) + 1;
    let landed = Held {
        id,
        compatibility: import.import == ImportOf::Compatibility,
        identifier: import.identifier.clone(),
        client: client.to_string(),
        label: import.label.clone(),
        scopes: import.scopes.clone(),
        authorized: true,
        created_ms: now_ms,
        landed_ms: now_ms,
        expires_ms: expires_ms(import.expires_in, now_ms),
        metadata: import.metadata.clone(),
        sealed,
        generation,
    };
    match at {
        // its id, its kind and when it was made stay; an identifier not
        // named keeps the one it had
        Some(at) => {
            let was = &list[at];
            let identifier = landed.identifier.clone().or_else(|| was.identifier.clone());
            list[at] = Held { id: was.id.clone(), compatibility: was.compatibility, created_ms: was.created_ms, identifier, ..landed };
        }
        None if list.len() >= usize::from(crate::catalog::ACCOUNTS_MAX) => return Imported::Full,
        None => list.push(landed),
    }
    Imported::Done
}

/// `list` as it stands for `client` (its row's now: `client_of`): an
/// account another client was granted needs connecting again.
pub fn current(mut list: Vec<Held>, client: &str) -> Vec<Held> {
    for h in list.iter_mut().filter(|h| h.client != client) {
        h.authorized = false;
    }
    list
}

/// The account a call names (`account`), else the compatibility
/// connection, else (a person's only one) the one there is.
pub fn named<'a>(list: &'a [Held], account: Option<&str>) -> Option<&'a Held> {
    match account {
        Some(id) => list.iter().find(|h| h.id == id),
        None => list.iter().find(|h| h.compatibility).or(match list {
            [one] => Some(one),
            _ => None,
        }),
    }
}

/// `held` as Pipes describes a connected account (what
/// `connection_accounts::described` reads), with no token.
pub fn described_json(held: &Held) -> Value {
    json!({
        "object": "connected_account",
        "id": held.id,
        "account_identifier": held.identifier,
        "account_display_name": held.label,
        "scopes": held.scopes,
        "state": if held.authorized { "connected" } else { "needs_reauthorization" },
        "created_at": created_at(held.created_ms),
    })
}

/// When an account was made, to the millisecond, so a person's accounts
/// sort as they were made (`connection_accounts::listed`).
fn created_at(ms: i64) -> String {
    let seconds = crate::export::rfc3339(ms);
    format!("{}.{:03}Z", seconds.trim_end_matches('Z'), ms.rem_euclid(1000))
}

/// A person's accounts at each provider as Pipes' plural list answers them
/// (what `connection_accounts::listed` reads).
pub fn list_json(by_provider: &[(String, Vec<Held>)]) -> Value {
    let data: Vec<Value> = by_provider
        .iter()
        .map(|(provider, list)| json!({ "slug": provider, "connected_accounts": list.iter().map(described_json).collect::<Vec<_>>() }))
        .collect();
    json!({ "object": "list", "data": data })
}

/// A token answer as Pipes' vend answers one: `{active, access_token:
/// {access_token, expires_at, scopes}}`; for a credential (an account host's
/// call), `{active, credential: {value, metadata, scopes}}`.
pub fn token_answer(access: &str, held: &Held, credential: bool) -> Value {
    match credential {
        false => json!({ "active": true, "access_token": { "access_token": access, "expires_at": created_at(held.expires_ms), "scopes": held.scopes } }),
        true => json!({ "active": true, "credential": { "value": access, "metadata": held.metadata.clone().unwrap_or_else(|| json!({})), "scopes": held.scopes } }),
    }
}

/// No token, and why, as Pipes' vend says it: `needs_reauthorization`, or
/// `not_installed` (no such account).
pub fn inactive(error: &str) -> Value {
    json!({ "active": false, "error": error })
}

/// A refresh's request (RFC 6749 §6), as the row's client authenticates
/// (`ClientAuth`): its `Authorization` header, and its form.
pub fn refresh_request(o: &ConnectionOAuth, auth: ClientAuth, refresh: &str, secret: &str) -> (Option<String>, String) {
    let mut form = url::form_urlencoded::Serializer::new(String::new());
    form.append_pair("grant_type", "refresh_token").append_pair("refresh_token", refresh);
    if auth == ClientAuth::Post {
        form.append_pair("client_id", &o.client_id).append_pair("client_secret", secret);
    }
    (crate::connection_signin::client_authorization(auth, &o.client_id, secret), form.finish())
}

/// What a refresh answered: new tokens; the grant refused for good, so its
/// person connects again; or a failure that may pass (said in a word,
/// never the answer, which may hold a token).
pub enum Refreshed {
    Tokens(Renewed),
    Reauthorize,
    Failed(String),
}

/// A refresh's new tokens. Deliberately not Debug.
pub struct Renewed {
    pub access: String,
    /// A new refresh token where the provider rotates them (Slack's
    /// always): it replaces the one used, which stops working.
    pub refresh: Option<String>,
    pub expires_in: Option<u32>,
    /// The scopes it names, as the row spells them; none, those held.
    pub scopes: Option<Vec<String>>,
    /// What an account host keeps of it, where the answer names one.
    pub metadata: Option<Value>,
}

/// Slack's words, in a 200 `ok: false`, for a refresh token it will never
/// take again (docs.slack.dev, oauth.v2.access and token rotation, read
/// 2026-12-04). Not `invalid_auth`, which Slack also says of a call from an
/// address its workspace disallows: that may pass.
const SLACK_GONE: [&str; 5] = ["invalid_refresh_token", "invalid_grant", "token_revoked", "token_expired", "account_inactive"];

/// A refresh's answer, read (`status`, and its JSON or null): its grant
/// where the row says the provider answers one (Slack answers a refreshed
/// user token at the top, as RFC 6749 does, its `authed_user` at a code's
/// exchange alone: either is read), checked as a code's grant is
/// (`connection_signin::tokens_of`), a refresh token optional (Google and
/// Salesforce keep theirs). `invalid_grant` (RFC 6749 §5.2), or Slack's
/// words for one, is the grant gone.
pub fn refreshed(o: &ConnectionOAuth, account_host: Option<&AccountHost>, status: u16, answer: &Value) -> Refreshed {
    let error = answer["error"].as_str().unwrap_or_default();
    if answer["ok"] == false {
        return match SLACK_GONE.contains(&error) {
            true => Refreshed::Reauthorize,
            false => Refreshed::Failed(format!("refused: {}", word(error))),
        };
    }
    if (400..500).contains(&status) && error == "invalid_grant" {
        return Refreshed::Reauthorize;
    }
    if status != 200 {
        return Refreshed::Failed(format!("{status} {}", word(error)));
    }
    let format = o.format.as_ref();
    let grant = format
        .and_then(|f| f.grant_at.as_ref())
        .map(|at| &answer[at.as_str()])
        .filter(|g| g["access_token"].is_string())
        .unwrap_or(answer);
    let Some(access) = grant["access_token"].as_str().filter(|t| crate::connection_signin::token_ok(t)) else { return Refreshed::Failed("no access token".into()) };
    let refresh = match grant.get("refresh_token") {
        None | Some(Value::Null) => None,
        Some(r) => match r.as_str().filter(|t| crate::connection_signin::token_ok(t)) {
            Some(r) => Some(r.to_string()),
            None => return Refreshed::Failed("a refresh token that is no token".into()),
        },
    };
    let token_type = format.and_then(|f| f.token_type.as_deref()).unwrap_or("bearer");
    if !grant["token_type"].as_str().is_some_and(|t| t.eq_ignore_ascii_case(token_type)) {
        return Refreshed::Failed("not a bearer token".into());
    }
    let expires_in = match grant.get("expires_in") {
        None | Some(Value::Null) => None,
        Some(s) => match s.as_u64().filter(|s| (1..=86_400).contains(s)) {
            Some(s) => Some(s as u32),
            None => return Refreshed::Failed("a lifetime out of bounds".into()),
        },
    };
    let joined = format.map_or(" ", |f| f.scopes_joined.as_str());
    let named = crate::connection_signin::scopes_named(o);
    let scopes = grant["scope"].as_str().and_then(|s| crate::connection_signin::granted_scopes(s, joined, &named));
    // the org's host as it is now, where the answer names one under the row's suffix
    let metadata = account_host.and_then(|a| crate::connection_signin::import_metadata(grant, a));
    Refreshed::Tokens(Renewed { access: access.to_string(), refresh, expires_in, scopes, metadata })
}

/// The error words a log or an answer may repeat: RFC 6749 §5.2's, and
/// Slack's for its token endpoint. Any other is said as `other`, so nothing
/// a provider echoes in its error (a token) is ever said.
const WORDS: [&str; 14] = [
    "invalid_request",
    "invalid_client",
    "invalid_grant",
    "unauthorized_client",
    "unsupported_grant_type",
    "invalid_scope",
    "server_error",
    "temporarily_unavailable",
    "invalid_client_id",
    "bad_client_secret",
    "invalid_grant_type",
    "invalid_auth",
    "ratelimited",
    "internal_error",
];

fn word(error: &str) -> &str {
    WORDS.iter().find(|w| **w == error).copied().unwrap_or("other")
}

/// The authorization server a grant is bound to: its row's client, at its
/// token endpoint (`Held::client`). The same client id at another server
/// is another client.
pub fn client_of(o: &ConnectionOAuth) -> String {
    format!("{} {}", o.client_id, o.exchange)
}

/// Where a held grant's refresh token may be revoked: its row's `revoke`,
/// only on its token server's own host and port (every row's is), so a
/// refresh token never goes to a host its server is not.
pub fn revoke_at(o: &ConnectionOAuth) -> Option<&str> {
    let at = |u: &str| url::Url::parse(u).ok().map(|u| (u.host_str().map(str::to_string), u.port_or_known_default()));
    o.revoke.as_deref().filter(|r| at(r).is_some_and(|r| r.0.is_some() && Some(r) == at(&o.exchange)))
}

/// Whether a grant bound to `client` (`client_of`, as it landed) was given
/// by the token server `o` names now, whatever its client id: a wipe
/// revokes it there, never at another server.
pub fn same_server(client: &str, o: &ConnectionOAuth) -> bool {
    client.split_once(' ').is_some_and(|(_, exchange)| exchange == o.exchange)
}

/// `held` refreshed with `renewed` at `now_ms`: its new grant `sealed`,
/// its life, its scopes and its host where the answer names them, and a
/// new generation.
pub fn renew(held: &Held, renewed: &Renewed, sealed: String, now_ms: i64) -> Held {
    Held {
        expires_ms: expires_ms(renewed.expires_in, now_ms),
        scopes: renewed.scopes.clone().unwrap_or_else(|| held.scopes.clone()),
        metadata: renewed.metadata.clone().or_else(|| held.metadata.clone()),
        sealed,
        generation: held.generation + 1,
        ..held.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{Access, AccountHost, Grant as Scopes, OAuthFormat};

    fn oauth() -> ConnectionOAuth {
        let scopes = |s: &[&str]| Scopes { scopes: s.iter().map(|x| x.to_string()).collect() };
        ConnectionOAuth {
            authorize: "https://accounts.example/authorize".into(),
            exchange: "https://accounts.example/token".into(),
            client_id: "client".into(),
            access: Access { read: Some(scopes(&["mail.read", "openid"])), write: Some(scopes(&["mail.read", "mail.send", "openid"])) },
            revoke: None,
            format: None,
            install: None,
        }
    }

    fn slack() -> ConnectionOAuth {
        ConnectionOAuth { format: Some(OAuthFormat { scope_param: "user_scope".into(), scopes_joined: ",".into(), grant_at: Some("authed_user".into()), token_type: Some("user".into()) }), ..oauth() }
    }

    fn import(of: ImportOf, identifier: Option<&str>) -> HeldImport {
        HeldImport {
            import: of,
            grant: Grant { access: "a".into(), refresh: "r".into() },
            expires_in: Some(3600),
            scopes: vec!["mail.read".into()],
            label: Some("me@example.com".into()),
            identifier: identifier.map(str::to_string),
            metadata: None,
        }
    }

    fn tokens(r: Refreshed) -> Renewed {
        match r {
            Refreshed::Tokens(t) => t,
            Refreshed::Reauthorize => panic!("reauthorize"),
            Refreshed::Failed(why) => panic!("failed: {why}"),
        }
    }

    #[test]
    fn custody_is_pipes_unless_a_box_says_vault() {
        assert_eq!(Custody::parse(None), Ok(Custody::Pipes));
        assert_eq!(Custody::parse(Some("")), Ok(Custody::Pipes));
        assert_eq!(Custody::parse(Some("pipes")), Ok(Custody::Pipes));
        assert_eq!(Custody::parse(Some("vault")), Ok(Custody::Vault));
        assert!(Custody::parse(Some("Vault")).is_err(), "a misspelling is refused, never read as Pipes");
        assert!(Custody::parse(Some("workos")).is_err());
    }

    #[test]
    fn a_token_is_refreshed_five_minutes_before_it_lapses_and_one_of_no_life_lives_fifteen() {
        let now = 1_000_000_000;
        let mut list = vec![];
        land(&mut list, &import(ImportOf::Compatibility, None), "client", "s".into(), "held_1".into(), 1, now);
        assert!(!due(&list[0], now), "an hour's token is not due");
        assert!(!due(&list[0], now + 3_600_000 - REFRESH_MARGIN_MS - 1));
        assert!(due(&list[0], now + 3_600_000 - REFRESH_MARGIN_MS));
        assert!(alive(&list[0], now + 3_600_000 - 1) && !alive(&list[0], now + 3_600_000));
        // Salesforce's answer names no life
        assert_eq!(expires_ms(None, now), now + 15 * 60_000);
        let h = Held { expires_ms: expires_ms(None, now), ..list[0].clone() };
        assert!(!due(&h, now + 9 * 60_000) && due(&h, now + 10 * 60_000), "used, it is refreshed after ten minutes");
    }

    #[test]
    fn imports_land_as_pipes_lands_them() {
        let now = 1_700_000_000_000;
        let mut list = vec![];
        assert_eq!(land(&mut list, &import(ImportOf::Compatibility, Some("sub-1")), "client", "s1".into(), "held_a".into(), 2, now), Imported::Done);
        assert_eq!((list.len(), list[0].compatibility, list[0].generation), (1, true, 1));
        // the compatibility connection again: its grant replaced, its id kept
        assert_eq!(land(&mut list, &import(ImportOf::Compatibility, None), "client", "s2".into(), "held_b".into(), 2, now + 5), Imported::Done);
        assert_eq!((list.len(), list[0].id.as_str(), list[0].sealed.as_str(), list[0].identifier.as_deref(), list[0].created_ms), (1, "held_a", "s2", Some("sub-1"), now), "an identifier not named is kept");
        assert!(list[0].generation > 1);
        assert_eq!(list[0].landed_ms, now + 5, "a grant landed again is a new grant");
        // another, up to the row's most
        assert_eq!(land(&mut list, &import(ImportOf::Add, Some("sub-2")), "client", "s3".into(), "held_c".into(), 2, now + 9), Imported::Done);
        assert_eq!(land(&mut list, &import(ImportOf::Add, Some("sub-3")), "client", "s4".into(), "held_d".into(), 2, now + 9), Imported::Full);
        assert_eq!(list.len(), 2);
        // one by its id; one gone meanwhile is refused, landing nowhere
        list[1].authorized = false;
        assert_eq!(land(&mut list, &import(ImportOf::Reauthorize("held_c".into()), None), "client", "s5".into(), "held_e".into(), 2, now + 20), Imported::Done);
        assert!(list[1].authorized && list[1].sealed == "s5" && !list[1].compatibility && list[1].id == "held_c");
        assert_eq!(land(&mut list, &import(ImportOf::Reauthorize("held_gone".into()), None), "client", "s6".into(), "held_f".into(), 2, now), Imported::Refused);
        assert_eq!(list.len(), 2);
        // a row now naming another client: each account connects again
        assert!(current(list.clone(), "client").iter().all(|h| h.authorized));
        assert!(current(list.clone(), "another-client").iter().all(|h| !h.authorized));
        // the same client id at another server is another client
        let o = oauth();
        let moved = ConnectionOAuth { exchange: "https://elsewhere.example/token".into(), ..o.clone() };
        assert_ne!(client_of(&o), client_of(&moved));
        // and a wipe revokes a grant at its own server alone
        let renamed = ConnectionOAuth { client_id: "renamed".into(), ..o.clone() };
        assert!(same_server(&client_of(&o), &renamed), "another client id, the same server");
        assert!(!same_server(&client_of(&o), &moved));
        assert!(!same_server("no-server", &o));
        // its refresh token is revoked on its token server's host alone
        assert_eq!(revoke_at(&o), None, "no revoke named");
        let revokes = ConnectionOAuth { revoke: Some("https://accounts.example/revoke".into()), ..o.clone() };
        assert_eq!(revoke_at(&revokes), Some("https://accounts.example/revoke"));
        let elsewhere = ConnectionOAuth { revoke: Some("https://revoke.example/revoke".into()), ..o.clone() };
        assert_eq!(revoke_at(&elsewhere), None, "another host");
        let port = ConnectionOAuth { revoke: Some("https://accounts.example:8443/revoke".into()), ..o.clone() };
        assert_eq!(revoke_at(&port), None, "another port");
    }

    #[test]
    fn a_call_naming_none_reaches_the_compatibility_connection() {
        let mut list = vec![];
        land(&mut list, &import(ImportOf::Add, None), "client", "s".into(), "held_a".into(), 3, 1);
        assert_eq!(named(&list, None).map(|h| h.id.as_str()), Some("held_a"), "one alone");
        land(&mut list, &import(ImportOf::Compatibility, None), "client", "s".into(), "held_b".into(), 3, 2);
        assert_eq!(named(&list, None).map(|h| h.id.as_str()), Some("held_b"));
        assert_eq!(named(&list, Some("held_a")).map(|h| h.id.as_str()), Some("held_a"));
        assert!(named(&list, Some("held_x")).is_none());
        assert!(named(&[], None).is_none());
    }

    #[test]
    fn a_vault_lists_as_pipes_and_core_reads_it_back() {
        let mut list = vec![];
        land(&mut list, &import(ImportOf::Compatibility, Some("sub-1")), "client", "s".into(), "held_b1".into(), 3, 1_700_000_000_001);
        land(&mut list, &import(ImportOf::Add, Some("sub-2")), "client", "s".into(), "held_a2".into(), 3, 1_700_000_000_002);
        list[1].authorized = false;
        let answer = list_json(&[("google".into(), list.clone())]);
        let read = crate::connection_accounts::listed(&answer, "google").unwrap();
        assert_eq!(read.iter().map(|a| a.id.as_deref().unwrap()).collect::<Vec<_>>(), ["held_b1", "held_a2"], "oldest first, by the millisecond, whatever the ids");
        assert_eq!(read[0].state, fragment_proto::computer::ProviderState::Connected);
        assert_eq!(read[1].state, fragment_proto::computer::ProviderState::NeedsReauthorization);
        assert_eq!((read[0].label.as_deref(), read[0].identifier.as_deref(), read[0].scopes.as_deref()), (Some("me@example.com"), Some("sub-1"), Some(&["mail.read".to_string()][..])));
        assert!(crate::connection_accounts::valid_account_id(&list[0].id));
        assert_eq!(crate::connection_accounts::described(&described_json(&list[0])).id.as_deref(), Some("held_b1"));
        assert!(!answer.to_string().contains("\"s\""), "no seal in a list");
    }

    #[test]
    fn a_refresh_asks_as_the_client_authenticates() {
        let (auth, form) = refresh_request(&oauth(), ClientAuth::Post, "r t", "sec");
        assert_eq!((auth, form.as_str()), (None, "grant_type=refresh_token&refresh_token=r+t&client_id=client&client_secret=sec"));
        let (auth, form) = refresh_request(&oauth(), ClientAuth::Basic, "rt", "sec");
        assert!(auth.is_some_and(|a| a.starts_with("Basic ")));
        assert_eq!(form, "grant_type=refresh_token&refresh_token=rt", "a Basic client names itself in its header alone");
    }

    #[test]
    fn a_refresh_answer_is_read_as_a_grant() {
        // Google's: no new refresh token, its scopes
        let t = tokens(refreshed(&oauth(), None, 200, &json!({ "access_token": "a2", "token_type": "Bearer", "expires_in": 3599, "scope": "mail.read openid" })));
        assert_eq!((t.access.as_str(), t.refresh, t.expires_in, t.scopes), ("a2", None, Some(3599), Some(vec!["mail.read".to_string(), "openid".to_string()])));
        // Salesforce's: no life, its org's host, kept where it is under the row's suffix
        let host = AccountHost { metadata: "instance_url".into(), under: "my.salesforce.com".into() };
        let t = tokens(refreshed(&oauth(), Some(&host), 200, &json!({ "access_token": "a3", "token_type": "Bearer", "instance_url": "https://acme.my.salesforce.com" })));
        assert_eq!((t.expires_in, t.metadata), (None, Some(json!({ "instance_url": "https://acme.my.salesforce.com" }))));
        let t = tokens(refreshed(&oauth(), Some(&host), 200, &json!({ "access_token": "a3", "token_type": "Bearer", "instance_url": "https://evil.example" })));
        assert_eq!(t.metadata, None, "a host outside the suffix is never kept");
        // Slack's: rotated, a user token at the top, its scopes comma-joined
        let t = tokens(refreshed(&slack(), None, 200, &json!({ "ok": true, "access_token": "xoxe.xoxp-2", "refresh_token": "xoxe-1-2", "token_type": "user", "expires_in": 43200, "scope": "mail.read,openid" })));
        assert_eq!((t.refresh.as_deref(), t.scopes.as_deref()), (Some("xoxe-1-2"), Some(&["mail.read".to_string(), "openid".to_string()][..])));
        let t = tokens(refreshed(&slack(), None, 200, &json!({ "ok": true, "authed_user": { "access_token": "x3", "refresh_token": "r3", "token_type": "user", "expires_in": 43200 } })));
        assert_eq!(t.access, "x3", "or under authed_user, as at a code's exchange");
    }

    #[test]
    fn a_grant_gone_is_reauthorization_and_anything_else_may_pass() {
        assert!(matches!(refreshed(&oauth(), None, 400, &json!({ "error": "invalid_grant", "error_description": "Token has been expired or revoked." })), Refreshed::Reauthorize));
        assert!(matches!(refreshed(&slack(), None, 200, &json!({ "ok": false, "error": "invalid_refresh_token" })), Refreshed::Reauthorize));
        assert!(matches!(refreshed(&slack(), None, 200, &json!({ "ok": false, "error": "token_revoked" })), Refreshed::Reauthorize));
        assert!(matches!(refreshed(&slack(), None, 200, &json!({ "ok": false, "error": "invalid_auth" })), Refreshed::Failed(_)), "Slack says it of a disallowed address too: it may pass");
        for (status, answer) in [
            (503, json!({ "error": "unavailable" })),
            (401, json!({ "error": "invalid_client" })),
            (500, Value::Null),
            (200, json!({ "ok": false, "error": "ratelimited" })),
            (200, json!({ "token_type": "Bearer" })),
            (200, json!({ "access_token": "a", "token_type": "mac" })),
            (200, json!({ "access_token": "a", "token_type": "Bearer", "expires_in": 0 })),
            (200, json!({ "access_token": "a b", "token_type": "Bearer" })),
            (200, json!({ "access_token": "a", "refresh_token": 7, "token_type": "Bearer" })),
        ] {
            assert!(matches!(refreshed(&oauth(), None, status, &answer), Refreshed::Failed(_)), "{status} {answer}");
        }
        match refreshed(&oauth(), None, 401, &json!({ "error": "invalid_client\n<script>", "access_token": "secret-token" })) {
            Refreshed::Failed(why) => assert_eq!(why, "401 other"),
            _ => panic!("failed"),
        }
        // a provider that echoes a token in its error word: never said
        for echoed in ["ya29.a0AfB_secret", "xoxe-1-My0xLTIx", "token_ABC", "abcdefghijklmnopqrstuvwxyz"] {
            match refreshed(&oauth(), None, 500, &json!({ "error": echoed })) {
                Refreshed::Failed(why) => assert_eq!(why, "500 other", "{echoed}"),
                _ => panic!("failed"),
            }
        }
        match refreshed(&oauth(), None, 503, &json!({ "error": "temporarily_unavailable" })) {
            Refreshed::Failed(why) => assert_eq!(why, "503 temporarily_unavailable"),
            _ => panic!("failed"),
        }
    }

    #[test]
    fn a_renewal_keeps_what_it_does_not_name() {
        let mut list = vec![];
        let i = HeldImport { metadata: Some(json!({ "instance_url": "https://a.my.salesforce.com" })), ..import(ImportOf::Compatibility, Some("sub")) };
        land(&mut list, &i, "client", "s1".into(), "held_a".into(), 1, 0);
        let renewed = Renewed { access: "a2".into(), refresh: None, expires_in: None, scopes: None, metadata: None };
        let h = renew(&list[0], &renewed, "s2".into(), 1000);
        assert_eq!((h.sealed.as_str(), h.expires_ms, h.generation), ("s2", 1000 + UNKNOWN_LIFETIME_MS, list[0].generation + 1));
        assert_eq!(h.landed_ms, list[0].landed_ms, "a refresh renews the grant it had");
        assert_eq!((h.scopes.clone(), h.metadata.clone(), h.id.as_str(), h.label.as_deref()), (list[0].scopes.clone(), list[0].metadata.clone(), "held_a", Some("me@example.com")));
        let token = token_answer("a2", &h, true);
        assert_eq!(token["credential"]["metadata"]["instance_url"], "https://a.my.salesforce.com");
        assert_eq!(token_answer("a2", &h, false)["access_token"]["access_token"], "a2");
    }
}
