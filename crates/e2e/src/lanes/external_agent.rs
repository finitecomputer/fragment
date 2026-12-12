//! An opt-in experiment. A local adapter can answer as an agent of its
//! own in an ordinary chat. Only the text addressed to it and a turn id
//! leave this disposable node. With no adapter, replies are local.
//!
//! Run with --only external-agent for FiniteAgent or --only
//! external-agent-hermes for the Hermes image. Both use a scripted
//! model for the collaborator. Set FRAGMENT_E2E_EXTERNAL_SOCKET to a
//! private Unix socket to answer the two test messages externally.

use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::time::Duration;

use anyhow::{ensure, Context, Result};
use fragment_nip98::Keys;
use serde_json::{json, Value};

use super::computers::turn_of;
use super::faces;
use super::jobs::records;
use crate::api::Api;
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
    let owner_id = api.identity(&owner)?;

    // Give the agent fragment its own identity, then detach it before
    // joining any chat. No platform runtime answers on its behalf.
    let made = api.create_with(&owner, json!({"label":"grok","template":"agent","title":"Grok"}))?;
    let name = made.body["name"].as_str().context("agent fragment")?;
    let host = format!("/api/platform/agents/{name}");
    let assigned = api.signed(&owner, "PUT", &host, None)?;
    let id = assigned.body["identity"].as_str().context("agent identity")?;
    ensure!(api.signed(&owner, "DELETE", &host, None)?.status == 200, "detach platform host");
    let runtime = |agent: &str, value: &str| -> Result<()> {
        let files = json!({"key":"runtime", "message":"Set runtime", "files":[{"path":"agent.json","text":json!({"runtime":value}).to_string()}]});
        ensure!(api.signed(&owner, "POST", &format!("/api/f/{agent}/files"), Some(&files))?.status == 200, "set {value} runtime");
        Ok(())
    };
    runtime(name, "external")?;
    let avatar = faces::blue();
    let (pictured, _) = faces::set_face(api, &owner, name, None, Some(Some(&avatar)), None)?;
    ensure!(pictured.status == 200, "set agent picture");

    let key = Keys::generate();
    let keys = format!("/api/identities/{id}/keys");
    let proof = api.proof(&key, "POST", &keys, &owner);
    let added = api.signed(&owner, "POST", &keys, Some(&json!({"proof":proof})))?;
    ensure!(added.status == 200 && api.identity(&key)? == id, "agent signing key: {}", added.status);
    let made = api.create_with(&owner, json!({"label":"grok-chat","template":"chat","title":"Grok","agent":id}))?;
    let chat = made.body["name"].as_str().context("private chat")?;
    let picture = faces::picture_path(id, &avatar);
    let pictured = s.eventually(WAIT, || faces::row(api, &owner, name)["picture"] == picture);
    s.ok("the detached agent keeps its own face", pictured, name);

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
    let relay = Relay { api, key: &key, id, name, chat, owner: &owner_id, peer: &peer, life: fragment_devstack::random_hex(16) };

    let mut b = s.browser()?.context("a browser for the chat")?;
    b.set_cookie(&format!("{}/", api.base), "fragment_session", &session)?;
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
    ensure!(relay.answer(ask)?, "a reply to the mention");
    ensure!(!relay.answer(ask)?, "a replay starts nothing");
    let restarted = Relay { life: fragment_devstack::random_hex(16), ..relay };
    ensure!(!restarted.answer(ask)?, "a restart cannot reclaim a turn");
    let messages = records(api, &owner, chat, "chat");
    let reply = messages.iter().find(|r| r["principal"] == id).context("signed reply")?;
    s.ok("a real @mention gets one reply from the agent, including after replay", messages.len() == 2 && reply["author"] == "agent" && !relay.answer(reply)?, messages.len());
    ensure!(b.until(&page, "!!document.querySelector('.msg.agent .md')", WAIT), "agent reply drawn");
    let joined = api.signed(&owner, "PUT", &format!("/api/f/{chat}/members/{peer}"), Some(&json!({"role":"editor"})))?;
    ensure!(joined.status == 200, "add collaborator");
    // Only the peer's model is scripted. Its runtime must actually read
    // the owner's request and publish the hand-off as its own identity.
    s.ai.say_next(&[HANDOFF]);
    let question = json!({"text":"Ask Grok for an opening night snack.", "to":[peer]});
    let r = api.signed(&owner, "POST", &format!("/api/f/{chat}/channels/chat"), Some(&json!({"id":"ask-peer","body":question})))?;
    ensure!(r.status == 200 && !relay.answer(&r.body["record"])?, "leave the peer's question alone");
    let addressed = || records(api, &key, chat, "chat").into_iter().find(|r| r["principal"] == peer && r["body"]["text"] == HANDOFF);
    let asked = s.eventually(Duration::from_secs(if hermes { 300 } else { 60 }), || addressed().is_some());
    s.ai.clear_script();
    ensure!(asked, "the other agent asked Grok");
    let handoff = addressed().context("peer's signed hand-off")?;
    ensure!(relay.answer(&handoff)?, "answer the hand-off");
    let messages = records(api, &owner, chat, "chat");
    let replies = messages.iter().filter(|r| r["principal"] == id).count();
    s.ok("the second agent can ask Grok and gets a single answer in the same chat", replies == 2 && messages.len() == 5 && messages[4]["body"].get("to").is_none(), messages.len());
    ensure!(b.until(&page, "document.querySelectorAll('.msg.agent .md').length >= 3", WAIT), "conversation drawn");
    let shots = s.dir(if hermes { HERMES } else { "external-agent" });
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
    let replacement = Keys::generate();
    let proof = api.proof(&replacement, "POST", &keys, &owner);
    ensure!(api.signed(&owner, "POST", &keys, Some(&json!({"proof":proof})))?.status == 200, "pair again");
    b.click(&settings, &format!("{card} [data-refresh]"))?;
    let back = b.until(&settings, &authorized, WAIT);
    s.ok(
        "a new key reconnects the same agent without reviving the old key",
        back && api.identity(&replacement)? == id && api.signed(&key, "GET", "/api/identities/me", None)?.status == 401,
        back,
    );
    // Rotate the original key on this disposable node. The registry
    // requires one active key, so the last key needs a replacement first.
    ensure!(api.signed(&owner, "DELETE", &format!("{keys}/{id}"), None)?.status == 200, "retire the original key");
    b.click(&settings, &format!("{card} [data-refresh]"))?;
    let last = format!("{panel}?.innerText.includes('Pair another key') && !{panel}.querySelector('[data-disconnect]')");
    s.ok("the final signing key needs a replacement before it can be revoked", b.until(&settings, &last, WAIT), name);
    Ok(())
}

struct Relay<'a> {
    api: &'a Api,
    key: &'a Keys,
    id: &'a str,
    name: &'a str,
    chat: &'a str,
    owner: &'a str,
    peer: &'a str,
    life: String,
}

impl Relay<'_> {
    fn post(&self, channel: &str, id: &str, body: Value) -> Result<bool> {
        let path = format!("/api/f/{}/channels/{channel}", self.chat);
        let r = self.api.signed(self.key, "POST", &path, Some(&json!({"id":id,"body":body})))?;
        if r.status == 409 && channel == "work" && body["kind"] == "turn.start" {
            return Ok(false); // a different process already claimed this turn
        }
        ensure!(r.status == 200, "posting {channel}: {}", r.status);
        Ok(r.body["replayed"] == false)
    }

    fn answer(&self, r: &Value) -> Result<bool> {
        let body = &r["body"];
        if r["channel"] != "chat" || r["kind"] != "message" || body.get("kind").is_some_and(|k| k != "message") || body.get("heard").is_some() {
            return Ok(false);
        }
        let Some(text) = body["text"].as_str().filter(|t| !t.trim().is_empty()) else { return Ok(false) };
        let to_me = body["to"] == json!([self.id]);
        let direct = r["principal"] == self.owner && r["author"] == "person" && to_me;
        // FiniteAgent writes the mention in text. As in the composer,
        // an explicit recipient always takes precedence over the words.
        let handed = r["principal"] == self.peer
            && r["author"] == "agent"
            && body["turn"].is_string()
            && body["interim"] != true
            && (to_me || (body.get("to").is_none() && fragment_core::heard::mentions(text) == ["grok"]));
        if !direct && !handed {
            return Ok(false);
        }
        let seq = r["seq"].as_i64().context("chat sequence")?;
        let turn = turn_of(self.name, self.chat, "chat", seq);
        let cause = json!({"fragment":self.chat,"channel":"chat","seq":seq});
        let start = json!({"kind":"turn.start","agent":self.id,"turn":turn,"asker":r["principal"],"cause":cause,"life":self.life});
        if !self.post("work", &format!("wk:{turn}:start"), start)? {
            return Ok(false);
        }
        let sent = answer(&turn, text).and_then(|reply| self.post("chat", &format!("rp:{turn}:1"), json!({"text":reply,"turn":turn})));
        let outcome = if sent.is_ok() { "idle" } else { "error" };
        self.post("work", &format!("wk:{turn}:end"), json!({"kind":"turn.end","turn":turn,"outcome":outcome}))?;
        sent
    }
}

// FRAGMENT_E2E_EXTERNAL_SOCKET names a trusted local adapter. One JSON
// request and reply per connection, each delimited by EOF. The adapter
// cannot choose a destination, identity, hand-off or record type.
fn answer(turn: &str, text: &str) -> Result<String> {
    let Some(path) = std::env::var_os("FRAGMENT_E2E_EXTERNAL_SOCKET") else {
        return Ok(format!("Test reply to {text}"));
    };
    exchange(UnixStream::connect(path)?, turn, text)
}

fn exchange(mut socket: UnixStream, turn: &str, text: &str) -> Result<String> {
    socket.set_write_timeout(Some(WAIT))?;
    socket.set_read_timeout(Some(Duration::from_secs(360)))?;
    socket.write_all(&serde_json::to_vec(&json!({"turn":turn,"message":text}))?)?;
    socket.shutdown(Shutdown::Write)?;
    let max = fragment_proto::limits::RECORD_BODY_MAX_BYTES;
    let mut bytes = Vec::new();
    socket.take(max as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= max, "reply exceeds record size");
    ensure!(!bytes.is_empty(), "adapter closed before answering");
    let reply: Value = serde_json::from_slice(&bytes)?;
    ensure!(reply["turn"] == turn, "unexpected reply turn");
    ensure!(reply.get("error").is_none(), "external delivery failed. Check the adapter log");
    let text = reply["text"].as_str().filter(|t| !t.trim().is_empty()).context("empty reply")?;
    // docs/chat-records.md, "An agent's reply".
    ensure!(text.len() <= 56 * 1024, "reply text too long");
    Ok(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(reply: Value) -> Result<String> {
        let (client, mut adapter) = UnixStream::pair()?;
        adapter.write_all(&serde_json::to_vec(&reply)?)?;
        adapter.shutdown(Shutdown::Write)?;
        let result = exchange(client, "first", "a question");
        let received: Value = serde_json::from_reader(adapter)?;
        assert_eq!(received, json!({"turn":"first","message":"a question"}));
        result
    }

    #[test]
    fn only_the_answer_text_crosses_back() {
        let reply = json!({"turn":"first","text":"an answer","to":["someone"],"kind":"command","command":"stop"});
        assert_eq!(ask(reply).unwrap(), "an answer");
    }

    #[test]
    fn no_mismatched_or_unusable_reply() {
        for reply in [
            json!({"turn":"first","error":"failed","text":"ignore"}),
            json!({"turn":"late","text":"an answer"}),
            json!({"turn":"first","text":" "}),
            json!({"turn":"first","text":42}),
        ] {
            assert!(ask(reply).is_err());
        }
    }
}
