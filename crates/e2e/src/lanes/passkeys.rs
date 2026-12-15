//! Passkeys at the identity door (crates/identity-door/src/passkeys.rs),
//! the `passkeys` section, after `door`: a private home's door (TEE
//! milestone 1) signs its people in by their passkeys alone. Its accounts
//! are its own, each made from an invite: the home's owner's (its first
//! account's), or, before it has one, an invite the deployment's inviter
//! asks for (NIP-98). The node is started again as a box bound to that
//! door, as in `door`, and plain after.
//!
//! Goal: only the inviter's signed ask makes an invite, once; the invite
//! has the person save their backup words, then makes their passkey on
//! their device and sends them on to the platform; the first account made
//! is the home's owner, and withdraws every other open invite; the person
//! signs in to the platform with that passkey alone; from then on the
//! inviter's asks start no one else, and the owner invites from the door's
//! passkey page with their passkey; their passkey adds another on their
//! next device; with every device lost, their backup words make a new
//! passkey from the sign-in's "Lost your passkey?", which replaces the
//! others; new words, approved by a passkey, end the old ones; a door
//! restarted keeps its accounts; the owner's invitee joins on their own
//! device, and the owner sees the home's people and removes them, after
//! which they sign in no more; invited again, their own account comes
//! back (no link, so no one else becomes them), and they sign in with the
//! passkey still on their device as the same person to the platform.
//! Method: Chrome, its WebAuthn virtual authenticator as the person's
//! device (a platform authenticator that verifies its user), driving the
//! door's own pages at `http://localhost:<port>` (a passkey's relying
//! party is a name, never an address); the inviter's asks over HTTP. One
//! device at a time: Chrome takes one platform authenticator, and with a
//! second one beside it answers no ceremony.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use fragment_identity_door::passkeys::{backup, PasskeysConfig};
use fragment_identity_door::{Client, Config, Door};
use fragment_nip98::Keys;
use serde_json::{json, Value};

use crate::api::{url_enc, Api, Reply};
use crate::browser::{Lease, Page};
use crate::{Need, Suite, DOOR_CLIENT, DOOR_KEY};

/// The door's own secret (its state's seal, its verifiers and nonces).
const DOOR_SECRET: &[u8] = b"the e2e passkey door's own secret, thirty-two bytes or more";
pub(super) const WAIT: Duration = Duration::from_secs(20);

fn now_s() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// A passkey door on `port` at `http://localhost:<port>`, its state in
/// `state`, `inviter`'s asks making its invites, its sign-in framed by
/// `embedded_by`'s page alone, if any.
pub(super) fn door_on(port: u16, state: &Path, inviter: &Keys, callback: &str, embedded_by: Option<&str>) -> Result<Door> {
    let url = format!("http://localhost:{port}");
    let passkeys = PasskeysConfig {
        rp_id: "localhost".into(),
        origin: reqwest::Url::parse(&url)?,
        rp_name: "Fragment".into(),
        state_dir: state.to_path_buf(),
        inviter: Some(inviter.pubkey_hex().to_string()),
        embedded_by: embedded_by.map(str::to_string),
    };
    let client = Client::with_secret(DOOR_CLIENT, DOOR_KEY, &[callback])?;
    Ok(Door::start(Config::with_passkeys(([127, 0, 0, 1], port).into(), &url, DOOR_SECRET.to_vec(), passkeys, vec![client])?)?)
}

/// The inviter's ask (or another's) for `email`'s invite: its answer, and
/// the request's header and body, to send again.
pub(super) fn ask(port: u16, by: &Keys, email: &str, nonce: &str) -> Result<(Reply, String, Vec<u8>)> {
    // signed for the door's public URL; sent to its address
    let signed_for = format!("http://localhost:{port}/passkeys/invites");
    let body = serde_json::to_vec(&json!({ "email": email, "nonce": nonce }))?;
    let header = by.header("POST", &signed_for, &body, now_s());
    let r = send_ask(port, Some(&header), &body)?;
    Ok((r, header, body))
}

/// An ask sent to the door itself: the suite's `Api` sends every call to
/// the node, whatever its URL names.
fn send_ask(port: u16, header: Option<&str>, body: &[u8]) -> Result<Reply> {
    let mut req = reqwest::blocking::Client::builder().timeout(WAIT).build()?.post(format!("http://127.0.0.1:{port}/passkeys/invites")).header("content-type", "application/json").body(body.to_vec());
    if let Some(h) = header {
        req = req.header("authorization", h);
    }
    let resp = req.send()?;
    let (status, headers) = (resp.status().as_u16(), resp.headers().clone());
    let bytes = resp.bytes()?.to_vec();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    Ok(Reply { status, body: serde_json::from_str(&text).unwrap_or(Value::Null), text, bytes, headers })
}

/// Waits for the door's page to answer (its script marks it ready).
pub(super) fn ready(b: &mut Lease, page: &Page) -> bool {
    b.until(page, "document.querySelector('main')?.dataset.ready === '1'", WAIT)
}

/// What the door's page said last, and whether it said it as a refusal.
pub(super) fn said(b: &mut Lease, page: &Page) -> (String, bool) {
    let v = b.eval(page, "(() => { const p = document.getElementById('said'); return [p?.textContent || '', p?.className === 'bad']; })()").unwrap_or(Value::Null);
    (v[0].as_str().unwrap_or("").to_string(), v[1].as_bool().unwrap_or(false))
}

/// Whether the door's page shows its element `id` (laid out and visible,
/// not just without `hidden`: a style can show what the page hides).
pub(super) fn shows(id: &str) -> String {
    format!("document.getElementById({}).checkVisibility()", json!(id))
}

/// The words the door's page shows, once it shows them (its `#shown`).
pub(super) fn shown_words(b: &mut Lease, page: &Page) -> String {
    b.until(page, &format!("document.querySelectorAll('#shown li').length === 12 && {}", shows("words")), WAIT);
    b.eval(page, "Array.from(document.querySelectorAll('#shown li'), (li) => li.textContent).join(' ')").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

/// The person types `words` back into the page's words form, as one who
/// wrote them down does.
pub(super) fn type_back(b: &mut Lease, page: &Page, words: &str) -> Result<()> {
    b.eval(page, &format!("(() => {{ const f = document.getElementById('keep'); f.words.value = {}; f.requestSubmit(); }})()", json!(words)))?;
    Ok(())
}

/// The door's account for `email`, as its state file holds it.
fn account_in(state: &Path, email: &str) -> Value {
    let file: Value = std::fs::read(state.join("accounts.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
    file["accounts"].as_array().and_then(|a| a.iter().find(|a| a["email"] == email).cloned()).unwrap_or(Value::Null)
}

/// The emails of the door's accounts, in the order made: a state file that
/// can't be read, or holds no list of accounts, is an error.
fn accounts_in(state: &Path) -> Result<Vec<String>> {
    let file: Value = serde_json::from_slice(&std::fs::read(state.join("accounts.json"))?)?;
    let accounts = file["accounts"].as_array().ok_or_else(|| anyhow::anyhow!("the door's state holds no list of accounts"))?;
    Ok(accounts.iter().map(|a| a["email"].as_str().unwrap_or("").to_string()).collect())
}

/// Whether the door's state holds an open invite for `email`, in the
/// accounts' file or in the owner's invites' own (`invites-owned.json`,
/// none until the owner's first): a state file that can't be read, or
/// holds no list of invites, is an error, never "none".
fn invited_in(state: &Path, email: &str) -> Result<bool> {
    let file: Value = serde_json::from_slice(&std::fs::read(state.join("accounts.json"))?)?;
    let invites = file["invites"].as_array().ok_or_else(|| anyhow::anyhow!("the door's state holds no list of invites"))?;
    let owned: Value = match std::fs::read(state.join("invites-owned.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!([]),
        Err(e) => return Err(e.into()),
    };
    let owned = owned.as_array().ok_or_else(|| anyhow::anyhow!("the owner's invites' file holds no list of invites"))?;
    Ok(invites.iter().chain(owned).any(|i| i["email"] == email))
}

/// The person recovers `email`'s account at the door's recovery page with
/// `words`, on the browser's device: what the page said, and whether as a
/// refusal.
fn recover(b: &mut Lease, page: &Page, email: &str, words: &str) -> Result<(String, bool)> {
    anyhow::ensure!(ready(b, page), "the door's recovery page is ready");
    b.eval(page, &format!("(() => {{ const f = document.getElementById('recover'); f.email.value = {}; f.words.value = {}; f.requestSubmit(); }})()", json!(email), json!(words)))?;
    b.until(page, "document.getElementById('said').textContent !== ''", WAIT);
    Ok(said(b, page))
}

/// The person signs in to the platform in the browser, through the door,
/// with the passkey on whichever device the browser has: the session the
/// platform then set, if any.
pub(super) fn sign_in(b: &mut Lease, page: &Page, api: &Api, door: &str, email: &str) -> Result<Option<String>> {
    // signed out of the platform first, so this session is this sign-in's
    b.clear_cookies()?;
    b.navigate(page,&format!("{}/auth/login?return=/x&login_hint={}", api.base, url_enc(email)))?;
    let at_door = b.until(page, &format!("location.origin === '{door}' && document.querySelector('main')?.dataset.ready === '1'"), WAIT);
    anyhow::ensure!(at_door, "the platform's sign-in reached the door's page: {:?}", b.eval(page, "location.href"));
    b.eval(page, "document.querySelector('#signin button').click()")?;
    b.until(page, &format!("location.origin === '{}'", api.base), WAIT);
    let session = b.cookies()?.into_iter().find(|c| c["name"] == "fragment_session" && c["domain"] == "127.0.0.1").and_then(|c| c["value"].as_str().map(str::to_string)).filter(|v| !v.is_empty());
    Ok(session)
}

/// The person adds a passkey on another device at the door's passkey
/// page: approved by their passkey on `from`, made on a new device. Chrome
/// answers no ceremony while two virtual authenticators are attached, so
/// the page is held between the two steps (a pause before its
/// `navigator.credentials.create`), as a person picks up their other
/// device: `from` goes, the new one comes. What the page said, and the
/// new device.
fn add(b: &mut Lease, page: &Page, door: &str, email: &str, from: &str) -> Result<(String, bool, String)> {
    b.navigate(page, &format!("{door}/passkeys"))?;
    anyhow::ensure!(ready(b, page), "the door's passkey page is ready");
    b.eval(page, "(() => { const make = navigator.credentials.create.bind(navigator.credentials); navigator.credentials.create = async (o) => { window.e2eMaking = true; await new Promise((go) => { window.e2eGo = go; }); return make(o); }; })()")?;
    let fill = format!("(() => {{ const f = document.getElementById('add'); f.email.value = {}; f.requestSubmit(); }})()", json!(email));
    b.eval(page, &fill)?;
    let proved = b.until(page, "window.e2eMaking === true || document.getElementById('said').textContent !== ''", WAIT) && b.eval(page, "window.e2eMaking === true")? == Value::Bool(true);
    anyhow::ensure!(proved, "the passkey on the first device approved the add: {:?}", said(b, page));
    b.lose_authenticator(page, from)?;
    let to = b.authenticator(page)?;
    b.eval(page, "window.e2eGo()")?;
    b.until(page, "document.getElementById('said').textContent !== ''", WAIT);
    let (text, refused) = said(b, page);
    Ok((text, refused, to))
}

pub(super) fn passkeys(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("passkeys", &[Need::Node, Need::Chrome]) {
        return Ok(());
    }
    let inviter = Keys::generate();
    let state = s.dir("passkeys-door");
    // the door keeps its state to itself, whatever the umask made
    std::fs::set_permissions(&state, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    let port = crate::devstack::free_port()?;
    let callback = format!("{}/auth/callback", api.base);
    let door = door_on(port, &state, &inviter, &callback, None)?;
    s.stop()?;
    let node = s.start_through_door(&format!("http://localhost:{port}"))?;
    let checked = cases(s, &node, port, &state, &inviter, door);
    // the node as the sections after expect it, whatever the cases did
    s.stop()?;
    s.start(false)?;
    checked
}

fn cases(s: &mut Suite, api: &Api, port: u16, state: &Path, inviter: &Keys, door: Door) -> Result<()> {
    let door_url = format!("http://localhost:{port}");
    let callback = format!("{}/auth/callback", api.base);
    let ada = "ada@home.e2e.test";

    // only the inviter's signed ask makes an invite, and only once
    let (asked, header, body) = ask(port, inviter, ada, "first")?;
    let invite = asked.body["invite"].as_str().unwrap_or("").to_string();
    let again = send_ask(port, Some(&header), &body)?;
    let (stranger, _, _) = ask(port, &Keys::generate(), "bo@home.e2e.test", "first")?;
    let unsigned = send_ask(port, None, &serde_json::to_vec(&json!({ "email": "cy@home.e2e.test" }))?)?;
    s.ok(
        "the inviter's signed ask makes a new email's invite at the door; the same ask again, another key's, and an unsigned one make none (401)",
        asked.status == 200 && invite.starts_with(&format!("{door_url}/invite/")) && again.status == 401 && stranger.status == 401 && unsigned.status == 401,
        format!("{asked} / {again} / {stranger} / {unsigned}"),
    );

    let Some(mut b) = s.browser()? else {
        s.ok("Chrome is installed for the door's passkeys (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let page = b.open("about:blank")?;
    let phone = b.authenticator(&page)?;

    // a browser whose WebCrypto has no Ed25519 (Chrome before 137) is told
    // so before any words are shown: none are written down for nothing
    let (asked, _, _) = ask(port, inviter, "old@home.e2e.test", "old")?;
    let old = asked.body["invite"].as_str().unwrap_or("").to_string();
    let no_ed25519 = "(() => { const imp = crypto.subtle.importKey.bind(crypto.subtle); crypto.subtle.importKey = (f, k, a, ...r) => (a?.name ?? a) === 'Ed25519' ? Promise.reject(new DOMException('Unrecognized name', 'NotSupportedError')) : imp(f, k, a, ...r); })()";
    let older = b.open_with_script(&old, no_ed25519)?;
    anyhow::ensure!(ready(&mut b, &older), "the old browser's invite page is ready");
    b.until(&older, "document.getElementById('said').textContent !== ''", WAIT);
    let (told, told_bad) = said(&mut b, &older);
    let shown_old = b.eval(&older, &format!("[{}, {}]", shows("words"), shows("enroll")))?;
    b.close(older)?;
    s.ok(
        "a browser without WebCrypto's Ed25519 is told to update before any backup words or passkey button are shown",
        told_bad && told.contains("update it") && shown_old == json!([false, false]),
        json!({ "said": told, "words and button shown": shown_old }),
    );

    // the invite shows the backup words first; a person who types them
    // back wrong goes no further
    b.navigate(&page, &invite)?;
    anyhow::ensure!(ready(&mut b, &page), "the invite's page is ready");
    let words = shown_words(&mut b, &page);
    let before = b.eval(&page, &shows("enroll"))?;
    let mut wrong: Vec<&str> = words.split(' ').collect();
    wrong.swap(0, 1);
    type_back(&mut b, &page, &wrong.join(" "))?;
    b.until(&page, "document.getElementById('said').textContent !== ''", WAIT);
    let (mistyped, mistyped_refused) = said(&mut b, &page);
    let still = b.eval(&page, &shows("enroll"))?;
    s.ok(
        "the invite's page shows 12 backup words before any passkey (its button not shown), and words typed back out of order go no further",
        words.split(' ').count() == 12 && before == Value::Bool(false) && mistyped_refused && still == Value::Bool(false),
        json!({ "words": words.split(' ').count(), "said": mistyped, "the passkey's button shown, before": before, "and after": still }),
    );

    // typed back right, the invite makes the passkey and the account with
    // the words' key, and sends the person on to the platform
    type_back(&mut b, &page, &words)?;
    b.until(&page, &shows("enroll"), WAIT);
    b.eval(&page, "document.querySelector('#enroll button').click()")?;
    let shown = b.until(&page, &shows("made"), WAIT);
    let next = b.eval(&page, "document.querySelector('#made a').href")?;
    let on_phone = b.passkeys_on(&page, &phone)?;
    let kept = account_in(state, ada);
    let key = backup::key_of(&words).map(|k| backup::public_hex(&k)).unwrap_or_default();
    s.ok(
        "the invite's page makes the person's passkey on their device (Chrome's virtual authenticator) and their account with the backup key their words make (the door keeps its public key alone, the same key backup.rs makes of those words), and sends them on to the platform",
        shown && on_phone == 1 && next.as_str() == Some(&format!("{}/", api.base)) && kept["backup"]["public_key"] == key.as_str() && !kept.to_string().contains(words.split(' ').next().unwrap_or("-")),
        json!({ "said": said(&mut b, &page).0, "continue": next, "passkeys on the device": on_phone, "backup kept": kept["backup"], "words' key": key }),
    );
    b.navigate(&page, &invite)?;
    let used = b.eval(&page, "document.title")?;
    b.navigate(&page, &old)?;
    let withdrawn = b.eval(&page, "document.title")?;
    s.ok(
        "the invite is used: its page is gone; and the first account made is the home's owner, so the other invite asked before it is withdrawn",
        used == "No such invite" && withdrawn == "No such invite",
        json!({ "the used invite": used, "the other": withdrawn }),
    );

    // the passkey alone signs the person in to the platform
    let session = sign_in(&mut b, &page, api, &door_url, ada)?;
    let me = match &session {
        Some(s) => super::signin::who(api, s)?,
        None => Value::Null,
    };
    let id = me["id"].as_str().unwrap_or("").to_string();
    s.ok(
        "the person signs in to the platform through the door with their passkey alone: a session for their email",
        me["kind"] == "person" && me["email"] == ada && !id.is_empty(),
        &me,
    );
    let (has, _, _) = ask(port, inviter, ada, "second")?;
    s.ok(
        "the inviter's ask for the owner's email makes no invite: it points to the sign-in",
        has.status == 200 && has.body["invite"].is_null() && has.body["signIn"].as_str().is_some_and(|u| u.starts_with(&door_url)),
        &has,
    );
    let bo = "bo@home.e2e.test";
    let (other, _, _) = ask(port, inviter, bo, "after")?;
    s.ok(
        "once the home has its owner, the inviter's ask for anyone else is refused (400): it makes no invite",
        other.status == 400 && other.body["invite"].is_null() && !invited_in(state, bo)?,
        &other,
    );

    // the owner invites from the door's passkey page, approved by their
    // passkey: the link shown opens the invite for that email
    b.navigate(&page, &format!("{door_url}/passkeys"))?;
    anyhow::ensure!(ready(&mut b, &page), "the door's passkey page is ready");
    let link_before = b.eval(&page, &shows("link"))?;
    b.eval(&page, &format!("(() => {{ const f = document.getElementById('invite'); f.email.value = {}; f.invitee.value = {}; f.requestSubmit(); }})()", json!(ada), json!(bo)))?;
    b.until(&page, "document.getElementById('said').textContent !== ''", WAIT);
    let (made, made_refused) = said(&mut b, &page);
    let link_shown = b.eval(&page, &shows("link"))?;
    let link = b.eval(&page, "document.getElementById('link').value")?.as_str().unwrap_or("").to_string();
    b.navigate(&page, &link)?;
    anyhow::ensure!(ready(&mut b, &page), "the owner's invite's page is ready");
    let for_whom = b.eval(&page, "document.querySelector('main p')?.textContent")?;
    s.ok(
        "the home's owner invites someone from the door's passkey page, approved by their passkey: the link it shows opens that email's invite",
        !made_refused && link_before == Value::Bool(false) && link_shown == Value::Bool(true) && link.starts_with(&format!("{door_url}/invite/")) && for_whom == json!(format!("For {bo}.")) && invited_in(state, bo)?,
        json!({ "said": made, "the link shown": link_shown, "its page": for_whom }),
    );

    // another passkey, approved by the person's own, on their next device;
    // it signs them in alone
    let (added, add_refused, tablet) = add(&mut b, &page, &door_url, ada, &phone)?;
    let on_tablet = b.passkeys_on(&page, &tablet)?;
    let via = sign_in(&mut b, &page, api, &door_url, ada)?;
    let me = match &via {
        Some(s) => super::signin::who(api, s)?,
        None => Value::Null,
    };
    s.ok(
        "the person's passkey adds another on their next device, and that one signs in the same person",
        !add_refused && added.contains("The new passkey is added") && on_tablet == 1 && me["id"] == id.as_str(),
        json!({ "said": added, "passkeys on the new device": on_tablet, "me": me }),
    );

    // every device lost: the sign-in's "Lost your passkey?" opens the
    // recovery, and the backup words make a new passkey, which replaces
    // the others
    b.lose_authenticator(&page, &tablet)?;
    let spare = b.authenticator(&page)?;
    b.clear_cookies()?;
    b.navigate(&page, &format!("{}/auth/login?return=/x&login_hint={}", api.base, url_enc(ada)))?;
    let at_door = b.until(&page, &format!("location.origin === '{door_url}' && document.querySelector('main')?.dataset.ready === '1'"), WAIT);
    b.eval(&page, "document.getElementById('lost').click()")?;
    let at_recovery = b.until(&page, "location.pathname.endsWith('/passkeys/recover')", WAIT);
    let (recovered, recover_refused) = recover(&mut b, &page, ada, &words)?;
    let form_shown = b.eval(&page, &shows("recover"))?;
    let on_spare = b.passkeys_on(&page, &spare)?;
    let passkeys_kept = account_in(state, ada)["passkeys"].as_array().map_or(0, Vec::len);
    let via = sign_in(&mut b, &page, api, &door_url, ada)?;
    let me = match &via {
        Some(s) => super::signin::who(api, s)?,
        None => Value::Null,
    };
    s.ok(
        "with every device lost, the sign-in's \"Lost your passkey?\" opens the recovery; the backup words make a new passkey, which replaces the account's others and signs the same person in",
        at_door && at_recovery && !recover_refused && recovered.contains("Your new passkey is made") && form_shown == Value::Bool(false) && on_spare == 1 && passkeys_kept == 1 && me["id"] == id.as_str(),
        json!({ "said": recovered, "the form still shown": form_shown, "passkeys on the new device": on_spare, "the account's passkeys": passkeys_kept, "me": me }),
    );

    // new words, approved by the person's passkey, end the old ones
    b.navigate(&page, &format!("{door_url}/passkeys"))?;
    anyhow::ensure!(ready(&mut b, &page), "the door's passkey page is ready");
    b.eval(&page, &format!("(() => {{ const f = document.getElementById('replace'); f.email.value = {}; f.requestSubmit(); }})()", json!(ada)))?;
    let new_words = shown_words(&mut b, &page);
    type_back(&mut b, &page, &new_words)?;
    b.until(&page, "document.getElementById('said').textContent.includes('saved') || document.getElementById('said').className === 'bad'", WAIT);
    let (replaced, replace_refused) = said(&mut b, &page);
    let new_key = backup::key_of(&new_words).map(|k| backup::public_hex(&k)).unwrap_or_default();
    let kept = account_in(state, ada);
    let held = b.passkey_ids(&page, &spare)?;
    b.navigate(&page, &format!("{door_url}/passkeys/recover"))?;
    let (old, old_refused) = recover(&mut b, &page, ada, &words)?;
    let still_held = b.passkey_ids(&page, &spare)?;
    s.ok(
        "new backup words, approved by the person's passkey, replace the old: the door keeps the new words' key, and the old words recover nothing, refused before the device is asked for a passkey (its passkeys are as they were)",
        !replace_refused && replaced.contains("new backup words are saved") && new_words != words && kept["backup"]["public_key"] == new_key.as_str() && old_refused && held.len() == 1 && still_held == held,
        json!({ "said": replaced, "backup kept": kept["backup"], "new words' key": new_key, "the old words": old, "the device's passkeys, before": held, "and after": still_held }),
    );

    // a door restarted keeps its accounts and their passkeys
    drop(door);
    let door = door_on(port, state, inviter, &callback, None)?;
    let after = sign_in(&mut b, &page, api, &door_url, ada)?;
    let me = match &after {
        Some(s) => super::signin::who(api, s)?,
        None => Value::Null,
    };
    s.ok("a door restarted keeps its accounts: the person signs in again with their passkey", me["id"] == id.as_str(), &me);

    // the owner's invitee joins on their own device (a tab of its own, its
    // own authenticator), and signs in to the platform
    let their = b.open(&link)?;
    let their_device = b.authenticator(&their)?;
    anyhow::ensure!(ready(&mut b, &their), "the invitee's invite page is ready");
    let their_words = shown_words(&mut b, &their);
    type_back(&mut b, &their, &their_words)?;
    b.until(&their, &shows("enroll"), WAIT);
    b.eval(&their, "document.querySelector('#enroll button').click()")?;
    let made = b.until(&their, &shows("made"), WAIT);
    let them = match sign_in(&mut b, &their, api, &door_url, bo)? {
        Some(session) => super::signin::who(api, &session)?,
        None => Value::Null,
    };
    let their_id = them["id"].as_str().unwrap_or("").to_string();
    s.ok(
        "the owner's invitee saves their backup words and makes their passkey on their own device, and signs in to the platform with it",
        made && them["email"] == bo && !their_id.is_empty() && b.passkeys_on(&their, &their_device)? == 1 && accounts_in(state)? == [ada, bo],
        json!({ "made": made, "me": them }),
    );

    // the owner sees the home's people, themselves first with no way to
    // remove themselves, and removes the invitee, approved by their passkey
    b.navigate(&page, &format!("{door_url}/passkeys"))?;
    anyhow::ensure!(ready(&mut b, &page), "the door's passkey page is ready");
    let list_before = b.eval(&page, &shows("listed"))?;
    b.eval(&page, &format!("(() => {{ const f = document.getElementById('people'); f.email.value = {}; f.requestSubmit(); }})()", json!(ada)))?;
    b.until(&page, &format!("{} || document.getElementById('said').className === 'bad'", shows("listed")), WAIT);
    let listed = b.eval(&page, "Array.from(document.querySelectorAll('#listed li'), (li) => [li.dataset.email, li.querySelector('button') !== null])")?;
    // the owner's page with the home's people, wide and narrow, light and
    // dark, for review
    let shots = s.dir("passkeys");
    for scheme in ["light", "dark"] {
        b.color_scheme(&page, scheme)?;
        for (width, height, mobile) in [(1280, 1500, false), (390, 1900, true)] {
            b.viewport(&page, width, height, mobile)?;
            let _ = b.screenshot(&page, &shots.join(format!("people-{width}-{scheme}.png")));
        }
    }
    b.color_scheme(&page, "light")?;
    b.viewport(&page, 1280, 900, false)?;
    b.eval(&page, &format!("document.querySelector({}).click()", json!(format!("#listed li[data-email=\"{bo}\"] button"))))?;
    b.until(&page, "document.getElementById('said').textContent.includes('removed') || document.getElementById('said').className === 'bad'", WAIT);
    let (removed, remove_refused) = said(&mut b, &page);
    let after = b.eval(&page, "Array.from(document.querySelectorAll('#listed li'), (li) => li.dataset.email)")?;
    for (width, height, mobile, scheme) in [(1280, 1500, false, "light"), (390, 1900, true, "dark")] {
        b.color_scheme(&page, scheme)?;
        b.viewport(&page, width, height, mobile)?;
        let _ = b.screenshot(&page, &shots.join(format!("removed-{width}-{scheme}.png")));
    }
    b.color_scheme(&page, "light")?;
    b.viewport(&page, 1280, 900, false)?;
    let gone = accounts_in(state)? == [ada];
    s.ok(
        "the owner sees the home's people (themselves first, with no Remove of their own) and removes one with their passkey: that account and its passkeys go from the door, and the list shows the rest",
        list_before == Value::Bool(false) && listed == json!([[ada, false], [bo, true]]) && !remove_refused && removed.contains("is removed") && after == json!([ada]) && gone,
        json!({ "listed": listed, "said": removed, "after": after, "account gone": gone }),
    );

    // removed, they sign in no more: the door refuses their passkey's
    // sign-in, the passkey still on their device
    b.clear_cookies()?;
    b.navigate(&their, &format!("{}/auth/login?return=/x&login_hint={}", api.base, url_enc(bo)))?;
    let at_door = b.until(&their, &format!("location.origin === '{door_url}' && document.querySelector('main')?.dataset.ready === '1'"), WAIT);
    b.eval(&their, "document.querySelector('#signin button').click()")?;
    b.until(&their, "document.getElementById('said').textContent !== ''", WAIT);
    let (refusal, refused) = said(&mut b, &their);
    let still_on_device = b.passkeys_on(&their, &their_device)?;
    let session = b.cookies()?.into_iter().any(|c| c["name"] == "fragment_session" && c["domain"] == "127.0.0.1" && c["value"].as_str().is_some_and(|v| !v.is_empty()));
    s.ok(
        "someone removed signs in no more: the door refuses the passkey still on their device (no account has their email), and the platform sets no session",
        at_door && refused && refusal.contains("no account here has that email") && still_on_device == 1 && !session,
        json!({ "said": refusal, "passkeys on their device": still_on_device }),
    );

    // invited again by the owner, their own account comes back, no link
    // given (whoever followed one would be them), and they sign in with
    // the passkey still on their device: the same person to the platform
    b.navigate(&page, &format!("{door_url}/passkeys"))?;
    anyhow::ensure!(ready(&mut b, &page), "the door's passkey page is ready");
    b.eval(&page, &format!("(() => {{ const f = document.getElementById('invite'); f.email.value = {}; f.invitee.value = {}; f.requestSubmit(); }})()", json!(ada), json!(bo)))?;
    b.until(&page, "document.getElementById('said').textContent.includes('is back') || document.getElementById('said').className === 'bad'", WAIT);
    let (brought, back_refused) = said(&mut b, &page);
    let no_link = b.eval(&page, "document.getElementById('link').hidden")? == Value::Bool(true);
    b.viewport(&page, 1280, 1500, false)?;
    b.eval(&page, "document.getElementById('said').scrollIntoView({ block: 'center' })")?;
    let _ = b.screenshot(&page, &shots.join("back-1280-light.png"));
    b.viewport(&page, 1280, 900, false)?;
    let back = match sign_in(&mut b, &their, api, &door_url, bo)? {
        Some(session) => super::signin::who(api, &session)?,
        None => Value::Null,
    };
    let still_one = b.passkeys_on(&their, &their_device)?;
    b.close(their)?;
    s.ok(
        "invited again, someone removed is back as their own account, no link given, and signs in to the platform with the passkey still on their device as the same person they were",
        !back_refused && brought.contains(&format!("{bo} is back")) && no_link && back["email"] == bo && back["id"] == their_id.as_str() && still_one == 1 && accounts_in(state)? == [ada, bo],
        json!({ "said": brought, "link hidden": no_link, "me": back, "before": their_id }),
    );
    drop(door);
    Ok(())
}
