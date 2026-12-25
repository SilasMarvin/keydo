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
mod tests;
