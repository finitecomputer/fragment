//! Comments on a fragment's pages (docs/api.md, Comments; FIN-205): its
//! members point at an element of its page and leave a note there, for
//! each other and for an agent told to act on it. One store for every
//! app, kept in its `comments` table (Fragment step 19); the pure rules
//! (bounds, who resolves and deletes) are `fragment_core::comment`.
//!
//! Only its members read and write them, signed in: a share link's holder,
//! and anyone on a public app who is not a member, see none. Writing one is
//! an act of one's own (an agent's owner does not comment through their
//! agent's membership). Its editors and owner resolve and reopen threads;
//! an author deletes their own, an editor anyone's.

use fragment_core::comment::{self, Refusal};
use fragment_core::npub;
use fragment_core::permit::Action;
use fragment_proto::{limits, AddComment, Comment, CommentAuthor, CommentList, CommentTarget, ErrorCode, Role, SetComment};
use serde::Deserialize;
use serde_json::json;
use worker::*;

use crate::error::{CellError, CellResult};
use crate::fragment::{decide, json_response, Caller, FragmentCell};
use crate::js;

/// A `comments` row, as the cell wrote it.
#[derive(Deserialize)]
struct Row {
    id: i64,
    reply_to: Option<i64>,
    author: String,
    body: String,
    /// The picker's target, as JSON, on a first comment.
    target: Option<String>,
    live: Option<String>,
    created_at: i64,
    resolved_at: Option<i64>,
    resolved_by: Option<String>,
}

const COLUMNS: &str = "id, reply_to, author, body, target, live, created_at, resolved_at, resolved_by";

impl Row {
    /// Only the cell writes `comments.target`, from a checked target.
    fn target(&self) -> Option<CommentTarget> {
        self.target.as_deref().map(|t| crate::json_text(t).unwrap_or_else(|e| panic!("comments.target is the JSON the cell wrote: {e}")))
    }

    fn view(self) -> Comment {
        Comment {
            target: self.target(),
            id: self.id,
            reply_to: self.reply_to,
            author: npub::display(&self.author),
            text: self.body,
            live: self.live,
            created_at: self.created_at,
            resolved_at: self.resolved_at,
            resolved_by: self.resolved_by.map(|r| npub::display(&r)),
        }
    }
}

fn refused(r: Refusal) -> CellError {
    CellError::new(r.code(), r.to_string())
}

fn comment_id(id: &str) -> CellResult<i64> {
    id.parse::<i64>().ok().filter(|n| *n > 0).ok_or_else(|| CellError::invalid(format!("a comment's id is a number (`fragment comment list`), not {id:?}")))
}

impl FragmentCell {
    /// The caller's role here for comments: a member's, signed in. Reading
    /// them is a member's read; writing, `act`, a member's act of their own.
    fn commenter(&self, caller: &Caller, act: bool) -> CellResult<Role> {
        let facts = self.facts()?;
        let action = if act { Action::Act(Role::Viewer) } else { Action::Read(Role::Viewer) };
        let role = decide(facts.visibility, self.standing(caller, false)?, action)?;
        self.caller_id(caller)?;
        if !comment::takes_comments(self.kind()?) {
            return Err(refused(Refusal::Kind));
        }
        Ok(role)
    }

    fn comment_rows(&self) -> CellResult<Vec<Row>> {
        let rows: Vec<Row> = self.typed(&format!("SELECT {COLUMNS} FROM comments ORDER BY id LIMIT ?"), vec![SqlStorageValue::Integer(limits::COMMENTS_MAX as i64 + 1)])?;
        assert!(rows.len() <= limits::COMMENTS_MAX, "a fragment keeps at most {} comments", limits::COMMENTS_MAX);
        Ok(rows)
    }

    fn comment_row(&self, id: i64) -> CellResult<Row> {
        let rows: Vec<Row> = self.typed(&format!("SELECT {COLUMNS} FROM comments WHERE id = ?"), vec![SqlStorageValue::Integer(id)])?;
        rows.into_iter().next().ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("no comment #{id}")))
    }

    /// `GET /api/f/<name>/comments` (a member): every comment, oldest
    /// first, and the people they name: a person's email to a member, an
    /// agent's title and picture (`people`, as `__people` answers a page).
    pub(crate) async fn comments_api(&self, caller: &Caller) -> CellResult<Response> {
        self.commenter(caller, false)?;
        let comments: Vec<Comment> = self.comment_rows()?.into_iter().map(Row::view).collect();
        let mut ids: Vec<String> = vec![];
        for c in &comments {
            for id in std::iter::once(&c.author).chain(c.resolved_by.iter()) {
                if ids.len() < crate::registry::PROFILES_MAX && !ids.contains(id) {
                    ids.push(id.clone());
                }
            }
        }
        let authors = if ids.is_empty() {
            Default::default()
        } else {
            let emails_of = self.members_among(&ids)?;
            let answer = self.people(ids, emails_of).await?;
            answer
                .profiles
                .into_iter()
                .map(|(id, p)| (npub::display(&id), CommentAuthor { kind: p.kind, email: p.email, title: p.title.or(p.name), picture: p.picture }))
                .collect()
        };
        json_response(&CommentList { comments, authors })
    }

    /// `POST /api/f/<name>/comments` (a member, signed in, and a write):
    /// a comment on an element of a page, or a reply to a thread. Answers
    /// the comment.
    pub(crate) async fn add_comment(&self, caller: &Caller, body: AddComment) -> CellResult<Response> {
        self.commenter(caller, true)?;
        let by = self.caller_id(caller)?.to_string();
        let checked = comment::check(body).map_err(refused)?;
        self.writable().await?;
        if let Some(thread) = checked.reply_to {
            let first = self.comment_row(thread)?;
            if first.reply_to.is_some() {
                return Err(CellError::invalid(format!("comment #{thread} is a reply: reply to its thread's first comment, #{}", first.reply_to.unwrap_or(thread))));
            }
        }
        let kept = self.count_of("SELECT COUNT(*) AS n FROM comments", vec![])?;
        if kept >= limits::COMMENTS_MAX as u64 {
            return Err(CellError::invalid(format!("this app has {kept} comments, the most it may: delete resolved ones first (`fragment comment rm`)")));
        }
        let target = checked.target.as_ref().map(|t| serde_json::to_string(t).expect("a target serializes"));
        let live = self.facts()?.pin_live;
        let reply_to = checked.reply_to.map_or(SqlStorageValue::Null, SqlStorageValue::Integer);
        let rows: Vec<Row> = self.typed(
            &format!("INSERT INTO comments (reply_to, author, body, target, live, created_at) VALUES (?, ?, ?, ?, ?, ?) RETURNING {COLUMNS}"),
            vec![
                reply_to,
                by.as_str().into(),
                checked.text.as_str().into(),
                target.map_or(SqlStorageValue::Null, SqlStorageValue::from),
                live.map_or(SqlStorageValue::Null, SqlStorageValue::from),
                SqlStorageValue::Integer(js::now_ms()),
            ],
        )?;
        let row = rows.into_iter().next().ok_or_else(|| CellError::host("a comment's insert returned no row"))?;
        self.event("comment.added", &format!("comment #{} by {}", row.id, npub::display(&by)), json!({ "comment": row.id, "replyTo": row.reply_to, "by": npub::display(&by) }));
        json_response(&row.view())
    }

    /// `PUT /api/f/<name>/comments/<id>` `{resolved}` (editor): a thread
    /// resolved, or reopened, on its first comment. Asked again, the same
    /// answer.
    pub(crate) async fn set_comment(&self, caller: &Caller, id: &str, body: SetComment) -> CellResult<Response> {
        let role = self.commenter(caller, true)?;
        if !comment::may_resolve(role) {
            return Err(CellError::new(ErrorCode::Forbidden, "its editors and its owner resolve and reopen comments"));
        }
        let by = self.caller_id(caller)?.to_string();
        let id = comment_id(id)?;
        let row = self.comment_row(id)?;
        if let Some(thread) = row.reply_to {
            return Err(CellError::invalid(format!("comment #{id} is a reply: resolve its thread's first comment, #{thread}")));
        }
        self.writable().await?;
        if body.resolved != row.resolved_at.is_some() {
            let (at, who) = if body.resolved { (SqlStorageValue::Integer(js::now_ms()), SqlStorageValue::from(by.as_str())) } else { (SqlStorageValue::Null, SqlStorageValue::Null) };
            self.exec("UPDATE comments SET resolved_at = ?, resolved_by = ? WHERE id = ?", vec![at, who, SqlStorageValue::Integer(id)])?;
            let kind = if body.resolved { "comment.resolved" } else { "comment.reopened" };
            self.event(kind, &format!("comment #{id} {}, by {}", if body.resolved { "resolved" } else { "reopened" }, npub::display(&by)), json!({ "comment": id, "by": npub::display(&by) }));
        }
        json_response(&self.comment_row(id)?.view())
    }

    /// `DELETE /api/f/<name>/comments/<id>` (its author, or an editor): a
    /// comment removed for good, a first comment's replies with it.
    pub(crate) async fn delete_comment(&self, caller: &Caller, id: &str) -> CellResult<Response> {
        let role = self.commenter(caller, true)?;
        let by = self.caller_id(caller)?.to_string();
        let id = comment_id(id)?;
        let row = self.comment_row(id)?;
        if !comment::may_delete(role, row.author == by) {
            return Err(CellError::new(ErrorCode::Forbidden, "a comment is deleted by its author, or by an editor"));
        }
        self.writable().await?;
        self.exec("DELETE FROM comments WHERE id = ? OR reply_to = ?", vec![SqlStorageValue::Integer(id), SqlStorageValue::Integer(id)])?;
        self.event("comment.removed", &format!("comment #{id} removed, by {}", npub::display(&by)), json!({ "comment": id, "by": npub::display(&by) }));
        json_response(&json!({ "removed": id }))
    }
}
