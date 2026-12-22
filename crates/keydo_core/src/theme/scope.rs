//! The scopes Keydo draws its own interface in.
//!
//! A theme styles these beside the syntax scopes that highlight queries name. One it leaves out
//! falls back to the scope around it, `ui.selection.primary` to `ui.selection`, unless noted.

/// Defines each constant, and lists them all for the test over the bundled themes.
macro_rules! scopes {
    ($($(#[$doc:meta])+ $name:ident = $scope:literal;)+) => {
        $($(#[$doc])+ pub const $name: &str = $scope;)+

        #[cfg(test)]
        pub(super) const ALL: &[&str] = &[$($scope),+];
    };
}

scopes! {
    /// The background of the window and what floats over it. Only its background is drawn.
    UI_BACKGROUND = "ui.background";
    /// Text nothing else styles.
    UI_TEXT = "ui.text";
    /// Text that matters less than what is around it: details, hints and placeholders.
    UI_TEXT_MUTED = "ui.text.muted";
    /// Titles and section names in popups and pickers. Bold when a theme leaves it out.
    UI_HEADING = "ui.heading";
    /// The frames of popups and pickers, and the rules inside them.
    UI_BORDER = "ui.border";
    /// The thumb of a scrollbar. Only its foreground is drawn.
    UI_SCROLLBAR = "ui.scrollbar";
    /// The chosen row of a list. Reversed when a theme leaves it out.
    UI_MENU_SELECTED = "ui.menu.selected";
    /// The letters of a row that match what was typed. Bold when a theme leaves it out.
    UI_MENU_MATCH = "ui.menu.match";
    /// The parameter being filled in, in signature help. Bold and underlined when a theme leaves
    /// it out.
    UI_SIGNATURE_ACTIVE = "ui.signature.active";

    /// Line numbers.
    UI_LINENR = "ui.linenr";
    /// The number of the cursor's line.
    UI_LINENR_SELECTED = "ui.linenr.selected";
    /// Selected text.
    UI_SELECTION = "ui.selection";
    /// Text in the primary selection.
    UI_SELECTION_PRIMARY = "ui.selection.primary";
    /// The cursor of each selection but the primary, whose cursor is the terminal's.
    UI_CURSOR_SECONDARY = "ui.cursor.secondary";
    /// Whitespace drawn as a character.
    UI_VIRTUAL_WHITESPACE = "ui.virtual.whitespace";
    /// The lines marking indentation. Drawn as whitespace is when a theme leaves it out.
    UI_VIRTUAL_INDENT_GUIDE = "ui.virtual.indent-guide";
    /// Types and parameter names a language server adds to the text.
    UI_VIRTUAL_INLAY_HINT = "ui.virtual.inlay-hint";
    /// The labels to jump by. Bold and reversed when a theme leaves it out.
    UI_VIRTUAL_JUMP_LABEL = "ui.virtual.jump-label";

    /// The status line.
    UI_STATUSLINE = "ui.statusline";
    /// The status line's mode block. A mode can have its own beneath it, as
    /// `ui.statusline.mode.insert`.
    UI_STATUSLINE_MODE = "ui.statusline.mode";

    /// The splash screen's logo.
    UI_SPLASH_HEADER = "ui.splash.header";
    /// The logo's dark side.
    UI_SPLASH_SHADOW = "ui.splash.shadow";
    /// The light that crosses the logo.
    UI_SPLASH_HIGHLIGHT = "ui.splash.highlight";
    /// The splash screen's greeting.
    UI_SPLASH_POSITIVE = "ui.splash.positive";

    /// The color of errors: messages, signs, counts and notifications.
    ERROR = "error";
    /// The color of warnings.
    WARNING = "warning";
    /// The color of information.
    INFO = "info";
    /// The color of hints.
    HINT = "hint";
    /// How the text an error is about is marked, usually an underline.
    DIAGNOSTIC_ERROR = "diagnostic.error";
    /// How the text a warning is about is marked.
    DIAGNOSTIC_WARNING = "diagnostic.warning";
    /// How the text information is about is marked.
    DIAGNOSTIC_INFO = "diagnostic.info";
    /// How the text a hint is about is marked.
    DIAGNOSTIC_HINT = "diagnostic.hint";

    /// The sign for added lines.
    DIFF_PLUS = "diff.plus";
    /// The sign for removed lines.
    DIFF_MINUS = "diff.minus";
    /// The sign for changed lines.
    DIFF_DELTA = "diff.delta";
    /// An added line in a diff. Only its background is drawn, beneath the syntax.
    DIFF_PLUS_LINE = "diff.plus.line";
    /// A removed line in a diff. Its text has no syntax highlighting, so its foreground is drawn.
    DIFF_MINUS_LINE = "diff.minus.line";
    /// A changed line in a diff. Only its background is drawn, beneath the syntax.
    DIFF_DELTA_LINE = "diff.delta.line";
}
