//! A deleted fragment's end (docs/api.md, `DELETE /api/f/{name}`). The
//! delete ends the life in one synchronous step and answers once one round
//! of its members' lists has been told (`INDEX_FLUSH_MAX`, its owner's
//! first). What it leaves (the rest of those lists, the app facet's
//! database, the blobs) the alarm cleans after, each part idempotent and
//! retried with a backoff, so a delete answers as soon at `MEMBERS_MAX`
//! members as at one. Telling 1000 lists in turn before answering took
//! 300 s on the e2e preview (2026-10-06), and the delete then wiped the
//! outbox that held any it failed to tell.
//!
//! The ended life's rows live in tables of their own: the ended lives
//! (one row each, until all is cleaned), the lists each has still to
//! tell, its repo, and an agent fragment's agent (its `host` none
//! once that runs it no more), `migrate::FRAGMENT.kept` (crates/core/
//! migrations/fragment). The delete keeps them while it drops the life's
//! own and makes them again empty, as the life's steps made them
//! (`migrate::remake`): the name is free at once, and a life made again
//! meanwhile is untouched by the old one's cleanup (each list's change
//! names its incarnation, and a list keeps the newer life's row). Once nothing is
//! left to clean, with no life or claim, the object's storage goes whole
//! (`deleteAll`).
//!
//! **An agent fragment's agent goes with it.** Its life's end records its
//! agent (`ended_agents`): the alarm has its host run it no more (its
//! computer's `computer/unassign`, naming that agent, so a life made again
//! under the name and assigned meanwhile keeps its place, the owner's pages
//! told; the platform's runtime object deletes what it kept of it) and the
//! registry name it by the fragment no more (`ForgetAgent`). Until
//! then a deleted agent stayed on its computer: in its owner's agents, a
//! chat's @ roster and Settings, counted in the computer's cap, its guest
//! still running it. A computer gone (its owner's wipe) is done, as an
//! agent unassigned already is (`fragment_core::ended::agent_left`).
//!
//! **Its code.storage repo goes with it** (Paul, 2026-11-18: a delete is
//! when the files are really gone). Its end records the repo beside it
//! (`ended_repos`), which the alarm deletes with the rest, retried as the
//! rest are: the life is cleaned up only once its repo is gone too. A name made again before that delete gets a
//! fresh repo of its own (`fragment_core::codestorage::repo_name`), so
//! the delete never reaches it. A blessed fragment's repo is made at its
//! first file (`seed::Making::SeedsLater`): one whose life ended while
//! code.storage made it is recorded by that seed (`end_repo_of_no_life`).
//!
//! A repo named by its owner (a life made before repos were named by its
//! key, 2026-11-18) goes as one named by its life's key does: no release
//! that names repos so can be rolled back to, so nothing makes that name
//! again (FIN-538). One a delete left before this release waits for a sweep
//! (FIN-540; docs/technical-debt-ledger.md). Nor does a delete reach copies
//! an agent's computer synced, or exports people downloaded.
//!
//! **A SimpleX connector's door goes with it.** Its end records its door
//! (`ended_doors`, Fragment step 13), which the alarm ends (cell/door.mjs
//! `/door/end`: its container, its saves in the bucket, its object's
//! storage), retried as the rest are. A life that installs other code is
//! no door from then on and records its door the same way (plane.rs). A
//! name made again is another life, so another door, never this one.
//!
//! A wipe's end of a life (`end_life_wiped`: docs/api.md, Operators) is the
//! same end, its repo recorded however it is named (a wiped person never
//! makes the name again), and no agent recorded: the wipe empties the
//! computer before (its `computer` step) and the registry's rows after
//! (`registry`). An agent on the platform is recorded all the same: its
//! runtime object is no step of the wipe's.
//!
//! **A try that fails** is told apart (`fragment_core::ended`): a part
//! already gone is done (a repo code.storage says is gone, or was never
//! there); a refusal the same call cannot pass is held at once; anything
//! else is tried again, backing off, until `TRIES_MAX` failed tries hold
//! it. A held part is tried daily, and by each wipe call. Each part's last
//! error is kept (`ended_errors`) and named: the `ended` lever and a
//! wipe's report say what is left of each life and why, so a cleanup that
//! cannot finish says so instead of "still cleaning" (p5, 2026-10-08: a
//! wipe waited on its person's own lists, which refused every change, and
//! nothing said so).
//!
//! **A wipe never waits on the lists it empties.** A wipe's `wipe/end`
//! names the wiped person and their agents; their lists are emptied by the
//! wipe's `lists` step, after this one, and take nothing after (principal.rs,
//! wiped). Their rows here are dropped once tried: a list of theirs that
//! refuses every change (one from before its table had a column master
//! writes) holds no wipe.

use fragment_core::ended::{self as rules, End, Failure};
use fragment_core::host::Host;
use fragment_core::npub;
use fragment_core::seed::Stage;
use fragment_core::wipe::{LifeLeft, LIVES_SHOWN_MAX};
use fragment_proto::{limits, ErrorCode, Identity};
use futures_util::future::join_all;
use serde::Deserialize;
use serde_json::{json, Value};
use worker::*;

use crate::error::{CellError, CellResult};
use crate::fragment::calls::{OwnedEnded, WipeMembership, WipeOwned};
use crate::fragment::{missing, Caller, FragmentCell, MetaKey};
use crate::js;
use crate::members::INDEX_FLUSH_MAX;
use crate::registry::calls;
use crate::routed::Signed;

/// The parts of an ended life whose last error `ended_errors` keeps.
const PART_LISTS: &str = "lists";
const PART_STORED: &str = "stored";
const PART_REPO: &str = "repo";
const PART_AGENT: &str = "agent";
const PART_DOOR: &str = "door";

/// Each ended life, oldest first, and what it has left: its lists still to
/// tell, its app's database or blobs (`stored`), its repo (`repos`), its
/// agent (`agents`), its door (`doors`; none where `ended_doors` is not,
/// `doors_table`), the most failed tries of a part left (`tries`), and the
/// last error of a part left (`part: error`). `attempts` is the stored
/// part's own count.
fn lives_left(doors_table: bool) -> String {
    let (doors, door_tries, door_error) = match doors_table {
        true => (
            "(SELECT COUNT(*) FROM ended_doors d WHERE d.incarnation = e.incarnation)",
            "(SELECT COALESCE(MAX(d.attempts), 0) FROM ended_doors d WHERE d.incarnation = e.incarnation)",
            "OR (x.part = 'door' AND EXISTS (SELECT 1 FROM ended_doors d WHERE d.incarnation = e.incarnation))",
        ),
        false => ("0", "0", ""),
    };
    format!(
        "SELECT e.incarnation, e.name, e.stored, e.attempts,
  (SELECT COUNT(*) FROM ended_index i WHERE i.incarnation = e.incarnation) AS lists,
  (SELECT COUNT(*) FROM ended_repos r WHERE r.incarnation = e.incarnation) AS repos,
  (SELECT COUNT(*) FROM ended_agents a WHERE a.incarnation = e.incarnation) AS agents,
  {doors} AS doors,
  MAX(CASE WHEN e.stored = 1 THEN e.attempts ELSE 0 END,
      (SELECT COALESCE(MAX(i.attempts), 0) FROM ended_index i WHERE i.incarnation = e.incarnation),
      (SELECT COALESCE(MAX(r.attempts), 0) FROM ended_repos r WHERE r.incarnation = e.incarnation),
      (SELECT COALESCE(MAX(a.attempts), 0) FROM ended_agents a WHERE a.incarnation = e.incarnation),
      {door_tries}) AS tries,
  (SELECT x.part || ': ' || x.error FROM ended_errors x WHERE x.incarnation = e.incarnation AND (
      (x.part = 'stored' AND e.stored = 1)
      OR (x.part = 'lists' AND EXISTS (SELECT 1 FROM ended_index i WHERE i.incarnation = e.incarnation))
      OR (x.part = 'repo' AND EXISTS (SELECT 1 FROM ended_repos r WHERE r.incarnation = e.incarnation))
      OR (x.part = 'agent' AND EXISTS (SELECT 1 FROM ended_agents a WHERE a.incarnation = e.incarnation))
      {door_error})
    ORDER BY x.at DESC LIMIT 1) AS error
FROM ended e ORDER BY e.incarnation"
    )
}

/// Ended lives one pass clears the storage of.
const CLEARED_PER_PASS: i64 = 4;
/// Pages of blobs (R2's, up to 1000 keys each) one pass deletes of one life.
const BLOB_PAGES_PER_PASS: usize = 10;
/// Ended lives' repos one pass deletes (one code.storage call each).
const REPOS_PER_PASS: i64 = 4;
/// Ended lives' agents one pass takes off their computers and out of the
/// registry's names (two calls each, at most).
const AGENTS_PER_PASS: i64 = 4;
/// Ended connectors' doors one pass ends (one call each).
const DOORS_PER_PASS: i64 = 4;

/// A life a delete ended: whose list it tells first, and its npub (what
/// the registry's rows of it name: its requests for access).
pub(crate) struct Ended {
    pub(crate) owner: String,
    pub(crate) life: String,
}

/// A list an ended life has still to tell.
#[derive(Deserialize)]
struct Untold {
    incarnation: i64,
    principal: String,
    version: i64,
    attempts: i64,
    name: String,
}

/// An ended life's repo, still to delete.
#[derive(Deserialize)]
struct EndedRepo {
    incarnation: i64,
    repo: String,
    attempts: i64,
}

/// An ended connector's door, still to end.
#[derive(Deserialize)]
struct EndedDoor {
    incarnation: i64,
    door: String,
    attempts: i64,
}

/// An ended life's agent, still to leave its host (`host`, none once it
/// has) and the registry's names.
#[derive(Deserialize)]
struct EndedAgent {
    incarnation: i64,
    identity: String,
    host: Option<String>,
    attempts: i64,
    name: String,
}

/// An ended life whose facet's database or blobs are still to go.
#[derive(Deserialize)]
struct Stored {
    incarnation: i64,
    name: String,
    npub: String,
    facet: String,
    attempts: i64,
    /// It may have written its search index (searchable.rs).
    search: i64,
}

impl FragmentCell {
    /// Ends this life in one synchronous step, with no await: a crash
    /// leaves the life whole, or ended with all its cleanup recorded, and
    /// a delete asked again after an error records nothing twice.
    /// Records what the alarm cleans after (its repo, and an agent
    /// fragment's agent, among it), stops the app, closes the sockets, and
    /// drops the life's tables, made again empty.
    pub(crate) fn end_life(&self) -> CellResult<Ended> {
        self.end(End::Delete)
    }

    /// A wipe's end of this life (docs/api.md, Operators): `end_life`, with
    /// no agent recorded, as the wipe empties its computer and the
    /// registry's names itself; but one on the platform, whose runtime
    /// object the wipe does not reach.
    pub(crate) fn end_life_wiped(&self) -> CellResult<Ended> {
        self.end(End::Wipe)
    }

    /// `end_life`, its agent recorded to leave its computer and the
    /// registry's names (a delete's), or not (a wipe's, which empties
    /// both), and its repo recorded.
    fn end(&self, by: End) -> CellResult<Ended> {
        let [name, created_at, owner, npub, version, identity, host, search, repo, door_template] = self.metas([
            MetaKey::Name,
            MetaKey::CreatedAt,
            MetaKey::Owner,
            MetaKey::Npub,
            MetaKey::IndexVersion,
            MetaKey::AgentIdentity,
            MetaKey::Host,
            MetaKey::Search,
            MetaKey::Repo,
            MetaKey::DoorTemplate,
        ])?;
        let name = name.ok_or_else(|| missing(MetaKey::Name))?;
        let incarnation: i64 = created_at.and_then(|c| c.parse().ok()).ok_or_else(|| missing(MetaKey::CreatedAt))?;
        let owner = owner.ok_or_else(|| missing(MetaKey::Owner))?;
        let npub = npub.ok_or_else(|| missing(MetaKey::Npub))?;
        // a SimpleX connector's door, ended by the alarm (`clear_doors`)
        let door = door_template.filter(|t| t == fragment_core::door::SIMPLEX).and_then(|_| fragment_core::door::door_id(&name, &npub));
        // newer than every change this life sent: each list takes it
        let version = version.and_then(|v| v.parse::<i64>().ok()).unwrap_or(0) + 1;
        let facet = self.app_facet()?;
        let now = SqlStorageValue::Integer(js::now_ms());
        self.exec(
            "INSERT INTO ended (incarnation, name, npub, facet, ended_at, next_at) VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT (incarnation) DO NOTHING",
            vec![SqlStorageValue::Integer(incarnation), name.as_str().into(), npub.as_str().into(), facet.as_str().into(), now.clone(), now.clone()],
        )?;
        // its search index, if it may have written one, ends with it
        // (searchable.rs); recorded where step 5 made the column (an object
        // that refuses its schema still ends, its tables as they are)
        if search.is_some() && self.ended_records_search()? {
            self.exec("UPDATE ended SET search = 1 WHERE incarnation = ?", vec![SqlStorageValue::Integer(incarnation)])?;
        }
        if let Some(door) = &door {
            self.door_ends(incarnation, door)?;
        }
        // its owner's list (an org's, which holds no member row, too),
        // every member's, and any a change still waits for (a member
        // removed whose list was not told yet)
        self.exec(
            "INSERT INTO ended_index (incarnation, principal, version, next_at)
             SELECT ?, principal, ?, ? FROM (SELECT ? AS principal UNION SELECT principal FROM members UNION SELECT principal FROM index_outbox) WHERE true
             ON CONFLICT (incarnation, principal) DO NOTHING",
            vec![SqlStorageValue::Integer(incarnation), SqlStorageValue::Integer(version), now, owner.as_str().into()],
        )?;
        // its repo, deleted by the alarm, however it is named; a life whose
        // repo was not made (a blessed fragment's, made at its first file:
        // `seed::Making::SeedsLater`) records none here, and its seed
        // records one it makes after (`end_repo_of_no_life`)
        if let Some(repo) = &repo {
            assert!(!repo.is_empty(), "a made repo has a name");
            self.exec(
                "INSERT INTO ended_repos (incarnation, repo, next_at) VALUES (?, ?, ?) ON CONFLICT (incarnation) DO NOTHING",
                vec![SqlStorageValue::Integer(incarnation), repo.as_str().into(), SqlStorageValue::Integer(js::now_ms())],
            )?;
        }
        // an agent fragment's agent, whose key was this life's alone: it
        // ran on its host, its owner's computer (decision 13), its own, or
        // the platform, named while it is assigned. Unassigned since, that
        // computer is asked all the same (a no-op): nothing else reaches
        // its row once this life is gone. A wipe empties its computer and
        // the registry's names itself, never what the platform kept
        let platform = host.as_deref() == Some(fragment_core::host::PLATFORM);
        // Its own computer, named its host from its making (runs_on.rs
        // `own`), ends with it on a delete and a wipe alike (Paul,
        // 2026-11-23: a delete deletes its computer and its files at once),
        // though its making stopped short of the assign that named its agent
        // (whose identity is its key's): a wipe's computer step knows only
        // the agents the registry names
        let own = host.as_deref() == Some(fragment_core::computer::default_computer_of(&npub).as_str());
        let identity = match by {
            End::Delete => identity.or_else(|| own.then(|| npub.clone())),
            End::Wipe if own => Some(npub.clone()),
            End::Wipe => identity.filter(|_| platform),
        };
        if let Some(identity) = identity {
            let host = host.unwrap_or_else(|| fragment_core::computer::default_computer_of(&owner));
            self.exec(
                "INSERT INTO ended_agents (incarnation, identity, host, next_at) VALUES (?, ?, ?, ?) ON CONFLICT (incarnation) DO NOTHING",
                vec![SqlStorageValue::Integer(incarnation), identity.as_str().into(), host.as_str().into(), SqlStorageValue::Integer(js::now_ms())],
            )?;
        }
        // its database goes with the alarm; nothing runs in it from now
        if let Err(e) = js::abort_app_facet(&self.raw, &facet, "the fragment was deleted") {
            console_warn!("{name}: stopping the app facet {facet}: {:?}", e.code);
        }
        for ws in self.state.get_websockets() {
            let _ = ws.close(Some(4004), Some("the fragment was deleted"));
        }
        crate::schema::remake(self.sql(), &fragment_core::migrate::FRAGMENT)?;
        // its open request count, held in memory, ends with it (the stored
        // one names its life, which no later life counts: meter.rs)
        *self.meter_open.borrow_mut() = Some(None);
        assert!(self.meta(MetaKey::CreatedAt)?.is_none(), "an ended life leaves no fragment");
        assert_eq!(self.ended_repo_rows(incarnation)?, u64::from(repo.is_some()), "the ended life's repo, if it goes, is recorded beside it");
        Ok(Ended { owner, life: npub })
    }

    fn ended_repo_rows(&self, incarnation: i64) -> CellResult<u64> {
        let rows = self.rows("SELECT COUNT(*) AS n FROM ended_repos WHERE incarnation = ?", vec![SqlStorageValue::Integer(incarnation)])?;
        rows.first().and_then(|r| r["n"].as_u64()).ok_or_else(|| CellError::host("COUNT answered no row"))
    }

    /// A repo a seed made for the life `life`, which ended while
    /// code.storage made it (publish.rs `seed_step`): its end recorded no
    /// repo, so this records it for the alarm to delete, as an end records
    /// one (`ended.repo-of-no-life`), in one synchronous step. The repo is
    /// that life's alone (named by its key): no life made since has it.
    /// Its life's row, if already cleaned up and forgotten, is made again
    /// with nothing left but the repo, so the object's storage is kept
    /// (`forget_ended`) and a wipe waits for it.
    pub(crate) async fn end_repo_of_no_life(&self, life: i64, name: &str, repo: &str) -> CellResult<()> {
        assert!(!repo.is_empty(), "a made repo has a name");
        assert!(self.meta(MetaKey::CreatedAt)?.and_then(|at| at.parse::<i64>().ok()) != Some(life), "only an ended life's repo is recorded as one of no life");
        let (inc, now) = (SqlStorageValue::Integer(life), SqlStorageValue::Integer(js::now_ms()));
        self.exec(
            "INSERT INTO ended (incarnation, name, npub, facet, ended_at, stored, next_at) VALUES (?, ?, '', '', ?, 0, ?) ON CONFLICT (incarnation) DO NOTHING",
            vec![inc.clone(), name.into(), now.clone(), now.clone()],
        )?;
        self.exec("INSERT INTO ended_repos (incarnation, repo, next_at) VALUES (?, ?, ?) ON CONFLICT (incarnation) DO NOTHING", vec![inc, repo.into(), now])?;
        assert_eq!(self.ended_repo_rows(life)?, 1, "the ended life's repo is recorded");
        console_log!("{}", json!({ "event": "ended.repo-of-no-life", "fragment": name, "repo": repo, "incarnation": life }));
        self.schedule().await
    }

    /// How many ended lives this object has still to clean up (a wipe asks:
    /// its fragments are cleaned once none is left).
    pub(crate) fn ended_left(&self) -> CellResult<u64> {
        self.count("SELECT COUNT(*) AS n FROM ended")
    }

    /// When an ended life's cleanup is next due, if one has any left.
    pub(crate) fn ended_due_at(&self) -> CellResult<Option<i64>> {
        let doors = if self.ended_records_doors()? { " UNION ALL SELECT MIN(next_at) FROM ended_doors" } else { "" };
        let rows = self.rows(
            &format!(
                "SELECT MIN(at) AS at FROM (SELECT MIN(next_at) AS at FROM ended_index UNION ALL SELECT MIN(next_at) FROM ended WHERE stored = 1
               UNION ALL SELECT MIN(next_at) FROM ended_repos UNION ALL SELECT MIN(next_at) FROM ended_agents{doors})"
            ),
            vec![],
        )?;
        Ok(rows.first().and_then(|r| r["at"].as_i64()))
    }

    /// The alarm's part: tells a batch of lists, clears what storage is
    /// due, takes the agents off their computers, and forgets each life
    /// with nothing left. Nothing here fails the alarm: what fails waits,
    /// doubling, and is tried again, until it is held
    /// (`fragment_core::ended`).
    pub(crate) async fn drain_ended(&self) {
        self.tell_ended(None).await;
        self.clear_ended().await;
        self.clear_repos().await;
        self.clear_agents().await;
        self.clear_doors().await;
        self.forget_ended().await;
    }

    /// A part's try failed: it waits (or is held) as `fragment_core::ended`
    /// says, by `update` (its `attempts = ?, next_at = ?` first, then
    /// `key`), and its error is kept as the life's last for `part`.
    fn failed_part(&self, incarnation: i64, part: &str, attempts: i64, failure: &Failure, update: &str, key: Vec<SqlStorageValue>) -> CellResult<rules::Retry> {
        let now = js::now_ms();
        let r = rules::after_failure(attempts, failure, now);
        self.exec(update, [vec![SqlStorageValue::Integer(r.attempts), SqlStorageValue::Integer(r.next_at)], key].concat())?;
        self.exec(
            "INSERT INTO ended_errors (incarnation, part, error, at) VALUES (?, ?, ?, ?)
             ON CONFLICT (incarnation, part) DO UPDATE SET error = excluded.error, at = excluded.at",
            vec![SqlStorageValue::Integer(incarnation), part.into(), rules::kept_error(failure.message()).into(), SqlStorageValue::Integer(now)],
        )?;
        Ok(r)
    }

    /// Tells due lists their ended life is gone, at most `INDEX_FLUSH_MAX`,
    /// all at once, `first`'s list first.
    pub(crate) async fn tell_ended(&self, first: Option<&str>) {
        let now = js::now_ms();
        let due: Vec<Untold> = match self.typed(
            "SELECT i.incarnation, i.principal, i.version, i.attempts, e.name FROM ended_index i JOIN ended e USING (incarnation)
             WHERE i.next_at <= ? ORDER BY i.principal = ? DESC, i.next_at LIMIT ?",
            vec![SqlStorageValue::Integer(now), first.unwrap_or("").into(), SqlStorageValue::Integer(INDEX_FLUSH_MAX)],
        ) {
            Ok(due) => due,
            Err(e) => return console_error!("the ended lives' lists did not read ({:?})", e.code),
        };
        assert!(due.len() as i64 <= INDEX_FLUSH_MAX, "a flush tells a bounded batch");
        let told = join_all(due.iter().map(|u| {
            let change = crate::principal::calls::IndexChange::gone(u.name.clone(), u.incarnation, u.version);
            async move { self.tell_index(&u.principal, &change).await }
        }))
        .await;
        let (mut failed, mut first_error) = (0usize, None::<&'static str>);
        for (u, told) in due.iter().zip(told) {
            let key = vec![SqlStorageValue::Integer(u.incarnation), u.principal.as_str().into()];
            let done = match told {
                Ok(()) => self.exec("DELETE FROM ended_index WHERE incarnation = ? AND principal = ?", key),
                Err(failure) => {
                    // the error names whose list it was
                    let failure = match failure {
                        Failure::Transient(m) => Failure::Transient(format!("{}: {m}", u.principal)),
                        Failure::Refused(m) => Failure::Refused(format!("{}: {m}", u.principal)),
                    };
                    failed += 1;
                    // its kind, never its words: those its row keeps (FIN-1108)
                    first_error.get_or_insert(if matches!(failure, Failure::Refused(_)) { "refused" } else { "transient" });
                    let update = "UPDATE ended_index SET attempts = ?, next_at = ? WHERE incarnation = ? AND principal = ?";
                    self.failed_part(u.incarnation, PART_LISTS, u.attempts, &failure, update, key).map(|_| ())
                }
            };
            if let Err(e) = done {
                console_error!("{}: the ended life's row for {} did not write ({:?})", u.name, u.principal, e.code);
            }
        }
        if let Some(first) = first_error {
            // one line a pass, however many failed: the first says why
            let fragment = due.first().map(|u| u.name.as_str());
            console_error!("{}", json!({ "event": "ended.lists-untold", "fragment": fragment, "asked": due.len(), "failed": failed, "first": first }));
        }
    }

    /// Whether its ended lives record their search indexes (`ended.search`,
    /// Fragment step 5): an object that refuses its schema may hold step
    /// 1's `ended`, and ends all the same.
    fn ended_records_search(&self) -> CellResult<bool> {
        Ok(!self.rows("SELECT 1 FROM pragma_table_info('ended') WHERE name = 'search'", vec![])?.is_empty())
    }

    /// Whether it records its connectors' doors to end (`ended_doors`,
    /// Fragment step 13): an object that refuses its schema may not.
    fn ended_records_doors(&self) -> CellResult<bool> {
        Ok(!self.rows("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'ended_doors'", vec![])?.is_empty())
    }

    /// Records the door of this connector's life `incarnation` for the
    /// alarm to end (`clear_doors`): its life's end, or other code
    /// installed (no door again). Once a life: recorded again, nothing.
    pub(crate) fn door_ends(&self, incarnation: i64, door: &str) -> CellResult<()> {
        if !self.ended_records_doors()? {
            return Ok(());
        }
        self.exec(
            "INSERT INTO ended_doors (incarnation, door, next_at) VALUES (?, ?, ?) ON CONFLICT (incarnation) DO NOTHING",
            vec![SqlStorageValue::Integer(incarnation), door.into(), SqlStorageValue::Integer(js::now_ms())],
        )
    }

    /// Deletes the app facet's database and the blobs of each ended life
    /// due, at most `BLOB_PAGES_PER_PASS` pages of blobs each: one with
    /// more is due again at once.
    async fn clear_ended(&self) {
        let search = match self.ended_records_search() {
            Ok(true) => "search",
            Ok(false) => "0 AS search",
            Err(e) => return console_error!("the ended lives did not read ({:?})", e.code),
        };
        let due: Vec<Stored> = match self.typed(
            &format!("SELECT incarnation, name, npub, facet, attempts, {search} FROM ended WHERE stored = 1 AND next_at <= ? ORDER BY next_at LIMIT ?"),
            vec![SqlStorageValue::Integer(js::now_ms()), SqlStorageValue::Integer(CLEARED_PER_PASS)],
        ) {
            Ok(due) => due,
            Err(e) => return console_error!("the ended lives did not read ({:?})", e.code),
        };
        for s in due {
            let cleared = async {
                js::delete_app_facet(&self.raw, &s.facet).await?;
                // its search index, with its database, if it wrote one
                // (searchable.rs): a life that never did wakes none
                if s.search == 1 {
                    self.search_drop(s.incarnation).await?;
                }
                self.delete_blobs_under(&format!("{}/", s.npub), BLOB_PAGES_PER_PASS).await
            }
            .await;
            let inc = SqlStorageValue::Integer(s.incarnation);
            let wrote = match cleared {
                Ok(true) => self.exec("UPDATE ended SET stored = 0 WHERE incarnation = ?", vec![inc]),
                Ok(false) => Ok(()),
                Err(e) => {
                    // the runtime's or R2's: a later try may pass
                    let failure = Failure::Transient(format!("its app's database or blobs ({:?}): {}", e.code, e.message));
                    let update = "UPDATE ended SET attempts = ?, next_at = ? WHERE incarnation = ?";
                    self.failed_part(s.incarnation, PART_STORED, s.attempts, &failure, update, vec![inc]).map(|r| {
                        console_error!("{}: the ended life's facet or blobs did not go (try {})", s.name, r.attempts);
                    })
                }
            };
            if let Err(e) = wrote {
                console_error!("{}: the ended life's row did not write ({:?})", s.name, e.code);
            }
        }
    }

    /// Deletes the repos of the ended lives due, at most
    /// `REPOS_PER_PASS`, and forgets each one code.storage says is gone
    /// (deleted now, before, or never there).
    async fn clear_repos(&self) {
        let due: Vec<EndedRepo> = match self.typed(
            "SELECT incarnation, repo, attempts FROM ended_repos WHERE next_at <= ? ORDER BY next_at LIMIT ?",
            vec![SqlStorageValue::Integer(js::now_ms()), SqlStorageValue::Integer(REPOS_PER_PASS)],
        ) {
            Ok(due) => due,
            Err(e) => return console_error!("the ended lives' repos did not read ({:?})", e.code),
        };
        assert!(due.len() as i64 <= REPOS_PER_PASS, "a pass deletes a bounded batch of repos");
        let cs = match self.cs() {
            Ok(cs) => cs,
            Err(e) => return console_error!("no code.storage to delete the ended lives' repos ({:?})", e.code),
        };
        for r in due {
            let inc = SqlStorageValue::Integer(r.incarnation);
            let wrote = match cs.delete_repo(&r.repo).await {
                Ok(gone) => {
                    console_log!("{}", json!({ "event": "ended.repo-deleted", "repo": r.repo, "incarnation": r.incarnation, "gone": format!("{gone:?}") }));
                    self.exec("DELETE FROM ended_repos WHERE incarnation = ?", vec![inc])
                }
                Err(failure) => {
                    let update = "UPDATE ended_repos SET attempts = ?, next_at = ? WHERE incarnation = ?";
                    self.failed_part(r.incarnation, PART_REPO, r.attempts, &failure, update, vec![inc]).map(|after| {
                        console_error!("the ended life {}'s repo {} did not go (try {}, held: {})", r.incarnation, r.repo, after.attempts, rules::held(after.attempts));
                    })
                }
            };
            if let Err(e) = wrote {
                console_error!("the ended life {}'s repo row did not write ({:?})", r.incarnation, e.code);
            }
        }
    }

    /// The connectors' doors due to end, at most `DOORS_PER_PASS`: each
    /// one's container, saves and storage (cell/door.mjs `/door/end`); its
    /// row goes once its door answers it has ended. An end asked again
    /// ends it again, so a try cut after the door ended is harmless.
    async fn clear_doors(&self) {
        match self.ended_records_doors() {
            Ok(true) => {}
            Ok(false) => return,
            Err(e) => return console_error!("the ended doors did not read ({:?})", e.code),
        }
        let due: Vec<EndedDoor> = match self.typed(
            "SELECT incarnation, door, attempts FROM ended_doors WHERE next_at <= ? ORDER BY next_at LIMIT ?",
            vec![SqlStorageValue::Integer(js::now_ms()), SqlStorageValue::Integer(DOORS_PER_PASS)],
        ) {
            Ok(due) => due,
            Err(e) => return console_error!("the ended doors did not read ({:?})", e.code),
        };
        assert!(due.len() as i64 <= DOORS_PER_PASS, "a pass ends a bounded batch of doors");
        for d in due {
            let inc = SqlStorageValue::Integer(d.incarnation);
            // its connector's life over (or other code installed: a door
            // no more, for good): its last end
            let wrote = match crate::doors::end_door(&self.env, &d.door, true).await {
                Ok(()) => {
                    console_log!("{}", json!({ "event": "ended.door-ended", "door": d.door, "incarnation": d.incarnation }));
                    self.exec("DELETE FROM ended_doors WHERE incarnation = ?", vec![inc])
                }
                Err(failure) => {
                    let update = "UPDATE ended_doors SET attempts = ?, next_at = ? WHERE incarnation = ?";
                    self.failed_part(d.incarnation, PART_DOOR, d.attempts, &failure, update, vec![inc]).map(|after| {
                        console_error!("the ended life {}'s door {} did not end (try {}, held: {})", d.incarnation, d.door, after.attempts, rules::held(after.attempts));
                    })
                }
            };
            if let Err(e) = wrote {
                console_error!("the ended life {}'s door row did not write ({:?})", d.incarnation, e.code);
            }
        }
    }

    /// The ended lives' agents due, at most `AGENTS_PER_PASS`: each one's
    /// computer runs it no more (that agent's row alone: a life made again
    /// under the name keeps its own), then the registry names it by its
    /// fragment no more; its row goes once both are done. Each call is
    /// idempotent, so a try cut between them, or made twice, is harmless;
    /// a computer done is not asked again.
    async fn clear_agents(&self) {
        let due: Vec<EndedAgent> = match self.typed(
            "SELECT a.incarnation, a.identity, a.host, a.attempts, e.name FROM ended_agents a JOIN ended e USING (incarnation)
             WHERE a.next_at <= ? ORDER BY a.next_at LIMIT ?",
            vec![SqlStorageValue::Integer(js::now_ms()), SqlStorageValue::Integer(AGENTS_PER_PASS)],
        ) {
            Ok(due) => due,
            Err(e) => return console_error!("the ended lives' agents did not read ({:?})", e.code),
        };
        assert!(due.len() as i64 <= AGENTS_PER_PASS, "a pass takes a bounded batch of agents");
        for a in due {
            let inc = SqlStorageValue::Integer(a.incarnation);
            let wrote = match self.agent_leaves(&a).await {
                Ok(()) => {
                    console_log!("{}", json!({ "event": "ended.agent-left", "fragment": a.name, "agent": a.identity, "incarnation": a.incarnation }));
                    self.exec("DELETE FROM ended_agents WHERE incarnation = ?", vec![inc])
                }
                Err(failure) => {
                    let update = "UPDATE ended_agents SET attempts = ?, next_at = ? WHERE incarnation = ?";
                    self.failed_part(a.incarnation, PART_AGENT, a.attempts, &failure, update, vec![inc]).map(|after| {
                        console_error!("{}: the ended life's agent {} did not leave (try {}, held: {})", a.name, a.identity, after.attempts, rules::held(after.attempts));
                    })
                }
            };
            if let Err(e) = wrote {
                console_error!("{}: the ended life's agent row did not write ({:?})", a.name, e.code);
            }
        }
    }

    /// One try of an ended agent's leaving: its host's (its computer runs
    /// it no more; the platform deletes what it kept of it), then the
    /// registry's (`fragment_core::ended::agent_left` tells their refusals
    /// apart: none found is done).
    async fn agent_leaves(&self, a: &EndedAgent) -> Result<(), Failure> {
        let here = |e: CellError| Failure::Transient(format!("its row ({:?}): {}", e.code, e.message));
        if let Some(host) = &a.host {
            let left = match Host::parse(host) {
                Some(Host::Computer(computer)) => {
                    let asked = crate::computer::calls::Unassign { fragment: a.name.clone(), identity: Some(a.identity.clone()) };
                    crate::computer::tell(&self.env, &computer, &asked).await
                }
                Some(Host::Platform) => crate::finite_agent::tell(&self.env, &a.identity, &crate::finite_agent::Forget {}).await,
                None => Err(CellError::host(format!("an ended agent's host {host:?} is none"))),
            };
            if let Err(e) = left {
                rules::agent_left(e.code, &format!("its host {host}: {}", e.message))?;
            }
            // its own computer ends with it: its container, its saves and
            // its storage, as a wipe ends one, a call's pages at a time, the
            // rest the next pass's
            if *host == fragment_core::computer::default_computer_of(&a.identity) {
                match crate::computer::call(&self.env, host, &crate::computer::calls::Wipe {}).await {
                    Ok(w) if w.more => return Err(Failure::Transient(format!("its computer {host}'s saves hold more: the next pass deletes on"))),
                    Ok(_) => {}
                    Err(e) => rules::agent_left(e.code, &format!("its computer {host}'s end: {}", e.message))?,
                }
            }
            self.exec("UPDATE ended_agents SET host = NULL WHERE incarnation = ?", vec![SqlStorageValue::Integer(a.incarnation)]).map_err(here)?;
        }
        let forget = calls::ForgetAgent { identity: a.identity.clone(), fragment: a.name.clone() };
        match crate::ask_registry(&self.env, &forget).await {
            Ok(_) => Ok(()),
            Err(e) => rules::agent_left(e.code, &format!("the registry: {}", e.message)),
        }
    }

    /// Forgets each ended life with nothing left to clean. The last one
    /// forgotten, with no life made since and no create claiming the name,
    /// lets the object's storage go whole, as a delete's did before it
    /// answered.
    async fn forget_ended(&self) {
        let doors = match self.ended_records_doors() {
            Ok(true) => "AND NOT EXISTS (SELECT 1 FROM ended_doors d WHERE d.incarnation = ended.incarnation)",
            Ok(false) => "",
            Err(e) => return console_error!("the ended lives were not forgotten ({:?})", e.code),
        };
        let forgot = self.rows(
            &format!(
                "DELETE FROM ended WHERE stored = 0 AND NOT EXISTS (SELECT 1 FROM ended_index i WHERE i.incarnation = ended.incarnation)
               AND NOT EXISTS (SELECT 1 FROM ended_repos r WHERE r.incarnation = ended.incarnation)
               AND NOT EXISTS (SELECT 1 FROM ended_agents a WHERE a.incarnation = ended.incarnation)
               {doors}
             RETURNING name, incarnation, ended_at"
            ),
            vec![],
        );
        let forgot = match forgot {
            Ok(f) => f,
            Err(e) => return console_error!("the ended lives were not forgotten ({:?})", e.code),
        };
        let now = js::now_ms();
        for f in &forgot {
            let (name, ended_at) = (f["name"].as_str().unwrap_or("?"), f["ended_at"].as_i64().unwrap_or(now));
            console_log!("{name}: its life ended at {} is cleaned up, {} ms after its delete", f["incarnation"], now - ended_at);
        }
        if forgot.is_empty() {
            return;
        }
        // their errors with them
        if let Err(e) = self.exec("DELETE FROM ended_errors WHERE incarnation NOT IN (SELECT incarnation FROM ended)", vec![]) {
            console_error!("the ended lives' errors were not forgotten ({:?})", e.code);
        }
        let released = async {
            // a life, or a create's claim that holds, keeps its storage
            if self.stage()? != Stage::Free || !self.rows("SELECT 1 FROM ended LIMIT 1", vec![])?.is_empty() {
                return Ok(false);
            }
            self.state.storage().delete_all().await?;
            // its storage gone whole, `_schema` with it: every step again
            // (current from now, if it refused its schema: schema.rs)
            self.schema.made_again(&self.raw, self.sql(), &fragment_core::migrate::FRAGMENT, &self.state.id().to_string())?;
            Ok::<bool, CellError>(true)
        }
        .await;
        if let Err(e) = released {
            console_error!("an ended fragment's storage was not released ({:?})", e.code);
        }
    }

    /// The test lever `ended` (ops.rs): each ended life, and what is left
    /// of its cleanup (`lists`, `stored`, `repos`, `agents`, `doors`, the most failed `tries`
    /// of a part left, whether one is `held`, and its last `error`). It
    /// answers on an object with no life.
    pub(crate) fn ended_view(&self) -> CellResult<Value> {
        let lives = self.rows(&format!("{} LIMIT ?", lives_left(self.ended_records_doors()?)), vec![SqlStorageValue::Integer(LIVES_SHOWN_MAX as i64)])?;
        let lives: Vec<Value> = lives
            .into_iter()
            .map(|mut l| {
                let tries = l["tries"].as_i64().unwrap_or(0);
                l["held"] = json!(rules::held(tries));
                l
            })
            .collect();
        Ok(json!({ "ended": lives, "dueAt": self.ended_due_at()? }))
    }

    /// What each ended life has left (at most `LIVES_SHOWN_MAX`), as a
    /// wipe's report says it.
    fn ended_lives(&self) -> CellResult<Vec<LifeLeft>> {
        #[derive(Deserialize)]
        struct Row {
            incarnation: i64,
            stored: i64,
            lists: i64,
            repos: i64,
            tries: i64,
            error: Option<String>,
        }
        let rows: Vec<Row> = self.typed(&format!("{} LIMIT ?", lives_left(self.ended_records_doors()?)), vec![SqlStorageValue::Integer(LIVES_SHOWN_MAX as i64)])?;
        assert!(rows.len() <= LIVES_SHOWN_MAX, "a bounded few lives");
        Ok(rows
            .into_iter()
            .map(|r| LifeLeft {
                incarnation: r.incarnation,
                lists: u64::try_from(r.lists).unwrap_or(0),
                stored: r.stored == 1,
                repo: r.repos > 0,
                tries: u64::try_from(r.tries).unwrap_or(0),
                error: r.error,
            })
            .collect())
    }

    /// A wipe empties the lists of the person it wipes and of their agents
    /// (its `lists` step, after its cleanup): this object's ended lives do
    /// not wait to tell them, once tried.
    fn forget_wiped_lists(&self, owner: &str, agents: &[String]) -> CellResult<()> {
        let whom: Vec<&str> = std::iter::once(owner).chain(agents.iter().map(String::as_str)).collect();
        let whom = serde_json::to_string(&whom).map_err(|e| CellError::host(format!("the wiped principals: {e}")))?;
        self.exec("DELETE FROM ended_index WHERE principal IN (SELECT value FROM json_each(?))", vec![whom.into()])
    }

    /// A wipe's call is the retry: every part of every ended life here is
    /// due now, held ones too (`fragment_core::ended`), one try a call.
    pub(crate) fn ended_due_now(&self) -> CellResult<()> {
        let now = SqlStorageValue::Integer(js::now_ms());
        self.exec("UPDATE ended_index SET next_at = ?1 WHERE next_at > ?1", vec![now.clone()])?;
        self.exec("UPDATE ended SET next_at = ?1 WHERE stored = 1 AND next_at > ?1", vec![now.clone()])?;
        self.exec("UPDATE ended_repos SET next_at = ?1 WHERE next_at > ?1", vec![now.clone()])?;
        if self.ended_records_doors()? {
            self.exec("UPDATE ended_doors SET next_at = ?1 WHERE next_at > ?1", vec![now.clone()])?;
        }
        self.exec("UPDATE ended_agents SET next_at = ?1 WHERE next_at > ?1", vec![now])
    }

    /// A wipe's end of a fragment its person owns (`calls::WipeOwned`;
    /// docs/api.md, Operators): its life ended for them (`end_life_wiped`),
    /// and what one pass of its alarm would clean, cleaned now, every part
    /// due at once (a wipe's call is the retry). Again, with no life, it
    /// only cleans: a wipe asks until nothing is left. A fragment someone
    /// else owns is refused (403), and nothing of it changes.
    pub(crate) async fn wipe_owned(&self, b: WipeOwned) -> CellResult<OwnedEnded> {
        if !npub::is_identity(&b.owner) || !b.agents.iter().all(|a| npub::is_identity(a)) {
            return Err(CellError::invalid("a wipe names the owner and their agents by identity"));
        }
        if b.agents.len() as u64 > limits::AGENTS_PER_OWNER_MAX {
            return Err(CellError::invalid(format!("a wipe names at most {} agents", limits::AGENTS_PER_OWNER_MAX)));
        }
        // a life ends between the plane's steps, never inside one
        // (fragment.rs `delete`): held until it has ended
        let held = self.plane.lock().await;
        let [created_at, owner, name] = self.metas([MetaKey::CreatedAt, MetaKey::Owner, MetaKey::Name])?;
        let ended_now = match (created_at, owner) {
            (None, _) => None,
            (Some(_), Some(owner)) if fragment_core::permit::owner_is(&b.owner, &owner) => Some((self.end_life_wiped()?, owner)),
            (Some(_), Some(_)) => return Err(CellError::new(ErrorCode::Forbidden, format!("{} is someone else's: a wipe ends only its person's", name.unwrap_or_default()))),
            (Some(_), None) => return Err(missing(MetaKey::Owner)),
        };
        drop(held);
        let ended = ended_now.is_some();
        if let Some((ended, owner)) = ended_now {
            console_log!("{}", json!({ "event": "wipe.fragment-ended", "fragment": name, "owner": owner }));
            self.tell_ended(Some(&ended.owner)).await;
            if let Some(name) = &name {
                self.forget_invites(name, &ended.life).await;
            }
        }
        // the lists the wipe empties itself: tried once (just now, or
        // by an earlier call or pass), never waited on
        self.forget_wiped_lists(&b.owner, &b.agents)?;
        if !ended {
            // a wipe's call is the retry: every part due now
            self.ended_due_now()?;
        }
        // what one pass of the alarm cleans, now; the rest is its
        self.drain_ended().await;
        self.schedule().await?;
        let left = self.ended_left()?;
        let lives = if left > 0 { self.ended_lives()? } else { vec![] };
        assert!(!ended || self.meta(MetaKey::CreatedAt)?.is_none(), "an ended life leaves no fragment");
        assert!(lives.len() as u64 <= left, "each life named is one left");
        Ok(OwnedEnded { ended, left, lives })
    }

    /// A wipe's leave (`calls::WipeMembership`): who leaves, as a member
    /// leaves (their membership, subscriptions and the browsers' pushes
    /// they asked for go). Whether they were a member (false when it is gone).
    pub(crate) async fn wipe_membership(&self, b: WipeMembership) -> CellResult<bool> {
        if !npub::is_identity(&b.principal) {
            return Err(CellError::invalid("a wipe's leave names who leaves by identity"));
        }
        if self.meta(MetaKey::CreatedAt)?.is_none() {
            return Ok(false);
        }
        // the browsers they asked pushes for here, member or not
        self.exec("DELETE FROM push_subs WHERE principal = ?", vec![b.principal.as_str().into()])?;
        // as themselves: leaving is any member's own (members.rs)
        let identity = Identity { id: b.principal.clone(), kind: b.kind, owner: None, held: None, admin_of: None };
        let url = url::Url::parse("https://fragment.internal/wipe/leave").expect("a constant URL parses");
        let caller = Caller { signed: Some(Signed::new(identity, None)), unresolved: None, url, site: false };
        let left = match self.remove_member(&caller, "me").await {
            Ok(_) => true,
            Err(e) if e.code == ErrorCode::NotFound => false,
            Err(e) => return Err(e),
        };
        assert!(self.member_role(&b.principal)?.is_none(), "who left is no member");
        Ok(left)
    }
}
