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

use crate::api::Api;
use crate::devstack;
use crate::{Need, Suite};

/// The door's own secret (its state's seal, its verifiers and nonces).
const DOOR_SECRET: &[u8] = b"the e2e private home's door's own secret, 32 bytes or more";
const WAIT: Duration = Duration::from_secs(20);

/// What the home's own page says, in a frame that shows it.
const HOME_SAYS: &str = "a private home";
/// Where a home's pairing's ticket comes back (`fragment_core::places`).
const PAIRED: &str = fragment_core::places::PAIRED_PATH;
/// The home of the person `wiped_tickets` wipes: an origin alone, as no
/// call of that check reaches it.
const WIPED_DOOR: &str = "http://127.0.0.1:9";

/// The operator's private home, for the run: its origin (the stand-in
/// page's, the door's), where the door keeps its state, the key it trusts
/// to ask it for invites, and whom its page lets frame it.
pub struct PrivateHome {
    pub url: String,
    pub state: PathBuf,
    pub inviter: Keys,
    /// The key of a second person the node lists a home for, at
    /// `WIPED_DOOR`: one this lane wipes (`wiped_tickets`), never the
    /// operator, whom other lanes need.
    pub wiped: Keys,
    /// The page's `frame-ancestors`: `'none'`, a shell's own, until the
    /// lane names the node's origin.
    pub framed_by: Arc<Mutex<String>>,
    /// Another person's home, a real cell (`home_cell`), its port held
    /// from the run's start so the node lists it from its first boot.
    pub cell: super::home_places::HomeSeat,
    _front: Server,
    _door: Door,
}

impl PrivateHome {
    /// A door on a port of its own under `scratch`, trusting a new key.
    pub fn start(scratch: &Path) -> Result<PrivateHome> {
        let port = devstack::free_port()?;
        let framed_by = Arc::new(Mutex::new("'none'".to_string()));
        let (by, door_at) = (framed_by.clone(), format!("http://127.0.0.1:{port}"));
        let client = reqwest::blocking::Client::builder().redirect(reqwest::redirect::Policy::none()).timeout(WAIT).build()?;
        let front = Server::start(
            0,
            Arc::new(move |r: &Request| {
                // where its pairing's ticket comes back (docs/api.md, Places):
                // a home's shell redeems it; this lane redeems it itself
                if r.method == "GET" && r.path == PAIRED {
                    let page = "<!doctype html><title>A private home</title><p id=\"paired\">pairing</p>";
                    return Response::bytes(200, "text/html; charset=utf-8", page.as_bytes().to_vec());
                }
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
            // this lane frames the home's own page, never the door's sign-in
            // (the embed lane's)
            embedded_by: None,
        };
        // the home's door signs people in to the home's own cell, its one
        // client: this run starts no such cell, so its callback goes unused
        let client = Client::with_secret(crate::DOOR_CLIENT, crate::DOOR_KEY, &[format!("{url}/auth/callback").as_str()])?;
        let door = Door::start(Config::with_passkeys(([127, 0, 0, 1], port).into(), &url, DOOR_SECRET.to_vec(), passkeys, vec![client])?)?;
        let cell = super::home_places::HomeSeat::new()?;
        Ok(PrivateHome { url, state, inviter, wiped: Keys::generate(), framed_by, cell, _front: front, _door: door })
    }

    /// The node's `FRAGMENT_PRIVATE_HOMES` and key: this home, `operator`'s,
    /// the home of the person `wiped_tickets` wipes, and the home cell's,
    /// its owner's.
    pub fn vars(&self, operator: &Keys) -> devstack::PrivateHomesVars {
        let npub = |k: &Keys| fragment_core::npub::encode(k.pubkey_hex());
        let homes = json!([
            { "npub": npub(operator), "door": self.url },
            { "npub": npub(&self.wiped), "door": WIPED_DOOR },
            { "npub": npub(&self.cell.owner), "door": self.cell.url },
        ])
        .to_string();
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
pub(super) fn resize(b: &mut crate::browser::Lease, page: &crate::browser::Page, w: u32, h: u32, mobile: bool) -> Result<bool> {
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
    if !s.section("private-agent", &[Need::Node, Need::Deployment, Need::Chrome, Need::Fakes]) {
        return Ok(());
    }
    let Some(home) = s.private_home.as_ref() else {
        s.ok("the run's node lists the operator's private home", false, "no home started");
        return Ok(());
    };
    let (door, state, framed_by, wiped) = (home.url.clone(), home.state.clone(), home.framed_by.clone(), home.wiped.clone());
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

    shell_offers(s, api, &operator, &session, &door, &framed_by)?;
    places(s, api, &operator, &session, &door)?;
    wiped_tickets(s, api, &wiped)
}

/// A wipe ends its person's place tickets, as it ends their keys and
/// sessions (registry wipe.rs `end_access`): a pairing ticket they were
/// sent before it began is refused after (401), so no key is added to the
/// identity being wiped, and no mail tells them of one. Valid: their
/// ticket, before. Invalid: the same ticket, once the wipe began.
fn wiped_tickets(s: &mut Suite, api: &Api, wiped: &Keys) -> Result<()> {
    use crate::api::{url_enc, Call};
    let Some(wiper) = s.wiper.clone() else {
        return Ok(());
    };
    let npub = |k: &Keys| fragment_core::npub::encode(k.pubkey_hex());
    let email = format!("places-wiped-{}@e2e.test", crate::api::now_s());
    let session = api.sign_in(&email)?;
    let approved = api.approve(&session, wiped)?;
    let me = api.signed(wiped, "GET", "/api/identities/me", None)?;
    let id = me.body["id"].as_str().unwrap_or_default().to_string();
    let home = Keys::generate();
    let state = "a-wiped-places-state-0123456789";
    let url = format!("{}/places/pair?for={}&key={}&state={state}", api.base, url_enc(WIPED_DOOR), npub(&home));
    let sent = api.call(Call { method: "GET", url, cookie: Some(format!("fragment_session={session}")), ..Call::default() })?;
    let ticket = sent
        .header("location")
        .strip_prefix(&format!("{WIPED_DOOR}{PAIRED}#ticket="))
        .and_then(|rest| rest.split_once("&state="))
        .map(|(t, _)| t.to_string())
        .unwrap_or_default();
    anyhow::ensure!(
        approved.status == 200 && me.body["privateHome"] == json!({ "origin": WIPED_DOOR }) && fragment_core::places::ticket_ok(&ticket),
        "the person to wipe has their home, and a pairing's ticket for it: {} {} {}",
        approved.status,
        me.body,
        sent.header("location")
    );
    let wipe = api.signed(&wiper, "POST", &format!("/api/people/{id}/wipe"), Some(&json!({ "confirm": id })))?;
    let redeemed = api.signed(&home, "POST", "/api/places/pair", Some(&json!({ "ticket": ticket })))?;
    // a key added is mailed at once (the places lane's check waits for it)
    std::thread::sleep(Duration::from_secs(2));
    let tail = npub(&home)[npub(&home).len() - 8..].to_string();
    let mailed = s.mail.sent_to(&email).into_iter().filter(|m| m.subject.contains(&tail)).count();
    s.ok(
        "a wipe ends its person's pairing tickets: one sent before it began is refused after (401), no key is added to the identity being wiped, and no mail says one was",
        wipe.status == 200 && redeemed.status == 401 && mailed == 0,
        json!([wipe.status, redeemed.status, redeemed.body, mailed]),
    );
    Ok(())
}

/// The operator's shell: Settings' New agent offers New private agent in
/// its dialog (alone while they have no agent, beside another's name once
/// they have one), and the sidebar's row frames their home, at 1280 and
/// 390, for as long as the page's person is theirs; anyone else's offers
/// neither.
fn shell_offers(s: &mut Suite, api: &Api, operator: &Keys, session: &str, door: &str, framed_by: &Mutex<String>) -> Result<()> {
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

/// A person's places (docs/api.md, "Places"; FIN-1266): the operator's
/// home pairs a key of its own with no page between, then acts here with
/// it across origins. Valid: signed in, `/places/pair` sends a one-use
/// ticket straight to the home's own page (in a real browser too), which
/// the home redeems signed by its key; their view names the place and its
/// key, and Settings shows it, at 1280 and 390. A listed place's page
/// reads a signed call's answer (CORS), never a cookie's; its key opens
/// their live list by a one-use ticket from its page, and a fragment's
/// page in a frame of its page, shown there alone. Invalid: a place not
/// theirs (another origin, or anyone else's home), a ticket spent, another
/// key's, a key that is no place's, another page's ticket. Replay: each
/// ticket once. Reverse: Disconnect (revoking the key) ends its ticket,
/// its socket's next ticket, its frame sessions, and the place pairs a new
/// key after.
fn places(s: &mut Suite, api: &Api, operator: &Keys, session: &str, door: &str) -> Result<()> {
    use crate::api::{url_enc, Call};
    use super::isolation::as_browser;
    use super::shell::{told, watching};
    let cookie = format!("fragment_session={session}");
    let npub = |k: &Keys| fragment_core::npub::encode(k.pubkey_hex());
    let pair_url = |origin: &str, key: &str, state: &str| format!("{}/places/pair?for={}&key={key}&state={state}", api.base, url_enc(origin));
    let pair_page = |url: String, cookie: Option<String>| api.call(Call { method: "GET", url, cookie, ..Call::default() });
    let ticket_of = |location: &str, state: &str| -> Option<String> {
        let rest = location.strip_prefix(&format!("{door}{PAIRED}#ticket="))?;
        let (ticket, back) = rest.split_once("&state=")?;
        (back == state).then(|| ticket.to_string())
    };
    let me = || api.signed(operator, "GET", "/api/identities/me", None).map(|r| r.body);
    let evil = "http://evil.localhost:9";
    let state = "a-places-state-0123456789";

    // before: their view names the place, unpaired; signed out, they sign in first
    let before = me()?;
    s.ok("their own view names their place by its origin, with no key while unpaired", before["places"] == json!([{ "origin": door }]), &before["places"]);
    let home = Keys::generate();
    let out = pair_page(pair_url(door, &npub(&home), state), None)?;
    s.ok(
        "signed out, pairing sends them to sign in first, back to the same pairing after",
        out.status == 302 && out.header("location").contains(&format!("/auth/login?return={}", url_enc("/places/pair?"))),
        out.header("location"),
    );

    // refused, nothing sent: not theirs, or not a state
    let wrong = pair_page(pair_url(evil, &npub(&home), state), Some(cookie.clone()))?;
    let stranger = api.sign_in(&format!("places-stranger-{}@e2e.test", crate::api::now_s()))?;
    let theirs = pair_page(pair_url(door, &npub(&home), state), Some(format!("fragment_session={stranger}")))?;
    let unstated = pair_page(pair_url(door, &npub(&home), "short"), Some(cookie.clone()))?;
    s.ok(
        "a place that is not theirs is told so (403) and sent nothing: another origin, or the operator's home asked by someone else; a state that is none is 400",
        wrong.status == 403 && wrong.header("location").is_empty() && theirs.status == 403 && theirs.header("location").is_empty() && unstated.status == 400,
        format!("{} / {} / {}", wrong.status, theirs.status, unstated.status),
    );

    // valid: a ticket to the home's own page alone, then redeemed by its key
    let sent = pair_page(pair_url(door, &npub(&home), state), Some(cookie.clone()))?;
    let ticket = ticket_of(&sent.header("location"), state).unwrap_or_default();
    s.ok(
        "signed in, pairing sends a one-use ticket straight to the home's own page (no page between), in the URL's fragment, with its state, framed by no page and naming no referrer",
        sent.status == 302 && fragment_core::places::ticket_ok(&ticket) && sent.header("referrer-policy") == "no-referrer" && sent.header("content-security-policy") == "frame-ancestors 'none'",
        format!("{} → {}", sent.status, sent.header("location")),
    );
    let other = Keys::generate();
    let by_other = api.signed(&other, "POST", "/api/places/pair", Some(&json!({ "ticket": ticket })))?;
    let fresh = ticket_of(&pair_page(pair_url(door, &npub(&home), state), Some(cookie.clone()))?.header("location"), state).unwrap_or_default();
    let paired = api.signed(&home, "POST", "/api/places/pair", Some(&json!({ "ticket": fresh })))?;
    let after = me()?;
    let listed = after["keys"].as_array().into_iter().flatten().any(|k| k["npub"] == npub(&home).as_str() && k["place"] == door);
    s.ok(
        "another key's redemption is refused (401) and spends the ticket; the home's key redeems a fresh one: the key is theirs as that place's, and their view names it",
        by_other.status == 401 && paired.status == 200 && paired.body["origin"] == door && paired.body["identity"] == after["id"] && after["places"] == json!([{ "origin": door, "key": npub(&home) }]) && listed,
        json!([by_other.status, paired.body, after["places"]]),
    );
    // every key added to a person is mailed to them: a place's says whose it is
    let email = after["email"].as_str().unwrap_or_default().to_string();
    let tail = npub(&home)[npub(&home).len() - 8..].to_string();
    let mails = |s: &Suite, tail: &str| s.mail.sent_to(&email).into_iter().filter(|m| m.subject.contains(tail)).collect::<Vec<_>>();
    let mailed = s.eventually(WAIT, || mails(s, &tail).iter().any(|m| m.text.contains(&format!("your private home's at {door}"))));
    s.ok("the key added is mailed to its person, naming their home and where Disconnect is", mailed, json!(mails(s, &tail).iter().map(|m| m.text.clone()).collect::<Vec<_>>()));
    let spent = api.signed(&home, "POST", "/api/places/pair", Some(&json!({ "ticket": ticket })))?;
    let replayed = api.signed(&home, "POST", "/api/places/pair", Some(&json!({ "ticket": fresh })))?;
    s.ok("a ticket is spent once: the one another key spent, and the one redeemed, are refused after (401)", spent.status == 401 && replayed.status == 401, format!("{spent} / {replayed}"));

    // CORS: a listed place's page reads a signed call's answer, never a cookie's
    let asked = |origin: &str, method: &str, keys: Option<&Keys>, cookie: Option<String>, preflight: bool| {
        let mut extra = vec![("origin", origin.to_string())];
        if preflight {
            extra.push(("access-control-request-method", "GET".to_string()));
            extra.push(("access-control-request-headers", "authorization".to_string()));
        }
        api.call(Call { method, url: format!("{}/api/identities/me", api.base), keys, cookie, extra, ..Call::default() })
    };
    let pre = asked(door, "OPTIONS", None, None, true)?;
    let pre_evil = asked(evil, "OPTIONS", None, None, true)?;
    let signed = asked(door, "GET", Some(&home), None, false)?;
    let signed_evil = asked(evil, "GET", Some(&home), None, false)?;
    let by_cookie = asked(door, "GET", None, Some(cookie.clone()), false)?;
    s.ok(
        "the home's page is answered a preflight (204, what it may send) and a signed call's answer it may read, never with credentials; another origin, and a cookie's answer, name no origin",
        pre.status == 204
            && pre.header("access-control-allow-origin") == door
            && pre.header("access-control-allow-headers").contains("authorization")
            && signed.status == 200
            && signed.header("access-control-allow-origin") == door
            && signed.header("access-control-allow-credentials").is_empty()
            && pre_evil.header("access-control-allow-origin").is_empty()
            && signed_evil.header("access-control-allow-origin").is_empty()
            && by_cookie.header("access-control-allow-origin").is_empty(),
        json!([pre.status, pre.header("access-control-allow-origin"), signed.header("access-control-allow-origin"), pre_evil.status, signed_evil.header("access-control-allow-origin"), by_cookie.header("access-control-allow-origin")]),
    );

    // the live list, by a one-use ticket from the home's page
    let watch = format!("{}/api/fragments/watch", api.base);
    let mint = |k: &Keys| api.signed(k, "POST", "/api/fragments/watch/ticket", None);
    let socket = |ticket: &str, origin: &str| watching(crate::api::Socket::connect(api, &format!("{watch}?ticket={ticket}"), None, None, Some(origin)).map(|(w, _)| w));
    let unpaired = mint(operator)?;
    let minted = mint(&home)?;
    let t = minted.body["ticket"].as_str().unwrap_or_default().to_string();
    let mut live = socket(&t, door);
    let made = api.create(operator, &s.name("placewatch"))?;
    let changed = told(&mut live);
    let again = socket(&t, door);
    let elsewhere = socket(mint(&home)?.body["ticket"].as_str().unwrap_or_default(), evil);
    let from_shell = socket(mint(&home)?.body["ticket"].as_str().unwrap_or_default(), &api.base);
    s.ok(
        "a key that is no place's gets no ticket (403); the home's key's ticket opens their live list from its page, told of a change; the ticket spent, or from another page (any other origin, the platform's own), opens nothing (401)",
        unpaired.status == 403
            && minted.status == 200
            && made.status == 200
            && changed == json!({ "type": "changed" })
            && again.as_ref().is_err_and(|e| e.contains("401"))
            && elsewhere.as_ref().is_err_and(|e| e.contains("401"))
            && from_shell.as_ref().is_err_and(|e| e.contains("401")),
        json!([unpaired.status, minted.body, changed, again.err(), elsewhere.err(), from_shell.err()]),
    );

    // a fragment's page in a frame of the home's page, shown there alone
    let page = super::isolation::made(api, operator, &s.name("placeframe"), "blank", json!([{ "path": "site/index.html", "text": "<p>inside a place's frame</p>" }]), "members")?;
    let session_for = |k: &Keys, embedder: &str| api.signed(k, "POST", &format!("/api/f/{page}/session"), Some(&json!({ "embedder": embedder })));
    let minted = session_for(&home, door)?;
    let redeemed = as_browser(api, "GET", minted.body["url"].as_str().unwrap_or_default().to_string(), "iframe", "cross-site", "")?;
    let frame_cookie = redeemed.cookies().into_iter().find(|c| c.starts_with("fragment_frame=")).unwrap_or_default();
    let framed = as_browser(api, "GET", api.site_url(&page, ""), "iframe", "cross-site", &frame_cookie)?;
    let (not_listed, no_place, platform) = (session_for(&home, evil)?, session_for(operator, door)?, session_for(&home, &api.base)?);
    s.ok(
        "the home's key opens a members-only page in a frame of the home's page, shown there and in its own frames alone (frame-ancestors 'self' and the home); a page not listed, the platform's, or a key that is no place's mints nothing (403)",
        minted.status == 200
            && minted.body["consentRequired"] == false
            && redeemed.status == 302
            && framed.status == 200
            && framed.text.contains("inside a place's frame")
            && framed.header("content-security-policy") == format!("frame-ancestors 'self' {door}")
            && not_listed.status == 403
            && no_place.status == 403
            && platform.status == 403,
        json!([minted.body, redeemed.status, framed.status, framed.header("content-security-policy"), not_listed.status, no_place.status, platform.status]),
    );
    // its page's socket names the page it speaks to (the hello's
    // `platform`): the home's, signed in by the home's frame session; the
    // platform's, signed in by the platform's own frame (`/auth/frame`).
    // Where outside senders reach its inbox stays the deployment's
    // (`inbox`: its public inbox, else the platform's), never the home's.
    let by_platform = as_browser(api, "GET", format!("{}/auth/frame?name={page}&return=%2F", api.base), "iframe", "same-origin", &cookie)?.header("location");
    let by_platform = as_browser(api, "GET", by_platform, "iframe", "cross-site", "")?;
    let platform_cookie = by_platform.cookies().into_iter().find(|c| c.starts_with("fragment_frame=")).unwrap_or_default();
    let hello = |frame: &str| {
        crate::api::Socket::on_host(api, &page, "__live", None, Some(frame), Some(&api.site_origin(&page))).and_then(|mut live| live.until("hello", 5)).unwrap_or_else(|e| json!({ "error": e.to_string() }))
    };
    let (in_home, in_platform) = (hello(&frame_cookie), hello(&platform_cookie));
    let senders_reach = in_platform["inbox"].as_str().unwrap_or(&api.base).to_string();
    s.ok(
        "its page's live socket, signed in by the home's frame session, names the home's page as the one it speaks to (the hello's platform) and the deployment's as where outside senders reach it (inbox); signed in by the platform's own frame, the platform's",
        in_home["platform"] == door
            && in_home["inbox"] == senders_reach.as_str()
            && in_home["role"] == "owner"
            && in_platform["platform"] == api.base.as_str()
            && in_platform["role"] == "owner",
        json!([in_home, in_platform]),
    );

    // Settings shows it, and Disconnect revokes its key (the reverse)
    let waiting = mint(&home)?.body["ticket"].as_str().unwrap_or_default().to_string();
    settings_place(s, api, session, door, &home)?;
    let once = mails(s, &tail).len();
    s.ok("paired again with the key it holds (the browser's pairing above), nothing is added, and nothing mailed again", once == 1, format!("{once} mails"));
    let gone = me()?;
    let (late, next, late_session) = (socket(&waiting, door), mint(&home)?, session_for(&home, door)?);
    let old_frame = as_browser(api, "GET", api.site_url(&page, ""), "iframe", "cross-site", &frame_cookie)?;
    let again = pair_page(pair_url(door, &npub(&home), state), Some(cookie.clone()))?;
    let renewed = Keys::generate();
    let fresh = ticket_of(&pair_page(pair_url(door, &npub(&renewed), state), Some(cookie.clone()))?.header("location"), state).unwrap_or_default();
    let repaired = api.signed(&renewed, "POST", "/api/places/pair", Some(&json!({ "ticket": fresh })))?;
    s.ok(
        "disconnected, the place has no key, and its old one opens nothing: a ticket it minted before (401), a new one (401), a frame session (401), its frame's page (signed out); it never pairs again (409), and a new key of the place's pairs at once",
        gone["places"] == json!([{ "origin": door }])
            && late.as_ref().is_err_and(|e| e.contains("401"))
            && next.status == 401
            && late_session.status == 401
            && !old_frame.text.contains("inside a place's frame")
            && again.status == 409
            && repaired.status == 200
            && me()?["places"] == json!([{ "origin": door, "key": npub(&renewed) }]),
        json!([gone["places"], late.err(), next.status, late_session.status, old_frame.status, again.status, repaired.status]),
    );
    // a place acts with one key: pairing another revokes the one before
    let newest = Keys::generate();
    let fresh = ticket_of(&pair_page(pair_url(door, &npub(&newest), state), Some(cookie))?.header("location"), state).unwrap_or_default();
    let swapped = api.signed(&newest, "POST", "/api/places/pair", Some(&json!({ "ticket": fresh })))?;
    let view = me()?;
    let revoked = view["keys"].as_array().into_iter().flatten().any(|k| k["npub"] == npub(&renewed).as_str() && !k["revokedAt"].is_null());
    s.ok(
        "a place acts with one key: pairing a new one revokes the one before",
        swapped.status == 200 && view["places"] == json!([{ "origin": door, "key": npub(&newest) }]) && revoked && mint(&renewed)?.status == 401,
        json!([swapped.status, view["places"]]),
    );
    // at the live bound, a key the pairing would add is refused on the
    // pairing's page, saying why, and nothing is sent to the place
    // (registry object.rs `key_room`); their keys revoked after, so later
    // sections find room
    let path = "/api/identities/me/keys";
    let live = |view: &Value| view["keys"].as_array().into_iter().flatten().filter(|k| k["revokedAt"].is_null()).count() as u64;
    let mut filled = vec![];
    for _ in live(&me()?)..fragment_proto::limits::KEYS_PER_IDENTITY_MAX {
        let k = Keys::generate();
        api.signed(operator, "POST", path, Some(&json!({ "proof": api.proof(&k, "POST", path, operator) })))?;
        filled.push(k);
    }
    let full = pair_page(pair_url(door, &npub(&Keys::generate()), state), Some(format!("fragment_session={session}")))?;
    let mut cleared = 0;
    for k in &filled {
        cleared += usize::from(api.signed(operator, "DELETE", &format!("{path}/{}", npub(k)), None)?.status == 200);
    }
    s.ok(
        "at the live bound, pairing a new key is refused on its page (400), saying why and how to make room, and nothing is sent to the place",
        full.status == 400 && full.text.contains(&format!("holds {} keys", fragment_proto::limits::KEYS_PER_IDENTITY_MAX)) && full.header("location").is_empty() && cleared == filled.len(),
        format!("{} / {} filled, {cleared} revoked after", full.status, filled.len()),
    );
    // past the kept bound, a revoked key let go of (`key_room`) takes its
    // pairing tickets with it: one asked while it was theirs never adds
    // it back (Codex's re-check)
    let cookie = format!("fragment_session={session}");
    let held = Keys::generate();
    let first = ticket_of(&pair_page(pair_url(door, &npub(&held), state), Some(cookie.clone()))?.header("location"), state).unwrap_or_default();
    let paired = api.signed(&held, "POST", "/api/places/pair", Some(&json!({ "ticket": first })))?;
    let waiting = ticket_of(&pair_page(pair_url(door, &npub(&held), state), Some(cookie))?.header("location"), state).unwrap_or_default();
    let revoked = api.signed(operator, "DELETE", &format!("{path}/{}", npub(&held)), None)?;
    s.ok(
        "(a home paired with a key, a second pairing asked for it, then its key revoked)",
        paired.status == 200 && fragment_core::places::ticket_ok(&waiting) && revoked.status == 200,
        format!("{paired} / {revoked}"),
    );
    std::thread::sleep(Duration::from_millis(20));
    // churned until it is let go of: past the kept bound, as many as are
    // revoked no later than it
    let view = me()?;
    let keys = view["keys"].as_array().cloned().unwrap_or_default();
    let at = keys.iter().find(|k| k["npub"] == npub(&held).as_str()).and_then(|k| k["revokedAt"].as_i64()).unwrap_or(i64::MAX);
    let older = keys.iter().filter(|k| k["revokedAt"].as_i64().is_some_and(|r| r <= at)).count() as u64;
    let churn = fragment_proto::limits::KEYS_KEPT_PER_IDENTITY_MAX.saturating_sub(keys.len() as u64) + older;
    let mut refused = 0;
    for _ in 0..churn {
        let k = Keys::generate();
        let a = api.signed(operator, "POST", path, Some(&json!({ "proof": api.proof(&k, "POST", path, operator) })))?;
        let r = api.signed(operator, "DELETE", &format!("{path}/{}", npub(&k)), None)?;
        refused += usize::from(a.status != 200 || r.status != 200);
    }
    let gone = !me()?["keys"].as_array().into_iter().flatten().any(|k| k["npub"] == npub(&held).as_str());
    let spent = api.signed(&held, "POST", "/api/places/pair", Some(&json!({ "ticket": waiting })))?;
    let after = me()?;
    let back = after["keys"].as_array().into_iter().flatten().any(|k| k["npub"] == npub(&held).as_str());
    s.ok(
        "a key let go of past the kept bound takes its pairing tickets with it: one asked before its revoke is refused (401), and the key stays gone",
        refused == 0 && gone && spent.status == 401 && !back,
        format!("{churn} churned, {refused} refused; let go of: {gone}; {spent}"),
    );
    Ok(())
}

/// The pairing in a real browser (the place's key again: paired already,
/// nothing added), then Settings' row for the place, Connected, at 1280
/// and 390, and its Disconnect, which revokes the key.
fn settings_place(s: &mut Suite, api: &Api, session: &str, door: &str, home: &Keys) -> Result<()> {
    let Some(mut b) = s.browser()? else {
        s.ok("Chrome is installed for the place's Settings row (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let shots = s.dir("places");
    b.set_cookie(&format!("{}/", api.base), "fragment_session", session)?;
    // a browser that opens the pairing lands at the home's own page, its ticket in the URL's fragment
    let state = "a-browsers-state-0123456789";
    let key = fragment_core::npub::encode(home.pubkey_hex());
    let tab = b.open(&format!("{}/places/pair?for={}&key={key}&state={state}", api.base, crate::api::url_enc(door)))?;
    let landed = b.until(&tab, &format!("location.href.startsWith({:?}) && location.hash.endsWith('&state={state}') && !!document.getElementById('paired')", format!("{door}{PAIRED}#ticket=")), WAIT);
    let hash = b.eval(&tab, "location.hash")?;
    let ticket = hash.as_str().and_then(|h| h.strip_prefix("#ticket=")).and_then(|h| h.split_once('&')).map(|(t, _)| t.to_string()).unwrap_or_default();
    let redeemed = api.signed(home, "POST", "/api/places/pair", Some(&json!({ "ticket": ticket })))?;
    s.ok(
        "in a browser, the pairing goes straight to the home's own page with its ticket (no page between, nothing to press), which its key redeems: paired already, nothing added",
        landed && redeemed.status == 200,
        json!([b.eval(&tab, "location.href")?, redeemed.body]),
    );
    b.close(tab)?;

    let row = "[...document.querySelectorAll('#settings-page .settings-line')].find(l => l.querySelector('.settings-key')?.textContent === 'Private home')";
    let host = door.split_once("://").map(|(_, h)| h).unwrap_or(door);
    let says = |what: &str| format!("({row})?.innerText.includes({:?})", format!("{host} · {what}"));
    let button = format!("({row})?.querySelector('button')");
    let page = b.open(&format!("{}/settings", api.base))?;
    b.viewport(&page, 1280, 800, false)?;
    let connected = b.until(&page, &format!("{} && !!{button}", says("Connected")), WAIT);
    b.eval(&page, &format!("({row})?.scrollIntoView({{ block: 'center' }}), true"))?;
    let _ = b.screenshot(&page, &shots.join("connected-1280.png"));
    resize(&mut b, &page, 390, 844, true)?;
    b.eval(&page, &format!("({row})?.scrollIntoView({{ block: 'center' }}), true"))?;
    let whole = format!("(() => {{ const r = {button}?.getBoundingClientRect(); return !!r && r.width > 0 && r.left >= 0 && r.right <= innerWidth; }})()");
    let fits = b.until(&page, &whole, WAIT);
    let _ = b.screenshot(&page, &shots.join("connected-390.png"));
    s.ok("paired, Settings' Account shows the home Connected with its Disconnect, whole at 1280 and at 390", connected && fits, b.eval(&page, &format!("({row})?.innerText ?? ''"))?);

    // Disconnect, asked first, revokes the key: the row says it connects when opened
    b.eval(&page, &format!("window.confirm = () => true, {button}?.click(), true"))?;
    let off = b.until(&page, &format!("{} && !{button}", says("connects when you open it")), WAIT);
    b.eval(&page, &format!("({row})?.scrollIntoView({{ block: 'center' }}), true"))?;
    let _ = b.screenshot(&page, &shots.join("disconnected-390.png"));
    resize(&mut b, &page, 1280, 800, false)?;
    b.eval(&page, &format!("({row})?.scrollIntoView({{ block: 'center' }}), true"))?;
    let _ = b.screenshot(&page, &shots.join("disconnected-1280.png"));
    s.ok("Disconnect revokes the home's key: the row says the home connects when it is opened again, and offers nothing to press", off, b.eval(&page, &format!("({row})?.innerText ?? ''"))?);
    b.close(page)?;
    Ok(())
}
