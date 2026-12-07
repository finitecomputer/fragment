//! Guide-capture stand-in (interim, dev only, FRAGMENT_DEV_GUIDE_PROVIDERS):
//! fictional data for tutorial captures; replace with FIN-1137 scenario
//! deploys.
//!
//! The one place `cargo xtask dev` starts the guide fakes
//! (`fragment_fakes::guide`, `Telegram::start_guide`, `Slack::start_guide`,
//! the OpenRouter fake) and writes their setup-page patch scripts and
//! `guide-fakes.json` under `target/devstack/`. Nothing here runs unless the
//! environment sets `FRAGMENT_DEV_GUIDE_PROVIDERS=1` exactly (`enabled`);
//! `dev` is the only caller, `e2e` and `deploy` never are. The debt ledger's
//! "Guide-capture stand-ins" entry says when to delete this file.

use anyhow::{Context, Result};
use fragment_devstack as devstack;

/// Whether the flag's value turns the guide on: exactly `1`, nothing else.
pub(crate) fn enabled(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|v| v == "1")
}

/// Set to `1`, `cargo xtask dev` also offers Google and Linear (the repo's
/// own rows, `deploy/providers/google.jsonc` and `linear.jsonc`, so their
/// names, scope chips and buttons are the real ones) for tutorial
/// screenshots and evals. A flag, not the default: every swapped request a
/// computer makes, to any host, then goes to the fakes below in place of its
/// host (`FRAGMENT_SWAP_UPSTREAM`), where dev's `.test` hosts go nowhere.
pub(crate) const DEV_GUIDE_PROVIDERS: &str = "FRAGMENT_DEV_GUIDE_PROVIDERS";
/// The guide's connections, as their files are named.
pub(crate) const DEV_GUIDE_ROWS: [&str; 2] = ["google", "linear"];

/// The guide's providers: each row as the repo's file has it, but for its
/// `connection_oauth`, the WorkOS fake's (its consent answers at once, as
/// the stand-in's does, and grants what the row asks for: the real scopes),
/// and the internet behind them, all fictional: a person's Calendar, Gmail,
/// Drive and contacts (`fragment_fakes::google_calendar`, `google_workspace`)
/// and a Garden Club's Linear (`fragment_fakes::linear`). Neither is
/// connected until a person connects it.
pub(crate) struct DevGuide {
    pub(crate) upstream: fragment_fakes::upstream::Upstream,
    oauth: serde_json::Value,
    /// Its own sign-in (PKCE) for OpenRouter, its keys and models.
    pub(crate) openrouter: fragment_fakes::openrouter::OpenRouter,
    /// A fictional bot (@CloverGardenBot) and a fictional workspace (Garden
    /// Club), for the channel setup pages' token checks.
    pub(crate) telegram: fragment_fakes::telegram::Telegram,
    pub(crate) slack: fragment_fakes::slack::Slack,
}

impl DevGuide {
    pub(crate) fn start(workos: &fragment_fakes::workos::WorkOs) -> Result<DevGuide> {
        let guide = DevGuide::fakes(workos.connection_oauth())?;
        guide.write_patches()?;
        Ok(guide)
    }

    fn fakes(oauth: serde_json::Value) -> Result<DevGuide> {
        use fragment_fakes::{guide::{google_calendar::GoogleCalendar, google_workspace, linear::Linear}, openrouter::OpenRouter, slack::Slack, telegram::Telegram, upstream::Upstream};
        let route = |host: &str, prefix: &str, handler| (host.to_string(), prefix.to_string(), handler);
        let openrouter = OpenRouter::start().context("start the OpenRouter fake")?;
        let upstream = Upstream::start_with_routes(vec![
            route("www.googleapis.com", "/discovery/", google_workspace::discovery(None)),
            route("gmail.googleapis.com", "/$discovery/", google_workspace::discovery(Some("gmail"))),
            route("people.googleapis.com", "/$discovery/", google_workspace::discovery(Some("people"))),
            route("www.googleapis.com", "/calendar/v3/", GoogleCalendar::new().handler()),
            route("www.googleapis.com", "/oauth2/", google_workspace::account_and_drive()),
            route("www.googleapis.com", "/drive/", google_workspace::account_and_drive()),
            route("gmail.googleapis.com", "", google_workspace::Gmail::new().handler()),
            route("people.googleapis.com", "", google_workspace::people()),
            route("api.linear.app", "/graphql", Linear::new().handler()),
            // a computer's own-model calls (its key never leaves the platform)
            route("openrouter.ai", "", openrouter.handler()),
        ])
        .context("start the guide providers' upstream")?;
        let telegram = Telegram::start_guide("Clover Garden", "CloverGardenBot").context("start the Telegram fake")?;
        let slack = Slack::start_guide("Garden Club", "clover").context("start the Slack fake")?;
        Ok(DevGuide { upstream, oauth, openrouter, telegram, slack })
    }

    /// Where a channel's setup page is told to look for Telegram or Slack
    /// (the cell has no seam for it: a job fetches `api.telegram.org` and
    /// `slack.com` itself, and a connect names its own `api`): the e2e's
    /// own patch (`to_fake`, crates/e2e/src/lanes/telegram_settings.rs),
    /// for a capture to run in the setup page before Connect. Files in
    /// target/devstack, the fakes' addresses in them.
    fn write_patches(&self) -> Result<()> {
        let dir = devstack::repo_root().join("target/devstack");
        for (name, url) in [("telegram", &self.telegram.url), ("slack", &self.slack.url)] {
            let patch = guide_setup_patch(name, url);
            std::fs::write(dir.join(format!("guide-{name}-patch.js")), patch).with_context(|| format!("write the {name} patch"))?;
        }
        let said = serde_json::json!({ "telegram": self.telegram.url, "slack": self.slack.url, "openrouter": self.openrouter.url, "upstream": self.upstream.url });
        std::fs::write(dir.join("guide-fakes.json"), said.to_string()).context("write guide-fakes.json")?;
        Ok(())
    }

    /// OpenRouter's row as production names it (deploy/e2e.jsonc's is the
    /// same: its host, placement, models offered), its sign-in at the fake.
    fn openrouter_row(&self) -> Result<serde_json::Value> {
        let path = devstack::repo_root().join("deploy/e2e.jsonc");
        let text = std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        let config: serde_json::Value = serde_json::from_str(&devstack::strip_comments(&text)).with_context(|| format!("parse {}", path.display()))?;
        let mut row = config["providers"].as_array().and_then(|rows| rows.iter().find(|r| r["name"] == "openrouter")).cloned().context("deploy/e2e.jsonc names an openrouter row")?;
        row["oauth"] = self.openrouter.oauth();
        Ok(row)
    }

    /// `dev_providers`' catalog with the guide's rows added.
    pub(crate) fn providers(&self, dev: String) -> Result<String> {
        let mut rows: Vec<serde_json::Value> = serde_json::from_str(&dev).context("dev's providers")?;
        for name in DEV_GUIDE_ROWS {
            let path = devstack::repo_root().join(devstack::rows::DIR).join(format!("{name}.jsonc"));
            let text = std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
            let mut row: serde_json::Value = serde_json::from_str(&devstack::strip_comments(&text)).with_context(|| format!("parse {}", path.display()))?;
            // the fake's consent asks for the row's own scopes (its `access`), and its client's id and secret
            let access = row["connection_oauth"]["access"].clone();
            row["connection_oauth"] = self.oauth.clone();
            row["connection_oauth"]["access"] = access;
            rows.push(row);
        }
        rows.push(self.openrouter_row()?);
        Ok(serde_json::Value::Array(rows).to_string())
    }
}

/// The script a capture runs in a channel's setup page before Connect, so
/// its secrets' host and its connect's `api` are the fake's at `url`
/// (`DevGuide::write_patches`).
fn guide_setup_patch(name: &str, url: &str) -> String {
    format!(
        r#"// {name}'s fake at {url}: run in the setup page before Connect (FRAGMENT_DEV_GUIDE_PROVIDERS)
(() => {{
  if (window.__toFake) return true;
  const send = window.fetch.bind(window);
  const edit = (init, f) => {{ const b = JSON.parse(init.body); f(b); return {{ ...init, body: JSON.stringify(b) }}; }};
  window.fetch = (u, init) => {{
    const at = String(u);
    if (init?.body && /\/__secrets\//.test(at)) init = edit(init, (b) => {{ b.hosts = ["127.0.0.1"]; }});
    if (init?.body && /\/__op\/connect$/.test(at)) init = edit(init, (b) => {{ b.input.api = {url:?}; }});
    return send(u, init);
  }};
  window.__toFake = true;
  return true;
}})()
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only `1` turns the guide on: unset, empty, `0`, `true` do not.
    #[test]
    fn only_one_turns_the_guide_on() {
        use std::ffi::OsStr;
        assert!(enabled(Some(OsStr::new("1"))));
        for v in [None, Some(OsStr::new("")), Some(OsStr::new("0")), Some(OsStr::new("true")), Some(OsStr::new("11"))] {
            assert!(!enabled(v), "{v:?}");
        }
    }


    /// The guide's Google and Linear are the repo's own rows, with the WorkOS
    /// fake's consent and their real scopes, in a catalog a deployment takes.
    #[test]
    fn guide_rows_are_the_repos_with_the_fakes_consent() {
        let oauth = serde_json::json!({ "authorize": "http://127.0.0.1:8794/test-oauth/authorize", "exchange": "http://127.0.0.1:8794/test-oauth/token", "client_id": "mock-connection-client", "access": { "read": { "scopes": ["mail.read", "openid"] } }, "revoke": "http://127.0.0.1:8794/test-oauth/revoke" });
        let guide = DevGuide::fakes(oauth.clone()).expect("the guide's fakes");
        let rows: Vec<fragment_core::catalog::Provider> = serde_json::from_str(&guide.providers(crate::dev_providers(Some(oauth))).expect("providers")).expect("rows");
        let catalog = fragment_core::catalog::Catalog::of(rows).expect("dev's catalog with the guide");
        for name in DEV_GUIDE_ROWS {
            let row = catalog.get(name).unwrap_or_else(|| panic!("{name}"));
            let oauth = row.connection_oauth.as_ref().expect("connectable");
            assert!(oauth.exchange.starts_with("http://127.0.0.1:8794/") && oauth.client_id == "mock-connection-client", "{name}");
            assert!(!row.scope_names.is_empty(), "{name}: the real chips");
        }
        assert!(catalog.get(crate::DEV_CONNECTION).is_some());
        // OpenRouter, as production's own row, signing in at its fake
        let router = catalog.get("openrouter").expect("openrouter");
        assert!(router.kind == fragment_core::catalog::Kind::Own && router.oauth.as_ref().is_some_and(|o| o.authorize.starts_with(&guide.openrouter.url)) && router.models.is_some(), "{router:?}");
    }

    /// The setup page's patch names the fake and the two calls it edits.
    #[test]
    fn the_guide_setup_patch_names_the_fake() {
        let patch = guide_setup_patch("telegram", "http://127.0.0.1:41234");
        assert!(patch.contains(r#"b.input.api = "http://127.0.0.1:41234";"#) && patch.contains(r#"/\/__secrets\//"#) && patch.contains(r#"b.hosts = ["127.0.0.1"]"#), "{patch}");
    }
}
