//! A real local fleet and browser, with a loopback routine in place of
//! a paid bot. The routine has no Fragment credentials or access to a tab.
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::time::Duration;

use crate::api::{Api, Call, Reply};
use crate::{Need, Suite};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const WAIT: Duration = Duration::from_secs(30);
const TOKEN: &str = "fixture-only";

fn request(api: &Api, session: &str, method: &str, path: &str, body: Option<Value>) -> Result<Reply> {
    api.call(Call {
        method,
        url: format!("{}{path}", api.base),
        body: body.map(|v| v.to_string().into_bytes()),
        content_type: Some("application/json"),
        cookie: Some(format!("fragment_session={session}")),
        extra: vec![("origin", api.base.clone()), ("sec-fetch-site", "same-origin".into()), ("x-fragment-shell", "1".into())],
        ..Call::default()
    })
}

struct Challenge {
    turn: String,
    key: String,
}
impl Challenge {
    fn receive(s: &Suite, socket: &TcpListener, expected: &str) -> Result<Self> {
        let mut stream = None;
        ensure!(
            s.eventually(WAIT, || {
                stream = socket.accept().ok();
                stream.is_some()
            }),
            "webhook for {expected}"
        );
        let mut stream = stream.context("accepted")?.0;
        stream.set_read_timeout(Some(WAIT))?;
        let mut reader = BufReader::new(&stream);
        let mut len = None;
        let mut authorized = false;
        let mut line = String::new();
        reader.read_line(&mut line)?;
        ensure!(line.starts_with("POST /bot-test "), "routine endpoint");
        loop {
            line.clear();
            ensure!(reader.read_line(&mut line)? > 0, "routine headers");
            if line.trim().is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                if name.eq_ignore_ascii_case("content-length") {
                    len = Some(value.trim().parse::<usize>()?);
                }
                if name.eq_ignore_ascii_case("authorization") {
                    authorized = value.trim() == format!("Bearer {TOKEN}");
                }
                ensure!(!name.eq_ignore_ascii_case("cookie"), "no session to the bot");
            }
        }
        ensure!(authorized, "routine authorization");
        let mut bytes = vec![0; len.context("routine body size")?];
        reader.read_exact(&mut bytes)?;
        let v: Value = serde_json::from_slice(&bytes)?;
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")?;
        ensure!(v.as_object().is_some_and(|o| o.len() == 4) && v["kind"] == "fragment.chat.v2" && v["message"] == expected, "only the addressed text and challenge");
        let challenge = v["challenge"].as_str().context("challenge")?;
        let hash = |prefix: &str| hex::encode(Sha256::digest(format!("{prefix}:{challenge}")));
        let turn = hash("turn")[..32].to_owned();
        ensure!(v["check"] == turn[..8], "challenge checksum");
        Ok(Self { turn, key: hash("reply") })
    }
    fn reply(&self, api: &Api, callback: &str, text: &str) -> Result<u16> {
        Ok(api
            .call_without_secret(Call {
                method: "POST",
                url: callback.into(),
                body: Some(json!({"turn":self.turn,"text":text}).to_string().into_bytes()),
                content_type: Some("application/json"),
                extra: vec![("x-fragment-reply", self.key.clone())],
                ..Call::default()
            })?
            .status)
    }
}

pub fn cloud_bot(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section_by_name("cloud-bot", &[Need::Deployment, Need::Levers, Need::Fakes, Need::Node, Need::Chrome], "local webhook fixture") {
        return Ok(());
    }
    run(s, api, false)
}

pub fn with_finite(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section_by_name("cloud-bot-finite", &[Need::Deployment, Need::Levers, Need::Node, Need::Fakes, Need::Chrome, Need::Operator], "local routine with FiniteAgent") {
        return Ok(());
    }
    run(s, api, true)
}

fn run(s: &mut Suite, api: &Api, finite: bool) -> Result<()> {
    let session = api.sign_in(if finite { "operator@e2e.test" } else { "cloud-owner@e2e.test" })?;
    // The fixture's platform-operator permission follows its registered key.
    if finite {
        api.approve(&session, &s.operator)?;
    }
    ensure!((api.who(&session)?["platformAgents"] == true) == finite, "expected account type for pairing");
    let other = api.sign_in("cloud-visitor@e2e.test")?;
    let socket = TcpListener::bind("127.0.0.1:0")?;
    socket.set_nonblocking(true)?;
    let webhook = format!("http://{}/bot-test", socket.local_addr()?);
    let mut b = s.browser()?.context("Ardia")?;
    b.set_cookie(&format!("{}/", api.base), "fragment_session", &session)?;
    let settings = format!("{}/settings", api.base);
    let page = b.open(&settings)?;
    let shots = s.dir(if finite { "cloud-bot-finite" } else { "cloud-bot" });
    b.viewport(&page, 1280, 860, false)?;
    ensure!(b.until(&page, "document.querySelector('.cloud-add')?.textContent==='Connect Grok Bot'", WAIT), "cloud pairing is available without CLI login");
    b.click(&page, ".cloud-add")?;
    let submit = "#cloud-bot button[type=submit]";
    b.click(&page, submit)?;
    if !b.until(&page, "!!document.querySelector('#cloud-url')", WAIT) {
        anyhow::bail!("setup did not open: {}", b.eval(&page, "document.querySelector('#cloud-bot .form-error')?.textContent")?);
    }
    let prompt = b.eval(&page, "document.querySelector('#cloud-bot textarea').value")?;
    let text = prompt.as_str().context("setup prompt")?;
    let callback = text.split_whitespace().find(|v| v.starts_with(&api.base)).context("callback")?;
    let path = callback.strip_prefix(&api.base).and_then(|url| url.strip_suffix("reply")).context("reply URL")?;
    let agent = path.trim_end_matches('/').rsplit('/').next().context("agent")?;
    s.ok("the setup message contains a callback and no login or relay command", !text.contains(&session) && !text.contains("fragment-relay") && !text.contains(TOKEN), agent);
    let status = || request(api, &session, "GET", &format!("{path}status"), None);
    let action = |op: &str, v: Value| request(api, &session, "POST", &format!("{path}{op}"), Some(v));
    let bad = action("test", json!({"webhook":"https://example.com/bot","bearer":TOKEN}))?;
    let refused = request(api, &other, "GET", &format!("{path}status"), None)?;
    s.ok("the agent owner alone can connect, and arbitrary webhook hosts are rejected", bad.status == 400 && refused.status == 403, format!("{} {}", bad.status, refused.status));
    for (width, height, mobile) in [(1280, 860, false), (390, 844, true)] {
        b.viewport(&page, width, height, mobile)?;
        for theme in ["light", "dark"] {
            b.color_scheme(&page, theme)?;
            b.screenshot(&page, &shots.join(format!("setup-{width}-{theme}.png")))?;
        }
    }
    b.click(&page, "#cloud-url")?;
    b.type_text(&page, &webhook)?;
    b.click(&page, "#cloud-token")?;
    b.type_text(&page, &format!("Authorization: Bearer {TOKEN}"))?;
    b.click(&page, submit)?;
    let test = Challenge::receive(s, &socket, "Reply with CONNECTED")?;
    let state = status()?.body;
    ensure!(state["state"] == "testing" && !state.to_string().contains(TOKEN) && !state.to_string().contains(&webhook), "status contains no credentials");
    let attempt = state["attempt"].clone();
    let early = action("connect", json!({"attempt":attempt,"chat":"other--abcd"}))?;
    let wrong = Challenge { turn: test.turn.clone(), key: "0".repeat(64) };
    s.ok("an unverified routine cannot connect and a wrong proof is refused", early.status == 409 && wrong.reply(api, callback, "CONNECTED")? == 403, early.status);
    ensure!(test.reply(api, callback, "CONNECTED")? == 200, "test callback");
    ensure!(b.until(&page, "document.querySelector('#cloud-title')?.textContent.endsWith('responded')", WAIT), "review connection");
    s.ok("successful test waits for consent and cannot be replayed", status()?.body["state"] == "verified" && test.reply(api, callback, "CONNECTED")? == 403, agent);
    b.screenshot(&page, &shots.join("consent-390-dark.png"))?;
    b.click(&page, submit)?;
    if !b.until(&page, "document.querySelector('#cloud-title')?.textContent.endsWith('is connected')", WAIT) {
        anyhow::bail!("connect: {}", b.eval(&page, "document.querySelector('#cloud-bot .form-error')?.textContent")?);
    }
    let info = status()?.body;
    let chat = info["chat"].as_str().context("bound chat")?;
    let id = request(api, &session, "GET", &format!("/api/f/{agent}/status"), None)?.body["npub"].clone();
    b.click(&page, submit)?;
    ensure!(b.until(&page, &format!("document.querySelector('#frames iframe:not([hidden])')?.dataset.fragment === {}", json!(chat)), WAIT), "open connected chat");
    b.close(page)?;
    // Reloading home on an account with only a connected cloud bot must open
    // its chat cleanly without running first-run hosted agent setup.
    let home = b.open(&format!("{}/", api.base))?;
    b.viewport(&home, 1280, 860, false)?;
    ensure!(b.until(&home, &format!("document.querySelector('#frames iframe:not([hidden])')?.dataset.fragment === {}", json!(chat)), WAIT), "reloading home opens the connected chat");
    std::thread::sleep(Duration::from_secs(2));
    let computers = request(api, &session, "GET", "/api/computers", None)?;
    let no_computer = computers.body["computers"].as_array().is_some_and(|v| v.is_empty());
    let no_notice = b.eval(&home, "!document.body.innerText.includes('Setting up your agent') && !document.body.innerText.includes('Your agent could not start')")? == json!(true);
    s.ok("reloading home leaves the connected cloud bot off hosted onboarding", no_computer && no_notice && status()?.body["state"] == "connected", chat);
    b.close(home)?;
    let channel = format!("/api/f/{chat}/channels/chat");
    let post = |key: &str, body: Value| request(api, &session, "POST", &channel, Some(json!({"id":key,"body":body})));
    let answers = || -> Result<Vec<String>> {
        let chat = request(api, &session, "GET", &channel, None)?;
        Ok(chat.body["records"]
            .as_array()
            .context("chat records")?
            .iter()
            .filter(|r| r["principal"] == id && r["author"] == "agent")
            .filter_map(|r| r["body"]["text"].as_str().map(String::from))
            .collect())
    };
    ensure!(post("private", json!({"text":"private note"}))?.status == 200, "unaddressed message");
    ensure!(post("first", json!({"text":"first","to":[id]}))?.status == 200, "address the bot");
    let first = Challenge::receive(s, &socket, "first")?;
    ensure!(post("second", json!({"text":"second","to":[id]}))?.status == 200, "address it again");
    let second = Challenge::receive(s, &socket, "second")?;
    // Both webhook requests are in flight when the worker disappears.
    // A restart must preserve each proof and never re-send either request.
    s.crash()?;
    let restarted = s.start(false)?;
    ensure!(restarted.base == api.base, "same callback address after restart");
    let crossed = Challenge { turn: first.turn.clone(), key: second.key.clone() };
    ensure!(crossed.reply(api, callback, "wrong")? == 403, "bound reply");
    ensure!(second.reply(api, callback, TOKEN)? == 403, "a routine cannot publish its token");
    ensure!(second.reply(api, callback, "second response")? == 200 && first.reply(api, callback, "first response")? == 200, "out of order callbacks");
    ensure!(first.reply(api, callback, "duplicate")? == 403, "one answer per request");
    let received = s.eventually(WAIT, || answers().is_ok_and(|v| v.len() == 2 && v.iter().any(|s| s == "first response") && v.iter().any(|s| s == "second response")));
    let messages = request(api, &session, "GET", &channel, None)?.body;
    let records = messages["records"].as_array().context("messages after restart")?;
    let paired = ["first", "second"].iter().all(|key| {
        let seq = records.iter().find(|r| r["body"]["text"] == *key).and_then(|r| r["seq"].as_i64()).unwrap_or(-1);
        let turn = super::computers::turn_of(agent, chat, "chat", seq);
        records.iter().any(|r| r["principal"] == id && r["body"]["turn"] == turn && r["body"]["text"] == format!("{key} response"))
    });
    s.ok("with the tab closed and the worker restarted, both out-of-order answers land on their original turns once", received && paired, answers()?.len());
    // The ordinary account has used only its web session to this point.
    // Register keys for the collaborator fixture.
    let owner = if finite { s.operator.clone() } else { fragment_nip98::Keys::generate() };
    api.approve(&session, &owner)?;
    let (peer, peer_id) = if finite {
        let created = api.create_with(&owner, json!({"label":"finite","template":"agent","title":"Finite"}))?;
        let name = created.body["name"].as_str().context("FiniteAgent fragment")?;
        let hosted = api.signed(&owner, "PUT", &format!("/api/platform/agents/{name}"), None)?;
        (None, hosted.body["identity"].as_str().context("FiniteAgent identity")?.to_owned())
    } else {
        let (peer, id) = api.own_agent(&owner)?;
        (Some(peer), id)
    };
    let joined = api.signed(&owner, "PUT", &format!("/api/f/{chat}/members/{peer_id}"), Some(&json!({"role":"editor"})))?;
    ensure!(joined.status == 200, "add the owner's other agent");
    let handoff = "@grok Suggest a snack.";
    if let Some(peer) = peer {
        let ask = api.signed(&peer, "POST", &channel, Some(&json!({"id":"peer-ask","body":{"turn":"handoff","text":handoff}})))?;
        ensure!(ask.status == 200, "peer asks for a handoff");
    } else {
        // Script only its model. FiniteAgent itself reads and posts the handoff.
        s.ai.say_next(&[handoff]);
        ensure!(post("ask-finite", json!({"text":"Ask Grok to suggest a snack.","to":[peer_id]}))?.status == 200, "ask FiniteAgent");
    }
    let peer_call = Challenge::receive(s, &socket, handoff)?;
    if finite {
        s.ai.clear_script();
    }
    ensure!(peer_call.reply(api, callback, "Moon pies")? == 200, "reply to the peer");
    let handed = s.eventually(WAIT, || answers().is_ok_and(|v| v.len() == 3 && v[2] == "Moon pies"));
    s.ok("a signed mention from the owner's other agent gets one reply in the chat", handed, answers()?.len());
    if finite {
        let view = b.open(&api.site_url(chat, "__signin?return=/"))?;
        b.viewport(&view, 1280, 860, false)?;
        ensure!(b.until(&view, "document.body.innerText.includes('Moon pies')", WAIT), "the handoff is visible in chat");
        b.screenshot(&view, &shots.join("handoff-1280.png"))?;
        b.close(view)?;
    }
    let work = || -> Result<Vec<Value>> {
        let w = request(api, &session, "GET", &format!("/api/f/{chat}/channels/work"), None)?;
        Ok(w.body["records"].as_array().context("work records")?.clone())
    };
    let stopped = |turn: &str| work().is_ok_and(|v| v.iter().any(|r| r["body"]["turn"] == turn && r["body"]["outcome"] == "stopped"));
    ensure!(post("stop-me", json!({"text":"stop me","to":[id]}))?.status == 200, "ask before Stop");
    let cancelled = Challenge::receive(s, &socket, "stop me")?;
    let turn = work()?.last().context("start record")?["body"]["turn"].as_str().context("turn")?.to_owned();
    ensure!(post(&format!("stop:{turn}"), json!({"kind":"stop","turn":turn}))?.status == 200, "stop in chat");
    let closed = s.eventually(WAIT, || stopped(&turn));
    s.ok("Stop closes the turn and revokes its reply", closed && cancelled.reply(api, callback, "too late")? == 403, &turn);
    ensure!(post("pending", json!({"text":"pending","to":[id]}))?.status == 200, "request before disconnect");
    let pending = Challenge::receive(s, &socket, "pending")?;
    let pending_turn = work()?.last().context("pending start")?["body"]["turn"].as_str().context("pending turn")?.to_owned();
    let files = json!({"key":"changed","message":"Update agent file","files":[{"path":"agent.json","text":"{}"}]});
    ensure!(request(api, &session, "POST", &format!("/api/f/{agent}/files"), Some(files))?.status == 200, "change the editable file");
    let page = b.open(&settings)?;
    b.viewport(&page, 1280, 860, false)?;
    let card = ".agent-setting [data-cloud-disconnect]";
    ensure!(b.until(&page, &format!("!!document.querySelector('{}')", card), WAIT), "connected after reload");
    s.ok("editing agent.json cannot hide Disconnect", status()?.body["state"] == "connected", agent);
    b.eval(&page, "(document.querySelector('[data-cloud-disconnect]').closest('section').scrollIntoView({block:'start',behavior:'instant'}),true)")?;
    b.screenshot(&page, &shots.join("connected-1280.png"))?;
    b.click(&page, card)?;
    b.click(&page, "[data-cloud-confirm]")?;
    ensure!(b.until(&page, "!!document.querySelector('[data-cloud-pair]')", WAIT), "disconnect in Settings");
    let closed = s.eventually(WAIT, || stopped(&pending_turn));
    s.ok(
        "disconnect closes pending work, rejects late replies and leaves the chat intact",
        closed && pending.reply(api, callback, "late")? == 403 && status()?.body["state"] == "disconnected" && answers()?.len() == 3,
        agent,
    );
    Ok(())
}
