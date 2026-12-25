//! What Neovim cannot be asked about: several cursors, and how undo steps line up with commands.

use keydo_buffer_search::LastSearch;
use keydo_core::buffer::core::Buffer;
use keydo_core::config::EditorConfig;
use keydo_core::movement::Direction;
use keydo_core::selection::Range;
use keydo_core::selection::Selection;
use keydo_core::test::runtime::Stage;
use keydo_core::transaction::Transaction;
use keydo_core::tui::widget::editor::Editor;
use ropey::Rope;

use crate::tests::runtime;
use crate::tests::stage;
use crate::tests::stage_over;

fn stage_at(text: &str, cursors: &[usize]) -> Stage {
    let mut stage = stage(&runtime(EditorConfig::default()), text, 0).stage;
    let ranges = cursors.iter().map(|at| Range::point(*at)).collect();
    stage.act(|editor: &mut Editor, _| editor.set_selection(Selection::new(ranges, 0)));
    stage
}

fn text(stage: &mut Stage) -> String {
    stage.act(|editor: &mut Editor, _| editor.document().buffer().read().rope().to_string())
}

fn cursors(stage: &mut Stage) -> Vec<usize> {
    stage.act(|editor: &mut Editor, _| {
        editor.document().selection().iter().map(|range| range.from()).collect()
    })
}

#[test]
fn an_operator_takes_its_motion_from_every_cursor() {
    let mut stage = stage_at("one two\none two\n", &[0, 8]);

    stage.press("d w");

    assert_eq!(text(&mut stage), "two\ntwo\n");
    assert_eq!(cursors(&mut stage), [0, 4]);
}

#[test]
fn what_each_cursor_yanked_is_pasted_back_at_it() {
    let mut stage = stage_at("ab cd\nef gh\n", &[0, 6]);

    stage.press("y w $ p");

    assert_eq!(text(&mut stage), "ab cdab \nef ghef \n");
}

#[test]
fn a_change_is_typed_and_repeated_at_every_cursor() {
    let mut stage = stage_at("ab cd\nef gh\n", &[0, 6]);

    stage.press("c w x y Esc w .");

    assert_eq!(text(&mut stage), "xy xy\nxy xy\n");
}

#[test]
fn a_counted_insert_repeats_at_every_cursor() {
    let mut stage = stage_at("a\nb\n", &[0, 2]);

    stage.press("3 i x Esc");

    assert_eq!(text(&mut stage), "xxxa\nxxxb\n");
}

#[test]
fn deleting_a_line_two_cursors_share_deletes_it_once() {
    let mut stage = stage_at("ab cd\nef\n", &[0, 3]);

    stage.press("d d");

    assert_eq!(text(&mut stage), "ef\n");
    assert_eq!(cursors(&mut stage), [0]);
}

#[test]
fn one_undo_takes_back_a_command_and_all_it_typed() {
    let mut stage = stage_at("one two\n", &[0]);
    stage.press("c w a b Backspace c Enter d Esc");

    stage.press("u");
    assert_eq!(text(&mut stage), "one two\n");

    stage.press("Ctrl+r");
    assert_eq!(text(&mut stage), "ac\nd two\n");
}

#[test]
fn moving_the_cursor_while_inserting_splits_the_undo() {
    let mut stage = stage_at("one\n", &[0]);
    stage.press("i a Right b Esc");

    stage.press("u");

    assert_eq!(text(&mut stage), "aone\n");
}

#[test]
fn windows_line_endings_survive_lines_deleted_and_pasted() {
    let mut stage = stage_at("a\r\nb\r\nc\r\n", &[0]);

    stage.press("d d p");
    assert_eq!(text(&mut stage), "b\r\na\r\nc\r\n");

    stage.press("$ x");
    assert_eq!(text(&mut stage), "b\r\n\r\nc\r\n");
}

#[test]
fn a_dropped_operator_leaves_nothing_behind() {
    let mut stage = stage_at("one two\n", &[0]);

    stage.press("2 d Esc x");

    assert_eq!(text(&mut stage), "ne two\n");
}

fn line(stage: &mut Stage) -> usize {
    let cursor = cursors(stage)[0];
    text(stage)[..cursor].matches('\n').count()
}

#[test]
fn paging_moves_the_cursor_and_extends_a_visual_selection() {
    let mut stage = stage_at(&"x\n".repeat(200), &[0]);

    stage.press("Ctrl+f");
    let paged = line(&mut stage);
    assert!(paged > 10, "at line {paged}");
    stage.press("Ctrl+b");
    assert_eq!(line(&mut stage), 0);

    stage.press("V Ctrl+d d");
    let left = text(&mut stage).lines().count();
    assert!((180..195).contains(&left), "{left} lines left");
}

#[test]
fn window_motions_go_to_the_lines_in_view() {
    let mut stage = stage_at(&"x\n".repeat(200), &[0]);
    stage.press("1 0 0 G z t");

    stage.press("L");
    let bottom = line(&mut stage);
    stage.press("H");
    let top = line(&mut stage);
    stage.press("M");
    let middle = line(&mut stage);

    assert!(top < middle && middle < bottom, "{top} {middle} {bottom}");
    assert!((99..110).contains(&top), "the top is line {top}");
}

#[test]
fn row_motions_move_within_a_wrapped_line() {
    let mut config = EditorConfig::default();
    config.soft_wrap.enable = true;
    let mut stage = stage(&runtime(config), &format!("{}\nend\n", "word ".repeat(60)), 0).stage;

    stage.press("g j");
    let down = cursors(&mut stage)[0];
    assert!((1..300).contains(&down), "at {down}");
    stage.press("g k");
    assert_eq!(cursors(&mut stage), [0]);

    stage.press("j");
    assert_eq!(line(&mut stage), 1);
}

#[test]
fn a_block_is_typed_on_every_line_at_once_and_leaves_one_cursor() {
    let mut stage = stage_at("abc\ndef\nghi\n", &[1]);

    stage.press("Ctrl+v j j I x");
    assert_eq!(text(&mut stage), "axbc\ndxef\ngxhi\n");
    stage.press("Esc");
    assert_eq!(cursors(&mut stage), [1]);

    stage.press("u");
    assert_eq!(text(&mut stage), "abc\ndef\nghi\n");
    assert_eq!(cursors(&mut stage).len(), 1);
}

#[test]
fn a_block_starts_from_the_primary_cursor_alone() {
    let mut stage = stage_at("abc\ndef\n", &[0, 5]);

    stage.press("Ctrl+v l d");

    assert_eq!(text(&mut stage), "c\ndef\n");
}

#[test]
fn a_block_keeps_its_columns_past_tabs_and_wide_characters() {
    let mut stage = stage_at("\tab\n\u{6f22}\u{5b57}cd\n", &[1]);

    stage.press("Ctrl+v j d");

    assert_eq!(text(&mut stage), "\tb\n\u{6f22}\u{5b57}d\n");
}

#[test]
fn a_block_of_windows_lines_pastes_with_their_endings() {
    let mut stage = stage_at("ab\r\ncd\r\n", &[0]);

    stage.press("Ctrl+v j y j p");

    assert_eq!(text(&mut stage), "ab\r\ncad\r\n c\r\n");
}

#[test]
fn an_operator_searches_from_every_cursor() {
    let mut stage = stage_at("a1 b\nc2 b\n", &[0, 5]);

    stage.act(|editor: &mut Editor, _| {
        let search = LastSearch::new("b", Direction::Forward).expect("a search");
        search.remember(&mut editor.document().buffer().write());
    });
    stage.press("d n");

    assert_eq!(text(&mut stage), "b\nb\n");
}

/// Edits the buffer as another window or a language server would.
fn edit_outside(stage: &mut Stage, at: usize, inserted: &str) {
    stage.act(|editor: &mut Editor, ctx| {
        let edit = [(at, at, Some(inserted.into()))].into_iter();
        let change = Transaction::change(editor.document().buffer().read().rope(), edit);
        editor.apply_change(change, ctx.runtime());
    });
}

#[test]
fn typing_is_repeated_whatever_was_edited_elsewhere_meanwhile() {
    let mut stage = stage_at("one\ntwo\n", &[4]);

    stage.press("i a");
    edit_outside(&mut stage, 0, "above\n");
    stage.press("b Esc G $ .");

    assert_eq!(text(&mut stage), "above\none\nabtwabo\n");
}

#[test]
fn deleting_back_goes_by_what_the_cursor_typed_not_by_how_long_the_text_is() {
    let mut stage = stage_at("one two\nend\n", &[7]);

    stage.press("A x y");
    edit_outside(&mut stage, 10, "much longer\n");
    stage.press("Ctrl+w");

    assert!(text(&mut stage).starts_with("one two\n"), "{:?}", text(&mut stage));
}

#[test]
fn undo_after_the_history_went_elsewhere_takes_back_one_step() {
    let mut stage = stage_at("one\n", &[0]);
    stage.press("x x");
    stage.press("i");
    stage.act(|editor: &mut Editor, ctx| {
        editor.undo(ctx.runtime());
        editor.undo(ctx.runtime());
    });
    stage.press("a Esc");
    assert_eq!(text(&mut stage).len(), "aone\n".len());

    stage.press("u");

    assert_eq!(text(&mut stage), "one\n");
}

#[test]
fn redo_stops_at_an_edit_made_since_the_undo() {
    let mut stage = stage_at("one\n", &[0]);
    stage.press("c w a b Esc u");
    edit_outside(&mut stage, 3, "!");
    stage.act(|editor: &mut Editor, ctx| assert!(editor.undo(ctx.runtime())));

    stage.press("Ctrl+r");

    assert_eq!(text(&mut stage), "one!\n");
}

#[test]
fn cursors_that_change_the_same_text_change_it_once() {
    for (before, at, keys, after) in [
        ("a\nb", vec![0, 2], "d d", ""),
        ("abcdef\n", vec![0, 1], "3 r x", "xxxxef\n"),
        ("abcdef\n", vec![0, 1], "4 ~", "ABCDEf\n"),
        ("n 9\n", vec![0, 1], "Ctrl+a", "n 10\n"),
        ("one two\n", vec![4, 6], "i Ctrl+u", "o\n"),
        ("one two\n", vec![2, 3], "i Ctrl+w", " two\n"),
    ] {
        let mut stage = stage_at(before, &at);
        stage.press(keys);
        assert_eq!(text(&mut stage), after, "{keys} on {before:?} at {at:?}");
    }
}

#[test]
fn pasting_over_selections_that_touch_does_not_lose_text_around_them() {
    let mut stage = stage_at("\n\n\n", &[1, 1, 2]);

    stage.press("v p");

    assert!(text(&mut stage).contains("reg"));
}

#[test]
fn moving_while_typing_over_a_block_leaves_one_cursor() {
    let mut stage = stage_at("abc\ndef\n", &[0]);

    stage.press("Ctrl+v j I x Right");

    assert_eq!(cursors(&mut stage), [2]);
}

#[test]
fn many_lines_are_changed_in_one_pass() {
    let mut stage = stage_at(&"ab\n".repeat(20_000), &[0]);

    stage.press("Ctrl+v G d");

    assert_eq!(text(&mut stage), "b\n".repeat(20_000));
}

#[test]
fn escape_with_nothing_typed_keeps_only_the_primary_cursor() {
    let mut stage = stage_at("one two\n", &[0, 4]);

    stage.press("2 Esc d Esc / Esc");
    assert_eq!(cursors(&mut stage), [0, 4]);

    stage.press("Esc");
    assert_eq!(cursors(&mut stage), [0]);
}

#[test]
fn comment_lines_with_the_key_doubled() {
    let mut stage = stage_at("one\ntwo\n", &[0]);

    // Plain text has no comments, so only the mode says what ran.
    stage.press("g c c x");

    assert_eq!(text(&mut stage), "ne\ntwo\n");
}

#[test]
fn a_kept_column_is_the_one_drawn() {
    let mut stage = stage_at("ab\n\tcd\n\tef\n", &[5]);

    stage.press("j d d");

    assert_eq!(cursors(&mut stage), [5]);
}

#[test]
fn replacing_a_selection_goes_by_what_is_drawn_as_one_character() {
    let mut stage = stage_at("e\u{301}a\n", &[0]);

    stage.press("v l r x");

    assert_eq!(text(&mut stage), "xx\n");
}

#[test]
fn counts_apply_to_the_view() {
    let mut stage = stage_at(&"x\n".repeat(200), &[0]);

    stage.press("5 Ctrl+d");
    assert_eq!(line(&mut stage), 5);
    stage.press("3 Ctrl+u");
    assert_eq!(line(&mut stage), 2);
    stage.press("1 0 0 z t");
    assert_eq!(line(&mut stage), 99);

    stage.press("H");
    let top = line(&mut stage);
    stage.press("4 H");
    assert_eq!(line(&mut stage), top + 3);
    stage.press("Ctrl+f");
    let paged = line(&mut stage) - (top + 3);
    stage.press("g g 2 Ctrl+f");
    assert_eq!(line(&mut stage), 2 * paged);
}

#[test]
fn repeating_typing_with_a_line_break_keeps_the_text_around_it() {
    for (before, at, keys, after) in [
        ("aa bb cc dd\n", 3, "i Enter Esc w .", "aa\nbb \ncc dd\n"),
        ("aa bb cc dd\n", 3, "i Enter z Esc w .", "aa\nzbb \nzcc dd\n"),
        ("aa bb cc dd\n", 2, "a Enter Esc w .", "aa\nbb c\nc dd\n"),
        ("aa bb cc dd\n", 3, "3 i Enter Esc", "aa\n\n\nbb cc dd\n"),
        ("f{}\ng{}\n", 2, "i Enter x Esc j j $ .", "f{\n    x\n}\ng{\n    x}\n"),
        ("    foo\n    bar\n", 4, "I Enter Esc j .", "\n    foo\n    \n    bar\n"),
        ("    foo\n    bar\n", 4, "3 I Enter Esc", "\n    \n    \n    foo\n    bar\n"),
        ("aXb\ncYd\n", 1, "a Backspace X Esc j .", "aXb\ncXd\n"),
        ("one two\nabc def\n", 4, "i Enter Delete Esc j 0 w .", "one\nwo\nabc \nef\n"),
    ] {
        let mut stage = stage_at(before, &[at]);
        stage.press(keys);
        assert_eq!(text(&mut stage), after, "{keys} on {before:?} at {at}");
    }
}

#[test]
fn typing_keeps_apart_from_a_line_another_edit_puts_right_above() {
    let mut stage = stage_at("one two\n", &[4]);

    stage.press("i a");
    edit_outside(&mut stage, 0, "above\n");
    stage.press("b Esc 0 .");

    assert_eq!(text(&mut stage), "above\nabone abtwo\n");
}

#[test]
fn undoing_a_change_to_a_blocks_lines_leaves_one_cursor() {
    for keys in ["J", "S q Esc", "R q Esc", "D", "C q Esc"] {
        let mut stage = stage_at("abc\ndef\nghi\n", &[1]);
        stage.press(&format!("Ctrl+v j {keys} u"));
        assert_eq!(cursors(&mut stage).len(), 1, "{keys}");
        assert_eq!(text(&mut stage), "abc\ndef\nghi\n");
    }
}

#[test]
fn an_edit_before_the_cursor_on_its_line_is_not_typing() {
    let mut stage = stage_at("x=1 y\nz\n", &[4]);

    stage.press("3 i a");
    edit_outside(&mut stage, 1, "  ");
    stage.press("b Esc j 0 .");

    assert_eq!(text(&mut stage), "x  =1 abababy\nabababz\n");
}

#[test]
fn moving_after_typing_leaves_the_typing_to_repeat() {
    for (keys, after) in [
        ("c w n Right Right Esc j 0 .", "n two\nn two\n"),
        ("A ; Home Esc j .", "one two;\none two;\n"),
        ("x j i Esc 0 .", "ne two\none two\n"),
    ] {
        let mut stage = stage_at("one two\none two\n", &[0]);
        stage.press(keys);
        assert_eq!(text(&mut stage), after, "{keys}");
    }
}

#[test]
fn changing_a_line_between_a_split_line_ending_works() {
    let mut stage = stage_at("a\rQ\nb\n", &[2]);

    stage.press("S x Esc");

    assert!(text(&mut stage).ends_with("b\n"));
}

#[test]
fn a_movement_that_cannot_go_anywhere_leaves_the_insert_whole() {
    for (keys, after) in [
        ("3 A x Right Esc", "onexxx\nthree four\n"),
        ("A x Up y Esc u", "one\nthree four\n"),
        ("A n e w Right x Esc j .", "onenewx\nthree fournewx\n"),
    ] {
        let mut stage = stage_at("one\nthree four\n", &[0]);
        stage.press(keys);
        assert_eq!(text(&mut stage), after, "{keys}");
    }
}

#[test]
fn going_down_after_an_undo_keeps_the_column_the_undo_left() {
    let mut stage = stage_at("one\nthree four\n", &[13]);

    stage.press("k x u j");

    assert_eq!(cursors(&mut stage), [6]);
}

#[test]
fn typing_deleted_again_after_moving_is_undone_at_once() {
    for (before, keys, after) in [
        ("abc def\n", "i Right x y Backspace Backspace Esc u", "abc def\n"),
        ("abc def\n", "A ; Left Right x Backspace Esc u", "abc def;\n"),
        ("abc\ndef\n", "i Down Home Backspace Backspace Esc u", "abc\ndef\n"),
        ("abc\ndef\nghi\n", "i End Delete Delete Esc u", "abc\ndef\nghi\n"),
    ] {
        let mut stage = stage_at(before, &[1]);
        stage.press(keys);
        assert_eq!(text(&mut stage), after, "{keys}");
    }
}

#[test]
fn repeating_typing_at_a_split_line_ending_works() {
    let mut stage = stage_at("a\rQ\nb\rc\n", &[6]);

    stage.press("O Ctrl+u { Esc .");

    assert!(text(&mut stage).contains('{'));
}

#[test]
fn new_lines_in_a_comment_each_keep_its_marker() {
    let shared = runtime(EditorConfig::default());
    let configured = shared.live_config().load().runtime.clone();
    let languages = configured.languages();
    for (keys, after) in [
        ("2 o x Esc", "// aa bb\n// x\n// x\n// cc dd\n"),
        ("2 O x Esc", "// x\n// x\n// aa bb\n// cc dd\n"),
        ("o x Esc .", "// aa bb\n// x\n// x\n// cc dd\n"),
        ("o Enter x Esc .", "// aa bb\n//\n// x\n//\n// x\n// cc dd\n"),
        ("2 o Enter x Esc", "// aa bb\n//\n// x\n//\n// x\n// cc dd\n"),
        ("3 i Enter Esc", "//\n//\n//\n// aa bb\n// cc dd\n"),
    ] {
        let buffer = Buffer::builder().from_rope("shown", Rope::from("// aa bb\n// cc dd\n"));
        let rust = languages.language_for_name("rust").expect("rust");
        let buffer = buffer.with_language(rust).with_languages(languages).build();
        let mut stage = stage_over(&shared, buffer.expect("a buffer"), 3).stage;
        stage.press(keys);
        let shown = text(&mut stage);
        let trimmed: String = shown.lines().map(|line| format!("{}\n", line.trim_end())).collect();
        assert_eq!(trimmed, after, "{keys}");
    }
}
