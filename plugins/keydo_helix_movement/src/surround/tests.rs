use std::sync::Arc;

use keydo_core::config::EditorConfig;
use keydo_core::test::plain;
use keydo_core::test::print;
use keydo_core::test::runtime;
use keydo_core::test::runtime::Recorder;
use keydo_core::test::runtime::Stage;

use super::*;

/// A stage showing `marked`, written as [`print`] reads it.
fn stage(marked: &str) -> Stage {
    let (text, selection) = print(marked);
    let buffer = Buffer::builder().from_rope("shown", text.into()).build().expect("a buffer");
    let env = runtime::env(EditorConfig::default());
    let mut stage = Stage::new(env, buffer, Arc::new(Recorder::default()));
    stage.act(|editor: &mut Editor, _| editor.set_selection(selection));
    stage
}

fn shown(stage: &mut Stage) -> String {
    stage.act(|editor: &mut Editor, _| {
        plain(editor.document().buffer().read().rope().clone(), editor.document().selection())
    })
}

/// Edits the editor on `stage`, and gives what the edit returns.
fn edit(stage: &mut Stage, edit: impl FnOnce(&mut Editor, &GlobalRuntime) -> bool) -> bool {
    stage.act(|editor: &mut Editor, ctx| edit(editor, ctx.runtime()))
}

#[test]
fn surrounding_selects_the_delimiters_too() {
    let mut stage = stage("#[one|]#, #(|two)#");
    assert!(edit(&mut stage, |editor, runtime| add(editor, "(", ")", runtime)));
    assert_eq!(shown(&mut stage), "#[(one)|]#, #(|(two))#");
    assert!(edit(&mut stage, |editor, runtime| editor.undo(runtime)));
    assert_eq!(shown(&mut stage), "#[one|]#, #(|two)#");
}

#[test]
fn selections_that_touch_are_surrounded_apart() {
    let mut stage = stage("#[one|]##(two|)#");
    assert!(edit(&mut stage, |editor, runtime| add(editor, "\r\n", "\r\n", runtime)));
    let (text, ranges) = stage.act(|editor: &mut Editor, _| {
        let document = editor.document();
        (document.buffer().read().rope().to_string(), document.selection().ranges().to_vec())
    });
    assert_eq!(text, "\r\none\r\n\r\ntwo\r\n");
    assert_eq!((ranges[0].from(), ranges[0].to()), (0, 7));
    assert_eq!((ranges[1].from(), ranges[1].to()), (7, 14));
}

#[test]
fn each_selection_loses_or_changes_its_own_pair() {
    let marked = "(#[a|]#) b [#(c|)#] (d (#(e|)#))";
    let mut deleting = stage(marked);
    assert!(edit(&mut deleting, |editor, runtime| delete(editor, Pair::Closest, 1, runtime)));
    assert_eq!(shown(&mut deleting), "#[a|]# b #(c|)# (d #(e|)#)");

    let mut replacing = stage(marked);
    assert!(edit(&mut replacing, |editor, runtime| replace(
        editor,
        Pair::Of('('),
        1,
        "{",
        "}",
        runtime
    )));
    assert_eq!(shown(&mut replacing), "{#[a|]#} b [#(c|)#] (d {#(e|)#})");
}

#[test]
fn nested_pairs_change_together() {
    let mut stage = stage("(#[a|]# (#(b|)#))");
    assert!(edit(&mut stage, |editor, runtime| replace(
        editor,
        Pair::Of('('),
        1,
        "[",
        "]",
        runtime
    )));
    assert_eq!(shown(&mut stage), "[#[a|]# [#(b|)#]]");
}

#[test]
fn selections_in_one_pair_change_it_once() {
    let mut deleting = stage("(#[a|]# #(b|)#)");
    assert!(edit(&mut deleting, |editor, runtime| delete(editor, Pair::Of('('), 1, runtime)));
    assert_eq!(shown(&mut deleting), "#[a|]# #(b|)#");
}

#[test]
fn a_pair_that_uses_anothers_delimiter_is_left_out() {
    let mut stage = stage("\"#[a|]#\"#(b|)#\"");
    assert!(edit(&mut stage, |editor, runtime| replace(
        editor,
        Pair::Of('"'),
        1,
        "(",
        ")",
        runtime
    )));
    assert_eq!(shown(&mut stage), "(#[a|]#)#(b|)#\"");
}

#[test]
fn a_selection_that_holds_the_delimiters_keeps_its_place() {
    let mut replacing = stage("a #[(b)|]# c");
    assert!(edit(&mut replacing, |editor, runtime| replace(
        editor,
        Pair::Of('('),
        1,
        "[",
        "]",
        runtime
    )));
    assert_eq!(shown(&mut replacing), "a #[[b]|]# c");

    let mut deleting = stage("a #[(b)|]# c");
    assert!(edit(&mut deleting, |editor, runtime| delete(editor, Pair::Of('('), 1, runtime)));
    assert_eq!(shown(&mut deleting), "a #[b|]# c");
}

#[test]
fn nothing_changes_without_a_pair() {
    let mut stage = stage("(a) #[b|]#");
    assert_eq!(stage.act(|editor: &mut Editor, _| count_surrounded(editor, Pair::Of('('), 1)), 0);
    assert!(!edit(&mut stage, |editor, runtime| delete(editor, Pair::Of('('), 1, runtime)));
    assert!(!edit(&mut stage, |editor, runtime| replace(
        editor,
        Pair::Closest,
        1,
        "[",
        "]",
        runtime
    )));
    assert_eq!(shown(&mut stage), "(a) #[b|]#");
    assert!(!edit(&mut stage, |editor, runtime| editor.undo(runtime)), "no step to undo");
}

#[test]
fn delimiters_can_be_of_several_characters() {
    let mut stage = stage("a (#[b|]#) c");
    assert!(edit(&mut stage, |editor, runtime| replace(
        editor,
        Pair::Of('('),
        1,
        "<b>",
        "</b>",
        runtime
    )));
    assert_eq!(shown(&mut stage), "a <b>#[b|]#</b> c");
}

#[test]
fn the_pair_just_added_is_the_closest_to_delete() {
    let mut stage = stage("g(#[foo|]#)");
    assert!(edit(&mut stage, |editor, runtime| add(editor, "(", ")", runtime)));
    assert!(edit(&mut stage, |editor, runtime| delete(editor, Pair::Closest, 1, runtime)));
    assert_eq!(shown(&mut stage), "g(#[foo|]#)");
}
