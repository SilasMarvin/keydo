//! Nucleo-based fuzzy matcher.

use std::sync::Arc;

use nucleo::Config;
use nucleo::Injector;
use nucleo::Nucleo;
use nucleo::pattern::CaseMatching;
use nucleo::pattern::Normalization;

use crate::PickerItem;
use crate::matcher::MatcherInjector;
use crate::matcher::PickerMatcher;
use crate::matcher::PickerSnapshot;

// ── NucleoInjector ────────────────────────────────────────────────────────────

/// Injector that wraps nucleo's injector.
pub struct NucleoInjector<T> {
    inner: Injector<T>,
}

impl<T: Send + Sync + PickerItem> MatcherInjector<T> for NucleoInjector<T> {
    fn push(&self, entry: T) {
        self.inner.push(entry, |e, cols| {
            cols[0] = e.filter_text().into();
        });
    }
}

// ── NucleoSnapshot ─────────────────────────────────────────────────────────

pub struct NucleoSnapshot<T: Clone> {
    items: Vec<T>,
}

impl<T: Clone + PickerItem + Send + Sync> PickerSnapshot<T> for NucleoSnapshot<T> {
    fn matched_item_count(&self) -> usize {
        self.items.len()
    }

    fn get_item(&self, idx: usize) -> Option<T> {
        self.items.get(idx).cloned()
    }
}

// ── NucleoMatcher ────────────────────────────────────────────────────────────

/// A matcher using nucleo for fuzzy filtering.
/// User input is matched against `item.filter_text()` via nucleo's pattern engine.
///
/// Note: `T` must implement `PickerItem` (which includes `Send + Sync`) and `Clone`
/// because nucleo clones items into its snapshot.
pub struct NucleoMatcher<T: PickerItem + Clone> {
    inner: Nucleo<T>,
}

impl<T: PickerItem + Clone + Send + Sync> PickerMatcher<T> for NucleoMatcher<T> {
    fn new(notify: Arc<dyn Fn() + Send + Sync>) -> Self {
        let mut inner = Nucleo::new(Config::DEFAULT.match_paths(), notify, None, 1);
        inner.pattern.reparse(0, "", CaseMatching::Smart, Normalization::Smart, true);
        Self { inner }
    }

    fn snapshot(&self) -> Box<dyn PickerSnapshot<T>> {
        let items: Vec<_> =
            self.inner.snapshot().matched_items(..).map(|m| m.data.clone()).collect();

        Box::new(NucleoSnapshot { items })
    }

    fn tick(&mut self, timeout_ms: u64) {
        let _ = self.inner.tick(timeout_ms);
    }

    fn restart(&mut self) -> Arc<dyn MatcherInjector<T>> {
        self.inner.restart(true);
        Arc::new(NucleoInjector { inner: self.inner.injector() })
    }

    fn injector(&self) -> Arc<dyn MatcherInjector<T>> {
        Arc::new(NucleoInjector { inner: self.inner.injector() })
    }

    fn total_item_count(&self) -> usize {
        self.inner.snapshot().item_count() as usize
    }

    fn set_query(&mut self, query: &str) {
        self.inner.pattern.reparse(0, query, CaseMatching::Smart, Normalization::Smart, true);
    }
}

