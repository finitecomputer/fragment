//! A person's providers (decisions 22 and 37, docs/computers.md): every
//! provider of the deployment's catalog (`FRAGMENT_PROVIDERS`), and the
//! state of the person's credential at each. Their agents use them
//! through their computer's swap (computer.rs).
//!
//! - `GET /api/connections` → `Providers`: each provider, its kind, hosts,
//!   environment variables and (an operator key's) price, and its state: a
//!   connection `connected`, `needs_reauthorization` or `not_connected`,
//!   as WorkOS Pipes says of the account (its connected account: no token
//!   is minted to tell); an operator key `offered`; an own key `set` or
//!   `not_set`. Reading it tells the person's computer the connections'
//!   states, so a guest learns of a new connection at its next read, and
//!   reads their own keys from their Vault beside it.
//! - `POST /api/connections/{provider}/authorize` → `{url}`: where the
//!   person's browser goes to connect a connection. Its own provider's code
//!   returns to Fragment; browser/session/provider binding is checked before
//!   exchanging it and importing tokens into Pipes (docs/pipes-browser-binding.md).
//!   Where the row takes several accounts (`accounts_max`), its body may
//!   ask for another (`{add: true}`) or one of theirs again (`{account}`).
//! - `DELETE /api/connections/{provider}[?account=<id>]` → `{provider,
//!   state, revoked}`: a connection disconnected (one of several accounts,
//!   by its id; with several, one must be named). Its grant is revoked at
//!   the provider where its row names a `revoke` endpoint (with a token
//!   Pipes mints for it), then its account is deleted at Pipes, which ends
//!   every swap of it; `revoked` says whether the provider confirmed. The
//!   person's computer is told at once. Before anything goes, the registry
//!   fences the account: no connect begun before the disconnect connects
//!   it after (a 429 while one is importing).
//! - `PUT /api/connections/{provider}/key {key}` and `DELETE …/key`: the
//!   person's own key for an `own` provider, kept sealed in their Vault
//!   (vault.rs; M16), which their computers' swaps ask for it. The body is
//!   passed on as it came, and the Vault checks it.
//! - An own key whose row has a sign-in (`oauth`) is connected from
//!   settings instead, never pasted (Paul, 2026-10-08;
//!   `fragment_core::own_signin`): `POST …/authorize`, from the shell's
//!   session, begins it (their Vault keeps its nonce and verifier, and a
//!   cookie binds the nonce to their browser) and answers the provider's
//!   page, and `GET /api/connections/{provider}/callback?code=&state=`,
//!   where the provider sends their browser back, finishes it only in that
//!   browser (`auth::trip_bound`), signed in as them: it exchanges the code
//!   for their key and has their own Vault seal it. Disconnecting is
//!   `DELETE …/key`; the key itself is revoked at the provider (its
//!   `manage` page).

use std::collections::BTreeMap;

use fragment_core::catalog::{ConnectionAccess, ConnectionOAuth, Kind, KeyOAuth};
use fragment_core::connection_accounts::{self as accounts, Held, Intent};
use fragment_core::own_signin;
use fragment_core::roundtrip::{self, Trip};
use fragment_proto::computer::{ConnectionAccount, ProviderModel, ProviderPrice, ProviderSignIn, ProviderState, ProviderView, Providers};
use fragment_proto::{ErrorCode, IdentityKind};
use serde_json::{json, Value};
use worker::*;

use crate::computer::calls::OwnKeys;
use crate::config::{Config, Connecting};
use crate::error::{CellError, CellResult};
use crate::fragment::json_response;
use crate::keys::PipesAccount;
use crate::registry::calls::SubjectOf;
use crate::routed::Signed;
use fragment_core::gather::Gathered;

/// The WorkOS user the person signed in as, which their connections are.
pub async fn workos_user(env: &Env, cfg: &Config, who: &str) -> CellResult<Option<String>> {
    let issuer = crate::keys::workos(env, cfg).await?.issuer();
    Ok(crate::ask_registry(env, &SubjectOf { identity: who.into(), issuer }).await?.subject)
}

/// What a WorkOS user's account stands fenced at by their disconnects
/// (registry/object/connection_signin.rs `fence_connection`): providers whole,
/// and single accounts of several, by identifier. Pipes' word is not
/// taken for them until a connect of theirs is known to import again.
async fn fenced_at(env: &Env, cfg: &impl Connecting, user: &str) -> CellResult<crate::registry::calls::FencedProviders> {
    let issuer = crate::keys::workos(env, cfg).await?.issuer();
    crate::ask_registry(env, &crate::registry::calls::ConnectionFences { issuer, subject: user.into() }).await
}

/// A person's listed accounts at each connection provider together with
/// their owner-chosen nicknames and per-provider defaults (from Registry).
#[derive(Default)]
pub struct ListedAccounts {
    pub accounts: BTreeMap<String, Vec<PipesAccount>>,
    pub nicknames: BTreeMap<(String, String), String>,
    pub defaults: BTreeMap<String, String>,
}

/// Each connection's state for `person` (as Pipes says, or their Vault
/// where the deployment keeps tokens there: `custody`; with no token,
/// save one their disconnect fences: not connected, Pipes not asked),
/// whose WorkOS user `user` finds (`workos_user`, or the one their computer
/// keeps), asked only when the catalog has a connection: connected while
/// any of their accounts there is. One account a provider is its
/// compatibility connection, asked of Pipes alone; where the row takes
/// several (`accounts_max`), Pipes' plural list is read once for all of
/// them, and an account a disconnect fences is not theirs.
/// `accounts`, when asked for, gets each one's accounts as Pipes describes
/// them (`keys::PipesAccount`: id, label and the scopes each was granted;
/// several oldest first) plus owner-chosen nicknames and defaults, from the
/// same answers. (One function, not a second beside it: each is
/// instantiated once per caller's future, and the cell's Wasm has a budget.)
pub async fn connection_states(
    env: &Env,
    cfg: &impl Connecting,
    person: &str,
    user: impl std::future::Future<Output = CellResult<Option<String>>>,
    mut accounts: Option<&mut ListedAccounts>,
) -> CellResult<BTreeMap<String, ProviderState>> {
    let connections: Vec<&fragment_core::catalog::Provider> = cfg.catalog().providers().iter().filter(|p| p.kind == Kind::Connection).collect();
    let mut states = BTreeMap::new();
    if connections.is_empty() {
        return Ok(states);
    }
    let user = user.await?;
    let api = &cfg.workos()?.api;
    let fenced = match &user {
        Some(u) => fenced_at(env, cfg, u).await?,
        None => Default::default(),
    };
    let plural = match &user {
        Some(u) if connections.iter().any(|p| p.several()) => Some(crate::custody::accounts(env, cfg, api, crate::custody::Whose { person, user: u }).await?),
        _ => None,
    };
    if let Some(out) = accounts.as_deref_mut() {
        for n in &fenced.nicknames {
            out.nicknames.insert((n.provider.clone(), n.account.clone()), n.nickname.clone());
        }
        for d in &fenced.defaults {
            out.defaults.insert(d.provider.clone(), d.account.clone());
        }
    }
    // at most `catalog::PROVIDERS_MAX` providers, one question each
    for p in connections {
        let provider = p.name.as_str();
        // disconnected, and no connect known to have imported since:
        // whatever Pipes holds (an import landed late) is not theirs
        let whole = fenced.providers.iter().any(|f| f == provider);
        let held = match (&user, &plural) {
            (None, _) => vec![],
            // of several, marked, so a disconnect that did not finish is
            // theirs to ask again (`accounts::fenced`)
            (Some(_), Some(list)) if p.several() => {
                let theirs = accounts::listed(list, provider).map_err(|e| CellError::new(ErrorCode::UpstreamFailed, e))?;
                let here: Vec<&str> = fenced.accounts.iter().filter(|f| f.provider == provider).map(|f| f.identifier.as_str()).collect();
                accounts::fenced(theirs, whole, &here)
            }
            (Some(_), _) if whole => vec![],
            (Some(u), _) => Some(crate::custody::state(env, cfg, api, provider, crate::custody::Whose { person, user: u }).await?).filter(|a| a.state != ProviderState::NotConnected).into_iter().collect(),
        };
        states.insert(provider.to_string(), accounts::state_of(&held));
        if let Some(out) = accounts.as_deref_mut() {
            out.accounts.insert(provider.to_string(), held);
        }
    }
    Ok(states)
}

/// What a person's computer holds of their accounts (`connection_states`'
/// `accounts`) to choose one for a swap and describe each to its guest:
/// each of a connection's that takes several, in order (computer/object.rs `connection_token`).
pub fn held_of(cfg: &impl Connecting, listed: &ListedAccounts) -> BTreeMap<String, Vec<Held>> {
    listed
        .accounts
        .iter()
        .filter_map(|(p, l)| {
            let row = cfg.catalog().get(p).filter(|r| r.several())?;
            let nicks: Vec<(&str, &str)> = listed.nicknames.iter().filter(|((prov, _), _)| prov == p).map(|((_, aid), n)| (aid.as_str(), n.as_str())).collect();
            let def = listed.defaults.get(p).map(String::as_str);
            Some((p.clone(), accounts::held_with(l, &nicks, def, row.connection_oauth.as_ref())))
        })
        .gathered()
}

/// `provider`'s accounts of the person signed in as `who`, as their list
/// names them (`connection_states`), those they disconnected marked.
async fn accounts_of(env: &Env, cfg: &Config, who: &str, provider: &str) -> CellResult<Vec<PipesAccount>> {
    let mut listed = ListedAccounts::default();
    connection_states(env, cfg, who, workos_user(env, cfg, who), Some(&mut listed)).await?;
    Ok(listed.accounts.remove(provider).unwrap_or_default())
}

/// What a disconnect of one of a person's several accounts takes away.
enum Going {
    /// An account Pipes holds, fenced or not (a disconnect asked again
    /// finishes what the one before did not), and how many others of
    /// theirs are there.
    Held(PipesAccount, usize),
    /// One a disconnect of theirs fenced, which Pipes deleted already: what
    /// is left is telling their computer.
    Deleted(String),
    /// None: they have none there.
    Nothing,
}

/// The account a disconnect at `provider` takes away: the one `named` (its
/// id), only ever one of the person's own, as their list names it, fenced
/// or not, or as their own disconnect of it recorded it once Pipes deleted
/// it (an account with no identifier too); naming none, the one they have
/// (with several, they name it).
async fn going(env: &Env, cfg: &Config, who: &str, provider: &str, named: Option<&str>) -> CellResult<Going> {
    let theirs = accounts_of(env, cfg, who, provider).await?;
    let others = |a: &PipesAccount| theirs.iter().filter(|x| !x.fenced && x.id != a.id).count();
    let Some(id) = named else {
        let visible: Vec<&PipesAccount> = theirs.iter().filter(|a| !a.fenced).collect();
        return match visible.as_slice() {
            [] => Ok(Going::Nothing),
            [a] => Ok(Going::Held((*a).clone(), 0)),
            _ => {
                let named: Vec<String> = visible.iter().map(|a| format!("{} ({})", a.id.as_deref().unwrap_or_default(), a.label.as_deref().unwrap_or("no name"))).collect();
                Err(CellError::invalid(format!("you have {} {provider} accounts connected: name the one to disconnect, ?account=<id> (yours: {})", visible.len(), named.join(", "))))
            }
        };
    };
    if let Some(a) = theirs.iter().find(|a| a.id.as_deref() == Some(id)) {
        return Ok(Going::Held(a.clone(), others(a)));
    }
    let issuer = crate::keys::workos(env, cfg).await?.issuer();
    let asked = crate::registry::calls::Disconnected { identity: who.into(), issuer, provider: provider.to_string(), account: id.to_string() };
    let deleted = crate::ask_registry(env, &asked).await?.disconnected;
    match deleted {
        true => Ok(Going::Deleted(id.to_string())),
        false => Err(CellError::new(ErrorCode::NotFound, format!("no {provider} account {id:?} of yours: GET /api/connections lists them"))),
    }
}

pub(crate) async fn route(req: &Request, env: &Env, url: &Url, signed: &Signed, method: Method, rest: &[&str], body: &[u8]) -> CellResult<Response> {
    if signed.identity.kind != IdentityKind::Person {
        return Err(CellError::new(ErrorCode::Forbidden, "connections are a person's: their agents use them through their computer"));
    }
    let who = signed.identity.id.as_str();
    let cfg = Config::from_env(env);
    let offered = || cfg.providers.providers().iter().map(|p| p.name.clone()).collect::<Vec<_>>();
    let provider_of = |name: &str| cfg.providers.get(name).ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("no provider {name:?} here (this deployment offers {:?})", offered())));
    match (method.clone(), rest) {
        (Method::Get, []) => {
            let mut listed = ListedAccounts::default();
            let states = connection_states(env, cfg, who, workos_user(env, cfg, who), Some(&mut listed)).await?;
            // each of the person's computers keeps them, for its guest's
            // next read (their own, and each agent's own); one not made yet
            // has nothing to tell
            let told = OwnKeys { connections: Some(states), accounts: Some(held_of(cfg, &listed)) };
            // their own keys are their Vault's, read once each computer has
            // handed over any it kept (its answer: those it still owes), so
            // one handed meanwhile by another touch is read too (Codex,
            // #1345); with the hand-over gone, the two may be asked at once
            let mut own = told_computers(env, who, &told).await?;
            let states = told.connections.unwrap_or_default();
            own.extend(crate::vault::names(env, who, &[]).await?.1);
            let providers = cfg
                .providers
                .providers()
                .iter()
                .map(|p| (p, listed.accounts.get(&p.name).map(Vec::as_slice).unwrap_or_default()))
                .map(|(p, held)| {
                    let chosen_def = listed.defaults.get(&p.name).map(String::as_str);
                    (p, held, accounts::default_of_with(held, chosen_def))
                })
                .map(|(p, held, account)| {
                    let def_id = account.and_then(|a| a.id.as_deref());
                    ProviderView {
                        provider: p.name.clone(),
                        name: p.title(),
                        kind: p.kind,
                        state: match p.kind {
                            Kind::Connection => states.get(&p.name).copied().unwrap_or(ProviderState::NotConnected),
                            Kind::Operator => ProviderState::Offered,
                            Kind::Own if own.contains(&p.name) => ProviderState::Set,
                            Kind::Own => ProviderState::NotSet,
                        },
                        hosts: p.hosts.clone(),
                        env: p.env.clone(),
                        price: p.price.map(|pr| ProviderPrice { micros: pr.micros, per: pr.per }),
                        sign_in: p.oauth.as_ref().map(|o| ProviderSignIn { manage: o.manage.clone() }),
                        models: p.models.as_ref().map(|m| m.offer.iter().map(|o| ProviderModel { id: o.id.clone(), name: o.name.clone() }).collect()),
                        // the default account's, of several
                        account: account.and_then(|a| a.label.clone()),
                        granted: account.and_then(|a| a.scopes.clone()),
                        missing: account.and_then(|a| missing(p.connection_oauth.as_ref(), a)),
                        access: account.and_then(|a| access(p.connection_oauth.as_ref(), a)),
                        accesses: p.connection_oauth.as_ref().map(|o| o.access.offered()),
                        install: p.connection_oauth.as_ref().and_then(fragment_core::connection_signin::install_url),
                        note: p.note.clone(),
                        scope_names: (!p.scope_names.is_empty()).then(|| p.scope_names.clone()),
                        accounts: p.several().then(|| {
                            held.iter()
                                .filter_map(|a| {
                                    let id = a.id.clone()?;
                                    let (granted, missing, access) = match a.fenced {
                                        true => (None, None, None),
                                        false => (a.scopes.clone(), missing(p.connection_oauth.as_ref(), a), access(p.connection_oauth.as_ref(), a)),
                                    };
                                    let nickname = (!a.fenced).then(|| listed.nicknames.get(&(p.name.clone(), id.clone())).cloned()).flatten();
                                    let default = !a.fenced && def_id == Some(id.as_str());
                                    Some(ConnectionAccount { id, account: a.label.clone(), nickname, default, state: a.state, granted, missing, access, disconnecting: a.fenced })
                                })
                                .collect()
                        }),
                        accounts_max: p.several().then(|| p.accounts_max()),
                        // as the ledger charges its calls (none for another kind)
                        charged: cfg.book.key_charge(&p.name).map(|(micros, per)| ProviderPrice { micros, per }),
                    }
                })
                .collect();
            json_response(&Providers { providers })
        }
        (Method::Post, [provider, "authorize"]) => {
            let p = provider_of(provider)?;
            if let (Kind::Own, Some(o)) = (p.kind, &p.oauth) {
                // its round trip is bound to a browser, so it begins in one:
                // the shell's, signed in by its session (a key's answer would
                // set its cookie in no browser)
                if signed.key.is_some() {
                    return Err(CellError::new(ErrorCode::Forbidden, format!("{provider} is connected from settings, in a browser signed in to the platform")));
                }
                return sign_in(env, cfg, url, who, provider, o).await;
            }
            if p.kind != Kind::Connection {
                return Err(CellError::invalid(format!("{provider} is no connection: it is a key, which is not authorized through WorkOS")));
            }
            if signed.key.is_some() {
                return Err(CellError::new(ErrorCode::Forbidden, "connect from settings in a browser signed in to the platform"));
            }
            let o = p.connection_oauth.as_ref().ok_or_else(|| CellError::new(ErrorCode::NotConnected, "browser-bound authorization is not configured for this connection"))?;
            reachable(cfg, &o.authorize)?;
            reachable(cfg, &o.exchange)?;
            let session = crate::auth::platform_session_token(req, url)?.ok_or_else(|| CellError::new(ErrorCode::Unauthenticated, "sign in before connecting"))?;
            let asked: Value = if body.iter().all(u8::is_ascii_whitespace) { Value::Null } else { serde_json::from_slice(body).map_err(|e| CellError::invalid(format!("body: {e}")))? };
            let (intent, access) = Intent::asked(&asked).map_err(CellError::invalid)?;
            // an access its row offers: read only is none where the provider
            // has no read-only scope (the account's own permissions are the limit)
            let grant = o.access.of(access).ok_or_else(|| match access {
                ConnectionAccess::Read => CellError::invalid(format!("{provider} offers read and write alone: its provider has no read-only access, so what your agents may do is what the account you sign in as may (connect it with {{\"access\": \"write\"}})")),
                ConnectionAccess::Write => CellError::invalid(format!("{provider} is read only (connect it with {{\"access\": \"read\"}})")),
            })?;
            if intent != Intent::Connect {
                if !p.several() {
                    return Err(CellError::invalid(format!("{provider} connects one account here: connect it with no body")));
                }
                // said before the provider's page: the callback checks again
                let theirs: Vec<PipesAccount> = accounts_of(env, cfg, who, provider).await?.into_iter().filter(|a| !a.fenced).collect();
                match &intent {
                    Intent::Add if theirs.len() >= usize::from(p.accounts_max()) => {
                        return Err(CellError::invalid(format!("you have {} {provider} accounts connected, the most this platform connects: disconnect one to add another", theirs.len())));
                    }
                    Intent::Reconnect(id) if !theirs.iter().any(|a| a.id.as_deref() == Some(id.as_str())) => {
                        return Err(CellError::new(ErrorCode::NotFound, format!("no {provider} account {id:?} of yours: GET /api/connections lists them")));
                    }
                    _ => {}
                }
            }
            let begun = crate::ask_registry(env, &crate::registry::calls::BeginConnection { session, provider: provider.to_string(), intent, access }).await?;
            if !roundtrip::valid_state(&begun.state) || !own_signin::valid_token(&begun.challenge) { return Err(CellError::host("invalid connection challenge")); }
            let callback = cfg.connection_callback(provider);
            let state = if callback.shared {
                return_ticket(env, &callback.uri, &begun.state).await?
            } else {
                begun.state.clone()
            };
            let to = fragment_core::connection_signin::authorize_url(o, grant, &callback.uri, &begun.challenge, &state);
            let mut resp = json_response(&json!({ "provider": provider, "url": to }))?;
            resp.headers_mut().append("set-cookie", &crate::auth::Jar::Own.begun(Trip::Connection, &begun.state, url))?;
            Ok(resp)
        }
        (Method::Delete, [provider]) => {
            let p = provider_of(provider)?;
            match p.kind {
                Kind::Connection => {}
                Kind::Own => return Err(CellError::invalid(format!("{provider} is no connection to disconnect: your own key is removed with DELETE /api/connections/{provider}/key"))),
                Kind::Operator => return Err(CellError::invalid(format!("{provider} is no connection to disconnect: it is the platform's key, not yours"))),
            }
            // which of several accounts: the one named, or the one there is
            let named = crate::auth::query(url, "account");
            if named.is_some() && !p.several() {
                return Err(CellError::invalid(format!("{provider} connects one account here: disconnect it with no account named")));
            }
            // of several: the one going (asked again, still the person's
            // once fenced, or deleted at Pipes), and their others there
            let going = match p.several() {
                true => Some(going(env, cfg, who, provider, named.as_deref()).await?),
                false => None,
            };
            // first, no connect begun before this one connects it after:
            // the registry ends those pending and cancels those exchanging
            // (429 while one imports), and names the person's WorkOS user;
            // of several, it fences that account alone for good
            let issuer = crate::keys::workos(env, cfg).await?.issuer();
            let lasting = match &going {
                Some(Going::Held(a, others)) => accounts::lasting(Some(a), *others),
                // its fence stands already
                Some(Going::Deleted(_)) => accounts::Lasting::Nothing,
                Some(Going::Nothing) | None => accounts::Lasting::Provider,
            };
            let id = match &going {
                Some(Going::Held(a, _)) => a.id.clone(),
                Some(Going::Deleted(id)) => Some(id.clone()),
                Some(Going::Nothing) | None => None,
            };
            // of several, the account it takes is recorded by its id, its
            // fence or none, so a disconnect asked again finishes
            let fence = crate::registry::calls::FenceConnection { identity: who.into(), issuer, provider: provider.to_string(), lasting, account: id.clone() };
            let user = crate::ask_registry(env, &fence).await?.subject;
            // each step may be asked again: a token Pipes no longer gives
            // revokes nothing, and an account it no longer holds is deleted
            let revoked = match (&user, &going) {
                (Some(u), Some(Going::Held(..)) | None) => disconnect(env, cfg, provider, p.connection_oauth.as_ref(), crate::custody::Whose { person: who, user: u }, id.as_deref()).await?,
                _ => false,
            };
            let states = disconnected_told(env, cfg, who, provider, user).await?;
            let state = states.get(*provider).copied().unwrap_or(ProviderState::NotConnected);
            json_response(&json!({ "provider": provider, "account": id, "state": state, "revoked": revoked }))
        }
        (Method::Put, [provider, "accounts", account]) => {
            let p = provider_of(provider)?;
            if p.kind != Kind::Connection || !p.several() {
                return Err(CellError::invalid(format!("{provider} is no connection here that takes several accounts")));
            }
            if !accounts::valid_account_id(account) {
                return Err(CellError::invalid("an account is its id, as GET /api/connections lists it"));
            }
            let asked: Value = serde_json::from_slice(body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            let pref = accounts::PrefAsk::parse(&asked).map_err(CellError::invalid)?;
            let user = workos_user(env, cfg, who).await?.ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("no {provider} account {account:?} of yours")))?;
            let theirs = accounts_of(env, cfg, who, provider).await?;
            if !theirs.iter().any(|a| !a.fenced && a.id.as_deref() == Some(*account)) {
                return Err(CellError::new(ErrorCode::NotFound, format!("no {provider} account {account:?} of yours: GET /api/connections lists them")));
            }
            let issuer = crate::keys::workos(env, cfg).await?.issuer();
            let nickname = match pref.nickname {
                Some(Some(nick)) => crate::registry::calls::NicknameOp::Set(nick),
                Some(None) => crate::registry::calls::NicknameOp::Clear,
                None => crate::registry::calls::NicknameOp::Keep,
            };
            let set = crate::registry::calls::SetConnectionAccountPref {
                issuer,
                subject: user.clone(),
                provider: (*provider).to_string(),
                account: (*account).to_string(),
                nickname,
                default: pref.default,
            };
            crate::ask_registry(env, &set).await?;
            // tell the person's computer immediately so guests learn of the new nickname/default
            let _ = disconnected_told(env, cfg, who, provider, Some(user)).await;
            json_response(&json!({ "provider": provider, "account": account, "ok": true }))
        }
        (Method::Put | Method::Delete, [provider, "key"]) => {
            // one offered here; the Vault checks it is an own key's, and the key
            provider_of(provider)?;
            // a refusal never quotes the body: it may be the key itself, sent bare
            let put = match method == Method::Put {
                true => Some(crate::vault::OwnPut { key: own_signin::key_put(body).map_err(CellError::invalid)? }),
                false => None,
            };
            let answer = crate::vault::own_put(env, who, provider, &put).await?;
            own_changed(env, who).await;
            crate::json_response::json_bytes(answer)
        }
        (m, _) => Err(CellError::new(ErrorCode::NotFound, format!("no route {} /api/connections/{}", m.as_ref(), rest.join("/")))),
    }
}

/// Whether the cell may send a person's browser, or a code, to `url`:
/// https, or a local fleet's fake where its egress may reach local
/// addresses (the catalog takes loopback http only for them).
fn reachable(cfg: &Config, url: &str) -> CellResult<()> {
    if url.starts_with("https://") || cfg.egress_local {
        return Ok(());
    }
    Err(CellError::new(ErrorCode::HostFailed, format!("{url} is a local fleet's, and this one's egress may not reach local addresses")))
}

/// What `account`'s grant lets its agents do (`connection_signin::access_of`;
/// none said where Pipes names no scopes, or the row has no authorization).
fn access(o: Option<&ConnectionOAuth>, account: &PipesAccount) -> Option<ConnectionAccess> {
    o.zip(account.scopes.as_deref()).and_then(|(o, granted)| fragment_core::connection_signin::access_of(o, granted))
}

/// What `account`'s access asks for that the person did not allow it (none
/// said where Pipes names no scopes, or the row asks for none): of read and
/// write where the row names it alone.
fn missing(o: Option<&ConnectionOAuth>, account: &PipesAccount) -> Option<Vec<String>> {
    let (o, granted) = o.zip(account.scopes.as_deref())?;
    let grant = access(Some(o), account).and_then(|a| o.access.of(a)).or(o.access.write.as_ref()).or(o.access.read.as_ref())?;
    Some(fragment_core::connection_signin::missing(&grant.scopes, granted))
}

/// The named service binding fixes this preview's identity independently
/// of the browser. A failed registration never falls back to another URI.
async fn return_ticket(env: &Env, uri: &str, state: &str) -> CellResult<String> {
    let failed = || CellError::host("could not register the preview connection callback");
    let relay = env.service("PREVIEW_CALLBACKS").map_err(|_| failed())?;
    let mut init = RequestInit::new();
    init.with_method(Method::Post).with_body(Some(state.into()));
    let mut response = relay.fetch_request(Request::new_with_init(uri, &init)?).await.map_err(|_| failed())?;
    if response.status_code() != 200 { return Err(failed()); }
    let ticket = response.text().await.map_err(|_| failed())?;
    if !roundtrip::valid_state(&ticket) || ticket == state { return Err(failed()); }
    Ok(ticket)
}

/// Where the provider sends the person's browser back.
pub(crate) fn callback_url(cfg: &impl Connecting, provider: &str) -> String {
    format!("{}/api/connections/{provider}/callback", cfg.platform())
}

/// `whose` connection to `provider` taken away (of several, the account
/// `account` names): its grant revoked at the provider first, while Pipes
/// still holds a token for it (`o.revoke`; a failure there is logged and
/// the account goes anyway: the person asked for their agents to lose it),
/// then its account deleted at Pipes, which ends every swap of it; held in
/// their Vault, the Vault does both (vault/held.rs `held_end`). Answers
/// whether the provider confirmed the revoke.
async fn disconnect(env: &Env, cfg: &Config, provider: &str, o: Option<&ConnectionOAuth>, whose: crate::custody::Whose<'_>, account: Option<&str>) -> CellResult<bool> {
    if crate::custody::in_vaults(cfg)? {
        return crate::vault::held::end(env, whose.person, provider, account).await;
    }
    let user = whose.user;
    let api = &cfg.workos()?.api;
    let revoked = match o.and_then(|o| o.revoke.as_deref()) {
        Some(revoke) => match revoke_grant(env, cfg, api, provider, user, account, revoke).await {
            Ok(r) => r,
            Err(e) => {
                console_error!("{}", json!({ "connection-disconnect": provider, "not-revoked": e.code }));
                false
            }
        },
        None => false,
    };
    crate::keys::pipes_delete(env, api, provider, user, account).await?;
    Ok(revoked)
}

/// The wipe of `person`'s connections (wipe.rs, its `connections` step;
/// FIN-588; `fragment_core::wipe_connections`): each account Pipes holds
/// for their WorkOS user at each connection of the catalog, by its id, its
/// grant revoked at its provider (where its row names `revoke`), that kept,
/// and only then deleted at Pipes (`wipe_connections::end_account`). The
/// registry is asked first, which fences every connection of theirs (none
/// imports after, and none whose import's outcome is unknown is still
/// held: 429 until then, and this call lists again), and again once Pipes
/// listed their accounts, so only a list made while the wipe stood at
/// this step is acted on (a call that stalled past the wipe's end never
/// reaches the next person's accounts). A revoke that failed keeps its
/// account, counted, and the step not done; past its tries it is given
/// up. Each account begins before `deadline`, but the call's first,
/// which begins however slowly Pipes listed (`end_account`'s `first`);
/// one cut after its revoke resumes at its delete.
pub(crate) async fn wipe(env: &Env, cfg: &Config, person: &str, deadline: i64) -> CellResult<fragment_core::wipe_connections::Wiped> {
    use fragment_core::wipe_connections::{self as wiping, Ending, Failures, Kept};
    let mut out = wiping::Wiped::default();
    let connections: Vec<&fragment_core::catalog::Provider> = cfg.providers.providers().iter().filter(|p| p.kind == Kind::Connection).collect();
    if connections.is_empty() {
        return Ok(out);
    }
    // held in their Vault (FIN-883): what its wipe set aside (the ledger's
    // step, before this one), each ended as one at Pipes is
    let held = crate::custody::in_vaults(cfg)?;
    let issuer = crate::keys::workos(env, cfg).await?.issuer();
    let ask = crate::registry::calls::WipeConnections { identity: person.to_string(), issuer };
    let subject = crate::ask_registry(env, &ask).await?.subject;
    let user = match (subject, held) {
        (Some(u), _) => u,
        // Pipes keeps a WorkOS user's: none, nothing there
        (None, false) => return Ok(out),
        // a Vault keeps a person's, whoever they signed in as
        (None, true) => String::new(),
    };
    let api = &cfg.workos()?.api;
    let answer = match held {
        true => {
            let names: Vec<&str> = connections.iter().map(|p| p.name.as_str()).collect();
            crate::routed::ask_object(env, "VAULT", person, "wipe/held/list", &names).await?
        }
        false => crate::keys::pipes_accounts(env, api, &user).await?,
    };
    let again = crate::ask_registry(env, &ask).await?;
    if !held && again.subject.as_deref() != Some(user.as_str()) {
        return Err(CellError::host(format!("the WorkOS user of {person} changed while their wipe listed their connections")));
    }
    let kept = |provider: &str, id: &str| -> CellResult<Kept> {
        match again.failures.iter().find(|f| f.provider == provider && f.account == id) {
            None => Ok(Kept::default()),
            Some(f) => Ok(Kept { failures: Failures { tries: f.tries, first_ms: Some(f.first_ms) }, ended: wiping::Ended::of_code(f.ended).map_err(CellError::host)? }),
        }
    };
    let mut vendor = WipeVendor { env, cfg, api, person, user: &user, held };
    // bounded: at most `catalog::PROVIDERS_MAX` providers, `catalog::ACCOUNTS_MAX` accounts each
    for p in connections {
        let ids = wiping::listed(&answer, &p.name).map_err(|e| CellError::new(ErrorCode::UpstreamFailed, e))?;
        let revokes = p.connection_oauth.as_ref().is_some_and(|o| o.revoke.is_some());
        for id in ids {
            let ending = wiping::end_account(&mut vendor, &p.name, &id, revokes, kept(&p.name, &id)?, deadline, out.none_yet()).await?;
            match &ending {
                // the vendor's words, never: its code alone is ours
                Ending::Kept { tries, .. } => console_error!("{}", json!({ "wipe-connection": p.name, "account": id, "not-revoked": true, "tries": tries })),
                Ending::Deleted { given_up: Some(_) } => console_error!("{}", json!({ "wipe-connection": p.name, "account": id, "given-up": true })),
                Ending::Deleted { given_up: None } | Ending::Cut => {}
            }
            let cut = ending == Ending::Cut;
            out.add(&p.name, &id, ending);
            if cut {
                return Ok(out);
            }
        }
    }
    Ok(out)
}

/// A wipe's calls for one person's accounts (`wipe_connections::Vendor`):
/// Pipes' vend and delete by the account's id alone (`held`: their Vault's,
/// of what its wipe set aside, the vend its refresh token), the provider's
/// revoke at its row's `revoke` (`keys::connection_revoke_answer`), and the
/// registry's record of each (`calls::WipeRevokeNoted`).
struct WipeVendor<'a> {
    env: &'a Env,
    cfg: &'a Config,
    api: &'a str,
    person: &'a str,
    user: &'a str,
    held: bool,
}

impl fragment_core::wipe_connections::Vendor for WipeVendor<'_> {
    type Error = CellError;

    fn now(&self) -> i64 {
        crate::js::now_ms()
    }

    async fn vend(&mut self, provider: &str, id: &str) -> Result<(u16, Value), String> {
        if self.held {
            let answer: CellResult<Value> = crate::routed::ask_object(self.env, "VAULT", self.person, &format!("wipe/held/token/{provider}"), &id).await;
            return answer.map(|a| (200, a)).map_err(|e| e.message);
        }
        crate::keys::pipes_token(self.env, self.api, provider, self.user, Some(id)).await.map_err(|e| e.message)
    }

    async fn revoke(&mut self, provider: &str, token: &str) -> Result<(u16, Value), String> {
        let revoke = self.cfg.providers.get(provider).and_then(|p| p.connection_oauth.as_ref()).and_then(|o| o.revoke.as_deref()).ok_or_else(|| format!("{provider} names no revoke"))?;
        reachable(self.cfg, revoke).map_err(|e| e.message)?;
        crate::keys::connection_revoke_answer(self.env, provider, revoke, &fragment_core::connection_signin::revoke_form(token)).await.map_err(|e| e.message)
    }

    async fn delete(&mut self, provider: &str, id: &str) -> CellResult<()> {
        if self.held {
            let _: Value = crate::routed::ask_object(self.env, "VAULT", self.person, &format!("wipe/held/delete/{provider}"), &id).await?;
            return Ok(());
        }
        crate::keys::pipes_delete(self.env, self.api, provider, self.user, Some(id)).await
    }

    async fn note(&mut self, provider: &str, id: &str, note: fragment_core::wipe_connections::Note) -> CellResult<u32> {
        use fragment_core::wipe_connections::{Ended, Note};
        let ended = match note {
            Note::Failed => None,
            Note::Ended(e) => Some(Ended::code(Some(e))),
        };
        let ask = crate::registry::calls::WipeRevokeNoted { identity: self.person.to_string(), provider: provider.to_string(), account: id.to_string(), ended };
        Ok(crate::ask_registry(self.env, &ask).await?.tries)
    }
}

/// The grant behind `user`'s account at `provider` (of several, the one
/// `account` names), revoked with an access token Pipes mints for it (one
/// Pipes refuses, the account inactive or gone, has no grant left to
/// revoke here), its client authenticating as its row says
/// (`keys::connection_revoke`).
async fn revoke_grant(env: &Env, cfg: &Config, api: &str, provider: &str, user: &str, account: Option<&str>, revoke: &str) -> CellResult<bool> {
    reachable(cfg, revoke)?;
    let (status, answer) = crate::keys::pipes_token(env, api, provider, user, account).await?;
    let Some(token) = (status == 200 && answer["active"] == true).then(|| answer["access_token"]["access_token"].as_str()).flatten().filter(|t| !t.is_empty()) else {
        return Ok(false);
    };
    crate::keys::connection_revoke(env, provider, revoke, &fragment_core::connection_signin::revoke_form(token)).await
}

/// Each of the person's computers told their connections' states after a
/// disconnect, so its guest is given that one no more at its next read and
/// its swaps refuse it at once (they go by these states: computer.rs
/// `connection_token`), rather than once its states age out. A computer
/// not made yet has no guest. One not told is the disconnect's failure,
/// which the person asks again (each step of it may be asked twice).
/// Answers the states it told.
async fn disconnected_told(env: &Env, cfg: &Config, person: &str, provider: &str, user: Option<String>) -> CellResult<BTreeMap<String, ProviderState>> {
    let mut listed = ListedAccounts::default();
    let states = connection_states(env, cfg, person, std::future::ready(Ok(user)), Some(&mut listed)).await?;
    let told = OwnKeys { connections: Some(states), accounts: Some(held_of(cfg, &listed)) };
    match told_computers(env, person, &told).await {
        Ok(_) => Ok(told.connections.unwrap_or_default()),
        Err(e) => {
            console_error!("{}", json!({ "connection-disconnect": provider, "computer-not-told": e.code }));
            Err(CellError::new(e.code, format!("{provider} is disconnected, but your computer could not be told yet: disconnect again ({})", e.message)))
        }
    }
}

/// Tells each of `who`'s computers their connections' states (`told`, as
/// `computer/own-keys` takes them), all at once: one not made has nothing
/// to tell. Answers the own keys any kept from before the move (M16) and
/// could not hand to their Vault, still owed (their own computer's alone).
async fn told_computers(env: &Env, who: &str, told: &OwnKeys) -> CellResult<Vec<String>> {
    let computers = crate::computer::theirs(env, who).await?;
    let asked = futures_util::future::join_all(computers.iter().map(|c| crate::computer::call(env, c, told))).await;
    let mut owed = Vec::new();
    for answer in asked {
        match answer {
            Ok(keys) => owed.extend(keys.providers),
            Err(e) if e.code == ErrorCode::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(owed)
}

/// Each of the person's computers told their connections changed after a sign-in
/// connected one (`computer::connections_changed`): it forgets the states
/// it kept, and its guest reads its view again, those states read from
/// where they are kept (a read of them that fails makes the view partial,
/// which its guest reads again). So its guest has the connection at once,
/// and no copy of the states read here can land after a disconnect's.
/// Logged, never failed: the connection is made.
async fn connected_told(req: &Request, env: &Env, url: &Url) {
    match crate::auth::platform_session(req, env, url).await {
        Ok(Some((_, live))) => crate::computer::each_connections_changed(env, &live.identity.id).await,
        Ok(None) => {}
        Err(e) => console_error!("{}", json!({ "connection-sign-in": "connected", "computer-not-told": e.code })),
    }
}

/// Their own keys changed (M16: their Vault's): their open pages read
/// their computer again, whose agents' models may change, and so does its
/// guest. Logged, never failed.
async fn own_changed(env: &Env, person: &str) {
    if let Err(e) = crate::principal::ask(env, person, &crate::principal::calls::Changed {}).await {
        console_error!("{}", json!({ "own-key": "changed", "told": "owner", "error": e.code }));
    }
    crate::computer::each_view_changed(env, person, "own-key").await;
}

/// A sign-in to `provider`'s own key, begun: the person's Vault keeps
/// its nonce and verifier, and the nonce, the round trip's state, is bound
/// to their browser (`auth::Jar::begun`); answers the provider's page.
async fn sign_in(env: &Env, cfg: &Config, url: &Url, person: &str, provider: &str, o: &KeyOAuth) -> CellResult<Response> {
    reachable(cfg, &o.authorize)?;
    let crate::vault::Begun(nonce, challenge) = crate::vault::sign_in(env, person, provider).await?;
    if !roundtrip::valid_state(&nonce) || !own_signin::valid_token(&challenge) {
        return Err(CellError::host("the Vault began a sign-in with no nonce"));
    }
    let to = own_signin::authorize_url(o, &callback_url(cfg, provider), &challenge, &nonce);
    let mut resp = json_response(&json!({ "provider": provider, "url": to }))?;
    resp.headers_mut().append("set-cookie", &crate::auth::Jar::Own.begun(Trip::OwnKey, &nonce, url))?;
    Ok(resp)
}

/// Why an own-key sign-in did not finish. Each is a page that says what to
/// do, shown at a URL that holds no code (`?refused=<word>`): the callback
/// answers a refusal with a redirect there, so the provider's code (unspent,
/// when the browser was not the one that began it) leaves the address bar
/// and the history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unfinished {
    /// This browser did not begin it (no cookie, or another sign-in's), or
    /// began it too long ago, or began another since.
    NotBegunHere,
    /// No one is signed in to the platform here.
    SignedOut,
    /// The provider sent no code back: the person declined, or it failed.
    Declined,
    /// The person's computer has no such sign-in under way: finished
    /// already, expired, made for another provider, or never theirs.
    NotUnderWay,
    /// The provider refused the code (a 4xx): expired, or spent.
    CodeRefused,
    /// A connection's provider granted nothing its row asks for beyond
    /// signing in: the person unticked everything else.
    NoScopes,
    /// Another account, refused by Pipes: it connects one account a person
    /// for now (404 `multiple_connections_unavailable`). Nothing imported.
    OneAccount,
    /// Another account, past the row's `accounts_max` or Pipes' limit.
    /// Nothing imported.
    AccountLimit,
    /// Of several accounts, an earlier connect there may still land (its
    /// outcome unknown). Nothing imported.
    Finishing,
    /// The provider failed, or answered no key.
    NoKey,
}

impl Unfinished {
    const ALL: [Unfinished; 10] = [
        Unfinished::NotBegunHere,
        Unfinished::SignedOut,
        Unfinished::Declined,
        Unfinished::NotUnderWay,
        Unfinished::CodeRefused,
        Unfinished::NoScopes,
        Unfinished::OneAccount,
        Unfinished::AccountLimit,
        Unfinished::Finishing,
        Unfinished::NoKey,
    ];

    /// Its word in the clean URL.
    fn word(self) -> &'static str {
        match self {
            Unfinished::NotBegunHere => "elsewhere",
            Unfinished::SignedOut => "signed-out",
            Unfinished::Declined => "declined",
            Unfinished::NotUnderWay => "not-under-way",
            Unfinished::CodeRefused => "code-refused",
            Unfinished::NoScopes => "no-scopes",
            Unfinished::OneAccount => "one-account",
            Unfinished::AccountLimit => "account-limit",
            Unfinished::Finishing => "finishing",
            Unfinished::NoKey => "no-key",
        }
    }

    fn parse(word: &str) -> Option<Unfinished> {
        Unfinished::ALL.into_iter().find(|u| u.word() == word)
    }

    /// What its page says, of `provider` (its name for people: `named`).
    fn message(self, provider: &str) -> String {
        let says = match self {
            Unfinished::NotBegunHere => "This sign-in did not begin in this browser, or began too long ago, or another began since: connect again from settings.",
            Unfinished::SignedOut => "You are signed out here: sign in, then connect again from settings.",
            Unfinished::Declined => "The provider sent no key back (declined, or it failed): connect again from settings if you meant to.",
            Unfinished::NotUnderWay => "This sign-in is not one under way for you (finished already, or expired): connect again from settings.",
            Unfinished::CodeRefused => "The provider refused the sign-in's code (expired, or used): connect again from settings.",
            Unfinished::NoScopes => "You allowed nothing your agents could use, only who you are, so nothing was connected: connect again from settings and leave at least one permission ticked.",
            Unfinished::OneAccount => {
                return format!("This platform can connect one {} account for now, and you have one connected, so nothing was added. To use another, disconnect the one you have in settings, then connect again.", named(provider));
            }
            Unfinished::AccountLimit => return format!("You have connected as many {} accounts as this platform allows, so nothing was added: disconnect one in settings to add another.", named(provider)),
            Unfinished::Finishing => return format!("An earlier connect of a {} account may still be finishing, so nothing was connected: connect again from settings in a minute.", named(provider)),
            Unfinished::NoKey => "The provider gave no key back: connect again from settings.",
        };
        says.to_string()
    }
}

/// A provider's name for people, as settings writes it: its first letter
/// upper case (`google` is Google).
fn named(provider: &str) -> String {
    let mut chars = provider.chars();
    chars.next().map(|c| c.to_ascii_uppercase().to_string() + chars.as_str()).unwrap_or_default()
}

/// `GET /api/connections/{provider}/callback?code=&state=` on the
/// platform's host: the person's browser, back from the provider's page.
/// It finishes only the sign-in this browser began (its cookie holds the
/// state: `auth::trip_bound`), and only for the person signed in here: the
/// Vault is theirs (`vault::SignedIn::of`), never one a URL names, so
/// a sign-in someone else began and sent them seals nothing anywhere. The
/// code is exchanged for their key, which their Vault seals; a page
/// says so. A refusal at the provider (the person declined: no code) or
/// here is a 303 to `?refused=<word>`, a page that says what to do;
/// nothing is set.
pub(crate) async fn callback(req: &Request, env: &Env, url: &Url, provider: &str) -> CellResult<Response> {
    let cfg = Config::from_env(env);
    if !cfg.is_platform_host(url.host_str().unwrap_or_default()) {
        return Err(CellError::new(ErrorCode::NotFound, "a sign-in comes back to the platform's own host"));
    }
    let page = |status: u16, title: &str, says: &str| crate::auth::page(status, title, &format!("<p>{}</p><p><a href=\"/settings\">Back to settings</a></p>", crate::auth::esc(says)));
    let Some(p) = cfg.providers.get(provider) else { return page(400, "Not connected", "This platform offers no such provider.") };
    let trip = match p.kind {
        Kind::Own if p.oauth.is_some() => Trip::OwnKey,
        Kind::Connection if p.connection_oauth.is_some() => Trip::Connection,
        _ => return page(400, "Not connected", "Browser authorization is not configured for this provider."),
    };
    // the clean page a refusal is sent to: its word, and nothing else
    if let Some(word) = crate::auth::query(url, "refused") {
        let why = Unfinished::parse(&word).map_or_else(|| "This sign-in did not finish: connect again from settings.".to_string(), |u| u.message(provider));
        return page(400, "Not connected", &why);
    }
    let finished = if trip == Trip::Connection { finish_connection(req, env, url, provider).await? } else { finish(req, env, cfg, url, provider, p.oauth.as_ref().expect("checked above")).await? };
    let spent = (finished != Err(Unfinished::NotBegunHere)).then(|| crate::auth::Jar::Own.spent(trip, url));
    let mut resp = match finished {
        Ok(()) => page(200, "Connected", &format!("{provider} is connected: your agents can use it now. You can close this window."))?,
        Err(why) => {
            console_log!("{}", json!({ "connection-sign-in": provider, "unfinished": why.word() }));
            crate::auth::redirect(&format!("{}?refused={}", callback_url(cfg, provider), why.word()), &[])?.with_status(303)
        }
    };
    if let Some(spent) = spent {
        resp.headers_mut().append("set-cookie", &spent)?;
    }
    Ok(resp)
}

async fn finish_connection(req: &Request, env: &Env, url: &Url, provider: &str) -> CellResult<Result<(), Unfinished>> {
    use crate::registry::calls::{ConnectionFinished, FinishConnection};
    let Some(bound) = crate::auth::trip_bound(req, url, &[Trip::Connection])? else { return Ok(Err(Unfinished::NotBegunHere)) };
    let Some(session) = crate::auth::platform_session_token(req, url)? else { return Ok(Err(Unfinished::SignedOut)) };
    let code = crate::auth::query(url, "code").filter(|c| own_signin::valid_code(c) && crate::auth::query(url, "error").is_none());
    let call = FinishConnection::of(bound, session, provider.to_string(), code);
    Ok(match crate::ask_registry(env, &call).await {
        Ok(ConnectionFinished::Connected) => {
            connected_told(req, env, url).await;
            Ok(())
        }
        Ok(ConnectionFinished::NotUnderWay) => Err(Unfinished::NotUnderWay),
        Ok(ConnectionFinished::Declined) => Err(Unfinished::Declined),
        Ok(ConnectionFinished::CodeRefused) => Err(Unfinished::CodeRefused),
        Ok(ConnectionFinished::NoScopes) => Err(Unfinished::NoScopes),
        Ok(ConnectionFinished::OneAccount) => Err(Unfinished::OneAccount),
        Ok(ConnectionFinished::AccountLimit) => Err(Unfinished::AccountLimit),
        Ok(ConnectionFinished::Finishing) => Err(Unfinished::Finishing),
        Ok(ConnectionFinished::Failed) => Err(Unfinished::NoKey),
        Err(e) if e.code == ErrorCode::Unauthenticated => Err(Unfinished::SignedOut),
        // Do not leave a code in the URL on network/import failures. The
        // server has spent the transaction; connecting again is required.
        Err(_) => Err(Unfinished::NoKey),
    })
}

/// The own-key sign-in this request comes back with, finished: bound to
/// this browser, for the person signed in here, whose Vault began it
/// (another's has no such nonce, and keeps none of theirs); its verifier
/// taken (once), the provider's code exchanged with it, and the key sealed
/// by that Vault. `Err`: nothing is set.
async fn finish(req: &Request, env: &Env, cfg: &Config, url: &Url, provider: &str, o: &KeyOAuth) -> CellResult<Result<(), Unfinished>> {
    let Some(bound) = crate::auth::trip_bound(req, url, &[Trip::OwnKey])? else { return Ok(Err(Unfinished::NotBegunHere)) };
    let Some((_, live)) = crate::auth::platform_session(req, env, url).await? else { return Ok(Err(Unfinished::SignedOut)) };
    let signed = crate::vault::SignedIn::of(bound, &live.identity, provider);
    // taken whatever comes back: a declined sign-in is let go too
    let taken = crate::vault::signed_in(env, &signed).await;
    let Some(code) = crate::auth::query(url, "code").filter(|c| own_signin::valid_code(c)) else { return Ok(Err(Unfinished::Declined)) };
    let verifier = match taken {
        Ok(v) => v,
        Err(e) if matches!(e.code, ErrorCode::NotFound | ErrorCode::InvalidRequest) => return Ok(Err(Unfinished::NotUnderWay)),
        Err(e) => return Err(e),
    };
    reachable(cfg, &o.exchange)?;
    let host = url::Url::parse(&o.exchange).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
    let (status, answer) = crate::keys::own_key_exchange(&o.exchange, &own_signin::exchange_body(&code, &verifier), &host).await?;
    let key = match own_signin::key_of(status, &answer) {
        Ok(k) => k,
        Err(own_signin::ExchangeError::Refused(..)) => return Ok(Err(Unfinished::CodeRefused)),
        Err(own_signin::ExchangeError::Failed(_)) => {
            // the vendor's words, never (FIN-1108)
            console_error!("{}", json!({ "own-key-sign-in": provider, "no-key": true }));
            return Ok(Err(Unfinished::NoKey));
        }
    };
    crate::vault::own_put(env, signed.person(), provider, &crate::vault::OwnPut { key }).await?;
    own_changed(env, signed.person()).await;
    Ok(Ok(()))
}

/// Resolves and validates the live connected account `conn` belongs to `person`
/// when approving a Vault connection entry (`PUT /api/vault/{name}`), returning
/// a `ConnectionConsent` snapshot free of cosmetic labels or timestamps.
/// `granted_at` is anchored before reading live account state so a disconnect
/// racing approval always invalidates the grant.
pub(crate) async fn resolve_consent_for_grant(
    env: &Env,
    cfg: &Config,
    person: &str,
    conn: &fragment_proto::vault::ConnectionRef,
) -> CellResult<fragment_core::vault::ConnectionConsent> {
    let provider = cfg
        .providers
        .named(&conn.provider, true)
        .ok_or_else(|| CellError::invalid(format!("{:?} is not a connected-account provider this deployment offers", conn.provider)))?;
    let issuer = crate::keys::workos(env, cfg).await?.issuer();
    let auth = crate::ask_registry(
        env,
        &crate::registry::calls::ConnectionAuth {
            identity: person.into(),
            issuer,
            provider: conn.provider.clone(),
            account: conn.account.clone(),
            identifier: None,
        },
    )
    .await?;
    if auth.importing {
        return Err(CellError::new(ErrorCode::RateLimited, format!("a connect of your {} account is finishing now: try again in a moment", provider.title())));
    }
    if auth.fenced {
        return Err(CellError::new(ErrorCode::NotConnected, format!("connect {} in Settings → Connections before lending it", provider.title())));
    }
    let granted_at = crate::js::now_ms().max(auth.disconnected_at.map_or(0, |at| at.saturating_add(1)));
    let mut listed = ListedAccounts::default();
    connection_states(env, cfg, person, async { Ok(auth.subject.clone()) }, Some(&mut listed)).await?;
    let theirs = listed.accounts.get(&conn.provider).map(Vec::as_slice).unwrap_or_default();
    let chosen = match (provider.several(), conn.account.as_deref()) {
        (true, Some(id)) => theirs.iter().find(|a| !a.fenced && a.id.as_deref() == Some(id)),
        (true, None) => return Err(CellError::invalid(format!("{} takes several accounts: name the connected account id to lend", conn.provider))),
        (false, None) => theirs.iter().find(|a| !a.fenced),
        (false, Some(_)) => return Err(CellError::invalid(format!("{} connects one account here: omit account", conn.provider))),
    };
    let Some(account) = chosen else {
        return Err(CellError::new(ErrorCode::NotConnected, format!("connect {} in Settings → Connections before lending it", provider.title())));
    };
    match account.state {
        ProviderState::Connected => Ok(fragment_core::vault::ConnectionConsent {
            granted_at,
            identifier: account.identifier.clone(),
            scopes: fragment_core::vault::normalized_scopes(account.scopes.as_deref()),
        }),
        ProviderState::NeedsReauthorization => Err(CellError::new(
            ErrorCode::NotConnected,
            format!("reconnect {} in Settings → Connections before lending it", provider.title()),
        )),
        _ => Err(CellError::new(ErrorCode::NotConnected, format!("connect {} in Settings → Connections before lending it", provider.title()))),
    }
}

/// Derives live `ConnectionState` for each Vault connection entry on read
/// (`GET /api/vault`), using the same `check_connection_consent` rule as the
/// fetch path. Never stores status in Vault storage.
pub(crate) async fn derive_connection_states(
    env: &Env,
    cfg: &Config,
    person: &str,
    entries: &[(String, fragment_proto::vault::ConnectionRef, Option<fragment_core::vault::ConnectionConsent>)],
) -> BTreeMap<String, fragment_proto::vault::ConnectionState> {
    use fragment_proto::vault::ConnectionState;
    let mut out = BTreeMap::new();
    if entries.is_empty() {
        return out;
    }
    let issuer = match crate::keys::workos(env, cfg).await {
        Ok(w) => w.issuer(),
        Err(_) => {
            for (name, _, _) in entries {
                out.insert(name.clone(), ConnectionState::Unavailable);
            }
            return out;
        }
    };
    let mut listed = ListedAccounts::default();
    let user = match workos_user(env, cfg, person).await {
        Ok(u) => u,
        Err(_) => {
            for (name, _, _) in entries {
                out.insert(name.clone(), ConnectionState::Unavailable);
            }
            return out;
        }
    };
    let list_ok = connection_states(env, cfg, person, async { Ok(user.clone()) }, Some(&mut listed)).await.is_ok();
    for (name, conn, consent) in entries {
        let Some(provider) = cfg.providers.named(&conn.provider, true) else {
            out.insert(name.clone(), ConnectionState::ProviderUnavailable);
            continue;
        };
        let Some(consent) = consent else {
            out.insert(name.clone(), ConnectionState::Review);
            continue;
        };
        if !list_ok {
            out.insert(name.clone(), ConnectionState::Unavailable);
            continue;
        }
        let auth = match crate::ask_registry(
            env,
            &crate::registry::calls::ConnectionAuth {
                identity: person.into(),
                issuer: issuer.clone(),
                provider: conn.provider.clone(),
                account: conn.account.clone(),
                identifier: consent.identifier.clone(),
            },
        )
        .await
        {
            Ok(a) => a,
            Err(_) => {
                out.insert(name.clone(), ConnectionState::Unavailable);
                continue;
            }
        };
        let theirs = listed.accounts.get(&conn.provider).map(Vec::as_slice).unwrap_or_default();
        let chosen = match (provider.several(), conn.account.as_deref()) {
            (true, Some(id)) => theirs.iter().find(|a| !a.fenced && a.id.as_deref() == Some(id)),
            (false, None) => theirs.iter().find(|a| !a.fenced),
            _ => None,
        };
        let Some(account) = chosen else {
            out.insert(name.clone(), ConnectionState::Review);
            continue;
        };
        let state = fragment_core::vault::check_connection_consent(
            consent,
            auth.fenced,
            auth.disconnected_at,
            account.state,
            Some(account.identifier.as_deref()),
            account.scopes.as_deref(),
        );
        out.insert(name.clone(), state);
    }
    out
}

/// Vends an access token for a Vault connection lent to an app (`step_fetch`),
/// using the single `custody::access_token` seam and the same consent rule as
/// `derive_connection_states`. Fast path: one custody vend plus Registry auth
/// checks before and after the vend so a concurrent disconnect always wins.
pub(crate) async fn vend_for_app(
    env: &Env,
    cfg: &Config,
    owner: &str,
    key: &str,
    conn: &fragment_proto::vault::ConnectionRef,
    consent: &fragment_core::vault::ConnectionConsent,
    host: &str,
) -> CellResult<String> {
    use fragment_proto::vault::ConnectionState;
    let provider = cfg
        .providers
        .named(&conn.provider, true)
        .ok_or_else(|| CellError::new(ErrorCode::Forbidden, format!("{} is no longer offered on this deployment", conn.provider)))?;
    let title = provider.title();
    let revoked_err = || {
        CellError::new(
            ErrorCode::Forbidden,
            format!("{title} access for {key} was revoked or changed. Open Settings → Secrets to grant access again."),
        )
    };
    let reauth_err = || {
        CellError::new(
            ErrorCode::Forbidden,
            format!("{title} needs reconnecting before {key} can be used. Open Settings → Connections to reconnect."),
        )
    };
    let scopes_err = || {
        CellError::new(
            ErrorCode::Forbidden,
            format!("{title} permissions for {key} changed. Open Settings → Secrets to review and approve access."),
        )
    };
    if provider.takes(host).is_none() {
        return Err(CellError::new(ErrorCode::Forbidden, format!("{key} is lent toward other hosts than this fetch's")));
    }
    let issuer = crate::keys::workos(env, cfg).await?.issuer();
    let ask_auth = || crate::registry::calls::ConnectionAuth {
        identity: owner.into(),
        issuer: issuer.clone(),
        provider: conn.provider.clone(),
        account: conn.account.clone(),
        identifier: consent.identifier.clone(),
    };
    let auth = crate::ask_registry(env, &ask_auth()).await?;
    if auth.importing {
        return Err(CellError::new(ErrorCode::RateLimited, format!("{title} is still connecting: retrying")));
    }
    if auth.fenced || auth.disconnected_at.is_some_and(|at| at >= consent.granted_at) {
        return Err(revoked_err());
    }
    let in_vaults = crate::custody::in_vaults(cfg)?;
    let user = match (auth.subject.as_deref(), in_vaults) {
        (Some(u), _) => u,
        (None, true) => "",
        (None, false) => return Err(revoked_err()),
    };
    let whose = crate::custody::Whose { person: owner, user };
    let at = provider.account_host.as_ref().map(|a| (a, host));
    let mut inactive_state = None;
    let vended = match crate::custody::access_token(env, cfg, &conn.provider, whose, conn.account.as_deref(), at, |s| inactive_state = Some(s)).await {
        Ok(v) => v,
        Err(e) if e.code == ErrorCode::NotConnected => {
            return Err(match inactive_state {
                Some(ProviderState::NeedsReauthorization) => reauth_err(),
                _ => revoked_err(),
            });
        }
        Err(e) => return Err(e),
    };
    // Verify scopes directly from the single vend answer when present; fall back
    // to a targeted account read only if custody omitted scopes on vend.
    if let Some(scopes) = vended.scopes.as_deref() {
        if fragment_core::vault::check_connection_consent(consent, false, None, ProviderState::Connected, None, Some(scopes)) != ConnectionState::Active {
            return Err(scopes_err());
        }
    } else if consent.scopes.is_some() || consent.identifier.is_some() {
        let api = &cfg.workos()?.api;
        let account = match (provider.several(), conn.account.as_deref()) {
            (true, Some(id)) => {
                let raw = crate::custody::accounts(env, cfg, api, whose).await?;
                let list = accounts::listed(&raw, &conn.provider).map_err(|e| CellError::new(ErrorCode::UpstreamFailed, e))?;
                list.into_iter().find(|a| a.id.as_deref() == Some(id))
            }
            (false, None) => Some(crate::custody::state(env, cfg, api, &conn.provider, whose).await?).filter(|a| a.state != ProviderState::NotConnected),
            _ => None,
        };
        let Some(account) = account else { return Err(revoked_err()) };
        match fragment_core::vault::check_connection_consent(
            consent,
            false,
            None,
            account.state,
            Some(account.identifier.as_deref()),
            account.scopes.as_deref(),
        ) {
            ConnectionState::Active => {}
            ConnectionState::NeedsReauthorization => return Err(reauth_err()),
            _ => return Err(scopes_err()),
        }
    }
    // Final race check after async custody I/O: a disconnect or replacement
    // that landed while the token was vended stops the request before dispatch.
    let after = crate::ask_registry(env, &ask_auth()).await?;
    if after.importing {
        return Err(CellError::new(ErrorCode::RateLimited, format!("{title} is still connecting: retrying")));
    }
    if after.fenced || after.disconnected_at.is_some_and(|at| at >= consent.granted_at) {
        return Err(revoked_err());
    }
    Ok(vended.token)
}

