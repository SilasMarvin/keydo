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
use keydo_core::action::Action;
use keydo_core::action::ClapParams;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::buffer::events::BufferEdit;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::Global;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::dispatch::DispatchBus;
use keydo_core::event::Event;
use keydo_core::mode::Mode;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::deps::ratatui::layout::Constraint;
use keydo_core::register_action;
use keydo_core::register_mode;
use keydo_picker::ColumnSpec;
use keydo_picker::NucleoMatcher;
use keydo_picker::PickerConfig;
use keydo_picker::PickerItem;
use keydo_picker::PickerRow;
use keydo_picker::PickerWidget;
use keydo_stdx::error::with_causes;
use keydo_types::BufferId;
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
use crate::wire::jsonrpc::METHOD_NOT_FOUND;
use crate::wire::workspace::WorkspaceEdit;

/// Every server asked has answered a code action request.
pub(crate) struct CodeActionsResolved;

impl Event for CodeActionsResolved {
    type Payload = ResolvedCodeActions;
    type Scope = InWindow;
}

pub(crate) struct ResolvedCodeActions {
    pub origin: Origin,
    pub gathered: Gathered<Vec<Offered>>,
}

/// A server filled in the action that was chosen.
pub(crate) struct CodeActionResolved;

impl Event for CodeActionResolved {
    type Payload = Resolution;
    type Scope = Global;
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
    /// The action as sent, to hand back to `codeAction/resolve`; only one carrying `data` has it.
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
        decode::read(resolved).ok_or("it came back as something Keydo could not read")?;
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

impl Mode for CodeActionsMode {
    const ID: &'static str = "keydo_lsp.code_actions";
    const TITLE: &'static str = "Code Actions";
    const DESCRIPTION: &'static str = "Pick something for the server to do here.";
    type Widget = CodeActionsWidget;
}

register_mode!(CodeActionsMode);

/// Builds the picker and mounts it as this window's main focus.
pub(crate) fn mount(ctx: &mut CtxMut<'_, InWindow>, choices: Vec<Choice>) {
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

    widget.open::<CodeActionsMode>(ctx);
}

/// Asks the plugin to perform the selected action.
fn apply_selected(
    picker: &mut CodeActionsWidget,
    _payload: &(),
    ctx: &mut CtxMut<'_, Of<CodeActionsWidget>>,
) -> anyhow::Result<WidgetActionOutcome<CodeActionsWidget>> {
    let origin = ctx.origin().window_id;
    if let Some(item) = picker.selected_item() {
        ctx.dispatch_action_in::<ApplyCodeAction>(
            origin,
            ChoiceArgs { batch: item.batch, index: item.index },
        );
    }
    picker.close();
    ctx.remove();
    Ok(WidgetActionOutcome::done())
}

// ── Actions ─────────────────────────────────────────────────────────────────

pub struct OpenCodeActions;

impl Action for OpenCodeActions {
    const ID: &'static str = "keydo_lsp.open_code_actions";
    const TITLE: &'static str = "Open Code Actions";
    const DESCRIPTION: &'static str =
        "List what the language server can do to the code under the cursor.";
    const CATEGORY: &'static str = "LSP";
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(OpenCodeActions, crate::LspPlugin::open_code_actions);

pub(crate) struct OpenCodeActionsPane;

impl Action for OpenCodeActionsPane {
    const ID: &'static str = "keydo_lsp.open_code_actions_pane";
    const TITLE: &'static str = "Open Code Actions Pane";
    const DESCRIPTION: &'static str =
        "Open a pane listing the code actions a server answered with.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ClapParams<picker::BatchArgs>;
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(OpenCodeActionsPane, crate::LspPlugin::open_code_actions_pane);

pub(crate) struct ShowCodeActions;

impl Action for ShowCodeActions {
    const ID: &'static str = "keydo_lsp.show_code_actions";
    const TITLE: &'static str = "Show Code Actions";
    const DESCRIPTION: &'static str = "Show the code actions picker in the current window.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ClapParams<picker::BatchArgs>;
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(ShowCodeActions, crate::LspPlugin::show_code_actions);

#[derive(Debug, Clone, clap::Parser, Serialize, Deserialize)]
pub(crate) struct ChoiceArgs {
    pub batch: u64,
    pub index: usize,
}

pub(crate) struct ApplyCodeAction;

impl Action for ApplyCodeAction {
    const ID: &'static str = "keydo_lsp.apply_code_action";
    const TITLE: &'static str = "Apply Code Action";
    const DESCRIPTION: &'static str = "Apply the chosen code action's edits.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ClapParams<ChoiceArgs>;
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(ApplyCodeAction, crate::LspPlugin::apply_code_action);

/// Launches the floating client that will run [`ShowCodeActions`].
pub(crate) fn spawn_float(ctx: Ctx<'_, InWindow>, batch: u64) -> anyhow::Result<()> {
    picker::spawn_float(ctx, format!("{} {batch}", ShowCodeActions::ID))
}

pub(crate) struct ApplySelectedCodeAction;

impl Action for ApplySelectedCodeAction {
    const ID: &'static str = "keydo_lsp.apply_selected_code_action";
    const TITLE: &'static str = "Apply Selected Code Action";
    const DESCRIPTION: &'static str = "Apply the selected code action.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<CodeActionsWidget>;
}

register_action!(ApplySelectedCodeAction, in CodeActionsMode, apply_selected);

pub(crate) struct NextCodeActionItem;

impl Action for NextCodeActionItem {
    const ID: &'static str = "keydo_lsp.next_code_action_item";
    const TITLE: &'static str = "Next Code Action Item";
    const DESCRIPTION: &'static str = "Move to the next code action in the list.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<CodeActionsWidget>;
}

register_action!(NextCodeActionItem, in CodeActionsMode, CodeActionsWidget::select_next);

pub(crate) struct PrevCodeActionItem;

impl Action for PrevCodeActionItem {
    const ID: &'static str = "keydo_lsp.prev_code_action_item";
    const TITLE: &'static str = "Previous Code Action Item";
    const DESCRIPTION: &'static str = "Move to the previous code action in the list.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<CodeActionsWidget>;
}

register_action!(PrevCodeActionItem, in CodeActionsMode, CodeActionsWidget::select_prev);

pub(crate) struct CancelCodeActions;

impl Action for CancelCodeActions {
    const ID: &'static str = "keydo_lsp.cancel_code_actions";
    const TITLE: &'static str = "Cancel Code Actions";
    const DESCRIPTION: &'static str = "Close the code actions picker.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<CodeActionsWidget>;
}

register_action!(CancelCodeActions, in CodeActionsMode, CodeActionsWidget::cancel);

/// Every server's code actions, waiting for someone to choose from them.
pub(crate) struct ParkedActions {
    pub origin: Origin,
    pub offered: Vec<Offered>,
}

impl LspPlugin {
    /// Asks every attached server that offers them what it can do to the code the selection
    /// covers.
    pub(crate) fn open_code_actions(
        &mut self,
        _payload: &(),
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let window_id = ctx.window_id();
        // Even when there turns out to be nothing to ask, the last question's answer is not wanted.
        self.supersede(Feature::CodeAction, window_id);
        let Some(origin) = Origin::active(ctx.read_only()) else {
            return Ok(());
        };
        let buffer_id = origin.buffer_id;
        let Some(at) = self.selected(buffer_id, ctx.read_only()) else {
            return Ok(());
        };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            self.say_unwatched(buffer_id, ctx.dispatch());
            return Ok(());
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
                dispatch.dispatch_event_in::<CodeActionsResolved>(
                    window_id,
                    ResolvedCodeActions { origin, gathered },
                );
            },
        )
    }

    /// Parks every server's offers and asks the window that wanted them to open the picker.
    pub(crate) fn on_code_actions_resolved(
        &mut self,
        resolved: &ResolvedCodeActions,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let gathered = &resolved.gathered;
        if !self.take_gathered(Feature::CodeAction, ctx.window_id(), gathered.id)
            || !resolved.origin.still_open(ctx.buffers())
        {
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
        ctx.dispatch_action_here::<OpenCodeActionsPane>(picker::BatchArgs { batch });
        Ok(())
    }

    /// Launches the floating client that will hold the picker.
    pub(crate) fn open_code_actions_pane(
        &mut self,
        payload: &ClapParams<picker::BatchArgs>,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        spawn_float(ctx.read_only(), payload.batch)
    }

    /// Mounts the picker, in the floating client.
    pub(crate) fn show_code_actions(
        &mut self,
        payload: &ClapParams<picker::BatchArgs>,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let Some(parked) = self.code_actions.peek(payload.batch) else {
            return Ok(());
        };
        mount(ctx, choices(payload.batch, &parked.offered));
        Ok(())
    }

    /// Performs the action the picker settled on.
    pub(crate) fn apply_code_action(
        &mut self,
        payload: &ClapParams<ChoiceArgs>,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let Some(mut parked) = self.code_actions.claim(payload.batch) else {
            return Ok(());
        };
        if payload.index >= parked.offered.len() || !parked.origin.still_open(ctx.buffers()) {
            return Ok(());
        }
        let chosen = parked.offered.swap_remove(payload.index);
        tracing::info!(server = %chosen.server.name, "applying code action: {}", chosen.title);
        match next_step(&chosen, self.resolves(&chosen.server)) {
            Step::Resolve => self.resolve_code_action(parked.origin, chosen, ctx.dispatch()),
            Step::Refuse => {
                refuse(ctx.dispatch(), format!("{} cannot be applied here", chosen.title));
                Ok(())
            }
            Step::Perform => {
                let Offered { server, edit, command, .. } = chosen;
                if let Err(err) =
                    self.perform(&server, parked.origin, edit, command, &mut ctx.global_mut())
                {
                    refuse(ctx.dispatch(), with_causes(&*err));
                }
                Ok(())
            }
        }
    }

    /// Does what a resolved action turned out to be.
    pub(crate) fn on_code_action_resolved(
        &mut self,
        resolution: &Resolution,
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        if !resolution.origin.still_open(ctx.buffers()) {
            return Ok(());
        }
        let (edit, command) = (resolution.edit.clone(), resolution.command.clone());
        if let Err(err) = self.perform(&resolution.server, resolution.origin, edit, command, ctx) {
            refuse(ctx.dispatch(), with_causes(&*err));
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
        ctx: &mut CtxMut<'_, Global>,
    ) -> anyhow::Result<()> {
        let runs = self.runs(attached, edit.is_some(), command.as_ref())?;
        let to_run = command.filter(|_| runs);
        let awaiting = match edit {
            // A command follows an edit that was made. Why the edit failed has been reported;
            // that the command was skipped because of it has not.
            Some(edit) => {
                let resolved = ResolvedEdit { edit, origin: Some(origin), reply: None };
                match self.put_edit(&resolved, ctx) {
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

    /// Whether to send `attached` an action's command after its edit; `Err` if it cannot be done.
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
    ) -> anyhow::Result<()> {
        // `next_step` resolves only an action that carries what to resolve it by.
        let Some(action) = chosen.resolve else { return Ok(()) };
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
        Ok(())
    }
}

#[cfg(test)]
mod tests;
