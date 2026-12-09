//! The SimpleX lab's harness, shared by tests/simplex.rs (by hand) and
//! tests/docker.rs (the real Hermes image): a local SMP server (and, for
//! files, an XFTP server) and simplex-chat v7.0.3 clients in Docker
//! (`tests/simplex/lab.Dockerfile`), each driven over its bot API.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

/// The SMP server, pinned: v7.0.1 by its multi-arch index's digest (Docker
/// Hub), the version the lab runs (tests/simplex.rs).
pub const SMP_IMAGE: &str = "simplexchat/smp-server:v7.0.1@sha256:7d825822839a9d5ee9e9a99563d77a319816c7a8e0b4b7bf4dcebe448897af54";
pub const LAB_IMAGE: &str = "fragment-simplex-lab:7.0.3";
/// The core finite.computer's agents ran (`tests/simplex/old.Dockerfile`):
/// an old agent whose conversation a new one adopts (FIN-463).
pub const OLD_IMAGE: &str = "fragment-simplex-lab-old:7.0.2";
/// The SMP server's name on the lab's network: a domain, as its image's
/// entrypoint wants one with a dot.
pub const SMP_HOST: &str = "smp.lab.test";
/// The XFTP server (files past what goes inline), pinned the same way.
pub const XFTP_IMAGE: &str = "simplexchat/xftp-server:v7.0.1@sha256:69a7f95746bb3c094ac36154ee8e7a8f552b5d9231587b88e6699d089003d26b";
pub const XFTP_HOST: &str = "xftp.lab.test";

pub fn docker(args: &[&str]) -> Result<String, String> {
    let out = Command::new("docker").args(args).output().map_err(|e| format!("docker: {e}"))?;
    if !out.status.success() {
        return Err(format!("docker {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn uid_gid() -> String {
    let id = |flag: &str| String::from_utf8_lossy(&Command::new("id").arg(flag).output().expect("id runs").stdout).trim().to_string();
    format!("{}:{}", id("-u"), id("-g"))
}

/// One Docker network, one SMP server, and clients, all named
/// `<prefix>-…`; each client's database in `dir/<name>` on the host.
pub struct Lab {
    pub prefix: String,
    pub dir: PathBuf,
    pub server: String,
    /// `xftp://…`, for a lab that carries files.
    pub xftp: Option<String>,
    pub clients: Vec<String>,
}

impl Lab {
    pub fn up(name: &str) -> Lab {
        Lab::up_with(name, false)
    }

    /// `files`: with an XFTP server too, every client given it, a files
    /// folder (`/data/files`), and a bot that allows files.
    pub fn up_with(name: &str, files: bool) -> Lab {
        let context = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/simplex");
        // built unless it is here already and the run says it built its
        // images (CI's Docker lane builds the two computer images ahead,
        // never this one: a fresh runner has none); once a run, since a
        // docker-container builder's `--load` sends the whole image to
        // Docker on every build, cached or not
        static BUILT: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        let have = docker(&["image", "inspect", "--format", "{{.Id}}", LAB_IMAGE]).is_ok();
        if !have || std::env::var("FRAGMENT_DOCKER_SKIP_BUILD").is_err() {
            BUILT.get_or_init(|| {
                docker(&["build", "--load", "--platform", "linux/amd64", "-q", "-f", &context.join("lab.Dockerfile").to_string_lossy(), "-t", LAB_IMAGE, &context.to_string_lossy()]).expect("the lab's image builds");
            });
        }
        let prefix = format!("sxlab-{name}-{}", std::process::id());
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(&prefix);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the lab's directory");
        let net = format!("{prefix}-net");
        docker(&["network", "create", &net]).expect("a network");
        let smp = format!("{prefix}-smp");
        docker(&["run", "-d", "--name", &smp, "--network", &net, "--network-alias", SMP_HOST, "-e", &format!("ADDR={SMP_HOST}"), "-e", "WEB_MANUAL=1", SMP_IMAGE]).expect("the SMP server starts");
        let t0 = Instant::now();
        let fingerprint = loop {
            if let Ok(fp) = docker(&["exec", &smp, "cat", "/etc/opt/simplex/fingerprint"]) {
                if !fp.is_empty() && docker(&["logs", &smp]).is_ok_and(|_| logs(&smp).contains("Serving SMP protocol")) {
                    break fp;
                }
            }
            assert!(t0.elapsed() < Duration::from_secs(90), "the SMP server is not serving after 90 s: {}", logs(&smp));
            std::thread::sleep(Duration::from_millis(250));
        };
        let xftp = files.then(|| {
            let ctr = format!("{prefix}-xftp");
            docker(&["run", "-d", "--name", &ctr, "--network", &net, "--network-alias", XFTP_HOST, "-e", &format!("ADDR={XFTP_HOST}"), "-e", "QUOTA=1gb", "-e", "PASS=", "--tmpfs", "/srv/xftp:rw,size=256m", XFTP_IMAGE]).expect("the XFTP server starts");
            let t0 = Instant::now();
            loop {
                if let Ok(fp) = docker(&["exec", &ctr, "cat", "/etc/opt/simplex-xftp/fingerprint"]) {
                    if !fp.is_empty() && logs(&ctr).contains("Listening on port") {
                        break format!("xftp://{fp}@{XFTP_HOST}");
                    }
                }
                assert!(t0.elapsed() < Duration::from_secs(90), "the XFTP server is not serving after 90 s: {}", logs(&ctr));
                std::thread::sleep(Duration::from_millis(250));
            }
        });
        Lab { prefix, dir, server: format!("smp://{fingerprint}@{SMP_HOST}"), xftp, clients: vec![] }
    }

    pub fn container(&self, name: &str) -> String {
        format!("{}-{name}", self.prefix)
    }

    pub fn db_dir(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// Starts client `name` (its database kept across starts) and connects
    /// to its bot API. `bot`: `--create-bot-display-name`, else a person's
    /// `--user-display-name`.
    pub async fn start(&mut self, name: &str, bot: bool) -> Api {
        self.start_client(name, bot, false).await
    }

    /// An old finite.computer agent's core (v7.0.2), as its runtime ran it:
    /// its database `identity` in `/data`, named FiniteAgent, muted.
    pub async fn start_old(&mut self, name: &str) -> Api {
        let context = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/simplex");
        if docker(&["image", "inspect", "--format", "{{.Id}}", OLD_IMAGE]).is_err() || std::env::var("FRAGMENT_DOCKER_SKIP_BUILD").is_err() {
            docker(&["build", "--load", "--platform", "linux/amd64", "-q", "-f", &context.join("old.Dockerfile").to_string_lossy(), "-t", OLD_IMAGE, &context.to_string_lossy()]).expect("the old core's image builds");
        }
        let data = self.db_dir(name);
        for sub in ["files", "tmp"] {
            std::fs::create_dir_all(data.join(sub)).expect("its folders");
        }
        let ctr = self.container(name);
        let _ = docker(&["rm", "-f", &ctr]);
        let (vol, net, ids) = (format!("{}:/data", data.display()), format!("{}-net", self.prefix), uid_gid());
        let args = [
            "run", "-d", "--name", &ctr, "--network", &net, "--user", &ids, "-e", "HOME=/data", "-e", "LAB_API_PORT=5226", "-p", "127.0.0.1::5226", "-v", &vol, OLD_IMAGE,
            "-d", "/data/identity", "-p", "5225", "--mute", "--user-display-name", "FiniteAgent", "--files-folder", "/data/files", "--temp-folder", "/data/tmp", "-s", &self.server,
        ];
        docker(&args).expect("the old core starts");
        if !self.clients.iter().any(|c| c == name) {
            self.clients.push(name.into());
        }
        let port = docker(&["port", &ctr, "5226/tcp"]).expect("its port");
        let addr = port.lines().next().expect("a port").to_string();
        Api::connect(&format!("ws://{addr}"), name, &self.dir).await.unwrap_or_else(|e| panic!("{ctr}'s bot API: {e}\n{}", logs(&ctr)))
    }

    /// A person's client on SimpleX's preset servers, the internet's, not
    /// the lab's (a phone's app, as it comes), with a files folder.
    pub async fn start_on_presets(&mut self, name: &str) -> Api {
        self.start_client(name, false, true).await
    }

    async fn start_client(&mut self, name: &str, bot: bool, presets: bool) -> Api {
        let data = self.db_dir(name);
        std::fs::create_dir_all(&data).expect("its directory");
        let ctr = self.container(name);
        let _ = docker(&["rm", "-f", &ctr]);
        let vol = format!("{}:/data", data.display());
        let who = if bot { "--create-bot-display-name" } else { "--user-display-name" };
        let (net, ids) = (format!("{}-net", self.prefix), uid_gid());
        let mut args = vec![
            "run", "-d", "--name", &ctr, "--network", &net, "--user", &ids, "-e", "HOME=/data", "-e", "LAB_API_PORT=5226", "-p", "127.0.0.1::5226", "-v", &vol,
            LAB_IMAGE, "-d", "/data/sx", "-p", "5225", who, name, "-y",
        ];
        if !presets {
            args.extend(["-s", self.server.as_str()]);
        }
        // its SMP agent's own log, in its container's (kept at the lab's end)
        if std::env::var_os("SIMPLEX_LAB_LOG_AGENT").is_some() {
            args.extend(["--log-agent", "-l", "info"]);
        }
        if let Some(xftp) = self.xftp.as_deref().filter(|_| !presets) {
            args.extend(["--xftp-server", xftp]);
        }
        if self.xftp.is_some() || presets {
            std::fs::create_dir_all(data.join("files")).expect("its files folder");
            std::fs::create_dir_all(data.join("tmp")).expect("its temp folder");
            // its temp folder on the files' device: a received file is renamed
            // from one into the other ("Invalid cross-device link" otherwise,
            // as /tmp and /data are on a computer too)
            args.extend(["--files-folder", "/data/files", "--temp-folder", "/data/tmp"]);
            if bot {
                args.push("--create-bot-allow-files");
            }
        }
        docker(&args).expect("the client starts");
        if !self.clients.iter().any(|c| c == name) {
            self.clients.push(name.into());
        }
        let port = docker(&["port", &ctr, "5226/tcp"]).expect("its port");
        let addr = port.lines().next().expect("a port").to_string();
        Api::connect(&format!("ws://{addr}"), name, &self.dir).await.unwrap_or_else(|e| panic!("{ctr}'s bot API: {e}\n{}", logs(&ctr)))
    }

    /// SIGTERM, then the container goes (its database stays on the host).
    pub fn stop(&self, name: &str) {
        let ctr = self.container(name);
        docker(&["stop", "-t", "10", &ctr]).expect("it stops");
        docker(&["rm", "-f", &ctr]).expect("it goes");
    }

    /// A copy of `name`'s database files, to put back later: a disk that
    /// goes back in time.
    pub fn snapshot(&self, name: &str, to: &str) {
        let (from, to) = (self.db_dir(name), self.dir.join(to));
        let _ = std::fs::remove_dir_all(&to);
        std::fs::create_dir_all(&to).expect("the snapshot's directory");
        for f in db_files(&from) {
            std::fs::copy(&f, to.join(f.file_name().expect("a name"))).expect("copied");
        }
    }

    pub fn restore(&self, name: &str, from: &str) {
        let (to, from) = (self.db_dir(name), self.dir.join(from));
        for f in db_files(&to) {
            std::fs::remove_file(f).expect("removed");
        }
        for f in db_files(&from) {
            std::fs::copy(&f, to.join(f.file_name().expect("a name"))).expect("restored");
        }
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        for c in &self.clients {
            let ctr = self.container(c);
            let _ = std::fs::write(self.dir.join(format!("{c}.log")), logs(&ctr));
            let _ = docker(&["rm", "-f", &ctr]);
        }
        // the server's log too, however the test ended (a stall's evidence)
        let _ = std::fs::write(self.dir.join("smp.log"), logs(&self.container("smp")));
        let _ = docker(&["rm", "-f", &self.container("smp")]);
        let _ = docker(&["rm", "-f", &self.container("xftp")]);
        let _ = docker(&["network", "rm", &format!("{}-net", self.prefix)]);
    }
}

pub fn db_files(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir).map(|r| r.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("sx_"))).collect()).unwrap_or_default();
    v.sort();
    v
}

pub fn logs(container: &str) -> String {
    Command::new("docker").args(["logs", container]).output().map(|o| format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))).unwrap_or_default()
}

/// A client's bot API: `{"corrId", "cmd"}` out; `{"corrId", "resp"}` its
/// answer, `{"resp"}` what it says on its own. Every frame read is also
/// appended to `<lab>/<name>.frames.jsonl`.
pub struct Api {
    pub ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
    pub next: u64,
    pub events: VecDeque<Value>,
    pub log: PathBuf,
}

impl Api {
    pub async fn connect(url: &str, name: &str, dir: &Path) -> Result<Api, String> {
        let t0 = Instant::now();
        loop {
            match tokio_tungstenite::connect_async(url).await {
                Ok((ws, _)) => return Ok(Api { ws, next: 1, events: VecDeque::new(), log: dir.join(format!("{name}.frames.jsonl")) }),
                Err(e) if t0.elapsed() > Duration::from_secs(60) => return Err(e.to_string()),
                Err(_) => tokio::time::sleep(Duration::from_millis(250)).await,
            }
        }
    }

    pub fn keep(&self, dir: &str, v: &Value) {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&self.log).expect("the frames' log");
        writeln!(f, "{}", json!({ "dir": dir, "frame": v })).expect("written");
    }

    pub async fn read(&mut self, within: Duration) -> Option<Value> {
        loop {
            match tokio::time::timeout(within, self.ws.next()).await {
                Err(_) => return None,
                Ok(None) => panic!("the bot API closed"),
                Ok(Some(Err(e))) => panic!("reading the bot API: {e}"),
                Ok(Some(Ok(Message::Text(t)))) => {
                    let v: Value = serde_json::from_str(t.as_str()).expect("a frame is JSON");
                    self.keep("in", &v);
                    return Some(v);
                }
                Ok(Some(Ok(_))) => continue,
            }
        }
    }

    /// Sends `cmd`; its answer (`resp`), events read meanwhile queued.
    pub async fn cmd(&mut self, cmd: &str) -> Value {
        let id = self.next.to_string();
        self.next += 1;
        let frame = json!({ "corrId": id, "cmd": cmd });
        self.keep("out", &frame);
        self.ws.send(Message::text(frame.to_string())).await.expect("sent");
        let t0 = Instant::now();
        loop {
            let left = Duration::from_secs(60).checked_sub(t0.elapsed()).unwrap_or_else(|| panic!("no answer to `{cmd}` in 60 s"));
            let Some(v) = self.read(left).await else { continue };
            if v["corrId"].as_str() == Some(id.as_str()) {
                return v["resp"].clone();
            }
            self.events.push_back(v["resp"].clone());
        }
    }

    /// The next event `pred` takes, within `within`; others stay queued.
    pub async fn wait(&mut self, within: Duration, pred: impl Fn(&Value) -> bool) -> Value {
        if let Some(i) = self.events.iter().position(&pred) {
            return self.events.remove(i).expect("in range");
        }
        let t0 = Instant::now();
        loop {
            let left = within.checked_sub(t0.elapsed()).unwrap_or_else(|| panic!("no such event in {within:?}; queued: {:?}", self.events.iter().map(tag).collect::<Vec<_>>()));
            if let Some(v) = self.read(left).await {
                let resp = v["resp"].clone();
                if pred(&resp) {
                    return resp;
                }
                self.events.push_back(resp);
            }
        }
    }

    /// Whatever arrives for `d`, queued.
    pub async fn drain(&mut self, d: Duration) {
        let t0 = Instant::now();
        while let Some(left) = d.checked_sub(t0.elapsed()) {
            if let Some(v) = self.read(left).await {
                self.events.push_back(v["resp"].clone());
            }
        }
    }
}

pub fn tag(v: &Value) -> String {
    v["type"].as_str().unwrap_or("?").to_string()
}

/// The person's app: what it received, in order, from the agent.
pub async fn received(person: &mut Api, within: Duration, done: impl Fn(&[String]) -> bool) -> Vec<String> {
    let t0 = Instant::now();
    let mut got: Vec<String> = vec![];
    // bounded by `within`
    loop {
        while let Some(e) = person.events.pop_front() {
            if tag(&e) == "newChatItems" {
                for ci in e["chatItems"].as_array().into_iter().flatten() {
                    let item = &ci["chatItem"];
                    if item["chatDir"]["type"] == "directRcv" && item["content"]["type"] == "rcvMsgContent" {
                        got.push(item["content"]["msgContent"]["text"].as_str().unwrap_or("").to_string());
                    }
                }
            }
        }
        if done(&got) {
            return got;
        }
        assert!(t0.elapsed() < within, "the person received only {:?} within {within:?}", got.iter().map(|t| fragment_bridge::simplex::wire::cut(t, 40)).collect::<Vec<_>>());
        person.drain(Duration::from_millis(200)).await;
    }
}

/// A file the person's app received from the agent as `kind` (`voice`,
/// `image`, `file`): its message's content, and the file itself, fetched
/// whole as an app fetches one (`/freceive`, once its description is ready:
/// the agent's upload done), at its path under `files` (the person's files
/// folder, on the host). Other events stay queued.
pub async fn received_file(person: &mut Api, files: &Path, kind: &str, within: Duration) -> (Value, PathBuf) {
    let is = |ci: &Value| ci["chatItem"]["chatDir"]["type"] == "directRcv" && ci["chatItem"]["content"]["msgContent"]["type"] == kind && ci["chatItem"]["file"]["fileId"].is_i64();
    let e = person.wait(within, |e| tag(e) == "newChatItems" && e["chatItems"].as_array().is_some_and(|cs| cs.iter().any(is))).await;
    let ci = e["chatItems"].as_array().and_then(|cs| cs.iter().find(|c| is(c))).cloned().expect("its item");
    let id = ci["chatItem"]["file"]["fileId"].as_i64().expect("its file");
    person.wait(within, |e| tag(e) == "rcvFileDescrReady" && e["chatItem"]["chatItem"]["file"]["fileId"] == id).await;
    let r = person.cmd(&format!("/freceive {id}")).await;
    assert!(!tag(&r).contains("rror"), "/freceive {id}: {r}");
    let done = person.wait(within, |e| tag(e) == "rcvFileComplete" && e["chatItem"]["chatItem"]["file"]["fileId"] == id).await;
    let path = done["chatItem"]["chatItem"]["file"]["fileSource"]["filePath"].as_str().expect("where it is").to_string();
    (ci["chatItem"]["content"]["msgContent"].clone(), files.join(path))
}

/// A restored bridge and its peer have both finished ratchet recovery.
/// Process readiness is earlier than this, and one endpoint can report
/// `ok` while the other still prohibits sends. Poll the peer's durable
/// state only after the bridge's recovery diagnostic has been observed.
pub async fn recovered(person: &mut Api, contact: i64, within: Duration, bridge_ready: impl Fn() -> bool) {
    let t0 = Instant::now();
    let mut bridge_synced = false;
    // bounded by `within`, including the wait for the bridge's diagnostic
    loop {
        assert!(t0.elapsed() < within, "both ends did not finish encryption recovery within {within:?}");
        bridge_synced |= bridge_ready();
        if bridge_synced {
            let r = person.cmd(&format!("/_info @{contact}")).await;
            assert_eq!(tag(&r), "contactInfo", "the peer's recovery state: {r}");
            match r["connectionStats_"]["ratchetSyncState"].as_str() {
                Some("ok") => return,
                Some("started" | "agreed" | "required" | "allowed") => {}
                _ => panic!("an unknown peer recovery state: {r}"),
            }
        }
        person.drain(Duration::from_millis(200)).await;
    }
}

/// The person writes to the agent; the id their app gave the message.
pub async fn say(person: &mut Api, agent: i64, text: &str) -> String {
    let body = json!([{ "msgContent": { "type": "text", "text": text } }]);
    let r = person.cmd(&format!("/_send @{agent} json {body}")).await;
    assert_eq!(tag(&r), "newChatItems", "the person's send: {r}");
    r["chatItems"][0]["chatItem"]["meta"]["itemSharedMsgId"].as_str().expect("their message's id").to_string()
}

/// A voice message as SimpleX's apps record one (both record MPEG-4 AAC,
/// 16 kHz, mono, 32 kbps: `AudioRecPlay.swift`, `RecAndPlay.android.kt`),
/// `secs` long, made by the host's ffmpeg into `to`.
pub fn voice_file(to: &Path, secs: u32, noise: bool) {
    let src = if noise { format!("anoisesrc=d={secs}:c=pink:a=0.3") } else { format!("sine=frequency=440:duration={secs}") };
    let out = Command::new("ffmpeg").args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", &src, "-ac", "1", "-ar", "16000", "-c:a", "aac", "-b:a", "32k"]).arg(to).output().expect("the host has ffmpeg");
    assert!(out.status.success(), "ffmpeg: {}", String::from_utf8_lossy(&out.stderr));
}

pub fn sha256_of(path: &Path) -> String {
    let out = Command::new("sha256sum").arg(path).output().expect("sha256sum runs");
    String::from_utf8_lossy(&out.stdout).split_whitespace().next().unwrap_or("").to_string()
}

// ---- the bridge's SimpleX, as a computer runs it (tests/simplex.rs, and
// the move to a door: tests/door.rs) ----

/// The lab's computer: the bridge with SimpleX's core
/// (`tests/simplex/bridge.Dockerfile`).
pub const BRIDGE_IMAGE: &str = "fragment-simplex-bridge:test";

/// The lab's computer, a container of `BRIDGE_IMAGE` on the lab's network:
/// its fragment API the fake on this host, its `/data` the directory
/// `data` here, its screen port on this host's loopback.
pub struct Computer {
    pub name: String,
    pub port: u16,
    /// The nonce of the link ticket its page was handed last: the session
    /// its invitation is shown to.
    pub session: std::sync::Mutex<String>,
}

impl Computer {
    pub fn start(lab: &Lab, fake: &super::fake::Fake, data: &Path) -> Computer {
        let smp = format!("BRIDGE_SIMPLEX_SMP={}", lab.server);
        let xftp = format!("BRIDGE_SIMPLEX_XFTP={}", lab.xftp.as_deref().expect("a lab with files"));
        Computer::start_with(lab, fake, data, &["-e", &smp, "-e", &xftp])
    }

    /// `start`, its cores on SimpleX's preset servers, as a computer's are.
    pub fn start_on_presets(lab: &Lab, fake: &super::fake::Fake, data: &Path) -> Computer {
        Computer::start_with(lab, fake, data, &[])
    }

    pub fn start_with(lab: &Lab, fake: &super::fake::Fake, data: &Path, servers: &[&str]) -> Computer {
        let name = lab.container("computer");
        let _ = docker(&["rm", "-f", &name]);
        std::fs::create_dir_all(data).expect("its /data");
        let (net, ids, vol) = (format!("{}-net", lab.prefix), uid_gid(), format!("{}:/data", data.display()));
        let api = format!("FRAGMENT_API=http://api.fragment.internal:{}", fake.addr.port());
        let mut args = vec!["run", "-d", "--name", &name, "--network", &net, "--add-host", "api.fragment.internal:host-gateway", "--user", &ids, "-e", "HOME=/data", "-e", &api];
        args.extend(servers);
        args.extend(["-e", "FRAGMENT_COMPUTER=computer:00aa", "-v", &vol, "-p", "127.0.0.1::6080", BRIDGE_IMAGE]);
        docker(&args).expect("the computer starts");
        let port = docker(&["port", &name, "6080/tcp"]).expect("its port").lines().next().and_then(|l| l.rsplit_once(':')).and_then(|(_, p)| p.parse().ok()).expect("a port");
        Computer { name, port, session: std::sync::Mutex::new(String::new()) }
    }

    /// `method` on its screen port, as its page asks (with its session):
    /// the status and the JSON answered.
    pub fn http(&self, method: &str, path: &str) -> (u16, Value) {
        self.http_with(method, path, None)
    }

    /// `http` as another page would ask (the agent's tools, say): no session.
    pub fn http_bare(&self, method: &str, path: &str) -> (u16, Value) {
        self.http_as("", method, path, None)
    }

    pub fn http_with(&self, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
        let session = self.session.lock().expect("its session").clone();
        self.http_as(&session, method, path, body)
    }

    pub fn http_as(&self, session: &str, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
        let url = format!("http://127.0.0.1:{}{path}{}", self.port, if session.is_empty() { String::new() } else { format!("&s={session}") });
        let sent = body.map(Value::to_string).unwrap_or_default();
        let mut args = vec!["-s", "-X", method, "-w", "\n%{http_code}", url.as_str()];
        if body.is_some() {
            args.extend(["-H", "content-type: application/json", "--data-binary", sent.as_str()]);
        }
        let out = Command::new("curl").args(&args).output().expect("curl runs");
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let (body, code) = text.rsplit_once('\n').unwrap_or(("", "0"));
        (code.trim().parse().unwrap_or(0), serde_json::from_str(body).unwrap_or(Value::Null))
    }

    /// Its owner links juniper from their Settings: with the ticket the
    /// platform (the fake) signed as the agent's key.
    pub fn link(&self, fake: &super::fake::Fake) -> (u16, Value) {
        self.link_as(fake, "juniper")
    }

    /// `link`, of the agent labeled `label`.
    pub fn link_as(&self, fake: &super::fake::Fake, label: &str) -> (u16, Value) {
        let t = fake.ticket(label, "link");
        *self.session.lock().expect("its session") = t["nonce"].as_str().expect("a nonce").to_string();
        self.http_with("POST", &format!("/simplex/link?agent={label}--k3x9"), Some(&t))
    }

    /// Its owner unlinks juniper from their Settings.
    pub fn unlink(&self, fake: &super::fake::Fake) -> (u16, Value) {
        self.http_with("POST", "/simplex/unlink?agent=juniper--k3x9", Some(&fake.ticket("juniper", "unlink")))
    }

    /// Its SimpleX state, once `done` holds (within `within`).
    pub async fn state_until(&self, within: Duration, what: &str, done: impl Fn(&Value) -> bool) -> Value {
        self.state_of_until("juniper--k3x9", within, what, done).await
    }

    /// `state_until`, of `agent`'s.
    pub async fn state_of_until(&self, agent: &str, within: Duration, what: &str, done: impl Fn(&Value) -> bool) -> Value {
        let t0 = Instant::now();
        // bounded by `within`
        loop {
            let (code, v) = self.http("GET", &format!("/simplex/state?agent={agent}"));
            if code == 200 && done(&v) {
                return v;
            }
            assert!(t0.elapsed() < within, "{what}: not within {within:?}; last {code} {v}\n{}", fragment_bridge::simplex::wire::cut(&logs(&self.name), 6_000));
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    pub fn exec(&self, cmd: &str) -> String {
        docker(&["exec", &self.name, "sh", "-c", cmd]).unwrap_or_default()
    }

    /// How many SimpleX cores run in it now.
    pub fn cores(&self) -> usize {
        self.exec("for c in /proc/[0-9]*/comm; do cat $c 2>/dev/null; done").lines().filter(|l| l.trim() == "simplex-chat").count()
    }

    pub fn events(&self, kind: &str) -> Vec<Value> {
        logs(&self.name).lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter(|v| v["event"] == kind).collect()
    }

    /// SIGTERM, as a sleep's stop sends it; gone.
    pub fn stop(&self) {
        let _ = std::fs::write(PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{}.log", self.name)), logs(&self.name));
        docker(&["stop", "-t", "10", &self.name]).expect("it stops");
        docker(&["rm", "-f", &self.name]).expect("it goes");
    }
}

impl Drop for Computer {
    fn drop(&mut self) {
        let _ = std::fs::write(PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{}.log", self.name)), logs(&self.name));
        let _ = docker(&["rm", "-f", &self.name]);
    }
}

pub fn build_bridge_image() {
    if std::env::var("FRAGMENT_DOCKER_SKIP_BUILD").is_ok() {
        return;
    }
    let images = PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().expect("images/").to_path_buf();
    // loaded into the local images whatever builder builds it (a
    // docker-container builder keeps its result in its cache otherwise)
    let status = Command::new("docker").args(["build", "--load", "--platform", "linux/amd64", "-q", "-f", "bridge/tests/simplex/bridge.Dockerfile", "-t", BRIDGE_IMAGE, "."]).current_dir(images).status().expect("docker runs");
    assert!(status.success(), "the lab's computer builds");
}

/// The finite.computer move's routine for agent `label`, naming its stage.
pub fn move_routine(fake: &super::fake::Fake, label: &str, stage: &str) {
    let text = format!("Bring yourself over from finite.computer: use the import-agent-home skill, layout finite-computer, stage {stage}.");
    fake.with(|w| w.append(&format!("{label}--k3x9"), "tasks", &format!("npub1{label}"), json!({ "kind": "routine", "text": text })));
}

/// A stage's zip as the mover writes one (Python's `zipfile`: deflated,
/// zip64), holding a bit of home and `files` (its path in the zip, from).
pub fn stage_zip(dir: &Path, files: &[(&str, &Path)]) -> bytes::Bytes {
    let notes = dir.join("notes.md");
    std::fs::write(&notes, "# my notes\n").expect("written");
    let mut args: Vec<String> = vec![format!("{}=workspace/notes.md", notes.display())];
    args.extend(files.iter().map(|(name, from)| format!("{}={name}", from.display())));
    let out = dir.join("stage.zip");
    let script = "import sys, zipfile\nwith zipfile.ZipFile(sys.argv[1], 'w', zipfile.ZIP_DEFLATED) as z:\n    for a in sys.argv[2:]:\n        src, name = a.split('=', 1)\n        with open(src, 'rb') as f, z.open(name, 'w', force_zip64=True) as w:\n            w.write(f.read())\n";
    assert!(Command::new("python3").arg("-I").arg("-c").arg(script).arg(&out).args(&args).status().expect("python3 runs").success());
    bytes::Bytes::from(std::fs::read(&out).expect("its zip"))
}

/// What the person's app received from the agent, by text.
pub async fn phone_got(person: &mut Api, text: &str, within: Duration) {
    received(person, within, |got| got.iter().any(|t| t == text)).await;
}
