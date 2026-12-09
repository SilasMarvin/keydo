//! No-op matcher - stores all items, no filtering.

use std::sync::Arc;

use parking_lot::Mutex;

use crate::matcher::MatcherInjector;
use crate::matcher::PickerMatcher;
use crate::matcher::PickerSnapshot;

// ── VecInjector ─────────────────────────────────────────────────────────────

/// Injector that stores items in a Vec.
pub struct VecInjector<T> {
    items: Arc<Mutex<Vec<T>>>,
}

impl<T: Send + Sync + 'static> MatcherInjector<T> for VecInjector<T> {
    fn push(&self, entry: T) {
        self.items.lock().push(entry);
    }
}

// ── VecSnapshot ─────────────────────────────────────────────────────────────

pub struct VecSnapshot<T> {
    items: Arc<Mutex<Vec<T>>>,
    len: usize,
}

impl<T: Clone + Send + Sync> PickerSnapshot<T> for VecSnapshot<T> {
    fn matched_item_count(&self) -> usize {
        self.len
    }

    fn get_item(&self, idx: usize) -> Option<T> {
        if idx >= self.len {
            return None;
        }
        self.items.lock().get(idx).cloned()
    }
}

// ── NoOpMatcher ────────────────────────────────────────────────────────────

/// A matcher that stores all items and returns them all.
/// No filtering, no fuzzy matching - just a list navigator.
pub struct NoOpMatcher<T: Send + Sync + 'static> {
    items: Arc<Mutex<Vec<T>>>,
}

impl<T: Send + Sync + Clone + 'static> PickerMatcher<T> for NoOpMatcher<T> {
    fn new(_notify: Arc<dyn Fn() + Send + Sync>) -> Self {
        let items = Arc::new(Mutex::new(Vec::new()));
        Self { items }
    }

    fn snapshot(&self) -> Box<dyn PickerSnapshot<T>> {
        // Each query's results are append-only, so its current prefix is a stable snapshot.
        Box::new(VecSnapshot { items: Arc::clone(&self.items), len: self.items.lock().len() })
    }

    fn tick(&mut self, _timeout_ms: u64) {
        // No-op: matching is synchronous and instantaneous.
    }

    fn restart(&mut self) -> Arc<dyn MatcherInjector<T>> {
        self.items = Arc::new(Mutex::new(Vec::new()));
        self.injector()
    }

    fn injector(&self) -> Arc<dyn MatcherInjector<T>> {
        Arc::new(VecInjector { items: Arc::clone(&self.items) })
    }

    fn total_item_count(&self) -> usize {
        self.items.lock().len()
    }

    fn set_query(&mut self, _query: &str) {
        // No-op: no filtering based on query.
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::NoOpMatcher;
    use crate::matcher::PickerMatcher;

    #[test]
    fn snapshot_shares_items_but_keeps_its_captured_length() {
        let item = Arc::new(42);
        let matcher = NoOpMatcher::new(Arc::new(|| {}));
        let injector = matcher.injector();
        injector.push(Arc::clone(&item));
        let snapshot = matcher.snapshot();
        assert_eq!(Arc::strong_count(&item), 2);

        injector.push(Arc::new(43));
        assert_eq!(snapshot.matched_item_count(), 1);
        assert_eq!(snapshot.get_item(0), Some(item));
        assert_eq!(snapshot.get_item(1), None);
        assert_eq!(matcher.snapshot().matched_item_count(), 2);
    }

    #[test]
    fn stale_injectors_cannot_add_to_the_new_query() {
        let mut matcher = NoOpMatcher::new(Arc::new(|| {}));
        let old_injector = matcher.injector();
        old_injector.push(1);
        let new_injector = matcher.restart();
        old_injector.push(2);
        new_injector.push(3);

        let snapshot = matcher.snapshot();
        assert_eq!(snapshot.matched_item_count(), 1);
        assert_eq!(snapshot.get_item(0), Some(3));
    }
}
