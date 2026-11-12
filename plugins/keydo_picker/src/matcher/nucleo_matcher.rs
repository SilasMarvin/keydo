//! Nucleo-based fuzzy matcher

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

/// Wrapper around nucleo's snapshot that provides a zero-allocation
/// interface for rendering only visible rows.
pub struct NucleoSnapshot<'a, T: Send + Sync + 'static> {
    inner: &'a nucleo::Snapshot<T>,
}

impl<T: Clone + Send + Sync + PickerItem + 'static> PickerSnapshot<T> for NucleoSnapshot<'_, T> {
    fn matched_item_count(&self) -> usize {
        self.inner.matched_item_count() as usize
    }

    fn get_item(&self, idx: usize) -> Option<T> {
        self.inner.get_matched_item(idx as u32).map(|item| (*item.data).clone())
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
    last_query: String,
}

impl<T: PickerItem + Clone + Send + Sync> PickerMatcher<T> for NucleoMatcher<T> {
    fn new(notify: Arc<dyn Fn() + Send + Sync>) -> Self {
        let mut inner = Nucleo::new(Config::DEFAULT.match_paths(), notify, None, 1);
        inner.pattern.reparse(0, "", CaseMatching::Smart, Normalization::Smart, true);
        Self { inner, last_query: String::new() }
    }

    fn snapshot(&self) -> Box<dyn PickerSnapshot<T> + '_> {
        Box::new(NucleoSnapshot { inner: self.inner.snapshot() })
    }

    fn tick(&mut self, timeout_ms: u64) -> bool {
        self.inner.tick(timeout_ms).running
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
        self.inner.pattern.reparse(
            0,
            query,
            CaseMatching::Smart,
            Normalization::Smart,
            query.starts_with(&self.last_query),
        );
        self.last_query = query.to_string();
    }
}
