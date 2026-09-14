//! Find references: every place a symbol is used, offered as a list.
//!
//! A list is the whole point — unlike a definition there is no first answer worth jumping to
//! blind — so the results open a picker rather than moving the cursor. The picker runs in its
//! own floating window, which is a different window from the one that asked: the results are
//! parked on the plugin between the two, and the window that asked rides along so the jump
//! lands back where it started.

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
use keydo_picker::PickerInjector;
use keydo_picker::PickerItem;
use keydo_picker::PickerRefresh;
use keydo_picker::PickerRow;
use keydo_picker::PickerWidget;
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
    pub targets: Vec<Target>,
}

/// How many unclaimed answers to keep.
///
/// An answer is parked until its pane appears and claims it, and a pane that never appears —
/// a multiplexer that refused to open one — would otherwise hold its answer forever.
pub(crate) const UNCLAIMED_LIMIT: usize = 4;

/// A place a symbol is used, and the line it sits on once that is known. The text comes from
/// an open buffer where there is one and from disk otherwise, so it is filled in two stages.
pub(crate) type Found = Vec<(Target, Option<String>)>;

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
    /// The line itself, without its indentation. Empty when the file could not be read.
    text: String,
}

impl Reference {
    /// `path:line:column`, the way a reference has always been written down.
    fn location(&self) -> String {
        format!("{}:{}:{}", self.rel, self.line, self.column)
    }
}

impl PickerItem for Reference {
    /// Both the location and the line, so typing a file name narrows to a file and typing
    /// code narrows to a use.
    fn filter_text(&self) -> String {
        format!("{} {}", self.location(), self.text)
    }

    fn render_row(&self) -> PickerRow {
        PickerRow::new().cell(self.location()).cell(&self.text)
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
pub(crate) fn mount(ctx: &mut dyn ExecutionContext, found: Found) {
    let root = ctx.workspace().active_root().clone();
    let dispatch = ctx.dispatch().clone();
    let config = PickerConfig {
        title: format!("References ({})", found.len()),
        placeholder: "Filter references…".into(),
        // Truncated from the start, so a path too long to fit loses its root rather than
        // the file and line that say which reference this is.
        columns: vec![
            ColumnSpec::new("Location", Constraint::Percentage(30)).truncate_start(),
            ColumnSpec::new("Text", Constraint::Fill(1)),
        ],
        // A list, not a viewer: every row already carries the line it points at, and a
        // reference is read in place rather than previewed.
        preview: None,
        debounce_ms: 0,
        recreate_injector_on_query_change: false,
    };

    let (widget, injector): (ReferencesWidget, _) = PickerWidget::new(config, None, None, dispatch);
    spawn_reader(root, found, injector);

    let handle = ctx.window().set_main_focus::<ReferencesMode>(widget);
    if let Err(err) = ctx.window().set_focus(handle) {
        tracing::error!("failed to focus the references picker: {err}");
        return;
    }
    ctx.window().on::<PickerRefresh>().target_focus(handle).call(ReferencesWidget::on_refresh);
}

/// Reads the line each reference sits on and streams the rows in.
///
/// Off the main loop because it is file I/O: a symbol used in fifty files is fifty reads, and
/// the picker is built to fill as they land rather than wait for all of them.
fn spawn_reader(root: PathBuf, found: Found, injector: PickerInjector<Reference>) {
    let spawned =
        std::thread::Builder::new().name("keydo.lsp-references".into()).spawn(move || {
            for (path, mut group) in grouped(found) {
                // One read per file, and none at all for a file whose lines all came from a
                // buffer that is already open.
                if group.iter().any(|(_, text)| text.is_none()) {
                    let lines = std::fs::read_to_string(&path).ok();
                    for (target, text) in &mut group {
                        if text.is_none() {
                            *text = lines.as_deref().map(|file| line_of(file, target.line));
                        }
                    }
                }
                let rel = relative(&root, &path);
                for (target, text) in group {
                    injector.push(Reference {
                        path: path.clone(),
                        rel: rel.clone(),
                        line: target.line,
                        column: target.column,
                        text: text.unwrap_or_default(),
                    });
                }
            }
        });
    if let Err(err) = spawned {
        tracing::error!("failed to spawn the references reader: {err}");
    }
}

/// Gathers references by file, keeping files in the order the server first mentioned them and
/// ordering within a file by position.
///
/// Grouping is what makes one read per file possible, and reading a symbol's uses file by file
/// is how anyone reads them anyway.
fn grouped(found: Found) -> Vec<(PathBuf, Found)> {
    let mut order: Vec<PathBuf> = Vec::new();
    let mut groups: HashMap<PathBuf, Found> = HashMap::new();
    for (target, text) in found {
        let entry = groups.entry(target.path.clone());
        if matches!(entry, std::collections::hash_map::Entry::Vacant(_)) {
            order.push(target.path.clone());
        }
        entry.or_default().push((target, text));
    }
    order
        .into_iter()
        .map(|path| {
            let mut group = groups.remove(&path).unwrap_or_default();
            group.sort_by_key(|(target, _)| (target.line, target.column));
            (path, group)
        })
        .collect()
}

/// A line as a reference shows it: no indentation, no terminator. The indentation is the one
/// part of a line that says nothing about the reference on it.
pub(crate) fn shown(line: &str) -> String {
    line.trim_end_matches(['\n', '\r']).trim_start().to_string()
}

/// The 1-based `line` of `text`, or empty if the file is shorter than the server said — which
/// is what a file edited on disk since looks like.
fn line_of(text: &str, line: usize) -> String {
    shown(text.lines().nth(line.saturating_sub(1)).unwrap_or_default())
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
    fn a_row_shows_where_the_reference_is_and_what_is_there() {
        let reference = Reference {
            path: PathBuf::from("/w/src/a.rs"),
            rel: "src/a.rs".into(),
            line: 12,
            column: 5,
            text: "let x = compute();".into(),
        };

        assert_eq!(reference.location(), "src/a.rs:12:5");
        assert_eq!(
            reference.filter_text(),
            "src/a.rs:12:5 let x = compute();",
            "filtering reaches both the file and the line"
        );
    }

    /// Grouping is what makes it one read per file rather than one per reference.
    #[test]
    fn references_in_the_same_file_are_gathered_together() {
        let found = vec![
            (target("/w/a.rs", 9, 1), None),
            (target("/w/b.rs", 2, 1), None),
            (target("/w/a.rs", 3, 1), None),
        ];

        let groups = grouped(found);

        assert_eq!(groups.len(), 2, "two files, three references");
        assert_eq!(groups[0].0, PathBuf::from("/w/a.rs"), "files keep the order they came in");
        assert_eq!(
            groups[0].1.iter().map(|(target, _)| target.line).collect::<Vec<_>>(),
            [3, 9],
            "and within a file, the order they are read in"
        );
    }

    #[test]
    fn a_line_is_shown_without_its_indentation() {
        let file = "fn main() {\n        let x = compute();\n}\n";

        assert_eq!(line_of(file, 2), "let x = compute();");
    }

    /// A file shorter than the server thinks is one edited outside the editor. The reference
    /// is still worth listing — the jump lands on a real file — so it shows without text
    /// rather than being dropped.
    #[test]
    fn a_line_past_the_end_of_the_file_is_shown_empty() {
        assert_eq!(line_of("one\ntwo\n", 9), "");
    }

    #[test]
    fn a_path_outside_the_workspace_keeps_its_whole_name() {
        let root = Path::new("/w");

        assert_eq!(relative(root, Path::new("/w/src/a.rs")), "src/a.rs");
        assert_eq!(relative(root, Path::new("/elsewhere/b.rs")), "/elsewhere/b.rs");
    }
}
