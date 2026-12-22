//! Optional deployment sign-in email allowlist (`FRAGMENT_ALLOWED_EMAILS`
//! plus operator-added guest rows in the Registry).
//!
//! When a deployment leaves `allowed_emails` empty/unset (production), anyone
//! with a verified email may sign in. When non-empty (team branch previews),
//! only verified emails on the configured list or added by an operator may
//! complete sign-in.

use std::collections::BTreeSet;

/// An email's maximum length in bytes (matches `cell/src/registry/object/signin.rs`).
pub const EMAIL_MAX: usize = 320;

/// Maximum entries allowed in either the deploy-config list or the Registry's
/// operator-added `signin_allowlist` table.
pub const ALLOWLIST_MAX: usize = 256;

/// Maximum characters for an operator's optional note on a guest allowlist row.
pub const NOTE_MAX_CHARS: usize = 160;

/// Normalize and validate an email address for allowlist storage/matching:
/// trimmed and ASCII lowercased, with a non-empty local and domain part around
/// a single `@`, no whitespace, control characters, or commas, and at most
/// `EMAIL_MAX` bytes.
pub fn normalize_email(raw: &str) -> Option<String> {
    let email = raw.trim().to_ascii_lowercase();
    if email.is_empty() || email.len() > EMAIL_MAX {
        return None;
    }
    if email.bytes().any(|b| b.is_ascii_control() || b.is_ascii_whitespace() || b == b',') {
        return None;
    }
    let at = email.find('@')?;
    if at == 0 || at + 1 >= email.len() || email[at + 1..].contains('@') {
        return None;
    }
    Some(email)
}

/// Normalize, validate, deduplicate, and bound a list of configured emails
/// (used by both `xtask` deploy config loading and `FRAGMENT_ALLOWED_EMAILS`).
pub fn normalize_list<S: AsRef<str>>(items: &[S]) -> Result<Vec<String>, String> {
    let mut set = BTreeSet::new();
    for raw in items {
        let s = raw.as_ref();
        let email = normalize_email(s).ok_or_else(|| format!("invalid allowlist email {s:?}"))?;
        set.insert(email);
    }
    if set.len() > ALLOWLIST_MAX {
        return Err(format!("sign-in allowlist has {} entries, past the {ALLOWLIST_MAX} limit", set.len()));
    }
    Ok(set.into_iter().collect())
}

/// Parse a comma-separated `FRAGMENT_ALLOWED_EMAILS` Worker variable.
/// An empty/whitespace-only string returns an empty list (unrestricted).
/// Any non-empty entry that is not a valid email returns an error so the
/// deployment fails closed rather than silently opening sign-in.
pub fn parse_env_list(raw: &str) -> Result<Vec<String>, String> {
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    let parts: Vec<&str> = raw.split(',').collect();
    normalize_list(&parts)
}

/// Validate an optional operator note on an allowlist entry.
pub fn check_note(raw: Option<String>) -> Result<Option<String>, String> {
    let Some(s) = raw else { return Ok(None) };
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err("note must not contain control characters".into());
    }
    if trimmed.chars().count() > NOTE_MAX_CHARS {
        return Err(format!("note is past the {NOTE_MAX_CHARS}-character limit"));
    }
    Ok(Some(trimmed.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_and_deduplicates_emails() {
        assert_eq!(normalize_email("  Alice@Example.COM "), Some("alice@example.com".into()));
        assert_eq!(normalize_email("a+tag@sub.example.com"), Some("a+tag@sub.example.com".into()));
        let list = parse_env_list(" Bob@Example.com , alice@example.com, bob@example.com ").unwrap();
        assert_eq!(list, vec!["alice@example.com", "bob@example.com"]);
    }

    #[test]
    fn rejects_invalid_emails_and_fails_closed() {
        for bad in ["", "   ", "not-an-email", "@example.com", "alice@", "a@b@c.com", "a b@example.com", "a\n@example.com", "a,b@example.com"] {
            assert_eq!(normalize_email(bad), None, "should reject {bad:?}");
        }
        assert!(parse_env_list("alice@example.com, ,bob@example.com").is_err());
        assert!(parse_env_list("alice@example.com,not-an-email").is_err());
        assert!(parse_env_list("   ").unwrap().is_empty());
    }

    #[test]
    fn enforces_allowlist_cap() {
        let too_many: Vec<String> = (0..=ALLOWLIST_MAX).map(|i| format!("u{i}@example.com")).collect();
        assert!(normalize_list(&too_many).is_err());
        let exact: Vec<String> = (0..ALLOWLIST_MAX).map(|i| format!("u{i}@example.com")).collect();
        assert_eq!(normalize_list(&exact).unwrap().len(), ALLOWLIST_MAX);
    }

    #[test]
    fn validates_notes() {
        assert_eq!(check_note(None).unwrap(), None);
        assert_eq!(check_note(Some("   ".into())).unwrap(), None);
        assert_eq!(check_note(Some("  demo for guest ".into())).unwrap(), Some("demo for guest".into()));
        assert!(check_note(Some("line1\nline2".into())).is_err());
        assert!(check_note(Some("x".repeat(NOTE_MAX_CHARS + 1))).is_err());
    }
}
