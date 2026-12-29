//! The file plane (docs/api.md): every file is in the fragment's
//! code.storage repo. The cell pins `main` (the working copy) and `live`
//! (what is served and whose `app.mjs` runs), keeps a tree index of each
//! pin (metadata only), and moves a pin when it moves the branch itself
//! (a commit, a deploy), an editor's `refresh`, or the poll backstop sees
//! its branch move. Editors write to git directly with a storage token and
//! then refresh (the CLI does); deploy, preview, and rollback are ref moves
//! the CLI makes. The poll backstop runs only while the pins may lag the
//! repo (`pins_may_lag`: a storage token minted, or a move that failed to
//! follow, in the last day), so a fragment no one pushes to asks
//! code.storage nothing. code.storage's push webhooks are not taken: its
//! subscription is one per org (docs/phase-3.md, D), and every push the
//! platform makes or hears of is followed without one.

use std::collections::BTreeMap;

use fragment_core::codestorage::TreeEntry;
use fragment_core::tree::{self, Indexed};
use fragment_core::{face, manifest, npub, site};
use fragment_proto::{
    limits, valid_listed_field, valid_listed_kind, valid_repo_path, ChannelDecl, ChannelRecord, ErrorCode, FileList, FragmentKind, IdentityKind, ListedDecl, ListedFile, OpDecl, OpKind, Role,
    StorageAccess, TriggerDecl, TriggerOn,
};
use fragment_proto::manifest::LiveManifest;
use fragment_templates::{blessed, File};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use worker::*;

use crate::cs::Cs;
use crate::error::{CellError, CellResult};
use crate::fragment::{json_response, Caller, Facts, FragmentCell, MetaKey};
use crate::js;
use fragment_core::gather::Gathered;

/// A test fleet's `hold-install` (ops.rs) holds a pending install at most
/// this many polls of `TEST_HOLD_INSTALL_POLL_MS` (a minute).
const TEST_HOLD_INSTALL_POLLS: u32 = 3_000;
const TEST_HOLD_INSTALL_POLL_MS: u64 = 20;

/// Platform code that runs in the facet around the author's App class.
pub const PLATFORM_JS: &str = include_str!("../platform.mjs");
/// Tree rows per insert statement.
const TREE_BATCH: usize = 20;
/// How far apart a quiet fragment's passes (its housekeeping) are: a day.
/// A busy one's come every poll interval (`FragmentCell::busy`).
pub const QUIET_PASS_MS: i64 = 24 * 3600 * 1000;
/// How long the pins may lag after a storage token is minted, or a move
/// fails to follow: a token lives 15 minutes, so this is generous for
/// whoever pushes with it, and outlasts a code.storage outage of hours.
const MAY_LAG_MS: i64 = 24 * 3600 * 1000;
pub const REFS: [&str; 2] = fragment_proto::PINNED_REFS;

pub struct PinMove {
    pub changed: bool,
    pub to: Option<String>,
    pub paths: Vec<String>,
    /// The paths it deleted (of `paths`).
    pub removed: Vec<String>,
}

/// A file in a pin's tree index (metadata only; the bytes stay in git).
#[derive(Deserialize)]
pub(crate) struct TreeRow {
    pub path: String,
    pub size: u64,
    pub mode: String,
    /// The last commit that changed the file: with its path, it names
    /// the file's bytes.
    pub last_commit: String,
}

/// The `meta` key of a manifest's read mark (`title_read`), and how many
/// are kept: an older CLI renames within a read or two.
const TITLE_READ: &str = "titleRead";
const TITLE_READS_MAX: usize = 4;

/// A live commit's code as read: `app.mjs`, its `applib/` modules by path,
/// and its identity.
type LiveCode = (String, BTreeMap<String, String>, String);

/// Where a live commit's app code comes from: the blessed template's
/// release (crates/templates `blessed::code`), or the commit itself.
enum Code {
    Release(blessed::Code),
    Live,
}

/// What the installed code declares, as its tables hold it: written with
/// the code row in one step (no await between), and read by key.
struct Installed<'a> {
    operations: &'a BTreeMap<String, OpDecl>,
    channels: &'a BTreeMap<String, ChannelDecl>,
    triggers: &'a [TriggerDecl],
}

/// Replaces the code tables' rows. The caller writes the code row in the
/// same step.
fn store_installed(sql: &SqlStorage, code: &Installed<'_>) -> Result<()> {
    assert!(code.operations.len() <= limits::OPERATIONS_MAX, "a manifest's operations are bounded");
    assert!(code.channels.len() <= limits::CHANNELS_MAX, "a manifest's channels are bounded");
    assert!(code.triggers.len() <= limits::TRIGGERS_MAX, "a manifest's triggers are bounded");
    clear_installed(sql)?;
    let schema_text = |schema: &Option<Value>| schema.as_ref().map_or(SqlStorageValue::Null, |s| SqlStorageValue::from(s.to_string()));
    for (op, d) in code.operations {
        assert!(d.output.is_none() || d.kind != OpKind::Job, "a checked manifest declares no job's output");
        let ephemeral = SqlStorageValue::Integer(d.ephemeral.into());
        sql.exec(
            "INSERT INTO code_ops (op, kind, role, input, output, ephemeral) VALUES (?, ?, ?, ?, ?, ?)",
            vec![op.as_str().into(), d.kind.as_str().into(), d.role.as_str().into(), schema_text(&d.input), schema_text(&d.output), ephemeral],
        )?;
        if let Some(description) = &d.description {
            assert!(!description.trim().is_empty() && description.chars().count() <= limits::OP_DESCRIPTION_MAX_CHARS, "a checked manifest's description is within its bounds");
            sql.exec("INSERT INTO code_op_descriptions (op, description) VALUES (?, ?)", vec![op.as_str().into(), description.as_str().into()])?;
        }
    }
    for (channel, d) in code.channels {
        assert!(d.post.is_none_or(|p| p >= d.read), "a checked manifest's post role is never looser than its read");
        let post = d.post.map_or(SqlStorageValue::Null, |p| p.as_str().into());
        let signed_in = SqlStorageValue::Integer(d.signed_in.into());
        sql.exec("INSERT INTO code_channels (channel, read, post, signed_in) VALUES (?, ?, ?, ?)", vec![channel.as_str().into(), d.read.as_str().into(), post, signed_in])?;
        // its posters' kind, a table of its own (crates/core/migrations/fragment)
        if let Some(from) = d.from {
            assert!(d.post.is_some(), "a checked manifest names its posters' kind beside a post role");
            sql.exec("INSERT INTO code_channel_from (channel, from_kind) VALUES (?, ?)", vec![channel.as_str().into(), from.as_str().into()])?;
        }
        // what its members' lists show of it, a table of its own too
        if let Some(listed) = &d.listed {
            assert!(!listed.kinds.is_empty() && listed.kinds.len() <= limits::LISTED_KINDS_MAX, "a checked manifest lists a bounded number of kinds");
            assert!(listed.fields.len() <= limits::LISTED_FIELDS_MAX, "a checked manifest lists a bounded number of fields");
            let names = |n: &[String]| serde_json::to_string(n).expect("names serialize");
            sql.exec(
                "INSERT INTO code_channel_listed (channel, kinds, fields) VALUES (?, ?, ?)",
                vec![channel.as_str().into(), names(&listed.kinds).into(), names(&listed.fields).into()],
            )?;
        }
        // the kinds it keeps each poster's newest of, and a table of its own
        if !d.newest.is_empty() {
            assert!(d.newest.len() <= limits::NEWEST_KINDS_MAX, "a checked manifest keeps a bounded number of kinds");
            let kinds = serde_json::to_string(&d.newest).expect("names serialize");
            sql.exec("INSERT INTO code_channel_newest (channel, kinds) VALUES (?, ?)", vec![channel.as_str().into(), kinds.into()])?;
        }
    }
    for (i, t) in code.triggers.iter().enumerate() {
        let (kind, target) = t.on.parts();
        let idx = SqlStorageValue::Integer(i64::try_from(i).expect("triggers are few"));
        let from = t.from.map_or(SqlStorageValue::Null, |k| k.as_str().into());
        sql.exec("INSERT INTO code_triggers (idx, kind, target, run, from_kind) VALUES (?, ?, ?, ?, ?)", vec![idx.clone(), kind.into(), target.into(), t.run.as_str().into(), from])?;
        // the kinds of record it starts runs for, a row each in a table of
        // its own, in their manifest's order (crates/core/migrations/fragment)
        assert!(t.kinds.is_empty() || matches!(t.on, TriggerOn::Channel(_)) && t.kinds.len() <= limits::TRIGGER_KINDS_MAX, "a checked manifest names a channel trigger's kinds, a bounded number");
        for (n, k) in t.kinds.iter().enumerate() {
            let n = SqlStorageValue::Integer(i64::try_from(n).expect("kinds are few"));
            sql.exec("INSERT INTO code_trigger_kinds (idx, n, kind) VALUES (?, ?, ?)", vec![idx.clone(), n, k.as_str().into()])?;
        }
    }
    // what is kept of a kind no channel keeps now goes (one kept again
    // starts from its next record): bounded, `NEWEST_KEPT_MAX` a channel
    sql.exec(
        "DELETE FROM newest WHERE NOT EXISTS (SELECT 1 FROM code_channel_newest c, json_each(c.kinds) k WHERE c.channel = newest.channel AND k.value = newest.kind)",
        None,
    )?;
    let count = |table: &str| -> Result<usize> {
        let rows: Vec<Value> = sql.exec(&format!("SELECT COUNT(*) AS n FROM {table}"), None)?.to_array()?;
        Ok(rows.first().and_then(|r| r["n"].as_u64()).expect("COUNT answers a row") as usize)
    };
    assert_eq!(count("code_ops")?, code.operations.len(), "every operation is stored");
    assert_eq!(count("code_op_descriptions")?, code.operations.values().filter(|d| d.description.is_some()).count(), "every description is stored");
    assert_eq!(count("code_channels")?, code.channels.len(), "every channel is stored");
    assert_eq!(count("code_channel_from")?, code.channels.values().filter(|d| d.from.is_some()).count(), "every channel's posters' kind is stored");
    assert_eq!(count("code_channel_listed")?, code.channels.values().filter(|d| d.listed.is_some()).count(), "every channel's listed is stored");
    assert_eq!(count("code_channel_newest")?, code.channels.values().filter(|d| !d.newest.is_empty()).count(), "every channel's newest is stored");
    assert_eq!(count("code_triggers")?, code.triggers.len(), "every trigger is stored");
    assert_eq!(count("code_trigger_kinds")?, code.triggers.iter().map(|t| t.kinds.len()).sum::<usize>(), "every trigger's kinds are stored");
    Ok(())
}

fn clear_installed(sql: &SqlStorage) -> Result<()> {
    for table in ["code_ops", "code_op_descriptions", "code_channels", "code_channel_from", "code_channel_listed", "code_channel_newest", "code_triggers", "code_trigger_kinds"] {
        sql.exec(&format!("DELETE FROM {table}"), None)?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct OpRow {
    op: String,
    kind: String,
    role: String,
    input: Option<String>,
    output: Option<String>,
    ephemeral: i64,
    /// From `code_op_descriptions`, joined (`OPS`).
    description: Option<String>,
}

/// The installed operations' rows, each with its description (a table of
/// its own: crates/core/migrations/fragment).
const OPS: &str = "SELECT o.op, o.kind, o.role, o.input, o.output, o.ephemeral, d.description FROM code_ops o LEFT JOIN code_op_descriptions d ON d.op = o.op";

/// One way to fail for a stored row that does not decode: the cell wrote
/// it from a checked manifest, so it is corruption.
fn stored(what: &str, why: impl std::fmt::Display) -> CellError {
    CellError::host(format!("the installed code's {what} does not decode: {why}"))
}

fn op_decl(row: OpRow) -> CellResult<(String, OpDecl)> {
    let kind = OpKind::parse(&row.kind).ok_or_else(|| stored(&format!("operation {}", row.op), format!("kind {:?}", row.kind)))?;
    let role = Role::parse(&row.role).ok_or_else(|| stored(&format!("operation {}", row.op), format!("role {:?}", row.role)))?;
    let schema = |text: Option<String>| text.map(|t| crate::json_text(&t).map_err(|e| stored(&format!("operation {}", row.op), e))).transpose();
    let (input, output) = (schema(row.input)?, schema(row.output)?);
    Ok((row.op, OpDecl { kind, role, input, output, ephemeral: row.ephemeral != 0, description: row.description }))
}

#[derive(Deserialize)]
struct ChannelRow {
    channel: String,
    read: String,
    post: Option<String>,
    signed_in: i64,
    /// From `code_channel_from`, joined (`CHANNELS`).
    from_kind: Option<String>,
    /// From `code_channel_listed`, joined (`CHANNELS`): JSON arrays of names.
    listed_kinds: Option<String>,
    listed_fields: Option<String>,
    /// From `code_channel_newest`, joined (`CHANNELS`): a JSON array of kinds.
    newest_kinds: Option<String>,
}

/// The installed channels' rows, each with its posters' kind and what its
/// members' lists show of it (tables of their own: crates/core/migrations/fragment).
const CHANNELS: &str = "SELECT c.channel, c.read, c.post, c.signed_in, f.from_kind, l.kinds AS listed_kinds, l.fields AS listed_fields, n.kinds AS newest_kinds
  FROM code_channels c LEFT JOIN code_channel_from f ON f.channel = c.channel LEFT JOIN code_channel_listed l ON l.channel = c.channel
  LEFT JOIN code_channel_newest n ON n.channel = c.channel";

fn channel_decl(row: ChannelRow) -> CellResult<(String, ChannelDecl)> {
    let role = |key: &str, text: &str| Role::parse(text).ok_or_else(|| stored(&format!("channel {}", row.channel), format!("{key} {text:?}")));
    let read = role("read", &row.read)?;
    let post = row.post.as_deref().map(|p| role("post", p)).transpose()?;
    let from = match row.from_kind.as_deref() {
        None => None,
        Some(k) => Some(IdentityKind::parse(k).ok_or_else(|| stored(&format!("channel {}", row.channel), format!("from {k:?}")))?),
    };
    let listed = match (row.listed_kinds.as_deref(), row.listed_fields.as_deref()) {
        (None, None) => None,
        (Some(kinds), Some(fields)) => {
            let names = |text: &str| crate::json_text::<Vec<String>>(text).map_err(|e| stored(&format!("channel {}", row.channel), format!("listed: {e}")));
            let listed = ListedDecl { kinds: names(kinds)?, fields: names(fields)? };
            // written from a checked manifest: anything else is corruption
            let valid = !listed.kinds.is_empty()
                && listed.kinds.len() <= limits::LISTED_KINDS_MAX
                && listed.fields.len() <= limits::LISTED_FIELDS_MAX
                && listed.kinds.iter().all(|k| valid_listed_kind(k))
                && listed.fields.iter().all(|f| valid_listed_field(f));
            if !valid {
                return Err(stored(&format!("channel {}", row.channel), "its listed kinds or fields"));
            }
            Some(listed)
        }
        _ => return Err(stored(&format!("channel {}", row.channel), "listed holds kinds without fields, or fields without kinds")),
    };
    let newest = match row.newest_kinds.as_deref() {
        None => vec![],
        Some(text) => {
            let kinds = crate::json_text::<Vec<String>>(text).map_err(|e| stored(&format!("channel {}", row.channel), format!("newest: {e}")))?;
            // written from a checked manifest: anything else is corruption
            if kinds.is_empty() || kinds.len() > limits::NEWEST_KINDS_MAX || !kinds.iter().all(|k| valid_listed_kind(k)) {
                return Err(stored(&format!("channel {}", row.channel), "its newest kinds"));
            }
            kinds
        }
    };
    Ok((row.channel, ChannelDecl { read, post, signed_in: row.signed_in != 0, from, listed, newest }))
}

#[derive(Deserialize)]
struct TriggerRow {
    idx: i64,
    kind: String,
    target: String,
    run: String,
    from_kind: Option<String>,
}

#[derive(Deserialize)]
struct TriggerKindRow {
    idx: i64,
    /// Its place in its trigger's list: 0, 1, … in order.
    n: i64,
    kind: String,
}

/// A pin's move, every read done (`refresh_pin`): what its publish writes.
struct Moved {
    which: String,
    to: String,
    /// The tree's changes (`tree::diff`): paths gone, and files added or changed.
    removed: Vec<String>,
    upserts: Vec<TreeEntry>,
    /// Each changed path's pointer at `to`, or none (`read_pointers`).
    pointers: Vec<(String, Option<fragment_core::blob::Pointer>)>,
    /// The listing's files, which the index holds once written.
    files: usize,
}

impl Moved {
    /// Publishes the move: its pointer rows, its tree rows and the pin, in
    /// the caller's one transaction (`js::transaction_sync`), awaiting
    /// nothing. The tree's rows are its changes alone, so a one-file commit
    /// writes one row whatever the tree's size. The index then holds one
    /// row per file of the listing, or the listing named a path twice: then
    /// it is refused, all of it rolled back, and the next refresh diffs
    /// again from what was there.
    fn publish(&self, sql: &SqlStorage) -> CellResult<()> {
        let which = self.which.as_str();
        for (path, pointer) in &self.pointers {
            sql.exec("DELETE FROM pointers WHERE ref = ? AND path = ?", vec![which.into(), path.as_str().into()])?;
            if let Some(p) = pointer {
                sql.exec("INSERT INTO pointers (ref, path, sha, size) VALUES (?, ?, ?, ?)", vec![which.into(), path.as_str().into(), p.sha256.as_str().into(), SqlStorageValue::Integer(p.size as i64)])?;
            }
        }
        for batch in self.removed.chunks(TREE_BATCH) {
            let marks = vec!["?"; batch.len()].join(", ");
            let mut binds: Vec<SqlStorageValue> = Vec::with_capacity(batch.len() + 1);
            binds.push(which.into());
            binds.extend(batch.iter().map(|p| SqlStorageValue::from(p.as_str())));
            sql.exec(&format!("DELETE FROM tree WHERE ref = ? AND path IN ({marks})"), binds)?;
        }
        for batch in self.upserts.chunks(TREE_BATCH) {
            let tuples = vec!["(?, ?, ?, ?, ?)"; batch.len()].join(", ");
            let mut binds: Vec<SqlStorageValue> = Vec::with_capacity(batch.len() * 5);
            for e in batch {
                binds.extend([which.into(), e.path.as_str().into(), SqlStorageValue::Integer(e.size as i64), e.mode.as_str().into(), e.last_commit_sha.as_str().into()]);
            }
            sql.exec(
                &format!(
                    "INSERT INTO tree (ref, path, size, mode, last_commit) VALUES {tuples}
                     ON CONFLICT (ref, path) DO UPDATE SET size = excluded.size, mode = excluded.mode, last_commit = excluded.last_commit"
                ),
                binds,
            )?;
        }
        let held = sql.exec("SELECT COUNT(*) AS n FROM tree WHERE ref = ?", vec![which.into()])?.to_array::<Value>()?.first().and_then(|r| r["n"].as_u64()).expect("COUNT answers a row");
        if held != self.files as u64 {
            return Err(CellError::host(format!("{which}'s index would hold {held} files after the move, not the listing's {} (a path listed twice?)", self.files)));
        }
        sql.exec("INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value", vec![MetaKey::pin(which).key().into(), self.to.as_str().into()])?;
        Ok(())
    }
}

impl FragmentCell {
    pub(crate) fn cs(&self) -> CellResult<Cs<'_>> {
        Ok(Cs::new(self.cfg.codestorage(), &self.env))
    }

    /// Its repo, for a writer of it (a commit, a deploy, a storage token's
    /// push): while its template is still to land (`Stage::waits_template`),
    /// the same seed the create and the alarm run (one at a time:
    /// `seeding`) lands it first, its repo, commit, deploy and install, so a
    /// write lands on top of its template, never under it. A blessed
    /// fragment's repo is made here, at its first file. A seed that cannot
    /// land fails the writer as code.storage failed it.
    pub(crate) async fn repo_ready(&self) -> CellResult<String> {
        // the life this writer was let in to: one ended while it waited
        // (deleted, and made again) is none of its to write
        let life = self.life()?;
        if self.stage()?.waits_template() {
            self.seed(fragment_core::seed::Event::Write, Some(life)).await?;
        }
        self.same_life(life, "while its repo was made")?;
        self.must(MetaKey::Repo)
    }

    /// Its life (`created_at`): a request that awaits after it is let in
    /// asks `same_life` of it before it writes.
    pub(crate) fn life(&self) -> CellResult<i64> {
        self.must(MetaKey::CreatedAt)?.parse::<i64>().map_err(|_| CellError::host("its created_at is not a time"))
    }

    pub(crate) fn pin(&self, which: &str) -> CellResult<Option<String>> {
        self.meta(MetaKey::pin(which))
    }

    pub(crate) fn tree_row(&self, which: &str, path: &str) -> CellResult<Option<TreeRow>> {
        Ok(self.typed("SELECT path, size, mode, last_commit FROM tree WHERE ref = ? AND path = ?", vec![which.into(), path.into()])?.into_iter().next())
    }

    pub(crate) fn tree_rows(&self, which: &str) -> CellResult<Vec<TreeRow>> {
        self.typed("SELECT path, size, mode, last_commit FROM tree WHERE ref = ? ORDER BY path", vec![which.into()])
    }

    /// Reads the branch head and, when it moved, the new tree; the manifest
    /// (main) or the code (live) follow. Callers hold `self.plane`.
    async fn refresh_pin(&self, which: &str) -> CellResult<PinMove> {
        let [repo, from] = self.metas([MetaKey::Repo, MetaKey::pin(which)])?;
        // no repo yet (a blessed fragment's, made at its first file): no
        // branch, so nothing pinned moved
        let Some(repo) = repo else {
            assert!(from.is_none(), "a pin is a commit of a repo made");
            return Ok(PinMove { changed: false, to: None, paths: vec![], removed: vec![] });
        };
        let cs = self.cs()?;
        let Some(to) = cs.branch_head(&repo, which).await? else {
            if from.is_none() {
                return Ok(PinMove { changed: false, to: None, paths: vec![], removed: vec![] });
            }
            let (sql, which_owned, pin) = (self.sql(), which.to_string(), MetaKey::pin(which).key());
            // all or none, as a move is published
            js::transaction_sync(&self.raw, move || {
                sql.exec("DELETE FROM tree WHERE ref = ?", vec![which_owned.as_str().into()])?;
                sql.exec("DELETE FROM pointers WHERE ref = ?", vec![which_owned.as_str().into()])?;
                sql.exec("DELETE FROM meta WHERE key = ?", vec![pin.into()])?;
                Ok(())
            })?;
            self.event("git.refresh", &format!("{which}: the branch is gone; pin cleared"), json!({ "ref": which, "from": from }));
            return Ok(PinMove { changed: true, to: None, paths: vec![], removed: vec![] });
        };
        if from.as_deref() == Some(to.as_str()) {
            return Ok(PinMove { changed: false, to: Some(to), paths: vec![], removed: vec![] });
        }
        let entries = cs.tree(&repo, &to).await?;
        let prior: BTreeMap<String, Indexed> =
            self.tree_rows(which)?.into_iter().map(|r| (r.path, Indexed { size: r.size, mode: r.mode, last_commit: r.last_commit })).gathered();
        let diff = tree::diff(&prior, &entries);
        let paths = diff.paths();
        let sizes: std::collections::HashMap<&str, u64> = entries.iter().map(|e| (e.path.as_str(), e.size)).collect();
        // every read first: the move is then published in one synchronous
        // transaction, its pointer rows, tree rows and pin together, so no
        // reader sees one without the others and no crash keeps half of it
        // (FIN-407)
        let pointers = self.read_pointers(&to, &paths, &sizes).await?;
        let moved = Moved {
            which: which.to_string(),
            to: to.clone(),
            removed: diff.removed.iter().map(|p| p.to_string()).collect(),
            upserts: diff.upserts.iter().map(|e| (*e).clone()).collect(),
            pointers,
            files: entries.len(),
        };
        let sql = self.sql();
        js::transaction_sync(&self.raw, move || moved.publish(&sql))?;
        self.event(
            "git.refresh",
            &format!("{which}: {} → {} ({} files, {} changed)", short(from.as_deref()), short(Some(&to)), entries.len(), paths.len()),
            json!({ "ref": which, "from": from, "to": to, "changed": paths.iter().take(50).collect::<Vec<_>>() }),
        );
        let removed = diff.removed.iter().map(|p| p.to_string()).collect();
        Ok(PinMove { changed: true, to: Some(to), paths, removed })
    }



    /// What follows a pin: the manifest from main, the code from live.
    /// Each records the commit it was read from, so a read that failed
    /// (code.storage down) is retried by the next refresh or poll even
    /// though the pin itself already moved.
    async fn follow(&self, which: &str) -> CellResult<()> {
        let done_key = MetaKey::read_at(which);
        let [pin, done] = self.metas([MetaKey::pin(which), done_key])?;
        if done == pin {
            return Ok(());
        }
        match (which, pin.as_deref()) {
            ("main", Some(sha)) => {
                let repo = self.must(MetaKey::Repo)?;
                self.read_manifest(&repo, sha).await?;
                self.read_picture(&repo, self.face_now()?.kind).await?;
                self.show_picture()?;
            }
            ("main", None) => {
                self.del_meta(MetaKey::ManifestMain)?;
                self.read_picture("", self.face_now()?.kind).await?;
                self.show_picture()?;
            }
            (_, live) => {
                self.install_code(live).await?;
                self.search_fence()?;
                self.listed_fence()?;
            }
        }
        match pin {
            Some(sha) => self.set_meta(done_key, &sha),
            None => self.del_meta(done_key),
        }
    }

    /// Keeps `fragment.json` at main for `GET manifest`, and says when it
    /// asks for access the platform no longer takes from git.
    async fn read_manifest(&self, repo: &str, sha: &str) -> CellResult<()> {
        if self.tree_row("main", "fragment.json")?.is_none() {
            return self.del_meta(MetaKey::ManifestMain);
        }
        let Some(bytes) = self.cs()?.read(repo, sha, "fragment.json", limits::MANIFEST_MAX_BYTES).await? else { return self.del_meta(MetaKey::ManifestMain) };
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(v) => self.set_meta(MetaKey::ManifestMain, &v.to_string())?,
            Err(e) => {
                self.del_meta(MetaKey::ManifestMain)?;
                self.event("manifest.invalid", &format!("fragment.json at main is not JSON: {e}"), json!({ "sha": sha }));
                return Ok(());
            }
        }
        if let Ok(m) = manifest::parse(&bytes) {
            if !m.ignored.is_empty() {
                self.event(
                    "manifest.ignored",
                    &format!("fragment.json's {} no longer grant access: use `fragment members` and `fragment visibility`", m.ignored.join(", ")),
                    json!({ "keys": m.ignored }),
                );
            }
        }
        Ok(())
    }

    /// The installed code's rows replaced (`store_installed`): an install
    /// that changes a declared channel's read role, or drops a channel,
    /// reopens every live socket (4001), each decided afresh as it
    /// reconnects and resuming from its cursor (live.rs), so a page refused
    /// a channel resubscribes as it may read it now. Any other install
    /// leaves them be.
    fn install_rows(&self, code: &Installed<'_>) -> CellResult<()> {
        #[derive(Deserialize)]
        struct Read {
            channel: String,
            read: String,
        }
        let before: Vec<Read> = self.typed("SELECT channel, read FROM code_channels", vec![])?;
        store_installed(&self.sql(), code)?;
        if before.iter().any(|r| code.channels.get(&r.channel).map(|d| d.read.as_str()) != Some(r.read.as_str())) {
            self.reopen_live("what this fragment's channels let you read changed: reconnect");
        }
        Ok(())
    }

    /// Installs the app from the live commit: `fragment.json` declares the
    /// operations and `app.mjs` is the code. A live commit without
    /// `app.mjs` has no app (its schedules go; pauses and breakers stay for
    /// the next code to judge), and keeps only its manifest's channels:
    /// people post to them with no app code at all. One with an invalid
    /// manifest keeps the last good code and records why.
    ///
    /// A fragment on a blessed template runs the release's manifest (with
    /// its own face) and the release's code, when the template carries any
    /// (a chat's push), under the release's identity: a platform deploy
    /// that changes it is a fresh worker, as a new commit is. Its own repo
    /// carries no code: a live commit with any is refused, saying to fork.
    async fn install_code(&self, live: Option<&str>) -> CellResult<()> {
        let Some(sha) = live else {
            self.exec("DELETE FROM code", vec![])?;
            // none installed, through the one path every install takes (so
            // what was kept of a kind goes too: `newest`)
            self.install_rows(&Installed { operations: &BTreeMap::new(), channels: &BTreeMap::new(), triggers: &[] })?;
            self.sync_schedules(&[])?;
            self.del_meta(MetaKey::MetaLive)?;
            self.del_meta(MetaKey::FilesLive)?;
            self.del_meta(MetaKey::ImmutableLive)?;
            self.del_meta(MetaKey::Blessed)?;
            self.del_meta(MetaKey::CodeError)?;
            js::abort_app_facet(&self.raw, &self.app_facet()?, "live is gone")?;
            return Ok(());
        };
        let repo = self.must(MetaKey::Repo)?;
        let cs = self.cs()?;
        let manifest = match self.tree_row("live", "fragment.json")? {
            None => manifest::Manifest::default(),
            Some(_) => {
                let bytes = cs.read(&repo, sha, "fragment.json", limits::MANIFEST_MAX_BYTES).await?.unwrap_or_default();
                match manifest::parse(&bytes) {
                    Ok(m) => m,
                    Err(e) => return self.code_refused(sha, &format!("fragment.json: {e}")),
                }
            }
        };
        self.install(manifest, Some((&cs, repo.as_str())), sha).await
    }

    /// A blessed fragment (`seed::Making::SeedsLater`) runs its template
    /// from the release until its first writer's seed lands its first
    /// commit: installed as live's will be, from the
    /// same `fragment.json` its seed commits (`blessed_manifest_bytes`),
    /// with no commit (`""`, as the code's sha and the status's repo say).
    /// The seed's own install, from live, replaces it.
    ///
    /// Callers hold `self.plane`, as every install's do: an end of its life
    /// waits for it, and a seed's install from live (under the same lock)
    /// comes wholly before or after it. One that came before stands: this
    /// installs nothing over live.
    pub(crate) async fn install_pending(&self) -> CellResult<()> {
        let Some(which) = self.meta(MetaKey::TemplatePending)? else { return Ok(()) };
        if self.pin("live")?.is_some() {
            return Ok(());
        }
        let bytes = crate::publish::blessed_manifest_bytes(&which);
        let manifest = manifest::parse(&bytes).map_err(|e| CellError::host(format!("the {which} template's own fragment.json: {e}")))?;
        assert_eq!(manifest.template.as_deref(), Some(which.as_str()), "a pending template's manifest names it");
        // test fleets: `hold-install` holds it here, its manifest read and
        // its release's reads and writes still to come (bounded)
        for _ in 0..TEST_HOLD_INSTALL_POLLS {
            if !(self.cfg.test_hooks && self.test_hold_install.get().0) {
                break;
            }
            self.test_hold_install.set((true, true));
            worker::Delay::from(std::time::Duration::from_millis(TEST_HOLD_INSTALL_POLL_MS)).await;
        }
        self.test_hold_install.set((self.test_hold_install.get().0, false));
        self.install(manifest, None, "").await?;
        // its page, the release's, wants its card as a deploy's live does
        // (`interpret`): a brain's is shot before its first file
        if let Some(version) = self.page_version()? {
            if let Err(e) = self.card_wanted(&version) {
                self.event("card.want-failed", &e.message, json!({ "code": e.code }));
            }
        }
        Ok(())
    }

    /// Installs `manifest`'s app, read at `sha` of `repo` (`None`: a
    /// blessed template before its repo, `install_pending`).
    async fn install(&self, manifest: manifest::Manifest, repo: Option<(&Cs<'_>, &str)>, sha: &str) -> CellResult<()> {
        // a blessed template's fragment runs the release's manifest, with its own face
        let blessed = manifest.template.clone();
        let manifest = match &blessed {
            None => manifest,
            Some(t) => match crate::assets::blessed_manifest(&self.env, t).await?.and_then(|b| manifest::on_template(&manifest, &b)) {
                Ok(m) => m,
                Err(why) => return self.code_refused(sha, &format!("fragment.json: {why}")),
            },
        };
        // an org's stays a kind an org owns (FIN-222): no deploy makes it
        // an agent, a chat, skills or sessions, a person's own
        if let fragment_core::owner::Owner::Org(_) = self.owner()? {
            if let Err(why) = fragment_core::owner::org_may_own(manifest.kind(), false) {
                return self.code_refused(sha, &format!("fragment.json: it is its org's, and {}", why.message()));
            }
        }
        // and the release's code, never its own (forking makes code its own)
        let code = match &blessed {
            Some(t) => {
                if let Some(own) = self.tree_rows("live")?.into_iter().map(|r| r.path).find(|p| blessed::is_code(p)) {
                    return self.code_refused(sha, &format!("a fragment on the {t} template carries no code of its own ({own}): fork it to change its code"));
                }
                let read = match blessed::code_files(t) {
                    Ok(Some(files)) => {
                        let bytes = crate::assets::read_all(&self.env, &files).await?;
                        blessed::code(t, files.into_iter().zip(bytes).collect()).map(Some)
                    }
                    Ok(None) => Ok(None),
                    Err(fault) => Err(fault),
                };
                match read {
                    Ok(code) => code.map(Code::Release),
                    Err(fault) => return self.code_refused(sha, &format!("the {t} template's code: {}", fault.message())),
                }
            }
            None => self.tree_row("live", "app.mjs")?.map(|_| Code::Live),
        };
        // the code's modules and identity, read before anything is written
        let (source, modules, loader_id) = match code {
            None => (None, BTreeMap::new(), String::new()),
            Some(Code::Release(c)) => (Some(c.source), c.modules, c.id),
            Some(Code::Live) => {
                let (cs, repo) = repo.expect("code of its own is a commit's: a pending install is a blessed template's");
                match self.read_live_code(cs, repo, sha).await? {
                    Ok((source, modules, id)) => (Some(source), modules, id),
                    Err(why) => return self.code_refused(sha, &why),
                }
            }
        };
        // an agent's avatar.png at main, read when it is one (one become an
        // agent since main last moved included)
        if let (FragmentKind::Agent, Some((_, repo))) = (manifest.kind(), repo) {
            self.read_picture(repo, FragmentKind::Agent).await?;
        }
        // Installed triggers start their runs in the step that installs, so
        // the owner's standing (which blocks them past the overdraft) is
        // read before it, and only when there are any.
        let read_only = match manifest.triggers.iter().any(|t| matches!(t.on, TriggerOn::Installed(_))) {
            true => self.read_only().await?,
            false => None,
        };
        // From here to the end nothing awaits, so what this install writes,
        // the runs it starts, and the pin it follows (`follow`; a blessed
        // one's release) commit as one: an install cut short leaves none of
        // them and is done again whole, its runs started once.
        match &manifest.meta {
            Some(meta) => self.set_meta(MetaKey::MetaLive, &serde_json::to_string(meta).expect("meta serializes"))?,
            None => self.del_meta(MetaKey::MetaLive)?,
        }
        match &manifest.files {
            Some(files) => self.set_meta(MetaKey::FilesLive, &serde_json::to_string(files).expect("files serialize"))?,
            None => self.del_meta(MetaKey::FilesLive)?,
        }
        // with the commit they describe: served only beside its tree
        // (site.rs `declared_immutable`)
        match manifest.immutable.is_empty() {
            false => {
                let declared = fragment_core::site::Declared { commit: sha.to_string(), paths: manifest.immutable.clone() };
                self.set_meta(MetaKey::ImmutableLive, &serde_json::to_string(&declared).expect("paths serialize"))?
            }
            true => self.del_meta(MetaKey::ImmutableLive)?,
        }
        match &blessed {
            Some(t) => self.set_meta(MetaKey::Blessed, &format!("{t}@{}", blessed::release(t).expect("a template whose manifest was read is blessed")))?,
            None => self.del_meta(MetaKey::Blessed)?,
        }
        // its kind is its code's; its title and role its own (docs/api.md, "An
        // agent's name and picture"), a manifest's title a default taken by a
        // face that has none; an agent's picture its avatar.png at main
        // (`read_picture`), any other's its icon
        if manifest.kind() != FragmentKind::Agent {
            self.del_meta(MetaKey::Picture)?;
        }
        let now = self.face_now()?;
        let shown = self.picture_shown(manifest.kind())?;
        self.face_is(manifest.kind(), now.title.as_deref().or(manifest.title()), now.role.as_deref(), shown.as_deref())?;
        // how its inbox knows a delivery, as its code says (InboxDecl)
        match &manifest.inbox {
            Some(i) => self.set_meta(MetaKey::InboxSecret, &i.stored())?,
            None => self.del_meta(MetaKey::InboxSecret)?,
        }
        // a connector that installs other code (a fork, another template, none)
        // is no door from then on, nor its owner's alone to edit (doors.rs),
        // and keeps none of its secrets (Paul, 2026-10-31): what its owner set
        // while it was theirs alone (its bot's token, its webhook's secret) is
        // not the new code's, nor its editors', to send; nor what their Vault
        // lent it (`Unmade`, jobs.rs `lent`)
        if let Some(t) = self.meta(MetaKey::DoorTemplate)? {
            if fragment_core::door::blessed_template(&loader_id) != Some(t.as_str()) {
                // its door, if a SimpleX one, ends by the alarm (ended.rs)
                if let Some(own) = self.own_door()? {
                    let life: i64 = self.must(MetaKey::CreatedAt)?.parse().map_err(|_| CellError::host("its life's CreatedAt is a number"))?;
                    self.door_ends(life, &own)?;
                }
                self.del_meta(MetaKey::DoorTemplate)?;
                self.set_meta(MetaKey::Unmade, "1")?;
                self.unbind_door("its code is no longer its connector's")?;
                let secrets = self.drop_secrets()?;
                self.event("door.unmade", &format!("ran code that is not the {t} connector's: never a door again, its secrets removed ({})", secrets.len()), json!({ "template": t, "code": loader_id, "secrets": secrets }));
            }
        }
        let Some(source) = source else {
            self.exec("DELETE FROM code", vec![])?;
            // no operations to run, so nothing for a trigger to start
            self.install_rows(&Installed { operations: &BTreeMap::new(), channels: &manifest.channels, triggers: &[] })?;
            self.sync_schedules(&[])?;
            self.del_meta(MetaKey::CodeError)?;
            js::abort_app_facet(&self.raw, &self.app_facet()?, "live has no app.mjs")?;
            let summary = format!("live {} has no app.mjs ({} channels)", short(Some(sha)), manifest.channels.len());
            self.event("code.none", &summary, json!({ "sha": sha, "channels": manifest.channels.keys().collect::<Vec<_>>() }));
            return Ok(());
        };
        assert!(!loader_id.is_empty(), "installed code has an identity");
        let module_count = modules.len();
        // The code row and its tables, in one step: no await until they are all written.
        self.exec(
            "INSERT INTO code (id, sha, loader_id, source, cpu_ms, installed_at, modules) VALUES (1, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (id) DO UPDATE SET sha = excluded.sha, loader_id = excluded.loader_id, source = excluded.source,
               cpu_ms = excluded.cpu_ms, installed_at = excluded.installed_at, modules = excluded.modules",
            vec![
                sha.into(),
                loader_id.as_str().into(),
                source.into(),
                SqlStorageValue::Integer(limits::APP_CPU_MS.into()),
                SqlStorageValue::Integer(js::now_ms()),
                serde_json::to_string(&modules).expect("modules serialize").into(),
            ],
        )?;
        let installed = Installed { operations: &manifest.operations, channels: &manifest.channels, triggers: &manifest.triggers };
        self.install_rows(&installed)?;
        self.sync_schedules(&manifest.triggers)?;
        self.forget_undeclared_pauses()?;
        self.del_meta(MetaKey::CodeError)?;
        js::abort_app_facet(&self.raw, &self.app_facet()?, "new code from live")?;
        let from = match &blessed {
            Some(t) => format!("the {t} template's release ({loader_id}), live {}", short(Some(sha))),
            None => format!("live {}", short(Some(sha))),
        };
        self.event(
            "code.installed",
            &format!(
                "app.mjs from {from} ({} operations, {} channels, {} triggers, {module_count} applib modules)",
                manifest.operations.len(),
                manifest.channels.len(),
                manifest.triggers.len()
            ),
            json!({ "sha": sha, "code": loader_id, "operations": manifest.operations.keys().collect::<Vec<_>>() }),
        );
        self.fire_installed(&manifest.triggers, sha, &loader_id, read_only)
    }

    /// The live commit's `app.mjs` and `applib/` modules, and their
    /// identity (`app:<hash>`), or why they are not code the cell installs.
    async fn read_live_code(&self, cs: &Cs<'_>, repo: &str, sha: &str) -> CellResult<Result<LiveCode, String>> {
        let source = match cs.read(repo, sha, "app.mjs", limits::SOURCE_MAX_BYTES).await {
            Ok(Some(b)) => match String::from_utf8(b) {
                Ok(s) => s,
                Err(_) => return Ok(Err("app.mjs is not UTF-8".into())),
            },
            Ok(None) => return Ok(Err("app.mjs vanished between the listing and the read".into())),
            Err(e) if e.code == ErrorCode::TooLarge => return Ok(Err(e.message)),
            Err(e) => return Err(e),
        };
        // applib/: the modules app.mjs imports, read with it from the same commit
        let libs: Vec<String> = self.tree_rows("live")?.into_iter().map(|r| r.path).filter(|p| p.starts_with("applib/") && blessed::is_code(p)).collect();
        if libs.len() > limits::APPLIB_FILES_MAX {
            return Ok(Err(format!("applib/ has {} modules; the limit is {}", libs.len(), limits::APPLIB_FILES_MAX)));
        }
        let mut modules = BTreeMap::new();
        let mut total = source.len();
        // the app's own modules; the platform code joins the id when it is
        // loaded (ops.rs `facet`), since a cell deploy changes it, not this
        let mut hasher = Sha256::new();
        hasher.update(b"app.js\0");
        hasher.update(source.as_bytes());
        for path in libs {
            let room = limits::APP_MODULES_MAX_BYTES.saturating_sub(total);
            let text = match cs.read(repo, sha, &path, room).await {
                Ok(Some(b)) => String::from_utf8(b).map_err(|_| format!("{path} is not UTF-8")),
                Ok(None) => Err(format!("{path} vanished between the listing and the read")),
                Err(e) if e.code == ErrorCode::TooLarge => Err(format!("app.mjs and applib/ are over {} bytes", limits::APP_MODULES_MAX_BYTES)),
                Err(e) => return Err(e),
            };
            let text = match text {
                Ok(t) => t,
                Err(why) => return Ok(Err(why)),
            };
            total += text.len();
            hasher.update(b"\0");
            hasher.update(path.as_bytes());
            hasher.update(b"\0");
            hasher.update(text.as_bytes());
            modules.insert(path, text);
        }
        Ok(Ok((source, modules, format!("app:{}", hex::encode(hasher.finalize())))))
    }

    /// An agent's picture as its lists show it (its `avatar.png` at main,
    /// as `read_picture` kept it), any other's its icon (icon.rs).
    pub(crate) fn picture_shown(&self, kind: FragmentKind) -> CellResult<Option<String>> {
        if kind != FragmentKind::Agent {
            return self.icon_shown(kind);
        }
        let Some(stored) = self.meta(MetaKey::Picture)? else { return Ok(None) };
        let sha = stored.split(' ').next().unwrap_or_default();
        Ok(Some(face::picture_path(&self.must(MetaKey::Npub)?, sha)))
    }

    /// An agent's picture: its `avatar.png` at main (`face::AGENT_PICTURE`),
    /// checked as a write of it is (docs/api.md, "An agent's name and
    /// picture"), read as main moves and at an agent's install, so it shows
    /// with no deploy, and only when the file changed since it was kept
    /// (`MetaKey::Picture`: `<sha256> <type> <commit>`, the commit that
    /// last changed it, where its bytes are served from: runs_on.rs
    /// `picture`). One gone, or one that is no picture (a sync's: the files
    /// route refuses one), is none. Read only of an agent (`kind`): any
    /// other fragment's install lets it go.
    async fn read_picture(&self, repo: &str, kind: FragmentKind) -> CellResult<()> {
        let path = face::AGENT_PICTURE;
        if kind != FragmentKind::Agent {
            return Ok(());
        }
        let row = self.tree_row("main", path)?;
        let kept = self.meta(MetaKey::Picture)?;
        if row.as_ref().map(|r| r.last_commit.as_str()) == kept.as_deref().and_then(|k| k.rsplit(' ').next()) {
            return Ok(());
        }
        let picture = match row {
            None => None,
            Some(row) => {
                // a blob's pointer (1 MiB and up), or a file past the limit, is too large unread
                let pointed = self.rows("SELECT size FROM pointers WHERE ref = 'main' AND path = ?", vec![path.into()])?.first().and_then(|r| r["size"].as_u64());
                let size = pointed.unwrap_or(row.size);
                let bytes = match pointed.is_none() && size <= limits::PICTURE_MAX_BYTES as u64 {
                    true => self.cs()?.read(repo, &row.last_commit, path, limits::PICTURE_MAX_BYTES).await?.unwrap_or_default(),
                    false => vec![],
                };
                match face::check_picture(&bytes) {
                    Ok(mime) => Some(format!("{} {mime} {}", hex::encode(Sha256::digest(&bytes)), row.last_commit)),
                    Err(r) => {
                        let why = if bytes.is_empty() { face::Refused::TooLarge(size).message(path) } else { r.message(path) };
                        self.event("picture.refused", &format!("{why}: it has no picture"), json!({ "commit": row.last_commit }));
                        None
                    }
                }
            }
        };
        match &picture {
            Some(p) => self.set_meta(MetaKey::Picture, p),
            None => self.del_meta(MetaKey::Picture),
        }
    }

    /// Its face shows its picture as kept now (`picture_shown`).
    fn show_picture(&self) -> CellResult<()> {
        let now = self.face_now()?;
        self.face_is(now.kind, now.title.as_deref(), now.role.as_deref(), self.picture_shown(now.kind)?.as_deref())
    }

    /// A mark for an editor's read of its manifest that showed `title`
    /// (`""`: none), kept with it (`MetaKey::TitleRead`, the newest
    /// `TITLE_READS_MAX`).
    fn title_read(&self, title: &str) -> CellResult<String> {
        let mark = js::random_hex::<8>();
        let mut reads: Vec<Value> = self.meta(MetaKey::TitleRead)?.and_then(|r| crate::json_text::<Value>(&r).ok()).and_then(|v| v.as_array().cloned()).unwrap_or_default();
        reads.push(json!([mark, title]));
        let from = reads.len().saturating_sub(TITLE_READS_MAX);
        self.set_meta(MetaKey::TitleRead, &Value::Array(reads[from..].to_vec()).to_string())?;
        Ok(mark)
    }

    /// Whether a write of `fragment.json` names a mark `GET manifest` gave
    /// (`title_read`) whose read is stale: its face renamed since it
    /// showed. Such an older CLI's rename is refused before anything of it
    /// is committed (its job too: publish.rs `write_files_api`).
    pub(crate) fn title_read_stale(&self, bytes: &[u8]) -> CellResult<bool> {
        let Ok(v) = serde_json::from_slice::<Value>(bytes) else { return Ok(false) };
        let Some(mark) = v["meta"][TITLE_READ].as_str() else { return Ok(false) };
        let reads: Vec<Value> = self.meta(MetaKey::TitleRead)?.and_then(|r| crate::json_text::<Value>(&r).ok()).and_then(|v| v.as_array().cloned()).unwrap_or_default();
        let Some(read) = reads.iter().find(|r| r[0] == mark) else { return Ok(false) };
        Ok(self.face_now()?.title.as_deref().unwrap_or_default() != read[1].as_str().unwrap_or_default())
    }

    /// A write of `fragment.json` naming a mark `GET manifest` gave
    /// (`title_read`), its title another than the one that read showed: an
    /// older CLI renaming it (`fragment rename`, `fragment agent --name`;
    /// the debt ledger), whether or not git's bytes changed (a title git
    /// holds already included). Taken as its title while its face is still
    /// the one shown (a rename since wins); each mark is taken once, so the
    /// same write again, a deploy, or the file written as git holds it
    /// renames nothing. Whether it renamed it.
    pub(crate) fn title_from_read(&self, bytes: &[u8], by: &str) -> CellResult<bool> {
        let Ok(v) = serde_json::from_slice::<Value>(bytes) else { return Ok(false) };
        let Some(mark) = v["meta"][TITLE_READ].as_str() else { return Ok(false) };
        let mut reads: Vec<Value> = self.meta(MetaKey::TitleRead)?.and_then(|r| crate::json_text::<Value>(&r).ok()).and_then(|v| v.as_array().cloned()).unwrap_or_default();
        let Some(at) = reads.iter().position(|r| r[0] == mark) else { return Ok(false) };
        let shown = reads.remove(at)[1].as_str().unwrap_or_default().to_string();
        self.set_meta(MetaKey::TitleRead, &Value::Array(reads).to_string())?;
        let Some(title) = v["meta"]["title"].as_str().map(str::trim).filter(|t| face::change(Some(t), None, false).is_ok()) else { return Ok(false) };
        let now = self.face_now()?;
        if title == shown || now.title.as_deref().unwrap_or_default() != shown {
            return Ok(false);
        }
        self.face_is(now.kind, Some(title), now.role.as_deref(), now.picture.as_deref())?;
        self.event("face.changed", &format!("its name is {title:?}, as an older CLI wrote it"), json!({ "title": title, "by": by, "from": "fragment.json" }));
        Ok(true)
    }

    fn code_refused(&self, sha: &str, why: &str) -> CellResult<()> {
        // live's tree is the refused commit's: the last install's kept paths
        // describe another (its commit's, which the serving path compares too)
        self.del_meta(MetaKey::ImmutableLive)?;
        self.set_meta(MetaKey::CodeError, &format!("live {}: {why}", short(Some(sha))))?;
        self.event("code.refused", &format!("live {} not installed: {why}", short(Some(sha))), json!({ "sha": sha }));
        Ok(())
    }

    /// Whether this fragment runs an older release of its blessed template
    /// than the one this build serves (the platform deployed since): one
    /// meta read, against the hash the build made.
    fn blessed_stale(&self) -> CellResult<bool> {
        let Some(installed) = self.meta(MetaKey::Blessed)? else { return Ok(false) };
        let (t, release) = installed.split_once('@').unwrap_or((installed.as_str(), ""));
        Ok(blessed::release(t) != Some(release))
    }

    /// A blessed fragment installed from an older release of its template
    /// installs live again, from the release it now serves: one deploy of
    /// the platform updates every chat, its manifest and its code, at its
    /// next request (fragment.rs `route`); one no one uses waits. Asked
    /// again under the plane's lock (a request beside it may have
    /// installed it meanwhile), of the pin live is at then.
    pub(crate) async fn blessed_current(&self) -> CellResult<()> {
        if !self.blessed_stale()? {
            return Ok(());
        }
        {
            let _held = self.plane.lock().await;
            if !self.blessed_stale()? {
                return Ok(());
            }
            match self.meta(MetaKey::PinLive)? {
                Some(live) => self.install_code(Some(&live)).await?,
                // before its first file's deploy (`seed::Making::SeedsLater`): its template from the release again
                None if self.stage()?.waits_template() => self.install_pending().await?,
                None => self.install_code(None).await?,
            }
            self.search_fence()?;
            self.listed_fence()?;
        }
        // the release's cron triggers, if it declares any, are due from now
        self.schedule().await
    }

    /// Refreshes pins; a move of main notifies the change feed and starts
    /// the runs its file triggers name. A move of live wants its preview
    /// card, shot later from the alarm (card.rs), and so does main's first
    /// move after live's shot (its content changed under the card).
    pub(crate) async fn interpret(&self, refs: &[&str]) -> CellResult<Vec<(String, PinMove)>> {
        let out = self.interpret_locked(refs).await?;
        // the file triggers' runs, and the alarm for newly installed schedules
        self.later();
        for (which, moved) in &out {
            // a move of live wants its preview card, which the alarm shoots (card.rs)
            if let (true, "live", Some(live)) = (moved.changed, which.as_str(), moved.to.as_deref()) {
                if let Err(e) = self.card_wanted(live) {
                    self.event("card.want-failed", &e.message, json!({ "code": e.code }));
                }
            }
            // main moved under live's card: its first change since the shot is shot (card.rs)
            if moved.changed && which == "main" {
                if let Err(e) = self.card_content_moved() {
                    self.event("card.want-failed", &e.message, json!({ "code": e.code }));
                }
            }
        }
        self.schedule().await?;
        Ok(out)
    }

    async fn interpret_locked(&self, refs: &[&str]) -> CellResult<Vec<(String, PinMove)>> {
        let _held = self.plane.lock().await;
        // A move of main starts its file triggers' runs in the turn its pin
        // moves, so the owner's standing (which blocks them past the
        // overdraft) is read before, and only when there are any.
        let read_only = match refs.contains(&"main") && self.triggers()?.iter().any(|t| matches!(t.on, TriggerOn::Files(_))) {
            true => self.read_only().await?,
            false => None,
        };
        let mut out = vec![];
        for which in refs {
            let moved = self.refresh_pin(which).await?;
            if *which == "main" && moved.changed {
                self.broadcast_change(moved.to.as_deref(), &moved.paths);
                // an agent's settings moved: its computer's guest reads them
                // again (told in the pin's turn, so no failure after it is lost)
                if moved.paths.iter().any(|p| p == crate::runs_on::AGENT_JSON) {
                    self.agent_json_moved();
                }
                let depth = self.commit_depth(moved.to.as_deref())?;
                self.fire_files(moved.to.as_deref(), &moved.paths, depth, read_only)?;
                self.search_forget(&moved.removed)?;
            }
            self.follow(which).await?;
            out.push((which.to_string(), moved));
        }
        Ok(out)
    }

    /// Pins the fragment never read (a branch a writer moved at
    /// code.storage itself, with a storage token) are fetched on the first
    /// request, once: after that, a
    /// branch that is still absent is left to `refresh` and the poll
    /// backstop, so a fragment with nothing deployed (or with data only)
    /// asks code.storage nothing, and takes no plane lock, per request. A
    /// check that fails is not recorded, so the next request asks again.
    /// `facts` follows what moved.
    pub(crate) async fn ensure_pins(&self, facts: &mut Facts) -> CellResult<()> {
        // its template still to land: only its seed moves its pins (every
        // writer waits for it: `repo_ready`), so nothing is asked of
        // code.storage, whose outage then leaves a chat serving its
        // template from the release (`install_pending`), repo made or not;
        // asked once the seed has landed
        if facts.pins_checked || self.stage()?.waits_template() {
            return Ok(());
        }
        let missing: Vec<&str> = REFS.into_iter().filter(|w| facts.pin(w).is_none()).collect();
        if !missing.is_empty() {
            for (which, moved) in self.interpret(&missing).await? {
                facts.set_pin(&which, moved.to);
            }
        }
        self.set_meta(MetaKey::PinsCheckedAt, &js::now_ms().to_string())?;
        facts.pins_checked = true;
        Ok(())
    }

    fn broadcast_change(&self, sha: Option<&str>, paths: &[String]) {
        let frame = json!({ "type": "changed", "ref": "main", "sha": sha, "paths": paths.iter().take(200).collect::<Vec<_>>() }).to_string();
        for ws in self.state.get_websockets_with_tag("watch") {
            let _ = ws.send_with_str(&frame);
        }
    }

    /// The backstop for a push no one announced and a follow that failed,
    /// from the alarm's pass while the pins may lag the repo: every other
    /// move was followed when it was made or refreshed, so a quiet pass
    /// asks code.storage nothing.
    pub(crate) async fn poll(&self) {
        let polled = match self.stage() {
            // its template still to land: only its seed moves its pins
            // (`ensure_pins`), and a branch there now is a deleted life's,
            // its repo kept (fragment_core::seed)
            Ok(stage) if stage.waits_template() => return,
            Ok(_) => self.interpret(&REFS).await,
            Err(e) => Err(e),
        };
        if let Err(e) = polled {
            self.event("git.poll-failed", &e.message, json!({ "code": e.code }));
        }
    }

    /// Whether the fragment's next pass (its housekeeping, and the poll
    /// backstop) comes within the poll interval rather than a day after the
    /// last: the pins may lag the repo (`pins_may_lag`), a run is in flight
    /// (each pass checks it against its Workflow), or a template the
    /// release does not run is still to land (each pass tries again:
    /// `Stage::alarm_seeds`). The rest of the alarm's work has due times of
    /// its own. A fragment nothing touches (a chat, from its first day) is
    /// woken once a day, and asks code.storage nothing.
    pub(crate) fn busy(&self) -> CellResult<bool> {
        let running = self.count("SELECT EXISTS (SELECT 1 FROM runs WHERE status = 'running') AS n")? != 0;
        Ok(self.pins_may_lag()? || self.stage()?.alarm_seeds() || running)
    }

    /// Whether the pins may lag the repo: in the last day a storage token
    /// was minted for it (its holder pushes when they like, and may not
    /// refresh after), or a move the cell made failed to follow.
    pub(crate) fn pins_may_lag(&self) -> CellResult<bool> {
        let at = self.meta(MetaKey::OutsideAt)?.and_then(|at| at.parse::<i64>().ok());
        Ok(at.is_some_and(|at| js::now_ms() - at < MAY_LAG_MS))
    }

    /// The pins may lag the repo from now: for the next day the poll
    /// backstop follows whatever moved, within its interval (`busy`).
    pub(crate) async fn may_lag(&self) -> CellResult<()> {
        self.set_meta(MetaKey::OutsideAt, &js::now_ms().to_string())?;
        self.schedule().await
    }

    /// `POST /api/refresh`: `refs` read again (the one its writer moved,
    /// or both), their moves taken before it answers. Its template still to
    /// land, that lands first, as for any writer (`repo_ready`): till then
    /// nothing this life wrote is there, and a branch there is a deleted
    /// life's, its repo kept, which pinned would be served as this one's.
    pub(crate) async fn refresh(&self, caller: &Caller, refs: &[&str]) -> CellResult<Response> {
        self.require(caller, false, Role::Editor)?;
        self.repo_ready().await?;
        let moved = self.interpret(refs).await?;
        let refs: serde_json::Map<String, Value> = moved
            .into_iter()
            .map(|(which, m)| {
                let v = match m.to {
                    Some(pin) => json!({ "pin": pin, "moved": m.changed }),
                    None => json!({ "absent": true }),
                };
                (which, v)
            })
            .gathered();
        json_response(&json!({ "ok": true, "refs": refs }))
    }

    /// `GET /api/storage-token`: a token that writes the repo (an editor
    /// and up), or with `?access=read` one that only reads it (viewer and
    /// up). Either reads the repo's whole history, not only main's files,
    /// so it is decided by membership (`permit::Action::Repo`): a visibility
    /// floor, a share link, or an agent of theirs that is in lends none.
    pub(crate) async fn storage_token(&self, caller: &Caller, asked: StorageAccess) -> CellResult<Response> {
        let write = asked == StorageAccess::Write;
        let needs = if write { Role::Editor } else { Role::Viewer };
        // a share link counts for nothing here, and a public fragment's
        // floor is below a viewer's
        crate::fragment::decide(self.facts()?.visibility, self.standing(caller, false)?, fragment_core::permit::Action::Repo(needs))?;
        let life = self.life()?;
        if write {
            // its token writes the repo: a deploy's first step
            self.writable().await?;
        }
        // let in to this life: one ended while its ledger was asked is not its
        self.same_life(life, "while its ledger was asked")?;

        let who = self.caller_id(caller)?;
        if write {
            self.stamp_others(who, caller.signed.as_ref().and_then(|s| s.acting_for.as_deref()))?;
        }
        // its template still to land: its seed lands it first (`repo_ready`),
        // so the token's holder reads and pushes on top of it
        let repo = self.repo_ready().await?;
        let token = self.cs()?.storage_token(&repo, who, write).await?;
        let scopes = if write { "git:read+git:write" } else { "git:read" };
        self.event(
            "storage-token.minted",
            &format!("{} → repo {repo}, {scopes}, {}s", npub::display(who), limits::STORAGE_TOKEN_TTL_S),
            json!({ "actor": npub::display(who), "key": caller.key().map(npub::display), "repo": repo, "expiresAt": token.expires_at, "write": write }),
        );
        if write {
            // its holder may push when they like, and not refresh after
            self.may_lag().await?;
        }
        json_response(&token)
    }

    /// `GET manifest`: main's `fragment.json`, its `meta.title` its face's
    /// (when it has one), and to an editor a mark of the read
    /// (`title_read`): what an older CLI reads, changes and writes back to
    /// rename it (`title_from_read`; the debt ledger). A blessed fragment
    /// before its first file answers the one its seed will commit
    /// (`blessed_manifest_bytes`), so such a write is that first file.
    pub(crate) fn manifest(&self, caller: &Caller) -> CellResult<Response> {
        let role = self.require(caller, false, Role::Viewer)?;
        let mut manifest = match (self.meta(MetaKey::ManifestMain)?, self.meta(MetaKey::TemplatePending)?) {
            (Some(text), _) => crate::json_text::<Value>(&text).map_err(|e| CellError::host(e.to_string()))?,
            // a blessed template's alone: a copied one's first commit is its own files
            (None, Some(which)) if self.pin("main")?.is_none() && blessed::template(&which).is_some() => {
                serde_json::from_slice(&crate::publish::blessed_manifest_bytes(&which)).map_err(|e| CellError::host(e.to_string()))?
            }
            _ => return Err(CellError::new(ErrorCode::NotFound, "main has no fragment.json")),
        };
        let title = self.face_now()?.title;
        let mark = match role >= Role::Editor {
            true => Some(self.title_read(title.as_deref().unwrap_or_default())?),
            false => None,
        };
        if let Some(fields) = manifest.as_object_mut() {
            let meta = fields.entry("meta").or_insert_with(|| json!({}));
            if !meta.is_object() {
                *meta = json!({});
            }
            if let Some(title) = title {
                meta["title"] = title.into();
            }
            if let Some(mark) = mark {
                meta[TITLE_READ] = mark.into();
            }
        }
        json_response(&manifest)
    }

    /// `GET manifest/live`: the manifest live runs now, assembled from what
    /// install keeps (`install`), never a copy of the file. A refused
    /// deploy keeps the last good install, but not its `immutable`
    /// (`code_refused`); live without `app.mjs` keeps no operations or
    /// triggers, while its `files.status` and `inbox.answer` still name the
    /// queries they ask; and only installed code has a `sha`. A blessed fragment answers its
    /// release's declarations, under its template's name. Nothing deployed
    /// and nothing pending: 404.
    pub(crate) fn manifest_live(&self, caller: &Caller) -> CellResult<Response> {
        self.require(caller, false, Role::Viewer)?;
        let [blessed, meta, files, immutable, inbox] = self.metas([MetaKey::Blessed, MetaKey::MetaLive, MetaKey::FilesLive, MetaKey::ImmutableLive, MetaKey::InboxSecret])?;
        let live = self.pin("live")?;
        if live.is_none() && blessed.is_none() {
            return Err(CellError::new(ErrorCode::NotFound, "nothing is deployed to live"));
        }
        let decoded = |what: &str, e: serde_json::Error| CellError::host(format!("the stored {what} does not decode: {e}"));
        // kept with the commit it was read from: only live's is live's (site.rs `declared_immutable`)
        let immutable = match immutable {
            Some(text) => crate::json_text::<site::Declared>(&text).map_err(|e| decoded("immutable", e))?,
            None => site::Declared { commit: String::new(), paths: vec![] },
        };
        // status's own reading of the code row, its operations and why the latest was refused
        let code = self.code_status()?;
        let m = manifest::Manifest {
            operations: code.operations,
            channels: self.declared_channels()?,
            meta: meta.map(|t| crate::json_text(&t).map_err(|e| decoded("meta", e))).transpose()?,
            triggers: self.triggers()?,
            kind: Some(self.kind()?),
            template: blessed.map(|b| b.split_once('@').map_or(b.as_str(), |(t, _)| t).to_string()),
            inbox: inbox.map(|t| manifest::InboxDecl::from_stored(&t).map_err(CellError::host)).transpose()?,
            files: files.map(|t| crate::json_text(&t).map_err(|e| decoded("files", e))).transpose()?,
            immutable: match immutable.commit == live.unwrap_or_default() {
                true => immutable.paths,
                false => vec![],
            },
            ignored: vec![],
        };
        // written through `to_value`, as `parse`'s as-written check writes
        // them: these types' Serialize is in the cell once (about 11 KB)
        let answer = serde_json::to_value(LiveManifest { sha: code.sha, error: code.error, manifest: manifest::written(&m) }).map_err(|e| CellError::host(e.to_string()))?;
        json_response(&answer)
    }

    pub(crate) async fn files(&self, caller: &Caller) -> CellResult<Response> {
        let mut facts = self.facts()?;
        self.admit(&facts, caller, false, Role::Viewer)?;
        self.ensure_pins(&mut facts).await?;
        let blobs = self.pointers_at("main")?;
        let rows = self.tree_rows("main")?;
        let release = self.release_data(&rows.iter().map(|r| r.path.as_str()).gathered())?;
        let mut files: Vec<ListedFile> = rows
            .into_iter()
            .map(|r| {
                // a pointer's bytes: their size, and the blob that holds them
                let pointer = blobs.get(&r.path);
                ListedFile {
                    machinery: site::is_machinery(&r.path),
                    size: pointer.map_or(r.size, |(_, size)| *size),
                    blob: pointer.is_some(),
                    sha256: pointer.map(|(sha, _)| sha.clone()),
                    path: r.path,
                    mode: r.mode,
                    last_commit_sha: r.last_commit,
                    release: false,
                }
            })
            .collect();
        // a blessed template's data, beneath the fragment's own files (decision 40)
        files.extend(release.iter().map(|d| ListedFile {
            path: d.path.to_string(),
            size: d.size,
            mode: "100644".into(),
            last_commit_sha: blessed::data_version(d),
            machinery: false,
            blob: false,
            sha256: None,
            release: true,
        }));
        // each path once (`release_data` leaves out the fragment's own), so no order of equals to keep
        files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        json_response(&FileList { at: facts.pin_main, files })
    }

    /// The data of the blessed template live runs (blessed.rs `data`), less
    /// the paths the fragment holds of its own (`own`): a fragment on the
    /// template lists and reads it from the release, so one deploy of the
    /// platform updates every one of them, and a file of its own at the same
    /// path wins over the release's.
    pub(crate) fn release_data(&self, own: &std::collections::BTreeSet<&str>) -> CellResult<Vec<&'static File>> {
        let Some(installed) = self.meta(MetaKey::Blessed)? else { return Ok(vec![]) };
        let template = installed.split_once('@').map_or(installed.as_str(), |(t, _)| t);
        Ok(blessed::data(template).into_iter().filter(|d| !own.contains(d.path)).collect())
    }

    /// One data file of the blessed template live runs, when the fragment
    /// holds no file of its own at `path`.
    pub(crate) fn release_file(&self, path: &str) -> CellResult<Option<&'static File>> {
        let Some(installed) = self.meta(MetaKey::Blessed)? else { return Ok(None) };
        let template = installed.split_once('@').map_or(installed.as_str(), |(t, _)| t);
        Ok(blessed::data_file(template, path))
    }

    /// The icon of the blessed template live runs (blessed.rs `icon`), when
    /// it carries one: the fragment's own, until it has one of its own.
    pub(crate) fn release_icon(&self) -> CellResult<Option<&'static File>> {
        let Some(installed) = self.meta(MetaKey::Blessed)? else { return Ok(None) };
        let template = installed.split_once('@').map_or(installed.as_str(), |(t, _)| t);
        Ok(blessed::icon(template))
    }

    /// A release's data file as a file route answers one, its bytes
    /// streamed from the release's Static Assets (a HEAD reads none).
    pub(crate) async fn release_response(&self, d: &File, head: bool) -> CellResult<Response> {
        let headers = Headers::new();
        headers.set("content-type", site::mime_for_path(d.path))?;
        headers.set("cache-control", "no-store")?;
        headers.set("x-fragment-ref", &blessed::data_version(d))?;
        if head {
            headers.set("content-length", &d.size.to_string())?;
            return Ok(Response::empty()?.with_headers(headers));
        }
        crate::assets::body(&self.env, d, headers).await
    }

    /// Streams a file from a pin (`main` for the API, `live` for the site);
    /// a pointer's bytes come from the blob store. Only a file of a
    /// pointer's size can be one, so only those look for a pointer row.
    pub(crate) async fn stream_file(&self, facts: &Facts, which: &str, row: &TreeRow, range: Option<&str>) -> CellResult<Response> {
        if crate::blobs::maybe_pointer(row.size) {
            if let Some(resp) = self.serve_pointer(which, &row.path, range).await? {
                return Ok(resp);
            }
        }
        self.stream_git(facts, which, &row.path).await
    }

    /// Streams a file's bytes from git at a pin.
    pub(crate) async fn stream_git(&self, facts: &Facts, which: &str, path: &str) -> CellResult<Response> {
        let pin = facts.pin(which).ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("no {which} pin yet")))?;
        let repo = facts.repo.as_deref().expect("a pin is a commit of a repo made");
        let upstream = self.cs()?.stream(repo, pin, path).await?;
        let headers = Headers::new();
        headers.set("content-type", site::mime_for_path(path))?;
        headers.set("x-fragment-ref", pin)?;
        if let Ok(Some(len)) = upstream.headers().get("content-length") {
            headers.set("content-length", &len)?;
        }
        let (_, body) = upstream.into_parts();
        Ok(Response::from_body(body)?.with_headers(headers))
    }

    pub(crate) async fn file(&self, caller: &Caller, path: &str) -> CellResult<Response> {
        let mut facts = self.facts()?;
        self.admit(&facts, caller, false, Role::Viewer)?;
        if !valid_repo_path(path) {
            return Err(CellError::invalid("path must be a relative repo path"));
        }
        self.ensure_pins(&mut facts).await?;
        let Some(row) = self.tree_row("main", path)? else {
            // beneath its own files, its blessed template's data (decision 40)
            if let Some(d) = self.release_file(path)? {
                return self.release_response(d, false).await;
            }
            return Err(CellError::new(ErrorCode::NotFound, format!("no file {path} at main")));
        };
        let mut resp = self.stream_file(&facts, "main", &row, None).await?;
        resp.headers_mut().set("cache-control", "no-store")?;
        Ok(resp)
    }

    /// The installed operations (from the live commit); none without code.
    pub(crate) fn operations(&self) -> CellResult<BTreeMap<String, OpDecl>> {
        self.typed::<OpRow>(&format!("{OPS} ORDER BY o.op"), vec![])?.into_iter().map(op_decl).try_gathered()
    }

    /// The declared operation, or why there is none: no code, or no such
    /// operation in it. One keyed read, whatever the manifest holds.
    pub(crate) fn declared(&self, op: &str) -> CellResult<OpDecl> {
        #[derive(Deserialize)]
        struct Found {
            op: Option<String>,
            kind: Option<String>,
            role: Option<String>,
            input: Option<String>,
            output: Option<String>,
            ephemeral: Option<i64>,
            description: Option<String>,
        }
        let rows: Vec<Found> = self.typed(
            "SELECT o.op, o.kind, o.role, o.input, o.output, o.ephemeral, d.description FROM code c LEFT JOIN code_ops o ON o.op = ?
             LEFT JOIN code_op_descriptions d ON d.op = o.op WHERE c.id = 1",
            vec![op.into()],
        )?;
        let Some(found) = rows.into_iter().next() else {
            return Err(CellError::new(ErrorCode::NoCode, "the live commit has no app.mjs (deploy one)"));
        };
        match (found.op, found.kind, found.role, found.ephemeral) {
            (Some(op), Some(kind), Some(role), Some(ephemeral)) => Ok(op_decl(OpRow { op, kind, role, input: found.input, output: found.output, ephemeral, description: found.description })?.1),
            (None, None, None, None) => Err(CellError::new(ErrorCode::UnknownOperation, format!("no operation named {op:?}"))),
            _ => Err(stored(&format!("operation {op}"), "a partial row")),
        }
    }

    /// The app channels the live code declares.
    pub(crate) fn declared_channels(&self) -> CellResult<BTreeMap<String, ChannelDecl>> {
        self.typed::<ChannelRow>(&format!("{CHANNELS} ORDER BY c.channel"), vec![])?.into_iter().map(channel_decl).try_gathered()
    }

    /// The names of the app channels the live code declares, and nothing
    /// else of them (what a call's meta tells the app).
    pub(crate) fn declared_channel_names(&self) -> CellResult<Vec<String>> {
        #[derive(Deserialize)]
        struct Name {
            channel: String,
        }
        Ok(self.typed::<Name>("SELECT channel FROM code_channels ORDER BY channel", vec![])?.into_iter().map(|n| n.channel).collect())
    }

    /// An app channel the live code declares (who reads it, who may post
    /// to it, and of what kind); `None` when it declares no such channel.
    pub(crate) fn declared_channel(&self, channel: &str) -> CellResult<Option<ChannelDecl>> {
        let rows: Vec<ChannelRow> = self.typed(&format!("{CHANNELS} WHERE c.channel = ?"), vec![channel.into()])?;
        Ok(rows.into_iter().next().map(channel_decl).transpose()?.map(|(_, d)| d))
    }

    /// The installed triggers this release knows, in their manifest's order.
    pub(crate) fn triggers(&self) -> CellResult<Vec<TriggerDecl>> {
        let rows: Vec<TriggerRow> = self.typed("SELECT idx, kind, target, run, from_kind FROM code_triggers ORDER BY idx", vec![])?;
        // each trigger's kinds of record, in their manifest's order: bounded,
        // `TRIGGER_KINDS_MAX` a trigger of `TRIGGERS_MAX`
        let mut kinds_of: BTreeMap<i64, Vec<String>> = BTreeMap::new();
        for k in self.typed::<TriggerKindRow>("SELECT idx, n, kind FROM code_trigger_kinds ORDER BY idx, n", vec![])? {
            if !rows.iter().any(|r| r.idx == k.idx) {
                return Err(stored(&format!("trigger {}", k.idx), "kinds of a trigger it does not hold"));
            }
            // written in order from 0: a gap is a lost kind, corruption
            let kinds = kinds_of.entry(k.idx).or_default();
            if usize::try_from(k.n).ok() != Some(kinds.len()) {
                return Err(stored(&format!("trigger {}", k.idx), format!("its kind at place {} after {}", k.n, kinds.len())));
            }
            kinds.push(k.kind);
        }
        let mut out = Vec::with_capacity(rows.len());
        for (i, row) in rows.into_iter().enumerate() {
            if row.idx != i64::try_from(i).expect("triggers are few") {
                return Err(stored(&format!("trigger {i}"), format!("it is stored at index {}", row.idx)));
            }
            // This release tolerates what the next writes: a kind it does
            // not know (a later release's, read after a rollback) starts
            // nothing and is listed nowhere, so a new kind needs no
            // forward-only step (FIN-328's needed one).
            let Some(on) = TriggerOn::from_parts(&row.kind, row.target) else {
                console_warn!("{}", json!({ "event": "trigger.unknown", "idx": row.idx, "kind": row.kind, "run": row.run }));
                continue;
            };
            let from = match row.from_kind.as_deref() {
                None => None,
                Some(k) => Some(IdentityKind::parse(k).ok_or_else(|| stored(&format!("trigger {i}"), format!("from {k:?}")))?),
            };
            let kinds = kinds_of.remove(&row.idx).unwrap_or_default();
            // written from a checked manifest: anything else is corruption
            if !kinds.is_empty() && (kinds.len() > limits::TRIGGER_KINDS_MAX || !kinds.iter().all(|k| valid_listed_kind(k)) || !matches!(on, TriggerOn::Channel(_))) {
                return Err(stored(&format!("trigger {i}"), "its kinds"));
            }
            out.push(TriggerDecl { on, run: row.run, from, kinds });
        }
        Ok(out)
    }

    /// The operations a record (on its channel, by its poster) starts: each
    /// once (two triggers that run one operation start it once), in their
    /// first trigger's order. A trigger that names its posters' kind
    /// (`from`) starts one only for a member of that kind, and one that
    /// names kinds of record (`kinds`) only for a record whose body's `kind`
    /// is one of them: one statement.
    pub(crate) fn channel_triggers(&self, record: &ChannelRecord) -> CellResult<Vec<String>> {
        #[derive(Deserialize)]
        struct Run {
            run: String,
        }
        let on = TriggerOn::Channel(record.channel.clone());
        let (kind, target) = on.parts();
        // its poster and its body's kind as stored (subscriptions.rs
        // `outbox_record` says why); a kind is a body's string alone, never
        // a number or a boolean that SQLite's text affinity would turn into
        // a name
        let seq = SqlStorageValue::Integer(record.seq);
        let rows: Vec<Run> = self.typed(
            "SELECT run FROM code_triggers t WHERE t.kind = ? AND t.target = ?
               AND (t.from_kind IS NULL OR t.from_kind = (SELECT kind FROM members WHERE principal = (SELECT principal FROM records WHERE channel = ? AND seq = ?)))
               AND (NOT EXISTS (SELECT 1 FROM code_trigger_kinds k WHERE k.idx = t.idx)
                 OR EXISTS (SELECT 1 FROM code_trigger_kinds k WHERE k.idx = t.idx
                   AND k.kind = (SELECT json_extract(body, '$.kind') FROM records WHERE channel = ? AND seq = ? AND json_type(body, '$.kind') = 'text')))
             GROUP BY run ORDER BY MIN(t.idx)",
            vec![kind.into(), target.into(), record.channel.as_str().into(), seq.clone(), record.channel.as_str().into(), seq],
        )?;
        Ok(rows.into_iter().map(|r| r.run).collect())
    }
}

fn short(sha: Option<&str>) -> String {
    // (`""`: a template's install before its first commit, `install_pending`)
    sha.filter(|s| !s.is_empty()).map(|s| s.chars().take(12).collect()).unwrap_or_else(|| "(none)".into())
}
