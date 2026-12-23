use ratatui::style::Modifier;

use super::*;

const PLUGIN: StyleKey = StyleKey::like("my_plugin.mark", &ui::ERROR);

fn fg(color: Color) -> Style {
    Style::new().fg(color)
}

#[test]
fn a_key_a_theme_leaves_out_follows_the_one_it_falls_back_to() {
    let mut theme = Theme::default();
    assert_eq!(theme.get(PLUGIN), fg(Color::Red), "through the fallback's own fallback");

    theme.set(ui::ERROR, fg(Color::Magenta));
    assert_eq!(theme.get(PLUGIN), fg(Color::Magenta));
    assert_eq!(
        theme.get(ui::DIAGNOSTIC_ERROR),
        Style::new().underline_color(Color::Magenta).underlined()
    );

    theme.set(PLUGIN, Style::new());
    assert_eq!(theme.get(PLUGIN), Style::new(), "set to nothing is not left out");
}

#[test]
fn a_color_comes_from_the_fallback_when_a_style_sets_none() {
    let mut theme = Theme::default();
    theme.set(ui::ERROR, Style::new().bold());

    assert_eq!(theme.get(ui::ERROR), Style::new().bold());
    assert_eq!(theme.fg(ui::ERROR), Color::Red);
    assert_eq!(theme.fg(PLUGIN), Color::Red, "through a key set without one");
    assert_eq!(
        theme.get(ui::DIAGNOSTIC_ERROR),
        Style::new().underline_color(Color::Red).underlined()
    );
    assert_eq!(theme.fg(ui::TEXT), Color::Reset);
}

#[test]
fn a_heading_never_takes_the_color_of_the_border_it_is_drawn_over() {
    let mut themes = Theme::bundled();
    themes.push(Theme::new("empty"));
    for theme in themes {
        assert!(theme.get(ui::HEADING).fg.is_some(), "{}", theme.name());
    }
}

#[test]
fn jump_labels_a_theme_leaves_out_are_drawn_in_its_warning_color() {
    let mut theme = Theme::default();
    theme.set(ui::WARNING, fg(Color::Magenta).bg(Color::Black));

    assert_eq!(theme.get(ui::VIRTUAL_JUMP_LABEL), fg(Color::Magenta).bold().underlined());
}

#[test]
fn a_selection_a_theme_leaves_out_does_not_look_like_a_cursor() {
    let theme = Theme::default();
    for key in [ui::SELECTION, ui::SELECTION_PRIMARY] {
        assert_ne!(theme.get(key), theme.get(ui::CURSOR_SECONDARY));
        assert!(!theme.get(key).add_modifier.contains(Modifier::REVERSED), "{key:?}");
    }
}

#[test]
fn a_surface_covers_what_is_beneath_whatever_its_key_leaves_out() {
    let mut theme = Theme::default();
    theme.set(ui::TEXT, fg(Color::White));
    theme.set(ui::BACKGROUND, Style::new().bg(Color::Black));
    assert_eq!(theme.surface(ui::MENU), theme.base());

    theme.set(ui::POPUP, Style::new().bg(Color::Blue));
    assert_eq!(theme.surface(ui::MENU), fg(Color::White).bg(Color::Blue), "as other popups");
}

#[test]
fn line_numbers_leave_the_gutter_to_its_own_style() {
    for theme in Theme::bundled() {
        for key in [ui::LINENR, ui::LINENR_SELECTED] {
            assert_eq!(theme.get(key).bg, None, "{} {key:?}", theme.name());
        }
    }
}

/// How far apart two colors are in the channel they differ most in.
fn distance(a: Color, b: Color) -> u8 {
    let (Color::Rgb(ar, ag, ab), Color::Rgb(br, bg, bb)) = (a, b) else { return u8::MAX };
    ar.abs_diff(br).max(ag.abs_diff(bg)).max(ab.abs_diff(bb))
}

#[test]
fn what_is_marked_on_the_cursors_line_stands_out_from_it() {
    for theme in Theme::bundled() {
        let name = theme.name();
        let Some(line) = theme.get(ui::CURSORLINE).bg else { continue };
        for key in [ui::SELECTION, ui::SELECTION_PRIMARY, ui::CURSOR_MATCH] {
            let Some(mark) = theme.get(key).bg else { continue };
            assert!(distance(mark, line) >= 10, "{name} {key:?}: {mark} on {line}");
        }
    }
}

#[test]
fn a_mode_is_styled_by_its_title_in_any_case() {
    let mut theme = Theme::default();
    theme.set(ui::STATUSLINE_MODE, fg(Color::Blue));
    theme.set_mode("Insert", fg(Color::Green));

    assert_eq!(theme.mode("INSERT"), fg(Color::Green));
    assert_eq!(theme.mode("Debug"), fg(Color::Blue));
}

#[test]
fn a_highlight_naming_no_scope_has_no_style() {
    assert_eq!(Theme::default().highlight(Highlight::new(Highlight::MAX - 1)), Style::default());
}

#[test]
fn a_scope_is_styled_as_the_theme_scope_matching_most_of_it() {
    let theme = Theme::new("test").with_syntax([
        ("keyword", fg(Color::Red)),
        ("keyword.control", fg(Color::Green)),
        ("keyword.control.import.alias", fg(Color::Blue)),
    ]);
    let color = |name| theme.scope_style(ScopeId::intern(name)).and_then(|style| style.fg);

    assert_eq!(color("keyword.control.import"), Some(Color::Green));
    assert_eq!(color("keyword.operator"), Some(Color::Red));
    assert_eq!(color("comment"), None);
}

#[test]
fn a_style_set_after_a_scope_resolved_is_drawn() {
    let mut theme = Theme::default();
    let [code, sign] = ["theme.test.set", "diff.plus"].map(ScopeId::intern);
    assert_eq!([code, sign].map(|scope| theme.scope_style(scope)), [None, None]);

    theme.set_syntax("theme.test", Color::Red);
    theme.set(ui::DIFF_PLUS, fg(Color::Blue));

    assert_eq!(theme.highlight(code.highlight()).fg, Some(Color::Red));
    assert_eq!(theme.highlight(sign.highlight()).fg, Some(Color::Blue));
}

#[test]
fn a_capture_named_for_a_key_is_drawn_in_it_unless_the_scope_is_styled() {
    let mut theme = Theme::default();
    theme.set(ui::DIFF_DELTA, fg(Color::Blue));
    theme.set(StyleKey::new("string", Style::new()), fg(Color::Red));

    assert_eq!(theme.syntax("diff.delta.moved"), Some(fg(Color::Blue)));
    assert_eq!(theme.syntax("error"), None, "an unset key leaves the text as it was");
    assert_eq!(theme.syntax("string"), None, "a plugin's key does not style code");

    theme.set_syntax("diff.delta", Color::Green);
    assert_eq!(theme.syntax("diff.delta.moved"), Some(fg(Color::Green)));
    assert_eq!(theme.get(ui::DIFF_DELTA), fg(Color::Blue));
}

/// What a bundled theme must choose for itself, since a fallback only makes it readable.
const REQUIRED: &[StyleKey] = &[
    ui::BACKGROUND,
    ui::POPUP,
    ui::TEXT,
    ui::TEXT_MUTED,
    ui::HEADING,
    ui::BORDER,
    ui::SCROLLBAR,
    ui::MENU_SELECTED,
    ui::MENU_MATCH,
    ui::SIGNATURE_ACTIVE,
    ui::LINENR,
    ui::LINENR_SELECTED,
    ui::CURSORLINE,
    ui::CURSOR_MATCH,
    ui::SELECTION,
    ui::SELECTION_PRIMARY,
    ui::CURSOR_SECONDARY,
    ui::VIRTUAL_WHITESPACE,
    ui::VIRTUAL_INLAY_HINT,
    ui::STATUSLINE,
    ui::STATUSLINE_INACTIVE,
    ui::STATUSLINE_MODE,
    ui::SPLASH_HEADER,
    ui::SPLASH_SHADOW,
    ui::SPLASH_HIGHLIGHT,
    ui::SPLASH_POSITIVE,
    ui::SPLASH_BACKDROP,
    ui::ERROR,
    ui::WARNING,
    ui::INFO,
    ui::HINT,
    ui::DIFF_PLUS,
    ui::DIFF_MINUS,
    ui::DIFF_DELTA,
    ui::DIFF_PLUS_LINE,
    ui::DIFF_MINUS_LINE,
    ui::DIFF_DELTA_LINE,
];

/// The terminal's own background is unknown, so nothing can be tinted to suit it.
const UNKNOWN_IN_TERMINAL: &[StyleKey] = &[
    ui::BACKGROUND,
    ui::POPUP,
    ui::TEXT,
    ui::CURSORLINE,
    ui::SPLASH_BACKDROP,
    ui::DIFF_PLUS_LINE,
    ui::DIFF_MINUS_LINE,
    ui::DIFF_DELTA_LINE,
];

#[test]
fn every_bundled_theme_styles_what_it_must() {
    for theme in Theme::bundled() {
        for key in REQUIRED {
            if theme.name() != TERMINAL || !UNKNOWN_IN_TERMINAL.contains(key) {
                let style = theme.interface.get(key.name()).copied().unwrap_or_default();
                assert_ne!(style, Style::default(), "{} {key:?}", theme.name());
            }
        }
    }
}

#[test]
fn no_bundled_theme_styles_the_interface_as_syntax() {
    // Captured by queries, and drawn by nothing else.
    const CAPTURED: &[&str] = &["ui.text.directory", "diff.delta.moved"];
    for theme in Theme::bundled() {
        for name in theme.syntax.keys().filter(|name| !CAPTURED.contains(&name.as_str())) {
            let interface = ["ui.", "diagnostic", "diff."].iter().any(|at| name.starts_with(at));
            assert!(!interface, "{} {name}", theme.name());
        }
    }
}

#[test]
fn every_bundled_theme_tells_apart_what_is_drawn_side_by_side() {
    for theme in Theme::bundled() {
        let (name, text) = (theme.name(), theme.get(ui::TEXT).fg);
        assert_ne!(theme.get(ui::TEXT_MUTED).fg, text, "{name} muted text");
        assert_ne!(theme.syntax("comment").and_then(|style| style.fg), text, "{name} comments");
        let [bar, mode] = [ui::STATUSLINE, ui::STATUSLINE_MODE].map(|key| theme.get(key).bg);
        assert!(mode.is_some() && mode != bar, "{name} mode block");
        let [insert, select] = ["insert", "select"].map(|title| theme.mode(title).bg);
        assert!(mode != insert && mode != select && insert != select, "{name} modes");
        assert_ne!(theme.get(ui::STATUSLINE_INACTIVE), theme.get(ui::STATUSLINE), "{name}");
        let chosen = theme.get(ui::MENU_SELECTED);
        for surface in [ui::POPUP, ui::MENU].map(|key| theme.surface(key)) {
            assert_ne!(surface.patch(chosen), surface, "{name} chosen row");
            assert!(chosen.bg.is_none() || chosen.bg != surface.bg, "{name} chosen row's bar");
        }
    }
}

#[test]
fn every_bundled_theme_underlines_diagnostics() {
    for theme in Theme::bundled() {
        for key in
            [ui::DIAGNOSTIC_ERROR, ui::DIAGNOSTIC_WARNING, ui::DIAGNOSTIC_INFO, ui::DIAGNOSTIC_HINT]
        {
            let drawn = theme.get(key).add_modifier.contains(Modifier::UNDERLINED);
            assert!(drawn, "{} {key:?}", theme.name());
        }
    }
}

#[test]
fn a_palette_color_reaches_everything_drawn_in_it() {
    let mut colors = Noctis::bordo();
    colors.keyword = Color::Red;
    let theme = colors.theme("mine");

    assert_eq!(theme.name(), "mine");
    assert_eq!(theme.syntax("keyword").and_then(|style| style.fg), Some(Color::Red));
    assert_eq!(theme.syntax("operator").and_then(|style| style.fg), Some(Color::Red));
    assert_eq!(theme.get(ui::STATUSLINE_MODE).bg, Some(Color::Red));
    assert_eq!(theme.get(ui::TEXT), Noctis::bordo().theme(NOCTIS_BORDO).get(ui::TEXT));
}

#[test]
fn a_renamed_theme_is_changed_apart_from_the_original() {
    let original = Noctis::bordo().theme(NOCTIS_BORDO);
    let mut mine = original.clone().renamed("mine");
    mine.set_syntax("comment", Color::Red);

    assert_eq!(mine.syntax("comment"), Some(fg(Color::Red)));
    assert_ne!(original.syntax("comment"), mine.syntax("comment"));
    assert_eq!(mine.syntax("string"), original.syntax("string"));
}
