//! Hunks picker: every git-style hunk across the working tree's changed files (against the
//! current base). A hunk here is a *context-merged change region* — the same unit the diff
//! preview shows and what git delimits with `@@`, so the list and preview agree 1:1
//! (changes within `2 * context` lines collapse into one entry, not several). Enter opens
//! the file in the originating window at the hunk. Finer per-change stepping inside a file
//! is the editor's `NextHunk`/`PrevHunk`; this is the cross-file jump list.

use std::any::Any;
use std::path::PathBuf;

use keydo_core::action::ActionRequest;
use keydo_core::action::KeydoAction;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::command::CommandExt;
use keydo_core::command::LaunchMode;
use keydo_core::context::ExecutionContext;
use keydo_core::plugin::deps::ratatui::layout::Constraint;
use keydo_core::register_action;
use keydo_core::register_mode;
use keydo_core::register_widget_action_in;
use keydo_core::tui::widget::WidgetId;
use keydo_core_actions::FilePosition;
use keydo_core_actions::OpenFile;
use keydo_core_actions::OpenFileArgs;
use keydo_picker::ColumnSpec;
use keydo_picker::NucleoMatcher;
use keydo_picker::PickerConfig;
use keydo_picker::PickerInjector;
use keydo_picker::PickerItem;
use keydo_picker::PickerRefresh;
use keydo_picker::PickerRow;
use keydo_picker::PickerWidget;

use crate::GitPlugin;
use crate::diff::DEFAULT_CONTEXT;
use crate::diff::DiffBase;
use crate::diff::DiffRegion;
use crate::diff::RowKind;
use crate::diff::file_diff;
use crate::pickers::BaseArgs;
use crate::pickers::preview::DiffTarget;
use crate::pickers::preview::GitDiffPreview;
use crate::recompute_all_diffs;
use crate::repo::changed_files;
use crate::state::shared;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHunkItem {
    pub path: PathBuf,
    pub rel: String,
    /// 0-based document line the hunk starts on.
    pub line: usize,
    pub code: char,
}

impl GitHunkItem {
    fn location(&self) -> String {
        format!("{}:{}", self.rel, self.line + 1)
    }
}

impl PickerItem for GitHunkItem {
    fn filter_text(&self) -> String {
        self.location()
    }

    fn render_row(&self) -> PickerRow {
        PickerRow::new().cell(self.code.to_string()).cell(self.location())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// A region's jump target (0-based new line) and change code (`A`/`M`/`D`). The target is
/// the first added line, else the first line carrying a new-side number (context around a
/// pure deletion), else line 0 (a fully-deleted file).
fn region_summary(region: &DiffRegion) -> (usize, char) {
    let has_add = region.rows.iter().any(|row| row.kind == RowKind::Added);
    let has_rem = region.rows.iter().any(|row| row.kind == RowKind::Removed);
    let code = match (has_add, has_rem) {
        (true, true) => 'M',
        (false, true) => 'D',
        _ => 'A',
    };
    let line = region
        .rows
        .iter()
        .find(|row| row.kind == RowKind::Added)
        .and_then(|row| row.new_line)
        .or_else(|| region.rows.iter().find_map(|row| row.new_line))
        .unwrap_or(1)
        - 1;
    (line, code)
}

pub type HunksWidget = PickerWidget<NucleoMatcher<GitHunkItem>, GitHunkItem>;

pub struct HunksMode;

register_mode! {
    HunksMode {
        const ID: &'static str = "keydo_git.hunks";
        const TITLE: &'static str = "Hunks";
        const DESCRIPTION: &'static str = "Git hunks picker.";
        type Widget = HunksWidget;
    }
}

fn show(ctx: &mut dyn ExecutionContext) {
    let dispatch = ctx.dispatch().clone();
    let root = ctx.workspace().active_root().clone();
    let base = shared().diff_base.read().clone();

    let preview_base = base.clone();
    let preview = GitDiffPreview::new(
        Box::new(move |item: &GitHunkItem| {
            Some(DiffTarget {
                path: item.path.clone(),
                base: preview_base.clone(),
                focus: Some(item.line),
            })
        }),
        &*ctx,
    );
    let config = PickerConfig {
        title: "Hunks".into(),
        placeholder: "Filter hunks…".into(),
        columns: vec![
            ColumnSpec::new("", Constraint::Length(2)),
            ColumnSpec::new("Location", Constraint::Percentage(100)).truncate_start(),
        ],
        preview: Some(Box::new(preview)),
        debounce_ms: 0,
        recreate_injector_on_query_change: false,
    };

    let (widget, injector): (HunksWidget, _) = PickerWidget::new(config, None, None, dispatch);
    spawn_hunk_walker(root, base, injector);

    let handle = ctx.window().set_main_focus::<HunksMode>(widget);
    if let Err(err) = ctx.window().set_focus(handle) {
        tracing::error!("failed to focus hunks picker: {err}");
        return;
    }
    ctx.window().on::<PickerRefresh>().target_focus(handle).call(HunksWidget::on_refresh);
}

fn spawn_hunk_walker(root: PathBuf, base: DiffBase, injector: PickerInjector<GitHunkItem>) {
    let spawned = std::thread::Builder::new().name("keydo.git-hunks".into()).spawn(move || {
        for file in changed_files(&root) {
            // A deleted file has no worktree contents; the base then diffs as all-removed.
            let content = std::fs::read_to_string(&file.path).unwrap_or_default();
            let Some((_, regions)) = file_diff(&file.path, &content, &base, DEFAULT_CONTEXT) else {
                continue;
            };
            for region in &regions {
                let (line, code) = region_summary(region);
                injector.push(GitHunkItem {
                    path: file.path.clone(),
                    rel: file.rel.clone(),
                    line,
                    code,
                });
            }
        }
    });
    if let Err(err) = spawned {
        tracing::error!("failed to spawn git hunks walker: {err}");
    }
}

fn open_selected(
    picker: &mut HunksWidget,
    widget_id: WidgetId,
    _payload: &(),
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<HunksWidget> {
    let origin = ctx.window().origin().window_id;
    if let Some(item) = picker.selected_item() {
        let position = FilePosition { line: item.line + 1, column: None };
        let request = ActionRequest::typed_plugin::<OpenFile, _>(OpenFileArgs {
            path: item.path,
            position: Some(position),
        })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(origin, invocation);
        }
    }
    picker.close();
    ctx.window().remove_widget(widget_id);
    Ok(WidgetActionOutcome::Done)
}

// ── Actions ─────────────────────────────────────────────────────────────────

pub struct OpenHunks;

impl KeydoAction for OpenHunks {
    const ID: &'static str = "keydo_git.hunks";
    const TITLE: &'static str = "Hunks";
    const DESCRIPTION: &'static str =
        "Open the git hunks picker in a floating client, comparing against the given base.";
    const CATEGORY: &'static str = "Git";
    type Params = ParsedActionParams<BaseArgs>;
    type Target = PluginTarget<GitPlugin>;
}

register_action!(OpenHunks, open_hunks);

fn open_hunks(
    params: &ParsedActionParams<BaseArgs>,
    ctx: &mut dyn ExecutionContext,
) -> PluginActionResult {
    // The base rides the action (see `open_changed_files`): set the shared axis and
    // recompute open buffers before launching the floating client.
    *shared().diff_base.write() = DiffBase::parse(&params.params.base);
    recompute_all_diffs(ctx);

    let mut command = std::process::Command::new("kdc");
    command.arg("--action");
    command.arg("keydo_git.show_hunks");
    command.add_server_arg(ctx);
    command.add_origin_window_arg(ctx);
    command.run_in_pane(ctx, LaunchMode::Float)?;
    Ok(PluginActionOutcome::Done)
}

pub struct ShowHunks;

impl KeydoAction for ShowHunks {
    const ID: &'static str = "keydo_git.show_hunks";
    const TITLE: &'static str = "Show Hunks";
    const DESCRIPTION: &'static str = "Mount the hunks picker in the current window.";
    const CATEGORY: &'static str = "Git";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = PluginTarget<GitPlugin>;
}

register_action!(ShowHunks, show_hunks);

fn show_hunks(_payload: &(), ctx: &mut dyn ExecutionContext) -> PluginActionResult {
    show(ctx);
    Ok(PluginActionOutcome::Done)
}

pub struct OpenHunkSelection;

impl KeydoAction for OpenHunkSelection {
    const ID: &'static str = "keydo_git.open_hunk";
    const TITLE: &'static str = "Open Hunk";
    const DESCRIPTION: &'static str = "Open the selected hunk's file at its line.";
    const CATEGORY: &'static str = "Git";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<HunksWidget>;
}

register_widget_action_in!(OpenHunkSelection, HunksMode, open_selected);

pub struct NextHunkItem;

impl KeydoAction for NextHunkItem {
    const ID: &'static str = "keydo_git.hunks.next";
    const TITLE: &'static str = "Next Hunk (picker)";
    const DESCRIPTION: &'static str = "Move selection down.";
    const CATEGORY: &'static str = "Git";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<HunksWidget>;
}

register_widget_action_in!(NextHunkItem, HunksMode, HunksWidget::select_next);

pub struct PrevHunkItem;

impl KeydoAction for PrevHunkItem {
    const ID: &'static str = "keydo_git.hunks.prev";
    const TITLE: &'static str = "Previous Hunk (picker)";
    const DESCRIPTION: &'static str = "Move selection up.";
    const CATEGORY: &'static str = "Git";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<HunksWidget>;
}

register_widget_action_in!(PrevHunkItem, HunksMode, HunksWidget::select_prev);

pub struct CancelHunks;

impl KeydoAction for CancelHunks {
    const ID: &'static str = "keydo_git.hunks.cancel";
    const TITLE: &'static str = "Cancel Hunks";
    const DESCRIPTION: &'static str = "Close the picker.";
    const CATEGORY: &'static str = "Git";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<HunksWidget>;
}

register_widget_action_in!(CancelHunks, HunksMode, HunksWidget::cancel);

#[cfg(test)]
mod tests {
    use super::region_summary;
    use crate::diff::DEFAULT_CONTEXT;
    use crate::diff::unified_regions;

    #[test]
    fn nearby_changes_collapse_to_one_hunk_entry() {
        // Changes at new lines 1 and 5 are within 2*context ⇒ one region ⇒ one entry, so
        // the picker no longer lists redundant sub-hunks that share a preview.
        let old = "a\nb\nc\nd\ne\nf\n";
        let new = "A\nb\nc\nd\nE\nf\n";
        let regions = unified_regions(Some(old), new, DEFAULT_CONTEXT);
        assert_eq!(regions.len(), 1, "close changes must merge into a single hunk");
        let (line, code) = region_summary(&regions[0]);
        assert_eq!(line, 0, "jump target is the first added line");
        assert_eq!(code, 'M');
    }

    #[test]
    fn distant_changes_are_separate_entries_with_distinct_targets() {
        let old: String = (0..20).map(|i| format!("l{i}\n")).collect();
        let mut lines: Vec<String> = (0..20).map(|i| format!("l{i}")).collect();
        lines[1] = "X".into();
        lines[18] = "Y".into();
        let new: String = lines.iter().map(|l| format!("{l}\n")).collect();

        let regions = unified_regions(Some(&old), &new, DEFAULT_CONTEXT);
        let targets: Vec<_> = regions.iter().map(region_summary).collect();
        assert_eq!(targets.len(), 2, "distant changes stay separate");
        assert_ne!(targets[0].0, targets[1].0, "each entry targets a distinct line");
        assert_eq!(targets, vec![(1, 'M'), (18, 'M')]);
    }

    #[test]
    fn full_deletion_targets_line_zero_as_delete() {
        let regions = unified_regions(Some("a\nb\nc\n"), "", DEFAULT_CONTEXT);
        assert_eq!(regions.len(), 1);
        assert_eq!(region_summary(&regions[0]), (0, 'D'));
    }
}
