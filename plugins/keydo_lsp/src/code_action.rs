//! Code actions: what a server can do to the code where the cursor is.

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
use keydo_core::context::ExecutionContext;
use keydo_core::event::KeydoEvent;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::PluginResult;
use keydo_core::plugin::deps::anyhow;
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
use keydo_picker::PickerRow;
use keydo_picker::PickerWidget;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;

use crate::LspPlugin;
use crate::apply::Origin;
use crate::apply::ResolvedEdit;
use crate::servers::RequestFailed;
use crate::servers::status::ServerKey;
use crate::ui::picker;
use crate::wire::capabilities::Feature;
use crate::wire::workspace::WorkspaceEdit;

/// A server that does not resolve answers `codeAction/resolve` with this.
pub(crate) const METHOD_NOT_FOUND: i64 = -32601;

/// A server answered a code action request.
pub(crate) struct CodeActionsResolved;

impl KeydoEvent for CodeActionsResolved {
    type Payload = ResolvedCodeActions;
}

pub(crate) struct ResolvedCodeActions {
    pub window_id: WindowId,
    /// Which server offered these; only that one can resolve them.
    pub attached: ServerKey,
    pub origin: Origin,
    pub offered: Vec<Offered>,
}

/// A server filled in the action that was chosen.
pub(crate) struct CodeActionResolved;

impl KeydoEvent for CodeActionResolved {
    type Payload = Resolution;
}

/// What a resolved action turned out to be, with who to ask to run the command half and the
/// buffer it was asked about.
pub(crate) struct Resolution {
    pub attached: ServerKey,
    pub origin: Origin,
    pub edit: Option<WorkspaceEdit>,
    pub command: Option<Value>,
}

/// One thing a server offered to do.
#[derive(Debug, Clone)]
pub(crate) struct Offered {
    pub title: String,
    /// Absent when the server is waiting to be asked.
    pub edit: Option<WorkspaceEdit>,
    /// A command to run afterwards, or instead.
    pub command: Option<Value>,
    /// The action exactly as the server sent it.
    pub raw: Value,
}

/// What a resolved action turned out to be: an edit, a command, or both.
pub(crate) fn resolved(result: &Value) -> (Option<WorkspaceEdit>, Option<Value>) {
    let edit = result
        .get("edit")
        .and_then(|edit| WorkspaceEdit::from_wire(edit).ok())
        .filter(|edit| !edit.is_empty());
    let command = result.get("command").filter(|command| command.is_object()).cloned();
    (edit, command)
}

/// A row in the picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Choice {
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

/// Every action the server offered.
pub(crate) fn offered_from(result: &Value) -> Vec<Offered> {
    let Some(items) = result.as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let wire = WireAction::deserialize(item).ok()?;
            // A bare `Command`: the item is the thing to run, and there is nothing else to it.
            if wire.command.as_ref().is_some_and(Value::is_string) {
                return Some(Offered {
                    title: wire.title,
                    edit: None,
                    command: Some(item.clone()),
                    raw: item.clone(),
                });
            }
            if wire.command.is_some() && wire.edit.is_none() && wire.data.is_none() {
                return None;
            }
            if wire.disabled.is_some() {
                return None;
            }
            // An edit naming something we cannot open takes its action with it.
            let edit = match wire.edit {
                Some(edit) => Some(WorkspaceEdit::from_wire(&edit).ok().filter(|e| !e.is_empty())?),
                None => None,
            };
            Some(Offered { title: wire.title, edit, command: wire.command, raw: item.clone() })
        })
        .collect()
}

/// The name and arguments to send, out of a `Command`.
pub(crate) fn command_of(command: &Value) -> Option<(String, Vec<Value>)> {
    let name = command.get("command")?.as_str()?.to_string();
    let arguments = command.get("arguments").and_then(Value::as_array).cloned().unwrap_or_default();
    Some((name, arguments))
}

#[derive(Deserialize)]
struct WireAction {
    title: String,
    /// Absent until resolved, on every server that defers.
    #[serde(default)]
    edit: Option<Value>,
    /// A string on a `Command`, an object on a `CodeAction` that also runs one.
    #[serde(default)]
    command: Option<Value>,
    /// Handed back to recognise this action; its presence means there is something to resolve.
    #[serde(default)]
    data: Option<Value>,
    /// Present when the server is saying this one cannot be applied here.
    #[serde(default)]
    disabled: Option<Value>,
}

pub(crate) type CodeActionsWidget = PickerWidget<NucleoMatcher<Choice>, Choice>;

pub(crate) struct CodeActionsMode;

register_mode! {
    CodeActionsMode {
        const ID: &'static str = "keydo_lsp.code_actions";
        const TITLE: &'static str = "Code Actions";
        const DESCRIPTION: &'static str = "Pick something for the server to do here.";
        type Widget = CodeActionsWidget;
    }
}

/// Builds the picker and mounts it as this window's main focus.
pub(crate) fn mount(ctx: &mut dyn ExecutionContext, batch: u64, titles: Vec<String>) {
    let choices: Vec<Choice> = titles
        .into_iter()
        .enumerate()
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
    for choice in choices {
        injector.push(choice);
    }

    picker::focus::<CodeActionsMode, _, _>(ctx, widget, "code actions");
}

/// Asks the plugin to perform the selected action.
fn apply_selected(
    picker: &mut CodeActionsWidget,
    widget_id: WidgetId,
    _payload: &(),
    ctx: &mut dyn ExecutionContext,
) -> WidgetActionResult<CodeActionsWidget> {
    let Some(origin) = ctx.current_window().map(|window| window.origin().window_id) else {
        return Ok(WidgetActionOutcome::Done);
    };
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
    if let Some(mut window) = ctx.current_window() {
        window.remove_widget(widget_id);
    }
    Ok(WidgetActionOutcome::Done)
}

// ── Actions ─────────────────────────────────────────────────────────────────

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

pub(crate) struct OpenCodeActions;

impl KeydoAction for OpenCodeActions {
    const ID: &'static str = "keydo_lsp.open_code_actions";
    const TITLE: &'static str = "Open Code Actions";
    const DESCRIPTION: &'static str = "Open the code actions picker in a floating client.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ParsedActionParams<picker::BatchArgs>;
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(OpenCodeActions, crate::LspPlugin::open_code_actions);

pub(crate) struct ShowCodeActions;

impl KeydoAction for ShowCodeActions {
    const ID: &'static str = "keydo_lsp.show_code_actions";
    const TITLE: &'static str = "Show Code Actions";
    const DESCRIPTION: &'static str = "Mount the code actions picker in the current window.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ParsedActionParams<picker::BatchArgs>;
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(ShowCodeActions, crate::LspPlugin::show_code_actions);

#[derive(Debug, Clone, clap::Parser, Serialize, Deserialize)]
pub(crate) struct ChoiceArgs {
    pub batch: u64,
    pub index: usize,
}

pub(crate) struct ApplyCodeAction;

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
    picker::spawn_float(ctx, format!("{} {batch}", ShowCodeActions::ID))
}

pub(crate) struct ApplyCodeActionSelection;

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

pub(crate) struct NextCodeAction;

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

pub(crate) struct PrevCodeAction;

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

pub(crate) struct CancelCodeActions;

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

/// A code action answer waiting for someone to choose from it.
pub(crate) struct ParkedActions {
    /// The server that offered these; only it can resolve them.
    pub attached: ServerKey,
    pub origin: Origin,
    pub offered: Vec<Offered>,
}

impl LspPlugin {
    /// Asks every attached server what it can do to the code the selection covers.
    pub(crate) fn code_actions(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let Some(window_id) = ctx.window_id() else { return Ok(PluginActionOutcome::Done) };
        let Some(buffer_id) = ctx.current_window().and_then(|window| window.active_buffer_id())
        else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(at) = self.selected(window_id, buffer_id, ctx) else {
            return Ok(PluginActionOutcome::Done);
        };
        let Some(buffer_arc) = ctx.buffers().get(buffer_id) else {
            return Ok(PluginActionOutcome::Done);
        };
        let origin = Origin { buffer_id, epoch: buffer_arc.read().history.mutation_epoch() };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            return Ok(PluginActionOutcome::Done);
        };
        let uri = tracked.uri.clone();
        let path = tracked.path.clone();
        // A quickfix is a fix *for* a diagnostic: without them the server offers no fixes.
        let params = json!({
            "textDocument": { "uri": uri },
            "range": at.range,
            "context": { "diagnostics": self.diagnostics.over(&path, at.range) },
        });
        let dispatch = ctx.dispatch().clone();
        self.ask(
            ctx,
            buffer_id,
            Feature::CodeAction,
            "textDocument/codeAction",
            params,
            |attached| {
                let dispatch = dispatch.clone();
                let offered_by = attached.clone();
                Box::new(move |result| {
                    let offered = offered_from(&result);
                    if offered.is_empty() {
                        dispatch.dispatch_event::<UserNotification>(Notification::error(
                            "No code actions here",
                        ));
                    } else {
                        dispatch.dispatch_event::<CodeActionsResolved>(ResolvedCodeActions {
                            window_id,
                            attached: offered_by,
                            origin,
                            offered,
                        });
                    }
                })
            },
        )
    }

    /// Parks the offers and asks the window that wanted them to open the picker.
    pub(crate) fn on_code_actions_resolved(
        &mut self,
        resolved: &ResolvedCodeActions,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        let batch = self.code_actions.park(ParkedActions {
            attached: resolved.attached.clone(),
            origin: resolved.origin,
            offered: resolved.offered.clone(),
        });
        let request =
            ActionRequest::typed_plugin::<OpenCodeActions, _>(picker::BatchArgs { batch })?;
        if let Some(invocation) = request.resolve(ctx.action_registry())? {
            ctx.dispatch().dispatch_action_to(resolved.window_id, invocation);
        }
        Ok(())
    }

    /// Launches the floating client that will hold the picker.
    pub(crate) fn open_code_actions(
        &mut self,
        payload: &ParsedActionParams<picker::BatchArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        spawn_float(ctx, payload.params.batch)
    }

    /// Mounts the picker, in the floating client.
    pub(crate) fn show_code_actions(
        &mut self,
        payload: &ParsedActionParams<picker::BatchArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let Some(parked) = self.code_actions.peek(payload.params.batch) else {
            return Ok(PluginActionOutcome::Done);
        };
        let titles = parked.offered.iter().map(|offered| offered.title.clone()).collect();
        mount(ctx, payload.params.batch, titles);
        Ok(PluginActionOutcome::Done)
    }

    /// Performs the action the picker settled on.
    pub(crate) fn apply_code_action(
        &mut self,
        payload: &ParsedActionParams<ChoiceArgs>,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let Some(mut parked) = self.code_actions.claim(payload.params.batch) else {
            return Ok(PluginActionOutcome::Done);
        };
        if payload.params.index >= parked.offered.len() {
            return Ok(PluginActionOutcome::Done);
        }
        let chosen = parked.offered.swap_remove(payload.params.index);
        tracing::info!("applying code action: {}", chosen.title);
        // The list was asked for without its edits, so this one is resolved on demand. A bare
        // command has nothing to resolve: it already says everything it is.
        if chosen.edit.is_none() && chosen.command.is_none() {
            let resolves = self
                .capabilities
                .get(&parked.attached)
                .is_some_and(|caps| caps.code_action_resolve);
            if !resolves {
                return Err(anyhow::anyhow!("{} cannot be applied here", chosen.title));
            }
            return self.resolve_code_action(&parked.attached, parked.origin, chosen, ctx);
        }
        self.perform(&parked.attached, parked.origin, chosen.edit, chosen.command, ctx)?;
        Ok(PluginActionOutcome::Done)
    }

    /// Does what a resolved action turned out to be.
    pub(crate) fn on_code_action_resolved(
        &mut self,
        resolution: &Resolution,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        self.perform(
            &resolution.attached,
            resolution.origin,
            resolution.edit.clone(),
            resolution.command.clone(),
            ctx,
        )
    }

    /// Does what an action turned out to be: the edit, then the command.
    fn perform(
        &mut self,
        attached: &ServerKey,
        origin: Origin,
        edit: Option<WorkspaceEdit>,
        command: Option<Value>,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        let edited = edit.is_some();
        if let Some(edit) = edit {
            self.apply_workspace_edit(&ResolvedEdit { edit, origin: Some(origin) }, ctx)?;
        }
        let Some(command) = command else { return Ok(()) };
        let Some((name, arguments)) = command_of(&command) else { return Ok(()) };
        let known =
            self.capabilities.get(attached).is_some_and(|caps| caps.commands.contains(&name));
        if !self.offers(attached, Feature::ExecuteCommand) || !known {
            // The edit was the action; the command was a flourish on top of it.
            if edited {
                tracing::debug!(server = %attached.name, "skipping the command {name}");
                return Ok(());
            }
            return Err(anyhow::anyhow!("{} does not offer the command {name}", attached.name));
        }
        tracing::info!(server = %attached.name, "running command {name}");
        let dispatch = ctx.dispatch().clone();
        let server_name = attached.name.clone();
        let id = self.servers.next_request_id();
        self.servers.request(
            attached,
            id,
            "workspace/executeCommand",
            json!({ "command": name, "arguments": arguments }),
            Box::new(move |answer| match answer {
                Ok(_) | Err(RequestFailed::Cancelled) => {}
                Err(failure) => Self::report_failure(&dispatch, &server_name, &failure),
            }),
        );
        Ok(())
    }

    /// Asks the server to fill in the edit for the chosen action, and applies it.
    pub(crate) fn resolve_code_action(
        &mut self,
        attached: &ServerKey,
        origin: Origin,
        chosen: Offered,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let dispatch = ctx.dispatch().clone();
        let title = chosen.title.clone();
        let server_name = attached.name.clone();
        let id = self.servers.next_request_id();
        let asked = attached.clone();
        self.servers.request(
            attached,
            id,
            "codeAction/resolve",
            chosen.raw,
            Box::new(move |answer| match answer {
                Ok(result) => match resolved(&result) {
                    // Resolved to nothing at all. Said out loud: a key was pressed.
                    (None, None) => {
                        dispatch.dispatch_event::<UserNotification>(Notification::error(format!(
                            "{title} cannot be applied here"
                        )));
                    }
                    (edit, command) => {
                        dispatch.dispatch_event::<CodeActionResolved>(Resolution {
                            attached: asked.clone(),
                            origin,
                            edit,
                            command,
                        });
                    }
                },
                Err(RequestFailed::Cancelled) => {}
                Err(RequestFailed::Server { code: METHOD_NOT_FOUND, .. }) => {
                    dispatch.dispatch_event::<UserNotification>(Notification::error(format!(
                        "{title} cannot be applied here"
                    )));
                }
                Err(failure) => Self::report_failure(&dispatch, &server_name, &failure),
            }),
        );
        Ok(PluginActionOutcome::Done)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn wire_edit(uri: &str) -> Value {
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
    fn an_action_that_came_with_its_edit_keeps_it() {
        let result = json!([
            { "title": "Import `HashMap`", "kind": "quickfix", "edit": wire_edit("file:///w/a.rs") },
        ]);

        let offered = offered_from(&result);

        assert_eq!(offered.len(), 1);
        assert_eq!(offered[0].title, "Import `HashMap`");
        assert_eq!(offered[0].edit.as_ref().expect("an edit").changes.len(), 1);
    }

    #[test]
    fn an_action_waiting_to_be_resolved_is_offered_anyway() {
        let result = json!([{
            "title": "Import `HashMap`",
            "kind": "quickfix",
            "data": { "id": "auto_import:QuickFix:0", "version": 3 },
        }]);

        let offered = offered_from(&result);

        assert_eq!(offered.len(), 1);
        assert!(offered[0].edit.is_none(), "nothing to apply yet");
    }

    #[test]
    fn resolving_hands_the_action_back_exactly_as_it_arrived() {
        let action = json!({
            "title": "Import `HashMap`",
            "kind": "quickfix",
            "data": { "id": "auto_import:QuickFix:0", "codeActionParams": { "nested": true } },
        });

        let offered = offered_from(&json!([action.clone()]));

        assert_eq!(offered[0].raw, action);
    }

    #[test]
    fn a_resolved_action_gives_up_its_edit() {
        let answer = json!({ "title": "Import `HashMap`", "edit": wire_edit("file:///w/a.rs") });

        let (edit, command) = resolved(&answer);

        assert_eq!(edit.expect("an edit").changes.len(), 1);
        assert!(command.is_none());
    }

    /// Resolved to a command rather than an edit; its effect comes back as a request.
    #[test]
    fn a_resolved_action_can_be_a_command_instead() {
        let answer = json!({
            "title": "Run test",
            "command": { "title": "Run", "command": "stub.run", "arguments": [1, "two"] },
        });

        let (edit, command) = resolved(&answer);

        assert!(edit.is_none());
        let (name, arguments) = command_of(&command.expect("a command")).expect("readable");
        assert_eq!(name, "stub.run");
        assert_eq!(arguments, vec![json!(1), json!("two")]);
    }

    /// Both halves: the edit is applied and then the command runs, which is the spec's order
    /// and the one that works when the command acts on what the edit wrote.
    #[test]
    fn a_resolved_action_can_be_an_edit_and_a_command() {
        let answer = json!({
            "title": "Both",
            "edit": wire_edit("file:///w/a.rs"),
            "command": { "command": "stub.after" },
        });

        let (edit, command) = resolved(&answer);

        assert!(edit.is_some());
        assert!(command.is_some());
    }

    #[test]
    fn a_command_without_arguments_still_runs() {
        let (name, arguments) = command_of(&json!({ "command": "stub.go" })).expect("readable");

        assert_eq!(name, "stub.go");
        assert!(arguments.is_empty());
    }

    #[test]
    fn the_order_the_server_offered_them_in_is_kept() {
        let result = json!([
            { "title": "first", "edit": wire_edit("file:///w/a.rs") },
            { "title": "second", "edit": wire_edit("file:///w/b.rs") },
            { "title": "third", "edit": wire_edit("file:///w/c.rs") },
        ]);

        let titles: Vec<String> =
            offered_from(&result).into_iter().map(|offered| offered.title).collect();

        assert_eq!(titles, ["first", "second", "third"]);
    }

    #[test]
    fn a_bare_command_and_an_action_carrying_one_are_both_offered() {
        let result = json!([
            { "title": "Run test", "command": "stub.runSingle", "arguments": [7] },
            {
                "title": "Import `HashMap`",
                "edit": wire_edit("file:///w/a.rs"),
                "command": { "title": "hints", "command": "stub.triggerParameterHints" },
            },
        ]);

        let offered = offered_from(&result);

        assert_eq!(offered.len(), 2);
        assert!(offered[0].edit.is_none(), "a bare command has no edit of its own");
        let (name, arguments) =
            command_of(offered[0].command.as_ref().expect("a command")).expect("readable");
        assert_eq!((name.as_str(), arguments.len()), ("stub.runSingle", 1));
        assert!(offered[1].edit.is_some(), "and the action keeps its edit");
        assert!(offered[1].command.is_some(), "and the command it also runs");
    }

    #[test]
    fn an_action_with_a_command_and_something_to_resolve_is_still_offered() {
        let result = json!([{
            "title": "Extract into function",
            "command": { "command": "rust-analyzer.rename" },
            "data": { "id": "extract_function:0" },
        }]);

        assert_eq!(offered_from(&result).len(), 1);
    }

    #[test]
    fn a_disabled_action_is_not_offered() {
        let result = json!([{
            "title": "Extract into function",
            "edit": wire_edit("file:///w/a.rs"),
            "disabled": { "reason": "Selection is not a valid expression" },
        }]);

        assert!(offered_from(&result).is_empty());
    }

    #[test]
    fn an_action_naming_something_that_is_not_a_file_is_dropped() {
        let result = json!([
            { "title": "Somewhere else", "edit": wire_edit("untitled:scratch") },
            { "title": "Import `HashMap`", "edit": wire_edit("file:///w/a.rs") },
        ]);

        let titles: Vec<String> =
            offered_from(&result).into_iter().map(|offered| offered.title).collect();

        assert_eq!(titles, ["Import `HashMap`"]);
    }

    #[test]
    fn nothing_offered_is_not_a_failure() {
        assert!(offered_from(&Value::Null).is_empty());
        assert!(offered_from(&json!([])).is_empty());
    }
}
