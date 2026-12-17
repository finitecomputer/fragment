//! `fake-agy`: Antigravity's ACP wire (`agy acp`), recorded from the real
//! `agy` and replayed, for the bridge's tests of its `antigravity` runtime
//! (tests/antigravity.rs), and the stub image's Antigravity.
//!
//! It reads what to do from `fake-agy.json` beside its own executable
//! (each test copies it into a directory of its own):
//!
//! - `{"mode": "record", "real": <agy>, "home": <HOME>, "out": <dir>}`:
//!   runs the real `agy acp` with `home` its home, one holding nothing of
//!   its person's (`isolated`: its sign-in is in their keyring, which it
//!   finds there), passes every line both ways unchanged, and writes them in
//!   the order they came to `<dir>/<n>.jsonl`, as `{"args"}`, then `{"in"}`
//!   and `{"out"}` lines, then `{"exit"}`, scrubbed of the machine and the
//!   account (`scrub`; its plan, its commands, its usage and its settings
//!   are passed on and never written). It refuses a turn on any model but
//!   `RECORD_MODEL`.
//! - `{"mode": "replay", "script": <dir>}`: plays `<dir>/<n>.jsonl`, the
//!   next one no process played yet: each `in` waits for the next line of
//!   its input, which must be of the same kind (`kind`; else it exits 3,
//!   saying what it expected); each `out` is written; `sleep_ms` (a
//!   composed script's) pauses; `exit` exits.
//! - `{"mode": "echo"}`: answers each turn `echo: <its words>`, keeping its
//!   sessions in `$HOME/.gemini/fake-sessions/` (so a later process resumes
//!   one, and one gone is refused as the real one refuses it); with
//!   `"resume_refused": <why>`, it refuses every resume and load so.
//!
//! Each line it is given is appended to `heard.jsonl` beside it; each
//! process first appends its arguments there (`{"args": [...]}`).
//!
//! `agy login --no-browser` is a Google sign-in, in any mode, as the real
//! one's (agy 1.5.32): it says Google's sign-in (its `state`
//! `SIGN_IN_STATE`), asks for the code it shows, and takes `SIGN_IN_CODE`
//! (or an address holding it), writing its login in its home; another code
//! it refuses, saying it back (as a login might), and exits 1. `agy login
//! --status` is signed in unless its config says `"signed_out": true` and
//! no sign-in completed; once one did, it takes `status_ms` to say so.

use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

/// The model a recording may run (the cheapest: Paul, 2026-12-15).
const RECORD_MODEL: &str = "gemini-4-hydrogen-low";

/// The code its sign-in takes, and its sign-in's state.
pub const SIGN_IN_CODE: &str = "4/0FAKE-1234";
pub const SIGN_IN_STATE: &str = "fake-state";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args == ["--version"] {
        println!("1.5.32");
        return;
    }
    let exe = std::env::current_exe().and_then(std::fs::canonicalize).expect("its own path");
    let dir = exe.parent().expect("a directory").to_path_buf();
    let cfg: Value = serde_json::from_slice(&std::fs::read(dir.join("fake-agy.json")).expect("fake-agy.json beside it")).expect("JSON");
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()));
    let login_file = home.join(".gemini/antigravity-cli/fake-login");
    if args.first().map(String::as_str) == Some("login") {
        match args.get(1).map(String::as_str) {
            Some("--status") => {
                // `status_ms`: a check that takes its time once signed in here
                if let Some(ms) = cfg["status_ms"].as_u64().filter(|_| login_file.is_file()) {
                    std::thread::sleep(std::time::Duration::from_millis(ms));
                }
                let signed_in = cfg["signed_out"] != true || login_file.is_file();
                println!("{}", if signed_in { "Signed in as someone@example.com (Google OAuth)." } else { "Error: not signed in; run 'agy login' to sign in" });
                std::process::exit(if signed_in { 0 } else { 1 });
            }
            Some("--no-browser") => login(&login_file),
            other => panic!("fake-agy: no `login {other:?}`"),
        }
    }
    heard(&json!({ "args": args }).to_string());
    assert_eq!(args.first().map(String::as_str), Some("acp"), "fake-agy: {args:?}");
    let input = Input { buffered: VecDeque::new() };
    match cfg["mode"].as_str() {
        Some("record") => record(&cfg, &args, input),
        Some("replay") => replay(Path::new(cfg["script"].as_str().expect("script")), input),
        Some("echo") => echo(&cfg, &home, input),
        other => panic!("fake-agy: no mode {other:?}"),
    }
}

/// Its input: what was read ahead, then its stdin.
struct Input {
    buffered: VecDeque<String>,
}

impl Input {
    fn read(&mut self) -> Option<String> {
        let mut line = String::new();
        match std::io::stdin().lock().read_line(&mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(line.trim_end_matches('\n').to_string()),
        }
    }

    /// The next line, read ahead or not, as it is heard.
    fn next(&mut self) -> Option<String> {
        let line = match self.buffered.pop_front() {
            Some(l) => l,
            None => self.read()?,
        };
        heard(&line);
        Some(line)
    }
}

/// A line it was given, appended to `heard.jsonl` beside it.
fn heard(line: &str) {
    let path = std::env::current_exe().expect("its own path").with_file_name("heard.jsonl");
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).expect("heard.jsonl");
    writeln!(f, "{line}").expect("written");
}

fn say(out: &mut std::io::Stdout, v: Value) {
    writeln!(out, "{v}").expect("written");
    out.flush().expect("flushed");
}

/// Its login, as the real `agy login --no-browser`: Google's sign-in, then
/// the code its person pastes.
fn login(login_file: &Path) -> ! {
    let url = format!("https://accounts.google.com/o/oauth2/auth?access_type=offline&client_id=fake.apps.googleusercontent.com&code_challenge=fake&code_challenge_method=S256&prompt=consent&redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback&response_type=code&scope=https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fflexible-api&state={SIGN_IN_STATE}");
    let mut out = std::io::stdout();
    write!(out, "Open this URL in a browser to sign in with Google:\n\n  {url}\n\nPaste the authorization code (or full callback URL) and press Enter: ").expect("written");
    out.flush().expect("flushed");
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line).unwrap_or(0) == 0 {
        eprintln!("Error: login cancelled: no authorization code was entered");
        std::process::exit(1);
    }
    let pasted = line.trim();
    if pasted == SIGN_IN_CODE || pasted.contains(&format!("code={SIGN_IN_CODE}&")) {
        std::fs::create_dir_all(login_file.parent().expect("its folder")).expect("its folder");
        std::fs::write(login_file, b"{}").expect("its login");
        println!("\nSigned in as someone@example.com.");
        std::process::exit(0);
    }
    eprintln!("Error: login failed: invalid authorization code {pasted}");
    std::process::exit(1);
}

/// A scripted Antigravity (the stub image's: images/stub/Dockerfile): each
/// turn answered `echo: <its words>` on Antigravity's own wire, its
/// sessions kept in `home` as files (so a later process resumes one), a
/// cancel answered.
fn echo(cfg: &Value, home: &Path, mut input: Input) {
    let mut out = std::io::stdout();
    let sessions = home.join(".gemini/fake-sessions");
    let mut n = 0u64;
    // bounded by its input: one line per pass
    while let Some(line) = input.next() {
        let v: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
        let id = v["id"].clone();
        let session = v["params"]["sessionId"].as_str().unwrap_or("").to_string();
        let kept = !session.is_empty() && sessions.join(&session).is_file();
        n += 1;
        match v["method"].as_str() {
            Some("initialize") => say(&mut out, json!({ "jsonrpc": "2.0", "id": id, "result": { "protocolVersion": 1, "agentCapabilities": { "loadSession": true }, "agentInfo": { "name": "fake-agy", "version": "1.5.32" }, "authMethods": [] } })),
            Some("session/new") => {
                let made = format!("{:x}-{}-{n}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
                std::fs::create_dir_all(&sessions).expect("its sessions");
                std::fs::write(sessions.join(&made), b"").expect("its session");
                say(&mut out, json!({ "jsonrpc": "2.0", "id": id, "result": { "sessionId": made } }));
            }
            Some("session/resume") | Some("session/load") if cfg["resume_refused"].is_string() => {
                say(&mut out, json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32603, "message": cfg["resume_refused"] } }));
            }
            Some("session/resume") if kept => say(&mut out, json!({ "jsonrpc": "2.0", "id": id, "result": { "sessionId": session } })),
            Some("session/resume") => say(&mut out, json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32603, "message": format!("Failed to read session {session}; retry, or load it with session/load") } })),
            Some("session/load") if kept => say(&mut out, json!({ "jsonrpc": "2.0", "id": id, "result": {} })),
            Some("session/load") => say(&mut out, json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32002, "message": format!("Session not found: {session}") } })),
            Some("session/prompt") => {
                let said = v["params"]["prompt"][0]["text"].as_str().unwrap_or("").to_string();
                say(&mut out, json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": session, "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": format!("echo: {said}") }, "messageId": format!("step-{n}") } } }));
                say(&mut out, json!({ "jsonrpc": "2.0", "id": id, "result": { "stopReason": "end_turn" } }));
            }
            Some(_) if !id.is_null() => say(&mut out, json!({ "jsonrpc": "2.0", "id": id, "result": {} })),
            _ => {}
        }
    }
}

/// The next `<n>.jsonl` in `dir` no process has taken (made empty, so the
/// next process takes the one after).
fn next_file(dir: &Path, taken: &str) -> (usize, PathBuf) {
    std::fs::create_dir_all(dir).expect("its directory");
    // bounded by the recordings a test makes: a handful
    for n in 0.. {
        let marker = dir.join(format!("{n}.{taken}"));
        if std::fs::OpenOptions::new().write(true).create_new(true).open(&marker).is_ok() {
            return (n, dir.join(format!("{n}.jsonl")));
        }
    }
    unreachable!()
}

/// Lines of the account, its plan, its commands, its usage and its
/// settings: passed on, never written (a recording is public).
fn unwritten(v: &Value) -> bool {
    matches!(v["params"]["update"]["sessionUpdate"].as_str(), Some("available_commands_update" | "config_option_update" | "usage_update" | "session_info_update" | "current_mode_update"))
}

/// Whether a recording's home holds nothing its person wrote: no
/// instructions, settings, servers or plugins of theirs reach a recording,
/// which is public. (What Antigravity makes there itself is no one's: its
/// state, its logs, its own empty settings.)
fn isolated(home: &Path) -> bool {
    let g = home.join(".gemini");
    let empty_servers = std::fs::read(g.join("config/mcp_config.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).is_none_or(|v| v["mcpServers"].as_object().is_none_or(serde_json::Map::is_empty));
    empty_servers && ["GEMINI.md", "AGENTS.md", "antigravity-cli/settings.json", "skills", "plugins", "antigravity-cli/plugins"].iter().all(|f| !g.join(f).exists())
}

fn record(cfg: &Value, args: &[String], mut input: Input) {
    let out_dir = Path::new(cfg["out"].as_str().expect("out"));
    let home = Path::new(cfg["home"].as_str().expect("home"));
    if !isolated(home) {
        eprintln!("fake-agy records only in a home with nothing of its person's: {}", home.display());
        std::process::exit(3);
    }
    let (_, path) = next_file(out_dir, "recorded");
    let log = Arc::new(Mutex::new(std::fs::File::create(&path).expect("its recording")));
    let put = |log: &Arc<Mutex<std::fs::File>>, v: Value| {
        let mut f = log.lock().expect("log");
        writeln!(f, "{v}").expect("written");
    };
    put(&log, json!({ "args": args }));
    let mut cmd = Command::new(cfg["real"].as_str().expect("real"));
    // the real agy dies with its recorder, as a computer's processes do
    // SAFETY: prctl is async-signal-safe, and touches only this child.
    #[cfg(target_os = "linux")]
    unsafe {
        std::os::unix::process::CommandExt::pre_exec(&mut cmd, || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) == 0 {
                Ok(())
            } else {
                Err(std::io::Error::last_os_error())
            }
        });
    }
    // its own updates off, so a recording runs the version it names
    let mut child = cmd.args(args).env("HOME", home).env("AGY_CLI_DISABLE_AUTO_UPDATE", "1").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().expect("the real agy starts");
    let mut to = child.stdin.take().expect("piped");
    let from = child.stdout.take().expect("piped");
    let (log_in, log_out) = (log.clone(), log.clone());
    let input = std::thread::spawn(move || {
        let mut model = None::<String>;
        // bounded by its input: ends when the bridge closes it
        while let Some(line) = input.next() {
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            if v["method"] == "session/set_model" {
                model = v["params"]["modelId"].as_str().map(str::to_string);
            }
            if v["method"] == "session/prompt" && model.as_deref() != Some(RECORD_MODEL) {
                eprintln!("fake-agy records only turns on {RECORD_MODEL}: {model:?}");
                std::process::exit(3);
            }
            put(&log_in, json!({ "in": scrub(v) }));
            if writeln!(to, "{line}").and_then(|_| to.flush()).is_err() {
                return;
            }
        }
    });
    let output = std::thread::spawn(move || {
        let mut stdout = std::io::stdout();
        // bounded by the real agy's output
        for line in std::io::BufReader::new(from).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                if !unwritten(&v) {
                    put(&log_out, json!({ "out": scrub(v) }));
                }
            }
            if writeln!(stdout, "{line}").and_then(|_| stdout.flush()).is_err() {
                return;
            }
        }
    });
    let status = child.wait().expect("the real agy ends");
    let _ = output.join();
    put(&log, json!({ "exit": status.code().unwrap_or(1) }));
    drop(input);
    std::process::exit(status.code().unwrap_or(1));
}

/// A recorded line, without the machine or the account it was recorded
/// on: its plan and settings (`_meta`, the models, modes and options a
/// session offers), its client's description, its working directory (where
/// its tools ran) the image's, `/data/work/<agent>`, its home `~`, and its
/// user's name, as a word, `user`.
fn scrub(mut v: Value) -> Value {
    for at in ["result", "params"] {
        if let Some(o) = v.get_mut(at).and_then(Value::as_object_mut) {
            for k in ["_meta", "models", "modes", "configOptions", "clientInfo"] {
                o.remove(k);
            }
            if let Some(c) = o.get_mut("agentCapabilities").and_then(Value::as_object_mut) {
                c.remove("_meta");
            }
        }
    }
    let mut text = v.to_string();
    if let Ok(cwd) = std::env::current_dir() {
        let name = cwd.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        text = text.replace(&cwd.to_string_lossy().to_string(), &format!("/data/work/{name}"));
    }
    for home in [std::env::var("HOME").unwrap_or_default(), dirs_home()] {
        if !home.is_empty() {
            text = text.replace(&home, "~");
        }
    }
    let user = Path::new(&dirs_home()).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    if user.len() >= 3 {
        text = whole_word(&text, &user, "user");
    }
    serde_json::from_str(&text).unwrap_or(v)
}

/// Its user's own home, as the system names it (a recording's `HOME` is
/// another).
fn dirs_home() -> String {
    // SAFETY: getpwuid's record is read at once, on this thread
    unsafe {
        let pw = libc::getpwuid(libc::getuid());
        if pw.is_null() || (*pw).pw_dir.is_null() {
            return String::new();
        }
        std::ffi::CStr::from_ptr((*pw).pw_dir).to_string_lossy().into_owned()
    }
}

/// `text` with each `word` that stands alone (no letter, digit, `_` or `-`
/// either side) as `with`.
fn whole_word(text: &str, word: &str, with: &str) -> String {
    let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '-');
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    // bounded by `text`: each pass moves past one match
    while let Some(i) = rest.find(word) {
        let (before, after) = (rest[..i].chars().next_back(), rest[i + word.len()..].chars().next());
        out.push_str(&rest[..i]);
        out.push_str(if part(before) || part(after) { word } else { with });
        rest = &rest[i + word.len()..];
    }
    out.push_str(rest);
    out
}

/// What kind of line a wire message is, as the replay matches them: a
/// request or notification by its method, an answer to one as such.
fn kind(v: &Value) -> String {
    match v["method"].as_str() {
        Some(m) => m.to_string(),
        None if v.get("error").is_some() => "error".into(),
        None => "result".into(),
    }
}

fn replay(script: &Path, mut input: Input) {
    let (n, path) = next_file(script, "played");
    let lines: Vec<Value> = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("fake-agy: {}: {e}", path.display())).lines().map(|l| serde_json::from_str(l).expect("a recorded line")).collect();
    let mut stdout = std::io::stdout();
    for l in &lines {
        if let Some(expected) = l.get("in") {
            let Some(line) = input.next() else { std::process::exit(0) };
            let got: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
            if kind(&got) != kind(expected) {
                eprintln!("fake-agy: recording {n} expected `{}`, got `{}`", kind(expected), kind(&got));
                std::process::exit(3);
            }
        } else if let Some(v) = l.get("out") {
            say(&mut stdout, v.clone());
        } else if let Some(ms) = l.get("sleep_ms").and_then(Value::as_u64) {
            // a composed script's pause: Antigravity slow to answer
            std::thread::sleep(std::time::Duration::from_millis(ms));
        } else if let Some(code) = l.get("exit") {
            std::process::exit(i32::try_from(code.as_i64().unwrap_or(0)).unwrap_or(1));
        }
    }
    // as the real one: on until its input closes
    // bounded by its input
    while input.next().is_some() {}
}
