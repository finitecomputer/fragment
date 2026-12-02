//! A Vault object's in-memory cache of adapter replies. SQLite owns the
//! binding and link. The caller checks both before serving or storing a value.

use std::rc::Rc;

const VALUES_MAX: usize = 128;
const VALUE_TTL_MS: i64 = 300_000;
const COOLDOWN_MS: i64 = 60_000;

#[derive(Clone)]
pub struct Value {
    text: String,
    until_ms: i64,
}

impl Value {
    /// Count the lifetime from before the adapter call. Neither a slow
    /// response nor a subsequent cache hit extends it.
    pub fn checked(text: String, asked_ms: i64) -> Option<Self> {
        if !super::value_ok(&text) {
            return None;
        }
        Some(Self { text, until_ms: asked_ms + VALUE_TTL_MS })
    }

    pub fn live(&self, now_ms: i64) -> bool {
        now_ms < self.until_ms
    }

    pub fn live_for(&self, now_ms: i64, margin_ms: i64) -> bool {
        now_ms.saturating_add(margin_ms) < self.until_ms
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

struct Entry {
    source: String,
    sealed: Rc<str>,
    reference: String,
    value: Value,
}

impl Entry {
    fn matches(&self, source: &str, sealed: &str, reference: &str) -> bool {
        self.source == source && self.sealed.as_ref() == sealed && self.reference == reference
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cooldown {
    Auth,
    Limited,
}

#[derive(Default)]
pub struct Cache {
    // At most VALUES_MAX entries, so lookups and eviction have bounded cost.
    values: Vec<Entry>,
    // At most one per source in the deployment's catalog.
    cooldowns: Vec<(String, i64, Cooldown)>,
    revision: u64,
}

impl Cache {
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Advance even for a write that restores identical row bytes. A resolve
    /// that began before the write can no longer seed this cache.
    pub fn invalidate(&mut self) {
        self.revision = self.revision.checked_add(1).expect("the Vault cache revision cannot wrap");
        self.values.clear();
        self.cooldowns.clear();
    }

    pub fn get(&mut self, source: &str, sealed: &str, reference: &str, now_ms: i64) -> Option<Value> {
        self.values.retain(|entry| entry.value.live(now_ms));
        self.values.iter().find(|entry| entry.matches(source, sealed, reference)).map(|entry| entry.value.clone())
    }

    pub fn remember(&mut self, source: &str, sealed: Rc<str>, reference: String, value: Value, now_ms: i64) {
        self.values.retain(|entry| entry.value.live(now_ms));
        if !value.live(now_ms) {
            return;
        }
        if let Some(entry) = self.values.iter_mut().find(|entry| entry.matches(source, &sealed, &reference)) {
            // Concurrent resolves can finish out of order.
            if entry.value.until_ms <= value.until_ms {
                entry.value = value;
            }
            return;
        }
        if self.values.len() == VALUES_MAX {
            let (oldest, _) = self.values.iter().enumerate().min_by_key(|(_, entry)| entry.value.until_ms).expect("the cache is full");
            if self.values[oldest].value.until_ms > value.until_ms {
                return;
            }
            self.values.swap_remove(oldest);
        }
        self.values.push(Entry { source: source.into(), sealed, reference, value });
    }

    pub fn pause(&mut self, source: &str, error: Cooldown, now_ms: i64) {
        let until_ms = now_ms + COOLDOWN_MS;
        if let Some(slot) = self.cooldowns.iter_mut().find(|(s, _, _)| s == source) {
            slot.1 = until_ms;
            slot.2 = error;
        } else {
            self.cooldowns.push((source.into(), until_ms, error));
        }
    }

    pub fn cooldown(&self, source: &str, now_ms: i64) -> Option<Cooldown> {
        let &(_, until_ms, error) = self.cooldowns.iter().find(|(s, _, _)| s == source)?;
        (now_ms < until_ms).then_some(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(cache: &mut Cache, reference: String, text: &str, asked_ms: i64, now_ms: i64) {
        cache.remember("source", "seal".into(), reference, Value::checked(text.into(), asked_ms).unwrap(), now_ms);
    }

    #[test]
    fn values_expire_at_the_original_deadline_and_are_scoped_to_the_link() {
        let mut cache = Cache::default();
        store(&mut cache, "ref".into(), "token", 10, 110);
        assert!(cache.get("other", "seal", "ref", 110).is_none());
        assert!(cache.get("source", "rotated", "ref", 110).is_none());
        assert!(cache.get("source", "seal", "ref", 10 + VALUE_TTL_MS - 1).is_some());
        assert!(cache.get("source", "seal", "ref", 10 + VALUE_TTL_MS).is_none());
        assert!(cache.values.is_empty());
        assert!(Value::checked("invalid token".into(), 10).is_none());
    }

    #[test]
    fn live_for_flags_values_within_refresh_margin_and_expired_values_fail_live() {
        let mut cache = Cache::default();
        store(&mut cache, "warm".into(), "old-token", 0, 0);
        // At 299,999 ms the warm value is still live for an immediate hit, but
        // fails a 20,000 ms refresh margin.
        let hit = cache.get("source", "seal", "warm", VALUE_TTL_MS - 1).unwrap();
        assert!(hit.live(VALUE_TTL_MS - 1));
        assert!(!hit.live_for(VALUE_TTL_MS - 1, 20_000));
        // Past the 5-minute cutoff, the value never passes the final live check.
        assert!(!hit.live(VALUE_TTL_MS + 1));
        // A value with >20 s left stays a hit and remains live after 20 s of I/O.
        assert!(hit.live_for(VALUE_TTL_MS - 25_000, 20_000));
        assert!(hit.live(VALUE_TTL_MS - 5_000));
    }

    #[test]
    fn a_full_cache_evicts_the_oldest_and_late_replies_cannot_displace_fresher_values() {
        let mut cache = Cache::default();
        for n in 0..=VALUES_MAX {
            store(&mut cache, n.to_string(), "token", n as i64, n as i64);
        }
        let now = VALUES_MAX as i64;
        assert_eq!(cache.values.len(), VALUES_MAX);
        assert!(cache.get("source", "seal", "0", now).is_none());
        assert!(cache.get("source", "seal", "1", now).is_some());
        store(&mut cache, "0".into(), "late", 0, now);
        assert!(cache.get("source", "seal", "0", now).is_none());
        store(&mut cache, "1".into(), "late", 0, now);
        assert_eq!(cache.get("source", "seal", "1", now).unwrap().text, "token");
    }

    #[test]
    fn cooldown_is_per_source_and_invalidation_clears_all_entries_and_advances_revision() {
        let mut cache = Cache::default();
        store(&mut cache, "ref".into(), "token", 0, 0);
        cache.pause("source", Cooldown::Auth, 0);
        cache.pause("other", Cooldown::Limited, 1);
        assert_eq!(cache.cooldown("source", COOLDOWN_MS - 1), Some(Cooldown::Auth));
        assert_eq!(cache.cooldown("source", COOLDOWN_MS), None);
        assert_eq!(cache.cooldown("other", COOLDOWN_MS), Some(Cooldown::Limited));
        let revision = cache.revision();
        cache.invalidate();
        assert_ne!(cache.revision(), revision);
        assert!(cache.get("source", "seal", "ref", 2).is_none());
        assert_eq!(cache.cooldown("source", 2), None);
        assert_eq!(cache.cooldown("other", 2), None);
    }
}
