//! The platform host (docs/cloudflare-v1.md, decision 15; cell/src/
//! finite_agent.rs): an operator puts an agent of theirs on the platform,
//! which needs no computer. Added to a chat, it answers what is for it,
//! with the records a computer's agent writes (docs/chat-records.md): its
//! claim, its reply drafted then posted, and its end; what is for someone
//! else starts nothing. Anyone else is refused. The shell's reads say who
//! may choose it and where an agent runs. Taken off the platform it
//! answers nothing, and put back it answers again. Its tools read what
//! its owner may, as them: their brain searched and described, and
//! someone else's refused. Its owner's skills give it the web's tools: a
//! search goes to its vendor with the operator's key, is charged to its
//! owner, and on someone else's ask reaches no vendor unless its owner
//! lends their credit. In the shell, an operator's New agent offers
//! it, and one made so needs no computer, answers in its own chat, and
//! leaves the roster when removed. Valid and invalid.

use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use fragment_nip98::Keys;
use serde_json::{json, Value};

use super::computers::{turn_of, work_of, QUEUE_DRAIN};
use super::credentials::charge_for;
use super::jobs::records;
use super::ledger::{charged, entries, usage};
use crate::api::Api;
use crate::{Need, Suite};

/// How long a turn on the platform may take to end: a wake, the alarm,
/// and the scripted model's reply.
const TURN_WITHIN: Duration = Duration::from_secs(60);

pub fn platform_agents(s: &mut Suite, api: &Api) -> Result<()> {
    // the operator's key; the scripted model, whose echo the reply carries
    if !s.section_using("platform-agents", &[Need::Deployment, Need::Operator, Need::Fakes, Need::Chrome], &[]) {
        return Ok(());
    }
    let op_session = api.sign_in("operator@e2e.test")?;
    let _ = api.approve(&op_session, &s.operator);
    let op = s.operator.clone();
    let op_id = api.identity(&op)?;
    let put = |keys: &Keys, agent: &str| api.signed(keys, "PUT", &format!("/api/platform/agents/{agent}"), None);

    let made = api.create_with(&op, json!({ "label": "plat", "template": "agent", "title": "Juniper" }))?;
    let agent = made.body["name"].as_str().context("the agent's name")?.to_string();
    let ivy = api.person()?;
    let theirs = api.create_with(&ivy, json!({ "label": "plat-ivy", "template": "agent", "title": "Wren" }))?;
    let their_agent = theirs.body["name"].as_str().context("their agent's name")?.to_string();

    // ---- who may put one there
    let refused = put(&ivy, &their_agent)?;
    s.ok("a person who is no operator puts no agent on the platform (403)", refused.status == 403, &refused);
    let not_theirs = put(&op, &their_agent)?;
    s.ok("an operator puts no one else's agent there (403)", not_theirs.status == 403, &not_theirs);
    let on = put(&op, &agent)?;
    let identity = on.body["identity"].as_str().unwrap_or("").to_string();
    s.ok(
        "an operator puts their own agent on the platform: its host the platform, its identity an npub",
        on.status == 200 && on.body["host"] == "platform" && on.body["agent"] == agent.as_str() && fragment_core::npub::is_identity(&identity),
        &on,
    );
    let again = put(&op, &agent)?;
    s.ok("put there again, it is as it was", again.status == 200 && again.body["identity"] == identity.as_str(), &again);

    // ---- what the shell reads: who may choose it, and where an agent runs
    let me_op = api.signed(&op, "GET", "/api/identities/me", None)?;
    let me_ivy = api.signed(&ivy, "GET", "/api/identities/me", None)?;
    s.ok(
        "an operator is told they may put an agent on the platform, and no one else is told anything",
        me_op.body["platformAgents"] == true && me_ivy.status == 200 && me_ivy.body.get("platformAgents").is_none(),
        json!({ "operator": me_op.body.get("platformAgents"), "other": me_ivy.body.get("platformAgents") }),
    );
    let where_ = |keys: &Keys, agent: &str| api.signed(keys, "GET", &format!("/api/platform/agents/{agent}"), None);
    let read = where_(&op, &agent)?;
    s.ok("where it runs reads back: the platform, as its identity", read.status == 200 && read.body["host"] == "platform" && read.body["identity"] == identity.as_str(), &read);
    let theirs_read = where_(&op, &their_agent)?;
    s.ok("where someone else's agent runs is not an operator's to read (403)", theirs_read.status == 403, &theirs_read);

    // ---- a chat with it: what is for it is answered, and nothing else
    let chat = api.create_with(&op, json!({ "label": "plat-chat", "template": "chat", "title": "Platform" }))?;
    let chat = chat.body["name"].as_str().context("the chat's name")?.to_string();
    let joined = api.signed(&op, "PUT", &format!("/api/f/{chat}/members/{identity}"), Some(&json!({ "role": "editor" })))?;
    anyhow::ensure!(joined.status == 200, "the agent into its chat: {joined}");
    let ivy_id = api.identity(&ivy)?;
    let say = |id: &str, body: Value| -> Result<i64> {
        let r = api.signed(&op, "POST", &format!("/api/f/{chat}/channels/chat"), Some(&json!({ "id": id, "body": body })))?;
        anyhow::ensure!(r.status == 200, "the message {id}: {r}");
        r.body["record"]["seq"].as_i64().context("a post answers its record's seq")
    };
    let elsewhere = say("plat-1", json!({ "text": "this is for Ivy", "to": [ivy_id] }))?;
    let asked = say("plat-2", json!({ "text": "hello from the platform lane" }))?;
    let turn = turn_of(&agent, &chat, "chat", asked);
    let work = ended(api, &op, &chat, &turn);
    let start = work.iter().map(|r| r["body"].clone()).find(|b| b["kind"] == "turn.start").unwrap_or(Value::Null);
    let end = work.iter().map(|r| r["body"].clone()).find(|b| b["kind"] == "turn.end").unwrap_or(Value::Null);
    let life = start["life"].as_str().unwrap_or("");
    s.ok(
        "its turn is claimed as a computer's agent's is: its asker, its identity, its cause and its life",
        start["asker"] == op_id.as_str()
            && start["agent"] == identity.as_str()
            && start["cause"] == json!({ "fragment": chat, "channel": "chat", "seq": asked })
            && life.len() == 32
            && life.bytes().all(|b| b.is_ascii_hexdigit())
            && start.get("code").is_none(),
        json!(work),
    );
    let chat_recs = records(api, &op, &chat, "chat");
    let reply = chat_recs.iter().find(|r| r["principal"] == identity.as_str() && r["body"]["turn"] == turn.as_str()).cloned().unwrap_or(Value::Null);
    s.ok(
        "it answers in the chat as itself, its reply naming its turn, and the turn ends idle",
        end["outcome"] == "idle" && reply["body"]["text"].as_str().is_some_and(|t| t.contains("hello from the platform lane")),
        json!({ "reply": reply, "end": end }),
    );

    // ---- taken off, it answers nothing; put back, it answers again
    let off = api.signed(&op, "DELETE", &format!("/api/platform/agents/{agent}"), None)?;
    let gone = where_(&op, &agent)?;
    s.ok(
        "its operator takes it off the platform, and it reads so",
        off.status == 200 && off.body["host"].is_null() && gone.status == 200 && gone.body["host"].is_null() && gone.body.get("identity").is_none(),
        json!({ "off": off.body, "read": gone.body }),
    );
    let unheard = say("plat-3", json!({ "text": "anyone there?" }))?;
    // its record's wake found it off before it is put back
    std::thread::sleep(QUEUE_DRAIN);
    let back = put(&op, &agent)?;
    let heard = say("plat-4", json!({ "text": "back again" }))?;
    let later = turn_of(&agent, &chat, "chat", heard);
    let work = ended(api, &op, &chat, &later);
    s.ok(
        "put back, the same agent answers the next message",
        back.status == 200 && back.body["identity"] == identity.as_str() && work.iter().any(|r| r["body"]["kind"] == "turn.end" && r["body"]["outcome"] == "idle"),
        json!({ "back": back.body, "work": work }),
    );
    // turns run oldest first: those before its last are all heard by now
    let all_work = records(api, &op, &chat, "work");
    let started: Vec<&str> = all_work.iter().filter(|r| r["body"]["kind"] == "turn.start").filter_map(|r| r["body"]["turn"].as_str()).collect();
    s.ok(
        "only the two messages for it started turns: not one for someone else, its own replies, or one sent while it was off",
        started == [turn.as_str(), later.as_str()] && ![elsewhere, unheard].iter().any(|seq| started.contains(&turn_of(&agent, &chat, "chat", *seq).as_str())),
        json!(all_work),
    );

    // ---- its tools: asked in a chat, it reads what its owner may, as
    // them (their role, at most an editor's), and nothing else
    let brain = api.create_with(&op, json!({ "label": "plat-bees", "template": "brain", "title": "Bees" }))?;
    let brain = brain.body["name"].as_str().context("the brain's name")?.to_string();
    let note = json!({ "source": "hives/queen.md", "revision": "r1", "title": "Queen", "sections": [{ "id": "s0", "text": "Mark the queen with a dot of paint each spring." }] });
    let indexed = api.signed(&op, "POST", &format!("/api/f/{brain}/search/upsert"), Some(&note))?;
    anyhow::ensure!(indexed.status == 200, "the brain's note indexed: {indexed}");
    // the scripted model calls the tool a message names, then quotes its
    // answer's first line
    s.ai.transcripts(true);
    let called_in = |place: &str, who: &Keys, id: &str, tool: &str, args: Value| -> Result<(String, Vec<Value>)> {
        let r = api.signed(who, "POST", &format!("/api/f/{place}/channels/chat"), Some(&json!({ "id": id, "body": { "text": format!("call: {tool} {args}") } })))?;
        anyhow::ensure!(r.status == 200, "the message {id}: {r}");
        let turn = turn_of(&agent, place, "chat", r.body["record"]["seq"].as_i64().context("a post answers its record's seq")?);
        let work = ended(api, &op, place, &turn);
        let reply = records(api, &op, place, "chat").into_iter().find(|r| r["principal"] == identity.as_str() && r["body"]["turn"] == turn.as_str());
        Ok((reply.and_then(|r| r["body"]["text"].as_str().map(str::to_string)).unwrap_or_default(), work))
    };
    let called = |id: &str, tool: &str, args: Value| called_in(&chat, &op, id, tool, args);
    let (found, work) = called("plat-5", "fragment-search", json!({ "q": "queen paint", "in": [brain] }))?;
    s.ok(
        "asked in a chat, it searches its owner's brain as them, and answers with what it found",
        found.starts_with(&format!("scripted: the tool ran: 1. {brain} hives/queen.md #s0")) && work.iter().any(|r| r["body"]["kind"] == "turn.end" && r["body"]["outcome"] == "idle"),
        json!({ "reply": found, "work": work }),
    );
    let (described, _) = called("plat-6", "fragment-describe", json!({ "fragment": brain }))?;
    s.ok(
        "it reads its owner's brain with their role, at most an editor's",
        described == format!("scripted: the tool ran: {brain}: a brain \"Bees\", its visibility link, your role editor."),
        json!({ "reply": described }),
    );
    let (refused, _) = called("plat-7", "fragment-describe", json!({ "fragment": their_agent }))?;
    s.ok(
        "a fragment its owner may not read is refused, and it says so",
        refused.starts_with(&format!("scripted: the tool ran: Get /api/f/{their_agent}/status?for=")) && refused.contains(": 403 "),
        json!({ "reply": refused }),
    );

    // ---- the web's tools, its owner's skills': a vendor's call through
    // the operator's key for its host, charged to its owner as they lend it
    let before = s.upstream.seen().len();
    let (unskilled, _) = called("plat-8", "web-search", json!({ "query": "queen marking colours" }))?;
    let unskilled_unsent = s.upstream.seen().len() == before;
    let skills = api.create_with(&op, json!({ "label": "skills", "template": "skills", "title": "Skills" }))?;
    anyhow::ensure!(skills.status == 200, "its owner's skills: {skills}");
    let before = s.upstream.seen().len();
    let (searched, work) = called("plat-9", "web-search", json!({ "query": "queen marking colours" }))?;
    let seen = s.upstream.seen();
    let sent = seen.get(before).cloned().unwrap_or(Value::Null);
    s.ok(
        "its owner's skills give it the web's tools: a search goes to the vendor's host with the operator's key and the skill's fixed fields, nothing of the platform's, the key hidden in what it reads",
        !unskilled.starts_with("scripted: the tool ran: ")
            && unskilled_unsent
            && seen.len() == before + 1
            && sent["host"] == "api.firecrawl.dev"
            && sent["method"] == "POST"
            && sent["path"] == "/v2/search"
            && sent["auth"]["authorization"] == "Bearer fc-e2e-631b"
            && sent["agent"].is_null()
            && sent["body"].as_str().and_then(|b| serde_json::from_str::<Value>(b).ok()) == Some(json!({ "query": "queen marking colours", "limit": 5 }))
            && searched.starts_with("scripted: the tool ran: ")
            && searched.contains("{{firecrawl}}")
            && !searched.contains("fc-e2e-631b")
            && work.iter().any(|r| r["body"]["kind"] == "turn.end" && r["body"]["outcome"] == "idle"),
        json!({ "without": unskilled, "sent": sent, "reply": searched }),
    );
    let credits = fragment_fakes::upstream::FIRECRAWL_SEARCH_CREDITS;
    let rows = || entries(api, &op_id, "key:platform:");
    let settled = s.eventually(Duration::from_secs(20), || rows().iter().any(|r| charged(r).is_some()));
    let rows = rows();
    let charge = charge_for("firecrawl:credit", credits as i64);
    s.ok(
        "the search is charged to its owner's ledger: the credits its answer says, as their agent's, on no computer",
        settled
            && rows.len() == 1
            && *usage(&rows[0]) == json!({ "kind": "key", "key": "firecrawl:credit", "units": credits })
            && rows[0]["entry"]["row"]["agent"] == identity.as_str()
            && rows[0]["entry"]["row"]["computer"].is_null()
            && charged(&rows[0]) == Some(charge),
        json!({ "charge": charge, "rows": rows }),
    );
    // someone else's ask, in a chat of theirs (in its owner's own, anyone's
    // ask is its owner's: FIN-896), spends its owner's credit only as they
    // lend it there
    let hers = api.create_with(&ivy, json!({ "label": "plat-ivy-chat", "template": "chat", "title": "Ivy's" }))?;
    let hers = hers.body["name"].as_str().context("Ivy's chat's name")?.to_string();
    let shared = api.share(&hers, &op_id, "editor")?;
    // the agent in her chat itself, as a lever leaves one (a membership
    // from before decision 64, as the computers lane's Ben's chat has)
    let joined = api.share(&hers, &identity, "editor")?;
    let unlent = api.signed(&op, "PUT", &format!("/api/f/{hers}/members/{identity}/lend"), Some(&json!({ "spend": false, "accounts": false })))?;
    let before = s.upstream.seen().len();
    let (asked, _) = called_in(&hers, &ivy, "plat-10", "web-search", json!({ "query": "swarm season" }))?;
    let unreached = s.upstream.seen().len() == before;
    let card = records(api, &op, &hers, "work").into_iter().rev().find(|r| r["author"] == "platform" && r["body"]["kind"] == "ask").unwrap_or(Value::Null);
    s.ok(
        "on someone else's ask in their chat, its owner's credit not lent there, the search reaches no vendor, charges nothing, and asks its owner on a card",
        shared.status == 200
            && joined.status == 200
            && unlent.status == 200
            && unreached
            && asked.contains(": 403 ")
            && asked.contains("Asked your owner, on a card in the chat")
            && card["body"]["asks"] == op_id.as_str()
            && card["body"]["asker"] == ivy_id.as_str()
            && entries(api, &op_id, "key:platform:").len() == 1,
        json!({ "reply": asked, "card": card, "shared": shared.status, "joined": joined.status, "unlent": unlent.status }),
    );
    s.ai.transcripts(false);
    shell_ui(s, api, &op, &op_session, &agent)?;
    let off = api.signed(&op, "DELETE", &format!("/api/platform/agents/{agent}"), None)?;
    anyhow::ensure!(off.status == 200, "taken off at the end: {off}");
    Ok(())
}

/// The operator's shell: Settings lists their agent on the platform (no
/// computer lists it), New agent offers Hermes, Claude Code and FiniteAgent,
/// and one made with FiniteAgent runs on the platform, no computer made for
/// it, and answers in its own chat. Shot at a desktop's width and a
/// phone's, light and dark.
fn shell_ui(s: &mut Suite, api: &Api, op: &Keys, session: &str, juniper: &str) -> Result<()> {
    let wait = Duration::from_secs(30);
    let Some(mut b) = s.browser()? else {
        s.ok("Chrome is installed for the platform-agents lane (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let shots = s.dir("platform-agents");
    b.set_cookie(&format!("{}/", api.base), "fragment_session", session)?;
    let page = b.open(&format!("{}/settings", api.base))?;
    b.viewport(&page, 1280, 900, false)?;
    let card = js(&format!("#settings-page [data-agent-face=\"{juniper}\"]"));
    let listed = b.until(&page, &format!("!!document.querySelector({card}) && !!document.querySelector('#settings-page .agent-add-open')"), wait);
    b.click(&page, "#settings-page .agent-add-open")?;
    let opened = b.until(&page, "document.getElementById('new-agent')?.open === true", wait);
    let runs = b.eval(&page, "[...document.querySelectorAll('#new-agent .agent-add-runtime option')].map((o) => [o.value, o.textContent])")?;
    b.eval(&page, &fill("#new-agent .agent-add-name", "Rowan"))?;
    b.eval(&page, "(() => { const r = document.querySelector('#new-agent .agent-add-runtime'); if (!r) return false; r.value = 'finite'; r.dispatchEvent(new Event('change', { bubbles: true })); return true; })()")?;
    let _ = b.screenshot(&page, &shots.join("new-agent-1280.png"));
    b.viewport(&page, 390, 844, true)?;
    let _ = b.screenshot(&page, &shots.join("new-agent-390.png"));
    b.viewport(&page, 1280, 900, false)?;
    s.ok(
        "an operator's Settings lists their agent on the platform, and New agent offers Hermes, Claude Code and FiniteAgent",
        listed && opened && runs == json!([["hermes", "Hermes"], ["claude", "Claude Code"], ["finite", "FiniteAgent"]]),
        json!({ "listed": listed, "opened": opened, "runs": runs }),
    );
    b.eval(&page, "(document.querySelector('#new-agent .agent-add')?.requestSubmit(), true)")?;

    // made: on the platform, its runtime named, no computer for it, its own chat
    let mut agent = String::new();
    let made = s.eventually(Duration::from_secs(60), || own_labelled(api, op, "rowan").map(|a| agent = a).is_ok());
    let hosted = made && s.eventually(Duration::from_secs(60), || api.signed(op, "GET", &format!("/api/platform/agents/{agent}"), None).is_ok_and(|r| r.body["host"] == "platform"));
    let mut chat = String::new();
    let chat_made = s.eventually(wait, || own_labelled(api, op, "rowan-chat").map(|c| chat = c).is_ok());
    let identity = api.signed(op, "GET", &format!("/api/platform/agents/{agent}"), None)?.body["identity"].as_str().unwrap_or("").to_string();
    let joined = chat_made && s.eventually(wait, || api.signed(op, "GET", &format!("/api/f/{chat}/members"), None).is_ok_and(|r| r.body["members"].as_array().is_some_and(|m| m.iter().any(|m| m["principal"] == identity.as_str()))));
    let runtime = api.signed(op, "GET", &format!("/api/f/{agent}/file?path=agent.json"), None).ok().and_then(|r| serde_json::from_str::<Value>(&r.text).ok()).map(|j| j["runtime"].clone());
    let computers = api.signed(op, "GET", "/api/computers", None)?;
    let shown = chat_made && b.until(&page, &format!("!document.getElementById('new-agent')?.open && location.pathname === '/' && [...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden)?.dataset.fragment === {}", js(&chat)), wait);

    // it answers in its chat, as the page shows
    let seq = api.signed(op, "POST", &format!("/api/f/{chat}/channels/chat"), Some(&json!({ "id": "plat-ui-1", "body": { "text": "hello Rowan" } })))?.body["record"]["seq"].as_i64().unwrap_or(0);
    let turn = turn_of(&agent, &chat, "chat", seq);
    let work = ended(api, op, &chat, &turn);
    let drawn = s.eventually(wait, || b.eval_in_frame(&page, &chat, "[...document.querySelectorAll('.msg')].filter((m) => m.innerText.includes('hello Rowan')).length >= 2").is_ok_and(|v| v == json!(true)));
    let _ = b.screenshot(&page, &shots.join("chat-1280.png"));
    b.color_scheme(&page, "dark")?;
    let _ = b.screenshot(&page, &shots.join("chat-1280-dark.png"));
    b.viewport(&page, 390, 844, true)?;
    let _ = b.screenshot(&page, &shots.join("chat-390-dark.png"));
    b.color_scheme(&page, "light")?;
    let _ = b.screenshot(&page, &shots.join("chat-390.png"));
    s.ok(
        "New agent, FiniteAgent: made on the platform, its agent.json naming it, no computer made, in its own chat, which opens, and it answers there",
        hosted
            && joined
            && runtime == Some(json!("finite"))
            && computers.body["computers"].as_array().is_some_and(|c| c.is_empty())
            && shown
            && work.iter().any(|r| r["body"]["kind"] == "turn.end" && r["body"]["outcome"] == "idle")
            && drawn,
        json!({ "agent": agent, "chat": chat, "hosted": hosted, "joined": joined, "runtime": runtime, "computers": computers.body, "shown": shown, "work": work, "drawn": drawn }),
    );
    // The actual Settings switch in a second tab changes a live chat. Only
    // the model's answer is scripted, through the normal FiniteAgent turn.
    let settings = b.open(&format!("{}/settings", api.base))?;
    let switch = "document.querySelector('input[aria-label=\"Inline visuals\"]')";
    let off = b.until(&settings, &format!("{switch}?.checked === false"), wait);
    let frame = b.frame(&chat)?;
    let say = |b: &mut crate::browser::Browser, text: &str| -> Result<()> {
        b.eval(&frame, &fill("#text", text))?;
        b.eval(&frame, "(document.getElementById('say').requestSubmit(), true)")?;
        Ok(())
    };
    let mixer = "Try a blend.\n```compose\n{\"type\":\"blend\",\"title\":\"Sunset\",\"colors\":[\"#ff0000\",\"#0000ff\"],\"mix\":50}\n```";
    s.ai.say_next(&[mixer]);
    say(&mut b, "Mix red and blue")?;
    let plain = "!!document.querySelector('.md-code:not([hidden]) code[data-language=compose]') && !document.querySelector('.visual')";
    let ordinary = b.until(&frame, plain, wait);
    let first = records(api, op, &chat, "chat");
    let original = first.iter().find(|r| r["body"]["text"] == mixer).context("the scripted mixer")?;
    let absent = first.iter().any(|r| r["body"]["text"] == "Mix red and blue" && r["body"].get("visuals").is_none());
    s.ok("inline visuals default off: an ordinary message and Markdown reply", off && ordinary && absent, json!([off, ordinary, absent]));
    b.eval(&settings, &format!("({switch}.click(), true)"))?;
    b.front(&page)?;
    let ready = b.until(&frame, "!!document.querySelector('.visual.ready iframe')", wait);
    let sandbox = b.eval(&frame, "(() => { const f = document.querySelector('.visual iframe'); return f && [f.sandbox.value, f.referrerPolicy, f.contentDocument === null]; })()")?;
    s.ok("opt-in renders a persisted reply in an opaque sandbox", ready && sandbox == json!(["allow-scripts", "no-referrer", true]), &sandbox);
    let greeted = b.eval(&frame, "new Promise(resolve => {
        function receive(e) {
            if (e.source === parent && e.data?.fragment === 'visuals') {
                removeEventListener('message', receive);
                resolve([e.origin, e.data.enabled]);
            }
        }
        addEventListener('message', receive);
        parent.postMessage({fragment:'agents?'}, '*');
        setTimeout(() => resolve(null), 5000);
    })")?;
    s.ok("a chat asking again receives the current visuals choice from its shell", greeted == json!([api.base, true]), &greeted);
    if ready {
        let mut heights = Vec::new();
        for (width, height) in [(1280, 900), (390, 844)] {
            b.viewport(&page, width, height, width == 390)?;
            for scheme in ["light", "dark"] {
                b.color_scheme(&page, scheme)?;
                let fits = s.eventually(wait, || {
                    let expr = format!("document.documentElement.dataset.theme === '{scheme}' && document.body.scrollWidth <= innerWidth && document.querySelector('output')?.textContent === '#800080 · 50%'");
                    b.eval_in_frame(&frame, "about:srcdoc", &expr).ok() == Some(json!(true))
                });
                s.ok(&format!("the live mixer fits at {width}, {scheme}"), fits, &sandbox);
                b.screenshot(&page, &shots.join(format!("visual-{width}-{scheme}.png")))?;
            }
            heights.push(b.eval(&frame, "document.querySelector('.visual iframe').height")?);
        }
        let click = |name: &str| format!("([...document.querySelectorAll('.visual button')].find(b => b.textContent === '{name}').click(), true)");
        b.eval(&frame, &click("Expand"))?;
        let mixed = b.eval_in_frame(&frame, "about:srcdoc", "(() => { const slider = document.querySelector('input[type=range]'); slider.value = 75; slider.dispatchEvent(new Event('input')); window.dispatchEvent(new KeyboardEvent('keydown', {key:'Escape'})); return document.querySelector('output').textContent; })()")?;
        let closed = b.until(&frame, "!document.querySelector('.visual').open", wait);
        s.ok("mixer resizes, updates its output and collapses on Escape", heights[0] != heights[1] && mixed == "#4000BF · 75%" && closed, json!([heights, mixed, closed]));
        b.eval(&frame, &click("Source"))?;
        let source = b.eval(&frame, "document.querySelector('.visual pre:not([hidden])')?.textContent.includes('Sunset')")?;
        b.eval(&frame, &click("Preview"))?;
        // Neither a script nor paint with a network destination is a shape.
        b.hold(&frame, &["*visual-probe.invalid*"])?;
        s.ai.say_next(&["```draw\n{\"title\":\"Rejected\",\"width\":100,\"height\":50,\"shapes\":[{\"tag\":\"script\",\"text\":\"parent.postMessage('visual-probe','*')\"},{\"tag\":\"rect\",\"x\":0,\"y\":0,\"width\":50,\"height\":30,\"fill\":\"url(https://visual-probe.invalid/)\"}]}\n```"]);
        b.eval(&frame, "(window.addEventListener('message', e => { if (e.data === 'visual-probe') window.probe = true; }), true)")?;
        say(&mut b, "Draw it")?;
        let rejected = b.until(&frame, "!!document.querySelector('.md-code:not([hidden]) code[data-language=draw]') && document.querySelectorAll('.visual iframe').length === 1 && !window.probe", wait);
        let requests = b.held(&frame)?;
        b.release(&frame, true)?;
        s.ok("hostile drawing stays code without script execution or an outgoing request", rejected && requests.is_empty(), json!([rejected, requests]));
        b.eval(&frame, &click("Refine"))?;
        let typed = b.eval(&frame, "[document.querySelector('#text').value, !document.querySelector('#quoting').hidden]")?;
        let before = records(api, op, &chat, "chat");
        s.ok("Source and Preview keep the mix, Refine only fills the composer and quotes the older reply", source == true && typed == json!(["Using mix = 75%, update this visual to ", true]) && before.last().is_some_and(|r| r["body"]["text"].as_str().is_some_and(|v| v.contains("Rejected"))), &typed);
        s.ai.say_next(&["Done."]);
        b.eval(&frame, "(document.getElementById('say').requestSubmit(), true)")?;
        let replied = b.until(&frame, "[...document.querySelectorAll('.msg.agent .md')].some(m => m.innerText.trim() === 'Done.')", wait);
        let quoted = records(api, op, &chat, "chat").iter().any(|r| r["body"]["visuals"] == 1 && r["body"]["reply_to"] == original["seq"]);
        let seen = s.ai.chats().iter().any(|call| {
            let input = call["messages"].to_string();
            input.contains("Quoted from your earlier reply") && input.contains("> ```compose") && input.contains("Sunset") && input.contains("Using mix = 75%") && input.contains("never a patch")
        });
        s.ok("FiniteAgent receives the versioned request and the exact quoted reply", replied && quoted && seen, json!([replied, quoted, seen]));
        b.eval(&frame, &click("Reset"))?;
        let reset = s.eventually(wait, || b.eval_in_frame(&frame, "about:srcdoc", "document.querySelector('output')?.textContent").ok() == Some(json!("#800080 · 50%")));
        // The launcher posts directly, before the new frame can speak. The
        // diagram follows unrelated code, with the model's tabs and CRLF.
        s.ai.say_next(&["```text\nOrbit\n```\n\n  ```draw\r\n{\r\n\t\"width\":200,\"height\":100,\"shapes\":[{\"tag\":\"circle\",\"cx\":100,\"cy\":50,\"r\":40,\"fill\":\"none\",\"stroke\":\"#fff\",\"stroke-dasharray\":\"4 2\"}]}\r\n  ```"]);
        b.eval(&page, "(document.getElementById('new-chat').click(), true)")?;
        b.eval(&page, &fill("#workspace-search", "Draw an orbit"))?;
        b.eval(&page, "(document.getElementById('search-form').requestSubmit(), true)")?;
        let mut fresh = String::new();
        let opened = s.eventually(wait, || own_labelled(api, op, "rowan-chat-2").map(|c| fresh = c).is_ok());
        let rendered = opened && s.eventually(wait, || b.eval_in_frame(&page, &fresh, "!!document.querySelector('.visual.ready iframe') && !!document.querySelector('.md-code:not([hidden]) code[data-language=text]')").ok() == Some(json!(true)));
        let posts = if opened { records(api, op, &fresh, "chat") } else { Vec::new() };
        let advertised = posts.iter().any(|r| r["body"]["text"] == "Draw an orbit" && r["body"]["visuals"] == 1);
        let replies = posts.iter().filter(|r| r["body"]["turn"].is_string()).count();
        s.ok("a launcher's first message opts in and its new chat renders just the drawing", advertised && replies == 1 && rendered, json!({ "opened": opened, "advertised": advertised, "replies": replies, "rendered": rendered }));
        b.eval(&settings, &format!("({switch}.click(), true)"))?;
        let disposed = b.until(&frame, plain, wait);
        s.ok("Reset restores original controls and disabling removes the frame and restores Markdown", reset && disposed, json!([reset, disposed]));
    }
    b.detach(frame)?;
    b.close(settings)?;

    // removed (Settings' Remove deletes its fragment): it leaves the
    // roster with no reload, and their other agent on the platform stays
    let removed = api.signed(op, "DELETE", &format!("/api/f/{agent}"), None)?;
    b.viewport(&page, 1280, 900, false)?;
    b.until(&page, "!document.getElementById('layout').classList.contains('narrow') && document.getElementById('settings').getBoundingClientRect().width > 0", wait);
    b.click(&page, "#settings")?;
    let rowan = js(&format!("#settings-page [data-agent-face=\"{agent}\"]"));
    let gone = b.until(&page, &format!("!document.querySelector({rowan}) && !!document.querySelector({card})"), wait);
    s.ok(
        "removed, it leaves the operator's Settings with no reload, and their other agent on the platform stays",
        removed.status == 200 && gone,
        json!({ "removed": removed.status, "gone": gone }),
    );
    Ok(())
}

/// `keys`' own fragment labelled `label` (the shell names what it makes
/// from a label, with a random suffix).
fn own_labelled(api: &Api, keys: &Keys, label: &str) -> Result<String> {
    let r = api.signed(keys, "GET", "/api/fragments", None)?;
    let list = r.body["fragments"].as_array().cloned().unwrap_or_default();
    let found = list.iter().find_map(|f| f["name"].as_str().filter(|n| f["role"] == "owner" && fragment_proto::split_fragment_name(n).is_some_and(|(l, _)| l == label)));
    found.map(str::to_string).with_context(|| format!("no fragment of theirs labelled {label}"))
}

/// Sets a field of the page's and fires its input, as typing would.
fn fill(selector: &str, value: &str) -> String {
    format!("(() => {{ const e = document.querySelector({}); if (!e) return false; e.value = {}; e.dispatchEvent(new Event('input', {{ bubbles: true }})); return true; }})()", js(selector), js(value))
}

/// `s` as a JavaScript string.
fn js(s: &str) -> String {
    serde_json::to_string(s).expect("a string serializes")
}

/// The work records of `turn` once it ended, or as they are at
/// `TURN_WITHIN`.
fn ended(api: &Api, keys: &Keys, chat: &str, turn: &str) -> Vec<Value> {
    let t0 = Instant::now();
    loop {
        let work = work_of(&records(api, keys, chat, "work"), turn);
        if work.iter().any(|r| r["body"]["kind"] == "turn.end") || t0.elapsed() >= TURN_WITHIN {
            return work;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}
