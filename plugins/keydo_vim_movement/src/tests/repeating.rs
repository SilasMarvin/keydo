//! `.` where Neovim cannot be asked: several cursors, undo, and what other plugins put in.

use std::sync::Arc;

use keydo_core::buffer::core::Buffer;
use keydo_core::config::EditorConfig;
use keydo_core::mode::ModeId;
use keydo_core::selection::Range;
use keydo_core::selection::Selection;
use keydo_core::test::runtime::Plugged;
use keydo_core::test::runtime::Recorder;
use keydo_core::test::runtime::Stage;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::window::ModeChanged;
use keydo_snippet::Snippet;
use keydo_snippet::session;
use keydo_snippet::session::Indenting;
use keydo_unicode_input::UnicodeInputPlugin;

use crate::EditorNormal;
use crate::VimMovementPlugin;
use crate::actions::FinishInsert;
use crate::edit::session::finish_insert;
use crate::tests::Recorded;
use crate::tests::press;
use crate::tests::runtime;
use crate::tests::stage;

fn stage_at(text: &str, cursors: &[usize]) -> Recorded {
    let mut stage = stage(&runtime(EditorConfig::default()), text, 0);
    select(&mut stage, cursors);
    stage
}

fn select(stage: &mut Recorded, cursors: &[usize]) {
    let ranges = cursors.iter().map(|at| Range::point(*at)).collect();
    stage.stage.act(|editor: &mut Editor, _| editor.set_selection(Selection::new(ranges, 0)));
}

fn text(stage: &mut Stage) -> String {
    stage.act(|editor: &mut Editor, _| editor.document().buffer().read().rope().to_string())
}

#[test]
fn a_change_is_repeated_at_every_cursor() {
    let mut stage = stage_at("ab cd\nef gh\nij kl\n", &[0]);

    press(&mut stage, "c w x y Esc");
    select(&mut stage, &[6, 12]);
    press(&mut stage, ".");

    assert_eq!(text(&mut stage.stage), "xy cd\nxy gh\nxy kl\n");
}

#[test]
fn one_undo_takes_back_one_repeat() {
    for (keys, count) in [("c w x Enter y Esc", "."), ("o x Ctrl+w z Esc", "3 ."), ("d w", "2 .")] {
        let mut stage = stage_at("ab cd ef gh\n", &[0]);

        press(&mut stage, keys);
        let once = text(&mut stage.stage);
        press(&mut stage, count);
        let twice = text(&mut stage.stage);
        assert_ne!(twice, once, "{keys}");
        press(&mut stage, "u");
        assert_eq!(text(&mut stage.stage), once, "{keys}");
        press(&mut stage, "Ctrl+r");
        assert_eq!(text(&mut stage.stage), twice, "{keys}");
    }
}

#[test]
fn repeating_leaves_the_editor_in_normal_mode() {
    let mut stage = stage_at("ab cd\n", &[0]);

    press(&mut stage, "c w x Esc w .");

    let mode = stage.stage.act(|_: &mut Editor, ctx| ctx.mode());
    assert_eq!(mode, ModeId::of::<EditorNormal>());
}

#[test]
fn a_change_undone_is_still_repeated() {
    let mut stage = stage_at("ab cd\n", &[0]);

    press(&mut stage, "x u .");

    assert_eq!(text(&mut stage.stage), "b cd\n");
}

/// The text of an empty Lean file after `keys`, which insert a symbol, and after `.`.
fn with_symbols(keys: &str) -> [String; 2] {
    let mut env = runtime(EditorConfig::default());
    let mut vim = Plugged::new(VimMovementPlugin, &mut env);
    let mut unicode = Plugged::new(UnicodeInputPlugin::new(), &mut env);
    let configured = env.live_config().load();
    let languages = configured.runtime.languages();
    let lean = languages.language_for_name("lean").expect("a built-in language");
    let buffer = Buffer::builder().from_rope("shown", "\n".into());
    let buffer = buffer.with_language(lean).with_languages(languages).build().expect("a buffer");
    let sent = Arc::new(Recorder::default());
    let mut stage = Stage::new(env, buffer, sent.clone());

    for key in keys.split(' ') {
        stage.press(key);
        // As the runner does, every event goes out before an action one of them led to.
        for change in sent.take_events::<ModeChanged>() {
            stage.deliver::<ModeChanged, _>(&mut vim, change);
            stage.deliver::<ModeChanged, _>(&mut unicode, change);
        }
        for event in sent.take() {
            stage.deliver_event(&mut unicode, event);
        }
        if !sent.take_actions_of::<FinishInsert>().is_empty() {
            stage.act(finish_insert);
        }
    }
    let once = text(&mut stage);
    stage.press(".");
    [once, text(&mut stage)]
}

#[test]
fn a_symbol_put_in_as_insert_mode_ends_is_repeated() {
    assert_eq!(with_symbols("i \\ s i g m a Esc"), ["σ\n", "σσ\n"]);
}

#[test]
fn a_count_copies_what_was_typed_before_a_symbol_replaces_it() {
    assert_eq!(with_symbols("2 i \\ s i g m a Esc"), ["σ\\sigma\n", "σ\\sigm\\sigma\\sigmaa\n"]);
}

#[test]
fn a_snippet_is_repeated_as_the_text_it_came_to() {
    let mut stage = stage_at("\n", &[0]);

    press(&mut stage, "i");
    let snippet = Snippet::parse("f(${1:a}, ${2:b})$0");
    stage.stage.act(|editor: &mut Editor, ctx| {
        let change = vec![(0, 0, None)];
        assert!(session::insert(editor, change, 0, &snippet, Indenting::Adjusted, ctx));
    });
    press(&mut stage, "x");
    // As Tab does, which the stage cannot run.
    let to_tabstop = |stage: &mut Recorded, from, to| {
        stage.stage.act(|editor: &mut Editor, _| {
            editor.select_to_replace(Selection::single(from, to));
        });
    };
    to_tabstop(&mut stage, 5, 6);
    press(&mut stage, "y");
    to_tabstop(&mut stage, 7, 7);
    press(&mut stage, "; Esc");
    assert_eq!(text(&mut stage.stage), "f(x, y);\n");
    press(&mut stage, ".");

    assert_eq!(text(&mut stage.stage), "f(x, y)f(x, y);;\n");
}

#[test]
fn deleting_inside_a_snippet_is_repeated_with_it() {
    for (keys, made) in [
        ("a b Ctrl+w c d", "push(cd);"),
        ("Ctrl+w c d", "push(cd);"),
        ("a Space b Ctrl+w c", "push(a c);"),
    ] {
        let mut stage = stage_at("\n\n", &[0]);
        press(&mut stage, "i");
        let snippet = Snippet::parse("push(${1:value})$0");
        stage.stage.act(|editor: &mut Editor, ctx| {
            let change = vec![(0, 0, None)];
            assert!(session::insert(editor, change, 0, &snippet, Indenting::Adjusted, ctx));
        });
        press(&mut stage, keys);
        stage.stage.act(|editor: &mut Editor, _| {
            let end = editor.document().buffer().read().rope().line(0).len_chars() - 1;
            editor.select_to_replace(Selection::point(end));
        });
        press(&mut stage, "; Esc");
        assert_eq!(text(&mut stage.stage), format!("{made}\n\n"));
        press(&mut stage, "j .");

        assert_eq!(text(&mut stage.stage), format!("{made}\n{made}\n"));
    }
}

#[test]
fn enter_indents_again_after_deleting_what_was_typed() {
    for (keys, typed) in [
        ("A Enter b a z Backspace Ctrl+w q Esc", ["", "q"].as_slice()),
        ("A Enter X Enter Y Ctrl+u Z Esc", &["", "X", "Z"]),
        ("A Space X Y Backspace Ctrl+w Z Enter W Esc", &[" Z", "W"]),
    ] {
        let mut stage = stage_at("    foo\nbar\n", &[0]);
        press(&mut stage, keys);
        press(&mut stage, "G .");

        let lines = text(&mut stage.stage);
        assert!(lines.ends_with(&format!("\nbar{}\n", typed.join("\n"))), "{keys}: {lines:?}");
    }
}

#[test]
fn copies_go_where_typing_left_the_cursor() {
    let mut stage = stage_at("{}\n{}\n", &[1]);

    press(&mut stage, "2 i Enter x Esc");
    let typed = text(&mut stage.stage);
    let block = typed.strip_suffix("{}\n").expect("the second is as it was").to_owned();
    select(&mut stage, &[typed.len() - 2]);
    press(&mut stage, ".");

    assert_eq!(text(&mut stage.stage), format!("{block}{block}"));
}

#[test]
fn deleting_nothing_at_the_first_cursor_of_a_block_is_not_repeated() {
    let mut stage = stage_at("aa\nbb\ncc\ndd\n", &[0]);

    press(&mut stage, "Ctrl+v j I Ctrl+u x Esc G");
    let before = text(&mut stage.stage);
    press(&mut stage, ".");

    assert_eq!(text(&mut stage.stage), before.replace("dd", "xdd"));
}
