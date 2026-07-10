//! Git integration.

use std::ops::Range;
use std::path::Path;
use std::thread;

use gix::diff::blob::Algorithm;
use gix::diff::blob::Sink;
use gix::diff::blob::diff;
use gix::diff::blob::intern::InternedInput;
use gix::diff::blob::sources::lines;
use keydo_core::action::KeydoAction;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::buffer::BufferId;
use keydo_core::buffer::core::BufferSource;
use keydo_core::buffer::events::BufferEdit;
use keydo_core::buffer::events::EditedBuffer;
use keydo_core::buffer::events::FocusedBuffer;
use keydo_core::buffer::events::RefreshedBuffer;
use keydo_core::buffer::events::SavedBuffer;
use keydo_core::event::KeydoEvent;
use keydo_core::extensions::Extensible;
use keydo_core::plugin::Plugin;
use keydo_core::plugin::PluginRegistrar;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::deps::ratatui::style::Color;
use keydo_core::plugin::deps::ratatui::style::Style;
use keydo_core::plugin::deps::ratatui::text::Line;
use keydo_core::register_widget_action_in;
use keydo_core::tui::widget::RenderContext;
use keydo_core::tui::widget::WidgetId;
use keydo_core::tui::widget::document::decoration::DecorationContext;
use keydo_core::tui::widget::document::decoration::DecorationProvider;
use keydo_core::tui::widget::document::decoration::DecorationSink;
use keydo_core::tui::widget::document::decoration::VirtualLine;
use keydo_core::tui::widget::editor::Editor;
use keydo_status_line::Segment;

/// Layer priority for diff decorations.
const DIFF_PRIORITY: i32 = 100;

/// How a hunk changes the buffer relative to HEAD.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HunkKind {
    Added,
    Modified,
    Deleted,
}

/// One diff hunk in buffer coordinates. `new_lines` are the buffer's (post-change)
/// doc lines to highlight — empty for a pure deletion, but its `start` still marks the
/// gap where removed text belongs. `removed` holds the HEAD lines that were replaced or
/// deleted (empty for a pure addition).
#[derive(Clone, Debug, PartialEq, Eq)]
struct DiffHunk {
    kind: HunkKind,
    new_lines: Range<usize>,
    removed: Vec<String>,
}

/// Per-buffer git state, cached in the buffer's extension bag.
#[derive(Default)]
struct GitState {
    branch: Option<String>,
    hunks: Vec<DiffHunk>,
}

/// Per-view toggle for the inline diff overlay, stored in the Document bag.
#[derive(Default)]
struct InlineDiffVisible(bool);

/// A resolved branch lookup, posted by the worker thread back onto the editor loop.
struct ResolvedBranch {
    buffer_id: BufferId,
    branch: Option<String>,
}

/// A resolved diff, posted by the worker thread back onto the editor loop.
struct ResolvedDiff {
    buffer_id: BufferId,
    hunks: Vec<DiffHunk>,
}

/// Fired (from a worker thread) once a buffer's branch has been resolved.
struct BranchResolved;

impl KeydoEvent for BranchResolved {
    type Payload = ResolvedBranch;
}

/// Fired (from a worker thread) once a buffer's HEAD-vs-buffer diff has been computed.
struct DiffResolved;

impl KeydoEvent for DiffResolved {
    type Payload = ResolvedDiff;
}

/// Resolve the short branch name for the repository containing `path`. Returns
/// `None` outside a repo or on a detached HEAD.
fn branch_for_path(path: &Path) -> Option<String> {
    let dir = path.parent().unwrap_or(path);
    let repo = gix::discover(dir).ok()?;
    let name = repo.head_name().ok()??;
    Some(name.shorten().to_string())
}

/// Collects diff hunks from imara-diff's sink callbacks. `old_lines` is the HEAD side,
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

/// Line-diff `new` against its HEAD version `old` (`None` ⇒ file not in HEAD ⇒ every
/// line is an addition). CRLF is normalized on both sides so line-ending churn doesn't
/// register as changes.
fn compute_hunks(old: Option<&str>, new: &str) -> Vec<DiffHunk> {
    let new_norm = new.replace("\r\n", "\n");
    let Some(old) = old else {
        let n = lines(&new_norm).count();
        return if n == 0 {
            Vec::new()
        } else {
            vec![DiffHunk { kind: HunkKind::Added, new_lines: 0..n, removed: Vec::new() }]
        };
    };
    let old_norm = old.replace("\r\n", "\n");
    let input = InternedInput::new(lines(&old_norm), lines(&new_norm));
    let old_lines: Vec<&str> = lines(&old_norm).collect();
    diff(Algorithm::Histogram, &input, HunkSink { old_lines: &old_lines, hunks: Vec::new() })
}

/// Compute the HEAD-vs-`new_text` line diff for the repo file at `path`. Returns `None`
/// outside a repo or when the HEAD blob is binary/non-UTF8 (diff is skipped, not empty).
fn diff_for_path(path: &Path, new_text: &str) -> Option<Vec<DiffHunk>> {
    let dir = path.parent().unwrap_or(path);
    let repo = gix::discover(dir).ok()?;
    let workdir = repo.workdir()?;
    let rel = path.strip_prefix(workdir).ok()?;

    // HEAD blob bytes for the file. A missing entry or an unborn HEAD ⇒ file not in
    // HEAD ⇒ all-additions.
    let old_bytes: Option<Vec<u8>> = (|| {
        let commit = repo.head_commit().ok()?;
        let tree = commit.tree().ok()?;
        let entry = tree.lookup_entry_by_path(rel).ok()??;
        Some(entry.object().ok()?.detach().data)
    })();

    match &old_bytes {
        Some(bytes) => match std::str::from_utf8(bytes) {
            Ok(old) => Some(compute_hunks(Some(old), new_text)),
            Err(_) => None, // binary HEAD blob; skip
        },
        None => Some(compute_hunks(None, new_text)),
    }
}

/// Resolve a diff theme key, falling back to a hardcoded style when the theme is silent.
fn diff_style(cx: &DecorationContext, key: &str, fallback: Style) -> Style {
    cx.theme.try_get(key).unwrap_or(fallback)
}

/// Emits the cached hunks: added/modified lines as full-width highlights, removed HEAD
/// lines as virtual lines at the deletion gap.
struct DiffDecorationProvider;

impl DecorationProvider for DiffDecorationProvider {
    fn enabled(&self, cx: &DecorationContext) -> bool {
        cx.view_ext.get::<InlineDiffVisible>().is_some_and(|v| v.0)
    }

    fn decorate(&self, cx: &DecorationContext, sink: &mut DecorationSink) {
        let Some(state) = cx.buffer_ext.get::<GitState>() else {
            return;
        };
        let plus = diff_style(cx, "diff.plus", Style::new().bg(Color::Rgb(20, 48, 28)));
        let delta = diff_style(cx, "diff.delta", Style::new().bg(Color::Rgb(48, 40, 16)));
        let minus = diff_style(
            cx,
            "diff.minus",
            Style::new().fg(Color::Rgb(220, 120, 120)).bg(Color::Rgb(48, 20, 20)),
        );

        for hunk in &state.hunks {
            let highlight = match hunk.kind {
                HunkKind::Added => Some(plus),
                HunkKind::Modified => Some(delta),
                HunkKind::Deleted => None,
            };
            if let Some(style) = highlight {
                for line in hunk.new_lines.clone() {
                    sink.line_highlight(line, style, DIFF_PRIORITY);
                }
            }
            if !hunk.removed.is_empty() {
                // Anchor removed text at the last unchanged line before the gap; virtual
                // lines draw *after* their anchor.
                let anchor = hunk.new_lines.start.saturating_sub(1);
                let lines = hunk
                    .removed
                    .iter()
                    .map(|line| VirtualLine { spans: vec![(line.clone(), minus)] })
                    .collect();
                sink.virtual_lines(anchor, lines, DIFF_PRIORITY);
            }
        }
    }
}

/// Per-buffer diff coalescing state, kept in the buffer's extension bag: collapses a burst
/// of edits into at most one running diff.
#[derive(Default)]
struct DiffJob {
    /// A worker is currently computing this buffer's diff.
    in_flight: bool,
    /// The buffer changed mid-flight; recompute when the worker returns.
    dirty: bool,
}

pub struct GitPlugin;

impl Default for GitPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl GitPlugin {
    pub fn new() -> Self {
        Self
    }

    /// Refresh the branch name and request a diff.
    fn refresh(
        &mut self,
        buffer_id: &BufferId,
        ctx: &mut dyn keydo_core::context::ExecutionContext,
    ) -> PluginResult {
        let Some(buffer_arc) = ctx.buffers().get(*buffer_id) else {
            return Ok(());
        };
        let path = {
            let buffer = buffer_arc.read();
            match &buffer.source {
                BufferSource::File { path, .. } => path.clone(),
                BufferSource::Memory { .. } => return Ok(()),
            }
        };

        let branch_id = *buffer_id;
        let dispatch = ctx.dispatch().clone();
        let spawned = thread::Builder::new().name("keydo.git-branch".into()).spawn(move || {
            let branch = branch_for_path(&path);
            dispatch
                .dispatch_event::<BranchResolved>(ResolvedBranch { buffer_id: branch_id, branch });
        });
        if let Err(err) = spawned {
            tracing::error!("failed to spawn git branch thread: {err}");
        }

        request_diff(*buffer_id, ctx);
        Ok(())
    }

    /// Re-derive the diff after an edit.
    fn on_buffer_edited(
        &mut self,
        edit: &BufferEdit,
        ctx: &mut dyn keydo_core::context::ExecutionContext,
    ) -> PluginResult {
        request_diff(edit.buffer_id, ctx);
        Ok(())
    }

    /// Re-derive the diff after a disk reload.
    fn on_refreshed(
        &mut self,
        buffer_id: &BufferId,
        ctx: &mut dyn keydo_core::context::ExecutionContext,
    ) -> PluginResult {
        request_diff(*buffer_id, ctx);
        Ok(())
    }

    fn on_branch_resolved(
        &mut self,
        resolved: &ResolvedBranch,
        ctx: &mut dyn keydo_core::context::ExecutionContext,
    ) -> PluginResult {
        if let Some(buffer_arc) = ctx.buffers().get(resolved.buffer_id) {
            // Read-modify-write: `hunks` may already be cached, so mutate only `branch`.
            buffer_arc.write().extensions_mut().get_or_default::<GitState>().branch =
                resolved.branch.clone();
        }
        Ok(())
    }

    fn on_diff_resolved(
        &mut self,
        resolved: &ResolvedDiff,
        ctx: &mut dyn keydo_core::context::ExecutionContext,
    ) -> PluginResult {
        let Some(buffer_arc) = ctx.buffers().get(resolved.buffer_id) else {
            return Ok(());
        };
        // Cache the result; if edits landed while the worker ran, recompute once more.
        let dirty = {
            let mut buffer = buffer_arc.write();
            buffer.extensions_mut().get_or_default::<GitState>().hunks = resolved.hunks.clone();
            let job = buffer.extensions_mut().get_or_default::<DiffJob>();
            job.in_flight = false;
            std::mem::take(&mut job.dirty)
        };
        if dirty {
            request_diff(resolved.buffer_id, ctx);
        }
        Ok(())
    }
}

/// Spawn a diff worker, coalescing to one in flight per buffer: a request arriving
/// mid-flight just marks the job dirty, and `on_diff_resolved` re-requests once.
fn request_diff(buffer_id: BufferId, ctx: &mut dyn keydo_core::context::ExecutionContext) {
    let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
        return;
    };
    let (path, rope) = {
        let mut buffer = buffer_arc.write();
        let path = match &buffer.source {
            BufferSource::File { path, .. } => path.clone(),
            BufferSource::Memory { .. } => return,
        };
        let job = buffer.extensions_mut().get_or_default::<DiffJob>();
        if job.in_flight {
            job.dirty = true;
            return;
        }
        job.in_flight = true;
        // `Rope::clone` is O(1); stringify on the worker, not here under the lock.
        (path, buffer.rope.clone())
    };

    let dispatch = ctx.dispatch().clone();
    let spawned = thread::Builder::new().name("keydo.git-diff".into()).spawn(move || {
        let hunks = diff_for_path(&path, &rope.to_string()).unwrap_or_default();
        dispatch.dispatch_event::<DiffResolved>(ResolvedDiff { buffer_id, hunks });
    });
    if let Err(err) = spawned {
        tracing::error!("failed to spawn git diff thread: {err}");
        // Reset so a later request can retry rather than wedge.
        if let Some(buffer_arc) = ctx.buffers().get(buffer_id) {
            buffer_arc.write().extensions_mut().get_or_default::<DiffJob>().in_flight = false;
        }
    }
}

impl Plugin for GitPlugin {
    fn setup(&mut self, registrar: &mut PluginRegistrar<'_, Self>) -> PluginResult {
        registrar.on::<FocusedBuffer>().call(Self::refresh);
        registrar.on::<SavedBuffer>().call(Self::refresh);
        registrar.on::<EditedBuffer>().call(Self::on_buffer_edited);
        registrar.on::<RefreshedBuffer>().call(Self::on_refreshed);
        registrar.on::<BranchResolved>().call(Self::on_branch_resolved);
        registrar.on::<DiffResolved>().call(Self::on_diff_resolved);
        registrar.register_decoration(DiffDecorationProvider);
        Ok(())
    }
}

/// Toggle the inline diff overlay for the focused editor (per-view).
pub struct ToggleInlineDiff;

impl KeydoAction for ToggleInlineDiff {
    const ID: &'static str = "keydo_git.toggle_inline_diff";
    const TITLE: &'static str = "Toggle Inline Diff";
    const DESCRIPTION: &'static str =
        "Show or hide the HEAD-vs-buffer inline diff for the focused editor.";
    const CATEGORY: &'static str = "Git";
    type Params = ();
    type Target = WidgetTarget<Editor>;
}

register_widget_action_in!(ToggleInlineDiff, *, toggle_inline_diff);

fn toggle_inline_diff(
    editor: &mut Editor,
    _widget_id: WidgetId,
    _payload: &(),
    _ctx: &mut dyn keydo_core::context::ExecutionContext,
) -> WidgetActionResult<Editor> {
    let visible = editor.document.extensions_mut().get_or_default::<InlineDiffVisible>();
    visible.0 = !visible.0;
    Ok(WidgetActionOutcome::Done)
}

/// The focused buffer's short branch name, read from the cache [`GitPlugin`]
/// maintains. `None` when there's no active buffer, the buffer is outside a repo,
/// or the branch hasn't resolved yet.
pub fn branch_text(ctx: &RenderContext<'_>) -> Option<String> {
    let buffer_id = ctx.window().active_buffer_id()?;
    let buffer_arc = ctx.buffers().get(buffer_id)?;
    let buffer = buffer_arc.read();
    buffer.extensions().get::<GitState>()?.branch.clone()
}

pub fn branch() -> Segment {
    Segment::new(|ctx| branch_text(ctx).map(Line::from))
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
    fn file_not_in_head_is_all_additions() {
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
}
