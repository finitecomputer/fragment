//! What the guest tells the platform of reaching it (FIN-1065, FIN-1108;
//! docs/computers.md, "The platform's names"), on its next read of its
//! view (`Api::computer`): its names' pin and its DNS check (`hosts::STATE`:
//! whether public DNS answers where it runs, and since when it hasn't),
//! and its own calls to the platform that got no answer (how many, lookups
//! among them, and since when). The platform tells its owner (a notice),
//! never a log line naming it. The state is said when it changes, and
//! again every `RESAY_MS` (a report of another start's, landing late, is
//! set right within minutes: Codex on FIN-1108); the failures once each: a
//! read takes them, and gives them back when it fails.

use std::sync::Mutex;

use serde_json::Value;

/// Calls to the platform that got no answer since a read last took them:
/// how many, those a lookup failed, and when the first was (ms).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Failures {
    failed: u32,
    lookups: u32,
    since: i64,
}

impl Failures {
    /// `self` with `more`'s: counts added (saturating), the earlier start.
    fn with(self, more: Failures) -> Failures {
        let since = match (self.failed, more.failed) {
            (0, _) => more.since,
            (_, 0) => self.since,
            _ => self.since.min(more.since),
        };
        Failures { failed: self.failed.saturating_add(more.failed), lookups: self.lookups.saturating_add(more.lookups), since }
    }
}

static FAILURES: Mutex<Failures> = Mutex::new(Failures { failed: 0, lookups: 0, since: 0 });
/// The state last said (`state`'s query), and when (ms).
static SAID: Mutex<(String, i64)> = Mutex::new((String::new(), 0));
/// The state is said again this often, changed or not.
pub const RESAY_MS: i64 = 5 * 60_000;

fn failures() -> std::sync::MutexGuard<'static, Failures> {
    FAILURES.lock().unwrap_or_else(|p| p.into_inner())
}

/// The pin's words and the check's, all it may say (`hosts::record`).
pub const PINS: [&str; 3] = ["pinned", "theirs", "unpinned"];
pub const CHECKS: [&str; 3] = ["ok", "repinned", "failing"];

/// Whether an error's words say a name did not resolve: hyper's `dns
/// error`, and getaddrinfo's (musl's "Try again", glibc's "Temporary
/// failure in name resolution").
pub fn lookup(why: &str) -> bool {
    let w = why.to_ascii_lowercase();
    ["dns error", "failed to lookup address", "name resolution", "try again", "name or service not known"].iter().any(|p| w.contains(p))
}

/// An error's words, its sources' after it (hyper's own says only
/// `client error (Connect)`).
pub fn words(e: &(dyn std::error::Error + 'static)) -> String {
    let mut out = e.to_string();
    let mut next = e.source();
    // bounded: an error's chain is a few links
    for _ in 0..8 {
        let Some(s) = next else { break };
        out.push_str(": ");
        out.push_str(&s.to_string());
        next = s.source();
    }
    out
}

/// A call to the platform that got no answer, `why`.
pub fn failed(why: &str) {
    let one = Failures { failed: 1, lookups: u32::from(lookup(why)), since: crate::log::now_ms() as i64 };
    let mut f = failures();
    *f = f.with(one);
}

/// The hosts state's query (`pin=…&dns=…&dnsSince=…`), from
/// `hosts::STATE`'s text, each word one it may say.
pub fn state_query(text: &str) -> String {
    let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let mut q = vec![];
    if let Some(p) = v["pin"].as_str().filter(|p| PINS.contains(p)) {
        q.push(format!("pin={p}"));
    }
    if let Some(d) = v["dns"].as_str().filter(|d| CHECKS.contains(d)) {
        q.push(format!("dns={d}"));
        if let Some(since) = v["dnsSince"].as_i64().filter(|_| d == "failing") {
            q.push(format!("dnsSince={since}"));
        }
    }
    q.join("&")
}

/// What one read says: its query, and what to take as said once it was.
pub struct Told {
    state: String,
    failures: Failures,
}

/// The state now, and whether a read should say it: changed since last
/// said, or due again (`RESAY_MS`).
fn state_now() -> (String, bool) {
    let state = state_query(&std::fs::read_to_string(crate::hosts::STATE).unwrap_or_default());
    let now = crate::log::now_ms() as i64;
    let (said, at) = SAID.lock().unwrap_or_else(|p| p.into_inner()).clone();
    let due = !state.is_empty() && (said != state || now.saturating_sub(at) >= RESAY_MS);
    (state, due)
}

/// Whether the guest has its state to say (`state_now`): a read of its
/// view is due for it. Its failures go with whichever read comes next (a
/// platform that did not answer has its notices socket opened again,
/// which reads the view).
pub fn due() -> bool {
    state_now().1
}

/// What the next read of the view says: the state when it changed since
/// last said, and the failures when any, taken (`unsaid` gives them back).
pub fn query() -> (String, Told) {
    let (state, due) = state_now();
    let taken = std::mem::take(&mut *failures());
    let mut q = vec![];
    if due {
        q.push(state.clone());
    }
    if taken.failed > 0 {
        q.push(format!("failed={}&lookups={}&failedSince={}", taken.failed, taken.lookups, taken.since));
    }
    (q.join("&"), Told { state, failures: taken })
}

/// A read said what `query` gave it.
pub fn said(t: Told) {
    *SAID.lock().unwrap_or_else(|p| p.into_inner()) = (t.state, crate::log::now_ms() as i64);
}

/// A read that failed: its failures are told by the next.
pub fn unsaid(t: Told) {
    let mut f = failures();
    *f = f.with(t.failures);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lookup_failure_is_told_by_its_words() {
        for w in ["client error (Connect): dns error: failed to lookup address information: Try again", "Temporary failure in name resolution", "ws://api.fragment.internal/x: failed to lookup address information: Name or service not known"] {
            assert!(lookup(w), "{w}");
        }
        for w in ["client error (Connect): tcp connect error: Connection refused (os error 111)", "/api/computer: no answer in 30000 ms"] {
            assert!(!lookup(w), "{w}");
        }
    }

    #[test]
    fn failures_add_up_saturating_from_the_earliest() {
        let a = Failures { failed: 2, lookups: 1, since: 50 };
        assert_eq!(Failures::default().with(a), a);
        assert_eq!(a.with(Failures::default()), a);
        assert_eq!(a.with(Failures { failed: 1, lookups: 0, since: 20 }), Failures { failed: 3, lookups: 1, since: 20 });
        assert_eq!(Failures { failed: u32::MAX, lookups: 0, since: 9 }.with(a).failed, u32::MAX);
    }

    #[test]
    fn the_state_says_only_its_own_words() {
        assert_eq!(state_query(r#"{"pin":"pinned","dns":"failing","dnsSince":1796400000000}"#), "pin=pinned&dns=failing&dnsSince=1796400000000");
        assert_eq!(state_query(r#"{"pin":"pinned","dns":"ok","dnsSince":5}"#), "pin=pinned&dns=ok", "a since only while failing");
        assert_eq!(state_query(r#"{"pin":"pinned"}"#), "pin=pinned");
        assert_eq!(state_query(r#"{"pin":"x&y=1","dns":"down"}"#), "");
        assert_eq!(state_query(""), "");
    }

    #[test]
    fn failures_are_said_once_from_their_first() {
        // the failures alone (this test's process has no hosts state)
        failed("dns error: failed to lookup address information: Try again");
        let first = failures().since;
        failed("Connection refused");
        let (q, told) = query();
        assert_eq!(q, format!("failed=2&lookups=1&failedSince={first}"));
        // one more while that read was out, and a second read at once:
        // each failure is told by one read, none twice, none lost
        failed("Connection refused");
        let (q2, told2) = query();
        assert!(q2.starts_with("failed=1&lookups=0&failedSince="), "{q2}");
        said(told);
        said(told2);
        assert_eq!(query().0, "");
        // a read that failed gives its failures back to the next, from the earliest
        failed("Try again");
        let (_, lost) = query();
        let since = lost.failures.since;
        unsaid(lost);
        failed("Connection refused");
        let (q, told) = query();
        assert_eq!(q, format!("failed=2&lookups=1&failedSince={since}"));
        said(told);
    }
}
