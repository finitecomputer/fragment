//! A fragment, and Finite, put on a phone's home screen (docs/api.md, Add
//! to phone; FIN-870): the page a fragment is added from, its manifest and
//! its icons, to whoever may open its pages and nobody else; each phone's
//! own steps there, with Chrome's offer taken, refused and never made (the
//! offer a stand-in: headless Chrome makes none); and in the shell, on a
//! phone alone, an app's "Add to phone" and Settings' row for Finite. What
//! a phone's own menus then do is not checked here: no browser on this
//! machine has them.

use std::time::Duration;

use anyhow::{ensure, Result};
use base64::Engine;
use fragment_core::phone::{APPLE_PX, MANIFEST_PX};
use fragment_nip98::Keys;
use serde_json::{json, Value};

use crate::api::{Api, Call};
use crate::browser::{Browser, Page};
use crate::Suite;

const WAIT: Duration = Duration::from_secs(30);

const SAFARI_27: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_7 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/27.2 Mobile/15E148 Safari/604.1";
const SAFARI_26: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_7 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.5 Mobile/15E148 Safari/604.1";
const SAFARI_18: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.5 Mobile/15E148 Safari/604.1";
const IPHONE_CHROME: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_7 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/145.0.0.0 Mobile/15E148 Safari/604.1";
/// An iPad says it is a Mac; its touch points say otherwise.
const IPAD: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/27.2 Safari/605.1.15";
const ANDROID: &str = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/145.0.0.0 Mobile Safari/537.36";
const DESKTOP: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/145.0.0.0 Safari/537.36";

/// Chrome's own offer never reaches a page here, so only a check's does.
const NO_OFFER: &str = "addEventListener('beforeinstallprompt', (e) => { if (e.isTrusted) e.stopImmediatePropagation(); }, true);";
/// A window a home screen's icon opened.
const STANDALONE: &str = "{ const real = matchMedia.bind(window); window.matchMedia = (q) => q === '(display-mode: standalone)' ? { matches: true, addEventListener() {}, removeEventListener() {} } : real(q); }";

/// Chrome's offer, as a page hears it: `outcome` is its person's answer, and
/// `__asked` counts the times it was shown.
fn offer(outcome: &str) -> String {
    format!(
        "(() => {{ const e = new Event('beforeinstallprompt', {{ cancelable: true }}); e.prompt = async () => {{ window.__asked = (window.__asked ?? 0) + 1; }}; \
         e.userChoice = Promise.resolve({{ outcome: {outcome:?} }}); dispatchEvent(e); return true; }})()"
    )
}

/// An offer Chrome then refuses to show.
const BROKEN: &str = "(() => { const e = new Event('beforeinstallprompt', { cancelable: true }); e.prompt = () => Promise.reject(new Error('no')); e.userChoice = new Promise(() => {}); dispatchEvent(e); return true; })()";

/// What an add page says: each step's words, an icon told by its class
/// (`[i-share]`), its hint apart.
const SAID: &str = "(() => { const main = document.getElementById('add').cloneNode(true); \
    for (const i of main.querySelectorAll('svg')) i.replaceWith(`[${i.getAttribute('class').replace('i-', '')}]`); \
    const words = (e) => e ? e.textContent.replace(/\\s+/g, ' ').trim() : null; \
    const steps = [...main.querySelectorAll('li > span')].map((l) => { const hint = l.querySelector('small'); hint?.remove(); return [words(l), words(hint)]; }); \
    return { heading: words(main.querySelector('h1')), steps, acts: [...main.querySelectorAll('button, a')].map(words), arrow: document.querySelector('.arrow')?.className ?? null }; })()";

/// A phone's page (or a desktop's): `agent`'s, at `url`.
fn open(b: &mut Browser, url: &str, agent: &str, scripts: &[&str]) -> Result<Page> {
    let page = b.open("about:blank")?;
    b.user_agent(&page, agent)?;
    if agent != DESKTOP {
        b.viewport(&page, 390, 844, true)?;
        b.touch(&page, true)?;
    }
    for script in [NO_OFFER].iter().chain(scripts) {
        b.before(&page, script)?;
    }
    b.navigate(&page, url)?;
    Ok(page)
}

/// A PNG's sides, and whether it holds no alpha (its header's colour type).
fn png(bytes: &[u8]) -> Option<(u32, u32, bool)> {
    if bytes.len() < 26 || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let side = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().expect("four bytes"));
    Some((side(16), side(20), bytes[25] == 2))
}

pub fn add_to_phone(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("add-to-phone", &[crate::Need::Chrome]) {
        return Ok(());
    }
    let keys = Keys::generate();
    let email = Api::email_of(&keys);
    let session = api.sign_in(&email)?;
    let me = api.approve(&session, &keys)?;
    ensure!(me.status == 200, "an approved key works: {me}");
    let name = s.named(api, &keys, "phone")?;
    let made = api.create_with(&keys, json!({ "name": name, "template": "todo", "visibility": "members", "title": "Summer \"trips\" & more" }))?;
    ensure!(made.status == 200, "create {name}: {made}");
    s.owned(&made.body, &keys);
    let Some(mut b) = s.browser()? else {
        s.ok("Chrome is installed for the add-to-phone lane (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    b.set_cookie(&format!("{}/", api.base), "fragment_session", &session)?;
    served(s, api, &mut b, &keys, &name)?;
    guides(s, api, &mut b, &name)?;
    offered(s, api, &mut b, &name)?;
    shell(s, api, &mut b, &name)?;
    shell_settings(s, api, &mut b)
}

/// Its page, manifest and icons, and whom they answer.
fn served(s: &mut Suite, api: &Api, b: &mut Browser, keys: &Keys, name: &str) -> Result<()> {
    let paths: Vec<String> = ["__add".into(), "__add.js".into(), "__add.css".into(), "__app.webmanifest".into()].into_iter().chain([APPLE_PX].into_iter().chain(MANIFEST_PX).map(|px| format!("__app-icon-{px}.png"))).collect();
    let strangers: Vec<(String, u16, bool)> = paths
        .iter()
        .map(|p| api.call(Call { method: "GET", url: api.site_url(name, p), ..Call::default() }).map(|r| (p.clone(), r.status, r.text.contains("trips"))))
        .collect::<Result<_>>()?;
    s.ok("a members-only fragment's add page, its files, manifest and icons answer no stranger, and say nothing of it", strangers.iter().all(|(_, status, told)| *status == 401 && !told), json!(strangers));

    let page = open(b, &api.site_url(name, "__signin?return=/__add"), SAFARI_27, &[])?;
    let came = b.until(&page, "location.pathname === '/__add' && !!document.querySelector('#add h1')", WAIT);
    let ask = |b: &mut Browser, page: &Page, path: &str, method: &str| {
        b.eval(
            page,
            &format!(
                "fetch('/{path}', {{ method: {method:?} }}).then(async (r) => {{ const b = new Uint8Array(await r.arrayBuffer()); let s = ''; for (const c of b) s += String.fromCharCode(c); \
                 return {{ status: r.status, type: r.headers.get('content-type'), cache: r.headers.get('cache-control'), sniff: r.headers.get('x-content-type-options'), body: btoa(s) }}; }})"
            ),
        )
    };
    let bytes = |r: &Value| base64::engine::general_purpose::STANDARD.decode(r["body"].as_str().unwrap_or("")).unwrap_or_default();
    let add = ask(b, &page, "__add", "GET")?;
    let html = String::from_utf8_lossy(&bytes(&add)).into_owned();
    let apple = html.split_once("rel=\"apple-touch-icon\" href=\"data:image/png;base64,").and_then(|(_, rest)| rest.split_once('"')).map(|(data, _)| base64::engine::general_purpose::STANDARD.decode(data).unwrap_or_default());
    let tell = |r: &Value| json!({ "status": r["status"], "type": r["type"], "cache": r["cache"], "sniff": r["sniff"], "bytes": bytes(r).len() });
    s.ok(
        "its member's add page: kept nowhere, its title text, iOS's icon inline (180 px, opaque), and its manifest asked for signed in",
        came
            && add["status"] == 200
            && add["cache"] == "no-store"
            && add["sniff"] == "nosniff"
            && html.contains("data-title=\"Summer &quot;trips&quot; &amp; more\"")
            && html.contains("<link rel=\"manifest\" href=\"./__app.webmanifest\" crossorigin=\"use-credentials\">")
            && apple.as_deref().and_then(png) == Some((APPLE_PX, APPLE_PX, true)),
        json!({ "came": came, "add": tell(&add), "apple": apple.as_deref().and_then(png) }),
    );
    let read = ask(b, &page, "__app.webmanifest", "GET")?;
    let manifest: Value = serde_json::from_slice(&bytes(&read)).unwrap_or_default();
    s.ok(
        "its manifest: the app by its title, full screen at its first page, its four icons its own",
        read["status"] == 200
            && read["type"] == "application/manifest+json"
            && read["cache"] == "private, no-cache"
            && manifest["name"] == "Summer \"trips\" & more"
            && manifest["display"] == "standalone"
            && manifest["start_url"] == "/"
            && manifest["id"] == "/"
            && manifest["icons"].as_array().is_some_and(|l| l.len() == 4),
        json!({ "read": tell(&read), "manifest": manifest }),
    );
    let srcs = |m: &Value| -> Vec<String> { m["icons"].as_array().into_iter().flatten().filter_map(|i| i["src"].as_str().map(|p| p.trim_start_matches("./").to_string())).collect() };
    let mut icons = Vec::new();
    // bounded: the manifest's four icons and iOS's
    for path in srcs(&manifest).into_iter().chain([format!("__app-icon-{APPLE_PX}.png")]) {
        let r = ask(b, &page, &path, "GET")?;
        icons.push((path, png(&bytes(&r)), tell(&r)));
    }
    s.ok(
        "each icon its manifest names, and iOS's, is a PNG of the size named, opaque, its member's alone and asked again each time",
        icons.len() == 5
            && icons.iter().all(|(path, read, r)| {
                read.is_some_and(|(w, h, opaque)| w == h && opaque && path.starts_with(&format!("__app-icon-{w}.png"))) && r["status"] == 200 && r["type"] == "image/png" && r["cache"] == "private, no-cache"
            }),
        json!(icons),
    );
    let (head, odd) = (ask(b, &page, "__add", "HEAD")?, ask(b, &page, "__app-icon-100000.png", "GET")?);
    s.ok(
        "a HEAD answers as a GET does, and a size not the platform's is no icon",
        ["status", "type", "cache", "sniff"].iter().all(|k| head[k] == add[k]) && odd["status"] == 404,
        json!({ "head": tell(&head), "odd": tell(&odd) }),
    );

    // an icon of its own: new pictures, at new addresses
    let glyph = bytes(&ask(b, &page, &format!("__app-icon-{APPLE_PX}.png"), "GET")?);
    let own = fragment_templates::blessed::icon("brain").expect("the brain template's icon");
    let put = super::icons::put(api, keys, name, own.bytes)?;
    let now: Value = serde_json::from_slice(&bytes(&ask(b, &page, "__app.webmanifest", "GET")?)).unwrap_or_default();
    let drawn = bytes(&b.eval(&page, &format!("fetch('/__app-icon-{APPLE_PX}.png', {{ cache: 'reload' }}).then(async (r) => {{ let s = ''; for (const c of new Uint8Array(await r.arrayBuffer())) s += String.fromCharCode(c); return {{ body: btoa(s) }}; }})"))?);
    s.ok(
        "given an icon of its own, its home-screen icon is that one on a tile, at an address of its own",
        put.status == 200 && png(&drawn) == Some((APPLE_PX, APPLE_PX, true)) && drawn != glyph && srcs(&now).len() == 4 && srcs(&now).iter().all(|p| !srcs(&manifest).contains(p)),
        json!({ "put": put.status, "drawn": png(&drawn), "same": drawn == glyph, "before": srcs(&manifest), "now": srcs(&now) }),
    );
    b.close(page)?;

    // a public one's: anyone's to keep
    let public = s.named(api, keys, "phone-public")?;
    let made = api.create_with(keys, json!({ "name": public, "template": "todo", "visibility": "public" }))?;
    ensure!(made.status == 200, "create {public}: {made}");
    s.owned(&made.body, keys);
    let get = |p: &str| api.call(Call { method: "GET", url: api.site_url(&public, p), ..Call::default() });
    let (add, icon) = (get("__add")?, get(&format!("__app-icon-{}.png", MANIFEST_PX[0]))?);
    s.ok(
        "a public fragment's add page and icons answer anyone, its icons asked again each time, its page kept by none",
        add.status == 200 && add.header("cache-control") == "no-store" && icon.status == 200 && icon.header("cache-control") == "public, no-cache" && png(&icon.bytes) == Some((MANIFEST_PX[0], MANIFEST_PX[0], true)),
        format!("{add} / {} {}", icon.status, icon.header("cache-control")),
    );
    let path = format!("__app-icon-{}.png", MANIFEST_PX[0]);
    let conditional = || api.call(Call { method: "GET", url: api.site_url(&public, &path), extra: vec![("if-none-match", icon.header("etag"))], ..Call::default() });
    let again = conditional()?;
    let put = super::icons::put(api, keys, &public, own.bytes)?;
    let changed = conditional()?;
    s.ok(
        "an icon is revalidated by its tag (304), and another icon's is another",
        again.status == 304 && put.status == 200 && changed.status == 200 && changed.header("etag") != icon.header("etag") && changed.bytes != icon.bytes,
        json!({ "again": again.status, "put": put.status, "changed": changed.status, "tags": [icon.header("etag"), changed.header("etag")] }),
    );
    for (path, mime) in [("__add.js", "text/javascript"), ("__add.css", "text/css")] {
        let r = get(path)?;
        let again = api.call(Call { method: "GET", url: api.site_url(&public, path), extra: vec![("if-none-match", r.header("etag"))], ..Call::default() })?;
        s.ok(&format!("{path} is revalidated by its hash"), r.status == 200 && r.header("content-type").starts_with(mime) && again.status == 304, format!("{} {} / {}", r.status, r.header("etag"), again.status));
    }
    Ok(())
}

/// A phone and what its add page says: the check's label, the phone's user
/// agent, its scripts, then its steps, its acts and its arrow.
type Guide<'a> = (&'a str, &'a str, &'a [&'a str], Value, Value, Value);

/// Each phone's own steps, in that phone's words.
fn guides(s: &mut Suite, api: &Api, b: &mut Browser, name: &str) -> Result<()> {
    let url = api.site_url(name, "__add");
    let pick = |last: &str| vec![json!(["Tap View More, then Add to Home Screen [plus]", null]), json!([last, null])];
    let chrome = |hint: Value| {
        json!([["Tap [kebab] at the top right", null], ["Tap Add to Home screen", hint], ["Tap Install, then Install again", "If your phone asks, tap Add to home screen."]])
    };
    let first = |step: &str, hint: &str| json!([vec![json!([step, hint])], pick("Tap Add")].concat());
    let older = json!([["Tap Share [share]", "Can’t see it? Tap [more] first."], ["Tap Add to Home Screen [plus]", "Can’t see it? Tap View More first."], ["Tap Add", null]]);
    let sheet = |at: &str| json!([[format!("Tap Share [share] {at}"), null], ["Tap View More", null], ["Tap Add to Home Screen [plus]", null], ["Tap Add", null]]);
    let cases: [Guide; 8] = [
        ("Safari 27: Share in its menu by the address", SAFARI_27, &[], first("Tap [page] by the address, then Share [share]", "No [page]? Tap Share, or [more] first."), json!([]), Value::Null),
        ("Safari 26: Share behind its •••", SAFARI_26, &[], first("Tap [more], then Share [share]", "No [more]? Just tap Share."), json!([]), Value::Null),
        ("Safari 18: Share in its bar", SAFARI_18, &[], older.clone(), json!([]), Value::Null),
        ("an iPhone's Chrome: Share wherever it keeps it", IPHONE_CHROME, &[], older, json!([]), Value::Null),
        ("an iPad's Safari: Share in its bar", IPAD, &[], first("Tap Share [share]", "Can’t see it? Tap [more] first."), json!([]), Value::Null),
        ("an iPhone's sheet, from Finite's icon: Share at its foot, an arrow over it", SAFARI_27, &[STANDALONE], sheet("at the bottom"), json!([]), json!("arrow foot")),
        ("an Android window, from Finite's icon: Chrome's menu, an arrow at it", ANDROID, &[STANDALONE], chrome(json!("Can’t see it? Tap Open in Chrome browser.")), json!([]), json!("arrow head")),
        ("an Android Chrome that makes no offer: its menu", ANDROID, &[], chrome(Value::Null), json!(["Just open it here instead"]), Value::Null),
    ];
    for (label, agent, scripts, steps, acts, arrow) in cases {
        let page = open(b, &url, agent, scripts)?;
        let shown = b.until(&page, "document.querySelectorAll('#add li').length > 0", WAIT);
        let said = b.eval(&page, SAID)?;
        let fits = b.eval(&page, "document.documentElement.scrollWidth <= innerWidth")?;
        s.ok(label, shown && said["steps"] == steps && said["acts"] == acts && said["arrow"] == arrow && fits == json!(true), json!({ "said": said, "want": steps, "fits": fits }));
        b.close(page)?;
    }
    let page = open(b, &url, DESKTOP, &[])?;
    let shown = b.until(&page, "!!document.querySelector('#add h1')", WAIT);
    let said = b.eval(&page, SAID)?;
    s.ok("a desktop: no steps, only where to find it on a phone", shown && said["heading"] == "Open this on your phone" && said["steps"] == json!([]) && said["acts"] == json!(["Just open it here instead"]), &said);
    b.close(page)
}

/// Android's Chrome with its offer: refused, made again, taken; and after
/// that, words true of either answer to Android's own last question.
fn offered(s: &mut Suite, api: &Api, b: &mut Browser, name: &str) -> Result<()> {
    let page = open(b, &api.site_url(name, "__add"), ANDROID, &[])?;
    let button = "document.querySelector('#add button.primary')";
    let waits = b.until(&page, &format!("{button}?.disabled === true"), WAIT);
    b.eval(&page, &offer("dismissed"))?;
    let ready = b.until(&page, &format!("{button}?.disabled === false && {button}.textContent === 'Add to phone'"), WAIT);
    s.ok("Chrome's offer made: our button, waiting for it until then, adds", waits && ready, b.eval(&page, SAID)?);
    b.click(&page, "#add button.primary")?;
    let refused = b.until(&page, &format!("window.__asked === 1 && {button}?.disabled === true"), WAIT);
    b.eval(&page, &offer("accepted"))?;
    let again = b.until(&page, &format!("{button}?.disabled === false"), WAIT);
    s.ok("refused, the button waits for Chrome's next offer, and works on it", refused && again, b.eval(&page, SAID)?);
    b.click(&page, "#add button.primary")?;
    let taken = b.until(&page, "window.__asked === 2", WAIT);
    b.eval(&page, "(dispatchEvent(new Event('appinstalled')), true)")?;
    let placed = b.until(&page, "document.querySelector('#add h1')?.textContent.startsWith('Look for ')", WAIT);
    let said = b.eval(&page, SAID)?;
    s.ok(
        "taken, it says where to look and what Android may ask, claims nothing, and offers a way back",
        taken && placed && said["heading"] == "Look for Summer \"trips\" & more on your home screen" && said["acts"] == json!(["Not there? Try again"]),
        &said,
    );
    // past the wait for an offer, the steps do not take its place
    std::thread::sleep(Duration::from_secs(3));
    let stays = b.eval(&page, SAID)?;
    b.click(&page, "#add button.quiet")?;
    let back = b.until(&page, &format!("{button}?.textContent === 'Add to phone' && window.__asked === undefined"), WAIT);
    s.ok("it stays said, and its way back is the page again", stays == said && back, json!({ "stays": stays, "back": back }));
    let offered = b.until(&page, &format!("({}) && {button}?.disabled === false", offer("dismissed")), WAIT);
    b.click(&page, "#add button.primary")?;
    let menu = b.until(&page, "window.__asked >= 1 && document.querySelectorAll('#add li').length === 3", WAIT);
    s.ok("refused with no offer after it, it shows Chrome's menu's steps", offered && menu, b.eval(&page, SAID)?);
    b.navigate(&page, &api.site_url(name, "__add"))?;
    let ready = b.until(&page, &format!("({BROKEN}) && {button}?.disabled === false"), WAIT);
    b.click(&page, "#add button.primary")?;
    let menu = b.until(&page, "document.querySelectorAll('#add li').length === 3", WAIT);
    s.ok("Chrome would not ask after all: it shows its menu's steps, no dead button", ready && menu, b.eval(&page, SAID)?);
    b.close(page)
}

/// The text of the shell's open menu.
const MENU: &str = "[...document.querySelectorAll('#menu button')].map((b) => b.textContent)";

/// The app's window in the shell, as `agent`'s, its ••• menu open.
fn menu_of(b: &mut Browser, api: &Api, name: &str, agent: &str) -> Result<(Page, bool)> {
    let page = open(b, &format!("{}/apps", api.base), agent, &[])?;
    let art = format!("#apps-page .app-row[data-fragment=\"{name}\"] .app-row-art");
    let listed = b.until(&page, &format!("!!document.querySelector({art:?})?.checkVisibility()"), WAIT);
    if listed {
        b.click(&page, &art)?;
    }
    // pressed once the window has come to rest: while it slides in, the
    // point aimed at is another of its buttons by the time it is pressed
    let more = "#stack button[aria-label='More']";
    let settled = "document.getAnimations().every((a) => a.playState !== 'running' || a.effect?.getComputedTiming().iterations === Infinity)";
    let windowed = listed && b.until(&page, &format!("!!document.querySelector({more:?})?.checkVisibility() && {settled}"), WAIT);
    if windowed {
        b.click(&page, more)?;
    }
    let open = windowed && b.until(&page, &format!("{MENU}.includes('Copy link')"), WAIT);
    Ok((page, open))
}

/// A real press on the menu's "Add to phone" (a page opens no window without one).
fn press_add(b: &mut Browser, page: &Page) -> Result<()> {
    b.eval(page, "([...document.querySelectorAll('#menu button')].find((b) => b.textContent === 'Add to phone').id = 'e2e-add', true)")?;
    b.click(page, "#e2e-add")
}

/// Whether a window opened on the fragment's own add page; it is closed.
fn opened(s: &Suite, b: &mut Browser, url: &str) -> Result<bool> {
    let mut at = None;
    s.eventually(WAIT, || {
        at = b.pages().ok().and_then(|l| l.into_iter().find(|(_, u)| u == url));
        at.is_some()
    });
    let Some((target, _)) = at else { return Ok(false) };
    let page = b.attach(&target)?;
    let drawn = b.until(&page, "!!document.querySelector('#add h1')", WAIT);
    b.close(page)?;
    Ok(drawn)
}

/// An app's ••• menu: on a phone alone, "Add to phone"; an iPhone hears what
/// is next first, Android goes straight to the page.
fn shell(s: &mut Suite, api: &Api, b: &mut Browser, name: &str) -> Result<()> {
    let url = api.site_url(name, "__add");
    let (page, shown) = menu_of(b, api, name, DESKTOP)?;
    let items = b.eval(&page, MENU)?;
    s.ok("on a desktop an app's menu offers no Add to phone", shown && items.as_array().is_some_and(|l| !l.contains(&json!("Add to phone"))), &items);
    b.close(page)?;

    let (page, shown) = menu_of(b, api, name, SAFARI_27)?;
    let items = b.eval(&page, MENU)?;
    let offers = shown && items.as_array().is_some_and(|l| l.contains(&json!("Add to phone")));
    if offers {
        press_add(b, &page)?;
    }
    let sheet = offers && b.until(&page, "document.querySelector('dialog.phone-sheet')?.open === true", WAIT);
    let said = b.eval(&page, "document.querySelector('dialog.phone-sheet')?.innerText ?? ''")?;
    let _ = b.screenshot(&page, &s.dir("add-to-phone").join("iphone-sheet.png"));
    s.ok(
        "on an iPhone it says first what is next, over Finite: the app by its title, and Continue",
        sheet && said.as_str().is_some_and(|t| t.contains("Keep Summer \"trips\" & more on your phone") && t.contains("Continue") && t.contains("Next: a few taps in Apple’s menu.")),
        json!({ "items": items, "said": said }),
    );
    if sheet {
        b.click(&page, "dialog.phone-sheet .phone-go")?;
    }
    let came = sheet && opened(s, b, &url)?;
    let closed = b.until(&page, "!document.querySelector('dialog.phone-sheet')", WAIT);
    s.ok("its Continue opens the app's own add page, signed in, and puts the sheet away", came && closed, json!({ "came": came, "closed": closed }));
    b.close(page)?;

    let (page, shown) = menu_of(b, api, name, ANDROID)?;
    if shown {
        press_add(b, &page)?;
    }
    let came = shown && opened(s, b, &url)?;
    let sheet = b.eval(&page, "!!document.querySelector('dialog.phone-sheet')")?;
    s.ok("on Android it opens the app's own add page at once, no sheet before it", came && sheet == json!(false), json!({ "shown": shown, "came": came, "sheet": sheet }));
    b.close(page)
}

/// Settings' row for Finite itself: on a phone's browser alone.
fn shell_settings(s: &mut Suite, api: &Api, b: &mut Browser) -> Result<()> {
    let url = format!("{}/settings", api.base);
    let row = "[...document.querySelectorAll('.settings-action-line')].find((l) => l.textContent.includes('Finite on your home screen'))";
    // the account card whole: its legal links are its last line
    let drawn = "[...document.querySelectorAll('a')].some((a) => a.textContent === 'Terms' && a.checkVisibility())";
    let press = format!("((({row}).querySelector('button').id = 'e2e-row'), true)");

    for (label, agent, scripts) in [("a desktop's Settings", DESKTOP, &[][..]), ("Settings in the Finite a phone opens from its home screen", SAFARI_27, &[STANDALONE][..])] {
        let page = open(b, &url, agent, scripts)?;
        let shown = b.until(&page, drawn, WAIT);
        let none = b.eval(&page, &format!("!({row})"))?;
        s.ok(&format!("{label} has no row for the home screen"), shown && none == json!(true), json!({ "shown": shown, "none": none }));
        b.close(page)?;
    }

    for (label, agent, step) in [("Safari 27", SAFARI_27, "Tap  by the address, then Share"), ("Safari 26", SAFARI_26, "Tap •••, then Share"), ("Android with no offer", ANDROID, "Tap ⋮ at the top right")] {
        let page = open(b, &url, agent, &[])?;
        let shown = b.until(&page, &format!("{drawn} && !!({row})"), WAIT);
        if shown {
            b.eval(&page, &press)?;
            b.click(&page, "#e2e-row")?;
        }
        let sheet = shown && b.until(&page, "document.querySelector('dialog.phone-sheet')?.open === true", WAIT);
        let said = b.eval(&page, "(() => { const d = document.querySelector('dialog.phone-sheet'); return { heading: d?.querySelector('h2')?.textContent, steps: [...d?.querySelectorAll('li') ?? []].map((l) => l.textContent), home: [...d?.querySelectorAll('li') ?? []].filter((l) => l.textContent.includes('Add to Home Screen')).map((l) => !!l.querySelector('svg')) }; })()")?;
        s.ok(
            &format!("{label}: the row's Add shows Finite's own steps there"),
            sheet && said["heading"] == "Put Finite on your phone" && said["steps"].as_array().is_some_and(|l| l.len() == 3 && l[0].as_str().is_some_and(|t| t.starts_with(step)))
                // an iPhone's Add to Home Screen beside Apple's ⊞, as on an app's page
                && said["home"].as_array().is_some_and(|h| h.iter().all(|x| x == true) && h.len() == usize::from(agent != ANDROID)),
            &said,
        );
        b.close(page)?;
    }

    let page = open(b, &url, ANDROID, &[])?;
    let shown = b.until(&page, &format!("{drawn} && !!({row})"), WAIT);
    ensure!(shown, "Android's Settings has the row: {}", b.eval(&page, "document.body.innerText.slice(0, 400)")?);
    b.eval(&page, &press)?;
    b.eval(&page, &offer("dismissed"))?;
    b.click(&page, "#e2e-row")?;
    let asked = b.until(&page, "window.__asked === 1", WAIT);
    let refused = b.eval(&page, &format!("({row}).innerText"))?;
    b.eval(&page, &offer("accepted"))?;
    b.click(&page, "#e2e-row")?;
    let said = b.until(&page, &format!("({row}).innerText.includes('Look for Finite on your home screen.') && ({row}).innerText.includes('Add again')"), WAIT);
    let sheets = b.eval(&page, "document.querySelectorAll('dialog.phone-sheet').length")?;
    s.ok(
        "Android with Chrome's offer: the row asks Chrome's question; refused, it is as it was; taken, it says where to look, and Add again",
        asked && refused.as_str().is_some_and(|t| !t.contains("Look for")) && said && sheets == json!(0),
        json!({ "refused": refused, "now": b.eval(&page, &format!("({row}).innerText"))?, "sheets": sheets }),
    );
    b.eval(&page, BROKEN)?;
    b.click(&page, "#e2e-row")?;
    let guided = b.until(&page, "document.querySelector('dialog.phone-sheet')?.open === true && document.querySelectorAll('dialog.phone-sheet li').length === 3", WAIT);
    s.ok("Chrome would not ask after all: the row shows its menu's steps", guided, guided);
    b.close(page)
}
