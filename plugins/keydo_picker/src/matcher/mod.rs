//! Matcher abstraction for the picker.
//!
//! Provides a pluggable matching/filtering layer so the picker can work with
//! different backends (nucleo fuzzy matching, simple lists, etc.).
//!
//! # Architecture
//!
//! - `PickerMatcher<T>`: The runtime interface for matching — snapshot(), tick(), restart(),
//!   injector(), set_query()
//! - `PickerMatcherFactory<T>`: Factory trait providing `new()` for PickerWidget
//! - `MatcherInjector<T>`: Cloneable handle for pushing items into a matcher
//! - `PickerSnapshot<T>`: Immutable snapshot of current matching results
//!
//! # Thread Safety
//!
//! All traits and types in this module are `Send + Sync`. The item type `T` must
//! implement `PickerItem`, which requires `Send + Sync + 'static`.
//!
//! # Note on Module Coupling
//!
//! `matcher/mod.rs` re-exports `PickerItem` from its parent crate (`lib.rs`) so that
//! matcher implementations can reference it in their trait bounds. This is an
//! intentional intra-crate dependency.

pub mod noop_matcher;
pub mod nucleo_matcher;

pub use noop_matcher::NoOpMatcher;
pub use nucleo_matcher::NucleoMatcher;

use std::sync::Arc;

// Re-export PickerItem so matchers can use it in their impls.
pub use crate::PickerItem;

// ── PickerEntry ────────────────────────────────────────────────────────────────

/// Wraps a user item with metadata needed for matching.
/// Stored by the matcher's internal item stream.
#[derive(Clone)]
pub struct PickerEntry<T> {
    pub item: T,
}

impl<T> PickerEntry<T> {
    pub fn new(item: T) -> Self {
        Self { item }
    }
}

// PickerEntry is Send + Sync whenever T is
unsafe impl<T: Send + Sync> Send for PickerEntry<T> {}
unsafe impl<T: Send + Sync> Sync for PickerEntry<T> {}

// ── MatcherInjectorInner ────────────────────────────────────────────────────

/// Boxed inner for MatcherInjector - allows different implementations.
pub trait MatcherInjectorInner<T>: Send + Sync + 'static {
    fn push(&self, entry: PickerEntry<T>);
    fn clone_box(&self) -> Box<dyn MatcherInjectorInner<T>>;
}

/// Cloneable handle for pushing items into a matcher from any thread.
pub struct MatcherInjector<T> {
    pub(crate) inner: Box<dyn MatcherInjectorInner<T>>,
}

impl<T: 'static> MatcherInjector<T> {
    pub fn push(&self, item: T) {
        self.inner.push(PickerEntry::new(item));
    }
}

impl<T: 'static> Clone for MatcherInjector<T> {
    fn clone(&self) -> Self {
        Self { inner: self.inner.clone_box() }
    }
}

// ── PickerSnapshotInner ─────────────────────────────────────────────────────

/// Boxed inner for PickerSnapshot - allows different implementations.
///
/// # Minimum Bounds
///
/// Implementors must require `T: Send + Sync` (matching the parent trait's bounds)
/// and may require additional bounds as needed (e.g., `Clone` for `get_item` to return owned
/// values).
pub trait PickerSnapshotInner<T>: Send + Sync {
    fn matched_item_count(&self) -> usize;
    fn get_item(&self, idx: usize) -> Option<PickerEntry<T>>;
}

/// Abstracted snapshot produced by the matcher.
pub struct PickerSnapshot<T> {
    pub(crate) inner: Box<dyn PickerSnapshotInner<T>>,
}

impl<T> PickerSnapshot<T> {
    pub fn matched_item_count(&self) -> usize {
        self.inner.matched_item_count()
    }

    pub fn get_item(&self, idx: usize) -> Option<PickerEntry<T>> {
        self.inner.get_item(idx)
    }
}

// ── PickerMatcher trait ────────────────────────────────────────────────────────

/// All matching/filtering logic lives behind this trait.
/// Implementations manage the item stream, tick behavior, query updates,
/// and snapshot generation.
pub trait PickerMatcher<T>: Send + Sync + 'static {
    /// Returns a snapshot of the current matching results.
    fn snapshot(&self) -> PickerSnapshot<T>;

    /// Advances the matcher (tick for nucleo, no-op for NoOp).
    /// Call once per render frame.
    fn tick(&mut self, timeout_ms: u64);

    /// Restarts the item stream, clearing all prior items.
    /// Returns the new active injector.
    fn restart(&mut self) -> MatcherInjector<T>;

    /// Returns the currently active injector.
    fn injector(&self) -> MatcherInjector<T>;

    /// Number of total items currently held by the matcher.
    fn total_item_count(&self) -> usize;

    /// Updates the query pattern (for fuzzy matchers, re-parses nucleo pattern).
    /// For NoOp matchers, this is a no-op.
    fn set_query(&mut self, query: &str);
}

/// Factory trait for creating matcher instances.
pub trait PickerMatcherFactory<T>: PickerMatcher<T> {
    fn new(notify: Arc<dyn Fn() + Send + Sync>) -> Self;
}

// ── Type aliases for the two built-in matchers ────────────────────────────────

use crate::PickerWidget;

pub type NucleoPickerWidget<T> = PickerWidget<NucleoMatcher<T>, T>;
pub type NoOpPickerWidget<T> = PickerWidget<NoOpMatcher<T>, T>;