//! What the guest tells the platform of reaching it (FIN-1065;
//! docs/computers.md, "The platform's names"): its names' pin and its
//! DNS check (`hosts::STATE`: whether public DNS answers from where it
//! runs), and how many of its own calls to the platform got no answer,
//! those a lookup failed among them, each on its next read of its view
//! (`Api::computer`), whose route logs it naming the computer. On
//! 2026-12-04 a computer's guest could not reach the platform for most of
//! an hour, and the platform heard nothing: it said so only to itself.
//! The state is said when it changes; the counts once each: a read takes
//! them (two reads at once never tell one twice, nor lose one that came
//! meanwhile), and gives them back when it fails.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use serde_json::Value;

/// Calls to the platform that got no answer, and those a lookup failed,
/// since the last said (`said`).
static FAILED: AtomicU32 = AtomicU32::new(0);
static LOOKUPS: AtomicU32 = AtomicU32::new(0);
/// The state last said (`state`'s query).
static SAID: Mutex<String> = Mutex::new(String::new());

/// The pin's words and the check's, all it may say (`hosts::record`).
pub const PINS: [&str; 3] = ["pinned", "theirs", "unpinned"];
pub const CHECKS: [&str; 4] = ["ok", "repinned", "failing", "down"];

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
    let add = |n: u32| Some(n.saturating_add(1));
    let _ = FAILED.try_update(Ordering::Relaxed, Ordering::Relaxed, add);
    if lookup(why) {
        let _ = LOOKUPS.try_update(Ordering::Relaxed, Ordering::Relaxed, add);
    }
}

/// The hosts state's query (`pin=…&dns=…`), from `hosts::STATE`'s text,
/// each word one it may say.
pub fn state_query(text: &str) -> String {
    let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let mut q = vec![];
    if let Some(p) = v["pin"].as_str().filter(|p| PINS.contains(p)) {
        q.push(format!("pin={p}"));
    }
    if let Some(d) = v["dns"].as_str().filter(|d| CHECKS.contains(d)) {
        q.push(format!("dns={d}"));
    }
    q.join("&")
}

/// What one read says: its query, and what to take as said once it was.
pub struct Told {
    state: String,
    failed: u32,
    lookups: u32,
}

/// What the next read of the view says: the state when it changed since
/// last said, and the counts when any, taken (`unsaid` gives them back).
pub fn query() -> (String, Told) {
    let state = state_query(&std::fs::read_to_string(crate::hosts::STATE).unwrap_or_default());
    let (failed, lookups) = (FAILED.swap(0, Ordering::Relaxed), LOOKUPS.swap(0, Ordering::Relaxed));
    let mut q = vec![];
    if !state.is_empty() && *SAID.lock().unwrap_or_else(|p| p.into_inner()) != state {
        q.push(state.clone());
    }
    if failed > 0 {
        q.push(format!("failed={failed}&lookups={lookups}"));
    }
    (q.join("&"), Told { state, failed, lookups })
}

/// A read said what `query` gave it.
pub fn said(t: Told) {
    *SAID.lock().unwrap_or_else(|p| p.into_inner()) = t.state;
}

/// A read that failed: its counts are told by the next.
pub fn unsaid(t: Told) {
    let more = |by: u32| move |n: u32| Some(n.saturating_add(by));
    let _ = FAILED.try_update(Ordering::Relaxed, Ordering::Relaxed, more(t.failed));
    let _ = LOOKUPS.try_update(Ordering::Relaxed, Ordering::Relaxed, more(t.lookups));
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
    fn the_state_says_only_its_own_words() {
        assert_eq!(state_query(r#"{"pin":"pinned","dns":"failing"}"#), "pin=pinned&dns=failing");
        assert_eq!(state_query(r#"{"pin":"pinned"}"#), "pin=pinned");
        assert_eq!(state_query(r#"{"pin":"x&y=1","dns":"down"}"#), "dns=down");
        assert_eq!(state_query(""), "");
    }

    #[test]
    fn counts_are_said_once_and_the_state_when_it_changes() {
        // the counts alone (this test's process has no hosts state)
        failed("dns error: failed to lookup address information: Try again");
        failed("Connection refused");
        let (q, told) = query();
        assert!(q.ends_with("failed=2&lookups=1"), "{q}");
        // one more while that read was out, and a second read at once:
        // each failure is told by one read, none twice, none lost
        failed("Connection refused");
        let (q2, told2) = query();
        assert!(q2.ends_with("failed=1&lookups=0"), "{q2}");
        said(told);
        said(told2);
        assert_eq!(query().0, "");
        // a read that failed gives its counts back to the next
        failed("Try again");
        let (_, lost) = query();
        unsaid(lost);
        let (q, told) = query();
        assert!(q.ends_with("failed=1&lookups=1"), "{q}");
        said(told);
    }
}
