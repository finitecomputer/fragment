//! The Slack connector (templates/slack), end to end, in the computers lane
//! on its stub agent and Slack's fake (FIN-508): its owner's setup (the bot
//! token and signing secret as its secrets, `connect`), Slack's URL check,
//! the door (its owner binds it to their agent), pairing (a code its owner
//! sends the bot in a DM, confirmed); then
//! - its owner's DM reaches the agent as theirs, in the chat's own
//!   conversation, and the reply goes back to that DM;
//! - a teammate's mention in a channel reaches the agent as someone heard
//!   there, stamped the door's, with the channel's context; their turn is
//!   asked as them, in that room, and the reply goes to the message's
//!   thread, 👀 on it while the agent works;
//! - on a teammate's ask the agent acts for its owner, as if they had
//!   asked (FIN-896): its call to its owner's private app goes as its
//!   owner's same ask does, and its model call goes;
//! - a teammate's DM is a room of its own;
//! - a delivery not signed by its secret is refused, and one Slack sends
//!   again is taken once;
//! - turned off after it was paired (FIN-1289), its owner's delete (Settings'
//!   Remove) leaves nothing paired.
//!
//! A self-hosted stack without its public inbox allows no Slack (its
//! platform is not on the internet): its door is refused, and the rest
//! skipped. With one, it does (the public-inbox section).

use std::time::Duration;

use anyhow::Result;
use fragment_fakes::slack::{Slack, BOT_NAME, TEAM_NAME};
use serde_json::{json, Value};

use super::computers::agent_replies;
use super::jobs::records;
use crate::api::{Api, Call, Reply};
use crate::Suite;

const TOKEN: &str = "xoxb-e2e-slack-bot-token";
const SIGNING: &str = "e2e0slack0signing0secret0f1e2d3c";
const PAUL: &str = "U0E2EPAUL";
const MAPLE: &str = "U0E2EMAPLE";
const SAM: &str = "U0E2ESAM";
const DEPLOYS: &str = "C0E2EDEPLOY";

/// Who the checks are of: the lane's owner, their agent and its identity.
pub(super) struct Agent<'a> {
    pub owner: &'a crate::Keys,
    pub owner_id: &'a str,
    pub agent: &'a str,
    pub identity: &'a str,
    pub wake: Duration,
}

pub(super) fn checks(s: &mut Suite, api: &Api, c: &Agent<'_>) -> Result<()> {
    let slack = Slack::start(TOKEN)?;
    let name = s.named(api, c.owner, "slack")?;
    let made = api.create_with(c.owner, json!({ "name": name, "template": "slack" }))?;
    anyhow::ensure!(made.status == 200, "making the Slack connector: {made}");
    s.owned(&made.body, c.owner);
    if s.on_celld() {
        let r = api.signed(c.owner, "POST", &format!("/api/f/{name}/door"), Some(&json!({ "act": "link", "agent": c.agent })))?;
        s.ok("a self-hosted stack without its public inbox links no Slack: its owner's binding of the connector as their agent's door is refused, 403, as a connector the deployment does not allow", r.status == 403 && r.text.contains("does not allow"), &r);
        s.skip("the Slack connector end to end", "a self-hosted stack without its public inbox does not allow Slack, whose events need a way in from the internet (docs/self-host.md)");
        return Ok(());
    }
    let inbox = format!("{}/api/f/{name}/inbox", api.base);
    let hmac = json!({ "secret": "SLACK_SIGNING_SECRET", "header": "x-slack-signature", "prefix": "v0=", "signed": "v0:{x-slack-request-timestamp}:{body}", "fresh": "x-slack-request-timestamp", "within_s": 300 });
    let decl = fragment_core::inbox::HmacDecl::declared(serde_json::from_value(hmac.clone())?).map_err(anyhow::Error::msg)?;
    // Slack's delivery, signed by `key` as Slack signs one
    let deliver = |payload: &Value, key: &[u8]| -> Result<Reply> {
        let body = payload.to_string().into_bytes();
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs().to_string();
        let sig = decl.sign(key, &|h: &str| (h == "x-slack-request-timestamp").then(|| at.clone()), &body).unwrap_or_default();
        api.call(Call { method: "POST", url: inbox.clone(), body: Some(body), content_type: Some("application/json"), extra: vec![("x-slack-request-timestamp", at), ("x-slack-signature", sig)], ..Call::default() })
    };
    let ran = |r: &Reply| super::jobs::settle(api, c.owner, &name, r.body["runs"][0].as_i64().unwrap_or(0), &["succeeded", "held"], c.wake);
    let state = || api.op(c.owner, &name, "state", "state", json!({})).map(|r| r.body["result"].clone()).unwrap_or_default();

    // its secrets as its owner's page sets them, toward the fake's host
    for (key, value) in [("SLACK_SIGNING_SECRET", SIGNING), ("SLACK_BOT_TOKEN", TOKEN)] {
        let r = api.signed(c.owner, "PUT", &format!("/api/f/{name}/secrets/{key}"), Some(&json!({ "value": value, "hosts": ["127.0.0.1"] })))?;
        anyhow::ensure!(r.status == 200, "its secret {key}: {r}");
    }
    let r = api.op(c.owner, &name, "connect", "connect", json!({ "api": slack.url }))?;
    let connected = s.eventually(c.wake, || state()["bot"] == json!({ "name": BOT_NAME, "team": TEAM_NAME }));
    s.ok("its owner's connect checks the app's bot token and keeps its workspace and bot", r.status == 200 && connected, json!({ "connect": r.body, "state": state() }));

    // Slack's URL check: signed by another secret, refused; by its own,
    // answered with its challenge, and the page told Slack sends here
    let forged = deliver(&Slack::url_check("nope"), b"another secret")?;
    let check = deliver(&Slack::url_check("e2e-challenge-7f3a"), SIGNING.as_bytes())?;
    let verified = s.eventually(c.wake, || state()["verified"] == true);
    s.ok(
        "a delivery not signed by its signing secret is refused; Slack's URL check, signed, is answered with its challenge, and its setup says Slack sends here",
        forged.status == 403 && check.status == 200 && check.text == "e2e-challenge-7f3a" && verified,
        json!({ "forged": forged.status, "check": check.text, "state": state() }),
    );

    // bound as its agent's slack door, by its owner
    let r = api.signed(c.owner, "POST", &format!("/api/f/{name}/door"), Some(&json!({ "act": "link", "agent": c.agent })))?;
    s.ok("its owner binds it as their agent's slack door", r.status == 200 && r.body["door"] == "slack" && r.body["agent"] == c.agent, &r);

    // its owner pairs their own Slack account: the code, sent in a DM
    slack.person(PAUL, "Paul");
    slack.person(MAPLE, "Maple");
    slack.person(SAM, "Sam");
    let code = api.op(c.owner, &name, "pair", "pair", json!({}))?.body["result"]["code"].as_str().unwrap_or("").to_string();
    let proposed = ran(&deliver(&Slack::dm(PAUL, &format!("pair {code}"), "1790000001.000100"), SIGNING.as_bytes())?);
    let candidate = state()["pairing"]["candidate"].clone();
    let confirmed = api.op(c.owner, &name, "confirm", "confirm", json!({ "user": PAUL }))?;
    s.ok(
        "its owner pairs their Slack account: the code sent in a DM proposes it, and its owner confirms it; the code reaches no agent",
        proposed["output"]["proposed"] == true && candidate == json!({ "user": PAUL, "name": "Paul" }) && confirmed.status == 200 && state()["paired"]["name"] == "Paul" && records(api, c.owner, &name, "chat").is_empty(),
        json!({ "proposed": proposed, "candidate": candidate, "confirmed": confirmed.body }),
    );

    let sent_to = |channel: &str, text: &str| slack.sent().into_iter().find(|m| m["channel"] == channel && m["markdown_text"].as_str().is_some_and(|t| t.contains(text)));
    let chat = || records(api, c.owner, &name, "chat");
    let start_of = |turn: &Value| records(api, c.owner, &name, "work").into_iter().find(|r| r["body"]["kind"] == "turn.start" && r["body"]["turn"] == *turn).unwrap_or_default();

    // its owner's DM: theirs, in the chat's own conversation, answered in that DM
    let run = ran(&deliver(&Slack::dm(PAUL, "hello from slack", "1790000002.000100"), SIGNING.as_bytes())?);
    let rec = chat().into_iter().find(|r| r["body"]["text"] == "hello from slack").unwrap_or_default();
    let answered = s.eventually(c.wake, || sent_to(&format!("D{PAUL}"), "hello from slack").is_some());
    let reply = agent_replies(&chat(), c.identity).into_iter().find(|r| r["body"]["text"].as_str().is_some_and(|t| t.contains("hello from slack"))).unwrap_or_default();
    let start = start_of(&reply["body"]["turn"]);
    s.ok(
        "its owner's DM is published as theirs to their agent, through its slack door, in no room; it is asked as them, and the reply goes back to that DM",
        run["output"]["relayed"] == true && rec["body"]["relayed"] == json!({ "via": "slack", "for": c.owner_id, "agent": c.agent }) && rec["body"].get("room").is_none() && answered && start["body"]["asker"] == c.owner_id && start["body"].get("room").is_none_or(Value::is_null),
        json!({ "run": run, "record": rec, "sent": slack.sent(), "turn.start": start }),
    );

    // a teammate's mention in a channel: someone heard, in its room, with
    // what was said there before; asked as them; answered in its thread
    slack.channel(DEPLOYS, "deploys", vec![json!({ "ts": "1790000003.000100", "user": SAM, "text": "deploy started" })]);
    let asked = "is the deploy green?";
    let mention = Slack::mention(DEPLOYS, MAPLE, asked, "1790000004.000100");
    let run = ran(&deliver(&mention, SIGNING.as_bytes())?);
    let rec = chat().into_iter().find(|r| r["body"]["text"] == asked).unwrap_or_default();
    s.ok(
        "a teammate's mention in a channel is published as someone heard there, stamped the door's, with its room and what was said there just before",
        run["output"]["heard"] == true
            && rec["author"] == "door"
            && rec["body"]["heard"] == json!({ "via": "slack", "from": MAPLE, "name": "Maple" })
            && rec["body"]["room"] == json!({ "id": DEPLOYS, "name": "#deploys", "thread": "1790000004.000100" })
            && rec["body"]["context"] == json!([{ "name": "Sam", "text": "deploy started", "at": 1_790_000_003_000i64 }])
            && rec["body"].get("relayed").is_none(),
        json!({ "run": run, "record": rec }),
    );
    let threaded = s.eventually(c.wake, || sent_to(DEPLOYS, asked).is_some_and(|m| m["thread_ts"] == "1790000004.000100"));
    let reply = agent_replies(&chat(), c.identity).into_iter().find(|r| r["body"]["text"].as_str().is_some_and(|t| t.contains(asked))).unwrap_or_default();
    let start = start_of(&reply["body"]["turn"]);
    let eyes_of = || slack.reactions().into_iter().filter(|r| r["timestamp"] == "1790000004.000100").collect::<Vec<Value>>();
    // its turn's end takes it off (FIN-1294), once
    s.eventually(c.wake, || eyes_of().len() == 2);
    let eyes = eyes_of();
    s.ok(
        "its agent answers them asked as them (`slack:<user>`), in that room, and the reply goes to the message's thread, 👀 on it until its turn ends",
        threaded
            && start["body"]["asker"] == format!("slack:{MAPLE}")
            && start["body"]["room"] == DEPLOYS
            && reply["body"]["room"] == DEPLOYS
            && eyes.iter().map(|r| r["method"].as_str().unwrap_or("")).collect::<Vec<_>>() == ["reactions.add", "reactions.remove"],
        json!({ "sent": slack.sent(), "reply": reply, "turn.start": start, "reactions": eyes }),
    );
    let twice = ran(&deliver(&mention, SIGNING.as_bytes())?);
    s.ok("a delivery Slack sends again is taken once", twice["output"]["ignored"] == "taken already", &twice);

    // how a teammate's turns end (FIN-1294, applib/turn-status.mjs): one
    // that says nothing takes its 👀 off and says nothing; one that fails
    // says so in its thread, by the bot's name (a room's people know it so),
    // its 👀 off too
    let eyes_on = |ts: &str| slack.reactions().into_iter().filter(|r| r["timestamp"] == ts).map(|r| r["method"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>();
    let in_thread = |ts: &str| slack.sent().into_iter().filter(|m| m["channel"] == DEPLOYS && m["thread_ts"] == ts).collect::<Vec<_>>();
    ran(&deliver(&Slack::mention(DEPLOYS, MAPLE, "end this turn with exactly [silent]", "1790000009.000100"), SIGNING.as_bytes())?);
    ran(&deliver(&Slack::mention(DEPLOYS, MAPLE, "the message that fails", "1790000010.000100"), SIGNING.as_bytes())?);
    let off = s.eventually(c.wake, || eyes_on("1790000009.000100") == ["reactions.add", "reactions.remove"] && eyes_on("1790000010.000100") == ["reactions.add", "reactions.remove"]);
    let failed = in_thread("1790000010.000100");
    s.ok(
        "a teammate's turn that says nothing takes its 👀 off and says nothing; one that fails says so in its thread, by the bot's name, its 👀 off too",
        off && in_thread("1790000009.000100").is_empty() && failed.len() == 1 && failed[0]["markdown_text"].as_str().is_some_and(|t| t.ends_with(" could not finish: the script was asked to fail.") && !t.starts_with("Your agent")),
        json!({ "sent": slack.sent(), "reactions": slack.reactions() }),
    );

    // its owner shared it into this room (their door): on a teammate's
    // ask it acts for its owner, as if they had asked (FIN-896). Its
    // owner's app, the agent an editor there, Maple no member
    let private = s.named(api, c.owner, "slack-private")?;
    let app = s.create(api, c.owner, &private)?;
    s.commit(&app, &[("applib/format.mjs", Some(super::computers::FORMAT_MJS))]);
    super::app::ship(s, &app, super::computers::WHOAMI_APP, super::computers::WHOAMI_JSON);
    let r = api.signed(c.owner, "PUT", &format!("/api/f/{private}/members/{}", c.identity), Some(&json!({ "role": "editor" })))?;
    anyhow::ensure!(r.status == 200, "the agent in its owner's app: {r}");
    let whoami = |id: &str| format!("fetch http://api.fragment.internal/api/f/{private}/ops/whoami with {} in x-fragment-agent posting {{\"id\":\"{id}\",\"input\":{{}}}}", c.agent);
    let here = format!("fetch http://api.fragment.internal/f/{name}/ with {} in x-fragment-agent", c.agent);
    // the agent's reply to the chat's record of `text`, by its turn
    let said_to = |text: &str| -> String {
        let seq = chat().into_iter().rev().find(|r| r["body"]["text"] == text).and_then(|r| r["seq"].as_i64()).unwrap_or(0);
        let turn = super::computers::turn_of(c.agent, &name, "chat", seq);
        let reply = || agent_replies(&chat(), c.identity).into_iter().find(|r| r["body"]["turn"] == turn.as_str());
        s.eventually(c.wake, || reply().is_some());
        reply().and_then(|r| r["body"]["text"].as_str().map(str::to_string)).unwrap_or_default()
    };
    let theirs = format!("{} then {here}", whoami("heard-private"));
    ran(&deliver(&Slack::mention(DEPLOYS, MAPLE, &theirs, "1790000006.000100"), SIGNING.as_bytes())?);
    let maples = said_to(&theirs);
    let owners_ask = whoami("owner-private");
    ran(&deliver(&Slack::dm(PAUL, &owners_ask, "1790000007.000100"), SIGNING.as_bytes())?);
    // The stub appends the bridge's audience note after the fetched JSON.
    // Check both parts so a missing private marker cannot pass unnoticed.
    let owner_reply = said_to(&owners_ask);
    let (owners, note) = owner_reply.split_once("\n\n(told: ").unwrap_or((&owner_reply, ""));
    // and its model call, which its owner's account pays (their own key too)
    let decide = "decide kale chips";
    ran(&deliver(&Slack::mention(DEPLOYS, MAPLE, decide, "1790000008.000100"), SIGNING.as_bytes())?);
    let decided = said_to(decide);
    s.ok(
        "only the paired DM gets the private Slack audience note",
        note.starts_with("This turn is a private Slack DM with your paired owner.") && maples.contains("a room others share") && !maples.contains("a private Slack DM"),
        &owner_reply,
    );
    let (in_app, in_chat) = maples.split_once(" then ").unwrap_or((maples.as_str(), ""));
    let whose = |said: &str| serde_json::from_str::<Value>(said.strip_prefix("fetched 200: ").unwrap_or("")).map(|v| v["result"].clone()).unwrap_or(Value::Null);
    s.ok(
        "on a teammate's ask the agent acts for its owner, as if they had asked: its call to its owner's private app (the agent an editor there) goes as its owner's same ask does, its call in the chat goes, and its model call goes",
        in_app.starts_with("fetched 200") && whose(in_app) == whose(owners) && whose(owners)["role"] == "editor" && in_chat.starts_with("fetched 200") && decided.starts_with("decided: "),
        json!({ "maple": maples, "owner": owners, "decided": decided }),
    );

    // a teammate's DM: a room of its own
    let run = ran(&deliver(&Slack::dm(MAPLE, "a quiet question", "1790000005.000100"), SIGNING.as_bytes())?);
    let rec = chat().into_iter().find(|r| r["body"]["text"] == "a quiet question").unwrap_or_default();
    let answered = s.eventually(c.wake, || sent_to(&format!("D{MAPLE}"), "a quiet question").is_some());
    s.ok(
        "a teammate's DM is heard in a room of its own, and answered in that DM",
        run["output"]["heard"] == true && rec["body"]["room"] == json!({ "id": format!("D{MAPLE}"), "name": "DM" }) && answered,
        json!({ "run": run, "record": rec, "sent": slack.sent() }),
    );

    // a door that stops working says so (FIN-1294, B2): its token revoked,
    // its agent's reply that Slack refuses (`invalid_auth`, as the fake
    // refuses any token but its bot's) ends its run, which succeeds saying
    // so, never held (five held would pause its triggers), and keeps it as
    // its door's trouble, which Settings says; a connect with its token
    // again mends it, and it relays again
    const REFUSED: &str = "Slack refused your app's token: set it up again.";
    let token = |value: &str| api.signed(c.owner, "PUT", &format!("/api/f/{name}/secrets/SLACK_BOT_TOKEN"), Some(&json!({ "value": value, "hosts": ["127.0.0.1"] })));
    let mirrors = || api.signed(c.owner, "GET", &format!("/api/f/{name}/runs?op=mirror&limit=50"), None).map(|r| r.body.clone()).unwrap_or_default();
    let held = |runs: &Value| runs["counts"]["held"].as_u64().unwrap_or(0);
    let listed = mirrors();
    let (before, since) = (held(&listed), listed["runs"][0]["id"].as_i64().unwrap_or(0));
    anyhow::ensure!(token("xoxb-revoked-by-its-workspace")?.status == 200, "its token replaced");
    let run = ran(&deliver(&Slack::dm(PAUL, "after its token was revoked", "1790000020.000100"), SIGNING.as_bytes())?);
    let mut refused = Value::Null;
    s.eventually(c.wake, || {
        refused = super::jobs::first_after(api, c.owner, &name, "mirror", since, |r| r["output"]["refused"] == REFUSED);
        !refused.is_null()
    });
    let (after, trouble) = (held(&mirrors()), state()["refused"].clone());
    anyhow::ensure!(token(TOKEN)?.status == 200, "its token put back");
    let r = api.op(c.owner, &name, "connect", "connect-after-revoke", json!({ "api": slack.url }))?;
    let mended = s.eventually(c.wake, || state()["refused"].is_null());
    let back = "after its token was put right";
    ran(&deliver(&Slack::dm(PAUL, back, "1790000021.000100"), SIGNING.as_bytes())?);
    let answered = s.eventually(c.wake, || sent_to(&format!("D{PAUL}"), back).is_some());
    s.ok(
        "its token revoked, its agent's reply that Slack refuses ends its run, which succeeds saying so, never held, and keeps it as its door's trouble; a connect with its token again mends it, and its owner's DM is answered again",
        run["output"]["relayed"] == true && refused["status"] == "succeeded" && refused["output"] == json!({ "sent": 0, "why": "refused", "refused": REFUSED }) && after == before && trouble == REFUSED && r.status == 200 && mended && answered,
        json!({ "intake": run, "mirror": refused, "held": [before, after], "refused": trouble, "connect": r.body, "sent": slack.sent() }),
    );

    // its admin turns Slack off after its owner paired it (the lever, on
    // this connector alone, stands in for the deployment's `messengers`,
    // FIN-1289): its way out is Settings' Remove, the platform's delete,
    // which needs no egress (#1932's review); its pairing, secrets and
    // binding go with it
    let lever = |p: Value| api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "connectors", "policy": p })));
    anyhow::ensure!(lever(json!([{ "id": "simplex" }]))?.status == 200, "the connectors lever");
    let before = state();
    let gone = api.signed(c.owner, "DELETE", &format!("/api/f/{name}"), None)?;
    let door = api.signed(c.owner, "GET", &format!("/api/f/{name}/door"), None)?;
    let after = api.op(c.owner, &name, "state", "state-removed", json!({}))?;
    s.ok(
        "Slack turned off after its owner paired it: its owner's delete (Settings' Remove) goes, and leaves nothing paired: no connector, binding or state left to read",
        before["paired"]["name"] == "Paul" && gone.status == 200 && door.status == 404 && after.status == 404,
        json!({ "before": before, "delete": gone.body, "door": door.status, "state": [after.status, after.body] }),
    );
    Ok(())
}
