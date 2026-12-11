//! The app's files (docs/MODEL.md: every file is in git; phase 2 slice E).
//!
//! Reads come from `main`, the working copy, at its pin: through the
//! `FILES` capability the app facet holds (`this.files` in queries,
//! `App.fetch`, and jobs), and as job steps (`job.files.read`). Writes land
//! on `main` as commits the cell makes: a mutation's file effects (one
//! commit per mutation, once the facet has committed it) and a job's
//! `job.files.write` steps, which may compare-and-swap on a file's blob
//! sha. Each commit is keyed by its mutation or step, so applying it again
//! commits nothing twice. A move of `main` that the cell's own commit made
//! carries that write's depth, so file triggers count toward the hop budget.

use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use base64::Engine as _;
use fragment_core::codestorage::{self as core_cs, commit_pack, FileChange};
use fragment_core::effects::FileContent;
use fragment_core::{blob, npub, session};
use fragment_proto::{limits, ErrorCode, FragmentKind, IdentityKind, Reason, RepoPath, Role, SessionCommitAnswer, SessionCommitRequest};
use serde_json::{json, Value};
use worker::*;

use crate::error::{CellError, CellResult};
use crate::fragment::calls::{FenceSessionMove, FenceSessionMoveAnswer, SessionArchivePrivacy};
use crate::fragment::{json_response, Caller, FragmentCell, MetaKey};
use crate::js;

/// Commits tried against a `main` that keeps moving.
const WRITE_ATTEMPTS: usize = 5;
/// CAS fence commits tried on a source shard during `replaceFrom`.
const FENCE_ATTEMPTS: usize = 8;
/// Tiny non-conversation file written on `main` when fencing a `replaceFrom`
/// move off an archive shard, ignored by `session::key_of_path`,
/// `session::kind_of_index_path`, `media/`, and the Session Archive UI.
const SESSION_FENCE_PATH: &str = ".rollup-fence.json";
/// Git null object ID sent as `expected_target_sha` when expecting `main` not
/// to exist yet so `CodeStorage` still enforces CAS strictly.
const ZERO_SHA: &str = "0000000000000000000000000000000000000000";
/// Bounded test-hook wait for `hold-session-commit`.
const TEST_HOLD_SESSION_MAX_MS: u64 = 15_000;
const TEST_HOLD_SESSION_POLL_MS: u64 = 25;
/// Write keys (a commit or a push happens once per key) and own commits
/// are remembered this long; a pending mutation's last try comes well
/// inside it (channels.rs).
pub(crate) const WRITES_KEPT_MS: i64 = 7 * 24 * 3600 * 1000;

pub(crate) struct FileWrite {
    /// A repo path (`RepoPath`): each source of a write parses its own,
    /// so no commit is handed a path the platform never reads.
    pub path: RepoPath,
    /// `None` removes the file.
    pub bytes: Option<Vec<u8>>,
}

pub(crate) enum Wrote {
    Commit(String),
    /// A compare-and-swap found the file changed.
    Conflict(String),
}

fn describe(sha: &Option<String>) -> String {
    match sha {
        Some(s) => format!("blob {}", &s[..s.len().min(12)]),
        None => "absent".into(),
    }
}

/// A commit's author: the principal's display form, and an address that
/// is never mail.
pub(crate) fn author(principal: &str) -> (String, String) {
    let name = npub::display(principal);
    let email = format!("{}@fragment.invalid", name.chars().take(64).collect::<String>());
    (name, email)
}

/// Bytes as a step's answer: `{text}` when they are UTF-8, `{base64}` otherwise.
pub(crate) fn content_json(bytes: Vec<u8>) -> Value {
    serde_json::to_value(FileContent::of(bytes)).expect("file content serializes")
}

/// Bytes from `{text}` or `{base64}` (a file in `POST /api/files`).
pub(crate) fn content_of(v: &Value) -> Result<Vec<u8>, String> {
    let obj = v.as_object().ok_or("a file's content is text or base64")?;
    FileContent::from_fields(obj)?.ok_or("a file's content is text or base64")?.into_bytes()
}

impl FragmentCell {
    /// Writes to `main` as one commit, once per `key`. `expect` maps a path
    /// to the blob sha it must have (`None`: it must not exist) at the head
    /// the commit lands on.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn commit_files(
        &self,
        key: &str,
        writes: &[FileWrite],
        expect: &BTreeMap<String, Option<String>>,
        message: &str,
        principal: &str,
        asker: Option<&str>,
        depth: u32,
    ) -> CellResult<Wrote> {
        if writes.len() > limits::FILE_WRITES_MAX {
            return Err(CellError::invalid(format!("at most {} files per write", limits::FILE_WRITES_MAX)));
        }
        let total: usize = writes.iter().filter_map(|w| w.bytes.as_ref().map(Vec::len)).sum();
        if total > limits::FILE_WRITE_MAX_BYTES {
            return Err(CellError::too_large("the files written", total, limits::FILE_WRITE_MAX_BYTES));
        }
        self.commit(key, writes, expect, message, principal, asker, depth).await
    }

    /// [`Self::commit_files`] without a write's limits: the platform's own
    /// commits (a template).
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn commit(
        &self,
        key: &str,
        writes: &[FileWrite],
        expect: &BTreeMap<String, Option<String>>,
        message: &str,
        principal: &str,
        asker: Option<&str>,
        depth: u32,
    ) -> CellResult<Wrote> {
        if let Some(r) = self.rows("SELECT sha FROM file_commits WHERE key = ?", vec![key.into()])?.first() {
            return Ok(Wrote::Commit(r["sha"].as_str().unwrap_or("").to_string()));
        }
        // a write before its template's first commit makes the repo and
        // lands that commit first (plane.rs `repo_ready`)
        let repo = self.repo_ready().await?;
        self.commit_in(&repo, key, writes, expect, message, principal, asker, depth).await
    }

    /// [`Self::commit`] to `repo`, made: the template's seed's own
    /// (publish.rs `seed`), which makes the repo it commits to.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn commit_in(
        &self,
        repo: &str,
        key: &str,
        writes: &[FileWrite],
        expect: &BTreeMap<String, Option<String>>,
        message: &str,
        principal: &str,
        asker: Option<&str>,
        depth: u32,
    ) -> CellResult<Wrote> {
        if let Some(r) = self.rows("SELECT sha FROM file_commits WHERE key = ?", vec![key.into()])?.first() {
            return Ok(Wrote::Commit(r["sha"].as_str().unwrap_or("").to_string()));
        }
        // whoever's ask it is: past here, it may land
        self.stamp_others(principal, asker)?;
        let repo = repo.to_string();
        let cs = self.cs()?;
        let (author, email) = author(principal);
        for _ in 0..WRITE_ATTEMPTS {
            let head = cs.branch_head(&repo, "main").await?;
            for (path, want) in expect {
                let current = match &head {
                    Some(h) => cs.head(&repo, h, path).await?.map(|f| f.blob_sha),
                    None => None,
                };
                if current != *want {
                    return Ok(Wrote::Conflict(format!("{path} is {} (expected {})", describe(&current), describe(want))));
                }
            }
            let changes: Vec<FileChange> = writes
                .iter()
                .map(|w| match &w.bytes {
                    Some(b) => FileChange::Upsert { path: w.path.as_str(), bytes: b },
                    None => FileChange::Delete { path: w.path.as_str() },
                })
                .collect();
            let pack = commit_pack("main", head.as_deref(), message, (&author, &email), &changes);
            // Held until the commit is recorded as ours: a refresh or a poll
            // can read main before `commit` returns, and the pin move it makes must
            // find the write's depth.
            let held = self.plane.lock().await;
            let now = SqlStorageValue::Integer(js::now_ms());
            let tip = match cs.commit(&repo, pack).await? {
                crate::cs::Packed::Landed(tip) => {
                    self.exec("INSERT OR IGNORE INTO own_commits (sha, depth, at) VALUES (?, ?, ?)", vec![tip.as_str().into(), SqlStorageValue::Integer(depth.into()), now.clone()])?;
                    tip
                }
                crate::cs::Packed::Moved => continue,
                // main holds these files already (this key's commit landed
                // and lost its answer, or the bytes were there): its tip is
                // the write's commit, and no move of main is this write's
                crate::cs::Packed::Unchanged => cs.branch_head(&repo, "main").await?.ok_or_else(|| CellError::host("code.storage: nothing to commit to a main that is gone"))?,
            };
            self.exec("INSERT OR IGNORE INTO file_commits (key, sha, at) VALUES (?, ?, ?)", vec![key.into(), tip.as_str().into(), now])?;
            drop(held);
            // The pin follows now; failing that, the poll backstop.
            if let Err(e) = self.interpret(&["main"]).await {
                self.event("files.refresh-failed", &e.message, json!({ "commit": tip }));
                self.may_lag().await?;
            }
            return Ok(Wrote::Commit(tip));
        }
        Err(CellError::new(ErrorCode::UpstreamFailed, format!("main kept moving under {WRITE_ATTEMPTS} commits; try again")))
    }

    /// The hop depth of a move of `main` to `sha`: one past the write that
    /// made it, or 0 for anyone else's commit.
    pub(crate) fn commit_depth(&self, sha: Option<&str>) -> CellResult<u32> {
        let Some(sha) = sha else { return Ok(0) };
        let rows = self.rows("SELECT depth FROM own_commits WHERE sha = ?", vec![sha.into()])?;
        Ok(rows.first().and_then(|r| r["depth"].as_u64()).map_or(0, |d| d as u32 + 1))
    }

    /// From the alarm: forgets old write keys and own commits.
    pub(crate) fn trim_writes(&self) -> CellResult<()> {
        self.trim_writes_before(js::now_ms() - WRITES_KEPT_MS)
    }

    /// Forgets write keys and own commits made before `before_ms` (a test
    /// ages them by passing a later time).
    pub(crate) fn trim_writes_before(&self, before_ms: i64) -> CellResult<()> {
        let before = SqlStorageValue::Integer(before_ms);
        self.exec("DELETE FROM file_commits WHERE at < ?", vec![before.clone()])?;
        self.exec("DELETE FROM own_commits WHERE at < ?", vec![before.clone()])?;
        self.exec("DELETE FROM sent WHERE at < ?", vec![before])
    }

    /// A file's bytes at `main`'s pin, up to the read limit; `None` when absent.
    pub(crate) async fn read_main(&self, path: &str) -> CellResult<Option<Vec<u8>>> {
        let (Some(pin), Some(row)) = (self.pin("main")?, self.tree_row("main", path)?) else { return Ok(None) };
        let too_large = |size: u64| {
            CellError::too_large(&format!("{path} ({size} bytes; serve larger files from the site)"), size as usize, limits::FILE_READ_MAX_BYTES)
        };
        if row.size > limits::FILE_READ_MAX_BYTES as u64 {
            return Err(too_large(row.size));
        }
        let bytes = self.cs()?.read(&self.must(MetaKey::Repo)?, &pin, path, limits::FILE_READ_MAX_BYTES).await?;
        match bytes {
            Some(b) => match blob::parse(&b) {
                Some(p) => Err(too_large(p.size)),
                None => Ok(Some(b)),
            },
            None => Ok(None),
        }
    }

    /// Files at `main`'s pin under `prefix`: `[{path, size}]`.
    pub(crate) fn list_main(&self, prefix: &str) -> CellResult<Vec<Value>> {
        let blobs = self.pointer_sizes("main")?;
        Ok(self
            .tree_rows("main")?
            .into_iter()
            .filter(|r| r.path.starts_with(prefix))
            .map(|r| match blobs.get(&r.path) {
                Some(size) => json!({ "path": r.path, "size": size, "blob": true }),
                None => json!({ "path": r.path, "size": r.size }),
            })
            .collect())
    }

    /// A file at `main`'s pin: `{path, size, sha, commit}` (`sha` is its git
    /// blob, what a compare-and-swap names); `None` when absent.
    pub(crate) async fn stat_main(&self, path: &str) -> CellResult<Option<Value>> {
        let (Some(pin), Some(_)) = (self.pin("main")?, self.tree_row("main", path)?) else { return Ok(None) };
        let head = self.cs()?.head(&self.must(MetaKey::Repo)?, &pin, path).await?;
        Ok(head.map(|h| json!({ "path": path, "size": h.size, "sha": h.blob_sha, "commit": h.last_commit_sha })))
    }

    /// The app facet's `Files` capability's read (calls.rs `FilesRead`):
    /// a file's bytes at `main`, 404 when there is none.
    pub(crate) async fn files_read(&self, path: &str) -> CellResult<Response> {
        match self.read_main(path).await? {
            Some(bytes) => Ok(Response::from_bytes(bytes)?),
            None => Err(CellError::new(ErrorCode::NotFound, format!("no file {path}"))),
        }
    }

    /// Authoritative live `Sharing::only_you()` check for an owned `sessions`
    /// archive shard (`calls::SessionArchivePrivacy`), exposing only a boolean
    /// without leaking invite emails, invite counts, or member lists.
    pub(crate) fn session_archive_privacy(&self, req: SessionArchivePrivacy) -> CellResult<bool> {
        if self.meta(MetaKey::CreatedAt)?.is_none() {
            return Ok(false);
        }
        if self.kind()? != FragmentKind::Sessions {
            return Ok(false);
        }
        if self.meta(MetaKey::Owner)?.as_deref() != Some(req.owner.as_str()) {
            return Ok(false);
        }
        Ok(self.sharing_counts()?.only_you())
    }

    /// Fences a `replaceFrom` move off this `sessions` archive shard directly
    /// in `CodeStorage` (`calls::FenceSessionMove`), establishing strict
    /// storage-outcome mutual exclusion with any already-admitted
    /// `session_commit` even if that writer paused past expiry or across a
    /// `Principal` DO restart, or if its `EndSessionCommit` response was lost.
    ///
    /// Runs without acquiring `self.sharing` or `self.plane` (no private
    /// conversation data is written, and the source shard may already be
    /// shared or have a stalled commit waiting on `plane`/`CodeStorage`).
    pub(crate) async fn fence_session_move(&self, req: FenceSessionMove) -> CellResult<FenceSessionMoveAnswer> {
        if self.meta(MetaKey::CreatedAt)?.is_none()
            || self.kind()? != FragmentKind::Sessions
            || self.meta(MetaKey::Owner)?.as_deref() != Some(req.owner.as_str())
        {
            return Err(CellError::new(
                ErrorCode::Conflict,
                "source session archive shard is no longer owned; reload and retry",
            )
            .because(Reason::PlacementStale));
        }
        // `session_commit` always completes `repo_ready()` (persisting
        // `MetaKey::Repo`) BEFORE calling `BeginSessionCommit`. If this shard
        // has no repo yet, no writer can have been admitted past
        // `BeginSessionCommit`, and Phase 1 already revoked the old lease in
        // `Principal` SQLite.
        let Some(repo) = self.meta(MetaKey::Repo)? else {
            return Ok(FenceSessionMoveAnswer::Fenced);
        };
        let cs = self.cs()?;
        for _ in 0..FENCE_ATTEMPTS {
            let head = cs.branch_head(&repo, "main").await?;
            if let Some(h) = head.as_deref() {
                let mut present = Vec::new();
                for key in &req.keys {
                    if cs.head(&repo, h, &session::session_path(key)).await?.is_some() {
                        present.push(key.clone());
                    }
                }
                if !present.is_empty() {
                    return Ok(FenceSessionMoveAnswer::AlreadyPresent { keys: present });
                }
            }
            let nonce = js::random_hex::<16>();
            let fence_bytes = format!("{{\"fence\":\"{nonce}\"}}\n").into_bytes();
            let expected = head.as_deref().unwrap_or(ZERO_SHA);
            let changes = [FileChange::Upsert { path: SESSION_FENCE_PATH, bytes: &fence_bytes }];
            let pack = commit_pack("main", Some(expected), "session placement move fence", ("fragment", "fragment@fragment.internal"), &changes);
            match cs.commit(&repo, pack).await? {
                crate::cs::Packed::Landed(tip) => {
                    let now = SqlStorageValue::Integer(js::now_ms());
                    self.exec(
                        "INSERT OR IGNORE INTO own_commits (sha, depth, at) VALUES (?, ?, ?)",
                        vec![tip.as_str().into(), SqlStorageValue::Integer(0), now],
                    )?;
                    return Ok(FenceSessionMoveAnswer::Fenced);
                }
                crate::cs::Packed::Moved | crate::cs::Packed::Unchanged => {
                    // Another writer moved `main` between our `branch_head`
                    // read and the fence commit: loop to re-check whether any
                    // moving `sessions/<key>.json` landed on `main`!
                    continue;
                }
            }
        }
        Err(CellError::new(
            ErrorCode::Conflict,
            "source session archive main kept moving while fencing placement move; reload and retry",
        )
        .because(Reason::PlacementStale))
    }

    async fn held_session_commit(&self) {
        if !self.cfg.test_hooks {
            return;
        }
        for _ in 0..TEST_HOLD_SESSION_MAX_MS / TEST_HOLD_SESSION_POLL_MS {
            if !self.test_hold_session_commit.get().0 {
                break;
            }
            self.test_hold_session_commit.set((true, true));
            Delay::from(Duration::from_millis(TEST_HOLD_SESSION_POLL_MS)).await;
        }
        self.test_hold_session_commit.set((self.test_hold_session_commit.get().0, false));
    }

    /// `POST /api/f/{name}/sessions/commit`: atomically commits a batch of
    /// private Session Archive files (`sessions/<key>.json`, `files/...`,
    /// `index/<kind>.json`) to `main` while enforcing:
    /// 1. Caller is the archive's owner (or their own agent acting `for=<owner>` at editor+).
    /// 2. Fragment is `kind = "sessions"` and strictly private (`Sharing::only_you()`),
    ///    held under `self.sharing` across the `CodeStorage` commit so concurrent
    ///    member/invite/visibility changes cannot interleave with the write.
    /// 3. Whenever any `sessions/<key>.json` conversation file is written, `lease`
    ///    is verified and locked against the owner's `Principal` DO across the
    ///    `CodeStorage` commit (`BeginSessionCommit` / `EndSessionCommit`), AND
    ///    `CodeStorage::commit` is strictly CAS-guarded by `cas_head` captured
    ///    before `BeginSessionCommit`, so a `replaceFrom` move's Git-ref fence
    ///    atomically rejects any writer paused past expiry or across a DO restart.
    pub(crate) async fn session_commit(&self, caller: &Caller, body: SessionCommitRequest) -> CellResult<Response> {
        self.require(caller, false, Role::Editor)?;
        if self.kind()? != FragmentKind::Sessions {
            return Err(CellError::invalid("only a sessions archive fragment accepts private session archive commits"));
        }
        let owner = self.must(MetaKey::Owner)?;
        let signed = caller.signed.as_ref().ok_or_else(|| CellError::new(ErrorCode::Unauthenticated, "sign this request"))?;
        if signed.other_asker().is_some() {
            return Err(CellError::new(
                ErrorCode::Forbidden,
                "an agent commits private session archives only for its owner, never for someone else who asked it",
            ));
        }
        match signed.identity.kind {
            IdentityKind::Person if signed.identity.id == owner => {}
            IdentityKind::Agent if signed.identity.owner.as_deref() == Some(owner.as_str()) && signed.acting_for.as_deref() == Some(owner.as_str()) => {}
            IdentityKind::Agent => {
                return Err(CellError::new(
                    ErrorCode::Forbidden,
                    "an agent must act for the archive owner (?for=<owner>) to commit private session archive batches",
                ));
            }
            IdentityKind::Person => {
                return Err(CellError::new(ErrorCode::Forbidden, "only the archive owner may commit private session archive batches"));
            }
        }
        if body.files.is_empty() || body.files.len() > limits::SESSION_COMMIT_FILES_MAX {
            return Err(CellError::invalid(format!("files must contain between 1 and {} entries", limits::SESSION_COMMIT_FILES_MAX)));
        }
        if body.message.trim().is_empty() || body.message.chars().count() > 512 {
            return Err(CellError::invalid("commit message must be 1 to 512 characters"));
        }
        if let Some(head) = body.expected_head.as_deref() {
            if !core_cs::is_sha(head) {
                return Err(CellError::invalid(format!("expectedHead {head:?} is not a git commit sha")));
            }
        }
        let mut decoded: Vec<(RepoPath, Vec<u8>)> = Vec::with_capacity(body.files.len());
        let mut seen_paths: HashSet<String> = HashSet::with_capacity(body.files.len());
        let mut keys: Vec<String> = Vec::new();
        let mut total_bytes: usize = 0;
        for f in &body.files {
            let path = RepoPath::parse(&f.path).map_err(|not| CellError::invalid(not.to_string()))?;
            let p = path.as_str();
            let allowed = if let Some(key) = session::key_of_path(p) {
                if !session::valid_key(key) {
                    return Err(CellError::invalid(format!("{p:?} does not name a valid session archive key")));
                }
                keys.push(key.to_string());
                true
            } else if let Some(kind) = p.strip_prefix("index/").and_then(|s| s.strip_suffix(".json")) {
                session::Kind::parse(kind).is_some()
            } else {
                p.starts_with("files/")
            };
            if !allowed {
                return Err(CellError::invalid(format!("{p:?} is not a session archive path (sessions/<key>.json, index/<kind>.json, or files/...)")));
            }
            if !seen_paths.insert(p.to_string()) {
                return Err(CellError::invalid(format!("duplicate path {p:?} in session commit batch")));
            }
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(f.base64.as_bytes())
                .map_err(|e| CellError::invalid(format!("{p}: invalid base64 ({e})")))?;
            total_bytes = total_bytes.saturating_add(bytes.len());
            if total_bytes > limits::SESSION_COMMIT_RAW_MAX_BYTES {
                return Err(CellError::too_large("the session commit files", total_bytes, limits::SESSION_COMMIT_RAW_MAX_BYTES));
            }
            decoded.push((path, bytes));
        }
        let lease = body.lease.clone().unwrap_or_default();
        if !keys.is_empty() && lease.is_empty() {
            return Err(CellError::invalid("a placement lease is required when committing conversation files"));
        }

        let life = self.life()?;
        self.writable().await?;
        self.same_life(life, "while its ledger was asked")?;
        let repo = self.repo_ready().await?;
        self.same_life(life, "while its repository was prepared")?;
        let who = self.caller_id(caller)?.to_string();
        let asker = caller.signed.as_ref().and_then(|s| s.acting_for.clone());
        let shard = self.name()?;
        let commit_id = js::random_hex::<16>();

        // Lock order: `sharing` -> `plane`. Holding `self.sharing` across the
        // privacy check, Principal lease check, and CodeStorage commit guarantees
        // no concurrent member/invite/visibility mutation can share the shard
        // before or during this commit.
        let _sharing = self.sharing.lock().await;
        self.same_life(life, "while waiting for sharing gate")?;
        self.require_only_you()?;
        // Capture the exact CAS target BEFORE `BeginSessionCommit` so even a
        // caller that passed `expectedHead: null` (e.g., before a `SeedsLater`
        // shard materialized its template commit) is strictly CAS-guarded in
        // `CodeStorage` against any subsequent `replaceFrom` fence commit.
        let cs = self.cs()?;
        let cas_head: String = match body.expected_head.as_deref() {
            Some(h) => h.to_string(),
            None => cs.branch_head(&repo, "main").await?.unwrap_or_else(|| ZERO_SHA.to_string()),
        };
        if !keys.is_empty() {
            crate::principal::ask(
                &self.env,
                &owner,
                &crate::principal::calls::BeginSessionCommit {
                    shard: shard.clone(),
                    lease: lease.clone(),
                    keys: keys.clone(),
                    commit_id: commit_id.clone(),
                },
            )
            .await?;
            self.held_session_commit().await;
        }

        let outcome: CellResult<(String, bool)> = async {
            self.same_life(life, "while verifying placement lease")?;
            self.require_only_you()?;
            self.stamp_others(&who, asker.as_deref())?;
            let (author_name, author_email) = author(&who);
            let changes: Vec<FileChange<'_>> = decoded
                .iter()
                .map(|(path, bytes)| FileChange::Upsert { path: path.as_str(), bytes })
                .collect();
            let pack = commit_pack("main", Some(&cas_head), &body.message, (&author_name, &author_email), &changes);
            let held = self.plane.lock().await;
            let now = SqlStorageValue::Integer(js::now_ms());
            let landed = match cs.commit(&repo, pack).await? {
                crate::cs::Packed::Landed(tip) => {
                    self.exec(
                        "INSERT OR IGNORE INTO own_commits (sha, depth, at) VALUES (?, ?, ?)",
                        vec![tip.as_str().into(), SqlStorageValue::Integer(0), now],
                    )?;
                    (tip, false)
                }
                crate::cs::Packed::Moved => {
                    return Err(CellError::new(
                        ErrorCode::Conflict,
                        "archive main moved before this batch committed; rebase and retry",
                    )
                    .because(Reason::HeadMoved));
                }
                crate::cs::Packed::Unchanged => {
                    let tip = cs
                        .branch_head(&repo, "main")
                        .await?
                        .ok_or_else(|| CellError::host("code.storage: nothing to commit to a main that is gone"))?;
                    (tip, true)
                }
            };
            drop(held);
            Ok(landed)
        }
        .await;

        if !keys.is_empty() {
            let committed = outcome.is_ok();
            let drop_end = self.cfg.test_hooks && committed && self.test_drop_session_end.replace(false);
            if !drop_end {
                let _ = crate::principal::ask(
                    &self.env,
                    &owner,
                    &crate::principal::calls::EndSessionCommit {
                        shard,
                        lease,
                        keys,
                        commit_id,
                        committed,
                    },
                )
                .await;
            }
        }
        drop(_sharing);

        let (commit, unchanged) = outcome?;
        if let Err(e) = self.interpret(&["main"]).await {
            self.event("files.refresh-failed", &e.message, json!({ "commit": commit }));
            self.may_lag().await?;
        }
        json_response(&SessionCommitAnswer { commit, unchanged })
    }
}
