//! The blessed chat template (`templates/chat`, docs/chat-records.md) in a
//! browser, against the stub image's scripted agent (`images/bridge`'s
//! `script` runtime) on a computer under `wrangler dev` with Docker.
//!
//! A person's computer runs an agent fragment that is in a chat whose files
//! are the template's. The page's own routes answer as the API's rules
//! say: an agent's name (`__people`), the members (`__members`), and an
//! editor's upload (`PUT __blob/<sha256>`). Then the owner, signed in on
//! the chat's page, types and presses Enter, and sees the agent's draft
//! live, then its reply; a tool step as a card, saying what it does by
//! its icon, which its verb names; the runtime's notices as quiet lines of
//! the turn, the one after its end too; a question asked to be answered in
//! words, the page waiting for their answer until they give it; an
//! approval card they
//! answer with its button, which another member sees but may not press;
//! a card of choices whose last is answered in words, typed on the card
//! and sent with Enter;
//! Stop, which ends a slow turn; a picture they attach, in their message
//! and as the chat's blob; a reply's file; the card a refused microphone
//! shows; a voice memo recorded from Chrome's fake microphone, sent as an
//! audio attachment and shown as a player, which the agent receives; the
//! mic in the shell's frame, lent by its person's one yes for every chat,
//! asked in the shell, which names the chat's origin. At a phone's width nothing scrolls
//! sideways. Screenshots (desktop light and dark, phone) stay in the run's
//! scratch (`chat/`).
//!
//! The chat runs the template's code from the platform's release
//! (decision 40), which its own repo cannot override, and that code's push
//! (docs/chat-records.md, Push): every agent reply starts its job, no
//! person's record does; while the owner's page is on screen nothing is
//! pushed to them, and once it is closed a reply reaches each of the
//! chat's people's subscriptions once (the push fake decrypts it), never
//! a tag that names no one; no one subscribes for another identity. In
//! the shell's frame its bell turns on alerts the shell holds, which a
//! reply reaches, and turns them off.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::computers::{agent_replies, turn_of, work_of, AGENT_JSON};
use super::jobs::{records, settle, started};
use super::signin::site_cookie;
use crate::api::{Api, Call, Reply, Socket};
use fragment_nip98::Keys;
use crate::browser::{Browser, Page};
use crate::Suite;

#[path = "chat_polish.rs"]
mod polish;

/// A start of the stub and its bridge's first follow (as the computers lane's).
const WAKE: Duration = Duration::from_secs(90);
/// A turn of the scripted agent, once awake, as a page sees it.
const TURN: Duration = Duration::from_secs(30);

/// `cond`, as a page's JavaScript, true within `TURN`.
fn shows(chrome: &mut Browser, page: &Page, cond: &str) -> bool {
    chrome.until(page, cond, TURN)
}

/// From now on, where the focus goes each time it leaves the composer's box
/// (FIN-1251), read with `FOCUS_LEFT`.
const WATCH_FOCUS: &str = "(() => { const t = document.getElementById('text'); window.__left = []; if (!t.__watched) { t.__watched = true; t.addEventListener('blur', (e) => window.__left.push(e.relatedTarget?.id || 'nothing')); } return true; })()";
/// Where the focus went since `WATCH_FOCUS`, and what holds it now:
/// `[[], "text"]` when it never left the box.
const FOCUS_LEFT: &str = "[window.__left, document.activeElement?.id]";

/// The message box while a card waits on its owner that no message answers
/// (buttons, or a code for the computer alone): its agent waits for them,
/// not works (FIN-353).
const WAITING_FOR_YOU: &str = "document.getElementById('text').placeholder.endsWith(' is waiting for you')";

/// A card's code for the computer alone (chat.js `computerField`), applied
/// to its field: masked by CSS, not a password field (which every password
/// manager offers to save: Paul, 2026-11-02), with each manager's hint to
/// leave it be, no name and no form history.
const MASKED_CODE: &str = "((f) => !!f && f.type === 'text' && getComputedStyle(f).webkitTextSecurity === 'disc' && !f.name && f.autocomplete === 'off' \
    && f.dataset.bwignore === 'true' && f.dataset['1pIgnore'] === 'true' && f.dataset.lpignore === 'true' && f.dataset.formType === 'other')";

/// A chat page whose first live socket is never answered (its upgrade held,
/// as a dropped connection or a phone's changing network leaves one: the
/// library dialled again only on a close, so the page waited for its hello
/// for good). Valid: the page closes it once it has waited past any healthy
/// open (`OPEN_WAIT_MS`, cell/client.mjs), dials again, has its hello, and
/// its composer is ready, its chat comes (the owner's newest message
/// shown), and every message of the owner's is shown once.
fn held_socket(s: &mut Suite, api: &Api, chrome: &mut Browser, owner: &Keys, chat: &str) -> Result<()> {
    // the open wait and its first backoff, jittered, and the new open
    let wait = Duration::from_secs(30);
    // The chat comes after the hello: the new socket's subscribe, from the
    // channel's cursor, then its page of records, drawn. Its newest message
    // of the owner's shown, that page is (a look as the hello came found
    // none drawn yet: runs 39667027692, 39679966640 and 39682770211).
    let me = api.identity(owner)?;
    let newest = records(api, owner, chat, "chat")
        .into_iter()
        .filter(|r| r["principal"] == me.as_str() && r["body"]["text"].is_string() && r["body"]["kind"].is_null())
        .filter_map(|r| r["seq"].as_i64())
        .max()
        .context("the owner has said something in the chat")?;
    let page = chrome.open_with_script(&api.site_url(chat, "__signin?return=/"), &crate::browser::hold_first_socket("/__live"))?;
    fit(chrome, &page, 1280, 860, false)?;
    let ready = chrome.until(
        &page,
        &format!("window.__heldSockets === 1 && window.__heldClosed === 1 && document.getElementById('say')?.dataset.ready === '1' && !!document.querySelector('.msg.user.mine[data-seq=\"{newest}\"]')"),
        wait,
    );
    let seen = chrome.eval(&page, "({ held: window.__heldSockets, closed: window.__heldClosed, ready: document.getElementById('say')?.dataset.ready ?? null, mine: [...document.querySelectorAll('.msg.user.mine[data-seq]')].map((m) => m.dataset.seq) })")?;
    let mine = strings_of(&seen["mine"]);
    let once = !mine.is_empty() && mine.iter().collect::<std::collections::BTreeSet<_>>().len() == mine.len();
    s.ok(
        "a page whose first live socket is never answered closes it once it has waited past any healthy open, dials again, and is ready, each of the owner's messages shown once",
        ready && once,
        &seen,
    );
    chrome.close(page)?;
    Ok(())
}

/// Counts a page's `__live` sockets from before its first script, each
/// with what it heard (`type`, or `type:channel`), in `__lives`; and the
/// first timer set for 11 s (the inline socket's deadline, the client's
/// opening wait: templates/chat/site/index.html), in `__deadline`, to be
/// run at once (`fn`), and whether it is still set (`live`).
const LIVES_WATCH: &str = "(() => { if (window !== window.top) return; window.__lives = []; window.__deadline = null; \
    const st = window.setTimeout, ct = window.clearTimeout; \
    window.setTimeout = (fn, ms, ...a) => { const id = st(fn, ms, ...a); if (ms === 11000 && !window.__deadline) window.__deadline = { id, fn, live: true }; return id; }; \
    window.clearTimeout = (id) => { if (window.__deadline?.id === id) window.__deadline.live = false; return ct(id); }; \
    window.WebSocket = new Proxy(window.WebSocket, { construct(target, args) { const ws = new target(...args); \
      if (String(args[0]).includes('/__live')) { const l = { ws, heard: [] }; window.__lives.push(l); \
        ws.addEventListener('message', (e) => { let m; try { m = JSON.parse(e.data); } catch { return; } l.heard.push(m.channel ? `${m.type}:${m.channel}` : m.type); }); } \
      return ws; } }); })();";

/// A chat's page asks for its live socket from its document's head
/// (templates/chat/site/index.html), so the handshake overlaps its modules'
/// waves, and the platform's client (`__fragment.js`) adopts it with what
/// it heard meanwhile. Method: the page's `__fragment.js` held, unsent,
/// until it is asked for and that socket has said hello, then let
/// through. Valid: its socket heard its hello while the client was still
/// held; the page then is ready on that same socket, its chat in, one
/// socket dialled in all.
fn early_socket(s: &mut Suite, api: &Api, chrome: &mut Browser, chat: &str) -> Result<()> {
    let wait = Duration::from_secs(30);
    let page = chrome.open_with_script("about:blank", LIVES_WATCH)?;
    chrome.hold(&page, &["*/__fragment.js"])?;
    chrome.eval(&page, &format!("location.assign({}), true", serde_json::to_string(&api.site_url(chat, "__signin?return=/"))?))?;
    // the hello may come before chat.js does, so before it asks for the client
    let asked = s.eventually(wait, || chrome.held(&page).is_ok_and(|h| h.iter().any(|u| u.ends_with("/__fragment.js"))));
    let heard = chrome.until(&page, "window.__lives?.length === 1 && window.__lives[0].heard.includes('hello')", wait);
    let held = chrome.held(&page)?;
    let before = chrome.eval(&page, "({ lives: window.__lives, ready: document.getElementById('say')?.dataset.ready ?? null })")?;
    chrome.release(&page, false)?;
    let ready = chrome.until(&page, "document.getElementById('say')?.dataset.ready === '1' && window.__lives[0].heard.includes('subscribed:chat')", wait);
    let after = chrome.eval(&page, "({ lives: window.__lives.length, heard: window.__lives[0].heard.slice(0, 6), ready: document.getElementById('say')?.dataset.ready ?? null, unclaimed: window.__fragmentLive !== undefined, deadline: window.__deadline?.live ?? null })")?;
    s.ok(
        "a chat's page dials its live socket before its modules come, and its client claims it, with the hello it heard meanwhile: ready on that one socket, its bounds ended (no deadline left to close it), no socket left to claim",
        asked && heard && held.iter().any(|u| u.ends_with("/__fragment.js")) && before["ready"].is_null() && ready && after["lives"] == 1 && after["unclaimed"] == false && after["deadline"] == false,
        json!({ "asked": asked, "heard": heard, "held": held, "before": before, "ready": ready, "after": after }),
    );
    chrome.close(page)?;
    Ok(())
}

/// The inline socket unclaimed (templates/chat/site/index.html) is
/// bounded. Never claimed (the client's module never comes): at its
/// deadline (run at once here, `__deadline`) it is closed and let go, no
/// socket left to claim. Past its cap before the client comes (frames
/// put to it here, more than it keeps): closed and let go at once, and the
/// client, let through, dials a socket of its own and is ready on it,
/// never on a cut-short replay.
fn early_socket_bounds(s: &mut Suite, api: &Api, chrome: &mut Browser, chat: &str) -> Result<()> {
    let wait = Duration::from_secs(30);
    let url = serde_json::to_string(&api.site_url(chat, "__signin?return=/"))?;
    // never claimed
    let page = chrome.open_with_script("about:blank", LIVES_WATCH)?;
    chrome.block(&page, &["*/__fragment.js"])?;
    chrome.eval(&page, &format!("location.assign({url}), true"))?;
    let heard = chrome.until(&page, "window.__lives?.length === 1 && window.__lives[0].heard.includes('hello') && window.__deadline?.live === true && window.__fragmentLive !== undefined", wait);
    chrome.eval(&page, "(window.__deadline.fn(), true)")?;
    let gone = chrome.until(&page, "window.__lives[0].ws.readyState === WebSocket.CLOSED && window.__fragmentLive === undefined", wait);
    let lives = chrome.eval(&page, "window.__lives.length")?;
    s.ok(
        "a chat's page whose client never comes: its early socket, unclaimed past its deadline, is closed and let go, and nothing more is dialled",
        heard && gone && lives == 1,
        json!({ "heard": heard, "gone": gone, "lives": lives }),
    );
    chrome.close(page)?;
    // past its cap before the client comes
    let page = chrome.open_with_script("about:blank", LIVES_WATCH)?;
    chrome.hold(&page, &["*/__fragment.js"])?;
    chrome.eval(&page, &format!("location.assign({url}), true"))?;
    let asked = s.eventually(wait, || chrome.held(&page).is_ok_and(|h| h.iter().any(|u| u.ends_with("/__fragment.js"))));
    let heard = chrome.until(&page, "window.__lives?.length === 1 && window.__lives[0].heard.includes('hello') && window.__fragmentLive !== undefined", wait);
    chrome.eval(&page, "(() => { const ws = window.__lives[0].ws; for (let i = 0; i < 300; i++) ws.dispatchEvent(new MessageEvent('message', { data: JSON.stringify({ type: 'presence', id: `p${i}`, data: null }) })); return true; })()")?;
    let overflowed = chrome.until(&page, "window.__fragmentLive === undefined && window.__lives[0].ws.readyState >= WebSocket.CLOSING", wait);
    chrome.release(&page, false)?;
    let ready = chrome.until(&page, "document.getElementById('say')?.dataset.ready === '1' && window.__lives.length === 2 && window.__lives[1].heard.includes('subscribed:chat')", wait);
    let after = chrome.eval(&page, "({ lives: window.__lives.length, first: window.__lives[0].ws.readyState, second: window.__lives[1]?.ws.readyState ?? null })")?;
    s.ok(
        "past its cap before the client comes, the early socket is closed and let go at once, and the client dials a socket of its own and is ready on it",
        asked && heard && overflowed && ready && after["lives"] == 2 && after["second"] == 1,
        json!({ "asked": asked, "heard": heard, "overflowed": overflowed, "ready": ready, "after": after }),
    );
    chrome.close(page)?;
    Ok(())
}

/// Watches a page from before its script runs: each composer placeholder
/// it sets and each working line it draws (`__said`), and `__drawn` once
/// its chat and work backlogs are in (each channel's last `subscribed`)
/// and two frames are drawn after.
const LOAD_WATCH: &str = "(() => { if (window !== window.top) return; window.__said = []; window.__drawn = false; const done = new Set(); \
    new MutationObserver((ms) => { for (const m of ms) { if (m.type === 'attributes' && m.target.id === 'text') window.__said.push(m.target.getAttribute('placeholder')); \
      for (const n of m.addedNodes) if (n.classList?.contains('working')) window.__said.push(`line: ${n.textContent}`); } }).observe(document, { subtree: true, childList: true, attributes: true, attributeFilter: ['placeholder'] }); \
    window.WebSocket = new Proxy(window.WebSocket, { construct(target, args) { const ws = new target(...args); ws.addEventListener('message', (e) => { \
      let m; try { m = JSON.parse(e.data); } catch { return; } \
      if (m.type !== 'subscribed' || m.more || done.has(m.channel)) return; done.add(m.channel); \
      if (done.has('chat') && done.has('work')) requestAnimationFrame(() => requestAnimationFrame(() => { window.__drawn = true; })); }); return ws; } }); })();";

/// The chat's bundle (`chat.<hash>.js`), which its built page runs and
/// names (crates/templates/bundle.rs).
fn chat_bundle() -> &'static str {
    fragment_templates::BUILT.iter().find_map(|(at, p)| (*at == "chat").then(|| p.strip_prefix("site/")).flatten().filter(|p| p.starts_with("chat.") && p.ends_with(".js"))).expect("the chat's page is built")
}

/// An idle chat's page says nothing of a turn running as it loads. Its
/// backlogs come a record at a time, and a page that drew what it had so
/// far said, for a moment, that its agent was working or waited on an
/// answer, for turns long ended (24 of 30 loads; the shell's roster check
/// read it so, FIN-220). Method: the chat's turns all ended, then five
/// loads, each watched from before its script runs until its backlogs are
/// in and drawn.
fn loads_idle(s: &mut Suite, api: &Api, chrome: &mut Browser, owner: &Keys, chat: &str) -> Result<()> {
    let wait = Duration::from_secs(30);
    let work = || {
        api.signed(owner, "GET", &format!("/api/f/{chat}/channels/work?before={}&limit=1000", i64::MAX), None)
            .ok()
            .and_then(|r| r.body["records"].as_array().cloned())
            .unwrap_or_default()
    };
    let idle = s.eventually(TURN, || {
        let w = work();
        let ended = |turn: &Value| w.iter().any(|r| r["body"]["kind"] == "turn.end" && r["body"]["turn"] == *turn);
        w.iter().filter(|r| r["body"]["kind"] == "turn.start").all(|r| ended(&r["body"]["turn"]))
    });
    let mut said = Vec::new();
    let mut drawn = true;
    for _ in 0..5 {
        let page = chrome.open_with_script(&api.site_url(chat, "__signin?return=/"), LOAD_WATCH)?;
        drawn &= chrome.until(&page, "window.__drawn === true && document.getElementById('say')?.dataset.ready === '1'", wait);
        said.push(chrome.eval(&page, "window.__said")?);
        chrome.close(page)?;
    }
    let running = |p: &Value| p.as_str().is_some_and(|t| t.contains(" is working") || t.starts_with("Your answer for") || t.starts_with("line: "));
    let told: Vec<&Value> = said.iter().filter_map(Value::as_array).flatten().filter(|p| running(p)).collect();
    s.ok(
        "an idle chat's page says nothing of a turn running as it loads (its agent working, or waiting on an answer): five loads, each watched until its backlogs are drawn",
        idle && drawn && told.is_empty(),
        json!({ "idle": idle, "drawn": drawn, "told": told, "said": said }),
    );
    Ok(())
}

/// The chat's page whose script does not come, in the shell's frame (the
/// frame was blank, with nothing to press): after a while it says it is
/// still loading, with a reload of its own page, in its frame. Valid: a
/// chat that loads never says it (its script draws the page, and the line
/// goes with what was there). Its bundle (`chat.<hash>.js`, the one script
/// its built page runs: crates/templates/bundle.rs) refused (the frame's own
/// requests) and the frame loaded again: nothing for a while, then "Still
/// loading… Reload", the link to the frame's own page; its Reload, the
/// script let through, loads the chat again in its frame, and the shell
/// around it stays as it was (not reloaded).
fn still_loading_in_frame(s: &mut Suite, api: &Api, chrome: &mut Browser, chat: &str) -> Result<()> {
    let wait = Duration::from_secs(30);
    let line = "document.getElementById('still-loading')";
    let ready = format!("document.getElementById('say')?.dataset.ready === '1' && !{line}");
    let shell = chrome.open(&format!("{}/", api.base))?;
    chrome.viewport(&shell, 1280, 860, false)?;
    let row = format!("#chats [data-key={}] .chat-open", js(&format!("chat:{chat}")));
    let listed = chrome.until(&shell, &format!("!document.getElementById('layout').hidden && !!document.querySelector({})", js(&row)), wait);
    chrome.eval(&shell, &format!("(document.querySelector({})?.click(), window.__shellStays = true, true)", js(&row)))?;
    let framed = s.eventually(wait, || chrome.eval_in_frame(&shell, chat, &ready).ok() == Some(Value::Bool(true)));
    s.ok("the chat in the shell's frame loads, and never says it is still loading (its script drew the page, the line gone with what was there)", listed && framed, "");

    let frame = chrome.frame(chat)?;
    // A page navigation during release skew must never strand this pane
    // on raw JSON. Refuse the frame session lookup, then let it recover.
    if !api.signs_in_by_levers() {
        let skew = |times: u64| -> Result<()> {
            let r = api.unsigned("POST", "/api/test/registry", Some(&json!({ "skewFor": { "path": "/session", "times": times } })))?;
            anyhow::ensure!(r.status == 200, "setting release skew: {r}");
            Ok(())
        };
        skew(100)?;
        chrome.eval(&frame, "(location.reload(), true)")?;
        let updating = chrome.until(&frame, "document.body?.innerText.trim() === 'Updating — back in a moment'", wait);
        let styled = chrome.until(&frame, "document.body?.innerText.trim() === 'Updating — back in a moment' && getComputedStyle(document.body).display === 'flex'", wait);
        skew(0)?;
        let recovered = chrome.until(&frame, &ready, wait);
        let stays = chrome.eval(&shell, "window.__shellStays === true")?;
        s.ok("a framed chat shows Updating during release skew, styled under CSP, then reloads itself and recovers without reloading the shell", updating && styled && recovered && stays == true,
            json!({ "updating": updating, "styled": styled, "recovered": recovered, "shellStayed": stays }));
    }
    chrome.block(&frame, &["*/chat.*.js"])?;
    chrome.eval(&frame, "(location.reload(), true)")?;
    // (styled: its stylesheet in; before it a line is unstyled, which a
    // person never sees, as the page draws nothing until it has come)
    let styled = format!("!!{line} && getComputedStyle({line}).position === 'fixed'");
    let quiet = chrome.until(&frame, &format!("{styled} && getComputedStyle({line}).visibility === 'hidden'"), wait);
    let t0 = std::time::Instant::now();
    let shown = quiet && chrome.until(&frame, &format!("{styled} && getComputedStyle({line}).visibility === 'visible'"), wait);
    let after = t0.elapsed();
    let seen = chrome.eval(&frame, &format!("({{ said: {line}?.textContent ?? null, link: {line}?.querySelector('a')?.href ?? null, here: location.href }})"))?;
    s.ok(
        "its script refused, the chat's frame says nothing for a while, then \"Still loading… Reload\", the link to its own page",
        shown && after >= Duration::from_secs(8) && seen["said"] == "Still loading… Reload" && seen["link"] == seen["here"],
        json!({ "seen": seen, "afterMs": after.as_millis() as u64 }),
    );
    chrome.block(&frame, &[])?;
    // (a press, as a script's: with no line, a FAIL here, the checks after it made)
    chrome.eval(&frame, "(document.querySelector('#still-loading a')?.click(), true)")?;
    let back = chrome.until(&frame, &ready, wait);
    let stays = chrome.eval(&shell, "window.__shellStays === true")?;
    s.ok("its Reload, the script let through, loads the chat again in its frame, and the shell stays as it was", back && stays == true, json!({ "back": back, "stays": stays }));
    chrome.detach(frame)?;
    chrome.close(shell)?;
    Ok(())
}

/// The chat's mic in the shell's frame (FIN-615 PR 11): the shell lends it
/// only once its person says yes, in its one ask dialog, from a press on the
/// chat's mic; one yes for every chat of theirs, taken back from any chat's
/// ⋯ for all. A lent frame names the chat's own origin (a bare
/// `allow="microphone"` names its `src`'s, the platform's, which the
/// browser refused the chat's page without asking: PR 582). Valid: before
/// the yes, the frame navigates at once naming no microphone (no read of
/// the chat's status first); a press on the mic asks "Use your microphone in
/// chats?", whose Not now keeps nothing and records nothing; pressed again
/// (a release chat's ask is its own mic's press, never held after Not now),
/// it asks again, and Allow keeps the yes
/// on their row for this chat and their other, and makes the frame again
/// naming the chat's origin, where the chat is told it may record (Chrome's
/// fake, as a person's Allow) and a press records at once; the chat's ⋯ in
/// the sidebar says Turn off microphone (all chats), which takes the yes
/// back from both and makes the frame again, naming none; its next press
/// asks again. The ask and the item, shot into `shots`.
fn mic_in_frame(s: &mut Suite, api: &Api, chrome: &mut Browser, owner: &Keys, chat: &str, shots: &Path) -> Result<()> {
    let wait = Duration::from_secs(30);
    // their other chat, which the one yes lends too
    let other = s.named(api, owner, "chat-mic-other")?;
    let made = api.create_with(owner, json!({ "name": other, "template": "chat" }))?;
    anyhow::ensure!(made.status == 200, "making their other chat: {made}");
    s.owned(&made.body, owner);
    // their list's word on a chat's microphone
    let lent = |name: &str| -> Option<bool> {
        let r = api.signed(owner, "GET", "/api/fragments", None).ok()?;
        r.body["fragments"].as_array()?.iter().find(|f| f["name"] == name).map(|f| f["microphone"] == true)
    };
    let shell = chrome.open_watched(&format!("{}/", api.base))?;
    chrome.viewport(&shell, 1280, 860, false)?;
    let row = format!("#chats [data-key={}] .chat-open", js(&format!("chat:{chat}")));
    let listed = chrome.until(&shell, &format!("!document.getElementById('layout').hidden && !!document.querySelector({})", js(&row)), wait);
    // opened by a press of theirs in the shell
    if listed {
        chrome.click(&shell, &row)?;
    }
    let ready = "document.getElementById('say')?.dataset.ready === '1'";
    // a frame made again: the shell sets its policy as it sends it, and the
    // page it showed answers until the new one comes in its place, so that
    // page is marked first, and ready again is the new one's
    let mark_old = "(document.documentElement.dataset.old = '1', true)";
    let ready_new = format!("{ready} && document.documentElement.dataset.old !== '1'");
    let framed = listed && s.eventually(wait, || chrome.eval_in_frame(&shell, chat, ready).ok() == Some(Value::Bool(true)));
    let frame_of = js(&format!("iframe[data-fragment=\"{chat}\"]"));
    let allow_now = format!("document.querySelector({frame_of})?.allow ?? null");
    let allow = chrome.eval(&shell, &allow_now)?;
    if !framed {
        s.ok("in the shell's frame, the chat's mic asks its person in the shell, and once they allow it, records at once", false, json!({ "framed": false, "allow": allow }));
        return chrome.close(shell);
    }
    let origin_allow = json!(format!("clipboard-write {o}; microphone {o}", o = api.site_origin(chat)));
    // its clipboard lent at its own origin, the page it lands on (FIN-508)
    let unlent_allow = json!(format!("clipboard-write {}", api.site_origin(chat)));
    // its origin is the shell page's to know (its `fragment-origin` meta):
    // the frame names it in its policy and navigates, no status read first
    let chat_origin = api.site_origin(chat);
    let src = chrome.eval(&shell, &format!("document.querySelector({frame_of})?.src ?? null"))?;
    let asked: Vec<(String, String)> = chrome
        .watched(&shell)?
        .events
        .iter()
        .filter(|e| e["method"] == "Network.requestWillBeSent")
        .filter_map(|e| {
            let url = e["params"]["request"]["url"].as_str()?.to_string();
            let kind = e["params"]["type"].as_str().unwrap_or("").to_string();
            Some((url, kind))
        })
        .collect();
    let navigated = asked.iter().position(|(u, kind)| {
        u.contains(&format!("/auth/frame?name={chat}")) || (kind == "Document" && u.starts_with(&format!("{chat_origin}/")))
    });
    let direct_nav = src.as_str().is_some_and(|u| u.starts_with(&format!("{chat_origin}/")));
    let read_first = match navigated {
        Some(i) => asked[..i].iter().any(|(u, _)| u.contains(&format!("/api/f/{chat}/status"))),
        None => asked.iter().any(|(u, _)| u.contains(&format!("/api/f/{chat}/status"))),
    };
    s.ok(
        "before its person's yes, the shell's frame of a chat names no microphone in its policy, and navigates at once: no read of the chat's status first",
        allow == unlent_allow && lent(chat) == Some(false) && (navigated.is_some() || direct_nav) && !read_first,
        json!({ "allow": allow, "src": src, "navigated": navigated, "read_first": read_first }),
    );
    // what the shell answers its asks (for a failure's account)
    chrome.eval_in_frame(&shell, chat, "(addEventListener('message', (e) => { if (e.data?.fragment === 'microphone') document.body.dataset.micAnswer = JSON.stringify(e.data); }), true)")?;
    let why = |chrome: &mut Browser| -> Value {
        let shell_side = chrome.eval(&shell, &format!("({{ active: document.activeElement === document.querySelector({frame_of}) ? 'frame' : (document.activeElement?.id || document.activeElement?.tagName), activation: navigator.userActivation?.isActive }})")).unwrap_or_default();
        let frame_side = chrome.eval_in_frame(&shell, chat, "({ answer: document.body.dataset.micAnswer ?? null, record: !!document.getElementById('record') && !document.getElementById('record').hidden && !document.getElementById('record').disabled, banner: document.getElementById('banner').hidden ? null : document.getElementById('banner-text').textContent })").unwrap_or_default();
        json!({ "shell": shell_side, "frame": frame_side })
    };
    let recording = "document.getElementById('record').classList.contains('on')";
    // a press on its mic, as a hand makes it, in the frame, once a hand
    // could see it there: the chat's page drawn in the frame, then the
    // shell drawn around it. The frame is another site's, a process of its
    // own, and Chrome sends a press inside it only once the shell's drawing
    // says where it is; a press that came as the page said it was ready,
    // before it was drawn, went to the shell's <iframe> instead and asked
    // nothing (master's CI, 2026-12-21 and twice on 12-22)
    let drawn = "new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(() => r(true))))";
    let press_mic = |chrome: &mut Browser| -> Result<()> {
        chrome.eval_in_frame(&shell, chat, drawn)?;
        chrome.eval(&shell, drawn)?;
        let f = chrome.eval(&shell, &format!("(() => {{ const r = document.querySelector({frame_of}).getBoundingClientRect(); return [r.x, r.y]; }})()"))?;
        let b = chrome.eval_in_frame(&shell, chat, "(() => { const r = document.getElementById('record').getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; })()")?;
        let at = |i: usize| f[i].as_f64().unwrap_or(0.0) + b[i].as_f64().unwrap_or(0.0);
        chrome.click_at(&shell, (at(0), at(1)))
    };
    let dialog = "document.getElementById('ask-dialog')";
    let asking = format!("{dialog}.open && {dialog}.dataset.ask === {}", js(&format!("mic:{chat}")));
    press_mic(chrome)?;
    let asked = chrome.until(&shell, &asking, wait);
    let first = if asked { Value::Null } else { why(chrome) };
    if !asked {
        s.ok("a press on the chat's mic in the shell's frame asks its person, in the shell", false, &first);
        return chrome.close(shell);
    }
    let title = chrome.eval(&shell, "document.getElementById('ask-title').textContent")?;
    let buttons = chrome.eval(&shell, "[document.getElementById('ask-cancel').textContent, document.getElementById('ask-go').textContent]")?;
    chrome.click(&shell, "#ask-cancel")?;
    let closed = chrome.until(&shell, &format!("!{dialog}.open"), wait);
    std::thread::sleep(Duration::from_millis(500));
    let on = chrome.eval_in_frame(&shell, chat, recording)?;
    s.ok(
        "a press on the chat's mic in the shell's frame asks its person, in the shell, for every chat; Not now keeps nothing and records nothing",
        asked && title == "Use your microphone in chats?" && buttons == json!(["Not now", "Allow"]) && closed && lent(chat) == Some(false) && on == false,
        json!({ "asked": asked, "title": title, "buttons": buttons, "closed": closed, "recording": on }),
    );
    // pressed again: its own mic's press asks again (a release chat's is never held), and Allow
    press_mic(chrome)?;
    let again = chrome.until(&shell, &asking, wait);
    let armed = chrome.until(&shell, "!document.getElementById('ask-go').disabled", wait);
    shell_shots(chrome, &shell, shots, "mic-ask-chats", (1280, 860))?;
    chrome.eval_in_frame(&shell, chat, mark_old)?;
    chrome.click(&shell, "#ask-go")?;
    let relent = chrome.until(&shell, &format!("document.querySelector({frame_of})?.allow === {origin_allow}"), wait);
    let both = s.eventually(wait, || lent(chat) == Some(true) && lent(&other) == Some(true));
    let ready_again = relent && s.eventually(wait, || chrome.eval_in_frame(&shell, chat, &ready_new).ok() == Some(Value::Bool(true)));
    let told = chrome.eval_in_frame(&shell, chat, "navigator.permissions.query({ name: 'microphone' }).then((p) => p.state)")?;
    chrome.eval_in_frame(&shell, chat, "(document.getElementById('record').click(), true)")?;
    let started = s.eventually(wait, || chrome.eval_in_frame(&shell, chat, &format!("{recording} && !document.getElementById('recording').hidden && document.getElementById('mic-card').hidden")).ok() == Some(Value::Bool(true)));
    chrome.eval_in_frame(&shell, chat, "(document.getElementById('discard').click(), true)")?;
    let off = s.eventually(wait, || chrome.eval_in_frame(&shell, chat, &format!("!{recording}")).ok() == Some(Value::Bool(true)));
    s.ok(
        "Allow keeps the one yes on their row, for this chat and their other, and the shell makes the frame again naming the chat's own origin: the chat may use the microphone, and its mic records at once; the x lets it go",
        again && armed && relent && both && ready_again && told == "granted" && started && off,
        json!({ "again": again, "armed": armed, "relent": relent, "both": both, "told": told, "started": started, "off": off }),
    );
    // the chat's ⋯ in the sidebar: the yes taken back, from every chat
    let more = format!("document.querySelector({})", js(&format!("#chats [data-key=\"chat:{chat}\"] .row-more")));
    chrome.eval(&shell, &format!("({more}?.click(), true)"))?;
    let item = "[...document.querySelectorAll('[role=menuitem]')].find((b) => b.textContent.includes('Turn off microphone'))";
    let offered = chrome.until(&shell, &format!("!!{item}"), wait);
    let says = chrome.eval(&shell, &format!("{item}?.textContent.trim() ?? null"))?;
    shell_shots(chrome, &shell, shots, "mic-off-item", (1280, 860))?;
    // its item pressed in the same turn its menu is (re)opened: the shell
    // closes a menu on resize or blur, and the shots' viewport change
    // delivers its resize late, so a press in a later turn could find the
    // menu gone and do nothing (#1580's CI, twice)
    chrome.eval_in_frame(&shell, chat, mark_old)?;
    let pressed = chrome.eval(&shell, &format!("(() => {{ let i = {item}; if (!i || i.closest('[inert]')) {{ {more}?.click(); i = {item}; }} i?.click(); return !!i; }})()"))? == json!(true);
    let neither = s.eventually(wait, || lent(chat) == Some(false) && lent(&other) == Some(false));
    let unlent = chrome.until(&shell, &format!("document.querySelector({frame_of})?.allow === {}", unlent_allow), wait);
    let ready_again = unlent && s.eventually(wait, || chrome.eval_in_frame(&shell, chat, &ready_new).ok() == Some(Value::Bool(true)));
    press_mic(chrome)?;
    let asks_again = chrome.until(&shell, &asking, wait);
    chrome.click(&shell, "#ask-cancel")?;
    let shut = chrome.until(&shell, &format!("!{dialog}.open"), wait);
    s.ok(
        "the chat's ⋯ in the sidebar offers Turn off microphone (all chats) while lent, which takes the one yes back from both and makes the frame again, naming none; its next press asks again",
        offered && pressed && says.as_str().is_some_and(|t| t.ends_with("Turn off microphone (all chats)")) && neither && unlent && ready_again && asks_again && shut,
        json!({ "offered": offered, "pressed": pressed, "says": says, "neither": neither, "unlent": unlent, "asks again": asks_again }),
    );
    chrome.close(shell)?;
    Ok(())
}

/// The mic once the chat's access ends (Alex's review of PR 582): a page
/// whose chat is deleted (4004) while the browser is still asked whether
/// it may record. Valid: it neither asks for the microphone nor records
/// after: the answer that comes after starts nothing.
fn mic_after_access_ends(s: &mut Suite, api: &Api, chrome: &mut Browser, owner: &Keys) -> Result<()> {
    let wait = Duration::from_secs(30);
    let name = s.named(api, owner, "chat-mic-ends")?;
    let made = api.create_with(owner, json!({ "name": name, "template": "chat" }))?;
    anyhow::ensure!(made.status == 200, "making the chat whose access ends: {made}");
    s.owned(&made.body, owner);
    let ready = "document.getElementById('say')?.dataset.ready === '1' && !document.getElementById('record').hidden && !document.getElementById('record').disabled";
    // the page's asks for the microphone, counted
    let counted = "(() => { window.__asked = 0; const real = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices); navigator.mediaDevices.getUserMedia = (c) => { window.__asked += 1; return real(c); }; return true; })()";
    let after = "({ card: !document.getElementById('mic-card').hidden, asked: window.__asked, on: document.getElementById('record').classList.contains('on'), said: document.getElementById('banner').hidden ? null : document.getElementById('banner-text').textContent })";

    // the owner's page, the browser still asked, the chat deleted
    let page = chrome.open(&api.site_url(&name, "__signin?return=/"))?;
    let up = chrome.until(&page, ready, wait);
    chrome.eval(&page, counted)?;
    chrome.eval(&page, "(navigator.permissions.query = () => new Promise((answer) => { window.__answer = answer; }), true)")?;
    chrome.eval(&page, "(document.getElementById('record').click(), true)")?;
    let asking = chrome.until(&page, "typeof window.__answer === 'function'", wait);
    let deleted = api.signed(owner, "DELETE", &format!("/api/f/{name}"), None)?;
    let closed = chrome.until(&page, "document.getElementById('banner-text')?.textContent === 'This chat was deleted.'", wait);
    chrome.eval(&page, "(window.__answer?.({ state: 'granted' }), true)")?;
    std::thread::sleep(Duration::from_secs(1));
    let seen = chrome.eval(&page, after)?;
    s.ok(
        "its chat deleted (4004) while the browser is asked whether it may record, the answer that comes after starts nothing: no microphone, no memo",
        up && asking && deleted.status == 200 && closed && seen["card"] == false && seen["asked"] == 0 && seen["on"] == false,
        json!({ "up": up, "asking": asking, "deleted": deleted.status, "closed": closed, "seen": seen }),
    );
    chrome.close(page)?;
    Ok(())
}

/// A chat page left open whose person signed out elsewhere (Austin,
/// 2026-10-25: in Firefox a new chat's page stayed empty for minutes, even
/// after a reload, while his phone opened it; a page in another tab whose
/// session had ended dialled its socket again every half minute, each
/// refused (401), and Firefox holds back every socket to the same address
/// and path, `/__live` for every fragment, for up to a minute after each
/// refusal). Its socket, asked again who it is, is closed to reconnect
/// (4001), and the one it dials then names no one who may see the chat.
/// Valid: that socket is opened and closed at once, for good (4003), not
/// refused by a status the page cannot read: the page says its access
/// changed and dials no more. A socket that names no page (the CLI's) is
/// still refused by its status (401).
fn signed_out_page(s: &mut Suite, api: &Api, chrome: &mut Browser, owner: &Keys) -> Result<()> {
    let wait = Duration::from_secs(30);
    let name = s.named(api, owner, "chat-signed-out")?;
    let made = api.create_with(owner, json!({ "name": name, "template": "chat" }))?;
    anyhow::ensure!(made.status == 200, "making the chat whose page signs out: {made}");
    s.owned(&made.body, owner);
    let member = api.person()?;
    let shared = api.share(&name, &api.identity(&member)?, "editor")?;
    anyhow::ensure!(shared.status == 200, "sharing it with the member: {shared}");
    let session = api.sign_in(&Api::email_of(&member))?;
    let site = format!("fragment_site={}", site_cookie(api, &session, &name)?);

    // the member's page, open, its dials of `__live` counted from here
    let elsewhere = chrome.another_context()?;
    chrome.set_cookie_in(&elsewhere, &format!("{}/", api.base), "fragment_session", &session)?;
    let page = chrome.open_in(&elsewhere, &api.site_url(&name, "__signin?return=/"))?;
    let up = chrome.until(&page, "document.getElementById('say')?.dataset.ready === '1'", wait);
    let counted = "(() => { window.__dials = 0; const Real = WebSocket; window.WebSocket = class extends Real { constructor(url, ...rest) { super(url, ...rest); if (String(url).includes('/__live')) window.__dials += 1; } }; return true; })()";
    chrome.eval(&page, counted)?;

    // signed out elsewhere: the platform session ends, and every site session made from it
    let ended = api.unsigned("POST", "/api/test/registry", Some(&json!({ "signins": { "expireSession": session } })))?;
    anyhow::ensure!(ended.status == 200, "ending the member's session: {ended}");
    let own_page = match Socket::on_host(api, &name, "__live", None, Some(&site), Some(&api.site_origin(&name))) {
        Ok(mut socket) => match socket.next() {
            Ok(frame) => format!("opened: {frame}"),
            Err(e) => format!("{e:#}"),
        },
        Err(e) => format!("refused: {e:#}"),
    };
    s.ok("a page's socket whose person signed out is opened and closed for good (4003), not refused by a status its page cannot read", own_page == "closed 4003", &own_page);
    let unnamed = match Socket::on_host(api, &name, "__live", None, Some(&site), None) {
        Ok(_) => "opened".to_string(),
        Err(e) => format!("refused: {e:#}"),
    };
    s.ok("a socket that names no page is still refused by its status (members only: 401)", unnamed.contains("401"), &unnamed);

    // the open page's socket asked again who it is (a test lever ages the
    // check), at its next frame: the member typing
    let aged = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "age-live", "ms": fragment_proto::limits::LIVE_IDENTITY_MS })))?;
    chrome.eval(&page, "(() => { const t = document.getElementById('text'); t.value = 'still here?'; t.dispatchEvent(new Event('input')); return true; })()")?;
    let told = chrome.until(&page, "document.getElementById('banner-text')?.textContent === 'Your access to this chat changed: reload the page.'", wait);
    // past the library's first waits (half to one and a half of 1 s, then 2 s): it would have dialled again
    std::thread::sleep(Duration::from_secs(5));
    let seen = chrome.eval(&page, "({ dials: window.__dials, said: document.getElementById('banner').hidden ? null : document.getElementById('banner-text').textContent })")?;
    s.ok(
        "the open page, asked again who it is, dials once more, is closed for good (4003), says its access changed, and dials no more",
        up && aged.status == 200 && told && seen["dials"] == 1,
        json!({ "up": up, "aged": aged.status, "told": told, "seen": seen }),
    );
    chrome.close(page)?;
    Ok(())
}

/// The shell as it shows now, into `shots` as `<name>-<width>-<scheme>.png`:
/// at a desktop's width and a phone's, light and dark; left light at
/// `back`, a desktop's, as it was.
pub(super) fn shell_shots(chrome: &mut Browser, page: &Page, shots: &Path, name: &str, back: (u32, u32)) -> Result<()> {
    for (width, height, phone) in [(1280, 860, false), (390, 844, true)] {
        chrome.viewport(page, width, height, phone)?;
        for scheme in ["light", "dark"] {
            chrome.color_scheme(page, scheme)?;
            std::thread::sleep(Duration::from_millis(300));
            chrome.screenshot(page, &shots.join(format!("{name}-{width}-{scheme}.png")))?;
        }
    }
    chrome.color_scheme(page, "light")?;
    chrome.viewport(page, back.0, back.1, false)
}

/// The mic's card as shown (`kind`: "denied"), light and dark, into the
/// run's screenshots; the page left light, as it starts.
fn mic_card_shots(chrome: &mut Browser, page: &Page, shots: &Path, kind: &str) -> Result<()> {
    for scheme in ["light", "dark"] {
        chrome.color_scheme(page, scheme)?;
        chrome.screenshot(page, &shots.join(format!("mic-card-{kind}-{scheme}.png")))?;
    }
    chrome.color_scheme(page, "light")
}

/// Whether the drafts a page saw streamed the reply: each the whole text
/// so far, a beginning of the reply (the last may be all of it: its final
/// frame can show before the reply replaces it), and at least one only a
/// part of it, as it was written.
fn streamed(drafts: &Value, reply: &str) -> bool {
    let drafts: Vec<&str> = drafts.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    drafts.iter().all(|t| reply.starts_with(t)) && drafts.iter().any(|t| t.len() < reply.len())
}

/// A JSON array's strings.
fn strings_of(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect()
}

/// The page's viewport made `width`×`height` (a phone's when `mobile`),
/// and waited for until the chat fits it. The chat is as tall as the
/// visual viewport, from that viewport's `resize` (chat.js `fitViewport`,
/// `--viewport-height`), which comes a frame or more after the change;
/// until it does, the composer is where the old size put it, and a press
/// read from its box lands beside it (what was typed then went nowhere:
/// run 39542336296's "on a desktop Enter sends", a local run's "on a phone
/// too, Reply quotes").
fn fit(chrome: &mut Browser, page: &Page, width: u32, height: u32, mobile: bool) -> Result<()> {
    chrome.viewport(page, width, height, mobile)?;
    let fitted = format!(
        "innerWidth === {width} && Math.round(visualViewport.height) === {height} && document.documentElement.style.getPropertyValue('--viewport-height') === '{height}px'"
    );
    anyhow::ensure!(chrome.until(page, &fitted, TURN), "the chat fits {width}×{height}: {}", chrome.eval(page, "[innerWidth, visualViewport.height, document.documentElement.style.getPropertyValue('--viewport-height')]")?);
    Ok(())
}

/// A JS string literal.
fn js(s: &str) -> String {
    serde_json::to_string(s).expect("a string encodes")
}

/// Overlapping reads of a chat's older messages and their work, in a
/// browser (chat_polish.rs `history_overlaps`): a section of its own, so a
/// change there is proved in minutes, against the head before it too.
pub fn chat_history(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("chat-history", &[crate::Need::Fakes, crate::Need::Chrome, crate::Need::Levers]) {
        return Ok(());
    }
    let owner = api.person()?;
    let session = api.sign_in(&Api::email_of(&owner))?;
    let Some(mut chrome) = s.browser()? else {
        s.ok("Chrome is installed for the chat-history section (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    polish::first_page(s, api, &owner, &session, &mut chrome)?;
    polish::history_overlaps(s, api, &owner, &session, &mut chrome)?;
    polish::history_cursor(s, api, &owner, &session, &mut chrome)
}

pub fn chat(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("chat", &[crate::Need::Fakes, crate::Need::LocalDocker, crate::Need::Chrome, crate::Need::Levers]) {
        return Ok(());
    }
    let owner = api.person()?;
    let member = api.person()?;
    let r = api.signed(&owner, "POST", "/api/computers", Some(&json!({})))?;
    let computer = r.body["computer"].as_str().unwrap_or("").to_string();
    anyhow::ensure!(r.status == 200 && computer.starts_with("computer:"), "making the computer: {r}");

    // an agent fragment on the computer, and a chat on the blessed template
    let agent_name = s.named(api, &owner, "juniper")?;
    let agent = s.create(api, &owner, &agent_name)?;
    s.commit(&agent, &[("fragment.json", Some(AGENT_JSON))]);
    s.deploy(&agent);
    super::computers::members_only(api, &owner, &agent_name)?;
    let r = api.signed(&owner, "PUT", &format!("/api/computers/{computer}/agents/{agent_name}"), Some(&json!({})))?;
    let identity = r.body["agents"][0]["identity"].as_str().unwrap_or("").to_string();
    anyhow::ensure!(r.status == 200 && fragment_core::npub::is_identity(&identity), "assigning the agent: {r}");
    let chat_name = s.named(api, &owner, "talk")?;
    let r = api.create_with(&owner, json!({ "name": chat_name, "template": "chat" }))?;
    anyhow::ensure!(r.status == 200, "making the chat on the template: {r}");
    s.owned(&r.body, &owner);
    let made = r.body.clone();
    let r = api.signed(&owner, "PUT", &format!("/api/f/{chat_name}/members/{identity}"), Some(&json!({ "role": "editor" })))?;
    s.ok("the agent joins the chat on the template", r.status == 200, &r);
    // the platform tells the agent it joined (Paul, 2026-10-03), and wakes its computer
    let member_id = api.identity(&member)?;
    let r = api.share(&chat_name, &member_id, "viewer")?;
    anyhow::ensure!(r.status == 200, "adding a viewer: {r}");

    // ---- the template's code runs from the platform's release (decision 40): its push job
    let code = |api: &Api| api.status(&owner, &chat_name).map(|r| r.body["code"].clone()).unwrap_or_default();
    let installed = s.eventually(Duration::from_secs(20), || code(api)["operations"]["notify_reply"]["kind"] == "job");
    let files = api.signed(&owner, "GET", &format!("/api/f/{chat_name}/files"), None)?;
    let own: Vec<String> = files.body["files"].as_array().into_iter().flatten().filter_map(|f| f["path"].as_str().map(str::to_string)).collect();
    s.ok(
        "the chat runs the template's code from the release, its push job, with none in its own repo",
        installed && code(api)["error"].is_null() && !own.iter().any(|p| p == "app.mjs"),
        json!({ "code": code(api), "files": own }),
    );
    let triggers = api.signed(&owner, "GET", &format!("/api/f/{chat_name}/triggers"), None)?;
    s.ok(
        "its trigger starts the job for its agents' records alone",
        triggers.body["triggers"] == json!([{ "channel": "chat", "from": "agent", "run": "notify_reply", "paused": false }]),
        &triggers,
    );
    s.commit(&made, &[("app.mjs", Some(b"export class App { notify_reply() { return { pushed: 99 }; } }\n"))]);
    s.deploy(&made);
    let refused = s.eventually(Duration::from_secs(30), || code(api)["error"].as_str().is_some_and(|e| e.contains("carries no code of its own (app.mjs): fork it")));
    s.ok(
        "an app.mjs of the chat's own does not override the release's: it is refused, saying to fork, and the release's code stays",
        refused && code(api)["operations"]["notify_reply"]["kind"] == "job",
        code(api),
    );
    s.commit(&made, &[("app.mjs", None)]);
    s.deploy(&made);
    let back = s.eventually(Duration::from_secs(30), || code(api)["error"].is_null());
    s.ok("without it, the chat installs again from the release", back && code(api)["operations"]["notify_reply"].is_object(), code(api));

    // ---- the page's own routes, as a browser signed in there calls them
    let owner_session = api.sign_in(&Api::email_of(&owner))?;
    let member_session = api.sign_in(&Api::email_of(&member))?;
    let owner_site = format!("fragment_site={}", site_cookie(api, &owner_session, &chat_name)?);
    let member_site = format!("fragment_site={}", site_cookie(api, &member_session, &chat_name)?);
    let served = s.eventually(Duration::from_secs(20), || api.page(&chat_name, "", Some(&owner_site)).is_ok_and(|r| r.status == 200 && r.text.contains(&format!("\"./{}\"", chat_bundle()))));
    s.ok("the chat serves the template's page, built: it runs its bundle", served, "");
    let map = api.page(&chat_name, &format!("{}.map", chat_bundle()), Some(&owner_site))?;
    s.ok("even the chat's owner cannot fetch the bundle's private source map", map.status == 404, map.status);
    let label = fragment_proto::split_fragment_name(&agent_name).map_or("", |(l, _)| l).to_string();
    let r = api.page(&chat_name, &format!("__people?id={identity}"), Some(&owner_site))?;
    let profile = &r.body["profiles"][identity.as_str()];
    s.ok(
        "__people names an agent made from an agent fragment: its label, and its fragment",
        r.status == 200 && profile["kind"] == "agent" && profile["name"] == label.as_str() && profile["fragment"] == agent_name.as_str(),
        &r,
    );
    let r = api.page(&chat_name, "__members", Some(&owner_site))?;
    let listed = r.body["members"].as_array().cloned().unwrap_or_default();
    s.ok(
        "__members lists the chat's members, its agent among them",
        r.status == 200 && listed.iter().any(|m| m["principal"] == identity.as_str() && m["kind"] == "agent" && m["role"] == "editor"),
        &r,
    );
    let r = api.page(&chat_name, "__members", Some(&member_site))?;
    s.ok("a viewer lists them too", r.status == 200, &r);
    let r = api.page(&chat_name, "__members", None)?;
    s.ok("and no one who may not see the chat", r.status == 401, &r);
    let bytes = b"a page's upload".to_vec();
    let sha = hex::encode(Sha256::digest(&bytes));
    let put = |sha: &str, cookie: Option<&str>, extra: Vec<(&'static str, String)>| {
        api.call(Call { method: "PUT", url: api.site_url(&chat_name, &format!("__blob/{sha}")), body: Some(bytes.clone()), content_type: Some("text/plain"), cookie: cookie.map(str::to_string), extra, ..Call::default() })
    };
    let r = put(&sha, Some(&owner_site), vec![])?;
    s.ok("an editor's page uploads a blob at __blob/<sha256>", r.status == 200 && r.body["sha"] == sha.as_str() && r.body["stored"] == true, &r);
    let again = put(&sha, Some(&owner_site), vec![])?;
    s.ok("the same upload again stores nothing new", again.status == 200 && again.body["stored"] == false, &again);
    let r = api.page(&chat_name, &format!("__blob/{sha}"), Some(&owner_site))?;
    s.ok("and the page reads it there", r.status == 200 && r.bytes == bytes, &r);
    let wrong = hex::encode(Sha256::digest(b"something else"));
    let r = put(&wrong, Some(&owner_site), vec![])?;
    s.ok("bytes that are not what their hash says are refused", r.status == 400 && r.text.contains("hash to"), &r);
    let r = put(&sha, Some(&member_site), vec![])?;
    s.ok("a viewer may not upload", r.status == 403, &r);
    let r = put(&sha, None, vec![])?;
    s.ok("nor anyone not signed in", r.status == 401, &r);
    let other_page = vec![("sec-fetch-site", "same-site".to_string()), ("sec-fetch-mode", "cors".to_string()), ("sec-fetch-dest", "empty".to_string())];
    let r = put(&sha, Some(&owner_site), other_page)?;
    s.ok("another fragment's page cannot upload with the owner's cookie", r.status == 401, &r);

    // ---- awake, the guest follows the chat as the agent
    let r = api.signed(&owner, "POST", &format!("/api/computers/{computer}/wake"), Some(&json!({})))?;
    anyhow::ensure!(r.status == 200, "waking the computer: {r}");
    let subscribed = s.eventually(WAKE, || {
        api.signed(&owner, "GET", &format!("/api/f/{chat_name}/subscriptions"), None)
            .ok()
            .is_some_and(|r| r.body["subscriptions"].as_array().is_some_and(|l| l.iter().any(|x| x["wake"] == true && x["channel"] == "chat")))
    });
    s.ok("the computer's guest follows the chat", subscribed, "");

    // ---- push: each of the chat's people subscribes their own browser
    let owner_id = api.identity(&owner)?;
    let owner_push = s.name("chat-owner-push");
    let r = subscribe(s, api, &chat_name, &owner_site, &owner_id, &owner_push, 17)?;
    s.ok("the owner's page subscribes their browser, tagged with their identity", r.status == 200 && r.body["who"] == owner_id.as_str(), &r);
    let another = subscribe(s, api, &chat_name, &owner_site, &member_id, &s.name("chat-not-theirs"), 19)?;
    let agents = subscribe(s, api, &chat_name, &owner_site, &identity, &s.name("chat-agents-push"), 23)?;
    s.ok("no one subscribes for another identity, a person's or an agent's (403)", another.status == 403 && agents.status == 403, format!("{another} | {agents}"));

    let Some(mut chrome) = s.browser()? else {
        s.ok("Chrome is installed for the chat section (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let shots = s.dir("chat");
    chrome.set_cookie(&format!("{}/", api.base), "fragment_session", &owner_session)?;
    let page = chrome.open(&api.site_url(&chat_name, "__signin?return=/"))?;
    fit(&mut chrome, &page, 1280, 860, false)?;
    let ready = chrome.until(&page, "document.getElementById('say')?.dataset.ready === '1'", TURN);
    let role = chrome.eval(&page, "import('./__fragment.js').then((f) => f.me()).then((m) => m.role)").unwrap_or_default();
    s.ok("the owner, signed in on the chat's page, may write", ready && role == "owner" && chrome.eval(&page, "!document.getElementById('text').disabled")? == true, &role);
    let named = format!("document.title === {} && document.getElementById('text').placeholder === {}", js(&capital(&label)), js(&format!("Message {}", capital(&label))));
    s.ok("it names the chat by its agent, and the composer says whom it messages", shows(&mut chrome, &page, &named), chrome.eval(&page, "[document.title, document.getElementById('text').placeholder]")?);
    // drawn once its history is read, a moment after the composer is ready
    s.ok("a new chat shows its empty start", shows(&mut chrome, &page, "!!document.querySelector('.empty .agent-avatar.large')"), "");

    // the page notes every draft it shows, as a person would see them
    chrome.eval(
        &page,
        "(() => { window.__drafts = []; new MutationObserver(() => { for (const d of document.querySelectorAll('.msg.agent.streaming .md')) { const t = d.textContent; if (t && window.__drafts[window.__drafts.length - 1] !== t) window.__drafts.push(t); } }).observe(document.getElementById('messages'), { childList: true, subtree: true, characterData: true }); return true; })()",
    )?;
    // and, for each draft frame that changed a shown draft's text, what it
    // wrote anywhere else on the page (Untangle M4, FIN-453: a draft's next
    // text is drawn in its own node alone)
    chrome.eval(
        &page,
        "(() => { window.__draftWrites = []; new MutationObserver((records) => { const d = document.querySelector('.msg.agent.streaming'); if (!d) return; const inside = records.filter((r) => d.contains(r.target)).length; if (inside) window.__draftWrites.push(records.length - inside); }).observe(document.body, { childList: true, subtree: true, attributes: true, characterData: true }); return true; })()",
    )?;
    let say = |chrome: &mut Browser, text: &str| -> Result<()> {
        chrome.click(&page, "#text")?;
        chrome.type_text(&page, text)?;
        chrome.press(&page, "Enter", false)
    };
    let mine = |text: &str| format!("[...document.querySelectorAll('.msg.user.mine .bubble')].some((b) => b.textContent === {})", js(text));
    let replied = |text: &str| format!("[...document.querySelectorAll('.msg.agent:not(.streaming) .md')].some((m) => m.textContent.includes({}))", js(text));
    // The record of the owner's message `text`, waited for within TURN: the
    // page shows its own message as it posts it (`.sending`), before the
    // platform has answered the post and written its record, so a read
    // right after it shows may find none (as #456 found for a command's).
    let posted = |s: &Suite, text: &str| -> Value {
        let mut found = Value::Null;
        s.eventually(TURN, || {
            found = records(api, &owner, &chat_name, "chat").into_iter().find(|x| x["body"]["text"] == text).unwrap_or_default();
            !found.is_null()
        });
        found
    };

    // typed, Enter: the message, the agent's draft live, then its reply
    let first = "hello there, slowly";
    chrome.click(&page, "#text")?;
    chrome.type_text(&page, "hello there,")?;
    chrome.press(&page, "Enter", true)?;
    let lines = chrome.eval(&page, "document.getElementById('text').value")?;
    s.ok("Shift+Enter adds a line, and sends nothing", lines == "hello there,\n" && chrome.eval(&page, "document.querySelectorAll('.msg.user').length")? == 0, &lines);
    chrome.eval(&page, "(() => { const t = document.getElementById('text'); t.value = ''; t.dispatchEvent(new Event('input')); return true; })()")?;
    say(&mut chrome, first)?;
    s.ok("typed and sent with Enter, the message shows as the owner's", shows(&mut chrome, &page, &mine(first)), "");
    s.ok("and the composer is empty again", chrome.eval(&page, "document.getElementById('text').value")? == "", "");
    let sent = posted(s, first);
    s.ok("the page posted it to chat as the owner, `{text}`", sent["principal"] == api.identity(&owner).unwrap_or_default().as_str(), &sent);
    let answered = shows(&mut chrome, &page, &format!("{} && !document.querySelector('.msg.agent.streaming')", replied(first)));
    let reply = chrome.eval(&page, &format!("[...document.querySelectorAll('.msg.agent .md')].map((m) => m.textContent).find((t) => t.includes({})) ?? ''", js(first)))?;
    let reply = reply.as_str().unwrap_or("").to_string();
    let drafts = chrome.eval(&page, "window.__drafts")?;
    s.ok("the agent's draft shows live, as it writes", streamed(&drafts, &reply), json!({ "drafts": drafts, "reply": reply }));
    // the stub's slow reply: twenty drafts, 40 ms apart, sent at most every 250 ms
    let partials = drafts.as_array().into_iter().flatten().filter_map(Value::as_str).filter(|t| t.len() < reply.len()).count();
    let writes = chrome.eval(&page, "window.__draftWrites")?;
    s.ok("each draft frame shows its text, growing", partials >= 2, json!({ "drafts": drafts, "reply": reply }));
    s.ok("and writes nothing outside the draft's own node", writes.as_array().is_some_and(|w| !w.is_empty() && w.iter().all(|n| n == 0)), &writes);
    s.ok("then its reply replaces the draft", answered && reply.starts_with("echo:"), chrome.eval(&page, "document.getElementById('messages').innerText")?);
    s.ok("the agent's reply is under its name", chrome.eval(&page, &format!("[...document.querySelectorAll('.msg.agent .who')].every((w) => w.textContent === {})", js(&capital(&label))))? == true, "");

    // sent with the Send button, the composer keeps the focus as with Enter
    // (FIN-1251): a button that took it, then disabled, left nothing focused
    // while the message posted, and words dictated then went nowhere. Its
    // post held (as a slower network holds it), the box has the focus a
    // dictation app asks for, and words put in then (as the app pastes
    // them) stay once it is sent. The focus is read before the words go
    // in: DevTools' `insertText` put them in the box even while it had
    // lost the focus, which a dictation app does not.
    let pressed = "sent with the button";
    let at_once = "and dictated at once";
    chrome.click(&page, "#text")?;
    chrome.type_text(&page, pressed)?;
    chrome.eval(&page, WATCH_FOCUS)?;
    chrome.eval(&page, "(() => { const real = window.fetch; window.fetch = async (url, o) => { if (String(url).endsWith('__op/channels/chat')) { window.fetch = real; await new Promise((r) => { window.__letGo = r; }); } return real(url, o); }; return true; })()")?;
    chrome.click(&page, "#send")?;
    let held = shows(&mut chrome, &page, "typeof window.__letGo === 'function'");
    let meanwhile = chrome.eval(&page, "document.activeElement?.id ?? null")?;
    chrome.type_text(&page, at_once)?;
    chrome.eval(&page, "(window.__letGo?.(), true)")?;
    let went = shows(&mut chrome, &page, &format!("{} && {}", mine(pressed), replied(pressed)));
    // its post answered: Send takes the words left in the box again (the
    // reply may show before the post's answer, and a message said while it
    // is out goes nowhere)
    let settled = shows(&mut chrome, &page, "!document.getElementById('send').disabled");
    let kept = chrome.eval(&page, FOCUS_LEFT)?;
    let landed = chrome.eval(&page, "document.getElementById('text').value")?;
    s.ok("sent with the Send button, the message goes and the composer never loses the focus", went && kept == json!([[], "text"]), &kept);
    s.ok(
        "while Send's post is out, the composer has the focus, and words put in then stay in it once it is sent",
        held && meanwhile == "text" && settled && landed == at_once,
        json!({ "held": held, "meanwhile": meanwhile, "after": landed }),
    );
    chrome.eval(&page, "(() => { const t = document.getElementById('text'); t.value = ''; t.dispatchEvent(new Event('input')); return true; })()")?;

    // a tool step, as a card: what it does (its category's icon, its verb
    // the icon's name), then its arguments and what came of it; the words
    // the agent said before it are its reply, before the card and not in it
    say(&mut chrome, "tool please")?;
    let step = "[...document.querySelectorAll('details.tools .step[data-category=\"web\"]')].find((s) => s.querySelector('.step-args')?.textContent === 'tool please')";
    let words = "[...document.querySelectorAll('.msg.agent .md')].find((m) => m.textContent === 'Let me look.')?.closest('.msg')";
    let stepped = shows(&mut chrome, &page, &format!("!!{step} && !{step}.querySelector('.step-verb') && ['Searching the web', 'Searched the web'].includes({step}.querySelector('.step-name > svg[role=\"img\"]')?.getAttribute('aria-label')) && {step}.querySelector('.step-result')?.textContent.includes('3 results') && !!{words} && !{words}.closest('details') && !!({words}.compareDocumentPosition({step}) & Node.DOCUMENT_POSITION_FOLLOWING) && !{step}.closest('details').textContent.includes('Let me look.') && {}", replied("tool please")));
    s.ok("a tool step shows as a card before the reply, saying what it does by its icon (named \"Searched the web\") and its arguments (\"tool please\"), its result kept; the agent's words before it (\"Let me look.\") are its reply before the card, never in it", stepped, chrome.eval(&page, "document.getElementById('messages').innerText")?);
    // a tool call said before it runs (`turn.call`; the stub's slow one runs
    // two seconds): its card's live line, what it does and for how long,
    // under a head that says the turn works; its step then takes its place
    say(&mut chrome, "a slow tool please")?;
    let live = "[...document.querySelectorAll('details.tools .step.running')].find((s) => s.querySelector('.step-args')?.textContent === 'a slow tool please')";
    let running = shows(&mut chrome, &page, &format!("!!{live} && /^\\d+s$/.test({live}.querySelector('.step-since')?.textContent ?? '') && {live}.querySelector('.step-name > svg[role=\"img\"]')?.getAttribute('aria-label') === 'Searching the web' && !!{live}.closest('details.tools').querySelector('summary .step-dot') && !document.querySelector('.msg.working')"));
    let _ = chrome.screenshot(&page, &shots.join("desktop-call-running.png"));
    s.ok("a tool call said before it runs shows as its card's live line: what it does (its icon named \"Searching the web\"), and for how long, under a head saying the turn works", running, chrome.eval(&page, "[...document.querySelectorAll('details.tools')].at(-1)?.outerHTML ?? ''")?);
    let ran = "[...document.querySelectorAll('details.tools .step[data-category=\"web\"]')].filter((s) => s.querySelector('.step-args')?.textContent === 'a slow tool please')";
    let replaced = shows(&mut chrome, &page, &format!("{ran}.length === 1 && !{ran}[0].classList.contains('running') && !{ran}[0].querySelector('.step-since') && {ran}[0].querySelector('.step-result')?.textContent === '3 results' && {}", replied("a slow tool please")));
    s.ok("its step then takes its place: one line, done, its result kept", replaced, chrome.eval(&page, "document.getElementById('messages').innerText")?);
    let _ = chrome.screenshot(&page, &shots.join("desktop-call-ran.png"));

    // every card open, for the screenshots: what each step says
    let open_cards = "(() => { const cards = [...document.querySelectorAll('details.tools')]; cards.forEach((d) => (d.open = true)); cards.at(-1)?.scrollIntoView({ block: 'center' }); return true; })()";
    chrome.eval(&page, open_cards)?;
    let _ = chrome.screenshot(&page, &shots.join("desktop-step.png"));

    // a runtime's notices (as Hermes' inactivity warning or its review of
    // its memory, the one after the turn's end): quiet lines of the turn,
    // never a step nor the agent's words
    say(&mut chrome, "a notice please")?;
    let notice = |category: &str, text: &str| format!("[...document.querySelectorAll('.msg.notice.runtime.{category}')].some((n) => n.textContent === {} && n.querySelector('svg') && !n.closest('details'))", js(text));
    let noticed = shows(&mut chrome, &page, &format!("{} && {} && {}", notice("info", "Compressing context"), notice("memory", "Self-improvement review: Memory updated"), replied("a notice please")));
    let words = chrome.eval(&page, "[...document.querySelectorAll('.msg.agent .md, details.tools')].some((m) => /Self-improvement|Compressing/.test(m.textContent))")?;
    s.ok("a runtime's notices show as quiet lines of their turn, the one after its end too, never a step nor its words", noticed && words == false, chrome.eval(&page, "document.getElementById('messages').innerText")?);
    chrome.eval(&page, open_cards)?;
    chrome.eval(&page, "(() => { const s = document.getElementById('scroll'); s.scrollTop = s.scrollHeight; return true; })()")?;
    let _ = chrome.screenshot(&page, &shots.join("desktop-notices.png"));

    // a question the agent asks to be answered in words (as Hermes' clarify
    // asks one): no working line, but whose answer it waits for, and the
    // composer says what they type is it; their next message answers it
    say(&mut chrome, "name my plant, ask-me")?;
    let waits = "[...document.querySelectorAll('.msg.working.asked')].some((w) => w.textContent === 'Waiting for your answer') && !document.querySelector('.msg.working:not(.asked)')";
    let answer_here = format!("document.getElementById('text').placeholder === {}", js(&format!("Your answer for {}", capital(&label))));
    let asked = shows(&mut chrome, &page, &format!("{} && {waits} && {answer_here}", replied("What should I call it?")));
    s.ok(
        "asked in words, the page says it waits for the owner's answer, and the composer that what they type answers it",
        asked,
        chrome.eval(&page, "[document.getElementById('messages').innerText.slice(-300), document.getElementById('text').placeholder]")?,
    );
    let _ = chrome.screenshot(&page, &shots.join("desktop-asked.png"));
    // what they type is the answer, so no Steer is offered beside Send
    // while it waits (its menu has `steer`: `commands_queued_and_quotes`)
    chrome.click(&page, "#text")?;
    chrome.type_text(&page, "Sprout")?;
    let unsteered = chrome.eval(&page, &format!("[document.getElementById('steer').hidden, {answer_here}]"))?;
    s.ok("words typed while it waits for their answer offer no Steer", unsteered == json!([true, true]), &unsteered);
    chrome.press(&page, "Enter", false)?;
    let answered = shows(&mut chrome, &page, &format!("{} && !document.querySelector('.msg.asked') && !({answer_here})", replied("(told: Sprout)")));
    s.ok("their next message is the answer: the turn goes on with it, and nothing waits", answered, chrome.eval(&page, "document.getElementById('messages').innerText.slice(-300)")?);

    // an @mention: the composer offers the chat's agents, and the message is `to` the one picked
    chrome.click(&page, "#text")?;
    chrome.type_text(&page, &format!("@{}", &label[..3]))?;
    let offered = shows(&mut chrome, &page, &format!("!document.getElementById('mentions').hidden && document.getElementById('mentions').textContent === {}", js(&capital(&label))));
    chrome.press(&page, "Tab", false)?;
    chrome.type_text(&page, "are you there")?;
    let typed = chrome.eval(&page, "document.getElementById('text').value")?;
    s.ok("typing @ offers the chat's agents, and Tab picks one", offered && typed == format!("@{label} are you there").as_str(), &typed);
    chrome.press(&page, "Enter", false)?;
    let addressed = format!("@{label} are you there");
    s.ok("the agent answers it", shows(&mut chrome, &page, &replied(&addressed)), "");
    let r = records(api, &owner, &chat_name, "chat");
    let to = r.iter().find(|x| x["body"]["text"] == addressed.as_str()).map(|x| x["body"]["to"].clone()).unwrap_or_default();
    s.ok("its record is `to` the agent its @mention named", to == json!([identity]), &to);

    // an approval: a card with buttons for the owner, which a member sees but may not press
    say(&mut chrome, "approve this")?;
    let card = "document.querySelector('.prompt:not(.closed) button[data-option=\"once\"]')";
    s.ok("an approval shows as a card with its buttons, enabled for the owner", shows(&mut chrome, &page, &format!("{card} && !{card}.disabled")), chrome.eval(&page, "document.getElementById('messages').innerText")?);
    let waiting_here = format!("document.getElementById('text').placeholder === {}", js(&format!("{} is waiting for you", capital(&label))));
    s.ok("while its card waits, the message box says the agent waits for its owner", shows(&mut chrome, &page, &waiting_here), chrome.eval(&page, "document.getElementById('text').placeholder")?);
    let elsewhere = chrome.another_context()?;
    chrome.set_cookie_in(&elsewhere, &format!("{}/", api.base), "fragment_session", &member_session)?;
    let theirs = chrome.open_in(&elsewhere, &api.site_url(&chat_name, "__signin?return=/"))?;
    fit(&mut chrome, &theirs, 1280, 860, false)?;
    let seen = chrome.until(&theirs, "document.querySelectorAll('.prompt:not(.closed) .options button').length === 2", TURN);
    let pressable = chrome.eval(&theirs, "[...document.querySelectorAll('.prompt:not(.closed) .options button')].filter((b) => !b.disabled).length")?;
    let note = chrome.eval(&theirs, "document.querySelector('.prompt .prompt-note')?.textContent ?? ''")?;
    s.ok("another member sees the card, its buttons disabled, saying who may answer", seen && pressable == 0 && note.as_str().is_some_and(|n| n.contains("can answer")), json!({ "pressable": pressable, "note": note }));
    s.ok("and may not attach files (a blob is an editor's)", chrome.eval(&theirs, "document.getElementById('attach').disabled")? == true, "");
    s.ok("nor record a voice memo", chrome.eval(&theirs, "document.getElementById('record').disabled")? == true, "");
    chrome.click(&page, ".prompt:not(.closed) button[data-option=\"once\"]")?;
    let closed = shows(&mut chrome, &page, "document.querySelector('.prompt.closed .outcome.answered')?.textContent.startsWith('Allow once')");
    s.ok("its owner answers by clicking, and the card says how it closed", closed, chrome.eval(&page, "document.querySelector('.prompt')?.innerText")?);
    s.ok(
        "the turn goes on approved, and the message box waits no more",
        shows(&mut chrome, &page, &format!("{} && !({waiting_here})", replied("(approved)"))),
        chrome.eval(&page, "document.getElementById('text').placeholder")?,
    );
    let r = records(api, &owner, &chat_name, "chat");
    let answer = r.iter().find(|x| x["body"]["kind"] == "prompt_response").cloned().unwrap_or_default();
    let asked = records(api, &owner, &chat_name, "work").into_iter().find(|x| x["body"]["kind"] == "turn.prompt" && x["body"]["prompt"] == answer["body"]["prompt"]).unwrap_or_default();
    s.ok(
        "the page answered with a prompt_response for the card's option, naming the card's agent and turn, and its record (`answers`)",
        answer["body"]["option"] == "once" && answer["body"]["prompt"].is_string() && answer["body"]["agent"] == identity.as_str() && answer["body"]["turn"] == asked["body"]["turn"] && asked["principal"] == identity.as_str()
            && answer["body"]["answers"] == json!({ "channel": "work", "seq": asked["seq"] }),
        json!({ "answer": answer, "card": asked }),
    );
    s.ok("the member's card closes too", chrome.until(&theirs, "!!document.querySelector('.prompt.closed .outcome.answered')", TURN), "");
    chrome.close(theirs)?;

    // choices the agent asks (as Hermes' clarify asks them), the last
    // answered in words: typed on the card, sent with Enter (Paul on p5,
    // 2026-10-09: "'other' type your answer for questions doesn't work very well")
    say(&mut chrome, "choose a plant")?;
    let field = ".prompt:not(.closed) input[data-option=\"other\"]";
    let offered = shows(&mut chrome, &page, &format!("!!document.querySelector({0}) && !document.querySelector({0}).disabled", js(field)));
    let _ = chrome.screenshot(&page, &shots.join("desktop-choices.png"));
    s.ok("a card of choices offers the option answered in words as a field on the card", offered, chrome.eval(&page, "document.querySelector('.prompt:not(.closed)')?.innerText ?? null")?);
    if offered {
        chrome.click(&page, field)?;
        chrome.type_text(&page, "rosemary")?;
        chrome.press(&page, "Enter", false)?;
    }
    let closed = shows(&mut chrome, &page, "[...document.querySelectorAll('.prompt.closed .outcome.answered')].some((o) => o.textContent.startsWith('rosemary'))");
    s.ok("typed there and sent with Enter, the card closes saying what was answered", closed, chrome.eval(&page, "[...document.querySelectorAll('.prompt')].map((p) => p.innerText)")?);
    s.ok("and the agent has the words as the answer", shows(&mut chrome, &page, &replied("(chose: rosemary)")), chrome.eval(&page, "document.getElementById('messages').innerText")?);
    let r = records(api, &owner, &chat_name, "chat");
    let answer = r.iter().find(|x| x["body"]["kind"] == "prompt_response" && x["body"]["option"] == "other").cloned().unwrap_or_default();
    s.ok("the page answered with the option and its words, `{option, text}`", answer["body"]["text"] == "rosemary", &answer);
    let _ = chrome.screenshot(&page, &shots.join("desktop-choices-answered.png"));

    // the same card answered in the message box (Paul on production,
    // 2026-10-22: his typed reply stayed queued and the card open): the
    // composer says what they type answers it; sent, the card closes with
    // their words, the agent has them, and the message waits for nothing
    say(&mut chrome, "choose again")?;
    let open = shows(&mut chrome, &page, &format!("!!document.querySelector({}) && {answer_here}", js(field)));
    s.ok("a card that takes words open, the composer says what its owner types answers it", open, chrome.eval(&page, "document.getElementById('text').placeholder")?);
    say(&mut chrome, "thyme")?;
    let closed = shows(&mut chrome, &page, "[...document.querySelectorAll('.prompt.closed .outcome.answered')].some((o) => o.textContent.startsWith('thyme'))");
    s.ok("sent from the message box, it answers the card: the card closes saying the words", closed, chrome.eval(&page, "[...document.querySelectorAll('.prompt')].map((p) => p.innerText)")?);
    let ran_on = shows(&mut chrome, &page, &format!("{} && !document.querySelector('.prompt:not(.closed)') && !({answer_here})", replied("choose again (chose: thyme)")));
    let waits = chrome.eval(&page, "[...document.querySelectorAll('.msg.user.mine')].some((m) => m.querySelector('.bubble')?.textContent === 'thyme' && !!m.querySelector('.queued'))")?;
    let thyme = posted(s, "thyme");
    let own_turns = records(api, &owner, &chat_name, "work").iter().filter(|r| r["body"]["kind"] == "turn.start" && r["body"]["cause"]["seq"] == thyme["seq"]).count();
    s.ok("the turn goes on with them, and the message waits for nothing: never marked queued, no turn of its own", ran_on && waits == false && own_turns == 0, json!({ "queued": waits, "turns": own_turns }));

    // Stop: the send circle becomes Stop while the owner's turn runs. The
    // turn is the message's own (docs/chat-records.md): the page may still
    // show Stop for the turn before, whose end it has not heard yet, and a
    // click then stops nothing
    let slow = "slow, then stopped";
    // watched from before it is said, so nothing more comes between Stop
    // showing and its press: the stub's slow turn ends in about a second
    chrome.eval(&page, WATCH_FOCUS)?;
    say(&mut chrome, slow)?;
    let sent_at = |r: &Value| (r["body"]["text"] == slow).then(|| r["seq"].as_i64()).flatten();
    let mut seq = None;
    s.eventually(TURN, || {
        seq = records(api, &owner, &chat_name, "chat").iter().find_map(sent_at);
        seq.is_some()
    });
    let turn = turn_of(&agent_name, &chat_name, "chat", seq.unwrap_or(0));
    let stoppable = chrome.until(&page, &format!("(() => {{ const b = document.getElementById('stop'); return !b.hidden && !b.disabled && b.dataset.turn === {}; }})()", js(&turn)), TURN);
    s.ok("while the owner's turn runs, the send circle is Stop", stoppable && document_hidden(&mut chrome, &page, "send")?, &turn);
    chrome.click(&page, "#stop")?;
    let notice = shows(&mut chrome, &page, &format!("document.querySelector('.msg.notice.stopped[data-turn={}]') && document.getElementById('stop').hidden", js(&turn)));
    let kept = chrome.eval(&page, FOCUS_LEFT)?;
    s.ok("pressing Stop leaves the focus in the composer (FIN-1251)", kept == json!([[], "text"]), &kept);
    let ended = work_of(&records(api, &owner, &chat_name, "work"), &turn).iter().any(|r| r["body"]["kind"] == "turn.end" && r["body"]["outcome"] == "stopped");
    let full = agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).iter().any(|r| r["body"]["turn"] == turn.as_str());
    s.ok("clicking Stop stops the turn: it ends stopped, its answer never whole", notice && ended && !full, chrome.eval(&page, "document.getElementById('messages').innerText")?);
    let stop = records(api, &owner, &chat_name, "chat").into_iter().find(|r| r["body"]["kind"] == "stop").unwrap_or_default();
    s.ok("the page's Stop is a record naming the turn", stop["body"]["turn"] == turn.as_str(), &stop);

    // pictures the owner attaches: in their message, as the chat's blobs, and read by the agent
    let mut pictures = Vec::new();
    for (name, width, height) in [("picture.png", 960, 240), ("tall.png", 240, 960), ("square.png", 960, 960)] {
        let png = chrome.eval(
            &page,
            &format!("(() => {{ const c = document.createElement('canvas'); c.width = {width}; c.height = {height}; const g = c.getContext('2d'); const l = g.createLinearGradient(0, 0, {width}, {height}); l.addColorStop(0, '#a88bea'); l.addColorStop(1, '#62c8af'); g.fillStyle = l; g.fillRect(0, 0, {width}, {height}); return c.toDataURL('image/png').split(',')[1]; }})()"),
        )?;
        use base64::Engine;
        let bytes = base64::engine::general_purpose::STANDARD.decode(png.as_str().context("the canvas answered a data URL")?)?;
        let sha = hex::encode(Sha256::digest(&bytes));
        let path = shots.join(name);
        std::fs::write(&path, &bytes)?;
        pictures.push((name, bytes, sha, path));
    }
    let paths: Vec<&Path> = pictures.iter().map(|(_, _, _, path)| path.as_path()).collect();
    chrome.choose_files(&page, "#attachment-picker", &paths)?;
    s.ok("chosen files show as removable chips", shows(&mut chrome, &page, "[...document.querySelectorAll('#attachments .attachment-chip')].length === 3 && [...document.querySelectorAll('#attachments .attachment-chip')].every((c) => c.querySelector('.attachment-remove'))"), "");
    say(&mut chrome, "here is a picture")?;
    let images = "[...document.querySelectorAll('.msg.user.mine .attachment-image img')].filter((i) => ['picture.png', 'tall.png', 'square.png'].includes(i.alt))";
    let shown = format!("{images}.length === 3 && {images}.every((i) => i.complete && i.naturalWidth > 0)");
    s.ok("the message carries them, shown inline", shows(&mut chrome, &page, &shown), chrome.eval(&page, "document.getElementById('messages').innerHTML.slice(-600)")?);
    let picture = &pictures[0].1;
    let picture_sha = &pictures[0].2;
    let fetched = chrome.eval(&page, &format!("fetch('./__blob/{picture_sha}').then(async (r) => [r.status, r.headers.get('content-type'), (await r.arrayBuffer()).byteLength])"))?;
    s.ok("the page reads one back as the chat's blob, as uploaded", fetched == json!([200, "image/png", picture.len()]), &fetched);
    let blob = api.signed(&owner, "GET", &format!("/api/f/{chat_name}/blobs/{picture_sha}"), None)?;
    s.ok("the same bytes the API serves", blob.status == 200 && blob.bytes == *picture, blob.status);
    let carried = posted(s, "here is a picture")["body"]["attachments"].clone();
    let expected: Vec<Value> = pictures.iter().map(|(name, bytes, sha, _)| json!({ "sha256": sha, "size": bytes.len(), "type": "image/png", "name": name })).collect();
    s.ok("their record names the files as docs/chat-records.md does", carried == Value::Array(expected), &carried);
    s.ok("the agent read them", shows(&mut chrome, &page, &replied("[got 3: picture.png, tall.png, square.png]")), "");

    // a file past what the platform names (the page's hello's `limits`, the
    // fleet's own bound): refused before any upload, in its number
    let limits = chrome.eval(&page, "import('./__fragment.js').then((f) => f.me()).then((hello) => hello.limits)")?;
    let most = limits["uploadMaxBytes"].as_u64().unwrap_or(0);
    let big = shots.join("atlas.tiff");
    std::fs::File::create(&big)?.set_len(most + 1)?;
    chrome.choose_files(&page, "#attachment-picker", &[big.as_path()])?;
    let said = format!("atlas.tiff is over {} MB, the most a chat takes.", (most as f64 / 1e6).round());
    let refused = shows(&mut chrome, &page, &format!("!document.getElementById('banner').hidden && document.getElementById('banner-text').textContent === {} && !document.querySelector('#attachments .attachment-chip')", json!(said)));
    s.ok(
        "a file past the platform's bound (its hello's `limits`) is refused in its number, no chip made",
        // a hosted run's bound is its deployment's (a zone's), not this fleet's
        (s.hosted() || limits["uploadMaxBytes"] == crate::UPLOAD_MAX_BYTES) && limits["filesPerMessage"] == fragment_proto::limits::FILES_PER_MESSAGE && refused,
        json!({ "limits": limits, "banner": chrome.eval(&page, "document.getElementById('banner-text').textContent")? }),
    );
    chrome.click(&page, "#banner-dismiss")?;
    // and the page's own upload route refuses one past it, unread (413)
    let page_put = chrome.eval(&page, &format!("fetch('./__blob/' + '0'.repeat(64), {{ method: 'PUT', body: new Uint8Array({most} + 1), credentials: 'same-origin' }}).then((r) => r.status)"))?;
    s.ok("the page's upload route (`__blob`) refuses a file past the platform's bound (413)", page_put == 413, &page_put);

    // Large pictures keep their aspect ratio, capped at 240px and at the
    // message's available width; each wrapper's content box hugs its image.
    for (width, height, mobile) in [(1280, 860, false), (375, 812, true), (280, 812, true)] {
        fit(&mut chrome, &page, width, height, mobile)?;
        let geometry = chrome.eval(&page, &format!("(() => {{ const images = {images}; return {{ width: innerWidth, images: images.map((img) => {{ const box = img.closest('.attachment-image'); const message = img.closest('.msg'); const r = img.getBoundingClientRect(); const b = box.getBoundingClientRect(); const style = getComputedStyle(box); const left = parseFloat(style.borderLeftWidth); const right = parseFloat(style.borderRightWidth); const top = parseFloat(style.borderTopWidth); const bottom = parseFloat(style.borderBottomWidth); const available = message.clientWidth - left - right; const scale = Math.min(1, (240 - left - right) / img.naturalWidth, 240 / img.naturalHeight, available / img.naturalWidth); const expected = [img.naturalWidth * scale, img.naturalHeight * scale]; const hugs = Math.abs(box.clientWidth - r.width) <= 1 && Math.abs(box.clientHeight - r.height) <= 1; const inside = r.left >= b.left + left - 0.5 && r.right <= b.right - right + 0.5 && r.top >= b.top + top - 0.5 && r.bottom <= b.bottom - bottom + 0.5; return {{ name: img.alt, natural: [img.naturalWidth, img.naturalHeight], image: [r.width, r.height], wrapper: [b.width, b.height], expected, hugs, inside, sized: Math.abs(r.width - expected[0]) <= 1 && Math.abs(r.height - expected[1]) <= 1, large: img.naturalWidth > 240 || img.naturalHeight > 240 }}; }}) }}; }})()"))?;
        let fits = geometry["width"] == width && geometry["images"].as_array().is_some_and(|images| images.len() == 3 && images.iter().all(|image| image["hugs"] == true && image["inside"] == true && image["sized"] == true && image["large"] == true));
        s.ok(&format!("at {width}px, large wide, tall and square pictures fit their wrappers with no blank band or clipping"), fits, &geometry);
    }
    fit(&mut chrome, &page, 1280, 860, false)?;

    // a reply's file: a chip that downloads it
    say(&mut chrome, "draw me something")?;
    let chip = "[...document.querySelectorAll('.msg.agent a.attachment-name')].find((a) => a.textContent.includes('drawing.txt'))";
    s.ok("a reply's file shows as a chip", shows(&mut chrome, &page, chip), "");
    // no chip is no text: a FAIL below, the checks after it still made
    let drawing = chrome.eval(&page, &format!("(() => {{ const a = {chip}; return a ? fetch(a.getAttribute('href')).then((r) => r.text()) : null; }})()"))?;
    s.ok("which reads as the chat's blob", drawing.as_str().is_some_and(|t| t.contains("a drawing for")), &drawing);

    // a voice memo: the mic records (Chrome's fake microphone) and the message carries the clip
    let mic = "document.getElementById('record')";
    s.ok("an editor's composer has a mic", chrome.eval(&page, &format!("!{mic}.hidden && !{mic}.disabled"))? == true, "");
    let bubbles = |chrome: &mut Browser| chrome.eval(&page, "document.querySelectorAll('.msg.user.mine').length").ok().and_then(|v| v.as_u64()).unwrap_or(0);
    let before = bubbles(&mut chrome);
    // Chrome's fake microphone is allowed from its start (run 40070388501:
    // the page told `granted` recorded at once, and showed no card); a
    // person's browser would ask, so the page is told `prompt` (the fake
    // still answers the request yes, as a person's Allow)
    let origin = chrome.eval(&page, "location.origin")?.as_str().context("the chat's origin")?.to_string();
    chrome.set_permission(&origin, "microphone", "prompt")?;
    // on its own page (no shell to lend it), the first press asks the
    // browser at once: no card of the page's own first
    chrome.click(&page, "#record")?;
    let recording = format!("{mic}.classList.contains('on') && !document.getElementById('recording').hidden && !document.getElementById('discard').hidden");
    let on = shows(&mut chrome, &page, &format!("{recording} && document.getElementById('mic-card').hidden"));
    std::thread::sleep(Duration::from_millis(800));
    chrome.click(&page, "#discard")?;
    let off = shows(&mut chrome, &page, &format!("!{mic}.classList.contains('on') && document.getElementById('recording').hidden"));
    std::thread::sleep(Duration::from_millis(500));
    let why = if on && off {
        Value::Null
    } else {
        // what the page's microphone and composer said, for the failure
        chrome.eval(&page, "Promise.race([navigator.mediaDevices.getUserMedia({ audio: true }).then((s) => { s.getTracks().forEach((t) => t.stop()); return 'granted'; }, (e) => e.name), new Promise((r) => setTimeout(() => r('no answer in 5 s'), 5000))]).then((mic) => ({ mic, focused: document.hasFocus(), visible: document.visibilityState, banner: document.getElementById('banner').hidden ? null : document.getElementById('banner-text').textContent, record: document.getElementById('record').outerHTML.slice(0, 200) }))")?
    };
    s.ok("pressed, it asks the browser at once and records, quietly (the mic is its Stop, beside a clock), with no card first; the x lets the memo go, sending nothing", on && off && bubbles(&mut chrome) == before, json!({ "on": on, "off": off, "why": why }));
    // a microphone the browser refused: the card says where to allow it,
    // and its Okay closes it, recording nothing
    chrome.set_permission(&origin, "microphone", "denied")?;
    chrome.click(&page, "#record")?;
    let refused = format!(
        "(() => {{ const c = document.getElementById('mic-card'); return !c.hidden && document.getElementById('mic-card-title').textContent === 'Your browser needs microphone permissions' && !{mic}.classList.contains('on'); }})()"
    );
    let said = shows(&mut chrome, &page, &refused);
    mic_card_shots(&mut chrome, &page, &shots, "denied")?;
    chrome.click(&page, "#mic-card-go")?;
    let closed = shows(&mut chrome, &page, &format!("document.getElementById('mic-card').hidden && !{mic}.classList.contains('on')"));
    s.ok("a microphone the browser refused shows a card saying where to allow it, which Okay closes, recording nothing", said && closed, json!({ "said": said, "closed": closed }));
    // allowed, a press records at once
    chrome.set_permission(&origin, "microphone", "granted")?;
    chrome.click(&page, "#record")?;
    let ticking = shows(&mut chrome, &page, &format!("{recording} && document.getElementById('mic-card').hidden && document.getElementById('recording-time').textContent !== '0:00'"));
    s.ok("the microphone allowed, a press records at once, with no card", ticking, "");
    chrome.click(&page, "#text")?;
    chrome.type_text(&page, "a voice memo")?;
    chrome.click(&page, "#record")?;
    let memo_shown = "[...document.querySelectorAll('.msg.user.mine')].some((m) => m.querySelector('.attachment-audio audio[src^=\"./__blob/\"]') && m.textContent.includes('a voice memo'))";
    s.ok("pressed again, it sends the clip with what was typed, shown as a player", ticking && shows(&mut chrome, &page, memo_shown), chrome.eval(&page, "document.getElementById('messages').innerHTML.slice(-600)")?);
    let memo = posted(s, "a voice memo")["body"]["attachments"].clone();
    let memo_sha = memo[0]["sha256"].as_str().unwrap_or("").to_string();
    s.ok(
        "its record names the clip as an audio attachment, as the recorder made it",
        memo.as_array().is_some_and(|a| a.len() == 1) && memo[0]["type"] == "audio/webm" && memo[0]["name"] == "voice-memo.webm" && memo[0]["size"].as_u64().is_some_and(|n| n > 0),
        &memo,
    );
    let played = chrome.eval(&page, &format!("fetch('./__blob/{memo_sha}').then(async (r) => [r.status, r.headers.get('content-type'), (await r.arrayBuffer()).byteLength])"))?;
    s.ok("the page plays it from the chat's blob, served as audio", played == json!([200, "audio/webm", memo[0]["size"]]), &played);
    s.ok("the agent received it", shows(&mut chrome, &page, &replied("[got 1: voice-memo.webm]")), "");

    // what it looks like: desktop light and dark, and a phone's width with nothing sideways
    chrome.color_scheme(&page, "light")?;
    chrome.screenshot(&page, &shots.join("desktop-light.png"))?;
    chrome.color_scheme(&page, "dark")?;
    chrome.screenshot(&page, &shots.join("desktop-dark.png"))?;
    // the cards, further up
    chrome.eval(&page, "(() => { document.querySelector('.prompt')?.scrollIntoView({ block: 'center' }); return true; })()")?;
    chrome.screenshot(&page, &shots.join("desktop-dark-cards.png"))?;
    chrome.color_scheme(&page, "light")?;
    chrome.screenshot(&page, &shots.join("desktop-light-cards.png"))?;
    chrome.color_scheme(&page, "dark")?;
    fit(&mut chrome, &page, 375, 812, true)?;
    chrome.eval(&page, "(() => { const s = document.getElementById('scroll'); s.scrollTop = s.scrollHeight; return true; })()")?;
    std::thread::sleep(Duration::from_millis(300));
    let widths = chrome.eval(
        &page,
        "(() => { const s = document.getElementById('scroll'); return { inner: innerWidth, page: document.documentElement.scrollWidth, scroll: s.scrollWidth, client: s.clientWidth, composer: document.getElementById('say').getBoundingClientRect().right }; })()",
    )?;
    // a width the page did not answer is NaN, which fits nothing
    let w = |k: &str| widths[k].as_f64().unwrap_or(f64::NAN);
    let fits = w("page") <= w("inner") && w("scroll") <= w("client") && w("composer") <= w("inner");
    s.ok("at 375×812, nothing scrolls sideways", w("inner") == 375.0 && fits, &widths);
    chrome.screenshot(&page, &shots.join("phone-dark.png"))?;
    chrome.color_scheme(&page, "light")?;
    chrome.screenshot(&page, &shots.join("phone-light.png"))?;
    println!("      (screenshots in {})", shots.display());

    // nothing answered twice, and the computer goes back to sleep
    let turns: Vec<String> = records(api, &owner, &chat_name, "work").iter().filter(|r| r["body"]["kind"] == "turn.start").filter_map(|r| r["body"]["turn"].as_str().map(str::to_string)).collect();
    let once: std::collections::BTreeSet<&String> = turns.iter().collect();
    s.ok("every message the page sent was one turn (the one that answered a card, none)", turns.len() == 14 && once.len() == turns.len(), json!(turns));
    let first_turn = turn_of(&agent_name, &chat_name, "chat", sent["seq"].as_i64().unwrap_or(0));
    s.ok("the first of them the turn of the page's first message", turns.first() == Some(&first_turn), json!({ "first": first_turn, "turns": turns }));

    commands_queued_and_quotes(s, api, &mut chrome, &page, Owned { owner: &owner, member_session: &member_session, chat: &chat_name, identity: &identity, label: &label }, &shots)?;

    // files a record names stay past the grace period; an upload none names goes
    let blob = |sha: &str| api.signed(&owner, "HEAD", &format!("/api/f/{chat_name}/blobs/{sha}"), None).map(|r| r.status).unwrap_or(0);
    // a quiet fragment's poll pass, which collects, is a day off, and a
    // blob's grace a week: a test lever ages its blobs past it and brings the pass in
    let aged = || api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": chat_name, "op": "age-blobs" })));
    let collected = s.eventually(Duration::from_secs(30), || aged().is_ok_and(|r| r.status == 200) && blob(&sha) == 404);
    s.ok("an upload no record names is collected after the grace period", collected, blob(&sha));
    let named: Vec<String> = records(api, &owner, &chat_name, "chat")
        .iter()
        .flat_map(|r| r["body"]["attachments"].as_array().cloned().unwrap_or_default())
        .filter_map(|a| a["sha256"].as_str().map(str::to_string))
        .collect();
    let kept: Vec<(String, u16)> = named.iter().map(|sha| (sha.clone(), blob(sha))).collect();
    s.ok(
        "while the files the chat's records name stay (the picture, the agent's drawing, the voice memo)",
        collected && kept.len() >= 3 && kept.iter().all(|(_, status)| *status == 200),
        json!(kept),
    );

    // ---- push (docs/chat-records.md, Push): while the owner's page was on
    // screen, the agent's replies were not pushed to them
    let runs_ended = |s: &Suite| {
        let replies = agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).len();
        s.eventually(TURN, || {
            let runs = notify_runs(api, &owner, &chat_name);
            runs.len() == replies && runs.iter().all(|r| r["status"] == "succeeded")
        })
    };
    let ended = runs_ended(s);
    let runs = notify_runs(api, &owner, &chat_name);
    let replies = agent_replies(&records(api, &owner, &chat_name, "chat"), &identity);
    s.ok(
        "each agent reply started the chat's push job once, as the chat itself; no person's record started one",
        ended && runs.len() == replies.len() && runs.iter().all(|r| r["via"] == "channel" && r["trigger"] == "chat"),
        json!({ "runs": runs.len(), "replies": replies.len() }),
    );
    let looked = chrome.eval(&page, "document.visibilityState")?;
    let last = runs.first().and_then(|r| r["id"].as_i64()).unwrap_or(0);
    let last = settle(api, &owner, &chat_name, last, &["succeeded"], TURN);
    s.ok(
        "while the owner's page was on screen (`looking`), none was pushed to them: the job left them out",
        looked == "visible" && s.push.received(&owner_push).is_empty() && last["output"]["to"] == 1 && last["output"]["pushed"] == 0,
        json!({ "visibility": looked, "received": s.push.received(&owner_push), "last": last["output"] }),
    );

    // Native sharing is absent in headless Chrome; only the clipboard
    // boundary is captured so the actual reply button and fallback run.
    chrome.eval(&page, "(() => { Object.defineProperty(navigator, 'share', { configurable: true, value: undefined }); window.__copied = null; navigator.clipboard.writeText = async (text) => { window.__copied = text; }; const b = document.querySelector('.msg.agent .share'); window.__shareText = b.closest('.msg').querySelector('.md').textContent; b.click(); return true; })()")?;
    s.ok("sharing a reply falls back to copying its words in headless Chrome", shows(&mut chrome, &page, "typeof window.__copied === 'string' && window.__copied.length > 0 && document.querySelector('.msg.agent .share').getAttribute('aria-label') === 'Copied'"), chrome.eval(&page, "window.__copied")?);
    let cancelled = chrome.eval(&page, "import('./response-actions.js').then(async (a) => { window.__copied = null; Object.defineProperty(navigator, 'share', { configurable: true, value: async () => { throw new DOMException('Cancelled', 'AbortError'); } }); const result = await a.share({text: 'cancelled', title: 'Chat'}); return result === null && window.__copied === null; })")?;
    s.ok("cancelling a native share sheet is quiet and copies nothing", cancelled == true, "");
    let failed = chrome.eval(&page, "import('./response-actions.js').then(async (a) => { Object.defineProperty(navigator, 'share', { configurable: true, value: async () => { throw new Error('Unavailable'); } }); const result = await a.share({text: 'fallback', title: 'Chat'}); delete navigator.share; return result === 'Copied' && window.__copied === 'fallback'; })")?;
    s.ok("a failed native share falls back to copy too", failed == true, "");

    // renamed while its chat's page is open (its face's title, at once), the
    // agent is named so on that page, which no shell frames, as its next
    // turn ends (docs/chat-records.md, "Who is who")
    let r = api.signed(&owner, "PUT", &format!("/api/f/{agent_name}/face"), Some(&json!({ "title": "Juniper Renamed" })))?;
    anyhow::ensure!(r.status == 200, "renamed: {r}");
    chrome.front(&page)?;
    say(&mut chrome, "after your rename")?;
    let renamed = shows(
        &mut chrome,
        &page,
        &format!("{} && [...document.querySelectorAll('.msg.agent .who')].pop()?.textContent === 'Juniper Renamed' && document.getElementById('head-label').textContent === 'Juniper Renamed'", replied("after your rename")),
    );
    s.ok(
        "renamed while its chat's page is open, that page (no shell around it) names it so once its next turn ends",
        renamed,
        chrome.eval(&page, "({ by: [...document.querySelectorAll('.msg.agent .who')].pop()?.textContent, head: document.getElementById('head-label').textContent })")?,
    );

    // away from the chat (its page closed), a reply reaches each of its people once.
    // On celld, whose Workflows are cells of their own, a trigger's run comes
    // later: the rename's reply's push run ends first, while its page is open
    if s.on_celld() {
        runs_ended(s);
    }
    chrome.close(page)?;
    let member_push = s.name("chat-member-push");
    let anyone = s.name("chat-anyone-push");
    let mine = subscribe(s, api, &chat_name, &member_site, &member_id, &member_push, 29)?;
    let untagged = subscribe(s, api, &chat_name, &member_site, "everyone", &anyone, 31)?;
    s.ok("a viewer subscribes for themselves, and under a tag that names no one", mine.status == 200 && untagged.status == 200, format!("{mine} | {untagged}"));
    let said = "while I am away";
    let r = api.signed(&owner, "POST", &format!("/api/f/{chat_name}/channels/chat"), Some(&json!({ "id": "away-1", "body": { "text": said } })))?;
    anyhow::ensure!(r.status == 200, "posting while away: {r}");
    let answered = s.eventually(TURN, || agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).iter().any(|x| x["body"]["text"].as_str().is_some_and(|t| t.contains(said))));
    let reply = agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).into_iter().find(|x| x["body"]["text"].as_str().is_some_and(|t| t.contains(said))).unwrap_or_default();
    let pushed = s.eventually(TURN, || !s.push.received(&owner_push).is_empty() && !s.push.received(&member_push).is_empty());
    let ended = runs_ended(s);
    std::thread::sleep(super::computers::QUEUE_DRAIN);
    let text = reply["body"]["text"].as_str().unwrap_or("").to_string();
    // titled with its name as renamed above (job.people: its fragment's title)
    let want = json!({ "title": "Juniper Renamed", "body": text, "tag": chat_name, "url": "./" });
    s.ok(
        "away, the agent's reply is pushed once to each of the chat's people: its name, its words, the chat",
        answered && pushed && ended && text.chars().count() <= 120 && s.push.received(&owner_push) == [want.clone()] && s.push.received(&member_push) == [want.clone()],
        json!({ "want": want, "owner": s.push.received(&owner_push), "member": s.push.received(&member_push) }),
    );
    s.ok(
        "nothing for the person's own message or the reply's drafts, nor to a tag that names no person",
        s.push.received(&anyone).is_empty() && notify_runs(api, &owner, &chat_name).len() == agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).len(),
        json!({ "anyone": s.push.received(&anyone) }),
    );
    let r = api.op(&owner, &chat_name, "notify_reply", "by-hand", json!({ "channel": "chat", "record": reply }))?;
    let by_hand = settle(api, &owner, &chat_name, started(&r), &["succeeded", "held"], TURN);
    std::thread::sleep(super::computers::QUEUE_DRAIN);
    s.ok(
        "a member who runs the push job by hand pushes nothing: only its trigger's runs push",
        by_hand["status"] == "succeeded" && by_hand["output"]["pushed"] == 0 && s.push.received(&owner_push).len() == 1,
        &by_hand,
    );
    // its words before a tool call, said while it works, are a reply that
    // is not pushed (`interim`); its answer is
    let said = "tool please, while I am away";
    let r = api.signed(&owner, "POST", &format!("/api/f/{chat_name}/channels/chat"), Some(&json!({ "id": "away-2", "body": { "text": said } })))?;
    anyhow::ensure!(r.status == 200, "posting a tool turn while away: {r}");
    let answered = s.eventually(TURN, || agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).iter().any(|x| x["body"]["text"].as_str().is_some_and(|t| t.contains(said))));
    // every reply's run done (and the one by hand), the interim one's too
    let settled = s.eventually(TURN, || {
        let runs = notify_runs(api, &owner, &chat_name);
        runs.len() == agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).len() + 1 && runs.iter().all(|r| r["status"] == "succeeded")
    });
    std::thread::sleep(super::computers::QUEUE_DRAIN);
    let replies = agent_replies(&records(api, &owner, &chat_name, "chat"), &identity);
    let interim = replies.iter().filter(|x| x["body"]["interim"] == true).count();
    let bodies = |to: &str| s.push.received(to).iter().map(|p| p["body"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>();
    let (to_owner, to_member) = (bodies(&owner_push), bodies(&member_push));
    s.ok(
        "away, the agent's words before a tool call (an interim reply) are not pushed; its answer is, once to each of the chat's people",
        answered && settled && interim >= 1 && to_owner.len() == 2 && to_owner[1].contains(said) && to_member == to_owner,
        json!({ "owner": to_owner, "member": to_member, "interim": interim }),
    );
    // (a tab of its own, in front: after the push checks, which ask whether
    // the owner's page is on screen)
    held_socket(s, api, &mut chrome, &owner, &chat_name)?;
    early_socket(s, api, &mut chrome, &chat_name)?;
    early_socket_bounds(s, api, &mut chrome, &chat_name)?;
    loads_idle(s, api, &mut chrome, &owner, &chat_name)?;
    still_loading_in_frame(s, api, &mut chrome, &chat_name)?;
    mic_in_frame(s, api, &mut chrome, &owner, &chat_name, &shots)?;
    mic_after_access_ends(s, api, &mut chrome, &owner)?;
    signed_out_page(s, api, &mut chrome, &owner)?;

    polish::check(s, api, &owner, &owner_session, &mut chrome, &label)?;
    polish::working_card(s, api, &owner, &mut chrome, &identity, &agent_name)?;
    polish::helpers_bar(s, api, &owner, &mut chrome)?;
    polish::asked_outlasts_helpers(s, api, &owner, &mut chrome)?;
    polish::helpers_newest_past_the_window(s, api, &owner, &mut chrome)?;
    polish::calls_card(s, api, &owner, &mut chrome, &identity)?;
    polish::record_shapes(s, api, &owner, &owner_session, &mut chrome)?;
    polish::work_backfill(s, api, &owner, &owner_session, &mut chrome)?;
    polish::history_recovers(s, api, &owner, &owner_session, &mut chrome)?;
    polish::window(s, api, &owner, &owner_session, &mut chrome)?;
    polish::finished_card_times(s, api, &owner, &mut chrome)?;
    alerts_in_frame(s, api, &mut chrome, &owner, &owner_session, &member_session, &owner_site, &chat_name, &identity)?;
    card_to_computer(s, api, &mut chrome, &owner, &chat_name, &shots)?;
    claude_install(s, api, &mut chrome, &owner, &shots)?;
    codex_install(s, api, &mut chrome, &owner, &shots)?;
    antigravity_install(s, api, &mut chrome, &owner, &shots)?;
    // last: it restarts every object
    made_with_agent(s, api, &owner, &agent_name, &identity)?;

    std::thread::sleep(super::computers::QUEUE_DRAIN);
    api.signed(&owner, "POST", &format!("/api/computers/{computer}/sleep"), Some(&json!({})))?;
    Ok(())
}

/// FIN-353 PR 2: an answer for the computer. In the chat the shell frames,
/// the agent's card asks for a code its option takes on the computer alone
/// (the script's `code-card`); typed on the card and sent, the shell hands it
/// to the computer's `/answer/` page, unseen, and the turn has it: it says
/// how many characters it took, the card closes answered, and no record of
/// the chat holds what was typed. Screenshots for FIN-353.
fn card_to_computer(s: &mut Suite, api: &Api, chrome: &mut Browser, owner: &Keys, chat: &str, shots: &Path) -> Result<()> {
    let Some((shell, frame)) = framing_shell(s, api, chrome, chat, "")? else {
        s.ok("the shell frames the chat for its card that asks for a code", false, "");
        return Ok(());
    };
    chrome.click(&frame, "#text")?;
    chrome.type_text(&frame, "code-card")?;
    chrome.press(&frame, "Enter", false)?;
    let field = ".prompt:not(.closed) input[data-option=\"code\"]";
    let asked = chrome.until(&frame, &format!("{MASKED_CODE}(document.querySelector({0})) && !document.querySelector({0}).disabled", js(field)), TURN);
    let _ = chrome.screenshot(&shell, &shots.join("card-to-computer.png"));
    s.ok(
        "a card whose option is the computer's shows a masked field, not a password one (no password manager offers to keep it), saying it goes straight to the computer, and the message box does not answer it: it says the agent waits for them",
        asked
            && chrome.eval(&frame, "document.querySelector('.prompt:not(.closed) .prompt-note')?.textContent ?? ''")?.as_str().is_some_and(|n| n.contains("straight to your computer"))
            // and the message box is no answer to it (a message is a record)
            && shows(chrome, &frame, WAITING_FOR_YOU),
        json!({
            "card": chrome.eval(&frame, "document.querySelector('.prompt:not(.closed)')?.innerText ?? null")?,
            "field": chrome.eval(&frame, &format!("(() => {{ const f = document.querySelector({}); return f && [f.type, getComputedStyle(f).webkitTextSecurity, f.outerHTML]; }})()", js(field)))?,
            "placeholder": chrome.eval(&frame, "document.getElementById('text').placeholder")?,
        }),
    );
    if asked {
        chrome.click(&frame, field)?;
        chrome.type_text(&frame, "the-code-123")?;
        let _ = chrome.screenshot(&shell, &shots.join("card-to-computer-typed.png"));
        chrome.press(&frame, "Enter", false)?;
    }
    let took = chrome.until(&frame, "[...document.querySelectorAll('.msg.agent:not(.streaming) .md')].some((m) => m.textContent.includes('(took 12 characters)'))", TURN);
    let closed = chrome.until(&frame, "[...document.querySelectorAll('.prompt.closed .outcome.answered')].length > 0", TURN);
    let _ = chrome.screenshot(&shell, &shots.join("card-to-computer-answered.png"));
    let kept = ["chat", "work"].iter().flat_map(|c| records(api, owner, chat, c)).any(|r| r.to_string().contains("the-code-123"));
    s.ok(
        "sent from the card, the computer has it: the turn took its 12 characters, the card closed answered, and no record of the chat holds it",
        took && closed && !kept,
        json!({ "took": took, "closed": closed, "kept": kept }),
    );
    chrome.close(shell)?;
    Ok(())
}

/// What a Claude agent's turn asks with when Claude Code is not installed
/// (images/bridge/src/runtime/claude.rs, `INSTALL_ASK`).
/// `made_with_agent`'s checks, each skipped on a hosted run (its levers
/// are the fakes' and the node's).
const MADE_WITH_AGENT_CHECKS: [&str; 4] = [
    "an app made with its agent while its template cannot land (its seed the create's) is made, the agent an editor, and its computer is not told it joined: not at the answer, nor at the alarm's pass whose seed fails again",
    "a chat made with its agent then runs its template from the release: its computer is told it joined after the answer, once, after its install, and follows the chat's channel, its first commit still not landed",
    "across a restart of every object the app's notice waits; commits back, the alarm's seed that lands its template tells its computer, after it",
    "and the chat, with no file of its own, makes no repo and lands nothing at its alarm's pass (the release runs it), its computer told no more",
];

/// A fragment made with its agent in it (its create's `agent`, as the
/// shell's New chat makes one) while code.storage refuses commits: its
/// agent's computer is told it joined once the fragment's template is
/// installed (`fragment_core::seed::Stage::joins_wait`), never before. Told before, it would
/// find no channel to follow, take the notice as done, and look again only
/// at its rediscovery, minutes off (images/bridge `limits.rs`). Both
/// orders: an app's seed is its create's, and its template is installed
/// only by the seed that lands it, the alarm's, across a restart; a chat
/// runs its template from the release as its create answers
/// (`seed::Making::SeedsLater`), and is told then: its repo waits for its
/// first file, which a chat never has.
fn made_with_agent(s: &mut Suite, api: &Api, owner: &Keys, agent: &str, identity: &str) -> Result<()> {
    if s.hosted() {
        for label in MADE_WITH_AGENT_CHECKS {
            s.skip(label, "it fails code.storage's commits with the fakes, and restarts the node");
        }
        return Ok(());
    }
    if !s.store_levers() {
        for label in MADE_WITH_AGENT_CHECKS {
            s.skip_lever(label, "commit outage");
        }
        return Ok(());
    }
    let events = |name: &str, kind: &str| -> Vec<i64> {
        let r = api.signed(owner, "GET", &format!("/api/f/{name}/events?tail=200"), None);
        r.map(|r| r.body["events"].as_array().into_iter().flatten().filter(|e| e["kind"] == kind).filter_map(|e| e["id"].as_i64()).collect()).unwrap_or_default()
    };
    let told = |name: &str| super::computers::told(api, owner, agent, name);
    let poll_now = |name: &str| api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "poll-now" })));
    let editor = |name: &str| {
        api.signed(owner, "GET", &format!("/api/f/{name}/members"), None)
            .is_ok_and(|r| r.body["members"].as_array().is_some_and(|m| m.iter().any(|m| m["principal"] == identity && m["role"] == "editor")))
    };
    let follows = |name: &str| {
        api.signed(owner, "GET", &format!("/api/f/{name}/subscriptions"), None)
            .ok()
            .is_some_and(|r| r.body["subscriptions"].as_array().is_some_and(|l| l.iter().any(|x| x["wake"] == true && x["channel"] == "chat")))
    };
    let (app, chat) = (s.named(api, owner, "with-agent-app")?, s.named(api, owner, "with-agent-chat")?);
    s.fake.fail_commit_packs(true);
    let made = (|| -> Result<_> { Ok((api.create_with(owner, json!({ "name": app, "template": "todo", "agent": identity }))?, api.create_with(owner, json!({ "name": chat, "template": "chat", "agent": identity }))?)) })();
    let (made_app, made_chat) = match made {
        Ok(r) => r,
        Err(e) => {
            s.fake.fail_commit_packs(false);
            return Err(e);
        }
    };
    s.owned(&made_app.body, owner);
    s.owned(&made_chat.body, owner);

    // the app: its create's seed failed, and nothing is installed
    let at_answer = (events(&app, "template.failed").len(), told(&app).len(), events(&app, "agent.told").len());
    poll_now(&app)?;
    let failed_again = s.eventually(Duration::from_secs(20), || events(&app, "template.failed").len() > at_answer.0);
    let after_pass = (told(&app).len(), events(&app, "agent.told").len());
    s.ok(
        MADE_WITH_AGENT_CHECKS[0],
        made_app.status == 200 && editor(&app) && at_answer.0 >= 1 && (at_answer.1, at_answer.2) == (0, 0) && failed_again && after_pass == (0, 0),
        json!({ "create": made_app.status, "atAnswer": at_answer, "failedAgain": failed_again, "afterPass": after_pass }),
    );

    // the chat: installed from the release at its making, told after its answer
    let heard = s.eventually(Duration::from_secs(30), || told(&chat).len() == 1);
    let followed = s.eventually(WAKE, || follows(&chat));
    let (installed, notified) = (events(&chat, "code.installed"), events(&chat, "agent.told"));
    let after_install = matches!((installed.first(), notified.first()), (Some(i), Some(n)) if n > i);
    s.ok(
        MADE_WITH_AGENT_CHECKS[1],
        made_chat.status == 200 && editor(&chat) && heard && followed && after_install && notified.len() == 1 && told(&chat).len() == 1 && events(&chat, "template").is_empty(),
        json!({ "create": made_chat.status, "told": told(&chat), "installed": installed, "agentTold": notified, "followed": followed, "template": events(&chat, "template") }),
    );

    // a restart of every object, then commits back
    s.reload()?;
    s.fake.fail_commit_packs(false);
    poll_now(&app)?;
    poll_now(&chat)?;
    let heard = s.eventually(Duration::from_secs(30), || told(&app).len() == 1);
    let (landed, notified) = (events(&app, "template"), events(&app, "agent.told"));
    let after_landed = matches!((landed.first(), notified.first()), (Some(l), Some(n)) if n > l);
    s.ok(
        MADE_WITH_AGENT_CHECKS[2],
        heard && told(&app).len() == 1 && after_landed && notified.len() == 1,
        json!({ "told": told(&app), "template": landed, "agentTold": notified }),
    );
    let passed = s.eventually(Duration::from_secs(30), || api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": chat, "op": "alarm" }))).is_ok_and(|r| r.body["pollAt"].as_i64() > Some(crate::api::now_ms())));
    let repo = api.status(owner, &chat).map(|r| r.body["repo"].clone()).unwrap_or_default();
    s.ok(
        MADE_WITH_AGENT_CHECKS[3],
        passed && repo == "" && events(&chat, "template").is_empty() && told(&chat).len() == 1 && events(&chat, "agent.told").len() == 1,
        json!({ "repo": repo, "told": told(&chat), "agentTold": events(&chat, "agent.told") }),
    );
    Ok(())
}

const CLAUDE_INSTALL_ASK: &str = "Claude Code isn't installed on your computer yet. Install it? It's Anthropic's own installer, and takes about a minute.";

/// What a Claude agent's turn asks with when Claude Code is signed out, and
/// again after a code that did not work (claude.rs, `sign_in_ask`).
const CLAUDE_SIGN_IN_ASK: &str = "Claude Code needs you to sign in to your Claude account.";
const CLAUDE_SIGN_IN_AGAIN: &str = "That code didn't work. Copy the whole code and try again.";
/// The code the stub image's Claude Code signs in with (images/bridge/tests/support/fake_claude.rs).
const CLAUDE_SIGN_IN_CODE: &str = "the-right-code";

/// FIN-353 (Paul: "(a) first message, (b) inside the card"): a Claude
/// agent's chat, in the shell, its computer with no Claude Code. Its first
/// message's turn asks on a card to install it; Install runs the installer
/// (the stub image's stand-in, which lays out its scripted Claude Code as
/// Anthropic's lays out the real one), and the turn says it ran. Signed
/// out, the turn then asks on a card to sign in: a link to Anthropic's
/// sign-in, and a masked field for the code it shows, which goes to the
/// computer alone. A wrong code is asked again; the right one signs in, the
/// turn says so and answers what was asked, and no record holds either
/// code. Its own agent and chat, after the rest, so it changes nothing they
/// count. On a computer of its own, as the shell's Add puts a Claude agent
/// (agent-runtimes.js `ownComputer`): one on its person's computer, the
/// shell's page moves there (`moveAlone`). Screenshots for FIN-353.
fn claude_install(s: &mut Suite, api: &Api, chrome: &mut Browser, owner: &Keys, shots: &Path) -> Result<()> {
    let name = s.named(api, owner, "rowan")?;
    let agent = s.create(api, owner, &name)?;
    s.commit(&agent, &[("fragment.json", Some(AGENT_JSON)), ("agent.json", Some(b"{ \"runtime\": \"claude\" }\n"))]);
    s.deploy(&agent);
    super::computers::members_only(api, owner, &name)?;
    let own = api.signed(owner, "POST", "/api/computers", Some(&json!({ "agent": name })))?;
    anyhow::ensure!(own.status == 200 && own.body["agentsOwn"] == true, "making the Claude agent's own computer: {own}");
    let computer = own.body["computer"].as_str().unwrap_or("");
    let r = api.signed(owner, "PUT", &format!("/api/computers/{computer}/agents/{name}"), Some(&json!({})))?;
    let identity = r.body["agents"].as_array().into_iter().flatten().find(|a| a["fragment"] == name.as_str()).and_then(|a| a["identity"].as_str()).unwrap_or("").to_string();
    anyhow::ensure!(r.status == 200 && fragment_core::npub::is_identity(&identity), "assigning the Claude agent: {r}");
    let chat = s.named(api, owner, "claude")?;
    let r = api.create_with(owner, json!({ "name": chat, "template": "chat" }))?;
    anyhow::ensure!(r.status == 200, "making its chat: {r}");
    s.owned(&r.body, owner);
    let r = api.signed(owner, "PUT", &format!("/api/f/{chat}/members/{identity}"), Some(&json!({ "role": "editor" })))?;
    anyhow::ensure!(r.status == 200, "the Claude agent joining its chat: {r}");

    // in the shell: a code from the card reaches the computer through it
    let Some((shell, page)) = framing_shell(s, api, chrome, &chat, "")? else {
        s.ok("the shell frames the Claude agent's chat", false, "");
        return Ok(());
    };
    chrome.click(&page, "#text")?;
    chrome.type_text(&page, "Tidy up my README")?;
    chrome.press(&page, "Enter", false)?;
    let install = ".prompt:not(.closed) button[data-option=\"install\"]";
    // its first turn waits for the bridge to see a new agent's runtime (its
    // read of the computer, at the notice its agent.json's commit sends)
    let asked = chrome.until(&page, &format!("!!document.querySelector({}) && document.querySelector('.prompt:not(.closed) .prompt-text')?.textContent === {}", js(install), js(CLAUDE_INSTALL_ASK)), Duration::from_secs(150));
    // its chat's row in the shell's list, as its listed records say (each
    // after the list's gap, `LISTED_MIN_GAP_MS`)
    let row_waits = format!("document.querySelector({})?.textContent === 'Waiting for you'", js(&format!("#chats [data-key={}] .agent-doing", js(&format!("chat:{chat}")))));
    let install_waits = asked && shows(chrome, &page, WAITING_FOR_YOU) && shows(chrome, &shell, &row_waits);
    let _ = chrome.screenshot(&shell, &shots.join("claude-install-card.png"));
    s.ok(
        "a Claude agent's first message, Claude Code not installed: its turn asks on a card to install it, Install or Not now, and the message box and its row say it waits for them",
        asked && install_waits && chrome.eval(&page, "[...document.querySelectorAll('.prompt:not(.closed) .options button')].map((b) => b.textContent).join('|')")? == "Install|Not now",
        json!({ "card": chrome.eval(&page, "document.querySelector('.prompt')?.innerText ?? null")?, "placeholder": chrome.eval(&page, "document.getElementById('text').placeholder")?, "row": chrome.eval(&shell, &format!("document.querySelector({})?.textContent ?? null", js(&format!("#chats [data-key={}]", js(&format!("chat:{chat}"))))))? }),
    );
    if asked {
        chrome.click(&page, install)?;
    }

    // signed out: the sign-in card, its link and its masked field
    let field = ".prompt:not(.closed) input[data-option=\"code\"]";
    let card = |chrome: &mut Browser, says: &str| chrome.until(&page, &format!("{MASKED_CODE}(document.querySelector({0})) && !document.querySelector({0}).disabled && (document.querySelector('.prompt:not(.closed) .prompt-text')?.textContent ?? '').startsWith({1})", js(field), js(says)), TURN);
    let signing = card(chrome, CLAUDE_SIGN_IN_ASK) && shows(chrome, &page, WAITING_FOR_YOU) && shows(chrome, &shell, &row_waits);
    let ran = records(api, owner, &chat, "work").iter().any(|r| r["body"]["kind"] == "turn.step" && r["body"]["args"] == "Anthropic's installer (Claude Code 2.1.316)");
    let link = chrome.eval(&page, "document.querySelector('.prompt:not(.closed) .prompt-text a')?.href ?? ''")?;
    let _ = chrome.screenshot(&shell, &shots.join("claude-sign-in-card.png"));
    s.ok(
        "Install installs it (the turn says the installer ran); signed out, the turn asks on a card to sign in: a link to Anthropic's sign-in, and a masked field for its code that goes straight to the computer, the message box and its row saying it waits for them",
        ran && signing
            && link.as_str().is_some_and(|l| l.starts_with("https://claude.com/cai/oauth/authorize?"))
            && chrome.eval(&page, "document.querySelector('.prompt:not(.closed) .prompt-note')?.textContent ?? ''")?.as_str().is_some_and(|n| n.contains("straight to your computer")),
        chrome.eval(&page, "document.querySelector('.prompt:not(.closed)')?.innerText ?? null")?,
    );
    let code = |chrome: &mut Browser, code: &str| -> Result<()> {
        chrome.click(&page, field)?;
        chrome.type_text(&page, code)?;
        chrome.press(&page, "Enter", false)
    };
    if signing {
        code(chrome, "a-wrong-code")?;
    }
    let again = card(chrome, CLAUDE_SIGN_IN_AGAIN);
    let _ = chrome.screenshot(&shell, &shots.join("claude-sign-in-again.png"));
    if again {
        code(chrome, CLAUDE_SIGN_IN_CODE)?;
    }
    let answered = shows(chrome, &page, &format!("[...document.querySelectorAll('.msg.agent:not(.streaming) .md')].some((m) => m.textContent.includes({})) && !({WAITING_FOR_YOU})", js("Tidy up my README")));
    let _ = chrome.screenshot(&shell, &shots.join("claude-signed-in.png"));
    let work = records(api, owner, &chat, "work");
    let signed = work.iter().any(|r| r["body"]["kind"] == "turn.step" && r["body"]["args"] == "Signed in to Claude");
    let kept = ["chat", "work"].iter().flat_map(|c| records(api, owner, &chat, c)).any(|r| r.to_string().contains("a-wrong-code") || r.to_string().contains(CLAUDE_SIGN_IN_CODE));
    s.ok(
        "a wrong code is asked again; the right one signs Claude Code in: the turn says so, then answers what was asked (the message box waiting no more), and no record holds either code",
        again && signed && answered && !kept,
        json!({ "again": again, "signed": signed, "answered": answered, "kept": kept, "messages": chrome.eval(&page, "document.getElementById('messages').innerText")? }),
    );
    // its turn answered and ended, its row says nothing more: no card waits
    // on them, nothing works (its listed records, as the list has them once
    // its gap ends: no time of the test's own)
    let row = format!("document.querySelector({})", js(&format!("#chats [data-key={}]", js(&format!("chat:{chat}")))));
    let quiet = answered && shows(chrome, &shell, &format!("!!{row} && !{row}.querySelector('.agent-doing')"));
    let ended = records(api, owner, &chat, "work").iter().any(|r| r["body"]["kind"] == "turn.end");
    s.ok(
        "its turn answered and ended, its chat's row leaves Waiting for you and says nothing more",
        ended && quiet,
        json!({ "ended": ended, "row": chrome.eval(&shell, &format!("{row}?.textContent ?? null"))?, "listed": records(api, owner, &chat, "work").iter().rev().take(4).map(|r| r["body"]["kind"].clone()).collect::<Vec<_>>() }),
    );
    claude_offers(s, chrome, &shell, &name, shots)?;
    claude_settings(s, api, chrome, owner, &shell, &name, shots)?;
    chrome.close(shell)?;
    // its Telegram row and Set up (telegram_settings.rs `set_up_offered`)
    super::telegram_settings::set_up_offered(s, api, owner, &name)?;
    Ok(())
}

/// What a Codex agent's turn asks with when Codex is not installed, and
/// when it is signed out (images/bridge/src/runtime/codex.rs, `INSTALL_ASK`
/// and `sign_in_ask`), with the code the stub image's sign-in takes
/// (images/bridge/tests/support/fake_codex.rs, `SIGN_IN_CODE`).
const CODEX_INSTALL_ASK: &str = "Codex isn't installed on your computer yet. Install it? It's OpenAI's own installer, and takes about a minute.";
const CODEX_SIGN_IN_ASK: &str = "Codex needs you to sign in to your ChatGPT account.";
const CODEX_SIGN_IN_AGAIN: &str = "That address didn't work.";
const CODEX_SIGN_IN_CODE: &str = "FAKE-1234";

/// The address a person's browser ends on once signed in on a Codex
/// sign-in card's page (`link`): its login's address on this computer (the
/// link's `redirect_uri`), with `code` and `state`, as OpenAI sends it
/// back. None unless the link names both.
fn codex_came_back(link: &str, code: &str, state: Option<&str>) -> Option<String> {
    let param = |k: &str| link.split(['?', '&']).find_map(|kv| kv.strip_prefix(k).and_then(|r| r.strip_prefix('=')));
    let port = param("redirect_uri")?.strip_prefix("http%3A%2F%2F127.0.0.1%3A")?.split("%2F").next()?;
    Some(format!("http://127.0.0.1:{port}/auth/callback?code={code}&scope=openid+profile+email&state={}", state.or(param("state"))?))
}

/// FIN-1224: a Codex agent's chat, in the shell, its computer with no
/// Codex. As a Claude agent's (`claude_install`), its first message's turn
/// asks on a card to install it, and Install runs the stub image's
/// stand-in for OpenAI's installer. Signed out, the turn asks on a card to
/// sign in, as Claude Code's: a link to OpenAI's sign-in for the person's
/// own browser, and a masked field for the address it ends on, which goes
/// straight to the computer, to Codex's login there. Another sign-in's
/// address is asked again; this one's signs Codex in, and the turn says so
/// and answers what was asked; no record holds either. Its own agent and
/// chat, after the rest, so it changes nothing they count. On a computer of
/// its own, as Claude's (`claude_install`): Codex runs alone, as every
/// runtime but Hermes and the platform's (agent-runtimes.js `ownComputer`).
fn codex_install(s: &mut Suite, api: &Api, chrome: &mut Browser, owner: &Keys, shots: &Path) -> Result<()> {
    let name = s.named(api, owner, "hazel")?;
    let agent = s.create(api, owner, &name)?;
    s.commit(&agent, &[("fragment.json", Some(AGENT_JSON)), ("agent.json", Some(b"{ \"runtime\": \"codex\" }\n"))]);
    s.deploy(&agent);
    super::computers::members_only(api, owner, &name)?;
    let own = api.signed(owner, "POST", "/api/computers", Some(&json!({ "agent": name })))?;
    anyhow::ensure!(own.status == 200 && own.body["agentsOwn"] == true, "making the Codex agent's own computer: {own}");
    let computer = own.body["computer"].as_str().unwrap_or("");
    let r = api.signed(owner, "PUT", &format!("/api/computers/{computer}/agents/{name}"), Some(&json!({})))?;
    let identity = r.body["agents"].as_array().into_iter().flatten().find(|a| a["fragment"] == name.as_str()).and_then(|a| a["identity"].as_str()).unwrap_or("").to_string();
    anyhow::ensure!(r.status == 200 && fragment_core::npub::is_identity(&identity), "assigning the Codex agent: {r}");
    let chat = s.named(api, owner, "codex")?;
    let r = api.create_with(owner, json!({ "name": chat, "template": "chat" }))?;
    anyhow::ensure!(r.status == 200, "making its chat: {r}");
    s.owned(&r.body, owner);
    let r = api.signed(owner, "PUT", &format!("/api/f/{chat}/members/{identity}"), Some(&json!({ "role": "editor" })))?;
    anyhow::ensure!(r.status == 200, "the Codex agent joining its chat: {r}");

    let Some((shell, page)) = framing_shell(s, api, chrome, &chat, "")? else {
        s.ok("the shell frames the Codex agent's chat", false, "");
        return Ok(());
    };
    chrome.click(&page, "#text")?;
    chrome.type_text(&page, "Plan my garden")?;
    chrome.press(&page, "Enter", false)?;
    let install = ".prompt:not(.closed) button[data-option=\"install\"]";
    // its first turn waits for the bridge to see a new agent's runtime
    let asked = chrome.until(&page, &format!("!!document.querySelector({}) && document.querySelector('.prompt:not(.closed) .prompt-text')?.textContent === {}", js(install), js(CODEX_INSTALL_ASK)), Duration::from_secs(150));
    let _ = chrome.screenshot(&shell, &shots.join("codex-install-card.png"));
    s.ok(
        "a Codex agent's first message, Codex not installed: its turn asks on a card to install it, Install or Not now",
        asked && chrome.eval(&page, "[...document.querySelectorAll('.prompt:not(.closed) .options button')].map((b) => b.textContent).join('|')")? == "Install|Not now",
        json!({ "card": chrome.eval(&page, "document.querySelector('.prompt')?.innerText ?? null")? }),
    );
    if asked {
        chrome.click(&page, install)?;
    }

    // signed out: the sign-in card, its link and its masked field
    let field = ".prompt:not(.closed) input[data-option=\"address\"]";
    let card = |chrome: &mut Browser, says: &str| chrome.until(&page, &format!("{MASKED_CODE}(document.querySelector({0})) && !document.querySelector({0}).disabled && (document.querySelector('.prompt:not(.closed) .prompt-text')?.textContent ?? '').startsWith({1})", js(field), js(says)), TURN);
    let signing = card(chrome, CODEX_SIGN_IN_ASK) && shows(chrome, &page, WAITING_FOR_YOU);
    let ran = records(api, owner, &chat, "work").iter().any(|r| r["body"]["kind"] == "turn.step" && r["body"]["args"] == "OpenAI's installer (Codex 0.177.3)");
    let link = chrome.eval(&page, "document.querySelector('.prompt:not(.closed) .prompt-text a')?.href ?? ''")?.as_str().unwrap_or("").to_string();
    let _ = chrome.screenshot(&shell, &shots.join("codex-sign-in-card.png"));
    s.ok(
        "Install installs it (the turn says the installer ran); signed out, the turn asks on a card to sign in: a link to OpenAI's sign-in, and a masked field for the address it ends on that goes straight to the computer, the message box saying it waits for them",
        ran && signing
            && link.starts_with("https://auth.openai.com/oauth/authorize?")
            && chrome.eval(&page, "document.querySelector('.prompt:not(.closed) .prompt-note')?.textContent ?? ''")?.as_str().is_some_and(|n| n.contains("straight to your computer")),
        json!({ "ran": ran, "link": link, "card": chrome.eval(&page, "document.querySelector('.prompt:not(.closed)')?.innerText ?? null")? }),
    );
    let paste = |chrome: &mut Browser, address: &str| -> Result<()> {
        chrome.click(&page, field)?;
        chrome.type_text(&page, address)?;
        chrome.press(&page, "Enter", false)
    };
    let other = codex_came_back(&link, CODEX_SIGN_IN_CODE, Some("another-sign-in"));
    if let (true, Some(other)) = (signing, &other) {
        paste(chrome, other)?;
    }
    let again = card(chrome, CODEX_SIGN_IN_AGAIN);
    let _ = chrome.screenshot(&shell, &shots.join("codex-sign-in-again.png"));
    let link = chrome.eval(&page, "document.querySelector('.prompt:not(.closed) .prompt-text a')?.href ?? ''")?.as_str().unwrap_or("").to_string();
    if let (true, Some(right)) = (again, codex_came_back(&link, CODEX_SIGN_IN_CODE, None)) {
        paste(chrome, &right)?;
    }
    let answered = shows(chrome, &page, &format!("[...document.querySelectorAll('.msg.agent:not(.streaming) .md')].some((m) => m.textContent.includes({})) && !({WAITING_FOR_YOU})", js("Plan my garden")));
    let _ = chrome.screenshot(&shell, &shots.join("codex-signed-in.png"));
    let work = records(api, owner, &chat, "work");
    let signed = work.iter().any(|r| r["body"]["kind"] == "turn.step" && r["body"]["args"] == "Signed in to ChatGPT");
    let ended = work.iter().any(|r| r["body"]["kind"] == "turn.end");
    let kept = ["chat", "work"].iter().flat_map(|c| records(api, owner, &chat, c)).any(|r| r.to_string().contains("another-sign-in") || r.to_string().contains(CODEX_SIGN_IN_CODE));
    s.ok(
        "another sign-in's address is asked again; this one's signs Codex in: the turn says so, then answers what was asked and ends (the message box waiting no more), and no record holds either address",
        other.is_some() && again && signed && answered && ended && !kept,
        json!({ "again": again, "signed": signed, "answered": answered, "ended": ended, "kept": kept, "messages": chrome.eval(&page, "document.getElementById('messages').innerText")? }),
    );
    chrome.close(shell)?;
    Ok(())
}

/// What an Antigravity agent's turn asks with when Antigravity is not
/// installed, and when it is signed out
/// (images/bridge/src/runtime/antigravity.rs, `INSTALL_ASK` and
/// `sign_in_ask`), with the code the stub image's sign-in takes
/// (images/bridge/tests/support/fake_agy.rs, `SIGN_IN_CODE`).
const ANTIGRAVITY_INSTALL_ASK: &str = "Antigravity isn't installed on your computer yet. Install it? It's Google's own installer, and takes about a minute.";
const ANTIGRAVITY_SIGN_IN_ASK: &str = "Antigravity needs you to sign in to your Google account.";
const ANTIGRAVITY_SIGN_IN_AGAIN: &str = "That code didn't work.";
const ANTIGRAVITY_SIGN_IN_CODE: &str = "4/0FAKE-1234";
const ANTIGRAVITY_WRONG_CODE: &str = "4/0ANOTHER-5678";

/// FIN-1225: an Antigravity agent's chat, in the shell, its computer with
/// no Antigravity. As a Codex agent's (`codex_install`), its first
/// message's turn asks on a card to install it, and Install runs the stub
/// image's stand-in for Google's installer. Signed out, the turn asks on a
/// card to sign in: a link to Google's sign-in for the person's own
/// browser, and a masked field for the code Google shows once they have,
/// which goes straight to the computer, to Antigravity's login there. A
/// code the login refuses is asked again; the right one signs Antigravity
/// in, and the turn says so and answers what was asked; no record holds
/// either code. Its own agent and chat, after the rest, so it changes
/// nothing they count. On a computer of its own, as Claude's and Codex's.
fn antigravity_install(s: &mut Suite, api: &Api, chrome: &mut Browser, owner: &Keys, shots: &Path) -> Result<()> {
    let name = s.named(api, owner, "ash")?;
    let agent = s.create(api, owner, &name)?;
    s.commit(&agent, &[("fragment.json", Some(AGENT_JSON)), ("agent.json", Some(b"{ \"runtime\": \"antigravity\" }\n"))]);
    s.deploy(&agent);
    super::computers::members_only(api, owner, &name)?;
    let own = api.signed(owner, "POST", "/api/computers", Some(&json!({ "agent": name })))?;
    anyhow::ensure!(own.status == 200 && own.body["agentsOwn"] == true, "making the Antigravity agent's own computer: {own}");
    let computer = own.body["computer"].as_str().unwrap_or("");
    let r = api.signed(owner, "PUT", &format!("/api/computers/{computer}/agents/{name}"), Some(&json!({})))?;
    let identity = r.body["agents"].as_array().into_iter().flatten().find(|a| a["fragment"] == name.as_str()).and_then(|a| a["identity"].as_str()).unwrap_or("").to_string();
    anyhow::ensure!(r.status == 200 && fragment_core::npub::is_identity(&identity), "assigning the Antigravity agent: {r}");
    let chat = s.named(api, owner, "antigravity")?;
    let r = api.create_with(owner, json!({ "name": chat, "template": "chat" }))?;
    anyhow::ensure!(r.status == 200, "making its chat: {r}");
    s.owned(&r.body, owner);
    let r = api.signed(owner, "PUT", &format!("/api/f/{chat}/members/{identity}"), Some(&json!({ "role": "editor" })))?;
    anyhow::ensure!(r.status == 200, "the Antigravity agent joining its chat: {r}");

    let Some((shell, page)) = framing_shell(s, api, chrome, &chat, "")? else {
        s.ok("the shell frames the Antigravity agent's chat", false, "");
        return Ok(());
    };
    chrome.click(&page, "#text")?;
    chrome.type_text(&page, "Plan my garden")?;
    chrome.press(&page, "Enter", false)?;
    let install = ".prompt:not(.closed) button[data-option=\"install\"]";
    // its first turn waits for the bridge to see a new agent's runtime
    let asked = chrome.until(&page, &format!("!!document.querySelector({}) && document.querySelector('.prompt:not(.closed) .prompt-text')?.textContent === {}", js(install), js(ANTIGRAVITY_INSTALL_ASK)), Duration::from_secs(150));
    let _ = chrome.screenshot(&shell, &shots.join("antigravity-install-card.png"));
    s.ok(
        "an Antigravity agent's first message, Antigravity not installed: its turn asks on a card to install it, Install or Not now",
        asked && chrome.eval(&page, "[...document.querySelectorAll('.prompt:not(.closed) .options button')].map((b) => b.textContent).join('|')")? == "Install|Not now",
        json!({ "card": chrome.eval(&page, "document.querySelector('.prompt')?.innerText ?? null")? }),
    );
    if asked {
        chrome.click(&page, install)?;
    }

    // signed out: the sign-in card, its link and its masked field
    let field = ".prompt:not(.closed) input[data-option=\"code\"]";
    let card = |chrome: &mut Browser, says: &str| chrome.until(&page, &format!("{MASKED_CODE}(document.querySelector({0})) && !document.querySelector({0}).disabled && (document.querySelector('.prompt:not(.closed) .prompt-text')?.textContent ?? '').startsWith({1})", js(field), js(says)), TURN);
    let signing = card(chrome, ANTIGRAVITY_SIGN_IN_ASK) && shows(chrome, &page, WAITING_FOR_YOU);
    let ran = records(api, owner, &chat, "work").iter().any(|r| r["body"]["kind"] == "turn.step" && r["body"]["args"] == "Google's installer (Antigravity 1.5.32)");
    let link = chrome.eval(&page, "document.querySelector('.prompt:not(.closed) .prompt-text a')?.href ?? ''")?.as_str().unwrap_or("").to_string();
    let _ = chrome.screenshot(&shell, &shots.join("antigravity-sign-in-card.png"));
    s.ok(
        "Install installs it (the turn says the installer ran); signed out, the turn asks on a card to sign in: a link to Google's sign-in, and a masked field for the code Google shows that goes straight to the computer, the message box saying it waits for them",
        ran && signing
            && link.starts_with("https://accounts.google.com/o/oauth2/auth?")
            && chrome.eval(&page, "document.querySelector('.prompt:not(.closed) .prompt-note')?.textContent ?? ''")?.as_str().is_some_and(|n| n.contains("straight to your computer")),
        json!({ "ran": ran, "link": link, "card": chrome.eval(&page, "document.querySelector('.prompt:not(.closed)')?.innerText ?? null")? }),
    );
    let paste = |chrome: &mut Browser, code: &str| -> Result<()> {
        chrome.click(&page, field)?;
        chrome.type_text(&page, code)?;
        chrome.press(&page, "Enter", false)
    };
    if signing {
        paste(chrome, ANTIGRAVITY_WRONG_CODE)?;
    }
    let again = card(chrome, ANTIGRAVITY_SIGN_IN_AGAIN);
    let _ = chrome.screenshot(&shell, &shots.join("antigravity-sign-in-again.png"));
    if again {
        paste(chrome, ANTIGRAVITY_SIGN_IN_CODE)?;
    }
    let answered = shows(chrome, &page, &format!("[...document.querySelectorAll('.msg.agent:not(.streaming) .md')].some((m) => m.textContent.includes({})) && !({WAITING_FOR_YOU})", js("Plan my garden")));
    let _ = chrome.screenshot(&shell, &shots.join("antigravity-signed-in.png"));
    let work = records(api, owner, &chat, "work");
    let signed = work.iter().any(|r| r["body"]["kind"] == "turn.step" && r["body"]["args"] == "Signed in to Google");
    let ended = work.iter().any(|r| r["body"]["kind"] == "turn.end");
    let kept = ["chat", "work"].iter().flat_map(|c| records(api, owner, &chat, c)).any(|r| r.to_string().contains(ANTIGRAVITY_WRONG_CODE) || r.to_string().contains(ANTIGRAVITY_SIGN_IN_CODE));
    s.ok(
        "a code Google's login refuses is asked again; the right one signs Antigravity in: the turn says so, then answers what was asked and ends (the message box waiting no more), and no record holds either code",
        again && signed && answered && ended && !kept,
        json!({ "again": again, "signed": signed, "answered": answered, "ended": ended, "kept": kept, "messages": chrome.eval(&page, "document.getElementById('messages').innerText")? }),
    );
    chrome.close(shell)?;
    Ok(())
}

/// The shell's Settings, a fresh page of it: the page before marked, then
/// navigated, and its Settings read once a page without the mark has them
/// (the same address again is a new document, and a look before it lands
/// would read the old one).
fn to_settings(chrome: &mut Browser, shell: &Page) -> Result<()> {
    chrome.eval(shell, "(window.__leaving = true, location.href = '/settings', true)")?;
    anyhow::ensure!(
        chrome.until(shell, "!window.__leaving && location.pathname === '/settings' && !!document.querySelector('#settings-page .agent-setting')", TURN),
        "Settings opened again, a fresh page of it"
    );
    Ok(())
}

/// What a Claude agent offers beyond its chats (cell/shell/agent-runtimes.js;
/// AGENTS.md: the UI shows only what an agent's runtime can do): no profile
/// and no screen in its hero's menu, its chat's ⋯, or Settings (Agents'
/// Open, Computer's Screens), while the person's Hermes agent keeps both.
fn claude_offers(s: &mut Suite, chrome: &mut Browser, shell: &Page, agent: &str, shots: &Path) -> Result<()> {
    let items = |chrome: &mut Browser, trigger: &str| -> Result<Value> {
        chrome.click(shell, trigger)?;
        chrome.until(shell, "!document.getElementById('menu').hidden && document.querySelectorAll('#menu button').length > 0", TURN);
        let said = chrome.eval(shell, "[...document.querySelectorAll('#menu button')].map((b) => b.textContent)")?;
        chrome.press(shell, "Escape", false)?;
        chrome.until(shell, "document.getElementById('menu').hidden", TURN);
        Ok(said)
    };
    let hero = |a: &str| format!("#chats [data-key={}]", js(&format!("agent:{a}")));
    let hermes = chrome.eval(shell, &format!("[...document.querySelectorAll('#chats .agent-hero')].map((h) => h.dataset.key.slice('agent:'.length)).find((a) => a !== {}) ?? ''", js(agent)))?.as_str().unwrap_or("").to_string();
    let lacks = |v: &Value| v.as_array().is_some_and(|l| !l.is_empty() && !l.iter().any(|i| i.as_str().is_some_and(|t| t.contains("profile") || t.contains("screen"))));
    let has = |v: &Value| ["Its profile", "Its screen"].iter().all(|t| v.as_array().is_some_and(|l| l.iter().any(|i| i == t)));
    let claude_menu = items(chrome, &hero(agent))?;
    let chat_menu = items(chrome, "#chat-options")?;
    let hermes_menu = if hermes.is_empty() { Value::Null } else { items(chrome, &hero(&hermes))? };
    chrome.click(shell, &hero(agent))?;
    chrome.until(shell, "!document.getElementById('menu').hidden", TURN);
    let _ = chrome.screenshot(shell, &shots.join("claude-agent-menu.png"));
    chrome.press(shell, "Escape", false)?;
    s.ok(
        "a Claude agent's menu and its chat's ⋯ offer no profile and no screen, which its runtime has not; the Hermes agent's offers both",
        lacks(&claude_menu) && lacks(&chat_menu) && has(&hermes_menu),
        json!({ "claude": claude_menu, "its chat": chat_menu, "hermes": hermes_menu }),
    );
    to_settings(chrome, shell)?;
    // its Open (`data-offer="profile"`) in Agents, its button in Computer's Screens
    let open = |a: &str| format!("(() => {{ const n = document.querySelector({}); return !!n && !n.hidden; }})()", js(&format!("[data-offer=\"profile\"][data-offer-for={}]", js(a))));
    let screen = |a: &str| format!("(() => {{ const n = document.querySelector({}); return !!n && !n.hidden; }})()", js(&format!("[data-screen-for={}]", js(a))));
    let read = chrome.until(shell, &format!("{} && {}", open(&hermes), screen(&hermes)), TURN);
    let settings = json!({
        "claude open": chrome.eval(shell, &open(agent))?,
        "claude screen": chrome.eval(shell, &screen(agent))?,
        "hermes open": chrome.eval(shell, &open(&hermes))?,
        "hermes screen": chrome.eval(shell, &screen(&hermes))?,
    });
    let _ = chrome.eval(shell, &format!("(document.querySelector('.agent-setting[data-agent={}]')?.scrollIntoView({{ block: 'center' }}), true)", js(agent)));
    let _ = chrome.screenshot(shell, &shots.join("claude-agent-settings.png"));
    s.ok(
        "in Settings a Claude agent has no Open (its profile) and no screen to open; the Hermes agent has both",
        read && settings == json!({ "claude open": false, "claude screen": false, "hermes open": true, "hermes screen": true }),
        settings,
    );
    Ok(())
}

/// What a Claude agent's Model or Thinking says once saved (agent-settings.js
/// `CLAUDE_SAVED`): its computer reads agent.json again within a minute, and
/// a change applies from its next turn.
const CLAUDE_SAVED: &str = "Saved: it applies from its next message, within a minute.";

/// Settings › Agents for a Claude agent (agent.json `runtime: "claude"`): a
/// Model row (Claude's default, Fable, Opus, Sonnet, Haiku) and a Thinking
/// row (Claude's default, Low … Max) in place of the platform's routes,
/// written to agent.json `claude`, each keeping the other, Claude's default
/// taking its field away, and no tier written; no other agent shows them.
/// Haiku only (Paul's rule for Claude); the stub's Claude runs no model.
fn claude_settings(s: &mut Suite, api: &Api, chrome: &mut Browser, owner: &Keys, shell: &Page, agent: &str, shots: &Path) -> Result<()> {
    to_settings(chrome, shell)?;
    let model = format!("document.querySelector('[data-claude-model-for={agent:?}]')");
    let effort = format!("document.querySelector('[data-claude-effort-for={agent:?}]')");
    let shown = chrome.until(shell, &format!("{model}?.dataset.read === '1' && {effort}?.dataset.read === '1' && !{model}.closest('label').hidden && !{effort}.closest('label').hidden"), TURN);
    let platform = chrome.eval(shell, &format!("[...document.querySelectorAll('[data-model-for={agent:?}], [data-deep-model-for={agent:?}]')].every((p) => p.closest('.agent-model-label').hidden)"))?;
    let others = chrome.eval(shell, &format!("[...document.querySelectorAll('[data-claude-model-for]')].filter((p) => p.dataset.claudeModelFor !== {agent:?}).every((p) => p.closest('label').hidden)"))?;
    let options = chrome.eval(shell, &format!("[{model}, {effort}].map((p) => p && [...p.options].map((o) => [o.value, o.textContent]))"))?;
    s.ok(
        "a Claude agent's settings offer Claude Code's models and thinking in place of the platform's routes, and no other agent's do",
        shown && platform == true && others == true
            && options == json!([
                [["", "Claude's default"], ["fable", "Fable"], ["opus", "Opus"], ["sonnet", "Sonnet"], ["haiku", "Haiku"]],
                [["", "Claude's default"], ["low", "Low"], ["medium", "Medium"], ["high", "High"], ["xhigh", "Extra high"], ["max", "Max"]],
            ]),
        json!({ "shown": shown, "platform hidden": platform, "others hidden": others, "options": options }),
    );
    let pick = |chrome: &mut Browser, which: &str, value: &str| -> Result<bool> {
        chrome.eval(shell, &format!("(() => {{ const p = {which}; p.value = {value:?}; p.dispatchEvent(new Event('change')); return true; }})()"))?;
        Ok(chrome.until(shell, &format!("{which}?.dataset.saved === {value:?}"), TURN))
    };
    let agent_json = || api.signed(owner, "GET", &format!("/api/f/{agent}/file?path=agent.json"), None).map(|r| r.body).unwrap_or(Value::Null);
    let said = format!("document.querySelector('.agent-setting[data-agent={agent:?}] .agent-model-said')?.textContent ?? null");
    let set = pick(chrome, &model, "haiku")? && pick(chrome, &effort, "low")?;
    let both = agent_json();
    let _ = chrome.eval(shell, &format!("({model}.closest('.agent-setting').scrollIntoView({{ block: 'center' }}), true)"));
    let _ = chrome.screenshot(shell, &shots.join("claude-settings.png"));
    s.ok(
        "picked, Haiku and Low are its agent.json's `claude`, each kept beside the other, no tier written, and it says when they apply",
        set && both["runtime"] == "claude" && both["claude"] == json!({ "model": "haiku", "effort": "low" }) && both.get("tier").is_none() && chrome.eval(shell, &said)? == CLAUDE_SAVED,
        json!({ "agent.json": both, "said": chrome.eval(shell, &said)? }),
    );
    let model_default = pick(chrome, &model, "")?;
    let thinking_only = agent_json();
    let effort_default = pick(chrome, &effort, "")?;
    let neither = agent_json();
    s.ok(
        "Claude's default takes its field away, the other kept, and the last takes `claude` with it",
        model_default && effort_default && thinking_only["claude"] == json!({ "effort": "low" }) && neither.get("claude").is_none() && neither["runtime"] == "claude",
        json!({ "after the model's default": thinking_only, "after both": neither }),
    );
    Ok(())
}

/// The chat the commands' checks run in, and who is in it.
struct Owned<'a> {
    owner: &'a Keys,
    member_session: &'a str,
    chat: &'a str,
    identity: &'a str,
    label: &'a str,
}

/// The owner's commands, a message that waits its turn, Steer, and Reply
/// (docs/chat-records.md), on the owner's page against the scripted agent,
/// whose menu has one command of each way the bridge carries one
/// (`images/bridge`, `script::MENU`): `/` offers the agent's commands to its
/// owner alone; one typed whole is a `{kind: "command"}` record, answered
/// as the agent's turn; a message sent while the agent works is marked
/// queued until its turn starts; Steer sends the typed words into the
/// running turn as `/steer`, no turn of their own; Reply quotes a message,
/// above what is typed and above the message sent, its record naming it
/// (`reply_to`), and the agent is handed the quoted words, at a desktop's
/// width and a phone's; a phone's return adds a line and its send button
/// sends, a desktop's Enter sends. Screenshots in the run's scratch
/// (`chat/`).
fn commands_queued_and_quotes(s: &mut Suite, api: &Api, chrome: &mut Browser, page: &Page, o: Owned, shots: &Path) -> Result<()> {
    fit(chrome, page, 1280, 860, false)?;
    chrome.color_scheme(page, "light")?;
    let shows = |chrome: &mut Browser, cond: &str| chrome.until(page, cond, TURN);
    let replied = |text: &str| format!("[...document.querySelectorAll('.msg.agent:not(.streaming) .md')].some((m) => m.textContent.includes({}))", js(text));
    let typed = |chrome: &mut Browser, text: &str| -> Result<()> {
        chrome.click(page, "#text")?;
        chrome.type_text(page, text)
    };
    let chat_records = || records(api, o.owner, o.chat, "chat");
    let starts = |seq: i64| records(api, o.owner, o.chat, "work").iter().filter(|r| r["body"]["kind"] == "turn.start" && r["body"]["cause"]["seq"] == seq).count();

    // the agent's menu, as it posted it in the chat
    let menu = records(api, o.owner, o.chat, "work").into_iter().find(|r| r["body"]["kind"] == "commands").unwrap_or_default();
    s.ok(
        "the agent posted its runtime's commands in the chat, as itself (`commands` on work)",
        menu["principal"] == o.identity && menu["body"]["agent"] == o.identity && menu["body"]["commands"].as_array().is_some_and(|c| c.iter().any(|x| x["name"] == "usage" && x["description"].is_string())),
        &menu,
    );

    // `/` offers them to the agent's owner, as they type
    typed(chrome, "/us")?;
    let offered = shows(chrome, "!document.getElementById('commands').hidden && [...document.querySelectorAll('#commands button')].map((b) => b.dataset.command).join() === 'usage'");
    let _ = chrome.screenshot(page, &shots.join("commands-picker.png"));
    s.ok("typing / offers its owner the agent's commands whose names start so", offered, chrome.eval(page, "document.getElementById('commands').innerText")?);
    chrome.eval(page, "(() => { const t = document.getElementById('text'); t.value = '/'; t.setSelectionRange(1, 1); t.dispatchEvent(new Event('input')); return true; })()")?;
    let all = chrome.eval(page, "[...document.querySelectorAll('#commands button')].map((b) => b.dataset.command)")?;
    s.ok("`/` alone, all of them, each with what it does", all.as_array().is_some_and(|a| a.len() >= 6 && a.iter().any(|c| c == "steer") && a.iter().any(|c| c == "new")), &all);
    let _ = chrome.screenshot(page, &shots.join("commands-picker-all.png"));
    chrome.eval(page, "(() => { const t = document.getElementById('text'); t.value = '/us'; t.setSelectionRange(3, 3); t.dispatchEvent(new Event('input')); return true; })()")?;
    chrome.press(page, "Tab", false)?;
    let completed = chrome.eval(page, "document.getElementById('text').value")?;
    s.ok("Tab writes the one picked", completed == "/usage", &completed);
    chrome.press(page, "Enter", false)?;
    let bubble = "[...document.querySelectorAll('.msg.user.mine .bubble.command')].some((b) => b.textContent === '/usage')";
    s.ok("Enter sends it, shown as the command it is", shows(chrome, bubble), chrome.eval(page, "document.getElementById('messages').innerText.slice(-300)")?);
    // its bubble shows as it is posted (`.sending`), before its record is
    // written: the record is waited for, not read once (Alex's, from #430)
    let mut sent = Value::Null;
    s.eventually(TURN, || {
        sent = chat_records().into_iter().find(|r| r["body"]["kind"] == "command" && r["body"]["command"] == "usage").unwrap_or_default();
        !sent.is_null()
    });
    s.ok("its record is `{kind: \"command\", command, to}`, the agent named", sent["body"] == json!({ "kind": "command", "command": "usage", "to": [o.identity] }), &sent);
    s.ok("and the agent answers it as a turn of its own", shows(chrome, &replied("ran /usage")), "");

    // a viewer is offered none: their `/` is words
    let elsewhere = chrome.another_context()?;
    let base = format!("{}/", api.base);
    chrome.set_cookie_in(&elsewhere, &base, "fragment_session", o.member_session)?;
    let theirs = chrome.open_in(&elsewhere, &api.site_url(o.chat, "__signin?return=/"))?;
    chrome.until(&theirs, "document.getElementById('say')?.dataset.ready === '1' && !!document.querySelector('.bubble.command')", TURN);
    chrome.click(&theirs, "#text")?;
    chrome.type_text(&theirs, "/us")?;
    std::thread::sleep(Duration::from_millis(300));
    s.ok("someone who is not the agent's owner is offered no command", chrome.eval(&theirs, "document.getElementById('commands').hidden")? == true, "");
    chrome.close(theirs)?;

    // a message sent while the agent works waits its turn, marked queued
    typed(chrome, "steer-me now")?;
    chrome.press(page, "Enter", false)?;
    let working = format!("document.getElementById('text').placeholder === {}", js(&format!("{} is working: a message waits its turn, or Steer it now", capital(o.label))));
    s.ok("while its agent works, the composer says a message waits its turn, or Steer it", shows(chrome, &working), chrome.eval(page, "document.getElementById('text').placeholder")?);
    typed(chrome, "and after that")?;
    chrome.press(page, "Enter", false)?;
    let queued = "[...document.querySelectorAll('.msg.user.mine')].some((m) => m.querySelector('.bubble')?.textContent === 'and after that' && !!m.querySelector('.queued'))";
    let marked = shows(chrome, queued);
    let _ = chrome.screenshot(page, &shots.join("queued.png"));
    s.ok("a message sent while its agent works shows as queued", marked, chrome.eval(page, "document.getElementById('messages').innerText.slice(-400)")?);

    // Steer: the typed words into the running turn, now
    typed(chrome, "use blue")?;
    let steerable = shows(chrome, "!document.getElementById('steer').hidden && !document.getElementById('steer').disabled");
    let _ = chrome.screenshot(page, &shots.join("steer.png"));
    s.ok("words typed while it works offer Steer beside Send", steerable, "");
    chrome.eval(page, WATCH_FOCUS)?;
    chrome.click(page, "#steer")?;
    s.ok("Steer tells the running turn: it goes on with them", shows(chrome, &replied("(steered: use blue)")), chrome.eval(page, "document.getElementById('messages').innerText.slice(-400)")?);
    let kept = chrome.eval(page, FOCUS_LEFT)?;
    s.ok("pressing Steer leaves the focus in the composer (FIN-1251)", kept == json!([[], "text"]), &kept);
    let steer = chat_records().into_iter().find(|r| r["body"]["kind"] == "command" && r["body"]["command"] == "steer").unwrap_or_default();
    s.ok(
        "Steer is the owner's `/steer` command, no turn of its own",
        steer["body"]["args"] == "use blue" && steer["seq"].as_i64().is_some_and(|seq| starts(seq) == 0),
        &steer,
    );
    let ran = shows(chrome, &format!("{} && ![...document.querySelectorAll('.msg.user.mine')].some((m) => m.querySelector('.bubble')?.textContent === 'and after that' && !!m.querySelector('.queued'))", replied("and after that")));
    s.ok("the queued message runs once the turn ends, and is queued no longer", ran, chrome.eval(page, "document.getElementById('messages').innerText.slice(-400)")?);

    // Reply: the composer quotes a message; the message sent shows it, and the agent is handed it
    let reply_seq = chat_records().into_iter().find(|r| r["principal"] == o.identity && r["body"]["text"] == "ran /usage").and_then(|r| r["seq"].as_i64()).unwrap_or(0);
    chrome.eval(page, &format!("(() => {{ document.querySelector('.msg.agent[data-seq=\"{reply_seq}\"] .actions .reply')?.click(); return true; }})()"))?;
    let quoting = format!("!document.getElementById('quoting').hidden && document.getElementById('quoting-who').textContent === {} && document.getElementById('quoting-text').textContent === 'ran /usage'", js(&format!("Replying to {}", capital(o.label))));
    let shown = shows(chrome, &quoting);
    typed(chrome, "what did that mean")?;
    let _ = chrome.screenshot(page, &shots.join("quote-composer.png"));
    s.ok("Reply on the agent's message quotes it above what is typed", shown, chrome.eval(page, "document.getElementById('quoting').innerText")?);
    chrome.press(page, "Enter", false)?;
    // one wait for both: the message can come back on the live feed before
    // its post answers, and the composer lets the quote go only after that
    let quoted = "document.getElementById('quoting').hidden && [...document.querySelectorAll('.msg.user.mine')].some((m) => m.querySelector('.bubble')?.textContent === 'what did that mean' && m.querySelector('.quote .quote-text')?.textContent === 'ran /usage')";
    s.ok("the message sent shows what it quotes, and the composer quotes nothing now", shows(chrome, quoted), "");
    let sent = chat_records().into_iter().find(|r| r["body"]["text"] == "what did that mean").unwrap_or_default();
    s.ok("its record names the message it quotes (`reply_to`, its seq)", sent["body"]["reply_to"] == reply_seq, &sent);
    s.ok("and the agent is handed the quoted words", shows(chrome, &replied("(quoting itself: ran /usage)")), chrome.eval(page, "document.getElementById('messages').innerText.slice(-300)")?);
    let _ = chrome.screenshot(page, &shots.join("quote.png"));

    // a side question: said beside, answered as a message of its own
    typed(chrome, "/btw which file?")?;
    chrome.press(page, "Enter", false)?;
    s.ok("/btw is answered as a message of the agent's own", shows(chrome, &replied("aside: /btw which file?")), "");
    // and on a phone, the page fitted to its visual viewport, its fields 16px
    fit(chrome, page, 375, 812, true)?;
    chrome.eval(page, &format!("(() => {{ document.querySelector('.msg.agent[data-seq=\"{reply_seq}\"] .actions .reply')?.click(); return true; }})()"))?;
    let phone_shown = shows(chrome, &quoting);
    typed(chrome, "and on a phone")?;
    chrome.press(page, "Enter", false)?;
    let phone_quoted = "document.getElementById('quoting').hidden && [...document.querySelectorAll('.msg.user.mine')].some((m) => m.querySelector('.bubble')?.textContent === 'and on a phone' && m.querySelector('.quote .quote-text')?.textContent === 'ran /usage')";
    let phone_sent = shows(chrome, phone_quoted);
    let on_phone = chat_records().into_iter().find(|r| r["body"]["text"] == "and on a phone").unwrap_or_default();
    let phone_handed = shows(chrome, &replied("and on a phone (quoting itself: ran /usage)"));
    let _ = chrome.screenshot(page, &shots.join("quote-phone.png"));
    s.ok(
        "on a phone too, Reply quotes the message, the message sent shows it, its record names it (`reply_to`) and the agent is handed it",
        phone_shown && phone_sent && on_phone["body"]["reply_to"] == reply_seq && phone_handed,
        &on_phone,
    );
    fit(chrome, page, 1280, 860, false)?;

    // a phone's return is a newline, and the send button sends (Paul,
    // 2026-10-14): a touch screen with no finer pointer, at a phone's width
    let composer = "(() => { const t = document.getElementById('text'); return { value: t.value, hint: t.enterKeyHint }; })()";
    let said = |text: &str| chat_records().into_iter().filter(|r| r["body"]["text"] == text).count();
    fit(chrome, page, 375, 812, true)?;
    chrome.touch(page, true)?;
    let labelled = shows(chrome, "document.getElementById('text').enterKeyHint === 'enter'");
    let before = chat_records().len();
    typed(chrome, "a line on a phone")?;
    chrome.press(page, "Enter", false)?;
    chrome.type_text(page, "and another")?;
    std::thread::sleep(Duration::from_secs(2));
    let held = chrome.eval(page, composer)?;
    let unsent = chat_records().len() == before;
    chrome.click(page, "#send")?;
    let lines = "a line on a phone\nand another";
    let posted = shows(chrome, "document.getElementById('text').value === ''") && s.eventually(TURN, || said(lines) == 1);
    let _ = chrome.screenshot(page, &shots.join("phone-return.png"));
    s.ok(
        "on a phone (a touch screen, no finer pointer) the keyboard's return adds a line, labelled so (enterkeyhint enter), and sends nothing; the send button sends the lines",
        labelled && held["value"] == lines && unsent && posted,
        json!({ "held": held, "unsent": unsent, "posted": posted }),
    );
    let _ = shows(chrome, &replied("a line on a phone"));
    // a desktop's: Enter sends, Shift+Enter adds a line
    chrome.touch(page, false)?;
    fit(chrome, page, 1280, 860, false)?;
    let labelled = shows(chrome, "innerWidth === 1280 && document.getElementById('text').enterKeyHint === 'send'");
    typed(chrome, "first of two")?;
    chrome.press(page, "Enter", true)?;
    chrome.type_text(page, "second of two")?;
    let held = chrome.eval(page, composer)?;
    chrome.press(page, "Enter", false)?;
    let posted = shows(chrome, "document.getElementById('text').value === ''") && s.eventually(TURN, || said("first of two\nsecond of two") == 1);
    s.ok("on a desktop Enter sends (enterkeyhint send), and Shift+Enter adds a line", labelled && held["value"] == "first of two\nsecond of two" && posted, json!({ "held": held, "posted": posted }));
    let _ = shows(chrome, &replied("first of two"));
    Ok(())
}

/// The shell, the browser's push service's fake on each of its documents,
/// with `chat` open in its frame and ready: the shell, and its frame's own
/// target; `None` when it never was.
fn framing_shell(s: &mut Suite, api: &Api, chrome: &mut Browser, chat: &str, script: &str) -> Result<Option<(Page, Page)>> {
    let wait = Duration::from_secs(30);
    let shell = chrome.open_with_script(&format!("{}/", api.base), script)?;
    chrome.viewport(&shell, 1280, 860, false)?;
    let row = format!("#chats [data-key={}] .chat-open", js(&format!("chat:{chat}")));
    let listed = chrome.until(&shell, &format!("!document.getElementById('layout').hidden && !!document.querySelector({})", js(&row)), wait);
    chrome.eval(&shell, &format!("(document.querySelector({})?.click(), true)", js(&row)))?;
    let ready = "document.getElementById('say')?.dataset.ready === '1'";
    if !(listed && s.eventually(wait, || chrome.eval_in_frame(&shell, chat, ready).ok() == Some(Value::Bool(true)))) {
        chrome.close(shell)?;
        return Ok(None);
    }
    let frame = chrome.frame(chat)?;
    Ok(Some((shell, frame)))
}

/// The browser's push service at the shell's subscribe (`PushManager`, the
/// vendor's boundary: headless Chrome reaches none), on each of the shell's
/// documents: a registration's subscription is the push fake's `sub`, kept
/// by its scope with the key it was made with, in the shell's storage
/// (`e2e-push`), so a page loaded again reads it.
fn push_service_fake(sub: &fragment_fakes::push::Subscribed) -> String {
    let sub = json!({ "endpoint": sub.endpoint, "p256dh": sub.p256dh, "auth": sub.auth });
    format!(
        "(() => {{ const SUB = {sub}; const kept = () => JSON.parse(localStorage.getItem('e2e-push') || '{{}}'); const keep = (all) => localStorage.setItem('e2e-push', JSON.stringify(all)); \
         const bytes = (s) => Uint8Array.from(atob(s.replaceAll('-', '+').replaceAll('_', '/')), (c) => c.charCodeAt(0)).buffer; \
         const made = (scope) => ({{ endpoint: SUB.endpoint, getKey: (k) => bytes(SUB[k]), unsubscribe: async () => {{ const all = kept(); delete all[scope]; keep(all); return true; }} }}); \
         Object.defineProperty(ServiceWorkerRegistration.prototype, 'pushManager', {{ configurable: true, get() {{ const scope = this.scope; return {{ \
           subscribe: async (o) => {{ const all = kept(); all[scope] = btoa(String.fromCharCode(...new Uint8Array(o.applicationServerKey))).replaceAll('+', '-').replaceAll('/', '_').replaceAll('=', ''); keep(all); return made(scope); }}, \
           getSubscription: async () => (kept()[scope] ? made(scope) : null) }}; }} }}); }})();"
    )
}

/// A chat's alerts, from its bell in the shell's frame (docs/api.md, The
/// shell, "A chat's alerts are the shell's"). A browser lets no
/// cross-origin frame ask for notifications, so the bell of a chat the
/// shell framed only said to open the chat in a tab of its own (Paul,
/// 2026-10-24: alerts should not take a tab). Valid: framed, the bell
/// reads off; pressed, with the browser's notifications allowed to the
/// platform, it says on, and the shell holds a registration of its alerts
/// worker for that person and chat alone, subscribed with the chat's own
/// key; a push delivered to it (DevTools, as a push service would) shows
/// under the chat, whatever its tag said; away, an agent's reply is pushed
/// to that subscription once; a shell opened again reads it on, and
/// pressed, off: the registration gone, and the next reply pushed there
/// nothing. Turned on again and the person gone from the browser (signed
/// out, or another signed in: however the session ended, its cookie alone
/// changed here; Alex's review), a push shows nothing and the worker lets
/// itself go.
#[allow(clippy::too_many_arguments)]
fn alerts_in_frame(s: &mut Suite, api: &Api, chrome: &mut Browser, owner: &Keys, owner_session: &str, member_session: &str, owner_site: &str, chat: &str, identity: &str) -> Result<()> {
    let wait = Duration::from_secs(30);
    let id = s.name("chat-shell-alerts");
    let fake = push_service_fake(&s.push.subscribe(&id, 37));
    let platform = api.base.trim_end_matches('/').to_string();
    let base = format!("{platform}/");
    chrome.set_permission(&platform, "notifications", "granted")?;
    let key = api.call(Call { method: "GET", url: api.site_url(chat, "__push-key"), cookie: Some(owner_site.to_string()), ..Call::default() })?.body["key"].clone();
    let scope = format!("{platform}/__shell/alerts/{}/{chat}/", api.identity(owner)?);
    let bell = "document.getElementById('notify')";
    let held = format!(
        "navigator.serviceWorker.getRegistration({scope}).then((r) => ({{ scope: r?.scope ?? null, worker: (r?.active ?? r?.waiting ?? r?.installing)?.scriptURL ?? null, key: JSON.parse(localStorage.getItem('e2e-push') || '{{}}')[{scope}] ?? null }}))",
        scope = js(&scope)
    );
    let gone_now = format!("navigator.serviceWorker.getRegistration({}).then((r) => !r || r.scope !== {})", js(&scope), js(&scope));
    let push = json!({ "title": "Juniper", "body": "a reply", "tag": "another-chat", "url": "./" }).to_string();
    let Some((shell, frame)) = framing_shell(s, api, chrome, chat, &fake)? else {
        s.ok("framed by the shell, the chat's bell reads off; pressed, on: the shell holds the chat's registration of its alerts worker, subscribed with the chat's own key", false, "the chat never framed");
        return Ok(());
    };
    let read = chrome.until(&frame, &format!("!{bell}.hidden && {bell}.dataset.state === 'off'"), wait);
    let was = chrome.eval(&frame, &format!("{bell}.dataset.state ?? null"))?;
    chrome.eval(&frame, &format!("({bell}.click(), true)"))?;
    let on = chrome.until(&frame, &format!("{bell}.dataset.state === 'on'"), wait);
    let holds = chrome.eval(&shell, &held)?;
    let banner = chrome.eval(&frame, "document.getElementById('banner').hidden ? null : document.getElementById('banner-text').textContent")?;
    s.ok(
        "framed by the shell, the chat's bell reads off; pressed, on: the shell holds the chat's registration of its alerts worker, subscribed with the chat's own key",
        read && on && holds == json!({ "scope": scope, "worker": format!("{platform}/__shell/alerts-sw.js"), "key": key }),
        json!({ "was": was, "holds": holds, "key": key, "banner": banner }),
    );
    // its worker, as a push service would reach it. What it shows is read
    // once its `showNotification` has finished (`__shown` counts them), never
    // while one is under way: Chrome's getNotifications drops from its store
    // a notification stored but not yet on display when it asks, for good
    // (PlatformNotificationContextImpl, its synchronization), so a read
    // racing a show saw none, ever (CI runs 40945637639, 41065331125)
    let notified = format!("navigator.serviceWorker.getRegistration({}).then((r) => (r ? r.getNotifications() : [])).then((l) => l.map((n) => ({{ title: n.title, body: n.body, tag: n.tag }})))", js(&scope));
    let registration = chrome.registration_id(&shell, &scope)?;
    let worker = chrome.worker("/__shell/alerts-sw.js")?;
    chrome.eval(&worker, "(() => { const r = self.registration; const real = r.showNotification.bind(r); self.__shown = 0; r.showNotification = (...a) => real(...a).finally(() => { self.__shown += 1; }); return true; })()")?;
    chrome.deliver_push(&shell, &platform, &registration, &push)?;
    let shown = chrome.until(&worker, "self.__shown === 1", wait);
    let seen = chrome.eval(&shell, &notified)?;
    s.ok(
        "a push to it, its person signed in, shows under the chat: its title and words, its tag the chat's, whatever the push said",
        shown && seen == json!([{ "title": "Juniper", "body": "a reply", "tag": chat }]),
        &seen,
    );
    let closing = format!("navigator.serviceWorker.getRegistration({}).then((r) => r.getNotifications()).then((l) => (l.forEach((n) => n.close()), true))", js(&scope));
    chrome.eval(&shell, &closing)?;
    // the platform unable to say who is signed in (its answer refused to
    // the worker): only that something came, and the alerts stay
    chrome.block(&worker, &["*/api/identities/me*"])?;
    chrome.deliver_push(&shell, &platform, &registration, &push)?;
    let unsure = json!([{ "title": "Finite", "body": "Something new in one of your chats", "tag": chat }]);
    let kept_back = chrome.until(&worker, "self.__shown === 2", wait) && chrome.eval(&shell, &notified)? == unsure;
    let seen = chrome.eval(&shell, &notified)?;
    let stays = chrome.eval(&shell, &held)?["scope"] == scope.as_str();
    chrome.block(&worker, &[])?;
    chrome.detach(worker)?;
    chrome.eval(&shell, &closing)?;
    s.ok(
        "the platform unable to say who is signed in, a push shows only that something came in a chat, its title and words kept back, and the alerts stay",
        kept_back && stays,
        json!({ "seen": seen, "stays": stays }),
    );
    chrome.detach(frame)?;
    chrome.close(shell)?;

    // away (the shell closed): a reply comes to the shell's subscription
    let said = "alerts while the shell is closed";
    let reply = said_away(s, api, owner, chat, identity, said)?;
    let pushed = s.eventually(TURN, || !s.push.received(&id).is_empty());
    std::thread::sleep(super::computers::QUEUE_DRAIN);
    let got = s.push.received(&id);
    s.ok(
        "away, the agent's reply is pushed once to the subscription the shell holds: its words, the chat",
        pushed && got.len() == 1 && got[0]["body"] == reply && got[0]["tag"] == chat,
        json!({ "reply": reply, "received": got }),
    );

    // a shell opened again reads it on; pressed, off
    let Some((shell, frame)) = framing_shell(s, api, chrome, chat, &fake)? else {
        s.ok("a shell opened again reads it on; pressed, off: the registration gone, and the next reply pushed there nothing", false, "the chat never framed");
        return Ok(());
    };
    let again = chrome.until(&frame, &format!("{bell}.dataset.state === 'on'"), wait);
    chrome.eval(&frame, &format!("({bell}.click(), true)"))?;
    let off = chrome.until(&frame, &format!("{bell}.dataset.state === 'off'"), wait);
    let gone = chrome.eval(&shell, &held)?;
    chrome.detach(frame)?;
    chrome.close(shell)?;
    let reply = said_away(s, api, owner, chat, identity, "and once alerts are off")?;
    std::thread::sleep(super::computers::QUEUE_DRAIN);
    let got = s.push.received(&id);
    s.ok(
        "a shell opened again reads it on; pressed, off: the registration gone, and the next reply pushed there nothing",
        again && off && gone == json!({ "scope": null, "worker": null, "key": null }) && !reply.is_null() && got.len() == 1,
        json!({ "again": again, "off": off, "gone": gone, "received": got.len() }),
    );

    // on again, then the person gone from this browser (the shell closed
    // first, so nothing of its own answers the change): nothing shown
    let mut left = vec![];
    for (how, session) in [("signed out", ""), ("another person signed in", member_session)] {
        chrome.set_cookie(&base, "fragment_session", owner_session)?;
        let Some((shell, frame)) = framing_shell(s, api, chrome, chat, &fake)? else {
            left.push(json!({ "how": how, "framed": false }));
            continue;
        };
        let read = chrome.until(&frame, &format!("!{bell}.hidden && {bell}.dataset.state === 'off'"), wait);
        let before = chrome.eval(&frame, &format!("({{ state: {bell}.dataset.state ?? null, hidden: {bell}.hidden }})"))?;
        let held_before = chrome.eval(&shell, &held)?;
        if read {
            chrome.eval(&frame, &format!("({bell}.click(), true)"))?;
        }
        let on = read && chrome.until(&frame, &format!("{bell}.dataset.state === 'on'"), wait);
        chrome.detach(frame)?;
        chrome.close(shell)?;
        if !on {
            left.push(json!({ "how": how, "on": false, "read": read, "before": before, "held": held_before }));
            continue;
        }
        chrome.set_cookie(&base, "fragment_session", session)?;
        let quiet = chrome.open(&format!("{platform}/about"))?;
        let registration = chrome.registration_id(&quiet, &scope)?;
        chrome.deliver_push(&quiet, &platform, &registration, &push)?;
        let let_go = chrome.until(&quiet, &gone_now, wait);
        left.push(json!({ "how": how, "on": on, "letGo": let_go }));
        chrome.close(quiet)?;
        chrome.set_cookie(&base, "fragment_session", owner_session)?;
    }
    s.ok(
        "on again, and its person gone from the browser (signed out, or another signed in), a push shows nothing and the worker lets itself go",
        left.len() == 2 && left.iter().all(|l| l["on"] == true && l["letGo"] == true),
        json!(left),
    );

    // a chat that leaves the release's code (Alex's review): its alerts
    // on, then code of its own deployed in the release's place (its
    // manifest naming no template): a push shows nothing, and the worker
    // lets itself go
    let forked = s.named(api, owner, "chat-alerts-fork")?;
    let made = api.create_with(owner, json!({ "name": forked, "template": "chat" }))?;
    anyhow::ensure!(made.status == 200, "making the chat that leaves the release: {made}");
    s.owned(&made.body, owner);
    let fork_scope = format!("{platform}/__shell/alerts/{}/{forked}/", api.identity(owner)?);
    let fork_gone = format!("navigator.serviceWorker.getRegistration({}).then((r) => !r || r.scope !== {})", js(&fork_scope), js(&fork_scope));
    let mut on = false;
    if let Some((shell, frame)) = framing_shell(s, api, chrome, &forked, &fake)? {
        let read = chrome.until(&frame, &format!("!{bell}.hidden && {bell}.dataset.state === 'off'"), wait);
        if read {
            chrome.eval(&frame, &format!("({bell}.click(), true)"))?;
        }
        on = read && chrome.until(&frame, &format!("{bell}.dataset.state === 'on'"), wait);
        chrome.detach(frame)?;
        chrome.close(shell)?;
    }
    s.commit(&made.body, &[("fragment.json", Some(br#"{ "kind": "chat" }"#.as_slice())), ("app.mjs", Some(b"export class App {}\n".as_slice()))]);
    s.deploy(&made.body);
    let own = s.eventually(wait, || api.status(owner, &forked).ok().and_then(|r| r.body["code"]["id"].as_str().map(|id| id.starts_with("app:"))).unwrap_or(false));
    let mut let_go = false;
    if on && own {
        let quiet = chrome.open(&format!("{platform}/about"))?;
        let registration = chrome.registration_id(&quiet, &fork_scope)?;
        chrome.deliver_push(&quiet, &platform, &registration, &push)?;
        let_go = chrome.until(&quiet, &fork_gone, wait);
        chrome.close(quiet)?;
    }
    s.ok(
        "a chat that leaves the release's code (its own deployed in the release's place), a push to the alerts it had shows nothing, and the worker lets itself go",
        on && own && let_go,
        json!({ "on": on, "own": own, "letGo": let_go }),
    );
    Ok(())
}

/// The owner's message posted by the API (no page of theirs open), and
/// the agent's reply's words once it comes (null when none did).
fn said_away(s: &mut Suite, api: &Api, owner: &Keys, chat: &str, identity: &str, said: &str) -> Result<Value> {
    let id = format!("away-{}", Sha256::digest(said.as_bytes()).iter().take(4).map(|b| format!("{b:02x}")).collect::<String>());
    let r = api.signed(owner, "POST", &format!("/api/f/{chat}/channels/chat"), Some(&json!({ "id": id, "body": { "text": said } })))?;
    anyhow::ensure!(r.status == 200, "posting while away: {r}");
    let mine = |x: &Value| x["body"]["text"].as_str().is_some_and(|t| t.contains(said));
    let _ = s.eventually(WAKE, || agent_replies(&records(api, owner, chat, "chat"), identity).iter().any(mine));
    Ok(agent_replies(&records(api, owner, chat, "chat"), identity).into_iter().find(mine).map(|x| x["body"]["text"].clone()).unwrap_or(Value::Null))
}

/// A browser's push subscription at the push fake (`id`), stored by the
/// chat's page as the person whose site cookie it carries, tagged `who`.
fn subscribe(s: &Suite, api: &Api, chat: &str, cookie: &str, who: &str, id: &str, seed: u8) -> Result<Reply> {
    let sub = s.push.subscribe(id, seed);
    let body = json!({ "who": who, "endpoint": sub.endpoint, "p256dh": sub.p256dh, "auth": sub.auth });
    api.call(Call {
        method: "POST",
        url: api.site_url(chat, "__push-sub"),
        body: Some(body.to_string().into_bytes()),
        content_type: Some("application/json"),
        cookie: Some(cookie.to_string()),
        ..Call::default()
    })
}

/// The chat's push job's runs, the newest first.
fn notify_runs(api: &Api, owner: &Keys, chat: &str) -> Vec<Value> {
    api.signed(owner, "GET", &format!("/api/f/{chat}/runs?op=notify_reply&limit=200"), None).ok().and_then(|r| r.body["runs"].as_array().cloned()).unwrap_or_default()
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// Whether the element `id` is hidden on the page.
fn document_hidden(chrome: &mut Browser, page: &Page, id: &str) -> Result<bool> {
    Ok(chrome.eval(page, &format!("document.getElementById({}).hidden", js(id)))? == Value::Bool(true))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: drafts that streamed pass, the last whole or not; drafts that
    /// never streamed fail. Valid: parts then the whole reply (as CI run
    /// 41269711917 saw), parts alone. Invalid: only the whole reply seen,
    /// none at all, a draft that is not a beginning of the reply, no list.
    #[test]
    fn drafts_streamed_are_parts_of_the_reply() {
        let reply = "echo: [p@e2e.test] hello there, slowly";
        let parts = ["echo", "echo: [p", "echo: [p@e2e.test] he"];
        assert!(streamed(&json!([parts[0], parts[1], parts[2], reply]), reply), "the last draft all of it");
        assert!(streamed(&json!(parts), reply), "parts alone");
        assert!(!streamed(&json!([reply]), reply), "only the whole reply: it never streamed");
        assert!(!streamed(&json!([]), reply), "no draft");
        assert!(!streamed(&json!(["echo", "something else"]), reply), "a draft that is not a beginning of it");
        assert!(!streamed(&json!(null), reply), "no list");
    }
}
