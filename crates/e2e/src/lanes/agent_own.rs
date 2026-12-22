//! A computer per agent (docs/computers.md, "What a computer is";
//! FIN-1223): an agent made to run alone (the shell's Add for every
//! runtime but Hermes: cell/shell/agent-runtimes.js `ownComputer`) gets a
//! computer of its own, named by its agent's key, which runs it alone and
//! always sleeps. Valid: made by its agent fragment's name, made again the
//! same; its agent assigned there; listed after its person's own; asleep,
//! a message in its agent's chat wakes it and its agent answers; their
//! Settings show it after their own, named by its agent. Invalid:
//! a bad name, an unknown field, someone else's agent; another agent on
//! it; its agent moved off it, or onto another; a $200 seat keeps it
//! awake, or covers its awake time (their own computer's alone: decision
//! 25). An agent made before its runtime ran alone, on its person's
//! computer, goes to its own, its chat with it, and back to no other.
//! Reverse: its agent deleted, it ends, its awake time charged; its
//! person wiped, it is wiped too (their dry run finds it).
//!
//! The stub image's scripted runtime stands in for the agent's own
//! (Claude Code's on a preview): the platform's paths are the same.

use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::{json, Value};

use super::computers::{agent_replies, members_only, phase, put_to_sleep, AGENT_JSON, CHAT_JSON};
use super::jobs::records;
use crate::api::{Api, Reply};
use crate::{Need, Suite};

pub const SECTION: &str = "agent-own";

/// A stub's start, its restore, and its bridge's first follow (computers.rs).
const WAKE: Duration = Duration::from_secs(90);
/// A delete's or a wipe's end reaching the computer it ends.
const ENDED: Duration = Duration::from_secs(60);

/// An agent fragment of `owner`'s, labelled `label`, with its channels.
fn agent_of(s: &mut Suite, api: &Api, owner: &crate::Keys, label: &str) -> Result<String> {
    let name = s.named(api, owner, label)?;
    let made = s.create(api, owner, &name)?;
    s.commit(&made, &[("fragment.json", Some(AGENT_JSON))]);
    s.deploy(&made);
    members_only(api, owner, &name)?;
    Ok(name)
}

/// Its own computer's making, as the shell's Add asks for it.
fn own_computer(api: &Api, owner: &crate::Keys, agent: &str) -> Result<Reply> {
    api.signed(owner, "POST", "/api/computers", Some(&json!({ "agent": agent })))
}

/// Its agent assigned to computer `id`.
fn assign(api: &Api, owner: &crate::Keys, id: &str, agent: &str) -> Result<Reply> {
    api.signed(owner, "PUT", &format!("/api/computers/{id}/agents/{agent}"), Some(&json!({})))
}

/// The ids of `owner`'s computers as their list says, with `agentsOwn`.
fn listed(api: &Api, owner: &crate::Keys) -> Vec<(String, bool)> {
    let r = api.signed(owner, "GET", "/api/computers", None).map(|r| r.body).unwrap_or(Value::Null);
    r["computers"].as_array().into_iter().flatten().map(|c| (c["computer"].as_str().unwrap_or("").to_string(), c["agentsOwn"] == true)).collect()
}

/// Computer `id`'s view as `owner` reads it, or its status.
fn view(api: &Api, owner: &crate::Keys, id: &str) -> (u16, Value) {
    api.signed(owner, "GET", &format!("/api/computers/{id}"), None).map(|r| (r.status, r.body)).unwrap_or((0, Value::Null))
}

/// Their Settings, as they see them: their own computer's section first,
/// then their agent's own, named by its agent and said to run it alone,
/// with its own Restart; shot at 1280 and 390 px, light and dark.
fn settings_show(s: &mut Suite, api: &Api, email: &str, id: &str) -> Result<()> {
    let Some(mut b) = s.browser()? else {
        s.ok("Chrome is installed for the agent-own section (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let shots = s.dir(SECTION);
    let session = api.sign_in(email)?;
    b.set_cookie(&format!("{}/", api.base), "fragment_session", &session)?;
    let page = b.open(&format!("{}/settings", api.base))?;
    let section = format!("#settings-page [data-computer={id:?}]");
    let drawn = b.until(&page, &format!("/'s computer$/.test(document.querySelector('{section} > h2')?.textContent ?? '')"), Duration::from_secs(30));
    let seen = b.eval(
        &page,
        &format!(
            "[[...document.querySelectorAll('#settings-page h2')].map((h) => h.textContent).filter((t) => /computer$/i.test(t)), [...document.querySelectorAll('{section} p.muted')].some((p) => p.textContent === 'It runs this agent alone, and sleeps whenever it is idle.'), !!document.querySelector('{section} [data-action=restart-ask]')]"
        ),
    )?;
    s.ok(
        "their Settings show their own computer first, then their agent's own named by its agent, said to run it alone and sleep when idle, with its own Restart",
        drawn && seen[0][0] == "Computer" && seen[0][1].as_str().is_some_and(|h| h.to_lowercase().starts_with("clio") && h.ends_with("'s computer")) && seen[0].as_array().map(Vec::len) == Some(2) && seen[1] == true && seen[2] == true,
        &seen,
    );
    b.eval(&page, &format!("document.querySelector('{section}')?.scrollIntoView({{ block: 'start' }}), true"))?;
    for (width, height, mobile) in [(1280, 800, false), (390, 844, true)] {
        b.viewport(&page, width, height, mobile)?;
        for scheme in ["light", "dark"] {
            b.color_scheme(&page, scheme)?;
            std::thread::sleep(Duration::from_millis(400));
            b.eval(&page, &format!("document.querySelector('{section}')?.scrollIntoView({{ block: 'start' }}), true"))?;
            let _ = b.screenshot(&page, &shots.join(format!("settings-{width}-{scheme}.png")));
        }
    }
    Ok(())
}

pub fn agent_own(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section(SECTION, &[Need::Computers, Need::Operator, Need::Levers]) {
        return Ok(());
    }
    let wiper = s.wiper.clone().context("Need::Operator lends an operator key")?;
    let person = api.person()?;
    let email = Api::email_of(&person);
    let person_id = api.identity(&person)?;
    let someone = api.person()?;

    // ---- made by its agent fragment's name, made again the same
    let clio = agent_of(s, api, &person, "clio")?;
    let made = own_computer(api, &person, &clio)?;
    let id = made.body["computer"].as_str().unwrap_or("").to_string();
    let again = own_computer(api, &person, &clio)?;
    s.ok(
        "an agent's own computer is made by its agent fragment's name: an agent's own (`agentsOwn`), not its person's; made again, the same one",
        made.status == 200 && made.body["agentsOwn"] == true && id != fragment_core::computer::default_computer_of(&person_id) && again.status == 200 && again.body["computer"] == id.as_str(),
        json!({ "made": made.body, "again": again.status }),
    );
    let bad = api.signed(&person, "POST", "/api/computers", Some(&json!({ "agent": "../clio" })))?;
    let unknown = api.signed(&person, "POST", "/api/computers", Some(&json!({ "agent": clio, "for": "ever" })))?;
    let theirs = own_computer(api, &someone, &clio)?;
    s.ok(
        "a making that names no agent fragment of theirs is refused: a bad name (400), an unknown field (400), someone else's agent (403)",
        bad.status == 400 && unknown.status == 400 && theirs.status == 403 && listed(api, &someone).is_empty(),
        json!({ "bad": bad.to_string(), "unknown": unknown.to_string(), "theirs": theirs.to_string() }),
    );

    // ---- made, before its agent's assign, it is theirs to see: its agent is
    // named as its computer is made, so an Add cut short there leaves no
    // computer unlisted (Codex, FIN-1223)
    let early = listed(api, &person);
    s.ok("made, before its agent is assigned there, their list holds it", early == vec![(id.clone(), true)], json!(early));

    // ---- its agent assigned there: the computer its key names
    let r = assign(api, &person, &id, &clio)?;
    let clio_id = r.body["agents"][0]["identity"].as_str().unwrap_or("").to_string();
    s.ok(
        "its agent is assigned there, alone, and its key names the computer",
        r.status == 200 && r.body["agents"].as_array().map(Vec::len) == Some(1) && fragment_core::computer::default_computer_of(&clio_id) == id,
        &r,
    );

    // ---- it runs that agent alone, for life
    let wren = agent_of(s, api, &person, "wren")?;
    let beside = assign(api, &person, &id, &wren)?;
    let mine = api.signed(&person, "POST", "/api/computers", Some(&json!({})))?;
    let own = mine.body["computer"].as_str().unwrap_or("").to_string();
    let moved = assign(api, &person, &own, &clio)?;
    let off = api.signed(&person, "DELETE", &format!("/api/computers/{id}/agents/{clio}"), None)?;
    let wren_home = assign(api, &person, &own, &wren)?;
    let (_, still) = view(api, &person, &id);
    s.ok(
        "it runs its agent alone, for life: another agent of theirs is refused there, its agent goes to no other computer of theirs and is never unassigned (409); their other agent runs on their own computer as before",
        [403, 409].contains(&beside.status)
            && mine.status == 200
            && own == fragment_core::computer::default_computer_of(&person_id)
            && moved.status == 409
            && off.status == 409
            && wren_home.status == 200
            && still["agents"].as_array().map(|a| a.iter().map(|x| x["identity"].clone()).collect::<Vec<_>>()) == Some(vec![json!(clio_id)]),
        json!({ "beside": beside.to_string(), "moved": moved.to_string(), "off": off.to_string(), "wren": wren_home.status, "agents": still["agents"] }),
    );
    let list = listed(api, &person);
    let notices = api.signed(&person, "GET", "/api/notices", None)?;
    s.ok(
        "their list holds both: their own first, then their agent's own; their notices read whole",
        list == vec![(own.clone(), false), (id.clone(), true)] && notices.status == 200,
        json!({ "list": list, "notices": notices.status }),
    );

    // ---- asleep, a message in its agent's chat wakes it, and its agent answers
    let chat_name = s.named(api, &person, "clio-chat")?;
    let chat = s.create(api, &person, &chat_name)?;
    s.commit(&chat, &[("fragment.json", Some(CHAT_JSON))]);
    s.deploy(&chat);
    api.signed(&person, "PUT", &format!("/api/f/{chat_name}/members/{clio_id}"), Some(&json!({ "role": "editor" })))?;
    let (asleep, _) = put_to_sleep(s, api, &person, &id);
    let said = api.signed(&person, "POST", &format!("/api/f/{chat_name}/channels/chat"), Some(&json!({ "id": "own-1", "body": { "text": "hello on your own computer" } })))?;
    let answered = said.status == 200 && s.eventually(WAKE, || !agent_replies(&records(api, &person, &chat_name, "chat"), &clio_id).is_empty());
    let woke = phase(api, &person, &id);
    let theirs_slept = phase(api, &person, &own);
    s.ok(
        "asleep, a message in its agent's chat wakes its own computer, and its agent answers from there; their own computer is not woken for it",
        asleep && answered && woke == "awake" && theirs_slept != "awake" && theirs_slept != "starting",
        json!({ "said": said.status, "phase": woke, "their_own": theirs_slept }),
    );
    settings_show(s, api, &email, &id)?;

    // ---- a $200 seat keeps their own computer awake, never their agent's own
    let refs = |entries: Vec<Value>| -> Vec<String> { entries.iter().filter_map(|e| e["ref"].as_str().map(str::to_string)).collect() };
    let own_before = refs(super::ledger::entries(api, &person_id, &format!("awake:{own}:")));
    let seat = api.signed(&s.operator, "POST", "/api/admin/seats", Some(&json!({ "email": email, "kind": "seat_always_on" })))?;
    let on = seat.status == 200 && s.eventually(Duration::from_secs(30), || view(api, &person, &own).1["alwaysOn"] == true);
    let (_, agents_own) = view(api, &person, &id);
    s.ok("a $200 seat keeps their own computer awake, and their agent's own stays one that sleeps", on && agents_own["alwaysOn"] == false, json!({ "seat": seat.status, "agents_own": agents_own["alwaysOn"] }));
    let sleeps = api.signed(&person, "PUT", "/api/seat", Some(&json!({ "sleeps": true })))?;
    anyhow::ensure!(sleeps.status == 200, "their seat let sleep again: {sleeps}");
    // its sleep sends their own computer's awake time under the seat to
    // their ledger: covered, each row priced and charged nothing
    let (slept, _) = put_to_sleep(s, api, &person, &own);
    let mut covered = vec![];
    let sent = s.eventually(Duration::from_secs(30), || {
        covered = super::ledger::entries(api, &person_id, &format!("awake:{own}:")).into_iter().filter(|e| e["ref"].as_str().is_some_and(|r| !own_before.iter().any(|b| b == r))).collect();
        !covered.is_empty()
    });
    s.ok(
        "their $200 seat covers their own computer's awake time: its rows under the seat reach their ledger priced, and charged nothing",
        slept && sent && covered.iter().all(|e| e["entry"]["priced"]["charge"].as_i64().is_some_and(|p| p > 0) && e["entry"]["charge"] == 0),
        json!({ "slept": slept, "entries": covered }),
    );

    // ---- an agent made before its runtime ran alone, on its person's own
    // computer, goes to its own (the shell's move: agent-runtimes.js
    // `moveAlone`): made, assigned there, then taken off theirs; its chat
    // wakes its own computer from then, and it answers there; it goes
    // back to no other
    let mover = api.person()?;
    let theirs = api.signed(&mover, "POST", "/api/computers", Some(&json!({})))?.body["computer"].as_str().unwrap_or("").to_string();
    let birch = agent_of(s, api, &mover, "birch")?;
    let before = assign(api, &mover, &theirs, &birch)?;
    let birch_id = before.body["agents"][0]["identity"].as_str().unwrap_or("").to_string();
    let birch_chat = s.named(api, &mover, "birch-chat")?;
    let made = s.create(api, &mover, &birch_chat)?;
    s.commit(&made, &[("fragment.json", Some(CHAT_JSON))]);
    s.deploy(&made);
    api.signed(&mover, "PUT", &format!("/api/f/{birch_chat}/members/{birch_id}"), Some(&json!({ "role": "editor" })))?;
    // it ran there first, its chat followed (as an existing agent's is),
    // then that computer slept
    let said = api.signed(&mover, "POST", &format!("/api/f/{birch_chat}/channels/chat"), Some(&json!({ "id": "unmoved-1", "body": { "text": "hello on your person's computer" } })))?;
    let ran = said.status == 200 && s.eventually(WAKE, || !agent_replies(&records(api, &mover, &birch_chat, "chat"), &birch_id).is_empty());
    let (slept, _) = put_to_sleep(s, api, &mover, &theirs);
    let its = own_computer(api, &mover, &birch)?;
    let birchs = its.body["computer"].as_str().unwrap_or("").to_string();
    let moved = assign(api, &mover, &birchs, &birch)?;
    // a move cut short here goes on at a page's next load, which reads
    // their computer first: its fragment refuses that computer now (it runs
    // on its own), an answer, so nothing there is unread
    // (agent-runtimes.js `moveAlone` waits out `grantsUnread`)
    let (_, between) = view(api, &mover, &theirs);
    let unread = between["agents"].as_array().and_then(|l| l.iter().find(|a| a["fragment"] == birch.as_str())).map(|a| a["grantsUnread"].clone());
    let off = api.signed(&mover, "DELETE", &format!("/api/computers/{theirs}/agents/{birch}"), None)?;
    let list = listed(api, &mover);
    let (_, left) = view(api, &mover, &theirs);
    s.ok(
        "an agent that ran on its person's own computer goes to its own: made by its name, assigned there (theirs then reading nothing of it unread), then taken off theirs; their list holds both, theirs with no agent",
        before.status == 200
            && ran
            && slept
            && its.status == 200
            && birchs == fragment_core::computer::default_computer_of(&birch_id)
            && moved.status == 200
            && moved.body["agents"].as_array().map(|a| a.iter().map(|x| x["identity"].clone()).collect::<Vec<_>>()) == Some(vec![json!(birch_id)])
            && unread == Some(Value::Null)
            && off.status == 200
            && list == vec![(theirs.clone(), false), (birchs.clone(), true)]
            && left["agents"].as_array().is_some_and(Vec::is_empty),
        json!({ "before": before.status, "ran": ran, "slept": slept, "made": its.to_string(), "moved": moved.to_string(), "unread": unread, "off": off.to_string(), "list": list, "theirs": left["agents"] }),
    );
    let said = api.signed(&mover, "POST", &format!("/api/f/{birch_chat}/channels/chat"), Some(&json!({ "id": "moved-1", "body": { "text": "hello from your new computer" } })))?;
    let answered = said.status == 200 && s.eventually(WAKE, || agent_replies(&records(api, &mover, &birch_chat, "chat"), &birch_id).len() >= 2);
    let (woke, stayed) = (phase(api, &mover, &birchs), phase(api, &mover, &theirs));
    let back = assign(api, &mover, &theirs, &birch)?;
    s.ok(
        "moved, a message in its chat wakes its own computer and it answers from there, their own not woken; it goes back to no other computer (409)",
        answered && woke == "awake" && stayed != "awake" && stayed != "starting" && back.status == 409,
        json!({ "said": said.status, "phase": woke, "theirs": stayed, "back": back.to_string() }),
    );

    // ---- its agent deleted, it ends
    let rook = agent_of(s, api, &person, "rook")?;
    let rooks = own_computer(api, &person, &rook)?.body["computer"].as_str().unwrap_or("").to_string();
    let r = assign(api, &person, &rooks, &rook)?;
    let had = listed(api, &person).iter().any(|(c, _)| *c == rooks);
    // deleted awake, within its first meter's interval: its awake time
    // since is its person's still (Codex, FIN-1223)
    let woke = api.signed(&person, "POST", &format!("/api/computers/{rooks}/wake"), Some(&json!({})))?;
    let awake = woke.status == 200 && s.eventually(WAKE, || phase(api, &person, &rooks) == "awake");
    std::thread::sleep(Duration::from_secs(2));
    let gone = api.signed(&person, "DELETE", &format!("/api/f/{rook}"), None)?;
    let ended = s.eventually(ENDED, || view(api, &person, &rooks).0 == 404);
    let after = listed(api, &person);
    let remade = own_computer(api, &person, &rook)?;
    s.ok(
        "its agent deleted, its own computer ends with it: its view 404, gone from their list; a making named by it now is 404",
        r.status == 200 && had && gone.status == 200 && ended && !after.iter().any(|(c, _)| *c == rooks) && remade.status == 404,
        json!({ "deleted": gone.status, "list": after, "remade": remade.to_string() }),
    );
    let metered = super::ledger::entries(api, &person_id, &format!("awake:{rooks}:"));
    s.ok(
        "deleted awake, its own computer's awake time to its end reaches its person's ledger, charged: their $200 seat covers their own computer alone",
        awake && !metered.is_empty() && metered.iter().all(|e| e["entry"]["row"]["usage"]["ms"].as_u64().is_some_and(|ms| ms >= 2_000) && e["entry"]["charge"].as_i64().is_some_and(|c| c > 0)),
        json!({ "awake": awake, "entries": metered }),
    );

    // ---- its person wiped, it is wiped too: their dry run first, once the
    // deleted agent's computer is wiped to its end (its view is 404 from its
    // wipe's mark on, its saves and objects deleted after)
    let mut dry = None;
    let found = |r: &Value| -> Vec<String> { r["found"]["computers"].as_array().into_iter().flatten().filter_map(|c| c["computer"].as_str().map(str::to_string)).collect() };
    let only = s.eventually(ENDED, || {
        let r = api.signed(&wiper, "GET", &format!("/api/people/{email}/wipe"), None).ok();
        let done = r.as_ref().is_some_and(|r| r.status == 200 && found(&r.body) == [id.clone()]);
        dry = r;
        done
    });
    let dry = dry.context("the dry run answered")?;
    s.ok(
        "their dry run finds their agent's own computer beside their own (their deleted agent's, once its end is done, not)",
        only && dry.body["found"]["computer"]["computer"] == own.as_str(),
        json!({ "computers": found(&dry.body), "computer": dry.body["found"]["computer"] }),
    );
    let mut last = Value::Null;
    for _ in 0..20 {
        let r = api.signed(&wiper, "POST", &format!("/api/people/{email}/wipe"), Some(&json!({ "confirm": person_id })))?;
        last = r.body;
        if last["done"] == true {
            break;
        }
    }
    api.wiped(&person_id);
    let destroyed = s.eventually(ENDED, || view(api, &person, &id).0 != 200 && view(api, &person, &own).0 != 200);
    let after = api.signed(&wiper, "GET", &format!("/api/people/{person_id}/wipe"), None)?;
    s.ok(
        "their wipe takes their agent's own computer too: done, and nothing of theirs found after it",
        last["done"] == true && destroyed && after.body["found"].get("computers").is_none() && after.body["found"]["computer"]["saves"] == 0 && after.body["found"]["computer"]["backups"] == 0,
        json!({ "wipe": last, "after": after.body["found"] }),
    );
    Ok(())
}
