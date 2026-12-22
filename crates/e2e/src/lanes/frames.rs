//! Frames (docs/api.md, Frame sessions):
//! the platform's own page, the shell, frames fragments signed in, as its
//! tabs do, through its mint (`/auth/frame`), and nothing else mints. The
//! lane loads the shell at `/` and adds the frames with a script of its
//! own over DevTools, as the shell's code does (so each frame is one the
//! lane chose, whatever the shell opens itself).
//!
//! Over HTTP, as a browser sends it: the mint answers only a frame of the
//! platform's own page; its token works once, for its fragment only, and
//! only in a frame; the frame's cookie opens no top-level page; a public
//! fragment answers a frame with no session as it answers a stranger. In
//! the browser: the owner's members-only fragment frames signed in as them
//! (its page's `me()`, and whom its operation call acts as), its cookie
//! partitioned under the platform's page; a fragment shared with the
//! person frames signed in as them; a stranger's members-only fragment
//! does not (the frame says a tab must ask, and the page around it hears
//! why); a fragment's page framed there cannot mint for another; a public
//! fragment frames for someone signed out; an app's window, the shell's
//! own frame of it, is lent no microphone.
//!
//! It runs on the node as the lanes start it (the platform on 127.0.0.1,
//! cross-site from the fragments), in a Chrome of its own that blocks
//! third-party cookies, as Safari does, so a frame signs in only through
//! its partitioned cookie, and that keeps frames in the page's process,
//! so the lane can read them.

use std::time::Duration;

use anyhow::Result;
use serde_json::{json, Value};

use super::isolation::{as_browser, cookie_of, frame, frame_says, made};
use super::templates::{email_of, person};
use crate::api::{Api, Call, Reply};
use crate::browser::{Browser, Page};
use crate::Suite;

/// A page that shows who it is to its fragment (`me({ email: true })`,
/// with its email, or `email:none`; a plain `me()`, the hello alone) and whom an operation it calls acts as, once each
/// answers.
const WHO_PAGE: &str = r#"<p>inside TEXT</p><p id="me">me?</p><p id="plain">plain?</p><p id="op">op?</p>
<script type="module">
import * as fragment from "./__fragment.js";
const show = (id, text) => { document.getElementById(id).textContent = text; };
fragment.me({ email: true }).then((m) => show("me", "me:" + m.principal + " email:" + (m.email ?? "none")));
fragment.me().then((m) => show("plain", "plain-email:" + (m.email ?? "none")));
fragment.call("whoami", {}).then((r) => show("op", "op:" + r.principal), (e) => show("op", "op refused " + e.status));
</script>"#;
const WHO_APP: &str = r#"import { DurableObject } from "cloudflare:workers";
export class App extends DurableObject {
  whoami(input, call) {
    return { principal: call.principal };
  }
}
"#;
const WHO_JSON: &str = r#"{ "operations": { "whoami": { "kind": "mutation", "role": "viewer", "input": { "type": "object", "additionalProperties": false } } } }"#;

/// A page that asks for the microphone as it loads, and says what the
/// browser answered; asks the shell for it as it loads (`loaded`), from its
/// button (`asked`), and when told to (`{askNow: nonce}`, a message of its
/// own window's), saying each answer by its nonce.
const MIC_PAGE: &str = r#"<p id="mic">mic?</p><p id="loaded">loaded?</p><p id="again">again?</p><p id="asked">asked?</p>
<button id="ask-mic" type="button" style="font-size:32px;padding:16px">Use the microphone</button>
<script>
const say = (id, text) => { const e = document.getElementById(id); if (e) e.textContent = text; };
if (!navigator.mediaDevices?.getUserMedia) say("mic", "mic:none");
else navigator.mediaDevices.getUserMedia({ audio: true }).then(
  (stream) => say("mic", "mic:live " + stream.getAudioTracks().map((t) => t.readyState).join()),
  (e) => say("mic", "mic:refused " + e.name),
);
const ask = (nonce) => parent.postMessage({ fragment: "microphone?", nonce }, "*");
addEventListener("message", (e) => {
  if (e.data?.fragment === "microphone") say(e.data.nonce, "answer " + JSON.stringify({ ok: e.data.ok, error: e.data.error ?? null }));
  if (typeof e.data?.askNow === "string") ask(e.data.askNow);
});
ask("loaded");
document.getElementById("ask-mic").onclick = () => ask("asked");
</script>"#;
/// `MIC_PAGE`'s ask as it loads: a page without it asks only when told.
const MIC_LOAD_ASK: &str = "ask(\"loaded\");";

/// The shell at `/settings`, once it has asked who is signed in and shows
/// them their settings (which a person with no chat yet sees too: `/`
/// would make their first agent).
pub(super) const SIGNED_IN: &str = "!document.getElementById('layout').hidden && !document.getElementById('settings-page').hidden";
/// The shell signed out: it asks them to sign in.
const SIGNED_OUT: &str = "!!document.querySelector('#first-run-card a[href^=\"/auth/login\"]')";

/// What a page around frames hears from them: every message, with its origin.
const LISTEN: &str = "(() => { window.heard = []; addEventListener('message', (e) => heard.push({ origin: e.origin, data: e.data })); return true; })()";

fn who(text: &str) -> Value {
    json!([
        { "path": "site/index.html", "text": WHO_PAGE.replace("TEXT", text) },
        { "path": "app.mjs", "text": WHO_APP },
        { "path": "fragment.json", "text": WHO_JSON },
    ])
}

/// The Set-Cookie line for `name`, whole.
fn cookie_line(r: &Reply, name: &str) -> String {
    r.headers.get_all("set-cookie").iter().filter_map(|v| v.to_str().ok()).find(|c| c.starts_with(&format!("{name}="))).unwrap_or("").to_string()
}

/// A `?token=` from a redirect to `__signin`.
fn token_of(location: &str) -> String {
    location.split("token=").nth(1).unwrap_or("").split('&').next().unwrap_or("").to_string()
}

pub fn frames(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("frames", &[crate::Need::Chrome, crate::Need::TwoSites]) {
        return Ok(());
    }
    let (owner, owner_session) = person(api)?;
    let (guest, guest_session) = person(api)?;
    let (stranger, stranger_session) = person(api)?;
    let (owner_id, guest_id) = (api.identity(&owner)?, api.identity(&guest)?);
    let own = made(api, &owner, &s.name("fown"), "blank", who("own"), "members")?;
    let shared = made(api, &owner, &s.name("fshared"), "blank", who("shared"), "members")?;
    let r = api.share(&shared, &guest_id, "viewer")?;
    anyhow::ensure!(r.status == 200, "sharing {shared}: {r}");
    let theirs = made(api, &stranger, &s.name("ftheirs"), "blank", who("theirs"), "members")?;
    let open = made(api, &stranger, &s.name("fopen"), "blank", who("open"), "public")?;
    // the owner's app, members-only until the shell has listed it
    let flipped = made(api, &owner, &s.name("fflip"), "blank", who("flipped"), "members")?;
    // the owner's chat, shared with the guest (members-only, as a chat is made)
    let chat = api.qualified(&owner, &s.name("fchat"))?;
    let r = api.create_with(&owner, json!({ "name": chat, "template": "chat" }))?;
    anyhow::ensure!(r.status == 200, "making {chat}: {r}");
    let r = api.share(&chat, &guest_id, "editor")?;
    anyhow::ensure!(r.status == 200, "sharing {chat}: {r}");
    let names = Names { own: &own, shared: &shared, theirs: &theirs, open: &open, flipped: &flipped, chat: &chat };
    over_http(s, api, (&owner_session, &guest_session, &stranger_session), &names)?;
    let flip = || -> Result<()> {
        let r = api.signed(&owner, "PUT", &format!("/api/f/{flipped}/visibility"), Some(&json!({ "visibility": "public" })))?;
        anyhow::ensure!(r.status == 200, "{flipped} made public: {r}");
        Ok(())
    };
    let (owner_email, guest_email) = (email_of(&owner), email_of(&guest));
    in_chrome(s, api, &names, (&owner_id, &owner_session, &owner_email), (&guest_id, &guest_session, &guest_email), &flip)?;
    app_microphone(s, api, (&owner, &owner_session), &guest_id, &guest_session)
}

/// The microphone, the person's to lend once per app (FIN-615 PR 11): an
/// app's frame names its origin for it (`allow="… microphone <origin>"`)
/// only once their yes is on their row; the shell's one ask dialog asks it,
/// one ask at a time, and a frame told Not now asks nothing more until the
/// shell loads it again. Valid: an app shared with a person, opened from
/// their dock: its frame's policy names none and its page's request is
/// refused (in this Chrome, whose fake media UI would answer a prompt yes);
/// its ask as it loads opens the dialog, saying it is shared with them; Not
/// now keeps nothing, and its ask again opens nothing; its window's Reload
/// lets it ask again, and while that dialog is open another app's ask opens
/// nothing ("busy"); Allow keeps the yes and makes its frame again, lent it.
/// Its window in another tab, made before the yes, is not made again under
/// their hand, but its Reload takes the yes; the window's ⋯ in the first
/// tab takes it back, and the other tab's frame is made again, lent none.
/// The same app at a chat's address (`/?chat=`, an alert's), framed in the
/// middle column, is lent none either. A chat is lent none until its
/// person's one yes for every chat (the shell's `PUT …/microphone`, as
/// their Allow), which lends every chat of theirs.
fn app_microphone(s: &mut Suite, api: &Api, (owner, owner_session): (&fragment_nip98::Keys, &str), guest_id: &str, guest_session: &str) -> Result<()> {
    let wait = Duration::from_secs(20);
    let app = made(api, owner, &s.name("fmic"), "blank", json!([{ "path": "site/index.html", "text": MIC_PAGE }]), "members")?;
    let quiet = made(api, owner, &s.name("fmicquiet"), "blank", json!([{ "path": "site/index.html", "text": MIC_PAGE.replace(MIC_LOAD_ASK, "") }]), "members")?;
    for name in [&app, &quiet] {
        let r = api.share(name, guest_id, "viewer")?;
        anyhow::ensure!(r.status == 200, "sharing {name}: {r}");
    }
    let Some(mut chrome) = safari_like(s)? else {
        s.ok("Chrome is installed for the frames lane (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    chrome.set_cookie(&format!("{}/", api.base), "fragment_session", guest_session)?;
    let shots = s.dir("frames-mic");
    let frame_of = |name: &str| serde_json::to_string(&format!("iframe[data-fragment=\"{name}\"]")).unwrap_or_default();
    // `name`'s window opened from the dock of `shell`, its page up
    fn open_in(s: &Suite, chrome: &mut Browser, shell: &Page, name: &str, wait: Duration) -> Result<bool> {
        let icon = format!("document.querySelector({})", serde_json::to_string(&format!("#apps [data-key=\"app:{name}\"]"))?);
        let up = chrome.until(shell, &format!("!document.getElementById('layout').hidden && !!{icon}"), wait);
        chrome.eval(shell, &format!("({icon}?.click(), true)"))?;
        Ok(up && s.eventually(wait, || chrome.eval_in_frame(shell, name, "document.getElementById('mic')?.textContent.startsWith('mic:') === true").ok() == Some(json!(true))))
    }
    // a shell of its own, at a desktop's width
    fn a_shell(chrome: &mut Browser, api: &Api) -> Result<Page> {
        let shell = chrome.open(&format!("{}/", api.base))?;
        chrome.viewport(&shell, 1280, 860, false)?;
        Ok(shell)
    }
    // what `name`'s page heard for its ask `nonce`, once it heard
    fn heard(s: &Suite, chrome: &mut Browser, shell: &Page, name: &str, nonce: &str, wait: Duration) -> Value {
        let read = format!("document.getElementById({}).textContent", serde_json::to_string(nonce).unwrap_or_default());
        let came = s.eventually(wait, || chrome.eval_in_frame(shell, name, &format!("{read}.startsWith('answer')")).ok() == Some(json!(true)));
        if came { chrome.eval_in_frame(shell, name, &read).unwrap_or_default() } else { Value::Null }
    }
    let told = |v: &Value, error: &str| v.as_str().is_some_and(|t| t.contains("\"ok\":false") && t.contains(&format!("\"error\":\"{error}\"")));
    let dialog = "document.getElementById('ask-dialog')";
    let asking_for = |name: &str| format!("{dialog}.open && {dialog}.dataset.ask === {}", serde_json::to_string(&format!("mic:{name}")).unwrap_or_default());
    let pane_action = |name: &str, action: &str| format!("document.querySelector({})?.closest('.pane')?.querySelector('.pane-action[aria-label=\"{action}\"]')", frame_of(name));
    let allow_now = |name: &str| format!("document.querySelector({})?.allow ?? null", frame_of(name));

    // opened: lent none, and its ask as it loads opens the dialog
    let shell = a_shell(&mut chrome, api)?;
    let up = open_in(s, &mut chrome, &shell, &app, wait)?;
    let allow = chrome.eval(&shell, &allow_now(&app))?;
    let said = chrome.eval_in_frame(&shell, &app, "document.getElementById('mic')?.textContent ?? null").unwrap_or_default();
    let asked = chrome.until(&shell, &asking_for(&app), wait);
    let title = chrome.eval(&shell, "document.getElementById('ask-title').textContent")?;
    let buttons = chrome.eval(&shell, "[document.getElementById('ask-cancel').textContent, document.getElementById('ask-go').textContent]")?;
    s.ok(
        "an app's window is lent no microphone (its policy names none, and its page's request is refused); its ask as it loads opens the shell's one dialog, saying the app is shared with them",
        up && allow == json!(format!("clipboard-write {}", api.site_origin(&app))) && said.as_str().is_some_and(|t| t.starts_with("mic:refused")) && asked && title.as_str().is_some_and(|t| t.starts_with("Let ") && t.ends_with(", an app shared with you, use your microphone?")) && buttons == json!(["Not now", "Allow"]),
        json!({ "up": up, "allow": allow, "said": said, "asked": asked, "title": title, "buttons": buttons }),
    );
    let armed = chrome.until(&shell, "!document.getElementById('ask-go').disabled", wait);
    super::chat::shell_shots(&mut chrome, &shell, &shots, "mic-ask-app", (1280, 860))?;
    // Not now, then its ask again
    chrome.click(&shell, "#ask-cancel")?;
    let loaded = heard(s, &mut chrome, &shell, &app, "loaded", wait);
    chrome.eval_in_frame(&shell, &app, "(window.postMessage({ askNow: 'again' }, '*'), true)")?;
    let again = heard(s, &mut chrome, &shell, &app, "again", wait);
    let shut = chrome.eval(&shell, &format!("!{dialog}.open"))? == json!(true);
    let row_of = |name: &str| -> Value {
        super::shell::shell(api, guest_session, "GET", "/api/fragments", None, &[]).ok().and_then(|r| r.body["fragments"].as_array().and_then(|a| a.iter().find(|f| f["name"] == name).cloned())).unwrap_or(Value::Null)
    };
    let kept_none = row_of(&app)["microphone"].is_null();
    s.ok(
        "Not now keeps nothing, and the frame told it asks nothing more: its ask again opens no dialog, and it is told so",
        armed && told(&loaded, "declined") && told(&again, "declined") && shut && kept_none,
        json!({ "loaded": loaded, "again": again, "no dialog": shut, "kept none": kept_none }),
    );
    // another app open beside it, which asks only when told
    let quiet_up = open_in(s, &mut chrome, &shell, &quiet, wait)?;
    // its window's Reload: loaded again by the shell, it asks again as it loads
    chrome.eval(&shell, &format!("({}?.click(), true)", pane_action(&app, "Reload")))?;
    let reasked = chrome.until(&shell, &asking_for(&app), wait);
    // the other app asks while that dialog is open
    chrome.eval_in_frame(&shell, &quiet, "(window.postMessage({ askNow: 'asked' }, '*'), true)")?;
    let busy = heard(s, &mut chrome, &shell, &quiet, "asked", wait);
    let still = chrome.eval(&shell, &asking_for(&app))? == json!(true);
    s.ok(
        "loaded again by the shell (its window's Reload), it asks again; while that dialog is open, another frame's ask opens nothing, and it is told the shell is busy",
        quiet_up && reasked && told(&busy, "busy") && still,
        json!({ "quiet up": quiet_up, "reasked": reasked, "busy": busy, "still its own": still }),
    );
    // its window in another tab, made before the yes (its own dialog let go)
    let other = a_shell(&mut chrome, api)?;
    let other_up = open_in(s, &mut chrome, &other, &app, wait)?;
    let other_asked = chrome.until(&other, &asking_for(&app), wait);
    chrome.click(&other, "#ask-cancel")?;
    // back to the first tab: Allow, once armed (its timer held while the tab was behind)
    chrome.front(&shell)?;
    let armed_again = chrome.until(&shell, "!document.getElementById('ask-go').disabled", wait);
    chrome.click(&shell, "#ask-go")?;
    let lent_allow = serde_json::to_string(&format!("clipboard-write {o}; microphone {o}", o = api.site_origin(&app)))?;
    let clipboard_only = format!("clipboard-write {}", api.site_origin(&app));
    let relent = chrome.until(&shell, &format!("document.querySelector({})?.allow === {lent_allow}", frame_of(&app)), wait);
    let live = s.eventually(wait, || chrome.eval_in_frame(&shell, &app, "document.getElementById('mic').textContent.startsWith('mic:live')").ok() == Some(json!(true)));
    let kept = row_of(&app)["microphone"] == json!(true);
    s.ok(
        "Allow keeps the yes on their row and makes its frame again, lent it: its page records",
        armed_again && relent && live && kept,
        json!({ "armed": armed_again, "relent": relent, "live": live, "kept": kept }),
    );
    // the other tab: not made again under their hand; its Reload takes the yes
    std::thread::sleep(Duration::from_secs(1));
    chrome.front(&other)?;
    let untouched = chrome.eval(&other, &allow_now(&app))?;
    chrome.eval(&other, &format!("({}?.click(), true)", pane_action(&app, "Reload")))?;
    let reloaded = chrome.until(&other, &format!("document.querySelector({})?.allow === {lent_allow}", frame_of(&app)), wait);
    s.ok(
        "its window in another tab, made before the yes, is not made again under their hand, and its Reload makes it with the yes",
        other_up && other_asked && untouched == clipboard_only.as_str() && reloaded,
        json!({ "up": other_up, "asked there": other_asked, "untouched": untouched, "reloaded": reloaded }),
    );
    // its window's More: the microphone taken back, in both tabs
    chrome.front(&shell)?;
    let more = pane_action(&app, "More");
    chrome.eval(&shell, &format!("({more}?.click(), true)"))?;
    let item = "[...document.querySelectorAll('[role=menuitem]')].find((b) => b.textContent.includes('Turn off microphone'))";
    let offered = chrome.until(&shell, &format!("!!{item}"), wait);
    super::chat::shell_shots(&mut chrome, &shell, &shots, "mic-off-app", (1280, 860))?;
    // its item pressed in the same turn its menu is (re)opened: the shell
    // closes a menu on resize or blur, and the shots' viewport change
    // delivers its resize late, so a press in a later turn could find the
    // menu gone and do nothing (#1580's CI, twice)
    let pressed = chrome.eval(&shell, &format!("(() => {{ let i = {item}; if (!i || i.closest('[inert]')) {{ {more}?.click(); i = {item}; }} i?.click(); return !!i; }})()"))? == json!(true);
    let unlent = chrome.until(&shell, &format!("document.querySelector({})?.allow === {}", frame_of(&app), serde_json::to_string(&clipboard_only)?), wait);
    let taken = s.eventually(wait, || row_of(&app)["microphone"].is_null());
    let elsewhere = chrome.until(&other, &format!("document.querySelector({})?.allow === {}", frame_of(&app), serde_json::to_string(&clipboard_only)?), wait);
    let refused_again = elsewhere && s.eventually(wait, || chrome.eval_in_frame(&other, &app, "document.getElementById('mic').textContent.startsWith('mic:refused')").ok() == Some(json!(true)));
    s.ok(
        "its window's ⋯ offers Turn off microphone while it is lent, which takes the yes back and makes its frame again, lent none, in this tab and the other",
        offered && pressed && unlent && taken && elsewhere && refused_again,
        json!({ "offered": offered, "pressed": pressed, "unlent": unlent, "taken": taken, "elsewhere": elsewhere, "refused again": refused_again }),
    );
    chrome.close(other)?;
    chrome.close(shell)?;
    // the policy of `name`'s frame in `scope` (the middle column's, a window's)
    let allow_of = |chrome: &mut Browser, page: &Page, scope: &str, name: &str| -> Result<Value> {
        let frame = serde_json::to_string(&format!("{scope} iframe[data-fragment=\"{name}\"]"))?;
        chrome.eval(page, &format!("document.querySelector({frame})?.allow ?? null"))
    };

    // the app at a chat's address: framed in the middle column, as a chat is
    let shell = chrome.open(&format!("{}/?chat={app}", api.base))?;
    let framed = chrome.until(&shell, &format!("!!document.querySelector({})", serde_json::to_string(&format!("#frames iframe[data-fragment=\"{app}\"]"))?), wait);
    let allow = allow_of(&mut chrome, &shell, "#frames", &app)?;
    s.ok(
        "an app at a chat's address (`/?chat=`), framed in the middle column, is lent no microphone either",
        framed && allow == json!(format!("clipboard-write {}", api.site_origin(&app))),
        json!({ "framed": framed, "allow": allow }),
    );
    chrome.close(shell)?;

    // a chat of the release's that reaches its owner's accounts, opened from Apps
    let chat = api.qualified(owner, &s.name("fmicchat"))?;
    let r = api.create_with(owner, json!({ "name": chat, "template": "chat" }))?;
    anyhow::ensure!(r.status == 200, "making {chat}: {r}");
    let key = json!({ "value": "sk-e2e-frames-never-shown", "hosts": ["api.example.com"] });
    let r = api.signed(owner, "PUT", &format!("/api/f/{chat}/secrets/API_KEY"), Some(&key))?;
    anyhow::ensure!(r.status == 200, "a key on {chat}: {r}");
    let reaches = s.eventually(wait, || {
        let r = api.signed(owner, "GET", "/api/fragments", None).ok();
        r.and_then(|r| r.body["fragments"].as_array().and_then(|a| a.iter().find(|f| f["name"] == chat.as_str()).map(|f| f["sharing"]["reach"] == true && f["chatRelease"] == true))) == Some(true)
    });
    chrome.set_cookie(&format!("{}/", api.base), "fragment_session", owner_session)?;
    let apps = chrome.open(&format!("{}/apps", api.base))?;
    let row = format!("document.querySelector({})", serde_json::to_string(&format!("article.app-row[data-key=\"{chat}\"] .app-row-art"))?);
    let listed = reaches && chrome.until(&apps, &format!("!!{row}"), wait);
    chrome.eval(&apps, &format!("({row}?.click(), true)"))?;
    let window = listed && chrome.until(&apps, &format!("!!document.querySelector({})", serde_json::to_string(&format!("#stack iframe[data-fragment=\"{chat}\"]"))?), wait);
    let before = allow_of(&mut chrome, &apps, "#stack", &chat)?;
    chrome.close(apps)?;
    // their one yes for every chat (the shell's Allow), from this chat
    let other = api.qualified(owner, &s.name("fmicother"))?;
    let r = api.create_with(owner, json!({ "name": other, "template": "chat" }))?;
    anyhow::ensure!(r.status == 200, "making {other}: {r}");
    let yes = super::shell::shell(api, owner_session, "PUT", &format!("/api/fragments/{chat}/microphone"), Some(&json!({ "microphone": true })), &[])?;
    let lent = |name: &str| -> bool {
        super::shell::shell(api, owner_session, "GET", "/api/fragments", None, &[]).ok().and_then(|r| r.body["fragments"].as_array().and_then(|a| a.iter().find(|f| f["name"] == name).map(|f| f["microphone"] == true))) == Some(true)
    };
    let both = s.eventually(wait, || lent(&chat) && lent(&other));
    let apps = chrome.open(&format!("{}/apps", api.base))?;
    let listed_again = chrome.until(&apps, &format!("!!{row}"), wait);
    chrome.eval(&apps, &format!("({row}?.click(), true)"))?;
    let window_again = listed_again && chrome.until(&apps, &format!("!!document.querySelector({})", serde_json::to_string(&format!("#stack iframe[data-fragment=\"{chat}\"]"))?), wait);
    let after = allow_of(&mut chrome, &apps, "#stack", &chat)?;
    s.ok(
        "a chat of the release's (its row says so) is lent no microphone until its person's yes; their one yes for chats lends every chat of theirs, and its window then names the chat's own origin",
        window && before == json!(format!("clipboard-write {}", api.site_origin(&chat))) && yes.status == 200 && both && window_again && after == json!(format!("clipboard-write {o}; microphone {o}", o = api.site_origin(&chat))),
        json!({ "reaches": reaches, "before": before, "yes": yes.status, "both": both, "after": after }),
    );
    chrome.close(apps)?;
    Ok(())
}

struct Names<'a> {
    own: &'a str,
    shared: &'a str,
    theirs: &'a str,
    open: &'a str,
    /// the owner's app, members-only until made public under a shell's list
    flipped: &'a str,
    /// the owner's chat, shared with the guest
    chat: &'a str,
}

fn over_http(s: &mut Suite, api: &Api, (owner_session, guest_session, stranger_session): (&str, &str, &str), n: &Names<'_>) -> Result<()> {
    let platform = api.base.clone();
    let session = format!("fragment_session={owner_session}");
    let mint_url = |name: &str| format!("{platform}/auth/frame?name={name}&return=/x");
    let mint = |name: &str, dest: &str, site: &str| as_browser(api, "GET", mint_url(name), dest, site, &session);

    // ---- only a frame of the platform's own page mints
    let mut refused = vec![];
    for (dest, site) in [("document", "same-origin"), ("document", "none"), ("empty", "same-origin"), ("object", "same-origin"), ("iframe", "same-site"), ("iframe", "cross-site"), ("iframe", "none")] {
        let r = mint(n.own, dest, site)?;
        if r.status != 403 || r.header("location").contains("__signin") {
            refused.push(format!("{dest} from {site}: {r}"));
        }
    }
    let bare = api.call(Call { method: "GET", url: mint_url(n.own), cookie: Some(session.clone()), ..Call::default() })?;
    if bare.status != 403 {
        refused.push(format!("no Fetch Metadata: {bare}"));
    }
    s.ok(
        "the mint answers only a frame of the platform's own page: a top-level visit, a fetch, an object, a frame of another site's page or of a fragment's (one site with the rest), and a request with no Fetch Metadata are refused (403), signed in or not",
        refused.is_empty(),
        format!("{refused:?}"),
    );

    // ---- its token: once, for its fragment, in a frame
    let r = mint(n.own, "iframe", "same-origin")?;
    let to = r.header("location");
    s.ok(
        "a frame of the platform's own page, signed in, is sent to its fragment's __signin with a token, cached nowhere, its referrer dropped",
        r.status == 302 && to.starts_with(&api.site_url(n.own, "__signin?token=")) && r.header("cache-control") == "no-store" && r.header("referrer-policy") == "no-referrer",
        format!("{r} → {to}"),
    );
    let top = as_browser(api, "GET", to.clone(), "document", "cross-site", "")?;
    let after = as_browser(api, "GET", to, "iframe", "cross-site", "")?;
    s.ok(
        "a top-level navigation with it is refused (401) and spends it: a frame cannot redeem it after",
        top.status == 401 && top.cookies().is_empty() && after.status == 401 && after.cookies().is_empty(),
        format!("{top} / {after}"),
    );
    let to = mint(n.own, "iframe", "same-origin")?.header("location");
    let elsewhere = as_browser(api, "GET", api.site_url(n.shared, &format!("__signin?token={}", token_of(&to))), "iframe", "cross-site", "")?;
    let redeemed = as_browser(api, "GET", to.clone(), "iframe", "cross-site", "")?;
    let line = cookie_line(&redeemed, "fragment_frame");
    s.ok(
        "another fragment refuses it (401) and leaves it unspent; its own fragment's frame redeems it into a partitioned frame cookie, and goes straight on to its page, as it was asked (no mark in its URL)",
        elsewhere.status == 401
            && redeemed.status == 302
            // the page it was asked for (`return=/x`), as it was asked
            && redeemed.header("location") == api.site_url(n.own, "x")
            && ["HttpOnly", "Secure", "SameSite=None", "Partitioned"].iter().all(|a| line.contains(a))
            && cookie_line(&redeemed, "fragment_site").is_empty()
            // what the redemption waited on (Server-Timing): the registry's
            && crate::api::timing_parts(&redeemed.header("server-timing")).iter().any(|p| p == "redeem"),
        format!("{elsewhere} / {redeemed} → {} {line:?}", redeemed.header("location")),
    );
    let again = as_browser(api, "GET", to, "iframe", "cross-site", "")?;
    s.ok("and it works once (401 again)", again.status == 401 && again.cookies().is_empty(), &again);
    // ---- one hop, or the check hop: the fragment's own visibility, asked
    // as its token is redeemed, decides; nothing in a URL does
    let minted_by = |name: &str, who: &str, extra: &str| -> Result<String> {
        Ok(as_browser(api, "GET", format!("{}{extra}", mint_url(name)), "iframe", "same-origin", &format!("fragment_session={who}"))?.header("location"))
    };
    let redeem = |to: String| as_browser(api, "GET", to, "iframe", "cross-site", "");
    let hop = |name: &str| api.site_url(name, "__signin?check=frame&return=%2Fx");
    let mut timings = vec![];
    // a hand-edited mint and redemption: the old hint, asked for on a members-only app
    let edited = minted_by(n.own, owner_session, "&check=frame")?;
    let straight = redeem(format!("{edited}&check=frame"))?;
    timings.push(format!("members-only: {}", straight.header("server-timing")));
    s.ok(
        "a hand-edited URL changes nothing: a mint asked with check=frame carries no mark, and a members-only app's redemption with one goes straight on to its page",
        !edited.contains("check") && straight.status == 302 && straight.header("location") == api.site_url(n.own, "x") && !cookie_line(&straight, "fragment_frame").is_empty(),
        format!("{edited} / {straight} → {}", straight.header("location")),
    );
    // a public app (its owner's frame): the check hop, with nothing asked
    let public = redeem(minted_by(n.open, stranger_session, "")?)?;
    timings.push(format!("public: {}", public.header("server-timing")));
    s.ok(
        "a public app's redemption sets the frame cookie and goes through the check hop before its page, its URL asking nothing",
        public.status == 302 && public.header("location") == hop(n.open) && !cookie_line(&public, "fragment_frame").is_empty(),
        format!("{public} → {}", public.header("location")),
    );
    // a chat shared with someone else: members-only, one hop for its member too
    let chat = redeem(minted_by(n.chat, guest_session, "")?)?;
    timings.push(format!("shared chat: {}", chat.header("server-timing")));
    s.ok(
        "a members-only chat shared with someone: their frame's redemption goes straight on to its page, one hop, no mark in its URL",
        chat.status == 302 && chat.header("location") == api.site_url(n.chat, "x"),
        format!("{chat} → {}", chat.header("location")),
    );
    // a blessed chat's root (`/`): direct-served in the same round trip with its frame cookie and bootstrap
    let root_mint = as_browser(api, "GET", format!("{platform}/auth/frame?name={}&return=%2F", n.chat), "iframe", "same-origin", &format!("fragment_session={guest_session}"))?.header("location");
    let direct = redeem(root_mint)?;
    s.ok(
        "a blessed chat's framed root redemption serves the bootstrapped page in the same round trip with its frame cookie, no-store, frame-ancestors, and replaceState",
        direct.status == 200
            && direct.header("content-type").starts_with("text/html")
            && direct.header("cache-control") == "no-store"
            && direct.header("content-security-policy") == format!("frame-ancestors 'self' {platform}")
            && !cookie_line(&direct, "fragment_frame").is_empty()
            && direct.text.contains("chat-bootstrap")
            && direct.text.contains("history.replaceState"),
        format!("{direct} csp={:?} cc={:?}", direct.header("content-security-policy"), direct.header("cache-control")),
    );
    // its fragment's visibility not read: the check hop, never one on doubt
    let r = super::ledger::lever(api, n.own, "fail-signin-visibility", json!({ "times": 1 }))?;
    anyhow::ensure!(r.status == 200, "the fail-signin-visibility lever: {r}");
    let unread = redeem(minted_by(n.own, owner_session, "")?)?;
    let read = redeem(minted_by(n.own, owner_session, "")?)?;
    s.ok(
        "a members-only app whose visibility was not read (a test lever) takes the check hop; read again, one hop",
        unread.status == 302 && unread.header("location") == hop(n.own) && read.status == 302 && read.header("location") == api.site_url(n.own, "x"),
        format!("{unread} → {} / {read} → {}", unread.header("location"), read.header("location")),
    );
    println!("      (redemption Server-Timing: {})", timings.join("; "));

    // ---- the frame's cookie
    let value = line.split(';').next().unwrap_or("").to_string();
    // where it lands: with its cookie, the page; without one (a browser
    // that keeps no cookie in a frame), refused as signed out, and that
    // page tells the platform's page around it (`why: "refused"`, its
    // origin alone), whose frame came through the mint (shell.js); the old
    // check's hop still answers
    let landing = api.site_url(n.own, "");
    let landed = as_browser(api, "GET", landing.clone(), "iframe", "cross-site", &value)?;
    // a page's navigation, as a browser asks for one (`Accept: text/html`)
    let navigated = |dest: &str| {
        let extra = vec![("sec-fetch-dest", dest.to_string()), ("sec-fetch-site", "cross-site".to_string()), ("sec-fetch-mode", "navigate".to_string()), ("accept", "text/html".to_string())];
        api.call(Call { method: "GET", url: landing.clone(), cookie: Some(String::new()), extra, ..Call::default() })
    };
    let (dropped, top_dropped) = (navigated("iframe")?, navigated("document")?);
    let checked = as_browser(api, "GET", api.site_url(n.own, "__signin?check=frame&return=/"), "iframe", "cross-site", &value)?;
    let told = |r: &Reply| r.text.contains(&format!("fragment: \"signin-blocked\", name: {:?}, why: \"refused\"", n.own)) && r.text.contains(&format!("{:?})", api.base));
    s.ok(
        "where it lands, the page shows with its cookie; without one it is refused as signed out (401), and says so to the platform's page alone (why: refused); a top-level page says nothing; the old check's hop still goes on",
        landed.status == 200
            && landed.text.contains("inside own")
            && dropped.status == 401
            && told(&dropped)
            && !dropped.text.contains("inside own")
            && !top_dropped.text.contains("signin-blocked")
            && checked.status == 302
            && checked.header("location") == api.site_url(n.own, ""),
        format!("{landed} / {dropped} / {top_dropped} / {checked}"),
    );
    let framed = as_browser(api, "GET", api.site_url(n.own, ""), "iframe", "cross-site", &value)?;
    let top = as_browser(api, "GET", api.site_url(n.own, ""), "document", "cross-site", &value)?;
    let fetched = as_browser(api, "GET", api.site_url(n.own, ""), "empty", "same-site", &value)?;
    s.ok(
        "its cookie signs the fragment's frames in, shown in the platform's page and the fragment's own frames there alone (frame-ancestors names its exact origin and 'self'); it opens no top-level page, nor counts on another page's fetch (401)",
        framed.status == 200
            && framed.text.contains("inside own")
            && framed.header("content-security-policy") == format!("frame-ancestors 'self' {platform}")
            && top.status == 401
            && fetched.status == 401,
        format!("{framed} {:?} / {top} / {fetched}", framed.header("content-security-policy")),
    );

    // ---- signed out, or not known: a note in the frame, nothing minted
    let consent = mint(n.theirs, "iframe", "same-origin")?;
    let out = as_browser(api, "GET", mint_url(n.open), "iframe", "same-origin", "")?;
    let note = |r: &Reply, why: &str| {
        r.status == 200
            && r.header("content-security-policy").ends_with("frame-ancestors 'self'")
            && r.header("x-frame-options") == "SAMEORIGIN"
            && r.text.contains(&format!("why: \"{why}\""))
            && r.text.contains(&format!("{platform:?})"))
            && !r.text.contains("__signin?token=")
    };
    s.ok(
        "a stranger's members-only fragment mints nothing for the owner's frame, nor does any fragment for someone signed out: a note only the platform's page may frame, which tells that page why, and no other",
        note(&consent, "consent") && note(&out, "signed-out"),
        format!("{consent} / {out}"),
    );
    let public = as_browser(api, "GET", api.site_url(n.open, ""), "iframe", "cross-site", "")?;
    s.ok(
        "a public fragment answers a frame with no session as it answers a stranger, shown in its own pages and the platform's",
        public.status == 200 && public.text.contains("inside open") && public.header("content-security-policy") == format!("frame-ancestors 'self' {platform}"),
        format!("{public} {:?}", public.header("content-security-policy")),
    );
    // ---- with no Fetch Metadata (a browser from before 2023, a scan)
    let bare = |path: &str| api.call(Call { method: "GET", url: api.site_url(n.open, path), cookie: Some(String::new()), ..Call::default() });
    let (embedded, refused) = (bare("")?, bare("__signin?token=0")?);
    s.ok(
        "with no Fetch Metadata, a published fragment's own page names no frame-ancestors, so a publisher's page may still embed it, while the platform's own answer on its host (a refused redemption) may be framed by its own pages and the platform's alone",
        embedded.status == 200
            && embedded.text.contains("inside open")
            && !embedded.header("content-security-policy").contains("frame-ancestors")
            && refused.status >= 400
            && refused.header("content-security-policy") == format!("frame-ancestors 'self' {platform}"),
        format!("{embedded} {:?} / {refused} {:?}", embedded.header("content-security-policy"), refused.header("content-security-policy")),
    );
    let (files, preview) = (bare("__files")?, bare("__preview.svg")?);
    let policies = |r: &Reply| r.headers.get_all("content-security-policy").iter().map(|v| v.to_str().unwrap_or("?").to_string()).collect::<Vec<_>>();
    s.ok(
        "with no Fetch Metadata, the platform's own answers on a fragment's host (its files view, its preview image) may be framed by its own pages and the platform's alone, each in the one policy it sends",
        files.status == 200
            && policies(&files) == [format!("frame-ancestors 'self' {platform}")]
            && preview.status == 200
            && policies(&preview) == [format!("sandbox; frame-ancestors 'self' {platform}")],
        format!("{files} {:?} / {preview} {:?}", policies(&files), policies(&preview)),
    );
    Ok(())
}

/// A Chrome of a lane's own that blocks third-party cookies (Chrome's own
/// switch and setting), as Safari blocks them, and keeps frames in the
/// page's process, so a lane reads them where they are (`None`: no Chrome
/// is installed).
pub(super) fn safari_like(s: &Suite) -> Result<Option<Browser>> {
    let args = ["--test-third-party-cookie-phaseout", "--disable-site-isolation-trials"];
    let blocking = json!({ "profile": { "cookie_controls_mode": 1, "block_third_party_cookies": true } });
    Browser::launch_with(&s.scratch, &args, Some(&blocking))
}

/// The shell's page at `/settings`, loaded (`ready`: `SIGNED_IN` or `SIGNED_OUT`),
/// listening to its frames.
pub(super) fn platform_page(chrome: &mut Browser, api: &Api, ready: &str) -> Result<Page> {
    let page = chrome.open(&format!("{}/settings", api.base))?;
    let loaded = chrome.until(&page, &format!("document.readyState === 'complete' && ({ready})"), Duration::from_secs(20));
    anyhow::ensure!(loaded, "the shell did not open ({ready}): {}", chrome.eval(&page, "document.body.innerText.slice(0, 300)")?);
    chrome.eval(&page, LISTEN)?;
    Ok(page)
}

/// A computer's ports in a frame of the platform's page (decisions 11 and
/// 41: the shell's tab onto its screen), from the computers section, which
/// has one awake: every answer on its origin may be framed by the
/// platform's page alone; a ticket redeemed in a frame signs that frame in
/// with a partitioned cookie of its own, which opens no top-level page;
/// the top-level cookie counts on no other page's frame, fetch, or socket
/// (every fragment's page is one site with the computer's origin); and in
/// a Chrome that blocks third-party cookies, the owner's platform page
/// shows the screen through a ticket while a fragment's page shows nothing.
/// `site` is the top-level cookie the section's own ticket set.
pub(super) fn computer_ports(s: &mut Suite, api: &Api, owner: &fragment_nip98::Keys, id: &str, origin: &str, site: &str) -> Result<()> {
    let wait = Duration::from_secs(20);
    let platform = api.base.clone();
    let ancestors = format!("frame-ancestors {platform}");
    let at = |path: &str| format!("{origin}{path}");
    let ticket = || -> Result<String> {
        let r = api.signed(owner, "POST", &format!("/api/computers/{id}/ports/6080/ticket"), Some(&json!({})))?;
        anyhow::ensure!(r.status == 200, "a ticket: {r}");
        Ok(r.body["url"].as_str().unwrap_or("").to_string())
    };
    let plain = |url: String, cookie: Option<&str>| api.call(Call { method: "GET", url, cookie: cookie.map(str::to_string), ..Call::default() });
    let answers = [plain(at("/p/6080/"), Some(site))?, plain(at("/p/6080/"), None)?, plain(at("/elsewhere"), None)?, plain(ticket()?, None)?];
    s.ok(
        "every answer on its origin (its screen, a refusal, a ticket's redirect) may be framed by the platform's page alone",
        answers.iter().all(|r| r.header("content-security-policy") == ancestors) && answers[0].status == 200 && answers[3].status == 303,
        answers.iter().map(|r| format!("{} {:?}", r.status, r.header("content-security-policy"))).collect::<Vec<_>>().join(" / "),
    );
    let framed = as_browser(api, "GET", ticket()?, "iframe", "cross-site", "")?;
    let line = cookie_line(&framed, "fragment_computer_frame");
    s.ok(
        "a ticket redeemed in a frame (the platform's tab) signs that frame in with a partitioned cookie of its own, never the top-level one",
        framed.status == 303
            && framed.header("location") == "/p/6080/"
            && ["HttpOnly", "Secure", "SameSite=None", "Partitioned"].iter().all(|a| line.contains(a))
            && cookie_line(&framed, "fragment_computer").is_empty(),
        format!("{framed} {line:?}"),
    );
    let frame_cookie = line.split(';').next().unwrap_or("").to_string();
    let screen = |dest: &str, from: &str, cookie: &str| as_browser(api, "GET", at("/p/6080/"), dest, from, cookie);
    let (in_frame, at_top, bare) = (screen("iframe", "cross-site", &frame_cookie)?, screen("document", "cross-site", &frame_cookie)?, screen("iframe", "cross-site", "")?);
    s.ok(
        "its frame cookie opens the screen in a frame, which only the platform's page may show; it opens no top-level page, and a frame without it is no one's (401)",
        in_frame.status == 200 && in_frame.header("content-security-policy") == ancestors && at_top.status == 401 && bare.status == 401,
        format!("{in_frame} / {at_top} / {bare}"),
    );
    let fragments_page = api.site_origin(&api.qualified(owner, "page")?);
    let (framed, fetched, own) = (
        screen("iframe", "same-site", site)?,
        as_browser(api, "GET", at("/p/6080/version.txt"), "empty", "same-site", site)?,
        as_browser(api, "GET", at("/p/6080/version.txt"), "empty", "same-origin", site)?,
    );
    let socket = match crate::api::Socket::connect(api, &at("/p/6080/websockify"), None, Some(site), Some(&fragments_page)) {
        Ok(_) => "opened".to_string(),
        Err(e) => format!("{e:#}"),
    };
    s.ok(
        "its top-level cookie counts only on its own page's requests and a visit of its own: a fragment's page, one site with it, framing or fetching the screen with it is a stranger (401), and its socket is refused (403)",
        framed.status == 401 && fetched.status == 401 && own.status == 200 && socket.contains("403"),
        format!("{framed} / {fetched} / {own} / {socket}"),
    );

    // ---- in a browser, as the owner
    let Some(mut chrome) = safari_like(s)? else {
        s.ok("Chrome is installed for the computer's frames (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let session = api.sign_in(&Api::email_of(owner))?;
    chrome.set_cookie(&format!("{platform}/"), "fragment_session", &session)?;
    let shell = platform_page(&mut chrome, api, SIGNED_IN)?;
    frame(&mut chrome, &shell, &ticket()?)?;
    let computer = origin.split("//").nth(1).unwrap_or("").to_string();
    let shown = frame_says(s, &mut chrome, &shell, &computer, "This computer has no screen", wait);
    s.ok("the owner's platform page shows the computer's screen in a frame, through a ticket, with third-party cookies blocked", shown, chrome.eval(&shell, "document.body.innerText.slice(0, 200)").unwrap_or_default());
    let label = s.name("fscreen");
    let page = made(api, owner, &label, "blank", json!([{ "path": "site/index.html", "text": "<p>a fragment's page</p>" }]), "public")?;
    let host_page = chrome.open(&api.site_url(&page, ""))?;
    anyhow::ensure!(chrome.until(&host_page, "(document.body?.innerText ?? '').includes(\"a fragment's page\")", wait), "the fragment's page did not open");
    frame(&mut chrome, &host_page, &ticket()?)?;
    let seen = s.eventually(Duration::from_secs(5), || chrome.eval_in_frame(&host_page, &computer, "(document.body?.innerText ?? '').includes('no screen')").ok() == Some(json!(true)));
    s.ok("a fragment's page that frames the screen, even through a ticket, shows nothing", !seen, "");
    Ok(())
}

/// Both entry points start on the platform's origin inside the shell.
/// A notice that refuses same-origin framing cannot refresh or recover.
fn updating_platform_frames(s: &mut Suite, api: &Api, chrome: &mut Browser, shell: &Page, name: &str, owner_id: &str) -> Result<()> {
    if api.signs_in_by_levers() {
        return Ok(()); // the registry skew hook is local only
    }
    let wait = Duration::from_secs(20);
    chrome.eval(shell, "(window.__updatingShellStays = true, true)")?;
    for (path, skew_path, recovered) in [
        (format!("/auth/frame?name={name}&return=/"), "/redeem/mint", format!("document.body?.innerText.includes('me:{owner_id}')")),
        (format!("/share/{name}"), "/session", "!!document.querySelector('button[data-done]')".to_string()),
    ] {
        let skew = |times: u64| -> Result<()> {
            let r = api.unsigned("POST", "/api/test/registry", Some(&json!({ "skewFor": { "path": skew_path, "times": times } })))?;
            anyhow::ensure!(r.status == 200, "setting release skew: {r}");
            Ok(())
        };
        skew(100)?;
        let src = format!("{}{path}", api.base);
        chrome.eval(shell, &format!("(() => {{ const f = document.createElement('iframe'); f.id = 'updating-frame'; f.src = {src:?}; document.body.append(f); return true; }})()"))?;
        let shown = chrome.until(shell, "(() => { const d = document.getElementById('updating-frame')?.contentDocument; return d?.body?.innerText.trim() === 'Updating — back in a moment' && d.defaultView.getComputedStyle(d.body).display === 'flex'; })()", wait);
        skew(0)?;
        let target = if skew_path == "/redeem/mint" { name } else { "/share/" };
        let back = s.eventually(wait, || chrome.eval_in_frame(shell, target, &recovered).ok() == Some(json!(true)));
        let stayed = chrome.eval(shell, "window.__updatingShellStays === true")?;
        s.ok(&format!("{path} initially refused during a deploy shows a styled notice in the shell's frame, then refreshes and recovers"),
            shown && back && stayed == true, json!({ "shown": shown, "recovered": back, "shellStayed": stayed }));
        chrome.eval(shell, "(document.getElementById('updating-frame').remove(), true)")?;
    }
    Ok(())
}

/// A browser that keeps no cookie from a frame's sign-in (Safari from
/// 18.5 to 26.1 keeps none from a cross-site frame, partitioned or not):
/// in a browser of its own, the shell's own window of the owner's app,
/// the frame cookie its redemption set dropped as it reaches `landing`
/// (`*` at its end: any query after), `then` done once the shell has
/// listed the app, before it is opened. Valid: a members-only app's page
/// refuses it as signed out, and an app made public under the shell's
/// list (which said members-only) goes through the check hop, which finds
/// no cookie (its page would admit anyone); either says so to the shell,
/// which says this browser keeps a window's own sign-in from it, in the
/// frame's place, and signs it in no more (no loop: no mint after).
fn dropped_cookie(s: &mut Suite, api: &Api, own: &str, session: &str, landing: &str, then: &dyn Fn() -> Result<()>) -> Result<()> {
    let wait = Duration::from_secs(20);
    // a browser of its own, as the lane's blocks third-party cookies: no
    // frame cookie of the owner's from before
    let Some(mut fresh) = safari_like(s)? else {
        s.ok("Chrome is installed for the frames lane (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let chrome = &mut fresh;
    chrome.set_cookie(&format!("{}/", api.base), "fragment_session", session)?;
    let shell = chrome.open(&format!("{}/", api.base))?;
    chrome.eval(&shell, LISTEN)?;
    // its page, where the sign-in lands, held: the redemption has set its
    // frame cookie by then, which is dropped there, as such a browser drops it
    chrome.block(&shell, &[])?;
    chrome.hold(&shell, &[landing])?;
    let icon = format!("document.querySelector({})", serde_json::to_string(&format!("#apps [data-key=\"app:{own}\"]"))?);
    let up = chrome.until(&shell, &format!("!document.getElementById('layout').hidden && !!{icon}"), wait);
    then()?;
    chrome.eval(&shell, &format!("({icon}?.click(), true)"))?;
    let prefix = landing.trim_end_matches('*');
    let landed = s.eventually(wait, || chrome.held(&shell).is_ok_and(|h| h.iter().any(|u| u.starts_with(prefix))));
    let site = api.site_url(own, "");
    let host = site.split("//").nth(1).and_then(|h| h.split(':').next()).unwrap_or("").to_string();
    let set = chrome.cookies()?.into_iter().find(|c| c["name"] == "fragment_frame" && c["domain"] == host.as_str());
    if let Some(cookie) = &set {
        chrome.delete_cookie(&shell, cookie)?;
    }
    let dropped = chrome.cookies()?.iter().all(|c| !(c["name"] == "fragment_frame" && c["domain"] == host.as_str()));
    chrome.release(&shell, false)?;
    let note = "[...document.querySelectorAll('.frame-note')].some((n) => n.innerText.includes(\"can't sign in here\"))";
    let told = chrome.until(&shell, note, wait);
    let blocked = chrome.eval(&shell, &format!("document.querySelector({})?.dataset.blocked ?? null", serde_json::to_string(&format!("iframe[data-fragment=\"{own}\"]"))?))?;
    // signed in no more: no other sign-in of the app's frame asked for
    chrome.hold(&shell, &[&format!("*/auth/frame?name={own}*")])?;
    let more = chrome.held(&shell)?;
    let _ = chrome.screenshot(&shell, &s.scratch.join("frames-dropped-cookie.png"));
    // what it saw, if it says nothing: the frame's page, and what the shell heard
    let shown = chrome.eval_in_frame(&shell, own, "({ href: location.href, text: document.body?.innerText?.slice(0, 200) })").unwrap_or_default();
    let heard = chrome.eval(&shell, "JSON.stringify(heard)").unwrap_or_default();
    s.ok(
        &format!("a browser that keeps no cookie from the frame's sign-in ({}): the shell says this browser keeps a window's own sign-in from it, in its place, signing it in no more", if landing.ends_with('*') { "an app made public under the shell's list: its check hop finds none" } else { "members' only: its page refuses it" }),
        up && landed && set.is_some() && dropped && told && blocked == "cookies" && more.is_empty(),
        json!({ "up": up, "landed": landed, "set": set.is_some(), "dropped": dropped, "told": told, "blocked": blocked, "more": more, "shown": shown, "heard": heard }),
    );
    chrome.release(&shell, false)?;
    chrome.close(shell)?;
    Ok(())
}

/// Direct-served blessed chat whose frame cookie is dropped before its live
/// socket and scripts load: the inline `<head>` close check detects 401 on
/// `__members` and hands off to `__signin?check=frame`, showing the shell's
/// blocked-cookies notice even though `__fragment.js` also failed with 401.
fn dropped_chat_cookie(s: &mut Suite, api: &Api, chat: &str, session: &str) -> Result<()> {
    let wait = Duration::from_secs(20);
    let Some(mut fresh) = safari_like(s)? else {
        s.ok("Chrome is installed for the frames lane (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let chrome = &mut fresh;
    chrome.set_cookie(&format!("{}/", api.base), "fragment_session", session)?;
    let shell = chrome.open(&format!("{}/settings", api.base))?;
    let row = format!("document.querySelector({})", serde_json::to_string(&format!("#chats [data-key=\"chat:{chat}\"] .chat-open"))?);
    let up = chrome.until(&shell, &format!("!document.getElementById('layout').hidden && !!{row}"), wait);
    // Hold both the chat's early WebSocket (before it dials) and __fragment.js
    // so we can delete the frame cookie set by DirectServe before either
    // reaches the server — matching a browser that discarded Set-Cookie.
    chrome.before(
        &shell,
        r#"(() => {
            if (window === window.top) return;
            const Real = window.WebSocket;
            let held = false;
            window.WebSocket = function(url, protocols) {
                if (!held && String(url).includes("__live")) {
                    held = true;
                    const proxy = new EventTarget();
                    proxy.readyState = 0;
                    proxy.close = () => { proxy.readyState = 3; };
                    let real = null;
                    document.addEventListener("e2e-release-live", () => {
                        real = protocols !== undefined ? new Real(url, protocols) : new Real(url);
                        real.addEventListener("message", (e) => proxy.dispatchEvent(new MessageEvent("message", { data: e.data })));
                        real.addEventListener("close", (e) => { proxy.readyState = 3; proxy.dispatchEvent(new CloseEvent("close", { code: e.code, reason: e.reason, wasClean: e.wasClean })); });
                    }, { once: true });
                    return proxy;
                }
                return protocols !== undefined ? new Real(url, protocols) : new Real(url);
            };
            Object.assign(window.WebSocket, { CONNECTING: 0, OPEN: 1, CLOSING: 2, CLOSED: 3 });
        })();"#,
    )?;
    let lib_pat = api.site_url(chat, "__fragment.js*");
    chrome.hold(&shell, &[&lib_pat])?;
    chrome.eval(&shell, &format!("({row}?.click(), true)"))?;
    let site = api.site_url(chat, "");
    let host = site.split("//").nth(1).and_then(|h| h.split(':').next()).unwrap_or("").to_string();
    let held = s.eventually(wait, || chrome.held(&shell).is_ok_and(|h| !h.is_empty()));
    let set = chrome.cookies()?.into_iter().find(|c| c["name"] == "fragment_frame" && c["domain"] == host.as_str());
    if let Some(cookie) = &set {
        chrome.delete_cookie(&shell, cookie)?;
    }
    let dropped = chrome.cookies()?.iter().all(|c| !(c["name"] == "fragment_frame" && c["domain"] == host.as_str()));
    let _ = chrome.eval_in_frame(&shell, chat, "(document.dispatchEvent(new CustomEvent('e2e-release-live')), true)");
    chrome.release(&shell, false)?;
    let note = "[...document.querySelectorAll('.frame-note')].some((n) => n.innerText.includes(\"can't sign in here\"))";
    let told = chrome.until(&shell, note, wait);
    let blocked = chrome.eval(&shell, &format!("document.querySelector({})?.dataset.blocked ?? null", serde_json::to_string(&format!("iframe[data-fragment=\"{chat}\"]"))?))?;
    s.ok(
        "a browser that drops the frame cookie on a direct-served blessed chat still triggers the shell's blocked-cookies notice",
        up && held && set.is_some() && dropped && told && blocked == "cookies",
        json!({ "up": up, "held": held, "set": set.is_some(), "dropped": dropped, "told": told, "blocked": blocked }),
    );
    chrome.close(shell)?;
    Ok(())
}

/// A warm chat opened directly after its frame cookie expired or was cleared
/// falls back once through `/auth/frame` and opens signed in (never throwing
/// or staying blocked). It is warmed at its own address (`?chat=`, as an
/// alert opens it): the owner has no agent of their own, so `/` with
/// nothing asked is their first agent's making (FIN-1287); reloaded, and
/// back from another account, the page opens the chat it was on, never
/// the first run in its place.
fn warm_chat_fallback(s: &mut Suite, api: &Api, chat: &str, session: &str, other_session: &str) -> Result<()> {
    let wait = Duration::from_secs(20);
    let Some(mut fresh) = safari_like(s)? else {
        s.ok("Chrome is installed for the frames lane (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let chrome = &mut fresh;
    chrome.set_cookie(&format!("{}/", api.base), "fragment_session", session)?;
    let shell = chrome.open(&format!("{}/?chat={chat}", api.base))?;
    let ready = s.eventually(wait, || {
        chrome.eval_in_frame(&shell, chat, "document.getElementById('say')?.dataset.ready === '1'").ok() == Some(json!(true))
    });
    let warmed = chrome.until(
        &shell,
        &format!("localStorage.getItem('shell.framed.v1')?.includes({})", serde_json::to_string(chat)?),
        wait,
    );
    let site = api.site_url(chat, "");
    let host = site.split("//").nth(1).and_then(|h| h.split(':').next()).unwrap_or("").to_string();
    let cookie = chrome.cookies()?.into_iter().find(|c| c["name"] == "fragment_frame" && c["domain"] == host.as_str());
    if let Some(c) = &cookie {
        chrome.delete_cookie(&shell, c)?;
    }
    let cleared = chrome.cookies()?.iter().all(|c| !(c["name"] == "fragment_frame" && c["domain"] == host.as_str()));
    let reloaded = chrome.open(&format!("{}/", api.base))?;
    let recovered = s.eventually(wait, || {
        chrome.eval_in_frame(&reloaded, chat, "document.getElementById('say')?.dataset.ready === '1'").ok() == Some(json!(true))
    });
    let no_note = chrome.eval(&reloaded, "document.querySelectorAll('.frame-note').length === 0")?;
    let reissued = chrome.cookies()?.iter().any(|c| c["name"] == "fragment_frame" && c["domain"] == host.as_str());
    s.ok(
        "a warm chat whose frame cookie was cleared falls back once through /auth/frame and opens signed in",
        ready && warmed && cookie.is_some() && cleared && recovered && no_note == json!(true) && reissued,
        json!({ "ready": ready, "warmed": warmed, "cookie": cookie.is_some(), "cleared": cleared, "recovered": recovered, "noNote": no_note, "reissued": reissued }),
    );
    // Switching accounts in the same browser clears the prior account's warm
    // hints so a shared chat's cookie jar is never reused across accounts.
    chrome.set_cookie(&format!("{}/", api.base), "fragment_session", other_session)?;
    let switched = chrome.open(&format!("{}/", api.base))?;
    let cleared_on_switch = chrome.until(
        &switched,
        &format!("(() => {{ const v = localStorage.getItem('shell.framed.v1'); return !v || !v.includes({}); }})()", serde_json::to_string(chat)?),
        wait,
    );
    chrome.set_cookie(&format!("{}/", api.base), "fragment_session", session)?;
    let back = chrome.open(&format!("{}/", api.base))?;
    let back_ready = s.eventually(wait, || {
        chrome.eval_in_frame(&back, chat, "document.getElementById('say')?.dataset.ready === '1'").ok() == Some(json!(true))
    });
    s.ok(
        "switching accounts in the same browser clears warm-frame hints and reopens the owner's chat signed in",
        cleared_on_switch && back_ready,
        json!({ "clearedOnSwitch": cleared_on_switch, "backReady": back_ready }),
    );
    chrome.close(back)?;
    chrome.close(switched)?;
    chrome.close(reloaded)?;
    chrome.close(shell)?;
    Ok(())
}

type Who<'a> = (&'a str, &'a str, &'a str);

/// `owner` and `guest`: each one's identity, platform session and email.
fn in_chrome(s: &mut Suite, api: &Api, n: &Names<'_>, (owner_id, owner_session, owner_email): Who<'_>, (guest_id, guest_session, guest_email): Who<'_>, flip: &dyn Fn() -> Result<()>) -> Result<()> {
    let wait = Duration::from_secs(20);
    let platform = api.base.clone();
    let Some(mut chrome) = safari_like(s)? else {
        s.ok("Chrome is installed for the frames lane (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let mint = |name: &str| format!("{platform}/auth/frame?name={name}&return=/");
    let heard = |chrome: &mut Browser, page: &Page, name: &str, why: &str| {
        let expr = format!("heard.some((m) => m.origin === {platform:?} && m.data.fragment === 'signin-blocked' && m.data.name === {name:?} && m.data.why === {why:?})");
        chrome.until(page, &expr, wait)
    };
    let host = |name: &str| name.to_string();

    // ---- the owner's page frames their own members-only fragment
    chrome.set_cookie(&format!("{platform}/"), "fragment_session", owner_session)?;
    let shell = platform_page(&mut chrome, api, SIGNED_IN)?;
    updating_platform_frames(s, api, &mut chrome, &shell, n.own, owner_id)?;
    frame(&mut chrome, &shell, &mint(n.own))?;
    let me = frame_says(s, &mut chrome, &shell, &host(n.own), &format!("me:{owner_id}"), wait);
    let op = me && frame_says(s, &mut chrome, &shell, &host(n.own), &format!("op:{owner_id}"), wait);
    let text = chrome.eval_in_frame(&shell, &host(n.own), "document.body.innerText").unwrap_or_default();
    s.ok("the platform's page frames the owner's members-only fragment signed in through its mint: its page's me() is the owner, and so is whom its operation call acts as", me && op, &text);
    let email = frame_says(s, &mut chrome, &shell, &host(n.own), &format!("me:{owner_id} email:{owner_email}"), wait);
    let plain = frame_says(s, &mut chrome, &shell, &host(n.own), "plain-email:none", wait);
    s.ok("and its me({ email: true }) carries the owner's email, as `__people` gives it to a member (decision 48); a plain me() answers with the hello alone", email && plain, &text);
    let top_site = reqwest::Url::parse(&platform).ok().and_then(|u| u.host_str().map(|h| format!("http://{h}"))).unwrap_or_default();
    let partitioned = |chrome: &mut Browser, name: &str| {
        let own_host = api.site_url(name, "").split("//").nth(1).and_then(|h| h.split(':').next()).unwrap_or("").to_string();
        chrome.cookies().ok().into_iter().flatten().find(|c| c["name"] == "fragment_frame" && c["domain"] == own_host.as_str())
    };
    let kept = partitioned(&mut chrome, n.own);
    let under_platform = kept.as_ref().is_some_and(|c| c["partitionKey"]["topLevelSite"] == top_site.as_str());
    s.ok(
        "its session is the frame's own cookie, partitioned under the platform's page; the fragment's top-level cookie is never set",
        under_platform && cookie_of(&mut chrome, api, n.own, "fragment_site").is_none(),
        json!({ "frame": kept }),
    );
    let access = chrome.eval_in_frame(&shell, &host(n.own), "document.hasStorageAccess()").unwrap_or_default();
    s.ok("(this Chrome blocks third-party cookies, as Safari does: the frame has no storage access of its own)", access == json!(false), &access);

    // ---- its page there frames a page of its own (a chat's PDF in a frame
    // of the chat's page: Paul, 2026-10-23, whose PDF showed the browser's
    // refused frame)
    let nest = |src: &str| format!("(() => {{ const f = document.createElement('iframe'); f.src = {src:?}; document.body.append(f); return true; }})()");
    let inner = |mark: &str| format!("(() => {{ const f = document.querySelector('iframe[src$=\"?{mark}\"]'); if (!f) return 'none'; const d = f.contentDocument; return d ? d.body?.innerText ?? '' : 'refused'; }})()");
    chrome.eval_in_frame(&shell, &host(n.own), &nest(&api.site_url(n.own, "?nested")))?;
    let mine = format!("me:{owner_id}");
    let shown = s.eventually(wait, || chrome.eval_in_frame(&shell, &host(n.own), &inner("nested")).ok().and_then(|v| v.as_str().map(|t| t.contains(&mine))).unwrap_or(false));
    s.ok(
        "its page there frames a page of its own, shown signed in as the owner (a frame session's answer names 'self' beside the platform)",
        shown,
        chrome.eval_in_frame(&shell, &host(n.own), &inner("nested")).unwrap_or_default(),
    );

    // members-only: one hop, the page refuses; made public under the shell's list: the check hop's note
    dropped_cookie(s, api, n.own, owner_session, &api.site_url(n.own, ""), &|| Ok(()))?;
    dropped_cookie(s, api, n.flipped, owner_session, &format!("{}*", api.site_url(n.flipped, "__signin?check=frame")), flip)?;
    // direct-served blessed chat whose frame cookie is dropped before subresources/live:
    // inline live-close check detects 401 and hands off to __signin?check=frame -> blocked notice
    dropped_chat_cookie(s, api, n.chat, owner_session)?;
    // warm chat direct open whose frame cookie is later cleared: falls back once to /auth/frame and opens
    warm_chat_fallback(s, api, n.chat, owner_session, guest_session)?;

    // ---- a stranger's members-only fragment: a tab must ask first
    frame(&mut chrome, &shell, &mint(n.theirs))?;
    let told = frame_says(s, &mut chrome, &shell, &format!("auth/frame?name={}", n.theirs), "in a tab", wait);
    let why = heard(&mut chrome, &shell, n.theirs, "consent");
    s.ok(
        "a stranger's members-only fragment does not sign in: the frame says a tab must ask first, and the page around it hears why, from the platform's origin",
        told && why && partitioned(&mut chrome, n.theirs).is_none(),
        chrome.eval(&shell, "JSON.stringify(heard)").unwrap_or_default(),
    );

    // ---- the fragment's page, framed there, frames the mint for another
    let nested = format!("(() => {{ const f = document.createElement('iframe'); f.src = {:?}; document.body.append(f); return true; }})()", mint(n.shared));
    chrome.eval_in_frame(&shell, &host(n.own), &nested)?;
    std::thread::sleep(Duration::from_secs(2));
    let any_partition = chrome.cookies()?.into_iter().find(|c| c["name"] == "fragment_frame" && c["domain"].as_str().is_some_and(|d| d.starts_with(&host(n.shared))));
    s.ok(
        "a fragment's page framed there that frames the mint for another of the owner's fragments signs nothing in (its frame is another site's page's, which the mint refuses: above)",
        any_partition.is_none(),
        json!(any_partition),
    );

    // ---- another of the owner's fragments, framed signed in beside it,
    // cannot show it: its frame is an ancestor of the one inside it
    // (its frame found by its origin: the refused mint above names it too)
    let beside = api.site_url(n.shared, "");
    frame(&mut chrome, &shell, &mint(n.shared))?;
    anyhow::ensure!(frame_says(s, &mut chrome, &shell, &beside, &mine, wait), "the owner's other fragment frames signed in beside it");
    chrome.eval_in_frame(&shell, &beside, &nest(&api.site_url(n.own, "?by-another")))?;
    let elsewhere = s.eventually(Duration::from_secs(5), || chrome.eval_in_frame(&shell, "?by-another", "(document.body?.innerText ?? '').includes('me:')").ok() == Some(json!(true)));
    s.ok("another of the owner's fragments, framed signed in beside it, frames it and shows nothing of it", !elsewhere, "");

    // ---- the deployment's changelog read as the shell reads it in a browser
    // with credentialless frames (Chromium's: `openPublicFragment`; any other
    // opens a tab of its own): a frame that sends none of the person's
    // cookies, so it reads as a stranger, and changes none, so a signed-in
    // frame of the same fragment stays signed in, whichever opened first
    // (FIN-1111). Frames are told apart by a mark in their URL.
    let pane = |mark: &str| format!("{platform}/auth/frame?name={}&return=%2F%3F{mark}", n.flipped);
    let plain = |mark: &str| api.site_url(n.flipped, &format!("?{mark}"));
    let changelog = |chrome: &mut Browser, mark: &str| -> Result<Value> {
        let src = api.site_url(n.flipped, &format!("?{mark}"));
        chrome.eval(&shell, &format!("(() => {{ const f = document.createElement('iframe'); f.credentialless = true; f.src = {src:?}; document.body.append(f); return true; }})()"))
    };
    let stranger = |s: &Suite, chrome: &mut Browser, mark: &str| -> (bool, String) {
        let shown = frame_says(s, chrome, &shell, mark, "me:anon:", wait) && frame_says(s, chrome, &shell, mark, "email:none", wait);
        let answered = |chrome: &mut Browser| chrome.eval_in_frame(&shell, mark, "document.getElementById('op')?.textContent ?? ''").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let op = if s.eventually(wait, || answered(chrome) != "op?") { answered(chrome) } else { String::new() };
        (shown && !op.is_empty() && !op.contains(owner_id), op)
    };
    // a signed-in frame first, then the changelog: it stays signed in
    frame(&mut chrome, &shell, &pane("pa1"))?;
    let live = frame_says(s, &mut chrome, &shell, "?pa1", &format!("me:{owner_id}"), wait);
    changelog(&mut chrome, "ca1")?;
    let (anonymous, op) = stranger(s, &mut chrome, "?ca1");
    frame(&mut chrome, &shell, &plain("pa2"))?;
    let kept = frame_says(s, &mut chrome, &shell, "?pa2", &format!("me:{owner_id}"), wait) && partitioned(&mut chrome, n.flipped).is_some();
    s.ok(
        "the changelog read as the shell reads it (a credentialless frame) after a signed-in frame of the same fragment: it reads as a stranger (me(), and its operation call not the person's), and their frame session is untouched: a frame opened after still signs in on it",
        live && anonymous && kept,
        json!({ "live": live, "op": op, "kept": kept }),
    );
    // the changelog first, then a signed-in frame: the changelog opened
    // after it is still a stranger's, handed nothing of theirs
    if let Some(cookie) = partitioned(&mut chrome, n.flipped) {
        chrome.delete_cookie(&shell, &cookie)?;
    }
    changelog(&mut chrome, "cb1")?;
    let (before, _) = stranger(s, &mut chrome, "?cb1");
    frame(&mut chrome, &shell, &pane("pb1"))?;
    let signed = frame_says(s, &mut chrome, &shell, "?pb1", &format!("me:{owner_id}"), wait);
    changelog(&mut chrome, "cb2")?;
    let (after, op) = stranger(s, &mut chrome, "?cb2");
    s.ok(
        "the changelog first, then a signed-in frame of the same fragment: that frame signs in, and the changelog opened after it still reads as a stranger, handed nothing of theirs",
        before && signed && after && partitioned(&mut chrome, n.flipped).is_some(),
        json!({ "before": before, "signed": signed, "op": op }),
    );
    // and nothing at the fragment's origin expires a frame session for a
    // view as a stranger: the changelog changes no cookie of anyone's
    let asked = as_browser(api, "GET", api.site_url(n.flipped, "__anonymous?return=%2F"), "iframe", "cross-site", "")?;
    let expires = cookie_line(&asked, "fragment_frame");
    s.ok(
        "no answer of a fragment's origin expires a frame session to show it as a stranger (no `__anonymous`): the changelog changes no cookie of the person's",
        expires.is_empty(),
        json!({ "status": asked.status, "expires": !expires.is_empty() }),
    );

    // ---- a fragment shared with the guest, in the guest's page
    chrome.set_cookie(&format!("{platform}/"), "fragment_session", guest_session)?;
    let theirs_page = platform_page(&mut chrome, api, SIGNED_IN)?;
    frame(&mut chrome, &theirs_page, &mint(n.shared))?;
    let me = frame_says(s, &mut chrome, &theirs_page, &host(n.shared), &format!("me:{guest_id}"), wait);
    let op = me && frame_says(s, &mut chrome, &theirs_page, &host(n.shared), &format!("op:{guest_id}"), wait);
    s.ok(
        "a fragment shared with the person frames signed in as them, asking nothing",
        me && op,
        chrome.eval_in_frame(&theirs_page, &host(n.shared), "document.body.innerText").unwrap_or_default(),
    );
    s.ok(
        "a member shared in (a viewer) gets their own email from me({ email: true })",
        frame_says(s, &mut chrome, &theirs_page, &host(n.shared), &format!("me:{guest_id} email:{guest_email}"), wait),
        chrome.eval_in_frame(&theirs_page, &host(n.shared), "document.body.innerText").unwrap_or_default(),
    );

    // ---- signed out: a public fragment frames as a stranger sees it
    chrome.set_cookie(&format!("{platform}/"), "fragment_session", "signed-out")?;
    let home = platform_page(&mut chrome, api, SIGNED_OUT)?;
    frame(&mut chrome, &home, &api.site_url(n.open, ""))?;
    let shown = frame_says(s, &mut chrome, &home, &host(n.open), "inside open", wait) && frame_says(s, &mut chrome, &home, &host(n.open), "me:anon:", wait);
    let shown = shown && frame_says(s, &mut chrome, &home, &host(n.open), "email:none", wait);
    s.ok(
        "a public fragment frames for someone signed out, as a stranger sees it, with no mint (and me({ email: true }) no email)",
        shown,
        chrome.eval_in_frame(&home, &host(n.open), "document.body.innerText").unwrap_or_default(),
    );
    frame(&mut chrome, &home, &mint(n.open))?;
    let told = frame_says(s, &mut chrome, &home, &format!("auth/frame?name={}", n.open), "signed out", wait);
    let why = heard(&mut chrome, &home, n.open, "signed-out");
    s.ok("signed out, the mint's frame asks them to sign in, and the page around it hears why", told && why, chrome.eval(&home, "JSON.stringify(heard)").unwrap_or_default());
    chrome.screenshot(&home, &s.scratch.join("frames-signed-out.png"))?;
    Ok(())
}
