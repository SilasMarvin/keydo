use std::sync::OnceLock;

use keydo_types::WindowId;
use ropey::Rope;

use super::*;
use crate::buffer::core::Buffer;
use crate::buffer::core::BufferSource;
use crate::buffer::shared::SharedBuffer;
use crate::catalog::Catalogs;
use crate::config::ThemeConfig;
use crate::test::plain;
use crate::test::print;
use crate::tui::widget::editor::NoopEditorMovementFactory;
use crate::tui::widget::editor::movement::EditorMovementFactory;

fn runtime() -> &'static GlobalRuntime {
    static RUNTIME: OnceLock<GlobalRuntime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        GlobalRuntime::new(&ThemeConfig::default(), Catalogs::new()).expect("test runtime")
    })
}

/// An editor showing `marked`, written as [`print`] reads it.
fn editor(marked: &str) -> Editor {
    let (text, selection) = print(marked);
    let source = BufferSource::Memory { name: "test".into() };
    let buffer = Buffer::from_rope_with_source(source, Rope::from(text), None);
    let movement = NoopEditorMovementFactory.create();
    let mut editor = Editor::new(SharedBuffer::new(buffer), movement, WindowId::new(1));
    editor.set_selection(selection);
    editor
}

fn shown(editor: &Editor) -> String {
    plain(editor.document.buffer.read().rope.clone(), editor.document.selection())
}

#[test]
fn surrounding_selects_the_delimiters_too() {
    let mut editor = editor("#[one|]#, #(|two)#");
    assert!(editor.surround_add("(", ")", runtime()));
    assert_eq!(shown(&editor), "#[(one)|]#, #(|(two))#");
    assert!(editor.undo(runtime()));
    assert_eq!(shown(&editor), "#[one|]#, #(|two)#");
}

#[test]
fn selections_that_touch_are_surrounded_apart() {
    let mut editor = editor("#[one|]##(two|)#");
    assert!(editor.surround_add("\r\n", "\r\n", runtime()));
    assert_eq!(editor.document.buffer.read().rope.to_string(), "\r\none\r\n\r\ntwo\r\n");
    let ranges = editor.document.selection().ranges();
    assert_eq!((ranges[0].from(), ranges[0].to()), (0, 7));
    assert_eq!((ranges[1].from(), ranges[1].to()), (7, 14));
}

#[test]
fn each_selection_loses_or_changes_its_own_pair() {
    let marked = "(#[a|]#) b [#(c|)#] (d (#(e|)#))";
    let mut deleting = editor(marked);
    assert!(deleting.surround_delete(Pair::Closest, 1, runtime()));
    assert_eq!(shown(&deleting), "#[a|]# b #(c|)# (d #(e|)#)");

    let mut replacing = editor(marked);
    assert!(replacing.surround_replace(Pair::Of('('), 1, "{", "}", runtime()));
    assert_eq!(shown(&replacing), "{#[a|]#} b [#(c|)#] (d {#(e|)#})");
}

#[test]
fn nested_pairs_change_together() {
    let mut editor = editor("(#[a|]# (#(b|)#))");
    assert!(editor.surround_replace(Pair::Of('('), 1, "[", "]", runtime()));
    assert_eq!(shown(&editor), "[#[a|]# [#(b|)#]]");
}

#[test]
fn selections_in_one_pair_change_it_once() {
    let mut deleting = editor("(#[a|]# #(b|)#)");
    assert!(deleting.surround_delete(Pair::Of('('), 1, runtime()));
    assert_eq!(shown(&deleting), "#[a|]# #(b|)#");
}

#[test]
fn a_pair_that_uses_anothers_delimiter_is_left_out() {
    let mut editor = editor("\"#[a|]#\"#(b|)#\"");
    assert!(editor.surround_replace(Pair::Of('"'), 1, "(", ")", runtime()));
    assert_eq!(shown(&editor), "(#[a|]#)#(b|)#\"");
}

#[test]
fn a_selection_that_holds_the_delimiters_keeps_its_place() {
    let mut replacing = editor("a #[(b)|]# c");
    assert!(replacing.surround_replace(Pair::Of('('), 1, "[", "]", runtime()));
    assert_eq!(shown(&replacing), "a #[[b]|]# c");

    let mut deleting = editor("a #[(b)|]# c");
    assert!(deleting.surround_delete(Pair::Of('('), 1, runtime()));
    assert_eq!(shown(&deleting), "a #[b|]# c");
}

#[test]
fn nothing_changes_without_a_pair() {
    let mut editor = editor("(a) #[b|]#");
    assert_eq!(editor.surrounded_ranges(Pair::Of('('), 1), 0);
    assert!(!editor.surround_delete(Pair::Of('('), 1, runtime()));
    assert!(!editor.surround_replace(Pair::Closest, 1, "[", "]", runtime()));
    assert_eq!(shown(&editor), "(a) #[b|]#");
    assert!(!editor.undo(runtime()), "no step to undo");
}

#[test]
fn delimiters_can_be_of_several_characters() {
    let mut editor = editor("a (#[b|]#) c");
    assert!(editor.surround_replace(Pair::Of('('), 1, "<b>", "</b>", runtime()));
    assert_eq!(shown(&editor), "a <b>#[b|]#</b> c");
}

#[test]
fn the_pair_just_added_is_the_closest_to_delete() {
    let mut editor = editor("g(#[foo|]#)");
    assert!(editor.surround_add("(", ")", runtime()));
    assert!(editor.surround_delete(Pair::Closest, 1, runtime()));
    assert_eq!(shown(&editor), "g(#[foo|]#)");
}
