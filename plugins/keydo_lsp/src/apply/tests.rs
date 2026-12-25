use gen_lsp_types::Position;
use gen_lsp_types::Range;
use keydo_core::buffer::core::BufferSource;
use keydo_core::buffer::save::SaveTarget;
use keydo_core::config::EditorConfig;
use keydo_core::test::engine;
use keydo_core::test::engine::NoopDispatchSink;
use keydo_core::test::engine::Stage;
use keydo_snippet::session::SnippetSession;

use super::*;

fn edit(line: u32, from: u32, to: u32, text: &str) -> TextEdit {
    TextEdit {
        range: Range {
            start: Position { line, character: from },
            end: Position { line, character: to },
        },
        new_text: text.to_string(),
    }
}

#[test]
fn edits_become_char_ranges_in_document_order() {
    let rope = Rope::from_str("fn  a() {}\nfn  b() {}\n");
    let out_of_order = vec![edit(1, 2, 4, " "), edit(0, 2, 4, " ")];

    let changes = changes(rope.slice(..), LineEnding::LF, &out_of_order).expect("convertible");

    assert_eq!(changes.len(), 2);
    assert!(changes[0].0 < changes[1].0, "sorted by position, not by arrival");
    assert_eq!(changes[0], (2, 4, Some(Tendril::from(" "))));
}

#[test]
fn an_empty_replacement_is_a_deletion() {
    let rope = Rope::from_str("a  b\n");

    let changes =
        changes(rope.slice(..), LineEnding::LF, &[edit(0, 1, 3, "")]).expect("convertible");

    assert_eq!(changes[0], (1, 3, None));
}

#[test]
fn an_insertion_sorts_ahead_of_a_replacement_starting_where_it_does() {
    let rope = Rope::from_str("abcdef\n");
    let same_offset = vec![edit(0, 2, 5, "XYZ"), edit(0, 2, 2, "in")];

    let changes = changes(rope.slice(..), LineEnding::LF, &same_offset)
        .expect("an insertion at the edge of a replacement is not an overlap");

    assert_eq!(
        changes,
        [(2, 2, Some(Tendril::from("in"))), (2, 5, Some(Tendril::from("XYZ")))],
        "the shorter range first, or the pair reads as overlapping"
    );
}

#[test]
fn overlapping_edits_are_refused() {
    let rope = Rope::from_str("abcdef\n");

    let overlapping = vec![edit(0, 0, 4, "x"), edit(0, 2, 6, "y")];

    assert_eq!(changes(rope.slice(..), LineEnding::LF, &overlapping), None);
}

#[test]
fn several_edits_all_land_where_they_were_measured() {
    let text = "a a a\n";
    let edits = vec![edit(0, 0, 1, "one"), edit(0, 2, 3, "two"), edit(0, 4, 5, "three")];

    assert_eq!(edited_text(text, &edits).expect("fits"), "one two three\n");
}

#[test]
fn an_edit_across_lines_is_applied_whole() {
    let text = "fn a(\n) {}\n";
    assert_eq!(
        edited_text(
            text,
            &[TextEdit {
                range: Range {
                    start: Position { line: 0, character: 5 },
                    end: Position { line: 1, character: 0 },
                },
                new_text: String::new(),
            }]
        )
        .expect("fits"),
        "fn a() {}\n"
    );
}

#[test]
fn a_file_of_crlf_lines_stays_crlf() {
    let text = "a\r\nb\r\n";

    let edited = edited_text(text, &[edit(0, 0, 0, "x\n")]).expect("fits");

    assert_eq!(edited, "x\r\na\r\nb\r\n");
}

#[test]
fn a_file_on_disk_is_rewritten_in_place() {
    let dir = std::env::temp_dir().join(format!("keydo-apply-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("closed.rs");
    std::fs::write(&path, "let count = 1;\n").expect("write");

    let edited = edited_file(&path, &[edit(0, 4, 9, "total")]).expect("fits").expect("changed");
    write_edited(&path, &edited).expect("written");

    assert_eq!(std::fs::read_to_string(&path).expect("read"), "let total = 1;\n");
    std::fs::remove_dir_all(&dir).ok();
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "keydo-ops-{}-{name}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

#[test]
fn a_rename_moves_the_file() {
    let dir = scratch("rename");
    let from = dir.join("idle.rs");
    let to = dir.join("clock.rs");
    std::fs::write(&from, "pub struct Idle;\n").expect("write");

    rename(&from, &to, false, false).expect("moved");

    assert!(!from.exists(), "the old name is gone");
    assert_eq!(std::fs::read_to_string(&to).expect("read"), "pub struct Idle;\n");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_rename_refuses_to_clobber_unless_told_to() {
    let dir = scratch("clobber");
    let from = dir.join("a.rs");
    let to = dir.join("b.rs");
    std::fs::write(&from, "from\n").expect("write");
    std::fs::write(&to, "keep me\n").expect("write");

    let refused = rename(&from, &to, false, false);

    assert!(refused.is_err(), "the target is already there");
    assert_eq!(std::fs::read_to_string(&to).expect("read"), "keep me\n");

    rename(&from, &to, true, false).expect("overwrite was asked for");
    assert_eq!(std::fs::read_to_string(&to).expect("read"), "from\n");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_rename_into_a_directory_that_does_not_exist_makes_it() {
    let dir = scratch("nested");
    let from = dir.join("a.rs");
    let to = dir.join("deep/inside/b.rs");
    std::fs::write(&from, "x\n").expect("write");

    rename(&from, &to, false, false).expect("moved");

    assert!(to.exists());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_create_leaves_an_existing_file_alone() {
    let dir = scratch("create");
    let path = dir.join("there.rs");
    std::fs::write(&path, "mine\n").expect("write");

    create(&path, false, false).expect("no-op");

    assert_eq!(std::fs::read_to_string(&path).expect("read"), "mine\n");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_create_makes_an_empty_file_when_there_is_none() {
    let dir = scratch("create-new");
    let path = dir.join("new.rs");

    create(&path, false, false).expect("created");

    assert_eq!(std::fs::read_to_string(&path).expect("read"), "");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_rename_onto_an_existing_file_can_be_asked_to_do_nothing() {
    let dir = scratch("forgiven");
    let from = dir.join("a.rs");
    let to = dir.join("b.rs");
    std::fs::write(&from, "from\n").expect("write");
    std::fs::write(&to, "keep me\n").expect("write");

    assert!(!rename(&from, &to, false, true).expect("forgiven"), "nothing moved");

    assert_eq!(std::fs::read_to_string(&to).expect("read"), "keep me\n");
    assert!(from.exists(), "and the file stayed where it was");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_create_told_to_overwrite_empties_what_is_there() {
    let dir = scratch("overwrite");
    let path = dir.join("there.rs");
    std::fs::write(&path, "mine\n").expect("write");

    create(&path, true, false).expect("overwrite was asked for");

    assert_eq!(std::fs::read_to_string(&path).expect("read"), "");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_create_in_a_directory_that_does_not_exist_makes_it() {
    let dir = scratch("create-nested");
    let path = dir.join("deep/inside/new.rs");

    create(&path, false, false).expect("created");

    assert_eq!(std::fs::read_to_string(&path).expect("read"), "");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_delete_takes_the_file_off_disk() {
    let dir = scratch("delete-file");
    let path = dir.join("gone.rs");
    std::fs::write(&path, "bye\n").expect("write");

    delete(&path, false, false).expect("deleted");

    assert!(!path.exists());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_delete_of_a_directory_needs_to_be_told_it_is_recursive() {
    let dir = scratch("delete-dir");
    let tree = dir.join("module");
    std::fs::create_dir_all(&tree).expect("temp dir");
    std::fs::write(tree.join("mod.rs"), "pub mod a;\n").expect("write");

    assert!(delete(&tree, false, false).is_err(), "a directory is not a file");
    assert!(tree.exists());

    delete(&tree, true, false).expect("recursive was asked for");
    assert!(!tree.exists());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_delete_of_something_absent_is_an_error_unless_forgiven() {
    let dir = scratch("delete");
    let path = dir.join("gone.rs");

    assert!(delete(&path, false, false).is_err(), "nothing to delete");
    delete(&path, false, true).expect("forgiven");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn one_edit_that_does_not_fit_refuses_a_whole_file() {
    let dir = scratch("unfit");
    let path = dir.join("closed.rs");
    std::fs::write(&path, "short\n").expect("write");

    let refused = edited_file(&path, &[edit(0, 0, 1, "x"), edit(99, 0, 1, "?")])
        .expect_err("one edit off the end refuses the usable one alongside it");

    assert!(refused.to_string().contains("closed.rs"), "says which file: {refused}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_file_the_edits_leave_alone_is_not_rewritten() {
    let dir = scratch("no-op");
    let path = dir.join("same.rs");
    std::fs::write(&path, "let count = 1;\n").expect("write");

    let edited = edited_file(&path, &[edit(0, 4, 9, "count")]).expect("fits");

    assert!(edited.is_none(), "nothing to write is what stops a rename touching every file");
    std::fs::remove_dir_all(&dir).ok();
}

// ── Planning a buffer's edits ───────────────────────────────────────────

const BUFFER: BufferId = BufferId::new(7);

fn args(edits: &[TextEdit]) -> ApplyEditsArgs {
    ApplyEditsArgs {
        origin: Origin { buffer_id: BUFFER, source_generation: 0, epoch: 3 },
        edits: serde_json::to_string(edits).expect("serializable"),
        snippet: false,
        as_is: false,
    }
}

fn target(rope: &Rope, line_ending: LineEnding) -> Target<'_> {
    Target {
        origin: Origin { buffer_id: BUFFER, source_generation: 0, epoch: 3 },
        path: Some(Path::new("/w/a.rs")),
        rope,
        line_ending,
        cursor: 0,
    }
}

fn applied(rope: &Rope, planned: Planned) -> String {
    match planned {
        Planned::Apply(txn) => {
            let mut edited = rope.clone();
            assert!(txn.apply(&mut edited), "the transaction fits its own rope");
            edited.to_string()
        }
        Planned::NotMine | Planned::Unchanged | Planned::Stale => {
            panic!("expected an edit, got nothing to do")
        }
        Planned::Refused(message) => panic!("expected an edit, got: {message}"),
        Planned::Snippet { .. } => panic!("expected a plain edit, got a snippet"),
    }
}

#[test]
fn a_snippet_is_planned_as_the_last_edit_wherever_it_sorts() {
    let rope = Rope::from_str("f\nfn g() {}\n");
    let edits = [edit(1, 0, 0, "use x;\n"), edit(0, 0, 1, "f(${1:a})")];
    let args = ApplyEditsArgs { snippet: true, ..args(&edits) };

    let Planned::Snippet { changes, at, .. } = plan(target(&rope, LineEnding::LF), &args) else {
        panic!("a snippet");
    };

    assert_eq!(at, 0, "sorted ahead of the edit sent before it");
    assert_eq!((changes[at].0, changes[at].1), (0, 1));
}

fn snippet_stage(text: &str) -> Stage {
    let text = Buffer::from_rope_with_source(
        BufferSource::Memory { name: "snippet".into() },
        Rope::from_str(text),
        None,
    );
    Stage::new(engine::env(EditorConfig::default()), text, Arc::new(NoopDispatchSink))
}

/// Applies `edits` like `ApplyEdits`, last a snippet if `snippet`; returns the primary range.
fn apply_through(stage: &mut Stage, edits: &[TextEdit], snippet: bool) -> (usize, usize) {
    let origin = stage.read_only(Origin::active).unwrap();
    let edits = serde_json::to_string(edits).expect("json");
    let args = ApplyEditsArgs { origin, edits, snippet, as_is: false };
    stage.act_on(stage.main::<Editor>(), |editor, ctx| {
        let applied = apply_edits(editor, &ClapParams::new(args), ctx);
        assert!(applied.is_ok());
        let primary = editor.document().selection().primary();
        (primary.anchor, primary.head)
    })
}

fn staged_text(stage: &Stage) -> String {
    stage.env().buffers().get_from_handle(stage.buffer()).read().rope().to_string()
}

#[test]
fn a_completion_snippet_goes_in_with_its_first_tabstop_selected() {
    let mut stage = snippet_stage("f\n");

    let selected = apply_through(&mut stage, &[edit(0, 0, 1, "f(${1:a}, ${2:b})$0")], true);

    assert_eq!(staged_text(&stage), "f(a, b)\n");
    assert_eq!(selected, (2, 3));
    let editor = stage.main::<Editor>();
    let sessions = stage.read_only(|ctx| ctx.attached::<SnippetSession>(editor).count());
    assert_eq!(sessions, 1, "Tab moves on to `b`");
}

#[test]
fn an_import_sent_over_the_same_range_goes_in_ahead_of_the_snippet() {
    let mut stage = snippet_stage("\n");
    let edits = [edit(0, 0, 0, "use x;\n"), edit(0, 0, 0, "f(${1:a})")];

    let selected = apply_through(&mut stage, &edits, true);

    assert_eq!(staged_text(&stage), "use x;\nf(a)\n");
    assert_eq!(selected, (9, 10));
}

#[test]
fn a_placeholder_is_still_typed_over_once_the_deferred_import_lands() {
    let mut stage = snippet_stage("f\n");
    apply_through(&mut stage, &[edit(0, 0, 1, "f(${1:a}, ${2:b})")], true);

    apply_through(&mut stage, &[edit(0, 0, 0, "use x;\n")], false);
    stage.type_text("v");

    assert_eq!(staged_text(&stage), "use x;\nf(v, b)\n");
}

#[test]
fn a_snippet_takes_the_line_endings_and_indentation_of_its_buffer() {
    let mut stage = snippet_stage("\r\n");

    apply_through(&mut stage, &[edit(0, 0, 0, "if $1 {\n\t$0\n}")], true);

    assert_eq!(staged_text(&stage), "if  {\r\n    \r\n}\r\n");
}

#[test]
fn a_snippet_that_does_not_parse_goes_in_as_text() {
    let mut stage = snippet_stage("f\n");

    apply_through(&mut stage, &[edit(0, 0, 1, "f(${1:a")], true);

    assert_eq!(staged_text(&stage), "f(${1:a\n");
}

#[test]
fn a_buffers_own_edits_are_applied() {
    let rope = Rope::from_str("let count = 1;\n");

    let planned = plan(target(&rope, LineEnding::LF), &args(&[edit(0, 4, 9, "total")]));

    assert_eq!(applied(&rope, planned), "let total = 1;\n");
}

#[test]
fn another_buffers_edits_are_left_alone() {
    let rope = Rope::from_str("let count = 1;\n");
    let mut elsewhere = target(&rope, LineEnding::LF);
    elsewhere.origin.buffer_id = BufferId::new(8);

    let planned = plan(elsewhere, &args(&[edit(0, 4, 9, "total")]));

    assert!(matches!(planned, Planned::NotMine));
}

#[test]
fn edits_measured_against_an_older_version_are_dropped() {
    let rope = Rope::from_str("xlet count = 1;\n");
    let mut moved_on = target(&rope, LineEnding::LF);
    moved_on.origin.epoch = 4;

    let planned = plan(moved_on, &args(&[edit(0, 4, 9, "total")]));

    assert!(matches!(planned, Planned::Stale), "the buffer is not at the version named");
}

#[test]
fn edits_for_an_old_path_are_stale_even_with_the_same_text() {
    let rope = Rope::from_str("fn  main() {}\n");
    let mut moved = target(&rope, LineEnding::LF);
    moved.origin.source_generation += 1;
    let planned = plan(moved, &args(&[edit(0, 2, 4, " ")]));
    assert!(matches!(planned, Planned::Stale));
}

#[test]
fn edits_that_do_not_fit_are_reported_rather_than_dropped() {
    let rope = Rope::from_str("short\n");

    let planned = plan(target(&rope, LineEnding::LF), &args(&[edit(99, 0, 1, "?")]));

    let Planned::Refused(message) = planned else { panic!("expected a refusal") };
    assert!(message.contains("/w/a.rs"), "says which file: {message}");
}

#[test]
fn edits_that_cannot_be_read_are_reported_rather_than_dropped() {
    let rope = Rope::from_str("abcdef\n");
    let unreadable = ApplyEditsArgs { edits: "not json".to_string(), ..args(&[]) };

    let planned = plan(target(&rope, LineEnding::LF), &unreadable);

    assert!(matches!(planned, Planned::Refused(_)));
}

#[test]
fn a_crlf_buffer_gets_crlf_back() {
    let rope = Rope::from_str("fn a() {}\r\n");

    let planned = plan(
        target(&rope, LineEnding::Crlf),
        &args(&[edit(0, 0, 0, "use std::collections::HashMap;\n")]),
    );

    assert_eq!(applied(&rope, planned), "use std::collections::HashMap;\r\nfn a() {}\r\n");
}

#[test]
fn a_whole_document_rewrite_keeps_the_cursor_where_it_was() {
    let rope = Rope::from_str("fn a() {\nlet x = 1;\n}\n");
    let mut looking_at_x = target(&rope, LineEnding::LF);
    // The `x` on line 1.
    looking_at_x.cursor = 13;

    let planned = plan(
        looking_at_x,
        &args(&[TextEdit {
            range: Range {
                start: Position { line: 0, character: 0 },
                end: Position { line: 3, character: 0 },
            },
            new_text: "fn a() {\n    let x = 1;\n}\n".to_string(),
        }]),
    );

    let Planned::Apply(txn) = planned else { panic!("expected an edit") };
    let selection = txn.selection().expect("the cursor was put back").clone();
    let mut edited = rope.clone();
    assert!(txn.apply(&mut edited));
    let position = position::char_to_position(edited.slice(..), selection.primary().head);
    assert_eq!(position, Position { line: 1, character: 4 }, "the same line and column");
}

#[test]
fn a_cursor_past_the_end_of_a_rewrite_clamps_into_it() {
    let rope = Rope::from_str("a\nb\nc\n");
    let mut on_the_last_line = target(&rope, LineEnding::LF);
    on_the_last_line.cursor = 4;

    let planned = plan(
        on_the_last_line,
        &args(&[TextEdit {
            range: Range {
                start: Position { line: 0, character: 0 },
                end: Position { line: 3, character: 0 },
            },
            new_text: "a\n".to_string(),
        }]),
    );

    let Planned::Apply(txn) = planned else { panic!("expected an edit") };
    let selection = txn.selection().expect("the cursor was put back").clone();
    assert!(selection.primary().head <= 2, "inside the document that came back");
}

#[test]
fn an_ordinary_edit_leaves_the_cursor_to_the_changeset() {
    let rope = Rope::from_str("let count = 1;\n");

    let inside = plan(target(&rope, LineEnding::LF), &args(&[edit(0, 4, 9, "total")]));
    let Planned::Apply(txn) = inside else { panic!("expected an edit") };
    assert!(txn.selection().is_none());

    // Anchored at the start but stopping short of the end, so not a whole-document rewrite.
    let from_the_start = plan(target(&rope, LineEnding::LF), &args(&[edit(0, 0, 3, "const")]));
    let Planned::Apply(txn) = from_the_start else { panic!("expected an edit") };
    assert!(txn.selection().is_none(), "the cursor is not dragged to the front");
}

// ── Gathering a file's edits ────────────────────────────────────────────

fn edits_change(path: &str, edits: Vec<TextEdit>) -> Change {
    Change::Edits { path: PathBuf::from(path), version: None, edits }
}

#[test]
fn a_file_named_twice_has_its_edits_gathered_into_one_set() {
    let changes = vec![
        edits_change("/w/a.rs", vec![edit(0, 0, 3, "xxxxx")]),
        edits_change("/w/a.rs", vec![edit(0, 4, 7, "yyy")]),
    ];

    let merged = merged(&changes);

    assert_eq!(merged.len(), 1, "one set for one file");
    let Change::Edits { edits, .. } = &merged[0] else { panic!("expected edits") };
    assert_eq!(edited_text("abc def\n", edits).expect("fits"), "xxxxx yyy\n");
}

#[test]
fn the_first_version_a_file_is_named_under_is_the_one_kept() {
    let changes = vec![
        Change::Edits {
            path: PathBuf::from("/w/a.rs"),
            version: Some(1),
            edits: vec![edit(0, 0, 1, "a")],
        },
        Change::Edits {
            path: PathBuf::from("/w/a.rs"),
            version: Some(2),
            edits: vec![edit(0, 2, 3, "b")],
        },
    ];

    let merged = merged(&changes);

    let Change::Edits { version, .. } = &merged[0] else { panic!("expected edits") };
    assert_eq!(*version, Some(1), "the set is measured against the version it started from");
}

#[test]
fn different_files_are_left_as_they_came() {
    let changes = vec![
        edits_change("/w/a.rs", vec![edit(0, 0, 1, "a")]),
        edits_change("/w/b.rs", vec![edit(0, 0, 1, "b")]),
    ];

    assert_eq!(merged(&changes), changes);
}

#[test]
fn edits_are_not_gathered_across_a_file_operation() {
    let changes = vec![
        edits_change("/w/a.rs", vec![edit(0, 0, 1, "a")]),
        Change::Delete {
            path: PathBuf::from("/w/b.rs"),
            recursive: false,
            ignore_if_not_exists: false,
        },
        edits_change("/w/a.rs", vec![edit(0, 0, 1, "b")]),
    ];

    assert_eq!(merged(&changes), changes, "kept apart, and in the order they arrived");
}

// ── Putting a whole workspace edit into place ───────────────────────────

use std::sync::Arc;
use std::sync::Mutex;

use keydo_core::buffer::core::FileLoad;
use keydo_core::buffer::events::BufferRetargeted;
use keydo_core::buffer::events::Retarget;
use keydo_core::buffer::store::BufferStore;
use keydo_core::dispatch::DispatchMessage;
use keydo_core::dispatch::DispatchSink;
use serde_json::json;

use crate::wire::jsonrpc::Message;
use crate::wire::jsonrpc::RequestId;

/// Every notification the editor was asked to show the user, and every move announced.
#[derive(Default)]
struct Reported {
    notifications: Mutex<Vec<Notification>>,
    retargeted: Mutex<Vec<Retarget>>,
}

impl DispatchSink for Reported {
    fn dispatch(&self, message: DispatchMessage) {
        let DispatchMessage::Event(event) = message else { return };
        match event.into_payload::<UserNotification>() {
            Ok(notification) => {
                self.notifications.lock().expect("not poisoned").push(notification);
            }
            Err(event) => {
                if let Ok(retarget) = event.into_payload::<BufferRetargeted>() {
                    self.retargeted.lock().expect("not poisoned").push(retarget);
                }
            }
        }
    }
}

/// A runtime for workspace edits to land in, keeping what the user was told.
struct Bench {
    stage: Stage,
    reported: Arc<Reported>,
}

impl Bench {
    fn new() -> Self {
        let reported = Arc::new(Reported::default());
        let scratch = Buffer::from_rope_with_source(
            BufferSource::Memory { name: "scratch".into() },
            Rope::new(),
            None,
        );
        let env = engine::env(EditorConfig::default());
        Self { stage: Stage::new(env, scratch, reported.clone()), reported }
    }

    fn buffers(&self) -> &Arc<BufferStore> {
        self.stage.env().buffers()
    }

    /// The moves announced since last asked.
    fn retargeted(&self) -> Vec<Retarget> {
        std::mem::take(&mut *self.reported.retargeted.lock().expect("not poisoned"))
    }

    /// Opens `path` in a buffer at mutation epoch 0, the way a `didOpen` would have.
    fn open(&mut self, path: &Path) -> BufferId {
        let buffer = Buffer::from_rope_with_source(
            BufferSource::File { path: path.to_path_buf(), load: FileLoad::Complete },
            Rope::from_str("let count = 1;\n"),
            None,
        );
        let id = buffer.id();
        engine::insert(self.buffers(), buffer);
        id
    }

    fn text(&self, buffer_id: BufferId) -> String {
        self.buffers().get(buffer_id).expect("open").read().rope().to_string()
    }

    fn epoch(&self, buffer_id: BufferId) -> u64 {
        self.buffers().get(buffer_id).expect("open").read().history().mutation_epoch()
    }

    fn reported(&self) -> Vec<String> {
        self.reported
            .notifications
            .lock()
            .expect("not poisoned")
            .iter()
            .map(|notification| notification.message.clone())
            .collect()
    }

    fn put(
        &mut self,
        origin: Option<Origin>,
        changes: Vec<Change>,
    ) -> Result<HashMap<BufferId, u64>, String> {
        let resolved = ResolvedEdit { edit: WorkspaceEdit { changes }, origin, reply: None };
        self.stage.handle_windowless(|ctx| LspPlugin::default().put_edit(&resolved, ctx))
    }
}

fn apply(bench: &mut Bench, origin: Origin, changes: Vec<Change>) {
    let resolved =
        ResolvedEdit { edit: WorkspaceEdit { changes }, origin: Some(origin), reply: None };
    bench.stage.handle_windowless(|ctx| LspPlugin::default().answer_edit(&resolved, ctx));
}

#[test]
fn one_file_that_cannot_be_edited_stops_the_others_being_written() {
    let dir = scratch("all-or-nothing");
    let good = dir.join("good.rs");
    let bad = dir.join("bad.rs");
    std::fs::write(&good, "let count = 1;\n").expect("write");
    std::fs::write(&bad, "short\n").expect("write");
    let mut bench = Bench::new();
    let origin = bench.stage.read_only(Origin::active).unwrap();

    apply(
        &mut bench,
        origin,
        vec![
            Change::Edits {
                path: good.clone(),
                version: None,
                edits: vec![edit(0, 4, 9, "total")],
            },
            Change::Edits { path: bad, version: None, edits: vec![edit(99, 0, 1, "?")] },
        ],
    );

    assert_eq!(
        std::fs::read_to_string(&good).expect("read"),
        "let count = 1;\n",
        "the file that did fit was not written either"
    );
    let reported = bench.reported();
    assert_eq!(reported.len(), 1, "one refusal for the whole edit: {reported:?}");
    assert!(
        reported[0].starts_with("Nothing was changed:"),
        "says nothing happened: {}",
        reported[0]
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_deleted_files_buffer_leaves_the_store() {
    let dir = tempfile::tempdir().expect("scratch dir");
    let path = dir.path().join("gone.rs");
    std::fs::write(&path, "let count = 1;\n").expect("write");
    let mut bench = Bench::new();
    let buffer_id = bench.open(&path);

    let delete =
        Change::Delete { path: path.clone(), recursive: false, ignore_if_not_exists: false };
    bench.put(None, vec![delete]).expect("deleted");

    assert!(!path.exists());
    assert!(!bench.buffers().contains(buffer_id), "nothing is left holding a file that is gone");
}

#[test]
fn a_rename_onto_a_file_that_is_there_leaves_its_buffers_alone() {
    let dir = tempfile::tempdir().expect("scratch dir");
    let from = dir.path().join("a.rs");
    let to = dir.path().join("b.rs");
    std::fs::write(&from, "from\n").expect("write");
    std::fs::write(&to, "keep me\n").expect("write");
    let mut bench = Bench::new();
    let buffer_id = bench.open(&from);

    let rename =
        Change::Rename { from: from.clone(), to, overwrite: false, ignore_if_exists: true };
    bench.put(None, vec![rename]).expect("forgiven");

    assert_eq!(bench.buffers().holding_file(&from), [buffer_id], "it still saves to its own file");
    assert!(bench.retargeted().is_empty());
}

#[test]
fn a_rename_onto_an_open_file_is_refused() {
    let dir = tempfile::tempdir().expect("scratch dir");
    let from = dir.path().join("a.rs");
    let to = dir.path().join("b.rs");
    std::fs::write(&from, "from\n").expect("write");
    std::fs::write(&to, "keep me\n").expect("write");
    let mut bench = Bench::new();
    let moving = bench.open(&from);
    let held = bench.open(&to);

    let rename = Change::Rename {
        from: from.clone(),
        to: to.clone(),
        overwrite: true,
        ignore_if_exists: false,
    };
    let refused = bench.put(None, vec![rename]);

    assert!(refused.is_err());
    assert!(from.exists(), "nothing moved");
    assert_eq!(std::fs::read_to_string(&to).expect("read"), "keep me\n");
    assert_eq!(bench.buffers().holding_file(&from), [moving]);
    assert_eq!(bench.buffers().holding_file(&to), [held]);
    assert!(bench.retargeted().is_empty());
}

#[test]
fn a_preview_of_a_file_does_not_stop_a_rename_onto_it() {
    let dir = tempfile::tempdir().expect("scratch dir");
    let from = dir.path().join("a.rs");
    let to = dir.path().join("b.rs");
    std::fs::write(&from, "from\n").expect("write");
    std::fs::write(&to, "a\nb\n").expect("write");
    let mut bench = Bench::new();
    let moving = bench.open(&from);
    let preview = Buffer::builder().from_file(to.clone()).with_line_range(0..1).build();
    engine::insert(bench.buffers(), preview.expect("a preview"));

    let rename = Change::Rename { from, to: to.clone(), overwrite: true, ignore_if_exists: false };
    bench.put(None, vec![rename]).expect("moved");

    assert_eq!(bench.buffers().holding_file(&to), [moving]);
}

#[test]
fn a_directory_renamed_through_a_symlink_takes_its_buffers_along() {
    let dir = tempfile::tempdir().expect("scratch dir");
    let real = dir.path().join("real");
    std::fs::create_dir_all(real.join("src")).expect("mkdir");
    std::fs::write(real.join("src/main.rs"), "let count = 1;\n").expect("write");
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&real, &link).expect("a symlink");
    let mut bench = Bench::new();
    let buffer_id = bench.open(&link.join("src/main.rs"));

    let rename = Change::Rename {
        from: link.join("src"),
        to: link.join("lib"),
        overwrite: false,
        ignore_if_exists: false,
    };
    bench.put(None, vec![rename]).expect("moved");

    let moved = real.join("lib/main.rs").canonicalize().expect("it is there now");
    assert_eq!(bench.buffers().holding_file(&moved), [buffer_id]);
    let retargeted = bench.retargeted();
    assert_eq!(retargeted.iter().map(|moved| moved.buffer_id).collect::<Vec<_>>(), [buffer_id]);
    assert_eq!(retargeted[0].to, moved);
}

#[test]
fn a_deleted_directory_takes_the_buffers_inside_it() {
    let dir = tempfile::tempdir().expect("scratch dir");
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).expect("mkdir");
    let file = sub.join("inside.rs");
    std::fs::write(&file, "let count = 1;\n").expect("write");
    let mut bench = Bench::new();
    let buffer_id = bench.open(&file);

    let delete = Change::Delete { path: sub, recursive: true, ignore_if_not_exists: false };
    bench.put(None, vec![delete]).expect("deleted");

    assert!(!bench.buffers().contains(buffer_id));
}

#[test]
fn a_deleted_files_buffer_closes_with_the_servers_on_its_close_unless_a_window_shows_it() {
    let dir = tempfile::tempdir().expect("scratch dir");
    let (gone, shown) = (dir.path().join("gone.rs"), dir.path().join("shown.rs"));
    for path in [&gone, &shown] {
        std::fs::write(path, "let count = 1;\n").expect("write");
    }
    let mut bench = Bench::new();
    let (gone_id, shown_id) = (bench.open(&gone), bench.open(&shown));
    let _window = bench.buffers().lease(shown_id).expect("open");
    let mut plugin = LspPlugin::default();
    for (id, path) in [(gone_id, &gone), (shown_id, &shown)] {
        let path = canonical(path);
        crate::tests::track(&mut plugin, id, path.to_str().expect("utf-8"), Vec::new());
    }

    bench.stage.handle_windowless(|ctx| {
        plugin.close_deleted(&gone, vec![gone_id], ctx);
        plugin.close_deleted(&shown, vec![shown_id], ctx);
    });

    assert!(!bench.buffers().contains(gone_id));
    assert!(plugin.tracked.contains_key(&gone_id), "left for its `BufferClosed` to close");
    assert!(bench.buffers().contains(shown_id), "a window still shows it");
    assert!(!plugin.tracked.contains_key(&shown_id), "so it is closed here");
}

#[test]
fn saving_as_invalidates_a_pending_rename_before_any_file_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("old.rs");
    let new = dir.path().join("new.rs");
    let other = dir.path().join("other.rs");
    std::fs::write(&old, "let price = 1;\n").unwrap();
    std::fs::write(&other, "let count = 2;\n").unwrap();
    let mut bench = Bench::new();
    let id = bench.open(&old);
    let origin = Origin::of(&bench.buffers().get(id).unwrap().read());
    bench.stage.handle_windowless(|ctx| {
        SaveTarget::prepare(ctx.buffers(), id, new.clone()).unwrap().save(None, ctx).unwrap();
    });
    assert_eq!(bench.epoch(id), origin.epoch);

    let changes = [&other, &old].map(|path| Change::Edits {
        path: path.clone(),
        version: None,
        edits: vec![edit(0, 4, 9, "total")],
    });
    assert!(bench.put(Some(origin), changes.into()).is_err());
    assert_eq!(std::fs::read_to_string(old).unwrap(), "let price = 1;\n");
    assert_eq!(std::fs::read_to_string(other).unwrap(), "let count = 2;\n");
    assert_eq!(std::fs::read_to_string(new).unwrap(), "let count = 1;\n");
    assert_eq!(bench.text(id), "let count = 1;\n");
}

#[test]
fn a_versioned_edit_for_a_closed_document_never_falls_back_to_disk() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("closed.rs");
    std::fs::write(&path, "let price = 1;\n").unwrap();
    let change =
        Change::Edits { path: path.clone(), version: Some(0), edits: vec![edit(0, 4, 9, "total")] };
    assert!(Bench::new().put(None, vec![change]).is_err());
    assert_eq!(std::fs::read_to_string(path).unwrap(), "let price = 1;\n");
}

#[test]
fn a_version_the_server_named_is_what_the_buffer_is_held_to() {
    let path = PathBuf::from("/w/named.rs");
    let mut bench = Bench::new();
    let buffer_id = bench.open(&path);

    // The buffer and the request it answers are both at epoch 0; the server named 9.
    apply(
        &mut bench,
        Origin { buffer_id, source_generation: 0, epoch: 0 },
        vec![Change::Edits { path, version: Some(9), edits: vec![edit(0, 4, 9, "total")] }],
    );

    let reported = bench.reported();
    assert_eq!(reported.len(), 1, "expected a refusal: {reported:?}");
    assert!(
        reported[0].contains("changed while the server worked"),
        "the named version is not the buffer's: {}",
        reported[0]
    );
}

#[test]
fn without_a_version_the_asking_buffer_is_held_to_the_epoch_it_asked_at() {
    let path = PathBuf::from("/w/asking.rs");
    let mut bench = Bench::new();
    let buffer_id = bench.open(&path);

    // The buffer is at epoch 0, so it has moved on since the question went out at 9.
    apply(
        &mut bench,
        Origin { buffer_id, source_generation: 0, epoch: 9 },
        vec![Change::Edits { path, version: None, edits: vec![edit(0, 4, 9, "total")] }],
    );

    let reported = bench.reported();
    assert_eq!(reported.len(), 1, "expected a refusal: {reported:?}");
    assert!(
        reported[0].contains("changed while the server worked"),
        "the asking buffer is not where it was: {}",
        reported[0]
    );
}

#[test]
fn a_moved_buffer_is_reported_as_changed_even_when_the_edits_no_longer_fit() {
    let path = PathBuf::from("/w/moved.rs");
    let mut bench = Bench::new();
    let buffer_id = bench.open(&path);

    // Line 40 is past the end of the text as it stands, which a stale edit can easily name.
    apply(
        &mut bench,
        Origin { buffer_id, source_generation: 0, epoch: 9 },
        vec![Change::Edits { path, version: None, edits: vec![edit(40, 0, 1, "x")] }],
    );

    let reported = bench.reported();
    assert_eq!(reported.len(), 1, "expected a refusal: {reported:?}");
    assert!(reported[0].contains("changed while the server worked"), "{}", reported[0]);
}

#[test]
fn without_a_version_a_buffer_that_did_not_ask_is_held_to_its_own_epoch() {
    let path = PathBuf::from("/w/bystander.rs");
    let mut bench = Bench::new();
    let buffer_id = bench.open(&path);
    let asking = bench.open(Path::new("/w/asking.rs"));

    // Another buffer asked, and it was at epoch 9; this one is where it has always been.
    apply(
        &mut bench,
        Origin { buffer_id: asking, source_generation: 0, epoch: 9 },
        vec![Change::Edits { path, version: None, edits: vec![edit(0, 4, 9, "total")] }],
    );

    assert_eq!(bench.reported(), Vec::<String>::new());
    assert_eq!(bench.text(buffer_id), "let total = 1;\n");
}

#[test]
fn an_open_buffer_takes_the_edit_before_put_returns() {
    let path = PathBuf::from("/w/open.rs");
    let mut bench = Bench::new();
    let buffer_id = bench.open(&path);
    let base = bench.epoch(buffer_id);

    let produced = bench
        .put(
            Some(Origin { buffer_id, source_generation: 0, epoch: base }),
            vec![Change::Edits { path, version: None, edits: vec![edit(0, 4, 9, "total")] }],
        )
        .expect("made");

    assert_eq!(bench.text(buffer_id), "let total = 1;\n");
    assert_eq!(produced, HashMap::from([(buffer_id, base + 1)]), "the version it produced");
    assert_eq!(bench.epoch(buffer_id), base + 1);
}

#[test]
fn an_open_buffer_no_window_shows_is_edited() {
    let path = PathBuf::from("/w/hidden.rs");
    let mut bench = Bench::new();
    let buffer_id = bench.open(&path);

    // Nothing here has a window, let alone one focused on this buffer.
    let produced = bench
        .put(None, vec![Change::Edits { path, version: None, edits: vec![edit(0, 4, 9, "n")] }])
        .expect("made");

    assert_eq!(bench.text(buffer_id), "let n = 1;\n");
    assert!(produced.contains_key(&buffer_id));
    assert_eq!(bench.reported(), Vec::<String>::new());
}

#[test]
fn a_stale_open_buffer_is_reported_and_another_is_still_edited() {
    let (stale, fresh) = (PathBuf::from("/w/stale.rs"), PathBuf::from("/w/fresh.rs"));
    let mut bench = Bench::new();
    let stale_id = bench.open(&stale);
    let fresh_id = bench.open(&fresh);

    let refused = bench.put(
        None,
        vec![
            Change::Edits { path: stale, version: Some(9), edits: vec![edit(0, 4, 9, "a")] },
            Change::Edits { path: fresh, version: None, edits: vec![edit(0, 4, 9, "b")] },
        ],
    );

    let reported = bench.reported();
    assert_eq!(reported.len(), 1, "one failure: {reported:?}");
    assert!(reported[0].contains("stale.rs changed while the server worked"), "{reported:?}");
    assert_eq!(refused, Err(reported[0].clone()));
    assert_eq!(bench.text(stale_id), "let count = 1;\n", "the stale buffer is left alone");
    assert_eq!(bench.text(fresh_id), "let b = 1;\n", "and does not stop the other");
}

#[test]
fn an_edit_that_changes_an_open_buffer_not_at_all_is_not_a_failure() {
    let path = PathBuf::from("/w/same.rs");
    let mut bench = Bench::new();
    let buffer_id = bench.open(&path);
    let base = bench.epoch(buffer_id);

    let produced = bench.put(None, vec![Change::Edits { path, version: None, edits: Vec::new() }]);

    assert_eq!(produced, Ok(HashMap::new()), "nothing for a command to wait on");
    assert_eq!(bench.epoch(buffer_id), base, "no undo step for nothing");
    assert_eq!(bench.reported(), Vec::<String>::new());
}

/// Applies an edit a server asked for, and hands back every answer it was sent.
fn answers(bench: &mut Bench, changes: Vec<Change>) -> Vec<Message> {
    let (outgoing, mut wire) = tokio::sync::mpsc::unbounded_channel();
    let resolved = ResolvedEdit {
        edit: WorkspaceEdit { changes },
        origin: None,
        reply: Some(EditReply::new(RequestId::Number(7), outgoing)),
    };
    bench.stage.handle_windowless(|ctx| LspPlugin::default().answer_edit(&resolved, ctx));
    drop(resolved);
    std::iter::from_fn(|| wire.try_recv().ok()).collect()
}

#[test]
fn a_server_is_told_the_edit_it_asked_for_was_made() {
    let dir = scratch("told-made");
    let path = dir.join("closed.rs");
    std::fs::write(&path, "let count = 1;\n").expect("write");
    let mut bench = Bench::new();

    let answers = answers(
        &mut bench,
        vec![Change::Edits {
            path: path.clone(),
            version: None,
            edits: vec![edit(0, 4, 9, "total")],
        }],
    );

    assert_eq!(std::fs::read_to_string(&path).expect("read"), "let total = 1;\n");
    assert_eq!(answers, [Message::ok(RequestId::Number(7), json!({ "applied": true }))]);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_file_only_a_preview_shows_is_edited_on_disk() {
    let dir = scratch("previewed");
    let path = dir.join("previewed.rs");
    std::fs::write(&path, "let count = 1;\n").expect("write");
    let mut bench = Bench::new();
    let preview = Buffer::from_rope_with_source(
        BufferSource::File {
            path: path.clone(),
            load: FileLoad::Partial { line_range: 0..1, truncated: false },
        },
        Rope::from_str("let count = 1;\n"),
        None,
    );
    let preview_id = preview.id();
    engine::insert(bench.buffers(), preview);

    let answers = answers(
        &mut bench,
        vec![Change::Edits {
            path: path.clone(),
            version: None,
            edits: vec![edit(0, 4, 9, "total")],
        }],
    );

    assert_eq!(std::fs::read_to_string(&path).expect("read"), "let total = 1;\n");
    assert_eq!(bench.text(preview_id), "let count = 1;\n", "a slice of the file is not the file");
    assert_eq!(answers, [Message::ok(RequestId::Number(7), json!({ "applied": true }))]);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_server_is_told_why_the_edit_it_asked_for_was_not_made() {
    let dir = scratch("told-refused");
    let path = dir.join("short.rs");
    std::fs::write(&path, "short\n").expect("write");
    let mut bench = Bench::new();

    let answers = answers(
        &mut bench,
        vec![Change::Edits { path, version: None, edits: vec![edit(99, 0, 1, "?")] }],
    );

    let reported = bench.reported();
    assert_eq!(reported.len(), 1, "the user is told as before: {reported:?}");
    let expected = json!({ "applied": false, "failureReason": reported[0] });
    assert_eq!(answers, [Message::ok(RequestId::Number(7), expected)]);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_server_is_told_applied_only_after_the_open_buffer_changed() {
    let path = PathBuf::from("/w/told.rs");
    let mut bench = Bench::new();
    let buffer_id = bench.open(&path);

    let answers = answers(
        &mut bench,
        vec![Change::Edits { path, version: Some(0), edits: vec![edit(0, 4, 9, "total")] }],
    );

    assert_eq!(answers, [Message::ok(RequestId::Number(7), json!({ "applied": true }))]);
    assert_eq!(bench.text(buffer_id), "let total = 1;\n", "the buffer holds what was said");
}

#[test]
fn a_server_is_told_not_applied_when_an_open_buffer_moved_on() {
    let path = PathBuf::from("/w/moved.rs");
    let mut bench = Bench::new();
    let buffer_id = bench.open(&path);

    let answers = answers(
        &mut bench,
        vec![Change::Edits { path, version: Some(9), edits: vec![edit(0, 4, 9, "total")] }],
    );

    let reported = bench.reported();
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert!(reported[0].contains("changed while the server worked"), "{reported:?}");
    let expected = json!({ "applied": false, "failureReason": reported[0] });
    assert_eq!(answers, [Message::ok(RequestId::Number(7), expected)]);
    assert_eq!(bench.text(buffer_id), "let count = 1;\n");
}
