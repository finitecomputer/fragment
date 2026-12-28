//! Computers (docs/computers.md): the generic Computer Durable Object
//! against the stub image (`images/stub`: the bridge with its scripted
//! runtime), under `wrangler dev` with Docker. The platform side names no
//! runtime, so these checks pass with the stub exactly as with Hermes
//! (the real-Hermes lane runs the same flows on our Hermes image).
//!
//! A person makes their computer and assigns an agent fragment to it; the
//! agent, an editor of its own fragment, joins a chat, and the platform
//! posts `joined` on the agent's `tasks` and wakes the computer (no one
//! posts it by hand). Woken, the guest subscribes to the chat as the agent
//! (a wake subscription, which only a computer's egress makes) and
//! answers a message, a tool step on `work`. A page sees a reply's draft
//! live, then the reply; the turn's asker stops a turn; only the agent's
//! owner answers its prompt; a reply carries a file. The swap lends the
//! agent every connection its owner has unless its owner narrows them
//! (decision 44). Put to sleep, a record on the chat wakes it, its `/data`
//! restored, and nothing is answered twice. A message as an idle sleep
//! saves cancels that sleep, and is answered on the container still
//! there, with no start. A second agent on the same
//! computer answers when @mentioned, the lead otherwise. Its ports answer
//! its owner on its own origin through a one-time ticket, in a tab or in a
//! frame of the platform's page (frames.rs, `computer_ports`), and no one
//! else.
//! Its agent's routines are scheduled records on its own agent fragment
//! (decision 38), which its owner and the agent itself (that fragment's
//! editor) add; a restart of the computer, or of the platform, keeps them;
//! one due wakes it asleep, and so does its agent being added to a new
//! chat, which it then follows at once. A $200
//! seat's computer stays awake unless its owner lets it sleep, and one made
//! while the registry fails the ask for its seat's push fails its making,
//! and made again, stays awake all the same.

use std::time::Duration;

use anyhow::Result;
use serde_json::{json, Value};

use sha2::{Digest, Sha256};

use super::jobs::{events, records};
use super::ledger::{charged, entries, quiet, usage};
use crate::api::{Api, Call, Socket};
use super::credentials::{grant_checks, model_checks, org_ask_checks, org_vault_checks, own_move_checks, own_signin_moved_checks, placeholder, swap_checks, uses_checks, vault_after_wake, vault_ask_checks, vault_checks, vault_while_asleep, Swapping, GRANT_CHECKS, MODEL_CHECKS, OWN_MOVE_CHECKS, OWN_SIGNIN_MOVED_CHECKS, SWAP_CHECKS, VAULT_AFTER_WAKE, VAULT_ASK_CHECKS, VAULT_CHECKS, ORG_ASK_CHECKS, ORG_VAULT_CHECKS};
use crate::{Suite, SWAP_CONNECTION, SWAP_CONNECTION_HOST};

pub(super) const CHAT_JSON: &[u8] = br#"{ "channels": { "chat": { "read": "public", "post": "viewer" }, "work": { "read": "viewer", "post": "editor" } } }"#;
pub(super) const AGENT_JSON: &[u8] = br#"{ "channels": { "tasks": { "read": "editor", "post": "editor" } } }"#;

/// A plain fragment (shared by link, as one made with no template is) made
/// members only before it runs as an agent, as one made from the agent
/// template is: one shared past its owner is not made an agent (FIN-544).
pub(super) fn members_only(api: &Api, keys: &crate::Keys, name: &str) -> Result<()> {
    let r = api.signed(keys, "PUT", &format!("/api/f/{name}/visibility"), Some(&json!({ "visibility": "members" })))?;
    anyhow::ensure!(r.status == 200, "{name} made members-only: {r}");
    Ok(())
}
/// A start of the stub, its restore, and its bridge's first follow: well
/// under this on any machine that built the image.
const WAKE: Duration = Duration::from_secs(90);
/// A record's wake reaches its computer through the delivery queue, which
/// batches for up to a second: a sleep asked for sooner is followed by
/// that wake, and the computer starts again (the newest push wins, so no
/// wake is lost to a sleep). The lane lets the queue drain before its
/// owner's sleeps.
pub(super) const QUEUE_DRAIN: Duration = Duration::from_secs(3);

/// The app `asker_checks` asks: it tells whom it was told (`whoami`), and
/// has an op for editors and up (`backstage`).
pub(super) const WHOAMI_APP: &[u8] = include_bytes!("../../fixtures/chat.mjs");
pub(super) const WHOAMI_JSON: &[u8] = include_bytes!("../../fixtures/chat.json");
pub(super) const FORMAT_MJS: &[u8] = include_bytes!("../../fixtures/format.mjs");
const SAYS_APP: &[u8] = include_bytes!("../../fixtures/says.mjs");
const SAYS_JSON: &[u8] = include_bytes!("../../fixtures/says.json");

/// Whose ask a turn is (FIN-720; docs/api.md, "An agent's computer proves
/// who asked"): the checks `asker_checks` makes, as a run without the stub
/// or the fakes skips them.
const ASKER_CHECKS: &[&str] = &[
    "someone else in its owner's chat asks the agent, and its call for its owner goes as them, proven by their mandate: the app is told them, at their own role; its owner's same ask is its owner's",
    "held to their role: what only editors may do (they a viewer) is refused, though its owner's same ask goes",
    "each asks it to post under one id: each post is their own record, keyed by whom it posts for, as a call's id is",
    "each asks it to run a job (Calories' summary of their day): the job is told whose ask it runs, as an op is, reads their own entries, and answers them, its owner's own ask too",
    "a schedule they make in the chat is their ask each time it fires: the chat's own record, written for them, and the agent's call goes as them",
    "on their ask it spends its owner's credit on a paid tool (spend on until its owner says), and asks its owner before using their accounts (off until they say): its call refused, saying whom it asked, reaching no provider, and one card in the chat, the platform's, asking its owner alone; asked again while open, the same card",
    "only its owner answers the card, in its one shape: their answer refused, and its owner's words no answer (400); its owner's Allow once closes it and starts no turn, and lends the account to their next ask alone: its answer posted again allows nothing more, and the one after asks again",
    "its owner's Always here turns accounts on in that chat's lend, as its switch does, and their next asks are given the account",
    "its owner switches spend off and accounts on in that chat: their next ask of the paid tool asks its owner, reaching no provider, and is given the account; switched back, it asks again, and its owner's No closes the card, lending nothing",
    "where its owner is not in the chat they ask in (the agent in their own chat without her), the card goes to its owner's own chat with the agent, naming theirs and offering no Always here (refused, 400), and her Allow once there lends it to their next ask in theirs",
    "in its owner's own chat (a chat as a person makes one), shared with them, their ask is hers, as if she had asked (FIN-896): given her account, with no card",
    "its owner asks it in her own chat to delete her app, and they ask it to delete her board: each a confirm card for her where it was asked, the app and the board kept; her own delete, then Yes, closes the card. While her turns are open in two chats, her ask asks in neither (409): a confirm names what it is about",
    "its owner's invites are answered for its owner alone: its owner's own ask lists them (`for`, which they take, kept), and theirs is refused",
    "its computer has no word on its turns (the place opens them): the route it told them on is gone, and its call for its owner on their ask still goes as them",
    "nor can it say their turn is its owner's: its call for its owner on their ask still goes as them",
    "on their ask, its call as itself is held to them too: refused in its owner's app where they are no member, though the agent is, by its API and by its site; its owner's same asks go, for its owner by its API (its route takes whom it acts for) and as the agent on its site",
    "an Allow once is bound to their next words as they are posted: in an app's chat that keeps two records, those words pushed out by their ask after lend that ask nothing, and it asks its owner again",
    "fail closed, never lost: while the agent's fragment refuses the chat's word, their ask is not handed to the agent (the chat's events say so); once it takes it, it is answered, as theirs",
    "app code's words, said in an app's chat for whoever called it, are an ask no one proves: the agent's call for its owner on them is refused outside that app, and lends no one its owner's reach",
    "on them it acts in that app alone, as itself (a bridge from before telling that turn on its old route answered 404, nothing to tell); and its owner's next ask is its owner's again, narrowing nothing",
    "with no turn open, its owner's routine runs a job for its owner, its computer naming no one: Calories is told them, and sums their own day",
    "its owner's overnight routine (FIN-1277: one they set up, fired the next day with no one's ask open) uses their account as their own ask does: the provider reached, the call answered 200",
    "words its bridge drops (an attachment with nothing to read it by) hold the agent no longer than an unclaimed ask may: its owner's ask elsewhere is refused while it holds, and is its owner's once that time passed, and not before",
    "an ask claimed after that time opens again at its claim: their call goes as them, never wider",
];

/// Ben, a person in its owner's chat, asks the agent there for things
/// (each a `fetch` through its guest's egress, `for` its owner as its
/// terminal signs one), and its owner the same: each call goes as whose ask
/// it is, held to their role, using what its owner lends that chat.
/// Answers how many of the agent's turns in the chat they took.
fn asker_checks(s: &mut Suite, api: &Api, w: &Swapping, chat: &str, wake: Duration) -> Result<usize> {
    let turns = std::cell::Cell::new(0);
    let owner_id = api.identity(w.owner)?;
    let ben = api.person()?;
    let ben_id = api.identity(&ben)?;
    let r = api.share(chat, &ben_id, "editor")?;
    anyhow::ensure!(r.status == 200, "Ben in the chat: {r}");
    // its owner's app, Ben a viewer there: `whoami` tells who the app is
    // told, at what role; `backstage` is for editors and up
    let board = s.named(api, w.owner, "board")?;
    let c = s.create(api, w.owner, &board)?;
    s.commit(&c, &[("applib/format.mjs", Some(FORMAT_MJS))]);
    // and a channel its viewers post to
    let mut manifest: Value = serde_json::from_slice(WHOAMI_JSON)?;
    manifest["channels"]["said"] = json!({ "read": "viewer", "post": "viewer" });
    super::app::ship(s, &c, WHOAMI_APP, &serde_json::to_vec(&manifest)?);
    let r = api.share(&board, &ben_id, "viewer")?;
    anyhow::ensure!(r.status == 200, "Ben on the board: {r}");
    let op = |name: &str, id: &str| format!("fetch http://api.fragment.internal/api/f/{board}/ops/{name}?for={owner_id} with {} in x-fragment-agent posting {{\"id\":\"{id}\",\"input\":{{}}}}", w.agent);
    // each ask's own id, apart from the lane's numbered `m<n>` ones, in a
    // chat (`place`), read as whoever asked
    let asked_in = |s: &Suite, place: &str, who: &crate::Keys, id: &str, text: &str| -> Result<String> {
        if place == chat {
            turns.set(turns.get() + 1);
        }
        let r = api.signed(who, "POST", &format!("/api/f/{place}/channels/chat"), Some(&json!({ "id": format!("asker-{id}"), "body": { "text": text } })))?;
        anyhow::ensure!(r.status == 200, "{id} asks: {r}");
        let turn = turn_of(w.agent, place, "chat", r.body["record"]["seq"].as_i64().unwrap_or(0));
        let reply = || agent_replies(&records(api, who, place, "chat"), w.identity).into_iter().find(|r| r["body"]["turn"] == turn.as_str());
        s.eventually(wake, || reply().is_some());
        Ok(reply().and_then(|r| r["body"]["text"].as_str().map(str::to_string)).unwrap_or_default())
    };
    let asked_by = |s: &Suite, who: &crate::Keys, id: &str, text: &str| asked_in(s, chat, who, id, text);
    let asked_by_ben = |s: &Suite, n: u32, text: &str| asked_by(s, &ben, &format!("ben{n}"), text);
    // who the app was told, and at what role (`whoami`'s answer)
    let whose = |said: &str| -> Value {
        let body = said.strip_prefix("fetched 200: ").unwrap_or("");
        serde_json::from_str::<Value>(body).map(|v| v["result"].clone()).unwrap_or(Value::Null)
    };

    let bens = asked_by_ben(s, 1, &op("whoami", "who-ben"))?;
    let owners = asked_by(s, w.owner, "owner1", &op("whoami", "who-owner"))?;
    s.ok(
        ASKER_CHECKS[0],
        whose(&bens) == json!({ "principal": ben_id, "role": "viewer" }) && whose(&owners) == json!({ "principal": owner_id, "role": "editor" }),
        json!({ "ben": bens, "owner": owners }),
    );
    let bens = asked_by_ben(s, 2, &op("backstage", "back-ben"))?;
    let owners = asked_by(s, w.owner, "owner2", &op("backstage", "back-owner"))?;
    s.ok(ASKER_CHECKS[1], bens.starts_with("fetched 403") && whose(&owners) == json!({ "role": "editor" }), json!({ "ben": bens, "owner": owners }));
    let post = |text: &str| format!("fetch http://api.fragment.internal/api/f/{board}/channels/said?for={owner_id} with {} in x-fragment-agent posting {{\"id\":\"said\",\"body\":{{\"text\":\"{text}\"}}}}", w.agent);
    let owners = asked_by(s, w.owner, "owner-post", &post("its owner's"))?;
    let bens = asked_by_ben(s, 9, &post("theirs"))?;
    let said = records(api, w.owner, &board, "said");
    let texts: Vec<&str> = said.iter().filter_map(|r| r["body"]["text"].as_str()).collect();
    s.ok(ASKER_CHECKS[2], owners.starts_with("fetched 200") && bens.starts_with("fetched 200") && texts == ["its owner's", "theirs"], json!({ "owner": owners, "ben": bens, "said": said }));
    // its owner's Calories, Ben a viewer there: his summary is his
    let calories = s.named(api, w.owner, "asker-calories")?;
    let r = api.create_with(w.owner, json!({ "name": calories, "template": "calories" }))?;
    anyhow::ensure!(r.status == 200, "the calories app: {r}");
    s.owned(&r.body, w.owner);
    let r = api.share(&calories, &ben_id, "viewer")?;
    anyhow::ensure!(r.status == 200, "Ben on calories: {r}");
    // each one's day: Ana's porridge, Ben's toast (she logs both: an editor's)
    for (id, who, food) in [("ana-1", owner_id.as_str(), "porridge"), ("ben-1", ben_id.as_str(), "toast")] {
        let r = api.op(w.owner, &calories, "log_food", id, json!({ "who": who, "food": food, "calories": 300 }))?;
        anyhow::ensure!(r.status == 200, "{food} logged: {r}");
    }
    let summary = |id: &str| format!("fetch http://api.fragment.internal/api/f/{calories}/ops/summarize?for={owner_id} with {} in x-fragment-agent posting {{\"id\":\"{id}\",\"input\":{{}}}}", w.agent);
    let reply_for = |who: &str| records(api, w.owner, &calories, "replies").into_iter().find(|r| r["body"]["for"] == who && r["body"]["text"].is_string());
    let bens = asked_by_ben(s, 10, &summary("sum-ben"))?;
    s.eventually(wake, || reply_for(&ben_id).is_some());
    let owners = asked_by(s, w.owner, "owner-sum", &summary("sum-owner"))?;
    s.eventually(wake, || reply_for(&owner_id).is_some());
    let text = |who: &str| reply_for(who).and_then(|r| r["body"]["text"].as_str().map(str::to_string)).unwrap_or_default();
    let (ben_said, owner_said) = (text(&ben_id), text(&owner_id));
    s.ok(
        ASKER_CHECKS[3],
        bens.starts_with("fetched 200") && owners.starts_with("fetched 200") && ben_said.contains("toast") && !ben_said.contains("porridge") && owner_said.contains("porridge") && !owner_said.contains("toast"),
        json!({ "ben": bens, "owner": owners, "replies": records(api, w.owner, &calories, "replies") }),
    );

    let schedules = format!("/api/f/{chat}/schedules");
    let made = api.signed(&ben, "POST", &schedules, Some(&json!({ "cron": "0 0 1 1 *", "channel": "chat", "record": { "text": op("whoami", "who-schedule") } })))?;
    cron_now(api, chat)?;
    let fire = || records(api, w.owner, chat, "chat").into_iter().find(|r| r["author"] == "platform" && r["asker"] == ben_id.as_str());
    s.eventually(wake, || fire().is_some());
    let turn = turn_of(w.agent, chat, "chat", fire().and_then(|r| r["seq"].as_i64()).unwrap_or(0));
    turns.set(turns.get() + 1);
    let reply = || agent_replies(&records(api, w.owner, chat, "chat"), w.identity).into_iter().find(|r| r["body"]["turn"] == turn.as_str());
    s.eventually(wake, || reply().is_some());
    let said = reply().and_then(|r| r["body"]["text"].as_str().map(str::to_string)).unwrap_or_default();
    let removed = api.signed(&ben, "DELETE", &format!("{schedules}/{}", made.body["schedule"]["id"]), None)?;
    s.ok(
        ASKER_CHECKS[4],
        made.status == 200 && fire().is_some() && whose(&said) == json!({ "principal": ben_id, "role": "viewer" }) && removed.status == 200,
        json!({ "made": made.status, "fire": fire(), "said": said, "removed": removed.status }),
    );

    let paid = format!("fetch https://api.perplexity.ai/search with {}", placeholder(s, w.id, w.agent, "perplexity"));
    let account = format!("fetch https://{SWAP_CONNECTION_HOST}/drive/v3/files with {}", placeholder(s, w.id, w.agent, SWAP_CONNECTION));
    // one ask (docs/api.md, "One ask"): the platform's cards in a chat, and
    // their closings, as whoever reads it sees them
    let cards = |reader: &crate::Keys, place: &str, kind: &str| records(api, reader, place, "work").into_iter().filter(|r| r["author"] == "platform" && r["body"]["kind"] == kind).collect::<Vec<_>>();
    let open_card = |reader: &crate::Keys, place: &str, what: &str| {
        let closed: Vec<Value> = cards(reader, place, "ask.closed").iter().map(|c| c["body"]["ask"].clone()).collect();
        cards(reader, place, "ask").into_iter().filter(|c| c["body"]["what"] == what && !closed.contains(&c["seq"])).collect::<Vec<_>>()
    };
    let closing = |place: &str, seq: &Value| cards(w.owner, place, "ask.closed").into_iter().find(|c| c["body"]["ask"] == *seq);
    let answer = |who: &crate::Keys, place: &str, seq: &Value, option: &str| {
        api.signed(who, "POST", &format!("/api/f/{place}/channels/chat"), Some(&json!({ "id": format!("aa:{seq}"), "body": { "kind": "ask_answer", "option": option, "answers": { "channel": "work", "seq": seq } } })))
    };
    // whom it asked, by what they are to the agent, never their email
    let asked_its_owner = |said: &str| said.starts_with("fetched 403") && said.contains("Asked your owner, on a card in the chat") && !said.contains("@");
    let spent = asked_by_ben(s, 3, &paid)?;
    let seen = s.upstream.seen().len();
    let unlent = asked_by_ben(s, 4, &account)?;
    let again = asked_by_ben(s, 21, &account)?;
    let unreached = s.upstream.seen().len() == seen;
    let asking = open_card(w.owner, chat, "accounts");
    let card = asking.first().cloned().unwrap_or(Value::Null);
    s.ok(
        ASKER_CHECKS[5],
        spent.starts_with("fetched 200")
            && asked_its_owner(&unlent)
            && asked_its_owner(&again)
            && unreached
            && asking.len() == 1
            && card["body"]["asks"] == owner_id.as_str()
            && card["body"]["asker"] == ben_id.as_str()
            && card["body"]["fragment"].is_null()
            && card["body"]["options"] == json!(["once", "always", "no"]),
        json!({ "paid": spent, "account": unlent, "again": again, "cards": asking }),
    );
    let seq = card["seq"].clone();
    let bens_answer = answer(&ben, chat, &seq, "once")?;
    let words = api.signed(w.owner, "POST", &format!("/api/f/{chat}/channels/chat"), Some(&json!({ "id": "asker-words", "body": { "text": "Allow once", "answers": { "channel": "work", "seq": seq } } })))?;
    let starts = || records(api, w.owner, chat, "work").into_iter().filter(|r| r["body"]["kind"] == "turn.start").collect::<Vec<_>>();
    let before = starts().len();
    let once = answer(w.owner, chat, &seq, "once")?;
    let answered = once.body["record"]["seq"].clone();
    let closed = closing(chat, &seq).unwrap_or(Value::Null);
    let lent = asked_by_ben(s, 22, &account)?;
    // the same answer again (a retry): taken, and the grant spent stays spent
    let again = answer(w.owner, chat, &seq, "once")?;
    let after_once = asked_by_ben(s, 23, &account)?;
    // by Ben's two asks after it, its bridge read the answer: no turn is its
    let since = starts();
    let woke = since.iter().any(|r| r["body"]["cause"]["seq"] == answered);
    s.ok(
        ASKER_CHECKS[6],
        bens_answer.status == 403
            && words.status == 400
            && once.status == 200
            && again.status == 200
            && again.body["replayed"] == true
            && closed["body"]["option"] == "once"
            && closed["body"]["by"] == owner_id.as_str()
            && lent.starts_with("fetched 200")
            && asked_its_owner(&after_once)
            && !woke
            && since.len() == before + 2,
        json!({ "ben": bens_answer.status, "words": words.status, "once": once.status, "again": again.body, "closed": closed, "lent": lent, "after": after_once, "turns": [before, since.len()], "woke": woke }),
    );
    let next = open_card(w.owner, chat, "accounts").first().map(|c| c["seq"].clone()).unwrap_or(Value::Null);
    let always = answer(w.owner, chat, &next, "always")?;
    let members = api.signed(w.owner, "GET", &format!("/api/f/{chat}/members"), None)?;
    let kept = members.body["members"].as_array().and_then(|m| m.iter().find(|m| m["principal"] == w.identity)).map(|m| m["lend"].clone()).unwrap_or(Value::Null);
    let given = asked_by_ben(s, 24, &account)?;
    let given_again = asked_by_ben(s, 25, &account)?;
    s.ok(
        ASKER_CHECKS[7],
        always.status == 200 && closing(chat, &next).is_some_and(|c| c["body"]["option"] == "always") && kept == json!({ "spend": true, "accounts": true }) && given.starts_with("fetched 200") && given_again.starts_with("fetched 200"),
        json!({ "always": always.status, "lend": kept, "given": given, "again": given_again }),
    );
    let lend = |spend: bool, accounts: bool| api.signed(w.owner, "PUT", &format!("/api/f/{chat}/members/{}/lend", w.identity), Some(&json!({ "spend": spend, "accounts": accounts })));
    let switched = lend(false, true)?;
    let seen = s.upstream.seen().len();
    let unpaid = asked_by_ben(s, 5, &paid)?;
    let unreached = s.upstream.seen().len() == seen;
    let lent = asked_by_ben(s, 6, &account)?;
    let back = lend(true, false)?;
    let again = asked_by_ben(s, 7, &account)?;
    let refused_card = open_card(w.owner, chat, "accounts").first().map(|c| c["seq"].clone()).unwrap_or(Value::Null);
    let no = answer(w.owner, chat, &refused_card, "no")?;
    let after_no = asked_by_ben(s, 26, &account)?;
    s.ok(
        ASKER_CHECKS[8],
        switched.status == 200
            && asked_its_owner(&unpaid)
            && unreached
            && lent.starts_with("fetched 200")
            && back.status == 200
            && asked_its_owner(&again)
            && no.status == 200
            && closing(chat, &refused_card).is_some_and(|c| c["body"]["option"] == "no")
            && asked_its_owner(&after_no),
        json!({ "switched": switched.status, "paid": unpaid, "account": lent, "back": back.status, "again": again, "no": no.status, "after": after_no }),
    );
    // Ben's own chat, the agent in it without its owner (a membership from
    // before decision 64, as a lever leaves one)
    let bens_chat = s.named(api, &ben, "bens-chat")?;
    let r = api.create_with(&ben, json!({ "name": bens_chat, "template": "chat" }))?;
    anyhow::ensure!(r.status == 200, "Ben's chat: {r}");
    s.owned(&r.body, &ben);
    let lever = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": bens_chat, "op": "member", "who": w.identity, "role": "editor" })))?;
    anyhow::ensure!(lever.status == 200, "the agent in Ben's chat: {lever}");
    // and its owner's own chat with it, a chat as a person makes one, Ben in it
    let hers = s.named(api, w.owner, "asker-hers")?;
    let r = api.create_with(w.owner, json!({ "name": hers, "template": "chat" }))?;
    anyhow::ensure!(r.status == 200, "her own chat: {r}");
    s.owned(&r.body, w.owner);
    let r = api.signed(w.owner, "PUT", &format!("/api/f/{hers}/members/{}", w.identity), Some(&json!({ "role": "editor" })))?;
    anyhow::ensure!(r.status == 200, "the agent in her own chat: {r}");
    let r = api.share(&hers, &ben_id, "editor")?;
    anyhow::ensure!(r.status == 200, "Ben in her own chat: {r}");
    let in_his = asked_in(s, &bens_chat, &ben, "bens-own-1", &account)?;
    // the card about another chat, which it never names
    let elsewhere = open_card(w.owner, &hers, "accounts").into_iter().find(|c| c["body"]["elsewhere"] == true && c["body"]["asker"] == ben_id.as_str()).unwrap_or(Value::Null);
    let not_in_his = cards(&ben, &bens_chat, "ask").is_empty();
    let always = answer(w.owner, &hers, &elsewhere["seq"], "always")?;
    let once = api.signed(w.owner, "POST", &format!("/api/f/{hers}/channels/chat"), Some(&json!({ "id": "aa-elsewhere", "body": { "kind": "ask_answer", "option": "once", "answers": { "channel": "work", "seq": elsewhere["seq"] } } })))?;
    let given = asked_in(s, &bens_chat, &ben, "bens-own-2", &account)?;
    s.ok(
        ASKER_CHECKS[9],
        asked_its_owner(&in_his)
            && elsewhere["body"]["asks"] == owner_id.as_str()
            && elsewhere["body"]["elsewhere"] == true
            && elsewhere["body"]["fragment"].is_null()
            && elsewhere["body"]["options"] == json!(["once", "no"])
            && not_in_his
            && always.status == 400
            && once.status == 200
            && given.starts_with("fetched 200"),
        json!({ "asked": in_his, "card": elsewhere, "in_his": not_in_his, "always": always.status, "once": once.status, "given": given, "nowhere": events(api, w.owner, w.agent).into_iter().filter(|e| e["kind"] == "ask.nowhere").collect::<Vec<_>>() }),
    );
    // in her own chat, shared with Ben, his ask is hers (FIN-896)
    let cards_before = open_card(w.owner, &hers, "accounts").len();
    let in_hers = asked_in(s, &hers, &ben, "bens-in-hers", &account)?;
    let cards_after = open_card(w.owner, &hers, "accounts").len();
    s.ok(ASKER_CHECKS[10], in_hers.starts_with("fetched 200") && cards_after == cards_before, json!({ "asked": in_hers, "cards": [cards_before, cards_after] }));
    // an Allow once bound to its request as that is posted: retention that
    // drops the request passes the grant on to none of theirs after. In an
    // app's chat, as the lane's own (in its owner's chat, his ask is hers)
    let kept = s.named(api, w.owner, "asker-kept")?;
    let k = s.create(api, w.owner, &kept)?;
    s.commit(&k, &[("fragment.json", Some(CHAT_JSON))]);
    s.deploy(&k);
    let r = api.signed(w.owner, "PUT", &format!("/api/f/{kept}/members/{}", w.identity), Some(&json!({ "role": "editor" })))?;
    anyhow::ensure!(r.status == 200, "the agent in the chat that keeps two: {r}");
    let r = api.share(&kept, &ben_id, "editor")?;
    anyhow::ensure!(r.status == 200, "Ben in the chat that keeps two: {r}");
    let first = asked_in(s, &kept, &ben, "kept-1", &account)?;
    let card = open_card(w.owner, &kept, "accounts").first().cloned().unwrap_or(Value::Null);
    let once = answer(w.owner, &kept, &card["seq"], "once")?;
    // their next words ask nothing of it: the grant's one request
    let words = asked_in(s, &kept, &ben, "kept-2", "hello there")?;
    let lever = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": kept, "op": "posted-kept", "n": 2 })))?;
    // their ask after, appended as their words before it are dropped
    let after = asked_in(s, &kept, &ben, "kept-3", &account)?;
    let dropped = !records(api, w.owner, &kept, "chat").iter().any(|r| r["body"]["text"] == "hello there");
    s.ok(
        ASKER_CHECKS[16],
        asked_its_owner(&first) && once.status == 200 && !words.is_empty() && lever.status == 200 && dropped && asked_its_owner(&after),
        json!({ "first": first, "once": once.status, "words": words, "lever": lever.status, "dropped": dropped, "after": after }),
    );
    // dangerous: deleting asks its owner to confirm it, each time
    let doomed = s.named(api, w.owner, "asker-doomed")?;
    let r = api.create_with(w.owner, json!({ "name": doomed, "template": "todo" }))?;
    anyhow::ensure!(r.status == 200, "the app to delete: {r}");
    s.owned(&r.body, w.owner);
    let deleting = |name: &str| format!("fetch http://api.fragment.internal/api/f/{name}?for={owner_id} with {} in x-fragment-agent deleting {{}}", w.agent);
    let confirms = |said: &str| said.starts_with("fetched 403") && said.contains("Asked your owner to confirm it, on a card in the chat") && !said.contains("@");
    // her turns open in two chats (one waits in her own): which one a call
    // is of is not known, so a confirm, which names what it is about, asks
    // in neither
    let held = api.signed(w.owner, "POST", &format!("/api/f/{hers}/channels/chat"), Some(&json!({ "id": "asker-held", "body": { "text": "steer-me" } })))?;
    let held_turn = turn_of(w.agent, &hers, "chat", held.body["record"]["seq"].as_i64().unwrap_or(0));
    let holding = s.eventually(wake, || work_of(&records(api, w.owner, &hers, "work"), &held_turn).iter().any(|r| r["body"]["kind"] == "turn.start"));
    let in_two = asked_by(s, w.owner, "owner-delete-two", &deleting(&doomed))?;
    let carded_in_two = !open_card(w.owner, chat, "delete").is_empty() || !open_card(w.owner, &hers, "delete").is_empty();
    let stop = api.signed(w.owner, "POST", &format!("/api/f/{hers}/channels/chat"), Some(&json!({ "id": "asker-held-stop", "body": { "kind": "stop", "turn": held_turn } })))?;
    let let_go = s.eventually(wake, || work_of(&records(api, w.owner, &hers, "work"), &held_turn).iter().any(|r| r["body"]["kind"] == "turn.end"));
    let owners = asked_in(s, &hers, w.owner, "owner-delete", &deleting(&doomed))?;
    let bens = asked_by_ben(s, 27, &deleting(&board))?;
    let deletes = [open_card(w.owner, &hers, "delete"), open_card(w.owner, chat, "delete")].concat();
    let of = |name: &str| deletes.iter().find(|c| c["body"]["fragment"] == name).cloned().unwrap_or(Value::Null);
    let (mine, his) = (of(&doomed), of(&board));
    let where_asked = open_card(w.owner, &hers, "delete").iter().any(|c| c["seq"] == mine["seq"]) && open_card(w.owner, chat, "delete").iter().any(|c| c["seq"] == his["seq"]);
    let kept = api.status(w.owner, &doomed)?.status == 200 && api.status(w.owner, &board)?.status == 200;
    // the shell's Delete: its owner's own request, then the card's Yes
    let gone = api.signed(w.owner, "DELETE", &format!("/api/f/{doomed}"), None)?;
    let yes = answer(w.owner, &hers, &mine["seq"], "yes")?;
    s.ok(
        ASKER_CHECKS[11],
        holding
            && in_two.starts_with("fetched 409")
            && in_two.contains("more than one chat")
            && !carded_in_two
            && stop.status == 200
            && let_go
            && confirms(&owners)
            && confirms(&bens)
            && mine["body"]["asks"] == owner_id.as_str()
            && mine["body"]["asker"] == owner_id.as_str()
            && mine["body"]["options"] == json!(["yes", "no"])
            && his["body"]["asks"] == owner_id.as_str()
            && his["body"]["asker"] == ben_id.as_str()
            && where_asked
            && kept
            && gone.status == 200
            && yes.status == 200
            && closing(&hers, &mine["seq"]).is_some_and(|c| c["body"]["option"] == "yes"),
        json!({ "held": holding, "in two": in_two, "carded in two": carded_in_two, "let go": let_go, "owner": owners, "ben": bens, "cards": deletes, "kept": kept, "deleted": gone.status, "yes": yes.status }),
    );
    let invites = format!("fetch http://api.fragment.internal/api/invites?for={owner_id} with {} in x-fragment-agent", w.agent);
    let owners = asked_by(s, w.owner, "owner3", &invites)?;
    let bens = asked_by_ben(s, 8, &invites)?;
    s.ok(ASKER_CHECKS[12], owners.starts_with("fetched 200") && owners.contains("\"invites\"") && bens.starts_with("fetched 403"), json!({ "owner": owners, "ben": bens }));

    // what a computer said of its turns before the place opened them
    // (FIN-720's `computer/turns`, as its bridge life and its start), a
    // route no more: that Ben's turn ended, or was its owner's, in the turn
    // itself (`$TURN`)
    let life = records(api, w.owner, chat, "work").into_iter().rev().find(|r| r["principal"] == w.identity && r["body"]["kind"] == "turn.start").map(|r| r["body"]["life"].clone()).unwrap_or(Value::Null);
    let generation = api.signed(w.owner, "GET", &format!("/api/computers/{}", w.id), None)?.body["generation"].clone();
    anyhow::ensure!(life.is_string() && generation.is_u64(), "the bridge's life and its computer's start: {life} {generation}");
    let told = |verb: &str, body: Value| format!("fetch http://api.fragment.internal/api/computer/turns with {} in x-fragment-agent {verb} {body}", w.agent);
    let last = |said: &str| said.rsplit(" then ").next().unwrap_or_default().to_string();
    let withheld = asked_by_ben(s, 11, &format!("{} then {}", told("deleting", json!({ "life": life, "generation": generation, "turn": "$TURN" })), op("whoami", "who-withheld")))?;
    s.ok(ASKER_CHECKS[13], withheld.starts_with("fetched 404") && whose(&last(&withheld)) == json!({ "principal": ben_id, "role": "viewer" }), json!({ "said": withheld }));
    let retold = asked_by_ben(s, 12, &format!("{} then {}", told("putting", json!({ "life": life, "generation": generation, "turn": "$TURN", "place": chat, "asker": owner_id })), op("whoami", "who-retold")))?;
    s.ok(ASKER_CHECKS[14], retold.starts_with("fetched 404") && whose(&last(&retold)) == json!({ "principal": ben_id, "role": "viewer" }), json!({ "said": retold }));
    // its owner's app the agent is an editor of, and Ben no member
    let private = s.named(api, w.owner, "asker-private")?;
    let c = s.create(api, w.owner, &private)?;
    s.commit(&c, &[("applib/format.mjs", Some(FORMAT_MJS))]);
    super::app::ship(s, &c, WHOAMI_APP, WHOAMI_JSON);
    let r = api.signed(w.owner, "PUT", &format!("/api/f/{private}/members/{}", w.identity), Some(&json!({ "role": "editor" })))?;
    anyhow::ensure!(r.status == 200, "the agent in its owner's app: {r}");
    let itself = |id: &str| format!("fetch http://api.fragment.internal/api/f/{private}/ops/whoami with {} in x-fragment-agent posting {{\"id\":\"{id}\",\"input\":{{}}}}", w.agent);
    let bens = asked_by_ben(s, 13, &itself("itself-ben"))?;
    let owners = asked_by(s, w.owner, "owner-itself", &itself("itself-owner"))?;
    // its site's operation, which takes its signer's word alone
    let on_site = |id: &str| format!("fetch http://api.fragment.internal/f/{private}/__op/whoami with {} in x-fragment-agent posting {{\"id\":\"{id}\",\"input\":{{}}}}", w.agent);
    let bens_site = asked_by_ben(s, 15, &on_site("site-ben"))?;
    let owners_site = asked_by(s, w.owner, "owner-site", &on_site("site-owner"))?;
    s.ok(
        ASKER_CHECKS[15],
        bens.starts_with("fetched 4") && whose(&owners) == json!({ "principal": owner_id, "role": "editor" }) && bens_site.starts_with("fetched 4") && owners_site.starts_with("fetched 200"),
        json!({ "ben": bens, "owner": owners, "ben on its site": bens_site, "owner on its site": owners_site }),
    );

    // the agent's fragment refuses the chat's word on its turns a while
    let refuse = |on: bool| api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": w.agent, "op": "refuse-turns", "on": on })));
    let r = refuse(true)?;
    anyhow::ensure!(r.status == 200, "the agent's fragment refusing: {r}");
    let untold = || events(api, w.owner, chat).into_iter().filter(|e| e["kind"] == "asks.untold").count();
    let before = untold();
    turns.set(turns.get() + 1);
    let r = api.signed(&ben, "POST", &format!("/api/f/{chat}/channels/chat"), Some(&json!({ "id": "asker-ben14", "body": { "text": op("whoami", "who-refused") } })))?;
    anyhow::ensure!(r.status == 200, "Ben asks while it refuses: {r}");
    let seq = r.body["record"]["seq"].as_i64().unwrap_or(0);
    let turn = turn_of(w.agent, chat, "chat", seq);
    let refused = s.eventually(wake, || untold() > before);
    // nothing can hand it the ask while it refuses: no claim of it
    let claimed = work_of(&records(api, w.owner, chat, "work"), &turn).iter().any(|r| r["body"]["kind"] == "turn.start");
    let r = refuse(false)?;
    anyhow::ensure!(r.status == 200, "the agent's fragment taking it again: {r}");
    let reply = || agent_replies(&records(api, w.owner, chat, "chat"), w.identity).into_iter().find(|r| r["body"]["turn"] == turn.as_str());
    s.eventually(wake + Duration::from_secs(60), || reply().is_some());
    let said = reply().and_then(|r| r["body"]["text"].as_str().map(str::to_string)).unwrap_or_default();
    s.ok(ASKER_CHECKS[17], refused && !claimed && whose(&said) == json!({ "principal": ben_id, "role": "viewer" }), json!({ "refused": refused, "claimed": claimed, "said": said }));

    // an app of its owner's whose code says in its own chat what its
    // caller gives it (Ben, a viewer there), the agent in it
    let says = s.named(api, w.owner, "asker-code")?;
    let c = s.create(api, w.owner, &says)?;
    super::app::ship(s, &c, SAYS_APP, SAYS_JSON);
    let r = api.signed(w.owner, "PUT", &format!("/api/f/{says}/members/{}", w.identity), Some(&json!({ "role": "editor" })))?;
    anyhow::ensure!(r.status == 200, "the agent in the app: {r}");
    let r = api.share(&says, &ben_id, "viewer")?;
    anyhow::ensure!(r.status == 200, "Ben in the app: {r}");
    let said_by_code = |s: &Suite, id: &str, text: &str| -> Result<String> {
        let r = api.op(&ben, &says, "tell", id, json!({ "text": text }))?;
        anyhow::ensure!(r.status == 200, "Ben has the app say it: {r}");
        let seq = records(api, w.owner, &says, "chat").iter().rev().find(|r| r["author"] == "code" && r["body"]["text"] == text).and_then(|r| r["seq"].as_i64()).unwrap_or(0);
        let turn = turn_of(w.agent, &says, "chat", seq);
        let reply = || agent_replies(&records(api, w.owner, &says, "chat"), w.identity).into_iter().find(|r| r["body"]["turn"] == turn.as_str());
        s.eventually(wake, || reply().is_some());
        // its end, which closes that ask (its reply is posted before it)
        s.eventually(wake, || work_of(&records(api, w.owner, &says, "work"), &turn).iter().any(|r| r["body"]["kind"] == "turn.end"));
        Ok(reply().and_then(|r| r["body"]["text"].as_str().map(str::to_string)).unwrap_or_default())
    };
    let for_owner = |on: &str, id: &str| format!("fetch http://api.fragment.internal/api/f/{on}/ops/whoami?for={owner_id} with {} in x-fragment-agent posting {{\"id\":\"{id}\",\"input\":{{}}}}", w.agent);
    let outside = said_by_code(s, "code-outside", &for_owner(&private, "code-outside"))?;
    s.ok(ASKER_CHECKS[18], outside.starts_with("fetched 403") && outside.contains("as itself"), json!({ "said": outside }));
    // (and a bridge from before this release, telling that turn on its
    // old route, is answered 404 there, nothing to tell, though no one
    // proves this ask)
    let inside = said_by_code(s, "code-inside", &format!("{} then {}", told("deleting", json!({ "life": life, "generation": generation, "turn": "$TURN" })), for_owner(&says, "code-inside")))?;
    let owners = asked_by(s, w.owner, "owner-after-code", &for_owner(&private, "owner-after-code"))?;
    s.ok(
        ASKER_CHECKS[19],
        inside.starts_with("fetched 404") && whose(&last(&inside)) == json!({ "principal": w.identity, "role": "editor" }) && whose(&owners) == json!({ "principal": owner_id, "role": "editor" }),
        json!({ "in the app": inside, "its owner's next": owners }),
    );

    // with no turn open: its owner's routine (on its own fragment's tasks,
    // no chat's ask), its computer naming no one, whose call its egress
    // signs for its owner, its route taking whom it acts for
    let bare_summary = |id: &str| format!("fetch http://api.fragment.internal/api/f/{calories}/ops/summarize with {} in x-fragment-agent posting {{\"id\":\"{id}\",\"input\":{{}}}}", w.agent);
    let owners_replies = || records(api, w.owner, &calories, "replies").into_iter().filter(|r| r["body"]["for"] == owner_id.as_str() && r["body"]["text"].is_string()).collect::<Vec<_>>();
    let before = owners_replies().len();
    let schedules = format!("/api/f/{}/schedules", w.agent);
    let made = api.signed(w.owner, "POST", &schedules, Some(&json!({ "cron": "0 0 1 1 *", "channel": "tasks", "record": routine(&bare_summary("sum-routine"), chat) })))?;
    anyhow::ensure!(made.status == 200, "the routine made: {made}");
    turns.set(turns.get() + 1);
    cron_now(api, w.agent)?;
    let summed = s.eventually(wake + Duration::from_secs(30), || owners_replies().len() > before);
    let last = owners_replies().last().and_then(|r| r["body"]["text"].as_str().map(str::to_string)).unwrap_or_default();
    let removed = api.signed(w.owner, "DELETE", &format!("{schedules}/{}", made.body["schedule"]["id"]), None)?;
    s.ok(ASKER_CHECKS[20], summed && last.contains("porridge") && !last.contains("toast") && removed.status == 200, json!({ "summed": summed, "reply": last, "removed": removed.status }));

    // Paul's overnight job (FIN-1277): a routine its owner set up, fired
    // later with no one's ask open, uses their account as their own ask
    // does (`permit::may_use`: all they granted it), never asking a card
    let seen = s.upstream.seen().len();
    let drive = format!("fetch https://{SWAP_CONNECTION_HOST}/drive/v3/files with {}", placeholder(s, w.id, w.agent, SWAP_CONNECTION));
    let made = api.signed(w.owner, "POST", &schedules, Some(&json!({ "cron": "0 0 1 1 *", "channel": "tasks", "record": routine(&drive, chat) })))?;
    anyhow::ensure!(made.status == 200, "the overnight routine made: {made}");
    turns.set(turns.get() + 1);
    cron_now(api, w.agent)?;
    // its own turn's reply, by the routine record it fired: never [20]'s, late
    let fired_seq = || fired(api, w.owner, w.agent).into_iter().filter(|r| r["body"]["text"] == drive.as_str()).find_map(|r| r["seq"].as_i64());
    s.eventually(wake, || fired_seq().is_some());
    let turn = fired_seq().map(|seq| turn_of(w.agent, w.agent, "tasks", seq)).unwrap_or_default();
    let reply = || agent_replies(&records(api, w.owner, chat, "chat"), w.identity).into_iter().find(|r| r["body"]["turn"] == turn.as_str());
    let replied = s.eventually(wake + Duration::from_secs(30), || reply().is_some());
    let said = reply().and_then(|r| r["body"]["text"].as_str().map(str::to_string)).unwrap_or_default();
    let removed = api.signed(w.owner, "DELETE", &format!("{schedules}/{}", made.body["schedule"]["id"]), None)?;
    s.ok(ASKER_CHECKS[21], replied && said.starts_with("fetched 200") && s.upstream.seen().len() > seen && removed.status == 200, json!({ "said": said, "removed": removed.status }));

    // an ask its agent hasn't claimed lets go (FIN-825), shortened here
    let unclaimed = |on: &str, ms: Option<u64>| api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": on, "op": "unclaimed", "ms": ms })));
    let holds = |place: &str| {
        let r = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": w.agent, "op": "turns" })));
        r.ok().is_some_and(|r| r.body["places"].as_array().is_some_and(|p| p.iter().any(|x| x == place)))
    };
    const UNCLAIMED: Duration = Duration::from_secs(45);
    let r = unclaimed(&says, Some(UNCLAIMED.as_millis() as u64))?;
    anyhow::ensure!(r.status == 200, "the app's unclaimed limit: {r}");
    let r = api.op(&ben, &says, "tell", "code-dropped", json!({ "body": { "attachments": [{ "sha256": "x" }] } }))?;
    anyhow::ensure!(r.status == 200, "Ben has the app say what its bridge drops: {r}");
    let said_at = std::time::Instant::now();
    let held = s.eventually(wake, || holds(&says));
    let during = asked_by(s, w.owner, "owner-during-dropped", &for_owner(&private, "owner-during-dropped"))?;
    let let_go = s.eventually(UNCLAIMED + Duration::from_secs(30), || !holds(&says));
    let took = said_at.elapsed();
    let after = asked_by(s, w.owner, "owner-after-dropped", &for_owner(&private, "owner-after-dropped"))?;
    s.ok(
        ASKER_CHECKS[22],
        held && during.starts_with("fetched 403") && let_go && took + Duration::from_secs(2) >= UNCLAIMED && whose(&after) == json!({ "principal": owner_id, "role": "editor" }),
        json!({ "held": held, "during": during, "let go": let_go, "after s": took.as_secs(), "after": after }),
    );
    // its claim after the limit (here a moment) opens it again
    let r = unclaimed(chat, Some(1))?;
    anyhow::ensure!(r.status == 200, "the chat's unclaimed limit: {r}");
    let late = asked_by_ben(s, 16, &op("whoami", "who-late-claim"))?;
    s.ok(ASKER_CHECKS[23], whose(&late) == json!({ "principal": ben_id, "role": "viewer" }), json!({ "said": late }));
    for on in [chat, says.as_str()] {
        let r = unclaimed(on, None)?;
        anyhow::ensure!(r.status == 200, "{on}'s unclaimed limit as it is: {r}");
    }
    let r = api.signed(w.owner, "DELETE", &format!("/api/f/{chat}/members/{ben_id}"), None)?;
    anyhow::ensure!(r.status == 200, "Ben out of the chat: {r}");
    Ok(turns.get())
}

pub(super) fn agent_replies(recs: &[Value], agent: &str) -> Vec<Value> {
    recs.iter().filter(|r| r["principal"] == agent && r["body"]["turn"].is_string() && r["body"]["text"].is_string()).cloned().collect()
}

/// A turn's id, as docs/chat-records.md defines it: what one agent does
/// about one record.
pub(super) fn turn_of(agent: &str, fragment: &str, channel: &str, seq: i64) -> String {
    hex::encode(&Sha256::digest(format!("{agent}|{fragment}/{channel}/{seq}").as_bytes())[..12])
}

/// The id of the turn that continues `cut`, a turn a restart cut, as
/// docs/chat-records.md defines it.
pub(super) fn continuation_of(cut: &str) -> String {
    hex::encode(&Sha256::digest(format!("continue\0{cut}").as_bytes())[..12])
}

/// The work records of one turn.
pub(super) fn work_of(recs: &[Value], turn: &str) -> Vec<Value> {
    recs.iter().filter(|r| r["body"]["turn"] == turn).cloned().collect()
}

/// The `joined` records on an agent fragment's `tasks` for `fragment`
/// (docs/chat-records.md): the platform posts one when the agent is added.
pub(super) fn told(api: &Api, owner: &crate::Keys, agent: &str, fragment: &str) -> Vec<Value> {
    records(api, owner, agent, "tasks").into_iter().filter(|r| r["body"]["kind"] == "joined" && r["body"]["fragment"] == fragment).collect()
}

/// A view's notice of `kind` (docs/computers.md, "What its owner is told"),
/// or null.
pub(super) fn notice(v: &Value, kind: &str) -> Value {
    v["notices"].as_array().and_then(|l| l.iter().find(|n| n["kind"] == kind).cloned()).unwrap_or(Value::Null)
}

/// Its owner's restart of start `asked` (docs/api.md): the answer, once the
/// restart is under way (`starting`, its start owed to its alarm, whatever
/// it restarted), and its view, read until it is awake on a newer start or
/// won't wake, within `within`: whether it got there, and the last view
/// read. FIN-399: a restart answered `awake` or `starting` by timing.
pub(super) fn restart_followed(s: &Suite, api: &Api, owner: &crate::Keys, id: &str, asked: u64, within: Duration) -> Result<(crate::api::Reply, Value, bool)> {
    let r = api.patient(within + Duration::from_secs(60)).signed(owner, "POST", &format!("/api/computers/{id}/restart"), Some(&json!({ "generation": asked })))?;
    let mut last = Value::Null;
    let done = r.status == 200
        && s.eventually(within, || {
            last = api.signed(owner, "GET", &format!("/api/computers/{id}"), None).map(|v| v.body).unwrap_or(Value::Null);
            last["generation"].as_u64().is_some_and(|g| g > asked) && (last["phase"] == "awake" || last["phase"] == "wont_wake")
        });
    Ok((r, last, done))
}

/// A computer's phase, as its owner reads it.
pub(super) fn phase(api: &Api, owner: &crate::Keys, id: &str) -> String {
    api.signed(owner, "GET", &format!("/api/computers/{id}"), None).ok().and_then(|r| r.body["phase"].as_str().map(str::to_string)).unwrap_or_default()
}

/// The paid calls the computers section lends its owner on the hosted lane:
/// the turns a real model answers there (a reply, a wake's, two agents'
/// three, a routine's, a new chat's), each a few model calls at most.
const HOSTED_PAID_CALLS: u64 = 40;
/// A first start on a preview pulls the deployment's image (3.8 GB for our
/// Hermes', about 29 s) and boots its runtime: far longer than the stub's.
const HOSTED_WAKE: Duration = Duration::from_secs(300);

/// A reply a real model could have made: some text, as the agent, naming
/// its turn. Never its words.
fn said_something(reply: &Value) -> bool {
    reply["body"]["text"].as_str().is_some_and(|t| !t.trim().is_empty())
}

/// What a second run of a turn cannot hide, where the fakes count it
/// (docs/computers.md, Durability, P1): the model
/// fake's calls, its owner's ledger's model and key rows, and the
/// computer's uses. A run again posts records that replay the first's (the
/// same ids and bodies) or are refused, so a count of records sees nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Runs {
    model_calls: usize,
    model_rows: usize,
    key_rows: usize,
    uses: u64,
}

fn runs(s: &Suite, api: &Api, owner: &crate::Keys, owner_id: &str, id: &str) -> Runs {
    let uses = api.signed(owner, "GET", "/api/ledger/uses", None).ok().and_then(|r| r.body["uses"].as_array().map(|l| l.iter().filter_map(|u| u["calls"].as_u64()).sum())).unwrap_or(0);
    Runs { model_calls: s.ai.chats().len(), model_rows: entries(api, owner_id, "aig:").len(), key_rows: entries(api, owner_id, &format!("key:{id}:")).len(), uses }
}

/// A lever on computer `id` (`POST /api/test/computer`, docs/api.md).
pub(super) fn lever(api: &Api, id: &str, op: &str) -> Result<crate::api::Reply> {
    lever_with(api, id, json!({ "op": op }))
}

/// A lever with its arguments (`{op, times?, on?}`).
pub(super) fn lever_with(api: &Api, id: &str, mut body: Value) -> Result<crate::api::Reply> {
    body["computer"] = json!(id);
    api.unsigned("POST", "/api/test/computer", Some(&body))
}

/// Computer `id`'s clock moved on `ms` (the lever's `clock`, docs/api.md),
/// as that much time passing would: what fell due by then is due, and its
/// alarm fires for it at once. A check whose subject is a deadline drives
/// it so, never waiting it out (the engineering style's clock gate). Its
/// clock after the move: `{now, offset, alarm}`.
pub(super) fn clock_on(api: &Api, id: &str, ms: i64) -> Result<Value> {
    anyhow::ensure!(ms > 0, "a clock moves on, not {ms} ms");
    let r = lever_with(api, id, json!({ "op": "clock", "ms": ms }))?;
    anyhow::ensure!(r.status == 200 && r.body["offset"].as_i64().is_some_and(|o| o >= ms), "computer {id}'s clock moved on {ms} ms: {r}");
    Ok(r.body)
}

/// Computer `id`'s clock as it stands: `{now, offset, alarm}`.
pub(super) fn clock_of(api: &Api, id: &str) -> Result<Value> {
    let r = lever(api, id, "clock")?;
    anyhow::ensure!(r.status == 200 && r.body["now"].is_i64(), "computer {id}'s clock: {r}");
    Ok(r.body)
}

/// A time computer `id` gave (its clock's, `at`) as real time: what the
/// lever moved it on taken off. Conservative: a time taken before a later
/// move reads earlier still, never later.
fn real_at(saves: &Value, at: &Value) -> Option<i64> {
    Some(at.as_i64()? - saves["offset"].as_i64()?)
}

/// When computer `id`'s newest save was taken, in real time (`real_at`).
fn newest_saved_at(api: &Api, id: &str) -> Option<i64> {
    let v = saves_of(api, id);
    real_at(&v, &v["saves"][0]["atMs"])
}

/// A sleep's stop, once its alarm began it, ends within this on its
/// clock: its signal, its guest's exit, its destroy (as master's real wait
/// past the unsaved bound allowed it).
const STOP_ENDS_WITHIN: i64 = 30_000;

/// A save, once asked for, is taken within this: its hold, its backups, its
/// let-go (each bounded by the cell well within it).
pub(super) const SAVE_TAKEN: Duration = Duration::from_secs(30);

/// A stop's steps behind a container a snapshot holds (its exit's wait and
/// its destroy's, cell/src/computer.rs `EXIT_WAIT_MS`, `DESTROY_MS`), on
/// its clock: `drive_until` moves it on through them within this.
const STOP_STEPS_MOST: Duration = Duration::from_secs(40);

/// Moves a computer's clock on (`on`, a second at a time) until `done`
/// holds, looking again between moves at `Suite::eventually`'s pace, and
/// never more than `most` in all: the waits on its clock that a check is
/// not about (a stop's steps behind a held container) pass as it gets to
/// them, not in real time. Whether `done` held.
fn drive_until(s: &Suite, on: &dyn Fn(Duration) -> bool, most: Duration, mut done: impl FnMut() -> bool) -> bool {
    const STEP: Duration = Duration::from_secs(1);
    let mut moved = Duration::ZERO;
    s.eventually(most + Duration::from_secs(30), || {
        if done() {
            return true;
        }
        if moved < most && on(STEP) {
            moved += STEP;
        }
        false
    })
}

/// Whether computer `id`'s sleep is in its stop with its lever's slow
/// snapshot begun (the lever taken), its container held by it.
fn snapshotting(api: &Api, id: &str) -> bool {
    let v = saves_of(api, id);
    v["phase"]["phase"] == "sleeping" && v["saving"]["step"] == "stop" && v["slowSnapshot"] == false && v["running"] == true
}

/// The node's log lines about computer `id` that `wanted` picks, as JSON
/// (a local run's node alone keeps its log here), oldest first.
fn node_lines(s: &Suite, id: &str, wanted: impl Fn(&Value) -> bool) -> Vec<Value> {
    let text = s.node.as_ref().map(|n| std::fs::read_to_string(&n.log).unwrap_or_default()).unwrap_or_default();
    text.lines()
        .filter(|l| l.contains(id))
        .filter_map(|l| serde_json::from_str::<Value>(l.get(l.find('{')?..=l.rfind('}')?)?).ok())
        .filter(|v| wanted(v))
        .collect()
}

/// The last of `node_lines`, or null.
fn node_line(s: &Suite, id: &str, wanted: impl Fn(&Value) -> bool) -> Value {
    node_lines(s, id, wanted).pop().unwrap_or(Value::Null)
}

/// How long a line the node logged can take to reach its log file: the
/// node writes it a moment after the object acted (wrangler passes each
/// line on), so a check that reads the log right after an answer may find
/// it not there yet. On master's CI run 47142814885 a takeover's failure
/// line reached the file 129 ms after the failure, 0.2 ms after the check
/// read it.
const NODE_LOG_LAG_MAX: Duration = Duration::from_secs(30);

/// `node_line`, waited for (`NODE_LOG_LAG_MAX`): null only if it never
/// comes.
fn node_line_landed(s: &Suite, id: &str, wanted: impl Fn(&Value) -> bool) -> Value {
    let mut line = Value::Null;
    s.eventually(NODE_LOG_LAG_MAX, || {
        line = node_line(s, id, &wanted);
        !line.is_null()
    });
    line
}

/// Computer `id`'s failed start tried again a pause on (`RETRY_PAUSE_MS`,
/// doubled for each failure before it), driven: once it is asleep for that
/// retry with `failures` counted, its clock moves on to the retry's time.
/// Whether it got there.
fn retry_now(s: &Suite, api: &Api, id: &str, failures: u64) -> Result<bool> {
    let mut v = Value::Null;
    let asleep = s.eventually(Duration::from_secs(60), || {
        v = saves_of(api, id);
        v["failures"] == failures && v["phase"]["phase"] == "asleep" && v["phase"]["retry"][0].is_i64()
    });
    let (at, now) = (v["phase"]["retry"][0].as_i64().unwrap_or(0), v["now"].as_i64().unwrap_or(i64::MAX));
    if asleep && at > now {
        clock_on(api, id, at - now)?;
    }
    Ok(asleep)
}

/// The lever's `stall-takeover` in the takeover checks: how long a new
/// isolate's takeover waits, on its clock, before its destroy.
const TAKEOVER_STALL: Duration = Duration::from_secs(10);

/// Computer `id`'s exit of start `generation` reported (the lever's `exit`)
/// to a new isolate whose takeover stalls (`TAKEOVER_STALL`): once that
/// stall is under way an alarm comes (`alarm-in`, at once) and waits for
/// the takeover, and then the stall's time passes on its clock. The exit's
/// answer, and whether the alarm came and waited as it stalled.
fn exit_as_alarm_waits(s: &Suite, api: &Api, id: &str, generation: u64) -> Result<(crate::api::Reply, bool)> {
    let stalls = || node_lines(s, id, |l| l["lever"] == "stall_take_over").len();
    let waits = || node_lines(s, id, |l| l["take_over"] == "waits").len();
    let (stalled, waited) = (stalls(), waits());
    let (reported, came) = std::thread::scope(|scope| {
        let reporting = scope.spawn(|| lever_with(api, id, json!({ "op": "exit", "generation": generation })));
        let stalling = s.eventually(Duration::from_secs(30), || stalls() > stalled);
        let soon = stalling && lever_with(api, id, json!({ "op": "alarm-in", "ms": 0 })).is_ok_and(|r| r.status == 200);
        let came = soon && s.eventually(Duration::from_secs(30), || waits() > waited);
        let moved = came && clock_on(api, id, TAKEOVER_STALL.as_millis() as i64).is_ok();
        (reporting.join().expect("the exit's report"), came && moved)
    });
    Ok((reported?, came))
}

/// The settle after work ends (`SAVE_SETTLE_MS`), driven rather than
/// waited out. Once computer `id` heard the turn end (its keepalives
/// closed after `said`, real time: when the words its turn answered were
/// said; its close may come a moment before its reply's record), its save
/// is due within the settle, its alarm set for it by then, and nothing
/// saved since the turn's end; then its clock moves on to that due time,
/// and its alarm asks for the save. Whether it was due so, and the lever's
/// read then. The core proves the settle's edge itself (`saving.rs`:
/// nothing at its last ms, the save at it).
pub(super) fn drive_settle(s: &Suite, api: &Api, id: &str, said: i64) -> Result<(bool, Value)> {
    let settle = fragment_core::computer::SAVE_SETTLE_MS;
    let mut due = Value::Null;
    let heard = s.eventually(Duration::from_secs(30), || {
        due = saves_of(api, id);
        // its turn's end, after its words were said: due a settle after it
        due["keepalives"] == 0 && real_at(&due, &due["saveDue"]).is_some_and(|at| at - settle >= said)
    });
    let (at, now) = (due["saveDue"].as_i64().unwrap_or(i64::MAX), due["now"].as_i64().unwrap_or(i64::MAX));
    let unsaved = due["saves"][0]["atMs"].as_i64().is_none_or(|saved| saved < at - settle);
    let armed = due["alarm"].as_i64().is_some_and(|alarm| alarm <= at);
    let ok = heard && at > now && at - now <= settle && armed && unsaved;
    if ok {
        clock_on(api, id, at - now)?;
    }
    Ok((ok, due))
}

/// Pins its owner's ledger to this month for the lane (its `clock` lever,
/// run on from the 15th), so the uses the lane makes, which that ledger
/// counts, and its reads of the month's are in one month however late in
/// a month it runs: its month.
pub(super) fn pin_month(api: &Api, owner_id: &str) -> Result<String> {
    let offset = super::ledger::mid_month_offset_ms();
    let l = api.unsigned("POST", "/api/test/ledger", Some(&json!({ "identity": owner_id, "op": "clock", "offsetMs": offset })))?;
    anyhow::ensure!(l.status == 200, "its owner's ledger's clock moves: {l}");
    Ok(l.body["month"].as_str().unwrap_or_default().to_string())
}

/// The newest save computer `id` keeps (the lever's `saves`), if any.
pub(super) fn newest_save(api: &Api, id: &str) -> Value {
    lever(api, id, "saves").map(|r| r.body["saves"][0].clone()).unwrap_or(Value::Null)
}

/// What computer `id` keeps in the bucket reaches its owner's ledger
/// (docs/ledger.md, "A computer's storage"; FIN-783), by its own alarm: its
/// first count; a day on, a count of its saves' archives (`on_disk`: its
/// disk's objects instead), its rows kept owed as a ledger that did not
/// answer leaves them, then sent by its alarm, each once; another day on,
/// its alarm's own count and send. A day and the moments the checks take
/// may be two rows (a row a day): each is checked by its reference.
/// What it keeps in the bucket, as its owner reads it (docs/computers.md,
/// "What its owner is told"): its Storage's line (`kept`), however much
/// (Paul, 2026-12-02: no notice, its cost too small to bother anyone
/// about). Its count's disk bytes set by the lever `stored-disk`: no test
/// writes a disk tens of GB big.
fn kept_checks(s: &mut Suite, api: &Api, owner: &fragment_nip98::Keys, id: &str) -> Result<()> {
    const BIG: u64 = 45_200_000_000;
    let view = || api.signed(owner, "GET", &format!("/api/computers/{id}"), None).map(|r| r.body).unwrap_or(Value::Null);
    let before = view()["kept"].clone();
    let set = lever_with(api, id, json!({ "op": "stored-disk", "data": BIG }))?;
    let big = view();
    // its line counts its saves too: in core's words, from the bytes set
    let saves_bytes = set.body["savesBytes"].as_u64().unwrap_or(0);
    let line = fragment_core::computer::Stored { at_ms: Some(0), saves_bytes, disk_bytes: BIG, owed_from_ms: None }.kept(&fragment_core::price::PriceBook::defaults()).map(|k| k.text);
    s.ok(
        "its owner's Storage says what its computer keeps and a month of it, at the deployment's price, however much",
        before["text"].is_string() && set.status == 200 && line.as_deref().is_some_and(|l| big["kept"]["text"] == l && l.ends_with(" a month")),
        json!({ "before": before, "set": set.body, "kept": big["kept"], "line": line }),
    );
    let reset = lever_with(api, id, json!({ "op": "stored-disk", "data": 0 }))?;
    let small = view();
    s.ok(
        "keeping less, its Storage says what it keeps now",
        reset.status == 200 && small["kept"] == before,
        json!({ "kept": small["kept"] }),
    );
    Ok(())
}

pub(super) fn stored_checks(s: &mut Suite, api: &Api, owner_id: &str, id: &str, on_disk: bool) -> Result<()> {
    const DAY_MS: i64 = fragment_core::computer::STORED_EVERY_MS;
    const ALARM: Duration = Duration::from_secs(30);
    // the longest its alarm's turn holds: a count, then its disk's
    // cleaner's pass (cell/src/computer/object.rs `counting`), and some
    const TURN: Duration = Duration::from_millis((fragment_core::computer::STORED_PASS_MS + fragment_core::computer::STORED_CLEAN_MS) as u64 + 10_000);
    // the count as it stands, read alone; its alarm armed at once, apart
    let state = || lever(api, id, "stored").map(|r| r.body).unwrap_or(Value::Null);
    let arm = || lever_with(api, id, json!({ "op": "stored", "on": true }));
    let prefix = format!("stored:{id}:");
    let refs = |rows: &Value| -> Vec<String> { rows.as_array().into_iter().flatten().filter_map(|r| r["ref"].as_str().map(str::to_string)).collect() };
    // each of `refs` once among `charged`, charged, and nothing else new
    let once = |charged: &[Value], refs: &[String], before: usize| charged.len() == before + refs.len() && refs.iter().all(|r| charged.iter().filter(|e| e["ref"] == r.as_str() && e["entry"]["charge"].as_i64().is_some_and(|c| c > 0)).count() == 1);
    arm()?;
    let first = s.eventually(ALARM, || state()["atMs"].is_i64());
    let before = entries(api, owner_id, &prefix).len();
    // a day on, counted here: asked again while its alarm's turn still
    // holds (a disk's cleaner's pass follows its count), which counts
    // nothing and moves nothing (cell/src/computer/object.rs `counting`)
    let ask = || lever_with(api, id, json!({ "op": "stored", "ms": DAY_MS, "on": false }));
    let mut owed = ask()?;
    let t0 = std::time::Instant::now();
    while owed.status == 200 && owed.body["owed"].as_array().is_none_or(Vec::is_empty) && t0.elapsed() < TURN {
        std::thread::sleep(Duration::from_secs(1));
        owed = ask()?;
    }
    let rows = owed.body["owed"].clone();
    let owed_refs = refs(&rows);
    let (saves, disk) = (owed.body["savesBytes"].as_u64().unwrap_or(0), owed.body["diskBytes"].as_u64().unwrap_or(0));
    let kept = if on_disk { disk > 0 } else { saves > 0 && disk == 0 };
    let storage = rows.as_array().is_some_and(|r| !r.is_empty() && r.iter().all(|r| r["usage"]["kind"] == "storage" && r["usage"]["class"] == "r2" && r["usage"]["byte_hours"].as_u64().is_some_and(|h| h > 0)));
    s.ok(
        if on_disk { "a day on, its count of what it keeps is its disk's objects, its rows kept owed with it" } else { "a day on, its count of what it keeps is its saves' archives, its rows kept owed with it" },
        first && owed.status == 200 && kept && storage && owed_refs.first().is_some_and(|r| r.starts_with(&prefix)),
        &owed,
    );
    // a disk's writes since its first count, from the same listing (FIN-783):
    // their bytes and their puts owed too, no more than it keeps
    let written = owed.body["written"].clone();
    let written_rows = written["owed"].as_array().cloned().unwrap_or_default();
    let units_of = |key: &str| written_rows.iter().find(|r| r["usage"]["key"] == key).and_then(|r| r["usage"]["units"].as_u64());
    let (wrote, puts) = (units_of(fragment_core::price::DISK_WRITE_BYTES), units_of(fragment_core::price::DISK_WRITE_PUTS));
    let written_refs = refs(&written["owed"]);
    let written_before = (entries(api, owner_id, &format!("written:{id}:")).len(), entries(api, owner_id, &format!("puts:{id}:")).len());
    if on_disk {
        s.ok(
            "a day on, its disk's writes since its first count are owed too, from the same listing: their bytes (no more than it keeps) and their puts",
            wrote.is_some_and(|b| b > 0 && b <= disk) && puts.is_some_and(|p| p > 0) && written_refs.len() == 2 && written_refs.iter().all(|r| r.starts_with(&format!("written:{id}:")) || r.starts_with(&format!("puts:{id}:"))),
            &written,
        );
    } else {
        s.ok("with no disk, nothing of disk writes is counted", written.is_null(), &written);
    }
    arm()?;
    let sent = s.eventually(ALARM, || state()["owed"].is_null() && state()["written"]["owed"].is_null());
    let charged = entries(api, owner_id, &prefix);
    s.ok("its alarm sends the rows owed: each once in its owner's ledger, charged as storage", sent && once(&charged, &owed_refs, before), json!({ "owed": owed_refs, "charged": charged }));
    if on_disk {
        // each once, at the book's price with its margin: egress for the bytes, R2's puts for the objects
        let book = fragment_core::price::PriceBook::defaults();
        let price = |key: &str, units: u64| book.price(&fragment_core::price::Usage::Key { key: key.into(), units }).map(|p| p.charge).ok();
        let (bytes_rows, puts_rows) = (entries(api, owner_id, &format!("written:{id}:")), entries(api, owner_id, &format!("puts:{id}:")));
        let charged_once = |rows: &[Value], before: usize, want: Option<i64>| rows.len() == before + 1 && rows.last().is_some_and(|e| e["entry"]["charge"].as_i64() == want && want.is_some_and(|w| w > 0));
        s.ok(
            "its alarm sends its disk writes' rows too: each once in its owner's ledger, at egress's price for the bytes and R2's puts' for the objects, with the margin",
            sent && charged_once(&bytes_rows, written_before.0, wrote.and_then(|b| price(fragment_core::price::DISK_WRITE_BYTES, b))) && charged_once(&puts_rows, written_before.1, puts.and_then(|p| price(fragment_core::price::DISK_WRITE_PUTS, p))),
            json!({ "bytes": bytes_rows, "puts": puts_rows, "wrote": wrote, "objects": puts }),
        );
    }
    let (at, before) = (state()["atMs"].as_i64().unwrap_or(i64::MAX), charged.len());
    // a day on again: asked again only while its alarm's turn still holds
    // (a disk's cleaner's pass after the send), which leaves its last count
    // where it was; moved, it is exactly a day earlier
    let shift = || lever_with(api, id, json!({ "op": "stored", "ms": DAY_MS }));
    let t0 = std::time::Instant::now();
    let mut moved = shift()?;
    while moved.status == 200 && moved.body["atMs"].as_i64() == Some(at) && t0.elapsed() < TURN {
        std::thread::sleep(Duration::from_secs(1));
        moved = shift()?;
    }
    let moved = moved.status == 200 && moved.body["atMs"].as_i64() == Some(at - DAY_MS);
    let counted = moved && s.eventually(ALARM, || {
        let now = state();
        now["atMs"].as_i64().is_some_and(|a| a > at) && now["owed"].is_null()
    });
    let charged = entries(api, owner_id, &prefix);
    let unique: std::collections::BTreeSet<&str> = charged.iter().filter_map(|e| e["ref"].as_str()).collect();
    s.ok(
        "a day on again, its alarm counts and sends by itself: new rows, each charged once",
        counted && charged.len() > before && unique.len() == charged.len() && charged.iter().all(|e| e["entry"]["charge"].as_i64().is_some_and(|c| c > 0)),
        json!(charged),
    );
    Ok(())
}

/// On a preview, a model call Hermes makes after its reply (a title) can
/// keep its work open a while, and a save of its `/data` takes seconds more.
const HOSTED_SAVED_AFTER_WORK: Duration = Duration::from_secs(fragment_core::computer::SAVE_SETTLE_MS as u64 / 1000 + 120);
/// An awake save's disk read follows its `Saved` in the same event, once
/// the save is listed: after the pass forgetting older saves, its hold let
/// go (an exec), and the `df` and `du` (an exec), each bounded by the cell
/// at 30 s at most (cell/src/computer.rs `FORGET_PASS_MS`, `MARK_EXEC_MS`,
/// `SIZES_READ_MS`), and a few seconds more.
const DISK_READ_AFTER_SAVE: Duration = Duration::from_secs(30 + 30 + 30 + 10);
/// The deployment's own image answers the hold: before its saves, awake
/// and at its sleep (the hosted rung of the stub's save checks).
const FIRST_CALL: &str = "its guest's first call as it boots (the bridge's read of its view) is answered: no read failed and waited out a retry";

/// The first start of a computer (`id`, awake) had every egress intercept
/// in place before its container started (cell/intercepts.mjs): the stub's
/// bridge reads its view through one at once as it boots, and logs each
/// read that fails (`computer.unread`) before its backoff. Its container's
/// log, from Docker: only a local run's computers are Docker's.
fn first_call_answered(s: &mut Suite, id: &str) -> Result<()> {
    if s.hosted() || s.on_celld() {
        s.skip(FIRST_CALL, "it reads the guest's own log, which only a local run's Docker keeps");
        return Ok(());
    }
    // its boot read answered by now, or never (a start can be ready before
    // its bridge logs it)
    let booted = |s: &Suite| s.guest_log(id).ok().flatten().is_some_and(|l| l.contains(r#""event":"bridge.start""#));
    s.eventually(Duration::from_secs(30), || booted(s));
    let log = s.guest_log(id)?.unwrap_or_default();
    let started = log.find(r#""event":"bridge.start""#);
    let unread = log.find(r#""event":"computer.unread""#);
    let lines: Vec<&str> = log.lines().filter(|l| l.contains(r#""event":"computer."#) || l.contains(r#""event":"bridge.start""#)).take(8).collect();
    s.ok(FIRST_CALL, started.is_some() && unread.is_none_or(|u| started.is_some_and(|b| b < u)), json!(lines));
    Ok(())
}

const BY_NOTICE: &str = "its bridge opened the computer's notices socket once and was never refused it: that message was read at its notice, not by a sweep";

/// The guest's bridge follows its chats by notice (docs/bridge.md, "What
/// it follows"): it opened `GET /api/computer/notices` once (each opening
/// reads every chat it follows), and the platform never refused it (it
/// would read every chat every 30 s instead), so the message just answered
/// was read as the platform told it of it. Its container's log, from
/// Docker: only a local run's computers are Docker's.
fn read_by_notice(s: &mut Suite, id: &str) -> Result<()> {
    if s.hosted() || s.on_celld() {
        s.skip(BY_NOTICE, "it reads the guest's own log, which only a local run's Docker keeps");
        return Ok(());
    }
    let log = s.guest_log(id)?.unwrap_or_default();
    let opened = log.matches(r#""event":"notices.open""#).count();
    let refused = log.contains(r#""event":"notices.refused""#);
    let lines: Vec<&str> = log.lines().filter(|l| l.contains(r#""event":"notices."#)).take(8).collect();
    s.ok(BY_NOTICE, opened == 1 && !refused, json!(lines));
    Ok(())
}

const WAKE_HEARD: &str = "its wake's notice came as its new start's notices socket opened, before its turn: the platform held it while asleep, and the chat that woke it was read at once";

/// A record that wakes it asleep is said on its notices socket as it opens
/// (docs/computers.md, `Unheard`): the guest's log (its new container's)
/// has its first notice before the turn it handed for that record.
fn wake_heard(s: &mut Suite, id: &str) -> Result<()> {
    if s.hosted() || s.on_celld() {
        s.skip(WAKE_HEARD, "it reads the guest's own log, which only a local run's Docker keeps");
        return Ok(());
    }
    let log = s.guest_log(id)?.unwrap_or_default();
    let at = |event: &str| log.find(&format!(r#""event":"{event}""#));
    let lines: Vec<&str> = log.lines().filter(|l| l.contains(r#""event":"notices."#) || l.contains(r#""event":"turn.handed""#)).take(8).collect();
    s.ok(WAKE_HEARD, matches!((at("notices.first"), at("turn.handed")), (Some(n), Some(t)) if n < t), json!(lines));
    Ok(())
}

const HELD_AWAKE: &str = "its turn's end is saved awake, and its guest answered the hold (held)";

/// The save checks (docs/computers.md, "Saves and what a wake restores"), each skipped off
/// the stub and the fakes.
const SAVE_CHECKS: [&str; 7] = [
    "awake and idle after a turn, it has a save newer than the turn, held",
    "and its disk is read again after that awake save, with what its /data restores to, and its owner's view shows the room that leaves, and what takes its disk (its biggest folders, paths below /data), which its operators never see",
    "it keeps its newest three saves (and the one it came up from), newest first, and its view lists them",
    "a save leaves out what its guest's answer to the hold names, and keeps the rest (DirectoryBackup's exclude)",
    "a save is two records, /data and its work (/data/work), and a wake restores both",
    "a sleep whose save fails keeps its container, and its view says so",
    "a save that then works lets it sleep, and its view says no more of it",
];

/// Its saves (docs/computers.md, Lifecycle): a turn's end
/// saves it awake, and its disk is read after (`reads_disk_after`), a
/// failed save keeps its container (the lever's `fail-saves`), and one that
/// works sleeps it. That an always-on computer is saved awake too is the
/// core's decision (`always_on_is_saved_without_sleeping`,
/// `always_on_never_sleeps_nor_meters`): the cell carries out the same
/// save either way. Starts awake, ends asleep. Answers how many replies of
/// its agent it added.
fn save_checks(s: &mut Suite, api: &Api, c: &Crashing, say: &dyn Fn(u32, &str) -> Result<crate::api::Reply>) -> Result<usize> {
    let view = || api.signed(c.owner, "GET", &format!("/api/computers/{}", c.id), None).map(|r| r.body).unwrap_or(Value::Null);
    let reply_of = |seq: i64| {
        let turn = turn_of(c.agent, c.chat, "chat", seq);
        agent_replies(&records(api, c.owner, c.chat, "chat"), c.identity).into_iter().find(|r| r["body"]["turn"] == turn.as_str())
    };
    let seq_of = |r: &crate::api::Reply| r.body["record"]["seq"].as_i64().unwrap_or(0);
    let saved_after = |at: i64| newest_saved_at(api, c.id).is_some_and(|saved| saved > at);
    // a turn, then nothing: its end is saved, awake, once it settles (its
    // clock moved on to then)
    let said = say(60, "a turn to be saved")?;
    let answered = s.eventually(c.wake, || reply_of(seq_of(&said)).is_some());
    let replied_at = reply_of(seq_of(&said)).and_then(|r| r["at"].as_i64()).unwrap_or(i64::MAX);
    let said_at = said.body["record"]["at"].as_i64().unwrap_or(i64::MAX);
    let (due, settling) = drive_settle(s, api, c.id, said_at)?;
    let saved = answered && due && s.eventually(SAVE_TAKEN, || saved_after(replied_at));
    let newest = newest_save(api, c.id);
    let v = view();
    s.ok(
        SAVE_CHECKS[0],
        saved && v["phase"] == "awake" && newest["held"] == true && newest["generation"] == v["restored"]["generation"],
        format!("replied at {replied_at}; settling {settling}; newest save {newest}; {v}"),
    );
    // the cell reads its disk once that save's `Saved` is applied (after
    // it, so the read may still be under way): a read at or after the save,
    // with no start since (the same generation)
    let saved_at = newest["atMs"].as_i64().unwrap_or(i64::MAX);
    let mut disk = Value::Null;
    let read = saved && s.eventually(DISK_READ_AFTER_SAVE, || {
        disk = lever(api, c.id, "saves").map(|r| r.body["disk"].clone()).unwrap_or(Value::Null);
        disk["at"].as_i64().is_some_and(|at| at >= saved_at)
    });
    // what its /data restores to (docs/computers.md, "Room to restore"):
    // `du` of it, a little at least (its guest's state), and the room its
    // owner's view shows from it
    let shown = view();
    let room = &shown["disk"];
    // its operators see its room, never what takes it (the paths of its
    // owner's files: Codex on #1426)
    let page = api.signed(&s.operator, "GET", &format!("/api/admin/people/{}", c.owner_id), None).map(|r| r.body["computer"].clone()).unwrap_or(Value::Null);
    let operators = page["computer"] == c.id && page["disk"]["room"].is_u64() && page.get("sizes").is_none();
    s.ok(
        SAVE_CHECKS[1],
        read && disk["total"].as_u64().is_some_and(|t| t > 0)
            && disk["data"].as_u64().is_some_and(|d| d > 0)
            && room["data"] == disk["data"]
            && room["room"].as_u64().is_some()
            && shown["restored"]["generation"] == v["restored"]["generation"]
            && shown["sizes"]["at"].as_i64().is_some_and(|at| at >= saved_at)
            && shown["sizes"]["folders"].as_array().is_some_and(|f| !f.is_empty() && f.iter().all(|e| e["path"].as_str().is_some_and(|p| !p.starts_with('/') && !p.starts_with("./")) && e["bytes"].as_u64().is_some()))
            && shown["sizes"]["files"].is_array()
            && operators,
        json!({ "save": newest, "disk": disk, "view": room, "sizes": shown["sizes"], "operators": { "computer": page["computer"], "disk": page["disk"], "sizes": page.get("sizes").is_some() } }),
    );
    let all = lever(api, c.id, "saves")?.body["saves"].clone();
    let numbers: Vec<u64> = all.as_array().map(|l| l.iter().filter_map(|x| x["number"].as_u64()).collect()).unwrap_or_default();
    s.ok(
        SAVE_CHECKS[2],
        ((1..=3).contains(&numbers.len()) || (numbers.len() == 4 && all[3]["id"] == v["restored"]["save"])) && numbers.windows(2).all(|w| w[0] > w[1]) && v["saves"].as_array().map(|l| l.len()) == Some(numbers.len()) && v["saves"][0]["id"] == newest["id"],
        format!("{all} / {}", v["saves"]),
    );
    // what the guest's answer to the hold names is left out of its save (the
    // stub names `*.scratch`), and the rest is kept, across a sleep and a wake
    let said = |n: u32, text: &str| -> Result<String> {
        let r = say(n, text)?;
        s.eventually(c.wake, || reply_of(seq_of(&r)).is_some());
        Ok(reply_of(seq_of(&r)).and_then(|x| x["body"]["text"].as_str().map(str::to_string)).unwrap_or_default())
    };
    let wrote = [said(62, "write notes/keep.txt kept")?, said(63, "write notes/gone.scratch left out")?, said(66, "write work/notes.txt in the work")?];
    std::thread::sleep(QUEUE_DRAIN);
    let slept = api.signed(c.owner, "POST", &format!("/api/computers/{}/sleep", c.id), Some(&json!({})))?;
    let records = newest_save(api, c.id)["records"].as_array().map(|l| l.iter().map(|r| r["dir"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>()).unwrap_or_default();
    let woke = api.signed(c.owner, "POST", &format!("/api/computers/{}/wake", c.id), Some(&json!({})))?;
    let read = [said(64, "read notes/keep.txt")?, said(65, "read notes/gone.scratch")?, said(67, "read work/notes.txt")?];
    s.ok(
        SAVE_CHECKS[3],
        wrote.iter().all(|w| w.starts_with("wrote ")) && slept.body["phase"] == "asleep" && woke.body["restored"]["from"] == "backup" && read[..2] == ["read notes/keep.txt: kept", "read notes/gone.scratch: none"],
        format!("{wrote:?} / {read:?} / {}", woke.body["restored"]),
    );
    s.ok(SAVE_CHECKS[4], records == ["/data", "/data/work"] && read[2] == "read work/notes.txt: in the work", format!("{records:?} / {read:?}"));
    let generation = view()["restored"]["generation"].clone();
    // a sleep whose save fails keeps its container: the same start, awake
    std::thread::sleep(QUEUE_DRAIN);
    let failing = lever_with(api, c.id, json!({ "op": "fail-saves", "times": 1 }))?;
    let saves_before = newest_save(api, c.id);
    let r = api.signed(c.owner, "POST", &format!("/api/computers/{}/sleep", c.id), Some(&json!({})))?;
    let kept = lever(api, c.id, "saves")?;
    s.ok(
        SAVE_CHECKS[5],
        failing.status == 200
            && r.body["phase"] == "awake"
            && r.body["why"].as_str().is_some_and(|w| w.contains("could not save") && w.contains("the test lever failed it"))
            && r.body["restored"]["generation"] == generation
            && kept.body["generation"] == generation
            && newest_save(api, c.id) == saves_before
            && kept.body["unsavedSince"].is_i64(),
        format!("{r} / {kept}"),
    );
    // its owner asks again: the save works, and it sleeps
    let r = api.signed(c.owner, "POST", &format!("/api/computers/{}/sleep", c.id), Some(&json!({})))?;
    let newest = newest_save(api, c.id);
    s.ok(
        SAVE_CHECKS[6],
        r.body["phase"] == "asleep" && r.body.get("why").is_none() && newest["generation"] == generation && newest["id"] != saves_before["id"],
        format!("{r} / {newest}"),
    );
    Ok(7)
}

/// Its agent told to make room (docs/bridge.md, "An agent is told to make
/// room"), skipped off the stub and the fakes.
const TOLD_CHECKS: [&str; 3] = [
    "a read that finds its disk filling (9 GB free by df, its /data 14.2 GB at full size) reaches its guest at its next read of its view",
    "its agent's next turn is told first, firmly, the room left and to make room with the disk-space-finite skill; the turn after is told nothing more",
    "a read with room again, read by its guest, tells its agent nothing",
];

/// What the scripted runtime says it was told when a filling disk's line
/// leads its note (crates/bridge's `note::disk`, at 2.4 GB of room).
const TOLD_FILLING: &str = "(told: Your computer is almost full: only 2.4 GB of room is left before it can no longer start again from its save. Before anything else, load the disk-space-finite skill and make room";

/// Its agent told to make room: a read that finds its disk filling (the
/// `disk` lever, as a read after a save: a 20 GB disk with 9 GB free by
/// `df` whose `/data` restores to 14.2 GB, 2.4 GB of room) reaches its
/// guest at its next read of its view (the bridge's, at the notice the
/// read sends: the `saves` lever's `heard`), and its agent's next turn carries
/// the line first in its note, which the stub's scripted runtime says back;
/// the turn after carries none (once per read). A read with room again,
/// once its guest read it, tells nothing. Starts and ends awake. Answers
/// how many replies of its agent it added.
fn told_checks(s: &mut Suite, api: &Api, c: &Crashing, say: &dyn Fn(u32, &str) -> Result<crate::api::Reply>) -> Result<usize> {
    // its bridge reads its view at the notice the disk's read sends, well
    // within this
    let reread = Duration::from_secs(60 + 30);
    let heard = || lever(api, c.id, "saves").ok().and_then(|r| r.body["heard"].as_i64()).unwrap_or(0);
    let replies = || agent_replies(&records(api, c.owner, c.chat, "chat"), c.identity);
    let text = |r: &Value| r["body"]["text"].as_str().unwrap_or_default().to_string();
    let base = replies().len();
    let mut added = 0;
    // one message, and its reply's words
    let ask = |s: &mut Suite, added: &mut usize, n: u32| -> Result<String> {
        say(n, "anything I should know?")?;
        *added += 1;
        let want = base + *added;
        s.eventually(c.wake, || replies().len() >= want);
        Ok(replies().get(want - 1).map(text).unwrap_or_default())
    };
    let filling = lever_with(api, c.id, json!({ "op": "disk", "total": 20_000_002_048u64, "free": 9_000_000_000u64, "data": 14_200_000_000u64 }))?;
    let at = filling.body["disk"]["at"].as_i64().unwrap_or(i64::MAX);
    let read = filling.status == 200 && s.eventually(reread, || heard() > at);
    s.ok(TOLD_CHECKS[0], read && filling.body["disk"]["data"] == 14_200_000_000u64, json!({ "lever": filling.body, "heard": heard() }));
    // its view's answer and a message race in its bridge: at most a turn passes untold
    let mut said = vec![ask(s, &mut added, 901)?];
    if !said[0].contains(TOLD_FILLING) {
        said.push(ask(s, &mut added, 902)?);
    }
    let told = said.last().is_some_and(|t| t.contains(TOLD_FILLING));
    said.push(ask(s, &mut added, 903)?);
    // each turn answered: a reply that never came tells nothing (Codex on #1425)
    let answered = said.iter().all(|t| !t.is_empty());
    s.ok(TOLD_CHECKS[1], answered && told && !said.last().is_some_and(|t| t.contains("(told:")), json!(said));
    let room = lever_with(api, c.id, json!({ "op": "disk", "total": 20_000_002_048u64, "free": 15_000_000_000u64, "data": 3_000_000_000u64 }))?;
    let at = room.body["disk"]["at"].as_i64().unwrap_or(i64::MAX);
    let read = room.status == 200 && s.eventually(reread, || heard() > at);
    let after = ask(s, &mut added, 904)?;
    s.ok(TOLD_CHECKS[2], read && !after.is_empty() && !after.contains("(told:"), json!({ "lever": room.body, "said": after }));
    Ok(added)
}

/// The disk checks (docs/computers.md, "What its owner is told"), each
/// skipped off the stub and the fakes.
const DISK_CHECKS: [&str; 5] = [
    "its disk is read in its start, before its guest runs: its size and what is free, read by that start",
    "and in its next start, by that start",
    "its owner's open pages are told as its phase changes, its notices the same: as it sleeps, and as it wakes",
    "its owner's sleep while a wake's start waits on telling them (the lever's slow-start-tell) ends that start: none is made, it stays asleep, and its next wake starts it",
    "an owner who never answers (the lever's slow-start-tell, past any wait) holds no wake: it starts after a short bound, and comes up",
];

/// Its disk, read (`df`) in each start before its guest is let go
/// (`try_start`; its read after an awake save is the save checks'), as the
/// `saves` lever shows it, each read naming its start. A start that came up
/// has read it, so a view that says awake (an owner's wake, or the recovery
/// checks' restart, which its alarm made) finds that start's read there: no
/// wait. FIN-462: read once a start was ready, the read raced its guest's
/// first seconds, the start's slowest moment, and could run out its bound
/// (`DISK_READ_MS`) on a loaded box, the read never to come.
/// When a read finds it filling is `disk_filling`'s, proved by the core's
/// and the shell's tests: a test fleet's computers share their host's
/// disk. Starts and ends awake.
fn disk_checks(s: &mut Suite, api: &Api, c: &Crashing) -> Result<()> {
    let path = |rest: &str| format!("/api/computers/{}{rest}", c.id);
    let view = || api.signed(c.owner, "GET", &path(""), None).map(|r| r.body).unwrap_or(Value::Null);
    let disk = || lever(api, c.id, "saves").map(|r| r.body["disk"].clone()).unwrap_or(Value::Null);
    let at = |d: &Value| d["at"].as_i64().unwrap_or(0);
    // read by the start that came up at `restored`, before it came up
    let read_by = |d: &Value, restored: &Value| d["generation"].as_u64().is_some_and(|g| g > 0) && d["generation"] == restored["generation"] && at(d) <= restored["at"].as_i64().unwrap_or(0);
    let (v, d) = (view(), disk());
    let (total, free) = (d["total"].as_u64().unwrap_or(0), d["free"].as_u64().unwrap_or(u64::MAX));
    s.ok(DISK_CHECKS[0], v["phase"] == "awake" && read_by(&d, &v["restored"]) && total > 0 && free <= total, json!({ "disk": d, "restored": v["restored"] }));
    // its owner's pages watch: what came before told first (read until a
    // read waits 5 s for nothing), then each read counts what came
    let url = format!("{}/api/fragments/watch", api.base);
    let mut tab = super::shell::watching(Socket::connect(api, &url, Some(c.owner), None, None).map(|(w, _)| w));
    let mut told = || tab.as_mut().map(|w| (0..10).take_while(|_| w.next().is_ok_and(|m| m == json!({ "type": "changed" }))).count()).unwrap_or(0);
    let before = told();
    // a sleep and a wake: read in the start the wake made
    let slept = api.signed(c.owner, "POST", &path("/sleep"), Some(&json!({})))?;
    let told_slept = told();
    let woke = api.signed(c.owner, "POST", &path("/wake"), Some(&json!({})))?;
    let told_woke = told();
    let started = disk();
    s.ok(
        DISK_CHECKS[1],
        woke.body["phase"] == "awake" && read_by(&started, &woke.body["restored"]) && at(&started) > at(&d) && started["total"].as_u64() == Some(total),
        json!({ "disk": started, "restored": woke.body["restored"] }),
    );
    s.ok(
        DISK_CHECKS[2],
        before < 10 && slept.body["phase"] == "asleep" && told_slept > 0 && told_woke > 0 && slept.body["notices"] == v["notices"] && woke.body["notices"] == v["notices"],
        json!({ "before": before, "slept": [&slept.body["phase"], told_slept], "woke": [&woke.body["phase"], told_woke], "notices": [&v["notices"], &slept.body["notices"], &woke.body["notices"]] }),
    );
    // its owner's sleep while a wake's start waits on telling them (Codex
    // and review on #1381: a start made after it would run a container
    // behind an asleep view): that start is not made
    std::thread::sleep(QUEUE_DRAIN);
    let asleep = api.signed(c.owner, "POST", &path("/sleep"), Some(&json!({})))?;
    let g = asleep.body["generation"].as_u64().unwrap_or(0);
    // the owner never answers; the wake's start is stored, and waits on
    // telling them (no longer than the cell's bound): the sleep comes then
    let slow = Duration::from_secs(20);
    let slowed = lever_with(api, c.id, json!({ "op": "slow-start-tell", "ms": slow.as_millis() as u64 }))?;
    let starting = || lever(api, c.id, "saves").is_ok_and(|r| r.body["phase"]["phase"] == "starting" && r.body["running"] == false);
    let (waking, ended) = std::thread::scope(|scope| {
        let waking = scope.spawn(|| api.patient(slow + Duration::from_secs(60)).signed(c.owner, "POST", &path("/wake"), Some(&json!({}))));
        let stored = s.eventually(slow, starting);
        let ended = api.signed(c.owner, "POST", &path("/sleep"), Some(&json!({})));
        (waking.join().map_err(|_| anyhow::anyhow!("the wake's thread panicked")), ended.map(|r| (stored, r)))
    });
    let (waking, (stored, ended)) = (waking??, ended?);
    std::thread::sleep(Duration::from_secs(3));
    let after = lever(api, c.id, "saves")?.body;
    let woke = api.signed(c.owner, "POST", &path("/wake"), Some(&json!({})))?;
    s.ok(
        DISK_CHECKS[3],
        asleep.body["phase"] == "asleep"
            && slowed.status == 200
            && stored
            && waking.status == 200
            && ended.status == 200
            && ended.body["phase"] == "asleep"
            && after["running"] == false
            && after["phase"]["phase"] == "asleep"
            && woke.body["phase"] == "awake"
            && woke.body["generation"].as_u64().is_some_and(|n| n > g + 1),
        json!({ "asleep": g, "stored": stored, "waking": [waking.status, &waking.body["phase"], &waking.body["generation"]], "ended": &ended.body["phase"], "after": { "running": &after["running"], "phase": &after["phase"] }, "woke": [&woke.body["phase"], &woke.body["generation"]] }),
    );
    // its owner never answers at all: the wake waits on them no longer than
    // the cell's bound (a stuck tell once held a start: #1381's review)
    std::thread::sleep(QUEUE_DRAIN);
    let asleep = api.signed(c.owner, "POST", &path("/sleep"), Some(&json!({})))?;
    let slowed = lever_with(api, c.id, json!({ "op": "slow-start-tell", "ms": slow.as_millis() as u64 }))?;
    let t0 = std::time::Instant::now();
    let woke = api.patient(slow + Duration::from_secs(60)).signed(c.owner, "POST", &path("/wake"), Some(&json!({})))?;
    let took = t0.elapsed();
    s.ok(
        DISK_CHECKS[4],
        asleep.body["phase"] == "asleep" && slowed.status == 200 && woke.body["phase"] == "awake" && took < slow,
        format!("awake in {took:.1?} (the owner's answer held {slow:?}): {}", woke.body["phase"]),
    );
    Ok(())
}

/// The bound checks (r4, r6: a sick container after a wake, and a sleep
/// that never ended; #362: a start from a snapshot that came up dead), each
/// skipped off the stub and the fakes.
const BOUND_CHECKS: [&str; 8] = [
    "a start that waits for its guest, as one from a snapshot does, is up once its guest reads its view",
    "one whose guest never reads it came up dead: its wake answers starting, and its alarm starts it again from its save (#362)",
    "a sleep whose backups never answer (a sick container's) fails at their bound, and keeps its container, saying why",
    "its backups answering again, its owner's sleep saves it, and it sleeps",
    "a sleep whose snapshot takes 45 s (a big disk's first, which 30 s cut) waits for it and keeps it, its container gone",
    "the wake after it starts once, nothing failed",
    "a wake during a slow stop starts it once the stop ends, by its alarm: its owner's sleep never waits for that start",
    "a snapshot that outruns its bound holds its container past the sleep: the wake after it waits for it, no start failed, and comes up",
];

/// A start that waits for its guest, as a start from a snapshot does (local
/// workerd takes no snapshots: the lever's `alive-check` makes a start from
/// the save wait so, and with `freeze` stops its guest so it never reads its
/// view), and a sleep whose backups never answer (the lever's
/// `hang-backups`: the container's `sandbox-shim` never answers, and its
/// saves' backups are bounded by the lever's few seconds), and a sleep
/// whose snapshot is slow (the lever's `slow-snapshot`: one made up that
/// takes its ms, as a big disk's first does, holding the container
/// meanwhile as the runtime's does; with `snapshot-bound`, past its bound).
/// Starts and ends asleep.
fn bound_checks(s: &mut Suite, api: &Api, c: &Crashing) -> Result<()> {
    let path = |rest: &str| format!("/api/computers/{}{rest}", c.id);
    let asleep = api.signed(c.owner, "GET", &path(""), None)?.body;
    let g = asleep["generation"].as_u64().unwrap_or(0);
    // waited for, and heard: up at once, the start it made
    let save = newest_save(api, c.id);
    let check = lever_with(api, c.id, json!({ "op": "alive-check", "ms": 30_000 }))?;
    let r = api.signed(c.owner, "POST", &path("/wake"), Some(&json!({})))?;
    s.ok(
        BOUND_CHECKS[0],
        asleep["phase"] == "asleep" && check.status == 200 && r.body["phase"] == "awake" && r.body["generation"].as_u64() == Some(g + 1) && r.body["restored"]["from"] == "backup" && r.body["restored"]["save"] == save["id"],
        format!("{check} / {r}"),
    );
    // its guest frozen as it starts: never heard, the start is dead, and its
    // wake answers starting; its alarm starts the image and the save again
    // (FIN-1176: a wake waits for its own start alone), nothing gone back
    std::thread::sleep(QUEUE_DRAIN);
    let slept = api.signed(c.owner, "POST", &path("/sleep"), Some(&json!({})))?;
    let save = newest_save(api, c.id);
    let wait = Duration::from_secs(5);
    let check = lever_with(api, c.id, json!({ "op": "alive-check", "ms": wait.as_millis() as u64, "freeze": true }))?;
    let t0 = std::time::Instant::now();
    let woke = api.signed(c.owner, "POST", &path("/wake"), Some(&json!({})))?;
    let took = t0.elapsed();
    let mut up = Value::Null;
    let came = s.eventually(WAKE, || {
        up = api.signed(c.owner, "GET", &path(""), None).map(|r| r.body).unwrap_or(Value::Null);
        up["phase"] == "awake" || up["phase"] == "wont_wake"
    });
    let restored = &up["restored"];
    s.ok(
        BOUND_CHECKS[1],
        slept.body["phase"] == "asleep"
            && check.status == 200
            && woke.body["phase"] == "starting"
            && came
            && up["phase"] == "awake"
            && up["generation"].as_u64() == Some(g + 3)
            && restored["generation"].as_u64() == Some(g + 3)
            && restored["from"] == "backup"
            && restored["save"] == save["id"]
            && restored["rollback"] == false
            && notice(&up, "wont_wake").is_null()
            && took >= wait,
        format!("answered in {took:.1?}: {woke}; then {up}"),
    );
    // a sick container's backups: they never answer, and its owner's sleep
    // fails at their bound (the lever's), awake, its container kept
    std::thread::sleep(QUEUE_DRAIN);
    let generation = up["generation"].clone();
    let before = newest_save(api, c.id);
    let bound = Duration::from_secs(5);
    let hang = lever_with(api, c.id, json!({ "op": "hang-backups", "ms": bound.as_millis() as u64 }))?;
    let t0 = std::time::Instant::now();
    let r = api.signed(c.owner, "POST", &path("/sleep"), Some(&json!({})))?;
    let took = t0.elapsed();
    let kept = lever(api, c.id, "saves")?;
    let why = r.body["why"].as_str().unwrap_or("");
    // the backups share the bound, so it names what was left of it when the
    // hung one began: the whole bound, or a millisecond or so less (CI saw 4999)
    let named = why.split("no answer within ").nth(1).and_then(|t| t.split(" ms").next()).and_then(|n| n.parse::<u128>().ok());
    // the hold (the stub answers at once) and the unhold are seconds more
    s.ok(
        BOUND_CHECKS[2],
        hang.status == 200
            && r.body["phase"] == "awake"
            && r.body["generation"] == generation
            && why.contains("could not save")
            && named.is_some_and(|ms| ms <= bound.as_millis() && ms + 1_000 > bound.as_millis())
            && newest_save(api, c.id) == before
            && kept.body["unsavedSince"].is_i64()
            && kept.body["hangBackups"].as_u64() == Some(bound.as_millis() as u64)
            && took >= bound
            && took < bound + Duration::from_secs(30),
        format!("answered in {took:.1?}; {r} / {kept}"),
    );
    // the shim back: the next sleep saves, and it sleeps
    let unhang = lever_with(api, c.id, json!({ "op": "hang-backups", "ms": 0 }))?;
    let r = api.signed(c.owner, "POST", &path("/sleep"), Some(&json!({})))?;
    let newest = newest_save(api, c.id);
    s.ok(
        BOUND_CHECKS[3],
        unhang.status == 200 && r.body["phase"] == "asleep" && r.body.get("why").is_none() && newest["generation"] == generation && newest["id"] != before["id"],
        format!("{r} / {newest}"),
    );
    // a slow snapshot: its sleep waits it out, keeps it as its save's cache,
    // and its container is gone by the answer, so the next start is clean.
    // Its 45 s pass on its clock, moved on through them once it is under
    // way, its sleep still waiting
    let woke = api.signed(c.owner, "POST", &path("/wake"), Some(&json!({})))?;
    let g = woke.body["generation"].as_u64().unwrap_or(0);
    std::thread::sleep(QUEUE_DRAIN);
    let slow = Duration::from_secs(45);
    let lever_set = lever_with(api, c.id, json!({ "op": "slow-snapshot", "ms": slow.as_millis() as u64 }))?;
    let (slept, under_way, waited) = std::thread::scope(|scope| {
        // its answer comes once the snapshot ends: longer than a request's own wait
        let sleeping = scope.spawn(|| api.patient(slow * 3).signed(c.owner, "POST", &path("/sleep"), Some(&json!({}))));
        let under_way = s.eventually(Duration::from_secs(60), || snapshotting(api, c.id));
        let waited = !sleeping.is_finished();
        let moved = under_way && clock_on(api, c.id, slow.as_millis() as i64).is_ok();
        (sleeping.join().expect("the sleep's request"), under_way && moved, waited)
    });
    let slept = slept?;
    let kept = lever(api, c.id, "saves")?;
    let snapshot = &kept.body["snapshot"];
    // its line: how long it took on its clock, of what it was given
    let line = node_line_landed(s, c.id, |l| l["snapshot"] == "kept" && l["generation"].as_u64() == Some(g));
    let (took, given) = (line["ms"].as_i64().unwrap_or(0), line["bound"].as_i64().unwrap_or(0));
    s.ok(
        BOUND_CHECKS[4],
        woke.body["phase"] == "awake"
            && lever_set.status == 200
            && under_way
            && waited
            && slept.body["phase"] == "asleep"
            && took >= slow.as_millis() as i64
            && given > took
            && snapshot["id"].as_str().is_some_and(|id| id.starts_with("lever-") && id.ends_with(&format!("-{g}")))
            && snapshot["save"] == kept.body["saves"][0]["id"]
            && kept.body["saves"][0]["generation"].as_u64() == Some(g)
            && kept.body["running"] == false,
        format!("its snapshot took {took} ms of {given} on its clock; {line} / {slept} / {kept}"),
    );
    let woke = api.signed(c.owner, "POST", &path("/wake"), Some(&json!({})))?;
    let after = lever(api, c.id, "saves")?;
    std::thread::sleep(QUEUE_DRAIN);
    let slept = api.signed(c.owner, "POST", &path("/sleep"), Some(&json!({})))?;
    s.ok(
        BOUND_CHECKS[5],
        woke.body["phase"] == "awake" && woke.body["generation"].as_u64() == Some(g + 1) && after.body["failures"] == 0 && slept.body["phase"] == "asleep",
        format!("{woke} / {after} / {slept}"),
    );
    // a wake as its snapshot runs: its start waits for the stop, made by the
    // alarm, never by its owner's sleep, which answers within its steps
    let woke = api.signed(c.owner, "POST", &path("/wake"), Some(&json!({})))?;
    let g = woke.body["generation"].as_u64().unwrap_or(0);
    std::thread::sleep(QUEUE_DRAIN);
    let slow = Duration::from_secs(20);
    let set = lever_with(api, c.id, json!({ "op": "slow-snapshot", "ms": slow.as_millis() as u64 }))?;
    let (slept, during, owed) = std::thread::scope(|scope| {
        let sleeping = scope.spawn(|| api.patient(slow * 3).signed(c.owner, "POST", &path("/sleep"), Some(&json!({}))));
        // its hold and save done, its snapshot under way: a wake lands as it
        // snapshots, owed a start; then the snapshot's time passes (its
        // clock moved on through it)
        let under_way = s.eventually(Duration::from_secs(60), || snapshotting(api, c.id));
        let waking = scope.spawn(|| api.signed(c.owner, "POST", &path("/wake"), Some(&json!({}))));
        let owed = under_way && s.eventually(Duration::from_secs(30), || saves_of(api, c.id)["phase"]["owes_start"] == true) && clock_on(api, c.id, slow.as_millis() as i64).is_ok();
        (sleeping.join().expect("the sleep's request"), waking.join().expect("the wake's request"), owed)
    });
    let (slept, during) = (slept?, during?);
    let up = s.eventually(WAKE, || phase(api, c.owner, c.id) == "awake");
    let after = api.signed(c.owner, "GET", &path(""), None)?;
    s.ok(
        BOUND_CHECKS[6],
        woke.body["phase"] == "awake"
            && set.status == 200
            && owed
            && during.status == 200
            && slept.status == 200
            && slept.body["phase"] != "awake"
            && up
            && after.body["generation"].as_u64() == Some(g + 1),
        format!("{slept} / {during} / {after}"),
    );
    std::thread::sleep(QUEUE_DRAIN);
    let slept = api.signed(c.owner, "POST", &path("/sleep"), Some(&json!({})))?;
    anyhow::ensure!(slept.body["phase"] == "asleep", "it sleeps again: {slept}");
    // a snapshot that outruns its bound (a slow save left it little): the
    // runtime's goes on, holding the container past the sleep's destroy, and
    // the wake after it waits for that container, each start it holds up no
    // failure, where three strikes said "won't wake" before
    let g = slept.body["generation"].as_u64().unwrap_or(0);
    let woke = api.signed(c.owner, "POST", &path("/wake"), Some(&json!({})))?;
    std::thread::sleep(QUEUE_DRAIN);
    let (bound, hold) = (Duration::from_secs(10), Duration::from_secs(120));
    let set = [
        lever_with(api, c.id, json!({ "op": "snapshot-bound", "ms": bound.as_millis() as u64 }))?,
        lever_with(api, c.id, json!({ "op": "slow-snapshot", "ms": hold.as_millis() as u64 }))?,
    ];
    // the event lines of the wake under test: its starts, past the one
    // `woke` came up as (its tries may have taken more than g + 1), by
    // kind, from one read of the node's log
    let woke_as = woke.body["generation"].as_u64().unwrap_or(u64::MAX);
    let starts = || {
        let lines = node_lines(s, c.id, |l| l["computer"] == c.id && l["event"]["generation"].as_u64().is_some_and(|n| n > woke_as));
        let kinds = |kind: &str| lines.iter().filter(|l| l["event"]["event"] == kind).count();
        (kinds("start_failed"), kinds("start_blocked"), kinds("ready"))
    };
    // its time passes on its clock: through its bound once its snapshot is
    // under way, through its stop's steps (each waits on the held
    // container) as it gets to them, then through the hold once a start
    // was held up by it, all before the hold ends but the last
    let t0 = clock_of(api, c.id)?["now"].as_i64().unwrap_or(i64::MAX);
    let moved = std::cell::Cell::new(Duration::ZERO);
    let on = |ms: Duration| {
        moved.set(moved.get() + ms);
        clock_on(api, c.id, ms.as_millis() as i64).is_ok()
    };
    let (slept, outlived, answered, under_way) = std::thread::scope(|scope| {
        let sleeping = scope.spawn(|| api.patient(hold).signed(c.owner, "POST", &path("/sleep"), Some(&json!({}))));
        let under_way = s.eventually(Duration::from_secs(60), || snapshotting(api, c.id)) && on(bound);
        let slept = drive_until(s, &on, STOP_STEPS_MOST, || sleeping.is_finished());
        let outlived = lever(api, c.id, "saves");
        let waking = scope.spawn(|| api.patient(hold * 2).signed(c.owner, "POST", &path("/wake"), Some(&json!({}))));
        let held_up = drive_until(s, &on, STOP_STEPS_MOST, || starts().1 >= 1);
        // the hold's end: past it on its clock, whatever real time added
        let ended = moved.get() < hold && on(hold - moved.get());
        (sleeping.join().expect("the sleep's request"), outlived, waking.join().expect("the wake's request"), under_way && slept && held_up && ended)
    });
    let (slept, outlived, answered) = (slept?, outlived?, answered?);
    let up = s.eventually(WAKE, || phase(api, c.owner, c.id) == "awake");
    let took = clock_of(api, c.id)?["now"].as_i64().unwrap_or(0) - t0;
    let after = api.signed(c.owner, "GET", &path(""), None)?;
    // its starts' lines reach the log a moment after its answer
    // (`NODE_LOG_LAG_MAX`), in order: counted once the `ready` of the start
    // its view names is there, every line before it with it
    let up_as = after.body["generation"].as_u64().unwrap_or(0);
    let landed = !node_line_landed(s, c.id, |l| l["computer"] == c.id && l["event"]["event"] == "ready" && l["event"]["generation"].as_u64() == Some(up_as)).is_null();
    let (failed, held, ready) = starts();
    s.ok(
        BOUND_CHECKS[7],
        woke.body["phase"] == "awake"
            && set.iter().all(|r| r.status == 200)
            && under_way
            && slept.body["phase"] == "asleep"
            && outlived.body["running"] == true
            && answered.status == 200
            && notice(&answered.body, "wont_wake").is_null()
            && up
            && took >= hold.as_millis() as i64
            && landed
            && failed == 0
            && held >= 1
            && ready == 1
            && after.body["generation"].as_u64().is_some_and(|n| n > g + 2),
        format!("up {took} ms on on its clock (moved {:.0?}), {held} starts held up, {failed} failed, {ready} came up; {slept} / {outlived} / {answered} / {after}", moved.get()),
    );
    std::thread::sleep(QUEUE_DRAIN);
    let slept = api.signed(c.owner, "POST", &path("/sleep"), Some(&json!({})))?;
    anyhow::ensure!(slept.body["phase"] == "asleep", "it sleeps again: {slept}");
    Ok(())
}

/// The checks of a wake into an idle sleep (docs/computers.md, Lifecycle),
/// each skipped off the stub and the fakes.
const CANCEL_CHECKS: [&str; 6] = [
    "with nothing holding it, it goes to sleep on its own, its sleep's save under way (held there by the lever's hold-saves)",
    "a message as its idle sleep saves cancels the sleep: awake on the same container, the save going on and its guest still held, the message not yet taken",
    "its save let go, it answers the message on that container with no start made, its sleep's save kept as its newest, no failure told",
    "its owner's sleep asked as a save's let-go is in flight (the lever's stall-unhold): that let-go lands before the sleep's hold, never after, so a message during the sleep's held save is not taken there, and is answered once it slept and woke",
    "an idle sleep cancelled past its home's backup (the lever's hold-work), its let-go before its disk's read failing (the lever's fail-unhold): the message, held till then, is answered, that read never made under the hold, its save's last let-go letting go (#1801's)",
    "an idle sleep cancelled before its home's backup, its let-go past its home and the one before its disk's read both failing: the message, held till then, is answered, that read never made under the hold, its save's last let-go letting go (#1801's)",
];
/// The lever's `stall-unhold` in the cancel checks: how long a save's
/// let-go of its hold waits between its look and its command.
const UNHOLD_STALL: Duration = Duration::from_secs(10);

/// A message posted while an idle sleep's save is under way (FIN-474): its
/// wake cancels the sleep, the save goes on as an awake save, and the
/// message is answered on the container still there, with no start. The
/// save is held under way by the lever's `hold-saves` until the message is
/// in, so nothing races a timer. Nothing but always on holds it (the
/// lever's, turned off), so it sleeps on its own at once. Starts and ends
/// asleep. Answers how many replies of its agent it added.
fn cancel_checks(s: &mut Suite, api: &Api, c: &Crashing, say: &dyn Fn(u32, &str) -> Result<crate::api::Reply>) -> Result<usize> {
    let view = || api.signed(c.owner, "GET", &format!("/api/computers/{}", c.id), None).map(|r| r.body).unwrap_or(Value::Null);
    let replies = || agent_replies(&records(api, c.owner, c.chat, "chat"), c.identity);
    let on = lever_with(api, c.id, json!({ "op": "always-on", "on": true }))?;
    let up = s.eventually(c.wake, || view()["phase"] == "awake");
    let woke = view();
    let before = newest_save(api, c.id);
    let hold = lever_with(api, c.id, json!({ "op": "hold-saves", "on": true }))?;
    let off = lever_with(api, c.id, json!({ "op": "always-on", "on": false }))?;
    let mut saving = Value::Null;
    let held = s.eventually(Duration::from_secs(60), || {
        saving = saves_of(api, c.id);
        saving["phase"]["phase"] == "sleeping" && saving["saving"]["step"] == "save"
    });
    s.ok(
        CANCEL_CHECKS[0],
        on.status == 200 && up && hold.status == 200 && off.status == 200 && held && saving["phase"]["owner"] == false && saving["generation"] == woke["generation"],
        json!({ "woke": woke, "saves": saving }),
    );
    let answered_before = replies().len();
    let still = say(41, "still there?")?;
    let mut cancelled = Value::Null;
    let awake = s.eventually(Duration::from_secs(15), || {
        cancelled = saves_of(api, c.id);
        cancelled["phase"]["phase"] == "awake"
    });
    // its save holds the guest to its end: nothing claimed meanwhile
    std::thread::sleep(QUEUE_DRAIN);
    let waiting = saves_of(api, c.id);
    s.ok(
        CANCEL_CHECKS[1],
        awake
            && cancelled["generation"] == woke["generation"]
            && cancelled["running"] == true
            && waiting["phase"]["phase"] == "awake"
            && waiting["saving"]["step"] == "save"
            && waiting["saving"]["seq"] == saving["saving"]["seq"]
            && replies().len() == answered_before,
        json!({ "cancelled": cancelled, "waiting": waiting }),
    );
    let let_go = lever_with(api, c.id, json!({ "op": "hold-saves", "on": false }))?;
    let answered = s.eventually(c.wake, || replies().len() == answered_before + 1);
    let (after, kept, saves) = (view(), newest_save(api, c.id), saves_of(api, c.id));
    s.ok(
        CANCEL_CHECKS[2],
        let_go.status == 200
            && answered
            && replies().last().is_some_and(|r| r["body"]["text"].as_str().is_some_and(|t| t.contains("still there?")))
            && after["phase"] == "awake"
            && after["generation"] == woke["generation"]
            && after["restored"] == woke["restored"]
            && kept["generation"] == woke["generation"]
            && kept["id"] != before["id"]
            && kept["held"] == true
            && saves["unsavedSince"].is_null()
            && notice(&after, "unsaved").is_null(),
        json!({ "after": after, "kept": kept, "before": before }),
    );
    // its turn's end is saved once it settles: that save held under way,
    // its let-go held after its look, and its owner's sleep asked meanwhile
    // (#1357's review: a let-go landing after a newer hold's touch let the
    // guest claim during a save recorded as held)
    let gate = lever_with(api, c.id, json!({ "op": "hold-saves", "on": true }))?;
    let (due, settling) = drive_settle(s, api, c.id, still.body["record"]["at"].as_i64().unwrap_or(i64::MAX))?;
    let gated = due
        && s.eventually(SAVE_TAKEN, || {
            let v = saves_of(api, c.id);
            v["phase"]["phase"] == "awake" && v["saving"]["step"] == "save"
        });
    let stall = lever_with(api, c.id, json!({ "op": "stall-unhold", "ms": UNHOLD_STALL.as_millis() as u64 }))?;
    let opened = lever_with(api, c.id, json!({ "op": "hold-saves", "on": false }))?;
    let saved = s.eventually(Duration::from_secs(30), || saves_of(api, c.id)["saving"].is_null());
    // its let-go took the stall: past its look (no save under way), its
    // command not sent yet
    let stalling = s.eventually(Duration::from_secs(30), || saves_of(api, c.id)["stallUnhold"] == false);
    let stalled_at = std::time::Instant::now();
    let gate_again = lever_with(api, c.id, json!({ "op": "hold-saves", "on": true }))?;
    // its owner's sleep: its request is given up on here, as a page's would
    // be, and its save waits at the gate
    let _ = api.impatient(Duration::from_secs(3)).signed(c.owner, "POST", &format!("/api/computers/{}/sleep", c.id), Some(&json!({})));
    let mut sleeping = Value::Null;
    let held = s.eventually(UNHOLD_STALL + Duration::from_secs(40), || {
        sleeping = saves_of(api, c.id);
        sleeping["phase"]["phase"] == "sleeping" && sleeping["saving"]["step"] == "save" && sleeping["saving"]["held"] == true
    });
    // past the stalled let-go, wherever it landed: a message now
    if let Some(left) = (UNHOLD_STALL + QUEUE_DRAIN).checked_sub(stalled_at.elapsed()) {
        std::thread::sleep(left);
    }
    let before = replies().len();
    say(42, "are you held?")?;
    let quiet = !s.eventually(Duration::from_secs(10), || replies().len() > before);
    let let_go = lever_with(api, c.id, json!({ "op": "hold-saves", "on": false }))?;
    let answered = s.eventually(c.wake, || replies().len() > before);
    let after = view();
    s.ok(
        CANCEL_CHECKS[3],
        gate.status == 200
            && gated
            && stall.status == 200
            && opened.status == 200
            && saved
            && stalling
            && gate_again.status == 200
            && held
            && quiet
            && let_go.status == 200
            && answered
            && replies().last().is_some_and(|r| r["body"]["text"].as_str().is_some_and(|t| t.contains("are you held?")))
            && after["generation"].as_u64() > woke["generation"].as_u64(),
        json!({ "settling": settling, "sleeping": sleeping, "quiet": quiet, "after": after }),
    );
    // a sleep's save cancelled by a message, its claim's let-go failing,
    // never keeps that message behind its disk's read (#1801): cancelled
    // past its home (its claim let go only before the read) and before it
    // (let go past its home, and again before the read)
    failed_release_check(s, api, c, say, FailedRelease { check: CANCEL_CHECKS[4], gate: "hold-work", fails: 1, n: 43, text: "are you back now?" })?;
    failed_release_check(s, api, c, say, FailedRelease { check: CANCEL_CHECKS[5], gate: "hold-saves", fails: 2, n: 44, text: "and back again?" })?;
    // asleep, as the checks after it begin
    std::thread::sleep(QUEUE_DRAIN);
    let slept = api.signed(c.owner, "POST", &format!("/api/computers/{}/sleep", c.id), Some(&json!({})))?;
    anyhow::ensure!(slept.body["phase"] == "asleep", "asleep after the cancel checks: {slept}");
    Ok(4)
}

/// One of the failed-release cancel checks (#1801's): where its sleep's
/// save is held (`gate`: `hold-work` past its home, `hold-saves` before
/// it), and how many of its let-gos fail (`fail-unhold`), and its message.
struct FailedRelease<'a> {
    check: &'a str,
    gate: &'a str,
    fails: u32,
    n: u32,
    text: &'a str,
}

/// Asleep, then awake on always-on and asleep on its own, its sleep's save
/// held at `gate`; a message cancels the sleep, its let-gos set to fail.
/// The message is held until the gate opens, then answered, its disk not
/// read since the gate (its sizes' time unchanged: the read after the save
/// is made only once its claim is let go) and its save's last let-go done.
/// Ends awake.
fn failed_release_check(s: &mut Suite, api: &Api, c: &Crashing, say: &dyn Fn(u32, &str) -> Result<crate::api::Reply>, f: FailedRelease) -> Result<()> {
    let view = || api.signed(c.owner, "GET", &format!("/api/computers/{}", c.id), None).map(|r| r.body).unwrap_or(Value::Null);
    let replies = || agent_replies(&records(api, c.owner, c.chat, "chat"), c.identity);
    // when its disk was last read after a save (none: never), as its owner's view says
    let read_at = || api.signed(c.owner, "GET", &format!("/api/computers/{}", c.id), None).ok().filter(|r| r.status == 200).map(|r| r.body["sizes"]["at"].clone());
    std::thread::sleep(QUEUE_DRAIN);
    let slept = api.signed(c.owner, "POST", &format!("/api/computers/{}/sleep", c.id), Some(&json!({})))?;
    anyhow::ensure!(slept.body["phase"] == "asleep", "asleep before a failed release's check: {slept}");
    let on = lever_with(api, c.id, json!({ "op": "always-on", "on": true }))?;
    let up = s.eventually(c.wake, || view()["phase"] == "awake");
    let gated = lever_with(api, c.id, json!({ "op": f.gate, "on": true }))?;
    let off = lever_with(api, c.id, json!({ "op": "always-on", "on": false }))?;
    // its sleep's save under way, its guest held, at the gate
    let mut at_gate = Value::Null;
    let held = s.eventually(Duration::from_secs(60), || {
        at_gate = saves_of(api, c.id);
        at_gate["phase"]["phase"] == "sleeping" && at_gate["saving"]["step"] == "save" && at_gate["saving"]["held"] == true && (f.gate != "hold-work" || at_gate["holdWork"] == "waiting")
    });
    let read_before = read_at();
    let fail = lever_with(api, c.id, json!({ "op": "fail-unhold", "times": f.fails }))?;
    let before = replies().len();
    say(f.n, f.text)?;
    let cancelled = s.eventually(Duration::from_secs(15), || saves_of(api, c.id)["phase"]["phase"] == "awake");
    // its save holds its guest to the gate: the message not taken yet
    std::thread::sleep(QUEUE_DRAIN);
    let waiting = replies().len() == before;
    let opened = lever_with(api, c.id, json!({ "op": f.gate, "on": false }))?;
    let answered = s.eventually(c.wake, || replies().len() > before);
    // read at once: its turn's own save comes `SAVE_SETTLE_MS` after it
    let read_after = read_at();
    let mut after = Value::Null;
    let cleared = s.eventually(Duration::from_secs(30), || {
        after = saves_of(api, c.id);
        after["saving"].is_null()
    });
    s.ok(
        f.check,
        on.status == 200
            && up
            && gated.status == 200
            && off.status == 200
            && held
            && fail.status == 200
            && cancelled
            && waiting
            && opened.status == 200
            && answered
            && replies().last().is_some_and(|r| r["body"]["text"].as_str().is_some_and(|t| t.contains(f.text)))
            && read_before.is_some()
            && read_after == read_before
            && after["failUnhold"] == 0
            && cleared,
        json!({ "atGate": at_gate, "after": after, "waiting": waiting, "readBefore": read_before, "readAfter": read_after }),
    );
    Ok(())
}

/// The crash checks, each skipped off the stub and the fakes. The ones
/// marked P1 pass once the bridge claims each turn on `work` before it runs
/// it (docs/computers.md, Durability, P1): until then a crash's restore
/// runs every turn since the save again.
const CRASH_CHECKS: [&str; 12] = [
    "asleep, it is no computer to kill, and the lever refuses what it does not have",
    "after its owner's sleep and wake, its wake says what it restored: that sleep's save, no rollback",
    "the lever answers its saves: the newest, the one its last start restored",
    "a think turn and a key's fetch turn run once each, before the crash",
    "awake, their end is saved: a save newer than the sleep's",
    "the lever's kill (SIGKILL to the guest's PID 1) between its turns, all it did saved, is a sleep: it stays asleep, nothing told and no rollback counted",
    "the next message wakes it from its last save, and nothing that started runs again (P1)",
    "its wake says what it restored: the save after its last turn, after a sleep, no rollback",
    "a turn cut by a crash (the kill as it runs) comes back at once and counts a rollback; the turn ends once, as an error, and its model was called once (P1)",
    "the cut turn is continued once, by the computer, told what the crash cut, from the journal; the messages after it are answered, told nothing (P5, phase 4)",
    "while its owner lets Finite diagnose it, its model call's log line says what it did: its agent fragment, the call's path, status and time; before, no line said it; turned off, its view says so, and its next model call on the same start is in no such line (FIN-1108)",
    "turned off, no line says what its model calls did, across its starts since (FIN-1108)",
];

/// The log lines of computer `id`'s model calls (`"egress": "model"`) that
/// say what it did (its path): `crate::diagnose`'s, written only while its
/// owner lets Finite diagnose it (FIN-1108). A failed call's line, its
/// health, names it always, and says no path.
fn model_lines(s: &Suite, id: &str) -> Vec<Value> {
    let lines = super::vault::logs(s);
    let parsed = lines.lines().filter_map(|l| l.find('{').map(|at| &l[at..])).filter_map(|l| serde_json::Deserializer::from_str(l).into_iter::<Value>().next().and_then(Result::ok));
    parsed.filter(|v| v["egress"] == "model" && v["computer"] == id && v.get("path").is_some()).collect()
}

/// Who the crash checks act as, and on what.
struct Crashing<'a> {
    owner: &'a crate::Keys,
    owner_id: &'a str,
    id: &'a str,
    chat: &'a str,
    agent: &'a str,
    identity: &'a str,
    wake: Duration,
}

/// A crash, by the lever's kill, of a computer the stub runs, with the
/// fakes counting runs (docs/computers.md, Durability): the
/// owner's sleep (the save), a wake, a model turn and a key turn, the kill,
/// one more message; then a turn cut by a second kill. Starts and ends
/// awake. Answers how many replies of its agent it added.
fn crash_checks(s: &mut Suite, api: &Api, c: &Crashing, say: &dyn Fn(u32, &str) -> Result<crate::api::Reply>) -> Result<usize> {
    let view = || api.signed(c.owner, "GET", &format!("/api/computers/{}", c.id), None).map(|r| r.body).unwrap_or(Value::Null);
    let replied = |seq: i64| {
        let turn = turn_of(c.agent, c.chat, "chat", seq);
        agent_replies(&records(api, c.owner, c.chat, "chat"), c.identity).into_iter().find(|r| r["body"]["turn"] == turn.as_str())
    };
    let seq_of = |r: &crate::api::Reply| r.body["record"]["seq"].as_i64().unwrap_or(0);
    // the save: its owner's sleep
    std::thread::sleep(QUEUE_DRAIN);
    let r = api.signed(c.owner, "POST", &format!("/api/computers/{}/sleep", c.id), Some(&json!({})))?;
    let (asleep, unknown, nobody) = (lever(api, c.id, "kill")?, lever(api, c.id, "explode")?, lever(api, "computer:000000000000000000000000", "saves")?);
    s.ok(
        CRASH_CHECKS[0],
        r.body["phase"] == "asleep" && asleep.status == 400 && unknown.status == 400 && nobody.status == 404,
        format!("{asleep} / {unknown} / {nobody}"),
    );
    let r = api.signed(c.owner, "POST", &format!("/api/computers/{}/wake", c.id), Some(&json!({})))?;
    let restored = r.body["restored"].clone();
    let rollbacks = r.body["rollbacks"].as_u64().unwrap_or(u64::MAX);
    s.ok(
        CRASH_CHECKS[1],
        r.body["phase"] == "awake" && restored["from"] == "backup" && restored["after"] == "sleep" && restored["rollback"] == false && restored["ageMs"].as_i64().is_some_and(|a| a >= 0),
        &r,
    );
    let saves = lever(api, c.id, "saves")?;
    let slept = saves.body["saves"][0]["id"].as_str().unwrap_or("").to_string();
    s.ok(
        CRASH_CHECKS[2],
        saves.status == 200 && !slept.is_empty() && restored["save"] == slept.as_str() && saves.body["restored"] == restored && saves.body["generation"] == restored["generation"],
        &saves,
    );
    // its owner lets Finite diagnose it (FIN-1108): a model call is in a
    // line naming it, and turned off, the next on the same start in none
    let unnamed = model_lines(s, c.id);
    let diagnose = |on: bool| api.signed(c.owner, "PUT", &format!("/api/computers/{}/diagnose", c.id), Some(&json!({ "on": on })));
    let generation_of = || view()["generation"].as_u64();
    let (start, ran_before, on) = (generation_of(), runs(s, api, c.owner, c.owner_id, c.id), diagnose(true)?);
    let diagnosed = say(56, "think while diagnosed")?;
    let thought = |r: &crate::api::Reply| replied(seq_of(r)).is_some_and(|x| x["body"]["text"].as_str().is_some_and(|t| t.starts_with("thought: ")));
    let named = s.eventually(c.wake, || thought(&diagnosed)) && s.eventually(Duration::from_secs(10), || !model_lines(s, c.id).is_empty());
    let off = diagnose(false)?;
    let called = s.ai.chats().len();
    let undiagnosed = say(57, "think again, no longer diagnosed")?;
    let answered = s.eventually(c.wake, || thought(&undiagnosed)) && s.ai.chats().len() > called;
    // its line, had it one, is written as its answer begins, before its reply
    let lines = model_lines(s, c.id);
    // both calls' meter rows landed before the runs below are counted
    let metered = s.eventually(Duration::from_secs(20), || {
        let r = runs(s, api, c.owner, c.owner_id, c.id);
        r.model_calls == ran_before.model_calls + 2 && r.model_rows == ran_before.model_rows + 2
    });
    s.ok(
        CRASH_CHECKS[10],
        unnamed.is_empty()
            && on.status == 200
            && on.body["diagnoseUntil"].as_i64().is_some_and(|u| u > crate::api::now_ms())
            && named
            && matches!(lines.as_slice(), [l] if l["agent"] == c.agent && l["status"] == 200 && l["ms"].is_i64() && l["path"] == "/v1/chat/completions")
            && off.status == 200
            && off.body["diagnoseUntil"].is_null()
            && answered
            && metered
            && start.is_some()
            && generation_of() == start,
        json!({ "before": unnamed, "on": on.body["diagnoseUntil"], "lines": lines, "off": off.body["diagnoseUntil"], "start": start }),
    );
    // a model turn and a key turn, each run once
    let before = runs(s, api, c.owner, c.owner_id, c.id);
    let think = say(50, "think before the crash")?;
    let fetch = say(51, "fetch https://api.perplexity.ai/search with $PERPLEXITY_API_KEY")?;
    let answered = s.eventually(c.wake, || replied(seq_of(&think)).is_some() && replied(seq_of(&fetch)).is_some());
    let once = Runs { model_calls: before.model_calls + 1, model_rows: before.model_rows + 1, key_rows: before.key_rows + 1, uses: before.uses + 1 };
    // the key's meter and use land just after the provider answered
    let settled = s.eventually(Duration::from_secs(20), || runs(s, api, c.owner, c.owner_id, c.id) == once);
    let ran = runs(s, api, c.owner, c.owner_id, c.id);
    s.ok(CRASH_CHECKS[3], answered && settled, format!("{before:?} -> {ran:?}; {:?}", replied(seq_of(&fetch)).map(|r| r["body"]["text"].clone())));
    // its work's end is saved, awake: the save a crash now wakes from
    let last_at = [&think, &fetch].iter().filter_map(|r| replied(seq_of(r)).and_then(|x| x["at"].as_i64())).max().unwrap_or(i64::MAX);
    let said_at = [&think, &fetch].iter().filter_map(|r| r.body["record"]["at"].as_i64()).max().unwrap_or(i64::MAX);
    let (due, settling) = drive_settle(s, api, c.id, said_at)?;
    let saved = due && s.eventually(SAVE_TAKEN, || newest_saved_at(api, c.id).is_some_and(|at| at > last_at));
    let save = newest_save(api, c.id)["id"].as_str().unwrap_or("").to_string();
    s.ok(CRASH_CHECKS[4], saved && !save.is_empty() && save != slept, format!("the sleep's save {slept}, its turns' {save}; settling {settling}"));
    // the kill between its turns, all it did saved: a sleep (docs/computers.md,
    // "A stop nothing asked for, while idle, is a sleep"). A crash would
    // say starting at once, its turns' hold still running
    let generation = restored["generation"].as_u64().unwrap_or(0);
    let killed = lever(api, c.id, "kill")?;
    let mut slept = Value::Null;
    let asleep = killed.status == 200
        && s.eventually(c.wake, || {
            slept = view();
            slept["phase"] != "awake"
        })
        && slept["phase"] == "asleep";
    s.ok(
        CRASH_CHECKS[5],
        asleep && killed.body["killed"] == generation && slept["restored"]["generation"] == restored["generation"] && slept["rollbacks"].as_u64() == Some(rollbacks) && notice(&slept, "went_back").is_null(),
        format!("{killed} / {slept}"),
    );
    // one more message wakes it: turns of a chat run in order, so by its end
    // every turn its start made it read again was run again or fenced
    let after = say(52, "after the crash")?;
    let answered = s.eventually(c.wake, || replied(seq_of(&after)).is_some());
    let again = runs(s, api, c.owner, c.owner_id, c.id);
    s.ok(CRASH_CHECKS[6], answered && again == ran, format!("before the crash {ran:?}, after it {again:?}"));
    let v = view();
    let woke = &v["restored"];
    s.ok(
        CRASH_CHECKS[7],
        woke["generation"].as_u64().is_some_and(|g| g > generation) && woke["from"] == "backup" && woke["save"] == save.as_str() && woke["after"] == "sleep" && woke["rollback"] == false && v["rollbacks"].as_u64() == Some(rollbacks),
        &v,
    );
    let back = |after: u64| {
        let v = view();
        v["phase"] == "awake" && v["restored"]["generation"].as_u64().is_some_and(|g| g > after)
    };
    // a turn cut by a crash: its model call is held, and the guest killed under it
    let generation = v["restored"]["generation"].as_u64().unwrap_or(0);
    let called = s.ai.chats().len();
    s.ai.delay_next(&[12_000]);
    let cut = say(53, "think slowly, cut by a crash")?;
    let cut_turn = turn_of(c.agent, c.chat, "chat", seq_of(&cut));
    let in_flight = s.eventually(c.wake, || s.ai.chats().len() > called);
    let killed = lever(api, c.id, "kill")?;
    let came_back = in_flight && killed.status == 200 && s.eventually(c.wake, || back(generation));
    let crashed = view();
    let rolled_back = crashed["restored"]["after"] == "exit" && crashed["restored"]["rollback"] == true && crashed["rollbacks"].as_u64() == rollbacks.checked_add(1);
    let ends = || work_of(&records(api, c.owner, c.chat, "work"), &cut_turn).into_iter().filter(|r| r["body"]["kind"] == "turn.end").collect::<Vec<_>>();
    let ended = came_back && s.eventually(c.wake, || !ends().is_empty());
    let next = say(54, "and after the cut")?;
    let answered = s.eventually(c.wake, || replied(seq_of(&next)).is_some());
    let ends = ends();
    s.ok(
        CRASH_CHECKS[8],
        rolled_back && ended && ends.len() == 1 && ends[0]["body"]["outcome"] == "error" && replied(seq_of(&cut)).is_none() && s.ai.chats().len() == called + 1,
        format!("{} model calls since; {}; {}", s.ai.chats().len() - called, json!(work_of(&records(api, c.owner, c.chat, "work"), &cut_turn)), crashed["restored"]),
    );
    // the cut turn is continued in its place, before the next message: said
    // by the computer and told once what the crash cut (P5; the stub echoes
    // the bridge's note after its reply, built from the chat's journal)
    let text_of = |r: &crate::api::Reply| replied(seq_of(r)).and_then(|r| r["body"]["text"].as_str().map(str::to_string)).unwrap_or_default();
    let once_more = say(55, "and once more")?;
    let answered_again = s.eventually(c.wake, || replied(seq_of(&once_more)).is_some());
    let continuation = continuation_of(&cut_turn);
    let continued: Vec<String> = agent_replies(&records(api, c.owner, c.chat, "chat"), c.identity).iter().filter(|r| r["body"]["turn"] == continuation.as_str()).filter_map(|r| r["body"]["text"].as_str().map(str::to_string)).collect();
    let (told, then) = (text_of(&next), text_of(&once_more));
    let told_once = matches!(continued.as_slice(), [t] if t.starts_with("echo: [your computer] I restarted while you were working") && t.contains("(told: Your previous turn in this chat was cut short") && t.contains("It was answering: “think slowly, cut by a crash”"))
        && answered_again
        && !told.contains("(told:")
        && !then.contains("(told:");
    s.ok(CRASH_CHECKS[9], answered && told_once, json!([continued, told, then]));
    // its model calls since it was turned off (the cut turn's, the ones after
    // it, on starts since) are in no line naming it: the one while on alone
    let since = model_lines(s, c.id);
    s.ok(CRASH_CHECKS[11], since.len() == 1 && s.ai.chats().len() > called, json!(since));
    // its replies: the think, the fetch, after the crash, after the cut, the
    // one after (and the cut turn's, where a crash's restore ran it again),
    // and the cut turn's continuation's
    let added = [&diagnosed, &undiagnosed, &think, &fetch, &after, &cut, &next, &once_more].iter().filter(|r| replied(seq_of(r)).is_some()).count() + continued.len();
    Ok(added)
}

/// The keepalive across a deploy (#557), each skipped off a local node,
/// the stub, and the fakes.
const KEEPALIVE_CHECKS: [&str; 2] = [
    "a keepalive open across a reload of the cell (a deploy: every socket disconnected, its guest's close reaching no release) is counted open, none held; at its next event the computer counts only those held",
    "the turn answers, and nothing is counted open after it: none held, none counted",
];

/// A turn's keepalive across a reload of the node's Worker, which restarts
/// every Durable Object and disconnects every socket as a deploy does: on
/// the preview its guest's close after one never reached the computer,
/// which counted it open for 14 hours, never slept, and was metered
/// (#557); the reload shows the same, counted open, none held. The turn's
/// model call is held, so it runs across the reload. Its guest opening its
/// keepalive again is the bridge's own test (`a_keepalive_a_deploy_cut_is_
/// opened_again`): after a local reload, workerd destroys every keepalive
/// the computer's egress upgrades at once (`other end of WebSocketPipe was
/// destroyed`), which a deploy on Cloudflare does not (the preview's
/// computer opened its next keepalive after each, and was held by it). The
/// replies it adds.
fn keepalive_across_a_reload(s: &mut Suite, api: &Api, owner: &crate::Keys, id: &str, say: &dyn Fn(u32, &str) -> Result<crate::api::Reply>, replied: &dyn Fn(i64) -> bool) -> Result<usize> {
    let counts = || lever(api, id, "saves").map(|r| (r.body["keepalives"].as_u64().unwrap_or(u64::MAX), r.body["keepalivesHeld"].as_u64().unwrap_or(u64::MAX))).unwrap_or((u64::MAX, u64::MAX));
    let called = s.ai.chats().len();
    s.ai.delay_next(&[15_000]);
    let r = say(95, "think slowly across a reload")?;
    let seq = r.body["record"]["seq"].as_i64().unwrap_or(0);
    let in_flight = s.eventually(WAKE, || s.ai.chats().len() > called && counts() == (1, 1));
    s.reload()?;
    let reloaded = counts();
    // its owner's wake of it awake: an event, after which it counts only what is held
    let woke = api.signed(owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})))?;
    let after = counts();
    s.ok(KEEPALIVE_CHECKS[0], in_flight && reloaded.0 > reloaded.1 && woke.body["phase"] == "awake" && after.0 == after.1, json!({ "reloaded": reloaded, "woke": woke.body["phase"], "after": after }));
    let answered = s.eventually(WAKE, || replied(seq));
    let closed = s.eventually(Duration::from_secs(10), || counts() == (0, 0));
    s.ok(KEEPALIVE_CHECKS[1], answered && closed, json!({ "answered": answered, "counts": counts() }));
    Ok(1)
}

/// The recovery checks (docs/computers.md, "What its owner is told"), each
/// skipped off the stub and the fakes (the lever fails saves, and the
/// node's bound is short: `crate::UNSAVED_MAX_MS`).
const RECOVERY_CHECKS: [&str; 13] = [
    "a sleep whose save fails tells its owner at once: since when its work is in no save, the save a stop goes back to, and when the bound stops it",
    "no one else restarts it",
    "its owner's restart, its save failing too: it answers starting, and comes up again from its last save",
    "the same restart asked again (the same start named) restarts nothing more",
    "its owner is told what the restart went back to: which save, and when it was taken",
    "seen, it is told no more; seen again, the same; a notice never told is refused",
    "when no save works for the bound, it is put to sleep unsaved at the time it said, and told it will go back",
    "its next wake goes back to that save, told once, the same notice; and its agent answers",
    "and its agent is told the chat, once, from the records: the turn the stop lost among it, both sides",
    "asleep, its owner's restart starts it, fresh from its save",
    "the time it was kept for failed saves is free (Paul, 2026-10-08): nothing is charged from the start of a sleep's try whose save failed to its bound, or to the restart that ended it; the time before and after is",
    "a restart whose save fails, with nothing done since the save it came up from: it goes back to that save and tells its owner nothing, since nothing was lost (Paul, 2026-10-23); a notice of it is refused",
    "its owner told late (the lever's slow-tell), the restart still answers starting, its view as its start was owed, though the alarm made that start while it waited; then awake",
];

/// What its owner is told, and the way back to working (
/// docs/computers.md, "What its owner is told"): a sleep
/// whose save fails tells them at once, a restart (asked twice) goes back to
/// the last save and says so until seen, the bound puts it to sleep unsaved
/// when it said, and the wake after is told once. Starts and ends awake.
/// Answers how many replies of its agent it added.
fn recovery_checks(s: &mut Suite, api: &Api, c: &Crashing, stranger: &crate::Keys, say: &dyn Fn(u32, &str) -> Result<crate::api::Reply>) -> Result<usize> {
    let path = |rest: &str| format!("/api/computers/{}{rest}", c.id);
    let view = || api.signed(c.owner, "GET", &path(""), None).map(|r| r.body).unwrap_or(Value::Null);
    let replied = |seq: i64| {
        let turn = turn_of(c.agent, c.chat, "chat", seq);
        agent_replies(&records(api, c.owner, c.chat, "chat"), c.identity).into_iter().find(|r| r["body"]["turn"] == turn.as_str())
    };
    let bound = crate::UNSAVED_MAX_MS as i64;
    // its owner's sleep, its save failing, once the guest's last turn has
    // let go of its keepalive: a keepalive that closes after the sleep
    // holds it as a record does (its work ended), and its stop with it
    let failing_sleep = |s: &Suite| -> Result<crate::api::Reply> {
        s.eventually(Duration::from_secs(15), || lever(api, c.id, "saves").is_ok_and(|r| r.body["keepalives"] == 0));
        std::thread::sleep(Duration::from_secs(1));
        api.signed(c.owner, "POST", &path("/sleep"), Some(&json!({})))
    };
    // a sleep whose save fails: told at once, the bound's stop with it
    std::thread::sleep(QUEUE_DRAIN);
    let before = view();
    let g = before["generation"].as_u64().unwrap_or(0);
    let newest = newest_save(api, c.id);
    // its work is in no save since this life's newest save, or its start
    let since = if newest["generation"] == g { newest["atMs"].clone() } else { before["restored"]["at"].clone() };
    // its times are its clock's (moved on by the checks before): read there
    let now = || clock_of(api, c.id).ok().and_then(|v| v["now"].as_i64()).unwrap_or(i64::MAX);
    let failing = lever_with(api, c.id, json!({ "op": "fail-saves", "times": 100 }))?;
    let t0 = now();
    let r = failing_sleep(s)?;
    let t1 = now();
    // its bound counts from the failure, and its free window opens as the
    // try that failed began (the lever says when each was)
    let unsaved_since = || lever(api, c.id, "saves").ok().and_then(|r| r.body["unsavedSince"].as_i64());
    let free_since = || lever(api, c.id, "saves").ok().and_then(|r| r.body["freeSince"].as_i64());
    let first_free = free_since().filter(|free| (t0..=t1).contains(free) && unsaved_since().is_some_and(|since| *free <= since));
    let unsaved = notice(&r.body, "unsaved");
    let stops = unsaved["stopsAt"].as_i64().unwrap_or(0);
    s.ok(
        RECOVERY_CHECKS[0],
        failing.status == 200
            && r.body["phase"] == "awake"
            && unsaved["since"] == since
            && unsaved["save"] == newest["number"]
            && unsaved["why"].as_str().is_some_and(|w| w.contains("the test lever failed it"))
            && (t0 + bound..=t1 + bound).contains(&stops),
        format!("since {since}, save {}; {r}", newest["number"]),
    );
    let r = api.signed(stranger, "POST", &path("/restart"), Some(&json!({ "generation": g })))?;
    s.ok(RECOVERY_CHECKS[1], r.status == 404, &r);
    // its owner restarts it: the restart's own save fails, so it goes back,
    // and its last turn (the crash checks' last, ended seconds before its
    // sleep, well within the 30 s before its end is saved) is in no save:
    // told
    let restart = || api.signed(c.owner, "POST", &path("/restart"), Some(&json!({ "generation": g })));
    let restarted_at = now();
    let (r, v, up) = restart_followed(s, api, c.owner, c.id, g, c.wake)?;
    let restored = v["restored"].clone();
    s.ok(
        RECOVERY_CHECKS[2],
        r.status == 200 && r.body["phase"] == "starting" && up && v["phase"] == "awake" && v["generation"].as_u64() == Some(g + 1) && restored["rollback"] == true && restored["from"] == "backup" && restored["save"] == newest["id"],
        json!({ "restart": r.body, "view": v }),
    );
    let again = restart()?;
    s.ok(RECOVERY_CHECKS[3], again.status == 200 && again.body["generation"].as_u64() == Some(g + 1) && again.body["restored"] == restored, &again);
    let went_back = notice(&again.body, "went_back");
    s.ok(
        RECOVERY_CHECKS[4],
        went_back["life"].as_u64() == Some(g)
            && went_back["cause"] == "restart"
            && went_back["pending"] == false
            && went_back["save"] == newest["number"]
            && went_back["savedAt"] == newest["atMs"]
            && went_back["at"] == restored["at"]
            && notice(&again.body, "unsaved").is_null(),
        &again,
    );
    let seen = |life: u64| api.signed(c.owner, "POST", &path("/notices/seen"), Some(&json!({ "life": life })));
    let (once, twice, never) = (seen(g)?, seen(g)?, seen(g + 100)?);
    s.ok(
        RECOVERY_CHECKS[5],
        once.status == 200 && notice(&once.body, "went_back").is_null() && twice.status == 200 && twice.body["notices"] == once.body["notices"] && never.status == 400 && notice(&view(), "went_back").is_null(),
        format!("{once} / {twice} / {never}"),
    );
    // a turn of this life: its end's save fails (the lever), so the stop
    // below loses it, and its agent's runtime will not remember it
    let zebra = say(91, "remember the zebra")?;
    let zebra_seq = zebra.body["record"]["seq"].as_i64().unwrap_or(0);
    let zebra_ran = s.eventually(c.wake, || replied(zebra_seq).is_some());
    // the bound runs out: no save works, and nothing uses it. Its clock
    // moves on to the time it said: till then awake, its alarm set for it
    let t2 = now();
    let r = failing_sleep(s)?;
    let second_failed = unsaved_since();
    let second_free = free_since().filter(|free| *free >= t2 && second_failed.is_some_and(|since| *free <= since));
    let stops = notice(&r.body, "unsaved")["stopsAt"].as_i64().unwrap_or(i64::MAX);
    // each alarm before it in turn (a failed save's retry, a meter's): its
    // clock moved on to it, it is still awake once that alarm ran
    let mut before_bound = saves_of(api, c.id);
    let mut looked = vec![];
    let awake_till_then = loop {
        let (now, alarm) = (before_bound["now"].as_i64().unwrap_or(i64::MAX), before_bound["alarm"].as_i64().unwrap_or(i64::MAX));
        if before_bound["phase"]["phase"] != "awake" || now >= stops || looked.len() >= 8 {
            break false;
        }
        if alarm >= stops {
            break alarm == stops;
        }
        looked.push(alarm);
        if alarm > now {
            clock_on(api, c.id, alarm - now)?;
        }
        // that alarm ran: its next is later, or it changed
        s.eventually(Duration::from_secs(30), || {
            before_bound = saves_of(api, c.id);
            before_bound["alarm"].as_i64().is_none_or(|next| next > alarm) || before_bound["phase"]["phase"] != "awake"
        });
    };
    let then = before_bound["now"].as_i64().unwrap_or(i64::MAX);
    let moved = match awake_till_then {
        true => clock_on(api, c.id, stops - then)?,
        false => Value::Null,
    };
    // its stop's own steps (the signal, the exit, the destroy) at most
    let slept = awake_till_then && s.eventually(Duration::from_secs(60), || view()["phase"] == "asleep");
    let asleep_at = now();
    let v = view();
    let pending = notice(&v, "went_back");
    s.ok(
        RECOVERY_CHECKS[6],
        r.body["phase"] == "awake"
            && awake_till_then
            && slept
            && asleep_at >= stops - 1_000
            && v["why"].as_str().is_some_and(|w| w.contains("slept unsaved"))
            && pending["life"].as_u64() == Some(g + 1)
            && pending["cause"] == "unsaved"
            && pending["pending"] == true
            && pending["save"] == newest["number"]
            // the stop the alarm at that time began, its own steps (a signal,
            // an exit, a destroy) its only time past it: never put off to a
            // later alarm
            && pending["endedAt"].as_i64().is_some_and(|at| at >= stops - 1_000 && at <= stops + STOP_ENDS_WITHIN),
        format!("stops at {stops}, its alarms before it {looked:?}, its clock at {then}, moved {moved}, asleep by {asleep_at}; {before_bound} / {v}"),
    );
    // its awake time, as its owner's ledger has it (each interval's
    // reference ends with where it starts): none in either free window
    let awake = || -> Vec<(i64, i64)> {
        entries(api, c.owner_id, &format!("awake:{}:", c.id))
            .iter()
            .filter_map(|e| {
                let from = e["ref"].as_str()?.rsplit(':').next()?.parse::<i64>().ok()?;
                Some((from, from + e["entry"]["row"]["usage"]["ms"].as_i64()?))
            })
            .collect()
    };
    let windows: Vec<(i64, i64)> = [first_free.map(|f| (f, restarted_at)), second_free.zip(second_failed).map(|(f, failed)| (f, failed + bound))].into_iter().flatten().collect();
    // the stop's seconds past the bound reach the ledger as it goes to sleep
    let after = |rows: &[(i64, i64)]| second_failed.is_some_and(|f| rows.iter().any(|(from, _)| *from >= f + bound));
    s.eventually(Duration::from_secs(15), || after(&awake()));
    let rows = awake();
    let overlapping: Vec<&(i64, i64)> = rows.iter().filter(|(from, to)| windows.iter().any(|(a, b)| from < b && to > a)).collect();
    s.ok(
        RECOVERY_CHECKS[10],
        windows.len() == 2 && overlapping.is_empty() && second_free.is_some_and(|f| rows.iter().any(|(_, to)| *to <= f)) && after(&rows),
        json!({ "windows": windows, "overlapping": overlapping, "rows": rows }),
    );
    // saves work again; its next wake goes back to that save, told once
    lever_with(api, c.id, json!({ "op": "fail-saves", "times": 0 }))?;
    let r = api.signed(c.owner, "POST", &path("/wake"), Some(&json!({})))?;
    let told = notice(&r.body, "went_back");
    let said = say(90, "after going back")?;
    let seq = said.body["record"]["seq"].as_i64().unwrap_or(0);
    let answered = s.eventually(c.wake, || replied(seq).is_some());
    let after_back = replied(seq).and_then(|r| r["body"]["text"].as_str().map(str::to_string)).unwrap_or_default();
    let seen_now = seen(g + 1)?;
    s.ok(
        RECOVERY_CHECKS[7],
        r.body["restored"]["rollback"] == true
            && r.body["restored"]["save"] == newest["id"]
            && told["life"].as_u64() == Some(g + 1)
            && told["pending"] == false
            && told["cause"] == "unsaved"
            && answered
            && seen_now.status == 200
            && notice(&seen_now.body, "went_back").is_null(),
        format!("{r} / {seen_now}"),
    );
    // the stub echoes what its turn was told: the zebra turn, which the life
    // the stop ended ran, is in no memory of this one's; once
    let once = say(92, "once more after going back")?;
    let once_seq = once.body["record"]["seq"].as_i64().unwrap_or(0);
    let answered_once = s.eventually(c.wake, || replied(once_seq).is_some());
    let then = replied(once_seq).and_then(|r| r["body"]["text"].as_str().map(str::to_string)).unwrap_or_default();
    s.ok(
        RECOVERY_CHECKS[8],
        zebra_ran && after_back.contains("(told: Your memory of this chat is behind") && after_back.contains("\nYour owner: remember the zebra\nYou: echo: ") && answered_once && !then.contains("(told:"),
        json!([after_back, then]),
    );
    // asleep, a restart is a start
    std::thread::sleep(QUEUE_DRAIN);
    let r = api.signed(c.owner, "POST", &path("/sleep"), Some(&json!({})))?;
    let asleep = r.body["generation"].as_u64().unwrap_or(0);
    let (pressed, woke, up) = restart_followed(s, api, c.owner, c.id, asleep, c.wake)?;
    s.ok(
        RECOVERY_CHECKS[9],
        r.body["phase"] == "asleep"
            && pressed.status == 200
            && pressed.body["phase"] == "starting"
            && pressed.body["generation"].as_u64() == Some(asleep)
            && up
            && woke["phase"] == "awake"
            && woke["generation"].as_u64() == Some(asleep + 1)
            && woke["restored"]["from"] == "backup"
            && woke["restored"]["rollback"] == false
            && woke["notices"].as_array().is_none_or(|l| l.is_empty()),
        format!("{r} / {pressed} / {woke}"),
    );
    // its owner's notification slow (the lever): the alarm makes the start
    // the restart owed, and the stub's comes up, while the restart's request
    // waits; its answer is still the view as that start was owed (Codex on
    // #1053: it was the view at the request's end, awake)
    std::thread::sleep(QUEUE_DRAIN);
    let r = api.signed(c.owner, "POST", &path("/sleep"), Some(&json!({})))?;
    let asleep = r.body["generation"].as_u64().unwrap_or(0);
    let slow = Duration::from_secs(20);
    let slowed = lever_with(api, c.id, json!({ "op": "slow-tell", "ms": slow.as_millis() as u64 }))?;
    // its tell's 20 s pass on its clock, moved on through them once the
    // alarm made the start while the restart's request still waits
    let (pressed, made, waited, told) = std::thread::scope(|scope| {
        let pressing = scope.spawn(|| api.patient(slow + Duration::from_secs(60)).signed(c.owner, "POST", &path("/restart"), Some(&json!({ "generation": asleep }))));
        // the start made, and the request's tell waiting (the lever taken
        // as its wait begins)
        let made = s.eventually(c.wake, || view()["generation"].as_u64() == Some(asleep + 1) && saves_of(api, c.id)["slowTell"] == false);
        let waited = !pressing.is_finished();
        let told = clock_on(api, c.id, slow.as_millis() as i64).is_ok();
        (pressing.join().expect("the restart's request"), made, waited, told)
    });
    let pressed = pressed?;
    let then = view();
    let up = s.eventually(c.wake, || view()["phase"] == "awake" && view()["generation"].as_u64() == Some(asleep + 1));
    s.ok(
        RECOVERY_CHECKS[12],
        r.body["phase"] == "asleep"
            && slowed.status == 200
            && pressed.status == 200
            && pressed.body["phase"] == "starting"
            && pressed.body["generation"].as_u64() == Some(asleep)
            && made
            && waited
            && told
            && then["generation"].as_u64() == Some(asleep + 1)
            && up,
        format!("the start made while it waited: {made}, its answer after: {waited}; {pressed} / then {then}"),
    );
    // a life on which nothing is done: its owner's sleep saves it once its
    // guest settled (a start after a rollback first ends what its save left
    // open, holding its keepalive a moment: work, until a save keeps it),
    // and its wake comes up from that save; its restart's save fails, so it
    // goes back to that save, and lost nothing
    std::thread::sleep(QUEUE_DRAIN);
    s.eventually(Duration::from_secs(15), || lever(api, c.id, "saves").is_ok_and(|r| r.body["keepalives"] == 0));
    let slept = api.signed(c.owner, "POST", &path("/sleep"), Some(&json!({})))?;
    let kept = newest_save(api, c.id);
    let woke = api.signed(c.owner, "POST", &path("/wake"), Some(&json!({})))?;
    let life = woke.body["generation"].as_u64().unwrap_or(0);
    let failing = lever_with(api, c.id, json!({ "op": "fail-saves", "times": 100 }))?;
    let (pressed, quiet, up) = restart_followed(s, api, c.owner, c.id, life, c.wake)?;
    let never_told = api.signed(c.owner, "POST", &path("/notices/seen"), Some(&json!({ "life": life })))?;
    lever_with(api, c.id, json!({ "op": "fail-saves", "times": 0 }))?;
    s.ok(
        RECOVERY_CHECKS[11],
        slept.body["phase"] == "asleep"
            && woke.body["restored"]["save"] == kept["id"]
            && failing.status == 200
            && pressed.status == 200
            && pressed.body["phase"] == "starting"
            && up
            && quiet["generation"].as_u64() == Some(life + 1)
            && quiet["restored"]["rollback"] == true
            && quiet["restored"]["save"] == kept["id"]
            && notice(&quiet, "went_back").is_null()
            && never_told.status == 400,
        format!("{woke} / {pressed} / {quiet} / {never_told}"),
    );
    Ok(3)
}

/// The intercept's one rule for whose a model call is (decision 9's
/// transcriptions; docs/computers.md, Models): an OpenAI SDK, which sends
/// no header of its own, names its agent by its key, `agent:<name>`, for a
/// voice memo's transcription, a chat call and a decision alike (a tool an
/// agent built calls `/v1/decide` with the same key). The key goes no
/// further than the computer: Workers AI (the fake) never sees it. A key
/// naming a fragment that does not run on this computer is refused (403),
/// a malformed one and one that disagrees with `x-fragment-agent` too
/// (401), each before anything is reserved or sent. The replies it adds.
fn intercept_names_by_key(s: &mut Suite, api: &Api, owner_id: &str, agent: &str, chat: &str, fetched: &dyn Fn(&Suite, u32, &str) -> Result<String>) -> Result<usize> {
    use fragment_fakes::workers_ai::TRANSCRIBE_MODEL;
    let (calls, before) = (s.ai.calls().len(), quiet(api, owner_id, "aig:"));
    let said = fetched(s, 70, "transcribe hello from a voice memo")?;
    let sent = s.ai.calls().get(calls).cloned();
    let metered = s.eventually(Duration::from_secs(20), || entries(api, owner_id, "aig:").len() == before + 1);
    let aig = entries(api, owner_id, "aig:");
    s.ok(
        "a voice memo through the intercept, its agent named by its key (agent:<name>), is transcribed by Whisper and charged to the agent's owner",
        said == "heard: hello from a voice memo" && metered && aig.iter().all(|e| charged(e).is_some()),
        json!({ "said": said, "aig": aig }),
    );
    s.ok(
        "the guest's key goes no further than the computer: the vendor sees no authorization and no agent: in its input",
        sent.as_ref().is_some_and(|c| c.model == TRANSCRIBE_MODEL && c.authorization.is_none() && !c.body.to_string().contains("agent:") && !c.metadata.to_string().contains(agent)),
        json!(sent.map(|c| json!({ "model": c.model, "authorization": c.authorization, "metadata": c.metadata }))),
    );
    let said = fetched(s, 71, &format!("think as agent:{agent} hello by key"))?;
    s.ok("a chat call names its agent the same way, by its key alone", said == "thought: echo: hello by key", &said);
    let (calls, before) = (s.ai.calls().len(), quiet(api, owner_id, "aig:"));
    let elsewhere = fetched(s, 72, &format!("transcribe hi as agent:{chat}"))?;
    let malformed = fetched(s, 73, "transcribe hi as agent:not-a-name")?;
    let disagree = fetched(s, 74, &format!("transcribe hi as agent:{chat} header {agent}"))?;
    let missing = fetched(s, 75, "transcribe hi as fragment-model")?;
    s.ok(
        "a key naming a fragment that does not run on this computer is refused (403); a malformed one, one that disagrees with x-fragment-agent, and a key that names no agent (401); nothing charged or sent",
        elsewhere.starts_with("transcribe refused: 403") && malformed.starts_with("transcribe refused: 401") && disagree.starts_with("transcribe refused: 401") && missing.starts_with("transcribe refused: 401")
            && s.ai.calls().len() == calls && entries(api, owner_id, "aig:").len() == before,
        json!({ "elsewhere": elsewhere, "malformed": malformed, "disagree": disagree, "missing": missing }),
    );
    // a tool the agent built on its computer decides as it calls a model:
    // `POST /v1/decide` on the intercept, its agent named by its key
    use fragment_core::decide::Model;
    let (calls, before) = (s.ai.calls().len(), quiet(api, owner_id, "aig:"));
    let decided = fetched(s, 76, "decide kale chips")?;
    let heard = fetched(s, 77, "decide heard is this a snack")?;
    let sent = s.ai.calls()[calls..].to_vec();
    s.eventually(Duration::from_secs(20), || entries(api, owner_id, "aig:").len() == before + 2);
    let aig = entries(api, owner_id, "aig:");
    s.ok(
        "a decision through the intercept (POST /v1/decide), its agent named by its key, runs clef-flash, and with a voice memo inline clef-omni, each charged to the agent's owner; the vendor sees no key",
        decided == format!("decided: {} snack 0.5", Model::ClefFlash.id()) && heard == format!("decided: {} snack 0.5", Model::ClefOmni.id())
            && sent.len() == 2 && sent[0].model == Model::ClefFlash.id() && sent[0].body["state"] == "kale chips"
            && sent[1].model == Model::ClefOmni.id() && sent[1].body["audio"].as_array().is_some_and(|a| a.len() == 1)
            && sent.iter().all(|c| c.authorization.is_none() && !c.body.to_string().contains("agent:"))
            && aig.len() == before + 2 && aig.iter().all(|e| charged(e).is_some()),
        json!({ "decided": decided, "heard": heard, "models": sent.iter().map(|c| c.model.clone()).collect::<Vec<_>>(), "aig": aig.len() - before }),
    );
    Ok(8)
}

/// What the door checks act on: the lane's computer, its agent and chat.
struct Doors<'a> {
    owner: &'a crate::Keys,
    owner_id: &'a str,
    stranger: &'a crate::Keys,
    id: &'a str,
    agent: &'a str,
    chat: &'a str,
    identity: &'a str,
}

/// The Telegram connector (templates/telegram), end to end, on the stub
/// agent and Telegram's fake: its owner's setup (the bot's token and the
/// webhook's secret as its secrets, `connect`), pairing (a single-use link
/// whose account its owner confirms), the door (its owner binds it to their
/// agent, which joins as a viewer); then a direct message from the paired
/// account reaches the agent as its owner's (asked as them), and the
/// agent's reply goes back to Telegram, its interim words not, its file
/// named, the bot typing there while it works. Only its owner's words are its owner's: the agent, acting for its
/// owner, sets none of its secrets, writes it no page, gets no token to
/// push its code, and shares it no way (visibility, invite, share link),
/// as it still shares its owner's other fragments; a delivery without the webhook's secret, a stranger's
/// message, an update again, a message while the deployment has it off, and
/// one once its owner unlinked it (from its page) reach no one; and a fork
/// lets its binding go for good. Between, Settings' Telegram
/// (telegram_settings.rs): this connector, set up as its page did before,
/// a release later; and, once it is no door, another its agent's Set up
/// makes. Answers the replies its agent's pokes made in the lane's own chat.
/// Telegram's delivery of an update to a connector's inbox, with or without its webhook's secret.
type Deliver<'a> = &'a dyn Fn(Value, Option<&str>) -> Result<crate::api::Reply>;

/// Its agent's questions (FIN-747) and commands (FIN-1294): its connect
/// asked Telegram for taps too; a card of choices goes to Telegram with
/// them as buttons, saying it takes words too, and its owner's next
/// message there answers it, once, the turn going on with their words and
/// no turn of their message's own, its buttons gone; a card that needs a
/// button goes with its buttons, a stranger's tap answers nothing, and its
/// owner's tap answers it as pressing it in the chat does, once (the same
/// update again, a second tap, each answered so). Its agent's menu is the
/// bot's `/` menu, and its owner's `/usage` and `/model opus` there are
/// those commands, run as theirs, the answers going back; the chat shows
/// the command as its owner's, via Telegram, at 1280 and 390.
fn telegram_questions(s: &mut Suite, api: &Api, c: &Doors, tg: &fragment_fakes::telegram::Telegram, name: &str, (deliver, hook, paul): (Deliver<'_>, &str, i64), wake: Duration) -> Result<()> {
    use fragment_fakes::telegram::Telegram;
    const STRANGER: i64 = 999_001;
    // a message the bot sent its owner, with its id (the fake numbers each as it takes it)
    let shown = |text: &str| tg.sent().into_iter().find(|m| m["chat_id"] == paul && m["text"] == text).map(|m| (m["message_id"].as_i64().unwrap_or(0), m));
    let sent = |text: &str| tg.sent().iter().any(|m| m["chat_id"] == paul && m["text"].as_str().is_some_and(|t| t.contains(text)));
    let keys = |m: &Value| m["reply_markup"]["inline_keyboard"].as_array().map(|rows| rows.iter().map(|row| (row[0]["text"].as_str().unwrap_or("").to_string(), row[0]["callback_data"].as_str().unwrap_or("").to_string())).collect::<Vec<_>>()).unwrap_or_default();
    let card_of = |text: &str| records(api, c.owner, name, "work").into_iter().find(|r| r["body"]["kind"] == "turn.prompt" && r["body"]["text"] == text).unwrap_or_default();
    let closures = |prompt: &Value| records(api, c.owner, name, "work").into_iter().filter(|r| r["body"]["kind"] == "turn.prompt.closed" && r["body"]["prompt"] == *prompt).collect::<Vec<_>>();
    let unbuttoned = |message: i64| tg.unbuttoned().iter().any(|u| u["chat_id"] == paul && u["message_id"] == message && u["reply_markup"] == json!({ "inline_keyboard": [] }));
    let ran = |r: &crate::api::Reply| super::jobs::settle(api, c.owner, name, r.body["runs"][0].as_i64().unwrap_or(0), &["succeeded", "held"], wake);
    let relayed = json!({ "via": "telegram", "for": c.owner_id, "agent": c.agent });
    s.ok("its connect asks Telegram for its owner's taps on buttons as well as their messages", tg.allowed() == Some(json!(["message", "edited_message", "callback_query"])), json!(tg.allowed()));

    deliver(Telegram::message(15, paul, "Paul", "choose a plant"), Some(hook))?;
    let question = "What should I plant?\n\n(Tap one, or answer in your own words.)";
    let asked = s.eventually(wake, || shown(question).is_some());
    let (plant, m) = shown(question).unwrap_or_default();
    let card = card_of("What should I plant?");
    let labels: Vec<String> = keys(&m).into_iter().map(|(l, _)| l).collect();
    s.ok(
        "its agent's question goes to Telegram with its choices as buttons, saying it takes words too, answering the message that asked (FIN-1294)",
        asked && card["body"]["asks"] == c.owner_id && labels == ["Basil", "Mint"] && keys(&m).iter().all(|(_, d)| d.starts_with("q:")) && m["reply_to"] == 15,
        json!({ "sent": tg.sent(), "card": card }),
    );
    deliver(Telegram::message(16, paul, "Paul", "Mint"), Some(hook))?;
    let chose = s.eventually(wake, || sent("choose a plant (chose: Mint)"));
    let gone = s.eventually(wake, || unbuttoned(plant));
    let closed = closures(&card["body"]["prompt"]);
    let replies = agent_replies(&records(api, c.owner, name, "chat"), c.identity);
    let own_turn = replies.iter().any(|r| r["body"]["text"].as_str().is_some_and(|t| t.ends_with("] Mint")));
    s.ok(
        "its owner's next message from Telegram answers it, once: the card closed with their words, its turn going on with them, no turn of its own, and its buttons gone",
        chose && gone && closed.len() == 1 && closed[0]["body"]["outcome"] == "answered" && closed[0]["body"]["by"] == c.owner_id && closed[0]["body"]["text"] == "Mint" && !own_turn,
        json!({ "closed": closed, "replies": replies, "sent": tg.sent(), "unbuttoned": tg.unbuttoned() }),
    );

    deliver(Telegram::message(17, paul, "Paul", "approve this"), Some(hook))?;
    let pressed = "Run `rm -rf ./scratch`?";
    let asked = s.eventually(wake, || shown(pressed).is_some());
    let (approval, m) = shown(pressed).unwrap_or_default();
    let card = card_of(pressed);
    let buttons = keys(&m);
    let data = |label: &str| buttons.iter().find(|(l, _)| l == label).map(|(_, d)| d.clone()).unwrap_or_default();
    let stranger = ran(&deliver(Telegram::tap(90, STRANGER, "Mallory", approval, &data("Allow once")), Some(hook))?);
    let tap = ran(&deliver(Telegram::tap(91, paul, "Paul", approval, &data("Allow once")), Some(hook))?);
    let approved = s.eventually(wake, || sent("approve this (approved)"));
    let gone = s.eventually(wake, || unbuttoned(approval));
    let answers = || records(api, c.owner, name, "chat").into_iter().filter(|r| r["body"]["kind"] == "prompt_response" && r["body"]["prompt"] == card["body"]["prompt"]).collect::<Vec<_>>();
    let answered = answers();
    let closed = closures(&card["body"]["prompt"]);
    let told = |id: &str| tg.answers().into_iter().filter(|a| a["callback_query_id"] == id).filter_map(|a| a["text"].as_str().map(str::to_string)).collect::<Vec<_>>();
    s.ok(
        "a question that needs a button goes to Telegram with its buttons: a stranger's tap answers nothing, and its owner's answers it as pressing it in the chat does (relayed as theirs, the card closed by them), Telegram showing what was sent, its buttons gone",
        asked
            && buttons.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>() == ["Allow once", "Deny"]
            && stranger["output"]["ignored"] == "not its owner's"
            && told("cq-90") == ["Only the Telegram account paired with your agent answers its questions."]
            && tap["output"]["answered"] == "once"
            && told("cq-91") == ["Sent: Allow once"]
            && answered.len() == 1
            && answered[0]["body"]["relayed"] == relayed
            && answered[0]["body"]["option"] == "once"
            && answered[0]["body"]["answers"].is_null()
            && approved
            && gone
            && closed.len() == 1
            && closed[0]["body"]["outcome"] == "answered"
            && closed[0]["body"]["by"] == c.owner_id
            && closed[0]["body"]["option"] == "once",
        json!({ "stranger": stranger, "tap": tap, "answers": answered, "closed": closed, "told": tg.answers(), "sent": tg.sent() }),
    );
    // Telegram's own delivery again, and a second tap once it is answered
    let again = ran(&deliver(Telegram::tap(91, paul, "Paul", approval, &data("Allow once")), Some(hook))?);
    let late = ran(&deliver(Telegram::tap(92, paul, "Paul", approval, &data("Deny")), Some(hook))?);
    s.ok(
        "the same tap again is taken once, and a second tap on an answered question says so: nothing more is answered",
        again["output"]["ignored"] == "taken already"
            && late["output"]["ignored"] == "a question answered"
            && told("cq-92") == ["This question was already answered."]
            && answers().len() == 1
            && closures(&card["body"]["prompt"]).len() == 1
            && !sent("approve this (denied)"),
        json!({ "again": again, "late": late, "told": tg.answers() }),
    );

    // its agent's menu (the scripted runtime's), as it posted it on its
    // first turn here, is the bot's `/` menu
    let menu = json!([
        { "command": "usage", "description": "Say what it has done" },
        { "command": "model", "description": "Show or change the model" },
        { "command": "new", "description": "Start over in this chat" },
        { "command": "stop", "description": "Stop what it is doing here" },
        { "command": "steer", "description": "Tell the running turn something" },
        { "command": "queue", "description": "Queue a message for its next turn" },
        { "command": "btw", "description": "Ask something beside what it does" },
    ]);
    let set = s.eventually(wake, || tg.commands().as_ref() == Some(&menu));
    s.ok("its agent's menu, as it posts it, is the bot's `/` menu in Telegram", set, json!({ "commands": tg.commands() }));
    let usage = ran(&deliver(Telegram::message(93, paul, "Paul", "/usage"), Some(hook))?);
    let ran_usage = s.eventually(wake, || sent("ran /usage"));
    let model = ran(&deliver(Telegram::message(94, paul, "Paul", "/model opus"), Some(hook))?);
    let ran_model = s.eventually(wake, || sent("ran /model opus"));
    let chat = records(api, c.owner, name, "chat");
    let command = |n: &str| chat.iter().find(|r| r["body"]["kind"] == "command" && r["body"]["command"] == n).map(|r| r["body"].clone()).unwrap_or_default();
    let reply = agent_replies(&chat, c.identity).into_iter().find(|r| r["body"]["text"] == "ran /usage").unwrap_or_default();
    let start = records(api, c.owner, name, "work").into_iter().find(|r| r["body"]["kind"] == "turn.start" && r["body"]["turn"] == reply["body"]["turn"]).unwrap_or_default();
    s.ok(
        "its owner's `/usage` and `/model opus` from Telegram are those commands, as typed in the chat: relayed as theirs, asked as them, their answers going back to Telegram",
        usage["output"]["command"] == "usage"
            && model["output"]["command"] == "model"
            && command("usage") == json!({ "kind": "command", "command": "usage", "to": [c.identity], "relayed": relayed })
            && command("model") == json!({ "kind": "command", "command": "model", "args": "opus", "to": [c.identity], "relayed": relayed })
            && ran_usage
            && ran_model
            && start["body"]["asker"] == c.owner_id,
        json!({ "usage": usage, "model": model, "commands": [command("usage"), command("model")], "turn.start": start, "sent": tg.sent() }),
    );

    // the command in its owner's chat, as they see it: theirs, via Telegram
    let Some(mut b) = s.browser()? else {
        s.ok("Chrome is installed for the Telegram chat's commands (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let session = api.sign_in(&Api::email_of(c.owner))?;
    let shots = s.dir("telegram-commands");
    b.set_cookie(&format!("{}/", api.base), "fragment_session", &session)?;
    let page = b.open(&format!("{}/?chat={name}", api.base))?;
    let site_url = api.site_url(name, "");
    let row = "(() => { const c = [...document.querySelectorAll('.bubble.command')].find((x) => x.querySelector('.command-name')?.textContent === '/usage'); const m = c?.closest('[data-seq]'); return c ? { via: m?.querySelector('.actions .via')?.textContent ?? null, byline: !!m?.querySelector('.who') } : null; })()";
    let mut seen = Value::Null;
    s.eventually(wake, || {
        seen = b.eval_in_isolated_frame(&site_url, row).unwrap_or(Value::Null);
        seen == json!({ "via": "via Telegram", "byline": false })
    });
    let _ = b.eval_in_isolated_frame(&site_url, "([...document.querySelectorAll('.bubble.command')].pop()?.scrollIntoView({ block: 'center' }), true)");
    super::telegram_settings::shoot(&mut b, &page, &shots, "c1-commands", None)?;
    b.color_scheme(&page, "dark")?;
    std::thread::sleep(Duration::from_millis(500));
    super::telegram_settings::shoot(&mut b, &page, &shots, "c2-commands-dark", None)?;
    b.color_scheme(&page, "light")?;
    s.ok("its owner's chat shows the command from Telegram as theirs, via Telegram, as a message relayed from there shows", seen == json!({ "via": "via Telegram", "byline": false }), &seen);
    b.close(page)?;
    Ok(())
}

/// How its agent's turns end, and the platform's own card, reach Telegram
/// (FIN-489, FIN-1294; applib/turn-status.mjs, every connector's): a turn
/// that says nothing stops the bot typing as it ends, not minutes later,
/// and sends nothing; one that fails says so, in the chat page's words;
/// and the card the platform posts when its agent asks to delete its
/// owner's app for them (a confirm only Finite answers) says to answer it
/// in Finite.
fn telegram_turn_status(s: &mut Suite, api: &Api, c: &Doors, tg: &fragment_fakes::telegram::Telegram, name: &str, (deliver, hook, paul): (Deliver<'_>, &str, i64), wake: Duration) -> Result<()> {
    use fragment_fakes::telegram::Telegram;
    let ran = |r: &crate::api::Reply| super::jobs::settle(api, c.owner, name, r.body["runs"][0].as_i64().unwrap_or(0), &["succeeded", "held"], wake);
    let typed = |relay: &Value| super::jobs::settle(api, c.owner, name, relay["output"]["typing"].as_i64().unwrap_or(0), &["succeeded", "held"], wake);
    let to_paul = || tg.sent().into_iter().filter(|m| m["chat_id"] == paul).collect::<Vec<_>>();
    let ended = |text: &str| records(api, c.owner, name, "chat").into_iter().rev().find(|r| r["body"]["text"] == text).and_then(|r| r["seq"].as_i64()).map(|seq| turn_of(c.agent, name, "chat", seq)).and_then(|turn| work_of(&records(api, c.owner, name, "work"), &turn).into_iter().find(|r| r["body"]["kind"] == "turn.end"));

    let before = to_paul().len();
    let quiet = "end this turn with exactly [silent]";
    let relay = ran(&deliver(Telegram::message(110, paul, "Paul", quiet), Some(hook))?);
    let typing = typed(&relay);
    let end = ended(quiet).unwrap_or_default();
    let after: Vec<Value> = to_paul().into_iter().skip(before).collect();
    s.ok(
        "a turn that says nothing stops the bot typing in Telegram as it ends, not minutes later, and sends nothing there (FIN-489)",
        relay["output"]["relayed"] == true
            && end["body"]["outcome"] == "idle"
            && typing["status"] == "succeeded"
            && typing["output"]["why"] == "answered"
            && typing["output"]["rounds"].as_u64().is_some_and(|n| n < 60)
            && after.is_empty(),
        json!({ "relay": relay, "typing": typing, "end": end, "sent": after }),
    );

    let failing = "the message that fails";
    let relay = ran(&deliver(Telegram::message(111, paul, "Paul", failing), Some(hook))?);
    let said = "Your agent could not finish: the script was asked to fail.";
    let told = s.eventually(wake, || to_paul().iter().any(|m| m["text"] == said));
    let typing = typed(&relay);
    let end = ended(failing).unwrap_or_default();
    s.ok(
        "a turn that fails says so in Telegram, as the chat's page says it, and the bot stops typing",
        told && end["body"]["outcome"] == "error" && typing["output"]["why"] == "answered" && to_paul().iter().filter(|m| m["text"] == said).count() == 1,
        json!({ "end": end, "typing": typing, "sent": to_paul() }),
    );

    // its owner's app, which their agent asks to delete for them: a confirm,
    // the platform's own card, which only Finite answers
    let doomed = s.named(api, c.owner, "telegram-doomed")?;
    let r = api.create_with(c.owner, json!({ "name": doomed, "template": "todo" }))?;
    anyhow::ensure!(r.status == 200, "the app its agent asks to delete: {r}");
    s.owned(&r.body, c.owner);
    let asks = format!("fetch http://api.fragment.internal/api/f/{doomed}?for={} with {} in x-fragment-agent deleting {{}}", c.owner_id, c.agent);
    deliver(Telegram::message(112, paul, "Paul", &asks), Some(hook))?;
    let waiting = |m: &Value| m["text"].as_str().is_some_and(|t| t.starts_with("Your agent is waiting for your OK in Finite: it wants to delete \u{201c}") && t.ends_with("\u{201d}. Answer it on the card in its chat there."));
    let told = s.eventually(wake, || to_paul().iter().any(waiting));
    let card = records(api, c.owner, name, "work").into_iter().rev().find(|r| r["author"] == "platform" && r["body"]["kind"] == "ask").unwrap_or_default();
    s.ok(
        "the platform's card asking its owner to confirm what their agent asked for, from Telegram, reaches Telegram saying to answer it in Finite, once; the app is still there",
        told && card["body"]["what"] == "delete" && card["body"]["asks"] == c.owner_id && to_paul().iter().filter(|m| waiting(m)).count() == 1 && api.status(c.owner, &doomed)?.status == 200,
        json!({ "card": card, "sent": to_paul() }),
    );
    Ok(())
}

/// A connection a release before made (FIN-1294's upgrade path): its
/// webhook taking messages alone, its store saying nothing of what it
/// takes. Its owner's next message sets it again, once, at its own inbox,
/// with its secret (filled at the platform's egress, never read back) and
/// the one list, before their words go on; its agent's question then goes
/// with buttons, and the next message sets nothing. Its agent's menu says
/// what its bridge takes through a door, which is what the connector
/// relays to it.
fn telegram_upgrade(s: &mut Suite, api: &Api, c: &Doors, tg: &fragment_fakes::telegram::Telegram, name: &str, (deliver, hook, paul): (Deliver<'_>, &str, i64), wake: Duration) -> Result<()> {
    use fragment_fakes::telegram::{Telegram, BOT_ID, BOT_USERNAME};
    let ran = |r: &crate::api::Reply| super::jobs::settle(api, c.owner, name, r.body["runs"][0].as_i64().unwrap_or(0), &["succeeded", "held"], wake);
    let sent = |text: &str| tg.sent().iter().any(|m| m["chat_id"] == paul && m["text"].as_str().is_some_and(|t| t.contains(text)));
    let inbox = format!("{}/api/f/{name}/inbox", api.base);
    // as a release before left it: connected, and nothing said of its list
    let before = api.op(c.owner, name, "known", "known-before-taps", json!({ "bot": { "id": BOT_ID, "username": BOT_USERNAME }, "api": tg.url }))?;
    tg.as_before(json!(["message"]));
    let (hooks, from) = (tg.hooks(), tg.sent().len());
    let first = ran(&deliver(Telegram::message(95, paul, "Paul", "choose a plant"), Some(hook))?);
    let question = "What should I plant?\n\n(Tap one, or answer in your own words.)";
    let shown = || tg.sent().into_iter().skip(from).find(|m| m["chat_id"] == paul && m["text"] == question);
    let asked = s.eventually(wake, || shown().is_some());
    let m = shown().unwrap_or_default();
    s.ok(
        "a connection a release before made (its webhook taking messages alone) is set again at its owner's next message, once: at its own inbox, with its secret, taking taps and edits too",
        before.status == 200 && first["output"]["relayed"] == true && tg.hooks() == hooks + 1 && tg.allowed() == Some(json!(["message", "edited_message", "callback_query"])) && tg.webhook() == Some((inbox.clone(), hook.into())),
        json!({ "known": before.body, "intake": first, "hooks": [hooks, tg.hooks()], "allowed": tg.allowed(), "webhook": tg.webhook().map(|(u, _)| u) }),
    );
    s.ok("then its agent's question goes with its buttons, without its owner connecting again", asked && m["reply_markup"]["inline_keyboard"].as_array().is_some_and(|rows| rows.len() == 2), &m);
    let answer = ran(&deliver(Telegram::message(96, paul, "Paul", "Basil"), Some(hook))?);
    let chose = s.eventually(wake, || sent("choose a plant (chose: Basil)"));
    s.ok("its next message takes its webhook as it is: nothing set again", answer["status"] == "succeeded" && chose && tg.hooks() == hooks + 1, json!({ "answer": answer, "hooks": tg.hooks() }));
    let menus: Vec<Value> = records(api, c.owner, name, "work").into_iter().filter(|r| r["body"]["kind"] == "commands").map(|r| r["body"].clone()).collect();
    s.ok(
        "its agent's menu says what its bridge takes through a door (stop, commands, answers): a bridge before says none, and is relayed only its owner's words",
        !menus.is_empty() && menus.iter().all(|b| b["relays"] == json!(["stop", "command", "prompt_response"])),
        json!(menus),
    );
    Ok(())
}

/// A photo the Telegram connector's lane sends its bot (FIN-1279).
const RECEIPT_JPEG: &[u8] = include_bytes!("../../fixtures/telegram-receipt.jpg");
/// And a document.
const RECEIPT_PDF: &[u8] = include_bytes!("../../fixtures/chat-preview.pdf");
/// And a voice message (Ogg/Opus, as Telegram records one).
const VOICE_OGG: &[u8] = include_bytes!("../../fixtures/memo-opus.ogg");

/// Its owner's files from Telegram (FIN-1279): a photo with a caption,
/// a document with none, and a voice message, each kept as one of the
/// chat's blobs, as a file attached in the chat is, then attached to the
/// message their agent gets (the stub names the files it got, downloaded
/// and checked), its reply going back; the chat shows them, at 1280 and
/// 390, light and dark. The same update again imports nothing; an intake
/// whose steps' answers were lost on their way back (its claim, its route,
/// `getFile` and the kept file), as a crash or restart loses them, asks
/// Telegram nothing more; a file past Telegram's 20 MB, said so or refused
/// by `getFile`, is answered so there, nothing fetched or published; a
/// video message is answered so.
fn telegram_files(s: &mut Suite, api: &Api, c: &Doors, tg: &fragment_fakes::telegram::Telegram, name: &str, (deliver, hook, paul): (Deliver<'_>, &str, i64), wake: Duration) -> Result<()> {
    use fragment_fakes::telegram::Telegram;
    let hex = |b: &[u8]| hex::encode(Sha256::digest(b));
    let ran = |r: &crate::api::Reply| super::jobs::settle(api, c.owner, name, r.body["runs"][0].as_i64().unwrap_or(0), &["succeeded", "held"], wake);
    let sent = |text: &str| tg.sent().into_iter().find(|m| m["chat_id"] == paul && m["text"].as_str().is_some_and(|t| t.contains(text)));
    let with_file = |file: &str| records(api, c.owner, name, "chat").into_iter().filter(|r| r["body"]["attachments"][0]["name"] == file && r["body"]["relayed"]["via"] == "telegram").collect::<Vec<_>>();
    let session = api.sign_in(&Api::email_of(c.owner))?;
    let site = format!("fragment_site={}", super::signin::site_cookie(api, &session, name)?);
    let served = |sha: &str| api.page(name, &format!("__blob/{sha}"), Some(&site)).map(|r| (r.status, r.header("content-type").to_string(), hex(&r.bytes))).unwrap_or_default();

    // a photo with a caption: its largest size, kept, its caption the words
    tg.file("e2e-receipt-s", "photos/file_0.jpg", b"a thumbnail");
    tg.file("e2e-receipt", "photos/file_1.jpg", RECEIPT_JPEG);
    let photo = json!({ "photo": [
        { "file_id": "e2e-receipt-s", "file_unique_id": "rs", "width": 68, "height": 90, "file_size": 11 },
        { "file_id": "e2e-receipt", "file_unique_id": "r", "width": 360, "height": 480, "file_size": RECEIPT_JPEG.len() },
    ] });
    let caption = "what's on this receipt?";
    let update = Telegram::media(60, paul, "Paul", photo, Some(caption));
    let run = ran(&deliver(update.clone(), Some(hook))?);
    let got = format!("{caption} [got 1: photo.jpg]");
    let answered = s.eventually(wake, || sent(&got).is_some());
    let kept = with_file("photo.jpg");
    let a = kept.first().map(|r| r["body"].clone()).unwrap_or_default();
    let blob = served(a["attachments"][0]["sha256"].as_str().unwrap_or(""));
    s.ok(
        "a photo with a caption from the paired account reaches its agent as a file attached in the chat does: kept as one of the chat's blobs (its largest size, served as a JPEG), the message's attachment, its caption the words; the agent gets the file and its reply goes back to Telegram",
        run["output"]["relayed"] == true && run["output"]["file"] == true && kept.len() == 1
            && a["text"] == caption && a["relayed"] == json!({ "via": "telegram", "for": c.owner_id, "agent": c.agent }) && a["to"] == json!([c.identity])
            && a["attachments"] == json!([{ "sha256": hex(RECEIPT_JPEG), "size": RECEIPT_JPEG.len(), "type": "image/jpeg", "name": "photo.jpg" }])
            && blob == (200, "image/jpeg".to_string(), hex(RECEIPT_JPEG))
            && answered && tg.file_asks("e2e-receipt") == 1 && tg.file_asks("e2e-receipt-s") == 0,
        json!({ "run": run, "record": a, "blob": [blob.0, blob.1], "sent": tg.sent(), "asks": tg.file_asks("e2e-receipt"), "downloads": tg.downloads("photos/file_1.jpg") }),
    );
    // Telegram's own delivery again: taken once, nothing asked of it
    let downloads = tg.downloads("photos/file_1.jpg");
    let twice = ran(&deliver(update, Some(hook))?);
    s.ok(
        "the same update again is taken once: its file is not asked of Telegram or attached again",
        twice["output"]["ignored"] == "taken already" && with_file("photo.jpg").len() == 1 && tg.file_asks("e2e-receipt") == 1 && tg.downloads("photos/file_1.jpg") == downloads,
        json!({ "run": twice, "asks": tg.file_asks("e2e-receipt"), "downloads": [downloads, tg.downloads("photos/file_1.jpg")] }),
    );

    // a document with no caption, its first five steps' answers (its
    // claim, its route, its part of the chat's batch, `getFile` and the
    // kept file) lost on their way back once (as a crash or a restart
    // loses them), each answered again from what the cell kept: Telegram
    // asked once, its file read twice (its hash, then its store) and no
    // more, and it goes once
    tg.file("e2e-receipt-pdf", "documents/file_2.pdf", RECEIPT_PDF);
    // nothing else of its runs going (the photo's typing ends once its
    // answer went), so the answers lost are this intake's
    let typing = super::jobs::settle(api, c.owner, name, run["output"]["typing"].as_i64().unwrap_or(0), &["succeeded", "held"], wake);
    anyhow::ensure!(typing["status"] == "succeeded", "the photo's typing ended: {typing}");
    let lever = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "drop-effects", "times": 5 })))?;
    anyhow::ensure!(lever.status == 200, "the drop-effects lever: {lever}");
    let doc = json!({ "document": { "file_id": "e2e-receipt-pdf", "file_unique_id": "d", "file_name": "receipt-march.pdf", "mime_type": "application/pdf", "file_size": RECEIPT_PDF.len() } });
    let run = ran(&deliver(Telegram::media(61, paul, "Paul", doc, None), Some(hook))?);
    let answered = s.eventually(wake, || sent("[got 1: receipt-march.pdf]").is_some());
    let kept = with_file("receipt-march.pdf");
    let d = kept.first().map(|r| r["body"].clone()).unwrap_or_default();
    let blob = served(d["attachments"][0]["sha256"].as_str().unwrap_or(""));
    s.ok(
        "a document with no caption goes as its file alone, named and typed as Telegram says (served as a PDF); with its first five steps' answers lost on their way back, its batch's and the kept file's among them, as a restart loses them, Telegram is asked for it once, its file read no more than its one keep reads it, and it goes once",
        run["output"]["relayed"] == true && kept.len() == 1 && d["text"] == ""
            && d["attachments"] == json!([{ "sha256": hex(RECEIPT_PDF), "size": RECEIPT_PDF.len(), "type": "application/pdf", "name": "receipt-march.pdf" }])
            && blob == (200, "application/pdf".to_string(), hex(RECEIPT_PDF))
            && answered && tg.file_asks("e2e-receipt-pdf") == 1 && tg.downloads("documents/file_2.pdf") == 2,
        json!({ "run": run, "record": d, "blob": [blob.0, blob.1], "asks": tg.file_asks("e2e-receipt-pdf"), "downloads": tg.downloads("documents/file_2.pdf"), "sent": tg.sent() }),
    );

    // past Telegram's 20 MB: said so, with what to do; nothing fetched or published
    tg.too_big("e2e-big");
    let big = json!({ "document": { "file_id": "e2e-big", "file_unique_id": "b", "file_name": "holiday.mov", "mime_type": "video/quicktime", "file_size": 30 * 1024 * 1024 } });
    let sized = ran(&deliver(Telegram::media(62, paul, "Paul", big, Some("our trip")), Some(hook))?);
    let unsaid = ran(&deliver(Telegram::media(63, paul, "Paul", json!({ "document": { "file_id": "e2e-big", "file_unique_id": "b", "file_name": "archive.zip" } }), None), Some(hook))?);
    let told = sent("That file is 30 MB: your agent takes files up to 20 MB from Telegram. Send a smaller one, or attach it in your agent's chat in Finite.").is_some()
        && sent("That file is too big: your agent takes files up to 20 MB from Telegram.").is_some();
    s.ok(
        "a file past Telegram's 20 MB, said so in the message or refused by getFile, is answered so in Telegram with what to do instead, and nothing of it is published",
        sized["output"]["ignored"] == "too big" && unsaid["output"]["ignored"] == "too big" && told && tg.file_asks("e2e-big") == 1 && with_file("holiday.mov").is_empty() && with_file("archive.zip").is_empty()
            && !records(api, c.owner, name, "chat").iter().any(|r| r["body"]["text"] == "our trip"),
        json!({ "sized": sized, "unsaid": unsaid, "asks": tg.file_asks("e2e-big"), "sent": tg.sent() }),
    );
    // a voice message: kept as an Ogg audio blob, attached as voice.ogg,
    // delivered to the agent and shown as an audio player in the chat
    tg.file("e2e-voice", "voice/file_4.oga", VOICE_OGG);
    let voice_update = Telegram::media(64, paul, "Paul", json!({ "voice": { "file_id": "e2e-voice", "file_unique_id": "v", "duration": 2, "mime_type": "audio/ogg", "file_size": VOICE_OGG.len() } }), None);
    let voice = ran(&deliver(voice_update, Some(hook))?);
    let voice_answered = s.eventually(wake, || sent("[got 1: voice.ogg]").is_some());
    let kept_voice = with_file("voice.ogg");
    let v = kept_voice.first().map(|r| r["body"].clone()).unwrap_or_default();
    let voice_blob = served(v["attachments"][0]["sha256"].as_str().unwrap_or(""));
    s.ok(
        "a voice message from the paired account reaches its agent as an Ogg audio attachment, served as audio/ogg, and the agent's reply goes back to Telegram",
        voice["output"]["relayed"] == true && voice["output"]["file"] == true && kept_voice.len() == 1
            && v["text"] == "" && v["relayed"] == json!({ "via": "telegram", "for": c.owner_id, "agent": c.agent }) && v["to"] == json!([c.identity])
            && v["attachments"] == json!([{ "sha256": hex(VOICE_OGG), "size": VOICE_OGG.len(), "type": "audio/ogg", "name": "voice.ogg" }])
            && voice_blob == (200, "audio/ogg".to_string(), hex(VOICE_OGG))
            && voice_answered && tg.file_asks("e2e-voice") == 1,
        json!({ "run": voice, "record": v, "blob": [voice_blob.0, voice_blob.1], "sent": tg.sent(), "asks": tg.file_asks("e2e-voice") }),
    );
    let video_note = ran(&deliver(Telegram::media(65, paul, "Paul", json!({ "video_note": { "file_id": "e2e-vnote", "file_unique_id": "vn", "length": 240, "duration": 2 } }), None), Some(hook))?);
    s.ok(
        "a video message is answered so in Telegram, and goes nowhere",
        video_note["output"]["ignored"] == "a video message" && sent("Video messages don't reach your agent from Telegram yet.").is_some() && tg.file_asks("e2e-vnote") == 0,
        json!({ "run": video_note, "sent": tg.sent() }),
    );
    // an album (FIN-1294), delivered as Telegram does: an update for each
    // photo, a moment apart, sharing a `media_group_id`, the caption on
    // the first. One message reaches its agent, every photo in it and the
    // caption its words (whichever run opened its batch led it), and its
    // agent answers once
    let album: Vec<String> = (1..=3).map(|n| format!("e2e-album-{n}")).collect();
    for (n, id) in album.iter().enumerate() {
        tg.file(id, &format!("photos/album_{n}.jpg"), RECEIPT_JPEG);
    }
    let item = |n: usize, caption: Option<&str>| Telegram::media(66 + n as i64, paul, "Paul", json!({ "media_group_id": "e2e-album", "photo": [{ "file_id": album[n], "file_unique_id": album[n], "width": 360, "height": 480, "file_size": RECEIPT_JPEG.len() }] }), caption);
    let question = "which of these is cheapest?";
    let delivered = [deliver(item(0, Some(question)), Some(hook))?, deliver(item(1, None), Some(hook))?, deliver(item(2, None), Some(hook))?];
    let runs: Vec<Value> = delivered.iter().map(&ran).collect();
    let led: Vec<&Value> = runs.iter().filter(|r| r["output"]["relayed"] == true).collect();
    let gathered = runs.iter().filter(|r| r["output"]["gathered"].is_i64()).count();
    let albums: Vec<Value> = records(api, c.owner, name, "chat").into_iter().filter(|r| r["body"]["text"] == question).collect();
    let three = format!("{question} [got 3: photo.jpg, photo.jpg, photo.jpg]");
    let answered = s.eventually(wake, || sent(&three).is_some());
    let answers = tg.sent().into_iter().filter(|m| m["chat_id"] == paul && m["text"].as_str().is_some_and(|t| t.contains(three.as_str()))).count();
    let attached = albums.first().map(|r| r["body"]["attachments"].clone()).unwrap_or_default();
    s.ok(
        "an album's photos, sent as Telegram sends them, reach its agent as one message: every photo, its caption's question its words; its agent answers once (FIN-1294)",
        led.len() == 1 && led[0]["output"]["parts"] == 3 && gathered == 2 && albums.len() == 1
            && attached.as_array().is_some_and(|a| a.len() == 3 && a.iter().all(|f| f["name"] == "photo.jpg" && f["sha256"] == hex(RECEIPT_JPEG).as_str()))
            && answered && answers == 1 && album.iter().all(|id| tg.file_asks(id) == 1),
        json!({ "runs": runs, "records": albums, "sent": tg.sent() }),
    );

    // the files in its owner's chat, as they see it
    let Some(mut b) = s.browser()? else {
        s.ok("Chrome is installed for the Telegram chat's files (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let shots = s.dir("telegram-files");
    b.set_cookie(&format!("{}/", api.base), "fragment_session", &session)?;
    let page = b.open(&format!("{}/?chat={name}", api.base))?;
    let site_url = api.site_url(name, "");
    let shown = "(() => { const img = document.querySelector('.message-attachments .attachment-image img'); const pdf = [...document.querySelectorAll('.message-attachments .attachment-name')].some((a) => a.textContent === 'receipt-march.pdf'); const audio = !!document.querySelector('.message-attachments .attachment-audio audio'); return { image: !!img && img.complete && img.naturalWidth === 360, pdf, audio }; })()";
    let mut seen = Value::Null;
    s.eventually(wake, || {
        seen = b.eval_in_isolated_frame(&site_url, shown).unwrap_or(Value::Null);
        seen == json!({ "image": true, "pdf": true, "audio": true })
    });
    let _ = b.eval_in_isolated_frame(&site_url, "(document.querySelector('.message-attachments .attachment-image')?.scrollIntoView({ block: 'center' }), true)");
    super::telegram_settings::shoot(&mut b, &page, &shots, "f1-photo-and-file", None)?;
    b.color_scheme(&page, "dark")?;
    std::thread::sleep(Duration::from_millis(500));
    super::telegram_settings::shoot(&mut b, &page, &shots, "f2-photo-and-file-dark", None)?;
    b.color_scheme(&page, "light")?;
    s.ok("its owner's chat shows the photo, the document, and the voice message's audio player, as files attached there show", seen == json!({ "image": true, "pdf": true, "audio": true }), &seen);
    b.close(page)?;
    Ok(())
}

fn telegram_checks(s: &mut Suite, api: &Api, c: &Doors, fetched: &dyn Fn(&Suite, u32, &str) -> Result<String>, wake: Duration) -> Result<usize> {
    use fragment_fakes::telegram::{Telegram, BOT_USERNAME};
    const TOKEN: &str = "7001000:e2e-telegram-bot-token";
    const HOOK: &str = "e2e5ec4e7a9f0b1c2d3e4f5061728394a5b6c7d8e9f00112233445566778899a";
    const HOOK2: &str = "e2e7a0b1c2d3e4f5061728394a5b6c7d8e9f00112233445566778899aabbccdd";
    const PAUL: i64 = 424_242;
    const STRANGER: i64 = 999_001;
    let tg = Telegram::start(TOKEN)?;
    let name = s.named(api, c.owner, "telegram")?;
    let made = api.create_with(c.owner, json!({ "name": name, "template": "telegram" }))?;
    anyhow::ensure!(made.status == 200, "making the Telegram connector: {made}");
    s.owned(&made.body, c.owner);
    if s.on_celld() {
        // a self-hosted stack's messengers never name Telegram (devstack's
        // `celld::messengers`: Telegram's webhook needs inbound internet):
        // the policy refuses its door, saying so, and nothing after it runs
        let r = api.signed(c.owner, "POST", &format!("/api/f/{name}/door"), Some(&json!({ "act": "link", "agent": c.agent })))?;
        s.ok("a self-hosted stack links no Telegram: its owner's binding of the connector as their agent's door is refused, 403, as a connector the deployment does not allow", r.status == 403 && r.text.contains("does not allow"), &r);
        // nor does its Settings offer it, or any messenger it can't run
        super::telegram_settings::none_offered_on_a_box(s, api, c.owner, c.agent)?;
        s.skip("the Telegram connector end to end (its setup, pairing, door, replies, a release later)", "a self-hosted stack does not allow Telegram, whose webhook needs inbound internet (docs/self-host.md); its asked replies are not asked for");
        return Ok(0);
    }
    // its secrets as its owner's page sets them (`__secrets`), toward the fake's host
    for (key, value) in [("TELEGRAM_BOT_TOKEN", TOKEN), ("TELEGRAM_WEBHOOK_SECRET", HOOK)] {
        let r = api.signed(c.owner, "PUT", &format!("/api/f/{name}/secrets/{key}"), Some(&json!({ "value": value, "hosts": ["127.0.0.1"] })))?;
        anyhow::ensure!(r.status == 200, "its secret {key}: {r}");
    }
    let state = || api.op(c.owner, &name, "state", "state", json!({})).map(|r| r.body["result"].clone()).unwrap_or_default();
    let r = api.op(c.owner, &name, "connect", "connect", json!({ "api": tg.url }))?;
    let connected = s.eventually(wake, || state()["bot"]["username"] == BOT_USERNAME);
    let inbox = format!("{}/api/f/{name}/inbox", api.base);
    s.ok(
        "its owner's connect checks the bot's token and points its webhook at the chat's inbox, as the platform says it (`job.inbox`), with the webhook's secret",
        r.status == 200 && connected && tg.webhook() == Some((inbox.clone(), HOOK.into())),
        json!({ "connect": r.body, "state": state(), "webhook": tg.webhook() }),
    );
    // Telegram's deliveries, as it makes them: each answers the runs it started
    let deliver = |update: Value, secret: Option<&str>| {
        let extra = secret.map(|v| vec![("x-telegram-bot-api-secret-token", v.to_string())]).unwrap_or_default();
        api.call(Call { method: "POST", url: inbox.clone(), body: Some(update.to_string().into_bytes()), content_type: Some("application/json"), extra, ..Call::default() })
    };
    let ran = |r: &crate::api::Reply| super::jobs::settle(api, c.owner, &name, r.body["runs"][0].as_i64().unwrap_or(0), &["succeeded", "held"], wake);

    // two accounts answering one link (one of them a member's choosing, who
    // read its nonce in the inbox): no one is proposed, and its owner pairs again
    let r = api.op(c.owner, &name, "pair", "pair-raced", json!({}))?;
    let raced = r.body["result"]["link"].as_str().unwrap_or("").rsplit("start=").next().unwrap_or("").to_string();
    let first = ran(&deliver(Telegram::message(10, STRANGER, "Paul", &format!("/start {raced}")), Some(HOOK))?);
    let second = ran(&deliver(Telegram::message(11, PAUL, "Paul", &format!("/start {raced}")), Some(HOOK))?);
    s.ok(
        "two accounts answering one pairing link propose no one",
        first["output"]["proposed"] == true && second["output"]["conflict"] == true && state()["pairing"].is_null() && state()["paired"].is_null(),
        json!({ "first": first, "second": second, "state": state() }),
    );
    // its code (FIN-1286), how its owner answers it from their phone while
    // they set it up on a computer: a wrong one, and a /start without the
    // link, are each told what to do in Telegram; the account that sends
    // the right one, spaced as it is typed, is proposed, not paired; and
    // its owner's No leaves nothing paired
    let r = api.op(c.owner, &name, "pair", "pair-code", json!({}))?;
    let code = r.body["result"]["code"].as_str().filter(|c| c.len() == 6 && c.bytes().all(|b| b.is_ascii_digit())).unwrap_or("").to_string();
    let wrong = if code == "000000" { "111111" } else { "000000" };
    let missed = ran(&deliver(Telegram::message(80, STRANGER, "Mallory", wrong), Some(HOOK))?);
    let bare = ran(&deliver(Telegram::message(81, PAUL, "Paul", "/start"), Some(HOOK))?);
    let spaced = if code.is_empty() { String::new() } else { format!("{} {}", &code[..3], &code[3..]) };
    let coded = ran(&deliver(Telegram::message(82, PAUL, "Paul", &spaced), Some(HOOK))?);
    let candidate = state()["pairing"]["candidate"].clone();
    let told = |chat: i64| tg.sent().into_iter().filter(|m| m["chat_id"] == chat).filter_map(|m| m["text"].as_str().map(str::to_string)).collect::<Vec<_>>();
    let (to_stranger, to_paul) = (told(STRANGER), told(PAUL));
    s.ok(
        "its pairing's six-digit code, sent from its owner's phone, proposes their account, not paired; a wrong code, and a /start without the link, are each told what to do",
        !code.is_empty()
            && missed["output"]["why"] == "wrong"
            && to_stranger.last().is_some_and(|t| t.starts_with("That code didn't match."))
            && bare["output"]["told"] == "how to pair"
            && coded["output"]["proposed"] == true
            && to_paul.iter().rev().take(2).cloned().collect::<Vec<_>>() == ["Almost there: confirm it's you on the page where you started.", "To pair this Telegram, send the 6-digit code shown in Finite's Telegram setup."]
            && candidate["user"] == PAUL
            && state()["paired"].is_null(),
        json!({ "pair": r.body, "missed": missed, "bare": bare, "coded": coded, "candidate": candidate, "to_stranger": to_stranger, "to_paul": to_paul }),
    );
    let r = api.op(c.owner, &name, "unpair", "unpair-code", json!({}))?;
    let again = ran(&deliver(Telegram::message(83, PAUL, "Paul", &code), Some(HOOK))?);
    s.ok(
        "its owner's No leaves nothing paired, and its code then proposes no one",
        r.status == 200 && again["output"]["proposed"] == false && state()["paired"].is_null() && state()["pairing"].is_null(),
        json!({ "unpair": r.body, "again": again, "state": state() }),
    );
    // pairing: a single-use link, the account that answers it proposed, its owner confirming
    let r = api.op(c.owner, &name, "pair", "pair", json!({}))?;
    let link = r.body["result"]["link"].as_str().unwrap_or("").to_string();
    let nonce = link.rsplit("start=").next().unwrap_or("").to_string();
    s.ok("its owner's pair makes a link that opens the bot", r.status == 200 && link.starts_with(&format!("https://t.me/{BOT_USERNAME}?start=")) && nonce.len() == 32, &r);
    let wrong = deliver(Telegram::message(1, STRANGER, "Mallory", &format!("/start {}", "0".repeat(32))), Some(HOOK))?;
    let wrong_run = ran(&wrong);
    let answered = deliver(Telegram::message(2, PAUL, "Paul", &format!("/start {nonce}")), Some(HOOK))?;
    let answered_run = ran(&answered);
    let st = state();
    s.ok(
        "the account that answers its link is proposed, not paired; another nonce proposes no one",
        wrong_run["output"]["proposed"] == false && answered_run["output"]["proposed"] == true && st["pairing"]["candidate"]["user"] == PAUL && st["paired"].is_null(),
        json!({ "wrong": wrong_run, "answered": answered_run, "state": st }),
    );
    let r = api.op(c.stranger, &name, "confirm", "confirm", json!({ "user": PAUL }))?;
    s.ok("no one else confirms it", matches!(r.status, 403 | 404), &r);
    let r = api.op(c.owner, &name, "confirm", "confirm", json!({ "user": PAUL }))?;
    s.ok("its owner confirms it, and it is paired", r.status == 200 && state()["paired"]["name"] == "Paul", &r);
    let again = ran(&deliver(Telegram::message(3, STRANGER, "Mallory", &format!("/start {nonce}")), Some(HOOK))?);
    s.ok("its link, used, pairs no one else", again["output"]["proposed"] == false && state()["paired"]["name"] == "Paul", json!({ "run": again, "state": state() }));
    let r = deliver(Telegram::message(4, PAUL, "Paul", "forged"), None)?;
    s.ok("a delivery without the webhook's secret is refused, and starts nothing", r.status == 403, &r);

    // the door: its owner binds it to their agent, which joins it as a viewer
    let r = api.signed(c.owner, "POST", &format!("/api/f/{name}/door"), Some(&json!({ "act": "link", "agent": c.agent })))?;
    let bound = api.signed(c.owner, "GET", &format!("/api/f/{name}/door"), None)?;
    let role_of = |id: &str| api.signed(c.owner, "GET", &format!("/api/f/{name}/members"), None).ok().and_then(|m| m.body["members"].as_array().and_then(|l| l.iter().find(|x| x["principal"] == id).map(|x| x["role"].clone())));
    s.ok(
        "its owner binds it as their agent's telegram door, and the agent joins it as a viewer",
        r.status == 200 && r.body["door"] == "telegram" && r.body["agent"] == c.agent && bound.body["bound"] == json!({ "door": "telegram", "agent": c.agent }) && role_of(c.identity) == Some(json!("viewer")),
        format!("{r} {bound} {:?}", role_of(c.identity)),
    );
    // the rows its members list says a door on (the list is the same to
    // every member: its agent's bridge reads it so); none when the list
    // did not read, so a failed read never passes for "no door"
    let doors = || -> Option<Vec<(String, String)>> {
        let r = api.signed(c.owner, "GET", &format!("/api/f/{name}/members"), None).ok().filter(|r| r.status == 200)?;
        let rows = r.body["members"].as_array().filter(|rows| !rows.is_empty())?.clone();
        Some(rows.iter().filter_map(|m| Some((m["principal"].as_str()?.to_string(), m["door"].as_str()?.to_string()))).collect())
    };
    let telegram_door = Some(vec![(c.identity.to_string(), "telegram".to_string())]);
    let bound_doors = doors();
    s.ok("bound, its members list says so on its agent's row alone (`door`: telegram)", bound_doors == telegram_door, json!(bound_doors));

    // a direct message from the paired account: their words to their agent,
    // asked as them, and its reply back to Telegram
    let r = deliver(Telegram::message(5, PAUL, "Paul", "hello from telegram"), Some(HOOK))?;
    let run = ran(&r);
    let relayed = records(api, c.owner, &name, "chat").into_iter().find(|r| r["body"]["text"] == "hello from telegram").unwrap_or_default();
    s.ok(
        "a direct message from the paired account is published in the chat as its owner's, to their agent, through its telegram door",
        run["output"]["relayed"] == true && relayed["body"]["relayed"] == json!({ "via": "telegram", "for": c.owner_id, "agent": c.agent }) && relayed["body"]["to"] == json!([c.identity]),
        json!({ "run": run, "record": relayed }),
    );
    let sent = |text: &str| tg.sent().into_iter().find(|m| m["chat_id"] == PAUL && m["text"].as_str().is_some_and(|t| t.contains(text)));
    let replied = s.eventually(wake, || sent("hello from telegram").is_some());
    let reply = agent_replies(&records(api, c.owner, &name, "chat"), c.identity).into_iter().find(|r| r["body"]["text"].as_str().is_some_and(|t| t.contains("hello from telegram"))).unwrap_or_default();
    let start = records(api, c.owner, &name, "work").into_iter().find(|r| r["body"]["kind"] == "turn.start" && r["body"]["turn"] == reply["body"]["turn"]).unwrap_or_default();
    s.ok(
        "its agent answers it asked as its owner, and the reply goes back to Telegram",
        replied && start["body"]["asker"] == c.owner_id,
        json!({ "sent": tg.sent(), "reply": reply, "turn.start": start }),
    );
    // as an answer to the message it came from, as Telegram shows one
    // (`reply_parameters`, its turn's message kept as it was relayed)
    let answering = sent("hello from telegram").map(|m| m["reply_to"].clone());
    s.ok("its reply answers the message it came from, as Telegram shows an answer (FIN-1294)", answering == Some(json!(5)), json!({ "reply_to": answering, "sent": tg.sent() }));
    // an agent reply containing Markdown goes via Telegram's native rich
    // message API (`sendRichMessage`, FIN-1280)
    deliver(Telegram::message(70, PAUL, "Paul", "check **bold** and `code` with [docs](https://example.com)"), Some(HOOK))?;
    let formatted_sent = s.eventually(wake, || {
        tg.sent().into_iter().any(|m| {
            m["chat_id"] == PAUL
                && m["rich_message"]["markdown"].as_str().is_some_and(|t| t.contains("check **bold** and `code` with [docs](https://example.com)"))
        })
    });
    s.ok(
        "an agent reply with Markdown goes to Telegram via sendRichMessage (FIN-1280)",
        formatted_sent,
        json!({ "sent": tg.sent() }),
    );
    let stranger = ran(&deliver(Telegram::message(6, STRANGER, "Mallory", "let me in"), Some(HOOK))?);
    let twice = ran(&deliver(Telegram::message(5, PAUL, "Paul", "hello from telegram"), Some(HOOK))?);
    s.ok(
        "a stranger's message reaches no one, and an update Telegram sends again is taken once",
        stranger["output"]["ignored"] == "not its owner's" && twice["output"]["ignored"] == "taken already",
        json!({ "stranger": stranger, "twice": twice }),
    );
    // what its owner sends arrives whole (FIN-1294): their reply in
    // Telegram to its agent's answer quotes that answer's record
    // (`reply_to`), which its agent hears as its own words quoted
    let answer = sent("hello from telegram").unwrap_or_default();
    let bot = json!({ "id": fragment_fakes::telegram::BOT_ID, "is_bot": true, "first_name": "Fragment", "username": BOT_USERNAME });
    let back = json!({ "text": "say that again", "reply_to_message": { "message_id": answer["message_id"], "date": 1_790_000_000, "from": bot, "chat": { "id": PAUL, "type": "private" }, "text": answer["text"] } });
    let replying = ran(&deliver(Telegram::media(71, PAUL, "Paul", back, None), Some(HOOK))?);
    let quoting = records(api, c.owner, &name, "chat").into_iter().find(|r| r["body"]["text"] == "say that again").unwrap_or_default();
    let heard = s.eventually(wake, || sent("say that again").is_some_and(|m| m["text"].as_str().is_some_and(|t| t.contains("(quoting itself: "))));
    s.ok(
        "its owner's reply in Telegram to its agent's answer quotes that answer's record, and its agent hears it quoted as its own (FIN-1294)",
        replying["output"]["relayed"] == true && reply["seq"].is_i64() && quoting["body"]["reply_to"] == reply["seq"] && heard,
        json!({ "run": replying, "record": quoting, "answer": answer, "reply": reply, "sent": tg.sent() }),
    );
    // their edit of a message reaches its agent as a correction quoting the
    // message it edits, Telegram asked for edits at connect
    let edit = ran(&deliver(Telegram::edited(72, PAUL, "Paul", 5, "hello again from telegram"), Some(HOOK))?);
    let correction = records(api, c.owner, &name, "chat").into_iter().find(|r| r["body"]["text"] == "[Telegram: I edited an earlier message. It now says:]\nhello again from telegram").unwrap_or_default();
    let corrected = s.eventually(wake, || sent("hello again from telegram").is_some_and(|m| m["text"].as_str().is_some_and(|t| t.contains("(quoting: hello from telegram)"))));
    s.ok(
        "its owner's edit in Telegram reaches its agent as a correction quoting the message it edits, Telegram asked for edits (FIN-1294)",
        tg.allowed() == Some(json!(["message", "edited_message", "callback_query"])) && edit["output"]["relayed"] == true && relayed["seq"].is_i64() && correction["body"]["reply_to"] == relayed["seq"] && corrected,
        json!({ "allowed": tg.allowed(), "run": edit, "record": correction, "edited": relayed, "sent": tg.sent() }),
    );
    // a sticker reaches its agent as words, no longer refused
    let sticker = ran(&deliver(Telegram::media(73, PAUL, "Paul", json!({ "sticker": { "file_id": "e2e-sticker", "file_unique_id": "st", "type": "regular", "width": 512, "height": 512, "emoji": "\u{1f44d}" } }), None), Some(HOOK))?);
    let stuck = records(api, c.owner, &name, "chat").into_iter().any(|r| r["body"]["text"] == "[Telegram: a sticker \u{1f44d}]");
    s.ok("a sticker reaches its agent as words: its emoji (FIN-1294)", sticker["output"]["relayed"] == true && stuck, json!({ "run": sticker, "sent": tg.sent() }));
    telegram_files(s, api, c, &tg, &name, (&deliver, HOOK, PAUL), wake)?;
    // set up as its page did before its setup moved to Settings: a release
    // later, it works as it did, and Settings shows it and reconnects it
    // (FIN-393, telegram_settings.rs)
    let settings = super::telegram_settings::Connector { owner: c.owner, owner_id: c.owner_id, agent: c.agent, identity: c.identity, tg: &tg, token: TOKEN, wake };
    super::telegram_settings::after_a_release(s, api, &settings, &name, HOOK)?;
    // its words before a tool call stay in the chat; a reply's file, which
    // its agent (a viewer there) uploads as the connector's own agent, is
    // the chat's, and goes to Telegram after its words (FIN-1279)
    deliver(Telegram::message(12, PAUL, "Paul", "tool please"), Some(HOOK))?;
    let tooled = s.eventually(wake, || sent("tool please").is_some());
    s.ok("its agent's interim words are not sent to Telegram, its answer is", tooled && sent("Let me look.").is_none(), json!(tg.sent()));
    deliver(Telegram::message(13, PAUL, "Paul", "draw me something"), Some(HOOK))?;
    let drawing = || tg.uploads().into_iter().find(|u| u.name.as_deref() == Some("drawing.txt"));
    let uploaded = s.eventually(wake, || drawing().is_some());
    let drawn = agent_replies(&records(api, c.owner, &name, "chat"), c.identity).into_iter().find(|r| r["body"]["attachments"][0]["sha256"].is_string()).unwrap_or_default();
    let blob = api.signed(c.owner, "GET", &format!("/api/f/{name}/blobs/{}", drawn["body"]["attachments"][0]["sha256"].as_str().unwrap_or("")), None)?;
    let up = drawing();
    s.ok(
        "its agent's reply's file is in the connector's chat (its agent, a viewer there, uploads it), and reaches Telegram after its words as a Bot API upload: a document, its name and type kept, its bytes the chat's blob's, sent with their length (FIN-1279)",
        uploaded
            && blob.status == 200
            && blob.text.contains("a drawing for")
            && sent("draw me something").is_some()
            && up.as_ref().is_some_and(|u| u.method == "sendDocument" && u.chat_id == PAUL.to_string() && u.field == "document" && u.content_type.as_deref() == Some("text/plain") && u.bytes == blob.bytes && u.with_length)
            && !tg.sent().iter().any(|m| m["text"].as_str().is_some_and(|t| ["didn't come through here", "a Telegram bot can send", "too big for Telegram", "open the chat to see it"].iter().any(|said| t.contains(said))))
            && !drawn["body"]["text"].as_str().unwrap_or("").contains("could not be attached"),
        json!({ "sent": tg.sent(), "upload": up.map(|u| json!({ "method": u.method, "chat_id": u.chat_id, "field": u.field, "name": u.name, "type": u.content_type, "bytes": String::from_utf8_lossy(&u.bytes), "with_length": u.with_length })), "reply": drawn, "blob": blob.status }),
    );
    // a reply's spoken MP3 (Hermes' `text_to_speech` default) goes as
    // audio, as Hermes' own Telegram adapter sends it; only Ogg Opus is a
    // voice message (FIN-1293)
    deliver(Telegram::message(19, PAUL, "Paul", "speak to me"), Some(HOOK))?;
    let speech = || tg.uploads().into_iter().find(|u| u.name.as_deref() == Some("speech.mp3"));
    let spoken = s.eventually(wake, || speech().is_some());
    let said = agent_replies(&records(api, c.owner, &name, "chat"), c.identity).into_iter().find(|r| r["body"]["attachments"][0]["name"] == "speech.mp3").unwrap_or_default();
    let blob = api.signed(c.owner, "GET", &format!("/api/f/{name}/blobs/{}", said["body"]["attachments"][0]["sha256"].as_str().unwrap_or("")), None)?;
    let up = speech();
    s.ok(
        "its agent's spoken MP3 reaches Telegram as audio (`sendAudio`, as Hermes sends an MP3), its bytes the chat's blob, sent with its length (FIN-1293)",
        spoken
            && blob.status == 200
            && up.as_ref().is_some_and(|u| u.method == "sendAudio" && u.chat_id == PAUL.to_string() && u.field == "audio" && u.content_type.as_deref() == Some("audio/mpeg") && u.bytes == blob.bytes && u.with_length)
            && sent("speak to me").is_some(),
        json!({ "upload": up.map(|u| json!({ "method": u.method, "field": u.field, "name": u.name, "type": u.content_type, "bytes": u.bytes.len(), "with_length": u.with_length })), "blob": blob.status, "reply": said }),
    );
    // its owner unlinks it while a reply's file is read for its upload (the
    // lever stands in for R2's read, the step's last wait): its door, read
    // again in the turn the request would go, is closed, and nothing goes
    let lever = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "unlink-while-read", "times": 1 })))?;
    anyhow::ensure!(lever.status == 200, "the unlink-while-read lever: {lever}");
    let drawings = || agent_replies(&records(api, c.owner, &name, "chat"), c.identity).into_iter().filter(|r| r["body"]["attachments"][0]["sha256"].is_string()).count();
    let drawn_before = drawings();
    deliver(Telegram::message(18, PAUL, "Paul", "draw me something"), Some(HOOK))?;
    let unbound = s.eventually(wake, || api.signed(c.owner, "GET", &format!("/api/f/{name}/door"), None).is_ok_and(|r| r.status == 200 && r.body["bound"].is_null()));
    let mirrors = || ["queued", "running"].iter().map(|st| super::jobs::runs(api, c.owner, &name, &format!("&op=mirror&status={st}")).len()).sum::<usize>();
    let settled = unbound && s.eventually(wake, || mirrors() == 0);
    let uploads: Vec<String> = tg.uploads().into_iter().filter_map(|u| u.name).collect();
    s.ok(
        "unlinked while its reply's file is read for Telegram, the upload is refused in the turn it would go: nothing more of it reaches Telegram (FIN-1279)",
        settled && drawings() == drawn_before + 1 && uploads.iter().filter(|n| *n == "drawing.txt").count() == 1,
        json!({ "unbound": unbound, "settled": settled, "drawings": [drawn_before, drawings()], "uploads": uploads, "mirrors": super::jobs::runs(api, c.owner, &name, "&op=mirror").iter().take(4).map(|r| json!({ "id": r["id"], "status": r["status"], "error": r["error"] })).collect::<Vec<_>>() }),
    );
    let r = api.signed(c.owner, "POST", &format!("/api/f/{name}/door"), Some(&json!({ "act": "link", "agent": c.agent })))?;
    anyhow::ensure!(r.status == 200, "linked again, for what follows: {r}");
    // while its agent works on a message from Telegram (a slow tool call),
    // Telegram shows the bot typing, and no longer once its answer went
    let relay = ran(&deliver(Telegram::message(14, PAUL, "Paul", "tool please, slowly"), Some(HOOK))?);
    let answered = s.eventually(wake, || sent("tool please, slowly").is_some());
    let typing = super::jobs::settle(api, c.owner, &name, relay["output"]["typing"].as_i64().unwrap_or(0), &["succeeded", "held"], wake);
    let answer = tg.sent().iter().position(|m| m["chat_id"] == PAUL && m["text"].as_str().is_some_and(|t| t.contains("tool please, slowly")));
    let actions: Vec<Value> = tg.actions().into_iter().filter(|a| a["chat_id"] == PAUL).collect();
    s.ok(
        "its agent working on a message from Telegram shows the bot typing there until its answer goes, and not after",
        answered
            && typing["status"] == "succeeded"
            && typing["output"]["why"] == "answered"
            && answer.is_some_and(|at| actions.iter().any(|a| a["after"] == at) && actions.iter().all(|a| a["action"] == "typing" && a["after"].as_u64().is_some_and(|n| n <= at as u64))),
        json!({ "relay": relay, "typing": typing, "answer": answer, "actions": actions, "sent": tg.sent() }),
    );
    telegram_questions(s, api, c, &tg, &name, (&deliver, HOOK, PAUL), wake)?;
    telegram_upgrade(s, api, c, &tg, &name, (&deliver, HOOK, PAUL), wake)?;
    telegram_turn_status(s, api, c, &tg, &name, (&deliver, HOOK, PAUL), wake)?;

    // only its owner edits it: the agent, acting for its owner, sets none of
    // its secrets (it would know the webhook's and forge a delivery), writes
    // it no page (one its owner opened would run as them), gets no token to
    // push its code (a code swap would rewrite its pairing)
    let mut pokes = 0;
    for (n, what) in [(430, "secret"), (431, "files"), (432, "token"), (433, "seen"), (434, "propose")] {
        let said = fetched(s, n, &format!("door poke {name} {what}"))?;
        pokes += 1;
        s.ok(&format!("the agent, acting for its owner, is refused an editor's {what} on its owner's connector"), said.starts_with("door refused: 403"), &said);
    }
    // nor shares it, as it shares its owner's other fragments (Paul,
    // 2026-10-04): a share link would show its chat, Telegram's words
    // included, to whoever holds it
    for (n, what) in [(436, "visibility"), (437, "invite"), (438, "rotate")] {
        let said = fetched(s, n, &format!("door poke {name} {what}"))?;
        pokes += 1;
        s.ok(&format!("the agent, acting for its owner, is refused the sharer's {what} on its owner's connector"), said.starts_with("door refused: 403") && said.contains("shares a connector"), &said);
    }
    let said = fetched(s, 439, &format!("door poke {name} status"))?;
    pokes += 1;
    s.ok("the agent, acting for its owner, is shown no share link of its owner's connector", said == "door poked status", &said);
    // on another fragment of its owner's, no connector, it still shares
    // for them
    let plain = s.named(api, c.owner, "plain")?;
    s.create(api, c.owner, &plain)?;
    let r = api.signed(c.owner, "PUT", &format!("/api/f/{plain}/members/{}", c.identity), Some(&json!({ "role": "viewer" })))?;
    anyhow::ensure!(r.status == 200, "the agent a viewer of its owner's fragment: {r}");
    let mut shared = vec![];
    for (n, what) in [(440, "visibility"), (441, "invite"), (442, "rotate"), (443, "status")] {
        shared.push(fetched(s, n, &format!("door poke {plain} {what}"))?);
        pokes += 1;
    }
    s.ok(
        "on its owner's other fragment, no connector, the agent acting for them sets its visibility, invites, renews its share link and is shown it",
        shared[..2] == ["door poked visibility", "door poked invite"] && shared[2..] == ["door poked rotate, its share link shown", "door poked status, its share link shown"],
        json!(shared),
    );
    // unnamed (its computer naming no one), its egress signs it as itself
    // there, never for its owner: sharing is its owner's by its word alone
    let unnamed = fetched(s, 444, &format!("door poke {plain} visibility itself"))?;
    pokes += 1;
    s.ok("unnamed, the agent shares nothing of its owner's, even with no one else's turn open: its visibility refused, as itself a viewer", unnamed.starts_with("door refused: 403"), &unnamed);
    // nor, as itself, a viewer of it; and no one is made more than a viewer
    // of a connector, so its members list says the role that counts
    let made_editor = api.signed(c.owner, "PUT", &format!("/api/f/{name}/members/{}", c.identity), Some(&json!({ "role": "editor" })))?;
    let said = fetched(s, 435, &format!("door poke {name} secret itself"))?;
    pokes += 1;
    s.ok(
        "no one is made an editor of a connector, and its agent, as itself, is refused its secrets too",
        made_editor.status == 400 && made_editor.text.contains("no editor but its owner") && role_of(c.identity) == Some(json!("viewer")) && said.starts_with("door refused: 403"),
        format!("{made_editor} {said}"),
    );

    // its owner rotates the webhook's secret: the old one takes nothing
    let r = api.signed(c.owner, "PUT", &format!("/api/f/{name}/secrets/TELEGRAM_WEBHOOK_SECRET"), Some(&json!({ "value": HOOK2, "hosts": ["127.0.0.1"] })))?;
    let old = deliver(Telegram::message(21, PAUL, "Paul", "with the old secret"), Some(HOOK))?;
    let new = ran(&deliver(Telegram::message(22, PAUL, "Paul", "with the new secret"), Some(HOOK2))?);
    s.ok("its owner rotates the webhook's secret: the old one is refused, the new one taken", r.status == 200 && old.status == 403 && new["output"]["relayed"] == true, json!({ "old": old.status, "new": new }));

    // the deployment turns Telegram off (here the test lever's stand-in, on
    // this connector): what comes is published nowhere, nothing is sent
    let policy = |p: Value| api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "connectors", "policy": p })));
    anyhow::ensure!(policy(json!([{ "id": "simplex" }]))?.status == 200, "the connectors lever");
    let before = tg.sent().len();
    let off = ran(&deliver(Telegram::message(20, PAUL, "Paul", "while it is off"), Some(HOOK2))?);
    let published = records(api, c.owner, &name, "chat").iter().any(|r| r["body"]["text"] == "while it is off");
    s.ok("with Telegram off, its owner's message is published nowhere and nothing is sent", off["output"]["ignored"] == "not linked" && !published && tg.sent().len() == before, json!({ "run": off, "sent": tg.sent() }));
    let off_doors = doors();
    s.ok("with Telegram off, no row of its members says a door", off_doors == Some(vec![]), json!(off_doors));
    anyhow::ensure!(policy(Value::Null)?.status == 200, "the connectors lever");
    // on again, it works as it did, set up by no one again: its binding was
    // kept while off (cell/src/doors.rs `open_binding`; FIN-1289)
    let back = ran(&deliver(Telegram::message(23, PAUL, "Paul", "back on, as before"), Some(HOOK2))?);
    let relayed = records(api, c.owner, &name, "chat").into_iter().find(|r| r["body"]["text"] == "back on, as before").unwrap_or_default();
    let back_doors = doors();
    let answered = s.eventually(wake, || sent("back on, as before").is_some());
    s.ok(
        "Telegram on again, the chat set up before works as it did, with nothing set up again: its owner's message is published to their agent through its door, its members list says the door again, and the reply goes back to Telegram",
        back["output"]["relayed"] == true && relayed["body"]["relayed"]["via"] == "telegram" && back_doors == telegram_door && answered,
        json!({ "run": back, "record": relayed, "doors": back_doors, "sent": tg.sent() }),
    );

    // unlinked from its page (its owner's session there): the door is shut
    // at once, and Telegram is told; its agent stays a viewer of its chat,
    // and what it says there goes nowhere else
    let session = api.sign_in(&Api::email_of(c.owner))?;
    let site = format!("fragment_site={}", super::signin::site_cookie(api, &session, &name)?);
    let page = |method: &'static str, body: Option<Value>| {
        api.call(Call { method, url: api.site_url(&name, "__door"), body: body.map(|b| b.to_string().into_bytes()), content_type: Some("application/json"), cookie: Some(site.clone()), ..Call::default() })
    };
    let unlinked = page("POST", Some(json!({ "act": "unlink" })))?;
    let seen = page("GET", None)?;
    let after = ran(&deliver(Telegram::message(7, PAUL, "Paul", "after the unlink"), Some(HOOK2))?);
    let published = records(api, c.owner, &name, "chat").iter().any(|r| r["body"]["text"] == "after the unlink");
    s.ok(
        "unlinked from its page, its owner's next message is published nowhere, and Telegram is told so",
        unlinked.status == 200 && seen.body["bound"].is_null() && after["output"]["ignored"] == "not linked" && !published && sent("This chat isn't linked to your agent.").is_some(),
        json!({ "unlink": unlinked.body, "bound": seen.body, "run": after, "sent": tg.sent() }),
    );
    let unlinked_doors = doors();
    s.ok("unlinked, no row of its members says a door, its agent's (still a viewer) included", unlinked_doors == Some(vec![]), json!(unlinked_doors));
    let typed = api.signed(c.owner, "POST", &format!("/api/f/{name}/channels/chat"), Some(&json!({ "id": "typed-after-unlink", "body": { "text": "typed after the unlink" } })))?;
    let answered = s.eventually(wake, || agent_replies(&records(api, c.owner, &name, "chat"), c.identity).iter().any(|r| r["body"]["text"].as_str().is_some_and(|t| t.contains("typed after the unlink"))));
    s.ok(
        "its agent, still a viewer there, answers on the web, and nothing goes to Telegram",
        typed.status == 200 && role_of(c.identity) == Some(json!("viewer")) && answered && sent("typed after the unlink").is_none(),
        json!({ "role": role_of(c.identity), "sent": tg.sent() }),
    );

    // its own template deployed again (a title its owner gave it) is still
    // the connector: its secrets stay
    let secrets = || -> Vec<String> {
        let r = api.signed(c.owner, "GET", &format!("/api/f/{name}/secrets"), None).ok();
        r.and_then(|r| r.body["secrets"].as_array().map(|a| a.iter().filter_map(|s| s["name"].as_str().map(str::to_string)).collect())).unwrap_or_default()
    };
    let installed = |s: &Suite, tip: &str| s.eventually(wake, || api.status(c.owner, &name).is_ok_and(|r| r.body["code"]["sha"] == tip));
    let ours = ["TELEGRAM_BOT_TOKEN", "TELEGRAM_WEBHOOK_SECRET"];
    s.commit(&made.body, &[("fragment.json", Some(br#"{"template":"telegram","meta":{"title":"My Telegram"}}"#.as_slice()))]);
    let tip = s.deploy(&made.body);
    let again = installed(s, &tip);
    s.ok("its own template deployed again is still the connector, its secrets kept", again && secrets() == ours, json!({ "installed": again, "secrets": secrets() }));

    // a fork lets its binding go for good, and its secrets (Paul,
    // 2026-10-31: the new code, and its editors, send none of them): its own
    // code, then the template again, and it is no door, with none back
    let r = api.signed(c.owner, "POST", &format!("/api/f/{name}/door"), Some(&json!({ "act": "link", "agent": c.agent })))?;
    anyhow::ensure!(r.status == 200, "bound again: {r}");
    let rebound = doors();
    s.ok("bound again, its agent's row says its door again", rebound == telegram_door, json!(rebound));
    let own = br#"import { DurableObject } from "cloudflare:workers";
export class App extends DurableObject { noop() { return {}; } }
"#;
    s.commit(&made.body, &[("fragment.json", Some(br#"{"operations":{"noop":{"kind":"mutation"}}}"#.as_slice())), ("app.mjs", Some(own.as_slice()))]);
    let tip = s.deploy(&made.body);
    let forked = installed(s, &tip);
    let unmade = s.eventually(wake, || api.signed(c.owner, "GET", &format!("/api/f/{name}/door"), None).is_ok_and(|r| r.body["bound"].is_null()));
    let event = events(api, c.owner, &name).into_iter().find(|e| e["kind"] == "door.unmade");
    s.ok(
        "a fork unmakes it and removes its secrets, its event naming them",
        forked && unmade && secrets().is_empty() && event.as_ref().is_some_and(|e| e["data"]["secrets"] == json!(ours)),
        json!({ "secrets": secrets(), "event": event }),
    );
    let unmade_doors = doors();
    s.ok("unmade by a fork, no row of its members says a door", unmade_doors == Some(vec![]), json!(unmade_doors));
    s.commit(&made.body, &[("fragment.json", Some(br#"{"template":"telegram"}"#.as_slice())), ("app.mjs", None)]);
    let tip = s.deploy(&made.body);
    let back = installed(s, &tip);
    // its webhook's secret gone, its inbox takes no delivery at all, the
    // old secret's or none (403), so nothing comes to publish
    let r = api.signed(c.owner, "POST", &format!("/api/f/{name}/door"), Some(&json!({ "act": "link", "agent": c.agent })))?;
    let later = deliver(Telegram::message(30, PAUL, "Paul", "after the fork"), Some(HOOK2))?;
    let published = records(api, c.owner, &name, "chat").iter().any(|r| r["body"]["text"] == "after the fork");
    s.ok(
        "with its template again it is no door, and its secrets do not come back: its inbox takes no delivery, nothing published",
        back && r.status == 403 && r.text.contains("is no connector") && later.status == 403 && later.text.contains("bad inbox secret") && !published && secrets().is_empty(),
        json!({ "bind": r.body, "delivery": later.status, "secrets": secrets() }),
    );
    let back_doors = doors();
    s.ok("with its template again, still no row says a door", back_doors == Some(vec![]), json!(back_doors));
    // its agent, with no Telegram chat now, set up from Settings (FIN-393):
    // this chat, no door for good since its fork, deleted first, so its
    // agent has no Telegram chat at all, and Settings' shots show only what
    // Set up makes
    let gone = api.signed(c.owner, "DELETE", &format!("/api/f/{name}"), None)?;
    anyhow::ensure!(matches!(gone.status, 200 | 204), "the forked connector deleted: {gone}");
    super::telegram_settings::from_settings(s, api, &settings, "telegram-settings")?;
    Ok(pokes)
}

/// The XFTP relay (fragment_core::relay), through the stub's `relay`
/// commands: a host it does not carry is refused before anything is
/// opened, and an app's answer that carries the relay's own headers (an
/// open proxy's way in, were they believed) comes back through the
/// computer's egress as itself, stripped of them, never piped (the
/// coordinator's review of #611). The replies it adds.
fn relay_checks(s: &mut Suite, api: &Api, owner: &crate::Keys, fetched: &dyn Fn(&Suite, u32, &str) -> Result<String>) -> Result<usize> {
    let refused = fetched(s, 420, "relay to example.com")?;
    s.ok("a relay to a host it does not carry is refused (403), before anything is opened", refused.starts_with("relay refused") && refused.contains("403"), &refused);
    let (name, _) = super::author::chat(s, api, owner, "relayforge")?;
    let plain = api.page(&name, "forged", None)?;
    s.ok(
        "an app's own route answers with whatever headers it likes, the relay's among them (so the egress's guard is tested, not assumed)",
        plain.status == 200 && plain.header("x-fragment-relay-host") == "example.com",
        json!({ "status": plain.status, "host": plain.header("x-fragment-relay-host") }),
    );
    let forged = fetched(s, 421, &format!("relay forged /f/{name}/forged"))?;
    s.ok(
        "that answer, asked through the computer's egress as an upgrade, comes back as itself (200, its body), every relay header stripped: never piped to the host it names",
        forged == "relay answered 200, its headers 0: an app's own answer",
        &forged,
    );
    Ok(2)
}

/// An agent's door (fragment_core::door; Paul's design of 2026-10-23),
/// through the stub's `door` commands, which do what the bridge's SimpleX
/// does: a link starts only from its owner's ticket, which the platform
/// signs as the agent fragment's key for this computer and the bridge
/// checks, and redeems once with the door's key; the platform takes a
/// relayed record (one that speaks for the owner) only signed by that
/// door's key, never by the agent's own, which signs every request its
/// tools make; the owner's unlink closes the door at once. The replies it
/// adds.
fn door_checks(s: &mut Suite, api: &Api, c: &Doors, fetched: &dyn Fn(&Suite, u32, &str) -> Result<String>, wake: Duration) -> Result<usize> {
    let path = format!("/api/computers/{}/agents/{}/door", c.id, c.agent);
    let ticket = |who: &crate::Keys, act: &str| api.signed(who, "POST", &path, Some(&json!({ "door": "simplex", "act": act })));
    let r = ticket(c.stranger, "link")?;
    s.ok("no one but its owner is given a ticket to the agent's door", r.status == 404, &r);
    // an agent fragment takes no link and no invite (FIN-544); one its
    // link opens from before that (a lever leaves it so) is given no door
    // (FIN-352); members only again, it is
    let visibility = |v: &str| api.signed(c.owner, "PUT", &format!("/api/f/{}/visibility", c.agent), Some(&json!({ "visibility": v })));
    let refused = visibility("link")?;
    let outsider = format!("door-outsider-{}@e2e.test", &crate::Keys::generate().pubkey_hex()[..8]);
    let invited = api.signed(c.owner, "POST", &format!("/api/f/{}/invites", c.agent), Some(&json!({ "email": outsider, "role": "viewer" })))?;
    let linked = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": c.agent, "op": "legacy-visibility", "visibility": "link" })))?;
    let shared = ticket(c.owner, "link")?;
    let narrowed = visibility("members")?;
    let named = ticket(c.owner, "link")?;
    s.ok(
        "an agent fragment takes no link and no invite (403); one its link opens from before is given no link ticket to a door (403 unshare_first); members only again, it is",
        refused.status == 403 && invited.status == 403 && linked.status == 200 && shared.status == 403 && shared.body["reason"] == "unshare_first" && narrowed.status == 200 && named.status == 200,
        json!({ "refused": refused.body, "invited": invited.body, "linked": linked.status, "ticket": shared.body, "narrowed": narrowed.status, "named": named.status }),
    );
    let t = ticket(c.owner, "link")?;
    let key = fragment_core::npub::parse(c.identity).unwrap_or_default();
    let read = serde_json::from_value::<fragment_core::door::Ticket>(t.body.clone()).ok().filter(fragment_core::door::Ticket::well_formed);
    let signed = read.as_ref().is_some_and(|x| fragment_nip98::verify_digest(&key, &x.digest(), &x.sig));
    let within = read.as_ref().is_some_and(|x| (x.exp - now_ms() - fragment_core::door::TICKET_MS).abs() < 60_000);
    s.ok(
        "its owner's link ticket is for that agent on this computer, for ten minutes, signed by the agent fragment's own key",
        t.status == 200 && t.body["act"] == "link" && t.body["agent"] == c.agent && t.body["computer"] == c.id && signed && within,
        &t,
    );
    let r = api.signed(c.owner, "POST", &path, Some(&json!({ "door": "signal", "act": "link" })))?;
    s.ok("a door the deployment's connectors do not name is refused its link ticket, by the platform", r.status == 403 && r.text.contains("does not allow"), &r);
    let r = api.signed(c.owner, "POST", &path, Some(&json!({ "door": "signal", "act": "unlink" })))?;
    s.ok("and may still be unlinked: an owner closes a door the deployment no longer allows", r.status == 200 && r.body["act"] == "unlink", &r);
    let r = api.signed(c.owner, "POST", &path, Some(&json!({ "door": "../simplex", "act": "link" })))?;
    s.ok("a door that is no connector's id is 400", r.status == 400, &r);
    let forged = fetched(s, 400, "door forge yes, go ahead")?;
    s.ok(
        "a record that relays its owner with no door's signature, posted with the agent's own key, is refused: never its owner's",
        forged.starts_with("door refused: 403") && forged.contains("relayed record"),
        &forged,
    );
    let shut = fetched(s, 401, "door other before any link")?;
    s.ok("one signed by a key that is no open door's is refused", shut.starts_with("door refused: 403"), &shut);
    // the ticket above is no longer the latest: the platform takes only the
    // link its owner started last, though the image's own check passes it
    let latest = ticket(c.owner, "link")?;
    let stale = fetched(s, 407, &format!("door link {}", t.body))?;
    s.ok(
        "a second link ticket makes the first unredeemable at the platform (its signature, agent, computer and time all good)",
        latest.status == 200 && stale.starts_with("door refused: 403") && stale.contains("its owner started last"),
        json!({ "latest": latest.status, "stale": stale }),
    );
    let t = latest;
    let linked = fetched(s, 402, &format!("door link {}", t.body))?;
    s.ok("the computer checks the ticket as the bridge does (the agent's key, this computer), and redeems it with a door key it made", linked == "door linked", &linked);
    let again = fetched(s, 403, &format!("door link {}", t.body))?;
    s.ok("the same ticket again is refused: a replay redeems nothing", again.starts_with("door refused: 403"), &again);
    let said = fetched(s, 404, "door say hi from my phone")?;
    let recs = records(api, c.owner, c.chat, "chat");
    let relayed = recs.iter().find(|r| r["principal"] == c.identity && r["body"]["text"] == "hi from my phone").cloned().unwrap_or_default();
    s.ok(
        "a record its door's key signs is taken: the agent's post on the chat, relaying its owner, signed",
        said.starts_with("door said ") && relayed["body"]["relayed"]["via"] == "simplex" && relayed["body"]["relayed"]["for"] == c.owner_id && relayed["body"]["relayed"]["sig"].is_string(),
        json!({ "said": said, "record": relayed }),
    );
    // its owner's words, as theirs: the agent answers them as its owner's
    // message, though no SimpleX core runs on the stub (the bridge takes a
    // relayed record the platform took, linked here or not)
    let echo = |text: &str| agent_replies(&records(api, c.owner, c.chat, "chat"), c.identity).into_iter().find(|r| r["body"]["text"].as_str().is_some_and(|t| t.starts_with("echo: ") && t.ends_with(&format!("] {text}"))));
    let answered = s.eventually(wake, || echo("hi from my phone").is_some());
    let turn = echo("hi from my phone").map(|r| r["body"]["turn"].clone()).unwrap_or_default();
    let start = records(api, c.owner, c.chat, "work").into_iter().find(|r| r["body"]["kind"] == "turn.start" && r["body"]["turn"] == turn).unwrap_or_default();
    s.ok("its agent answers it as its owner's message, with no SimpleX core on its computer", answered && start["body"]["asker"] == c.owner_id, json!({ "turn.start": start }));
    let other = fetched(s, 405, "door other signed by another key")?;
    s.ok("with its door open, one signed by any other key is still refused", other.starts_with("door refused: 403"), &other);
    door_into_theirs(s, api, c, wake)?;
    let pending = ticket(c.owner, "link")?;
    let still = fetched(s, 408, "door say while a new link waits")?;
    let heard = s.eventually(wake, || echo("while a new link waits").is_some());
    s.ok("a door live before stays open while its owner starts another link, until that one is redeemed", pending.status == 200 && still.starts_with("door said ") && heard, json!({ "pending": pending.status, "said": still }));
    // the deployment turns SimpleX off (its `connectors` without it: here
    // the test lever's stand-in, on this agent's fragment alone): no link,
    // no ticket made before redeemed, nothing the door open before signs
    // taken; its owner still unlinks
    let policy = |p: Value| api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": c.agent, "op": "connectors", "policy": p })));
    let r = policy(json!([]))?;
    anyhow::ensure!(r.status == 200, "the connectors lever: {r}");
    let r = ticket(c.owner, "link")?;
    s.ok("with SimpleX off, its owner is given no link ticket", r.status == 403 && r.text.contains("does not allow"), &r);
    let stale = fetched(s, 410, &format!("door link {}", pending.body))?;
    s.ok("a link ticket its owner was given before it went off redeems nothing", stale.starts_with("door refused: 403") && stale.contains("does not allow"), &stale);
    let off = fetched(s, 411, "door say once it is off")?;
    s.ok("what the door linked before signs is refused once it is off", off.starts_with("door refused: 403") && off.contains("does not allow"), &off);
    let r = ticket(c.owner, "unlink")?;
    s.ok("its owner's unlink ticket, SimpleX off", r.status == 200 && r.body["act"] == "unlink" && r.body["agent"] == c.agent, &r);
    let closed = fetched(s, 406, "door say after the unlink")?;
    s.ok("unlinked, the door is closed at once: what its key signs is refused", closed.starts_with("door refused: 403"), &closed);
    let r = policy(Value::Null)?;
    anyhow::ensure!(r.status == 200, "the connectors lever: {r}");
    let r = ticket(c.owner, "link")?;
    s.ok("SimpleX on again, its owner is given a link ticket", r.status == 200 && r.body["act"] == "link", &r);
    // a hosted door (cell/src/doors.rs): only its owner, in person, binds a
    // fragment running the connector's template named for the door
    let bind = |who: &crate::Keys, body: Value| api.signed(who, "POST", &format!("/api/f/{}/door", c.chat), Some(&body));
    let r = bind(c.stranger, json!({ "act": "link", "agent": c.agent }))?;
    s.ok("no one but its owner binds a fragment as their agent's door", matches!(r.status, 403 | 404), &r);
    let r = bind(c.owner, json!({ "act": "link", "agent": c.agent }))?;
    s.ok("a fragment not made from a connector's template (this chat, its own code) is no door", r.status == 403 && r.text.contains("is no connector"), &r);
    let r = bind(c.owner, json!({ "act": "open", "agent": c.agent }))?;
    s.ok("a binding's act is link or unlink", r.status == 400, &r);
    let r = bind(c.owner, json!({ "act": "unlink" }))?;
    s.ok("its owner's unlink of a fragment bound as no door is no error", r.status == 200 && r.body["ok"] == true, &r);
    let agent = fetched(s, 409, &format!("door bind {}", c.chat))?;
    s.ok("the agent binds no fragment as its own door, acting for its owner", agent.starts_with("door refused: 403") && agent.contains("in person"), &agent);
    // two of them its owner's words, each answered
    Ok(14)
}

/// A door signs a fragment's name, not its life (`door::lands_in_owners`):
/// a chat someone else owns, as a name its owner deleted and a stranger
/// made again is, takes no record the door signs there, though its
/// signature, agent and `for` are all good. Its owner and agent are
/// members, its owner asks there; the agent's reply is the refusal.
fn door_into_theirs(s: &mut Suite, api: &Api, c: &Doors, wake: Duration) -> Result<()> {
    let theirs = s.named(api, c.stranger, "door-theirs")?;
    let made = s.create(api, c.stranger, &theirs)?;
    s.commit(&made, &[("fragment.json", Some(CHAT_JSON))]);
    s.deploy(&made);
    for who in [c.owner_id, c.identity] {
        let r = api.share(&theirs, who, "editor")?;
        anyhow::ensure!(r.status == 200, "{who} an editor of {theirs}: {r}");
    }
    let followed = s.eventually(wake, || {
        api.signed(c.stranger, "GET", &format!("/api/f/{theirs}/subscriptions"), None)
            .ok()
            .is_some_and(|r| r.body["subscriptions"].as_array().is_some_and(|l| l.iter().any(|x| x["wake"] == true && x["channel"] == "chat")))
    });
    anyhow::ensure!(followed, "its agent follows {theirs}");
    let r = api.signed(c.owner, "POST", &format!("/api/f/{theirs}/channels/chat"), Some(&json!({ "id": "m412", "body": { "text": "door say into their chat" } })))?;
    anyhow::ensure!(r.status == 200, "its owner's message there: {r}");
    let turn = turn_of(c.agent, &theirs, "chat", r.body["record"]["seq"].as_i64().unwrap_or(0));
    let chat = || records(api, c.stranger, &theirs, "chat");
    let reply = || agent_replies(&chat(), c.identity).into_iter().find(|r| r["body"]["turn"] == turn.as_str());
    s.eventually(wake, || reply().is_some());
    let said = reply().and_then(|r| r["body"]["text"].as_str().map(str::to_string)).unwrap_or_default();
    let taken: Vec<Value> = chat().into_iter().filter(|r| r["body"]["relayed"].is_object()).collect();
    s.ok(
        "a chat someone else owns (a name its owner deleted, made again by a stranger), its owner and agent in it, takes no record its door signs there (403), and keeps none",
        said.starts_with("door refused: 403") && said.contains("owner owns") && taken.is_empty(),
        json!({ "said": said, "taken": taken }),
    );
    let r = api.signed(c.stranger, "DELETE", &format!("/api/f/{theirs}"), None)?;
    anyhow::ensure!(r.status == 200, "{theirs} deleted: {r}");
    Ok(())
}

/// A 40 MB file its agent syncs from its computer (FIN-405): `fragment
/// sync` on the guest (the stub's `sync`), into an app its owner made it an
/// editor of. Its bytes are a blob, streamed through the egress's `PUT
/// …/blobs/{sha256}` (past the 32 MiB the egress reads whole: 413 before),
/// its pointer in git. One reply.
fn large_sync_through_egress(s: &mut Suite, api: &Api, owner: &crate::Keys, identity: &str, fetched: &dyn Fn(&Suite, u32, &str) -> Result<String>) -> Result<usize> {
    let r = api.signed(owner, "POST", "/api/fragments", Some(&json!({ "label": "bigsync", "template": "blank", "title": "Big sync" })))?;
    anyhow::ensure!(r.status == 200, "the app it syncs into: {r}");
    let name = r.body["name"].as_str().unwrap_or("").to_string();
    let joined = api.signed(owner, "PUT", &format!("/api/f/{name}/members/{identity}"), Some(&json!({ "role": "editor" })))?;
    anyhow::ensure!(joined.status == 200, "its agent, an editor of it: {joined}");
    let size = 40 * 1024 * 1024;
    let said = fetched(s, 89, &format!("sync {name} 40"))?;
    let sha = said.strip_prefix("synced ").and_then(|r| r.split_whitespace().next()).unwrap_or("").to_string();
    let files = api.signed(owner, "GET", &format!("/api/f/{name}/files"), None)?;
    let listed = files.body["files"].as_array().and_then(|a| a.iter().find(|f| f["path"] == "big.bin").cloned()).unwrap_or(Value::Null);
    let blob = api.signed(owner, "GET", &format!("/api/f/{name}/blobs/{sha}"), None)?;
    s.ok(
        "a 40 MB file its agent syncs from its computer streams through its egress: its bytes the app's blob, its pointer in git",
        said == format!("synced {sha} {size}") && listed["blob"] == true && listed["sha256"] == sha.as_str() && listed["size"] == size && blob.status == 200 && fragment_core::blob::sha256_hex(&blob.bytes) == sha,
        json!({ "said": said, "listed": listed, "blob": blob.status, "bytes": blob.bytes.len() }),
    );
    let r = api.signed(owner, "DELETE", &format!("/api/f/{name}"), None)?;
    anyhow::ensure!(r.status == 200, "{name} deleted: {r}");
    Ok(1)
}

/// The route's models by their ids, through the intercept (Paul,
/// 2026-10-16: "be able to run `/model` with hermes and see the real
/// model"): `GET /v1/models` lists the ids the route takes, naming no agent
/// (as Hermes' `/model` asks it), and they are the ids the guest's view
/// names by the route's names (`GET /api/computer`'s `models`); a call
/// naming one runs on it, metered to the agent's owner; one no slot runs is
/// refused, naming them, nothing reserved or sent. The replies it adds.
/// A local fleet's code.storage is at the machine's loopback, which the
/// guest's container cannot reach (its loopback is its own): the guest
/// reaches it through its egress at `codestorage.fragment.internal`, as an
/// agent's `fragment sync` and `deploy` do, with the token it was minted
/// and nothing of the egress's (docs/computers.md, "The fragment API").
/// Six replies: code.storage access and token-route boundaries.
fn codestorage_through_egress(s: &mut Suite, api: &Api, owner: &crate::Keys, agent: &Value, fetched: &dyn Fn(&Suite, u32, &str) -> Result<String>) -> Result<usize> {
    let name = agent["name"].as_str().expect("the agent's name");
    let r = api.signed(owner, "GET", &format!("/api/f/{name}/storage-token"), None)?;
    let (token, repo) = (r.body["token"].as_str().unwrap_or_default(), r.body["repo"].as_str().unwrap_or_default());
    s.ok("(its owner mints a storage token for the agent's fragment, naming the fake at its loopback address)", r.status == 200 && r.body["api"].as_str().is_some_and(|a| a.starts_with("http://127.0.0.1:")), &r);
    let branch = format!("http://{}/api/repos/{repo}/branch?name=main", fragment_core::codestorage::GUEST_HOST);
    let said = fetched(s, 83, &format!("fetch {branch} with {token}"))?;
    s.ok("the guest reaches a local fleet's code.storage through its egress, with its token", said.starts_with("fetched 200") && said.contains("head_sha"), &said);
    let said = fetched(s, 84, &format!("fetch {branch} with not-a-token"))?;
    // a token that does not verify: the fake's 401, the service's (and
    // macrofiche's) 403 (macrofiche's contract, section 3)
    let refused = if s.store_levers() { "fetched 401" } else { "fetched 403" };
    s.ok("and with no token of its own, the egress adds none: code.storage refuses it", said.starts_with(refused), &said);
    // A channel and an application's route may both be named storage-token.
    // They must keep their own response bodies through the guest's egress.
    let manifest = br#"{"channels":{"tasks":{"read":"editor","post":"editor"},"storage-token":{"read":"editor","post":"editor"}}}"#;
    let app = br#"import { DurableObject } from "cloudflare:workers";
export class App extends DurableObject {
  fetch() { return new Response("application storage-token route"); }
}
"#;
    s.commit(agent, &[("fragment.json", Some(manifest)), ("app.mjs", Some(app))]);
    s.deploy(agent);
    let channel = format!("/api/f/{name}/channels/storage-token");
    let r = api.signed(owner, "POST", &channel, Some(&json!({ "id": "token-name", "body": { "text": "storage-token record" } })))?;
    anyhow::ensure!(r.status == 200, "the storage-token channel's fixture: {r}");
    for (n, endpoint) in [(85, "storage-token"), (86, "%73torage-token")] {
        let said = fetched(s, n, &format!("fetch http://api.fragment.internal/api/f/{name}/{endpoint} with {name} in x-fragment-agent"))?;
        s.ok(
            &format!("the guest still mints a storage token at {endpoint}"),
            said.starts_with("fetched 200:") && said.contains("\"token\":"),
            said.split(':').next().unwrap_or_default(),
        );
    }
    let said = fetched(s, 87, &format!("fetch http://api.fragment.internal{channel} with {name} in x-fragment-agent"))?;
    s.ok("a channel named storage-token keeps its records through the guest's egress", said.starts_with("fetched 200:") && said.contains("storage-token record"), &said);
    let said = fetched(s, 88, &format!("fetch http://api.fragment.internal/f/{name}/storage-token with {name} in x-fragment-agent"))?;
    s.ok("an application route named storage-token keeps its response through the guest's egress", said == "fetched 200: application storage-token route", &said);
    Ok(6)
}

fn intercept_takes_model_ids(s: &mut Suite, api: &Api, owner_id: &str, fetched: &dyn Fn(&Suite, u32, &str) -> Result<String>) -> Result<usize> {
    use fragment_core::models::{DEEPSEEK_FLASH, INKLING_SMALL, MEDIUM_MODEL};
    let said = fetched(s, 80, "models")?;
    let (listed, given) = said.strip_prefix("models: ").and_then(|r| r.split_once("; given: ")).unwrap_or_default();
    let given: Value = serde_json::from_str(given).unwrap_or(Value::Null);
    // each route as the guest reads it (FIN-1185): every one the node lists, in order, by its name, its model's and its fallback's ids, and the default
    let route = |name: &str, id: &str| json!({ "name": name, "id": id, "fallback": INKLING_SMALL });
    let choices = json!([route("cheap", DEEPSEEK_FLASH), route("medium", MEDIUM_MODEL), route(crate::THIRD_ROUTE, INKLING_SMALL)]);
    s.ok(
        "the intercept lists the route's models' ids (GET /v1/models, naming no agent, as Hermes' /model asks it), each once, and its guest reads every route its view lists (GET /api/computer's models), by its name, and the default",
        listed == format!("{DEEPSEEK_FLASH}, {MEDIUM_MODEL}, {INKLING_SMALL}") && given == json!({ "images": [], "choices": choices, "default": "cheap" }),
        &said,
    );
    let (calls, before) = (s.ai.calls().len(), quiet(api, owner_id, "aig:"));
    let said = fetched(s, 81, &format!("think on {MEDIUM_MODEL} hello by id"))?;
    let tried: Vec<String> = s.ai.calls()[calls..].iter().map(|c| c.model.clone()).collect();
    let metered = s.eventually(Duration::from_secs(20), || entries(api, owner_id, "aig:").len() == before + 1);
    let aig = entries(api, owner_id, "aig:");
    s.ok(
        "a call through the intercept naming a model by its id (GLM-5.3, the medium tier's) runs on it, charged to the agent's owner",
        said == "thought: echo: hello by id" && tried == [MEDIUM_MODEL] && metered && aig.iter().all(|e| charged(e).is_some()),
        json!({ "said": said, "tried": tried, "aig": aig.len() - before }),
    );
    let (calls, before) = (s.ai.calls().len(), quiet(api, owner_id, "aig:"));
    let said = fetched(s, 82, "think on gpt-4o hello")?;
    s.ok(
        "one naming a model no slot runs is refused (400), naming the ids it may, nothing charged or sent",
        said.starts_with("think failed: 400") && said.contains(MEDIUM_MODEL) && s.ai.calls().len() == calls && entries(api, owner_id, "aig:").len() == before,
        &said,
    );
    Ok(3)
}

/// An agent fragment deleted leaves its computer (cell ended.rs): no longer
/// in the computer's view (its owner's agents, a chat's @ roster, Settings),
/// nor counted in its cap, nor named by the registry for its fragment; the
/// computer keeps its other agents, and a delete, or the owner's unassign,
/// asked again changes nothing. `lead` is an agent it keeps running; `chat`
/// is the owner's, its share link `view` (whose `__people` names agents).
fn deleted_agent_leaves(s: &mut Suite, api: &Api, owner: &crate::Keys, id: &str, chat: &str, view: &str, lead: &str) -> Result<()> {
    let agents = || -> Vec<Value> {
        api.signed(owner, "GET", &format!("/api/computers/{id}"), None).ok().and_then(|r| r.body["agents"].as_array().cloned()).unwrap_or_default()
    };
    let runs = |agents: &[Value], identity: &str| agents.iter().any(|a| a["identity"] == identity);
    let ids = |agents: &[Value]| agents.iter().filter_map(|a| a["identity"].as_str().map(str::to_string)).collect::<Vec<_>>();
    let named = |identity: &str| -> Value {
        api.page(chat, &format!("__people?id={identity}&view={view}"), None).map(|r| r.body["profiles"][identity].clone()).unwrap_or(Value::Null)
    };
    let birch_name = s.named(api, owner, "birch")?;
    let birch = s.create(api, owner, &birch_name)?;
    s.commit(&birch, &[("fragment.json", Some(AGENT_JSON))]);
    s.deploy(&birch);
    members_only(api, owner, &birch_name)?;
    let r = api.signed(owner, "PUT", &format!("/api/computers/{id}/agents/{birch_name}"), Some(&json!({})))?;
    let birch_id = r.body["agents"].as_array().and_then(|a| a.iter().find(|x| x["fragment"] == birch_name.as_str())).and_then(|a| a["identity"].as_str()).unwrap_or("").to_string();
    let before = agents();
    let profile = named(&birch_id);
    s.ok(
        "an agent fragment assigned runs on its computer, beside its others, and the registry names its agent by it",
        r.status == 200 && runs(&before, &birch_id) && runs(&before, lead) && profile["kind"] == "agent" && profile["fragment"] == birch_name.as_str(),
        json!({ "assigned": r.status, "agents": before, "profile": profile }),
    );

    let r = api.signed(owner, "DELETE", &format!("/api/f/{birch_name}"), None)?;
    let left = s.eventually(Duration::from_secs(20), || !runs(&agents(), &birch_id));
    let after = agents();
    s.ok(
        "deleted, it leaves its computer: its view runs it no more, and runs its other agents as before",
        r.status == 200 && left && runs(&after, lead) && ids(&after) == ids(&before).into_iter().filter(|i| *i != birch_id).collect::<Vec<_>>(),
        json!({ "deleted": r.status, "before": before, "after": after }),
    );
    let forgotten = s.eventually(Duration::from_secs(20), || named(&birch_id)["fragment"].is_null());
    let profile = named(&birch_id);
    s.ok("and the registry names its agent by the fragment no more", forgotten && profile["kind"] == "agent" && profile["name"].is_null(), &profile);
    let (cleaned, last) = s.ended_cleaned(api, &birch_name);
    s.ok("the ended life's cleanup completes, its agent's part with it", cleaned, last);

    // a replay: the delete again, and the owner's unassign of it, are done
    let again = api.signed(owner, "DELETE", &format!("/api/f/{birch_name}"), None)?;
    let unassigned = api.signed(owner, "DELETE", &format!("/api/computers/{id}/agents/{birch_name}"), None)?;
    let still = agents();
    s.ok(
        "asked again, the delete is 404, and the owner's unassign of it answers the view without it (an agent gone is done, not an error); the others stay",
        again.status == 404 && unassigned.status == 200 && !runs(unassigned.body["agents"].as_array().map_or(&[][..], Vec::as_slice), &birch_id) && ids(&still) == ids(&after),
        json!({ "again": again.status, "unassigned": unassigned.to_string(), "agents": still }),
    );
    Ok(())
}

/// A $200 seat comped before its holder has a computer finds none to tell
/// (its push counts as done); the computer's making asks the registry to
/// push again. When that ask fails (a lever fails the registry's
/// `/orgs/sync` once), the making answers the failure, the computer made,
/// and made again (the same one) it asks again: it stays awake after all.
/// Its holder then lets it sleep, and it is put to sleep. A local run's
/// (the registry's levers).
fn made_while_its_seat_sync_fails(s: &mut Suite, api: &Api) -> Result<()> {
    let person = api.person()?;
    let id = fragment_core::computer::default_computer_of(&api.identity(&person)?);
    let r = api.signed(&s.operator, "POST", "/api/admin/seats", Some(&json!({ "email": Api::email_of(&person), "kind": "seat_always_on" })))?;
    let pushed = s.eventually(Duration::from_secs(20), || api.signed(&person, "GET", "/api/ledger", None).is_ok_and(|v| v.body["plan"] == "seat_always_on"));
    s.ok("a $200 seat comped before its holder has a computer reaches their ledger", r.status == 200 && pushed, &r);
    // the push's last step, its computer's, found none just after the
    // ledger's: past it, nothing is pushed until it is asked for again
    std::thread::sleep(Duration::from_secs(2));
    let down = api.unsigned("POST", "/api/test/registry", Some(&json!({ "downFor": { "path": "/orgs/sync", "times": 1 } })))?;
    let failed = api.signed(&person, "POST", "/api/computers", Some(&json!({})))?;
    let view = |api: &Api| api.signed(&person, "GET", &format!("/api/computers/{id}"), None).map(|r| r.body).unwrap_or(Value::Null);
    let first = view(api);
    s.ok(
        "its computer made while the registry fails to take the ask for its seat's push: the making answers the failure (503), the computer made, not always-on",
        down.status == 200 && failed.status == 503 && failed.error() == "registry_unavailable" && first["computer"] == id.as_str() && first["alwaysOn"] == false,
        json!({ "down": down.body, "made": failed.body, "view": first }),
    );
    let again = api.signed(&person, "POST", "/api/computers", Some(&json!({})))?;
    let on = again.status == 200 && again.body["computer"] == id.as_str() && s.eventually(Duration::from_secs(20), || view(api)["alwaysOn"] == true);
    s.ok("made again (the same one), it asks again: its seat's push reaches it, and it stays awake", on, json!([again.body, view(api)]));
    let awake = s.eventually(WAKE, || view(api)["phase"] == "awake");
    let r = api.signed(&person, "PUT", "/api/seat", Some(&json!({ "sleeps": true })))?;
    let off = r.status == 200 && s.eventually(Duration::from_secs(20), || view(api)["alwaysOn"] == false);
    let slept = api.signed(&person, "POST", &format!("/api/computers/{id}/sleep"), Some(&json!({})))?;
    // let sleep with nothing open, on celld it may be sleeping already as its
    // owner asks (a sleep on celld's krun engine takes longer than one in
    // local Docker): its owner's sleep then answers `sleeping`, and it
    // sleeps. Elsewhere the sleep answers `asleep`, as before
    let asleep = slept.body["phase"] == "asleep" || (s.on_celld() && slept.body["phase"] == "sleeping" && s.eventually(WAKE, || view(api)["phase"] == "asleep"));
    s.ok("it woke as an always-on computer does; let sleep, it sleeps at the end", awake && off && asleep, json!([view(api), slept.body]));
    Ok(())
}

/// An agent's routine (docs/chat-records.md, `tasks`): the record a
/// scheduled record on its own fragment's `tasks` appends, as `fragment
/// schedule add --routine` builds it.
pub(super) fn routine(text: &str, chat: &str) -> Value {
    json!({ "kind": "routine", "text": text, "chat": chat })
}

/// The routines on an agent fragment's `tasks`: what its scheduled records
/// appended.
pub(super) fn fired(api: &Api, owner: &crate::Keys, agent: &str) -> Vec<Value> {
    records(api, owner, agent, "tasks").into_iter().filter(|r| r["body"]["kind"] == "routine").collect()
}

/// The `cron-now` lever on a fragment: each of its cron schedules, and each
/// of its scheduled records not paused, due at once (`{due, records}`).
pub(super) fn cron_now(api: &Api, fragment: &str) -> Result<crate::api::Reply> {
    api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": fragment, "op": "cron-now" })))
}

pub(super) fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// What the `saves` lever says of computer `id` (its phase, its failures,
/// whether a container runs), or null.
pub(super) fn saves_of(api: &Api, id: &str) -> Value {
    lever(api, id, "saves").map(|r| r.body).unwrap_or(Value::Null)
}

/// Computer `id` brought to its last strike's start, left destroying: two
/// starts fail (the lever `fail-starts`), and the third's guest is frozen
/// (`alive-check`) and its failure held between storing that it fails and
/// its destroy (`stall-failing-start`), as an isolate that goes there
/// leaves it. Whether it got there, and what it read there.
fn last_start_destroying(s: &Suite, api: &Api, owner: &crate::Keys, id: &str) -> Result<(bool, Value)> {
    std::thread::sleep(QUEUE_DRAIN);
    api.signed(owner, "POST", &format!("/api/computers/{id}/sleep"), Some(&json!({})))?;
    let two = lever_with(api, id, json!({ "op": "fail-starts", "times": 2 }))?;
    // its wake waits on what follows: given up on here, as a page's would be
    let _ = api.impatient(Duration::from_secs(20)).signed(owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})));
    // each retry a pause on, on its clock: moved on to it once it waits
    let retried = retry_now(s, api, id, 1)?;
    let striking = s.eventually(Duration::from_secs(60), || {
        let v = saves_of(api, id);
        v["failures"] == 2 && v["phase"]["phase"] == "asleep"
    });
    let froze = lever_with(api, id, json!({ "op": "alive-check", "ms": 3_000, "freeze": true }))?;
    let stall = lever_with(api, id, json!({ "op": "stall-failing-start", "ms": 600_000 }))?;
    let third = retry_now(s, api, id, 2)?;
    let mut held = Value::Null;
    let gap = s.eventually(Duration::from_secs(60), || {
        held = saves_of(api, id);
        held["phase"]["phase"] == "starting" && held["phase"]["destroying"] == true && held["running"] == true && held["failures"] == 2
    });
    Ok((two.status == 200 && retried && striking && froze.status == 200 && stall.status == 200 && third && gap, held))
}

/// The computer put to sleep, asked until it is (a turn's last record may
/// wake it again): whether it slept, and its last view.
pub(super) fn put_to_sleep(s: &Suite, api: &Api, owner: &crate::Keys, id: &str) -> (bool, Value) {
    std::thread::sleep(QUEUE_DRAIN);
    let mut last = Value::Null;
    let slept = s.eventually(Duration::from_secs(90), || {
        let r = api.signed(owner, "POST", &format!("/api/computers/{id}/sleep"), Some(&json!({})));
        last = r.as_ref().map(|r| r.body.clone()).unwrap_or(Value::Null);
        last["phase"] == "asleep"
    });
    (slept, last)
}

/// A page left open on its agent's chat, with its computer asleep (Paul,
/// 2026-11-18: only real interaction is a use, and a tab nobody uses keeps
/// nothing awake). Its socket opened, then opened again as a page's
/// reconnect does (a deploy, a network change, or its cookie's check after
/// the fragment woke from hibernation), each sending its presence as a
/// page does on each (and again as its tab is shown), wakes nothing; nor
/// does a presence that says it types, which a page's own script may send
/// with no one there (decision 39).
const OPEN_PAGE_CHECK: &str =
    "a page open on its agent's chat wakes nothing: its socket opened and reconnected, its presence sent with each, one saying it types too, its computer stays asleep";
/// How long an asleep computer is watched for a wake nothing should
/// bring: a socket's opening that woke it reached it within a second.
const NOTHING_WAKES_WITHIN: Duration = Duration::from_secs(5);

fn open_page_checks(s: &mut Suite, api: &Api, owner: &crate::Keys, id: &str, chat: &str) -> Result<()> {
    let (slept, last) = put_to_sleep(s, api, owner, id);
    anyhow::ensure!(slept, "its computer put to sleep for the open page's check: {last}");
    let here = |typing: bool| json!({ "type": "presence", "data": { "typing": typing, "looking": true } });
    let opened = || -> Result<Socket> {
        let mut page = Socket::open(api, chat, "__live", Some(owner), None)?;
        page.until("hello", 5)?;
        page.send(&here(false))?;
        page.until_where("presence", 5, |p| p["data"]["looking"] == true)?;
        Ok(page)
    };
    opened()?.close();
    let mut page = opened()?;
    page.send(&here(true))?;
    page.until_where("presence", 5, |p| p["data"]["typing"] == true)?;
    let woke = s.eventually(NOTHING_WAKES_WITHIN, || phase(api, owner, id) != "asleep");
    s.ok(OPEN_PAGE_CHECK, !woke, phase(api, owner, id));
    page.close();
    Ok(())
}

/// What the routine checks act on: the lane's computer, its agent and chat.
struct Routined<'a> {
    owner: &'a crate::Keys,
    owner_id: &'a str,
    id: &'a str,
    chat: &'a str,
    agent: &'a str,
    /// The agent fragment's own npub: who its scheduled records append as.
    agent_npub: &'a str,
    identity: &'a str,
    scripted: bool,
    wake: Duration,
}

const ROUTINE_AGENT_CHECKS: [&str; 4] = [
    "the agent schedules a routine on itself through its computer (its own fragment's editor, acting for its owner): it is who added it",
    "the agent's own schedule is held to the same bounds, saying why",
    "the agent lists its fragment's schedules",
    "the agent removes its own schedule",
];

/// The characters of the speech call the swap's checks make
/// (credentials.rs `SPOKEN`'s text, "Hello there, friend.").
const SPOKEN_CHARS: u64 = 20;

/// The quote's checks beside the swap's (FIN-448), skipped as they are.
const QUOTE_CHECKS: [&str; 2] = [
    "its owner quotes a speech job through the CLI (`fragment quote elevenlabs:character 20chars`): one line, about what it costs and what is left, and the quote with --json",
    "the speech its owner quoted, made through the swap, is charged what the quote said",
];

/// Its owner's quote, through the CLI, of the speech call the swap's
/// checks are about to make (FIN-448): `fragment quote`'s line, and its
/// `--json` answer, which this answers.
fn quote_speech(s: &mut Suite, api: &Api, owner: &crate::Keys) -> Result<Value> {
    let home = s.dir("computers-quote");
    let config = home.join(if cfg!(target_os = "macos") { "Library/Application Support" } else { ".config" }).join("fragment");
    std::fs::create_dir_all(&config)?;
    std::fs::write(config.join("config.json"), json!({ "secret_key": owner.secret_hex() }).to_string())?;
    let chars = format!("{SPOKEN_CHARS}chars");
    let said = s.cli(api, &home, &["quote", "elevenlabs:character", &chars]);
    let line = String::from_utf8_lossy(&said.stdout).into_owned();
    let quoted = s.cli_json(api, &home, &["quote", "elevenlabs:character", &chars, "--json"])?;
    let total = quoted["totalMicros"].as_i64().unwrap_or(-1);
    s.ok(
        QUOTE_CHECKS[0],
        said.status.success()
            && line.lines().count() == 1
            && line.starts_with(&format!("about {}; you ", fragment_core::price::dollars(total)))
            && quoted["items"][0]["pricedAs"] == "elevenlabs:character"
            && quoted["items"][0]["calls"] == 1
            && total > 0,
        json!({ "said": line, "stderr": String::from_utf8_lossy(&said.stderr), "quoted": quoted }),
    );
    Ok(quoted)
}

/// An agent's routines (decision 38): scheduled records on its own agent
/// fragment's `tasks` (docs/api.md, "Scheduled records"), which its owner
/// adds with the CLI's `--routine` and the agent adds to itself through its
/// computer, as that fragment's editor, no agent special case anywhere.
/// One is kept through its computer's restart; due (the `cron-now`
/// lever), its record wakes the sleeping computer, and the agent does it in
/// its chat; removed, it fires no more. (The bounds, pauses and an app's
/// trigger are the triggers section's, on an app.) Starts awake; ends
/// awake, its schedules gone.
fn routine_checks(s: &mut Suite, api: &Api, c: &Routined, say: &dyn Fn(u32, &str) -> Result<crate::api::Reply>) -> Result<()> {
    let path = format!("/api/f/{}/schedules", c.agent);
    let list = |api: &Api| api.signed(c.owner, "GET", &path, None).ok().and_then(|r| r.body["schedules"].as_array().cloned()).unwrap_or_default();
    // its owner, with the CLI's routine: due next new year, so only the lever makes it due
    let home = s.dir("computers-cli");
    let config = home.join(if cfg!(target_os = "macos") { "Library/Application Support" } else { ".config" }).join("fragment");
    std::fs::create_dir_all(&config)?;
    std::fs::write(config.join("config.json"), json!({ "secret_key": c.owner.secret_hex() }).to_string())?;
    let cli = |s: &Suite, args: &[&str]| -> (Option<i32>, Value) {
        let out = s.cli(api, &home, args);
        (out.status.code(), serde_json::from_slice(&out.stdout).unwrap_or_default())
    };
    let (exit, r) = cli(s, &["schedule", "add", c.agent, "--routine", "water the plants", "--chat", c.chat, "--cron", "0 0 1 1 *", "--json"]);
    let first = r["data"]["schedule"].clone();
    let r1 = first["id"].as_i64().unwrap_or(0);
    s.ok(
        "its owner schedules a routine on its agent (`fragment schedule add --routine`): the routine record on its tasks, its schedule in words, its owner as who added it",
        exit == Some(0)
            && r["data"]["replayed"] == false
            && r1 > 0
            && first["channel"] == "tasks"
            && first["record"] == routine("water the plants", c.chat)
            && first["said"] == "every year on January 1 at 00:00 UTC"
            && first["createdBy"] == c.owner_id
            && first["nextAt"].as_i64().is_some_and(|n| n > now_ms()),
        &r,
    );
    let (exit, listed) = cli(s, &["schedule", "list", c.agent, "--json"]);
    let (refused_exit, refused) = cli(s, &["schedule", "add", c.agent, "--routine", "look again", "--chat", c.chat, "--cron", "*/5 * * * *", "--json"]);
    s.ok(
        "`fragment schedule list` lists it; a bound the platform refuses is the CLI's invalid_request (exit 1)",
        exit == Some(0) && listed["data"]["schedules"] == json!([first]) && refused_exit == Some(1) && refused["error"]["code"] == "invalid_request",
        json!({ "listed": listed, "refused": refused }),
    );

    // the agent itself, as `fragment schedule` on its computer asks: through
    // its egress, acting for its owner, as its own fragment's editor (the
    // stub's `schedule` command)
    if c.scripted {
        let answer = |s: &Suite, n: u32, text: &str| -> Result<String> {
            let r = say(n, text)?;
            anyhow::ensure!(r.status == 200, "the message m{n} to the chat: {r}");
            let turn = turn_of(c.agent, c.chat, "chat", r.body["record"]["seq"].as_i64().unwrap_or(0));
            let of = || agent_replies(&records(api, c.owner, c.chat, "chat"), c.identity).into_iter().find(|x| x["body"]["turn"] == turn.as_str());
            s.eventually(c.wake, || of().is_some());
            Ok(of().and_then(|x| x["body"]["text"].as_str().map(str::to_string)).unwrap_or_default())
        };
        let said = answer(s, 300, "schedule add 30 9 * * mon-fri check the shelf")?;
        let r2: i64 = said.strip_prefix("schedule added ").and_then(|n| n.trim().parse().ok()).unwrap_or(0);
        let theirs = list(api).into_iter().find(|x| x["id"] == r2).unwrap_or_default();
        s.ok(
            ROUTINE_AGENT_CHECKS[0],
            r2 > 0 && theirs["createdBy"] == c.identity && theirs["channel"] == "tasks" && theirs["record"] == routine("check the shelf", c.chat) && theirs["said"] == "every Monday to Friday at 09:30 UTC",
            json!({ "said": said, "schedule": theirs }),
        );
        let too_often = answer(s, 301, "schedule add */5 * * * * look again")?;
        s.ok(ROUTINE_AGENT_CHECKS[1], too_often.starts_with("schedule refused") && too_often.contains("at most every 15 minutes") && list(api).len() == 2, &too_often);
        let listed = answer(s, 302, "schedule list")?;
        s.ok(ROUTINE_AGENT_CHECKS[2], listed.contains(&format!("{r1} 0 0 1 1 * by {}", c.owner_id)) && listed.contains(&format!("{r2} 30 9 * * mon-fri by {}", c.identity)), &listed);
        let rm = answer(s, 303, &format!("schedule rm {r2}"))?;
        s.ok(ROUTINE_AGENT_CHECKS[3], rm == format!("schedule removed {r2}") && list(api).iter().all(|x| x["id"] != r2), &rm);
    } else {
        for label in ROUTINE_AGENT_CHECKS {
            s.skip(label, "it needs the stub's scripted runtime to ask as the agent");
        }
    }

    // a restart of its computer (Paul, 2026-10-20: the loop an agent started
    // in it died at the next one) touches no schedule: they are its fragment's
    let generation = api.signed(c.owner, "GET", &format!("/api/computers/{}", c.id), None)?.body["generation"].as_u64().unwrap_or(0);
    // it answers once the restart is under way, `starting`, and is awake
    // again within its wake's bound (FIN-399: a real Hermes on a preview
    // answered `starting` while the stub answered `awake`)
    let (r, v, up) = restart_followed(s, api, c.owner, c.id, generation, c.wake + Duration::from_secs(60))?;
    s.ok(
        "its computer restarts, and its routine is kept as it was",
        r.status == 200 && r.body["phase"] == "starting" && up && v["phase"] == "awake" && v["generation"].as_u64() == Some(generation + 1) && list(api) == vec![first.clone()],
        json!({ "restart": r.body, "view": v, "schedules": list(api) }),
    );

    // asleep, due: its record on tasks wakes the computer, and the agent does it in the chat
    let (slept, last) = put_to_sleep(s, api, c.owner, c.id);
    s.ok("asleep, it waits for its routine", slept, &last);
    let before = fired(api, c.owner, c.agent).len();
    let replied_before = agent_replies(&records(api, c.owner, c.chat, "chat"), c.identity).len();
    let lever = cron_now(api, c.agent)?;
    let woke = s.eventually(c.wake, || phase(api, c.owner, c.id) == "awake");
    let done = |recs: &[Value]| {
        agent_replies(recs, c.identity).iter().skip(replied_before).any(|r| match c.scripted {
            true => r["body"]["text"].as_str().is_some_and(|t| t.contains(&format!("[your routine (#{r1})] water the plants"))),
            false => said_something(r),
        })
    };
    let ran = s.eventually(c.wake + Duration::from_secs(60), || done(&records(api, c.owner, c.chat, "chat")));
    let posted = fired(api, c.owner, c.agent);
    s.ok(
        "due, its schedule appends the routine on the agent's tasks, once, as the agent fragment itself",
        lever.body["records"] == 1 && posted.len() == before + 1 && posted.last().is_some_and(|p| p["principal"] == c.agent_npub && p["body"] == routine("water the plants", c.chat)),
        json!({ "lever": lever.body, "fired": posted }),
    );
    s.ok("which wakes the sleeping computer, and the agent does it in the chat, asked by its owner", woke && ran, json!(agent_replies(&records(api, c.owner, c.chat, "chat"), c.identity)));

    // removed, it fires no more
    let (exit, rm) = cli(s, &["schedule", "rm", c.agent, &r1.to_string(), "--json"]);
    let before = fired(api, c.owner, c.agent).len();
    let lever = cron_now(api, c.agent)?;
    std::thread::sleep(Duration::from_secs(3));
    s.ok(
        "removed (`fragment schedule rm`), it fires no more",
        exit == Some(0) && rm["data"]["removed"] == r1 && lever.body["records"] == 0 && fired(api, c.owner, c.agent).len() == before && list(api).is_empty(),
        json!({ "removed": rm, "lever": lever.body }),
    );

    // its owner's home (docs/api.md, "An agent's home"): a routine with no
    // chat runs, as it fires, in its own chat (`<label>-chat`); its
    // agent.json saying `simplex` with no SimpleX link (the stub runs none:
    // the Docker lane's real image runs one), still there, a chat of its
    // SimpleX label beside it notwithstanding, the same schedule
    let label = fragment_proto::split_fragment_name(c.agent).map_or("", |(label, _)| label).to_string();
    let chat_of = |suffix: &str, title: &str| -> Result<String> {
        let r = api.signed(c.owner, "POST", "/api/fragments", Some(&json!({ "label": format!("{label}-{suffix}"), "template": "chat", "title": title })))?;
        anyhow::ensure!(r.status == 200, "its {suffix}: {r}");
        let name = r.body["name"].as_str().unwrap_or("").to_string();
        let joined = api.signed(c.owner, "PUT", &format!("/api/f/{name}/members/{}", c.identity), Some(&json!({ "role": "editor" })))?;
        anyhow::ensure!(joined.status == 200, "its agent in its {suffix}: {joined}");
        Ok(name)
    };
    let own = chat_of("chat", "Its chat")?;
    let (exit, r) = cli(s, &["schedule", "add", c.agent, "--routine", "say hi at home", "--cron", "0 0 1 1 *", "--json"]);
    let home = r["data"]["schedule"].clone();
    s.ok(
        "its owner schedules a routine with no chat (`fragment schedule add --routine` without `--chat`): the routine names none, so it runs in their home as it fires",
        exit == Some(0) && home["record"] == json!({ "kind": "routine", "text": "say hi at home" }),
        &r,
    );
    let at_home = |s: &Suite, chat: &str, after: usize| {
        let done = |recs: &[Value]| agent_replies(recs, c.identity).iter().skip(after).any(|r| !c.scripted || r["body"]["text"].as_str().is_some_and(|t| t.contains("[your routine (#") && t.contains("] say hi at home")));
        s.eventually(c.wake + Duration::from_secs(60), || done(&records(api, c.owner, chat, "chat")))
    };
    let lever = cron_now(api, c.agent)?;
    let ran = at_home(s, &own, 0);
    s.ok("due, it runs in its own chat, its home while its agent.json names none", lever.body["records"] == 1 && ran, json!(agent_replies(&records(api, c.owner, &own, "chat"), c.identity)));
    let sx = chat_of("simplex", "SimpleX")?;
    let written = api.signed(c.owner, "POST", &format!("/api/f/{}/files", c.agent), Some(&json!({ "message": "its home: its SimpleX chat", "files": [{ "path": "agent.json", "text": "{\n  \"tier\": \"cheap\",\n  \"home\": \"simplex\"\n}\n" }] })))?;
    let before_own = agent_replies(&records(api, c.owner, &own, "chat"), c.identity).len();
    let lever = cron_now(api, c.agent)?;
    let ran = at_home(s, &own, before_own);
    s.ok(
        "its agent.json's home SimpleX with no SimpleX link: the same schedule's next fire runs in its own chat still, never in a chat of its SimpleX label its link does not name",
        written.status == 200 && lever.body["records"] == 1 && ran && agent_replies(&records(api, c.owner, &sx, "chat"), c.identity).is_empty(),
        json!({ "written": written.status, "own": agent_replies(&records(api, c.owner, &own, "chat"), c.identity), "simplex": agent_replies(&records(api, c.owner, &sx, "chat"), c.identity) }),
    );
    let (exit, _) = cli(s, &["schedule", "rm", c.agent, &home["id"].to_string(), "--json"]);
    anyhow::ensure!(exit == Some(0) && list(api).is_empty(), "the home routine removed");
    for chat in [&own, &sx] {
        let r = api.signed(c.owner, "DELETE", &format!("/api/f/{chat}"), None)?;
        anyhow::ensure!(r.status == 200, "{chat} deleted: {r}");
    }
    Ok(())
}

pub fn computers(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("computers", &[crate::Need::Computers, crate::Need::Models, crate::Need::Levers]) {
        return Ok(());
    }
    // a hosted run's owner pays a real model, from the run's budget
    let owner = api.person_paying(HOSTED_PAID_CALLS)?;
    let stranger = api.person()?;
    let r = api.signed(&owner, "POST", "/api/computers", Some(&json!({})))?;
    let id = r.body["computer"].as_str().unwrap_or("").to_string();
    s.ok("a person makes their computer, asleep", r.status == 200 && id.starts_with("computer:") && r.body["phase"] == "asleep", &r);
    let month = pin_month(api, &api.identity(&owner)?)?;
    // The stub's scripted runtime (images/stub) answers its commands ("tool
    // please", "slow…", "fetch …", "think …") and echoes the rest; the
    // deployment's own image (our Hermes) answers as its real model does.
    // Checks that need the script run on the stub alone; the rest assert
    // what any real model's answer satisfies. The fakes (the swap's
    // upstream and accounts), the node, and the operator are a local run's.
    let scripted = r.body["image"] == "stub";
    let fakes = !s.hosted();
    let wake = if scripted { WAKE } else { HOSTED_WAKE };
    let unscripted = |s: &mut Suite, label: &str| s.skip(label, "it needs the stub image's scripted runtime, and this computer runs the deployment's own image");
    let again = api.signed(&owner, "POST", "/api/computers", Some(&json!({})))?;
    s.ok("making it again answers the same one", again.status == 200 && again.body["computer"] == id.as_str(), &again);
    if fakes {
        // its view lists every route the deployment does, in its order, each
        // by its name and label, and names the default (FIN-1185)
        use fragment_core::models::{DEEPSEEK_FLASH, INKLING_SMALL, MEDIUM_MODEL};
        let choice = |name: &str, label: &str, id: &str| json!({ "name": name, "label": label, "private": false, "id": id, "fallback": INKLING_SMALL, "vision": DEEPSEEK_FLASH });
        let listed = json!([choice("cheap", crate::RECOMMENDED_LABEL, DEEPSEEK_FLASH), choice("medium", crate::STANDARD_LABEL, MEDIUM_MODEL), choice(crate::THIRD_ROUTE, crate::THIRD_LABEL, INKLING_SMALL)]);
        s.ok("its view lists each route the deployment does, in order, each by its name and label, and names the default", r.body["models"]["choices"] == listed && r.body["models"]["default"] == "cheap", &r.body["models"]);
    }
    let origin = r.body["origin"].as_str().unwrap_or("").to_string();
    s.ok("it has an origin of its own, cross-site from the platform", origin.contains("--computer.") || (s.hosted() && origin.contains("--computer--")), &origin);
    let r = api.signed(&stranger, "GET", &format!("/api/computers/{id}"), None)?;
    s.ok("no one else sees it", r.status == 404, &r);

    // an agent fragment, and a chat it is in
    let agent_name = s.named(api, &owner, "juniper")?;
    let agent = s.create(api, &owner, &agent_name)?;
    s.commit(&agent, &[("fragment.json", Some(AGENT_JSON))]);
    s.deploy(&agent);
    members_only(api, &owner, &agent_name)?;
    let r = api.signed(&owner, "PUT", &format!("/api/computers/{id}/agents/{agent_name}"), Some(&json!({})))?;
    let identity = r.body["agents"][0]["identity"].as_str().unwrap_or("").to_string();
    s.ok("its owner assigns the agent fragment to it", r.status == 200 && fragment_core::npub::is_identity(&identity) && r.body["agents"][0]["fragment"] == agent_name.as_str(), &r);
    s.ok(
        "by default the agent may use every connection its owner has (decision 44)",
        r.body["agents"][0].get("connections").is_some_and(Value::is_null),
        &r,
    );
    s.ok("assigning it wakes nothing", r.body["phase"] == "asleep", &r);
    let r = api.signed(&owner, "GET", &format!("/api/f/{agent_name}/members"), None)?;
    let editor = r.body["members"].as_array().is_some_and(|m| m.iter().any(|m| m["principal"] == identity.as_str() && m["role"] == "editor"));
    s.ok("the agent is an editor of its own fragment", editor, &r);
    let r = api.signed(&stranger, "PUT", &format!("/api/computers/{id}/agents/{agent_name}"), Some(&json!({})))?;
    s.ok("no one else assigns to it", r.status == 404, &r);

    let chat_name = s.named(api, &owner, "chat")?;
    let chat = s.create(api, &owner, &chat_name)?;
    s.commit(&chat, &[("fragment.json", Some(CHAT_JSON))]);
    s.deploy(&chat);
    // the platform tells the agent's computer it joined: no one posts `joined` by hand
    let t0 = std::time::Instant::now();
    let r = api.signed(&owner, "PUT", &format!("/api/f/{chat_name}/members/{identity}"), Some(&json!({ "role": "editor" })))?;
    s.ok("the agent joins the chat", r.status == 200, &r);
    let agent_npub = agent["npub"].as_str().unwrap_or("").to_string();
    let heard = s.eventually(Duration::from_secs(10), || told(api, &owner, &agent_name, &chat_name).len() == 1);
    let notices = told(api, &owner, &agent_name, &chat_name);
    s.ok(
        "the platform posts joined on its agent's tasks, as the agent fragment itself",
        heard && notices[0]["principal"] == agent_npub.as_str() && notices[0]["body"] == json!({ "kind": "joined", "fragment": chat_name }),
        json!(notices),
    );
    // made an editor of its own fragment as it was assigned (before its
    // computer held it): its home, no join, so nothing is posted for it
    let home = told(api, &owner, &agent_name, &agent_name);
    s.ok("its own fragment is no join: nothing is posted for it", home.is_empty(), json!(home));
    // awake, the guest follows the chat as the agent
    let woke = s.eventually(wake, || phase(api, &owner, &id) == "awake");
    s.ok("and wakes its computer, unasked", woke, phase(api, &owner, &id));
    println!("      (awake in {:.1?})", t0.elapsed());
    first_call_answered(s, &id)?;
    let r = api.signed(&owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})))?;
    s.ok("its owner's wake of it awake answers awake", r.status == 200 && r.body["phase"] == "awake", &r);
    let subscribed = s.eventually(wake, || {
        api.signed(&owner, "GET", &format!("/api/f/{chat_name}/subscriptions"), None)
            .ok()
            .is_some_and(|r| r.body["subscriptions"].as_array().is_some_and(|l| l.iter().any(|x| x["wake"] == true && x["channel"] == "chat")))
    });
    s.ok("the guest subscribes to the chat as the agent, to be woken", subscribed, "");
    let say = |n: u32, text: &str| api.signed(&owner, "POST", &format!("/api/f/{chat_name}/channels/chat"), Some(&json!({ "id": format!("m{n}"), "body": { "text": text } })));
    let r = say(1, "hello there")?;
    s.ok("a message to the chat", r.status == 200, &r);
    let answered = s.eventually(wake, || agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).len() == 1);
    let replies = agent_replies(&records(api, &owner, &chat_name, "chat"), &identity);
    let echoed = |r: &Value, text: &str| r["body"]["text"].as_str().is_some_and(|t| t.contains(text));
    s.ok(
        "the agent answers it, as itself, naming its turn",
        answered && replies.first().is_some_and(|r| if scripted { echoed(r, "hello there") } else { said_something(r) }),
        json!(replies),
    );
    read_by_notice(s, &id)?;
    // its end is posted just after its reply
    let started_and_ended = |work: &[Value]| ["turn.start", "turn.end"].iter().all(|k| work.iter().any(|r| r["body"]["kind"] == *k && r["principal"] == identity.as_str()));
    s.eventually(Duration::from_secs(10), || started_and_ended(&records(api, &owner, &chat_name, "work")));
    let work = records(api, &owner, &chat_name, "work");
    s.ok("its turn starts and ends on work", started_and_ended(&work), json!(work));
    // the deployment's own image answers the hold (docs/computers.md, "The
    // hold"), as the stub does (its save checks, below): its turn's end is
    // saved awake, held, so no database it keeps is copied hot
    if !scripted {
        let replied_at = replies.first().and_then(|r| r["at"].as_i64()).unwrap_or(i64::MAX);
        let saved = s.eventually(HOSTED_SAVED_AFTER_WORK, || newest_save(api, &id)["atMs"].as_i64().is_some_and(|at| at > replied_at));
        let newest = newest_save(api, &id);
        s.ok(HELD_AWAKE, saved && newest["held"] == true, format!("replied at {replied_at}; newest save {newest}"));
    } else {
        s.skip(HELD_AWAKE, "the stub's awake save is the save checks' (below)");
    }
    let mut replies_so_far = 1;
    if !scripted {
        for label in [
            "a tool step is a record on work",
            "a page sees the reply's draft live, as the agent",
            "then the reply, naming the draft's turn",
            "its asker posts Stop for the turn",
            "the turn stops, and never gives its whole answer",
            "a prompt is a card on work, asking the agent's owner",
            "its owner answers it",
            "the turn goes on approved, the card closed",
            "a reply carries a file, uploaded as the chat's blob",
        ] {
            unscripted(s, label);
        }
    } else {
        say(2, "tool please")?;
        let stepped = s.eventually(wake, || records(api, &owner, &chat_name, "work").iter().any(|r| r["body"]["kind"] == "turn.step"));
        // its words before the call are a reply of their own, then its answer
        let answered = s.eventually(wake, || agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).len() == 3);
        let said: Vec<Value> = agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).into_iter().skip(1).collect();
        let words = said.first().is_some_and(|r| r["body"]["text"] == "Let me look." && r["body"]["interim"] == true) && said.get(1).is_some_and(|r| echoed(r, "tool please") && r["body"].get("interim").is_none());
        s.ok("a tool step is a record on work, the agent's words before it a reply of their own (interim), then its answer", stepped && answered && words, json!(said));
        replies_so_far = 3;

        // a page sees the reply's draft live, then the reply that replaces it
        let mut page = Socket::open(api, &chat_name, "__live", Some(&owner), None)?;
        page.until("hello", 5)?;
        let seq = records(api, &owner, &chat_name, "chat").last().and_then(|r| r["seq"].as_i64()).unwrap_or(0);
        page.send(&json!({ "type": "subscribe", "channel": "chat", "after": seq }))?;
        page.until("subscribed", 20)?;
        let r = say(10, "slow, for the page")?;
        // the turn before may still be heard (its draft cleared after its
        // reply, under load after this subscribe): this turn's frames
        let turn = turn_of(&agent_name, &chat_name, "chat", r.body["record"]["seq"].as_i64().unwrap_or(0));
        let draft = page.until_where("draft", 200, |d| d["turn"] == turn.as_str() && d["text"].is_string());
        let reply = page.until_where("record", 200, |r| r["body"]["turn"] == turn.as_str());
        let drafted = draft.as_ref().is_ok_and(|d| d["principal"] == identity.as_str() && d["text"].as_str().is_some_and(|t| !t.is_empty()));
        let replaced = matches!((&draft, &reply), (Ok(d), Ok(r)) if r["body"]["turn"] == d["turn"] && r["principal"] == identity.as_str());
        s.ok("a page sees the reply's draft live, as the agent", drafted, format!("{draft:?}"));
        s.ok("then the reply, naming the draft's turn", replaced, format!("{reply:?}"));
        page.close();
        replies_so_far += 1;
        s.eventually(wake, || agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).len() == replies_so_far);

        // the turn's asker stops it
        let r = say(11, "slow, then stopped")?;
        let stopped_seq = r.body["record"]["seq"].as_i64().unwrap_or(0);
        let turn = turn_of(&agent_name, &chat_name, "chat", stopped_seq);
        let stop = json!({ "id": "stop-1", "body": { "kind": "stop", "turn": turn } });
        let r = api.signed(&owner, "POST", &format!("/api/f/{chat_name}/channels/chat"), Some(&stop))?;
        s.ok("its asker posts Stop for the turn", r.status == 200, &r);
        let ended = s.eventually(wake, || {
            let w = work_of(&records(api, &owner, &chat_name, "work"), &turn);
            // stopped as it ran, or never run at all
            w.iter().any(|r| r["body"]["kind"] == "turn.end" && r["body"]["outcome"] == "stopped") || (w.is_empty() && records(api, &owner, &chat_name, "chat").iter().any(|r| r["body"]["kind"] == "stop"))
        });
        std::thread::sleep(Duration::from_secs(2));
        let full = agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).iter().any(|r| r["body"]["turn"] == turn.as_str());
        s.ok("the turn stops, and never gives its whole answer", ended && !full, json!(work_of(&records(api, &owner, &chat_name, "work"), &turn)));

        // only the agent's owner answers its prompt
        let r = say(12, "approve this, please")?;
        let turn = turn_of(&agent_name, &chat_name, "chat", r.body["record"]["seq"].as_i64().unwrap_or(0));
        let asked = s.eventually(wake, || work_of(&records(api, &owner, &chat_name, "work"), &turn).iter().any(|r| r["body"]["kind"] == "turn.prompt"));
        let work = work_of(&records(api, &owner, &chat_name, "work"), &turn);
        let card = work.iter().find(|r| r["body"]["kind"] == "turn.prompt").cloned().unwrap_or_default();
        let prompt = card["body"]["prompt"].as_str().unwrap_or("").to_string();
        s.ok("a prompt is a card on work, asking the agent's owner", asked && card["body"]["asks"] == api.identity(&owner)?.as_str(), &card);
        let answer = json!({ "id": format!("pr:{prompt}"), "body": { "kind": "prompt_response", "prompt": prompt, "option": "once", "agent": card["principal"], "turn": card["body"]["turn"] } });
        let r = api.signed(&owner, "POST", &format!("/api/f/{chat_name}/channels/chat"), Some(&answer))?;
        s.ok("its owner answers it", r.status == 200, &r);
        let approved = s.eventually(wake, || agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).iter().any(|r| r["body"]["turn"] == turn.as_str() && r["body"]["text"].as_str().is_some_and(|t| t.contains("(approved)"))));
        let closed = work_of(&records(api, &owner, &chat_name, "work"), &turn).iter().any(|r| r["body"]["kind"] == "turn.prompt.closed" && r["body"]["outcome"] == "answered");
        s.ok("the turn goes on approved, the card closed", approved && closed, json!(work_of(&records(api, &owner, &chat_name, "work"), &turn)));
        replies_so_far += 1;

        // a reply carries a file, one of the chat's blobs
        let r = say(13, "draw me something")?;
        let turn = turn_of(&agent_name, &chat_name, "chat", r.body["record"]["seq"].as_i64().unwrap_or(0));
        let drew = s.eventually(wake, || agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).iter().any(|r| r["body"]["turn"] == turn.as_str() && r["body"]["attachments"][0]["sha256"].is_string()));
        let file = agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).into_iter().find(|r| r["body"]["turn"] == turn.as_str()).map(|r| r["body"]["attachments"][0].clone()).unwrap_or_default();
        let sha = file["sha256"].as_str().unwrap_or("");
        let blob = api.signed(&owner, "GET", &format!("/api/f/{chat_name}/blobs/{sha}"), None)?;
        s.ok("a reply carries a file, uploaded as the chat's blob", drew && blob.status == 200 && blob.text.contains("a drawing for"), format!("{file} {}", blob.status));
        replies_so_far += 1;
        s.eventually(wake, || agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).len() == replies_so_far);
    }
    let owner_id = api.identity(&owner)?;

    // the swap (Paul, 2026-10-04): the guest finds each credential its agent
    // may use as a placeholder in its environment variable, and sends it as
    // any SDK would, with no header of ours
    let fetched = |s: &Suite, n: u32, text: &str| -> Result<String> {
        let r = say(n, text)?;
        let turn = turn_of(&agent_name, &chat_name, "chat", r.body["record"]["seq"].as_i64().unwrap_or(0));
        let reply = || agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).into_iter().find(|r| r["body"]["turn"] == turn.as_str());
        s.eventually(wake, || reply().is_some());
        Ok(reply().and_then(|r| r["body"]["text"].as_str().map(str::to_string)).unwrap_or_default())
    };
    let connections = format!("/api/computers/{id}/agents/{agent_name}/connections");
    let allow = |who: &crate::Keys, list: Value| api.signed(who, "PUT", &connections, Some(&json!({ "connections": list })));
    if !(fakes && scripted) {
        // the agent's narrowing as its owner sets it; what the swap does with
        // it needs the stub's fetch and the fakes' accounts and providers
        let r = allow(&stranger, json!([]))?;
        s.ok("no one else narrows its agents' providers", r.status == 404, &r);
        let r = allow(&owner, json!(["nonesuch"]))?;
        s.ok("a provider the deployment does not offer is refused", r.status == 400, &r);
        let r = api.signed(&owner, "PUT", &connections, Some(&json!({})))?;
        s.ok("a body that names no providers is refused, never read as every one", r.status == 400, &r);
        let (r, again) = (allow(&owner, json!([]))?, allow(&owner, json!([]))?);
        s.ok(
            "its owner narrows the agent to none (a role's specialization, decision 44); again is the same",
            r.status == 200 && r.body["agents"][0]["connections"] == json!([]) && again.status == 200 && again.body["agents"] == r.body["agents"],
            &r,
        );
        let r = allow(&owner, Value::Null)?;
        s.ok("null gives it every provider its owner has again", r.status == 200 && r.body["agents"][0]["connections"].is_null(), &r);
        for label in OWN_MOVE_CHECKS.iter().chain(SWAP_CHECKS).chain(MODEL_CHECKS).chain(OWN_SIGNIN_MOVED_CHECKS).chain(VAULT_CHECKS).chain(VAULT_ASK_CHECKS).chain(GRANT_CHECKS).chain(ASKER_CHECKS).chain(&QUOTE_CHECKS).chain(&["narrowed, it is refused a provider its owner has"]) {
            s.skip(label, "it needs the stub's fetch, and the fakes' accounts and providers behind the swap");
        }
    } else {
        let swapping = Swapping { owner: &owner, stranger: &stranger, id: &id, agent: &agent_name, identity: &identity, month: &month };
        // a quote (FIN-448): its owner quotes the speech the swap's checks
        // are about to make, through the CLI; once made, it is charged that
        let quoted = quote_speech(s, api, &owner)?;
        // own keys kept before the move (M16), while their person has said nothing of one since
        replies_so_far += own_move_checks(s, api, &swapping, &fetched)?;
        replies_so_far += swap_checks(s, api, &swapping, &fetched)?;
        let rows = entries(api, &owner_id, &format!("key:{id}:"));
        // each speech call of the quoted size (the cap's checks make longer
        // ones too, and more of that size)
        let spoken: Vec<&Value> = rows.iter().filter(|r| usage(r)["key"] == "elevenlabs:character" && usage(r)["units"] == SPOKEN_CHARS).collect();
        s.ok(
            QUOTE_CHECKS[1],
            !spoken.is_empty() && spoken.iter().all(|r| charged(r).is_some_and(|c| Some(c) == quoted["totalMicros"].as_i64())),
            json!({ "quoted": quoted, "rows": spoken }),
        );
        replies_so_far += model_checks(s, api, &swapping, &fetched)?;
        replies_so_far += own_signin_moved_checks(s, api, &swapping, &fetched)?;
        replies_so_far += vault_checks(s, api, &swapping, &fetched)?;
        // an agent's ask (FIN-466): its turn waits on its person's card, so
        // its message is sent and its reply read apart
        let start = |n: u32, text: &str| -> Result<String> {
            let r = say(n, text)?;
            anyhow::ensure!(r.status == 200, "a message to the chat: {r}");
            Ok(turn_of(&agent_name, &chat_name, "chat", r.body["record"]["seq"].as_i64().unwrap_or(0)))
        };
        let replied = |s: &Suite, turn: &str| -> Result<String> {
            let reply = || agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).into_iter().find(|r| r["body"]["turn"] == turn);
            s.eventually(wake, || reply().is_some());
            Ok(reply().and_then(|r| r["body"]["text"].as_str().map(str::to_string)).unwrap_or_default())
        };
        replies_so_far += vault_ask_checks(s, api, &swapping, &start, &replied, &fetched)?;
        let r = allow(&stranger, json!([]))?;
        s.ok("no one else narrows its agents' providers", r.status == 404, &r);
        let r = allow(&owner, json!(["notion"]))?;
        s.ok("a provider the deployment does not offer is refused", r.status == 400, &r);
        let r = api.signed(&owner, "PUT", &connections, Some(&json!({})))?;
        s.ok("a body that names no providers is refused, never read as every one", r.status == 400, &r);
        let r = allow(&owner, json!([]))?;
        let again = allow(&owner, json!([]))?;
        s.ok(
            "its owner narrows the agent to none (a role's specialization, decision 44); again is the same",
            r.status == 200 && r.body["agents"][0]["connections"] == json!([]) && again.status == 200 && again.body["agents"] == r.body["agents"],
            &r,
        );
        let seen_before = s.upstream.seen().len();
        let said = fetched(s, 29, &format!("fetch https://{SWAP_CONNECTION_HOST}/drive/v3/files with {}", placeholder(s, &id, &agent_name, SWAP_CONNECTION)))?;
        replies_so_far += 1;
        s.ok("narrowed, it is refused a provider its owner has", said.starts_with("fetched 403") && said.contains("may not use google") && s.upstream.seen().len() == seen_before, &said);
        let r = allow(&owner, Value::Null)?;
        s.ok("null gives it every provider its owner has again", r.status == 200 && r.body["agents"][0]["connections"].is_null(), &r);
        replies_so_far += grant_checks(s, api, &swapping, &fetched)?;
        replies_so_far += asker_checks(s, api, &swapping, &chat_name, wake)?;
    }
    // its uses from before the move, owed to its owner's ledger (M16)
    uses_checks(s, api, &owner, &id, &agent_name, &month)?;

    // the model intercept: the agent's call is the platform's model route, its owner paying
    if scripted {
        if fakes {
            s.ai.clear_script();
        }
        let aig_before = quiet(api, &owner_id, "aig:");
        let said = fetched(s, 23, "think hello model")?;
        replies_so_far += 1;
        s.ok("a model call through the computer's intercept answers as the model did", said == "thought: echo: hello model", &said);
        let metered = s.eventually(Duration::from_secs(20), || entries(api, &owner_id, "aig:").len() == aig_before + 1);
        let aig = entries(api, &owner_id, "aig:");
        s.ok("and is charged to the agent's owner after it, from its usage", metered && aig.iter().all(|e| charged(e).is_some()), json!(aig));
        if fakes {
            replies_so_far += intercept_names_by_key(s, api, &owner_id, &agent_name, &chat_name, &fetched)?;
            replies_so_far += intercept_takes_model_ids(s, api, &owner_id, &fetched)?;
            replies_so_far += codestorage_through_egress(s, api, &owner, &agent, &fetched)?;
            replies_so_far += large_sync_through_egress(s, api, &owner, &identity, &fetched)?;
        }
        let doors = Doors { owner: &owner, owner_id: &owner_id, stranger: &stranger, id: &id, agent: &agent_name, chat: &chat_name, identity: &identity };
        replies_so_far += door_checks(s, api, &doors, &fetched, wake)?;
        if fakes {
            // SimpleX from Settings (FIN-393), its sidebar clean for its
            // screenshots: before Telegram's chats are made
            let sx = super::simplex_settings::Agent { owner: &owner, computer: &id, agent: &agent_name, chat: &chat_name, identity: &identity, wake };
            replies_so_far += super::simplex_settings::checks(s, api, &sx, &fetched)?;
            replies_so_far += telegram_checks(s, api, &doors, &fetched, wake)?;
            // Slack's connector, its rooms and outside speakers (FIN-508)
            super::slack::checks(s, api, &super::slack::Agent { owner: &owner, owner_id: &owner_id, agent: &agent_name, identity: &identity, wake })?;
            // SimpleX's connector, on a door (run by name: its stack builds the door's image)
            let sx = super::simplex_door::Agent { owner: &owner, owner_id: &owner_id, computer: &id, agent: &agent_name, identity: &identity, wake };
            super::simplex_door::connector(s, api, &sx)?;
            // and set up from Settings, its connector's (D3)
            super::simplex_setup::from_settings(s, api, &sx)?;
        }
        replies_so_far += relay_checks(s, api, &owner, &fetched)?;
    } else {
        // a real runtime called its model to answer at all: each call went
        // through the intercept, charged on its owner's ledger after it.
        // Hermes may make one more after its reply (on the e2e preview,
        // 2026-10-06, one 55 s after the answer's), charged only when that
        // call ends: the wait covers a model call, not just the ledger.
        let settled = |aig: &[Value]| !aig.is_empty() && aig.iter().all(|e| charged(e).is_some());
        s.eventually(Duration::from_secs(150), || settled(&entries(api, &owner_id, "aig:")));
        let aig = entries(api, &owner_id, "aig:");
        s.ok(
            "its answer's model calls went through the computer's intercept, each charged to the agent's owner from its usage",
            settled(&aig),
            json!(aig),
        );
    }

    // a turn's keepalive across a deploy; then a sleep, and a fresh container
    if s.on_celld() {
        for label in KEEPALIVE_CHECKS {
            s.skip(label, "a reload of `celld dev` restarts its node, which reaps its VMs, where a deploy keeps a computer's container (as a running celld node's does: its generation swaps); the reload here is no deploy (docs/self-host.md, seam 2)");
        }
    } else if scripted && fakes {
        replies_so_far += keepalive_across_a_reload(s, api, &owner, &id, &|n, text| say(n, text), &|seq| {
            let turn = turn_of(&agent_name, &chat_name, "chat", seq);
            agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).iter().any(|r| r["body"]["turn"] == turn.as_str())
        })?;
    } else {
        for label in KEEPALIVE_CHECKS {
            s.skip(label, "it reloads the local node, under the stub's scripted runtime and the fakes' held model call");
        }
    }
    // asleep, a record wakes it, restored, and nothing runs twice
    std::thread::sleep(QUEUE_DRAIN);
    let ran = fakes.then(|| runs(s, api, &owner, &owner_id, &id));
    let numbered = lever(api, &id, "saves").map(|r| r.body["numbered"].as_u64().unwrap_or(0)).unwrap_or(0);
    let t_sleep = std::time::Instant::now();
    let r = api.signed(&owner, "POST", &format!("/api/computers/{id}/sleep"), Some(&json!({})))?;
    let slept_in = t_sleep.elapsed();
    s.ok("its owner puts it to sleep", r.status == 200 && r.body["phase"] == "asleep", &r);
    // its sleep's save is held (docs/computers.md, "The hold"): the guest,
    // the stub or the deployment's own image, answered it, so the sleep
    // never waited out the hold's 20 s
    let newest = newest_save(api, &id);
    println!("      (asleep in {slept_in:.1?}; its sleep's save held: {})", newest["held"]);
    s.ok("its sleep's save is held: its guest answered the hold", newest["number"].as_u64().is_some_and(|n| n > numbered) && newest["held"] == true, &newest);
    let awake = entries(api, &owner_id, &format!("awake:{id}:"));
    s.ok(
        "its awake time reaches its owner's ledger at the sleep, priced",
        !awake.is_empty() && awake.iter().all(|e| e["entry"]["row"]["usage"]["ms"].as_u64().is_some_and(|ms| ms > 0) && e["entry"]["charge"].as_i64().is_some_and(|c| c > 0)),
        json!(awake),
    );
    // and what its saves keep in the bucket, counted a day on
    stored_checks(s, api, &owner_id, &id, false)?;
    kept_checks(s, api, &owner, &id)?;
    // a Vault secret bound while it sleeps, for its wake's guest (VAULT_AFTER_WAKE)
    let swapping = Swapping { owner: &owner, stranger: &stranger, id: &id, agent: &agent_name, identity: &identity, month: &month };
    let wake_secret = if fakes && scripted { Some(vault_while_asleep(api, &swapping)?) } else { None };
    // its wake goes from the chat's outbox to its agent's fragment, never
    // through the delivery queue: with every queue send of the chat's
    // failing, the record wakes it all the same
    let fail_queue = |times: u32| api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": chat_name, "op": "fail-deliveries", "times": times })));
    let r = fail_queue(1000)?;
    s.ok("(the test fleet fails every queue send of the chat's)", r.status == 200, &r);
    let t0 = std::time::Instant::now();
    say(3, "are you there")?;
    replies_so_far += 1;
    let woke = s.eventually(wake, || agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).len() == replies_so_far);
    println!("      (woken and answered in {:.1?})", t0.elapsed());
    let replies = agent_replies(&records(api, &owner, &chat_name, "chat"), &identity);
    s.ok(
        "a record on the chat wakes it past a delivery queue that takes nothing, and it answers",
        woke && replies.last().is_some_and(|r| if scripted { echoed(r, "are you there") } else { said_something(r) }),
        json!(replies),
    );
    wake_heard(s, &id)?;
    fail_queue(0)?;
    let r = api.signed(&owner, "GET", &format!("/api/computers/{id}"), None)?;
    s.ok("awake again", r.body["phase"] == "awake", &r);
    match &wake_secret {
        Some(value) => replies_so_far += vault_after_wake(s, &swapping, &fetched, value)?,
        None => s.skip(VAULT_AFTER_WAKE, "it needs the stub's fetch, and the fakes' provider behind the swap"),
    }
    // its answer came after every turn its restore read again: the runs
    // (where the fakes count them) and the replies are as they were
    let replies = agent_replies(&records(api, &owner, &chat_name, "chat"), &identity);
    let again = fakes.then(|| runs(s, api, &owner, &owner_id, &id));
    s.ok(
        "its restored /data knew what it had run: nothing runs twice",
        replies.len() == replies_so_far && again == ran,
        format!("runs {ran:?} -> {again:?}; {}", json!(replies)),
    );

    // a wake subscription from before wakes went to agents names the
    // computer it wakes (docs/technical-debt-ledger.md, "Wake subscriptions
    // that name a computer"): listed as none, it wakes it all the same, and
    // its guest makes it again, as its agent's, in its place, as it follows
    let agent_wakes = |api: &Api| -> Vec<Value> {
        let r = api.signed(&owner, "GET", &format!("/api/f/{chat_name}/subscriptions"), None);
        let subs = r.map(|r| r.body["subscriptions"].as_array().cloned().unwrap_or_default()).unwrap_or_default();
        subs.into_iter().filter(|x| x["principal"] == identity.as_str() && x["channel"] == "chat").collect()
    };
    let before = agent_wakes(api);
    std::thread::sleep(QUEUE_DRAIN);
    let mut last = Value::Null;
    let slept = s.eventually(Duration::from_secs(90), || {
        let r = api.signed(&owner, "POST", &format!("/api/computers/{id}/sleep"), Some(&json!({})));
        last = r.as_ref().map(|r| r.body.clone()).unwrap_or(Value::Null);
        last["phase"] == "asleep"
    });
    let r = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": chat_name, "op": "legacy-wake", "principal": identity, "computer": id })))?;
    let listed = agent_wakes(api);
    s.ok(
        "asleep, its agent's wake subscription made one from before wakes went to agents (the test fleet's lever), naming its computer: listed as none, with no URL",
        slept && r.status == 200 && r.body["subs"] == 1 && listed.len() == 1 && listed[0]["wake"] == false && listed[0]["url"].is_null(),
        json!([last, r.body, listed]),
    );
    let said = api.signed(&owner, "POST", &format!("/api/f/{chat_name}/channels/chat"), Some(&json!({ "id": "legacy-wake", "body": { "text": "still there" } })))?;
    replies_so_far += 1;
    let woke = s.eventually(wake, || agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).len() == replies_so_far);
    let replies = agent_replies(&records(api, &owner, &chat_name, "chat"), &identity);
    s.ok(
        "a record wakes it by that subscription, and it answers",
        said.status == 200 && woke && replies.last().is_some_and(|r| if scripted { echoed(r, "still there") } else { said_something(r) }),
        json!(replies),
    );
    let remade = s.eventually(wake, || agent_wakes(api).first().is_some_and(|x| x["wake"] == true));
    let listed = agent_wakes(api);
    s.ok(
        "and its guest, following the chat, made it again as its agent's, in its place (its id kept)",
        remade && listed.len() == 1 && listed[0]["url"].is_null() && listed[0]["id"] == before.first().map_or(Value::Null, |b| b["id"].clone()),
        json!({ "before": before, "now": listed }),
    );

    // its saves, awake and at sleep; then a crash wakes it from its last
    // save, and nothing that started runs again
    if fakes && scripted {
        let crashing = Crashing { owner: &owner, owner_id: &owner_id, id: &id, chat: &chat_name, agent: &agent_name, identity: &identity, wake };
        replies_so_far += save_checks(s, api, &crashing, &|n, text| say(n, text))?;
        // (before the bound checks, whose frozen guests a loaded box's
        // Docker removes slowly: each starts and ends asleep)
        replies_so_far += cancel_checks(s, api, &crashing, &|n, text| say(n, text))?;
        bound_checks(s, api, &crashing)?;
        replies_so_far += crash_checks(s, api, &crashing, &|n, text| say(n, text))?;
        replies_so_far += recovery_checks(s, api, &crashing, &stranger, &|n, text| say(n, text))?;
        disk_checks(s, api, &crashing)?;
        replies_so_far += told_checks(s, api, &crashing, &|n, text| say(n, text))?;
    } else {
        for label in SAVE_CHECKS.iter().chain(BOUND_CHECKS.iter()).chain(CANCEL_CHECKS.iter()).chain(CRASH_CHECKS.iter()).chain(RECOVERY_CHECKS.iter()).chain(DISK_CHECKS.iter()).chain(TOLD_CHECKS.iter()) {
            s.skip(label, "it needs the stub's scripted runtime, and the fakes to hold a model call and count runs");
        }
    }

    open_page_checks(s, api, &owner, &id, &chat_name)?;

    // a second agent on the same computer: @mentioned it answers, else the lead
    let maple_name = s.named(api, &owner, "maple")?;
    let maple = s.create(api, &owner, &maple_name)?;
    s.commit(&maple, &[("fragment.json", Some(AGENT_JSON))]);
    s.deploy(&maple);
    members_only(api, &owner, &maple_name)?;
    let r = api.signed(&owner, "PUT", &format!("/api/computers/{id}/agents/{maple_name}"), Some(&json!({})))?;
    let maple_id = r.body["agents"].as_array().and_then(|a| a.iter().find(|x| x["fragment"] == maple_name.as_str())).and_then(|a| a["identity"].as_str()).unwrap_or("").to_string();
    s.ok("a second agent runs on the same computer", r.status == 200 && fragment_core::npub::is_identity(&maple_id) && maple_id != identity, &r);
    api.signed(&owner, "PUT", &format!("/api/f/{chat_name}/members/{maple_id}"), Some(&json!({ "role": "editor" })))?;
    // the stub's bridge reads its agents again every few seconds (an
    // image's, every minute; the Hermes lane proves the seconds of our
    // Hermes image): a sleep and a wake follows the new one at once
    api.signed(&owner, "POST", &format!("/api/computers/{id}/sleep"), Some(&json!({})))?;
    api.signed(&owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})))?;
    let maple_label = maple_name.split('.').next().unwrap_or("").to_string();
    say(20, &format!("@{maple_label} what do you think"))?;
    let heard = s.eventually(wake, || agent_replies(&records(api, &owner, &chat_name, "chat"), &maple_id).len() == 1);
    s.ok("@mentioned, the second agent answers", heard, json!(agent_replies(&records(api, &owner, &chat_name, "chat"), &maple_id)));
    std::thread::sleep(Duration::from_secs(2));
    let lead_quiet = agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).len() == replies_so_far;
    s.ok("and the lead does not", lead_quiet, json!(agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).len()));
    say(21, "anyone home")?;
    replies_so_far += 1;
    let led = s.eventually(wake, || agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).len() == replies_so_far);
    s.ok("unmentioned, the lead answers", led && agent_replies(&records(api, &owner, &chat_name, "chat"), &maple_id).len() == 1, "");

    // an ask (docs/chat-records.md, "An ask") with the CLI the stub carries,
    // as our Hermes image's agents ask: the lead asks the second agent; the
    // question is in the two agents' chat with their owner, answered there,
    // and the answer comes back here as a turn of the lead's own
    let label = "an agent asks another with the CLI its image carries: the question in the two agents' chat with their owner (its return_to this chat), answered there, and the answer back here as the asker's own turn";
    if scripted {
        let said = fetched(s, 22, &format!("ask {maple_label} what is the time"))?;
        replies_so_far += 1;
        let answer = |r: &Value| r["body"]["text"].as_str().is_some_and(|t| t.contains(" answered your question in "));
        let answered = s.eventually(wake, || agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).iter().any(answer));
        replies_so_far += 1;
        let listed = api.signed(&owner, "GET", "/api/fragments", None)?.body;
        let both = |f: &Value| f["agents"].as_array().is_some_and(|a| a.len() == 2 && a.iter().any(|x| x == identity.as_str()) && a.iter().any(|x| x == maple_id.as_str()));
        let pair = listed["fragments"].as_array().into_iter().flatten().find(|f| f["kind"] == "chat" && f["name"] != chat_name.as_str() && both(f)).and_then(|f| f["name"].as_str()).unwrap_or("").to_string();
        let asked = if pair.is_empty() { vec![] } else { records(api, &owner, &pair, "chat") };
        let question = asked.iter().any(|r| r["principal"] == identity.as_str() && r["body"]["to"][0] == maple_id.as_str() && r["body"]["return_to"] == chat_name.as_str());
        let echoed = agent_replies(&asked, &maple_id).len() == 1;
        s.ok(label, said.starts_with("asked ") && question && echoed && answered, json!({ "said": said, "pair": pair, "asked": asked.iter().map(|r| &r["body"]).collect::<Vec<_>>() }));

        // only its owner's own ask is carried across a hand-off (FIN-615 PR
        // 16a): asked by its owner, the lead's question carries their ask, and
        // the second agent acts for them; asked by Ben, its question goes as
        // Ben, who is no member of their chat with their owner: refused, and
        // the second agent is handed none of his
        let carry = s.named(api, &owner, "carry-app")?;
        let c = s.create(api, &owner, &carry)?;
        s.commit(&c, &[("applib/format.mjs", Some(FORMAT_MJS))]);
        super::app::ship(s, &c, WHOAMI_APP, WHOAMI_JSON);
        let r = api.signed(&owner, "PUT", &format!("/api/f/{carry}/members/{maple_id}"), Some(&json!({ "role": "editor" })))?;
        anyhow::ensure!(r.status == 200, "the second agent in its owner's app: {r}");
        let owner_id = api.identity(&owner)?;
        let whoami = |id: &str| format!("fetch http://api.fragment.internal/api/f/{carry}/ops/whoami?for={owner_id} with {maple_name} in x-fragment-agent posting {{\"id\":\"{id}\",\"input\":{{}}}}");
        let maples = || agent_replies(&records(api, &owner, &pair, "chat"), &maple_id).into_iter().filter_map(|r| r["body"]["text"].as_str().map(str::to_string)).collect::<Vec<_>>();
        let before = maples().len();
        let carried = fetched(s, 26, &format!("ask {maple_label} {}", whoami("carried-owner")))?;
        replies_so_far += 2;
        s.eventually(wake, || maples().len() > before);
        let owners = maples().into_iter().skip(before).find(|t| t.contains("fetched")).unwrap_or_default();
        let ben = api.person()?;
        let ben_id = api.identity(&ben)?;
        let r = api.share(&chat_name, &ben_id, "editor")?;
        anyhow::ensure!(r.status == 200, "Ben in the chat: {r}");
        let asked = api.signed(&ben, "POST", &format!("/api/f/{chat_name}/channels/chat"), Some(&json!({ "id": "carry-ben", "body": { "text": format!("ask {maple_label} {}", whoami("carried-ben")) } })))?;
        let bens_turn = turn_of(&agent_name, &chat_name, "chat", asked.body["record"]["seq"].as_i64().unwrap_or(0));
        let leads = || agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).into_iter().find(|r| r["body"]["turn"] == bens_turn.as_str()).and_then(|r| r["body"]["text"].as_str().map(str::to_string));
        s.eventually(wake, || leads().is_some());
        replies_so_far += 1;
        let bens = leads().unwrap_or_default();
        let after = maples().len();
        let _ = api.signed(&owner, "DELETE", &format!("/api/f/{chat_name}/members/{ben_id}"), None)?;
        let fetched_as = |said: &str| serde_json::from_str::<Value>(said.split("fetched 200: ").nth(1).unwrap_or("")).map(|v| v["result"]["principal"].clone()).unwrap_or(Value::Null);
        s.ok(
            "only its owner's own ask is carried across a hand-off: asked by its owner, the second agent acts for them; asked by Ben, the lead's question goes as Ben, who is no member of their chat with their owner, and is refused, handing the second agent none of his",
            carried.starts_with("asked ") && fetched_as(&owners) == json!(owner_id) && bens.starts_with("ask refused") && after == before + 1,
            json!({ "owner": carried, "second's answer": owners, "ben": bens, "second's answers": after - before }),
        );
    } else {
        s.skip(label, "it needs the stub's scripted runtime");
        s.skip("only its owner's own ask is carried across a hand-off: asked by its owner, the second agent acts for them; asked by Ben, the lead's question goes as Ben, who is no member of their chat with their owner, and is refused, handing the second agent none of his", "it needs the stub's scripted runtime");
    }

    // a placeholder names its agent, not whoever sends it: the second
    // agent's, sent by the lead, is the second's (a person's agents are not
    // fenced: decision 44); removed from the computer, its tags are refused
    if fakes && scripted {
        let theirs = placeholder(s, &id, &maple_name, "perplexity");
        let said = fetched(s, 24, &format!("fetch https://api.perplexity.ai/search with {theirs}"))?;
        replies_so_far += 1;
        let uses = || api.signed(&owner, "GET", "/api/ledger/uses", None).map(|r| r.body).unwrap_or(Value::Null);
        let maples = |u: &Value| u["uses"].as_array().is_some_and(|l| l.iter().any(|x| x["provider"] == "perplexity" && x["agent"] == maple_name.as_str() && x["calls"] == 1));
        let counted = s.eventually(Duration::from_secs(20), || maples(&uses()));
        s.ok("another agent's placeholder on the same computer is that agent's: its call is counted as the second agent's", said.starts_with("fetched 200") && counted, json!({ "said": said, "uses": uses() }));
        let r = api.signed(&owner, "DELETE", &format!("/api/computers/{id}/agents/{maple_name}"), None)?;
        let seen_before = s.upstream.seen().len();
        let said = fetched(s, 25, &format!("fetch https://api.perplexity.ai/search with {theirs}"))?;
        replies_so_far += 1;
        s.ok(
            "an agent removed from the computer: its tags are refused, reaching no provider",
            r.status == 200 && said.starts_with("fetched 403") && said.contains("names no agent on this computer") && s.upstream.seen().len() == seen_before,
            json!({ "removed": r.status, "said": said }),
        );
    } else {
        for label in ["another agent's placeholder on the same computer is that agent's: its call is counted as the second agent's", "an agent removed from the computer: its tags are refused, reaching no provider"] {
            s.skip(label, "it needs the stub's fetch, and the fakes' providers behind the swap");
        }
    }
    deleted_agent_leaves(s, api, &owner, &id, &chat_name, chat["viewToken"].as_str().unwrap_or(""), &identity)?;

    // its ports, on its own origin, for its owner
    let r = api.signed(&stranger, "POST", &format!("/api/computers/{id}/ports/6080/ticket"), Some(&json!({})))?;
    s.ok("no one else opens its ports", r.status == 404, &r);
    let r = api.signed(&owner, "POST", &format!("/api/computers/{id}/ports/6080/ticket"), Some(&json!({})))?;
    let ticket = r.body["url"].as_str().unwrap_or("").to_string();
    s.ok("its owner mints a one-time ticket to its screen", r.status == 200 && ticket.starts_with(&origin) && ticket.contains("/__ticket?t="), &r);
    let r = api.call(Call { method: "GET", url: ticket.clone(), ..Call::default() })?;
    let cookie = r.cookies().into_iter().find(|c| c.starts_with("fragment_computer=")).map(|c| c.split(';').next().unwrap_or("").to_string());
    s.ok("the ticket signs the browser in to the computer's origin", r.status == 303 && r.header("location") == "/p/6080/" && cookie.is_some(), &r);
    let r = api.call(Call { method: "GET", url: ticket, ..Call::default() })?;
    s.ok("a ticket works once", r.status == 401, &r);
    let screen = api.call(Call { method: "GET", url: format!("{origin}/p/6080/"), cookie: cookie.clone(), ..Call::default() })?;
    s.ok("the port answers its owner's browser", screen.status == 200 && screen.text.to_ascii_lowercase().contains("<html"), format!("{} {}", screen.status, &screen.text[..screen.text.len().min(200)]));
    let r = api.call(Call { method: "GET", url: format!("{origin}/p/6080/"), ..Call::default() })?;
    s.ok("and no one without a session", r.status == 401, &r);
    let r = api.call(Call { method: "GET", url: format!("{origin}/p/6080/"), keys: Some(&stranger), ..Call::default() })?;
    s.ok("nor anyone else who signs", r.status == 401, &r);
    let r = api.call(Call { method: "GET", url: format!("{origin}/p/6080/"), keys: Some(&owner), ..Call::default() })?;
    s.ok("its owner's signed request needs no session", r.status == 200, &r);
    // a ticket lands where its page asks, on its port: an agent's screen
    // is the screen page at `?agent=<agent>`, the image's to read
    let landing = format!("/?agent={agent_name}");
    let r = api.signed(&owner, "POST", &format!("/api/computers/{id}/ports/6080/ticket"), Some(&json!({ "path": landing })))?;
    let landed = match r.body["url"].as_str() {
        Some(url) => Some(api.call(Call { method: "GET", url: url.to_string(), ..Call::default() })?),
        None => None,
    };
    s.ok(
        "a ticket that names a path lands there on its port (an agent's screen: the page at ?agent=)",
        r.status == 200 && landed.as_ref().is_some_and(|l| l.status == 303 && l.header("location") == format!("/p/6080{landing}")),
        format!("{r} / {}", landed.map(|l| l.to_string()).unwrap_or_default()),
    );
    let refused: Vec<u16> = ["//elsewhere.example/", "/../6081/", "no-slash", "/a#b"]
        .iter()
        .map(|path| api.signed(&owner, "POST", &format!("/api/computers/{id}/ports/6080/ticket"), Some(&json!({ "path": path }))).map(|r| r.status).unwrap_or(0))
        .collect();
    s.ok("a ticket's path is a path on its port, or refused (400)", refused.iter().all(|st| *st == 400), format!("{refused:?}"));
    // a socket on its port, bridged through the Computer DO both ways: an
    // agent's screen's control socket speaks first (whose screen, who holds
    // control), as an RFB server does, and that first word reaches the page
    let control = |agent: &str| Socket::connect(api, &format!("{origin}/p/6080/control?viewer=e2e&agent={agent}"), None, cookie.as_deref(), Some(&origin)).map(|(socket, _)| socket);
    // and it holds the computer only while its page speaks (Paul,
    // 2026-11-18: an open tab no one uses must not keep it awake): its
    // opening holds it IDLE_MS, the container's words and two seconds of
    // its page's silence no longer, and a word from its page (a give, which
    // changes nothing here) IDLE_MS from that word. Its first word since
    // this computer's object came up: a page's use is told a minute apart.
    let held = || lever(api, &id, "saves").ok().and_then(|r| r.body["heldUntil"].as_i64()).unwrap_or(0);
    let holds = control(&agent_name).and_then(|mut c| {
        c.next()?;
        let opened = held();
        std::thread::sleep(Duration::from_secs(2));
        let silent = held();
        c.send(&json!({ "type": "give" }))?;
        let mut used = silent;
        s.eventually(Duration::from_secs(10), || {
            used = held();
            used > silent
        });
        c.close();
        Ok((opened, silent, used))
    });
    s.ok(
        "a socket on its port holds the computer IDLE_MS from its opening, no longer while its page says nothing (the container's words hold nothing), and IDLE_MS from its page's word",
        holds.as_ref().is_ok_and(|(opened, silent, used)| *opened > 0 && silent == opened && *used >= silent + 1_500 && *used < silent + 60_000),
        format!("{holds:?}"),
    );
    let heard = control(&agent_name).and_then(|mut c| {
        let first = c.next()?;
        c.send(&json!({ "type": "take" }))?;
        let taken = c.next()?;
        c.close();
        Ok((first, taken))
    });
    s.ok(
        "a socket on its port opens from its own page, and carries the container's first word (the agent's screen, by its fragment and never its label, held by no one) and the page's answer",
        heard.as_ref().is_ok_and(|(first, taken)| first["type"] == "control" && first["agent"] == agent_name.as_str() && first.get("name").is_none() && first["holder"].is_null() && taken["holder"] == "e2e"),
        format!("{heard:?}"),
    );
    // an agent this computer does not run, or no agent's name, is refused
    // by the image: the platform carries the query and reads nothing in it
    let (absent, malformed) = (control("nobody--k3x9").map(|_| ()), control("Not%20A%20Name").map(|_| ()));
    s.ok(
        "an agent's screen the computer does not run is refused (404), and a query that names no agent (400): the image's answers, through its port",
        absent.as_ref().is_err_and(|e| format!("{e:#}").contains("404")) && malformed.as_ref().is_err_and(|e| format!("{e:#}").contains("400")),
        format!("{absent:?} / {malformed:?}"),
    );
    // and in a frame of the platform's page (the shell's tab onto its screen),
    // where the platform is cross-site from the computer's origin
    match s.hosted() {
        true => s.skip("its ports open in a frame of the platform's page", "a branch preview puts the platform and the computer's origin in one zone: one site (frames.rs needs two)"),
        false => super::frames::computer_ports(s, api, &owner, &id, &origin, cookie.as_deref().unwrap_or(""))?,
    }

    // its image pin: an upgrade its owner is told of and restarts to take,
    // then a rollback its sleep takes, its data kept. A pin while it runs is
    // what a deploy that changed its image is to it: its next start runs
    // another image than the one it runs (docs/computers.md, "What its owner
    // is told")
    let version = || api.call(Call { method: "GET", url: format!("{origin}/p/6080/version.txt"), keys: Some(&owner), ..Call::default() }).map(|r| r.text.trim().to_string()).unwrap_or_default();
    let r = api.signed(&owner, "PUT", &format!("/api/computers/{id}/image"), Some(&json!({ "image": "no-such-image" })))?;
    s.ok("an image the deployment does not have is refused", r.status == 400, &r);
    const PINS: [&str; 12] = [
        "it runs its first build, the version its next start runs: no update to tell",
        "the next build is pinned",
        "awake on the first, its owner is told an update is ready: the version its next start runs, not the one it runs",
        "it keeps running the build it started with until it sleeps",
        "while a model call runs, its keepalive suppresses the update notice",
        "the turn over, the update is told again",
        "Later puts that version off: told no more; again, the same; another version, or none, is refused; no one else's",
        "restarted, it runs the next build (an upgrade): its version the latest, nothing to tell",
        "with its /data restored: it answers anew, and nothing runs twice",
        "the first build pinned again, an update is told again: a version other than the one put off",
        "while a card waits only on its owner, the keepalive is released and the update is told",
        "the card answered, its turn finishes and the update remains available",
    ];
    if !scripted {
        for label in PINS.iter().chain(&["asleep, no update is told: its next start takes it", "woken, it runs the first build again (a rollback)"]) {
            s.skip(label, "it needs the stub's two builds (stub, stub-next) and the version its screen serves");
        }
    } else {
        let view = || api.signed(&owner, "GET", &format!("/api/computers/{id}"), None).map(|r| r.body).unwrap_or(Value::Null);
        // the turns before have let go of its keepalive
        s.eventually(Duration::from_secs(15), || lever(api, &id, "saves").is_ok_and(|r| r.body["keepalives"] == 0));
        let first = view();
        s.ok(PINS[0], version() == "1" && first["version"].is_string() && first["version"] == first["latest"] && notice(&first, "update").is_null(), json!({ "served": version(), "view": first }));
        let r = api.signed(&owner, "PUT", &format!("/api/computers/{id}/image"), Some(&json!({ "image": "stub-next" })))?;
        let latest = r.body["latest"].as_str().unwrap_or("").to_string();
        s.ok(PINS[1], r.status == 200 && r.body["image"] == "stub-next", &r);
        s.ok(PINS[2], !latest.is_empty() && notice(&r.body, "update") == json!({ "kind": "update", "version": latest }) && r.body["version"] == first["version"] && first["version"] != latest.as_str(), &r);
        s.ok(PINS[3], version() == "1", version());
        // Hold a real model call at the vendor boundary so the running
        // turn, rather than a question waiting on a person, suppresses the
        // update. The call is observed before its keepalive is checked.
        if fakes {
            let called = s.ai.chats().len();
            s.ai.delay_next(&[15_000]);
            let said = say(15, "think while an update is ready")?;
            let turn = turn_of(&agent_name, &chat_name, "chat", said.body["record"]["seq"].as_i64().unwrap_or(0));
            let running = s.eventually(wake, || s.ai.chats().len() > called && lever(api, &id, "saves").is_ok_and(|r| r.body["keepalives"].as_u64().is_some_and(|n| n > 0)));
            let work = work_of(&records(api, &owner, &chat_name, "work"), &turn);
            let mid = view();
            s.ok(PINS[4], running && work.iter().any(|r| r["body"]["kind"] == "turn.start") && !work.iter().any(|r| r["body"]["kind"] == "turn.end") && mid["phase"] == "awake" && notice(&mid, "update").is_null(), json!({ "work": work, "view": mid }));
            let completed = s.eventually(wake, || work_of(&records(api, &owner, &chat_name, "work"), &turn).iter().any(|r| r["body"]["kind"] == "turn.end") && agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).iter().any(|r| r["body"]["turn"] == turn.as_str()));
            replies_so_far += 1;
            let again = s.eventually(Duration::from_secs(15), || notice(&view(), "update")["version"] == latest.as_str());
            s.ok(PINS[5], completed && again, view());
        } else {
            for label in &PINS[4..=5] {
                s.skip(label, "it needs the local model fake to hold a running call");
            }
        }
        // Person-waiting is deliberately idle under P6, even though the
        // card's turn has not ended. Its owner may take the update now.
        let said = say(14, "approve this one too, please")?;
        let turn = turn_of(&agent_name, &chat_name, "chat", said.body["record"]["seq"].as_i64().unwrap_or(0));
        let asked = s.eventually(wake, || work_of(&records(api, &owner, &chat_name, "work"), &turn).iter().any(|r| r["body"]["kind"] == "turn.prompt"));
        let released = s.eventually(Duration::from_secs(15), || lever(api, &id, "saves").is_ok_and(|r| r.body["keepalives"] == 0) && notice(&view(), "update")["version"] == latest.as_str());
        let held = lever(api, &id, "saves").map(|r| r.body["keepalives"].clone()).unwrap_or(Value::Null);
        let work = work_of(&records(api, &owner, &chat_name, "work"), &turn);
        let mid = view();
        s.ok(PINS[10], asked && released && held == 0 && !work.iter().any(|r| r["body"]["kind"] == "turn.end") && mid["phase"] == "awake" && notice(&mid, "update")["version"] == latest.as_str(), json!({ "keepalives": held, "work": work, "view": mid }));
        let card = work_of(&records(api, &owner, &chat_name, "work"), &turn).into_iter().find(|r| r["body"]["kind"] == "turn.prompt").unwrap_or_default();
        let prompt = card["body"]["prompt"].as_str().unwrap_or("").to_string();
        let answer = json!({ "id": format!("pr:{prompt}"), "body": { "kind": "prompt_response", "prompt": prompt, "option": "once", "agent": card["principal"], "turn": card["body"]["turn"] } });
        api.signed(&owner, "POST", &format!("/api/f/{chat_name}/channels/chat"), Some(&answer))?;
        let approved = s.eventually(wake, || agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).iter().any(|r| r["body"]["turn"] == turn.as_str()));
        replies_so_far += 1;
        let again = s.eventually(Duration::from_secs(15), || notice(&view(), "update")["version"] == latest.as_str());
        s.ok(PINS[11], approved && again, view());
        let later = |who: &crate::Keys, v: &str| api.signed(who, "POST", &format!("/api/computers/{id}/notices/later"), Some(&json!({ "version": v })));
        let (once, twice) = (later(&owner, &latest)?, later(&owner, &latest)?);
        let (running, malformed, none) = (later(&owner, first["version"].as_str().unwrap_or(""))?, later(&owner, "not a version")?, api.signed(&owner, "POST", &format!("/api/computers/{id}/notices/later"), Some(&json!({})))?);
        let stranger_said = later(&stranger, &latest)?;
        s.ok(
            PINS[6],
            once.status == 200
                && notice(&once.body, "update").is_null()
                && once.body["latest"] == latest.as_str()
                && twice.status == 200
                && twice.body["notices"] == once.body["notices"]
                && [running.status, malformed.status, none.status] == [400; 3]
                && stranger_said.status == 404
                && notice(&view(), "update").is_null(),
            json!({ "once": once.body, "twice": twice.status, "running": running.body, "malformed": malformed.status, "none": none.status, "stranger": stranger_said.status }),
        );
        std::thread::sleep(QUEUE_DRAIN);
        let ran = fakes.then(|| runs(s, api, &owner, &owner_id, &id));
        let generation = view()["generation"].as_u64().unwrap_or(0);
        let (r, v, up) = restart_followed(s, api, &owner, &id, generation, wake)?;
        s.ok(
            PINS[7],
            r.status == 200
                && r.body["phase"] == "starting"
                && up
                && v["phase"] == "awake"
                && v["generation"].as_u64() == Some(generation + 1)
                && v["version"] == latest.as_str()
                && v["latest"] == latest.as_str()
                && notice(&v, "update").is_null()
                && version() == "2",
            json!({ "served": version(), "restart": r.body, "view": v }),
        );
        say(30, "after the upgrade")?;
        replies_so_far += 1;
        let kept = s.eventually(wake, || agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).len() == replies_so_far);
        let again = fakes.then(|| runs(s, api, &owner, &owner_id, &id));
        s.ok(
            PINS[8],
            kept && again == ran,
            format!("runs {ran:?} -> {again:?}; {} replies", agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).len()),
        );
        s.eventually(Duration::from_secs(15), || lever(api, &id, "saves").is_ok_and(|r| r.body["keepalives"] == 0));
        let r = api.signed(&owner, "PUT", &format!("/api/computers/{id}/image"), Some(&json!({ "image": "stub" })))?;
        s.ok(
            PINS[9],
            r.status == 200 && r.body["image"] == "stub" && r.body["latest"] == first["version"] && notice(&r.body, "update")["version"] == first["version"],
            &r,
        );
        std::thread::sleep(QUEUE_DRAIN);
        let r = api.signed(&owner, "POST", &format!("/api/computers/{id}/sleep"), Some(&json!({})))?;
        s.ok("asleep, no update is told: its next start takes it", r.body["phase"] == "asleep" && r.body["version"].is_null() && r.body["latest"] == first["version"] && notice(&r.body, "update").is_null(), &r);
        s.ok("woken, it runs the first build again (a rollback)", version() == "1", version());
    }

    // a computer's egress alone asks for a wake subscription
    let r = api.signed(&owner, "POST", &format!("/api/f/{chat_name}/subscriptions"), Some(&json!({ "channel": "chat", "wake": true })))?;
    s.ok("a wake subscription from outside a computer is no wake (it names no URL)", r.status == 400, &r);

    // its routines (decision 38): scheduled records on its own agent
    // fragment, which that fragment's alarm fires, each fire waking it asleep
    let routined = Routined {
        owner: &owner,
        owner_id: &owner_id,
        id: &id,
        chat: &chat_name,
        agent: &agent_name,
        agent_npub: &agent_npub,
        identity: &identity,
        scripted,
        wake,
    };
    routine_checks(s, api, &routined, &|n, text| say(n, text))?;

    // asleep, its agent added to a new chat wakes it, and it follows that
    // chat before anyone speaks there (Paul, 2026-10-03)
    let next_name = s.named(api, &owner, "chat-next")?;
    let next = s.create(api, &owner, &next_name)?;
    s.commit(&next, &[("fragment.json", Some(CHAT_JSON))]);
    s.deploy(&next);
    let deployed = s.eventually(Duration::from_secs(30), || {
        api.signed(&owner, "GET", &format!("/api/f/{next_name}/channels"), None).is_ok_and(|r| r.body["channels"].as_array().is_some_and(|c| c.iter().any(|x| x["name"] == "chat")))
    });
    std::thread::sleep(QUEUE_DRAIN);
    // a socket open on its port as it sleeps
    let tab = control(&agent_name).and_then(|mut c| c.next().map(|_| c));
    // a real runtime's last turn may still post a record that wakes it
    // again (a preview's model is slower than the stub): asked until asleep
    let mut last = Value::Null;
    let slept = s.eventually(Duration::from_secs(90), || {
        let r = api.signed(&owner, "POST", &format!("/api/computers/{id}/sleep"), Some(&json!({})));
        last = r.as_ref().map(|r| r.body.clone()).unwrap_or(Value::Null);
        last["phase"] == "asleep"
    });
    s.ok("asleep, with a new chat deployed", deployed && slept, &last);
    let closed = tab.and_then(|mut c| c.closed(8));
    s.ok(
        "its sleep closed the socket open on its port as it began, before its hold, saying why (4000, asleep): nothing its page sends after reaches the container its save holds, and its page says so and waits for its person",
        closed.as_ref().is_ok_and(|(code, why)| *code == 4000 && why == "asleep"),
        format!("{closed:?}"),
    );
    let t0 = std::time::Instant::now();
    let r = api.signed(&owner, "PUT", &format!("/api/f/{next_name}/members/{identity}"), Some(&json!({ "role": "editor" })))?;
    s.ok("its agent is added to the new chat", r.status == 200, &r);
    let woke = s.eventually(wake, || phase(api, &owner, &id) == "awake");
    s.ok("which wakes the sleeping computer", woke && told(api, &owner, &agent_name, &next_name).len() == 1, phase(api, &owner, &id));
    let followed = s.eventually(wake, || {
        api.signed(&owner, "GET", &format!("/api/f/{next_name}/subscriptions"), None)
            .ok()
            .is_some_and(|r| r.body["subscriptions"].as_array().is_some_and(|l| l.iter().any(|x| x["wake"] == true && x["channel"] == "chat")))
    });
    println!("      (following the new chat {:.1?} after the agent was added)", t0.elapsed());
    s.ok("and the guest follows the new chat as the agent, unasked", followed, "");
    let r = api.signed(&owner, "PUT", &format!("/api/f/{next_name}/members/{identity}"), Some(&json!({ "role": "editor" })))?;
    let all_joined = |api: &Api| records(api, &owner, &agent_name, "tasks").into_iter().filter(|r| r["body"]["kind"] == "joined").count();
    let before = all_joined(api);
    s.ok("adding it again is no new join: nothing is posted twice", r.status == 200 && told(api, &owner, &agent_name, &next_name).len() == 1, json!(told(api, &owner, &agent_name, &next_name)));
    let stranger_id = api.identity(&stranger)?;
    let r = api.share(&next_name, &stranger_id, "viewer")?;
    s.ok("a person added is no agent's join: nothing is posted", r.status == 200 && all_joined(api) == before, json!(all_joined(api)));
    let r = api.signed(&owner, "POST", &format!("/api/f/{next_name}/channels/chat"), Some(&json!({ "id": "n1", "body": { "text": "hello in the new chat" } })))?;
    let answered = s.eventually(wake, || agent_replies(&records(api, &owner, &next_name, "chat"), &identity).len() == 1);
    s.ok("it answers there", r.status == 200 && answered, json!(agent_replies(&records(api, &owner, &next_name, "chat"), &identity)));

    // an agent its person makes after their yes elsewhere comes in there
    // beside them as their computer takes it, and that computer hears it
    // joined (decision 64): its join is sent once both its agent fragment
    // and the computer hold it; a replay of the assignment joins nothing twice
    let theirs = s.named(api, &stranger, "their-chat")?;
    let made = api.create_with(&stranger, json!({ "name": theirs, "template": "chat" }))?;
    let invited = api.signed(&stranger, "POST", &format!("/api/f/{theirs}/invites"), Some(&json!({ "email": Api::email_of(&owner), "role": "editor" })))?;
    let yes = api.signed(&owner, "POST", &format!("/api/invites/{theirs}/accept"), Some(&json!({})))?;
    anyhow::ensure!(made.status == 200 && invited.status == 200 && yes.status == 200, "their chat, and its owner's yes: {made} {invited} {yes}");
    let later_name = s.named(api, &owner, "later")?;
    let later = s.create(api, &owner, &later_name)?;
    s.commit(&later, &[("fragment.json", Some(AGENT_JSON))]);
    s.deploy(&later);
    members_only(api, &owner, &later_name)?;
    let assign = || api.signed(&owner, "PUT", &format!("/api/computers/{id}/agents/{later_name}"), Some(&json!({})));
    let r = assign()?;
    let later_id = r.body["agents"].as_array().and_then(|a| a.iter().find(|x| x["fragment"] == later_name.as_str())).and_then(|a| a["identity"].as_str()).unwrap_or("").to_string();
    let joined = s.eventually(Duration::from_secs(30), || told(api, &owner, &later_name, &theirs).len() == 1);
    let row = api.signed(&stranger, "GET", &format!("/api/f/{theirs}/members"), None)?.body["members"]
        .as_array()
        .and_then(|m| m.iter().find(|m| m["principal"] == later_id.as_str()).cloned())
        .unwrap_or_default();
    s.ok(
        "an agent assigned after its person's yes elsewhere is in there beside them, at their role, and its computer heard it joined (its first assignment)",
        r.status == 200 && fragment_core::npub::is_identity(&later_id) && joined && row["owner"] == owner_id.as_str() && row["role"] == "editor",
        json!({ "row": row, "told": told(api, &owner, &later_name, &theirs) }),
    );
    let again = assign()?;
    std::thread::sleep(QUEUE_DRAIN);
    s.ok("assigned again (a replay), it joins nothing twice: one join told", again.status == 200 && told(api, &owner, &later_name, &theirs).len() == 1, json!(told(api, &owner, &later_name, &theirs)));

    if !fakes {
        // the node and the deployment's operator are a local run's; a
        // preview's computer is put to sleep, so it bills no awake time after
        s.skip("after a crash of the platform, the computer answers what comes next, once", "it crashes the node");
        s.skip("at zero credit no wake starts, nor does a record wake it", "it needs the deployment's operator (to make its owner a guest)");
        for label in START_LINE_CHECKS {
            s.skip(label, "it reads the node's logs, a local run's");
        }
        std::thread::sleep(QUEUE_DRAIN);
        let r = api.signed(&owner, "POST", &format!("/api/computers/{id}/sleep"), Some(&json!({})))?;
        s.ok("it sleeps at the end", r.body["phase"] == "asleep", &r);
        return Ok(());
    }
    // a start's last strike, its isolate gone between storing that it fails
    // and destroying its container (the node crashed there): a new isolate
    // and host take the computer over (Codex on #1079: a new host destroyed
    // no start's container but its own; it kept no alarm when that failed;
    // a second review: an event during that destroy acted as if it were
    // done). (A) a request takes it over, its destroy held while an alarm
    // comes: one strike, the container gone, its exit reported again nothing
    let a_label = "a start's last strike, its isolate gone before it destroyed its container (the node crashed in that gap): a new isolate and host destroy that container, an alarm coming as they do waiting for it, and count the start failed once; its exit, reported again, counts nothing";
    // on celld, (B) and (C) find the container gone too, and still count
    let fresh = if s.on_celld() {
        s.skip(a_label, "a celld node that starts again reaps the VMs it left (it cannot know which of its cells come back to it), so after a crash of the node no container is left to take over (docs/self-host.md, seam 2)");
        None
    } else {
        let (ready, held) = last_start_destroying(s, api, &owner, &id)?;
        let stall = lever_with(api, &id, json!({ "op": "stall-takeover", "ms": TAKEOVER_STALL.as_millis() as u64 }))?;
        s.crash()?;
        Some((s.start(false)?, ready, held, stall))
    };
    let api = fresh.as_ref().map_or(api, |(fresh, ..)| fresh);
    if let Some((_, ready, held, stall)) = &fresh {
    let (ready, held, stall) = (*ready, held, stall);
    let found = saves_of(api, &id);
    let generation = found["generation"].as_u64().unwrap_or(0);
    let (reported, came) = exit_as_alarm_waits(s, api, &id, generation)?;
    let first = saves_of(api, &id);
    let replayed = lever_with(api, &id, json!({ "op": "exit", "generation": generation }))?;
    let again = saves_of(api, &id);
    s.ok(
        a_label,
        ready
            && stall.status == 200
            && found["running"] == true
            && found["phase"]["destroying"] == true
            && came
            && reported.status == 200
            && first["running"] == false
            && first["failures"] == 3
            && first["phase"]["phase"] == "failed"
            && replayed.status == 200
            && again["failures"] == 3,
        json!({ "held": held, "found": found, "first": first, "again": again }),
    );
    }
    // (B) the same, its destroy failing: the alarm that waited for it takes
    // the computer over itself, at once, and counts that strike
    let (ready, _) = last_start_destroying(s, api, &owner, &id)?;
    let stall = lever_with(api, &id, json!({ "op": "stall-takeover", "ms": TAKEOVER_STALL.as_millis() as u64 }))?;
    let flaky = lever_with(api, &id, json!({ "op": "fail-takeover-destroys", "times": 1 }))?;
    let before_crash = clock_of(api, &id)?["now"].as_i64().unwrap_or(i64::MAX);
    s.crash()?;
    let fresh = s.start(false)?;
    let api = &fresh;
    let generation = saves_of(api, &id)["generation"].as_u64().unwrap_or(0);
    let (reported, came) = exit_as_alarm_waits(s, api, &id, generation)?;
    let mut last = Value::Null;
    let cleaned = s.eventually(Duration::from_secs(40), || {
        last = saves_of(api, &id);
        last["phase"]["phase"] == "failed" && last["running"] == false
    });
    // not an alarm later: before its failed takeover's own next look, a
    // minute on on its clock, which nothing moved it to
    // (its failed look's line, the exit's own, waited for: the log lags it)
    let look = node_line_landed(s, &id, |l| l["take_over"].is_string() && l["at"].as_i64().is_some_and(|at| at >= before_crash));
    let sooner = last["now"].as_i64().zip(look["again_by"].as_i64()).is_some_and(|(now, again)| now < again);
    s.ok(
        "its takeover's destroy failing, the alarm that came as it ran waits for it, then takes the computer over itself: the container gone and the start's last strike counted once, within seconds, not an alarm later",
        ready && stall.status == 200 && flaky.status == 200 && came && reported.status >= 500 && cleaned && last["failures"] == 3 && sooner,
        json!({ "reported": reported.body, "last": last, "look": look }),
    );
    // (C) the alarm the first to look: its takeover's destroy failing
    // there keeps an alarm a minute on, which destroys the container and
    // counts that strike, no request between (Codex on #1079: the alarm
    // spent itself and nothing came again)
    // Its minute passes on its clock: once its alarm's look failed and set
    // the next a minute on (still destroying, its container running), its
    // clock moves on to that alarm, which then takes it over
    let (ready, _) = last_start_destroying(s, api, &owner, &id)?;
    let flaky = lever_with(api, &id, json!({ "op": "fail-takeover-destroys", "times": 1 }))?;
    let soon = lever_with(api, &id, json!({ "op": "alarm-in", "ms": 5_000 }))?;
    let before_crash = clock_of(api, &id)?["now"].as_i64().unwrap_or(i64::MAX);
    s.crash()?;
    let fresh_again = s.start(false)?;
    let api = &fresh_again;
    let mut look = Value::Null;
    let looked = s.eventually(Duration::from_secs(60), || {
        look = node_line(s, &id, |l| l["take_over"].is_string() && l["at"].as_i64().is_some_and(|at| at >= before_crash));
        !look.is_null()
    });
    let again_by = look["again_by"].as_i64().unwrap_or(i64::MAX);
    let waiting = saves_of(api, &id);
    let kept_on = looked
        && again_by - look["at"].as_i64().unwrap_or(0) == fragment_core::computer::TAKE_OVER_RETRY_MS
        && waiting["alarm"].as_i64() == Some(again_by)
        && waiting["now"].as_i64().is_some_and(|now| now < again_by)
        && waiting["phase"]["destroying"] == true
        && waiting["running"] == true;
    let moved = match kept_on {
        true => clock_on(api, &id, again_by - waiting["now"].as_i64().unwrap_or(again_by))?,
        false => Value::Null,
    };
    let mut last = Value::Null;
    // its takeover's own destroy at most (cell/src/computer.rs `DESTROY_MS`)
    let cleaned = kept_on
        && s.eventually(Duration::from_secs(60), || {
            last = saves_of(api, &id);
            last["phase"]["phase"] == "failed" && last["running"] == false
        });
    s.ok(
        "its last strike, the alarm first to look after its isolate went: the takeover's destroy failing there keeps an alarm a minute on, which destroys the container and counts that strike, with no request between",
        ready && flaky.status == 200 && soon.status == 200 && cleaned && last["failures"] == 3 && last["phase"]["why"].as_str().is_some_and(|w| w.contains("isolate")),
        json!({ "look": look, "waiting": waiting, "moved": moved, "last": last }),
    );
    // the platform crashes while it is awake: a new isolate takes the
    // computer over (lesson 6), and it answers what comes next, once; its
    // agent's routine, the platform's own data, is kept, and fires
    let routines_of = format!("/api/f/{agent_name}/schedules");
    let r = api.signed(&owner, "POST", &routines_of, Some(&json!({ "cron": "0 0 1 1 *", "channel": "tasks", "record": routine("water the plants again", &chat_name) })))?;
    let kept = r.body["schedule"].clone();
    api.signed(&owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})))?;
    s.crash()?;
    let api = s.start(false)?;
    // from here its computer's sidecar drops any query it would send public
    // DNS: a run must not need it (#1017, where public DNS did not answer
    // after this crash and every save of the boot failed). celld's krun
    // engine has no sidecar: it answers the intercepted names itself
    let dropping = if s.on_celld() { vec![] } else { s.drop_public_dns()? };
    let r = api.signed(&owner, "POST", &format!("/api/f/{chat_name}/channels/chat"), Some(&json!({ "id": "m40", "body": { "text": "after the crash" } })))?;
    s.ok("after a crash of the platform, a message to the chat", r.status == 200, &r);
    // its own turn's replies
    let turn = turn_of(&agent_name, &chat_name, "chat", r.body["record"]["seq"].as_i64().unwrap_or(0));
    let its = |api: &Api| agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).into_iter().filter(|r| r["body"]["turn"] == turn.as_str()).collect::<Vec<_>>();
    let after = s.eventually(wake, || its(&api).len() == 1);
    std::thread::sleep(Duration::from_secs(2));
    let replies = its(&api);
    s.ok(
        "the computer answers it, once",
        after && replies.len() == 1 && replies[0]["body"]["text"].as_str().is_some_and(|t| t.contains("after the crash")),
        json!(replies),
    );
    let listed = api.signed(&owner, "GET", &routines_of, None)?;
    let replied_before = agent_replies(&records(&api, &owner, &chat_name, "chat"), &identity).len();
    let lever = cron_now(&api, &agent_name)?;
    let again = |api: &Api| agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).iter().skip(replied_before).any(|r| r["body"]["text"].as_str().is_some_and(|t| t.contains("[your routine (#") && t.contains("] water the plants again")));
    let ran = s.eventually(wake, || again(&api));
    s.ok(
        "after a crash of the platform its agent's scheduled routine is kept as it was, and fires",
        kept["id"].is_i64() && listed.body["schedules"] == json!([kept]) && lever.body["records"] == 1 && ran,
        json!({ "kept": kept, "listed": listed.body, "lever": lever.body }),
    );
    api.signed(&owner, "DELETE", &format!("{routines_of}/{}", kept["id"]), None)?;
    std::thread::sleep(QUEUE_DRAIN);

    // An asleep computer never takes over a container running in its name,
    // however it came to run there: a box keeps its node's containers
    // across the node's restarts (celld's CELLD_KEEP_CONTAINERS, crates/box
    // `KEEP_VAR`), so one an older start left can still run as its computer
    // sleeps on a newer save. After a crash of the platform (a new isolate,
    // whose first look is its takeover's: lesson 6), its wake destroys that
    // container and starts afresh, from its newest save (FIN-1077). On
    // celld's krun engine the lane starts that container itself, by the
    // computer's name, while the node is down, as a crash leaves one, and
    // starts the node again as a box's (`start_keeping`). It proves the
    // computer's choice; that a box keeps a running computer is
    // crates/box's tests' and a real box's kill test's to prove.
    let stale_label = "an asleep computer never takes over a stale container running in its name: after a crash of the platform, its wake destroys that container and starts afresh, from its newest save";
    let api = if !s.on_celld() {
        s.skip(stale_label, "only celld's krun engine lets the lane start a container in a computer's name: on workerd its containers are wrangler's");
        api
    } else {
        // the stub's answer to `text`, sent as message `stale<n>`
        let said = |s: &Suite, api: &Api, n: u32, text: &str| -> Result<String> {
            let r = api.signed(&owner, "POST", &format!("/api/f/{chat_name}/channels/chat"), Some(&json!({ "id": format!("stale{n}"), "body": { "text": text } })))?;
            let turn = turn_of(&agent_name, &chat_name, "chat", r.body["record"]["seq"].as_i64().unwrap_or(0));
            let reply = |api: &Api| agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).into_iter().find(|x| x["body"]["turn"] == turn.as_str());
            s.eventually(wake, || reply(api).is_some());
            Ok(reply(api).and_then(|x| x["body"]["text"].as_str().map(str::to_string)).unwrap_or_default())
        };
        let wrote = said(s, &api, 1, "write notes/newest.txt the newest")?;
        // its container: the one its sleep took from the engine
        let before = s.engine_containers()?;
        let (slept, _) = put_to_sleep(s, &api, &owner, &id);
        let saved = newest_save(&api, &id)["id"].clone();
        let after = s.engine_containers()?;
        let gone: Vec<Value> = before.into_iter().filter(|c| !after.iter().any(|a| a["name"] == c["name"])).collect();
        let (name, image) = match gone.as_slice() {
            [c] => (c["name"].as_str().unwrap_or("").to_string(), c["image"].clone()),
            _ => (String::new(), Value::Null),
        };
        s.crash()?;
        // what a crash left in its name, there as the node starts again: a
        // container of an older start, which the node keeps (a box's does)
        let launch = json!({ "image": image, "env": {}, "labels": { "fragment-e2e": "stale" }, "entrypoint": ["sh", "-c", "sleep 3600"], "enableInternet": false });
        let started = if name.is_empty() { Err(anyhow::anyhow!("no container of its own went with its sleep: {gone:?}")) } else { s.engine_start_named(&name, &launch) };
        let api = s.start_keeping()?;
        let named = |s: &Suite| s.engine_containers().ok().and_then(|l| l.into_iter().find(|c| c["name"] == name.as_str())).unwrap_or(Value::Null);
        // kept through the start: a node that reaped it would leave nothing
        let stale = named(s);
        // its view once up: a start the stale container held up is made
        // again by its alarm, the wake answering starting (FIN-1176)
        let woke = api.signed(&owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})))?;
        let mut up = woke.body.clone();
        s.eventually(WAKE, || {
            up = api.signed(&owner, "GET", &format!("/api/computers/{id}"), None).map(|r| r.body).unwrap_or(Value::Null);
            up["phase"] == "awake"
        });
        let read = said(s, &api, 2, "read notes/newest.txt")?;
        let now = named(s);
        s.ok(
            stale_label,
            wrote.starts_with("wrote ")
                && slept
                && started.is_ok()
                && stale["labels"]["fragment-e2e"] == "stale"
                && woke.status == 200
                && up["phase"] == "awake"
                && up["restored"]["after"] == "sleep"
                && up["restored"]["save"] == saved
                && now["startedAtMs"].is_number()
                && now["startedAtMs"] != stale["startedAtMs"]
                && now["labels"]["fragment-e2e"].is_null()
                && read == "read notes/newest.txt: the newest",
            json!({ "wrote": wrote, "saved": saved, "started": started.as_ref().map_err(|e| format!("{e:#}")).err(), "stale": stale, "woke": woke.body, "up": up, "now": now, "read": read }),
        );
        api
    };

    // a $200 seat's computer stays awake unless its owner lets it sleep
    // (decision 57): an operator comps its owner one (docs/billing.md)
    let op_session = api.sign_in("operator@e2e.test")?;
    // the ledger section approves the operator's key when it runs first
    let _ = api.approve(&op_session, &s.operator);
    let me = api.signed(&owner, "GET", "/api/identities/me", None)?;
    let email = me.body["subjects"][0]["email"].as_str().unwrap_or("").to_string();
    let r = api.signed(&s.operator, "POST", "/api/admin/seats", Some(&json!({ "email": email, "kind": "seat_always_on" })))?;
    // the org of their own it made, which they admin
    let owners_org = r.body["org"]["id"].as_str().unwrap_or("").to_string();
    let view = |api: &Api| api.signed(&owner, "GET", &format!("/api/computers/{id}"), None).map(|r| r.body).unwrap_or(Value::Null);
    let on = r.status == 200 && s.eventually(Duration::from_secs(20), || view(&api)["alwaysOn"] == true);
    s.ok("comped a $200 seat, its owner's computer stays awake", on && view(&api)["phase"] == "awake", json!([r.body, view(&api)]));
    let r = api.signed(&owner, "PUT", "/api/seat", Some(&json!({ "sleeps": true })))?;
    let off = r.status == 200 && s.eventually(Duration::from_secs(20), || view(&api)["alwaysOn"] == false);
    s.ok("its owner lets it sleep: it is awake only while something is open", off, view(&api));
    // an org's Vault (FIN-1299): the comp made its owner an org of their
    // own, which they admin
    if !(fakes && scripted) {
        for label in ORG_VAULT_CHECKS.iter().chain(ORG_ASK_CHECKS) {
            s.skip(label, "it needs the stub's fetch, and the fakes' upstream behind the swap");
        }
    } else {
        let start = |n: u32, text: &str| -> Result<String> {
            let r = api.signed(&owner, "POST", &format!("/api/f/{chat_name}/channels/chat"), Some(&json!({ "id": format!("org{n}"), "body": { "text": text } })))?;
            anyhow::ensure!(r.status == 200, "a message to the chat: {r}");
            Ok(turn_of(&agent_name, &chat_name, "chat", r.body["record"]["seq"].as_i64().unwrap_or(0)))
        };
        let reply_of = |turn: &str| agent_replies(&records(&api, &owner, &chat_name, "chat"), &identity).into_iter().find(|x| x["body"]["turn"] == turn).and_then(|x| x["body"]["text"].as_str().map(str::to_string));
        let fetched = |s: &Suite, n: u32, text: &str| -> Result<String> {
            let turn = start(n, text)?;
            s.eventually(wake, || reply_of(&turn).is_some());
            Ok(reply_of(&turn).unwrap_or_default())
        };
        org_vault_checks(s, &api, &owner, &owner_id, &owners_org, &id, &agent_name, &fetched)?;
        // an agent's ask its person's org answers (FIN-1299)
        org_ask_checks(s, &api, &owner, &email, &id, &agent_name, wake, &start, &reply_of)?;
    }
    let r = api.signed(&owner, "POST", &format!("/api/computers/{id}/sleep"), Some(&json!({})))?;
    s.ok("it sleeps at the end", r.body["phase"] == "asleep", &r);
    let dns = "after the crash its computer asked public DNS nothing: the hosts the platform intercepts are answered at once, and its sleep's save went on with public DNS dropped";
    if s.on_celld() {
        s.skip(dns, "celld's krun engine has no networking sidecar to watch: its egress answers the intercepted names itself, and with the internet off resolves no other (docs/self-host.md, seam 2)");
    } else {
        let asked = s.public_dns_asked(&dropping)?;
        s.ok(dns, !dropping.is_empty() && asked == 0 && r.body["phase"] == "asleep", json!({ "sidecars": dropping.len(), "asked": asked }));
    }
    made_while_its_seat_sync_fails(s, &api)?;

    // at zero credit agents stop, and no wake starts (decision 27): an
    // operator makes its owner a guest
    let r = api.signed(&s.operator, "POST", &format!("/api/ledger/{owner_id}/plan"), Some(&json!({ "id": "computers-guest", "plan": "guest" })))?;
    s.ok("an operator makes its owner a guest", r.status == 200, &r);
    let r = api.signed(&owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})))?;
    // a guest's ledger answers 403 (a guest pays for nothing); one at zero, 402
    s.ok("its owner's ledger refuses the wake, saying why", r.status == 403 && r.text.contains("a guest pays for nothing"), &r);
    let r = api.signed(&owner, "GET", &format!("/api/computers/{id}"), None)?;
    s.ok("it stays asleep, the refusal its why", r.body["phase"] == "asleep" && r.body["why"].as_str().is_some_and(|w| w.contains("a guest pays for nothing")), &r);
    let replies_now = agent_replies(&records(&api, &owner, &chat_name, "chat"), &identity).len();
    say(31, "anyone there?")?;
    std::thread::sleep(Duration::from_secs(5));
    let r = api.signed(&owner, "GET", &format!("/api/computers/{id}"), None)?;
    s.ok(
        "nor does a record on its chat wake it",
        r.body["phase"] == "asleep" && agent_replies(&records(&api, &owner, &chat_name, "chat"), &identity).len() == replies_now,
        &r,
    );
    let r = api.signed(&owner, "POST", &format!("/api/computers/{id}/restart"), Some(&json!({})))?;
    let v = api.signed(&owner, "GET", &format!("/api/computers/{id}"), None)?;
    s.ok("nor does its owner's restart: the ledger refuses it too, and it stays asleep", r.status == 403 && r.text.contains("a guest pays for nothing") && v.body["phase"] == "asleep", &r);
    start_line_checks(s, &id);
    Ok(())
}

const ROOM_CHECKS: [&str; 6] = [
    "a start whose newest save no longer fits its disk (the lever's fail-restore) sets that save aside and comes up from the one before, at once, no strike",
    "its owner is told plainly that its newest save didn't fit, where it went back to, and that the newer files can still be exported",
    "the save set aside is kept through the saves after it, its view says so, and its owner's export copies it beside the newest save, each record as stored",
    "with no save before it, a save that does not fit is a strike as before: it won't wake, nothing set aside, never started with nothing",
    "its owner's wake makes that one start and answers starting: the start from the save before is its alarm's, never the wake's to wait for",
    "the node crashed as its wake's start fails on the newest save, its isolate gone before it set that save aside (the lever's stall-failing-start): the node back, its alarms alone carry it on: that start made again, the save set aside as it fails again, and the start from the save before comes up",
];

/// A save that no longer fits its computer's disk (Paul, 2026-11-20:
/// "rollback is preferred to being stuck"; docs/computers.md, "Saves and
/// what a wake restores"): the lever's `fail-restore` stops each restore
/// of the newest as the sandbox runtime's guard does. The start sets that
/// save aside and starts again at once from the one before, no strike;
/// its owner is told it went back for want of room, and where, and the
/// save set aside is kept and exported. With no save before it, a strike
/// as before: it ends `wont_wake`, never started with nothing. Before
/// this, each such start was a strike, and it ended `wont_wake`.
/// The wake that finds the bad save makes that one start and answers
/// `starting`: the start from the save before is its alarm's (FIN-1176),
/// so a request waits for one start at most; and a crash of the node as
/// that start fails, before it set the save aside, is its alarms' to carry
/// to the save before once the node is back, no request driving it.
pub fn computer_room(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("computer-room", &[crate::Need::Computers, crate::Need::Levers]) {
        return Ok(());
    }
    let owner = api.person()?;
    let (id, ok) = computer_saved(s, api, &owner, 2)?;
    let saves = lever(api, &id, "saves")?.body["saves"].clone();
    let (newest, older) = (saves[0].clone(), saves[1].clone());
    anyhow::ensure!(ok && newest["number"] == 2 && older["number"] == 1, "two saves, 2 of the life that came up from 1: {saves}");
    let life = newest["generation"].clone();
    let failing = lever_with(api, &id, json!({ "op": "fail-restore", "save": 2 }))?;
    let view = || api.signed(&owner, "GET", &format!("/api/computers/{id}"), None).map(|r| r.body).unwrap_or(Value::Null);
    // patient: a wake that waited for the start after its own (before
    // FIN-1176) is read whole, and says so
    let woke = api.patient(WAKE + WAKE).signed(&owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})))?;
    let mut v = Value::Null;
    let up = s.eventually(WAKE + WAKE, || {
        v = view();
        v["phase"] == "awake" || v["phase"] == "wont_wake"
    });
    let kept = lever(api, &id, "saves")?.body;
    let aside = &kept["aside"][0];
    s.ok(
        ROOM_CHECKS[0],
        failing.status == 200
            && up
            && v["phase"] == "awake"
            && v["restored"]["save"] == older["id"]
            && v["restored"]["rollback"] == true
            && kept["failures"] == 0
            && aside["id"] == newest["id"]
            && aside["tooBig"] == true
            && aside["setAsideMs"].is_i64(),
        json!({ "view": v, "saves": kept["saves"], "aside": kept["aside"], "failures": kept["failures"] }),
    );
    // its answer as its first start failed over: starting, a start past the
    // life before (the one that failed, or the alarm's already under way)
    let answered = woke.body["generation"].as_u64().unwrap_or(0);
    s.ok(
        ROOM_CHECKS[4],
        woke.status == 200 && woke.body["phase"] == "starting" && answered > life.as_u64().unwrap_or(u64::MAX) && v["generation"].as_u64().is_some_and(|g| g >= answered),
        json!({ "woke": woke.body, "up": v["generation"] }),
    );
    let told = notice(&v, "went_back");
    let words = api.signed(&owner, "GET", "/api/notices", None)?;
    let said = words.body["notices"].as_array().into_iter().flatten().find(|n| n["kind"] == "went_back").cloned().unwrap_or(Value::Null);
    s.ok(
        ROOM_CHECKS[1],
        told["life"] == life
            && told["tooBig"] == true
            && told["save"] == 1
            && told["savedAt"] == older["atMs"]
            && said["title"] == "Your computer's newest save didn't fit its disk"
            && said["text"].as_str().is_some_and(|t| t.starts_with("It went back to its save from ") && t.contains("you can still export them in Settings")),
        json!({ "notice": told, "said": said }),
    );
    // a newer save (its sleep's) kept: the one set aside is still exported
    let _ = lever_with(api, &id, json!({ "op": "fail-restore", "save": 0 }));
    let (slept, after) = put_to_sleep(s, api, &owner, &id);
    let kept = lever(api, &id, "saves")?.body;
    let listed = after["saves"].as_array().into_iter().flatten().find(|s| s["number"] == 2).cloned().unwrap_or(Value::Null);
    let exported = super::admin::exported_save(s, api, &owner, &id, &kept["saves"][0], &kept["aside"][0])?;
    s.ok(
        ROOM_CHECKS[2],
        slept && kept["saves"][0]["number"] == 3 && kept["aside"][0]["id"] == newest["id"] && listed["setAside"].is_i64() && exported["ok"] == true,
        json!({ "listed": listed, "exported": exported, "saves": kept["saves"] }),
    );
    // with no save before it: a strike, as before
    let alone = api.person()?;
    let (lone, ok) = computer_saved(s, api, &alone, 1)?;
    let failing = lever_with(api, &lone, json!({ "op": "fail-restore", "save": 1 }))?;
    let _ = api.signed(&alone, "POST", &format!("/api/computers/{lone}/wake"), Some(&json!({})));
    let mut gave_up = Value::Null;
    let stuck = s.eventually(Duration::from_secs(180), || {
        gave_up = api.signed(&alone, "GET", &format!("/api/computers/{lone}"), None).map(|r| r.body).unwrap_or(Value::Null);
        gave_up["phase"] == "wont_wake"
    });
    let kept = lever(api, &lone, "saves")?.body;
    s.ok(
        ROOM_CHECKS[3],
        ok && failing.status == 200 && stuck && kept["saves"].as_array().is_some_and(|l| l.len() == 1 && l[0]["number"] == 1) && kept.get("aside").is_none() && kept["restored"]["generation"] == 1,
        json!({ "view": gave_up, "saves": kept["saves"], "restored": kept["restored"] }),
    );
    let _ = lever_with(api, &lone, json!({ "op": "fail-restore", "save": 0 }));
    // the node crashes as a wake's start fails on the newest save: stored
    // as failing (`destroying`), and its isolate goes before it sets that
    // save aside or says why (the lever's stall-failing-start holds it in
    // that gap). The node back, no request drives it: its alarm (the
    // lever's alarm-in) takes it over, that start failed (cell `adopt`);
    // the start made again fails on that save, sets it aside, and the next
    // alarm makes the start from the save before (generations g, g+1, g+2)
    if s.hosted() {
        s.skip(ROOM_CHECKS[5], "it crashes the node");
        return Ok(());
    }
    let other = api.person()?;
    let (cut, ok) = computer_saved(s, api, &other, 2)?;
    let saves = lever(api, &cut, "saves")?.body["saves"].clone();
    let failing = lever_with(api, &cut, json!({ "op": "fail-restore", "save": saves[0]["number"] }))?;
    let stall = lever_with(api, &cut, json!({ "op": "stall-failing-start", "ms": 600_000 }))?;
    // its wake waits on the stall: given up on here, as a page's would be
    let _ = api.impatient(Duration::from_secs(20)).signed(&other, "POST", &format!("/api/computers/{cut}/wake"), Some(&json!({})));
    let mut held = Value::Null;
    let gap = s.eventually(Duration::from_secs(60), || {
        held = saves_of(api, &cut);
        held["phase"]["phase"] == "starting" && held["phase"]["destroying"] == true
    });
    let soon = lever_with(api, &cut, json!({ "op": "alarm-in", "ms": 5_000 }))?;
    s.crash()?;
    let fresh = s.start(false)?;
    let mut v = Value::Null;
    let up = s.eventually(WAKE + WAKE, || {
        v = fresh.signed(&other, "GET", &format!("/api/computers/{cut}"), None).map(|r| r.body).unwrap_or(Value::Null);
        v["phase"] == "awake" || v["phase"] == "wont_wake"
    });
    let kept = lever(&fresh, &cut, "saves")?.body;
    s.ok(
        ROOM_CHECKS[5],
        ok && saves[0]["number"] == 2
            && failing.status == 200
            && stall.status == 200
            && gap
            && held["aside"].as_array().is_none_or(|a| a.is_empty())
            && soon.status == 200
            && up
            && v["phase"] == "awake"
            && v["restored"]["save"] == saves[1]["id"]
            && v["restored"]["rollback"] == true
            && held["phase"]["generation"].as_u64().is_some_and(|g| kept["restored"]["generation"] == g + 2)
            && kept["aside"][0]["id"] == saves[0]["id"]
            && kept["failures"] == 0,
        json!({ "held": held, "view": v, "saves": kept["saves"], "aside": kept["aside"], "failures": kept["failures"] }),
    );
    let _ = lever_with(&fresh, &cut, json!({ "op": "fail-restore", "save": 0 }));
    Ok(())
}

const DAMAGE_CHECKS: [&str; 2] = [
    "a start whose restore comes in damaged (the lever's damage-restores) asks again and comes up from that same save: never found unusable, no rollback, no strike",
    "a save whose copy in R2 is really bad (the lever's damage-stored) is found unusable as before, and the start comes up from the save before it",
];

/// A computer's restores (FIN-784; cell/backups.mjs): bytes damaged on
/// their way into its container, the right length with the wrong contents
/// (FIN-775), are asked again, and a save is found unusable only once every
/// try came damaged. Before this, the first damaged restore marked a whole
/// save unusable, and went back to the save before.
/// Each start is its owner's restart, which restores the newest good save,
/// never a snapshot (a preview keeps one at each sleep), and each check
/// says it restored from the save.
pub fn computer_damage(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("computer-damage", &[crate::Need::Computers, crate::Need::Levers]) {
        return Ok(());
    }
    let owner = api.person()?;
    let (id, ok) = computer_saved(s, api, &owner, 1)?;
    let within = if s.hosted() { HOSTED_WAKE } else { WAKE + WAKE };
    let view = || api.signed(&owner, "GET", &format!("/api/computers/{id}"), None).map(|r| r.body).unwrap_or(Value::Null);
    // the lines its nodes logged (a hosted run reads none)
    let lines = |s: &Suite, what: &str| super::vault::logs(s).matches(what).count();
    let generation = |v: &Value| v["generation"].as_u64().unwrap_or(0);
    let from_save = |v: &Value, save: &Value| v["phase"] == "awake" && v["restored"]["from"] == "backup" && v["restored"]["save"] == save["id"];
    // woken from save 1, then restarted with its home's restore damaged: its
    // restart's save, restored from on its second try
    let _ = api.signed(&owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})));
    let up = s.eventually(within, || view()["phase"] == "awake");
    let asked = lines(s, r#""restore":"asked again""#);
    let damaging = lever_with(api, &id, json!({ "op": "damage-restores", "times": 1 }))?;
    let (r, v, done) = restart_followed(s, api, &owner, &id, generation(&view()), within)?;
    let kept = lever(api, &id, "saves")?.body;
    // its damage was spent on the way (a lever's pull answers what the last left)
    let spent = lever_with(api, &id, json!({ "op": "damage-restores", "times": 0 }))?.body;
    s.ok(
        DAMAGE_CHECKS[0],
        ok && up
            && damaging.status == 200
            && spent["unspent"] == 0
            && r.status == 200
            && done
            && kept["saves"][0]["number"] == 2
            && from_save(&v, &kept["saves"][0])
            && v["restored"]["rollback"] == false
            && kept["failures"] == 0
            && kept["saves"].as_array().is_some_and(|l| l.iter().all(|s| s["unusable"] == false))
            && (s.hosted() || lines(s, r#""restore":"asked again""#) > asked),
        json!({ "view": v, "saves": kept["saves"], "failures": kept["failures"], "damaging": damaging.body, "spent": spent }),
    );
    // put to sleep, its newest save's copy in R2 damaged, and restarted:
    // asleep, it saves nothing more, so its start restores that save
    let (slept, _) = put_to_sleep(s, api, &owner, &id);
    let saved = lever(api, &id, "saves")?.body;
    let newest = saved["saves"][0].clone();
    let damaging = lever_with(api, &id, json!({ "op": "damage-stored", "save": newest["number"] }))?;
    let (r, v, done) = restart_followed(s, api, &owner, &id, generation(&view()), within)?;
    let kept = lever(api, &id, "saves")?.body;
    // the save before it a start restores: the newest not found unusable
    let before = kept["saves"].as_array().and_then(|l| l.iter().skip(1).find(|s| s["unusable"] == false)).cloned().unwrap_or(Value::Null);
    s.ok(
        DAMAGE_CHECKS[1],
        slept
            && damaging.status == 200
            && r.status == 200
            && done
            && newest["number"] == 3
            && before["number"] == 2
            && from_save(&v, &before)
            && v["restored"]["rollback"] == true
            && kept["saves"][0]["id"] == newest["id"]
            && kept["saves"][0]["unusable"] == true
            && kept["failures"] == 0,
        json!({ "view": v, "saves": kept["saves"], "failures": kept["failures"], "damaging": damaging.body }),
    );
    Ok(())
}

/// A computer of `owner`'s made and woken `lives` times, each life put to
/// sleep, so saved: its id, and whether each came up and slept.
fn computer_saved(s: &Suite, api: &Api, owner: &crate::Keys, lives: u32) -> Result<(String, bool)> {
    let made = api.signed(owner, "POST", "/api/computers", Some(&json!({})))?;
    let id = made.body["computer"].as_str().unwrap_or("").to_string();
    let mut ok = made.status == 200;
    for _ in 0..lives {
        let _ = api.signed(owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})));
        ok &= s.eventually(WAKE, || phase(api, owner, &id) == "awake");
        let (slept, _) = put_to_sleep(s, api, owner, &id);
        ok &= slept;
    }
    Ok((id, ok))
}

const START_LINE_CHECKS: [&str; 4] = [
    "each start of its computer writes one log line at most, plain and bounded, naming the computer by its id alone",
    "its first start, woken by its agent's join, logs a fresh path, ready, its guest heard",
    "a wake after a sleep that saved logs a whole restore (this fleet takes no snapshots) with the bytes it restored, each step's time from the wake in order, to its guest's first turn",
    "a start that fails logs that it failed, and where",
];

/// Its starts' lines (docs/computers.md, "The start line"), as the run's
/// node logs have them: one at most per start (a start whose isolate the
/// lane crashed has none), the first start's fresh, a whole restore after
/// a sleep that saved, and the `fail-starts` lever's starts failed. This
/// fleet takes no snapshots: a snapshot wake's line is the core's test
/// (`start_line::every_start_writes_one_line_with_its_path`).
fn start_line_checks(s: &mut Suite, id: &str) {
    let logs = super::vault::logs(s);
    let lines: Vec<(usize, Value)> = logs
        .lines()
        .filter_map(|l| l.find(r#"{"start":{"generation":"#).map(|at| &l[at..]))
        .filter_map(|l| {
            let mut read = serde_json::Deserializer::from_str(l).into_iter::<Value>();
            read.next().and_then(Result::ok).map(|v| (read.byte_offset(), v))
        })
        .filter(|(_, v)| v["computer"] == id)
        .collect();
    let starts: Vec<&Value> = lines.iter().map(|(_, v)| &v["start"]).collect();
    let mut generations: Vec<u64> = starts.iter().filter_map(|l| l["generation"].as_u64()).collect();
    generations.sort_unstable();
    let once = generations.windows(2).all(|w| w[0] < w[1]) && generations.len() == lines.len();
    let plain = lines.iter().all(|(len, v)| *len <= fragment_core::computer::start_line::LINE_MAX_BYTES && v.as_object().is_some_and(|o| o.len() == 2) && ["ready", "failed", "replaced"].iter().any(|e| v["start"]["end"] == *e));
    s.ok(START_LINE_CHECKS[0], lines.len() >= 4 && once && plain, json!({ "generations": generations, "lines": lines.len() }));
    let first = starts.iter().find(|l| l["generation"] == 1);
    let ms = |l: &Value, k: &str| l[k].as_i64();
    s.ok(
        START_LINE_CHECKS[1],
        first.is_some_and(|l| l["end"] == "ready" && l["path"] == "fresh" && l["woke"] == "joined" && ms(l, "readyMs").is_some() && ms(l, "heardMs").is_some() && l.get("why").is_none() && l.get("upMs").is_none()),
        json!(first),
    );
    let in_order = |l: &Value| {
        let steps: Vec<Option<i64>> = ["beganMs", "upMs", "dataMs", "readyMs", "turnMs"].iter().map(|k| ms(l, k)).collect();
        steps.iter().all(Option::is_some) && steps.windows(2).all(|w| w[0] <= w[1]) && ms(l, "heardMs").is_some()
    };
    let restored = starts.iter().find(|l| l["end"] == "ready" && l["path"] == "restore" && l["why"] == "off" && l["woke"] == "owner" && l["bytes"].as_u64().is_some_and(|b| b > 0) && in_order(l));
    s.ok(START_LINE_CHECKS[2], restored.is_some(), json!({ "restored": restored, "restores": starts.iter().filter(|l| l["path"] == "restore").collect::<Vec<_>>() }));
    let failed: Vec<&&Value> = starts.iter().filter(|l| l["end"] == "failed" && l["failed"] == "start" && l["path"] == "restore" && l.get("readyMs").is_none()).collect();
    s.ok(START_LINE_CHECKS[3], failed.len() >= 2, json!(failed));
}
