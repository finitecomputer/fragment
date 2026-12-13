// Thin blocking HTTP client that signs every request with NIP-98, and the
// CLI's error codes: every answer is decoded at this door, a refusal from
// the platform's `ErrorBody` and a success into its fragment_proto type.
use crate::auth::Identity;
use anyhow::{Context, Result};
use bytes::Bytes;
use fragment_proto::{ErrorBody, ErrorCode};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::time::Duration;

/// The CLI's stable error codes: `error.code` in the `--json` envelope,
/// which agents match on (listed in GUIDE.md), each with what to do next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    InvalidUsage,
    InvalidRequest,
    AuthFailed,
    Forbidden,
    NotFound,
    NameTaken,
    Conflict,
    ConflictingBody,
    TooLarge,
    AppFailed,
    RateLimited,
    BudgetUsedUp,
    StorageFull,
    Unavailable,
    OutcomeUnknown,
    ServerError,
}

impl Code {
    #[cfg(test)]
    pub const ALL: [Code; 16] = [
        Code::InvalidUsage,
        Code::InvalidRequest,
        Code::AuthFailed,
        Code::Forbidden,
        Code::NotFound,
        Code::NameTaken,
        Code::Conflict,
        Code::ConflictingBody,
        Code::TooLarge,
        Code::AppFailed,
        Code::RateLimited,
        Code::BudgetUsedUp,
        Code::StorageFull,
        Code::Unavailable,
        Code::OutcomeUnknown,
        Code::ServerError,
    ];

    /// The code for each refusal the platform names. The match is
    /// exhaustive: a new `ErrorCode` does not compile until the CLI says
    /// what it means to an agent.
    pub fn of(error: ErrorCode) -> Code {
        match error {
            ErrorCode::InvalidRequest => Code::InvalidRequest,
            ErrorCode::Unauthenticated => Code::AuthFailed,
            ErrorCode::Forbidden | ErrorCode::NotConnected => Code::Forbidden,
            ErrorCode::NotFound | ErrorCode::UnknownOperation | ErrorCode::NoCode => Code::NotFound,
            ErrorCode::AlreadyExists => Code::NameTaken,
            ErrorCode::ConflictingBody => Code::ConflictingBody,
            // a write's precondition went stale (a search source's revision)
            ErrorCode::Conflict => Code::Conflict,
            ErrorCode::TooLarge => Code::TooLarge,
            ErrorCode::AppFailed => Code::AppFailed,
            ErrorCode::RateLimited => Code::RateLimited,
            ErrorCode::BudgetUsedUp => Code::BudgetUsedUp,
            ErrorCode::StorageFull => Code::StorageFull,
            // the platform's own object refuses its schema: nothing an agent can fix
            ErrorCode::HostFailed | ErrorCode::SchemaRefused => Code::ServerError,
            // a deploy going out: the same call again in a few seconds
            ErrorCode::UpstreamFailed | ErrorCode::RegistryUnavailable | ErrorCode::NodeFull | ErrorCode::WontWake | ErrorCode::Deploying => Code::Unavailable,
        }
    }

    /// The code an answer's status alone names, for an answer that is not
    /// the platform's (a proxy's page): the statuses whose meaning does not
    /// depend on who answered. A 409 names no conflict the CLI can act on.
    pub fn of_status(status: u16) -> Code {
        match status {
            401 => Code::AuthFailed,
            403 => Code::Forbidden,
            404 => Code::NotFound,
            413 => Code::TooLarge,
            429 => Code::RateLimited,
            502..=504 => Code::Unavailable,
            _ => Code::ServerError,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Code::InvalidUsage => "invalid_usage",
            Code::InvalidRequest => "invalid_request",
            Code::AuthFailed => "auth_failed",
            Code::Forbidden => "forbidden",
            Code::NotFound => "not_found",
            Code::NameTaken => "name_taken",
            Code::Conflict => "conflict",
            Code::ConflictingBody => "conflicting_body",
            Code::TooLarge => "too_large",
            Code::AppFailed => "app_failed",
            Code::RateLimited => "rate_limited",
            Code::BudgetUsedUp => "budget_used_up",
            Code::StorageFull => "storage_full",
            Code::Unavailable => "unavailable",
            Code::OutcomeUnknown => "outcome_unknown",
            Code::ServerError => "server_error",
        }
    }

    /// What to do next.
    pub fn hint(self) -> &'static str {
        match self {
            Code::InvalidUsage => "see `fragment --help`",
            Code::InvalidRequest => "the host refused the request for the reason in the message: fix it, then send it again",
            Code::AuthFailed => "run `fragment login`, or point at another host with --host / `fragment host <url>`",
            Code::Forbidden => "the message says why: your identity lacks a role here (ask the owner to add you: `fragment members add <name> <your email>`), or your plan does not allow it (a guest makes no fragments: `fragment ledger` shows your plan)",
            Code::NotFound => "check the fragment's name with `fragment list`, and a call's operation with `fragment status <name>` (code.operations)",
            Code::NameTaken => "it exists already, as the message says: choose another name, or remove the existing fragment with `fragment rm <name>`; a key someone holds, or one revoked, cannot be added again",
            Code::Conflict => "re-sync (`fragment sync`) and reapply your change",
            Code::ConflictingBody => "that operation id already ran with another input: use a new --id for a new action (the same id and input replay)",
            Code::TooLarge => "see the limit in the message; files of 1 MiB and up sync as blobs",
            Code::AppFailed => "the app's code refused or threw (the message says why): see `fragment events <name>` and `fragment runs <name>`",
            Code::RateLimited => "back off and retry shortly",
            Code::BudgetUsedUp => "the payer's ledger refused it (no credit, a fragment's cap, or read-only past the overdraft): `fragment ledger` shows why; replay a held run after a top-up or next month",
            Code::StorageFull => "the app's database is at its cap and the change was rolled back: delete data before writing more",
            Code::Unavailable => "usually transient; retrying is safe",
            Code::OutcomeUnknown => "the change may have been applied: check (`fragment status`, `fragment list`, `fragment events`) before repeating it",
            Code::ServerError => "see `fragment events <name>` if it persists",
        }
    }

    /// The process's exit status for a failure with this code.
    pub fn exit_status(self) -> i32 {
        match self {
            Code::InvalidUsage => 2,
            _ => 1,
        }
    }
}

/// An error carrying a stable machine code (surfaced in the `--json`
/// envelope as `error.code`). Display is the plain human message.
#[derive(Debug)]
pub struct CodedError {
    pub code: Code,
    pub msg: String,
}
impl std::fmt::Display for CodedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.msg)
    }
}
impl std::error::Error for CodedError {}

/// Every request may take this long, plus the time its body takes at
/// [`UPLOAD_BYTES_PER_S_MIN`]: a fixed total timeout (reqwest's default is
/// 30 s, and it covers the upload) meant no upload over 30 s ever landed.
pub const REQUEST_TIMEOUT_BASE: Duration = Duration::from_secs(30);
/// The slowest link an upload is promised to finish on (256 kbit/s).
pub const UPLOAD_BYTES_PER_S_MIN: u64 = 32 * 1024;
/// How long a connection may take to open.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Attempts per request (the first and two retries), where a retry is allowed.
pub const REQUEST_ATTEMPTS: u32 = 3;

/// The time a request carrying `bytes` (up, or down when the size is
/// known) may take.
pub fn timeout_for(bytes: u64) -> Duration {
    REQUEST_TIMEOUT_BASE + Duration::from_secs(bytes / UPLOAD_BYTES_PER_S_MIN)
}

/// Whether a request that may have reached the server can be sent again.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Replay {
    /// GET, HEAD, and a PUT to a content address: sending it twice does
    /// what sending it once does, so any transport failure is retried.
    Safe,
    /// A write that carries its own idempotency id (an operation call):
    /// the server answers a repeat of the id with the first call's answer,
    /// so it is retried like a read. When every try failed and one reached
    /// the server, the write may have been applied: the outcome is unknown,
    /// and a retry with the same id finds out.
    ById,
    /// Everything else is resent only when the connection never opened. A
    /// request that reached the server may have been applied, and sending
    /// it again turned a commit whose answer was lost into a 409 and a
    /// conflict copy of your own bytes, and a create into "name taken" for
    /// your own new fragment.
    ConnectOnly,
}

impl Replay {
    pub fn of(method: &str) -> Replay {
        match method {
            "GET" | "HEAD" => Replay::Safe,
            _ => Replay::ConnectOnly,
        }
    }

    /// Whether this failure of one attempt may be retried.
    pub fn allows_retry(self, connection_opened: bool) -> bool {
        match self {
            Replay::Safe | Replay::ById => true,
            Replay::ConnectOnly => !connection_opened,
        }
    }
}

/// What a request's NIP-98 signature binds besides its method and URL.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Signed {
    /// The body, by its hash (the `payload` tag): the host reads it whole.
    Body,
    /// The URL alone: a blob's bytes stream past the router, and its URL
    /// names their hash, which the fragment checks as they arrive. The
    /// router holds no body to hash, so a payload tag would add nothing
    /// (the host takes one that names the URL's hash, as older CLIs sent).
    Url,
}

/// Who signs a request: this machine's key, or, inside a computer, the
/// computer's API egress, as one of its agents (docs/computers.md): the
/// request names the agent (`x-fragment-agent`) and the egress signs it, so
/// nothing here holds a key.
#[derive(Clone)]
pub enum Signer {
    Key(Identity),
    Agent(AgentMode),
}

/// The agent mode: the agent fragment the egress signs as, and the person it
/// acts for (`for`), on the routes that honor it (`honors_for`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentMode {
    pub agent: String,
    pub acting_for: Option<String>,
}

/// The header that names the agent a request acts as.
pub const AGENT_HEADER: &str = "x-fragment-agent";

/// Whether an agent names its owner in `for` on `method path`: where the
/// platform honors it (`fragment_core::mandate::honors_for`, the egress's
/// one list), and a fragment's own routes at `/f/…` (its live socket),
/// which its egress takes as it came. It says what the call is for; the
/// egress says whose it may be (cell/src/runs_on.rs `asked`).
pub fn honors_for(method: &str, path: &str) -> bool {
    fragment_core::mandate::honors_for(method, path) || path.starts_with("/f/")
}

impl From<Identity> for Signer {
    fn from(id: Identity) -> Signer {
        Signer::Key(id)
    }
}

impl Signer {
    /// The path as sent with `method`: an agent acting for someone names
    /// them in `for` on the routes that honor it.
    pub fn path(&self, method: &str, path: &str) -> String {
        match self {
            Signer::Agent(AgentMode { acting_for: Some(who), .. }) if honors_for(method, path) => {
                let sep = if path.contains('?') { '&' } else { '?' };
                format!("{path}{sep}for={}", encode_q(who))
            }
            _ => path.to_string(),
        }
    }

    /// The header that says who sends `method url` with `body`: a NIP-98
    /// signature by the key, or the agent's name for the egress to sign.
    pub fn header(&self, method: &str, url: &str, body: &[u8]) -> (&'static str, String) {
        match self {
            Signer::Key(id) => ("authorization", id.nip98_header(method, url, body)),
            Signer::Agent(mode) => (AGENT_HEADER, mode.agent.clone()),
        }
    }
}

pub struct Client {
    pub host: String,
    pub signer: Signer,
    /// `-v`: one stderr line per signed request
    pub verbose: bool,
    http: reqwest::blocking::Client,
    /// The full names bare labels resolved to (`fragment`), this run's.
    names: std::sync::Mutex<std::collections::HashMap<String, String>>,
}

pub struct Resp {
    pub status: u16,
    pub body: Vec<u8>,
    pub fragment_ref: Option<String>,
}

impl Resp {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// The host's refusal, as its `ErrorBody` names it. An answer that is
    /// not one (a proxy's page, say) says only its status, and the status
    /// alone names what it can (`Code::of_status`).
    pub fn refusal(&self) -> CodedError {
        assert!(!self.ok(), "a refusal is an answer outside 2xx");
        match serde_json::from_slice::<ErrorBody>(&self.body) {
            Ok(e) => CodedError { code: Code::of(e.error), msg: format!("http {}: {}", self.status, e.message) },
            Err(_) => {
                let code = Code::of_status(self.status);
                let text: String = String::from_utf8_lossy(&self.body).chars().take(200).collect();
                CodedError { code, msg: format!("http {} (not the platform's answer): {text}", self.status) }
            }
        }
    }
}

/// What the CLI calls itself to a host: its name, version, and system.
pub fn user_agent() -> String {
    format!("fragment-cli/{} ({}; {})", crate::VERSION, std::env::consts::OS, std::env::consts::ARCH)
}

impl Client {
    pub fn new(host: &str, signer: impl Into<Signer>) -> Self {
        Self {
            host: host.trim_end_matches('/').to_string(),
            signer: signer.into(),
            verbose: false,
            // every request sets its own total timeout (`timeout_for`)
            // named, so a person adding this machine's key sees what asked
            // (`/cli`'s confirm page and its mail: the begin's agent)
            http: reqwest::blocking::Client::builder()
                .connect_timeout(CONNECT_TIMEOUT)
                .user_agent(user_agent())
                .build()
                .expect("the HTTP client builds (its TLS backend is compiled in)"),
            names: Default::default(),
        }
    }

    /// The fragment `name` names: itself, named in full (`todo--k3x9`), or
    /// for a bare label (`todo`), the one fragment of the caller's list
    /// with it (their own, among several), asked once a run. The platform
    /// names fragments in full only (decision 47).
    pub fn fragment(&self, name: &str) -> Result<String> {
        if fragment_proto::valid_fragment_name(name) || !fragment_proto::valid_label(name) {
            return Ok(name.to_string());
        }
        if let Some(full) = self.names.lock().expect("the names cache").get(name) {
            return Ok(full.clone());
        }
        let list: fragment_proto::FragmentList = self.call_as(self.get("/api/fragments")?)?;
        let full = resolve_label(name, &list.fragments).map_err(|msg| anyhow::Error::new(CodedError { code: Code::NotFound, msg }))?;
        self.names.lock().expect("the names cache").insert(name.to_string(), full.clone());
        Ok(full)
    }

    /// `path` with the fragment it names (`/api/f/<name>/…`) in full.
    fn resolved(&self, path: &str) -> Result<String> {
        let Some(rest) = path.strip_prefix("/api/f/") else { return Ok(path.to_string()) };
        let end = rest.find(['/', '?']).unwrap_or(rest.len());
        let full = self.fragment(&rest[..end])?;
        Ok(format!("/api/f/{full}{}", &rest[end..]))
    }

    /// This machine's key, or a usage error: an agent holds none (its
    /// computer's egress signs for it).
    pub fn key(&self) -> Result<&Identity> {
        match &self.signer {
            Signer::Key(id) => Ok(id),
            Signer::Agent(mode) => Err(anyhow::Error::new(CodedError {
                code: Code::InvalidUsage,
                msg: format!("{} is an agent and holds no key: its computer signs each request as it (FRAGMENT_AS_AGENT), so keys and logins are its owner's to manage", mode.agent),
            })),
        }
    }

    /// The agent mode, when this client acts as an agent.
    pub fn agent(&self) -> Option<&AgentMode> {
        match &self.signer {
            Signer::Agent(mode) => Some(mode),
            Signer::Key(_) => None,
        }
    }

    /// The writer this client's commits name (a conflict copy's suffix): its
    /// key's first 8 hex, or an agent's name's hash's.
    pub fn writer_id(&self) -> String {
        match &self.signer {
            Signer::Key(id) => id.pubkey_hex().chars().take(8).collect(),
            Signer::Agent(mode) => hex::encode(&<sha2::Sha256 as sha2::Digest>::digest(mode.agent.as_bytes())[..4]),
        }
    }

    /// The URL a `method` request to `path` goes to (with `for`, as an
    /// agent acting for someone on a route that honors it).
    pub fn url(&self, method: &str, path: &str) -> String {
        format!("{}{}", self.host, self.signer.path(method, path))
    }

    fn request(&self, method: &str, path: &str, body: Option<Vec<u8>>) -> Result<Resp> {
        let body = Bytes::from(body.unwrap_or_default());
        let timeout = timeout_for(body.len() as u64);
        self.send(method, path, body, Replay::of(method), Signed::Body, timeout, None)
    }

    /// One signed request, retried within [`REQUEST_ATTEMPTS`] as `replay`
    /// allows (`send_retrying`); `content_type` names the body's type, when
    /// it has one.
    #[allow(clippy::too_many_arguments)]
    fn send(&self, method: &str, path: &str, body: Bytes, replay: Replay, signed: Signed, timeout: Duration, content_type: Option<&str>) -> Result<Resp> {
        let path = &self.resolved(path)?;
        let url = self.url(method, path);
        let verb: reqwest::Method = method.parse()?;
        let what = format!("{method} {path}");
        let build = || {
            let (header, value) = self.signer.header(method, &url, if signed == Signed::Body { &body } else { &[] });
            let mut req = self.http.request(verb.clone(), &url).header(header, value).timeout(timeout);
            if let Some(t) = content_type {
                req = req.header("content-type", t);
            }
            if body.is_empty() { req } else { req.body(attempt_body(&body)) }
        };
        let (host, coded) = (&self.host, |code, msg| Err(anyhow::Error::new(CodedError { code, msg })));
        match send_retrying_with_ref(build, replay, self.verbose.then_some(what.as_str())) {
            Ok((status, body, fragment_ref)) => Ok(Resp { status, body, fragment_ref }),
            Err(Failed::Unbuilt(e)) => Err(e).context("building the request"),
            // the request may have been applied: say so, and never send it again blind
            Err(Failed::Unknown(e)) => coded(Code::OutcomeUnknown, format!("{what}: the request may have reached {host}, but its answer was lost ({e}); it may have been applied, so check before repeating it")),
            Err(Failed::Exhausted { last, reached: true }) if replay == Replay::ById => {
                coded(Code::OutcomeUnknown, format!("{what}: {REQUEST_ATTEMPTS} tries reached {host} or may have, and none got an answer ({last}); it may have been applied"))
            }
            // every attempt failed: surface the last error with its cause — a
            // bare "failed after retries" turned a host dropping large bodies
            // into a silent 90s mystery
            Err(Failed::Exhausted { last, .. }) => coded(Code::Unavailable, format!("request failed after retries ({host} unreachable, or it dropped the connection mid-body — check the request size): {last}")),
        }
    }

    pub fn get(&self, path: &str) -> Result<Resp> {
        self.request("GET", path, None)
    }
    pub fn post_json(&self, path: &str, v: &impl serde::Serialize) -> Result<Resp> {
        self.request("POST", path, Some(serde_json::to_vec(v)?))
    }
    /// A bounded slow operation, such as icon generation. It retains the
    /// normal non-idempotent POST retry policy.
    pub fn post_json_with_timeout(&self, path: &str, v: &impl serde::Serialize, timeout: Duration) -> Result<Resp> {
        self.send("POST", path, Bytes::from(serde_json::to_vec(v)?), Replay::ConnectOnly, Signed::Body, timeout, None)
    }
    /// A POST whose body carries its idempotency id (an operation call):
    /// retried like a read (`Replay::ById`).
    pub fn post_json_by_id(&self, path: &str, v: &impl serde::Serialize) -> Result<Resp> {
        let body = serde_json::to_vec(v)?;
        let timeout = timeout_for(body.len() as u64);
        self.send("POST", path, Bytes::from(body), Replay::ById, Signed::Body, timeout, None)
    }
    /// `post_json_by_id` for a call the server may take up to `timeout` to
    /// answer (a wipe's: `fragment_core::wipe::CALL_ANSWER_MS`).
    pub fn post_json_by_id_within(&self, path: &str, v: &impl serde::Serialize, timeout: Duration) -> Result<Resp> {
        self.send("POST", path, Bytes::from(serde_json::to_vec(v)?), Replay::ById, Signed::Body, timeout, None)
    }
    pub fn put_json(&self, path: &str, v: &impl serde::Serialize) -> Result<Resp> {
        self.request("PUT", path, Some(serde_json::to_vec(v)?))
    }
    pub fn put_bytes(&self, path: &str, bytes: Vec<u8>) -> Result<Resp> {
        self.request("PUT", path, Some(bytes))
    }
    /// A PUT to a content address (a blob named by its bytes' hash): safe
    /// to send again whatever became of the first, and signed over its URL;
    /// `content_type` is what a page reading it gets (`__blob`).
    pub fn put_blob(&self, path: &str, bytes: Vec<u8>, content_type: Option<&str>) -> Result<Resp> {
        let timeout = timeout_for(bytes.len() as u64);
        self.send("PUT", path, Bytes::from(bytes), Replay::Safe, Signed::Url, timeout, content_type)
    }
    /// A GET whose answer is known to be about `bytes` long (a blob), given
    /// the time that takes.
    pub fn get_sized(&self, path: &str, bytes: u64) -> Result<Resp> {
        self.send("GET", path, Bytes::new(), Replay::Safe, Signed::Body, timeout_for(bytes), None)
    }
    /// A POST that does the same however often it is sent (a copy into a
    /// content address): retried as a read is.
    pub fn post_safe(&self, path: &str, bytes: u64) -> Result<Resp> {
        self.send("POST", path, Bytes::new(), Replay::Safe, Signed::Body, timeout_for(bytes), None)
    }
    /// `len` bytes of what `path` answers, from `offset` (a `Range` the
    /// answer must honor whole, 206 with a matching `Content-Range`), or its
    /// refusal. Checks status, `Content-Range`, and `Content-Length` before
    /// reading body bytes, and caps reads at `len + 1` bytes so a server
    /// ignoring `Range` (e.g. answering 200 with a multi-gigabyte stage) can
    /// never be buffered into memory (FIN-555).
    pub fn get_range(&self, path: &str, offset: u64, len: u64) -> Result<Vec<u8>> {
        use std::io::Read as _;
        const REFUSAL_MAX_BYTES: u64 = 64 * 1024;
        const PREALLOC_MAX: usize = 8 * 1024 * 1024;

        assert!(len > 0, "a range holds a byte");
        let end = offset.checked_add(len - 1).ok_or_else(|| anyhow::anyhow!("{path}: range overflow at {offset}+{len}"))?;
        let range = format!("bytes={offset}-{end}");
        let resolved = self.resolved(path)?;
        let url = self.url("GET", &resolved);
        let what = format!("GET {resolved} ({range})");
        let timeout = timeout_for(len);

        let mut last = None;
        for attempt in 0..REQUEST_ATTEMPTS {
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(300 * attempt as u64));
            }
            let t0 = std::time::Instant::now();
            let (header, value) = self.signer.header("GET", &url, &[]);
            let sent = self.http.get(&url).header(header, value).header("range", &range).timeout(timeout).send();
            let resp = match sent {
                Ok(r) => r,
                Err(e) if e.is_builder() => return Err(e).context("building the request"),
                Err(e) => {
                    if self.verbose {
                        eprintln!("{what} -> retry after error ({}ms [retries={attempt}])", t0.elapsed().as_millis());
                    }
                    last = Some(e.to_string());
                    continue;
                }
            };
            crate::notice::heard(resp.url().host_str(), resp.headers().get("x-fragment-cli").and_then(|v| v.to_str().ok()));
            let status = resp.status().as_u16();
            if self.verbose {
                eprintln!("{what} -> {status} ({}ms [retries={attempt}])", t0.elapsed().as_millis());
            }
            if !(200..300).contains(&status) {
                let mut body = Vec::new();
                if let Err(e) = resp.take(REFUSAL_MAX_BYTES).read_to_end(&mut body) {
                    if self.verbose {
                        eprintln!("{what} -> retry after error body read failure ({}ms [retries={attempt}])", t0.elapsed().as_millis());
                    }
                    last = Some(e.to_string());
                    continue;
                }
                return Err(anyhow::Error::new(Resp { status, body, fragment_ref: None }.refusal()).context(format!("{path}, {range}")));
            }
            if status != 206 {
                anyhow::bail!("{path}, {range}: answered {status}, not 206 Partial Content");
            }
            let content_range = resp.headers().get("content-range").and_then(|v| v.to_str().ok());
            if !content_range.is_some_and(|cr| valid_content_range(cr, offset, end)) {
                anyhow::bail!("{path}, {range}: answered 206 with content-range {:?}, not bytes {offset}-{end}/*", content_range);
            }
            if let Some(cl) = resp.content_length() {
                if cl != len {
                    anyhow::bail!("{path}, {range}: answered 206 with content-length {cl}, not {len}");
                }
            }
            let mut body = Vec::with_capacity(usize::try_from(len).unwrap_or(PREALLOC_MAX).min(PREALLOC_MAX));
            if let Err(e) = resp.take(len.saturating_add(1)).read_to_end(&mut body) {
                if self.verbose {
                    eprintln!("{what} -> retry after body read error ({}ms [retries={attempt}])", t0.elapsed().as_millis());
                }
                last = Some(e.to_string());
                continue;
            }
            if body.len() as u64 != len {
                anyhow::bail!("{path}, {range}: answered 206 with {} bytes, not {len}", body.len());
            }
            return Ok(body);
        }
        Err(anyhow::Error::new(CodedError {
            code: Code::Unavailable,
            msg: format!("request failed after retries ({} unreachable, or it dropped the connection mid-body — check the request size): {}", self.host, last.unwrap_or_else(|| "no error recorded".into())),
        }))
    }
    /// A signed GET whose answer goes to `to` as it arrives (an export's
    /// archive, which may be tens of gigabytes), never held whole, given
    /// the time its `bytes` take: its bytes. A refusal is read whole, as
    /// any other's is.
    pub fn download(&self, path: &str, to: &std::path::Path, bytes: u64) -> Result<u64> {
        let mut file = None;
        self.download_into(path, bytes, || std::fs::File::create(to).with_context(|| format!("writing {}", to.display())).map(|f| file.insert(f)))
    }
    /// `download`'s answer into what `open` gives once the answer is a
    /// success (a file, or a hash of the bytes as they arrive: `fragment
    /// offload`'s checks), never held whole: its bytes.
    pub fn download_into<W: std::io::Write>(&self, path: &str, bytes: u64, open: impl FnOnce() -> Result<W>) -> Result<u64> {
        let url = self.url("GET", path);
        let (header, value) = self.signer.header("GET", &url, &[]);
        if self.verbose {
            eprintln!("GET {path}");
        }
        let mut resp = self.http.get(&url).header(header, value).timeout(timeout_for(bytes)).send().with_context(|| format!("GET {path}"))?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            let body = resp.bytes().map(owned).unwrap_or_default();
            return Err(anyhow::Error::new(Resp { status, body, fragment_ref: None }.refusal()));
        }
        let mut into = open()?;
        let n = resp.copy_to(&mut into).with_context(|| format!("GET {path}: the download broke off"))?;
        Ok(n)
    }
    pub fn head(&self, path: &str) -> Result<Resp> {
        self.request("HEAD", path, None)
    }
    pub fn delete(&self, path: &str) -> Result<Resp> {
        self.request("DELETE", path, None)
    }

    /// An answer decoded at the door: a success into `T` (its
    /// fragment_proto type), a refusal into its code (`CodedError`).
    pub fn call_as<T: DeserializeOwned>(&self, resp: Resp) -> Result<T> {
        if !resp.ok() {
            return Err(anyhow::Error::new(resp.refusal()));
        }
        serde_json::from_slice(&resp.body).map_err(|e| {
            anyhow::Error::new(CodedError {
                code: Code::ServerError,
                msg: format!("the host's answer is not a {}: {e} (is this CLI older or newer than the host?)", std::any::type_name::<T>()),
            })
        })
    }

    /// `call_as` for an answer fragment_proto has no type for.
    pub fn call(&self, resp: Resp) -> Result<Value> {
        self.call_as(resp)
    }
}

/// How every try of a request failed.
pub enum Failed {
    /// it could not be built, so it never left
    Unbuilt(reqwest::Error),
    /// it may have reached the server, and its `Replay` forbids another try
    Unknown(reqwest::Error),
    /// every try failed, and `reached`: one may have reached the server
    Exhausted { last: String, reached: bool },
}

/// Sends `build()`'s request up to [`REQUEST_ATTEMPTS`] times, as `replay`
/// allows: long-lived sync clients hold keep-alive pools that go stale when
/// the host restarts, and without retries a watcher wedges until its
/// process is restarted (observed live on relay-vault). `log` names the
/// request in a stderr line per try (`-v`).
/// The fragment a bare `label` names on a list: the one with it, or of
/// several, the one the caller owns; anything else says what to name.
pub fn resolve_label(label: &str, listed: &[fragment_proto::ListedFragment]) -> std::result::Result<String, String> {
    let with: Vec<&fragment_proto::ListedFragment> = listed.iter().filter(|f| fragment_proto::split_fragment_name(&f.name).is_some_and(|(l, _)| l == label)).collect();
    let owned: Vec<&fragment_proto::ListedFragment> = with.iter().copied().filter(|f| f.role == fragment_proto::Role::Owner).collect();
    match (with.as_slice(), owned.as_slice()) {
        ([one], _) | (_, [one]) => Ok(one.name.clone()),
        ([], _) => Err(format!("no fragment labelled {label} on your list (`fragment list` names each in full)")),
        _ => Err(format!("{label} could be any of {}: name one in full", with.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(", "))),
    }
}

/// The body one attempt of a request sends: the buffer kept for its
/// retries itself, shared (a reference, not a copy). A blob's PUT (up to
/// `BLOB_MAX_BYTES`) once held two whole copies, the kept one and the
/// attempt's.
pub fn attempt_body(kept: &Bytes) -> Bytes {
    kept.clone()
}

/// An answer's bytes as the `Vec` a `Resp` holds: the buffer reqwest read
/// them into, taken in place when the answer holds it alone (a body read
/// whole does), not copied out beside it as a blob's GET once was.
pub fn owned(answer: Bytes) -> Vec<u8> {
    Vec::from(answer)
}

pub fn send_retrying(build: impl Fn() -> reqwest::blocking::RequestBuilder, replay: Replay, log: Option<&str>) -> std::result::Result<(u16, Vec<u8>), Failed> {
    send_retrying_with_ref(build, replay, log).map(|(status, body, _)| (status, body))
}

fn send_retrying_with_ref(build: impl Fn() -> reqwest::blocking::RequestBuilder, replay: Replay, log: Option<&str>) -> std::result::Result<(u16, Vec<u8>, Option<String>), Failed> {
    let (mut last, mut reached) = (None, false);
    for attempt in 0..REQUEST_ATTEMPTS {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(300 * attempt as u64));
        }
        let t0 = std::time::Instant::now();
        // the body is read here too: an answer cut off mid-body is as
        // lost as one that never came
        let answer = build().send().and_then(|resp| {
            crate::notice::heard(resp.url().host_str(), resp.headers().get("x-fragment-cli").and_then(|v| v.to_str().ok()));
            let fragment_ref = resp.headers().get("x-fragment-ref").and_then(|v| v.to_str().ok()).map(str::to_string);
            let status = resp.status().as_u16();
            resp.bytes().map(|b| (status, owned(b), fragment_ref))
        });
        let ms = t0.elapsed().as_millis();
        match answer {
            Ok(answer) => {
                if let Some(what) = log {
                    eprintln!("{what} -> {} ({ms}ms [retries={attempt}])", answer.0);
                }
                return Ok(answer);
            }
            Err(e) if e.is_builder() => return Err(Failed::Unbuilt(e)),
            Err(e) if replay.allows_retry(!e.is_connect()) => {
                if let Some(what) = log {
                    eprintln!("{what} -> retry after error ({ms}ms [retries={attempt}])");
                }
                reached |= !e.is_connect();
                last = Some(e.to_string());
            }
            Err(e) => return Err(Failed::Unknown(e)),
        }
    }
    Err(Failed::Exhausted { last: last.unwrap_or_else(|| "no error recorded".into()), reached })
}

/// Whether a `Content-Range` header honors the exact requested byte span
/// `offset..=end` (`bytes <offset>-<end>/<total>` where `<total>` is `*` or a
/// size strictly greater than `end`).
fn valid_content_range(header: &str, offset: u64, end: u64) -> bool {
    let Some(rest) = header.trim().strip_prefix("bytes ") else { return false };
    let Some((span, total)) = rest.split_once('/') else { return false };
    let Some((start, finish)) = span.split_once('-') else { return false };
    let (Ok(start), Ok(finish)) = (start.parse::<u64>(), finish.parse::<u64>()) else { return false };
    if start != offset || finish != end {
        return false;
    }
    total == "*" || total.parse::<u64>().is_ok_and(|n| n > end)
}

pub fn encode_q(s: &str) -> String {
    // minimal percent-encoding for query values we control (paths, names)
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'/' => out.push(b as char),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: a transfer's bytes are one buffer, not two (Codex on
    /// 69037874: four 256 MiB blobs moving at once held 2 GiB). Method:
    /// the buffers themselves, by address. An attempt sends the body kept
    /// for its retries, shared; an answer read whole by this reqwest (a
    /// 4 MiB one from a local socket, in many chunks) becomes the `Vec` a
    /// `Resp` holds in place. Each fails with a copy (`clone` of a `Vec`,
    /// `to_vec`: checked).
    #[test]
    fn a_transfer_holds_its_bytes_once() {
        let kept = Bytes::from(vec![7u8; 1 << 20]);
        assert_eq!(attempt_body(&kept).as_ptr(), kept.as_ptr(), "an attempt's body is the kept buffer");

        use std::io::{Read, Write};
        const LEN: usize = 4 << 20;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/blob", listener.local_addr().unwrap());
        let served = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut asked = [0u8; 1024];
            let _ = conn.read(&mut asked).unwrap();
            write!(conn, "HTTP/1.1 200 OK\r\ncontent-length: {LEN}\r\nconnection: close\r\n\r\n").unwrap();
            for _ in 0..LEN / (64 << 10) {
                conn.write_all(&[9u8; 64 << 10]).unwrap();
            }
        });
        let answer = reqwest::blocking::get(&url).unwrap().bytes().unwrap();
        let at = answer.as_ptr();
        let body = owned(answer);
        assert_eq!((body.as_ptr(), body.len()), (at, LEN), "an answer's Vec is the buffer reqwest read it into");
        served.join().unwrap();
    }

    use fragment_fakes::http::{Response as FakeResponse, Server};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    /// A host that reads each request, counts it, and closes the
    /// connection without answering (an answer lost on its way back).
    fn silent_host() -> (Server, Arc<AtomicU32>, Client) {
        let seen = Arc::new(AtomicU32::new(0));
        let counter = Arc::clone(&seen);
        let server = Server::start(
            0,
            Arc::new(move |_: &fragment_fakes::http::Request| {
                counter.fetch_add(1, Ordering::SeqCst);
                FakeResponse::unanswered()
            }),
        )
        .expect("start the silent host");
        let client = Client::new(&server.url, crate::auth::fixed(7));
        (server, seen, client)
    }

    /// A port no host is at, held while the socket lives: bound and never
    /// listening, so a connection to it is refused (it never opens), and
    /// no other process can take the port meanwhile. A port freed by
    /// dropping a listener could be taken, and answer ("expected a failure,
    /// got http 404", on a machine running other servers).
    fn refusing_port() -> (socket2::Socket, u16) {
        let held = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).expect("a socket");
        held.bind(&std::net::SocketAddr::from(([127, 0, 0, 1], 0)).into()).expect("bound to a free port");
        let port = held.local_addr().expect("its address").as_socket().expect("an IP address").port();
        assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_err(), "no one else may listen on a held port");
        (held, port)
    }

    /// The failure's stable code (a request that got an answer fails the test).
    fn code_of(r: Result<Resp>) -> &'static str {
        match r {
            Ok(resp) => panic!("expected a failure, got http {}", resp.status),
            Err(e) => e.downcast_ref::<CodedError>().map(|c| c.code.as_str()).unwrap_or("uncoded"),
        }
    }

    /// Goal: a write that reached the host is never sent again blind.
    /// Method: the host swallows every answer; a POST and a DELETE each
    /// arrive once and fail as outcome_unknown, where the old client sent
    /// them three times.
    #[test]
    fn a_write_whose_answer_is_lost_is_sent_once() {
        let (_server, seen, c) = silent_host();
        assert_eq!(code_of(c.post_json("/api/fragments", &serde_json::json!({ "name": "x" }))), "outcome_unknown");
        assert_eq!(seen.load(Ordering::SeqCst), 1, "the POST arrived once");
        assert_eq!(code_of(c.delete("/api/f/x--k3x9")), "outcome_unknown");
        assert_eq!(seen.load(Ordering::SeqCst), 2, "the DELETE arrived once");
        assert_eq!(code_of(c.put_bytes("/api/f/x--k3x9/secrets/K", b"v".to_vec())), "outcome_unknown");
        assert_eq!(seen.load(Ordering::SeqCst), 3, "a PUT that is not content-addressed arrived once");
    }

    /// The flip side: reads and content-addressed uploads are safe to
    /// repeat, so they are, within REQUEST_ATTEMPTS.
    #[test]
    fn reads_and_blob_uploads_are_retried() {
        let (_server, seen, c) = silent_host();
        assert_eq!(code_of(c.get("/api/f/x--k3x9/status")), "unavailable");
        assert_eq!(seen.load(Ordering::SeqCst), REQUEST_ATTEMPTS);
        assert_eq!(code_of(c.put_blob("/api/f/x--k3x9/blobs/abc", vec![1, 2, 3], None)), "unavailable");
        assert_eq!(seen.load(Ordering::SeqCst), 2 * REQUEST_ATTEMPTS);
    }

    /// Goal: an operation call, which carries its idempotency id, is
    /// retried like a read, and a failure after it may have landed says the
    /// outcome is unknown. Method: the host swallows every answer; the call
    /// arrives REQUEST_ATTEMPTS times (a plain POST arrives once), and with
    /// no host at all it is merely unavailable.
    #[test]
    fn an_op_call_is_retried_by_its_id() {
        let (_server, seen, c) = silent_host();
        let call = serde_json::json!({ "id": "cli-1", "input": {} });
        assert_eq!(code_of(c.post_json_by_id("/api/f/x--k3x9/ops/add", &call)), "outcome_unknown");
        assert_eq!(seen.load(Ordering::SeqCst), REQUEST_ATTEMPTS, "each try arrived");
        let (_held, port) = refusing_port();
        let nowhere = Client::new(&format!("http://127.0.0.1:{port}"), crate::auth::fixed(7));
        assert_eq!(code_of(nowhere.post_json_by_id("/api/f/x--k3x9/ops/add", &call)), "unavailable", "no try reached a host");
    }

    /// A connection that never opened carried nothing, so even a POST is
    /// retried, and the failure is plain unavailability.
    #[test]
    fn a_write_that_never_connected_is_unavailable() {
        let (_held, port) = refusing_port();
        let c = Client::new(&format!("http://127.0.0.1:{port}"), crate::auth::fixed(7));
        assert_eq!(code_of(c.post_json("/api/fragments", &serde_json::json!({ "name": "x" }))), "unavailable");
    }

    #[test]
    fn the_timeout_grows_with_the_upload() {
        assert_eq!(timeout_for(0), REQUEST_TIMEOUT_BASE);
        assert_eq!(timeout_for(UPLOAD_BYTES_PER_S_MIN * 90), REQUEST_TIMEOUT_BASE + Duration::from_secs(90));
        // the largest blob gets hours, not 30 seconds
        assert!(timeout_for(fragment_proto::limits::BLOB_MAX_BYTES) > Duration::from_secs(2 * 3600));
    }

    /// One percent-encoder for the query values and path segments the CLI
    /// builds: unreserved bytes and `/` pass, everything else is escaped.
    #[test]
    fn query_values_are_percent_encoded() {
        assert_eq!(encode_q("site/a b.md"), "site/a%20b.md");
        assert_eq!(encode_q("x?y=1&z#é"), "x%3Fy%3D1%26z%23%C3%A9");
        assert_eq!(encode_q("preview/abc-1_2"), "preview/abc-1_2");
    }

    /// Goal: every refusal the platform names maps to the CLI code an
    /// agent should act on, read from the body's code, never its wording.
    /// Method: one body per `ErrorCode`, at that code's own status, with a
    /// message that would have fooled the old text matching; each decodes
    /// to the code this table names (written out, not computed).
    #[test]
    fn every_error_code_maps_to_its_cli_code() {
        let table = [
            (ErrorCode::InvalidRequest, "invalid_request"),
            (ErrorCode::Unauthenticated, "auth_failed"),
            (ErrorCode::Forbidden, "forbidden"),
            (ErrorCode::NotFound, "not_found"),
            (ErrorCode::UnknownOperation, "not_found"),
            (ErrorCode::NoCode, "not_found"),
            (ErrorCode::AlreadyExists, "name_taken"),
            (ErrorCode::ConflictingBody, "conflicting_body"),
            (ErrorCode::Conflict, "conflict"),
            (ErrorCode::TooLarge, "too_large"),
            (ErrorCode::AppFailed, "app_failed"),
            (ErrorCode::RateLimited, "rate_limited"),
            (ErrorCode::HostFailed, "server_error"),
            (ErrorCode::UpstreamFailed, "unavailable"),
            (ErrorCode::RegistryUnavailable, "unavailable"),
            (ErrorCode::BudgetUsedUp, "budget_used_up"),
            (ErrorCode::StorageFull, "storage_full"),
            (ErrorCode::NodeFull, "unavailable"),
            (ErrorCode::WontWake, "unavailable"),
            (ErrorCode::NotConnected, "forbidden"),
            (ErrorCode::SchemaRefused, "server_error"),
            (ErrorCode::Deploying, "unavailable"),
        ];
        for (error, cli) in table {
            let body = serde_json::to_vec(&ErrorBody { error, message: "name taken, already exists".into(), reason: None, retry_after_ms: None }).unwrap();
            let refusal = Resp { status: error.status(), body, fragment_ref: None }.refusal();
            assert_eq!(refusal.code.as_str(), cli, "{error:?}");
            assert_eq!(refusal.msg, format!("http {}: name taken, already exists", error.status()));
        }
        // an answer that is not the platform's speaks only through its status
        let page = |status: u16| Resp { status, body: b"<html>bad gateway</html>".to_vec(), fragment_ref: None }.refusal().code;
        assert_eq!(page(502), Code::Unavailable);
        assert_eq!(page(504), Code::Unavailable);
        assert_eq!(page(500), Code::ServerError);
        assert_eq!(page(409), Code::ServerError, "a 409 without a code is no conflict the CLI can name");
        assert_eq!(page(401), Code::AuthFailed);
        assert_eq!(page(403), Code::Forbidden);
        assert_eq!(page(404), Code::NotFound);
        assert_eq!(page(413), Code::TooLarge);
        assert_eq!(page(429), Code::RateLimited);
        assert_eq!(page(400), Code::ServerError, "a 400 without a code names no reason");
    }

    /// A host that answers `{}` to everything and keeps each request's
    /// method, path, query pairs, and the two headers that say who sent it.
    #[allow(clippy::type_complexity)]
    fn recording_host() -> (Server, Arc<std::sync::Mutex<Vec<(String, String, Vec<(String, String)>, Option<String>, Option<String>)>>>) {
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        let server = Server::start(
            0,
            Arc::new(move |r: &fragment_fakes::http::Request| {
                let entry = (r.method.clone(), r.path.clone(), r.pairs.clone(), r.header("authorization").map(str::to_string), r.header(AGENT_HEADER).map(str::to_string));
                log.lock().unwrap().push(entry);
                FakeResponse::json(200, &serde_json::json!({}))
            }),
        )
        .expect("start the recording host");
        (server, seen)
    }

    /// Goal: inside a computer the CLI holds no key; its egress signs each
    /// request as the agent the request names (docs/computers.md). Method: an
    /// agent-mode client's requests name the agent and carry no
    /// authorization; acting for its owner, a fragment's routes and the
    /// fragment list name the owner in `for`, and no other route does (the
    /// platform refuses `for` there); a key-mode client signs and names no agent.
    #[test]
    fn an_agent_names_itself_and_signs_nothing() {
        let (server, seen) = recording_host();
        let agent = Client::new(&server.url, Signer::Agent(AgentMode { agent: "juniper.paul".into(), acting_for: Some("id:paul".into()) }));
        agent.get("/api/fragments").unwrap();
        agent.get("/api/identities/me").unwrap();
        agent.post_json_by_id("/api/f/garden.paul/ops/add", &serde_json::json!({ "id": "x", "input": {} })).unwrap();
        agent.get("/api/f/garden.paul/channels/chat?after=3").unwrap();
        agent.get("/api/ledger").unwrap();
        // a search across fragments names `for`; the launcher's search never
        agent.post_json("/api/search", &serde_json::json!({ "q": "x", "in": ["garden--k3x9"] })).unwrap();
        agent.get("/api/search?q=x").unwrap();
        let key = Client::new(&server.url, crate::auth::fixed(7));
        key.get("/api/fragments").unwrap();
        key.post_json("/api/search", &serde_json::json!({ "q": "x", "in": ["garden--k3x9"] })).unwrap();
        let seen = seen.lock().unwrap();
        let for_of = |pairs: &Vec<(String, String)>| pairs.iter().find(|(k, _)| k == "for").map(|(_, v)| v.clone());
        for (i, (method, path, pairs, auth, named)) in seen.iter().take(7).enumerate() {
            assert_eq!(named.as_deref(), Some("juniper.paul"), "request {i} ({method} {path}) names its agent");
            assert!(auth.is_none(), "request {i} carries no signature of its own: {auth:?}");
            let honored = matches!(path.as_str(), "/api/fragments" | "/api/f/garden.paul/ops/add" | "/api/f/garden.paul/channels/chat") || (method == "POST" && path == "/api/search");
            assert_eq!(for_of(pairs), honored.then(|| "id:paul".to_string()), "{method} {path}");
        }
        assert_eq!(seen[3].2.iter().find(|(k, _)| k == "after").map(|(_, v)| v.as_str()), Some("3"), "a query of its own is kept beside `for`");
        for (method, path, pairs, auth, named) in &seen[7..] {
            assert!(auth.as_deref().is_some_and(|a| a.starts_with("Nostr ")) && named.is_none() && for_of(pairs).is_none(), "a key signs, and names no agent: {method} {path}");
        }
        // an agent acting for no one names no one
        let alone = Signer::Agent(AgentMode { agent: "juniper.paul".into(), acting_for: None });
        assert_eq!(alone.path("GET", "/api/fragments"), "/api/fragments");
        assert!(agent.key().is_err() && key.key().is_ok(), "an agent holds no key");
        assert_eq!(agent.writer_id(), agent.writer_id());
        assert_eq!(agent.writer_id().len(), 8);
        assert_ne!(agent.writer_id(), key.writer_id());
    }

    #[test]
    fn for_is_named_on_a_fragments_routes_the_list_and_the_invites_only() {
        for yes in ["/api/f/x--k3x9.paul/status", "/api/f/x--k3x9.paul/ops/add", "/f/x.paul/__live", "/api/fragments", "/api/fragments?x=1", "/api/invites", "/api/invites/x--k3x9/accept"] {
            assert!(honors_for("GET", yes), "{yes}");
        }
        for no in ["/api/identities/me", "/api/ledger", "/api/search?q=a", "/api/fragments/x.paul/archived", "/api/computers", "/api/fx", "/api/invitesx"] {
            assert!(!honors_for("GET", no), "{no}");
        }
        // a search across fragments takes it; the launcher's search never
        assert!(honors_for("POST", "/api/search"));
        assert!(!honors_for("GET", "/api/search?q=a") && !honors_for("POST", "/api/searchx"));
        // a move's copy into a fragment, often its owner's; no other stage route
        assert!(honors_for("POST", "/api/migrations/stages/o1.p1.1/copy?into=x--k3x9&offset=0&bytes=1"));
        for no in ["/api/migrations/stages/o1.p1.1/open", "/api/migrations/stages/o1.p1.1/done", "/api/migrations/stages/o1.p1.1/zip"] {
            assert!(!honors_for("POST", no) && !honors_for("GET", no), "{no}");
        }
        assert!(!honors_for("GET", "/api/migrations/stages/o1.p1.1/copy"));
    }

    /// Every code has its own name, and GUIDE.md lists each one.
    #[test]
    fn the_guide_lists_every_code() {
        let guide = include_str!("../GUIDE.md");
        let mut names: Vec<&str> = Code::ALL.iter().map(|c| c.as_str()).collect();
        for name in &names {
            assert!(guide.contains(&format!("`{name}`")), "GUIDE.md does not list {name}");
        }
        names.sort();
        names.dedup();
        assert_eq!(names.len(), Code::ALL.len());
    }

    /// Goal: a label still resolves when the caller's list, from a newer
    /// platform, holds a fragment of a kind this CLI does not know (#587):
    /// one new kind breaks no lookup. Method: a host whose list holds a
    /// `site` beside a chat; each label resolves to its fragment, the
    /// site's too, through the list the CLI reads (`Client::fragment`).
    #[test]
    fn a_label_resolves_over_a_list_with_a_kind_this_cli_does_not_know() {
        let list = serde_json::json!({ "fragments": [
            { "name": "home--k3x9", "role": "owner", "kind": "site", "title": "Home" },
            { "name": "talk--m4pq", "role": "editor", "kind": "chat" },
        ] });
        let server = Server::start(0, Arc::new(move |_: &fragment_fakes::http::Request| FakeResponse::json(200, &list))).expect("start the host");
        let c = Client::new(&server.url, crate::auth::fixed(7));
        assert_eq!(c.fragment("talk").unwrap(), "talk--m4pq");
        assert_eq!(c.fragment("home").unwrap(), "home--k3x9");
        let missing = c.fragment("garden").unwrap_err();
        assert_eq!(missing.downcast_ref::<CodedError>().map(|e| e.code), Some(Code::NotFound), "a label on no row is still not found");
    }

    /// A success decodes into its type at the door, and one in another
    /// shape is a coded failure, not a default.
    #[test]
    fn answers_decode_at_the_door() {
        let c = Client::new("http://127.0.0.1:1", crate::auth::fixed(7));
        let ok = |body: &str| Resp { status: 200, body: body.as_bytes().to_vec(), fragment_ref: None };
        let listed: fragment_proto::FragmentList = c.call_as(ok(r#"{"fragments":[{"name":"a","role":"owner"}]}"#)).unwrap();
        assert_eq!(listed.fragments[0].role, fragment_proto::Role::Owner);
        let wrong = c.call_as::<fragment_proto::FragmentList>(ok(r#"{"fragments":[{"name":"a"}]}"#)).unwrap_err();
        assert_eq!(wrong.downcast_ref::<CodedError>().map(|e| e.code), Some(Code::ServerError));
        let refused = c.call_as::<Value>(Resp { status: 402, body: br#"{"error":"budget_used_up","message":"out"}"#.to_vec(), fragment_ref: None }).unwrap_err();
        assert_eq!(refused.downcast_ref::<CodedError>().map(|e| e.code), Some(Code::BudgetUsedUp));
    }

    /// Goal (FIN-555): `get_range` rejects non-206 status, missing or
    /// mismatched `Content-Range`, or mismatched `Content-Length` from
    /// response headers BEFORE reading any body bytes, and caps chunked reads
    /// at `len + 1` bytes so a misbehaving server cannot OOM the CLI.
    #[test]
    fn get_range_checks_headers_before_reading_body_and_caps_stream() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;

        fn one_shot_server(raw_response: &'static [u8], hold_open: bool) -> (String, std::thread::JoinHandle<()>) {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let handle = std::thread::spawn(move || {
                if let Ok((mut stream, _)) = listener.accept() {
                    let mut req = [0u8; 2048];
                    let _ = stream.read(&mut req);
                    let _ = stream.write_all(raw_response);
                    let _ = stream.flush();
                    if hold_open {
                        // Wait for client to drop the socket without draining body.
                        let mut drain = [0u8; 64];
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        let _ = stream.read(&mut drain);
                    }
                }
            });
            (format!("http://{addr}"), handle)
        }

        // 1. Valid 206 with matching Content-Range and exact len succeeds
        let (url, h) = one_shot_server(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 10-19/100\r\nContent-Length: 10\r\nConnection: close\r\n\r\n0123456789", false);
        let c = Client::new(&url, crate::auth::fixed(7));
        assert_eq!(c.get_range("/zip", 10, 10).unwrap(), b"0123456789");
        h.join().unwrap();

        // 2. 200 OK claiming a 1 GiB body that never arrives: rejected immediately on headers
        let (url, h) = one_shot_server(b"HTTP/1.1 200 OK\r\nContent-Length: 1073741824\r\nConnection: close\r\n\r\n", true);
        let c = Client::new(&url, crate::auth::fixed(7));
        let err = c.get_range("/zip", 10, 10).unwrap_err().to_string();
        assert!(err.contains("answered 200, not 206"), "{err}");
        h.join().unwrap();

        // 3. 206 with wrong Content-Range and a 1 GiB body that never arrives: rejected immediately
        let (url, h) = one_shot_server(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-9/100\r\nContent-Length: 1073741824\r\nConnection: close\r\n\r\n", true);
        let c = Client::new(&url, crate::auth::fixed(7));
        let err = c.get_range("/zip", 10, 10).unwrap_err().to_string();
        assert!(err.contains("content-range"), "{err}");
        h.join().unwrap();

        // 4. 206 missing Content-Range: rejected immediately
        let (url, h) = one_shot_server(b"HTTP/1.1 206 Partial Content\r\nContent-Length: 10\r\nConnection: close\r\n\r\n0123456789", false);
        let c = Client::new(&url, crate::auth::fixed(7));
        let err = c.get_range("/zip", 10, 10).unwrap_err().to_string();
        assert!(err.contains("content-range"), "{err}");
        h.join().unwrap();

        // 5. 206 with valid Content-Range but mismatched Content-Length: rejected immediately
        let (url, h) = one_shot_server(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 10-19/100\r\nContent-Length: 1073741824\r\nConnection: close\r\n\r\n", true);
        let c = Client::new(&url, crate::auth::fixed(7));
        let err = c.get_range("/zip", 10, 10).unwrap_err().to_string();
        assert!(err.contains("content-length 1073741824, not 10"), "{err}");
        h.join().unwrap();

        // 6. 206 chunked (no Content-Length) streaming more than len bytes: stopped at len + 1
        let (url, h) = one_shot_server(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 10-19/100\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n14\r\n01234567890123456789\r\n0\r\n\r\n", false);
        let c = Client::new(&url, crate::auth::fixed(7));
        let err = c.get_range("/zip", 10, 10).unwrap_err().to_string();
        assert!(err.contains("11 bytes, not 10"), "{err}");
        h.join().unwrap();

        // 7. valid_content_range edge cases
        assert!(valid_content_range("bytes 0-0/1", 0, 0));
        assert!(valid_content_range("bytes 10-19/*", 10, 19));
        assert!(!valid_content_range("bytes 10-19/19", 10, 19), "total must exceed end");
        assert!(!valid_content_range("bytes 10-20/100", 10, 19));
        assert!(!valid_content_range("items 10-19/100", 10, 19));

        // 8. Truncated 502 refusal retries and succeeds when next attempt returns valid 206
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicU32::new(0));
        let hits_srv = Arc::clone(&hits);
        let h = std::thread::spawn(move || {
            for _ in 0..2 {
                if let Ok((mut stream, _)) = listener.accept() {
                    let n = hits_srv.fetch_add(1, Ordering::SeqCst);
                    let mut req = [0u8; 2048];
                    let _ = stream.read(&mut req);
                    if n == 0 {
                        // Declares 100 bytes but closes immediately after 5 bytes
                        let _ = stream.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 100\r\nConnection: close\r\n\r\nerror");
                    } else {
                        let _ = stream.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 10-19/100\r\nContent-Length: 10\r\nConnection: close\r\n\r\n0123456789");
                    }
                    let _ = stream.flush();
                }
            }
        });
        let c = Client::new(&format!("http://{addr}"), crate::auth::fixed(7));
        assert_eq!(c.get_range("/zip", 10, 10).unwrap(), b"0123456789");
        assert_eq!(hits.load(Ordering::SeqCst), 2, "retried truncated 502");
        h.join().unwrap();

        // 9. Complete refusal returns immediately after 1 request (no retry)
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicU32::new(0));
        let hits_srv = Arc::clone(&hits);
        let h = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                hits_srv.fetch_add(1, Ordering::SeqCst);
                let mut req = [0u8; 2048];
                let _ = stream.read(&mut req);
                let _ = stream.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 5\r\nConnection: close\r\n\r\nerror");
                let _ = stream.flush();
            }
        });
        let c = Client::new(&format!("http://{addr}"), crate::auth::fixed(7));
        assert!(c.get_range("/zip", 10, 10).is_err());
        assert_eq!(hits.load(Ordering::SeqCst), 1, "complete refusal does not retry");
        h.join().unwrap();
    }
}
