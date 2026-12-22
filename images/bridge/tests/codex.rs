//! The bridge's `codex` runtime against the fake platform and `fake-codex`
//! replaying Codex's app server wire as the real `codex` spoke it
//! (tests/support/fake_codex.rs; the recordings are tests/codex/<scenario>/).
//! Method: an agent whose `agent.json` names `codex`, a chat, things said
//! there as a person says them, and the chat's records read back. What its
//! runtime shares with Claude Code's (`runtime::cli`: sessions, the install
//! card, holds, the drain, the sessions' bound) is tests/claude.rs's; these
//! are Codex's own wire.
//!
//! To record them again, with the real `codex` signed in with ChatGPT
//! (`gpt-6-luna` alone: the fake refuses any other model), one at a time:
//!
//! ```text
//! FRAGMENT_CODEX_RECORD=$(which codex) cargo test -p fragment-bridge --test codex -- --test-threads 1
//! ```
//!
//! Recording runs in a Codex home of the scenario's own, isolated from
//! its user's instructions, settings, servers and hooks (fake-codex refuses
//! a home with any), whose `auth.json` is a link to their own login
//! (`~/.codex/auth.json`, or `FRAGMENT_CODEX_RECORD_LOGIN`): never a copy,
//! so a token Codex refreshes is theirs still. Its threads stay in that
//! home, gone with the scenario's directory.
//!
//! An interleaving no live run makes on cue (a question card, a turn let go
//! of) is a composed script instead (tests/codex-composed/<scenario>/), and
//! what needs no model (an install, a sign-in, a lost thread) runs on the
//! fake's echo.

mod support;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use fragment_bridge::net::Base;
use fragment_bridge::runtime::codex::{self, Codex, CodexConfig};
use fragment_bridge::runtime::{Runtimes, DEFAULT};
use fragment_bridge::screen::ScreenConfig;
use support::fake::{person, Fake, World};

const RECORDINGS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/codex");
const COMPOSED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/codex-composed");

/// The model the recordings ran (fake-codex refuses any other).
const MODEL: &str = "gpt-6-luna";

/// The code fake-codex's sign-in takes (tests/support/fake_codex.rs).
const SIGN_IN_CODE: &str = "FAKE-1234";

/// The real `codex` to record with, when recording.
fn recording() -> Option<PathBuf> {
    std::env::var_os("FRAGMENT_CODEX_RECORD").map(PathBuf::from)
}

/// A recording's Codex home in `dir`: its person's login linked, nothing
/// else of theirs.
fn recording_home(dir: &Path) -> PathBuf {
    let login = std::env::var_os("FRAGMENT_CODEX_RECORD_LOGIN").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var("HOME").expect("HOME")).join(".codex/auth.json"));
    assert!(login.is_file(), "{}: no Codex login to record with", login.display());
    let home = dir.join("record-home");
    std::fs::create_dir_all(&home).expect("its home");
    std::os::unix::fs::symlink(&login, home.join("auth.json")).expect("its login linked");
    home
}

fn wait() -> u64 {
    if recording().is_some() {
        120_000
    } else {
        8_000
    }
}

struct Scenario {
    name: &'static str,
    fake: Fake,
    chat: String,
    dir: PathBuf,
    bin: PathBuf,
    settings: fragment_bridge::engine::Settings,
}

impl Scenario {
    /// A recorded scenario: recorded again when recording.
    async fn new(name: &'static str) -> Scenario {
        let mode = match recording() {
            Some(real) => {
                let script = Path::new(RECORDINGS).join(name);
                let _ = std::fs::remove_dir_all(&script);
                json!({ "mode": "record", "real": real, "out": script })
            }
            None => json!({ "mode": "replay", "script": Path::new(RECORDINGS).join(name) }),
        };
        Scenario::open(name, mode, support::settings()).await
    }

    /// A composed scenario, its bridge's turns let go of after `turn_idle_ms` quiet.
    async fn composed(name: &'static str, turn_idle_ms: u64) -> Scenario {
        let settings = fragment_bridge::engine::Settings { turn_idle_ms, ..support::settings() };
        Scenario::open(name, json!({ "mode": "replay", "script": Path::new(COMPOSED).join(name) }), settings).await
    }

    /// A scenario on the fake's echo.
    async fn echo(name: &'static str) -> Scenario {
        Scenario::open(name, json!({ "mode": "echo" }), support::settings()).await
    }

    async fn open(name: &'static str, mut mode: Value, settings: fragment_bridge::engine::Settings) -> Scenario {
        let fake = Fake::start("127.0.0.1:0", &["juniper"]).await;
        fake.with(|w| {
            w.put_file("juniper--k3x9", "agent.json", bytes::Bytes::from(r#"{"runtime":"codex"}"#));
        });
        let chat = fake.chat("talk", &["juniper"]);
        let dir = support::dir(&format!("codex-{name}"));
        if mode["mode"] == "replay" {
            // a replay takes each recording once: its markers go
            let script = PathBuf::from(mode["script"].as_str().expect("a script"));
            let copy = dir.join("script");
            std::fs::create_dir_all(&copy).expect("a script dir");
            for e in std::fs::read_dir(&script).unwrap_or_else(|e| panic!("{}: {e}", script.display())) {
                let p = e.expect("an entry").path();
                if p.extension().is_some_and(|x| x == "jsonl") {
                    std::fs::copy(&p, copy.join(p.file_name().expect("a name"))).expect("copied");
                }
            }
            mode["script"] = json!(copy);
        }
        if mode["mode"] == "record" {
            mode["home"] = json!(recording_home(&dir));
        }
        let bin_dir = dir.join("bin");
        std::fs::create_dir_all(&bin_dir).expect("its bin");
        let bin = bin_dir.join("codex");
        std::fs::copy(env!("CARGO_BIN_EXE_fake-codex"), &bin).expect("fake-codex copied");
        std::fs::write(bin_dir.join("fake-codex.json"), mode.to_string()).expect("its mode");
        Scenario { name, fake, chat, dir, bin, settings }
    }

    /// Its runtimes; with an `installer`, Codex not installed: it puts it in
    /// its person's home (`<dir>/home`), as OpenAI's does.
    fn runtimes(&self, installer: Option<&str>) -> Runtimes {
        let (bin, home) = match installer {
            Some(_) => (self.dir.join("home/.local/bin/codex"), self.dir.join("home")),
            None => (self.bin.clone(), self.dir.clone()),
        };
        let codex = Codex {
            config: CodexConfig {
                bin,
                config_dir: self.config_dir(),
                home,
                work_dir: self.dir.join("work"),
                state_dir: self.dir.join("codex-state"),
                model: Some(MODEL.into()),
                idle: Duration::from_secs(60),
                drain: Duration::from_millis(codex_drain()),
                run_as: None,
                installer: installer.map(str::to_string),
            },
        };
        Runtimes::new().with(DEFAULT, support::script()).with(codex::NAME, Box::new(codex))
    }

    fn config_dir(&self) -> PathBuf {
        self.dir.join("codex-home")
    }

    fn start(&self) -> support::Running {
        support::start_runtimes(support::config(&self.fake.url(), &self.dir, self.settings), self.runtimes(None))
    }

    fn start_with(&self, installer: Option<&str>) -> support::Running {
        support::start_runtimes(support::config(&self.fake.url(), &self.dir, self.settings), self.runtimes(installer))
    }

    /// Its bridge, its screen port listening for a card's answer for the
    /// computer (`on_computer`).
    fn start_screen(&self) -> (support::Running, Base) {
        // bound for the bridge's life, so no other socket takes it first
        let listener = Arc::new(std::net::TcpListener::bind("127.0.0.1:0").expect("a port"));
        let port = listener.local_addr().expect("its port").port();
        let page = self.dir.join("page");
        std::fs::create_dir_all(&page).expect("its page");
        let mut cfg = support::config(&self.fake.url(), &self.dir, self.settings);
        cfg.screen = Some(ScreenConfig { listener, dir: page, screens_file: None, start: None });
        (support::start_runtimes(cfg, self.runtimes(None)), Base::parse(&format!("http://127.0.0.1:{port}")).expect("its base"))
    }

    /// `value` for a card's `option`, as the shell's unseen frame of its
    /// computer's `/answer/` posts it: its status and what it said.
    async fn on_computer(&self, base: &Base, card: &Value, option: &str, value: &str) -> (u16, String) {
        let body = json!({ "turn": card["turn"], "prompt": card["prompt"], "option": option, "value": value }).to_string();
        support::http(base, "POST", "/answer?agent=juniper--k3x9", &[("content-type", "application/json"), ("sec-fetch-site", "same-origin")], body.as_bytes()).await
    }

    /// No record, request or line of the platform's log holds `text`.
    fn kept_nowhere(&self, text: &str) {
        self.with(|w| assert!(!format!("{:?}{:?}", w.log, w.requests).contains(text), "{text} kept"));
    }

    /// fake-codex's config, changed by `f`.
    fn configure(&self, f: impl FnOnce(&mut Value)) {
        let path = self.bin.with_file_name("fake-codex.json");
        let mut mode: Value = serde_json::from_slice(&std::fs::read(&path).expect("its mode")).expect("JSON");
        f(&mut mode);
        std::fs::write(&path, mode.to_string()).expect("its mode");
    }

    /// What OpenAI's installer does, a test's: this scenario's fake-codex,
    /// and its config, in `~/.local/bin`, and a mark that it ran.
    fn installer(&self) -> String {
        format!(
            "mkdir -p \"$HOME/.local/bin\" && cp '{bin}' \"$HOME/.local/bin/codex\" && cp '{mode}' \"$HOME/.local/bin/fake-codex.json\" && echo ran >> '{mark}'",
            bin = self.bin.display(),
            mode = self.bin.with_file_name("fake-codex.json").display(),
            mark = self.dir.join("installer-ran").display()
        )
    }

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

    fn cards(&self) -> Vec<Value> {
        self.with(|w| w.bodies(&self.chat, "work", "turn.prompt"))
    }

    async fn card(&self, n: usize, what: &str) -> Value {
        self.fake.until(wait(), what, |w| w.bodies(&self.chat, "work", "turn.prompt").len() >= n).await;
        self.cards()[n - 1].clone()
    }

    /// Each line Codex's app servers were given, in order (wherever its
    /// binary is: the scenario's, or an install's).
    fn heard(&self) -> Vec<Value> {
        let mut all = Vec::new();
        for bin in [self.bin.clone(), self.dir.join("home/.local/bin/codex")] {
            let heard = std::fs::read_to_string(bin.with_file_name("heard.jsonl")).unwrap_or_default();
            all.extend(heard.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()));
        }
        all
    }

    fn heard_method(&self, method: &str) -> Vec<Value> {
        self.heard().into_iter().filter(|v| v["method"] == method).collect()
    }

    async fn following(&self) {
        self.fake.until(wait(), "the bridge to follow its channels", |w| w.follows() >= 2).await;
    }

    async fn done(&self) {
        eprintln!("codex scenario {} done", self.name);
    }
}

/// How many of this scenario's `codex` processes run now (Linux's /proc).
fn running(bin: &Path) -> usize {
    let bin = bin.as_os_str().as_encoded_bytes();
    std::fs::read_dir("/proc")
        .map(|d| d.filter_map(Result::ok).filter_map(|e| std::fs::read(e.path().join("cmdline")).ok()).filter(|c| c.split(|&b| b == 0).next() == Some(bin)).count())
        .unwrap_or(0)
}

fn codex_drain() -> u64 {
    fragment_bridge::runtime::cli::DRAIN_MS_DEFAULT
}

/// Goal: a message is answered by Codex: its words post as the turn's
/// reply, and the turn ends idle. Its thread is started in the agent's
/// folder, with approvals off and no sandbox, on the runtime's model; and
/// its folder's `AGENTS.md` names it.
#[tokio::test]
async fn a_reply() {
    let s = Scenario::new("reply").await;
    let bridge = s.start();
    s.following().await;
    s.say(json!({ "text": "Reply with exactly the word: hello" }));
    s.ended(1, "the turn's end").await;
    assert!(s.replies().iter().any(|r| r.to_lowercase().contains("hello")), "{:?}", s.replies());
    assert_eq!(s.ends()[0]["outcome"], "idle");
    let start = s.heard_method("thread/start").remove(0);
    assert_eq!((&start["params"]["approvalPolicy"], &start["params"]["sandbox"], &start["params"]["model"]), (&json!("never"), &json!("danger-full-access"), &json!(MODEL)), "{start}");
    assert_eq!(start["params"]["cwd"], json!(s.work()), "{start}");
    assert!(std::fs::read_to_string(s.work().join("AGENTS.md")).expect("its AGENTS.md").contains("You are juniper"));
    let turn = s.heard_method("turn/start").remove(0);
    assert_eq!(turn["params"]["input"][0]["text"], "[paul] Reply with exactly the word: hello", "{turn}");
    bridge.stop().await;
    s.done().await;
}

/// Goal: a tool call is a step: its tool, what it ran, that it completed,
/// and its call's id; its intent recorded before its end, under the turn
/// that asked for it; then the reply.
#[tokio::test]
async fn a_tool_call_is_a_step() {
    let s = Scenario::new("tool").await;
    s.work();
    let bridge = s.start();
    s.following().await;
    s.say(json!({ "text": "Run exactly this shell command: echo fragment-ok — then reply with just: done" }));
    s.ended(1, "the turn's end").await;
    let steps = s.with(|w| w.bodies(&s.chat, "work", "turn.step"));
    let shell = steps.iter().find(|st| st["tool"] == "shell").unwrap_or_else(|| panic!("a shell step: {steps:?}"));
    assert_eq!((shell["args"].as_str(), shell["category"].as_str(), shell["ok"].as_bool(), shell["status"].as_str()), (Some("echo fragment-ok"), Some("shell"), Some(true), Some("completed")), "{shell}");
    let work = s.with(|w| w.records(&s.chat, "work"));
    let kinds: Vec<&str> = work.iter().filter_map(|r| r["body"]["kind"].as_str()).filter(|k| *k == "turn.call" || *k == "turn.step").collect();
    assert_eq!(kinds, ["turn.call", "turn.step"], "its intent, then its end");
    let call = s.with(|w| w.bodies(&s.chat, "work", "turn.call")).remove(0);
    assert_eq!((call["tool"].as_str(), call["args"].as_str(), &call["tool_call_id"]), (Some("shell"), Some("echo fragment-ok"), &shell["tool_call_id"]));
    assert!(call["response"].is_string() && call["response"] == shell["response"], "{call} / {shell}");
    assert!(s.replies().iter().any(|r| r.to_lowercase().contains("done")), "{:?}", s.replies());
    assert_eq!(s.ends()[0]["outcome"], "idle");
    bridge.stop().await;
    s.done().await;
}

const SLOW: &str = "import time\nfor i in range(25):\n    open('progress.txt', 'a').write(f'{i}\\n')\n    time.sleep(1)\nopen('marker.txt', 'w').write('landed')\n";

/// Goal: Stop is Codex's own interrupt: the running tool stops (its script
/// never finishes), the turn ends stopped, and the same thread answers the
/// next message.
#[tokio::test]
async fn stop_interrupts_the_running_tool() {
    let s = Scenario::new("stop").await;
    std::fs::write(s.work().join("slow.py"), SLOW).expect("slow.py");
    let bridge = s.start();
    s.following().await;
    let said = s.say(json!({ "text": "Run exactly this one shell command in the foreground, then say done: python3 slow.py" }));
    let turn = fragment_bridge::records::turn_id("juniper--k3x9", &s.chat, "chat", said["seq"].as_u64().expect("a seq"));
    if recording().is_some() {
        support::until(wait(), "the tool to run", || s.work().join("progress.txt").is_file()).await;
    } else {
        // the turn told Codex (it says no call of a command still running):
        // a Stop before that ends the turn before it begins
        support::until(wait(), "the turn told", || !s.heard_method("turn/start").is_empty()).await;
    }
    s.say(json!({ "kind": "stop", "turn": turn }));
    s.ended(1, "the stopped turn's end").await;
    assert_eq!(s.ends()[0]["outcome"], "stopped");
    assert_eq!(s.heard_method("turn/interrupt").len(), 1, "its own interrupt");
    s.say(json!({ "text": "Reply with exactly the word: ok" }));
    s.ended(2, "the next turn's end").await;
    assert_eq!(s.ends()[1]["outcome"], "idle");
    assert!(s.replies().iter().any(|r| r.to_lowercase().contains("ok")), "{:?}", s.replies());
    assert_eq!(s.heard_method("thread/start").len(), 1, "one thread");
    if recording().is_some() {
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert!(!s.work().join("marker.txt").exists(), "the stopped script never finished");
    }
    bridge.stop().await;
    s.done().await;
}

/// Goal: a chat's thread outlives its process: a bridge started again
/// resumes it (the model remembers), and `/new` starts the next one (it
/// does not).
#[tokio::test]
async fn a_thread_outlives_its_process_and_new_starts_another() {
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
    let (started, resumed) = (s.heard_method("thread/start"), s.heard_method("thread/resume"));
    assert_eq!((started.len(), resumed.len()), (1, 1), "one thread, resumed");

    s.say(json!({ "kind": "command", "command": "new" }));
    s.ended(3, "/new's end").await;
    assert_eq!(s.replies().last().map(String::as_str), Some("Started a new conversation."));
    s.say(json!({ "text": "Did I ask you to remember a word in this conversation? If you don't know of one, reply with exactly: unknown" }));
    s.ended(4, "the new thread's turn's end").await;
    assert!(s.replies().last().is_some_and(|r| r.to_lowercase().contains("unknown")), "{:?}", s.replies());
    assert_eq!(s.heard_method("thread/start").len(), 2, "/new started another");
    bridge.stop().await;
    s.done().await;
}

/// Goal: an agent on Codex whose computer has none asks its person, on a
/// card, to install it; on Install, OpenAI's installer runs into its
/// person's home, the turn says it ran (Codex's version, as `codex
/// --version` says it), and goes on to what was asked. Replay: the next
/// turn asks nothing.
#[tokio::test]
async fn a_turn_asks_to_install_codex_and_runs_once_it_is() {
    let s = Scenario::echo("install").await;
    let bridge = s.start_with(Some(&s.installer()));
    s.following().await;
    s.say(json!({ "text": "Hello" }));
    let card = s.card(1, "the install card").await;
    assert_eq!((card["prompt"].as_str(), card["text"].as_str()), (Some("install"), Some(codex::INSTALL_ASK)));
    assert!(!s.dir.join("home/.local/bin/codex").exists() && s.ends().is_empty(), "nothing installed, the turn waiting");
    s.say(json!({ "kind": "prompt_response", "prompt": "install", "option": "install" }));
    s.ended(1, "the turn's end").await;
    assert_eq!(s.ends()[0]["outcome"], "idle", "{:?}", s.ends());
    let steps = s.with(|w| w.bodies(&s.chat, "work", "turn.step"));
    assert!(steps.iter().any(|st| st["args"] == "OpenAI's installer (Codex 0.177.3)"), "said: {steps:?}");
    assert_eq!(s.replies(), vec!["echo: [paul] Hello".to_string()], "and then what was asked");
    s.say(json!({ "text": "Again" }));
    s.ended(2, "the next turn's end").await;
    assert_eq!(s.cards().len(), 1, "one card");
    bridge.stop().await;
    s.done().await;
}

/// The address a person's browser ends on, signed in on a sign-in card's
/// page: its login's address on this computer (the link's `redirect_uri`),
/// with `code` and the link's own state, as OpenAI sends it back.
fn came_back(card: &Value, code: &str) -> String {
    let text = card["text"].as_str().expect("its words");
    let link = text.split("](").nth(1).and_then(|r| r.split(')').next()).expect("its link");
    let param = |k: &str| link.split(['?', '&']).find_map(|kv| kv.strip_prefix(k).and_then(|r| r.strip_prefix('='))).unwrap_or_else(|| panic!("{k} in {link}"));
    let port = param("redirect_uri").strip_prefix("http%3A%2F%2F127.0.0.1%3A").and_then(|r| r.split("%2F").next()).expect("a port of this computer's");
    format!("http://127.0.0.1:{port}/auth/callback?code={code}&scope=openid+profile+email&state={}", param("state"))
}

/// Goal (Paul, 2026-12-16: "their own plan pays. sign-in, just like with
/// claude"): Codex signed out asks its person, on the turn's card, to sign
/// in with their ChatGPT account, as Claude Code does: the card links
/// OpenAI's sign-in for their own browser, and the address it ends on goes
/// back on the card to the computer alone, and to Codex's login here.
/// Signed in (its login in its own `CODEX_HOME`, no key passing the
/// bridge), the turn says so and goes on; no record holds the address.
/// Invalid: an address of another sign-in is asked again, on the same
/// turn, and so is one that is no address. Replay: signed in, the next
/// turn asks nothing.
#[tokio::test]
async fn a_turn_asks_its_person_to_sign_in_with_chatgpt() {
    let s = Scenario::echo("sign-in").await;
    s.configure(|m| m["signed_out"] = json!(true));
    let (bridge, base) = s.start_screen();
    s.following().await;
    s.say(json!({ "text": "Hello" }));
    let card = s.card(1, "the sign-in card").await;
    let text = card["text"].as_str().expect("its words");
    assert!(text.starts_with("Codex needs you to sign in to your ChatGPT account.") && text.contains("[Open the sign-in](https://auth.openai.com/oauth/authorize?"), "{text}");
    assert_eq!(card["options"], json!([{ "id": "address", "label": "Paste the address", "words": true, "computer": true }]));
    assert!(s.ends().is_empty() && s.replies().is_empty(), "the turn waits");
    assert_eq!(running(&s.bin), 1, "its login waits for the address");

    // invalid: another sign-in's (its state not this one's), asked again
    let other = came_back(&card, SIGN_IN_CODE).replace("state=fake-state", "state=another-sign-in");
    assert_eq!(s.on_computer(&base, &card, "address", &other).await.0, 200);
    let again = s.card(2, "the sign-in asked again").await;
    assert!(again["text"].as_str().is_some_and(|t| t.starts_with("That address didn't work.")), "{again}");
    assert_eq!(again["turn"], card["turn"]);
    // invalid: no address of a sign-in's at all, asked again
    assert_eq!(s.on_computer(&base, &again, "address", "it said I'm signed in").await.0, 200);
    let third = s.card(3, "the sign-in asked a third time").await;
    assert_eq!(third["turn"], card["turn"]);

    assert_eq!(s.on_computer(&base, &third, "address", &came_back(&third, SIGN_IN_CODE)).await.0, 200);
    s.ended(1, "the turn's end").await;
    assert_eq!(s.ends()[0]["outcome"], "idle", "{:?}", s.ends());
    let steps = s.with(|w| w.bodies(&s.chat, "work", "turn.step"));
    assert!(steps.iter().any(|st| st["args"] == "Signed in to ChatGPT"), "said: {steps:?}");
    assert_eq!(s.replies(), vec!["echo: [paul] Hello".to_string()]);
    assert!(s.config_dir().join("auth.json").is_file(), "signed in where its sessions read it");
    s.kept_nowhere(SIGN_IN_CODE);
    s.kept_nowhere("another-sign-in");
    s.kept_nowhere("it said I'm signed in");

    // replay: signed in, the next turn asks nothing
    s.say(json!({ "text": "Again" }));
    s.ended(2, "the next turn's end").await;
    assert_eq!(s.cards().len(), 3, "three cards, all the first turn's");

    // a code OpenAI refuses: the sign-in ends, saying why
    s.say(json!({ "kind": "command", "command": "new" }));
    s.ended(3, "/new's end").await;
    std::fs::remove_file(s.config_dir().join("auth.json")).expect("signed out again");
    s.say(json!({ "text": "Once more" }));
    let card = s.card(4, "the next sign-in card").await;
    assert_eq!(s.on_computer(&base, &card, "address", &came_back(&card, "a-code-refused")).await.0, 200);
    s.ended(4, "the refused sign-in's end").await;
    assert_eq!((s.ends()[3]["outcome"].as_str(), s.ends()[3]["error"].as_str()), (Some("error"), Some("Codex didn't sign in: Token exchange failed")));
    support::until(wait(), "its sign-in's process ended", || running(&s.bin) == 0).await;

    // Stop while the card waits: the turn ends stopped, its login's process ended
    let said = s.say(json!({ "text": "And again" }));
    let turn = fragment_bridge::records::turn_id("juniper--k3x9", &s.chat, "chat", said["seq"].as_u64().expect("a seq"));
    s.card(5, "the last sign-in card").await;
    s.say(json!({ "kind": "stop", "turn": turn }));
    s.ended(5, "the stopped sign-in's end").await;
    assert_eq!(s.ends()[4]["outcome"], "stopped", "{:?}", s.ends());
    support::until(wait(), "its sign-in's process ended", || running(&s.bin) == 0).await;
    bridge.stop().await;
    s.done().await;
}

/// Goal: a thread Codex has but won't resume (any refusal but its not
/// having it) is never thrown away: the turn ends saying to send `/new`,
/// before it is told; the chat keeps that thread, which the next turn
/// tries again, and `/new` starts another.
#[tokio::test]
async fn a_thread_codex_refuses_is_kept_and_new_starts_another() {
    let s = Scenario::echo("refused-thread").await;
    let bridge = s.start();
    s.following().await;
    s.say(json!({ "text": "One" }));
    s.ended(1, "the first turn's end").await;
    bridge.stop().await;
    s.configure(|m| m["resume_refused"] = json!("thread is busy in another process"));

    let bridge = s.start();
    s.following().await;
    s.say(json!({ "text": "Two" }));
    s.ended(2, "the refused turn's end").await;
    assert_eq!((s.ends()[1]["outcome"].as_str(), s.ends()[1]["error"].as_str()), (Some("error"), Some("Codex couldn't open this chat's conversation: thread is busy in another process. Send /new to start a new one.")));
    assert!(s.heard_method("turn/start").len() == 1, "the refused turn was never told");
    assert_eq!((s.heard_method("thread/start").len(), s.heard_method("thread/resume").len()), (1, 1), "nothing started anew");

    // replay: kept, the next turn tries it again; and `/new` starts another
    s.say(json!({ "text": "Three" }));
    s.ended(3, "the next refused turn's end").await;
    assert_eq!(s.heard_method("thread/resume").len(), 2, "tried again");
    s.say(json!({ "kind": "command", "command": "new" }));
    s.ended(4, "/new's end").await;
    s.say(json!({ "text": "Four" }));
    s.ended(5, "the new conversation's turn's end").await;
    assert_eq!(s.ends()[4]["outcome"], "idle", "{:?}", s.ends());
    assert_eq!(s.replies().last().map(String::as_str), Some("echo: [paul] Four"));
    assert_eq!(s.heard_method("thread/start").len(), 2, "a new one");
    bridge.stop().await;
    s.done().await;
}

/// Goal: a thread Codex no longer has (its home restored without it, say)
/// is never the turn's end: the turn starts a new one and answers, and
/// the next process resumes that one.
#[tokio::test]
async fn a_thread_codex_no_longer_has_is_started_anew() {
    let s = Scenario::echo("lost-thread").await;
    let bridge = s.start();
    s.following().await;
    s.say(json!({ "text": "One" }));
    s.ended(1, "the first turn's end").await;
    bridge.stop().await;
    std::fs::remove_dir_all(s.config_dir().join("fake-threads")).expect("its threads gone");

    let bridge = s.start();
    s.following().await;
    s.say(json!({ "text": "Two" }));
    s.ended(2, "the second turn's end").await;
    assert_eq!(s.ends()[1]["outcome"], "idle", "{:?}", s.ends());
    assert_eq!(s.replies().last().map(String::as_str), Some("echo: [paul] Two"));
    assert_eq!((s.heard_method("thread/start").len(), s.heard_method("thread/resume").len()), (2, 1), "resumed, refused, started anew");
    bridge.stop().await;

    let bridge = s.start();
    s.following().await;
    s.say(json!({ "text": "Three" }));
    s.ended(3, "the third turn's end").await;
    assert_eq!((s.heard_method("thread/start").len(), s.heard_method("thread/resume").len()), (2, 2), "the new one resumed");
    bridge.stop().await;
    s.done().await;
}

/// Goal: a question Codex asks its person (`item/tool/requestUserInput`)
/// is a card: its question, its options and "Other" in words; the answer
/// goes back as that question's, and the turn goes on with it.
#[tokio::test]
async fn a_question_is_a_card() {
    let s = Scenario::composed("ask", support::settings().turn_idle_ms).await;
    let bridge = s.start();
    s.following().await;
    s.say(json!({ "text": "Ask me" }));
    let card = s.card(1, "the card").await;
    let labels: Vec<&str> = card["options"].as_array().expect("its options").iter().filter_map(|o| o["label"].as_str()).collect();
    assert_eq!((card["text"].as_str(), labels), (Some("Red or blue?"), vec!["Red", "Blue", "Other"]), "{card}");
    s.say(json!({ "kind": "prompt_response", "prompt": card["prompt"], "option": "o1" }));
    s.ended(1, "the turn's end").await;
    assert_eq!(s.ends()[0]["outcome"], "idle", "{:?}", s.ends());
    assert_eq!(s.replies(), vec!["You chose Blue.".to_string()]);
    let answer = s.heard().into_iter().find(|v| v["id"] == "ask-1" && v.get("result").is_some()).expect("its answer");
    assert_eq!(answer["result"], json!({ "answers": { "colour": { "answers": ["Blue"] } } }));
    bridge.stop().await;
    s.done().await;
}

/// Goal: a question Codex asks its person as secret (`isSecret`) is
/// answered on the computer alone, as a sign-in's code: its card's words
/// go to the computer's `/answer`, never in a record, and back to Codex.
#[tokio::test]
async fn a_secret_question_is_answered_on_the_computer_alone() {
    let s = Scenario::composed("ask-secret", support::settings().turn_idle_ms).await;
    let (bridge, base) = s.start_screen();
    s.following().await;
    s.say(json!({ "text": "Deploy it" }));
    let card = s.card(1, "the card").await;
    assert_eq!((card["text"].as_str(), &card["options"]), (Some("What's the deploy token?"), &json!([{ "id": "other", "label": "Your answer", "words": true, "computer": true }])), "{card}");
    assert_eq!(s.on_computer(&base, &card, "other", "tok-very-secret-1234").await.0, 200);
    s.ended(1, "the turn's end").await;
    assert_eq!(s.ends()[0]["outcome"], "idle", "{:?}", s.ends());
    let answer = s.heard().into_iter().find(|v| v["id"] == "ask-1" && v.get("result").is_some()).expect("its answer");
    assert_eq!(answer["result"], json!({ "answers": { "token": { "answers": ["tok-very-secret-1234"] } } }));
    s.kept_nowhere("tok-very-secret-1234");
    bridge.stop().await;
    s.done().await;
}

/// Goal: a turn the bridge let go of (quiet past its bound) ends on its
/// process before the next starts there: Codex's interrupt, its late
/// output dropped until its `turn/completed`, and the next turn's words
/// are its own.
#[tokio::test]
async fn a_let_go_turns_late_output_is_never_the_next_turns() {
    let s = Scenario::composed("late-output", 1_500).await;
    let bridge = s.start();
    s.following().await;
    s.say(json!({ "text": "Run a long command" }));
    s.say(json!({ "text": "And this, next" }));
    s.ended(2, "both turns' ends").await;
    let ends = s.ends();
    assert_eq!((ends[0]["outcome"].as_str(), ends[0]["error"].as_str()), (Some("error"), Some("the agent stopped answering")), "{ends:?}");
    assert_eq!(ends[1]["outcome"], "idle", "{ends:?}");
    assert_eq!(s.replies(), vec!["The next turn's own words.".to_string()], "nothing of the let-go turn's");
    assert!(s.with(|w| w.bodies(&s.chat, "work", "turn.step")).is_empty(), "the let-go turn's tool is no step");
    assert_eq!(s.heard_method("turn/interrupt").len(), 1, "its own interrupt");
    bridge.stop().await;
    s.done().await;
}
