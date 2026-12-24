//! The Schedules page (cell/shell/schedules-page.js; Paul, 2026-11-10):
//! every scheduled job across the person's own fragments, read-only. A
//! person of its own, so no other section's fragments are in their list.

use anyhow::{Context, Result};
use serde_json::json;

use super::jobs::jobs_fragment;
use crate::api::Api;
use crate::Suite;

/// An agent fragment, titled, with its routines' channel (templates/agent).
const AGENT_JSON: &[u8] = br#"{ "kind": "agent", "meta": { "title": "Maple" }, "channels": { "tasks": { "read": "editor", "post": "editor" } } }"#;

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

    let session = api.sign_in(&crate::cli_email(&fragment_core::npub::encode(keys.pubkey_hex()))?)?;
    b.set_cookie(&format!("{}/", api.base), "fragment_session", &session)?;
    let page = b.open(&format!("{}/settings", api.base))?;
    b.viewport(&page, 1280, 900, false)?;
    b.until(&page, "!document.getElementById('layout').hidden && !!document.getElementById('schedules-link')?.offsetParent", wait);
    let order = b.eval(&page, "[...document.querySelectorAll('#history-link, #apps-link, #schedules-link, #settings')].map((e) => e.id)")?;
    s.ok("the sidebar's Schedules is below Apps and above Settings", order == json!(["history-link", "apps-link", "schedules-link", "settings"]), &order);
    b.click(&page, "#schedules-link")?;

    // Calendar tab opens by default: Repeating Band holds `ping` (*/5)
    let cal_ready = b.until(
        &page,
        "location.pathname === '/schedules' && !document.getElementById('schedules-page').hidden && !document.querySelector('.schedules-cal-pane').hidden && document.querySelectorAll('.schedules-repeat-bar').length === 1",
        wait,
    );
    s.ok(
        "Schedules opens on Calendar with the 5-min cron in the Repeating Band",
        cal_ready,
        b.eval(&page, "({ bars: document.querySelectorAll('.schedules-repeat-bar').length })")?,
    );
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
    for (scheme, name) in [("light", "calendar-1280-light.png"), ("dark", "calendar-1280-dark.png")] {
        b.color_scheme(&page, scheme)?;
        b.screenshot(&page, &shots.join(name))?;
    }
    b.viewport(&page, 390, 844, true)?;
    let cal_fits = b.until(&page, "document.documentElement.scrollWidth <= innerWidth", wait);
    for (scheme, name) in [("light", "calendar-390-light.png"), ("dark", "calendar-390-dark.png")] {
        b.color_scheme(&page, scheme)?;
        b.screenshot(&page, &shots.join(name))?;
    }
    s.ok("Calendar fits cleanly at 390px phone width", cal_fits, b.eval(&page, "({ sw: document.documentElement.scrollWidth, iw: innerWidth })")?);
    b.color_scheme(&page, "light")?;
    b.viewport(&page, 1280, 900, false)?;
    b.until(&page, "!!document.getElementById('settings')?.offsetParent", wait);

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
    for (scheme, name) in [("light", "desktop-1280-light.png"), ("dark", "desktop-1280-dark.png")] {
        b.color_scheme(&page, scheme)?;
        b.screenshot(&page, &shots.join(name))?;
    }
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
    for (scheme, name) in [("light", "phone-390-light.png"), ("dark", "phone-390-dark.png")] {
        b.color_scheme(&page, scheme)?;
        b.screenshot(&page, &shots.join(name))?;
    }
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
    Ok(())
}
