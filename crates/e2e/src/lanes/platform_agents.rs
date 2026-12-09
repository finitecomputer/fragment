//! The platform host (docs/cloudflare-v1.md, decision 15; cell/src/
//! finite_agent.rs): an operator puts an agent of theirs on the platform,
//! which needs no computer. Added to a chat, it answers what is for it,
//! with the records a computer's agent writes (docs/chat-records.md): its
//! claim, its reply drafted then posted, and its end; what is for someone
//! else starts nothing. Anyone else is refused. The shell's reads say who
//! may choose it and where an agent runs. Taken off the platform it
//! answers nothing, and put back it answers again. Valid and invalid.

use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use fragment_nip98::Keys;
use serde_json::{json, Value};

use super::computers::{turn_of, work_of, QUEUE_DRAIN};
use super::jobs::records;
use crate::api::Api;
use crate::{Need, Suite};

/// How long a turn on the platform may take to end: a wake, the alarm,
/// and the scripted model's reply.
const TURN_WITHIN: Duration = Duration::from_secs(60);

pub fn platform_agents(s: &mut Suite, api: &Api) -> Result<()> {
    // the operator's key; the scripted model, whose echo the reply carries
    if !s.section_using("platform-agents", &[Need::Deployment, Need::Operator, Need::Fakes], &[]) {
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
    let off = api.signed(&op, "DELETE", &format!("/api/platform/agents/{agent}"), None)?;
    anyhow::ensure!(off.status == 200, "taken off at the end: {off}");
    Ok(())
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
