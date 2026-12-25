use std::sync::Arc;

use keydo_core::buffer::core::Buffer;
use keydo_core::config::EditorConfig;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::plugin::deps::ratatui::text::Span;
use keydo_core::test::engine;
use keydo_core::test::engine::NoopDispatchSink;
use keydo_core::test::engine::Stage;
use keydo_core::theme::ui;

use super::*;

#[test]
fn the_bar_and_its_blocks_take_the_inactive_style_without_focus() {
    let buffer = Buffer::builder().from_rope("bar", "".into()).build().expect("a buffer");
    let env = engine::env(EditorConfig::default());
    let mut stage = Stage::new(env, buffer, Arc::new(NoopDispatchSink));
    let mut plugin = StatusLinePlugin::new()
        .left(Segment::new(|ctx| Some(Line::from(Span::styled("m", mode_style(ctx))))))
        .left(Segment::new(|ctx| Some(Line::from(Span::styled("a", accent_style(ctx))))))
        .left(Segment::new(|ctx| Some(Line::from(Span::styled("t", accent_text_style(ctx))))));
    stage.handle(|ctx| plugin.on_window_opened(&(), ctx)).expect("opens");
    let style = |stage: &Stage, key| stage.read_only(|ctx| ctx.runtime().theme().get(key));
    let [bar, inactive, accent] = [ui::STATUSLINE, ui::STATUSLINE_INACTIVE, ui::STATUSLINE_MODE]
        .map(|key| style(&stage, key));
    let drawn = |stage: &mut Stage| {
        let (cells, _) = stage.draw_cells();
        [0, 1, 2, 79].map(|x| (cells[(x, 23)].fg, cells[(x, 23)].bg))
    };
    let colors = |style: Style| (style.fg.expect("a text color"), style.bg.expect("a fill"));

    let accent_text = (colors(accent).1, colors(bar).1);
    assert_eq!(drawn(&mut stage), [colors(accent), colors(accent), accent_text, colors(bar)]);

    stage.set_active(false);
    assert_eq!(drawn(&mut stage), [colors(inactive); 4]);
}

#[test]
fn position_percentage_spans_the_document() {
    assert_eq!(position_percentage(0, 4), 0, "first line");
    assert_eq!(position_percentage(2, 4), 50, "midpoint");
    assert_eq!(position_percentage(4, 4), 100, "last line");
    assert_eq!(position_percentage(5, 4), 100, "trailing blank line clamps");
    assert_eq!(position_percentage(0, 0), 100, "single-line document");
}
