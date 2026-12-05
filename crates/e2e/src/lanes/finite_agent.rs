//! Finite Agent end-to-end lane under real `wrangler dev` (`workerd`):
//! - Split-Wasm `FiniteAgent` DO lazy-loaded from `cell/build/finite-agent`
//! - Owner assignment (`/api/finite-agents/<agent>/assign`) & `WakeJoined` auto-subscribe
//! - Live chat turn via Fragment One Pipe (`models.rs` + `Ledger`), real `env.LOADER`
//!   airgapped codemode sandbox (`globalOutbound: null`), live `__live` draft streaming,
//!   and `turn.start` / `turn.step` / `rp:<turn>:1` / `turn.end` chat records
//! - Cross-chat `Hybrid` DO-SQLite recall between two private chats
//! - Strict `AccessScope::SingleChat` privacy isolation in a shared multi-human chat

use std::time::Duration;

use anyhow::{Context, Result};
use fragment_fakes::workers_ai::{Pace, Reply};
use fragment_nip98::Keys;
use serde_json::{json, Value};

use super::computers::{agent_replies, members_only, turn_of, work_of, AGENT_JSON};
use super::jobs::records;
use super::ledger::entries;
use crate::api::{Api, Socket};
use crate::{Need, Suite};

const WAIT: Duration = Duration::from_secs(30);

fn wait_subscribed(s: &Suite, api: &Api, owner: &Keys, chat: &str) -> bool {
    s.eventually(WAIT, || {
        let Ok(r) = api.signed(owner, "GET", &format!("/api/f/{chat}/subscriptions"), None) else {
            return false;
        };
        r.status == 200
            && r.body["subscriptions"]
                .as_array()
                .is_some_and(|subs| subs.iter().any(|sub| sub["channel"] == "chat" && sub["wake"] == true))
    })
}

fn make_chat(s: &mut Suite, api: &Api, owner: &Keys, label: &str, title: &str, agent_id: &str) -> Result<String> {
    let name = s.named(api, owner, label)?;
    let r = api.create_with(owner, json!({ "name": name, "template": "chat", "title": title }))?;
    anyhow::ensure!(r.status == 200, "create chat {label}: {r}");
    s.owned(&r.body, owner);
    let r = api.signed(owner, "PUT", &format!("/api/f/{name}/members/{agent_id}"), Some(&json!({ "role": "editor" })))?;
    anyhow::ensure!(r.status == 200, "add finite agent to {name}: {r}");
    Ok(name)
}

fn last_tool_content(call_body: &Value) -> String {
    call_body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .find(|m| m["role"] == "tool")
        .and_then(|m| m["content"].as_str())
        .unwrap_or("")
        .to_string()
}

pub fn finite_agent(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("finite-agent", &[Need::Fakes, Need::Node, Need::Levers]) {
        return Ok(());
    }
    let owner = api.person()?;
    let owner_id = api.identity(&owner)?;
    let bob = api.person()?;
    let bob_id = api.identity(&bob)?;

    // ---- 1. Create an agent fragment and assign it to FiniteAgent (no Docker container).
    let agent = s.named(api, &owner, "finite-agent")?;
    let c = s.create(api, &owner, &agent)?;
    s.commit(&c, &[("fragment.json", Some(AGENT_JSON))]);
    s.deploy(&c);
    members_only(api, &owner, &agent)?;

    let refused = api.signed(&bob, "POST", &format!("/api/finite-agents/{agent}/assign"), Some(&json!({})))?;
    s.ok("a stranger cannot assign someone else's agent fragment to FiniteAgent", refused.status == 403, &refused);

    let assigned = api.signed(&owner, "POST", &format!("/api/finite-agents/{agent}/assign"), Some(&json!({ "model": "medium" })))?;
    let identity = assigned.body["identity"].as_str().unwrap_or("").to_string();
    s.ok(
        "the owner assigns their agent fragment to FiniteAgent without starting a container",
        assigned.status == 200
            && assigned.body["ok"] == true
            && assigned.body["finite"] == format!("finite:{agent}")
            && !identity.is_empty(),
        &assigned,
    );

    let st = api.signed(&owner, "GET", &format!("/api/finite-agents/{agent}/status"), None)?;
    s.ok(
        "FiniteAgent's status reports its assigned agent, owner, identity, and empty memory",
        st.status == 200 && st.body["agent"] == agent && st.body["identity"] == identity && st.body["messages"] == 0,
        &st,
    );

    // ---- 2. Private chat 1: WakeJoined auto-subscribes, env.LOADER runs airgapped JS,
    //         live drafts stream over __live, chat records + One Pipe ledger settle.
    let chat1 = make_chat(s, api, &owner, "fa-chat1", "Private Chat One", &identity)?;
    let sub1 = wait_subscribed(s, api, &owner, &chat1);
    s.ok("adding the Finite Agent to a chat auto-subscribes its finite:<agent> wake", sub1, &chat1);

    let mut page = Socket::open(api, &chat1, "__live", Some(&owner), None)?;
    page.until("hello", 5)?;
    page.send(&json!({ "type": "subscribe", "channel": "chat", "after": 0 }))?;
    page.until("subscribed", 20)?;
    page.patience(WAIT)?;

    let ledger_before = entries(api, &owner_id, "aig:").len();
    let ai_before = s.ai.calls().len();
    let code_chat1 = r#"
const frags = await fragments.list();
let outboundBlocked = false;
try {
  await fetch("https://example.com");
} catch (_e) {
  outboundBlocked = true;
}
const recent = await memory.recent({ limit: 5 });
return {
  fragCount: frags.length,
  outboundBlocked,
  recentCount: recent.length,
  firstMsg: recent[0]?.text ?? null,
};
"#;
    let answer1 = "Noted! Your favorite color is cobalt blue and the sandbox is airgapped.";
    s.ai.reply_next(&[
        Reply::Tools(vec![("run_code".into(), json!({ "code": code_chat1 }))]),
        Reply::Text(answer1.into()),
    ]);
    s.ai.pace_next(&[
        Pace { every_ms: 0, thinking: 0, hold_ms: 0 },
        Pace { every_ms: 280, thinking: 0, hold_ms: 0 },
    ]);

    let post1 = api.signed(
        &owner,
        "POST",
        &format!("/api/f/{chat1}/channels/chat"),
        Some(&json!({ "id": "u1", "body": { "text": "Remember this: my favorite color is cobalt blue." } })),
    )?;
    anyhow::ensure!(post1.status == 200, "post chat1: {post1}");
    let seq1 = post1.body["record"]["seq"].as_i64().context("post1 seq")?;
    let turn1 = turn_of(&agent, &chat1, "chat", seq1);

    let mut drafts: Vec<String> = Vec::new();
    let mut final_rec = Value::Null;
    for _ in 0..120 {
        let Ok(frame) = page.next() else { break };
        if frame["type"] == "draft" && frame["turn"] == turn1 {
            if let Some(t) = frame["text"].as_str().filter(|s| !s.is_empty()) {
                drafts.push(t.to_string());
            }
        } else if frame["type"] == "record" && frame["body"]["turn"] == turn1 {
            final_rec = frame;
            break;
        }
    }
    page.close();

    let work1 = work_of(&records(api, &owner, &chat1, "work"), &turn1);
    let has_start = work1.iter().any(|w| w["body"]["kind"] == "turn.start");
    let has_step = work1.iter().any(|w| w["body"]["kind"] == "turn.step");
    let has_end = work1.iter().any(|w| w["body"]["kind"] == "turn.end" && w["body"]["outcome"] == "done");
    let calls1 = s.ai.calls()[ai_before..].to_vec();
    let tool_out1 = calls1.get(1).map(|c| last_tool_content(&c.body)).unwrap_or_default();
    let tool_json1: Value = serde_json::from_str(&tool_out1).unwrap_or(Value::Null);

    s.ok(
        "FiniteAgent streams live drafts over __live, posts turn.start/turn.step/reply/turn.end, and runs airgapped env.LOADER codemode",
        !drafts.is_empty()
            && final_rec["body"]["text"] == answer1
            && has_start
            && has_step
            && has_end
            && calls1.len() == 2
            && tool_json1["outboundBlocked"] == true
            && tool_json1["fragCount"].as_u64().is_some_and(|n| n >= 2)
            && tool_json1["firstMsg"].as_str().is_some_and(|m| m.contains("cobalt blue")),
        json!({ "drafts": drafts, "final": final_rec, "work": work1, "tool": tool_out1, "calls": calls1.len() }),
    );

    let charged = s.eventually(WAIT, || entries(api, &owner_id, "aig:").len() > ledger_before);
    s.ok("FiniteAgent's One Pipe model calls are metered to its owner's ledger", charged, json!({ "before": ledger_before, "after": entries(api, &owner_id, "aig:").len() }));

    // ---- 3. Private chat 2: cross-chat Hybrid DO-SQLite recall finds chat 1's facts.
    let chat2 = make_chat(s, api, &owner, "fa-chat2", "Private Chat Two", &identity)?;
    let sub2 = wait_subscribed(s, api, &owner, &chat2);
    anyhow::ensure!(sub2, "chat2 wake subscription");

    let ai_before2 = s.ai.calls().len();
    let code_chat2 = r#"
const hits = await memory.search("cobalt");
const rows = await memory.sql("SELECT chat_id, kind, text FROM log WHERE text LIKE '%cobalt%'");
return { hitCount: hits.length, sqlCount: rows.length, sample: hits[0]?.text ?? "" };
"#;
    let answer2 = "From Private Chat One, your favorite color is cobalt blue.";
    s.ai.reply_next(&[
        Reply::Tools(vec![("run_code".into(), json!({ "code": code_chat2 }))]),
        Reply::Text(answer2.into()),
    ]);

    let post2 = api.signed(
        &owner,
        "POST",
        &format!("/api/f/{chat2}/channels/chat"),
        Some(&json!({ "id": "u2", "body": { "text": "What is my favorite color?" } })),
    )?;
    anyhow::ensure!(post2.status == 200, "post chat2: {post2}");
    let seq2 = post2.body["record"]["seq"].as_i64().context("post2 seq")?;
    let turn2 = turn_of(&agent, &chat2, "chat", seq2);
    let replied2 = s.eventually(WAIT, || {
        agent_replies(&records(api, &owner, &chat2, "chat"), &identity)
            .iter()
            .any(|r| r["body"]["turn"] == turn2 && r["body"]["text"] == answer2)
    });
    let calls2 = s.ai.calls()[ai_before2..].to_vec();
    let tool_out2 = calls2.get(1).map(|c| last_tool_content(&c.body)).unwrap_or_default();
    let tool_json2: Value = serde_json::from_str(&tool_out2).unwrap_or(Value::Null);
    s.ok(
        "a second private chat recalls facts from the first chat via memory.search and memory.sql",
        replied2
            && tool_json2["hitCount"].as_u64().is_some_and(|n| n >= 1)
            && tool_json2["sqlCount"].as_u64().is_some_and(|n| n >= 1)
            && tool_json2["sample"].as_str().is_some_and(|m| m.contains("cobalt blue")),
        json!({ "replied": replied2, "tool": tool_out2 }),
    );

    // ---- 4. Shared chat with Bob: AccessScope::SingleChat isolates private chats and blocks memory.sql.
    let shared = make_chat(s, api, &owner, "fa-shared", "Shared Room", &identity)?;
    let add_bob = api.share(&shared, &bob_id, "editor")?;
    anyhow::ensure!(add_bob.status == 200, "add bob to shared chat: {add_bob}");
    let sub_shared = wait_subscribed(s, api, &owner, &shared);
    anyhow::ensure!(sub_shared, "shared chat wake subscription");

    let ai_before3 = s.ai.calls().len();
    let code_shared = r#"
const hits = await memory.search("cobalt");
let sqlBlocked = false;
try {
  await memory.sql("SELECT text FROM log");
} catch (_e) {
  sqlBlocked = true;
}
return { hitCount: hits.length, sqlBlocked };
"#;
    let answer3 = "I cannot access private chats from a shared room.";
    s.ai.reply_next(&[
        Reply::Tools(vec![("run_code".into(), json!({ "code": code_shared }))]),
        Reply::Text(answer3.into()),
    ]);

    let post3 = api.signed(
        &bob,
        "POST",
        &format!("/api/f/{shared}/channels/chat"),
        Some(&json!({ "id": "u3", "body": { "text": "Do you know the owner's favorite color?" } })),
    )?;
    anyhow::ensure!(post3.status == 200, "post shared: {post3}");
    let seq3 = post3.body["record"]["seq"].as_i64().context("post3 seq")?;
    let turn3 = turn_of(&agent, &shared, "chat", seq3);
    let replied3 = s.eventually(WAIT, || {
        agent_replies(&records(api, &owner, &shared, "chat"), &identity)
            .iter()
            .any(|r| r["body"]["turn"] == turn3 && r["body"]["text"] == answer3)
    });
    let calls3 = s.ai.calls()[ai_before3..].to_vec();
    let tool_out3 = calls3.get(1).map(|c| last_tool_content(&c.body)).unwrap_or_default();
    let tool_json3: Value = serde_json::from_str(&tool_out3).unwrap_or(Value::Null);
    s.ok(
        "a shared multi-human chat enforces SingleChat isolation (0 private hits and memory.sql refused)",
        replied3 && tool_json3["hitCount"] == 0 && tool_json3["sqlBlocked"] == true,
        json!({ "replied": replied3, "tool": tool_out3 }),
    );

    // ---- 5. Unassign cleans up cleanly.
    let un = api.signed(&owner, "DELETE", &format!("/api/finite-agents/{agent}/assign"), None)?;
    let st_after = api.signed(&owner, "GET", &format!("/api/finite-agents/{agent}/status"), None)?;
    s.ok(
        "unassigning clears the FiniteAgent assignment cleanly",
        un.status == 200 && st_after.status == 200 && st_after.body["agent"].is_null(),
        json!({ "unassign": un.body, "status": st_after.body }),
    );

    Ok(())
}
