//! Changed-files picker: the working-tree changes (unstaged + untracked), with a diff
//! preview against the current base. Enter opens the file in the originating window.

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
use crate::diff::DiffBase;
use crate::pickers::BaseArgs;
use crate::pickers::preview::DiffTarget;
use crate::pickers::preview::GitDiffPreview;
use crate::recompute_all_diffs;
use crate::repo::changed_files;
use crate::state::shared;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitStatusItem {
    pub path: PathBuf,
    pub rel: String,
    pub code: char,
}

impl PickerItem for GitStatusItem {
    fn filter_text(&self) -> String {
        self.rel.clone()
    }

    fn render_row(&self) -> PickerRow {
        PickerRow::new().cell(self.code.to_string()).cell(&self.rel)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub type ChangedFilesWidget = PickerWidget<NucleoMatcher<GitStatusItem>, GitStatusItem>;

pub struct ChangedFilesMode;

register_mode! {
    ChangedFilesMode {
        const ID: &'static str = "keydo_git.changed_files";
        const TITLE: &'static str = "Changed Files";
        const DESCRIPTION: &'static str = "Git changed-files picker.";
        type Widget = ChangedFilesWidget;
    }
}

/// Build and mount the picker in the current (floating) window.
fn show(ctx: &mut dyn ExecutionContext) {
    let dispatch = ctx.dispatch().clone();
    let root = ctx.workspace().active_root().clone();
    let base = shared().diff_base.read().clone();

    let preview = GitDiffPreview::new(
        Box::new(move |item: &GitStatusItem| {
            Some(DiffTarget { path: item.path.clone(), base: base.clone(), focus: None })
        }),
        &*ctx,
    );
    let config = PickerConfig {
        title: "Changed Files".into(),
        placeholder: "Filter changed files…".into(),
        columns: vec![
            ColumnSpec::new("", Constraint::Length(2)),
            ColumnSpec::new("Path", Constraint::Percentage(100)).truncate_start(),
        ],
        preview: Some(Box::new(preview)),
        debounce_ms: 0,
        recreate_injector_on_query_change: false,
    };

    let (widget, injector): (ChangedFilesWidget, _) =
        PickerWidget::new(config, None, None, dispatch);
    spawn_status_walker(root, injector);

    let handle = ctx.window().set_main_focus::<ChangedFilesMode>(widget);
    if let Err(err) = ctx.window().set_focus(handle) {
        tracing::error!("failed to focus changed-files picker: {err}");
        return;
    }
    ctx.window().on::<PickerRefresh>().target_focus(handle).call(ChangedFilesWidget::on_refresh);
}

fn spawn_status_walker(root: PathBuf, injector: PickerInjector<GitStatusItem>) {
    let spawned = std::thread::Builder::new().name("keydo.git-status".into()).spawn(move || {
        for file in changed_files(&root) {
            injector.push(GitStatusItem { path: file.path, rel: file.rel, code: file.kind.code() });
        }
    });
    if let Err(err) = spawned {
        tracing::error!("failed to spawn git status walker: {err}");
    }
}

fn open_selected(
    picker: &mut ChangedFilesWidget,
    widget_id: WidgetId,
    _payload: &(),
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<ChangedFilesWidget> {
    let origin = ctx.window().origin().window_id;
    if let Some(item) = picker.selected_item() {
        let request = ActionRequest::typed_plugin::<OpenFile, _>(OpenFileArgs {
            path: item.path,
            position: None,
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

pub struct OpenChangedFiles;

impl KeydoAction for OpenChangedFiles {
    const ID: &'static str = "keydo_git.changed_files";
    const TITLE: &'static str = "Changed Files";
    const DESCRIPTION: &'static str =
        "Open the git changed-files picker in a floating client, comparing against the given base.";
    const CATEGORY: &'static str = "Git";
    type Params = ParsedActionParams<BaseArgs>;
    type Target = PluginTarget<GitPlugin>;
}

register_action!(OpenChangedFiles, open_changed_files);

fn open_changed_files(
    params: &ParsedActionParams<BaseArgs>,
    ctx: &mut dyn ExecutionContext,
) -> PluginActionResult {
    // The base rides the action: set the shared axis (which the inline surface and this
    // picker both read) and recompute the open buffers before launching the floating client.
    *shared().diff_base.write() = DiffBase::parse(&params.params.base);
    recompute_all_diffs(ctx);

    let mut command = std::process::Command::new("kdc");
    command.arg("--action");
    command.arg("keydo_git.show_changed_files");
    command.add_server_arg(ctx);
    command.add_origin_window_arg(ctx);
    command.run_in_pane(ctx, LaunchMode::Float)?;
    Ok(PluginActionOutcome::Done)
}

pub struct ShowChangedFiles;

impl KeydoAction for ShowChangedFiles {
    const ID: &'static str = "keydo_git.show_changed_files";
    const TITLE: &'static str = "Show Changed Files";
    const DESCRIPTION: &'static str = "Mount the changed-files picker in the current window.";
    const CATEGORY: &'static str = "Git";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = PluginTarget<GitPlugin>;
}

register_action!(ShowChangedFiles, show_changed_files);

fn show_changed_files(_payload: &(), ctx: &mut dyn ExecutionContext) -> PluginActionResult {
    show(ctx);
    Ok(PluginActionOutcome::Done)
}

pub struct OpenChangedFileSelection;

impl KeydoAction for OpenChangedFileSelection {
    const ID: &'static str = "keydo_git.open_changed_file";
    const TITLE: &'static str = "Open Changed File";
    const DESCRIPTION: &'static str = "Open the selected changed file in the originating window.";
    const CATEGORY: &'static str = "Git";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<ChangedFilesWidget>;
}

register_widget_action_in!(OpenChangedFileSelection, ChangedFilesMode, open_selected);

pub struct NextChangedFile;

impl KeydoAction for NextChangedFile {
    const ID: &'static str = "keydo_git.changed_files.next";
    const TITLE: &'static str = "Next Changed File";
    const DESCRIPTION: &'static str = "Move selection down.";
    const CATEGORY: &'static str = "Git";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<ChangedFilesWidget>;
}

register_widget_action_in!(NextChangedFile, ChangedFilesMode, ChangedFilesWidget::select_next);

pub struct PrevChangedFile;

impl KeydoAction for PrevChangedFile {
    const ID: &'static str = "keydo_git.changed_files.prev";
    const TITLE: &'static str = "Previous Changed File";
    const DESCRIPTION: &'static str = "Move selection up.";
    const CATEGORY: &'static str = "Git";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<ChangedFilesWidget>;
}

register_widget_action_in!(PrevChangedFile, ChangedFilesMode, ChangedFilesWidget::select_prev);

pub struct CancelChangedFiles;

impl KeydoAction for CancelChangedFiles {
    const ID: &'static str = "keydo_git.changed_files.cancel";
    const TITLE: &'static str = "Cancel Changed Files";
    const DESCRIPTION: &'static str = "Close the picker.";
    const CATEGORY: &'static str = "Git";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<ChangedFilesWidget>;
}

register_widget_action_in!(CancelChangedFiles, ChangedFilesMode, ChangedFilesWidget::cancel);
