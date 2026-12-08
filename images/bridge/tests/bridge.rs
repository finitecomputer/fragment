//! The bridge against the fake fragment API, with the `script` runtime: the
//! platform's half of every behavior, with no agent runtime at all (the
//! stub image's shape). Method: start a fake and a bridge in process, say
//! things in a chat as people do, and read the chat's records, drafts, and
//! keepalive log back. Restarts stop the bridge and start it again over the
//! same state directory.

mod support;

use std::time::{Duration, Instant};

use serde_json::{json, Value};

use fragment_bridge::records;
use fragment_bridge::runtime::script::{Script, ScriptConfig};
use support::fake::{person, Fake, World};

const WAIT: u64 = 8_000;
/// The scripted agent's pace between drafts, as `support::script`'s.
const PACE: Duration = Duration::from_millis(15);

/// New modes are optional on the wire; when present, every model id and
/// effort must be safe before the boot writes a profile from the view.
#[tokio::test]
async fn model_modes_accept_old_views_and_reject_invalid_routes() {
    use fragment_bridge::api::{Api, Reasoning};
    let fake = Fake::start("127.0.0.1:0", &[]).await;
    let api = Api::new(&fake.url()).unwrap();
    let old = api.computer(false).await.unwrap().models.unwrap();
    assert!(old.routes.as_ref().unwrap().cheap.deep.is_none());
    fake.with(|w| {
        let cheap = &mut w.computer["models"]["routes"]["cheap"];
        cheap["reasoning"] = json!("high");
        cheap["deep"] = json!({ "id": "deepseek-v4-1-flash", "reasoning": "max", "fallback": "z-ai/glm-5.3-flash" });
    });
    let modes = api.computer(false).await.unwrap().models.unwrap();
    assert_eq!(modes.routes.unwrap().cheap.deep.unwrap().reasoning, Some(Reasoning::Max));
    let valid = fake.with(|w| w.computer.clone());
    for images in [json!(["valid/model"]), json!([])] {
        fake.with(|w| w.computer["models"]["images"] = images.clone());
        assert!(api.computer(false).await.is_ok());
    }
    for images in [json!(["invalid model"]), json!(vec!["x"; 9]), json!(true)] {
        fake.with(|w| w.computer["models"]["images"] = images.clone());
        assert!(api.computer(false).await.is_err(), "invalid capability metadata is refused");
    }
    for field in ["id", "fallback", "reasoning"] {
        fake.with(|w| {
            w.computer = valid.clone();
            w.computer["models"]["routes"]["cheap"]["deep"][field] = json!("invalid value");
        });
        assert!(api.computer(false).await.is_err(), "an invalid Deep {field} is refused");
    }
    fake.with(|w| {
        w.computer = valid;
        w.computer["models"]["routes"]["cheap"]["reasoning"] = json!("medium");
    });
    assert!(api.computer(false).await.is_err(), "an unknown Fast effort is refused");
    fake.with(|w| w.computer.as_object_mut().unwrap().remove("models"));
    assert!(api.computer(false).await.unwrap().models.is_none(), "a cell before model metadata still works");
}

fn turn_of(agent: &str, chat: &str, seq: u64) -> String {
    records::turn_id(&format!("{agent}--k3x9"), chat, "chat", seq)
}

fn seq(r: &Value) -> u64 {
    r["seq"].as_u64().expect("a record's seq")
}

/// The bridge is following: the agent's tasks and each chat are live.
async fn following(fake: &Fake, sockets: usize) {
    fake.until(WAIT, "the bridge to follow its channels", |w| w.live_sockets() >= sockets).await;
}

fn replies(w: &World, chat: &str) -> Vec<Value> {
    w.bodies(chat, "chat", "reply")
}

/// Goal: a person's message is answered once, as the agent, naming its
/// turn; the turn starts and ends on `work`; the computer is kept awake for
/// the turn and let go after.
#[tokio::test]
async fn a_reply() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("a-reply");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 2).await;
    let said = fake.say(&chat, &person("paul"), json!({ "text": "hi" }));
    let turn = turn_of("juniper", &chat, seq(&said));
    fake.until(WAIT, "a reply", |w| !replies(w, &chat).is_empty() && !w.bodies(&chat, "work", "turn.end").is_empty()).await;
    fake.with(|w| {
        let r = replies(w, &chat);
        assert_eq!(r, vec![json!({ "text": "echo: [paul] hi", "turn": turn })]);
        let reply_record = w.records(&chat, "chat").into_iter().find(|x| x["body"]["turn"] == turn).expect("the reply");
        assert_eq!(reply_record["principal"], "npub1juniper", "the agent answers, never its owner");
        let work: Vec<String> = w.records(&chat, "work").iter().map(|r| r["body"]["kind"].as_str().unwrap_or("").to_string()).collect();
        // its menu, as it first runs a turn in the chat in this life (records::menu_id)
        assert_eq!(work, vec!["turn.start", "commands", "turn.end"]);
        assert_eq!(w.bodies(&chat, "work", "turn.start")[0]["asker"], "npub1paul");
        assert_eq!(w.bodies(&chat, "work", "turn.end")[0]["outcome"], "idle");
    });
    fake.until(WAIT, "the keepalive held, then let go", |w| w.keepalive_log.first() == Some(&true) && w.keepalive_open == 0).await;
    bridge.stop().await;
}

/// A runtime that answers each turn with what it heard, in its own words,
/// so which runtime ran a turn shows in its reply.
struct Heard;

impl fragment_bridge::runtime::Runtime for Heard {
    fn name(&self) -> &'static str {
        "heard"
    }

    fn run(self: Box<Self>, mut io: fragment_bridge::runtime::RuntimeIo) -> fragment_bridge::runtime::RuntimeFuture {
        use fragment_bridge::runtime::{Command, Event};
        Box::pin(async move {
            let _ = io.events.send(Event::Connected(true)).await;
            let mut shutdown = io.shutdown.clone();
            // bounded by the bridge: ends at its shutdown, or when it drops its sender
            loop {
                tokio::select! {
                    c = io.commands.recv() => match c {
                        Some(Command::Start(ts)) => {
                            let _ = io.events.send(Event::Reply { turn: ts.turn.clone(), part: 1, text: format!("heard: {}", ts.text) }).await;
                            let _ = io.events.send(Event::End { turn: ts.turn, outcome: records::Outcome::Idle }).await;
                        }
                        Some(_) => {}
                        None => return Ok(()),
                    },
                    _ = fragment_bridge::net::stopped(&mut shutdown) => return Ok(()),
                }
            }
        })
    }
}

/// Goal: each agent runs on the runtime its `agent.json` names, read as the
/// bridge starts: Juniper's names none (the default, here the scripted
/// agent), Rowan's names `heard`, and Sage's names `claude`, which this
/// bridge does not run, so Sage's turn is refused saying so and nothing
/// answers it. Restart: the next life reads them again.
#[tokio::test]
async fn each_agent_runs_on_the_runtime_its_agent_json_names() {
    use fragment_bridge::runtime::{Runtimes, DEFAULT};
    let fake = Fake::start("127.0.0.1:0", &["juniper", "rowan", "sage"]).await;
    fake.with(|w| {
        w.fragments.get_mut("rowan--k3x9").expect("rowan's fragment").files.insert("agent.json".into(), bytes::Bytes::from(r#"{"tier":"cheap","runtime":"heard"}"#));
        w.fragments.get_mut("sage--k3x9").expect("sage's fragment").files.insert("agent.json".into(), bytes::Bytes::from(r#"{"runtime":"claude"}"#));
    });
    let (j, r, s) = (fake.chat("j-talk", &["juniper"]), fake.chat("r-talk", &["rowan"]), fake.chat("s-talk", &["sage"]));
    let dir = support::dir("runtimes");
    let runtimes = || Runtimes::new().with(DEFAULT, support::script()).with("heard", Box::new(Heard));
    let bridge = support::start_runtimes(support::config(&fake.url(), &dir, support::settings()), runtimes());
    following(&fake, 6).await;
    for chat in [&j, &r, &s] {
        fake.say(chat, &person("paul"), json!({ "text": "hi" }));
    }
    fake.until(WAIT, "each turn ended", |w| [&j, &r, &s].iter().all(|c| !w.bodies(c, "work", "turn.end").is_empty())).await;
    fake.with(|w| {
        assert_eq!(replies(w, &j)[0]["text"], "echo: [paul] hi", "the default runtime");
        assert_eq!(replies(w, &r)[0]["text"], "heard: hi", "the runtime its agent.json names");
        assert!(replies(w, &s).is_empty(), "no runtime answers for a runtime this bridge lacks");
        assert_eq!(w.bodies(&s, "work", "turn.end")[0]["error"], "this computer doesn't run claude agents");
    });
    bridge.stop().await;

    // restart: the same state, read again
    let bridge = support::start_runtimes(support::config(&fake.url(), &dir, support::settings()), runtimes());
    following(&fake, 6).await;
    fake.say(&r, &person("paul"), json!({ "text": "again" }));
    fake.until(WAIT, "rowan's second answer", |w| replies(w, &r).len() == 2).await;
    fake.with(|w| assert_eq!(replies(w, &r)[1]["text"], "heard: again"));
    bridge.stop().await;
}

/// Goal: a first start makes the bridge's state directory, and so `/data`,
/// at once, though it has read nothing of the platform yet and run no turn,
/// so a sleep then has a `/data` to save (the platform's save fails on a
/// `/data` that is not there, and a sleep that fails to save keeps its
/// container); behind the restore gate, nothing is made until the restore
/// is done. Method: a bridge with no agents whose platform does not answer,
/// and one whose restore is pending until the test opens the gate.
#[tokio::test]
async fn a_first_start_makes_its_data() {
    let fake = Fake::start("127.0.0.1:0", &[]).await;
    fake.with(|w| w.down = true);
    let dir = support::dir("first-start-data");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    support::until(WAIT, "its state's directory, made at start", || dir.join("bridge").is_dir()).await;
    bridge.stop().await;
    fake.with(|w| w.down = false);

    let dir = support::dir("first-start-data-gated");
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    cfg.restore_pending = true;
    let restored = cfg.restored.clone();
    let bridge = support::start(cfg, support::script());
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!dir.join("bridge").exists(), "nothing is made before the restore is done");
    std::fs::write(&restored, b"").expect("the restore gate opens");
    support::until(WAIT, "its state's directory, made past the gate", || dir.join("bridge").is_dir()).await;
    bridge.stop().await;
}

/// Goal: a reply streams as drafts, then posts as a record with the same
/// turn, after which its draft is stopped.
#[tokio::test]
async fn streaming_drafts_then_the_final() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("drafts");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 2).await;
    let said = fake.say(&chat, &person("paul"), json!({ "text": "tell me a long story please" }));
    let turn = turn_of("juniper", &chat, seq(&said));
    fake.until(WAIT, "the reply's draft stopped", |w| w.drafts.iter().any(|d| d.2 == turn && d.3.is_none()) && !replies(w, &chat).is_empty()).await;
    fake.with(|w| {
        let mine: Vec<&String> = w.log.iter().filter(|l| l.contains(&turn) || l.starts_with(&format!("record {chat} chat"))).collect();
        let first_draft = w.log.iter().position(|l| l == &format!("draft {chat} {turn} text")).expect("a draft with text");
        let reply_seq = w.records(&chat, "chat").iter().find(|r| r["body"]["turn"] == turn).map(seq).expect("the reply");
        let reply_at = w.log.iter().position(|l| l == &format!("record {chat} chat {reply_seq}")).expect("the reply in the log");
        let stopped = w.log.iter().rposition(|l| l == &format!("draft {chat} {turn} null")).expect("the draft stopped");
        assert!(first_draft < reply_at && reply_at < stopped, "drafts, then the record, then the draft stops: {mine:?}");
        let texts: Vec<&str> = w.drafts.iter().filter(|d| d.2 == turn).filter_map(|d| d.3.as_deref()).collect();
        assert!(texts.iter().all(|t| "echo: [paul] tell me a long story please".starts_with(t)), "each draft is the reply so far: {texts:?}");
    });
    bridge.stop().await;
}

/// Goal: a reply is never held behind its turn's drafts. Drafts go at most
/// one a `DRAFT_INTERVAL_MS`; a draft that would wait out its interval
/// while its turn's reply is already behind it is moot, so the reply goes
/// at once (it waited up to the interval, and a teammate's answer, in its
/// asker's lane, overtook it: the Docker lane's `teammates_ask_each_other`).
/// The reply streams in drafts 1 ms apart, so it all comes within one
/// interval of its first draft.
#[tokio::test]
async fn a_reply_is_not_held_behind_its_drafts_interval() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("drafts-moot");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script_paced(Duration::from_millis(1)));
    following(&fake, 2).await;
    let said = fake.say(&chat, &person("paul"), json!({ "text": "tell me a long story please" }));
    let turn = turn_of("juniper", &chat, seq(&said));
    fake.until(WAIT, "its first draft", |w| w.drafts.iter().any(|d| d.2 == turn && d.3.is_some())).await;
    let drafted = Instant::now();
    fake.until(WAIT, "its reply", |w| replies(w, &chat).iter().any(|r| r["turn"] == turn)).await;
    let held = drafted.elapsed();
    // held, it came the whole interval after; seen within half of it, it was not
    assert!(held < Duration::from_millis(fragment_bridge::limits::DRAFT_INTERVAL_MS / 2), "its reply came {held:?} after its first draft, not held for the interval");
    bridge.stop().await;
}

/// Goal (Paul, 2026-10-24: everything the agent says is a reply in the
/// chat): a tool call is a step on `work`, said first as asked for
/// (`turn.call`, before it runs); the words the agent said before it are a
/// reply of their own, posted before the step and marked `interim` (its
/// turn worked on after them), never the step's; the turn's answer is a
/// reply after it.
#[tokio::test]
async fn tool_steps() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("steps");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 2).await;
    let said = fake.say(&chat, &person("paul"), json!({ "text": "use a tool" }));
    let turn = turn_of("juniper", &chat, seq(&said));
    fake.until(WAIT, "the turn's end", |w| !w.bodies(&chat, "work", "turn.end").is_empty()).await;
    fake.with(|w| {
        let steps = w.bodies(&chat, "work", "turn.step");
        assert_eq!(steps.len(), 1);
        assert_eq!((steps[0]["tool"].as_str(), steps[0]["step"].as_u64(), steps[0]["ok"].as_bool(), steps[0]["turn"].as_str()), (Some("search"), Some(1), Some(true), Some(turn.as_str())));
        assert!(steps[0].get("text").is_none(), "the words are no part of the step: {}", steps[0]);
        assert_eq!((&steps[0]["category"], &steps[0]["args"]), (&json!("web"), &json!("use a tool")), "what it does, and its preview");
        let ids: Vec<String> = w.records(&chat, "work").iter().map(|r| r["body"]["kind"].as_str().unwrap_or("").to_string()).collect();
        assert_eq!(ids, vec!["turn.start", "commands", "turn.call", "turn.step", "turn.end"], "its call said before it ran, then its end");
        let call = w.bodies(&chat, "work", "turn.call").remove(0);
        assert_eq!((&call["tool"], &call["args"], &call["category"], &call["tool_call_id"]), (&json!("search"), &json!("use a tool"), &json!("web"), &json!("call-search")), "{call}");
        let replies: Vec<Value> = w.records(&chat, "chat").into_iter().filter(|r| r["body"]["turn"] == turn).collect();
        let bodies: Vec<Value> = replies.iter().map(|r| r["body"].clone()).collect();
        assert_eq!(bodies, vec![json!({ "text": "Let me look.", "turn": turn, "interim": true }), json!({ "text": "echo: [paul] use a tool", "turn": turn })], "its words, then its answer");
        let step_at = w.records(&chat, "work").into_iter().find(|r| r["body"]["kind"] == "turn.step").and_then(|r| r["at"].as_i64());
        assert!(replies[0]["at"].as_i64() < step_at && step_at < replies[1]["at"].as_i64(), "the words, the step, then the answer: {replies:?} {step_at:?}");
    });
    bridge.stop().await;
}

/// Goal: what a command carries says no rule of the stub's: a `fetch` whose
/// token holds "tOoL" and "fAiL" (as a storage token's JWT once did, #778's
/// CI) is a fetch's turn alone, no tool step, no error, one reply.
#[tokio::test]
async fn a_token_says_no_rule() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("token-rule");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 2).await;
    let said = fake.say(&chat, &person("paul"), json!({ "text": "fetch http://127.0.0.1:9/x with eyJhbGciOiJFUzI1NiJ9.unTOoLfAiLx.sig" }));
    let turn = turn_of("juniper", &chat, seq(&said));
    fake.until(WAIT, "the turn's end", |w| !w.bodies(&chat, "work", "turn.end").is_empty()).await;
    fake.with(|w| {
        assert!(w.bodies(&chat, "work", "turn.step").is_empty(), "no tool step");
        let end = w.bodies(&chat, "work", "turn.end");
        assert_eq!(end[0]["outcome"], "idle", "no error: {end:?}");
        let replies: Vec<Value> = w.records(&chat, "chat").into_iter().filter(|r| r["body"]["turn"] == turn).map(|r| r["body"].clone()).collect();
        assert!(replies.len() == 1 && replies[0]["text"].as_str().is_some_and(|t| t.starts_with("fetch")), "the fetch's one reply: {replies:?}");
    });
    bridge.stop().await;
}

/// Goal: a runtime's notices are its turn's `turn.notice`s, before its end
/// and after it (the stub's `notice`: as Hermes sends its review once the
/// turn is done), never a step nor a reply.
#[tokio::test]
async fn notices_are_the_turns() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("notices");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 2).await;
    let said = fake.say(&chat, &person("paul"), json!({ "text": "a notice please" }));
    let turn = turn_of("juniper", &chat, seq(&said));
    fake.until(WAIT, "the turn's end, then its review's notice", |w| w.bodies(&chat, "work", "turn.notice").len() == 2).await;
    fake.with(|w| {
        let kinds: Vec<String> = w.records(&chat, "work").iter().filter_map(|r| r["body"]["kind"].as_str().filter(|k| k.starts_with("turn.")).map(str::to_string)).collect();
        assert_eq!(kinds, vec!["turn.start", "turn.notice", "turn.end", "turn.notice"], "the turn's records");
        let notices: Vec<(Value, Value, Value)> = w.bodies(&chat, "work", "turn.notice").iter().map(|n| (n["turn"].clone(), n["category"].clone(), n["text"].clone())).collect();
        assert_eq!(notices, vec![(json!(turn), json!("info"), json!("Compressing context")), (json!(turn), json!("memory"), json!("Self-improvement review: Memory updated"))]);
        assert_eq!(w.bodies(&chat, "chat", "reply").len(), 1, "its one reply");
    });
    bridge.stop().await;
}

/// Goal (decision 42): an approval is a card for the agent's owner; while
/// it waits the computer may sleep; the
/// owner's answer resumes the turn, a second answer is ignored, and someone
/// else's never counts.
#[tokio::test]
async fn an_approval_answered() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    fake.add_member(&chat, &person("skyler"), "editor");
    let dir = support::dir("approval");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 2).await;
    fake.say(&chat, &person("paul"), json!({ "text": "do something risky" }));
    fake.until(WAIT, "the prompt", |w| !w.bodies(&chat, "work", "turn.prompt").is_empty()).await;
    let prompt = fake.with(|w| w.bodies(&chat, "work", "turn.prompt")[0].clone());
    assert_eq!(prompt["asks"], "npub1paul");
    assert_eq!(prompt["options"].as_array().map(Vec::len), Some(2));
    let id = prompt["prompt"].as_str().unwrap().to_string();
    tokio::time::sleep(Duration::from_millis(300)).await;
    fake.with(|w| assert_eq!((w.keepalive_open, w.keepalive_log.clone()), (0, vec![true, false]), "the card releases the computer"));

    fake.say(&chat, &person("skyler"), json!({ "kind": "prompt_response", "prompt": id, "option": "deny" }));
    tokio::time::sleep(Duration::from_millis(300)).await;
    fake.with(|w| assert!(w.bodies(&chat, "work", "turn.prompt.closed").is_empty(), "only the owner answers"));
    fake.say(&chat, &person("paul"), json!({ "kind": "prompt_response", "prompt": id, "option": "once" }));
    fake.say(&chat, &person("paul"), json!({ "kind": "prompt_response", "prompt": id, "option": "deny" }));
    fake.until(WAIT, "the reply", |w| !replies(w, &chat).is_empty()).await;
    fake.with(|w| {
        assert!(replies(w, &chat)[0]["text"].as_str().unwrap().ends_with("(approved)"), "the first answer won");
        let closed = w.bodies(&chat, "work", "turn.prompt.closed");
        assert_eq!(closed.len(), 1);
        assert_eq!((closed[0]["outcome"].as_str(), closed[0]["option"].as_str(), closed[0]["by"].as_str()), (Some("answered"), Some("once"), Some("npub1paul")));
    });
    fake.until(WAIT, "released while waiting and after the turn ends", |w| w.keepalive_open == 0 && w.keepalive_log.last() == Some(&false)).await;
    bridge.stop().await;
}

/// Goal: an unanswered prompt expires: the card says so, the turn goes on
/// without the approval, and a late answer changes nothing.
#[tokio::test]
async fn an_approval_expired() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("expired");
    let settings = fragment_bridge::engine::Settings { prompt_ttl_ms: 400, ..support::settings() };
    let bridge = support::start(support::config(&fake.url(), &dir, settings), support::script());
    following(&fake, 2).await;
    fake.say(&chat, &person("paul"), json!({ "text": "risky business" }));
    fake.until(WAIT, "the reply", |w| !replies(w, &chat).is_empty()).await;
    let id = fake.with(|w| {
        let closed = w.bodies(&chat, "work", "turn.prompt.closed");
        assert_eq!(closed[0]["outcome"], "expired");
        assert!(replies(w, &chat)[0]["text"].as_str().unwrap().ends_with("(not approved)"));
        closed[0]["prompt"].as_str().unwrap().to_string()
    });
    fake.say(&chat, &person("paul"), json!({ "kind": "prompt_response", "prompt": id, "option": "once" }));
    tokio::time::sleep(Duration::from_millis(300)).await;
    fake.with(|w| assert_eq!(w.bodies(&chat, "work", "turn.prompt.closed").len(), 1, "a late answer closes nothing"));
    bridge.stop().await;
}

/// Goal: a turn that asks its asker something in words (Hermes' open
/// clarify) posts the question, and the asker's next message is its
/// answer, mid-turn: the turn ends saying it, and the message starts no
/// turn of its own. Someone else's message meanwhile waits its turn.
#[tokio::test]
async fn a_question_answered_in_words() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    fake.add_member(&chat, &person("skyler"), "editor");
    let dir = support::dir("question");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 2).await;
    let asked = fake.say(&chat, &person("paul"), json!({ "text": "name my plant, ask-me" }));
    let turn = turn_of("juniper", &chat, seq(&asked));
    fake.until(WAIT, "the question", |w| replies(w, &chat).iter().any(|r| r["text"] == "What should I call it?")).await;
    let other = fake.say(&chat, &person("skyler"), json!({ "text": "hello juniper" }));
    let answer = fake.say(&chat, &person("paul"), json!({ "text": "Fernando" }));
    fake.until(WAIT, "the asking turn's end, then skyler's", |w| w.bodies(&chat, "work", "turn.end").len() == 2).await;
    fake.with(|w| {
        let r = replies(w, &chat);
        assert_eq!(r[0], json!({ "text": "What should I call it?", "turn": turn }));
        assert_eq!(r[1], json!({ "text": "echo: [paul] name my plant, ask-me (told: Fernando)", "turn": turn }));
        let started: Vec<Value> = w.bodies(&chat, "work", "turn.start").iter().map(|b| b["turn"].clone()).collect();
        assert_eq!(started, vec![json!(turn), json!(turn_of("juniper", &chat, seq(&other)))], "the answer started no turn; skyler's ran after");
        assert!(!started.contains(&json!(turn_of("juniper", &chat, seq(&answer)))));
        assert!(w.bodies(&chat, "work", "turn.end").iter().all(|e| e["outcome"] == "idle"));
        // the chat was told whose answer the turn waited for, once
        assert_eq!(w.bodies(&chat, "work", "turn.asked"), vec![json!({ "kind": "turn.asked", "turn": turn, "asks": person("paul") })]);
    });
    bridge.stop().await;
}

/// A photo in `chat`'s blobs, and how the agent is told of it when `paul`
/// sends it with an answer: the file the bridge downloaded, and where.
fn a_photo(fake: &Fake, chat: &str, dir: &std::path::Path) -> (Value, std::path::PathBuf, String) {
    let bytes = bytes::Bytes::from_static(b"a photo of basil");
    let sha = records::hex(&<sha2::Sha256 as sha2::Digest>::digest(&bytes));
    fake.with(|w| w.fragments.get_mut(chat).unwrap().blobs.insert(sha.clone(), ("image/png".into(), bytes.clone())));
    let at = dir.join("media").join(&sha);
    let told = format!("[paul sent a file: 'basil.png' (image/png). It is on your computer at: {}]", at.display());
    (json!({ "sha256": sha, "size": bytes.len(), "type": "image/png", "name": "basil.png" }), at, told)
}

/// Goal (FIN-405): a running turn's files are never let go for another's
/// room. In a scratch of 100 bytes, a turn waiting on its asker holds its
/// 60-byte file: another chat's 60-byte file finds no room and is told as
/// unread, never taking the first's; once that turn ends, its file goes
/// for the next.
#[tokio::test]
async fn a_running_turns_files_are_never_let_go_for_room() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let (a, b) = (fake.chat("one", &["juniper"]), fake.chat("two", &["juniper"]));
    let dir = support::dir("scratch-turns");
    let file = |chat: &str, fill: u8, name: &str| {
        let bytes = bytes::Bytes::from(vec![fill; 60]);
        let sha = records::hex(&<sha2::Sha256 as sha2::Digest>::digest(&bytes));
        fake.with(|w| w.fragments.get_mut(chat).unwrap().blobs.insert(sha.clone(), ("text/plain".into(), bytes.clone())));
        (json!({ "sha256": sha, "size": 60, "type": "text/plain", "name": name }), dir.join("media").join(&sha))
    };
    let ((fa, at_a), (fb, at_b)) = (file(&a, 1, "a.txt"), file(&b, 2, "b.txt"));
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    cfg.media_max_bytes = 100;
    let bridge = support::start(cfg, support::script());
    following(&fake, 3).await;
    let asking = turn_of("juniper", &a, seq(&fake.say(&a, &person("paul"), json!({ "text": "keep this, ask-me", "attachments": [fa] }))));
    fake.until(WAIT, "the first turn asks, holding its file", |w| replies(w, &a).iter().any(|r| r["turn"] == asking.as_str() && r["text"] == "What should I call it?")).await;
    let other = turn_of("juniper", &b, seq(&fake.say(&b, &person("paul"), json!({ "text": "and this", "attachments": [fb.clone()] }))));
    fake.until(WAIT, "the other chat's reply", |w| replies(w, &b).iter().any(|r| r["turn"] == other.as_str())).await;
    fake.with(|w| assert_eq!(replies(w, &b).iter().find(|r| r["turn"] == other.as_str()).unwrap()["text"], "echo: [paul] and this", "its file had no room: told as unread, none named"));
    assert!(at_a.exists() && !at_b.exists(), "the running turn's file stayed");
    fake.say(&a, &person("paul"), json!({ "text": "Basil" }));
    fake.until(WAIT, "the first turn's end", |w| w.bodies(&a, "work", "turn.end").iter().any(|e| e["turn"] == asking.as_str())).await;
    let again = turn_of("juniper", &b, seq(&fake.say(&b, &person("paul"), json!({ "text": "now this", "attachments": [fb] }))));
    fake.until(WAIT, "the other chat's next reply", |w| replies(w, &b).iter().any(|r| r["turn"] == again.as_str())).await;
    fake.with(|w| assert_eq!(replies(w, &b).iter().find(|r| r["turn"] == again.as_str()).unwrap()["text"], "echo: [paul] now this [got 1: b.txt]"));
    assert!(!at_a.exists() && at_b.exists(), "the ended turn's file went for it");
    bridge.stop().await;
}

/// Goal: a question in words is answered with files too (photos sent as
/// the answer), with words or none: the asker's message is its answer,
/// mid-turn, its files downloaded to the computer as a turn's are and
/// named in its words with where each is (Hermes' clarify takes words
/// alone); it starts no turn of its own.
#[tokio::test]
async fn a_question_answered_with_files() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("question-files");
    let (photo, at, told) = a_photo(&fake, &chat, &dir);
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 2).await;
    let mut turns = Vec::new();
    for (asked, answer, said) in [("name my plant, ask-me", json!({ "attachments": [photo] }), told.clone()), ("name it again, ask-me", json!({ "text": "Fernando", "attachments": [photo] }), format!("Fernando\n{told}"))] {
        let n = turns.len();
        let turn = turn_of("juniper", &chat, seq(&fake.say(&chat, &person("paul"), json!({ "text": asked }))));
        fake.until(WAIT, "the question", |w| replies(w, &chat).iter().filter(|r| r["turn"] == turn.as_str()).any(|r| r["text"] == "What should I call it?")).await;
        let answer = fake.say(&chat, &person("paul"), answer);
        turns.push(turn.clone());
        fake.until(WAIT, "the asking turn's end", |w| w.bodies(&chat, "work", "turn.end").len() == n + 1).await;
        fake.with(|w| {
            let r: Vec<Value> = replies(w, &chat).into_iter().filter(|r| r["turn"] == turn.as_str()).collect();
            assert_eq!(r[1]["text"].as_str(), Some(format!("echo: [paul] {asked} (told: {said})").as_str()), "the answer, its file named with where it is");
            let started: Vec<Value> = w.bodies(&chat, "work", "turn.start").iter().map(|b| b["turn"].clone()).collect();
            assert_eq!(started, turns.iter().map(|t| json!(t)).collect::<Vec<_>>(), "the answer started no turn");
            assert!(!started.contains(&json!(turn_of("juniper", &chat, seq(&answer)))));
        });
        assert_eq!(std::fs::read(&at).expect("the file, where the answer says"), b"a photo of basil");
    }
    bridge.stop().await;
}

/// Goal (Paul on production, 2026-10-22: he typed his answer to a card in
/// the message box; it stayed queued and the card open): while a turn
/// waits on a card that takes words (a clarify's "Other"), its owner's
/// message in the chat answers it, as if typed on the card: the card
/// closes answered with their words, the turn runs on to its reply, and
/// the message starts no turn of its own; someone else's message meanwhile
/// waits its turn. Then words and files: the card shows the words, and the
/// agent is told where the files are.
#[tokio::test]
async fn a_card_answered_by_a_message() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    fake.add_member(&chat, &person("skyler"), "editor");
    let dir = support::dir("card-told");
    let (photo, at, told) = a_photo(&fake, &chat, &dir);
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 2).await;
    let asked = fake.say(&chat, &person("paul"), json!({ "text": "help me choose" }));
    let turn = turn_of("juniper", &chat, seq(&asked));
    fake.until(WAIT, "the card", |w| !w.bodies(&chat, "work", "turn.prompt").is_empty()).await;
    let other = fake.say(&chat, &person("skyler"), json!({ "text": "hello juniper" }));
    tokio::time::sleep(Duration::from_millis(300)).await;
    fake.with(|w| assert!(w.bodies(&chat, "work", "turn.prompt.closed").is_empty(), "someone else's message answers no card"));
    let answer = fake.say(&chat, &person("paul"), json!({ "text": "Tomatoes" }));
    fake.until(WAIT, "the card's turn's end, then skyler's", |w| w.bodies(&chat, "work", "turn.end").len() == 2).await;
    fake.with(|w| {
        let closed = w.bodies(&chat, "work", "turn.prompt.closed");
        assert_eq!(closed.len(), 1);
        assert_eq!((closed[0]["outcome"].as_str(), closed[0]["option"].as_str(), closed[0]["by"].as_str(), closed[0]["text"].as_str()), (Some("answered"), Some("other"), Some("npub1paul"), Some("Tomatoes")), "closed with their words");
        let r: Vec<Value> = replies(w, &chat).into_iter().filter(|r| r["turn"] == turn.as_str()).collect();
        assert_eq!(r.iter().map(|r| r["text"].clone()).collect::<Vec<_>>(), vec![json!("echo: [paul] help me choose (chose: Tomatoes)")], "the turn ran on, its one reply");
        let started: Vec<Value> = w.bodies(&chat, "work", "turn.start").iter().map(|b| b["turn"].clone()).collect();
        assert_eq!(started, vec![json!(turn), json!(turn_of("juniper", &chat, seq(&other)))], "the answer started no turn; skyler's ran after");
        assert!(!started.contains(&json!(turn_of("juniper", &chat, seq(&answer)))));
    });
    // words and files
    let again = turn_of("juniper", &chat, seq(&fake.say(&chat, &person("paul"), json!({ "text": "choose again" }))));
    fake.until(WAIT, "the second card", |w| w.bodies(&chat, "work", "turn.prompt").len() == 2).await;
    fake.say(&chat, &person("paul"), json!({ "text": "these", "attachments": [photo] }));
    fake.until(WAIT, "its end", |w| w.bodies(&chat, "work", "turn.end").len() == 3).await;
    fake.with(|w| {
        assert_eq!(w.bodies(&chat, "work", "turn.prompt.closed")[1]["text"], "these", "the card shows the words");
        let r: Vec<Value> = replies(w, &chat).into_iter().filter(|r| r["turn"] == again.as_str()).collect();
        assert_eq!(r[0]["text"].as_str(), Some(format!("echo: [paul] choose again (chose: these\n{told})").as_str()));
        assert_eq!(w.bodies(&chat, "work", "turn.start").len(), 3, "no turn of its own");
    });
    assert_eq!(std::fs::read(&at).expect("the file, where the answer says"), b"a photo of basil");
    bridge.stop().await;
}

/// Goal (P1, with a question in flight): a turn asking in words that a
/// crash cuts ends once, as lost, and is never run again, whether the next
/// life wakes with the state the crash left (the turn asking), one from
/// before it, or none; and the asker's answer, said to the next life, is
/// told to no turn that life does not own: it is a turn of its own,
/// answered once.
#[tokio::test]
async fn a_question_cut_by_a_crash_is_lost_and_its_answer_is_a_turn() {
    for wakes in ["during", "before", "none"] {
        let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
        let chat = fake.chat("talk", &["juniper"]);
        let dir = support::dir(&format!("question-cut-{wakes}"));
        let cfg = support::config(&fake.url(), &dir, support::settings());
        let runs = support::Runs::default();

        let bridge = support::start_killable(cfg.clone(), support::counting(support::script(), &runs));
        following(&fake, 2).await;
        let before = support::save_state(&dir);
        let asked = fake.say(&chat, &person("paul"), json!({ "text": "name my plant, ask-me" }));
        let turn = turn_of("juniper", &chat, seq(&asked));
        fake.until(WAIT, "the question", |w| replies(w, &chat).iter().any(|r| r["text"] == "What should I call it?")).await;
        // asking on the journal too (`turn.asked`, posted after the
        // question), where a life rolled back to before it reads it
        fake.until(WAIT, "its question on work", |w| !w.bodies(&chat, "work", "turn.asked").is_empty()).await;
        bridge.kill().await;
        fake.until(WAIT, "its sockets closed", |w| w.live_sockets() == 0).await;
        match wakes {
            "before" => support::restore_state(&dir, &before),
            "during" => {}
            _ => support::lose_state(&dir),
        }

        let bridge = support::start_killable(cfg, support::counting(support::script(), &runs));
        fake.until(WAIT, "the cut turn's end", |w| !ends_of(w, &chat, &turn).is_empty()).await;
        // phase 4: a turn that waited on its person is not continued (their
        // answer is its next turn), whatever the next life wakes with: the
        // state the crash left says it asked, and the journal says so of
        // one another life ran (its claim answered 409: `note::waited`)
        let answer = said_and_ended(&fake, &chat, "Fernando").await;
        assert_eq!(runs.all(), vec![turn.clone(), answer.clone()], "{wakes}: the asking turn ran once, and the answer is a turn of its own");
        fake.with(|w| {
            assert_eq!(ends_of(w, &chat, &turn), vec![json!({ "kind": "turn.end", "turn": turn, "outcome": "error", "error": "lost when the computer restarted" })], "{wakes}: one end, as lost");
            assert!(ends_of(w, &chat, &records::continuation_id(&turn)).is_empty(), "{wakes}: never continued");
            let r = replies(w, &chat);
            assert_eq!(r.len(), 2, "{wakes}: the question, then the answer's own reply: {r:?}");
            assert_eq!(r[0], json!({ "text": "What should I call it?", "turn": turn }), "{wakes}");
            // the first turn after the cut one is told of it (P5): the answer's
            let text = r[1]["text"].as_str().unwrap_or("");
            assert_eq!(r[1]["turn"], json!(&answer), "{wakes}");
            assert!(text.starts_with("echo: [paul] Fernando") && text.contains("(told: Your previous turn in this chat was cut short") && text.contains("It was answering: “name my plant, ask-me”") && text.contains("It had replied: “What should I call it?”"), "{wakes}: {text}");
            assert_eq!(ends_of(w, &chat, &answer), vec![json!({ "kind": "turn.end", "turn": answer, "outcome": "idle" })], "{wakes}");
        });
        bridge.stop().await;
    }
}

/// Goal: only the turn's asker stops it; a Stop from anyone else is
/// ignored and the turn answers.
#[tokio::test]
async fn stop_from_the_starter_and_from_someone_else() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    fake.add_member(&chat, &person("skyler"), "editor");
    let dir = support::dir("stop");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 2).await;

    let one = fake.say(&chat, &person("paul"), json!({ "text": "slow one" }));
    let t1 = turn_of("juniper", &chat, seq(&one));
    fake.until(WAIT, "the first turn to run", |w| w.drafts.iter().any(|d| d.2 == t1)).await;
    fake.say(&chat, &person("skyler"), json!({ "kind": "stop", "turn": t1 }));
    fake.until(WAIT, "the first turn's end", |w| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == t1)).await;
    fake.with(|w| {
        let end = w.bodies(&chat, "work", "turn.end").into_iter().find(|e| e["turn"] == t1).unwrap();
        assert_eq!(end["outcome"], "idle", "skyler's Stop was ignored");
        assert!(replies(w, &chat).iter().any(|r| r["turn"] == t1));
    });

    let two = fake.say(&chat, &person("paul"), json!({ "text": "slow two" }));
    let t2 = turn_of("juniper", &chat, seq(&two));
    fake.until(WAIT, "the second turn to run", |w| w.drafts.iter().any(|d| d.2 == t2)).await;
    fake.say(&chat, &person("paul"), json!({ "kind": "stop", "turn": t2 }));
    // its end, then (in the same lane, after it) its draft stopped
    fake.until(WAIT, "the second turn's end and its draft stopped", |w| w.bodies(&chat, "work", "turn.end").iter().any(|e| e["turn"] == t2) && w.drafts.iter().any(|d| d.2 == t2 && d.3.is_none())).await;
    fake.with(|w| {
        let end = w.bodies(&chat, "work", "turn.end").into_iter().find(|e| e["turn"] == t2).unwrap();
        assert_eq!(end["outcome"], "stopped");
        assert!(!replies(w, &chat).iter().any(|r| r["turn"] == t2), "a stopped turn posts no reply");
    });
    bridge.stop().await;
}

/// Goal (lesson 2): a restart catches up on what was said while it was
/// down and starts nothing twice; a turn running when it stopped is ended,
/// never run again.
#[tokio::test]
async fn catch_up_after_a_restart_without_a_duplicate() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("restart");
    let cfg = support::config(&fake.url(), &dir, support::settings());
    let bridge = support::start(cfg.clone(), support::script());
    following(&fake, 2).await;
    fake.say(&chat, &person("paul"), json!({ "text": "one" }));
    fake.until(WAIT, "one's reply", |w| replies(w, &chat).len() == 1).await;

    // a turn running when the bridge stops
    let slow = fake.say(&chat, &person("paul"), json!({ "text": "slow" }));
    let ts = turn_of("juniper", &chat, seq(&slow));
    fake.until(WAIT, "the slow turn to run", |w| w.drafts.iter().any(|d| d.2 == ts)).await;
    let took = bridge.stop().await;
    assert!(took < Duration::from_secs(3), "stopped in {took:?}");
    fake.until(WAIT, "its sockets closed", |w| w.live_sockets() == 0).await;

    // said while it was down
    let two = fake.say(&chat, &person("paul"), json!({ "text": "two" }));
    let bridge = support::start(cfg.clone(), support::script());
    fake.until(WAIT, "two's reply", |w| replies(w, &chat).iter().any(|r| r["turn"] == turn_of("juniper", &chat, seq(&two)))).await;
    fake.with(|w| {
        let end = w.bodies(&chat, "work", "turn.end").into_iter().find(|e| e["turn"] == ts).expect("the slow turn ended");
        assert_eq!(end["outcome"], "error");
        assert!(!replies(w, &chat).iter().any(|r| r["turn"] == ts), "never run again");
        // phase 4: continued once, by the computer, before two
        let cont = records::continuation_id(&ts);
        let r = replies(w, &chat);
        assert_eq!(r.len(), 3, "one, the slow turn's continuation, and two, once each: {r:?}");
        assert!(r[1]["turn"] == cont.as_str() && r[1]["text"].as_str().is_some_and(|t| t.starts_with("echo: [your computer] I restarted")), "{r:?}");
        assert_eq!(w.bodies(&chat, "work", "turn.start").len(), 4, "four turns, each started once");
    });
    // and a second restart, with nothing new, starts nothing
    bridge.stop().await;
    let bridge = support::start(cfg, support::script());
    following(&fake, 2).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    fake.with(|w| {
        assert_eq!(w.bodies(&chat, "work", "turn.start").len(), 4, "nothing more");
        let subs = &w.fragments[&chat].subscriptions;
        assert_eq!(subs.len(), 1, "one wake subscription, however many boots: {subs:?}");
        assert_eq!(subs[0]["wake"], true);
    });
    bridge.stop().await;
}

/// Goal (security; valid, invalid and restart): a record relaying the
/// agent's owner, carried by a key that is none of the chat's members, is
/// its owner's only in a chat whose members mark the agent's row as that
/// door (`door`, a connector's binding while open): a hosted connector's,
/// its row marked only after the bridge read one of its records with no
/// door marked (an unlink, and a link again moments later, the agent a
/// member throughout), read live or caught up by a new life, is asked as
/// its owner.
/// The same record in a chat that is no door of its (a record an editor
/// scheduled, fired as the chat's own key before the bridge read it), or
/// from a connector whose platform marks no row (one before `door`), is
/// asked by its carrier, never as its owner.
#[tokio::test]
async fn a_relayed_record_is_its_owners_only_through_its_door() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let door = fake.connector("tgdoor", "juniper", None);
    let old = fake.connector("olddoor", "juniper", None);
    let relayed = |text: &str| json!({ "text": text, "to": ["npub1juniper"], "relayed": { "via": "telegram", "for": "npub1paul", "agent": "juniper--k3x9" } });
    let asker = |w: &World, chat: &str, said: &Value| w.bodies(chat, "work", "turn.start").into_iter().find(|t| t["turn"] == turn_of("juniper", chat, seq(said))).map(|t| t["asker"].clone());
    // appended before the bridge reads the chat: a forgery its cursor is behind
    let forged = fake.say(&chat, "npub1talkk3x9", relayed("forged"));
    let dir = support::dir("relayed-door");
    let cfg = support::config(&fake.url(), &dir, support::settings());
    let bridge = support::start(cfg.clone(), support::script());
    following(&fake, 4).await;
    // read while no door is marked (unlinked: what came before its unlink,
    // read after): its carrier's, and the chat's view knows its key now
    let stale = fake.say(&door, "npub1tgdoor", relayed("said before the unlink"));
    fake.until(WAIT, "the stale relay's turn", |w| asker(w, &door, &stale).is_some()).await;
    fake.with(|w| assert_eq!(asker(w, &door, &stale), Some(json!("npub1tgdoor")), "no door marked: its carrier's"));
    // its owner links it again at once, the agent a member throughout: its row says so
    fake.with(|w| w.fragments.get_mut(&door).unwrap().members.iter_mut().find(|m| m.principal == "npub1juniper").unwrap().door = Some("telegram".into()));
    let live = fake.say(&door, "npub1tgdoor", relayed("from telegram"));
    let unmarked = fake.say(&old, "npub1olddoor", relayed("from an older platform"));
    fake.until(WAIT, "the three turns", |w| asker(w, &chat, &forged).is_some() && asker(w, &door, &live).is_some() && asker(w, &old, &unmarked).is_some()).await;
    fake.with(|w| {
        assert_eq!(asker(w, &chat, &forged), Some(json!("npub1talkk3x9")), "the chat's own key: its own message, never its owner's");
        assert_eq!(asker(w, &door, &live), Some(json!("npub1paul")), "its door's, bound since the chat was read: its owner's");
        assert_eq!(asker(w, &old, &unmarked), Some(json!("npub1olddoor")), "no row says a door: its carrier's");
    });
    // a new life, one more said through the door meanwhile
    bridge.stop().await;
    fake.until(WAIT, "its sockets closed", |w| w.live_sockets() == 0).await;
    let later = fake.say(&door, "npub1tgdoor", relayed("while it slept"));
    let bridge = support::start(cfg, support::script());
    fake.until(WAIT, "its turn", |w| asker(w, &door, &later).is_some()).await;
    fake.with(|w| assert_eq!(asker(w, &door, &later), Some(json!("npub1paul")), "a new life reads its door again"));
    bridge.stop().await;
}

/// Goal (lesson 5): when the API drops every socket (a deploy) or goes
/// down a while, the bridge comes back on its own and answers what was
/// said meanwhile, once.
#[tokio::test]
async fn reconnect_after_the_api_drops() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("reconnect");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 2).await;
    fake.drop_sockets();
    fake.with(|w| w.down = true);
    fake.say(&chat, &person("paul"), json!({ "text": "while down" }));
    tokio::time::sleep(Duration::from_millis(700)).await;
    fake.with(|w| w.down = false);
    let started = Instant::now();
    fake.until(WAIT * 3, "the reply after it came back", |w| replies(w, &chat).len() == 1).await;
    assert!(started.elapsed() < Duration::from_secs(20));
    fake.say(&chat, &person("paul"), json!({ "text": "after" }));
    fake.until(WAIT, "a reply to after", |w| replies(w, &chat).len() == 2).await;
    fake.with(|w| assert_eq!(w.bodies(&chat, "work", "turn.start").len(), 2));
    // a post the platform fails is tried again, as the same record
    fake.with(|w| w.fail_posts = 2);
    fake.say(&chat, &person("paul"), json!({ "text": "flaky" }));
    fake.until(WAIT * 2, "a reply through failed posts", |w| replies(w, &chat).len() == 3).await;
    bridge.stop().await;
}

/// Goal: two agents on one computer, each in its own chat, answer as
/// themselves.
#[tokio::test]
async fn two_agents_on_one_computer() {
    let fake = Fake::start("127.0.0.1:0", &["juniper", "rowan"]).await;
    let talk = fake.chat("talk", &["juniper"]);
    let notes = fake.chat("notes", &["rowan"]);
    let dir = support::dir("two-agents");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 4).await;
    fake.say(&talk, &person("paul"), json!({ "text": "slow a" }));
    fake.say(&notes, &person("paul"), json!({ "text": "slow b" }));
    fake.until(WAIT, "both replies", |w| replies(w, &talk).len() == 1 && replies(w, &notes).len() == 1).await;
    fake.with(|w| {
        let by = |chat: &str| w.records(chat, "chat").into_iter().find(|r| r["body"].get("turn").is_some()).unwrap()["principal"].clone();
        assert_eq!((by(&talk), by(&notes)), (json!("npub1juniper"), json!("npub1rowan")));
    });
    bridge.stop().await;
}

/// The image's ready file (ready.rs), written whole and renamed into place
/// as an image's host writes it.
fn write_ready(file: &std::path::Path, agents: &[&str]) {
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, json!({ "agents": agents }).to_string()).unwrap();
    std::fs::rename(&tmp, file).unwrap();
}

/// Goal (docs/computers.md: a computer's agents may change while it runs):
/// with a ready file, the bridge runs only the agents the image made
/// ready. One assigned while the bridge runs is not followed, however often
/// the computer is read, until the file names it, and then within a tick
/// or two; taken out of the file, it is followed no more. Another agent's
/// turn runs on, whole, through both.
#[tokio::test]
async fn agents_the_image_makes_ready() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let talk = fake.chat("talk", &["juniper"]);
    let dir = support::dir("ready-file");
    let file = dir.join("agents.json");
    write_ready(&file, &["juniper--k3x9"]);
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    cfg.agents_file = Some(file.clone());
    // a pace that makes `slow` take five seconds: a turn that runs through the change
    let script = Box::new(Script { config: ScriptConfig { pace: Duration::from_millis(250), scratch: std::env::temp_dir().join("bridge-test-script"), data: std::env::temp_dir().join("bridge-test-data"), memory: None } });
    let bridge = support::start(cfg, script);
    following(&fake, 2).await;
    let slow = fake.say(&talk, &person("paul"), json!({ "text": "slow, while maple arrives" }));
    let slow_turn = turn_of("juniper", &talk, seq(&slow));
    fake.until(WAIT, "juniper's turn running", |w| w.keepalive_open == 1).await;

    fake.add_agent("maple");
    let grove = fake.chat("grove", &["maple"]);
    fake.say(&grove, &person("paul"), json!({ "text": "hello maple" }));
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    fake.with(|w| {
        assert!(replies(w, &grove).is_empty(), "not ready, maple is not run: {:?}", replies(w, &grove));
        assert_eq!(w.live_sockets(), 2, "nor followed");
    });
    let t = Instant::now();
    write_ready(&file, &["juniper--k3x9", "maple--k3x9"]);
    fake.until(WAIT, "maple's reply, once the image made it ready", |w| replies(w, &grove).len() == 1).await;
    let took = t.elapsed();
    eprintln!("ready file to maple's reply: {} ms", took.as_millis());
    assert!(took < Duration::from_secs(4), "within a tick or two of the file: {took:?}");
    fake.until(WAIT, "juniper's slow turn's end", |w| w.bodies(&talk, "work", "turn.end").iter().any(|e| e["turn"] == slow_turn)).await;
    fake.with(|w| {
        let end = w.bodies(&talk, "work", "turn.end").into_iter().find(|e| e["turn"] == slow_turn).unwrap();
        assert_eq!(end["outcome"], "idle", "juniper's turn ran on through the change: {end}");
        assert!(replies(w, &talk).iter().any(|r| r["turn"] == slow_turn.as_str() && r["text"].as_str().is_some_and(|t| t.contains("while maple arrives"))));
        assert_eq!(w.records(&grove, "chat").iter().filter(|r| r["principal"] == "npub1maple").count(), 1, "maple answered as itself");
    });

    // Replay: the file written again with the same agents changes nothing.
    write_ready(&file, &["juniper--k3x9", "maple--k3x9"]);
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    fake.with(|w| assert_eq!(w.live_sockets(), 4, "juniper's and maple's tasks and chats, once each"));

    // Out of the file: maple is followed no more, and its chat goes unanswered.
    write_ready(&file, &["juniper--k3x9"]);
    fake.until(WAIT, "maple's follows dropped", |w| w.live_sockets() == 2).await;
    fake.say(&grove, &person("paul"), json!({ "text": "still there?" }));
    tokio::time::sleep(Duration::from_millis(2_000)).await;
    fake.with(|w| assert_eq!(replies(w, &grove).len(), 1, "no longer run: {:?}", replies(w, &grove)));
    bridge.stop().await;
}

/// Goal: an agent of the computer added to a chat where another of its
/// agents leads answers its `@mention` at once, and the lead does not: the
/// `joined` notice makes the lead's view of the chat (read moments before,
/// within its 30 s life) stale, so it is read again before the mention.
#[tokio::test]
async fn an_agent_that_just_joined_answers_its_mention() {
    let fake = Fake::start("127.0.0.1:0", &["juniper", "rowan"]).await;
    let talk = fake.chat("talk", &["juniper"]);
    let dir = support::dir("joined-mention");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 3).await;
    fake.say(&talk, &person("paul"), json!({ "text": "hello juniper" }));
    fake.until(WAIT, "the lead's reply, its view of the chat read", |w| replies(w, &talk).len() == 1).await;
    fake.join(&talk, "rowan");
    fake.until(WAIT, "rowan following the chat it joined", |w| w.live_sockets() == 4).await;
    fake.say(&talk, &person("paul"), json!({ "text": "@rowan welcome" }));
    fake.until(WAIT, "rowan's reply", |w| replies(w, &talk).len() == 2).await;
    tokio::time::sleep(Duration::from_millis(1_000)).await;
    fake.with(|w| {
        let by: Vec<Value> = w.records(&talk, "chat").into_iter().filter(|r| r["body"].get("turn").is_some()).map(|r| r["principal"].clone()).collect();
        assert_eq!(by, vec![json!("npub1juniper"), json!("npub1rowan")], "rowan answers its mention, the lead does not");
    });
    bridge.stop().await;
}

/// The agent's fragments listed (`GET /api/fragments`), failed or not.
fn listings(w: &World) -> usize {
    w.calls.iter().filter(|c| *c == "GET /api/fragments").count()
}

/// Goal (docs/computers.md, "An agent added to a fragment wakes its
/// computer": woken, it follows the new chat before anyone speaks there): a
/// listing of the agent's fragments that fails (a 503, a call that went
/// unanswered) is asked again within seconds, never left to the next
/// cadence (`DISCOVER_EVERY_MS`, 5 minutes). At a start nothing is
/// followed until one lists: its chats, and its `tasks`, so the `joined`
/// that woke it too (canary round 4, 2026-10-16: woken by a join, a
/// computer followed nothing for the lane's 300 s). Method: a life follows
/// its chat and stops (a sleep); asleep, its agent joins a new chat; the
/// next life's first two listings fail. Valid: it follows the new chat
/// within the backoff's first waits, and answers there. Replay: each of its
/// chats and its tasks once, one wake subscription on the new chat, and no
/// listing past the failed two, its start's, and the join's.
#[tokio::test]
async fn woken_by_a_join_it_follows_through_a_failed_listing() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    fake.chat("talk", &["juniper"]);
    let dir = support::dir("join-failed-listing");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 2).await;
    bridge.stop().await;
    fake.until(WAIT, "the first life's sockets closed", |w| w.live_sockets() == 0).await;

    let next = fake.chat("next", &[]);
    fake.join(&next, "juniper");
    let before = fake.with(|w| {
        w.fail_lists = 2;
        listings(w)
    });
    let t = Instant::now();
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    // within the backoff's first waits (0.5-1.5 s, then 1-3 s), not the next cadence
    fake.until(WAIT, "the new chat followed, through two failed listings", |w| w.live_sockets() == 3 && w.fragments[&next].subscriptions.len() == 1).await;
    eprintln!("start to following the new chat, two listings failed: {} ms", t.elapsed().as_millis());
    fake.until(WAIT, "the join's listing", |w| listings(w) == before + 4).await;
    let said = fake.say(&next, &person("paul"), json!({ "text": "hello in the new chat" }));
    fake.until(WAIT, "its reply there", |w| replies(w, &next).len() == 1).await;
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    fake.with(|w| {
        assert_eq!(replies(w, &next), vec![json!({ "text": "echo: [paul] hello in the new chat", "turn": turn_of("juniper", &next, seq(&said)) })]);
        assert_eq!(w.live_sockets(), 3, "its tasks and both chats, once each");
        assert_eq!(w.fragments[&next].subscriptions.len(), 1);
        assert_eq!(listings(w), before + 4, "two failed, its start's, the join's: no more");
    });
    bridge.stop().await;
}

/// Goal: awake, a `joined` is followed at once whatever one read of the
/// platform answers: a read of the computer that fails, or a listing that
/// does, never leaves the new chat to the next cadence. Method: a bridge
/// following its chat; the next read of the computer and the next listing
/// fail; its agent joins a new chat. It follows that chat within seconds,
/// and answers there.
#[tokio::test]
async fn awake_a_join_is_followed_through_failed_reads() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    fake.chat("talk", &["juniper"]);
    let dir = support::dir("join-failed-reads");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 2).await;
    fake.with(|w| {
        w.fail_computer_reads = 1;
        w.fail_lists = 1;
    });
    let next = fake.chat("next", &[]);
    fake.join(&next, "juniper");
    // within the backoff's first wait (0.5-1.5 s), not the next cadence
    fake.until(WAIT, "the new chat followed", |w| w.live_sockets() == 3).await;
    fake.say(&next, &person("paul"), json!({ "text": "hello in the new chat" }));
    fake.until(WAIT, "its reply there", |w| replies(w, &next).len() == 1).await;
    bridge.stop().await;
}

/// Goal: one of the agent's fragments that keeps failing (its channels
/// answer 500) keeps it from none of its other chats, nor its tasks; that
/// one alone is asked again, on a growing backoff (not at every tick, and
/// with no listing of the rest), and is followed once it answers. Method:
/// an agent in two chats, the first it lists broken from the start, then
/// healed.
#[tokio::test]
async fn a_broken_fragment_keeps_the_agent_from_no_other_chat() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let broken = fake.chat("broken", &["juniper"]);
    let talk = fake.chat("talk", &["juniper"]);
    fake.with(|w| w.broken.push(broken.clone()));
    let dir = support::dir("broken-fragment");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    // backoff waits of 0.5-1.5 s, then 1-3 s, then 2-6 s: two to four reads in 4 s
    tokio::time::sleep(Duration::from_secs(4)).await;
    let path = format!("GET /api/f/{broken}/channels");
    let (reads, listed) = fake.with(|w| (w.calls.iter().filter(|c| **c == path).count(), listings(w)));
    assert!((2..=4).contains(&reads), "asked again on a backoff: {reads} reads in 4 s");
    assert_eq!(listed, 1, "the broken fragment alone is asked again, not the list");
    following(&fake, 2).await;
    fake.say(&talk, &person("paul"), json!({ "text": "hi" }));
    fake.until(WAIT, "a reply in the chat that answers", |w| replies(w, &talk).len() == 1).await;
    fake.with(|w| w.broken.clear());
    fake.until(WAIT * 3, "the healed chat followed", |w| w.live_sockets() == 3).await;
    fake.say(&broken, &person("paul"), json!({ "text": "and here" }));
    fake.until(WAIT, "a reply in the healed chat", |w| replies(w, &broken).len() == 1).await;
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    fake.with(|w| assert_eq!(w.live_sockets(), 3, "each once"));
    bridge.stop().await;
}

/// Goal: an agent that leaves the computer (here, the image's ready file no
/// longer names it) while its listing is still asked again is followed no
/// more once the platform answers: its discovery goes with it. Method: two
/// agents whose listings keep failing; one leaves the ready file; then the
/// platform answers.
#[tokio::test]
async fn an_agent_that_left_is_not_followed_by_its_listing() {
    let fake = Fake::start("127.0.0.1:0", &["juniper", "maple"]).await;
    fake.chat("talk", &["juniper"]);
    let grove = fake.chat("grove", &["maple"]);
    let dir = support::dir("left-mid-listing");
    let file = dir.join("agents.json");
    write_ready(&file, &["juniper--k3x9", "maple--k3x9"]);
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    cfg.agents_file = Some(file.clone());
    fake.with(|w| w.fail_lists = 1_000);
    let bridge = support::start(cfg, support::script());
    fake.until(WAIT, "both agents' listings asked", |w| listings(w) >= 2).await;
    write_ready(&file, &["juniper--k3x9"]);
    fake.until(WAIT, "the computer read again for the ready file", |w| w.calls.iter().filter(|c| *c == "GET /api/computer").count() >= 2).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    fake.with(|w| w.fail_lists = 0);
    following(&fake, 2).await;
    tokio::time::sleep(Duration::from_millis(5_000)).await;
    fake.with(|w| {
        assert_eq!(w.live_sockets(), 2, "juniper's tasks and chat alone");
        assert!(w.fragments[&grove].subscriptions.is_empty(), "maple subscribed to nothing");
    });
    bridge.stop().await;
}

/// Goal (decision 8): in a group, the lead (the first agent added) answers
/// a message naming no one; an `@mention` picks who answers; a reply that
/// names another agent hands off to it.
#[tokio::test]
async fn a_group_mention_picks_the_agent() {
    let fake = Fake::start("127.0.0.1:0", &["juniper", "rowan"]).await;
    let group = fake.chat("group", &["juniper", "rowan"]);
    let dir = support::dir("group");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 4).await;
    fake.say(&group, &person("paul"), json!({ "text": "hello everyone" }));
    fake.until(WAIT, "the lead's reply", |w| replies(w, &group).len() == 1).await;
    fake.say(&group, &person("paul"), json!({ "text": "@rowan your turn" }));
    fake.until(WAIT, "rowan's reply", |w| replies(w, &group).len() == 2).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    fake.with(|w| {
        let who: Vec<String> = w.records(&group, "chat").into_iter().filter(|r| r["body"].get("turn").is_some()).map(|r| r["principal"].as_str().unwrap().to_string()).collect();
        assert_eq!(who, vec!["npub1juniper", "npub1rowan"]);
    });
    // juniper's reply names rowan (the script echoes what it was told)
    fake.say(&group, &person("paul"), json!({ "text": "juniper, ask @rowan too", "to": ["npub1juniper"] }));
    fake.until(WAIT, "juniper's hand-off, and rowan's answer to it", |w| replies(w, &group).len() == 4).await;
    fake.with(|w| {
        let r = replies(w, &group);
        assert_eq!(r[2]["to"], json!(["npub1rowan"]), "juniper's reply hands off");
        assert_eq!(r[2]["hop"], 1);
        assert!(r[3]["text"].as_str().unwrap().starts_with("echo: [Juniper]"), "rowan answers juniper's message, told it by its name: {}", r[3]["text"]);
    });
    bridge.stop().await;
}

/// Goal (Alex's review of #631): a chat's writers keep their names past
/// one `__people` call's 64. In a chat of its owner, two agents and 63 more
/// people (66 to name), the last person's message is told by their email,
/// and the other agent's hand-off by its name: whoever writes is asked
/// first, and one past the bound is left unnamed, so its first record asks.
#[tokio::test]
async fn names_hold_past_one_people_call() {
    let fake = Fake::start("127.0.0.1:0", &["juniper", "rowan"]).await;
    let crowd = fake.chat("crowd", &["juniper", "rowan"]);
    fake.with(|w| {
        let f = w.fragments.get_mut(&crowd).expect("the chat");
        for i in 0..63 {
            f.members.push(support::fake::Member { principal: person(&format!("p{i}")), role: "editor".into(), kind: "person".into(), added_at: 100 + i, door: None });
            w.names.insert(person(&format!("p{i}")), format!("p{i}@example.test"));
        }
    });
    let dir = support::dir("crowd");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 4).await;
    fake.say(&crowd, &person("p62"), json!({ "text": "hello from the back", "to": ["npub1juniper"] }));
    fake.until(WAIT, "juniper's answer to the last person", |w| replies(w, &crowd).len() == 1).await;
    // rowan's reply names juniper: a hand-off, which juniper is told by rowan's name
    fake.say(&crowd, &person("paul"), json!({ "text": "rowan, ask @juniper too", "to": ["npub1rowan"] }));
    fake.until(WAIT, "rowan's hand-off, and juniper's answer to it", |w| replies(w, &crowd).len() == 3).await;
    fake.with(|w| {
        let r = replies(w, &crowd);
        assert!(r[0]["text"].as_str().unwrap().starts_with("echo: [p62@example.test] hello from the back"), "the 64th person, by their email: {}", r[0]["text"]);
        assert_eq!(r[1]["to"], json!(["npub1juniper"]), "rowan's reply hands off");
        assert!(r[2]["text"].as_str().unwrap().starts_with("echo: [Rowan]"), "the other agent, by its name: {}", r[2]["text"]);
    });
    bridge.stop().await;
}

/// Goal (decision 8): two scripted agents told to name each other hand off
/// A, B, A, B and stop at the hop cap. Invalid: an agent's post made around
/// the bridge right after (the CLI's: no `hop`, which once read as 0 and
/// started the loop over) is one hop past its turn just ended: answered
/// once, and the answer hands on nothing.
#[tokio::test]
async fn a_scripted_hand_off_loop_stops_at_the_cap() {
    let fake = Fake::start("127.0.0.1:0", &["juniper", "rowan"]).await;
    let group = fake.chat("group", &["juniper", "rowan"]);
    let dir = support::dir("hand-off-loop");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 4).await;
    // each echoes what it was told, so each reply names both agents
    fake.say(&group, &person("paul"), json!({ "text": "loop @juniper @rowan", "to": ["npub1juniper"] }));
    let cap = 1 + fragment_bridge::limits::HOPS_MAX as usize;
    fake.until(WAIT, "the loop's replies up to the cap", |w| replies(w, &group).len() == cap).await;
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    let by = |w: &World| -> Vec<String> { w.records(&group, "chat").into_iter().filter(|r| r["body"].get("turn").is_some()).map(|r| r["principal"].as_str().unwrap().to_string()).collect() };
    fake.with(|w| {
        assert_eq!(by(w), vec!["npub1juniper", "npub1rowan", "npub1juniper", "npub1rowan"], "A, B, A, B, then nothing");
        let hops: Vec<Value> = replies(w, &group).iter().map(|r| r["hop"].clone()).collect();
        assert_eq!(hops, vec![json!(1), json!(2), json!(3), json!(4)], "each hands on, the last past the cap");
    });
    // juniper posts around the bridge, as `fragment post` does: no hop
    fake.say(&group, "npub1juniper", json!({ "text": "@rowan once more, then back to @juniper", "to": ["npub1rowan"] }));
    fake.until(WAIT, "rowan's one answer", |w| replies(w, &group).len() == cap + 1).await;
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    fake.with(|w| {
        assert_eq!(replies(w, &group).len(), cap + 1, "answered once, the loop not started again: {:?}", by(w));
        assert_eq!(replies(w, &group)[cap]["to"], json!(["npub1juniper"]), "its answer names juniper, who does not take it");
    });
    bridge.stop().await;
}

/// Goal: attachments both ways: a message's files reach the runtime, and a
/// reply's files are uploaded as the chat's blobs and listed on it.
#[tokio::test]
async fn attachments_both_ways() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let bytes = bytes::Bytes::from_static(b"hello file");
    let sha = records::hex(&<sha2::Sha256 as sha2::Digest>::digest(&bytes));
    fake.with(|w| w.fragments.get_mut(&chat).unwrap().blobs.insert(sha.clone(), ("text/plain".into(), bytes.clone())));
    let dir = support::dir("attachments");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 2).await;
    fake.say(&chat, &person("paul"), json!({ "text": "see this", "attachments": [{ "sha256": sha, "size": bytes.len(), "type": "text/plain", "name": "a.txt" }] }));
    fake.until(WAIT, "its reply", |w| replies(w, &chat).len() == 1).await;
    fake.with(|w| assert!(replies(w, &chat)[0]["text"].as_str().unwrap().ends_with("[got 1: a.txt]")));
    fake.say(&chat, &person("paul"), json!({ "text": "draw me something" }));
    fake.until(WAIT, "a reply with a file", |w| replies(w, &chat).len() == 2).await;
    fake.with(|w| {
        let r = &replies(w, &chat)[1];
        let a = &r["attachments"][0];
        assert_eq!((a["name"].as_str(), a["type"].as_str()), (Some("drawing.txt"), Some("text/plain")));
        assert!(w.fragments[&chat].blobs.contains_key(a["sha256"].as_str().unwrap()), "its bytes are the chat's blob");
    });
    bridge.stop().await;
}

/// Goal (decision 38): a routine (a record on the agent's `tasks`) is a
/// turn in its chat, asked as its owner.
#[tokio::test]
async fn a_routine_is_a_turn() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("routine");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 2).await;
    fake.with(|w| w.append("juniper--k3x9", "tasks", "npub1paul", json!({ "kind": "routine", "text": "water the plants", "chat": chat })));
    fake.until(WAIT, "the routine's reply", |w| replies(w, &chat).len() == 1).await;
    fake.with(|w| {
        assert_eq!(replies(w, &chat)[0]["text"], "echo: [your routine] water the plants");
        assert_eq!(w.bodies(&chat, "work", "turn.start")[0]["cause"]["channel"], "tasks");
        assert_eq!(w.fragments["juniper--k3x9"].subscriptions.len(), 1, "the tasks channel wakes it too");
    });
    bridge.stop().await;
}

/// Goal (Paul, 2026-10-26: "everything proactive goes home"): a routine
/// that names no chat runs in its agent's home as it fires: its own chat
/// (`<label>-chat`) with no agent.json; its SimpleX chat, the one its link
/// names (its `link.json`), once agent.json's `home` says `simplex`. A home
/// that cannot be read (its owner's list refused) loses no fire: it is read
/// again, and the routine runs once; a look for a SimpleX door that fails
/// leaves it to its link's chat. A restart reads the fires again and
/// runs none twice; its link let go, `simplex` is its own chat; one with no
/// chat of its own at all runs nowhere.
#[tokio::test]
async fn a_routine_with_no_chat_runs_at_home() {
    use fragment_bridge::simplex::{link, run};
    let fake = Fake::start("127.0.0.1:0", &["juniper", "maple"]).await;
    let own = fake.chat_named("juniper-chat--h6j7", &["juniper"]);
    let simplex = fake.chat_named("juniper-simplex--w9x2", &["juniper"]);
    let dir = support::dir("routine-home");
    // its link, bound, naming its SimpleX chat (no core runs here)
    let linked = |phase: link::Phase| {
        let l = link::Link { phase, ..Default::default() };
        let saved = run::Saved { identity: "npub1juniper".into(), generation: 1, link: l, used: Default::default(), abandoned: Default::default(), receiving: Default::default(), sending: Default::default(), chat: Some(simplex.clone()), moved: None, carried: vec![] };
        run::store(&dir.join("simplex").join("juniper--k3x9"), &saved).expect("its link's file");
    };
    linked(link::Phase::Linked { contact: 3, name: "paul".into() });
    let config = || {
        let mut cfg = support::config(&fake.url(), &dir, support::settings());
        cfg.simplex = Some(run::Config { bin: dir.join("no-core"), dir: dir.join("simplex"), smp: None, xftp: None });
        cfg
    };
    let bridge = support::start(config(), support::script());
    following(&fake, 4).await;
    let home = |text: &str| json!({ "kind": "routine", "text": text });
    let said = |w: &World, chat: &str| replies(w, chat).iter().filter_map(|r| r["text"].as_str().map(str::to_string)).collect::<Vec<_>>();
    // no agent.json: its own chat
    fake.with(|w| w.append("juniper--k3x9", "tasks", "npub1juniper", home("water the plants")));
    fake.until(WAIT, "the routine in its own chat", |w| said(w, &own).len() == 1).await;
    // its home its SimpleX chat: the one its link names
    fake.with(|w| w.fragments.get_mut("juniper--k3x9").expect("its fragment").files.insert("agent.json".into(), bytes::Bytes::from(r#"{"tier":"cheap","home":"simplex"}"#)));
    fake.with(|w| w.append("juniper--k3x9", "tasks", "npub1paul", home("call mom")));
    fake.until(WAIT, "the routine in its SimpleX chat", |w| said(w, &simplex).len() == 1).await;
    // its home unread at first: read again, and run once
    fake.with(|w| {
        w.fail_lists = 2;
        w.append("juniper--k3x9", "tasks", "npub1paul", home("check the shelf"));
    });
    fake.until(WAIT * 2, "the routine whose home was read again", |w| said(w, &simplex).len() == 2).await;
    // its look for a SimpleX door failing (every chat's members), its link
    // standing: its link's chat all the same, never held
    fake.with(|w| {
        w.fail_members = 1000;
        w.append("juniper--k3x9", "tasks", "npub1paul", home("check the stove"));
    });
    fake.until(WAIT, "the routine in its link's chat while its door's look fails", |w| said(w, &simplex).len() == 3).await;
    fake.with(|w| w.fail_members = 0);
    // maple has no chat of its own: its routine runs nowhere
    fake.with(|w| w.append("maple--k3x9", "tasks", "npub1paul", home("nowhere to go")));
    tokio::time::sleep(Duration::from_millis(500)).await;
    bridge.stop().await;
    // a restart, its link let go: the fires read again run nothing twice, and `simplex` is its own chat
    linked(link::Phase::Off);
    let bridge = support::start(config(), support::script());
    following(&fake, 4).await;
    fake.with(|w| w.append("juniper--k3x9", "tasks", "npub1paul", home("feed the cat")));
    fake.until(WAIT, "the routine back in its own chat", |w| said(w, &own).len() == 2).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    bridge.stop().await;
    fake.with(|w| {
        assert_eq!(said(w, &own), ["echo: [your routine] water the plants", "echo: [your routine] feed the cat"]);
        assert_eq!(said(w, &simplex), ["echo: [your routine] call mom", "echo: [your routine] check the shelf", "echo: [your routine] check the stove"], "nothing again after a restart");
        let maples: Vec<Value> = w.fragments.values().flat_map(|f| f.channels.get("work").map(|c| c.records.clone()).unwrap_or_default()).filter(|r| r["body"]["kind"] == "turn.start" && r["body"]["agent"] == "npub1maple").collect();
        assert!(maples.is_empty(), "maple's routine ran nowhere: {maples:?}");
    });
}

/// Goal (D3's review): an agent whose SimpleX is a door (a connector its
/// owner bound from Settings, templates/simplex), its home SimpleX, runs a
/// routine that names no chat in that door's chat, as it would in its
/// computer's SimpleX chat. Valid: its connector bound as its `simplex`
/// door, over a SimpleX chat of its label kept from before. Invalid: a
/// connector bound as another door (`telegram`), or one whose door is not
/// open (its row says none): its own chat. A members read that fails loses
/// no fire: read again, and run once; one chat's that keeps failing is
/// passed over for the door. A restart runs none twice and finds the door
/// again.
#[tokio::test]
async fn a_routine_with_no_chat_runs_in_its_simplex_doors_chat() {
    let fake = Fake::start("127.0.0.1:0", &["juniper", "maple"]).await;
    let own = fake.chat_named("juniper-chat--h6j7", &["juniper"]);
    let telegram = fake.connector("juniper-telegram", "juniper", Some("telegram"));
    let shut = fake.connector("juniper-simplex-2", "juniper", None);
    let door = fake.connector("juniper-simplex", "juniper", Some("simplex"));
    // a chat of its SimpleX label from before (its computer's, unlinked), read first
    let retained = fake.chat_named("juniper-simplex--a1a1", &["juniper"]);
    let maples = fake.chat_named("maple-chat--m2n3", &["maple"]);
    let maple_tg = fake.connector("maple-simplex", "maple", Some("telegram"));
    let dir = support::dir("routine-door-home");
    let config = || support::config(&fake.url(), &dir, support::settings());
    fake.with(|w| {
        for agent in ["juniper--k3x9", "maple--k3x9"] {
            w.fragments.get_mut(agent).expect("its fragment").files.insert("agent.json".into(), bytes::Bytes::from(r#"{"tier":"cheap","home":"simplex"}"#));
        }
    });
    let bridge = support::start(config(), support::script());
    following(&fake, 4).await;
    let home = |text: &str| json!({ "kind": "routine", "text": text });
    let said = |w: &World, chat: &str| replies(w, chat).iter().filter_map(|r| r["text"].as_str().map(str::to_string)).collect::<Vec<_>>();
    fake.with(|w| w.append("juniper--k3x9", "tasks", "npub1paul", home("call mom")));
    fake.until(WAIT, "the routine in its SimpleX door's chat", |w| said(w, &door).len() == 1).await;
    // its members unread at first: read again, and run once
    fake.with(|w| {
        w.fail_members = 2;
        w.append("juniper--k3x9", "tasks", "npub1paul", home("check the shelf"));
    });
    fake.until(WAIT * 2, "the routine whose door was read again", |w| said(w, &door).len() == 2).await;
    // the chat read before it failing each time: passed over, its door found
    fake.with(|w| {
        w.fail_members_of.insert(retained.clone(), 1000);
        w.append("juniper--k3x9", "tasks", "npub1paul", home("take out the bins"));
    });
    fake.until(WAIT, "the routine past a chat whose members fail", |w| said(w, &door).len() == 3).await;
    fake.with(|w| w.fail_members_of.clear());
    // maple's only connector is a Telegram door: its own chat
    fake.with(|w| w.append("maple--k3x9", "tasks", "npub1paul", home("water the plants")));
    fake.until(WAIT, "maple's routine in its own chat", |w| said(w, &maples).len() == 1).await;
    bridge.stop().await;
    // a restart: the fires read again run nothing twice, and its door is found again
    let bridge = support::start(config(), support::script());
    following(&fake, 4).await;
    fake.with(|w| w.append("juniper--k3x9", "tasks", "npub1paul", home("feed the cat")));
    fake.until(WAIT, "the routine in its door's chat after a restart", |w| said(w, &door).len() == 4).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    bridge.stop().await;
    fake.with(|w| {
        assert_eq!(said(w, &door), ["echo: [your routine] call mom", "echo: [your routine] check the shelf", "echo: [your routine] take out the bins", "echo: [your routine] feed the cat"], "each once");
        for chat in [&own, &telegram, &shut, &maple_tg, &retained] {
            assert!(said(w, chat).is_empty(), "nothing in {chat}");
        }
        assert_eq!(said(w, &maples), ["echo: [your routine] water the plants"]);
    });
}

/// Goal (FIN-463, FIN-488; Paul's order of 2026-11-10): a move's
/// routine reaches the agent only once its stage's SimpleX files are set
/// aside, so the import it starts cannot end the stage first. Here the
/// agent says `done` the instant its turn is claimed (the fake refuses the
/// stage's reads from then on), and the platform answers each read late:
/// the files are kept whole all the same, and the routine still runs.
#[tokio::test]
async fn a_moves_routine_waits_for_its_simplex_to_be_set_aside() {
    use fragment_bridge::simplex::{run, stage};
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let own = fake.chat_named("juniper-chat--h6j7", &["juniper"]);
    let dir = support::dir("move-routine-simplex");
    // the stage, as the mover writes it (Python's zipfile: deflated, zip64)
    let src = dir.join("stage-src");
    std::fs::create_dir_all(&src).expect("a folder");
    let mut chat = b"SQLite format 3\0".to_vec();
    let mut x: u64 = 0x5eed;
    chat.extend((0..6_000_000).map(|_| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x as u8
    }));
    let agent_db = [b"SQLite format 3\0".as_slice(), &[7u8; 50_000]].concat();
    for (name, bytes) in [("chat", &chat[..]), ("agent", &agent_db[..]), ("owner", br#"{"contact":3}"#.as_slice()), ("notes", b"# notes".as_slice())] {
        std::fs::write(src.join(name), bytes).expect("written");
    }
    let zip = dir.join("stage.zip");
    let script = "import sys, zipfile\nwith zipfile.ZipFile(sys.argv[1], 'w', zipfile.ZIP_DEFLATED) as z:\n    for a in sys.argv[2:]:\n        s, n = a.split('=', 1)\n        with open(s, 'rb') as f, z.open(n, 'w', force_zip64=True) as w:\n            w.write(f.read())\n";
    let entries = [("notes", "workspace/notes.md"), ("chat", stage::CHAT), ("agent", stage::AGENT), ("owner", stage::OWNER)].map(|(f, n)| format!("{}={n}", src.join(f).display()));
    assert!(std::process::Command::new("python3").arg("-I").arg("-c").arg(script).arg(&zip).args(&entries).status().expect("python3 runs").success());
    let zip = bytes::Bytes::from(std::fs::read(&zip).expect("its zip"));
    fake.with(|w| {
        w.stages.insert("old1.p1.1".into(), ("juniper--k3x9".into(), zip));
        w.stage_read_ms = 150;
        w.done_on_claim = Some("old1.p1.1".into());
    });
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    cfg.simplex = Some(run::Config { bin: dir.join("no-core"), dir: dir.join("simplex"), smp: None, xftp: None });
    let bridge = support::start(cfg, support::script());
    following(&fake, 2).await;
    let words = "Bring yourself over from finite.computer: use the import-agent-home skill, layout finite-computer, stage old1.p1.1.";
    fake.with(|w| w.append("juniper--k3x9", "tasks", "npub1juniper", json!({ "kind": "routine", "text": words })));
    fake.until(WAIT * 2, "the routine run", |w| !replies(w, &own).is_empty()).await;
    bridge.stop().await;
    assert!(fake.with(|w| !w.stages.contains_key("old1.p1.1")), "the agent said done as its turn was claimed");
    let at = dir.join("simplex").join("juniper--k3x9");
    assert_eq!(stage::ready(&at), Some(stage::Staged { stage: "old1.p1.1".into(), owner: 3 }), "set aside before the routine reached it");
    assert_eq!(std::fs::read(at.join("staged/sx_chat.db")).expect("kept"), chat, "whole");
    assert_eq!(std::fs::read(at.join("staged/sx_agent.db")).expect("kept"), agent_db);
}

/// Goal (FIN-702): a move's routine runs in the chat it names, whatever
/// its agent's home, so `/move` opens the chat its import is in: the cell
/// names the chat its person's Yes named. Juniper's home is its SimpleX
/// chat, and it has its own chat too. One naming no chat (a move whose Yes
/// named none) runs at home, as any routine does.
#[tokio::test]
async fn a_moves_routine_runs_in_the_chat_it_names_whatever_its_home() {
    use fragment_bridge::simplex::{link, run};
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let own = fake.chat_named("juniper-chat--h6j7", &["juniper"]);
    let sx = fake.chat_named("juniper-simplex--w9x2", &["juniper"]);
    let dir = support::dir("move-routine-named-chat");
    let saved = run::Saved {
        identity: "npub1juniper".into(),
        generation: 1,
        link: link::Link { phase: link::Phase::Linked { contact: 3, name: "paul".into() }, ..Default::default() },
        used: Default::default(),
        abandoned: Default::default(),
        receiving: Default::default(),
        sending: Default::default(),
        chat: Some(sx.clone()),
        moved: None,
        carried: vec![],
    };
    run::store(&dir.join("simplex").join("juniper--k3x9"), &saved).expect("its link's file");
    fake.with(|w| w.fragments.get_mut("juniper--k3x9").expect("its fragment").files.insert("agent.json".into(), bytes::Bytes::from(r#"{"tier":"cheap","home":"simplex"}"#)));
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    cfg.simplex = Some(run::Config { bin: dir.join("no-core"), dir: dir.join("simplex"), smp: None, xftp: None });
    let bridge = support::start(cfg, support::script());
    following(&fake, 3).await;
    let said = |w: &World, chat: &str| replies(w, chat).iter().filter_map(|r| r["text"].as_str().map(str::to_string)).collect::<Vec<_>>();
    let words = |stage: &str| format!("Bring yourself over from finite.computer: use the import-agent-home skill, layout finite-computer, stage {stage}.");
    let (into_own, into_sx, at_home) = (words("old1.p1.1"), words("old2.p1.1"), words("old3.p1.1"));
    fake.with(|w| w.append("juniper--k3x9", "tasks", "npub1juniper", json!({ "kind": "routine", "text": into_own, "chat": own })));
    fake.until(WAIT, "the move naming its own chat run there", |w| said(w, &own).len() == 1).await;
    fake.with(|w| w.append("juniper--k3x9", "tasks", "npub1juniper", json!({ "kind": "routine", "text": into_sx, "chat": sx })));
    fake.until(WAIT, "the move naming its SimpleX chat run there", |w| said(w, &sx).len() == 1).await;
    fake.with(|w| w.append("juniper--k3x9", "tasks", "npub1juniper", json!({ "kind": "routine", "text": at_home })));
    fake.until(WAIT, "the move naming none run at home", |w| said(w, &sx).len() == 2).await;
    bridge.stop().await;
    fake.with(|w| {
        assert_eq!(said(w, &own), [format!("echo: [your routine] {into_own}")], "only the move that named its own chat");
        assert_eq!(said(w, &sx), [format!("echo: [your routine] {into_sx}"), format!("echo: [your routine] {at_home}")], "the one naming it, then the one naming none, at home");
    });
}

/// Goal (Alex's review of #620): a routine whose home is its SimpleX chat,
/// named by its link and not made yet (its making refused for now, or a
/// restart between its naming and its making), waits for it: it is neither
/// dropped nor run elsewhere, a restart between, and runs there once it is
/// made, once. One that has waited its most (`limits::HOME_CHAT_WAIT_MS`
/// after it fired: here, a computer off meanwhile) runs in its own chat.
#[tokio::test]
async fn a_routine_waits_for_its_simplex_chat() {
    use fragment_bridge::simplex::{link, run};
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let own = fake.chat_named("juniper-chat--h6j7", &["juniper"]);
    let simplex = "juniper-simplex--w9x2".to_string();
    let dir = support::dir("routine-waits");
    // its link, bound, naming its SimpleX chat (no core runs here), whose making the platform refuses for now
    let l = link::Link { phase: link::Phase::Linked { contact: 3, name: "paul".into() }, ..Default::default() };
    let saved = run::Saved { identity: "npub1juniper".into(), generation: 1, link: l, used: Default::default(), abandoned: Default::default(), receiving: Default::default(), sending: Default::default(), chat: Some(simplex.clone()), moved: None, carried: vec![] };
    run::store(&dir.join("simplex").join("juniper--k3x9"), &saved).expect("its link's file");
    fake.with(|w| {
        w.refuse_makes = true;
        w.fragments.get_mut("juniper--k3x9").expect("its fragment").files.insert("agent.json".into(), bytes::Bytes::from(r#"{"tier":"cheap","home":"simplex"}"#));
    });
    let config = || {
        let mut cfg = support::config(&fake.url(), &dir, support::settings());
        cfg.simplex = Some(run::Config { bin: dir.join("no-core"), dir: dir.join("simplex"), smp: None, xftp: None });
        cfg
    };
    let home = |text: &str| json!({ "kind": "routine", "text": text });
    let said = |w: &World, chat: &str| replies(w, chat).iter().filter_map(|r| r["text"].as_str().map(str::to_string)).collect::<Vec<_>>();
    // a first life, so what fires next is read from its cursor
    let bridge = support::start(config(), support::script());
    following(&fake, 2).await;
    bridge.stop().await;
    // fired 11 minutes ago, the computer off and its chat not made since: its own chat
    fake.with(|w| {
        w.append("juniper--k3x9", "tasks", "npub1paul", home("water the plants"));
        let fired = i64::try_from(fragment_bridge::log::now_ms()).expect("ms") - 11 * 60 * 1000;
        w.fragments.get_mut("juniper--k3x9").expect("its fragment").channels.get_mut("tasks").expect("its tasks").records.last_mut().expect("the routine")["at"] = json!(fired);
    });
    let bridge = support::start(config(), support::script());
    following(&fake, 2).await;
    fake.until(WAIT, "the routine that waited its most, in its own chat", |w| said(w, &own).len() == 1).await;
    // fired now, its chat's making refused: it waits, run nowhere
    fake.with(|w| w.append("juniper--k3x9", "tasks", "npub1paul", home("call mom")));
    tokio::time::sleep(Duration::from_millis(2500)).await;
    bridge.stop().await;
    // a restart, its making still refused: it still waits (its home read again, its routine run nowhere)
    let home_reads = |w: &World| w.requests.iter().filter(|r| r.0 == "GET /api/f/juniper--k3x9/file" && r.1.contains("agent.json")).count();
    let asked = fake.with(|w| home_reads(w));
    let bridge = support::start(config(), support::script());
    fake.until(WAIT, "its home read again after the restart", |w| home_reads(w) > asked).await;
    tokio::time::sleep(Duration::from_millis(1000)).await;
    bridge.stop().await;
    fake.with(|w| {
        assert_eq!(said(w, &own), ["echo: [your routine] water the plants"], "nothing else in its own chat");
        assert!(w.made.is_empty() && !w.fragments.contains_key(&simplex), "its SimpleX chat not made");
        w.refuse_makes = false;
    });
    // its chat made by its name (its poster's `ensure_chat`; no core runs here to start one): the routine runs there
    let bridge = support::start(config(), support::script());
    let api = fragment_bridge::api::Api::new(&fake.url()).expect("an address");
    let juniper = fragment_bridge::runtime::Agent { fragment: "juniper--k3x9".into(), identity: "npub1juniper".into(), name: "juniper".into(), owner: "npub1paul".into(), credentials: vec![], key: None, runtime: None, claude: Default::default() };
    run::ensure_chat(&api, &juniper, &simplex).await.expect("made");
    fake.until(WAIT, "the routine in its SimpleX chat", |w| said(w, &simplex).len() == 1).await;
    bridge.stop().await;
    // a restart: the fires read again, nothing runs twice
    let bridge = support::start(config(), support::script());
    following(&fake, 3).await;
    tokio::time::sleep(Duration::from_millis(1000)).await;
    bridge.stop().await;
    fake.with(|w| {
        assert_eq!(said(w, &own), ["echo: [your routine] water the plants"]);
        assert_eq!(said(w, &simplex), ["echo: [your routine] call mom"], "once, there");
        assert_eq!(w.made, std::slice::from_ref(&simplex), "made once");
    });
}
/// Goal (Paul, 2026-10-26: "SimpleX is a chat of its own"; Alex's review
/// of #620): an agent's SimpleX chat is made by the name its link chose,
/// once, for its owner: theirs, titled SimpleX, the agent its maker and an
/// editor (told so on its `tasks`). Made again by that name after a
/// restart, its owner's and its own lists stale (they show none of it), it
/// is found made, never a second; a name that is a chat someone else owns,
/// or one the agent is not in, is taken; a platform that does not answer
/// is tried again.
#[tokio::test]
async fn its_simplex_chat_is_made_once_by_its_name() {
    use fragment_bridge::simplex::run::{ensure_chat, ChatNot};
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let theirs = fake.chat_named("juniper-simplex--r7t5", &["juniper"]);
    fake.with(|w| w.fragments.get_mut(&theirs).expect("a chat").members.retain(|m| m.principal != "npub1paul"));
    fake.add_member(&theirs, "npub1skyler", "owner");
    let left = fake.chat_named("juniper-simplex--s5t6", &[]);
    let api = fragment_bridge::api::Api::new(&fake.url()).expect("an address");
    let juniper = fragment_bridge::runtime::Agent { fragment: "juniper--k3x9".into(), identity: "npub1juniper".into(), name: "juniper".into(), owner: "npub1paul".into(), credentials: vec![], key: None, runtime: None, claude: Default::default() };
    let chat = "juniper-simplex--w9x2";
    ensure_chat(&api, &juniper, chat).await.expect("made");
    fake.with(|w| {
        let f = &w.fragments[chat];
        assert_eq!((f.kind.as_str(), f.title.as_str()), ("chat", "SimpleX"));
        assert!(f.members.iter().any(|m| m.principal == "npub1paul" && m.role == "owner") && f.members.iter().any(|m| m.principal == "npub1juniper" && m.role == "editor"));
        assert_eq!(w.bodies("juniper--k3x9", "tasks", "joined").last().map(|b| b["fragment"].clone()), Some(json!(chat)), "told as a join");
    });
    // a restart before the lists catch up: they show none of it, and the same name is found made
    fake.with(|w| w.fail_lists = 10);
    ensure_chat(&api, &juniper, chat).await.expect("found made");
    fake.with(|w| {
        assert_eq!(w.made, [chat.to_string()], "made once");
        w.fail_lists = 0;
    });
    // someone else's, and one it is not in: taken
    assert!(matches!(ensure_chat(&api, &juniper, &theirs).await, Err(ChatNot::Taken)), "someone else's");
    assert!(matches!(ensure_chat(&api, &juniper, &left).await, Err(ChatNot::Taken)), "one it is not in");
    // the platform down: tried again
    fake.with(|w| w.down = true);
    assert!(matches!(ensure_chat(&api, &juniper, "juniper-simplex--x3y4").await, Err(ChatNot::Made(_))));
    fake.with(|w| w.down = false);
    fake.with(|w| assert_eq!(w.made, [chat.to_string()], "nothing else made"));
}

/// Goal (the XFTP relay): the SimpleX cores' proxy sends a connection to a
/// host the platform's relay carries through the relay, its bytes untouched
/// both ways, and anything else straight out of the computer; a host the
/// platform then refuses is SOCKS's "not allowed", and carries nothing.
/// Method: the core's own handshake (a user name and password, CONNECT to
/// a name) against the proxy in process, the fake platform's relay piping
/// to an echo server standing for a file server.
#[tokio::test]
async fn the_cores_proxy_relays_what_the_platform_carries() {
    use fragment_bridge::api::{Api, RelayOffer};
    use fragment_bridge::simplex::socks;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let echo = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("an echo server");
    let echo_at = echo.local_addr().expect("its address");
    tokio::spawn(async move {
        // bounded by the test
        loop {
            let Ok((mut s, _)) = echo.accept().await else { return };
            tokio::spawn(async move {
                let (mut r, mut w) = s.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    fake.with(|w| {
        w.relay_to.insert("xftp3.simplex.im".into(), echo_at);
    });
    let offer = RelayOffer { hosts: vec!["xftp3.simplex.im".into(), "xftp4.simplex.im".into()], port: 443 };
    let (_offer_tx, offer_rx) = tokio::sync::watch::channel(Some(offer));
    let (stop_tx, stop) = tokio::sync::watch::channel(false);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("the proxy's port");
    let proxy = listener.local_addr().expect("its address");
    tokio::spawn(socks::serve(listener, Api::new(&fake.url()).expect("the fake's address"), offer_rx, stop));
    // the core's handshake to `host`:`port`, then its reply code
    async fn to(proxy: std::net::SocketAddr, host: &str, port: u16) -> (tokio::net::TcpStream, u8) {
        let mut c = tokio::net::TcpStream::connect(proxy).await.expect("the proxy answers");
        let mut b = vec![5, 2, 0, 2, 1, 3, b'u', b's', b'r', 2, b'p', b'w', 5, 1, 0, 3, host.len() as u8];
        b.extend(host.as_bytes());
        b.extend(port.to_be_bytes());
        c.write_all(&b).await.expect("its handshake");
        let mut said = [0u8; 2 + 2 + 10];
        c.read_exact(&mut said).await.expect("its replies");
        assert_eq!(said[..5], [5, 2, 1, 0, 5], "the user name method, taken, then a reply");
        (c, said[5])
    }
    async fn echoed(c: &mut tokio::net::TcpStream, said: &[u8]) -> Vec<u8> {
        c.write_all(said).await.expect("sent");
        let mut back = vec![0u8; said.len()];
        c.read_exact(&mut back).await.expect("echoed");
        back
    }
    // relayed: carried both ways, untouched (bytes no TLS would let through a proxy that read them)
    let (mut c, code) = to(proxy, "XFTP3.simplex.im", 443).await;
    assert_eq!(code, socks::reply::SUCCEEDED);
    let said: Vec<u8> = (0..=255u8).cycle().take(40_000).collect();
    assert_eq!(echoed(&mut c, &said).await, said);
    drop(c);
    fake.until(WAIT, "the relay to close", |w| w.relayed.len() == 1).await;
    fake.with(|w| assert_eq!(w.relayed, ["xftp3.simplex.im 40000 40000"], "the host the list names, every byte each way"));
    // straight out: an address (the echo server itself), never the relay
    let mut c = tokio::net::TcpStream::connect(proxy).await.expect("the proxy answers");
    let mut b = vec![5, 1, 0, 5, 1, 0, 1, 127, 0, 0, 1];
    b.extend(echo_at.port().to_be_bytes());
    c.write_all(&b).await.expect("a plain handshake");
    let mut said = [0u8; 2 + 10];
    c.read_exact(&mut said).await.expect("its replies");
    assert_eq!(said[..4], [5, 0, 5, socks::reply::SUCCEEDED]);
    assert_eq!(echoed(&mut c, b"straight out").await, b"straight out");
    drop(c);
    // offered by the view, refused by the platform: not allowed, nothing carried
    let (mut c, code) = to(proxy, "xftp4.simplex.im", 443).await;
    assert_eq!(code, socks::reply::NOT_ALLOWED);
    let mut rest = vec![];
    let _ = c.read_to_end(&mut rest).await;
    assert!(rest.is_empty(), "nothing carried after a refusal");
    tokio::time::sleep(Duration::from_millis(100)).await;
    fake.with(|w| assert_eq!(w.relayed.len(), 1, "neither went through the relay"));
    let _ = stop_tx.send(true);
}

/// Goal (Alex's review of #611): a stalled peer on either side never holds
/// a relayed session. A core that stops reading still sends its own bytes
/// up, and its session ends by itself once what waits for it passes its
/// bound, closing the relay; a server that stops reading leaves the session
/// to end at `stop` at once. Method: the proxy in process, the fake
/// platform's relay piping to a server that floods, then to one that never
/// reads.
#[tokio::test]
async fn a_stalled_peer_never_holds_the_relay() {
    use fragment_bridge::api::{Api, RelayOffer};
    use fragment_bridge::simplex::socks;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    // a server that floods what it sends, and says what it heard
    let flood = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a flood");
    let flood_at = flood.local_addr().expect("its address");
    let (heard_tx, mut heard) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
    tokio::spawn(async move {
        let Ok((s, _)) = flood.accept().await else { return };
        let (mut r, mut w) = s.into_split();
        tokio::spawn(async move {
            let mut buf = vec![0u8; 4096];
            // bounded by its peer's end
            while let Ok(n) = r.read(&mut buf).await {
                if n == 0 || heard_tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        let chunk = vec![7u8; 64 * 1024];
        for _ in 0..512 {
            if w.write_all(&chunk).await.is_err() {
                break;
            }
        }
    });
    // a server that takes the connection and never reads it
    let deaf = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a deaf one");
    let deaf_at = deaf.local_addr().expect("its address");
    tokio::spawn(async move {
        let mut held = vec![];
        // bounded by the test
        while let Ok((s, _)) = deaf.accept().await {
            held.push(s);
        }
    });
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    fake.with(|w| {
        w.relay_to.insert("xftp1.simplex.im".into(), flood_at);
        w.relay_to.insert("xftp2.simplex.im".into(), deaf_at);
    });
    let offer = RelayOffer { hosts: vec!["xftp1.simplex.im".into(), "xftp2.simplex.im".into()], port: 443 };
    let (_offer_tx, offer_rx) = tokio::sync::watch::channel(Some(offer));
    let (stop_tx, stop) = tokio::sync::watch::channel(false);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("the proxy's port");
    let proxy = listener.local_addr().expect("its address");
    tokio::spawn(socks::serve(listener, Api::new(&fake.url()).expect("the fake's address"), offer_rx, stop));
    async fn to(proxy: std::net::SocketAddr, host: &str) -> tokio::net::TcpStream {
        let mut c = tokio::net::TcpStream::connect(proxy).await.expect("the proxy answers");
        let mut b = vec![5, 1, 0, 5, 1, 0, 3, host.len() as u8];
        b.extend(host.as_bytes());
        b.extend(443u16.to_be_bytes());
        c.write_all(&b).await.expect("its handshake");
        let mut said = [0u8; 2 + 10];
        c.read_exact(&mut said).await.expect("its replies");
        assert_eq!(said[..4], [5, 0, 5, socks::reply::SUCCEEDED]);
        c
    }

    // a core that never reads: its own bytes still go up, and its session ends by itself
    let mut core = to(proxy, "xftp1.simplex.im").await;
    core.write_all(b"upstream marker").await.expect("sent up");
    let mut got = vec![];
    let up = tokio::time::timeout(Duration::from_secs(5), async {
        // bounded by the timeout
        while !got.ends_with(b"upstream marker") {
            match heard.recv().await {
                Some(b) => got.extend(b),
                None => break,
            }
        }
    })
    .await;
    assert!(up.is_ok() && got.ends_with(b"upstream marker"), "its bytes up arrive while what comes down waits for it: {got:?}");
    fake.until(10_000, "the stalled core's relay to close by itself", |w| w.relayed.iter().any(|r| r.starts_with("xftp1.simplex.im "))).await;

    // a server that never reads: the core's writes back up, and `stop` ends the session at once
    let deafened = to(proxy, "xftp2.simplex.im").await;
    let (mut r, mut w) = deafened.into_split();
    tokio::spawn(async move {
        let chunk = vec![1u8; 64 * 1024];
        // bounded by its session's end
        while w.write_all(&chunk).await.is_ok() {}
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    let t0 = Instant::now();
    let _ = stop_tx.send(true);
    let mut buf = [0u8; 16];
    let ended = tokio::time::timeout(Duration::from_secs(3), r.read(&mut buf)).await;
    assert!(matches!(ended, Ok(Ok(0)) | Ok(Err(_))), "its session ended at `stop`: {ended:?}");
    assert!(t0.elapsed() < Duration::from_secs(3), "at once, not at a write's stall: {:?}", t0.elapsed());
}

/// Goal: a bridge whose image names a SimpleX core says so at its reads
/// of its computer (`?simplex=1`), so its owner's Settings offer SimpleX;
/// one whose image names none (production's before SimpleX, the stub)
/// never does, and Settings offer nothing.
#[tokio::test]
async fn its_reads_say_whether_its_image_does_simplex() {
    for simplex in [false, true] {
        let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
        fake.chat("talk", &["juniper"]);
        let dir = support::dir(if simplex { "simplex-said" } else { "simplex-unsaid" });
        let mut cfg = support::config(&fake.url(), &dir, support::settings());
        // nothing linked: no core is run, so none need be there
        cfg.simplex = simplex.then(|| fragment_bridge::simplex::run::Config { bin: dir.join("no-core"), dir: dir.join("simplex"), smp: None, xftp: None });
        let bridge = support::start(cfg, support::script());
        following(&fake, 2).await;
        fake.with(|w| assert_eq!((w.simplex_said > 0, w.simplex_unsaid > 0), (simplex, !simplex), "simplex {simplex}"));
        bridge.stop().await;
    }
}

/// Goal: SIGTERM means stop now: the real binary exits within 5 s of it,
/// even mid-turn, with its keepalive and sockets closed.
#[tokio::test]
async fn sigterm_exits_within_five_seconds() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("sigterm");
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_fragment-bridge"))
        .arg("run")
        .env("FRAGMENT_API", fake.url())
        .env("BRIDGE_RUNTIME", "script")
        .env("BRIDGE_SCRIPT_PACE_MS", "200")
        .env("BRIDGE_STATE_DIR", dir.join("bridge"))
        .env("BRIDGE_MEDIA_DIR", dir.join("media"))
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("the bridge binary runs");
    following(&fake, 2).await;
    fake.say(&chat, &person("paul"), json!({ "text": "slow" }));
    fake.until(WAIT, "a turn running", |w| w.keepalive_open == 1).await;
    let t = Instant::now();
    let killed = std::process::Command::new("kill").arg("-TERM").arg(child.id().to_string()).status().expect("kill runs");
    assert!(killed.success());
    // bounded: 5 s of polls
    let status = loop {
        if let Some(s) = child.try_wait().expect("waits") {
            break s;
        }
        assert!(t.elapsed() < Duration::from_secs(5), "still running {:?} after SIGTERM", t.elapsed());
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    let took = t.elapsed();
    assert!(status.success(), "a clean exit: {status:?}");
    assert!(took < Duration::from_secs(5), "exited in {took:?}");
    eprintln!("sigterm: exited in {} ms", took.as_millis());
    fake.until(WAIT, "its sockets closed", |w| w.live_sockets() == 0 && w.keepalive_open == 0).await;
}

/// Goal (#557): a keepalive whose platform side a deploy cut, with no
/// close reaching the bridge, is opened again while its turn still runs:
/// silent twice its ping, it is dropped and opened afresh, so the platform
/// holds the computer awake for that turn again. One that answers its
/// pings is never dropped, however many pings long its turn runs.
#[tokio::test]
async fn a_keepalive_a_deploy_cut_is_opened_again() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("keepalive-cut");
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    cfg.keepalive_ping = Duration::from_millis(250);
    // `slow` is twenty drafts: four seconds, sixteen pings
    let bridge = support::start(cfg, support::script_paced(Duration::from_millis(200)));
    following(&fake, 2).await;
    fake.say(&chat, &person("paul"), json!({ "text": "slow, its pings answered" }));
    fake.until(WAIT, "held, then let go at its end, once", |w| w.keepalive_log == [true, false]).await;
    let said = fake.say(&chat, &person("paul"), json!({ "text": "slow, then cut" }));
    fake.until(WAIT, "its turn running", |w| w.keepalive_open == 1 && w.keepalive_log.len() == 3).await;
    fake.cut_keepalives();
    fake.until(WAIT, "opened again as it runs", |w| w.keepalive_open == 1 && keepalive_opens(w) == 3).await;
    let turn = turn_of("juniper", &chat, seq(&said));
    fake.with(|w| assert!(ends_of(w, &chat, &turn).is_empty(), "still running as it was opened again"));
    fake.until(WAIT, "let go at its end", |w| !ends_of(w, &chat, &turn).is_empty() && w.keepalive_open == 0).await;
    fake.with(|w| assert_eq!(w.keepalive_log, [true, false, true, false, true, false]));
    bridge.stop().await;
}

/// Invalid: a corrupt state file is refused, not repaired, and not run on.
#[tokio::test]
async fn a_corrupt_state_is_refused() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let dir = support::dir("corrupt");
    std::fs::create_dir_all(dir.join("bridge")).unwrap();
    std::fs::write(dir.join("bridge/state.json"), b"{\"version\": 1, \"nonsense\": true").unwrap();
    let (_stop, rx) = tokio::sync::watch::channel(false);
    let r = fragment_bridge::driver::run(support::config(&fake.url(), &dir, support::settings()), support::script().into(), rx).await;
    assert!(matches!(r, Err(fragment_bridge::driver::BridgeError::Corrupt(_))), "{r:?}");
    assert!(dir.join("bridge/state.json").exists(), "left as it was, for a person to read");
}

/// Goal: the restore gate holds the bridge (and its reading of `/data`)
/// until the platform's marker appears.
#[tokio::test]
async fn the_restore_gate_holds() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let _chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("gate");
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    cfg.restore_pending = true;
    let bridge = support::start(cfg, support::script());
    tokio::time::sleep(Duration::from_millis(400)).await;
    fake.with(|w| assert!(w.calls.is_empty(), "nothing asked before the restore: {:?}", w.calls));
    std::fs::write(dir.join("restored"), b"").unwrap();
    following(&fake, 2).await;
    bridge.stop().await;
}

// ---- crashes and rollbacks (docs/computers.md, Durability, P1). Counted in runs (support::Runs: each turn the runtime was given),
// never in records: a second run's posts are replays of the first's, or
// 409s. A negative is proved by a later positive, never by a sleep: turns
// of a chat run in order, and a new life reads the old records before the
// new, so once one more message's turn has ended, every older turn has been
// run again or fenced. ----

fn starts_of(w: &World, chat: &str, turn: &str) -> Vec<Value> {
    w.bodies(chat, "work", "turn.start").into_iter().filter(|s| s["turn"] == turn).collect()
}

fn ends_of(w: &World, chat: &str, turn: &str) -> Vec<Value> {
    w.bodies(chat, "work", "turn.end").into_iter().filter(|e| e["turn"] == turn).collect()
}

fn work_posts(w: &World, chat: &str) -> usize {
    let route = format!("POST /api/f/{chat}/channels/work");
    w.calls.iter().filter(|c| **c == route).count()
}

/// How many times the keepalive was opened: once more is the proof that the
/// bridge has a new turn in hand.
fn keepalive_opens(w: &World) -> usize {
    w.keepalive_log.iter().filter(|open| **open).count()
}

/// paul says `text` in `chat`; its turn, once that has ended.
async fn said_and_ended(fake: &Fake, chat: &str, text: &str) -> String {
    let said = fake.say(chat, &person("paul"), json!({ "text": text }));
    let turn = turn_of("juniper", chat, seq(&said));
    fake.until(WAIT, &format!("{text:?}'s end"), |w| !ends_of(w, chat, &turn).is_empty()).await;
    turn
}

/// Two turns, a save after the first, a crash after the second; then the
/// save put back (or the state removed), a new life, and a third message.
/// Its runtime forgot the chat (another life ran turn two, and turn one
/// too when the state is gone): the third turn is told the chat, both
/// sides, oldest first, with turn two's tool, from the records alone.
async fn rollback_case(name: &str, lose_it_all: bool) {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir(name);
    let cfg = support::config(&fake.url(), &dir, support::settings());
    let runs = support::Runs::default();

    let bridge = support::start_killable(cfg.clone(), support::counting(support::script_remembering(&dir, PACE), &runs));
    following(&fake, 2).await;
    let t1 = said_and_ended(&fake, &chat, "one").await;
    // the save: /data as it is after turn one (its end was written to the
    // state before it was posted)
    let saved = support::save_state(&dir);
    let t2 = said_and_ended(&fake, &chat, "two, with a tool").await;
    bridge.kill().await;
    fake.until(WAIT, "its sockets closed", |w| w.live_sockets() == 0).await;

    // the crash's wake: /data goes back to the save, or is gone
    if lose_it_all {
        support::lose_state(&dir);
    } else {
        support::restore_state(&dir, &saved);
    }
    let bridge = support::start_killable(cfg, support::counting(support::script_remembering(&dir, PACE), &runs));
    let t3 = said_and_ended(&fake, &chat, "three").await;
    assert_eq!(runs.all(), vec![t1.clone(), t2.clone(), t3.clone()], "each turn ran once");
    fake.with(|w| {
        for t in [&t1, &t2, &t3] {
            let ends = ends_of(w, &chat, t);
            assert_eq!(ends.len(), 1, "{t}: one end");
            assert_eq!(ends[0]["outcome"], "idle", "{t}: its own life's end stands");
        }
        assert_eq!(replies(w, &chat).iter().filter(|r| r.get("interim").is_none()).count(), 3, "one answer each");
        let told = replies(w, &chat).into_iter().find(|r| r["turn"] == t3.as_str()).and_then(|r| r["text"].as_str().map(str::to_string)).unwrap_or_default();
        let note = told.strip_prefix("echo: [paul] three\n\n(told: ").and_then(|n| n.strip_suffix(')')).unwrap_or_else(|| panic!("{name}: three is told the chat: {told:?}"));
        assert!(note.starts_with("Your memory of this chat is behind"), "{name}: {note}");
        let chat_said = "\nYour owner: one\nYou: echo: [paul] one\nYour owner: two, with a tool\nYour tools: search two, with a tool (ok)\nYou: Let me look.\nYou: echo: [paul] two, with a tool";
        assert!(note.ends_with(chat_said), "{name}: turn one's question and reply, then turn two's, its tool before its words: {note}");
    });
    bridge.stop().await;
}

/// Goal : a turn that ran is never run again after a rollback: the
/// next life wakes with a save from before it.
#[tokio::test]
async fn a_rollback_runs_nothing_twice() {
    rollback_case("rollback", false).await;
}

/// Goal : a turn that ran is never run again after `/data` is lost:
/// the next life reads every chat from the start.
#[tokio::test]
async fn a_lost_state_runs_nothing_twice() {
    rollback_case("lost-state", true).await;
}

/// The reply a turn was answered with (its first), or none.
fn reply_text(w: &World, chat: &str, turn: &str) -> String {
    replies(w, chat).into_iter().find(|r| r["turn"] == turn).and_then(|r| r["text"].as_str().map(str::to_string)).unwrap_or_default()
}

/// Whether `told` is `asked`'s echo told the chat, ending with `chat_said`.
fn told_the_chat(told: &str, asked: &str, chat_said: &str) -> bool {
    told.starts_with(&format!("echo: [paul] {asked}\n\n(told: Your memory of this chat is behind")) && told.ends_with(&format!("{chat_said})"))
}

/// Goal (FIN-543): a runtime's memory lost alone, the bridge's state kept
/// (a Hermes profile gone, and its `state.db` with it), is noticed: the
/// marker went with it (crate::seen), so the agent's next turn in a chat
/// it took turns in is told the chat, and the turn after is told nothing.
/// A chat it never took a turn in is told nothing; a memory lost after a
/// `/new` it ran has nothing since to be told; nothing runs twice. Before
/// the marker, only a bridge state gone back beside the memory noticed
/// (its claims answered 409), and this turn was told nothing.
#[tokio::test]
async fn a_memory_lost_alone_is_told_the_chat() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let quiet = fake.chat("quiet", &["juniper"]);
    let dir = support::dir("memory-lost");
    let cfg = support::config(&fake.url(), &dir, support::settings());
    // its menu its own (`/new`), so no counting wrapper: each turn's
    // records say it ran once
    let start = |cfg: &fragment_bridge::driver::Config| support::start_killable(cfg.clone(), support::script_remembering(&dir, PACE));
    let lose = |bridge: support::Running| async {
        bridge.kill().await;
        fake.until(WAIT, "its sockets closed", |w| w.live_sockets() == 0).await;
        support::lose_memory(&dir);
    };

    let bridge = start(&cfg);
    following(&fake, 3).await;
    let t1 = said_and_ended(&fake, &chat, "one").await;
    let t2 = said_and_ended(&fake, &chat, "two").await;
    lose(bridge).await;
    let bridge = start(&cfg);
    following(&fake, 3).await;
    let t3 = said_and_ended(&fake, &chat, "three").await;
    let t4 = said_and_ended(&fake, &chat, "four").await;
    let q = said_and_ended(&fake, &quiet, "first here").await;
    // a `/new` it ran, then its memory lost again: nothing since to tell
    let new = fake.say(&chat, &person("paul"), json!({ "kind": "command", "command": "new" }));
    let new = turn_of("juniper", &chat, seq(&new));
    fake.until(WAIT, "the /new's end", |w| !ends_of(w, &chat, &new).is_empty()).await;
    lose(bridge).await;
    let bridge = start(&cfg);
    following(&fake, 3).await;
    let t5 = said_and_ended(&fake, &chat, "five").await;
    fake.with(|w| {
        for (c, t) in [(&chat, &t1), (&chat, &t2), (&chat, &t3), (&chat, &t4), (&quiet, &q), (&chat, &new), (&chat, &t5)] {
            let starts = w.bodies(c, "work", "turn.start").into_iter().filter(|s| s["turn"] == t.as_str()).count();
            assert_eq!((starts, ends_of(w, c, t).len()), (1, 1), "{t}: ran once");
        }
        let told = reply_text(w, &chat, &t3);
        assert!(told_the_chat(&told, "three", "\nYour owner: one\nYou: echo: [paul] one\nYour owner: two\nYou: echo: [paul] two"), "{told}");
        assert_eq!(reply_text(w, &chat, &t4), "echo: [paul] four", "told once");
        assert_eq!(reply_text(w, &quiet, &q), "echo: [paul] first here", "a chat it never took a turn in");
        assert_eq!(reply_text(w, &chat, &t5), "echo: [paul] five", "nothing since its /new");
    });
    bridge.stop().await;
}

/// What the scripted runtime's memory's marker names in `chat` (the
/// bridge's seen.rs), if anything.
fn marker(dir: &std::path::Path, chat: &str) -> Option<String> {
    std::fs::read_to_string(dir.join("memory/juniper--k3x9/fragment-seen").join(chat)).ok()
}

/// Goal (M17; Codex on #1358): a runtime behind whose recap did not read
/// (the chat answered too slowly) keeps its marker, so the turn after is
/// told the chat once the chat answers; one told moves it.
#[tokio::test]
async fn a_recap_that_did_not_read_is_told_at_the_next_turn() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("recap-unread");
    let cfg = support::config(&fake.url(), &dir, support::settings());
    let bridge = support::start_killable(cfg.clone(), support::script_remembering(&dir, PACE));
    following(&fake, 2).await;
    let one = said_and_ended(&fake, &chat, "one").await;
    assert_eq!(marker(&dir, &chat).as_deref(), Some(one.as_str()), "handed: the marker names it");
    bridge.kill().await;
    fake.until(WAIT, "its sockets closed", |w| w.live_sockets() == 0).await;
    support::lose_memory(&dir);
    let bridge = support::start_killable(cfg, support::script_remembering(&dir, PACE));
    following(&fake, 2).await;
    // the recap's pages answer past the note's time
    fake.with(|w| w.recap_page_delay_ms = fragment_bridge::limits::NOTE_READ_MS_MAX + 1_000);
    let two = said_and_ended(&fake, &chat, "two").await;
    assert_eq!(marker(&dir, &chat), None, "not told: its marker stays as it was");
    fake.with(|w| w.recap_page_delay_ms = 0);
    let three = said_and_ended(&fake, &chat, "three").await;
    fake.with(|w| {
        assert_eq!(reply_text(w, &chat, &two), "echo: [paul] two", "the recap did not read in time");
        let told = reply_text(w, &chat, &three);
        assert!(told_the_chat(&told, "three", "\nYour owner: one\nYou: echo: [paul] one\nYour owner: two\nYou: echo: [paul] two"), "{told}");
    });
    assert_eq!(marker(&dir, &chat).as_deref(), Some(three.as_str()), "told: the marker moves");
    bridge.stop().await;
}

/// Goal (M17; Alex's bot on #1358): a turn that was to tell a runtime
/// behind the chat, ended by its runtime without taking it, keeps the
/// marker, so the next turn it takes is told the chat; one ended untaken
/// while its memory was current moves it (the turn never reached it).
#[tokio::test]
async fn a_recap_its_runtime_never_took_is_told_again() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("recap-untaken");
    let cfg = support::config(&fake.url(), &dir, support::settings());
    let start = |cfg: &fragment_bridge::driver::Config| support::start_killable(cfg.clone(), support::refusing(support::script_remembering(&dir, PACE)));
    let bridge = start(&cfg);
    following(&fake, 2).await;
    let one = said_and_ended(&fake, &chat, "remember the codeword zebra").await;
    let refused = said_and_ended(&fake, &chat, "refuse this one").await;
    assert_eq!(marker(&dir, &chat).as_deref(), Some(refused.as_str()), "untaken, its memory current: it never reached it");
    bridge.kill().await;
    fake.until(WAIT, "its sockets closed", |w| w.live_sockets() == 0).await;
    support::lose_memory(&dir);
    let bridge = start(&cfg);
    following(&fake, 2).await;
    let untaken = said_and_ended(&fake, &chat, "refuse again").await;
    assert_eq!(marker(&dir, &chat), None, "the recap was never heard: no marker");
    let asked = said_and_ended(&fake, &chat, "what was the codeword?").await;
    fake.with(|w| {
        assert!(ends_of(w, &chat, &untaken)[0]["outcome"] == "error", "it ended untaken");
        let told = reply_text(w, &chat, &asked);
        assert!(told_the_chat(&told, "what was the codeword?", "\nYour owner: refuse again"), "{told}");
        assert!(told.contains("\nYour owner: remember the codeword zebra\nYou: echo: [paul] remember the codeword zebra\n"), "{told}");
    });
    assert_eq!(marker(&dir, &chat).as_deref(), Some(asked.as_str()));
    let _ = one;
    bridge.stop().await;
}

/// Goal (M17; Codex on #1358, round 2): a runtime whose journal reads
/// back too far to say whether it is behind (another agent's records fill
/// `work`) keeps its marker, so the turn after, nearer, is told the chat.
#[tokio::test]
async fn a_marker_stays_when_the_journal_cannot_say() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("marker-unknown");
    let cfg = support::config(&fake.url(), &dir, support::settings());
    let bridge = support::start_killable(cfg.clone(), support::script_remembering(&dir, PACE));
    following(&fake, 2).await;
    let one = said_and_ended(&fake, &chat, "one").await;
    bridge.kill().await;
    fake.until(WAIT, "its sockets closed", |w| w.live_sockets() == 0).await;
    support::lose_memory(&dir);
    // more of another's records on `work` than a note reads back
    fake.with(|w| {
        for i in 0..fragment_bridge::limits::NOTE_SCAN_RECORDS_MAX + 50 {
            w.append(&chat, "work", "npub1rowan", json!({ "kind": "rowan.busy", "n": i }));
        }
    });
    let bridge = support::start_killable(cfg, support::script_remembering(&dir, PACE));
    following(&fake, 2).await;
    let two = said_and_ended(&fake, &chat, "two").await;
    assert_eq!(marker(&dir, &chat), None, "it could not say: its marker stays");
    let three = said_and_ended(&fake, &chat, "three").await;
    fake.with(|w| {
        assert_eq!(reply_text(w, &chat, &two), "echo: [paul] two");
        let told = reply_text(w, &chat, &three);
        assert!(told_the_chat(&told, "three", "\nYour owner: two\nYou: echo: [paul] two"), "{told}");
    });
    assert_eq!(marker(&dir, &chat).as_deref(), Some(three.as_str()));
    let _ = one;
    bridge.stop().await;
}

/// Goal (M17; Codex on #1358): a turn handed while the computer is held
/// (claimed as the hold came) moves its runtime's marker only once the hold
/// is gone, so a save never holds a marker newer than the runtime's own
/// copies, which the hold took first (docs/computers.md, "The hold").
#[tokio::test]
async fn a_marker_waits_for_the_hold_to_go() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("marker-held");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script_remembering(&dir, PACE));
    following(&fake, 2).await;
    let one = said_and_ended(&fake, &chat, "one").await;
    assert_eq!(marker(&dir, &chat).as_deref(), Some(one.as_str()));
    // a claim in flight as the hold comes: the turn is handed under it
    fake.with(|w| w.work_post_delay_ms = 1_500);
    let route = format!("POST /api/f/{chat}/channels/work");
    let posts = fake.with(|w| w.calls.iter().filter(|c| **c == route).count());
    let two = fake.say(&chat, &person("paul"), json!({ "text": "two" }));
    let two = turn_of("juniper", &chat, seq(&two));
    fake.until(WAIT, "its claim's post, in flight", |w| w.calls.iter().filter(|c| **c == route).count() > posts).await;
    support::hold(&dir);
    fake.with(|w| w.work_post_delay_ms = 0);
    fake.until(WAIT, "the turn handed under the hold, ended", |w| !ends_of(w, &chat, &two).is_empty()).await;
    support::until(WAIT, "its answer to the hold", || support::held(&dir)).await;
    assert_eq!(marker(&dir, &chat).as_deref(), Some(one.as_str()), "held: the marker waits");
    support::unhold(&dir);
    support::until(WAIT, "the marker, once the hold is gone", || marker(&dir, &chat).as_deref() == Some(two.as_str())).await;
    bridge.stop().await;
}

/// Goal (FIN-530): a computer that lost its `/data` reads its chats again,
/// and each chat the agent took turns in is told the chat at its next turn
/// there, even one no one wrote in before the computer slept: its marker
/// is on the disk (none there), not in the life that read the chat. Before
/// the marker, which chats were owed it lived in that life alone, and a
/// sleep lost it.
#[tokio::test]
async fn a_chat_read_again_is_told_after_a_sleep() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let talk = fake.chat("talk", &["juniper"]);
    let other = fake.chat("other", &["juniper"]);
    let dir = support::dir("read-again-sleep");
    let cfg = support::config(&fake.url(), &dir, support::settings());
    let runs = support::Runs::default();
    let start = |cfg: &fragment_bridge::driver::Config| support::start_killable(cfg.clone(), support::counting(support::script_remembering(&dir, PACE), &runs));

    let bridge = start(&cfg);
    following(&fake, 3).await;
    let a1 = said_and_ended(&fake, &talk, "one in talk").await;
    let b1 = said_and_ended(&fake, &other, "one in other").await;
    bridge.kill().await;
    fake.until(WAIT, "its sockets closed", |w| w.live_sockets() == 0).await;
    // a new computer: no state, no memory; it reads both chats again
    support::lose_state(&dir);
    let bridge = start(&cfg);
    following(&fake, 3).await;
    let a2 = said_and_ended(&fake, &talk, "two in talk").await;
    // it sleeps before anyone writes in the other chat
    bridge.stop().await;
    let bridge = start(&cfg);
    following(&fake, 3).await;
    let b2 = said_and_ended(&fake, &other, "two in other").await;
    let a3 = said_and_ended(&fake, &talk, "three in talk").await;
    assert_eq!(runs.all(), vec![a1, b1, a2.clone(), b2.clone(), a3.clone()], "each turn ran once");
    fake.with(|w| {
        let told = reply_text(w, &talk, &a2);
        assert!(told_the_chat(&told, "two in talk", "\nYour owner: one in talk\nYou: echo: [paul] one in talk"), "{told}");
        let told = reply_text(w, &other, &b2);
        assert!(told_the_chat(&told, "two in other", "\nYour owner: one in other\nYou: echo: [paul] one in other"), "a sleep later: {told}");
        assert_eq!(reply_text(w, &talk, &a3), "echo: [paul] three in talk", "told once");
    });
    bridge.stop().await;
}

/// Goal : a turn a crash cut short ends once, as an error, and is
/// never run again, whether the next life wakes with the state from before
/// the turn, the state the crash left (the turn running), or none; it is
/// continued once (phase 4), before the next message.
#[tokio::test]
async fn a_turn_cut_by_a_crash_ends_once_whatever_state_wakes() {
    for wakes in ["before", "during", "none"] {
        let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
        let chat = fake.chat("talk", &["juniper"]);
        let dir = support::dir(&format!("cut-{wakes}"));
        let cfg = support::config(&fake.url(), &dir, support::settings());
        let runs = support::Runs::default();
        // drafts 100 ms apart: `slow` runs two seconds, time to kill it in
        let pace = Duration::from_millis(100);

        let bridge = support::start_killable(cfg.clone(), support::counting(support::script_paced(pace), &runs));
        following(&fake, 2).await;
        let t1 = said_and_ended(&fake, &chat, "one").await;
        let before = support::save_state(&dir);
        let slow = fake.say(&chat, &person("paul"), json!({ "text": "slow" }));
        let ts = turn_of("juniper", &chat, seq(&slow));
        fake.until(WAIT, "the slow turn running", |w| w.drafts.iter().any(|d| d.2 == ts)).await;
        bridge.kill().await;
        fake.until(WAIT, "its sockets closed", |w| w.live_sockets() == 0).await;
        match wakes {
            "before" => support::restore_state(&dir, &before),
            "during" => {}
            _ => support::lose_state(&dir),
        }

        let bridge = support::start_killable(cfg, support::counting(support::script_paced(pace), &runs));
        let t3 = said_and_ended(&fake, &chat, "after").await;
        // phase 4: continued once, whatever state woke. Queued in its place
        // once this life's lost end lands; from an older state that is after
        // the cut turn's 409, so what came after may run first
        let cont = records::continuation_id(&ts);
        fake.until(WAIT, "its continuation's end", |w| !ends_of(w, &chat, &cont).is_empty()).await;
        let ran = runs.all();
        assert_eq!(ran[..2], [t1.clone(), ts.clone()], "{wakes}: the cut turn ran once, in the life it was cut in");
        let mut rest = ran[2..].to_vec();
        rest.sort();
        let mut want = vec![cont.clone(), t3.clone()];
        want.sort();
        assert_eq!(rest, want, "{wakes}: then its continuation once, and the next message once");
        fake.with(|w| {
            let ends = ends_of(w, &chat, &ts);
            assert_eq!(ends.len(), 1, "{wakes}: one end");
            assert_eq!(ends[0]["outcome"], "error", "{wakes}: ended as lost: {ends:?}");
            assert!(!replies(w, &chat).iter().any(|r| r["turn"] == ts.as_str()), "{wakes}: a cut turn gives no answer");
            assert_eq!(ends_of(w, &chat, &cont)[0]["outcome"], "idle", "{wakes}: its continuation answers");
            assert_eq!(ends_of(w, &chat, &t3)[0]["outcome"], "idle", "{wakes}: the next message is answered");
        });
        bridge.stop().await;
    }
}

/// Goal (P5, rung 2): the first turn after one a crash cut is told what was
/// cut, from the chat's journal alone: that a restart cut it, what it was
/// asked, and the step it had recorded; the turn after that is told nothing.
/// The cut's note is the same whether the next life wakes with the state
/// the crash left (the turn running), one from before the cut turn, or
/// none; with a save from before it, or none, its runtime's memory went
/// back too (crate::seen), and the chat before the cut turn is told after
/// it (never the cut turn twice). The scripted agent echoes what it is
/// told, so the stub's lanes see it.
#[tokio::test]
async fn the_turn_after_a_cut_one_is_told_what_was_cut() {
    let mut told: Vec<String> = Vec::new();
    for wakes in ["during", "before", "none"] {
        let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
        let chat = fake.chat("talk", &["juniper"]);
        let dir = support::dir(&format!("told-{wakes}"));
        let cfg = support::config(&fake.url(), &dir, support::settings());
        let runs = support::Runs::default();
        let pace = Duration::from_millis(100);

        let bridge = support::start_killable(cfg.clone(), support::counting(support::script_remembering(&dir, pace), &runs));
        following(&fake, 2).await;
        let one = said_and_ended(&fake, &chat, "one").await;
        let before = support::save_state(&dir);
        let slow = fake.say(&chat, &person("paul"), json!({ "text": "a slow tool please" }));
        let cut = turn_of("juniper", &chat, seq(&slow));
        fake.until(WAIT, "the cut turn's step, then a draft", |w| w.bodies(&chat, "work", "turn.step").iter().any(|s| s["turn"] == cut.as_str()) && w.drafts.iter().any(|d| d.2 == cut)).await;
        bridge.kill().await;
        fake.until(WAIT, "its sockets closed", |w| w.live_sockets() == 0).await;
        match wakes {
            "before" => support::restore_state(&dir, &before),
            "during" => {}
            _ => support::lose_state(&dir),
        }

        let bridge = support::start_killable(cfg, support::counting(support::script_remembering(&dir, pace), &runs));
        // phase 4: the cut turn's continuation is the turn after it
        let cont = records::continuation_id(&cut);
        fake.until(WAIT, "its continuation's end", |w| !ends_of(w, &chat, &cont).is_empty()).await;
        let next = said_and_ended(&fake, &chat, "good morning").await;
        let after = said_and_ended(&fake, &chat, "and after").await;
        assert_eq!(runs.all(), vec![one, cut.clone(), cont.clone(), next.clone(), after.clone()], "{wakes}: each ran once");
        let note = fake.with(|w| {
            assert_eq!(ends_of(w, &chat, &cut)[0]["error"], "lost when the computer restarted", "{wakes}");
            let text = |turn: &str| replies(w, &chat).into_iter().find(|r| r["turn"] == turn).and_then(|r| r["text"].as_str().map(str::to_string)).unwrap_or_default();
            let told = text(&cont);
            let note = told.split_once("\n\n(told: ").and_then(|(said, n)| said.starts_with("echo: [your computer] I restarted").then_some(n)).and_then(|n| n.strip_suffix(')')).unwrap_or_else(|| panic!("{wakes}: the cut turn's continuation is told of it: {told:?}")).to_string();
            assert_eq!(text(&next), "echo: [paul] good morning", "{wakes}: said once, to the continuation");
            for said in ["Your previous turn in this chat was cut short: your computer restarted before it finished.", "Check what it already did before you do any of it again", "It was answering: “a slow tool please”", "Its steps, as recorded: search a slow tool please (ok)"] {
                assert!(note.contains(said), "{wakes}: {said:?} in {note}");
            }
            assert_eq!(text(&after), "echo: [paul] and after", "{wakes}: said once");
            note
        });
        // a runtime's memory that went back with the save, or was lost: the
        // chat before the cut turn's request follows the cut's note ("one"),
        // never that request again
        let (cut_note, forgot) = note.split_once("\n\nYour memory of this chat is behind").map_or((note.clone(), None), |(c, f)| (c.to_string(), Some(f.to_string())));
        match wakes {
            "none" | "before" => assert!(forgot.as_deref().is_some_and(|f| f.ends_with("\nYour owner: one\nYou: echo: [paul] one") && !f.contains("a slow tool please")), "{wakes}: {note}"),
            _ => assert_eq!(forgot, None, "{wakes}: its memory holds the rest: {note}"),
        }
        told.push(cut_note);
        bridge.stop().await;
    }
    assert!(told.windows(2).all(|p| p[0] == p[1]), "the journal's note of the cut, whatever state woke: {told:#?}");
}

/// Goal (FIN-236; Alex on #853): a late message's age goes first in what
/// its turn is told, before what was cut, never in its place (a turn's
/// own note means a card's, which takes the cut note's place). A cut
/// turn's continuation is told the age of what it answered, then what was
/// cut; a message after a cut turn that waited on its card (so was not
/// continued) is told its own age, then what was cut.
#[tokio::test]
async fn a_late_messages_age_comes_before_what_was_cut() {
    for continued in [true, false] {
        let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
        let chat = fake.chat("talk", &["juniper"]);
        let dir = support::dir(&format!("aged-{continued}"));
        let cfg = support::config(&fake.url(), &dir, support::settings());
        let pace = Duration::from_millis(100);
        let hours = |h: u64| Duration::from_secs(h * 3_600);
        let bridge = support::start_killable(cfg.clone(), support::script_paced(pace));
        following(&fake, 2).await;
        let cut_text = if continued { "a slow tool please" } else { "something risky" };
        let said = fake.say_aged(&chat, &person("paul"), json!({ "text": cut_text }), hours(2));
        let cut = turn_of("juniper", &chat, seq(&said));
        fake.until(WAIT, "the cut turn under way", |w| if continued { w.bodies(&chat, "work", "turn.step").iter().any(|s| s["turn"] == cut.as_str()) && w.drafts.iter().any(|d| d.2 == cut) } else { w.bodies(&chat, "work", "turn.prompt").iter().any(|p| p["turn"] == cut.as_str()) }).await;
        bridge.kill().await;
        fake.until(WAIT, "its sockets closed", |w| w.live_sockets() == 0).await;
        let bridge = support::start_killable(cfg, support::script_paced(pace));
        let told = if continued {
            records::continuation_id(&cut)
        } else {
            let next = fake.say_aged(&chat, &person("paul"), json!({ "text": "good morning" }), hours(3));
            turn_of("juniper", &chat, seq(&next))
        };
        fake.until(WAIT, "the told turn's end", |w| !ends_of(w, &chat, &told).is_empty()).await;
        let note = fake.with(|w| replies(w, &chat).into_iter().find(|r| r["turn"] == told.as_str()).and_then(|r| r["text"].as_str().map(str::to_string)).unwrap_or_default());
        let note = note.split_once("\n\n(told: ").map(|(_, n)| n.trim_end_matches(')').to_string()).unwrap_or_else(|| panic!("{continued}: told something: {note:?}"));
        let age = if continued { "What that turn was answering was sent about 2 hours ago." } else { "This message was sent about 3 hours ago, and is only reaching you now." };
        let (first, rest) = note.split_once("\n\n").unwrap_or_else(|| panic!("{continued}: its age, then what was cut: {note}"));
        assert_eq!(first, format!("{age} If it may no longer be wanted, check before acting on it."), "{continued}: {note}");
        assert!(rest.starts_with("Your previous turn in this chat was cut short") && rest.contains(&format!("It was answering: “{cut_text}”")), "{continued}: what was cut, after its age: {note}");
        bridge.stop().await;
    }
}

/// Goal : a turn whose run ended, but whose end a crash kept from the
/// platform (its posts failing, the lane retrying, when the bridge dies),
/// ends once and as itself: the state kept it, owing its end, and the next
/// life posts that end again under the same id and body. Its run is not
/// run again.
#[tokio::test]
async fn an_end_a_crash_kept_from_the_platform_is_posted_by_the_next_life() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("owed-end");
    let cfg = support::config(&fake.url(), &dir, support::settings());
    let runs = support::Runs::default();
    let pace = Duration::from_millis(100);

    let bridge = support::start_killable(cfg.clone(), support::counting(support::script_paced(pace), &runs));
    following(&fake, 2).await;
    let slow = fake.say(&chat, &person("paul"), json!({ "text": "slow" }));
    let ts = turn_of("juniper", &chat, seq(&slow));
    fake.until(WAIT, "the slow turn running", |w| w.drafts.iter().any(|d| d.2 == ts)).await;
    // from here every post fails: the turn's reply, then its end, wait in the lane
    let chat_posts = |w: &World| w.calls.iter().filter(|c| **c == format!("POST /api/f/{chat}/channels/chat")).count();
    let before = fake.with(|w| {
        w.fail_posts = 1_000;
        chat_posts(w)
    });
    fake.until(WAIT, "its reply refused twice: the run is over, its end owed", |w| chat_posts(w) >= before + 2).await;
    bridge.kill().await;
    fake.until(WAIT, "its sockets closed", |w| w.live_sockets() == 0).await;
    fake.with(|w| {
        assert!(ends_of(w, &chat, &ts).is_empty(), "its end never reached the platform");
        w.fail_posts = 0;
    });

    let bridge = support::start_killable(cfg, support::counting(support::script_paced(pace), &runs));
    let t2 = said_and_ended(&fake, &chat, "after").await;
    assert_eq!(runs.all(), vec![ts.clone(), t2], "the slow turn ran once");
    fake.with(|w| {
        let ends = ends_of(w, &chat, &ts);
        assert_eq!(ends, vec![json!({ "kind": "turn.end", "turn": ts, "outcome": "idle" })], "one end, its own (not lost)");
    });
    bridge.stop().await;
}

/// Goal : a message said while the computer was down is answered once
/// by the next life, even one that wakes with an older save, and the turn
/// that save does not know is not run again for it. That turn is in no
/// memory of the runtime's: the answer is told the chat (docs/bridge.md,
/// "What a runtime forgot"), once.
#[tokio::test]
async fn said_while_it_was_down_is_answered_once_after_a_rollback() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("down-rollback");
    let cfg = support::config(&fake.url(), &dir, support::settings());
    let runs = support::Runs::default();

    let bridge = support::start_killable(cfg.clone(), support::counting(support::script_remembering(&dir, PACE), &runs));
    following(&fake, 2).await;
    let t1 = said_and_ended(&fake, &chat, "one").await;
    let saved = support::save_state(&dir);
    let t2 = said_and_ended(&fake, &chat, "two").await;
    bridge.kill().await;
    fake.until(WAIT, "its sockets closed", |w| w.live_sockets() == 0).await;

    // said while it was down; it wakes with the save from before turn two
    let three = fake.say(&chat, &person("paul"), json!({ "text": "three" }));
    let t3 = turn_of("juniper", &chat, seq(&three));
    support::restore_state(&dir, &saved);
    let bridge = support::start_killable(cfg, support::counting(support::script_remembering(&dir, PACE), &runs));
    fake.until(WAIT, "three's end", |w| !ends_of(w, &chat, &t3).is_empty()).await;
    assert_eq!(runs.all(), vec![t1, t2.clone(), t3.clone()], "three ran once; two was not run again");
    fake.with(|w| {
        let r: Vec<Value> = replies(w, &chat).into_iter().filter(|r| r["turn"] == t3.as_str()).collect();
        let told = "echo: [paul] three\n\n(told: Your memory of this chat is behind, or may be: your computer may have gone back to an earlier save, lost what you remembered, or never had it. Here is the chat as it keeps it, its newest messages oldest first, with the tools each of your turns used. It is history, not new messages; what your turns did may have had effects, so check before you do any of it again.\nYour owner: one\nYou: echo: [paul] one\nYour owner: two\nYou: echo: [paul] two)";
        assert_eq!(r, vec![json!({ "text": told, "turn": t3 })], "answered once, told the chat before it");
        assert_eq!(ends_of(w, &chat, &t2)[0]["outcome"], "idle", "two's end stands");
    });
    // told once: the turn after it is told nothing
    let t4 = said_and_ended(&fake, &chat, "four").await;
    fake.with(|w| {
        let r: Vec<Value> = replies(w, &chat).into_iter().filter(|r| r["turn"] == t4.as_str()).collect();
        assert_eq!(r, vec![json!({ "text": "echo: [paul] four", "turn": t4 })], "said once");
    });
    bridge.stop().await;
}

/// Goal (M17; Codex on the recap): a runtime that forgot a chat of long
/// messages is told its newest, not nothing. A page of a hundred of them
/// is past one answer (`ANSWER_MAX_BYTES`), so the recap reads the chat in
/// small pages. Method: the agent posts eighty 30 KiB messages of its own
/// between two turns; a save after the second, a rollback past the third.
#[tokio::test]
async fn a_chat_of_long_messages_is_told_its_newest() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("recap-long");
    let cfg = support::config(&fake.url(), &dir, support::settings());
    let bridge = support::start_killable(cfg.clone(), support::script_remembering(&dir, PACE));
    following(&fake, 2).await;
    said_and_ended(&fake, &chat, "one").await;
    for i in 0..80 {
        fake.say(&chat, "npub1juniper", json!({ "text": format!("long {i} {}", "w".repeat(30 * 1024)) }));
    }
    // read past them: its cursor is after them in the save
    said_and_ended(&fake, &chat, "mid").await;
    let saved = support::save_state(&dir);
    said_and_ended(&fake, &chat, "two").await;
    bridge.kill().await;
    fake.until(WAIT, "its sockets closed", |w| w.live_sockets() == 0).await;
    support::restore_state(&dir, &saved);
    let bridge = support::start_killable(cfg, support::script_remembering(&dir, PACE));
    let t3 = said_and_ended(&fake, &chat, "three").await;
    let told = fake.with(|w| replies(w, &chat).into_iter().find(|r| r["turn"] == t3.as_str()).and_then(|r| r["text"].as_str().map(str::to_string)).unwrap_or_default());
    let note = told.strip_prefix("echo: [paul] three\n\n(told: ").and_then(|n| n.strip_suffix(')')).unwrap_or_else(|| panic!("three is told the chat: {:?}", &told[..told.len().min(300)]));
    assert!(note.starts_with("Your memory of this chat is behind") && note.contains("\nEarlier messages are on the chat's record: `fragment channel talk--k3x9 chat`.\n"), "{}", &note[..note.len().min(600)]);
    assert!(note.contains("\nYou: long 79 www") && note.ends_with("\nYour owner: mid\nYou: echo: [paul] mid\nYour owner: two\nYou: echo: [paul] two"), "the newest, long ones cut: {}", &note[note.len().saturating_sub(600)..]);
    assert!(note.len() <= fragment_bridge::limits::HISTORY_NOTE_MAX_BYTES, "{}", note.len());
    bridge.stop().await;
}

/// Goal (M17; Codex on the recap, both rounds): names that answer too
/// slowly cost a recap its names, never the recap, even when its read of
/// the chat took most of the note's time. In a chat with another person,
/// the recap is told with what they said as `Someone`'s when the chat's
/// names (`__people`) answer past the note's whole time
/// (`NOTE_READ_MS_MAX`), its chat read answering past the names' own
/// bound short of it. Method: a loss of the state, the names and the
/// recap's pages slowed once the new life has read the chat's members (its
/// view is fresh for `VIEW_TTL_MS`).
#[tokio::test]
async fn a_recap_is_told_when_names_answer_slowly() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    fake.add_member(&chat, &person("skyler"), "editor");
    let dir = support::dir("recap-names");
    let cfg = support::config(&fake.url(), &dir, support::settings());
    let bridge = support::start_killable(cfg.clone(), support::script_remembering(&dir, PACE));
    following(&fake, 2).await;
    said_and_ended(&fake, &chat, "one").await;
    let said = fake.say(&chat, &person("skyler"), json!({ "text": "skyler here" }));
    let t2 = turn_of("juniper", &chat, seq(&said));
    fake.until(WAIT, "skyler's turn's end", |w| !ends_of(w, &chat, &t2).is_empty()).await;
    bridge.kill().await;
    fake.until(WAIT, "its sockets closed", |w| w.live_sockets() == 0).await;
    support::lose_state(&dir);
    let posted = fake.with(|w| work_posts(w, &chat));
    let bridge = support::start_killable(cfg, support::script_remembering(&dir, PACE));
    // the new life has read both turns again (each claim and lost end a 409)
    fake.until(WAIT, "both turns read again", |w| work_posts(w, &chat) >= posted + 4).await;
    let note_ms = fragment_bridge::limits::NOTE_READ_MS_MAX;
    fake.with(|w| {
        w.people_delay_ms = note_ms + 2_000;
        w.recap_page_delay_ms = note_ms - fragment_bridge::limits::NAMES_READ_MS_MAX + 300;
    });
    let t3 = said_and_ended(&fake, &chat, "three").await;
    let told = fake.with(|w| replies(w, &chat).into_iter().find(|r| r["turn"] == t3.as_str()).and_then(|r| r["text"].as_str().map(str::to_string)).unwrap_or_default());
    assert!(told.contains("\n\n(told: Your memory of this chat is behind") && told.contains("\nYour owner: one\nYou: echo: [paul] one\nSomeone: skyler here\nYou: echo: [skyler] skyler here"), "{told}");
    bridge.stop().await;
}

/// Goal (P1): a turn whose claim (its `turn.start`) the platform does not
/// answer is not run. Method: every post fails as the message arrives;
/// once the fake has refused the claim twice (the lane tried it again),
/// nothing has run; then the platform answers, and the turn runs once.
#[tokio::test]
async fn a_claim_the_platform_never_answers_runs_nothing() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("unanswered-claim");
    let runs = support::Runs::default();
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::counting(support::script(), &runs));
    following(&fake, 2).await;
    fake.with(|w| w.fail_posts = 1_000);
    let one = fake.say(&chat, &person("paul"), json!({ "text": "one" }));
    let t = turn_of("juniper", &chat, seq(&one));
    fake.until(WAIT, "its claim refused twice", |w| work_posts(w, &chat) >= 2).await;
    assert_eq!(runs.of(&t), 0, "not run while its claim is unanswered");
    fake.with(|w| assert!(starts_of(w, &chat, &t).is_empty(), "nor claimed"));
    fake.with(|w| w.fail_posts = 0);
    fake.until(WAIT * 2, "its end, once the platform answers", |w| !ends_of(w, &chat, &t).is_empty()).await;
    assert_eq!(runs.all(), vec![t.clone()], "run once its claim was answered");
    fake.with(|w| assert_eq!(ends_of(w, &chat, &t)[0]["outcome"], "idle"));
    bridge.stop().await;
}

/// Goal (P1): a claim the platform refuses (403: the agent is held below
/// editor in the chat, so `work` is not its to post on) runs nothing, is
/// asked once, and lets the computer go; once the agent may post there
/// again, the next message runs, and the refused one was never asked again.
#[tokio::test]
async fn a_claim_the_agent_may_not_post_runs_nothing() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("refused-claim");
    let runs = support::Runs::default();
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::counting(support::script(), &runs));
    following(&fake, 2).await;
    let role = |w: &mut World, role: &str| w.fragments.get_mut(&chat).expect("the chat").members.iter_mut().find(|m| m.principal == "npub1juniper").expect("juniper's membership").role = role.to_string();
    fake.with(|w| role(w, "viewer"));
    let one = fake.say(&chat, &person("paul"), json!({ "text": "one" }));
    let t1 = turn_of("juniper", &chat, seq(&one));
    fake.until(WAIT, "the computer held for it, then let go", |w| w.keepalive_log.len() >= 2 && w.keepalive_log.last() == Some(&false) && w.keepalive_open == 0).await;
    assert_eq!(runs.of(&t1), 0, "refused: not run");
    fake.with(|w| assert_eq!(work_posts(w, &chat), 1, "its claim, once"));
    fake.with(|w| role(w, "editor"));
    let t2 = said_and_ended(&fake, &chat, "two").await;
    assert_eq!(runs.all(), vec![t2], "only the message the agent could claim ran");
    fake.with(|w| {
        assert!(starts_of(w, &chat, &t1).is_empty() && ends_of(w, &chat, &t1).is_empty(), "nothing of one's on work");
        assert_eq!(work_posts(w, &chat), 3, "one's refused claim, then two's claim and end: never one's again");
    });
    bridge.stop().await;
}

/// Goal (P1's hold): while the platform holds the computer (the mark a
/// sleep makes before its save), the bridge claims nothing. A message is
/// kept, unclaimed, while the computer is held awake for it (its keepalive,
/// the proof the bridge has it), and is claimed and run once the hold goes.
#[tokio::test]
async fn held_it_claims_nothing() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("held");
    let runs = support::Runs::default();
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::counting(support::script(), &runs));
    following(&fake, 2).await;
    support::hold(&dir);
    let one = fake.say(&chat, &person("paul"), json!({ "text": "one" }));
    let t = turn_of("juniper", &chat, seq(&one));
    fake.until(WAIT, "the bridge holding the computer awake for it", |w| keepalive_opens(w) == 1).await;
    assert_eq!(runs.of(&t), 0, "held: not run");
    fake.with(|w| assert_eq!(work_posts(w, &chat), 0, "held: nothing claimed"));
    let unheld_at = fake.with(|w| w.log.len());
    support::unhold(&dir);
    fake.until(WAIT, "its end once the hold is gone", |w| !ends_of(w, &chat, &t).is_empty()).await;
    assert_eq!(runs.all(), vec![t.clone()], "run once, after the hold");
    fake.with(|w| {
        let start_seq = w.records(&chat, "work").iter().find(|r| r["body"]["kind"] == "turn.start" && r["body"]["turn"] == t.as_str()).map(seq).expect("its claim");
        let claimed_at = w.log.iter().position(|l| *l == format!("record {chat} work {start_seq}")).expect("its claim in the log");
        assert!(claimed_at >= unheld_at, "claimed after the hold went, not before");
    });
    bridge.stop().await;
}

/// Goal (FIN-1134): while `/run/computer/saving` remains up after
/// `/run/computer/hold` is released (backing up `/data/work`), the bridge
/// still claims and answers new messages immediately (P9 preserved).
#[tokio::test]
async fn saving_without_hold_still_claims_turns() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("saving-claims");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 2).await;
    std::fs::write(dir.join("saving"), b"").expect("saving marker");
    let one = fake.say(&chat, &person("paul"), json!({ "text": "during work backup" }));
    let t = turn_of("juniper", &chat, seq(&one));
    fake.until(WAIT, "turn claimed and ended while saving marker exists without hold", |w| !ends_of(w, &chat, &t).is_empty()).await;
    bridge.stop().await;
}

/// Goal (P2's handshake): the bridge answers the platform's hold (`held`)
/// once no claim of its is in flight, never while one is (a claim that
/// lands after the save would be a turn the save does not know), and takes
/// its answer back once the hold goes. Method: a hold with nothing in
/// flight; then a hold made while a claim's post is held open by the fake.
#[tokio::test]
async fn it_answers_the_hold_once_no_claim_is_in_flight() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("held-answer");
    let runs = support::Runs::default();
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::counting(support::script(), &runs));
    following(&fake, 2).await;
    assert!(!support::held(&dir), "no hold, no answer");
    support::hold(&dir);
    support::until(WAIT, "its answer to the hold", || support::held(&dir)).await;
    // the hold goes: its answer goes with it, and is not made again
    std::fs::remove_file(support::hold_path(&dir)).expect("the hold");
    support::until(WAIT, "its answer taken back", || !support::held(&dir)).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!support::held(&dir), "no answer without a hold");

    // a claim in flight as the hold comes: no answer until it lands
    fake.with(|w| w.work_post_delay_ms = 3_000);
    let one = fake.say(&chat, &person("paul"), json!({ "text": "one" }));
    let t = turn_of("juniper", &chat, seq(&one));
    let claim = format!("POST /api/f/{chat}/channels/work");
    fake.until(WAIT, "its claim's post, in flight", |w| w.calls.contains(&claim)).await;
    support::hold(&dir);
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    assert!(!support::held(&dir), "held while a claim is in flight");
    fake.until(WAIT, "the claim landed", |w| !starts_of(w, &chat, &t).is_empty()).await;
    support::until(WAIT, "its answer once the claim landed", || support::held(&dir)).await;
    // the turn it claimed before the hold runs (the platform's keepalive
    // sees it busy: an idle sleep's hold is cancelled by that)
    fake.with(|w| w.work_post_delay_ms = 0);
    fake.until(WAIT, "the claimed turn's end", |w| !ends_of(w, &chat, &t).is_empty()).await;
    assert_eq!(runs.all(), vec![t], "the turn claimed before the hold ran, once");
    support::unhold(&dir);
    bridge.stop().await;
}

/// Goal (F14): a running bridge writes what each step changed, appended to
/// its log, never its whole state, until a hold: then the state is written
/// whole into the snapshot before the hold is answered, and so is each
/// write while held, so the save holds the state whole in `state.json`,
/// which an older bridge, rolled back to, reads. A restart reads it all
/// back.
#[tokio::test]
async fn it_writes_what_changed_and_is_whole_when_held() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("writes-what-changed");
    let state = dir.join("bridge");
    let cfg = support::config(&fake.url(), &dir, support::settings());
    let runs = support::Runs::default();
    let bridge = support::start(cfg.clone(), support::counting(support::script(), &runs));
    following(&fake, 2).await;
    let snapshot = std::fs::read(state.join("state.json")).expect("written whole as it started");
    let t1 = said_and_ended(&fake, &chat, "one").await;
    let t2 = said_and_ended(&fake, &chat, "two").await;
    let (steps, log_bytes) = support::logged(&state);
    eprintln!("two turns: {steps} steps logged, {log_bytes} bytes; the snapshot {} bytes", snapshot.len());
    assert!(steps >= 4, "each turn's steps appended: {steps}");
    assert_eq!(std::fs::read(state.join("state.json")).expect("a snapshot"), snapshot, "and never the whole state");
    // held: the state goes whole into the snapshot before the answer
    let snapshot_alone = || -> fragment_bridge::engine::State { serde_json::from_slice(&std::fs::read(state.join("state.json")).expect("a snapshot")).expect("a state") };
    support::hold(&dir);
    support::until(WAIT, "its answer to the hold", || support::held(&dir)).await;
    assert_eq!(snapshot_alone(), fragment_bridge::store::load(&state).expect("reads"), "held, the snapshot alone is the state");
    assert!(snapshot_alone().cursors.values().any(|c| *c >= 2), "and holds both turns' reading");
    // a message while held: recorded whole in the snapshot
    let three = fake.say(&chat, &person("paul"), json!({ "text": "three" }));
    let t3 = turn_of("juniper", &chat, seq(&three));
    support::until(WAIT, "three read while held", || std::fs::read_to_string(state.join("state.json")).is_ok_and(|s| s.contains(&t3))).await;
    assert_eq!(snapshot_alone(), fragment_bridge::store::load(&state).expect("reads"), "every write while held is whole");
    support::unhold(&dir);
    fake.until(WAIT, "three's end once the hold goes", |w| !ends_of(w, &chat, &t3).is_empty()).await;
    assert!(support::logged(&state).0 > 0, "the hold gone, its steps appended again");
    bridge.stop().await;
    // a restart reads it back: nothing runs again
    let bridge = support::start(cfg, support::counting(support::script(), &runs));
    following(&fake, 2).await;
    let t4 = said_and_ended(&fake, &chat, "four").await;
    assert_eq!(runs.all(), vec![t1, t2, t3, t4], "each turn ran once, across the restart");
    bridge.stop().await;
}

/// Goal (P1's hold, F3): a message that arrives while a sleep holds the
/// computer is never claimed by the life the sleep ends: the next life,
/// woken from the save the sleep took, answers it once.
#[tokio::test]
async fn a_message_during_a_hold_waits_for_the_next_life() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("hold-next-life");
    let cfg = support::config(&fake.url(), &dir, support::settings());
    let runs = support::Runs::default();

    let bridge = support::start_killable(cfg.clone(), support::counting(support::script(), &runs));
    following(&fake, 2).await;
    let t1 = said_and_ended(&fake, &chat, "one").await;
    fake.until(WAIT, "the keepalive let go after one", |w| w.keepalive_open == 0 && w.keepalive_log.last() == Some(&false)).await;
    let opens = fake.with(|w| keepalive_opens(w));
    // the sleep: its hold, then its save
    support::hold(&dir);
    let saved = support::save_state(&dir);
    let claims_before = fake.with(|w| work_posts(w, &chat));
    let two = fake.say(&chat, &person("paul"), json!({ "text": "two" }));
    let t2 = turn_of("juniper", &chat, seq(&two));
    fake.until(WAIT, "the dying life holding the computer awake for it", |w| keepalive_opens(w) > opens).await;
    assert_eq!(runs.all(), vec![t1.clone()], "the dying life runs nothing more");
    fake.with(|w| assert_eq!(work_posts(w, &chat), claims_before, "nor claims it"));
    // the sleep's destroy; the next container's /run is fresh, its /data the save
    bridge.kill().await;
    fake.until(WAIT, "its sockets closed", |w| w.live_sockets() == 0).await;
    support::unhold(&dir);
    support::restore_state(&dir, &saved);

    let bridge = support::start_killable(cfg, support::counting(support::script(), &runs));
    fake.until(WAIT, "two's end, in the next life", |w| !ends_of(w, &chat, &t2).is_empty()).await;
    assert_eq!(runs.all(), vec![t1, t2.clone()], "two ran once, in the next life");
    fake.with(|w| {
        assert_eq!(starts_of(w, &chat, &t2).len(), 1);
        assert_eq!(ends_of(w, &chat, &t2)[0]["outcome"], "idle");
        assert_eq!(replies(w, &chat).iter().filter(|r| r["turn"] == t2.as_str()).count(), 1, "answered once");
    });
    bridge.stop().await;
}

/// Goal: the agent's owner's commands (docs/chat-records.md, `{kind:
/// "command"}`) through the whole bridge with the scripted agent: its menu
/// on `work` as it first runs in the chat, a command a turn of its own
/// (`ran /usage`), `/steer` into the running turn (no turn of its own, its
/// words in that turn's reply), `/btw` answered as a message of its own;
/// a message quoting another (`reply_to`) hands the agent the quoted text,
/// read from the chat. Invalid: another person's command starts nothing.
#[tokio::test]
async fn commands_and_quotes() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("commands");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 2).await;
    let reply_to = |w: &World, turn: &str| replies(w, &chat).into_iter().find(|r| r["turn"] == turn);
    let starts = |w: &World, seq: u64| w.bodies(&chat, "work", "turn.start").into_iter().filter(|s| s["cause"]["seq"] == seq).count();

    let cmd = fake.say(&chat, &person("paul"), json!({ "kind": "command", "command": "usage" }));
    let t = turn_of("juniper", &chat, seq(&cmd));
    fake.until(WAIT, "the command's reply", |w| reply_to(w, &t).is_some()).await;
    fake.with(|w| {
        assert_eq!(reply_to(w, &t).unwrap()["text"], "ran /usage");
        let menus: Vec<Value> = w.records(&chat, "work").into_iter().filter(|r| r["body"]["kind"] == "commands").collect();
        assert_eq!(menus.len(), 1, "its menu once: {menus:?}");
        assert_eq!(menus[0]["principal"], "npub1juniper", "posted as the agent");
        assert_eq!(menus[0]["body"], records::commands("npub1juniper", fragment_bridge::runtime::script::MENU));
    });

    // another person's command is passed over
    let theirs = fake.say(&chat, &person("skyler"), json!({ "kind": "command", "command": "usage" }));

    // a quote of the agent's reply: the quoted text, read from the chat
    let answered = fake.with(|w| w.records(&chat, "chat").into_iter().find(|r| r["body"]["turn"] == t.as_str()).unwrap()["seq"].as_u64().unwrap());
    let quoting = fake.say(&chat, &person("paul"), json!({ "text": "that one", "reply_to": answered }));
    let tq = turn_of("juniper", &chat, seq(&quoting));
    fake.until(WAIT, "the quoting message's reply", |w| reply_to(w, &tq).is_some()).await;
    fake.with(|w| assert_eq!(reply_to(w, &tq).unwrap()["text"], "echo: [paul] that one (quoting itself: ran /usage)"));

    // /steer into a running turn, then /btw beside it
    let waiting = fake.say(&chat, &person("paul"), json!({ "text": "steer-me please" }));
    let tw = turn_of("juniper", &chat, seq(&waiting));
    fake.until(WAIT, "the turn waiting to be steered", |w| w.drafts.iter().any(|d| d.2 == tw && d.3.as_deref() == Some("waiting to be steered…"))).await;
    let btw = fake.say(&chat, &person("paul"), json!({ "kind": "command", "command": "btw", "args": "which file?" }));
    fake.until(WAIT, "the side question's answer", |w| replies(w, &chat).iter().any(|r| r["text"] == "aside: /btw which file?")).await;
    let steer = fake.say(&chat, &person("paul"), json!({ "kind": "command", "command": "steer", "args": "use blue" }));
    fake.until(WAIT, "the steered turn's reply", |w| reply_to(w, &tw).is_some()).await;
    fake.with(|w| {
        assert_eq!(reply_to(w, &tw).unwrap()["text"], "echo: [paul] steer-me please (steered: use blue)");
        for (what, r) in [("the steer", &steer), ("the side question", &btw), ("another person's command", &theirs)] {
            assert_eq!(starts(w, seq(r)), 0, "{what} is no turn of its own");
        }
        let aside = replies(w, &chat).into_iter().find(|r| r["text"] == "aside: /btw which file?").unwrap();
        assert_ne!(aside["turn"], tw.as_str(), "the side question's answer is a message of its own");
    });
    bridge.stop().await;
}

/// Goal (docs/chat-records.md, "History"): a chat continued from its
/// owner's Session Archive tells its agent what was said there, once, at
/// its first turn in it, as the turn's read-only note; a `history` record
/// anyone else posts tells nothing. Method: a chat whose first record is
/// its owner's history, two messages; another chat whose history a member
/// who is not the owner posted, one message.
#[tokio::test]
async fn a_continued_chat_is_told_its_history_once() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("beans", &["juniper"]);
    let other = fake.chat("peas", &["juniper"]);
    fake.add_member(&other, "npub1mallory", "editor");
    let history = || json!({ "kind": "history", "title": "Beans", "archive": "sessions--k3x9", "key": "hermes-20261001_ab", "started_at": "2026-10-01T09:00:00.000Z",
        "messages": [{ "role": "user", "text": "plant beans?" }, { "role": "assistant", "text": "in spring" }], "earlier": 0 });
    fake.say(&chat, &person("paul"), history());
    fake.say(&other, "npub1mallory", history());
    let dir = support::dir("history");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 3).await;
    let first = said_and_ended(&fake, &chat, "and peas?").await;
    let second = said_and_ended(&fake, &chat, "and corn?").await;
    let elsewhere = said_and_ended(&fake, &other, "hello").await;
    fake.with(|w| {
        let text = |c: &str, turn: &str| replies(w, c).into_iter().find(|r| r["turn"] == turn).and_then(|r| r["text"].as_str().map(str::to_string)).unwrap_or_default();
        let first = text(&chat, &first);
        let note = first.strip_prefix("echo: [paul] and peas?\n\n(told: ").and_then(|n| n.strip_suffix(')')).unwrap_or_else(|| panic!("the first turn is told its history: {first:?}"));
        for said in ["a conversation your owner had with you before they moved here, “Beans” (2026-10-01)", "sessions/hermes-20261001_ab.json", "Your owner: plant beans?\nYou: in spring"] {
            assert!(note.contains(said), "{said:?} in {note}");
        }
        assert_eq!(text(&chat, &second), "echo: [paul] and corn?", "told once");
        assert_eq!(text(&other, &elsewhere), "echo: [paul] hello", "a history not its owner's tells nothing");
        assert!(w.bodies(&chat, "work", "turn.start").len() == 2, "a history starts no turn");
    });
    bridge.stop().await;
}

/// Goal (P6): a card outlives its turn. After a restart cut its turn, the
/// owner's answer starts one fresh turn, its message the answer alone and
/// its card's turn (who asked what, its steps, its reply) its note, though
/// the platform answers the journal's first reads 503 as a deploy does: a
/// failed read is read again, never the card closed. Its answer again, and
/// another restart, start nothing more.
#[tokio::test]
async fn a_late_answer_survives_a_deploy_and_runs_once() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let dir = support::dir("card-late");
    let cfg = support::config(&fake.url(), &dir, support::settings());
    let bridge = support::start_killable(cfg.clone(), support::script());
    following(&fake, 2).await;
    let said = fake.say(&chat, &person("paul"), json!({ "text": "use the tool, then do something risky" }));
    let turn = turn_of("juniper", &chat, seq(&said));
    fake.until(WAIT, "the original card", |w| !w.bodies(&chat, "work", "turn.prompt").is_empty()).await;
    let card = fake.with(|w| w.bodies(&chat, "work", "turn.prompt")[0].clone());
    bridge.kill().await;
    fake.until(WAIT, "the original life ended", |w| w.live_sockets() == 0).await;
    let response = json!({ "kind": "prompt_response", "agent": "npub1juniper", "turn": turn, "prompt": card["prompt"], "option": "once" });
    let answer = fake.say(&chat, &person("paul"), response.clone());
    let fresh = turn_of("juniper", &chat, seq(&answer));
    fake.with(|w| w.fail_history_reads = 2);
    let bridge = support::start_killable(cfg.clone(), support::script());
    fake.until(WAIT, "the fresh turn's reply", |w| replies(w, &chat).iter().any(|r| r["turn"] == fresh)).await;
    fake.with(|w| {
        assert_eq!(w.fail_history_reads, 0, "the deploy's 503s were met");
        let closed = w.bodies(&chat, "work", "turn.prompt.closed");
        assert_eq!(closed.len(), 1, "{closed:?}");
        assert_eq!((closed[0]["turn"].as_str(), closed[0]["outcome"].as_str(), closed[0]["answerSeq"].as_u64()), (Some(turn.as_str()), Some("answered"), Some(seq(&answer))));
        let reply = replies(w, &chat).into_iter().find(|r| r["turn"] == fresh).unwrap();
        let text = reply["text"].as_str().unwrap();
        let (message, note) = text.split_once("\n\n(told: ").expect("its note");
        assert_eq!(message, "echo: [paul] Answer to your earlier question “Run `rm -rf ./scratch`?”: Allow once", "the owner's answer alone");
        for said in ["is not resumed", "It was answering paul: “use the tool, then do something risky”", "Its steps, as recorded: search use the tool, then do something risky (ok); terminal rm -rf ./scratch (ok)", "It had replied: “Let me look.”"] {
            assert!(note.contains(said), "{said:?} in {note}");
        }
        assert!(!note.contains("cut short"), "the card's turn is told once, as its note: {note}");
    });
    bridge.kill().await;
    fake.until(WAIT, "the second life ended", |w| w.live_sockets() == 0).await;
    fake.say(&chat, &person("paul"), response);
    let bridge = support::start_killable(cfg, support::script());
    following(&fake, 2).await;
    let next = said_and_ended(&fake, &chat, "good morning").await;
    fake.with(|w| {
        assert_eq!(w.bodies(&chat, "work", "turn.start").iter().filter(|s| s["turn"] == fresh).count(), 1, "one claim");
        assert_eq!(replies(w, &chat).iter().filter(|r| r["turn"] == fresh).count(), 1, "one run");
        assert_eq!(w.bodies(&chat, "work", "turn.prompt.closed").len(), 1, "one closure");
        assert_eq!(ends_of(w, &chat, &next).len(), 1);
    });
    bridge.stop().await;
}

/// Goal (Alex on #660): a live answer is acted on only once its closure is
/// on `work`, so a rollback past it runs nothing twice, whatever landed
/// before the crash. Method: the platform refuses the closure (503) while
/// the answer waits, and the agent has no answer meanwhile; then a crash and
/// a wake on a save from before the answer. Never landed: the answer is
/// late, and runs once as a fresh turn. Landed and acted on first: the wake
/// finds the card answered live, and runs nothing.
#[tokio::test]
async fn a_live_answer_runs_once_whatever_landed_before_a_crash() {
    for landed in [false, true] {
        let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
        let chat = fake.chat("talk", &["juniper"]);
        let dir = support::dir(&format!("live-fence-{landed}"));
        let cfg = support::config(&fake.url(), &dir, support::settings());
        let bridge = support::start_killable(cfg.clone(), support::script());
        following(&fake, 2).await;
        let said = fake.say(&chat, &person("paul"), json!({ "text": "do something risky" }));
        let turn = turn_of("juniper", &chat, seq(&said));
        fake.until(WAIT, "the card", |w| !w.bodies(&chat, "work", "turn.prompt").is_empty()).await;
        let card = fake.with(|w| w.bodies(&chat, "work", "turn.prompt")[0].clone());
        let saved = support::save_state(&dir);
        fake.with(|w| w.fail_closures = true);
        let answer = fake.say(&chat, &person("paul"), json!({ "kind": "prompt_response", "agent": "npub1juniper", "turn": turn, "prompt": card["prompt"], "option": "once" }));
        let fresh = turn_of("juniper", &chat, seq(&answer));
        let approved = |w: &World| replies(w, &chat).iter().filter(|r| r["turn"] == turn.as_str() && r["text"].as_str().is_some_and(|t| t.contains("(approved)"))).count();
        fake.until(WAIT, "its closure refused, and refused again", |w| w.refused_closures >= 2).await;
        fake.with(|w| assert_eq!(approved(w), 0, "no answer before its closure is on work"));
        if landed {
            fake.with(|w| w.fail_closures = false);
            fake.until(WAIT, "acted on once its closure landed", |w| approved(w) == 1).await;
        }
        bridge.kill().await;
        fake.until(WAIT, "the first life ended", |w| w.live_sockets() == 0).await;
        support::restore_state(&dir, &saved);
        fake.with(|w| w.fail_closures = false);
        let bridge = support::start_killable(cfg, support::script());
        following(&fake, 2).await;
        let next = said_and_ended(&fake, &chat, "good morning").await;
        fake.with(|w| {
            let rebuilt = replies(w, &chat).iter().filter(|r| r["turn"] == fresh.as_str()).count();
            assert_eq!((approved(w), rebuilt), if landed { (1, 0) } else { (0, 1) }, "acted on once (landed: {landed})");
            let closed = w.bodies(&chat, "work", "turn.prompt.closed");
            assert_eq!(closed.len(), 1, "{closed:?}");
            assert_eq!(closed[0].get("answerSeq").is_some(), !landed, "a late closure names its answer; a live one does not");
            assert_eq!(ends_of(w, &chat, &next).len(), 1);
        });
        bridge.stop().await;
    }
}

/// Goal (P6): a card whose journal cannot be read whole (a gap, a card
/// further back than a read goes, an older start with no cause) is closed
/// on its own turn as `history_unavailable`, and starts nothing: never a
/// guess. Its answer again and another restart keep that one closure.
#[tokio::test]
async fn a_late_card_with_unavailable_history_runs_nothing() {
    for failure in ["gap", "budget", "legacy"] {
        let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
        let chat = fake.chat("talk", &["juniper"]);
        let dir = support::dir(&format!("card-history-{failure}"));
        let cfg = support::config(&fake.url(), &dir, support::settings());
        let bridge = support::start_killable(cfg.clone(), support::script());
        following(&fake, 2).await;
        let said = fake.say(&chat, &person("paul"), json!({ "text": "do something risky" }));
        let turn = turn_of("juniper", &chat, seq(&said));
        fake.until(WAIT, "the original card", |w| !w.bodies(&chat, "work", "turn.prompt").is_empty()).await;
        let card = fake.with(|w| w.bodies(&chat, "work", "turn.prompt")[0].clone());
        bridge.kill().await;
        fake.until(WAIT, "the original life ended", |w| w.live_sockets() == 0).await;
        fake.with(|w| {
            if failure == "budget" {
                for _ in 0..1100 {
                    w.append(&chat, "work", "npub1juniper", json!({ "kind": "commands", "items": [] }));
                }
            } else {
                let records = &mut w.fragments.get_mut(&chat).unwrap().channels.get_mut("work").unwrap().records;
                let start = records.iter_mut().find(|r| r["body"]["kind"] == "turn.start").unwrap();
                if failure == "gap" {
                    start["seq"] = json!(99999);
                } else {
                    start["body"].as_object_mut().unwrap().remove("cause");
                }
            }
        });
        let response = json!({ "kind": "prompt_response", "agent": "npub1juniper", "turn": turn, "prompt": card["prompt"], "option": "once" });
        let answer = fake.say(&chat, &person("paul"), response.clone());
        let fresh = turn_of("juniper", &chat, seq(&answer));
        let before = fake.with(|w| w.requests.len());
        let bridge = support::start_killable(cfg.clone(), support::script());
        fake.until(WAIT, "the card closed unavailable", |w| w.bodies(&chat, "work", "turn.prompt.closed").iter().any(|c| c["turn"] == turn && c["outcome"] == "history_unavailable")).await;
        if failure == "budget" {
            let reads = fake.with(|w| w.requests[before..].iter().filter(|(path, query, _, _)| path.contains("/channels/work") && query.contains("limit=100")).count());
            assert!(reads <= 10, "bounded work scan: {reads}");
        }
        bridge.kill().await;
        fake.until(WAIT, "the second life ended", |w| w.live_sockets() == 0).await;
        fake.say(&chat, &person("paul"), response);
        let bridge = support::start_killable(cfg, support::script());
        following(&fake, 2).await;
        let next = said_and_ended(&fake, &chat, "good morning").await;
        fake.with(|w| {
            assert!(!w.bodies(&chat, "work", "turn.start").iter().any(|s| s["turn"] == fresh), "{failure}: no fresh turn from incomplete context");
            assert!(w.bodies(&chat, "work", "turn.notice").is_empty(), "{failure}: the card's outcome says it; no notice");
            assert_eq!(w.bodies(&chat, "work", "turn.prompt.closed").len(), 1, "{failure}: one closure after a replay and a restart");
            assert_eq!(ends_of(w, &chat, &next).len(), 1);
        });
        bridge.stop().await;
    }
}

/// Goal (FIN-720): a turn let go while it is made ready never reaches its
/// runtime. Juniper claims Paul's turn, then, while its file downloads,
/// Juniper leaves the chat: its engine lets the turn go (its place closed
/// its ask, so its calls would be held to nothing), and its download over,
/// it is not run (its `fetch` never made). Juniper's next turn, in another
/// chat, comes after it in its runtime's lane: once that one is answered,
/// the let-go one would have run.
#[tokio::test]
async fn a_turn_let_go_while_made_ready_never_runs() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.chat("talk", &["juniper"]);
    let other = fake.chat("other", &["juniper"]);
    let bytes = bytes::Bytes::from_static(b"hello file");
    let sha = records::hex(&<sha2::Sha256 as sha2::Digest>::digest(&bytes));
    fake.with(|w| {
        w.fragments.get_mut(&chat).unwrap().blobs.insert(sha.clone(), ("text/plain".into(), bytes.clone()));
        w.blob_get_delay_ms = 5_000;
    });
    let dir = support::dir("let-go-made-ready");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 3).await;
    let text = format!("fetch {}/ran-after-let-go with x in x-test", fake.url());
    let said = fake.say(&chat, &person("paul"), json!({ "text": text, "attachments": [{ "sha256": sha, "size": bytes.len(), "type": "text/plain", "name": "a.txt" }] }));
    let turn = turn_of("juniper", &chat, seq(&said));
    fake.until(WAIT, "its turn claimed, its file downloading", |w| w.bodies(&chat, "work", "turn.start").iter().any(|b| b["turn"] == turn.as_str()) && w.calls.iter().any(|c| c.contains("/blobs/"))).await;
    let before = fake.with(|w| w.calls.len());
    fake.with(|w| w.fragments.get_mut(&chat).unwrap().members.retain(|m| m.principal != "npub1juniper"));
    fake.drop_sockets();
    // its bridge reads the chat again, and finds itself gone from it
    fake.until(WAIT, "the chat read again", |w| w.calls[before..].iter().any(|c| c.contains(&format!("/api/f/{chat}/")) && !c.contains("/blobs/"))).await;
    fake.say(&other, &person("paul"), json!({ "text": "hi" }));
    fake.until(WAIT * 2, "its next turn answered, behind the let-go one", |w| replies(w, &other).len() == 1).await;
    fake.with(|w| assert!(!w.calls.iter().any(|c| c.contains("/ran-after-let-go")), "never run: {:?}", w.calls));
    bridge.stop().await;
}

/// Goal (security, Alex on #1494: quotes fail closed): a quote is told
/// only in the room its words were said in, by what the quoted record
/// itself says: the agent's reply names its turn's room (`room`), a door's
/// message its `room`. So a reply said in Boss's DM is never quoted to the
/// chat's own conversation nor to #public, even with its door unlinked and
/// every read of the chat's journal failing (nothing else is read to
/// tell); in the DM it is, as its own words.
#[tokio::test]
async fn a_quote_is_told_only_in_the_room_its_words_were_said_in() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let door = fake.connector("slackq", "juniper", Some("slack"));
    let reply_for = |w: &World, said: &Value| {
        let t = turn_of("juniper", &door, seq(said));
        w.bodies(&door, "chat", "reply").into_iter().find(|r| r["turn"] == t)
    };
    let heard = |text: &str, from: &str, room: &str, reply_to: Option<u64>| {
        let mut b = json!({ "text": text, "to": ["npub1juniper"], "heard": { "via": "slack", "from": from, "name": from }, "room": { "id": room, "name": room } });
        if let Some(q) = reply_to {
            b["reply_to"] = json!(q);
        }
        b
    };
    let dir = support::dir("room-quotes");
    let bridge = support::start(support::config(&fake.url(), &dir, support::settings()), support::script());
    following(&fake, 2).await;

    let dm = fake.say_as_door(&door, "npub1slackq", heard("secret salary 999k", "Boss", "D0001", None));
    fake.until(WAIT, "the DM's reply", |w| reply_for(w, &dm).is_some()).await;
    let dm_reply = fake.with(|w| {
        let reply = reply_for(w, &dm).expect("its reply");
        assert_eq!(reply["room"], "D0001", "a reply names its room");
        let t = turn_of("juniper", &door, seq(&dm));
        w.records(&door, "chat").into_iter().find(|r| r["body"]["turn"] == t).map(|r| r["seq"].as_u64().expect("a seq")).expect("its seq")
    });

    // its door unlinked, and every read of the journal failing
    fake.with(|w| {
        w.fragments.get_mut(&door).expect("the chat").members.iter_mut().find(|m| m.principal == "npub1juniper").expect("its row").door = None;
        w.fail_history_reads = 1_000;
    });
    let root = fake.say(&door, &person("paul"), json!({ "text": "root check", "to": ["npub1juniper"], "reply_to": dm_reply }));
    fake.until(WAIT, "the chat's reply", |w| reply_for(w, &root).is_some()).await;
    fake.with(|w| {
        let text = reply_for(w, &root).expect("its reply")["text"].as_str().expect("words").to_string();
        assert!(text.starts_with("echo: ") && !text.contains("999k") && !text.contains("quoting"), "the DM's reply is never the chat's quote: {text}");
    });

    // bound again: #public is told nothing of it, the DM is
    fake.with(|w| {
        w.fragments.get_mut(&door).expect("the chat").members.iter_mut().find(|m| m.principal == "npub1juniper").expect("its row").door = Some("slack".into());
        w.fail_history_reads = 0;
    });
    let public = fake.say_as_door(&door, "npub1slackq", heard("status?", "Maple", "C0123", Some(dm_reply)));
    fake.until(WAIT, "#public's reply", |w| reply_for(w, &public).is_some()).await;
    let same = fake.say_as_door(&door, "npub1slackq", heard("and?", "Boss", "D0001", Some(dm_reply)));
    fake.until(WAIT, "the DM's next reply", |w| reply_for(w, &same).is_some()).await;
    fake.with(|w| {
        let public = reply_for(w, &public).expect("its reply")["text"].as_str().expect("words").to_string();
        assert!(!public.contains("999k") && !public.contains("quoting"), "another room's words: {public}");
        let same = reply_for(w, &same).expect("its reply")["text"].as_str().expect("words").to_string();
        assert!(same.contains("(quoting itself: echo:") && same.contains("secret salary 999k"), "its own room's: {same}");
    });
    bridge.stop().await;
}

/// Goal (restart): a turn in a room never marks the chat's own
/// conversation current. Its runtime's memory lost, a room's message first
/// leaves the owner's next message still told what it missed, and the
/// room is told none of it.
#[tokio::test]
async fn a_room_turn_never_spares_the_chats_own_conversation_its_recap() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.connector("slack", "juniper", Some("slack"));
    let dir = support::dir("room-marker");
    let cfg = support::config(&fake.url(), &dir, support::settings());
    let bridge = support::start_killable(cfg.clone(), support::script_remembering(&dir, PACE));
    following(&fake, 2).await;
    let owner = said_and_ended(&fake, &chat, "remember the private codeword zebra").await;
    assert_eq!(marker(&dir, &chat).as_deref(), Some(owner.as_str()));
    bridge.kill().await;
    fake.until(WAIT, "the old sockets closed", |w| w.live_sockets() == 0).await;
    support::lose_memory(&dir);
    let bridge = support::start_killable(cfg, support::script_remembering(&dir, PACE));
    following(&fake, 2).await;
    let heard = fake.say_as_door(&chat, "npub1slack", json!({
        "text": "slack says hi", "to": ["npub1juniper"],
        "heard": { "via": "slack", "from": "U123", "name": "Maple" }, "room": { "id": "C0001", "name": "#public" }
    }));
    let room = turn_of("juniper", &chat, seq(&heard));
    fake.until(WAIT, "the room turn's end", |w| !ends_of(w, &chat, &room).is_empty()).await;
    let ask = said_and_ended(&fake, &chat, "what was the codeword?").await;
    fake.with(|w| {
        assert!(!reply_text(w, &chat, &room).contains("zebra"), "the room is told none of the chat's own");
        let reply = reply_text(w, &chat, &ask);
        assert!(reply.contains("remember the private codeword zebra"), "the chat's own conversation is told what it missed (marker {:?}): {reply}", marker(&dir, &chat));
    });
    bridge.stop().await;
}

/// Goal (security): a room's turn is no turn the chat's own conversation
/// missed. Its memory whole, the owner's next message after a Slack DM's
/// turn is told no recap, and none of the DM's words.
#[tokio::test]
async fn a_rooms_turn_is_never_the_chats_own_conversation_behind() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let chat = fake.connector("slack", "juniper", Some("slack"));
    let dir = support::dir("room-not-behind");
    let cfg = support::config(&fake.url(), &dir, support::settings());
    let bridge = support::start_killable(cfg, support::script_remembering(&dir, PACE));
    following(&fake, 2).await;
    said_and_ended(&fake, &chat, "hello there").await;
    let heard = fake.say_as_door(&chat, "npub1slack", json!({
        "text": "my salary is 999k", "to": ["npub1juniper"],
        "heard": { "via": "slack", "from": "U123", "name": "Maple" }, "room": { "id": "D0001", "name": "DM" }
    }));
    let dm = turn_of("juniper", &chat, seq(&heard));
    fake.until(WAIT, "the DM turn's end", |w| !ends_of(w, &chat, &dm).is_empty()).await;
    let ask = said_and_ended(&fake, &chat, "anything new?").await;
    fake.with(|w| {
        let reply = reply_text(w, &chat, &ask);
        assert!(!reply.contains("999k") && !reply.contains("memory of this chat is behind"), "a room's turn reached the chat's own conversation: {reply:?}");
    });
    bridge.stop().await;
}

/// Goal (FIN-1133): an agent with more chats than `follows_max` still
/// follows its own `tasks` channel (even when older chats sort before its
/// fragment name), and newly joined chats that sort alphabetically past the
/// cap are followed and answer messages while live sockets stay bounded.
#[tokio::test]
async fn a_new_chat_past_the_follow_cap_is_still_followed_and_tasks_never_crowded() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    // Four chats sorting alphabetically BEFORE `juniper--k3x9`: before
    // FIN-1133, `follows_max = 4` pushed both `juniper--k3x9` (`tasks`) and
    // any `zz-*` new chat past the cap.
    for i in 1..=4 {
        fake.chat(&format!("a-old-{i}"), &["juniper"]);
    }
    let dir = support::dir("follow-cap-joined");
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    cfg.follows_max = 4;
    let bridge = support::start(cfg, support::script());
    following(&fake, 4).await;
    // Two newly created chats sorting AFTER everything else, joined back-to-back.
    let first = fake.chat("zz-new-1", &[]);
    let second = fake.chat("zz-new-2", &[]);
    fake.join(&first, "juniper");
    fake.join(&second, "juniper");
    fake.say(&first, &person("paul"), json!({ "text": "hello first" }));
    fake.say(&second, &person("paul"), json!({ "text": "hello second" }));
    fake.until(WAIT, "both newly joined chats answered past the cap", |w| replies(w, &first).len() == 1 && replies(w, &second).len() == 1).await;
    fake.until(WAIT, "live sockets stay bounded at follows_max", |w| w.live_sockets() <= 4).await;
    bridge.stop().await;
}

/// Goal (FIN-1133): non-chat fragments (apps) that sort alphabetically
/// before an agent's chats never crowd chats out of `discover_max`.
#[tokio::test]
async fn non_chat_apps_never_crowd_out_chats_at_the_discovery_cap() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    for i in 1..=5 {
        fake.app(&format!("a-app-{i}"), &["juniper"]);
    }
    let z1 = fake.chat("z-chat-1", &["juniper"]);
    let z2 = fake.chat("z-chat-2", &["juniper"]);
    let dir = support::dir("apps-dont-crowd-chats");
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    cfg.discover_max = 4;
    cfg.follows_max = 4;
    let bridge = support::start(cfg, support::script());
    following(&fake, 3).await;
    fake.say(&z1, &person("paul"), json!({ "text": "hi z1" }));
    fake.say(&z2, &person("paul"), json!({ "text": "hi z2" }));
    fake.until(WAIT, "both chats answered despite 5 earlier apps", |w| replies(w, &z1).len() == 1 && replies(w, &z2).len() == 1).await;
    bridge.stop().await;
}

/// Goal (FIN-1133): after a bridge restart (empty `recent_joins`), archived
/// chats sorting ahead of an active chat never crowd the active chat out of
/// `follows_max`.
#[tokio::test]
async fn archived_chats_never_crowd_out_active_chats_after_restart() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    for i in 1..=4 {
        let archived = fake.chat(&format!("a-archived-{i}"), &["juniper"]);
        fake.set_archived(&archived, true);
    }
    let active = fake.chat("z-active", &["juniper"]);
    let dir = support::dir("archived-dont-crowd-active");
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    cfg.follows_max = 4;
    let bridge = support::start(cfg, support::script());
    following(&fake, 4).await;
    fake.say(&active, &person("paul"), json!({ "text": "still active after restart" }));
    fake.until(WAIT, "active chat answered despite 4 archived chats at follows_max", |w| replies(w, &active).len() == 1).await;
    fake.with(|w| {
        assert_eq!(w.live_sockets(), 4, "tasks + active chat + 2 archived chats = follows_max");
        assert_eq!(w.fragments["juniper--k3x9"].subscriptions.len(), 1, "tasks stays followed");
    });
    bridge.stop().await;
}

/// Goal (FIN-1133): when at `follows_max` and a newly joined chat's channel
/// lookup returns a retryable 503 once, the retry still reconciles and evicts
/// back down to `follows_max` once the miss resolves (without waiting for
/// periodic rediscovery), keeping `tasks` and the new chat followed.
#[tokio::test]
async fn retryable_channel_error_at_cap_still_evicts_back_to_follows_max() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    for i in 1..=3 {
        fake.chat(&format!("a-old-{i}"), &["juniper"]);
    }
    let dir = support::dir("retry-evict-cap");
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    cfg.follows_max = 4;
    let bridge = support::start(cfg, support::script());
    // tasks + 3 older chats = 4 (at cap)
    following(&fake, 4).await;
    let fresh = fake.chat("zz-retry-new", &[]);
    fake.with(|w| {
        w.fail_channels_of.insert(fresh.clone(), 1);
    });
    fake.join(&fresh, "juniper");
    fake.say(&fresh, &person("paul"), json!({ "text": "hello after 503" }));
    fake.until(WAIT, "newly joined chat answered after retryable 503", |w| replies(w, &fresh).len() == 1).await;
    fake.until(WAIT, "live sockets reconciled back to follows_max after retry", |w| w.live_sockets() == 4).await;
    fake.with(|w| {
        assert_eq!(w.fragments["juniper--k3x9"].subscriptions.len(), 1, "tasks stays followed");
        assert_eq!(w.fragments[&fresh].subscriptions.len(), 1, "newly joined chat stays followed");
    });
    bridge.stop().await;
}

/// Goal (FIN-1133): while one fragment's `/channels` lookup keeps returning
/// 503 (e.g. the agent's own fragment), repeated joins of healthy chats at
/// `follows_max` still enforce the live socket cap on every join before the
/// 503 recovers, keeping `tasks` and each newly joined chat followed.
#[tokio::test]
async fn repeated_joins_during_persistent_503_stay_at_follows_max() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    for i in 1..=3 {
        fake.chat(&format!("a-old-{i}"), &["juniper"]);
    }
    let dir = support::dir("persistent-503-cap");
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    cfg.follows_max = 4;
    let bridge = support::start(cfg, support::script());
    // tasks + 3 older chats = 4 (at cap)
    following(&fake, 4).await;
    // Keep the agent's own `/channels` lookup failing throughout all three joins.
    fake.with(|w| {
        w.fail_channels_of.insert("juniper--k3x9".into(), 100);
    });
    for i in 1..=3 {
        let next = fake.chat(&format!("zz-burst-{i}"), &[]);
        fake.join(&next, "juniper");
        fake.say(&next, &person("paul"), json!({ "text": format!("hello burst {i}") }));
        fake.until(WAIT, "newly joined chat answered during persistent 503", |w| replies(w, &next).len() == 1).await;
        fake.until(WAIT, "live sockets stay at follows_max after each join before recovery", |w| w.live_sockets() == 4).await;
        fake.with(|w| {
            assert_eq!(w.fragments["juniper--k3x9"].subscriptions.len(), 1, "tasks stays followed");
            assert_eq!(w.fragments[&next].subscriptions.len(), 1, "joined chat stays followed");
        });
    }
    bridge.stop().await;
}

/// Goal (FIN-1133): eviction at `follows_max` never drops a chat with an
/// unfinished turn (running or waiting on a prompt card), so Stop and card
/// answers always reach the engine; when busy chats fill the cap, newly joined
/// chats are deferred until a busy turn ends and then admitted immediately
/// without waiting for periodic rediscovery.
#[tokio::test]
async fn eviction_protects_running_and_waiting_turns_and_admits_deferred_chat_when_idle() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let running_chat = fake.chat("a-running", &["juniper"]);
    let waiting_chat = fake.chat("b-waiting", &["juniper"]);
    let dir = support::dir("evict-protects-busy");
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    // Cap = 3: `tasks` + `a-running` + `b-waiting` fills the cap completely.
    cfg.follows_max = 3;
    let bridge = support::start(cfg, support::script());
    following(&fake, 3).await;

    // 1. Put `a-running` into `Phase::Running` (`steer-me` waits for steer/Stop)
    //    and `b-waiting` into `Phase::Waiting` (`approve` opens a prompt card).
    let running_msg = fake.say(&running_chat, &person("paul"), json!({ "text": "steer-me please" }));
    let running_turn = turn_of("juniper", &running_chat, seq(&running_msg));
    fake.until(WAIT, "running chat entered active turn", |w| w.drafts.iter().any(|d| d.2 == running_turn && d.3.as_deref() == Some("waiting to be steered…"))).await;

    let waiting_msg = fake.say(&waiting_chat, &person("paul"), json!({ "text": "approve this" }));
    let waiting_turn = turn_of("juniper", &waiting_chat, seq(&waiting_msg));
    fake.until(WAIT, "waiting chat opened prompt card", |w| !w.bodies(&waiting_chat, "work", "turn.prompt").is_empty()).await;
    let prompt_id = fake.with(|w| w.bodies(&waiting_chat, "work", "turn.prompt")[0]["prompt"].as_str().unwrap().to_string());

    // 2. Join a higher-priority new chat while both existing chats are busy.
    //    Neither busy chat may be evicted, and live sockets stay at follows_max.
    let joined = fake.chat("zz-deferred", &[]);
    fake.join(&joined, "juniper");
    fake.say(&joined, &person("paul"), json!({ "text": "hello once free" }));
    tokio::time::sleep(Duration::from_millis(300)).await;
    fake.with(|w| {
        assert_eq!(w.live_sockets(), 3, "cap respected while busy chats defer admission");
        assert_eq!(w.fragments["juniper--k3x9"].subscriptions.len(), 1, "tasks stays followed");
        assert_eq!(w.fragments[&running_chat].subscriptions.len(), 1, "running chat is not evicted");
        assert_eq!(w.fragments[&waiting_chat].subscriptions.len(), 1, "waiting chat is not evicted");
        assert_eq!(w.fragments[&joined].subscriptions.len(), 0, "new chat is deferred while cap is full of busy turns");
    });

    // 3. Send Stop in `a-running`: its follower is still alive, so the turn
    //    stops cleanly, frees a slot, and immediately triggers discovery to
    //    admit `zz-deferred` while `b-waiting` remains protected!
    fake.say(&running_chat, &person("paul"), json!({ "kind": "stop", "turn": running_turn }));
    fake.until(WAIT, "running chat received Stop", |w| ends_of(w, &running_chat, &running_turn).iter().any(|e| e["outcome"] == "stopped")).await;
    fake.until(WAIT, "deferred chat admitted and answered once a busy turn ended", |w| replies(w, &joined).len() == 1).await;
    fake.until(WAIT, "live sockets stay at follows_max after deferred admission", |w| w.live_sockets() == 3).await;
    fake.with(|w| {
        assert_eq!(w.fragments["juniper--k3x9"].subscriptions.len(), 1, "tasks stays followed");
        assert_eq!(w.fragments[&waiting_chat].subscriptions.len(), 1, "waiting chat is still protected");
        assert_eq!(w.fragments[&joined].subscriptions.len(), 1, "deferred chat is now followed");
    });

    // 4. Answer the card in `b-waiting`: its follower is still alive, so the
    //    card closes and the turn finishes with `(approved)`.
    fake.say(&waiting_chat, &person("paul"), json!({ "kind": "prompt_response", "prompt": prompt_id, "option": "once" }));
    fake.until(WAIT, "waiting chat received card answer and finished", |w| !ends_of(w, &waiting_chat, &waiting_turn).is_empty()).await;
    fake.with(|w| {
        assert!(replies(w, &waiting_chat)[0]["text"].as_str().unwrap().ends_with("(approved)"), "card answer landed cleanly");
    });
    bridge.stop().await;
}

/// Goal (FIN-1133): after a bridge restart at `follows_max`, discovery reserves
/// slots for chats with recovered unfinished turns right after `tasks` and
/// before ordinary chats, so a resumed turn still receives Stop even when a
/// higher-ranked chat was added while the bridge was down; once stopped, the
/// higher-ranked chat is admitted without waiting for periodic rediscovery.
#[tokio::test]
async fn restart_restores_follower_for_recovered_unfinished_turn_before_ordinary_cap() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let busy_chat = fake.chat("z-busy", &["juniper"]);
    let dir = support::dir("restart-recovers-busy");
    let state_dir = dir.join("bridge");
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    // Cap = 2: `tasks` + 1 chat slot.
    cfg.follows_max = 2;
    let bridge = support::start(cfg.clone(), support::script());
    following(&fake, 2).await;

    // 1. Open a prompt card in `z-busy`, then queue a `steer-me` turn behind it.
    fake.say(&busy_chat, &person("paul"), json!({ "text": "approve this" }));
    fake.until(WAIT, "prompt card opened in busy chat", |w| !w.bodies(&busy_chat, "work", "turn.prompt").is_empty()).await;
    let queued_msg = fake.say(&busy_chat, &person("paul"), json!({ "text": "steer-me please" }));
    let queued_turn = turn_of("juniper", &busy_chat, seq(&queued_msg));
    support::until(WAIT, "queued turn persisted before restart", || {
        fragment_bridge::store::load(&state_dir).is_ok_and(|s| s.turns.contains_key(&queued_turn))
    })
    .await;

    // 2. Stop the bridge, add a higher-ranked chat `a-higher`, and restart.
    bridge.stop().await;
    fake.until(WAIT, "sockets closed on stop", |w| w.live_sockets() == 0).await;
    let higher = fake.chat("a-higher", &["juniper"]);
    let bridge = support::start(cfg, support::script());

    // 3. The queued turn resumes after restart, `tasks` + `z-busy` fill the cap,
    //    and Stop reaches `z-busy` cleanly.
    fake.until(WAIT, "recovered queued turn resumed", |w| w.drafts.iter().any(|d| d.2 == queued_turn && d.3.as_deref() == Some("waiting to be steered…"))).await;
    fake.until(WAIT, "tasks and recovered busy chat followed at cap", |w| {
        w.live_sockets() == 2 && w.fragments["juniper--k3x9"].subscriptions.len() == 1 && w.fragments[&busy_chat].subscriptions.len() == 1
    })
    .await;
    fake.say(&busy_chat, &person("paul"), json!({ "kind": "stop", "turn": queued_turn }));
    fake.until(WAIT, "recovered turn received Stop after restart", |w| ends_of(w, &busy_chat, &queued_turn).iter().any(|e| e["outcome"] == "stopped")).await;

    // 4. Once the recovered turn ends, discovery admits `a-higher` immediately
    //    while keeping `tasks` followed and sockets bounded at `follows_max`.
    fake.say(&higher, &person("paul"), json!({ "text": "hello higher" }));
    fake.until(WAIT, "higher-ranked chat admitted and answered once busy chat stopped", |w| replies(w, &higher).len() == 1).await;
    fake.until(WAIT, "live sockets stay at follows_max", |w| w.live_sockets() == 2).await;
    fake.with(|w| {
        assert_eq!(w.fragments["juniper--k3x9"].subscriptions.len(), 1, "tasks stays followed");
        assert_eq!(w.fragments[&higher].subscriptions.len(), 1, "higher-ranked chat is now followed");
    });
    bridge.stop().await;
}

/// Goal (FIN-1133, restart): a recovered busy chat that took a place at the
/// cap, whose turn ends while discovery still reads channels, gives the
/// place back at once: the chat it kept out is followed and answers without
/// waiting for the next periodic discovery, with `tasks` followed and the
/// cap kept.
#[tokio::test]
async fn a_busy_turn_ending_mid_discovery_gives_its_place_back_at_once() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let busy = fake.chat("m-busy", &["juniper"]);
    fake.add_member(&busy, &person("skyler"), "editor");
    let dir = support::dir("busy-ends-mid-discovery");
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    cfg.follows_max = 2;
    let bridge = support::start(cfg.clone(), support::script());
    following(&fake, 2).await;
    fake.say(&busy, &person("paul"), json!({ "text": "approve this" }));
    fake.until(WAIT, "the open card", |w| !w.bodies(&busy, "work", "turn.prompt").is_empty()).await;
    let queued = turn_of("juniper", &busy, seq(&fake.say(&busy, &person("skyler"), json!({ "text": "hello there" }))));
    tokio::time::sleep(Duration::from_millis(300)).await;
    fake.with(|w| assert!(!w.bodies(&busy, "work", "turn.start").iter().any(|s| s["turn"] == queued.as_str()), "queued behind the card"));
    bridge.stop().await;
    fake.until(WAIT, "its sockets closed", |w| w.live_sockets() == 0).await;

    // a chat that lists before the busy one, added while the bridge is down;
    // the agent's own channel list (a discovery's first read) answers late,
    // so the queued turn ends mid-discovery
    let first = fake.chat("a-first", &["juniper"]);
    fake.with(|w| w.channels_list_delay_of.insert("juniper--k3x9".into(), 2000));
    let bridge = support::start(cfg, support::script());
    fake.until(WAIT, "the queued turn ended on its own", |w| !ends_of(w, &busy, &queued).is_empty()).await;
    fake.say(&first, &person("paul"), json!({ "text": "hello first" }));
    fake.until(WAIT, "the kept-out chat answered", |w| replies(w, &first).len() == 1).await;
    fake.until(WAIT, "the cap kept, tasks followed", |w| w.live_sockets() == 2 && w.live_on("juniper--k3x9") == 1 && w.live_on(&first) == 1).await;
    bridge.stop().await;
}

/// Goal (FIN-1133, a review's case): a busy turn that ends while a join's
/// listing is in flight gives its place to the joined chat at once, with
/// the waiting chat and `tasks` still followed and the cap kept.
#[tokio::test]
async fn a_turn_ending_during_a_joins_listing_admits_the_joined_chat_at_once() {
    let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
    let running_chat = fake.chat("a-running", &["juniper"]);
    let waiting_chat = fake.chat("b-waiting", &["juniper"]);
    let dir = support::dir("turn-ends-during-join-listing");
    let mut cfg = support::config(&fake.url(), &dir, support::settings());
    cfg.follows_max = 3;
    let bridge = support::start(cfg, support::script());
    following(&fake, 3).await;
    let running_turn = turn_of("juniper", &running_chat, seq(&fake.say(&running_chat, &person("paul"), json!({ "text": "steer-me please" }))));
    fake.until(WAIT, "the running turn", |w| w.drafts.iter().any(|d| d.2 == running_turn && d.3.as_deref() == Some("waiting to be steered…"))).await;
    fake.say(&waiting_chat, &person("paul"), json!({ "text": "approve this" }));
    fake.until(WAIT, "the open card", |w| !w.bodies(&waiting_chat, "work", "turn.prompt").is_empty()).await;

    // the join's listing answers late; the running turn stops while it is in flight
    fake.with(|w| w.fragments_list_delay_ms = 1500);
    let joined = fake.chat("zz-joined", &[]);
    fake.join(&joined, "juniper");
    fake.say(&joined, &person("paul"), json!({ "text": "hello joined" }));
    tokio::time::sleep(Duration::from_millis(300)).await;
    fake.say(&running_chat, &person("paul"), json!({ "kind": "stop", "turn": running_turn }));
    fake.until(WAIT, "the running turn stopped", |w| ends_of(w, &running_chat, &running_turn).iter().any(|e| e["outcome"] == "stopped")).await;
    fake.until(WAIT, "the joined chat answered", |w| replies(w, &joined).len() == 1).await;
    fake.until(WAIT, "tasks, the waiting chat and the joined chat followed, the cap kept", |w| w.live_sockets() == 3 && w.live_on("juniper--k3x9") == 1 && w.live_on(&waiting_chat) == 1 && w.live_on(&joined) == 1).await;
    bridge.stop().await;
}
