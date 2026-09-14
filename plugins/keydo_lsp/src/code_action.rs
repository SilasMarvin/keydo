//! Code actions: what a server can do to the code where the cursor is.
//!
//! The shape find references established — ask, park the answer, float a picker, apply the
//! choice back in the window that asked — with one difference. A reference is a place, so the
//! picker carries the whole answer; a code action is an edit across files, so the picker
//! carries only the titles and the edits stay parked on the plugin. What crosses to the
//! floating window is a batch number and an index, and what comes back is the same pair.
//!
//! Actions arrive with their edits already computed. A server may instead send an action with
//! no `edit` and expect `codeAction/resolve`, or send a `Command` to run through
//! `workspace/executeCommand`; both are how a server avoids computing edits nobody asked for,
//! and both are things a client opts into. This one does not, so servers compute eagerly and
//! there is nothing to resolve. Anything that arrives without an edit is dropped rather than
//! offered as a row that would do nothing.

use std::any::Any;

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
use keydo_picker::ColumnSpec;
use keydo_picker::NucleoMatcher;
use keydo_picker::PickerConfig;
use keydo_picker::PickerItem;
use keydo_picker::PickerRefresh;
use keydo_picker::PickerRow;
use keydo_picker::PickerWidget;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

use crate::workspace::WorkspaceEdit;

/// A server answered a code action request. Carries the window that asked, because the answer
/// arrives on the server's task, which has no window of its own.
pub struct CodeActionsResolved;

impl KeydoEvent for CodeActionsResolved {
    type Scope = keydo_core::event::Global;
    type Payload = ResolvedCodeActions;
}

pub struct ResolvedCodeActions {
    pub window_id: WindowId,
    pub offered: Vec<Offered>,
}

/// One thing a server offered to do, with the edit it would make.
#[derive(Debug, Clone)]
pub struct Offered {
    pub title: String,
    pub edit: WorkspaceEdit,
}

/// A row in the picker: what it says, and where the edit for it is parked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    batch: u64,
    index: usize,
    title: String,
}

impl PickerItem for Choice {
    fn filter_text(&self) -> String {
        self.title.clone()
    }

    fn render_row(&self) -> PickerRow {
        PickerRow::new().cell(self.title.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Every action the server offered that it also said how to perform.
///
/// The result is `(Command | CodeAction)[] | null`. A `Command` has no `edit` and would need
/// `workspace/executeCommand` to run, so it reads the same as an unresolved action here: an
/// offer this client cannot take, and a row that would do nothing is worse than no row.
pub fn offered_from(result: &Value) -> Vec<Offered> {
    let Some(items) = result.as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let wire: WireAction = serde_json::from_value(item.clone()).ok()?;
            // A server says an action is disabled to explain *why* it cannot be taken here.
            // Offering it anyway would be offering a row that refuses.
            if wire.disabled.is_some() {
                return None;
            }
            let edit = WorkspaceEdit::from_wire(&wire.edit?).ok()?;
            if edit.is_empty() {
                return None;
            }
            Some(Offered { title: wire.title, edit })
        })
        .collect()
}

#[derive(Deserialize)]
struct WireAction {
    title: String,
    /// Absent on a `Command`, and on an action the server wants resolved first.
    #[serde(default)]
    edit: Option<Value>,
    /// Present when the server is saying this one cannot be applied here.
    #[serde(default)]
    disabled: Option<Value>,
}

pub type CodeActionsWidget = PickerWidget<NucleoMatcher<Choice>, Choice>;

pub struct CodeActionsMode;

register_mode! {
    CodeActionsMode {
        const ID: &'static str = "keydo_lsp.code_actions";
        const TITLE: &'static str = "Code Actions";
        const DESCRIPTION: &'static str = "Pick something for the server to do here.";
        type Widget = CodeActionsWidget;
    }
}

/// Builds the picker and mounts it as this window's main focus.
///
/// No preview: what an action would do is a diff of files that are not open yet, which is a
/// different thing from showing a file, and the titles say what each one is.
pub(crate) fn mount(ctx: &mut dyn ExecutionContext, batch: u64, titles: Vec<String>) {
    let choices: Vec<Choice> = titles
        .into_iter()
        .enumerate()
        // The server's order, which is its own ranking of what is most likely wanted here:
        // rust-analyzer puts the quickfix for a diagnostic above the refactors.
        .map(|(index, title)| Choice { batch, index, title })
        .collect();

    let config = PickerConfig {
        title: format!("Code Actions ({})", choices.len()),
        placeholder: "Filter actions…".into(),
        columns: vec![ColumnSpec::new("Action", Constraint::Percentage(100))],
        preview: None,
        debounce_ms: 0,
        recreate_injector_on_query_change: false,
    };

    let dispatch = ctx.dispatch().clone();
    let (widget, injector): (CodeActionsWidget, _) =
        PickerWidget::new(config, None, None, dispatch);
    // Straight in: the whole answer is already in hand, and nothing here reads a file.
    for choice in choices {
        injector.push(choice);
    }

    let handle = ctx.window().set_main_focus::<CodeActionsMode>(widget);
    if let Err(err) = ctx.window().set_focus(handle) {
        tracing::error!("failed to focus the code actions picker: {err}");
        return;
    }
    ctx.window().on::<PickerRefresh>().target_focus(handle).call(CodeActionsWidget::on_refresh);
}

/// Asks the plugin to perform the selected action, naming it rather than carrying it: the edit
/// never left the plugin, and a batch and an index are the whole of what this window knows.
fn apply_selected(
    picker: &mut CodeActionsWidget,
    widget_id: WidgetId,
    _payload: &(),
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<CodeActionsWidget> {
    let origin = ctx.window().origin().window_id;
    if let Some(item) = picker.selected_item() {
        let request = ActionRequest::typed_plugin::<ApplyCodeAction, _>(ChoiceArgs {
            batch: item.batch,
            index: item.index,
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
pub struct CodeActions;

impl KeydoAction for CodeActions {
    const ID: &'static str = "keydo_lsp.code_actions";
    const TITLE: &'static str = "Code Actions";
    const DESCRIPTION: &'static str = "Offer what the server can do to the code under the cursor.";
    const CATEGORY: &'static str = "LSP";
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(CodeActions, crate::LspPlugin::code_actions);

#[derive(Debug, Clone, clap::Parser, Serialize, Deserialize)]
pub struct BatchArgs {
    /// Which answer to show. A pane launched for one question does not show another's.
    pub batch: u64,
}

/// Internal: dispatched to the window that asked, once an answer is in hand. Opening the pane
/// needs a window, and the handler that receives the answer has none.
pub struct OpenCodeActions;

impl KeydoAction for OpenCodeActions {
    const ID: &'static str = "keydo_lsp.open_code_actions";
    const TITLE: &'static str = "Open Code Actions";
    const DESCRIPTION: &'static str = "Open the code actions picker in a floating client.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ParsedActionParams<BatchArgs>;
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(OpenCodeActions, crate::LspPlugin::open_code_actions);

/// Internal: run by the floating client, in the window that will hold the picker.
pub struct ShowCodeActions;

impl KeydoAction for ShowCodeActions {
    const ID: &'static str = "keydo_lsp.show_code_actions";
    const TITLE: &'static str = "Show Code Actions";
    const DESCRIPTION: &'static str = "Mount the code actions picker in the current window.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ParsedActionParams<BatchArgs>;
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(ShowCodeActions, crate::LspPlugin::show_code_actions);

#[derive(Debug, Clone, clap::Parser, Serialize, Deserialize)]
pub struct ChoiceArgs {
    pub batch: u64,
    pub index: usize,
}

/// Internal: performs one parked action. Lives on the plugin because the edit does.
pub struct ApplyCodeAction;

impl KeydoAction for ApplyCodeAction {
    const ID: &'static str = "keydo_lsp.apply_code_action";
    const TITLE: &'static str = "Apply Code Action";
    const DESCRIPTION: &'static str = "Apply the chosen code action's edits.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ParsedActionParams<ChoiceArgs>;
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(ApplyCodeAction, crate::LspPlugin::apply_code_action);

/// Launches the floating client that will run [`ShowCodeActions`].
pub(crate) fn spawn_float(ctx: &mut dyn ExecutionContext, batch: u64) -> PluginActionResult {
    let mut command = std::process::Command::new("kdc");
    command.arg("--action");
    command.arg(format!("{} {batch}", ShowCodeActions::ID));
    command.add_server_arg(ctx);
    command.add_origin_window_arg(ctx);
    command.run_in_pane(ctx, LaunchMode::Float)?;
    Ok(PluginActionOutcome::Done)
}

pub struct ApplyCodeActionSelection;

impl KeydoAction for ApplyCodeActionSelection {
    const ID: &'static str = "keydo_lsp.code_actions.apply";
    const TITLE: &'static str = "Apply Code Action";
    const DESCRIPTION: &'static str = "Apply the selected action.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<CodeActionsWidget>;
}

register_widget_action_in!(ApplyCodeActionSelection, CodeActionsMode, apply_selected);

pub struct NextCodeAction;

impl KeydoAction for NextCodeAction {
    const ID: &'static str = "keydo_lsp.code_actions.next";
    const TITLE: &'static str = "Next Code Action";
    const DESCRIPTION: &'static str = "Move selection down.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<CodeActionsWidget>;
}

register_widget_action_in!(NextCodeAction, CodeActionsMode, CodeActionsWidget::select_next);

pub struct PrevCodeAction;

impl KeydoAction for PrevCodeAction {
    const ID: &'static str = "keydo_lsp.code_actions.prev";
    const TITLE: &'static str = "Previous Code Action";
    const DESCRIPTION: &'static str = "Move selection up.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<CodeActionsWidget>;
}

register_widget_action_in!(PrevCodeAction, CodeActionsMode, CodeActionsWidget::select_prev);

pub struct CancelCodeActions;

impl KeydoAction for CancelCodeActions {
    const ID: &'static str = "keydo_lsp.code_actions.cancel";
    const TITLE: &'static str = "Cancel Code Actions";
    const DESCRIPTION: &'static str = "Close the picker.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<CodeActionsWidget>;
}

register_widget_action_in!(CancelCodeActions, CodeActionsMode, CodeActionsWidget::cancel);

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn edit(uri: &str) -> Value {
        json!({
            "changes": {
                uri: [{
                    "range": { "start": { "line": 0, "character": 0 },
                               "end": { "line": 0, "character": 0 } },
                    "newText": "use std::collections::HashMap;\n",
                }]
            }
        })
    }

    #[test]
    fn an_action_is_read_with_the_edit_it_would_make() {
        let result = json!([
            { "title": "Import `HashMap`", "kind": "quickfix", "edit": edit("file:///w/a.rs") },
        ]);

        let offered = offered_from(&result);

        assert_eq!(offered.len(), 1);
        assert_eq!(offered[0].title, "Import `HashMap`");
        assert_eq!(offered[0].edit.changes.len(), 1);
    }

    /// The server's order is its ranking of what is wanted here, and it is not re-sorted.
    #[test]
    fn the_order_the_server_offered_them_in_is_kept() {
        let result = json!([
            { "title": "first", "edit": edit("file:///w/a.rs") },
            { "title": "second", "edit": edit("file:///w/b.rs") },
            { "title": "third", "edit": edit("file:///w/c.rs") },
        ]);

        let titles: Vec<String> =
            offered_from(&result).into_iter().map(|offered| offered.title).collect();

        assert_eq!(titles, ["first", "second", "third"]);
    }

    /// A `Command` carries no edit and would need `workspace/executeCommand`, which this
    /// client does not offer. A row that refuses when pressed is worse than no row.
    #[test]
    fn an_action_this_client_cannot_perform_is_not_offered() {
        let result = json!([
            { "title": "Run test", "command": "rust-analyzer.runSingle" },
            { "title": "Needs resolving", "kind": "refactor", "data": { "id": 7 } },
            { "title": "Import `HashMap`", "edit": edit("file:///w/a.rs") },
        ]);

        let titles: Vec<String> =
            offered_from(&result).into_iter().map(|offered| offered.title).collect();

        assert_eq!(titles, ["Import `HashMap`"], "only the one that says how");
    }

    /// The server explaining why an action cannot be taken here is the server saying no.
    #[test]
    fn a_disabled_action_is_not_offered() {
        let result = json!([{
            "title": "Extract into function",
            "edit": edit("file:///w/a.rs"),
            "disabled": { "reason": "Selection is not a valid expression" },
        }]);

        assert!(offered_from(&result).is_empty());
    }

    /// An action whose edit names something we cannot open is dropped whole rather than
    /// applied in part, the same as a rename that names one.
    #[test]
    fn an_action_naming_something_that_is_not_a_file_is_dropped() {
        let result = json!([
            { "title": "Somewhere else", "edit": edit("untitled:scratch") },
            { "title": "Import `HashMap`", "edit": edit("file:///w/a.rs") },
        ]);

        let titles: Vec<String> =
            offered_from(&result).into_iter().map(|offered| offered.title).collect();

        assert_eq!(titles, ["Import `HashMap`"]);
    }

    /// A server answering `null` looked and found nothing, which is not an error.
    #[test]
    fn nothing_offered_is_not_a_failure() {
        assert!(offered_from(&Value::Null).is_empty());
        assert!(offered_from(&json!([])).is_empty());
    }

    #[test]
    fn a_row_says_what_the_action_is() {
        let choice = Choice { batch: 3, index: 1, title: "Import `HashMap`".into() };

        assert_eq!(choice.filter_text(), "Import `HashMap`");
    }
}
