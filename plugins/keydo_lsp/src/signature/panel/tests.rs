use std::sync::Arc;

use keydo_core::buffer::core::Buffer as TextBuffer;
use keydo_core::config::EditorConfig;
use keydo_core::selection::Selection;
use keydo_core::test::engine;
use keydo_core::test::engine::NoopDispatchSink;
use keydo_core::test::engine::Stage;
use keydo_core::window::handle::Handle;
use ropey::Rope;

use super::*;

const BUFFER: BufferId = BufferId::new(1);

fn full() -> Rect {
    Rect { x: 0, y: 0, width: 120, height: 40 }
}

/// Where `panel` goes over the whole window, the cursor at `cursor`.
fn placed(panel: &SignaturePanel, cursor: Option<Position>, anchored: Option<Position>) -> Rect {
    panel.area(full(), std::iter::empty(), cursor, anchored)
}

#[test]
fn a_panel_sits_over_the_line_being_typed() {
    let mut panel = SignaturePanel::new();
    panel.show(Some(signature()), BUFFER, Some(ModeId::new("test.insert")));

    let area = placed(&panel, at(8, 20), None);

    let x = 8 - PopupFrame::BORDER - PopupFrame::PADDING;
    assert_eq!((area.x, area.y + area.height), (x, 20));
}

fn at(x: u16, y: u16) -> Option<Position> {
    Some(Position::new(x, y))
}

#[test]
fn typing_the_arguments_leaves_it_where_it_opened() {
    let mut panel = SignaturePanel::new();
    panel.show(Some(signature()), BUFFER, Some(ModeId::new("test.insert")));
    let opened = placed(&panel, at(8, 20), None);

    assert_eq!(placed(&panel, at(15, 20), Some(Position::new(8, 20))).x, opened.x);
}

#[test]
fn arguments_continued_on_another_row_take_it_along() {
    let mut panel = SignaturePanel::new();
    panel.show(Some(signature()), BUFFER, Some(ModeId::new("test.insert")));
    let moved = placed(&panel, at(4, 21), Some(Position::new(8, 20)));

    assert_eq!((moved.x, moved.bottom()), (4 - PopupFrame::BORDER - PopupFrame::PADDING, 21));
}

/// An editor on `text` with its cursor at `cursor`, the panel over it showing a signature.
fn staged(text: &str, cursor: usize) -> Stage {
    let (mut stage, panel) = mounted(text, cursor);
    show(&mut stage, panel, Some(signature()));
    stage
}

fn show(stage: &mut Stage, panel: Handle<SignaturePanel>, shown: Option<Signature>) {
    let (buffer_id, mode) = (stage.buffer().id(), stage.window().focused_widget().mode());
    stage.act_on(panel, move |panel, _| panel.show(shown, buffer_id, Some(mode)));
}

/// An editor on `text` with its cursor at `cursor`, and an empty panel over it.
fn mounted(text: &str, cursor: usize) -> (Stage, Handle<SignaturePanel>) {
    let buffer = TextBuffer::builder().from_rope("signature", Rope::from_str(text)).build();
    let env = engine::env(EditorConfig::default());
    let mut stage = Stage::new(env, buffer.expect("buffer"), Arc::new(NoopDispatchSink));
    stage.act(|editor: &mut Editor, _| editor.set_selection(Selection::point(cursor)));
    let panel = stage.handle(|ctx| ctx.add_floating_render_only(SignaturePanel::new(), 10));
    (stage, panel)
}

/// The column the signature's text starts in.
fn label_column(stage: &mut Stage) -> usize {
    let rows = stage.draw();
    let row = rows.iter().find(|row| row.contains("fn compute")).expect("the panel");
    row.chars().count() - row.split("fn compute").last().expect("its text").chars().count()
}

#[test]
fn the_panel_stays_where_it_opened_while_the_arguments_are_typed() {
    let mut stage = staged("\n\n\n\nlet total = compute();\n", 24);
    let opened = label_column(&mut stage);

    stage.type_text("1, 2");

    assert_eq!(label_column(&mut stage), opened);
}

#[test]
fn a_panel_shown_again_after_it_closed_opens_where_the_cursor_is() {
    let (mut stage, panel) = mounted("\n\n\n\nlet total = compute();\n", 24);
    show(&mut stage, panel, Some(signature()));
    let opened = label_column(&mut stage);

    show(&mut stage, panel, None);
    stage.type_text("1, 2");
    show(&mut stage, panel, Some(signature()));

    assert_eq!(label_column(&mut stage), opened + 4);
}

#[test]
fn the_panel_follows_arguments_continued_on_another_line() {
    let mut stage = staged("\n\n\n\nlet total = compute();\n", 24);
    let opened = label_column(&mut stage);

    stage.type_text("\n1");

    assert!(label_column(&mut stage) < opened, "at the cursor's column on its new line");
}

fn signature() -> Signature {
    Signature {
        label: "fn compute(first: i32, second: i32) -> i32".into(),
        active: Some((11, 21)),
        documentation: None,
        language: None,
    }
}

#[test]
fn an_empty_panel_takes_no_room() {
    assert_eq!(placed(&SignaturePanel::new(), None, None).height, 0);
}

#[test]
fn a_signature_sits_above_the_status_line_on_the_left() {
    let mut panel = SignaturePanel::new();
    panel.show(Some(signature()), BUFFER, Some(ModeId::new("test.insert")));

    let area = placed(&panel, None, None);

    assert_eq!(area.x, 0);
    assert_eq!(area.y + area.height, full().height);
}

/// The server saying the cursor left the call is the panel closing.
#[test]
fn showing_nothing_closes_it() {
    let mut panel = SignaturePanel::new();
    panel.show(Some(signature()), BUFFER, Some(ModeId::new("test.insert")));
    panel.show(None, BUFFER, Some(ModeId::new("test.insert")));

    assert_eq!(placed(&panel, None, None).height, 0);
}

#[test]
fn documentation_makes_the_panel_taller() {
    let mut bare = SignaturePanel::new();
    bare.show(Some(signature()), BUFFER, Some(ModeId::new("test.insert")));
    let mut documented = SignaturePanel::new();
    documented.show(
        Some(Signature { documentation: Some("Adds things up.".into()), ..signature() }),
        BUFFER,
        Some(ModeId::new("test.insert")),
    );

    assert!(
        placed(&documented, None, None).height > placed(&bare, None, None).height,
        "the prose needs a line of its own"
    );
}

#[test]
fn the_mode_recorded_is_the_one_typed_in() {
    let mut panel = SignaturePanel::new();
    panel.show(Some(signature()), BUFFER, Some(ModeId::new("test.other")));
    panel.show(Some(signature()), BUFFER, Some(ModeId::new("test.insert")));

    assert_eq!(panel.asked_in, Some((BUFFER, ModeId::new("test.insert"))));
}

#[test]
fn an_answer_to_an_untyped_edit_keeps_the_mode_already_recorded() {
    let mut panel = SignaturePanel::new();
    panel.show(Some(signature()), BUFFER, Some(ModeId::new("test.insert")));
    panel.show(Some(signature()), BUFFER, None);

    assert_eq!(panel.asked_in, Some((BUFFER, ModeId::new("test.insert"))));
    assert!(placed(&panel, None, None).height > 0);
}

#[test]
fn an_answer_to_an_untyped_edit_opens_nothing_on_its_own() {
    let mut panel = SignaturePanel::new();
    panel.show(Some(signature()), BUFFER, None);

    assert_eq!(panel.asked_in, None);
    assert_eq!(placed(&panel, None, None).height, 0);
}
