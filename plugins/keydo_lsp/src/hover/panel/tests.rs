use std::sync::Arc;

use keydo_core::buffer::core::Buffer as TextBuffer;
use keydo_core::config::EditorConfig;
use keydo_core::selection::Selection;
use keydo_core::test::engine;
use keydo_core::test::engine::NoopDispatchSink;
use keydo_core::test::engine::Stage;
use keydo_core::tui::popup::PopupFrame;
use ropey::Rope;

use super::*;
use crate::LspPlugin;

const BUFFER: BufferId = BufferId::new(1);

fn full() -> Rect {
    Rect { x: 0, y: 0, width: 120, height: 40 }
}

#[test]
fn a_panel_sits_over_the_cursors_line() {
    let panel = HoverPanel::new("fn compute(n: i32) -> i32".into(), (BUFFER, 0));
    let area = panel.area(full(), std::iter::empty(), Some(Position::new(8, 20)));

    assert_eq!((area.x, area.y + area.height), (8 - PopupFrame::BORDER - PopupFrame::PADDING, 20));
}

#[test]
fn a_panel_with_no_cursor_to_sit_by_takes_the_bottom_left() {
    let panel = HoverPanel::new("fn compute(n: i32) -> i32".into(), (BUFFER, 0));

    let area = panel.area(full(), std::iter::empty(), None);

    assert_eq!(area.x, 0, "flush left");
    assert_eq!(area.y + area.height, full().height, "at the bottom of the main area");
    assert_eq!(area.height, 3, "one line, plus the border");
}

#[test]
fn an_answer_still_describes_only_the_buffer_and_offset_it_was_asked_at() {
    assert!(still_describes((BUFFER, 42), Some((BUFFER, 42))));
    assert!(!still_describes((BUFFER, 42), Some((BUFFER, 43))), "the cursor moved");
    assert!(
        !still_describes((BUFFER, 42), Some((BufferId::new(2), 42))),
        "the window shows another buffer"
    );
    assert!(!still_describes((BUFFER, 42), None), "this window stopped showing a document");
}

#[test]
fn a_panel_never_grows_past_the_screen() {
    let lines = (0..200).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");
    let panel = HoverPanel::new(lines, (BUFFER, 0));

    let cramped = Rect { x: 0, y: 0, width: 40, height: 8 };
    let area = panel.area(cramped, std::iter::empty(), None);

    assert!(area.y + area.height <= cramped.height);
}

fn stage() -> Stage {
    let text = TextBuffer::builder()
        .from_rope("hover", Rope::from_str("hello world\n"))
        .build()
        .expect("buffer");
    Stage::new(engine::env(EditorConfig::default()), text, Arc::new(NoopDispatchSink))
}

fn hover(stage: &mut Stage, plugin: &mut LspPlugin, contents: &str) {
    let asked_at = (stage.buffer().id(), 0);
    stage.handle(|ctx| {
        let anchor = ctx.focused_widget().typed().expect("the editor");
        plugin.show_hover(anchor, contents.into(), asked_at, ctx);
    });
}

fn showing(stage: &mut Stage, text: &str) -> bool {
    stage.draw().iter().any(|row| row.contains(text))
}

fn open_panels(stage: &mut Stage) -> usize {
    stage.read_only(|ctx| ctx.read_all::<HoverPanel>().count())
}

fn scroll(stage: &mut Stage, down: bool) {
    let open = stage.read_only(|ctx| ctx.read_all::<HoverPanel>().next().map(|(open, _)| open));
    let direction = if down { ScrollDirection::Down } else { ScrollDirection::Up };
    stage.act_on(open.expect("an open panel"), |panel, _| panel.scroll_by_half(direction));
}

#[test]
fn the_panel_closes_once_the_cursor_moves_off_what_it_describes() {
    let (mut stage, mut plugin) = (stage(), LspPlugin::default());
    let buffer = stage.buffer().clone();
    hover(&mut stage, &mut plugin, "fn hello()");
    assert!(showing(&mut stage, "fn hello()"), "still on what it describes");

    stage.handle(|ctx| ctx.set_active_buffer_with_selection(buffer.clone(), Selection::point(6)));

    assert!(!showing(&mut stage, "fn hello()"));
    assert_eq!(open_panels(&mut stage), 0, "unmounted");
}

#[test]
fn a_second_answer_replaces_the_first_in_the_open_panel() {
    let (mut stage, mut plugin) = (stage(), LspPlugin::default());
    hover(&mut stage, &mut plugin, "fn first()");

    hover(&mut stage, &mut plugin, "fn second()");

    assert_eq!(open_panels(&mut stage), 1);
    assert!(showing(&mut stage, "fn second()"));
    assert!(!showing(&mut stage, "fn first()"));
}

/// Whether the open panel has a scroll asked for and not settled.
fn scroll_is_asked(stage: &mut Stage) -> bool {
    stage.read_only(|ctx| {
        let (_, panel) = ctx.read_all::<HoverPanel>().next().expect("an open panel");
        panel.scroll.is_asked()
    })
}

#[test]
fn a_scroll_asked_for_is_settled_before_the_next_handler() {
    let (mut stage, mut plugin) = (stage(), LspPlugin::default());
    let lines = (0..60).map(|n| format!("line {n:02}")).collect::<Vec<_>>().join("\n\n");
    hover(&mut stage, &mut plugin, &lines);

    scroll(&mut stage, true);

    assert!(!scroll_is_asked(&mut stage));
}

#[test]
fn a_scroll_asked_for_while_the_panel_has_no_room_goes_nowhere() {
    let (mut stage, mut plugin) = (stage(), LspPlugin::default());
    let lines = (0..60).map(|n| format!("line {n:02}")).collect::<Vec<_>>().join("\n\n");
    hover(&mut stage, &mut plugin, &lines);

    stage.resize(80, 0);
    scroll(&mut stage, true);
    assert!(!scroll_is_asked(&mut stage));
    stage.resize(80, 24);

    assert!(showing(&mut stage, "line 00"), "it opens from the top");
}

#[test]
fn a_long_answer_scrolls_half_a_panel_at_a_time_and_stops_at_its_end() {
    let (mut stage, mut plugin) = (stage(), LspPlugin::default());
    let lines = (0..60).map(|n| format!("line {n:02}")).collect::<Vec<_>>().join("\n\n");
    hover(&mut stage, &mut plugin, &lines);
    assert!(showing(&mut stage, "line 00"));

    scroll(&mut stage, true);
    assert!(!showing(&mut stage, "line 00"), "scrolled down");
    for _ in 0..20 {
        scroll(&mut stage, true);
    }
    assert!(showing(&mut stage, "line 59"), "the last line is reached");

    for _ in 0..20 {
        scroll(&mut stage, false);
    }
    assert!(showing(&mut stage, "line 00"), "back at the top");
}
