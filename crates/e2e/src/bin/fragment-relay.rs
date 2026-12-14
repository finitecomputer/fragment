//! A foreground service. Pair once with the command from operator Settings,
//! then supervise `fragment-relay run <agent npub>` on the same account.
//! Supply a private FRAGMENT_RELAY_SOCKET or a mode-600 FRAGMENT_GROK_CONFIG
//! file in the format of examples/grok_bot.rs. One dedicated inbox per relay.
//! Both commands keep running until revoked. No browser or owner key needed.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::{
    fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    net::UnixStream,
};
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{bail, ensure, Context, Result};
use fragment_core::npub;
use fragment_devstack::random_hex;
use fragment_e2e::grok::Pilot;
use fragment_nip98::Keys;
use reqwest::{blocking::Client, redirect::Policy, StatusCode, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const WAIT: Duration = Duration::from_secs(30);

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Target {
    origin: String,
    fragment: String,
    agent: String,
    chat: String,
}

impl Target {
    fn validate(&self) -> Result<()> {
        let url = Url::parse(&self.origin)?;
        ensure!(url.origin().ascii_serialization() == self.origin && (url.scheme() == "https" || self.local()), "use a platform HTTPS origin or local dev node");
        ensure!(npub::is_identity(&self.agent) && fragment_proto::valid_fragment_name(&self.fragment) && fragment_proto::valid_fragment_name(&self.chat), "invalid pairing target");
        Ok(())
    }

    fn local(&self) -> bool {
        self.origin.starts_with("http://127.0.0.1:") || self.origin.starts_with("http://localhost:")
    }
}

// One owner-only file. Never serialize an owner credential or chat history.
// Only a reply awaiting acknowledgement is held across process restarts.
#[derive(Serialize, Deserialize)]
struct State {
    target: Target,
    secret: String,
    cursor: i64,
    chat_identity: Option<String>,
    pending: Option<Pending>,
}

#[derive(Serialize, Deserialize)]
struct Pending {
    seq: i64,
    life: String,
    phase: Phase,
}

#[derive(Serialize, Deserialize)]
enum Phase {
    Claim,
    Dispatched,
    Reply(String),
}

impl State {
    fn fresh(target: Target) -> Self {
        Self { target, secret: Keys::generate().secret_hex(), cursor: 0, chat_identity: None, pending: None }
    }

    fn save(&self, path: &Path) -> Result<()> {
        let tmp = path.with_extension("next");
        let mut out = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
        serde_json::to_writer(&mut out, self)?;
        out.sync_all()?;
        fs::rename(tmp, path)?;
        File::open(path.parent().context("state directory")?)?.sync_all()?;
        Ok(())
    }
}

fn read_private(path: &Path) -> Result<File> {
    let file = File::open(path)?;
    let meta = file.metadata()?;
    ensure!(meta.is_file() && meta.permissions().mode() & 0o077 == 0, "relay files must be private (chmod 600)");
    Ok(file)
}

enum Adapter {
    Socket(PathBuf),
    Grok(Box<Pilot>),
    Echo,
}

impl Adapter {
    fn configured(target: &Target) -> Result<Self> {
        if let Some(socket) = std::env::var_os("FRAGMENT_RELAY_SOCKET") {
            let path = PathBuf::from(socket);
            ensure!(path.is_absolute() && path.parent().context("socket parent")?.metadata()?.permissions().mode() & 0o077 == 0, "use a private socket directory");
            return Ok(Self::Socket(path));
        }
        if target.local() && std::env::var_os("FRAGMENT_RELAY_TEST_ECHO").is_some() {
            return Ok(Self::Echo);
        }
        let path = std::env::var_os("FRAGMENT_GROK_CONFIG").context("set FRAGMENT_GROK_CONFIG or FRAGMENT_RELAY_SOCKET on the relay computer")?;
        let config = serde_json::from_reader(read_private(Path::new(&path))?).context("invalid adapter configuration")?;
        Ok(Self::Grok(Box::new(Pilot::new(&config)?)))
    }

    // A missing local adapter is safe to retry. Once a write could
    // have reached it we must never guess whether the bot acted.
    fn prepare(&self) -> Result<impl FnOnce(&str, &str) -> Result<String> + '_> {
        let socket = match self {
            Self::Socket(path) => Some(UnixStream::connect(path)?),
            _ => None,
        };
        Ok(move |turn: &str, text: &str| {
            let answer = match self {
                Self::Socket(_) => exchange(socket.context("missing adapter socket")?, turn, text)?,
                Self::Grok(pilot) => pilot.ask(text)?,
                Self::Echo => format!("Test reply to {text}"),
            };
            ensure!(valid_reply(turn, &answer), "invalid reply length");
            Ok(answer)
        })
    }
}

struct Relay {
    http: Client,
    key: Keys,
    path: PathBuf,
    state: State,
    adapter: Adapter,
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).expect("system clock").as_secs() as i64
}

impl Relay {
    fn request(&self, path: &str, body: Option<Value>) -> Result<(StatusCode, Value)> {
        let url = format!("{}{path}", self.state.target.origin);
        let (method, bytes) = match body {
            Some(data) => ("POST", serde_json::to_vec(&data)?),
            None => ("GET", Vec::new()),
        };
        let mut req = self.http.request(method.parse()?, &url).header("authorization", self.key.header(method, &url, &bytes, now()));
        if !bytes.is_empty() {
            req = req.header("content-type", "application/json").body(bytes);
        }
        let response = req.send().map_err(|e| e.without_url())?;
        let status = response.status();
        if status.is_success() {
            return Ok((status, response.json()?));
        }
        Ok((status, Value::Null))
    }

    fn get(&self, path: &str) -> Result<Value> {
        let (status, body) = self.request(path, None)?;
        ensure!(status.is_success(), "read failed ({status})");
        Ok(body)
    }

    fn post(&self, channel: &str, id: String, body: Value) -> Result<bool> {
        let path = format!("/api/f/{}/channels/{channel}", self.state.target.chat);
        let start = body["kind"] == "turn.start";
        let (status, _) = self.request(&path, Some(json!({"id":id,"body":body})))?;
        if start && status == StatusCode::CONFLICT {
            return Ok(false);
        }
        ensure!(status.is_success(), "write failed ({status})");
        Ok(true)
    }

    fn pair(&mut self) -> Result<()> {
        let path = format!("/auth/agent/{}/begin", self.state.target.agent);
        let (status, begun) = self.request(&path, Some(json!({})))?;
        ensure!(status.is_success(), "could not start pairing ({status})");
        let code = begun["code"].as_str().context("device code")?;
        let expires = begun["expiresAt"].as_i64().context("code expiration")?;
        let public = npub::encode(self.key.pubkey_hex());
        // The pairing terminal is the only destination for this short-lived
        // code. The daemon's 'run' command never issues or logs a code.
        println!("{} {}", code, &public[public.len() - 12..]);
        std::io::stdout().flush()?;
        while now() * 1000 < expires {
            let (status, _) = self.request("/api/identities/me", None)?;
            if status.is_success() {
                return Ok(());
            }
            ensure!(status == StatusCode::UNAUTHORIZED, "could not confirm pairing ({status})");
            sleep(Duration::from_secs(2));
        }
        bail!("pairing expired. Run the pairing command again")
    }

    fn check(&mut self) -> Result<Option<(String, i64)>> {
        let (status, me) = self.request("/api/identities/me", None)?;
        if status == StatusCode::UNAUTHORIZED {
            return Ok(None);
        }
        ensure!(status.is_success(), "identity check failed ({status})");
        let t = &self.state.target;
        ensure!(me["kind"] == "agent" && me["id"] == t.agent, "wrong identity");
        let owner = me["owner"].as_str().context("agent owner")?.to_owned();
        let public = npub::encode(self.key.pubkey_hex());
        let since =
            me["keys"].as_array().context("keys")?.iter().find(|k| k["npub"] == public && k["revokedAt"].is_null()).and_then(|k| k["addedAt"].as_i64()).context("active key")?;
        let agent = self.get(&format!("/api/f/{}/status", t.fragment))?;
        let chat = self.get(&format!("/api/f/{}/status", t.chat))?;
        ensure!(agent["npub"] == t.agent && agent["kind"] == "agent" && chat["owner"] == owner && chat["kind"] == "chat", "pairing target changed");
        let life = chat["npub"].as_str().context("chat identity")?;
        if let Some(saved) = &self.state.chat_identity {
            ensure!(saved == life, "chat was replaced");
        } else {
            self.state.chat_identity = Some(life.to_owned());
            self.state.save(&self.path)?;
        }
        Ok(Some((owner, since)))
    }

    // Every write uses a stable record id. A replay of our own claim
    // (same life) is safe until Dispatched has been committed locally.
    fn process(&mut self, record: &Value, owner: &str, since: i64) -> Result<()> {
        let seq = record["seq"].as_i64().context("message sequence")?;
        ensure!(seq > self.state.cursor, "non-advancing chat page");
        let target = &self.state.target;
        let chat = &target.chat;
        let body = &record["body"];
        let text = body["text"].as_str().unwrap_or("");
        if self.state.pending.is_none() {
            let label = target.fragment.rsplit_once("--").context("agent label")?.0;
            if record["at"].as_i64().context("posted at")? < since || !addressed(record, owner, &target.agent, label) {
                return Ok(());
            }
            if record["author"] == "agent" {
                let members = self.get(&format!("/api/f/{chat}/members"))?;
                if !members["members"].as_array().context("members")?.iter().any(|m| m["principal"] == record["principal"] && m["kind"] == "agent" && m["owner"] == owner) {
                    return Ok(());
                }
            }
            self.state.pending = Some(Pending { seq, life: random_hex(16), phase: Phase::Claim });
            self.state.save(&self.path)?;
        }
        let pending = self.state.pending.as_ref().context("pending turn")?;
        ensure!(pending.seq == seq, "pending message no longer available");
        let turn = self.turn(seq);
        if matches!(pending.phase, Phase::Claim) {
            let cause = json!({"fragment":chat,"channel":"chat","seq":seq});
            let start = json!({"kind":"turn.start","agent":target.agent,"turn":turn,"asker":record["principal"],"cause":cause,"life":pending.life});
            if !self.post("work", format!("wk:{turn}:start"), start)? {
                return Ok(());
            }
            let send = self.adapter.prepare()?;
            self.state.pending.as_mut().unwrap().phase = Phase::Dispatched;
            self.state.save(&self.path)?;
            match send(&turn, text) {
                Ok(reply) => {
                    self.state.pending.as_mut().unwrap().phase = Phase::Reply(reply);
                    self.state.save(&self.path)?;
                }
                Err(e) => eprintln!("Delivery failed for message {seq}: {e}"),
            }
        }
        self.finish()
    }

    fn turn(&self, seq: i64) -> String {
        let target = &self.state.target;
        hex::encode(&Sha256::digest(format!("{}|{}/chat/{seq}", target.fragment, target.chat).as_bytes())[..12])
    }

    // Once dispatched, recovery needs only the journal. The original
    // chat record may have aged out while this machine was asleep.
    fn finish(&self) -> Result<()> {
        let pending = self.state.pending.as_ref().context("pending turn")?;
        let turn = self.turn(pending.seq);
        let outcome = match &pending.phase {
            Phase::Reply(reply) if valid_reply(&turn, reply) => {
                self.post("chat", format!("rp:{turn}:1"), json!({"text":reply,"turn":turn}))?;
                "idle"
            }
            // An interrupted webhook may already have been accepted.
            // Do not guess or send it again on restart.
            _ => "error",
        };
        self.post("work", format!("wk:{turn}:end"), json!({"kind":"turn.end","turn":turn,"outcome":outcome}))?;
        Ok(())
    }

    fn advance(&mut self, seq: i64) -> Result<()> {
        self.state.cursor = seq;
        self.state.pending = None;
        self.state.save(&self.path)
    }

    fn poll(&mut self, owner: &str, since: i64) -> Result<bool> {
        if let Some(pending) = &self.state.pending {
            if !matches!(pending.phase, Phase::Claim) {
                self.finish()?;
                self.advance(pending.seq)?;
            }
        }
        let page = self.get(&format!("/api/f/{}/channels/chat?after={}", self.state.target.chat, self.state.cursor))?;
        let records = page["records"].as_array().context("chat records")?;
        self.consume(records, owner, since)?;
        Ok(page["more"] == true)
    }

    fn consume(&mut self, records: &[Value], owner: &str, since: i64) -> Result<()> {
        if let Some(claim) = &self.state.pending {
            if records.first().and_then(|r| r["seq"].as_i64()) != Some(claim.seq) {
                eprintln!("Message {} expired before dispatch", claim.seq);
                self.advance(claim.seq)?;
            }
        }
        for record in records {
            self.process(record, owner, since)?;
            self.advance(record["seq"].as_i64().context("sequence")?)?;
        }
        Ok(())
    }

    fn listen(&mut self) -> Result<()> {
        let mut backoff = 1;
        loop {
            let result = self.check();
            if let Ok(None) = result {
                eprintln!("Relay disconnected. Pair a fresh key in Settings to resume.");
                return Ok(());
            }
            if let Ok(Some((owner, since))) = result {
                eprintln!("Listening for addressed messages in {}", self.state.target.chat);
                loop {
                    match self.poll(&owner, since) {
                        Ok(more) => {
                            backoff = 1;
                            if !more {
                                sleep(Duration::from_secs(2));
                            }
                        }
                        Err(e) => {
                            eprintln!("Paused: {e}");
                            break;
                        }
                    }
                }
            } else if let Err(e) = result {
                eprintln!("Paused: {e}");
            }
            sleep(Duration::from_secs(backoff));
            backoff = (backoff * 2).min(60);
        }
    }
}

fn valid_reply(turn: &str, text: &str) -> bool {
    !text.trim().is_empty() && text.len() <= 56 * 1024 && json!({"text":text,"turn":turn}).to_string().len() <= fragment_proto::limits::RECORD_BODY_MAX_BYTES
}

fn addressed(r: &Value, owner: &str, id: &str, label: &str) -> bool {
    let body = &r["body"];
    if r["channel"] != "chat"
        || r["kind"] != "message"
        || body.get("kind").is_some_and(|k| k != "message")
        || body.get("heard").is_some()
        || body["interim"] == true
        || r["principal"] == id
    {
        return false;
    }
    let Some(text) = body["text"].as_str().filter(|s| !s.trim().is_empty()) else { return false };
    let explicit = body["to"] == json!([id]);
    let mention = body.get("to").is_none() && fragment_core::heard::mentions(text) == [label];
    (explicit || mention) && ((r["principal"] == owner && r["author"] == "person") || (r["author"] == "agent" && body["turn"].is_string()))
}

// Emit a LaunchAgent on request. The operator chooses where to install
// it. launchd sees paths and the public id, never a secret or a code.
#[cfg(target_os = "macos")]
fn launchd(home: &Path, id: &str) -> Result<()> {
    use std::process::{Command, Stdio};
    let home = home.canonicalize()?;
    let state: State = serde_json::from_reader(read_private(&home.join(format!("{id}.json")))?)?;
    ensure!(state.target.agent == id && state.chat_identity.is_some(), "finish pairing before enabling the service");
    let mut env = json!({"FRAGMENT_RELAY_HOME":home});
    match Adapter::configured(&state.target)? {
        Adapter::Socket(path) => env["FRAGMENT_RELAY_SOCKET"] = json!(path),
        Adapter::Grok(_) => env["FRAGMENT_GROK_CONFIG"] = json!(PathBuf::from(std::env::var_os("FRAGMENT_GROK_CONFIG").context("config")?).canonicalize()?),
        Adapter::Echo => env["FRAGMENT_RELAY_TEST_ECHO"] = json!("1"),
    }
    let job = json!({
        "Label": format!("chat.finite.fragment-relay.{id}"),
        "ProgramArguments": [std::env::current_exe()?, "run", id],
        "EnvironmentVariables": env, "RunAtLoad": true,
        "KeepAlive": {"SuccessfulExit":false},
        "ProcessType":"Background",
        "StandardErrorPath":home.join(format!("{id}.log")),
    });
    let mut plutil = Command::new("/usr/bin/plutil").args(["-convert", "xml1", "-o", "-", "-"]).stdin(Stdio::piped()).spawn()?;
    serde_json::to_writer(plutil.stdin.take().context("plutil input")?, &job)?;
    ensure!(plutil.wait()?.success(), "could not write LaunchAgent");
    Ok(())
}

fn main() -> Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let (id, pair) = match args.as_slice() {
        [mode, origin, fragment, agent, chat] if mode == "pair" => {
            let target = Target { origin: origin.clone(), fragment: fragment.clone(), agent: agent.clone(), chat: chat.clone() };
            target.validate()?;
            (agent, Some(target))
        }
        [mode, id] if mode == "run" && npub::is_identity(id) => (id, None),
        #[cfg(target_os = "macos")]
        [mode, id] if mode == "launchd" && npub::is_identity(id) => (id, None),
        _ => bail!("use the pair command from Settings, or fragment-relay run <agent npub>"),
    };
    let home = match std::env::var_os("FRAGMENT_RELAY_HOME") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(std::env::var_os("HOME").context("home directory")?).join(".config/fragment-relay"),
    };
    fs::DirBuilder::new().recursive(true).mode(0o700).create(&home)?;
    let meta = home.symlink_metadata()?;
    ensure!(meta.is_dir() && meta.permissions().mode() & 0o077 == 0, "use a private relay directory");
    #[cfg(target_os = "macos")]
    if args[0] == "launchd" {
        return launchd(&home, id);
    }
    let lock = OpenOptions::new().create(true).write(true).truncate(false).mode(0o600).open(home.join(format!("{id}.lock")))?;
    lock.try_lock().context("this agent has a running relay")?;
    let path = home.join(format!("{id}.json"));
    let state: State = if path.try_exists()? {
        serde_json::from_reader(read_private(&path)?).context("invalid relay state")?
    } else {
        State::fresh(pair.as_ref().context("pair this agent first")?.clone())
    };
    state.target.validate()?;
    ensure!(&state.target.agent == id && pair.as_ref().is_none_or(|p| p == &state.target), "this relay belongs to another chat or origin");
    let adapter = Adapter::configured(&state.target)?;
    let key = Keys::from_secret_hex(&state.secret).context("invalid relay signing key")?;
    let http = Client::builder().redirect(Policy::none()).timeout(WAIT).build()?;
    let mut relay = Relay { http, key, path, state, adapter };
    if let Some(target) = pair {
        let (status, _) = relay.request("/api/identities/me", None)?;
        if status == StatusCode::UNAUTHORIZED {
            // An explicit new pairing can replace a revoked key. The
            // supervisor's run command can never request new access.
            relay.state = State::fresh(target);
            relay.key = Keys::from_secret_hex(&relay.state.secret).context("new key")?;
            relay.state.save(&relay.path)?;
            relay.pair()?;
        } else {
            ensure!(status.is_success(), "unable to check existing key ({status})");
        }
        eprintln!("Restart with fragment-relay run {id}");
    }
    relay.listen()
}

fn exchange(mut socket: UnixStream, turn: &str, text: &str) -> Result<String> {
    socket.set_write_timeout(Some(WAIT))?;
    socket.set_read_timeout(Some(Duration::from_secs(360)))?;
    socket.write_all(&serde_json::to_vec(&json!({"turn":turn,"message":text}))?)?;
    socket.shutdown(Shutdown::Write)?;
    let max = fragment_proto::limits::RECORD_BODY_MAX_BYTES;
    let mut bytes = Vec::new();
    socket.take(max as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= max, "reply exceeds record size");
    ensure!(!bytes.is_empty(), "adapter closed before answering");
    let reply: Value = serde_json::from_slice(&bytes)?;
    ensure!(reply["turn"] == turn, "unexpected reply turn");
    ensure!(reply.get("error").is_none(), "external delivery failed. Check the adapter log");
    let text = reply["text"].as_str().filter(|t| !t.trim().is_empty()).context("empty reply")?;
    // docs/chat-records.md, "An agent's reply".
    ensure!(text.len() <= 56 * 1024, "reply text too long");
    Ok(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retention_does_not_block_the_next_page() -> Result<()> {
        let target = Target { origin: "http://127.0.0.1:1".into(), fragment: "grok--abcd".into(), agent: "agent".into(), chat: "chat--abcd".into() };
        let mut state = State::fresh(target);
        state.pending = Some(Pending { seq: 4, life: random_hex(16), phase: Phase::Claim });
        let dir = std::env::temp_dir().join(random_hex(16));
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
        let path = dir.join("test.json");
        let mut relay = Relay { http: Client::new(), key: Keys::generate(), path: path.clone(), state, adapter: Adapter::Echo };
        relay.consume(&[json!({"seq":8,"at":1,"body":{"text":"no mention"}})], "owner", 0)?;
        let saved: State = serde_json::from_reader(read_private(&path)?)?;
        fs::remove_file(path)?;
        fs::remove_dir(dir)?;
        assert_eq!(saved.cursor, 8);
        assert!(saved.pending.is_none());
        Ok(())
    }

    #[test]
    fn escaped_response_must_fit_the_stored_record() {
        assert!(valid_reply("turn", &"a".repeat(56 * 1024)));
        assert!(!valid_reply("turn", &"\"".repeat(56 * 1024)));
    }

    #[test]
    fn only_direct_requests_or_signed_handoffs_are_forwarded() {
        let sent = |author: &str, principal: &str, body: Value| {
            addressed(&json!({"channel":"chat","kind":"message","author":author,"principal":principal,"body":body}), "owner", "key", "grok")
        };
        assert!(sent("person", "owner", json!({"to":["key"],"text":"hello"})));
        assert!(sent("agent", "peer", json!({"turn":"abc","text":"@grok hello"})));
        assert!(!sent("person", "owner", json!({"text":"unaddressed"})));
        assert!(!sent("person", "visitor", json!({"text":"@grok hello"})));
        for body in [
            json!({"text":"@grok hello","turn":"abc","to":["peer"]}),
            json!({"text":"@grok hello","turn":"abc","interim":true}),
            json!({"text":"@grok hello","turn":"abc","heard":[]}),
            json!({"text":"@grok hello","turn":"abc","kind":"command"}),
            json!({"text":"@grok hello"}),
        ] {
            assert!(!sent("agent", "peer", body));
        }
        assert!(!sent("agent", "key", json!({"turn":"abc","text":"@grok hello"})));
    }

    fn ask(reply: Value) -> Result<String> {
        let (client, mut adapter) = UnixStream::pair()?;
        adapter.write_all(&serde_json::to_vec(&reply)?)?;
        adapter.shutdown(Shutdown::Write)?;
        let result = exchange(client, "first", "a question");
        let received: Value = serde_json::from_reader(adapter)?;
        assert_eq!(received, json!({"turn":"first","message":"a question"}));
        result
    }

    #[test]
    fn only_the_answer_text_crosses_back() {
        let reply = json!({"turn":"first","text":"an answer","to":["someone"],"kind":"command","command":"stop"});
        assert_eq!(ask(reply).unwrap(), "an answer");
    }

    #[test]
    fn no_mismatched_or_unusable_reply() {
        for reply in [
            json!({"turn":"first","error":"failed","text":"ignore"}),
            json!({"turn":"late","text":"an answer"}),
            json!({"turn":"first","text":" "}),
            json!({"turn":"first","text":42}),
        ] {
            assert!(ask(reply).is_err());
        }
    }
}
