use std::collections::HashMap;
use std::collections::HashSet;
use std::path::Path;
use std::path::PathBuf;
use std::str;
use std::sync::Arc;
use std::sync::LazyLock;

use keydo_loader::config::default_theme_dirs;
use keydo_loader::merge_toml_values;
use parking_lot::RwLock;
use ratatui::style::Color;
use ratatui::style::Modifier;
use ratatui::style::Style;
use serde::Deserialize;
use serde::Deserializer;
use snafu::ResultExt;
use snafu::Snafu;
use toml::Value;
use toml::map::Map;
use tracing::warn;

use crate::config::ThemeConfig;
use crate::syntax::Highlight;
use crate::syntax::scope::ScopeId;

pub static BASE16_DEFAULT_THEME_DATA: LazyLock<Value> = LazyLock::new(|| {
    let bytes = include_bytes!("../../../runtime/themes/base16.toml");
    toml::from_str(str::from_utf8(bytes).unwrap()).expect("Failed to parse base 16 default theme")
});

/// The theme a fresh config uses. Embedded so it loads before runtime assets are installed.
pub const NOCTIS_BORDO: &str = "noctis_bordo";

/// The theme built into the binary alongside [`NOCTIS_BORDO`].
pub const BASE16_DEFAULT: &str = "base16_default";

/// The name [`Loader::load`] gives the built-in [`BASE16_DEFAULT`] theme.
const BASE16: &str = "base16";

/// The themes [`Loader::load`] finds with no theme directory.
const BUILT_IN: [&str; 2] = [BASE16, NOCTIS_BORDO];

pub static NOCTIS_BORDO_THEME_DATA: LazyLock<Value> = LazyLock::new(|| {
    let bytes = include_bytes!("../../../runtime/themes/noctis_bordo.toml");
    toml::from_str(str::from_utf8(bytes).unwrap()).expect("Failed to parse noctis_bordo theme")
});

pub static BASE16_DEFAULT_THEME: LazyLock<Theme> = LazyLock::new(|| Theme {
    name: BASE16_DEFAULT.into(),
    ..Theme::from(BASE16_DEFAULT_THEME_DATA.clone())
});

pub type ThemeResult<T> = std::result::Result<T, ThemeError>;

#[derive(Debug, Snafu)]
pub enum ThemeError {
    #[snafu(display("Failed to read theme file {}", path.display()))]
    Io { source: std::io::Error, path: PathBuf },
    #[snafu(display("Failed to parse theme file {}", path.display()))]
    Toml {
        #[snafu(source(from(toml::de::Error, Box::new)))]
        source: Box<toml::de::Error>,
        path: PathBuf,
    },
    #[snafu(display("Theme file not found for '{name}'"))]
    ThemeNotFound { name: String },
    #[snafu(display("Inheritance cycle detected while loading '{name}'"))]
    InheritanceCycle { name: String },
    #[snafu(display("{message}"))]
    InvalidTheme { message: String },
}

#[derive(Debug, Snafu)]
#[snafu(visibility(pub))]
pub enum ThemeManagerError {
    #[snafu(display("Failed to load theme '{name}' (search dirs: [{search_dirs}])"))]
    LoadTheme {
        name: String,
        search_dirs: String,
        #[snafu(source(from(ThemeError, Box::new)))]
        source: Box<ThemeError>,
    },
}

pub type ThemeManagerResult<T> = std::result::Result<T, ThemeManagerError>;

#[derive(Clone, Debug)]
pub struct Loader {
    /// Theme directories to search from highest to lowest priority
    theme_dirs: Vec<PathBuf>,
}
impl Loader {
    /// Creates a new loader that can load themes from multiple directories.
    pub fn new(dirs: &[PathBuf]) -> Self {
        Self { theme_dirs: dirs.to_vec() }
    }

    /// Loads a theme searching directories in priority order.
    pub fn load(&self, name: &str) -> ThemeResult<Theme> {
        let (theme, warnings) = self.load_with_warnings(name)?;

        for warning in warnings {
            tracing::warn!("Theme '{}': {}", name, warning);
        }

        Ok(theme)
    }

    /// Loads a theme searching directories in priority order, returning any warnings
    pub fn load_with_warnings(&self, name: &str) -> ThemeResult<(Theme, Vec<String>)> {
        if name == BASE16 {
            return Ok((self.base16_default(), Vec::new()));
        }

        let mut visited_paths = HashSet::new();
        let (theme, warnings) = self.load_theme(name, &mut visited_paths).map(Theme::from_toml)?;

        let theme = Theme { name: name.into(), ..theme };
        Ok((theme, warnings))
    }

    /// Recursively load a theme, merging with any inherited parent themes.
    ///
    /// The paths that have been visited in the inheritance hierarchy are tracked
    /// to detect and avoid cycling.
    ///
    /// It is possible for one file to inherit from another file with the same name
    /// so long as the second file is in a themes directory with lower priority.
    /// However, it is not recommended that users do this as it will make tracing
    /// errors more difficult.
    fn load_theme(&self, name: &str, visited_paths: &mut HashSet<PathBuf>) -> ThemeResult<Value> {
        // A theme file on disk overrides the embedded copy of the shipped default.
        let theme_toml = match self.path(name, visited_paths) {
            Ok(path) => self.load_toml(path)?,
            Err(ThemeError::ThemeNotFound { .. }) if name == NOCTIS_BORDO => {
                NOCTIS_BORDO_THEME_DATA.clone()
            }
            Err(err) => return Err(err),
        };

        let inherits = theme_toml.get("inherits");

        let theme_toml = if let Some(parent_theme_name) = inherits {
            let parent_theme_name =
                parent_theme_name.as_str().ok_or_else(|| ThemeError::InvalidTheme {
                    message: format!("Expected 'inherits' to be a string: {}", parent_theme_name),
                })?;

            let parent_theme_toml = match parent_theme_name {
                // load default themes's toml from const.
                BASE16_DEFAULT => BASE16_DEFAULT_THEME_DATA.clone(),
                _ => self.load_theme(parent_theme_name, visited_paths)?,
            };

            self.merge_themes(parent_theme_toml, theme_toml)
        } else {
            theme_toml
        };

        Ok(theme_toml)
    }

    /// The name of every theme [`Self::load`] can find, sorted.
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> =
            self.theme_dirs.iter().flat_map(|dir| Self::read_names(dir)).collect();
        names.extend(BUILT_IN.map(String::from));
        names.sort();
        names.dedup();
        names
    }

    pub fn read_names(path: &Path) -> Vec<String> {
        std::fs::read_dir(path)
            .map(|entries| {
                entries
                    .filter_map(|entry| {
                        let entry = entry.ok()?;
                        let path = entry.path();
                        (path.extension()? == "toml")
                            .then(|| path.file_stem().unwrap().to_string_lossy().into_owned())
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    // merge one theme into the parent theme
    fn merge_themes(&self, parent_theme_toml: Value, theme_toml: Value) -> Value {
        let parent_palette = parent_theme_toml.get("palette");
        let palette = theme_toml.get("palette");

        // handle the table separately since it needs a `merge_depth` of 2
        // this would conflict with the rest of the theme merge strategy
        let palette_values = match (parent_palette, palette) {
            (Some(parent_palette), Some(palette)) => {
                merge_toml_values(parent_palette.clone(), palette.clone(), 2)
            }
            (Some(parent_palette), None) => parent_palette.clone(),
            (None, Some(palette)) => palette.clone(),
            (None, None) => Map::new().into(),
        };

        // add the palette correctly as nested table
        let mut palette = Map::new();
        palette.insert(String::from("palette"), palette_values);

        // merge the theme into the parent theme
        let theme = merge_toml_values(parent_theme_toml, theme_toml, 1);
        // merge the before specially handled palette into the theme
        merge_toml_values(theme, palette.into(), 1)
    }

    // Loads the theme data as `toml::Value`
    fn load_toml(&self, path: PathBuf) -> ThemeResult<Value> {
        let data = std::fs::read_to_string(&path).context(IoSnafu { path: path.clone() })?;
        let value = toml::from_str(&data).context(TomlSnafu { path })?;

        Ok(value)
    }

    /// Returns the path to the theme with the given name
    ///
    /// Ignores paths already visited and follows directory priority order.
    fn path(&self, name: &str, visited_paths: &mut HashSet<PathBuf>) -> ThemeResult<PathBuf> {
        let filename = format!("{}.toml", name);

        let mut cycle_found = false; // track if there was a path, but it was in a cycle
        self.theme_dirs
            .iter()
            .find_map(|dir| {
                let path = dir.join(&filename);
                if !path.exists() {
                    None
                } else if visited_paths.contains(&path) {
                    // Avoiding cycle, continuing to look in lower priority directories
                    cycle_found = true;
                    None
                } else {
                    visited_paths.insert(path.clone());
                    Some(path)
                }
            })
            .ok_or_else(|| {
                if cycle_found {
                    ThemeError::InheritanceCycle { name: name.to_string() }
                } else {
                    ThemeError::ThemeNotFound { name: name.to_string() }
                }
            })
    }

    /// Returns the alternative 16-color default theme
    pub fn base16_default(&self) -> Theme {
        BASE16_DEFAULT_THEME.clone()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Theme {
    name: String,

    // UI styles are stored in a HashMap
    styles: HashMap<String, Style>,

    // tree-sitter highlight styles are stored in a Vec to optimize lookups
    scopes: Vec<String>,
    highlights: Vec<Style>,
    resolved: ResolvedScopes,
}

/// Each [`ScopeId`]'s index into a theme's highlights, found on first draw.
#[derive(Debug, Default)]
struct ResolvedScopes(RwLock<Vec<Option<Option<u32>>>>);

impl Clone for ResolvedScopes {
    fn clone(&self) -> Self {
        Self(RwLock::new(self.0.read().clone()))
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

/// The name of every theme [`ThemeManager::new`] can load, sorted.
pub fn names() -> Vec<String> {
    Loader::new(&default_theme_dirs()).names()
}

pub struct ThemeManager {
    theme: Arc<Theme>,
}

impl ThemeManager {
    pub fn new(config: &ThemeConfig) -> ThemeManagerResult<Self> {
        let loader = Loader::new(&default_theme_dirs());
        let name = config.name.clone();
        let (theme, warnings) = loader.load_with_warnings(&name).context(LoadThemeSnafu {
            name: name.clone(),
            search_dirs: default_theme_dirs()
                .iter()
                .map(|dir| dir.display().to_string())
                .collect::<Vec<_>>()
                .join(", "),
        })?;

        for warning in warnings {
            tracing::warn!("Theme '{}': {}", name, warning);
        }

        Ok(Self { theme: Arc::new(theme) })
    }

    /// The base16 theme built into keydo.
    pub fn base16() -> Self {
        Self { theme: Arc::new(BASE16_DEFAULT_THEME.clone()) }
    }

    pub fn theme(&self) -> &Arc<Theme> {
        &self.theme
    }
}

impl From<Value> for Theme {
    fn from(value: Value) -> Self {
        let (theme, warnings) = Theme::from_toml(value);
        for warning in warnings {
            tracing::warn!("{}", warning);
        }
        theme
    }
}

impl<'de> Deserialize<'de> for Theme {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let values = Map::<String, Value>::deserialize(deserializer)?;
        let (theme, warnings) = Theme::from_keys(values);
        for warning in warnings {
            tracing::warn!("{}", warning);
        }
        Ok(theme)
    }
}

fn build_theme_values(
    mut values: Map<String, Value>,
) -> (HashMap<String, Style>, Vec<String>, Vec<Style>, Vec<String>) {
    let mut styles = HashMap::new();
    let mut scopes = Vec::new();
    let mut highlights = Vec::new();

    let mut warnings = Vec::new();

    // TODO: alert user of parsing failures in editor
    let palette = values
        .remove("palette")
        .map(|value| {
            ThemePalette::try_from(value).unwrap_or_else(|err| {
                warnings.push(err);
                ThemePalette::default()
            })
        })
        .unwrap_or_default();
    // remove inherits from value to prevent errors
    let _ = values.remove("inherits");
    styles.reserve(values.len());
    scopes.reserve(values.len());
    highlights.reserve(values.len());
    for (name, style_value) in values {
        let mut style = Style::default();
        if let Err(err) = palette.parse_style(&mut style, style_value) {
            warnings.push(format!("Failed to parse style for key {name:?}. {err}"));
        }

        // these are used both as UI and as highlights
        styles.insert(name.clone(), style);
        scopes.push(name);
        highlights.push(style);
    }

    (styles, scopes, highlights, warnings)
}

impl Theme {
    /// To allow `Highlight` to represent arbitrary RGB colors without turning it into an enum,
    /// we interpret the last 256^3 numbers as RGB.
    const RGB_START: u32 = (u32::MAX << (8 + 8 + 8)) - 1 - (u32::MAX - Highlight::MAX);

    /// Interpret a Highlight with the RGB foreground
    fn decode_rgb_highlight(highlight: Highlight) -> Option<(u8, u8, u8)> {
        (highlight.get() > Self::RGB_START).then(|| {
            let [b, g, r, ..] = (highlight.get() + 1).to_le_bytes();
            (r, g, b)
        })
    }

    /// Create a Highlight that represents an RGB color
    pub fn rgb_highlight(r: u8, g: u8, b: u8) -> Highlight {
        // -1 because highlight is "non-max": u32::MAX is reserved for the null pointer
        // optimization.
        Highlight::new(u32::from_le_bytes([b, g, r, u8::MAX]) - 1)
    }

    /// The style of `highlight`, or none for a scope this theme does not style.
    #[inline]
    pub fn highlight(&self, highlight: Highlight) -> Style {
        if let Some((red, green, blue)) = Self::decode_rgb_highlight(highlight) {
            Style::new().fg(Color::Rgb(red, green, blue))
        } else {
            ScopeId::of(highlight).and_then(|scope| self.scope_style(scope)).unwrap_or_default()
        }
    }

    /// The style of `scope`, or of the nearest scope it is beneath that this theme styles.
    pub fn scope_style(&self, scope: ScopeId) -> Option<Style> {
        let at = scope.index();
        let known = self.resolved.0.read().get(at).copied().flatten();
        let index = known.unwrap_or_else(|| {
            let index = self.find_scope_index(scope.name()).map(|index| index as u32);
            let mut resolved = self.resolved.0.write();
            if resolved.len() <= at {
                resolved.resize(at + 1, None);
            }
            resolved[at] = Some(index);
            index
        })?;
        self.highlights.get(index as usize).copied()
    }

    #[inline]
    pub fn scope(&self, index: usize) -> &str {
        &self.scopes[index]
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn set_name(&mut self, name: String) {
        self.name = name;
    }

    pub fn get(&self, scope: &str) -> Style {
        self.try_get(scope).unwrap_or_default()
    }

    pub fn set(&mut self, scope: String, style: Style) {
        self.resolved = ResolvedScopes::default();
        if self.styles.insert(scope.to_string(), style).is_some() {
            for (name, highlights) in self.scopes.iter().zip(self.highlights.iter_mut()) {
                if *name == scope {
                    *highlights = style;
                }
            }
        } else {
            self.scopes.push(scope);
            self.highlights.push(style);
        }
    }

    /// Get the style of a scope, falling back to dot separated broader
    /// scopes. For example if `ui.text.focus` is not defined in the theme,
    /// `ui.text` is tried and then `ui` is tried.
    pub fn try_get(&self, scope: &str) -> Option<Style> {
        std::iter::successors(Some(scope), |s| Some(s.rsplit_once('.')?.0))
            .find_map(|s| self.styles.get(s).copied())
    }

    /// Get the style of a scope, without falling back to dot separated broader
    /// scopes. For example if `ui.text.focus` is not defined in the theme, it
    /// will return `None`, even if `ui.text` is.
    pub fn try_get_exact(&self, scope: &str) -> Option<Style> {
        self.styles.get(scope).copied()
    }

    #[inline]
    pub fn scopes(&self) -> &[String] {
        &self.scopes
    }

    pub fn find_scope_index_exact(&self, scope: &str) -> Option<usize> {
        self.scopes().iter().position(|s| s == scope)
    }

    pub fn find_scope_index(&self, mut scope: &str) -> Option<usize> {
        loop {
            if let Some(highlight) = self.find_scope_index_exact(scope) {
                return Some(highlight);
            }
            if let Some(new_end) = scope.rfind('.') {
                scope = &scope[..new_end];
            } else {
                return None;
            }
        }
    }

    pub fn is_16_color(&self) -> bool {
        self.styles.iter().all(|(_, style)| {
            [style.fg, style.bg].into_iter().all(|color| !matches!(color, Some(Color::Rgb(..))))
        })
    }

    pub fn from_toml(value: Value) -> (Self, Vec<String>) {
        if let Value::Table(table) = value {
            Theme::from_keys(table)
        } else {
            warn!("Expected theme TOML value to be a table, found {:?}", value);
            Default::default()
        }
    }

    fn from_keys(toml_keys: Map<String, Value>) -> (Self, Vec<String>) {
        let (styles, scopes, highlights, load_errors) = build_theme_values(toml_keys);

        let theme = Self { styles, scopes, highlights, ..Default::default() };
        (theme, load_errors)
    }
}

pub struct ThemePalette {
    palette: HashMap<String, Color>,
}

impl Default for ThemePalette {
    fn default() -> Self {
        // "default" maps to terminal default (ratatui::style::Color::Reset).
        let palette = [
            ("default", Color::Reset),
            ("black", Color::Black),
            ("red", Color::Red),
            ("green", Color::Green),
            ("yellow", Color::Yellow),
            ("blue", Color::Blue),
            ("magenta", Color::Magenta),
            ("cyan", Color::Cyan),
            ("gray", Color::Gray),
            ("dark-gray", Color::DarkGray),
            ("light-red", Color::LightRed),
            ("light-green", Color::LightGreen),
            ("light-yellow", Color::LightYellow),
            ("light-blue", Color::LightBlue),
            ("light-magenta", Color::LightMagenta),
            ("light-cyan", Color::LightCyan),
            ("white", Color::White),
        ]
        .into_iter()
        .map(|(name, color)| (name.to_string(), color))
        .collect();

        Self { palette }
    }
}

impl ThemePalette {
    pub fn new(palette: HashMap<String, Color>) -> Self {
        let ThemePalette { palette: mut default } = ThemePalette::default();

        default.extend(palette);
        Self { palette: default }
    }

    pub fn string_to_rgb(s: &str) -> Result<Color, String> {
        if s.starts_with('#') { Self::hex_string_to_rgb(s) } else { Self::ansi_string_to_rgb(s) }
    }

    fn ansi_string_to_rgb(s: &str) -> Result<Color, String> {
        if let Ok(index) = s.parse::<u8>() {
            return Ok(Color::Indexed(index));
        }
        Err(format!("Malformed ANSI: {}", s))
    }

    fn hex_string_to_rgb(s: &str) -> Result<Color, String> {
        if s.len() >= 7
            && let (Ok(red), Ok(green), Ok(blue)) = (
                u8::from_str_radix(&s[1..3], 16),
                u8::from_str_radix(&s[3..5], 16),
                u8::from_str_radix(&s[5..7], 16),
            )
        {
            return Ok(Color::Rgb(red, green, blue));
        }

        Err(format!("Malformed hexcode: {}", s))
    }

    fn parse_value_as_str(value: &Value) -> Result<&str, String> {
        value.as_str().ok_or(format!("Unrecognized value: {}", value))
    }

    pub fn parse_color(&self, value: Value) -> Result<Color, String> {
        let value = Self::parse_value_as_str(&value)?;

        self.palette.get(value).copied().ok_or("").or_else(|_| Self::string_to_rgb(value))
    }

    pub fn parse_modifier(value: &Value) -> Result<Modifier, String> {
        let value = value.as_str().ok_or(format!("Invalid modifier: {}", value))?;
        modifier_from_name(value).ok_or(format!("Invalid modifier: {}", value))
    }

    pub fn parse_style(&self, style: &mut Style, value: Value) -> Result<(), String> {
        if let Value::Table(entries) = value {
            for (name, value) in entries {
                match name.as_str() {
                    "fg" => *style = style.fg(self.parse_color(value)?),
                    "bg" => *style = style.bg(self.parse_color(value)?),
                    "underline" => {
                        if let Value::Table(mut table) = value {
                            warn!(
                                "Underline styles are not supported; using underline color only."
                            );
                            if let Some(value) = table.remove("color") {
                                *style = style.underline_color(self.parse_color(value)?);
                            } else {
                                warn!("Underline table is missing a color; ignoring underline.");
                            }
                            if let Some(ignored) = table.remove("style") {
                                warn!(
                                    "Ignoring underline style '{}'; only color is supported.",
                                    ignored
                                );
                            }
                            if let Some(attr) = table.keys().next() {
                                warn!("Ignoring unsupported underline attribute: {attr}");
                            }
                        } else {
                            *style = style.underline_color(self.parse_color(value)?);
                        }
                    }
                    "modifiers" => {
                        let modifiers = value.as_array().ok_or("Modifiers should be an array")?;

                        for modifier in modifiers {
                            if modifier.as_str() == Some("underlined") {
                                *style = style.add_modifier(Modifier::UNDERLINED);
                            } else {
                                *style = style.add_modifier(Self::parse_modifier(modifier)?);
                            }
                        }
                    }
                    _ => return Err(format!("Invalid style attribute: {}", name)),
                }
            }
        } else {
            *style = style.fg(self.parse_color(value)?);
        }
        Ok(())
    }
}

fn modifier_from_name(value: &str) -> Option<Modifier> {
    let normalized = value.trim().to_ascii_lowercase().replace('-', "_");
    match normalized.as_str() {
        "bold" => Some(Modifier::BOLD),
        "dim" => Some(Modifier::DIM),
        "italic" => Some(Modifier::ITALIC),
        "underlined" => Some(Modifier::UNDERLINED),
        "slow_blink" => Some(Modifier::SLOW_BLINK),
        "rapid_blink" => Some(Modifier::RAPID_BLINK),
        "reversed" => Some(Modifier::REVERSED),
        "hidden" => Some(Modifier::HIDDEN),
        "crossed_out" => Some(Modifier::CROSSED_OUT),
        _ => None,
    }
}

impl TryFrom<Value> for ThemePalette {
    type Error = String;

    fn try_from(value: Value) -> Result<Self, Self::Error> {
        let map = match value {
            Value::Table(entries) => entries,
            _ => return Ok(Self::default()),
        };

        let mut palette = HashMap::with_capacity(map.len());
        for (name, value) in map {
            let value = Self::parse_value_as_str(&value)?;
            let color = Self::string_to_rgb(value)?;
            palette.insert(name, color);
        }

        Ok(Self::new(palette))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_themed_style_is_the_theme_s_style_for_its_scope() {
        let mut theme = Theme::default();
        theme.set("diff.minus".into(), Style::new().fg(Color::Red));

        let themed = ThemedStyle::new("diff.minus").resolve(&theme);
        let silent = ThemedStyle::new("diff.plus").resolve(&theme);

        assert_eq!(themed, Style::new().fg(Color::Red));
        assert_eq!(silent, Style::default(), "a theme that says nothing draws plain text");
    }

    #[test]
    fn a_themed_style_falls_back_to_the_scope_around_it() {
        let mut theme = Theme::default();
        theme.set("ui.virtual".into(), Style::new().fg(Color::Gray));

        let hint = ThemedStyle::new("ui.virtual.inlay-hint").resolve(&theme);

        assert_eq!(hint, Style::new().fg(Color::Gray));
    }

    #[test]
    fn test_parse_style_string() {
        let fg = Value::String("#ffffff".to_string());

        let mut style = Style::default();
        let palette = ThemePalette::default();
        palette.parse_style(&mut style, fg).unwrap();

        assert_eq!(style, Style::default().fg(Color::Rgb(255, 255, 255)));
    }

    #[test]
    fn test_palette() {
        let fg = Value::String("my_color".to_string());

        let mut style = Style::default();
        let palette =
            ThemePalette::new(HashMap::from([("my_color".to_string(), Color::Rgb(255, 255, 255))]));
        palette.parse_style(&mut style, fg).unwrap();

        assert_eq!(style, Style::default().fg(Color::Rgb(255, 255, 255)));
    }

    #[test]
    fn test_parse_style_table() {
        let table = toml::toml! {
            "keyword" = {
                fg = "#ffffff",
                bg = "#000000",
                modifiers = ["bold"],
            }
        };

        let mut style = Style::default();
        let palette = ThemePalette::default();
        for (_name, value) in table {
            palette.parse_style(&mut style, value).unwrap();
        }

        assert_eq!(
            style,
            Style::default()
                .fg(Color::Rgb(255, 255, 255))
                .bg(Color::Rgb(0, 0, 0))
                .add_modifier(Modifier::BOLD)
        );
    }

    // tests for parsing an RGB `Highlight`

    #[test]
    fn convert_to_and_from() {
        let (r, g, b) = (0xFF, 0xFE, 0xFA);
        let highlight = Theme::rgb_highlight(r, g, b);
        assert_eq!(Theme::decode_rgb_highlight(highlight), Some((r, g, b)));
    }

    /// make sure we can store all the colors at the end
    #[test]
    fn full_numeric_range() {
        assert_eq!(Highlight::MAX - Theme::RGB_START, 256_u32.pow(3));
    }

    #[test]
    fn retrieve_color() {
        // color in the middle
        let (r, g, b) = (0x14, 0xAA, 0xF7);
        assert_eq!(
            Theme::default().highlight(Theme::rgb_highlight(r, g, b)),
            Style::new().fg(Color::Rgb(r, g, b))
        );
        // pure black
        let (r, g, b) = (0x00, 0x00, 0x00);
        assert_eq!(
            Theme::default().highlight(Theme::rgb_highlight(r, g, b)),
            Style::new().fg(Color::Rgb(r, g, b))
        );
        // pure white
        let (r, g, b) = (0xff, 0xff, 0xff);
        assert_eq!(
            Theme::default().highlight(Theme::rgb_highlight(r, g, b)),
            Style::new().fg(Color::Rgb(r, g, b))
        );
    }

    #[test]
    fn a_highlight_past_the_theme_scopes_has_no_style() {
        let highlight = Highlight::new(Theme::rgb_highlight(0, 0, 0).get() - 1);
        assert_eq!(Theme::default().highlight(highlight), Style::default());
    }

    #[test]
    fn a_scope_is_styled_as_the_theme_scope_matching_most_of_it() {
        let toml = r##"
            "keyword" = "#000001"
            "keyword.control" = "#000002"
            "keyword.control.import.alias" = "#000003"
        "##;
        let theme = Theme::from_toml(toml::from_str(toml).expect("valid toml")).0;
        let fg = |name| theme.scope_style(ScopeId::intern(name)).and_then(|style| style.fg);

        assert_eq!(fg("keyword.control.import"), Some(Color::Rgb(0, 0, 2)));
        assert_eq!(fg("keyword.operator"), Some(Color::Rgb(0, 0, 1)));
        assert_eq!(fg("comment"), None);
    }

    #[test]
    fn a_style_set_after_a_scope_resolved_is_drawn() {
        let mut theme = Theme::default();
        let scope = ScopeId::intern("theme.test.set");
        assert_eq!(theme.scope_style(scope), None);

        theme.set("theme.test".into(), Style::new().fg(Color::Red));

        assert_eq!(theme.highlight(scope.highlight()).fg, Some(Color::Red));
    }

    #[test]
    fn noctis_bordo_loads_without_theme_dirs() {
        let (theme, warnings) = Loader::new(&[]).load_with_warnings(NOCTIS_BORDO).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(theme.name(), NOCTIS_BORDO);
        assert_eq!(theme.get("ui.text").fg, Some(Color::Rgb(0xcb, 0xbe, 0xc2)));
    }

    #[test]
    fn the_built_in_themes_are_named_without_theme_dirs() {
        assert_eq!(Loader::new(&[]).names(), ["base16", NOCTIS_BORDO]);
    }

    #[test]
    fn a_theme_on_disk_and_built_in_is_named_once() {
        let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../runtime/themes"));
        assert_eq!(
            Loader::new(&[dir]).names(),
            ["base16", NOCTIS_BORDO, "noctis_lux", "tokyonight"]
        );
    }

    #[test]
    fn shipped_noctis_themes_parse_cleanly() {
        let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../runtime/themes"));
        let loader = Loader::new(&[dir]);
        for name in [NOCTIS_BORDO, "noctis_lux"] {
            let (_, warnings) = loader.load_with_warnings(name).unwrap();
            assert!(warnings.is_empty(), "{name}: {warnings:?}");
        }
    }

    /// Inlay hints are drawn among the text, so a theme that leaves them unstyled draws them as
    /// if they were in the file.
    #[test]
    fn every_shipped_theme_sets_inlay_hints_apart() {
        let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../runtime/themes"));
        let loader = Loader::new(&[dir]);
        for name in [NOCTIS_BORDO, "noctis_lux", "base16", "tokyonight"] {
            let (theme, _) = loader.load_with_warnings(name).unwrap();
            assert_ne!(theme.get("ui.virtual.inlay-hint"), Style::default(), "{name}");
        }
    }
}
