//! `fragment session import`: an agent's past conversations into the
//! person's session archive (templates/sessions/README.md), a fragment of
//! theirs of kind `sessions`, made at their first import. Its format, its
//! limits and its merge are `fragment_core::session`'s; the stores it
//! reads are this module's (`chats`: the old Finite's export; `hermes`:
//! Hermes' own `state.db`). It writes as
//! the archive's owner or as their agent acting for them (`FRAGMENT_FOR`),
//! which is an editor of what its owner owns: one commit a batch of
//! conversations, then one for the indexes, each on the head it read (a
//! commit that lost that race is made again on the new one).
//!
//! **Bounded as it reads.** Each conversation is filed as it is read, and
//! its file spooled to a folder of the import's own (`Spool`), so an import
//! holds entries in memory, never every conversation's bytes; one that
//! passes an archive's limits stops there, refused, before an archive is
//! made or anything written.

mod chats;
mod files;
mod hermes;
mod rollup;
mod search;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine as _;
use clap::Subcommand;
use fragment_core::blob;
use fragment_core::session::{self, Entry, Index, Kind, Session};
use fragment_proto::{
    limits, CreateFragment, Created, ErrorBody, FragmentKind, FragmentList, Reason, RepoPath, Role, SessionCommitAnswer, SessionCommitFile, SessionCommitRequest,
};
use serde::Serialize;

use crate::api::{Client, Code, CodedError};
use crate::blobs::Blobs;
use crate::codestorage::{Author, Change, CodeStorage, CsError, Wants, MAIN};

#[derive(Subcommand)]
pub enum SessionCmd {
    /// Bring an agent's past conversations into your Session Archive, a
    /// private fragment of yours (made the first time): from the old
    /// Finite's export (its chats/ folder, or the folder holding it), or
    /// Hermes' own state.db (or a Hermes home holding one), or an agent's
    /// home with --layout (a zip, or a move's stage, `stage:<the stage>`,
    /// read in place). Each conversation is kept by its own id, so
    /// importing again adds nothing twice and only a newer copy of one
    /// replaces it
    Import {
        path: PathBuf,
        /// Only conversations of these kinds: chat, cron (a scheduled
        /// job's runs), subagent (side tasks), files (a home's chat files
        /// no conversation names). All of them unless named
        #[arg(long = "kind", value_name = "KIND")]
        kinds: Vec<String>,
        /// Where the agent's home keeps its Hermes home, when PATH is a
        /// whole home or a zip of one (`fragment home`): `hermes` (the
        /// home is its Hermes home, the default for a zip), or a layout file
        #[arg(long)]
        layout: Option<String>,
    },
    /// Roll quiet Fragment chats into your personal Session Archive shards
    /// (creating a new shard near 25,000 search chunks) and index them for
    /// unified hybrid search (FIN-1116)
    Rollup {
        /// Roll up chats whose last activity is at least this many days old
        #[arg(long, default_value_t = fragment_core::chat_rollup::IDLE_DAYS_DEFAULT)]
        idle_days: u64,
        /// Roll up only these chat fragment names (ignores --idle-days)
        #[arg(long = "chat", value_name = "CHAT")]
        chats: Vec<String>,
        /// Start a fresh Archive shard once existing shards reach this many
        /// indexed chunks (default: 25,000)
        #[arg(long, default_value_t = fragment_core::chat_rollup::CHUNKS_SPLIT_DEFAULT)]
        split_at: u64,
        /// Show which chats and Archive shard would be used without writing
        #[arg(long)]
        dry_run: bool,
    },
}

/// Output of `fragment session <import|rollup>`.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum Outcome {
    Imported(Imported),
    RolledUp(rollup::RolledUp),
}

/// Conversations one commit carries, and the bytes of theirs it carries in
/// git (a file of 1 MiB or more goes as a blob, its pointer in the commit).
const BATCH_FILES: usize = 256;
const BATCH_BYTES: usize = 16 * 1024 * 1024;
/// Tries of one commit that lost its head to another writer, or whose
/// answer was lost.
const COMMIT_TRIES: u32 = 5;
/// Conversations' files read at once when no index entry describes them.
const READERS: usize = 8;
/// An id said in a refusal, at most (it is refused for being odd: escaped).
const SAID_ID_MAX_CHARS: usize = 80;

/// What an import did.
#[derive(Debug, Serialize)]
pub struct Imported {
    /// The archive, in full, and whether this import made it.
    pub archive: String,
    pub made: bool,
    pub added: usize,
    pub updated: usize,
    /// Held as they were: the same, or a copy as new held already.
    pub unchanged: usize,
    /// Conversations not imported, each with why (the rest were).
    pub refused: Vec<RefusedOne>,
    /// What could not be read at all, each in a sentence.
    pub problems: Vec<String>,
    /// What the archive holds now, by kind (the known kinds always; any
    /// other a newer CLI filed, by its name).
    pub holds: BTreeMap<String, usize>,
    /// What it did to the archive's search (search.rs).
    pub search: search::Searched,
    /// Conversations it read that the archive didn't hold, or held as last
    /// said earlier (its folders of files aside): what was said since the
    /// archive's copies. None means the source said nothing new since.
    pub said_since: usize,
    /// Conversations it read whose copy the archive keeps instead (newer,
    /// or as new and better, with other bytes): this import's copy, and the
    /// files only it held, set aside.
    pub set_aside: usize,
    /// Where the files of the home's chats went (files.rs), read from a
    /// home: each of the chat client's files kept beside the chat that
    /// names it or in the folder, or said and left; counted, so the import
    /// is checked against the old disk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<files::Counted>,
}

#[derive(Debug, Serialize)]
pub struct RefusedOne {
    /// Its id, escaped and cut (`said_id`).
    pub id: String,
    pub why: String,
}

/// An id as a refusal says it: control characters escaped, at most
/// `SAID_ID_MAX_CHARS`, so an id refused for being odd prints as text.
pub(crate) fn said_id(id: &str) -> String {
    let mut out: String = id.chars().take(SAID_ID_MAX_CHARS).collect::<String>().escape_debug().to_string();
    if id.chars().count() > SAID_ID_MAX_CHARS {
        out.push('…');
    }
    out
}

fn usage(msg: String) -> anyhow::Error {
    anyhow::Error::new(CodedError { code: Code::InvalidUsage, msg })
}

fn too_much(e: session::TooMuch) -> anyhow::Error {
    anyhow::Error::new(CodedError { code: Code::TooLarge, msg: e.to_string() })
}

/// The conversations an import read, filed: each one's file spooled to a
/// folder of the import's own, its entry kept, within an archive's limits
/// as they are read (`add`). The folder goes with it.
pub struct Spool {
    dir: PathBuf,
    entries: BTreeMap<String, Entry>,
    bytes: u64,
    kinds: BTreeSet<Kind>,
    refused: Vec<RefusedOne>,
    /// The files messages held, by their archive path (`media_path`), each
    /// once, spooled beside the conversations, and their bytes (`add_media`).
    media: BTreeMap<String, PathBuf>,
    media_bytes: u64,
    /// The files each conversation kept names, by key: what goes up with
    /// it, when it is written.
    attached: BTreeMap<String, BTreeSet<String>>,
}

/// The bytes of files an import spools, at most: the files of
/// conversations it keeps count toward the archive (`session::within`);
/// this bounds the rest it reads on the way (a refused conversation's, a
/// copy set aside for a newer one's).
const SPOOL_MEDIA_MAX_BYTES: u64 = 2 * session::ARCHIVE_MAX_BYTES;

impl Spool {
    fn new(kinds: BTreeSet<Kind>) -> Result<Spool> {
        clear_stale_spools(&std::env::temp_dir());
        let dir = std::env::temp_dir().join(format!("{SPOOL_PREFIX}{}-{:016x}", std::process::id(), rand::random::<u64>()));
        std::fs::create_dir_all(&dir).with_context(|| format!("making {}", dir.display()))?;
        std::fs::create_dir_all(dir.join("media")).with_context(|| format!("making {}", dir.display()))?;
        Ok(Spool { dir, entries: BTreeMap::new(), bytes: 0, kinds, refused: Vec::new(), media: BTreeMap::new(), media_bytes: 0, attached: BTreeMap::new() })
    }

    /// Whether an import keeps conversations of `kind` (`--kind`).
    pub fn wants(&self, kind: &Kind) -> bool {
        self.kinds.is_empty() || self.kinds.contains(kind)
    }

    /// A file a message held, its bytes checked against `a` (its hash and
    /// size): spooled once; `false` when they are not what it names (the
    /// message keeps it as a name alone). It counts toward the archive with
    /// the conversation that keeps it (`add`), and goes up only with one
    /// written (`write`).
    pub fn add_media(&mut self, a: &session::Attachment, bytes: &[u8]) -> Result<bool> {
        if bytes.len() as u64 != a.size || blob::sha256_hex(bytes) != a.sha256 {
            return Ok(false);
        }
        let path = session::media_path(&a.sha256, &a.name);
        if self.media.contains_key(&path) {
            return Ok(true);
        }
        if self.media_bytes + a.size > SPOOL_MEDIA_MAX_BYTES {
            bail!(CodedError { code: Code::TooLarge, msg: format!("the files its messages hold pass {} GiB", SPOOL_MEDIA_MAX_BYTES >> 30) });
        }
        let at = self.dir.join("media").join(&a.sha256);
        std::fs::write(&at, bytes).with_context(|| format!("spooling {path}"))?;
        self.media_bytes += a.size;
        self.media.insert(path, at);
        Ok(true)
    }

    fn path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.json"))
    }

    /// One conversation read: filed and spooled (if of the kinds asked; one
    /// the format refuses is said, and the rest go on), the newer of two
    /// copies of one kept. An import past an archive's limits stops here.
    /// Whether it was filed (not a kind asked for, refused, or an older
    /// copy: not).
    pub fn add(&mut self, s: Session) -> Result<bool> {
        if !self.wants(&s.kind) {
            return Ok(false);
        }
        let id = s.id.clone();
        let s = s.normalized();
        let files: BTreeSet<String> = s.messages.iter().flat_map(|m| &m.attachments).map(|a| a.path.clone()).collect();
        let (entry, bytes) = match s.filed() {
            Ok(filed) => filed,
            Err(why) => {
                self.refused.push(RefusedOne { id: said_id(&id), why: why.to_string() });
                return Ok(false);
            }
        };
        // a conversation counts its files' bytes too (`Entry::media`)
        let replaced = match self.entries.get(&entry.key) {
            Some(held) if !entry.newer(held) => return Ok(false),
            Some(held) => held.bytes + held.media,
            None => 0,
        };
        let count = self.entries.len() + usize::from(!self.entries.contains_key(&entry.key));
        session::within(count, self.bytes - replaced + entry.bytes + entry.media).map_err(too_much)?;
        std::fs::write(self.path(&entry.key), &bytes).with_context(|| format!("spooling {}", entry.key))?;
        self.bytes = self.bytes - replaced + entry.bytes + entry.media;
        self.attached.insert(entry.key.clone(), files);
        self.entries.insert(entry.key.clone(), entry);
        Ok(true)
    }
}

impl Drop for Spool {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const SPOOL_PREFIX: &str = "fragment-session-import-";
/// How long a spool is left before another import clears it: one an
/// import stopped short of dropping (killed, or interrupted). No import
/// runs this long.
const SPOOL_STALE: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// Clears the spools under `tmp` imports left past `SPOOL_STALE`, as well
/// as it can: a spool it cannot clear is left for the next.
fn clear_stale_spools(tmp: &Path) {
    let Ok(dir) = std::fs::read_dir(tmp) else { return };
    for e in dir.flatten() {
        let stale = e.file_name().to_str().is_some_and(|n| n.starts_with(SPOOL_PREFIX))
            && e.metadata().is_ok_and(|m| m.is_dir() && m.modified().is_ok_and(|t| t.elapsed().is_ok_and(|age| age > SPOOL_STALE)));
        if stale {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// `fragment session import` and `fragment session rollup`.
pub fn run(c: &Client, sub: SessionCmd) -> Result<Outcome> {
    match sub {
        SessionCmd::Import { path, kinds, layout } => Ok(Outcome::Imported(run_import(c, path, kinds, layout)?)),
        SessionCmd::Rollup { idle_days, chats, split_at, dry_run } => Ok(Outcome::RolledUp(rollup::run(c, idle_days, chats, split_at, dry_run)?)),
    }
}

fn run_import(c: &Client, path: PathBuf, kinds: Vec<String>, layout: Option<String>) -> Result<Imported> {
    let kinds: BTreeSet<Kind> = kinds.iter().map(|k| Kind::known(k).ok_or_else(|| usage(format!("--kind is chat, cron, subagent or files, not {k:?}")))).collect::<Result<_>>()?;
    if let Some(mode) = c.agent() {
        if mode.acting_for.is_none() {
            return Err(usage(format!("a session archive is a person's: {} imports into its owner's, acting for them (FRAGMENT_FOR)", mode.agent)));
        }
    }
    if crate::home::source::stage_of(&path).is_none() && !path.exists() {
        bail!(usage(format!("{} is no file or folder", path.display())));
    }
    let list: FragmentList = c.call_as(c.get("/api/fragments")?)?;
    let upload_max = upload_max(&list, c.agent().is_some());
    // on a platform computer (as its agent), its own Hermes home's
    // databases are its chats here already; a person's own Hermes is theirs
    let own = c.agent().and(std::env::var_os("HERMES_HOME")).filter(|h| !h.is_empty()).map(PathBuf::from);
    // a home's chat files never cost a person their chats: an import that
    // passes the archive's limits with them is made again keeping none
    // (each then said, not kept), as an import before them was
    let import = |kept_max: u64| -> Result<Done> {
        // the list as it is now: an archive the first try made is found
        let list: FragmentList = c.call_as(c.get("/api/fragments")?)?;
        let mut spool = Spool::new(kinds.clone())?;
        let (problems, files) = read(source(Some(c), &path, layout.as_deref())?, &mut spool, upload_max, own.as_deref(), kept_max)?;
        let (archive, made) = archive(c, &list)?;
        let written = write(c, &archive, &spool)?;
        Ok(Done { spool, problems, files, archive, made, written })
    };
    let Done { mut spool, problems, files, archive, made, written } = match import(files::KEPT_MAX_BYTES) {
        Err(e) if too_large(&e) => {
            eprintln!("warning: with its chats' files the archive would pass its limits ({e:#}): imported again, keeping none of them");
            import(0)?
        }
        done => done?,
    };
    let mut holds: BTreeMap<String, usize> = Kind::KNOWN.iter().map(|k| (k.as_str().to_string(), 0)).collect();
    for e in written.entries.values() {
        *holds.entry(e.kind.as_str().to_string()).or_default() += 1;
    }
    let search = search::sync(c, &archive, &spool);
    let refused = std::mem::take(&mut spool.refused);
    Ok(Imported { archive, made, added: written.added, updated: written.updated, unchanged: written.unchanged, refused, problems, holds, search, said_since: written.said_since, set_aside: written.set_aside, files })
}

/// An import read and written: what `run` says of it.
struct Done {
    spool: Spool,
    problems: Vec<String>,
    files: Option<files::Counted>,
    archive: String,
    made: bool,
    written: Written,
}

/// Whether an import stopped at a limit (`Code::TooLarge`).
fn too_large(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.downcast_ref::<CodedError>().is_some_and(|c| c.code == Code::TooLarge))
}

/// What `source` names, read into `spool`; what could not be read at all,
/// each in a sentence; and, from a home, where its chats' files went,
/// keeping at most `kept_max` bytes of them. `own`: this platform
/// computer's Hermes home, whose databases are refused.
fn read(source: Source, spool: &mut Spool, upload_max: u64, own: Option<&Path>, kept_max: u64) -> Result<(Vec<String>, Option<files::Counted>)> {
    Ok(match source {
        Source::Export(root) => (chats::read(&root, spool, upload_max)?, None),
        Source::Hermes(db) => {
            // a conversation it cannot read whole is refused, in the spool
            hermes::read(&db, spool, own, None)?;
            (Vec::new(), None)
        }
        Source::Home(home, db) => {
            // a zip's database is copied out with what SQLite reads beside
            // it, into the import's own folder, and goes with it
            let scratch = crate::home::source::Scratch::in_dir(&spool.dir)?;
            let local = home.local(&db, &scratch)?;
            for beside in ["-wal", "-shm"] {
                if home.get(&format!("{db}{beside}")).is_some() {
                    home.local(&format!("{db}{beside}"), &scratch)?;
                }
            }
            if let Some(home) = own {
                hermes::refuse_shared(&local, home)?;
            }
            let mut files = files::HomeFiles::new(&home, &db, upload_max, kept_max);
            hermes::read(&local, spool, own, Some(&mut files))?;
            (Vec::new(), Some(files.counted))
        }
    })
}

/// One file's bytes this import may send, at most: what the platform's
/// list says this signer's messages carry (`limits`: a person's, the
/// deployment's bound; an agent's, acting for its owner, a blob's). An
/// older platform names none: a person's then passed its zone (the
/// default), an agent's, from its computer, a blob's.
pub(crate) fn upload_max(list: &FragmentList, agent: bool) -> u64 {
    match list.limits {
        Some(l) => l.upload_max_bytes,
        None if agent => fragment_proto::limits::BLOB_MAX_BYTES,
        None => fragment_proto::limits::UPLOAD_MAX_BYTES_DEFAULT,
    }
}

/// One part's bytes for `fragment home files --store`, the same for every
/// caller (agent and person alike) so a run resumed by someone else writes
/// the exact same part paths (FIN-758): the platform's `store_part_bytes`
/// (the deployment's person upload limit, capped at
/// `UPLOAD_MAX_BYTES_DEFAULT`).
///
/// Refuses before anything is written when the platform omits
/// `store_part_bytes` (an older cell where a below-default person limit is
/// invisible to an agent), reports `0`, or reports a size past this caller's
/// own `upload_max`.
pub(crate) fn store_part_bytes(list: &FragmentList, agent: bool) -> Result<u64> {
    let caller_max = upload_max(list, agent);
    let Some(shared) = list.limits.and_then(|l| l.store_part_bytes).filter(|&n| n > 0) else {
        bail!(crate::api::CodedError {
            code: crate::api::Code::Unavailable,
            msg: "this platform does not report a shared storePartBytes limit in GET /api/fragments; nothing was written. Upgrade the platform before running `fragment home files --store` so resuming as another caller cannot leave orphan parts".into(),
        });
    };
    if shared > caller_max {
        bail!(crate::api::CodedError {
            code: crate::api::Code::Unavailable,
            msg: format!(
                "this platform reports storePartBytes ({shared}) larger than your upload limit ({caller_max}); nothing was written. Check the deployment's upload limits before running `fragment home files --store`"
            ),
        });
    }
    Ok(shared)
}

/// Where a path a person names reads from.
enum Source {
    Export(PathBuf),
    Hermes(PathBuf),
    /// An agent's home (`fragment home`: a zip of one, or a folder read
    /// through a layout), and its Hermes database's path in it.
    Home(Box<crate::home::source::Source>, String),
}

/// An agent's home (a zip, a move's stage, or any path named with a
/// layout), read as its layout says; else the old Finite's export (its
/// `chats/`, or the folder holding it), else Hermes' database (a file, or
/// a Hermes home holding `state.db`).
fn source(c: Option<&Client>, path: &std::path::Path, layout: Option<&str>) -> Result<Source> {
    let stage = crate::home::source::stage_of(path).is_some();
    if layout.is_some() || stage || crate::home::source::is_zip(path) {
        let layout = crate::home::Layout::named(layout.unwrap_or("hermes"))?;
        // one rule for every source: what may hold a secret is skipped unread
        let home = crate::home::open_from(c, path, &layout)?;
        let db = layout.in_home("state.db");
        if home.get(&db).is_none() {
            bail!(usage(format!("{} holds no {db}: name the home's layout (--layout), or its Hermes home", path.display())));
        }
        return Ok(Source::Home(Box::new(home), db));
    }
    if let Some(root) = chats::root_of(path) {
        return Ok(Source::Export(root));
    }
    if path.is_file() {
        return Ok(Source::Hermes(path.to_path_buf()));
    }
    if path.join("state.db").is_file() {
        return Ok(Source::Hermes(path.join("state.db")));
    }
    Err(usage(format!("{} holds no export's chats/ (its index.json) and no state.db: name the old Finite's export, Hermes' state.db, or a Hermes home", path.display())))
}

/// The person's archive: theirs already (the first by name, should two
/// imports at once have made one each), or made now. Asked only once what
/// was read is within an archive's limits (`Spool::add`), so a refused
/// import makes none.
fn archive(c: &Client, list: &FragmentList) -> Result<(String, bool)> {
    let theirs = list.fragments.iter().filter(|f| f.kind == FragmentKind::Sessions && (f.role == Role::Owner || f.owned)).map(|f| f.name.clone()).min();
    if let Some(name) = theirs {
        return Ok((name, false));
    }
    let body = CreateFragment {
        name: String::new(),
        label: Some(session::LABEL.to_string()),
        visibility: None,
        template: Some(session::TEMPLATE.to_string()),
        title: Some(session::TITLE.to_string()),
        agent: None,
    };
    let made: Created = c.call_as(c.post_json("/api/fragments", &body)?)?;
    Ok((made.name, true))
}

/// The archive at one head of main: the entries of its indexes that
/// describe its files as they are, and each file `sessions/` holds, by key.
struct Held {
    head: Option<String>,
    /// Each entry whose file was last changed in the commit it names.
    indexed: BTreeMap<String, Entry>,
    /// The commit each file of `sessions/` was last changed in, by key.
    stored: BTreeMap<String, String>,
    /// The files `media/` holds, by path, and each index file's bytes, by
    /// kind (a kind this CLI does not know too: a newer one's, FIN-296).
    media: BTreeSet<String>,
    indexes: BTreeMap<Kind, Vec<u8>>,
}

impl Held {
    fn keys(&self) -> BTreeSet<String> {
        self.stored.keys().cloned().collect()
    }
}

fn held(storage: &CodeStorage, blobs: &Blobs) -> Result<Held> {
    let head = storage.branch_head(MAIN)?;
    let Some(rev) = head.clone() else { return Ok(Held { head, indexed: BTreeMap::new(), stored: BTreeMap::new(), media: BTreeSet::new(), indexes: BTreeMap::new() }) };
    let listed = storage.list_files(&rev)?.entries;
    let stored: BTreeMap<String, String> = listed.iter().filter_map(|e| Some((session::key_of_path(e.path.as_str())?.to_string(), e.last_commit_sha.clone()))).collect();
    let media = listed.iter().filter(|e| e.path.as_str().starts_with("media/")).map(|e| e.path.to_string()).collect();
    let (mut indexed, mut indexes) = (BTreeMap::new(), BTreeMap::new());
    for (path, kind) in listed.iter().filter_map(|e| Some((e.path.as_str(), session::kind_of_index_path(e.path.as_str())?))) {
        let bytes = blobs.resolve(storage.read_file(path, &rev)?)?;
        // an entry is trusted only while it names its file's last commit;
        // an index that is not one (an agent edited it) is trusted for none
        let entries = serde_json::from_slice::<Index>(&bytes).map(|i| i.sessions).unwrap_or_default();
        indexed.extend(entries.into_iter().filter(|e| e.kind == kind && e.describes(stored.get(&e.key))).map(|e| (e.key.clone(), e)));
        indexes.insert(kind, bytes);
    }
    Ok(Held { head, indexed, stored, media, indexes })
}

/// The entry of each conversation whose file in `sessions/` no index entry
/// describes (none does, or one names another commit: an import cut off
/// before its indexes, another writer, a race), read from its file,
/// `READERS` at once, naming the commit it was read at.
fn found(c: &Client, name: &str, storage: &CodeStorage, h: &Held) -> Result<Vec<Entry>> {
    let rev = h.head.as_deref().unwrap_or(MAIN);
    let unread: Vec<(&String, &String)> = h.stored.iter().filter(|(k, _)| !h.indexed.contains_key(*k)).collect();
    let read = |keys: &[(&String, &String)]| -> Result<Vec<Entry>> {
        let blobs = Blobs::new(c, name);
        let mut entries = Vec::new();
        for (key, commit) in keys {
            let path = session::session_path(key);
            let bytes = blobs.resolve(storage.read_file(&path, rev)?)?;
            match serde_json::from_slice::<Session>(&bytes).map_err(|e| e.to_string()).and_then(|s| s.normalized().filed().map_err(|e| e.to_string())) {
                // described as stored, which another CLI's may have written
                // otherwise, so that it is found described next time
                Ok((e, _)) if e.key == **key => entries.push(Entry { sha256: blob::sha256_hex(&bytes), bytes: bytes.len() as u64, commit: Some((*commit).clone()), ..e }),
                Ok((e, _)) => eprintln!("warning: {path} holds conversation {}, filed under another key: left out of the indexes", said_id(&e.key)),
                Err(e) => eprintln!("warning: {path} is no conversation ({e}): left out of the indexes"),
            }
        }
        Ok(entries)
    };
    let per = unread.len().div_ceil(READERS).max(1);
    let parts: Vec<Result<Vec<Entry>>> = std::thread::scope(|scope| {
        let readers: Vec<_> = unread.chunks(per).map(|keys| scope.spawn(move || read(keys))).collect();
        readers.into_iter().map(|r| r.join().unwrap_or_else(|_| Err(anyhow!("a reader of the archive's files panicked")))).collect()
    });
    let mut out = Vec::new();
    for part in parts {
        out.extend(part?);
    }
    Ok(out)
}

/// An import written: its counts, and every entry the archive holds after.
struct Written {
    added: usize,
    updated: usize,
    unchanged: usize,
    said_since: usize,
    set_aside: usize,
    entries: BTreeMap<String, Entry>,
}

fn write(c: &Client, name: &str, spool: &Spool) -> Result<Written> {
    let storage = CodeStorage::connect(c, name, Wants::Write)?;
    let blobs = Blobs::new(c, name);
    let author = Author::writer(&c.writer_id());
    let h = held(&storage, &blobs)?;
    let incoming: Vec<(Entry, PathBuf)> = spool.entries.values().map(|e| (e.clone(), spool.path(&e.key))).collect();
    let unindexed = found(c, name, &storage, &h)?;
    // against the archive's copies, as the merge reads them: what was said
    // since them, and what of this import's it keeps its own copy of instead
    let (mut said_since, mut set_aside) = (0, 0);
    let stored = h.keys();
    let prior: BTreeMap<&String, &Entry> = h.indexed.iter().filter(|(k, _)| stored.contains(*k)).chain(unindexed.iter().filter(|e| stored.contains(&e.key)).map(|e| (&e.key, e))).collect();
    for (e, _) in &incoming {
        match prior.get(&e.key) {
            None if e.kind != Kind::Files => said_since += 1,
            Some(held) if e.kind != Kind::Files && e.said_later(held) => said_since += 1,
            Some(held) if held.sha256 != e.sha256 && !e.newer(held) => set_aside += 1,
            _ => {}
        }
    }
    let prior_keys: BTreeSet<String> = prior.keys().map(|k| (*k).clone()).collect();
    let mut merge = session::merge(&h.indexed, &stored, unindexed, incoming).map_err(too_much)?;
    let (mut added, mut updated, mut unchanged) = (merge.added, merge.updated, merge.unchanged);
    let mut head = h.head.clone();

    // the files the conversations hold that the archive lacks, then the
    // conversations, a batch a commit: a file is there before what names it
    // (of the conversations written alone: a copy set aside, or refused,
    // sends none)
    let named: BTreeSet<&String> = merge.writes.keys().filter_map(|k| spool.attached.get(k)).flatten().collect();
    let files: Vec<(String, &PathBuf)> = named.into_iter().filter(|p| !h.media.contains(*p)).filter_map(|p| spool.media.get(p).map(|at| (p.clone(), at))).collect();
    // every file an archive holds counts toward its person's export: one
    // that would pass it is refused whole, before anything is written
    let holding = merge.entries.len() + h.media.len() + files.len() + Kind::KNOWN.len() + 1;
    if holding > session::FILES_MAX {
        bail!(CodedError { code: Code::TooLarge, msg: format!("the archive would hold {holding} files, past the {} a person's export takes", session::FILES_MAX) });
    }
    let conversations = merge.writes.iter().map(|(key, at)| (session::session_path(key), at));
    let total = files.len() + merge.writes.len();
    let writer = ArchiveWriter { c, name, storage: &storage, blobs: &blobs, author: &author };
    let (mut batch, mut batch_bytes, mut sent) = (Vec::new(), 0, 0);
    let mut landed: Vec<(Vec<String>, Option<String>)> = Vec::new();
    // If an earlier batch hits CAS rejection and rebases onto a newer remote
    // head, keep those remote entries so later batches re-check against them
    // before committing and never overwrite a newer concurrent snapshot (A20).
    let mut rebased_remote: Option<BTreeMap<String, Entry>> = None;
    let mut record_rebase_skip = |key: &str, rem_sha: &str| {
        if prior_keys.contains(key) {
            updated = updated.saturating_sub(1);
        } else {
            added = added.saturating_sub(1);
        }
        // Match `session::merge` accounting: every skipped key counts toward
        // `unchanged`, and a different (newer) remote copy also counts toward `set_aside`.
        unchanged += 1;
        if !spool.entries.get(key).is_some_and(|inc| inc.sha256 == rem_sha) {
            set_aside += 1;
        }
    };
    for (i, (repo_path, path)) in files.into_iter().chain(conversations).enumerate() {
        let mut include = true;
        if let (Some(rem_map), Some(key)) = (&rebased_remote, session::key_of_path(&repo_path)) {
            if let Some(rem) = rem_map.get(key) {
                let keep = merge.entries.get(key).is_some_and(|inc| inc.sha256 != rem.sha256 && inc.newer(rem));
                if !keep {
                    record_rebase_skip(key, &rem.sha256);
                    merge.entries.insert(key.to_string(), rem.clone());
                    include = false;
                }
            }
        }
        if include {
            let stored = blobs.store(std::fs::read(path).with_context(|| format!("reading back {}", path.display()))?)?;
            batch_bytes += stored.len();
            batch.push(Change::Upsert { path: RepoPath::parse(&repo_path).map_err(|e| anyhow!("{e}"))?, bytes: stored });
        }
        if !batch.is_empty() && (batch.len() >= BATCH_FILES || batch_bytes >= BATCH_BYTES || i + 1 == total) {
            sent += batch.len();
            let done = commit(&writer, head, &format!("session import: {sent} of {total} files"), batch, &mut merge.entries)?;
            head = done.head;
            for (skipped_key, rem_sha) in done.skipped {
                record_rebase_skip(&skipped_key, &rem_sha);
            }
            if let Some(rem) = done.remote {
                rebased_remote = Some(rem);
            }
            if !done.keys.is_empty() {
                landed.push((done.keys, done.tip));
            }
            (batch, batch_bytes) = (Vec::new(), 0);
        }
    }
    // each conversation written names the commit it landed in (none when
    // its commit's answer was lost: the next import reads it again)
    for (keys, tip) in landed {
        for key in keys {
            merge.entries.get_mut(&key).expect("a write is an entry").commit = tip.clone();
        }
    }
    // the indexes whose bytes change, made from main as it is once this
    // import has written (another writer may have come between its
    // commits) and again whenever their commit is beaten: each entry kept
    // while it names its file's last commit, the rest read, so they never
    // describe a file another copy
    let (mut entries, mut indexes, mut base) = (merge.entries, h.indexes, h.head.clone());
    let mut wrote = total > 0;
    let mut now = wrote;
    for attempt in 1..=COMMIT_TRIES {
        if now {
            let mut main = held(&storage, &blobs)?;
            main.indexed.extend(entries.into_iter().filter(|(k, e)| e.describes(main.stored.get(k))));
            let read = found(c, name, &storage, &main)?;
            main.indexed.extend(read.into_iter().map(|e| (e.key.clone(), e)));
            (entries, indexes, base) = (main.indexed, main.indexes, main.head);
        }
        let kinds: BTreeSet<Kind> = entries.values().map(|e| e.kind.clone()).chain(indexes.keys().cloned()).collect();
        let mut changes = Vec::new();
        for kind in kinds {
            let file = Index::of(kind.clone(), &entries).file();
            if indexes.get(&kind) != Some(&file) {
                changes.push(Change::Upsert { path: RepoPath::parse(&session::index_path(&kind)).map_err(|e| anyhow!("{e}"))?, bytes: blobs.store(file)? });
            }
        }
        if changes.is_empty() {
            break;
        }
        match storage.commit(base.as_deref(), "session import: the indexes", &author, &changes) {
            Ok(_) | Err(CsError::Precondition(_)) => {
                wrote = true;
                break;
            }
            Err(CsError::CasRejected { .. } | CsError::OutcomeUnknown(_)) if attempt < COMMIT_TRIES => now = true,
            Err(e) => return Err(anyhow::Error::new(e).context("writing the archive's indexes")),
        }
    }
    if wrote {
        crate::sync::refresh_pins(c, name, crate::codestorage::MAIN);
    }
    Ok(Written { added, updated, unchanged, said_since, set_aside, entries })
}

struct ArchiveWriter<'a> {
    c: &'a Client,
    name: &'a str,
    storage: &'a CodeStorage,
    blobs: &'a Blobs<'a>,
    author: &'a Author,
}

struct Committed {
    head: Option<String>,
    tip: Option<String>,
    keys: Vec<String>,
    remote: Option<BTreeMap<String, Entry>>,
    skipped: Vec<(String, String)>,
}

/// One commit of `changes` on `head`: on another head when another writer
/// moved main meanwhile, re-checking each conversation against the new head so
/// a slower writer never overwrites a newer snapshot, and once more when its
/// answer was lost. Returns main's new head, the commit made when known to be
/// this one's, the conversation keys actually written, any rebased remote
/// entries so later batches re-check against them too, and keys skipped on
/// rebase so callers keep exact `added`/`updated`/`unchanged`/`set_aside` counts.
fn commit(
    w: &ArchiveWriter<'_>,
    mut head: Option<String>,
    message: &str,
    mut changes: Vec<Change>,
    entries: &mut BTreeMap<String, Entry>,
) -> Result<Committed> {
    let mut last_remote: Option<BTreeMap<String, Entry>> = None;
    let mut skipped: Vec<(String, String)> = Vec::new();
    for attempt in 1..=COMMIT_TRIES {
        let written_keys: Vec<String> = changes
            .iter()
            .filter_map(|ch| match ch {
                Change::Upsert { path, .. } => session::key_of_path(path.as_str()).map(str::to_string),
                _ => None,
            })
            .collect();
        match w.storage.commit(head.as_deref(), message, w.author, &changes) {
            Ok(tip) => return Ok(Committed { head: Some(tip.clone()), tip: Some(tip), keys: written_keys, remote: last_remote, skipped }),
            // main holds them already (a try whose answer was lost landed):
            // reload head and remote entries together from the same revision so
            // subsequent batches never compare against a stale snapshot (A20).
            Err(CsError::Precondition(_)) => {
                let remote = held(w.storage, w.blobs)?;
                let mut remote_entries = remote.indexed.clone();
                for e in found(w.c, w.name, w.storage, &remote)? {
                    remote_entries.insert(e.key.clone(), e);
                }
                return Ok(Committed { head: remote.head, tip: None, keys: written_keys, remote: Some(remote_entries), skipped });
            }
            Err(err @ (CsError::CasRejected { .. } | CsError::OutcomeUnknown(_))) if attempt < COMMIT_TRIES => {
                let outcome_unknown = matches!(err, CsError::OutcomeUnknown(_));
                // Re-read the remote head and drop any conversation upsert
                // whose remote copy is already equal or newer so an older
                // concurrent writer never clobbers a newer snapshot.
                let remote = held(w.storage, w.blobs)?;
                let mut remote_entries = remote.indexed.clone();
                for e in found(w.c, w.name, w.storage, &remote)? {
                    remote_entries.insert(e.key.clone(), e);
                }
                changes.retain(|ch| {
                    let Change::Upsert { path, .. } = ch else { return true };
                    let Some(key) = session::key_of_path(path.as_str()) else { return true };
                    let Some(rem) = remote_entries.get(key) else { return true };
                    let inc = entries.get(key);
                    let same_sha = inc.is_some_and(|i| i.sha256 == rem.sha256);
                    let keep = inc.is_some_and(|i| i.sha256 != rem.sha256 && i.newer(rem));
                    if !keep {
                        // On `OutcomeUnknown` with matching sha256, our own
                        // commit landed before the answer was lost — keep its
                        // added/updated count intact instead of counting it skipped.
                        if !(outcome_unknown && same_sha) {
                            skipped.push((key.to_string(), rem.sha256.clone()));
                        }
                        entries.insert(key.to_string(), rem.clone());
                    }
                    keep
                });
                head = remote.head;
                last_remote = Some(remote_entries);
                if changes.is_empty() {
                    return Ok(Committed { head, tip: None, keys: Vec::new(), remote: last_remote, skipped });
                }
            }
            Err(e) => return Err(anyhow::Error::new(e).context("writing the archive's conversations")),
        }
    }
    unreachable!("the last try returns")
}

/// Batching options and optional per-batch hook for [`write_private`].
struct PrivateWriteOptions<'a> {
    pub max_batch_files: usize,
    pub max_batch_bytes: usize,
    pub before_batch: Option<&'a mut dyn FnMut(usize)>,
}

impl Default for PrivateWriteOptions<'static> {
    fn default() -> Self {
        Self {
            max_batch_files: limits::SESSION_COMMIT_FILES_MAX,
            max_batch_bytes: 1024 * 1024,
            before_batch: None,
        }
    }
}

/// Keys and counts already durably committed on earlier batches before a later
/// batch was rejected (`NotPrivate` or `PlacementStale`).
struct PartialCommit {
    pub committed_keys: Vec<String>,
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
}

enum PrivateWriteError {
    /// Destination shard is no longer strictly private (`only_you`).
    NotPrivate { why: String, partial: PartialCommit },
    /// Placement lease was superseded (moved via `replaceFrom`) or another
    /// commit for one of its keys is in flight.
    PlacementStale { why: String, partial: PartialCommit },
    /// Any other failure.
    Other(anyhow::Error),
}

enum ServerCommitOutcome {
    Landed(SessionCommitAnswer),
    HeadMoved,
    NotPrivate(String),
    PlacementStale(String),
    OutcomeUnknown(anyhow::Error),
}

fn post_private_commit(c: &Client, name: &str, req: &SessionCommitRequest) -> Result<ServerCommitOutcome> {
    let resp = match c.post_json(&format!("/api/f/{name}/sessions/commit"), req) {
        Ok(r) => r,
        Err(err) => {
            if err.downcast_ref::<CodedError>().is_some_and(|e| e.code == Code::OutcomeUnknown) {
                return Ok(ServerCommitOutcome::OutcomeUnknown(err));
            }
            return Err(err);
        }
    };
    if resp.ok() {
        let answer: SessionCommitAnswer = c.call_as(resp)?;
        return Ok(ServerCommitOutcome::Landed(answer));
    }
    if let Ok(err) = serde_json::from_slice::<ErrorBody>(&resp.body) {
        if resp.status == 403 && err.reason == Some(Reason::NotPrivate) {
            return Ok(ServerCommitOutcome::NotPrivate(err.message));
        }
        if resp.status == 409 && err.reason == Some(Reason::PlacementStale) {
            return Ok(ServerCommitOutcome::PlacementStale(err.message));
        }
        if resp.status == 409 && err.reason == Some(Reason::HeadMoved) {
            return Ok(ServerCommitOutcome::HeadMoved);
        }
    }
    let _: SessionCommitAnswer = c.call_as(resp)?;
    unreachable!("non-2xx response returns error in call_as")
}

fn commit_files_payload(changes: &[Change]) -> Vec<SessionCommitFile> {
    changes
        .iter()
        .filter_map(|ch| match ch {
            Change::Upsert { path, bytes } => Some(SessionCommitFile {
                path: path.as_str().to_string(),
                base64: base64::engine::general_purpose::STANDARD.encode(bytes),
            }),
            Change::Delete { .. } => None,
        })
        .collect()
}

enum PrivateBatchError {
    NotPrivate(String),
    PlacementStale(String),
    Other(anyhow::Error),
}

#[allow(clippy::too_many_arguments)]
fn commit_private_batch(
    c: &Client,
    name: &str,
    storage: &CodeStorage,
    blobs: &Blobs<'_>,
    mut head: Option<String>,
    lease: Option<&str>,
    message: &str,
    mut changes: Vec<Change>,
    entries: &mut BTreeMap<String, Entry>,
) -> std::result::Result<Committed, PrivateBatchError> {
    let mut last_remote: Option<BTreeMap<String, Entry>> = None;
    let mut skipped: Vec<(String, String)> = Vec::new();
    for attempt in 1..=COMMIT_TRIES {
        let written_keys: Vec<String> = changes
            .iter()
            .filter_map(|ch| match ch {
                Change::Upsert { path, .. } => session::key_of_path(path.as_str()).map(str::to_string),
                _ => None,
            })
            .collect();
        let req = SessionCommitRequest {
            expected_head: head.clone(),
            lease: lease.map(str::to_string),
            message: message.to_string(),
            files: commit_files_payload(&changes),
        };
        match post_private_commit(c, name, &req).map_err(PrivateBatchError::Other)? {
            ServerCommitOutcome::Landed(ans) if ans.unchanged => {
                let remote = held(storage, blobs).map_err(PrivateBatchError::Other)?;
                let mut remote_entries = remote.indexed.clone();
                for e in found(c, name, storage, &remote).map_err(PrivateBatchError::Other)? {
                    remote_entries.insert(e.key.clone(), e);
                }
                return Ok(Committed {
                    head: Some(ans.commit),
                    tip: None,
                    keys: written_keys,
                    remote: Some(remote_entries),
                    skipped,
                });
            }
            ServerCommitOutcome::Landed(ans) => {
                return Ok(Committed {
                    head: Some(ans.commit.clone()),
                    tip: Some(ans.commit),
                    keys: written_keys,
                    remote: last_remote,
                    skipped,
                });
            }
            ServerCommitOutcome::NotPrivate(why) => return Err(PrivateBatchError::NotPrivate(why)),
            ServerCommitOutcome::PlacementStale(why) => return Err(PrivateBatchError::PlacementStale(why)),
            outcome @ (ServerCommitOutcome::HeadMoved | ServerCommitOutcome::OutcomeUnknown(_)) => {
                if attempt >= COMMIT_TRIES {
                    return match outcome {
                        ServerCommitOutcome::OutcomeUnknown(e) => Err(PrivateBatchError::Other(e.context("writing the archive's conversations"))),
                        _ => Err(PrivateBatchError::Other(anyhow!(
                            "archive main kept moving across {COMMIT_TRIES} private session commits"
                        ))),
                    };
                }
                let outcome_unknown = matches!(outcome, ServerCommitOutcome::OutcomeUnknown(_));
                let remote = held(storage, blobs).map_err(PrivateBatchError::Other)?;
                let mut remote_entries = remote.indexed.clone();
                for e in found(c, name, storage, &remote).map_err(PrivateBatchError::Other)? {
                    remote_entries.insert(e.key.clone(), e);
                }
                changes.retain(|ch| {
                    let Change::Upsert { path, .. } = ch else { return true };
                    let Some(key) = session::key_of_path(path.as_str()) else { return true };
                    let Some(rem) = remote_entries.get(key) else { return true };
                    let inc = entries.get(key);
                    let same_sha = inc.is_some_and(|i| i.sha256 == rem.sha256);
                    let keep = inc.is_some_and(|i| i.sha256 != rem.sha256 && i.newer(rem));
                    if !keep {
                        if !(outcome_unknown && same_sha) {
                            skipped.push((key.to_string(), rem.sha256.clone()));
                        }
                        entries.insert(key.to_string(), rem.clone());
                    }
                    keep
                });
                head = remote.head;
                last_remote = Some(remote_entries);
                if changes.is_empty() {
                    return Ok(Committed { head, tip: None, keys: Vec::new(), remote: last_remote, skipped });
                }
            }
        }
    }
    unreachable!("the last try returns")
}

/// Writes `spool` into a strictly private (`only_you`) Session Archive shard
/// exclusively through `POST /api/f/{name}/sessions/commit` (never minting a
/// direct `git:write` storage token) and `PUT /api/f/{name}/blobs/{sha}?onlyYou=1`.
///
/// Every conversation batch verifies `lease` against the owner's `Principal` DO
/// and holds the `Fragment` DO's `sharing` mutex across `only_you` + `CodeStorage`
/// commit, preventing both moved-reservation duplicate writes and mid-check /
/// mid-batch sharing leaks.
fn write_private(
    c: &Client,
    name: &str,
    spool: &Spool,
    lease: Option<&str>,
    mut opts: PrivateWriteOptions<'_>,
) -> std::result::Result<Written, PrivateWriteError> {
    let storage = CodeStorage::connect(c, name, Wants::Read).map_err(|e| PrivateWriteError::Other(anyhow::Error::new(e)))?;
    let blobs = Blobs::new_private(c, name);
    let h = held(&storage, &blobs).map_err(PrivateWriteError::Other)?;
    let incoming: Vec<(Entry, PathBuf)> = spool.entries.values().map(|e| (e.clone(), spool.path(&e.key))).collect();
    let unindexed = found(c, name, &storage, &h).map_err(PrivateWriteError::Other)?;
    let (mut said_since, mut set_aside) = (0, 0);
    let stored = h.keys();
    let prior: BTreeMap<&String, &Entry> = h
        .indexed
        .iter()
        .filter(|(k, _)| stored.contains(*k))
        .chain(unindexed.iter().filter(|e| stored.contains(&e.key)).map(|e| (&e.key, e)))
        .collect();
    for (e, _) in &incoming {
        match prior.get(&e.key) {
            None if e.kind != Kind::Files => said_since += 1,
            Some(held) if e.kind != Kind::Files && e.said_later(held) => said_since += 1,
            Some(held) if held.sha256 != e.sha256 && !e.newer(held) => set_aside += 1,
            _ => {}
        }
    }
    let prior_keys: BTreeSet<String> = prior.keys().map(|k| (*k).clone()).collect();
    let mut merge = session::merge(&h.indexed, &stored, unindexed, incoming)
        .map_err(too_much)
        .map_err(PrivateWriteError::Other)?;
    let (mut added, mut updated, mut unchanged) = (merge.added, merge.updated, merge.unchanged);
    let mut head = h.head.clone();

    let named: BTreeSet<&String> = merge.writes.keys().filter_map(|k| spool.attached.get(k)).flatten().collect();
    let files: Vec<(String, &PathBuf)> = named
        .into_iter()
        .filter(|p| !h.media.contains(*p))
        .filter_map(|p| spool.media.get(p).map(|at| (p.clone(), at)))
        .collect();
    let holding = merge.entries.len() + h.media.len() + files.len() + Kind::KNOWN.len() + 1;
    if holding > session::FILES_MAX {
        return Err(PrivateWriteError::Other(anyhow!(CodedError {
            code: Code::TooLarge,
            msg: format!("the archive would hold {holding} files, past the {} a person's export takes", session::FILES_MAX),
        })));
    }
    let conversations: Vec<(String, &PathBuf)> = merge.writes.iter().map(|(key, at)| (session::session_path(key), at)).collect();
    let total = files.len() + conversations.len();
    let max_files = opts.max_batch_files.clamp(1, limits::SESSION_COMMIT_FILES_MAX);
    let max_bytes = opts.max_batch_bytes.clamp(1, limits::SESSION_COMMIT_RAW_MAX_BYTES);

    let mut committed_keys: Vec<String> = spool
        .entries
        .keys()
        .filter(|k| !merge.writes.contains_key(*k))
        .cloned()
        .collect();
    let mut partial_added = 0usize;
    let mut partial_updated = 0usize;
    let mut partial_unchanged = merge.unchanged;

    let (mut batch, mut batch_bytes, mut sent, mut batch_index) = (Vec::new(), 0usize, 0usize, 0usize);
    let mut landed: Vec<(Vec<String>, Option<String>)> = Vec::new();
    let mut rebased_remote: Option<BTreeMap<String, Entry>> = None;

    let record_rebase_skip = |key: &str, rem_sha: &str, added: &mut usize, updated: &mut usize, unchanged: &mut usize, set_aside: &mut usize, partial_unchanged: &mut usize, committed_keys: &mut Vec<String>| {
        if prior_keys.contains(key) {
            *updated = updated.saturating_sub(1);
        } else {
            *added = added.saturating_sub(1);
        }
        *unchanged += 1;
        *partial_unchanged += 1;
        committed_keys.push(key.to_string());
        if !spool.entries.get(key).is_some_and(|inc| inc.sha256 == rem_sha) {
            *set_aside += 1;
        }
    };

    let flush_batch = |batch: &mut Vec<Change>,
                       batch_bytes: &mut usize,
                       sent: &mut usize,
                       batch_index: &mut usize,
                       head: &mut Option<String>,
                       entries: &mut BTreeMap<String, Entry>,
                       rebased_remote: &mut Option<BTreeMap<String, Entry>>,
                       landed: &mut Vec<(Vec<String>, Option<String>)>,
                       committed_keys: &mut Vec<String>,
                       partial_added: &mut usize,
                       partial_updated: &mut usize,
                       partial_unchanged: &mut usize,
                       added: &mut usize,
                       updated: &mut usize,
                       unchanged: &mut usize,
                       set_aside: &mut usize,
                       before_batch: &mut Option<&mut dyn FnMut(usize)>|
     -> std::result::Result<(), PrivateWriteError> {
        if batch.is_empty() {
            return Ok(());
        }
        if let Some(hook) = before_batch.as_deref_mut() {
            hook(*batch_index);
        }
        *batch_index += 1;
        *sent += batch.len();
        let to_send = std::mem::take(batch);
        *batch_bytes = 0;
        let msg = format!("session import: {} of {total} files", *sent);
        let done = match commit_private_batch(c, name, &storage, &blobs, head.clone(), lease, &msg, to_send, entries) {
            Ok(d) => d,
            Err(PrivateBatchError::NotPrivate(why)) => {
                return Err(PrivateWriteError::NotPrivate {
                    why,
                    partial: PartialCommit {
                        committed_keys: std::mem::take(committed_keys),
                        added: *partial_added,
                        updated: *partial_updated,
                        unchanged: *partial_unchanged,
                    },
                });
            }
            Err(PrivateBatchError::PlacementStale(why)) => {
                return Err(PrivateWriteError::PlacementStale {
                    why,
                    partial: PartialCommit {
                        committed_keys: std::mem::take(committed_keys),
                        added: *partial_added,
                        updated: *partial_updated,
                        unchanged: *partial_unchanged,
                    },
                });
            }
            Err(PrivateBatchError::Other(e)) => return Err(PrivateWriteError::Other(e)),
        };
        *head = done.head;
        for (skipped_key, rem_sha) in done.skipped {
            record_rebase_skip(&skipped_key, &rem_sha, added, updated, unchanged, set_aside, partial_unchanged, committed_keys);
        }
        if let Some(rem) = done.remote {
            *rebased_remote = Some(rem);
        }
        if !done.keys.is_empty() {
            for k in &done.keys {
                if prior_keys.contains(k) {
                    *partial_updated += 1;
                } else {
                    *partial_added += 1;
                }
                committed_keys.push(k.clone());
            }
            landed.push((done.keys, done.tip));
        }
        Ok(())
    };

    for (i, (repo_path, path)) in files.into_iter().chain(conversations).enumerate() {
        let mut include = true;
        if let (Some(rem_map), Some(key)) = (&rebased_remote, session::key_of_path(&repo_path)) {
            if let Some(rem) = rem_map.get(key) {
                let keep = merge.entries.get(key).is_some_and(|inc| inc.sha256 != rem.sha256 && inc.newer(rem));
                if !keep {
                    record_rebase_skip(
                        key,
                        &rem.sha256,
                        &mut added,
                        &mut updated,
                        &mut unchanged,
                        &mut set_aside,
                        &mut partial_unchanged,
                        &mut committed_keys,
                    );
                    merge.entries.insert(key.to_string(), rem.clone());
                    include = false;
                }
            }
        }
        if include {
            let raw = std::fs::read(path)
                .with_context(|| format!("reading back {}", path.display()))
                .map_err(PrivateWriteError::Other)?;
            let stored = match blobs.store(raw) {
                Ok(b) => b,
                Err(e) => {
                    if let Some(np) = e.downcast_ref::<crate::blobs::BlobNotPrivate>() {
                        return Err(PrivateWriteError::NotPrivate {
                            why: np.0.clone(),
                            partial: PartialCommit {
                                committed_keys,
                                added: partial_added,
                                updated: partial_updated,
                                unchanged: partial_unchanged,
                            },
                        });
                    }
                    return Err(PrivateWriteError::Other(e));
                }
            };
            if !batch.is_empty() && (batch.len() >= max_files || batch_bytes + stored.len() > max_bytes) {
                flush_batch(
                    &mut batch,
                    &mut batch_bytes,
                    &mut sent,
                    &mut batch_index,
                    &mut head,
                    &mut merge.entries,
                    &mut rebased_remote,
                    &mut landed,
                    &mut committed_keys,
                    &mut partial_added,
                    &mut partial_updated,
                    &mut partial_unchanged,
                    &mut added,
                    &mut updated,
                    &mut unchanged,
                    &mut set_aside,
                    &mut opts.before_batch,
                )?;
            }
            batch_bytes += stored.len();
            let parsed = RepoPath::parse(&repo_path)
                .map_err(|e| anyhow!("{e}"))
                .map_err(PrivateWriteError::Other)?;
            batch.push(Change::Upsert { path: parsed, bytes: stored });
        }
        if !batch.is_empty() && (batch.len() >= max_files || batch_bytes >= max_bytes || i + 1 == total) {
            flush_batch(
                &mut batch,
                &mut batch_bytes,
                &mut sent,
                &mut batch_index,
                &mut head,
                &mut merge.entries,
                &mut rebased_remote,
                &mut landed,
                &mut committed_keys,
                &mut partial_added,
                &mut partial_updated,
                &mut partial_unchanged,
                &mut added,
                &mut updated,
                &mut unchanged,
                &mut set_aside,
                &mut opts.before_batch,
            )?;
        }
    }

    for (keys, tip) in landed {
        for key in keys {
            merge.entries.get_mut(&key).expect("a write is an entry").commit = tip.clone();
        }
    }

    let (mut entries, mut indexes, mut base) = (merge.entries, h.indexes, h.head.clone());
    let mut now = total > 0;
    for attempt in 1..=COMMIT_TRIES {
        if now {
            let mut main = held(&storage, &blobs).map_err(PrivateWriteError::Other)?;
            main.indexed.extend(entries.into_iter().filter(|(k, e)| e.describes(main.stored.get(k))));
            let read = found(c, name, &storage, &main).map_err(PrivateWriteError::Other)?;
            main.indexed.extend(read.into_iter().map(|e| (e.key.clone(), e)));
            (entries, indexes, base) = (main.indexed, main.indexes, main.head);
        }
        let kinds: BTreeSet<Kind> = entries.values().map(|e| e.kind.clone()).chain(indexes.keys().cloned()).collect();
        let mut changes = Vec::new();
        for kind in kinds {
            let file = Index::of(kind.clone(), &entries).file();
            if indexes.get(&kind) != Some(&file) {
                let stored = match blobs.store(file) {
                    Ok(b) => b,
                    Err(e) => {
                        if let Some(np) = e.downcast_ref::<crate::blobs::BlobNotPrivate>() {
                            return Err(PrivateWriteError::NotPrivate {
                                why: np.0.clone(),
                                partial: PartialCommit {
                                    committed_keys,
                                    added: partial_added,
                                    updated: partial_updated,
                                    unchanged: partial_unchanged,
                                },
                            });
                        }
                        return Err(PrivateWriteError::Other(e));
                    }
                };
                let parsed = RepoPath::parse(&session::index_path(&kind))
                    .map_err(|e| anyhow!("{e}"))
                    .map_err(PrivateWriteError::Other)?;
                changes.push(Change::Upsert { path: parsed, bytes: stored });
            }
        }
        if changes.is_empty() {
            break;
        }
        let req = SessionCommitRequest {
            expected_head: base.clone(),
            lease: None,
            message: "session import: the indexes".to_string(),
            files: commit_files_payload(&changes),
        };
        match post_private_commit(c, name, &req).map_err(PrivateWriteError::Other)? {
            ServerCommitOutcome::Landed(_) => break,
            ServerCommitOutcome::NotPrivate(why) => {
                return Err(PrivateWriteError::NotPrivate {
                    why,
                    partial: PartialCommit {
                        committed_keys,
                        added: partial_added,
                        updated: partial_updated,
                        unchanged: partial_unchanged,
                    },
                });
            }
            ServerCommitOutcome::PlacementStale(why) => {
                return Err(PrivateWriteError::PlacementStale {
                    why,
                    partial: PartialCommit {
                        committed_keys,
                        added: partial_added,
                        updated: partial_updated,
                        unchanged: partial_unchanged,
                    },
                });
            }
            ServerCommitOutcome::HeadMoved | ServerCommitOutcome::OutcomeUnknown(_) if attempt < COMMIT_TRIES => now = true,
            ServerCommitOutcome::OutcomeUnknown(e) => {
                return Err(PrivateWriteError::Other(e.context("writing the archive's indexes")));
            }
            ServerCommitOutcome::HeadMoved => {
                return Err(PrivateWriteError::Other(anyhow!(
                    "archive main kept moving across {COMMIT_TRIES} index commits"
                )));
            }
        }
    }

    Ok(Written { added, updated, unchanged, said_since, set_aside, entries })
}

/// An import as a person reads it.
pub fn print(r: &Outcome) {
    match r {
        Outcome::Imported(i) => print_imported(i),
        Outcome::RolledUp(u) => rollup::print(u),
    }
}

fn print_imported(r: &Imported) {
    let made = if r.made { " (made now)" } else { "" };
    println!("Session Archive {}{made}: {} added, {} updated, {} already there", r.archive, r.added, r.updated, r.unchanged);
    for one in &r.refused {
        println!("  not imported: {} ({})", one.id, one.why);
    }
    for p in &r.problems {
        println!("  could not read: {p}");
    }
    if r.set_aside > 0 {
        println!("  {} kept as the archive holds them already (a newer copy): this import's copies set aside.", r.set_aside);
    }
    let holds: usize = r.holds.values().sum();
    let noun = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    // kinds a newer CLI filed, kept as they are: named, not counted as these
    let others: Vec<String> = r.holds.iter().filter(|(k, n)| Kind::known(k).is_none() && **n > 0).map(|(k, n)| format!("{n} {k}")).collect();
    let others = if others.is_empty() { String::new() } else { format!(", and {} (kept as a newer CLI filed them)", others.join(", ")) };
    let folders = r.holds.get("files").copied().unwrap_or(0);
    let folders = if folders > 0 { format!(", {}", noun(folders, "folder of files", "folders of files")) } else { String::new() };
    println!(
        "It holds {}: {}, {}, {}{folders}{others}.",
        noun(holds, "conversation", "conversations"),
        noun(r.holds["chat"], "chat", "chats"),
        noun(r.holds["cron"], "scheduled run", "scheduled runs"),
        noun(r.holds["subagent"], "side task", "side tasks")
    );
    if let Some(f) = &r.files {
        if f.store + f.own_copies + f.not_moved > 0 {
            println!(
                "Files from its chats: {} of the old chat files kept ({} beside their chats, {} in \"{}\"), {} too large or empty to keep (they stay with the old home's files), {} in conversations not imported; {} of the agent's own files kept beside the chats that sent them; {} named that didn't come over.",
                f.kept, f.beside_chats, f.in_folder, files::FOLDER_TITLE, f.left, f.not_imported, f.own_copies, f.not_moved
            );
        }
        if f.unread > 0 {
            println!("  {} of the old chat files left unread: their names say they may hold a password or key.", f.unread);
        }
    }
    match &r.search {
        search::Searched::Skipped { why } => println!("Search: skipped ({why}); the next import puts it right."),
        search::Searched::Written { written, unchanged, unresolved, left_out, refused, refused_count } => {
            println!("Search: {written} written, {unchanged} up to date.");
            if *unresolved > 0 {
                println!("  {unresolved} kept changing under another import; the next import puts them right.");
            }
            for one in refused {
                println!("  not searchable: {} ({})", one.id, one.why);
            }
            if *refused_count > refused.len() {
                println!("  and {} more not searchable.", refused_count - refused.len());
            }
            if *left_out > 0 {
                println!("  {} sections past search's limits left out.", left_out);
            }
        }
    }
}

/// A fresh folder in the system's temporary place, a test's own: removed,
/// with all it holds, when its guard drops, so a test run leaves none
/// behind (each `cargo xtask check` once left about twenty, and 22.7 GB of
/// them had filled a shared box's /tmp by 2026-11-02).
#[cfg(test)]
pub(crate) struct TempDir(PathBuf);

#[cfg(test)]
impl std::ops::Deref for TempDir {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

#[cfg(test)]
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A fresh folder for a test, gone when the guard it answers drops: keep
/// the guard while the folder is used (`let dir = tempdir();`, never
/// `tempdir().join(…)`).
#[cfg(test)]
pub(crate) fn tempdir() -> TempDir {
    let d = std::env::temp_dir().join(format!("fragment-session-{}-{}", std::process::id(), rand::random::<u64>()));
    std::fs::create_dir_all(&d).unwrap();
    TempDir(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fragment_core::session::Message;

    const NAME: &str = "sessions--k3x9";

    /// Goal: a test run leaves no folder behind. Method: one written into,
    /// then its guard dropped, as each test's is at its end or its panic.
    #[test]
    fn a_tests_folder_goes_with_its_guard() {
        let dir = tempdir();
        std::fs::create_dir_all(dir.join("chats/a")).unwrap();
        std::fs::write(dir.join("chats/a/state.db"), "x").unwrap();
        let path = dir.to_path_buf();
        assert!(path.is_dir());
        drop(dir);
        assert!(!path.exists(), "{} is left behind", path.display());
    }

    fn session(id: &str, kind: Kind, at: &str, words: &[&str]) -> Session {
        let messages = words.iter().enumerate().map(|(i, w)| Message { role: if i % 2 == 0 { "user" } else { "assistant" }.into(), at: Some(at.into()), text: Some(w.to_string()), ..Default::default() }).collect();
        Session { format: String::new(), id: id.into(), origin: "hermes".into(), reader: 10, kind, agent: None, title: String::new(), source: None, with: None, model: None, started_at: Some(at.into()), ended_at: None, parts: vec![], messages }
    }

    fn spooled(sessions: Vec<Session>) -> Spool {
        let mut spool = Spool::new(BTreeSet::new()).unwrap();
        for s in sessions {
            spool.add(s).unwrap();
        }
        spool
    }

    fn file_of(s: Session) -> Vec<u8> {
        s.normalized().filed().unwrap().1
    }

    fn archive() -> (crate::mockcs::MockServer, Client) {
        let mock = crate::mockcs::start();
        mock.seed_repo(NAME, &[("fragment.json", br#"{"template":"sessions"}"#)]);
        let c = Client::new(&mock.url, crate::auth::fixed(7));
        (mock, c)
    }

    fn index(mock: &crate::mockcs::MockServer, kind: Kind) -> Vec<(String, String)> {
        let bytes = mock.file_at(NAME, "main", &session::index_path(&kind)).unwrap_or_default();
        serde_json::from_slice::<Index>(&bytes).map(|i| i.sessions.into_iter().map(|e| (e.key, e.sha256)).collect()).unwrap_or_default()
    }

    fn keys(mock: &crate::mockcs::MockServer, kind: Kind) -> Vec<String> {
        index(mock, kind).into_iter().map(|(k, _)| k).collect()
    }

    fn sha(bytes: &[u8]) -> String {
        fragment_core::blob::sha256_hex(bytes)
    }

    /// Goal: an import writes its conversations and then the indexes that
    /// list them, and the same import again (a replay) writes nothing.
    /// Method: two chats and a run into an empty archive, its files and
    /// commits read back from the code.storage fake; then the same again.
    #[test]
    fn an_import_writes_its_conversations_then_its_indexes_and_again_nothing() {
        let (mock, c) = archive();
        let these = || vec![session("a", Kind::Chat, "2026-10-01T09:00:00Z", &["first", "hi"]), session("b", Kind::Chat, "2026-10-03T09:00:00Z", &["second"]), session("r", Kind::Cron, "2026-10-02T06:00:00Z", &["digest"])];
        let packs = mock.requests(NAME, "POST commit-pack");
        let w = write(&c, NAME, &spooled(these())).unwrap();
        assert_eq!((w.added, w.updated, w.unchanged, w.entries.len()), (3, 0, 0, 3));
        assert_eq!(mock.requests(NAME, "POST commit-pack") - packs, 2, "one commit of conversations, one of the indexes");
        for s in these() {
            let path = session::session_path(&session::key("hermes", &s.id).unwrap());
            assert_eq!(mock.file_at(NAME, "main", &path), Some(file_of(s)));
        }
        assert_eq!(keys(&mock, Kind::Chat), ["hermes-b", "hermes-a"], "newest first");
        assert_eq!(keys(&mock, Kind::Cron), ["hermes-r"]);
        assert!(mock.file_at(NAME, "main", &session::index_path(&Kind::Subagent)).is_none(), "no index for a kind it holds none of");
        assert!(mock.refresh_count() >= 1, "the cell is told main moved");

        let packs = mock.requests(NAME, "POST commit-pack");
        let again = write(&c, NAME, &spooled(these())).unwrap();
        assert_eq!((again.added, again.updated, again.unchanged), (0, 0, 3));
        assert_eq!(mock.requests(NAME, "POST commit-pack"), packs, "a replay commits nothing");
    }

    /// Goal: an import after a crash (restart) leaves the indexes as
    /// `sessions/` is, whatever it imports. Method: an archive holding a
    /// conversation's file its index lacks, a newer copy of one under its
    /// older entry (an update whose indexes never landed), and an entry
    /// whose file is gone; an import of something else.
    #[test]
    fn an_import_after_a_crash_puts_the_indexes_right() {
        let (mock, c) = archive();
        write(&c, NAME, &spooled(vec![session("a", Kind::Chat, "2026-10-01T09:00:00Z", &["hello"]), session("gone", Kind::Chat, "2026-10-02T09:00:00Z", &["gone"])])).unwrap();
        let orphan = file_of(session("orphan", Kind::Subagent, "2026-10-01T09:00:00Z", &["left"]));
        let newer_a = file_of(session("a", Kind::Chat, "2026-10-04T09:00:00Z", &["hello", "and a longer reply"]));
        let (orphan_path, a_path, gone_path) = (session::session_path("hermes-orphan"), session::session_path("hermes-a"), session::session_path("hermes-gone"));
        mock.external_commit(NAME, "main", &[(orphan_path.as_str(), Some(&orphan)), (a_path.as_str(), Some(&newer_a)), (gone_path.as_str(), None)], "a crashed import");
        let w = write(&c, NAME, &spooled(vec![session("new", Kind::Cron, "2026-10-03T09:00:00Z", &["new"])])).unwrap();
        assert_eq!((w.added, w.entries.len()), (1, 3));
        assert_eq!(index(&mock, Kind::Chat), [("hermes-a".to_string(), sha(&newer_a))], "the newer copy's entry, the gone one dropped");
        assert_eq!(keys(&mock, Kind::Subagent), ["hermes-orphan"]);
        let packs = mock.requests(NAME, "POST commit-pack");
        assert_eq!(write(&c, NAME, &spooled(vec![])).unwrap().entries.len(), 3);
        assert_eq!(mock.requests(NAME, "POST commit-pack"), packs, "then nothing is left to put right");
    }

    /// Goal: an import cut off after its conversations' commit and before
    /// its indexes' leaves nothing a later import trusts, whatever the
    /// copies' sizes: an import of nothing else (a restart, nothing held
    /// from the run before) puts the indexes right, the new conversation
    /// and the updated one, and an older copy imported after never replaces
    /// the newer. Method: through the writer, a chat; then an update of the
    /// same length and a new chat, the indexes' commit beaten every try (the
    /// fake's sabotage); an empty import; then a copy between the two.
    #[test]
    fn an_import_cut_off_before_its_indexes_is_put_right_whatever_the_sizes() {
        let (mock, c) = archive();
        let first = || session("a", Kind::Chat, "2026-10-01T09:00:00Z", &["hellp"]);
        let third = || session("a", Kind::Chat, "2026-10-03T09:00:00Z", &["hello"]);
        let second = || session("a", Kind::Chat, "2026-10-02T09:00:00Z", &["hellq"]);
        let new = || session("b", Kind::Chat, "2026-10-03T10:00:00Z", &["new"]);
        let size = |s: Session| file_of(s).len();
        assert!(size(first()) == size(third()) && size(second()) == size(third()), "the same size: only their bytes tell them apart");
        let a_path = session::session_path("hermes-a");
        write(&c, NAME, &spooled(vec![first()])).unwrap();

        mock.sabotage_commit_packs_after(1, COMMIT_TRIES);
        assert!(write(&c, NAME, &spooled(vec![third(), new()])).is_err(), "cut off before its indexes");
        assert_eq!(mock.file_at(NAME, "main", &a_path), Some(file_of(third())), "its conversations landed");
        assert_eq!(index(&mock, Kind::Chat), [("hermes-a".to_string(), sha(&file_of(first())))], "its indexes did not");

        let repaired = write(&c, NAME, &spooled(vec![])).unwrap();
        assert_eq!((repaired.added, repaired.updated, repaired.entries.len()), (0, 0, 2));
        assert_eq!(index(&mock, Kind::Chat), [("hermes-b".to_string(), sha(&file_of(new()))), ("hermes-a".to_string(), sha(&file_of(third())))], "an import of nothing puts them right");

        let between = write(&c, NAME, &spooled(vec![second()])).unwrap();
        assert_eq!((between.updated, between.unchanged), (0, 1), "a copy older than the one held");
        assert_eq!(mock.file_at(NAME, "main", &a_path), Some(file_of(third())), "the newer copy stays");
        assert_eq!(index(&mock, Kind::Chat)[1], ("hermes-a".to_string(), sha(&file_of(third()))));
    }

    /// Goal: an index entry is trusted only while it names its file's last
    /// commit, however recent the index: an index written after a newer
    /// copy of the same size landed (another writer's, between an import's
    /// reads and its index commit) never lets an older copy replace it.
    /// Invalid (the stale entry), then valid. Method: a chat; another
    /// writer's later copy, then an index listing the first copy again;
    /// an import of a copy between the two.
    #[test]
    fn an_index_entry_naming_another_commit_is_read_again() {
        let (mock, c) = archive();
        let first = || session("a", Kind::Chat, "2026-10-01T09:00:00Z", &["hellp"]);
        write(&c, NAME, &spooled(vec![first()])).unwrap();
        let stale = mock.file_at(NAME, "main", &session::index_path(&Kind::Chat)).unwrap();
        let later = file_of(session("a", Kind::Chat, "2026-10-03T09:00:00Z", &["hello"]));
        assert_eq!(later.len(), file_of(first()).len(), "the same size: only their bytes tell them apart");
        mock.external_commit(NAME, "main", &[(session::session_path("hermes-a").as_str(), Some(&later))], "another writer's newer copy");
        mock.external_commit(NAME, "main", &[(session::index_path(&Kind::Chat).as_str(), Some(&stale))], "an index that lost a race, newer than the file");
        let between = write(&c, NAME, &spooled(vec![session("a", Kind::Chat, "2026-10-02T09:00:00Z", &["hellq"])])).unwrap();
        assert_eq!((between.updated, between.unchanged), (0, 1), "the file read, its newer copy held");
        assert_eq!(mock.file_at(NAME, "main", &session::session_path("hermes-a")), Some(later.clone()), "the newer copy stays");
        assert_eq!(index(&mock, Kind::Chat), [("hermes-a".to_string(), sha(&later))], "and the index describes it again");
    }

    /// Goal: imports that race leave the indexes listing every conversation
    /// main holds when each returns, never one newer than a file it
    /// misdescribes. Method: another import's chat lands during this one's
    /// conversations' commit (made again on the new head), and another
    /// writer's chat lands just before its indexes' commit (made again on
    /// main as it is then, that file read).
    #[test]
    fn racing_imports_both_land_in_the_indexes() {
        let (mock, c) = archive();
        let theirs = file_of(session("b", Kind::Chat, "2026-10-02T09:00:00Z", &["theirs"]));
        mock.sabotage_commit_packs_with(1, vec![(session::session_path("hermes-b"), Some(theirs.clone()))]);
        let late = file_of(session("c", Kind::Chat, "2026-10-03T09:00:00Z", &["late"]));
        let w = write(&c, NAME, &spooled(vec![session("a", Kind::Chat, "2026-10-01T09:00:00Z", &["mine"])])).unwrap();
        assert_eq!(w.added, 1);
        assert_eq!(keys(&mock, Kind::Chat), ["hermes-b", "hermes-a"], "the other import's chat and this one's");
        mock.land_before_next_commit(vec![(session::session_path("hermes-c"), Some(late.clone()))]);
        write(&c, NAME, &spooled(vec![session("d", Kind::Chat, "2026-10-04T09:00:00Z", &["more"])])).unwrap();
        assert_eq!(keys(&mock, Kind::Chat), ["hermes-d", "hermes-c", "hermes-b", "hermes-a"], "a file landed before the indexes' commit, read and listed");
        assert_eq!(index(&mock, Kind::Chat)[1], ("hermes-c".to_string(), sha(&late)));
    }

    /// Goal: a commit that loses its race, or whose answer is lost, is made
    /// again, and the indexes then list what this import wrote, not what
    /// main's indexes said. Method: the conversations' commit beaten once by
    /// a competitor; then an update whose indexes' commit is beaten (its
    /// copy the same size as the one indexed, so only what it wrote says
    /// it); then one whose indexes' answer is lost.
    #[test]
    fn a_commit_that_loses_its_race_is_made_again() {
        let (mock, c) = archive();
        mock.sabotage_commit_packs(1);
        write(&c, NAME, &spooled(vec![session("a", Kind::Chat, "2026-10-01T09:00:00Z", &["hellp"])])).unwrap();
        assert!(mock.file_at(NAME, "main", "competitor.txt").is_some() && keys(&mock, Kind::Chat) == ["hermes-a"], "both land");

        let same_size = session("a", Kind::Chat, "2026-10-02T09:00:00Z", &["hello"]);
        let bytes = file_of(same_size.clone());
        assert_eq!(bytes.len(), file_of(session("a", Kind::Chat, "2026-10-01T09:00:00Z", &["hellp"])).len());
        mock.sabotage_commit_packs_after(1, 1);
        let w = write(&c, NAME, &spooled(vec![same_size])).unwrap();
        assert_eq!(w.updated, 1);
        assert_eq!(index(&mock, Kind::Chat), [("hermes-a".to_string(), sha(&bytes))], "the indexes list what was written");

        let repo = mock.repo_url(NAME).unwrap();
        mock.drop_commit_answers(&repo, 2);
        let w = write(&c, NAME, &spooled(vec![session("b", Kind::Chat, "2026-10-03T09:00:00Z", &["b"])])).unwrap();
        assert_eq!(w.added, 1);
        assert_eq!(keys(&mock, Kind::Chat), ["hermes-b", "hermes-a"]);
    }

    /// Goal: the files conversations hold go up with them, before them,
    /// each once, and an import that holds them already sends none again.
    #[test]
    fn a_conversations_files_go_up_once() {
        let (mock, c) = archive();
        let png = b"\x89PNG fake bytes".to_vec();
        let a = session::Attachment { name: "plot.png".into(), media_type: "image/png".into(), size: png.len() as u64, sha256: blob::sha256_hex(&png), path: String::new() };
        let with = |id: &str| {
            let mut s = session(id, Kind::Chat, "2026-10-01T09:00:00Z", &["a picture"]);
            s.messages[0].attachments = vec![a.clone()];
            s
        };
        let mut spool = spooled(vec![with("a"), with("b")]);
        assert!(spool.add_media(&a, &png).unwrap());
        assert!(!spool.add_media(&session::Attachment { size: 3, ..a.clone() }, &png).unwrap(), "bytes that are not what it names are refused");
        let packs = mock.requests(NAME, "POST commit-pack");
        write(&c, NAME, &spool).unwrap();
        let path = session::media_path(&a.sha256, &a.name);
        assert_eq!(mock.file_at(NAME, "main", &path), Some(png.clone()));
        assert_eq!(mock.requests(NAME, "POST commit-pack") - packs, 2, "the file and the conversations in one commit, the indexes in another");
        let mut again = spooled(vec![with("c")]);
        again.add_media(&a, &png).unwrap();
        let packs = mock.requests(NAME, "POST commit-pack");
        write(&c, NAME, &again).unwrap();
        assert_eq!(mock.requests(NAME, "POST commit-pack") - packs, 2, "a conversation and its index, and no file again");
        assert_eq!(mock.paths(NAME, "main").iter().filter(|p| p.starts_with("media/")).count(), 1);
    }

    /// A home as a move stages one (layout `finite-computer`), whose chats
    /// name their files: a person's PDF (Hermes' note names its store
    /// path); a report the agent sent twice, in two chats a month apart,
    /// whose workspace copy is the second (each chat's sent bytes are the
    /// store copy saved nearest its reply); a chart the store has no copy
    /// of (the workspace's); a sheet that never came over; a voice note no
    /// chat names; and a key no import reads.
    fn a_moved_home() -> (TempDir, [Vec<u8>; 5]) {
        use std::time::{Duration, UNIX_EPOCH};
        let dir = tempdir();
        let t = 1_790_000_000i64;
        let [pdf, sent, sent_before, chart, voice] = [&b"%PDF q3"[..], b"report as sent", b"report a month before", b"\x89PNG chart", b"OggS voice"].map(<[u8]>::to_vec);
        let sum = |b: &[u8]| blob::sha256_hex(b);
        let put = |path: &str, bytes: &[u8], at: i64| {
            let p = dir.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, bytes).unwrap();
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(UNIX_EPOCH + Duration::from_secs(at as u64)).unwrap();
        };
        put(&format!("agent/attachments/{}/Q3_report.pdf", sum(&pdf)), &pdf, t);
        put(&format!("agent/attachments/{}/report.docx", sum(&sent)), &sent, t + 65);
        put(&format!("agent/attachments/{}/report.docx", sum(&sent_before)), &sent_before, t - 30 * 86_400 + 12);
        put(&format!("agent/attachments/{}/voice.ogg", sum(&voice)), &voice, t + 600);
        put(&format!("agent/attachments/{}/server.key", "cd".repeat(32)), b"-----BEGIN KEY", t);
        put("workspace/out/report.docx", &sent, t + 3_000);
        put("workspace/plot.png", &chart, t + 100);
        let pdf_at = format!("/data/agent/attachments/{}/Q3_report.pdf", sum(&pdf));
        std::fs::create_dir_all(dir.join("agent/hermes-home")).unwrap();
        hermes::tests::database(
            &dir.join("agent/hermes-home/state.db"),
            &format!(
                r#"
                INSERT INTO sessions VALUES ('c1','finitechat',NULL,NULL,'m',NULL,NULL,{t},NULL,NULL,'Q3',NULL,NULL);
                INSERT INTO messages (session_id,role,content,timestamp) VALUES ('c1','user','[The user sent a document: ''Q3 report.pdf''. It is saved at: {pdf_at}. Its text is not inlined here.]

what is in this?',{t});
                INSERT INTO messages (session_id,role,content,timestamp) VALUES ('c1','assistant','Here you go.

MEDIA:/data/workspace/out/report.docx',{t1});
                INSERT INTO messages (session_id,role,content,timestamp) VALUES ('c1','assistant','And the chart: **MEDIA:/data/workspace/plot.png**',{t2});
                INSERT INTO messages (session_id,role,content,timestamp) VALUES ('c1','assistant','MEDIA:/data/workspace/gone.xlsx',{t3});
                INSERT INTO sessions VALUES ('c0','finitechat',NULL,NULL,'m',NULL,NULL,{t0},NULL,NULL,'Draft',NULL,NULL);
                INSERT INTO messages (session_id,role,content,timestamp) VALUES ('c0','assistant','A first draft: `MEDIA:/data/workspace/example.png` is how I send one.
MEDIA:/data/workspace/out/report.docx',{t0});
                "#,
                t1 = t + 60,
                t2 = t + 90,
                t3 = t + 120,
                t0 = t - 30 * 86_400,
            ),
        );
        (dir, [pdf, sent, sent_before, chart, voice])
    }

    fn import_home(dir: &Path) -> (Spool, files::Counted) {
        let (spool, counted) = import_home_keeping(dir, files::KEPT_MAX_BYTES);
        assert!(spool.refused.is_empty(), "{:?}", spool.refused.iter().map(|r| &r.why).collect::<Vec<_>>());
        (spool, counted)
    }

    /// A home read as an import reads it, keeping at most `kept_max` bytes
    /// of its files: its conversations refused or not.
    fn import_home_keeping(dir: &Path, kept_max: u64) -> (Spool, files::Counted) {
        let layout = "../templates/skills/skills/productivity/import-agent-home/profiles/finite-computer.layout.json";
        let mut spool = Spool::new(BTreeSet::new()).unwrap();
        let (problems, counted) = read(source(None, dir, Some(layout)).unwrap(), &mut spool, fragment_proto::limits::BLOB_MAX_BYTES, None, kept_max).unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        (spool, counted.expect("a home's files are counted"))
    }

    fn held_files(m: &Message) -> Vec<(String, String)> {
        m.attachments.iter().map(|a| (a.name.clone(), a.sha256.clone())).collect()
    }

    /// Goal (FIN-789, FIN-790): each file a moved home's chats name comes
    /// with the chat that names it, a sent file as the bytes it was sent
    /// as; a tag for a file that never came over says so in place of its
    /// path; the store's other files come in a folder of their own; and
    /// the counts add up to the store's. Invalid: a tag in inline code is
    /// an example (kept as text, fetched never); a key is never read.
    #[test]
    fn a_moved_homes_chat_files_come_with_their_chats() {
        let (dir, [pdf, sent, sent_before, chart, voice]) = a_moved_home();
        let (spool, counted) = import_home(&dir);
        let all = hermes::tests::spooled(&spool);
        let by = |id: &str| all.iter().find(|s| s.id == id).unwrap_or_else(|| panic!("{id} in {all:#?}"));
        let sum = |b: &[u8]| blob::sha256_hex(b);

        let q3 = by("c1");
        assert_eq!(held_files(&q3.messages[0]), [("Q3_report.pdf".to_string(), sum(&pdf))], "the person's file, beside their words");
        assert!(q3.messages[0].text.as_deref().unwrap().contains("It is saved at"), "their words as Hermes kept them");
        assert_eq!((q3.messages[1].text.as_deref(), held_files(&q3.messages[1])), (Some("Here you go."), vec![("report.docx".to_string(), sum(&sent))]), "the report as it was sent then, its tag cut");
        assert_eq!((q3.messages[2].text.as_deref(), held_files(&q3.messages[2])), (Some("And the chart:"), vec![("plot.png".to_string(), sum(&chart))]), "the agent's own copy, the store holding none");
        assert_eq!((q3.messages[3].text.as_deref(), q3.messages[3].attachments.len()), (None, 0));
        assert_eq!(q3.messages[3].files_left, [session::FileLeft { name: "gone.xlsx".into(), why: session::FileLeft::NOT_MOVED.into() }], "said, never its path");
        assert!(q3.messages[3].said(), "a message of a file left is still said");

        let draft = by("c0");
        assert_eq!(held_files(&draft.messages[0]), [("report.docx".to_string(), sum(&sent_before))], "a month before, the copy sent then");
        assert_eq!(draft.messages[0].text.as_deref(), Some("A first draft: `MEDIA:/data/workspace/example.png` is how I send one."), "an example in code stays as written");

        let folder: Vec<&Session> = all.iter().filter(|s| s.kind == Kind::Files).collect();
        assert_eq!(folder.len(), 1, "{all:#?}");
        let home = format!("files-{}", &blob::sha256_hex(b"c0")[..12]);
        assert_eq!((folder[0].id.as_str(), folder[0].title.as_str()), (home.as_str(), files::FOLDER_TITLE), "named for its home: its first conversation");
        assert_eq!(folder[0].messages.iter().flat_map(held_files).collect::<Vec<_>>(), [("voice.ogg".to_string(), sum(&voice))], "only the file no chat names, and never the key");

        assert_eq!(
            counted,
            files::Counted { store: 4, unread: 1, kept: 4, beside_chats: 3, in_folder: 1, left: 0, not_imported: 0, own_copies: 1, not_moved: 1 },
            "store = kept + left + not imported"
        );
        for b in [&pdf, &sent, &sent_before, &chart, &voice] {
            assert!(spool.media.keys().any(|p| p.starts_with(&format!("media/{}.", sum(b)))), "spooled once: {}", sum(b));
        }

        // made again keeping none (its files would pass the archive's
        // limits): each is said, by name, and none kept
        let (spool, counted) = import_home_keeping(&dir, 0);
        let all = hermes::tests::spooled(&spool);
        let said: Vec<(String, String)> = all.iter().flat_map(|s| s.messages.iter().flat_map(|m| m.files_left.iter().map(|f| (f.name.clone(), f.why.clone())))).collect();
        assert!(all.iter().all(|s| s.messages.iter().all(|m| m.attachments.is_empty())) && spool.media.is_empty(), "no file kept");
        assert_eq!(said.len(), 6, "{said:?}");
        assert!(said.contains(&("Q3_report.pdf".into(), "too-large".into())) && said.contains(&("gone.xlsx".into(), "not-moved".into())), "{said:?}");
        assert_eq!((counted.store, counted.kept, counted.left, counted.not_imported), (4, 0, 4, 0));
    }

    /// Goal: a `MEDIA:` tag of a huge path (no spaces, half a million
    /// parts) is read in bounded time, and said not moved.
    #[test]
    fn a_huge_path_reads_quickly() {
        let dir = tempdir();
        std::fs::create_dir_all(dir.join("agent/attachments")).unwrap();
        std::fs::create_dir_all(dir.join("agent/hermes-home")).unwrap();
        hermes::tests::database(
            &dir.join("agent/hermes-home/state.db"),
            "INSERT INTO sessions VALUES ('h','finitechat',NULL,NULL,'m',NULL,NULL,1790000000,NULL,NULL,'Huge',NULL,NULL);
             INSERT INTO messages (session_id,role,content,timestamp) VALUES ('h','assistant','MEDIA:/' || replace(hex(zeroblob(500000)), '00', 'a/') || 'x.png',1790000000);",
        );
        let t = std::time::Instant::now();
        let (_, counted) = import_home(&dir);
        assert!(t.elapsed() < std::time::Duration::from_secs(10), "{:?}", t.elapsed());
        assert_eq!(counted.not_moved, 1);
    }

    /// Goal: two homes imported into one archive keep a folder each, named
    /// for its home; the same home again is the same folder.
    #[test]
    fn two_homes_keep_a_folder_each() {
        let (first, _) = a_moved_home();
        let (second, _) = a_moved_home();
        std::fs::remove_file(second.join("agent/hermes-home/state.db")).unwrap();
        hermes::tests::database(&second.join("agent/hermes-home/state.db"), "INSERT INTO sessions VALUES ('other','finitechat',NULL,NULL,'m',NULL,NULL,1700000000,NULL,NULL,'Other',NULL,NULL);");
        let folder = |dir: &Path| hermes::tests::spooled(&import_home(dir).0).into_iter().filter(|s| s.kind == Kind::Files).map(|s| s.id).collect::<Vec<_>>();
        let (a, b) = (folder(&first), folder(&second));
        assert_eq!((a.len(), b.len()), (1, 1));
        assert_ne!(a, b, "a folder each");
        assert_eq!(folder(&first), a, "the same home, the same folder");
        // homes with no conversation: each named for its store's files
        let bare = |name: &str| {
            let dir = tempdir();
            std::fs::create_dir_all(dir.join(format!("agent/attachments/{}", "ab".repeat(32)))).unwrap();
            std::fs::write(dir.join(format!("agent/attachments/{}/{name}", "ab".repeat(32))), name).unwrap();
            std::fs::create_dir_all(dir.join("agent/hermes-home")).unwrap();
            hermes::tests::database(&dir.join("agent/hermes-home/state.db"), "");
            folder(&dir)
        };
        let (c, d) = (bare("one.pdf"), bare("two.pdf"));
        assert_eq!((c.len(), d.len()), (1, 1));
        assert_ne!(c, d, "two homes with no conversation keep a folder each");
    }

    /// Goal: a chat already archived without its files (Hermes' read 20)
    /// is replaced by the read that holds them, which brings each file up
    /// once; the same import again writes nothing.
    #[test]
    fn chats_archived_before_their_files_are_put_right() {
        let (dir, _) = a_moved_home();
        let (mock, c) = archive();
        let before: Vec<Session> = {
            let (spool, _) = import_home(&dir);
            hermes::tests::spooled(&spool).into_iter().filter(|s| s.kind == Kind::Chat).map(|mut s| {
                s.reader = 20;
                for m in &mut s.messages {
                    m.attachments.clear();
                    m.files_left.clear();
                }
                s
            }).collect()
        };
        assert_eq!(write(&c, NAME, &spooled(before)).unwrap().added, 2);
        assert!(media_held(&mock).is_empty());
        let (spool, _) = import_home(&dir);
        let w = write(&c, NAME, &spool).unwrap();
        assert_eq!((w.added, w.updated), (1, 2), "the folder added, both chats put right");
        assert_eq!((w.said_since, w.set_aside), (0, 0), "nothing said since the chats archived before, nothing set aside");
        assert_eq!(media_held(&mock).len(), 5);
        let q3: Session = serde_json::from_slice(&mock.file_at(NAME, "main", &session::session_path("hermes-c1")).unwrap()).unwrap();
        assert_eq!(q3.reader, hermes::READER);
        assert_eq!(q3.messages[1].attachments.len(), 1);
        let (spool, _) = import_home(&dir);
        let w = write(&c, NAME, &spool).unwrap();
        assert_eq!((w.added, w.updated, w.unchanged), (0, 0, 3), "the same again writes nothing");
        assert_eq!((w.said_since, w.set_aside), (0, 0));

        // the old agent ran again and said something: said since
        let db = rusqlite::Connection::open(dir.join("agent/hermes-home/state.db")).unwrap();
        db.execute_batch("INSERT INTO messages (session_id,role,content,timestamp) VALUES ('c1','user','one more thing',1790090000);").unwrap();
        drop(db);
        let (spool, _) = import_home(&dir);
        let w = write(&c, NAME, &spool).unwrap();
        assert_eq!((w.said_since, w.updated), (1, 1), "a chat said in since is said since");

        // a copy the archive keeps instead: an older read of what it holds
        let mut older = hermes::tests::spooled(&spool).into_iter().find(|s| s.id == "c0").unwrap();
        older.reader = 20;
        older.messages[0].attachments.clear();
        let w = write(&c, NAME, &spooled(vec![older])).unwrap();
        assert_eq!((w.said_since, w.set_aside, w.unchanged), (0, 1, 1), "the archive's copy kept, this one set aside");
    }

    /// Goal: a chat the archive refuses (its file past what a conversation
    /// holds, though read whole) drops none of its files: the one it named goes to the folder, and
    /// the counts say so. Invalid: counting it kept beside a chat never
    /// written.
    #[test]
    fn a_refused_chats_files_go_to_the_folder() {
        let dir = tempdir();
        let pdf = b"%PDF big chat".to_vec();
        let sum = blob::sha256_hex(&pdf);
        std::fs::create_dir_all(dir.join(format!("agent/attachments/{sum}"))).unwrap();
        std::fs::write(dir.join(format!("agent/attachments/{sum}/big.pdf")), &pdf).unwrap();
        std::fs::create_dir_all(dir.join("agent/hermes-home")).unwrap();
        hermes::tests::database(
            &dir.join("agent/hermes-home/state.db"),
            &format!(
                "INSERT INTO sessions VALUES ('big','finitechat',NULL,NULL,'m',NULL,NULL,1790000000,NULL,NULL,'Big',NULL,NULL);
                 INSERT INTO messages (session_id,role,content,timestamp) VALUES ('big','user','It is saved at: /data/agent/attachments/{sum}/big.pdf ' || hex(zeroblob({half})),1790000000);",
                half = session::SESSION_MAX_BYTES / 2
            ),
        );
        // budget for that one file alone: the refused chat's charge is given back
        let (spool, counted) = import_home_keeping(&dir, pdf.len() as u64);
        assert_eq!(spool.refused.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["big"], "the chat is refused");
        let all = hermes::tests::spooled(&spool);
        let folder: Vec<String> = all.iter().filter(|s| s.kind == Kind::Files).flat_map(|s| s.messages.iter().flat_map(|m| m.attachments.iter().map(|a| a.name.clone()))).collect();
        assert_eq!(folder, ["big.pdf"], "its file, in the folder");
        assert_eq!((counted.store, counted.kept, counted.beside_chats, counted.in_folder, counted.not_imported), (1, 1, 0, 1, 0), "{counted:?}");
    }

    fn picture(n: u8) -> (session::Attachment, Vec<u8>) {
        let png = format!("\u{89}PNG fake bytes {n}").into_bytes();
        (session::Attachment { name: format!("plot{n}.png"), media_type: "image/png".into(), size: png.len() as u64, sha256: blob::sha256_hex(&png), path: String::new() }, png)
    }

    fn holding(mut s: Session, a: &session::Attachment) -> Session {
        s.messages[0].attachments = vec![a.clone()];
        s
    }

    fn media_held(mock: &crate::mockcs::MockServer) -> Vec<String> {
        mock.paths(NAME, "main").into_iter().filter(|p| p.starts_with("media/")).collect()
    }

    /// Goal: only the files of conversations an import writes go up, and
    /// only theirs count toward the archive's bytes: never those of a
    /// conversation it refused, nor of a copy it set aside for a newer one
    /// (its own, or the archive's). Method: a chat with a picture; two
    /// copies of another, the older with a picture; a refused one with a
    /// picture; then an older copy of an archived conversation, with one.
    #[test]
    fn only_the_files_of_conversations_written_go_up() {
        let (mock, c) = archive();
        let [(p1, b1), (p2, b2), (p3, b3), (p4, b4)] = [picture(1), picture(2), picture(3), picture(4)];
        let mut spool = spooled(vec![
            holding(session("a", Kind::Chat, "2026-10-01T09:00:00Z", &["kept"]), &p1),
            holding(session("b", Kind::Chat, "2026-10-01T09:00:00Z", &["older"]), &p2),
            session("b", Kind::Chat, "2026-10-02T09:00:00Z", &["newer", "copy"]),
            holding(session("\u{1b}odd", Kind::Chat, "2026-10-01T09:00:00Z", &["refused"]), &p3),
        ]);
        for (a, bytes) in [(&p1, &b1), (&p2, &b2), (&p3, &b3)] {
            assert!(spool.add_media(a, bytes).unwrap());
        }
        let counted: u64 = spool.entries.values().map(|e| e.bytes + e.media).sum();
        assert_eq!(spool.bytes, counted, "the bytes counted are the kept conversations' and their files'");
        write(&c, NAME, &spool).unwrap();
        assert_eq!(media_held(&mock), [session::media_path(&p1.sha256, &p1.name)]);

        let mut older = spooled(vec![holding(session("b", Kind::Chat, "2026-10-01T09:00:00Z", &["older"]), &p4)]);
        older.add_media(&p4, &b4).unwrap();
        let w = write(&c, NAME, &older).unwrap();
        assert_eq!((w.updated, w.unchanged), (0, 1));
        assert_eq!(media_held(&mock).len(), 1, "an older copy's file stays out");
    }

    /// Goal: a read that holds more of a conversation's files than the one
    /// archived updates it, an older history never replaces a newer, and
    /// the same read again writes nothing. Method: a chat archived by the
    /// export's reader before files (10); the same, read by today's (11)
    /// with its picture's file missing; then with it found; then again;
    /// then an older copy holding it.
    #[test]
    fn a_read_with_more_of_its_files_updates_the_conversation() {
        let (mock, c) = archive();
        let (p, bytes) = picture(1);
        let at = "2026-10-01T09:00:00Z";
        let read_now = |s: Session| Session { reader: chats::READER, ..s };
        write(&c, NAME, &spooled(vec![session("a", Kind::Chat, at, &["look"])])).unwrap();
        let missing = write(&c, NAME, &spooled(vec![read_now(session("a", Kind::Chat, at, &["look"]))])).unwrap();
        assert_eq!(missing.updated, 1, "a better read replaces the one before");
        let mut found = spooled(vec![read_now(holding(session("a", Kind::Chat, at, &["look"]), &p))]);
        found.add_media(&p, &bytes).unwrap();
        let w = write(&c, NAME, &found).unwrap();
        assert_eq!(w.updated, 1, "a file found since updates it");
        let file: Session = serde_json::from_slice(&mock.file_at(NAME, "main", &session::session_path("hermes-a")).unwrap()).unwrap();
        assert_eq!(file.messages[0].attachments.len(), 1);
        assert_eq!(media_held(&mock), [session::media_path(&p.sha256, &p.name)]);

        let packs = mock.requests(NAME, "POST commit-pack");
        let mut again = spooled(vec![read_now(holding(session("a", Kind::Chat, at, &["look"]), &p))]);
        again.add_media(&p, &bytes).unwrap();
        assert_eq!(write(&c, NAME, &again).unwrap().unchanged, 1);
        assert_eq!(mock.requests(NAME, "POST commit-pack"), packs, "the same read again writes nothing");

        write(&c, NAME, &spooled(vec![read_now(session("a", Kind::Chat, "2026-10-03T09:00:00Z", &["look", "later"]))])).unwrap();
        let mut older = spooled(vec![read_now(holding(session("a", Kind::Chat, at, &["look"]), &p))]);
        older.add_media(&p, &bytes).unwrap();
        assert_eq!(write(&c, NAME, &older).unwrap().unchanged, 1, "an older history with more files never replaces a newer");
    }

    /// Goal: a conversation's file is indexed as it is stored, however the
    /// CLI that wrote it laid it out, so the next import reads it no more.
    /// Method: an archive holding a file laid out another way (compact) its
    /// indexes lack; an import; then another, counting the files read.
    #[test]
    fn a_file_is_indexed_as_it_is_stored() {
        let (mock, c) = archive();
        let left = || session("o", Kind::Chat, "2026-10-01T09:00:00Z", &["left"]);
        let compact = serde_json::to_vec(&left().normalized()).unwrap();
        assert_ne!(compact, file_of(left()));
        let path = session::session_path("hermes-o");
        mock.external_commit(NAME, "main", &[(path.as_str(), Some(&compact))], "another CLI's import");
        write(&c, NAME, &spooled(vec![])).unwrap();
        assert_eq!(index(&mock, Kind::Chat), [("hermes-o".to_string(), sha(&compact))]);
        let reads = mock.requests(NAME, "GET file");
        let again = write(&c, NAME, &spooled(vec![left()])).unwrap();
        assert_eq!((again.added, again.updated, again.unchanged), (0, 0, 1));
        assert_eq!(mock.requests(NAME, "GET file") - reads, 1, "the chats' index, and no conversation");
    }

    /// Goal: an import clears the spools imports left behind (killed, or
    /// interrupted) a day on, and no other. Method: a stale spool, a fresh
    /// one, and a stale folder not a spool.
    #[test]
    fn an_import_clears_the_spools_left_behind() {
        let tmp = tempdir();
        let old = std::time::SystemTime::now() - SPOOL_STALE - std::time::Duration::from_secs(60);
        let (stale, fresh, other) = (tmp.join(format!("{SPOOL_PREFIX}1-a")), tmp.join(format!("{SPOOL_PREFIX}2-b")), tmp.join("other"));
        for dir in [&stale, &fresh, &other] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join("hermes-a.json"), "{}").unwrap();
        }
        for dir in [&stale, &other] {
            std::fs::File::open(dir).unwrap().set_modified(old).unwrap();
        }
        clear_stale_spools(&tmp);
        assert!(!stale.exists() && fresh.exists() && other.exists());
    }

    /// Goal: an import leaves its archive's search holding each of its
    /// conversations as it is, and nothing else of the archive's: valid,
    /// replay, update, an index lost (repaired from the archive's own
    /// files), a conversation gone, and a host without search (skipped, the
    /// import standing). Method: the search fake behind the host's routes.
    #[test]
    fn an_import_puts_its_archives_search_right() {
        let (mock, c) = archive();
        let upserts = || mock.take_requests("").get("POST upsert").copied().unwrap_or(0);
        write(&c, NAME, &spooled(vec![session("a", Kind::Chat, "2026-10-01T09:00:00Z", &["hello", "hi"])])).unwrap();
        let skipped = search::sync(&c, NAME, &spooled(vec![]));
        assert!(matches!(&skipped, search::Searched::Skipped { why } if why.contains("no search")), "{skipped:?}");

        mock.enable_search(NAME);
        let spool = spooled(vec![session("a", Kind::Chat, "2026-10-01T09:00:00Z", &["hello", "hi"]), session("r", Kind::Cron, "2026-10-02T06:00:00Z", &["digest"])]);
        write(&c, NAME, &spool).unwrap();
        upserts();
        let s = search::sync(&c, NAME, &spool);
        assert!(matches!(s, search::Searched::Written { written: 2, unchanged: 0, unresolved: 0, .. }), "{s:?}");
        let held = |source: &str| mock.search_index(NAME, |ix| ix.sources.get(source).cloned()).flatten();
        let a = held("sessions/hermes-a.json").expect("a is searched");
        assert_eq!(a.revision, sha(&file_of(session("a", Kind::Chat, "2026-10-01T09:00:00Z", &["hello", "hi"]))));
        assert_eq!(a.sections[0].text, "Person: hello\nAgent: hi");
        assert_eq!(a.fields["kind"], "chat");
        assert_eq!(upserts(), 2);

        write(&c, NAME, &spool).unwrap();
        let again = search::sync(&c, NAME, &spooled(vec![]));
        assert!(matches!(again, search::Searched::Written { written: 0, unchanged: 2, .. }), "{again:?}");
        assert_eq!(upserts(), 0, "a replay writes nothing");

        let later = spooled(vec![session("a", Kind::Chat, "2026-10-03T09:00:00Z", &["hello", "hi", "and peas?"])]);
        write(&c, NAME, &later).unwrap();
        assert!(matches!(search::sync(&c, NAME, &later), search::Searched::Written { written: 1, unchanged: 1, .. }));
        assert_eq!(held("sessions/hermes-a.json").unwrap().sections.len(), 2);

        mock.search_index(NAME, |ix| ix.sources.clear());
        mock.external_commit(NAME, "main", &[(session::session_path("hermes-r").as_str(), None)], "a conversation removed");
        write(&c, NAME, &spooled(vec![])).unwrap();
        let other = fragment_fakes::search::Held { revision: "1".into(), title: None, at: None, fields: BTreeMap::new(), sections: vec![] };
        mock.search_index(NAME, |ix| {
            ix.sources.insert("sessions/hermes-gone.json".into(), other.clone());
            ix.sources.insert("notes/x.md".into(), other);
        });
        let repaired = search::sync(&c, NAME, &spooled(vec![]));
        assert!(matches!(repaired, search::Searched::Written { written: 1, unchanged: 0, .. }), "{repaired:?}");
        assert!(held("sessions/hermes-a.json").is_some(), "read again from the archive");
        assert!(held("sessions/hermes-gone.json").is_some() && held("notes/x.md").is_some(), "nothing deleted: the platform forgets a source when its file goes");
    }

    /// Goal (preview's embeddings rate limit): search's 429 with
    /// `retry_after_ms` is waited out, every writer holding to one time,
    /// and the import carries on: each conversation written, none refused,
    /// a refused write sent again. Method: the fake refuses the first two
    /// writes, 80 ms each.
    #[test]
    fn an_import_waits_out_searchs_rate_limit_and_carries_on() {
        let (mock, c) = archive();
        mock.enable_search(NAME);
        let spool = spooled((0..3).map(|i| session(&format!("r{i}"), Kind::Chat, "2026-10-01T09:00:00Z", &["hello", "hi"])).collect());
        write(&c, NAME, &spool).unwrap();
        mock.search_index(NAME, |ix| ix.rate_limited.extend([80, 80]));
        mock.take_requests("");
        let began = std::time::Instant::now();
        let s = search::sync(&c, NAME, &spool);
        let sent = mock.take_requests("").get("POST upsert").copied().unwrap_or(0);
        assert!(matches!(s, search::Searched::Written { written: 3, refused_count: 0, unresolved: 0, .. }), "{s:?}");
        assert_eq!(sent, 5, "each write refused for the limit is sent again, once");
        assert!(began.elapsed() >= std::time::Duration::from_millis(80), "the wait is waited: {:?}", began.elapsed());
        assert_eq!(mock.search_index(NAME, |ix| ix.sources.len()), Some(3));
    }

    /// Goal: a write refused for the rate limit `RATE_WAITS_MAX` times in a
    /// row is counted refused, saying why, and the import stands. Method:
    /// one conversation, the fake refusing every write, 1 ms each.
    #[test]
    fn a_write_rate_limited_past_its_waits_is_counted_refused() {
        let (mock, c) = archive();
        mock.enable_search(NAME);
        let spool = spooled(vec![session("r", Kind::Chat, "2026-10-01T09:00:00Z", &["hello"])]);
        write(&c, NAME, &spool).unwrap();
        mock.search_index(NAME, |ix| ix.rate_limited.extend(std::iter::repeat_n(1, search::RATE_WAITS_MAX + 1)));
        mock.take_requests("");
        let s = search::sync(&c, NAME, &spool);
        let sent = mock.take_requests("").get("POST upsert").copied().unwrap_or(0);
        assert!(matches!(&s, search::Searched::Written { written: 0, refused_count: 1, refused, .. } if refused[0].why.contains("rate limited")), "{s:?}");
        assert_eq!(sent as usize, search::RATE_WAITS_MAX + 1, "waited out RATE_WAITS_MAX times, then refused");
    }

    /// A search that is full (507) is sent no more: the import's writes
    /// stop there, and each conversation not written is counted refused.
    #[test]
    fn an_import_stops_writing_once_search_is_full() {
        let (mock, c) = archive();
        mock.enable_search(NAME);
        let spool = spooled((0..40).map(|i| session(&format!("c{i:02}"), Kind::Chat, "2026-10-01T09:00:00Z", &["hello", "hi"])).collect());
        write(&c, NAME, &spool).unwrap();
        mock.search_index(NAME, |ix| ix.chunks_max = Some(1));
        mock.take_requests("");
        let s = search::sync(&c, NAME, &spool);
        let sent = mock.take_requests("").get("POST upsert").copied().unwrap_or(0);
        assert!(matches!(&s, search::Searched::Written { written: 1, refused_count: 39, refused, .. } if refused[0].why.contains("at most 1")), "{s:?}");
        assert!(sent < 40, "writes stop once search is full: {sent} of 40 sent");
    }

    /// Goal (FIN-296): an older CLI importing into an archive a newer one
    /// wrote keeps the newer kind's conversation and its index as written,
    /// trusting that index as it does its own (its file not read again,
    /// and not again on a replay); a newer kind's file its index lacks is
    /// listed in that kind's own index; a file whose kind is no kind's name
    /// is left out, said, the import standing. Method: the archive seeded
    /// as a newer CLI leaves it (a `heartbeat` conversation, its index's
    /// entry titled apart from its file's so a read of the file shows),
    /// then imports of chats.
    #[test]
    fn an_older_cli_keeps_a_newer_kinds_conversations() {
        let (mock, c) = archive();
        let hb = Kind::Other("heartbeat".into());
        let beat = Session { kind: hb.clone(), ..session("beat", Kind::Chat, "2026-10-01T09:00:00Z", &["ping"]) };
        let (mut listed, bytes) = beat.normalized().filed().unwrap();
        listed.title = "as the newer CLI's index lists it".into();
        let hb_index = session::index_path(&hb);
        // its entry names the commit its file was written in
        listed.commit = Some(mock.external_commit(NAME, "main", &[(session::session_path(&listed.key).as_str(), Some(&bytes))], "a newer CLI's import"));
        let seeded = Index::of(hb.clone(), &BTreeMap::from([(listed.key.clone(), listed.clone())])).file();
        mock.external_commit(NAME, "main", &[(hb_index.as_str(), Some(&seeded))], "its indexes");
        let spool = spooled(vec![session("a", Kind::Chat, "2026-10-02T09:00:00Z", &["hello"])]);
        let w = write(&c, NAME, &spool).unwrap();
        assert_eq!(w.added, 1);
        assert_eq!(w.entries.get(&listed.key), Some(&listed), "kept as its index lists it: its file not read again");
        assert_eq!(mock.file_at(NAME, "main", &hb_index), Some(seeded.clone()), "its index left as the newer CLI wrote it");
        assert_eq!(keys(&mock, Kind::Chat), ["hermes-a"]);
        let replay = write(&c, NAME, &spool).unwrap();
        assert_eq!((replay.added, replay.updated, replay.unchanged), (0, 0, 1), "the same again writes nothing");
        assert_eq!(replay.entries.get(&listed.key), Some(&listed));

        // a newer kind's file its index lacks (a newer import cut off before
        // its indexes): read, and listed in its own kind's index
        let fresh = Session { kind: hb.clone(), ..session("beat2", Kind::Chat, "2026-10-03T09:00:00Z", &["pong"]) };
        let (fresh_entry, fresh_bytes) = fresh.normalized().filed().unwrap();
        mock.external_commit(NAME, "main", &[(session::session_path(&fresh_entry.key).as_str(), Some(&fresh_bytes))], "a newer import cut off before its indexes");
        let w = write(&c, NAME, &spooled(vec![])).unwrap();
        assert_eq!(w.entries.get(&fresh_entry.key).map(|e| Entry { commit: None, ..e.clone() }), Some(fresh_entry.clone()));
        let listed_now: Index = serde_json::from_slice(&mock.file_at(NAME, "main", &hb_index).unwrap()).unwrap();
        assert_eq!(listed_now.sessions.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(), [fresh_entry.key.as_str(), listed.key.as_str()], "both, newest first, in their kind's index");

        // a file whose kind is no kind's name: left out, the import standing
        let mut bad: serde_json::Value = serde_json::from_slice(&file_of(session("odd", Kind::Chat, "2026-10-04T09:00:00Z", &["?"]))).unwrap();
        bad["kind"] = serde_json::json!("Heart Beat");
        let bad = bad.to_string();
        mock.external_commit(NAME, "main", &[(session::session_path("hermes-odd").as_str(), Some(bad.as_bytes()))], "a file no CLI wrote");
        let w = write(&c, NAME, &spooled(vec![])).unwrap();
        assert!(!w.entries.contains_key("hermes-odd"), "no kind's name: not listed");
        assert!(mock.file_at(NAME, "main", "index/Heart Beat.json").is_none());
    }

    /// Goal: an import that pauses between its writes and its search, while
    /// another writes after it and puts search right, undoes nothing of the
    /// other's search: no older copy written back over a newer one, no
    /// conversation the other added removed. Method: import A writes `a`
    /// and pauses; B writes a newer `a` and a new `b`, then its search; A's
    /// search then.
    #[test]
    fn an_import_overtaken_undoes_nothing_of_a_later_ones_search() {
        let (mock, c) = archive();
        mock.enable_search(NAME);
        let first = || session("a", Kind::Chat, "2026-10-01T09:00:00Z", &["hello"]);
        let newer = || session("a", Kind::Chat, "2026-10-03T09:00:00Z", &["hello", "and peas?"]);
        let added = || session("b", Kind::Chat, "2026-10-03T10:00:00Z", &["beans"]);
        let held = |source: &str| mock.search_index(NAME, |ix| ix.sources.get(source).map(|h| h.revision.clone())).flatten();
        let a_spool = spooled(vec![first()]);
        write(&c, NAME, &a_spool).unwrap();
        let b_spool = spooled(vec![newer(), added()]);
        write(&c, NAME, &b_spool).unwrap();
        search::sync(&c, NAME, &b_spool);
        let resumed = search::sync(&c, NAME, &a_spool);
        assert_eq!(held("sessions/hermes-a.json"), Some(sha(&file_of(newer()))), "no older copy written back: {resumed:?}");
        assert_eq!(held("sessions/hermes-b.json"), Some(sha(&file_of(added()))), "no conversation the other added removed: {resumed:?}");
    }

    /// Goal: a conversation another import wrote to search between this
    /// one's reading search and writing it is left as the other wrote it:
    /// this one's write names the revision it read (`replaces`), and is
    /// refused, overtaken (`sync` reads anew then). Method: search read holding `a`'s
    /// first copy; another import's newer copy written to the archive and
    /// search since; this import's write of the first copy then.
    #[test]
    fn a_write_overtaken_leaves_the_others_as_it_wrote_it() {
        let (mock, c) = archive();
        mock.enable_search(NAME);
        let first = || session("a", Kind::Chat, "2026-10-01T09:00:00Z", &["hello"]);
        let newer = || session("a", Kind::Chat, "2026-10-03T09:00:00Z", &["hello", "and peas?"]);
        let spool = spooled(vec![first()]);
        write(&c, NAME, &spool).unwrap();
        search::sync(&c, NAME, &spool);
        let read = sha(&file_of(first()));
        let other = spooled(vec![newer()]);
        write(&c, NAME, &other).unwrap();
        search::sync(&c, NAME, &other);
        let storage = CodeStorage::connect(&c, NAME, Wants::Write).unwrap();
        let head = storage.branch_head(MAIN).unwrap().unwrap();
        let entry = spool.entries["hermes-a"].clone();
        let wrote = search::write_one(&c, NAME, &spool, &storage, &Blobs::new(&c, NAME), &head, "hermes-a", &entry, &read).unwrap();
        assert_eq!(wrote, search::Wrote::Overtaken);
        let now = mock.search_index(NAME, |ix| ix.sources["sessions/hermes-a.json"].revision.clone()).unwrap();
        assert_eq!(now, sha(&file_of(newer())), "the other's write stands");
    }

    /// Goal (#774's review): whichever of two imports' writes to search
    /// lands first, search ends holding the archive's copy, the newer: for
    /// a conversation search held no copy of, and for one it held an older
    /// copy of. Method: import A holds `a`'s older copy, B its newer, which
    /// B commits after A read the archive. Older first: B's search, A's
    /// write of the older copy landing just ahead of B's write (B
    /// overtaken, then reading anew). Newer first: A's search, B's commit
    /// and write landing just ahead of A's write (A overtaken, then finding
    /// search as the archive is).
    #[test]
    fn search_ends_as_the_archive_whichever_imports_write_lands_first() {
        let path = session::session_path("hermes-a");
        let first = || session("a", Kind::Chat, "2026-10-01T09:00:00Z", &["hello"]);
        let older = || session("a", Kind::Chat, "2026-10-02T09:00:00Z", &["hello", "beans?"]);
        let newer = || session("a", Kind::Chat, "2026-10-03T09:00:00Z", &["hello", "beans?", "and peas?"]);
        let written = |s: Session| (path.clone(), fragment_fakes::search::Held { revision: sha(&file_of(s)), title: None, at: None, fields: BTreeMap::new(), sections: vec![] });
        for held_before in [false, true] {
            for older_first in [true, false] {
                let case = format!("search held a copy before: {held_before}; the older write first: {older_first}");
                let (mock, c) = archive();
                mock.enable_search(NAME);
                if held_before {
                    let spool = spooled(vec![first()]);
                    write(&c, NAME, &spool).unwrap();
                    search::sync(&c, NAME, &spool);
                }
                let a_spool = spooled(vec![older()]);
                write(&c, NAME, &a_spool).unwrap();
                let s = if older_first {
                    let b_spool = spooled(vec![newer()]);
                    write(&c, NAME, &b_spool).unwrap();
                    mock.land_before_upserts(NAME, vec![fragment_fakes::codestorage::Ahead { commit: vec![], source: Some(written(older())) }]);
                    search::sync(&c, NAME, &b_spool)
                } else {
                    let b = fragment_fakes::codestorage::Ahead { commit: vec![(path.clone(), Some(file_of(newer())))], source: Some(written(newer())) };
                    mock.land_before_upserts(NAME, vec![b]);
                    search::sync(&c, NAME, &a_spool)
                };
                let now = mock.search_index(NAME, |ix| ix.sources.get(&path).map(|h| h.revision.clone())).flatten();
                assert_eq!(now, Some(sha(&file_of(newer()))), "{case}: {s:?}");
                assert!(matches!(s, search::Searched::Written { unresolved: 0, .. }), "{case}: {s:?}");
            }
        }
    }

    /// Goal: an import whose write is overtaken at every pass stops after
    /// `PASSES_MAX` of them and says so, its other work standing. Method:
    /// another writer's write of the conversation lands just ahead of each
    /// of this one's.
    #[test]
    fn a_write_overtaken_every_pass_stops_and_is_said_unresolved() {
        let (mock, c) = archive();
        mock.enable_search(NAME);
        let spool = spooled(vec![session("a", Kind::Chat, "2026-10-01T09:00:00Z", &["hello"])]);
        write(&c, NAME, &spool).unwrap();
        let other = |n: usize| fragment_fakes::codestorage::Ahead {
            commit: vec![],
            source: Some((session::session_path("hermes-a"), fragment_fakes::search::Held { revision: format!("other-{n}"), title: None, at: None, fields: BTreeMap::new(), sections: vec![] })),
        };
        mock.land_before_upserts(NAME, (0..search::PASSES_MAX + 1).map(other).collect());
        mock.take_requests("");
        let s = search::sync(&c, NAME, &spool);
        let sent = mock.take_requests("").get("POST upsert").copied().unwrap_or(0);
        assert!(matches!(s, search::Searched::Written { written: 0, unresolved: 1, refused_count: 0, .. }), "{s:?}");
        assert_eq!(sent as usize, search::PASSES_MAX, "one write a pass, and no pass more");
    }

    /// Goal: a newer copy of a conversation replaces the one held, and an
    /// older copy never does. Method: a chat, then it later with a reply
    /// more, then the first copy again.
    #[test]
    fn only_a_newer_copy_replaces_a_conversation() {
        let (mock, c) = archive();
        let first = || session("a", Kind::Chat, "2026-10-01T09:00:00Z", &["hello"]);
        let later = session("a", Kind::Chat, "2026-10-02T09:00:00Z", &["hello", "hi there"]);
        write(&c, NAME, &spooled(vec![first()])).unwrap();
        assert_eq!(write(&c, NAME, &spooled(vec![later.clone()])).unwrap().updated, 1);
        let back = write(&c, NAME, &spooled(vec![first()])).unwrap();
        assert_eq!((back.updated, back.unchanged), (0, 1));
        assert_eq!(mock.file_at(NAME, "main", &session::session_path("hermes-a")), Some(file_of(later)));
    }

    /// Goal: a path names a store, or says what it should be. Invalid: a
    /// folder with neither.
    #[test]
    fn a_path_names_a_store_or_says_what_to_name() {
        let dir = tempdir();
        let e = source(None, &dir, None).err().map(|e| format!("{e:#}")).unwrap_or_default();
        assert!(e.contains("name the old Finite's export, Hermes' state.db, or a Hermes home"), "{e}");
        hermes::tests::database(&dir.join("state.db"), "");
        assert!(matches!(source(None, &dir, None), Ok(Source::Hermes(p)) if p == dir.join("state.db")));
        assert!(matches!(source(None, &dir.join("state.db"), None), Ok(Source::Hermes(_))));
        chats::tests::export(&dir);
        assert!(matches!(source(None, &dir, None), Ok(Source::Export(p)) if p == *dir), "an export's chats/ wins over a state.db beside it");
    }

    /// Goal: a home's zip (a stage) reads as the folder it was: its Hermes
    /// database copied out of it into a scratch folder that goes after the
    /// read; through a layout, at the layout's path. Invalid: a zip with no
    /// database where its layout says.
    #[test]
    fn a_homes_zip_reads_as_its_folder() {
        let dir = tempdir();
        let home = dir.join("home");
        std::fs::create_dir_all(&home).unwrap();
        rusqlite::Connection::open(home.join("state.db")).unwrap().execute_batch(&format!("PRAGMA foreign_keys = OFF;\n{}", include_str!("hermes-v0.21.7.sql"))).unwrap();
        let db = std::fs::read(home.join("state.db")).unwrap();
        let spool_of = |path: &Path, layout: Option<&str>| {
            let mut spool = Spool::new(BTreeSet::new()).unwrap();
            read(source(None, path, layout).unwrap(), &mut spool, fragment_proto::limits::BLOB_MAX_BYTES, None, files::KEPT_MAX_BYTES).unwrap();
            // the copies out of a zip were made in the import's own folder,
            // and are gone from it: read by its path, never counted among
            // what other tests make
            let left: Vec<_> = std::fs::read_dir(&spool.dir).unwrap().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && e.file_name() != "media").map(|e| e.path()).collect();
            assert!(left.is_empty(), "the copies out of the zip are gone: {left:?}");
            hermes::tests::spooled(&spool)
        };
        let from_folder = spool_of(&home.join("state.db"), None);
        assert!(from_folder.len() >= 6, "the fixture's conversations: {}", from_folder.len());
        let bare = dir.join("bare.zip");
        crate::home::source::tests::zip_of(&bare, &[("state.db", &db), ("SOUL.md", b"me")]);
        let staged = dir.join("stage.zip");
        crate::home::source::tests::zip_of(&staged, &[("workspace/notes.md", b"n"), ("agent/hermes-home/state.db", &db)]);
        let layout = dir.join("layout.json");
        std::fs::write(&layout, r#"{"format":"fragment-home-layout/1","name":"x","hermes_home":"agent/hermes-home"}"#).unwrap();
        assert_eq!(spool_of(&bare, None), from_folder, "a bare Hermes home's zip");
        assert_eq!(spool_of(&staged, Some(layout.to_str().unwrap())), from_folder, "a stage, through its layout");
        assert_eq!(spool_of(&dir.join("home"), Some("hermes")), from_folder, "a folder named with a layout");
        let e = source(None, &staged, None).err().map(|e| format!("{e:#}")).unwrap_or_default();
        assert!(e.contains("holds no state.db: name the home's layout"), "{e}");
    }

    /// Goal: on a platform computer, a zip of its own Hermes home (a backup
    /// of it, kept in its home) is refused as its own database is; another
    /// agent's zip, kept in the same place, reads. Method: a computer's
    /// root with a profile's database, and two zips in that profile.
    #[test]
    fn a_zip_of_its_own_home_is_refused() {
        let root = tempdir();
        let mine = root.join("profiles/juniper");
        std::fs::create_dir_all(&mine).unwrap();
        let row = |id: &str| format!("INSERT INTO sessions VALUES ('{id}','cli',NULL,NULL,'m',NULL,NULL,100,200,NULL,'T',NULL,NULL); INSERT INTO messages (session_id, role, content, timestamp) VALUES ('{id}','user','hi',100);");
        hermes::tests::database(&mine.join("state.db"), &row("own-1"));
        let other = root.join("other.db");
        hermes::tests::database(&other, &row("theirs-1"));
        let (own_zip, their_zip) = (mine.join("backup.zip"), mine.join("old-agent.zip"));
        crate::home::source::tests::zip_of(&own_zip, &[("state.db", &std::fs::read(mine.join("state.db")).unwrap())]);
        crate::home::source::tests::zip_of(&their_zip, &[("state.db", &std::fs::read(&other).unwrap())]);
        let read_as_agent = |zip: &Path| {
            let mut spool = Spool::new(BTreeSet::new()).unwrap();
            read(source(None, zip, None).unwrap(), &mut spool, fragment_proto::limits::BLOB_MAX_BYTES, Some(&mine), files::KEPT_MAX_BYTES).map(|_| spool.entries.len())
        };
        let e = read_as_agent(&own_zip).map_err(|e| format!("{e:#}")).unwrap_err();
        assert!(e.contains("this computer's own conversations"), "{e}");
        assert_eq!(read_as_agent(&their_zip).unwrap(), 1, "another agent's, in the same place, reads");
    }

    /// Goal: a database's sidecar the home skips (a layout naming it a
    /// secret) is not read: SQLite reads a WAL beside a database by
    /// itself, so the database it opens is a copy beside what the source
    /// still lists, a folder's as a zip's. Method: a folder home whose
    /// database holds one conversation in its file and one only in its
    /// live WAL, the layout skipping the WAL.
    #[test]
    fn a_skipped_wal_is_not_read() {
        let dir = tempdir();
        let home = dir.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let row = |id: &str| format!("INSERT INTO sessions VALUES ('{id}','cli',NULL,NULL,'m',NULL,NULL,100,200,NULL,'T',NULL,NULL); INSERT INTO messages (session_id, role, content, timestamp) VALUES ('{id}','user','hi',100);");
        hermes::tests::database(&home.join("state.db"), &row("in-file"));
        // a writer holds the WAL open, its row not checkpointed into the file
        let writer = rusqlite::Connection::open(home.join("state.db")).unwrap();
        writer.pragma_update(None, "journal_mode", "WAL").unwrap();
        writer.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
        writer.execute_batch(&row("in-wal")).unwrap();
        assert!(home.join("state.db-wal").is_file());
        let layout = dir.join("layout.json");
        std::fs::write(&layout, r#"{"format":"fragment-home-layout/1","name":"x","hermes_home":".","secret":["state.db-wal"]}"#).unwrap();
        let mut spool = Spool::new(BTreeSet::new()).unwrap();
        read(source(None, &home, Some(layout.to_str().unwrap())).unwrap(), &mut spool, fragment_proto::limits::BLOB_MAX_BYTES, None, files::KEPT_MAX_BYTES).unwrap();
        let ids: Vec<String> = hermes::tests::spooled(&spool).into_iter().map(|s| s.id).collect();
        assert_eq!(ids, ["in-file"], "the skipped WAL's conversation is not read");
        drop(writer);
    }

    /// Goal: a spool holds what an import read within an archive's limits,
    /// the newer of two copies of one, refusing the rest as it reads.
    /// Method: two copies of one, an id that is no id (said escaped), and a
    /// kind not asked for.
    #[test]
    fn a_spool_keeps_the_newer_copy_and_says_what_it_refuses() {
        let mut spool = Spool::new(BTreeSet::from([Kind::Chat])).unwrap();
        spool.add(session("a", Kind::Chat, "2026-10-02T09:00:00Z", &["later"])).unwrap();
        spool.add(session("a", Kind::Chat, "2026-10-01T09:00:00Z", &["earlier"])).unwrap();
        spool.add(session("run", Kind::Cron, "2026-10-01T09:00:00Z", &["not asked"])).unwrap();
        spool.add(session(&format!("\u{1b}[31m{}", "x".repeat(300)), Kind::Chat, "2026-10-01T09:00:00Z", &["odd"])).unwrap();
        assert_eq!(spool.entries.keys().collect::<Vec<_>>(), ["hermes-a"]);
        assert_eq!(std::fs::read(spool.path("hermes-a")).unwrap(), file_of(session("a", Kind::Chat, "2026-10-02T09:00:00Z", &["later"])));
        assert_eq!(spool.refused.len(), 1);
        let said = &spool.refused[0].id;
        assert!(said.starts_with("\\u{1b}[31m") && said.ends_with('…') && said.chars().count() < 100, "{said}");
        let dir = spool.dir.clone();
        drop(spool);
        assert!(!dir.exists(), "its folder goes with it");
    }

    /// Goal (FIN-758): `store_part_bytes` chooses the exact same part size
    /// for an agent and a person on the same deployment (default, lower custom
    /// zone limit, higher custom zone limit), and refuses before writing when
    /// an older platform omits `storePartBytes` (including below-default person
    /// limits like 20 MB) or reports an invalid/inconsistent size.
    #[test]
    fn store_part_bytes_is_identical_across_agent_and_person() {
        use fragment_proto::{limits, UploadLimits};
        let list = |l| FragmentList { fragments: vec![], limits: l };
        let default = limits::UPLOAD_MAX_BYTES_DEFAULT;
        let blob = limits::BLOB_MAX_BYTES;
        let custom_low = default / 5; // 20 MB
        let custom_high = blob;

        // Current platform: default zone limit
        let person = list(Some(UploadLimits { upload_max_bytes: default, files_per_message: 8, store_part_bytes: Some(default) }));
        let agent = list(Some(UploadLimits { upload_max_bytes: blob, files_per_message: 8, store_part_bytes: Some(default) }));
        assert_eq!(store_part_bytes(&person, false).unwrap(), default);
        assert_eq!(store_part_bytes(&agent, true).unwrap(), default);

        // Current platform: custom lower zone limit (e.g. 20 MB or e2e's 16 MB)
        let person_low = list(Some(UploadLimits { upload_max_bytes: custom_low, files_per_message: 8, store_part_bytes: Some(custom_low) }));
        let agent_low = list(Some(UploadLimits { upload_max_bytes: blob, files_per_message: 8, store_part_bytes: Some(custom_low) }));
        assert_eq!(store_part_bytes(&person_low, false).unwrap(), custom_low);
        assert_eq!(store_part_bytes(&agent_low, true).unwrap(), custom_low);

        // Current platform: custom higher zone limit (e.g. Enterprise) still capped at default
        let person_high = list(Some(UploadLimits { upload_max_bytes: custom_high, files_per_message: 8, store_part_bytes: Some(default) }));
        let agent_high = list(Some(UploadLimits { upload_max_bytes: blob, files_per_message: 8, store_part_bytes: Some(default) }));
        assert_eq!(store_part_bytes(&person_high, false).unwrap(), default);
        assert_eq!(store_part_bytes(&agent_high, true).unwrap(), default);

        // Older platform with below-default person limit (20 MB) and no storePartBytes:
        // both callers refuse with an actionable diagnostic rather than disagreeing.
        let old_person_low = list(Some(UploadLimits { upload_max_bytes: custom_low, files_per_message: 8, store_part_bytes: None }));
        let old_agent = list(Some(UploadLimits { upload_max_bytes: blob, files_per_message: 8, store_part_bytes: None }));
        let err_p = format!("{:#}", store_part_bytes(&old_person_low, false).unwrap_err());
        let err_a = format!("{:#}", store_part_bytes(&old_agent, true).unwrap_err());
        assert!(err_p.contains("storePartBytes") && err_p.contains("nothing was written"), "{err_p}");
        assert!(err_a.contains("storePartBytes") && err_a.contains("nothing was written"), "{err_a}");

        // Even older platform: no limits field at all -> refused
        let bare = list(None);
        assert!(store_part_bytes(&bare, false).is_err());
        assert!(store_part_bytes(&bare, true).is_err());

        // Invalid or inconsistent storePartBytes (0 or > caller_max) -> refused
        let zero = list(Some(UploadLimits { upload_max_bytes: custom_low, files_per_message: 8, store_part_bytes: Some(0) }));
        assert!(store_part_bytes(&zero, false).is_err());
        let over = list(Some(UploadLimits { upload_max_bytes: custom_low, files_per_message: 8, store_part_bytes: Some(blob) }));
        let err_over = format!("{:#}", store_part_bytes(&over, false).unwrap_err());
        assert!(err_over.contains("larger than your upload limit") && err_over.contains("nothing was written"), "{err_over}");
    }
}
