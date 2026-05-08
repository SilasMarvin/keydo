//! Built-in matcher implementations.

pub use super::matcher::PickerMatcherFactory;
pub use super::matchers::noop_matcher::NoOpMatcher;
pub use super::matchers::nucleo_matcher::NucleoMatcher;
use crate::PickerWidget;

pub mod noop_matcher;
pub mod nucleo_matcher;

// ── Type aliases for the two built-in matchers ────────────────────────────────

pub type NucleoPickerWidget<T> = PickerWidget<NucleoMatcher<T>, T>;
pub type NoOpPickerWidget<T> = PickerWidget<NoOpMatcher<T>, T>;
