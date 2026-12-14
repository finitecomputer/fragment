//! A private agent (docs/api.md, "A private agent"; FIN-622, milestone
//! 1): the deployment lists the suite's operator's private home
//! (`FRAGMENT_PRIVATE_HOMES`), whose door here is the real passkey door
//! (crates/identity-door), trusting the key the admin asks it with
//! (`PRIVATE_HOME_KEY`). The home's own page is a stand-in on the door's
//! origin (a home's shell is a cell of its own, which this run doesn't
//! start): it lets the pages `framed_by` names frame it, as a home's
//! shell does once its `FRAGMENT_EMBEDDED_BY` names the platform, and
//! every other path is the door's. Valid: the operator's own view names
//! their home and anyone else's nothing; the shell's page may frame it;
//! asked, the door is asked for the operator's own email, never the
//! request's, and its invite is where they go; Settings offers it, and the
//! sidebar's row shows the home's page in a frame, at 1280 and at 390
//! (pressed in the sidebar a narrow shell slides out), once the home lets
//! the platform frame it (a home that doesn't shows nothing there: the
//! browser blocks it). When the page reads its person again and no home
//! lists them (another tab switched accounts), the row, the home's window
//! and its frame go. Replay: asked again, another invite (each ask signed
//! afresh, so the door's replay check refuses none of ours). Invalid:
//! anyone else is refused, the door never asked. Each answered ask is in
//! the operators' log. Local alone: a hosted run's deployment lists no
//! home of the suite's.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use fragment_fakes::http::{Request, Response, Server};
use fragment_identity_door::passkeys::PasskeysConfig;
use fragment_identity_door::{Client, Config, Door};
use fragment_nip98::Keys;
use serde_json::{json, Value};

use super::passkeys::{said, shown_words, shows, type_back};
use crate::api::Api;
use crate::devstack;
use crate::{Need, Suite};

/// The door's own secret (its state's seal, its verifiers and nonces).
const DOOR_SECRET: &[u8] = b"the e2e private home's door's own secret, 32 bytes or more";
const WAIT: Duration = Duration::from_secs(20);

/// What the home's own page says, in a frame that shows it.
const HOME_SAYS: &str = "a private home";

/// The address the door's Continue gives the home's owner on the page that
/// embeds it (identity-door's passkeys.rs `HOME_WINDOW`).
const PRIVATE_WINDOW: &str = "#private";

/// The operator's private home, for the run: its origin (the stand-in
/// page's, the door's), where the door keeps its state, the key it trusts
/// to ask it for invites, and whom its page lets frame it.
pub struct PrivateHome {
    pub url: String,
    pub state: PathBuf,
    pub inviter: Keys,
    /// The page's `frame-ancestors`: `'none'`, a shell's own, until the
    /// lane names the node's origin.
    pub framed_by: Arc<Mutex<String>>,
    _front: Server,
    _door: Door,
}

impl PrivateHome {
    /// A door on a port of its own under `scratch`, trusting a new key,
    /// `embedder` (the node's origin) the page it goes back to once its
    /// owner's account is made.
    pub fn start(scratch: &Path, embedder: &str) -> Result<PrivateHome> {
        let port = devstack::free_port()?;
        let framed_by = Arc::new(Mutex::new("'none'".to_string()));
        let (by, door_at) = (framed_by.clone(), format!("http://127.0.0.1:{port}"));
        let client = reqwest::blocking::Client::builder().redirect(reqwest::redirect::Policy::none()).timeout(WAIT).build()?;
        let front = Server::start(
            0,
            Arc::new(move |r: &Request| {
                if r.method == "GET" && r.path == "/" {
                    let ancestors = by.lock().expect("the home's lock is never poisoned").clone();
                    let page = format!("<!doctype html><title>A private home</title><p id=\"home\">{HOME_SAYS}</p>");
                    return Response::bytes(200, "text/html; charset=utf-8", page.into_bytes()).with_header("content-security-policy", &format!("frame-ancestors {ancestors}"));
                }
                to_door(&client, &door_at, r)
            }),
        )?;
        let url = format!("http://localhost:{}", front.port);
        let state = scratch.join("private-home-door");
        std::fs::create_dir_all(&state)?;
        std::fs::set_permissions(&state, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        let inviter = Keys::generate();
        let passkeys = PasskeysConfig {
            rp_id: "localhost".into(),
            origin: reqwest::Url::parse(&url)?,
            rp_name: "A private home".into(),
            state_dir: state.clone(),
            inviter: Some(inviter.pubkey_hex().to_string()),
            // where the owner's Continue goes back to (`Passkeys::onward`);
            // this lane frames the home's own page, never the door's sign-in
            // (the embed lane's)
            embedded_by: Some(embedder.to_string()),
        };
        // the home's door signs people in to the home's own cell, its one
        // client: this run starts no such cell, so its callback goes unused
        let client = Client::with_secret(crate::DOOR_CLIENT, crate::DOOR_KEY, &[format!("{url}/auth/callback").as_str()])?;
        let door = Door::start(Config::with_passkeys(([127, 0, 0, 1], port).into(), &url, DOOR_SECRET.to_vec(), passkeys, vec![client])?)?;
        Ok(PrivateHome { url, state, inviter, framed_by, _front: front, _door: door })
    }

    /// The node's `FRAGMENT_PRIVATE_HOMES` and key: this home, `operator`'s.
    pub fn vars(&self, operator: &Keys) -> devstack::PrivateHomesVars {
        let homes = json!([{ "npub": fragment_core::npub::encode(operator.pubkey_hex()), "door": self.url }]).to_string();
        devstack::PrivateHomesVars { homes, key: self.inviter.secret_hex() }
    }

}

/// `r`, sent on to the door at `door_at` as it came (its method, path,
/// query, body and the headers the door reads), and the door's answer.
fn to_door(client: &reqwest::blocking::Client, door_at: &str, r: &Request) -> Response {
    let method = reqwest::Method::from_bytes(r.method.as_bytes()).unwrap_or(reqwest::Method::GET);
    let mut ask = client.request(method, format!("{door_at}{}", r.target)).body(r.body.clone());
    for h in ["authorization", "content-type", "cookie", "origin", "sec-fetch-dest", "sec-fetch-mode", "sec-fetch-site"] {
        if let Some(v) = r.header(h) {
            ask = ask.header(h, v);
        }
    }
    let Ok(answer) = ask.send() else {
        return Response::bytes(502, "text/plain", b"the home's door did not answer".to_vec());
    };
    let status = answer.status().as_u16();
    let headers: Vec<(String, String)> = answer
        .headers()
        .iter()
        .filter(|(k, _)| !matches!(k.as_str(), "content-length" | "transfer-encoding" | "connection"))
        .filter_map(|(k, v)| Some((k.to_string(), v.to_str().ok()?.to_string())))
        .collect();
    let body = answer.bytes().map(|b| b.to_vec()).unwrap_or_default();
    Response { status, headers, body, ..Response::bytes(status, "", vec![]) }
}

/// `page` at `w`×`h`, once the page has had the resize: a viewport's
/// change returns before the page sees it, and the shell lays its sidebars
/// out again on one. Whether it came.
fn resize(b: &mut crate::browser::Lease, page: &crate::browser::Page, w: u32, h: u32, mobile: bool) -> Result<bool> {
    b.eval(page, "window.__resized = false, window.__hearsResize ||= (addEventListener('resize', () => { window.__resized = true }), true), true")?;
    b.viewport(page, w, h, mobile)?;
    Ok(b.until(page, &format!("window.__resized && innerWidth === {w}"), WAIT))
}

/// The emails the door keeping its state in `state` holds an invite for,
/// as its state file says.
fn invited_at(state: &Path) -> Vec<String> {
    let file: Value = std::fs::read(state.join("accounts.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
    file["invites"].as_array().into_iter().flatten().filter_map(|i| i["email"].as_str().map(str::to_string)).collect()
}

pub fn private_agent(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("private-agent", &[Need::Node, Need::Deployment, Need::Chrome]) {
        return Ok(());
    }
    let Some(home) = s.private_home.as_ref() else {
        s.ok("the run's node lists the operator's private home", false, "no home started");
        return Ok(());
    };
    let (door, state, framed_by) = (home.url.clone(), home.state.clone(), home.framed_by.clone());
    let invited = || invited_at(&state);
    let email = "operator@e2e.test";
    let session = api.sign_in(email)?;
    let _ = api.approve(&session, &s.operator);
    let operator = s.operator.clone();
    let stranger = api.person()?;

    // whose home is where: the operator's own view, and the shell's page
    let me = api.signed(&operator, "GET", "/api/identities/me", None)?;
    let theirs = api.signed(&stranger, "GET", "/api/identities/me", None)?;
    s.ok(
        "the operator's own view names their private home, by its origin; anyone else's names none",
        me.status == 200 && me.body["privateHome"] == json!({ "origin": door }) && theirs.status == 200 && theirs.body.get("privateHome").is_none(),
        json!([me.body.get("privateHome"), theirs.body.get("privateHome")]),
    );
    let shell = api.external(&format!("{}/", api.base))?;
    let csp = shell.header("content-security-policy");
    s.ok("the shell's page may frame the private homes the deployment lists (frame-src)", csp.split(';').any(|d| d.trim().starts_with("frame-src") && d.split_whitespace().any(|w| w == door)), &csp);

    // the ask: the operator's own email, never anyone else's
    let refused = api.signed(&stranger, "POST", "/api/admin/private-agent", None)?;
    s.ok("anyone else is refused (403), the home's door never asked", refused.status == 403 && invited().is_empty(), &refused);
    let asked = api.signed(&operator, "POST", "/api/admin/private-agent", Some(&json!({ "email": "someone-else@e2e.test" })))?;
    let url = asked.body["url"].as_str().unwrap_or("").to_string();
    s.ok(
        "asked, the door's invite for the operator's own email (never the request's) is where they go",
        asked.status == 200 && asked.body["invited"] == true && url.starts_with(&format!("{door}/invite/")) && invited() == [email],
        json!([asked.body, invited()]),
    );
    let again = api.signed(&operator, "POST", "/api/admin/private-agent", None)?;
    s.ok(
        "asked again, another invite: each ask is signed afresh, so the door's replay check refuses none",
        again.status == 200 && again.body["invited"] == true && again.body["url"] != asked.body["url"] && invited() == [email],
        &again,
    );
    let log = api.signed(&operator, "GET", "/api/admin/log", None)?;
    let noted = log.body["entries"].as_array().into_iter().flatten().filter(|e| e["action"] == "private-agent" && e["target"] == me.body["id"]).count();
    s.ok("each answered ask is in the operators' log, naming the operator", noted == 2, format!("{noted} entries"));

    shell_offers(s, api, &operator, &session, &door, &framed_by, &state)
}

/// The operator's shell: Settings' New agent offers New private agent in
/// its dialog (alone while they have no agent, beside another's name once
/// they have one), and the sidebar's row frames their home, at 1280 and
/// 390, for as long as the page's person is theirs; pressed, their invite
/// at the home's door (`state` its state), whose Continue brings them
/// back with the home's window open; anyone else's offers neither.
fn shell_offers(s: &mut Suite, api: &Api, operator: &Keys, session: &str, door: &str, framed_by: &Mutex<String>, state: &Path) -> Result<()> {
    let Some(mut b) = s.browser()? else {
        s.ok("Chrome is installed for the operator's shell (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let shots = s.dir("private-agent");
    let new_agent = "[...document.querySelectorAll('#settings-page button')].find(x => x.textContent.trim() === 'New agent' && x.getClientRects().length)";
    let offer = "document.querySelector('#new-agent[open] .agent-add-private-open')";
    let named = "document.querySelector('#new-agent[open] .agent-add-name')";
    let row = "document.getElementById('private-link')";
    // whole in the viewport
    let whole = |el: &str| format!("(() => {{ const r = ({el})?.getBoundingClientRect(); return !!r && r.width > 0 && r.left >= 0 && r.right <= innerWidth && r.top >= 0 && r.bottom <= innerHeight; }})()");
    let open_dialog = format!("(document.getElementById('new-agent')?.open || ({new_agent})?.click(), true)");
    let dialog_says = "document.getElementById('new-agent')?.innerText ?? ''";
    // whole in the viewport, and what is drawn at its middle (not under a pane)
    let on_top = |el: &str| format!("(() => {{ const e = {el}; const r = e?.getBoundingClientRect(); if (!r || !(r.width > 0 && r.left >= 0 && r.right <= innerWidth)) return false; const at = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); return !!at && e.contains(at); }})()");
    b.set_cookie(&format!("{}/", api.base), "fragment_session", session)?;
    let page = b.open(&format!("{}/settings", api.base))?;
    b.viewport(&page, 1280, 800, false)?;
    // no agent yet: New agent's dialog offers the private one alone
    let listed = b.until(&page, &format!("location.pathname === '/settings' && !!{new_agent} && !{row}.hidden"), WAIT);
    b.eval(&page, &open_dialog)?;
    let alone = b.until(&page, &format!("!!{offer} && {offer}.checkVisibility() && document.activeElement === {offer} && !document.querySelector('#new-agent .agent-add-name')?.checkVisibility()"), WAIT);
    let _ = b.screenshot(&page, &shots.join("dialog-alone-1280.png"));
    s.ok("with no agent yet, Settings' New agent offers New private agent alone in its dialog (no name asked), and the sidebar a row for their home", listed && alone, b.eval(&page, dialog_says)?);
    b.eval(&page, "document.getElementById('new-agent')?.close(), true")?;
    // with one: another's name, and the private one beside it
    let agent = s.named(api, operator, "pa-agent")?;
    let made = api.signed(operator, "POST", "/api/fragments", Some(&json!({ "name": agent, "template": "agent", "title": "Wren" })))?;
    anyhow::ensure!(made.status == 200, "the operator's agent: {made}");
    // on their roster with no computer: an operator's agent on the platform
    let hosted = api.signed(operator, "PUT", &format!("/api/platform/agents/{agent}"), None)?;
    anyhow::ensure!(hosted.status == 200, "the operator's agent on the platform: {hosted}");
    b.reload(&page)?;
    b.until(&page, &format!("location.pathname === '/settings' && !!{new_agent} && (document.getElementById('settings-page')?.innerText ?? '').includes('Wren')"), WAIT);
    b.eval(&page, &open_dialog)?;
    let both = b.until(&page, &format!("!!{named} && {named}.checkVisibility() && !!{offer} && {offer}.checkVisibility() && {}", whole(offer)), WAIT);
    let _ = b.screenshot(&page, &shots.join("dialog-1280.png"));
    resize(&mut b, &page, 390, 844, true)?;
    b.eval(&page, &open_dialog)?;
    let fits = b.until(&page, &format!("!!{named} && {} && {}", whole(named), whole(offer)), WAIT);
    let _ = b.screenshot(&page, &shots.join("dialog-390.png"));
    s.ok("with an agent, New agent's dialog asks another's name and offers New private agent beside it, whole at 1280 and at 390", both && fits, b.eval(&page, dialog_says)?);
    b.eval(&page, "document.getElementById('new-agent')?.close(), true")?;

    // the sidebar's row frames the home, its passkeys let in; a home that
    // lets no page frame it (a shell's own answer) shows nothing there
    resize(&mut b, &page, 1280, 800, false)?;
    b.until(&page, &on_top(row), WAIT);
    b.click(&page, "#private-link")?;
    let framed = format!("[...document.querySelectorAll('iframe')].find(f => f.src === {:?})", format!("{door}/"));
    let open = b.until(&page, &format!("!!{framed} && {framed}.checkVisibility()"), WAIT);
    let allow = b.eval(&page, &format!("{framed}?.allow ?? ''"))?;
    let says = |b: &mut crate::browser::Lease| b.eval_in_frame(&page, &format!("{door}/"), "document.getElementById('home')?.textContent ?? ''").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    let refusing = Instant::now();
    let mut seen_refusing = String::new();
    while refusing.elapsed() < Duration::from_secs(5) && seen_refusing.is_empty() {
        seen_refusing = says(&mut b);
        std::thread::sleep(Duration::from_millis(250));
    }
    s.ok(
        "its row opens the home's origin in a frame, its passkeys let in; while the home lets no page frame it, the frame shows nothing of it (the browser blocks it)",
        open && allow.as_str().is_some_and(|a| a.contains(&format!("publickey-credentials-get {door}"))) && seen_refusing.is_empty(),
        json!({ "allow": allow, "the frame said, in 5 s": seen_refusing }),
    );
    let node = reqwest::Url::parse(&api.base)?.origin().ascii_serialization();
    *framed_by.lock().expect("the home's lock is never poisoned") = node.clone();
    b.eval(&page, &format!("{framed}.src = {framed}.src, true"))?;
    let shown = Instant::now();
    let mut seen = String::new();
    while shown.elapsed() < WAIT && seen != HOME_SAYS {
        seen = says(&mut b);
        std::thread::sleep(Duration::from_millis(250));
    }
    let _ = b.screenshot(&page, &shots.join("framed-1280.png"));
    s.ok(
        "once the home lets the platform frame it (frame-ancestors naming this page's origin, as a home's FRAGMENT_EMBEDDED_BY makes it say), the frame shows the home's own page beside the sidebar's row",
        seen == HOME_SAYS && b.eval(&page, &format!("!{row}.hidden && {row}.checkVisibility()"))? == true,
        json!({ "frame-ancestors": node, "the frame says": seen }),
    );

    // at 390, the row in the sidebar a narrow shell slides out: opened once
    // the page has had the resize (the shell closes its sidebar on one)
    resize(&mut b, &page, 390, 844, true)?;
    b.eval(&page, "document.getElementById('toggle-left')?.click(), true")?;
    b.until(&page, &on_top(row), WAIT);
    let _ = b.screenshot(&page, &shots.join("row-390.png"));
    // and still so once shot
    let row_fits = b.until(&page, &on_top(row), WAIT);
    s.ok("at 390 the row is whole in the sidebar a narrow shell slides out, on top of what is under it", row_fits, b.eval(&page, &format!("JSON.stringify({row}.getBoundingClientRect())"))?);
    // pressed there, the sidebar goes and the home's window is what shows
    b.click(&page, "#private-link")?;
    let whole = b.until(&page, &on_top(&framed), WAIT);
    let says_390 = says(&mut b);
    // shot once the sidebar has finished leaving (no finite motion left)
    b.until(&page, "document.getAnimations().every(a => a.playState !== 'running' || a.effect?.getComputedTiming().iterations === Infinity)", WAIT);
    let _ = b.screenshot(&page, &shots.join("framed-390.png"));
    let still = b.until(&page, &on_top(&framed), WAIT);
    s.ok(
        "at 390, pressed in the sidebar, the sidebar goes and the home's own page is what shows, whole, in its window",
        whole && still && says_390 == HOME_SAYS,
        json!({ "the frame says": says_390, "the frame": b.eval(&page, &format!("JSON.stringify({framed}?.getBoundingClientRect())"))? }),
    );

    // the person behind this page changes (another tab signed in as someone
    // else), then this page's own view of them is read again, as a new
    // picture makes it: the row follows that view, and the home's window
    // and its frame go with it, so the person before's home is never shown
    resize(&mut b, &page, 1280, 800, false)?;
    let home_left = format!("[!{row}.hidden, !!document.querySelector('#stack .pane[data-key^=\"private:\"]'), [...document.querySelectorAll('iframe')].some(f => (f.src || '').startsWith({door:?}))]");
    let before = b.eval(&page, &home_left)?;
    // whether the home's frame is still in the page as the row hides: gone
    // with it, not once its window has finished closing
    b.eval(&page, &format!("window.__frameAtHide = null, new MutationObserver(() => {{ if ({row}.hidden && window.__frameAtHide === null) window.__frameAtHide = [...document.querySelectorAll('iframe')].some(f => (f.src || '').startsWith({door:?})); }}).observe({row}, {{ attributes: true, attributeFilter: ['hidden'] }}), true"))?;
    let other = api.sign_in(&format!("private-agent-stranger-{}@e2e.test", crate::api::now_s()))?;
    b.set_cookie(&format!("{}/", api.base), "fragment_session", &other)?;
    let picture = shots.join("picture.png");
    std::fs::write(&picture, super::faces::orange())?;
    b.choose_files(&page, ".profile-picture input[type=file]", &[&picture])?;
    let gone = b.until(&page, &format!("(([row, pane, frame]) => !row && !pane && !frame)({home_left})"), WAIT);
    let at_hide = b.eval(&page, "window.__frameAtHide")?;
    s.ok(
        "when this page reads its person again and it is someone no home lists (another tab switched accounts), the row, the home's window and its frame all go, the frame as the row hides",
        before == json!([true, true, true]) && gone && at_hide == json!(false),
        json!({ "row, window, frame before": before, "after": b.eval(&page, &home_left)?, "frame there as the row hid": at_hide }),
    );
    b.set_cookie(&format!("{}/", api.base), "fragment_session", session)?;
    b.reload(&page)?;
    b.until(&page, &format!("location.pathname === '/settings' && !{row}.hidden"), WAIT);

    // pressed, the browser goes to the home's door, the invite's page
    b.viewport(&page, 1280, 800, false)?;
    b.eval(&page, "history.pushState(null, '', '/settings'); dispatchEvent(new PopStateEvent('popstate')); true")?;
    b.until(&page, &format!("!!{new_agent}"), WAIT);
    b.eval(&page, &open_dialog)?;
    b.until(&page, &format!("!!{offer} && {offer}.checkVisibility()"), WAIT);
    b.eval(&page, &format!("({offer}).click(), true"))?;
    let went = b.until(&page, &format!("location.href.startsWith({:?}) && document.querySelector('main')?.dataset.ready === '1'", format!("{door}/invite/")), WAIT);
    let _ = b.screenshot(&page, &shots.join("invite-1280.png"));
    s.ok("pressed, the browser goes to the operator's own invite at their home's door", went, b.eval(&page, "location.href")?);

    // the owner's setup there, top-level (the passkey is made at the door's
    // own page), and its Continue back to this page, the home's window
    // asked for: the home's embedder (the node, here), its one way back
    let phone = b.authenticator(&page)?;
    let words = shown_words(&mut b, &page);
    type_back(&mut b, &page, &words)?;
    b.until(&page, &shows("enroll"), WAIT);
    b.eval(&page, "document.querySelector('#enroll button').click(), true")?;
    let made = b.until(&page, &shows("made"), WAIT) && b.passkeys_on(&page, &phone)? == 1;
    let back = format!("{node}/{PRIVATE_WINDOW}");
    let onward = b.eval(&page, "document.querySelector('#made a')?.href ?? ''")?;
    let _ = b.screenshot(&page, &shots.join("made-1280.png"));
    resize(&mut b, &page, 390, 844, true)?;
    let made_fits = b.until(&page, &on_top("document.querySelector('#made a')"), WAIT);
    let _ = b.screenshot(&page, &shots.join("made-390.png"));
    s.ok(
        "the owner's account made at their home's door, its Continue goes back to the page that embeds the home, the home's window asked for (/#private), whole at 1280 and 390",
        made && onward == json!(back) && made_fits,
        json!({ "Continue": onward, "the door said": said(&mut b, &page).0 }),
    );

    // Continue: this page again, the address put back, the home's window
    // open over it and the home's own page in it, and no first run behind
    // it (no agent of the platform's made: theirs is in the home)
    let theirs = |api: &Api| -> Vec<String> {
        let list = api.signed(operator, "GET", "/api/fragments", None).ok().map(|r| r.body).unwrap_or(Value::Null);
        list["fragments"].as_array().into_iter().flatten().filter_map(|f| f["name"].as_str().map(str::to_string)).collect()
    };
    let before = theirs(api);
    resize(&mut b, &page, 1280, 800, false)?;
    b.click(&page, "#made a")?;
    let returned = |b: &mut crate::browser::Lease| {
        let open = b.until(&page, &format!("location.origin === {node:?} && location.hash === '' && {}", on_top(&framed)), WAIT);
        let shown = Instant::now();
        let mut seen = String::new();
        while open && shown.elapsed() < WAIT && seen != HOME_SAYS {
            seen = says(b);
            std::thread::sleep(Duration::from_millis(250));
        }
        b.until(&page, "document.getAnimations().every(a => a.playState !== 'running' || a.effect?.getComputedTiming().iterations === Infinity)", WAIT);
        (open && seen == HOME_SAYS, json!({ "at": b.eval(&page, "location.href").unwrap_or(Value::Null), "the frame says": seen }))
    };
    let (at_1280, seen_1280) = returned(&mut b);
    let _ = b.screenshot(&page, &shots.join("returned-1280.png"));
    // the same link at 390, from a page with no home's window (it is
    // never kept over a reload)
    resize(&mut b, &page, 390, 844, true)?;
    b.navigate(&page, &format!("{}/settings", api.base))?;
    let closed = b.until(&page, &format!("location.pathname === '/settings' && !!{new_agent} && !{framed}"), WAIT);
    b.navigate(&page, &back)?;
    let (at_390, seen_390) = returned(&mut b);
    let _ = b.screenshot(&page, &shots.join("returned-390.png"));
    let after = theirs(api);
    s.ok(
        "Continue lands back on this page with the address put back and the home's window open, its own page in it, at 1280 and at 390, and no first run makes an agent behind it",
        at_1280 && closed && at_390 && after == before,
        json!({ "1280": seen_1280, "390": seen_390, "theirs before": before, "after": after }),
    );

    // asked again, now that the home has their account: no invite, the
    // home's window opens here, and the browser stays on this page
    resize(&mut b, &page, 1280, 800, false)?;
    b.navigate(&page, &format!("{}/settings", api.base))?;
    b.until(&page, &format!("location.pathname === '/settings' && !!{new_agent} && !{framed}"), WAIT);
    b.eval(&page, &open_dialog)?;
    b.until(&page, &format!("!!{offer} && {offer}.checkVisibility()"), WAIT);
    b.eval(&page, &format!("({offer}).click(), true"))?;
    let stayed = b.until(&page, &format!("location.origin === {node:?} && !document.getElementById('new-agent')?.open && {}", on_top(&framed)), WAIT);
    let _ = b.screenshot(&page, &shots.join("account-1280.png"));
    s.ok(
        "pressed once the home has their account, the dialog closes and the home's window opens on this page, which the browser stays on (no invite)",
        stayed && invited_at(state).is_empty(),
        json!({ "at": b.eval(&page, "location.href")?, "invites": invited_at(state) }),
    );
    b.close(page)?;

    // anyone else: neither
    b.set_cookie(&format!("{}/", api.base), "fragment_session", &other)?;
    let theirs = b.open(&format!("{}/settings", api.base))?;
    b.viewport(&theirs, 1280, 800, false)?;
    let drawn = b.until(&theirs, "location.pathname === '/settings' && (document.getElementById('settings-page')?.innerText ?? '').includes('Agents')", WAIT);
    let offered = b.eval(&theirs, &format!("!!{new_agent} || !{row}.hidden"))?;
    let _ = b.screenshot(&theirs, &shots.join("none-1280.png"));
    s.ok("anyone else's shell offers no private agent (with no agent and no home, no New agent at all), and no row for a home", drawn && offered == false, b.eval(&theirs, "document.getElementById('settings-page')?.innerText ?? ''")?);
    Ok(())
}
