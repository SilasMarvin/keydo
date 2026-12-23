use std::sync::Arc;

use keydo_core::buffer::core::Buffer as TextBuffer;
use keydo_core::config::EditorConfig;
use keydo_core::config::ThemeConfig;
use keydo_core::live_config::LiveConfigWriter;
use keydo_core::plugin::deps::ratatui::buffer::Cell;
use keydo_core::plugin::deps::ratatui::style::Color;
use keydo_core::test::runtime;
use keydo_core::test::runtime::NoopDispatchSink;
use keydo_core::test::runtime::Stage;
use keydo_core::theme::NOCTIS_BORDO;
use keydo_core::theme::TERMINAL;

use super::*;

fn splash() -> (Stage, LiveConfigWriter) {
    let (env, writer) = runtime::env_and_writer(EditorConfig::default());
    let buffer = TextBuffer::builder().scratch("splash").build().expect("scratch buffer");
    let mut stage = Stage::new(env, buffer, Arc::new(NoopDispatchSink));
    stage.handle(|ctx| ctx.set_main::<Splash>(SplashWidget::new()));
    (stage, writer)
}

fn set_theme(stage: &mut Stage, writer: &mut LiveConfigWriter, name: &str) {
    let snapshot = stage.env().live_config().load();
    let mut config = (*snapshot.config).clone();
    config.theme = ThemeConfig::new(name);
    let runtime = snapshot.runtime.with_theme(&config.theme).expect("a bundled theme");
    writer.store(Arc::new(config), Arc::new(runtime));
    stage.settle();
}

fn backdrop(stage: &Stage) -> Color {
    let snapshot = stage.env().live_config().load();
    snapshot.runtime.theme().get(ui::SPLASH_BACKDROP).bg.expect("a backdrop")
}

fn is_braille(c: char) -> bool {
    ('\u{2801}'..='\u{28ff}').contains(&c)
}

fn has_braille(stage: &mut Stage) -> bool {
    stage.draw().iter().any(|line| line.contains(is_braille))
}

#[test]
fn playback_owns_one_timer_until_the_splash_closes() {
    let (mut stage, _) = splash();
    assert!(has_braille(&mut stage));
    assert!(stage.draw().iter().any(|line| line.trim() == POSITIVE_TEXT));
    stage.settle();
    assert_eq!(stage.fire_timers(), 1);
    assert_eq!(stage.fire_timers(), 1);
    let buffer = stage.buffer().clone();
    stage.handle(|ctx| ctx.set_active_buffer(buffer));
    assert_eq!(stage.fire_timers(), 0);
}

#[test]
fn small_windows_drop_the_timer_and_resume_when_the_logo_fits() {
    let (mut stage, _) = splash();
    for (width, height) in [(25, 24), (80, 5), (12, 4), (1, 1)] {
        stage.resize(width, height);
        assert!(!has_braille(&mut stage));
        assert_eq!(stage.fire_timers(), 0);
    }
    stage.resize(78, 22);
    assert!(has_braille(&mut stage));
    assert_eq!(stage.fire_timers(), 1);
}

#[test]
fn the_logo_shrinks_to_fit_the_window() {
    let (mut stage, _) = splash();
    for (width, height) in [(77, 24), (80, 13), (40, 24), (26, 6), (50, 20)] {
        stage.resize(width, height);
        assert!(has_braille(&mut stage), "{width}x{height}");
        assert_eq!(stage.fire_timers(), 1);
    }
    assert!(stage.draw().iter().any(|line| line.trim() == POSITIVE_TEXT));
}

#[test]
fn a_backdrop_leaves_the_logo_and_shortcuts_where_they_were() {
    let (mut stage, mut writer) = splash();
    for (width, height) in [(171, 60), (110, 34), (100, 28)] {
        stage.resize(width, height);
        set_theme(&mut stage, &mut writer, TERMINAL);
        let before = stage.draw();
        set_theme(&mut stage, &mut writer, NOCTIS_BORDO);
        let after = stage.draw();

        let color = backdrop(&stage);
        let cells = stage.draw_cells().0;
        let row = |lines: &[String], text| lines.iter().position(|line| line.contains(text));
        assert_eq!(row(&before, "Close Window"), row(&after, "Close Window"), "{width}x{height}");
        let logo = before.iter().position(|line| line.contains(is_braille));
        let on_backdrop = |c: &Cell| c.bg == color && c.symbol().contains(is_braille);
        let first = cells.content.iter().position(on_backdrop);
        assert_eq!(logo, first.map(|at| at / usize::from(width)), "{width}x{height}");
        let moved = row(&after, POSITIVE_TEXT).zip(row(&before, POSITIVE_TEXT));
        assert!(moved.is_some_and(|(after, before)| after > before), "{width}x{height}");
    }
}

#[test]
fn a_backdrop_never_touches_the_tagline_or_shortcuts() {
    let (mut stage, mut writer) = splash();
    set_theme(&mut stage, &mut writer, NOCTIS_BORDO);
    let color = backdrop(&stage);
    for (width, height) in (12..60).flat_map(|height| [(171, height), (78, height), (40, height)]) {
        stage.resize(width, height);
        let lines = stage.draw();
        if !lines.iter().any(|line| line.contains(is_braille)) {
            continue;
        }
        let tagline = lines.iter().position(|line| line.contains(POSITIVE_TEXT));
        let tagline = tagline.unwrap_or_else(|| panic!("{width}x{height}: no tagline"));
        assert_eq!(lines[tagline].trim(), POSITIVE_TEXT, "{width}x{height}");
        assert_eq!(lines[tagline + 1].trim(), "", "{width}x{height}");
        let cells = stage.draw_cells().0;
        let below = &cells.content[tagline * usize::from(width)..];
        assert!(below.iter().all(|c| c.bg != color && c.fg != color), "{width}x{height}");
    }
}

#[test]
fn theme_changes_recolor_the_current_frame() {
    let (mut stage, mut writer) = splash();
    let before = stage.draw_cells().0;
    set_theme(&mut stage, &mut writer, NOCTIS_BORDO);
    let after = stage.draw_cells().0;
    let mut recolored = 0;
    for (old, new) in before.content.iter().zip(&after.content) {
        if old.symbol().contains(is_braille) {
            assert_eq!(old.symbol(), new.symbol());
            recolored += usize::from(old.fg != new.fg);
        }
    }
    assert!(recolored > 0);
    assert_eq!(stage.fire_timers(), 1);
}

#[test]
fn shortcuts_sort_by_descending_width_then_title_then_binding() {
    let expected = [
        ("Open File Search", "f"),
        ("Changed Files", "s"),
        ("Inline Action", "a"),
        ("Inline Action", "e"),
        ("Close Window", "q"),
    ]
    .map(|(title, keys)| (Span::raw(title), Span::raw(keys)));
    let mut actions = expected.clone();
    actions.reverse();
    sort_shortcuts(&mut actions);
    assert_eq!(actions, expected);
}
