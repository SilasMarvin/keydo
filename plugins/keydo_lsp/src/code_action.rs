//! Code actions: what a server can do to the code where the cursor is.

use std::any::Any;
use std::cmp::Reverse;
use std::collections::HashMap;

use gen_lsp_types::CodeAction;
use gen_lsp_types::CodeActionContext;
use gen_lsp_types::CodeActionKind;
use gen_lsp_types::CodeActionParams;
use gen_lsp_types::CodeActionRequest;
use gen_lsp_types::CodeActionResolveRequest;
use gen_lsp_types::CodeActionResponse;
use gen_lsp_types::Command;
use gen_lsp_types::ExecuteCommandParams;
use gen_lsp_types::ExecuteCommandRequest;
use gen_lsp_types::PartialResultParams;
use gen_lsp_types::WorkDoneProgressParams;
use keydo_core::action::ActionRequest;
use keydo_core::action::KeydoAction;
use keydo_core::action::ParsedActionParams;
use keydo_core::action::PluginActionOutcome;
use keydo_core::action::PluginActionResult;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetActionResult;
use keydo_core::action::WidgetTarget;
use keydo_core::buffer::BufferId;
use keydo_core::buffer::events::BufferEdit;
use keydo_core::context::ExecutionContext;
use keydo_core::dispatch::DispatchBus;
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

use crate::Gathered;
use crate::LspPlugin;
use crate::apply::Origin;
use crate::apply::ResolvedEdit;
use crate::servers::RequestFailed;
use crate::servers::status::ServerKey;
use crate::ui::picker;
use crate::wire::capabilities::Feature;
use crate::wire::capabilities::FeatureRequest;
use crate::wire::decode;
use crate::wire::workspace::WorkspaceEdit;

/// A server that does not resolve answers `codeAction/resolve` with this.
pub(crate) const METHOD_NOT_FOUND: i64 = -32601;

/// Every server asked has answered a code action request.
pub(crate) struct CodeActionsResolved;

impl KeydoEvent for CodeActionsResolved {
    type Payload = ResolvedCodeActions;
}

pub(crate) struct ResolvedCodeActions {
    pub window_id: WindowId,
    pub origin: Origin,
    pub gathered: Gathered<Vec<Offered>>,
}

/// A server filled in the action that was chosen.
pub(crate) struct CodeActionResolved;

impl KeydoEvent for CodeActionResolved {
    type Payload = Resolution;
}

/// What a resolved action turned out to be, with who to ask to run the command half and the
/// buffer it was asked about.
pub(crate) struct Resolution {
    pub server: ServerKey,
    pub origin: Origin,
    pub edit: Option<WorkspaceEdit>,
    pub command: Option<Command>,
}

/// One thing a server offered to do.
#[derive(Debug, Clone)]
pub(crate) struct Offered {
    /// The server that offered it; only that one can resolve it or run its command.
    pub server: ServerKey,
    pub title: String,
    /// Absent when the server is waiting to be asked.
    pub edit: Option<WorkspaceEdit>,
    /// A command to run afterwards, or instead.
    pub command: Option<Command>,
    /// The action as the server sent it, handed back to `codeAction/resolve` to fill in; only
    /// one carrying `data` can be.
    pub resolve: Option<CodeAction>,
    /// Where it sorts among every server's offers, higher first.
    pub priority: Priority,
}

/// What a resolved action asks for, with `offered` standing in for a command the answer left
/// out; `Err` says why it cannot be done.
pub(crate) fn resolution_of(
    result: Value,
    offered: Option<&Command>,
) -> Result<(Option<WorkspaceEdit>, Option<Command>), String> {
    let (resolved, edit) = without_edit(result);
    let resolved: CodeAction =
        decode::read(resolved).ok_or("it came back as something keydo could not read")?;
    let edit = match edit {
        Some(edit) => WorkspaceEdit::from_wire(edit)
            .map_err(|unusable| format!("its edit cannot be read: {unusable}"))?,
        None => WorkspaceEdit::default(),
    };
    let edit = Some(edit).filter(|edit| !edit.is_empty());
    let command = resolved.command.or_else(|| offered.cloned());
    if edit.is_none() && command.is_none() {
        return Err("the server gave it nothing to do".into());
    }
    Ok((edit, command))
}

/// `action` less its edit, and the edit, so it is read the way every workspace edit is.
fn without_edit(mut action: Value) -> (Value, Option<Value>) {
    let edit = action.as_object_mut().and_then(|fields| fields.remove("edit"));
    (action, edit.filter(|edit| !edit.is_null()))
}

/// A row in the picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Choice {
    batch: u64,
    index: usize,
    title: String,
    /// Who offered it, when more than one server did.
    server: Option<String>,
}

impl PickerItem for Choice {
    fn filter_text(&self) -> String {
        self.title.clone()
    }

    fn render_row(&self) -> PickerRow {
        let row = PickerRow::new().cell(self.title.clone());
        match &self.server {
            Some(server) => row.cell(server.clone()),
            None => row,
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The picker's rows for `offered`, naming each one's server when more than one offered any.
pub(crate) fn choices(batch: u64, offered: &[Offered]) -> Vec<Choice> {
    let first = offered.first().map(|offer| &offer.server);
    let several = offered.iter().any(|offer| Some(&offer.server) != first);
    offered
        .iter()
        .enumerate()
        .map(|(index, offer)| Choice {
            batch,
            index,
            title: offer.title.clone(),
            server: several.then(|| offer.server.name.clone()),
        })
        .collect()
}

/// Every action `server` offered.
pub(crate) fn offered_from(server: &ServerKey, result: Value) -> Vec<Offered> {
    let Value::Array(items) = result else {
        return Vec::new();
    };
    items.into_iter().filter_map(|item| offer_of(server, item)).collect()
}

fn offer_of(server: &ServerKey, item: Value) -> Option<Offered> {
    let (item, edit) = without_edit(item);
    let action = match decode::item(item)? {
        // A bare `Command`: the item is the thing to run, and there is nothing else to it.
        CodeActionResponse::Command(command) => {
            return Some(Offered {
                server: server.clone(),
                title: command.title.clone(),
                edit: None,
                command: Some(command),
                resolve: None,
                // No kind to sort by: level with an action that gave none, as in Helix.
                priority: Priority::default(),
            });
        }
        CodeActionResponse::CodeAction(action) => action,
    };
    if action.disabled.is_some() {
        return None;
    }
    // An edit naming something we cannot open takes its action with it.
    let edit = match edit {
        Some(edit) => Some(WorkspaceEdit::from_wire(edit).ok().filter(|e| !e.is_empty())?),
        None => None,
    };
    Some(Offered {
        server: server.clone(),
        title: action.title.clone(),
        edit,
        command: action.command.clone(),
        priority: priority(&action),
        resolve: action.data.is_some().then_some(action),
    })
}

/// Where an action sorts, compared field by field; higher sorts first.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Priority {
    /// Quickfixes, then refactors by kind, then other refactors and source actions alike.
    category: u8,
    fixes_a_diagnostic: bool,
    preferred: bool,
}

fn priority(action: &CodeAction) -> Priority {
    let mut kind = action.kind.as_ref().map_or("", CodeActionKind::as_str).split('.');
    let category = match (kind.next(), kind.next()) {
        (Some("quickfix"), _) => 7,
        (Some("refactor"), Some("extract")) => 6,
        (Some("refactor"), Some("inline")) => 5,
        (Some("refactor"), Some("rewrite")) => 4,
        (Some("refactor"), Some("move")) => 3,
        (Some("refactor"), Some("surround")) => 2,
        (Some("refactor" | "source"), _) => 1,
        _ => 0,
    };
    Priority {
        category,
        fixes_a_diagnostic: action.diagnostics.as_ref().is_some_and(|fixed| !fixed.is_empty()),
        preferred: action.is_preferred == Some(true),
    }
}

/// Tells the user an action could not be carried out: a key was pressed, so silence is wrong.
fn refuse(dispatch: &DispatchBus, reason: String) {
    dispatch.dispatch_event::<UserNotification>(Notification::error(reason));
}

/// What to do with a chosen action.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Ask the server to fill it in; the answer may carry an edit, a command or both.
    Resolve,
    /// Apply its edit and run its command, whichever it has.
    Perform,
    /// Nothing here can carry it out.
    Refuse,
}

/// The step `chosen` needs, given whether its server resolves actions.
pub(crate) fn next_step(chosen: &Offered, resolves: bool) -> Step {
    match (&chosen.edit, &chosen.command) {
        (None, _) if chosen.resolve.is_some() && resolves => Step::Resolve,
        (None, None) => Step::Refuse,
        _ => Step::Perform,
    }
}

/// A command waiting for the edit it follows to reach the server first.
pub(crate) struct PendingCommand {
    pub server: ServerKey,
    pub command: Command,
    /// The version the edit produced in each open buffer, until the server is told of it.
    pub awaiting: HashMap<BufferId, u64>,
}

/// Where a [`PendingCommand`] stands.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Heard {
    Waiting,
    /// Every edit it follows has been sent to the server.
    Ready,
}

impl PendingCommand {
    /// Notes an edit the server has been told of; only the one the action's edit produced counts.
    pub(crate) fn heard(&mut self, buffer_id: BufferId, version: u64) -> Heard {
        if self.awaiting.get(&buffer_id) == Some(&version) {
            self.awaiting.remove(&buffer_id);
        }
        if self.awaiting.is_empty() { Heard::Ready } else { Heard::Waiting }
    }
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
pub(crate) fn mount(ctx: &mut dyn ExecutionContext, choices: Vec<Choice>) {
    let mut columns = vec![ColumnSpec::new("Action", Constraint::Fill(1))];
    let longest = choices
        .iter()
        .filter_map(|choice| choice.server.as_deref())
        .map(|name| name.chars().count())
        .max();
    if let Some(longest) = longest {
        // Wide enough for its heading too.
        let width = longest.max("Server".len());
        columns.push(ColumnSpec::new("Server", Constraint::Length(width as u16)));
    }

    let config = PickerConfig {
        title: format!("Code Actions ({})", choices.len()),
        placeholder: "Filter actions…".into(),
        columns,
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

/// Every server's code actions, waiting for someone to choose from them.
pub(crate) struct ParkedActions {
    pub origin: Origin,
    pub offered: Vec<Offered>,
}

impl LspPlugin {
    /// Asks every attached server that offers them what it can do to the code the selection
    /// covers.
    pub(crate) fn code_actions(
        &mut self,
        _payload: &(),
        ctx: &mut dyn ExecutionContext,
    ) -> PluginActionResult {
        let Some(window_id) = ctx.current_window_id() else { return Ok(PluginActionOutcome::Done) };
        // Even when there turns out to be nothing to ask, the last question's answer is not wanted.
        self.supersede(Feature::CodeAction, window_id);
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
        let params = CodeActionParams {
            text_document: tracked.document(),
            range: at.range,
            // A quickfix is a fix *for* a diagnostic: without them the server offers no fixes.
            context: CodeActionContext {
                diagnostics: self.diagnostics.over(&tracked.path, at.range),
                ..CodeActionContext::default()
            },
            work_done_progress_params: WorkDoneProgressParams::default(),
            partial_result_params: PartialResultParams::default(),
        };
        let dispatch = ctx.dispatch().clone();
        self.ask_all::<CodeActionRequest, _>(
            window_id,
            buffer_id,
            params,
            offered_from,
            move |gathered| {
                dispatch.dispatch_event::<CodeActionsResolved>(ResolvedCodeActions {
                    window_id,
                    origin,
                    gathered,
                });
            },
        )
    }

    /// Parks every server's offers and asks the window that wanted them to open the picker.
    pub(crate) fn on_code_actions_resolved(
        &mut self,
        resolved: &ResolvedCodeActions,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        let gathered = &resolved.gathered;
        if !self.take_gathered(Feature::CodeAction, resolved.window_id, gathered.id) {
            return Ok(());
        }
        gathered.log_failures();
        let offered = self.merged(&gathered.answers);
        if offered.is_empty() {
            if let Some(notification) = gathered.why_empty("No code actions here") {
                ctx.dispatch().dispatch_event::<UserNotification>(notification);
            }
            return Ok(());
        }
        let batch = self.code_actions.park(ParkedActions { origin: resolved.origin, offered });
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
        mount(ctx, choices(payload.params.batch, &parked.offered));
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
        tracing::info!(server = %chosen.server.name, "applying code action: {}", chosen.title);
        match next_step(&chosen, self.resolves(&chosen.server)) {
            Step::Resolve => self.resolve_code_action(parked.origin, chosen, ctx.dispatch()),
            Step::Refuse => {
                refuse(ctx.dispatch(), format!("{} cannot be applied here", chosen.title));
                Ok(PluginActionOutcome::Done)
            }
            Step::Perform => {
                let Offered { server, edit, command, .. } = chosen;
                if let Err(err) = self.perform(&server, parked.origin, edit, command, ctx) {
                    refuse(ctx.dispatch(), err.to_string());
                }
                Ok(PluginActionOutcome::Done)
            }
        }
    }

    /// Does what a resolved action turned out to be.
    pub(crate) fn on_code_action_resolved(
        &mut self,
        resolution: &Resolution,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        let (edit, command) = (resolution.edit.clone(), resolution.command.clone());
        if let Err(err) = self.perform(&resolution.server, resolution.origin, edit, command, ctx) {
            refuse(ctx.dispatch(), err.to_string());
        }
        Ok(())
    }

    /// Does what an action turned out to be: the edit, then the command.
    fn perform(
        &mut self,
        attached: &ServerKey,
        origin: Origin,
        edit: Option<WorkspaceEdit>,
        command: Option<Command>,
        ctx: &mut dyn ExecutionContext,
    ) -> PluginResult {
        let runs = self.runs(attached, edit.is_some(), command.as_ref())?;
        let to_run = command.filter(|_| runs);
        let awaiting = match edit {
            // A command follows an edit that was made. Why the edit failed has been reported;
            // that the command was skipped because of it has not.
            Some(edit) => {
                let resolved = ResolvedEdit { edit, origin: Some(origin), reply: None };
                let loader = ctx.runtime().syntax_loader();
                match self.put_edit(&resolved, ctx.buffers(), ctx.dispatch(), loader) {
                    Ok(awaiting) => awaiting,
                    Err(_) => {
                        if let Some(command) = &to_run {
                            let name = &command.command;
                            refuse(ctx.dispatch(), format!("{name} was not run: its edit failed"));
                        }
                        return Ok(());
                    }
                }
            }
            None => HashMap::new(),
        };
        let Some(command) = to_run else { return Ok(()) };
        let pending = PendingCommand { server: attached.clone(), command, awaiting };
        if pending.awaiting.is_empty() {
            self.send_command(pending, ctx.dispatch());
        } else if let Some(replaced) = self.pending_command.replace(pending) {
            let name = &replaced.command.command;
            tracing::warn!(command = %name, "dropped: another action was chosen first");
        }
        Ok(())
    }

    /// Sends the waiting command once the edit it follows has reached the server.
    pub(crate) fn hear_edit_for_command(&mut self, edit: &BufferEdit, dispatch: &DispatchBus) {
        let Some(pending) = &mut self.pending_command else { return };
        if pending.heard(edit.buffer_id, edit.version) == Heard::Ready
            && let Some(pending) = self.pending_command.take()
        {
            self.send_command(pending, dispatch);
        }
    }

    fn send_command(&mut self, pending: PendingCommand, dispatch: &DispatchBus) {
        let PendingCommand { server, command, .. } = pending;
        tracing::info!(server = %server.name, "running command {}", command.command);
        let dispatch = dispatch.clone();
        let server_name = server.name.clone();
        let id = self.servers.next_request_id();
        let params = ExecuteCommandParams {
            command: command.command,
            arguments: command.arguments,
            ..ExecuteCommandParams::default()
        };
        self.servers.request::<ExecuteCommandRequest>(
            &server,
            id,
            &params,
            Box::new(move |answer| match answer {
                Ok(_) => {}
                Err(failure) => Self::report_failure(&dispatch, &server_name, &failure),
            }),
        );
    }

    /// Every server's offers that could do anything, in the order the picker shows them.
    pub(crate) fn merged(&self, answers: &[(ServerKey, Vec<Offered>)]) -> Vec<Offered> {
        let mut offered: Vec<Offered> = answers
            .iter()
            .flat_map(|(_, offered)| offered)
            .filter(|offer| self.can_do(offer))
            .cloned()
            .collect();
        // Stable, so ties keep the configured server order.
        offered.sort_by_key(|offer| Reverse(offer.priority));
        offered
    }

    fn resolves(&self, server: &ServerKey) -> bool {
        self.capabilities.get(server).is_some_and(|caps| caps.code_action_resolve)
    }

    /// Whether choosing `chosen` could do anything, so an action that could not is not offered.
    pub(crate) fn can_do(&self, chosen: &Offered) -> bool {
        let server = &chosen.server;
        match next_step(chosen, self.resolves(server)) {
            Step::Resolve => true,
            Step::Refuse => false,
            Step::Perform => {
                self.runs(server, chosen.edit.is_some(), chosen.command.as_ref()).is_ok()
            }
        }
    }

    /// Whether to send `attached` an action's command after its edit, or why the action cannot
    /// be done.
    ///
    /// A command the server cannot run fails the action only when there is no edit: with one,
    /// the edit was the action and the command a flourish on top of it.
    pub(crate) fn runs(
        &self,
        attached: &ServerKey,
        edited: bool,
        command: Option<&Command>,
    ) -> anyhow::Result<bool> {
        let Some(command) = command else { return Ok(false) };
        let runnable = self.server_offers(attached, ExecuteCommandRequest::FEATURE)
            && self
                .capabilities
                .get(attached)
                .is_some_and(|caps| caps.commands.contains(&command.command));
        if runnable {
            return Ok(true);
        }
        if edited {
            tracing::debug!(server = %attached.name, "skipping a command it cannot run");
            return Ok(false);
        }
        Err(anyhow::anyhow!("{} cannot run this action's command", attached.name))
    }

    /// Asks the server that offered the chosen action to fill in its edit, and applies it.
    pub(crate) fn resolve_code_action(
        &mut self,
        origin: Origin,
        chosen: Offered,
        dispatch: &DispatchBus,
    ) -> PluginActionResult {
        // `next_step` resolves only an action that carries what to resolve it by.
        let Some(action) = chosen.resolve else { return Ok(PluginActionOutcome::Done) };
        let dispatch = dispatch.clone();
        let title = chosen.title.clone();
        let server_name = chosen.server.name.clone();
        let id = self.servers.next_request_id();
        let asked = chosen.server.clone();
        let offered = chosen.command.clone();
        self.servers.request::<CodeActionResolveRequest>(
            &chosen.server,
            id,
            &action,
            Box::new(move |answer| {
                let resolution = match answer {
                    Ok(result) => resolution_of(result, offered.as_ref()),
                    // A server that cannot resolve still leaves the command it offered.
                    Err(RequestFailed::Server { code: METHOD_NOT_FOUND, .. }) => offered
                        .clone()
                        .map(|command| (None, Some(command)))
                        .ok_or_else(|| "the server cannot fill it in".to_string()),
                    Err(failure) => return Self::report_failure(&dispatch, &server_name, &failure),
                };
                match resolution {
                    Ok((edit, command)) => {
                        dispatch.dispatch_event::<CodeActionResolved>(Resolution {
                            server: asked.clone(),
                            origin,
                            edit,
                            command,
                        });
                    }
                    Err(reason) => {
                        refuse(&dispatch, format!("{title} cannot be applied: {reason}"))
                    }
                }
            }),
        );
        Ok(PluginActionOutcome::Done)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::Mutex;

    use keydo_core::dispatch::DispatchMessage;
    use keydo_core::dispatch::DispatchSink;
    use serde_json::json;

    use super::*;
    use crate::servers::Outbound;
    use crate::tests::sent;
    use crate::wire::capabilities::Capabilities;

    fn server(name: &str) -> ServerKey {
        ServerKey { name: name.into(), root: "/w".into() }
    }

    fn command(name: &str) -> Command {
        Command { title: "Run".into(), command: name.into(), ..Command::default() }
    }

    /// A diagnostic an action can say it fixes.
    fn unused() -> Value {
        json!({
            "range": {
                "start": { "line": 0, "character": 0 },
                "end": { "line": 0, "character": 1 },
            },
            "message": "unused import",
        })
    }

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

        let offered = offered_from(&server("stub"), result);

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

        let offered = offered_from(&server("stub"), result);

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

        let offered = offered_from(&server("stub"), json!([action.clone()]));

        assert_eq!(json!(offered[0].resolve), action);
    }

    #[test]
    fn a_resolved_action_gives_up_its_edit() {
        let answer = json!({ "title": "Import `HashMap`", "edit": wire_edit("file:///w/a.rs") });

        let (edit, command) = resolution_of(answer, None).expect("doable");

        assert_eq!(edit.expect("an edit").changes.len(), 1);
        assert!(command.is_none());
    }

    #[test]
    fn a_resolved_action_can_be_a_command_instead() {
        let answer = json!({
            "title": "Run test",
            "command": { "title": "Run", "command": "stub.run", "arguments": [1, "two"] },
        });

        let (edit, command) = resolution_of(answer, None).expect("doable");

        assert!(edit.is_none());
        let command = command.expect("a command");
        assert_eq!(command.command, "stub.run");
        assert_eq!(command.arguments, Some(vec![json!(1), json!("two")]));
    }

    #[test]
    fn a_resolved_action_can_be_an_edit_and_a_command() {
        let answer = json!({
            "title": "Both",
            "edit": wire_edit("file:///w/a.rs"),
            "command": { "title": "Run", "command": "stub.after" },
        });

        let (edit, command) = resolution_of(answer, None).expect("doable");

        assert!(edit.is_some());
        assert!(command.is_some());
    }

    #[test]
    fn a_resolve_that_leaves_the_command_out_keeps_the_one_offered() {
        let offered = command("stub.offered");

        let (edit, command) =
            resolution_of(json!({ "title": "x" }), Some(&offered)).expect("doable");

        assert!(edit.is_none());
        assert_eq!(command, Some(offered));
    }

    #[test]
    fn a_resolve_with_nothing_to_do_or_an_unreadable_edit_says_why() {
        let nothing = resolution_of(json!({ "title": "x", "edit": {} }), None);
        let elsewhere = json!({ "documentChanges": [{ "kind": "create", "uri": "untitled:x" }] });
        let unreadable = resolution_of(json!({ "title": "x", "edit": elsewhere }), None);

        assert!(nothing.is_err(), "an edit that changes nothing is nothing to do");
        assert!(unreadable.expect_err("refused").contains("cannot be read"));
    }

    #[test]
    fn a_resolve_answer_that_is_not_a_code_action_is_refused() {
        let unreadable = resolution_of(json!({ "title": 7 }), Some(&command("stub.offered")));

        assert!(unreadable.expect_err("refused").contains("could not read"));
    }

    fn pending(produced: &[(BufferId, u64)]) -> PendingCommand {
        PendingCommand {
            server: ServerKey { name: "stub".into(), root: "/w".into() },
            command: command("stub.after"),
            awaiting: produced.iter().copied().collect(),
        }
    }

    #[test]
    fn a_command_waits_for_the_version_its_own_edit_produced() {
        let mut pending = pending(&[(1, 5), (2, 9)]);

        assert_eq!(pending.heard(2, 5), Heard::Waiting, "another buffer at the same version");
        assert_eq!(pending.heard(1, 5), Heard::Waiting, "one of two told");
        assert_eq!(pending.heard(2, 9), Heard::Ready);
    }

    #[test]
    fn another_version_of_the_same_buffer_is_not_taken_for_the_actions_edit() {
        let mut pending = pending(&[(1, 5)]);

        assert_eq!(pending.heard(1, 4), Heard::Waiting, "an edit made before the action's");
        assert_eq!(pending.heard(1, 6), Heard::Waiting, "an edit made after it");
        assert_eq!(pending.heard(1, 5), Heard::Ready);
    }

    #[test]
    fn the_order_the_server_offered_them_in_is_kept() {
        let result = json!([
            { "title": "first", "edit": wire_edit("file:///w/a.rs") },
            { "title": "second", "edit": wire_edit("file:///w/b.rs") },
            { "title": "third", "edit": wire_edit("file:///w/c.rs") },
        ]);

        let titles: Vec<String> = offered_from(&server("stub"), result)
            .into_iter()
            .map(|offered| offered.title)
            .collect();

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

        let offered = offered_from(&server("stub"), result);

        assert_eq!(offered.len(), 2);
        assert!(offered[0].edit.is_none(), "a bare command has no edit of its own");
        let command = offered[0].command.as_ref().expect("a command");
        assert_eq!(command.command, "stub.runSingle");
        assert_eq!(command.arguments.as_ref().map(Vec::len), Some(1));
        assert!(offered[1].edit.is_some(), "and the action keeps its edit");
        assert!(offered[1].command.is_some(), "and the command it also runs");
    }

    #[test]
    fn an_action_with_a_command_and_something_to_resolve_is_still_offered() {
        let result = json!([{
            "title": "Extract into function",
            "command": { "title": "Run", "command": "rust-analyzer.rename" },
            "data": { "id": "extract_function:0" },
        }]);

        assert_eq!(offered_from(&server("stub"), result).len(), 1);
    }

    fn offered(action: Value) -> Offered {
        offered_from(&server("stub"), json!([action])).pop().expect("offered")
    }

    #[test]
    fn an_action_with_a_command_and_something_to_resolve_is_resolved_first() {
        let chosen = offered(json!({
            "title": "Extract into function",
            "command": { "title": "Run", "command": "stub.rename" },
            "data": { "id": "extract_function:0" },
        }));

        assert_eq!(next_step(&chosen, true), Step::Resolve, "its edit comes back resolved");
        assert_eq!(next_step(&chosen, false), Step::Perform, "or the command runs alone");
    }

    #[test]
    fn a_bare_command_runs_without_being_resolved() {
        let chosen = offered(json!({ "title": "Run test", "command": "stub.run", "data": 1 }));

        assert_eq!(next_step(&chosen, true), Step::Perform);
    }

    #[test]
    fn an_action_with_nothing_to_do_and_no_way_to_resolve_it_is_refused() {
        let chosen = offered(json!({ "title": "Later", "data": { "id": 3 } }));

        assert_eq!(next_step(&chosen, false), Step::Refuse);
    }

    #[test]
    fn an_action_that_only_runs_a_command_is_offered_and_not_resolved() {
        let chosen = offered(
            json!({ "title": "Organize", "command": { "title": "Run", "command": "stub.org" } }),
        );

        assert!(chosen.command.is_some());
        assert_eq!(next_step(&chosen, true), Step::Perform, "there is nothing to fill in");
    }

    #[test]
    fn an_action_the_server_could_not_carry_out_is_not_offered() {
        let (plugin, _) = running(true);
        let runs = offered(
            json!({ "title": "a", "command": { "title": "Run", "command": "stub.known" } }),
        );
        let cannot = offered(
            json!({ "title": "b", "command": { "title": "Run", "command": "stub.unknown" } }),
        );

        assert!(plugin.can_do(&runs));
        assert!(!plugin.can_do(&cannot));
    }

    /// A plugin whose one server runs `stub.known` and nothing else.
    fn running(known: bool) -> (LspPlugin, ServerKey) {
        let server = server("stub");
        let mut plugin = LspPlugin::default();
        let caps = Capabilities {
            execute_command: known,
            commands: vec!["stub.known".into()],
            ..Default::default()
        };
        plugin.capabilities.insert(server.clone(), caps);
        (plugin, server)
    }

    #[test]
    fn a_command_the_server_runs_is_sent() {
        let (plugin, server) = running(true);
        let known = Command { arguments: Some(vec![json!(1)]), ..command("stub.known") };

        assert!(plugin.runs(&server, false, Some(&known)).expect("runnable"));
    }

    #[test]
    fn an_action_that_is_only_a_command_the_server_cannot_run_fails_out_loud() {
        let (plugin, server) = running(true);
        let unknown = command("stub.unknown");

        assert!(plugin.runs(&server, false, Some(&unknown)).is_err());
        assert!(running(false).0.runs(&server, false, Some(&unknown)).is_err());
    }

    #[test]
    fn a_command_the_server_cannot_run_is_skipped_when_the_edit_was_the_action() {
        let (plugin, server) = running(false);
        assert!(!plugin.runs(&server, true, Some(&command("stub.known"))).expect("fine"));
    }

    /// A plugin whose servers each resolve actions, and run `stub.known` when `runs` says so.
    fn serving(servers: &[(&str, bool)]) -> LspPlugin {
        let mut plugin = LspPlugin::default();
        for &(name, runs) in servers {
            let caps = Capabilities {
                code_action_resolve: true,
                execute_command: runs,
                commands: vec!["stub.known".into()],
                ..Default::default()
            };
            plugin.capabilities.insert(server(name), caps);
        }
        plugin
    }

    fn titles(offered: &[Offered]) -> Vec<&str> {
        offered.iter().map(|offer| offer.title.as_str()).collect()
    }

    #[test]
    fn every_servers_actions_are_sorted_by_kind_with_bare_commands_among_the_kindless() {
        let plugin = serving(&[("pyright", true), ("ruff", true)]);
        let edit = wire_edit("file:///w/a.py");
        let first = json!([
            { "title": "pyright run", "command": "stub.known" },
            { "title": "pyright organize", "kind": "source.organizeImports", "edit": edit },
            { "title": "pyright fix", "kind": "quickfix", "edit": edit },
        ]);
        let second = json!([
            { "title": "ruff fix", "kind": "quickfix", "edit": edit },
            { "title": "ruff extract", "kind": "refactor.extract", "edit": edit },
            { "title": "ruff preferred", "kind": "quickfix", "isPreferred": true, "edit": edit },
            {
                "title": "ruff fixes one",
                "kind": "quickfix",
                "diagnostics": [unused()],
                "edit": edit,
            },
            { "title": "ruff no kind", "edit": edit },
            { "title": "ruff run", "command": "stub.known" },
        ]);
        let answers = [
            (server("pyright"), offered_from(&server("pyright"), first)),
            (server("ruff"), offered_from(&server("ruff"), second)),
        ];

        assert_eq!(
            titles(&plugin.merged(&answers)),
            [
                "ruff fixes one",
                "ruff preferred",
                "pyright fix",
                "ruff fix",
                "ruff extract",
                "pyright organize",
                "pyright run",
                "ruff no kind",
                "ruff run",
            ]
        );
    }

    #[test]
    fn one_server_s_actions_sort_by_kind_with_source_and_plain_refactors_tied() {
        let plugin = serving(&[("pyright", true)]);
        let edit = wire_edit("file:///w/a.py");
        let answer = json!([
            { "title": "no kind", "kind": "", "edit": edit },
            { "title": "organize", "kind": "source.organizeImports", "edit": edit },
            { "title": "refactor", "kind": "refactor", "edit": edit },
            { "title": "extract", "kind": "refactor.extract", "edit": edit },
            { "title": "fix", "kind": "quickfix", "edit": edit },
        ]);
        let answers = [(server("pyright"), offered_from(&server("pyright"), answer))];

        assert_eq!(
            titles(&plugin.merged(&answers)),
            ["fix", "extract", "organize", "refactor", "no kind"],
            "a tie keeps the order the server gave"
        );
    }

    #[test]
    fn each_offer_is_kept_or_dropped_by_what_its_own_server_can_do() {
        let plugin = serving(&[("pyright", false), ("ruff", true)]);
        let action = json!([{
            "title": "Organize",
            "command": { "title": "Run", "command": "stub.known" },
        }]);
        let answers = [
            (server("pyright"), offered_from(&server("pyright"), action.clone())),
            (server("ruff"), offered_from(&server("ruff"), action)),
        ];

        let merged = plugin.merged(&answers);

        assert_eq!(merged.len(), 1, "pyright cannot run the command");
        assert_eq!(merged[0].server, server("ruff"));
    }

    #[test]
    fn the_server_is_named_only_when_more_than_one_offered_something() {
        let action = json!([{ "title": "Organize", "edit": wire_edit("file:///w/a.py") }]);
        let mut offered = offered_from(&server("pyright"), action.clone());
        let alone: Vec<Option<String>> =
            choices(1, &offered).into_iter().map(|choice| choice.server).collect();
        offered.extend(offered_from(&server("ruff"), action));
        let together: Vec<Option<String>> =
            choices(1, &offered).into_iter().map(|choice| choice.server).collect();

        assert_eq!(alone, [None]);
        assert_eq!(together, [Some("pyright".into()), Some("ruff".into())]);
    }

    /// The server each resolved action says to run its command on.
    #[derive(Default)]
    struct Resolved(Mutex<Vec<ServerKey>>);

    impl DispatchSink for Resolved {
        fn dispatch(&self, message: DispatchMessage) {
            let DispatchMessage::Event(event) = message else { return };
            if let Some(resolution) = event.payload.downcast_ref::<Resolution>() {
                self.0.lock().expect("not poisoned").push(resolution.server.clone());
            }
        }
    }

    #[test]
    fn an_action_from_the_second_server_is_resolved_there() {
        let mut plugin = serving(&[("pyright", true), ("ruff", true)]);
        let mut to_first = plugin.servers.connect(server("pyright"));
        let mut to_second = plugin.servers.connect(server("ruff"));
        let action = json!([{ "title": "Extract", "kind": "refactor.extract", "data": 1 }]);
        let answers = [
            (server("pyright"), Vec::new()),
            (server("ruff"), offered_from(&server("ruff"), action)),
        ];
        let chosen = plugin.merged(&answers).pop().expect("offered");
        let resolved = Arc::new(Resolved::default());
        let dispatch = DispatchBus::new(resolved.clone());

        plugin
            .resolve_code_action(Origin { buffer_id: 1, epoch: 0 }, chosen, &dispatch)
            .expect("asked");

        assert!(sent(&mut to_first).is_empty(), "pyright offered nothing");
        let Some(Outbound::Request { method, reply, .. }) = sent(&mut to_second).pop() else {
            panic!("ruff was asked to resolve it");
        };
        assert_eq!(method, "codeAction/resolve");
        reply(Ok(
            json!({ "title": "Extract", "command": { "title": "Run", "command": "stub.known" } }),
        ));
        assert_eq!(*resolved.0.lock().expect("not poisoned"), [server("ruff")]);
    }

    #[test]
    fn a_disabled_action_is_not_offered() {
        let result = json!([{
            "title": "Extract into function",
            "edit": wire_edit("file:///w/a.rs"),
            "disabled": { "reason": "Selection is not a valid expression" },
        }]);

        assert!(offered_from(&server("stub"), result).is_empty());
    }

    #[test]
    fn an_action_whose_edit_would_change_nothing_is_not_offered() {
        let result = json!([
            { "title": "Does nothing", "edit": {} },
            { "title": "Import `HashMap`", "edit": wire_edit("file:///w/a.rs") },
        ]);

        let titles: Vec<String> = offered_from(&server("stub"), result)
            .into_iter()
            .map(|offered| offered.title)
            .collect();

        assert_eq!(titles, ["Import `HashMap`"], "an empty edit is not something to offer");
    }

    #[test]
    fn an_action_naming_something_that_is_not_a_file_is_dropped() {
        let result = json!([
            { "title": "Somewhere else", "edit": wire_edit("untitled:scratch") },
            { "title": "Import `HashMap`", "edit": wire_edit("file:///w/a.rs") },
        ]);

        let titles: Vec<String> = offered_from(&server("stub"), result)
            .into_iter()
            .map(|offered| offered.title)
            .collect();

        assert_eq!(titles, ["Import `HashMap`"]);
    }

    #[test]
    fn an_action_off_the_spec_is_dropped_and_the_rest_offered() {
        let result = json!([
            { "title": "Kind is a number", "kind": 7, "edit": wire_edit("file:///w/a.rs") },
            { "title": "Import `HashMap`", "edit": wire_edit("file:///w/a.rs") },
        ]);

        let titles: Vec<String> = offered_from(&server("stub"), result)
            .into_iter()
            .map(|offered| offered.title)
            .collect();

        assert_eq!(titles, ["Import `HashMap`"]);
    }

    #[test]
    fn nothing_offered_is_not_a_failure() {
        assert!(offered_from(&server("stub"), Value::Null).is_empty());
        assert!(offered_from(&server("stub"), json!([])).is_empty());
    }
}
