use std::io::ErrorKind;
use std::io::Write;

use keydo_types::WindowId;
use ropey::Rope;
use tempfile::NamedTempFile;

use super::Buffer;
use super::BufferBuilderError;
use super::BufferRefreshError;
use super::BufferSource;
use super::EditRejected;
use super::FileLoad;
use super::FileReadError;
use super::RefreshCause;
use super::from_reader;
use crate::catalog::Entry;
use crate::config::EditorConfig;
use crate::indent::IndentStyle;
use crate::indent::Indentation;
use crate::indent::TabWidth;
use crate::line_ending::LineEnding;
use crate::mark::MarkNamespace;
use crate::selection::Selection;
use crate::syntax::LanguageRegistry;
use crate::syntax::config::LanguageConfig;
use crate::transaction::ChangeSet;
use crate::transaction::Transaction;

const WINDOW: WindowId = WindowId::new(1);

struct TestMarks;

impl MarkNamespace for TestMarks {
    const NAME: &'static str = "test.buffer.marks";
    type Payload = ();
}

fn memory(text: &str) -> Buffer {
    Buffer::builder().from_rope("apply-test", Rope::from_str(text)).build().expect("build")
}

#[test]
fn a_change_ends_after_its_text_and_the_nearest_to_the_cursor_counts() {
    let rope = Rope::from_str("one two three");
    let changes = [(0, 3, Some("1".into())), (8, 13, Some("3333".into()))];
    let changes = Transaction::change(&rope, changes.into_iter()).changes().clone();
    let mut after = rope.clone();
    assert!(changes.apply(&mut after));

    assert_eq!(super::end_of_change(&changes, 0, after.slice(..)), Some(1));
    assert_eq!(super::end_of_change(&changes, 2, after.slice(..)), Some(1));
    assert_eq!(super::end_of_change(&changes, 13, after.slice(..)), Some(10));
    assert_eq!(super::end_of_change(&ChangeSet::new("a".into()), 0, after.slice(..)), None);
}

#[test]
fn the_change_at_the_primary_cursor_counts_when_an_earlier_one_ends_beside_its_line() {
    let rope = Rope::from_str("aaaa\nbbbb\n");
    let changes = [(4, 4, Some("\n".into())), (9, 9, Some("\n".into()))];
    let opened = Transaction::change(&rope, changes.into_iter());
    let mut after = rope.clone();
    assert!(opened.changes().apply(&mut after));

    assert_eq!(super::end_of_change(opened.changes(), 11, after.slice(..)), Some(11));
}

#[test]
fn a_change_on_the_cursor_s_line_is_nearer_than_one_starting_the_next() {
    let rope = Rope::from_str("aaaa\nbbbb\n");
    let changes = [(0, 0, Some("  ".into())), (5, 5, Some("  ".into()))];
    let indented = Transaction::change(&rope, changes.into_iter());
    let mut after = rope.clone();
    assert!(indented.changes().apply(&mut after));

    assert_eq!(super::end_of_change(indented.changes(), 5, after.slice(..)), Some(2));
    assert_eq!(super::end_of_change(indented.changes(), 7, after.slice(..)), Some(9));
}

#[test]
fn leaving_an_empty_scratch_buffer_nothing_was_done_in_is_no_access() {
    let mut scratch = memory("");
    scratch.record_left(&Selection::point(0), WINDOW, false);
    assert_eq!(scratch.last_access(), None);

    scratch.record_shown();
    scratch.record_left(&Selection::point(0), WINDOW, false);
    assert!(scratch.last_access().is_some(), "one that was asked for");
}

#[test]
fn a_caret_between_chars_is_left_where_it_is_drawn() {
    let mut buffer = memory("abcdef");
    for (between_chars, position) in [(true, 3), (false, 2)] {
        buffer.record_left(&Selection::single(0, 3), WINDOW, between_chars);
        assert_eq!(buffer.last_access().map(|access| access.position), Some(position));
    }
}

#[test]
fn an_edit_no_window_made_moves_the_last_access_and_is_no_last_edit() {
    let mut buffer = memory("one two\n");
    buffer.record_left(&Selection::point(4), WINDOW, false);
    let accessed = buffer.last_access().expect("accessed");

    let changes = change(buffer.rope(), 0, 0, Some(">> "));
    let epoch = buffer.history().mutation_epoch();
    buffer.apply(&changes, epoch, &LanguageRegistry::default()).expect("applies");

    let moved = buffer.last_access().expect("accessed");
    assert_eq!((moved.at, moved.position), (accessed.at, 7));
    assert_eq!(buffer.last_edit(), None);
}

fn change(rope: &Rope, from: usize, to: usize, text: Option<&str>) -> ChangeSet {
    Transaction::change(rope, [(from, to, text.map(Into::into))].into_iter()).changes().clone()
}

#[test]
fn apply_commits_history_marks_and_announces_without_a_window() {
    let mut buffer = memory("hello world");
    let mark = buffer
        .marks
        .get_mut::<TestMarks>()
        .insert(keydo_stdx::range::Range { start: 6, end: 11 }, ());
    let base = buffer.history.mutation_epoch();
    let changes = change(&buffer.rope, 0, 0, Some("ab"));

    let epoch = buffer.apply(&changes, base, &LanguageRegistry::default()).expect("applies");

    assert_eq!(buffer.rope.to_string(), "abhello world");
    assert_eq!(epoch, buffer.history.mutation_epoch());
    assert!(epoch > base);
    assert_eq!(buffer.history.current_revision().index(), 1, "its own undo step");
    assert_eq!(
        buffer.marks.resolve(mark).map(|mark| mark.range),
        Some(keydo_stdx::range::Range { start: 8, end: 13 })
    );
    let edits = buffer.take_pending_edits();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].window, None);
    assert_eq!(edits[0].typed_in, None);
    assert_eq!(edits[0].version, epoch, "the announcement carries the returned epoch");
    assert_eq!(edits[0].changes, changes);
}

#[test]
fn apply_rejects_a_stale_base_epoch_and_changes_nothing() {
    let mut buffer = memory("ab");
    let base = buffer.history.mutation_epoch();
    let first = change(&buffer.rope, 0, 1, Some("z"));
    let late = change(&buffer.rope, 1, 1, Some("X"));
    let epoch = buffer.apply(&first, base, &LanguageRegistry::default()).expect("applies");
    let _ = buffer.take_pending_edits();

    assert_eq!(
        buffer.apply(&late, base, &LanguageRegistry::default()),
        Err(EditRejected::Stale { base_epoch: base, epoch }),
        "the changes still fit the rope, but were measured at text that is gone"
    );
    assert_eq!(buffer.rope.to_string(), "zb");
    assert_eq!(buffer.history.mutation_epoch(), epoch);
    assert!(buffer.take_pending_edits().is_empty());
}

#[test]
fn apply_rejects_changes_that_do_not_fit_and_changes_nothing() {
    let mut buffer = memory("hello");
    let mark = buffer
        .marks
        .get_mut::<TestMarks>()
        .insert(keydo_stdx::range::Range { start: 1, end: 3 }, ());
    let base = buffer.history.mutation_epoch();
    let changes = change(&Rope::from_str("a much longer document"), 0, 1, None);

    assert_eq!(
        buffer.apply(&changes, base, &LanguageRegistry::default()),
        Err(EditRejected::DoesNotFit)
    );
    assert_eq!(buffer.rope.to_string(), "hello");
    assert_eq!(buffer.history.mutation_epoch(), base);
    assert!(buffer.history.at_root());
    assert_eq!(
        buffer.marks.resolve(mark).map(|mark| mark.range),
        Some(keydo_stdx::range::Range { start: 1, end: 3 })
    );
    assert!(buffer.take_pending_edits().is_empty());
}

#[test]
fn apply_of_nothing_is_empty_and_announces_nothing() {
    let mut buffer = memory("hello");
    let base = buffer.history.mutation_epoch();
    let nothing = ChangeSet::new(buffer.rope.slice(..));

    assert_eq!(
        buffer.apply(&nothing, base, &LanguageRegistry::default()),
        Err(EditRejected::Empty)
    );
    assert_eq!(buffer.history.mutation_epoch(), base);
    assert!(buffer.history.at_root());
    assert!(buffer.take_pending_edits().is_empty());
}

#[test]
fn file_builder_line_range_extracts_slice() {
    let mut file = NamedTempFile::new().expect("temp file");
    write!(file, "line0\nline1\nline2\nline3\n").expect("write temp file");
    let path = file.path().to_path_buf();

    let buffer =
        Buffer::builder().from_file(path).with_line_range(1..3).build().expect("line range build");

    assert_eq!(buffer.rope.to_string(), "line1\nline2\n");
    match buffer.source {
        BufferSource::File { load: FileLoad::Partial { line_range, truncated }, .. } => {
            assert_eq!(line_range, 1..3);
            assert!(truncated);
        }
        _ => panic!("expected file partial load"),
    }
}

#[test]
fn file_builder_line_range_not_truncated_for_short_file() {
    let mut file = NamedTempFile::new().expect("temp file");
    write!(file, "line0\nline1\n").expect("write temp file");
    let path = file.path().to_path_buf();

    let buffer =
        Buffer::builder().from_file(path).with_line_range(0..10).build().expect("line range build");

    assert_eq!(buffer.rope.to_string(), "line0\nline1\n");
    match buffer.source {
        BufferSource::File { load: FileLoad::Partial { truncated, .. }, .. } => {
            assert!(!truncated);
        }
        _ => panic!("expected file partial load"),
    }
}

#[test]
fn file_builder_max_bytes_truncates() {
    let mut file = NamedTempFile::new().expect("temp file");
    write!(file, "abcdefghijklmnopqrstuvwxyz").expect("write temp file");
    let path = file.path().to_path_buf();

    let buffer = Buffer::builder()
        .from_file(path)
        .with_line_range(0..100)
        .with_max_bytes(8)
        .build()
        .expect("max bytes build");

    assert!(buffer.rope.len_bytes() <= 8);
    match buffer.source {
        BufferSource::File { load: FileLoad::Partial { truncated, .. }, .. } => {
            assert!(truncated);
        }
        _ => panic!("expected file partial load"),
    }
}

#[test]
fn encoding_detection_honours_the_end_of_a_short_file() {
    let (text, _, binary) = from_reader(&mut &b"caf\xe9"[..], None).unwrap();
    assert!(!binary);
    assert_eq!(text, "café");
}

#[test]
fn malformed_bom_tagged_text_is_rejected_before_editing() {
    for mut bytes in [&b"\xef\xbb\xbf\xff"[..], &b"\xff\xfe\x41"[..]] {
        assert!(
            matches!(from_reader(&mut bytes, None), Err(err) if err.kind() == ErrorKind::InvalidData)
        );
    }
}

#[test]
fn file_builder_detects_binary() {
    let mut file = NamedTempFile::new().expect("temp file");
    file.write_all(b"hello\0world").expect("write temp file");
    let path = file.path().to_path_buf();

    let err = Buffer::builder().from_file(path).with_line_range(0..10).with_max_bytes(64).build();

    match err {
        Err(BufferBuilderError::ReadingFile { source: FileReadError::Binary { .. }, .. }) => {}
        _ => panic!("expected binary file error"),
    }
}

#[test]
fn refresh_replaces_rope_with_disk_contents() {
    let mut file = NamedTempFile::new().expect("temp file");
    writeln!(file, "first").expect("write temp file");
    let path = file.path().to_path_buf();

    let mut buffer = Buffer::builder().from_file(path.clone()).build().expect("build buffer");
    assert_eq!(buffer.rope.to_string(), "first\n");

    writeln!(file, "second").expect("rewrite temp file");
    let before = buffer.history.mutation_epoch();
    buffer.refresh_from_disk(&LanguageRegistry::default()).expect("refresh");
    assert_eq!(buffer.rope.to_string(), "first\nsecond\n");
    assert!(buffer.saved_stamp.is_some());
    assert!(
        buffer.history.mutation_epoch() > before,
        "anything measured against the old text is stale"
    );
}

#[test]
fn refresh_promotes_partial_to_complete_load() {
    let mut file = NamedTempFile::new().expect("temp file");
    write!(file, "line0\nline1\nline2\nline3\n").expect("write temp file");
    let path = file.path().to_path_buf();

    let mut buffer = Buffer::builder()
        .from_file(path.clone())
        .with_line_range(1..2)
        .build()
        .expect("partial build");
    assert_eq!(buffer.rope.to_string(), "line1\n");

    buffer.refresh_from_disk(&LanguageRegistry::default()).expect("refresh");
    assert_eq!(buffer.rope.to_string(), "line0\nline1\nline2\nline3\n");
    match buffer.source {
        BufferSource::File { load: FileLoad::Complete, .. } => {}
        _ => panic!("refresh should promote partial load to complete"),
    }
}

#[test]
fn a_reload_matches_the_file_so_the_buffer_is_unmodified() {
    let mut file = NamedTempFile::new().expect("temp file");
    writeln!(file, "on disk").expect("write temp file");
    let mut buffer = Buffer::builder().from_file(file.path().into()).build().expect("build");
    let base = buffer.history.mutation_epoch();
    buffer
        .apply(&change(&buffer.rope, 0, 0, Some("a")), base, &LanguageRegistry::default())
        .unwrap();
    assert!(buffer.is_modified());

    buffer.refresh_from_disk(&LanguageRegistry::default()).expect("refresh");
    assert!(!buffer.is_modified());

    let base = buffer.history.mutation_epoch();
    buffer
        .apply(&change(&buffer.rope, 0, 0, Some("b")), base, &LanguageRegistry::default())
        .unwrap();
    assert!(buffer.is_modified());
}

#[test]
fn a_modified_change_is_taken_once_per_flip() {
    let mut buffer =
        Buffer::builder().from_rope("scratch", Rope::from("x")).build().expect("build");
    assert_eq!(buffer.take_modified_change(), None, "a new buffer is unmodified");

    let base = buffer.history.mutation_epoch();
    buffer
        .apply(&change(&buffer.rope, 0, 0, Some("a")), base, &LanguageRegistry::default())
        .unwrap();
    let base = buffer.history.mutation_epoch();
    buffer
        .apply(&change(&buffer.rope, 0, 0, Some("b")), base, &LanguageRegistry::default())
        .unwrap();
    assert_eq!(buffer.take_modified_change(), Some(true));
    assert_eq!(buffer.take_modified_change(), None, "already taken");

    while buffer.undo(WINDOW, &LanguageRegistry::default()).is_some() {}
    assert_eq!(buffer.take_modified_change(), Some(false));
}

#[test]
fn a_reload_is_one_undoable_edit() {
    let mut file = NamedTempFile::new().expect("temp file");
    write!(file, "one\ntwo\nthree\n").expect("write temp file");
    let mut buffer = Buffer::builder().from_file(file.path().into()).build().expect("build");
    let _ = buffer.take_pending_edits();
    std::fs::write(file.path(), "one\n2\nthree\n").expect("change it on disk");

    buffer.refresh_from_disk(&LanguageRegistry::default()).expect("refresh");

    assert_eq!(buffer.rope.to_string(), "one\n2\nthree\n");
    assert!(!buffer.is_modified());
    assert_eq!(buffer.take_pending_edits().len(), 1, "announced like any other edit");
    buffer.undo(WINDOW, &LanguageRegistry::default()).expect("the reload undoes");
    assert_eq!(buffer.rope.to_string(), "one\ntwo\nthree\n");
    assert!(buffer.is_modified(), "back to text that is no longer on disk");
}

#[test]
fn a_mark_outside_what_a_reload_changes_stays_put() {
    let mut file = NamedTempFile::new().expect("temp file");
    write!(file, "one\ntwo\nthree\n").expect("write temp file");
    let mut buffer = Buffer::builder().from_file(file.path().into()).build().expect("build");
    let three = keydo_stdx::range::Range { start: 8, end: 13 };
    let mark = buffer.marks.get_mut::<TestMarks>().insert(three, ());
    std::fs::write(file.path(), "zero\none\ntwo\nthree\n").expect("change it on disk");

    buffer.refresh_from_disk(&LanguageRegistry::default()).expect("refresh");

    let range = buffer.marks.resolve(mark).expect("kept").range;
    assert_eq!(buffer.rope.slice(range.start..range.end).to_string(), "three", "moved with it");
}

#[test]
fn refresh_resets_to_empty_when_file_deleted() {
    let file = NamedTempFile::new().expect("temp file");
    let path = file.path().to_path_buf();
    let mut buffer = Buffer::builder().from_file(path.clone()).build().expect("build buffer");
    assert!(buffer.exists);

    drop(file);
    buffer.refresh_from_disk(&LanguageRegistry::default()).expect("refresh");
    assert_eq!(buffer.rope.to_string(), "");
    assert!(!buffer.exists);
    assert!(buffer.language.is_none());
}

#[test]
fn refresh_skips_memory_buffer() {
    let mut buffer = Buffer::builder()
        .from_rope("scratch", Rope::from_str("hello"))
        .build()
        .expect("memory build");

    buffer
        .refresh_from_disk(&LanguageRegistry::default())
        .expect("refresh of a memory buffer is a silent Ok");
    assert_eq!(buffer.rope.to_string(), "hello");
}

#[test]
fn refresh_rejects_now_binary_file() {
    let mut file = NamedTempFile::new().expect("temp file");
    writeln!(file, "hello").expect("write temp file");
    let path = file.path().to_path_buf();

    let mut buffer = Buffer::builder().from_file(path.clone()).build().expect("build buffer");
    assert_eq!(buffer.rope.to_string(), "hello\n");

    file.write_all(b"\0world").expect("overwrite with binary");
    match buffer.refresh_from_disk(&LanguageRegistry::default()) {
        Err(BufferRefreshError { source: RefreshCause::Binary, .. }) => {}
        other => panic!("expected binary file error, got {other:?}"),
    }
}

fn built_in_languages() -> LanguageRegistry {
    LanguageRegistry::new(LanguageConfig::bundled()).expect("built-in languages load")
}

fn rust_file(text: &str) -> tempfile::NamedTempFile {
    let mut file = tempfile::Builder::new().suffix(".rs").tempfile().expect("temp file");
    write!(file, "{text}").expect("write temp file");
    file
}

#[test]
fn a_buffer_indents_like_its_file() {
    let file = rust_file("fn a() {\n\tb();\n}\n");
    let buffer = Buffer::builder().from_file(file.path().into()).build().expect("build");

    let indentation = buffer.indentation(&EditorConfig::default());
    assert_eq!(indentation.style(), IndentStyle::Tabs);
}

#[test]
fn a_file_that_shows_no_style_indents_like_its_language() {
    let languages = built_in_languages();
    let file = rust_file("fn a() {}\n");
    let buffer = Buffer::builder()
        .from_file(file.path().into())
        .with_languages(&languages)
        .build()
        .expect("build");

    let tabs = Indentation::tabs(TabWidth::new(8).expect("1 to 16"));
    let editor = EditorConfig { indentation: tabs, ..EditorConfig::default() };
    let indentation = buffer.indentation(&editor);
    assert_eq!((indentation.style(), indentation.tab_columns()), (IndentStyle::spaces(4), 8));
}

#[test]
fn a_reload_detects_again() {
    let file = rust_file("fn a() {\n\tb();\n}\n");
    let mut buffer = Buffer::builder().from_file(file.path().into()).build().expect("build");
    std::fs::write(file.path(), "fn a() {\n  b();\n}\n").expect("change it on disk");

    buffer.refresh_from_disk(&LanguageRegistry::default()).expect("refresh");

    let indentation = buffer.indentation(&EditorConfig::default());
    assert_eq!(indentation.style(), IndentStyle::spaces(2));
}

#[test]
fn a_manual_indent_style_survives_a_reload() {
    let file = rust_file("fn a() {\n\tb();\n}\n");
    let mut buffer = Buffer::builder().from_file(file.path().into()).build().expect("build");
    buffer.set_indent_override(Some(IndentStyle::spaces(3)));
    std::fs::write(file.path(), "fn a() {\n\tc();\n}\n").expect("change it on disk");

    buffer.refresh_from_disk(&LanguageRegistry::default()).expect("refresh");

    let editor = EditorConfig::default();
    assert_eq!(buffer.indentation(&editor).style(), IndentStyle::spaces(3));
    buffer.set_indent_override(None);
    assert_eq!(buffer.indentation(&editor).style(), IndentStyle::Tabs, "back to the file's");
}

#[test]
fn a_file_not_in_the_editorconfig_charset_opens_as_detected() {
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(dir.path().join(".editorconfig"), "root = true\n[*]\ncharset = utf-8\n")
        .expect("write");
    let path = dir.path().join("notes.txt");
    std::fs::write(&path, b"caf\xe9 au lait\n").expect("write");
    let buffer = Buffer::builder().from_file(path).build().expect("opens");
    assert_eq!(buffer.rope().to_string(), "café au lait\n");
    assert_eq!(buffer.encoding, encoding_rs::WINDOWS_1252);
}

#[test]
fn a_byte_order_mark_outranks_the_editorconfig_charset() {
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(dir.path().join(".editorconfig"), "root = true\n[*]\ncharset = latin1\n")
        .expect("write");
    let path = dir.path().join("notes.txt");
    std::fs::write(&path, "\u{feff}π\n").expect("write");
    let buffer = Buffer::builder().from_file(path).build().expect("opens");
    assert_eq!(buffer.rope().to_string(), "π\n");
    assert_eq!((buffer.encoding, buffer.has_bom), (encoding_rs::UTF_8, true));
}

#[test]
fn editorconfig_outranks_the_text_and_names_the_line_ending() {
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(
        dir.path().join(".editorconfig"),
        "root = true\n[*.rs]\nindent_style = space\nindent_size = 2\nend_of_line = crlf\n",
    )
    .expect("write");
    let path = dir.path().join("main.rs");
    std::fs::write(&path, "fn a() {\n\tb();\n}\n").expect("write");

    let mut buffer = Buffer::builder().from_file(path.clone()).build().expect("build");
    let editor = EditorConfig::default();
    let indentation = buffer.indentation(&editor);
    assert_eq!((indentation.style(), indentation.tab_columns()), (IndentStyle::spaces(2), 2));
    assert_eq!(buffer.line_ending(), LineEnding::Crlf);

    std::fs::write(dir.path().join(".editorconfig"), "root = true\n").expect("write");
    std::fs::write(&path, "fn a() {\n\tc();\n}\n").expect("write");
    buffer.refresh_from_disk(&LanguageRegistry::default()).expect("refresh");
    assert_eq!(buffer.indentation(&editor).style(), IndentStyle::Tabs, "read again on reload");
}

#[test]
fn editorconfig_spaces_without_a_size_keep_the_language_width() {
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(dir.path().join(".editorconfig"), "root = true\n[*]\nindent_style = space\n")
        .expect("write");
    let path = dir.path().join("notes.md");
    std::fs::write(&path, "# Notes\n").expect("write");
    let languages = built_in_languages();
    let buffer =
        Buffer::builder().from_file(path).with_languages(&languages).build().expect("build");

    let indentation = buffer.indentation(&EditorConfig::default());
    let tab_width = EditorConfig::default().indentation.tab_columns();
    assert_eq!(
        (indentation.style(), indentation.tab_columns()),
        (IndentStyle::spaces(2), tab_width),
        "the tab width is the editor's, which no language sets"
    );
}
