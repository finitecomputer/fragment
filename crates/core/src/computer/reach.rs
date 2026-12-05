//! What a computer's guest last said of reaching what its agents need
//! (FIN-1108; docs/computers.md, "The platform's names"), kept on its
//! Computer for its owner's notice (`ComputerNotice::Unreached`), never
//! logged naming it: whether public DNS answers where it runs, and when its
//! own calls to the platform last went unanswered for long. Pure: the
//! Computer DO keeps one `Reach` and asks `heard` and `notices`.

use fragment_proto::computer::ComputerNotice;
use serde::{Deserialize, Serialize};

/// Its calls went unanswered at least this long before its owner is told:
/// shorter runs are a deploy's or a reconnect's.
pub const UNREACHED_MIN_MS: i64 = 5 * 60_000;
/// How long its owner is told of such a run after it ended.
pub const UNREACHED_TOLD_MS: i64 = 24 * 60 * 60_000;

/// What its guest last said, as its Computer keeps it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reach {
    /// Public DNS hasn't answered its guest since then, on start `dns_life`
    /// (its own: another start's guest says anew).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dns_since: Option<i64>,
    #[serde(default)]
    pub dns_life: u64,
    /// The last run of its calls to the platform that went unanswered at
    /// least `UNREACHED_MIN_MS`: from, to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unreached: Option<(i64, i64)>,
}

/// One read of its view's report (its query's words, already checked):
/// its DNS check's word (`ok`, `repinned`, `failing`) and since when it
/// fails, and the first of its unanswered calls since its last read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Heard {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dns: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dns_since: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_since: Option<i64>,
}

impl Heard {
    pub fn is_empty(&self) -> bool {
        self.dns.is_none() && self.failed_since.is_none()
    }
}

/// A time its guest said, taken only between `UNREACHED_TOLD_MS` before
/// `now` and `now` (a guest's clock, or its words, are its own: one before
/// that is that far back, one after it is now).
fn said_at(t: Option<i64>, now: i64) -> Option<i64> {
    t.filter(|t| *t > 0).map(|t| t.clamp(now.saturating_sub(UNREACHED_TOLD_MS), now))
}

impl Reach {
    /// `self` after its guest's read at `now`, on start `life`, said `h`: a
    /// read that answered ends any run of unanswered calls, which is kept if
    /// it was long.
    pub fn heard(&self, h: &Heard, now: i64, life: u64) -> Reach {
        let own = self.dns_since.filter(|_| self.dns_life == life);
        let dns_since = match h.dns.as_deref() {
            Some("failing") => own.or(said_at(h.dns_since, now)).or(Some(now)),
            Some(_) => None,
            None => own,
        };
        let unreached = match said_at(h.failed_since, now).filter(|from| now.saturating_sub(*from) >= UNREACHED_MIN_MS) {
            Some(from) => Some((from, now)),
            None => self.unreached,
        };
        Reach { dns_since, dns_life: life, unreached }
    }

    /// What its owner is told at `now`, its start `running` (none: asleep):
    /// public DNS failing, while it is, on the start that said so (asleep,
    /// or another start, says nothing of it until its own check does); a
    /// long run of unanswered calls, for `UNREACHED_TOLD_MS` after it ended.
    pub fn notices(&self, now: i64, running: Option<u64>) -> Vec<ComputerNotice> {
        let mut out = vec![];
        if let Some(since) = self.dns_since.filter(|_| running == Some(self.dns_life)) {
            out.push(ComputerNotice::Unreached { dns_since: Some(since), from: None, to: None });
        }
        if let Some((from, to)) = self.unreached.filter(|(_, to)| now.saturating_sub(*to) < UNREACHED_TOLD_MS) {
            out.push(ComputerNotice::Unreached { dns_since: None, from: Some(from), to: Some(to) });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: i64 = 60_000;

    fn failing(since: Option<i64>) -> Heard {
        Heard { dns: Some("failing".into()), dns_since: since, failed_since: None }
    }

    #[test]
    fn public_dns_failing_is_told_from_its_first_failure_until_it_answers() {
        let r = Reach::default().heard(&failing(Some(100 * M)), 101 * M, 7);
        assert_eq!(r.dns_since, Some(100 * M));
        // said again later: still from its first failure
        let r = r.heard(&failing(Some(120 * M)), 121 * M, 7);
        assert_eq!(r.notices(130 * M, Some(7)), vec![ComputerNotice::Unreached { dns_since: Some(100 * M), from: None, to: None }]);
        // asleep, or another start, says nothing of it: that start's check says anew
        assert!(r.notices(130 * M, None).is_empty());
        assert!(r.notices(130 * M, Some(8)).is_empty());
        let next = r.heard(&Heard { failed_since: None, ..Heard::default() }, 131 * M, 8);
        assert_eq!(next.dns_since, None, "another start's guest keeps no warning of the last's");
        assert!(r.heard(&failing(None), 140 * M, 8).notices(140 * M, Some(8)) == vec![ComputerNotice::Unreached { dns_since: Some(140 * M), from: None, to: None }], "its own, from its own report");
        // a read that says nothing of DNS keeps it; one that answers ends it
        assert_eq!(r.heard(&Heard::default(), 131 * M, 7), r);
        let ok = r.heard(&Heard { dns: Some("ok".into()), ..Heard::default() }, 132 * M, 7);
        assert!(ok.notices(132 * M, Some(7)).is_empty(), "{ok:?}");
        // a guest's time from the future is now; from long before, a day back;
        // none past i64's ends overflows
        assert_eq!(Reach::default().heard(&failing(Some(500 * M)), 200 * M, 1).dns_since, Some(200 * M));
        let far = Reach::default().heard(&failing(Some(i64::MIN)), 200 * M + UNREACHED_TOLD_MS, 1);
        assert_eq!(far.dns_since, Some(200 * M + UNREACHED_TOLD_MS), "a nonsense time is none: now");
        assert_eq!(Reach::default().heard(&failing(Some(1)), 200 * M + UNREACHED_TOLD_MS, 1).dns_since, Some(200 * M), "a day back at most");
    }

    #[test]
    fn a_long_run_of_unanswered_calls_is_told_for_a_day_a_short_one_never() {
        let short = Reach::default().heard(&Heard { failed_since: Some(10 * M), ..Heard::default() }, 12 * M, 1);
        assert!(short.notices(12 * M, Some(1)).is_empty(), "a deploy's reconnect is nothing to tell");
        let long = Reach::default().heard(&Heard { failed_since: Some(10 * M), ..Heard::default() }, 60 * M, 1);
        assert_eq!(long.notices(61 * M, None), vec![ComputerNotice::Unreached { dns_since: None, from: Some(10 * M), to: Some(60 * M) }]);
        // a later short run keeps the long one; a day after it, it is no more
        let later = long.heard(&Heard { failed_since: Some(70 * M), ..Heard::default() }, 71 * M, 1);
        assert_eq!(later.unreached, Some((10 * M, 60 * M)));
        assert!(later.notices(60 * M + UNREACHED_TOLD_MS, Some(1)).is_empty());
        // a run told before its start ended is told asleep too: its owner's to see
        assert_eq!(long.notices(61 * M, None).len(), 1);
        // a nonsense run (none, or i64's least) is no run
        assert_eq!(Reach::default().heard(&Heard { failed_since: Some(i64::MIN), ..Heard::default() }, 60 * M, 1).unreached, None);
    }

    #[test]
    fn its_words_are_its_own_and_nothing_else() {
        assert!(Heard::default().is_empty());
        let r = Reach { dns_since: Some(1), dns_life: 4, unreached: Some((2, 3)) };
        let json = serde_json::to_string(&r).unwrap();
        assert_eq!(json, r#"{"dnsSince":1,"dnsLife":4,"unreached":[2,3]}"#);
        assert_eq!(serde_json::from_str::<Reach>(&json).unwrap(), r);
        assert_eq!(serde_json::from_str::<Reach>("{}").unwrap(), Reach::default());
    }
}
