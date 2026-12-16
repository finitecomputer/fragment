//! The Registry's object (`registry/object.rs`): sign-in email allowlist
//! enforcement and operator guest management (`cell/src/registry/allowlist.rs`).

use crate::registry::allowlist::*;
use fragment_core::registry::allowlist::{check_note, normalize_email, ALLOWLIST_MAX};
use fragment_proto::org::{AllowlistEntry, AllowlistRemoved, AllowlistView};
use serde::de::IgnoredAny;
use serde::Deserialize;

use super::calls::Call;
use super::*;

#[derive(Deserialize)]
struct AllowlistRow {
    email: String,
    added_at: i64,
    added_by: String,
    note: Option<String>,
}

impl AllowlistRow {
    fn into_proto(self) -> AllowlistEntry {
        AllowlistEntry { email: self.email, added_at: self.added_at, added_by: self.added_by, note: self.note }
    }
}

fn opt_str(v: Option<&str>) -> SqlStorageValue {
    v.map_or(SqlStorageValue::Null, Into::into)
}

impl RegistryCell {
    /// Enforce the deployment's sign-in allowlist (if configured via
    /// `FRAGMENT_ALLOWED_EMAILS`). Unrestricted deployments return `Ok(())`
    /// with no storage reads. Malformed config fails closed.
    pub(super) fn check_signin_allowed(&self, email: &str) -> CellResult<()> {
        let Some(configured) = self.cfg.allowed_emails.as_ref() else {
            return Ok(());
        };
        let configured = configured
            .as_ref()
            .map_err(|why| CellError::host(format!("FRAGMENT_ALLOWED_EMAILS is invalid: {why}")))?;
        if configured.iter().any(|allowed| allowed == email) {
            return Ok(());
        }
        let guest = self.row::<IgnoredAny>("SELECT 1 FROM signin_allowlist WHERE email = ?", vec![email.into()])?;
        if guest.is_some() {
            return Ok(());
        }
        Err(CellError::new(
            ErrorCode::Forbidden,
            format!("{email} is not on this deployment's sign-in allowlist"),
        ))
    }

    fn configured_allowlist(&self) -> CellResult<Option<&[String]>> {
        match self.cfg.allowed_emails.as_ref() {
            None => Ok(None),
            Some(Ok(list)) => Ok(Some(list.as_slice())),
            Some(Err(why)) => Err(CellError::host(format!("FRAGMENT_ALLOWED_EMAILS is invalid: {why}"))),
        }
    }

    fn allowlist_list(&self) -> CellResult<AllowlistView> {
        let configured_opt = self.configured_allowlist()?;
        let restricted = configured_opt.is_some();
        let configured = configured_opt.map(|s| s.to_vec()).unwrap_or_default();
        let rows: Vec<AllowlistRow> = self.rows(
            "SELECT email, added_at, added_by, note FROM signin_allowlist ORDER BY added_at DESC, email ASC LIMIT ?",
            vec![SqlStorageValue::Integer(ALLOWLIST_MAX as i64)],
        )?;
        Ok(AllowlistView {
            restricted,
            configured,
            added: rows.into_iter().map(AllowlistRow::into_proto).collect(),
        })
    }

    fn allowlist_add(&self, b: AllowlistAddCall) -> CellResult<AllowlistEntry> {
        let email = normalize_email(&b.email)
            .ok_or_else(|| CellError::invalid(format!("invalid email address {:?}", b.email)))?;
        let note = check_note(b.note).map_err(CellError::invalid)?;
        let now = js::now_ms();
        let existing = self.row::<IgnoredAny>("SELECT 1 FROM signin_allowlist WHERE email = ?", vec![email.as_str().into()])?;
        if existing.is_none() {
            let count = self.count("SELECT COUNT(*) AS n FROM signin_allowlist", vec![])?;
            if count as usize >= ALLOWLIST_MAX {
                return Err(CellError::invalid(format!(
                    "at most {ALLOWLIST_MAX} operator-added allowlist emails; remove an older entry first"
                )));
            }
        }
        self.exec(
            "INSERT INTO signin_allowlist (email, added_at, added_by, note) VALUES (?, ?, ?, ?)
             ON CONFLICT(email) DO UPDATE SET added_at = excluded.added_at, added_by = excluded.added_by, note = excluded.note",
            vec![email.as_str().into(), SqlStorageValue::Integer(now), b.by.as_str().into(), opt_str(note.as_deref())],
        )?;
        let detail = note.as_deref().unwrap_or("guest access");
        self.log_admin(&b.by, "allowlist-add", &email, detail)?;
        Ok(AllowlistEntry { email, added_at: now, added_by: b.by, note })
    }

    fn allowlist_remove(&self, b: AllowlistRemoveCall) -> CellResult<AllowlistRemoved> {
        let email = normalize_email(&b.email)
            .ok_or_else(|| CellError::invalid(format!("invalid email address {:?}", b.email)))?;
        let deleted = self.rows::<IgnoredAny>(
            "DELETE FROM signin_allowlist WHERE email = ? RETURNING email",
            vec![email.as_str().into()],
        )?;
        let removed = !deleted.is_empty();
        let configured = self.configured_allowlist()?;
        let restricted = configured.is_some();
        let in_configured = configured.is_some_and(|list| list.iter().any(|allowed| allowed == &email));
        let sessions_revoked = if removed && restricted && !in_configured {
            let now = js::now_ms();
            // Exclude key-owned parent sessions (`device_key IS NOT NULL`) so
            // approved CLI/native device keys keep their separate lifecycle
            // instead of leaving a revoked parent behind for `key_parent()`.
            let revoked = self.rows::<IgnoredAny>(
                "UPDATE sessions SET revoked_at = ?
                 WHERE revoked_at IS NULL
                   AND device_key IS NULL
                   AND identity IN (SELECT identity FROM subjects WHERE email = ?)
                 RETURNING hash",
                vec![SqlStorageValue::Integer(now), email.as_str().into()],
            )?;
            revoked.len() as u64
        } else {
            0
        };
        if removed {
            let detail = if sessions_revoked > 0 {
                format!("revoked {sessions_revoked} session(s)")
            } else {
                "removed".into()
            };
            self.log_admin(&b.by, "allowlist-remove", &email, &detail)?;
        }
        Ok(AllowlistRemoved { email, removed, sessions_revoked })
    }

    pub(super) fn allowlist_route(&self, path: &str, bytes: &[u8]) -> Option<CellResult<Response>> {
        Some(match path {
            AllowlistListCall::PATH => reply::<AllowlistListCall>(self.allowlist_list()),
            AllowlistAddCall::PATH => reply::<AllowlistAddCall>(body(bytes).and_then(|b| self.allowlist_add(b))),
            AllowlistRemoveCall::PATH => reply::<AllowlistRemoveCall>(body(bytes).and_then(|b| self.allowlist_remove(b))),
            _ => return None,
        })
    }
}
