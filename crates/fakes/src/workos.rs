//! WorkOS AuthKit, for the surface the platform calls (phase 4 slice B):
//! the authorize redirect, the code exchange, and the logout redirect
//! (https://workos.com/docs/reference/authkit). Users are made on demand:
//! an authorize with `login_hint` signs in as that email (a new user the
//! first time, authenticated now: the access token's `auth_time`); without
//! one, a browser gets a one-field form (dev), and a test sets who comes
//! next. Levers: change a user's email, fail the next authorize, the codes
//! and sessions it handed out. Its users can be kept in a file
//! (`keep_users_in`), as a dev stack keeps its registry, and the subjects a
//! registry already signs people in by taken as they are (`adopt`): a fake
//! made new each start would hand the first email to sign in the subject
//! (`user_…1`) of whoever held it before, and the registry, which signs a
//! person in by subject, would sign them in as that person. A user is
//! handed out only once kept: a write that fails makes no one (the
//! authorize answers 503).
//!
//! And the session AuthKit keeps in a browser (its own cookie, on its own
//! domain), which answers an authorize without asking anyone: the fake
//! sees no cookies, so it holds one such session, for the one browser a
//! test drives, only when the test says so (`hold`). While it is held, an
//! authorize without `login_hint` is answered from it (its session id and
//! its `auth_time`, from when it was authenticated); its logout ends it.
//!
//! And Pipes' access tokens (https://workos.com/docs/reference/pipes/access-token):
//! a user's account at a provider is connected by the test (`connect`), or
//! by the user's browser through the consent URL the authorize call gives
//! (`POST /data-integrations/{provider}/authorize`, then `GET
//! /pipes/consent`), and may come to need authorizing again; each token
//! asked for is new, and lasts an hour. Its state is read with no token
//! (`GET /user_management/users/{user}/connected_accounts/{provider}`,
//! https://workos.com/docs/reference/pipes/connected-account): `connected`
//! or `needs_reauthorization`, 404 when there is none. A disconnect
//! deletes it (`DELETE` of the same path, 204), after revoking its grant at
//! the stand-in OAuth provider (`POST /test-oauth/revoke token=`, a token
//! Pipes handed out).
//!
//! The stand-in provider has a second client (`BASIC_CLIENT`), one that
//! authenticates with HTTP Basic alone (RFC 6749 §2.3.1), as Zoom's and
//! Airtable's do: its code is exchanged at `/test-oauth/basic/token` and
//! its grant revoked at `/test-oauth/basic/revoke`, each refusing a
//! request without its `Authorization: Basic` header (401
//! `invalid_client`), or one that also names the client in its body.
//!
//! The stand-in provider's consent grants what it was asked for, or, as a
//! person who unticks boxes on Google's consent screen, only those of the
//! asked-for scopes its `grant` names (a test's, on the authorize URL).
//! Pipes keeps the scopes an import names, and answers them in the
//! account's state (`scopes`) and its tokens (`scopes`, and the
//! connection's `missing_scopes`).
//!
//! And Pipes' several connections (https://workos.com/docs/pipes/multiple-connections,
//! as workos-node's `src/pipes/pipes.ts` sends them): a person's accounts
//! at a provider, each with its id (`data_installation_…`). The first an
//! import makes with no intent is the compatibility connection, the one a
//! call naming no account reaches (a `GET`, `PUT` or `DELETE` of the path
//! with no `connected_account_id`, and a token asked with no plural
//! opt-in), as before several were; an import with `connection_intent:
//! "add"` in its body makes another (standard) one, up to its limit (25:
//! 409 `connected_account_limit_reached`), or, while the test says Pipes
//! offers one account a person (`refuse_additional_accounts`), 404
//! `multiple_connections_unavailable` once they have one. A `PUT`, `GET`
//! or `DELETE` naming `connected_account_id` in its query is that
//! account's (a `PUT` may say `connection_intent=reauthorize` there, never
//! `add`); the plural list (`GET /user_management/users/{user}/
//! data_providers?supports_multiple_connections=true`) names each, oldest
//! first; a token asked with `supports_multiple_connections` names one, or
//! is refused (409 `account_selection_required`) while several match.
//! Each token remembers the account it was for (`token_account`).
//!
//! And the stand-in provider's refresh grant (RFC 6749 §6), for a
//! deployment that keeps its people's tokens itself, with no Pipes (a
//! self-hosted box: `FRAGMENT_CONNECTION_TOKENS=vault`): `POST
//! /test-oauth/{,basic/,slack/}token` with `grant_type=refresh_token`,
//! its client authenticated as at its code's exchange, answers a new access
//! token for a refresh token one of its exchanges handed out, as its
//! exchange's grant (its scopes; no `expires_in` where that exchange named
//! none, as Salesforce's), keeping the refresh token, or (the Slack-shaped
//! client's, at the top of its answer) rotating it: the one used works no
//! more. A refresh token revoked (`/test-oauth/revoke token=`) or one never
//! handed out is 400 `invalid_grant` (Slack's: 200 `ok: false`,
//! `invalid_refresh_token`), as is the next refresh a test refuses
//! (`refuse_next_refresh`); `fail_next_refresh` answers 503.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::http::{Handler, Request, Response, Server};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct User {
    pub id: String,
    pub email: String,
    /// Whether WorkOS verified the email (made verified).
    pub verified: bool,
}

/// What a file keeps of the fake (`keep_users_in`): its users, and the
/// counter their ids come from, so none is handed out twice.
#[derive(Default, Serialize, Deserialize)]
struct Kept {
    counter: u64,
    users: Vec<User>,
}

#[derive(Default)]
struct State {
    users: Vec<User>,
    /// Where the users are kept, written as each is made or changed.
    users_file: Option<PathBuf>,
    /// code → (user id, session id, `auth_time`), each used once.
    codes: HashMap<String, (String, String, i64)>,
    ended: Vec<String>,
    /// The session the browser holds (`hold`): user id, session id, and
    /// when it was authenticated (seconds).
    held: Option<(String, String, i64)>,
    next_error: Option<String>,
    counter: u64,
    /// (user id, provider) → its connected accounts, oldest first.
    accounts: HashMap<(String, String), Vec<Account>>,
    /// Tokens handed out, by provider.
    tokens: HashMap<String, Vec<String>>,
    /// Consents given out and not yet followed: state → (user id, provider).
    consents: HashMap<String, (String, String)>,
    /// Connected accounts' states read (each with no token).
    states_read: u64,
    /// Independent OAuth provider boundary for browser-bound Pipes tests.
    /// code → (challenge, callback, scopes granted, account, client id).
    oauth_codes: HashMap<String, (String, String, String, String, String)>,
    oauth_grants: HashMap<String, (String, String)>,
    oauth_exchanges: usize,
    imports: Vec<(String, String, String)>,
    legacy_authorizations: usize,
    import_attempts: usize,
    fail_import: bool,
    /// Pipes tokens the OAuth provider was asked to revoke, oldest first.
    revoked: Vec<String>,
    fail_revoke: bool,
    /// Connected accounts deleted (user id, provider), each asked once.
    deleted: Vec<(String, String)>,
    omit_id_token: bool,
    omit_expires_in: bool,
    /// Access tokens Pipes refreshed: each asked for after its import's
    /// `expires_at`.
    refreshes: usize,
    /// An `add` for a person with an account already is refused, as Pipes
    /// does until WorkOS enables additional connections.
    refuse_additional: bool,
    /// The next delete of a connected account fails (503), deleting nothing.
    fail_delete: bool,
    /// The plural list fails (503) once this many more reads have answered.
    fail_list_after: Option<usize>,
    /// The most accounts a person connects at a provider (None: Pipes' 25).
    account_limit: Option<usize>,
    /// The next import is answered 504 and lands only when the test says
    /// (`land_deferred_import`): one whose outcome its caller cannot know.
    defer_import: bool,
    deferred: Option<Import>,
    /// Pipes' tokens' accounts (user id, provider, account id), for a
    /// revocation and for a test asking whose a token was.
    pipes_tokens: HashMap<String, (String, String, String)>,
    /// Refresh tokens the stand-in provider's exchanges handed out, each
    /// its grant.
    refreshable: HashMap<String, Refreshable>,
    /// Access tokens its refresh grant minted, oldest first.
    refreshed: Vec<String>,
    /// Refresh-grant requests asked, whatever they answered.
    refresh_asks: usize,
    refuse_refresh: bool,
    fail_refresh: bool,
}

/// A grant the stand-in provider's refresh renews: its account, its
/// client, its scopes, and whether its answers name a life.
#[derive(Clone, Debug)]
struct Refreshable {
    account: String,
    client: String,
    scopes: String,
    lives: bool,
}

/// Pipes' limit of accounts a person connects at a provider.
const ACCOUNTS_LIMIT: usize = 25;

/// A connected account at Pipes: the compatibility connection, or a
/// standard one an `add` made; whether it is still authorized, its label
/// (`account_display_name`), scopes and identifier as imported, and the
/// stand-in provider's account its grant is (none: a test's lever made it),
/// what Pipes keeps of its provider's token answers (`metadata`: an
/// import's that made it, or a test's lever), and when its access token
/// expires as imported (none: never imported), which Pipes refreshes at the
/// first token asked for after it.
#[derive(Clone, Debug)]
struct Account {
    id: String,
    compatibility: bool,
    authorized: bool,
    label: Option<String>,
    scopes: Option<Vec<String>>,
    identifier: Option<String>,
    created_at: String,
    grant: Option<String>,
    metadata: Value,
    expires_at: Option<String>,
}

/// A connected account as a test reads it, with no token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connected {
    pub id: String,
    /// The compatibility connection (the one a call naming none reaches).
    pub compatibility: bool,
    pub authorized: bool,
    pub label: Option<String>,
    /// Empty: none named.
    pub scopes: Vec<String>,
    pub identifier: Option<String>,
}

/// Which account an import lands on.
enum Target {
    /// The compatibility connection: made (a `POST`, none there), or
    /// updated, made when there is none (a `PUT` naming no account).
    Compatibility,
    /// Another account (`connection_intent: "add"`).
    Add,
    /// The account a `PUT` names.
    Named(String),
}

/// An import as it lands: (user id, provider), its label as sent (absent:
/// an update keeps the one there), the scopes it names (none: none kept),
/// its identifier (absent: an update keeps it), the account it lands on,
/// the provider's account its grant is, its metadata (a create's alone), and
/// when its access token expires.
struct Import {
    user: String,
    provider: String,
    label: Option<Value>,
    scopes: Option<Vec<String>>,
    identifier: Option<String>,
    target: Target,
    account: String,
    metadata: Option<Value>,
    expires_at: String,
}

impl Account {
    fn json(&self, user: &str, provider: &str) -> Value {
        json!({
            "object": "connected_account", "id": self.id, "provider_slug": provider,
            "connection_role": if self.compatibility { "compatibility" } else { "standard" },
            "account_identifier": self.identifier, "account_display_name": self.label, "user_id": user, "organization_id": null,
            "scopes": self.scopes.clone().unwrap_or_default(), "auth_method": "oauth",
            "state": if self.authorized { "connected" } else { "needs_reauthorization" },
            "created_at": self.created_at, "updated_at": self.created_at, "config": {},
        })
    }

    fn read(&self) -> Connected {
        Connected { id: self.id.clone(), compatibility: self.compatibility, authorized: self.authorized, label: self.label.clone(), scopes: self.scopes.clone().unwrap_or_default(), identifier: self.identifier.clone() }
    }
}

impl State {
    fn next(&mut self, prefix: &str) -> String {
        self.counter += 1;
        format!("{prefix}_{:026}", self.counter)
    }

    /// A new account of `user`'s at `provider`, oldest last.
    fn made(&mut self, user: &str, provider: &str, compatibility: bool) -> &mut Account {
        let id = self.next("data_installation");
        let created_at = crate::codestorage::iso(crate::codestorage::now_ms());
        let list = self.accounts.entry((user.to_string(), provider.to_string())).or_default();
        list.push(Account { id, compatibility, authorized: true, label: None, scopes: None, identifier: None, created_at, grant: None, metadata: json!({}), expires_at: None });
        list.last_mut().expect("just made")
    }

    /// `user`'s compatibility connection at `provider`, made when there is none.
    fn compatibility(&mut self, user: &str, provider: &str) -> &mut Account {
        let key = (user.to_string(), provider.to_string());
        match self.accounts.get(&key).and_then(|l| l.iter().position(|a| a.compatibility)) {
            Some(at) => &mut self.accounts.get_mut(&key).expect("listed")[at],
            None => self.made(user, provider, true),
        }
    }

    /// The account a call names (`connected_account_id`), else the
    /// compatibility connection.
    fn named(&self, user: &str, provider: &str, id: Option<&str>) -> Option<&Account> {
        let list = self.accounts.get(&(user.to_string(), provider.to_string()))?;
        match id {
            Some(id) => list.iter().find(|a| a.id == id),
            None => list.iter().find(|a| a.compatibility),
        }
    }

    /// An import lands: its account connected, its label set (a string),
    /// cleared (null) or, omitted, kept by an update (a new account has
    /// none), its scopes as named, and its identifier set, or kept. One
    /// naming an account deleted meanwhile lands nowhere. Answers the
    /// account.
    fn land(&mut self, i: Import) -> Option<Value> {
        let key = (i.user.clone(), i.provider.clone());
        let a = match &i.target {
            Target::Compatibility => self.compatibility(&i.user, &i.provider),
            Target::Add => self.made(&i.user, &i.provider, false),
            Target::Named(id) => self.accounts.get_mut(&key)?.iter_mut().find(|a| a.id == *id)?,
        };
        a.authorized = true;
        a.scopes = i.scopes;
        match i.label {
            Some(Value::String(label)) => a.label = Some(label),
            Some(Value::Null) => a.label = None,
            _ => {}
        }
        if let Some(identifier) = i.identifier {
            a.identifier = Some(identifier);
        }
        a.grant = Some(i.account.clone());
        if let Some(m) = i.metadata {
            a.metadata = m;
        }
        a.expires_at = Some(i.expires_at);
        let answer = a.json(&i.user, &i.provider);
        self.imports.push((i.user, i.provider, i.account));
        Some(answer)
    }

    /// The stand-in provider's refresh grant (RFC 6749 §6): a new access
    /// token for `refresh`, its client authenticated as at its exchange
    /// (`basic`: its header, checked before; `slack`: the Slack-shaped
    /// client's endpoint, whose refusals are 200 `ok: false` and whose
    /// refresh tokens rotate).
    fn refresh(&mut self, refresh: &str, client_id: &str, client_secret: &str, basic: bool, slack: bool) -> Response {
        let refused = |slack: bool| match slack {
            true => Response::json(200, &json!({ "ok": false, "error": "invalid_refresh_token" })),
            false => problem(400, "invalid_grant", "Token has been expired or revoked."),
        };
        self.refresh_asks += 1;
        if std::mem::take(&mut self.fail_refresh) {
            return problem(503, "temporarily_unavailable", "test refresh failure");
        }
        let Some(grant) = self.refreshable.get(refresh).cloned() else { return refused(slack) };
        let authenticated = match (basic, slack) {
            (true, _) => grant.client == BASIC_CLIENT.0,
            (_, true) => grant.client == SLACK_CLIENT.0 && client_id == SLACK_CLIENT.0 && client_secret == SLACK_CLIENT.1,
            _ => grant.client == "mock-connection-client" && client_id == "mock-connection-client" && client_secret == "mock-connection-secret",
        };
        if !authenticated {
            return match slack {
                true => Response::json(200, &json!({ "ok": false, "error": "invalid_client_id" })),
                false => problem(401, "invalid_client", "this client's id or secret"),
            };
        }
        if std::mem::take(&mut self.refuse_refresh) {
            self.refreshable.remove(refresh);
            return refused(slack);
        }
        let access = self.next("mock_access");
        self.refreshed.push(access.clone());
        if slack {
            // rotated: the one used works no more
            let rotated = self.next("mock_refresh");
            self.refreshable.remove(refresh);
            self.refreshable.insert(rotated.clone(), grant.clone());
            self.oauth_grants.insert(access.clone(), (rotated.clone(), grant.account.clone()));
            return Response::json(200, &json!({ "ok": true, "access_token": access, "refresh_token": rotated, "token_type": "user", "expires_in": 43200, "scope": grant.scopes.replace(' ', ",") }));
        }
        self.oauth_grants.insert(access.clone(), (refresh.to_string(), grant.account.clone()));
        let mut answer = json!({ "access_token": access, "token_type": "Bearer", "expires_in": 3600, "scope": grant.scopes, "instance_url": format!("https://{}.{ACCOUNT_HOSTS_UNDER}", grant.account) });
        if !grant.lives {
            answer.as_object_mut().expect("an answer").remove("expires_in");
        }
        Response::json(200, &answer)
    }

    /// A revocation of `token` at the provider, as Google's: it ends the
    /// whole grant of the provider's account it is for, so every Pipes
    /// account last imported from that account (or, a token Pipes minted
    /// for an account no import made, that one) needs authorizing again.
    fn revoke(&mut self, token: &str) {
        let minted = self.pipes_tokens.get(token).cloned();
        let grant = self.oauth_grants.get(token).map(|g| g.1.clone()).or_else(|| {
            let (user, provider, id) = minted.as_ref()?;
            self.accounts.get(&(user.clone(), provider.clone()))?.iter().find(|a| a.id == *id)?.grant.clone()
        });
        for ((user, provider), list) in self.accounts.iter_mut() {
            for a in list.iter_mut() {
                let ended = match &grant {
                    Some(g) => a.grant.as_ref() == Some(g),
                    None => minted.as_ref().is_some_and(|(u, p, id)| u == user && p == provider && *id == a.id),
                };
                if ended {
                    a.authorized = false;
                }
            }
        }
    }

    /// The user `email` signs in as, made the first time, and kept before
    /// it is handed out: one not kept is made no one (its id handed out
    /// again by the next, not after a restart to another email).
    fn user_for(&mut self, email: &str) -> std::io::Result<User> {
        if let Some(u) = self.users.iter().find(|u| u.email.eq_ignore_ascii_case(email)) {
            return Ok(u.clone());
        }
        let counter = self.counter;
        let user = User { id: self.next("user"), email: email.to_string(), verified: true };
        self.users.push(user.clone());
        if let Err(e) = self.keep() {
            self.users.pop();
            self.counter = counter;
            return Err(e);
        }
        Ok(user)
    }

    /// The users and the counter, written to `users_file` (whole, then
    /// moved into place, so a file is never half written).
    fn keep(&self) -> std::io::Result<()> {
        let Some(path) = &self.users_file else { return Ok(()) };
        let kept = serde_json::to_vec(&Kept { counter: self.counter, users: self.users.clone() }).expect("users serialize");
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, kept)?;
        std::fs::rename(&tmp, path)
    }
}

pub struct WorkOs {
    pub url: String,
    pub client_id: String,
    state: Arc<Mutex<State>>,
    gates: Arc<Gates>,
    _server: Server,
}

/// The stand-in provider's exchange and Pipes' import, each held by a test
/// (`pause`) until it lets them go (`resume`): a request waits outside the
/// state's lock (each has its thread), so the rest of the fake answers
/// meanwhile.
#[derive(Default)]
struct Gates {
    held: Mutex<HashMap<Gate, usize>>,
    changed: std::sync::Condvar,
}

/// What a test may hold.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Gate {
    /// `POST /test-oauth/token`, a callback's code exchange.
    Exchange,
    /// The exchange of one code alone (the code a callback brings back).
    ExchangeOf(String),
    /// `POST|PUT …/connected_accounts/…`, a callback's import.
    Import,
}

impl Gates {
    /// Waits while any of `gates` is held, counted as waiting at each.
    fn pass(&self, gates: &[Gate]) {
        let holding = |held: &HashMap<Gate, usize>| gates.iter().any(|g| held.contains_key(g));
        let mut held = self.held.lock().expect("gates");
        if !holding(&held) {
            return;
        }
        for g in gates {
            if let Some(n) = held.get_mut(g) {
                *n += 1;
            }
        }
        self.changed.notify_all();
        while holding(&held) {
            held = self.changed.wait(held).expect("gates");
        }
    }
}

fn problem(status: u16, error: &str, description: &str) -> Response {
    Response::json(status, &json!({ "error": error, "error_description": description }))
}

/// A refusal as WorkOS' API answers one (its `code`, and a `message`).
fn pipes_problem(status: u16, code: &str, message: &str) -> Response {
    Response::json(status, &json!({ "code": code, "message": message }))
}

fn redirect(to: &str) -> Response {
    Response::bytes(302, "text/plain", vec![]).with_header("location", to)
}

fn with_query(base: &str, pairs: &[(&str, &str)]) -> String {
    let q: Vec<String> = pairs.iter().map(|(k, v)| format!("{k}={}", enc(v))).collect();
    format!("{base}{}{}", if base.contains('?') { "&" } else { "?" }, q.join("&"))
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// An access token shaped like AuthKit's (a JWT); the platform reads its
/// `sid` and `auth_time` from the exchange's answer and never trusts them
/// from a browser, so the fake does not sign it.
fn access_token(user: &str, sid: &str, auth_time: i64, client_id: &str) -> String {
    let b64 = |v: Value| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string());
    format!(
        "{}.{}.fake",
        b64(json!({ "alg": "none", "typ": "JWT" })),
        b64(json!({ "iss": "https://api.workos.com", "sub": user, "sid": sid, "auth_time": auth_time, "client_id": client_id }))
    )
}

fn now_s() -> i64 {
    crate::codestorage::now_ms() / 1000
}

/// What the stand-in provider's connection asks for as read only
/// (`connection_oauth.access.read`).
pub const CONNECTION_SCOPES: [&str; 3] = ["mail.read", "files.read", "openid"];
/// What it asks for as read and write: read only's, and sending mail.
pub const CONNECTION_WRITE_SCOPES: [&str; 4] = ["mail.read", "files.read", "mail.send", "openid"];

/// The stand-in provider's client that authenticates with HTTP Basic, and
/// never in a request's body: its id and its secret.
pub const BASIC_CLIENT: (&str, &str) = ("mock-basic-client", "mock-basic-secret");

/// Whether `req` authenticates as the stand-in provider's Basic client:
/// its `Authorization` header alone (RFC 6749 §2.3.1), with neither its id
/// nor its secret in the form beside it.
fn basic_client(req: &Request, form: &HashMap<String, String>) -> bool {
    let expected = format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", BASIC_CLIENT.0, BASIC_CLIENT.1)));
    req.header("authorization") == Some(expected.as_str()) && !form.contains_key("client_id") && !form.contains_key("client_secret")
}

/// The stand-in provider's client that asks and answers as Slack does for
/// a user token: its authorization's scopes in `user_scope`, comma-joined
/// (a `scope`, its bot's, refused), and its token answer's grant under
/// `authed_user`, its scopes comma-joined, `token_type` `user`, beside
/// `ok` and its team. Its id and its secret.
pub const SLACK_CLIENT: (&str, &str) = ("mock-slack-client", "mock-slack-secret");

/// The stand-in provider's install page (`installing_connection_oauth`).
pub const INSTALL_PATH: &str = "/test-oauth/install";

/// The suffix the stand-in provider's accounts' own hosts are under: its
/// token answer names `https://<account>.<this>` (`instance_url`), as
/// Salesforce's names its org's.
pub const ACCOUNT_HOSTS_UNDER: &str = "my.oauth.test";

impl WorkOs {
    pub fn connection_oauth(&self) -> Value {
        let access = json!({ "read": { "scopes": CONNECTION_SCOPES }, "write": { "scopes": CONNECTION_WRITE_SCOPES } });
        json!({ "authorize": format!("{}/test-oauth/authorize", self.url), "exchange": format!("{}/test-oauth/token", self.url), "client_id": "mock-connection-client", "access": access, "revoke": format!("{}/test-oauth/revoke", self.url) })
    }

    /// Linear-shaped connection OAuth matching `deploy/providers/linear.jsonc`:
    /// separate `read` (`["read"]`) and `write` (`["write"]`) scopes.
    pub fn linear_connection_oauth(&self) -> Value {
        let access = json!({ "read": { "scopes": ["read"] }, "write": { "scopes": ["write"] } });
        json!({ "authorize": format!("{}/test-oauth/authorize", self.url), "exchange": format!("{}/test-oauth/token", self.url), "client_id": "mock-connection-client", "access": access, "revoke": format!("{}/test-oauth/revoke", self.url) })
    }

    /// The stand-in provider's connection as one whose app an admin
    /// installs in their account before anyone there connects (monday.com's,
    /// for an app in no marketplace): its install page beside it
    /// (`INSTALL_PATH`), which settings links to and no lane opens.
    pub fn installing_connection_oauth(&self) -> Value {
        let mut o = self.connection_oauth();
        o["install"] = format!("{}{INSTALL_PATH}?response_type=install", self.url).into();
        o
    }

    /// The stand-in provider's connection through its client that
    /// authenticates with HTTP Basic (`BASIC_CLIENT`; its row names
    /// `"client_auth": "basic"` beside this): the same consent, its own
    /// token and revocation endpoints.
    pub fn basic_connection_oauth(&self) -> Value {
        let mut o = self.connection_oauth();
        o["client_id"] = BASIC_CLIENT.0.into();
        o["exchange"] = format!("{}/test-oauth/basic/token", self.url).into();
        o["revoke"] = format!("{}/test-oauth/basic/revoke", self.url).into();
        o
    }

    /// The stand-in provider's connection through its Slack-shaped client
    /// (`SLACK_CLIENT`): read only, the row says where Slack asks for scopes
    /// and answers its grant (`format`), and names no revocation, as Slack's
    /// row names none.
    pub fn slack_connection_oauth(&self) -> Value {
        let mut o = self.connection_oauth();
        o["client_id"] = SLACK_CLIENT.0.into();
        o["exchange"] = format!("{}/test-oauth/slack/token", self.url).into();
        o["format"] = json!({ "scope_param": "user_scope", "scopes_joined": ",", "grant_at": "authed_user", "token_type": "user" });
        o["access"] = json!({ "read": { "scopes": CONNECTION_SCOPES } });
        o.as_object_mut().expect("a row").remove("revoke");
        o
    }

    /// The stand-in provider's connection as a provider with no read-only
    /// scope has it (Salesforce's): read and write alone, asking for read
    /// only's scopes (`CONNECTION_SCOPES`).
    pub fn one_access_connection_oauth(&self) -> Value {
        let mut o = self.connection_oauth();
        o["access"] = json!({ "write": { "scopes": CONNECTION_SCOPES } });
        o
    }

    /// The next code exchange answers no ID token, as a provider asked for no `openid`.
    pub fn omit_next_id_token(&self) { self.state.lock().expect("workos state").omit_id_token = true; }

    /// What Pipes keeps of `email`'s account at `provider` (its compatibility
    /// connection, made if there is none), as a refresh of it would.
    pub fn keep_metadata(&self, email: &str, provider: &str, metadata: Value) {
        let mut s = self.state.lock().expect("workos state");
        let user = s.user_for(email).expect("the fake keeps its users");
        s.compatibility(&user.id, provider).metadata = metadata;
    }

    /// What Pipes keeps of `email`'s compatibility connection at `provider`.
    pub fn metadata(&self, email: &str, provider: &str) -> Option<Value> {
        let s = self.state.lock().expect("workos state");
        let user = s.users.iter().find(|u| u.email.eq_ignore_ascii_case(email))?.id.clone();
        s.named(&user, provider, None).map(|a| a.metadata.clone())
    }

    /// The next code exchange names no `expires_in`, as Salesforce's never does.
    pub fn omit_next_expires_in(&self) { self.state.lock().expect("workos state").omit_expires_in = true; }

    /// How many access tokens Pipes refreshed: each asked for once its
    /// import's `expires_at` had passed.
    pub fn refreshes(&self) -> usize { self.state.lock().expect("workos state").refreshes }

    /// The access tokens the stand-in provider's refresh grant minted (a
    /// deployment that refreshes its own), oldest first.
    pub fn refreshed(&self) -> Vec<String> { self.state.lock().expect("workos state").refreshed.clone() }

    /// How many refresh-grant requests the stand-in provider was asked,
    /// whatever it answered.
    pub fn refresh_asks(&self) -> usize { self.state.lock().expect("workos state").refresh_asks }

    /// The next refresh at the stand-in provider is refused for good
    /// (`invalid_grant`; Slack's `invalid_refresh_token`), its refresh token
    /// gone, as a grant its person revoked.
    pub fn refuse_next_refresh(&self) { self.state.lock().expect("workos state").refuse_refresh = true; }

    /// The next refresh at the stand-in provider fails (503), as a provider
    /// that does not answer: its grant stays.
    pub fn fail_next_refresh(&self) { self.state.lock().expect("workos state").fail_refresh = true; }

    /// The refresh tokens the stand-in provider's exchanges gave its
    /// `account` that still refresh.
    pub fn refresh_tokens_of(&self, account: &str) -> Vec<String> {
        self.state.lock().expect("workos state").refreshable.iter().filter(|(_, g)| g.account == account).map(|(t, _)| t.clone()).collect()
    }

    /// Whether `refresh` still refreshes at the stand-in provider.
    pub fn refreshes_with(&self, refresh: &str) -> bool { self.state.lock().expect("workos state").refreshable.contains_key(refresh) }

    /// The refresh token behind an access token the stand-in provider
    /// handed out, as its grant holds it now.
    pub fn refresh_of(&self, access: &str) -> Option<String> { self.state.lock().expect("workos state").oauth_grants.get(access).map(|g| g.0.clone()) }

    /// The next import is answered 504, as one whose outcome its caller
    /// cannot know, and lands only at `land_deferred_import`.
    pub fn defer_next_import(&self) { self.state.lock().expect("workos state").defer_import = true; }

    /// The deferred import lands now, late: whether there was one.
    pub fn land_deferred_import(&self) -> bool {
        let mut s = self.state.lock().expect("workos state");
        let Some(import) = s.deferred.take() else { return false };
        s.land(import).is_some()
    }

    /// `gate`'s requests wait from now until `resume`.
    pub fn pause(&self, gate: Gate) {
        self.gates.held.lock().expect("gates").entry(gate).or_insert(0);
    }

    /// How many requests wait at `gate` (since it was held).
    pub fn paused(&self, gate: Gate) -> usize {
        self.gates.held.lock().expect("gates").get(&gate).copied().unwrap_or(0)
    }

    /// `gate`'s requests go on, and later ones pass.
    pub fn resume(&self, gate: Gate) {
        self.gates.held.lock().expect("gates").remove(&gate);
        self.gates.changed.notify_all();
    }

    /// The tokens revoked at the OAuth provider, oldest first: Pipes' for
    /// an account, or one the provider gave a callback.
    pub fn revoked(&self) -> Vec<String> { self.state.lock().expect("workos state").revoked.clone() }
    /// The next revocation fails (503), as a provider that does not answer.
    pub fn fail_next_revoke(&self) { self.state.lock().expect("workos state").fail_revoke = true; }
    /// The connected accounts deleted at Pipes: (user id, provider), oldest first.
    pub fn deleted(&self) -> Vec<(String, String)> { self.state.lock().expect("workos state").deleted.clone() }
    /// Whether Pipes holds an account of `email`'s at `provider`.
    pub fn holds(&self, email: &str, provider: &str) -> bool {
        !self.accounts(email, provider).is_empty()
    }

    /// `email`'s accounts at `provider`, oldest first.
    pub fn accounts(&self, email: &str, provider: &str) -> Vec<Connected> {
        let mut s = self.state.lock().expect("workos state");
        let user = s.user_for(email).expect("the fake keeps its users");
        s.accounts.get(&(user.id, provider.to_string())).map(|l| l.iter().map(Account::read).collect()).unwrap_or_default()
    }

    /// The account a token Pipes minted was for (its id).
    pub fn token_account(&self, token: &str) -> Option<String> {
        self.state.lock().expect("workos state").pipes_tokens.get(token).map(|t| t.2.clone())
    }

    /// Another account of `email`'s at `provider`, connected (a standard
    /// one, as an `add` makes it), named `identifier` and labeled `label`:
    /// its id.
    pub fn add_account(&self, email: &str, provider: &str, identifier: &str, label: &str) -> String {
        let mut s = self.state.lock().expect("workos state");
        let user = s.user_for(email).expect("the fake keeps its users");
        let a = s.made(&user.id, provider, false);
        a.identifier = Some(identifier.to_string());
        a.label = Some(label.to_string());
        a.id.clone()
    }

    /// While `refuse` holds, an `add` for a person with an account at the
    /// provider is 404 `multiple_connections_unavailable`, as Pipes answers
    /// until WorkOS enables additional connections.
    pub fn refuse_additional_accounts(&self, refuse: bool) { self.state.lock().expect("workos state").refuse_additional = refuse; }

    /// A person connects at most `n` accounts at a provider (None: Pipes' 25).
    pub fn limit_accounts(&self, n: Option<usize>) { self.state.lock().expect("workos state").account_limit = n; }

    /// The next delete of a connected account fails (503), deleting nothing,
    /// as Pipes not answering.
    pub fn fail_next_delete(&self) { self.state.lock().expect("workos state").fail_delete = true; }

    /// The plural list fails (503) once `reads` more reads have answered.
    pub fn fail_list_after(&self, reads: usize) { self.state.lock().expect("workos state").fail_list_after = Some(reads); }

    /// `email`'s account `id` at `provider` is connected (`true`), or comes
    /// to need authorizing again (`false`).
    pub fn authorize_account(&self, email: &str, provider: &str, id: &str, authorized: bool) {
        let mut s = self.state.lock().expect("workos state");
        let user = s.user_for(email).expect("the fake keeps its users");
        if let Some(a) = s.accounts.get_mut(&(user.id, provider.to_string())).and_then(|l| l.iter_mut().find(|a| a.id == id)) {
            a.authorized = authorized;
        }
    }

    pub fn connection_counts(&self) -> (usize, usize, usize) {
        let s = self.state.lock().expect("workos state");
        (s.oauth_exchanges, s.imports.len(), s.legacy_authorizations)
    }

    /// Attribution only: no token bytes in test diagnostics.
    pub fn imported_accounts(&self) -> Vec<(String, String, String)> {
        self.state.lock().expect("workos state").imports.clone()
    }

    pub fn fail_next_import(&self) { self.state.lock().expect("workos state").fail_import = true; }
    pub fn import_attempts(&self) -> usize { self.state.lock().expect("workos state").import_attempts }
    /// Serves on a free port for one environment: its client id and API key.
    pub fn start(client_id: &str, api_key: &str) -> std::io::Result<WorkOs> {
        Self::start_on(0, client_id, api_key)
    }

    pub fn start_on(port: u16, client_id: &str, api_key: &str) -> std::io::Result<WorkOs> {
        let state: Arc<Mutex<State>> = Arc::default();
        let (st, client, key) = (Arc::clone(&state), client_id.to_string(), api_key.to_string());
        let gates: Arc<Gates> = Arc::default();
        let gated = Arc::clone(&gates);
        // where the fake answers, for the consent URLs it gives (known once it listens)
        let base: Arc<Mutex<String>> = Arc::default();
        let at = Arc::clone(&base);
        let handler: Handler = Arc::new(move |req: &Request| {
            let q = |k: &str| req.query.get(k).cloned().unwrap_or_default();
            match (req.method.as_str(), req.path.as_str()) {
                ("POST", "/test-oauth/token" | "/test-oauth/basic/token" | "/test-oauth/slack/token") => {
                    let code = url::form_urlencoded::parse(&req.body).find(|(k, _)| k == "code").map(|(_, v)| v.into_owned()).unwrap_or_default();
                    gated.pass(&[Gate::Exchange, Gate::ExchangeOf(code)]);
                }
                ("POST" | "PUT", p) if p.starts_with("/user_management/users/") && p.contains("/connected_accounts/") => gated.pass(&[Gate::Import]),
                _ => {}
            }
            let mut s = st.lock().expect("workos state");
            match (req.method.as_str(), req.path.as_str()) {
                ("GET", "/test-oauth/authorize") => {
                    if !["mock-connection-client", BASIC_CLIENT.0, SLACK_CLIENT.0].contains(&q("client_id").as_str()) || q("response_type") != "code" || q("code_challenge_method") != "S256" { return problem(400, "invalid_request", "OAuth parameters"); }
                    // the Slack-shaped client's scopes, a person's: `user_scope`, comma-joined; a bot's `scope` is not asked
                    let slack = q("client_id") == SLACK_CLIENT.0;
                    if slack && (req.query.contains_key("scope") || q("user_scope").is_empty() || q("user_scope").contains(' ')) { return problem(400, "invalid_scope", "a user token's scopes are its user_scope, comma-joined"); }
                    let asked = if slack { q("user_scope").replace(',', " ") } else { q("scope") };
                    let Ok(mut back) = url::Url::parse(&q("redirect_uri")) else { return problem(400, "invalid_request", "callback"); };
                    if q("decline") != "yes" {
                        let code = s.next("oauth_code");
                        // the boxes the person left ticked: all, unless the test says
                        let granted = match req.query.get("grant") {
                            Some(grant) => asked.split(' ').filter(|s| grant.split(' ').any(|g| g == *s)).collect::<Vec<_>>().join(" "),
                            None => asked,
                        };
                        // the account signed in as: the test's (`account`), else
                        // `you`, as a person pressing Connect on the dev stack
                        // names none (their account `you@oauth.test`)
                        let account = Some(q("account")).filter(|a| !a.is_empty()).unwrap_or_else(|| "you".into());
                        s.oauth_codes.insert(code.clone(), (q("code_challenge"), q("redirect_uri"), granted, account, q("client_id")));
                        back.query_pairs_mut().append_pair("code", &code);
                    }
                    back.query_pairs_mut().append_pair("state", &q("state"));
                    redirect(back.as_str())
                }
                ("POST", path @ ("/test-oauth/token" | "/test-oauth/basic/token" | "/test-oauth/slack/token")) => {
                    s.oauth_exchanges += 1;
                    let form: HashMap<String, String> = url::form_urlencoded::parse(&req.body).into_owned().collect();
                    let f = |k: &str| form.get(k).map(String::as_str).unwrap_or("");
                    // the Basic client's endpoint: its header, before anything of the code is read
                    let basic = path == "/test-oauth/basic/token";
                    let slack = path == "/test-oauth/slack/token";
                    if basic && !basic_client(req, &form) { return problem(401, "invalid_client", "this client authenticates with HTTP Basic alone"); }
                    if f("grant_type") == "refresh_token" {
                        return s.refresh(f("refresh_token"), f("client_id"), f("client_secret"), basic, slack);
                    }
                    let Some((challenge, callback, scopes, account, client)) = s.oauth_codes.remove(f("code")) else {
                        // Slack answers its refusals 200, `ok: false`
                        if slack { return Response::json(200, &json!({ "ok": false, "error": "invalid_code" })); }
                        return problem(400, "invalid_grant", "code");
                    };
                    use sha2::Digest;
                    let actual = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(f("code_verifier").as_bytes()));
                    // a code is its client's: exchanged as that client authenticates, at its endpoint
                    let authenticated = match (basic, slack) {
                        (true, _) => client == BASIC_CLIENT.0,
                        (_, true) => client == SLACK_CLIENT.0 && f("client_id") == SLACK_CLIENT.0 && f("client_secret") == SLACK_CLIENT.1,
                        _ => client == "mock-connection-client" && f("client_id") == "mock-connection-client" && f("client_secret") == "mock-connection-secret",
                    };
                    if challenge != actual || callback != f("redirect_uri") || !authenticated || f("grant_type") != "authorization_code" {
                        // Slack answers its refusals 200, `ok: false`
                        if slack { return Response::json(200, &json!({ "ok": false, "error": "invalid_code" })); }
                        return problem(400, "invalid_grant", "binding");
                    }
                    let access = s.next("mock_access");
                    let refresh = s.next("mock_refresh");
                    // its account's own host, as Salesforce's answer names its org's (`instance_url`)
                    let mut grant = json!({ "access_token": access, "refresh_token": refresh, "token_type": "Bearer", "expires_in": 3600, "scope": scopes, "instance_url": format!("https://{account}.{ACCOUNT_HOSTS_UNDER}") });
                    // OpenID Connect's ID token beside the grant when `openid` was asked
                    // for, unsigned as the fake's AuthKit tokens are: its account's
                    // email, for this client
                    if scopes.split(' ').any(|s| s == "openid") && !std::mem::take(&mut s.omit_id_token) {
                        let b64 = |v: Value| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string());
                        let claims = json!({ "iss": "https://oauth.test", "aud": client, "sub": account, "email": format!("{account}@oauth.test"), "email_verified": true });
                        grant["id_token"] = format!("{}.{}.fake", b64(json!({ "alg": "none", "typ": "JWT" })), b64(claims)).into();
                    }
                    let lives = !std::mem::take(&mut s.omit_expires_in);
                    if !lives {
                        grant.as_object_mut().expect("a grant").remove("expires_in");
                    }
                    s.oauth_grants.insert(access.clone(), (refresh.clone(), account.clone()));
                    s.refreshable.insert(refresh.clone(), Refreshable { account: account.clone(), client: client.clone(), scopes: scopes.clone(), lives });
                    // Slack's answer: the person's grant under `authed_user`, beside its app and team, and no ID token
                    if slack {
                        let user = json!({ "id": format!("U{}", account.to_ascii_uppercase()), "scope": scopes.replace(' ', ","), "access_token": access, "token_type": "user", "refresh_token": refresh, "expires_in": 43200 });
                        return Response::json(200, &json!({ "ok": true, "app_id": "A0MOCK", "authed_user": user, "team": { "id": "T0MOCK", "name": "Mock" }, "enterprise": null, "is_enterprise_install": false }));
                    }
                    Response::json(200, &grant)
                }
                // RFC 7009 as Google answers it: a token Pipes or the provider handed out, or 400
                ("POST", path @ ("/test-oauth/revoke" | "/test-oauth/basic/revoke")) => {
                    if std::mem::take(&mut s.fail_revoke) { return problem(503, "unavailable", "test revocation failure"); }
                    let form: HashMap<String, String> = url::form_urlencoded::parse(&req.body).into_owned().collect();
                    // the Basic client's: as Zoom's, which refuses a revocation its client does not authenticate
                    if path == "/test-oauth/basic/revoke" && !basic_client(req, &form) { return problem(401, "invalid_client", "this client authenticates with HTTP Basic alone"); }
                    let token = form.get("token").cloned().unwrap_or_default();
                    let ours = s.tokens.values().flatten().any(|t| *t == token) || s.oauth_grants.contains_key(&token) || s.refreshable.contains_key(&token);
                    if form.len() != 1 || !ours { return problem(400, "invalid_token", "not a token handed out here"); }
                    s.revoke(&token);
                    // a refresh token's revocation ends its grant: never refreshed again
                    s.refreshable.remove(&token);
                    s.revoked.push(token);
                    Response::json(200, &json!({}))
                }
                ("POST" | "PUT", p) if p.starts_with("/user_management/users/") && p.contains("/connected_accounts/") => {
                    s.import_attempts += 1;
                    if std::mem::take(&mut s.fail_import) { return problem(503, "unavailable", "test import failure"); }
                    if req.header("authorization") != Some(format!("Bearer {key}").as_str()) { return problem(401, "unauthorized", "API key"); }
                    let Some((user, provider)) = p["/user_management/users/".len()..].split_once("/connected_accounts/") else { return problem(404, "not_found", "route"); };
                    if !s.users.iter().any(|u| u.id == user) { return problem(404, "not_found", "user"); }
                    let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
                    let listed = s.accounts.get(&(user.to_string(), provider.to_string())).cloned().unwrap_or_default();
                    // which account it lands on: the intent a POST's body
                    // names; the account a PUT's query names, as the SDK sends
                    let target = match (req.method.as_str(), body["connection_intent"].as_str(), req.query.get("connected_account_id")) {
                        (_, Some(intent), _) if intent != "add" => return pipes_problem(422, "invalid_connection_intent", "a body's intent is add"),
                        ("POST", _, Some(_)) => return pipes_problem(422, "invalid_request", "an import names no account"),
                        ("POST", None, None) if listed.iter().any(|a| a.compatibility) => return problem(409, "conflict", "already exists"),
                        ("POST", None, None) => Target::Compatibility,
                        ("POST", Some(_), None) if s.refuse_additional && !listed.is_empty() => return pipes_problem(404, "multiple_connections_unavailable", "Additional connections are not available for this environment."),
                        ("POST", Some(_), None) if listed.len() >= s.account_limit.unwrap_or(ACCOUNTS_LIMIT) => return pipes_problem(409, "connected_account_limit_reached", "This user has reached the connected account limit for this provider."),
                        ("POST", Some(_), None) => Target::Add,
                        (_, Some(_), _) => return pipes_problem(422, "invalid_connection_intent", "do not send add intent to PUT"),
                        (_, None, named) => match (named, req.query.get("connection_intent").map(String::as_str)) {
                            (None, Some(_)) => return pipes_problem(422, "invalid_request", "an intent needs the account it names"),
                            (_, Some(intent)) if intent != "reauthorize" => return pipes_problem(422, "invalid_connection_intent", "an update's intent is reauthorize"),
                            (None, None) => Target::Compatibility,
                            (Some(id), _) if listed.iter().any(|a| a.id == *id) => Target::Named(id.clone()),
                            (Some(_), _) => return pipes_problem(404, "not_found", "no such connected account"),
                        },
                    };
                    let Some((refresh, account)) = s.oauth_grants.get(body["access_token"].as_str().unwrap_or("")).cloned() else { return problem(422, "invalid_tokens", "not issued here"); };
                    if body["refresh_token"] != refresh || !body["expires_at"].is_string() || body["state"] != "connected" { return problem(422, "invalid_tokens", "token combination"); }
                    let scopes = serde_json::from_value::<Vec<String>>(body["scopes"].clone()).ok();
                    let identifier = body["account_identifier"].as_str().map(str::to_string);
                    // WorkOS: metadata is "not accepted on update"
                    if body.get("metadata").is_some() && req.method == "PUT" { return pipes_problem(422, "invalid_request", "metadata is not accepted on update"); }
                    let metadata = body.get("metadata").cloned();
                    let expires_at = body["expires_at"].as_str().unwrap_or_default().to_string();
                    let import = Import { user: user.into(), provider: provider.into(), label: body.get("account_display_name").cloned(), scopes, identifier, target, account, metadata, expires_at };
                    if std::mem::take(&mut s.defer_import) {
                        s.deferred = Some(import);
                        return problem(504, "gateway_timeout", "test import deferred: it lands later");
                    }
                    match s.land(import) {
                        Some(made) => Response::json(if req.method == "POST" { 201 } else { 200 }, &made),
                        None => pipes_problem(404, "not_found", "no such connected account"),
                    }
                }
                ("GET", "/user_management/authorize") | ("GET", "/user_management/authorize/as") => {
                    if q("client_id") != client {
                        return problem(400, "invalid_client", "unknown client_id");
                    }
                    if q("response_type") != "code" || q("redirect_uri").is_empty() {
                        return problem(400, "invalid_request", "response_type=code and a redirect_uri");
                    }
                    let back = q("redirect_uri");
                    if let Some(error) = s.next_error.take() {
                        return redirect(&with_query(&back, &[("error", &error), ("error_description", "a failure the test asked for"), ("state", &q("state"))]));
                    }
                    let email = q("login_hint");
                    // the browser's session answers, asking no one
                    if let Some((user, sid, auth_time)) = s.held.clone().filter(|_| email.is_empty()) {
                        let code = s.next("code");
                        s.codes.insert(code.clone(), (user, sid, auth_time));
                        return redirect(&with_query(&back, &[("code", &code), ("state", &q("state"))]));
                    }
                    if email.is_empty() {
                        // a person at a browser: who are you?
                        let fields: String = ["client_id", "redirect_uri", "response_type", "provider", "state"]
                            .iter()
                            .map(|k| format!(r#"<input type="hidden" name="{k}" value="{}">"#, q(k).replace('"', "&quot;")))
                            .collect();
                        let page = format!(
                            r#"<!doctype html><title>WorkOS (fake)</title><form action="/user_management/authorize/as" method="get">
<p>The WorkOS fake: sign in as</p>{fields}<input name="login_hint" value="dev@fragment.localhost" size="32"> <button>Sign in</button></form>"#
                        );
                        return Response::bytes(200, "text/html; charset=utf-8", page.into_bytes());
                    }
                    let user = match s.user_for(&email) {
                        Ok(u) => u,
                        Err(e) => return problem(503, "server_error", &format!("the fake could not keep its users: {e}")),
                    };
                    let (code, sid) = (s.next("code"), s.next("session"));
                    s.codes.insert(code.clone(), (user.id, sid, now_s()));
                    redirect(&with_query(&back, &[("code", &code), ("state", &q("state"))]))
                }
                ("POST", "/user_management/authenticate") => {
                    let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
                    if body["client_id"] != client.as_str() || body["client_secret"] != key.as_str() {
                        return problem(401, "invalid_client", "the client id or secret is wrong");
                    }
                    if body["grant_type"] != "authorization_code" {
                        return problem(400, "unsupported_grant_type", "authorization_code only");
                    }
                    let code = body["code"].as_str().unwrap_or("");
                    let Some((uid, sid, auth_time)) = s.codes.remove(code) else {
                        return problem(400, "invalid_grant", "the code is invalid or was used");
                    };
                    let user = s.users.iter().find(|u| u.id == uid).cloned().expect("a code names a user");
                    Response::json(
                        200,
                        &json!({
                            "user": {
                                "object": "user", "id": user.id, "email": user.email, "email_verified": user.verified,
                                "first_name": null, "last_name": null, "profile_picture_url": null,
                                "created_at": "2026-09-24T00:00:00.000Z", "updated_at": "2026-09-24T00:00:00.000Z",
                            },
                            "organization_id": null,
                            "access_token": access_token(&user.id, &sid, auth_time, &client),
                            "refresh_token": format!("refresh_{sid}"),
                            "authentication_method": "Password",
                        }),
                    )
                }
                ("GET", "/user_management/sessions/logout") => {
                    let sid = q("session_id");
                    if sid.is_empty() {
                        return problem(400, "invalid_request", "session_id");
                    }
                    if s.held.as_ref().is_some_and(|(_, held, _)| *held == sid) {
                        s.held = None;
                    }
                    s.ended.push(sid);
                    match q("return_to") {
                        r if r.is_empty() => Response::bytes(200, "text/plain", b"signed out".to_vec()),
                        r => redirect(&r),
                    }
                }
                ("POST", p) if p.starts_with("/data-integrations/") && p.ends_with("/authorize") => {
                    s.legacy_authorizations += 1;
                    if req.header("authorization") != Some(format!("Bearer {key}").as_str()) {
                        return problem(401, "unauthorized", "the API key is wrong");
                    }
                    let provider = p["/data-integrations/".len()..p.len() - "/authorize".len()].to_string();
                    let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
                    let Some(user) = body["user_id"].as_str().filter(|u| s.users.iter().any(|x| x.id == *u)).map(str::to_string) else {
                        return problem(404, "not_found", "no such user");
                    };
                    let state = s.next("pipes_state");
                    s.consents.insert(state.clone(), (user, provider));
                    let url = format!("{}/pipes/consent?state={state}", at.lock().expect("workos base"));
                    Response::json(200, &json!({ "url": url, "state": state }))
                }
                // the user's browser, consenting: the account is connected
                ("GET", "/pipes/consent") => match s.consents.remove(&q("state")) {
                    Some((user, provider)) => {
                        s.compatibility(&user, &provider).authorized = true;
                        Response::bytes(200, "text/html; charset=utf-8", format!("<!doctype html><title>Connected</title><p>{provider} is connected. You can close this window.</p>").into_bytes())
                    }
                    None => problem(400, "invalid_request", "this consent was used or never given"),
                },
                // a connected account's state, with no token in it
                ("GET", p) if p.starts_with("/user_management/users/") && p.contains("/connected_accounts/") => {
                    if req.header("authorization") != Some(format!("Bearer {key}").as_str()) {
                        return problem(401, "unauthorized", "the API key is wrong");
                    }
                    let rest = &p["/user_management/users/".len()..];
                    let Some((user, provider)) = rest.split_once("/connected_accounts/") else { return problem(404, "not_found", "no such route") };
                    s.states_read += 1;
                    match s.named(user, provider, req.query.get("connected_account_id").map(String::as_str)) {
                        None => problem(404, "not_found", "no connected account"),
                        Some(a) => Response::json(200, &a.json(user, provider)),
                    }
                }
                // a person's providers, each with every account of theirs
                // there (with the plural opt-in), oldest first
                ("GET", p) if p.starts_with("/user_management/users/") && p.ends_with("/data_providers") => {
                    if req.header("authorization") != Some(format!("Bearer {key}").as_str()) {
                        return problem(401, "unauthorized", "the API key is wrong");
                    }
                    let user = &p["/user_management/users/".len()..p.len() - "/data_providers".len()];
                    if !s.users.iter().any(|u| u.id == user) { return pipes_problem(404, "not_found", "user"); }
                    match s.fail_list_after {
                        Some(0) => {
                            s.fail_list_after = None;
                            return pipes_problem(503, "unavailable", "test list failure");
                        }
                        Some(n) => s.fail_list_after = Some(n - 1),
                        None => {}
                    }
                    s.states_read += 1;
                    let plural = q("supports_multiple_connections") == "true";
                    let mut data: Vec<Value> = s.accounts.iter().filter(|((u, _), _)| u == user).map(|((_, provider), list)| {
                        let compatibility = list.iter().find(|a| a.compatibility).map(|a| a.json(user, provider));
                        let mut entry = json!({ "object": "data_provider", "slug": provider, "connection_owner": "user", "connected_account": compatibility });
                        if plural {
                            entry["connected_accounts"] = list.iter().map(|a| a.json(user, provider)).collect();
                        }
                        entry
                    }).collect();
                    data.sort_by(|a, b| a["slug"].as_str().cmp(&b["slug"].as_str()));
                    Response::json(200, &json!({ "object": "list", "data": data, "list_metadata": {} }))
                }
                // a connected account deleted: its tokens go; 404 when there is none
                ("DELETE", p) if p.starts_with("/user_management/users/") && p.contains("/connected_accounts/") => {
                    if req.header("authorization") != Some(format!("Bearer {key}").as_str()) {
                        return problem(401, "unauthorized", "the API key is wrong");
                    }
                    if std::mem::take(&mut s.fail_delete) { return pipes_problem(503, "unavailable", "test delete failure"); }
                    let Some((user, provider)) = p["/user_management/users/".len()..].split_once("/connected_accounts/") else { return problem(404, "not_found", "no such route") };
                    let Some(id) = s.named(user, provider, req.query.get("connected_account_id").map(String::as_str)).map(|a| a.id.clone()) else { return problem(404, "not_found", "no connected account") };
                    let key = (user.to_string(), provider.to_string());
                    let list = s.accounts.get_mut(&key).expect("named");
                    list.retain(|a| a.id != id);
                    if list.is_empty() {
                        s.accounts.remove(&key);
                    }
                    s.deleted.push(key);
                    Response::bytes(204, "text/plain", vec![])
                }
                // a token (`/token`), or a credential with what Pipes keeps of
                // the account's provider answers (`/credentials`)
                ("POST", p) if p.starts_with("/data-integrations/") && (p.ends_with("/token") || p.ends_with("/credentials")) => {
                    if req.header("authorization") != Some(format!("Bearer {key}").as_str()) {
                        return problem(401, "unauthorized", "the API key is wrong");
                    }
                    let credential = p.ends_with("/credentials");
                    let provider = p["/data-integrations/".len()..p.rfind('/').expect("a vend's path")].to_string();
                    let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
                    let Some(user) = body["user_id"].as_str().filter(|u| s.users.iter().any(|x| x.id == *u)).map(str::to_string) else {
                        return problem(404, "not_found", "no such user");
                    };
                    // the account it names; with the plural opt-in and none
                    // named, the one there is, or a refusal while several
                    let named = body["connected_account_id"].as_str();
                    let listed = s.accounts.get(&(user.clone(), provider.clone())).map(Vec::len).unwrap_or(0);
                    if named.is_none() && body["supports_multiple_connections"] == true && listed > 1 {
                        return pipes_problem(409, "account_selection_required", &format!("Several connected accounts match this user for '{provider}'. Name one with a connected account id."));
                    }
                    let account = match (named, body["supports_multiple_connections"] == true) {
                        (None, true) => s.accounts.get(&(user.clone(), provider.clone())).and_then(|l| l.first()).cloned(),
                        (named, _) => s.named(&user, &provider, named).cloned(),
                    };
                    match account.as_ref().map(|a| a.authorized) {
                        None => Response::json(200, &json!({ "active": false, "error": "not_installed" })),
                        Some(false) => Response::json(200, &json!({ "active": false, "error": "needs_reauthorization" })),
                        Some(true) => {
                            let account = account.expect("matched");
                            // an access token past its import's expiry is refreshed first
                            let now = fragment_core::export::rfc3339(crate::codestorage::now_ms());
                            if account.expires_at.as_ref().is_some_and(|e| *e <= now) {
                                s.refreshes += 1;
                                let later = fragment_core::export::rfc3339(crate::codestorage::now_ms() + 3_600_000);
                                let held = s.accounts.get_mut(&(user.clone(), provider.clone())).and_then(|l| l.iter_mut().find(|a| a.id == account.id));
                                held.expect("the account vended").expires_at = Some(later);
                            }
                            let token = s.next(&format!("pipes_{provider}"));
                            s.pipes_tokens.insert(token.clone(), (user.clone(), provider.clone(), account.id.clone()));
                            // what the account holds, and what of the connection's asks it lacks
                            let scopes = account.scopes.clone().unwrap_or_default();
                            let missing: Vec<&str> = if scopes.is_empty() { vec![] } else { CONNECTION_SCOPES.into_iter().filter(|c| !scopes.iter().any(|s| s == c)).collect() };
                            s.tokens.entry(provider).or_default().push(token.clone());
                            let expires = crate::codestorage::iso(crate::codestorage::now_ms() + 3_600_000);
                            let answer = match credential {
                                true => json!({ "active": true, "credential": { "object": "credential", "auth_method": "oauth", "value": token, "expires_at": expires, "scopes": scopes, "missing_scopes": missing, "metadata": account.metadata, "config": {} } }),
                                false => json!({ "active": true, "access_token": { "object": "access_token", "access_token": token, "expires_at": expires, "scopes": scopes, "missing_scopes": missing } }),
                            };
                            Response::json(200, &answer)
                        }
                    }
                }
                _ => problem(404, "not_found", "no such route"),
            }
        });
        let server = Server::start(port, handler)?;
        *base.lock().expect("workos base") = server.url.clone();
        Ok(WorkOs { url: server.url.clone(), client_id: client_id.to_string(), state, gates, _server: server })
    }

    /// The user an email signs in as (made the first time).
    pub fn user(&self, email: &str) -> User {
        self.state.lock().expect("workos state").user_for(email).expect("the fake keeps its users")
    }

    /// A user's email changes; their id does not.
    pub fn set_email(&self, id: &str, email: &str) {
        let mut s = self.state.lock().expect("workos state");
        if let Some(u) = s.users.iter_mut().find(|u| u.id == id) {
            u.email = email.to_string();
        }
        s.keep().expect("the fake keeps its users");
    }

    /// Its users kept in `path` from now on: those the file holds come back
    /// (with the counter, so no id is handed out again), and each made or
    /// changed after is written there. Answers how many came back.
    pub fn keep_users_in(&self, path: &Path) -> std::io::Result<usize> {
        let mut s = self.state.lock().expect("workos state");
        if path.exists() {
            let kept: Kept = serde_json::from_slice(&std::fs::read(path)?).map_err(std::io::Error::other)?;
            s.counter = s.counter.max(kept.counter);
            for u in kept.users {
                if !s.users.iter().any(|x| x.id == u.id) {
                    s.users.push(u);
                }
            }
        }
        s.users_file = Some(path.to_path_buf());
        s.keep()?;
        Ok(s.users.len())
    }

    /// Subjects a registry already signs people in by (`(subject, email)`),
    /// each its user as it is: handed to that email alone, never made again
    /// for another (the counter goes past every one of the fake's own
    /// form). Kept, when users are (`keep_users_in`); answers how many were
    /// new to it.
    pub fn adopt(&self, subjects: &[(String, String)]) -> std::io::Result<usize> {
        let mut s = self.state.lock().expect("workos state");
        let mut new = 0;
        for (subject, email) in subjects {
            if let Some(n) = subject.strip_prefix("user_").and_then(|n| n.parse::<u64>().ok()) {
                s.counter = s.counter.max(n);
            }
            if !s.users.iter().any(|u| u.id == *subject) {
                s.users.push(User { id: subject.clone(), email: email.clone(), verified: true });
                new += 1;
            }
        }
        s.keep()?;
        Ok(new)
    }

    /// Whether WorkOS has verified a user's email.
    pub fn set_verified(&self, id: &str, verified: bool) {
        let mut s = self.state.lock().expect("workos state");
        if let Some(u) = s.users.iter_mut().find(|u| u.id == id) {
            u.verified = verified;
        }
        s.keep().expect("the fake keeps its users");
    }

    /// The next authorize redirects back with this error.
    pub fn fail_next(&self, error: &str) {
        self.state.lock().expect("workos state").next_error = Some(error.to_string());
    }

    /// `email`'s account at `provider` is connected (`true`), or comes to
    /// need authorizing again (`false`).
    pub fn connect(&self, email: &str, provider: &str, authorized: bool) {
        let mut s = self.state.lock().expect("workos state");
        let user = s.user_for(email).expect("the fake keeps its users");
        s.compatibility(&user.id, provider).authorized = authorized;
    }

    /// `email`'s account at `provider` is labeled `label` (its
    /// `account_display_name`), as a connect through the platform sets it.
    pub fn label(&self, email: &str, provider: &str, label: &str) {
        let mut s = self.state.lock().expect("workos state");
        let user = s.user_for(email).expect("the fake keeps its users");
        s.compatibility(&user.id, provider).label = Some(label.to_string());
    }

    /// `email`'s account at `provider` holds `scopes` (its `scopes`), as a
    /// connect through the platform imports what the person allowed.
    pub fn grant(&self, email: &str, provider: &str, scopes: &[&str]) {
        let mut s = self.state.lock().expect("workos state");
        let user = s.user_for(email).expect("the fake keeps its users");
        s.compatibility(&user.id, provider).scopes = Some(scopes.iter().map(|s| s.to_string()).collect());
    }

    /// The scopes `email`'s account at `provider` holds, as imported
    /// (empty: none named): its compatibility connection's, else its oldest's.
    pub fn scopes(&self, email: &str, provider: &str) -> Vec<String> {
        let accounts = self.accounts(email, provider);
        accounts.iter().find(|a| a.compatibility).or(accounts.first()).map(|a| a.scopes.clone()).unwrap_or_default()
    }

    /// How many connected accounts' states were read.
    pub fn states_read(&self) -> u64 {
        self.state.lock().expect("workos state").states_read
    }

    /// The access tokens handed out for `provider`, oldest first.
    pub fn tokens(&self, provider: &str) -> Vec<String> {
        self.state.lock().expect("workos state").tokens.get(provider).cloned().unwrap_or_default()
    }

    /// Sessions ended through the logout URL.
    pub fn ended(&self) -> Vec<String> {
        self.state.lock().expect("workos state").ended.clone()
    }

    /// The browser holds a session as `email` (made the first time),
    /// authenticated `age_s` ago: an authorize without `login_hint` is
    /// answered from it until its logout. Answers its id.
    pub fn hold(&self, email: &str, age_s: i64) -> String {
        let mut s = self.state.lock().expect("workos state");
        let (user, sid) = (s.user_for(email).expect("the fake keeps its users"), s.next("session"));
        s.held = Some((user.id, sid.clone(), now_s() - age_s));
        sid
    }

    /// The id of the session the browser holds, while it does.
    pub fn held(&self) -> Option<String> {
        self.state.lock().expect("workos state").held.as_ref().map(|(_, sid, _)| sid.clone())
    }
}

#[cfg(test)]
mod tests;
