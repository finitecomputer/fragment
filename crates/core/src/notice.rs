//! How the platform's notices say amounts and times (FIN-458): one way for
//! every owner's words (`computer::said`), so a person reads $5.03, 3.2 GB
//! and 12 minutes the same wherever they are told.

use std::collections::{HashMap, HashSet};

use fragment_proto::notice::NoticeList;
use serde::{Deserialize, Serialize};

use crate::price::USD;

/// A changelog target (`FRAGMENT_CHANGELOG_FRAGMENT`, the deploy config's
/// `changelog_fragment`) is at most this long.
pub const CHANGELOG_TARGET_MAX_BYTES: usize = 256;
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

/// Whether `id` is a valid notice ID for read/dismiss acknowledgements.
pub fn valid_notice_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= NOTICE_ID_MAX_BYTES && id.bytes().all(|b| (0x21..=0x7e).contains(&b))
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
/// A read acknowledgement older than its watermark (`read_at < since`) does not
/// mark the newer occurrence as read.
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
/// notice is no longer emitted by any owner (carrying their observed `read_at`
/// for race-free cleanup, while dismissed rows stay intact under `PrincipalCell`'s
/// independent cap), drops `quiet` notices for clients without `?inbox=1`, resolves
/// any relative `/…` action links against `platform_origin`, applies per-person
/// read/dismiss acks (honoring `fresh` watermarks so escalated or recurred ledger
/// warnings arrive unread durably), and attaches the deployment's changelog URL.
pub fn finalize(
    owners: &[&[u8]],
    acks: &[NoticeAck],
    include_quiet: bool,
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
            if a.dismissed_at.is_none() && !live_ids.contains(a.id.as_str()) {
                Some(StaleAck { id: a.id.clone(), read_at })
            } else {
                None
            }
        })
        .collect();
    let map: HashMap<&str, &NoticeAck> = acks.iter().map(|a| (a.id.as_str(), a)).collect();
    notices.retain(|n| {
        if n.quiet && !include_quiet {
            return false;
        }
        !(n.dismissible && map.get(n.id.as_str()).is_some_and(|a| a.dismissed_at.is_some()))
    });
    let base = platform_origin.trim_end_matches('/');
    for n in &mut notices {
        if let Some(read_at) = map.get(n.id.as_str()).and_then(|a| a.read_at) {
            if fresh.for_notice(&n.id).is_none_or(|since| read_at >= since) {
                n.read = true;
            }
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
    fn finalize_applies_acks_freshness_and_quiet_filter() {
        // Max-length access-request notice ID (`asked:<63>:<63>` = 133 bytes) is accepted.
        let max_asked = format!("asked:{}:{}", "a".repeat(63), "b".repeat(63));
        assert_eq!(max_asked.len(), 133);
        assert!(valid_notice_id(&max_asked));
        assert!(!valid_notice_id(&"x".repeat(NOTICE_ID_MAX_BYTES + 1)));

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
        let quiet_dismissible = Notice {
            id: "quiet:1".into(),
            kind: "info".into(),
            level: NoticeLevel::Info,
            title: "Quiet".into(),
            text: None,
            detail: None,
            until: None,
            actions: vec![],
            must_answer: false,
            image: None,
            field: None,
            agent: None,
            quiet: true,
            read: false,
            dismissible: true,
            at: Some(1_000),
        };
        let owner1 = serde_json::to_vec(&NoticeList { notices: vec![keep], changelog: None }).unwrap();
        let owner2 = serde_json::to_vec(&NoticeList { notices: vec![quiet_dismissible], changelog: None }).unwrap();
        let acks = vec![
            NoticeAck { id: "update:abc".into(), read_at: Some(50), dismissed_at: Some(60) },
            NoticeAck { id: "quiet:1".into(), read_at: Some(50), dismissed_at: Some(60) },
            NoticeAck { id: "credit".into(), read_at: Some(40), dismissed_at: None },
            NoticeAck { id: "quiet:expired".into(), read_at: Some(40), dismissed_at: Some(45) },
        ];
        let done = finalize(&[&owner1, &owner2], &acks, true, "https://finite.chat", Some("https://changelog--k3x9.finite.place".into()), FreshSince::default()).unwrap();
        assert_eq!(done.list.notices.len(), 1, "dismissible quiet notice removed; non-dismissible update kept");
        assert!(done.list.notices[0].read, "update marked read");
        assert_eq!(done.list.notices[0].actions[0].open.as_deref(), Some("https://finite.chat/settings#settings-billing"));
        assert_eq!(done.list.changelog.as_deref(), Some("https://changelog--k3x9.finite.place"));
        // Only resolved read-only acks (`credit`) are marked stale, with exact observed `read_at`.
        assert_eq!(done.stale_acks, vec![StaleAck { id: "credit".to_string(), read_at: 40 }]);

        // FreshSince watermark durably suppresses older read_at on escalated/recurred credit or spending.
        let credit_notice = Notice { id: "credit".into(), kind: "credit".into(), level: NoticeLevel::Warn, title: "Read-only".into(), text: None, detail: None, until: None, actions: vec![], must_answer: false, image: None, field: None, agent: None, quiet: false, read: false, dismissible: false, at: None };
        let owner_credit = serde_json::to_vec(&NoticeList { notices: vec![credit_notice], changelog: None }).unwrap();
        let fresh_unread = finalize(&[&owner_credit], &[NoticeAck { id: "credit".into(), read_at: Some(40), dismissed_at: None }], true, "https://finite.chat", None, FreshSince { credit_at: Some(100), spending_at: None }).unwrap();
        assert!(!fresh_unread.list.notices[0].read, "older read_at < credit_at arrives unread");
        let fresh_read = finalize(&[&owner_credit], &[NoticeAck { id: "credit".into(), read_at: Some(100), dismissed_at: None }], true, "https://finite.chat", None, FreshSince { credit_at: Some(100), spending_at: None }).unwrap();
        assert!(fresh_read.list.notices[0].read, "newer read_at >= credit_at is read");

        // Older clients (e.g. iOS) that omit `?inbox=1` never receive quiet notices.
        let legacy = finalize(&[&owner1, &owner2], &[], false, "https://finite.chat", None, FreshSince::default()).unwrap();
        assert_eq!(legacy.list.notices.len(), 1);
        assert_eq!(legacy.list.notices[0].id, "update:abc");
        assert!(finalize(&[&owner1, br#"{"error":"deploying"}"#], &[], true, "https://finite.chat", None, FreshSince::default()).is_none());
    }
}
