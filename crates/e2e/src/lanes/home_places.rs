//! A person's private home shows their things at its platform beside its
//! own (docs/api.md, "Places"; FIN-1266), the `home-places` section,
//! after `private-agent`. The home is a real cell beside the node
//! (`Suite::start_home`), its `FRAGMENT_HOME_OF` naming the node as its
//! platform and its owner's email; the node lists it as that person's
//! home from its first boot (`HomeSeat`, in the run's private homes).
//!
//! Valid: the home keeps one key for its owner at its platform, its
//! secret never in an answer; opened, the home's shell pairs it with no
//! page between (the platform's ticket redeemed by the home), then shows
//! the person's apps there in one sidebar and Apps page beside the home's
//! own, at 1280 and 390. One opens in a frame of the home's page, signed
//! in there by the home's mint (`/auth/frame?at=`), and the platform's
//! live list tells the open page of one made since. The home signs a call
//! for its platform alone (`POST /api/places/sign`), which the platform
//! answers as its owner. Invalid: anyone but its owner (403), signed out
//! (401), a key's signature instead of a session (401), a key never paired
//! (409); a signature for another origin, a path not the API's, another
//! method (400); a frame at another place (404). Reverse: Disconnect at
//! the platform; opened again, the home shows nothing of it and offers
//! Connect, which pairs a new key on a tap, never by itself.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use fragment_nip98::Keys;
use serde_json::{json, Value};

use super::isolation::as_browser;
use super::private_agent::resize;
use crate::api::{url_enc, Api, Call, Reply};
use crate::{devstack, Need, Suite, HOME_SUFFIX, SUFFIX};

const WAIT: Duration = Duration::from_secs(30);
/// What the person's page at the platform says, in the home's frame.
const THERE_SAYS: &str = "a page at the platform, in a frame at home";

/// A home whose cell the section starts: its origin, the port it listens
/// on (held from the run's start, so the node lists it from its first
/// boot), and its owner's key, the one the node lists it for.
#[derive(Clone)]
pub struct HomeSeat {
    pub url: String,
    pub owner: Keys,
    listener: Arc<std::net::TcpListener>,
}

impl HomeSeat {
    pub fn new() -> Result<HomeSeat> {
        let listener = devstack::hold_port(0)?;
        Ok(HomeSeat { url: format!("http://localhost:{}", listener.local_addr()?.port()), owner: Keys::generate(), listener })
    }
}

/// A members-only page of `owner`'s at `api`, titled `title`, that says
/// `says`: its name.
fn page_at(api: &Api, owner: &Keys, label: &str, title: &str, says: &str) -> Result<String> {
    let name = api.qualified(owner, label)?;
    let r = api.create_with(owner, json!({ "name": name, "template": "blank", "title": title }))?;
    anyhow::ensure!(r.status == 200, "making {name}: {r}");
    let r = api.signed(owner, "POST", &format!("/api/f/{name}/files"), Some(&json!({ "files": [{ "path": "site/index.html", "text": says }] })))?;
    anyhow::ensure!(r.status == 200, "writing {name}'s page: {r}");
    let r = api.signed(owner, "POST", &format!("/api/f/{name}/deploy"), None)?;
    anyhow::ensure!(r.status == 200, "deploying {name}: {r}");
    let r = api.signed(owner, "PUT", &format!("/api/f/{name}/visibility"), Some(&json!({ "visibility": "members" })))?;
    anyhow::ensure!(r.status == 200, "{name}'s visibility: {r}");
    Ok(name)
}

/// Whether `el` is whole in the viewport, and what is drawn at its middle
/// (not under a pane).
fn on_top(el: &str) -> String {
    format!("(() => {{ const e = {el}; const r = e?.getBoundingClientRect(); if (!r || !(r.width > 0 && r.left >= 0 && r.right <= innerWidth)) return false; const at = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); return !!at && (e === at || e.contains(at)); }})()")
}

/// A call as the shell at `api`'s origin makes it, with `session`: its
/// header, its Fetch Metadata, and for a write its page's Origin.
fn shell(api: &Api, session: Option<&str>, method: &str, path: &str, body: Option<&Value>) -> Result<Reply> {
    let mut extra = vec![("x-fragment-shell", "1".to_string()), ("sec-fetch-site", "same-origin".to_string())];
    if method != "GET" {
        extra.push(("origin", api.base.clone()));
    }
    api.call(Call {
        method,
        url: format!("{}{path}", api.base),
        body: body.map(serde_json::to_vec).transpose()?,
        content_type: body.map(|_| "application/json"),
        cookie: session.map(|s| format!("fragment_session={s}")),
        extra,
        ..Call::default()
    })
}

pub fn home_places(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("home-places", &[Need::Node, Need::Deployment, Need::Chrome, Need::Fakes]) {
        return Ok(());
    }
    if s.on_celld() {
        s.skip("a private home's cell beside the node", "the run starts a home's cell with wrangler alone");
        return Ok(());
    }
    let Some(seat) = s.private_home.as_ref().map(|h| h.cell.clone()) else {
        s.ok("the run's node lists a home's cell", false, "no home started");
        return Ok(());
    };
    // the owner, at the platform: the person the node lists the home for
    let email = format!("home-owner-{}@e2e.test", crate::api::now_s());
    let there = api.sign_in(&email)?;
    let approved = api.approve(&there, &seat.owner)?;
    anyhow::ensure!(approved.status == 200, "the home owner's key at the platform: {approved}");
    let fragments = format!("http://{{name}}.{SUFFIX}:{}", api.port);
    let home_of = json!({ "platform": api.base, "fragments": fragments, "email": email }).to_string();
    let _cell = s.start_home(seat.listener.clone(), home_of)?;
    let mut home = Api::new(seat.listener.local_addr()?.port(), HOME_SUFFIX, &s.shared);
    home.base = seat.url.clone();
    let mine = home.sign_in(&email)?;
    let stranger = home.sign_in(&format!("home-stranger-{}@e2e.test", crate::api::now_s()))?;

    // its page may call and frame its platform, and nothing else more
    let page = home.external(&format!("{}/", home.base))?;
    let csp = page.header("content-security-policy");
    let directive = |name: &str| csp.split(';').map(str::trim).find(|d| d.starts_with(name)).unwrap_or_default().to_string();
    let socket = api.base.replacen("http", "ws", 1);
    s.ok(
        "the home's page may call its platform (its API, and its live list's socket), show its pictures, and frame its fragments' pages",
        directive("connect-src").split_whitespace().any(|w| w == api.base)
            && directive("connect-src").split_whitespace().any(|w| w == socket)
            && directive("img-src").split_whitespace().any(|w| w == api.base)
            && directive("frame-src").split_whitespace().any(|w| w == format!("http://*.{SUFFIX}:{}", api.port)),
        &csp,
    );
    // and it names its platform, which is how its shell knows it is a home;
    // the platform's names none, so its page asks for no key
    let named = |text: &str| text.split_once(r#"<meta name="fragment-home-platform" content=""#).and_then(|(_, rest)| rest.split_once('"')).map(|(v, _)| v.to_string());
    let theirs = api.external(&format!("{}/", api.base))?;
    s.ok(
        "the home's page names its platform; the platform's names none, so finite.chat's shell asks for no home's key",
        named(&page.text).as_deref() == Some(api.base.as_str()) && named(&theirs.text).as_deref() == Some(""),
        format!("{:?} {:?}", named(&page.text), named(&theirs.text)),
    );

    // its key: one, kept for its owner, never paired yet
    let key = shell(&home, Some(&mine), "GET", "/api/places/key", None)?;
    let again = shell(&home, Some(&mine), "GET", "/api/places/key", None)?;
    let npub = key.body["key"].as_str().unwrap_or_default().to_string();
    s.ok(
        "the home keeps one key for its owner at its platform, not paired yet, and says where and whose: the platform, its fragments' origins, the owner's email (nothing secret)",
        key.status == 200
            && key.body["platform"] == api.base
            && key.body["fragments"] == fragments
            && key.body["email"] == email
            && key.body["paired"] == false
            && npub.starts_with("npub1")
            && again.body["key"] == npub
            && key.body.as_object().is_some_and(|o| o.len() == 5),
        &key.body,
    );
    let at_home = Keys::generate();
    let added = home.approve(&mine, &at_home)?;
    anyhow::ensure!(added.status == 200, "the owner's key at the home: {added}");
    let me_there = format!("{}/api/identities/me", api.base);
    let theirs = shell(&home, Some(&stranger), "GET", "/api/places/key", None)?;
    let out = shell(&home, None, "GET", "/api/places/key", None)?;
    let by_key = home.signed(&at_home, "GET", "/api/places/key", None)?;
    let by_key_sign = home.signed(&at_home, "POST", "/api/places/sign", Some(&json!({ "method": "GET", "url": me_there })))?;
    let unpaired = shell(&home, Some(&mine), "POST", "/api/places/sign", Some(&json!({ "method": "GET", "url": me_there })))?;
    s.ok(
        "anyone but its owner is refused the home's key (403), and so are no session (401) and the owner's own key's signature, which is no session (401); unpaired, it signs nothing (409)",
        theirs.status == 403 && out.status == 401 && by_key.status == 401 && by_key_sign.status == 401 && unpaired.status == 409,
        json!([theirs.status, out.status, by_key.status, by_key_sign.status, unpaired.status]),
    );

    // what the person has: a page at the platform, and one at the home
    let there_page = page_at(api, &seat.owner, "there-page", "Notes at finite.chat", &format!("<p id=\"there\">{THERE_SAYS}</p>"))?;
    let home_page = page_at(&home, &at_home, "home-page", "Notes at home", "<p>at home</p>")?;

    let Some(mut b) = s.browser()? else {
        s.ok("Chrome is installed for the home's shell (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let shots = s.dir("home-places");
    b.set_cookie(&format!("{}/", api.base), "fragment_session", &there)?;
    b.set_cookie(&format!("{}/", home.base), "fragment_session", &mine)?;
    let dock = |name: &str| format!("document.querySelector('.dock-app[data-key=\"app:{name}\"]')");
    let row = "document.getElementById('place-link')";
    let tab = b.open(&format!("{}/apps", home.base))?;
    b.viewport(&tab, 1280, 800, false)?;
    // opened: to the platform to pair, and straight back, nothing pressed
    let shown = b.until(&tab, &format!("location.origin === {:?} && location.pathname === '/apps' && !!{} && !!{} && {row}.hidden", home.base, dock(&there_page), dock(&home_page)), WAIT);
    let view = api.signed(&seat.owner, "GET", "/api/identities/me", None)?;
    let paired = shell(&home, Some(&mine), "GET", "/api/places/key", None)?;
    let listed = b.eval(&tab, "document.getElementById('apps-page')?.innerText ?? ''")?;
    s.ok(
        "opened, the home's shell pairs its key with the platform with nothing pressed (to the platform and straight back), then shows the person's app there beside the home's own, in the sidebar and on the Apps page",
        shown && view.body["places"] == json!([{ "origin": home.base, "key": npub }]) && paired.body["paired"] == true && paired.body["key"] == npub,
        json!({ "places": view.body["places"], "home's key": paired.body, "apps": listed }),
    );
    let _ = b.screenshot(&tab, &shots.join("apps-1280.png"));
    // its Sharing is the platform's own sheet, in a tab of its own there
    let card = |name: &str| format!("document.querySelector('#apps-page article[data-fragment=\"{name}\"]')");
    b.eval(&tab, &format!("{}?.querySelector('button[data-action=\"sharing\"]')?.click(), true", card(&there_page)))?;
    let link = format!("{}?.querySelector('.app-sharing-own-tab a')", card(&there_page));
    let sheet = format!("{}/share/{there_page}", api.base);
    let shared_there = b.until(&tab, &format!("{link}?.href === {sheet:?} && {link}.target === '_blank' && !{}?.querySelector('iframe')", card(&there_page)), WAIT);
    b.eval(&tab, &format!("{}?.querySelector('button[data-action=\"sharing\"]')?.click(), true", card(&there_page)))?;
    s.ok("the platform's app's Sharing is the platform's own sheet, opened in a tab of its own there, never framed at home", shared_there, b.eval(&tab, &format!("{link}?.href ?? null"))?);

    // a page there opens in a frame of the home's, signed in by the home's mint
    b.eval(&tab, &format!("window.__same = true, {}?.querySelector('.dock-open')?.click(), true", dock(&there_page)))?;
    let origin = api.site_url(&there_page, "");
    let origin = origin.trim_end_matches('/');
    let says = |b: &mut crate::browser::Lease| b.eval_in_frame(&tab, origin, "document.getElementById('there')?.textContent ?? ''").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    let opened = Instant::now();
    let mut said = String::new();
    while opened.elapsed() < WAIT && said != THERE_SAYS {
        said = says(&mut b);
        std::thread::sleep(Duration::from_millis(250));
    }
    let src = b.eval(&tab, "[...document.querySelectorAll('iframe')].map(f => f.getAttribute('src')).find(s => (s ?? '').includes('at=')) ?? ''")?;
    let _ = b.screenshot(&tab, &shots.join("there-open-1280.png"));
    s.ok(
        "pressed, the page at the platform opens in a frame of the home's page, signed in there by the home's mint (`/auth/frame?at=` the platform), the person's members-only page shown",
        said == THERE_SAYS && src.as_str().is_some_and(|s| s.starts_with("/auth/frame?") && s.contains(&format!("at={}", url_enc(&api.base)))),
        json!({ "the frame says": said, "src": src }),
    );
    // at 390, a narrow shell shows its page or its windows: its windows, asked for
    resize(&mut b, &tab, 390, 844, true)?;
    b.eval(&tab, "document.getElementById('toggle-right')?.click(), true")?;
    let framed = "[...document.querySelectorAll('iframe')].find(f => (f.getAttribute('src') ?? '').includes('at='))";
    let whole = b.until(&tab, &on_top(framed), WAIT);
    let narrow = says(&mut b);
    // shot once the window has finished coming (no finite motion left)
    b.until(&tab, "document.getAnimations().every(a => a.playState !== 'running' || a.effect?.getComputedTiming().iterations === Infinity)", WAIT);
    let _ = b.screenshot(&tab, &shots.join("there-open-390.png"));
    s.ok("at 390 the page there shows whole in its window, on top", whole && narrow == THERE_SAYS, json!({ "the frame says": narrow, "frame": b.eval(&tab, &format!("JSON.stringify({framed}?.getBoundingClientRect())"))? }));
    resize(&mut b, &tab, 1280, 800, false)?;

    // the platform's live list: an app made there since shows, unreloaded
    let later = api.qualified(&seat.owner, "there-later")?;
    let made_later = api.create_with(&seat.owner, json!({ "name": later, "template": "blank", "title": "Made since at finite.chat" }))?;
    let told = b.until(&tab, &format!("window.__same === true && !!{}", dock(&later)), WAIT);
    // the dock, its search pressed: the person's apps at both places
    b.click(&tab, "#apps-find")?;
    let found = b.until(&tab, &format!("document.getElementById('desktop-dock').classList.contains('finding') && [{}, {}, {}].every(r => !!r && r.getBoundingClientRect().height > 0)", dock(&there_page), dock(&home_page), dock(&later)), WAIT);
    let _ = b.screenshot(&tab, &shots.join("dock-1280.png"));
    b.eval(&tab, "document.getElementById('apps-find').dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })), true")?;
    s.ok(
        "an app made at the platform since shows in the open home's dock by the platform's live list, the page never reloaded; the dock lists the person's apps at both places",
        made_later.status == 200 && told && found,
        &made_later,
    );

    // the home signs for its platform alone, as its owner
    let sign = |who: &str, body: Value| shell(&home, Some(who), "POST", "/api/places/sign", Some(&body));
    let signed = sign(&mine, json!({ "method": "GET", "url": me_there }))?;
    let authorization = signed.body["authorization"].as_str().unwrap_or_default().to_string();
    let used = api.call(Call { method: "GET", url: me_there.clone(), extra: vec![("authorization", authorization.clone()), ("origin", home.base.clone())], ..Call::default() })?;
    let elsewhere = sign(&mine, json!({ "method": "GET", "url": "http://evil.localhost:9/api/identities/me" }))?;
    let not_api = sign(&mine, json!({ "method": "GET", "url": format!("{}/places/pair", api.base) }))?;
    let patch = sign(&mine, json!({ "method": "PATCH", "url": me_there }))?;
    let not_hex = sign(&mine, json!({ "method": "POST", "url": format!("{}/api/fragments", api.base), "payload": "not a hash" }))?;
    let not_theirs = sign(&stranger, json!({ "method": "GET", "url": me_there }))?;
    s.ok(
        "the home signs its owner's call for its platform, which the platform answers as them (its page may read it); for another origin, a path not the platform's API, another method or a payload that is no hash it signs nothing (400), nor for anyone else (403)",
        signed.status == 200
            && authorization.starts_with("Nostr ")
            && used.status == 200
            && used.body["email"] == email
            && used.header("access-control-allow-origin") == home.base
            && elsewhere.status == 400
            && not_api.status == 400
            && patch.status == 400
            && not_hex.status == 400
            && not_theirs.status == 403,
        json!([signed.status, used.status, used.body["email"], elsewhere.status, not_api.status, patch.status, not_hex.status, not_theirs.status]),
    );

    // the home's mint for a frame: its owner's alone, its platform's alone
    let frame_at = |at: &str, session: &str| as_browser(&home, "GET", format!("{}/auth/frame?name={there_page}&return=%2F&at={}", home.base, url_enc(at)), "iframe", "same-origin", &format!("fragment_session={session}"));
    let minted = frame_at(&api.base, &mine)?;
    let (other, by_stranger) = (frame_at("http://evil.localhost:9", &mine)?, frame_at(&api.base, &stranger)?);
    s.ok(
        "the home's frame of a page at its platform goes straight to its sign-in there (a one-use token, naming no referrer), for its owner alone (anyone else 403); at another place, nothing (404)",
        minted.status == 302
            && minted.header("location").starts_with(&format!("{origin}/__signin?token="))
            && minted.header("referrer-policy") == "no-referrer"
            && other.status == 404
            && by_stranger.status == 403,
        json!([minted.status, minted.header("location").split('?').next(), other.status, by_stranger.status]),
    );

    // the reverse: Disconnect at the platform (its Settings' call)
    let off = shell(api, Some(&there), "DELETE", &format!("/api/identities/me/keys/{npub}"), None)?;
    anyhow::ensure!(off.status == 200, "Disconnect at the platform: {off}");
    b.reload(&tab)?;
    let host = api.base.split_once("://").map(|(_, h)| h).unwrap_or(&api.base).to_string();
    let offered = b.until(&tab, &format!("!{row}.hidden && {row}.innerText.includes({:?}) && !!{} && !{}", format!("Connect {host}"), dock(&home_page), dock(&there_page)), WAIT);
    // and not by itself: the tab stays at home a while
    std::thread::sleep(Duration::from_secs(2));
    let stayed = b.eval(&tab, &format!("location.origin === {:?} && ![...document.querySelectorAll('iframe')].some(f => (f.src || '').includes({:?}))", home.base, format!(".{SUFFIX}:")))?;
    let _ = b.screenshot(&tab, &shots.join("disconnected-1280.png"));
    resize(&mut b, &tab, 390, 844, true)?;
    b.eval(&tab, "document.getElementById('toggle-left')?.click(), true")?;
    let fits = b.until(&tab, &format!("(() => {{ const r = {row}?.getBoundingClientRect(); return !!r && r.width > 0 && r.left >= 0 && r.right <= innerWidth; }})()"), WAIT);
    let _ = b.screenshot(&tab, &shots.join("disconnected-390.png"));
    s.ok(
        "disconnected at the platform, the home opened again shows nothing of it (its apps and frames gone) and offers Connect, whole at 1280 and 390, never pairing by itself",
        offered && stayed == true && fits,
        json!({ "row": b.eval(&tab, &format!("{row}.innerText"))?, "stayed": stayed }),
    );
    resize(&mut b, &tab, 1280, 800, false)?;
    // a tap: the revoked key forgotten, a new one paired, and its things back
    b.click(&tab, "#place-link")?;
    let back = b.until(&tab, &format!("location.origin === {:?} && !!{} && {row}.hidden", home.base, dock(&there_page)), WAIT);
    let renewed = shell(&home, Some(&mine), "GET", "/api/places/key", None)?;
    let view = api.signed(&seat.owner, "GET", "/api/identities/me", None)?;
    let fresh = renewed.body["key"].as_str().unwrap_or_default();
    s.ok(
        "Connect, tapped, pairs a new key of the home's (the revoked one forgotten), and the person's things there are back",
        back && renewed.body["paired"] == true && fresh != npub && view.body["places"] == json!([{ "origin": home.base, "key": fresh }]),
        json!({ "home's key": renewed.body, "places": view.body["places"] }),
    );
    let _ = b.screenshot(&tab, &shots.join("reconnected-1280.png"));
    b.close(tab)?;
    Ok(())
}
