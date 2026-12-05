//! How the platform's notices say amounts and times (FIN-458): one way for
//! every owner's words (`computer::said`), so a person reads $5.03, 3.2 GB
//! and 12 minutes the same wherever they are told.

use std::collections::HashMap;

use fragment_proto::notice::{Announcement, AnnouncementAudience, AnnouncementCreate, Notice, NoticeAction, NoticeList};
use serde::{Deserialize, Serialize};

use crate::price::USD;

/// A changelog target (`FRAGMENT_CHANGELOG_FRAGMENT`, the deploy config's
/// `changelog_fragment`) is at most this long.
pub const CHANGELOG_TARGET_MAX_BYTES: usize = 256;
pub const ANNOUNCEMENT_TITLE_MAX_CHARS: usize = 120;
pub const ANNOUNCEMENT_TEXT_MAX_CHARS: usize = 500;
pub const ANNOUNCEMENT_LABEL_MAX_CHARS: usize = 48;
pub const ANNOUNCEMENT_OPEN_MAX_BYTES: usize = 512;
pub const ANNOUNCEMENTS_LIST_MAX: usize = 100;
pub const ANNOUNCEMENT_EXPIRES_MAX_MS: i64 = 10 * 365 * 24 * 3_600 * 1_000;
pub const NOTICE_ID_MAX_BYTES: usize = 128;
pub const NOTICE_READ_BATCH_MAX: usize = 100;
pub const NOTICE_ACKS_MAX: usize = 500;

/// Where a deployment's changelog fragment lives: either a fragment on this
/// deployment (`<label>--<suffix>`, resolved on its fragment suffix) or an
/// external `https://` URL (so a preview may point at production's changelog).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangelogTarget {
    Fragment(String),
    Url(String),
}

impl ChangelogTarget {
    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim().trim_end_matches('/');
        if s.is_empty() || s.len() > CHANGELOG_TARGET_MAX_BYTES {
            return None;
        }
        if fragment_proto::valid_fragment_name(s) {
            return Some(ChangelogTarget::Fragment(s.to_string()));
        }
        if !s.starts_with("https://") || !s.bytes().all(|b| (0x21..=0x7e).contains(&b) && !b"\"<>'\\;,".contains(&b)) {
            return None;
        }
        let parsed = url::Url::parse(s).ok()?;
        if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() || parsed.query().is_some() || parsed.fragment().is_some() {
            return None;
        }
        let origin = parsed.origin().ascii_serialization();
        if !crate::frames::is_origin(&origin) {
            return None;
        }
        let host = parsed.host_str()?;
        if !host.contains('.') || host.starts_with('.') || host.ends_with('.') {
            return None;
        }
        let path = parsed.path().trim_end_matches('/');
        let canonical = if path.is_empty() { origin } else { format!("{origin}{path}") };
        Some(ChangelogTarget::Url(canonical))
    }

    /// The external `https://host[:port]` origin when this target is an
    /// external URL (for the shell's `frame-src` CSP). `None` for a local
    /// fragment name, which `*.<host_suffix>` already permits.
    pub fn external_origin(&self) -> Option<String> {
        let ChangelogTarget::Url(u) = self else { return None };
        let parsed = url::Url::parse(u).ok()?;
        let origin = parsed.origin().ascii_serialization();
        crate::frames::is_origin(&origin).then_some(origin)
    }

    /// Resolves to the full URL for the changelog page (no trailing slash).
    pub fn resolve(&self, origin_of_fragment: impl FnOnce(&str) -> String) -> String {
        match self {
            ChangelogTarget::Fragment(name) => origin_of_fragment(name).trim_end_matches('/').to_string(),
            ChangelogTarget::Url(u) => u.clone(),
        }
    }
}

/// Whether `raw` is a valid `changelog_fragment` config value.
pub fn changelog_target_ok(raw: &str) -> bool {
    ChangelogTarget::parse(raw).is_some()
}

/// Whether `open` is an allowed action target on an operator announcement:
/// `"changelog"`, `"changelog#<anchor>"`, a platform path like `"/settings#settings-connections"`,
/// or an `https://` / `mailto:` link.
pub fn action_open_ok(open: &str) -> bool {
    if open.is_empty() || open.len() > ANNOUNCEMENT_OPEN_MAX_BYTES {
        return false;
    }
    if !open.bytes().all(|b| (0x21..=0x7e).contains(&b) && !b"\"<>'\\".contains(&b)) {
        return false;
    }
    if open == "changelog" {
        return true;
    }
    if let Some(anchor) = open.strip_prefix("changelog#") {
        return !anchor.is_empty() && anchor.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    }
    if open.starts_with('/') && !open.starts_with("//") {
        return true;
    }
    crate::computer::support_url_ok(open)
}

/// Validates and normalizes an operator's new broadcast announcement.
pub fn validate_announcement(mut c: AnnouncementCreate) -> Result<AnnouncementCreate, String> {
    c.title = c.title.trim().to_string();
    if c.title.is_empty() {
        return Err("title is required".into());
    }
    if c.title.chars().count() > ANNOUNCEMENT_TITLE_MAX_CHARS {
        return Err(format!("title is at most {ANNOUNCEMENT_TITLE_MAX_CHARS} characters"));
    }
    c.text = c.text.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    if let Some(t) = &c.text {
        if t.chars().count() > ANNOUNCEMENT_TEXT_MAX_CHARS {
            return Err(format!("text is at most {ANNOUNCEMENT_TEXT_MAX_CHARS} characters"));
        }
    }
    c.action_label = c.action_label.map(|l| l.trim().to_string()).filter(|l| !l.is_empty());
    c.action_open = c.action_open.map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
    match (&c.action_label, &c.action_open) {
        (Some(label), Some(open)) => {
            if label.chars().count() > ANNOUNCEMENT_LABEL_MAX_CHARS {
                return Err(format!("actionLabel is at most {ANNOUNCEMENT_LABEL_MAX_CHARS} characters"));
            }
            if !action_open_ok(open) {
                return Err("actionOpen must be `changelog`, `changelog#<anchor>`, a `/…` path, or an https:/mailto: link".into());
            }
        }
        (None, None) => {}
        _ => return Err("actionLabel and actionOpen must be given together".into()),
    }
    Ok(c)
}

/// Whether `id` is a valid notice ID for read/dismiss acknowledgements.
pub fn valid_notice_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= NOTICE_ID_MAX_BYTES && id.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

/// Resolves an announcement's `action_open` against the deployment's
/// changelog URL (returning `None` if it targets `changelog` and none is configured).
pub fn resolve_action_open(open: &str, changelog_base: Option<&str>) -> Option<String> {
    if open == "changelog" {
        return changelog_base.map(str::to_string);
    }
    if let Some(anchor) = open.strip_prefix("changelog#") {
        return changelog_base.map(|base| format!("{base}#{anchor}"));
    }
    Some(open.to_string())
}

/// Whether `audience` includes a person who holds a seat (`has_seat`).
pub fn audience_matches(audience: AnnouncementAudience, has_seat: bool) -> bool {
    match audience {
        AnnouncementAudience::All => true,
        AnnouncementAudience::Seats => has_seat,
        AnnouncementAudience::Guests => !has_seat,
    }
}

/// Converts a stored `Announcement` into the wire `Notice` every client draws.
pub fn announcement_to_notice(a: &Announcement, changelog_base: Option<&str>) -> Notice {
    let actions = match (&a.action_label, &a.action_open) {
        (Some(label), Some(open)) => resolve_action_open(open, changelog_base)
            .map(|url| NoticeAction::open(label.clone(), url))
            .into_iter()
            .collect(),
        _ => vec![],
    };
    Notice {
        id: format!("announce:{}", a.id),
        kind: a.kind.clone(),
        level: a.level,
        title: a.title.clone(),
        text: a.text.clone(),
        detail: None,
        until: None,
        actions,
        must_answer: false,
        image: None,
        field: None,
        quiet: a.quiet,
        read: false,
        dismissible: true,
        at: Some(a.created_at),
    }
}

/// One person's read/dismiss state for a notice (`PrincipalCell` `notice_acks`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoticeAck {
    pub id: String,
    #[serde(default)]
    pub read_at: Option<i64>,
    #[serde(default)]
    pub dismissed_at: Option<i64>,
}

/// Joins owner `NoticeList` JSON payloads, drops `quiet` notices for clients
/// that did not opt into the bell (`!include_quiet`, keeping older shells and
/// iOS free of undismissible bell-only items), applies per-person read/dismiss
/// acks, and attaches the deployment's changelog URL.
pub fn finalize(owners: &[&[u8]], acks: &[NoticeAck], include_quiet: bool, changelog: Option<String>) -> Option<NoticeList> {
    let mut notices = Vec::new();
    for raw in owners {
        let owner: NoticeList = serde_json::from_slice(raw).ok()?;
        notices.extend(owner.notices);
    }
    let map: HashMap<&str, &NoticeAck> = acks.iter().map(|a| (a.id.as_str(), a)).collect();
    notices.retain(|n| {
        if n.quiet && !include_quiet {
            return false;
        }
        !(n.dismissible && map.get(n.id.as_str()).is_some_and(|a| a.dismissed_at.is_some()))
    });
    for n in &mut notices {
        if map.get(n.id.as_str()).is_some_and(|a| a.read_at.is_some()) {
            n.read = true;
        }
    }
    Some(NoticeList { notices, changelog })
}

/// Dollars as a person reads them: whole ones bare ($20), else to the cent
/// ($5.03), thousands grouped ($1,000.40).
pub fn usd(micros: i64) -> String {
    let sign = if micros < 0 { "-" } else { "" };
    let cents = (micros.unsigned_abs() + 5_000) / 10_000;
    let (whole, frac) = (cents / 100, cents % 100);
    let digits = whole.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(d);
    }
    match micros.unsigned_abs() % USD.unsigned_abs() {
        0 => format!("{sign}${grouped}"),
        _ => format!("{sign}${grouped}.{frac:02}"),
    }
}

/// Bytes as a person reads them: GB to a tenth, under one in whole MB (at
/// least 1).
pub fn size(bytes: u64) -> String {
    const GB: u64 = 1_000_000_000;
    const MB: u64 = 1_000_000;
    if bytes >= GB {
        let tenths = (bytes.saturating_mul(10) + GB / 2) / GB;
        format!("{}.{} GB", tenths / 10, tenths % 10)
    } else {
        format!("{} MB", ((bytes + MB / 2) / MB).max(1))
    }
}

/// A span of time as a person reads it, a count whole and rounded down
/// A day as a notice says it, "November 16", on UTC's calendar: what a
/// date a seat ends on reads as (`registry::said::seat_ends`).
pub fn date(ms: i64) -> String {
    let (_, month, day) = crate::cron::civil(ms.div_euclid(24 * 60 * 60 * 1000));
    format!("{} {day}", crate::schedule::MONTH_NAMES[month as usize - 1])
}

/// ("the 40 minutes before it stopped" reads with any of them): "1 minute"
/// under two, then minutes, hours from two, days from two.
pub fn span(ms: i64) -> String {
    let minutes = ms.max(0) / 60_000;
    let (n, unit) = match minutes {
        0..=1 => return "1 minute".to_string(),
        2..=119 => (minutes, "minutes"),
        120..=2879 => (minutes / 60, "hours"),
        _ => (minutes / 1440, "days"),
    };
    format!("{n} {unit}")
}

/// A provider's name for people: `xai` is xAI, `google-places` Google
/// Places (a provider's name is ASCII: `catalog::valid_name`).
pub fn provider_name(provider: &str) -> String {
    match provider {
        "xai" => "xAI".into(),
        "elevenlabs" => "ElevenLabs".into(),
        "openrouter" => "OpenRouter".into(),
        _ => {
            let mut said = provider.replace('-', " ").into_bytes();
            for i in 0..said.len() {
                if i == 0 || said[i - 1] == b' ' {
                    said[i] = said[i].to_ascii_uppercase();
                }
            }
            String::from_utf8_lossy(&said).into_owned()
        }
    }
}

/// The owners' notice lists, each a `NoticeList` as serde_json writes one
/// (`{"notices":[...]}`), as one list in their order (`GET /api/notices`):
/// read no further than their brackets, so the router decodes no notice
/// and encodes none. `None` if one is not such a list.
pub fn joined(owners: &[&[u8]]) -> Option<Vec<u8>> {
    const HEAD: &[u8] = br#"{"notices":["#;
    let mut out = HEAD.to_vec();
    for owner in owners {
        let items = owner.strip_prefix(HEAD)?.strip_suffix(b"]}")?;
        if !items.is_empty() {
            if out.len() > HEAD.len() {
                out.push(b',');
            }
            out.extend_from_slice(items);
        }
    }
    out.extend_from_slice(b"]}");
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fragment_proto::notice::{Notice, NoticeAction, NoticeLevel, NoticeList};

    /// Goal: the owners' lists, joined as bytes, are the one list a client
    /// reads: every notice of each, in the owners' order, none when none
    /// has any; and an answer that is not a notice list fails the read
    /// rather than passing on as one.
    #[test]
    fn owners_lists_are_joined_as_they_came() {
        let notice = |id: &str, text: &str| Notice {
            id: id.into(),
            kind: "invite".into(),
            level: NoticeLevel::Info,
            title: "Garden plans ]}".into(),
            text: Some(text.into()),
            detail: None,
            until: None,
            actions: vec![NoticeAction::post("Accept", "/api/invites/g/accept", serde_json::json!({}))],
            must_answer: id == "b",
            image: None,
            field: None,
            quiet: false,
            read: false,
            dismissible: false,
            at: None,
        };
        let list = |n: Vec<Notice>| serde_json::to_vec(&NoticeList { notices: n, changelog: None }).expect("a list serializes");
        let (first, second, none) = (list(vec![notice("a", "[one]")]), list(vec![notice("b", "{two}"), notice("c", "")]), list(vec![]));
        let joined = joined(&[&first, &none, &second]).expect("lists join");
        let read: NoticeList = serde_json::from_slice(&joined).expect("one list");
        assert_eq!(read.notices.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
        assert_eq!(read.notices[1], notice("b", "{two}"), "each notice as its owner wrote it");
        assert_eq!(joined, list(vec![notice("a", "[one]"), notice("b", "{two}"), notice("c", "")]), "byte for byte the list made at once");
        assert_eq!(super::joined(&[&none, &none]), Some(none.clone()), "none told");
        assert_eq!(super::joined(&[&first, br#"{"error":"deploying"}"#]), None, "an answer not a list is no list");
        assert_eq!(super::joined(&[br#"{"notices":[],"more":1}"#]), None, "nor a list with more beside it");
    }

    #[test]
    fn dollars_sizes_and_spans() {
        assert_eq!(usd(20_000_000), "$20");
        assert_eq!(usd(5_030_000), "$5.03");
        assert_eq!(usd(1_000_000_000), "$1,000");
        assert_eq!(usd(1_000_400_000), "$1,000.40");
        assert_eq!(usd(1_234_567_890_000), "$1,234,567.89");
        assert_eq!(usd(4_999), "$0.00", "less than half a cent");
        assert_eq!(usd(-2_500_000), "-$2.50");
        assert_eq!(size(3_240_662_016), "3.2 GB");
        assert_eq!(size(420_000_000), "420 MB");
        assert_eq!(size(10), "1 MB");
        assert_eq!(span(0), "1 minute");
        assert_eq!(span(119_999), "1 minute");
        assert_eq!(span(12 * 60_000 + 59_000), "12 minutes");
        assert_eq!(span(119 * 60_000), "119 minutes");
        assert_eq!(span(3 * 3_600_000), "3 hours");
        assert_eq!(span(3 * 86_400_000), "3 days");
        assert_eq!(span(-5), "1 minute", "a clock behind says the least");
        assert_eq!(provider_name("elevenlabs"), "ElevenLabs");
        assert_eq!(provider_name("google-places"), "Google Places");
        assert_eq!(provider_name("perplexity"), "Perplexity");
    }

    #[test]
    fn changelog_target_accepts_fragment_or_https_url() {
        assert_eq!(ChangelogTarget::parse("changelog--k3x9"), Some(ChangelogTarget::Fragment("changelog--k3x9".into())));
        assert_eq!(ChangelogTarget::parse("changelog--k3x9").unwrap().external_origin(), None);
        assert_eq!(
            ChangelogTarget::parse("changelog--k3x9").unwrap().resolve(|n| format!("https://{n}.finite.place")),
            "https://changelog--k3x9.finite.place"
        );
        let ext = ChangelogTarget::parse("https://changelog--k3x9.finite.place/").expect("https url");
        assert_eq!(ext, ChangelogTarget::Url("https://changelog--k3x9.finite.place".into()));
        assert_eq!(ext.external_origin().as_deref(), Some("https://changelog--k3x9.finite.place"));
        assert_eq!(ChangelogTarget::parse("https://A.COM"), Some(ChangelogTarget::Url("https://a.com".into())));
        for bad in [
            "",
            "http://changelog.example.com",
            "javascript:alert(1)",
            "https://user:pass@a.com",
            "https://a.com?x=1",
            "https://a.com#top",
            "not a fragment",
            "https://localhost",
            "https://*.example.com",
            "https://a.b,default-src",
            "https://a.b:9999999",
        ] {
            assert!(!changelog_target_ok(bad), "should reject {bad:?}");
        }
    }

    #[test]
    fn announcement_validation_and_acks() {
        let ok = validate_announcement(AnnouncementCreate {
            title: "  What's new  ".into(),
            text: Some("  Big update  ".into()),
            audience: AnnouncementAudience::Seats,
            level: NoticeLevel::Info,
            quiet: true,
            action_label: Some("What's new".into()),
            action_open: Some("changelog#2026-12-04".into()),
            expires_at: None,
        })
        .expect("valid");
        assert_eq!(ok.title, "What's new");
        assert_eq!(ok.text.as_deref(), Some("Big update"));
        assert!(validate_announcement(AnnouncementCreate { title: " ".into(), ..ok.clone() }).is_err());
        assert!(validate_announcement(AnnouncementCreate { action_open: Some("javascript:alert(1)".into()), ..ok.clone() }).is_err());
        assert!(validate_announcement(AnnouncementCreate { action_label: None, ..ok.clone() }).is_err());

        let ann = Announcement {
            id: "a1".into(),
            kind: "announcement".into(),
            audience: AnnouncementAudience::Seats,
            level: NoticeLevel::Info,
            quiet: true,
            title: ok.title,
            text: ok.text,
            action_label: ok.action_label,
            action_open: ok.action_open,
            created_at: 1_000,
            created_by: "npub1op".into(),
            expires_at: None,
            retracted_at: None,
        };
        let n = announcement_to_notice(&ann, Some("https://changelog--k3x9.finite.place"));
        assert_eq!(n.id, "announce:a1");
        assert!(n.quiet && n.dismissible && !n.read);
        assert_eq!(n.actions[0].open.as_deref(), Some("https://changelog--k3x9.finite.place#2026-12-04"));
        assert!(announcement_to_notice(&ann, None).actions.is_empty(), "no changelog configured drops changelog action");

        let keep = Notice { id: "update:abc".into(), kind: "update".into(), level: NoticeLevel::Info, title: "Update".into(), text: None, detail: None, until: None, actions: vec![], must_answer: false, image: None, field: None, quiet: false, read: false, dismissible: false, at: None };
        let owner1 = serde_json::to_vec(&NoticeList { notices: vec![keep], changelog: None }).unwrap();
        let owner2 = serde_json::to_vec(&NoticeList { notices: vec![n], changelog: None }).unwrap();
        let acks = vec![
            NoticeAck { id: "update:abc".into(), read_at: Some(50), dismissed_at: Some(60) },
            NoticeAck { id: "announce:a1".into(), read_at: Some(50), dismissed_at: Some(60) },
        ];
        let done = finalize(&[&owner1, &owner2], &acks, true, Some("https://changelog--k3x9.finite.place".into())).unwrap();
        assert_eq!(done.notices.len(), 1, "dismissible announcement removed; non-dismissible update kept");
        assert!(done.notices[0].read, "update marked read");
        assert_eq!(done.changelog.as_deref(), Some("https://changelog--k3x9.finite.place"));

        // Older clients (e.g. iOS) that omit `?bell=1` never receive quiet notices.
        let legacy = finalize(&[&owner1, &owner2], &[], false, None).unwrap();
        assert_eq!(legacy.notices.len(), 1);
        assert_eq!(legacy.notices[0].id, "update:abc");
    }
}
