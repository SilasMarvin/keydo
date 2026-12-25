//! Movements unlike the bundled ones, each with its own idea of what to repeat, built on nothing
//! but what core offers a plugin.

use std::any::TypeId;
use std::sync::Arc;

use keydo_core::buffer::core::Buffer;
use keydo_core::config::EditorConfig;
use keydo_core::context::Ctx;
use keydo_core::context::InWindow;
use keydo_core::input::TextInputMapper;
use keydo_core::input::TextIntent;
use keydo_core::keymap::KeymapRegistry;
use keydo_core::mode::ModeId;
use keydo_core::runtime::GlobalRuntime;
use keydo_core::selection::Range;
use keydo_core::selection::Selection;
use keydo_core::term::TerminalInput;
use keydo_core::test::runtime;
use keydo_core::test::runtime::NoopDispatchSink;
use keydo_core::test::runtime::Stage;
use keydo_core::transaction::Transaction;
use keydo_core::tui::widget::editor::Editor;
use keydo_core::tui::widget::editor::movement::EditorMovement;
use keydo_core::tui::widget::editor::movement::EditorMovementFactory;
use keydo_core::tui::widget::editor::movement::EditorView;
use keydo_core::tui::widget::editor::movement::MovementOutcome;
use keydo_core::tui::widget::editor::movement::PreparedEdit;
use keydo_core::tui::widget::editor::recording::Recording;
use keydo_simple_movement::Editing;
use keydo_simple_movement::caret::delete_word_left;
use keydo_simple_movement::caret::delete_word_right;
use ropey::Rope;

/// Whose recordings these movements make.
struct Mine;

type Typing = fn(&EditorView<'_>, &TextIntent) -> Option<PreparedEdit>;

/// A movement that types as its function says.
struct Movement(Typing);

impl EditorMovement for Movement {
    fn handle_input(
        &mut self,
        input: &TerminalInput,
        view: EditorView<'_>,
        _mode: ModeId,
        _ctx: Ctx<'_, InWindow>,
    ) -> Option<MovementOutcome> {
        let intent = TextInputMapper::default().map(input)?;
        let edit = (self.0)(&view.replacing_selection(), &intent)?;
        Some(MovementOutcome::Edit(edit))
    }

    fn records_for(&self) -> Option<TypeId> {
        Some(TypeId::of::<Mine>())
    }

    fn cursor_between_chars(&self) -> bool {
        true
    }
}

struct Factory(Typing);

impl EditorMovementFactory for Factory {
    fn create(&self) -> Box<dyn EditorMovement> {
        Box::new(Movement(self.0))
    }

    fn default_mode(&self) -> ModeId {
        ModeId::of::<Editing>()
    }
}

fn plainly(view: &EditorView<'_>, intent: &TextIntent) -> Option<PreparedEdit> {
    view.edit(intent)
}

struct Session(Stage);

impl Session {
    fn new(typing: Typing, text: &str) -> Self {
        let config = EditorConfig::default();
        let env =
            runtime::env_with_movement(config, Arc::new(Factory(typing)), KeymapRegistry::new());
        let buffer = Buffer::builder().from_rope("shown", Rope::from(text)).build();
        let mut stage = Stage::new(env, buffer.expect("a buffer"), Arc::new(NoopDispatchSink));
        stage.settle();
        Self(stage)
    }

    fn act<R>(&mut self, act: impl FnOnce(&mut Editor, &EditorConfig, &GlobalRuntime) -> R) -> R {
        self.0.act(|editor: &mut Editor, ctx| act(editor, &ctx.config().editor, ctx.runtime()))
    }

    fn keys(&mut self, keys: &str) -> &mut Self {
        self.0.press(keys);
        self
    }

    fn select(&mut self, ranges: &[(usize, usize)]) -> &mut Self {
        let ranges = ranges.iter().map(|&(anchor, head)| Range::new(anchor, head)).collect();
        self.act(|editor, _, _| editor.set_selection(Selection::new(ranges, 0)));
        self
    }

    fn go(&mut self, cursors: &[usize]) -> &mut Self {
        let ranges: Vec<_> = cursors.iter().map(|&at| (at, at)).collect();
        self.select(&ranges)
    }

    fn typed(&mut self) -> Recording {
        self.act(|editor, _, _| editor.recording::<Mine>()).expect("a recording")
    }

    /// The repeat key of a movement that repeats what was last typed.
    fn repeat(&mut self) -> &mut Self {
        self.act(|editor, config, runtime| {
            if let Some(typed) = editor.recording::<Mine>() {
                editor.repeat(&typed, 1, config, runtime);
            }
        });
        self
    }

    fn undo(&mut self) -> &mut Self {
        assert!(self.act(|editor, _, runtime| editor.undo(runtime)));
        self
    }

    fn text(&mut self) -> String {
        self.act(|editor, _, _| editor.document().buffer().read().rope().to_string())
    }
}

#[test]
fn without_modes_what_was_last_typed_is_repeated() {
    let mut session = Session::new(plainly, "one two\nthree\n");
    session.go(&[3]).keys("a b Space c");
    session.act(|editor, config, runtime| editor.delete_to(delete_word_left, config, runtime));
    session.keys("d").go(&[14]).repeat();
    assert_eq!(session.text(), "oneab d two\nthab dree\n");

    session.undo();
    assert_eq!(session.text(), "oneab d two\nthree\n");
}

#[test]
fn typing_over_a_selection_replaces_what_is_selected_there() {
    let mut session = Session::new(plainly, "one two three\n");
    session.select(&[(0, 3)]).keys("x y").select(&[(3, 6), (7, 12)]).repeat();
    assert_eq!(session.text(), "xy xy xy\n");
}

/// Every character goes over the one after the cursor, as in a replace mode.
fn overtyping(view: &EditorView<'_>, intent: &TextIntent) -> Option<PreparedEdit> {
    let TextIntent::Insert(text) = intent.clone() else { return view.edit(intent) };
    view.edit_by(move |view| {
        let rope = view.rope();
        let over = |range: &Range| {
            let ends = rope.get_char(range.head).is_none_or(|next| next == '\n');
            (range.head, range.head + usize::from(!ends), Some(text.clone()))
        };
        let after = view.selection().clone().transform(|range| Range::point(range.head + 1));
        let change = Transaction::change_by_selection(rope, view.selection(), over);
        Some(view.prepare(change.with_selection(after), &TextIntent::Insert(text.clone())))
    })
}

#[test]
fn overtyping_goes_over_as_much_again() {
    let mut session = Session::new(overtyping, "name: ____\nname: ____\n");
    session.go(&[6]).keys("a d a").go(&[17]).repeat();
    assert_eq!(session.text(), "name: ada_\nname: ada_\n");
}

#[test]
fn a_verb_of_its_own_is_repeated_with_a_count_and_undone_at_once() {
    let change_word = |editor: &mut Editor, config: &EditorConfig, runtime: &GlobalRuntime| {
        editor.delete_to(delete_word_right, config, runtime);
    };
    let mut session = Session::new(plainly, "one two three\n");
    session.go(&[0]).act(change_word);
    session.act(|editor, _, _| editor.start_recording::<Mine>());
    session.keys("x");
    let typed = session.act(|editor, _, _| editor.stop_recording::<Mine>()).expect("a recording");
    session.go(&[2]).act(|editor, config, runtime| {
        editor.as_one_undo(|editor| {
            change_word(editor, config, runtime);
            editor.repeat(&typed, 3, config, runtime);
        });
    });
    assert_eq!(session.text(), "x xxx three\n");
    assert_eq!(session.undo().text(), "x two three\n");
}

#[test]
fn a_macro_repeats_moves_and_kills_with_the_typing() {
    let down = |editor: &mut Editor, _: &EditorConfig, _: &GlobalRuntime| {
        editor.transform_selection(|buffer, range| {
            let rope = buffer.rope();
            let next = (rope.char_to_line(range.head) + 1).min(rope.len_lines() - 1);
            Range::point(rope.line_to_char(next))
        });
    };
    let mut session = Session::new(plainly, "one two\nthree four\nfive six\n");
    session.go(&[0]).act(|editor, _, _| editor.start_recording::<Mine>());
    session.keys("- Space");
    session.act(|editor, config, runtime| editor.delete_to(delete_word_right, config, runtime));
    session.act(|editor, config, runtime| editor.perform(down, config, runtime));
    let steps = session.act(|editor, _, _| editor.stop_recording::<Mine>()).expect("a recording");
    session.act(|editor, config, runtime| editor.repeat(&steps, 2, config, runtime));
    assert_eq!(session.text(), "-  two\n-  four\n-  six\n");
}

/// `(` brings its `)`, and `)` goes over one that is there.
fn pairing(view: &EditorView<'_>, intent: &TextIntent) -> Option<PreparedEdit> {
    if *intent == TextIntent::Insert(")".into()) {
        return view.edit_by(|view| {
            let intent = TextIntent::Insert(")".into());
            let rope = view.rope();
            if !view.selection().iter().all(|it| rope.get_char(it.head) == Some(')')) {
                return view.edit(&intent);
            }
            let past = view.selection().clone().transform(|it| Range::point(it.head + 1));
            Some(view.prepare(Transaction::new(rope).with_selection(past), &intent))
        });
    }
    if *intent != TextIntent::Insert("(".into()) {
        return view.edit(intent);
    }
    view.edit_by(|view| {
        let pair = |range: &Range| (range.head, range.head, Some("()".into()));
        let change = Transaction::change_by_selection(view.rope(), view.selection(), pair);
        let mut before = 0;
        let inside = view.selection().clone().transform(|range| {
            before += 2;
            Range::point(range.head + before - 1)
        });
        let intent = TextIntent::Insert("(".into());
        Some(view.prepare(change.with_selection(inside), &intent))
    })
}

#[test]
fn a_pair_is_repeated_with_the_cursor_inside() {
    let mut session = Session::new(pairing, "\n\n");
    session.go(&[0]).keys("f ( x").go(&[5]).repeat().keys("y");
    assert_eq!(session.text(), "f(x)\nf(xy)\n");

    let mut session = Session::new(pairing, "\n\n");
    session.go(&[0]).keys("( x ) ;").go(&[5]).repeat().repeat();
    assert_eq!(session.text(), "(x);\n(x);(x);\n");
    assert_eq!(session.typed().text(), "(x);");
}

/// Enter in a list goes on with the list.
fn listing(view: &EditorView<'_>, intent: &TextIntent) -> Option<PreparedEdit> {
    if *intent != TextIntent::Enter {
        return view.edit(intent);
    }
    view.edit_by(|view| {
        let rope = view.rope();
        let line = |range: &Range| rope.line(rope.char_to_line(range.head)).to_string();
        let item = |range: &Range| if line(range).starts_with("- ") { "\n- " } else { "\n" };
        let change = Transaction::change_by_selection(rope, view.selection(), |range| {
            (range.head, range.head, Some(item(range).into()))
        });
        Some(view.prepare(change, &TextIntent::Enter))
    })
}

#[test]
fn an_enter_of_its_own_does_what_it_does_where_it_is_repeated() {
    let mut session = Session::new(listing, "- a\nb\n");
    session.go(&[3]).keys("Enter c");
    assert_eq!(session.text(), "- a\n- c\nb\n");
    session.go(&[9]).repeat();
    assert_eq!(session.text(), "- a\n- c\nb\nc\n");
}

#[test]
fn a_structural_edit_finds_its_structure_again() {
    let unwrap = |editor: &mut Editor, _: &EditorConfig, runtime: &GlobalRuntime| {
        let change = {
            let buffer = editor.document().buffer().read();
            let rope = buffer.rope();
            let at = editor.document().selection().primary().head;
            let open = (0..at).rev().find(|&at| rope.char(at) == '(');
            let close = (at..rope.len_chars()).find(|&at| rope.char(at) == ')');
            let (Some(open), Some(close)) = (open, close) else { return false };
            Transaction::delete(rope, [(open, open + 1), (close, close + 1)].into_iter())
        };
        editor.apply_change(change, runtime)
    };
    let mut session = Session::new(plainly, "(one) (three four)\n");
    session.go(&[2]).act(|editor, _, _| editor.start_recording::<Mine>());
    session.keys("x");
    assert!(session.act(|editor, config, runtime| editor.perform(unwrap, config, runtime)));
    session.keys("y");
    assert_eq!(session.text(), "oxyne (three four)\n");
    session.go(&[12]).repeat();
    assert_eq!(session.text(), "oxyne threexy four\n");
}

#[test]
fn a_rule_can_type_something_else_at_each_cursor() {
    let number = |editor: &mut Editor, _: &EditorConfig, runtime: &GlobalRuntime| {
        let change = {
            let buffer = editor.document().buffer().read();
            let mut count = 0;
            Transaction::change_by_selection(buffer.rope(), editor.document().selection(), |it| {
                count += 1;
                (it.head, it.head, Some(count.to_string().into()))
            })
        };
        editor.apply_change(change, runtime);
    };
    let mut session = Session::new(plainly, "a\nb\nc\n");
    session.go(&[0, 2]).act(|editor, _, _| editor.start_recording::<Mine>());
    session.act(|editor, config, runtime| editor.perform(number, config, runtime));
    session.keys(".");
    assert_eq!(session.text(), "1.a\n2.b\nc\n");
    session.go(&[0, 4, 8]).repeat();
    assert_eq!(session.text(), "1.1.a\n2.2.b\n3.c\n");
}

#[test]
fn any_of_a_ring_of_recordings_is_repeated() {
    let mut session = Session::new(plainly, "a\nb\n");
    session.go(&[0]).keys("x");
    let mut ring = vec![session.typed()];
    session.go(&[3]).keys("y z");
    ring.push(session.typed());
    assert_eq!(ring.iter().map(Recording::text).collect::<Vec<_>>(), ["x", "yz"]);

    let mut other = Session::new(plainly, "\n");
    for typed in &ring {
        other.act(|editor, config, runtime| editor.repeat(typed, 1, config, runtime));
    }
    assert_eq!(other.text(), "xyz\n");
}

#[test]
fn what_another_plugin_performs_is_repeated_without_knowing_of_it() {
    // Recording is on outside typing too, so the last thing done is repeated, whoever did it.
    let theirs = |editor: &mut Editor, config: &EditorConfig, runtime: &GlobalRuntime| {
        editor.perform(|editor, config, runtime| editor.indent(1, config, runtime), config, runtime)
    };
    let mut session = Session::new(plainly, "a\nb\n");
    session.go(&[0]).act(|editor, _, _| editor.start_recording::<Mine>());
    assert!(session.act(theirs));
    let once = session.text();
    session.go(&[once.len() - 2]).repeat();
    let indented = once.strip_suffix("a\nb\n").expect("only `a` is indented").to_owned();
    assert_eq!(session.text(), format!("{indented}a\n{indented}b\n"));
}

#[test]
fn the_repeat_key_does_not_repeat_itself() {
    let mut session = Session::new(plainly, "\n");
    session.go(&[0]).keys("x").repeat().repeat().repeat().repeat();
    assert_eq!(session.text(), "xxxxx\n");
    session.keys("y").repeat();
    assert_eq!(session.text(), "xxxxxyy\n", "typing after it is typing of its own");
}

#[test]
fn enter_indents_again_wherever_the_cursor_has_been() {
    let mut session = Session::new(plainly, "a\n        b\nc\n    d\n");
    session.go(&[0]).keys("z").go(&[12]).keys("Enter k");
    assert_eq!(session.text(), "za\n        b\n        k\nc\n    d\n");
    session.go(&[24]).repeat().go(&[32]).repeat();
    assert_eq!(session.text(), "za\n        b\n        k\nc\nk\n    d\n    k\n");
}

#[test]
fn a_rule_types_over_a_selection_where_it_is_repeated() {
    let by_rule: Typing = |view, intent| {
        let intent = intent.clone();
        view.edit_by(move |view| view.edit(&intent))
    };
    for typing in [plainly, by_rule] {
        let mut session = Session::new(typing, "one two three\n");
        session.select(&[(0, 3)]).keys("x").select(&[(2, 5)]).repeat();
        assert_eq!(session.text(), "x x three\n");
        session.go(&[3]).repeat();
        assert_eq!(session.text(), "x xx three\n", "and at a bare cursor it is only typed");
    }
}

#[test]
fn what_the_editor_does_itself_is_repeated() {
    let mut session = Session::new(plainly, "        a\n        b\n");
    session.go(&[9]).keys("x");
    assert!(session.act(|editor, config, runtime| editor.unindent(1, config, runtime)));
    let first = session.text().lines().next().expect("a line").to_owned();
    assert!(first.len() < 10 && first.ends_with("ax"));
    let end = session.text().len() - 1;
    session.go(&[end]).repeat();
    assert_eq!(session.text(), format!("{first}\n{}\n", first.replace('a', "b")));
}

#[test]
fn what_was_typed_at_a_cursor_goes_over_a_selection_too() {
    for (key, once, over) in [("x", "one twox", "x twox"), ("Backspace", "one tw", " tw")] {
        let mut session = Session::new(plainly, "one two\n");
        session.go(&[7]).keys(key);
        assert_eq!(session.text(), format!("{once}\n"));
        session.select(&[(0, 3)]).repeat();
        assert_eq!(session.text(), format!("{over}\n"), "as pressing {key} does");
    }
}

#[test]
fn typing_over_what_is_there_starts_a_recording() {
    let mut session = Session::new(pairing, "f()\ng()\n");
    session.go(&[2]).keys(") ;");
    assert_eq!(session.text(), "f();\ng()\n");
    session.go(&[7]).repeat();
    assert_eq!(session.text(), "f();\ng();\n");
}

#[test]
fn an_action_starts_what_is_repeated_as_typing_does() {
    let mut session = Session::new(plainly, "one two\nsix ten\n");
    session.go(&[7]);
    session.act(|editor, config, runtime| editor.delete_to(|_, at| at - 3, config, runtime));
    session.keys("x").go(&[13]).repeat();
    assert_eq!(session.text(), "one x\nsix x\n");
}

#[test]
fn typing_after_a_repeated_deletion_is_typing_of_its_own() {
    let mut session = Session::new(plainly, "abcdef\n\n");
    session.go(&[6]).keys("Backspace").repeat().keys("y");
    assert_eq!(session.text(), "abcdy\n\n");
    session.go(&[6]).repeat();
    assert_eq!(session.text(), "abcdy\ny\n");
}

/// `<` goes around what is selected, which stays selected.
fn wrapping(view: &EditorView<'_>, intent: &TextIntent) -> Option<PreparedEdit> {
    if *intent != TextIntent::Insert("<".into()) {
        return view.edit(intent);
    }
    view.edit_by(|view| {
        let it = view.selection().primary();
        let edits =
            [(it.from(), it.from(), Some("<".into())), (it.to(), it.to(), Some(">".into()))];
        let inside = Range::new(it.from() + 1, it.to() + 1);
        let change = Transaction::change(view.rope(), edits.into_iter());
        Some(view.prepare(change.with_selection(inside.into()), &TextIntent::Insert("<".into())))
    })
}

#[test]
fn wrapping_twice_wraps_what_is_selected_twice() {
    let mut session = Session::new(wrapping, "one two\n");
    session.select(&[(0, 3)]).keys("< <").select(&[(8, 11)]).repeat();
    assert_eq!(session.text(), "<<one>> <<two>>\n");
}

#[test]
fn taking_what_is_always_recorded_starts_it_over() {
    let mut session = Session::new(plainly, "\n");
    session.go(&[0]).keys("a");
    let taken = session.act(|editor, _, _| editor.stop_recording::<Mine>()).expect("a recording");
    assert_eq!(taken.text(), "a");
    session.keys("b").repeat();
    assert_eq!(session.text(), "abb\n");
}
