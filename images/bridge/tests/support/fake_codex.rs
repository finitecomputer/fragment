//! `fake-codex`: Codex's app server wire (`codex app-server`), recorded from
//! the real `codex` and replayed, for the bridge's tests of its `codex`
//! runtime (tests/codex.rs), and the stub image's Codex.
//!
//! It reads what to do from `fake-codex.json` beside its own executable
//! (each test copies it into a directory of its own):
//!
//! - `{"mode": "record", "real": <codex>, "home": <CODEX_HOME>, "out":
//!   <dir>}`: runs the real `codex app-server` in `home`, a Codex home with
//!   its person's login and nothing else of theirs (`isolated`), reading
//!   no instructions above its working folder (a test's folder sits in
//!   this repository, whose own `AGENTS.md` is no agent's), passes
//!   every line both ways unchanged, and writes them in the order they came
//!   to `<dir>/<n>.jsonl`, as `{"args"}`, then `{"in"}` and `{"out"}` lines,
//!   then `{"exit"}`, scrubbed of the machine and the account (`scrub`;
//!   lines of the account, its plan, its servers and its hooks are passed
//!   on and never written). It refuses a thread on any model but
//!   `RECORD_MODEL`.
//! - `{"mode": "replay", "script": <dir>}`: plays `<dir>/<n>.jsonl`, the
//!   next one no process played yet: each `in` waits for the next line of
//!   its input, which must be of the same kind (`kind`; else it exits 3,
//!   saying what it expected); each `out` is written; `sleep_ms` (a
//!   composed script's) pauses; `exit` exits.
//! - `{"mode": "echo"}`: answers each turn `echo: <its words>`, keeping its
//!   threads in `$CODEX_HOME/fake-threads/` (so a later process resumes
//!   one, and one gone is refused as the real one refuses it); with
//!   `"resume_refused": <why>`, it refuses every resume so.
//!
//! Each line it is given is appended to `heard.jsonl` beside it; each
//! process first appends its arguments there (`{"args": [...]}`).
//!
//! An app server whose first request is `account/login/start` is a
//! ChatGPT sign-in in a browser, in any mode, as the real one's (codex
//! 0.177.3, `codex-rs/login/src/server.rs`): its login listens on this
//! computer (`127.0.0.1`, a port of its own), and its address (`authUrl`)
//! goes back there (`redirect_uri`) with its `state`, `SIGN_IN_STATE`. Its
//! login takes `/auth/callback?code=SIGN_IN_CODE&state=SIGN_IN_STATE`,
//! writing `$CODEX_HOME/auth.json`, and sends the browser on to its own
//! page (302, `/success?id_token=…`), where its sign-in completes. Another
//! state it refuses (400, "State mismatch") and waits on; another code
//! fails the sign-in (200, its error page, and its completion says so), as
//! a code OpenAI refused. `codex login status` is signed in unless its
//! config says `"signed_out": true` and no sign-in completed.

use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

/// The model a recording may run (the cheapest: Paul, 2026-12-15).
const RECORD_MODEL: &str = "gpt-6-luna";

/// The code its sign-in takes, and its sign-in's state.
pub const SIGN_IN_CODE: &str = "FAKE-1234";
pub const SIGN_IN_STATE: &str = "fake-state";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args == ["--version"] {
        println!("codex-cli 0.177.3");
        return;
    }
    let exe = std::env::current_exe().and_then(std::fs::canonicalize).expect("its own path");
    let dir = exe.parent().expect("a directory").to_path_buf();
    let cfg: Value = serde_json::from_slice(&std::fs::read(dir.join("fake-codex.json")).expect("fake-codex.json beside it")).expect("JSON");
    let home = PathBuf::from(std::env::var("CODEX_HOME").unwrap_or_else(|_| ".codex".into()));
    if args.first().map(String::as_str) == Some("login") {
        assert_eq!(args.get(1).map(String::as_str), Some("status"), "fake-codex: only `login status`");
        let signed_in = cfg["signed_out"] != true || home.join("auth.json").is_file();
        println!("{}", if signed_in { "Logged in using ChatGPT" } else { "Not logged in" });
        std::process::exit(if signed_in { 0 } else { 1 });
    }
    heard(&json!({ "args": args }).to_string());
    assert_eq!(args.first().map(String::as_str), Some("app-server"), "fake-codex: {args:?}");
    // what it was told before its first request of its own: a sign-in's or a session's
    let mut input = Input { buffered: VecDeque::new() };
    // bounded by its input: a handshake is two lines
    loop {
        let Some(line) = input.read() else { return };
        let v: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
        input.buffered.push_back(line);
        match v["method"].as_str() {
            Some("initialize" | "initialized") => continue,
            Some("account/login/start") => return login(&home, input),
            _ => break,
        }
    }
    match cfg["mode"].as_str() {
        Some("record") => record(&cfg, &args, input),
        Some("replay") => replay(Path::new(cfg["script"].as_str().expect("script")), input),
        Some("echo") => echo(&cfg, &home, input),
        other => panic!("fake-codex: no mode {other:?}"),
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

fn say(out: &Mutex<std::io::Stdout>, v: Value) {
    let mut o = out.lock().expect("stdout");
    writeln!(o, "{v}").expect("written");
    o.flush().expect("flushed");
}

/// A sign-in's app server: its address, and its login listening for its
/// person's browser to come back.
fn login(home: &Path, mut input: Input) {
    let out = Arc::new(Mutex::new(std::io::stdout()));
    // bounded by its input
    while let Some(line) = input.next() {
        let v: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
        match v["method"].as_str() {
            Some("initialize") => say(&out, json!({ "id": v["id"], "result": { "userAgent": "fake-codex/0.177.3", "platformFamily": "unix", "platformOs": "linux" } })),
            Some("account/login/start") => {
                assert_eq!(v["params"]["type"], "chatgpt", "fake-codex: a sign-in in a browser");
                let server = std::net::TcpListener::bind("127.0.0.1:0").expect("its login's port");
                let port = server.local_addr().expect("its port").port();
                let url = format!("https://auth.openai.com/oauth/authorize?response_type=code&client_id=app_fake&redirect_uri=http%3A%2F%2F127.0.0.1%3A{port}%2Fauth%2Fcallback&scope=openid%20profile%20email&code_challenge=fake&code_challenge_method=S256&state={SIGN_IN_STATE}&originator=codex_cli_rs");
                say(&out, json!({ "id": v["id"], "result": { "type": "chatgpt", "loginId": "fake-login", "authUrl": url } }));
                let (out, home) = (out.clone(), home.to_path_buf());
                std::thread::spawn(move || callbacks(&server, port, &home, &out));
            }
            _ => {}
        }
    }
}

/// Its login: each request of a browser's answered, until its own page
/// (or a code refused) ends it.
fn callbacks(server: &std::net::TcpListener, port: u16, home: &Path, out: &Mutex<std::io::Stdout>) {
    // bounded by its sign-in: it ends at its own page, or a code refused
    for conn in server.incoming() {
        let Ok(conn) = conn else { continue };
        let mut reader = std::io::BufReader::new(&conn);
        let mut request = String::new();
        let _ = reader.read_line(&mut request);
        // the rest of its request read, so its answer is never cut short
        let mut header = String::new();
        while reader.read_line(&mut header).is_ok_and(|n| n > 2) {
            header.clear();
        }
        let target = request.split_whitespace().nth(1).unwrap_or("");
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let param = |k: &str| query.split('&').find_map(|kv| kv.strip_prefix(k).and_then(|r| r.strip_prefix('=')));
        let answer = |status: &str, headers: &str, body: &str| {
            let _ = (&conn).write_all(format!("HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
        };
        match path {
            "/auth/callback" if param("state") != Some(SIGN_IN_STATE) => answer("400 Bad Request", "", "State mismatch"),
            "/auth/callback" if param("code") == Some(SIGN_IN_CODE) => {
                std::fs::create_dir_all(home).expect("its home");
                std::fs::write(home.join("auth.json"), b"{}").expect("its login");
                answer("302 Found", &format!("Location: http://127.0.0.1:{port}/success?id_token=fake.id.token&needs_setup=false\r\n"), "");
            }
            "/auth/callback" => {
                answer("200 OK", "", "Token exchange failed");
                say(out, json!({ "method": "account/login/completed", "params": { "loginId": "fake-login", "success": false, "error": "Token exchange failed" } }));
                return;
            }
            "/success" => {
                answer("200 OK", "", "Signed in to Codex");
                say(out, json!({ "method": "account/login/completed", "params": { "loginId": "fake-login", "success": true, "error": null } }));
                return;
            }
            _ => answer("404 Not Found", "", "Not Found"),
        }
    }
}

/// A scripted Codex (the stub image's: images/stub/Dockerfile): each turn
/// answered `echo: <its words>` on Codex's own wire, its threads kept in
/// `home` as files (so a later process resumes one), an interrupt answered.
fn echo(cfg: &Value, home: &Path, mut input: Input) {
    let out = Mutex::new(std::io::stdout());
    let threads = home.join("fake-threads");
    let mut n = 0u64;
    // bounded by its input: one line per pass
    while let Some(line) = input.next() {
        let v: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
        let id = v["id"].clone();
        n += 1;
        match v["method"].as_str() {
            Some("initialize") => say(&out, json!({ "id": id, "result": { "userAgent": "fake-codex/0.177.3", "platformFamily": "unix", "platformOs": "linux" } })),
            Some("thread/start") => {
                let thread = format!("{:x}-{}-{n}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
                std::fs::create_dir_all(&threads).expect("its threads");
                std::fs::write(threads.join(&thread), b"").expect("its thread");
                say(&out, json!({ "id": id, "result": { "thread": { "id": thread } } }));
            }
            Some("thread/resume") => {
                let thread = v["params"]["threadId"].as_str().unwrap_or("");
                if let Some(why) = cfg["resume_refused"].as_str() {
                    say(&out, json!({ "id": id, "error": { "code": -32600, "message": why } }));
                } else if !thread.is_empty() && threads.join(thread).is_file() {
                    say(&out, json!({ "id": id, "result": { "thread": { "id": thread } } }));
                } else {
                    say(&out, json!({ "id": id, "error": { "code": -32600, "message": format!("no rollout found for thread id {thread}") } }));
                }
            }
            Some("turn/start") => {
                let (thread, turn) = (v["params"]["threadId"].clone(), format!("turn-{n}"));
                let said = v["params"]["input"][0]["text"].as_str().unwrap_or("").to_string();
                let text = format!("echo: {said}");
                say(&out, json!({ "id": id, "result": { "turn": { "id": turn, "status": "inProgress", "items": [] } } }));
                say(&out, json!({ "method": "turn/started", "params": { "threadId": thread, "turn": { "id": turn, "status": "inProgress", "items": [] } } }));
                let item = json!({ "type": "agentMessage", "id": format!("msg-{n}"), "text": text, "phase": "final_answer" });
                say(&out, json!({ "method": "item/started", "params": { "threadId": thread, "turnId": turn, "item": { "type": "agentMessage", "id": format!("msg-{n}"), "text": "" } } }));
                say(&out, json!({ "method": "item/agentMessage/delta", "params": { "threadId": thread, "turnId": turn, "itemId": format!("msg-{n}"), "delta": text } }));
                say(&out, json!({ "method": "item/completed", "params": { "threadId": thread, "turnId": turn, "item": item } }));
                say(&out, json!({ "method": "turn/completed", "params": { "threadId": thread, "turn": { "id": turn, "status": "completed", "items": [], "error": null } } }));
            }
            Some(_) if !id.is_null() => say(&out, json!({ "id": id, "result": {} })),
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

/// Lines of the account, its plan, its servers, hooks and settings: passed
/// on, never written (a recording is public).
fn unwritten(v: &Value) -> bool {
    let m = v["method"].as_str().unwrap_or("");
    m.starts_with("account/")
        || m.starts_with("mcpServer/")
        || m.starts_with("hook/")
        || m.starts_with("remoteControl/")
        || m.starts_with("app/")
        || matches!(m, "skills/changed" | "thread/tokenUsage/updated" | "thread/settings/updated" | "warning" | "configWarning" | "deprecationNotice" | "guardianWarning")
        || v["params"]["item"]["type"] == "hookPrompt"
}

/// Whether a recording's Codex home holds nothing its person wrote but
/// their login: no instructions, settings, servers or hooks of theirs
/// reach a recording, which is public. (What Codex makes there itself is
/// no one's: its state, its skills' folder, and the folders it trusts in
/// its `config.toml`.)
fn isolated(home: &Path) -> bool {
    let config = std::fs::read_to_string(home.join("config.toml")).unwrap_or_default();
    let trusts_alone = config.lines().map(str::trim).all(|l| l.is_empty() || (l.starts_with("[projects.") && l.ends_with(']')) || l.starts_with("trust_level = "));
    trusts_alone && ["AGENTS.md", "AGENTS.override.md", "hooks.json"].iter().all(|f| !home.join(f).exists())
}

fn record(cfg: &Value, args: &[String], mut input: Input) {
    let out_dir = Path::new(cfg["out"].as_str().expect("out"));
    let home = Path::new(cfg["home"].as_str().expect("home"));
    if !isolated(home) {
        eprintln!("fake-codex records only in a Codex home with nothing but a login: {}", home.display());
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
    // the real codex dies with its recorder, as a computer's processes do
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
    // its instructions are its working folder's alone, as on a computer:
    // none from the repository a test's folder sits in
    let mut child = cmd.args(["-c", "project_root_markers=[]"]).args(args).env("CODEX_HOME", home).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().expect("the real codex starts");
    let mut to = child.stdin.take().expect("piped");
    let from = child.stdout.take().expect("piped");
    let (log_in, log_out) = (log.clone(), log.clone());
    let input = std::thread::spawn(move || {
        // bounded by its input: ends when the bridge closes it
        while let Some(line) = input.next() {
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            if matches!(v["method"].as_str(), Some("thread/start" | "thread/resume")) && v["params"]["model"] != RECORD_MODEL {
                eprintln!("fake-codex records only threads on {RECORD_MODEL}: {line}");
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
        // bounded by the real codex's output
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
    let status = child.wait().expect("the real codex ends");
    let _ = output.join();
    put(&log, json!({ "exit": status.code().unwrap_or(1) }));
    drop(input);
    std::process::exit(status.code().unwrap_or(1));
}

/// A recorded line, without the machine or the account it was recorded
/// on: its client's and the server's own descriptions, a thread's file and
/// instructions' paths, a turn's items (each said on its own line before),
/// its working directory (where its tools ran) the image's,
/// `/data/work/<agent>`, its home `~`, and its user's name, as a word,
/// `user`.
fn scrub(mut v: Value) -> Value {
    for at in ["result", "params"] {
        if let Some(o) = v[at].as_object_mut() {
            for k in ["userAgent", "codexHome", "instructionSources", "runtimeWorkspaceRoots"] {
                o.remove(k);
            }
            if let Some(t) = o.get_mut("thread").and_then(Value::as_object_mut) {
                for k in ["path", "environments", "gitInfo", "originator"] {
                    t.remove(k);
                }
            }
            if let Some(t) = o.get_mut("turn").and_then(Value::as_object_mut) {
                t.insert("items".into(), json!([]));
            }
        }
    }
    let mut text = v.to_string();
    if let Ok(cwd) = std::env::current_dir() {
        let name = cwd.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        text = text.replace(&cwd.to_string_lossy().to_string(), &format!("/data/work/{name}"));
    }
    let home = std::env::var("HOME").unwrap_or_default();
    if !home.is_empty() {
        text = text.replace(&home, "~");
    }
    let user = std::path::Path::new(&home).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    if user.len() >= 3 {
        text = whole_word(&text, &user, "user");
    }
    serde_json::from_str(&text).unwrap_or(v)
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
    let lines: Vec<Value> = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("fake-codex: {}: {e}", path.display())).lines().map(|l| serde_json::from_str(l).expect("a recorded line")).collect();
    let mut stdout = std::io::stdout();
    for l in &lines {
        if let Some(expected) = l.get("in") {
            let Some(line) = input.next() else { std::process::exit(0) };
            let got: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
            if kind(&got) != kind(expected) {
                eprintln!("fake-codex: recording {n} expected `{}`, got `{}`", kind(expected), kind(&got));
                std::process::exit(3);
            }
        } else if let Some(v) = l.get("out") {
            writeln!(stdout, "{v}").expect("written");
            stdout.flush().expect("flushed");
        } else if let Some(ms) = l.get("sleep_ms").and_then(Value::as_u64) {
            // a composed script's pause: Codex slow to answer
            std::thread::sleep(std::time::Duration::from_millis(ms));
        } else if let Some(code) = l.get("exit") {
            std::process::exit(i32::try_from(code.as_i64().unwrap_or(0)).unwrap_or(1));
        }
    }
    // as the real one: on until its input closes
    // bounded by its input
    while input.next().is_some() {}
}
