//! Connected-account lends to owned apps (FIN-1101): pure validation,
//! storage-list manipulation, target-app policy, and provider egress
//! placement checks.
//!
//! A lend binds one specific connected account (`provider`, optional
//! `account` id) to one specific app life (`app`, `life` = fragment npub)
//! under one placeholder name (`key`, e.g. `GOOGLE_TOKEN`). Grants live in
//! the owner's `Vault` DO KV storage (`conn-lend:<app>`) so no token is ever
//! stored on the app and no Vault schema step is needed.

use std::collections::BTreeMap;

use fragment_proto::vault::ConnectionLend;
use fragment_proto::{valid_fragment_name, valid_secret_name, FragmentKind};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::catalog::{AccountHost, Kind, Placement, Provider, Takes};
use crate::connection_accounts::valid_account_id;
use crate::secrets::{placeholders, url_placeholders};

/// Maximum connected-account lends on a single app.
pub const LENDS_PER_APP_MAX: usize = 16;
/// Maximum total connected-account lends held by one person across all apps.
pub const LENDS_TOTAL_MAX: usize = 64;

/// What a person's Vault stores per lent connected account (KV key
/// `conn-lend:<app>`, JSON list of `StoredLend`). Never holds a token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredLend {
    pub app: String,
    /// The app fragment's life key (`npub`) at grant time: a deleted and
    /// recreated fragment with the same name has a new life and never
    /// inherits this grant.
    pub life: String,
    pub key: String,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// Provider's stable account identifier (e.g., OIDC `sub`) at grant time,
    /// used to match per-account disconnect fences (`FENCE_ACCOUNT`) without
    /// leaking into the public wire view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_identifier: Option<String>,
    /// Fingerprint of the granted account and scopes. A changed connection needs consent again.
    #[serde(default)]
    pub approval: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_label: Option<String>,
    pub granted_at: i64,
}

impl StoredLend {
    pub fn to_wire(&self) -> ConnectionLend {
        ConnectionLend {
            app: self.app.clone(),
            key: self.key.clone(),
            provider: self.provider.clone(),
            account: self.account.clone(),
            account_label: self.account_label.clone(),
            granted_at: self.granted_at,
        }
    }
}

/// Why an app cannot be granted or use a connected-account lend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppTargetError {
    /// Only apps and brains receive connected-account lends (not chats, agents, skills, or sessions).
    NotApp,
    /// Shared beyond its owner and their own agents (`!only_you`; Paul, 2026-11-01).
    Shared,
    /// Someone other than the owner wrote code to this app (`MetaKey::OthersWrote`).
    OthersWrote,
    /// Was a blessed connector that ran other code since (`MetaKey::Unmade`).
    Unmade,
}

impl AppTargetError {
    pub fn message(self) -> &'static str {
        match self {
            AppTargetError::NotApp => "connected accounts can be lent to apps and brains you own, not chats, agents, skills, or session archives",
            AppTargetError::Shared => "connected accounts can only be lent to apps that are yours alone (members only, with no other people or pending invites): unshare it first",
            AppTargetError::OthersWrote => "connected accounts cannot be lent to or used by an app whose code was written by someone else",
            AppTargetError::Unmade => "this app was a connector that runs other code now, so it cannot use a lent connected account",
        }
    }
}

/// Checks whether an app may receive or use a connected-account lend.
/// Enforced at BOTH grant time and use time (`OthersWrote` refuses both).
pub fn check_app_target(kind: FragmentKind, only_you: bool, others_wrote: bool, unmade: bool) -> Result<(), AppTargetError> {
    if !matches!(kind, FragmentKind::App | FragmentKind::Brain) {
        return Err(AppTargetError::NotApp);
    }
    // Ownership was checked by the caller. The private-app policy is
    // shared with grants to invoke another fragment.
    use crate::call_grants::{check_source, SourcePolicyError};
    check_source(true, only_you, others_wrote, unmade).map_err(|why| match why {
        SourcePolicyError::Shared => AppTargetError::Shared,
        SourcePolicyError::OthersWrote => AppTargetError::OthersWrote,
        SourcePolicyError::Unmade => AppTargetError::Unmade,
        SourcePolicyError::NoOwner => AppTargetError::NotApp,
    })
}

/// Validates grant parameters before touching storage.
pub fn validate_grant(app: &str, life: &str, key: &str, provider: &Provider, account: Option<&str>) -> Result<(), String> {
    if provider.kind != Kind::Connection {
        return Err(format!("{} is not a connected-account provider", provider.name));
    }
    if !valid_fragment_name(app) {
        return Err(format!("{app:?} is not an app's fragment name (label--suffix)"));
    }
    if life.is_empty() {
        return Err(format!("{app} has no active life"));
    }
    if !valid_secret_name(key) {
        return Err(format!("{key:?} is not a placeholder name (^[A-Z][A-Z0-9_]{{0,63}}$)"));
    }
    match (provider.several(), account) {
        (true, None) => Err(format!("{} supports multiple accounts: name the exact account id to lend", provider.name)),
        (true, Some(id)) if !valid_account_id(id) => Err(format!("{id:?} is not a valid connected account id")),
        (false, Some(_)) => Err(format!("{} connects one account here: omit account", provider.name)),
        _ => Ok(()),
    }
}

/// Inserts or replaces `(app, key)` in `existing`, enforcing per-app and
/// per-person caps and keeping the list sorted by `key`.
pub fn upsert_lend(existing: &mut Vec<StoredLend>, total_other_apps: usize, next: StoredLend) -> Result<(), String> {
    if let Some(slot) = existing.iter_mut().find(|l| l.key == next.key) {
        *slot = next;
        return Ok(());
    }
    if existing.len() >= LENDS_PER_APP_MAX {
        return Err(format!("an app can hold at most {LENDS_PER_APP_MAX} connected-account lends"));
    }
    if total_other_apps + existing.len() >= LENDS_TOTAL_MAX {
        return Err(format!("you can hold at most {LENDS_TOTAL_MAX} connected-account lends across all apps"));
    }
    existing.push(next);
    existing.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(())
}

/// Removes the lend for `(provider, key)` from one app's list. Returns true if removed.
pub fn remove_lend(existing: &mut Vec<StoredLend>, provider: &str, key: &str) -> bool {
    let before = existing.len();
    existing.retain(|l| !(l.provider == provider && l.key == key));
    existing.len() != before
}

/// Revokes all lends for `(provider, account)` in one app's list (called on account disconnect).
/// When `account` is `None`, revokes every lend for `provider`. Returns how many were removed.
pub fn revoke_account(existing: &mut Vec<StoredLend>, provider: &str, account: Option<&str>) -> usize {
    let before = existing.len();
    existing.retain(|l| {
        if l.provider != provider {
            return true;
        }
        match account {
            Some(id) => l.account.as_deref() != Some(id),
            None => false,
        }
    });
    before - existing.len()
}

/// Removes every lend bound to a fragment life that has ended (`vault::ended`).
pub fn prune_ended_life(existing: &mut Vec<StoredLend>, life: &str) -> usize {
    let before = existing.len();
    existing.retain(|l| l.life != life);
    before - existing.len()
}

/// Looks up an active lend for `(life, key)`. A replacement app with a
/// different `life` never matches.
pub fn find_for_life<'a>(existing: &'a [StoredLend], life: &str, key: &str) -> Option<&'a StoredLend> {
    existing.iter().find(|l| l.key == key && l.life == life)
}

/// Why a connected-account token cannot be placed on a fetch request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlacementError {
    /// Target host is not one of the provider's authorized hosts (or account host suffix).
    OtherHost,
    /// Target URL is not HTTPS (and not an allowed local test fake).
    Cleartext,
    /// Provider's catalog `deny` rule blocks this method + path.
    Denied,
    /// Placeholder `{{KEY}}` appears in a header or URL slot not permitted by `provider.placements`.
    DisallowedPlacement(String),
}

impl PlacementError {
    pub fn message(&self, key: &str, provider: &str) -> String {
        match self {
            PlacementError::OtherHost => format!("{key} (lent from {provider}) may not go to this request's host: a connection token goes only to its provider's authorized hosts"),
            PlacementError::Cleartext => format!("{key} (lent from {provider}) goes over https only"),
            PlacementError::Denied => format!("this request is blocked by {provider}'s access policy"),
            PlacementError::DisallowedPlacement(why) => format!("{key} (lent from {provider}) cannot be placed there: {why}"),
        }
    }
}

/// Checks that a fetch carrying `{{key}}` for `provider` targets an authorized
/// host over HTTPS (or allowed local fake), is not denied by `provider.deny`,
/// and puts `{{key}}` ONLY in a slot permitted by `provider.placements`
/// (e.g. `Authorization: Bearer {{KEY}}`, never a custom header or query param
/// unless the provider's catalog row allows it).
///
/// Returns `Ok(Some(account_host))` when the host matched `provider.account_host`
/// (so the caller must verify the host against the credential's metadata).
pub fn check_egress<'a>(
    provider: &'a Provider,
    method: &str,
    url: &Url,
    headers: &BTreeMap<String, String>,
    key: &str,
    allow_local: bool,
) -> Result<Option<&'a AccountHost>, PlacementError> {
    let host = url.host_str().unwrap_or("").trim_end_matches('.');
    let takes = provider.takes(host).ok_or(PlacementError::OtherHost)?;
    let https = url.scheme() == "https";
    let local_fake = allow_local && crate::egress::local(url);
    if !https && !local_fake {
        return Err(PlacementError::Cleartext);
    }
    if !provider.deny.is_empty() {
        let lower_headers: Vec<(String, String)> = headers.iter().map(|(k, v)| (k.to_ascii_lowercase(), v.clone())).collect();
        let Some((methods, segs)) = crate::swap::call_of(method, &lower_headers, url.path()) else {
            return Err(PlacementError::Denied);
        };
        if methods.iter().any(|m| provider.deny.iter().any(|d| d.matches(m, &segs))) {
            return Err(PlacementError::Denied);
        }
    }

    let needle = format!("{{{{{key}}}}}");

    // 1. Check URL placeholders: only allowed if provider.placements permits a Query placement
    // and every query occurrence matches that query parameter name (never in path!).
    if url_placeholders(url).iter().any(|n| n == key) {
        let allowed_queries: Vec<&str> = provider
            .placements
            .iter()
            .filter_map(|p| match p {
                Placement::Query { name } => Some(name.as_str()),
                _ => None,
            })
            .collect();
        if allowed_queries.is_empty() {
            return Err(PlacementError::DisallowedPlacement("this provider's token does not go in a URL".into()));
        }
        // Path must never contain the placeholder.
        let path_decoded = url.path().replace("%7B", "{").replace("%7b", "{").replace("%7D", "}").replace("%7d", "}");
        if path_decoded.contains(&needle) {
            return Err(PlacementError::DisallowedPlacement("this provider's token does not go in a URL path".into()));
        }
        for (qk, qv) in url.query_pairs() {
            if placeholders(&qv).contains(&key) && (!allowed_queries.contains(&qk.as_ref()) || qv.as_ref() != needle) {
                return Err(PlacementError::DisallowedPlacement(format!("query parameter {qk:?} is not allowed for this provider's token")));
            }
        }
    }

    // 2. Check every header that references `{{key}}`: must match an allowed Header placement.
    for (hk, hv) in headers {
        if !placeholders(hv).contains(&key) {
            continue;
        }
        let ok = provider.placements.iter().any(|p| match p {
            Placement::Header { name, format } => hk.eq_ignore_ascii_case(name) && hv == &format.replace("{}", &needle),
            _ => false,
        });
        if !ok {
            return Err(PlacementError::DisallowedPlacement(format!("header {hk:?} does not match the provider's credential placement")));
        }
    }

    Ok(match takes {
        Takes::Named => None,
        Takes::Account(a) => Some(a),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{AccountHost, ClientAuth};

    fn google_provider(several: bool) -> Provider {
        Provider {
            name: "google".into(),
            kind: Kind::Connection,
            hosts: vec!["www.googleapis.com".into(), "calendar.googleapis.com".into()],
            placements: vec![Placement::Header { name: "authorization".into(), format: "Bearer {}".into() }],
            env: vec![],
            price: None,
            charges: vec![],
            calls_an_hour: None,
            oauth: None,
            connection_oauth: None,
            accounts_max: several.then_some(5),
            account_host: None,
            client_auth: ClientAuth::Post,
            models: None,
            note: None,
            title: Some("Google".into()),
            scope_names: Default::default(),
            deny: vec![],
        }
    }

    fn lend(app: &str, life: &str, key: &str, provider: &str, account: Option<&str>) -> StoredLend {
        StoredLend {
            app: app.into(),
            life: life.into(),
            key: key.into(),
            provider: provider.into(),
            account: account.map(str::to_string),
            approval: "approved".into(),
            account_identifier: account.map(|a| format!("sub-{a}")),
            account_label: Some("alex@example.com".into()),
            granted_at: 1_700_000_000_000,
        }
    }

    #[test]
    fn target_policy_enforces_only_you_and_refuses_others_wrote_and_non_apps() {
        assert_eq!(check_app_target(FragmentKind::App, true, false, false), Ok(()));
        assert_eq!(check_app_target(FragmentKind::Brain, true, false, false), Ok(()));
        assert_eq!(check_app_target(FragmentKind::Chat, true, false, false), Err(AppTargetError::NotApp));
        assert_eq!(check_app_target(FragmentKind::Agent, true, false, false), Err(AppTargetError::NotApp));
        assert_eq!(check_app_target(FragmentKind::App, false, false, false), Err(AppTargetError::Shared));
        assert_eq!(check_app_target(FragmentKind::App, true, true, false), Err(AppTargetError::OthersWrote));
        assert_eq!(check_app_target(FragmentKind::App, true, false, true), Err(AppTargetError::Unmade));
    }

    #[test]
    fn grant_validation_scopes_account_to_provider_mode() {
        let multi = google_provider(true);
        let single = google_provider(false);
        assert!(validate_grant("cal--k3x9", "npub1life", "GOOGLE_TOKEN", &multi, Some("conn_123")).is_ok());
        assert!(validate_grant("cal--k3x9", "npub1life", "GOOGLE_TOKEN", &multi, None).is_err());
        assert!(validate_grant("cal--k3x9", "npub1life", "GOOGLE_TOKEN", &multi, Some("../bad")).is_err());
        assert!(validate_grant("cal--k3x9", "npub1life", "GOOGLE_TOKEN", &single, None).is_ok());
        assert!(validate_grant("cal--k3x9", "npub1life", "GOOGLE_TOKEN", &single, Some("conn_123")).is_err());
        assert!(validate_grant("bad", "npub1life", "GOOGLE_TOKEN", &single, None).is_err());
        assert!(validate_grant("cal--k3x9", "npub1life", "bad-key", &single, None).is_err());
        assert!(validate_grant("cal--k3x9", "", "GOOGLE_TOKEN", &single, None).is_err());
    }

    #[test]
    fn life_binding_revocation_disconnect_and_replacement_app_safety() {
        let mut lends = vec![];
        upsert_lend(&mut lends, 0, lend("cal--1", "npub1old", "GOOGLE_TOKEN", "google", Some("acc_1"))).unwrap();
        upsert_lend(&mut lends, 0, lend("cal--1", "npub1old", "WORK_TOKEN", "google", Some("acc_2"))).unwrap();

        // Exact life matches; replacement app with same name but new life is refused.
        assert_eq!(find_for_life(&lends, "npub1old", "GOOGLE_TOKEN").and_then(|l| l.account.as_deref()), Some("acc_1"));
        assert_eq!(find_for_life(&lends, "npub1new", "GOOGLE_TOKEN"), None);

        // Disconnecting acc_1 revokes only acc_1, keeping acc_2 intact.
        assert_eq!(revoke_account(&mut lends, "google", Some("acc_1")), 1);
        assert_eq!(find_for_life(&lends, "npub1old", "GOOGLE_TOKEN"), None);
        assert_eq!(find_for_life(&lends, "npub1old", "WORK_TOKEN").and_then(|l| l.account.as_deref()), Some("acc_2"));

        // Ending fragment life removes remaining lends for that life.
        assert_eq!(prune_ended_life(&mut lends, "npub1old"), 1);
        assert!(lends.is_empty());

        // Idempotent remove.
        assert!(!remove_lend(&mut lends, "google", "WORK_TOKEN"));
    }

    #[test]
    fn caps_are_enforced_per_app_and_total() {
        let mut lends = vec![];
        for i in 0..LENDS_PER_APP_MAX {
            upsert_lend(&mut lends, 0, lend("cal--1", "npub1a", &format!("KEY_{i}"), "google", Some("acc_1"))).unwrap();
        }
        assert!(upsert_lend(&mut lends, 0, lend("cal--1", "npub1a", "KEY_OVER", "google", Some("acc_1"))).is_err());
        // Updating an existing key still succeeds at the cap.
        assert!(upsert_lend(&mut lends, 0, lend("cal--1", "npub1a", "KEY_0", "google", Some("acc_2"))).is_ok());

        let mut single = vec![];
        assert!(upsert_lend(&mut single, LENDS_TOTAL_MAX, lend("cal--2", "npub1b", "K", "google", Some("acc_1"))).is_err());
    }

    #[test]
    fn egress_enforces_authorized_hosts_https_and_exact_placement() {
        let mut p = google_provider(true);
        let ok_url = Url::parse("https://www.googleapis.com/calendar/v3/calendars").unwrap();
        let mut hdrs = BTreeMap::new();
        hdrs.insert("Authorization".into(), "Bearer {{GOOGLE_TOKEN}}".into());
        assert_eq!(check_egress(&p, "GET", &ok_url, &hdrs, "GOOGLE_TOKEN", false), Ok(None));

        // Wrong host refused.
        let evil_url = Url::parse("https://evil.example.com/steal").unwrap();
        assert_eq!(check_egress(&p, "GET", &evil_url, &hdrs, "GOOGLE_TOKEN", false), Err(PlacementError::OtherHost));

        // Cleartext HTTP refused.
        let http_url = Url::parse("http://www.googleapis.com/calendar/v3/calendars").unwrap();
        assert_eq!(check_egress(&p, "GET", &http_url, &hdrs, "GOOGLE_TOKEN", false), Err(PlacementError::Cleartext));

        // Smuggling into custom header refused.
        let mut bad_hdrs = BTreeMap::new();
        bad_hdrs.insert("X-Leak".into(), "Bearer {{GOOGLE_TOKEN}}".into());
        assert!(matches!(check_egress(&p, "GET", &ok_url, &bad_hdrs, "GOOGLE_TOKEN", false), Err(PlacementError::DisallowedPlacement(_))));

        // Smuggling into URL query refused when provider only permits Authorization header.
        let leak_url = Url::parse("https://www.googleapis.com/calendar/v3/calendars?t={{GOOGLE_TOKEN}}").unwrap();
        assert!(matches!(check_egress(&p, "GET", &leak_url, &BTreeMap::new(), "GOOGLE_TOKEN", false), Err(PlacementError::DisallowedPlacement(_))));

        // Account host suffix returns Some(AccountHost) so caller checks metadata.
        p.account_host = Some(AccountHost { under: "my.salesforce.com".into(), metadata: "instance_url".into() });
        let sf_url = Url::parse("https://acme.my.salesforce.com/services/data").unwrap();
        assert_eq!(check_egress(&p, "GET", &sf_url, &hdrs, "GOOGLE_TOKEN", false), Ok(p.account_host.as_ref()));

        // Method-override header cannot bypass provider.deny (Council O3).
        p.deny = vec![crate::catalog::Deny::try_from("DELETE /calendar/v3/calendars".to_string()).unwrap()];
        assert_eq!(check_egress(&p, "DELETE", &ok_url, &hdrs, "GOOGLE_TOKEN", false), Err(PlacementError::Denied));
        let mut override_hdrs = hdrs.clone();
        override_hdrs.insert("X-HTTP-Method-Override".into(), "DELETE".into());
        assert_eq!(check_egress(&p, "POST", &ok_url, &override_hdrs, "GOOGLE_TOKEN", false), Err(PlacementError::Denied));
    }
}
