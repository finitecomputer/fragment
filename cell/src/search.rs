//! A fragment's half of search (docs/api.md, Search; the person's half is
//! principal.rs): it sends the text of its messages to the lists of its
//! people, the members who are not agents (agents need no search).
//!
//! It is the index's delivery again, for a log instead of a row:
//!
//! - **The log.** A record appended to a channel every member may read
//!   (its read role `viewer` or weaker) whose body is a message with text
//!   (`fragment_core::search::record_text`) is written to `search_log` in
//!   the same turn as the record, numbered `n` (never reused while the
//!   fragment lives). The log keeps its newest
//!   `limits::SEARCH_ENTRIES_PER_FRAGMENT_MAX`, as a person's list does. A
//!   channel only some members may read is never searched (decision 9 is
//!   about chats, and both of a chat's channels are every member's).
//! - **The fence.** Every list's row names the channels searched now
//!   (`searched`, read at each send), and a list keeps, and takes, only
//!   their messages. An install that changes them (a channel's read role
//!   tightened past `viewer`, a channel gone, a new one) drops the log's
//!   messages of the channels no longer searched and sends every row again
//!   (`search_fence`). Release chat messages are delivered only after the
//!   person's join, under that grant. Received copies survive leaving.
//! - **The outbox.** Each person holds a cursor, `search_outbox`: the last
//!   `n` their list took. It follows their index row (`index_change`): made
//!   at 0 when a role is named, gone with the role. On leaving a release
//!   chat, the removal saves the unsent chat range in `chat_departures`
//!   first. The index outbox drains it under the old grant, even on rejoin. A
//!   cursor behind the log is due (`next_at`); one caught up is idle
//!   (`NULL`) until the log grows. The alarm sends each due cursor its next
//!   batch (`flush_search`, after the index's, so a new member's row is
//!   there first); a failure, or a list that holds no role yet, waits with
//!   the outboxes' backoff (`fragment_core::backoff`). A batch sent twice
//!   adds nothing twice: the list keys each entry by `(fragment, n)`.

use fragment_core::search;
use fragment_proto::{limits, Role};
use serde::Deserialize;
use serde_json::Value;
use worker::*;

use crate::error::{CellError, CellResult};
use crate::fragment::{FragmentCell, MetaKey};
use crate::js;
use crate::principal::calls::{SearchApplied, SearchBatch, SearchEntry};

/// Due cursors one flush sends a batch to (more wait for the next pass,
/// the alarm armed again at once).
const FLUSH_PEOPLE_MAX: i64 = 32;
/// How long a flush holds the cursors it is sending: another flush skips
/// them meanwhile, and a flush that died lets them go after this.
pub(crate) const CLAIM_MS: i64 = 60_000;

/// Whether a channel read by `read` is searched: every member may read it.
fn searched(read: Role) -> bool {
    read <= Role::Viewer
}

/// A due cursor, as a flush claims it.
#[derive(Deserialize)]
struct Cursor {
    principal: String,
    sent: i64,
    attempts: i64,
}

impl FragmentCell {
    /// Logs a record's text for search, when it is a message's on a channel
    /// every member may read (`read`). Runs in its append's turn.
    pub(crate) fn log_search(&self, read: Role, channel: &str, seq: i64, at: i64, body: &Value, subject: Option<&str>) -> CellResult<()> {
        if !searched(read) {
            return Ok(());
        }
        let Some(text) = search::record_text(body) else { return Ok(()) };
        assert!(seq >= 1 && text.len() <= limits::SEARCH_TEXT_MAX_BYTES, "a logged record has a place and bounded text");
        self.exec(
            "INSERT INTO search_log (channel, seq, at, text, subject) VALUES (?, ?, ?, ?, ?)",
            vec![channel.into(), SqlStorageValue::Integer(seq), SqlStorageValue::Integer(at), text.into(), subject.map_or(SqlStorageValue::Null, Into::into)],
        )?;
        self.exec(
            "DELETE FROM search_log WHERE n <= (SELECT MAX(n) FROM search_log) - ?",
            vec![SqlStorageValue::Integer(limits::SEARCH_ENTRIES_PER_FRAGMENT_MAX)],
        )?;
        // the idle cursors are behind now; one backing off keeps its wait.
        // Waking one is what needs the alarm: a cursor already due has it
        // armed, since every arming counts every due cursor (`arm`).
        let woke = self.rows("UPDATE search_outbox SET next_at = ? WHERE next_at IS NULL RETURNING principal", vec![SqlStorageValue::Integer(js::now_ms())])?;
        if !woke.is_empty() {
            self.search_woke.set(true);
        }
        Ok(())
    }

    /// The channels its people search, as installed now: those every
    /// member may read (`channel_read_role`). Every list's row names them
    /// (members.rs `flush_index`).
    pub(crate) fn searched_channels(&self) -> CellResult<Vec<String>> {
        let mut out = vec![];
        // bounded by the manifest's channels
        for (channel, decl) in self.declared_channels()? {
            if searched(decl.read) {
                out.push(channel);
            }
        }
        Ok(out)
    }

    /// Fences search to the channels searched now, when they changed since
    /// the rows last named them (an install, or a fragment from before rows
    /// named them): the log drops the messages of the others, and every
    /// list's row is sent again, which drops theirs there. Runs after each
    /// install and before each index flush.
    pub(crate) fn search_fence(&self) -> CellResult<()> {
        let now = serde_json::to_string(&self.searched_channels()?).expect("names serialize");
        // A release chat also needs each person's join on the index row.
        // Re-send pre-upgrade rows even when the channel names didn't change.
        let fence = if self.face_now()?.chat_release { format!("chat:{now}") } else { now.clone() };
        if self.meta(MetaKey::Searched)?.as_deref() == Some(fence.as_str()) {
            return Ok(());
        }
        self.set_meta(MetaKey::Searched, &fence)?;
        self.exec("DELETE FROM search_log WHERE channel NOT IN (SELECT value FROM json_each(?))", vec![now.into()])?;
        self.reindex()
    }

    /// A person's cursor follows their index row: made (from the log's
    /// start) when a role is named and they have none, gone with the role.
    /// An agent member gets none. Runs in the index change's turn.
    pub(crate) fn search_follows(&self, principal: &str, role: Option<Role>) -> CellResult<()> {
        match role {
            Some(_) => self.search_follow_rows("principal = ?", vec![principal.into()]),
            None => self.exec("DELETE FROM search_outbox WHERE principal = ?", vec![principal.into()]),
        }
    }

    /// Each person among the members `who` (a condition on `members`)
    /// picks gets a cursor, as `search_follows` makes one: one statement,
    /// one pass over the members, however many.
    pub(crate) fn search_follow_rows(&self, who: &str, binds: Vec<SqlStorageValue>) -> CellResult<()> {
        let mut all = vec![SqlStorageValue::Integer(js::now_ms())];
        all.extend(binds);
        self.exec(
            &format!(
                "INSERT INTO search_outbox (principal, sent, attempts, next_at)
                 SELECT principal, 0, 0, ? FROM members WHERE ({who}) AND (kind IS NULL OR kind != 'agent')
                 ON CONFLICT (principal) DO NOTHING"
            ),
            all,
        )
    }

    /// When a cursor is next due (for the alarm): the MIN of an index.
    pub(crate) fn search_due_at(&self) -> CellResult<Option<i64>> {
        Ok(self.rows("SELECT MIN(next_at) AS at FROM search_outbox", vec![])?.first().and_then(|r| r["at"].as_i64()))
    }

    /// Sends due cursors their next batch, at most `FLUSH_PEOPLE_MAX` of
    /// them a pass, one batch each. Nothing here fails the alarm: a cursor
    /// whose send fails waits, doubling, and is tried again.
    pub(crate) async fn flush_search(&self) {
        let (Ok(name), Ok(Some(incarnation))) = (self.must(MetaKey::Name), self.meta(MetaKey::CreatedAt)) else { return };
        let Ok(incarnation) = incarnation.parse::<i64>() else { return };
        let now = js::now_ms();
        let claimed: CellResult<Vec<Cursor>> = self.typed(
            "UPDATE search_outbox SET next_at = ? WHERE principal IN
               (SELECT principal FROM search_outbox WHERE next_at <= ? ORDER BY next_at LIMIT ?)
             RETURNING principal, sent, attempts",
            vec![SqlStorageValue::Integer(now + CLAIM_MS), SqlStorageValue::Integer(now), SqlStorageValue::Integer(FLUSH_PEOPLE_MAX)],
        );
        let due = match claimed {
            Ok(due) => due,
            Err(e) => return console_error!("{name}: the search outbox did not read ({:?})", e.code),
        };
        assert!(due.len() as i64 <= FLUSH_PEOPLE_MAX, "a flush sends a bounded set of cursors");
        for cursor in due {
            if let Err(e) = self.send_search(&name, incarnation, &cursor).await {
                console_error!("{name}: search entries for {} did not go ({:?})", cursor.principal, e.code);
            }
        }
    }

    /// One cursor's next batch: sent, then the cursor moves (or idles, or
    /// backs off). Each update names the `sent` it read, so a cursor made
    /// again meanwhile (a member who left and came back) is left as made.
    async fn send_search(&self, name: &str, incarnation: i64, cursor: &Cursor) -> CellResult<()> {
        assert!(cursor.sent >= 0 && cursor.attempts >= 0, "a cursor counts up from 0");
        // Read the grant and its messages in the same turn, before the send.
        // Never guess a missing boundary, even for a cursor claimed before a leave.
        let (chat_grant, after) = if self.face_now()?.chat_release {
            let Some((version, after)) = self.join_boundary(&cursor.principal, "chat")? else { return Ok(()) };
            // A channel absent at join has no provable start. A NULL bound
            // skips it and lets the cursor deliver other channels and idle.
            (Some(version), after.map_or(SqlStorageValue::Null, SqlStorageValue::Integer))
        } else {
            (None, SqlStorageValue::Integer(0))
        };
        let entries: Vec<SearchEntry> = self.typed(
            "SELECT n, channel, seq, at, text, subject FROM search_log WHERE n > ? AND (channel != 'chat' OR seq > ?) ORDER BY n LIMIT ?",
            vec![SqlStorageValue::Integer(cursor.sent), after, SqlStorageValue::Integer(limits::SEARCH_BATCH_MAX as i64)],
        )?;
        let Some(last) = entries.last().map(|e| e.n) else {
            return self.exec(
                "UPDATE search_outbox SET next_at = NULL, attempts = 0 WHERE principal = ? AND sent = ?",
                vec![cursor.principal.as_str().into(), SqlStorageValue::Integer(cursor.sent)],
            );
        };
        assert!(last > cursor.sent && entries.len() <= limits::SEARCH_BATCH_MAX, "a batch moves its cursor forward, bounded");
        let batch = SearchBatch { fragment: name.to_string(), incarnation, chat_grant, entries };
        let grant = chat_grant.map_or(SqlStorageValue::Null, SqlStorageValue::Integer);
        match self.deliver_search(&cursor.principal, &batch).await {
            Ok(SearchApplied { member: true, .. }) => {
                let more = !self.rows("SELECT n FROM search_log WHERE n > ? LIMIT 1", vec![SqlStorageValue::Integer(last)])?.is_empty();
                let next_at = if more { SqlStorageValue::Integer(js::now_ms()) } else { SqlStorageValue::Null };
                self.exec(
                    "UPDATE search_outbox SET sent = ?, attempts = 0, next_at = ? WHERE principal = ? AND sent = ?
                     AND (?5 IS NULL OR ?5 = (SELECT version FROM channel_joins WHERE principal = search_outbox.principal))",
                    vec![SqlStorageValue::Integer(last), next_at, cursor.principal.as_str().into(), SqlStorageValue::Integer(cursor.sent), grant],
                )
            }
            // not taken: the list holds no role here yet (its row is on its
            // way, in the index outbox), or the send failed
            refused => {
                let attempts = cursor.attempts + 1;
                self.exec(
                    "UPDATE search_outbox SET attempts = ?, next_at = ? WHERE principal = ? AND sent = ?
                     AND (?5 IS NULL OR ?5 = (SELECT version FROM channel_joins WHERE principal = search_outbox.principal))",
                    vec![
                        SqlStorageValue::Integer(attempts),
                        SqlStorageValue::Integer(js::now_ms() + fragment_core::backoff::outbox_retry_ms(attempts)),
                        cursor.principal.as_str().into(),
                        SqlStorageValue::Integer(cursor.sent),
                        grant,
                    ],
                )?;
                match refused {
                    Err(e) => Err(e),
                    Ok(_) => Err(CellError::new(fragment_proto::ErrorCode::NotFound, "their list holds no role here yet")),
                }
            }
        }
    }

    async fn deliver_search(&self, principal: &str, batch: &SearchBatch) -> CellResult<SearchApplied> {
        crate::principal::ask(&self.env, principal, batch).await
    }
}
