//! A person's connections, held in their own Vault where the deployment
//! keeps its people's tokens itself (FIN-883: a self-hosted box,
//! `FRAGMENT_CONNECTION_TOKENS=vault`; `fragment_core::held_connections`).
//! Hosted keeps them at WorkOS Pipes, and its Vaults hold none: every call
//! here is refused there.
//!
//! - **Kept beside the Vault's tables, not in them**: each provider's
//!   accounts are one key of its key-value storage (`held:<provider>`, a
//!   JSON list of `Held`), as its asks are, so its schema has no step for
//!   them and a rollback still reads the Vault. Read, checked and written
//!   in one turn (the storage is synchronous).
//! - **Sealed**: an account's access and refresh tokens are sealed for this
//!   Vault (`keys::seal`), as own keys are; its label, scopes and state are
//!   what settings shows, and are kept plain.
//! - **Refreshed as a swap asks** (`held_token`): an access token with
//!   `held_connections::REFRESH_MARGIN_MS` left or less is refreshed at its
//!   row's token endpoint first, one refresh an account at a time (a swap
//!   that finds one under way waits for it), and the new tokens are kept
//!   before one is answered, onto the record it read alone. A provider that
//!   refuses the grant for good marks it `needs_reauthorization`; one that
//!   fails otherwise leaves it, and an access token still alive is used.
//! - **Answered as Pipes answers** (`held_connections::list_json`,
//!   `token_answer`), so the platform's code above (custody.rs) reads one
//!   shape whichever keeps them.

use std::cell::RefCell;
use std::collections::BTreeSet;

use fragment_core::catalog::{ConnectionOAuth, Kind, Provider};
use fragment_core::connection_accounts::Imported;
use fragment_core::held_connections::{self as held, Custody, Grant, Held, HeldImport, Refreshed};
use fragment_proto::ErrorCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use worker::*;

use super::VaultCell;
use crate::error::{CellError, CellResult};
use crate::js;

/// The prefix of each provider's key: `held:<provider>`.
pub(super) const HELD_KEY: &str = "held:";

/// The prefix of each provider's key its person's wipe set aside
/// (`wiped-held:<provider>`), out of every use, until the wipe's
/// connections step revokes and deletes each (`VaultCell::wiped`).
const WIPED_KEY: &str = "wiped-held:";

/// How often a swap waiting for another's refresh of the same account
/// looks again.
const WAIT_POLL_MS: u64 = 100;

/// The accounts a refresh or a disconnect is under way for, by (provider,
/// id): one at a time each, in this Vault's isolate; and the grants whose
/// last refresh failed (by when each landed: a reconnect's new grant is
/// never paused for its old one's failure), until when no swap asks their
/// provider again (`held_connections::RETRY_AFTER_MS`).
#[derive(Default)]
pub(super) struct Refreshing {
    flights: RefCell<BTreeSet<(String, String)>>,
    failed: RefCell<std::collections::BTreeMap<(String, String), (i64, i64)>>,
}

/// `vault/held/token/<provider>`'s body: the account (of several; none, the
/// one a call naming none reaches), and whether its credential is asked
/// (an account host's call: its token beside its metadata).
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TokenAsk {
    pub account: Option<String>,
    pub credential: bool,
}

/// Every account `person` holds at each of `providers` (connections of the
/// catalog), as Pipes' plural list answers them.
pub(crate) async fn list(env: &Env, person: &str, providers: &[&str]) -> CellResult<Value> {
    crate::routed::ask_object(env, "VAULT", person, "vault/held/list", &providers).await
}

/// `person`'s account at `provider` a call naming none reaches, as Pipes
/// describes one; none: they hold none.
pub(crate) async fn state(env: &Env, person: &str, provider: &str) -> CellResult<Option<Value>> {
    crate::routed::ask_object(env, "VAULT", person, &path("state", provider)?, &()).await
}

/// `person`'s access token at `provider`, refreshed first when it is due,
/// as Pipes' vend answers one (`{active, …}`).
#[cfg(feature = "computer")]
pub(crate) async fn token(env: &Env, person: &str, provider: &str, ask: &TokenAsk) -> CellResult<Value> {
    crate::routed::ask_object(env, "VAULT", person, &path("token", provider)?, ask).await
}

/// A callback's grant kept in `person`'s Vault (`held_connections::land`):
/// what came of it.
#[cfg(feature = "registry")]
pub(crate) async fn import(env: &Env, person: &str, provider: &str, import: &HeldImport) -> CellResult<Imported> {
    let word: String = crate::routed::ask_object(env, "VAULT", person, &path("import", provider)?, import).await?;
    Ok(match word.as_str() {
        "done" => Imported::Done,
        "full" => Imported::Full,
        _ => Imported::Refused,
    })
}

/// `person`'s account at `provider` (of several, the one `account` names)
/// ended: its grant revoked where the row names `revoke`, then deleted
/// whatever the provider said. Whether the provider confirmed the revoke.
pub(crate) async fn end(env: &Env, person: &str, provider: &str, account: Option<&str>) -> CellResult<bool> {
    crate::routed::ask_object(env, "VAULT", person, &path("end", provider)?, &account).await
}

/// Every account `person` holds at `provider` made due for a refresh, its
/// access token's life ending `ms` from now (none: now; at most
/// `REFRESH_MARGIN_MS`), and any pause after a failed refresh there over,
/// as time passing would: a test fleet's lever, through their computer's.
/// How many.
#[cfg(feature = "computer")]
pub(crate) async fn expire(env: &Env, person: &str, provider: &str, ms: Option<u32>) -> CellResult<u64> {
    crate::routed::ask_object(env, "VAULT", person, &path("expire", provider)?, &ms).await
}

/// `vault/held/<op>/<provider>`, the provider a catalog name's form,
/// refused before any route is built.
fn path(op: &str, provider: &str) -> CellResult<String> {
    if !fragment_core::catalog::valid_name(provider) {
        return Err(CellError::invalid(format!("{provider:?} is no provider's name")));
    }
    Ok(format!("vault/held/{op}/{provider}"))
}

/// An account's flight (a refresh, or a disconnect): let go however it
/// ends, an error or a dropped call included.
struct Flight<'a> {
    refreshing: &'a Refreshing,
    key: (String, String),
}

impl Drop for Flight<'_> {
    fn drop(&mut self) {
        self.refreshing.flights.borrow_mut().remove(&self.key);
    }
}

/// How often a swap or a disconnect waiting for an account's flight looks again.
async fn wait_poll() {
    Delay::from(std::time::Duration::from_millis(WAIT_POLL_MS)).await;
}

impl VaultCell {
    /// `vault/held/…`'s calls, each refused unless this deployment keeps
    /// its connections in Vaults.
    pub(super) async fn held(&self, rest: &[&str], body: &[u8]) -> CellResult<String> {
        if self.cfg.workos()?.tokens != Custody::Vault {
            return Err(CellError::new(ErrorCode::NotFound, "this deployment keeps connections at WorkOS Pipes, not in Vaults"));
        }
        match rest {
            ["list"] => self.held_list(crate::json_body(body)?),
            ["state", provider] => {
                // a row with no sign-in of its own (Pipes' alone) holds none here
                if !fragment_core::catalog::valid_name(provider) {
                    return Err(CellError::invalid(format!("{provider:?} is no provider's name")));
                }
                let list = self.accounts_now(provider)?;
                Ok(held::named(&list, None).map_or_else(|| "null".to_string(), |h| held::described_json(h).to_string()))
            }
            ["token", provider] => self.held_token(provider, crate::json_body(body)?).await,
            ["import", provider] => self.held_import(provider, crate::json_body(body)?).await,
            ["end", provider] => self.held_end(provider, crate::json_body(body)?).await,
            ["expire", provider] if self.cfg.test_hooks => {
                self.connection(provider)?;
                // time passing: a pause after a failed refresh is over too
                self.refreshing.failed.borrow_mut().retain(|(p, _), _| p != provider);
                // its life's end `ms` from now (none: now): due either way,
                // and alive while `ms` lasts
                let ms: Option<u32> = crate::json_body(body)?;
                let mut list = self.accounts_at(provider)?;
                let now = js::now_ms();
                for h in list.iter_mut() {
                    h.expires_ms = now + i64::from(ms.unwrap_or(0)).min(held::REFRESH_MARGIN_MS);
                }
                self.keep_held(provider, &list)?;
                Ok(list.len().to_string())
            }
            _ => Err(CellError::new(ErrorCode::NotFound, format!("no route vault/held/{}", rest.join("/")))),
        }
    }

    /// `provider`, a connection of the catalog with a sign-in of its own.
    fn connection(&self, provider: &str) -> CellResult<(&'static Provider, &'static ConnectionOAuth)> {
        let p = self.cfg.providers.get(provider).filter(|p| p.kind == Kind::Connection).ok_or_else(|| CellError::invalid(format!("{provider:?} is no connection here")))?;
        let o = p.connection_oauth.as_ref().ok_or_else(|| CellError::new(ErrorCode::NotConnected, format!("{provider} has no sign-in configured here")))?;
        Ok((p, o))
    }

    /// The accounts kept at `provider`, oldest first.
    fn accounts_at(&self, provider: &str) -> CellResult<Vec<Held>> {
        match js::kv_get(&self.raw, &format!("{HELD_KEY}{provider}"))? {
            None => Ok(vec![]),
            Some(text) => crate::json_text(&text).map_err(|e| CellError::host(format!("{provider}'s held accounts: {e}"))),
        }
    }

    /// The accounts kept at `provider` as they stand for its row now: one
    /// another client was granted needs connecting again
    /// (`held_connections::current`).
    fn accounts_now(&self, provider: &str) -> CellResult<Vec<Held>> {
        let list = self.accounts_at(provider)?;
        Ok(match self.cfg.providers.get(provider).and_then(|p| p.connection_oauth.as_ref()) {
            Some(o) => held::current(list, &held::client_of(o)),
            None => list,
        })
    }

    /// Whether `h` is still the account kept at `provider`, its grant as it
    /// was read: a token read before a wait goes out only while it is.
    fn still(&self, provider: &str, h: &Held) -> CellResult<bool> {
        Ok(self.accounts_now(provider)?.iter().any(|k| k.id == h.id && k.generation == h.generation && k.authorized))
    }

    /// `list` kept as `provider`'s accounts (none: its key gone).
    fn keep_held(&self, provider: &str, list: &[Held]) -> CellResult<()> {
        let key = format!("{HELD_KEY}{provider}");
        if list.is_empty() {
            return js::kv_delete(&self.raw, &key);
        }
        let text = serde_json::to_string(list).map_err(|e| CellError::host(format!("held accounts' JSON: {e}")))?;
        js::kv_put(&self.raw, &key, &text)
    }

    /// Whether any account is kept (a wipe's `view`).
    pub(super) fn holds_held(&self) -> CellResult<bool> {
        Ok(!js::kv_list(&self.raw, HELD_KEY)?.is_empty())
    }

    /// Every account kept, set aside for the wipe's connections step (a
    /// wipe's end, in its turn): each provider's moved to its wiped key,
    /// beside any set aside before, and no use reads it again. A provider
    /// the deployment no longer offers has no row to revoke at, and its
    /// step never lists it: its accounts are deleted here, said in the log.
    pub(super) fn set_aside(&self) -> CellResult<()> {
        for (key, text) in js::kv_list(&self.raw, HELD_KEY)? {
            let provider = key.strip_prefix(HELD_KEY).unwrap_or(&key).to_string();
            if self.cfg.providers.get(&provider).is_none_or(|p| p.kind != Kind::Connection) {
                console_error!("{}", json!({ "vault": "wipe-held", "provider": provider, "unrevoked": "no longer offered" }));
                js::kv_delete(&self.raw, &key)?;
                continue;
            }
            let mut aside = self.aside_at(&provider)?;
            let list: Vec<Held> = crate::json_text(&text).map_err(|e| CellError::host(format!("{provider}'s held accounts: {e}")))?;
            aside.extend(list.into_iter().filter(|h| !aside.iter().any(|a| a.id == h.id)).collect::<Vec<_>>());
            self.keep_aside(&provider, &aside)?;
            js::kv_delete(&self.raw, &key)?;
        }
        Ok(())
    }

    /// The accounts its wipe set aside at `provider`.
    fn aside_at(&self, provider: &str) -> CellResult<Vec<Held>> {
        match js::kv_get(&self.raw, &format!("{WIPED_KEY}{provider}"))? {
            None => Ok(vec![]),
            Some(text) => crate::json_text(&text).map_err(|e| CellError::host(format!("{provider}'s wiped accounts: {e}"))),
        }
    }

    fn keep_aside(&self, provider: &str, list: &[Held]) -> CellResult<()> {
        let key = format!("{WIPED_KEY}{provider}");
        if list.is_empty() {
            return js::kv_delete(&self.raw, &key);
        }
        let text = serde_json::to_string(list).map_err(|e| CellError::host(format!("wiped accounts' JSON: {e}")))?;
        js::kv_put(&self.raw, &key, &text)
    }

    /// The wipe's connections step's calls (connections.rs `wipe`, as Pipes
    /// answers it): `list` each account set aside at the providers named,
    /// as Pipes' plural list; `token/<provider>` an account's refresh token
    /// to revoke its grant with (a refresh token's revocation ends the
    /// grant), as Pipes' vend answers, or none (`needs_reauthorization`: its
    /// provider refused it already, so there is no grant to revoke); and
    /// `delete/<provider>` an account deleted.
    pub(super) async fn wiped(&self, rest: &[&str], body: &[u8]) -> CellResult<String> {
        let named = |provider: &str| -> CellResult<()> {
            match fragment_core::catalog::valid_name(provider) {
                true => Ok(()),
                false => Err(CellError::invalid(format!("{provider:?} is no provider's name"))),
            }
        };
        match rest {
            ["list"] => {
                let providers: Vec<String> = crate::json_body(body)?;
                if providers.len() > fragment_core::catalog::PROVIDERS_MAX {
                    return Err(CellError::invalid(format!("list at most {} providers", fragment_core::catalog::PROVIDERS_MAX)));
                }
                // a provider dropped from the deployment since its wipe set
                // them aside: no row to revoke at, and no list names it
                for (key, _) in js::kv_list(&self.raw, WIPED_KEY)? {
                    let provider = key.strip_prefix(WIPED_KEY).unwrap_or(&key);
                    if !providers.iter().any(|p| p == provider) {
                        console_error!("{}", json!({ "vault": "wipe-held", "provider": provider, "unrevoked": "no longer offered" }));
                        js::kv_delete(&self.raw, &key)?;
                    }
                }
                let mut by = Vec::with_capacity(providers.len());
                for p in providers {
                    named(&p)?;
                    let list = self.aside_at(&p)?;
                    by.push((p, list));
                }
                Ok(held::list_json(&by).to_string())
            }
            ["token", provider] => {
                named(provider)?;
                let id: String = crate::json_body(body)?;
                // a refresh begun before the wipe lands first: its new
                // tokens (a rotated refresh token) are the ones revoked
                let key = (provider.to_string(), id.clone());
                let until = js::now_ms() + held::REFRESH_WAIT_MS;
                while self.refreshing.flights.borrow().contains(&key) {
                    if js::now_ms() >= until {
                        return Err(CellError::new(ErrorCode::RateLimited, format!("{provider}'s token is still being refreshed: the wipe tries again")));
                    }
                    wait_poll().await;
                }
                let list = self.aside_at(provider)?;
                let Some(h) = list.iter().find(|h| h.id == id) else { return Ok(held::inactive("not_installed").to_string()) };
                // refused by its provider already: no grant left to revoke
                if !h.authorized {
                    return Ok(held::inactive("needs_reauthorization").to_string());
                }
                // another client's grant goes to its own token server alone
                // (a client id the row changed, at the same server, revokes
                // there); one of another server is a failed try, given up
                // after its tries with a note
                let row = self.cfg.providers.get(provider).and_then(|p| p.connection_oauth.as_ref());
                if row.is_none_or(|o| !held::same_server(&h.client, o) || held::revoke_at(o).is_none()) {
                    return Err(CellError::new(ErrorCode::Conflict, format!("{provider}'s grant was given by another token server than the one its row names now: it is not sent there")));
                }
                let opened = crate::keys::open(&self.env, &self.scope(), &h.sealed).await?;
                let grant: Grant = serde_json::from_slice(&opened.plaintext).map_err(|_| CellError::host("a held grant that does not open as one"))?;
                Ok(json!({ "active": true, "access_token": { "access_token": grant.refresh } }).to_string())
            }
            ["delete", provider] => {
                named(provider)?;
                let id: String = crate::json_body(body)?;
                let mut list = self.aside_at(provider)?;
                list.retain(|h| h.id != id);
                self.keep_aside(provider, &list)?;
                Ok("{}".into())
            }
            _ => Err(CellError::new(ErrorCode::NotFound, format!("no route wipe/held/{}", rest.join("/")))),
        }
    }

    /// Every account kept, deleted (a wiped Vault's, as it reads its
    /// tables: what a release from before set-aside wiped, or none).
    pub(super) fn forget_held(&self) -> CellResult<()> {
        for (key, _) in js::kv_list(&self.raw, HELD_KEY)? {
            js::kv_delete(&self.raw, &key)?;
        }
        Ok(())
    }

    fn held_list(&self, providers: Vec<String>) -> CellResult<String> {
        if providers.len() > fragment_core::catalog::PROVIDERS_MAX {
            return Err(CellError::invalid(format!("list at most {} providers", fragment_core::catalog::PROVIDERS_MAX)));
        }
        let mut by = Vec::with_capacity(providers.len());
        for p in providers {
            if !fragment_core::catalog::valid_name(&p) {
                return Err(CellError::invalid(format!("{p:?} is no provider's name")));
            }
            let list = self.accounts_now(&p)?;
            by.push((p, list));
        }
        Ok(held::list_json(&by).to_string())
    }

    /// `h`'s tokens, opened (and sealed again under the current host
    /// secret, kept only onto the record as it was read).
    async fn open_grant(&self, provider: &str, h: &Held) -> CellResult<Grant> {
        let opened = crate::keys::open(&self.env, &self.scope(), &h.sealed).await?;
        if let Some(resealed) = opened.resealed {
            let mut list = self.accounts_at(provider)?;
            if let Some(kept) = list.iter_mut().find(|k| k.id == h.id && k.sealed == h.sealed) {
                kept.sealed = resealed;
                self.keep_held(provider, &list)?;
            }
        }
        serde_json::from_slice(&opened.plaintext).map_err(|_| CellError::host("a held grant that does not open as one"))
    }

    async fn seal_grant(&self, grant: &Grant) -> CellResult<String> {
        let text = serde_json::to_vec(grant).map_err(|e| CellError::host(format!("a grant's JSON: {e}")))?;
        crate::keys::seal(&self.env, &self.scope(), &text).await
    }

    /// A swap's token (`TokenAsk`): the access token held, refreshed first
    /// when it is due, by one swap at a time (another waits, up to
    /// `REFRESH_WAIT_MS`, then reads what it kept), as Pipes' vend answers;
    /// answered only while its account is still the one read (a disconnect
    /// or a reconnect meanwhile stands). After a failed refresh no swap asks
    /// the provider again for `RETRY_AFTER_MS`: a token alive is used, one
    /// past its life refused at once.
    async fn held_token(&self, provider: &str, ask: TokenAsk) -> CellResult<String> {
        let (p, o) = self.connection(provider)?;
        let until = js::now_ms() + held::REFRESH_WAIT_MS;
        let late = || CellError::new(ErrorCode::UpstreamFailed, format!("{provider}'s token is still being refreshed: try again in a moment"));
        // bounded: each pass after the first waited, or saw the account
        // change, and the passes end at `until`
        loop {
            let now = js::now_ms();
            if now >= until {
                return Err(late());
            }
            let list = self.accounts_now(provider)?;
            let Some(h) = held::named(&list, ask.account.as_deref()).cloned() else { return Ok(held::inactive("not_installed").to_string()) };
            if !h.authorized {
                return Ok(held::inactive("needs_reauthorization").to_string());
            }
            let key = (provider.to_string(), h.id.clone());
            let resting = self.refreshing.failed.borrow().get(&key).is_some_and(|(landed, until)| *landed == h.landed_ms && *until > now);
            if !held::due(&h, now) || (resting && held::alive(&h, now)) {
                let grant = self.open_grant(provider, &h).await?;
                if !self.still(provider, &h)? {
                    continue;
                }
                return Ok(held::token_answer(&grant.access, &h, ask.credential).to_string());
            }
            if resting {
                return Err(CellError::new(ErrorCode::UpstreamFailed, format!("{provider} did not refresh its token just now: try again in a moment")));
            }
            if !self.refreshing.flights.borrow_mut().insert(key.clone()) {
                wait_poll().await;
                continue;
            }
            let _flight = Flight { refreshing: &self.refreshing, key };
            return self.refresh(provider, p, o, h, ask.credential).await;
        }
    }

    /// `h` refreshed at its provider: its new tokens kept onto it as it was
    /// read (a reconnect or a disconnect meanwhile stands, and this swap
    /// asks again), a grant gone marked so, and a failure leaving it (its
    /// access token used while it is alive).
    async fn refresh(&self, provider: &str, p: &Provider, o: &ConnectionOAuth, h: Held, credential: bool) -> CellResult<String> {
        let grant = self.open_grant(provider, &h).await?;
        let answered = crate::keys::connection_refresh(&self.env, provider, o, &grant.refresh).await;
        let now = js::now_ms();
        let refreshed = match &answered {
            Ok((status, answer)) => held::refreshed(o, p.account_host.as_ref(), *status, answer),
            Err(_) => Refreshed::Failed("no answer".into()),
        };
        let changed = || CellError::new(ErrorCode::UpstreamFailed, format!("{provider}'s account changed as its token was refreshed: try again"));
        let key = (provider.to_string(), h.id.clone());
        match &refreshed {
            Refreshed::Failed(_) => self.refreshing.failed.borrow_mut().insert(key, (h.landed_ms, now + held::RETRY_AFTER_MS)),
            _ => self.refreshing.failed.borrow_mut().remove(&key),
        };
        match refreshed {
            Refreshed::Tokens(renewed) => {
                let access = renewed.access.clone();
                let refresh = renewed.refresh.clone().unwrap_or(grant.refresh);
                let sealed = self.seal_grant(&Grant { access: access.clone(), refresh }).await?;
                if self.wiped.get() {
                    // wiped while it refreshed: the grant its wipe set aside
                    // takes the new tokens (a rotated refresh token is the
                    // one its connections step must revoke), never answered
                    let mut aside = self.aside_at(provider)?;
                    if let Some(at) = aside.iter().position(|k| k.id == h.id && k.landed_ms == h.landed_ms) {
                        aside[at] = held::renew(&aside[at], &renewed, sealed, now);
                        self.keep_aside(provider, &aside)?;
                    }
                    return Err(CellError::new(ErrorCode::Forbidden, "this person was wiped: their vault keeps nothing"));
                }
                let mut list = self.accounts_at(provider)?;
                let at = list.iter().position(|k| k.id == h.id && k.generation == h.generation).ok_or_else(changed)?;
                list[at] = held::renew(&list[at], &renewed, sealed, now);
                self.keep_held(provider, &list)?;
                Ok(held::token_answer(&access, &list[at], credential).to_string())
            }
            Refreshed::Reauthorize => {
                console_error!("{}", json!({ "vault": "held-refresh", "provider": provider, "refused": "grant" }));
                let mut list = self.accounts_at(provider)?;
                let at = list.iter().position(|k| k.id == h.id && k.generation == h.generation).ok_or_else(changed)?;
                list[at].authorized = false;
                list[at].generation += 1;
                self.keep_held(provider, &list)?;
                Ok(held::inactive("needs_reauthorization").to_string())
            }
            Refreshed::Failed(why) => {
                // the vendor's words in its answer alone, never its log (FIN-1108)
                console_error!("{}", json!({ "vault": "held-refresh", "provider": provider, "failed": true }));
                match held::alive(&h, now) {
                    true if self.still(provider, &h)? => Ok(held::token_answer(&grant.access, &h, credential).to_string()),
                    true => Err(changed()),
                    false => Err(CellError::new(ErrorCode::UpstreamFailed, format!("{provider} did not refresh its token ({why}): try again in a moment"))),
                }
            }
        }
    }

    /// A callback's grant kept (`held_connections::land`), sealed, its
    /// tokens checked as the swap sends them: `done`, `full` or `refused`.
    async fn held_import(&self, provider: &str, import: HeldImport) -> CellResult<String> {
        let (p, o) = self.connection(provider)?;
        let ok = fragment_core::connection_signin::token_ok;
        if !ok(&import.grant.access) || !ok(&import.grant.refresh) {
            return Err(CellError::invalid("a grant's tokens are printable, with no space"));
        }
        let sealed = self.seal_grant(&import.grant).await?;
        // kept in one turn, after the seal's wait
        if self.wiped.get() {
            return Err(CellError::new(ErrorCode::Forbidden, "this person was wiped: their vault keeps nothing"));
        }
        let id = format!("{}{}", held::ID_PREFIX, hex::encode(js::random_bytes::<12>()));
        let mut list = self.accounts_at(provider)?;
        let word = match held::land(&mut list, &import, &held::client_of(o), sealed, id, usize::from(p.accounts_max()), js::now_ms()) {
            Imported::Done => {
                self.keep_held(provider, &list)?;
                "done"
            }
            Imported::Full => "full",
            _ => "refused",
        };
        serde_json::to_string(word).map_err(|e| CellError::host(e.to_string()))
    }

    /// An account ended (a disconnect): in its account's flight, so no
    /// refresh runs beside it (one under way ends first, and its rotated
    /// refresh token is the one revoked), its grant as it is then revoked
    /// with its refresh token where the row names `revoke` (RFC 7009: a
    /// refresh token's revocation ends the grant, where an access token's
    /// may end that token alone; and only toward the client it was granted
    /// to), then deleted whatever the provider said, since its person asked
    /// for their agents to lose it: the grant it revoked alone, so a connect
    /// that landed a new one meanwhile stands (its person connected again).
    /// One whose seal no longer opens (its host secret retired since) is
    /// deleted unrevoked. Whether the provider confirmed; one not held
    /// revokes nothing.
    async fn held_end(&self, provider: &str, account: Option<String>) -> CellResult<String> {
        let (_, o) = self.connection(provider)?;
        let until = js::now_ms() + held::REFRESH_WAIT_MS;
        // the grant its person asked to disconnect: a reconnect that lands
        // a new one under the same account while this waits is theirs, and
        // stands
        let mut asked: Option<i64> = None;
        // bounded: each pass waits, and the passes end at `until`
        let (h, _flight) = loop {
            let list = self.accounts_at(provider)?;
            let Some(h) = held::named(&list, account.as_deref()).cloned() else { return Ok("false".into()) };
            if *asked.get_or_insert(h.landed_ms) != h.landed_ms {
                return Ok("false".into());
            }
            let key = (provider.to_string(), h.id.clone());
            if self.refreshing.flights.borrow_mut().insert(key.clone()) {
                break (h, Flight { refreshing: &self.refreshing, key });
            }
            if js::now_ms() >= until {
                return Err(CellError::new(ErrorCode::RateLimited, format!("{provider}'s token is being refreshed: disconnect again in a moment")));
            }
            wait_poll().await;
        };
        let revoked = match held::revoke_at(o) {
            Some(revoke) if (revoke.starts_with("https://") || self.cfg.egress_local) && h.client == held::client_of(o) => match self.open_grant(provider, &h).await {
                Ok(grant) => match crate::keys::connection_revoke(&self.env, provider, revoke, &fragment_core::connection_signin::revoke_form(&grant.refresh)).await {
                    Ok(r) => r,
                    Err(e) => {
                        console_error!("{}", json!({ "vault": "held-end", "provider": provider, "not-revoked": e.code }));
                        false
                    }
                },
                Err(e) => {
                    console_error!("{}", json!({ "vault": "held-end", "provider": provider, "unopened": e.code }));
                    false
                }
            },
            _ => false,
        };
        let mut list = self.accounts_at(provider)?;
        list.retain(|k| k.id != h.id || k.landed_ms != h.landed_ms);
        self.keep_held(provider, &list)?;
        Ok(revoked.to_string())
    }
}
