use std::sync::Arc;

use keydo_core::buffer::core::Buffer as TextBuffer;
use keydo_core::config::EditorConfig;
use keydo_core::config::ThemeConfig;
use keydo_core::live_config::LiveConfigWriter;
use keydo_core::test::runtime;
use keydo_core::test::runtime::NoopDispatchSink;
use keydo_core::test::runtime::Stage;
use keydo_core::theme::NOCTIS_BORDO;

use super::*;

fn splash() -> (Stage, LiveConfigWriter) {
    let (env, writer) = runtime::env_and_writer(EditorConfig::default());
    let buffer = TextBuffer::builder().scratch("splash").build().expect("scratch buffer");
    let mut stage = Stage::new(env, buffer, Arc::new(NoopDispatchSink));
    stage.handle(|ctx| ctx.set_main::<Splash>(SplashWidget::new()));
    (stage, writer)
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
fn theme_changes_recolor_the_current_frame() {
    let (mut stage, mut writer) = splash();
    let before = stage.draw_cells().0;
    let snapshot = stage.env().live_config().load();
    let mut config = (*snapshot.config).clone();
    config.theme = ThemeConfig::new(NOCTIS_BORDO);
    let runtime = snapshot.runtime.with_theme(&config.theme).expect("Noctis Bordo");
    writer.store(Arc::new(config), Arc::new(runtime));
    stage.settle();
    let after = stage.draw_cells().0;
    let mut recolored = 0;
    for (old, new) in before.content.iter().zip(&after.content) {
        assert_eq!(old.symbol(), new.symbol());
        if old.symbol().chars().any(is_braille) && old.fg != new.fg {
            recolored += 1;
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
