//! A list of places a symbol is, offered as a picker.

use std::any::Any;
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::Path;
use std::path::PathBuf;

use gen_lsp_types::PartialResultParams;
use gen_lsp_types::ReferenceContext;
use gen_lsp_types::ReferenceParams;
use gen_lsp_types::ReferencesRequest;
use gen_lsp_types::WorkDoneProgressParams;
use keydo_core::action::ActionRequest;
use keydo_core::action::KeydoAction;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetTarget;
use keydo_core::context::ExecutionContext;
use keydo_core::event::KeydoEvent;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::deps::ratatui::layout::Constraint;
use keydo_core::register_action;
use keydo_core::register_mode;
use keydo_core::register_widget_action_in;
use keydo_core::window::WindowId;
use keydo_picker::ColumnSpec;
use keydo_picker::NucleoMatcher;
use keydo_picker::PickerConfig;
use keydo_picker::PickerItem;
use keydo_picker::PickerRow;
use keydo_picker::PickerWidget;

use crate::Gathered;
use crate::LspPlugin;
use crate::goto;
use crate::goto::ParkedLocations;
use crate::goto::Target;
use crate::servers::status::ServerKey;
use crate::ui::picker;
use crate::ui::picker::Located;
use crate::wire::capabilities::Feature;

/// Every server asked has answered a references request.
pub(crate) struct ReferencesResolved;

impl KeydoEvent for ReferencesResolved {
    type Payload = ResolvedReferences;
}

pub(crate) struct ResolvedReferences {
    pub window_id: WindowId,
    pub gathered: Gathered<Vec<Target>>,
}

/// One place a symbol is used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reference {
    /// Absolute.
    path: PathBuf,
    /// Relative to the workspace root, or the whole path when it is outside.
    rel: String,
    /// 1-based.
    line: usize,
    column: usize,
}

impl Reference {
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

impl Located for Reference {
    fn path(&self) -> &Path {
        &self.path
    }

    fn line(&self) -> usize {
        self.line
    }

    fn column(&self) -> usize {
        self.column
    }
}

pub(crate) type ReferencesWidget = PickerWidget<NucleoMatcher<Reference>, Reference>;

pub(crate) struct ReferencesMode;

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
            rel: picker::under_root(&root, &target.path),
            path: target.path,
            line: target.line,
            column: target.column,
        })
        .collect();

    let config = PickerConfig {
        title: format!("{title} ({})", references.len()),
        placeholder: "Filter…".into(),
        columns: vec![ColumnSpec::new("Location", Constraint::Percentage(100)).truncate_start()],
        preview: Some(Box::new(picker::file_preview::<Reference>(&*ctx))),
        debounce_ms: 0,
        recreate_injector_on_query_change: false,
    };

    let dispatch = ctx.dispatch().clone();
    let (widget, injector): (ReferencesWidget, _) = PickerWidget::new(config, None, None, dispatch);
    for reference in references {
        injector.push(reference);
    }

    picker::focus::<ReferencesMode, _, _>(ctx, widget, "references");
}

/// Every server's references in turn, less any at a place already named, by an earlier server or
/// the same one. Two on one line at different columns are two references.
fn merged(answers: &[(ServerKey, Vec<Target>)]) -> Vec<Target> {
    let mut seen = HashSet::new();
    answers
        .iter()
        .flat_map(|(_, targets)| targets)
        .filter(|target| seen.insert((&target.path, target.line, target.column)))
        .cloned()
        .collect()
}

/// Groups references by the order the servers first mentioned each file, then by position.
fn ordered(mut targets: Vec<Target>) -> Vec<Target> {
    let mut first_mention: HashMap<PathBuf, usize> = HashMap::new();
    for target in &targets {
        let next = first_mention.len();
        first_mention.entry(target.path.clone()).or_insert(next);
    }
    targets.sort_by_key(|target| (first_mention[&target.path], target.line, target.column));
    targets
}

// ── Actions ─────────────────────────────────────────────────────────────────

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

pub(crate) struct OpenReferences;

impl KeydoAction for OpenReferences {
    const ID: &'static str = "keydo_lsp.open_references";
    const TITLE: &'static str = "Open References";
    const DESCRIPTION: &'static str = "Open the references picker in a floating client.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ParsedActionParams<picker::BatchArgs>;
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(OpenReferences, crate::LspPlugin::open_references);

pub(crate) struct ShowReferences;

impl KeydoAction for ShowReferences {
    const ID: &'static str = "keydo_lsp.show_references";
    const TITLE: &'static str = "Show References";
    const DESCRIPTION: &'static str = "Mount the references picker in the current window.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ParsedActionParams<picker::BatchArgs>;
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(ShowReferences, crate::LspPlugin::show_references);

/// Launches the floating client that will run [`ShowReferences`].
pub(crate) fn spawn_float(ctx: &mut dyn ExecutionContext, batch: u64) -> PluginActionResult {
    picker::spawn_float(ctx, format!("{} {batch}", ShowReferences::ID))
}

pub(crate) struct OpenReferenceSelection;

impl KeydoAction for OpenReferenceSelection {
    const ID: &'static str = "keydo_lsp.references.open";
    const TITLE: &'static str = "Open Reference";
    const DESCRIPTION: &'static str = "Jump to the selected reference in the originating window.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<ReferencesWidget>;
}

register_widget_action_in!(OpenReferenceSelection, ReferencesMode, picker::open_selected);

pub(crate) struct NextReference;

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

pub(crate) struct PrevReference;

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

pub(crate) struct CancelReferences;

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

impl LspPlugin {
    /// Asks every attached server that offers it where the symbol under the cursor is used.
    pub(crate) fn find_references(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let Some(window_id) = ctx.current_window_id() else { return Ok(PluginActionOutcome::Done) };
        // Even when there turns out to be nothing to ask, the last question's answer is not wanted.
        self.supersede(Feature::References, window_id);
        let Some(buffer_id) = ctx.current_window().and_then(|window| window.active_buffer_id())
        else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(at) = self.selected(window_id, buffer_id, ctx) else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Ok(PluginActionOutcome::Done);
        };
        let params = ReferenceParams {
            // The declaration is one of the places the symbol is.
            context: ReferenceContext { include_declaration: true },
            text_document_position_params: tracked.at(at.position),
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        };
        let dispatch = ctx.dispatch().clone();
        self.ask_all::<ReferencesRequest, _>(
            window_id,
            buffer_id,
            params,
            |_, result| goto::all_targets(result),
            move |gathered| {
                dispatch.dispatch_event::<ReferencesResolved>(ResolvedReferences {
                    window_id,
                    gathered,
                });
            },
        )
    }

    /// Opens one picker on every server's references, in the window that asked.
    pub(crate) fn on_references_resolved(
        &mut self,
        resolved: &ResolvedReferences,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        let gathered = &resolved.gathered;
        if !self.take_gathered(Feature::References, resolved.window_id, gathered.id) {
            return Ok(());
        }
        gathered.log_failures();
        let targets = merged(&gathered.answers);
        if targets.is_empty() {
            if let Some(notification) = gathered.why_empty("No references found") {
                ctx.dispatch().dispatch_event::<UserNotification>(notification);
            }
            return Ok(());
        }
        self.offer_locations(resolved.window_id, "References".into(), targets, ctx)
    }

    /// Parks `targets` and asks `window_id` to open the picker on them.
    pub(crate) fn offer_locations(
        &mut self,
        window_id: WindowId,
        title: String,
        targets: Vec<Target>,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        let batch = self.references.park(ParkedLocations { title, targets });
        let request =
            ActionRequest::typed_plugin::<OpenReferences, _>(picker::BatchArgs { batch })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(window_id, invocation);
        }
        Ok(())
    }

    /// Launches the floating client that will hold the picker.
    pub(crate) fn open_references(
        &mut self,
        payload: &ParsedActionParams<picker::BatchArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        spawn_float(ctx, payload.params.batch)
    }

    /// Mounts the picker, in the floating client.
    pub(crate) fn show_references(
        &mut self,
        payload: &ParsedActionParams<picker::BatchArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let Some(parked) = self.references.claim(payload.params.batch) else {
            return Ok(PluginActionOutcome::Done);
        };
        mount(ctx, &parked.title, parked.targets);
        Ok(PluginActionOutcome::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(path: &str, line: usize, column: usize) -> Target {
        Target { path: PathBuf::from(path), line, column }
    }

    fn server(name: &str) -> ServerKey {
        ServerKey { name: name.into(), root: PathBuf::from("/w") }
    }

    #[test]
    fn two_servers_references_keep_their_order_without_repeats() {
        let answers = [
            (server("pyright"), vec![target("/w/a.py", 3, 5), target("/w/b.py", 1, 1)]),
            (server("ruff"), vec![target("/w/b.py", 1, 1), target("/w/c.py", 7, 2)]),
        ];

        assert_eq!(
            merged(&answers),
            [target("/w/a.py", 3, 5), target("/w/b.py", 1, 1), target("/w/c.py", 7, 2)]
        );
    }

    #[test]
    fn two_references_on_one_line_are_both_kept() {
        let answers = [
            (server("pyright"), vec![target("/w/a.py", 3, 5)]),
            (server("ruff"), vec![target("/w/a.py", 3, 12)]),
        ];

        assert_eq!(merged(&answers), [target("/w/a.py", 3, 5), target("/w/a.py", 3, 12)]);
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
}
