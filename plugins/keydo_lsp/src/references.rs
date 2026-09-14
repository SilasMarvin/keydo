//! A list of places a symbol is, offered as a picker.
//!
//! Find references is why this exists and goto definition shares it: a trait method or a macro
//! has more than one definition, and `Location[]` is the same answer either way. What differs
//! is when a list is worth showing. References always is — there is no first answer worth
//! jumping to blind — while a definition usually has exactly one, and a picker for one row is
//! a key press asking for another.
//!
//! The picker runs in its own floating window, which is a different window from the one that
//! asked: the results are parked on the plugin between the two, and the window that asked
//! rides along so the jump lands back where it started.
//!
//! A server answers with positions and nothing else — a `Location` is a URI and a range — so
//! what is at each of them is the picker's file preview, which reads the selected file and
//! only that one.

use std::any::Any;
use std::collections::HashMap;
use std::path::Path;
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
use keydo_core::event::KeydoEvent;
use keydo_core::plugin::deps::clap;
use keydo_core::plugin::deps::ratatui::layout::Constraint;
use keydo_core::register_action;
use keydo_core::register_mode;
use keydo_core::register_widget_action_in;
use keydo_core::tui::widget::WidgetId;
use keydo_core::window::WindowId;
use keydo_core_actions::FilePosition;
use keydo_core_actions::OpenFile;
use keydo_core_actions::OpenFileArgs;
use keydo_picker::ColumnSpec;
use keydo_picker::NucleoMatcher;
use keydo_picker::PickerConfig;
use keydo_picker::PickerItem;
use keydo_picker::PickerRefresh;
use keydo_picker::PickerRow;
use keydo_picker::PickerWidget;
use keydo_picker::preview::file::FilePreviewWidget;
use keydo_picker::preview::file::FileTarget;
use serde::Deserialize;
use serde::Serialize;

use crate::goto::Target;

/// A server answered a references request. Carries the window that asked, because the answer
/// arrives on the server's task, which has no window of its own.
pub struct ReferencesResolved;

impl KeydoEvent for ReferencesResolved {
    type Scope = keydo_core::event::Global;
    type Payload = ResolvedReferences;
}

pub struct ResolvedReferences {
    pub window_id: WindowId,
    /// What the picker is a list of, which is not always references.
    pub title: String,
    pub targets: Vec<Target>,
}

/// How many unclaimed answers to keep.
///
/// An answer is parked until its pane appears and claims it, and a pane that never appears —
/// a multiplexer that refused to open one — would otherwise hold its answer forever.
pub(crate) const UNCLAIMED_LIMIT: usize = 4;

/// One place a symbol is used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    /// Absolute, because that is what opening it takes.
    path: PathBuf,
    /// Relative to the workspace root when it is under it, because that is what is worth
    /// reading. A reference into a dependency keeps its whole path.
    rel: String,
    /// 1-based, as the open-file action counts.
    line: usize,
    column: usize,
}

impl Reference {
    /// `path:line:column`, the way a reference has always been written down.
    fn location(&self) -> String {
        format!("{}:{}:{}", self.rel, self.line, self.column)
    }
}

impl PickerItem for Reference {
    fn filter_text(&self) -> String {
        self.location()
    }

    fn render_row(&self) -> PickerRow {
        PickerRow::new().cell(self.location())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub type ReferencesWidget = PickerWidget<NucleoMatcher<Reference>, Reference>;

pub struct ReferencesMode;

register_mode! {
    ReferencesMode {
        const ID: &'static str = "keydo_lsp.references";
        const TITLE: &'static str = "References";
        const DESCRIPTION: &'static str = "Pick from the places a symbol is used.";
        type Widget = ReferencesWidget;
    }
}

/// Builds the picker and mounts it as this window's main focus.
pub(crate) fn mount(ctx: &mut dyn ExecutionContext, title: &str, targets: Vec<Target>) {
    let root = ctx.workspace().active_root().clone();
    let references: Vec<Reference> = ordered(targets)
        .into_iter()
        .map(|target| Reference {
            rel: relative(&root, &target.path),
            path: target.path,
            line: target.line,
            column: target.column,
        })
        .collect();

    let preview = FilePreviewWidget::new(
        // The preview counts lines from zero and a reference counts from one.
        Box::new(|reference: &Reference| {
            FileTarget::new(reference.path.clone(), Some(reference.line.saturating_sub(1)))
        }),
        &*ctx,
    );
    let config = PickerConfig {
        title: format!("{title} ({})", references.len()),
        placeholder: "Filter…".into(),
        // Truncated from the start, so a path too long to fit loses its root rather than the
        // file and line that say which reference this is.
        columns: vec![ColumnSpec::new("Location", Constraint::Percentage(100)).truncate_start()],
        preview: Some(Box::new(preview)),
        debounce_ms: 0,
        recreate_injector_on_query_change: false,
    };

    let dispatch = ctx.dispatch().clone();
    let (widget, injector): (ReferencesWidget, _) = PickerWidget::new(config, None, None, dispatch);
    // Straight in: the whole answer is already in hand, and nothing here reads a file.
    for reference in references {
        injector.push(reference);
    }

    let handle = ctx.window().set_main_focus::<ReferencesMode>(widget);
    if let Err(err) = ctx.window().set_focus(handle) {
        tracing::error!("failed to focus the references picker: {err}");
        return;
    }
    ctx.window().on::<PickerRefresh>().target_focus(handle).call(ReferencesWidget::on_refresh);
}

/// Gathers references by file, keeping files in the order the server first mentioned them and
/// ordering within a file by position.
///
/// A symbol's uses are read file by file, so a list that jumps between files and back is
/// harder to walk than the same list grouped — whatever order the server happened to answer in.
fn ordered(targets: Vec<Target>) -> Vec<Target> {
    let mut order: Vec<PathBuf> = Vec::new();
    let mut groups: HashMap<PathBuf, Vec<Target>> = HashMap::new();
    for target in targets {
        let entry = groups.entry(target.path.clone());
        if matches!(entry, std::collections::hash_map::Entry::Vacant(_)) {
            order.push(target.path.clone());
        }
        entry.or_default().push(target);
    }
    order
        .into_iter()
        .flat_map(|path| {
            let mut group = groups.remove(&path).unwrap_or_default();
            group.sort_by_key(|target| (target.line, target.column));
            group
        })
        .collect()
}

/// `path` as the user would name it: relative to the workspace when it is inside it, whole
/// when it is not, since a reference into a dependency has no relative name worth showing.
fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).display().to_string()
}

fn open_selected(
    picker: &mut ReferencesWidget,
    widget_id: WidgetId,
    _payload: &(),
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<ReferencesWidget> {
    let origin = ctx.window().origin().window_id;
    if let Some(item) = picker.selected_item() {
        let request = ActionRequest::typed_plugin::<OpenFile, _>(OpenFileArgs {
            path: item.path,
            position: Some(FilePosition { line: item.line, column: Some(item.column) }),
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

/// The key the user presses. Asks the server; the picker comes later.
pub struct FindReferences;

impl KeydoAction for FindReferences {
    const ID: &'static str = "keydo_lsp.find_references";
    const TITLE: &'static str = "Find References";
    const DESCRIPTION: &'static str = "List every place the symbol under the cursor is used.";
    const CATEGORY: &'static str = "LSP";
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(FindReferences, crate::LspPlugin::find_references);

/// Internal: dispatched to the window that asked, once an answer is in hand. Opening the pane
/// needs a window, and the handler that receives the answer has none.
pub struct OpenReferences;

#[derive(Debug, Clone, clap::Parser, Serialize, Deserialize)]
pub struct BatchArgs {
    /// Which answer to show. A pane launched for one question does not show another's.
    pub batch: u64,
}

impl KeydoAction for OpenReferences {
    const ID: &'static str = "keydo_lsp.open_references";
    const TITLE: &'static str = "Open References";
    const DESCRIPTION: &'static str = "Open the references picker in a floating client.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ParsedActionParams<BatchArgs>;
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(OpenReferences, crate::LspPlugin::open_references);

/// Internal: run by the floating client, in the window that will hold the picker.
pub struct ShowReferences;

impl KeydoAction for ShowReferences {
    const ID: &'static str = "keydo_lsp.show_references";
    const TITLE: &'static str = "Show References";
    const DESCRIPTION: &'static str = "Mount the references picker in the current window.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ParsedActionParams<BatchArgs>;
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(ShowReferences, crate::LspPlugin::show_references);

/// Launches the floating client that will run [`ShowReferences`].
pub(crate) fn spawn_float(ctx: &mut dyn ExecutionContext, batch: u64) -> PluginActionResult {
    let mut command = std::process::Command::new("kdc");
    command.arg("--action");
    command.arg(format!("{} {batch}", ShowReferences::ID));
    command.add_server_arg(ctx);
    command.add_origin_window_arg(ctx);
    command.run_in_pane(ctx, LaunchMode::Float)?;
    Ok(PluginActionOutcome::Done)
}

pub struct OpenReferenceSelection;

impl KeydoAction for OpenReferenceSelection {
    const ID: &'static str = "keydo_lsp.references.open";
    const TITLE: &'static str = "Open Reference";
    const DESCRIPTION: &'static str = "Jump to the selected reference in the originating window.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<ReferencesWidget>;
}

register_widget_action_in!(OpenReferenceSelection, ReferencesMode, open_selected);

pub struct NextReference;

impl KeydoAction for NextReference {
    const ID: &'static str = "keydo_lsp.references.next";
    const TITLE: &'static str = "Next Reference";
    const DESCRIPTION: &'static str = "Move selection down.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<ReferencesWidget>;
}

register_widget_action_in!(NextReference, ReferencesMode, ReferencesWidget::select_next);

pub struct PrevReference;

impl KeydoAction for PrevReference {
    const ID: &'static str = "keydo_lsp.references.prev";
    const TITLE: &'static str = "Previous Reference";
    const DESCRIPTION: &'static str = "Move selection up.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<ReferencesWidget>;
}

register_widget_action_in!(PrevReference, ReferencesMode, ReferencesWidget::select_prev);

pub struct CancelReferences;

impl KeydoAction for CancelReferences {
    const ID: &'static str = "keydo_lsp.references.cancel";
    const TITLE: &'static str = "Cancel References";
    const DESCRIPTION: &'static str = "Close the picker.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<ReferencesWidget>;
}

register_widget_action_in!(CancelReferences, ReferencesMode, ReferencesWidget::cancel);

#[cfg(test)]
mod tests {
    use super::*;

    fn target(path: &str, line: usize, column: usize) -> Target {
        Target { path: PathBuf::from(path), line, column }
    }

    #[test]
    fn a_row_says_where_the_reference_is() {
        let reference = Reference {
            path: PathBuf::from("/w/src/a.rs"),
            rel: "src/a.rs".into(),
            line: 12,
            column: 5,
        };

        assert_eq!(reference.location(), "src/a.rs:12:5");
        assert_eq!(reference.filter_text(), "src/a.rs:12:5", "filtering reaches the file and line");
    }

    /// A symbol's uses are read file by file, whatever order the server answered in.
    #[test]
    fn references_in_the_same_file_are_gathered_together() {
        let targets =
            vec![target("/w/a.rs", 9, 1), target("/w/b.rs", 2, 1), target("/w/a.rs", 3, 1)];

        let ordered = ordered(targets);

        assert_eq!(
            ordered
                .iter()
                .map(|target| (target.path.to_str().expect("utf-8"), target.line))
                .collect::<Vec<_>>(),
            [("/w/a.rs", 3), ("/w/a.rs", 9), ("/w/b.rs", 2)],
            "files keep the order they came in, and within a file the order they are read in"
        );
    }

    #[test]
    fn a_path_outside_the_workspace_keeps_its_whole_name() {
        let root = Path::new("/w");

        assert_eq!(relative(root, Path::new("/w/src/a.rs")), "src/a.rs");
        assert_eq!(relative(root, Path::new("/elsewhere/b.rs")), "/elsewhere/b.rs");
    }
}
