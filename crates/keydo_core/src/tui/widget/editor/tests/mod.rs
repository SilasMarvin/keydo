use std::any::TypeId;
use std::sync::Arc;
use std::sync::OnceLock;

use keydo_types::WindowId;
use ropey::Rope;
use smallvec::SmallVec;

use super::Editor;
use crate::buffer::core::Buffer;
use crate::buffer::core::BufferSource;
use crate::buffer::events::BufferEdit;
use crate::buffer::events::BufferEdited;
use crate::buffer::shared::SharedBuffer;
use crate::catalog::Catalogs;
use crate::config::EditorConfig;
use crate::config::ThemeConfig;
use crate::event::AnyEvent;
use crate::input::TextIntent;
use crate::mode::ModeId;
use crate::runtime::GlobalRuntime;
use crate::selection::Range;
use crate::selection::Selection;
use crate::syntax::LanguageRegistry;
use crate::test::engine;
use crate::test::engine::Recorder;
use crate::test::engine::Stage;
use crate::transaction::Transaction;
use crate::tui::widget::editor::NoopEditorMovementFactory;
use crate::tui::widget::editor::events::SelectionChange;
use crate::tui::widget::editor::movement::EditorMovementFactory;
use crate::tui::widget::editor::movement::EditorView;
use crate::tui::widget::editor::movement::PreparedEdit;
use crate::tui::widget::editor::recording::step::Over;

/// The selection changes among `events`, as each selection and the version it is against.
fn moves(events: Vec<AnyEvent>) -> Vec<(Selection, u64)> {
    events
        .iter()
        .filter_map(|event| event.payload.downcast_ref::<SelectionChange>())
        .map(|change| (change.selection.clone(), change.version))
        .collect()
}

struct LeftInsert;

impl crate::mode::Mode for LeftInsert {
    const ID: &'static str = "test.left_insert";
    const TITLE: &'static str = "Left insert";
    const DESCRIPTION: &'static str = "Not typing, in a test.";
    type Widget = Editor;
}

crate::register_mode!(LeftInsert);

#[test]
fn a_jump_within_the_buffer_keeps_the_auto_indentation_to_empty() {
    let env = engine::env(EditorConfig::default());
    let configured = env.live_config.load();
    let languages = configured.runtime.languages();
    let rust = languages.language_for_name("rust").expect("a built-in language");
    let text = Buffer::builder()
        .from_rope("jumps", Rope::from_str("fn a() {}\nfn b() {}\n"))
        .with_language(rust)
        .with_languages(languages)
        .build()
        .expect("a memory buffer builds");
    drop(configured);
    if text.syntax().is_none() {
        crate::test::skip_without_grammar("rust");
        return;
    }
    let mut stage = Stage::new(env, text, Arc::new(Recorder::default()));
    stage.act(|editor: &mut Editor, _| editor.set_selection(Selection::point(8)));
    stage.input(TextIntent::Enter);
    let before = stage.main::<Editor>();
    let handle = stage.buffer().clone();
    stage.handle(|ctx| ctx.set_active_buffer_with_selection(handle, Selection::point(0)));
    let jumped = stage.main::<Editor>();
    assert_ne!(before.id(), jumped.id(), "the jump made a fresh editor");
    stage.handle(|ctx| ctx.set_mode::<LeftInsert>(jumped));
    let rope = stage.act(|editor: &mut Editor, _| editor.document.buffer.read().rope.to_string());
    assert_eq!(rope, "fn a() {\n\n}\nfn b() {}\n");
}

#[test]
fn leaving_the_mode_empties_an_auto_indented_line_before_announcing_the_move() {
    let env = engine::env(EditorConfig::default());
    let configured = env.live_config.load();
    let languages = configured.runtime.languages();
    let rust = languages.language_for_name("rust").expect("a built-in language");
    let text = Buffer::builder()
        .from_rope("moves", Rope::from_str("fn a() {}\n"))
        .with_language(rust)
        .with_languages(languages)
        .build()
        .expect("a memory buffer builds");
    drop(configured);
    if text.syntax().is_none() {
        crate::test::skip_without_grammar("rust");
        return;
    }
    let recorder = Arc::new(Recorder::default());
    let mut stage = Stage::new(env, text, recorder.clone());
    let rope = |stage: &mut Stage| {
        stage.act(|editor: &mut Editor, _| editor.document.buffer.read().rope.to_string())
    };
    stage.act(|editor: &mut Editor, _| editor.set_selection(Selection::point(8)));
    stage.input(TextIntent::Enter);
    stage.act(|editor: &mut Editor, _| editor.set_selection(Selection::point(0)));
    assert_eq!(rope(&mut stage), "fn a() {\n    \n}\n", "moving off keeps it");
    let line = "fn a() {\n    ".len();
    stage.act(|editor: &mut Editor, _| editor.set_selection(Selection::point(line)));
    recorder.take();

    let editor = stage.main::<Editor>();
    stage.handle(|ctx| {
        ctx.reach(editor, move |editor: &mut Editor| {
            editor.set_selection(Selection::point(line - 1));
        });
        ctx.set_mode::<LeftInsert>(editor);
    });

    assert_eq!(rope(&mut stage), "fn a() {\n\n}\n");
    let events = recorder.take();
    let edited = events
        .iter()
        .position(|event| event.event_type == TypeId::of::<BufferEdited>())
        .expect("the emptying is announced");
    let moved = events
        .iter()
        .position(|event| event.payload.is::<SelectionChange>())
        .expect("the move is announced");
    assert!(edited < moved, "the emptying is announced first");
    let epoch =
        stage.act(|editor: &mut Editor, _| editor.document.buffer.read().history.mutation_epoch());
    let line_start = "fn a() {\n".len();
    assert_eq!(moves(events), [(Selection::point(line_start), epoch)], "against the emptied text");
}

#[test]
fn an_editor_says_where_its_selection_went_once_per_move() {
    let text = Buffer::from_rope_with_source(
        BufferSource::Memory { name: "moves".into() },
        Rope::from_str("hello world\n"),
        None,
    );
    let recorder = Arc::new(Recorder::default());
    let mut stage = Stage::new(engine::env(EditorConfig::default()), text, recorder.clone());
    let buffer = stage.buffer().clone();

    stage.settle();
    assert_eq!(moves(recorder.take()), [(Selection::point(0), 0)], "a new editor says where");
    stage.settle();
    assert_eq!(moves(recorder.take()), [], "nothing moved");

    stage.type_text("ab");
    assert_eq!(moves(recorder.take()), [(Selection::point(2), 1)], "typing moved it");

    let shared = stage.env().buffers.get_from_handle(&buffer);
    {
        let mut shared = shared.write();
        let change = Transaction::change(&shared.rope, [(0, 0, Some("x".into()))].into_iter());
        let epoch = shared.history.mutation_epoch();
        shared
            .apply(change.changes(), epoch, stage.env().live_config.load().runtime.languages())
            .expect("applies");
    }
    stage.settle();
    let events = recorder.take();
    let edited = events.iter().position(|event| event.event_type == TypeId::of::<BufferEdited>());
    assert_eq!(edited, Some(0), "the edit is announced before the move it made");
    assert_eq!(moves(events), [(Selection::point(3), 2)], "and the editor followed it");
}

fn test_runtime() -> &'static GlobalRuntime {
    static RUNTIME: OnceLock<GlobalRuntime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        GlobalRuntime::new(&ThemeConfig::default(), Catalogs::new()).expect("test runtime")
    })
}

fn editor_with(text: &str) -> Editor {
    let buffer = Buffer::from_rope_with_source(
        BufferSource::Memory { name: "undo-redo-test".into() },
        Rope::from_str(text),
        None,
    );
    Editor::new(SharedBuffer::new(buffer), NoopEditorMovementFactory.create(), WINDOW)
}

/// The window every test editor is in.
const WINDOW: WindowId = WindowId::new(7);
const OTHER_WINDOW: WindowId = WindowId::new(8);

struct BlockCursorMovement;

const BLOCK_MODE: &str = "test.block";
const POINT_MODE: &str = "test.point";

impl crate::tui::widget::editor::movement::EditorMovement for BlockCursorMovement {
    fn handle_input(
        &mut self,
        _input: &crate::term::TerminalInput,
        _view: crate::tui::widget::editor::movement::EditorView<'_>,
        _mode: crate::mode::ModeId,
        _ctx: crate::context::Ctx<'_, crate::context::InWindow>,
    ) -> Option<crate::tui::widget::editor::movement::MovementOutcome> {
        None
    }

    fn normalize_selection(
        &self,
        selection: Selection,
        text: ropey::RopeSlice,
        mode: &crate::mode::ModeId,
    ) -> Selection {
        if *mode == crate::mode::ModeId::new(BLOCK_MODE) {
            selection.min_width_1(text)
        } else {
            selection
        }
    }
}

fn block_cursor_editor_with(text: &str) -> Editor {
    let buffer = Buffer::from_rope_with_source(
        BufferSource::Memory { name: "normalize-test".into() },
        Rope::from_str(text),
        None,
    );
    Editor::new(SharedBuffer::new(buffer), Box::new(BlockCursorMovement), WINDOW)
}

/// Two editors on one buffer, each in a window of its own.
fn editor_pair_with(text: &str) -> (Editor, Editor) {
    let buffer = SharedBuffer::new(Buffer::from_rope_with_source(
        BufferSource::Memory { name: "undo-redo-shared-test".into() },
        Rope::from_str(text),
        None,
    ));
    let left = Editor::new(buffer.clone(), NoopEditorMovementFactory.create(), WINDOW);
    let right = Editor::new(buffer, NoopEditorMovementFactory.create(), OTHER_WINDOW);
    (left, right)
}

fn insert_txn(rope: &Rope, sel: &Selection, text: &str) -> Transaction {
    Transaction::insert(rope, sel, text.into())
}

fn rope(editor: &Editor) -> Rope {
    editor.document.buffer.read().rope.clone()
}

fn cursor(editor: &Editor) -> usize {
    editor.document.selection().primary().cursor(rope(editor).slice(..))
}

/// What the buffer will tell plugins about the edits applied so far.
fn announced(editor: &Editor) -> Vec<BufferEdit> {
    editor.document.buffer.write().take_pending_edits()
}

#[test]
fn an_edit_carries_its_editors_window_and_whether_it_was_typed() {
    let mut editor = editor_with("let tot\n");
    let txn = {
        let buffer = editor.document.buffer.read();
        Transaction::change(&buffer.rope, [(7, 7, Some("a".into()))].into_iter())
    };
    let edit = {
        let buffer = editor.document.buffer.read();
        let config = EditorConfig::default();
        let view = EditorView::new(
            &buffer,
            editor.document.selection(),
            &config,
            test_runtime().languages(),
            Some(ModeId::new("test.insert")),
            Over::Keeps,
        );
        view.prepare(txn, &TextIntent::Insert("a".into()))
    };

    assert!(editor.apply_prepared_edit(&edit, test_runtime()));

    let announced = announced(&editor);
    assert_eq!(announced.len(), 1);
    assert_eq!(announced[0].window, Some(WINDOW));
    assert_eq!(announced[0].typed_in, Some(ModeId::new("test.insert")), "and in which mode");
}

/// The edit `intent` makes, the way a movement prepares one in insert mode.
fn typed(editor: &Editor, intent: TextIntent) -> PreparedEdit {
    let buffer = editor.document.buffer.read();
    let selection = editor.document.selection();
    let config = EditorConfig::default();
    let view = EditorView::new(
        &buffer,
        selection,
        &config,
        test_runtime().languages(),
        Some(ModeId::new("test.insert")),
        Over::of(editor.replaces_selection()),
    );
    let insert = view.insert_config();
    let txn = intent.to_transaction(&buffer.rope, selection, insert).expect("an edit");
    view.prepare(txn, &intent)
}

fn type_in(editor: &mut Editor, text: &str) {
    let edit = typed(editor, TextIntent::Insert(text.into()));
    assert!(editor.apply_input(&edit, test_runtime()));
}

fn mirrors() -> Selection {
    Selection::new(SmallVec::from_slice(&[Range::new(4, 9), Range::new(12, 17)]), 0)
}

#[test]
fn text_typed_into_a_selection_to_replace_replaces_each_range() {
    let mut editor = editor_with("let first = first;\n");
    editor.select_to_replace(mirrors());

    type_in(&mut editor, "n");
    type_in(&mut editor, "x");

    assert_eq!(rope(&editor).to_string(), "let nx = nx;\n", "only the first key replaces");
    let cursors: Vec<usize> = editor.document.selection().iter().map(|range| range.head).collect();
    assert_eq!(cursors, [6, 11]);
}

#[test]
fn a_deletion_on_a_selection_to_replace_deletes_each_range() {
    let mut editor = editor_with("let first = first;\n");
    editor.select_to_replace(mirrors());

    let edit = typed(&editor, TextIntent::Backspace);
    assert!(editor.apply_input(&edit, test_runtime()));

    assert_eq!(rope(&editor).to_string(), "let  = ;\n");
}

#[test]
fn a_selection_to_replace_moves_with_an_edit_before_it() {
    let mut editor = editor_with("let first;\n");
    editor.select_to_replace(Selection::single(4, 9));
    let import = {
        let buffer = editor.document.buffer.read();
        Transaction::change(&buffer.rope, [(0, 0, Some("use x;\n".into()))].into_iter())
    };
    assert!(apply(&mut editor, import));

    type_in(&mut editor, "n");

    assert_eq!(rope(&editor).to_string(), "use x;\nlet n;\n");
}

#[test]
fn a_selection_to_replace_that_was_moved_off_is_typed_into_as_usual() {
    let mut editor = editor_with("let first;\n");
    editor.select_to_replace(Selection::single(4, 9));
    editor.set_selection(Selection::point(10));

    type_in(&mut editor, "x");

    assert_eq!(rope(&editor).to_string(), "let first;x\n");
}

#[test]
fn an_undo_is_not_announced_as_typing() {
    let mut editor = editor_with("let tot\n");
    let txn = {
        let buffer = editor.document.buffer.read();
        Transaction::change(&buffer.rope, [(7, 7, Some("a".into()))].into_iter())
    };
    assert!(apply(&mut editor, txn));
    let _ = announced(&editor);

    assert!(editor.undo(test_runtime()));

    let announced = announced(&editor);
    assert_eq!(announced.len(), 1);
    assert_eq!(announced[0].typed_in, None, "an undo restores text, it does not type it");
}

fn apply(editor: &mut Editor, txn: Transaction) -> bool {
    let edit = {
        let buffer = editor.document.buffer.read();
        PreparedEdit::new(txn, buffer.history.mutation_epoch()).allow_history_coalescing(true)
    };
    editor.apply_prepared_edit(&edit, test_runtime())
}

fn apply_without_coalescing(editor: &mut Editor, txn: Transaction) -> bool {
    let edit = {
        let buffer = editor.document.buffer.read();
        PreparedEdit::new(txn, buffer.history.mutation_epoch())
    };
    editor.apply_prepared_edit(&edit, test_runtime())
}

#[test]
fn normalize_selection_applies_the_modes_rule_and_only_that_modes() {
    let mut editor = block_cursor_editor_with("hello");
    editor.set_selection(Selection::point(2));

    editor.normalize_selection(&crate::mode::ModeId::new(POINT_MODE));
    assert_eq!(
        editor.document.selection().primary(),
        crate::selection::Range::point(2),
        "a mode that declares no invariant leaves the selection alone"
    );

    editor.normalize_selection(&crate::mode::ModeId::new(BLOCK_MODE));
    assert_eq!(
        editor.document.selection().primary(),
        crate::selection::Range::new(2, 3),
        "a block-cursor mode widens the bare cursor onto its grapheme"
    );
}

#[test]
fn normalize_selection_is_idempotent_and_leaves_eof_alone() {
    let mut editor = block_cursor_editor_with("hello");
    let block = crate::mode::ModeId::new(BLOCK_MODE);

    editor.set_selection(Selection::point(2));
    editor.normalize_selection(&block);
    editor.normalize_selection(&block);
    assert_eq!(editor.document.selection().primary(), crate::selection::Range::new(2, 3));

    editor.set_selection(Selection::point(5));
    editor.normalize_selection(&block);
    assert_eq!(
        editor.document.selection().primary(),
        crate::selection::Range::point(5),
        "nothing under the cursor past the last grapheme, so nothing to widen onto"
    );
}

#[test]
fn normalize_selection_between_keystrokes_does_not_break_typing_coalesce() {
    // Normalizing between keystrokes is a no-op in a point-cursor mode, and must
    // stay one: writing the selection back would end the in-progress undo step and
    // turn each keystroke into its own history entry.
    let mut editor = block_cursor_editor_with("");
    let point = crate::mode::ModeId::new(POINT_MODE);
    editor.set_selection(Selection::point(0));

    for ch in ["a", "b", "c"] {
        let txn = insert_txn(&rope(&editor), editor.document.selection(), ch);
        apply(&mut editor, txn);
        editor.normalize_selection(&point);
    }

    assert_eq!(rope(&editor).to_string(), "abc");
    assert_eq!(
        editor.document.buffer.read().history.current_revision().index(),
        1,
        "three keystrokes, one undo step"
    );
}

#[test]
fn delete_selection_after_normalizing_removes_the_grapheme_under_the_cursor() {
    let mut editor = block_cursor_editor_with("hello");
    let block = crate::mode::ModeId::new(BLOCK_MODE);

    editor.set_selection(Selection::point(1));
    editor.normalize_selection(&block);
    editor.delete_selection(test_runtime());

    assert_eq!(rope(&editor).to_string(), "hllo");
}

#[test]
fn delete_selection_at_the_end_of_the_buffer_deletes_nothing() {
    let mut editor = block_cursor_editor_with("hello");
    let block = crate::mode::ModeId::new(BLOCK_MODE);

    editor.set_selection(Selection::point(5));
    editor.normalize_selection(&block);
    editor.delete_selection(test_runtime());

    assert_eq!(rope(&editor).to_string(), "hello", "nothing under the cursor to delete");
}

#[test]
fn normalizing_a_multi_cursor_selection_keeps_every_cursor_through_a_delete() {
    use crate::selection::Range;

    let mut editor = block_cursor_editor_with("abcdef");
    let block = crate::mode::ModeId::new(BLOCK_MODE);

    editor.set_selection(Selection::point(1).push(Range::point(2)).push(Range::point(4)));
    editor.normalize_selection(&block);
    assert_eq!(
        editor.document.selection().ranges(),
        &[Range::new(1, 2), Range::new(2, 3), Range::new(4, 5)],
        "cursors one grapheme apart widen into ranges that share an edge without merging",
    );

    editor.delete_selection(test_runtime());
    assert_eq!(rope(&editor).to_string(), "adf");
    assert_eq!(
        editor.document.selection().ranges(),
        &[Range::point(1), Range::point(2)],
        "the two cursors over adjacent deleted text land on the same position and merge",
    );

    editor.normalize_selection(&block);
    assert_eq!(
        editor.document.selection().ranges(),
        &[Range::new(1, 2), Range::new(2, 3)],
        "and re-widening the survivors keeps them apart",
    );
}

#[test]
fn deleting_at_separated_cursors_keeps_all_of_them() {
    use crate::selection::Range;

    let mut editor = block_cursor_editor_with("abcdef");
    let block = crate::mode::ModeId::new(BLOCK_MODE);

    editor.set_selection(Selection::point(1).push(Range::point(4)));
    editor.normalize_selection(&block);
    editor.delete_selection(test_runtime());

    assert_eq!(rope(&editor).to_string(), "acdf");
    assert_eq!(editor.document.selection().ranges(), &[Range::point(1), Range::point(3)]);
}

#[test]
fn apply_edit_records_to_history() {
    let mut editor = editor_with("hello");
    let txn = insert_txn(&rope(&editor), &Selection::point(5), "!");
    apply(&mut editor, txn);

    assert_eq!(rope(&editor).to_string(), "hello!");
    let history = &editor.document.buffer.read().history;
    assert_eq!(history.current_revision().index(), 1);
    assert!(!history.at_root());
}

#[test]
fn undo_restores_text_and_selection() {
    let mut editor = editor_with("hello");
    editor.set_selection(Selection::point(5));
    let txn = insert_txn(&rope(&editor), &Selection::point(5), " world");
    apply(&mut editor, txn);

    assert_eq!(rope(&editor).to_string(), "hello world");
    assert_eq!(editor.document.selection().primary().cursor(rope(&editor).slice(..)), 11);

    let undone = editor.undo(test_runtime());
    assert!(undone);
    assert_eq!(rope(&editor).to_string(), "hello");
    assert_eq!(editor.document.selection().primary().cursor(rope(&editor).slice(..)), 5);
}

#[test]
fn consecutive_inserts_coalesce_into_one_undo_step() {
    let mut editor = editor_with("");
    editor.set_selection(Selection::point(0));

    for ch in ["a", "b", "c", "d"] {
        let txn = insert_txn(&rope(&editor), editor.document.selection(), ch);
        apply(&mut editor, txn);
    }
    assert_eq!(rope(&editor).to_string(), "abcd");
    assert_eq!(editor.document.buffer.read().history.current_revision().index(), 1);

    assert!(editor.undo(test_runtime()));
    assert_eq!(rope(&editor).to_string(), "");
    assert!(!editor.undo(test_runtime()));

    assert!(editor.redo(test_runtime()));
    assert_eq!(rope(&editor).to_string(), "abcd");
    assert_eq!(editor.document.selection().primary().cursor(rope(&editor).slice(..)), 4);
}

#[test]
fn redo_at_head_returns_false() {
    let mut editor = editor_with("");
    editor.set_selection(Selection::point(0));
    let txn = insert_txn(&rope(&editor), &Selection::point(0), "x");
    apply(&mut editor, txn);
    assert!(!editor.redo(test_runtime()));
    assert_eq!(rope(&editor).to_string(), "x");
}

#[test]
fn non_insert_between_inserts_breaks_coalesce() {
    let mut editor = editor_with("");
    editor.set_selection(Selection::point(0));

    let insert_ab = insert_txn(&rope(&editor), &Selection::point(0), "ab");
    apply(&mut editor, insert_ab);
    assert_eq!(rope(&editor).to_string(), "ab");
    assert_eq!(editor.document.buffer.read().history.current_revision().index(), 1);

    let delete = Transaction::delete_by_selection(&rope(&editor), &Selection::point(1), |_| (1, 2));
    apply(&mut editor, delete);
    assert_eq!(rope(&editor).to_string(), "a");
    assert_eq!(editor.document.buffer.read().history.current_revision().index(), 2);

    let insert_x = insert_txn(&rope(&editor), &Selection::point(1), "X");
    apply(&mut editor, insert_x);
    assert_eq!(rope(&editor).to_string(), "aX");
    assert_eq!(editor.document.buffer.read().history.current_revision().index(), 3);

    editor.undo(test_runtime());
    assert_eq!(rope(&editor).to_string(), "a");
    editor.undo(test_runtime());
    assert_eq!(rope(&editor).to_string(), "ab");
    editor.undo(test_runtime());
    assert_eq!(rope(&editor).to_string(), "");
}

#[test]
fn redo_restores_post_edit_selection_across_cursor_moves() {
    let mut editor = editor_with("");
    editor.set_selection(Selection::point(0));

    let txn1 = insert_txn(&rope(&editor), &Selection::point(0), "ab");
    apply(&mut editor, txn1);
    assert_eq!(rope(&editor).to_string(), "ab");
    assert_eq!(editor.document.selection().primary().cursor(rope(&editor).slice(..)), 2);

    editor.set_selection(Selection::point(1));

    let txn2 = insert_txn(&rope(&editor), &Selection::point(1), "X");
    apply(&mut editor, txn2);
    assert_eq!(rope(&editor).to_string(), "aXb");
    assert_eq!(editor.document.selection().primary().cursor(rope(&editor).slice(..)), 2);

    assert!(editor.undo(test_runtime()));
    assert_eq!(rope(&editor).to_string(), "ab");
    assert_eq!(editor.document.selection().primary().cursor(rope(&editor).slice(..)), 1);

    editor.set_selection(Selection::point(0));

    assert!(editor.redo(test_runtime()));
    assert_eq!(rope(&editor).to_string(), "aXb");
    assert_eq!(editor.document.selection().primary().cursor(rope(&editor).slice(..)), 2);
}

#[test]
fn redo_uses_target_revisions_own_selection_not_the_source_revisions() {
    let mut editor = editor_with("");
    editor.set_selection(Selection::point(0));

    let txn1 = insert_txn(&rope(&editor), &Selection::point(0), "Z");
    apply(&mut editor, txn1);
    editor.set_selection(Selection::point(5)); // break coalescing

    let txn2 = Transaction::change(&rope(&editor), vec![(1, 1, Some("Q".into()))].into_iter())
        .with_selection(Selection::point(10));
    apply_without_coalescing(&mut editor, txn2);

    editor.undo(test_runtime());
    editor.undo(test_runtime());

    assert!(editor.redo(test_runtime())); // -> rev1
    assert!(editor.redo(test_runtime())); // -> rev2
    assert_eq!(
        editor.document.selection().primary().cursor(rope(&editor).slice(..)),
        10,
        "redo must restore rev2's own post-edit selection, not rev1's"
    );
}

#[test]
fn undo_after_delete_restores_selection() {
    let mut editor = editor_with("hello world");
    editor.set_selection(Selection::point(5));

    let delete = Transaction::delete_by_selection(&rope(&editor), &Selection::point(5), |_| (5, 6));
    apply(&mut editor, delete);
    assert_eq!(rope(&editor).to_string(), "helloworld");

    editor.undo(test_runtime());
    assert_eq!(rope(&editor).to_string(), "hello world");
    assert_eq!(editor.document.selection().primary().cursor(rope(&editor).slice(..)), 5);
}

#[test]
fn multi_cursor_undo_redo_round_trips_every_range_and_primary() {
    use smallvec::smallvec;

    let mut editor = editor_with("foo bar baz");
    editor.set_selection(Selection::new(
        smallvec![crate::selection::Range::new(0, 0), crate::selection::Range::new(8, 8),],
        1,
    ));

    let delete =
        Transaction::delete_by_selection(&rope(&editor), editor.document.selection(), |range| {
            let from = range.from();
            let to = crate::graphemes::next_grapheme_boundary(rope(&editor).slice(..), from);
            (from, to)
        });
    apply(&mut editor, delete);
    assert_eq!(rope(&editor).to_string(), "oo bar az");
    let ranges = editor.document.selection().ranges();
    assert_eq!(ranges.len(), 2);
    assert_eq!(ranges[0].from(), 0);
    assert_eq!(ranges[0].to(), 0);
    assert_eq!(ranges[1].from(), 7);
    assert_eq!(ranges[1].to(), 7);
    assert_eq!(editor.document.selection().primary_index(), 1);

    editor.undo(test_runtime());
    assert_eq!(rope(&editor).to_string(), "foo bar baz");
    let ranges = editor.document.selection().ranges();
    assert_eq!(ranges.len(), 2);
    assert_eq!(ranges[0].from(), 0);
    assert_eq!(ranges[0].to(), 0);
    assert_eq!(ranges[1].from(), 8);
    assert_eq!(ranges[1].to(), 8);
    assert_eq!(editor.document.selection().primary_index(), 1);

    editor.redo(test_runtime());
    assert_eq!(rope(&editor).to_string(), "oo bar az");
    let ranges = editor.document.selection().ranges();
    assert_eq!(ranges.len(), 2);
    assert_eq!(ranges[0].from(), 0);
    assert_eq!(ranges[0].to(), 0);
    assert_eq!(ranges[1].from(), 7);
    assert_eq!(ranges[1].to(), 7);
    assert_eq!(editor.document.selection().primary_index(), 1);
}

#[test]
fn failed_undo_does_not_advance_history() {
    let mut editor = editor_with("ab");
    editor.set_selection(Selection::point(1));
    let txn = insert_txn(&rope(&editor), &Selection::point(1), "X");
    assert!(apply(&mut editor, txn));
    assert_eq!(rope(&editor).to_string(), "aXb");
    let revision_before = editor.document.buffer.read().history.current_revision();

    {
        let mut buffer = editor.document.buffer.write();
        buffer.rope = Rope::from_str("mismatch");
    }

    assert!(!editor.undo(test_runtime()));
    assert_eq!(rope(&editor).to_string(), "mismatch");
    assert_eq!(editor.document.buffer.read().history.current_revision(), revision_before);
}

#[test]
fn failed_redo_does_not_advance_history() {
    let mut editor = editor_with("ab");
    editor.set_selection(Selection::point(1));
    let txn = insert_txn(&rope(&editor), &Selection::point(1), "X");
    assert!(apply(&mut editor, txn));
    assert!(editor.undo(test_runtime()));
    assert_eq!(rope(&editor).to_string(), "ab");
    let revision_before = editor.document.buffer.read().history.current_revision();

    {
        let mut buffer = editor.document.buffer.write();
        buffer.rope = Rope::from_str("mismatch");
    }

    assert!(!editor.redo(test_runtime()));
    assert_eq!(rope(&editor).to_string(), "mismatch");
    assert_eq!(editor.document.buffer.read().history.current_revision(), revision_before);
}

#[test]
fn stale_prepared_edit_is_rejected_without_history_change() {
    let (mut left, mut right) = editor_pair_with("ab");
    left.set_selection(Selection::point(1));

    let buffer = left.document.buffer.read();
    let stale = PreparedEdit::new(
        insert_txn(&rope(&left), &Selection::point(1), "X"),
        buffer.history.mutation_epoch(),
    );
    drop(buffer);
    let replace = Transaction::change(&rope(&right), vec![(0, 1, Some("z".into()))].into_iter());
    assert!(apply(&mut right, replace));
    assert_eq!(rope(&right).to_string(), "zb");
    let history_before = left.document.buffer.read().history.current_revision();

    assert!(!left.apply_prepared_edit(&stale, test_runtime()));
    assert_eq!(rope(&left).to_string(), "zb");
    assert_eq!(left.document.buffer.read().history.current_revision(), history_before);
    assert_eq!(left.document.selection().primary().cursor(rope(&left).slice(..)), 1);
}

#[test]
fn a_prepared_edit_at_the_current_epoch_goes_in_untyped_as_its_own_step() {
    let (mut editor, _) = editor_pair_with("ab");
    let typed = insert_txn(&rope(&editor), &Selection::point(2), "c");
    assert!(apply(&mut editor, typed));
    announced(&editor);

    let edit = PreparedEdit::new(
        insert_txn(&rope(&editor), &Selection::point(3), "d"),
        editor.document.buffer.read().history.mutation_epoch(),
    );

    assert!(editor.apply_prepared_edit(&edit, test_runtime()));
    assert_eq!(announced(&editor)[0].typed_in, None);
    assert!(editor.undo(test_runtime()));
    assert_eq!(rope(&editor).to_string(), "abc");
}

#[test]
fn undo_redo_in_other_view_keeps_local_selection() {
    let (mut author, mut observer) = editor_pair_with("zz");
    author.set_selection(Selection::point(1));
    observer.set_selection(Selection::point(0));

    let txn = insert_txn(&rope(&author), &Selection::point(1), "ab");
    assert!(apply(&mut author, txn));
    assert_eq!(rope(&author).to_string(), "zabz");
    assert_eq!(author.document.selection().primary().cursor(rope(&author).slice(..)), 3);

    observer.set_selection(Selection::point(0));
    assert!(observer.undo(test_runtime()));
    assert_eq!(rope(&observer).to_string(), "zz");
    assert_eq!(observer.document.selection().primary().cursor(rope(&observer).slice(..)), 0);

    observer.set_selection(Selection::point(0));
    assert!(observer.redo(test_runtime()));
    assert_eq!(rope(&observer).to_string(), "zabz");
    assert_eq!(observer.document.selection().primary().cursor(rope(&observer).slice(..)), 0);
}

#[test]
fn non_typing_insert_does_not_coalesce_with_typing() {
    let mut editor = editor_with("");
    editor.set_selection(Selection::point(0));

    let structural_insert =
        Transaction::change(&rope(&editor), vec![(0, 0, Some("\n".into()))].into_iter())
            .with_selection(Selection::point(1));
    assert!(apply_without_coalescing(&mut editor, structural_insert));
    assert_eq!(editor.document.buffer.read().history.current_revision().index(), 1);

    let typed_insert = insert_txn(&rope(&editor), editor.document.selection(), "a");
    assert!(apply(&mut editor, typed_insert));
    assert_eq!(editor.document.buffer.read().history.current_revision().index(), 2);

    assert!(editor.undo(test_runtime()));
    assert_eq!(rope(&editor).to_string(), "\n");
    assert!(editor.undo(test_runtime()));
    assert_eq!(rope(&editor).to_string(), "");
}

#[test]
fn undo_redo_in_other_view_breaks_local_coalescing_session() {
    let (mut left, mut right) = editor_pair_with("");
    left.set_selection(Selection::point(0));
    let insert_a = insert_txn(&rope(&left), &Selection::point(0), "a");
    assert!(apply(&mut left, insert_a));
    assert_eq!(left.document.buffer.read().history.current_revision().index(), 1);

    assert!(right.undo(test_runtime()));
    assert!(right.redo(test_runtime()));
    assert_eq!(right.document.buffer.read().history.current_revision().index(), 1);

    let insert_b = insert_txn(&rope(&left), left.document.selection(), "b");
    assert!(apply(&mut left, insert_b));
    assert_eq!(rope(&left).to_string(), "ab");
    assert_eq!(left.document.buffer.read().history.current_revision().index(), 2);
}

#[test]
fn a_buffer_edit_breaks_an_editors_typing_coalesce() {
    let mut editor = editor_with("");
    editor.set_selection(Selection::point(0));
    let insert_a = insert_txn(&rope(&editor), editor.document.selection(), "a");
    assert!(apply(&mut editor, insert_a));

    {
        let mut buffer = editor.document.buffer.write();
        let epoch = buffer.history.mutation_epoch();
        let changes = Transaction::change(&buffer.rope, [(1, 1, Some("Z".into()))].into_iter());
        buffer.apply(changes.changes(), epoch, &LanguageRegistry::default()).expect("applies");
    }

    let insert_b = insert_txn(&rope(&editor), editor.document.selection(), "b");
    assert!(apply(&mut editor, insert_b));
    assert_eq!(rope(&editor).to_string(), "abZ");
    assert_eq!(
        editor.document.buffer.read().history.current_revision().index(),
        3,
        "the typing after the buffer's edit is a step of its own"
    );
}

/// Inserts `text` at `at` as an edit no window made, and moves `editor` through it.
fn buffer_insert(editor: &mut Editor, at: usize, text: &str) {
    buffer_change(editor, at, at, text);
}

/// Replaces `from..to` with `text` as an edit no window made, and moves `editor` through it.
fn buffer_change(editor: &mut Editor, from: usize, to: usize, text: &str) {
    let edits = {
        let mut buffer = editor.document.buffer.write();
        let epoch = buffer.history.mutation_epoch();
        let changes =
            Transaction::change(&buffer.rope, [(from, to, Some(text.into()))].into_iter());
        buffer.apply(changes.changes(), epoch, &LanguageRegistry::default()).expect("applies");
        buffer.take_pending_edits()
    };
    editor.follow(edits.iter().map(|edit| &edit.changes));
}

#[test]
fn a_selection_armed_to_replace_stays_armed_when_an_edit_realigns_it() {
    let mut editor = editor_with("abc d");
    editor.select_to_replace(Selection::single(1, 3));

    // Two chars for two chars: mapping keeps the range's start between `e` and its accent.
    buffer_change(&mut editor, 0, 2, "e\u{301}");

    assert_eq!(editor.document.selection().primary().from(), 0, "realigned to the cluster");
    assert!(editor.replaces_selection(), "typing still replaces what is selected");
}

#[test]
fn undo_of_a_buffer_edit_maps_the_editors_selection_back() {
    let mut editor = editor_with("hello world");
    editor.set_selection(Selection::point(6));
    buffer_insert(&mut editor, 0, "abc");
    assert_eq!(editor.document.selection().primary().cursor(rope(&editor).slice(..)), 9);

    assert!(editor.undo(test_runtime()));

    assert_eq!(rope(&editor).to_string(), "hello world");
    assert_eq!(editor.document.selection().primary().cursor(rope(&editor).slice(..)), 6);
}

#[test]
fn undo_past_a_buffer_edit_restores_the_editors_own_selection() {
    let mut editor = editor_with("hello");
    editor.set_selection(Selection::point(5));
    let txn = insert_txn(&rope(&editor), &Selection::point(5), " world");
    assert!(apply(&mut editor, txn));
    editor.set_selection(Selection::point(0));
    buffer_insert(&mut editor, 0, "X");

    assert!(editor.undo(test_runtime()));
    assert!(editor.undo(test_runtime()));

    assert_eq!(rope(&editor).to_string(), "hello");
    assert_eq!(
        editor.document.selection().primary().cursor(rope(&editor).slice(..)),
        5,
        "where the cursor was before this editor's own edit"
    );
}

#[test]
fn a_motion_back_to_where_typing_stopped_still_ends_it() {
    let mut editor = editor_with("");
    editor.set_selection(Selection::point(0));
    for (at, ch) in [(0, "a"), (1, "b")] {
        let txn = insert_txn(&rope(&editor), &Selection::point(at), ch);
        let edit = PreparedEdit::new(txn, editor.document.buffer.read().history.mutation_epoch())
            .allow_history_coalescing(true);
        assert!(editor.apply_prepared_edit(&edit, test_runtime()));
        if at == 0 {
            editor.set_selection(Selection::point(0));
            editor.set_selection(Selection::point(1));
        }
    }
    assert_eq!(rope(&editor).to_string(), "ab");
    assert_eq!(
        editor.document.buffer.read().history.current_revision().index(),
        2,
        "two typing runs, two undo steps"
    );
}

/// A window replacing its editor, as a jump does, keeps the cursor history of the old one.
#[test]
fn a_new_editor_in_the_same_window_restores_the_cursor_on_undo_and_redo() {
    let mut editor = editor_with("hello");
    editor.set_selection(Selection::point(5));
    let txn = insert_txn(&rope(&editor), &Selection::point(5), " world");
    assert!(apply(&mut editor, txn));
    let mut replacement =
        Editor::new(editor.document.buffer.clone(), NoopEditorMovementFactory.create(), WINDOW);
    drop(editor);

    replacement.set_selection(Selection::point(0));
    assert!(replacement.undo(test_runtime()));
    assert_eq!(cursor(&replacement), 5, "where the edit was made");
    replacement.set_selection(Selection::point(0));
    assert!(replacement.redo(test_runtime()));
    assert_eq!(cursor(&replacement), 11, "where the edit left it");
}

#[test]
fn a_new_editor_maps_past_a_buffer_edit_then_restores_its_windows_own() {
    let mut editor = editor_with("hello");
    editor.set_selection(Selection::point(5));
    let txn = insert_txn(&rope(&editor), &Selection::point(5), " world");
    assert!(apply(&mut editor, txn));
    let mut replacement =
        Editor::new(editor.document.buffer.clone(), NoopEditorMovementFactory.create(), WINDOW);
    drop(editor);
    replacement.set_selection(Selection::point(2));
    buffer_insert(&mut replacement, 0, "X");

    assert!(replacement.undo(test_runtime()));
    assert_eq!(cursor(&replacement), 2, "the buffer's edit is mapped through");
    assert!(replacement.undo(test_runtime()));
    assert_eq!(cursor(&replacement), 5, "the window's own edit is restored");
}

#[test]
fn an_edit_that_does_not_fit_is_rejected_whatever_the_cursor() {
    let mut editor = editor_with("hello world");
    editor.set_selection(Selection::point(10));
    let elsewhere = Transaction::change(&Rope::from("ab"), [(0, 1, None)].into_iter());

    assert!(!apply(&mut editor, elsewhere));
    assert_eq!(rope(&editor).to_string(), "hello world");
}

#[test]
fn a_stale_edit_is_rejected_after_the_cursor_moves_past_its_text() {
    let mut editor = editor_with("ab");
    let planned = {
        let buffer = editor.document.buffer.read();
        PreparedEdit::new(
            insert_txn(&buffer.rope, &Selection::point(0), "X"),
            buffer.history.mutation_epoch(),
        )
    };
    editor.set_selection(Selection::point(2));
    let typed = insert_txn(&rope(&editor), &Selection::point(2), "cdef");
    assert!(apply(&mut editor, typed));

    assert!(!editor.apply_prepared_edit(&planned, test_runtime()));
    assert_eq!(rope(&editor).to_string(), "abcdef");
}

#[test]
fn coalesce_does_not_cross_editors() {
    let (mut left, mut right) = editor_pair_with("");
    left.set_selection(Selection::point(0));

    let insert_a = insert_txn(&rope(&left), &Selection::point(0), "a");
    assert!(apply(&mut left, insert_a));
    assert_eq!(left.document.buffer.read().history.current_revision().index(), 1);

    right.set_selection(Selection::point(1));
    let insert_b = insert_txn(&rope(&right), &Selection::point(1), "b");
    assert!(apply(&mut right, insert_b));
    assert_eq!(rope(&right).to_string(), "ab");
    assert_eq!(right.document.buffer.read().history.current_revision().index(), 2);
}

struct TestMarks;

impl crate::mark::MarkNamespace for TestMarks {
    const NAME: &'static str = "test.editor.marks";
    type Payload = ();
}

fn mark_at(editor: &Editor, range: std::ops::Range<usize>) -> crate::mark::MarkId {
    editor
        .document
        .buffer
        .write()
        .marks_mut()
        .get_mut::<TestMarks>()
        .insert(keydo_stdx::range::Range { start: range.start, end: range.end }, ())
}

fn mark_range(editor: &Editor, id: crate::mark::MarkId) -> Option<keydo_stdx::range::Range> {
    editor.document.buffer.read().marks().resolve(id).map(|mark| mark.range)
}

#[test]
fn an_edit_moves_marks_after_it() {
    let mut editor = editor_with("hello world");
    let id = mark_at(&editor, 6..11);

    editor.set_selection(Selection::point(0));
    let sel = editor.document.selection().clone();
    let txn = insert_txn(&rope(&editor), &sel, "ab");
    assert!(apply(&mut editor, txn));

    assert_eq!(mark_range(&editor, id), Some(keydo_stdx::range::Range { start: 8, end: 13 }));
}

#[test]
fn undo_restores_a_mark_the_edit_destroyed() {
    let mut editor = editor_with("fn main() { body }");
    let id = mark_at(&editor, 12..16);

    let doc = rope(&editor);
    let erase = Transaction::change(&doc, [(12, 16, None)].into_iter());
    assert!(apply(&mut editor, erase));
    assert!(mark_range(&editor, id).unwrap().is_empty(), "the mark collapsed with its text");

    assert!(editor.undo(test_runtime()));
    assert_eq!(
        mark_range(&editor, id),
        Some(keydo_stdx::range::Range { start: 12, end: 16 }),
        "undo put the mark back where it was"
    );
}

#[test]
fn undoing_folded_edits_keeps_a_mark_on_text_they_typed_hidden() {
    // Typed beside the text, then over it.
    for (from, to) in [(1, 1), (0, 2)] {
        let mut editor = editor_with("ab");
        let since = editor.document.buffer.read().history.current_revision();
        let typed = [(from, to, Some("XYZ".into()))];
        let typed = Transaction::change(&rope(&editor), typed.into_iter());
        assert!(apply(&mut editor, typed));
        let id = editor.document.buffer.write().marks_mut().get_mut::<TestMarks>().insert_with(
            keydo_stdx::range::Range { start: from + 1, end: from + 2 },
            crate::mark::MarkOptions::new().with_when_erased(crate::mark::WhenErased::Hide),
            (),
        );
        let erase = Transaction::change(&rope(&editor), [(from + 1, from + 2, None)].into_iter());
        assert!(apply(&mut editor, erase));
        editor.fold_undo_since(since);

        assert!(editor.undo(test_runtime()));

        assert_eq!(rope(&editor).to_string(), "ab");
        let buffer = editor.document.buffer.read();
        let tree = buffer.marks().get::<TestMarks>().expect("marks");
        assert!(tree.is_hidden(id), "typed over {from}..{to}");
    }
}

#[test]
fn redo_restores_a_mark_the_undo_destroyed() {
    // The mark lives inside text the forward edit inserted, so it is the *inversion*
    // that destroys it and redo that has to put it back.
    let mut editor = editor_with("ab");
    editor.set_selection(Selection::point(1));
    let sel = editor.document.selection().clone();
    let txn = insert_txn(&rope(&editor), &sel, "XYZ");
    assert!(apply(&mut editor, txn));
    assert_eq!(rope(&editor).to_string(), "aXYZb");

    let id = mark_at(&editor, 1..4);

    assert!(editor.undo(test_runtime()));
    assert_eq!(rope(&editor).to_string(), "ab");
    assert!(mark_range(&editor, id).unwrap().is_empty());

    assert!(editor.redo(test_runtime()));
    assert_eq!(rope(&editor).to_string(), "aXYZb");
    assert_eq!(
        mark_range(&editor, id),
        Some(keydo_stdx::range::Range { start: 1, end: 4 }),
        "redo put the mark back inside the reinserted text"
    );
}

#[test]
fn a_failed_edit_leaves_marks_untouched() {
    let mut editor = editor_with("hello");
    let id = mark_at(&editor, 1..3);
    let stale =
        Transaction::change(&Rope::from("a much longer document"), [(0, 1, None)].into_iter());

    assert!(!apply(&mut editor, stale));
    assert_eq!(mark_range(&editor, id), Some(keydo_stdx::range::Range { start: 1, end: 3 }));
}

#[test]
fn empty_transaction_does_not_create_history_revision() {
    let mut editor = editor_with("hello");
    let empty = Transaction::new(&rope(&editor));
    let history_before = editor.document.buffer.read().history.current_revision();

    let applied = apply(&mut editor, empty);

    assert!(!applied);
    assert_eq!(editor.document.buffer.read().history.current_revision(), history_before);
}

fn drain_edits(editor: &Editor) -> Vec<crate::buffer::events::BufferEdit> {
    editor.document.buffer.write().take_pending_edits()
}

#[test]
fn apply_records_edit_in_outbox_with_post_commit_version() {
    let mut editor = editor_with("hello\n");
    let before = editor.document.buffer.read().history.mutation_epoch();

    let sel = editor.document.selection().clone();
    let txn = insert_txn(&rope(&editor), &sel, "X");
    assert!(apply(&mut editor, txn));

    let edits = drain_edits(&editor);
    assert_eq!(edits.len(), 1, "one applied transaction => one recorded edit");
    assert!(edits[0].version > before, "version is the post-commit mutation_epoch");
    assert!(!edits[0].changes.is_empty(), "the delta is carried, not just the id");
    assert!(drain_edits(&editor).is_empty(), "draining empties the outbox");
}

#[test]
fn empty_transaction_records_no_edit() {
    let mut editor = editor_with("hello");
    let empty = Transaction::new(&rope(&editor));
    assert!(!apply(&mut editor, empty));
    assert!(drain_edits(&editor).is_empty(), "a no-op edit records nothing");
}

#[test]
fn undo_and_redo_each_record_an_edit_with_increasing_version() {
    let mut editor = editor_with("hello\n");
    let sel = editor.document.selection().clone();
    let txn = insert_txn(&rope(&editor), &sel, "X");
    assert!(apply(&mut editor, txn));
    let apply_version = drain_edits(&editor)[0].version;

    assert!(editor.undo(test_runtime()));
    let undo_edits = drain_edits(&editor);
    assert_eq!(undo_edits.len(), 1, "undo broadcasts its inversion as an edit");
    assert!(undo_edits[0].version > apply_version, "epoch is monotonic across undo");

    assert!(editor.redo(test_runtime()));
    let redo_edits = drain_edits(&editor);
    assert_eq!(redo_edits.len(), 1, "redo broadcasts the reapplied change");
    assert!(redo_edits[0].version > undo_edits[0].version, "epoch is monotonic across redo");
}

mod screen;
