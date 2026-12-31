//! The studio template (templates/studio), in Chrome: pictures made,
//! changed and kept, on the Workers AI fake, whose drawings are real JPEGs
//! made from what they are sent (crates/fakes/src/drawings.rs: a picture
//! sent is washed all over, a painted-out spot filled). Valid: words at a
//! shape; an upload; a change of the whole picture; a spot painted and
//! changed, and one erased, everything outside the paint as it was; a crop;
//! each a new picture, seen live by a second page. Who: a holder of the
//! link sees every picture and no way to change one, and is refused when
//! their page asks anyway. Failure: a model's no is said where the picture
//! would be, and tried again; a part whose own page went is finished by
//! another editor's. Removal: the picture and its file go. With
//! `FRAGMENT_E2E_KEEP`, the run keeps its screenshots in `studio-media/`.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use fragment_core::npub;
use fragment_fakes::drawings;
use fragment_nip98::Keys;
use serde_json::{json, Value};

use super::ai_pictures::upload;
use super::templates::person;
use crate::api::Api;
use crate::browser::{Browser, Page};
use crate::Suite;

const WAIT: Duration = Duration::from_secs(30);
/// How much a pixel may move in a JPEG made again from the same pixels, or
/// be off the colour painted: well under what a wash or a fill moves it.
const NEAR: u8 = 14;

struct Studio<'a> {
    api: &'a Api,
    owner: &'a Keys,
    name: String,
}

impl Studio<'_> {
    fn pictures(&self) -> Vec<Value> {
        let r = self.api.op(self.owner, &self.name, "pictures", &format!("list-{}", crate::api::now_ms()), json!({}));
        r.ok().and_then(|r| r.body["result"]["pictures"].as_array().cloned()).unwrap_or_default()
    }

    fn picture(&self, id: i64) -> Value {
        self.pictures().into_iter().find(|p| p["id"] == id).unwrap_or(Value::Null)
    }

    fn file(&self, id: i64) -> Result<crate::api::Reply> {
        self.api.signed(self.owner, "GET", &format!("/api/f/{}/file?path=pictures/{id}.jpg", self.name), None)
    }

    /// Its colour at a place in it (each 0 to 1).
    fn colour(&self, id: i64, x: f64, y: f64) -> [u8; 3] {
        let bytes = self.file(id).map(|r| r.bytes).unwrap_or_default();
        let Ok(picture) = drawings::pixels(&bytes) else { return [0; 3] };
        let at = |of: u32, place: f64| ((f64::from(of) * place) as u32).min(of - 1);
        picture.get_pixel(at(picture.width(), x), at(picture.height(), y)).0
    }
}

fn near(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= NEAR)
}

fn shot(chrome: &mut Browser, page: &Page, dir: &Path, name: &str) {
    let _ = chrome.screenshot(page, &dir.join(name));
}

/// Whether picture `id` shows in the gallery, its image loaded.
fn shows(id: i64) -> String {
    format!("(() => {{ const i = document.querySelector('.tile[data-id=\"{id}\"][data-status=\"ready\"] img'); i?.scrollIntoView(); return !!i && i.complete && i.naturalWidth > 0; }})()")
}

/// Whether the picture view holds `id`, ready to be worked on.
fn open(id: i64) -> String {
    format!("location.hash === '#{id}' && document.querySelector('#viewer').open && document.querySelector('.stage').dataset.status === 'ready' && !!document.querySelector('.thumb[aria-current=true], .strip[hidden]')")
}

/// A stroke over the picture, from one place in it to another (0 to 1).
fn paint(chrome: &mut Browser, page: &Page, from: (f64, f64), to: (f64, f64)) -> Result<()> {
    let r = chrome.eval(page, "(() => { const r = document.querySelector('canvas.paint').getBoundingClientRect(); return [r.left, r.top, r.width, r.height]; })()")?;
    let side = |i: usize| r[i].as_f64().unwrap_or(0.0);
    let at = |(x, y): (f64, f64)| (side(0) + side(2) * x, side(1) + side(3) * y);
    chrome.drag(page, at(from), at(to))
}

pub fn studio(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("studio", &[crate::Need::Chrome, crate::Need::Fakes]) {
        return Ok(());
    }
    let (owner, session) = person(api)?;
    let name = s.named(api, &owner, "studio")?;
    let made = api.create_with(&owner, json!({ "name": name, "template": "studio" }))?;
    let st = api.status(&owner, &name)?;
    let ops: Vec<&str> = st.body["code"]["operations"].as_object().map(|o| o.keys().map(String::as_str).collect()).unwrap_or_default();
    s.ok(
        "a studio made from its template is live, its operations an agent's too",
        made.status == 200 && st.body["code"]["error"].is_null() && ["add", "create", "edit", "picture", "pictures", "remove"].iter().all(|op| ops.contains(op)),
        json!({ "made": made.body, "code": st.body["code"] }),
    );
    let view = made.body["viewToken"].as_str().unwrap_or("").to_string();
    let on = Studio { api, owner: &owner, name: name.clone() };

    let Some(mut chrome) = s.browser()? else {
        s.ok("Chrome is installed for the studio's pages (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let media = s.dir("studio-media");
    chrome.set_cookie(&format!("{}/", api.base), "fragment_session", &session)?;
    let a = chrome.open(&api.site_url(&name, "__signin?return=%2F"))?;
    chrome.viewport(&a, 1280, 900, false)?;
    let other = chrome.another_context()?;
    let b = chrome.open_in(&other, &format!("{}?view={view}", api.site_url(&name, "")))?;
    chrome.viewport(&b, 1280, 900, false)?;
    let ready = chrome.until(&a, "location.pathname === '/' && !document.querySelector('#ask').hidden && !document.querySelector('#empty').hidden && document.querySelectorAll('#ideas button').length === 3", WAIT);
    let theirs = chrome.until(&b, "!document.querySelector('#empty').hidden && document.querySelector('#empty-text').textContent.length > 0", WAIT);
    let looks = chrome.eval(&b, "document.querySelector('#ask').hidden && document.querySelectorAll('#ideas button').length === 0")?;
    s.ok("an empty studio asks its editor for a picture and offers ways to start; who may only look is asked for nothing", ready && theirs && looks == true, json!({ "ready": ready, "theirs": theirs, "looks": looks }));
    shot(&mut chrome, &a, &media, "1-empty.png");

    let (made, uploaded) = make(s, &on, &mut chrome, &a, &b, &media)?;
    let changed = change(s, &on, &mut chrome, &a, made, &media)?;
    parts(s, &on, &mut chrome, &a, uploaded, &media)?;
    crop(s, &on, &mut chrome, &a, uploaded, &media)?;
    refusals(s, &on, &mut chrome, &a, &media)?;
    viewers(s, &on, &mut chrome, &b, changed, &view)?;
    elsewhere(s, &on, uploaded)?;
    repainted(s, &on, &mut chrome, &a, uploaded)?;
    // one between others, then the oldest of all
    for id in [changed, made] {
        removal(s, &on, &mut chrome, &a, &b, id)?;
    }

    for (scheme, width, height, mobile, file) in [("light", 1280, 900, false, "gallery-1280.png"), ("dark", 1280, 900, false, "gallery-1280-dark.png"), ("light", 390, 844, true, "gallery-390.png"), ("dark", 390, 844, true, "gallery-390-dark.png")] {
        chrome.color_scheme(&a, scheme)?;
        chrome.viewport(&a, width, height, mobile)?;
        let _ = chrome.eval(&a, "(scrollTo(0, 0), document.querySelector('#viewer').open && document.querySelector('#viewer').close(), true)");
        chrome.until(&a, "[...document.querySelectorAll('.tile img')].slice(0, 3).every((i) => i.complete)", WAIT);
        let wide = chrome.eval(&a, "document.documentElement.scrollWidth <= innerWidth")?;
        s.ok(&format!("the gallery fits a {width} px page, {scheme}"), wide == true, &wide);
        shot(&mut chrome, &a, &media, file);
    }
    phone(s, &mut chrome, &a, uploaded, &media)
}

/// Words, then an upload: each a picture both pages show. Answers their ids.
fn make(s: &mut Suite, on: &Studio, chrome: &mut Browser, a: &Page, b: &Page, media: &Path) -> Result<(i64, i64)> {
    chrome.click(a, ".chip[data-shape=\"4:3\"]")?;
    chrome.click(a, "#prompt")?;
    chrome.type_text(a, "a red kite over quiet hills")?;
    chrome.click(a, "#create")?;
    let mine = chrome.until(a, &shows(1), WAIT);
    let theirs = chrome.until(b, &shows(1), WAIT);
    let one = on.picture(1);
    let size = fragment_core::picture::size(4, 3);
    let expected = drawings::drawn("a red kite over quiet hills", size.width, size.height, None).expect("the fake draws words");
    s.ok(
        "described and created, a picture is drawn at the shape chosen, and shows on both pages with no reload",
        mine && theirs && one["status"] == "ready" && one["shape"] == "4:3" && one["width"] == size.width && one["height"] == size.height && on.file(1)?.bytes == expected,
        &one,
    );
    s.ok("its words stay, for another take of them", chrome.eval(a, "document.querySelector('#prompt').value")? == "a red kite over quiet hills", "");

    let photo = media.join("valley.jpg");
    std::fs::write(&photo, drawings::photograph(3200, 2400))?;
    chrome.choose_files(a, "#file", &[&photo])?;
    let mine = chrome.until(a, &shows(2), WAIT);
    let two = on.picture(2);
    let same = near(on.colour(2, 0.1, 0.1), drawings::pixels(&std::fs::read(&photo)?).context("the photograph")?.get_pixel(320, 240).0);
    s.ok(
        "a photograph uploaded is kept, no larger than the studio keeps one",
        mine && two["kind"] == "upload" && two["width"] == 2560 && two["height"] == 1920 && on.file(2)?.status == 200 && same,
        json!({ "picture": two, "same": same }),
    );
    Ok((1, 2))
}

/// The whole picture changed as asked; the view follows the new one.
fn change(s: &mut Suite, on: &Studio, chrome: &mut Browser, a: &Page, from: i64, media: &Path) -> Result<i64> {
    chrome.click(a, &format!(".tile[data-id=\"{from}\"] .open"))?;
    let shown = chrome.until(a, &open(from), WAIT);
    chrome.click(a, ".words textarea")?;
    chrome.type_text(a, "make it blue, at dusk")?;
    shot(chrome, a, media, "2-change.png");
    chrome.click(a, ".words button")?;
    let id = 3;
    let follows = chrome.until(a, &open(id), WAIT);
    let made = on.picture(id);
    let strip = chrome.eval(a, "[...document.querySelectorAll('.thumb')].map((t) => t.title)")?;
    s.ok(
        "a change asked for in words is a new picture, which the view follows, beside the one it was made from",
        shown && follows && made["kind"] == "edit" && made["parent"] == from && on.picture(from)["status"] == "ready" && strip.as_array().is_some_and(|t| t.len() == 2),
        json!({ "made": made, "strip": strip, "at": chrome.eval(a, "location.hash")? }),
    );
    shot(chrome, a, media, "3-changed.png");
    Ok(id)
}

/// A spot painted, then changed, and another erased: nothing else moves.
fn parts(s: &mut Suite, on: &Studio, chrome: &mut Browser, a: &Page, from: i64, media: &Path) -> Result<()> {
    let _ = chrome.eval(a, &format!("(location.hash = '{from}', true)"))?;
    let shown = chrome.until(a, &open(from), WAIT);
    chrome.click(a, ".tab[data-tool=paint]")?;
    let waits = chrome.eval(a, "[...document.querySelectorAll('.words button')].every((b) => b.disabled)")?;
    paint(chrome, a, (0.44, 0.5), (0.56, 0.5))?;
    let armed = chrome.until(a, "[...document.querySelectorAll('.words button')].every((b) => !b.disabled)", WAIT);
    s.ok("nothing is asked of a picture until it is painted", shown && waits == true && armed, json!({ "shown": shown, "waits": waits, "armed": armed }));
    chrome.click(a, ".words textarea")?;
    chrome.type_text(a, "a red balloon")?;
    shot(chrome, a, media, "4-painted.png");
    chrome.click(a, ".words button")?;
    let done = chrome.until(a, &open(4), WAIT);
    let part = on.picture(4);
    let red = drawings::colour("red").0;
    let corners = [(0.05, 0.05), (0.95, 0.05), (0.05, 0.95), (0.95, 0.95), (0.5, 0.15), (0.2, 0.5), (0.8, 0.5)];
    let still = corners.iter().filter(|(x, y)| near(on.colour(4, *x, *y), on.colour(from, *x, *y))).count();
    s.ok(
        "a painted spot changed as asked is what was asked for, and nothing outside the paint moved, though the model drew it all again",
        done && part["kind"] == "part" && part["width"] == 2560 && part["height"] == 1920 && near(on.colour(4, 0.5, 0.5), red) && !near(on.colour(from, 0.5, 0.5), red) && still == corners.len(),
        json!({ "part": part, "middle": on.colour(4, 0.5, 0.5), "was": on.colour(from, 0.5, 0.5), "still": still }),
    );
    shot(chrome, a, media, "5-part.png");
    let sent = s.ai.calls().last().cloned();
    let size = sent.as_ref().and_then(|c| {
        use base64::Engine;
        let bytes = base64::engine::general_purpose::STANDARD.decode(c.body["input_image_0"].as_str()?).ok()?;
        fragment_core::media::jpeg_size(&bytes)
    });
    s.ok("only the part around the paint went to the model", size.is_some_and(|(w, h)| w.max(h) == 511) && sent.is_some_and(|c| c.body["prompt"].as_str().is_some_and(|p| p.contains("a red balloon"))), json!(size));

    chrome.click(a, ".tab[data-tool=paint]")?;
    paint(chrome, a, (0.42, 0.5), (0.58, 0.5))?;
    chrome.until(a, "!document.querySelector('.words .quiet').disabled", WAIT);
    chrome.click(a, ".words .quiet")?;
    let done = chrome.until(a, &open(5), WAIT);
    let gone = on.picture(5);
    s.ok(
        "a painted spot erased is gone from the picture",
        done && gone["kind"] == "erase" && gone["parent"] == 4 && !near(on.colour(5, 0.5, 0.5), red) && near(on.colour(5, 0.05, 0.05), on.colour(4, 0.05, 0.05)),
        json!({ "gone": gone, "middle": on.colour(5, 0.5, 0.5) }),
    );
    Ok(())
}

fn crop(s: &mut Suite, on: &Studio, chrome: &mut Browser, a: &Page, from: i64, media: &Path) -> Result<()> {
    let _ = chrome.eval(a, &format!("(location.hash = '{from}', true)"))?;
    let shown = chrome.until(a, &open(from), WAIT);
    chrome.click(a, ".tab[data-tool=crop]")?;
    chrome.click(a, ".tool .chip[aria-label=\"Square, 1:1\"]")?;
    shot(chrome, a, media, "6-crop.png");
    chrome.click(a, ".tool > div > button")?;
    let done = chrome.until(a, &open(6), WAIT);
    let cropped = on.picture(6);
    s.ok(
        "a crop is a new picture of the part kept, at its shape",
        shown && done && cropped["kind"] == "crop" && cropped["parent"] == from && cropped["width"] == 1920 && cropped["height"] == 1920 && near(on.colour(6, 0.0, 0.1), on.colour(from, 0.125, 0.1)),
        &cropped,
    );
    chrome.click(a, ".close")?;
    s.ok("closed, the gallery is back", chrome.until(a, "!document.querySelector('#viewer').open && location.hash === ''", WAIT), "");
    Ok(())
}

/// The model's no, said where the picture would be; tried again there.
fn refusals(s: &mut Suite, on: &Studio, chrome: &mut Browser, a: &Page, media: &Path) -> Result<()> {
    s.ai.fail_next(&[400]);
    let _ = chrome.eval(a, "(scrollTo(0, 0), document.querySelector('#prompt').value = '', true)")?;
    chrome.click(a, "#prompt")?;
    chrome.type_text(a, "a yellow boat")?;
    chrome.press(a, "Enter", false)?;
    let said = chrome.until(a, "((t) => t.includes('Try again, or in other words') && !t.includes('400'))(document.querySelector('.tile[data-id=\"7\"][data-status=failed] .note')?.innerText ?? '')", WAIT);
    shot(chrome, a, media, "7-refused.png");
    s.ok("what the model refuses is said where the picture would be, in plain words (an agent reads the model's own), and the run ends well", said && on.picture(7)["status"] == "failed" && on.picture(7)["why"].as_str().is_some_and(|w| w.contains("the model answered 400")), on.picture(7));
    chrome.click(a, ".tile[data-id=\"7\"] .acts button")?;
    let again = chrome.until(a, &format!("{} && !document.querySelector('.tile[data-id=\"7\"]')", shows(8)), WAIT);
    s.ok("tried again, it is made, in the failed one's place", again && on.picture(8)["prompt"] == "a yellow boat" && on.picture(7).is_null(), on.picture(8));
    Ok(())
}

/// Who may only look: every picture, and nothing to change one with.
fn viewers(s: &mut Suite, on: &Studio, chrome: &mut Browser, b: &Page, id: i64, view: &str) -> Result<()> {
    let _ = chrome.eval(b, &format!("(location.hash = '{id}', true)"))?;
    let shown = chrome.until(b, &open(id), WAIT);
    let offered = chrome.eval(b, "[...document.querySelectorAll('.panel button, .panel a')].map((n) => n.innerText.trim()).filter(Boolean)")?;
    s.ok("a holder of the link opens a picture and may only save it, or see what it was", shown && offered == json!(["Download", "Hold to compare"]), &offered);
    // refused as whoever holds the link, and as someone added to look
    let cookie = format!("fragview={view}");
    let viewer = on.api.person()?;
    let r = on.api.share(&on.name, &npub::encode(viewer.pubkey_hex()), "viewer")?;
    anyhow::ensure!(r.status == 200, "adding a viewer: {r}");
    let mut refused = vec![];
    for (op, input) in [("create", json!({ "prompt": "mine" })), ("edit", json!({ "id": id, "prompt": "mine" })), ("remove", json!({ "id": id })), ("begin", json!({ "kind": "create" })), ("settle", json!({ "id": id, "status": "failed" }))] {
        let holder = on.api.browser_op(&on.name, op, &format!("holder-{op}"), input.clone(), Some(&cookie))?.status;
        refused.push((op, holder, on.api.op(&viewer, &on.name, op, &format!("viewer-{op}"), input)?.status));
    }
    s.ok("and is refused each change their page might ask, as is a viewer", refused.iter().all(|(_, holder, viewer)| (*holder, *viewer) == (401, 403)) && on.picture(id)["status"] == "ready", json!(refused));
    let _ = chrome.eval(b, "(document.querySelector('#viewer').close(), true)")?;
    Ok(())
}

/// A part asked for by an editor whose page is gone: another editor's open
/// page puts it back in its picture.
fn elsewhere(s: &mut Suite, on: &Studio, from: i64) -> Result<()> {
    let editor = on.api.person()?;
    let r = on.api.share(&on.name, &npub::encode(editor.pubkey_hex()), "editor")?;
    anyhow::ensure!(r.status == 200, "adding an editor: {r}");
    let sha = upload(on.api, &editor, &on.name, &drawings::drawn("a green valley", 400, 300, None).expect("a part"))?;
    // a white pixel, seen whole: the whole part is the paint
    let mask = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8/5+hHgAHggJ/PchI7wAAAABJRU5ErkJggg==";
    let part = json!({ "sha256": sha, "x": 100, "y": 100, "width": 400, "height": 300, "mask": mask });
    let r = on.api.op(&editor, &on.name, "edit", "elsewhere", json!({ "id": from, "prompt": "a violet door", "part": part }))?;
    let blending = s.eventually(WAIT, || on.picture(9)["status"] == "blending");
    let whole = s.eventually(WAIT * 2, || on.picture(9)["status"] == "ready");
    let cleared = s.eventually(WAIT, || on.api.signed(on.owner, "GET", &format!("/api/f/{}/file?path=parts/9.jpg", on.name), None).is_ok_and(|r| r.status == 404));
    s.ok("a part whose own page is gone is put back in its picture by another editor's page", r.status == 200 && blending && whole && cleared && on.picture(9)["width"] == 2560, json!({ "cleared": cleared, "asked": r.body, "picture": on.picture(9) }));
    Ok(())
}

/// A painted spot the model refused, painted again: its words are kept, and
/// it stays until the new one takes its place.
fn repainted(s: &mut Suite, on: &Studio, chrome: &mut Browser, a: &Page, from: i64) -> Result<()> {
    let _ = chrome.eval(a, &format!("(location.hash = '{from}', true)"))?;
    let shown = chrome.until(a, &open(from), WAIT);
    chrome.click(a, ".tab[data-tool=paint]")?;
    paint(chrome, a, (0.44, 0.5), (0.56, 0.5))?;
    chrome.click(a, ".words textarea")?;
    chrome.type_text(a, "a red door")?;
    s.ai.fail_next(&[400]);
    chrome.click(a, ".words button")?;
    let failed = s.eventually(WAIT, || on.picture(10)["status"] == "failed");
    chrome.until(a, "location.hash === '#10' && document.querySelector('.stage').dataset.status === 'failed'", WAIT);
    chrome.click(a, ".close")?;
    chrome.until(a, "!document.querySelector('#viewer').open", WAIT);
    let _ = chrome.eval(a, "(scrollTo(0, 0), true)")?;
    chrome.click(a, ".tile[data-id=\"10\"] .acts button")?;
    let asked = chrome.until(a, &format!("{} && document.querySelector('.tab[data-tool=paint]').ariaSelected === 'true' && document.querySelector('.words textarea').value === 'a red door'", open(from)), WAIT);
    let kept = on.picture(10)["status"] == "failed";
    paint(chrome, a, (0.44, 0.5), (0.56, 0.5))?;
    chrome.click(a, ".words button")?;
    let done = chrome.until(a, &open(11), WAIT);
    s.ok(
        "a painted spot the model refused is painted again with its words, and the failed one stays until the new one takes its place",
        shown && failed && asked && kept && done && on.picture(11)["prompt"] == "a red door" && on.picture(11)["status"] == "ready" && on.picture(10).is_null(),
        json!({ "failed": failed, "asked": asked, "kept": kept, "done": done, "new": on.picture(11), "old": on.picture(10) }),
    );
    chrome.click(a, ".close")?;
    chrome.until(a, "!document.querySelector('#viewer').open && location.hash === ''", WAIT);
    Ok(())
}

/// The picture view on a phone: the picture over its tools, painted by a
/// finger, which moves the brush and not the page.
fn phone(s: &mut Suite, chrome: &mut Browser, a: &Page, id: i64, media: &Path) -> Result<()> {
    let _ = chrome.eval(a, &format!("(location.hash = '{id}', true)"))?;
    let shown = chrome.until(a, &open(id), WAIT);
    let stacked = chrome.eval(a, "document.querySelector('.stage').getBoundingClientRect().bottom <= document.querySelector('.panel').getBoundingClientRect().top + 1 && document.querySelector('#viewer').scrollWidth <= innerWidth")?;
    let named = chrome.eval(a, "(() => { const e = document.querySelector('.asked'); return e.innerText !== '' && e.clientHeight >= 16 && e.scrollHeight <= e.clientHeight + 1; })()")?;
    chrome.click(a, ".tab[data-tool=paint]")?;
    let at = chrome.eval(a, "(() => { const r = document.querySelector('canvas.paint').getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; })()")?;
    let (x, y) = (at[0].as_f64().unwrap_or(0.0), at[1].as_f64().unwrap_or(0.0));
    chrome.touches(a, "touchStart", &[(x - 30.0, y)])?;
    for step in 1..=6 {
        chrome.touches(a, "touchMove", &[(x - 30.0 + 10.0 * f64::from(step), y + 4.0 * f64::from(step))])?;
    }
    chrome.touches(a, "touchEnd", &[])?;
    let painted = chrome.until(a, "[...document.querySelectorAll('.words button')].every((b) => !b.disabled) && document.querySelector('#viewer').scrollTop === 0", WAIT);
    s.ok("on a phone the picture is over its tools, what it was asked for in full, and a finger paints it", shown && stacked == true && named == true && painted, json!({ "stacked": stacked, "named": named, "painted": painted }));
    for (scheme, file) in [("dark", "picture-390-dark.png"), ("light", "picture-390.png")] {
        chrome.color_scheme(a, scheme)?;
        shot(chrome, a, media, file);
    }
    Ok(())
}

fn removal(s: &mut Suite, on: &Studio, chrome: &mut Browser, a: &Page, b: &Page, id: i64) -> Result<()> {
    let _ = chrome.eval(a, &format!("(location.hash = '{id}', true)"))?;
    let shown = chrome.until(a, &open(id), WAIT);
    chrome.click(a, ".deeds button.deed:last-child")?;
    let asked = chrome.until(a, "document.querySelector('.deeds button.deed:last-child').innerText.includes('Remove for good?')", WAIT) && on.picture(id)["status"] == "ready";
    chrome.click(a, ".deeds button.deed:last-child")?;
    let gone = format!("!document.querySelector('.tile[data-id=\"{id}\"]')");
    let both = chrome.until(a, &format!("!document.querySelector('#viewer').open && {gone}"), WAIT) && chrome.until(b, &gone, WAIT);
    let file = s.eventually(WAIT, || on.file(id).is_ok_and(|r| r.status == 404));
    s.ok("removed, once it is said twice, a picture and its file go, from every page", shown && asked && both && file, json!({ "asked": asked, "both": both, "file": file }));
    Ok(())
}
