//! The `relay` runtime against a scripted Hermes gateway (tests/support/
//! hermes.rs, which dials and turns as Hermes v0.21.5's does) and the fake
//! fragment API. Method: the scripted gateway dials the bridge's Relay with
//! its token; people speak in chats; the chats' records show what Hermes
//! did, translated.

mod support;

use std::net::SocketAddr;
use std::time::Duration;

use serde_json::{json, Value};

use fragment_bridge::records;
use fragment_bridge::runtime::relay::{wire, Relay, RelayConfig};
use support::fake::{person, Fake, World};
use support::hermes::Hermes;

const WAIT: u64 = 10_000;
const SECRET: &str = "0123456789abcdef0123456789abcdef";

/// A port of the test's own, bound for as long as it is held: each life of
/// its bridge listens on a clone (`relay`), so no other socket takes the
/// port before the first life or between two, as one picked and let go may.
fn bound_port() -> std::net::TcpListener {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap()
}

fn relay(port: &std::net::TcpListener, dir: &std::path::Path) -> Box<Relay> {
    let listen = port.local_addr().unwrap();
    Box::new(Relay { config: RelayConfig { listen, gateway_id: "computer-test".into(), secret: SECRET.into(), media_dir: dir.join("relay-media"), media_max_bytes: fragment_bridge::limits::SCRATCH_MAX_BYTES, media_local: true, home: None }, listener: port.try_clone().unwrap() })
}

fn replies(w: &World, chat: &str) -> Vec<Value> {
    w.bodies(chat, "chat", "reply")
}

async fn setup(name: &str, agents: &[&str]) -> (Fake, support::Running, Hermes, std::path::PathBuf) {
    let fake = Fake::start("127.0.0.1:0", agents).await;
    let dir = support::dir(name);
    let port = bound_port();
    let listen = port.local_addr().unwrap();
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), relay(&port, &dir));
    let hermes = Hermes::spawn(listen, "computer-test", SECRET);
    (fake, bridge, hermes, dir)
}

/// A card's life in the expiry tests: the bridge's prompt life and the
/// scripted Hermes' approval timeout, the same, as the Hermes image sets
/// both (`HERMES_BOOT_CARD_TIMEOUT_S`).
const CARD_MS: u64 = 1_500;

fn card_settings() -> fragment_bridge::engine::Settings {
    fragment_bridge::engine::Settings { prompt_ttl_ms: CARD_MS, ..support::settings() }
}

/// Goal: Hermes' turn reaches the chat as the bridge's records: its tool
/// calls' ends as steps, its draft frames as the chat's drafts, its final
/// send as the reply, its reactions as the turn's end.
#[tokio::test]
async fn a_reply_with_steps_and_drafts() {
    let (fake, bridge, hermes, _dir) = setup("relay-reply", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let said = fake.say(&chat, &person("paul"), json!({ "text": "use a tool please" }));
    let turn = records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    fake.until(WAIT, "the turn's end", |w| !w.bodies(&chat, "work", "turn.end").is_empty()).await;
    fake.with(|w| {
        assert_eq!(replies(w, &chat), vec![json!({ "text": "echo: [paul] use a tool please", "turn": turn })]);
        // each call its tool, what it does, and its preview; its progress
        // text is no step
        let steps: Vec<(String, String, String)> = w.bodies(&chat, "work", "turn.step").iter().map(|s| (s["tool"].as_str().unwrap().into(), s["category"].as_str().unwrap().into(), s["args"].as_str().unwrap().into())).collect();
        assert_eq!(steps, vec![("terminal".into(), "shell".into(), "ls".into()), ("web_search".into(), "web".into(), "x".into())]);
        let reply = "echo: [paul] use a tool please";
        let partial = w.drafts.iter().filter(|d| d.2 == turn).filter_map(|d| d.3.as_deref()).any(|t| t.len() < reply.len() && reply.starts_with(t));
        assert!(partial, "Hermes' draft frames are the chat's drafts: {:?}", w.drafts);
        assert_eq!(w.bodies(&chat, "work", "turn.end")[0]["outcome"], "idle");
    });
    hermes.with(|s| {
        let e = &s.heard[0];
        assert_eq!(e["source"]["profile"], "juniper--k3x9", "routed to the agent's profile");
        assert_eq!(e["source"]["chat_id"], wire::chat_id(&chat, "juniper--k3x9", None));
        assert_eq!(e["source"]["user_name"], "paul");
        assert_eq!(e["message_id"], turn);
    });
    bridge.stop().await;
}

/// Goal (FIN-508, a session per room): what an agent's door heard in two
/// rooms of its chat reaches Hermes as two chats of their own (each its
/// own session), each said by its speaker by name, door and room, told
/// where it is and what was said there just before; its owner's words on
/// the chat's page stay the chat's own. The same record unstamped (no
/// door's: `author`), in a chat that is no door of the agent's, is its
/// carrier's, in no room.
#[tokio::test]
async fn each_room_of_a_door_is_a_chat_of_its_own_to_hermes() {
    let (fake, bridge, hermes, _dir) = setup("relay-rooms", &["juniper"]).await;
    let door = fake.connector("slack", "juniper", Some("slack"));
    let plain = fake.connector("plain", "juniper", None);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 3).await;
    let heard = |room: &str, from: &str, who: &str, text: &str| {
        json!({ "text": text, "to": ["npub1juniper"], "heard": { "via": "slack", "from": from, "name": who },
                "room": { "id": room, "name": format!("#{}", room.to_lowercase()) }, "context": [{ "name": "Sam", "text": "deploy started" }] })
    };
    let turn = |chat: &str, said: &Value| records::turn_id("juniper--k3x9", chat, "chat", said["seq"].as_u64().unwrap());
    let ended = |w: &World, chat: &str, t: &str| w.bodies(chat, "work", "turn.end").iter().any(|e| e["turn"] == t);
    let a = fake.say_as_door(&door, "npub1slack", heard("C0123", "U0456", "Maple", "is it green?"));
    fake.until(WAIT, "the first room's turn", |w| ended(w, &door, &turn(&door, &a))).await;
    let b = fake.say_as_door(&door, "npub1slack", heard("D0789", "U0789", "Rowan", "hello"));
    fake.until(WAIT, "the second room's turn", |w| ended(w, &door, &turn(&door, &b))).await;
    let c = fake.say(&door, "npub1paul", json!({ "text": "from the page" }));
    fake.until(WAIT, "the page's turn", |w| ended(w, &door, &turn(&door, &c))).await;
    let d = fake.say(&plain, "npub1plain", heard("C0123", "U0456", "Maple", "not through a door"));
    fake.until(WAIT, "the plain chat's turn", |w| ended(w, &plain, &turn(&plain, &d))).await;
    hermes.with(|s| {
        let of = |t: &str| s.heard.iter().find(|e| e["message_id"] == t).cloned().expect("heard");
        let (a, b, c, d) = (of(&turn(&door, &a)), of(&turn(&door, &b)), of(&turn(&door, &c)), of(&turn(&plain, &d)));
        assert_eq!(a["source"]["chat_id"], wire::chat_id(&door, "juniper--k3x9", Some("C0123")));
        assert_eq!(b["source"]["chat_id"], wire::chat_id(&door, "juniper--k3x9", Some("D0789")));
        assert_eq!(c["source"]["chat_id"], wire::chat_id(&door, "juniper--k3x9", None), "the page's: the chat's own");
        assert_eq!(d["source"]["chat_id"], wire::chat_id(&plain, "juniper--k3x9", None), "no door: no room");
        assert_eq!((a["source"]["user_name"].as_str(), a["source"]["user_id"].as_str()), (Some("Maple · Slack · #c0123"), Some("slack:U0456")));
        assert_eq!(d["source"]["user_id"], "npub1plain", "its carrier's");
        let context = |e: &Value| e["context"].as_array().into_iter().flatten().filter_map(|i| i["text"].as_str()).collect::<Vec<_>>().join("\n");
        assert!(context(&a).contains("You are in Slack #c0123") && context(&a).contains("Maple is not your owner.") && context(&a).contains("> Sam: deploy started"), "{}", context(&a));
        assert!(!context(&c).contains("You are in"), "the page's turn is told no room: {}", context(&c));
    });
    fake.with(|w| assert_eq!(replies(w, &door).iter().find(|r| r["turn"] == turn(&door, &a)).map(|r| r["text"].clone()), Some(json!("echo: [Maple · Slack · #c0123] is it green?"))));
    bridge.stop().await;
}

/// Goal (FIN-1293, voice bubbles): a chat that is its agent's Telegram door
/// is a Telegram chat to Hermes. Every inbound there says `source.platform`
/// `telegram`: its owner's words the door relays, and theirs on the chat's
/// page, so the chat is one session. Hermes' own `text_to_speech` then makes
/// a voice bubble's Ogg Opus there (`OPUS_VOICE_PLATFORMS`). Its turns end at
/// Hermes' Telegram reactions (`👍`, or `👎` for a failed one), and a Stop
/// there names its Telegram session. Any other chat stays `relay`, its turns
/// ending at `✅`.
#[tokio::test]
async fn a_telegram_door_chat_is_a_telegram_chat_to_hermes() {
    let (fake, bridge, hermes, _dir) = setup("relay-telegram", &["juniper"]).await;
    hermes.with(|s| s.turn_ms = 200);
    let door = fake.connector("telegram", "juniper", Some("telegram"));
    let plain = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 3).await;
    let relayed = |text: &str| json!({ "text": text, "to": ["npub1juniper"], "relayed": { "via": "telegram", "for": "npub1paul", "agent": "juniper--k3x9" } });
    let turn = |chat: &str, said: &Value| records::turn_id("juniper--k3x9", chat, "chat", said["seq"].as_u64().unwrap());
    let end = |w: &World, chat: &str, t: &str| w.bodies(chat, "work", "turn.end").into_iter().find(|e| e["turn"] == t);
    let a = turn(&door, &fake.say_as_door(&door, "npub1telegram", relayed("hello from telegram")));
    fake.until(WAIT, "the relayed message's turn", |w| end(w, &door, &a).is_some()).await;
    let b = turn(&door, &fake.say(&door, "npub1paul", json!({ "text": "from the page" })));
    fake.until(WAIT, "the page's turn", |w| end(w, &door, &b).is_some()).await;
    let c = turn(&door, &fake.say_as_door(&door, "npub1telegram", relayed("fail please")));
    fake.until(WAIT, "the failed turn", |w| end(w, &door, &c).is_some()).await;
    let d = turn(&plain, &fake.say(&plain, &person("paul"), json!({ "text": "hello from the web" })));
    fake.until(WAIT, "the plain chat's turn", |w| end(w, &plain, &d).is_some()).await;
    let slow = turn(&door, &fake.say_as_door(&door, "npub1telegram", relayed("slow please")));
    fake.until(WAIT, "a draft", |w| w.drafts.iter().any(|x| x.2 == slow)).await;
    fake.say(&door, "npub1paul", json!({ "kind": "stop", "turn": slow }));
    fake.until(WAIT, "the stopped turn's end", |w| end(w, &door, &slow).is_some()).await;
    fake.with(|w| {
        assert_eq!(end(w, &door, &a).unwrap()["outcome"], "idle", "its turn ends at 👍");
        assert_eq!(replies(w, &door).iter().find(|r| r["turn"] == a).map(|r| r["text"].clone()), Some(json!("echo: [paul] hello from telegram")));
        assert_eq!(end(w, &door, &b).unwrap()["outcome"], "idle");
        assert_eq!(end(w, &door, &c).unwrap()["outcome"], "error", "a failed one at 👎");
        assert_eq!(end(w, &plain, &d).unwrap()["outcome"], "idle", "another chat's at ✅");
        assert_eq!(end(w, &door, &slow).unwrap()["outcome"], "stopped");
    });
    hermes.with(|s| {
        let of = |t: &str| s.heard.iter().find(|e| e["message_id"] == t).cloned().unwrap_or_else(|| panic!("Hermes heard {t}: {:?}", s.heard));
        for t in [&a, &b, &c, &slow] {
            assert_eq!(of(t)["source"]["platform"], wire::TELEGRAM, "the Telegram door's chat: {}", of(t));
            assert_eq!(of(t)["source"]["chat_id"], wire::chat_id(&door, "juniper--k3x9", None));
        }
        assert_eq!(of(&d)["source"]["platform"], wire::PLATFORM, "any other chat: {}", of(&d));
        assert_eq!(s.interrupt_keys, vec![wire::session_key("juniper--k3x9", wire::TELEGRAM, &wire::chat_id(&door, "juniper--k3x9", None))], "the Stop names its Telegram session");
        assert_eq!(s.interrupt_keys[0], format!("agent:juniper--k3x9:telegram:group:{}", wire::chat_id(&door, "juniper--k3x9", None)));
        assert_eq!(s.interrupted, 1);
        assert!(s.refused.is_empty(), "none refused: {:?}", s.refused);
    });
    // said while Hermes is away: handed at its next dial, after both
    // platforms' descriptors, and let in
    let dials = hermes.with(|s| {
        s.away = true;
        s.dials
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let later = turn(&door, &fake.say_as_door(&door, "npub1telegram", relayed("while you were away")));
    tokio::time::sleep(Duration::from_millis(300)).await;
    hermes.with(|s| s.away = false);
    support::until(WAIT, "Hermes dialed again", || hermes.with(|s| s.dials > dials)).await;
    fake.until(WAIT, "the turn said while it was away", |w| end(w, &door, &later).is_some()).await;
    fake.with(|w| assert_eq!(end(w, &door, &later).unwrap()["outcome"], "idle", "let in at the dial: {:?}", hermes.with(|s| s.refused.clone())));
    hermes.with(|s| assert!(s.refused.is_empty(), "none refused: {:?}", s.refused));
    bridge.stop().await;
}

/// Goal (FIN-1293): a Telegram door unlinked while its chat's turn runs
/// (its agent still in the chat, its owner too). A `/steer` goes into the
/// running turn's own Telegram session; the chat is `relay` after it, and
/// its turns still end, though Hermes, which heard the chat say `telegram`
/// this life, ends them at Telegram's `👍` (its `_ack_emoji`).
#[tokio::test]
async fn an_unlinked_telegram_doors_chat_is_relay_and_its_turns_still_end() {
    let (fake, bridge, hermes, _dir) = setup("relay-telegram-unlinked", &["juniper"]).await;
    hermes.with(|s| s.turn_ms = 300);
    let door = fake.connector("telegram", "juniper", Some("telegram"));
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let relayed = json!({ "text": "slow please", "to": ["npub1juniper"], "relayed": { "via": "telegram", "for": "npub1paul", "agent": "juniper--k3x9" } });
    let turn = |said: &Value| records::turn_id("juniper--k3x9", &door, "chat", said["seq"].as_u64().unwrap());
    let end = |w: &World, t: &str| w.bodies(&door, "work", "turn.end").into_iter().find(|e| e["turn"] == t);
    let slow = turn(&fake.say_as_door(&door, "npub1telegram", relayed));
    fake.until(WAIT, "a draft", |w| w.drafts.iter().any(|x| x.2 == slow)).await;
    // unlinked: the door gone from the agent's row. A real unlink announces
    // nothing: the chat's view is read again past `VIEW_TTL_MS`. Here a join
    // stands in for that wait: it makes the view stale
    // (`Reader::look_again`), so the chat's next record reads it again.
    fake.with(|w| w.fragments.get_mut(&door).expect("the door's chat").members.iter_mut().filter(|m| m.principal == "npub1juniper").for_each(|m| m.door = None));
    fake.with(|w| w.append("juniper--k3x9", "tasks", "npub1juniper", json!({ "kind": "joined", "fragment": door })));
    tokio::time::sleep(Duration::from_millis(500)).await;
    fake.say(&door, "npub1paul", json!({ "kind": "command", "command": "steer", "args": "use blue" }));
    support::until(WAIT, "the steer heard", || hermes.with(|s| !s.steered.is_empty())).await;
    fake.until(WAIT, "the slow turn's end", |w| end(w, &slow).is_some()).await;
    let after = turn(&fake.say(&door, "npub1paul", json!({ "text": "after the unlink" })));
    fake.until(WAIT, "the turn after the unlink", |w| end(w, &after).is_some()).await;
    fake.with(|w| {
        assert_eq!(end(w, &slow).unwrap()["outcome"], "idle", "{:?}", end(w, &slow));
        assert_eq!(end(w, &after).unwrap()["outcome"], "idle", "it ends at Hermes' 👍 though its chat says relay: {:?}", end(w, &after));
    });
    hermes.with(|s| {
        let chat = wire::chat_id(&door, "juniper--k3x9", None);
        let steer = s.heard.iter().find(|e| e["text"].as_str().is_some_and(|t| t.starts_with("/steer "))).cloned().expect("the steer heard");
        assert_eq!((&steer["source"]["platform"], &steer["source"]["chat_id"]), (&json!(wire::TELEGRAM), &json!(chat)), "into the running turn's Telegram session: {steer}");
        let next = s.heard.iter().find(|e| e["message_id"] == after.as_str()).cloned().expect("the turn after heard");
        assert_eq!(next["source"]["platform"], wire::PLATFORM, "its chat is relay once its door is gone: {next}");
        assert_eq!(s.platform_by_chat.get(&chat).map(String::as_str), Some(wire::TELEGRAM), "Hermes still takes the chat for a Telegram one, and acks it so");
        assert_eq!(s.steered, vec!["use blue".to_string()]);
    });
    bridge.stop().await;
}

/// Goal (FIN-1293): a routine that fires in a Telegram door's chat before
/// anything was said there this life (a computer its routine woke) runs in
/// that chat's Telegram session, as the chat's members say (the driver
/// reads the chat a task names); a routine in any other chat is `relay`.
/// A task the agent ignores (an answer another agent posted) reads no
/// chat, so one whose chat does not read holds up none behind it.
#[tokio::test]
async fn a_routine_in_a_telegram_doors_chat_is_telegram() {
    let (fake, bridge, hermes, _dir) = setup("relay-telegram-routine", &["juniper"]).await;
    let door = fake.connector("telegram", "juniper", Some("telegram"));
    let plain = fake.chat("talk", &["juniper"]);
    let hush = fake.chat("hush", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 4).await;
    let routine = |chat: &str, text: &str| {
        let fired = fake.with(|w| w.append("juniper--k3x9", "tasks", "npub1juniper", json!({ "kind": "routine", "text": text, "chat": chat })));
        records::turn_id("juniper--k3x9", "juniper--k3x9", "tasks", fired["seq"].as_u64().unwrap())
    };
    let end = |w: &World, chat: &str, t: &str| w.bodies(chat, "work", "turn.end").into_iter().find(|e| e["turn"] == t);
    // invalid: another agent's answer, which the agent ignores, naming a
    // chat whose members answer 503 for as long as this test runs
    fake.with(|w| {
        w.fail_members_of.insert(hush.clone(), 10_000);
        w.append("juniper--k3x9", "tasks", "npub1rowan", json!({ "kind": "answer", "chat": hush, "text": "not yours", "by": "npub1rowan", "name": "rowan", "hop": 1 }));
    });
    let tg = routine(&door, "water the plants");
    let web = routine(&plain, "feed the cat");
    fake.until(WAIT, "both routines' ends", |w| end(w, &door, &tg).is_some() && end(w, &plain, &web).is_some()).await;
    fake.with(|w| {
        assert_eq!(end(w, &door, &tg).unwrap()["outcome"], "idle", "{:?}", end(w, &door, &tg));
        assert_eq!(end(w, &plain, &web).unwrap()["outcome"], "idle", "{:?}", end(w, &plain, &web));
    });
    hermes.with(|s| {
        let of = |t: &str| s.heard.iter().find(|e| e["message_id"] == t).cloned().unwrap_or_else(|| panic!("Hermes heard {t}: {:?}", s.heard));
        assert_eq!((&of(&tg)["source"]["platform"], &of(&tg)["source"]["chat_id"]), (&json!(wire::TELEGRAM), &json!(wire::chat_id(&door, "juniper--k3x9", None))), "the Telegram door's routine: {}", of(&tg));
        assert_eq!(of(&web)["source"]["platform"], wire::PLATFORM, "any other chat's: {}", of(&web));
    });
    bridge.stop().await;
}

/// Goal: a turn ends at its `❌` though it said nothing (only a `✅`
/// waits for something said: the startup gate's empty bracket's), with no
/// clock; Hermes' notice after it is no step of the failed turn's but a
/// message of its own.
#[tokio::test]
async fn a_failed_turn_ends_at_its_cross() {
    let (fake, bridge, _hermes, _dir) = setup("relay-fail", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let said = fake.say(&chat, &person("paul"), json!({ "text": "fail please" }));
    let turn = records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    let end = |w: &World| w.bodies(&chat, "work", "turn.end").into_iter().find(|e| e["turn"] == turn);
    fake.until(WAIT, "the turn's end, and the notice", |w| end(w).is_some() && !replies(w, &chat).is_empty()).await;
    fake.with(|w| {
        assert_eq!(end(w).unwrap()["outcome"], "error");
        assert!(w.bodies(&chat, "work", "turn.step").is_empty(), "the notice is no step");
        let notice = replies(w, &chat);
        assert_eq!(notice.len(), 1);
        assert_eq!(notice[0]["text"], support::hermes::FAILURE);
        assert_ne!(notice[0]["turn"], turn, "said after the turn's end, the notice is a turn of its own");
    });
    bridge.stop().await;
}

/// Goal (Skyler's agent on production, 2026-10-26: its routine every 15
/// minutes, which had nothing to tell, posted "⚠️ The model returned only a
/// silence marker for a message that needed a reply" each time): a routine
/// whose model answers exactly `[SILENT]` says nothing in its chat (no
/// reply, no notice; its tool's steps are still its steps) and ends idle,
/// as Hermes' own cron delivers nothing for it. A person's message answered
/// so still gets Hermes' warning, as its reply; a routine with something to
/// say says it. A restart runs the silent routine no more, whatever it did
/// not say.
#[tokio::test]
async fn a_routine_may_say_nothing() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("relay-silent");
    let port = bound_port();
    let listen = port.local_addr().unwrap();
    let cfg = support::config(&fake.url(), &dir, support::settings());
    let bridge = support::start(cfg.clone(), relay(&port, &dir));
    let hermes = Hermes::spawn(listen, "computer-test", SECRET);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let routine = |text: &str| {
        let fired = fake.with(|w| w.append("juniper--k3x9", "tasks", "npub1juniper", json!({ "kind": "routine", "text": text, "chat": chat })));
        records::turn_id("juniper--k3x9", "juniper--k3x9", "tasks", fired["seq"].as_u64().unwrap())
    };
    let said = |text: &str| records::turn_id("juniper--k3x9", &chat, "chat", fake.say(&chat, &person("paul"), json!({ "text": text }))["seq"].as_u64().unwrap());
    let ended = |w: &World, turn: &str| !work_of(w, &chat, turn, "turn.end").is_empty();
    let answer = |w: &World, turn: &str| replies(w, &chat).into_iter().filter(|r| r["turn"] == turn).map(|r| r["text"].clone()).collect::<Vec<_>>();

    // valid: a routine with nothing to tell, after a tool
    let quiet = routine("use a tool to check the shelf, silent unless it changed");
    fake.until(WAIT, "the silent routine's end", |w| ended(w, &quiet)).await;
    // invalid: a person's message answered with bare silence
    let asked = said("be silent");
    fake.until(WAIT, "the person's turn's end", |w| ended(w, &asked)).await;
    // a routine with something to tell
    let told = routine("water the plants");
    fake.until(WAIT, "the routine's reply", |w| !answer(w, &told).is_empty()).await;
    fake.with(|w| {
        assert_eq!(work_of(w, &chat, &quiet, "turn.end")[0]["outcome"], "idle", "it ends idle, at its ✅");
        assert!(answer(w, &quiet).is_empty(), "the silent routine says nothing: {:?}", replies(w, &chat));
        assert!(work_of(w, &chat, &quiet, "turn.notice").is_empty(), "nor a notice");
        assert_eq!(work_of(w, &chat, &quiet, "turn.step").len(), 2, "its tool's steps are its own still");
        assert_eq!(answer(w, &asked), vec![json!(wire::UNEXPECTED_SILENCE)], "a person's message answered with silence gets Hermes' warning");
        assert_eq!(work_of(w, &chat, &asked, "turn.end")[0]["outcome"], "idle");
        assert_eq!(answer(w, &told), vec![json!("echo: [your routine] water the plants")]);
    });
    bridge.stop().await;

    // restart: the next life runs the silent routine no more
    let bridge = support::start(cfg, relay(&port, &dir));
    let after = hermes.after(listen, "computer-test", SECRET);
    let next = routine("feed the cat");
    fake.until(WAIT, "the next routine's reply", |w| !answer(w, &next).is_empty()).await;
    fake.with(|w| {
        let starts = |t: &str| work_of(w, &chat, t, "turn.start").len();
        assert_eq!((starts(&quiet), starts(&asked), starts(&told), starts(&next)), (1, 1, 1, 1), "each ran once");
        assert!(answer(w, &quiet).is_empty());
    });
    after.with(|s| assert!(s.heard.iter().all(|e| e["message_id"] == next.as_str()), "the next life's Hermes heard the next routine alone: {:?}", s.heard));
    bridge.stop().await;
}

/// Goal (the finite-mono parity audit, 2026-10-09: Hermes' notices read as
/// steps named after their first word): a message Hermes sends that starts
/// with one of its notice glyphs is a `turn.notice` of its turn, never a
/// step nor a reply: its inactivity warning before the reply, and its
/// self-improvement review sent after the turn's `✅`, which is still that
/// turn's (Paul keeps these). The turn's one reply is its answer.
#[tokio::test]
async fn hermes_notices_are_notices() {
    let (fake, bridge, _hermes, _dir) = setup("relay-notices", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let said = fake.say(&chat, &person("paul"), json!({ "text": "notice this" }));
    let turn = records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    let notices = |w: &World| w.bodies(&chat, "work", "turn.notice");
    fake.until(WAIT, "the turn's end, and both notices", |w| !work_of(w, &chat, &turn, "turn.end").is_empty() && notices(w).len() == 2).await;
    fake.with(|w| {
        let got: Vec<(Value, Value, Value)> = notices(w).iter().map(|n| (n["turn"].clone(), n["category"].clone(), n["text"].clone())).collect();
        let stuck = support::hermes::STUCK.trim_start_matches("⚠️ ");
        assert_eq!(got, vec![(json!(turn), json!("warning"), json!(stuck)), (json!(turn), json!("memory"), json!("Self-improvement review: Memory updated"))]);
        let posted = &w.fragments[&chat].channels["work"].ids;
        assert!(posted.contains_key(&records::work_id(&turn, "n1")) && posted.contains_key(&records::work_id(&turn, "n2")), "numbered in the turn");
        assert!(w.bodies(&chat, "work", "turn.step").is_empty(), "no notice is a step");
        assert_eq!(replies(w, &chat), vec![json!({ "text": "echo: [paul] notice this", "turn": turn })], "its one reply, and no notice is one");
    });
    bridge.stop().await;
}

/// Goal (Paul on production, 2026-10-24: the words an agent said mid-turn
/// were cut to a step's 300 characters and folded into its steps, "I can't
/// read it all"; everything the agent says is a reply in the chat, and the
/// steps hold only tool steps): the model's text beside a tool call, which
/// Hermes' stream consumer sends at the tool boundary as a send answering
/// the turn (whatever its interim setting), is a reply of its own, whole,
/// posted before the step, whether the tool's progress reaches the bridge
/// after that send or before it (the step waits for it); words past 300
/// characters are never cut; the chat's draft of them becomes that reply
/// and lingers not. A step whose words do not come within `STEP_HOLD_MS`
/// posts, and the words after it. Words before a work call are `interim`
/// (the chat's push leaves them out); an answer said only beside a
/// housekeeping call (Hermes sends nothing after it) is held until the turn
/// ends, then its one reply, not interim (#729). Method: the scripted
/// gateway's orders.
#[tokio::test]
async fn text_beside_a_tool_call_is_a_reply_of_its_own() {
    let (fake, bridge, _hermes, _dir) = setup("relay-narrate", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let on = |w: &World, channel: &str, turn: &str| -> Vec<Value> { w.records(&chat, channel).into_iter().filter(|r| r["body"]["turn"] == turn).collect() };
    let at = |r: &Value| r["at"].as_i64().expect("a record's time");
    let narration = support::hermes::NARRATION.to_string();
    let long = support::hermes::long_narration();
    assert!(long.chars().count() > 1000, "past a step's old 300 characters, well past");
    let answer = |text: &str| format!("echo: [paul] {text}");
    for (text, words) in [("narrate please", &narration), ("narrate late please", &narration), ("narrate long please", &long), ("narrate stalled please", &narration), ("narrate only please", &answer("narrate only please"))] {
        let said = fake.say(&chat, &person("paul"), json!({ "text": text }));
        let turn = records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
        fake.until(WAIT, "the turn's end", |w| on(w, "work", &turn).iter().any(|r| r["body"]["kind"] == "turn.end")).await;
        fake.with(|w| {
            let replies = on(w, "chat", &turn);
            let bodies: Vec<Value> = replies.iter().map(|r| r["body"].clone()).collect();
            let steps: Vec<Value> = on(w, "work", &turn).into_iter().filter(|r| r["body"]["kind"] == "turn.step").collect();
            assert_eq!(steps.len(), 1, "{text}: {steps:?}");
            assert!(steps[0]["body"].get("text").is_none(), "{text}: the words are no part of the step: {steps:?}");
            if text.contains("only") {
                assert_eq!(bodies, vec![json!({ "text": words, "turn": turn })], "{text}: its one reply, its answer, not interim");
                assert!(at(&steps[0]) < at(&replies[0]), "{text}: the step, then the answer, held until the turn ended with nothing after it (#729)");
            } else if text.contains("stalled") {
                assert_eq!(bodies, vec![json!({ "text": words, "turn": turn }), json!({ "text": answer(text), "turn": turn })], "{text}: the words, whole, then the answer");
                assert!(at(&steps[0]) < at(&replies[0]), "{text}: the step waited its bound, then posted, its words after it");
            } else {
                assert_eq!(bodies, vec![json!({ "text": words, "turn": turn, "interim": true }), json!({ "text": answer(text), "turn": turn })], "{text}: the words, whole and interim, then the answer");
                assert!(at(&replies[0]) < at(&steps[0]) && at(&steps[0]) < at(&replies[1]), "{text}: the words, the step, then the answer: {replies:?} {steps:?}");
            }
            assert_eq!(on(w, "work", &turn).into_iter().find(|r| r["body"]["kind"] == "turn.end").map(|r| r["body"]["outcome"].clone()), Some(json!("idle")));
            // the words were drafted (the lane sends a turn's newest draft
            // alone), and the draft put away: the reply is them
            let drafts: Vec<Option<String>> = w.drafts.iter().filter(|d| d.2 == turn).map(|d| d.3.clone()).collect();
            assert!(drafts.iter().flatten().any(|d| !d.is_empty() && words.starts_with(d.as_str())), "{text}: {drafts:?}");
            assert_eq!(drafts.last(), Some(&None), "{text}: the draft lingers not: {drafts:?}");
        });
    }
    bridge.stop().await;
}

/// Goal: an approval is Hermes' `prompt` op as a card; the owner's answer
/// goes back as a structured `prompt_response` mid-turn, and the turn
/// finishes with it.
#[tokio::test]
async fn an_approval_through_the_relay() {
    let (fake, bridge, hermes, _dir) = setup("relay-approval", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    fake.say(&chat, &person("paul"), json!({ "text": "something risky" }));
    fake.until(WAIT, "the prompt card", |w| !w.bodies(&chat, "work", "turn.prompt").is_empty()).await;
    let p = fake.with(|w| w.bodies(&chat, "work", "turn.prompt")[0].clone());
    let options: Vec<&str> = p["options"].as_array().unwrap().iter().map(|o| o["id"].as_str().unwrap()).collect();
    assert_eq!(options, vec!["once", "session", "deny"]);
    tokio::time::sleep(Duration::from_millis(300)).await;
    fake.with(|w| assert_eq!((w.keepalive_open, w.keepalive_log.clone()), (0, vec![true, false]), "the card releases the computer"));
    fake.say(&chat, &person("paul"), json!({ "kind": "prompt_response", "prompt": p["prompt"], "option": "once" }));
    fake.until(WAIT, "the reply", |w| !replies(w, &chat).is_empty()).await;
    fake.with(|w| {
        assert!(replies(w, &chat)[0]["text"].as_str().unwrap().ends_with("(approved)"));
        assert_eq!(w.bodies(&chat, "work", "turn.prompt.closed")[0]["option"], "once");
        // Hermes' own confirmation ("✅ Approved once", an interim send) is
        // a notice, never a step
        assert!(w.bodies(&chat, "work", "turn.step").is_empty(), "{:?}", w.bodies(&chat, "work", "turn.step"));
        let acked: Vec<(Value, Value)> = w.bodies(&chat, "work", "turn.notice").iter().map(|n| (n["category"].clone(), n["text"].clone())).collect();
        assert_eq!(acked, vec![(json!("info"), json!("Approved once"))]);
    });
    hermes.with(|s| {
        let answer = s.heard.iter().find(|e| e.get("prompt_response").is_some()).expect("a structured answer");
        assert_eq!(answer["prompt_response"]["option_id"], "once");
        assert_eq!(answer["prompt_response"]["prompt_id"], p["prompt"]);
        assert_ne!(answer["message_id"], s.heard[0]["message_id"], "its own message id, so Hermes never drops it as a replay");
    });
    bridge.stop().await;
}

/// Goal (Paul on p5, 2026-10-09: "'other' type your answer for questions
/// doesn't work very well"): Hermes' clarify with choices is a card that
/// shows its question, whose "Other" is answered in words on the card: they
/// go to Hermes right after the answer, in the chat, as its clarify's
/// answer; Hermes' `✏️ Type your answer:` shows nothing and asks nothing;
/// the card's close says the words, and the turn's one reply follows. Then
/// "Other" answered with no words (an older page) still asks for them,
/// and the asker's next message answers.
#[tokio::test]
async fn other_answered_in_words_through_the_relay() {
    let (fake, bridge, hermes, _dir) = setup("relay-other", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let asked = fake.say(&chat, &person("paul"), json!({ "text": "clarify a color" }));
    let turn = records::turn_id("juniper--k3x9", &chat, "chat", asked["seq"].as_u64().unwrap());
    fake.until(WAIT, "the clarify's card", |w| !w.bodies(&chat, "work", "turn.prompt").is_empty()).await;
    let p = fake.with(|w| w.bodies(&chat, "work", "turn.prompt")[0].clone());
    assert_eq!(p["text"], "Which color?", "the question, without its glyph");
    assert_eq!(p["options"], json!([{ "id": "c0", "label": "red" }, { "id": "c1", "label": "blue" }, { "id": "other", "label": "✏️ Other (type answer)", "words": true }]));
    fake.say(&chat, &person("paul"), json!({ "kind": "prompt_response", "prompt": p["prompt"], "option": "other", "text": "purple" }));
    fake.until(WAIT, "the turn's end", |w| !work_of(w, &chat, &turn, "turn.end").is_empty()).await;
    fake.with(|w| {
        let said: Vec<String> = replies(w, &chat).iter().filter(|r| r["turn"] == turn.as_str()).map(|r| r["text"].as_str().unwrap_or("").to_string()).collect();
        assert_eq!(said, vec!["echo: [paul] clarify a color (chose: purple)"], "its one reply, and no 'Type your answer:'");
        let closed = &work_of(w, &chat, &turn, "turn.prompt.closed")[0];
        assert_eq!((&closed["option"], &closed["text"]), (&json!("other"), &json!("purple")), "{closed}");
    });
    hermes.with(|s| {
        let at = s.heard.iter().position(|e| e["prompt_response"]["option_id"] == "other").expect("the answer");
        assert_eq!(s.heard[at + 1]["text"], "purple", "the words right after it, in its chat: {:?}", s.heard);
        assert_eq!(s.heard[at + 1]["source"]["chat_id"], s.heard[at]["source"]["chat_id"]);
    });

    // "Other" with no words: Hermes asks for them, and the next message answers
    let asked = fake.say(&chat, &person("paul"), json!({ "text": "clarify again" }));
    let again = records::turn_id("juniper--k3x9", &chat, "chat", asked["seq"].as_u64().unwrap());
    fake.until(WAIT, "the second card", |w| !work_of(w, &chat, &again, "turn.prompt").is_empty()).await;
    let p = fake.with(|w| work_of(w, &chat, &again, "turn.prompt")[0].clone());
    fake.say(&chat, &person("paul"), json!({ "kind": "prompt_response", "prompt": p["prompt"], "option": "other" }));
    fake.until(WAIT, "Hermes' ask for words", |w| replies(w, &chat).iter().any(|r| r["turn"] == again.as_str() && r["text"] == "Type your answer:")).await;
    fake.until(WAIT, "the chat told whose answer it waits for", |w| !work_of(w, &chat, &again, "turn.asked").is_empty()).await;
    fake.with(|w| {
        assert_eq!(work_of(w, &chat, &again, "turn.asked"), vec![json!({ "kind": "turn.asked", "turn": again, "asks": "npub1paul" })]);
        assert!(work_of(w, &chat, &turn, "turn.asked").is_empty(), "words given on the card ask nothing");
    });
    fake.say(&chat, &person("paul"), json!({ "text": "green" }));
    fake.until(WAIT, "the second turn's end", |w| !work_of(w, &chat, &again, "turn.end").is_empty()).await;
    fake.with(|w| {
        let said: Vec<String> = replies(w, &chat).iter().filter(|r| r["turn"] == again.as_str()).map(|r| r["text"].as_str().unwrap_or("").to_string()).collect();
        assert_eq!(said, vec!["Type your answer:", "echo: [paul] clarify again (chose: green)"]);
    });
    bridge.stop().await;
}

/// Goal (#717's re-review): an ask's turn (juniper asked rowan, to be
/// answered back) whose clarify asks back in words is told at once, through
/// Relay, that no answer is coming: Hermes' clarify takes the bridge's
/// words as its answer, the turn goes on and ends, nothing waits on an
/// agent's words, and its answer goes back to juniper. Before, the bridge
/// ended the turn and left Hermes' clarify holding the chat for an hour.
#[tokio::test]
async fn an_asks_turn_that_asks_back_in_words_goes_on() {
    let (fake, bridge, hermes, _dir) = setup("relay-asked-back", &["juniper", "rowan"]).await;
    let pair = fake.chat("pair", &["juniper", "rowan"]);
    let home = fake.chat("home", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 5).await;
    let asked = fake.say(&pair, &person("juniper"), json!({ "text": "clarify a color", "to": [person("rowan")], "return_to": home }));
    let turn = records::turn_id("rowan--k3x9", &pair, "chat", asked["seq"].as_u64().unwrap());
    fake.until(WAIT, "the clarify's card", |w| !work_of(w, &pair, &turn, "turn.prompt").is_empty()).await;
    // its owner presses "Other" with no words: Hermes asks for them
    let p = fake.with(|w| work_of(w, &pair, &turn, "turn.prompt")[0].clone());
    fake.say(&pair, &person("paul"), json!({ "kind": "prompt_response", "prompt": p["prompt"], "option": "other" }));
    fake.until(WAIT, "the turn's end", |w| !work_of(w, &pair, &turn, "turn.end").is_empty()).await;
    // its answer goes after the turn's records in its chat (#721)
    fake.until(WAIT, "its answer", |w| w.records("juniper--k3x9", "tasks").iter().any(|r| r["body"]["turn"] == turn.as_str())).await;
    fake.with(|w| {
        assert_eq!(work_of(w, &pair, &turn, "turn.end")[0]["outcome"], "idle", "it went on and answered");
        assert!(work_of(w, &pair, &turn, "turn.asked").is_empty(), "waiting for no one");
        let said: Vec<String> = replies(w, &pair).iter().filter(|r| r["turn"] == turn.as_str()).map(|r| r["text"].as_str().unwrap_or("").to_string()).collect();
        assert_eq!(said, vec!["Type your answer:".to_string(), format!("echo: [Juniper] clarify a color (chose: {})", fragment_bridge::engine::ASKED_BACK)], "Hermes' clarify took the bridge's words");
        let a = w.records("juniper--k3x9", "tasks").into_iter().find(|r| r["body"]["turn"] == turn.as_str()).expect("its answer");
        assert!(a["body"]["text"].as_str().is_some_and(|t| t.contains("(chose: No answer is coming")), "and its answer went back: {a}");
    });
    hermes.with(|s| assert!(s.heard.iter().any(|e| e["text"] == fragment_bridge::engine::ASKED_BACK), "told in words, in its chat: {:?}", s.heard));
    bridge.stop().await;
}

/// Goal (Paul on production, 2026-10-22: his answer typed in the message box
/// stayed queued, the card open): a clarify's card is answered by its
/// owner's message in the chat as by "Other" with those words on the card:
/// Hermes is given `other`, then the words as its clarify's answer, and
/// its turn replies once; the card closes with the words. Then an answer
/// in words that is a file alone (after "Other" pressed with none): Hermes
/// is told, in its words, where the file is on the computer.
#[tokio::test]
async fn a_card_answered_by_a_message_through_the_relay() {
    let (fake, bridge, hermes, dir) = setup("relay-card-told", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let bytes = bytes::Bytes::from_static(b"a photo of basil");
    let sha = records::hex(&<sha2::Sha256 as sha2::Digest>::digest(&bytes));
    fake.with(|w| w.fragments.get_mut(&chat).unwrap().blobs.insert(sha.clone(), ("image/png".into(), bytes.clone())));
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let asked = fake.say(&chat, &person("paul"), json!({ "text": "clarify a color" }));
    let turn = records::turn_id("juniper--k3x9", &chat, "chat", asked["seq"].as_u64().unwrap());
    fake.until(WAIT, "the clarify's card", |w| !work_of(w, &chat, &turn, "turn.prompt").is_empty()).await;
    fake.say(&chat, &person("paul"), json!({ "text": "purple" }));
    fake.until(WAIT, "the turn's end", |w| !work_of(w, &chat, &turn, "turn.end").is_empty()).await;
    fake.with(|w| {
        let said: Vec<String> = replies(w, &chat).iter().filter(|r| r["turn"] == turn.as_str()).map(|r| r["text"].as_str().unwrap_or("").to_string()).collect();
        assert_eq!(said, vec!["echo: [paul] clarify a color (chose: purple)"], "its one reply, and no 'Type your answer:'");
        let closed = &work_of(w, &chat, &turn, "turn.prompt.closed")[0];
        assert_eq!((&closed["outcome"], &closed["option"], &closed["text"]), (&json!("answered"), &json!("other"), &json!("purple")), "{closed}");
        assert_eq!(w.bodies(&chat, "work", "turn.start").len(), 1, "the answer started no turn");
    });
    hermes.with(|s| {
        let at = s.heard.iter().position(|e| e["prompt_response"]["option_id"] == "other").expect("the card's Other");
        assert_eq!(s.heard[at + 1]["text"], "purple", "the words right after it, in its chat: {:?}", s.heard);
    });

    // "Other" pressed with no words; a file alone is the answer
    let asked = fake.say(&chat, &person("paul"), json!({ "text": "clarify again" }));
    let again = records::turn_id("juniper--k3x9", &chat, "chat", asked["seq"].as_u64().unwrap());
    fake.until(WAIT, "the second card", |w| !work_of(w, &chat, &again, "turn.prompt").is_empty()).await;
    let p = fake.with(|w| work_of(w, &chat, &again, "turn.prompt")[0].clone());
    fake.say(&chat, &person("paul"), json!({ "kind": "prompt_response", "prompt": p["prompt"], "option": "other" }));
    fake.until(WAIT, "the chat told whose answer it waits for", |w| !work_of(w, &chat, &again, "turn.asked").is_empty()).await;
    fake.say(&chat, &person("paul"), json!({ "attachments": [{ "sha256": sha, "size": bytes.len(), "type": "image/png", "name": "basil.png" }] }));
    fake.until(WAIT, "the second turn's end", |w| !work_of(w, &chat, &again, "turn.end").is_empty()).await;
    let told = format!("[paul sent a file: 'basil.png' (image/png). It is on your computer at: {}]", dir.join("media").join(&sha).display());
    hermes.with(|s| assert_eq!(s.heard.last().map(|e| e["text"].clone()), Some(json!(told)), "where the file is, in its answer's words: {:?}", s.heard));
    hermes.with(|s| assert!(s.heard.last().is_some_and(|e| e.get("media").is_none()), "a picture is its words alone, as the clarify takes words: {:?}", s.heard.last()));
    fake.with(|w| assert_eq!(w.bodies(&chat, "work", "turn.start").len(), 2, "the answer started no turn"));
    assert_eq!(std::fs::read(dir.join("media").join(&sha)).expect("the file"), b"a photo of basil");
    bridge.stop().await;
}

/// Goal (Austin, 2026-11-17: a voice memo sent as the answer to a question
/// in words reached Hermes as its file's line alone, so Hermes never
/// transcribed it and the agent did, itself): an answer in words that is a
/// voice memo comes to Hermes with its audio as its media, as a turn's
/// start's does, which Hermes transcribes and answers its clarify with;
/// its words still name where the file is. Method: the scripted gateway's
/// card, "Other" pressed with no words, a WAV said as the answer; what
/// Hermes heard last, and its media fetched as Hermes fetches it.
#[tokio::test]
async fn a_voice_memo_answer_brings_hermes_its_audio() {
    let (fake, bridge, hermes, dir) = setup("relay-voice-answer", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let bytes = bytes::Bytes::from_static(b"RIFF a voice memo saying blue");
    let sha = records::hex(&<sha2::Sha256 as sha2::Digest>::digest(&bytes));
    fake.with(|w| w.fragments.get_mut(&chat).unwrap().blobs.insert(sha.clone(), ("audio/wav".into(), bytes.clone())));
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let asked = fake.say(&chat, &person("paul"), json!({ "text": "clarify a color" }));
    let turn = records::turn_id("juniper--k3x9", &chat, "chat", asked["seq"].as_u64().unwrap());
    fake.until(WAIT, "the clarify's card", |w| !work_of(w, &chat, &turn, "turn.prompt").is_empty()).await;
    let p = fake.with(|w| work_of(w, &chat, &turn, "turn.prompt")[0].clone());
    fake.say(&chat, &person("paul"), json!({ "kind": "prompt_response", "prompt": p["prompt"], "option": "other" }));
    fake.until(WAIT, "the chat told whose answer it waits for", |w| !work_of(w, &chat, &turn, "turn.asked").is_empty()).await;
    fake.say(&chat, &person("paul"), json!({ "attachments": [{ "sha256": sha, "size": bytes.len(), "type": "audio/wav", "name": "voice-memo.wav" }] }));
    fake.until(WAIT, "the turn's end", |w| !work_of(w, &chat, &turn, "turn.end").is_empty()).await;
    let heard = hermes.with(|s| s.heard.last().cloned()).expect("Hermes heard the answer");
    let told = format!("[paul sent a file: 'voice-memo.wav' (audio/wav). It is on your computer at: {}]", dir.join("media").join(&sha).display());
    assert_eq!(heard["text"], json!(told), "its words still name the file: {heard}");
    let media = heard["media"].as_array().cloned().unwrap_or_default();
    assert_eq!(media.len(), 1, "its audio is its media: {heard}");
    assert_eq!(media[0]["mime"], "audio/wav", "{heard}");
    let url = media[0]["url"].as_str().unwrap_or("");
    assert_eq!(heard["media_urls"], json!([url]), "{heard}");
    let addr: std::net::SocketAddr = url.strip_prefix("http://").and_then(|r| r.split_once('/')).and_then(|(a, _)| a.parse().ok()).expect("the relay's own address");
    assert_eq!(support::hermes::download_from(addr, "computer-test", SECRET, url).await.as_deref(), Some(&bytes[..]), "the memo itself, at {url}");
    fake.with(|w| assert_eq!(w.bodies(&chat, "work", "turn.start").len(), 1, "the answer started no turn"));

    // words typed with a memo are a written answer: Hermes would answer a
    // clarify heard in audio with the audio's words alone
    let asked = fake.say(&chat, &person("paul"), json!({ "text": "clarify again" }));
    let again = records::turn_id("juniper--k3x9", &chat, "chat", asked["seq"].as_u64().unwrap());
    fake.until(WAIT, "the second card", |w| !work_of(w, &chat, &again, "turn.prompt").is_empty()).await;
    let p = fake.with(|w| work_of(w, &chat, &again, "turn.prompt")[0].clone());
    fake.say(&chat, &person("paul"), json!({ "kind": "prompt_response", "prompt": p["prompt"], "option": "other" }));
    fake.until(WAIT, "the chat told whose answer it waits for", |w| !work_of(w, &chat, &again, "turn.asked").is_empty()).await;
    fake.say(&chat, &person("paul"), json!({ "text": "Basilio", "attachments": [{ "sha256": sha, "size": bytes.len(), "type": "audio/wav", "name": "voice-memo.wav" }] }));
    fake.until(WAIT, "the second turn's end", |w| !work_of(w, &chat, &again, "turn.end").is_empty()).await;
    let heard = hermes.with(|s| s.heard.last().cloned()).expect("Hermes heard the answer");
    assert_eq!(heard["text"], json!(format!("Basilio\n{told}")), "its words, then where the memo is: {heard}");
    assert!(heard.get("media").is_none(), "words with it: no audio to answer with instead: {heard}");
    bridge.stop().await;
}

/// Goal (the review of #1936, 2026-12-21: a voice message sent as the
/// reply to an open card closed it with `voice.ogg`, and Hermes was given
/// the file's line alone): a clarify's card answered by its owner's voice
/// memo alone, sent as a message, gives Hermes `other`, then the memo with
/// its audio as its media, as a question in words' answer does, which
/// Hermes transcribes and answers its clarify with; the card closes saying
/// a voice message answered it. Method: the scripted gateway's card, an
/// Ogg said as a message; what Hermes heard after the answer, and its
/// media fetched as Hermes fetches it.
#[tokio::test]
async fn a_card_answered_by_a_voice_memo_brings_hermes_its_audio() {
    let (fake, bridge, hermes, dir) = setup("relay-card-voice", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let bytes = bytes::Bytes::from_static(b"OggS a voice memo saying blue");
    let sha = records::hex(&<sha2::Sha256 as sha2::Digest>::digest(&bytes));
    fake.with(|w| w.fragments.get_mut(&chat).unwrap().blobs.insert(sha.clone(), ("audio/ogg".into(), bytes.clone())));
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let asked = fake.say(&chat, &person("paul"), json!({ "text": "clarify a color" }));
    let turn = records::turn_id("juniper--k3x9", &chat, "chat", asked["seq"].as_u64().unwrap());
    fake.until(WAIT, "the clarify's card", |w| !work_of(w, &chat, &turn, "turn.prompt").is_empty()).await;
    fake.say(&chat, &person("paul"), json!({ "attachments": [{ "sha256": sha, "size": bytes.len(), "type": "audio/ogg", "name": "voice.ogg" }] }));
    fake.until(WAIT, "the turn's end", |w| !work_of(w, &chat, &turn, "turn.end").is_empty()).await;
    fake.with(|w| {
        let closed = &work_of(w, &chat, &turn, "turn.prompt.closed")[0];
        assert_eq!((&closed["outcome"], &closed["option"], &closed["text"]), (&json!("answered"), &json!("other"), &json!("Voice message")), "{closed}");
        assert_eq!(w.bodies(&chat, "work", "turn.start").len(), 1, "the answer started no turn");
    });
    let heard = hermes.with(|s| {
        let at = s.heard.iter().position(|e| e["prompt_response"]["option_id"] == "other").expect("the card's Other");
        s.heard.get(at + 1).cloned()
    });
    let heard = heard.expect("the memo right after it, in its chat");
    let media = heard["media"].as_array().cloned().unwrap_or_default();
    assert_eq!(media.len(), 1, "its audio is its media: {heard}");
    assert_eq!(media[0]["mime"], "audio/ogg", "{heard}");
    let url = media[0]["url"].as_str().unwrap_or("");
    let addr: std::net::SocketAddr = url.strip_prefix("http://").and_then(|r| r.split_once('/')).and_then(|(a, _)| a.parse().ok()).expect("the relay's own address");
    assert_eq!(support::hermes::download_from(addr, "computer-test", SECRET, url).await.as_deref(), Some(&bytes[..]), "the memo itself, at {url}");
    let told = format!("[paul sent a file: 'voice.ogg' (audio/ogg). It is on your computer at: {}]", dir.join("media").join(&sha).display());
    assert_eq!(heard["text"], json!(told), "its words still name the file: {heard}");
    bridge.stop().await;
}

/// Goal (the review of #1936's fix, 2026-12-21): a card's voice memo
/// Hermes hears nothing in leaves its clarify waiting, so the bridge keeps
/// the question open: the owner's next message, in words, answers it, and
/// starts no turn; and a Stop meanwhile says `skip` to the waiting clarify,
/// so the turn ends (Hermes' `✏️ Type your answer:` after its "Other" is no
/// going on). Method: the scripted gateway's card, a memo it hears as
/// nothing (`silence.ogg`), then words, or a Stop.
#[tokio::test]
async fn a_cards_voice_memo_heard_as_nothing_is_answered_again_or_stopped() {
    let (fake, bridge, hermes, _dir) = setup("relay-card-silence", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let bytes = bytes::Bytes::from_static(b"OggS a voice memo saying nothing");
    let sha = records::hex(&<sha2::Sha256 as sha2::Digest>::digest(&bytes));
    fake.with(|w| w.fragments.get_mut(&chat).unwrap().blobs.insert(sha.clone(), ("audio/ogg".into(), bytes.clone())));
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let silence = json!({ "attachments": [{ "sha256": sha, "size": bytes.len(), "type": "audio/ogg", "name": "silence.ogg" }] });
    let heard_silence = |s: &support::hermes::Seen| s.heard.iter().filter(|e| e["text"].as_str().is_some_and(|t| t.contains("'silence.ogg'"))).count();
    for stop in [false, true] {
        let asked = fake.say(&chat, &person("paul"), json!({ "text": "clarify a color" }));
        let turn = records::turn_id("juniper--k3x9", &chat, "chat", asked["seq"].as_u64().unwrap());
        fake.until(WAIT, "the clarify's card", |w| !work_of(w, &chat, &turn, "turn.prompt").is_empty()).await;
        let before = hermes.with(|s| heard_silence(s));
        fake.say(&chat, &person("paul"), silence.clone());
        let t = std::time::Instant::now();
        while hermes.with(|s| heard_silence(s)) == before {
            assert!(t.elapsed() < std::time::Duration::from_millis(WAIT), "Hermes heard the memo");
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        if stop {
            fake.say(&chat, &person("paul"), json!({ "kind": "stop", "turn": turn }));
            fake.until(WAIT, "the stopped turn's end", |w| !work_of(w, &chat, &turn, "turn.end").is_empty()).await;
            hermes.with(|s| assert_eq!(s.heard.last().map(|e| e["text"].clone()), Some(json!("skip")), "the Stop let the waiting clarify go: {:?}", s.heard.last()));
            fake.with(|w| assert_eq!(work_of(w, &chat, &turn, "turn.end")[0]["outcome"], "stopped"));
        } else {
            fake.say(&chat, &person("paul"), json!({ "text": "blue" }));
            fake.until(WAIT, "the turn's end", |w| !work_of(w, &chat, &turn, "turn.end").is_empty()).await;
            fake.with(|w| {
                let said: Vec<String> = replies(w, &chat).iter().filter(|r| r["turn"] == turn.as_str()).map(|r| r["text"].as_str().unwrap_or("").to_string()).collect();
                assert_eq!(said, vec!["echo: [paul] clarify a color (chose: blue)"], "the retry answered the clarify");
                assert_eq!(w.bodies(&chat, "work", "turn.start").len(), 1, "the retry started no turn");
            });
        }
    }
    bridge.stop().await;
}

/// Goal: Stop is `interrupt_inbound` to Hermes; its turn ends stopped with
/// no reply, and the chat's draft is stopped.
#[tokio::test]
async fn stop_interrupts_hermes() {
    let (fake, bridge, hermes, _dir) = setup("relay-stop", &["juniper"]).await;
    hermes.with(|s| s.turn_ms = 200);
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let said = fake.say(&chat, &person("paul"), json!({ "text": "slow please" }));
    let turn = records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    fake.until(WAIT, "a draft", |w| w.drafts.iter().any(|d| d.2 == turn)).await;
    fake.say(&chat, &person("paul"), json!({ "kind": "stop", "turn": turn }));
    fake.until(WAIT, "the turn's end, then its draft stopped", |w| !w.bodies(&chat, "work", "turn.end").is_empty() && w.drafts.last().is_some_and(|d| d.3.is_none())).await;
    fake.with(|w| {
        assert_eq!(w.bodies(&chat, "work", "turn.end")[0]["outcome"], "stopped");
        assert!(replies(w, &chat).is_empty());
    });
    hermes.with(|s| assert_eq!(s.interrupted, 1));
    bridge.stop().await;
}

/// Goal (FIN-720): a turn the bridge lets go (gone quiet past its bound)
/// is interrupted at Hermes before it is forgotten, so it works on no
/// more as no one's ask once its proof is gone; the turn ends as quiet.
#[tokio::test]
async fn a_let_go_turn_is_interrupted_at_hermes() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let dir = support::dir("relay-let-go");
    let port = bound_port();
    let listen = port.local_addr().unwrap();
    let quiet = fragment_bridge::engine::Settings { turn_idle_ms: 800, ..support::settings() };
    let bridge = support::start(support::config(&fake.url(), &dir, quiet), relay(&port, &dir));
    let hermes = Hermes::spawn(listen, "computer-test", SECRET);
    hermes.with(|s| s.turn_ms = 20_000);
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    fake.say(&chat, &person("paul"), json!({ "text": "slow please" }));
    fake.until(WAIT, "the quiet turn let go", |w| w.bodies(&chat, "work", "turn.end").iter().any(|b| b["error"] == "the agent stopped answering")).await;
    let interrupted = async {
        while hermes.with(|s| s.interrupted) == 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_millis(WAIT), interrupted).await.expect("Hermes heard the interrupt");
    bridge.stop().await;
}

/// Goal (FIN-720): a let-go turn's interrupt survives Hermes' socket
/// dropping: lost then, it is sent again at Hermes' next dial.
#[tokio::test]
async fn a_let_go_turns_interrupt_is_sent_again_at_the_next_dial() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let dir = support::dir("relay-let-go-redial");
    let port = bound_port();
    let listen = port.local_addr().unwrap();
    let quiet = fragment_bridge::engine::Settings { turn_idle_ms: 800, ..support::settings() };
    let bridge = support::start(support::config(&fake.url(), &dir, quiet), relay(&port, &dir));
    let hermes = Hermes::spawn(listen, "computer-test", SECRET);
    hermes.with(|s| s.turn_ms = 20_000);
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let said = fake.say(&chat, &person("paul"), json!({ "text": "slow please" }));
    let turn = records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    fake.until(WAIT, "its first draft", |w| w.drafts.iter().any(|d| d.2 == turn)).await;
    // away: its socket closes, so the let-go turn's interrupt is lost
    hermes.with(|s| s.away = true);
    fake.until(WAIT, "the quiet turn let go", |w| w.bodies(&chat, "work", "turn.end").iter().any(|b| b["error"] == "the agent stopped answering")).await;
    assert_eq!(hermes.with(|s| s.interrupts_heard), 0, "Hermes was away");
    hermes.with(|s| s.away = false);
    let interrupted = async {
        while hermes.with(|s| s.interrupts_heard) == 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_millis(WAIT), interrupted).await.expect("Hermes heard the interrupt once it dialed again");
    bridge.stop().await;
}

/// Goal (FIN-720): a turn let go before Hermes took it is never handed
/// again. Its start was on Hermes' socket when the socket dropped; let go
/// while Hermes was away, its proof is closed, and at the next dial Hermes
/// would hear it for the first time and run it as no one's ask (beside
/// another's open turn). It is dropped there, its chat interrupted, and
/// the next message runs.
#[tokio::test]
async fn a_let_go_turn_hermes_never_took_is_not_handed_again() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let dir = support::dir("relay-let-go-untaken");
    let port = bound_port();
    let listen = port.local_addr().unwrap();
    let quiet = fragment_bridge::engine::Settings { turn_idle_ms: 800, ..support::settings() };
    let bridge = support::start(support::config(&fake.url(), &dir, quiet), relay(&port, &dir));
    let hermes = Hermes::spawn(listen, "computer-test", SECRET);
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    support::until(WAIT, "Hermes dialed", || hermes.with(|s| s.dials >= 1)).await;
    // handed to a Hermes that drops it unacked, then its socket closes
    hermes.with(|s| s.deaf = true);
    let said = fake.say(&chat, &person("paul"), json!({ "text": "never taken" }));
    let turn = records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    support::until(WAIT, "its start on Hermes' socket", || hermes.with(|s| s.dropped >= 1)).await;
    hermes.with(|s| s.away = true);
    fake.until(WAIT, "the quiet turn let go", |w| !work_of(w, &chat, &turn, "turn.end").is_empty()).await;
    let heard = hermes.with(|s| s.interrupts_heard);
    hermes.with(|s| {
        s.deaf = false;
        s.away = false;
    });
    support::until(WAIT, "its interrupt at the next dial", || hermes.with(|s| s.dials >= 2 && s.interrupts_heard > heard)).await;
    hermes.with(|s| assert_eq!(s.heard.iter().filter(|e| e["text"] == "never taken").count(), 0, "the let-go turn was never handed again"));
    fake.say(&chat, &person("paul"), json!({ "text": "and now?" }));
    fake.until(WAIT, "the next message answered", |w| replies(w, &chat).len() == 1).await;
    hermes.with(|s| {
        assert_eq!(s.heard.iter().filter(|e| e["text"] == "never taken").count(), 0, "nor after");
        assert_eq!(s.heard.iter().filter(|e| e["text"] == "and now?").count(), 1);
    });
    bridge.stop().await;
}

/// Goal: Stop while a turn waits on an approval closes its card as
/// stopped and interrupts Hermes, which ends the turn with no reply.
#[tokio::test]
async fn stop_during_an_approval() {
    let (fake, bridge, hermes, _dir) = setup("relay-stop-approval", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let said = fake.say(&chat, &person("paul"), json!({ "text": "something risky" }));
    let turn = records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    fake.until(WAIT, "the prompt card", |w| !w.bodies(&chat, "work", "turn.prompt").is_empty()).await;
    fake.say(&chat, &person("paul"), json!({ "kind": "stop", "turn": turn }));
    fake.until(WAIT, "the turn's end", |w| !w.bodies(&chat, "work", "turn.end").is_empty()).await;
    fake.with(|w| {
        assert_eq!(w.bodies(&chat, "work", "turn.prompt.closed")[0]["outcome"], "stopped");
        assert_eq!(w.bodies(&chat, "work", "turn.end")[0]["outcome"], "stopped");
        assert!(replies(w, &chat).is_empty());
    });
    hermes.with(|s| assert_eq!(s.interrupted, 1, "Hermes heard the Stop mid-approval"));
    bridge.stop().await;
}

/// Goal (the hermes e2e lane, 2026-10-14: a Stop on a turn waiting on a
/// clarify's card closed the card, but the turn ran on until the clarify's
/// hour was out): Stop while a turn waits on a clarify's card of choices
/// closes it as stopped, interrupts Hermes, and answers the clarify `skip`
/// (its wait never reads an interrupt), so the turn ends stopped with no
/// reply, and the word starts no turn of its own.
#[tokio::test]
async fn stop_during_a_clarifys_card() {
    let (fake, bridge, hermes, _dir) = setup("relay-stop-clarify", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let said = fake.say(&chat, &person("paul"), json!({ "text": "clarify a color" }));
    let turn = records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    fake.until(WAIT, "the clarify's card", |w| !work_of(w, &chat, &turn, "turn.prompt").is_empty()).await;
    fake.say(&chat, &person("paul"), json!({ "kind": "stop", "turn": turn }));
    fake.until(WAIT, "the turn's end", |w| !work_of(w, &chat, &turn, "turn.end").is_empty()).await;
    fake.with(|w| {
        assert_eq!(work_of(w, &chat, &turn, "turn.prompt.closed")[0]["outcome"], "stopped");
        assert_eq!(work_of(w, &chat, &turn, "turn.end")[0]["outcome"], "stopped");
        assert!(replies(w, &chat).is_empty());
        assert_eq!(w.bodies(&chat, "work", "turn.start").len(), 1, "`skip` is no turn");
    });
    hermes.with(|s| assert_eq!((s.interrupted, s.clarify_answers.clone()), (1, vec![wire::STOP_WORDS.to_string()]), "Hermes heard the Stop, and its clarify was let go"));
    bridge.stop().await;
}

/// The records of `turn` on `chat`'s `work` of `kind`.
fn work_of(w: &World, chat: &str, turn: &str, kind: &str) -> Vec<Value> {
    w.bodies(chat, "work", kind).into_iter().filter(|b| b["turn"] == turn).collect()
}

/// Goal (Paul on p5, 2026-10-05: "the agent asked me for permission for
/// something but I missed the 1hr window and now it's not responding to
/// chats"): a card nobody answers is closed `expired` at its `expiresAt`,
/// its turn ends once, as Hermes ends it (its approval times out with the
/// card: the command is not run, and it says so), and the next message is
/// claimed and answered: answered, not met by the card's request asked
/// again.
///
/// Method: the Computer DO's idle rule, in a test's time (crates/core/src/
/// computer.rs, `IDLE_MS`): a computer with no keepalive open sleeps 20
/// minutes after its last record; here, at once. If the bridge lets its
/// keepalive go while the card waits, the computer is put to sleep as the DO
/// does it (the hold, its answer, the container gone, Hermes with it) and
/// woken from its state by the next message, after the card's `expiresAt`;
/// otherwise it stays awake through the expiry. As in the real image,
/// after_boot closes the cut turn in the scripted Hermes session.
#[tokio::test]
async fn an_expired_card_ends_its_turn_and_the_next_message_is_answered() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("relay-expired");
    let port = bound_port();
    let listen = port.local_addr().unwrap();
    let cfg = support::config(&fake.url(), &dir, card_settings());
    let bridge = support::start_killable(cfg.clone(), relay(&port, &dir));
    let hermes = Hermes::spawn(listen, "computer-test", SECRET);
    // Hermes' approval timeout is the card's life (the image sets both)
    hermes.with(|s| s.approval_ms = CARD_MS);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let say = |text: &str| records::turn_id("juniper--k3x9", &chat, "chat", fake.say(&chat, &person("paul"), json!({ "text": text }))["seq"].as_u64().unwrap());
    let risky = say("something risky");
    fake.until(WAIT, "the card", |w| !work_of(w, &chat, &risky, "turn.prompt").is_empty()).await;
    let expires_at = fake.with(|w| work_of(w, &chat, &risky, "turn.prompt")[0]["expiresAt"].as_u64().unwrap());
    // the DO's idle rule: what the keepalive does while the card waits
    tokio::time::sleep(Duration::from_millis(300)).await;
    let let_go = fake.with(|w| w.keepalive_open == 0);
    let (bridge, hermes, next) = if let_go {
        // asleep under the card: the hold and its answer, then the
        // container gone, its bridge and its Hermes with it
        support::hold(&dir);
        support::until(WAIT, "the bridge's answer to the hold", || support::held(&dir)).await;
        bridge.kill().await;
        hermes.with(|s| s.dead = true);
        fake.until(WAIT, "its sockets closed", |w| w.follows() == 0).await;
        // bounded: the card's life
        while fragment_bridge::log::now_ms() < expires_at + 200 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        // the next message wakes it: no hold, its /data as it slept
        let next = say("good morning");
        support::unhold(&dir);
        let bridge = support::start_killable(cfg, relay(&port, &dir));
        let woken = hermes.after_boot(listen, "computer-test", SECRET);
        (bridge, woken, next)
    } else {
        fake.until(WAIT, "the card expired, awake, and its turn's end", |w| !work_of(w, &chat, &risky, "turn.prompt.closed").is_empty() && !work_of(w, &chat, &risky, "turn.end").is_empty()).await;
        assert!(fragment_bridge::log::now_ms() >= expires_at, "not before its expiresAt");
        hermes.with(|s| assert_eq!(s.timed_out, 1, "Hermes' own approval timed out with the card"));
        let next = say("good morning");
        (bridge, hermes, next)
    };
    fake.until(WAIT, "the next message's turn to end", |w| !work_of(w, &chat, &next, "turn.end").is_empty()).await;
    fake.with(|w| {
        let closed = work_of(w, &chat, &risky, "turn.prompt.closed");
        assert_eq!(closed.iter().map(|c| c["outcome"].clone()).collect::<Vec<_>>(), vec![json!("expired")], "the card closed once, expired");
        assert_eq!(work_of(w, &chat, &risky, "turn.end").len(), 1, "its turn ends once");
        let asked_again = work_of(w, &chat, &next, "turn.prompt");
        assert!(asked_again.is_empty(), "the next message asks nothing: the expired card's request is not asked again (the computer slept under the card: {let_go}): {asked_again:?}");
        let answer = replies(w, &chat).into_iter().find(|r| r["turn"] == next).map(|r| r["text"].clone());
        assert_eq!(answer, Some(json!("echo: [paul] good morning")), "the next message is answered, and only it");
        assert_eq!(work_of(w, &chat, &next, "turn.end")[0]["outcome"], "idle");
    });
    assert!(let_go, "waiting on a card permits idle sleep");
    hermes.with(|s| assert!(s.session.is_empty(), "nothing is left unanswered in its session: {:?}", s.session));
    bridge.stop().await;
}

/// Goal (P5; F10, bit on p5 on 2026-10-05): a turn a restart cuts (here an
/// owner's sleep while its card waits) is never redone by the chat's next
/// message. The next life hands Hermes that message as a turn of its own:
/// its words alone as the text, the new turn as its id, and the platform's
/// note on what was cut (from the journal) as the inbound's read-only
/// context. With the cut turn closed in Hermes' session by our image's
/// boot (`Hermes::after_boot`; the real Hermes in tests/docker.rs), its
/// model is handed the note and the message, never the cut request joined
/// to it: the cut command's approval is not asked again, and the message
/// after is told nothing.
#[tokio::test]
async fn a_turn_cut_by_a_restart_is_told_and_never_folded() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("relay-cut-told");
    let port = bound_port();
    let listen = port.local_addr().unwrap();
    let cfg = support::config(&fake.url(), &dir, support::settings());
    let bridge = support::start_killable(cfg.clone(), relay(&port, &dir));
    let hermes = Hermes::spawn(listen, "computer-test", SECRET);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let say = |text: &str| records::turn_id("juniper--k3x9", &chat, "chat", fake.say(&chat, &person("paul"), json!({ "text": text }))["seq"].as_u64().unwrap());
    let risky = say("something risky");
    fake.until(WAIT, "the card", |w| !work_of(w, &chat, &risky, "turn.prompt").is_empty()).await;
    // the owner's sleep under the card: the hold and its answer, then the
    // container gone, its bridge and its Hermes with it
    support::hold(&dir);
    support::until(WAIT, "the bridge's answer to the hold", || support::held(&dir)).await;
    bridge.kill().await;
    fake.until(WAIT, "its sockets closed", |w| w.follows() == 0).await;
    // the next message wakes it, its /data as it slept
    let next = say("good morning");
    support::unhold(&dir);
    let bridge = support::start_killable(cfg, relay(&port, &dir));
    let woken = hermes.after_boot(listen, "computer-test", SECRET);
    fake.until(WAIT, "the next message's turn to end", |w| !work_of(w, &chat, &next, "turn.end").is_empty()).await;
    let after = say("and after that");
    fake.until(WAIT, "the turn after's end", |w| !work_of(w, &chat, &after, "turn.end").is_empty()).await;
    fake.with(|w| {
        assert_eq!(work_of(w, &chat, &risky, "turn.end")[0]["error"], "lost when the computer restarted", "the cut turn ends once, as lost");
        assert!(work_of(w, &chat, &next, "turn.prompt").is_empty(), "the cut approval is not asked again");
        let answer = |t: &str| replies(w, &chat).into_iter().find(|r| r["turn"] == t).map(|r| r["text"].clone());
        assert_eq!(answer(&next), Some(json!("echo: [paul] good morning")), "the next message is answered, and only it");
        assert_eq!(answer(&after), Some(json!("echo: [paul] and after that")));
    });
    woken.with(|s| {
        assert_eq!(s.closed, 1, "the boot closed the cut turn");
        let heard = |t: &str| s.heard.iter().find(|e| e["message_id"] == t).cloned().unwrap_or_else(|| panic!("Hermes heard {t}: {:?}", s.heard));
        let n = heard(&next);
        assert_eq!(n["text"], "good morning", "the message's words alone: {n}");
        let note = n["context"][0]["text"].as_str().unwrap_or_else(|| panic!("the note, as the inbound's context: {n}"));
        for said in ["Your previous turn in this chat was cut short: your computer restarted before it finished.", "Check what it already did before you do any of it again", "It was answering: “something risky”", "It asked: “⚠️ **Dangerous command** `rm -rf x`” (unanswered)"] {
            assert!(note.contains(said), "{said:?} in {note}");
        }
        assert!(heard(&after).get("context").is_none(), "the turn after is told nothing: {}", heard(&after));
        let handed: Vec<&str> = s.handed.iter().map(|(_, h)| h.as_str()).collect();
        assert_eq!(handed, vec![format!("[Recent channel messages]\n{note}\n\n[New message]\n[paul] good morning").as_str(), "[paul] and after that"], "its model is handed the note and the message, never the cut request joined to it");
    });
    bridge.stop().await;
}

/// Goal: a message said while a card is open waits behind its turn (one
/// turn of an agent in a chat at a time), and is claimed and answered once
/// the card expires and its turn ends: nothing queues behind an expired
/// card. Its asker is not the card's (only the owner answers a card).
#[tokio::test]
async fn a_message_behind_an_expired_card_is_answered() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let dir = support::dir("relay-expired-behind");
    let port = bound_port();
    let listen = port.local_addr().unwrap();
    let bridge = support::start(support::config(&fake.url(), &dir, card_settings()), relay(&port, &dir));
    let hermes = Hermes::spawn(listen, "computer-test", SECRET);
    hermes.with(|s| s.approval_ms = CARD_MS);
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let risky = records::turn_id("juniper--k3x9", &chat, "chat", fake.say(&chat, &person("paul"), json!({ "text": "something risky" }))["seq"].as_u64().unwrap());
    fake.until(WAIT, "the card", |w| !work_of(w, &chat, &risky, "turn.prompt").is_empty()).await;
    let paul = records::turn_id("juniper--k3x9", &chat, "chat", fake.say(&chat, &person("paul"), json!({ "text": "hello?" }))["seq"].as_u64().unwrap());
    let skyler = records::turn_id("juniper--k3x9", &chat, "chat", fake.say(&chat, &person("skyler"), json!({ "text": "me too" }))["seq"].as_u64().unwrap());
    fake.until(WAIT, "both answered", |w| !work_of(w, &chat, &paul, "turn.end").is_empty() && !work_of(w, &chat, &skyler, "turn.end").is_empty()).await;
    fake.with(|w| {
        assert_eq!(work_of(w, &chat, &risky, "turn.prompt.closed")[0]["outcome"], "expired");
        let order: Vec<&str> = w.bodies(&chat, "work", "turn.start").iter().filter_map(|s| s["turn"].as_str()).map(|t| if t == risky { "risky" } else if t == paul { "paul" } else if t == skyler { "skyler" } else { "?" }).collect();
        assert_eq!(order, vec!["risky", "paul", "skyler"], "in order, each once");
        for t in [&risky, &paul, &skyler] {
            assert_eq!(work_of(w, &chat, t, "turn.end").len(), 1, "{t} ends once");
            assert!(replies(w, &chat).iter().any(|r| r["turn"] == t.as_str()), "{t} is answered: {:?}", replies(w, &chat));
        }
    });
    bridge.stop().await;
}

/// Goal (P1): a turn is claimed only while Hermes is on its socket. A
/// message said while Hermes is away waits, unclaimed, for any life to
/// claim (the bridge has it: it holds the computer awake for it), and is
/// claimed and answered once Hermes dials. Within a life, a turn handed is
/// kept until Hermes acks it: one handed to a Hermes that never took it is
/// handed again on its next dial, and answered once.
#[tokio::test]
async fn kept_until_acked() {
    let (fake, bridge, hermes, _dir) = setup("relay-away", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    // bounded: Hermes dials within its first backoffs
    for _ in 0..200 {
        if hermes.with(|s| s.dials >= 1) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let started = |w: &World, turn: &str| w.bodies(&chat, "work", "turn.start").iter().filter(|s| s["turn"] == turn).count();
    let say = |text: &str| {
        let said = fake.say(&chat, &person("paul"), json!({ "text": text }));
        records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap())
    };

    // away: its socket closes, and the bridge hears it go
    hermes.with(|s| s.away = true);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let t1 = say("are you there");
    fake.until(WAIT, "the bridge holding the computer awake for it", |w| w.keepalive_open == 1).await;
    fake.with(|w| assert_eq!(started(w, &t1), 0, "Hermes is away: not claimed"));
    hermes.with(|s| s.away = false);
    fake.until(WAIT, "the reply once Hermes is back", |w| replies(w, &chat).len() == 1).await;
    fake.with(|w| assert_eq!(started(w, &t1), 1, "claimed once Hermes dialed"));

    // handed to a Hermes that drops it unacked, then dials again
    hermes.with(|s| s.deaf = true);
    let t2 = say("still there?");
    fake.until(WAIT, "the second message claimed and handed", |w| started(w, &t2) == 1).await;
    hermes.with(|s| s.away = true);
    tokio::time::sleep(Duration::from_millis(200)).await;
    hermes.with(|s| {
        s.deaf = false;
        s.away = false;
    });
    fake.until(WAIT, "its reply once Hermes dials again", |w| replies(w, &chat).len() == 2).await;
    // one more, so a second answer to either would have come before its own
    let t3 = say("and now?");
    fake.until(WAIT, "the third reply", |w| replies(w, &chat).len() == 3).await;
    fake.with(|w| {
        let turns: Vec<&str> = replies(w, &chat).iter().map(|r| r["turn"].as_str().unwrap_or("")).map(|t| if t == t1 { "one" } else if t == t2 { "two" } else if t == t3 { "three" } else { "?" }).collect();
        assert_eq!(turns, vec!["one", "two", "three"], "each answered once");
    });
    hermes.with(|s| {
        assert!(s.dials >= 3);
        for text in ["are you there", "still there?", "and now?"] {
            assert_eq!(s.heard.iter().filter(|e| e["text"] == text).count(), 1, "{text}: heard once, by the gateway that acked it");
        }
    });
    bridge.stop().await;
}

/// Goal: two agents on one computer are two Hermes profiles on one
/// gateway: each message is routed to its agent's profile, and each reply
/// is posted as its agent.
#[tokio::test]
async fn two_profiles_on_one_gateway() {
    let (fake, bridge, hermes, _dir) = setup("relay-profiles", &["juniper", "rowan"]).await;
    let talk = fake.chat("talk", &["juniper"]);
    let notes = fake.chat("notes", &["rowan"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 4).await;
    fake.say(&talk, &person("paul"), json!({ "text": "a" }));
    fake.say(&notes, &person("paul"), json!({ "text": "b" }));
    fake.until(WAIT, "both replies", |w| replies(w, &talk).len() == 1 && replies(w, &notes).len() == 1).await;
    hermes.with(|s| {
        let mut profiles: Vec<&str> = s.heard.iter().map(|e| e["source"]["profile"].as_str().unwrap()).collect();
        profiles.sort();
        assert_eq!(profiles, vec!["juniper--k3x9", "rowan--k3x9"]);
    });
    fake.with(|w| {
        let by = |chat: &str| w.records(chat, "chat").into_iter().find(|r| r["body"].get("turn").is_some()).unwrap()["principal"].clone();
        assert_eq!((by(&talk), by(&notes)), (json!("npub1juniper"), json!("npub1rowan")));
    });
    bridge.stop().await;
}

/// Goal: files both ways through Relay's media plane: a message's
/// attachment is re-hosted for Hermes (behind its token), and a file Hermes
/// uploads and sends is the chat's blob on its reply.
#[tokio::test]
async fn media_both_ways() {
    let (fake, bridge, hermes, dir) = setup("relay-media", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let turn_of = |r: &Value| records::turn_id("juniper--k3x9", &chat, "chat", r["seq"].as_u64().unwrap());
    let reply_of = |w: &World, turn: &str| replies(w, &chat).into_iter().find(|r| r["turn"] == turn && r.get("attachments").is_none());
    let bytes = bytes::Bytes::from_static(b"twelve bytes");
    let sha = records::hex(&<sha2::Sha256 as sha2::Digest>::digest(&bytes));
    fake.with(|w| w.fragments.get_mut(&chat).unwrap().blobs.insert(sha.clone(), ("image/png".into(), bytes.clone())));
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let turn = turn_of(&fake.say(&chat, &person("paul"), json!({ "text": "look", "attachments": [{ "sha256": sha, "size": 12, "type": "image/png", "name": "a.png" }] })));
    fake.until(WAIT, "its reply", |w| reply_of(w, &turn).is_some()).await;
    fake.with(|w| assert!(reply_of(w, &turn).unwrap()["text"].as_str().unwrap().ends_with("[media: 1 files, 12 bytes]"), "{:?}", replies(w, &chat)));
    let note = format!("[paul sent a file: 'a.png' (image/png). It is on your computer at: {}]", dir.join("media").join(&sha).display());
    hermes.with(|s| {
        let event = s.heard.last().unwrap();
        assert_eq!(event["text"], format!("look\n{note}"), "the caption precedes its file note");
        assert!(event.get("context").is_none(), "a file belongs to the new message");
        assert_eq!(s.handed.last().unwrap().1, format!("[paul] look\n{note}"));
    });
    // A second message with the same blob reuses the downloaded original.
    let reads = || fake.with(|w| w.calls.iter().filter(|c| c.ends_with(&format!("/blobs/{sha}"))).count());
    let before = reads();
    let turn = turn_of(&fake.say(&chat, &person("paul"), json!({ "text": "look again", "attachments": [{ "sha256": sha, "size": 12, "type": "image/png", "name": "a.png" }] })));
    fake.until(WAIT, "the repeated file's reply", |w| reply_of(w, &turn).is_some()).await;
    assert_eq!(reads(), before, "no second download");
    hermes.with(|s| assert_eq!(s.heard.last().unwrap()["text"], format!("look again\n{note}")));
    // A file alone is a new message too, with its name, type and path.
    let turn = turn_of(&fake.say(&chat, &person("paul"), json!({ "text": "", "attachments": [{ "sha256": sha, "size": 12, "type": "image/png", "name": "a.png" }] })));
    fake.until(WAIT, "the file-only message's reply", |w| reply_of(w, &turn).is_some()).await;
    hermes.with(|s| {
        assert_eq!(s.heard.last().unwrap()["text"], note);
        assert!(s.heard.last().unwrap().get("context").is_none());
        assert_eq!(s.handed.last().unwrap().1, format!("[paul] {note}"));
    });
    let turn = turn_of(&fake.say(&chat, &person("paul"), json!({ "text": "an unread file", "attachments": [{ "sha256": "f".repeat(64), "size": 12, "type": "application/pdf", "name": "missing.pdf" }] })));
    fake.until(WAIT, "the message survives an unread file", |w| reply_of(w, &turn).is_some()).await;
    hermes.with(|s| assert_eq!(s.heard.last().unwrap()["text"], "an unread file\n[paul also sent 1 file that could not be read]"));
    let turn = turn_of(&fake.say(&chat, &person("paul"), json!({ "text": "send media" })));
    fake.until(WAIT, "a reply with a file", |w| replies(w, &chat).iter().any(|r| r["turn"] == turn && r.get("attachments").is_some())).await;
    fake.with(|w| {
        let r = replies(w, &chat).into_iter().find(|r| r["turn"] == turn && r.get("attachments").is_some()).unwrap();
        assert_eq!(r["text"], "a cat");
        assert_eq!(r["attachments"][0]["name"], "cat.png");
        assert!(w.fragments[&chat].blobs.contains_key(r["attachments"][0]["sha256"].as_str().unwrap()));
    });
    bridge.stop().await;
}

/// Goal (FIN-405): files past Hermes' own 25 MiB, both ways. A message's
/// 40 MiB file streams to the computer's disk and is named to Hermes by its
/// path alone, never hosted for it to read whole; a 40 MiB file Hermes
/// uploads streams to disk and up to the chat's blobs, on its reply.
#[tokio::test]
async fn large_files_both_ways() {
    let (fake, bridge, hermes, dir) = setup("relay-large", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let turn_of = |r: &Value| records::turn_id("juniper--k3x9", &chat, "chat", r["seq"].as_u64().unwrap());
    let bytes = bytes::Bytes::from(support::big(support::BIG_BYTES));
    let sha = records::hex(&<sha2::Sha256 as sha2::Digest>::digest(&bytes));
    fake.with(|w| w.fragments.get_mut(&chat).unwrap().blobs.insert(sha.clone(), ("video/mp4".into(), bytes.clone())));
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let turn = turn_of(&fake.say(&chat, &person("paul"), json!({ "text": "look", "attachments": [{ "sha256": sha, "size": bytes.len(), "type": "video/mp4", "name": "film.mp4" }] })));
    fake.until(30_000, "its reply", |w| replies(w, &chat).iter().any(|r| r["turn"] == turn.as_str())).await;
    let path = dir.join("media").join(&sha);
    assert_eq!(std::fs::read(&path).unwrap(), bytes.as_ref(), "the original, whole, on disk");
    hermes.with(|s| {
        let event = s.heard.last().unwrap();
        assert_eq!(event["text"], format!("look\n[paul sent a file: 'film.mp4' (video/mp4). It is on your computer at: {}]", path.display()));
        assert!(event.get("media_urls").is_none() && event.get("media").is_none(), "never hosted for Hermes to read whole: {event}");
    });
    let turn = turn_of(&fake.say(&chat, &person("paul"), json!({ "text": "send a film" })));
    fake.until(30_000, "a reply with the film", |w| replies(w, &chat).iter().any(|r| r["turn"] == turn.as_str() && r.get("attachments").is_some())).await;
    fake.with(|w| {
        let r = replies(w, &chat).into_iter().find(|r| r["turn"] == turn.as_str() && r.get("attachments").is_some()).unwrap();
        assert_eq!((&r["attachments"][0]["name"], &r["attachments"][0]["size"], &r["attachments"][0]["sha256"]), (&json!("film.mp4"), &json!(bytes.len()), &json!(sha)));
        assert_eq!(w.fragments[&chat].blobs[&sha].1, bytes, "the chat's blob is Hermes' file");
    });
    // an upload the platform refuses as too large (413: an egress that
    // reads a body whole) loses the reply's file, never its words
    fake.with(|w| {
        w.blob_put_max = Some(32 * 1024 * 1024);
        w.fragments.get_mut(&chat).unwrap().blobs.clear();
    });
    let turn = turn_of(&fake.say(&chat, &person("paul"), json!({ "text": "send a film again" })));
    fake.until(30_000, "the film's reply, its words alone", |w| replies(w, &chat).iter().any(|r| r["turn"] == turn.as_str() && r["text"].as_str().is_some_and(|t| t.contains("could not be attached here")))).await;
    fake.with(|w| assert!(w.fragments[&chat].blobs.is_empty() && replies(w, &chat).iter().filter(|r| r["turn"] == turn.as_str()).all(|r| r.get("attachments").is_none())));
    bridge.stop().await;
}

/// Goal (FIN-405, review of #1062): a reply's file is kept from the moment
/// the relay takes it until its post is done. With the chat's posts held
/// (a slow lane ahead of the reply), later uploads fill a 100-byte scratch:
/// the relay lets its table's hold on the reply's file go for room, and the
/// file stays all the same, its post carrying it. And a reply whose file
/// is gone all the same posts its words saying so, never silently without
/// it.
#[tokio::test]
async fn a_replys_file_is_kept_until_its_post() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let dir = support::dir("relay-kept");
    let port = bound_port();
    let listen = port.local_addr().unwrap();
    let media = dir.join("relay-media");
    let config = RelayConfig { listen, gateway_id: "computer-test".into(), secret: SECRET.into(), media_dir: media.clone(), media_max_bytes: 100, media_local: true, home: None };
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), Box::new(Relay { config, listener: port.try_clone().unwrap() }));
    let _hermes = Hermes::spawn(listen, "computer-test", SECRET);
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let uploads = || -> std::collections::BTreeSet<String> { std::fs::read_dir(&media).map(|d| d.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("up-") && !n.ends_with(".part")).collect()).unwrap_or_default() };
    let with_file = |w: &World, turn: &str| replies(w, &chat).into_iter().find(|r| r["turn"] == turn && r["text"].as_str().is_some_and(|t| t.starts_with("a cat")));
    let next_upload = |before: std::collections::BTreeSet<String>| async move {
        let t = std::time::Instant::now();
        loop {
            if let Some(n) = uploads().difference(&before).next().cloned() {
                return n;
            }
            assert!(t.elapsed() < Duration::from_millis(WAIT), "Hermes' upload of the reply's file");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };

    fake.with(|w| w.chat_post_delay_ms = 2_000);
    let before = uploads();
    let turn = records::turn_id("juniper--k3x9", &chat, "chat", fake.say(&chat, &person("paul"), json!({ "text": "send media" }))["seq"].as_u64().unwrap());
    let cat = next_upload(before).await;
    for i in 0..5u8 {
        assert!(support::hermes::upload_to(listen, "computer-test", SECRET, &[i; 40]).await, "a later upload {i} finds room");
    }
    assert!(media.join(&cat).exists(), "the reply's file stayed, its post still to come");
    fake.with(|w| w.chat_post_delay_ms = 0);
    fake.until(30_000, "the reply with its file", |w| with_file(w, &turn).is_some()).await;
    fake.with(|w| {
        let r = with_file(w, &turn).unwrap();
        assert_eq!(r["text"], "a cat", "{r}");
        let sha = r["attachments"][0]["sha256"].as_str().expect("its file attached");
        assert_eq!(w.fragments[&chat].blobs[sha].1.as_ref(), b"a picture of a cat");
    });

    // its file gone all the same (removed under it): said, never silent
    fake.with(|w| w.chat_post_delay_ms = 2_000);
    let before = uploads();
    let turn = records::turn_id("juniper--k3x9", &chat, "chat", fake.say(&chat, &person("paul"), json!({ "text": "send media again" }))["seq"].as_u64().unwrap());
    let cat = next_upload(before).await;
    std::fs::remove_file(media.join(&cat)).unwrap();
    fake.with(|w| w.chat_post_delay_ms = 0);
    fake.until(30_000, "the reply that lost its file", |w| with_file(w, &turn).is_some()).await;
    fake.with(|w| {
        let r = with_file(w, &turn).unwrap();
        assert_eq!(r["text"], "a cat\n\n(Its file could not be attached.)", "{r}");
        assert!(r.get("attachments").is_none());
    });
    bridge.stop().await;
}

/// Goal (FIN-405, review of #1062): a message's file that a later reply
/// sends on (`send_media` of its `/relay/media/in-…` URL) is kept for that
/// reply, its own turn long over. With the chat's posts held behind a slow
/// lane, another chat's download needs the room: it finds none, and the
/// file reaches the reply.
#[tokio::test]
async fn a_messages_file_sent_on_is_kept_for_the_reply() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let dir = support::dir("relay-sent-on");
    let port = bound_port();
    let listen = port.local_addr().unwrap();
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    cfg.media_max_bytes = 100;
    let bridge = support::start(cfg, relay(&port, &dir));
    let _hermes = Hermes::spawn(listen, "computer-test", SECRET);
    let (chat, other) = (fake.chat("talk", &["juniper"]), fake.chat("other", &["juniper"]));
    let blob = |chat: &str, fill: u8, name: &str| {
        let bytes = bytes::Bytes::from(vec![fill; 60]);
        let sha = records::hex(&<sha2::Sha256 as sha2::Digest>::digest(&bytes));
        fake.with(|w| w.fragments.get_mut(chat).unwrap().blobs.insert(sha.clone(), ("image/png".into(), bytes.clone())));
        (json!({ "sha256": sha, "size": 60, "type": "image/png", "name": name }), dir.join("media").join(&sha), sha)
    };
    let ((f, at_f, sha_f), (g, at_g, _)) = (blob(&chat, 1, "f.png"), blob(&other, 2, "g.png"));
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 3).await;
    let turn_of = |chat: &str, r: &Value| records::turn_id("juniper--k3x9", chat, "chat", r["seq"].as_u64().unwrap());
    let first = turn_of(&chat, &fake.say(&chat, &person("paul"), json!({ "text": "look", "attachments": [f] })));
    fake.until(WAIT, "its turn's end", |w| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == first.as_str())).await;

    fake.with(|w| w.chat_post_delay_ms = 3_000);
    let posts = || fake.with(|w| w.calls.iter().filter(|c| *c == &format!("POST /api/f/{chat}/channels/chat")).count());
    let before = posts();
    let turn = turn_of(&chat, &fake.say(&chat, &person("paul"), json!({ "text": format!("image:http://{listen}/relay/media/in-{first}-0") })));
    let t = std::time::Instant::now();
    while posts() == before {
        assert!(t.elapsed() < Duration::from_millis(WAIT), "the reply's first post, held");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    fake.say(&other, &person("paul"), json!({ "text": "and this", "attachments": [g] }));
    fake.until(WAIT, "the other chat's turn", |w| !w.bodies(&other, "work", "turn.start").is_empty()).await;
    assert!(at_f.exists() && !at_g.exists(), "the file sent on stayed; the other found no room");
    fake.with(|w| w.chat_post_delay_ms = 0);
    // (its URL says `media`, so the scripted Hermes sends its cat too)
    fake.until(30_000, "the reply with the file sent on", |w| replies(w, &chat).iter().any(|r| r["turn"] == turn.as_str() && r["attachments"][0]["sha256"] == sha_f.as_str())).await;
    fake.with(|w| assert!(replies(w, &chat).iter().filter(|r| r["turn"] == turn.as_str()).all(|r| !r["text"].as_str().unwrap_or("").contains("could not be attached"))));
    bridge.stop().await;
}

/// A provider's file server, as FAL's CDN would be (here on this host):
/// `/cat.png` an image, `/moved.png` a redirect to it, `/page.html` a page,
/// `/big.png` an image past the 25 MiB a chat takes.
async fn provider() -> (SocketAddr, tokio::sync::watch::Sender<bool>) {
    use hyper::{Response, StatusCode};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, rx) = tokio::sync::watch::channel(false);
    let handler = |req: hyper::Request<hyper::body::Incoming>, _peer: SocketAddr| async move {
        let answer = |status: StatusCode, kind: &str, body: Vec<u8>| Response::builder().status(status).header("content-type", kind).body(http_body_util::Full::new(bytes::Bytes::from(body))).unwrap();
        match req.uri().path() {
            "/cat.png" => answer(StatusCode::OK, "image/png", CAT.to_vec()),
            "/slow/cat.png" => {
                // past the turn's end: the turn waits for it
                tokio::time::sleep(Duration::from_millis(600)).await;
                answer(StatusCode::OK, "image/png", CAT.to_vec())
            }
            "/slower/cat.png" => {
                // past a tool call, the answer and the end that follow it
                tokio::time::sleep(Duration::from_millis(1_500)).await;
                answer(StatusCode::OK, "image/png", CAT.to_vec())
            }
            "/moved.png" => Response::builder().status(StatusCode::FOUND).header("location", "/cat.png").body(http_body_util::Full::new(bytes::Bytes::new())).unwrap(),
            "/page.html" => answer(StatusCode::OK, "text/html", b"<script>alert(1)</script>".to_vec()),
            "/big.png" => answer(StatusCode::OK, "image/png", vec![0; 26 * 1024 * 1024]),
            _ => answer(StatusCode::NOT_FOUND, "text/plain", b"no".to_vec()),
        }
    };
    tokio::spawn(fragment_bridge::net::serve(listener, handler, rx));
    (addr, stop)
}

/// A PNG's bytes, as a provider serves one.
const CAT: &[u8] = b"\x89PNG\r\n\x1a\na generated cat";

/// A background completion's upload or provider URL is a reply even after
/// the parent turn ends. Its bytes land once, in the chat's own blob store.
#[tokio::test]
async fn media_after_the_parent_turn_is_delivered() {
    let (fake, bridge, _hermes, _dir) = setup("relay-background-media", &["juniper"]).await;
    let (cdn, _stop) = provider().await;
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    for (i, text, expected) in [(0, "send media outside turn".to_string(), b"a picture of a cat".to_vec()), (1, format!("image:http://{cdn}/cat.png outside turn"), CAT.to_vec())] {
        let said = fake.say(&chat, &person("paul"), json!({ "text": text }));
        let parent = records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
        fake.until(WAIT, "the parent to end", |w| !work_of(w, &chat, &parent, "turn.end").is_empty()).await;
        fake.until(WAIT, "the background file", |w| replies(w, &chat).iter().filter(|r| r.get("attachments").is_some()).count() == i + 1).await;
        fake.with(|w| {
            let files: Vec<_> = replies(w, &chat).into_iter().filter(|r| r.get("attachments").is_some()).collect();
            let r = &files[i];
            assert_ne!(r["turn"], parent);
            assert_eq!(r["text"], "a cat");
            let sha = r["attachments"][0]["sha256"].as_str().unwrap();
            assert_eq!(w.fragments[&chat].blobs[sha].1.as_ref(), expected.as_slice());
        });
    }
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(fake.with(|w| replies(w, &chat).iter().filter(|r| r.get("attachments").is_some()).count()), 2);
    bridge.stop().await;
}

/// Goal (the finite-mono parity audit, 2026-10-09: an image Hermes made
/// with FAL showed as a bare link): a file Hermes sends by a URL of its
/// provider's is fetched and posted as the reply's attachment, the chat's
/// blob, as an uploaded one is; a redirect is followed. Invalid: a page (a
/// type no chat shows), a file past 25 MiB, and, but for a test's local
/// setting, a plain-http URL on a local address: each refused, and Hermes
/// sends the link as text instead (its base adapter's send_image).
#[tokio::test]
async fn an_image_sent_by_url_is_fetched() {
    let (fake, bridge, _hermes, _dir) = setup("relay-image-url", &["juniper"]).await;
    let (cdn, _stop) = provider().await;
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let of = |w: &World, turn: &str| replies(w, &chat).into_iter().filter(|r| r["turn"] == turn).collect::<Vec<_>>();
    for (path, fetched) in [("cat.png", true), ("moved.png", true), ("page.html", false), ("big.png", false)] {
        let url = format!("http://{cdn}/{path}");
        let said = fake.say(&chat, &person("paul"), json!({ "text": format!("show me image:{url}") }));
        let turn = records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
        fake.until(WAIT, "the turn's end", |w| !work_of(w, &chat, &turn, "turn.end").is_empty()).await;
        fake.with(|w| {
            let said = of(w, &turn);
            let file = said.iter().find(|r| r.get("attachments").is_some());
            if fetched {
                let file = file.unwrap_or_else(|| panic!("{path}: a reply with the file: {said:?}"));
                assert_eq!((&file["text"], &file["attachments"][0]["type"], &file["attachments"][0]["name"]), (&json!("a cat"), &json!("image/png"), &json!("cat.png")), "{path}");
                let sha = file["attachments"][0]["sha256"].as_str().unwrap();
                assert_eq!(w.fragments[&chat].blobs.get(sha).map(|(_, b)| b.to_vec()), Some(CAT.to_vec()), "{path}: the chat's blob is the provider's bytes");
                assert!(!said.iter().any(|r| r["text"].as_str().unwrap_or("").contains(&url) && r["text"].as_str().unwrap_or("").starts_with("a cat")), "{path}: no link as text");
            } else {
                assert!(file.is_none(), "{path}: refused: {said:?}");
                assert!(said.iter().any(|r| r["text"] == format!("a cat\n{url}")), "{path}: the link as text instead: {said:?}");
            }
        });
    }
    bridge.stop().await;

    // a bridge not set for local servers: plain http, and a local address, are refused
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let dir = support::dir("relay-image-url-public");
    let port = bound_port();
    let listen = port.local_addr().unwrap();
    let config = RelayConfig { listen, gateway_id: "computer-test".into(), secret: SECRET.into(), media_dir: dir.join("relay-media"), media_max_bytes: fragment_bridge::limits::SCRATCH_MAX_BYTES, media_local: false, home: None };
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), Box::new(Relay { config, listener: port }));
    let _hermes = Hermes::spawn(listen, "computer-test", SECRET);
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let url = format!("http://{cdn}/cat.png");
    let said = fake.say(&chat, &person("paul"), json!({ "text": format!("show me image:{url}") }));
    let turn = records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    fake.until(WAIT, "the turn's end", |w| !work_of(w, &chat, &turn, "turn.end").is_empty()).await;
    fake.with(|w| {
        let said: Vec<Value> = replies(w, &chat).into_iter().filter(|r| r["turn"] == turn).collect();
        assert!(said.iter().all(|r| r.get("attachments").is_none()) && said.iter().any(|r| r["text"] == format!("a cat\n{url}")), "refused, the link as text: {said:?}");
    });
    bridge.stop().await;
}

/// Goal (the parity audit, 2026-10-09, as real Hermes does it: a streamed
/// reply's image links are sent as nothing but text): a reply's image link
/// (markdown, its URL an image's) is fetched and is the reply's file, the
/// link gone from its text; the turn ends once it is in hand. A link that
/// is not fetched (gone at its provider) stays in the text, and the turn
/// still ends.
#[tokio::test]
async fn a_replys_image_link_is_its_file() {
    let (fake, bridge, _hermes, _dir) = setup("relay-picture", &["juniper"]).await;
    let (cdn, _stop) = provider().await;
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    for (path, fetched) in [("cat.png", true), ("slow/cat.png", true), ("gone.png", false)] {
        let url = format!("http://{cdn}/{path}");
        let said = fake.say(&chat, &person("paul"), json!({ "text": format!("draw picture:{url}") }));
        let turn = records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
        fake.until(WAIT, "the turn's end", |w| !work_of(w, &chat, &turn, "turn.end").is_empty()).await;
        fake.with(|w| {
            let said: Vec<Value> = replies(w, &chat).into_iter().filter(|r| r["turn"] == turn).collect();
            assert_eq!(said.len(), 1, "{path}: its one reply: {said:?}");
            let echo = format!("echo: [paul] draw picture:{url}");
            if fetched {
                assert_eq!(said[0]["text"], echo, "{path}: the link gone from the text");
                assert_eq!((&said[0]["attachments"][0]["type"], &said[0]["attachments"][0]["name"]), (&json!("image/png"), &json!("cat.png")), "{path}");
                let sha = said[0]["attachments"][0]["sha256"].as_str().unwrap();
                assert_eq!(w.fragments[&chat].blobs.get(sha).map(|(_, b)| b.to_vec()), Some(CAT.to_vec()));
            } else {
                assert_eq!(said[0]["text"], format!("{echo}\n\n![a cat]({url})"), "{path}: the link stays");
                assert!(said[0].get("attachments").is_none());
            }
            assert_eq!(work_of(w, &chat, &turn, "turn.end")[0]["outcome"], "idle");
        });
    }
    bridge.stop().await;
}

/// Goal (Alex's review of #584: the words before a tool call whose image
/// was still being fetched lost their file, and the answer after them was
/// sealed by the step that had waited, `interim`, so it was never pushed):
/// while a reply's image links are fetched, everything of its turn after
/// it waits, in order (the step, a later reply, a card, a file, the end),
/// so the words keep their file and the answer stays the answer. Method:
/// the words end with a PNG its provider serves 1.5 s late; the tool's
/// progress, then the answer and the end (or first a card, answered once
/// it shows, or a file after the answer) all come before it is fetched.
#[tokio::test]
async fn later_parts_wait_for_a_replys_image() {
    let (fake, bridge, _hermes, _dir) = setup("relay-picture-race", &["juniper"]).await;
    let (cdn, _stop) = provider().await;
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let url = format!("http://{cdn}/slower/cat.png");
    let on = |w: &World, channel: &str, turn: &str| -> Vec<Value> { w.records(&chat, channel).into_iter().filter(|r| r["body"]["turn"] == turn).collect() };
    let at = |r: &Value| r["at"].as_i64().expect("a record's time");
    let kind = |rs: &[Value], k: &str| rs.iter().find(|r| r["body"]["kind"] == k).cloned();
    for then in ["", "risky", "media"] {
        let text = format!("narrate words-picture:{url} {then}").trim_end().to_string();
        let said = fake.say(&chat, &person("paul"), json!({ "text": text }));
        let turn = records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
        if then == "risky" {
            fake.until(WAIT, "the card, once the words have their file", |w| kind(&on(w, "work", &turn), "turn.prompt").is_some()).await;
            let p = fake.with(|w| kind(&on(w, "work", &turn), "turn.prompt").unwrap()["body"]["prompt"].clone());
            fake.say(&chat, &person("paul"), json!({ "kind": "prompt_response", "prompt": p, "option": "once" }));
        }
        fake.until(WAIT, "the turn's end", |w| kind(&on(w, "work", &turn), "turn.end").is_some()).await;
        fake.with(|w| {
            let (replies, work) = (on(w, "chat", &turn), on(w, "work", &turn));
            let step = kind(&work, "turn.step").expect("its step");
            let end = kind(&work, "turn.end").expect("its end");
            let words = &replies[0];
            assert_eq!(words["body"]["text"], support::hermes::NARRATION, "{then:?}: the link gone from the words: {replies:?}");
            assert_eq!((&words["body"]["attachments"][0]["name"], &words["body"]["interim"]), (&json!("cat.png"), &json!(true)), "{then:?}: the words keep their file: {replies:?}");
            assert!(at(words) < at(&step), "{then:?}: the words, then the step");
            let answer = replies.iter().find(|r| r["body"]["text"].as_str().is_some_and(|t| t.starts_with("echo: [paul] narrate"))).expect("the answer");
            assert!(answer["body"].get("interim").is_none(), "{then:?}: the answer is no interim reply (it is pushed): {answer}");
            assert!(at(&step) < at(answer) && at(answer) < at(&end), "{then:?}: the step, the answer, the end");
            match then {
                "risky" => {
                    let card = kind(&work, "turn.prompt").expect("its card");
                    assert!(at(&step) < at(&card) && at(&card) < at(answer), "the card after the step, before the answer");
                }
                "media" => {
                    let file = replies.iter().find(|r| r["body"]["text"] == "a cat" && r["body"]["attachments"].is_array()).expect("the file sent after the answer");
                    assert!(at(answer) < at(file) && at(file) < at(&end), "the file after the answer");
                }
                _ => assert_eq!(replies.len(), 2, "the words and the answer: {replies:?}"),
            }
            assert_eq!(end["body"]["outcome"], "idle");
        });
    }
    bridge.stop().await;
}

/// Goal (Alex's re-review of #584: the place the awaited words go in a
/// turn's queue did not move when a fetched file was put before it, so the
/// second call's words landed before the first call's step, sealing the
/// first words without their file and not interim): two narrated calls,
/// each's progress before its words' `send`, the first's words with a PNG
/// served 1.5 s late, which comes in while the second's words are awaited
/// (`pause:2400`, within `STEP_HOLD_MS`), or, the control, after they came
/// (`pause:100`). Either way: the first words with their file, interim,
/// its step, the second words, interim, its step, the answer, the end.
#[tokio::test]
async fn a_file_fetched_while_words_are_awaited_keeps_the_order() {
    let (fake, bridge, _hermes, _dir) = setup("relay-picture-overlap", &["juniper"]).await;
    let (cdn, _stop) = provider().await;
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let url = format!("http://{cdn}/slower/cat.png");
    let on = |w: &World, channel: &str, turn: &str| -> Vec<Value> { w.records(&chat, channel).into_iter().filter(|r| r["body"]["turn"] == turn).collect() };
    for pause in [2_400, 100] {
        let said = fake.say(&chat, &person("paul"), json!({ "text": format!("narrate twice late words-picture:{url} pause:{pause}") }));
        let turn = records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
        fake.until(WAIT, "the turn's end", |w| !work_of(w, &chat, &turn, "turn.end").is_empty()).await;
        fake.with(|w| {
            let mut all: Vec<Value> = on(w, "chat", &turn).into_iter().chain(on(w, "work", &turn)).collect();
            all.sort_by_key(|r| r["at"].as_i64());
            let seen: Vec<String> = all
                .iter()
                .map(|r| match r["body"]["kind"].as_str() {
                    Some(kind) => format!("{kind} {}", r["body"]["args"].as_str().unwrap_or("")).trim_end().to_string(),
                    None => format!("reply {} {} {}", r["body"]["text"].as_str().unwrap_or(""), r["body"]["attachments"][0]["name"].as_str().unwrap_or("-"), if r["body"]["interim"] == true { "interim" } else { "said" }),
                })
                .collect();
            let answer = format!("reply echo: [paul] narrate twice late words-picture:{url} pause:{pause} - said");
            let want = vec!["turn.start".to_string(), format!("reply {} cat.png interim", support::hermes::NARRATION), "turn.step echo 1".into(), format!("reply {} - interim", support::hermes::SECOND_NARRATION), "turn.step echo 2".into(), answer, "turn.end".into()];
            assert_eq!(seen, want, "pause {pause}");
        });
    }
    bridge.stop().await;
}

/// Goal (Alex's review of #584: narration spent the replies a turn may post,
/// and the answer was dropped): a turn that narrates more tool calls than
/// `REPLIES_PER_TURN_MAX` posts every call's words, and then its answer,
/// whole and not interim. Method: the scripted gateway's `narrate many`.
#[tokio::test]
async fn many_narrated_calls_keep_the_answer() {
    let (fake, bridge, _hermes, _dir) = setup("relay-narrate-many", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let said = fake.say(&chat, &person("paul"), json!({ "text": "narrate many please" }));
    let turn = records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
    fake.until(30_000, "the turn's end", |w| !work_of(w, &chat, &turn, "turn.end").is_empty()).await;
    fake.with(|w| {
        let n = support::hermes::NARRATED_CALLS;
        assert!(n > fragment_bridge::limits::REPLIES_PER_TURN_MAX);
        let said: Vec<Value> = replies(w, &chat).into_iter().filter(|r| r["turn"] == turn).collect();
        assert_eq!(said.len(), n as usize + 1, "each call's words, then the answer");
        assert!(said[..n as usize].iter().enumerate().all(|(i, r)| r["text"] == format!("Checking part {}.", i + 1) && r["interim"] == true));
        assert_eq!(said[n as usize], json!({ "text": "echo: [paul] narrate many please", "turn": turn }), "the answer, whole and not interim");
        assert_eq!(work_of(w, &chat, &turn, "turn.step").len(), n as usize);
        assert_eq!(work_of(w, &chat, &turn, "turn.end")[0]["outcome"], "idle");
    });
    bridge.stop().await;
}

/// Goal (I3, through the relay): Hermes hears each message once across a
/// crash of the bridge and a rollback of its state. Method: two turns, a
/// save after the first, a kill after the second, the save put back and a
/// new life on the same port (Hermes dials it again); a third message's
/// end proves the older records were read again first. Hermes' own record
/// of what it heard is the count of runs.
#[tokio::test]
async fn hermes_hears_each_message_once_across_a_rollback() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("relay-rollback");
    let port = bound_port();
    let listen = port.local_addr().unwrap();
    let cfg = support::config(&fake.url(), &dir, support::settings());
    let hermes = Hermes::spawn(listen, "computer-test", SECRET);
    let ended = |w: &World, turn: &str| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == turn);
    let say = |text: &str| {
        let said = fake.say(&chat, &person("paul"), json!({ "text": text }));
        records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap())
    };

    let bridge = support::start_killable(cfg.clone(), relay(&port, &dir));
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let t1 = say("one");
    fake.until(WAIT, "one's end", |w| ended(w, &t1)).await;
    let saved = support::save_state(&dir);
    let t2 = say("two");
    fake.until(WAIT, "two's end", |w| ended(w, &t2)).await;
    bridge.kill().await;
    fake.until(WAIT, "its sockets closed", |w| w.follows() == 0).await;

    support::restore_state(&dir, &saved);
    let bridge = support::start_killable(cfg, relay(&port, &dir));
    let t3 = say("three");
    fake.until(WAIT, "three's end, Hermes dialing the new life", |w| ended(w, &t3)).await;
    hermes.with(|s| {
        let heard: Vec<&str> = s.heard.iter().filter_map(|e| e["message_id"].as_str()).collect();
        assert_eq!(heard, vec![t1.as_str(), t2.as_str(), t3.as_str()], "each message once");
        assert!(s.dials >= 2, "it dialed the new life");
    });
    fake.with(|w| assert_eq!(replies(w, &chat).len(), 3, "one reply each"));
    bridge.stop().await;
}

/// Invalid: a dial with another secret is closed 4401 `unauthorized`, and
/// no message reaches it.
#[tokio::test]
async fn a_wrong_token_is_refused() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("relay-refused");
    let port = bound_port();
    let listen = port.local_addr().unwrap();
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), relay(&port, &dir));
    let impostor = Hermes::spawn(listen, "computer-test", "not-the-secret-not-the-secret-00");
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    fake.say(&chat, &person("paul"), json!({ "text": "hi" }));
    tokio::time::sleep(Duration::from_millis(800)).await;
    impostor.with(|s| {
        assert!(s.closes.contains(&4401), "{:?}", s.closes);
        assert!(s.heard.is_empty());
    });
    bridge.stop().await;
}

/// Goal: the owner's command of the menu (relay/menu.rs) reaches Hermes as
/// it is (`/usage`), a turn of its own, where the same words as a message
/// are kept from reading as one; `/steer` and `/btw` go beside the running
/// turn at once, and what answers them (the steer's word, the side
/// question's start and its answer, which answers nothing) is each a
/// message of its own, never the running turn's reply or step; a message
/// quoting the agent's reply carries Hermes' quoted reply, its text read
/// from the chat. Invalid: a command off the menu (`/update`) never
/// reaches Hermes.
#[tokio::test]
async fn commands_said_as_they_are() {
    let (fake, bridge, hermes, _dir) = setup("relay-commands", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let reply_of = |w: &World, turn: &str| replies(w, &chat).into_iter().find(|r| r["turn"] == turn);
    let heard = |text: &str| hermes.with(|s| s.heard.iter().find(|e| e["text"] == text).cloned());

    let usage = fake.say(&chat, &person("paul"), json!({ "kind": "command", "command": "usage" }));
    let tu = records::turn_id("juniper--k3x9", &chat, "chat", usage["seq"].as_u64().unwrap());
    fake.until(WAIT, "the command's reply", |w| reply_of(w, &tu).is_some()).await;
    assert_eq!(heard("/usage").map(|e| e["message_id"].clone()), Some(json!(tu)), "said as it is, its turn's message");
    fake.say(&chat, &person("paul"), json!({ "kind": "command", "command": "update" }));
    let typed = fake.say(&chat, &person("paul"), json!({ "text": "/usage" }));
    let tt = records::turn_id("juniper--k3x9", &chat, "chat", typed["seq"].as_u64().unwrap());
    fake.until(WAIT, "the typed one's reply", |w| reply_of(w, &tt).is_some()).await;
    assert!(heard("\u{200b}/usage").is_some(), "a message's leading slash is kept from reading as a command");
    assert!(hermes.with(|s| !s.heard.iter().any(|e| e["text"].as_str().is_some_and(|t| t.contains("/update")))), "off the menu, never said");

    // a quote of the agent's reply
    let answered = fake.with(|w| w.records(&chat, "chat").into_iter().find(|r| r["body"]["turn"] == tu.as_str()).unwrap()["seq"].as_u64().unwrap());
    let quoting = fake.say(&chat, &person("paul"), json!({ "text": "about that", "reply_to": answered }));
    let tq = records::turn_id("juniper--k3x9", &chat, "chat", quoting["seq"].as_u64().unwrap());
    fake.until(WAIT, "the quoting message's reply", |w| reply_of(w, &tq).is_some()).await;
    let q = heard("about that").expect("heard");
    assert_eq!(q["reply_to_message_id"], json!(records::turn_id("juniper--k3x9", &chat, "chat", answered)));
    assert_eq!(q["reply_to"], json!({ "text": "echo: [paul] /usage", "is_own": true }));

    // beside a running turn
    hermes.with(|s| s.turn_ms = 300);
    let slow = fake.say(&chat, &person("paul"), json!({ "text": "slow please" }));
    let ts = records::turn_id("juniper--k3x9", &chat, "chat", slow["seq"].as_u64().unwrap());
    fake.until(WAIT, "the slow turn's drafts", |w| w.drafts.iter().any(|d| d.2 == ts)).await;
    fake.say(&chat, &person("paul"), json!({ "kind": "command", "command": "steer", "args": "use blue" }));
    fake.say(&chat, &person("paul"), json!({ "kind": "command", "command": "btw", "args": "which file?" }));
    fake.until(WAIT, "the side question's answer", |w| replies(w, &chat).iter().any(|r| r["text"].as_str().is_some_and(|t| t.starts_with("💬 /btw:")))).await;
    fake.until(20_000, "the slow turn's reply", |w| reply_of(w, &ts).is_some()).await;
    hermes.with(|s| assert_eq!(s.steered, vec!["use blue".to_string()]));
    fake.with(|w| {
        let said: Vec<Value> = replies(w, &chat).into_iter().filter(|r| r["text"].as_str().is_some_and(|t| t.starts_with('⏩') || t.starts_with("💬"))).collect();
        assert_eq!(said.len(), 3, "the steer's word, the side question's start and its answer: {said:?}");
        assert!(said.iter().all(|r| r["turn"] != ts.as_str()), "each a message of its own, never the running turn's: {said:?}");
        assert!(w.bodies(&chat, "work", "turn.step").iter().all(|s| s["turn"] != ts.as_str()), "nor its steps");
        assert_eq!(reply_of(w, &ts).unwrap()["text"], "echo: [paul] slow please");
        assert_eq!(w.bodies(&chat, "work", "turn.start").len(), 4, "usage, the typed one, the quote, the slow one: the steer and the side question are no turns");
    });
    bridge.stop().await;
}

/// Goal: a tool call's end and the words said before the call come on two
/// sockets, with no order between them, and the turn still says which of
/// its words are its answer. An end that comes first, before even a draft
/// of those words, makes neither them the answer nor a lone answer interim;
/// the answer streaming while another call ends leaves them interim (the
/// review of #664: they were posted as the answer); and past the 200 steps
/// a turn posts, each call still makes the words before it interim (the
/// review: they were posted as answers, and 64 of them cost the turn its
/// answer). Method: the scripted gateway's `observed boundary` turns.
#[tokio::test]
async fn words_and_steps_out_of_order_keep_the_answer() {
    let (fake, bridge, _hermes, _dir) = setup("observer-boundary", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "chat followed", |w| w.follows() >= 2).await;
    let (first, second) = (support::hermes::NARRATION, support::hermes::SECOND_NARRATION);
    // each turn's replies, whether each is interim, and how many steps it posts
    for (text, want, steps) in [
        ("observed boundary", vec![("the final answer", false)], 1),
        ("observed boundary with words", vec![(first, true), ("the final answer", false)], 1),
        ("observed boundary with words streamed", vec![(first, true), ("the final answer", false)], 2),
        ("observed boundary many", vec![(first, true), (second, true), ("the final answer", false)], fragment_bridge::limits::STEPS_PER_TURN_MAX as usize),
    ] {
        let said = fake.say(&chat, &person("paul"), json!({ "text": text }));
        let turn = records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().unwrap());
        fake.until(WAIT, "the turn's end", |w| w.bodies(&chat, "work", "turn.end").iter().any(|r| r["turn"] == turn)).await;
        fake.with(|w| {
            let got: Vec<(String, bool)> = w.bodies(&chat, "chat", "reply").iter().filter(|r| r["turn"] == turn).map(|r| (r["text"].as_str().unwrap().to_string(), r["interim"] == true)).collect();
            assert_eq!(got, want.iter().map(|(t, i)| (t.to_string(), *i)).collect::<Vec<_>>(), "{text}");
            assert_eq!(w.bodies(&chat, "work", "turn.step").iter().filter(|r| r["turn"] == turn).count(), steps, "{text}");
        });
    }
    bridge.stop().await;
}

/// Goal: Hermes' progress text is no step, sent and edited as it is, when
/// no call's end is observed (a hard cut: nothing reads it).
#[tokio::test]
async fn progress_without_observations_is_no_step() {
    let (fake, bridge, _hermes, _dir) = setup("no-progress-parser", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    fake.until(WAIT, "chat followed", |w| w.follows() >= 2).await;
    fake.say(&chat, &person("paul"), json!({ "text": "use a tool without observations" }));
    fake.until(WAIT, "turn ended", |w| !w.bodies(&chat, "work", "turn.end").is_empty()).await;
    fake.with(|w| {
        assert!(w.bodies(&chat, "work", "turn.step").is_empty());
        assert_eq!(replies(w, &chat).len(), 1);
    });
    bridge.stop().await;
}

/// A clarify answered (by a voice memo, or in words), then the model's next
/// response a tool call alone (its intent, `Called`, on the activity
/// socket), then a Stop while the tool runs: what Hermes heard. A voice
/// answer's question is open until the turn goes on (`Inflight::hearing`),
/// and a call is the turn going on, so the Stop says no `skip` to a clarify
/// no longer waiting (Hermes would take it as a message: the council on
/// this change, 2026-11-17).
async fn stop_while_a_call_runs_after_an_answer(answer_by_voice: bool) -> Vec<Value> {
    let (fake, bridge, hermes, _dir) = setup(if answer_by_voice { "relay-call-voice" } else { "relay-call-words" }, &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let bytes = bytes::Bytes::from_static(b"RIFF a voice memo saying blue");
    let sha = records::hex(&<sha2::Sha256 as sha2::Digest>::digest(&bytes));
    fake.with(|w| w.fragments.get_mut(&chat).unwrap().blobs.insert(sha.clone(), ("audio/wav".into(), bytes.clone())));
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let asked = fake.say(&chat, &person("paul"), json!({ "text": "clarify a color then call" }));
    let turn = records::turn_id("juniper--k3x9", &chat, "chat", asked["seq"].as_u64().unwrap());
    fake.until(WAIT, "the clarify's card", |w| !work_of(w, &chat, &turn, "turn.prompt").is_empty()).await;
    let p = fake.with(|w| work_of(w, &chat, &turn, "turn.prompt")[0].clone());
    fake.say(&chat, &person("paul"), json!({ "kind": "prompt_response", "prompt": p["prompt"], "option": "other" }));
    fake.until(WAIT, "the chat told whose answer it waits for", |w| !work_of(w, &chat, &turn, "turn.asked").is_empty()).await;
    if answer_by_voice {
        fake.say(&chat, &person("paul"), json!({ "attachments": [{ "sha256": sha, "size": bytes.len(), "type": "audio/wav", "name": "voice-memo.wav" }] }));
    } else {
        fake.say(&chat, &person("paul"), json!({ "text": "blue" }));
    }
    fake.until(WAIT, "the call's intent posted", |w| !work_of(w, &chat, &turn, "turn.call").is_empty()).await;
    fake.say(&chat, &person("paul"), json!({ "kind": "stop", "turn": turn }));
    fake.until(WAIT, "the turn's end", |w| !work_of(w, &chat, &turn, "turn.end").is_empty()).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let heard = hermes.with(|s| s.heard.clone());
    bridge.stop().await;
    heard
}

/// Goal: a Stop while a tool runs after a written answer says no `skip`.
#[tokio::test]
async fn a_stop_after_a_written_answer_and_a_call_says_no_skip() {
    let heard = stop_while_a_call_runs_after_an_answer(false).await;
    assert!(!heard.iter().any(|e| e["text"] == wire::STOP_WORDS), "no stray skip: {heard:?}");
}

/// Goal: as after a written answer, after a voice answer Hermes heard.
#[tokio::test]
async fn a_stop_after_a_voice_answer_and_a_call_says_no_skip() {
    let heard = stop_while_a_call_runs_after_an_answer(true).await;
    assert!(!heard.iter().any(|e| e["text"] == wire::STOP_WORDS), "a stray `skip` reached Hermes after its clarify was answered: {:?}", heard.iter().map(|e| e["text"].clone()).collect::<Vec<_>>());
}

/// Goal: what Hermes sends from a room's conversation once its turn is
/// done (a background file) is a reply in that room, as its turn's were,
/// so the door routes it there and no other conversation quotes it.
#[tokio::test]
async fn a_rooms_background_file_is_a_reply_in_that_room() {
    let (fake, bridge, _hermes, _dir) = setup("room-background-file", &["juniper"]).await;
    let chat = fake.connector("slack", "juniper", Some("slack"));
    fake.until(WAIT, "the bridge to follow", |w| w.follows() >= 2).await;
    let said = fake.say_as_door(&chat, "npub1slack", json!({
        "text": "send media outside turn", "to": ["npub1juniper"],
        "heard": { "via": "slack", "from": "U123", "name": "Maple" },
        "room": { "id": "D0001", "name": "DM" }
    }));
    let parent = records::turn_id("juniper--k3x9", &chat, "chat", said["seq"].as_u64().expect("a seq"));
    fake.until(WAIT, "the room's turn to end", |w| !work_of(w, &chat, &parent, "turn.end").is_empty()).await;
    fake.until(WAIT, "the room's background file", |w| replies(w, &chat).iter().any(|r| r.get("attachments").is_some())).await;
    fake.with(|w| {
        let r = replies(w, &chat).into_iter().find(|r| r.get("attachments").is_some()).expect("the file");
        assert_eq!(r["room"], "D0001", "a background file stays in its room: {r:?}");
    });
    bridge.stop().await;
}
