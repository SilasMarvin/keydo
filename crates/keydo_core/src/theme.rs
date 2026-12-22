//! Themes: the style each scope is drawn in.
//!
//! The bundled themes with a palette expose it as a struct of colors, [`Noctis`]
//! and [`TokyoNight`]. Changing a color there changes every scope drawn
//! in it.
//!
//! ```
//! use keydo_core::catalog::Catalog;
//! use keydo_core::plugin::deps::ratatui::style::Color;
//! use keydo_core::theme::NOCTIS_BORDO;
//! use keydo_core::theme::Theme;
//! use keydo_core::theme::noctis::Noctis;
//!
//! # fn edit(themes: &mut Catalog<Theme>) {
//! let mut colors = Noctis::bordo();
//! colors.keyword = Color::from_u32(0xf7ab72);
//! themes.set(colors.theme(NOCTIS_BORDO));
//! # }
//! ```

use std::collections::HashMap;

use parking_lot::RwLock;
use ratatui::style::Color;
use ratatui::style::Style;

use crate::catalog::Entry;
use crate::syntax::Highlight;
use crate::syntax::scope::ScopeId;
use crate::theme::noctis::Noctis;
use crate::theme::tokyo_night::TokyoNight;

pub mod noctis;
pub mod scope;
mod terminal;
pub mod tokyo_night;

/// The theme a fresh config uses.
pub const NOCTIS_BORDO: &str = "noctis_bordo";
pub const NOCTIS_LUX: &str = "noctis_lux";
pub const TOKYO_NIGHT: &str = "tokyo_night";
/// Drawn in the terminal's own sixteen colors.
pub const TERMINAL: &str = "terminal";

impl Entry for Theme {
    const KIND: &'static str = "theme";

    fn name(&self) -> &str {
        &self.name
    }

    fn bundled() -> Vec<Self> {
        vec![
            terminal::theme(),
            Noctis::bordo().theme(NOCTIS_BORDO),
            Noctis::lux().theme(NOCTIS_LUX),
            TokyoNight::default().theme(TOKYO_NIGHT),
        ]
    }
}

#[derive(Clone, Debug, Default)]
pub struct Theme {
    name: String,

    styles: HashMap<String, Style>,
    resolved: ResolvedScopes,
}

/// What a [`ScopeId`] resolves to in one theme.
#[derive(Debug, Clone, Copy, Default)]
enum Resolved {
    #[default]
    Unresolved,
    Unstyled,
    Styled(Style),
}

/// Each [`ScopeId`]'s style, found on first draw.
#[derive(Default)]
struct ResolvedScopes(RwLock<Vec<Resolved>>);

impl Clone for ResolvedScopes {
    fn clone(&self) -> Self {
        Self(RwLock::new(self.0.read().clone()))
    }
}

impl std::fmt::Debug for ResolvedScopes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("ResolvedScopes").field(&self.0.read().len()).finish()
    }
}

/// A theme scope, named where a style is needed but the theme is not in hand, and resolved when
/// it is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemedStyle {
    scope: &'static str,
}

impl ThemedStyle {
    pub const fn new(scope: &'static str) -> Self {
        Self { scope }
    }

    pub fn resolve(&self, theme: &Theme) -> Style {
        theme.get(self.scope)
    }
}

impl Theme {
    /// A theme that styles nothing yet.
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), ..Self::default() }
    }

    /// This theme under another name, to change without changing the original.
    #[must_use]
    pub fn renamed(self, name: impl Into<String>) -> Self {
        Self { name: name.into(), ..self }
    }

    /// This theme with each of `styles` [`set`](Self::set).
    #[must_use]
    pub fn with<S: Into<String>>(mut self, styles: impl IntoIterator<Item = (S, Style)>) -> Self {
        for (scope, style) in styles {
            self.set(scope, style);
        }
        self
    }

    /// The style of `highlight`, or none for a scope this theme does not style.
    #[inline]
    pub(crate) fn highlight(&self, highlight: Highlight) -> Style {
        ScopeId::of(highlight).and_then(|scope| self.scope_style(scope)).unwrap_or_default()
    }

    /// The style of `scope`, or of the nearest scope it is beneath that this theme styles.
    pub fn scope_style(&self, scope: ScopeId) -> Option<Style> {
        let at = scope.index();
        let known = self.resolved.0.read().get(at).copied().unwrap_or_default();
        let resolved = match known {
            Resolved::Unresolved => {
                let found = self.try_get(scope.name()).map_or(Resolved::Unstyled, Resolved::Styled);
                let mut resolved = self.resolved.0.write();
                if resolved.len() <= at {
                    resolved.resize(at + 1, Resolved::Unresolved);
                }
                resolved[at] = found;
                found
            }
            known => known,
        };
        match resolved {
            Resolved::Styled(style) => Some(style),
            Resolved::Unresolved | Resolved::Unstyled => None,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn get(&self, scope: &str) -> Style {
        self.try_get(scope).unwrap_or_default()
    }

    /// Draws `scope` in `style`, in place of the whole style it had. A lone color is the
    /// foreground.
    pub fn set(&mut self, scope: impl Into<String>, style: impl Into<Style>) {
        self.resolved = ResolvedScopes::default();
        self.styles.insert(scope.into(), style.into());
    }

    /// Get the style of a scope, falling back to dot separated broader
    /// scopes. For example if `ui.text.muted` is not defined in the theme,
    /// `ui.text` is tried and then `ui` is tried.
    pub fn try_get(&self, scope: &str) -> Option<Style> {
        std::iter::successors(Some(scope), |s| Some(s.rsplit_once('.')?.0))
            .find_map(|s| self.styles.get(s).copied())
    }

    /// Get the style of a scope, without falling back to dot separated broader
    /// scopes. For example if `ui.text.muted` is not defined in the theme, it
    /// will return `None`, even if `ui.text` is.
    pub fn try_get_exact(&self, scope: &str) -> Option<Style> {
        self.styles.get(scope).copied()
    }

    /// What everything is drawn over: the text color on the background.
    pub fn base(&self) -> Style {
        Style {
            fg: self.get(scope::UI_TEXT).fg,
            bg: self.get(scope::UI_BACKGROUND).bg,
            ..Style::new()
        }
    }

    /// The chosen row of a list.
    pub fn selected_row(&self) -> Style {
        self.try_get_exact(scope::UI_MENU_SELECTED).unwrap_or_else(|| Style::new().reversed())
    }

    /// A title or section name.
    pub fn heading(&self) -> Style {
        self.try_get_exact(scope::UI_HEADING).unwrap_or_else(|| Style::new().bold())
    }

    pub fn is_16_color(&self) -> bool {
        self.styles.iter().all(|(_, style)| {
            [style.fg, style.bg].into_iter().all(|color| !matches!(color, Some(Color::Rgb(..))))
        })
    }
}

#[cfg(test)]
mod tests {
    use ratatui::style::Modifier;

    use super::*;

    #[test]
    fn a_themed_style_is_the_theme_s_style_for_its_scope() {
        let mut theme = Theme::default();
        theme.set("diff.minus", Style::new().fg(Color::Red));

        let themed = ThemedStyle::new("diff.minus").resolve(&theme);
        let silent = ThemedStyle::new("diff.plus").resolve(&theme);

        assert_eq!(themed, Style::new().fg(Color::Red));
        assert_eq!(silent, Style::default(), "a theme that says nothing draws plain text");
    }

    #[test]
    fn a_themed_style_falls_back_to_the_scope_around_it() {
        let mut theme = Theme::default();
        theme.set("ui.virtual", Style::new().fg(Color::Gray));

        let hint = ThemedStyle::new("ui.virtual.inlay-hint").resolve(&theme);

        assert_eq!(hint, Style::new().fg(Color::Gray));
    }

    #[test]
    fn a_highlight_naming_no_scope_has_no_style() {
        assert_eq!(
            Theme::default().highlight(Highlight::new(Highlight::MAX - 1)),
            Style::default()
        );
    }

    #[test]
    fn a_scope_is_styled_as_the_theme_scope_matching_most_of_it() {
        let theme = Theme::new("test").with([
            ("keyword", Style::new().fg(Color::Red)),
            ("keyword.control", Style::new().fg(Color::Green)),
            ("keyword.control.import.alias", Style::new().fg(Color::Blue)),
        ]);
        let fg = |name| theme.scope_style(ScopeId::intern(name)).and_then(|style| style.fg);

        assert_eq!(fg("keyword.control.import"), Some(Color::Green));
        assert_eq!(fg("keyword.operator"), Some(Color::Red));
        assert_eq!(fg("comment"), None);
    }

    #[test]
    fn a_style_set_after_a_scope_resolved_is_drawn() {
        let mut theme = Theme::default();
        let scope = ScopeId::intern("theme.test.set");
        assert_eq!(theme.scope_style(scope), None);

        theme.set("theme.test", Style::new().fg(Color::Red));

        assert_eq!(theme.highlight(scope.highlight()).fg, Some(Color::Red));
    }

    /// Scopes a bundled theme may leave to the fallback their documentation gives.
    const OPTIONAL: &[&str] = &[scope::UI_VIRTUAL_JUMP_LABEL, scope::UI_VIRTUAL_INDENT_GUIDE];
    /// Scopes themes style that are not drawn yet.
    const UNDRAWN: &[&str] = &[
        "ui.popup",
        "ui.menu",
        "ui.gutter",
        "ui.cursor.match",
        "ui.cursorline.primary",
        "ui.statusline.inactive",
        "ui.text.directory",
        "ui.virtual.ruler",
        "diagnostic.unnecessary",
        "diagnostic.deprecated",
    ];

    #[test]
    fn every_bundled_theme_styles_what_the_editor_draws() {
        for theme in Theme::bundled() {
            // The terminal's sixteen colors have no tint, and its own background is unknown.
            let unknown = |scope: &str| {
                theme.name() == TERMINAL
                    && (scope.ends_with(".line")
                        || [scope::UI_BACKGROUND, scope::UI_TEXT].contains(&scope))
            };
            for scope in scope::ALL {
                if !OPTIONAL.contains(scope) && !unknown(scope) {
                    let style = theme.try_get_exact(scope).unwrap_or_default();
                    assert_ne!(style, Style::default(), "{} {scope}", theme.name());
                }
            }
        }
    }

    #[test]
    fn no_bundled_theme_styles_an_interface_scope_nothing_knows() {
        for theme in Theme::bundled() {
            for name in theme.styles.keys() {
                let interface =
                    ["ui.", "diagnostic", "diff."].iter().any(|at| name.starts_with(at));
                let known = scope::ALL.contains(&name.as_str())
                    || UNDRAWN.contains(&name.as_str())
                    || name.starts_with("ui.statusline.mode.")
                    || name == "ui.virtual";
                assert!(!interface || known, "{} {name}", theme.name());
            }
        }
    }

    #[test]
    fn every_bundled_theme_tells_apart_what_is_drawn_side_by_side() {
        for theme in Theme::bundled() {
            let (name, fg) = (theme.name(), |scope| theme.get(scope).fg);
            assert_ne!(fg(scope::UI_TEXT_MUTED), fg(scope::UI_TEXT), "{name} muted text");
            assert_ne!(fg("comment"), fg(scope::UI_TEXT), "{name} comments");
            let [bar, mode] =
                [scope::UI_STATUSLINE, scope::UI_STATUSLINE_MODE].map(|scope| theme.get(scope).bg);
            assert!(mode.is_some() && mode != bar, "{name} mode block");
        }
    }

    #[test]
    fn every_bundled_theme_underlines_diagnostics() {
        for theme in Theme::bundled() {
            for scope in [
                scope::DIAGNOSTIC_ERROR,
                scope::DIAGNOSTIC_WARNING,
                scope::DIAGNOSTIC_INFO,
                scope::DIAGNOSTIC_HINT,
            ] {
                let drawn = theme.get(scope).add_modifier.contains(Modifier::UNDERLINED);
                assert!(drawn, "{} {scope}", theme.name());
            }
        }
    }

    #[test]
    fn a_palette_color_reaches_every_scope_drawn_in_it() {
        let mut colors = Noctis::bordo();
        colors.keyword = Color::Red;
        let theme = colors.theme("mine");

        assert_eq!(theme.name(), "mine");
        assert_eq!(theme.get("keyword").fg, Some(Color::Red));
        assert_eq!(theme.get("operator").fg, Some(Color::Red));
        assert_eq!(theme.get("ui.statusline.mode").bg, Some(Color::Red));
        assert_eq!(theme.get("ui.text"), Noctis::bordo().theme(NOCTIS_BORDO).get("ui.text"));
    }

    #[test]
    fn a_renamed_theme_is_changed_apart_from_the_original() {
        let original = Noctis::bordo().theme(NOCTIS_BORDO);
        let mut mine = original.clone().renamed("mine");
        mine.set("comment", Color::Red);

        assert_eq!(mine.get("comment"), Style::new().fg(Color::Red));
        assert_ne!(original.get("comment"), mine.get("comment"));
        assert_eq!(mine.get("string"), original.get("string"));
    }
}
