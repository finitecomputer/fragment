//! Operator-published broadcast announcements (`/api/admin/notifications`),
//! stored once in the Registry and merged into `GET /api/notices` per person
//! (filtered by audience and join time, with per-person read/dismiss acks kept
//! in each person's `PrincipalCell`).

use fragment_core::notice::{announcement_to_notice, validate_announcement, AnnouncementRecipient, ANNOUNCEMENTS_LIST_MAX, ANNOUNCEMENT_EXPIRES_MAX_MS};
use fragment_proto::notice::{Announcement, AnnouncementAudience, AnnouncementCreate, AnnouncementList, Notice, NoticeLevel};
use serde::{Deserialize, Serialize};

use super::calls::Call;
use super::orgs::not_found;
use super::*;

/// `POST /announcements/new`: an operator creates a broadcast announcement.
#[derive(Serialize, Deserialize)]
pub(crate) struct AnnouncementNew {
    pub by: String,
    pub announcement: AnnouncementCreate,
}

impl Call for AnnouncementNew {
    const PATH: &'static str = "/announcements/new";
    type Answer = Announcement;
}

/// `POST /announcements/list`: newest announcements (active and retracted).
#[derive(Serialize, Deserialize)]
pub(crate) struct AnnouncementListCall {}

impl Call for AnnouncementListCall {
    const PATH: &'static str = "/announcements/list";
    type Answer = AnnouncementList;
}

/// `POST /announcements/retract`: retract an announcement so no one sees it.
#[derive(Serialize, Deserialize)]
pub(crate) struct AnnouncementRetract {
    pub by: String,
    pub id: String,
}

impl Call for AnnouncementRetract {
    const PATH: &'static str = "/announcements/retract";
    type Answer = Announcement;
}

#[derive(Deserialize)]
struct AnnouncementRow {
    id: String,
    kind: String,
    audience: String,
    level: String,
    quiet: i64,
    title: String,
    text: Option<String>,
    action_label: Option<String>,
    action_open: Option<String>,
    created_at: i64,
    created_by: String,
    expires_at: Option<i64>,
    retracted_at: Option<i64>,
}

const COLUMNS: &str = "id, kind, audience, level, quiet, title, text, action_label, action_open, created_at, created_by, expires_at, retracted_at";

impl AnnouncementRow {
    fn into_proto(self) -> CellResult<Announcement> {
        let audience = AnnouncementAudience::parse(&self.audience)
            .ok_or_else(|| CellError::host(format!("announcements.audience of {} is {:?}", self.id, self.audience)))?;
        let level = match self.level.as_str() {
            "info" => NoticeLevel::Info,
            "warn" => NoticeLevel::Warn,
            other => return Err(CellError::host(format!("announcements.level of {} is {other:?}", self.id))),
        };
        Ok(Announcement {
            id: self.id,
            kind: self.kind,
            audience,
            level,
            quiet: self.quiet != 0,
            title: self.title,
            text: self.text,
            action_label: self.action_label,
            action_open: self.action_open,
            created_at: self.created_at,
            created_by: self.created_by,
            expires_at: self.expires_at,
            retracted_at: self.retracted_at,
        })
    }
}

fn level_str(level: NoticeLevel) -> &'static str {
    match level {
        NoticeLevel::Info => "info",
        NoticeLevel::Warn => "warn",
    }
}

fn opt_str(v: Option<&str>) -> SqlStorageValue {
    v.map_or(SqlStorageValue::Null, Into::into)
}

fn opt_i64(v: Option<i64>) -> SqlStorageValue {
    v.map_or(SqlStorageValue::Null, SqlStorageValue::Integer)
}

#[derive(Deserialize)]
struct CreatedRow {
    created_at: i64,
}

impl RegistryCell {
    fn announcement_row(&self, id: &str) -> CellResult<Announcement> {
        let row: AnnouncementRow = self
            .row(&format!("SELECT {COLUMNS} FROM announcements WHERE id = ?"), vec![id.into()])?
            .ok_or_else(|| not_found(format!("no announcement {id}")))?;
        row.into_proto()
    }

    fn announcement_new(&self, b: AnnouncementNew) -> CellResult<Announcement> {
        let a = validate_announcement(b.announcement).map_err(CellError::invalid)?;
        let now = js::now_ms();
        let active = self.count(
            "SELECT COUNT(*) AS n FROM announcements WHERE retracted_at IS NULL AND (expires_at IS NULL OR expires_at > ?)",
            vec![SqlStorageValue::Integer(now)],
        )?;
        if active as usize >= ANNOUNCEMENTS_LIST_MAX {
            return Err(CellError::invalid(format!(
                "at most {ANNOUNCEMENTS_LIST_MAX} active announcements at once; retract an older one first"
            )));
        }
        if let Some(exp) = a.expires_at {
            if exp <= now {
                return Err(CellError::invalid("expiresAt must be in the future"));
            }
            if exp > now.saturating_add(ANNOUNCEMENT_EXPIRES_MAX_MS) {
                return Err(CellError::invalid("expiresAt is too far in the future"));
            }
        }
        let id = format!("ann_{}", hex::encode(js::random_bytes::<8>()));
        let kind = if a.action_open.as_deref().is_some_and(|u| u == "changelog" || u.starts_with("changelog#")) {
            "release"
        } else {
            "announcement"
        };
        self.exec(
            "INSERT INTO announcements (id, kind, audience, level, quiet, title, text, action_label, action_open, created_at, created_by, expires_at, retracted_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL)",
            vec![
                id.as_str().into(),
                kind.into(),
                a.audience.as_str().into(),
                level_str(a.level).into(),
                SqlStorageValue::Integer(i64::from(a.quiet)),
                a.title.as_str().into(),
                opt_str(a.text.as_deref()),
                opt_str(a.action_label.as_deref()),
                opt_str(a.action_open.as_deref()),
                SqlStorageValue::Integer(now),
                b.by.as_str().into(),
                opt_i64(a.expires_at),
            ],
        )?;
        // Bound historical rows without ever silently evicting live announcements:
        // only retracted or already-expired rows past ANNOUNCEMENTS_LIST_MAX are pruned.
        self.exec(
            "DELETE FROM announcements
             WHERE id != ?
               AND (retracted_at IS NOT NULL OR (expires_at IS NOT NULL AND expires_at <= ?))
               AND id NOT IN (
                 SELECT id FROM announcements
                 ORDER BY (retracted_at IS NULL AND (expires_at IS NULL OR expires_at > ?)) DESC, created_at DESC, id DESC
                 LIMIT ?
               )",
            vec![
                id.as_str().into(),
                SqlStorageValue::Integer(now),
                SqlStorageValue::Integer(now),
                SqlStorageValue::Integer(ANNOUNCEMENTS_LIST_MAX as i64),
            ],
        )?;
        self.log_admin(&b.by, "announcement-new", &id, &format!("{} ({})", a.title, a.audience.as_str()))?;
        self.announcement_row(&id)
    }

    fn announcement_list(&self) -> CellResult<AnnouncementList> {
        let now = js::now_ms();
        // Keep every live non-expired announcement ahead of retracted/expired history
        // so all active broadcasts are always visible and retractable in /admin.
        let rows = self.rows::<AnnouncementRow>(
            &format!(
                "SELECT {COLUMNS} FROM announcements
                 ORDER BY (retracted_at IS NULL AND (expires_at IS NULL OR expires_at > ?)) DESC, created_at DESC, id DESC
                 LIMIT ?"
            ),
            vec![SqlStorageValue::Integer(now), SqlStorageValue::Integer(ANNOUNCEMENTS_LIST_MAX as i64)],
        )?;
        let announcements = rows.into_iter().map(AnnouncementRow::into_proto).collect::<CellResult<Vec<_>>>()?;
        Ok(AnnouncementList { announcements })
    }

    fn announcement_retract(&self, b: AnnouncementRetract) -> CellResult<Announcement> {
        let existing = self.announcement_row(&b.id)?;
        if existing.retracted_at.is_none() {
            let now = js::now_ms();
            self.exec("UPDATE announcements SET retracted_at = ? WHERE id = ?", vec![SqlStorageValue::Integer(now), b.id.as_str().into()])?;
            self.log_admin(&b.by, "announcement-retract", &b.id, &existing.title)?;
        }
        self.announcement_row(&b.id)
    }

    /// Active broadcast announcements eligible for `person` (`created_at >= person.created_at`,
    /// audience matches `recipient`, and placement matches `include_quiet`), converted into
    /// wire `Notice` items with absolute `action.open` URLs.
    pub(super) fn announcements_for(
        &self,
        person: &str,
        recipient: AnnouncementRecipient,
        include_quiet: bool,
        changelog_base: Option<&str>,
    ) -> CellResult<Vec<Notice>> {
        let Some(joined) = self.row::<CreatedRow>("SELECT created_at FROM identities WHERE id = ?", vec![person.into()])? else {
            return Ok(vec![]);
        };
        let now = js::now_ms();
        let quiet_clause = if include_quiet { "" } else { "AND quiet = 0" };
        let rows = match recipient.sql_role() {
            Some(role) => self.rows::<AnnouncementRow>(
                &format!(
                    "SELECT {COLUMNS} FROM announcements
                     WHERE retracted_at IS NULL
                       AND (expires_at IS NULL OR expires_at > ?)
                       AND created_at >= ?
                       AND audience IN ('all', ?)
                       {quiet_clause}
                     ORDER BY created_at DESC, id DESC"
                ),
                vec![SqlStorageValue::Integer(now), SqlStorageValue::Integer(joined.created_at), role.into()],
            )?,
            None => self.rows::<AnnouncementRow>(
                &format!(
                    "SELECT {COLUMNS} FROM announcements
                     WHERE retracted_at IS NULL
                       AND (expires_at IS NULL OR expires_at > ?)
                       AND created_at >= ?
                       AND audience = 'all'
                       {quiet_clause}
                     ORDER BY created_at DESC, id DESC"
                ),
                vec![SqlStorageValue::Integer(now), SqlStorageValue::Integer(joined.created_at)],
            )?,
        };
        let platform = self.cfg.platform();
        rows.into_iter().map(|row| Ok(announcement_to_notice(&row.into_proto()?, &platform, changelog_base))).collect()
    }

    /// Active broadcast announcements eligible by `created_at` and placement for
    /// a person without a Registry seat (`mine.seat == None`), leaving audience
    /// matching (`seats` vs `guests`) to `notices::route` once the person's
    /// actual ledger standing is known.
    pub(super) fn announcements_unseated(&self, person: &str, include_quiet: bool) -> CellResult<Vec<Announcement>> {
        let Some(joined) = self.row::<CreatedRow>("SELECT created_at FROM identities WHERE id = ?", vec![person.into()])? else {
            return Ok(vec![]);
        };
        let now = js::now_ms();
        let quiet_clause = if include_quiet { "" } else { "AND quiet = 0" };
        let rows = self.rows::<AnnouncementRow>(
            &format!(
                "SELECT {COLUMNS} FROM announcements
                 WHERE retracted_at IS NULL
                   AND (expires_at IS NULL OR expires_at > ?)
                   AND created_at >= ?
                   {quiet_clause}
                 ORDER BY created_at DESC, id DESC"
            ),
            vec![SqlStorageValue::Integer(now), SqlStorageValue::Integer(joined.created_at)],
        )?;
        rows.into_iter().map(AnnouncementRow::into_proto).collect()
    }

    pub(super) fn announcements_route(&self, path: &str, bytes: &[u8]) -> Option<CellResult<Response>> {
        match path {
            AnnouncementNew::PATH => Some(reply::<AnnouncementNew>(body(bytes).and_then(|b| self.announcement_new(b)))),
            AnnouncementListCall::PATH => Some(reply::<AnnouncementListCall>(body::<AnnouncementListCall>(bytes).and_then(|_| self.announcement_list()))),
            AnnouncementRetract::PATH => Some(reply::<AnnouncementRetract>(body(bytes).and_then(|b| self.announcement_retract(b)))),
            _ => None,
        }
    }
}
