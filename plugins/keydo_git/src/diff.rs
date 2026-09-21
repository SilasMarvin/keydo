//! Line-diff between a buffer and a [`DiffBase`], the single axis every diff feature
//! (inline overlay, gutter signs, hunk navigation) reads from.

use std::ops::Range;
use std::path::Path;

use gix::diff::blob::Algorithm;
use gix::diff::blob::Sink;
use gix::diff::blob::diff;
use gix::diff::blob::intern::InternedInput;
use gix::diff::blob::sources::lines;

use crate::repo::BaseBlob;
use crate::repo::old_bytes_for_base;

/// What a buffer's changes are measured against. The single configurable axis; changing
/// it recomputes every buffer's hunks. Only bases where the *live buffer* is one side make
/// sense here — "staged vs HEAD" (neither side is the buffer) belongs to the status
/// surface, not the inline diff.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum DiffBase {
    /// Buffer vs the `HEAD` blob — the working-tree "dirty changes" view.
    #[default]
    Head,
    /// Buffer vs `merge_base(HEAD, <branch>)` — "what this branch changed".
    Branch(String),
    /// Buffer vs the index blob — unstaged changes only.
    Index,
    /// Buffer vs an arbitrary revision's blob.
    Rev(String),
}

impl DiffBase {
    /// Parse a base spec: `head`, `index`, `branch:<name>`, `rev:<ref>`, or a bare ref
    /// (treated as a revision). Used by the comparison actions' `base` parameter.
    pub fn parse(spec: &str) -> Self {
        let spec = spec.trim();
        match spec.split_once(':') {
            Some(("branch", name)) => DiffBase::Branch(name.to_string()),
            Some(("rev", r)) => DiffBase::Rev(r.to_string()),
            _ => match spec.to_ascii_lowercase().as_str() {
                "head" => DiffBase::Head,
                "index" => DiffBase::Index,
                _ => DiffBase::Rev(spec.to_string()),
            },
        }
    }

    /// A short label for the status line / pickers.
    pub fn label(&self) -> String {
        match self {
            DiffBase::Head => "HEAD".to_string(),
            DiffBase::Branch(b) => format!("…{b}"),
            DiffBase::Index => "index".to_string(),
            DiffBase::Rev(r) => r.clone(),
        }
    }
}

/// Rewrite every line break ropey recognizes to a bare `\n`.
///
/// imara-diff splits on `\n` alone; a rope also splits on CR and CRLF. Every
/// line number this module emits ends up indexing a rope, so the two have to break in the
/// same places. Swapping break for break keeps the indices aligned, though byte offsets do
/// shift for the multi-byte ones.
pub fn normalize_lines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            // CRLF is one break, so eat the LF with it.
            '\u{000D}' => {
                chars.next_if_eq(&'\u{000A}');
                out.push('\n');
            }
            _ => out.push(ch),
        }
    }
    out
}

/// How a hunk changes the buffer relative to the base.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HunkKind {
    Added,
    Modified,
    Deleted,
}

/// One diff hunk in buffer coordinates. `new_lines` are the buffer's (post-change) doc
/// lines to highlight — empty for a pure deletion, but its `start` still marks the gap
/// where removed text belongs. `removed` holds the base lines that were replaced or
/// deleted (empty for a pure addition).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffHunk {
    pub kind: HunkKind,
    pub new_lines: Range<usize>,
    pub removed: Vec<String>,
}

/// Collects diff hunks from imara-diff's sink callbacks. `old_lines` is the base side,
/// split identically to the interned input so `before` token ranges index into it.
struct HunkSink<'a> {
    old_lines: &'a [&'a str],
    hunks: Vec<DiffHunk>,
}

impl Sink for HunkSink<'_> {
    type Out = Vec<DiffHunk>;

    fn process_change(&mut self, before: Range<u32>, after: Range<u32>) {
        let before = before.start as usize..before.end as usize;
        let after = after.start as usize..after.end as usize;
        let kind = if before.is_empty() {
            HunkKind::Added
        } else if after.is_empty() {
            HunkKind::Deleted
        } else {
            HunkKind::Modified
        };
        let removed = self.old_lines[before].iter().map(|line| line.to_string()).collect();
        self.hunks.push(DiffHunk { kind, new_lines: after, removed });
    }

    fn finish(self) -> Self::Out {
        self.hunks
    }
}

/// Line-diff `new` against its base version `old` (`None` ⇒ file not in the base ⇒ every
/// line is an addition). Both sides are normalized first, so line-ending churn isn't a
/// change and the returned ranges index the buffer's rope lines.
pub fn compute_hunks(old: Option<&str>, new: &str) -> Vec<DiffHunk> {
    let new_norm = normalize_lines(new);
    let Some(old) = old else {
        let n = lines(&new_norm).count();
        return if n == 0 {
            Vec::new()
        } else {
            vec![DiffHunk { kind: HunkKind::Added, new_lines: 0..n, removed: Vec::new() }]
        };
    };
    let old_norm = normalize_lines(old);
    let input = InternedInput::new(lines(&old_norm), lines(&new_norm));
    let old_lines: Vec<&str> = lines(&old_norm).collect();
    diff(Algorithm::Histogram, &input, HunkSink { old_lines: &old_lines, hunks: Vec::new() })
}

/// Compute the `base`-vs-`new_text` line diff for the repo file at `path`. Returns `None`
/// (⇒ no hunks) outside a repo, when the base blob is binary/non-UTF8, or when the base
/// can't be resolved (e.g. a bad rev) — the diff is skipped, never guessed.
pub fn diff_for_path(path: &Path, new_text: &str, base: &DiffBase) -> Option<Vec<DiffHunk>> {
    let dir = path.parent().unwrap_or(path);
    let repo = gix::discover(dir).ok()?;
    let workdir = repo.workdir()?;
    let rel = path.strip_prefix(workdir).ok()?;

    match old_bytes_for_base(&repo, base, rel) {
        BaseBlob::NotPresent => Some(compute_hunks(None, new_text)),
        BaseBlob::Bytes(bytes) => match std::str::from_utf8(&bytes) {
            Ok(old) => Some(compute_hunks(Some(old), new_text)),
            Err(_) => None, // binary base blob; skip
        },
        BaseBlob::Unresolvable => None,
    }
}

// ── Unified diff with context (for picker previews) ─────────────────────────
//
// Separate from [`compute_hunks`]: that produces the lean per-buffer hunks the always-on
// features cache (they never need the added-line *text*, only its range). A rendered diff
// preview needs both sides *with surrounding context* and real line numbers, laid out for
// a two-column (old | new) gutter — so it computes fresh and self-describes.

/// How a rendered diff row relates the two sides. `Context` appears on both; `Added` only
/// on the new side; `Removed` only on the old side.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RowKind {
    Context,
    Added,
    Removed,
}

/// One rendered row of a unified diff. Exactly one of `old_line`/`new_line` is set for a
/// change; a context row carries both (1-based). `text` is the raw line — no `+`/`-`
/// prefix, so it can be syntax-highlighted as-is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffRow {
    pub kind: RowKind,
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
    pub text: String,
}

/// A contiguous block of diff rows with no elided gap inside it — one change plus its
/// surrounding context (adjacent changes within `2 * context` lines merge into one).
/// Distinct regions are separated by collapsed, unshown context.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffRegion {
    pub rows: Vec<DiffRow>,
}

/// Default lines of context shown around each change, matching `git diff -U3`.
pub const DEFAULT_CONTEXT: usize = 3;

/// Collects imara-diff's raw (old, new) change ranges in document order.
#[derive(Default)]
struct ChangeSink {
    changes: Vec<(Range<usize>, Range<usize>)>,
}

impl Sink for ChangeSink {
    type Out = Vec<(Range<usize>, Range<usize>)>;

    fn process_change(&mut self, before: Range<u32>, after: Range<u32>) {
        self.changes.push((
            before.start as usize..before.end as usize,
            after.start as usize..after.end as usize,
        ));
    }

    fn finish(self) -> Self::Out {
        self.changes
    }
}

/// Push one context row for the paired old/new line and advance both cursors.
fn push_context(rows: &mut Vec<DiffRow>, new_lines: &[&str], oi: &mut usize, ni: &mut usize) {
    rows.push(DiffRow {
        kind: RowKind::Context,
        old_line: Some(*oi + 1),
        new_line: Some(*ni + 1),
        text: new_lines[*ni].to_string(),
    });
    *oi += 1;
    *ni += 1;
}

/// Render `new` against its base `old` as unified-diff regions with `context` lines of
/// surrounding context. `None` ⇒ new file (one region, all additions). An unchanged file
/// yields no regions.
pub fn unified_regions(old: Option<&str>, new: &str, context: usize) -> Vec<DiffRegion> {
    let new_norm = normalize_lines(new);
    let new_lines: Vec<&str> = lines(&new_norm).collect();

    let Some(old) = old else {
        if new_lines.is_empty() {
            return Vec::new();
        }
        let rows = new_lines
            .iter()
            .enumerate()
            .map(|(i, l)| DiffRow {
                kind: RowKind::Added,
                old_line: None,
                new_line: Some(i + 1),
                text: l.to_string(),
            })
            .collect();
        return vec![DiffRegion { rows }];
    };

    let old_norm = normalize_lines(old);
    let old_lines: Vec<&str> = lines(&old_norm).collect();
    let input = InternedInput::new(lines(&old_norm), lines(&new_norm));
    let changes = diff(Algorithm::Histogram, &input, ChangeSink::default());
    if changes.is_empty() {
        return Vec::new();
    }

    let mut regions: Vec<DiffRegion> = Vec::new();
    let mut cur: Vec<DiffRow> = Vec::new();
    let (mut oi, mut ni) = (0usize, 0usize);

    for (k, (before, after)) in changes.iter().enumerate() {
        let run = before.start - oi; // unchanged lines since the last change (== after.start - ni)
        if k == 0 {
            // Only the last `context` lines before the first change are shown.
            let skip = run.saturating_sub(context);
            oi += skip;
            ni += skip;
            for _ in 0..run.min(context) {
                push_context(&mut cur, &new_lines, &mut oi, &mut ni);
            }
        } else if run <= 2 * context {
            // Adjacent changes: keep every line between them as context (one region).
            for _ in 0..run {
                push_context(&mut cur, &new_lines, &mut oi, &mut ni);
            }
        } else {
            // A gap: trailing context closes this region, leading context opens the next.
            for _ in 0..context {
                push_context(&mut cur, &new_lines, &mut oi, &mut ni);
            }
            regions.push(DiffRegion { rows: std::mem::take(&mut cur) });
            let skip = run - 2 * context;
            oi += skip;
            ni += skip;
            for _ in 0..context {
                push_context(&mut cur, &new_lines, &mut oi, &mut ni);
            }
        }

        for i in before.clone() {
            cur.push(DiffRow {
                kind: RowKind::Removed,
                old_line: Some(i + 1),
                new_line: None,
                text: old_lines[i].to_string(),
            });
        }
        for i in after.clone() {
            cur.push(DiffRow {
                kind: RowKind::Added,
                old_line: None,
                new_line: Some(i + 1),
                text: new_lines[i].to_string(),
            });
        }
        oi = before.end;
        ni = after.end;
    }

    for _ in 0..(old_lines.len() - oi).min(context) {
        push_context(&mut cur, &new_lines, &mut oi, &mut ni);
    }
    if !cur.is_empty() {
        regions.push(DiffRegion { rows: cur });
    }
    regions
}

/// A file's rendered diff, plus the texts its line numbers index into.
///
/// `old` (`None` when the file isn't in the base) and `new` are both normalized, and every
/// row's `old_line`/`new_line` is a 1-based line of *these* strings. Highlight from them
/// rather than re-reading the file, or the line numbering drifts.
pub struct FileDiff {
    pub old: Option<String>,
    pub new: String,
    pub regions: Vec<DiffRegion>,
}

/// The base text and unified-diff regions for the working file at `path` (contents
/// `new_text`). `None` when outside a repo or the base is binary/unresolvable — same skip
/// semantics as [`diff_for_path`].
pub fn file_diff(path: &Path, new_text: &str, base: &DiffBase, context: usize) -> Option<FileDiff> {
    let dir = path.parent().unwrap_or(path);
    let repo = gix::discover(dir).ok()?;
    let workdir = repo.workdir()?;
    let rel = path.strip_prefix(workdir).ok()?;

    let new = normalize_lines(new_text);
    match old_bytes_for_base(&repo, base, rel) {
        BaseBlob::NotPresent => {
            let regions = unified_regions(None, &new, context);
            Some(FileDiff { old: None, new, regions })
        }
        BaseBlob::Bytes(bytes) => match String::from_utf8(bytes) {
            Ok(old) => {
                let old = normalize_lines(&old);
                let regions = unified_regions(Some(&old), &new, context);
                Some(FileDiff { old: Some(old), new, regions })
            }
            Err(_) => None, // binary base blob; skip
        },
        BaseBlob::Unresolvable => None,
    }
}

#[cfg(test)]
mod tests {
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
}

/// End-to-end resolution of each [`DiffBase`] against a real repo. Uses the `git` CLI only
/// to *build the fixture*; the code under test is pure `gix`. Skips when `git` is absent.
#[cfg(test)]
mod base_tests {
    use std::path::Path;
    use std::process::Command;

    use super::*;

    fn git(dir: &Path, args: &[&str]) -> bool {
        Command::new("git")
            .current_dir(dir)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .map(|out| out.status.success())
            .unwrap_or(false)
    }

    #[test]
    fn diff_base_resolves_head_index_and_rev() {
        let Ok(tmp) = tempfile::tempdir() else { return };
        let dir = tmp.path();
        if !git(dir, &["init", "-q"]) {
            return; // git not available ⇒ skip
        }
        git(dir, &["config", "user.email", "t@example.com"]);
        git(dir, &["config", "user.name", "Test"]);
        let file = dir.join("a.txt");
        std::fs::write(&file, "a\nb\nc\n").unwrap();
        git(dir, &["add", "."]);
        assert!(git(dir, &["commit", "-qm", "init"]), "commit should succeed");

        // HEAD base: buffer "a\nB\nc\n" vs committed "a\nb\nc\n" ⇒ one Modified hunk.
        let head = diff_for_path(&file, "a\nB\nc\n", &DiffBase::Head).unwrap();
        assert_eq!(head.len(), 1);
        assert_eq!(head[0].kind, HunkKind::Modified);

        // Rev base against HEAD is equivalent here.
        let rev = diff_for_path(&file, "a\nB\nc\n", &DiffBase::Rev("HEAD".into())).unwrap();
        assert_eq!(rev, head, "Rev(HEAD) must match the HEAD base");

        // Stage the B change so the index holds "a\nB\nc\n".
        std::fs::write(&file, "a\nB\nc\n").unwrap();
        git(dir, &["add", "a.txt"]);

        // Index base: the buffer adds a line on top of the staged content ⇒ one Added
        // hunk, and the already-staged B change is *not* reported.
        let index = diff_for_path(&file, "a\nB\nc\nd\n", &DiffBase::Index).unwrap();
        assert_eq!(index.len(), 1, "only the unstaged addition should show");
        assert_eq!(index[0].kind, HunkKind::Added);
    }
}
