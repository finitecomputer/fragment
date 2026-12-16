//! The Schedules page (cell/shell/schedules-page.js; Paul, 2026-11-10):
//! every scheduled job across the person's own fragments, read-only. A
//! person of its own, so no other section's fragments are in their list.

use anyhow::{Context, Result};
use serde_json::json;

use super::jobs::{jobs_fragment, settle, started};
use crate::api::Api;
use crate::Suite;

/// An agent fragment, titled, with its routines' channel (templates/agent).
const AGENT_JSON: &[u8] = br#"{ "kind": "agent", "meta": { "title": "Maple" }, "channels": { "tasks": { "read": "editor", "post": "editor" } } }"#;

/// A custom read-only Calendar Source v1 fragment (no write ops) demonstrating
/// that any agent-built app implementing the contract overlays into Schedules.
const CUSTOM_CAL_MANIFEST: &[u8] = br#"{
  "calendar": { "version": 1 },
  "meta": { "title": "Milestones" },
  "operations": {
    "calendars": { "kind": "query", "role": "viewer", "input": { "type": "object", "additionalProperties": false } },
    "events": {
      "kind": "query",
      "role": "viewer",
      "input": { "type": "object", "required": ["from", "to"], "additionalProperties": false, "properties": { "from": { "type": "integer" }, "to": { "type": "integer" } } }
    }
  }
}"#;

const CUSTOM_CAL_APP: &[u8] = br##"import { DurableObject } from "cloudflare:workers";
export class App extends DurableObject {
  calendars() {
    return { calendars: [{ id: "ship", name: "Ship dates", color: "#a88bea", shown: true, writable: false }] };
  }
  events({ from, to }) {
    const day = Math.floor(Date.now() / 86400000) * 86400000;
    const ev = { id: "m1", calendar: "ship", title: "v1.4 Launch", start: day, end: day + 86400000, allDay: true, location: "Production" };
    return { events: ev.end > from && ev.start < to ? [ev] : [] };
  }
}
"##;

/// Valid: an agent's routine and an app's cron trigger are both listed,
/// the soonest first, each named (the routine by its text, the cron by its
/// job), with its schedule in words, its next run, and its fragment by its
/// title; a row opens its fragment. Replay: paused, the routine says so and
/// comes last, read again as the page opens again. Restart: a reload at
/// `/schedules` stays there. Screenshots at 1280 and 390, light and dark.
pub fn schedules_ui(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("schedules-ui", &[crate::Need::Fakes, crate::Need::Chrome]) {
        return Ok(());
    }
    let Some(mut b) = s.browser()? else {
        s.ok("Chrome is installed for the Schedules lane (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let wait = std::time::Duration::from_secs(30);
    let shots = s.dir("schedules-ui");
    let home = s.dir("schedules-ui-home");
    s.login(api, &home);
    let keys = s.cli_keys(&home).context("the CLI logged in")?;

    // an agent's routines (one next new year, one daily morning brief) + an app's daily & 5-min crons
    let agent = s.named(api, &keys, "maple")?;
    let made = s.create(api, &keys, &agent)?;
    s.commit(&made, &[("fragment.json", Some(AGENT_JSON))]);
    s.deploy(&made);
    let routine = json!({ "kind": "routine", "text": "Water the plants\nand the beans", "chat": "none" });
    let r = api.signed(&keys, "POST", &format!("/api/f/{agent}/schedules"), Some(&json!({ "cron": "0 0 1 1 *", "channel": "tasks", "record": routine })))?;
    let id = r.body["schedule"]["id"].as_i64().with_context(|| format!("the routine scheduled: {r}"))?;
    let brief = json!({ "kind": "routine", "text": "Morning brief", "chat": "none" });
    api.signed(&keys, "POST", &format!("/api/f/{agent}/schedules"), Some(&json!({ "cron": "30 14 * * *", "channel": "tasks", "record": brief })))?;
    // an app's daily cron trigger + a 5-min repeating cron (both declared in fixtures/jobs.json)
    let (app, _) = jobs_fragment(s, api, &keys, "garden", |m| {
        m["meta"] = json!({ "title": "Garden log" });
        m["triggers"] = json!([
            { "cron": "0 9 * * *", "run": "tick" },
            { "cron": "*/5 * * * *", "run": "ping" }
        ]);
    })?;

    // FIN-1100: a native `calendar` template fragment (writable) + a custom read-only Calendar Source v1 fragment
    let native_cal = s.named(api, &keys, "personalcal")?;
    let cal_res = api.create_with(&keys, json!({ "name": native_cal, "template": "calendar", "visibility": "members", "title": "My Calendar" }))?;
    s.ok("native calendar template creates cleanly as members-only", cal_res.status == 200, &cal_res);
    let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    let day_ms = (now_ms / 86_400_000) * 86_400_000;
    let add_ev = api.signed(
        &keys,
        "POST",
        &format!("/api/f/{native_cal}/ops/add"),
        Some(&json!({
            "id": "e2e-seed-1",
            "input": {
                "calendar": "personal",
                "title": "Design review",
                "start": day_ms + 18 * 3_600_000,
                "end": day_ms + 19 * 3_600_000,
                "location": "Studio"
            }
        })),
    )?;
    s.ok("native calendar accepts an event via Calendar Source v1 add op", add_ev.status == 200 && add_ev.body["result"]["event"]["title"] == "Design review", &add_ev);

    let custom_cal = s.named(api, &keys, "milestones")?;
    let custom_made = s.create(api, &keys, &custom_cal)?;
    s.commit(&custom_made, &[("fragment.json", Some(CUSTOM_CAL_MANIFEST)), ("app.mjs", Some(CUSTOM_CAL_APP))]);
    s.deploy(&custom_made);

    let email = crate::cli_email(&fragment_core::npub::encode(keys.pubkey_hex()))?;
    let session = api.sign_in(&email)?;

    // FIN-1102 & FIN-1103: connect both the owner's Google and Microsoft 365 accounts
    s.workos.connect(&email, crate::SWAP_CONNECTION, true);
    s.workos.grant(&email, crate::SWAP_CONNECTION, &["https://www.googleapis.com/auth/calendar", "openid"]);
    s.workos.connect(&email, crate::MICROSOFT_CONNECTION, true);
    s.workos.grant(&email, crate::MICROSOFT_CONNECTION, &["https://graph.microsoft.com/Calendars.ReadWrite", "openid"]);
    // FIN-1104: a live `caldav-calendar` connector fragment backed by a local fake CalDAV server and Vault-lent CALDAV_BASIC
    let caldav_srv = fragment_fakes::caldav::CalDav::start()?;
    let caldav = s.named(api, &keys, "caldavcal")?;
    let caldav_res = api.create_with(&keys, json!({ "name": caldav, "template": "caldav-calendar", "visibility": "members", "title": "CalDAV Calendar" }))?;
    let caldav_cfg = api.signed(
        &keys,
        "POST",
        &format!("/api/f/{caldav}/ops/configure"),
        Some(&json!({
            "id": "caldav-cfg-1",
            "input": { "calendarHomeUrl": caldav_srv.url("/dav/"), "authScheme": "basic" }
        })),
    )?;
    let caldav_lend = api.signed(
        &keys,
        "PUT",
        "/api/vault/caldav-basic",
        Some(&json!({
            "value": fragment_fakes::caldav::DEFAULT_BASIC_SECRET,
            "hosts": ["127.0.0.1"],
            "agents": [],
            "apps": [{ "app": caldav, "key": "CALDAV_BASIC" }]
        })),
    )?;
    s.ok(
        "caldav-calendar connector creates private, configures its CalDAV URL, and accepts a Vault-lent CALDAV_BASIC secret",
        caldav_res.status == 200 && caldav_cfg.status == 200 && caldav_lend.status == 200,
        format!("{caldav_res}; {caldav_cfg}; {caldav_lend}"),
    );
    b.set_cookie(&format!("{}/", api.base), "fragment_session", &session)?;
    let page = b.open(&format!("{}/settings", api.base))?;
    b.viewport(&page, 1280, 900, false)?;
    b.until(&page, "!document.getElementById('layout').hidden && !!document.getElementById('schedules-link')?.offsetParent", wait);
    let order = b.eval(&page, "[...document.querySelectorAll('#history-link, #apps-link, #schedules-link, #settings')].map((e) => e.id)")?;
    s.ok("the sidebar's Schedules is below Apps and above Settings", order == json!(["history-link", "apps-link", "schedules-link", "settings"]), &order);
    b.click(&page, "#schedules-link")?;
    // Start with the person's existing connection. Only the Allow press
    // creates a private fragment and grants it use of that account.
    anyhow::ensure!(b.until(&page, "!!document.querySelector('.schedules-rail-add')", wait), "missing Add calendar");
    b.click(&page, ".schedules-rail-add")?;
    anyhow::ensure!(b.until(&page, "!!document.querySelector('.calendar-setup [data-provider=google]')", wait), "missing Google setup");
    b.click(&page, ".calendar-setup [data-provider=google]")?;
    let find_provider_secret = |v: &serde_json::Value, provider: &str| {
        v["secrets"]
            .as_array()
            .and_then(|arr| arr.iter().find(|sec| sec["connection"]["provider"] == provider))
            .cloned()
    };
    let before_google = api.signed(&keys, "GET", "/api/vault", None)?;
    s.ok("choosing Google calendar alone never grants access", find_provider_secret(&before_google.body, "google").is_none(), &before_google);
    b.click(&page, ".calendar-setup button.primary")?;
    let google_approved = b.until(&page, "!document.querySelector('.calendar-setup[open]') || !!document.querySelector('.calendar-setup .form-error')?.textContent", wait);
    let google_lent = api.signed(&keys, "GET", "/api/vault", None)?;
    let google_secret = find_provider_secret(&google_lent.body, "google");
    s.ok(
        "Google setup grants the private connector the selected account",
        google_approved
            && google_secret.as_ref().is_some_and(|sec| {
                sec["apps"].as_array().is_some_and(|a| a.len() == 1 && a[0]["key"] == "GOOGLE_TOKEN")
            }),
        b.eval(&page, "document.querySelector('.calendar-setup .form-error')?.textContent || 'closed'")?,
    );
    let gcal_vault = google_secret
        .as_ref()
        .and_then(|sec| sec["name"].as_str())
        .context("Google calendar Vault entry missing")?
        .to_string();
    let gcal = google_secret
        .as_ref()
        .and_then(|sec| sec["apps"][0]["app"].as_str())
        .context("Google calendar was not connected")?
        .to_string();

    anyhow::ensure!(b.until(&page, "!!document.querySelector('.schedules-rail-add')", wait), "missing Add calendar");
    b.click(&page, ".schedules-rail-add")?;
    anyhow::ensure!(b.until(&page, "!!document.querySelector('.calendar-setup [data-provider=microsoft]')", wait), "missing Outlook setup");
    b.click(&page, ".calendar-setup [data-provider=microsoft]")?;
    let before = api.signed(&keys, "GET", "/api/vault", None)?;
    s.ok("choosing a calendar provider alone never grants access", find_provider_secret(&before.body, "microsoft").is_none(), &before);
    let setup_shots = std::env::var_os("FRAGMENT_FIN1103_SHOTS").or_else(|| std::env::var_os("FRAGMENT_FIN1102_SHOTS")).map(std::path::PathBuf::from).unwrap_or_else(|| s.dir("calendar-setup"));
    std::fs::create_dir_all(&setup_shots)?;
    for (width, height, mobile) in [(390, 844, true), (1280, 900, false)] {
        b.viewport(&page, width, height, mobile)?;
        for scheme in ["dark", "light"] {
            b.color_scheme(&page, scheme)?;
            b.eval(&page, "new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))")?;
            let fits = b.eval(&page, "(() => { const d = document.querySelector('.calendar-setup'); return d.open && d.scrollWidth <= d.clientWidth && !!d.querySelector('button.primary') && !d.querySelector('input'); })()")?;
            s.ok("calendar consent fits and needs no technical key", fits == json!(true), &fits);
            b.screenshot(&page, &setup_shots.join(format!("microsoft-{width}-{scheme}.png")))?;
        }
    }
    b.click(&page, ".calendar-setup button.primary")?;
    let approved = b.until(&page, "!document.querySelector('.calendar-setup[open]') || !!document.querySelector('.calendar-setup .form-error')?.textContent", wait);
    let lent = api.signed(&keys, "GET", "/api/vault", None)?;
    let ms_secret = find_provider_secret(&lent.body, "microsoft");
    s.ok(
        "Outlook setup grants the private connector the selected account",
        approved
            && ms_secret.as_ref().is_some_and(|sec| {
                sec["apps"].as_array().is_some_and(|a| a.len() == 1 && a[0]["key"] == "MICROSOFT_TOKEN")
            }),
        b.eval(&page, "document.querySelector('.calendar-setup .form-error')?.textContent || 'closed'")?,
    );
    let ms_vault = ms_secret
        .as_ref()
        .and_then(|sec| sec["name"].as_str())
        .context("Outlook calendar Vault entry missing")?
        .to_string();
    let ms_conn = ms_secret
        .as_ref()
        .map(|sec| sec["connection"].clone())
        .context("Outlook calendar connection ref missing")?;
    let outlook = ms_secret
        .as_ref()
        .and_then(|sec| sec["apps"][0]["app"].as_str())
        .context("Outlook calendar was not connected")?
        .to_string();

    // Calendar tab opens by default: Repeating Band holds `ping` (*/5), timed grid holds native, Google, Outlook, & CalDAV live Calendar events
    let cal_ready = b.until(
        &page,
        "location.pathname === '/schedules' && !document.getElementById('schedules-page').hidden && !document.querySelector('.schedules-cal-pane').hidden && document.querySelectorAll('.schedules-repeat-bar').length === 1 && [...document.querySelectorAll('.schedules-ev-block')].some((el) => el.textContent.includes('Design review')) && [...document.querySelectorAll('.schedules-ev-block')].some((el) => el.textContent.includes('Google Sync Review')) && [...document.querySelectorAll('.schedules-ev-block')].some((el) => el.textContent.includes('Outlook Executive Review')) && [...document.querySelectorAll('.schedules-ev-block')].some((el) => el.textContent.includes('CalDAV Dentist')) && [...document.querySelectorAll('.schedules-allday-bar')].some((el) => el.textContent.includes('v1.4 Launch')) && [...document.querySelectorAll('.schedules-allday-bar')].some((el) => el.textContent.includes('Google Offsite')) && [...document.querySelectorAll('.schedules-allday-bar')].some((el) => el.textContent.includes('Outlook Summit')) && [...document.querySelectorAll('.schedules-allday-bar')].some((el) => el.textContent.includes('CalDAV Retreat'))",
        wait,
    );
    s.ok(
        "Schedules opens on Calendar with Repeating Band, native, custom read-only, live Google, Outlook, and CalDAV events",
        cal_ready,
        b.eval(&page, "({ bars: document.querySelectorAll('.schedules-repeat-bar').length, evs: [...document.querySelectorAll('.schedules-ev-block')].map((e) => e.textContent), allDay: [...document.querySelectorAll('.schedules-allday-bar')].map((e) => e.textContent) })")?,
    );
    let rail_has_all = b.eval(
        &page,
        "(() => { const t = document.querySelector('.schedules-rail')?.textContent || ''; return t.includes('Personal') && t.includes('Ship dates') && t.includes('Work') && t.includes('Holidays') && t.includes('Outlook Calendar') && t.includes('Company Holidays') && t.includes('CalDAV Personal') && t.includes('CalDAV Holidays') && t.includes('Read-only'); })()",
    )?;
    s.ok("Schedules rail shows native, custom read-only, live Google, Outlook, and CalDAV sources", rail_has_all == json!(true), b.eval(&page, "document.querySelector('.schedules-rail')?.textContent")?);
    // Daily pins are looked for in next week, all of it ahead: a week starts
    // Monday and its past shows only runs that happened, so late on a Sunday
    // this week holds none (and this lane records no runs).
    b.click(&page, "#schedules-page button[aria-label='Next']")?;
    let daily_pins = b.until(&page, "document.querySelectorAll('.schedules-pin').length >= 14", wait);
    s.ok(
        "a week ahead holds each daily schedule on every day's grid",
        daily_pins,
        b.eval(&page, "({ range: document.querySelector('.schedules-range')?.textContent, pins: [...document.querySelectorAll('.schedules-pin')].map((p) => p.textContent) })")?,
    );
    // The hour grid shows its earliest item, chosen again as runs and events
    // land after the first draw and when the week changes, until the person
    // scrolls (FIN-1099 polish).
    let earliest_js = "(() => { const sc = document.querySelector('.schedules-grid-scroll'); if (!sc) return null; const r = sc.getBoundingClientRect(); const items = [...sc.querySelectorAll('.schedules-pin, .schedules-ev-block')].map((e) => e.getBoundingClientRect().top); if (!items.length) return null; const top = Math.min(...items); return { top: Math.round(top - r.top), height: sc.clientHeight, scrollTop: sc.scrollTop, shown: top >= r.top - 1 && top < r.bottom }; })()";
    let earliest_shown = b.until(&page, &format!("{earliest_js}?.shown === true"), wait);
    s.ok("the hour grid shows its earliest item in view, not above the fold", earliest_shown, b.eval(&page, earliest_js)?);
    b.click(&page, "#schedules-page .schedules-today")?;
    b.until(&page, "!!document.querySelector('.schedules-day-head.today')", wait);
    // Capture real Calendar screenshots at 1280 and 390, light and dark
    let extra_shots = std::env::var("FRAGMENT_FIN1104_SHOTS")
        .or_else(|_| std::env::var("FRAGMENT_FIN1103_SHOTS"))
        .or_else(|_| std::env::var("FRAGMENT_FIN1102_SHOTS"))
        .ok()
        .map(std::path::PathBuf::from);
    if let Some(dir) = &extra_shots {
        std::fs::create_dir_all(dir)?;
    }
    for (scheme, name) in [("light", "calendar-1280-light.png"), ("dark", "calendar-1280-dark.png")] {
        b.color_scheme(&page, scheme)?;
        let _ = b.eval(&page, "new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))");
        let p = shots.join(name);
        b.screenshot(&page, &p)?;
        if let Some(dir) = &extra_shots {
            std::fs::copy(&p, dir.join(name))?;
        }
    }
    b.viewport(&page, 390, 844, true)?;
    let cal_fits = b.until(&page, "document.documentElement.scrollWidth <= innerWidth", wait);
    for (scheme, name) in [("light", "calendar-390-light.png"), ("dark", "calendar-390-dark.png")] {
        b.color_scheme(&page, scheme)?;
        let _ = b.eval(&page, "new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))");
        let p = shots.join(name);
        b.screenshot(&page, &p)?;
        if let Some(dir) = &extra_shots {
            std::fs::copy(&p, dir.join(name))?;
        }
    }
    s.ok("Calendar fits cleanly at 390px phone width", cal_fits, b.eval(&page, "({ sw: document.documentElement.scrollWidth, iw: innerWidth })")?);

    // What a phone opens on (UI/UX council evidence): a fresh visit at 390 is
    // the Day view, one whole column, titles whole.
    b.eval(&page, "(localStorage.removeItem('finite.schedules.view.v1'), true)")?;
    b.reload(&page)?;
    let mut day_ready = b.until(
        &page,
        "location.pathname === '/schedules' && document.querySelector('.schedules-view-btn[data-view=day]')?.getAttribute('aria-pressed') === 'true' && document.querySelectorAll('.schedules-day-col').length === 1",
        wait,
    );
    // the seeded events sit on the UTC day, a local day ahead late in the
    // evening west of Greenwich: step to the first day that has them
    let has_events = "document.querySelectorAll('.schedules-ev-block').length >= 1";
    let mut stepped = 0;
    while day_ready && stepped < 3 && !b.until(&page, has_events, std::time::Duration::from_secs(if stepped == 0 { 15 } else { 10 })) {
        b.eval(&page, "(document.querySelector('.schedules-icon-btn[aria-label=Next]').click(), true)")?;
        stepped += 1;
    }
    day_ready = day_ready && b.until(&page, has_events, wait);
    let day_seen = b.eval(&page, "({ cols: document.querySelectorAll('.schedules-day-col').length, sw: document.documentElement.scrollWidth, iw: innerWidth, blocks: [...document.querySelectorAll('.schedules-ev-block')].map((e) => ({ title: e.querySelector('.schedules-ev-title')?.textContent, width: Math.round(e.getBoundingClientRect().width) })) })")?;
    shoot(&mut b, &page, &shots, &extra_shots, ["calendar-390-day-light.png", "calendar-390-day-dark.png"])?;
    s.ok(
        "a phone's fresh visit opens the Day view: one column that fits, each event wide enough to read (not a week's 45px sliver)",
        day_ready && day_seen["sw"].as_i64() <= day_seen["iw"].as_i64() && day_seen["blocks"].as_array().is_some_and(|t| !t.is_empty() && t.iter().all(|x| x["width"].as_i64().is_some_and(|w| w >= 100))),
        &day_seen,
    );
    // the phone's Sources drawer: one tap opens it over a dimmed grid; Escape closes it
    b.click(&page, ".schedules-rail-btn")?;
    let drawer = b.until(&page, "!document.querySelector('.schedules-rail').hidden && !document.querySelector('.schedules-rail-backdrop').hidden && document.querySelector('.schedules-rail-btn').getAttribute('aria-pressed') === 'true' && !!document.querySelector('.schedules-rail-close')", wait);
    shoot(&mut b, &page, &shots, &extra_shots, ["calendar-390-sources-light.png", "calendar-390-sources-dark.png"])?;
    b.eval(&page, "(window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' })), true)")?;
    let drawer_closed = b.until(&page, "document.querySelector('.schedules-rail').hidden && document.querySelector('.schedules-rail-backdrop').hidden && document.querySelector('.schedules-rail-btn').getAttribute('aria-pressed') === 'false'", wait);
    s.ok("a phone's Sources drawer opens with one tap over a dimmed grid, with its own ×, and Escape closes it", drawer && drawer_closed, b.eval(&page, "({ rail: document.querySelector('.schedules-rail').hidden, pressed: document.querySelector('.schedules-rail-btn').getAttribute('aria-pressed') })")?);
    // the phone's new-event editor: labelled Start and End, and its actions reachable
    b.click(&page, ".schedules-new-ev-btn")?;
    let phone_editor = b.until(&page, "(() => { const p = document.querySelector('.schedules-popover'); if (!p || p.hidden) return false; const labels = [...p.querySelectorAll('.schedules-ev-field > span')].map((x) => x.textContent); const save = p.querySelector('button[type=submit]'); save.scrollIntoView({ block: 'nearest' }); const r = save.getBoundingClientRect(); return labels.join(',') === 'Start,End' && r.bottom <= innerHeight && r.right <= innerWidth; })()", wait);
    shoot(&mut b, &page, &shots, &extra_shots, ["calendar-390-editor-light.png", "calendar-390-editor-dark.png"])?;
    b.eval(&page, "(window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' })), true)")?;
    s.ok("a phone's event editor labels Start and End and keeps Create within reach", phone_editor, b.eval(&page, "document.querySelector('.schedules-popover')?.textContent")?);
    b.color_scheme(&page, "light")?;
    b.viewport(&page, 1280, 900, false)?;
    b.until(&page, "!!document.getElementById('settings')?.offsetParent", wait);
    // Month at a desktop's width, then back to Week for what follows
    b.click(&page, ".schedules-view-btn[data-view=month]")?;
    let month_ready = b.until(&page, "document.querySelectorAll('.schedules-month-week').length === 6 && document.querySelectorAll('.schedules-month-chip.is-event, .schedules-month-bar.is-event').length >= 1", wait);
    shoot(&mut b, &page, &shots, &extra_shots, ["calendar-month-1280-light.png", "calendar-month-1280-dark.png"])?;
    s.ok("Month shows six weeks with calendar events beside schedules", month_ready, b.eval(&page, "document.querySelectorAll('.schedules-month-chip, .schedules-month-bar').length")?);
    // and Month at a phone's width: six weeks that fit, nothing off the page
    b.viewport(&page, 390, 844, true)?;
    let month_phone = b.until(&page, "document.querySelectorAll('.schedules-month-week').length === 6 && document.documentElement.scrollWidth <= innerWidth", wait);
    shoot(&mut b, &page, &shots, &extra_shots, ["calendar-month-390-light.png", "calendar-month-390-dark.png"])?;
    b.viewport(&page, 1280, 900, false)?;
    b.until(&page, "!!document.getElementById('settings')?.offsetParent", wait);
    s.ok("Month fits at a phone's width", month_phone, b.eval(&page, "({ weeks: document.querySelectorAll('.schedules-month-week').length, sw: document.documentElement.scrollWidth, iw: innerWidth })")?);

    // A source that stops answering (its Microsoft lend revoked) says why above
    // the grid with Retry; lent again, Retry brings its events back.
    // The page stays mounted with the Outlook event on screen; the minute
    // tick's refresh finds the lend gone and drops the event it had shown.
    b.click(&page, ".schedules-view-btn[data-view=week]")?;
    let outlook_shown = b.until(&page, "[...document.querySelectorAll('.schedules-ev-block')].some((e) => e.textContent.includes('Outlook Executive Review'))", wait);
    let unlent = api.signed(&keys, "DELETE", &format!("/api/vault/{ms_vault}"), None)?;
    let banner_js = format!("document.querySelector('.schedules-src-banner[data-source=\"{outlook}\"]')");
    let banner_up = outlook_shown && b.until(&page, &format!("!!{banner_js} && {banner_js}.textContent.includes('did not load · ') && ![...document.querySelectorAll('.schedules-ev-block')].some((e) => e.textContent.includes('Outlook Executive Review'))"), std::time::Duration::from_secs(100));
    let banner_text = b.eval(&page, &format!("{banner_js}?.textContent ?? null"))?;
    shoot(&mut b, &page, &shots, &extra_shots, ["calendar-source-error-1280-light.png", "calendar-source-error-1280-dark.png"])?;
    b.viewport(&page, 390, 844, true)?;
    let banner_phone = b.until(&page, &format!("(() => {{ const r = {banner_js}?.getBoundingClientRect(); return !!r && r.height > 0 && r.right <= innerWidth && r.top < innerHeight; }})()"), wait);
    shoot(&mut b, &page, &shots, &extra_shots, ["calendar-source-error-390-light.png", "calendar-source-error-390-dark.png"])?;
    b.color_scheme(&page, "light")?;
    b.viewport(&page, 1280, 900, false)?;
    b.until(&page, "!!document.getElementById('settings')?.offsetParent", wait);
    s.ok(
        "a calendar source that fails while shown says why above the grid, on a phone too, and drops the events it had shown",
        unlent.status == 200 && banner_up && banner_phone,
        json!({ "outlookShown": outlook_shown, "unlent": unlent.status, "banner": banner_text }),
    );
    let relent = api.signed(
        &keys,
        "PUT",
        &format!("/api/vault/{ms_vault}"),
        Some(&json!({ "connection": ms_conn, "apps": [{ "app": outlook, "key": "MICROSOFT_TOKEN" }], "held": "none" })),
    )?;
    b.eval(&page, &format!("[...{banner_js}.querySelectorAll('button')].find((x) => x.textContent === 'Retry')?.click()"))?;
    let retried = b.until(&page, &format!("!{banner_js} && [...document.querySelectorAll('.schedules-ev-block')].some((e) => e.textContent.includes('Outlook Executive Review'))"), std::time::Duration::from_secs(60));
    s.ok("lent again, Retry clears the line and brings the source's events back", relent.status == 200 && retried, b.eval(&page, &format!("{banner_js}?.textContent ?? 'cleared'"))?);

    // Click custom read-only all-day bar -> Read-only popover with no Edit/Delete
    b.eval(&page, "[...document.querySelectorAll('.schedules-allday-bar')].find((e) => e.textContent.includes('v1.4 Launch'))?.click()")?;
    let ro_pop = b.until(
        &page,
        "!document.querySelector('.schedules-popover').hidden && document.querySelector('.schedules-popover h3')?.textContent === 'v1.4 Launch' && document.querySelector('.schedules-popover').textContent.includes('Read-only') && ![...document.querySelectorAll('.schedules-popover button')].some((x) => x.textContent === 'Edit' || x.textContent === 'Delete')",
        wait,
    );
    s.ok("clicking a read-only calendar source event shows Read-only with no Edit or Delete", ro_pop, b.eval(&page, "document.querySelector('.schedules-popover')?.textContent")?);

    // Click native writable event block -> shows Edit and Delete
    b.eval(&page, "[...document.querySelectorAll('.schedules-ev-block')].find((e) => e.textContent.includes('Design review'))?.click()")?;
    let rw_pop = b.until(
        &page,
        "!document.querySelector('.schedules-popover').hidden && document.querySelector('.schedules-popover h3')?.textContent === 'Design review' && [...document.querySelectorAll('.schedules-popover button')].some((x) => x.textContent === 'Edit') && [...document.querySelectorAll('.schedules-popover button')].some((x) => x.textContent === 'Delete')",
        wait,
    );
    s.ok("clicking a writable native calendar event offers Edit and Delete", rw_pop, b.eval(&page, "document.querySelector('.schedules-popover')?.textContent")?);

    // Create a new event from Schedules via + Event -> persists to native calendar
    b.click(&page, ".schedules-new-ev-btn")?;
    let editor_open = b.until(&page, "!!document.querySelector('.schedules-ev-form')", wait);
    b.eval(
        &page,
        &format!(
            "(() => {{ const sel = document.querySelector('.schedules-ev-form select'); sel.value = 'cal:{native_cal}:personal'; sel.dispatchEvent(new Event('change', {{ bubbles: true }})); const i = document.querySelector('.schedules-ev-form input[aria-label=\"Event title\"]'); i.value = 'Coffee chat'; i.dispatchEvent(new Event('input', {{ bubbles: true }})); }})()"
        ),
    )?;
    b.click(&page, ".schedules-ev-form button[type='submit']")?;
    let created_visible = b.until(
        &page,
        "document.querySelector('.schedules-popover').hidden && [...document.querySelectorAll('.schedules-ev-block')].some((el) => el.textContent.includes('Coffee chat'))",
        wait,
    );
    s.ok("creating an event from Schedules saves it to the native calendar and renders it on the grid", editor_open && created_visible, b.eval(&page, "[...document.querySelectorAll('.schedules-ev-block')].map((e) => e.textContent)")?);

    // FIN-1102 & FIN-1103: Create, edit, and delete Google + Outlook Calendar events with invited attendees right from Schedules UI
    b.click(&page, ".schedules-new-ev-btn")?;
    b.until(&page, "!!document.querySelector('.schedules-ev-form')", wait);
    b.eval(
        &page,
        &format!(
            "(() => {{ const sel = document.querySelector('.schedules-ev-form select'); sel.value = 'cal:{gcal}:primary'; sel.dispatchEvent(new Event('change', {{ bubbles: true }})); const t = document.querySelector('.schedules-ev-form input[aria-label=\"Event title\"]'); t.value = 'Q4 Launch Review'; t.dispatchEvent(new Event('input', {{ bubbles: true }})); const a = document.querySelector('.schedules-ev-form input[aria-label=\"Attendees\"]'); a.value = 'alex@example.com'; a.dispatchEvent(new Event('input', {{ bubbles: true }})); }})()"
        ),
    )?;
    b.click(&page, ".schedules-ev-form button[type='submit']")?;
    let gcal_created_visible = b.until(
        &page,
        "document.querySelector('.schedules-popover').hidden && [...document.querySelectorAll('.schedules-ev-block')].some((el) => el.textContent.includes('Q4 Launch Review'))",
        wait,
    );
    let gcal_events_now = s.google_calendar.events("primary");
    let created_in_google = gcal_events_now.iter().any(|e| {
        e["summary"] == "Q4 Launch Review"
            && e["attendees"].as_array().is_some_and(|a| a.iter().any(|x| x["email"] == "alex@example.com"))
    });
    s.ok(
        "creating a Google Calendar event from Schedules with an attendee lands live in Google with sendUpdates=all",
        gcal_created_visible && created_in_google && s.google_calendar.last_send_updates().as_deref() == Some("all"),
        json!({ "visible": gcal_created_visible, "sendUpdates": s.google_calendar.last_send_updates(), "googleEvents": gcal_events_now }),
    );

    b.eval(&page, "[...document.querySelectorAll('.schedules-ev-block')].find((e) => e.textContent.includes('Q4 Launch Review'))?.click()")?;
    b.until(&page, "!document.querySelector('.schedules-popover').hidden && document.querySelector('.schedules-popover h3')?.textContent === 'Q4 Launch Review'", wait);
    b.eval(&page, "[...document.querySelectorAll('.schedules-popover button')].find((x) => x.textContent === 'Edit')?.click()")?;
    b.until(&page, "!!document.querySelector('.schedules-ev-form')", wait);
    b.eval(&page, "(() => { const t = document.querySelector('.schedules-ev-form input[aria-label=\"Event title\"]'); t.value = 'Q4 Launch Final'; t.dispatchEvent(new Event('input', { bubbles: true })); })()")?;
    b.click(&page, ".schedules-ev-form button[type='submit']")?;
    let gcal_edited = b.until(&page, "document.querySelector('.schedules-popover').hidden && [...document.querySelectorAll('.schedules-ev-block')].some((el) => el.textContent.includes('Q4 Launch Final'))", wait);
    b.eval(&page, "[...document.querySelectorAll('.schedules-ev-block')].find((e) => e.textContent.includes('Q4 Launch Final'))?.click()")?;
    b.until(&page, "!document.querySelector('.schedules-popover').hidden && document.querySelector('.schedules-popover h3')?.textContent === 'Q4 Launch Final'", wait);
    b.eval(&page, "[...document.querySelectorAll('.schedules-popover button')].find((x) => x.textContent === 'Delete')?.click()")?;
    b.until(&page, "document.querySelector('.schedules-popover')?.textContent.includes('Delete this event?')", wait);
    b.eval(&page, "document.querySelector('.schedules-popover button.danger')?.click()")?;
    let gcal_deleted = b.until(&page, "document.querySelector('.schedules-popover').hidden && ![...document.querySelectorAll('.schedules-ev-block')].some((el) => el.textContent.includes('Q4 Launch Final'))", wait);
    let gone_in_google = !s.google_calendar.events("primary").iter().any(|e| e["summary"] == "Q4 Launch Final" || e["summary"] == "Q4 Launch Review");
    s.ok(
        "editing and deleting a Google Calendar event from Schedules updates Google Calendar live",
        gcal_edited && gcal_deleted && gone_in_google,
        json!({ "edited": gcal_edited, "deleted": gcal_deleted, "goneInGoogle": gone_in_google }),
    );

    s.google_calendar.set_read_only(true);
    let ro_start = api.op(
        &keys,
        &gcal,
        "add",
        "gcal-ro-check",
        json!({ "title": "Blocked write", "start": day_ms + 13 * 3_600_000, "end": day_ms + 14 * 3_600_000 }),
    )?;
    let ro_run = settle(api, &keys, &gcal, started(&ro_start), &["succeeded", "held"], wait);
    s.google_calendar.set_read_only(false);
    s.ok(
        "Google read-only scope refusal (403 insufficientPermissions) surfaces clear reconnect guidance",
        ro_run["status"] == "held"
            && ro_run["error"].as_str().is_some_and(|e| e.contains("read-only") && e.contains("Read and write")),
        &ro_run,
    );

    b.click(&page, ".schedules-new-ev-btn")?;
    b.until(&page, "!!document.querySelector('.schedules-ev-form')", wait);
    b.eval(
        &page,
        &format!(
            "(() => {{ const sel = document.querySelector('.schedules-ev-form select'); sel.value = 'cal:{outlook}:cal-primary'; sel.dispatchEvent(new Event('change', {{ bubbles: true }})); const t = document.querySelector('.schedules-ev-form input[aria-label=\"Event title\"]'); t.value = 'Outlook Customer Sync'; t.dispatchEvent(new Event('input', {{ bubbles: true }})); const a = document.querySelector('.schedules-ev-form input[aria-label=\"Attendees\"]'); a.value = 'pat@contoso.com'; a.dispatchEvent(new Event('input', {{ bubbles: true }})); }})()"
        ),
    )?;
    b.click(&page, ".schedules-ev-form button[type='submit']")?;
    let ms_created_visible = b.until(
        &page,
        "document.querySelector('.schedules-popover').hidden && [...document.querySelectorAll('.schedules-ev-block')].some((el) => el.textContent.includes('Outlook Customer Sync'))",
        wait,
    );
    let ms_events_now = s.microsoft_calendar.events("cal-primary");
    let created_in_ms = ms_events_now.iter().any(|e| {
        e["subject"] == "Outlook Customer Sync"
            && e["attendees"].as_array().is_some_and(|a| a.iter().any(|x| x["emailAddress"]["address"] == "pat@contoso.com"))
    });
    s.ok(
        "creating an Outlook Calendar event from Schedules with an attendee lands live in Microsoft Graph",
        ms_created_visible && created_in_ms,
        json!({ "visible": ms_created_visible, "msEvents": ms_events_now }),
    );

    b.eval(&page, "[...document.querySelectorAll('.schedules-ev-block')].find((e) => e.textContent.includes('Outlook Customer Sync'))?.click()")?;
    b.until(&page, "!document.querySelector('.schedules-popover').hidden && document.querySelector('.schedules-popover h3')?.textContent === 'Outlook Customer Sync'", wait);
    b.eval(&page, "[...document.querySelectorAll('.schedules-popover button')].find((x) => x.textContent === 'Edit')?.click()")?;
    b.until(&page, "!!document.querySelector('.schedules-ev-form')", wait);
    b.eval(&page, "(() => { const t = document.querySelector('.schedules-ev-form input[aria-label=\"Event title\"]'); t.value = 'Outlook Customer Final'; t.dispatchEvent(new Event('input', { bubbles: true })); })()")?;
    b.click(&page, ".schedules-ev-form button[type='submit']")?;
    let ms_edited = b.until(&page, "document.querySelector('.schedules-popover').hidden && [...document.querySelectorAll('.schedules-ev-block')].some((el) => el.textContent.includes('Outlook Customer Final'))", wait);
    b.eval(&page, "[...document.querySelectorAll('.schedules-ev-block')].find((e) => e.textContent.includes('Outlook Customer Final'))?.click()")?;
    b.until(&page, "!document.querySelector('.schedules-popover').hidden && document.querySelector('.schedules-popover h3')?.textContent === 'Outlook Customer Final'", wait);
    b.eval(&page, "[...document.querySelectorAll('.schedules-popover button')].find((x) => x.textContent === 'Delete')?.click()")?;
    b.until(&page, "document.querySelector('.schedules-popover')?.textContent.includes('Delete this event?')", wait);
    b.eval(&page, "document.querySelector('.schedules-popover button.danger')?.click()")?;
    let ms_deleted = b.until(&page, "document.querySelector('.schedules-popover').hidden && ![...document.querySelectorAll('.schedules-ev-block')].some((el) => el.textContent.includes('Outlook Customer Final'))", wait);
    let gone_in_ms = !s.microsoft_calendar.events("cal-primary").iter().any(|e| e["subject"] == "Outlook Customer Final" || e["subject"] == "Outlook Customer Sync");
    s.ok(
        "editing and deleting an Outlook Calendar event from Schedules updates Microsoft Graph live",
        ms_edited && ms_deleted && gone_in_ms,
        json!({ "edited": ms_edited, "deleted": ms_deleted, "goneInMs": gone_in_ms }),
    );

    // FIN-1103: Microsoft 365 read-only / tenant 403 refusal + immediate revocation on unlend
    s.microsoft_calendar.set_read_only(true);
    let ms_ro_start = api.op(
        &keys,
        &outlook,
        "add",
        "mscal-ro-check",
        json!({ "calendar": "cal-primary", "title": "Blocked Outlook write", "start": day_ms + 13 * 3_600_000, "end": day_ms + 14 * 3_600_000 }),
    )?;
    let ms_ro_run = settle(api, &keys, &outlook, started(&ms_ro_start), &["succeeded", "held"], wait);
    s.microsoft_calendar.set_read_only(false);
    s.ok(
        "Microsoft 365 tenant/read-only refusal (403 ErrorAccessDenied) surfaces clear guidance",
        ms_ro_run["status"] == "held"
            && ms_ro_run["error"].as_str().is_some_and(|e| e.contains("Read and write") && e.contains("tenant")),
        &ms_ro_run,
    );

    // The provider still reports owner/editor rights. A read-only OAuth
    // grant overrides that ACL, even when the same person owns the calendar.
    s.workos.grant(&email, crate::MICROSOFT_CONNECTION, &["https://graph.microsoft.com/Calendars.Read", "openid"]);
    let relend = api.signed(
        &keys,
        "PUT",
        &format!("/api/vault/{ms_vault}"),
        Some(&json!({ "connection": ms_conn, "apps": [{ "app": outlook, "key": "MICROSOFT_TOKEN" }] })),
    )?;
    let listing = api.op(&keys, &outlook, "calendars", "readonly-list", json!({}))?;
    let readonly = settle(api, &keys, &outlook, started(&listing), &["succeeded", "held"], wait);
    let output = &readonly["output"];
    s.ok("a read-only connection offers no editing even on the owner's calendar",
        relend.status == 200 && readonly["status"] == "succeeded"
            && output["calendars"].as_array().is_some_and(|cs| !cs.is_empty() && cs.iter().all(|c| c["writable"] == false))
            && ["create", "update", "delete"].iter().all(|op| output["capabilities"][*op] == false),
        &readonly);

    let ms_unlend = api.signed(&keys, "DELETE", &format!("/api/vault/{ms_vault}"), None)?;
    let ms_calls_before = s.microsoft_calendar.calls();
    let ms_revoked_start = api.op(
        &keys,
        &outlook,
        "events",
        "mscal-revoked-check",
        json!({ "from": day_ms, "to": day_ms + 86_400_000 }),
    )?;
    let ms_revoked_run = settle(api, &keys, &outlook, started(&ms_revoked_start), &["succeeded", "held"], wait);
    s.ok(
        "revoking the Microsoft 365 connection lend immediately stops the Outlook connector without reaching Graph",
        ms_unlend.status == 200
            && ms_unlend.body["removed"] == true
            && ms_revoked_run["status"] == "held"
            && s.microsoft_calendar.calls() == ms_calls_before,
        json!({ "unlend": ms_unlend.body, "run": ms_revoked_run, "callsBefore": ms_calls_before, "callsAfter": s.microsoft_calendar.calls() }),
    );

    let unlend = api.signed(&keys, "DELETE", &format!("/api/vault/{gcal_vault}"), None)?;
    let calls_before_revoked = s.google_calendar.calls();
    let revoked_start = api.op(
        &keys,
        &gcal,
        "events",
        "gcal-revoked-check",
        json!({ "from": day_ms, "to": day_ms + 86_400_000 }),
    )?;
    let revoked_run = settle(api, &keys, &gcal, started(&revoked_start), &["succeeded", "held"], wait);
    s.ok(
        "revoking the Google connection lend immediately stops the connector without reaching Google",
        unlend.status == 200
            && unlend.body["removed"] == true
            && revoked_run["status"] == "held"
            && s.google_calendar.calls() == calls_before_revoked,
        json!({ "unlend": unlend.body, "run": revoked_run, "callsBefore": calls_before_revoked, "callsAfter": s.google_calendar.calls() }),
    );

    // FIN-1104: Create, edit, and delete a CalDAV event with an attendee right from Schedules UI
    b.click(&page, ".schedules-new-ev-btn")?;
    b.until(&page, "!!document.querySelector('.schedules-ev-form')", wait);
    b.eval(
        &page,
        &format!(
            "(() => {{ const sel = document.querySelector('.schedules-ev-form select'); sel.value = 'cal:{caldav}:/dav/personal/'; sel.dispatchEvent(new Event('change', {{ bubbles: true }})); const t = document.querySelector('.schedules-ev-form input[aria-label=\"Event title\"]'); t.value = 'CalDAV Piano Lesson'; t.dispatchEvent(new Event('input', {{ bubbles: true }})); const a = document.querySelector('.schedules-ev-form input[aria-label=\"Attendees\"]'); a.value = 'teacher@example.com'; a.dispatchEvent(new Event('input', {{ bubbles: true }})); }})()"
        ),
    )?;
    b.click(&page, ".schedules-ev-form button[type='submit']")?;
    let dav_created_visible = b.until(
        &page,
        "document.querySelector('.schedules-popover').hidden && [...document.querySelectorAll('.schedules-ev-block')].some((el) => el.textContent.includes('CalDAV Piano Lesson'))",
        wait,
    );
    let dav_resources_now = caldav_srv.resources_in("/dav/personal/");
    let created_in_dav = dav_resources_now.iter().any(|(_, ics)| {
        ics.contains("SUMMARY:CalDAV Piano Lesson") && ics.contains("ATTENDEE:mailto:teacher@example.com")
    });
    s.ok(
        "creating a CalDAV event from Schedules with an attendee lands live via PUT .ics on the CalDAV server",
        dav_created_visible && created_in_dav,
        json!({ "visible": dav_created_visible, "resources": dav_resources_now }),
    );

    b.eval(&page, "[...document.querySelectorAll('.schedules-ev-block')].find((e) => e.textContent.includes('CalDAV Piano Lesson'))?.click()")?;
    b.until(&page, "!document.querySelector('.schedules-popover').hidden && document.querySelector('.schedules-popover h3')?.textContent === 'CalDAV Piano Lesson'", wait);
    b.eval(&page, "[...document.querySelectorAll('.schedules-popover button')].find((x) => x.textContent === 'Edit')?.click()")?;
    b.until(&page, "!!document.querySelector('.schedules-ev-form')", wait);
    b.eval(&page, "(() => { const t = document.querySelector('.schedules-ev-form input[aria-label=\"Event title\"]'); t.value = 'CalDAV Piano Recital'; t.dispatchEvent(new Event('input', { bubbles: true })); })()")?;
    b.click(&page, ".schedules-ev-form button[type='submit']")?;
    let dav_edited = b.until(&page, "document.querySelector('.schedules-popover').hidden && [...document.querySelectorAll('.schedules-ev-block')].some((el) => el.textContent.includes('CalDAV Piano Recital'))", wait);
    b.eval(&page, "[...document.querySelectorAll('.schedules-ev-block')].find((e) => e.textContent.includes('CalDAV Piano Recital'))?.click()")?;
    b.until(&page, "!document.querySelector('.schedules-popover').hidden && document.querySelector('.schedules-popover h3')?.textContent === 'CalDAV Piano Recital'", wait);
    b.eval(&page, "[...document.querySelectorAll('.schedules-popover button')].find((x) => x.textContent === 'Delete')?.click()")?;
    b.until(&page, "document.querySelector('.schedules-popover')?.textContent.includes('Delete this event?')", wait);
    b.eval(&page, "document.querySelector('.schedules-popover button.danger')?.click()")?;
    let dav_deleted = b.until(&page, "document.querySelector('.schedules-popover').hidden && ![...document.querySelectorAll('.schedules-ev-block')].some((el) => el.textContent.includes('CalDAV Piano Recital'))", wait);
    let gone_in_dav = !caldav_srv.resources_in("/dav/personal/").iter().any(|(_, ics)| ics.contains("CalDAV Piano Recital") || ics.contains("CalDAV Piano Lesson"));
    s.ok(
        "editing and deleting a CalDAV event from Schedules updates the CalDAV server live via PUT and DELETE",
        dav_edited && dav_deleted && gone_in_dav,
        json!({ "edited": dav_edited, "deleted": dav_deleted, "goneInDav": gone_in_dav }),
    );

    // FIN-1104: Read-only CalDAV calendar refusal (403) + immediate cutoff when Vault secret is deleted
    let dav_ro_start = api.op(
        &keys,
        &caldav,
        "add",
        "dav-ro-check",
        json!({ "calendar": "/dav/readonly/", "title": "Blocked CalDAV write", "start": day_ms + 13 * 3_600_000, "end": day_ms + 14 * 3_600_000 }),
    )?;
    let dav_ro_run = settle(api, &keys, &caldav, started(&dav_ro_start), &["succeeded", "held"], wait);
    s.ok(
        "writing to a read-only CalDAV calendar (403) surfaces a clear read-only refusal",
        dav_ro_run["status"] == "held" && dav_ro_run["error"].as_str().is_some_and(|e| e.contains("403") && e.contains("read-only")),
        &dav_ro_run,
    );

    let dav_rm_vault = api.signed(&keys, "DELETE", "/api/vault/caldav-basic", None)?;
    let dav_calls_before = caldav_srv.calls();
    let dav_revoked_start = api.op(
        &keys,
        &caldav,
        "events",
        "dav-revoked-check",
        json!({ "from": day_ms, "to": day_ms + 86_400_000 }),
    )?;
    let dav_revoked_run = settle(api, &keys, &caldav, started(&dav_revoked_start), &["succeeded", "held"], wait);
    s.ok(
        "removing the Vault-lent CALDAV_BASIC secret immediately stops the CalDAV connector without reaching the CalDAV server",
        dav_rm_vault.status == 200
            && dav_revoked_run["status"] == "held"
            && caldav_srv.calls() == dav_calls_before,
        json!({ "rmVault": dav_rm_vault.body, "run": dav_revoked_run, "callsBefore": dav_calls_before, "callsAfter": caldav_srv.calls() }),
    );
    // Click Repeating Band bar -> popover opens with Pause control and no Delete button
    b.click(&page, ".schedules-repeat-bar")?;
    let pop_open = b.until(&page, "!document.querySelector('.schedules-popover').hidden && document.querySelector('.schedules-popover h3')?.textContent === 'ping'", wait);
    s.ok("clicking a Repeating Band bar opens its popover", pop_open, b.eval(&page, "document.querySelector('.schedules-popover')?.textContent")?);

    // Switch to List tab and verify every job (soonest first), screenshots, pause, reload, and row open
    b.click(&page, ".schedules-tabs button[data-tab='list']")?;
    let rows = "[...document.querySelectorAll('.schedules-row')].map((r) => ({ name: r.querySelector('.label').textContent, said: r.querySelector('.schedules-said').textContent, fragment: r.querySelector('.schedules-fragment').textContent, next: !!r.querySelector('time')?.dateTime, paused: !!r.querySelector('.schedules-chip') }))";
    let listed = b.until(&page, "!document.querySelector('.schedules-list-pane').hidden && document.querySelectorAll('.schedules-row').length === 4", wait);
    let seen = b.eval(&page, rows)?;
    let names: Vec<String> = seen.as_array().map(|a| a.iter().filter_map(|v| v["name"].as_str().map(String::from)).collect()).unwrap_or_default();
    s.ok(
        "List shows app crons and agent routines with ping first and Water the plants last",
        listed
            && names.first().map(String::as_str) == Some("ping")
            && names.last().map(String::as_str) == Some("Water the plants")
            && names.contains(&"tick".to_string())
            && names.contains(&"Morning brief".to_string()),
        &seen,
    );
    shoot(&mut b, &page, &shots, &extra_shots, ["desktop-1280-light.png", "desktop-1280-dark.png"])?;
    // a mid-width window with Sources open leaves List less than its table:
    // its rows stack, so no name is cut (or squeezed to nothing) beside Pause
    b.viewport(&page, 960, 900, false)?;
    b.color_scheme(&page, "light")?;
    let labels = "[...document.querySelectorAll('.schedules-line .label')]";
    let roomy = b.until(&page, &format!("innerWidth === 960 && !document.querySelector('.schedules-rail').hidden && {labels}.length === 4 && {labels}.every((l) => l.clientWidth > 0 && l.scrollWidth <= l.clientWidth)"), wait);
    b.screenshot(&page, &shots.join("list-960-light.png"))?;
    s.ok("beside Sources in a mid-width window, each schedule's name is whole", roomy, b.eval(&page, &format!("{labels}.map((l) => ({{ name: l.textContent, shown: l.clientWidth, needs: l.scrollWidth }}))"))?);
    b.viewport(&page, 390, 844, true)?;
    // measured once the phone's layout has settled: polled, a frame of the
    // desktop's layout (or of the List drawn again, with no rows) passes
    let settled = b.until(&page, "innerWidth <= 400 && document.querySelectorAll('.schedules-row').length === 4 && document.querySelector('.schedules-list').getBoundingClientRect().right <= innerWidth", wait);
    let _ = b.eval(&page, "new Promise((r) => setTimeout(() => requestAnimationFrame(() => requestAnimationFrame(r)), 300))");
    let whole = "document.documentElement.scrollWidth <= innerWidth && [...document.querySelectorAll('.schedules-fragment, .schedules-line .label')].every((f) => f.scrollWidth <= f.clientWidth)";
    let fits = settled && b.eval(&page, whole)?.as_bool() == Some(true);
    shoot(&mut b, &page, &shots, &extra_shots, ["phone-390-light.png", "phone-390-dark.png"])?;
    s.ok("at a phone's width nothing runs off the page, and each schedule's name and fragment's title is whole", fits, b.eval(&page, "[...document.querySelectorAll('.schedules-line .label')].map((l) => ({ name: l.textContent, whole: l.scrollWidth <= l.clientWidth }))")?);
    b.color_scheme(&page, "light")?;
    b.viewport(&page, 1280, 900, false)?;
    // the sidebar drawn again at the desktop's width before it is clicked
    // (on a fast node the call below answers before it is)
    b.until(&page, "!!document.getElementById('settings')?.offsetParent", wait);

    // paused, the routine says so and comes last, read as the page opens again
    let r = api.signed(&keys, "PUT", &format!("/api/f/{agent}/schedules/{id}"), Some(&json!({ "paused": true })))?;
    b.click(&page, "#settings")?;
    b.until(&page, "location.pathname === '/settings'", wait);
    b.click(&page, "#schedules-link")?;
    let paused = b.until(&page, "(() => { const r = [...document.querySelectorAll('.schedules-row')]; return r.length === 4 && r[3].querySelector('.schedules-chip')?.textContent === 'Paused' && !r[3].querySelector('time'); })()", wait);
    s.ok("a paused routine says Paused, with no next run, and comes last", r.status == 200 && paused, b.eval(&page, rows)?);

    // a reload at /schedules stays there (preserving List tab)
    b.reload(&page)?;
    let stays = b.until(&page, "location.pathname === '/schedules' && !document.getElementById('schedules-page').hidden && !document.querySelector('.schedules-list-pane').hidden && document.querySelectorAll('.schedules-row').length === 4", wait);
    s.ok("a reload at /schedules opens Schedules again", stays, b.eval(&page, "location.pathname")?);

    // a visible row opens its fragment
    b.until(&page, "!!document.querySelector('.schedules-row')?.offsetParent", wait);
    b.click(&page, ".schedules-row")?;
    let opened = b.until(&page, &format!("!!document.querySelector('#stack .pane[data-key=\"app:{app}\"]')"), wait);
    s.ok("a row opens its fragment", opened, b.eval(&page, "[...document.querySelectorAll('#stack .pane')].map((p) => p.dataset.key)")?);

    // The native Calendar's own page (FIN-1100 polish): an all-day event reads
    // as its UTC day in any time zone, one press of Add makes one event, and
    // × asks before it deletes. Screenshots at 1280 and 390, light and dark.
    let in_two_days = day_ms + 2 * 86_400_000;
    let all_day = api.signed(
        &keys,
        "POST",
        &format!("/api/f/{native_cal}/ops/add"),
        Some(&json!({ "id": "e2e-seed-allday", "input": { "calendar": "personal", "title": "Studio offsite", "start": in_two_days, "end": in_two_days + 86_400_000, "allDay": true } })),
    )?;
    let cal_page = b.open(&api.site_url(&native_cal, "__signin?return=/"))?;
    b.viewport(&cal_page, 1280, 900, false)?;
    let listed = b.until(&cal_page, "[...document.querySelectorAll('#events li')].some((li) => li.textContent.includes('Studio offsite'))", wait);
    let utc_day = b.eval(
        &cal_page,
        &format!("(() => {{ const li = [...document.querySelectorAll('#events li')].find((l) => l.textContent.includes('Studio offsite')); const want = new Date({in_two_days}).toLocaleDateString([], {{ weekday: 'short', month: 'short', day: 'numeric', timeZone: 'UTC' }}); return {{ meta: li?.querySelector('.ev-meta')?.textContent ?? null, want, ok: li?.querySelector('.ev-meta')?.textContent === want + ' · All day' }}; }})()"),
    )?;
    s.ok("the Calendar page reads an all-day event as its own UTC day, not the local day before", all_day.status == 200 && listed && utc_day["ok"] == true, &utc_day);
    for (scheme, name) in [("light", "calendar-page-1280-light.png"), ("dark", "calendar-page-1280-dark.png")] {
        b.color_scheme(&cal_page, scheme)?;
        b.screenshot(&cal_page, &shots.join(name))?;
    }
    b.viewport(&cal_page, 390, 844, true)?;
    let page_fits = b.until(&cal_page, "document.documentElement.scrollWidth <= innerWidth", wait);
    for (scheme, name) in [("light", "calendar-page-390-light.png"), ("dark", "calendar-page-390-dark.png")] {
        b.color_scheme(&cal_page, scheme)?;
        b.screenshot(&cal_page, &shots.join(name))?;
    }
    s.ok("the Calendar page fits a phone's width", page_fits, b.eval(&cal_page, "({ sw: document.documentElement.scrollWidth, iw: innerWidth })")?);
    b.color_scheme(&cal_page, "light")?;
    b.viewport(&cal_page, 1280, 900, false)?;
    // two presses of Add before the first answers: one event
    b.eval(&cal_page, "(() => { document.getElementById('title').value = 'Double press'; const f = document.getElementById('add'); f.requestSubmit(); f.requestSubmit(); return true; })()")?;
    let added_once = b.until(&cal_page, "[...document.querySelectorAll('#events li')].some((li) => li.textContent.includes('Double press')) && !document.getElementById('add-btn').disabled", wait);
    std::thread::sleep(std::time::Duration::from_millis(500));
    let count = b.eval(&cal_page, "[...document.querySelectorAll('#events li')].filter((li) => li.textContent.includes('Double press')).length")?;
    s.ok("one press of Add makes one event: the button waits for its answer", added_once && count == json!(1), &count);
    // × asks once, then deletes
    let x_js = "[...document.querySelectorAll('#events li')].find((li) => li.textContent.includes('Double press'))?.querySelector('.x')";
    b.eval(&cal_page, &format!("({x_js}).click()"))?;
    let asked = b.eval(&cal_page, &format!("({{ still: !!({x_js}), says: ({x_js})?.textContent ?? null }})"))?;
    b.eval(&cal_page, &format!("({x_js}).click()"))?;
    let gone = b.until(&cal_page, &format!("!({x_js})"), wait);
    s.ok("× on the Calendar page asks once (Delete), and only the second press deletes", asked["still"] == true && asked["says"] == "Delete" && gone, &asked);
    b.close(cal_page)?;

    // The connector templates' own pages (UI/UX council evidence): each fits a
    // phone and reads in both schemes; CalDAV's form refuses credentials in its
    // URL with a reason, and saves the server again.
    for (name, label, h1) in [(&outlook, "outlook-calendar", "Outlook Calendar"), (&caldav, "caldav-calendar", "CalDAV Calendar")] {
        let tpl = b.open(&api.site_url(name, "__signin?return=/"))?;
        b.viewport(&tpl, 1280, 900, false)?;
        let up = b.until(&tpl, &format!("document.querySelector('h1')?.textContent === {h1:?}"), wait);
        if label == "caldav-calendar" {
            b.until(&tpl, "!!document.getElementById('home-url')?.value", wait);
        }
        shoot(&mut b, &tpl, &shots, &extra_shots, [&format!("{label}-page-1280-light.png"), &format!("{label}-page-1280-dark.png")])?;
        b.viewport(&tpl, 390, 844, true)?;
        let fits = b.until(&tpl, "document.documentElement.scrollWidth <= innerWidth", wait);
        shoot(&mut b, &tpl, &shots, &extra_shots, [&format!("{label}-page-390-light.png"), &format!("{label}-page-390-dark.png")])?;
        s.ok(&format!("the {h1} page opens and fits a phone's width"), up && fits, b.eval(&tpl, "({ h1: document.querySelector('h1')?.textContent, sw: document.documentElement.scrollWidth, iw: innerWidth })")?);
        if label == "caldav-calendar" {
            b.viewport(&tpl, 1280, 900, false)?;
            let saved_url = b.eval(&tpl, "document.getElementById('home-url').value")?;
            b.eval(&tpl, "(() => { document.getElementById('home-url').value = 'https://me:secret@caldav.example.com/dav/'; document.getElementById('save-btn').click(); return true; })()")?;
            let refused = b.until(&tpl, "document.getElementById('error').textContent.includes('do not include credentials') && !document.getElementById('save-btn').disabled", wait);
            shoot(&mut b, &tpl, &shots, &extra_shots, ["caldav-calendar-page-error-1280-light.png", "caldav-calendar-page-error-1280-dark.png"])?;
            b.eval(&tpl, &format!("(() => {{ document.getElementById('home-url').value = {saved_url}; document.getElementById('save-btn').click(); return true; }})()"))?;
            let saved = b.until(&tpl, "document.getElementById('status').textContent === 'Saved.' && document.getElementById('error').textContent === ''", wait);
            shoot(&mut b, &tpl, &shots, &extra_shots, ["caldav-calendar-page-saved-1280-light.png", "caldav-calendar-page-saved-1280-dark.png"])?;
            s.ok("the CalDAV page refuses credentials in its URL with a reason, then saves the server again", refused && saved, b.eval(&tpl, "({ error: document.getElementById('error').textContent, status: document.getElementById('status').textContent })")?);
        }
        b.close(tpl)?;
    }
    Ok(())
}

/// One screenshot per color scheme, kept in the lane's folder (and copied to
/// `FRAGMENT_FIN110x_SHOTS` when set); the page is left in light.
fn shoot(b: &mut crate::browser::Lease, page: &crate::browser::Page, shots: &std::path::Path, extra: &Option<std::path::PathBuf>, names: [&str; 2]) -> Result<()> {
    for (scheme, name) in [("light", names[0]), ("dark", names[1])] {
        b.color_scheme(page, scheme)?;
        let _ = b.eval(page, "new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))");
        let p = shots.join(name);
        b.screenshot(page, &p)?;
        if let Some(dir) = extra {
            std::fs::copy(&p, dir.join(name))?;
        }
    }
    b.color_scheme(page, "light")?;
    Ok(())
}
