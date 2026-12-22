//! Real member grants and retained personal chat search delivery on a private chat.
use anyhow::{ensure, Context, Result};
use fragment_nip98::Keys;
use serde_json::{json, Value};

use crate::{api::Api, Need, Suite};

pub fn personal_history(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("personal-history", &[Need::Levers, Need::Chrome]) {
        return Ok(());
    }
    let (owner, reader) = (api.person()?, api.person()?);
    let author = api.identity(&owner)?;
    let who = api.identity(&reader)?;
    let chat = s.named(api, &owner, "personal-history")?;
    let made = api.create_with(&owner, json!({"name":chat, "template":"chat"}))?;
    ensure!(made.status == 200 && made.body["visibility"] == "members", "{made}");

    let joined = format!("/api/f/{chat}/channels?joined=chat");
    let channel = format!("/api/f/{chat}/channels/chat");
    let post = |id: &str, text: &str| -> Result<()> {
        let r = api.signed(&owner, "POST", &channel, Some(&json!({"id":id,"body":{"text":text,"principal":who}})))?;
        ensure!(r.status == 200, "{r}");
        Ok(())
    };
    let read = || api.signed(&reader, "GET", &format!("{channel}?after=0"), None);
    let hits = |word: &str| -> Result<Vec<serde_json::Value>> {
        let r = api.signed(&reader, "GET", &format!("/api/search?q={word}"), None)?;
        ensure!(r.status == 200, "{r}");
        Ok(r.body["messages"].as_array().context("search hits")?.clone())
    };

    post("before", "beforejoining")?;
    let creator = api.signed(&owner, "GET", &joined, None)?;
    s.ok(
        "the creator starts at zero even when the app installs after creation",
        creator.status == 200 && creator.body["join"]["principal"] == author && creator.body["join"]["after"] == 0,
        &creator.body,
    );

    ensure!(api.share(&chat, &who, "viewer")?.status == 200);
    let joined_first = api.signed(&reader, "GET", &joined, None)?;
    s.ok(
        "a member's join grant begins after posts made before they joined",
        joined_first.status == 200 && joined_first.body["join"]["principal"] == who && joined_first.body["join"]["after"] == 1,
        &joined_first.body,
    );

    // Leave more than one page unsent. Removal must revoke channel reads
    // immediately while the alarm finishes the departing version's pending
    // pages once and excludes posts made after removal.
    let wait = std::time::Duration::from_secs(30);
    let deferred = s.eventually(wait, || {
        api.unsigned("POST", "/api/test/fragment", Some(&json!({"fragment":chat, "op":"defer-search"})))
            .is_ok_and(|r| r.status == 200 && r.body["deferred"] == true)
    });
    ensure!(deferred, "could not defer delivery on idle cursors");

    post("owedfirst", "departurestart")?;
    for i in 1..fragment_proto::limits::SEARCH_BATCH_MAX {
        post(&format!("pending{i}"), "pending")?;
    }
    post("owedlast", "departureend")?;
    ensure!(hits("departurestart")?.is_empty(), "expected a pending batch");

    let removed = api.signed(&owner, "DELETE", &format!("/api/f/{chat}/members/{who}"), None)?;
    ensure!(removed.status == 200, "{removed}");
    post("too-late", "afterremoval")?;
    let denied = read()?;
    let caught_up = s.eventually(wait, || hits("departureend").is_ok_and(|h| h.len() == 1 && h[0]["retained"] == true));
    let first = hits("departurestart")?;
    s.ok(
        "removal finishes both pending pages once and excludes subsequent posts",
        matches!(denied.status, 403 | 404)
            && caught_up
            && first.len() == 1
            && first[0]["retained"] == true
            && hits("beforejoining")?.is_empty()
            && hits("afterremoval")?.is_empty(),
        &denied,
    );
    retained_ui(s, api, &reader)
}

/// Goal: what the removed reader sees of words they received, in the
/// shell. Method: the reader's own session in Chrome, with no chats left;
/// the launcher and History, searched for a received word, each show a
/// past chat's snippet with nothing to open and no source named; shots at
/// 1280 and 390 px, light and dark (kept with FRAGMENT_E2E_KEEP=1).
fn retained_ui(s: &mut Suite, api: &Api, reader: &Keys) -> Result<()> {
    let Some(mut b) = s.browser()? else {
        s.ok("Chrome is installed for the retained history's shell checks (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let wait = std::time::Duration::from_secs(30);
    let shots = s.dir("personal-history");
    let session = api.sign_in(&Api::email_of(reader))?;
    b.set_cookie(&format!("{}/", api.base), "fragment_session", &session)?;
    let page = b.open(&format!("{}/settings", api.base))?;
    b.viewport(&page, 1280, 800, false)?;
    let started = b.until(&page, "!document.getElementById('layout').hidden && !!document.getElementById('history-link')?.offsetParent", wait);
    ensure!(started, "the reader's shell started");
    let fill = |selector: &str, q: &str| {
        format!("(() => {{ const i = document.querySelector({selector:?}); if (!i) return false; i.value = {q:?}; i.dispatchEvent(new Event('input', {{ bubbles: true }})); return true; }})()")
    };
    // a retained row's words, and anything in it or around it that opens
    let row_of = |selector: &str| {
        format!(
            "((r) => r && {{ label: r.querySelector('.label')?.textContent ?? null, snippet: r.querySelector('.search-snippet')?.textContent ?? null, \
             opens: !!r.closest('button, a') || !!r.querySelector('button, a') || typeof r.onclick === 'function', named: r.closest('[data-fragment]')?.dataset.fragment ?? null }})(document.querySelector({selector:?}))"
        )
    };
    let shoot = |b: &mut crate::browser::Browser, name: &str, refill: &str, ready: &str| -> Result<()> {
        for (width, height, mobile) in [(1280, 800, false), (390, 844, true)] {
            b.viewport(&page, width, height, mobile)?;
            // the launcher fits its input on input alone: type again, and
            // shoot only once that search has answered
            b.eval(&page, refill)?;
            b.until(&page, &format!("!!document.querySelector({ready:?})"), wait);
            for scheme in ["light", "dark"] {
                b.color_scheme(&page, scheme)?;
                std::thread::sleep(std::time::Duration::from_millis(400));
                let _ = b.screenshot(&page, &shots.join(format!("{name}-{width}-{scheme}.png")));
            }
        }
        b.color_scheme(&page, "light")?;
        b.viewport(&page, 1280, 800, false)
    };
    let shown = |row: &Value| row["label"] == "Past chat" && row["snippet"].as_str().is_some_and(|t| t.contains("departureend")) && row["opens"] == false && row["named"].is_null();

    // the launcher, opened from the sidebar
    b.eval(&page, "(document.getElementById('sidebar-new-chat')?.click(), true)")?;
    let open = b.until(&page, "document.getElementById('search-dialog').open", wait);
    let typed = fill("#workspace-search", "departureend");
    b.eval(&page, &typed)?;
    let found = open && b.until(&page, "!!document.querySelector('#search-results .search-retained .search-snippet')", wait);
    let launcher = b.eval(&page, &row_of("#search-results .search-retained"))?;
    s.ok("the launcher shows a left chat's received words as a past chat's snippet, with nothing to open", found && shown(&launcher), &launcher);
    shoot(&mut b, "launcher-retained", &typed, "#search-results .search-retained .search-snippet")?;
    b.eval(&page, "(document.getElementById('search-dialog')?.dispatchEvent(new Event('cancel')), true)")?;
    b.until(&page, "!document.getElementById('search-dialog')?.open", wait);

    // History, searched by the same word
    b.click(&page, "#history-link")?;
    b.until(&page, "!!document.querySelector('.history-search input')?.offsetParent", wait);
    let typed = fill(".history-search input", "departureend");
    b.eval(&page, &typed)?;
    let listed = b.until(&page, "!!document.querySelector('.history-row[data-kind=\"retained\"] .search-snippet')", wait);
    let history = b.eval(&page, &row_of(".history-row[data-kind=\"retained\"]"))?;
    s.ok("History lists the same words as a past chat, with nothing to open", listed && shown(&history), &history);
    shoot(&mut b, "history-retained", &typed, ".history-row[data-kind=\"retained\"] .search-snippet")?;
    Ok(())
}
