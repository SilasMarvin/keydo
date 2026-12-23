//! The styles Keydo draws its own interface in.

use ratatui::style::Color;
use ratatui::style::Style;

use crate::theme::StyleKey;

const fn fg(color: Color) -> Style {
    Style::new().fg(color)
}

fn underline(style: Style) -> Style {
    Style { underline_color: style.fg, ..Style::new() }.underlined()
}

// Titles are drawn over a border, whose color would show through a heading without one.
fn heading(style: Style) -> Style {
    fg(style.fg.unwrap_or(Color::Reset)).bold()
}

// Underlined too, since code can be the same color.
fn jump_label(style: Style) -> Style {
    Style { fg: style.fg, ..Style::new() }.bold().underlined()
}

fn background_as_text(style: Style) -> Style {
    Style { fg: style.bg, ..Style::new() }
}

/// The background of the window. Only its background is drawn.
pub const BACKGROUND: StyleKey = StyleKey::new("ui.background", Style::new());
/// What floats over the text: popups, notifications and progress. Its style goes over
/// [`BACKGROUND`] and [`TEXT`], so left out it looks like them.
pub const POPUP: StyleKey = StyleKey::new("ui.popup", Style::new());
/// A popup that is a list to choose from beside the text, such as completion. A theme that sets
/// this sets all of it: nothing is taken from [`POPUP`].
pub const MENU: StyleKey = StyleKey::like("ui.menu", &POPUP);
/// Text nothing else styles.
pub const TEXT: StyleKey = StyleKey::new("ui.text", Style::new());
/// Text that matters less than what is around it: details, hints and placeholders.
pub const TEXT_MUTED: StyleKey = StyleKey::new("ui.text.muted", fg(Color::DarkGray));
/// Titles and section names in popups and pickers.
pub const HEADING: StyleKey = StyleKey::derived("ui.heading", &TEXT, heading);
/// The frames of popups and pickers, and the rules inside them.
pub const BORDER: StyleKey = StyleKey::like("ui.border", &TEXT_MUTED);
/// The thumb of a scrollbar. Only its foreground is drawn.
pub const SCROLLBAR: StyleKey = StyleKey::like("ui.scrollbar", &BORDER);
/// The chosen row of a list.
pub const MENU_SELECTED: StyleKey = StyleKey::new("ui.menu.selected", Style::new().reversed());
/// The letters of a row that match what was typed.
pub const MENU_MATCH: StyleKey = StyleKey::new("ui.menu.match", Style::new().bold());
/// The parameter being filled in, in signature help.
pub const SIGNATURE_ACTIVE: StyleKey =
    StyleKey::new("ui.signature.active", Style::new().bold().underlined());

/// The strip beside the text that line numbers and signs are drawn over.
pub const GUTTER: StyleKey = StyleKey::new("ui.gutter", Style::new());
/// The gutter beside the cursor's line, drawn over [`GUTTER`].
pub const GUTTER_SELECTED: StyleKey = StyleKey::new("ui.gutter.selected", Style::new());
/// Line numbers.
pub const LINENR: StyleKey = StyleKey::like("ui.linenr", &TEXT_MUTED);
/// The number of the cursor's line.
pub const LINENR_SELECTED: StyleKey = StyleKey::like("ui.linenr.selected", &LINENR);
/// The line the primary cursor is on. Only its background is drawn, beneath everything else.
pub const CURSORLINE: StyleKey = StyleKey::new("ui.cursorline", Style::new());
/// The bracket matching the one the primary cursor is on.
pub const CURSOR_MATCH: StyleKey =
    StyleKey::new("ui.cursor.match", Style::new().bold().underlined());
// Not reversed, which would hide a cursor drawn by reversing its cell.
/// Selected text.
pub const SELECTION: StyleKey = StyleKey::new("ui.selection", Style::new().bg(Color::DarkGray));
/// Text in the primary selection.
pub const SELECTION_PRIMARY: StyleKey = StyleKey::like("ui.selection.primary", &SELECTION);
/// The cursor of each selection but the primary, whose cursor is the terminal's.
pub const CURSOR_SECONDARY: StyleKey =
    StyleKey::new("ui.cursor.secondary", Style::new().reversed());
/// Whitespace drawn as a character.
pub const VIRTUAL_WHITESPACE: StyleKey = StyleKey::like("ui.virtual.whitespace", &TEXT_MUTED);
/// The lines marking indentation.
pub const VIRTUAL_INDENT_GUIDE: StyleKey =
    StyleKey::like("ui.virtual.indent-guide", &VIRTUAL_WHITESPACE);
/// Types and parameter names a language server adds to the text.
pub const VIRTUAL_INLAY_HINT: StyleKey = StyleKey::like("ui.virtual.inlay-hint", &TEXT_MUTED);
/// The labels to jump by.
pub const VIRTUAL_JUMP_LABEL: StyleKey =
    StyleKey::derived("ui.virtual.jump-label", &WARNING, jump_label);

/// The status line.
pub const STATUSLINE: StyleKey = StyleKey::new("ui.statusline", Style::new());
/// The status line of a window whose terminal does not have focus.
pub const STATUSLINE_INACTIVE: StyleKey = StyleKey::like("ui.statusline.inactive", &STATUSLINE);
/// The status line's mode block, in a mode without a style of its own. See
/// [`Theme::set_mode`](super::Theme::set_mode).
pub const STATUSLINE_MODE: StyleKey =
    StyleKey::new("ui.statusline.mode", Style::new().bold().reversed());

/// The splash screen's logo.
pub const SPLASH_HEADER: StyleKey = StyleKey::like("ui.splash.header", &TEXT);
/// The logo's dark side.
pub const SPLASH_SHADOW: StyleKey =
    StyleKey::derived("ui.splash.shadow", &SELECTION_PRIMARY, background_as_text);
/// The light that crosses the logo.
pub const SPLASH_HIGHLIGHT: StyleKey = StyleKey::like("ui.splash.highlight", &TEXT);
/// The ragged shape behind the logo. Only its background is used, and a theme without one draws no
/// shape.
pub const SPLASH_BACKDROP: StyleKey = StyleKey::new("ui.splash.backdrop", Style::new());
/// The splash screen's greeting.
pub const SPLASH_POSITIVE: StyleKey = StyleKey::like("ui.splash.positive", &TEXT);

/// The color of errors: messages, signs, counts and notifications.
pub const ERROR: StyleKey = StyleKey::new("error", fg(Color::Red));
/// The color of warnings.
pub const WARNING: StyleKey = StyleKey::new("warning", fg(Color::Yellow));
/// The color of information.
pub const INFO: StyleKey = StyleKey::new("info", fg(Color::Blue));
/// The color of hints.
pub const HINT: StyleKey = StyleKey::new("hint", fg(Color::Cyan));
/// How the text an error is about is marked, usually an underline.
pub const DIAGNOSTIC_ERROR: StyleKey = StyleKey::derived("diagnostic.error", &ERROR, underline);
/// How the text a warning is about is marked.
pub const DIAGNOSTIC_WARNING: StyleKey =
    StyleKey::derived("diagnostic.warning", &WARNING, underline);
/// How the text information is about is marked.
pub const DIAGNOSTIC_INFO: StyleKey = StyleKey::derived("diagnostic.info", &INFO, underline);
/// How the text a hint is about is marked.
pub const DIAGNOSTIC_HINT: StyleKey = StyleKey::derived("diagnostic.hint", &HINT, underline);
/// Code a language server says does nothing, such as an unused import.
pub const DIAGNOSTIC_UNNECESSARY: StyleKey =
    StyleKey::new("diagnostic.unnecessary", Style::new().dim());
/// Code a language server says is deprecated.
pub const DIAGNOSTIC_DEPRECATED: StyleKey =
    StyleKey::new("diagnostic.deprecated", Style::new().crossed_out());

/// The sign for added lines.
pub const DIFF_PLUS: StyleKey = StyleKey::new("diff.plus", fg(Color::Green));
/// The sign for removed lines.
pub const DIFF_MINUS: StyleKey = StyleKey::new("diff.minus", fg(Color::Red));
/// The sign for changed lines.
pub const DIFF_DELTA: StyleKey = StyleKey::new("diff.delta", fg(Color::Yellow));
/// An added line in a diff. Only its background is drawn, beneath the syntax.
pub const DIFF_PLUS_LINE: StyleKey = StyleKey::new("diff.plus.line", Style::new());
/// A removed line in a diff. Its text has no syntax highlighting, so its foreground is drawn.
pub const DIFF_MINUS_LINE: StyleKey = StyleKey::like("diff.minus.line", &DIFF_MINUS);
/// A changed line in a diff. Only its background is drawn, beneath the syntax.
pub const DIFF_DELTA_LINE: StyleKey = StyleKey::new("diff.delta.line", Style::new());

/// The keys highlight queries capture by name, as those for diffs and logs do.
pub(super) const CAPTURED: &[StyleKey] = &[
    TEXT,
    ERROR,
    WARNING,
    INFO,
    HINT,
    DIAGNOSTIC_ERROR,
    DIAGNOSTIC_WARNING,
    DIAGNOSTIC_INFO,
    DIAGNOSTIC_HINT,
    DIFF_PLUS,
    DIFF_MINUS,
    DIFF_DELTA,
];
