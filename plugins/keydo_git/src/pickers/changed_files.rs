//! Changed-files picker: the working-tree changes (unstaged + untracked), with a diff
//! preview against the current base. Enter opens the file in the originating window.

use std::any::Any;
use std::path::PathBuf;

use keydo_core::action::Action;
use keydo_core::action::ClapParams;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::context::CtxMut;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::mode::Mode;
use keydo_core::plugin::deps::ratatui::layout::Constraint;
use keydo_core::register_action;
use keydo_core::register_mode;
use keydo_core_actions::OpenFile;
use keydo_core_actions::OpenFileArgs;
use keydo_picker::ColumnSpec;
use keydo_picker::NucleoMatcher;
use keydo_picker::PickerConfig;
use keydo_picker::PickerInjector;
use keydo_picker::PickerItem;
use keydo_picker::PickerRow;
use keydo_picker::PickerWidget;
use keydo_stdx::error::with_causes;

use crate::GitPlugin;
use crate::diff::DiffBase;
use crate::pickers::BaseArgs;
use crate::pickers::mount_picker;
use crate::pickers::preview::DiffTarget;
use crate::pickers::preview::GitDiffPreview;
use crate::pickers::spawn_float_picker;
use crate::repo::changed_files_against;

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

impl Mode for ChangedFilesMode {
    const ID: &'static str = "keydo_git.changed_files";
    const TITLE: &'static str = "Changed Files";
    const DESCRIPTION: &'static str = "Git changed-files picker.";
    type Widget = ChangedFilesWidget;
}

register_mode!(ChangedFilesMode);

/// Build and mount the picker in the current (floating) window.
fn show(ctx: &mut CtxMut<'_, InWindow>, base: DiffBase) {
    let preview_base = base.clone();
    let preview = GitDiffPreview::new(
        Box::new(move |item: &GitStatusItem| {
            Some(DiffTarget { path: item.path.clone(), base: preview_base.clone(), focus: None })
        }),
        ctx.read_only(),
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
    mount_picker::<ChangedFilesMode, _>(ctx, config, move |root, injector| {
        spawn_status_walker(root, base, injector);
    });
}

fn spawn_status_walker(root: PathBuf, base: DiffBase, injector: PickerInjector<GitStatusItem>) {
    let spawned = std::thread::Builder::new().name("keydo.git-status".into()).spawn(move || {
        for file in changed_files_against(&root, &base) {
            injector.push(GitStatusItem { path: file.path, rel: file.rel, code: file.kind.code() });
        }
    });
    if let Err(err) = spawned {
        tracing::error!("Could not spawn git status walker: {}", with_causes(&err));
    }
}

fn open_selected(
    picker: &mut ChangedFilesWidget,
    _payload: &(),
    ctx: &mut CtxMut<'_, Of<ChangedFilesWidget>>,
) -> anyhow::Result<WidgetActionOutcome<ChangedFilesWidget>> {
    let origin = ctx.origin().window_id;
    if let Some(item) = picker.selected_item() {
        ctx.dispatch_action_in::<OpenFile>(
            origin,
            OpenFileArgs { path: item.path, position: None },
        );
    }
    picker.close();
    ctx.remove();
    Ok(WidgetActionOutcome::done())
}

// ── Actions ─────────────────────────────────────────────────────────────────

pub struct OpenChangedFiles;

impl Action for OpenChangedFiles {
    const ID: &'static str = "keydo_git.open_changed_files";
    const TITLE: &'static str = "Open Changed Files";
    const DESCRIPTION: &'static str =
        "List the files changed since a base, HEAD unless another is given.";
    const CATEGORY: &'static str = "Git";
    type Params = ClapParams<BaseArgs>;
    type Target = PluginTarget<GitPlugin>;
}

register_action!(OpenChangedFiles, open_changed_files);

fn open_changed_files(
    _: &mut GitPlugin,
    params: &ClapParams<BaseArgs>,
    ctx: &mut CtxMut<'_, InWindow>,
) -> anyhow::Result<()> {
    spawn_float_picker(ctx, ShowChangedFiles::ID, &params.base)
}

pub struct ShowChangedFiles;

impl Action for ShowChangedFiles {
    const ID: &'static str = "keydo_git.show_changed_files";
    const TITLE: &'static str = "Show Changed Files";
    const DESCRIPTION: &'static str = "Show the changed files picker in the current window.";
    const CATEGORY: &'static str = "Git";
    const SEARCHABLE: bool = false;
    type Params = ClapParams<BaseArgs>;
    type Target = PluginTarget<GitPlugin>;
}

register_action!(ShowChangedFiles, show_changed_files);

fn show_changed_files(
    _: &mut GitPlugin,
    params: &ClapParams<BaseArgs>,
    ctx: &mut CtxMut<'_, InWindow>,
) -> anyhow::Result<()> {
    show(ctx, DiffBase::parse(&params.base));
    Ok(())
}

pub struct OpenSelectedChangedFile;

impl Action for OpenSelectedChangedFile {
    const ID: &'static str = "keydo_git.open_selected_changed_file";
    const TITLE: &'static str = "Open Selected Changed File";
    const DESCRIPTION: &'static str =
        "Open the selected changed file in the window the picker was opened from.";
    const CATEGORY: &'static str = "Git";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<ChangedFilesWidget>;
}

register_action!(OpenSelectedChangedFile, in ChangedFilesMode, open_selected);

pub struct NextChangedFileItem;

impl Action for NextChangedFileItem {
    const ID: &'static str = "keydo_git.next_changed_file_item";
    const TITLE: &'static str = "Next Changed File Item";
    const DESCRIPTION: &'static str = "Move to the next changed file in the list.";
    const CATEGORY: &'static str = "Git";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<ChangedFilesWidget>;
}

register_action!(NextChangedFileItem, in ChangedFilesMode, ChangedFilesWidget::select_next);

pub struct PrevChangedFileItem;

impl Action for PrevChangedFileItem {
    const ID: &'static str = "keydo_git.prev_changed_file_item";
    const TITLE: &'static str = "Previous Changed File Item";
    const DESCRIPTION: &'static str = "Move to the previous changed file in the list.";
    const CATEGORY: &'static str = "Git";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<ChangedFilesWidget>;
}

register_action!(PrevChangedFileItem, in ChangedFilesMode, ChangedFilesWidget::select_prev);

pub struct CancelChangedFiles;

impl Action for CancelChangedFiles {
    const ID: &'static str = "keydo_git.cancel_changed_files";
    const TITLE: &'static str = "Cancel Changed Files";
    const DESCRIPTION: &'static str = "Close the changed files picker.";
    const CATEGORY: &'static str = "Git";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<ChangedFilesWidget>;
}

register_action!(CancelChangedFiles, in ChangedFilesMode, ChangedFilesWidget::cancel);
