//! The box mover (docs/self-host/move-agents.md): `fragment-box mover`,
//! run by a box's IT on the machine Finite delivers their people's old
//! agents to. IT keep the list of whose agent goes where (list.rs); Finite
//! stops each old agent and stages its files there, scanned
//! (`<staged>/<Agent ID>/home.zip`). The box mover offers what the list
//! says, and uploads a person's files when they say Yes, through the box's
//! own mover routes (`/api/migrations/mover/…`, docs/migrations.md), as
//! finite-mono's mover does for finite.chat. It signs each call with its
//! own key, whose npub the box's config names (`migrations.mover`).
//!
//! | Command | Does | Reports |
//! |---|---|---|
//! | `stop_and_stage` | its staged zip, surveyed, then sent in parts and completed with its manifest | `stopped` (Finite stopped the old agent when it staged its files), `progress`, `staged`; or `failed` |
//! | `retire` | nothing more: Finite retires the old agent on its hosted service | `retired` |
//! | `restart` | nothing: the old agent is Finite's to start, and its files stay staged here | `failed`, which ends the command; its move is offered again |
//!
//! It scans nothing (Finite scanned the files as it staged them) and hands
//! off no secret: it holds none. A zip holding Brains is sent only with
//! the `brains.json` Finite wrote beside it (staged.rs).
//!
//! Each roster's answer says where each row's move is (`RosterTaken`'s
//! `rows`), and the box mover tells IT each row's status in plain words,
//! by its `#` and Agent ID, never an email (`said`): what their list came
//! to, and when the box did not follow it, why, and what they can do.

pub mod list;
pub mod staged;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use fragment_nip98::Keys;
use fragment_proto::migrations::{
    Command, CommandKind, Has, Manifest, MoveState, Report, Reported, Roster, RosterAgent, RosterPerson, RosterRow, RosterTaken, Sizes, StageCompleted, StagePart, StageParts, MAILBOX_MAX, PARTS_MAX, PART_MAX_BYTES, ROSTER_AGENTS_MAX, ROSTER_PEOPLE_MAX,
    STAGE_FORMAT, TEXT_MAX_BYTES, WHY_MAX_BYTES,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use list::{BringOver, Row};
use staged::{Survey, BRAINS, ZIP};

/// How often `run` pushes IT's list and then reads its mailbox (`tick`).
pub const EVERY: Duration = Duration::from_secs(10);
/// How often a stage in flight says how far it is (the box holds one that
/// says nothing for an hour).
pub const PROGRESS_EVERY: Duration = Duration::from_secs(60);
/// Commands `run` holds at once, each on its thread: every one the box's
/// mailbox lists, so each Yes is told it stopped within the box's hour,
/// however many come at once.
pub const IN_HAND_MAX: usize = MAILBOX_MAX;
/// Zips sent at once, each with one part's buffer (64 MiB); a stage
/// waiting its turn says so (`progress`, nothing sent), as one in flight
/// does, so the box holds it no sooner.
pub const UPLOADS_MAX: usize = 4;
/// Every part but the last has this size (R2 takes equal parts).
pub const PART_BYTES: usize = PART_MAX_BYTES as usize;
/// A call's time, but a part's.
const CALL_TIMEOUT: Duration = Duration::from_secs(60);
/// A part's time: 64 MiB at 40 KB/s, a slow Wi-Fi's.
const PART_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// Its key file at most: 64 hex and a newline.
const KEY_BYTES_MAX: u64 = 1024;
/// How a finite.computer agent's files are laid out in its zip, for the
/// importer.
const LAYOUT: &str = "finite-computer";

/// The box mover's settings: one JSON file of no secrets.
///
/// ```json
/// {
///   "platform": "https://chat.example.net",
///   "key_file": "/Users/Shared/box-mover/mover.key",
///   "locks": "/Users/Shared/box-mover/locks",
///   "list": "/Users/Shared/box-mover/agents.csv",
///   "staged": "/Users/Shared/agent-files"
/// }
/// ```
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoverConfig {
    /// The box's platform, as people's browsers reach it.
    pub platform: String,
    pub key_file: PathBuf,
    /// The box mover's own folder: its run locks and its last `seq`.
    pub locks: PathBuf,
    /// IT's list of agents to bring over (CSV).
    pub list: PathBuf,
    /// The staged files: `<staged>/<Agent ID>/home.zip`.
    pub staged: PathBuf,
}

impl MoverConfig {
    pub fn read(path: &Path) -> Result<MoverConfig> {
        let text = crate::config::read_file(path, false)?;
        let c: MoverConfig = serde_json::from_str(&text).with_context(|| format!("{}: not the box mover's settings (docs/self-host/move-agents.md)", path.display()))?;
        crate::config::origin("platform", &c.platform)?;
        for (field, p) in [("key_file", &c.key_file), ("locks", &c.locks), ("list", &c.list), ("staged", &c.staged)] {
            anyhow::ensure!(p.is_absolute(), "{field}: {} is a full path (from /)", p.display());
        }
        Ok(MoverConfig { platform: c.platform.trim_end_matches('/').to_string(), ..c })
    }
}

/// The box mover's key, from `path`; made there (owner-only) when `make`
/// and there is none. One a file others may read is refused.
pub fn key(path: &Path, make: bool) -> Result<Keys> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    match std::fs::metadata(path) {
        Ok(meta) => {
            anyhow::ensure!(meta.len() <= KEY_BYTES_MAX, "{} is no key: past {KEY_BYTES_MAX} bytes", path.display());
            let text = crate::config::read_secret(path)?;
            Keys::from_secret_hex(&text).with_context(|| format!("{} holds no key (64 hex: a file `fragment-box mover key` made)", path.display()))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound && make => {
            let keys = Keys::generate();
            let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path).with_context(|| format!("make {}", path.display()))?;
            writeln!(f, "{}", keys.secret_hex()).with_context(|| format!("write {}", path.display()))?;
            Ok(keys)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => bail!("no key at {}: make it with `fragment-box mover key --config <file>`", path.display()),
        Err(e) => Err(e).with_context(|| format!("read {}", path.display())),
    }
}

pub fn npub(keys: &Keys) -> String {
    fragment_core::npub::encode(keys.pubkey_hex())
}

/// A call the box answered with an error, or could not be made.
#[derive(Debug, thiserror::Error)]
pub enum CallError {
    #[error("{call}: the box answered {status}: {body}")]
    Refused { call: String, status: u16, body: String },
    #[error("{call}: {why}")]
    Down { call: String, why: String },
}

impl CallError {
    /// The box no longer takes this command's report or upload: another
    /// command is its move's now (403 a stage not its own, 409 a report
    /// on another, or an upload while it does not stage).
    fn stale(&self) -> bool {
        matches!(self, CallError::Refused { status: 403 | 409, .. })
    }
}

/// The box's mover routes, each call signed with the mover's key (NIP-98).
/// Called from several threads at once.
pub struct Platform {
    base: String,
    keys: Keys,
    http: reqwest::blocking::Client,
}

impl Platform {
    /// `base`: the box's platform origin, as people reach it.
    pub fn new(base: &str, keys: Keys) -> Result<Platform> {
        let http = reqwest::blocking::Client::builder().connect_timeout(Duration::from_secs(30)).timeout(CALL_TIMEOUT).build().context("an HTTP client")?;
        Ok(Platform { base: base.trim_end_matches('/').to_string(), keys, http })
    }

    pub fn npub(&self) -> String {
        npub(&self.keys)
    }

    /// One signed call, its body (if any) of `kind`, its answer's text.
    fn send(&self, method: &str, path: &str, body: Option<(&[u8], &str)>, payload: Option<&str>, timeout: Duration) -> Result<String, CallError> {
        let url = format!("{}{path}", self.base);
        let call = format!("{method} {path}");
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let auth = match payload {
            Some(sha) => self.keys.header_for_payload(method, &url, Some(sha), now),
            None => self.keys.header(method, &url, body.map(|(b, _)| b).unwrap_or_default(), now),
        };
        let method_of = method.parse::<reqwest::Method>().map_err(|e| CallError::Down { call: call.clone(), why: e.to_string() })?;
        let mut req = self.http.request(method_of, &url).header("authorization", auth).timeout(timeout);
        if let Some((bytes, kind)) = body {
            req = req.header("content-type", kind).body(bytes.to_vec());
        }
        let resp = req.send().map_err(|e| CallError::Down { call: call.clone(), why: e.to_string() })?;
        let status = resp.status().as_u16();
        let text = resp.text().map_err(|e| CallError::Down { call: call.clone(), why: e.to_string() })?;
        match status {
            200..=299 => Ok(text),
            _ => Err(CallError::Refused { call, status, body: short(&text, TEXT_MAX_BYTES) }),
        }
    }

    fn json<T: DeserializeOwned>(&self, method: &str, path: &str, body: Option<&impl Serialize>) -> Result<T, CallError> {
        let bytes = body.map(|b| serde_json::to_vec(b).expect("a request serializes"));
        let text = self.send(method, path, bytes.as_deref().map(|b| (b, "application/json")), None, CALL_TIMEOUT)?;
        serde_json::from_str(&text).map_err(|e| CallError::Down { call: format!("{method} {path}"), why: format!("an answer it can't read: {e}") })
    }

    /// The roster pushed, and the box's answer. A row of it this release
    /// can't read (a state or a reason of a newer box's: both are open)
    /// is left out, so its status says the box mover can't tell (`told`).
    pub fn push_roster(&self, roster: &Roster) -> Result<RosterTaken, CallError> {
        #[derive(Deserialize)]
        struct Taken {
            bound: u32,
            withdrawn: u32,
            replay: bool,
            #[serde(default)]
            rows: Vec<serde_json::Value>,
        }
        let t: Taken = self.json("PUT", "/api/migrations/mover/roster", Some(roster))?;
        Ok(RosterTaken { bound: t.bound, withdrawn: t.withdrawn, replay: t.replay, rows: t.rows.into_iter().filter_map(|r| serde_json::from_value(r).ok()).collect() })
    }

    /// The mailbox's commands this mover knows; one of a kind it does not
    /// is left there, done by no one (`CommandKind` is open).
    pub fn mailbox(&self) -> Result<Vec<Command>, CallError> {
        #[derive(Deserialize)]
        struct Mailbox {
            commands: Vec<serde_json::Value>,
        }
        let m: Mailbox = self.json("GET", "/api/migrations/mover/mailbox", None::<&()>)?;
        Ok(m.commands.into_iter().filter_map(|c| serde_json::from_value(c).ok()).collect())
    }

    pub fn report(&self, old: &str, report: &Report) -> Result<Reported, CallError> {
        self.json("POST", &format!("/api/migrations/mover/agents/{old}/report"), Some(report))
    }

    pub fn parts(&self, stage: &str) -> Result<Vec<StagePart>, CallError> {
        Ok(self.json::<StageParts>("GET", &format!("/api/migrations/mover/stages/{stage}/parts"), None::<&()>)?.parts)
    }

    /// Part `n` of `stage`, `sha256` (hex) its bytes' hash, named in its
    /// signed URL.
    pub fn put_part(&self, stage: &str, n: u32, bytes: &[u8], sha256: &str) -> Result<StagePart, CallError> {
        let path = format!("/api/migrations/mover/stages/{stage}/parts/{n}?sha256={sha256}");
        let text = self.send("PUT", &path, Some((bytes, "application/octet-stream")), Some(sha256), PART_TIMEOUT)?;
        serde_json::from_str(&text).map_err(|e| CallError::Down { call: format!("PUT {path}"), why: format!("an answer it can't read: {e}") })
    }

    pub fn complete(&self, stage: &str, manifest: &Manifest) -> Result<StageCompleted, CallError> {
        self.json("POST", &format!("/api/migrations/mover/stages/{stage}/complete"), Some(&serde_json::json!({ "manifest": manifest })))
    }
}

/// One row of IT's list, as the box mover found it: printed by its `#`
/// and its Agent ID alone, never a person's email.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowStatus {
    pub row: String,
    pub agent: String,
    /// `offered…`, `moving…`, `kept…`, `waiting: …`, `refused: …`, …
    pub status: String,
}

impl std::fmt::Display for RowStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "row {} ({}): {}", self.row, self.agent, self.status)
    }
}

/// What a row offered came to on the box, in IT's words: the box's answer
/// for it (`RosterRow`). Where the box keeps a move from the person the
/// row names (`kept`), it says why, and what IT can do.
pub fn said(r: &RosterRow) -> String {
    let old = &r.old;
    if r.kept {
        let to_them = "kept: it stays with the person who said Yes to it, who is not the one this row's address signs in as now. If this address is their new one, it is theirs again once they sign in with it.";
        return match r.state {
            MoveState::Moved => "kept: it moved to the person who said Yes to it, who is not the one this row's address signs in as now. It is theirs: nothing more moves.".into(),
            _ if r.restartable => format!("{to_them} To offer it to this row's address instead: fragment operator restart-old {old} (what arrived stays with the person who said Yes)."),
            _ => format!("{to_them} The box can't offer it to this row's address: its old agent is retired, or its retirement began, so there is no copy left to start again. What it holds reaches anyone else only through the person who said Yes."),
        };
    }
    match r.state {
        MoveState::Listed => "offered: no one has signed in to the box with this address yet. If its person has, the box knows them by another email: put that one in New address.".into(),
        MoveState::Open => "offered: its person has the offer.".into(),
        MoveState::Later => "offered: its person said Not now, and is asked again a day later.".into(),
        MoveState::Never => "offered: its person said Never. They can change their mind on the box's move page.".into(),
        MoveState::Asked | MoveState::Staging => "moving: its person said Yes, and its files are on their way to the box.".into(),
        MoveState::Importing => "moving: its agent is bringing its files in.".into(),
        MoveState::Retiring => format!("moved: once its person is happy with it, fragment operator retire {old}, then tell Finite."),
        MoveState::Moved => "moved.".into(),
        MoveState::Held => format!("held: {}. Fix what it says, then fragment operator retry {old}.", r.reason.map_or("no reason given", |why| why.as_str())),
        MoveState::Archiving | MoveState::Archived => "archived at the cutoff: its person can still say Yes on the box's move page, for 90 days. If they can't see it, check this row's address is the one they sign in with.".into(),
        MoveState::Expired => "expired: its 90 days after the cutoff passed, and its files are gone from the box.".into(),
        MoveState::Withdrawn => format!("withdrawn by an operator: fragment operator include {old} offers it again."),
    }
}

/// The staged folders' names, as the disk spells them (`roster_of`).
pub fn staged_folders(staged: &Path) -> io::Result<HashSet<String>> {
    std::fs::read_dir(staged)?.map(|e| Ok(e?.file_name().to_string_lossy().into_owned())).collect()
}

/// The roster IT's list says now (`today`, `YYYY-MM-DD`), and each row's
/// status before the box's answer. A row is offered once it has an
/// address, IT's word (when the list has `Bring over`), and its staged
/// zip; one holding Brains also its `brains.json`. Rows of one address
/// are one person's. A row's folder is the one `folders` spells as its
/// Agent ID exactly: a Mac's disk finds `wren`'s for `Wren`, another
/// agent's files.
pub fn roster_of(rows: &[Row], staged: &Path, folders: &HashSet<String>, today: &str, holds_brains: &dyn Fn(&Path) -> Result<bool, String>) -> (Vec<RosterPerson>, Vec<RowStatus>) {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for row in rows {
        *seen.entry(row.old.as_str()).or_default() += 1;
    }
    let mut people: Vec<RosterPerson> = Vec::new();
    let mut statuses = Vec::with_capacity(rows.len());
    for row in rows {
        let zip = staged.join(&row.old).join(ZIP);
        let status = if let Some(why) = &row.refused {
            format!("refused: {why}")
        } else if seen[row.old.as_str()] > 1 {
            "refused: its Agent ID is on another row too".into()
        } else if row.email.is_none() {
            "waiting: no address yet".into()
        } else if !row.bring_over.now(today) {
            match &row.bring_over {
                BringOver::From(day) => format!("waiting: bring over from {day}"),
                _ => "waiting: not marked to bring over".into(),
            }
        } else if !folders.contains(&row.old) {
            match folders.iter().find(|f| f.eq_ignore_ascii_case(&row.old)) {
                Some(f) => format!("refused: its staged folder is {f}, not {}: another agent's, as far as the box can tell", row.old),
                None => "waiting: its files are not staged yet".into(),
            }
        } else {
            match std::fs::metadata(&zip) {
                Err(_) => "waiting: its files are not staged yet".into(),
                Ok(meta) => match holds_brains(&zip) {
                    Err(why) => format!("refused: {why}"),
                    Ok(true) if !zip.with_file_name(BRAINS).is_file() => format!("waiting: its zip holds Brains, and no {BRAINS} beside it yet"),
                    Ok(_) => offer(&mut people, row, meta.len()),
                },
            }
        };
        statuses.push(RowStatus { row: row.number.clone(), agent: row.old.clone(), status });
    }
    (people, statuses)
}

/// `row` in its person's place in `people`, if there is room.
fn offer(people: &mut Vec<RosterPerson>, row: &Row, zip_bytes: u64) -> String {
    let email = row.email.clone().expect("an offered row has its address");
    let at = match people.iter().position(|person| person.email == email) {
        Some(at) => at,
        None if people.len() == ROSTER_PEOPLE_MAX => return format!("refused: the list names more than {ROSTER_PEOPLE_MAX} people"),
        None => {
            // a box binds people by email: no WorkOS id is read
            people.push(RosterPerson { workos_id: String::new(), email, agents: Vec::new() });
            people.len() - 1
        }
    };
    let person = &mut people[at];
    if person.agents.len() == ROSTER_AGENTS_MAX {
        return format!("refused: its address has {ROSTER_AGENTS_MAX} agents on the list already");
    }
    person.agents.push(RosterAgent {
        old: row.old.clone(),
        name: row.name.clone(),
        picture_url: None,
        last_active_ms: None,
        sizes: Sizes { cache: 0, history: 0, work: 0, staged: zip_bytes, total: zip_bytes },
        brains: Vec::new(),
        sites: Vec::new(),
        has: Has { telegram: false, openrouter: false, nostr: false },
    });
    "offered".into()
}

/// Each offered row's status, as the box answered its roster. One the
/// answer doesn't say (a box of another release) is said to be offered,
/// and no more.
pub fn told(statuses: &mut [RowStatus], taken: &RosterTaken) {
    let rows: BTreeMap<&str, &RosterRow> = taken.rows.iter().map(|r| (r.old.as_str(), r)).collect();
    for s in statuses.iter_mut().filter(|s| s.status == "offered") {
        s.status = match rows.get(s.agent.as_str()) {
            Some(r) => said(r),
            None => "offered: the box doesn't say where its move is (is this box mover the box's release?).".into(),
        };
    }
}

/// A roster's snapshot id: the same people and agents, the same id, so a
/// list unchanged is a replay.
pub fn snapshot(people: &[RosterPerson]) -> String {
    let bytes = serde_json::to_vec(people).expect("a roster serializes");
    format!("box-{}", &hex::encode(Sha256::digest(bytes))[..32])
}

/// `text` cut to at most `max` bytes, on a character's edge.
fn short(text: &str, max: usize) -> String {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as i64)
}

/// The box mover's reports' `seq`: each greater than the last, kept in a
/// file so a restart never goes back (the box takes a seq once).
pub struct SeqClock {
    last: u64,
    kept: PathBuf,
    read: bool,
}

impl SeqClock {
    pub fn kept_in(kept: PathBuf) -> SeqClock {
        SeqClock { last: 0, kept, read: false }
    }

    /// The next seq, kept before it is used: now in ms, or one past the last.
    pub fn next(&mut self) -> io::Result<u64> {
        if !self.read {
            let last = match std::fs::read_to_string(&self.kept) {
                Ok(text) => text.trim().parse::<u64>().map_err(|_| io::Error::new(io::ErrorKind::InvalidData, format!("{} holds no seq", self.kept.display())))?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => 0,
                Err(e) => return Err(e),
            };
            self.last = self.last.max(last);
            self.read = true;
        }
        let next = (now_ms().max(0) as u64).max(self.last + 1);
        let fresh = self.kept.with_extension("new");
        std::fs::write(&fresh, next.to_string())?;
        std::fs::rename(&fresh, &self.kept)?;
        self.last = next;
        Ok(next)
    }
}

/// Why a command stopped short.
enum Stop {
    /// Its move has another command now: nothing more of this one.
    Stale,
    /// It can't be done as it is (`step`, `why`): reported `failed`.
    Failed(&'static str, String),
    /// The box didn't answer as it should: tried again at the next poll.
    Down(CallError),
}

impl From<CallError> for Stop {
    fn from(e: CallError) -> Stop {
        if e.stale() {
            Stop::Stale
        } else {
            Stop::Down(e)
        }
    }
}

/// What a command came to, as `run` prints it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worked {
    pub old: String,
    pub kind: CommandKind,
    /// `staged`, `retired`, `offered again`, `failed: <step>: <why>` or `stale`.
    pub outcome: String,
}

impl std::fmt::Display for Worked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({}): {}", self.old, self.kind.as_str(), self.outcome)
    }
}

/// The box mover at work.
pub struct BoxMover<'a> {
    pub platform: &'a Platform,
    pub list: PathBuf,
    pub staged: PathBuf,
    pub locks: PathBuf,
    pub part_bytes: usize,
    pub progress_every: Duration,
    /// Zips sent at once (`UPLOADS_MAX`).
    pub uploads_max: usize,
    /// Uploads in flight, and their end told to those waiting.
    uploads: (Mutex<usize>, Condvar),
    /// One clock for every thread's reports, kept in `locks`.
    seq: Mutex<SeqClock>,
    /// Whether each zip holds Brains, by its path, size and time: a zip is
    /// staged once, so the list's next roster reads no zip again.
    brains: Mutex<HashMap<PathBuf, Seen>>,
}

/// A zip as last seen: its size and time, and whether it holds Brains.
#[derive(Clone, Copy)]
struct Seen {
    len: u64,
    modified: Option<SystemTime>,
    brains: bool,
}

impl<'a> BoxMover<'a> {
    pub fn new(platform: &'a Platform, config: &MoverConfig) -> Result<BoxMover<'a>> {
        std::fs::create_dir_all(&config.locks).with_context(|| format!("make {}", config.locks.display()))?;
        Ok(BoxMover {
            platform,
            list: config.list.clone(),
            staged: config.staged.clone(),
            locks: config.locks.clone(),
            part_bytes: PART_BYTES,
            progress_every: PROGRESS_EVERY,
            uploads_max: UPLOADS_MAX,
            uploads: (Mutex::new(0), Condvar::new()),
            seq: Mutex::new(SeqClock::kept_in(config.locks.join("seq"))),
            brains: Mutex::default(),
        })
    }

    fn holds_brains(&self, zip: &Path) -> Result<bool, String> {
        let meta = std::fs::metadata(zip).map_err(|e| e.to_string())?;
        let (len, modified) = (meta.len(), meta.modified().ok());
        if let Some(seen) = self.brains.lock().unwrap().get(zip) {
            if (seen.len, seen.modified) == (len, modified) {
                return Ok(seen.brains);
            }
        }
        let brains = staged::holds_brains(zip)?;
        self.brains.lock().unwrap().insert(zip.to_path_buf(), Seen { len, modified, brains });
        Ok(brains)
    }

    /// The roster IT's list says now, and each row's status. A list or a
    /// staged folder that can't be read pushes nothing: it never withdraws
    /// what it can't see.
    pub fn roster(&self) -> Result<(Roster, Vec<RowStatus>)> {
        let rows = list::read(&self.list)?;
        anyhow::ensure!(self.staged.is_dir(), "{}: the staged files' folder is not there: nothing is pushed while it can't be read", self.staged.display());
        let now = now_ms();
        let folders = staged_folders(&self.staged).with_context(|| format!("{}: the staged files' folder can't be read: nothing is pushed while it can't", self.staged.display()))?;
        let (people, statuses) = roster_of(&rows, &self.staged, &folders, &list::today(now), &|zip| self.holds_brains(zip));
        Ok((Roster { snapshot: snapshot(&people), observed_ms: now, people }, statuses))
    }

    /// The roster pushed, and each row's status as the box answered it.
    pub fn push_roster(&self) -> Result<(RosterTaken, Vec<RowStatus>)> {
        let (roster, mut statuses) = self.roster()?;
        let taken = self.platform.push_roster(&roster)?;
        told(&mut statuses, &taken);
        Ok((taken, statuses))
    }

    /// Each command in the mailbox, oldest first, done in turn: only one
    /// the mailbox still holds when its turn comes is done.
    pub fn work_mailbox(&self) -> Result<Vec<Worked>, CallError> {
        let mut worked = Vec::new();
        let mut seen = HashSet::new();
        loop {
            let Some(command) = self.platform.mailbox()?.into_iter().find(|c| !seen.contains(&c.id)) else { break };
            seen.insert(command.id.clone());
            worked.push(self.work(&command)?);
        }
        Ok(worked)
    }

    /// Each command in the mailbox not in hand already (`in_hand`, at most
    /// `IN_HAND_MAX`), done on a thread of its own in `scope`, its result
    /// given to `done`. A command still held after its thread is done is
    /// taken again at the next call.
    pub fn take_mailbox<'s>(&'s self, scope: &'s std::thread::Scope<'s, '_>, in_hand: &'s Mutex<HashSet<String>>, done: &'s (dyn Fn(Result<Worked, CallError>) + Sync)) -> Result<(), CallError> {
        for command in self.platform.mailbox()? {
            {
                let mut held = in_hand.lock().unwrap();
                if held.len() >= IN_HAND_MAX || !held.insert(command.id.clone()) {
                    continue;
                }
            }
            scope.spawn(move || {
                done(self.work(&command));
                in_hand.lock().unwrap().remove(&command.id);
            });
        }
        Ok(())
    }

    pub fn work(&self, command: &Command) -> Result<Worked, CallError> {
        let done = match command.kind {
            CommandKind::StopAndStage => self.stage(command),
            CommandKind::Retire => self.retire(command),
            CommandKind::Restart => self.restart(command),
        };
        let outcome = match done {
            Ok(outcome) => outcome.to_string(),
            Err(Stop::Stale) => "stale: its move has moved on".into(),
            Err(Stop::Down(e)) => return Err(e),
            Err(Stop::Failed(step, why)) => {
                let why = short(&why, WHY_MAX_BYTES);
                let report = Report { step: Some(step.to_string()), why: Some(why.clone()), ..Report::of(&command.id, 0, "failed") };
                match self.report(command, report) {
                    Ok(_) | Err(Stop::Stale) => {}
                    Err(Stop::Down(e)) => return Err(e),
                    Err(Stop::Failed(at, why)) => return Err(CallError::Down { call: format!("report {}", command.id), why: format!("{at}: {why}") }),
                }
                format!("failed: {step}: {why}")
            }
        };
        Ok(Worked { old: command.old.clone(), kind: command.kind, outcome })
    }

    fn report(&self, command: &Command, report: Report) -> Result<Reported, Stop> {
        // the box mover's own disk: tried again, as a call the box didn't answer
        let seq = self.seq.lock().unwrap().next().map_err(|e| Stop::Down(CallError::Down { call: format!("report {}", command.id), why: format!("its seq ({}): {e}", self.locks.join("seq").display()) }))?;
        let reported = self.platform.report(&command.old, &Report { seq, ..report })?;
        if !reported.taken {
            return Err(Stop::Down(CallError::Refused { call: format!("report {}", command.id), status: 200, body: format!("seq {seq} was taken already: is another box mover running with this key?") }));
        }
        Ok(reported)
    }

    fn stage(&self, command: &Command) -> Result<&'static str, Stop> {
        let (Some(phase), Some(stage)) = (command.phase, command.stage.as_deref()) else {
            return Err(Stop::Failed("command", "a stop_and_stage needs its phase and stage".into()));
        };
        if !fragment_proto::migrations::valid_old(&command.old) {
            return Err(Stop::Failed("command", "its old agent's id is not one".into()));
        }
        if fragment_proto::migrations::stage_id(phase, &command.old, command.attempt) != stage {
            return Err(Stop::Failed("command", format!("stage {stage} is not this command's")));
        }
        if !staged_folders(&self.staged).map_err(|e| Stop::Failed("stage", e.to_string()))?.contains(&command.old) {
            return Err(Stop::Failed("stage", format!("no staged folder is spelled {}", command.old)));
        }
        let folder = self.staged.join(&command.old);
        let zip = folder.join(ZIP);
        if !zip.is_file() {
            return Err(Stop::Failed("stage", format!("no files are staged for it here ({})", zip.display())));
        }
        let survey = staged::survey(&zip).map_err(|why| Stop::Failed("stage", why))?;
        let restricted_folders = staged::restricted(&folder, &survey).map_err(|why| Stop::Failed("brains", why))?;
        let _held = lock(&self.locks, stage).map_err(|why| Stop::Failed("lock", why))?;
        // Finite stopped the old agent when it staged its files
        self.report(command, Report::of(&command.id, 0, "stopped"))?;
        let _slot = self.upload_slot(command)?;
        let mut last = Instant::now();
        let mut progress = |bytes: u64| {
            if last.elapsed() < self.progress_every {
                return;
            }
            last = Instant::now();
            // best effort: a lost progress report only nears the deadline
            let _ = self.report(command, Report { bytes: Some(bytes), files: Some(survey.files_in(bytes)), ..Report::of(&command.id, 0, "progress") });
        };
        let sha256 = upload(self.platform, stage, &zip, survey.zip_bytes, self.part_bytes, &mut progress)?;
        let mut manifest = manifest_of(command, phase, &survey, sha256, restricted_folders);
        staged::fit_manifest(&mut manifest, survey.left_files.clone());
        let completed = self.platform.complete(stage, &manifest)?;
        if completed.zip_bytes != manifest.zip_bytes {
            return Err(Stop::Failed("stage", format!("the box completed {} bytes; the zip is {}", completed.zip_bytes, manifest.zip_bytes)));
        }
        self.report(command, Report { manifest_sha256: Some(completed.manifest_sha256), bytes: Some(manifest.bytes), files: Some(manifest.files), ..Report::of(&command.id, 0, "staged") })?;
        Ok("staged")
    }

    /// One of `uploads_max` uploads, waited for: until then the stage says
    /// each `progress_every` that it waits (nothing sent), and a command
    /// moved on (`stale`) waits no more.
    fn upload_slot(&self, command: &Command) -> Result<Slot<'_>, Stop> {
        let (count, freed) = &self.uploads;
        let mut last = Instant::now();
        let mut held = count.lock().unwrap();
        loop {
            if *held < self.uploads_max {
                *held += 1;
                return Ok(Slot(&self.uploads));
            }
            let left = self.progress_every.saturating_sub(last.elapsed());
            if !left.is_zero() {
                held = freed.wait_timeout(held, left).unwrap().0;
                continue;
            }
            drop(held);
            let waiting = Report { bytes: Some(0), files: Some(0), ..Report::of(&command.id, 0, "progress") };
            // best effort, as a stage's progress: only a moved-on command stops
            if let Err(Stop::Stale) = self.report(command, waiting) {
                return Err(Stop::Stale);
            }
            last = Instant::now();
            held = count.lock().unwrap();
        }
    }

    fn retire(&self, command: &Command) -> Result<&'static str, Stop> {
        let Some(mark) = command.mark else {
            return Err(Stop::Failed("command", "a retire needs its mark (as)".into()));
        };
        let mark = serde_json::to_value(mark).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let receipt = format!("box mover: marked {mark}; the old agent was stopped on Finite's hosted service when Finite staged its files, and Finite retires it there");
        self.report(command, Report { receipt: Some(receipt), ..Report::of(&command.id, 0, "retired") })?;
        Ok("retired")
    }

    /// Staff gave the old agent back (`restart-old`), or IT's list gave
    /// its move to someone else before its import began: the old agent is
    /// Finite's to start, not the box's, and its files stay staged here
    /// for whoever says Yes next. The command ends with a `failed` saying
    /// so; its move is offered again either way.
    fn restart(&self, command: &Command) -> Result<&'static str, Stop> {
        let why = "the old agent is on Finite's hosted service: this box can't start it, and its files stay staged here";
        self.report(command, Report { step: Some("restart".into()), why: Some(why.into()), ..Report::of(&command.id, 0, "failed") })?;
        Ok("offered again (its old copy stays stopped: ask Finite if it should run again)")
    }
}

/// The manifest of `survey`'s zip, sent whole (`sha256`), for `command`.
fn manifest_of(command: &Command, phase: fragment_proto::migrations::Phase, survey: &Survey, sha256: String, restricted_folders: Vec<fragment_proto::migrations::RestrictedBrain>) -> Manifest {
    Manifest {
        format: STAGE_FORMAT.to_string(),
        old: command.old.clone(),
        phase,
        attempt: command.attempt,
        layout: LAYOUT.to_string(),
        zip_bytes: survey.zip_bytes,
        zip_sha256: sha256,
        bytes: survey.bytes,
        files: survey.files,
        left: survey.left.clone(),
        left_more: (survey.left_more > 0).then_some(survey.left_more),
        simplex: survey.simplex,
        restricted_folders,
    }
}

/// An upload in flight, ended when dropped.
struct Slot<'a>(&'a (Mutex<usize>, Condvar));

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        *self.0 .0.lock().unwrap() -= 1;
        self.0 .1.notify_all();
    }
}

/// Send the zip at `zip` (`bytes` long) as `stage`'s parts, in order, each
/// skipped when the box holds those exact bytes already (a resume), and
/// return the zip's SHA-256. The file is read once, whole.
fn upload(platform: &Platform, stage: &str, zip: &Path, bytes: u64, part_bytes: usize, progress: &mut dyn FnMut(u64)) -> Result<String, Stop> {
    let parts = bytes.div_ceil(part_bytes as u64);
    if bytes == 0 || parts > u64::from(PARTS_MAX) {
        return Err(Stop::Failed("stage", format!("its zip is {bytes} bytes: 1 byte to {PARTS_MAX} parts")));
    }
    let taken: BTreeMap<u32, StagePart> = platform.parts(stage)?.into_iter().map(|part| (part.n, part)).collect();
    // a zip rewritten shorter since an attempt began: the box's parts past
    // its end would be completed with it, so this attempt can't finish, and
    // a fresh one starts over
    if let Some(past) = taken.keys().find(|n| u64::from(**n) > parts) {
        return Err(Stop::Failed("stage", format!("the box holds part {past} of an earlier upload, past this zip's {parts}: the zip was replaced since, so a fresh attempt starts over")));
    }
    let failed = |error: io::Error| Stop::Failed("stage", format!("{}: {error}", zip.display()));
    let mut file = File::open(zip).map_err(failed)?;
    let mut whole = Sha256::new();
    let mut body = vec![0; part_bytes];
    let mut sent = 0u64;
    for n in 1..=parts as u32 {
        let length = (bytes - sent).min(part_bytes as u64) as usize;
        file.read_exact(&mut body[..length]).map_err(failed)?;
        let part = &body[..length];
        whole.update(part);
        let sha256 = hex::encode(Sha256::digest(part));
        let same = taken.get(&n).is_some_and(|had| had.bytes == length as u64 && had.sha256.eq_ignore_ascii_case(&sha256));
        if !same {
            let answer = platform.put_part(stage, n, part, &sha256)?;
            if answer.n != n || answer.bytes != length as u64 || !answer.sha256.eq_ignore_ascii_case(&sha256) {
                return Err(Stop::Down(CallError::Down { call: format!("PUT part {n} of {stage}"), why: "the box took other bytes than were sent".into() }));
            }
        }
        sent += length as u64;
        progress(sent);
    }
    let mut rest = [0u8; 1];
    if file.read(&mut rest).map_err(failed)? != 0 {
        return Err(Stop::Failed("stage", "its zip grew while it was sent".into()));
    }
    Ok(hex::encode(whole.finalize()))
}

/// A run lock in `locks`, held while the returned file is open.
fn lock(locks: &Path, name: &str) -> Result<File, String> {
    let path = locks.join(format!("{name}.lock"));
    let file = File::options().create(true).truncate(false).write(true).open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => Err("another run is staging this old agent".into()),
        Err(std::fs::TryLockError::Error(e)) => Err(format!("{}: {e}", path.display())),
    }
}

/// `fragment-box mover check`: the settings, its key, IT's list and the
/// staged files read, and whether the box knows its key; nothing pushed.
pub fn check(config: &MoverConfig) -> Result<Vec<String>> {
    let keys = key(&config.key_file, false)?;
    let platform = Platform::new(&config.platform, keys)?;
    let mover = BoxMover::new(&platform, config)?;
    let (roster, statuses) = mover.roster()?;
    let mut lines: Vec<String> = statuses.iter().map(ToString::to_string).collect();
    let offered = roster.people.iter().map(|p| p.agents.len()).sum::<usize>();
    lines.push(format!("{offered} of {} rows would be offered", statuses.len()));
    match platform.mailbox() {
        Ok(commands) => lines.push(format!("the box knows this mover ({}); {} commands wait for it", platform.npub(), commands.len())),
        Err(CallError::Refused { status: 401 | 403, .. }) => {
            bail!("the box refuses this mover's key: add its npub ({}) to migrations.mover in the box's config, and restart Fragment", platform.npub())
        }
        Err(CallError::Refused { status: 404, .. }) => bail!("the box takes no moves: add migrations to its config (docs/self-host/move-agents.md), and restart Fragment"),
        Err(e) => return Err(e.into()),
    }
    Ok(lines)
}

impl BoxMover<'_> {
    /// One turn of `run`: IT's list pushed, each row's status printed when
    /// any changed since `said`, and then, only if the box took the list,
    /// the mailbox taken. A command is worked only under the list as IT
    /// left it: after `restart-old` offers a move under its old address,
    /// a Yes its holder gives is given back by this push, unstaged
    /// (`reowned`), before the mailbox is read.
    pub fn tick<'s>(&'s self, scope: &'s std::thread::Scope<'s, '_>, in_hand: &'s Mutex<HashSet<String>>, done: &'s (dyn Fn(Result<Worked, CallError>) + Sync), said: &mut Option<Vec<RowStatus>>) {
        match self.push_roster() {
            Ok((taken, statuses)) => {
                if said.as_ref() != Some(&statuses) {
                    for s in &statuses {
                        println!("{s}");
                    }
                    let offered = statuses.iter().filter(|s| !s.status.starts_with("waiting") && !s.status.starts_with("refused")).count();
                    println!("{offered} of {} rows offered; {} newly open, {} withdrawn{}", statuses.len(), taken.bound, taken.withdrawn, if taken.replay { "" } else { " (the box read the list again)" });
                    *said = Some(statuses);
                }
            }
            Err(e) => {
                eprintln!("box mover: {e:#}: nothing changed on the box, and no command is taken until it is");
                return;
            }
        }
        if let Err(e) = self.take_mailbox(scope, in_hand, done) {
            eprintln!("box mover: {e} (tried again soon)");
        }
    }
}

/// `fragment-box mover run`: a `tick` every `EVERY`, each command on a
/// thread of its own: an upload of hours holds back neither IT's next list
/// nor another person's Yes.
pub fn run(config: &MoverConfig) -> Result<()> {
    let keys = key(&config.key_file, false)?;
    let platform = Platform::new(&config.platform, keys)?;
    let mover = BoxMover::new(&platform, config)?;
    println!("box mover {} for {}: reading {} every {} s", platform.npub(), config.platform, config.list.display(), EVERY.as_secs());
    let in_hand = Mutex::new(HashSet::new());
    let done = |worked: Result<Worked, CallError>| match worked {
        Ok(w) => println!("{w}"),
        Err(e) => eprintln!("box mover: {e} (tried again soon)"),
    };
    std::thread::scope(|scope| {
        let mut said = None;
        loop {
            mover.tick(scope, &in_hand, &done, &mut said);
            std::thread::sleep(EVERY);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fragment_proto::migrations::HeldReason;

    fn row(n: &str, old: &str, email: Option<&str>, bring: BringOver) -> Row {
        Row { number: n.into(), old: old.into(), name: format!("Agent {old}"), email: email.map(str::to_string), bring_over: bring, refused: None }
    }

    /// Goal: IT's list becomes the roster the box takes: each row offered
    /// once it has an address, IT's word and its staged files (and, with
    /// Brains, its brains.json), rows of one address one person's, each
    /// status said by its # and Agent ID, never an email. Invalid: a row
    /// whose Agent ID is on two rows, or that the list refused, or whose
    /// folder is spelled otherwise (on a Mac's disk, `Crow`'s files are
    /// found for `crow`), is never offered, saying why. Replay: the same
    /// list, the same snapshot.
    #[test]
    fn the_list_becomes_a_roster() {
        let dir = std::env::temp_dir().join(format!("box-mover-roster-{}", std::process::id()));
        for old in ["wren", "kite", "owl", "Crow"] {
            std::fs::create_dir_all(dir.join(old)).unwrap();
            std::fs::write(dir.join(old).join(ZIP), b"zip").unwrap();
        }
        let rows = vec![
            row("1", "wren", Some("ann@example.org"), BringOver::Unmarked),
            row("2", "kite", Some("ann@example.org"), BringOver::Yes),
            row("3", "finch", Some("bob@example.org"), BringOver::Yes),
            row("4", "owl", Some("cy@example.org"), BringOver::From("2027-01-02".into())),
            row("5", "lark", None, BringOver::Yes),
            row("6", "dup", Some("dee@example.org"), BringOver::Yes),
            row("7", "dup", Some("dee@example.org"), BringOver::Yes),
            Row { refused: Some("its address is not an email".into()), ..row("8", "jay", None, BringOver::Yes) },
            row("9", "owl", Some("cy@example.org"), BringOver::NotYet),
            row("10", "crow", Some("eve@example.org"), BringOver::Yes),
        ];
        let brains = |zip: &Path| Ok(zip.parent().unwrap().ends_with("kite"));
        let (people, statuses) = roster_of(&rows, &dir, &staged_folders(&dir).unwrap(), "2027-01-01", &brains);
        let said: Vec<&str> = statuses.iter().map(|s| s.status.as_str()).collect();
        assert_eq!(
            said,
            [
                "offered",
                "waiting: its zip holds Brains, and no brains.json beside it yet",
                "waiting: its files are not staged yet",
                "refused: its Agent ID is on another row too",
                "waiting: no address yet",
                "refused: its Agent ID is on another row too",
                "refused: its Agent ID is on another row too",
                "refused: its address is not an email",
                "refused: its Agent ID is on another row too",
                "refused: its staged folder is Crow, not crow: another agent's, as far as the box can tell",
            ]
        );
        assert_eq!((people.len(), people[0].email.as_str(), people[0].agents.len(), people[0].workos_id.as_str()), (1, "ann@example.org", 1, ""));
        assert!(statuses.iter().all(|s| !s.to_string().contains('@')), "no email is printed");
        std::fs::write(dir.join("kite").join(BRAINS), b"{}").unwrap();
        let (people, _) = roster_of(&rows, &dir, &staged_folders(&dir).unwrap(), "2027-01-01", &brains);
        assert_eq!(people[0].agents.iter().map(|a| a.old.as_str()).collect::<Vec<_>>(), ["wren", "kite"], "one address, one person");
        let (again, _) = roster_of(&rows, &dir, &staged_folders(&dir).unwrap(), "2027-01-01", &brains);
        assert_eq!(snapshot(&people), snapshot(&again), "replay");
        let rows = vec![row("4", "owl", Some("cy@example.org"), BringOver::From("2027-01-02".into()))];
        assert_eq!(roster_of(&rows, &dir, &staged_folders(&dir).unwrap(), "2027-01-01", &brains).1[0].status, "waiting: bring over from 2027-01-02");
        let (later, _) = roster_of(&rows, &dir, &staged_folders(&dir).unwrap(), "2027-01-02", &brains);
        assert_ne!(snapshot(&later), snapshot(&people), "another list, another snapshot");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Goal: what the box made of each offered row is told to IT in plain
    /// words: offered, moving, moved, held, archived, withdrawn; and where
    /// the box did not follow the list (a move whose files are in the
    /// agent of someone the row no longer names), that it kept it, why,
    /// and the one command that offers it to the row's address, where the
    /// box would take it (`restartable`), or that none can. No email.
    #[test]
    fn the_box_answer_is_told_in_its_words() {
        let r = |state, kept| RosterRow { old: "wren".into(), state, reason: None, kept, restartable: kept };
        let mut statuses = vec![RowStatus { row: "1".into(), agent: "wren".into(), status: "offered".into() }, RowStatus { row: "2".into(), agent: "kite".into(), status: "waiting: no address yet".into() }];
        let taken = |rows| RosterTaken { bound: 0, withdrawn: 0, replay: false, rows };
        told(&mut statuses, &taken(vec![r(MoveState::Listed, false)]));
        assert!(statuses[0].status.starts_with("offered: no one has signed in to the box with this address yet"), "{}", statuses[0]);
        assert_eq!(statuses[1].status, "waiting: no address yet", "a row not offered is as it was");
        assert!(said(&r(MoveState::Importing, true)).contains("fragment operator restart-old wren"));
        let gone = said(&RosterRow { restartable: false, ..r(MoveState::Importing, true) });
        assert!(gone.starts_with("kept: it stays with the person who said Yes to it") && gone.contains("The box can't offer it to this row's address") && !gone.contains("restart-old"), "an archive's import, or a retirement begun: no command the box would refuse: {gone}");
        assert!(said(&r(MoveState::Moved, true)).starts_with("kept: it moved to the person who said Yes"));
        assert_eq!(said(&r(MoveState::Open, false)), "offered: its person has the offer.");
        assert!(said(&RosterRow { reason: Some(HeldReason::StageFailed), ..r(MoveState::Held, false) }).contains("stage_failed. Fix what it says, then fragment operator retry wren"));
        assert!(said(&r(MoveState::Withdrawn, false)).contains("fragment operator include wren"));
        assert!(said(&r(MoveState::Archived, false)).starts_with("archived at the cutoff"));
    }

    /// Goal: a report's seq only grows, across restarts: kept in its file.
    #[test]
    fn seq_only_grows() {
        let dir = std::env::temp_dir().join(format!("box-mover-seq-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("seq");
        std::fs::write(&path, (u64::MAX / 2).to_string()).unwrap();
        let mut clock = SeqClock::kept_in(path.clone());
        let (a, b) = (clock.next().unwrap(), clock.next().unwrap());
        assert_eq!((a, b), (u64::MAX / 2 + 1, u64::MAX / 2 + 2), "past the kept one");
        assert_eq!(SeqClock::kept_in(path.clone()).next().unwrap(), b + 1, "a restart goes on from it");
        std::fs::write(&path, "nonsense").unwrap();
        assert!(SeqClock::kept_in(path).next().is_err(), "a seq it can't read is no seq");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Goal: a seq the box mover can't keep (its file unreadable, its disk
    /// full) stops a command as a call the box didn't answer: tried again
    /// soon, never a panic, even reporting a command that failed.
    #[test]
    fn a_seq_it_cant_keep_is_tried_again() {
        let dir = std::env::temp_dir().join(format!("box-mover-seq-down-{}", std::process::id()));
        let config = MoverConfig { platform: "https://chat.example.net".into(), key_file: dir.join("mover.key"), locks: dir.join("locks"), list: dir.join("agents.csv"), staged: dir.join("staged") };
        let platform = Platform::new(&config.platform, Keys::generate()).unwrap();
        let mover = BoxMover::new(&platform, &config).unwrap();
        std::fs::write(config.locks.join("seq"), "nonsense").unwrap();
        let command = |kind| Command { id: format!("wren:1:{kind:?}"), old: "wren".into(), attempt: 1, kind, phase: None, stage: None, mark: None, secrets: vec![] };
        // a stage with no stage fails, and its failure's report needs a seq
        for kind in [CommandKind::StopAndStage, CommandKind::Retire, CommandKind::Restart] {
            let e = mover.work(&command(kind)).expect_err("no seq, no report");
            assert!(matches!(&e, CallError::Down { why, .. } if why.contains("its seq")), "{kind:?}: {e}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Goal: no command is taken under a list the box didn't take: a list
    /// that can't be read (or a push refused) leaves the mailbox unread,
    /// so a Yes given under an address IT changed is never staged before
    /// the box follows the change.
    #[test]
    fn no_command_without_its_list() {
        let dir = std::env::temp_dir().join(format!("box-mover-tick-{}", std::process::id()));
        let box_ = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let listener = box_.try_clone().unwrap();
        std::thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                drop(stream);
                let _ = tx.send(());
            }
        });
        let config = MoverConfig { platform: format!("http://{}", box_.local_addr().unwrap()), key_file: dir.join("mover.key"), locks: dir.join("locks"), list: dir.join("agents.csv"), staged: dir.join("staged") };
        let platform = Platform::new(&config.platform, Keys::generate()).unwrap();
        let mover = BoxMover::new(&platform, &config).unwrap();
        let (in_hand, mut said) = (Mutex::new(HashSet::new()), None);
        let done = |_: Result<Worked, CallError>| {};
        std::thread::scope(|scope| mover.tick(scope, &in_hand, &done, &mut said));
        assert!(rx.recv_timeout(Duration::from_millis(500)).is_err(), "the box was called with no list pushed");
        assert_eq!(said, None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Goal: the settings are read whole, each path full; the key is the
    /// owner's alone, made once. Invalid: a platform that is no https
    /// origin, a field it doesn't know, a key others may read.
    #[test]
    fn its_settings_and_key() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::env::temp_dir().join(format!("box-mover-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("box-mover.json");
        let write = |platform: &str, extra: &str| std::fs::write(&path, format!(r#"{{"platform":"{platform}","key_file":"{0}/mover.key","locks":"{0}/locks","list":"{0}/agents.csv","staged":"{0}/staged"{extra}}}"#, dir.display())).unwrap();
        write("https://chat.example.net/", "");
        let c = MoverConfig::read(&path).unwrap();
        assert_eq!(c.platform, "https://chat.example.net");
        write("http://chat.example.net", "");
        assert!(MoverConfig::read(&path).is_err(), "http only on this machine's own names");
        write("https://chat.example.net", r#","extra":1"#);
        assert!(MoverConfig::read(&path).is_err());
        assert!(key(&c.key_file, false).is_err_and(|e| e.to_string().contains("fragment-box mover key")));
        let made = key(&c.key_file, true).unwrap();
        assert_eq!(std::fs::metadata(&c.key_file).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(key(&c.key_file, true).unwrap().pubkey_hex(), made.pubkey_hex(), "made once");
        std::fs::set_permissions(&c.key_file, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(key(&c.key_file, false).is_err(), "others may read it");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
