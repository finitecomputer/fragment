//! A headless Chrome driven over the DevTools protocol: enough to open
//! pages, evaluate JavaScript in them, and wait for what they show. Chrome
//! resolves `*.localhost` to the loopback address, so pages open on each
//! fragment's own origin exactly as a person's browser would.
//!
//! Why direct CDP (tooling review, 2026-10-30): chromiumoxide 0.9.1 has
//! 117 normal transitive packages, headless_chrome 1.0.22 without default
//! features 91, and fantoccini 0.22.1 with rustls only 108 (isolated cargo
//! tree -e normal, unique package/version pairs, excluding the named crate).
//! All have upstream activity, but none is a small replacement for send's
//! synchronous request/answer loop over the tungstenite we already use.
//! Context leases, bounded event evidence, held requests, third-party-cookie
//! blocking and teardown would still belong here; fantoccini also needs a
//! WebDriver server. Keep this adapter until a leaner transport removes more
//! machinery than it adds while preserving those contracts.

use std::cell::Cell;
use std::collections::HashMap;
use std::net::TcpStream;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

/// How long a starting Chrome's browser main thread, where its start runs,
/// may do nothing (no CPU time, no page fault) before its DevTools port is
/// up: one idle that long is stuck. One still working is waited on,
/// however slow: a CI runner's first Chrome is 7 to 19 s on half of shard
/// 1's runs and was past 30 s once, alive and starting (FIN-496). Where
/// its thread can't be read (no `/proc`), the bound runs from its start.
const CHROME_IDLE_MAX: Duration = Duration::from_secs(30);
/// How long a reloaded page has to load its new document, resources and
/// all (`reload`), and how many reloads it is given.
const RELOAD_LOAD: Duration = Duration::from_secs(30);
const RELOADS_MAX: u32 = 2;
/// A page `open` asks for has its document within this, or the open fails:
/// the browser reports its commit and its default context
/// (`Browser::navigate`); one that never comes is the stack's to explain.
const NAVIGATED_MAX: Duration = Duration::from_secs(60);
/// A watched page keeps at most this many of its events; past it, they are
/// counted (`Watched::dropped`). A small app's page says a few hundred.
pub const WATCHED_EVENTS_MAX: usize = 20_000;

pub struct Browser {
    child: Child,
    ws: WebSocket<MaybeTlsStream<TcpStream>>,
    next: u64,
    /// The browser context pages open in (`None`: Chrome's default one).
    context: Option<String>,
    /// More contexts the lease made (`another_context`), ended with it.
    others: Vec<String>,
    /// Chrome's own state for this launch, removed when it stops: never
    /// evidence, and tens of megabytes once a page has loaded.
    profile: PathBuf,
    /// The events of each watched page (`open_watched`), by its session.
    watched: HashMap<String, Watched>,
    /// Each holding page's held requests (`hold`), by its session: their
    /// ids and URLs.
    held: HashMap<String, Vec<(String, String)>>,
}

/// What a watched page's target said as it loaded and ran (its `Runtime`,
/// `Log` and `Network` events, as Chrome sent them, in order).
#[derive(Debug, Clone, Default)]
pub struct Watched {
    pub events: Vec<Value>,
    /// Events past `WATCHED_EVENTS_MAX`, counted and not kept.
    pub dropped: u64,
}

impl Watched {
    /// One more of its events: kept while it holds fewer than
    /// `WATCHED_EVENTS_MAX`, counted past it (the first ones kept, so what
    /// it did after them is unread: `dropped` says so).
    pub fn keep(&mut self, event: Value) {
        match self.events.len() < WATCHED_EVENTS_MAX {
            true => self.events.push(event),
            false => self.dropped += 1,
        }
    }
}

/// One Chrome for a whole run, started when a lane first asks for it.
/// Each lane leases it with a browser context of its own: its own cookies,
/// storage, cache, and service workers, as a fresh profile has, so no lane
/// sees another's session. The lease's pages close when it ends.
pub struct Shared {
    scratch: PathBuf,
    /// The browser between leases (`None`: not started, or out on a lease).
    idle: Rc<Cell<Option<Browser>>>,
}

impl Shared {
    pub fn new(scratch: &Path) -> Shared {
        Shared { scratch: scratch.to_path_buf(), idle: Rc::new(Cell::new(None)) }
    }

    /// The browser in a fresh context (`None` when no Chrome is installed).
    pub fn lease(&self) -> Result<Option<Lease>> {
        let mut browser = match self.idle.take() {
            Some(browser) => browser,
            None => match Browser::launch(&self.scratch)? {
                Some(browser) => browser,
                None => return Ok(None),
            },
        };
        // on an error the browser is dropped (Chrome stops); the next lease starts another
        browser.begin_context()?;
        Ok(Some(Lease { browser: Some(browser), idle: Rc::clone(&self.idle) }))
    }

    /// Stops Chrome (a lease still out stops it when it ends).
    pub fn close(&self) {
        drop(self.idle.take());
    }
}

/// A lane's hold on the shared browser; it ends when dropped, a lane that
/// stopped early included.
pub struct Lease {
    /// `Some` until the lease ends.
    browser: Option<Browser>,
    idle: Rc<Cell<Option<Browser>>>,
}

impl Deref for Lease {
    type Target = Browser;
    fn deref(&self) -> &Browser {
        self.browser.as_ref().expect("a lease holds its browser until it ends")
    }
}

impl DerefMut for Lease {
    fn deref_mut(&mut self) -> &mut Browser {
        self.browser.as_mut().expect("a lease holds its browser until it ends")
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let Some(mut browser) = self.browser.take() else { return };
        // a browser whose context does not close is not lent again: dropped
        // here, Chrome stops, and the next lease starts another
        if browser.end_context().is_ok() {
            self.idle.set(Some(browser));
        }
    }
}

/// One tab, addressed by its DevTools session.
pub struct Page {
    session: String,
    target: String,
}

/// How a page's document came back (`Browser::back`).
#[derive(Debug, Clone, PartialEq)]
pub enum Came {
    /// The document that left, as the back/forward cache kept it.
    Restored,
    /// A new document, loaded: the browser's reasons the cache had none
    /// to give (`notRestoredExplanations`).
    Loaded(Value),
}

impl std::fmt::Display for Came {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Came::Restored => f.write_str("restored from the back/forward cache"),
            Came::Loaded(why) => write!(f, "loaded again, the cache unused: {why}"),
        }
    }
}

/// A page's fetch held where a test says, then let go: a script for a
/// page's `eval`. `window.__hold`, a RegExp, holds each fetch whose URL it
/// matches (`window.__held` its releases: `window.__held.splice(0).forEach((go) => go())`);
/// each held answer's body, once read (`json`, `arrayBuffer`, `text`),
/// counts `window.__consumed`. The page's continuation after that read
/// runs in the same turn, so an evaluation that sees the count sees all it
/// did: a test waits on the count, never a clock (FIN-372's review).
pub const HOLD_FETCH: &str = "(() => { window.__held = []; window.__consumed = 0; const real = window.fetch; const counted = (r) => { for (const m of ['json', 'arrayBuffer', 'text']) { const read = r[m].bind(r); r[m] = () => read().finally(() => window.__consumed++); } return r; }; window.fetch = (u, o) => window.__hold?.test(String(u)) ? new Promise((done, fail) => window.__held.push(() => real(u, o).then((r) => done(counted(r)), fail))) : real(u, o); return true; })()";

/// For `open_with_script`: the page's first WebSocket whose URL holds
/// `part`, held as an upgrade never answered is (a dropped connection, a
/// phone's network changing under it): it stays connecting, never opening
/// or closing by itself, until the page closes it, which closes it as a
/// browser's does (code 1006, not clean). `window.__heldSockets` counts
/// those held, `__heldClosed` those the page closed. Its top window's alone.
pub fn hold_first_socket(part: &str) -> String {
    let part = serde_json::to_string(part).expect("a string encodes");
    format!(
        "(() => {{ if (window !== window.top) return; const part = {part}; const Real = window.WebSocket; let held = false; \
         Object.assign(window, {{ __heldSockets: 0, __heldClosed: 0 }}); \
         class Held extends EventTarget {{ \
           constructor(url) {{ super(); Object.assign(this, {{ url: String(url), readyState: 0, protocol: '', extensions: '', binaryType: 'blob', bufferedAmount: 0 }}); window.__heldSockets++; }} \
           send() {{ throw new DOMException('the socket is not open', 'InvalidStateError'); }} \
           close() {{ if (this.readyState >= 2) return; this.readyState = 3; window.__heldClosed++; \
             setTimeout(() => {{ const e = new CloseEvent('close', {{ code: 1006, reason: '', wasClean: false }}); this.onclose?.(e); this.dispatchEvent(e); }}, 0); }} \
         }} \
         window.WebSocket = new Proxy(Real, {{ construct(target, args) {{ if (!held && String(args[0]).includes(part)) {{ held = true; return new Held(args[0]); }} return new target(...args); }} }}); \
         }})();"
    )
}

/// A second person's browser beside the lease's own: a browser context of
/// its own in the same Chrome (its own cookies, storage, and cache), which
/// ends with the lease. Its pages open with `Browser::open_in`.
pub struct BrowserContext(String);

/// A cookie as a response from `url` sets it: over https (a preview), one
/// of the cell's host cookies under its `__Host-` name, Secure at the
/// host's root, as the cell itself names it there (api.rs `https_cookies`).
pub(crate) fn cookie(url: &str, name: &str, value: &str) -> Value {
    let https = url.starts_with("https://");
    match https && crate::api::HOST_COOKIES.contains(&name) {
        true => json!({ "name": format!("{}{name}", crate::api::HOST_PREFIX), "value": value, "url": url, "path": "/", "secure": true, "httpOnly": true, "sameSite": "Lax" }),
        false => json!({ "name": name, "value": value, "url": url, "httpOnly": true, "sameSite": "Lax" }),
    }
}

/// One of Chrome's DevTools messages, read. A request's body in an event
/// (`Fetch.requestPaused`'s `postData`, a held upload's image) is its bytes
/// as text, each byte that is no UTF-8 a lone UTF-16 surrogate's `\u`
/// escape, which serde_json refuses: such a message is read again with
/// each surrogate's escape as U+FFFD's.
fn message(t: &str) -> Result<Value> {
    serde_json::from_str(t).or_else(|_| Ok(serde_json::from_str(&without_surrogates(t))?))
}

/// JSON text with each `\uD800`…`\uDFFF` escape made `\ufffd`; every other
/// escape, and every other byte, as it was.
fn without_surrogates(t: &str) -> String {
    let b = t.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'\\' {
            out.push(b[i]);
            i += 1;
            continue;
        }
        let code = b.get(i + 2..i + 6).filter(|_| b.get(i + 1) == Some(&b'u')).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u16::from_str_radix(h, 16).ok());
        match code {
            Some(c) if (0xD800..=0xDFFF).contains(&c) => {
                out.extend_from_slice(b"\\ufffd");
                i += 6;
            }
            // an escape is two bytes, both ASCII (`\\` among them, so the
            // backslash it escapes starts nothing)
            _ => {
                out.extend_from_slice(&b[i..(i + 2).min(b.len())]);
                i += 2;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The DevTools port a Chrome started with `--remote-debugging-port=0`
/// bound, as it writes it in its profile (`DevToolsActivePort`: the port,
/// then its browser's path); none until it has.
fn devtools_port(profile: &Path) -> Option<u16> {
    let text = std::fs::read_to_string(profile.join("DevToolsActivePort")).ok()?;
    let mut lines = text.lines();
    let port = lines.next()?.trim().parse().ok().filter(|p| *p != 0)?;
    // both lines, so a file read as it was written is not taken
    lines.next().filter(|path| path.starts_with("/devtools/browser/"))?;
    Some(port)
}

/// One process, as its `/proc/<pid>/stat` says.
#[derive(Debug, Clone, PartialEq)]
struct Process {
    pid: u32,
    ppid: u32,
    name: String,
    /// R running, S sleeping, D waiting on a disk, T stopped, Z exited.
    state: char,
    /// CPU time in clock ticks, its reaped children's included.
    ticks: u64,
    /// Page faults, its reaped children's included.
    faults: u64,
    /// Those of them that read a disk.
    reads: u64,
}

impl Process {
    /// A process's (or one thread's) `stat` file, read.
    fn read(path: &str) -> Option<Process> {
        Process::parse(&std::fs::read_to_string(path).ok()?)
    }

    /// `pid (name) state ppid …`: the name may hold spaces and parentheses,
    /// so the fields are counted from its last `)`.
    fn parse(stat: &str) -> Option<Process> {
        let (head, tail) = stat.trim_end().rsplit_once(") ")?;
        let (pid, name) = head.split_once(" (")?;
        let f: Vec<&str> = tail.split(' ').collect();
        let n = |i: usize| f.get(i)?.parse::<u64>().ok();
        Some(Process {
            pid: pid.trim().parse().ok()?,
            ppid: f.get(1)?.parse().ok()?,
            name: name.to_string(),
            state: f.first()?.chars().next()?,
            // minflt cminflt majflt cmajflt utime stime cutime cstime
            faults: n(7)? + n(8)?,
            reads: n(9)? + n(10)?,
            ticks: n(11)? + n(12)? + n(13)? + n(14)?,
        })
    }
}

/// A process and every process under it.
#[derive(Debug)]
struct Tree(Vec<Process>);

/// What a tree's processes have done so far. Any change is work: a tree
/// that stays the same did nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Work {
    processes: usize,
    ticks: u64,
    faults: u64,
    reads: u64,
}

impl std::fmt::Display for Work {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // /proc counts in USER_HZ, 100 a second on Linux
        write!(f, "{} processes, {:.2}s of CPU, {} page faults, {} of them read from disk", self.processes, self.ticks as f64 / 100.0, self.faults, self.reads)
    }
}

impl Tree {
    /// `root`'s tree as `/proc` has it now (`None`: no `/proc`, or no such process).
    fn read(root: u32) -> Option<Tree> {
        let all = std::fs::read_dir("/proc").ok()?.filter_map(|e| {
            let e = e.ok()?;
            e.file_name().to_str()?.parse::<u32>().ok()?;
            Process::read(e.path().join("stat").to_str()?)
        });
        Tree::of(root, all.collect())
    }

    fn of(root: u32, all: Vec<Process>) -> Option<Tree> {
        let (mut inside, mut rest): (Vec<_>, Vec<_>) = all.into_iter().partition(|p| p.pid == root);
        if inside.is_empty() {
            return None;
        }
        loop {
            let (under, left): (Vec<_>, Vec<_>) = rest.into_iter().partition(|p| inside.iter().any(|q| q.pid == p.ppid));
            rest = left;
            if under.is_empty() {
                return Some(Tree(inside));
            }
            inside.extend(under);
        }
    }

    fn work(&self) -> Work {
        let sum = |f: fn(&Process) -> u64| self.0.iter().map(f).sum();
        Work { processes: self.0.len(), ticks: sum(|p| p.ticks), faults: sum(|p| p.faults), reads: sum(|p| p.reads) }
    }
}

impl std::fmt::Display for Tree {
    /// Each process, its state, and what it waits in (`wchan`).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:", self.work())?;
        for p in &self.0 {
            let wchan = std::fs::read_to_string(format!("/proc/{}/wchan", p.pid)).unwrap_or_default();
            write!(f, " {} {} {} (in {})", p.pid, p.name, p.state, if wchan.is_empty() { "-" } else { &wchan })?;
        }
        Ok(())
    }
}

/// What a profile holds, for a start's report: its files and directories
/// two levels down, by path, with each file's size (at most 40).
fn held(profile: &Path) -> String {
    let mut found = vec![];
    let mut dirs = vec![(profile.to_path_buf(), 0)];
    while let Some((dir, depth)) = dirs.pop() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = e.path();
            let name = path.strip_prefix(profile).unwrap_or(&path).display().to_string();
            match e.file_type().is_ok_and(|t| t.is_dir()) {
                true if depth == 0 => {
                    found.push(format!("{name}/"));
                    dirs.push((path, depth + 1));
                }
                true => found.push(format!("{name}/")),
                false => found.push(format!("{name} ({} B)", e.metadata().map_or(0, |m| m.len()))),
            }
        }
    }
    found.sort();
    let more = found.len().saturating_sub(40);
    found.truncate(40);
    match (found.is_empty(), more) {
        (true, _) => "nothing".to_string(),
        (false, 0) => found.join(", "),
        (false, more) => format!("{} and {more} more", found.join(", ")),
    }
}

pub(crate) fn chrome() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("CHROME_BIN") {
        return Some(PathBuf::from(p));
    }
    ["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/Applications/Chromium.app/Contents/MacOS/Chromium", "/usr/bin/google-chrome", "/usr/bin/chromium"]
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
}

impl Browser {
    /// `None` when no Chrome is installed (the section says so and skips).
    pub fn launch(scratch: &Path) -> Result<Option<Browser>> {
        Browser::launch_with(scratch, &[], None)
    }

    /// A Chrome of a lane's own: `args` added to its command line, and
    /// `preferences` (Chrome's own settings file) in its profile first.
    pub fn launch_with(scratch: &Path, args: &[&str], preferences: Option<&Value>) -> Result<Option<Browser>> {
        Self::launch_mode(scratch, args, preferences, true)
    }

    pub(crate) fn launch_mode(scratch: &Path, args: &[&str], preferences: Option<&Value>, headless: bool) -> Result<Option<Browser>> {
        let Some(bin) = chrome() else { return Ok(None) };
        let (child, url, profile) = Browser::start(&bin, scratch, args, preferences, headless)?;
        let (ws, _) = tungstenite::connect(url.as_str())?;
        if let MaybeTlsStream::Plain(s) = ws.get_ref() {
            s.set_read_timeout(Some(Duration::from_secs(30)))?;
        }
        Ok(Some(Browser { child, ws, next: 0, context: None, others: vec![], profile, watched: HashMap::new(), held: HashMap::new() }))
    }

    /// One Chrome, up: its process, its DevTools socket's URL, and its
    /// profile, whose `chrome.log` keeps what it said (a start that fails
    /// says why).
    fn start(bin: &Path, scratch: &Path, args: &[&str], preferences: Option<&Value>, headless: bool) -> Result<(Child, String, PathBuf)> {
        let profile = scratch.join(format!("chrome-{}", fragment_devstack::random_hex(4)));
        std::fs::create_dir_all(profile.join("Default"))?;
        if let Some(p) = preferences {
            std::fs::write(profile.join("Default/Preferences"), p.to_string())?;
        }
        let log = std::fs::File::create(profile.join("chrome.log"))?;
        let mut child = Command::new(bin)
            .args(args)
            .args(headless.then_some("--headless=new"))
            .args([
                // a port of its own picking, which it writes in its profile
                // (`DevToolsActivePort`): one picked for it and let go
                // before it bound could be another socket's by then
                "--remote-debugging-port=0",
                &format!("--user-data-dir={}", profile.display()),
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-gpu",
                "--disable-extensions",
                // two people's windows at once (the phase7 section): one
                // that covers another must not hide it, or the hidden page
                // stops drawing (no requestAnimationFrame) and pausing its timers
                "--disable-backgrounding-occluded-windows",
                "--disable-renderer-backgrounding",
                "--disable-background-timer-throttling",
                // a microphone that plays a tone, granted without a prompt:
                // a chat's voice memo (the chat section) records from it
                "--use-fake-device-for-media-stream",
                "--use-fake-ui-for-media-stream",
                "about:blank",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .context("start Chrome")?;
        let t0 = Instant::now();
        let said = || std::fs::read_to_string(profile.join("chrome.log")).unwrap_or_default().lines().rev().take(5).collect::<Vec<_>>().join(" | ");
        let pid = child.id();
        // its browser's main thread, where its start runs (its other threads
        // and processes may stay busy while that is stuck): what it had done
        // when it last did more
        let main = || Process::read(&format!("/proc/{pid}/task/{pid}/stat")).map(|p| (p.ticks, p.faults, p.reads));
        let (mut done, mut since) = (main(), Instant::now());
        loop {
            let found = devtools_port(&profile).and_then(|port| {
                reqwest::blocking::get(format!("http://127.0.0.1:{port}/json/version"))
                    .ok()
                    .and_then(|r| r.json::<Value>().ok())
                    .and_then(|v| v["webSocketDebuggerUrl"].as_str().map(str::to_string))
            });
            if let Some(u) = found {
                // how each start went: a slow one's disk reads say whether it waited on the disk
                let work = Tree::read(pid).map(|t| format!(": {}", t.work())).unwrap_or_default();
                println!("      (Chrome started in {:.1?}{work})", t0.elapsed());
                return Ok((child, u, profile));
            }
            if let Ok(Some(status)) = child.try_wait() {
                bail!("Chrome exited ({status}) {:.1?} after it started, before its DevTools endpoint came up: it said: {}; its profile held: {}", t0.elapsed(), said(), held(&profile));
            }
            let now = main();
            if now != done {
                (done, since) = (now, Instant::now());
            }
            if since.elapsed() > CHROME_IDLE_MAX {
                // read while they still are: what each waits in goes when it is killed
                let processes = Tree::read(pid).map_or_else(|| "unread (no /proc)".to_string(), |t| t.to_string());
                let _ = child.kill();
                let _ = child.wait();
                bail!(
                    "Chrome's main thread did nothing for {CHROME_IDLE_MAX:?} ({:.1?} after it started) and its DevTools endpoint is not up (its port: {:?}): its processes: {processes}; it said: {}; its profile held: {}",
                    t0.elapsed(),
                    devtools_port(&profile),
                    said(),
                    held(&profile),
                );
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Pages open in a new browser context from here on.
    fn begin_context(&mut self) -> Result<()> {
        assert!(self.context.is_none(), "one browser context at a time");
        let made = self.send("Target.createBrowserContext", json!({}), None)?;
        let id = made["browserContextId"].as_str().context("Target.createBrowserContext answers its id")?;
        self.context = Some(id.to_string());
        Ok(())
    }

    /// Disposes of the context, and any more the lease made, closing their pages.
    fn end_context(&mut self) -> Result<()> {
        let id = self.context.take().expect("a browser context to end");
        // its pages close with it
        self.watched.clear();
        for other in std::mem::take(&mut self.others) {
            self.send("Target.disposeBrowserContext", json!({ "browserContextId": other }), None)?;
        }
        self.send("Target.disposeBrowserContext", json!({ "browserContextId": id }), None)?;
        Ok(())
    }

    /// Another browser context for this lease: a second person's browser,
    /// signed in to nothing, ended with the lease.
    pub fn another_context(&mut self) -> Result<BrowserContext> {
        assert!(self.context.is_some(), "a leased browser makes more contexts");
        let made = self.send("Target.createBrowserContext", json!({}), None)?;
        let id = made["browserContextId"].as_str().context("Target.createBrowserContext answers its id")?.to_string();
        self.others.push(id.clone());
        Ok(BrowserContext(id))
    }

    /// Sends one command and waits for its answer (events are skipped, but
    /// a watched page's, which are kept).
    fn send(&mut self, method: &str, params: Value, session: Option<&str>) -> Result<Value> {
        self.next += 1;
        let id = self.next;
        let mut msg = json!({ "id": id, "method": method, "params": params });
        if let Some(s) = session {
            msg["sessionId"] = json!(s);
        }
        self.ws.send(Message::Text(msg.to_string().into()))?;
        loop {
            let Message::Text(t) = self.ws.read()? else { continue };
            let v = message(&t)?;
            if v["id"].as_u64() == Some(id) {
                if !v["error"].is_null() {
                    bail!("{method}: {}", v["error"]);
                }
                return Ok(v["result"].clone());
            }
            self.keep(v);
        }
    }

    /// An event of a watched page's, kept (bounded); a request a holding
    /// page's `hold` paused, held.
    fn keep(&mut self, event: Value) {
        if !event["method"].is_string() {
            return;
        }
        if event["method"] == "Fetch.requestPaused" {
            if let Some(held) = event["sessionId"].as_str().and_then(|s| self.held.get_mut(s)) {
                let paused = &event["params"];
                held.push((paused["requestId"].as_str().unwrap_or("").to_string(), paused["request"]["url"].as_str().unwrap_or("").to_string()));
            }
        }
        if let Some(w) = event["sessionId"].as_str().and_then(|s| self.watched.get_mut(s)) {
            w.keep(event);
        }
    }

    /// Opens `url` in a page whose events are kept from before its first
    /// document: its uncaught exceptions and console (`Runtime`), what the
    /// browser logged (`Log`), and its requests and sockets, their frames
    /// included (`Network`), as a preview card's shot hears a page and more.
    pub fn open_watched(&mut self, url: &str) -> Result<Page> {
        let page = self.open("about:blank")?;
        self.watched.insert(page.session.clone(), Watched::default());
        for domain in ["Runtime", "Log", "Network"] {
            self.send(&format!("{domain}.enable"), json!({}), Some(&page.session))?;
        }
        self.send("Page.navigate", json!({ "url": url }), Some(&page.session))?;
        Ok(page)
    }

    /// What a watched page has said so far: every event Chrome sent before
    /// a command asked now answers.
    pub fn watched(&mut self, page: &Page) -> Result<Watched> {
        anyhow::ensure!(self.watched.contains_key(&page.session), "the page was opened watched");
        self.send("Runtime.evaluate", json!({ "expression": "0" }), Some(&page.session))?;
        Ok(self.watched.get(&page.session).cloned().unwrap_or_default())
    }

    /// What a watched page has said, and no more kept from it: its `Network`
    /// events stop (an open page's socket may stream a great deal, every
    /// frame one), and the rest are no longer kept.
    pub fn unwatch(&mut self, page: &Page) -> Result<Watched> {
        let said = self.watched(page)?;
        self.send("Network.disable", json!({}), Some(&page.session))?;
        self.watched.remove(&page.session);
        Ok(said)
    }

    /// The body of a response a watched page had (its request's id, from its
    /// `Network` events), as text; while the page is open.
    pub fn response_body(&mut self, page: &Page, request: &str) -> Result<String> {
        use base64::Engine;
        let r = self.send("Network.getResponseBody", json!({ "requestId": request }), Some(&page.session))?;
        let body = r["body"].as_str().unwrap_or_default();
        Ok(match r["base64Encoded"].as_bool() {
            Some(true) => String::from_utf8_lossy(&base64::engine::general_purpose::STANDARD.decode(body)?).into_owned(),
            _ => body.to_string(),
        })
    }

    pub fn open(&mut self, url: &str) -> Result<Page> {
        let context = self.context.clone();
        self.open_at(context.as_deref(), url)
    }

    /// A browser-only transport fault installed before the page starts.
    pub fn open_with_script(&mut self, url: &str, script: &str) -> Result<Page> {
        let page = self.blank_at(self.context.clone().as_deref())?;
        self.send("Page.enable", json!({}), Some(&page.session))?;
        self.send("Page.addScriptToEvaluateOnNewDocument", json!({ "source": script }), Some(&page.session))?;
        self.navigate(&page, url)?;
        Ok(page)
    }

    /// Opens a page in another of the lease's contexts (`another_context`).
    pub fn open_in(&mut self, context: &BrowserContext, url: &str) -> Result<Page> {
        self.open_at(Some(&context.0), url)
    }

    /// A page whose requests to URLs matching `patterns` (`*` any run of
    /// characters) are refused from its first document, as a resource that
    /// never comes; `unblock` lets them through again.
    pub fn open_blocking(&mut self, url: &str, patterns: &[&str]) -> Result<Page> {
        let page = self.blank_at(self.context.clone().as_deref())?;
        self.send("Network.enable", json!({}), Some(&page.session))?;
        self.send("Network.setBlockedURLs", json!({ "urls": patterns }), Some(&page.session))?;
        self.navigate(&page, url)?;
        Ok(page)
    }

    pub fn unblock(&mut self, page: &Page) -> Result<()> {
        self.send("Network.setBlockedURLs", json!({ "urls": [] }), Some(&page.session))?;
        Ok(())
    }

    /// A page at `url`, its document there by the time it is answered
    /// (`navigate`): a first `eval` runs in it.
    fn open_at(&mut self, context: Option<&str>, url: &str) -> Result<Page> {
        let page = self.blank_at(context)?;
        if url != "about:blank" {
            self.navigate(&page, url)?;
        }
        Ok(page)
    }

    /// A new blank page in `context` (the lease's when `None`), attached.
    fn blank_at(&mut self, context: Option<&str>) -> Result<Page> {
        let mut params = json!({ "url": "about:blank" });
        if let Some(context) = context {
            params["browserContextId"] = json!(context);
        }
        let target = self.send("Target.createTarget", params, None)?["targetId"].as_str().unwrap_or("").to_string();
        let page = self.attach(&target)?;
        // its click guard first on each document's window (`CLICK_GUARD`)
        self.send("Page.enable", json!({}), Some(&page.session))?;
        self.send("Page.addScriptToEvaluateOnNewDocument", json!({ "source": format!("({CLICK_GUARD})()") }), Some(&page.session))?;
        Ok(page)
    }

    /// Navigates `page` to `url` and waits for its new document's default
    /// execution context, as the browser reports them: the main frame
    /// committed to this navigation (`Page.frameNavigated`, its loader),
    /// then that frame's default context made after it
    /// (`Runtime.executionContextCreated`). So a first `eval` runs in the
    /// page asked for, never in the blank one before it, nor between the
    /// two ("Cannot find default execution context"). A navigation that
    /// failed (`errorText`) answers at once, the browser's error page shown.
    /// Its frame's events may come before the navigation's answer, so the
    /// command is sent and read here, every other message kept as `send`
    /// keeps it.
    pub fn navigate(&mut self, page: &Page, url: &str) -> Result<()> {
        self.send("Page.enable", json!({}), Some(&page.session))?;
        self.send("Runtime.enable", json!({}), Some(&page.session))?;
        self.next += 1;
        let id = self.next;
        let msg = json!({ "id": id, "method": "Page.navigate", "params": { "url": url }, "sessionId": page.session });
        self.ws.send(Message::Text(msg.to_string().into()))?;
        // the main frame's id is its target's; its default context made
        // since the command was sent, while no later event ended it
        let (mut loader, mut committed, mut context) = (None::<String>, None::<String>, None::<Value>);
        let t0 = Instant::now();
        while t0.elapsed() < NAVIGATED_MAX {
            let Message::Text(t) = self.ws.read()? else { continue };
            let v = message(&t)?;
            if v["id"].as_u64() == Some(id) {
                if !v["error"].is_null() {
                    bail!("Page.navigate {url}: {}", v["error"]);
                }
                if v["result"]["errorText"].as_str().is_some_and(|e| !e.is_empty()) {
                    return Ok(());
                }
                loader = v["result"]["loaderId"].as_str().map(str::to_string);
            } else if v["sessionId"] == page.session.as_str() {
                let p = &v["params"];
                match v["method"].as_str() {
                    Some("Page.frameNavigated") if p["frame"]["id"] == page.target.as_str() => committed = p["frame"]["loaderId"].as_str().map(str::to_string),
                    Some("Runtime.executionContextCreated") if p["context"]["auxData"]["isDefault"] == true && p["context"]["auxData"]["frameId"] == page.target.as_str() => context = Some(p["context"]["id"].clone()),
                    Some("Runtime.executionContextDestroyed") if context.as_ref() == Some(&p["executionContextId"]) => context = None,
                    Some("Runtime.executionContextsCleared") => context = None,
                    _ => {}
                }
            }
            if loader.is_some() && loader == committed && context.is_some() {
                return Ok(());
            }
            self.keep(v);
        }
        bail!("{url}: its document did not come in {NAVIGATED_MAX:.0?} (committed: {committed:?}, navigation: {loader:?})")
    }

    /// A page `pages` listed (a popup a page opened), to drive as one `open` answered.
    pub fn attach(&mut self, target: &str) -> Result<Page> {
        let session = self.send("Target.attachToTarget", json!({ "targetId": target, "flatten": true }), None)?["sessionId"]
            .as_str()
            .unwrap_or("")
            .to_string();
        Ok(Page { session, target: target.to_string() })
    }

    pub fn close(&mut self, page: Page) -> Result<()> {
        self.watched.remove(&page.session);
        self.send("Target.closeTarget", json!({ "targetId": page.target }), None)?;
        Ok(())
    }

    /// The pages open in this lease's contexts, popups a page opened
    /// included: (target id, URL).
    pub fn pages(&mut self) -> Result<Vec<(String, String)>> {
        let v = self.send("Target.getTargets", json!({}), None)?;
        let context = self.context.clone();
        let ours = |id: &Value| context.as_deref().is_none_or(|c| id == c || self.others.iter().any(|o| id == o.as_str()));
        Ok(v["targetInfos"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| t["type"] == "page" && ours(&t["browserContextId"]))
            .map(|t| (t["targetId"].as_str().unwrap_or("").to_string(), t["url"].as_str().unwrap_or("").to_string()))
            .collect())
    }

    /// Evaluates `expr` in the page (awaiting a promise) and returns its value.
    pub fn eval(&mut self, page: &Page, expr: &str) -> Result<Value> {
        let r = self.send("Runtime.evaluate", json!({ "expression": expr, "awaitPromise": true, "returnByValue": true }), Some(&page.session))?;
        if let Some(e) = r.get("exceptionDetails") {
            bail!("the page threw: {}", e["exception"]["description"].as_str().unwrap_or(&e.to_string()));
        }
        Ok(r["result"]["value"].clone())
    }

    /// Waits until `expr` is truthy in the page, a promise once it settles
    /// (`navigator.serviceWorker.getRegistration(…).then(…)`): a promise
    /// itself is truthy, and `!!` of one held at once, before it said.
    #[track_caller]
    pub fn until(&mut self, page: &Page, expr: &str, timeout: Duration) -> bool {
        let at = std::panic::Location::caller();
        let t0 = Instant::now();
        while t0.elapsed() < timeout {
            if self.eval(page, &format!("(async () => !!(await ({expr})))()")).ok() == Some(Value::Bool(true)) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        // as `Suite::eventually` says it: a wait that ran out, and where
        println!("      (a wait ran out its {timeout:.0?} at {}:{})", at.file(), at.line());
        false
    }

    /// Brings the page's window to the front, as a person looks at the
    /// window they are using: shown, it draws.
    pub fn front(&mut self, page: &Page) -> Result<()> {
        self.send("Page.bringToFront", json!({}), Some(&page.session))?;
        Ok(())
    }

    /// Reloads the page and waits until its new document has loaded
    /// (`readyState` complete; the old one, marked, is not taken for it).
    /// One still loading after RELOAD_LOAD is reloaded once more, said in
    /// the run's output: the local node can leave a request of a page's
    /// unanswered, and a module script that never arrives leaves a page
    /// whose script never runs (run 39632307934: two of the shell's
    /// modules never reached the node, and its page stayed blank). A page
    /// still loading after that is the caller's checks' to find.
    pub fn reload(&mut self, page: &Page) -> Result<()> {
        for tried in 1..=RELOADS_MAX {
            // (a page between documents answers once it has its new one)
            let _ = self.eval(page, "(window.__e2eBeforeReload = true, true)");
            self.send("Page.reload", json!({}), Some(&page.session))?;
            if self.until(page, "!window.__e2eBeforeReload && document.readyState === 'complete'", RELOAD_LOAD) {
                return Ok(());
            }
            let left = self.eval(page, "document.readyState").unwrap_or(Value::Null);
            println!("      (reload {tried} of {RELOADS_MAX}: the page did not load in {RELOAD_LOAD:.0?}, its document {left})");
        }
        Ok(())
    }

    /// The page as it looks now, a PNG at `path` (evidence for a person).
    pub fn screenshot(&mut self, page: &Page, path: &Path) -> Result<()> {
        use base64::Engine;
        let shot = self.send("Page.captureScreenshot", json!({ "format": "png" }), Some(&page.session))?;
        let bytes = base64::engine::general_purpose::STANDARD.decode(shot["data"].as_str().unwrap_or_default())?;
        std::fs::write(path, bytes)?;
        Ok(())
    }

    /// Changes reachability while keeping the page's origin and identity.
    /// Every request of the page's own (its frames of other sites aside)
    /// answered `ms` late, a navigation's too, as a slow phone's are; 0 as
    /// they come.
    pub fn latency(&mut self, page: &Page, ms: u64) -> Result<()> {
        self.send("Network.enable", json!({}), Some(&page.session))?;
        self.send("Network.emulateNetworkConditions", json!({ "offline": false, "latency": ms, "downloadThroughput": -1, "uploadThroughput": -1 }), Some(&page.session))?;
        Ok(())
    }

    pub fn offline(&mut self, page: &Page, offline: bool) -> Result<()> {
        self.send("Network.enable", json!({}), Some(&page.session))?;
        self.send("Network.emulateNetworkConditions", json!({ "offline": offline, "latency": 0, "downloadThroughput": -1, "uploadThroughput": -1 }), Some(&page.session))?;
        Ok(())
    }

    /// A cookie the browser holds for `url`, as if a response had set it.
    pub fn set_cookie(&mut self, url: &str, name: &str, value: &str) -> Result<()> {
        let mut params = json!({ "cookies": [cookie(url, name, value)] });
        if let Some(context) = &self.context {
            params["browserContextId"] = json!(context);
        }
        self.send("Storage.setCookies", params, None)?;
        Ok(())
    }

    /// The id DevTools knows the service worker registration at `scope` by,
    /// as `page`'s origin's registrations are reported once asked
    /// (`ServiceWorker.workerRegistrationUpdated`, after `enable`).
    pub fn registration_id(&mut self, page: &Page, scope: &str) -> Result<String> {
        self.next += 1;
        let asked = json!({ "id": self.next, "method": "ServiceWorker.enable", "params": {}, "sessionId": page.session });
        self.ws.send(Message::Text(asked.to_string().into()))?;
        let t0 = Instant::now();
        let mut found = None;
        while found.is_none() && t0.elapsed() < Duration::from_secs(30) {
            let Message::Text(t) = self.ws.read()? else { continue };
            let v = message(&t)?;
            if v["method"] == "ServiceWorker.workerRegistrationUpdated" {
                let registrations = v["params"]["registrations"].as_array().cloned().unwrap_or_default();
                found = registrations.iter().find(|r| r["scopeURL"] == scope && r["isDeleted"] != true).and_then(|r| r["registrationId"].as_str().map(str::to_string));
            }
        }
        found.with_context(|| format!("no service worker registration at {scope}"))
    }

    /// A running service worker of this lease's contexts whose script's URL
    /// contains `url_part`, attached (as `frame` attaches a frame), so its
    /// own requests can be refused (`block`).
    pub fn worker(&mut self, url_part: &str) -> Result<Page> {
        let v = self.send("Target.getTargets", json!({}), None)?;
        let target = v["targetInfos"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|t| t["type"] == "service_worker" && t["url"].as_str().is_some_and(|u| u.contains(url_part)))
            .and_then(|t| t["targetId"].as_str().map(str::to_string))
            .with_context(|| format!("no running service worker at {url_part}"))?;
        self.attach(&target)
    }

    /// A push message delivered to the registration DevTools knows as
    /// `registration` (`registration_id`), as a push service would deliver
    /// one: its worker's `push` event, with `data`.
    pub fn deliver_push(&mut self, page: &Page, origin: &str, registration: &str, data: &str) -> Result<()> {
        self.send("ServiceWorker.enable", json!({}), Some(&page.session))?;
        self.send("ServiceWorker.deliverPushMessage", json!({ "origin": origin, "registrationId": registration, "data": data }), Some(&page.session))?;
        Ok(())
    }

    /// Lets the lease's context save what it downloads into `dir` (a click
    /// on a link that answers an attachment).
    pub fn allow_downloads(&mut self, dir: &Path) -> Result<()> {
        let mut params = json!({ "behavior": "allow", "downloadPath": dir.to_string_lossy() });
        if let Some(context) = &self.context {
            params["browserContextId"] = json!(context);
        }
        self.send("Browser.setDownloadBehavior", params, None)?;
        Ok(())
    }

    /// What the lease's context tells pages of `origin` of the web
    /// permission `name` (`navigator.permissions`: "microphone") from here
    /// on: "granted", "denied" or "prompt", as a person's choice in the
    /// browser's settings. Chrome's fake media UI (its command line) still
    /// answers a page's request for the microphone yes.
    pub fn set_permission(&mut self, origin: &str, name: &str, setting: &str) -> Result<()> {
        let mut params = json!({ "permission": { "name": name }, "setting": setting, "origin": origin });
        if let Some(context) = &self.context {
            params["browserContextId"] = json!(context);
        }
        self.send("Browser.setPermission", params, None)?;
        Ok(())
    }

    /// `set_cookie` in another of the lease's contexts (a second person's browser).
    pub fn set_cookie_in(&mut self, context: &BrowserContext, url: &str, name: &str, value: &str) -> Result<()> {
        let params = json!({ "cookies": [cookie(url, name, value)], "browserContextId": context.0 });
        self.send("Storage.setCookies", params, None)?;
        Ok(())
    }

    /// Text typed into the focused element, as a keyboard's input (the
    /// page hears `input`, never a key it could tell from a person's).
    pub fn type_text(&mut self, page: &Page, text: &str) -> Result<()> {
        self.send("Input.insertText", json!({ "text": text }), Some(&page.session))?;
        Ok(())
    }

    /// One key pressed and let go on the focused element (`Enter`, `Escape`,
    /// `Tab`, the arrows), with Shift held when `shift`.
    pub fn press(&mut self, page: &Page, key: &str, shift: bool) -> Result<()> {
        let code = match key {
            "Enter" => 13,
            "Escape" => 27,
            "Tab" => 9,
            " " => 32,
            "ArrowLeft" => 37,
            "ArrowUp" => 38,
            "ArrowRight" => 39,
            "ArrowDown" => 40,
            _ => bail!("no key code for {key}"),
        };
        for kind in ["keyDown", "keyUp"] {
            let named = if key == " " { "Space" } else { key };
            let mut event = json!({ "type": kind, "key": key, "code": named, "windowsVirtualKeyCode": code, "modifiers": if shift { 8 } else { 0 } });
            // a key that types: Enter's and Space's keydown carry their character
            if kind == "keyDown" && (key == "Enter" || key == " ") {
                event["text"] = json!(if key == "Enter" { "\r" } else { " " });
            }
            self.send("Input.dispatchKeyEvent", event, Some(&page.session))?;
        }
        Ok(())
    }

    /// Files chosen in the first file input `selector` matches, as a
    /// person picks them (the page hears `change`).
    pub fn choose_files(&mut self, page: &Page, selector: &str, files: &[&Path]) -> Result<()> {
        let doc = self.send("DOM.getDocument", json!({ "depth": 0 }), Some(&page.session))?;
        let found = self.send("DOM.querySelector", json!({ "nodeId": doc["root"]["nodeId"], "selector": selector }), Some(&page.session))?;
        let node = found["nodeId"].as_u64().filter(|n| *n != 0).with_context(|| format!("nothing on the page matches {selector}"))?;
        let files: Vec<String> = files.iter().map(|p| p.display().to_string()).collect();
        self.send("DOM.setFileInputFiles", json!({ "nodeId": node, "files": files }), Some(&page.session))?;
        Ok(())
    }

    /// Every cookie the browser holds (in this lease's context): a
    /// partitioned one with its `partitionKey`.
    pub fn cookies(&mut self) -> Result<Vec<Value>> {
        let mut params = json!({});
        if let Some(context) = &self.context {
            params["browserContextId"] = json!(context);
        }
        Ok(self.send("Storage.getCookies", params, None)?["cookies"].as_array().cloned().unwrap_or_default())
    }

    /// Every cookie of this browser's context gone (a person signed out of
    /// everything, their passkeys kept).
    pub fn clear_cookies(&mut self) -> Result<()> {
        let mut params = json!({});
        if let Some(context) = &self.context {
            params["browserContextId"] = json!(context);
        }
        self.send("Storage.clearCookies", params, None)?;
        Ok(())
    }

    /// A touch screen's pointer (`on`): coarse, five touch points, as a
    /// phone's; off, the page's own again (headless: none at all).
    pub fn touch(&mut self, page: &Page, on: bool) -> Result<()> {
        let params = if on { json!({ "enabled": true, "maxTouchPoints": 5 }) } else { json!({ "enabled": false }) };
        self.send("Emulation.setTouchEmulationEnabled", params, Some(&page.session))?;
        Ok(())
    }

    /// The browser `page` says it is (its user agent), from its next document.
    pub fn user_agent(&mut self, page: &Page, agent: &str) -> Result<()> {
        self.send("Emulation.setUserAgentOverride", json!({ "userAgent": agent }), Some(&page.session))?;
        Ok(())
    }

    /// A passkey device for `page`'s browser (CDP's WebAuthn domain): a
    /// platform authenticator that verifies its user by itself, its id
    /// back. Its passkeys live as long as it does.
    pub fn authenticator(&mut self, page: &Page) -> Result<String> {
        self.send("WebAuthn.enable", json!({}), Some(&page.session))?;
        let options = json!({ "protocol": "ctap2", "transport": "internal", "hasResidentKey": true, "hasUserVerification": true, "isUserVerified": true, "automaticPresenceSimulation": true });
        let r = self.send("WebAuthn.addVirtualAuthenticator", json!({ "options": options }), Some(&page.session))?;
        r["authenticatorId"].as_str().map(str::to_string).context("WebAuthn.addVirtualAuthenticator named no authenticator")
    }

    /// The device gone, its passkeys with it (a lost phone).
    pub fn lose_authenticator(&mut self, page: &Page, id: &str) -> Result<()> {
        self.send("WebAuthn.removeVirtualAuthenticator", json!({ "authenticatorId": id }), Some(&page.session))?;
        Ok(())
    }

    /// How many passkeys the device holds.
    pub fn passkeys_on(&mut self, page: &Page, id: &str) -> Result<usize> {
        Ok(self.passkey_ids(page, id)?.len())
    }

    /// The ids of the passkeys the device holds, sorted.
    pub fn passkey_ids(&mut self, page: &Page, id: &str) -> Result<Vec<String>> {
        let r = self.send("WebAuthn.getCredentials", json!({ "authenticatorId": id }), Some(&page.session))?;
        let mut ids: Vec<String> = r["credentials"].as_array().into_iter().flatten().filter_map(|c| c["credentialId"].as_str().map(str::to_string)).collect();
        ids.sort();
        Ok(ids)
    }

    /// A script run in each of `page`'s next documents, before their own.
    pub fn before(&mut self, page: &Page, script: &str) -> Result<()> {
        self.send("Page.addScriptToEvaluateOnNewDocument", json!({ "source": script }), Some(&page.session))?;
        Ok(())
    }

    /// Fingers on a touch screen (`touch` on): `touchStart`, `touchMove` or
    /// `touchEnd` with every finger down at its point (none for an end), as
    /// a phone sends them; the page hears them as pointers.
    pub fn touches(&mut self, page: &Page, kind: &str, points: &[(f64, f64)]) -> Result<()> {
        let points: Vec<Value> = points.iter().enumerate().map(|(id, (x, y))| json!({ "x": x, "y": y, "id": id })).collect();
        self.send("Input.dispatchTouchEvent", json!({ "type": kind, "touchPoints": points }), Some(&page.session))?;
        Ok(())
    }

    /// The page frozen (`true`: its scripts and tasks wait, as a phone's
    /// background tab's do) or running again (`false`), when it hears what
    /// it missed meanwhile, or reconnects.
    pub fn freeze(&mut self, page: &Page, frozen: bool) -> Result<()> {
        let state = if frozen { "frozen" } else { "active" };
        self.send("Page.setWebLifecycleState", json!({ "state": state }), Some(&page.session))?;
        Ok(())
    }

    /// The page's viewport, as a phone's (`mobile`) or a desktop's.
    pub fn viewport(&mut self, page: &Page, width: u32, height: u32, mobile: bool) -> Result<()> {
        let params = json!({ "width": width, "height": height, "deviceScaleFactor": 1, "mobile": mobile });
        self.send("Emulation.setDeviceMetricsOverride", params, Some(&page.session))?;
        Ok(())
    }

    /// The page's `prefers-color-scheme`: `dark` or `light`.
    pub fn color_scheme(&mut self, page: &Page, scheme: &str) -> Result<()> {
        let params = json!({ "features": [{ "name": "prefers-color-scheme", "value": scheme }] });
        self.send("Emulation.setEmulatedMedia", params, Some(&page.session))?;
        Ok(())
    }

    /// Evaluates `expr` inside the page's first frame whose URL contains
    /// `url_part` (a same-site frame shares the page's process), in a world
    /// of its own that shares the frame's DOM. A frame of another site has
    /// a process of its own (site isolation), so it is a target of its own:
    /// it is evaluated there (`eval_in_isolated_frame`).
    pub fn eval_in_frame(&mut self, page: &Page, url_part: &str, expr: &str) -> Result<Value> {
        fn find(tree: &Value, part: &str) -> Option<String> {
            if tree["frame"]["url"].as_str().is_some_and(|u| u.contains(part)) {
                return tree["frame"]["id"].as_str().map(str::to_string);
            }
            tree["childFrames"].as_array()?.iter().find_map(|c| find(c, part))
        }
        let tree = self.send("Page.getFrameTree", json!({}), Some(&page.session))?;
        let Some(frame) = find(&tree["frameTree"], url_part) else { return self.eval_in_isolated_frame(url_part, expr) };
        let world = self.send("Page.createIsolatedWorld", json!({ "frameId": frame }), Some(&page.session))?;
        let r = self.send(
            "Runtime.evaluate",
            json!({ "expression": expr, "contextId": world["executionContextId"], "awaitPromise": true, "returnByValue": true }),
            Some(&page.session),
        )?;
        if let Some(e) = r.get("exceptionDetails") {
            bail!("the frame threw: {}", e["exception"]["description"].as_str().unwrap_or(&e.to_string()));
        }
        Ok(r["result"]["value"].clone())
    }

    /// `eval_in_frame` in a frame of another site than the page's: the
    /// first frame target of this lease's contexts whose URL contains
    /// `url_part`, attached for the evaluation. Called alone, it reaches
    /// the frame while its page is between documents (a navigation under
    /// way, which holds the page's own session back until it commits).
    pub fn eval_in_isolated_frame(&mut self, url_part: &str, expr: &str) -> Result<Value> {
        let frame = self.frame(url_part)?;
        let r = self.eval(&frame, expr).map_err(|e| anyhow::anyhow!("the frame threw: {e:#}"));
        self.detach(frame)?;
        r
    }

    /// The first frame target of this lease's contexts whose URL contains
    /// `url_part` (a page of another site than its parent's: a process of
    /// its own), attached until `detach`: driven as a page, its own
    /// requests (`block`) and its loads its own.
    pub fn frame(&mut self, url_part: &str) -> Result<Page> {
        let v = self.send("Target.getTargets", json!({}), None)?;
        let context = self.context.clone();
        let ours = |id: &Value| context.as_deref().is_none_or(|c| id == c || self.others.iter().any(|o| id == o.as_str()));
        let target = v["targetInfos"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|t| t["type"] == "iframe" && ours(&t["browserContextId"]) && t["url"].as_str().is_some_and(|u| u.contains(url_part)))
            .and_then(|t| t["targetId"].as_str().map(str::to_string))
            .with_context(|| format!("no frame at {url_part}"))?;
        self.attach(&target)
    }

    /// The page's (or frame's) requests to URLs matching `patterns` (`*`
    /// any run of characters) refused from now on, as a resource that
    /// never comes; none (`&[]`) lets them through again.
    pub fn block(&mut self, page: &Page, patterns: &[&str]) -> Result<()> {
        self.send("Network.enable", json!({}), Some(&page.session))?;
        self.send("Network.setBlockedURLs", json!({ "urls": patterns }), Some(&page.session))?;
        Ok(())
    }

    /// The page's requests to URLs matching `patterns` (`*` any run of
    /// characters, `?` any one) held from now on, unsent, as a server that
    /// has not answered yet holds them, until `release`.
    pub fn hold(&mut self, page: &Page, patterns: &[&str]) -> Result<()> {
        let patterns: Vec<Value> = patterns.iter().map(|p| json!({ "urlPattern": p, "requestStage": "Request" })).collect();
        self.held.insert(page.session.clone(), Vec::new());
        self.send("Fetch.enable", json!({ "patterns": patterns }), Some(&page.session))?;
        Ok(())
    }

    /// The URLs of the requests `hold` holds now.
    pub fn held(&mut self, page: &Page) -> Result<Vec<String>> {
        // what Chrome said before this answer is read
        self.send("Runtime.evaluate", json!({ "expression": "0" }), Some(&page.session))?;
        Ok(self.held.get(&page.session).into_iter().flatten().map(|(_, url)| url.clone()).collect())
    }

    /// A cookie of `cookies`' (its name, domain, path, and partition key,
    /// if it has one) deleted, as a browser that keeps none drops it.
    pub fn delete_cookie(&mut self, page: &Page, cookie: &Value) -> Result<()> {
        let mut params = json!({ "name": cookie["name"], "domain": cookie["domain"], "path": cookie["path"] });
        // (an object in newer Chrome's protocol, a site's string in older)
        if !cookie["partitionKey"].is_null() {
            params["partitionKey"] = cookie["partitionKey"].clone();
        }
        self.send("Network.deleteCookies", params, Some(&page.session))?;
        Ok(())
    }

    /// Every held request sent on, or (`fail`) failed as a dropped
    /// connection fails one; none held from now on.
    pub fn release(&mut self, page: &Page, fail: bool) -> Result<()> {
        self.held(page)?;
        for (id, _) in self.held.remove(&page.session).unwrap_or_default() {
            match fail {
                true => self.send("Fetch.failRequest", json!({ "requestId": id, "errorReason": "ConnectionClosed" }), Some(&page.session))?,
                false => self.send("Fetch.continueRequest", json!({ "requestId": id }), Some(&page.session))?,
            };
        }
        self.send("Fetch.disable", json!({}), Some(&page.session))?;
        Ok(())
    }

    pub fn detach(&mut self, frame: Page) -> Result<()> {
        self.send("Target.detachFromTarget", json!({ "sessionId": frame.session }), None)?;
        Ok(())
    }

    /// A click at a point, as a hand makes it: a user gesture, so a popup
    /// it opens is allowed (a script's `click()` is not one).
    pub fn click_at(&mut self, page: &Page, at: (f64, f64)) -> Result<()> {
        self.click_at_with(page, at, "left", 0)
    }

    /// `click_at` with `button` ("left" or "middle") and the modifier keys
    /// `modifiers` held (DevTools' bits: 1 Alt, 2 Ctrl, 4 Meta, 8 Shift),
    /// as a hand's Ctrl-click or middle click.
    pub fn click_at_with(&mut self, page: &Page, (x, y): (f64, f64), button: &str, modifiers: u8) -> Result<()> {
        let held = if button == "middle" { 4 } else { 1 };
        let mouse = |kind: &str, buttons: u8| json!({ "type": kind, "x": x, "y": y, "button": button, "buttons": buttons, "clickCount": 1, "modifiers": modifiers });
        self.send("Input.dispatchMouseEvent", mouse("mouseMoved", 0), Some(&page.session))?;
        self.send("Input.dispatchMouseEvent", mouse("mousePressed", held), Some(&page.session))?;
        self.send("Input.dispatchMouseEvent", mouse("mouseReleased", 0), Some(&page.session))?;
        Ok(())
    }

    /// A press at `from` held to `to` and let go there, as a hand selects
    /// words past the field they are in: the click it ends with goes to
    /// what holds both points.
    pub fn drag(&mut self, page: &Page, from: (f64, f64), to: (f64, f64)) -> Result<()> {
        let mouse = |kind: &str, (x, y): (f64, f64), buttons: u8| json!({ "type": kind, "x": x, "y": y, "button": "left", "buttons": buttons, "clickCount": 1 });
        self.send("Input.dispatchMouseEvent", mouse("mouseMoved", from, 0), Some(&page.session))?;
        self.send("Input.dispatchMouseEvent", mouse("mousePressed", from, 1), Some(&page.session))?;
        self.send("Input.dispatchMouseEvent", mouse("mouseMoved", to, 1), Some(&page.session))?;
        self.send("Input.dispatchMouseEvent", mouse("mouseReleased", to, 0), Some(&page.session))?;
        Ok(())
    }

    /// `click_at` the middle of the first element `selector` matches, as a
    /// hand presses what it sees. Its aim and its press are separate calls,
    /// and a page draws again between them on its own (the shell's list
    /// reads itself again a moment after any change, and a row comes or
    /// folds away), so the page's click guard (`CLICK_GUARD`, its scope and
    /// limits there) holds each press to the element: one that would start
    /// on another element of the page is stopped before the page hears it,
    /// and aimed again where the element is now (Playwright's hit-target
    /// check, its way). A press that starts on it goes through whole, as any
    /// press does: a pointer the page captures, a label's click, a disabled
    /// button's none. One that never reaches it in CLICK_AIMS (the element
    /// covered) is an error naming what it hit. A frame is pressed with
    /// `click_at`, or from its own page.
    pub fn click(&mut self, page: &Page, selector: &str) -> Result<()> {
        self.click_aimed(page, selector, CLICK_AIMS, Self::click_at)
    }

    /// `click` aimed once: an element that moves on approach (the page
    /// drawn again between the aim and the press) is an error, for a check
    /// that says it holds still.
    pub fn click_strict(&mut self, page: &Page, selector: &str) -> Result<()> {
        self.click_aimed(page, selector, 1, Self::click_at)
    }

    /// `click`'s aims, at most `aims`, each pressed by `press`: armed in the
    /// page (`arm`, the element scrolled into view and its middle the one
    /// thing at that point), pressed, then settled (`settle`) whatever the
    /// press came to, so no guard is left armed past it. A settle that finds
    /// no aim of its own is a document the press replaced, so long as the
    /// frame's document changed (its loader); anything else is an error.
    pub(crate) fn click_aimed(&mut self, page: &Page, selector: &str, aims: u32, press: fn(&mut Self, &Page, (f64, f64)) -> Result<()>) -> Result<()> {
        let sel = serde_json::to_string(selector)?;
        let mut hit = Vec::new();
        for _ in 0..aims {
            let document = self.document_of(page)?;
            self.next += 1;
            let token = self.next;
            let armed = self.eval(page, &format!("({CLICK_GUARD})(), window.__clickGuard.arm({sel}, {token})"))?;
            let (Some(x), Some(y)) = (armed["at"][0].as_f64(), armed["at"][1].as_f64()) else { bail!("nothing on the page matches {selector}") };
            let missed = match armed["covered"].as_str() {
                Some(cover) => format!("found {cover}, and pressed nothing"),
                None => {
                    let pressed = press(self, page, (x, y));
                    let settled = self.eval(page, &format!("window.__clickGuard?.settle({token}) ?? {{ \"replaced\": true }}"));
                    pressed?;
                    let replaced = |b: &mut Self| b.document_of(page).is_ok_and(|now| now != document);
                    let settled = match settled {
                        Ok(v) => v,
                        Err(e) if replaced(self) => json!({ "replaced": true, "error": e.to_string() }),
                        Err(e) => return Err(e),
                    };
                    if settled["replaced"] == true {
                        anyhow::ensure!(replaced(self), "a click aimed at {selector} lost its aim, its document the same: {settled}");
                        return Ok(());
                    }
                    let Some(missed) = settled["missed"].as_str() else { return Ok(()) };
                    match settled["stopped"] == true {
                        true => format!("would have pressed {missed}, and was stopped"),
                        false => format!("pressed {missed}: no listener here heard it (a frame over the point, the guard's limit)"),
                    }
                }
            };
            println!("      (a click aimed at {selector} {missed})");
            hit.push(missed);
        }
        bail!("a click aimed at {selector} never reached it: {}", hit.join("; then "))
    }

    /// The page's history entry before this one, as Back takes it, and how
    /// its document came, as the browser reports it: the one the
    /// back/forward cache kept (`Page.frameNavigated`'s `type`), or a new
    /// one, answered once its default context is there (as `navigate`'s)
    /// with the browser's reasons it kept none (`Page.backForwardCacheNotUsed`,
    /// in either order with the commit). A page left before it finished
    /// loading is not kept while it still parses (`Loading`), and once
    /// parsed is kept and finishes that load after it is restored, its
    /// first `load` and `pageshow` then (FIN-460).
    pub fn back(&mut self, page: &Page) -> Result<Came> {
        let history = self.send("Page.getNavigationHistory", json!({}), Some(&page.session))?;
        let at = history["currentIndex"].as_u64().context("a page's history names its entry")?;
        anyhow::ensure!(at > 0, "no history entry before this one");
        let entry = history["entries"][at as usize - 1]["id"].clone();
        self.send("Page.enable", json!({}), Some(&page.session))?;
        self.send("Runtime.enable", json!({}), Some(&page.session))?;
        self.next += 1;
        let id = self.next;
        let msg = json!({ "id": id, "method": "Page.navigateToHistoryEntry", "params": { "entryId": entry }, "sessionId": page.session });
        self.ws.send(Message::Text(msg.to_string().into()))?;
        let (mut answered, mut kind, mut why, mut context) = (false, None::<String>, None::<Value>, None::<Value>);
        let t0 = Instant::now();
        while t0.elapsed() < NAVIGATED_MAX {
            let Message::Text(t) = self.ws.read()? else { continue };
            let v = message(&t)?;
            if v["id"].as_u64() == Some(id) {
                if !v["error"].is_null() {
                    bail!("Page.navigateToHistoryEntry: {}", v["error"]);
                }
                answered = true;
            } else if v["sessionId"] == page.session.as_str() {
                let p = &v["params"];
                match v["method"].as_str() {
                    Some("Page.frameNavigated") if p["frame"]["id"] == page.target.as_str() => kind = p["type"].as_str().map(str::to_string),
                    Some("Page.backForwardCacheNotUsed") if p["frameId"] == page.target.as_str() => why = Some(p["notRestoredExplanations"].clone()),
                    Some("Runtime.executionContextCreated") if p["context"]["auxData"]["isDefault"] == true && p["context"]["auxData"]["frameId"] == page.target.as_str() => context = Some(p["context"]["id"].clone()),
                    Some("Runtime.executionContextDestroyed") if context.as_ref() == Some(&p["executionContextId"]) => context = None,
                    Some("Runtime.executionContextsCleared") => context = None,
                    _ => {}
                }
            }
            match kind.as_deref() {
                Some("BackForwardCacheRestore") if answered => return Ok(Came::Restored),
                Some(_) if answered && context.is_some() && why.is_some() => return Ok(Came::Loaded(why.unwrap_or_default())),
                _ => {}
            }
            self.keep(v);
        }
        bail!("back: its document did not come in {NAVIGATED_MAX:.0?} (answered: {answered}, committed as: {kind:?}, the cache's reasons: {why:?})")
    }

    /// The page's (or frame's) document now, as its loader names it: a new
    /// one for each document a navigation brings.
    fn document_of(&mut self, page: &Page) -> Result<String> {
        let tree = self.send("Page.getFrameTree", json!({}), Some(&page.session))?;
        tree["frameTree"]["frame"]["loaderId"].as_str().map(str::to_string).context("a frame tree names its document's loader")
    }

    /// The mouse moved to the middle of the first element `selector`
    /// matches, and no click: the page hears `pointermove`, as a hand's.
    pub fn hover(&mut self, page: &Page, selector: &str) -> Result<()> {
        let at = self.middle_of(page, selector)?;
        self.pointer_at(page, at)
    }

    /// The pointer moved to a point, nothing pressed: what is under it is
    /// hovered.
    pub fn pointer_at(&mut self, page: &Page, (x, y): (f64, f64)) -> Result<()> {
        let moved = json!({ "type": "mouseMoved", "x": x, "y": y, "button": "none", "buttons": 0 });
        self.send("Input.dispatchMouseEvent", moved, Some(&page.session))?;
        Ok(())
    }

    /// A press at a point held until `held` (a page expression) is true or
    /// `timeout` passes, then let go at the same point, as a hand rests on
    /// a button while the page draws it pressed: the click goes to what
    /// holds both the press and the release. Whether `held` came true.
    pub fn press_held(&mut self, page: &Page, (x, y): (f64, f64), held: &str, timeout: Duration) -> Result<bool> {
        let mouse = |kind: &str, buttons: u8| json!({ "type": kind, "x": x, "y": y, "button": "left", "buttons": buttons, "clickCount": 1 });
        self.send("Input.dispatchMouseEvent", mouse("mousePressed", 1), Some(&page.session))?;
        let came = self.until(page, held, timeout);
        self.send("Input.dispatchMouseEvent", mouse("mouseReleased", 0), Some(&page.session))?;
        Ok(came)
    }

    /// The middle of the first element `selector` matches, in the
    /// viewport's coordinates, scrolled into view first.
    fn middle_of(&mut self, page: &Page, selector: &str) -> Result<(f64, f64)> {
        let at = self.eval(
            page,
            &format!("(() => {{ const e = document.querySelector({selector:?}); if (!e) return null; e.scrollIntoView({{ block: 'nearest' }}); const r = e.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; }})()"),
        )?;
        let (Some(x), Some(y)) = (at[0].as_f64(), at[1].as_f64()) else { bail!("nothing on the page matches {selector}") };
        Ok((x, y))
    }
}

/// How many presses `click` makes at its element, each stopped that would
/// have started on another: a page drawn again between an aim and its
/// press moves once, not on every aim; one that never reaches it is covered.
const CLICK_AIMS: u32 = 3;

/// A page's click guard (`window.__clickGuard`), for `click`. Its scope:
/// a press lands on the element it was aimed at, never on another element
/// of the same document that the page, drawing again between the aim and
/// the press, moved under the point.
///
/// Installed by each page `open` makes before its first document's scripts
/// (`Page.addScriptToEvaluateOnNewDocument`), so its listeners are the
/// first of the window's to hear a press. Dormant until `arm(selector,
/// token)`, which scrolls the element into view and answers its middle
/// (`at`), or what is there instead (`covered`: another element, or any
/// frame, the element's own included, or nothing, the element having no
/// box; no press is made). The first trusted
/// `pointerdown` decides: inside the element (the same one, or the one
/// drawn in its place) it is accepted, and the press is the page's, whole;
/// outside, it and the rest of that press are stopped before any other
/// listener. `settle(token)` disarms, whatever came, and answers `reached`
/// (a pointerdown accepted), `missed` (what it pressed instead, `stopped`;
/// or nothing here, a press no listener of this document heard), or
/// `replaced` (no aim of its own: another document). An outgoing document
/// (`pagehide`, into the back/forward cache among them) keeps no aim.
///
/// Its limits, which no lane meets: a frame drawn over the point between
/// the aim and the press takes the press, in a document this guard never
/// reaches (the click then reports a miss, as any press with no pointerdown
/// accepted here, and aims again); and a document attached once loaded (a
/// popup, a frame's own page) gets the guard at its first click, after the
/// listeners it had already put on its window.
const CLICK_GUARD: &str = "() => { if (window.__clickGuard) return; \
    const kinds = ['pointerdown', 'mousedown', 'pointerup', 'mouseup', 'click']; \
    const named = (n) => n?.nodeType === 1 ? `<${n.localName}${n.id ? '#' + n.id : ''}${n.dataset?.key ? ` data-key=\"${n.dataset.key}\"` : ''}>` : String(n); \
    const frames = /^(iframe|frame|object|embed)$/; \
    let aim = null; \
    const check = (ev) => { if (!aim || !ev.isTrusted) return; \
      if (aim.state === 'armed' && ev.type === 'pointerdown') { \
        if (document.querySelector(aim.sel)?.contains(ev.target)) { aim.state = 'reached'; return; } \
        aim.state = 'missed'; aim.missed = named(ev.target); } \
      if (aim.state === 'missed') { ev.preventDefault(); ev.stopImmediatePropagation(); } }; \
    for (const k of kinds) addEventListener(k, check, true); \
    addEventListener('pagehide', () => { aim = null; }); \
    Object.defineProperty(window, '__clickGuard', { value: Object.freeze({ \
      arm(sel, token) { aim = null; const e = document.querySelector(sel); if (!e) return null; \
        e.scrollIntoView({ block: 'nearest' }); const r = e.getBoundingClientRect(); const at = [r.x + r.width / 2, r.y + r.height / 2]; \
        if (!r.width || !r.height) return { at, covered: 'it with no box (hidden, or not drawn)' }; \
        const hit = document.elementFromPoint(...at); if (!hit || !e.contains(hit) || frames.test(hit.localName)) return { at, covered: `${named(hit)} over it` }; \
        aim = { sel, token, state: 'armed', missed: null }; return { at }; }, \
      settle(token) { const a = aim; aim = null; if (a?.token !== token) return { replaced: true }; \
        if (a.state === 'reached') return { reached: true }; \
        return a.state === 'missed' ? { missed: a.missed, stopped: true } : { missed: 'nothing on this page', stopped: false }; }, \
      armed() { return aim !== null; }, \
    }) }); }";

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.profile);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Over https a host cookie is set as the cell sets it there (`__Host-`,
    /// Secure, the host's root); over http, and any other cookie, as named.
    #[test]
    fn a_cookie_is_set_as_its_host_names_it() {
        let c = cookie("https://e2e.finite.place/", "fragment_session", "s");
        assert_eq!((c["name"].as_str(), c["secure"].as_bool(), c["path"].as_str()), (Some("__Host-fragment_session"), Some(true), Some("/")));
        let c = cookie("http://127.0.0.1:8790/", "fragment_session", "s");
        assert_eq!((c["name"].as_str(), c.get("secure")), (Some("fragment_session"), None));
        let c = cookie("https://e2e.finite.place/", "theme", "dark");
        assert_eq!((c["name"].as_str(), c.get("secure")), (Some("theme"), None));
    }

    /// Chrome's own port is read from its profile once it has written it
    /// whole: the port, then its browser's path. A file not there yet, one
    /// line of it, a port 0 or no number, and another path are none.
    #[test]
    fn chromes_port_is_read_from_its_profile() {
        let dir = std::env::temp_dir().join(format!("e2e-devtools-port-{}", fragment_devstack::random_hex(4)));
        std::fs::create_dir_all(&dir).unwrap();
        let with = |text: &str| {
            std::fs::write(dir.join("DevToolsActivePort"), text).unwrap();
            devtools_port(&dir)
        };
        assert_eq!(devtools_port(&dir), None, "not written yet");
        assert_eq!(with("40123\n/devtools/browser/0e1f-a2b3"), Some(40123));
        assert_eq!(with("40123\n/devtools/browser/0e1f-a2b3\n"), Some(40123));
        for half in ["40123", "40123\n", "0\n/devtools/browser/0e1f", "port\n/devtools/browser/0e1f", "40123\n/devtools/page/0e1f"] {
            assert_eq!(with(half), None, "{half:?}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A process's stat is read from its last `)`, whatever its name
    /// holds; its reaped children's time and faults count as its own.
    #[test]
    fn a_process_is_read_from_its_stat() {
        let stat = "8114 (chrome (main) x) S 8000 8114 8000 0 -1 4194560 100 20 3 4 50 7 2 1 20 0 30 0 99 1 2 3\n";
        let p = Process::parse(stat).expect("a stat");
        assert_eq!(p, Process { pid: 8114, ppid: 8000, name: "chrome (main) x".into(), state: 'S', ticks: 60, faults: 120, reads: 7 });
        for bad in ["", "8114 chrome S 8000", "8114 (chrome) S", "x (chrome) S 8000 1 1 0 -1 0 1 1 1 1 1 1 1 1"] {
            assert_eq!(Process::parse(bad), None, "{bad:?}");
        }
    }

    /// A tree is its root and every process under it, however deep, and
    /// nothing beside it; a root that is gone is none.
    #[test]
    fn a_tree_is_its_root_and_all_under_it() {
        let p = |pid, ppid| Process { pid, ppid, name: format!("p{pid}"), state: 'S', ticks: pid as u64, faults: 1, reads: 0 };
        // 10 → 11 → 13 → 14, 10 → 12; 20 → 21 beside it; 1 above it
        let all = vec![p(14, 13), p(1, 0), p(11, 10), p(21, 20), p(10, 1), p(13, 11), p(12, 10), p(20, 1)];
        let tree = Tree::of(10, all.clone()).expect("its tree");
        let mut pids: Vec<u32> = tree.0.iter().map(|p| p.pid).collect();
        pids.sort();
        assert_eq!(pids, [10, 11, 12, 13, 14]);
        assert_eq!(tree.work(), Work { processes: 5, ticks: 60, faults: 5, reads: 0 });
        assert!(Tree::of(99, all).is_none());
    }

    /// Read from `/proc`, a process's tree holds the children it started,
    /// and a process at work (a shell's busy loop) shows its main thread's
    /// CPU time growing; a stopped one's stays as it was.
    #[test]
    #[cfg(target_os = "linux")]
    fn a_working_thread_shows_its_work() {
        struct Killed(std::process::Child);
        impl Drop for Killed {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let child = Killed(Command::new("sh").args(["-c", "while :; do :; done"]).spawn().expect("sh"));
        let pid = child.0.id();
        assert!(Tree::read(std::process::id()).expect("ours").0.iter().any(|p| p.pid == pid), "ours holds the child");
        let main = || Process::read(&format!("/proc/{pid}/task/{pid}/stat")).expect("its main thread");
        let before = main();
        let t0 = Instant::now();
        while main().ticks == before.ticks {
            assert!(t0.elapsed() < Duration::from_secs(10), "a busy loop's CPU time never grew");
        }
        assert!(Command::new("kill").args(["-STOP", &pid.to_string()]).status().is_ok_and(|s| s.success()), "the shell stops");
        while main().state != 'T' {}
        let stopped = main();
        assert_eq!((main().ticks, main().faults), (stopped.ticks, stopped.faults), "a stopped thread does nothing");
    }

    /// Chromes started together each answer on the port each picked and
    /// wrote, never another's. By hand, with a Chrome:
    /// `cargo test -p fragment-e2e chromes_started_together -- --ignored`.
    #[test]
    #[ignore = "needs Chrome"]
    fn chromes_started_together_each_answer_on_their_own_port() {
        let scratch = std::env::temp_dir().join(format!("e2e-chromes-{}", fragment_devstack::random_hex(4)));
        std::fs::create_dir_all(&scratch).unwrap();
        let started: Vec<Browser> = std::thread::scope(|s| {
            let starts: Vec<_> = (0..4).map(|_| s.spawn(|| Browser::launch(&scratch).expect("Chrome starts").expect("a Chrome"))).collect();
            starts.into_iter().map(|t| t.join().expect("a start")).collect()
        });
        let ports: std::collections::BTreeSet<u16> = started.iter().map(|b| devtools_port(&b.profile).expect("its port")).collect();
        assert_eq!(ports.len(), started.len(), "each its own port: {ports:?}");
        drop(started);
        let _ = std::fs::remove_dir_all(&scratch);
    }

    /// A message serde_json reads is read as it is; one holding a body's
    /// bytes as lone surrogates is read with U+FFFD in their place, every
    /// other escape (an escaped backslash before `ud800` among them) kept;
    /// one that is no JSON is still refused.
    #[test]
    fn a_message_with_a_bodys_bytes_is_read() {
        let plain = r#"{"id":3,"result":{"s":"a\"b\\c\u00e9"}}"#;
        assert_eq!(message(plain).unwrap(), serde_json::from_str::<Value>(plain).unwrap());
        let paused = r#"{"method":"Fetch.requestPaused","params":{"requestId":"interception-job-1.0","request":{"postData":"\u0089PNG\ud800\udc00x\udfff","url":"http://x/icon"}}}"#;
        assert!(serde_json::from_str::<Value>(paused).is_err(), "serde_json refuses a lone surrogate");
        let v = message(paused).unwrap();
        assert_eq!(v["params"]["requestId"], "interception-job-1.0");
        assert_eq!(v["params"]["request"]["postData"], "\u{89}PNG\u{fffd}\u{fffd}x\u{fffd}");
        let escaped = r#"{"a":"\\ud800","b":"\udc00"}"#;
        assert_eq!(message(escaped).unwrap(), json!({ "a": "\\ud800", "b": "\u{fffd}" }));
        assert!(message(r#"{"id":"#).is_err());
    }
}
