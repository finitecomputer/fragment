//! The bridge's `claude` runtime against the fake platform and `fake-claude`
//! replaying Claude Code's wire as the real `claude` spoke it
//! (tests/support/fake_claude.rs; the recordings are tests/claude/<scenario>/).
//! Method: an agent whose `agent.json` names `claude`, a chat, things said
//! there as a person says them, and the chat's records read back. Each
//! scenario's steps are the same recording and replaying.
//!
//! To record them again, with the real `claude` signed in (Haiku 5.5 alone:
//! the fake refuses any other model), one at a time:
//!
//! ```text
//! FRAGMENT_CLAUDE_RECORD=$(which claude) cargo test -p fragment-bridge --test claude -- --test-threads 1
//! ```
//!
//! Recording uses the signed-in user's own `CLAUDE_CONFIG_DIR` (default
//! `~/.claude`, or `FRAGMENT_CLAUDE_RECORD_CONFIG`), never a copy of their
//! login, and isolated from their settings and MCP servers.
//!
//! An interleaving no live run makes on cue (a turn's late output after the
//! bridge let it go) is a composed script instead, written by hand from
//! recorded lines' shapes (tests/claude-composed/<scenario>/): replayed
//! alike, never recorded.

mod support;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use fragment_bridge::net::Base;
use fragment_bridge::runtime::claude::{Claude, ClaudeConfig};
use fragment_bridge::runtime::{Runtimes, DEFAULT};
use fragment_bridge::screen::ScreenConfig;
use support::fake::{person, Fake, World};

/// The recordings, one directory a scenario.
const RECORDINGS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/claude");

/// The composed scripts, one directory a scenario.
const COMPOSED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/claude-composed");

/// The code fake-claude's sign-in takes (tests/support/fake_claude.rs).
const SIGN_IN_CODE: &str = "the-right-code";

/// The real `claude` to record with, when recording.
fn recording() -> Option<PathBuf> {
    std::env::var_os("FRAGMENT_CLAUDE_RECORD").map(PathBuf::from)
}

/// How long a step may take: a real model's answer, or a replay's.
fn wait() -> u64 {
    if recording().is_some() {
        120_000
    } else {
        8_000
    }
}

/// A scenario's world: the fake platform, an agent on `claude`, its chat,
/// and the directory its bridges run in.
struct Scenario {
    name: &'static str,
    fake: Fake,
    chat: String,
    dir: PathBuf,
    bin: PathBuf,
    config_dir: PathBuf,
    settings: fragment_bridge::engine::Settings,
    drain: Duration,
}

impl Scenario {
    /// A recorded scenario: recorded again when recording.
    async fn new(name: &'static str) -> Scenario {
        Scenario::open(name, Path::new(RECORDINGS).join(name), recording(), support::settings(), Duration::from_millis(fragment_bridge::runtime::claude::DRAIN_MS_DEFAULT)).await
    }

    /// A composed scenario: always replayed, its bridge's turns let go of
    /// after `turn_idle_ms` quiet, and a let-go turn given `drain` to end.
    async fn composed(name: &'static str, turn_idle_ms: u64, drain: Duration) -> Scenario {
        let settings = fragment_bridge::engine::Settings { turn_idle_ms, ..support::settings() };
        Scenario::open(name, Path::new(COMPOSED).join(name), None, settings, drain).await
    }

    async fn open(name: &'static str, script: PathBuf, recording: Option<PathBuf>, settings: fragment_bridge::engine::Settings, drain: Duration) -> Scenario {
        let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
        fake.with(|w| {
            w.put_file("juniper--k3x9", "agent.json", bytes::Bytes::from(r#"{"runtime":"claude"}"#));
        });
        let chat = fake.chat("talk", &["juniper"]);
        let dir = support::dir(&format!("claude-{name}"));
        let (mode, config_dir) = match recording {
            Some(real) => {
                let _ = std::fs::remove_dir_all(&script);
                let config = std::env::var_os("FRAGMENT_CLAUDE_RECORD_CONFIG").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var("HOME").expect("HOME")).join(".claude"));
                (json!({ "mode": "record", "real": real, "out": script }), config)
            }
            None => {
                // a replay takes each recording once: its markers go
                let copy = dir.join("script");
                std::fs::create_dir_all(&copy).expect("a script dir");
                for e in std::fs::read_dir(&script).unwrap_or_else(|e| panic!("{}: {e}", script.display())) {
                    let p = e.expect("an entry").path();
                    if p.extension().is_some_and(|x| x == "jsonl") {
                        std::fs::copy(&p, copy.join(p.file_name().expect("a name"))).expect("copied");
                    }
                }
                (json!({ "mode": "replay", "script": copy }), dir.join("claude-config"))
            }
        };
        let bin_dir = dir.join("bin");
        std::fs::create_dir_all(&bin_dir).expect("its bin");
        let bin = bin_dir.join("claude");
        std::fs::copy(env!("CARGO_BIN_EXE_fake-claude"), &bin).expect("fake-claude copied");
        std::fs::write(bin_dir.join("fake-claude.json"), mode.to_string()).expect("its mode");
        Scenario { name, fake, chat, dir, bin, config_dir, settings, drain }
    }

    fn runtimes(&self) -> Runtimes {
        self.runtimes_installing(None)
    }

    /// Its runtimes; with an `installer`, Claude Code not installed: it
    /// puts it in its person's home (`<dir>/home`), as Anthropic's does.
    fn runtimes_installing(&self, installer: Option<&str>) -> Runtimes {
        let (bin, home) = match installer {
            Some(_) => (self.dir.join("home/.local/bin/claude"), self.dir.join("home")),
            None => (self.bin.clone(), self.dir.clone()),
        };
        let claude = Claude {
            config: ClaudeConfig {
                bin,
                home,
                config_dir: self.config_dir.clone(),
                work_dir: self.dir.join("work"),
                state_dir: self.dir.join("claude-state"),
                model: Some("claude-haiku-5-5".into()),
                idle: Duration::from_secs(60),
                drain: self.drain,
                run_as: None,
                installer: installer.map(str::to_string),
            },
        };
        Runtimes::new().with(DEFAULT, support::script()).with("claude", Box::new(claude))
    }

    /// Its bridge with Claude Code not installed (`runtimes_installing`).
    fn start_uninstalled(&self, installer: &str) -> support::Running {
        support::start_runtimes(support::config(&self.fake.url(), &self.dir, self.settings), self.runtimes_installing(Some(installer)))
    }

    /// What Anthropic's installer does, a test's: this scenario's
    /// fake-claude as a version in `$XDG_DATA_HOME/claude/versions`, its
    /// launcher a link in `~/.local/bin`, and a mark that it ran.
    fn installer(&self) -> String {
        format!(
            "v=\"$XDG_DATA_HOME/claude/versions/2.1.316\" && mkdir -p \"$(dirname \"$v\")\" \"$HOME/.local/bin\" && cp '{bin}' \"$v\" && cp '{mode}' \"$(dirname \"$v\")/fake-claude.json\" && ln -sf \"$v\" \"$HOME/.local/bin/claude\" && echo ran >> '{mark}'",
            bin = self.bin.display(),
            mode = self.bin.with_file_name("fake-claude.json").display(),
            mark = self.dir.join("installer-ran").display()
        )
    }

    /// How many times its installer ran.
    fn installs(&self) -> usize {
        std::fs::read_to_string(self.dir.join("installer-ran")).map(|t| t.lines().count()).unwrap_or(0)
    }

    /// The install card the turn asked with, once it did.
    async fn install_card(&self) -> Value {
        self.fake.until(wait(), "the install card", |w| w.bodies(&self.chat, "work", "turn.prompt").iter().any(|p| p["prompt"] == "install")).await;
        self.with(|w| w.bodies(&self.chat, "work", "turn.prompt").into_iter().find(|p| p["prompt"] == "install").expect("found"))
    }

    fn start(&self) -> support::Running {
        support::start_runtimes(support::config(&self.fake.url(), &self.dir, self.settings), self.runtimes())
    }

    /// Its bridge with Claude Code signed out (fake-claude's `signed_out`,
    /// until a sign-in takes `SIGN_IN_CODE`), its screen port listening for
    /// a card's answer for the computer (`code`); with an `installer`, not
    /// installed either (`runtimes_installing`).
    fn start_signed_out(&self, installer: Option<&str>) -> (support::Running, Base) {
        let config = self.bin.with_file_name("fake-claude.json");
        let mut mode: Value = serde_json::from_slice(&std::fs::read(&config).expect("its mode")).expect("JSON");
        mode["signed_out"] = json!(true);
        std::fs::write(&config, mode.to_string()).expect("its mode");
        // bound for the bridge's life, so no other socket takes it first
        let listener = Arc::new(std::net::TcpListener::bind("127.0.0.1:0").expect("a port"));
        let port = listener.local_addr().expect("its port").port();
        let page = self.dir.join("page");
        std::fs::create_dir_all(&page).expect("its page");
        let mut cfg = support::config(&self.fake.url(), &self.dir, self.settings);
        cfg.screen = Some(ScreenConfig { listener, dir: page, screens_file: None, start: None });
        (support::start_runtimes(cfg, self.runtimes_installing(installer)), Base::parse(&format!("http://127.0.0.1:{port}")).expect("its base"))
    }

    /// The chat's `n`th sign-in card (from 1), once a turn asked it.
    async fn sign_in_card(&self, n: usize) -> Value {
        let cards = |w: &World| w.bodies(&self.chat, "work", "turn.prompt").into_iter().filter(|p| p["prompt"].as_str().is_some_and(|id| id.starts_with("sign-in-"))).collect::<Vec<_>>();
        self.fake.until(wait(), &format!("sign-in card {n}"), |w| cards(w).len() >= n).await;
        self.with(|w| cards(w)[n - 1].clone())
    }

    /// `code` on a sign-in card, as the shell's unseen frame of its
    /// computer's `/answer/` posts it: its status and what it said.
    async fn code(&self, base: &Base, card: &Value, code: &str) -> (u16, String) {
        let body = json!({ "turn": card["turn"], "prompt": card["prompt"], "option": "code", "value": code }).to_string();
        support::http(base, "POST", "/answer?agent=juniper--k3x9", &[("content-type", "application/json"), ("sec-fetch-site", "same-origin")], body.as_bytes()).await
    }

    /// No record, request or line of the platform's log holds `code`.
    fn kept_nowhere(&self, code: &str) {
        self.with(|w| assert!(!format!("{:?}{:?}", w.log, w.requests).contains(code), "{code} kept"));
    }

    /// The agent's working directory, where its tools run.
    fn work(&self) -> PathBuf {
        let w = self.dir.join("work").join("juniper--k3x9");
        std::fs::create_dir_all(&w).expect("its work");
        w
    }

    fn say(&self, body: Value) -> Value {
        self.fake.say(&self.chat, &person("paul"), body)
    }

    async fn ended(&self, n: usize, what: &str) {
        self.fake.until(wait(), what, |w| w.bodies(&self.chat, "work", "turn.end").len() >= n).await;
    }

    fn with<T>(&self, f: impl FnOnce(&World) -> T) -> T {
        self.fake.with(|w| f(w))
    }

    fn replies(&self) -> Vec<String> {
        self.with(|w| w.bodies(&self.chat, "chat", "reply").iter().map(|r| r["text"].as_str().unwrap_or("").to_string()).collect())
    }

    fn ends(&self) -> Vec<Value> {
        self.with(|w| w.bodies(&self.chat, "work", "turn.end"))
    }

    /// Each `claude` process's arguments, in the order they started.
    fn started(&self) -> Vec<Vec<String>> {
        let heard = std::fs::read_to_string(self.bin.with_file_name("heard.jsonl")).unwrap_or_default();
        heard.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter_map(|v| v["args"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())).collect()
    }

    /// Each message Claude Code was given, in order, as fake-claude heard it.
    fn heard(&self) -> Vec<String> {
        let heard = std::fs::read_to_string(self.bin.with_file_name("heard.jsonl")).unwrap_or_default();
        heard.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(|v| v["type"] == "user").filter_map(|v| v["message"]["content"].as_str().map(str::to_string)).collect()
    }

    async fn following(&self) {
        self.fake.until(wait(), "the bridge to follow its channels", |w| w.follows() >= 2).await;
    }

    fn done(&self) {
        eprintln!("claude scenario {} done", self.name);
    }
}

/// Goal: a message is answered by Claude Code: its words post as the
/// turn's reply, and the turn ends idle. (That they stream as the draft is
/// claude.rs's `its_words_stream_as_the_draft`: a replay comes at once, and
/// the driver paces drafts and drops one a reply overtakes.)
#[tokio::test]
async fn a_reply() {
    let s = Scenario::new("reply").await;
    let bridge = s.start();
    s.following().await;
    s.say(json!({ "text": "Reply with exactly the word: hello" }));
    s.ended(1, "the turn's end").await;
    assert!(s.replies().iter().any(|r| r.to_lowercase().contains("hello")), "{:?}", s.replies());
    assert_eq!(s.ends()[0]["outcome"], "idle");
    bridge.stop().await;
    s.done();
}

/// Goal (Paul, 2026-11-02): an agent whose `agent.json` asks Claude Code
/// for a model and an effort (`"claude": {"model": "haiku", "effort":
/// "low"}`) has its session started with them, as Claude Code's own flags,
/// over the runtime's model, and the real `claude` answers on them
/// (recorded with Haiku alone). Its `model` and `tier` for Hermes are not
/// read.
#[tokio::test]
async fn an_agents_claude_settings_reach_claude_code() {
    let s = Scenario::new("settings").await;
    s.fake.with(|w| {
        w.put_file("juniper--k3x9", "agent.json", bytes::Bytes::from(r#"{"runtime":"claude","tier":"cheap","model":"glm-5-3-flash","claude":{"model":"haiku","effort":"low"}}"#));
    });
    let bridge = s.start();
    s.following().await;
    s.say(json!({ "text": "Reply with exactly the word: hello" }));
    s.ended(1, "the turn's end").await;
    assert!(s.replies().iter().any(|r| r.to_lowercase().contains("hello")), "{:?}", s.replies());
    assert_eq!(s.ends()[0]["outcome"], "idle");
    let started = s.started();
    let flag = |f: &str| started.first().and_then(|a| a.iter().position(|x| x == f).and_then(|i| a.get(i + 1))).cloned();
    assert_eq!((flag("--model").as_deref(), flag("--effort").as_deref()), (Some("haiku"), Some("low")), "{started:?}");
    let settings: serde_json::Value = serde_json::from_str(&flag("--settings").unwrap()).unwrap();
    let edit = &settings["hooks"]["PostToolUse"][0];
    assert_eq!(edit["matcher"], "^(Write|Edit|MultiEdit|NotebookEdit)$");
    assert_eq!(edit["hooks"][0]["command"], "/opt/hermes/.venv/bin/python -I -S /opt/hermes/plugins/fragment-checkout/__init__.py");
    bridge.stop().await;
    s.done();
}

/// Goal: a tool call is a step: its tool, what it ran, that it completed,
/// and its call's id; then the reply. Its intent (phase 4) is recorded
/// before its step, under the assistant message that asked for it, which
/// its step names.
#[tokio::test]
async fn a_tool_call_is_a_step() {
    let s = Scenario::new("tool").await;
    s.work();
    let bridge = s.start();
    s.following().await;
    s.say(json!({ "text": "Use the Bash tool to run exactly: echo fragment-ok — then reply with just: done" }));
    s.ended(1, "the turn's end").await;
    let steps = s.with(|w| w.bodies(&s.chat, "work", "turn.step"));
    let bash = steps.iter().find(|st| st["tool"] == "Bash").unwrap_or_else(|| panic!("a Bash step: {steps:?}"));
    assert_eq!((bash["args"].as_str(), bash["category"].as_str(), bash["ok"].as_bool(), bash["status"].as_str()), (Some("echo fragment-ok"), Some("shell"), Some(true), Some("completed")));
    assert!(bash["tool_call_id"].as_str().is_some_and(|id| id.starts_with("toolu_")), "{bash}");
    let work = s.with(|w| w.records(&s.chat, "work"));
    let kinds: Vec<&str> = work.iter().filter_map(|r| r["body"]["kind"].as_str()).filter(|k| *k == "turn.call" || *k == "turn.step").collect();
    assert_eq!(kinds, ["turn.call", "turn.step"], "its intent, then its end");
    let call = s.with(|w| w.bodies(&s.chat, "work", "turn.call")).remove(0);
    assert_eq!((call["tool"].as_str(), call["args"].as_str(), call["category"].as_str(), &call["tool_call_id"]), (Some("Bash"), Some("echo fragment-ok"), Some("shell"), &bash["tool_call_id"]));
    assert!(call["response"].as_str().is_some_and(|r| r.starts_with("msg_")) && call["response"] == bash["response"], "{call} / {bash}");
    assert!(!s.replies().is_empty());
    assert_eq!(s.ends()[0]["outcome"], "idle");
    bridge.stop().await;
    s.done();
}

/// Goal: `AskUserQuestion` is a card: its question, its options and
/// "Other" in words, by its call's id; its owner's answer goes back to
/// Claude Code as the tool's answer, and the turn goes on with it.
#[tokio::test]
async fn a_question_is_a_card() {
    let s = Scenario::new("ask").await;
    let bridge = s.start();
    s.following().await;
    s.say(json!({ "text": "Use the AskUserQuestion tool to ask me one question: do I prefer red or blue, with the options Red and Blue. Then reply with just the colour I chose." }));
    s.fake.until(wait(), "the card", |w| !w.bodies(&s.chat, "work", "turn.prompt").is_empty()).await;
    let card = s.with(|w| w.bodies(&s.chat, "work", "turn.prompt")[0].clone());
    let labels: Vec<&str> = card["options"].as_array().expect("its options").iter().filter_map(|o| o["label"].as_str()).collect();
    assert_eq!(labels, vec!["Red", "Blue", "Other"], "{card}");
    assert!(card["prompt"].as_str().is_some_and(|p| p.starts_with("toolu_") && p.ends_with("-q0")), "{card}");
    s.say(json!({ "kind": "prompt_response", "prompt": card["prompt"], "option": "o1" }));
    s.ended(1, "the turn's end").await;
    assert!(s.replies().iter().any(|r| r.to_lowercase().contains("blue")), "{:?}", s.replies());
    assert_eq!(s.ends()[0]["outcome"], "idle");
    bridge.stop().await;
    s.done();
}

/// A script that runs 25 seconds, writing a line a second.
const SLOW: &str = "import time\nfor i in range(25):\n    open('progress.txt', 'a').write(f'{i}\\n')\n    time.sleep(1)\nopen('marker.txt', 'w').write('landed')\n";

const RUN_SLOW: &str = "Run exactly this one bash command in the foreground (not in the background), then say done: python3 slow.py";

/// Goal: Stop is Claude Code's interrupt: the running tool stops (its
/// script never finishes), the turn ends stopped, and the same session
/// answers the next message.
#[tokio::test]
async fn stop_interrupts_the_running_tool() {
    let s = Scenario::new("stop").await;
    std::fs::write(s.work().join("slow.py"), SLOW).expect("slow.py");
    let bridge = s.start();
    s.following().await;
    let said = s.say(json!({ "text": RUN_SLOW }));
    let turn = fragment_bridge::records::turn_id("juniper--k3x9", &s.chat, "chat", said["seq"].as_u64().expect("a seq"));
    if recording().is_some() {
        support::until(wait(), "the tool to run", || s.work().join("progress.txt").is_file()).await;
    } else {
        // its tool's call, as Claude Code made it: a Stop before that (in
        // its sign-in check) ends the turn before Claude Code starts
        s.fake.until(wait(), "the tool's call", |w| !w.bodies(&s.chat, "work", "turn.call").is_empty()).await;
    }
    s.say(json!({ "kind": "stop", "turn": turn }));
    s.ended(1, "the stopped turn's end").await;
    assert_eq!(s.ends()[0]["outcome"], "stopped");
    s.say(json!({ "text": "Reply with exactly the word: ok" }));
    s.ended(2, "the next turn's end").await;
    assert_eq!(s.ends()[1]["outcome"], "idle");
    assert!(s.replies().iter().any(|r| r.to_lowercase().contains("ok")), "{:?}", s.replies());
    if recording().is_some() {
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert!(!s.work().join("marker.txt").exists(), "the stopped script never finished");
    }
    bridge.stop().await;
    s.done();
}

/// Goal: a chat's session outlives its process: a bridge started again
/// resumes it (the model remembers), and `/new` starts the next one (it
/// does not).
#[tokio::test]
async fn a_session_outlives_its_process_and_new_starts_another() {
    let s = Scenario::new("sessions").await;
    let bridge = s.start();
    s.following().await;
    s.say(json!({ "text": "Remember the word maple. Reply with exactly: noted" }));
    s.ended(1, "the first turn's end").await;
    bridge.stop().await;

    let bridge = s.start();
    s.following().await;
    s.say(json!({ "text": "What word did I ask you to remember? Reply with just that word." }));
    s.ended(2, "the resumed turn's end").await;
    assert!(s.replies().last().is_some_and(|r| r.to_lowercase().contains("maple")), "{:?}", s.replies());

    s.say(json!({ "kind": "command", "command": "new" }));
    s.ended(3, "/new's end").await;
    assert_eq!(s.replies().last().map(String::as_str), Some("Started a new conversation."));
    s.say(json!({ "text": "Did I ask you to remember a word in this conversation? If you don't know of one, reply with exactly: unknown" }));
    s.ended(4, "the new session's turn's end").await;
    assert!(s.replies().last().is_some_and(|r| r.to_lowercase().contains("unknown")), "{:?}", s.replies());
    bridge.stop().await;
    s.done();
}

/// Goal (FIN-258, Paul on FIN-233: a user-initiated install): an agent on
/// Claude Code whose computer has none asks its person, on a card, to
/// install it; on Install, Anthropic's installer runs into its person's home
/// (here a test's, as the real one lays it out: a launcher linking into
/// `$XDG_DATA_HOME/claude/versions`), the turn says it ran, and goes on to
/// what was asked. Replay: the next turn asks nothing.
#[tokio::test]
async fn a_turn_asks_to_install_claude_code_and_runs_once_it_is() {
    let s = Scenario::composed("install", support::settings().turn_idle_ms, Duration::from_millis(fragment_bridge::runtime::claude::DRAIN_MS_DEFAULT)).await;
    let bridge = s.start_uninstalled(&s.installer());
    s.following().await;
    s.say(json!({ "text": "Hello" }));
    let card = s.install_card().await;
    assert_eq!(card["text"], fragment_bridge::runtime::claude::INSTALL_ASK);
    assert_eq!(card["options"], json!([{ "id": "install", "label": "Install", "style": "primary" }, { "id": "not-now", "label": "Not now" }]));
    let launcher = s.dir.join("home/.local/bin/claude");
    assert!(!launcher.exists() && s.ends().is_empty(), "nothing installed, the turn waiting");
    s.say(json!({ "kind": "prompt_response", "prompt": "install", "option": "install" }));
    s.ended(1, "the turn's end").await;
    assert_eq!(s.ends()[0]["outcome"], "idle", "{:?}", s.ends());
    let steps = s.with(|w| w.bodies(&s.chat, "work", "turn.step"));
    assert!(steps.iter().any(|st| st["args"] == "Anthropic's installer (Claude Code 2.1.316)"), "said: {steps:?}");
    assert_eq!(s.replies(), vec!["Hello from Claude".to_string()], "and then what was asked");
    let real = std::fs::canonicalize(&launcher).expect("its launcher");
    assert!(real.starts_with(s.dir.join("home/.local/share/claude/versions")), "Anthropic's layout, in its person's home: {}", real.display());

    // replay: installed, the next turn asks nothing
    s.say(json!({ "text": "Again" }));
    s.ended(2, "the next turn's end").await;
    assert_eq!(s.with(|w| w.bodies(&s.chat, "work", "turn.prompt").len()), 1, "one card");
    assert_eq!(s.replies().last().map(String::as_str), Some("Still here"));
    bridge.stop().await;
    s.done();
}

/// Goal (FIN-353): Claude Code signed out asks its person, on the turn's
/// card, to sign in: the card links Anthropic's sign-in as `claude auth
/// login` said it, and takes the code that page shows on the computer alone
/// (`computer`); the login takes it, and the turn says it signed in and
/// goes on to what was asked, the card holding the computer while it
/// waits. Invalid: a code the login calls invalid is asked again, on a new
/// card. No record holds a code. Replay: signed in, the next turn asks
/// nothing.
#[tokio::test]
async fn a_turn_asks_its_person_to_sign_in_and_runs_once_signed_in() {
    let drain = Duration::from_millis(fragment_bridge::runtime::claude::DRAIN_MS_DEFAULT);
    let s = Scenario::open("sign-in", Path::new(COMPOSED).join("install"), None, support::settings(), drain).await;
    let (bridge, base) = s.start_signed_out(None);
    s.following().await;
    s.say(json!({ "text": "Hello" }));
    let card = s.sign_in_card(1).await;
    let text = card["text"].as_str().expect("its words");
    assert!(text.starts_with("Claude Code needs you to sign in") && text.contains("[Open the sign-in](https://claude.com/cai/oauth/authorize?"), "{text}");
    assert_eq!(card["options"], json!([{ "id": "code", "label": "Paste the code", "words": true, "computer": true }]));
    assert!(s.ends().is_empty() && s.replies().is_empty(), "the turn waits");
    assert_eq!(running(&s.bin), 1, "its login waits for the code");
    // the card holds the computer (P4): a later life would refuse its code.
    // A card that does not hold drops the keepalive in the step that posts
    // it, so a while after the card it is still open, or never was.
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(s.with(|w| w.keepalive_open > 0), "the sign-in card holds the computer");

    // invalid: the login says so, and a new card of the same turn asks again
    assert_eq!(s.code(&base, &card, "a-wrong-code").await.0, 200);
    let again = s.sign_in_card(2).await;
    assert!(again["text"].as_str().is_some_and(|t| t.starts_with("That code didn't work.")), "{again}");
    assert_eq!(again["turn"], card["turn"]);

    assert_eq!(s.code(&base, &again, SIGN_IN_CODE).await.0, 200);
    s.ended(1, "the turn's end").await;
    assert_eq!(s.ends()[0]["outcome"], "idle", "{:?}", s.ends());
    let steps = s.with(|w| w.bodies(&s.chat, "work", "turn.step"));
    assert!(steps.iter().any(|st| st["args"] == "Signed in to Claude"), "said: {steps:?}");
    assert_eq!(s.replies(), vec!["Hello from Claude".to_string()], "and then what was asked");
    assert!(s.config_dir.join(".credentials.json").is_file(), "signed in where its sessions read it");
    s.kept_nowhere("a-wrong-code");
    s.kept_nowhere(SIGN_IN_CODE);

    // replay: signed in, the next turn asks nothing
    s.say(json!({ "text": "Again" }));
    s.ended(2, "the next turn's end").await;
    assert_eq!(s.with(|w| w.bodies(&s.chat, "work", "turn.prompt").len()), 2, "two cards, both the first turn's");
    assert_eq!(s.replies().last().map(String::as_str), Some("Still here"));
    bridge.stop().await;
    s.done();
}

/// Goal (FIN-353, FIN-348): installed from the turn's card, then signed
/// out, the turn's sign-in card waits on its person, never on a hold: a
/// hold then is answered at once (an install, which writes under /data, is
/// waited on; a sign-in's wait is not), and the code afterwards still signs
/// in. Replay: the next turn asks for neither.
#[tokio::test]
async fn an_install_then_a_sign_in_which_no_hold_waits_on() {
    let drain = Duration::from_millis(fragment_bridge::runtime::claude::DRAIN_MS_DEFAULT);
    let s = Scenario::open("install-sign-in", Path::new(COMPOSED).join("install"), None, support::settings(), drain).await;
    let (bridge, base) = s.start_signed_out(Some(&s.installer()));
    s.following().await;
    s.say(json!({ "text": "Hello" }));
    s.install_card().await;
    s.say(json!({ "kind": "prompt_response", "prompt": "install", "option": "install" }));
    let card = s.sign_in_card(1).await;
    assert_eq!(s.installs(), 1);

    support::hold(&s.dir);
    support::until(10_000, "the hold's answer while the sign-in waits", || support::held(&s.dir)).await;
    std::fs::remove_file(support::hold_path(&s.dir)).expect("the hold");
    support::until(10_000, "the answer taken back", || !support::held(&s.dir)).await;

    assert_eq!(s.code(&base, &card, SIGN_IN_CODE).await.0, 200);
    s.ended(1, "the turn's end").await;
    assert_eq!(s.replies(), vec!["Hello from Claude".to_string()], "installed, signed in, then what was asked");

    // replay: neither asked again
    s.say(json!({ "text": "Again" }));
    s.ended(2, "the next turn's end").await;
    assert_eq!(s.with(|w| w.bodies(&s.chat, "work", "turn.prompt").len()), 2, "one install card, one sign-in card");
    assert_eq!(s.installs(), 1);
    bridge.stop().await;
    s.done();
}

/// Goal (FIN-353): a sign-in lives and dies with its turn. Restart: a
/// bridge stopped while its card waits ends its `claude auth login` (and
/// the verifier only that process held: no later process could take that
/// card's code), so a code posted after is refused, in words its person
/// reads, and their next message asks anew, on a card that signs in.
/// Invalid: three codes the login calls invalid end the turn saying so; a
/// Stop while a card waits stops the turn. Either way its login ends.
#[tokio::test]
async fn a_sign_in_ends_with_its_turn_and_the_next_message_asks_anew() {
    let drain = Duration::from_millis(fragment_bridge::runtime::claude::DRAIN_MS_DEFAULT);
    let s = Scenario::open("sign-in-restart", Path::new(COMPOSED).join("install"), None, support::settings(), drain).await;
    let (bridge, _) = s.start_signed_out(None);
    s.following().await;
    s.say(json!({ "text": "Hello" }));
    let lost = s.sign_in_card(1).await;
    bridge.stop().await;
    support::until(10_000, "its login to end with its bridge", || running(&s.bin) == 0).await;

    let (bridge, base) = s.start_signed_out(None);
    s.following().await;
    let (status, said) = s.code(&base, &lost, SIGN_IN_CODE).await;
    assert!(status == 409 && said.contains("This ended before your answer came"), "{status} {said}");
    assert!(!s.config_dir.join(".credentials.json").exists(), "no sign-in took it");
    s.say(json!({ "text": "Hello" }));
    let card = s.sign_in_card(2).await;
    assert_ne!(card["turn"], lost["turn"], "the message's own turn");
    assert_eq!(s.code(&base, &card, SIGN_IN_CODE).await.0, 200);
    let chat = s.chat.clone();
    s.fake.until(wait(), "what was asked, done", move |w| w.bodies(&chat, "chat", "reply").iter().any(|r| r["text"] == "Hello from Claude")).await;
    bridge.stop().await;

    // invalid: three wrong codes; then a Stop
    let s = Scenario::open("sign-in-invalid", Path::new(COMPOSED).join("install"), None, support::settings(), drain).await;
    let (bridge, base) = s.start_signed_out(None);
    s.following().await;
    s.say(json!({ "text": "Hello" }));
    for n in 1..=3 {
        let card = s.sign_in_card(n).await;
        assert_eq!(s.code(&base, &card, &format!("wrong-{n}")).await.0, 200);
    }
    s.ended(1, "the turn's end").await;
    assert_eq!((s.ends()[0]["outcome"].as_str(), s.ends()[0]["error"].as_str()), (Some("error"), Some(fragment_bridge::runtime::claude::SIGN_IN_GAVE_UP)));
    support::until(10_000, "its login to end", || running(&s.bin) == 0).await;
    s.say(json!({ "text": "Hello" }));
    let card = s.sign_in_card(4).await;
    s.say(json!({ "kind": "stop", "turn": card["turn"] }));
    s.ended(2, "the stopped turn's end").await;
    assert_eq!(s.ends()[1]["outcome"], "stopped");
    support::until(10_000, "its login to end", || running(&s.bin) == 0).await;
    assert!(s.replies().is_empty() && !s.config_dir.join(".credentials.json").exists(), "never signed in");
    bridge.stop().await;
    s.done();
}

/// Goal (Alex on #920): a sign-in honours a Stop wherever it waits: before
/// its login says the URL, during a code's exchange, and during the check
/// that it signed in (fake-claude slowed there). Each time the turn ends
/// stopped, no login is left running, and Claude Code is never given what
/// the stopped turn asked: the next message is the first it hears, once
/// signed in (again, unless the stopped exchange had finished).
#[tokio::test]
async fn a_stop_anywhere_in_a_sign_in_ends_it_and_no_session_begins() {
    let drain = Duration::from_millis(fragment_bridge::runtime::claude::DRAIN_MS_DEFAULT);
    for (name, slow) in [("sign-in-stop-url", "login_url_after_ms"), ("sign-in-stop-exchange", "login_exchange_ms"), ("sign-in-stop-status", "status_signed_in_ms")] {
        let s = Scenario::open(name, Path::new(COMPOSED).join("install"), None, support::settings(), drain).await;
        let config = s.bin.with_file_name("fake-claude.json");
        let mut mode: Value = serde_json::from_slice(&std::fs::read(&config).expect("its mode")).expect("JSON");
        mode[slow] = json!(2_000);
        std::fs::write(&config, mode.to_string()).expect("its mode");
        let (bridge, base) = s.start_signed_out(None);
        s.following().await;
        let said = s.say(json!({ "text": "Hello" }));
        let turn = fragment_bridge::records::turn_id("juniper--k3x9", &s.chat, "chat", said["seq"].as_u64().expect("a seq"));
        let mut cards = 0;
        match slow {
            "login_url_after_ms" => support::until(wait(), "its login, before its URL", || logging_in(&s.bin) == 1).await,
            _ => {
                let card = s.sign_in_card(1).await;
                cards = 1;
                assert_eq!(s.code(&base, &card, SIGN_IN_CODE).await.0, 200);
                // the code in its login (given it once its card's closure
                // posted), then signed in there for the status check's
                let took = || if slow == "login_exchange_ms" { s.bin.with_file_name("login-took-a-code").is_file() } else { s.config_dir.join(".credentials.json").is_file() };
                support::until(wait(), "its login to take the code", took).await;
            }
        }
        s.say(json!({ "kind": "stop", "turn": turn }));
        s.ended(1, "the stopped turn's end").await;
        assert_eq!(s.ends()[0]["outcome"], "stopped", "{slow}: {:?}", s.ends());
        support::until(10_000, "no login left", || logging_in(&s.bin) == 0).await;

        // the next message is the first Claude Code hears
        s.say(json!({ "text": "Again" }));
        if slow != "status_signed_in_ms" {
            let card = s.sign_in_card(cards + 1).await;
            assert_ne!(card["turn"], json!(turn));
            assert_eq!(s.code(&base, &card, SIGN_IN_CODE).await.0, 200);
        }
        s.ended(2, "the next turn's end").await;
        let heard = s.heard();
        assert!(heard.len() == 1 && heard[0].contains("Again") && !heard[0].contains("Hello"), "{slow}: Claude Code heard {heard:?}");
        assert_eq!(s.replies().len(), 1, "{slow}: one answer, the next message's");
        bridge.stop().await;
        s.done();
    }
}

/// How many of this scenario's `claude auth login`s run now.
fn logging_in(bin: &Path) -> usize {
    let mut login = bin.as_os_str().as_encoded_bytes().to_vec();
    login.extend_from_slice(b"\0auth\0login\0");
    std::fs::read_dir("/proc").map(|d| d.filter_map(Result::ok).filter_map(|e| std::fs::read(e.path().join("cmdline")).ok()).filter(|c| *c == login).count()).unwrap_or(0)
}

/// Goal (Paul, 2026-11-02): each Claude agent's sessions run on the model
/// and effort its `agent.json` asks for (`claude.model`, `claude.effort`),
/// passed as Claude Code's own `--model` and `--effort`; its model else the
/// runtime's (`BRIDGE_CLAUDE_MODEL`), its effort else none. Method: the
/// runtime driven directly, each turn's agent as the driver last read it,
/// and the arguments each `claude` process started with. Replay: the same
/// settings again, the same process answers. Changed: the next turn stops
/// the process its session idles in and resumes the session with the new
/// flags; back to none, neither flag of the agent's. (Invalid values never
/// reach a flag: runtime::tests, `ClaudeSettings::of`.)
#[tokio::test]
async fn an_agents_model_and_effort_are_its_sessions_flags() {
    use fragment_bridge::runtime::{Agent, ClaudeSettings, Command, Event, Runtime, RuntimeIo, TurnStart};
    let dir = support::dir("claude-flags");
    let bin = dir.join("bin/claude");
    std::fs::create_dir_all(bin.parent().expect("its bin")).expect("its bin");
    std::fs::copy(env!("CARGO_BIN_EXE_fake-claude"), &bin).expect("fake-claude copied");
    std::fs::write(bin.with_file_name("fake-claude.json"), r#"{"mode":"echo"}"#).expect("its mode");
    let claude = Claude {
        config: ClaudeConfig {
            bin: bin.clone(),
            home: dir.clone(),
            config_dir: dir.join("claude-config"),
            work_dir: dir.join("work"),
            state_dir: dir.join("claude-state"),
            model: Some("claude-haiku-5-5".into()),
            idle: Duration::from_secs(60),
            drain: Duration::from_millis(fragment_bridge::runtime::claude::DRAIN_MS_DEFAULT),
            run_as: None,
            installer: None,
        },
    };
    let (to_runtime, commands) = tokio::sync::mpsc::channel(8);
    let (events, mut from_runtime) = tokio::sync::mpsc::channel(64);
    let (stop, shutdown) = tokio::sync::watch::channel(false);
    let (_hold, held) = tokio::sync::watch::channel(false);
    let running = tokio::spawn(Box::new(claude).run(RuntimeIo { commands, events, shutdown, held, unquiet: Arc::new(std::sync::atomic::AtomicUsize::new(0)) }));
    let settings = |model: Option<&str>, effort: Option<&str>| ClaudeSettings { model: model.map(str::to_string), effort: effort.map(str::to_string) };
    let mut replies = Vec::new();
    for (n, claude) in [settings(Some("haiku"), Some("low")), settings(Some("haiku"), Some("low")), settings(None, Some("high")), settings(None, None)].into_iter().enumerate() {
        let agent = Agent { fragment: "juniper--k3x9".into(), identity: "npub1juniper".into(), name: "juniper".into(), owner: "npub1paul".into(), credentials: vec![], key: None, runtime: Some("claude".into()), claude };
        let id = format!("t{n}");
        let ts = TurnStart {
            turn: id.clone(),
            agent,
            fragment: "talk--k3x9".into(),
            chat_name: "talk".into(),
            seq: n as u64 + 1,
            asker: "npub1paul".into(),
            asker_name: "paul".into(),
            text: format!("message {n}"),
            attachments: vec![],
            attachments_in: None,
            late: None,
            files: vec![],
            routine: false,
            claim_seq: None,
            note: None,
            command: false,
            reply_to: None,
            quote: None,
            simplex: false,
            continues: None,
            age: None,
            disk: None,
            room: None,
            place: None,
            door: None,
        };
        to_runtime.send(Command::Start(Box::new(ts))).await.expect("the runtime runs");
        // bounded by `wait()`: its events until its end
        let ended = tokio::time::timeout(Duration::from_millis(wait()), async {
            while let Some(e) = from_runtime.recv().await {
                match e {
                    Event::Reply { turn, text, .. } if turn == id => replies.push(text),
                    Event::End { turn, outcome } if turn == id => return Some(outcome),
                    _ => {}
                }
            }
            None
        })
        .await;
        assert!(matches!(ended, Ok(Some(fragment_bridge::records::Outcome::Idle))), "turn {n}: {ended:?}");
    }
    let _ = stop.send(true);
    drop(to_runtime);
    let _ = running.await;

    // each process's arguments, as it started
    let heard = std::fs::read_to_string(bin.with_file_name("heard.jsonl")).unwrap_or_default();
    let started: Vec<Vec<String>> = heard.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter_map(|v| v["args"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())).collect();
    let flag = |args: &[String], f: &str| args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).cloned();
    let flags: Vec<(Option<String>, Option<String>, bool)> = started.iter().map(|a| (flag(a, "--model"), flag(a, "--effort"), a.iter().any(|x| x == "--resume"))).collect();
    assert_eq!(
        flags,
        vec![
            (Some("haiku".into()), Some("low".into()), false),
            // the same settings: the same process answered the second turn
            (Some("claude-haiku-5-5".into()), Some("high".into()), true),
            (Some("claude-haiku-5-5".into()), None, true),
        ],
        "its own model and effort; then the runtime's model and its own effort; then neither of its own, each change a process resuming the session: {started:?}"
    );
    let session = |a: &[String]| flag(a, "--session-id").or_else(|| flag(a, "--resume"));
    assert!(started.iter().all(|a| session(a) == session(&started[0])), "one session throughout: {started:?}");
    assert_eq!(replies.len(), 4, "every turn answered: {replies:?}");
}

/// How many of this scenario's `claude` processes run now (Linux's /proc).
fn running(bin: &Path) -> usize {
    let bin = bin.as_os_str().as_encoded_bytes();
    std::fs::read_dir("/proc")
        .map(|d| d.filter_map(Result::ok).filter_map(|e| std::fs::read(e.path().join("cmdline")).ok()).filter(|c| c.split(|&b| b == 0).next() == Some(bin)).count())
        .unwrap_or(0)
}

/// Goal (FIN-348): a hold (the platform's, before a save) stops a session's
/// idle `claude`, and the bridge answers it only once that has stopped:
/// nothing of it (an update Claude Code makes on its own, among others)
/// writes under /data while the save copies it. After the hold, the chat's
/// next turn resumes its session (the model remembers). Restart: a bridge
/// started while held answers at once, starting no `claude`. Replay: held
/// again, its next idle process stops the same way.
#[tokio::test]
async fn a_hold_stops_an_idle_session_which_resumes_after_it() {
    // composed: a first process that idles on after its turn (a recorded
    // one exits as its recording did), then one resuming its session
    let s = Scenario::composed("hold", support::settings().turn_idle_ms, Duration::from_millis(fragment_bridge::runtime::claude::DRAIN_MS_DEFAULT)).await;
    let bridge = s.start();
    s.following().await;
    s.say(json!({ "text": "Remember the word maple. Reply with exactly: noted" }));
    s.ended(1, "the first turn's end").await;
    assert_eq!(running(&s.bin), 1, "its process idles on, for its next turn");

    support::hold(&s.dir);
    support::until(10_000, "the hold's answer", || support::held(&s.dir)).await;
    assert_eq!(running(&s.bin), 0, "its idle process stopped before the answer");

    // restart, still held: answered at once, no `claude` started
    bridge.stop().await;
    support::hold(&s.dir);
    let bridge = s.start();
    support::until(10_000, "the hold's answer after the restart", || support::held(&s.dir)).await;
    assert_eq!(running(&s.bin), 0);

    // the hold lets go: once the bridge takes its answer back, the runtime
    // has heard it too (the same look, every `HOLD_POLL_MS`)
    std::fs::remove_file(support::hold_path(&s.dir)).expect("the hold");
    support::until(10_000, "the answer taken back", || !support::held(&s.dir)).await;
    s.following().await;
    s.say(json!({ "text": "What word did I ask you to remember? Reply with just that word." }));
    s.ended(2, "the resumed turn's end").await;
    assert!(s.replies().last().is_some_and(|r| r.to_lowercase().contains("maple")), "its session resumed: {:?}", s.replies());

    // replay: held again, its new idle process stops the same way
    assert_eq!(running(&s.bin), 1);
    support::hold(&s.dir);
    support::until(10_000, "the second hold's answer", || support::held(&s.dir)).await;
    assert_eq!(running(&s.bin), 0, "stopped before the answer");
    bridge.stop().await;
    s.done();
}

/// Goal (Alex on #901): its install card answered after its turn is gone
/// (waiting on a card lets the computer sleep: decision 42; a restart ends
/// the turn, and the answer is a fresh turn of its own, cards.rs) is
/// honoured from the answer as that fresh turn carries it (`LateCard`),
/// never its words: Install installs, then does what the card's turn was
/// asked; Not now declines, asking nothing again. Replay: a second answer
/// to the same card (the first wins) installs nothing more and starts no
/// turn.
#[tokio::test]
async fn an_install_card_answered_after_a_restart_is_honoured() {
    let install = Path::new(COMPOSED).join("install");
    let drain = Duration::from_millis(fragment_bridge::runtime::claude::DRAIN_MS_DEFAULT);
    for option in ["install", "not-now"] {
        let name = if option == "install" { "install-late-yes" } else { "install-late-no" };
        let s = Scenario::open(name, install.clone(), None, support::settings(), drain).await;
        let bridge = s.start_uninstalled(&s.installer());
        s.following().await;
        s.say(json!({ "text": "Hello" }));
        let card = s.install_card().await;
        bridge.stop().await;

        // a restart, then its owner's answer to the card they saw
        let bridge = s.start_uninstalled(&s.installer());
        s.following().await;
        s.say(json!({ "kind": "prompt_response", "prompt": "install", "option": option, "agent": "npub1juniper", "turn": card["turn"] }));
        let chat = s.chat.clone();
        let replied = |want: &'static str| {
            let chat = chat.clone();
            move |w: &World| w.bodies(&chat, "chat", "reply").iter().any(|r| r["text"] == want)
        };
        if option == "install" {
            s.fake.until(wait(), "what was asked, done", replied("Hello from Claude")).await;
            assert_eq!(s.installs(), 1, "installed once");
            let steps = s.with(|w| w.bodies(&s.chat, "work", "turn.step"));
            assert!(steps.iter().any(|st| st["args"] == "Anthropic's installer (Claude Code 2.1.316)"), "{steps:?}");
            // replay: a second answer to it, then a message, which runs
            // on Claude Code: the answer started nothing
            s.say(json!({ "kind": "prompt_response", "prompt": "install", "option": "install", "agent": "npub1juniper", "turn": card["turn"] }));
            s.say(json!({ "text": "Again" }));
            s.fake.until(wait(), "the next message's answer", replied("Still here")).await;
            assert_eq!(s.installs(), 1, "never twice");
            assert_eq!(s.replies(), vec!["Hello from Claude".to_string(), "Still here".to_string()], "one turn of the answer, one of the message");
        } else {
            s.fake.until(wait(), "its decline", replied(fragment_bridge::runtime::claude::NOT_NOW)).await;
            assert_eq!(s.installs(), 0, "nothing installed");
        }
        assert_eq!(s.with(|w| w.bodies(&s.chat, "work", "turn.prompt").len()), 1, "{option}: asked once, never again");
        bridge.stop().await;
        s.done();
    }
}

/// Goal (FIN-258): Not now installs nothing: the turn says so, and ends.
/// Invalid: an installer that fails says why, in its own last words, and
/// the turn ends there; a Stop while it runs stops the turn and kills the
/// installer's whole process group.
#[tokio::test]
async fn not_now_installs_nothing_and_a_failed_or_stopped_install_says_so() {
    let install = Path::new(COMPOSED).join("install");
    let settings = support::settings();
    let drain = Duration::from_millis(fragment_bridge::runtime::claude::DRAIN_MS_DEFAULT);

    // not now
    let s = Scenario::open("install-not-now", install.clone(), None, settings, drain).await;
    let bridge = s.start_uninstalled(&s.installer());
    s.following().await;
    s.say(json!({ "text": "Hello" }));
    s.install_card().await;
    s.say(json!({ "kind": "prompt_response", "prompt": "install", "option": "not-now" }));
    s.ended(1, "the turn's end").await;
    assert_eq!((s.ends()[0]["outcome"].as_str(), s.replies()), (Some("idle"), vec![fragment_bridge::runtime::claude::NOT_NOW.to_string()]));
    assert!(s.installs() == 0 && !s.dir.join("home/.local/bin/claude").exists(), "nothing ran, nothing installed");
    bridge.stop().await;

    // an installer that fails
    let s = Scenario::open("install-fails", install.clone(), None, settings, drain).await;
    let bridge = s.start_uninstalled("echo 'Downloading…'; echo 'curl: (6) Could not resolve host: claude.ai' >&2; exit 6");
    s.following().await;
    s.say(json!({ "text": "Hello" }));
    s.install_card().await;
    s.say(json!({ "kind": "prompt_response", "prompt": "install", "option": "install" }));
    s.ended(1, "the turn's end").await;
    let end = s.ends()[0].clone();
    assert_eq!((end["outcome"].as_str(), end["error"].as_str()), (Some("error"), Some("Claude Code didn't install: Downloading… curl: (6) Could not resolve host: claude.ai")), "{end}");
    bridge.stop().await;

    // stopped while it runs: its whole group goes
    let s = Scenario::open("install-stopped", install, None, settings, drain).await;
    let pid_file = s.dir.join("installer.pid");
    let bridge = s.start_uninstalled(&format!("sleep 30 & echo $! > '{}'; wait", pid_file.display()));
    s.following().await;
    s.say(json!({ "text": "Hello" }));
    s.install_card().await;
    s.say(json!({ "kind": "prompt_response", "prompt": "install", "option": "install" }));
    support::until(wait(), "the installer running", || pid_file.exists()).await;
    // its child, alive while signal 0 reaches it (any Unix's)
    let pid: i32 = std::fs::read_to_string(&pid_file).expect("its pid").trim().parse().expect("a pid");
    // SAFETY: signal 0 sends nothing; it asks whether the process is there
    let sleeping = || unsafe { libc::kill(pid, 0) } == 0;
    assert!(sleeping(), "the installer's child runs");
    let turn = s.with(|w| w.bodies(&s.chat, "work", "turn.start")[0]["turn"].clone());
    s.say(json!({ "kind": "stop", "turn": turn }));
    s.ended(1, "the turn's end").await;
    assert_eq!(s.ends()[0]["outcome"], "stopped");
    support::until(wait(), "the installer's group gone", || !sleeping()).await;
    bridge.stop().await;
    s.done();
}

/// Goal (FIN-348): a turn running when the hold comes runs on, as a Hermes
/// turn does: the hold is answered without waiting for it, and its process
/// stops as it ends, while the hold lasts.
#[tokio::test]
async fn a_turn_running_at_a_hold_runs_on_and_its_process_stops_as_it_ends() {
    let s = Scenario::composed("hold-running", support::settings().turn_idle_ms, Duration::from_millis(fragment_bridge::runtime::claude::DRAIN_MS_DEFAULT)).await;
    let bridge = s.start();
    s.following().await;
    s.say(json!({ "text": "Take your time." }));
    support::until(10_000, "its process", || running(&s.bin) == 1).await;
    support::hold(&s.dir);
    support::until(10_000, "the hold's answer", || support::held(&s.dir)).await;
    assert!(s.ends().is_empty() && running(&s.bin) == 1, "answered while the turn runs on");
    s.ended(1, "the turn's end").await;
    support::until(10_000, "its process stopped as it ended", || running(&s.bin) == 0).await;
    assert_eq!(s.replies(), vec!["done".to_string()]);
    bridge.stop().await;
    s.done();
}

/// Goal: the computer dying while a tool runs (the bridge and `claude`
/// killed whole) cuts the turn, which ends lost. Its call was recorded as
/// asked for when Claude Code said it (phase 4), so the turn is continued
/// once, by the computer, in the same session, told the call may or may
/// not have run; nothing reruns it. (Here the tool's own process outlives
/// the kill, as one may outlive a bridge's crash; recorded, Haiku found it
/// still running and waited for it rather than start a second.)
#[tokio::test]
async fn a_crash_mid_tool_is_told_never_rerun() {
    let s = Scenario::new("crash").await;
    std::fs::write(s.work().join("slow.py"), SLOW).expect("slow.py");
    let bridge = support::start_killable_runtimes(support::config(&s.fake.url(), &s.dir, s.settings), s.runtimes());
    s.following().await;
    s.say(json!({ "text": RUN_SLOW }));
    if recording().is_some() {
        support::until(wait(), "the tool to run", || s.work().join("progress.txt").is_file()).await;
    } else {
        s.fake.until(wait(), "the cut call's intent", |w| !w.bodies(&s.chat, "work", "turn.call").is_empty()).await;
    }
    bridge.kill().await;

    let bridge = s.start();
    s.following().await;
    s.ended(2, "the cut turn's end and its continuation's").await;
    let ends = s.ends();
    assert_eq!((&ends[0]["error"], &ends[1]["outcome"]), (&json!("lost when the computer restarted"), &json!("idle")), "{ends:?}");
    let calls = s.with(|w| w.bodies(&s.chat, "work", "turn.call"));
    assert!(calls.iter().any(|c| c["tool"] == "Bash" && c["args"] == "python3 slow.py"), "the cut call's intent: {calls:?}");
    let heard = s.heard();
    let told = heard.iter().find(|m| m.contains("[your computer] I restarted while you were working")).unwrap_or_else(|| panic!("the continuation: {heard:?}"));
    assert!(told.contains("check before running any again: Bash python3 slow.py"), "told it may or may not have run: {told}");
    let steps = s.with(|w| w.bodies(&s.chat, "work", "turn.step"));
    assert!(steps.iter().all(|st| st["args"] != "python3 slow.py"), "the cut call is never run again: {steps:?}");
    bridge.stop().await;
    s.done();
}

/// Goal: a reply's words reach its chat as the draft growing, newest
/// text at most 4 times a second, the words before a pause among them
/// while it lasts; then the reply, and a Write's call and step show its
/// path alone. Script: 40 words, 20 ms apart, a 700 ms pause after the
/// 30th; then the reply, a Write of a 10 KB file, and the last words.
#[tokio::test]
async fn a_replys_words_stream_as_its_draft_and_a_write_shows_its_path() {
    let s = Scenario::composed("drafts", 5_000, Duration::from_secs(5)).await;
    let bridge = s.start();
    s.following().await;
    let t0 = std::time::Instant::now();
    s.say(json!({ "text": "Write the notes" }));
    s.ended(1, "the turn's end").await;
    let took = t0.elapsed();
    let words: Vec<String> = (0..40).map(|i| format!("word{i} ")).collect();
    let (text, paused) = (words.concat(), words[..30].concat());
    assert_eq!(s.replies(), vec![text.clone(), "Saved the notes.".to_string()]);
    let drafts: Vec<String> = s.with(|w| w.drafts.iter().filter_map(|(_, _, _, t)| t.clone()).collect());
    assert!(!drafts.is_empty() && drafts.windows(2).all(|d| d[1].starts_with(&d[0])) && drafts.iter().all(|d| text.starts_with(d.as_str())), "each draft the words so far: {drafts:?}");
    assert!(drafts.contains(&paused), "the words before the pause are the draft while it lasts: {drafts:?}");
    let most = usize::try_from(took.as_millis() / u128::from(fragment_bridge::limits::DRAFT_INTERVAL_MS)).unwrap() + 2;
    assert!(drafts.len() <= most, "at most 4 drafts a second: {} in {took:?}", drafts.len());
    let calls = s.with(|w| w.bodies(&s.chat, "work", "turn.call"));
    assert_eq!(calls.iter().map(|c| (c["tool"].clone(), c["args"].clone(), c["category"].clone())).collect::<Vec<_>>(), vec![(json!("Write"), json!("/data/work/notes.md"), json!("write"))], "{calls:?}");
    let steps = s.with(|w| w.bodies(&s.chat, "work", "turn.step"));
    let step: Vec<Value> = steps.iter().map(|b| json!([b["tool"], b["args"], b["category"], b["ok"], b["status"], b["tool_call_id"], b["response"]])).collect();
    assert_eq!(step, vec![json!(["Write", "/data/work/notes.md", "write", true, "completed", "toolu_01write", "msg_01drafts"])], "{steps:?}");
    bridge.stop().await;
    s.done();
}

/// The bridge lets a turn go (here: it went quiet past its bound) while
/// the next message waits, then hands that one at once. Goal: the let-go
/// turn's late output, still to come from its process, is never the next
/// turn's: it says nothing, and the next turn gets its own words and end
/// alone. Script: Claude Code is slow to answer the interrupt (0.5 s, while
/// the next message is handed at once; under the turns' 1.5 s bound, so the
/// next turn's wait on it is no quiet past it), then sends the let-go turn's tool
/// result, words and `result` before it reads the next message (Alex's
/// review of #812).
#[tokio::test]
async fn a_let_go_turns_late_output_is_never_the_next_turns() {
    let s = Scenario::composed("late-output", 1_500, Duration::from_secs(5)).await;
    let bridge = s.start();
    s.following().await;
    s.say(json!({ "text": "Run a long command" }));
    s.say(json!({ "text": "And this, next" }));
    s.ended(2, "both turns' ends").await;
    let ends = s.ends();
    assert_eq!((ends[0]["outcome"].as_str(), ends[0]["error"].as_str()), (Some("error"), Some("the agent stopped answering")), "{ends:?}");
    assert_eq!(ends[1]["outcome"], "idle", "{ends:?}");
    assert_eq!(s.replies(), vec!["The next turn's own answer".to_string()], "the let-go turn's late words are no one's");
    assert!(s.with(|w| w.bodies(&s.chat, "work", "turn.step")).is_empty(), "the let-go turn's tool is no step");
    bridge.stop().await;
    s.done();
}

/// As above, but the interrupt is never answered (a hung process): past
/// `drain` the process is replaced, and the next turn resumes the session
/// in a new one, answering with its own words alone.
#[tokio::test]
async fn a_let_go_turn_whose_interrupt_goes_unanswered_has_its_process_replaced() {
    let s = Scenario::composed("unanswered-interrupt", 1_500, Duration::from_millis(500)).await;
    let bridge = s.start();
    s.following().await;
    s.say(json!({ "text": "Run a long command" }));
    s.say(json!({ "text": "And this, next" }));
    s.ended(2, "both turns' ends").await;
    let ends = s.ends();
    assert_eq!(ends[0]["error"], "the agent stopped answering", "{ends:?}");
    assert_eq!(ends[1]["outcome"], "idle", "{ends:?}");
    assert_eq!(s.replies(), vec!["The next turn's own answer".to_string()]);
    bridge.stop().await;
    s.done();
}

/// Goal (FIN-508, a session per room): a door's rooms are many, each a
/// session, and past `SESSIONS_MAX` of them the least lately used idle one
/// stops for the next, never refusing it. Returning to a room stopped so
/// resumes its own session (its id is derived: `session_id`), its
/// transcript on disk. Method: turns in nine rooms of one chat, one after
/// another, then the first room's again; the session ids `claude` was
/// started with.
#[tokio::test]
async fn past_its_sessions_a_room_stops_an_idle_one_and_resumes_after() {
    use fragment_bridge::runtime::claude::{session_id, SESSIONS_MAX};
    use fragment_bridge::runtime::{Agent, ClaudeSettings, Command, Event, Runtime, RuntimeIo, TurnStart};

    let dir = support::dir("claude-rooms");
    let bin = dir.join("bin/claude");
    std::fs::create_dir_all(bin.parent().expect("its bin")).expect("its bin");
    std::fs::copy(env!("CARGO_BIN_EXE_fake-claude"), &bin).expect("fake-claude copied");
    std::fs::write(bin.with_file_name("fake-claude.json"), r#"{"mode":"echo"}"#).expect("its mode");
    let claude = Claude {
        config: ClaudeConfig {
            bin: bin.clone(),
            home: dir.clone(),
            config_dir: dir.join("claude-config"),
            work_dir: dir.join("work"),
            state_dir: dir.join("claude-state"),
            model: Some("claude-haiku-5-5".into()),
            idle: Duration::from_secs(300),
            drain: Duration::from_millis(fragment_bridge::runtime::claude::DRAIN_MS_DEFAULT),
            run_as: None,
            installer: None,
        },
    };
    let (to_runtime, commands) = tokio::sync::mpsc::channel(16);
    let (events, mut from_runtime) = tokio::sync::mpsc::channel(64);
    let (stop, shutdown) = tokio::sync::watch::channel(false);
    let (_hold, held) = tokio::sync::watch::channel(false);
    let running = tokio::spawn(Box::new(claude).run(RuntimeIo { commands, events, shutdown, held, unquiet: Arc::new(std::sync::atomic::AtomicUsize::new(0)) }));

    let mut rooms: Vec<usize> = (0..=SESSIONS_MAX).collect();
    rooms.push(0);
    for (n, room) in rooms.into_iter().enumerate() {
        let agent = Agent { fragment: "juniper--k3x9".into(), identity: "npub1juniper".into(), name: "juniper".into(), owner: "npub1paul".into(), credentials: vec![], key: None, runtime: Some("claude".into()), claude: ClaudeSettings::default() };
        let id = format!("t{n}");
        let ts = TurnStart {
            turn: id.clone(),
            agent,
            fragment: "slack--k3x9".into(),
            chat_name: "slack".into(),
            seq: n as u64 + 1,
            asker: "slack:U0456".into(),
            asker_name: format!("Maple · Slack · #room-{room}"),
            text: format!("hi room {room}"),
            attachments: vec![],
            attachments_in: None,
            late: None,
            files: vec![],
            routine: false,
            claim_seq: None,
            note: None,
            command: false,
            reply_to: None,
            quote: None,
            simplex: false,
            continues: None,
            age: None,
            disk: None,
            room: Some(format!("C{room:04}")),
            place: None,
            door: None,
        };
        to_runtime.send(Command::Start(Box::new(ts))).await.expect("the runtime runs");
        // bounded by `wait()`: its events until its end
        let ended = tokio::time::timeout(Duration::from_millis(wait()), async {
            while let Some(e) = from_runtime.recv().await {
                if let Event::End { turn, outcome } = e {
                    if turn == id {
                        return Some(outcome);
                    }
                }
            }
            None
        })
        .await;
        assert!(matches!(ended, Ok(Some(fragment_bridge::records::Outcome::Idle))), "turn {n} (room {room}): {ended:?}");
    }
    let _ = stop.send(true);
    drop(to_runtime);
    let _ = running.await;

    let heard = std::fs::read_to_string(bin.with_file_name("heard.jsonl")).expect("what claude was started with");
    let started: Vec<Vec<String>> = heard
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| v["args"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()))
        .collect();
    let flag = |a: &[String], k: &str| a.iter().position(|x| x == k).and_then(|i| a.get(i + 1)).cloned();
    let ids: Vec<String> = started.iter().filter_map(|a| flag(a, "--session-id").or_else(|| flag(a, "--resume"))).collect();
    assert_eq!(ids.len(), SESSIONS_MAX + 2, "a process a room, and the first room's again: {ids:?}");
    assert_eq!(ids.iter().collect::<std::collections::BTreeSet<_>>().len(), SESSIONS_MAX + 1, "a session a room: {ids:?}");
    let first = session_id("juniper--k3x9", "slack--k3x9/C0000", 0);
    assert_eq!((ids[0].as_str(), ids[ids.len() - 1].as_str()), (first.as_str(), first.as_str()), "the first room's own, again");
    assert!(started.last().expect("started").iter().any(|x| x == "--resume"), "resumed: {:?}", started.last());
}

/// Goal: if refreshing the Claude connections catalog fails when a nickname
/// moves from account A to account B (while both remain allowed), `begin`
/// surfaces the error, stops the idle session instead of running with the
/// stale `Work -> A` catalog, and succeeds once a subsequent turn retries
/// with the catalog writable again (`Work -> B`).
#[tokio::test]
async fn failed_catalog_refresh_stops_stale_session_and_recovers_on_retry() {
    use fragment_bridge::records::Outcome;
    use fragment_bridge::runtime::claude::connections_file;
    use fragment_bridge::runtime::{Agent, ClaudeSettings, Command, Credential, Event, Runtime, RuntimeIo, TurnStart, CLAUDE_CONNECTIONS_DIR};

    let dir = support::dir("claude-connections-refresh");
    let bin = dir.join("bin/claude");
    std::fs::create_dir_all(bin.parent().expect("its bin")).expect("its bin");
    std::fs::copy(env!("CARGO_BIN_EXE_fake-claude"), &bin).expect("fake-claude copied");
    std::fs::write(bin.with_file_name("fake-claude.json"), r#"{"mode":"echo"}"#).expect("its mode");
    let config_dir = dir.join("claude-config");
    let claude = Claude {
        config: ClaudeConfig {
            bin: bin.clone(),
            home: dir.clone(),
            config_dir: config_dir.clone(),
            work_dir: dir.join("work"),
            state_dir: dir.join("claude-state"),
            model: Some("claude-haiku-5-5".into()),
            idle: Duration::from_secs(300),
            drain: Duration::from_millis(fragment_bridge::runtime::claude::DRAIN_MS_DEFAULT),
            run_as: None,
            installer: None,
        },
    };
    let (to_runtime, commands) = tokio::sync::mpsc::channel(16);
    let (events, mut from_runtime) = tokio::sync::mpsc::channel(64);
    let (stop, shutdown) = tokio::sync::watch::channel(false);
    let (_hold, held) = tokio::sync::watch::channel(false);
    let running = tokio::spawn(Box::new(claude).run(RuntimeIo { commands, events, shutdown, held, unquiet: Arc::new(std::sync::atomic::AtomicUsize::new(0)) }));

    let tag_a = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let tag_b = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let agent_with = |work_is_b: bool| Agent {
        fragment: "juniper--k3x9".into(),
        identity: "npub1juniper".into(),
        name: "juniper".into(),
        owner: "npub1paul".into(),
        credentials: vec![
            Credential {
                provider: "google".into(),
                kind: "connection".into(),
                env: vec!["GOOGLE_OAUTH_ACCESS_TOKEN".into()],
                placeholder: format!("fcx_google_{tag_a}"),
                hosts: vec!["www.googleapis.com".into()],
                model_base: None,
                account_id: Some("data_a".into()),
                account: Some("a@acme.com".into()),
                nickname: Some(if work_is_b { "Archive" } else { "Work" }.into()),
                default: true,
                access: Some("write".into()),
                granted: vec!["gmail".into()],
            },
            Credential {
                provider: "google".into(),
                kind: "connection".into(),
                env: vec![],
                placeholder: format!("fcx_google_{tag_b}"),
                hosts: vec!["www.googleapis.com".into()],
                model_base: None,
                account_id: Some("data_b".into()),
                account: Some("b@acme.com".into()),
                nickname: Some(if work_is_b { "Work" } else { "Personal" }.into()),
                default: false,
                access: Some("write".into()),
                granted: vec!["gmail".into()],
            },
        ],
        key: None,
        runtime: Some("claude".into()),
        claude: ClaudeSettings::default(),
    };
    let make_turn = |id: &str, seq: u64, text: &str, work_is_b: bool| TurnStart {
        turn: id.into(),
        agent: agent_with(work_is_b),
        fragment: "talk--k3x9".into(),
        chat_name: "talk".into(),
        seq,
        asker: "npub1paul".into(),
        asker_name: "paul".into(),
        text: text.into(),
        attachments: vec![],
        attachments_in: None,
        late: None,
        files: vec![],
        routine: false,
        claim_seq: None,
        note: None,
        command: false,
        reply_to: None,
        quote: None,
        simplex: false,
        continues: None,
        age: None,
        disk: None,
        room: None,
        place: None,
        door: None,
    };
    let run_turn = |ts: TurnStart| {
        let id = ts.turn.clone();
        let to_runtime = to_runtime.clone();
        async move {
            to_runtime.send(Command::Start(Box::new(ts))).await.expect("sent");
            id
        }
    };

    // Turn 1: initial catalog writes Work -> A; process stays idling.
    let id1 = run_turn(make_turn("t1", 1, "first", false)).await;
    let out1 = tokio::time::timeout(Duration::from_millis(wait()), async {
        while let Some(e) = from_runtime.recv().await {
            if let Event::End { turn, outcome } = e {
                if turn == id1 {
                    return Some(outcome);
                }
            }
        }
        None
    })
    .await;
    assert!(matches!(out1, Ok(Some(Outcome::Idle))), "turn 1: {out1:?}");
    let conn_path = connections_file(&config_dir, "juniper--k3x9");
    let cat1: Value = serde_json::from_str(&std::fs::read_to_string(&conn_path).expect("cat1")).expect("json");
    assert_eq!(cat1["providers"]["google"][0]["nickname"], "Work");
    assert_eq!(cat1["providers"]["google"][0]["placeholder"], format!("fcx_google_{tag_a}"));

    // Move nickname "Work" from A to B while forcing catalog replacement to fail
    // (symlinked catalog dir holding the stale Work -> A file).
    let conn_dir = config_dir.join(CLAUDE_CONNECTIONS_DIR);
    let stale_backup = dir.join("stale-backup");
    std::fs::rename(&conn_dir, &stale_backup).expect("moved real dir aside");
    std::os::unix::fs::symlink(&stale_backup, &conn_dir).expect("symlinked stale dir");

    let id2 = run_turn(make_turn("t2", 2, "second-should-fail", true)).await;
    let mut t2_taken_or_replied = false;
    let out2 = tokio::time::timeout(Duration::from_millis(wait()), async {
        while let Some(e) = from_runtime.recv().await {
            match e {
                Event::Taken { turn } | Event::Reply { turn, .. } if turn == id2 => {
                    t2_taken_or_replied = true;
                }
                Event::End { turn, outcome } if turn == id2 => {
                    return Some(outcome);
                }
                _ => {}
            }
        }
        None
    })
    .await;
    assert!(!t2_taken_or_replied, "turn 2 must NOT be taken or replied to against stale Work -> A catalog");
    match out2 {
        Ok(Some(Outcome::Error(msg))) => assert!(msg.contains("connections catalog"), "unexpected error: {msg}"),
        other => panic!("expected connections catalog error on turn 2, got {other:?}"),
    }
    let started_count = || {
        std::fs::read_to_string(bin.with_file_name("heard.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["args"].is_array())
            .count()
    };
    assert_eq!(started_count(), 1, "no new process started during failed refresh");

    // Restore the real catalog directory (still containing stale Work -> A!)
    // and retry Turn 3 with Work -> B: must succeed, spawn a fresh resumed
    // process (proving Turn 2 stopped the idling one), and replace the catalog.
    std::fs::remove_file(&conn_dir).expect("removed symlink");
    std::fs::rename(&stale_backup, &conn_dir).expect("restored real dir");

    let id3 = run_turn(make_turn("t3", 3, "third-retry", true)).await;
    let out3 = tokio::time::timeout(Duration::from_millis(wait()), async {
        while let Some(e) = from_runtime.recv().await {
            if let Event::End { turn, outcome } = e {
                if turn == id3 {
                    return Some(outcome);
                }
            }
        }
        None
    })
    .await;
    assert!(matches!(out3, Ok(Some(Outcome::Idle))), "turn 3 retry: {out3:?}");
    assert_eq!(started_count(), 2, "idle process was stopped on Turn 2 failure and resumed fresh on Turn 3");
    let cat3: Value = serde_json::from_str(&std::fs::read_to_string(&conn_path).expect("cat3")).expect("json");
    assert_eq!(cat3["providers"]["google"][0]["nickname"], "Archive");
    assert_eq!(cat3["providers"]["google"][1]["nickname"], "Work");
    assert_eq!(cat3["providers"]["google"][1]["placeholder"], format!("fcx_google_{tag_b}"));

    let _ = stop.send(true);
    drop(to_runtime);
    let _ = running.await;
}
