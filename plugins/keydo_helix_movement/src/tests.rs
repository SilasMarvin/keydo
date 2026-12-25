use std::sync::Arc;

use keydo_core::buffer::core::Buffer;
use keydo_core::config::EditorConfig;
use keydo_core::context::EngineEnv;
use keydo_core::keymap::KeymapRegistry;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::selection::Range;
use keydo_core::test::engine;
use keydo_core::test::engine::NoopDispatchSink;
use keydo_core::test::engine::Plugged;
use keydo_core::test::engine::Recorder;
use keydo_core::test::engine::Stage;
use keydo_core::test::skip_without_grammar;
use ropey::Rope;

use super::*;
use crate::last_insert::finish_insert;

fn normalized(text: &str, selection: Selection, mode: &'static str) -> Selection {
    let rope = Rope::from_str(text);
    HelixMovement::default().normalize_selection(selection, rope.slice(..), &ModeId::new(mode))
}

#[test]
fn normal_and_select_mode_widen_a_bare_cursor_onto_its_grapheme() {
    for mode in [EditorNormal::ID, EditorSelect::ID] {
        assert_eq!(
            normalized("hello", Selection::point(1), mode).primary(),
            Range::new(1, 2),
            "{mode} draws a block cursor, so the block is what is selected",
        );
    }
}

#[test]
fn insert_mode_leaves_the_caret_a_point() {
    // Insert-mode editing inserts at a position rather than replacing a range.
    assert_eq!(
        normalized("hello", Selection::point(1), EditorInsert::ID).primary(),
        Range::point(1),
    );
}

#[test]
fn normalizing_leaves_a_real_selection_and_the_end_of_the_buffer_alone() {
    assert_eq!(
        normalized("hello", Selection::single(1, 4), EditorNormal::ID).primary(),
        Range::new(1, 4),
    );
    assert_eq!(
        normalized("hello", Selection::point(5), EditorNormal::ID).primary(),
        Range::point(5),
    );
}

fn stage(text: &str) -> Stage {
    let buffer = Buffer::builder().from_rope("shown", Rope::from(text)).build();
    stage_of(buffer.expect("a buffer"))
}

fn environment() -> EngineEnv {
    let mut keymaps = KeymapRegistry::new();
    install_default_keymap(engine::default_keys::<HelixMovementPlugin>(&mut keymaps));
    engine::env_with_movement(EditorConfig::default(), Arc::new(HelixMovementFactory), keymaps)
}

fn stage_of(buffer: Buffer) -> Stage {
    Stage::new(environment(), buffer, Arc::new(NoopDispatchSink))
}

/// The text and the part of it selected.
fn shown(stage: &mut Stage) -> (String, String) {
    stage.act(|editor: &mut Editor, _| {
        let text = editor.document().buffer().read().rope().to_string();
        let range = editor.document().selection().primary();
        let selected = text.chars().skip(range.from()).take(range.len()).collect();
        (text, selected)
    })
}

/// The text selected after pressing `keys` at the start of `text`.
fn selected_after(text: &str, keys: &str) -> String {
    let mut stage = stage(text);
    stage.press(keys);
    shown(&mut stage).1
}

fn text_after(text: &str, keys: &str) -> String {
    let mut stage = stage(text);
    stage.press(keys);
    shown(&mut stage).0
}

/// The text after each of `steps`, with the plugin hearing of mode changes as in the server.
fn texts_after(text: &str, steps: &[&str]) -> Vec<String> {
    let mut env = environment();
    let mut helix = Plugged::new(HelixMovementPlugin, &mut env);
    let sent = Arc::new(Recorder::default());
    let buffer = Buffer::builder().from_rope("shown", Rope::from(text)).build();
    let mut stage = Stage::new(env, buffer.expect("a buffer"), sent.clone());
    stage.settle();
    let press = |keys: &&str| {
        stage.press(keys);
        for change in sent.take_events::<ModeChanged>() {
            stage.deliver::<ModeChanged, _>(&mut helix, change);
        }
        if !sent.take_actions_of::<FinishInsert>().is_empty() {
            stage.act(finish_insert);
        }
        shown(&mut stage).0
    };
    steps.iter().map(press).collect()
}

#[test]
fn the_last_insert_is_repeated_with_the_key_that_started_it() {
    for (text, steps, expected) in [
        ("ab ab", &["i x y Esc", "w w ."][..], "xyab xyab"),
        ("ab ab", &["i x y Esc", "."], "xyxyab ab"),
        ("\n\n", &["i a b Left c Esc", "j 2 ."], "acb\nacacbb\n"),
        ("one two", &["e a x Esc", "e ."], "onex twox"),
        ("ab\ncd\n", &["A x Esc", "j ."], "abx\ncdx\n"),
        ("ab\ncd\n", &["l I x Esc", "j ."], "xab\nxcd\n"),
        ("ab\n", &["o x Esc", "."], "ab\nx\nx\n"),
        ("ab\n", &["O x Esc", "."], "x\nx\nab\n"),
        ("one two", &["e c x Esc", "w w ."], "x x"),
        ("ab\n", &["2 o x Esc", "g g ,  ."], "ab\nx\nx\nx\n"),
        ("ab\n", &["i x Enter y Esc", "."], "x\nyx\nyab\n"),
        ("ab", &["A x y Backspace Esc", "."], "abxx"),
    ] {
        let texts = texts_after(text, steps);
        assert_eq!(texts.last().map(String::as_str), Some(expected), "{steps:?}");
    }
}

#[test]
fn only_inserts_are_repeated() {
    assert_eq!(texts_after("abcd", &["."]), ["abcd"]);
    assert_eq!(texts_after("abcd", &["A x Esc", "g h d", "."]), ["abcdx", "bcdx", "bcdxx"]);
    assert_eq!(texts_after("abcd", &["A x Esc", "i Esc", "."]), ["abcdx"; 3]);
}

#[test]
fn a_count_repeats_the_insert_that_many_times() {
    assert_eq!(texts_after("ab", &["A x Esc", "3 .", "u"]), ["abx", "abxxxx", "abx"]);
    assert_eq!(texts_after("abc", &["a x y Esc", "3 ."])[1], "axyxyxyxybc");
    let changed = texts_after("one two three four", &["e c x Esc", "w w 3 ."]);
    assert_eq!(changed[1], "x two xxxur");
    // Each time leaves insert mode, which empties the last line.
    let opened = texts_after("  a\n", &["o Enter x Enter Esc", "g g 2 ."]);
    let one_by_one = texts_after("  a\n", &["o Enter x Enter Esc", "g g .", "."]);
    assert_eq!(opened[1], one_by_one[2]);
}

#[test]
fn an_insert_repeated_is_undone_at_once() {
    let steps = ["e c x Enter y Esc", "w w .", "u"];
    let texts = texts_after("one two", &steps);
    assert_eq!(texts[2], texts[0]);
    assert_ne!(texts[1], texts[0]);
}

#[test]
fn an_insert_is_repeated_at_every_selection() {
    assert_eq!(texts_after("ab\nab\n", &["i x Esc", "g h C ."])[1], "xxab\nxab\n");
}

#[test]
fn repeating_an_insert_leaves_select_mode() {
    let mut stage = stage("one two");
    stage.press("e c x Esc");
    stage.act(finish_insert);
    stage.press("w w v .");
    assert_eq!(shown(&mut stage).0, "x x");
    assert_eq!(stage.act(|_: &mut Editor, ctx| ctx.mode()), ModeId::of::<EditorNormal>());
}

#[test]
fn typing_after_moving_away_is_repeated_on_its_own() {
    let texts = texts_after("ab\ncd\n", &["A x Down y Esc", "g g ."]);
    assert_eq!(texts, ["abx\ncdy\n", "yabx\ncdy\n"]);
}

#[test]
fn a_counted_replace_stops_at_the_next_cursor() {
    assert_eq!(text_after("abc\nabc", "C 3 r z"), "zzz\nzzz");
    assert_eq!(text_after("ab\nabcdef", "C 5 r z"), "zzzzzzzzf");
}

#[test]
fn a_count_selects_that_many_lines() {
    let text = "one\ntwo\nthree\nfour\nfive\n";

    assert_eq!(selected_after(text, "x"), "one\n");
    assert_eq!(selected_after(text, "3 x"), "one\ntwo\nthree\n");
    assert_eq!(selected_after(text, "x 2 x"), "one\ntwo\nthree\n");
    assert_eq!(selected_after(text, "v 3 x"), "one\ntwo\nthree\n");
    assert_eq!(selected_after(text, "9 x"), text);
}

#[test]
fn a_blank_line_added_below_leaves_the_cursor() {
    assert_eq!(text_after("\n\nb", "] Space i x"), "x\n\n\nb");
    assert_eq!(text_after("a\nb", "g l l ] Space i x"), "ax\n\nb");
    assert_eq!(selected_after("a\nb", "x ] Space"), "a\n");
}

#[test]
fn the_last_edit_is_returned_to() {
    let text = "one\ntwo\nthree\nfour\n";
    let cursor = |keys: &str| {
        let mut stage = stage(text);
        stage.press(keys);
        stage.act(|editor: &mut Editor, _| {
            let buffer = editor.document().buffer().read();
            let text = buffer.rope().slice(..);
            let cursor = editor.document().selection().primary().cursor(text);
            let line = text.char_to_line(cursor);
            (line, cursor - text.line_to_char(line))
        })
    };

    assert_eq!(cursor("j l d g e g ."), (1, 1));
    assert_eq!(cursor("j l d g g x d g e g ."), (0, 0), "the latest of two");
    assert_eq!(cursor("j l d g g x d u g e g ."), (1, 0), "after what undo put back");
    assert_eq!(cursor("j j g ."), (2, 0), "nothing edited");
    assert_eq!(selected_after(text, "j x d g g v g ."), "one\nt");
}

#[test]
fn the_last_edit_of_several_cursors_is_the_primary_ones() {
    let line = |keys: &str| {
        let mut stage = stage("aaaaaaaaaaaaaa\nbbbbbbbbbbbbbb\n");
        stage.press(keys);
        stage.act(|editor: &mut Editor, _| {
            let buffer = editor.document().buffer().read();
            editor.document().selection().primary().cursor_line(buffer.rope().slice(..))
        })
    };

    assert_eq!(line("C o Esc g g g ."), 3);
    assert_eq!(line("C o Esc u g g g ."), 1, "where undo took its line from");
    assert_eq!(line("C o Esc u U g g g ."), 3);
    assert_eq!(line("j g l Alt+C > g g g ."), 0, "a change away from its cursor");
    assert_eq!(line("j g l Alt+C > u g e g ."), 0);
}

#[test]
fn match_mode_selects_the_object_the_next_key_names() {
    let text = "call(one two, [three]) end\n\nnext\n";

    assert_eq!(selected_after(text, "f o m i w"), "one");
    assert_eq!(selected_after(text, "f o m a w"), "one ");
    assert_eq!(selected_after(text, "f o m i W"), "call(one");
    assert_eq!(selected_after(text, "f o m i ("), "one two, [three]");
    assert_eq!(selected_after(text, "f o m a )"), "(one two, [three])");
    assert_eq!(selected_after(text, "f h ; m i m"), "three");
    assert_eq!(selected_after(text, "f h ; 2 m i m"), "one two, [three]");
    assert_eq!(selected_after(text, "m i p"), "call(one two, [three]) end\n");
    assert_eq!(selected_after(text, "m a p"), "call(one two, [three]) end\n\n");
}

#[test]
fn an_object_replaces_the_selection_in_select_mode() {
    assert_eq!(selected_after("one two three", "v w l m i w"), "two");
}

#[test]
fn a_key_that_names_no_object_leaves_the_selection_and_ends_the_wait() {
    let text = "one two";
    assert_eq!(selected_after(text, "e m i Esc"), "one");
    assert_eq!(selected_after(text, "e m i z"), "one");
    assert_eq!(selected_after(text, "e m i z ;"), "e");
}

#[test]
fn match_mode_adds_replaces_and_deletes_surrounding_pairs() {
    assert_eq!(text_after("one two", "e m s ("), "(one) two");
    assert_eq!(text_after("one two", "e m s *"), "*one* two");
    assert_eq!(text_after("one two", "e m s Enter"), "\none\n two");
    assert_eq!(text_after("(one) two", "l m r ( ["), "[one] two");
    assert_eq!(text_after("(one) two", "l m r m }"), "{one} two");
    assert_eq!(text_after("([one]) two", "f o ; 2 m d m"), "[one] two");
    assert_eq!(text_after("(one) two", "l m d )"), "one two");
}

#[test]
fn replacing_a_pair_that_is_not_there_gives_the_next_key_back() {
    assert_eq!(text_after("one", "m r ( d"), "ne");
    assert_eq!(text_after("(one)", "l m r ( Esc d"), "(ne)");
}

#[test]
fn a_pair_that_is_not_there_is_reported() {
    let mut keymaps = KeymapRegistry::new();
    install_default_keymap(engine::default_keys::<HelixMovementPlugin>(&mut keymaps));
    let env =
        engine::env_with_movement(EditorConfig::default(), Arc::new(HelixMovementFactory), keymaps);
    let sent = Arc::new(Recorder::default());
    let buffer = Buffer::builder().from_rope("shown", Rope::from("one (two)")).build();
    let mut stage = Stage::new(env, buffer.expect("a buffer"), sent.clone());

    stage.press("m d (");
    let none = Notification::warning("No surrounding pair found");
    assert_eq!(sent.take_events::<UserNotification>(), [none]);

    stage.act(|editor: &mut Editor, _| {
        let ranges = [Range::new(0, 1), Range::new(5, 6)].into_iter().collect();
        editor.set_selection(Selection::new(ranges, 0));
    });
    stage.press("m d (");
    let some = Notification::warning("No surrounding pair found for 1 of 2 selections");
    assert_eq!(sent.take_events::<UserNotification>(), [some]);
    assert_eq!(shown(&mut stage).0, "one two");
}

#[test]
fn editing_a_surrounding_pair_leaves_select_mode() {
    for keys in ["v m s (", "v m d (", "v m r ( ["] {
        let mut stage = stage("(one)");
        stage.press("l");
        stage.press(keys);
        let mode = stage.act(|_: &mut Editor, ctx| ctx.mode());
        assert_eq!(mode, ModeId::of::<EditorNormal>(), "{keys}");
    }
}

/// The heading and keys a menu would show after pressing `keys`, then its title for the rest.
fn menu_after(keys: &str) -> Option<(String, Vec<String>)> {
    let mut stage = stage("(one) two");
    stage.press(keys);
    stage.read_only(|ctx| {
        let menu = ctx.key_continuations()?;
        let typed: Vec<String> = menu.typed.iter().map(ToString::to_string).collect();
        let heading = format!("{} > {}", typed.join(" "), menu.title.unwrap_or_default());
        let keys = menu.keys.iter().map(|key| key.chord.to_string());
        Some((heading, keys.chain(menu.other.map(|title| title.to_string())).collect()))
    })
}

#[test]
fn an_action_that_takes_the_next_key_lists_its_choices() {
    for (keys, heading, choices) in [
        (
            "m i",
            "m i > Select Inside Text Object",
            "w W p f t a c T e x m ( [ { < \" ' ` Other Delimiter",
        ),
        (
            "v m a",
            "m a > Select Around Text Object",
            "w W p f t a c T e x m ( [ { < \" ' ` Other Delimiter",
        ),
        ("m s", "m s > Surround Selection", "( [ { < \" ' ` Enter Other Character"),
        ("m d", "m d > Delete Surrounding Pair", "m ( [ { < \" ' ` Other Character"),
        ("l m r", "m r > Replace Surrounding Pair", "m ( [ { < \" ' ` Other Character"),
        ("l m r (", "m r ( > Replace Surrounding Pair", "( [ { < \" ' ` Other Character"),
    ] {
        let (shown, listed) = menu_after(keys).unwrap_or_else(|| panic!("{keys} lists none"));
        assert_eq!((shown.as_str(), listed.join(" ").as_str()), (heading, choices), "{keys}");
    }
    for keys in ["m i w", "m i Esc", "l m r ( [", "f", "r"] {
        assert_eq!(menu_after(keys), None, "{keys}");
    }
}

#[test]
fn an_action_keeps_its_count_and_keys_while_it_waits() {
    let pending_after = |keys| {
        let mut stage = stage("(one) two");
        stage.press(keys);
        stage.read_only(|ctx| ctx.pending_keys().to_string())
    };
    assert_eq!(pending_after("3 f"), "3f");
    assert_eq!(pending_after("l 1 m r ("), "1mr(");
    assert_eq!(pending_after("3 f o"), "");
    assert_eq!(selected_after("a b a b a b", "2 f b ;"), "b");
    assert_eq!(text_after("((one))", "3 l 2 m r ( ["), "[(one)]");
}

#[test]
fn comments_are_toggled_in_the_buffers_language() {
    let runtime = stage("").env().live_config().load().runtime.clone();
    let languages = runtime.languages();
    let rust = languages.language_for_name("rust").expect("a built-in language");
    for (keys, expected) in
        [("Ctrl+c", "// let a;"), ("v e Ctrl+c", "// let a;"), ("Ctrl+c Ctrl+c", "let a;")]
    {
        let buffer = Buffer::builder().from_rope("shown", Rope::from("let a;"));
        let buffer = buffer.with_language(rust).with_languages(languages).build();
        let mut stage = stage_of(buffer.expect("a buffer"));
        stage.press(keys);
        assert_eq!(shown(&mut stage).0, expected, "{keys}");
    }
}

const RUST: &str = "struct S;\n\nfn a(b: u8) { c(1, 2) }\n\nfn d() {}\n";

/// A stage showing [`RUST`], or `None` when its grammar isn't built.
fn rust_stage(sent: Arc<Recorder>) -> Option<Stage> {
    rust_stage_of(RUST, sent)
}

fn rust_stage_of(text: &str, sent: Arc<Recorder>) -> Option<Stage> {
    let mut keymaps = KeymapRegistry::new();
    install_default_keymap(engine::default_keys::<HelixMovementPlugin>(&mut keymaps));
    let env =
        engine::env_with_movement(EditorConfig::default(), Arc::new(HelixMovementFactory), keymaps);
    let runtime = env.live_config().load().runtime.clone();
    let languages = runtime.languages();
    let rust = languages.language_for_name("rust").expect("a built-in language");
    let buffer = Buffer::builder().from_rope("shown", Rope::from(text));
    let buffer = buffer.with_language(rust).with_languages(languages).build();
    let buffer = buffer.expect("a buffer");
    if buffer.syntax().is_none() {
        skip_without_grammar("rust");
        return None;
    }
    Some(Stage::new(env, buffer, sent))
}

#[test]
fn the_last_motion_is_repeated_with_its_count() {
    for (text, keys, expected) in [
        ("a.b.c.d.e", "Alt+.", "a"),
        ("a.b.c.d.e", "f . Alt+.", ".b."),
        ("a.b.c.d.e", "f . 2 Alt+.", ".c."),
        ("a.b.c.d.e", "2 f . Alt+.", ".c.d."),
        ("a.b.c.d.e", "f . w Alt+.", "b."),
        ("a.b.c.d.e", "f . 9 Alt+.", ".d."),
        ("a.b.c.d.e", "g l F . Alt+.", ".d."),
        ("a.b.c.d.e", "t . Alt+.", "b.c"),
        ("a.b.c.d.e", "g l T . Alt+.", "c.d"),
        ("a.b.c.d.e", "f . c z Esc . Alt+.", "b."),
        ("a.b.c.d.e", "f . v Alt+.", "a.b."),
        ("a.b.c.d.e", "v f . Esc Alt+.", ".b."),
        ("a\n\nb\n\nc\n\nd", "] p Alt+.", "b\n\n"),
        ("a\n\nb\n\nc\n\nd", "] p v Alt+.", "a\n\nb\n\n"),
        ("(a) (b)", "l m i ( g l h Alt+.", "b"),
    ] {
        assert_eq!(selected_after(text, keys), expected, "{keys}");
    }
}

#[test]
fn the_last_syntax_motion_is_repeated() {
    for (keys, expected) in [
        ("] f Alt+.", "fn d() {}"),
        ("] f v Alt+.", "fn a(b: u8) { c(1, 2) }\n\nfn d() {}"),
        ("] a 2 Alt+.", "2"),
        ("2 ] a Alt+o Alt+.", "c(1, 2)"),
        ("2 ] a Alt+o Alt+. Alt+i Alt+.", "1,"),
    ] {
        let Some(mut stage) = rust_stage(Arc::default()) else { return };
        stage.press(keys);
        assert_eq!(shown(&mut stage).1, expected, "{keys}");
    }
}

#[test]
fn a_motion_that_goes_nowhere_is_repeated_once() {
    let sent = Arc::new(Recorder::default());
    let Some(mut stage) = rust_stage(sent.clone()) else { return };
    stage.press("] x");
    sent.take_events::<UserNotification>();

    stage.press("9 Alt+.");

    assert_eq!(sent.take_events::<UserNotification>().len(), 1);
}

#[test]
fn syntax_objects_are_selected_and_moved_between() {
    for (keys, expected) in [
        ("] f", "fn a(b: u8) { c(1, 2) }"),
        ("2 ] f", "fn d() {}"),
        ("2 ] f [ f", "fn a(b: u8) { c(1, 2) }"),
        ("] f m i f", "{ c(1, 2) }"),
        ("] a", "b: u8"),
        ("2 ] a", "1,"),
        ("2 ] a h m i a", "1"),
        ("] f v ] f", "fn a(b: u8) { c(1, 2) }\n\nfn d() {}"),
        ("] f v 2 ] a", "fn a(b: u8) { c(1, 2) }"),
        ("2 ] f ; v [ f", "fn a(b: u8) { c(1, 2) }\n\nfn d() {}"),
        ("2 ] f Ctrl+o", "s"),
    ] {
        let Some(mut stage) = rust_stage(Arc::default()) else { return };
        stage.press(keys);
        assert_eq!(shown(&mut stage).1, expected, "{keys}");
    }
}

#[test]
fn matching_a_bracket_passes_over_one_in_a_string() {
    for (keys, from, to) in [("1 0 l m m", 14, 15), ("1 0 l v m m", 10, 15)] {
        let Some(mut stage) = rust_stage_of("fn f() { g(\")\") }", Arc::default()) else {
            return;
        };
        stage.press(keys);
        let range = stage.act(|editor: &mut Editor, _| editor.document().selection().primary());
        assert_eq!((range.from(), range.to()), (from, to), "{keys}");
    }
}

#[test]
fn objects_the_language_does_not_mark_are_reported() {
    let sent = Arc::new(Recorder::default());
    let Some(mut stage) = rust_stage(Arc::clone(&sent)) else { return };
    for (keys, unmarked) in
        [("m i x", "the inside of elements"), ("m a x", "elements"), ("] x", "elements")]
    {
        stage.press(keys);
        assert_eq!(shown(&mut stage).1, "s");
        let message = format!("This language's queries don't mark {unmarked}");
        assert_eq!(sent.take_events::<UserNotification>(), [Notification::info(message)]);
    }
    stage.press("m i f");
    let sent = sent.take_events::<UserNotification>();
    assert!(sent.is_empty(), "Rust marks functions, though none is at the cursor: {sent:?}");
}

#[test]
fn the_primary_selection_rotates_around_the_ends_and_can_be_removed() {
    let text = "ab\ncd\nef";
    for (keys, expected) in [
        ("2 C , r x", "ab\ncd\nxf"),
        ("2 C ) , r x", "xb\ncd\nef"),
        ("2 C ) ( , r x", "ab\ncd\nxf"),
        ("2 C ( , r x", "ab\nxd\nef"),
        ("2 C Alt+, r x", "xb\nxd\nef"),
        ("Alt+, r x", "xb\ncd\nef"),
    ] {
        assert_eq!(text_after(text, keys), expected, "{keys}");
    }
}

#[test]
fn trimming_only_whitespace_leaves_the_cursor() {
    assert_eq!(text_after("a  b", "l v l _ r x"), "a xb");
    assert_eq!(text_after("a  b", "v 2 l _ r x"), "x  b");
}

#[test]
fn a_cursor_is_added_on_the_next_or_previous_line() {
    assert_eq!(text_after("ab\nab\nab\nab", "l 2 C d"), "a\na\na\nab");
    assert_eq!(text_after("ab\nab\nab", "G Alt+C d"), "ab\nb\nb");
    assert_eq!(text_after("ab\nab", "v C d"), "b\nb");
}

/// Every default binding parses (`KeySequence`'s `From<&str>` panics on
/// a malformed chord) and no two bindings in the same scope claim the
/// same key sequence.
#[test]
fn default_keymap_installs_without_conflicts() {
    let mut keymaps = KeymapRegistry::new();
    install_default_keymap(engine::default_keys::<HelixMovementPlugin>(&mut keymaps));

    let layer = &keymaps.layers()[0];
    assert!(!layer.bindings().is_empty());

    let mut seen = std::collections::HashSet::new();
    for binding in layer.bindings() {
        assert!(
            seen.insert((binding.scope, format!("{:?}", binding.sequence))),
            "duplicate binding for {:?} in {:?}",
            binding.sequence,
            binding.scope,
        );
    }
}
