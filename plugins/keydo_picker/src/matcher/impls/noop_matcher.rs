//! No-op matcher - stores all items, no filtering.

use std::sync::Arc;
use std::sync::Mutex;

use crate::matcher::MatcherInjector;
use crate::matcher::MatcherInjectorInner;
use crate::matcher::PickerEntry;
use crate::matcher::PickerMatcher;
use crate::matcher::PickerMatcherFactory;
use crate::matcher::PickerSnapshot;
use crate::matcher::PickerSnapshotInner;

// ── VecInjectorInner ─────────────────────────────────────────────────────────

pub(crate) struct VecInjectorInner<T> {
    items: Arc<Mutex<Vec<PickerEntry<T>>>>,
}

impl<T> VecInjectorInner<T> {
    pub fn new(items: Arc<Mutex<Vec<PickerEntry<T>>>>) -> Self {
        Self { items }
    }
}

impl<T: Send + Sync + 'static> MatcherInjectorInner<T> for VecInjectorInner<T> {
    fn push(&self, entry: PickerEntry<T>) {
        self.items.lock().unwrap().push(entry);
    }

    fn clone_box(&self) -> Box<dyn MatcherInjectorInner<T>> {
        Box::new(Self { items: Arc::clone(&self.items) })
    }
}

// ── VecSnapshotInner ─────────────────────────────────────────────────────────

pub(crate) struct VecSnapshotInner<T> {
    items: Vec<PickerEntry<T>>,
}

impl<T: Clone + Send + Sync> PickerSnapshotInner<T> for VecSnapshotInner<T> {
    fn matched_item_count(&self) -> usize {
        self.items.len()
    }

    fn get_item(&self, idx: usize) -> Option<PickerEntry<T>> {
        self.items.get(idx).cloned()
    }
}

// ── NoOpMatcher ────────────────────────────────────────────────────────────

/// A matcher that stores all items and returns them all.
/// No filtering, no fuzzy matching - just a list navigator.
pub struct NoOpMatcher<T: Send + Sync + 'static> {
    items: Arc<Mutex<Vec<PickerEntry<T>>>>,
    injector: MatcherInjector<T>,
}

impl<T: Send + Sync + Clone + 'static> PickerMatcherFactory<T> for NoOpMatcher<T> {
    #[allow(dead_code)]
    fn new(_notify: Arc<dyn Fn() + Send + Sync>) -> Self {
        let items = Arc::new(Mutex::new(Vec::new()));
        let injector =
            MatcherInjector { inner: Box::new(VecInjectorInner::new(Arc::clone(&items))) };

        Self { items, injector }
    }
}

impl<T: Send + Sync + Clone + 'static> PickerMatcher<T> for NoOpMatcher<T> {
    fn snapshot(&self) -> PickerSnapshot<T> {
        PickerSnapshot {
            inner: Box::new(VecSnapshotInner { items: self.items.lock().unwrap().clone() }),
        }
    }

    fn tick(&mut self, _timeout_ms: u64) {
        // No-op: matching is synchronous and instantaneous.
    }

    fn restart(&mut self) -> MatcherInjector<T> {
        self.items.lock().unwrap().clear();
        MatcherInjector { inner: Box::new(VecInjectorInner::new(Arc::clone(&self.items))) }
    }

    fn injector(&self) -> MatcherInjector<T> {
        self.injector.clone()
    }

    fn total_item_count(&self) -> usize {
        self.items.lock().unwrap().len()
    }

    fn set_query(&mut self, _query: &str) {
        // No-op: no filtering based on query.
    }
}
