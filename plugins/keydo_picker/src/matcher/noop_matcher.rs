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
        // Items are only appended until `restart` replaces them, so a captured prefix is stable.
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
mod tests;
