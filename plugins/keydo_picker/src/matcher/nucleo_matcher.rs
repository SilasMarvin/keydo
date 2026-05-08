//! Nucleo-based fuzzy matcher.

use std::sync::Arc;

use nucleo::Config;
use nucleo::Injector;
use nucleo::Nucleo;
use nucleo::pattern::CaseMatching;
use nucleo::pattern::Normalization;

use crate::PickerItem;
use crate::matcher::MatcherInjector;
use crate::matcher::MatcherInjectorInner;
use crate::matcher::PickerEntry;
use crate::matcher::PickerMatcher;
use crate::matcher::PickerMatcherFactory;
use crate::matcher::PickerSnapshot;
use crate::matcher::PickerSnapshotInner;

// ── NucleoInjectorInner ──────────────────────────────────────────────────────

pub(crate) struct NucleoInjectorInner<T> {
    inner: Injector<PickerEntry<T>>,
}

impl<T: Send + Sync + PickerItem> MatcherInjectorInner<T> for NucleoInjectorInner<T> {
    fn push(&self, entry: PickerEntry<T>) {
        self.inner.push(entry, |e, cols| {
            cols[0] = e.item.filter_text().into();
        });
    }

    fn clone_box(&self) -> Box<dyn MatcherInjectorInner<T>> {
        Box::new(Self { inner: self.inner.clone() })
    }
}

// ── NucleoSnapshotInner ─────────────────────────────────────────────────────

pub(crate) struct NucleoSnapshotInner<T: Clone> {
    items: Vec<PickerEntry<T>>,
}

impl<T: Clone + PickerItem + Send + Sync> PickerSnapshotInner<T> for NucleoSnapshotInner<T> {
    fn matched_item_count(&self) -> usize {
        self.items.len()
    }

    fn get_item(&self, idx: usize) -> Option<PickerEntry<T>> {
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
    inner: Nucleo<PickerEntry<T>>,
    injector: MatcherInjector<T>,
}

impl<T: PickerItem + Clone + Send + Sync> PickerMatcherFactory<T> for NucleoMatcher<T> {
    fn new(notify: Arc<dyn Fn() + Send + Sync>) -> Self {
        let mut inner = Nucleo::new(Config::DEFAULT.match_paths(), notify, None, 1);
        inner.pattern.reparse(0, "", CaseMatching::Smart, Normalization::Smart, true);
        let nucleo_injector = inner.injector();
        let injector =
            MatcherInjector { inner: Box::new(NucleoInjectorInner { inner: nucleo_injector }) };

        Self { inner, injector }
    }
}

impl<T: PickerItem + Clone + Send + Sync> PickerMatcher<T> for NucleoMatcher<T> {
    fn snapshot(&self) -> PickerSnapshot<T> {
        let items: Vec<_> =
            self.inner.snapshot().matched_items(..).map(|m| m.data.clone()).collect();

        PickerSnapshot { inner: Box::new(NucleoSnapshotInner { items }) }
    }

    fn tick(&mut self, timeout_ms: u64) {
        let _ = self.inner.tick(timeout_ms);
    }

    fn restart(&mut self) -> MatcherInjector<T> {
        self.inner.restart(true);
        let nucleo_injector = self.inner.injector();
        MatcherInjector { inner: Box::new(NucleoInjectorInner { inner: nucleo_injector }) }
    }

    fn injector(&self) -> MatcherInjector<T> {
        self.injector.clone()
    }

    fn total_item_count(&self) -> usize {
        self.inner.snapshot().item_count() as usize
    }

    fn set_query(&mut self, query: &str) {
        self.inner.pattern.reparse(0, query, CaseMatching::Smart, Normalization::Smart, true);
    }
}
