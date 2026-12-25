use super::*;
use crate::test_stage::edit;
use crate::test_stage::shown;
use crate::test_stage::stage;

/// Asserts what `change` makes of `before`, both with their selections marked.
#[track_caller]
fn check(before: &str, after: &str, change: impl FnOnce(&mut Editor, &GlobalRuntime)) {
    let mut stage = stage(before);
    edit(&mut stage, |editor, runtime| {
        change(editor, runtime);
        true
    });
    assert_eq!(shown(&mut stage), after, "{before}");
}

#[test]
fn every_character_selected_is_replaced() {
    for (before, after) in [
        ("h#[e|]#llo", "h#[x|]#llo"),
        ("#[hello|]# world", "#[xxxxx|]# world"),
        ("#[|hello]# world", "#[|xxxxx]# world"),
        ("#[abcde|]#12345#(fghij|)#", "#[xxxxx|]#12345#(xxxxx|)#"),
    ] {
        check(before, after, |editor, runtime| replace_with_char(editor, 'x', 1, runtime));
    }
}

#[test]
fn a_count_replaces_that_many_characters_from_the_start_of_a_range() {
    check("#[|]#hello", "#[|]#xxxlo", |editor, runtime| {
        replace_with_char(editor, 'x', 3, runtime);
    });
    check("a#[|]#bc", "a#[|]#xxxxx", |editor, runtime| {
        replace_with_char(editor, 'x', 5, runtime);
    });
    let mut covering = stage("#[h|]#ello");
    covering.act(|editor: &mut Editor, ctx| replace_with_char(editor, 'x', 3, ctx.runtime()));
    let text =
        covering.act(|editor: &mut Editor, _| editor.document().buffer().read().rope().to_string());
    assert_eq!(text, "xxxlo");
}

#[test]
fn the_case_of_what_is_selected_is_changed() {
    use CaseTransform::*;
    for (kind, before, after) in [
        (Toggle, "#[Hello|]#, World!", "#[hELLO|]#, World!"),
        (Upper, "#[Hello|]#, World!", "#[HELLO|]#, World!"),
        (Lower, "#[HELLO|]#, World!", "#[hello|]#, World!"),
        (Toggle, "he#[|]#llo", "he#[|]#llo"),
        (Upper, "#[stra\u{df}e|]#", "#[STRASSE|]#"),
        (Upper, "#[abcde|]#12345#(FGhij|)#", "#[ABCDE|]#12345#(FGHIJ|)#"),
    ] {
        check(before, after, |editor, runtime| change_case(editor, kind, runtime));
    }
}

#[test]
fn a_blank_line_is_added_for_each_cursor_and_none_moves() {
    for (before, after) in [
        ("he#[|]#llo\nworld", "he#[|]#llo\n\nworld"),
        ("h#[|]#el#(|)#lo\nworld", "h#[|]#el#(|)#lo\n\n\nworld"),
        ("hello\nw#[|]#orld", "hello\nw#[|]#orld\n"),
    ] {
        check(before, after, insert_newline_below);
    }
    check("hello\nw#[|]#orld", "hello\n\nw#[|]#orld", insert_newline_above);
    check("he#[|]#llo", "\nhe#[|]#llo", insert_newline_above);
}

#[test]
fn a_blank_line_ends_as_the_buffers_lines_do() {
    check("#[|]#a\r\nb\r\n", "#[|]#a\r\n\r\nb\r\n", insert_newline_below);
    check("a\r\nb#[|]#\r\n", "a\r\n\r\nb#[|]#\r\n", insert_newline_above);
}

#[test]
fn numbers_selected_are_added_to_and_stay_selected() {
    for (amount, before, after) in [
        (1, "count = #[42|]#", "count = #[43|]#"),
        (-3, "count = #[42|]#", "count = #[39|]#"),
        (0, "n = #[5|]#", "n = #[5|]#"),
        (1, "\u{e9} = #[5|]#", "\u{e9} = #[6|]#"),
        (1, "mask = #[0x00ff|]#", "mask = #[0x0100|]#"),
        (1, "#[0xff|]#", "#[0x100|]#"),
        (-5, "#[0x0001|]#", "#[0x0000|]#"),
        (1, "#[10|]# -- #(abc|)#", "#[11|]# -- #(abc|)#"),
        (10, "#[1|]#, #(2|)#, #(3|)#", "#[11|]#, #(12|)#, #(13|)#"),
        (-1, "#[10|]#, #(a|)#, #(10|)#", "#[9|]#, #(a|)#, #(9|)#"),
    ] {
        let mut stage = stage(before);
        let changed = edit(&mut stage, |editor, runtime| increment_number(editor, amount, runtime));
        assert!(changed, "{before}");
        assert_eq!(shown(&mut stage), after, "{before}");
    }
}

#[test]
fn nothing_changes_without_a_number() {
    for marked in ["#[hello|]# world", "n = 5#[|]#", "#[hello|]# #(world|)#"] {
        let mut stage = stage(marked);
        assert!(!edit(&mut stage, |editor, runtime| increment_number(editor, 1, runtime)));
        assert_eq!(shown(&mut stage), marked);
        assert!(!edit(&mut stage, |editor, runtime| editor.undo(runtime)), "no step to undo");
    }
}
