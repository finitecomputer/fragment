//! The Telegram connector from Settings (FIN-393; Paul, 2026-11-07: the
//! setup flow in Settings, "just try not to break telegram … for anyone who
//! has it set up. at least make it easy to reconnect by going to
//! settings"), from the computers lane (`telegram_checks`: its stub agent,
//! Telegram's fake), in Chrome, each step's screenshot at 1280 and 390 wide
//! in its scratch (`telegram-settings/`), for a person to see:
//! - `after_a_release`: a connector set up as its page did before its setup
//!   moved (its owner's secrets, `connect`, `pair`, `confirm`, its door
//!   bound), its fragment then at an older release, is the current
//!   release's at its next request and relays, and answers, as before;
//!   Settings shows it its agent's (Open, Set up); its Set up opens its
//!   setup page in the dialog, connected and paired; a token pasted again
//!   there reconnects it, its pairing and its webhook's secret kept; Open
//!   is its chat, just a chat; and where the frame can't sign in (a browser
//!   that keeps no third-party cookie, as Safari 18.5–26.1), the dialog
//!   opens that setup page in a tab.
//! - `says_so` (FIN-1294, B2), after it: its bot's token revoked, its
//!   agent's reply refused ends its run, which succeeds saying so, never
//!   held, and keeps it as its door's trouble; its triggers paused anyway
//!   (as an outage's held runs pause them), Settings says both under its
//!   agent's name, with Resume, light and dark; Resume resumes it; a
//!   connect with its token again mends its trouble, and it relays again.
//! - `from_settings`: an agent with no Telegram chat, Set up makes one,
//!   bound as its door, and its setup in the dialog, step by step: the bot
//!   its owner's Vault holds for it (moved from finite.computer, FIN-463
//!   F11) offered and lent to it, the Vault keeping it (FIN-615, PR 12),
//!   connected, the pairing's link and code shown at once, its code (sent
//!   from a phone) answered, then No, then its link answered, the account
//!   that answered it confirmed, done; its row then Open; its owner's
//!   message from Telegram reaches the agent.
//! - `none_offered_on_a_box`: on a self-hosted stack, Settings shows no
//!   messenger the deployment doesn't allow or can't run (FIN-1289).
//! - `set_up_offered`: the chat lane's Claude Code agent, its row and its
//!   Set up alone (`chat::claude_install`): a door is any runtime's, and a
//!   relayed record is its owner's message before the bridge picks the
//!   agent's runtime (images/bridge/src/engine.rs `record`), so the rest of
//!   `from_settings` runs once, for the stub agent (FIN-452).
//!
//! The setup page's calls are its own but for where Telegram is: the fake's
//! address in place of api.telegram.org (its secrets' host, `connect`'s
//! `api`), set in its frame's `fetch` before Connect (`to_fake`).

use std::path::Path;
use std::time::Duration;

use anyhow::Result;
use fragment_fakes::telegram::{Telegram, BOT_USERNAME};
use fragment_nip98::Keys;
use serde_json::{json, Value};

use super::computers::agent_replies;
use super::jobs::records;
use crate::api::{Api, Call, Reply};
use crate::browser::{Browser, Page};
use crate::Suite;

/// Its owner's Telegram account, as the fake's updates name it.
const PAUL: i64 = 424_242;
/// The setup page's frame, as its URL names it.
const SETUP: &str = "setup.html";
const WAIT: Duration = Duration::from_secs(30);
/// The setup page's token step, and its offer of a bot its owner's Vault holds.
const TOKEN_LINE: &str = "Make a bot with @BotFather, then paste its token.";
const VAULT_LINE: &str = "Your bot is ready to connect.";

/// Who and what the checks are of.
pub(super) struct Connector<'a> {
    pub owner: &'a Keys,
    pub owner_id: &'a str,
    pub agent: &'a str,
    pub identity: &'a str,
    pub tg: &'a Telegram,
    pub token: &'a str,
    pub wake: Duration,
}

/// Telegram's delivery of `update` to `name`'s inbox, its webhook's secret in its header.
fn deliver(api: &Api, name: &str, update: Value, secret: &str) -> Result<Reply> {
    let url = format!("{}/api/f/{name}/inbox", api.base);
    api.call(Call { method: "POST", url, body: Some(update.to_string().into_bytes()), content_type: Some("application/json"), extra: vec![("x-telegram-bot-api-secret-token", secret.to_string())], ..Call::default() })
}

/// The run a delivery started, once it ends.
fn ran(api: &Api, c: &Connector<'_>, name: &str, r: &Reply) -> Value {
    super::jobs::settle(api, c.owner, name, r.body["runs"][0].as_i64().unwrap_or(0), &["succeeded", "held"], c.wake)
}

/// A message from its owner's account through `name`'s inbox: published
/// there as theirs to the agent, through its door, and the agent's reply,
/// with its words, sent back to Telegram.
fn relays(s: &Suite, api: &Api, c: &Connector<'_>, name: &str, update: i64, text: &str, secret: &str) -> Result<Value> {
    let run = ran(api, c, name, &deliver(api, name, Telegram::message(update, PAUL, "Paul", text), secret)?);
    let record = records(api, c.owner, name, "chat").into_iter().find(|r| r["body"]["text"] == text).unwrap_or_default();
    let sent = s.eventually(c.wake, || c.tg.sent().iter().any(|m| m["chat_id"] == PAUL && m["text"].as_str().is_some_and(|t| t.contains(text))));
    let answered = agent_replies(&records(api, c.owner, name, "chat"), c.identity).iter().any(|r| r["body"]["text"].as_str().is_some_and(|t| t.contains(text)));
    let ok = run["output"]["relayed"] == true && record["body"]["relayed"] == json!({ "via": "telegram", "for": c.owner_id, "agent": c.agent }) && sent && answered;
    Ok(json!({ "ok": ok, "run": run, "record": record, "sent": sent, "answered": answered }))
}

/// The connector's state, as its owner's call reads it.
fn state(api: &Api, c: &Connector<'_>, name: &str) -> Value {
    api.op(c.owner, name, "state", "state", json!({})).map(|r| r.body["result"].clone()).unwrap_or_default()
}

/// `expr` in the setup page's frame, its own world (Null while it is not there).
fn framed(b: &mut Browser, expr: &str) -> Value {
    b.eval_in_isolated_frame(SETUP, expr).unwrap_or(Value::Null)
}

/// What the setup page says now: its line and its buttons.
const SAID: &str = "({ line: document.querySelector('#setup > p')?.textContent ?? null, buttons: [...document.querySelectorAll('#setup button, #setup .setup-row a')].map((x) => x.textContent), tags: document.querySelectorAll('#setup .setup-tag').length })";

/// The setup page in its frame says `line`, its tags above it.
fn until_line(s: &Suite, b: &mut Browser, line: &str) -> bool {
    s.eventually(WAIT, || {
        let said = framed(b, SAID);
        said["line"] == line && said["tags"] == 2
    })
}

/// Its button (or link) `text` pressed, in its frame.
fn press(b: &mut Browser, text: &str) -> bool {
    framed(b, &format!("(() => {{ const x = [...document.querySelectorAll('#setup button')].find((x) => x.textContent === {text:?}); if (!x) return false; x.click(); return true; }})()")) == true
}

/// The setup page's `fetch`, in its frame's own world, sending to Telegram's
/// fake (`url`) where it would send to api.telegram.org.
fn to_fake(b: &mut Browser, url: &str) -> bool {
    let patch = format!(
        r#"(() => {{
          if (window.__toFake) return true;
          const send = window.fetch.bind(window);
          const body = (init, f) => {{ const b = JSON.parse(init.body); f(b); return {{ ...init, body: JSON.stringify(b) }}; }};
          window.fetch = (u, init) => {{
            const at = String(u);
            if (init?.body && /\/__secrets\//.test(at)) init = body(init, (b) => {{ b.hosts = ["127.0.0.1"]; }});
            if (init?.body && /\/__op\/connect$/.test(at)) init = body(init, (b) => {{ b.input.api = {url:?}; }});
            return send(u, init);
          }};
          window.__toFake = true;
          return true;
        }})()"#
    );
    b.eval_in_isolated_frame(SETUP, &patch).is_ok_and(|v| v == true)
}

/// The bot's token pasted and Connect pressed, in its frame.
fn paste(b: &mut Browser, token: &str) -> bool {
    framed(b, &format!("(() => {{ const i = document.querySelector('#setup input[type=password]'); if (!i) return false; i.value = {token:?}; i.dispatchEvent(new Event('input')); return true; }})()")) == true && press(b, "Connect")
}

/// The page as it is, at 1280 wide and at a phone's 390 (`NN-<name>.png`),
/// `focus` (a selector) in view at each.
pub(super) fn shoot(b: &mut Browser, page: &Page, dir: &Path, name: &str, focus: Option<&str>) -> Result<()> {
    let center = |b: &mut Browser| {
        if let Some(sel) = focus {
            let _ = b.eval(page, &format!("(document.querySelector({sel:?})?.scrollIntoView({{ block: 'center' }}), true)"));
        }
    };
    center(b);
    std::thread::sleep(Duration::from_millis(400));
    let _ = b.screenshot(page, &dir.join(format!("1280-{name}.png")));
    b.viewport(page, 390, 844, true)?;
    std::thread::sleep(Duration::from_millis(500));
    center(b);
    std::thread::sleep(Duration::from_millis(300));
    let _ = b.screenshot(page, &dir.join(format!("390-{name}.png")));
    b.viewport(page, 1280, 900, false)?;
    std::thread::sleep(Duration::from_millis(300));
    center(b);
    Ok(())
}

/// Settings' Telegram row of `agent`: whether its section and nav link
/// show, its tags and its buttons; null while it is not drawn.
fn row(agent: &str) -> String {
    format!(
        "(() => {{ const s = document.getElementById('settings-telegram'); const go = s?.querySelector('[data-telegram-for={agent:?}]'); const line = go?.closest('.settings-line'); if (!s || s.hidden || !line || line.hidden) return null; return {{ buttons: [...line.querySelectorAll('button')].map((x) => x.textContent), open: line.querySelector('[data-telegram-open]')?.dataset.telegramOpen ?? null, tags: [...s.querySelectorAll('.connector-tag')].map((t) => t.textContent), nav: !document.querySelector('.settings-nav-link[data-section=\"settings-telegram\"]')?.hidden }}; }})()"
    )
}

/// The shell's Settings, signed in as the connector's owner, its Telegram
/// section in view once `agent`'s row is `want` (its buttons).
fn settings(s: &Suite, b: &mut Browser, api: &Api, agent: &str, want: &[&str]) -> Result<(Page, Value)> {
    let page = b.open(&format!("{}/settings", api.base))?;
    b.viewport(&page, 1280, 900, false)?;
    let mut seen = Value::Null;
    s.eventually(WAIT, || {
        seen = b.eval(&page, &row(agent)).unwrap_or(Value::Null);
        seen["buttons"] == json!(want)
    });
    let _ = b.eval(&page, "(document.getElementById('settings-telegram')?.scrollIntoView({ block: 'center' }), true)");
    Ok((page, seen))
}

/// Its Set up pressed: the dialog open, its frame its setup page.
fn set_up(s: &Suite, b: &mut Browser, page: &Page, agent: &str) -> Result<Value> {
    b.eval(page, &format!("(document.querySelector('#settings-telegram [data-telegram-for={agent:?}]')?.click(), true)"))?;
    let mut seen = Value::Null;
    s.eventually(WAIT, || {
        seen = b
            .eval(page, "(() => { const d = document.querySelector('dialog.connector-setup[open]'); return d && { title: d.querySelector('h2')?.textContent, agent: d.querySelector('.connector-setup-agent')?.textContent, fragment: d.querySelector('iframe')?.dataset.fragment ?? null, done: [...d.querySelectorAll('.rename-actions button')].map((x) => x.textContent) }; })()")
            .unwrap_or(Value::Null);
        !seen.is_null()
    });
    Ok(seen)
}

/// The checks of a connector set up as its page did before its setup moved
/// to Settings (`name`, bound as `c.agent`'s door, `hook` its webhook's
/// secret): see the module's.
pub(super) fn after_a_release(s: &mut Suite, api: &Api, c: &Connector<'_>, name: &str, hook: &str) -> Result<()> {
    // the platform deployed a release since: its next request installs it
    let stale = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "blessed-stale" })))?;
    anyhow::ensure!(stale.status == 200 && stale.body["stale"] == true, "at an older release: {stale}");
    let relayed = relays(s, api, c, name, 50, "after a release", hook)?;
    let session = api.sign_in(&Api::email_of(c.owner))?;
    let site = format!("fragment_site={}", super::signin::site_cookie(api, &session, name)?);
    let setup = api.page(name, SETUP, Some(&site))?;
    let release = fragment_templates::blessed::release("telegram").unwrap_or("");
    let bound = api.signed(c.owner, "GET", &format!("/api/f/{name}/door"), None)?;
    s.ok(
        "a Telegram connector set up as its page did before (its secrets, connect, pair, confirm, its door bound), a release later, serves that release's setup page, and its owner's message from Telegram reaches its agent through its door, the reply going back",
        relayed["ok"] == true && setup.status == 200 && setup.header("etag").starts_with(&format!("\"b-{release}")) && bound.body["bound"] == json!({ "door": "telegram", "agent": c.agent }),
        json!({ "relayed": relayed, "setup": setup.status, "etag": setup.header("etag"), "release": release, "bound": bound.body }),
    );

    let Some(mut b) = s.browser()? else {
        s.ok("Chrome is installed for Settings' Telegram (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let shots = s.dir("telegram-settings");
    b.set_cookie(&format!("{}/", api.base), "fragment_session", &session)?;
    let (page, seen) = settings(s, &mut b, api, c.agent, &["Open", "Set up"])?;
    s.ok(
        "Settings shows it its agent's Telegram, a word each for what it is, with Open and Set up",
        seen == json!({ "buttons": ["Open", "Set up"], "open": name, "tags": ["Experimental", "Less secure"], "nav": true }),
        &seen,
    );
    shoot(&mut b, &page, &shots, "a1-settings-connected", Some("#settings-telegram"))?;
    let dialog = set_up(s, &mut b, &page, c.agent)?;
    let connected = format!("Connected as @{BOT_USERNAME}, paired with Paul.");
    let shown = until_line(s, &mut b, &connected);
    let said = framed(&mut b, SAID);
    s.ok(
        "its Set up opens its setup page in Settings' dialog, titled, its agent named: connected and paired, with New token and Unpair",
        dialog["title"] == "Telegram" && dialog["fragment"] == name && dialog["done"] == json!(["Done"]) && dialog["agent"].as_str().is_some_and(|a| !a.is_empty()) && shown && said["buttons"] == json!(["New token", "Unpair"]),
        json!({ "dialog": dialog, "said": said }),
    );
    shoot(&mut b, &page, &shots, "a2-dialog-connected", None)?;

    // reconnecting: the token pasted again (the bot stopped, say)
    let before = state(api, c, name);
    let asks = press(&mut b, "New token") && until_line(s, &mut b, TOKEN_LINE);
    shoot(&mut b, &page, &shots, "a3-reconnect-token", None)?;
    let pasted = to_fake(&mut b, &c.tg.url) && paste(&mut b, c.token);
    let back = until_line(s, &mut b, &connected);
    let after = state(api, c, name);
    let inbox = format!("{}/api/f/{name}/inbox", api.base);
    s.ok(
        "a token pasted there again reconnects it: Telegram's answer comes, its account stays paired, and its webhook is set again with the same secret",
        asks && pasted && back && after["answered"].as_array().is_some_and(|a| a.len() == before["answered"].as_array().map_or(0, Vec::len) + 1 && a.last().and_then(Value::as_str).is_some_and(|x| x.len() == 32)) && after["paired"]["name"] == "Paul" && c.tg.webhook() == Some((inbox.clone(), hook.to_string())),
        json!({ "before": before, "after": after, "webhook": c.tg.webhook() }),
    );
    shoot(&mut b, &page, &shots, "a4-reconnected", None)?;
    let relayed = relays(s, api, c, name, 51, "after reconnecting", hook)?;
    s.ok("reconnected, its owner's message from Telegram still reaches its agent, and the reply goes back", relayed["ok"] == true, &relayed);

    // Done, and Open: its chat, just a chat
    b.eval(&page, "([...document.querySelectorAll('dialog.connector-setup .rename-actions button')].find((x) => x.textContent === 'Done')?.click(), true)")?;
    let closed = b.until(&page, "!document.querySelector('dialog.connector-setup')", WAIT);
    b.eval(&page, &format!("(document.querySelector('#settings-telegram [data-telegram-open={name:?}]')?.click(), true)"))?;
    let site_url = api.site_url(name, "");
    let mut chat = Value::Null;
    s.eventually(WAIT, || {
        chat = b
            .eval_in_isolated_frame(&site_url, "({ ready: document.getElementById('say')?.dataset.ready === '1', setup: !!document.querySelector('.telegram, .setup, .setup-tag, input[type=password]') })")
            .unwrap_or(Value::Null);
        chat["ready"] == true
    });
    let at = b.eval(&page, "location.pathname")?;
    s.ok("Done closes it; Open is its chat, just a chat, no setup in it", closed && chat == json!({ "ready": true, "setup": false }) && at != "/settings", json!({ "chat": chat, "at": at }));
    shoot(&mut b, &page, &shots, "a5-chat", None)?;
    b.close(page)?;

    // where its frame can't sign in (Safari 18.5–26.1 keeps no cookie from
    // it, partitioned or not), its page is refused and says so to the shell
    // (auth.rs `refused`: frames.rs proves a browser that drops it gets
    // that): the dialog says it can't sign in there, and opens that same
    // setup page in a tab
    let (page, _) = settings(s, &mut b, api, c.agent, &["Open", "Set up"])?;
    set_up(s, &mut b, &page, c.agent)?;
    let shown = until_line(s, &mut b, &connected);
    let refused = b.eval_in_isolated_frame(SETUP, &format!("(parent.postMessage({{ fragment: 'signin-blocked', name: {name:?}, why: 'refused' }}, {:?}), true)", api.base)).unwrap_or_default();
    let note = "(() => { const n = document.querySelector('dialog.connector-setup .frame-note'); const a = n?.querySelector('a.allow'); return n && a ? { text: n.innerText.split('\\n')[0], href: a.getAttribute('href'), target: a.target, frame: getComputedStyle(document.querySelector('dialog.connector-setup iframe')).display } : null; })()";
    let mut said = Value::Null;
    s.eventually(WAIT, || {
        said = b.eval(&page, note).unwrap_or(Value::Null);
        !said.is_null()
    });
    s.ok(
        "where its frame can't sign in (its page refused, as Safari 18.5–26.1 leaves it), the dialog says so in its place, and opens its setup page in a tab",
        shown && refused == true && said == json!({ "text": "Telegram can't sign in here", "href": format!("/auth/fragment?name={name}&return=%2Fsetup.html"), "target": "_blank", "frame": "none" }),
        json!({ "refused": refused, "said": said }),
    );
    shoot(&mut b, &page, &shots, "a6-dialog-cannot-sign-in", None)?;
    b.close(page)?;
    says_so(s, api, c, name, hook, &mut b, &shots)
}

/// What Settings says under `agent`'s Telegram row: its door's health.
fn health(agent: &str) -> String {
    format!("(() => {{ const line = document.querySelector('#settings-telegram [data-telegram-for={agent:?}]')?.closest('.settings-line'); return line ? [...line.querySelectorAll('.connector-health')].map((x) => x.textContent) : null; }})()")
}

/// A door that stops working says so: see the module's.
fn says_so(s: &mut Suite, api: &Api, c: &Connector<'_>, name: &str, hook: &str, b: &mut Browser, shots: &Path) -> Result<()> {
    const REFUSED: &str = "Telegram refused your bot's token: set it up again.";
    const PAUSED: &str = "Paused: nothing is relayed until you resume it.";
    let token = |value: &str| api.signed(c.owner, "PUT", &format!("/api/f/{name}/secrets/TELEGRAM_BOT_TOKEN"), Some(&json!({ "value": value, "hosts": ["127.0.0.1"] })));
    let mirrors = || api.signed(c.owner, "GET", &format!("/api/f/{name}/runs?op=mirror&limit=50"), None).map(|r| r.body.clone()).unwrap_or_default();
    let held = |runs: &Value| runs["counts"]["held"].as_u64().unwrap_or(0);
    let listed = mirrors();
    let (before, since) = (held(&listed), listed["runs"][0]["id"].as_i64().unwrap_or(0));
    // BotFather's new token, say: the fake refuses any but its bot's (401)
    anyhow::ensure!(token("7001000:revoked-in-botfather")?.status == 200, "its token replaced");
    let text = "after its token was revoked";
    let run = ran(api, c, name, &deliver(api, name, Telegram::message(190, PAUL, "Paul", text), hook)?);
    let mut refused = Value::Null;
    s.eventually(c.wake, || {
        refused = super::jobs::first_after(api, c.owner, name, "mirror", since, |r| r["output"]["refused"] == REFUSED);
        !refused.is_null()
    });
    let after = mirrors();
    let trouble = state(api, c, name)["refused"].clone();
    s.ok(
        "its bot's token revoked, its agent's reply that Telegram refuses (401) ends its run, which succeeds saying so, never held (five held would pause its triggers), and keeps it as its door's trouble",
        run["output"]["relayed"] == true && refused["status"] == "succeeded" && refused["output"] == json!({ "sent": 0, "why": "refused", "refused": REFUSED }) && held(&after) == before && trouble == REFUSED,
        json!({ "intake": run, "mirror": refused, "held": [before, held(&after)], "refused": trouble }),
    );

    // its triggers paused anyway, as five held runs of an outage pause them
    let paused = api.signed(c.owner, "POST", &format!("/api/f/{name}/pause"), Some(&json!({ "op": "intake", "paused": true })))?;
    anyhow::ensure!(paused.status == 200, "intake paused: {paused}");
    let (page, seen) = settings(s, b, api, c.agent, &["Resume", "Open", "Set up"])?;
    let said = b.eval(&page, &health(c.agent))?;
    s.ok(
        "Settings says its door's trouble and its pause under its agent's name, in plain words, with Resume",
        seen["buttons"] == json!(["Resume", "Open", "Set up"]) && said == json!([REFUSED, PAUSED]),
        json!({ "row": seen, "said": said }),
    );
    shoot(b, &page, shots, "a7-door-says-so", Some("#settings-telegram"))?;
    b.color_scheme(&page, "dark")?;
    std::thread::sleep(Duration::from_millis(500));
    shoot(b, &page, shots, "a8-door-says-so-dark", Some("#settings-telegram"))?;
    b.color_scheme(&page, "light")?;

    // Resume: its triggers start runs again, its trouble still said
    b.eval(&page, &format!("(document.querySelector('#settings-telegram [data-telegram-resume={name:?}]')?.click(), true)"))?;
    let mut now = Value::Null;
    let resumed = s.eventually(WAIT, || {
        now = json!({ "row": b.eval(&page, &row(c.agent)).unwrap_or_default()["buttons"], "said": b.eval(&page, &health(c.agent)).unwrap_or_default() });
        now == json!({ "row": ["Open", "Set up"], "said": [REFUSED] })
    });
    let triggers = api.signed(c.owner, "GET", &format!("/api/f/{name}/triggers"), None)?;
    s.ok("its Resume resumes it: nothing of its paused, its trouble still said", resumed && triggers.body["paused"] == json!([]), json!({ "now": now, "paused": triggers.body["paused"] }));
    shoot(b, &page, shots, "a9-resumed", Some("#settings-telegram"))?;
    b.close(page)?;

    // its token again, and a connect: its trouble mended, relaying again
    anyhow::ensure!(token(c.token)?.status == 200, "its token put back");
    let r = api.op(c.owner, name, "connect", "connect-after-revoke", json!({ "platform": api.base, "api": c.tg.url }))?;
    let mended = s.eventually(c.wake, || state(api, c, name)["refused"].is_null());
    let (page, seen) = settings(s, b, api, c.agent, &["Open", "Set up"])?;
    let said = b.eval(&page, &health(c.agent))?;
    b.close(page)?;
    let relayed = relays(s, api, c, name, 191, "after its token was put right", hook)?;
    s.ok(
        "a connect with its token again mends its door's trouble: Settings says nothing more of it, and its owner's message from Telegram reaches its agent, the reply going back",
        r.status == 200 && mended && seen["buttons"] == json!(["Open", "Set up"]) && said == json!([]) && relayed["ok"] == true,
        json!({ "connect": r.body, "row": seen, "said": said, "relayed": relayed }),
    );
    Ok(())
}

/// An agent of `owner`'s with no Telegram chat, in Settings signed in as
/// them: its row is Set up alone, and its Set up makes one Telegram chat,
/// bound as its door, and opens its setup page in the dialog, asking for the
/// bot's token. `who` names the agent in the first check; `shots`, where
/// each step's screenshots go (none: none taken). Answers the page and the
/// chat Set up made.
#[allow(clippy::too_many_arguments)]
fn first_set_up(s: &mut Suite, b: &mut Browser, api: &Api, owner: &Keys, agent: &str, who: &str, shots: Option<&Path>, asks: &str) -> Result<(Page, String)> {
    let session = api.sign_in(&Api::email_of(owner))?;
    b.set_cookie(&format!("{}/", api.base), "fragment_session", &session)?;
    let (page, seen) = settings(s, b, api, agent, &["Set up"])?;
    // no Telegram chat of its at all (the lane's earlier one deleted), so
    // the sidebar shows what Set up makes, and only that
    let telegrams = || -> usize {
        api.signed(owner, "GET", "/api/fragments", None).ok().and_then(|r| r.body["fragments"].as_array().map(|l| l.iter().filter(|f| f["title"] == "Telegram").count())).unwrap_or(usize::MAX)
    };
    let none = telegrams();
    s.ok(&format!("{who} with no Telegram chat has Set up alone in Settings"), seen["buttons"] == json!(["Set up"]) && seen["open"].is_null() && none == 0, json!({ "row": seen, "telegram_chats": none }));
    if let Some(shots) = shots {
        shoot(b, &page, shots, "b1-settings-new", Some("#settings-telegram"))?;
    }

    // Set up: a connector made, bound as its door, its setup in the dialog
    let dialog = set_up(s, b, &page, agent)?;
    let name = dialog["fragment"].as_str().unwrap_or("").to_string();
    let asks = until_line(s, b, asks);
    let bound = api.signed(owner, "GET", &format!("/api/f/{name}/door"), None)?;
    let listed = api.signed(owner, "GET", "/api/fragments", None)?.body["fragments"].as_array().and_then(|l| l.iter().find(|f| f["name"] == name.as_str()).cloned()).unwrap_or_default();
    let one = telegrams();
    s.ok(
        "its Set up makes one Telegram chat, bound as its agent's door, and opens its setup page in the dialog, asking for the bot",
        !name.is_empty() && asks && bound.body["bound"] == json!({ "door": "telegram", "agent": agent }) && listed["title"] == "Telegram" && listed["kind"] == "chat" && one == 1,
        json!({ "dialog": dialog, "bound": bound.body, "listed": listed, "telegram_chats": one }),
    );
    if let Some(shots) = shots {
        shoot(b, &page, shots, "b2-token", None)?;
    }
    Ok((page, name))
}

/// A Claude Code agent's Telegram, from Settings (FIN-393; Paul, 2026-11-07:
/// "Telegram row for claude yes"): its row is shown (agent-runtimes.js
/// `doors`), Set up alone, and its Set up works (`first_set_up`). The rest
/// of the setup, and its owner's message from Telegram reaching the agent,
/// is the same for every runtime: `from_settings`, for the stub agent.
pub(super) fn set_up_offered(s: &mut Suite, api: &Api, owner: &Keys, agent: &str) -> Result<()> {
    if s.on_celld() {
        // Settings offers what the deployment allows and runs (FIN-1289),
        // which on a self-hosted stack is no Telegram (`none_offered_on_a_box`)
        s.skip("a Claude Code agent's Telegram set up from Settings (its chat made, bound as its door, its setup page asking for the bot)", "a self-hosted stack does not allow Telegram, whose webhook needs inbound internet: Settings doesn't offer it, and its door is refused (docs/self-host.md)");
        return Ok(());
    }
    let Some(mut b) = s.browser()? else {
        s.ok("Chrome is installed for Settings' Telegram (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let (page, _) = first_set_up(s, &mut b, api, owner, agent, "a Claude Code agent", None, TOKEN_LINE)?;
    b.close(page)?;
    Ok(())
}

/// On a self-hosted stack (celld), Settings offers only the messengers the
/// deployment allows and runs (FIN-1289). A box that names none in its
/// config allows SimpleX (and Slack with a public inbox, which this stack
/// has not), and a box runs no doors, so SimpleX can't run either: its
/// owner's own view names no messenger, and Settings draws no SimpleX,
/// Telegram or Slack section for their agent, nor a nav link or Set up,
/// though the agent's runtime takes doors. A run that runs doors (with the
/// simplex-door section) offers SimpleX, and Telegram and Slack still not.
/// Its screenshot goes in `telegram-settings/`.
pub(super) fn none_offered_on_a_box(s: &mut Suite, api: &Api, owner: &Keys, agent: &str) -> Result<()> {
    let Some(mut b) = s.browser()? else {
        s.ok("Chrome is installed for Settings' messengers (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let shots = s.dir("telegram-settings");
    let session = api.sign_in(&Api::email_of(owner))?;
    let me = super::shell::shell(api, &session, "GET", "/api/identities/me", None, &[])?;
    b.set_cookie(&format!("{}/", api.base), "fragment_session", &session)?;
    let page = b.open(&format!("{}/settings", api.base))?;
    b.viewport(&page, 1280, 900, false)?;
    // Settings drawn whole: its messengers' sections there (drawn once their
    // doors are read), and the agent's card in Agents (its computer read)
    let card = serde_json::to_string(&format!(".agent-setting[data-agent={}]", serde_json::to_string(agent)?))?;
    let drawn = b.until(&page, &format!("['settings-simplex', 'settings-telegram', 'settings-slack'].every((id) => document.getElementById(id)) && !!document.querySelector({card})"), WAIT);
    std::thread::sleep(Duration::from_millis(1500));
    let seen = b.eval(
        &page,
        "Object.fromEntries(['simplex', 'telegram', 'slack'].map((m) => { const s = document.getElementById(`settings-${m}`); const nav = document.querySelector(`.settings-nav-link[data-section=\"settings-${m}\"]`); return [m, { shown: !!s && !s.hidden, nav: !!nav && !nav.hidden, setUp: !!s?.querySelector(`[data-${m}-for]`) }]; }))",
    )?;
    let none = json!({ "shown": false, "nav": false, "setUp": false });
    let doors = s.runs_doors();
    let (offered, simplex) = if doors { (json!(["simplex"]), json!({ "shown": true, "nav": true, "setUp": true })) } else { (json!([]), none.clone()) };
    s.ok(
        if doors {
            "a self-hosted stack's Settings offers only the messengers it allows and runs (FIN-1289): its owner's view names SimpleX alone (no Telegram or Slack in its policy), and Settings shows SimpleX's Set up for their agent, and no Telegram or Slack section or nav link"
        } else {
            "a self-hosted stack's Settings offers no messenger it can't run (FIN-1289): its owner's view names none (no Telegram or Slack in its policy, and no doors to run SimpleX), and Settings shows no SimpleX, Telegram or Slack section, nav link or Set up for their agent"
        },
        me.status == 200 && me.body["messengers"] == offered && drawn && seen == json!({ "simplex": simplex, "telegram": none, "slack": none }),
        json!({ "messengers": me.body.get("messengers"), "doors": doors, "drawn": drawn, "seen": seen }),
    );
    shoot(&mut b, &page, &shots, "c1-box-settings", None)?;
    b.color_scheme(&page, "dark")?;
    shoot(&mut b, &page, &shots, "c1-box-settings-dark", None)?;
    b.color_scheme(&page, "light")?;
    b.close(page)?;
    Ok(())
}

/// The checks of an agent with no Telegram chat, set up from Settings: see
/// the module's. Its screenshots go in `dir`, in the run's scratch.
pub(super) fn from_settings(s: &mut Suite, api: &Api, c: &Connector<'_>, dir: &str) -> Result<()> {
    let Some(mut b) = s.browser()? else {
        s.ok("Chrome is installed for Settings' Telegram (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let shots = s.scratch.join(dir);
    std::fs::create_dir_all(&shots)?;
    // its bot moved to its owner's Vault from finite.computer (FIN-463 F11),
    // bound to this agent toward api.telegram.org; and another agent's,
    // which is not this agent's to offer
    let vault = |name: &str, agent: &str| api.signed(c.owner, "PUT", &format!("/api/vault/{name}"), Some(&json!({ "value": c.token, "hosts": ["api.telegram.org"], "agents": [agent] })));
    let (moved, others) = (vault("telegram-moved", c.agent)?, vault("telegram-other", "other--x7k2")?);
    anyhow::ensure!(moved.status == 200 && others.status == 200, "its owner's Vault holds a bot: {moved} {others}");
    let (page, name) = first_set_up(s, &mut b, api, c.owner, c.agent, "an agent", Some(&shots), VAULT_LINE)?;
    let src = b.eval(&page, "document.querySelector('dialog.connector-setup iframe')?.src ?? ''")?;
    let said = framed(&mut b, SAID);
    s.ok(
        "with a bot in its owner's Vault for this agent, its setup offers that bot first (that one, not another agent's), or another",
        said["buttons"] == json!(["Use it", "Use another bot"]) && src.as_str().is_some_and(|u| u.contains("vault%3Dtelegram-moved")),
        json!({ "said": said, "src": src }),
    );
    b.color_scheme(&page, "dark")?;
    shoot(&mut b, &page, &shots, "b2-vault-dark", None)?;
    b.color_scheme(&page, "light")?;

    // Use it, its lend's answer lost: Settings lent it (the page may not
    // write a Vault: docs/secrets.md), and its answer reaches the page as a
    // failure. The token stays in the Vault, bound to this chat as its
    // TELEGRAM_BOT_TOKEN, the chat holds no token of its own, and the page
    // knows only that it failed
    let lose = r#"(() => { const lose = (e) => { if (e.data?.fragment !== "vault-lend" || !e.data.ok) return; e.stopImmediatePropagation(); removeEventListener("message", lose, true); dispatchEvent(new MessageEvent("message", { data: { ...e.data, ok: false, error: "Failed to fetch" }, origin: e.origin, source: e.source })); }; addEventListener("message", lose, true); return true; })()"#;
    let lost = to_fake(&mut b, &c.tg.url) && framed(&mut b, lose) == true && press(&mut b, "Use it");
    let failed = until_line(s, &mut b, "Failed to fetch");
    let vault_now = || -> Value { api.signed(c.owner, "GET", "/api/vault", None).map(|r| r.body["secrets"].clone()).unwrap_or_default() };
    let names_of = |v: &Value| -> Vec<String> { v.as_array().map(|l| l.iter().filter_map(|v| v["name"].as_str().map(str::to_string)).collect()).unwrap_or_default() };
    let lent_to = |v: &Value| v.as_array().and_then(|l| l.iter().find(|s| s["name"] == "telegram-moved")).map(|s| s["apps"].clone()).unwrap_or_default();
    let bound = json!([{ "app": name, "key": "TELEGRAM_BOT_TOKEN" }]);
    let held = vault_now();
    let kept = api.signed(c.owner, "GET", &format!("/api/f/{name}/secrets"), None)?;
    s.ok(
        "a Use it whose lend's answer is lost says it failed, and still offers that bot: the token stays in the Vault, lent to this chat as its TELEGRAM_BOT_TOKEN, none of the chat's own, not connected",
        lost && failed
            && framed(&mut b, SAID)["buttons"] == json!(["Use it", "Use another bot"])
            && names_of(&held) == ["telegram-moved", "telegram-other"]
            && lent_to(&held) == bound
            && !kept.text.contains("TELEGRAM_BOT_TOKEN")
            && state(api, c, &name)["bot"].is_null()
            && state(api, c, &name)["held"] == true,
        json!({ "said": framed(&mut b, SAID), "vault": held, "secrets": kept.body, "state": state(api, c, &name) }),
    );
    // Settings lent it toward the Vault's own host (api.telegram.org),
    // which no fetch of the page's goes through, so `to_fake` cannot point
    // it at the fake Telegram as it does the page's own secrets: its owner
    // sets it again here with no value, toward the fake's host and for this
    // chat alone (an agent's computer would catch the fake's address)
    let pointed = api.signed(c.owner, "PUT", "/api/vault/telegram-moved", Some(&json!({ "hosts": ["127.0.0.1"], "agents": [], "apps": bound })))?;
    anyhow::ensure!(pointed.status == 200, "the lent token pointed at the fake Telegram: {pointed}");
    // closed and opened again: Settings names no Vault secret now, and the
    // chat's own word offers that bot; Use it goes on from the token kept
    b.eval(&page, "([...document.querySelectorAll('dialog.connector-setup .rename-actions button')].find((x) => x.textContent === 'Done')?.click(), true)")?;
    b.until(&page, "!document.querySelector('dialog.connector-setup')", WAIT);
    set_up(s, &mut b, &page, c.agent)?;
    let again = until_line(s, &mut b, VAULT_LINE);
    let src = b.eval(&page, "document.querySelector('dialog.connector-setup iframe')?.src ?? ''")?;
    shoot(&mut b, &page, &shots, "b2-vault-again", None)?;
    s.ok("opened again, it offers that bot from the chat's own word (no Vault secret named)", again && src.as_str().is_some_and(|u| !u.contains("vault")), &src);
    let used = to_fake(&mut b, &c.tg.url) && press(&mut b, "Use it");
    let connected = until_line(s, &mut b, &format!("Connected as @{BOT_USERNAME}."));
    let said = framed(&mut b, SAID);
    let inbox = format!("{}/api/f/{name}/inbox", api.base);
    let webhook = c.tg.webhook();
    let secret = webhook.as_ref().filter(|(url, _)| *url == inbox).map(|(_, secret)| secret.clone()).unwrap_or_default();
    let left = vault_now();
    let kept = api.signed(c.owner, "GET", &format!("/api/f/{name}/secrets"), None)?;
    s.ok(
        "Use it then connects the bot lent to this chat (in the Vault still, none of the chat's own): its webhook is this chat's inbox, with a secret of the page's making",
        used && connected && said["buttons"] == json!(["Pair your Telegram", "New token"]) && secret.len() == 64 && names_of(&left) == ["telegram-moved", "telegram-other"] && lent_to(&left) == bound && !kept.text.contains("TELEGRAM_BOT_TOKEN") && kept.text.contains("TELEGRAM_WEBHOOK_SECRET"),
        json!({ "said": said, "webhook": webhook, "vault": left, "secrets": kept.body }),
    );
    shoot(&mut b, &page, &shots, "b3-connected", None)?;

    // pairing (FIN-1286): both ways to answer it at once, its link for a
    // phone and its code for a computer
    let pairing_line = format!("Open @{BOT_USERNAME} in Telegram, or send it this code:");
    let link_of = |b: &mut Browser| framed(b, "document.querySelector('#setup .setup-row a')?.href ?? ''").as_str().unwrap_or("").to_string();
    let linked = press(&mut b, "Pair your Telegram") && until_line(s, &mut b, &pairing_line);
    let link = link_of(&mut b);
    let shown = framed(&mut b, "document.querySelector('#setup .setup-row .setup-code')?.textContent ?? ''").as_str().unwrap_or("").to_string();
    let code = state(api, c, &name)["pairing"]["code"].as_str().unwrap_or("").to_string();
    s.ok(
        "Pair shows both ways to answer it: its link, which opens the bot in Telegram, and its six-digit code, in two groups of three",
        linked && link.starts_with(&format!("https://t.me/{BOT_USERNAME}?start=")) && code.len() == 6 && shown == format!("{} {}", code.get(..3).unwrap_or(""), code.get(3..).unwrap_or("")),
        json!({ "link": link, "shown": shown, "said": framed(&mut b, SAID) }),
    );
    shoot(&mut b, &page, &shots, "b4-pair-link", None)?;
    b.color_scheme(&page, "dark")?;
    shoot(&mut b, &page, &shots, "b4-pair-link-dark", None)?;
    b.color_scheme(&page, "light")?;

    // on a computer, its Telegram on its owner's phone: a mistyped code is
    // told so there, then its code, typed as the page shows it, is answered
    // here with the same question; No leaves nothing paired
    let wrong = if code == "000000" { "111111" } else { "000000" };
    let missed = ran(api, c, &name, &deliver(api, &name, Telegram::message(57, PAUL, "Paul", wrong), &secret)?);
    let told_wrong = c.tg.sent().iter().any(|m| m["chat_id"] == PAUL && m["text"] == "That code didn't match. Check it on the page where you started, and send it again.");
    let coded = ran(api, c, &name, &deliver(api, &name, Telegram::message(58, PAUL, "Paul", &shown), &secret)?);
    let asked = until_line(s, &mut b, "Is Paul your Telegram?");
    s.ok(
        "a mistyped code is told so in Telegram; the account that sends its code is shown there for its owner to confirm",
        missed["output"]["why"] == "wrong" && told_wrong && coded["output"]["proposed"] == true && asked && framed(&mut b, SAID)["buttons"] == json!(["Yes, it's me", "No"]),
        json!({ "missed": missed, "coded": coded, "sent": c.tg.sent() }),
    );
    shoot(&mut b, &page, &shots, "b5-code-confirm", None)?;
    let refused = press(&mut b, "No") && until_line(s, &mut b, &format!("Connected as @{BOT_USERNAME}."));
    let after = state(api, c, &name);
    s.ok(
        "No leaves nothing paired, and Pair your Telegram is offered again",
        refused && after["paired"].is_null() && after["pairing"].is_null() && framed(&mut b, SAID)["buttons"] == json!(["Pair your Telegram", "New token"]),
        json!({ "state": after, "said": framed(&mut b, SAID) }),
    );

    // on a phone: its link, answered with Start, confirmed
    let linked = press(&mut b, "Pair your Telegram") && until_line(s, &mut b, &pairing_line);
    let link = link_of(&mut b);
    s.ok("Pair again makes a new link", linked && link.starts_with(&format!("https://t.me/{BOT_USERNAME}?start=")), &link);
    let nonce = link.rsplit("start=").next().unwrap_or("").to_string();
    let answered = ran(api, c, &name, &deliver(api, &name, Telegram::message(60, PAUL, "Paul", &format!("/start {nonce}")), &secret)?);
    let asked = until_line(s, &mut b, "Is Paul your Telegram?");
    s.ok("the account that answers its link is shown there for its owner to confirm", answered["output"]["proposed"] == true && asked && framed(&mut b, SAID)["buttons"] == json!(["Yes, it's me", "No"]), &answered);
    shoot(&mut b, &page, &shots, "b5-confirm", None)?;
    let done = press(&mut b, "Yes, it's me") && until_line(s, &mut b, &format!("Connected as @{BOT_USERNAME}, paired with Paul."));
    s.ok("confirmed, it says the bot and the account, with New token and Unpair", done && framed(&mut b, SAID)["buttons"] == json!(["New token", "Unpair"]) && state(api, c, &name)["paired"]["name"] == "Paul", framed(&mut b, SAID));
    shoot(&mut b, &page, &shots, "b6-done", None)?;
    // and in dark, as the shell is
    b.color_scheme(&page, "dark")?;
    shoot(&mut b, &page, &shots, "b6-done-dark", None)?;
    b.color_scheme(&page, "light")?;

    // Done: its row Open and Set up; and its owner's word from Telegram reaches the agent
    b.eval(&page, "([...document.querySelectorAll('dialog.connector-setup .rename-actions button')].find((x) => x.textContent === 'Done')?.click(), true)")?;
    let mut seen = Value::Null;
    let opens = s.eventually(WAIT, || {
        seen = b.eval(&page, &row(c.agent)).unwrap_or(Value::Null);
        seen["buttons"] == json!(["Open", "Set up"]) && seen["open"] == name.as_str()
    });
    let closed = b.until(&page, "!document.querySelector('dialog.connector-setup')", WAIT);
    s.ok("Done closes it, and its agent's row is Open and Set up", opens && closed, &seen);
    shoot(&mut b, &page, &shots, "b7-settings-done", Some("#settings-telegram"))?;
    let relayed = relays(s, api, c, &name, 61, "set up from settings", &secret)?;
    s.ok("its owner's message from Telegram reaches its agent through the chat Settings made, and the reply goes back", relayed["ok"] == true, &relayed);
    b.close(page)?;
    Ok(())
}
