//! Built-in matcher implementations.

pub use super::PickerMatcherFactory;
use crate::PickerWidget;

pub mod noop_matcher;
pub mod nucleo_matcher;

pub use noop_matcher::NoOpMatcher;
pub use nucleo_matcher::NucleoMatcher;

// ── Type aliases for the two built-in matchers ────────────────────────────────

pub type NucleoPickerWidget<T> = PickerWidget<NucleoMatcher<T>, T>;
pub type NoOpPickerWidget<T> = PickerWidget<NoOpMatcher<T>, T>;