//! Themes: the style each part of the interface and each syntax scope is drawn in.
//!
//! The interface is styled by [`StyleKey`]: Keydo's own are in [`ui`], and a plugin declares any it
//! adds. Code is styled by scope name, since names come from highlight queries.
//!
//! The Noctis and Tokyo Night themes expose their palettes as structs of colors, [`Noctis`] and
//! [`TokyoNight`]. Changing a color there changes every scope drawn in it.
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
use crate::theme::style_key::Fallback;
use crate::theme::tokyo_night::TokyoNight;

mod ayu;
mod catppuccin;
mod dark_plus;
mod dracula;
mod everforest;
mod flexoki;
mod github;
mod gruvbox;
mod gruvbox_material;
mod iceberg;
mod kanagawa;
mod material_palenight;
mod monokai;
mod night_owl;
mod nightfox;
pub mod noctis;
mod nord;
mod one;
mod poimandres;
mod rose_pine;
mod solarized;
mod sonokai;
mod style_key;
mod terminal;
pub mod tokyo_night;
pub mod ui;
mod vesper;

pub use style_key::StyleKey;

pub const AYU_DARK: &str = "ayu_dark";
pub const AYU_MIRAGE: &str = "ayu_mirage";
pub const AYU_LIGHT: &str = "ayu_light";
pub const CATPPUCCIN_MOCHA: &str = "catppuccin_mocha";
pub const CATPPUCCIN_MACCHIATO: &str = "catppuccin_macchiato";
pub const CATPPUCCIN_FRAPPE: &str = "catppuccin_frappe";
pub const CATPPUCCIN_LATTE: &str = "catppuccin_latte";
pub const DARK_PLUS: &str = "dark_plus";
pub const DRACULA: &str = "dracula";
pub const EVERFOREST_DARK: &str = "everforest_dark";
pub const EVERFOREST_LIGHT: &str = "everforest_light";
pub const FLEXOKI_DARK: &str = "flexoki_dark";
pub const FLEXOKI_LIGHT: &str = "flexoki_light";
pub const GITHUB_DARK: &str = "github_dark";
pub const GITHUB_DARK_DIMMED: &str = "github_dark_dimmed";
pub const GITHUB_DARK_HIGH_CONTRAST: &str = "github_dark_high_contrast";
pub const GITHUB_LIGHT: &str = "github_light";
pub const GITHUB_LIGHT_HIGH_CONTRAST: &str = "github_light_high_contrast";
pub const GRUVBOX_DARK: &str = "gruvbox_dark";
pub const GRUVBOX_DARK_HARD: &str = "gruvbox_dark_hard";
pub const GRUVBOX_LIGHT: &str = "gruvbox_light";
pub const GRUVBOX_MATERIAL_DARK: &str = "gruvbox_material_dark";
pub const ICEBERG_DARK: &str = "iceberg_dark";
pub const ICEBERG_LIGHT: &str = "iceberg_light";
pub const KANAGAWA_WAVE: &str = "kanagawa_wave";
pub const KANAGAWA_DRAGON: &str = "kanagawa_dragon";
pub const KANAGAWA_LOTUS: &str = "kanagawa_lotus";
pub const MATERIAL_PALENIGHT: &str = "material_palenight";
pub const MONOKAI: &str = "monokai";
pub const NIGHT_OWL: &str = "night_owl";
pub const NIGHTFOX: &str = "nightfox";
pub const CARBONFOX: &str = "carbonfox";
/// The theme a fresh config uses.
pub const NOCTIS_BORDO: &str = "noctis_bordo";
pub const NOCTIS_LUX: &str = "noctis_lux";
pub const NORD: &str = "nord";
pub const ONE_DARK: &str = "one_dark";
pub const ONE_LIGHT: &str = "one_light";
pub const POIMANDRES: &str = "poimandres";
pub const ROSE_PINE: &str = "rose_pine";
pub const ROSE_PINE_MOON: &str = "rose_pine_moon";
pub const ROSE_PINE_DAWN: &str = "rose_pine_dawn";
pub const SOLARIZED_DARK: &str = "solarized_dark";
pub const SOLARIZED_LIGHT: &str = "solarized_light";
pub const SONOKAI: &str = "sonokai";
pub const TOKYO_NIGHT: &str = "tokyo_night";
pub const TOKYO_NIGHT_STORM: &str = "tokyo_night_storm";
pub const TOKYO_NIGHT_MOON: &str = "tokyo_night_moon";
pub const TOKYO_NIGHT_DAY: &str = "tokyo_night_day";
pub const VESPER: &str = "vesper";
/// Drawn in the terminal's own sixteen colors.
pub const TERMINAL: &str = "terminal";

impl Entry for Theme {
    const KIND: &'static str = "theme";

    fn name(&self) -> &str {
        &self.name
    }

    fn bundled() -> Vec<Self> {
        let mut themes = vec![
            terminal::theme(),
            Noctis::bordo().theme(NOCTIS_BORDO),
            Noctis::lux().theme(NOCTIS_LUX),
            TokyoNight::default().theme(TOKYO_NIGHT),
            TokyoNight::storm().theme(TOKYO_NIGHT_STORM),
            TokyoNight::moon().theme(TOKYO_NIGHT_MOON),
            TokyoNight::day().theme(TOKYO_NIGHT_DAY),
        ];
        themes.extend(ayu::themes());
        themes.extend(catppuccin::themes());
        themes.extend(dark_plus::themes());
        themes.extend(dracula::themes());
        themes.extend(everforest::themes());
        themes.extend(flexoki::themes());
        themes.extend(github::themes());
        themes.extend(gruvbox::themes());
        themes.extend(gruvbox_material::themes());
        themes.extend(iceberg::themes());
        themes.extend(kanagawa::themes());
        themes.extend(material_palenight::themes());
        themes.extend(monokai::themes());
        themes.extend(night_owl::themes());
        themes.extend(nightfox::themes());
        themes.extend(nord::themes());
        themes.extend(one::themes());
        themes.extend(poimandres::themes());
        themes.extend(rose_pine::themes());
        themes.extend(solarized::themes());
        themes.extend(sonokai::themes());
        themes.extend(vesper::themes());
        themes
    }
}

#[derive(Clone, Debug, Default)]
pub struct Theme {
    name: String,
    /// By [`StyleKey::name`], holding only what the theme sets.
    interface: HashMap<&'static str, Style>,
    /// By lowercase mode title.
    modes: HashMap<String, Style>,
    syntax: HashMap<String, Style>,
    resolved: ResolvedScopes,
}

/// `percent` of `over` on `under`, for a tint a theme's own palette leaves out.
const fn mix(over: Color, under: Color, percent: u16) -> Color {
    const fn channel(over: u8, under: u8, percent: u16) -> u8 {
        ((over as u16 * percent + under as u16 * (100 - percent) + 50) / 100) as u8
    }
    match (over, under) {
        (Color::Rgb(r, g, b), Color::Rgb(ur, ug, ub)) => {
            Color::Rgb(channel(r, ur, percent), channel(g, ug, percent), channel(b, ub, percent))
        }
        _ => under,
    }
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
    pub fn with(mut self, styles: impl IntoIterator<Item = (StyleKey, Style)>) -> Self {
        for (key, style) in styles {
            self.set(key, style);
        }
        self
    }

    /// This theme with each of `styles` set as [`set_mode`](Self::set_mode) does.
    #[must_use]
    pub fn with_modes<'a>(mut self, styles: impl IntoIterator<Item = (&'a str, Style)>) -> Self {
        for (title, style) in styles {
            self.set_mode(title, style);
        }
        self
    }

    /// This theme with each of `styles` set as [`set_syntax`](Self::set_syntax) does.
    #[must_use]
    pub fn with_syntax<S: Into<String>>(
        mut self,
        styles: impl IntoIterator<Item = (S, Style)>,
    ) -> Self {
        for (scope, style) in styles {
            self.set_syntax(scope, style);
        }
        self
    }

    /// The style of `highlight`, or none for a scope this theme does not style.
    #[inline]
    pub(crate) fn highlight(&self, highlight: Highlight) -> Style {
        ScopeId::of(highlight).and_then(|scope| self.scope_style(scope)).unwrap_or_default()
    }

    /// The style of `scope`, as [`syntax`](Self::syntax) finds it.
    pub fn scope_style(&self, scope: ScopeId) -> Option<Style> {
        let at = scope.index();
        let known = self.resolved.0.read().get(at).copied().unwrap_or_default();
        let resolved = match known {
            Resolved::Unresolved => {
                let found = self.syntax(scope.name()).map_or(Resolved::Unstyled, Resolved::Styled);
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

    /// The style of `key`: what this theme sets, or else the key's fallback.
    pub fn get(&self, key: StyleKey) -> Style {
        self.interface.get(key.name()).copied().unwrap_or_else(|| self.fallback(key))
    }

    /// The color of what is drawn in one color, such as a sign. A style set without a foreground
    /// leaves it to the key's fallback, and [`Color::Reset`] is the end of the line.
    pub fn fg(&self, key: StyleKey) -> Color {
        self.try_fg(key).unwrap_or(Color::Reset)
    }

    fn try_fg(&self, key: StyleKey) -> Option<Color> {
        let own = self.interface.get(key.name()).and_then(|style| style.fg);
        own.or_else(|| match key.fallback() {
            Fallback::Like(other) => self.try_fg(*other),
            Fallback::Style(_) | Fallback::From(..) => self.fallback(key).fg,
        })
    }

    fn fallback(&self, key: StyleKey) -> Style {
        match key.fallback() {
            Fallback::Style(style) => style,
            Fallback::Like(other) => self.get(*other),
            Fallback::From(other, derive) => {
                derive(Style { fg: self.try_fg(*other), ..self.get(*other) })
            }
        }
    }

    /// Draws `key` in `style`, in place of the whole style it had.
    pub fn set(&mut self, key: StyleKey, style: Style) {
        // Queries capture some keys by name.
        self.resolved = ResolvedScopes::default();
        self.interface.insert(key.name(), style);
    }

    /// The status line's mode block in the mode titled `title`, or [`ui::STATUSLINE_MODE`] for a
    /// mode this theme does not style.
    pub fn mode(&self, title: &str) -> Style {
        let own = self.modes.get(&title.to_lowercase()).copied();
        own.unwrap_or_else(|| self.get(ui::STATUSLINE_MODE))
    }

    /// Draws the mode block in `style` in any mode titled `title`, in upper or lower case.
    pub fn set_mode(&mut self, title: &str, style: Style) {
        self.modes.insert(title.to_lowercase(), style);
    }

    /// The style of the syntax scope `scope`, or of the nearest scope it is beneath that this
    /// theme styles: `keyword.control` and then `keyword`.
    ///
    /// Queries for diffs and logs capture names such as `diff.plus` and `error`. Those take the
    /// style set for the key in [`ui`] of that name, unless the theme styles the scope itself.
    pub fn syntax(&self, scope: &str) -> Option<Style> {
        std::iter::successors(Some(scope), |s| Some(s.rsplit_once('.')?.0)).find_map(|s| {
            let captured = || {
                let key = ui::CAPTURED.iter().find(|key| key.name() == s)?;
                self.interface.get(key.name())
            };
            self.syntax.get(s).or_else(captured).copied()
        })
    }

    /// Draws code in `scope` in `style`, in place of the whole style it had. A lone color is the
    /// foreground.
    pub fn set_syntax(&mut self, scope: impl Into<String>, style: impl Into<Style>) {
        self.resolved = ResolvedScopes::default();
        self.syntax.insert(scope.into(), style.into());
    }

    /// What everything is drawn over: the text color on the background.
    pub fn base(&self) -> Style {
        Style { fg: self.get(ui::TEXT).fg, bg: self.get(ui::BACKGROUND).bg, ..Style::new() }
    }

    /// The style that fills a surface such as [`ui::POPUP`]: `key` over [`base`](Self::base), so
    /// nothing beneath shows through.
    pub fn surface(&self, key: StyleKey) -> Style {
        self.base().patch(self.get(key))
    }
}

#[cfg(test)]
mod tests;
