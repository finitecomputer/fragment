//! The files an agent's home kept from its chats, each filed with the
//! conversation that names it (FIN-789, FIN-790).
//!
//! **What names a file.** Hermes wrote each file's old path into the
//! messages. A person's file is named as their chat client saved it,
//! `…/attachments/<sha256>/<name>`, in the note Hermes added to their
//! words ("It is saved at: …"). A file the agent sent is a `MEDIA:<path>`
//! tag in its reply, which Hermes cut from what it showed, sending the file
//! in its place (`media_tags`). A path is found in the home by its tail
//! (`find`): the old machine's root (`/data`) is no part of the home.
//!
//! **What a name finds.** The chat client's store, the folder
//! `attachments/` beside the Hermes home (`FINITE_HOME/attachments`, as
//! `HERMES_HOME` is `FINITE_HOME/hermes-home`), keeps every file a chat
//! sent or got, at `<the SHA-256 of its bytes>/<its name, sanitized>`: the
//! bytes as they went. A sent file's tag names the agent's own copy
//! (`workspace/…`), which may have changed since. Its store copy is the one
//! whose SHA-256 is that copy's; else the one of its name saved nearest the
//! reply (within `SENT_WINDOW_SECS`); else the home's copy itself. Found
//! nowhere, the message says the file did not come over
//! (`FileLeft::NOT_MOVED`), in place of its path.
//!
//! **Nothing is dropped.** The store's files that no message names are a
//! conversation of kind `files`, "Files from your old agent", a file a
//! message (`folder`). A file past the platform's upload limit, or past
//! what an import keeps in all (`KEPT_MAX_BYTES`), is said, not kept
//! (`FileLeft::TOO_LARGE`): a move keeps it with the rest of the old
//! home's files. What a home held and where each went is counted
//! (`Counted`), so an import is checked against the old disk by count.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use anyhow::Result;
use fragment_core::blob;
use fragment_core::session::{self, Attachment, FileLeft, Kind, Message, Session};
use serde::Serialize;

use super::Spool;
use crate::home::source::{Entry, Source};

/// The bytes of files one import keeps in all, each conversation's counted
/// as the archive counts them: half an archive. An import that passes the
/// archive's limits with them is made again keeping none (`session::run`),
/// so files never cost a person their chats.
pub const KEPT_MAX_BYTES: u64 = session::ARCHIVE_MAX_BYTES / 2;
/// The words of a tag's path with spaces tried, at most, and their bytes:
/// a long line of prose after a tag is never searched word by word.
const PATH_WORDS_MAX: usize = 16;
const PATH_BYTES_MAX: usize = 1024;
/// An old path's parts a tail is looked up by, at most: the home's own
/// paths are this deep at most, so a longer one is matched by its last.
const TAIL_PARTS_MAX: usize = 32;
/// The agent's own copy of a file it sent (not the store's), kept beside
/// its chat, at most: a larger one stays with the old home's files.
const OWN_COPY_MAX_BYTES: u64 = 32 * 1024 * 1024;
/// How far from a reply's time its sent file's store copy was saved, at
/// most, to be found by its name alone.
const SENT_WINDOW_SECS: i64 = 15 * 60;
/// The store's files one folder conversation holds, at most: past it, the
/// next holds the rest (a conversation's file is at most 8 MiB).
const FOLDER_FILES_MAX: usize = 5_000;
/// The folder's title.
pub const FOLDER_TITLE: &str = "Files from your old agent";

/// Where a home's chat files went. Each of the store's files (`store`) is
/// kept (`kept`: beside a chat, `beside_chats`, or in the folder,
/// `in_folder`), said and not kept (`left`: too large, or empty), or named
/// only by conversations this import leaves out (`not_imported`, by
/// `--kind`): `store == kept + left + not_imported`. `unread`: the store's
/// files whose names say they may hold a secret, which nothing reads. A
/// sent file found only as the agent's own copy is kept beside its chat
/// (`own_copies`); one found nowhere is said (`not_moved`).
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct Counted {
    pub store: usize,
    pub unread: usize,
    pub kept: usize,
    pub beside_chats: usize,
    pub in_folder: usize,
    pub left: usize,
    pub not_imported: usize,
    pub own_copies: usize,
    pub not_moved: usize,
}

/// A file a message names, as its text says it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Named {
    /// The old path, as written.
    path: String,
    /// The text a `MEDIA:` tag takes, which Hermes never showed: cut.
    cut: Option<std::ops::Range<usize>>,
}

/// What one conversation's files came to, counted only once the import
/// files it (`HomeFiles::settle`): a conversation refused keeps none.
#[derive(Default)]
struct Pending {
    /// The bytes it kept, charged to `kept_bytes`: given back if refused.
    bytes: u64,
    /// The store's files it named that nothing else named before.
    named: BTreeSet<String>,
    beside: BTreeSet<String>,
    left: BTreeSet<String>,
    own_copies: usize,
    not_moved: usize,
}

/// What a file found in the home becomes.
enum Kept {
    File(Attachment),
    Left(&'static str),
}

/// A home's chat files, filed as its conversations are read.
pub struct HomeFiles<'a> {
    src: &'a Source,
    /// The store's folder, `/`-ended: `agent/attachments/`.
    store: Option<String>,
    /// The store's files by their name.
    by_name: HashMap<&'a str, Vec<&'a Entry>>,
    /// One file's bytes an import sends, at most (the platform's limit, and
    /// a blob's), and all the files' it keeps (`KEPT_MAX_BYTES`, or none).
    file_max: u64,
    kept_max: u64,
    /// The bytes kept so far, each conversation's counted.
    kept_bytes: u64,
    /// The files kept, by path: read once, however many name them.
    read: HashMap<String, Kept>,
    /// The store's files some message names.
    named: BTreeSet<String>,
    /// The store's files kept beside a chat, and those a chat said it left:
    /// counted once the archive files that chat (`settle`), the last
    /// conversation's held till then.
    beside: BTreeSet<String>,
    left_beside: BTreeSet<String>,
    pending: Pending,
    /// The folder conversation's id: one a home.
    folder_id: String,
    pub counted: Counted,
}

impl<'a> HomeFiles<'a> {
    /// The files of `src`, whose Hermes database is `db` (its path in the
    /// home): the store is `attachments/` beside its Hermes home. The
    /// folder is named for the old agent when `src` is a move's stage
    /// (else for its home: `set_home`), so two old agents' folders are two.
    /// `file_max`: one file's most; `kept_max`: all the files' (none, for an
    /// import made again within the archive's limits).
    pub fn new(src: &'a Source, db: &str, file_max: u64, kept_max: u64) -> HomeFiles<'a> {
        let hermes_home = db.rsplit_once('/').map(|(home, _)| home);
        let store = hermes_home.map(|home| match home.rsplit_once('/') {
            Some((parent, _)) => format!("{parent}/attachments/"),
            None => "attachments/".to_string(),
        });
        let mut by_name: HashMap<&str, Vec<&Entry>> = HashMap::new();
        let mut counted = Counted::default();
        if let Some(store) = &store {
            for e in src.under(store) {
                by_name.entry(e.path.rsplit('/').next().unwrap_or(&e.path)).or_default().push(e);
                counted.store += 1;
            }
            counted.unread = src.skipped.iter().filter(|e| e.path.starts_with(store.as_str())).count();
        }
        // named for the old agent of a stage; else, until `set_home` names
        // it for the home's first conversation, for its store's files
        let old = src.stage_id().and_then(|s| s.split('.').next()).filter(|o| !o.is_empty());
        let listed: Vec<&str> = store.as_deref().map(|s| src.under(s).map(|e| e.path.as_str()).collect()).unwrap_or_default();
        let folder_id = old.map_or_else(|| format!("files-{}", &blob::sha256_hex(listed.join("\n").as_bytes())[..12]), |o| format!("files-{o}"));
        let file_max = file_max.min(fragment_proto::limits::BLOB_MAX_BYTES);
        HomeFiles { src, store, by_name, file_max, kept_max, kept_bytes: 0, read: HashMap::new(), named: BTreeSet::new(), beside: BTreeSet::new(), left_beside: BTreeSet::new(), pending: Pending::default(), folder_id, counted }
    }

    /// The home, by its first conversation's id (Hermes never reuses one):
    /// the folder of a home that is no move's stage is named for it.
    pub fn set_home(&mut self, first_session: &str) {
        if self.src.stage_id().is_none() {
            self.folder_id = format!("files-{}", &blob::sha256_hex(first_session.as_bytes())[..12]);
        }
    }

    fn in_store(&self, e: &Entry) -> bool {
        self.store.as_deref().is_some_and(|s| e.path.starts_with(s))
    }

    /// The home's file an old absolute path names: the longest tail of it,
    /// two parts or more, that the home holds (`/data/workspace/a.docx` is
    /// `workspace/a.docx`). A path through `..` names none.
    fn find(&self, path: &str) -> Option<&'a Entry> {
        let path = path.strip_prefix("~/").unwrap_or(path);
        let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
        if parts.contains(&"..") || path.len() > 4 * PATH_BYTES_MAX {
            return None;
        }
        let parts = &parts[parts.len().saturating_sub(TAIL_PARTS_MAX)..];
        (0..parts.len().saturating_sub(1)).find_map(|i| self.src.get(&parts[i..].join("/")))
    }

    /// The SHA-256 its store folder names a store file by.
    fn folder_sum(e: &Entry) -> Option<&str> {
        let mut back = e.path.rsplit('/');
        back.next();
        back.next().filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
    }

    /// A file of the home kept for a conversation: its bytes read and
    /// spooled once, counted toward `KEPT_MAX_BYTES` each time a
    /// conversation keeps it (as the archive counts it); `max` the most it
    /// may be.
    fn keep(&mut self, e: &'a Entry, spool: &mut Spool, max: u64) -> Result<Kept> {
        let left = |why| Ok(Kept::Left(why));
        if e.size == 0 {
            return left(FileLeft::EMPTY);
        }
        if e.size > max.min(self.file_max) || self.kept_bytes + e.size > self.kept_max {
            return left(FileLeft::TOO_LARGE);
        }
        if let Some(Kept::File(a)) = self.read.get(&e.path) {
            let a = a.clone();
            self.kept_bytes += a.size;
            return Ok(Kept::File(a));
        }
        let name = bounded_name(e.path.rsplit('/').next().unwrap_or(&e.path));
        let mut a = Attachment { media_type: media_type(&name), name, size: e.size, sha256: "0".repeat(64), path: String::new() };
        // what the archive would drop (`Attachment::valid`) is said, never counted kept
        if !a.valid() {
            return left(FileLeft::TOO_LARGE);
        }
        let bytes = self.src.read_max(&e.path, e.size)?;
        a.sha256 = blob::sha256_hex(&bytes);
        spool.add_media(&a, &bytes)?;
        self.kept_bytes += a.size;
        self.read.insert(e.path.clone(), Kept::File(a.clone()));
        Ok(Kept::File(a))
    }

    /// The SHA-256 of a home file's bytes, when it may be read.
    fn sum(&mut self, e: &'a Entry) -> Result<Option<String>> {
        if let Some(Kept::File(a)) = self.read.get(&e.path) {
            return Ok(Some(a.sha256.clone()));
        }
        if e.size > self.file_max {
            return Ok(None);
        }
        Ok(Some(blob::sha256_hex(&self.src.read_max(&e.path, e.size)?)))
    }

    /// The file a `MEDIA:` tag sent, at `at` (seconds): its store copy, else
    /// the home's own copy (`true`), else none.
    fn sent(&mut self, path: &str, at: Option<i64>) -> Result<Option<(&'a Entry, bool)>> {
        let own = self.find(path);
        if let Some(e) = own.filter(|e| self.in_store(e)) {
            return Ok(Some((e, false)));
        }
        let name = sanitized(path.rsplit('/').next().unwrap_or(path));
        let candidates: Vec<&'a Entry> = self.by_name.get(name.as_str()).cloned().unwrap_or_default();
        // the copy of its name saved nearest the reply: what was sent then
        // (a report sent twice is two copies; the workspace holds the last)
        let nearest = at.and_then(|at| candidates.iter().filter_map(|c| Some(((c.mtime? - at).abs(), *c))).filter(|(d, _)| *d <= SENT_WINDOW_SECS).min_by_key(|(d, c)| (*d, c.path.clone())).map(|(_, c)| c));
        if let Some(c) = nearest {
            return Ok(Some((c, false)));
        }
        // no time to go by: the store copy whose bytes are the agent's own
        // copy's (the same bytes, kept past the own copy's bound)
        if let Some(e) = own.filter(|e| candidates.iter().any(|c| c.size == e.size)) {
            if let Some(sum) = self.sum(e)? {
                if let Some(c) = candidates.iter().find(|c| Self::folder_sum(c) == Some(sum.as_str())) {
                    return Ok(Some((c, false)));
                }
            }
        }
        Ok(own.map(|e| (e, true)))
    }

    /// Files one conversation's messages name, kept beside it (`keep`: the
    /// import keeps the conversation; else only marked named, nothing
    /// read or changed): a sent file's tag cut from the reply and the file
    /// held by it, a person's file held by the first message naming it.
    pub fn file(&mut self, messages: &mut [Message], spool: &mut Spool, keep: bool) -> Result<()> {
        self.pending = Pending::default();
        let mut held: BTreeSet<String> = BTreeSet::new();
        for m in messages.iter_mut() {
            let Some(text) = m.text.clone() else { continue };
            let at = m.at.as_deref().and_then(session::seconds_of).map(|s| s as i64);
            let mut cuts = Vec::new();
            let mut found: Vec<(&'a Entry, bool)> = Vec::new();
            let mut left: Vec<FileLeft> = Vec::new();
            if m.role == "assistant" {
                for tag in media_tags(&text, |p| self.find(p).is_some()) {
                    cuts.extend(tag.cut.clone());
                    match self.sent(&tag.path, at)? {
                        Some(f) => found.push(f),
                        None => {
                            self.pending.not_moved += 1;
                            left.push(FileLeft { name: shown_name(&tag.path), why: FileLeft::NOT_MOVED.into() });
                        }
                    }
                }
            }
            let rest = cut(&text, &cuts);
            if matches!(m.role.as_str(), "user" | "assistant") {
                for path in store_paths(&rest) {
                    if let Some(e) = self.find(&path).filter(|e| self.in_store(e)) {
                        found.push((e, false));
                    }
                }
            }
            for (e, own) in found {
                if self.in_store(e) && self.named.insert(e.path.clone()) {
                    self.pending.named.insert(e.path.clone());
                }
                if !keep || !held.insert(e.path.clone()) {
                    continue;
                }
                match self.keep(e, spool, if own { OWN_COPY_MAX_BYTES } else { u64::MAX })? {
                    Kept::File(a) => {
                        self.pending.bytes += a.size;
                        if self.in_store(e) {
                            self.pending.beside.insert(e.path.clone());
                        } else {
                            self.pending.own_copies += 1;
                        }
                        if !m.attachments.iter().any(|x| x.sha256 == a.sha256) {
                            m.attachments.push(a);
                        }
                    }
                    Kept::Left(why) => {
                        if self.in_store(e) {
                            self.pending.left.insert(e.path.clone());
                        }
                        left.push(FileLeft { name: e.path.rsplit('/').next().unwrap_or(&e.path).to_string(), why: why.into() });
                    }
                }
            }
            if keep {
                m.files_left.extend(left);
                if !cuts.is_empty() {
                    m.text = Some(rest).filter(|t| !t.trim().is_empty());
                }
            }
        }
        Ok(())
    }

    /// Whether the import filed the conversation `file` last read: only
    /// then do its files count, as kept beside it or said left there. One
    /// it didn't file (refused, or a kind not asked for) names none: the
    /// store's files only it named go to the folder, so none is dropped.
    pub fn settle(&mut self, filed: bool) {
        let p = std::mem::take(&mut self.pending);
        if filed {
            self.beside.extend(p.beside);
            self.left_beside.extend(p.left);
            self.counted.own_copies += p.own_copies;
            self.counted.not_moved += p.not_moved;
        } else {
            self.kept_bytes -= p.bytes;
            for path in p.named {
                self.named.remove(&path);
            }
        }
    }

    /// The store's files no message names, as the folder's conversations
    /// (of kind `files`), each file a message at its time, oldest first;
    /// and the counts made whole.
    pub fn folder(&mut self, spool: &mut Spool, origin: &str, reader: u32) -> Result<Counted> {
        let Some(store) = self.store.clone() else { return Ok(self.counted.clone()) };
        let src = self.src;
        let mut rest: Vec<&'a Entry> = src.under(&store).filter(|e| !self.named.contains(&e.path)).collect();
        rest.sort_by_key(|e| (e.mtime, e.path.clone()));
        let mut in_folder: BTreeSet<String> = BTreeSet::new();
        let mut too_large: BTreeSet<String> = BTreeSet::new();
        // a file named only by a conversation left out goes with none
        if spool.wants(&Kind::Files) {
            for (part, files) in rest.chunks(FOLDER_FILES_MAX).enumerate() {
                let mut messages = Vec::new();
                let (mut kept, mut left) = (Vec::new(), Vec::new());
                for e in files {
                    let mut m = Message { role: "assistant".into(), at: e.mtime.and_then(|t| session::iso(t as f64)), ..Default::default() };
                    match self.keep(e, spool, u64::MAX)? {
                        Kept::File(a) => {
                            kept.push(e.path.clone());
                            m.attachments.push(a);
                        }
                        Kept::Left(why) => {
                            left.push(e.path.clone());
                            m.files_left.push(FileLeft { name: e.path.rsplit('/').next().unwrap_or(&e.path).to_string(), why: why.into() });
                        }
                    }
                    messages.push(m);
                }
                let id = if part == 0 { self.folder_id.clone() } else { format!("{}-{}", self.folder_id, part + 1) };
                let started_at = messages.iter().find_map(|m| m.at.clone());
                let filed = spool.add(Session {
                    format: String::new(),
                    id,
                    origin: origin.to_string(),
                    reader,
                    kind: Kind::Files,
                    agent: None,
                    title: if part == 0 { FOLDER_TITLE.to_string() } else { format!("{FOLDER_TITLE} ({})", part + 1) },
                    source: None,
                    with: None,
                    model: None,
                    started_at,
                    ended_at: None,
                    parts: Vec::new(),
                    messages,
                })?;
                // counted once the archive files the folder
                if filed {
                    in_folder.extend(kept);
                    too_large.extend(left);
                }
            }
        }
        // a store file named in a chat is kept there, or said left there
        // (kept beside another chat, it is kept), or named only by
        // conversations left out
        let left_beside = self.left_beside.iter().filter(|p| !self.beside.contains(*p)).count();
        let c = &mut self.counted;
        c.beside_chats = self.beside.len();
        c.in_folder = in_folder.len();
        c.kept = c.beside_chats + c.in_folder;
        c.left = too_large.len() + left_beside;
        c.not_imported = c.store - c.kept - c.left;
        Ok(self.counted.clone())
    }
}

/// A name as the chat client saved it (`sanitized_attachment_filename`):
/// letters, digits, `.`, `-` and `_`, anything else `_`.
fn sanitized(name: &str) -> String {
    let s: String = name.trim().chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' }).collect();
    if s.is_empty() || s == "." || s == ".." {
        "attachment".into()
    } else {
        s
    }
}

/// A name as an archive keeps one (`session::FIELD_MAX_CHARS`): a longer
/// one cut in its middle, its end (its extension) kept.
fn bounded_name(name: &str) -> String {
    let n = name.chars().count();
    if n <= session::FIELD_MAX_CHARS {
        return name.to_string();
    }
    let tail: String = name.chars().skip(n - 16).collect();
    format!("{}…{tail}", name.chars().take(session::FIELD_MAX_CHARS - 17).collect::<String>())
}

/// A file's name as a message says it left: the last part of its path.
fn shown_name(path: &str) -> String {
    let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or(path);
    if name.is_empty() { "a file".into() } else { name.to_string() }
}

/// A file's type, by its name's extension.
fn media_type(name: &str) -> String {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let known = match ext.as_str() {
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "doc" => "application/msword",
        "xls" => "application/vnd.ms-excel",
        "ppt" => "application/vnd.ms-powerpoint",
        "zip" => "application/zip",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "heic" => "image/heic",
        _ => fragment_core::site::mime_for_path(name),
    };
    known.split(';').next().unwrap_or(known).trim().to_string()
}

/// `text` without the ranges `cuts` (each a tag), blank lines it leaves
/// run together.
fn cut(text: &str, cuts: &[std::ops::Range<usize>]) -> String {
    if cuts.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for r in cuts {
        // ranges in order; one that overlaps the last cuts from where it ends
        if r.end <= from {
            continue;
        }
        out.push_str(&text[from..r.start.max(from)]);
        from = r.end;
    }
    out.push_str(&text[from..]);
    let mut lines: Vec<&str> = Vec::new();
    for line in out.lines().map(str::trim_end) {
        if line.is_empty() && lines.last().is_some_and(|l| l.is_empty()) {
            continue;
        }
        lines.push(line);
    }
    lines.join("\n").trim().to_string()
}

/// Wrappers a tag may carry before and after it (Hermes' `[`"'*_]{0,3}`).
fn wrapper(c: char) -> bool {
    matches!(c, '`' | '"' | '\'' | '*' | '_')
}

/// The `MEDIA:` tags of a reply, as Hermes' `extract_media` took them: each
/// a quoted path, or an absolute one (`/`, `~/`) to the end of its word,
/// its trailing punctuation dropped; a path with spaces as far as the
/// longest run of words `exists` finds. Never one in a fenced block or in
/// inline code (examples Hermes never sent). Each with the text it takes,
/// its wrappers and a full stop after it among it.
fn media_tags(text: &str, exists: impl Fn(&str) -> bool) -> Vec<Named> {
    let mut out = Vec::new();
    let mut fenced = false;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let body = line.trim_end_matches(['\n', '\r']);
        let trimmed = body.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced || trimmed.starts_with('>') {
            continue;
        }
        let lower = body.to_ascii_lowercase();
        let mut search = 0;
        // where the last tag on this line ended: the next one's wrappers start no earlier
        let mut taken = 0;
        while let Some(found) = lower[search..].find("media:") {
            let at = search + found;
            search = at + "media:".len();
            // inside inline code (an odd number of backticks before it): an example
            let before = &body[..at];
            if before.matches('`').count() % 2 == 1 {
                continue;
            }
            let rest = &body[search..];
            let rest_at = search + (rest.len() - rest.trim_start_matches([' ', '\t']).len());
            let rest = &body[rest_at..];
            let (path, end) = match rest.chars().next() {
                Some(q @ ('`' | '"' | '\'')) => match rest[1..].find(q) {
                    Some(close) => (rest[1..1 + close].trim().to_string(), rest_at + close + 2),
                    None => continue,
                },
                Some('/') => path_words(rest, &exists),
                Some('~') if rest.starts_with("~/") => path_words(rest, &exists),
                _ => continue,
            };
            let end = if matches!(rest.chars().next(), Some('/' | '~')) { rest_at + end } else { end };
            if path.is_empty() {
                continue;
            }
            // the tag's span: its wrappers before, then after it wrappers and a full stop
            let lead = before.len() - before.trim_end_matches(wrapper).len();
            let from = (at - before[before.len() - lead..].chars().rev().take(3).map(char::len_utf8).sum::<usize>()).max(taken);
            let after = &body[end..];
            let mut to = end + after.chars().take_while(|c| wrapper(*c)).take(3).map(char::len_utf8).sum::<usize>();
            if body[to..].starts_with('.') && body[to + 1..].chars().next().is_none_or(char::is_whitespace) {
                to += 1;
            }
            search = to;
            taken = to;
            out.push(Named { path, cut: Some(start + from..start + to) });
        }
    }
    out
}

/// An unquoted tag's path, at the start of `rest`: its first word, or the
/// longest run of its words that `exists` finds (a path with spaces), its
/// trailing punctuation dropped (`trim_path`); and where in `rest` it ends.
fn path_words(rest: &str, exists: &impl Fn(&str) -> bool) -> (String, usize) {
    let mut ends = Vec::new();
    let mut i = 0;
    while i < rest.len() && ends.len() < PATH_WORDS_MAX && i <= PATH_BYTES_MAX {
        let end = rest[i..].find([' ', '\t']).map_or(rest.len(), |e| i + e);
        ends.push(end);
        i = end + rest[end..].len() - rest[end..].trim_start_matches([' ', '\t']).len();
    }
    let first = ends.first().copied().unwrap_or(0);
    let pick = ends.iter().rev().copied().find(|e| exists(&trim_path(&rest[..*e]))).unwrap_or(first);
    let raw = &rest[..pick];
    let path = trim_path(raw);
    let end = raw.len() - (raw.len() - raw.trim_end_matches(TRAILING).len());
    (path, end)
}

/// What Hermes drops from a tag's path's end.
const TRAILING: [char; 11] = ['`', '"', '\'', ',', '.', ';', ':', ')', '}', ']', '*'];

/// A tag's path as Hermes' `_normalize_media_tag_path` makes it: its
/// trailing punctuation and quotes dropped.
fn trim_path(raw: &str) -> String {
    raw.trim().trim_start_matches(['`', '"', '\'']).trim_end_matches(TRAILING).to_string()
}

/// Each path into a chat client's store a text names
/// (`…/attachments/<64 hex>/<name>`, its name as the client saves one), in
/// order, each once; a full stop after one is no part of its name.
fn store_paths(text: &str) -> Vec<String> {
    const MARK: &str = "/attachments/";
    let mut out: BTreeMap<usize, String> = BTreeMap::new();
    let mut search = 0;
    while let Some(found) = text[search..].find(MARK) {
        let at = search + found;
        search = at + MARK.len();
        let tail = &text[search..];
        let sum: String = tail.chars().take_while(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()).collect();
        if sum.len() != 64 || !tail[64..].starts_with('/') {
            continue;
        }
        let name: String = tail[65..].chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')).collect();
        let name = name.trim_end_matches('.');
        if name.is_empty() {
            continue;
        }
        let begin = text[..at].char_indices().rev().find(|(_, c)| c.is_whitespace() || matches!(c, '\'' | '"' | '`' | '(' | '[' | '<' | ':' | '=')).map_or(0, |(i, c)| i + c.len_utf8());
        let path = format!("{}{MARK}{sum}/{name}", &text[begin..at]);
        if !out.values().any(|p| *p == path) {
            out.insert(at, path);
        }
    }
    out.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(text: &str, held: &[&str]) -> Vec<(String, String)> {
        media_tags(text, |p| held.contains(&p)).into_iter().map(|n| (n.path, n.cut.map(|r| text[r].to_string()).unwrap_or_default())).collect()
    }

    /// Goal: a reply's tags are read as Hermes read them. Valid: a bare
    /// path, one quoted, one with spaces the home holds, wrappers and a full
    /// stop taken with it, two on a line. Invalid: one in a fenced block or
    /// in inline code, a word that is no path.
    #[test]
    fn media_tags_are_read_as_hermes_read_them() {
        assert_eq!(tags("Here it is:\nMEDIA:/data/workspace/report.docx\n", &[]), [("/data/workspace/report.docx".into(), "MEDIA:/data/workspace/report.docx".into())]);
        assert_eq!(tags("See **MEDIA:/data/workspace/a.pdf**.", &[]), [("/data/workspace/a.pdf".into(), "**MEDIA:/data/workspace/a.pdf**.".into())]);
        assert_eq!(tags("MEDIA: \"/data/workspace/My Report.docx\" done", &[]), [("/data/workspace/My Report.docx".into(), "MEDIA: \"/data/workspace/My Report.docx\"".into())]);
        assert_eq!(tags("MEDIA:/data/workspace/My Report.docx", &["/data/workspace/My Report.docx"]), [("/data/workspace/My Report.docx".into(), "MEDIA:/data/workspace/My Report.docx".into())]);
        assert_eq!(tags("MEDIA:/a/x.png, media:/a/y.png", &[]).iter().map(|t| t.0.as_str()).collect::<Vec<_>>(), ["/a/x.png", "/a/y.png"]);
        assert!(tags("```\nMEDIA:/a/x.png\n```", &[]).is_empty(), "in a fenced block");
        assert!(tags("write `MEDIA:/a/x.png` to send it", &[]).is_empty(), "in inline code");
        assert!(tags("> MEDIA:/a/x.png", &[]).is_empty(), "quoted");
        assert!(tags("social media: great", &[]).is_empty(), "no path");
    }

    /// Goal: text no reader expects never panics a read: a tag's wrappers
    /// run into the next tag's, a non-breaking space before a store path, a
    /// long line of prose after a tag (read in bounded time).
    #[test]
    fn odd_text_reads_whole() {
        let text = r#"MEDIA:"/a/x"****MEDIA:/a/y"#;
        let found = media_tags(text, |_| false);
        assert_eq!(found.iter().map(|n| n.path.as_str()).collect::<Vec<_>>(), ["/a/x", "/a/y"]);
        let cuts: Vec<_> = found.iter().filter_map(|n| n.cut.clone()).collect();
        assert!(cuts.windows(2).all(|w| w[0].end <= w[1].start), "{cuts:?}");
        assert_eq!(cut(text, &cuts), "");
        assert_eq!(cut("abcdef", &[1..4, 2..3, 3..5]), "af", "overlapping cuts");
        let sum = "ab".repeat(32);
        let nbsp = format!("saved at\u{a0}/data/agent/attachments/{sum}/x.pdf");
        assert_eq!(store_paths(&nbsp), [format!("/data/agent/attachments/{sum}/x.pdf")]);
        let prose = format!("MEDIA:/a/x.png {}", "word ".repeat(200_000));
        let t = std::time::Instant::now();
        let asked = std::cell::Cell::new(0);
        let found = media_tags(&prose, |_| {
            asked.set(asked.get() + 1);
            false
        });
        assert_eq!((found.len(), found[0].path.as_str()), (1, "/a/x.png"));
        assert!(asked.get() <= PATH_WORDS_MAX + 2 && t.elapsed() < std::time::Duration::from_secs(2), "{} asked", asked.get());
    }

    /// Goal: a person's file is found by the path Hermes' note names, its
    /// sentence's full stop no part of it; a name the client never saves
    /// (a space) ends it; the same path twice is one.
    #[test]
    fn store_paths_are_the_notes_paths() {
        let sum = "ab".repeat(32);
        let note = format!("[The user sent a document: 'Q3 report.pdf'. It is saved at: /data/agent/attachments/{sum}/Q3_report.pdf. Its text…] and /data/agent/attachments/{sum}/Q3_report.pdf");
        assert_eq!(store_paths(&note), [format!("/data/agent/attachments/{sum}/Q3_report.pdf")]);
        assert!(store_paths(&format!("/x/attachments/{}/a.pdf", "AB".repeat(32))).is_empty(), "no SHA-256 the client writes");
        assert!(store_paths("/x/attachments/abc/a.pdf").is_empty());
    }

    /// Goal: cutting tags leaves the reply as Hermes showed it.
    #[test]
    fn a_cut_reads_as_shown() {
        let text = "Done.\n\nMEDIA:/a/x.png\n\nAnything else?";
        let r = text.find("MEDIA").unwrap()..text.find("png").unwrap() + 3;
        assert_eq!(cut(text, &[r]), "Done.\n\nAnything else?");
    }

    #[test]
    fn names_and_types_are_the_clients() {
        assert_eq!(sanitized("Q3 report (final).pdf"), "Q3_report__final_.pdf");
        assert_eq!(sanitized(".."), "attachment");
        assert_eq!(media_type("a.DOCX"), "application/vnd.openxmlformats-officedocument.wordprocessingml.document");
        assert_eq!(media_type("notes.txt"), "text/plain");
        assert_eq!(media_type("x"), "application/octet-stream");
    }
}
