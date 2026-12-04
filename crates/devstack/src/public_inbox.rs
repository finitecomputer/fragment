//! The public inbox (FIN-1068): the one route a self-hosted box may open to
//! the internet, so a webhook's sender (Slack's Events API, GitHub, Linear)
//! reaches an app's inbox. Tailscale Funnel, on a tailnet node of the box's
//! own, ends the public's TLS and hands each request to this proxy's Unix
//! socket; the proxy forwards a delivery to an app's inbox (`POST
//! /api/f/<name>/inbox`, docs/api.md) to the node's front door, and answers
//! everything else itself, so the platform's pages, sign-in, API and apps
//! never see the public. What it forwards is checked by the platform as any
//! delivery is, before any app code runs: the app's inbox token, or its
//! sender's HMAC (fragment_core::inbox).
//!
//! It forwards a request only when it is all of these:
//! - `POST`, HTTP/1.1, to `/api/f/<a fragment's full name>/inbox`, its
//!   query none or `t=<token>` (the inbox token, as `?t=` carries it).
//!   `/inbox/quiet` is not: it is the platform's own SimpleX doors'
//!   question, and a box runs none;
//! - a body of `Content-Length` bytes, at most `BODY_MAX` (the inbox's own
//!   bound); never chunked, upgraded, or more than one request a
//!   connection (bytes past the body are never read as a request);
//! - from the sender its peer names in `X-Forwarded-For`, within that
//!   sender's share (`Limits`): requests a second, and requests open at
//!   once, so no one sender's slow uploads hold every place. tailscaled
//!   sets that header to the address it heard from, replacing any the
//!   sender sent (its serve proxy's `addProxyForwardedHeaders`), and
//!   nothing but tailscaled is pointed at the socket.
//!
//! It passes on the headers an inbox may read its secret from
//! (`manifest::inbox_header_ok`), the inbox token's and the content type:
//! never a cookie, credentials, or a forwarding, hop-by-hop or Tailscale
//! header. It sets the platform's host and scheme, and the sender's address
//! as nginx does for the tailnet (`CF-Connecting-IP`).
//!
//! Its answers: a delivery the platform took passes back (its status,
//! content type and body: a webhook's handshake, such as Slack's URL check);
//! a refusal is uniform (`answer`), so a stranger learns only taken or not,
//! never whether an app of that name exists. Its log: a line for each
//! delivery forwarded, and refusals counted, said once a minute at most.

use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv6Addr, Shutdown};
use std::os::unix::fs::{FileTypeExt as _, MetadataExt as _, PermissionsExt as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

/// A delivery's body, at most: the inbox's own bound, past which the
/// platform refuses it (413).
pub const BODY_MAX: usize = fragment_proto::limits::RECORD_BODY_MAX_BYTES;
/// A request's head (its line and headers), at most.
pub const HEAD_MAX: usize = 16 * 1024;
/// A request's headers, at most.
pub const HEADERS_MAX: usize = 64;
/// An answer the platform gives a delivery, at most: its `answer` query's
/// result is bounded by `RESULT_MAX_BYTES`; past this the answer is the
/// proxy's 502.
pub const ANSWER_MAX: usize = 2 * fragment_proto::limits::RESULT_MAX_BYTES;
/// How long a sender has to send its head, and then its body.
pub const READ_WAIT: Duration = Duration::from_secs(10);
/// How long the platform has to answer a delivery.
pub const UPSTREAM_WAIT: Duration = Duration::from_secs(30);
/// How long a sender has to take its answer.
pub const WRITE_WAIT: Duration = Duration::from_secs(10);
/// A Unix socket's path, at most, in bytes (`sun_path` is 108, its NUL
/// included, on Linux).
pub const SOCKET_PATH_MAX: usize = 107;

/// Headers never passed on, whatever `inbox_header_ok` says: hop-by-hop,
/// forwarding and proxy headers (the proxy sets its own), and what would
/// change how the platform answers. Lower case.
const DROPPED: [&str; 18] = [
    "connection",
    "keep-alive",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "content-length",
    "expect",
    "forwarded",
    "x-forwarded-for",
    "x-forwarded-host",
    "x-forwarded-proto",
    "x-forwarded-port",
    "x-real-ip",
    "via",
    "accept-encoding",
    "range",
    "if-none-match",
];
/// The inbox token's header, where the platform reads it as it reads
/// `?t=` (docs/api.md, `POST /api/f/{name}/inbox`).
const TOKEN_HEADER: &str = "x-fragment-inbox-token";

/// Header prefixes never passed on: Cloudflare's (the platform reads the
/// sender's address from `cf-connecting-ip`), Tailscale's, and proxies'.
const DROPPED_PREFIXES: [&str; 3] = ["cf-", "tailscale-", "proxy-"];

/// What each sender may send, and how much at once.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    /// Requests a second, each sender, sustained.
    pub per_second: f64,
    /// Requests a sender may send at once, from rest.
    pub burst: f64,
    /// Requests the proxy handles at once; past it, 503.
    pub in_flight: usize,
    /// Requests one sender may have open at once (its body still coming,
    /// or the platform's answer); past it, 429.
    pub per_sender_open: usize,
    /// Senders it remembers; past it, the one idle longest is forgotten.
    pub senders: usize,
}

impl Limits {
    /// A box's: room for a busy Slack workspace's events from each of
    /// Slack's addresses, a flood from any one sender cut to a trickle, and
    /// no one sender holding more than a sixteenth of the places.
    pub const BOX: Limits = Limits { per_second: 10.0, burst: 60.0, in_flight: 128, per_sender_open: 8, senders: 4096 };
}

/// Where it listens, and what it forwards to.
#[derive(Debug, Clone)]
pub struct Options {
    /// Its Unix socket: Funnel's target (`unix:<path>`), made 0600.
    pub socket: PathBuf,
    /// The node's front door, on this machine's loopback.
    pub upstream_port: u16,
    /// The platform's URL (`FRAGMENT_PLATFORM_URL`): the host and scheme
    /// each forwarded request names, as nginx sets them for the tailnet.
    pub platform_url: String,
    pub limits: Limits,
}

/// The proxy, listening until it is dropped; then its socket is removed,
/// if it is still its own (`made`: the file's device and inode).
pub struct PublicInbox {
    socket: PathBuf,
    made: (u64, u64),
    stop: Arc<AtomicBool>,
    accept: Option<JoinHandle<()>>,
}

/// How often its accept looks for a stop, while no one connects.
const STOP_LOOK: Duration = Duration::from_millis(50);

/// What every connection's handler shares.
struct Shared {
    upstream: String,
    host: String,
    scheme: String,
    http: reqwest::blocking::Client,
    limits: Limits,
    senders: Mutex<Senders>,
    in_flight: AtomicUsize,
    /// Each sender's requests open now (`share_key`): at most `in_flight`
    /// entries, each one's while it is open.
    open: Mutex<HashMap<IpAddr, usize>>,
    /// Requests refused since the last line said so: said at most once a
    /// minute, never once each, so the public's scans flood no log.
    quiet: Mutex<Quiet>,
}

impl PublicInbox {
    /// Listens on `opts.socket`, replacing a socket an earlier run left
    /// there. A socket something still answers on (another run, live) is
    /// refused and left be, and so is any other kind of file.
    pub fn start(opts: Options) -> Result<PublicInbox> {
        let path = &opts.socket;
        anyhow::ensure!(path.is_absolute(), "the public inbox's socket is an absolute path, not {}", path.display());
        anyhow::ensure!(path.as_os_str().len() <= SOCKET_PATH_MAX, "the public inbox's socket, {}, is longer than a Unix socket's path may be ({SOCKET_PATH_MAX} bytes)", path.display());
        let platform = reqwest::Url::parse(&opts.platform_url).with_context(|| format!("the platform's URL, {:?}", opts.platform_url))?;
        let host = match (platform.host_str(), platform.port()) {
            (Some(h), Some(p)) => format!("{h}:{p}"),
            (Some(h), None) => h.to_string(),
            (None, _) => anyhow::bail!("the platform's URL, {}, names no host", opts.platform_url),
        };
        match std::fs::symlink_metadata(path) {
            Ok(m) if m.file_type().is_socket() => {
                anyhow::ensure!(!answered(path), "{} is answered, or held by something that won't take a connection: another fragment-box serves the public inbox there", path.display());
                std::fs::remove_file(path).with_context(|| format!("remove the old socket {}", path.display()))?
            }
            Ok(_) => anyhow::bail!("{} is there and is no socket: the public inbox listens there", path.display()),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("read {}", path.display())),
        }
        let listener = UnixListener::bind(path).with_context(|| format!("listen on {}", path.display()))?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).with_context(|| format!("chmod 600 {}", path.display()))?;
        let meta = std::fs::symlink_metadata(path).with_context(|| format!("read {}", path.display()))?;
        // its accept looks for a stop between connections, so a stop never
        // depends on reaching the socket by its path
        listener.set_nonblocking(true)?;
        let http = reqwest::blocking::Client::builder()
            .timeout(UPSTREAM_WAIT)
            .connect_timeout(Duration::from_secs(5))
            // the front door alone, never a proxy the environment names
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let shared = Arc::new(Shared {
            upstream: format!("http://127.0.0.1:{}", opts.upstream_port),
            host,
            scheme: platform.scheme().to_string(),
            http,
            limits: opts.limits,
            senders: Mutex::new(Senders::default()),
            in_flight: AtomicUsize::new(0),
            open: Mutex::new(HashMap::new()),
            quiet: Mutex::new(Quiet::default()),
        });
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let accept = std::thread::Builder::new().name("public-inbox".into()).spawn(move || accept_loop(&listener, &shared, &stopping))?;
        Ok(PublicInbox { socket: path.clone(), made: (meta.dev(), meta.ino()), stop, accept: Some(accept) })
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }
}

/// How long a start waits on the socket already there to answer.
const PROBE_WAIT: Duration = Duration::from_secs(1);

/// Whether something holds the socket at `path` (a live run's): it takes a
/// connection, or never refuses one within `PROBE_WAIT` (a run that stopped
/// taking them, its queue full). Only a socket that refuses at once is an
/// earlier run's, left by a crash. The probe's thread is let go if its
/// connect never ends.
fn answered(path: &Path) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    let p = path.to_path_buf();
    let spawned = std::thread::Builder::new().name("public-inbox-probe".into()).spawn(move || {
        let _ = tx.send(UnixStream::connect(&p).is_ok());
    });
    spawned.is_err() || rx.recv_timeout(PROBE_WAIT).unwrap_or(true)
}

impl Drop for PublicInbox {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // its accept sees the stop within `STOP_LOOK`
        if let Some(t) = self.accept.take() {
            let _ = t.join();
        }
        // its own socket alone: one put there since is another's
        if std::fs::symlink_metadata(&self.socket).is_ok_and(|m| (m.dev(), m.ino()) == self.made) {
            let _ = std::fs::remove_file(&self.socket);
        }
    }
}

fn accept_loop(listener: &UnixListener, shared: &Arc<Shared>, stop: &AtomicBool) {
    // bounded: one turn a connection or a `STOP_LOOK`, until the stop
    loop {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let conn = match listener.accept() {
            Ok((conn, _)) => conn,
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(STOP_LOOK);
                continue;
            }
            Err(e) => {
                println!("public inbox: accept failed: {e}");
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
        };
        // each connection's reads wait, bounded by their own deadlines
        if conn.set_nonblocking(false).is_err() {
            continue;
        }
        let held = shared.in_flight.fetch_add(1, Ordering::SeqCst);
        let guard = InFlight(Arc::clone(shared));
        if held >= shared.limits.in_flight {
            shared.refused_quietly("past the requests at once");
            let _ = respond(&conn, &Answer::refused(503, "busy"));
            drop(guard);
            continue;
        }
        let s = Arc::clone(shared);
        let spawned = std::thread::Builder::new().name("public-inbox-conn".into()).spawn(move || {
            let _guard = guard;
            serve(conn, &s);
        });
        if let Err(e) = spawned {
            println!("public inbox: a connection's thread did not start: {e}");
        }
    }
}

/// One request a connection held: let go as its handler ends.
struct InFlight(Arc<Shared>);

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.in_flight.fetch_sub(1, Ordering::SeqCst);
    }
}

/// What the proxy says back: a status, and a body of its own or the
/// platform's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
    pub retry_after: Option<u64>,
}

impl Answer {
    fn refused(status: u16, error: &str) -> Answer {
        let retry_after = matches!(status, 429 | 503).then_some(1);
        Answer { status, content_type: "application/json".into(), body: format!("{{\"error\":\"{error}\"}}").into_bytes(), retry_after }
    }
}

/// What the platform answered a delivery, as the public is told it: a
/// delivery taken passes back whole; a refusal says only that it was
/// refused (401, 403 and 404 alike: no app of that name, a wrong token and
/// a wrong signature are one answer), too large, or to come back later;
/// anything else is the proxy's 502.
pub fn answer(status: u16, content_type: Option<&str>, body: Vec<u8>, retry_after: Option<&str>) -> Answer {
    match status {
        200..=299 => {
            let content_type = content_type.filter(|t| t.len() <= 200 && t.bytes().all(|b| (0x20..0x7f).contains(&b))).unwrap_or("application/octet-stream");
            Answer { status, content_type: content_type.into(), body, retry_after: None }
        }
        413 => Answer::refused(413, "too_large"),
        429 => {
            let wait = retry_after.and_then(|r| r.trim().parse::<u64>().ok()).filter(|s| *s <= 3600).unwrap_or(60);
            Answer { retry_after: Some(wait), ..Answer::refused(429, "busy") }
        }
        400..=499 => Answer::refused(403, "refused"),
        _ => Answer::refused(502, "unavailable"),
    }
}

/// Why a request went no further than the proxy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Not a delivery to an app's inbox: 404.
    NoRoute(&'static str),
    /// Not HTTP the proxy reads: 400.
    Malformed(&'static str),
    /// No `Content-Length`: 411.
    NoLength,
    /// An `Expect` other than `100-continue`: 417.
    Expectation,
    /// A body past `BODY_MAX`: 413.
    TooLarge,
    /// A head past `HEAD_MAX` or `HEADERS_MAX`: 431.
    HeadTooLarge,
    /// Its head or body not sent within `READ_WAIT`: 408.
    Slow,
    /// Past its sender's share: 429.
    OverShare,
}

impl Refusal {
    fn answer(self) -> Answer {
        match self {
            Refusal::NoRoute(_) => Answer::refused(404, "not_found"),
            Refusal::Malformed(_) => Answer::refused(400, "malformed"),
            Refusal::NoLength => Answer::refused(411, "length_required"),
            Refusal::Expectation => Answer::refused(417, "expectation_failed"),
            Refusal::TooLarge => Answer::refused(413, "too_large"),
            Refusal::HeadTooLarge => Answer::refused(431, "head_too_large"),
            Refusal::Slow => Answer::refused(408, "timeout"),
            Refusal::OverShare => Answer::refused(429, "busy"),
        }
    }

    fn why(self) -> &'static str {
        match self {
            Refusal::NoRoute(why) | Refusal::Malformed(why) => why,
            Refusal::NoLength => "no Content-Length",
            Refusal::Expectation => "an Expect other than 100-continue",
            Refusal::TooLarge => "a body past the inbox's bound",
            Refusal::HeadTooLarge => "a head past its bound",
            Refusal::Slow => "not sent in time",
            Refusal::OverShare => "past its sender's share",
        }
    }
}

/// A delivery the proxy forwards: its fragment, its token if the query
/// names one, the headers it passes on, and its body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub fragment: String,
    pub token: Option<String>,
    pub sender: IpAddr,
    pub headers: Vec<(String, Vec<u8>)>,
    pub body: Vec<u8>,
}

/// The fragment and token a request target names, if it is
/// `/api/f/<full name>/inbox` with no query or `t=<token>`: anything else
/// (another path or query, a label, an encoding, a dot segment, an absolute
/// or asterisk form) is no route.
pub fn route(target: &str) -> Result<(String, Option<String>), Refusal> {
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (target, None),
    };
    let name = path.strip_prefix("/api/f/").and_then(|rest| rest.strip_suffix("/inbox")).ok_or(Refusal::NoRoute("not an app's inbox"))?;
    if !fragment_proto::valid_fragment_name(name) {
        return Err(Refusal::NoRoute("names no fragment in full"));
    }
    let token = match query {
        None => None,
        Some(q) => {
            let t = q.strip_prefix("t=").filter(|t| (1..=128).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_alphanumeric())).ok_or(Refusal::NoRoute("a query other than t=<token>"))?;
            Some(t.to_string())
        }
    };
    Ok((name.to_string(), token))
}

/// Whether a header is passed on: one an inbox may read (lower case, not
/// the platform's or a browser's), and none in `DROPPED`; the content type
/// and the inbox token's are passed on by name.
pub fn passed(name: &str) -> bool {
    name == "content-type"
        || name == TOKEN_HEADER
        || (fragment_core::manifest::inbox_header_ok(name) && !DROPPED.contains(&name) && !DROPPED_PREFIXES.iter().any(|p| name.starts_with(p)))
}

/// The sender a request's `X-Forwarded-For` names (tailscaled sets it to
/// one address): exactly one such header, its last address. An IPv6
/// sender is counted by its /64, which one host may hold whole.
pub fn sender(values: &[&[u8]]) -> Result<IpAddr, Refusal> {
    let [value] = values else { return Err(Refusal::Malformed("not exactly one X-Forwarded-For")) };
    let text = std::str::from_utf8(value).map_err(|_| Refusal::Malformed("an X-Forwarded-For not in ASCII"))?;
    let last = text.rsplit(',').next().unwrap_or("").trim();
    last.parse::<IpAddr>().map_err(|_| Refusal::Malformed("an X-Forwarded-For that names no address"))
}

fn share_key(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(_) => ip,
        IpAddr::V6(v6) => {
            let s = v6.segments();
            IpAddr::V6(Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0))
        }
    }
}

/// Each sender's share: a token bucket, `burst` deep, refilled at
/// `per_second`.
#[derive(Default)]
struct Senders {
    buckets: HashMap<IpAddr, (f64, Instant)>,
}

impl Senders {
    /// Whether `who` may send one more now.
    fn take(&mut self, limits: &Limits, who: IpAddr, now: Instant) -> bool {
        let who = share_key(who);
        if !self.buckets.contains_key(&who) && self.buckets.len() >= limits.senders {
            // bounded: `senders` entries
            if let Some(idle) = self.buckets.iter().min_by_key(|(_, (_, at))| *at).map(|(k, _)| *k) {
                self.buckets.remove(&idle);
            }
        }
        let (tokens, at) = self.buckets.entry(who).or_insert((limits.burst, now));
        let refilled = (*tokens + now.saturating_duration_since(*at).as_secs_f64() * limits.per_second).min(limits.burst);
        *at = now;
        if refilled >= 1.0 {
            *tokens = refilled - 1.0;
            true
        } else {
            *tokens = refilled;
            false
        }
    }
}

/// Refusals since the last line said them, and when that was.
#[derive(Default)]
struct Quiet {
    said: Option<Instant>,
    refused: u64,
}

/// How often refusals are said, at most.
const REFUSALS_SAID_EVERY: Duration = Duration::from_secs(60);

impl Quiet {
    /// One more refused at `now`: how many to say now (this one and those
    /// unsaid before it), or none while a line said some within the
    /// minute. The first ever is said at once.
    fn refuse(&mut self, now: Instant) -> Option<u64> {
        self.refused += 1;
        if self.said.is_some_and(|t| now.saturating_duration_since(t) < REFUSALS_SAID_EVERY) {
            return None;
        }
        self.said = Some(now);
        Some(std::mem::take(&mut self.refused))
    }
}

impl Shared {
    /// A request refused: counted, and said with the latest's reason once
    /// a minute at most.
    fn refused_quietly(&self, why: &str) {
        let said = self.quiet.lock().unwrap_or_else(PoisonError::into_inner).refuse(Instant::now());
        if let Some(n) = said {
            println!("public inbox: refused {n} request(s) since the last such line, the latest {why}");
        }
    }
}

/// One request open of a sender's, let go as it ends.
struct Open<'a> {
    shared: &'a Shared,
    key: IpAddr,
}

impl<'a> Open<'a> {
    /// One more of `who`'s open, unless it has its most open already.
    fn take(shared: &'a Shared, who: IpAddr) -> Result<Open<'a>, Refusal> {
        let key = share_key(who);
        let mut open = shared.open.lock().unwrap_or_else(PoisonError::into_inner);
        let n = open.entry(key).or_insert(0);
        if *n >= shared.limits.per_sender_open {
            return Err(Refusal::OverShare);
        }
        *n += 1;
        Ok(Open { shared, key })
    }
}

impl Drop for Open<'_> {
    fn drop(&mut self) {
        let mut open = self.shared.open.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(n) = open.get_mut(&self.key) {
            *n -= 1;
            if *n == 0 {
                open.remove(&self.key);
            }
        }
    }
}

/// Reads a request from `conn`: its delivery, held open as its sender's
/// until the guard is dropped, or why not. A sender's share is taken as
/// soon as its head names it, before its route is read, so every request
/// it sends counts; its place among its open ones, before its body is
/// read.
fn read_request<'a>(conn: &mut UnixStream, shared: &'a Shared) -> Result<(Delivery, Open<'a>), Refusal> {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let deadline = Instant::now() + READ_WAIT;
    // bounded: HEAD_MAX bytes, READ_WAIT
    let (head_len, delivery) = loop {
        let n = read_some(conn, &mut chunk, deadline)?;
        if n == 0 {
            return Err(Refusal::Malformed("closed before its head ended"));
        }
        buf.extend_from_slice(&chunk[..n]);
        let mut headers = [httparse::EMPTY_HEADER; HEADERS_MAX];
        let mut req = httparse::Request::new(&mut headers);
        match req.parse(&buf) {
            Ok(httparse::Status::Complete(len)) => break (len, head(&req, shared)?),
            Ok(httparse::Status::Partial) if buf.len() >= HEAD_MAX => return Err(Refusal::HeadTooLarge),
            Ok(httparse::Status::Partial) => {}
            Err(httparse::Error::TooManyHeaders) => return Err(Refusal::HeadTooLarge),
            Err(_) => return Err(Refusal::Malformed("not an HTTP/1.1 request")),
        }
        if buf.len() > HEAD_MAX {
            return Err(Refusal::HeadTooLarge);
        }
    };
    let (mut delivery, length, expect_continue) = delivery;
    if head_len > HEAD_MAX {
        return Err(Refusal::HeadTooLarge);
    }
    let open = Open::take(shared, delivery.sender)?;
    if expect_continue && buf.len() == head_len {
        let _ = conn.set_write_timeout(Some(WRITE_WAIT));
        conn.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").map_err(|_| Refusal::Malformed("closed before its body"))?;
    }
    // the body: `length` bytes after the head, and nothing past them read
    let mut body = buf[head_len..].to_vec();
    body.truncate(length);
    let deadline = Instant::now() + READ_WAIT;
    // bounded: `length` (at most BODY_MAX) bytes, READ_WAIT
    while body.len() < length {
        let want = (length - body.len()).min(chunk.len());
        let n = read_some(conn, &mut chunk[..want], deadline)?;
        if n == 0 {
            return Err(Refusal::Malformed("closed before its body ended"));
        }
        body.extend_from_slice(&chunk[..n]);
    }
    delivery.body = body;
    Ok((delivery, open))
}

/// What a request's head says: its delivery (no body yet), its body's
/// length, and whether it waits for a 100 Continue.
fn head(req: &httparse::Request<'_, '_>, shared: &Shared) -> Result<(Delivery, usize, bool), Refusal> {
    if req.version != Some(1) {
        return Err(Refusal::Malformed("not HTTP/1.1"));
    }
    let named = |n: &str| req.headers.iter().filter(|h| h.name.eq_ignore_ascii_case(n)).map(|h| h.value).collect::<Vec<_>>();
    let who = sender(&named("x-forwarded-for"))?;
    if !shared.senders.lock().unwrap_or_else(PoisonError::into_inner).take(&shared.limits, who, Instant::now()) {
        return Err(Refusal::OverShare);
    }
    if req.method != Some("POST") {
        return Err(Refusal::NoRoute("a method other than POST"));
    }
    let (fragment, token) = route(req.path.unwrap_or(""))?;
    if token.is_some() && !named(TOKEN_HEADER).is_empty() {
        return Err(Refusal::Malformed("the inbox token twice, in the query and its header"));
    }
    if !named("transfer-encoding").is_empty() {
        return Err(Refusal::Malformed("a Transfer-Encoding: a body of Content-Length bytes alone"));
    }
    if !named("upgrade").is_empty() {
        return Err(Refusal::NoRoute("an upgrade"));
    }
    let length = match named("content-length").as_slice() {
        [] => return Err(Refusal::NoLength),
        [one] if !one.is_empty() && one.len() <= 10 && one.iter().all(u8::is_ascii_digit) => std::str::from_utf8(one).ok().and_then(|s| s.parse::<usize>().ok()).ok_or(Refusal::Malformed("a Content-Length past reading"))?,
        _ => return Err(Refusal::Malformed("not exactly one Content-Length, in digits")),
    };
    if length > BODY_MAX {
        return Err(Refusal::TooLarge);
    }
    let expect_continue = match named("expect").as_slice() {
        [] => false,
        [one] if one.eq_ignore_ascii_case(b"100-continue") => true,
        _ => return Err(Refusal::Expectation),
    };
    let mut headers = vec![];
    for h in req.headers.iter() {
        let name = h.name.to_ascii_lowercase();
        if passed(&name) {
            if reqwest::header::HeaderValue::from_bytes(h.value).is_err() {
                return Err(Refusal::Malformed("a header value HTTP doesn't allow"));
            }
            headers.push((name, h.value.to_vec()));
        }
    }
    Ok((Delivery { fragment, token, sender: who, headers, body: vec![] }, length, expect_continue))
}

/// Reads what `conn` has, waiting until `deadline` at most.
fn read_some(conn: &mut UnixStream, buf: &mut [u8], deadline: Instant) -> Result<usize, Refusal> {
    let left = deadline.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()).ok_or(Refusal::Slow)?;
    conn.set_read_timeout(Some(left)).map_err(|_| Refusal::Slow)?;
    match conn.read(buf) {
        Ok(n) => Ok(n),
        Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => Err(Refusal::Slow),
        Err(_) => Err(Refusal::Malformed("its connection failed")),
    }
}

/// Forwards `d` to the node's front door: its answer, as the public is
/// told it (`answer`).
fn forward(d: &Delivery, shared: &Shared) -> Result<Answer, String> {
    // the token a query carried goes on in its header, so no URL past here
    // (the node's front door logs its requests' targets) holds it
    let url = format!("{}/api/f/{}/inbox", shared.upstream, d.fragment);
    let sender = d.sender.to_string();
    let mut req = shared
        .http
        .post(url)
        .header(reqwest::header::HOST, &shared.host)
        .header("x-forwarded-host", &shared.host)
        .header("x-forwarded-proto", &shared.scheme)
        .header("x-forwarded-for", &sender)
        .header("cf-connecting-ip", &sender);
    for (name, value) in &d.headers {
        req = req.header(name.as_str(), value.as_slice());
    }
    if let Some(t) = &d.token {
        req = req.header(TOKEN_HEADER, t.as_str());
    }
    // its errors are said without their URL, which names the app
    let resp = req.body(d.body.clone()).send().map_err(|e| format!("the platform did not answer: {}", e.without_url()))?;
    let status = resp.status().as_u16();
    let text = |h: &str| resp.headers().get(h).and_then(|v| v.to_str().ok()).map(str::to_string);
    let (content_type, retry_after) = (text("content-type"), text("retry-after"));
    let mut body = vec![];
    // bounded: ANSWER_MAX + 1 bytes
    resp.take(ANSWER_MAX as u64 + 1).read_to_end(&mut body).map_err(|e| format!("the platform's answer was cut off ({:?})", e.kind()))?;
    if body.len() > ANSWER_MAX {
        return Err(format!("the platform's answer is past {ANSWER_MAX} bytes"));
    }
    Ok(answer(status, content_type.as_deref(), body, retry_after.as_deref()))
}

fn serve(mut conn: UnixStream, shared: &Shared) {
    let t0 = Instant::now();
    // a sender's place is held until its answer is written, as long as
    // the connection is
    let (answered, _open) = match read_request(&mut conn, shared) {
        Ok((d, open)) => {
            let a = forward(&d, shared).unwrap_or_else(|why| {
                println!("public inbox: {}: {why}", d.fragment);
                Answer::refused(502, "unavailable")
            });
            println!("public inbox: POST {} {} ({}ms) from {}", d.fragment, a.status, t0.elapsed().as_millis(), d.sender);
            (a, Some(open))
        }
        Err(r) => {
            let a = r.answer();
            shared.refused_quietly(&format!("{} ({})", a.status, r.why()));
            (a, None)
        }
    };
    let _ = respond(&conn, &answered);
}

/// Writes `a` as an HTTP/1.1 answer, and closes the connection.
fn respond(mut conn: &UnixStream, a: &Answer) -> std::io::Result<()> {
    let reason = match a.status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        408 => "Request Timeout",
        411 => "Length Required",
        413 => "Content Too Large",
        417 => "Expectation Failed",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "",
    };
    conn.set_write_timeout(Some(WRITE_WAIT))?;
    let mut head = format!(
        "HTTP/1.1 {} {reason}\r\ncontent-type: {}\r\ncontent-length: {}\r\ncache-control: no-store\r\nx-content-type-options: nosniff\r\nconnection: close\r\n",
        a.status,
        a.content_type,
        a.body.len()
    );
    if let Some(s) = a.retry_after {
        head.push_str(&format!("retry-after: {s}\r\n"));
    }
    head.push_str("\r\n");
    conn.write_all(head.as_bytes())?;
    conn.write_all(&a.body)?;
    conn.flush()?;
    conn.shutdown(Shutdown::Both)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::mpsc;

    /// A stand-in for the node's front door: it records each request it
    /// reads whole (head and body), and answers each with `answer`.
    struct Upstream {
        port: u16,
        seen: mpsc::Receiver<Vec<u8>>,
    }

    fn upstream(answer: &'static str) -> Upstream {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, seen) = mpsc::channel();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut conn) = conn else { return };
                let tx = tx.clone();
                std::thread::spawn(move || {
                    let mut buf = vec![];
                    let mut chunk = [0u8; 4096];
                    conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                    loop {
                        let n = conn.read(&mut chunk).unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        let mut headers = [httparse::EMPTY_HEADER; 64];
                        let mut req = httparse::Request::new(&mut headers);
                        if let Ok(httparse::Status::Complete(len)) = req.parse(&buf) {
                            let length: usize = req.headers.iter().find(|h| h.name.eq_ignore_ascii_case("content-length")).map_or(0, |h| std::str::from_utf8(h.value).unwrap().parse().unwrap());
                            if buf.len() >= len + length {
                                break;
                            }
                        }
                    }
                    let _ = tx.send(buf);
                    let _ = conn.write_all(answer.as_bytes());
                });
            }
        });
        Upstream { port, seen }
    }

    const NAME: &str = "hooks--k3x9";
    const PLATFORM: &str = "https://chat.example.net";

    fn scratch_socket() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pi-{}", crate::random_hex(4)));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("inbox.sock")
    }

    fn proxy(up: &Upstream, limits: Limits) -> PublicInbox {
        PublicInbox::start(Options { socket: scratch_socket(), upstream_port: up.port, platform_url: PLATFORM.into(), limits }).unwrap()
    }

    /// Sends `raw` to the proxy whole, and reads its answer to the end:
    /// its status, its head and its body.
    fn send(p: &PublicInbox, raw: &[u8]) -> (u16, String, Vec<u8>) {
        let mut c = UnixStream::connect(p.socket()).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let _ = c.write_all(raw);
        let _ = c.shutdown(Shutdown::Write);
        let mut out = vec![];
        let _ = c.read_to_end(&mut out);
        let split = out.windows(4).position(|w| w == b"\r\n\r\n").map_or(out.len(), |i| i + 4);
        let head = String::from_utf8_lossy(&out[..split]).to_string();
        let status = head.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
        (status, head, out[split..].to_vec())
    }

    fn delivery(target: &str, extra: &str, body: &str) -> Vec<u8> {
        format!("POST {target} HTTP/1.1\r\nhost: localhost\r\nx-forwarded-for: 203.0.113.7\r\ncontent-type: application/json\r\n{extra}content-length: {}\r\n\r\n{body}", body.len()).into_bytes()
    }

    fn none_seen(up: &Upstream) -> bool {
        up.seen.recv_timeout(Duration::from_millis(300)).is_err()
    }

    /// Goal: a signed webhook's delivery to an app's inbox reaches the
    /// platform as it was sent, under the platform's own host and scheme,
    /// from the sender tailscaled named; its secret's headers and its body
    /// whole, and nothing that would pass as a session, a credential or
    /// another proxy's word. The platform's answer (Slack's challenge) comes
    /// back with its type. Replay: the same delivery again is forwarded
    /// again (the platform's to judge).
    #[test]
    fn a_delivery_reaches_the_inbox_as_sent() {
        let up = upstream("HTTP/1.1 200 OK\r\ncontent-type: text/plain; charset=utf-8\r\nset-cookie: s=1\r\nx-fragment-ref: abc\r\ncontent-length: 9\r\nconnection: close\r\n\r\nchallenge");
        let p = proxy(&up, Limits::BOX);
        let body = r#"{"type":"url_verification","challenge":"challenge"}"#;
        let extra = "x-slack-signature: v0=ab12\r\nx-slack-request-timestamp: 1790000000\r\ncookie: session=x\r\nauthorization: Bearer y\r\nx-forwarded-host: evil.example\r\ncf-connecting-ip: 10.0.0.1\r\ntailscale-user-login: someone\r\nx-fragment-hops: 3\r\nforwarded: for=1.2.3.4\r\nconnection: keep-alive\r\n";
        for round in 0..2 {
            let (status, head, answered) = send(&p, &delivery(&format!("/api/f/{NAME}/inbox"), extra, body));
            assert_eq!((status, answered.as_slice()), (200, b"challenge".as_slice()), "round {round}: {head}");
            assert!(head.contains("content-type: text/plain; charset=utf-8"), "{head}");
            assert!(!head.contains("set-cookie") && !head.contains("x-fragment-ref"), "only the type passes back: {head}");
            let seen = String::from_utf8(up.seen.recv_timeout(Duration::from_secs(5)).unwrap()).unwrap();
            let lower = seen.to_ascii_lowercase();
            assert!(seen.starts_with(&format!("POST /api/f/{NAME}/inbox HTTP/1.1\r\n")), "{seen}");
            for present in ["host: chat.example.net\r\n", "x-forwarded-host: chat.example.net\r\n", "x-forwarded-proto: https\r\n", "x-forwarded-for: 203.0.113.7\r\n", "cf-connecting-ip: 203.0.113.7\r\n", "x-slack-signature: v0=ab12\r\n", "x-slack-request-timestamp: 1790000000\r\n", "content-type: application/json\r\n"] {
                assert!(lower.contains(present), "{present:?} not in {seen}");
            }
            for absent in ["cookie", "authorization", "evil.example", "10.0.0.1", "tailscale", "x-fragment-hops", "forwarded: for", "keep-alive"] {
                assert!(!lower.contains(absent), "{absent:?} in {seen}");
            }
            assert!(seen.ends_with(body), "{seen}");
            assert!(none_seen(&up), "one request forwarded for one sent");
        }
    }

    /// Goal: the inbox token, as `?t=` carries it, goes on in its header,
    /// so no URL past the proxy holds it (the node's front door logs its
    /// requests' targets); one in its header goes on as it came; both at
    /// once is malformed; any other query is no route.
    #[test]
    fn its_token_goes_on_in_its_header_alone() {
        let up = upstream("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 11\r\n\r\n{\"ok\":true}");
        let p = proxy(&up, Limits::BOX);
        let token = "0123456789abcdef0123456789abcdef";
        let (status, _, _) = send(&p, &delivery(&format!("/api/f/{NAME}/inbox?t={token}"), "", "{}"));
        assert_eq!(status, 200);
        let seen = String::from_utf8(up.seen.recv_timeout(Duration::from_secs(5)).unwrap()).unwrap();
        assert!(seen.starts_with(&format!("POST /api/f/{NAME}/inbox HTTP/1.1\r\n")), "{seen}");
        assert!(seen.to_ascii_lowercase().contains(&format!("x-fragment-inbox-token: {token}\r\n")), "{seen}");
        assert_eq!(seen.matches(token).count(), 1, "once, in its header: {seen}");
        let (status, _, _) = send(&p, &delivery(&format!("/api/f/{NAME}/inbox"), &format!("x-fragment-inbox-token: {token}\r\n"), "{}"));
        assert_eq!(status, 200);
        let seen = String::from_utf8(up.seen.recv_timeout(Duration::from_secs(5)).unwrap()).unwrap();
        assert!(seen.starts_with(&format!("POST /api/f/{NAME}/inbox HTTP/1.1\r\n")) && seen.contains(token), "{seen}");
        let (status, _, _) = send(&p, &delivery(&format!("/api/f/{NAME}/inbox?t={token}"), &format!("x-fragment-inbox-token: {token}\r\n"), "{}"));
        assert_eq!(status, 400, "both at once");
        for q in ["t=a&x=1", "x=1", "t=", "t=a%2Fb", "t=../x"] {
            let (status, _, _) = send(&p, &delivery(&format!("/api/f/{NAME}/inbox?{q}"), "", "{}"));
            assert_eq!(status, 404, "{q}");
        }
        assert!(none_seen(&up));
    }

    /// Goal: nothing but a delivery to an app's inbox reaches the platform:
    /// its pages, sign-in, API and apps, other methods and paths, and every
    /// way of dressing one up as another, are answered by the proxy alone,
    /// and the platform sees none of them.
    #[test]
    fn nothing_else_reaches_the_platform() {
        let up = upstream("HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n");
        let p = proxy(&up, Limits { per_second: 1000.0, burst: 1000.0, ..Limits::BOX });
        let get = |target: &str| format!("GET {target} HTTP/1.1\r\nhost: localhost\r\nx-forwarded-for: 203.0.113.7\r\n\r\n").into_bytes();
        let mut refused: Vec<(Vec<u8>, u16)> = vec![];
        // the platform's pages, sign-in, the API, an app's page
        for target in ["/", "/index.html", "/settings", "/auth/login", "/auth/callback?code=x", "/api/cli/begin", "/api/fragments", "/api/admin/people", "/api/f/hooks--k3x9/status", "/api/f/hooks--k3x9/members", "/f/hooks--k3x9/", "/api/f/hooks--k3x9/inbox"] {
            refused.push((get(target), 404));
        }
        for target in [
            "/api/fragments",
            "/api/admin/computers/sleep-running",
            "/api/f/hooks--k3x9/inbox/quiet",
            "/api/f/hooks--k3x9/inbox/",
            "/api/f/hooks--k3x9/members",
            "/api/f/hooks/inbox",
            "/api/f/HOOKS--k3x9/inbox",
            "/api/f/hooks--k3x9/../x--abcd/inbox",
            "/api/f/x--abcd/../hooks--k3x9/inbox",
            "/api/f/hooks--k3x9%2Finbox",
            "/api/f/hooks--k3x9/inbox%00",
            "/api/f/hooks--k3x9/inbox;x",
            "/api/f/hooks--k3x9/inbox#x",
            "//api/f/hooks--k3x9/inbox",
            "/api/f//hooks--k3x9/inbox",
            "/API/F/hooks--k3x9/inbox",
            "http://chat.example.net/api/f/hooks--k3x9/inbox",
            "http://chat.example.net/api/admin/people",
            "*",
        ] {
            refused.push((delivery(target, "", "{}"), 404));
        }
        for method in ["PUT", "DELETE", "PATCH", "OPTIONS", "HEAD", "CONNECT", "post"] {
            refused.push((format!("{method} /api/f/{NAME}/inbox HTTP/1.1\r\nx-forwarded-for: 203.0.113.7\r\ncontent-length: 2\r\n\r\n{{}}").into_bytes(), 404));
        }
        let inbox = format!("/api/f/{NAME}/inbox");
        // upgrades, smuggling and framing
        refused.push((delivery(&inbox, "upgrade: websocket\r\nconnection: upgrade\r\n", "{}"), 404));
        refused.push((format!("POST {inbox} HTTP/1.1\r\nx-forwarded-for: 203.0.113.7\r\ntransfer-encoding: chunked\r\n\r\n2\r\n{{}}\r\n0\r\n\r\n").into_bytes(), 400));
        refused.push((delivery(&inbox, "transfer-encoding: chunked\r\n", "{}"), 400));
        refused.push((delivery(&inbox, "content-length: 2\r\n", "{}"), 400));
        refused.push((format!("POST {inbox} HTTP/1.1\r\nx-forwarded-for: 203.0.113.7\r\ncontent-length: +2\r\n\r\n{{}}").into_bytes(), 400));
        refused.push((format!("POST {inbox} HTTP/1.1\r\nx-forwarded-for: 203.0.113.7\r\n\r\n").into_bytes(), 411));
        refused.push((format!("POST {inbox} HTTP/1.0\r\nx-forwarded-for: 203.0.113.7\r\ncontent-length: 2\r\n\r\n{{}}").into_bytes(), 400));
        refused.push((format!("POST {inbox} HTTP/1.1\r\nx-forwarded-for: 203.0.113.7\r\ncontent-length: {}\r\n\r\n", BODY_MAX + 1).into_bytes(), 413));
        refused.push((delivery(&inbox, "expect: something-else\r\n", "{}"), 417));
        refused.push((delivery(&inbox, &format!("x-big: {}\r\n", "a".repeat(HEAD_MAX)), "{}"), 431));
        refused.push(((0..HEADERS_MAX + 1).fold(format!("POST {inbox} HTTP/1.1\r\nx-forwarded-for: 203.0.113.7\r\n"), |h, i| format!("{h}x-h{i}: v\r\n")).into_bytes(), 431));
        refused.push((b"\x16\x03\x01\x02\x00\x01\x00\x01\xfc\x03\x03".to_vec(), 400));
        refused.push((b"POST\r\n\r\n".to_vec(), 400));
        // no sender, or two
        refused.push((format!("POST {inbox} HTTP/1.1\r\ncontent-length: 2\r\n\r\n{{}}").into_bytes(), 400));
        refused.push((format!("POST {inbox} HTTP/1.1\r\nx-forwarded-for: 203.0.113.7\r\nx-forwarded-for: 203.0.113.8\r\ncontent-length: 2\r\n\r\n{{}}").into_bytes(), 400));
        refused.push((format!("POST {inbox} HTTP/1.1\r\nx-forwarded-for: nobody\r\ncontent-length: 2\r\n\r\n{{}}").into_bytes(), 400));
        // a body cut short
        refused.push((format!("POST {inbox} HTTP/1.1\r\nx-forwarded-for: 203.0.113.7\r\ncontent-length: 10\r\n\r\n{{}}").into_bytes(), 400));
        for (raw, want) in &refused {
            let (status, head, body) = send(&p, raw);
            assert_eq!(status, *want, "{}: {head}", String::from_utf8_lossy(&raw[..raw.len().min(120)]));
            assert!(body.starts_with(b"{\"error\":\""), "its own body: {}", String::from_utf8_lossy(&body));
        }
        assert!(none_seen(&up), "the platform saw a request it should not have");
    }

    /// Goal: one request a connection: a second, pipelined behind a
    /// delivery, is never read as a request, and the platform gets the
    /// delivery's body alone.
    #[test]
    fn a_request_behind_a_delivery_is_never_read() {
        let up = upstream("HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n");
        let p = proxy(&up, Limits::BOX);
        let mut raw = delivery(&format!("/api/f/{NAME}/inbox"), "", "{}");
        raw.extend_from_slice(b"GET /api/admin/people HTTP/1.1\r\nhost: chat.example.net\r\n\r\n");
        let (status, _, _) = send(&p, &raw);
        assert_eq!(status, 200);
        let seen = String::from_utf8(up.seen.recv_timeout(Duration::from_secs(5)).unwrap()).unwrap();
        assert!(seen.ends_with("\r\n\r\n{}") && !seen.contains("/api/admin"), "{seen}");
        assert!(none_seen(&up));
    }

    /// Goal: what the platform says of a delivery it refused is one answer
    /// to the public, whether no app has that name, the token is wrong or
    /// the signature is: 403. Too large and slow down keep their meaning;
    /// anything else is the proxy's 502, and nothing of the platform's
    /// answer passes but a taken delivery's.
    #[test]
    fn refusals_say_nothing_of_which_apps_exist() {
        for (status, retry, want, want_retry) in [(401, None, 403, None), (403, None, 403, None), (404, None, 403, None), (400, None, 403, None), (402, None, 403, None), (409, None, 403, None), (413, None, 413, None), (429, Some("30"), 429, Some(30)), (429, Some("soon"), 429, Some(60)), (500, None, 502, None), (503, None, 502, None), (302, None, 502, None)] {
            let a = answer(status, Some("application/json"), b"{\"error\":\"not_found\",\"message\":\"no fragment hooks--k3x9\"}".to_vec(), retry);
            assert_eq!((a.status, a.retry_after), (want, want_retry), "{status}");
            assert!(!String::from_utf8_lossy(&a.body).contains("hooks"), "{status}: {:?}", a.body);
        }
        let taken = answer(200, Some("application/json"), b"{\"ok\":true,\"seq\":3}".to_vec(), None);
        assert_eq!((taken.status, taken.body.as_slice()), (200, b"{\"ok\":true,\"seq\":3}".as_slice()));
        assert_eq!(answer(200, Some("text/plain\r\nset-cookie: x"), vec![], None).content_type, "application/octet-stream", "a type no header may hold");
        // the same, end to end: a 404 from the platform is the public's 403
        let up = upstream("HTTP/1.1 404 Not Found\r\ncontent-type: application/json\r\ncontent-length: 44\r\n\r\n{\"error\":\"not_found\",\"message\":\"no fragment\"}");
        let p = proxy(&up, Limits::BOX);
        let (status, _, body) = send(&p, &delivery(&format!("/api/f/{NAME}/inbox"), "", "{}"));
        assert_eq!((status, body.as_slice()), (403, b"{\"error\":\"refused\"}".as_slice()));
        // the platform down: 502, said by the proxy
        let gone = { let l = TcpListener::bind("127.0.0.1:0").unwrap(); l.local_addr().unwrap().port() };
        let p = PublicInbox::start(Options { socket: scratch_socket(), upstream_port: gone, platform_url: PLATFORM.into(), limits: Limits::BOX }).unwrap();
        let (status, _, _) = send(&p, &delivery(&format!("/api/f/{NAME}/inbox"), "", "{}"));
        assert_eq!(status, 502);
    }

    /// Goal: a delivery the platform doesn't answer is said in the log
    /// without its inbox token: the reason names the app, never the URL
    /// the token rides in.
    #[test]
    fn a_failed_forward_never_says_its_token() {
        let gone = {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let shared = Shared {
            upstream: format!("http://127.0.0.1:{gone}"),
            host: "chat.example.net".into(),
            scheme: "https".into(),
            http: reqwest::blocking::Client::builder().no_proxy().build().unwrap(),
            limits: Limits::BOX,
            senders: Mutex::new(Senders::default()),
            in_flight: AtomicUsize::new(0),
            open: Mutex::new(HashMap::new()),
            quiet: Mutex::new(Quiet::default()),
        };
        let token = "0123456789abcdef0123456789abcdef";
        let d = Delivery { fragment: NAME.into(), token: Some(token.into()), sender: "203.0.113.7".parse().unwrap(), headers: vec![], body: b"{}".to_vec() };
        let why = forward(&d, &shared).unwrap_err();
        assert!(!why.contains(token), "the token in the log: {why}");
        assert!(why.contains("did not answer"), "{why}");
    }

    /// Goal: each sender's share: a burst from rest, then its rate; past it
    /// 429, refused before its route is read; another sender keeps its own
    /// share, an IPv6 sender's /64 is one sender, and the senders
    /// remembered are bounded.
    #[test]
    fn each_sender_has_its_share() {
        let limits = Limits { per_second: 1.0, burst: 3.0, in_flight: 32, per_sender_open: 8, senders: 2 };
        let mut s = Senders::default();
        let t0 = Instant::now();
        let a: IpAddr = "203.0.113.7".parse().unwrap();
        let b: IpAddr = "198.51.100.1".parse().unwrap();
        assert_eq!((0..4).map(|_| s.take(&limits, a, t0)).collect::<Vec<_>>(), [true, true, true, false]);
        assert!(s.take(&limits, b, t0), "another sender's share is its own");
        assert!(s.take(&limits, a, t0 + Duration::from_secs(1)), "refilled at its rate");
        assert!(!s.take(&limits, a, t0 + Duration::from_secs(1)));
        let six: IpAddr = "2001:db8:1:2::1".parse().unwrap();
        let same64: IpAddr = "2001:db8:1:2:ffff::9".parse().unwrap();
        for _ in 0..3 {
            assert!(s.take(&limits, six, t0));
        }
        assert!(!s.take(&limits, same64, t0), "one /64, one share");
        assert!(s.buckets.len() <= limits.senders, "{}", s.buckets.len());
        // through the proxy: refused before the route is read
        let up = upstream("HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n");
        let p = proxy(&up, limits);
        let statuses: Vec<u16> = (0..4).map(|_| send(&p, &delivery("/nowhere", "", "{}")).0).collect();
        assert_eq!(statuses, [404, 404, 404, 429]);
        let (status, head, _) = send(&p, &delivery(&format!("/api/f/{NAME}/inbox"), "", "{}"));
        assert_eq!(status, 429, "{head}");
        assert!(head.contains("retry-after: 1\r\n"), "{head}");
        assert!(none_seen(&up));
    }

    /// Goal: the requests handled at once are bounded: past them, 503 at
    /// once, and the platform is not asked; as they end, room comes back.
    #[test]
    fn requests_at_once_are_bounded() {
        let up = upstream("HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n");
        let p = proxy(&up, Limits { in_flight: 2, ..Limits::BOX });
        // two senders that never finish their heads hold both places
        let held: Vec<UnixStream> = (0..2).map(|_| {
            let mut c = UnixStream::connect(p.socket()).unwrap();
            c.write_all(b"POST /api/f/").unwrap();
            c
        }).collect();
        std::thread::sleep(Duration::from_millis(200));
        let (status, _, _) = send(&p, &delivery(&format!("/api/f/{NAME}/inbox"), "", "{}"));
        assert_eq!(status, 503);
        drop(held);
        let deadline = Instant::now() + Duration::from_secs(5);
        // bounded: five seconds
        let status = loop {
            let (status, _, _) = send(&p, &delivery(&format!("/api/f/{NAME}/inbox"), "", "{}"));
            if status != 503 || Instant::now() > deadline {
                break status;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        assert_eq!(status, 200);
    }

    /// Goal: no one sender holds more than its places: past its open
    /// requests (bodies still coming), its next is 429 at once, and
    /// another sender's delivery goes on; as one ends, its place comes back.
    #[test]
    fn one_sender_holds_no_more_than_its_places() {
        let up = upstream("HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n");
        let p = proxy(&up, Limits { per_sender_open: 2, ..Limits::BOX });
        let slow = || {
            let mut c = UnixStream::connect(p.socket()).unwrap();
            c.write_all(format!("POST /api/f/{NAME}/inbox HTTP/1.1\r\nx-forwarded-for: 203.0.113.7\r\ncontent-length: 10\r\n\r\n{{}}").as_bytes()).unwrap();
            c
        };
        let held = vec![slow(), slow()];
        std::thread::sleep(Duration::from_millis(300));
        let (status, head, _) = send(&p, &delivery(&format!("/api/f/{NAME}/inbox"), "", "{}"));
        assert_eq!(status, 429, "its third at once: {head}");
        let other = format!("POST /api/f/{NAME}/inbox HTTP/1.1\r\nx-forwarded-for: 198.51.100.1\r\ncontent-length: 2\r\n\r\n{{}}");
        assert_eq!(send(&p, other.as_bytes()).0, 200, "another sender's goes on");
        drop(held);
        let deadline = Instant::now() + Duration::from_secs(5);
        // bounded: five seconds
        let status = loop {
            let (status, _, _) = send(&p, &delivery(&format!("/api/f/{NAME}/inbox"), "", "{}"));
            if status == 200 || Instant::now() > deadline {
                break status;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        assert_eq!(status, 200, "its places came back");
    }

    /// Goal: a sender who waits for 100 Continue (Go's proxies may) is told
    /// to go on, and its delivery is forwarded whole.
    #[test]
    fn a_sender_waiting_for_continue_goes_on() {
        let up = upstream("HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n");
        let p = proxy(&up, Limits::BOX);
        let mut c = UnixStream::connect(p.socket()).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        c.write_all(format!("POST /api/f/{NAME}/inbox HTTP/1.1\r\nx-forwarded-for: 203.0.113.7\r\nexpect: 100-continue\r\ncontent-length: 2\r\n\r\n").as_bytes()).unwrap();
        let mut interim = [0u8; 25];
        c.read_exact(&mut interim).unwrap();
        assert_eq!(&interim, b"HTTP/1.1 100 Continue\r\n\r\n");
        c.write_all(b"{}").unwrap();
        let mut out = String::new();
        let _ = c.read_to_string(&mut out);
        assert!(out.starts_with("HTTP/1.1 200 OK"), "{out}");
        assert!(up.seen.recv_timeout(Duration::from_secs(5)).unwrap().ends_with(b"{}"));
    }

    /// Goal: a restart listens again where the last run's socket was left
    /// (a crash leaves it, answering no one), made 0600; a socket a live
    /// run answers on is refused and left be, so a second run never takes
    /// the inbox from the first; a stop is prompt, and removes its own
    /// socket alone, never one put there since; a file there that is no
    /// socket is refused, never removed; a path too long for a socket is
    /// refused before anything listens.
    #[test]
    fn a_restart_listens_where_the_last_run_left_its_socket() {
        use std::os::unix::fs::PermissionsExt as _;
        let up = upstream("HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n");
        let socket = scratch_socket();
        let opts = Options { socket: socket.clone(), upstream_port: up.port, platform_url: PLATFORM.into(), limits: Limits::BOX };
        // a crash: its socket stays, and no one answers on it
        drop(UnixListener::bind(&socket).unwrap());
        assert!(socket.exists());
        let second = PublicInbox::start(opts.clone()).unwrap();
        // a second run while it serves: refused, and the first serves on
        let e = PublicInbox::start(opts.clone()).err().unwrap();
        assert!(e.to_string().contains("another fragment-box"), "{e}");
        assert_eq!(send(&second, &delivery(&format!("/api/f/{NAME}/inbox"), "", "{}")).0, 200, "the first still serves");
        assert_eq!(std::fs::metadata(&socket).unwrap().permissions().mode() & 0o777, 0o600);
        let t0 = Instant::now();
        drop(second);
        assert!(t0.elapsed() < Duration::from_secs(2), "a stop is prompt: {:?}", t0.elapsed());
        assert!(!socket.exists(), "a stop removes its socket");
        // one put there since is another's: a stop leaves it, promptly
        let third = PublicInbox::start(opts.clone()).unwrap();
        std::fs::remove_file(&socket).unwrap();
        let other = UnixListener::bind(&socket).unwrap();
        let t0 = Instant::now();
        drop(third);
        assert!(t0.elapsed() < Duration::from_secs(2), "a stop needs no path to reach it: {:?}", t0.elapsed());
        assert!(socket.exists(), "another's socket is left be");
        drop(other);
        std::fs::remove_file(&socket).unwrap();
        // a run that stopped taking connections, its queue full (a backlog
        // of none, filled): a start waits on it a second at most, and
        // refuses, leaving it be
        let stuck = full_listener(&socket);
        let t0 = Instant::now();
        let e = PublicInbox::start(opts.clone()).err().unwrap();
        assert!(t0.elapsed() < Duration::from_secs(3) && e.to_string().contains("another fragment-box"), "{e} after {:?}", t0.elapsed());
        assert!(socket.exists());
        // SAFETY: the listener's own fd, closed once; its waiting connects
        // fail as it closes
        unsafe { libc::close(stuck) };
        std::fs::remove_file(&socket).unwrap();
        std::fs::write(&socket, "not a socket").unwrap();
        let e = PublicInbox::start(opts.clone()).err().unwrap();
        assert!(e.to_string().contains("no socket"), "{e}");
        assert_eq!(std::fs::read_to_string(&socket).unwrap(), "not a socket");
        let long = PathBuf::from(format!("/{}/inbox.sock", "d".repeat(SOCKET_PATH_MAX)));
        assert!(PublicInbox::start(Options { socket: long, ..opts }).err().unwrap().to_string().contains("longer"));
    }

    /// Goal: refusals are said once a minute at most, each line counting
    /// those unsaid before it, so a scan floods no log; the first is said
    /// at once.
    #[test]
    fn refusals_are_said_once_a_minute() {
        let mut q = Quiet::default();
        let t0 = Instant::now();
        assert_eq!(q.refuse(t0), Some(1), "the first, at once");
        for i in 1..=1000 {
            assert_eq!(q.refuse(t0 + Duration::from_millis(i)), None, "within the minute");
        }
        assert_eq!(q.refuse(t0 + REFUSALS_SAID_EVERY), Some(1001), "a minute on: those unsaid, and this one");
        assert_eq!(q.refuse(t0 + REFUSALS_SAID_EVERY + Duration::from_secs(1)), None);
    }

    /// A listener at `path` that takes no connection, its queue (a backlog
    /// of none) full: the next connect to it waits. Its fd.
    fn full_listener(path: &Path) -> i32 {
        use std::os::unix::ffi::OsStrExt as _;
        // SAFETY: a socket made, bound and listened on here alone, its
        // address zeroed then filled within `sun_path`'s length
        let fd = unsafe {
            let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0);
            assert!(fd >= 0);
            let mut addr: libc::sockaddr_un = std::mem::zeroed();
            addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
            let bytes = path.as_os_str().as_bytes();
            assert!(bytes.len() < addr.sun_path.len());
            for (i, b) in bytes.iter().enumerate() {
                addr.sun_path[i] = *b as libc::c_char;
            }
            assert_eq!(libc::bind(fd, (&raw const addr).cast(), std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t), 0);
            assert_eq!(libc::listen(fd, 0), 0);
            fd
        };
        // fill its queue: the connects past it wait, in threads let go
        for _ in 0..4 {
            let p = path.to_path_buf();
            std::thread::spawn(move || UnixStream::connect(&p));
        }
        std::thread::sleep(Duration::from_millis(300));
        fd
    }

    /// Goal: the route is an app's inbox, named in full, and nothing else;
    /// the headers passed on are those an inbox may read.
    #[test]
    fn the_route_and_headers_are_an_inbox_alone() {
        assert_eq!(route(&format!("/api/f/{NAME}/inbox")), Ok((NAME.to_string(), None)));
        assert_eq!(route(&format!("/api/f/{NAME}/inbox?t=ab12")), Ok((NAME.to_string(), Some("ab12".to_string()))));
        assert!(route("/api/f/hooks/inbox").is_err(), "a label");
        assert!(route(&format!("/api/f/{NAME}/inbox/quiet")).is_err(), "a door's question");
        for h in ["x-slack-signature", "x-slack-request-timestamp", "x-hub-signature-256", "x-github-event", "linear-signature", "x-telegram-bot-api-secret-token", "user-agent", "content-type", "x-fragment-inbox-token"] {
            assert!(passed(h), "{h}");
        }
        for h in ["cookie", "authorization", "host", "x-fragment-hops", "x-fragment-door", "x-forwarded-for", "forwarded", "cf-connecting-ip", "tailscale-funnel-request", "tailscale-user-login", "connection", "transfer-encoding", "upgrade", "content-length", "expect", "proxy-authorization", "accept-encoding"] {
            assert!(!passed(h), "{h}");
        }
        assert_eq!(sender(&[b"203.0.113.7".as_slice()]), Ok("203.0.113.7".parse().unwrap()));
        assert_eq!(sender(&[b"10.0.0.1, 203.0.113.7".as_slice()]), Ok("203.0.113.7".parse().unwrap()), "the last hop's");
        assert!(sender(&[]).is_err() && sender(&[b"a".as_slice(), b"b".as_slice()]).is_err());
    }
}
