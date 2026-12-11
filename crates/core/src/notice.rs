//! How the platform's notices say amounts and times (FIN-458): one way for
//! every owner's words (`computer::said`), so a person reads $5.03, 3.2 GB
//! and 12 minutes the same wherever they are told.

use std::collections::{HashMap, HashSet};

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
/// Longest emitted notice ID is `asked:<63-byte fragment>:<63-byte npub>` (133 bytes);
/// keep generous headroom so no owner-emitted notice ID is ever rejected by ack routes.
pub const NOTICE_ID_MAX_BYTES: usize = 256;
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
        let s = raw.trim();
        if s.is_empty() || s.len() > CHANGELOG_TARGET_MAX_BYTES {
            return None;
        }
        let name = s.trim_end_matches('/');
        if fragment_proto::valid_fragment_name(name) {
            return Some(ChangelogTarget::Fragment(name.to_string()));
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
        // a path of its own is kept as configured, its trailing slash too (a
        // host may serve only `/releases/`); the root is the origin
        let path = parsed.path();
        let canonical = if path == "/" { origin } else { format!("{origin}{path}") };
        Some(ChangelogTarget::Url(canonical))
    }

    /// Resolves to the full URL for the changelog page: a fragment's origin,
    /// or the configured URL as written (its root as its origin).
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
/// platform origin and changelog URL (returning `None` if it targets `changelog`
/// and none is configured). Relative `/…` paths are resolved against
/// `platform_origin` so `NoticeAction.open` always obeys its `https:`/`mailto:`
/// wire contract (including iOS `openURL`), while the shell still opens
/// same-origin Settings paths in-app.
pub fn resolve_action_open(open: &str, platform_origin: &str, changelog_base: Option<&str>) -> Option<String> {
    if open == "changelog" {
        return changelog_base.map(str::to_string);
    }
    if let Some(anchor) = open.strip_prefix("changelog#") {
        return changelog_base.map(|base| format!("{base}#{anchor}"));
    }
    if open.starts_with('/') && !open.starts_with("//") {
        return Some(format!("{}{open}", platform_origin.trim_end_matches('/')));
    }
    Some(open.to_string())
}

/// How a person's entitlement maps to broadcast announcement audiences,
/// matching `/api/seat` (`orgs.rs`): active Registry seats and unseated users
/// whose ledger is not a guest (`!ledger_guest`) are `ActiveSeat`; lapsed
/// Registry seats are neither active seats nor guests (`LapsedSeat`, receiving
/// `"all"` broadcasts only); unseated users whose ledger is a guest are `Guest`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnnouncementRecipient {
    ActiveSeat,
    LapsedSeat,
    Guest,
}

impl AnnouncementRecipient {
    pub fn classify(seat_good: Option<bool>, ledger_guest: bool) -> Self {
        match seat_good {
            Some(true) => Self::ActiveSeat,
            Some(false) => Self::LapsedSeat,
            None if !ledger_guest => Self::ActiveSeat,
            None => Self::Guest,
        }
    }

    /// Secondary audience value besides `"all"` that matches this recipient in SQL.
    pub fn sql_role(self) -> Option<&'static str> {
        match self {
            Self::ActiveSeat => Some("seats"),
            Self::Guest => Some("guests"),
            Self::LapsedSeat => None,
        }
    }

    pub fn matches(self, audience: AnnouncementAudience) -> bool {
        match audience {
            AnnouncementAudience::All => true,
            AnnouncementAudience::Seats => self == Self::ActiveSeat,
            AnnouncementAudience::Guests => self == Self::Guest,
        }
    }
}

/// An operator announcement's notice id: this, then the announcement's own.
/// Such a notice is left out of a read while its reader is outside its
/// audience (a seat lapsed, a guest seated), so its absence is no end of it:
/// `finalize` keeps its read ack (bounded as every one is, by
/// `NOTICE_ACKS_MAX`) for when it reaches them again (FIN-1113).
pub const ANNOUNCEMENT_ID_PREFIX: &str = "announce:";

/// Converts a stored `Announcement` into the wire `Notice` every client draws.
pub fn announcement_to_notice(a: &Announcement, platform_origin: &str, changelog_base: Option<&str>) -> Notice {
    let actions = match (&a.action_label, &a.action_open) {
        (Some(label), Some(open)) => resolve_action_open(open, platform_origin, changelog_base)
            .map(|url| NoticeAction::open(label.clone(), url))
            .into_iter()
            .collect(),
        _ => vec![],
    };
    Notice {
        id: format!("{ANNOUNCEMENT_ID_PREFIX}{}", a.id),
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
        agent: None,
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

/// One stale read-only acknowledgement snapshotted during `GET /api/notices`,
/// carrying its observed `read_at` so `PrincipalCell` deletes only if the row
/// is still read-only at that exact timestamp (never racing a newer read or dismissal).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StaleAck {
    pub id: String,
    pub read_at: i64,
}

/// Output of [`finalize`]: the wire `NoticeList` plus any stale read-only
/// acknowledgements that `PrincipalCell` can safely forget.
#[derive(Debug, Clone, PartialEq)]
pub struct FinalizedNotices {
    pub list: NoticeList,
    pub stale_acks: Vec<StaleAck>,
}

/// Durable freshness watermarks for recurring notices whose wire `id` can stay
/// stable across escalations or recurrences (`"credit"`, and the hour's
/// `"spending"`: `crate::ledger::said::SPENDING_ID`).
/// A read or dismissal older than its watermark (`read_at < since`,
/// `dismissed_at < since`) does not mark the newer occurrence as read, nor
/// hide it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct FreshSince {
    pub credit_at: Option<i64>,
    pub spending_at: Option<i64>,
}

impl FreshSince {
    fn for_notice(&self, id: &str) -> Option<i64> {
        if id == "credit" {
            self.credit_at
        } else if id == crate::ledger::said::SPENDING_ID {
            self.spending_at
        } else {
            None
        }
    }
}

/// Joins owner `NoticeList` JSON payloads, computes stale read-only acks whose
/// notice is no longer emitted by any owner, never an announcement's
/// (`ANNOUNCEMENT_ID_PREFIX`), carrying their observed `read_at` for race-free
/// cleanup (while dismissed rows stay intact under `PrincipalCell`'s
/// independent cap), resolves any relative `/…` action links against `platform_origin`, applies per-person
/// read/dismiss acks (honoring `fresh` watermarks so escalated or recurred ledger
/// warnings arrive unread durably), and attaches the deployment's changelog URL.
pub fn finalize(
    owners: &[&[u8]],
    acks: &[NoticeAck],
    platform_origin: &str,
    changelog: Option<String>,
    fresh: FreshSince,
) -> Option<FinalizedNotices> {
    let mut notices = Vec::new();
    for raw in owners {
        let owner: NoticeList = serde_json::from_slice(raw).ok()?;
        notices.extend(owner.notices);
    }
    let live_ids: HashSet<&str> = notices.iter().map(|n| n.id.as_str()).collect();
    let stale_acks = acks
        .iter()
        .filter_map(|a| {
            let read_at = a.read_at?;
            if a.dismissed_at.is_none() && !live_ids.contains(a.id.as_str()) && !a.id.starts_with(ANNOUNCEMENT_ID_PREFIX) {
                Some(StaleAck { id: a.id.clone(), read_at })
            } else {
                None
            }
        })
        .collect();
    let map: HashMap<&str, &NoticeAck> = acks.iter().map(|a| (a.id.as_str(), a)).collect();
    // a dismissal, as a read, holds only until its notice is news again
    let current = |n: &Notice, at: i64| fresh.for_notice(&n.id).is_none_or(|since| at >= since);
    notices.retain(|n| !(n.dismissible && map.get(n.id.as_str()).and_then(|a| a.dismissed_at).is_some_and(|at| current(n, at))));
    let base = platform_origin.trim_end_matches('/');
    for n in &mut notices {
        if map.get(n.id.as_str()).and_then(|a| a.read_at).is_some_and(|at| current(n, at)) {
            n.read = true;
        }
        for a in &mut n.actions {
            if let Some(open) = a.open.as_mut() {
                if open.starts_with('/') && !open.starts_with("//") {
                    *open = format!("{base}{open}");
                }
            }
        }
    }
    Some(FinalizedNotices { list: NoticeList { notices, changelog }, stale_acks })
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

#[cfg(test)]
mod tests {
    use super::*;
    use fragment_proto::notice::{Notice, NoticeAction, NoticeLevel, NoticeList};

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
        assert_eq!(
            ChangelogTarget::parse("changelog--k3x9").unwrap().resolve(|n| format!("https://{n}.finite.place")),
            "https://changelog--k3x9.finite.place"
        );
        let ext = ChangelogTarget::parse("https://changelog--k3x9.finite.place/").expect("https url");
        assert_eq!(ext, ChangelogTarget::Url("https://changelog--k3x9.finite.place".into()));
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
    fn announcement_validation_audience_and_acks() {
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

        // Max-length access-request notice ID (`asked:<63>:<63>` = 133 bytes) is accepted.
        let max_asked = format!("asked:{}:{}", "a".repeat(63), "b".repeat(63));
        assert_eq!(max_asked.len(), 133);
        assert!(valid_notice_id(&max_asked));
        assert!(!valid_notice_id(&"x".repeat(NOTICE_ID_MAX_BYTES + 1)));

        // Recipient classification matches `/api/seat` across active, ledger-seated, lapsed, and guest.
        assert_eq!(AnnouncementRecipient::classify(Some(true), true), AnnouncementRecipient::ActiveSeat);
        assert_eq!(AnnouncementRecipient::classify(None, false), AnnouncementRecipient::ActiveSeat);
        assert_eq!(AnnouncementRecipient::classify(Some(false), false), AnnouncementRecipient::LapsedSeat);
        assert_eq!(AnnouncementRecipient::classify(None, true), AnnouncementRecipient::Guest);
        assert!(AnnouncementRecipient::LapsedSeat.matches(AnnouncementAudience::All));
        assert!(!AnnouncementRecipient::LapsedSeat.matches(AnnouncementAudience::Seats));
        assert!(!AnnouncementRecipient::LapsedSeat.matches(AnnouncementAudience::Guests));

        // Relative platform paths resolve to absolute URLs for wire contract / iOS compatibility.
        assert_eq!(
            resolve_action_open("/settings#settings-connections", "https://finite.chat/", None).as_deref(),
            Some("https://finite.chat/settings#settings-connections")
        );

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
        let n = announcement_to_notice(&ann, "https://finite.chat", Some("https://changelog--k3x9.finite.place"));
        assert_eq!(n.id, "announce:a1");
        assert!(n.quiet && n.dismissible && !n.read);
        assert_eq!(n.actions[0].open.as_deref(), Some("https://changelog--k3x9.finite.place#2026-12-04"));
        assert!(announcement_to_notice(&ann, "https://finite.chat", None).actions.is_empty(), "no changelog configured drops changelog action");

        let keep = Notice {
            id: "update:abc".into(),
            kind: "update".into(),
            level: NoticeLevel::Info,
            title: "Update".into(),
            text: None,
            detail: None,
            until: None,
            actions: vec![NoticeAction::open("Billing", "/settings#settings-billing")],
            must_answer: false,
            image: None,
            field: None,
            agent: None,
            quiet: false,
            read: false,
            dismissible: false,
            at: None,
        };
        let owner1 = serde_json::to_vec(&NoticeList { notices: vec![keep], changelog: None }).unwrap();
        let owner2 = serde_json::to_vec(&NoticeList { notices: vec![n], changelog: None }).unwrap();
        let acks = vec![
            NoticeAck { id: "update:abc".into(), read_at: Some(50), dismissed_at: Some(60) },
            NoticeAck { id: "announce:a1".into(), read_at: Some(50), dismissed_at: Some(60) },
            NoticeAck { id: "credit".into(), read_at: Some(40), dismissed_at: None },
            NoticeAck { id: "announce:expired".into(), read_at: Some(40), dismissed_at: Some(45) },
            NoticeAck { id: "credit_low:2026-12".into(), read_at: Some(40), dismissed_at: Some(45) },
        ];
        let done = finalize(&[&owner1, &owner2], &acks, "https://finite.chat", Some("https://changelog--k3x9.finite.place".into()), FreshSince::default()).unwrap();
        assert_eq!(done.list.notices.len(), 1, "dismissible announcement removed; non-dismissible update kept");
        assert!(done.list.notices[0].read, "update marked read");
        assert_eq!(done.list.notices[0].actions[0].open.as_deref(), Some("https://finite.chat/settings#settings-billing"));
        assert_eq!(done.list.changelog.as_deref(), Some("https://changelog--k3x9.finite.place"));
        // Only resolved read-only acks (`credit`) are marked stale, with exact observed `read_at`.
        assert_eq!(done.stale_acks, vec![StaleAck { id: "credit".to_string(), read_at: 40 }]);

        // FreshSince watermark durably suppresses older read_at on escalated/recurred credit or spending.
        let credit_notice = Notice { id: "credit".into(), kind: "credit".into(), level: NoticeLevel::Warn, title: "Read-only".into(), text: None, detail: None, until: None, actions: vec![], must_answer: false, image: None, field: None, agent: None, quiet: false, read: false, dismissible: false, at: None };
        let owner_credit = serde_json::to_vec(&NoticeList { notices: vec![credit_notice], changelog: None }).unwrap();
        let fresh_unread = finalize(&[&owner_credit], &[NoticeAck { id: "credit".into(), read_at: Some(40), dismissed_at: None }], "https://finite.chat", None, FreshSince { credit_at: Some(100), spending_at: None }).unwrap();
        assert!(!fresh_unread.list.notices[0].read, "older read_at < credit_at arrives unread");
        let fresh_read = finalize(&[&owner_credit], &[NoticeAck { id: "credit".into(), read_at: Some(100), dismissed_at: None }], "https://finite.chat", None, FreshSince { credit_at: Some(100), spending_at: None }).unwrap();
        assert!(fresh_read.list.notices[0].read, "newer read_at >= credit_at is read");

        // A quiet notice not dismissed reaches every client, which keeps it
        // out of a banner itself (an inbox's alone: `Notice::quiet`).
        let told = finalize(&[&owner1, &owner2], &[], "https://finite.chat", None, FreshSince::default()).unwrap();
        assert_eq!(told.list.notices.iter().map(|n| (n.id.as_str(), n.quiet)).collect::<Vec<_>>(), vec![("update:abc", false), ("announce:a1", true)]);
        assert!(finalize(&[&owner1, br#"{"error":"deploying"}"#], &[], "https://finite.chat", None, FreshSince::default()).is_none());
    }

    /// Goal: a person who read an operator's announcement still has it read
    /// when it reaches them again after a spell outside its audience (a
    /// seats-only one while their seat lapsed; a guests-only one while they
    /// held a seat), their inbox read in between: while it is left out for
    /// them its read ack is not forgotten as stale (FIN-1113).
    #[test]
    fn an_announcement_stays_read_across_a_spell_outside_its_audience() {
        let ann = |audience| Announcement {
            id: "ann_0011223344556677".into(),
            kind: "announcement".into(),
            audience,
            level: NoticeLevel::Info,
            quiet: true,
            title: "Planned maintenance".into(),
            text: None,
            action_label: None,
            action_open: None,
            created_at: 10,
            created_by: "npub1operator".into(),
            expires_at: None,
            retracted_at: None,
        };
        // the inbox read as the route reads it for this recipient (the
        // announcement where its audience takes them), then the acks it
        // names stale forgotten, as `PrincipalCell::forget_notice_acks` does
        let inbox = |a: &Announcement, recipient: AnnouncementRecipient, acks: &mut Vec<NoticeAck>| -> Option<bool> {
            let shown: Vec<Notice> = recipient.matches(a.audience).then(|| announcement_to_notice(a, "https://finite.chat", None)).into_iter().collect();
            let owner = serde_json::to_vec(&NoticeList { notices: shown, changelog: None }).unwrap();
            let done = finalize(&[&owner], acks, "https://finite.chat", None, FreshSince::default()).expect("the list reads");
            acks.retain(|k| !done.stale_acks.iter().any(|s| s.id == k.id && Some(s.read_at) == k.read_at));
            done.list.notices.first().map(|n| n.read)
        };
        let spells = [
            (AnnouncementAudience::Seats, AnnouncementRecipient::ActiveSeat, AnnouncementRecipient::LapsedSeat),
            (AnnouncementAudience::Guests, AnnouncementRecipient::Guest, AnnouncementRecipient::ActiveSeat),
        ];
        for (audience, inside, outside) in spells {
            let a = ann(audience);
            let mut acks = vec![];
            assert_eq!(inbox(&a, inside, &mut acks), Some(false), "{audience:?}: unread at first");
            acks.push(NoticeAck { id: announcement_to_notice(&a, "https://finite.chat", None).id, read_at: Some(20), dismissed_at: None });
            assert_eq!(inbox(&a, inside, &mut acks), Some(true), "{audience:?}: read");
            assert_eq!(inbox(&a, outside, &mut acks), None, "{audience:?}: left out while outside its audience");
            assert_eq!(inbox(&a, inside, &mut acks), Some(true), "{audience:?}: still read once back in it");
        }
    }
}
