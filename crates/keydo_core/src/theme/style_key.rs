use ratatui::style::Style;

/// Names one style the interface draws in, and says how it looks in a theme that does not set it.
///
/// A plugin declares its own as constants. Two keys with one name share what a theme sets, so
/// begin the name with the plugin's.
///
/// ```
/// use keydo_core::theme::StyleKey;
/// use keydo_core::theme::ui;
///
/// /// The marker beside a breakpoint.
/// pub const BREAKPOINT: StyleKey = StyleKey::like("my_debugger.breakpoint", &ui::ERROR);
/// ```
#[derive(Clone, Copy)]
pub struct StyleKey {
    name: &'static str,
    fallback: Fallback,
}

// Constants rather than a function of the theme, so keys that fall back to each other do not
// compile.
#[derive(Clone, Copy)]
pub(super) enum Fallback {
    Style(Style),
    Like(&'static StyleKey),
    From(&'static StyleKey, fn(Style) -> Style),
}

impl StyleKey {
    /// A key drawn in `fallback` when a theme does not set it.
    pub const fn new(name: &'static str, fallback: Style) -> Self {
        Self { name, fallback: Fallback::Style(fallback) }
    }

    /// A key drawn as `other` is when a theme does not set it.
    pub const fn like(name: &'static str, other: &'static StyleKey) -> Self {
        Self { name, fallback: Fallback::Like(other) }
    }

    /// A key drawn in what `derive` makes of `other`'s style when a theme does not set it. The
    /// style has the foreground [`Theme::fg`](super::Theme::fg) finds for `other`.
    pub const fn derived(
        name: &'static str,
        other: &'static StyleKey,
        derive: fn(Style) -> Style,
    ) -> Self {
        Self { name, fallback: Fallback::From(other, derive) }
    }

    pub const fn name(&self) -> &'static str {
        self.name
    }

    pub(super) const fn fallback(&self) -> Fallback {
        self.fallback
    }
}

impl PartialEq for StyleKey {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

impl Eq for StyleKey {}

impl std::fmt::Debug for StyleKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("StyleKey").field(&self.name).finish()
    }
}
