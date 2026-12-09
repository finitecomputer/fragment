//! Passkeys at the identity door (crates/identity-door/src/passkeys.rs),
//! the `passkeys` section, after `door`: a private home's door (TEE
//! milestone 1) signs its people in by their passkeys alone. Its accounts
//! are its own, each made from an invite that only the deployment's
//! inviter asks for (NIP-98). The node is started again as a box bound to
//! that door, as in `door`, and plain after.
//!
//! Goal: only the inviter's signed ask makes an invite, once; the invite
//! makes the person's passkey on their device and shows their recovery
//! codes once; the person signs in to the platform with that passkey
//! alone; their passkey adds another on their next device, and gets them
//! new recovery codes in place of the old; their device lost, a recovery
//! code makes a new passkey on another, once, and the lost device's
//! passkey signs no one in after it; a door restarted keeps its accounts.
//! Method: Chrome, its WebAuthn virtual authenticator as the person's
//! device (a platform authenticator that verifies its user), driving the
//! door's own pages at `http://localhost:<port>` (a passkey's relying
//! party is a name, never an address); the inviter's asks over HTTP. One
//! device at a time: Chrome takes one platform authenticator, and with a
//! second one beside it answers no ceremony.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use fragment_identity_door::passkeys::PasskeysConfig;
use fragment_identity_door::{Client, Config, Door};
use fragment_nip98::Keys;
use serde_json::{json, Value};

use crate::api::{url_enc, Api, Reply};
use crate::browser::{Lease, Page};
use crate::{Need, Suite, DOOR_CLIENT, DOOR_KEY};

/// The door's own secret (its state's seal, its verifiers and nonces).
const DOOR_SECRET: &[u8] = b"the e2e passkey door's own secret, thirty-two bytes or more";
pub(super) const WAIT: Duration = Duration::from_secs(20);
const RECOVERY_CODES: usize = 10;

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

/// A recovery code tried at the door's passkey page, the browser's
/// device making the new passkey: what the page said.
fn recover(b: &mut Lease, page: &Page, door: &str, email: &str, code: &str) -> Result<(String, bool)> {
    b.navigate(page, &format!("{door}/passkeys"))?;
    anyhow::ensure!(ready(b, page), "the door's passkey page is ready");
    let fill = format!("(() => {{ const f = document.getElementById('recover'); f.email.value = {}; f.code.value = {}; f.requestSubmit(); }})()", json!(email), json!(code));
    b.eval(page, &fill)?;
    b.until(page, "document.getElementById('said').textContent !== ''", WAIT);
    Ok(said(b, page))
}

/// The person adds a passkey on another device at the door's passkey
/// page: proven by their passkey on `from`, made on a new device. Chrome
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
    anyhow::ensure!(proved, "the passkey on the first device proved the add: {:?}", said(b, page));
    b.lose_authenticator(page, from)?;
    let to = b.authenticator(page)?;
    b.eval(page, "window.e2eGo()")?;
    b.until(page, "document.getElementById('said').textContent !== ''", WAIT);
    let (text, refused) = said(b, page);
    Ok((text, refused, to))
}

/// The person asks for new recovery codes at the door's passkey page,
/// proven by the passkey on the browser's device: the codes shown, and
/// what the page said.
fn new_codes(b: &mut Lease, page: &Page, door: &str, email: &str) -> Result<(Vec<String>, String, bool)> {
    b.navigate(page, &format!("{door}/passkeys"))?;
    anyhow::ensure!(ready(b, page), "the door's passkey page is ready");
    let fill = format!("(() => {{ const f = document.getElementById('newcodes'); f.email.value = {}; f.requestSubmit(); }})()", json!(email));
    b.eval(page, &fill)?;
    b.until(page, "document.getElementById('said').textContent !== ''", WAIT);
    let codes = b.eval(page, "document.getElementById('codes').hidden ? '' : document.querySelector('#codes pre').textContent")?.as_str().unwrap_or("").lines().map(str::to_string).collect();
    let (text, refused) = said(b, page);
    Ok((codes, text, refused))
}

/// A thief with a copy of a lost device's passkey (`stolen`, its
/// credential id in base64) tries the platform's sign-in at the door. The
/// door asks for the account's passkeys as they are now; the thief's
/// script asks the device for the stolen one instead (as a page of their
/// own could) and hands its answer to the door: the door's answer (status,
/// and its error).
fn stolen_sign_in(b: &mut Lease, page: &Page, api: &Api, door: &str, email: &str, stolen: &str) -> Result<(u64, String)> {
    b.clear_cookies()?;
    b.navigate(page, &format!("{}/auth/login?return=/x&login_hint={}", api.base, url_enc(email)))?;
    let at_door = b.until(page, &format!("location.origin === '{door}' && document.querySelector('main')?.dataset.ready === '1'"), WAIT);
    anyhow::ensure!(at_door, "the platform's sign-in reached the door's page: {:?}", b.eval(page, "location.href"));
    let steal = format!(
        "(async () => {{ const m = document.querySelector('main'); const post = (p, body) => fetch(m.dataset.base + p, {{ method: 'POST', headers: {{ 'content-type': 'application/json' }}, body: JSON.stringify(body) }}); \
const begun = await (await post('/passkeys/signin/begin', {{ state: m.dataset.state, email: {} }})).json(); \
const id = {}.replace(/\\+/g, '-').replace(/\\//g, '_').replace(/=+$/, ''); \
const options = PublicKeyCredential.parseRequestOptionsFromJSON({{ ...begun.options.publicKey, allowCredentials: [{{ type: 'public-key', id }}] }}); \
const answer = await navigator.credentials.get({{ publicKey: options }}); \
const r = await post('/passkeys/signin/finish', {{ flow: begun.flow, credential: answer.toJSON() }}); \
return [r.status, (await r.json()).error || '']; }})()",
        json!(email),
        json!(stolen)
    );
    let v = b.eval(page, &steal)?;
    Ok((v[0].as_u64().unwrap_or(0), v[1].as_str().unwrap_or("").to_string()))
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

    // the invite makes the passkey, and shows the recovery codes once
    b.navigate(&page, &invite)?;
    anyhow::ensure!(ready(&mut b, &page), "the invite's page is ready");
    b.eval(&page, "document.querySelector('#enroll button').click()")?;
    let shown = b.until(&page, "!document.getElementById('codes').hidden", WAIT);
    let codes: Vec<String> = b.eval(&page, "document.querySelector('#codes pre').textContent")?.as_str().unwrap_or("").lines().map(str::to_string).collect();
    let distinct = codes.iter().collect::<std::collections::BTreeSet<_>>().len();
    let on_phone = b.passkeys_on(&page, &phone)?;
    s.ok(
        &format!("the invite's page makes the person's passkey on their device (Chrome's virtual authenticator) and shows their {RECOVERY_CODES} recovery codes"),
        shown && codes.len() == RECOVERY_CODES && distinct == RECOVERY_CODES && on_phone == 1,
        json!({ "said": said(&mut b, &page).0, "codes": codes.len(), "distinct": distinct, "passkeys on the device": on_phone }),
    );
    b.navigate(&page, &invite)?;
    let used = b.eval(&page, "document.title")?;
    s.ok("the invite is used: its page is gone", used == "No such invite", &used);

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
        "the inviter's ask for an email that has an account makes no invite: it points to the sign-in",
        has.status == 200 && has.body["invite"].is_null() && has.body["signIn"].as_str().is_some_and(|u| u.starts_with(&door_url)),
        &has,
    );

    // another passkey, proven by the person's own, on their next device;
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

    // their passkey gets them new recovery codes; the old ones stop
    let (fresh, renewed, renew_refused) = new_codes(&mut b, &page, &door_url, ada)?;
    let distinct = fresh.iter().collect::<std::collections::BTreeSet<_>>().len();
    s.ok(
        &format!("the person's passkey gets them {RECOVERY_CODES} new recovery codes, none of them the old"),
        !renew_refused && renewed.contains("New recovery codes") && fresh.len() == RECOVERY_CODES && distinct == RECOVERY_CODES && !fresh.iter().any(|c| codes.contains(c)),
        json!({ "said": renewed, "codes": fresh.len(), "distinct": distinct }),
    );

    // the device lost: a recovery code makes a new passkey, once, and the
    // lost device's passkey goes with it
    let stolen = b.passkeys_of(&page, &tablet)?;
    b.lose_authenticator(&page, &tablet)?;
    let laptop = b.authenticator(&page)?;
    let code = fresh.first().cloned().unwrap_or_default();
    let (made, refused) = recover(&mut b, &page, &door_url, ada, &code)?;
    let on_laptop = b.passkeys_on(&page, &laptop)?;
    let back = sign_in(&mut b, &page, api, &door_url, ada)?;
    let me = match &back {
        Some(s) => super::signin::who(api, s)?,
        None => Value::Null,
    };
    s.ok(
        "their device lost, a recovery code makes a new passkey on another, and it signs in the same person",
        !refused && made.contains("A new passkey is made") && on_laptop == 1 && me["id"] == id.as_str(),
        json!({ "said": made, "passkeys on the new device": on_laptop, "me": me }),
    );
    let (spent, spent_refused) = recover(&mut b, &page, &door_url, ada, &code)?;
    let (made_up, made_up_refused) = recover(&mut b, &page, &door_url, ada, "0000-0000-0000-0000-0000")?;
    let (old, old_refused) = recover(&mut b, &page, &door_url, ada, &codes[1])?;
    s.ok(
        "a spent recovery code makes no passkey, nor does one never made, nor one the new codes replaced",
        spent_refused && made_up_refused && old_refused && b.passkeys_on(&page, &laptop)? == 1,
        json!({ "spent": spent, "made up": made_up, "replaced": old }),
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

    // whoever found the lost device holds its passkey: it signs no one in
    b.lose_authenticator(&page, &laptop)?;
    let found = b.authenticator(&page)?;
    for passkey in &stolen {
        b.put_passkey(&page, &found, passkey)?;
    }
    let stolen_id = stolen.first().and_then(|p| p["credentialId"].as_str()).unwrap_or("").to_string();
    let (status, error) = stolen_sign_in(&mut b, &page, api, &door_url, ada, &stolen_id)?;
    let session = b.cookies()?.into_iter().any(|c| c["name"] == "fragment_session" && c["value"].as_str().is_some_and(|v| !v.is_empty()));
    s.ok(
        "after the recovery, the lost device's passkey (a thief's copy, asked for directly) signs no one in: the door refuses it",
        stolen.len() == 1 && status == 400 && error.contains("did not answer") && !session,
        json!({ "status": status, "error": error, "passkeys stolen": stolen.len(), "session": session }),
    );
    drop(door);
    Ok(())
}
