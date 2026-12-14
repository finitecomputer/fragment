//! An opt-in experiment. A local adapter can answer as an agent of its
//! own in an ordinary chat. Only the text addressed to it and a turn id
//! leave this disposable node. With no adapter, replies are local.
//!
//! Run with --only external-agent for FiniteAgent or --only
//! external-agent-hermes for the Hermes image. Both use a scripted
//! model for the collaborator. Set FRAGMENT_E2E_EXTERNAL_SOCKET to a
//! private Unix socket or FRAGMENT_E2E_GROK_CONFIG to a private test
//! configuration to answer the two test messages externally.

use std::io::{BufRead, BufReader, Read};
use std::os::unix::{fs::DirBuilderExt, net::UnixListener};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use anyhow::{ensure, Context, Result};
use fragment_nip98::Keys;
use serde_json::{json, Value};

use super::computers::turn_of;
use super::faces;
use super::jobs::records;
use crate::api::{Api, Call};
use crate::{Need, Suite};

pub const HERMES: &str = "external-agent-hermes";
const HANDOFF: &str = "@grok Suggest a snack for the lunar bookstore opening in six words.";
const WAIT: Duration = Duration::from_secs(30);

pub fn external_agent(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section_by_name("external-agent", &[Need::Deployment, Need::Operator, Need::Fakes, Need::Chrome], "external agent experiment") {
        return Ok(());
    }
    run(s, api, false)
}

pub fn with_hermes(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section_by_name(HERMES, &[Need::Deployment, Need::Operator, Need::Fakes, Need::Chrome, Need::LocalDocker], "builds the Hermes image") {
        return Ok(());
    }
    run(s, api, true)
}

fn run(s: &mut Suite, api: &Api, hermes: bool) -> Result<()> {
    let session = api.sign_in("operator@e2e.test")?;
    let owner = s.operator.clone();
    api.approve(&session, &owner)?;
    let runtime = |agent: &str, value: &str| -> Result<()> {
        let files = json!({"key":"runtime", "message":"Set runtime", "files":[{"path":"agent.json","text":json!({"runtime":value}).to_string()}]});
        ensure!(api.signed(&owner, "POST", &format!("/api/f/{agent}/files"), Some(&files))?.status == 200, "set {value} runtime");
        Ok(())
    };
    let peer = if hermes {
        let machine = api.signed(&owner, "POST", "/api/computers", Some(&json!({})))?;
        let computer = machine.body["computer"].as_str().context("Hermes computer")?;
        let pin = api.signed(&owner, "PUT", &format!("/api/computers/{computer}/image"), Some(&json!({"image":"hermes"})))?;
        ensure!(pin.body["image"] == "hermes", "pin Hermes");
        super::agent_ask::agent(api, &owner, computer, "hermes", "Hermes", "You are the bookstore planner.", None)?.1
    } else {
        let peer = api.create_with(&owner, json!({"label":"finite","template":"agent","title":"Finite"}))?;
        let fragment = peer.body["name"].as_str().context("Finite agent")?;
        let hosted = api.signed(&owner, "PUT", &format!("/api/platform/agents/{fragment}"), None)?;
        runtime(fragment, "finite")?;
        hosted.body["identity"].as_str().context("Finite agent identity")?.to_owned()
    };
    let mut b = s.browser()?.context("a browser for the chat")?;
    b.set_cookie(&format!("{}/", api.base), "fragment_session", &session)?;
    let settings = b.open(&format!("{}/settings", api.base))?;
    b.viewport(&settings, 1280, 860, false)?;
    ensure!(b.until(&settings, "!!document.querySelector('#settings-page .agent-add-open')", WAIT), "New agent in operator Settings");
    b.click(&settings, "#settings-page .agent-add-open")?;
    b.click(&settings, "#new-agent .agent-add-name")?;
    b.type_text(&settings, "Grok")?;
    b.eval(
        &settings,
        "(() => { const select = document.querySelector('#new-agent .agent-add-runtime'); select.value = 'external'; select.dispatchEvent(new Event('change')); return true; })()",
    )?;
    ensure!(b.until(&settings, "document.querySelector('#new-agent .agent-add-submit').innerText === 'Create and pair'", WAIT), "external choice");
    b.click(&settings, "#new-agent .agent-add-submit")?;
    let command = "document.querySelector('#pair-agent input[readonly]')?.value";
    if !b.until(&settings, &format!("!!{command}"), WAIT) {
        let error = b.eval(&settings, "document.querySelector('dialog[open] .form-error')?.textContent")?;
        anyhow::bail!("no pairing command: {error}");
    }
    let value = b.eval(&settings, command)?;
    let words = value.as_str().context("command")?.split_ascii_whitespace().collect::<Vec<_>>();
    let ["fragment-relay", "pair", origin, name, id, chat] = words.as_slice() else { anyhow::bail!("invalid pairing command") };
    let (name, id, chat) = (*name, *id, *chat);
    ensure!(*origin == api.base && fragment_core::npub::is_identity(id), "our agent");
    let keys = format!("/api/identities/{id}/keys");
    let host = api.signed(&owner, "GET", &format!("/api/platform/agents/{name}"), None)?;
    ensure!(host.status == 200 && host.body["host"].is_null(), "never assigned to a platform host");
    let shots = s.dir(if hermes { HERMES } else { "external-agent" });
    for (width, height, mobile) in [(1280, 860, false), (390, 844, true)] {
        b.viewport(&settings, width, height, mobile)?;
        for scheme in ["light", "dark"] {
            b.color_scheme(&settings, scheme)?;
            b.screenshot(&settings, &shots.join(format!("pair-{width}-{scheme}.png")))?;
        }
    }
    b.viewport(&settings, 1280, 860, false)?;
    let home = shots.join("device");
    let socket = std::env::var_os("FRAGMENT_E2E_EXTERNAL_SOCKET");
    let config = std::env::var_os("FRAGMENT_E2E_GROK_CONFIG");
    let live = socket.is_some() || config.is_some();
    let start = |args: &[&str]| -> Result<Device> {
        let mut cmd = Command::new(std::env::current_exe()?.with_file_name("fragment-relay"));
        cmd.args(args)
            .env("FRAGMENT_RELAY_HOME", &home)
            .env_remove("FRAGMENT_RELAY_TEST_ECHO")
            .env_remove("FRAGMENT_GROK_CONFIG")
            .env_remove("FRAGMENT_RELAY_SOCKET")
            .stdout(Stdio::piped());
        if let Some(path) = &socket {
            cmd.env("FRAGMENT_RELAY_SOCKET", path);
        } else if let Some(path) = &config {
            cmd.env("FRAGMENT_GROK_CONFIG", path);
        } else {
            cmd.env("FRAGMENT_RELAY_TEST_ECHO", "1");
        }
        Ok(Device(cmd.spawn()?))
    };
    let mut relay = start(&words[1..])?;
    let mut line = String::new();
    BufReader::new(relay.0.stdout.take().context("pairing terminal")?).read_line(&mut line)?;
    let (code, suffix) = line.trim().split_once(' ').context("pairing code")?;
    let state = || -> Result<Value> { Ok(serde_json::from_reader(std::fs::File::open(home.join(format!("{id}.json")))?)?) };
    let key = Keys::from_secret_hex(state()?["secret"].as_str().context("device state")?).context("ephemeral key")?;
    let public = fragment_core::npub::encode(key.pubkey_hex());
    let send = |agent: &str, path: &str, data: Value| {
        api.call(Call {
            method: "POST",
            url: format!("{}/auth/agent/{agent}/{path}", api.base),
            body: Some(serde_json::to_vec(&data)?),
            content_type: Some("application/json"),
            cookie: Some(format!("fragment_session={session}")),
            extra: vec![("origin", api.base.clone()), ("sec-fetch-site", "same-origin".into()), ("x-fragment-shell", "1".into())],
            ..Call::default()
        })
    };
    let login = api.cli_begin(&Keys::generate())?;
    let wrong_scope = send(id, "check", json!({"code":login.body["code"]}))?;
    let outsider = api.sign_in("visitor@e2e.test")?;
    let denied = api.call(Call {
        method: "POST",
        url: format!("{}/auth/agent/{id}/approve", api.base),
        body: Some(serde_json::to_vec(&json!({"code":code,"key":public}))?),
        content_type: Some("application/json"),
        cookie: Some(format!("fragment_session={outsider}")),
        extra: vec![("origin", api.base.clone()), ("sec-fetch-site", "same-origin".into()), ("x-fragment-shell", "1".into())],
        ..Call::default()
    })?;
    s.ok("a personal code and another user's session cannot pair a relay", wrong_scope.status == 400 && denied.status == 403, format!("{} {}", wrong_scope.status, denied.status));
    let personal = api.type_code(&session, code)?;
    let wrong_agent = send(&peer, "check", json!({"code":code}))?;
    let wrong_key = send(id, "approve", json!({"code":code,"key":peer}))?;
    s.ok(
        "a code cannot log in, switch agent or approve another key",
        personal.status == 400 && wrong_agent.status == 400 && wrong_key.status == 409 && api.signed(&key, "GET", "/api/identities/me", None)?.status == 401,
        format!("{} {} {}", personal.status, wrong_agent.status, wrong_key.status),
    );
    b.click(&settings, "#pair-code")?;
    b.type_text(&settings, code)?;
    let submit = "#pair-agent button[type=submit]";
    b.click(&settings, submit)?;
    ensure!(b.until(&settings, &format!("document.querySelector('#pair-agent strong')?.innerText.endsWith({})", json!(suffix)), WAIT), "review the relay fingerprint");
    ensure!(public.ends_with(suffix) && api.signed(&key, "GET", "/api/identities/me", None)?.status == 401, "review grants no access");
    b.click(&settings, submit)?;
    ensure!(b.until(&settings, "document.querySelector('#pair-title')?.textContent === 'Grok is paired'", WAIT), "pairing confirmed");
    let spent = send(id, "approve", json!({"code":code,"key":public}))?;
    s.ok("Settings authorizes only the new agent key and spends its code once", spent.status == 400 && api.identity(&key)? == id, spent.status);
    b.click(&settings, submit)?;
    ensure!(
        b.until(
            &settings,
            &format!("document.querySelector('#frames iframe:not([hidden])')?.dataset.fragment === {} && !document.querySelector('#pair-agent')", json!(chat)),
            WAIT
        ),
        "open the paired chat from Settings"
    );
    let avatar = faces::blue();
    let (pictured, _) = faces::set_face(api, &owner, name, None, Some(Some(&avatar)), None)?;
    ensure!(pictured.status == 200, "set agent picture");
    let picture = faces::picture_path(id, &avatar);
    let pictured = s.eventually(WAIT, || faces::row(api, &owner, name)["picture"] == picture);
    s.ok("the detached agent keeps its own face", pictured, name);

    let page = b.open(&api.site_url(chat, "__signin?return=/"))?;
    b.viewport(&page, 1280, 860, false)?;
    // The textbox is enabled before the first read of the chat's members.
    let ready = "document.querySelector('#say')?.dataset.ready === '1' && document.querySelector('#text').placeholder === 'Message Grok'";
    ensure!(b.until(&page, ready, WAIT), "Grok's profile in the composer");
    b.click(&page, "#text")?;
    b.type_text(&page, "@gro")?;
    ensure!(b.until(&page, "!document.querySelector('#mentions').hidden && document.querySelector('#mentions').innerText.includes('Grok')", WAIT), "Grok in mention picker");
    b.press(&page, "Tab", false)?;
    b.type_text(&page, "Suggest a name for a tiny bookstore on the moon and tell me why.")?;
    b.press(&page, "Enter", false)?;
    let sent = s.eventually(WAIT, || records(api, &key, chat, "chat").iter().any(|r| r["body"]["to"] == json!([id])));
    ensure!(sent, "composer addressed the agent");
    let messages = records(api, &key, chat, "chat");
    let ask = messages.iter().find(|r| r["body"]["to"] == json!([id])).context("the mention")?;
    let delivered = || records(api, &owner, chat, "chat").iter().filter(|r| r["principal"] == id).count();
    let reply_wait = Duration::from_secs(if live { 360 } else { 45 });
    ensure!(s.eventually(reply_wait, || delivered() == 1), "relay answered the mention");
    ensure!(s.eventually(WAIT, || state().is_ok_and(|v| v["cursor"].as_i64().unwrap_or(0) >= 2)), "relay saved its place");
    drop(relay);
    let messages = records(api, &owner, chat, "chat");
    let reply = messages.iter().find(|r| r["principal"] == id).context("signed reply")?;
    s.ok("a real @mention gets one reply from the agent, including after replay", messages.len() == 2 && reply["author"] == "agent", messages.len());
    ensure!(b.until(&page, "!!document.querySelector('.msg.agent .md')", WAIT), "agent reply drawn");
    let joined = api.signed(&owner, "PUT", &format!("/api/f/{chat}/members/{peer}"), Some(&json!({"role":"editor"})))?;
    ensure!(joined.status == 200, "add collaborator");
    // Only the peer's model is scripted. Its runtime must actually read
    // the owner's request and publish the hand-off as its own identity.
    s.ai.say_next(&[HANDOFF]);
    let question = json!({"text":"Ask Grok for an opening night snack.", "to":[peer]});
    let r = api.signed(&owner, "POST", &format!("/api/f/{chat}/channels/chat"), Some(&json!({"id":"ask-peer","body":question})))?;
    ensure!(r.status == 200, "leave the peer's question alone");
    let addressed = || records(api, &key, chat, "chat").into_iter().find(|r| r["principal"] == peer && r["body"]["text"] == HANDOFF);
    let asked = s.eventually(Duration::from_secs(if hermes { 300 } else { 60 }), || addressed().is_some());
    s.ai.clear_script();
    ensure!(asked, "the other agent asked Grok");
    let handoff = addressed().context("peer's signed hand-off")?;
    let mut relay = start(&["run", id])?;
    ensure!(s.eventually(reply_wait, || delivered() == 2), "after restart, answer the offline hand-off exactly once");
    ensure!(s.eventually(WAIT, || state().is_ok_and(|v| v["cursor"].as_i64().unwrap_or(0) >= 5)), "caught up");
    let messages = records(api, &owner, chat, "chat");
    let replies = messages.iter().filter(|r| r["principal"] == id).count();
    s.ok("the second agent can ask Grok and gets a single answer in the same chat", replies == 2 && messages.len() == 5 && messages[4]["body"].get("to").is_none(), messages.len());
    ensure!(b.until(&page, "document.querySelectorAll('.msg.agent .md').length >= 3", WAIT), "conversation drawn");
    for (width, height, mobile) in [(1280, 860, false), (390, 844, true)] {
        b.viewport(&page, width, height, mobile)?;
        for scheme in ["light", "dark"] {
            b.color_scheme(&page, scheme)?;
            b.screenshot(&page, &shots.join(format!("chat-{width}-{scheme}.png")))?;
        }
    }
    println!("      (chat screenshots in {})", shots.display());
    let work = records(api, &owner, chat, "work");
    for r in [ask, &handoff] {
        let turn = turn_of(name, chat, "chat", r["seq"].as_i64().context("source message")?);
        let ours: Vec<_> = work.iter().filter(|w| w["principal"] == id && w["body"]["turn"] == turn).collect();
        ensure!(
            ours.len() == 2
                && ours[0]["body"]["kind"] == "turn.start"
                && ours[0]["body"]["asker"] == r["principal"]
                && ours[1]["body"]["kind"] == "turn.end"
                && ours[1]["body"]["outcome"] == "idle",
            "one complete turn per question"
        );
    }
    let settings = b.open(&format!("{}/settings", api.base))?;
    let card = format!("#settings-page .agent-setting[data-agent='{name}']");
    let panel = format!("document.querySelector({})", serde_json::to_string(&card)?);
    let authorized = format!("{panel}?.innerText.includes('Authorized') && !!{panel}.querySelector('[data-disconnect]')");
    ensure!(b.until(&settings, &authorized, WAIT), "external signing key in native Settings");
    b.reload(&settings)?;
    ensure!(b.until(&settings, &authorized, WAIT), "external agent survives a page reload");
    let peers = "document.querySelectorAll('#settings-page .agent-setting').length === 2";
    ensure!(b.until(&settings, peers, WAIT), "the peer appears beside the external agent");
    if !hermes {
        let hidden = "![...document.querySelectorAll('#settings-page .agent-setting [data-offer]')].some((el) => !el.hidden)";
        ensure!(b.until(&settings, hidden, WAIT), "the platform agent offers no computer controls");
    }
    let native =
        b.eval(&settings, &format!("{panel}.innerText.includes('Grok') && !{panel}.querySelector('[data-offer], [data-edit-agent], [data-diagnose], [data-remove-agent]')"))?;
    s.ok("Settings shows the external agent without hosted controls", native == true, &native);
    for (width, height, mobile) in [(1280, 860, false), (390, 844, true)] {
        b.viewport(&settings, width, height, mobile)?;
        for scheme in ["light", "dark"] {
            b.color_scheme(&settings, scheme)?;
            b.eval(&settings, &format!("({panel}.closest('section').scrollIntoView({{block:'start',behavior:'instant'}}), true)"))?;
            let settled = "document.getAnimations().every((a) => a.playState !== 'running' || a.effect?.getComputedTiming().iterations === Infinity)";
            ensure!(b.until(&settings, settled, WAIT), "Settings finished changing theme");
            b.screenshot(&settings, &shots.join(format!("settings-{width}-{scheme}.png")))?;
        }
    }
    b.click(&settings, &format!("{card} [data-disconnect]"))?;
    b.click(&settings, &format!("{card} [data-cancel]"))?;
    ensure!(api.identity(&key)? == id, "cancelling leaves the adapter authorized");
    b.click(&settings, &format!("{card} [data-disconnect]"))?;
    b.click(&settings, &format!("{card} [data-confirm]"))?;
    let disconnected = format!("{panel}?.innerText.includes('Disconnected') && !{panel}.querySelector('[data-disconnect]')");
    ensure!(b.until(&settings, &disconnected, WAIT), "Settings confirms disconnection");
    let refused = api.signed(&key, "GET", "/api/identities/me", None)?;
    s.ok("disconnecting in Settings revokes the adapter's key immediately", refused.status == 401, refused.status);
    ensure!(s.eventually(WAIT, || relay.0.try_wait().is_ok_and(|s| s.is_some_and(|code| code.success()))), "relay stops after revocation");
    b.click(&settings, &format!("{card} [data-pair]"))?;
    ensure!(b.until(&settings, &format!("{command} === {}", json!(value)), WAIT), "same chat on re-pair");
    let mut new_device = start(&words[1..])?;
    let mut next = String::new();
    BufReader::new(new_device.0.stdout.take().context("pairing terminal")?).read_line(&mut next)?;
    let (code, suffix) = next.trim().split_once(' ').context("new pairing code")?;
    let replacement = Keys::from_secret_hex(state()?["secret"].as_str().context("device state")?).context("ephemeral key")?;
    b.click(&settings, "#pair-code")?;
    b.type_text(&settings, code)?;
    b.click(&settings, submit)?;
    ensure!(b.until(&settings, &format!("document.querySelector('#pair-agent strong')?.innerText.endsWith({})", json!(suffix)), WAIT), "review replacement key");
    b.click(&settings, submit)?;
    ensure!(b.until(&settings, "document.querySelector('#pair-title')?.textContent === 'Grok is paired'", WAIT), "paired again");
    b.click(&settings, "#pair-agent button[type=button]")?;
    ensure!(s.eventually(WAIT, || state().is_ok_and(|v| v["cursor"].as_i64().unwrap_or(0) >= 5)) && delivered() == 2, "new pairing skips history");
    let back = b.until(&settings, &authorized, WAIT);
    s.ok(
        "a new key reconnects the same agent without reviving the old key",
        back && api.identity(&replacement)? == id && api.signed(&key, "GET", "/api/identities/me", None)?.status == 401,
        back,
    );
    if !hermes && !live {
        drop(new_device);
        // Start before the adapter. Kill the relay once it has written to
        // the socket, then resume with an adapter that would answer a replay.
        let tmp = std::path::Path::new("/tmp").join(format!("relay-{}", fragment_devstack::random_hex(12)));
        std::fs::DirBuilder::new().mode(0o700).create(&tmp)?;
        let socket = tmp.join("bot");
        let post = |request: &str| api.signed(&owner, "POST", &format!("/api/f/{chat}/channels/chat"), Some(&json!({"id":request,"body":{"text":request,"to":[id]}})));
        ensure!(post("interrupted")?.status == 200, "ask while offline");
        let interrupted = Device(
            Command::new(std::env::current_exe()?.with_file_name("fragment-relay"))
                .args(["run", id])
                .env("FRAGMENT_RELAY_HOME", &home)
                .env("FRAGMENT_RELAY_SOCKET", &socket)
                .spawn()?,
        );
        ensure!(s.eventually(WAIT, || state().is_ok_and(|v| v["pending"]["phase"] == "Claim")), "offline socket retains claim");
        let listener = UnixListener::bind(&socket)?;
        listener.set_nonblocking(true)?;
        let mut incoming = None;
        ensure!(
            s.eventually(WAIT, || {
                incoming = listener.accept().ok();
                incoming.is_some()
            }),
            "adapter connected"
        );
        let mut stream = incoming.context("accepted")?.0;
        stream.set_read_timeout(Some(WAIT))?;
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes)?;
        let request: Value = serde_json::from_slice(&bytes)?;
        ensure!(request["message"] == "interrupted" && state()?["pending"]["phase"] == "Dispatched", "dispatch journaled");
        drop(interrupted);
        drop(listener);
        std::fs::remove_file(socket)?;
        std::fs::remove_dir(tmp)?;
        let _resumed = start(&["run", id])?;
        let turn = turn_of(name, chat, "chat", 6);
        let ended = || records(api, &owner, chat, "work").iter().any(|r| r["body"]["turn"] == turn && r["body"]["outcome"] == "error");
        ensure!(s.eventually(WAIT, ended) && delivered() == 2, "ambiguous delivery was not repeated");
        ensure!(post("after-restart")?.status == 200 && post("still-running")?.status == 200, "send more messages");
        s.ok("a crash after dispatch closes the turn once and the service keeps answering", s.eventually(WAIT, || delivered() == 4), delivered());
    }
    // Rotate the original key on this disposable node. The registry
    // requires one active key, so the last key needs a replacement first.
    ensure!(api.signed(&owner, "DELETE", &format!("{keys}/{id}"), None)?.status == 200, "retire the original key");
    b.click(&settings, &format!("{card} [data-refresh]"))?;
    let last = format!("{panel}?.innerText.includes('Pair another key') && !{panel}.querySelector('[data-disconnect]')");
    s.ok("the final signing key needs a replacement before it can be revoked", b.until(&settings, &last, WAIT), name);
    Ok(())
}

struct Device(Child);
impl Drop for Device {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
