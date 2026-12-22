//! The deployment's keys, held in its Cloudflare Secrets Store and bound to
//! the platform Worker by name (docs/secrets.md; the bindings' names are
//! `fragment_core::secrets_store`'s): the host secret that seals values at
//! rest, the code.storage org key, WorkOS's client id and API key, Stripe's,
//! the keys of the models the route runs on OpenAI-compatible APIs (Finite
//! Private's), the operator's keys a computer's swap sends, and the key the
//! admin asks private homes with; and what is
//! derived from the
//! host secret: the key placeholders' tags are made with (`tag_keys`).
//! This file is the one place the cell reads them (`secret`), through a
//! per-isolate cache that holds a value at most a minute
//! (`secrets_store::CACHE_MS_MAX`), so a value set again in the store is in
//! use everywhere within a minute, with no deploy.
//!
//! Only the platform Worker's env holds the bindings. An app runs in an
//! isolate of its own from the Worker Loader, with an env the platform
//! builds (`js::app_env`), so no author code can name one. A value sealed
//! here names the Durable Object that sealed it (its class and id:
//! `scope`), so it opens only there.

use std::cell::RefCell;

use fragment_core::codestorage::{Claims, OrgKey};
#[cfg(feature = "registry")]
use fragment_core::connection_accounts::{imported, Import, Imported};
use fragment_core::seal::{self, SealError};
use fragment_core::secrets_store::{self as store, Cache};
use fragment_proto::ErrorCode;
use serde_json::{json, Value};
use worker::{Env, Headers, Method, Request, RequestInit, State};

use crate::config::Config;
use crate::error::{CellError, CellResult};
use crate::js;

/// The longest code.storage token signed, as for an editor's storage token.
const JWT_TTL_MAX_S: i64 = 900;
const CODESTORAGE_SCOPES: [&str; 4] = ["git:read", "git:write", "repo:write", "org:read"];
/// A WorkOS call's deadline, its answer read whole, and how much of it is
/// read (its answers are a user, a token, or a link: a few KiB).
pub(crate) const VENDOR_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
const VENDOR_ANSWER_MAX_BYTES: usize = 64 * 1024;
/// A glance's query to Workers Observability: its deadline (the queries run
/// together, so the page waits about this at most), and its answer read
/// whole (`glance::GROUPS_MAX` groups of a computer's id each: some 200 KB).
const OBSERVABILITY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);
const OBSERVABILITY_ANSWER_MAX_BYTES: usize = 1024 * 1024;

thread_local! {
    /// What each binding read last (`secrets_store::Cache`: a minute at most).
    static CACHE: RefCell<Cache> = const { RefCell::new(Cache::new()) };
    /// The org key, parsed, and the PEM it was parsed from: parsed again
    /// only when the store's value changes.
    static ORG_KEY: RefCell<Option<(String, OrgKey)>> = const { RefCell::new(None) };
}

/// Whether the deployment binds `binding` (a deploy binds what its config
/// names; dev and the e2e, what devstack seeds). Anything else under that
/// name, a Worker secret an earlier deploy left among them, is no binding.
pub fn bound(env: &Env, binding: &str) -> bool {
    env.secret_store(binding).is_ok()
}

/// The secret bound as `binding`, read through the cache; `None` when
/// nothing is bound there. A binding whose secret the store does not hold,
/// or holds empty, is an error: the deploy checks every one exists first.
async fn secret(env: &Env, binding: &str) -> CellResult<Option<String>> {
    let now_ms = js::now_ms();
    if let Some(value) = CACHE.with(|c| c.borrow().fresh(binding, now_ms).map(str::to_string)) {
        return Ok(Some(value));
    }
    let Ok(bound) = env.secret_store(binding) else { return Ok(None) };
    let read = bound.get().await.map_err(|e| CellError::host(format!("the secret bound as {binding} could not be read from the store: {e}")))?;
    let value = read.map(|v| v.trim().to_string()).unwrap_or_default();
    if value.is_empty() {
        return Err(CellError::host(format!("the secret bound as {binding} is missing from the store, or empty")));
    }
    CACHE.with(|c| c.borrow_mut().put(binding, value.clone(), now_ms));
    Ok(Some(value))
}

/// The secret bound as `binding`, which this fleet must have.
async fn required(env: &Env, binding: &str) -> CellResult<String> {
    secret(env, binding).await?.ok_or_else(|| CellError::host(format!("no secret is bound as {binding} (cargo xtask deploy binds it from the config)")))
}

/// The Durable Object `class` whose state is `state`, as a sealed value
/// names it.
pub fn scope(class: &str, state: &State) -> String {
    format!("{class}:{}", state.id())
}

/// The host secrets, the current one first: the previous one after it
/// while a rotation runs. None at all when no host secret is bound (which
/// `seal` refuses).
async fn host_secrets(env: &Env) -> CellResult<Vec<String>> {
    let Some(current) = secret(env, store::HOST_SECRET).await? else { return Ok(vec![]) };
    let mut hosts = vec![current];
    if let Some(previous) = secret(env, store::HOST_SECRET_PREVIOUS).await? {
        hosts.push(previous);
    }
    assert!((1..=2).contains(&hosts.len()), "the current host secret, and at most one before it");
    Ok(hosts)
}

fn sealing(e: SealError) -> CellError {
    match e {
        SealError::Malformed | SealError::TooLarge(_) => CellError::invalid(e.to_string()),
        SealError::NoHostSecret | SealError::WeakHostSecret | SealError::UnknownKey(_) | SealError::Corrupt => CellError::host(e.to_string()),
    }
}

/// `plaintext`, sealed for `scope`.
pub async fn seal(env: &Env, scope: &str, plaintext: &[u8]) -> CellResult<String> {
    let hosts = host_secrets(env).await?;
    let hosts: Vec<&str> = hosts.iter().map(String::as_str).collect();
    seal::seal(&hosts, scope, plaintext, js::random_bytes()).map_err(sealing)
}

pub struct Opened {
    pub plaintext: Vec<u8>,
    /// The value sealed again under the current host secret (it was sealed
    /// under a previous one): store it.
    pub resealed: Option<String>,
}

/// Opens a value sealed for `scope`.
pub async fn open(env: &Env, scope: &str, sealed: &str) -> CellResult<Opened> {
    let hosts = host_secrets(env).await?;
    let hosts: Vec<&str> = hosts.iter().map(String::as_str).collect();
    let opened = seal::open(&hosts, scope, sealed).map_err(sealing)?;
    let resealed = if opened.stale { Some(seal::seal(&hosts, scope, &opened.plaintext, js::random_bytes()).map_err(sealing)?) } else { None };
    Ok(Opened { plaintext: opened.plaintext, resealed })
}

/// A new nostr key: (public key hex, its secret sealed for `scope`).
pub async fn nostr_keypair(env: &Env, scope: &str) -> CellResult<(String, String)> {
    let keys = new_nostr_keys();
    Ok((keys.pubkey_hex().to_string(), seal(env, scope, keys.secret_hex().as_bytes()).await?))
}

fn new_nostr_keys() -> fragment_nip98::Keys {
    loop {
        // a 32-byte string outside the curve's order is astronomically rare; draw again
        if let Some(k) = fragment_nip98::Keys::from_secret_hex(&js::random_hex::<32>()) {
            break k;
        }
    }
}

/// What a person's own key is sealed for: that person alone, so a sealed
/// key moved to another person's row does not open.
#[cfg(feature = "registry")]
pub fn person_scope(identity: &str) -> String {
    format!("person:{identity}")
}

/// A new person's own key (docs/cloudflare-v1.md, decisions 45 and 46):
/// (its public key hex, its secret sealed for the person it makes).
#[cfg(feature = "registry")]
pub async fn person_keypair(env: &Env) -> CellResult<(String, String)> {
    let keys = new_nostr_keys();
    let pubkey = keys.pubkey_hex().to_string();
    let sealed = seal(env, &person_scope(&fragment_core::npub::identity_of(&pubkey)), keys.secret_hex().as_bytes()).await?;
    Ok((pubkey, sealed))
}

/// What a connection's key (an MCP client's: registry/object/oauth.rs)
/// is sealed for: that key alone, so a sealed secret moved to another
/// key's row does not open.
#[cfg(feature = "registry")]
pub fn connection_scope(key: &str) -> String {
    format!("connection:{key}")
}

/// A new connection's key: (its public key hex, its secret sealed for it).
#[cfg(feature = "registry")]
pub async fn connection_keypair(env: &Env) -> CellResult<(String, String)> {
    let keys = new_nostr_keys();
    let pubkey = keys.pubkey_hex().to_string();
    let sealed = seal(env, &connection_scope(&pubkey), keys.secret_hex().as_bytes()).await?;
    Ok((pubkey, sealed))
}

/// A code.storage JWT for the configured org: (token, expiry in ms).
pub async fn codestorage_token(env: &Env, org: &str, repo: &str, sub: &str, scopes: &[&str], ttl_s: i64) -> CellResult<(String, i64)> {
    assert!((1..=JWT_TTL_MAX_S).contains(&ttl_s), "a code.storage token lives 1..={JWT_TTL_MAX_S} s, not {ttl_s}");
    assert!(!scopes.is_empty() && scopes.iter().all(|s| CODESTORAGE_SCOPES.contains(s)), "scopes are some of {CODESTORAGE_SCOPES:?}");
    let pem = required(env, store::CODESTORAGE_KEY).await?;
    let iat = js::now_ms() / 1000;
    let claims = Claims { iss: org, sub, repo, scopes, iat, exp: iat + ttl_s };
    let token = ORG_KEY.with(|k| {
        let mut k = k.borrow_mut();
        let parsed = matches!(&*k, Some((from, _)) if *from == pem);
        if !parsed {
            let key = OrgKey::from_pem(&pem).map_err(|e| CellError::host(format!("{}: {e}", store::CODESTORAGE_KEY)))?;
            *k = Some((pem.clone(), key));
        }
        Ok::<_, CellError>(k.as_ref().expect("parsed above").1.token(&claims))
    })?;
    Ok((token, (iat + ttl_s) * 1000))
}

/// The WorkOS environment this fleet signs people in with: its client id
/// (bound as `WORKOS_CLIENT`) and its API's base (`WORKOS_API_URL`).
pub struct WorkOs<'a> {
    pub client_id: String,
    pub api: &'a str,
}

impl WorkOs<'_> {
    /// Who vouches for a person's subject: this environment. A person is
    /// keyed by `(issuer, subject)`, so finite.computer's login (another
    /// environment) is another issuer (docs/cloudflare-v1.md, R15).
    pub fn issuer(&self) -> String {
        format!("workos:{}", self.client_id)
    }
}

/// One query of the operators' glance (`fragment_core::glance::Question`)
/// to the account's Workers Observability, with its read-only key (bound
/// as `OBSERVABILITY_READ`): Cloudflare's answer, whatever its status (an
/// error is in it: `glance::uniq_of`), read whole within
/// `OBSERVABILITY_TIMEOUT` and `OBSERVABILITY_ANSWER_MAX_BYTES`.
pub async fn observability_query(env: &Env, o: &crate::config::ObservabilityConfig, body: &Value) -> CellResult<Value> {
    let key = required(env, store::OBSERVABILITY_READ).await?;
    let headers = Headers::new();
    headers.set("content-type", "application/json")?;
    headers.set("authorization", &format!("Bearer {key}"))?;
    let mut init = RequestInit::new();
    init.with_method(Method::Post).with_headers(headers).with_body(Some(body.to_string().into()));
    let req = Request::new_with_init(&format!("{}/accounts/{}/workers/observability/telemetry/query", o.api, o.account_id), &init)?;
    let a = crate::cs::fetch_all(req, OBSERVABILITY_TIMEOUT, OBSERVABILITY_ANSWER_MAX_BYTES).await.map_err(|e| CellError::new(ErrorCode::UpstreamFailed, format!("Workers Observability did not answer: {}", e.message)))?;
    if a.cut {
        return Err(CellError::new(ErrorCode::UpstreamFailed, format!("Workers Observability answered more than {OBSERVABILITY_ANSWER_MAX_BYTES} bytes")));
    }
    serde_json::from_slice(&a.body).map_err(|e| CellError::new(ErrorCode::UpstreamFailed, format!("Workers Observability answered {} with no JSON: {e}", a.status)))
}

/// The account's restricted Stripe key (bound as `STRIPE_KEY`).
pub async fn stripe_key(env: &Env) -> CellResult<String> {
    required(env, store::STRIPE_KEY).await
}

/// This deployment's webhook endpoint's signing secret: bound as
/// `STRIPE_WEBHOOK`, or, on a branch deployment, the Worker secret its
/// deploy uploads with its own endpoint's (`FRAGMENT_STRIPE_WEBHOOK`;
/// decision 58), as it does the test secret.
pub async fn stripe_webhook_secret(env: &Env) -> CellResult<String> {
    if let Some(s) = secret(env, store::STRIPE_WEBHOOK).await? {
        return Ok(s);
    }
    let branch = !crate::config::Config::from_env(env).host_label_suffix().is_empty();
    let worker = env.secret("FRAGMENT_STRIPE_WEBHOOK").ok().map(|s| s.to_string().trim().to_string()).filter(|s| !s.is_empty());
    match (branch, worker) {
        (true, Some(s)) => Ok(s),
        _ => Err(CellError::host(format!("no secret is bound as {} (cargo xtask deploy binds it from the config)", store::STRIPE_WEBHOOK))),
    }
}

/// The fleet's WorkOS environment, when sign-in is configured (`cfg.workos`).
pub async fn workos<'a>(env: &Env, cfg: &'a impl crate::config::Connecting) -> CellResult<WorkOs<'a>> {
    let api = &cfg.workos()?.api;
    let client_id = required(env, store::WORKOS_CLIENT).await?;
    Ok(WorkOs { client_id, api })
}

/// POSTs `body` as JSON with a bearer key: (status, JSON answer or null),
/// read whole within `VENDOR_TIMEOUT`. Not reaching the host in time is
/// `UpstreamFailed`; an answer over `VENDOR_ANSWER_MAX_BYTES` is null.
async fn post_json(url: &str, method: Method, bearer: Option<&str>, body: Option<&Value>, host: &str) -> CellResult<(u16, Value)> {
    let (status, bytes) = post(url, method, bearer, body, host).await?;
    Ok((status, serde_json::from_slice(&bytes).unwrap_or(Value::Null)))
}

/// `post_json`'s request: (status, the answer's bytes, none when it was cut
/// at `VENDOR_ANSWER_MAX_BYTES`), for a caller that reads its own type.
async fn post(url: &str, method: Method, bearer: Option<&str>, body: Option<&Value>, host: &str) -> CellResult<(u16, Vec<u8>)> {
    let headers = Headers::new();
    headers.set("content-type", "application/json")?;
    if let Some(key) = bearer {
        headers.set("authorization", &format!("Bearer {key}"))?;
    }
    let mut init = RequestInit::new();
    init.with_method(method).with_headers(headers);
    if let Some(b) = body {
        init.with_body(Some(b.to_string().into()));
    }
    let req = Request::new_with_init(url, &init)?;
    let a = crate::cs::fetch_all(req, VENDOR_TIMEOUT, VENDOR_ANSWER_MAX_BYTES).await.map_err(|e| CellError::new(ErrorCode::UpstreamFailed, format!("{host} did not answer: {}", e.message)))?;
    Ok((a.status, if a.cut { vec![] } else { a.body }))
}

/// An own key's sign-in code exchanged at its provider for the person's
/// key (`fragment_core::own_signin`): (status, the provider's answer). No
/// secret of the deployment's goes with it.
pub async fn own_key_exchange(url: &str, body: &Value, host: &str) -> CellResult<(u16, Value)> {
    post_json(url, Method::Post, None, Some(body), host).await
}

/// WorkOS's code exchange with the API key added: (status, WorkOS's
/// answer's bytes, which its caller reads as the fields it keeps: never
/// the refresh token, as the platform keeps its own session).
#[cfg(feature = "registry")]
pub async fn workos_authenticate(env: &Env, api: &str, client_id: &str, code: &str) -> CellResult<(u16, Vec<u8>)> {
    let key = required(env, store::WORKOS_KEY).await?;
    let payload = json!({ "client_id": client_id, "client_secret": key, "grant_type": "authorization_code", "code": code });
    post(&format!("{api}/user_management/authenticate"), Method::Post, None, Some(&payload), "WorkOS").await
}

/// A WorkOS Pipes access token for `user`'s account at `provider`
/// (`POST /data-integrations/{provider}/token`): (status, WorkOS's answer,
/// `{active, access_token: {access_token, expires_at, …}}` or `{active:
/// false, error}`). Asked only to swap a token in, or to revoke the grant
/// behind one at a disconnect: it may refresh one. `account` names one of
/// several (its id, with the plural opt-in, in the body as WorkOS' SDK
/// sends them); None is the compatibility connection's, as with one.
pub async fn pipes_token(env: &Env, api: &str, provider: &str, user: &str, account: Option<&str>) -> CellResult<(u16, Value)> {
    pipes_vend(env, api, provider, user, account, "token").await
}

/// `user`'s credential for `provider` beside what Pipes keeps of its
/// provider's token answers (WorkOS Pipes' vend, `POST
/// /data-integrations/{provider}/credentials`): `{active, credential:
/// {value, metadata, …}}`, or `{active: false, error}`. A connection with an
/// account host asks it, to learn its account's host (`metadata`). As
/// `pipes_token`, `account` names one of several.
#[cfg(feature = "computer")]
pub async fn pipes_credential(env: &Env, api: &str, provider: &str, user: &str, account: Option<&str>) -> CellResult<(u16, Value)> {
    pipes_vend(env, api, provider, user, account, "credentials").await
}

async fn pipes_vend(env: &Env, api: &str, provider: &str, user: &str, account: Option<&str>, what: &str) -> CellResult<(u16, Value)> {
    assert!(fragment_core::catalog::valid_name(provider), "a provider is checked before WorkOS is asked");
    let key = required(env, store::WORKOS_KEY).await?;
    let body = match account {
        Some(id) => {
            assert!(fragment_core::connection_accounts::valid_account_id(id), "an account Pipes listed");
            json!({ "user_id": user, "connected_account_id": id, "supports_multiple_connections": true })
        }
        None => json!({ "user_id": user }),
    };
    post_json(&format!("{api}/data-integrations/{provider}/{what}"), Method::Post, Some(&key), Some(&body), "WorkOS").await
}

/// A connected account as Pipes describes it, with no token
/// (`fragment_core::connection_accounts::PipesAccount`).
pub use fragment_core::connection_accounts::PipesAccount;

/// Every account `user` holds at each provider, with no token (WorkOS
/// Pipes' plural list, `GET /user_management/users/{user}/data_providers?
/// supports_multiple_connections=true`): its answer, which
/// `connection_accounts::listed` reads for each provider.
pub async fn pipes_accounts(env: &Env, api: &str, user: &str) -> CellResult<Value> {
    if user.is_empty() || !user.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Err(CellError::host(format!("a WorkOS user id that is no token: {user:?}")));
    }
    let key = required(env, store::WORKOS_KEY).await?;
    let (status, answer) = post_json(&format!("{api}/user_management/users/{user}/data_providers?supports_multiple_connections=true"), Method::Get, Some(&key), None, "WorkOS").await?;
    // a user WorkOS no longer knows (deleted there) holds no account: so a
    // wipe of their person finishes (`connections::wipe`), and their
    // connections read as none
    if status == 404 {
        return Ok(json!({ "object": "list", "data": [] }));
    }
    if status != 200 {
        crate::error::vendor_said("WorkOS", "list connected accounts", status, answer["message"].as_str().unwrap_or_default());
        return Err(CellError::new(ErrorCode::UpstreamFailed, format!("WorkOS did not list the connected accounts ({status})")));
    }
    Ok(answer)
}

/// A connection's state, without a token (WorkOS Pipes' connected account,
/// `GET /user_management/users/{user}/connected_accounts/{provider}`):
/// what Pipes says of `user`'s account at `provider`, never minting or
/// refreshing a token. 404 is no account.
pub async fn pipes_state(env: &Env, api: &str, provider: &str, user: &str) -> CellResult<PipesAccount> {
    assert!(fragment_core::catalog::valid_name(provider), "a provider is checked before WorkOS is asked");
    // it goes in a path: a user id is WorkOS' token (`user_01…`), nothing else
    if user.is_empty() || !user.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Err(CellError::host(format!("a WorkOS user id that is no token: {user:?}")));
    }
    let key = required(env, store::WORKOS_KEY).await?;
    let (status, answer) = post_json(&format!("{api}/user_management/users/{user}/connected_accounts/{provider}"), Method::Get, Some(&key), None, "WorkOS").await?;
    match status {
        200 => Ok(fragment_core::connection_accounts::described(&answer)),
        404 => Ok(PipesAccount::none()),
        s => {
            crate::error::vendor_said("WorkOS", "connected account", s, answer["message"].as_str().unwrap_or_default());
            Err(CellError::new(ErrorCode::UpstreamFailed, format!("WorkOS did not say whether {provider} is connected ({s})")))
        }
    }
}

/// Standard OAuth code exchange. Called only by the Registry after consuming
/// the browser/session/provider-bound transaction. No redirects, retries or
/// response-body diagnostics: these messages carry credentials. Its client
/// authenticates as its row says (`client_auth`): its secret in the form,
/// or in an HTTP Basic header.
#[cfg(feature = "registry")]
pub(super) async fn connection_exchange(env: &Env, cfg: &crate::config::Registry, provider: &str, o: &fragment_core::catalog::ConnectionOAuth, callback: &str, code: &str, verifier: &str) -> CellResult<(u16, Value)> {
    if !o.exchange.starts_with("https://") && !cfg.egress_local { return Err(CellError::host("a local OAuth endpoint is disabled on this fleet")); }
    let secret = required(env, &store::connection_secret(provider)).await?;
    let auth = cfg.providers.get(provider).map(|p| p.client_auth).unwrap_or_default();
    let (authorization, form) = fragment_core::connection_signin::exchange(o, auth, callback, code, verifier, &secret);
    confidential_request(&o.exchange, Method::Post, "application/x-www-form-urlencoded", authorization.as_deref(), &form).await
}

/// A held connection's refresh (RFC 6749 §6; a self-hosted box's custody,
/// `held_connections`): its refresh token sent to its row's token
/// endpoint, as its client authenticates at the code's exchange. As that
/// exchange, no redirects, retries or diagnostics: both directions carry
/// credentials.
pub(super) async fn connection_refresh(env: &Env, provider: &str, o: &fragment_core::catalog::ConnectionOAuth, refresh: &str) -> CellResult<(u16, Value)> {
    let cfg = Config::from_env(env);
    if !o.exchange.starts_with("https://") && !cfg.egress_local { return Err(CellError::host("a local OAuth endpoint is disabled on this fleet")); }
    let secret = required(env, &store::connection_secret(provider)).await?;
    let auth = cfg.providers.get(provider).map(|p| p.client_auth).unwrap_or_default();
    let (authorization, form) = fragment_core::held_connections::refresh_request(o, auth, refresh, &secret);
    confidential_request(&o.exchange, Method::Post, "application/x-www-form-urlencoded", authorization.as_deref(), &form).await
}

/// A request that carries a credential, with `authorization` as its
/// header of that name (a bearer key, or a client's HTTP Basic).
async fn confidential_request(url: &str, method: Method, content_type: &str, authorization: Option<&str>, body: &str) -> CellResult<(u16, Value)> {
    let headers = Headers::new();
    headers.set("content-type", content_type)?;
    // its answer is read as JSON: said so, since a token endpoint may pick
    // its answer's format by `Accept` (Salesforce's answers JSON, XML or a
    // form)
    headers.set("accept", "application/json")?;
    if let Some(a) = authorization { headers.set("authorization", a)?; }
    let mut init = RequestInit::new();
    init.with_method(method).with_headers(headers).with_redirect(worker::RequestRedirect::Manual).with_body(Some(body.into()));
    let req = Request::new_with_init(url, &init)?;
    let a = crate::cs::fetch_all(req, VENDOR_TIMEOUT, VENDOR_ANSWER_MAX_BYTES).await
        .map_err(|_| CellError::new(ErrorCode::UpstreamFailed, "the connection provider did not answer; connect again"))?;
    Ok((a.status, if a.cut { Value::Null } else { serde_json::from_slice(&a.body).unwrap_or(Value::Null) }))
}

/// The documented Pipes import API, after Fragment has validated and spent
/// the transaction. A known 409 of the compatibility connection permits
/// update, with the same body: a reconnect's grant (its scopes, its label)
/// replaces the earlier one's. Where a person connects several accounts
/// (`several`: the import the callback chose, and the grant's identifier,
/// `connection_accounts::import_of`), another is added (`connection_intent:
/// "add"`), and one connected before is updated by its id
/// (`connected_account_id` and `connection_intent=reauthorize` in the
/// query, as WorkOS' SDK sends them); Pipes' refusals of an addition are
/// told apart (`connection_accounts::imported`). An uncertain outcome is
/// never retried. Refresh stays at WorkOS, using the same OAuth client.
/// What the tokens keep of their answer (`Tokens::metadata`, a connection's
/// account host's) goes with an import that makes an account, never an
/// update (WorkOS takes it on create alone; Pipes keeps it from the
/// provider's refreshes after).
#[cfg(feature = "registry")]
pub(super) async fn pipes_import(env: &Env, api: &str, provider: &str, user: &str, tokens: fragment_core::connection_signin::Tokens, account: Option<&str>, several: Option<(&Import, Option<&str>)>) -> CellResult<Imported> {
    assert!(fragment_core::catalog::valid_name(provider));
    if user.is_empty() || !user.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') { return Err(CellError::host("invalid WorkOS user id")); }
    let authorization = format!("Bearer {}", required(env, store::WORKOS_KEY).await?);
    let expires_at = tokens.expires_at(js::now_ms());
    let mut body = tokens.import_body(&expires_at, account);
    let import = match several {
        Some((import, identifier)) => {
            body = fragment_core::connection_accounts::import_body(body, import, identifier);
            import
        }
        None => &Import::Compatibility,
    };
    let update = body.to_string();
    // an account host's grant: Pipes keeps its host only as an account is
    // made (WorkOS takes `metadata` on create alone)
    let replace = tokens.metadata().is_some();
    if let Some(m) = tokens.metadata() {
        body["metadata"] = m.clone();
    }
    let create = body.to_string();
    let url = format!("{api}/user_management/users/{user}/connected_accounts/{provider}");
    let (status, answer) = match import {
        Import::Reauthorize(id) => confidential_request(&format!("{url}?{}", fragment_core::connection_accounts::reauthorize_query(id)), Method::Put, "application/json", Some(&authorization), &update).await?,
        Import::Compatibility | Import::Add => confidential_request(&url, Method::Post, "application/json", Some(&authorization), &create).await?,
    };
    Ok(match (import, imported(status, &answer)) {
        // one there already, of an account host: replaced, never updated,
        // so its token and its host are always one grant's (an update would
        // keep the earlier grant's host, another org's, beside this token).
        // A delete that lands and a make that fails leaves none: the person
        // connects again
        (Import::Compatibility, Imported::Conflict) if replace => {
            pipes_delete(env, api, provider, user, None).await?;
            match imported(confidential_request(&url, Method::Post, "application/json", Some(&authorization), &create).await?.0, &Value::Null) {
                i @ (Imported::Done | Imported::Refused | Imported::Failed) => i,
                _ => Imported::Refused,
            }
        }
        (Import::Compatibility, Imported::Conflict) => match imported(confidential_request(&url, Method::Put, "application/json", Some(&authorization), &update).await?.0, &Value::Null) {
            i @ (Imported::Done | Imported::Refused | Imported::Failed) => i,
            _ => Imported::Refused,
        },
        // a refusal only an addition is answered
        (Import::Add, i @ (Imported::Full | Imported::Unavailable)) => i,
        (_, i @ (Imported::Done | Imported::Refused | Imported::Failed)) => i,
        (_, Imported::Conflict | Imported::Full | Imported::Unavailable) => Imported::Refused,
    })
}

/// `user`'s account at `provider` deleted at Pipes (`DELETE
/// /user_management/users/{user}/connected_accounts/{provider}`, 204):
/// its tokens go, and no swap gets one again. 404 is no account, which is
/// what was asked for. The grant at the provider stays (`connection_revoke`).
/// `account` names one of several (its id, in the query); None is the
/// compatibility connection, as with one.
pub async fn pipes_delete(env: &Env, api: &str, provider: &str, user: &str, account: Option<&str>) -> CellResult<()> {
    assert!(fragment_core::catalog::valid_name(provider), "a provider is checked before WorkOS is asked");
    if user.is_empty() || !user.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') { return Err(CellError::host("invalid WorkOS user id")); }
    let key = required(env, store::WORKOS_KEY).await?;
    let one = match account {
        Some(id) => {
            assert!(fragment_core::connection_accounts::valid_account_id(id), "an account Pipes listed");
            format!("?connected_account_id={id}&supports_multiple_connections=true")
        }
        None => String::new(),
    };
    let (status, answer) = post_json(&format!("{api}/user_management/users/{user}/connected_accounts/{provider}{one}"), Method::Delete, Some(&key), None, "WorkOS").await?;
    match status {
        200 | 204 | 404 => Ok(()),
        s => {
            crate::error::vendor_said("WorkOS", "disconnect", s, answer["message"].as_str().unwrap_or_default());
            Err(CellError::new(ErrorCode::UpstreamFailed, format!("WorkOS did not disconnect {provider} ({s})")))
        }
    }
}

/// A connection's grant revoked at its provider (RFC 7009), at `revoke`,
/// with `form` (`connection_signin::revoke_form`: an access token Pipes
/// just minted for it, or one a fenced callback was given): whether the
/// provider says so (200). A row whose client authenticates with HTTP
/// Basic (`client_auth`) does so here too (RFC 7009 §2.1; Zoom's refuses
/// a revocation that does not), which is all its secret is read for; any
/// other sends the token alone, as before. No redirects or retries, and
/// nothing of its answer is kept: the request carries a credential.
pub async fn connection_revoke(env: &Env, provider: &str, revoke: &str, form: &str) -> CellResult<bool> {
    Ok(connection_revoke_answer(env, provider, revoke, form).await?.0 == 200)
}

/// `connection_revoke`'s request, answered whole: (status, the provider's
/// answer as JSON, none when it is not), for a wipe, which reads it
/// (`fragment_core::wipe_connections::revoked`). Nothing of it is logged.
pub async fn connection_revoke_answer(env: &Env, provider: &str, revoke: &str, form: &str) -> CellResult<(u16, Value)> {
    use fragment_core::catalog::ClientAuth;
    let client = Config::from_env(env).providers.get(provider).filter(|p| p.client_auth == ClientAuth::Basic).and_then(|p| p.connection_oauth.as_ref());
    let authorization = match client {
        Some(o) => fragment_core::connection_signin::client_authorization(ClientAuth::Basic, &o.client_id, &required(env, &store::connection_secret(provider)).await?),
        None => None,
    };
    confidential_request(revoke, Method::Post, "application/x-www-form-urlencoded", authorization.as_deref(), form).await
}

/// A private home's door at `door` asked, by the admin, for an invite
/// for `email` (fragment_core::private_home; docs/api.md, "A private
/// agent"): signed by NIP-98 with the nostr key bound as
/// `PRIVATE_HOME_KEY` (the admin Worker's alone), whose npub every home's
/// door trusts; each ask its own (a nonce in its body), so the door's
/// replay check refuses none of ours. Its answer's status and body, read
/// whole (`ANSWER_BYTES_MAX`; one longer, none), for
/// `private_home::answered`; nothing of it is logged.
pub async fn private_home_ask(env: &Env, door: &str, email: &str) -> CellResult<(u16, Vec<u8>)> {
    use fragment_core::private_home::{ask_body, ask_url, ANSWER_BYTES_MAX};
    let key = required(env, store::PRIVATE_HOME_KEY).await?;
    let keys = fragment_nip98::Keys::from_secret_hex(key.trim()).ok_or_else(|| CellError::host(format!("{} is no nostr key (64 hex)", store::PRIVATE_HOME_KEY)))?;
    let (url, body) = (ask_url(door), ask_body(email, &js::random_hex::<16>()));
    let headers = Headers::new();
    headers.set("content-type", "application/json")?;
    headers.set("accept", "application/json")?;
    headers.set("authorization", &keys.header("POST", &url, body.as_bytes(), js::now_ms() / 1000))?;
    let mut init = RequestInit::new();
    init.with_method(Method::Post).with_headers(headers).with_redirect(worker::RequestRedirect::Manual).with_body(Some(body.into()));
    let a = crate::cs::fetch_all(Request::new_with_init(&url, &init)?, VENDOR_TIMEOUT, ANSWER_BYTES_MAX)
        .await
        .map_err(|_| CellError::new(ErrorCode::UpstreamFailed, "your private home did not answer: try again"))?;
    Ok((a.status, if a.cut { Vec::new() } else { a.body }))
}

/// Whether the deployment binds the operator's key `name`
/// (`secrets_store::operator_key`), without reading it.
#[cfg(feature = "computer")]
pub fn holds_operator_key(env: &Env, name: &str) -> bool {
    bound(env, &store::operator_key(name))
}

/// The operator's key `name` (`secrets_store::operator_key`), which the
/// deployment must bind: a computer's to swap in, and the platform's for
/// its own agents (`egress_vendor`).
pub async fn operator_key(env: &Env, name: &str) -> CellResult<String> {
    required(env, &store::operator_key(name)).await
}

/// The key of the model the route's `slot` runs on an OpenAI-compatible
/// API (`secrets_store::model_key`: Finite Private's, on Finite's own
/// deployment), which the deployment binds when its config names one there.
/// Sent only to that API, as its bearer token, and never logged.
pub async fn model_key(env: &Env, slot: &str) -> CellResult<String> {
    required(env, &store::model_key(slot)).await
}

/// The keys placeholders' tags are made with (`swap::TagKey`), derived
/// from the host secret: the current one's first, then the previous one's
/// while a rotation is under way (a guest reads its placeholders again
/// within seconds). Only the platform holds them.
#[cfg(feature = "computer")]
pub async fn tag_keys(env: &Env) -> CellResult<Vec<fragment_core::swap::TagKey>> {
    derived(env, fragment_core::swap::TagKey::derive).await
}

/// The keys mandates are marked with (`mandate::MandateKey`), derived from
/// the host secret as tags' are: the current one's first (the one a place
/// marks with), then the previous one's while a rotation is under way.
pub async fn mandate_keys(env: &Env) -> CellResult<Vec<fragment_core::mandate::MandateKey>> {
    derived(env, fragment_core::mandate::MandateKey::derive).await
}

/// A key derived from each host secret, the current one's first.
async fn derived<K>(env: &Env, derive: fn(&str) -> K) -> CellResult<Vec<K>> {
    let hosts = host_secrets(env).await?;
    if hosts.is_empty() {
        return Err(sealing(SealError::NoHostSecret));
    }
    if hosts.iter().any(|h| h.len() < fragment_core::seal::HOST_SECRET_MIN_BYTES) {
        return Err(sealing(SealError::WeakHostSecret));
    }
    Ok(hosts.iter().map(|h| derive(h)).collect())
}
