//! An agent's awake hold (FIN-1198; docs/computers.md, "Awake holds"): from
//! a turn, an agent keeps its computer awake for a job the turn leaves
//! running, to a time, and its owner is told in the agent's chat, with
//! Stop. On the stub, its fetch from a turn asks as `fragment awake` does
//! (`POST /api/computer/awake`); its owner's page, in Chrome, shows the
//! hold docked in the agent's chat, and its Stop ends the hold at once: the
//! computer then sleeps as it would have with none.

use std::time::Duration;

use anyhow::Result;
use serde_json::{json, Value};

use super::computers::{agent_replies, clock_on, newest_save, phase, saves_of, turn_of, SAVE_TAKEN};
use super::jobs::records;
use crate::api::Api;
use crate::{Need, Suite};

pub const SECTION: &str = "computer-awake";

/// A stub's start, its turn, a sleep's save and stop: each well within this.
const WAKE: Duration = Duration::from_secs(120);

/// What its owner's notice is titled (`fragment_core::computer::said`).
const TITLE: &str = "Your computer is staying awake";

/// What its Stop says once pressed (`fragment_core::computer::said`).
const STOPPED: &str = "Stopped. Your computer will sleep once it's idle.";

const CHECKS: [&str; 8] = [
    "an agent asks, from a turn, to keep its computer awake for a job (fragment awake): its hold, its end two hours on",
    "an ask for longer than 8 hours, with no reason, or as an agent not on the computer, is refused before its computer keeps anything",
    "its owner is told: the agent's words, when it can sleep again, and Stop, on the agent's chat; asked again sooner, its end stays",
    "held past its idle wait (its clock moved on 30 minutes after its turn), it stays awake, its work saved, still told",
    "its agent is reminded once, 30 minutes before its end: a routine on its own tasks, as its owner's ask, how to ask again or end in the platform's words, never its own, which its turn takes up in its home",
    "its owner's page shows the hold docked in the agent's chat, at 1280 and 390 px, light and dark",
    "its owner's Stop, pressed on that page, ends the hold at once, told no more, its work saved; it then sleeps as it would have with none, once its open chat's wait is past; no one else stops it, a Stop of an older hold's notice ends none newer, and a Stop again is nothing",
    "the agent's own end (fragment awake --end) lets it sleep too: its hold and its notice gone",
];

/// The agent's chat, as its owner posts to it.
struct Chat<'a> {
    api: &'a Api,
    owner: &'a crate::Keys,
    chat: &'a str,
    agent: &'a str,
    identity: &'a str,
}

impl Chat<'_> {
    /// Its owner's message `n`'s reply, once its agent answers it.
    fn said(&self, s: &Suite, n: u32, text: &str) -> Result<String> {
        let (api, owner, chat) = (self.api, self.owner, self.chat);
        let r = api.signed(owner, "POST", &format!("/api/f/{chat}/channels/chat"), Some(&json!({ "id": format!("awake{n}"), "body": { "text": text } })))?;
        anyhow::ensure!(r.status == 200, "the owner's message {n}: {r}");
        let turn = turn_of(self.agent, chat, "chat", r.body["record"]["seq"].as_i64().unwrap_or(0));
        let reply = || agent_replies(&records(api, owner, chat, "chat"), self.identity).into_iter().find(|x| x["body"]["turn"] == turn.as_str()).and_then(|x| x["body"]["text"].as_str().map(str::to_string));
        s.eventually(WAKE, || reply().is_some());
        Ok(reply().unwrap_or_default())
    }

    /// The stub's fetch of its computer's awake route from a turn, as
    /// `agent` (`verb` `posting` or `deleting`): what it said of the answer.
    fn awake(&self, s: &Suite, n: u32, verb: &str, body: Value, agent: &str) -> Result<String> {
        self.said(s, n, &format!("fetch http://api.fragment.internal/api/computer/awake with {agent} in x-fragment-agent {verb} {body}"))
    }
}

/// An answer the stub said was 200: its JSON, else null.
fn held(said: &str) -> Value {
    said.strip_prefix("fetched 200: ").and_then(|j| serde_json::from_str(j).ok()).unwrap_or(Value::Null)
}

/// The owner's `awake` notice, in words (`GET /api/notices`), or null: a
/// read that fails is an error, never none.
fn told(api: &Api, owner: &crate::Keys) -> Result<Value> {
    let r = api.signed(owner, "GET", "/api/notices", None)?;
    anyhow::ensure!(r.status == 200 && r.body["notices"].is_array(), "its owner's notices: {r}");
    Ok(r.body["notices"].as_array().into_iter().flatten().find(|n| n["kind"] == "awake").cloned().unwrap_or(Value::Null))
}

/// The awake card docked above the chat's composer (computer.js
/// `drawDock`), as JS: its title, its words and its buttons; null while it
/// is not shown.
const DOCKED: &str = "(() => { const box = document.getElementById('ask-dock'); const c = box?.querySelector('.ask-card[data-kind=\"awake\"]'); if (!c || box.hidden) return null; return { title: c.querySelector('strong')?.textContent ?? null, text: c.querySelector('.ask-words p')?.textContent ?? null, until: c.querySelector('.ask-until')?.textContent ?? null, buttons: [...c.querySelectorAll('.ask-actions button')].map((b) => b.textContent) }; })()";

/// The page as it is, at 1280 and 390 px, light and dark, into the
/// section's evidence: each file, and whether the hold showed.
fn shots(s: &Suite, b: &mut crate::browser::Lease, page: &crate::browser::Page) -> Result<Vec<(String, bool)>> {
    let dir = s.dir(SECTION);
    let mut taken = vec![];
    for (width, height, mobile) in [(1280, 800, false), (390, 844, true)] {
        b.viewport(page, width, height, mobile)?;
        for scheme in ["light", "dark"] {
            b.color_scheme(page, scheme)?;
            let shown = b.until(page, &format!("document.body.innerText.includes({})", Value::from(TITLE)), Duration::from_secs(10));
            let file = dir.join(format!("awake-{width}-{scheme}.png"));
            b.screenshot(page, &file)?;
            taken.push((file.display().to_string(), shown));
        }
    }
    Ok(taken)
}

pub fn awake(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section(SECTION, &[Need::Computers, Need::Levers, Need::Chrome]) {
        return Ok(());
    }
    let owner = crate::Keys::generate();
    let stranger = api.person()?;
    let session = api.sign_in(&Api::email_of(&owner))?;
    api.approve(&session, &owner)?;
    let made = api.signed(&owner, "POST", "/api/computers", Some(&json!({})))?;
    let id = made.body["computer"].as_str().unwrap_or("").to_string();
    anyhow::ensure!(made.status == 200 && made.body["image"] == "stub", "a computer on the stub: {made}");
    // its agent and its chat, made as the shell makes them (the `agent` and
    // `chat` templates), so its owner's shell opens on them as theirs, not
    // on a first run making them an agent
    let made_agent = api.create_with(&owner, json!({ "label": s.name("awake-agent"), "template": "agent", "title": "Juniper" }))?;
    let agent = made_agent.body["name"].as_str().unwrap_or("").to_string();
    anyhow::ensure!(made_agent.status == 200, "its agent: {made_agent}");
    let r = api.signed(&owner, "PUT", &format!("/api/computers/{id}/agents/{agent}"), Some(&json!({})))?;
    let identity = r.body["agents"].as_array().and_then(|a| a.iter().find(|x| x["fragment"] == agent.as_str())).and_then(|a| a["identity"].as_str()).unwrap_or("").to_string();
    anyhow::ensure!(fragment_core::npub::is_identity(&identity), "{agent} assigned: {r}");
    // its own chat, labelled as the shell labels it (`<its label>-chat`,
    // shell.js `makeAgent`): its home, where a routine naming no chat runs
    let made_chat = api.create_with(&owner, json!({ "label": format!("{}-chat", s.name("awake-agent")), "template": "chat", "title": "The crawl" }))?;
    let chat = made_chat.body["name"].as_str().unwrap_or("").to_string();
    let joined = api.signed(&owner, "PUT", &format!("/api/f/{chat}/members/{identity}"), Some(&json!({ "role": "editor" })))?;
    anyhow::ensure!(made_chat.status == 200 && joined.status == 200, "its chat: {made_chat} {joined}");
    let talk = Chat { api, owner: &owner, chat: &chat, agent: &agent, identity: &identity };

    // ---- asked from a turn, in bounds and out
    let two_hours = 2 * 3_600_000;
    let said = talk.awake(s, 1, "posting", json!({ "reason": "an overnight crawl", "forMs": two_hours }), &agent)?;
    let first = held(&said);
    let until = first["until"].as_i64().unwrap_or(0);
    s.ok(CHECKS[0], first["since"].as_i64().is_some_and(|since| until - since == two_hours) && first.get("alwaysOn").is_none(), &said);
    let long = talk.awake(s, 2, "posting", json!({ "reason": "an overnight crawl", "forMs": 9 * 3_600_000 }), &agent)?;
    let bare = talk.awake(s, 3, "posting", json!({ "reason": "", "forMs": two_hours }), &agent)?;
    let nobody = talk.awake(s, 4, "posting", json!({ "reason": "an overnight crawl", "forMs": two_hours }), "nobody--k3x9")?;
    s.ok(CHECKS[1], long.starts_with("fetched 400") && bare.starts_with("fetched 400") && nobody.starts_with("fetched 404"), json!([long, bare, nobody]));
    let n = told(api, &owner)?;
    let stop = format!("/api/computers/{id}/awake/stop");
    let again = held(&talk.awake(s, 5, "posting", json!({ "reason": "the crawl, part two", "forMs": 3_600_000 }), &agent)?);
    let renamed = told(api, &owner)?;
    s.ok(
        CHECKS[2],
        n["title"] == TITLE
            && n["agent"] == agent.as_str()
            && n["level"] == "info"
            && n["text"].as_str().is_some_and(|t| t.contains("an overnight crawl"))
            && n["until"]["at"] == until
            && n["actions"][0]["label"] == "Stop"
            && n["actions"][0]["post"] == stop.as_str()
            && n["actions"][0]["body"] == json!({ "agent": agent, "since": first["since"] })
            && again["until"] == until
            && renamed["text"].as_str().is_some_and(|t| t.contains("the crawl, part two")),
        json!({ "notice": n, "again": again, "renamed": renamed }),
    );

    // ---- its turn over, its clock moved on past its idle wait
    let idle = s.eventually(Duration::from_secs(30), || saves_of(api, &id)["keepalives"] == 0);
    let before = newest_save(api, &id)["id"].clone();
    let moved = idle && clock_on(api, &id, 30 * 60_000).is_ok();
    let saved = moved && s.eventually(SAVE_TAKEN, || newest_save(api, &id)["id"] != before);
    // a sleep it began would show by now: its hold and save come first
    std::thread::sleep(Duration::from_secs(3));
    let then = phase(api, &owner, &id);
    s.ok(CHECKS[3], saved && then == "awake" && told(api, &owner)?["until"]["at"] == until, json!({ "idle": idle, "moved": moved, "saved": saved, "phase": then }));

    // ---- its reminder, its clock moved on to 30 minutes before its end
    // the platform's routine on its agent's tasks (a record names no key:
    // posted once by its key, it is the only one)
    let routines = || records(api, &owner, &agent, "tasks").into_iter().filter(|r| r["body"]["kind"] == "routine" && r["author"] == "platform").collect::<Vec<_>>();
    let replies = || agent_replies(&records(api, &owner, &chat, "chat"), &identity).len();
    let replied = replies();
    let now = saves_of(api, &id)["now"].as_i64().unwrap_or(i64::MAX);
    let moved = clock_on(api, &id, until - fragment_core::computer::AWAKE_REMIND_MS - now).is_ok();
    let came = moved && s.eventually(Duration::from_secs(30), || !routines().is_empty());
    // its turn on it, in its home (its own chat): a reminder no turn took up
    // would hold its computer awake as any record does
    let taken = came && s.eventually(WAKE, || replies() > replied);
    // and nothing more, a while on
    std::thread::sleep(Duration::from_secs(3));
    let all = routines();
    let reminder = all.first().cloned().unwrap_or(Value::Null);
    let words = reminder["body"]["text"].as_str().unwrap_or_default();
    s.ok(
        CHECKS[4],
        came && taken && all.len() == 1 && reminder["body"].get("chat").is_none() && !words.contains("crawl") && words.contains("fragment awake --end") && phase(api, &owner, &id) == "awake",
        json!({ "moved": moved, "taken": taken, "routines": all }),
    );
    // its turn's idle wait passed, still held (its end 9 minutes on)
    let quiet = s.eventually(WAKE, || saves_of(api, &id)["keepalives"] == 0);
    let moved = quiet && clock_on(api, &id, 21 * 60_000).is_ok();
    anyhow::ensure!(moved && phase(api, &owner, &id) == "awake", "held past its reminder's turn: {}", saves_of(api, &id));

    // ---- its owner's page: the hold docked in its agent's chat
    let mut chrome = s.browser()?.ok_or_else(|| anyhow::anyhow!("the section's Chrome"))?;
    chrome.set_cookie(&format!("{}/", api.base), "fragment_session", &session)?;
    let page = chrome.open(&format!("{}/", api.base))?;
    chrome.viewport(&page, 1280, 800, false)?;
    // its chat opened from its sidebar, as its owner opens it (shell.js:
    // its row's key, `chat:<name>`)
    let row = format!("#chats .row[data-key=\"chat:{chat}\"]");
    let ready = chrome.until(&page, &format!("!document.getElementById('layout').hidden && document.querySelector({row:?}) !== null"), Duration::from_secs(60));
    let _ = chrome.click(&page, &row);
    // the band offers its chat until it is open, then it docks there
    if !chrome.until(&page, &format!("{DOCKED} !== null"), Duration::from_secs(10)) {
        chrome.until(&page, "document.querySelector('.notice-open-chat') !== null", Duration::from_secs(20));
        let _ = chrome.click(&page, ".notice-open-chat");
    }
    let docked = chrome.until(&page, &format!("{DOCKED} !== null"), Duration::from_secs(20));
    let card = chrome.eval(&page, DOCKED).unwrap_or(Value::Null);
    let taken = shots(s, &mut chrome, &page)?;
    for (file, shown) in &taken {
        println!("      {file} {}", if *shown { "shown" } else { "NOT shown" });
    }
    s.ok(
        CHECKS[5],
        ready && docked && card["title"] == TITLE && card["text"].as_str().is_some_and(|t| t.contains("the crawl, part two")) && card["until"].is_string() && card["buttons"] == json!(["Stop"]) && taken.iter().all(|(_, shown)| *shown),
        json!({ "card": card, "shots": taken }),
    );

    // ---- its owner's Stop, pressed on that page
    let this = json!({ "agent": agent, "since": first["since"] });
    let theirs = api.signed(&stranger, "POST", &stop, Some(&this))?;
    // a Stop of an older hold's notice (one seen in a tab not read again)
    let older = api.signed(&owner, "POST", &stop, Some(&json!({ "agent": agent, "since": first["since"].as_i64().unwrap_or(0) - 1 })))?;
    let kept = older.status == 200 && older.body["phase"] == "awake" && told(api, &owner)?["title"] == TITLE;
    chrome.viewport(&page, 1280, 800, false)?;
    chrome.color_scheme(&page, "light")?;
    let shown = chrome.until(&page, &format!("{DOCKED} !== null"), Duration::from_secs(20));
    // settled from that resize first: a card drawn again between a press
    // and its release (a read come back) takes no click, as for a hand
    std::thread::sleep(Duration::from_secs(1));
    let before = newest_save(api, &id)["id"].clone();
    let pressed = shown && chrome.click(&page, "#ask-dock .ask-card[data-kind=\"awake\"] .ask-actions button").is_ok();
    let done = pressed && chrome.until(&page, &format!("document.body.innerText.includes({})", Value::from(STOPPED)), Duration::from_secs(20));
    let gone = done && chrome.until(&page, &format!("!document.body.innerText.includes({})", Value::from(TITLE)), Duration::from_secs(20));
    // its job settles, then the save its end owes (`awake_settles`)
    let settled = pressed && clock_on(api, &id, fragment_core::computer::SAVE_SETTLE_MS + 1_000).is_ok();
    let saved = settled && s.eventually(SAVE_TAKEN, || newest_save(api, &id)["id"] != before);
    // still awake: its chat, open, holds it as any open chat does (its
    // frame's sign-in woke it); past that wait, it sleeps
    let waiting = saved && phase(api, &owner, &id) == "awake";
    let waited = waiting && clock_on(api, &id, fragment_core::computer::IDLE_MS + 1_000).is_ok();
    let asleep = waited && s.eventually(WAKE, || phase(api, &owner, &id) == "asleep");
    let twice = api.signed(&owner, "POST", &stop, Some(&this))?;
    s.ok(
        CHECKS[6],
        theirs.status == 404 && kept && done && gone && saved && waiting && asleep && told(api, &owner)?.is_null() && twice.status == 200 && twice.body["phase"] == "asleep",
        json!({ "theirs": theirs.status, "older": [older.status, &older.body["phase"]], "kept": kept, "pressed": pressed, "done": done, "gone": gone, "saved": saved, "waiting": waiting, "asleep": asleep, "twice": [twice.status, &twice.body["phase"]] }),
    );
    chrome.close(page)?;

    // ---- woken by its next turn, the agent asks, then ends its own hold
    let asked = held(&talk.awake(s, 6, "posting", json!({ "reason": "a short build", "forMs": 3_600_000 }), &agent)?);
    let shown = told(api, &owner)?;
    let ended = talk.awake(s, 7, "deleting", json!({}), &agent)?;
    s.ok(CHECKS[7], asked["until"].is_i64() && shown["agent"] == agent.as_str() && ended == "fetched 200: {}" && told(api, &owner)?.is_null(), json!({ "asked": asked, "shown": shown, "ended": ended }));
    Ok(())
}
