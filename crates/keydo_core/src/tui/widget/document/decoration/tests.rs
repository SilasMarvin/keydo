use ratatui::style::Color;
use ratatui::style::Modifier;

use super::*;

fn styles_at(lowered: &LoweredDecorations, positions: &[usize]) -> Vec<Option<Style>> {
    let mut cursor = lowered.range_styles();
    positions.iter().map(|&pos| cursor.style_for(pos)).collect()
}

#[test]
fn a_range_highlight_covers_exactly_its_half_open_range() {
    let mut sink = DecorationSink::default();
    sink.range_highlight(2..4, Style::new().bg(Color::Red), 0);

    let lowered = LoweredDecorations::lower(sink);
    let red = Some(Style::new().bg(Color::Red));
    assert_eq!(styles_at(&lowered, &[0, 1, 2, 3, 4, 5]), [None, None, red, red, None, None]);
}

#[test]
fn overlapping_ranges_patch_low_to_high_priority() {
    let mut sink = DecorationSink::default();
    sink.range_highlight(0..6, Style::new().add_modifier(Modifier::UNDERLINED), 1);
    sink.range_highlight(2..4, Style::new().bg(Color::Red), 5);

    let lowered = LoweredDecorations::lower(sink);
    let styles = styles_at(&lowered, &[0, 2, 5]);

    assert_eq!(styles[0].expect("outside the error").bg, None);
    let inner = styles[1].expect("inside both");
    assert_eq!(inner.bg, Some(Color::Red), "higher priority bg applies");
    assert!(inner.add_modifier.contains(Modifier::UNDERLINED), "lower priority modifier kept");
    assert_eq!(styles[2].expect("past the error").bg, None, "bg ends with its range");
}

#[test]
fn equal_priority_ranges_resolve_in_sink_order() {
    let mut sink = DecorationSink::default();
    // The first closes early, so retiring it must not reorder the two that outlive it.
    sink.range_highlight(0..2, Style::new().bg(Color::Green), 0);
    sink.range_highlight(0..6, Style::new().bg(Color::Red), 0);
    sink.range_highlight(1..6, Style::new().bg(Color::Blue), 0);

    let lowered = LoweredDecorations::lower(sink);
    let styles = styles_at(&lowered, &[0, 1, 3]);
    assert_eq!(styles[0].expect("covered").bg, Some(Color::Red), "under the first two");
    assert_eq!(styles[1].expect("covered").bg, Some(Color::Blue), "under all three");
    assert_eq!(styles[2].expect("covered").bg, Some(Color::Blue), "once the first has gone");
}

#[test]
fn a_later_equal_priority_range_wins_even_though_it_opens_first() {
    let mut sink = DecorationSink::default();
    sink.range_highlight(3..6, Style::new().bg(Color::Green), 0);
    sink.range_highlight(0..6, Style::new().bg(Color::Red), 0);

    let lowered = LoweredDecorations::lower(sink);

    let styles = styles_at(&lowered, &[1, 4]);
    assert_eq!(styles[0].expect("covered").bg, Some(Color::Red), "only the second covers it");
    assert_eq!(styles[1].expect("covered").bg, Some(Color::Red), "the later of the two");
}

#[test]
fn abutting_ranges_do_not_bleed_into_each_other() {
    let mut sink = DecorationSink::default();
    sink.range_highlight(0..3, Style::new().bg(Color::Red), 0);
    sink.range_highlight(3..6, Style::new().bg(Color::Blue), 0);

    let lowered = LoweredDecorations::lower(sink);
    let styles = styles_at(&lowered, &[2, 3]);
    assert_eq!(styles[0].expect("first range").bg, Some(Color::Red));
    assert_eq!(styles[1].expect("second range").bg, Some(Color::Blue));
}

#[test]
fn an_empty_range_highlights_nothing() {
    let mut sink = DecorationSink::default();
    sink.range_highlight(3..3, Style::new().bg(Color::Red), 0);

    let lowered = LoweredDecorations::lower(sink);
    assert_eq!(styles_at(&lowered, &[2, 3, 4]), [None, None, None]);
}

fn overlay_at(
    cursor: &mut OverlayCursor<'_>,
    char_idx: usize,
    chars: usize,
    width: usize,
) -> Option<String> {
    cursor.overlay_for(char_idx, chars, width).map(|overlay| overlay.grapheme.to_string())
}

#[test]
fn an_overlay_is_handed_to_the_grapheme_it_is_anchored_in() {
    let mut sink = DecorationSink::default();
    sink.overlay(4, "b", Style::new(), 0);
    sink.overlay(1, "a", Style::new(), 0);

    let lowered = LoweredDecorations::lower(sink);
    let mut cursor = lowered.overlays();

    assert_eq!(overlay_at(&mut cursor, 0, 1, 1), None);
    assert_eq!(overlay_at(&mut cursor, 1, 1, 1).as_deref(), Some("a"));
    assert_eq!(overlay_at(&mut cursor, 2, 1, 1), None);
    // A grapheme of three chars, anchored at its second.
    assert_eq!(overlay_at(&mut cursor, 3, 3, 1).as_deref(), Some("b"));
    assert_eq!(overlay_at(&mut cursor, 6, 1, 1), None);
}

#[test]
fn the_highest_priority_overlay_at_a_grapheme_wins_and_then_the_later_one() {
    let mut sink = DecorationSink::default();
    sink.overlay(0, "low", Style::new(), 0);
    sink.overlay(0, "x", Style::new(), 5);
    sink.overlay(0, "y", Style::new(), 5);
    sink.overlay(0, "z", Style::new(), 1);

    let lowered = LoweredDecorations::lower(sink);

    assert_eq!(overlay_at(&mut lowered.overlays(), 0, 1, 1).as_deref(), Some("y"));
}

#[test]
fn an_overlay_is_cut_to_its_first_grapheme_and_an_empty_one_is_dropped() {
    let mut sink = DecorationSink::default();
    sink.overlay(0, "ab", Style::new(), 0);
    sink.overlay(1, "", Style::new(), 0);

    let lowered = LoweredDecorations::lower(sink);
    let mut cursor = lowered.overlays();

    assert_eq!(overlay_at(&mut cursor, 0, 1, 1).as_deref(), Some("a"));
    assert_eq!(overlay_at(&mut cursor, 1, 1, 1), None);
}

#[test]
fn a_tab_or_a_line_ending_overlay_is_drawn_as_a_blank() {
    let mut sink = DecorationSink::default();
    sink.overlay(0, "\t", Style::new(), 0);
    sink.overlay(1, "\r\n", Style::new(), 0);

    let lowered = LoweredDecorations::lower(sink);
    let mut cursor = lowered.overlays();

    assert_eq!(overlay_at(&mut cursor, 0, 1, 1).as_deref(), Some(" "));
    assert_eq!(overlay_at(&mut cursor, 1, 1, 1).as_deref(), Some(" "));
}

#[test]
fn an_overlay_wider_than_its_grapheme_gives_way_to_one_that_fits() {
    let mut sink = DecorationSink::default();
    sink.overlay(0, "a", Style::new(), 0);
    sink.overlay(0, "中", Style::new(), 9);

    let lowered = LoweredDecorations::lower(sink);

    assert_eq!(overlay_at(&mut lowered.overlays(), 0, 1, 1).as_deref(), Some("a"));
    assert_eq!(overlay_at(&mut lowered.overlays(), 0, 1, 2).as_deref(), Some("中"));
}

#[test]
fn line_highlight_patches_low_to_high_priority() {
    let mut sink = DecorationSink::default();
    // Low priority carries the fg; high priority overrides only the bg.
    sink.line_highlight(0, Style::new().bg(Color::Blue).fg(Color::Red), 1);
    sink.line_highlight(0, Style::new().bg(Color::Green), 5);

    let lowered = LoweredDecorations::lower(sink);
    let bg = lowered.line_background(0).expect("line 0 highlighted");

    assert_eq!(bg.bg, Some(Color::Green), "higher priority bg wins");
    assert_eq!(bg.fg, Some(Color::Red), "lower priority fg preserved — patch, not replace");
    assert!(lowered.line_background(1).is_none(), "unhighlighted line has no bg");
}

mod scope_layer {
    use ratatui::style::Color;
    use ratatui::style::Modifier;
    use ratatui::style::Style;

    use super::super::*;

    fn theme() -> Theme {
        let fg = |color| Style::new().fg(Color::from_u32(color));
        Theme::new("test").with_syntax([
            ("variable", fg(1)),
            ("variable.parameter", fg(2)),
            ("keyword", fg(3).bold()),
            ("keyword.control.import", fg(4)),
            ("type", fg(5)),
            ("type.builtin", fg(6)),
        ])
    }

    fn id(name: &str) -> ScopeId {
        ScopeId::intern(name)
    }

    fn fg(theme: &Theme, name: &str) -> Option<Color> {
        theme.scope_style(id(name)).and_then(|style| style.fg)
    }

    /// Draws `at` under `sink`, with `syntax` as the syntax highlighter's innermost scope.
    fn draw(sink: DecorationSink, theme: &Theme, at: usize, syntax: Option<&str>) -> Style {
        let lowered = LoweredDecorations::lower(sink);
        let innermost = syntax.map(id);
        let syntax_style = innermost
            .map_or(Style::default(), |scope| theme.scope_style(scope).unwrap_or_default());
        lowered.scope_highlights().style_for(at, innermost, syntax_style, Style::default(), theme)
    }

    fn sink(range: Range<usize>, scope: &str, merge: ScopeMerge) -> DecorationSink {
        let mut sink = DecorationSink::default();
        sink.scope_highlight(range, id(scope), merge, 0);
        sink
    }

    #[test]
    fn a_scope_draws_where_syntax_has_nothing() {
        let theme = theme();
        let sink = sink(0..3, "keyword", ScopeMerge::Refine);

        assert_eq!(draw(sink, &theme, 1, None).fg, fg(&theme, "keyword"));
    }

    #[test]
    fn a_scope_replaces_a_syntax_highlight_it_contradicts() {
        let theme = theme();
        let sink = sink(0..3, "variable", ScopeMerge::Refine);

        let style = draw(sink, &theme, 1, Some("keyword"));
        assert_eq!(style.fg, fg(&theme, "variable"));
        assert!(!style.add_modifier.contains(Modifier::BOLD), "nothing of the keyword is kept");
    }

    #[test]
    fn a_more_specific_scope_replaces_a_broader_syntax_highlight() {
        let theme = theme();
        let sink = sink(0..3, "variable.parameter", ScopeMerge::Refine);

        assert_eq!(draw(sink, &theme, 1, Some("variable")).fg, fg(&theme, "variable.parameter"));
    }

    #[test]
    fn a_refining_scope_keeps_a_syntax_highlight_beneath_it() {
        let theme = theme();
        let sink = sink(0..3, "keyword", ScopeMerge::Refine);

        let style = draw(sink, &theme, 1, Some("keyword.control.import"));
        assert_eq!(style.fg, fg(&theme, "keyword.control.import"));
    }

    #[test]
    fn a_replacing_scope_draws_over_a_syntax_highlight_beneath_it() {
        let theme = theme();
        let sink = sink(0..3, "type", ScopeMerge::Replace);

        assert_eq!(draw(sink, &theme, 1, Some("type.builtin")).fg, fg(&theme, "type"));
    }

    #[test]
    fn scopes_are_compared_as_captured_not_as_the_theme_styles_them() {
        let theme = theme();
        let lowered = LoweredDecorations::lower(sink(0..3, "keyword.control", ScopeMerge::Refine));
        // Styled as plain `keyword`, inside an outer italic layer.
        let syntax_style = theme.syntax("keyword").expect("styled").add_modifier(Modifier::ITALIC);

        let style = lowered.scope_highlights().style_for(
            1,
            Some(id("keyword.control.repeat")),
            syntax_style,
            Style::default(),
            &theme,
        );
        assert_eq!(style, syntax_style, "the capture is beneath the scope, so it stays");
    }

    #[test]
    fn a_scope_the_theme_cannot_draw_leaves_syntax_alone() {
        let theme = theme();
        let sink = sink(0..3, "label", ScopeMerge::Replace);

        assert_eq!(draw(sink, &theme, 1, Some("keyword")).fg, fg(&theme, "keyword"));
    }

    #[test]
    fn outside_every_range_syntax_draws_unchanged() {
        let theme = theme();
        let sink = sink(2..4, "variable", ScopeMerge::Refine);
        let lowered = LoweredDecorations::lower(sink);

        let keyword = Some(id("keyword"));
        let keyword_style = theme.scope_style(id("keyword")).expect("styled");
        let mut cursor = lowered.scope_highlights();
        let styles: Vec<Style> = (1..5)
            .map(|at| cursor.style_for(at, keyword, keyword_style, Style::default(), &theme))
            .collect();
        assert_eq!(styles[0], keyword_style);
        assert_eq!(styles[1].fg, fg(&theme, "variable"));
        assert_eq!(styles[2].fg, fg(&theme, "variable"));
        assert_eq!(styles[3], keyword_style, "the range is half-open");
    }

    #[test]
    fn the_higher_priority_scope_wins_an_overlap_and_the_later_a_tie() {
        let theme = theme();
        let mut sink = DecorationSink::default();
        sink.scope_highlight(0..6, id("type"), ScopeMerge::Refine, 5);
        sink.scope_highlight(0..6, id("variable"), ScopeMerge::Refine, 0);
        sink.scope_highlight(4..6, id("keyword"), ScopeMerge::Refine, 5);

        let lowered = LoweredDecorations::lower(sink);
        let mut cursor = lowered.scope_highlights();
        let mut at =
            |pos| cursor.style_for(pos, None, Style::default(), Style::default(), &theme).fg;
        assert_eq!(at(1), fg(&theme, "type"), "higher priority");
        assert_eq!(at(5), fg(&theme, "keyword"), "equal priority, later");
    }
}
