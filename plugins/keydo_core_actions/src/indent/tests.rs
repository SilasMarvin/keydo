use std::sync::Arc;

use keydo_core::buffer::core::Buffer;
use keydo_core::buffer::core::BufferSource;
use keydo_core::config::EditorConfig;
use keydo_core::test::runtime;
use keydo_core::test::runtime::Recorder;
use keydo_core::test::runtime::Stage;
use ropey::Rope;

use super::*;

fn argv(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| word.to_string()).collect()
}

fn stage(text: &str, recorder: Arc<Recorder>) -> Stage {
    let buffer = Buffer::from_rope_with_source(
        BufferSource::Memory { name: "indent".into() },
        Rope::from_str(text),
        None,
    );
    Stage::new(runtime::env(EditorConfig::default()), buffer, recorder)
}

fn text(stage: &Stage) -> String {
    stage.env().buffers().get_from_handle(stage.buffer()).read().rope().to_string()
}

#[test]
fn an_indent_style_reads_tabs_or_a_number_of_spaces() {
    let parse = |words: &[&str]| IndentStyleChoice::parse(&argv(words));

    assert_eq!(parse(&[]).unwrap(), IndentStyleChoice::Show);
    for tabs in ["tabs", "t", "0"] {
        assert_eq!(parse(&[tabs]).unwrap(), IndentStyleChoice::Tabs);
    }
    assert_eq!(parse(&["2"]).unwrap(), IndentStyleChoice::Spaces(IndentWidth::new(2).unwrap()));
    assert_eq!(parse(&["16"]).unwrap(), IndentStyleChoice::Spaces(IndentWidth::new(16).unwrap()));
    assert_eq!(parse(&["auto"]).unwrap(), IndentStyleChoice::Auto);
    assert!(parse(&["17"]).is_err());
    assert!(parse(&["spaces"]).is_err());
    assert!(parse(&["2", "4"]).is_err());
}

#[test]
fn setting_the_indent_style_changes_what_a_tab_inserts() {
    let mut stage = stage("x\n", Arc::new(Recorder::default()));
    let tabs = IndentStyleChoice::Tabs;

    stage.act(|editor: &mut Editor, ctx| set_indent_style(editor, &tabs, ctx)).unwrap();
    stage.act(|editor: &mut Editor, ctx| insert_tab(editor, &(), ctx)).unwrap();

    assert_eq!(text(&stage), "\tx\n");
}

#[test]
fn showing_the_indent_style_says_what_it_is() {
    let recorder = Arc::new(Recorder::default());
    let mut stage = stage("a\n  b\n", recorder.clone());

    let show = IndentStyleChoice::Show;
    stage.act(|editor: &mut Editor, ctx| set_indent_style(editor, &show, ctx)).unwrap();

    let shown = recorder.take_events::<UserNotification>();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].message, "Indenting with 2 spaces");
    assert_eq!(text(&stage), "a\n  b\n", "nothing changes");
}

#[test]
fn auto_goes_back_to_the_files_indent_style() {
    let recorder = Arc::new(Recorder::default());
    let mut stage = stage("a\n  b\n", recorder.clone());
    let show = IndentStyleChoice::Show;

    stage
        .act(|editor: &mut Editor, ctx| set_indent_style(editor, &IndentStyleChoice::Tabs, ctx))
        .unwrap();
    stage.act(|editor: &mut Editor, ctx| set_indent_style(editor, &show, ctx)).unwrap();
    stage
        .act(|editor: &mut Editor, ctx| set_indent_style(editor, &IndentStyleChoice::Auto, ctx))
        .unwrap();
    stage.act(|editor: &mut Editor, ctx| set_indent_style(editor, &show, ctx)).unwrap();

    let shown: Vec<_> =
        recorder.take_events::<UserNotification>().into_iter().map(|shown| shown.message).collect();
    assert_eq!(shown, ["Indenting with tabs (set for this buffer)", "Indenting with 2 spaces"]);
}
