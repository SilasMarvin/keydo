use super::*;

#[test]
fn added_lines_classify_as_addition() {
    let hunks = compute_hunks(Some("a\nb\n"), "a\nx\ny\nb\n");
    assert_eq!(hunks.len(), 1);
    assert_eq!(hunks[0].kind, HunkKind::Added);
    assert_eq!(hunks[0].new_lines, 1..3);
    assert!(hunks[0].removed.is_empty());
}

#[test]
fn deleted_lines_classify_as_deletion() {
    let hunks = compute_hunks(Some("a\nb\nc\n"), "a\nc\n");
    assert_eq!(hunks.len(), 1);
    assert_eq!(hunks[0].kind, HunkKind::Deleted);
    assert!(hunks[0].new_lines.is_empty());
    assert_eq!(hunks[0].removed, vec!["b".to_string()]);
}

#[test]
fn changed_lines_classify_as_modification() {
    let hunks = compute_hunks(Some("a\nb\nc\n"), "a\nB\nc\n");
    assert_eq!(hunks.len(), 1);
    assert_eq!(hunks[0].kind, HunkKind::Modified);
    assert_eq!(hunks[0].new_lines, 1..2);
    assert_eq!(hunks[0].removed, vec!["b".to_string()]);
}

#[test]
fn file_not_in_base_is_all_additions() {
    let hunks = compute_hunks(None, "one\ntwo\nthree\n");
    assert_eq!(hunks.len(), 1);
    assert_eq!(hunks[0].kind, HunkKind::Added);
    assert_eq!(hunks[0].new_lines, 0..3);
}

#[test]
fn empty_new_file_has_no_hunks() {
    assert!(compute_hunks(None, "").is_empty());
}

#[test]
fn crlf_normalized_before_diffing() {
    // Same content, only line endings differ ⇒ no hunks.
    let hunks = compute_hunks(Some("a\r\nb\r\n"), "a\nb\n");
    assert!(hunks.is_empty(), "CRLF vs LF should normalize to no change, got {hunks:?}");
}

#[test]
fn normalize_lines_collapses_every_rope_line_break() {
    assert_eq!(normalize_lines("a\r\nb\r\n"), "a\nb\n", "CRLF is one break, not two");
    assert_eq!(
        normalize_lines("a\rb\u{000B}c\u{000C}d\u{0085}e\u{2028}f\u{2029}g"),
        "a\nb\u{000B}c\u{000C}d\u{0085}e\u{2028}f\u{2029}g",
        "only CR and CRLF are breaks the rope agrees with"
    );
    assert_eq!(normalize_lines("plain\ntext\n"), "plain\ntext\n");
}

#[test]
fn hunk_lines_index_the_buffers_rope_lines() {
    // A form feed is a break to neither ropey nor imara-diff, so the whole `a\u{000C}B`
    // is one line to both and the hunk's `new_lines` indexes the buffer's rope lines.
    let old = "a\u{000C}b\nc\n";
    let new = "a\u{000C}B\nc\n";
    let hunks = compute_hunks(Some(old), new);
    assert_eq!(hunks.len(), 1);
    assert_eq!(hunks[0].kind, HunkKind::Modified);

    let rope = ropey::Rope::from_str(new);
    let changed = hunks[0].new_lines.clone();
    assert_eq!(changed, 0..1);
    assert_eq!(
        rope.line(changed.start).to_string(),
        "a\u{000C}B\n",
        "hunk points at the changed line"
    );
}

#[test]
fn unified_regions_interleaves_removed_then_added_with_context() {
    // A one-line modification in the middle of a file, with 3 lines of context.
    let old = "a\nb\nc\nd\ne\n";
    let new = "a\nb\nC\nd\ne\n";
    let regions = unified_regions(Some(old), new, DEFAULT_CONTEXT);
    assert_eq!(regions.len(), 1);
    let rows = &regions[0].rows;

    // Context lines carry both numbers; the change is removed-then-added.
    let kinds: Vec<_> = rows.iter().map(|r| r.kind).collect();
    assert_eq!(
        kinds,
        vec![
            RowKind::Context, // a
            RowKind::Context, // b
            RowKind::Removed, // c
            RowKind::Added,   // C
            RowKind::Context, // d
            RowKind::Context, // e
        ]
    );
    let removed = rows.iter().find(|r| r.kind == RowKind::Removed).unwrap();
    assert_eq!(removed.text, "c");
    assert_eq!(removed.old_line, Some(3));
    assert_eq!(removed.new_line, None);
    let added = rows.iter().find(|r| r.kind == RowKind::Added).unwrap();
    assert_eq!(added.text, "C");
    assert_eq!(added.new_line, Some(3));
    assert_eq!(added.old_line, None);
}

#[test]
fn unified_regions_splits_distant_changes() {
    // Two changes far apart (> 2*context lines) form two regions.
    let old: String = (0..20).map(|i| format!("line{i}\n")).collect();
    let mut new_lines: Vec<String> = (0..20).map(|i| format!("line{i}")).collect();
    new_lines[1] = "CHANGED1".into();
    new_lines[18] = "CHANGED2".into();
    let new: String = new_lines.iter().map(|l| format!("{l}\n")).collect();

    let regions = unified_regions(Some(&old), &new, DEFAULT_CONTEXT);
    assert_eq!(regions.len(), 2, "distant changes should not merge");
    assert!(regions[0].rows.iter().any(|r| r.text == "CHANGED1"));
    assert!(regions[1].rows.iter().any(|r| r.text == "CHANGED2"));
}

#[test]
fn unified_regions_new_file_is_all_added() {
    let regions = unified_regions(None, "x\ny\n", DEFAULT_CONTEXT);
    assert_eq!(regions.len(), 1);
    assert!(regions[0].rows.iter().all(|r| r.kind == RowKind::Added));
    assert_eq!(regions[0].rows.len(), 2);
}

#[test]
fn unified_regions_unchanged_file_has_no_regions() {
    assert!(unified_regions(Some("a\nb\n"), "a\nb\n", DEFAULT_CONTEXT).is_empty());
}

#[test]
fn unified_regions_full_deletion_is_all_removed() {
    let regions = unified_regions(Some("a\nb\nc\n"), "", DEFAULT_CONTEXT);
    assert_eq!(regions.len(), 1);
    assert!(regions[0].rows.iter().all(|r| r.kind == RowKind::Removed));
    assert_eq!(regions[0].rows.len(), 3);
}

mod base;
