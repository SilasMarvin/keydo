//! Matcher abstraction for the picker.
//!
//! Provides a pluggable matching/filtering layer so the picker can work with
//! different backends (nucleo fuzzy matching, simple lists, etc.).
//!
//! # Architecture
//!
//! - `PickerMatcher<T>`: The runtime interface for matching — new(), snapshot(), tick(), restart(),
//!   injector(), set_query()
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

use std::sync::Arc;

pub use noop_matcher::NoOpMatcher;
pub use nucleo_matcher::NucleoMatcher;

// Re-export PickerItem so matchers can use it in their impls.
pub use crate::PickerItem;

// ── MatcherInjector ────────────────────────────────────────────────────────

/// Push items into a matcher from any thread.
pub trait MatcherInjector<T>: Send + Sync + 'static {
    fn push(&self, entry: T);
}

// ── PickerSnapshot ───────────────────────────────────────────────────────────

/// Immutable snapshot of matching results.
pub trait PickerSnapshot<T>: Send + Sync {
    fn matched_item_count(&self) -> usize;
    fn get_item(&self, idx: usize) -> Option<T>;
}

// ── PickerMatcher trait ────────────────────────────────────────────────────────

/// All matching/filtering logic lives behind this trait.
/// Implementations manage the item stream, tick behavior, query updates,
/// and snapshot generation.
pub trait PickerMatcher<T>: Send + Sync + 'static {
    /// Create a new matcher instance.
    /// `notify` is called, from any thread, whenever a tick would list something new.
    fn new(notify: Arc<dyn Fn() + Send + Sync>) -> Self;

    /// Returns a snapshot of the current matching results.
    fn snapshot(&self) -> Box<dyn PickerSnapshot<T> + '_>;

    /// Advances the matcher, taking in what was pushed and what has matched since, and says
    /// whether it is still matching. Call from a handler; a frame only reads the snapshot.
    fn tick(&mut self, timeout_ms: u64) -> bool;

    /// Restarts the item stream, clearing all prior items, and returns the new injector.
    /// Injectors returned before this push nowhere.
    fn restart(&mut self) -> Arc<dyn MatcherInjector<T>>;

    /// Returns the currently active injector.
    fn injector(&self) -> Arc<dyn MatcherInjector<T>>;

    /// Number of total items currently held by the matcher.
    fn total_item_count(&self) -> usize;

    /// Updates the query pattern (for fuzzy matchers, re-parses nucleo pattern).
    /// For NoOp matchers, this is a no-op.
    fn set_query(&mut self, query: &str);
}
