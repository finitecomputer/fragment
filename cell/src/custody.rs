//! Where a person's connection tokens are kept and refreshed (FIN-883;
//! docs/secrets.md): WorkOS Pipes, by the WorkOS user they signed in as
//! (hosted), or their own Vault (a self-hosted box, whose sign-in is its
//! identity door and which has no Pipes: `FRAGMENT_CONNECTION_TOKENS=vault`,
//! vault/held.rs). The deployment's config picks one (Paul, 2026-12-01).
//!
//! Each call here is one of Pipes' and answers as Pipes answers, so the
//! sign-in, the registry's fences, settings and the swap read one shape,
//! whichever keeps the tokens.

use fragment_core::catalog::{AccountHost, Kind};
use fragment_core::held_connections::Custody;
use fragment_proto::{computer::ProviderState, ErrorCode};
use serde_json::Value;
use worker::Env;

use crate::config::Connecting;
use crate::error::{CellError, CellResult};
use crate::keys::PipesAccount;

/// Whose connections: the person (their Vault's), and the WorkOS user they
/// signed in as (Pipes').
#[derive(Clone, Copy)]
pub struct Whose<'a> {
    pub person: &'a str,
    pub user: &'a str,
}

/// Whether `cfg`'s deployment keeps its people's tokens in their Vaults.
pub fn in_vaults(cfg: &impl Connecting) -> CellResult<bool> {
    Ok(cfg.workos()?.tokens == Custody::Vault)
}

/// Every account the person holds at each connection of the catalog, as
/// Pipes' plural list answers them (`keys::pipes_accounts`).
pub async fn accounts(env: &Env, cfg: &impl Connecting, api: &str, whose: Whose<'_>) -> CellResult<Value> {
    if in_vaults(cfg)? {
        let names: Vec<&str> = cfg.catalog().providers().iter().filter(|p| p.kind == Kind::Connection).map(|p| p.name.as_str()).collect();
        return crate::vault::held::list(env, whose.person, &names).await;
    }
    crate::keys::pipes_accounts(env, api, whose.user).await
}

/// The person's account at `provider` a call naming none reaches, with no
/// token (`keys::pipes_state`).
pub async fn state(env: &Env, cfg: &impl Connecting, api: &str, provider: &str, whose: Whose<'_>) -> CellResult<PipesAccount> {
    if in_vaults(cfg)? {
        let described = crate::vault::held::state(env, whose.person, provider).await?;
        return Ok(described.map_or_else(PipesAccount::none, |a| fragment_core::connection_accounts::described(&a)));
    }
    crate::keys::pipes_state(env, api, provider, whose.user).await
}

/// The person's token at `provider` for a swap or lent app fetch (of several,
/// `account`'s): (status, `{active, access_token: {…}}`), or with `credential`
/// (an account host's call) `{active, credential: {value, metadata}}`
/// (`keys::pipes_token`, `keys::pipes_credential`). Held in their Vault,
/// it is refreshed first when it is due.
pub async fn token(env: &Env, cfg: &impl Connecting, api: &str, provider: &str, whose: Whose<'_>, account: Option<&str>, credential: bool) -> CellResult<(u16, Value)> {
    if in_vaults(cfg)? {
        let ask = crate::vault::held::TokenAsk { account: account.map(str::to_string), credential };
        return Ok((200, crate::vault::held::token(env, whose.person, provider, &ask).await?));
    }
    match credential {
        false => crate::keys::pipes_token(env, api, provider, whose.user, account).await,
        true => crate::keys::pipes_credential(env, api, provider, whose.user, account).await,
    }
}

/// Access token vended by custody together with any OAuth scopes returned on
/// the vend answer (`None` if the provider/Pipes omitted scopes).
pub(crate) struct Vended {
    pub token: String,
    pub scopes: Option<Vec<String>>,
}

/// Both app fetches and computer swaps use the selected account's token from
/// this single seam. Only a computer keeps a cached view of its connection
/// state (`note`).
pub(crate) async fn access_token(
    env: &Env,
    cfg: &impl Connecting,
    provider: &str,
    whose: Whose<'_>,
    account: Option<&str>,
    at: Option<(&AccountHost, &str)>,
    note: impl FnOnce(ProviderState),
) -> CellResult<Vended> {
    let (status, answer) = token(env, cfg, cfg.workos()?.api.as_str(), provider, whose, account, at.is_some()).await?;
    if status != 200 {
        crate::error::vendor_said("WorkOS", "token", status, answer["message"].as_str().unwrap_or_default());
        return Err(CellError::new(ErrorCode::UpstreamFailed, format!("WorkOS refused {provider}'s token ({status})")));
    }
    if answer["active"] != true {
        let (state, why) = match answer["error"].as_str() {
            Some("needs_reauthorization") => (ProviderState::NeedsReauthorization, format!("connect {provider} again: its account needs authorizing again")),
            _ => (ProviderState::NotConnected, format!("connect {provider} first: no account is connected")),
        };
        note(state);
        return Err(CellError::new(ErrorCode::NotConnected, why));
    }
    let container = match at {
        None => &answer["access_token"],
        Some(_) => &answer["credential"],
    };
    let token = match at {
        None => container["access_token"].as_str(),
        Some(_) => container["value"].as_str(),
    };
    let token = token.filter(|t| !t.is_empty()).ok_or_else(|| CellError::new(ErrorCode::UpstreamFailed, "WorkOS answered no token"))?;
    note(ProviderState::Connected);
    if let Some((a, host)) = at {
        match a.of_metadata(&container["metadata"]) {
            Some(its) if its == host => {}
            Some(its) => return Err(CellError::new(ErrorCode::Forbidden, format!("this {provider} account is at {its}, not {host}: send its calls there"))),
            None => return Err(CellError::new(ErrorCode::UpstreamFailed, format!("WorkOS names no host under {} for this {provider} account: connect {provider} again", a.under))),
        }
    }
    let scopes = container["scopes"]
        .as_array()
        .map(|arr| arr.iter().filter_map(|v| v.as_str().map(str::to_string)).collect());
    Ok(Vended { token: token.to_string(), scopes })
}
