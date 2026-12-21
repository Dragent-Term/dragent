//! Short-lived memos for values that render paths recompute.
//!
//! `render()` runs every frame, so anything it reads from disk or scans is
//! repeated sixty times a second for no reason. A memo keeps each answer for
//! a short while: a change made elsewhere shows a moment later, not on the
//! next frame. `now` is passed in so expiry is testable.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How many keys one memo remembers before it starts over.
const MAX_ENTRIES: usize = 64;

pub(crate) struct RenderMemo<K, V> {
    ttl: Duration,
    entries: Mutex<HashMap<K, (Instant, V)>>,
}

impl<K: Eq + Hash + Clone, V: Clone> RenderMemo<K, V> {
    pub(crate) fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// The value for `key`: the one remembered when it is younger than the
    /// ttl, else `compute()`'s, which is remembered.
    pub(crate) fn get(&self, key: &K, now: Instant, compute: impl FnOnce() -> V) -> V {
        {
            let entries = self.entries.lock().ok();
            if let Some(entries) = entries.as_ref() {
                if let Some((at, value)) = entries.get(key) {
                    if now.saturating_duration_since(*at) < self.ttl {
                        return value.clone();
                    }
                }
            }
        }
        let value = compute();
        if let Ok(mut entries) = self.entries.lock() {
            entries.retain(|_, (at, _)| now.saturating_duration_since(*at) < self.ttl);
            if entries.len() >= MAX_ENTRIES {
                entries.clear();
            }
            entries.insert(key.clone(), (now, value.clone()));
        }
        value
    }

    /// Drop every remembered value (a save, a machine connecting).
    pub(crate) fn forget(&self) {
        if let Ok(mut entries) = self.entries.lock() {
            entries.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn a_value_is_computed_once_within_its_ttl() {
        let memo: RenderMemo<String, u32> = RenderMemo::new(Duration::from_secs(2));
        let at = Instant::now();
        let runs = Cell::new(0);
        let mut compute = || {
            runs.set(runs.get() + 1);
            runs.get()
        };
        assert_eq!(memo.get(&"a".into(), at, &mut compute), 1);
        assert_eq!(
            memo.get(&"a".into(), at + Duration::from_millis(1999), compute),
            1,
            "still within the ttl"
        );
        assert_eq!(runs.get(), 1);
    }

    #[test]
    fn it_expires_and_is_computed_again() {
        let memo: RenderMemo<String, u32> = RenderMemo::new(Duration::from_secs(2));
        let at = Instant::now();
        let runs = Cell::new(0);
        let mut compute = || {
            runs.set(runs.get() + 1);
            runs.get()
        };
        assert_eq!(memo.get(&"a".into(), at, &mut compute), 1);
        assert_eq!(
            memo.get(&"a".into(), at + Duration::from_secs(3), compute),
            2,
            "a stale answer is recomputed"
        );
    }

    #[test]
    fn keys_are_remembered_separately() {
        let memo: RenderMemo<String, u32> = RenderMemo::new(Duration::from_secs(2));
        let at = Instant::now();
        assert_eq!(memo.get(&"a".into(), at, || 1), 1);
        assert_eq!(memo.get(&"b".into(), at, || 2), 2);
        assert_eq!(memo.get(&"a".into(), at, || 9), 1, "a survived b");
    }

    #[test]
    fn forget_makes_the_next_read_recompute() {
        let memo: RenderMemo<String, u32> = RenderMemo::new(Duration::from_secs(2));
        let at = Instant::now();
        assert_eq!(memo.get(&"a".into(), at, || 1), 1);
        memo.forget();
        assert_eq!(memo.get(&"a".into(), at, || 2), 2);
    }

    #[test]
    fn stale_keys_are_evicted_and_the_map_stays_bounded() {
        let memo: RenderMemo<usize, usize> = RenderMemo::new(Duration::from_secs(2));
        let at = Instant::now();
        for key in 0..MAX_ENTRIES {
            memo.get(&key, at, || key);
        }
        // Nothing was evicted while everything is fresh.
        assert_eq!(memo.entries.lock().unwrap().len(), MAX_ENTRIES);
        let later = at + Duration::from_secs(3);
        memo.get(&0, later, || 0);
        assert_eq!(
            memo.entries.lock().unwrap().len(),
            1,
            "expired keys went; only the new answer stays"
        );
    }
}
