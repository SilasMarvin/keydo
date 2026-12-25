//! Renaming a symbol everywhere it appears.

use gen_lsp_types::Position;
use gen_lsp_types::RenameParams;
use gen_lsp_types::WorkDoneProgressParams;
use keydo_core::action::Action;
use keydo_core::action::ClapParams;
use keydo_core::action::PluginTarget;
use keydo_core::action::WidgetActionOutcome;
use keydo_core::action::WidgetTarget;
use keydo_core::chars;
use keydo_core::context::Ctx;
use keydo_core::context::CtxMut;
use keydo_core::context::Global;
use keydo_core::context::InWindow;
use keydo_core::context::Of;
use keydo_core::dispatch::DispatchBus;
use keydo_core::event::Event;
use keydo_core::input::TextInputConfig;
use keydo_core::input::TextInputMapper;
use keydo_core::mode::Mode;
use keydo_core::notification::Notification;
use keydo_core::notification::UserNotification;
use keydo_core::plugin::deps::ratatui::buffer::Buffer;
use keydo_core::plugin::deps::ratatui::layout::Rect;
use keydo_core::plugin::deps::ratatui::widgets::Widget;
use keydo_core::register_action;
use keydo_core::register_mode;
use keydo_core::term::TerminalInput;
use keydo_core::tui::popup::PROMPT_Z;
use keydo_core::tui::popup::PopupFrame;
use keydo_core::tui::widget::Floatable;
use keydo_core::tui::widget::Focus;
use keydo_core::tui::widget::Focusable;
use keydo_core::tui::widget::Renderable;
use keydo_core::tui::widget::cursor::Cursor;
use keydo_core::tui::widget::input_line::InputLine;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

use crate::LspPlugin;
use crate::apply::Origin;
use crate::apply::ResolvedEdit;
use crate::wire::capabilities::FeatureRequest;
use crate::wire::workspace;

const WIDTH: u16 = 48;
/// The input line in its frame.
const HEIGHT: u16 = 1 + PopupFrame::CHROME.height;

pub(crate) struct RenameMode;

impl Mode for RenameMode {
    const ID: &'static str = "keydo_lsp.rename";
    const TITLE: &'static str = "Rename";
    const DESCRIPTION: &'static str = "Type the new name for the symbol under the cursor.";
    type Widget = RenamePrompt;
}

register_mode!(RenameMode);

/// The prompt, holding what asking the server will need once a name is typed.
pub(crate) struct RenamePrompt {
    input: InputLine,
    origin: Origin,
    /// Where the cursor was when the rename was asked for, in the server's coordinates.
    position: Position,
    /// The name the symbol has now.
    current: String,
}

impl RenamePrompt {
    fn new(origin: Origin, position: Position, current: String) -> Self {
        let mut input =
            InputLine::new().with_mapper(TextInputMapper::new(TextInputConfig::single_line()));
        input.set_text(&current);
        Self { input, origin, position, current }
    }

    fn commit(
        &mut self,
        _payload: &(),
        ctx: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        let new_name = self.input.text();
        ctx.remove();
        if new_name.is_empty() || new_name == self.current {
            return Ok(WidgetActionOutcome::done());
        }
        ctx.dispatch_action_here::<RequestRename>(RenameArgs {
            origin: self.origin,
            line: self.position.line,
            character: self.position.character,
            new_name,
        });
        Ok(WidgetActionOutcome::done())
    }

    fn cancel(
        &mut self,
        _payload: &(),
        ctx: &mut CtxMut<'_, Of<Self>>,
    ) -> anyhow::Result<WidgetActionOutcome<Self>> {
        ctx.remove();
        Ok(WidgetActionOutcome::done())
    }
}

impl Renderable for RenamePrompt {
    type Mount = Focus;

    fn render(&self, area: Rect, buf: &mut Buffer, ctx: Ctx<'_, Of<Self>>) {
        let theme = ctx.runtime().theme();
        PopupFrame::block(theme).title(" Rename to ").render(area, buf);
        self.input.render(PopupFrame::inner(area), buf);
    }
}

impl Focusable for RenamePrompt {
    fn cursor(&self, area: Rect, _ctx: Ctx<'_, Of<Self>>) -> Option<Cursor> {
        self.input.cursor(PopupFrame::inner(area))
    }

    fn handle_input(&mut self, input: &TerminalInput, ctx: &mut CtxMut<'_, Of<Self>>) {
        self.input.edit(input, &ctx.config().editor);
    }
}

impl Floatable for RenamePrompt {
    fn place(&self, ctx: Ctx<'_, Of<Self>>) -> Option<Rect> {
        Some(centered(ctx.window_area()))
    }
}

/// Middle of the window, and never wider than the window it is in.
fn centered(full: Rect) -> Rect {
    let width = WIDTH.min(full.width);
    let height = HEIGHT.min(full.height);
    Rect {
        x: full.x + (full.width.saturating_sub(width)) / 2,
        y: full.y + (full.height.saturating_sub(height)) / 2,
        width,
        height,
    }
}

/// The rename the prompt was closed on.
#[derive(Debug, Clone, clap::Parser, Serialize, Deserialize)]
pub(crate) struct RenameArgs {
    #[command(flatten)]
    pub(crate) origin: Origin,
    /// The line the symbol is on, in the server's coordinates.
    pub(crate) line: u32,
    /// The symbol's column on that line, in the server's coordinates.
    pub(crate) character: u32,
    /// The name to give it.
    pub(crate) new_name: String,
}

/// Asks a server to work out a rename, once the prompt has a name.
pub(crate) struct RequestRename;

impl Action for RequestRename {
    const ID: &'static str = "keydo_lsp.request_rename";
    const TITLE: &'static str = "Request Rename";
    const DESCRIPTION: &'static str = "Ask the language server to rename a symbol to a given name.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ClapParams<RenameArgs>;
    type Target = PluginTarget<crate::LspPlugin>;
}

register_action!(RequestRename, crate::LspPlugin::request_rename);

/// A server answered a rename request.
pub(crate) struct RenameResolved;

impl Event for RenameResolved {
    type Payload = ResolvedEdit;
    type Scope = Global;
}

/// Opens the prompt. Nothing is sent until a name is typed.
pub struct RenameSymbol;

impl Action for RenameSymbol {
    const ID: &'static str = "keydo_lsp.rename_symbol";
    const TITLE: &'static str = "Rename Symbol";
    const DESCRIPTION: &'static str = "Rename the symbol under the cursor, everywhere it is used.";
    const CATEGORY: &'static str = "LSP";
    type Params = ();
    type Target = PluginTarget<crate::LspPlugin>;
}

keydo_core::register_action!(RenameSymbol, crate::LspPlugin::rename);

pub(crate) fn open(
    ctx: &mut CtxMut<'_, InWindow>,
    origin: Origin,
    position: Position,
    current: String,
) {
    let prompt = RenamePrompt::new(origin, position, current);
    let handle = ctx.add_floating_focus::<RenameMode>(prompt, PROMPT_Z);
    ctx.set_focus(handle);
}

pub(crate) struct ConfirmRename;

impl Action for ConfirmRename {
    const ID: &'static str = "keydo_lsp.confirm_rename";
    const TITLE: &'static str = "Confirm Rename";
    const DESCRIPTION: &'static str = "Send the typed name to the language server.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<RenamePrompt>;
}

register_action!(ConfirmRename, in RenameMode, RenamePrompt::commit);

pub(crate) struct CancelRename;

impl Action for CancelRename {
    const ID: &'static str = "keydo_lsp.cancel_rename";
    const TITLE: &'static str = "Cancel Rename";
    const DESCRIPTION: &'static str = "Close the rename prompt without renaming anything.";
    const CATEGORY: &'static str = "LSP";
    const SEARCHABLE: bool = false;
    type Params = ();
    type Target = WidgetTarget<RenamePrompt>;
}

register_action!(CancelRename, in RenameMode, RenamePrompt::cancel);

impl LspPlugin {
    /// Opens the rename prompt over the symbol under the cursor.
    pub(crate) fn rename(
        &mut self,
        _payload: &(),
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let Some(buffer_id) = ctx.active_buffer_id() else {
            return Ok(());
        };
        let Some(at) = self.selected(buffer_id, ctx.read_only()) else {
            return Ok(());
        };
        let Some(tracked) = self.tracked.get(&buffer_id) else {
            self.say_unwatched(buffer_id, ctx.dispatch());
            return Ok(());
        };
        if !tracked
            .servers
            .iter()
            .any(|attached| self.server_offers(attached, gen_lsp_types::RenameRequest::FEATURE))
        {
            return Err(crate::nobody_offers(gen_lsp_types::RenameRequest::FEATURE));
        }

        let Some(buffer_arc) = ctx.buffers().get(buffer_id) else { return Ok(()) };
        let (origin, current) = {
            let buffer = buffer_arc.read();
            let text = buffer.rope().slice(..);
            (Origin::of(&buffer), text.slice(chars::word_at(text, at.offset)).to_string())
        };

        open(ctx, origin, at.position, current);
        Ok(())
    }

    /// Asks one server to work out the rename.
    pub(crate) fn request_rename(
        &mut self,
        payload: &ClapParams<RenameArgs>,
        ctx: &mut CtxMut<'_, InWindow>,
    ) -> anyhow::Result<()> {
        let request = &**payload;
        let origin = request.origin;
        let Some(buffer_arc) = ctx.buffers().get(origin.buffer_id) else {
            return Ok(());
        };
        if Origin::of(&buffer_arc.read()) != origin {
            anyhow::bail!("The document changed while the rename prompt was open");
        }
        let Some(tracked) = self.tracked.get(&origin.buffer_id) else {
            return Ok(());
        };
        let Some(attached) = tracked
            .servers
            .iter()
            .find(|attached| self.server_offers(attached, gen_lsp_types::RenameRequest::FEATURE))
            .cloned()
        else {
            return Ok(());
        };
        let dispatch = ctx.dispatch().clone();
        let params = RenameParams {
            new_name: request.new_name.clone(),
            text_document_position_params: tracked
                .at(Position { line: request.line, character: request.character }),
            work_done_progress_params: WorkDoneProgressParams::default(),
        };
        let server_name = attached.name.clone();
        let id = self.servers.next_request_id();
        self.servers.request::<gen_lsp_types::RenameRequest>(
            &attached,
            id,
            &params,
            Box::new(move |answer| match answer {
                Ok(result) => deliver(&dispatch, origin, result),
                Err(failure) => Self::report_failure(&dispatch, &server_name, &failure),
            }),
        );
        Ok(())
    }
}

/// Sends a rename's edit on to be applied, or tells the user why it cannot be.
fn deliver(dispatch: &DispatchBus, origin: Origin, result: Value) {
    match workspace::WorkspaceEdit::from_wire(result) {
        Ok(edit) if edit.is_empty() => {
            dispatch
                .dispatch_event::<UserNotification>(Notification::error("Nothing to rename here"));
        }
        Ok(edit) => {
            dispatch.dispatch_event::<RenameResolved>(ResolvedEdit {
                edit,
                origin: Some(origin),
                reply: None,
            });
        }
        Err(refused) => {
            dispatch.dispatch_event::<UserNotification>(Notification::error(format!(
                "Could not rename: {refused}"
            )));
        }
    }
}

#[cfg(test)]
mod tests;
